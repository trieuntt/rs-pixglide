#pragma once

#include "core/types.hpp"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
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
// Initializes MTA COM once per worker thread for fast WIC operations.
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
    std::deque<std::function<void()>> queue_;
    std::vector<std::thread> workers_;
    bool stopping_ = false;
};

// Single-image async loader and serialized 500ms-debounced lossless rotation saver.
// All state touched by shared_pool worker lambdas lives in a shared_ptr<State> so closing
// one window while background tasks are in-flight can NEVER trigger Use-After-Free.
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

    struct State {
        WorkerPool* pool = nullptr;
        int debounce_ms = 500;

        std::mutex mutex;
        std::condition_variable debounce_cv;
        bool stopping_debounce = false;
        bool is_shutdown = false;

        Callbacks callbacks;
        std::filesystem::path current_path;
        uint64_t generation = 0;
        std::filesystem::path deferred_load_path;
        uint64_t deferred_load_generation = 0;

        std::map<std::filesystem::path, int> pending_rotations;
        std::map<std::filesystem::path, PendingTimer> rotation_timers;
        uint64_t save_seq = 0;
        std::map<std::filesystem::path, ActiveSave> active_saves;
    };

    static void dispatch_load_locked(const std::shared_ptr<State>& st, const std::filesystem::path& path, uint64_t gen);
    static void commit_rotation_locked(
        const std::shared_ptr<State>& st,
        const std::filesystem::path& path,
        bool synchronous,
        std::unique_lock<std::mutex>& lock
    );
    static void on_worker_loaded(const std::shared_ptr<State>& st, const std::filesystem::path& path, LoadedImage result, uint64_t gen);
    static void on_worker_rotated(
        const std::shared_ptr<State>& st,
        const std::filesystem::path& path,
        uint64_t save_id,
        bool ok,
        const std::string& message
    );

    void start_debounce_thread_locked();
    void debounce_loop();

    std::unique_ptr<WorkerPool> owned_pool_;
    std::shared_ptr<State> state_;
    std::thread debounce_thread_;
    bool debounce_thread_started_ = false;
};

} // namespace viewra
