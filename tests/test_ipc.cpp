#include <gtest/gtest.h>
#include "win32/ipc.hpp"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <thread>
#include <vector>

namespace fs = std::filesystem;

TEST(IpcTest, NamedPipeRoundTripUnicodePathAndPrimaryLock) {
    const std::wstring pipe_name = L"Viewra_UnitTest_IPC_" + std::to_wstring(::GetCurrentProcessId());

    viewra::win32::PrimaryElectionLock lock1(pipe_name);
    viewra::win32::PrimaryElectionLock lock2(pipe_name);
    EXPECT_TRUE(lock1.try_lock());
    EXPECT_TRUE(lock1.is_locked());
    // Same thread owns Win32 mutex re-entrantly, so verify unlock restores clean state
    lock1.unlock();
    EXPECT_FALSE(lock1.is_locked());

    fs::path tmp_file = fs::temp_directory_path() / L"viewra_ipc_ảnh_test.png";
    { std::ofstream f(tmp_file); f << "x"; }

    std::mutex m;
    std::condition_variable cv;
    bool received = false;
    std::optional<fs::path> received_path;

    viewra::win32::IpcServer server(pipe_name, [&](const std::optional<fs::path>& p) {
        std::lock_guard<std::mutex> lk(m);
        received = true;
        received_path = p;
        cv.notify_all();
    });
    ASSERT_TRUE(server.start());
    std::this_thread::sleep_for(std::chrono::milliseconds(40));

    ASSERT_TRUE(viewra::win32::try_send_to_primary(pipe_name, tmp_file, 1500));
    {
        std::unique_lock<std::mutex> lk(m);
        ASSERT_TRUE(cv.wait_for(lk, std::chrono::seconds(3), [&]() { return received; }));
    }
    ASSERT_TRUE(received_path.has_value());
    EXPECT_EQ(received_path->filename().wstring(), L"viewra_ipc_ảnh_test.png");

    server.stop();
    std::error_code ec;
    fs::remove(tmp_file, ec);
}

TEST(IpcTest, ConcurrentBurstClientsAllDeliveredWithoutPipeGap) {
    const std::wstring pipe_name = L"Viewra_UnitTest_Burst_" + std::to_wstring(::GetCurrentProcessId());
    fs::path tmp_file = fs::temp_directory_path() / L"viewra_ipc_burst.png";
    { std::ofstream f(tmp_file); f << "x"; }

    constexpr int kClients = 8;
    std::mutex m;
    std::condition_variable cv;
    int received_count = 0;

    viewra::win32::IpcServer server(pipe_name, [&](const std::optional<fs::path>& p) {
        if (p.has_value()) {
            std::lock_guard<std::mutex> lk(m);
            ++received_count;
            cv.notify_all();
        }
    });
    ASSERT_TRUE(server.start());
    std::this_thread::sleep_for(std::chrono::milliseconds(40));

    // Launch 8 concurrent clients simulating Windows Explorer multi-select open
    std::vector<std::thread> clients;
    std::atomic<int> sent_ok{0};
    for (int i = 0; i < kClients; ++i) {
        clients.emplace_back([&]() {
            if (viewra::win32::try_send_to_primary(pipe_name, tmp_file, 3000)) {
                ++sent_ok;
            }
        });
    }
    for (auto& t : clients) t.join();

    {
        std::unique_lock<std::mutex> lk(m);
        cv.wait_for(lk, std::chrono::seconds(5), [&]() { return received_count >= kClients; });
    }
    EXPECT_EQ(sent_ok.load(), kClients);
    EXPECT_EQ(received_count, kClients);

    // Verify cross-thread PrimaryElectionLock contention
    viewra::win32::PrimaryElectionLock lock_main(pipe_name);
    ASSERT_TRUE(lock_main.try_lock());
    bool other_thread_acquired = true;
    std::thread contender([&]() {
        viewra::win32::PrimaryElectionLock lock_other(pipe_name);
        other_thread_acquired = lock_other.try_lock();
    });
    contender.join();
    EXPECT_FALSE(other_thread_acquired);
    lock_main.unlock();

    server.stop();
    std::error_code ec;
    fs::remove(tmp_file, ec);
}
