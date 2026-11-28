#include "core/image_cache.hpp"
#include "core/image_loader.hpp"
#include "core/image_ops.hpp"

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
            for (;;) {
                std::function<void()> task;
                {
                    std::unique_lock<std::mutex> lock(mutex_);
                    cv_.wait(lock, [this]() { return stopping_ || !queue_.empty(); });
                    if (stopping_ && queue_.empty()) return;
                    task = std::move(queue_.front());
                    queue_.erase(queue_.begin());
                }
                if (task) task();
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
    : debounce_ms_(std::max(10, debounce_ms)) {
    if (shared_pool) {
        pool_ = shared_pool;
    } else {
        owned_pool_ = std::make_unique<WorkerPool>(2);
        pool_ = owned_pool_.get();
    }
}

ImageCacheManager::~ImageCacheManager() {
    shutdown();
}

void ImageCacheManager::set_callbacks(Callbacks cb) {
    std::lock_guard<std::mutex> lock(mutex_);
    callbacks_ = std::move(cb);
}

void ImageCacheManager::start_debounce_thread_locked() {
    if (debounce_thread_started_ || is_shutdown_) return;
    debounce_thread_started_ = true;
    debounce_thread_ = std::thread([this]() { debounce_loop(); });
}

void ImageCacheManager::debounce_loop() {
    std::unique_lock<std::mutex> lock(mutex_);
    while (!is_shutdown_) {
        if (rotation_timers_.empty()) {
            debounce_cv_.wait(lock, [this]() { return is_shutdown_ || !rotation_timers_.empty(); });
            continue;
        }
        auto next_tp = rotation_timers_.begin()->second.fire_at;
        for (const auto& [p, t] : rotation_timers_) {
            if (t.fire_at < next_tp) next_tp = t.fire_at;
        }
        debounce_cv_.wait_until(lock, next_tp);
        if (is_shutdown_) break;

        const auto now = std::chrono::steady_clock::now();
        std::vector<std::filesystem::path> due;
        for (const auto& [p, t] : rotation_timers_) {
            if (t.fire_at <= now) due.push_back(p);
        }
        for (const auto& p : due) {
            commit_rotation_locked(p, false, lock);
        }
    }
}

void ImageCacheManager::dispatch_load_locked(const std::filesystem::path& path, uint64_t gen) {
    pool_->submit([this, path, gen]() {
        {
            std::lock_guard<std::mutex> lock(mutex_);
            if (is_shutdown_ || generation_ != gen) return;
        }
        LoadedImage res = load_image_sync(path);
        on_worker_loaded(path, std::move(res), gen);
    });
}

void ImageCacheManager::load_image(const std::filesystem::path& path) {
    std::unique_lock<std::mutex> lock(mutex_);
    if (is_shutdown_) return;

    // Immediately flush any pending debounced rotations on previously viewed files
    std::vector<std::filesystem::path> other_pending;
    for (const auto& [p, steps] : pending_rotations_) {
        if (p != path) other_pending.push_back(p);
    }
    for (const auto& p : other_pending) {
        commit_rotation_locked(p, false, lock);
    }

    ++generation_;
    const uint64_t gen = generation_;
    current_path_ = path;

    if (active_saves_.find(path) != active_saves_.end()) {
        deferred_load_path_ = path;
        deferred_load_generation_ = gen;
        return;
    }

    deferred_load_path_.clear();
    dispatch_load_locked(path, gen);
}

void ImageCacheManager::on_worker_loaded(const std::filesystem::path& path, LoadedImage result, uint64_t gen) {
    std::function<void(const std::filesystem::path&, LoadedImage)> on_ok;
    std::function<void(const std::filesystem::path&, const std::string&)> on_err;
    int pending_steps = 0;

    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (is_shutdown_ || gen != generation_ || path != current_path_) {
            return;
        }
        auto it = pending_rotations_.find(path);
        if (it != pending_rotations_.end()) {
            pending_steps = ((it->second % 4) + 4) % 4;
        }
        on_ok = callbacks_.on_loaded;
        on_err = callbacks_.on_failed;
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
    std::lock_guard<std::mutex> lock(mutex_);
    if (is_shutdown_) return;
    const int steps = ((delta_cw % 4) + 4) % 4;
    if (steps == 0) return;

    int acc = ((pending_rotations_[path] + steps) % 4 + 4) % 4;
    pending_rotations_[path] = acc;
    rotation_timers_[path] = PendingTimer{
        std::chrono::steady_clock::now() + std::chrono::milliseconds(debounce_ms_)
    };
    start_debounce_thread_locked();
    debounce_cv_.notify_all();
}

void ImageCacheManager::commit_rotation_locked(
    const std::filesystem::path& path,
    bool synchronous,
    std::unique_lock<std::mutex>& lock
) {
    rotation_timers_.erase(path);

    if (!synchronous && active_saves_.find(path) != active_saves_.end()) {
        return;
    }

    auto pit = pending_rotations_.find(path);
    if (pit == pending_rotations_.end()) return;
    const int steps = ((pit->second % 4) + 4) % 4;
    pending_rotations_.erase(pit);
    if (steps == 0) return;

    if (synchronous) {
        ActiveSave wait_target;
        bool has_active = false;
        auto ait = active_saves_.find(path);
        if (ait != active_saves_.end()) {
            wait_target = ait->second;
            has_active = true;
        }
        lock.unlock();
        if (has_active) {
            std::unique_lock<std::mutex> dl(*wait_target.done_mtx);
            wait_target.done_cv->wait_for(dl, std::chrono::milliseconds(5000), [&]() { return *wait_target.done; });
        }
        auto [ok, msg] = save_rotation_lossless(path, steps);
        on_worker_rotated(path, 0, ok, msg);
        lock.lock();
        return;
    }

    const uint64_t save_id = ++save_seq_;
    ActiveSave save;
    save.id = save_id;
    active_saves_[path] = save;

    pool_->submit([this, path, steps, save_id, save]() {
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
        {
            std::lock_guard<std::mutex> dl(*save.done_mtx);
            *save.done = true;
        }
        save.done_cv->notify_all();
        on_worker_rotated(path, save_id, ok, msg);
    });
}

void ImageCacheManager::on_worker_rotated(
    const std::filesystem::path& path,
    uint64_t save_id,
    bool ok,
    const std::string& message
) {
    std::function<void(const std::filesystem::path&, bool, const std::string&)> on_rot;
    {
        std::unique_lock<std::mutex> lock(mutex_);
        if (save_id != 0) {
            auto it = active_saves_.find(path);
            if (it != active_saves_.end() && it->second.id == save_id) {
                active_saves_.erase(it);
            }
        }
        if (is_shutdown_) return;
        on_rot = callbacks_.on_rotated;

        // If more rotations accumulated while this write was in-flight (and timer already fired), flush next
        if (pending_rotations_.find(path) != pending_rotations_.end() &&
            rotation_timers_.find(path) == rotation_timers_.end()) {
            commit_rotation_locked(path, false, lock);
        } else if (deferred_load_path_ == path && deferred_load_generation_ == generation_) {
            deferred_load_path_.clear();
            dispatch_load_locked(path, generation_);
        }
    }
    if (on_rot) on_rot(path, ok, message);
}

bool ImageCacheManager::wait_for_save(const std::filesystem::path& path, int timeout_ms) {
    ActiveSave save;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        auto it = active_saves_.find(path);
        if (it == active_saves_.end()) return true;
        save = it->second;
    }
    std::unique_lock<std::mutex> dl(*save.done_mtx);
    bool finished = save.done_cv->wait_for(
        dl, std::chrono::milliseconds(std::max(0, timeout_ms)), [&]() { return *save.done; });
    if (finished) {
        std::lock_guard<std::mutex> lock(mutex_);
        auto it = active_saves_.find(path);
        if (it != active_saves_.end() && it->second.id == save.id) {
            active_saves_.erase(it);
        }
    }
    return finished;
}

void ImageCacheManager::flush_pending_saves(bool synchronous) {
    std::unique_lock<std::mutex> lock(mutex_);
    if (synchronous && !active_saves_.empty()) {
        std::vector<std::filesystem::path> active_paths;
        for (const auto& [p, _] : active_saves_) active_paths.push_back(p);
        lock.unlock();
        for (const auto& p : active_paths) wait_for_save(p, 5000);
        lock.lock();
    }
    std::vector<std::filesystem::path> pending_paths;
    for (const auto& [p, _] : pending_rotations_) pending_paths.push_back(p);
    for (const auto& p : pending_paths) {
        commit_rotation_locked(p, synchronous, lock);
    }
}

void ImageCacheManager::cancel_active_load() {
    std::lock_guard<std::mutex> lock(mutex_);
    ++generation_;
    current_path_.clear();
    deferred_load_path_.clear();
}

void ImageCacheManager::invalidate(const std::filesystem::path& path) {
    std::lock_guard<std::mutex> lock(mutex_);
    rotation_timers_.erase(path);
    pending_rotations_.erase(path);
    if (deferred_load_path_ == path) {
        deferred_load_path_.clear();
    }
}

void ImageCacheManager::shutdown() {
    flush_pending_saves(true);
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (is_shutdown_) return;
        is_shutdown_ = true;
        ++generation_;
        current_path_.clear();
        deferred_load_path_.clear();
        rotation_timers_.clear();
        pending_rotations_.clear();
        callbacks_ = {};
    }
    debounce_cv_.notify_all();
    if (debounce_thread_.joinable()) {
        debounce_thread_.join();
    }
    if (owned_pool_) {
        owned_pool_->shutdown();
    }
}

} // namespace viewra
