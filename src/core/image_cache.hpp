#pragma once

#include "core/types.hpp"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace viewra {

// Shared threadpool (2..4 worker threads) shared across all open windows in one process.
class WorkerPool {
public:
    explicit WorkerPool(int max_threads = 0);
    ~WorkerPool();

    WorkerPool(const WorkerPool&) = delete;
    WorkerPool& operator=(const WorkerPool&) = delete;

    void submit(std::function<void()> task);
    void shutdown();

private:
    std::mutex mutex_;
    std::condition_variable cv_;
    std::vector<std::function<void()>> queue_;
    std::vector<std::thread> workers_;
    bool stopping_ = false;
};

// Single-image async loader and serialized 500ms-debounced lossless rotation saver.
// Holds zero duplicate image copies in RAM so opening 10-20 windows stays ultra-light.
class ImageCacheManager {
public:
    struct Callbacks {
        std::function<void(const std::filesystem::path&, LoadedImage)> on_loaded;
        std::function<void(const std::filesystem::path&, const std::string&)> on_failed;
        std::function<void(const std::filesystem::path&, bool, const std::string&)> on_rotated;
    };

    explicit ImageCacheManager(
        WorkerPool* shared_pool = nullptr,
        int debounce_ms = 500
    );
    ~ImageCacheManager();

    ImageCacheManager(const ImageCacheManager&) = delete;
    ImageCacheManager& operator=(const ImageCacheManager&) = delete;

    void set_callbacks(Callbacks cb);

    void load_image(const std::filesystem::path& path);
    void request_rotation(const std::filesystem::path& path, int delta_cw);
    bool wait_for_save(const std::filesystem::path& path, int timeout_ms = 3000);
    void flush_pending_saves(bool synchronous = false);
    void cancel_active_load();
    void invalidate(const std::filesystem::path& path);
    void shutdown();

private:
    struct ActiveSave {
        uint64_t id = 0;
        std::shared_ptr<std::mutex> done_mtx = std::make_shared<std::mutex>();
        std::shared_ptr<std::condition_variable> done_cv = std::make_shared<std::condition_variable>();
        std::shared_ptr<bool> done = std::make_shared<bool>(false);
    };

    struct PendingTimer {
        std::chrono::steady_clock::time_point fire_at;
    };

    void start_debounce_thread_locked();
    void debounce_loop();
    void dispatch_load_locked(const std::filesystem::path& path, uint64_t gen);
    void commit_rotation_locked(const std::filesystem::path& path, bool synchronous, std::unique_lock<std::mutex>& lock);
    void on_worker_loaded(const std::filesystem::path& path, LoadedImage result, uint64_t gen);
    void on_worker_rotated(const std::filesystem::path& path, uint64_t save_id, bool ok, const std::string& message);

    std::unique_ptr<WorkerPool> owned_pool_;
    WorkerPool* pool_ = nullptr;
    int debounce_ms_ = 500;

    std::mutex mutex_;
    std::condition_variable debounce_cv_;
    std::thread debounce_thread_;
    bool debounce_thread_started_ = false;
    bool is_shutdown_ = false;

    Callbacks callbacks_;
    std::filesystem::path current_path_;
    uint64_t generation_ = 0;
    std::filesystem::path deferred_load_path_;
    uint64_t deferred_load_generation_ = 0;

    std::map<std::filesystem::path, int> pending_rotations_;
    std::map<std::filesystem::path, PendingTimer> rotation_timers_;
    uint64_t save_seq_ = 0;
    std::map<std::filesystem::path, ActiveSave> active_saves_;
};

} // namespace viewra
