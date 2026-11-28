#pragma once

#include <windows.h>

#include <atomic>
#include <filesystem>
#include <functional>
#include <optional>
#include <string>
#include <thread>

namespace viewra::win32 {

// Per-user Windows named-pipe identifier: "Viewra_IPC_<safe_user>"
std::wstring default_ipc_server_name();

// Forward an open request to an already-running primary Viewra process.
// Waits for "OK\n" ACK so payload is never truncated when the secondary exits immediately.
bool try_send_to_primary(
    const std::wstring& server_name,
    const std::optional<std::filesystem::path>& file_path,
    int timeout_ms = 1500
);

// Primary-election mutex + PID file so concurrent Explorer launches coalesce into one process.
class PrimaryElectionLock {
public:
    explicit PrimaryElectionLock(std::wstring server_name);
    ~PrimaryElectionLock();

    PrimaryElectionLock(const PrimaryElectionLock&) = delete;
    PrimaryElectionLock& operator=(const PrimaryElectionLock&) = delete;

    bool try_lock();
    void unlock();
    [[nodiscard]] bool is_locked() const noexcept { return locked_; }

private:
    std::wstring server_name_;
    HANDLE mutex_ = nullptr;
    bool locked_ = false;
};

// Async Named Pipe server receiving {"path": "..."}\n lines and acknowledging with "OK\n".
class IpcServer {
public:
    using OpenCallback = std::function<void(const std::optional<std::filesystem::path>&)>;

    IpcServer(std::wstring server_name, OpenCallback on_open);
    ~IpcServer();

    IpcServer(const IpcServer&) = delete;
    IpcServer& operator=(const IpcServer&) = delete;

    bool start();
    void stop();

private:
    void listen_loop();
    void handle_payload(const std::string& raw);

    std::wstring server_name_;
    OpenCallback on_open_;
    HANDLE stop_event_ = nullptr;
    std::thread listener_;
    std::atomic<bool> running_{false};
};

// Ensure a top-level HWND actually takes Windows foreground focus.
void activate_windows_window(HWND hwnd);

} // namespace viewra::win32
