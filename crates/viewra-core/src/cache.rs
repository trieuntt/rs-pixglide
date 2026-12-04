use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::loader::{load_image_sync, save_rotation_lossless};
use crate::ops::rotate_buffer_90;
use crate::types::LoadedImage;

type Task = Box<dyn FnOnce() + Send + 'static>;

struct PoolInner {
    queue: VecDeque<Task>,
    stopping: bool,
}

/// Shared background worker pool (2..=4 threads) shared across all open windows in one process.
/// Initializes MTA COM once per worker thread on Windows for fast WIC operations.
pub struct WorkerPool {
    inner: Arc<(Mutex<PoolInner>, Condvar)>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl WorkerPool {
    /// Creates a new worker pool. Pass `0` to auto-select `clamp(cpus, 2, 4)`.
    pub fn new(max_threads: usize) -> Arc<Self> {
        let count = if max_threads == 0 {
            thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(2, 4)
        } else {
            max_threads
        };

        let inner = Arc::new((
            Mutex::new(PoolInner {
                queue: VecDeque::new(),
                stopping: false,
            }),
            Condvar::new(),
        ));

        let mut handles = Vec::with_capacity(count);
        for _ in 0..count {
            let shared = Arc::clone(&inner);
            handles.push(thread::spawn(move || {
                #[cfg(windows)]
                let com_init = {
                    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
                    // SAFETY: Initialize MTA COM once for the lifetime of this worker thread.
                    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() }
                };

                loop {
                    let task = {
                        let (lock, cv) = &*shared;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !guard.stopping && guard.queue.is_empty() {
                            guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                        if guard.stopping && guard.queue.is_empty() {
                            break;
                        }
                        guard.queue.pop_front()
                    };
                    if let Some(f) = task {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                    }
                }

                #[cfg(windows)]
                if com_init {
                    use windows::Win32::System::Com::CoUninitialize;
                    // SAFETY: Matches `CoInitializeEx` on this worker thread.
                    unsafe { CoUninitialize() };
                }
            }));
        }

        Arc::new(Self {
            inner,
            workers: Mutex::new(handles),
        })
    }

    pub fn submit<F>(&self, task: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let (lock, cv) = &*self.inner;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.stopping {
            return false;
        }
        guard.queue.push_back(Box::new(task));
        cv.notify_one();
        true
    }

    pub fn shutdown(&self) {
        {
            let (lock, cv) = &*self.inner;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if guard.stopping {
                return;
            }
            guard.stopping = true;
            cv.notify_all();
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// ImageCacheManager
// ---------------------------------------------------------------------------

pub type OnLoadedCb = Arc<dyn Fn(&Path, LoadedImage) + Send + Sync + 'static>;
pub type OnFailedCb = Arc<dyn Fn(&Path, &str) + Send + Sync + 'static>;
pub type OnRotatedCb = Arc<dyn Fn(&Path, bool, &str) + Send + Sync + 'static>;

#[derive(Clone, Default)]
pub struct CacheCallbacks {
    pub on_loaded: Option<OnLoadedCb>,
    pub on_failed: Option<OnFailedCb>,
    pub on_rotated: Option<OnRotatedCb>,
}

#[derive(Clone)]
struct ActiveSave {
    id: u64,
    done: Arc<(Mutex<bool>, Condvar)>,
}

impl ActiveSave {
    fn new(id: u64) -> Self {
        Self {
            id,
            done: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    fn signal_done(&self) {
        let (mtx, cv) = &*self.done;
        let mut guard = mtx.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        cv.notify_all();
    }

    fn wait_timeout(&self, timeout: Duration) -> bool {
        let (mtx, cv) = &*self.done;
        let guard = mtx.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = cv
            .wait_timeout_while(guard, timeout, |done| !*done)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }
}

struct ManagerState {
    pool: Arc<WorkerPool>,
    debounce_ms: u64,
    stopping_debounce: bool,
    shutting_down: bool,
    is_shutdown: bool,
    callbacks: CacheCallbacks,
    current_path: PathBuf,
    generation: u64,
    deferred_load_path: PathBuf,
    deferred_load_generation: u64,
    pending_rotations: BTreeMap<PathBuf, i32>,
    rotation_timers: BTreeMap<PathBuf, Instant>,
    rotation_epochs: BTreeMap<PathBuf, u64>,
    save_seq: u64,
    active_saves: BTreeMap<PathBuf, ActiveSave>,
}

/// Async image loader and serialized debounced lossless rotation saver.
/// All state accessed by shared `WorkerPool` closures lives in `Arc<(Mutex<ManagerState>, Condvar)>`,
/// so closing/dropping a window while background tasks are in-flight can never trigger Use-After-Free
/// or fire post-shutdown callbacks.
pub struct ImageCacheManager {
    owned_pool: Option<Arc<WorkerPool>>,
    shared: Arc<(Mutex<ManagerState>, Condvar)>,
    debounce_thread: Mutex<Option<JoinHandle<()>>>,
}

impl ImageCacheManager {
    pub fn new(shared_pool: Option<Arc<WorkerPool>>, debounce_ms: u64) -> Self {
        let (owned_pool, pool) = match shared_pool {
            Some(p) => (None, p),
            None => {
                let p = WorkerPool::new(2);
                (Some(Arc::clone(&p)), p)
            }
        };

        let state = ManagerState {
            pool,
            debounce_ms: debounce_ms.max(10),
            stopping_debounce: false,
            shutting_down: false,
            is_shutdown: false,
            callbacks: CacheCallbacks::default(),
            current_path: PathBuf::new(),
            generation: 0,
            deferred_load_path: PathBuf::new(),
            deferred_load_generation: 0,
            pending_rotations: BTreeMap::new(),
            rotation_timers: BTreeMap::new(),
            rotation_epochs: BTreeMap::new(),
            save_seq: 0,
            active_saves: BTreeMap::new(),
        };

        Self {
            owned_pool,
            shared: Arc::new((Mutex::new(state), Condvar::new())),
            debounce_thread: Mutex::new(None),
        }
    }

    pub fn set_callbacks(&self, callbacks: CacheCallbacks) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        if st.shutting_down || st.is_shutdown {
            return;
        }
        st.callbacks = callbacks;
    }

    fn ensure_debounce_thread(&self) {
        let mut handle_guard = self
            .debounce_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if handle_guard.is_some() {
            return;
        }
        {
            let (mtx, _) = &*self.shared;
            let st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.stopping_debounce || st.is_shutdown {
                return;
            }
        }
        let shared = Arc::clone(&self.shared);
        *handle_guard = Some(thread::spawn(move || {
            Self::debounce_loop(shared);
        }));
    }

    fn debounce_loop(shared: Arc<(Mutex<ManagerState>, Condvar)>) {
        let (mtx, cv) = &*shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        while !st.stopping_debounce && !st.is_shutdown {
            if st.rotation_timers.is_empty() {
                st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
                continue;
            }
            let Some(&next_tp) = st.rotation_timers.values().min() else {
                continue;
            };
            let now = Instant::now();
            if next_tp > now {
                let wait_dur = next_tp.saturating_duration_since(now);
                let (new_st, _) = cv
                    .wait_timeout(st, wait_dur)
                    .unwrap_or_else(|e| e.into_inner());
                st = new_st;
            }
            if st.stopping_debounce || st.is_shutdown {
                break;
            }
            let now = Instant::now();
            let due: Vec<PathBuf> = st
                .rotation_timers
                .iter()
                .filter(|&(_, &tp)| tp <= now)
                .map(|(p, _)| p.clone())
                .collect();
            for p in due {
                st = Self::commit_rotation_locked(&shared, st, &p, false);
            }
        }
    }

    fn dispatch_load_locked(
        shared: &Arc<(Mutex<ManagerState>, Condvar)>,
        st: &ManagerState,
        path: PathBuf,
        generation: u64,
    ) {
        if st.shutting_down || st.is_shutdown {
            return;
        }
        let start_epoch = st.rotation_epochs.get(&path).copied().unwrap_or(0);
        let shared_clone = Arc::clone(shared);
        st.pool.submit(move || {
            {
                let (mtx, _) = &*shared_clone;
                let guard = mtx.lock().unwrap_or_else(|e| e.into_inner());
                if guard.shutting_down || guard.is_shutdown || guard.generation != generation {
                    return;
                }
            }
            let res = load_image_sync(&path);
            Self::on_worker_loaded(&shared_clone, path, res, generation, start_epoch);
        });
    }

    pub fn load_image(&self, path: impl AsRef<Path>) {
        let path = path.as_ref().to_path_buf();
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        if st.shutting_down || st.is_shutdown {
            return;
        }

        // Flush pending debounced rotations on previously viewed files
        let other_pending: Vec<PathBuf> = st
            .pending_rotations
            .keys()
            .filter(|&p| p != &path)
            .cloned()
            .collect();
        for p in other_pending {
            st = Self::commit_rotation_locked(&self.shared, st, &p, false);
        }

        st.generation += 1;
        let generation = st.generation;
        st.current_path = path.clone();

        if st.active_saves.contains_key(&path) {
            st.deferred_load_path = path;
            st.deferred_load_generation = generation;
            return;
        }

        st.deferred_load_path.clear();
        Self::dispatch_load_locked(&self.shared, &st, path, generation);
    }

    fn on_worker_loaded(
        shared: &Arc<(Mutex<ManagerState>, Condvar)>,
        path: PathBuf,
        mut result: LoadedImage,
        generation: u64,
        start_epoch: u64,
    ) {
        let (on_ok, on_err, pending_steps) = {
            let (mtx, _) = &**shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.shutting_down
                || st.is_shutdown
                || generation != st.generation
                || path != st.current_path
            {
                return;
            }
            let current_epoch = st.rotation_epochs.get(&path).copied().unwrap_or(0);
            if current_epoch != start_epoch {
                // A rotation committed on disk while this load was in flight; discard stale pixels
                // and reload once any active save finishes.
                if st.active_saves.contains_key(&path) {
                    st.deferred_load_path = path;
                    st.deferred_load_generation = generation;
                } else {
                    Self::dispatch_load_locked(shared, &st, path, generation);
                }
                return;
            }
            let steps = st
                .pending_rotations
                .get(&path)
                .copied()
                .unwrap_or(0)
                .rem_euclid(4);
            (
                st.callbacks.on_loaded.clone(),
                st.callbacks.on_failed.clone(),
                steps,
            )
        };

        if pending_steps != 0
            && !result.image.is_empty()
            && let Some(rotated) = rotate_buffer_90(&result.image, pending_steps)
        {
            result.image = rotated;
            if let Some(ref mut meta) = result.metadata
                && pending_steps % 2 == 1
            {
                std::mem::swap(&mut meta.width, &mut meta.height);
            }
            // Re-validate generation/shutdown after potentially expensive rotation.
            let (mtx, _) = &**shared;
            let st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.shutting_down
                || st.is_shutdown
                || generation != st.generation
                || path != st.current_path
            {
                return;
            }
        }

        if !result.error.is_empty() {
            if let Some(cb) = on_err {
                cb(&path, &result.error);
            }
        } else if let Some(cb) = on_ok {
            cb(&path, result);
        }
    }

    pub fn request_rotation(&self, path: impl AsRef<Path>, delta_cw: i32) {
        let steps = delta_cw.rem_euclid(4);
        if steps == 0 {
            return;
        }
        let path = path.as_ref().to_path_buf();
        let should_start = {
            let (mtx, cv) = &*self.shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.shutting_down || st.is_shutdown {
                return;
            }
            let entry = st.pending_rotations.entry(path.clone()).or_insert(0);
            *entry = (*entry + steps).rem_euclid(4);
            if *entry == 0 {
                st.pending_rotations.remove(&path);
                st.rotation_timers.remove(&path);
                if st.deferred_load_path == path
                    && st.deferred_load_generation == st.generation
                    && !st.active_saves.contains_key(&path)
                {
                    let generation = st.generation;
                    st.deferred_load_path.clear();
                    Self::dispatch_load_locked(&self.shared, &st, path, generation);
                }
                false
            } else {
                let fire_at = Instant::now() + Duration::from_millis(st.debounce_ms);
                st.rotation_timers.insert(path, fire_at);
                cv.notify_all();
                !st.stopping_debounce
            }
        };
        if should_start {
            self.ensure_debounce_thread();
        }
    }

    fn commit_rotation_locked<'a>(
        shared: &'a Arc<(Mutex<ManagerState>, Condvar)>,
        mut st: std::sync::MutexGuard<'a, ManagerState>,
        path: &Path,
        synchronous: bool,
    ) -> std::sync::MutexGuard<'a, ManagerState> {
        st.rotation_timers.remove(path);

        if !synchronous && st.active_saves.contains_key(path) {
            return st;
        }

        let Some(raw_steps) = st.pending_rotations.remove(path) else {
            return st;
        };
        let steps = raw_steps.rem_euclid(4);
        if steps == 0 {
            return st;
        }
        *st.rotation_epochs.entry(path.to_path_buf()).or_insert(0) += 1;

        if synchronous {
            let wait_target = st.active_saves.get(path).cloned();
            drop(st);
            if let Some(active) = wait_target {
                active.wait_timeout(Duration::from_millis(5000));
            }
            let (ok, msg) = save_rotation_lossless(path, steps);
            Self::on_worker_rotated(shared, path.to_path_buf(), 0, None, ok, msg);
            let (mtx, _) = &**shared;
            return mtx.lock().unwrap_or_else(|e| e.into_inner());
        }

        if st.shutting_down || st.is_shutdown {
            return st;
        }

        st.save_seq += 1;
        let save_id = st.save_seq;
        let save = ActiveSave::new(save_id);
        st.active_saves.insert(path.to_path_buf(), save.clone());

        let shared_clone = Arc::clone(shared);
        let path_owned = path.to_path_buf();
        let save_clone = save.clone();
        let submitted = st.pool.submit(move || {
            struct SaveCleanupGuard {
                shared: Arc<(Mutex<ManagerState>, Condvar)>,
                path: PathBuf,
                save_id: u64,
                save: ActiveSave,
            }
            impl Drop for SaveCleanupGuard {
                fn drop(&mut self) {
                    let (mtx, _) = &*self.shared;
                    let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
                    if st
                        .active_saves
                        .get(&self.path)
                        .is_some_and(|a| a.id == self.save_id)
                    {
                        st.active_saves.remove(&self.path);
                    }
                    drop(st);
                    self.save.signal_done();
                }
            }

            let guard = SaveCleanupGuard {
                shared: Arc::clone(&shared_clone),
                path: path_owned.clone(),
                save_id,
                save: save_clone.clone(),
            };
            let (ok, msg) = save_rotation_lossless(&path_owned, steps);
            Self::on_worker_rotated(
                &shared_clone,
                path_owned,
                save_id,
                Some(save_clone),
                ok,
                msg,
            );
            drop(guard);
        });
        if !submitted {
            if st.active_saves.get(path).is_some_and(|a| a.id == save_id) {
                st.active_saves.remove(path);
            }
            save.signal_done();
        }

        st
    }

    fn on_worker_rotated(
        shared: &Arc<(Mutex<ManagerState>, Condvar)>,
        path: PathBuf,
        save_id: u64,
        save: Option<ActiveSave>,
        ok: bool,
        message: String,
    ) {
        let on_rot = {
            let (mtx, _) = &**shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if save_id != 0 && st.active_saves.get(&path).is_some_and(|a| a.id == save_id) {
                st.active_saves.remove(&path);
            }
            if st.shutting_down || st.is_shutdown {
                drop(st);
                if let Some(s) = save {
                    s.signal_done();
                }
                return;
            }
            let cb = st.callbacks.on_rotated.clone();

            if st.pending_rotations.contains_key(&path) && !st.rotation_timers.contains_key(&path) {
                st = Self::commit_rotation_locked(shared, st, &path, false);
            }
            if !st.active_saves.contains_key(&path)
                && st.deferred_load_path == path
                && st.deferred_load_generation == st.generation
            {
                let generation = st.generation;
                st.deferred_load_path.clear();
                Self::dispatch_load_locked(shared, &st, path.clone(), generation);
            }
            cb
        };
        // Signal completion BEFORE invoking user callback so callers waiting in `wait_for_save`
        // cannot deadlock with the callback thread.
        if let Some(s) = save {
            s.signal_done();
        }
        if let Some(cb) = on_rot {
            cb(&path, ok, &message);
        }
    }

    pub fn wait_for_save(&self, path: &Path, timeout_ms: u64) -> bool {
        let save = {
            let (mtx, _) = &*self.shared;
            let st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            match st.active_saves.get(path) {
                Some(s) => s.clone(),
                None => return true,
            }
        };
        let finished = save.wait_timeout(Duration::from_millis(timeout_ms));
        if finished {
            let (mtx, _) = &*self.shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.active_saves.get(path).is_some_and(|a| a.id == save.id) {
                st.active_saves.remove(path);
            }
        }
        finished
    }

    pub fn flush_pending_saves(&self, synchronous: bool) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        if synchronous && !st.active_saves.is_empty() {
            let active_paths: Vec<PathBuf> = st.active_saves.keys().cloned().collect();
            drop(st);
            for p in active_paths {
                self.wait_for_save(&p, 5000);
            }
            st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        }
        let pending_paths: Vec<PathBuf> = st.pending_rotations.keys().cloned().collect();
        for p in pending_paths {
            st = Self::commit_rotation_locked(&self.shared, st, &p, synchronous);
        }
    }

    pub fn cancel_active_load(&self) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        st.generation += 1;
        st.current_path.clear();
        st.deferred_load_path.clear();
    }

    pub fn invalidate(&self, path: &Path) {
        let (mtx, _) = &*self.shared;
        let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
        st.rotation_timers.remove(path);
        st.pending_rotations.remove(path);
        if st.deferred_load_path == path {
            st.deferred_load_path.clear();
        }
    }

    pub fn shutdown(&self) {
        // 1. Stop debounce thread and clear callbacks first so no timer races or post-close callbacks occur
        {
            let (mtx, cv) = &*self.shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            if st.shutting_down || st.is_shutdown {
                return;
            }
            st.shutting_down = true;
            st.stopping_debounce = true;
            st.callbacks = CacheCallbacks::default();
            st.generation += 1;
            st.current_path.clear();
            st.deferred_load_path.clear();
            cv.notify_all();
        }

        let handle = {
            let mut h = self
                .debounce_thread
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            h.take()
        };
        if let Some(h) = handle {
            let _ = h.join();
        }

        // 2. Synchronously wait for active async saves and flush remaining pending rotations
        self.flush_pending_saves(true);

        // 3. Mark fully shut down
        {
            let (mtx, _) = &*self.shared;
            let mut st = mtx.lock().unwrap_or_else(|e| e.into_inner());
            st.is_shutdown = true;
            st.rotation_timers.clear();
            st.pending_rotations.clear();
        }

        if let Some(ref pool) = self.owned_pool {
            pool.shutdown();
        }
    }
}

impl Drop for ImageCacheManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
