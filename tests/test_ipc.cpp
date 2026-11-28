#include <gtest/gtest.h>
#include "win32/ipc.hpp"

#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <mutex>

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
