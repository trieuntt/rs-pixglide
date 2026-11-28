#include "core/image_cache.hpp"
#include "core/image_loader.hpp"
#include "core/image_ops.hpp"

#include <windows.h>
#include <objbase.h>

#include <algorithm>

namespace viewra {

WorkerPool::WorkerPool(int max_threads) {
    int count = max_threads;
    if (count <= 0) {
        int hw = static_cast<int>(std::thread::hardware_concurrency());
        count = std::clamp(hw > 0 ? hw : 2, 2, 4);
    }
    workers_.reserve(static_cast<size_t>(count));
    for (int i = 0; i < count; ++i) {
        workers_.emplace_back([this]() {
            const HRESULT com_hr = ::CoInitializeEx(nullptr, COINIT_MULTITHREADED);
            const bool com_init = SUCCEEDED(com_hr);
            for (;;) {
                std::function<void()> task;
                {
                    std::unique_lock<std::mutex> lock(mutex_);
                    cv_.wait(lock, [this]() { return stopping_ || !queue_.empty(); });
                    if (stopping_ && queue_.empty()) break;
                    task = std::move(queue_.front());
                    queue_.pop_front();
                }
                if (task) {
                    try {
                        task();
                    } catch (...) {
                    }
                }
            }
            if (com_init) {
                ::CoUninitialize();
            }
        });
    }
}

WorkerPool::~WorkerPool() {
    shutdown();
}

void WorkerPool::submit(std::function<void()> task) {
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (stopping_) return;
        queue_.push_back(std::move(task));
    }
    cv_.notify_one();
}

void WorkerPool::shutdown() {
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (stopping_) return;
        stopping_ = true;
    }
    cv_.notify_all();
    for (auto& w : workers_) {
        if (w.joinable()) w.join();
    }
    workers_.clear();
}

// ---------------------------------------------------------------------------
// ImageCacheManager
// ---------------------------------------------------------------------------

ImageCacheManager::ImageCacheManager(WorkerPool* shared_pool, int debounce_ms)
    : state_(std::make_shared<State>()) {
    state_->debounce_ms = std::max(10, debounce_ms);
    if (shared_pool) {
        state_->pool = shared_pool;
    } else {
        owned_pool_ = std::make_unique<WorkerPool>(2);
        state_->pool = owned_pool_.get();
    }
}

ImageCacheManager::~ImageCacheManager() {
    shutdown();
}

void ImageCacheManager::set_callbacks(Callbacks cb) {
    std::lock_guard<std::mutex> lock(state_->mutex);
    if (state_->is_shutdown) return;
    state_->callbacks = std::move(cb);
}

void ImageCacheManager::start_debounce_thread_locked() {
    if (debounce_thread_started_ || state_->is_shutdown || state_->stopping_debounce) return;
    debounce_thread_started_ = true;
    debounce_thread_ = std::thread([this]() { debounce_loop(); });
}

void ImageCacheManager::debounce_loop() {
    auto st = state_;
    std::unique_lock<std::mutex> lock(st->mutex);
    while (!st->stopping_debounce && !st->is_shutdown) {
        if (st->rotation_timers.empty()) {
            st->debounce_cv.wait(lock, [&]() {
                return st->stopping_debounce || st->is_shutdown || !st->rotation_timers.empty();
            });
            continue;
        }
        auto next_tp = st->rotation_timers.begin()->second.fire_at;
        for (const auto& [p, t] : st->rotation_timers) {
            if (t.fire_at < next_tp) next_tp = t.fire_at;
        }
        st->debounce_cv.wait_until(lock, next_tp);
        if (st->stopping_debounce || st->is_shutdown) break;

        const auto now = std::chrono::steady_clock::now();
        std::vector<std::filesystem::path> due;
        for (const auto& [p, t] : st->rotation_timers) {
            if (t.fire_at <= now) due.push_back(p);
        }
        for (const auto& p : due) {
            commit_rotation_locked(st, p, false, lock);
        }
    }
}

void ImageCacheManager::dispatch_load_locked(const std::shared_ptr<State>& st, const std::filesystem::path& path, uint64_t gen) {
    if (!st->pool || st->is_shutdown) return;
    st->pool->submit([st, path, gen]() {
        {
            std::lock_guard<std::mutex> lock(st->mutex);
            if (st->is_shutdown || st->generation != gen) return;
        }
        LoadedImage res = load_image_sync(path);
        on_worker_loaded(st, path, std::move(res), gen);
    });
}

void ImageCacheManager::load_image(const std::filesystem::path& path) {
    std::unique_lock<std::mutex> lock(state_->mutex);
    if (state_->is_shutdown) return;

    // Immediately flush any pending debounced rotations on previously viewed files
    std::vector<std::filesystem::path> other_pending;
    for (const auto& [p, steps] : state_->pending_rotations) {
        if (p != path) other_pending.push_back(p);
    }
    for (const auto& p : other_pending) {
        commit_rotation_locked(state_, p, false, lock);
    }

    ++state_->generation;
    const uint64_t gen = state_->generation;
    state_->current_path = path;

    if (state_->active_saves.find(path) != state_->active_saves.end()) {
        state_->deferred_load_path = path;
        state_->deferred_load_generation = gen;
        return;
    }

    state_->deferred_load_path.clear();
    dispatch_load_locked(state_, path, gen);
}

void ImageCacheManager::on_worker_loaded(
    const std::shared_ptr<State>& st,
    const std::filesystem::path& path,
    LoadedImage result,
    uint64_t gen
) {
    std::function<void(const std::filesystem::path&, LoadedImage)> on_ok;
    std::function<void(const std::filesystem::path&, const std::string&)> on_err;
    int pending_steps = 0;

    {
        std::lock_guard<std::mutex> lock(st->mutex);
        if (st->is_shutdown || gen != st->generation || path != st->current_path) {
            return;
        }
        auto it = st->pending_rotations.find(path);
        if (it != st->pending_rotations.end()) {
            pending_steps = ((it->second % 4) + 4) % 4;
        }
        on_ok = st->callbacks.on_loaded;
        on_err = st->callbacks.on_failed;
    }

    if (pending_steps != 0 && !result.image.empty()) {
        result.image = rotate_buffer_90(result.image, pending_steps);
        if (result.metadata.has_value() && (pending_steps % 2 == 1)) {
            std::swap(result.metadata->width, result.metadata->height);
        }
    }

    if (!result.error.empty()) {
        if (on_err) on_err(path, result.error);
    } else {
        if (on_ok) on_ok(path, std::move(result));
    }
}

void ImageCacheManager::request_rotation(const std::filesystem::path& path, int delta_cw) {
    std::lock_guard<std::mutex> lock(state_->mutex);
    if (state_->is_shutdown) return;
    const int steps = ((delta_cw % 4) + 4) % 4;
    if (steps == 0) return;

    int acc = ((state_->pending_rotations[path] + steps) % 4 + 4) % 4;
    state_->pending_rotations[path] = acc;
    state_->rotation_timers[path] = PendingTimer{
        std::chrono::steady_clock::now() + std::chrono::milliseconds(state_->debounce_ms)
    };
    start_debounce_thread_locked();
    state_->debounce_cv.notify_all();
}

void ImageCacheManager::commit_rotation_locked(
    const std::shared_ptr<State>& st,
    const std::filesystem::path& path,
    bool synchronous,
    std::unique_lock<std::mutex>& lock
) {
    st->rotation_timers.erase(path);

    if (!synchronous && st->active_saves.find(path) != st->active_saves.end()) {
        return;
    }

    auto pit = st->pending_rotations.find(path);
    if (pit == st->pending_rotations.end()) return;
    const int steps = ((pit->second % 4) + 4) % 4;
    st->pending_rotations.erase(pit);
    if (steps == 0) return;

    if (synchronous) {
        ActiveSave wait_target;
        bool has_active = false;
        auto ait = st->active_saves.find(path);
        if (ait != st->active_saves.end()) {
            wait_target = ait->second;
            has_active = true;
        }
        lock.unlock();
        if (has_active) {
            std::unique_lock<std::mutex> dl(*wait_target.done_mtx);
            wait_target.done_cv->wait_for(dl, std::chrono::milliseconds(5000), [&]() { return *wait_target.done; });
        }
        auto [ok, msg] = save_rotation_lossless(path, steps);
        on_worker_rotated(st, path, 0, ok, msg);
        lock.lock();
        return;
    }

    if (!st->pool || st->is_shutdown) return;

    const uint64_t save_id = ++st->save_seq;
    ActiveSave save;
    save.id = save_id;
    st->active_saves[path] = save;

    st->pool->submit([st, path, steps, save_id, save]() {
        bool ok = false;
        std::string msg;
        try {
            auto res = save_rotation_lossless(path, steps);
            ok = res.first;
            msg = std::move(res.second);
        } catch (...) {
            ok = false;
            msg = "Unexpected rotation save error.";
        }
        // Update shared state and invoke callback BEFORE signalling save.done so shutdown/wait_for_save
        // sees a fully completed transition.
        on_worker_rotated(st, path, save_id, ok, msg);
        {
            std::lock_guard<std::mutex> dl(*save.done_mtx);
            *save.done = true;
        }
        save.done_cv->notify_all();
    });
}

void ImageCacheManager::on_worker_rotated(
    const std::shared_ptr<State>& st,
    const std::filesystem::path& path,
    uint64_t save_id,
    bool ok,
    const std::string& message
) {
    std::function<void(const std::filesystem::path&, bool, const std::string&)> on_rot;
    {
        std::unique_lock<std::mutex> lock(st->mutex);
        if (save_id != 0) {
            auto it = st->active_saves.find(path);
            if (it != st->active_saves.end() && it->second.id == save_id) {
                st->active_saves.erase(it);
            }
        }
        if (st->is_shutdown) return;
        on_rot = st->callbacks.on_rotated;

        if (st->pending_rotations.find(path) != st->pending_rotations.end() &&
            st->rotation_timers.find(path) == st->rotation_timers.end()) {
            commit_rotation_locked(st, path, false, lock);
        } else if (st->deferred_load_path == path && st->deferred_load_generation == st->generation) {
            st->deferred_load_path.clear();
            dispatch_load_locked(st, path, st->generation);
        }
    }
    if (on_rot) on_rot(path, ok, message);
}

bool ImageCacheManager::wait_for_save(const std::filesystem::path& path, int timeout_ms) {
    ActiveSave save;
    {
        std::lock_guard<std::mutex> lock(state_->mutex);
        auto it = state_->active_saves.find(path);
        if (it == state_->active_saves.end()) return true;
        save = it->second;
    }
    std::unique_lock<std::mutex> dl(*save.done_mtx);
    bool finished = save.done_cv->wait_for(
        dl, std::chrono::milliseconds(std::max(0, timeout_ms)), [&]() { return *save.done; });
    if (finished) {
        std::lock_guard<std::mutex> lock(state_->mutex);
        auto it = state_->active_saves.find(path);
        if (it != state_->active_saves.end() && it->second.id == save.id) {
            state_->active_saves.erase(it);
        }
    }
    return finished;
}

void ImageCacheManager::flush_pending_saves(bool synchronous) {
    std::unique_lock<std::mutex> lock(state_->mutex);
    if (synchronous && !state_->active_saves.empty()) {
        std::vector<std::filesystem::path> active_paths;
        for (const auto& [p, _] : state_->active_saves) active_paths.push_back(p);
        lock.unlock();
        for (const auto& p : active_paths) wait_for_save(p, 5000);
        lock.lock();
    }
    std::vector<std::filesystem::path> pending_paths;
    for (const auto& [p, _] : state_->pending_rotations) pending_paths.push_back(p);
    for (const auto& p : pending_paths) {
        commit_rotation_locked(state_, p, synchronous, lock);
    }
}

void ImageCacheManager::cancel_active_load() {
    std::lock_guard<std::mutex> lock(state_->mutex);
    ++state_->generation;
    state_->current_path.clear();
    state_->deferred_load_path.clear();
}

void ImageCacheManager::invalidate(const std::filesystem::path& path) {
    std::lock_guard<std::mutex> lock(state_->mutex);
    state_->rotation_timers.erase(path);
    state_->pending_rotations.erase(path);
    if (state_->deferred_load_path == path) {
        state_->deferred_load_path.clear();
    }
}

void ImageCacheManager::shutdown() {
    // 1. Stop debounce thread and clear UI callbacks FIRST so no timer races or post-close UI callbacks occur
    {
        std::lock_guard<std::mutex> lock(state_->mutex);
        if (state_->is_shutdown) return;
        state_->stopping_debounce = true;
        state_->callbacks = {};
        ++state_->generation;
        state_->current_path.clear();
        state_->deferred_load_path.clear();
    }
    state_->debounce_cv.notify_all();
    if (debounce_thread_.joinable()) {
        debounce_thread_.join();
    }

    // 2. Synchronously wait for any active async saves and flush remaining pending rotations to disk
    flush_pending_saves(true);

    // 3. Mark fully shut down (shared_ptr<State> remains valid for any lingering shared_pool worker lambdas)
    {
        std::lock_guard<std::mutex> lock(state_->mutex);
        state_->is_shutdown = true;
        state_->rotation_timers.clear();
        state_->pending_rotations.clear();
    }

    if (owned_pool_) {
        owned_pool_->shutdown();
    }
}

} // namespace viewra
