#include <gtest/gtest.h>
#include "core/image_cache.hpp"
#include "core/image_loader.hpp"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <mutex>

namespace fs = std::filesystem;

namespace {

viewra::ImageBuffer make_img(int w, int h) {
    auto b = viewra::ImageBuffer::allocate(w, h, false);
    std::fill(b.pixels.begin(), b.pixels.end(), static_cast<uint8_t>(200));
    return b;
}

} // namespace

TEST(ImageCache, AsyncLoadAndDebounceCoalesceFourRotationsToNoWrite) {
    fs::path dir = fs::temp_directory_path() / L"viewra_cache_test";
    std::error_code ec;
    fs::remove_all(dir, ec);
    fs::create_directories(dir);

    fs::path png = dir / L"sample.png";
    ASSERT_TRUE(viewra::save_image_to_path(make_img(40, 20), png).first);
    auto mtime_before = fs::last_write_time(png);

    viewra::ImageCacheManager cache(nullptr, 60);
    std::mutex m;
    std::condition_variable cv;
    bool loaded_ok = false;
    int loaded_w = 0;
    std::atomic<int> rot_callbacks{0};

    cache.set_callbacks({
        .on_loaded = [&](const fs::path&, viewra::LoadedImage img) {
            std::lock_guard<std::mutex> lk(m);
            loaded_ok = !img.image.empty();
            loaded_w = img.image.width;
            cv.notify_all();
        },
        .on_failed = [&](const fs::path&, const std::string&) {
            std::lock_guard<std::mutex> lk(m);
            cv.notify_all();
        },
        .on_rotated = [&](const fs::path&, bool, const std::string&) {
            ++rot_callbacks;
        }
    });

    cache.load_image(png);
    {
        std::unique_lock<std::mutex> lk(m);
        ASSERT_TRUE(cv.wait_for(lk, std::chrono::seconds(5), [&]() { return loaded_ok; }));
    }
    EXPECT_EQ(loaded_w, 40);

    // 4 x 90 deg CW = 360 deg -> coalesces to 0 steps, zero disk writes!
    for (int i = 0; i < 4; ++i) {
        cache.request_rotation(png, 1);
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(140));
    EXPECT_EQ(rot_callbacks.load(), 0);
    EXPECT_EQ(fs::last_write_time(png), mtime_before);

    // Single 90 deg rotation flushes cleanly on shutdown
    cache.request_rotation(png, 1);
    cache.shutdown();
    auto reloaded = viewra::load_image_sync(png);
    EXPECT_EQ(reloaded.image.width, 20);
    EXPECT_EQ(reloaded.image.height, 40);

    fs::remove_all(dir, ec);
}

TEST(ImageCache, SharedPoolSurvivesImmediateManagerDestructionWithoutUaf) {
    fs::path dir = fs::temp_directory_path() / L"viewra_cache_shared_uaf_test";
    std::error_code ec;
    fs::remove_all(dir, ec);
    fs::create_directories(dir);

    fs::path png = dir / L"big.png";
    ASSERT_TRUE(viewra::save_image_to_path(make_img(512, 512), png).first);

    viewra::WorkerPool shared_pool(4);
    std::atomic<int> callbacks_after_destroy{0};

    // Repeatedly queue loads on shared_pool and immediately destroy ImageCacheManager (simulates fast window close)
    for (int iter = 0; iter < 8; ++iter) {
        auto destroyed = std::make_shared<std::atomic<bool>>(false);
        {
            viewra::ImageCacheManager mgr(&shared_pool, 50);
            mgr.set_callbacks({
                .on_loaded = [destroyed, &callbacks_after_destroy](const fs::path&, viewra::LoadedImage) {
                    if (destroyed->load()) ++callbacks_after_destroy;
                },
                .on_failed = [destroyed, &callbacks_after_destroy](const fs::path&, const std::string&) {
                    if (destroyed->load()) ++callbacks_after_destroy;
                },
                .on_rotated = [destroyed, &callbacks_after_destroy](const fs::path&, bool, const std::string&) {
                    if (destroyed->load()) ++callbacks_after_destroy;
                }
            });
            mgr.load_image(png);
            mgr.shutdown();
            destroyed->store(true);
        }
    }

    shared_pool.shutdown();
    EXPECT_EQ(callbacks_after_destroy.load(), 0);
    fs::remove_all(dir, ec);
}
