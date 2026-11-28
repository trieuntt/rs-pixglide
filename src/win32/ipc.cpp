#include "win32/ipc.hpp"
#include "win32/win_utils.hpp"

#include <sddl.h>

#include <algorithm>
#include <fstream>
#include <vector>

namespace viewra::win32 {
namespace {

std::filesystem::path pid_file_path(const std::wstring& server_name) {
    return std::filesystem::temp_directory_path() / (server_name + L".pid");
}

std::wstring pipe_full_path(const std::wstring& server_name) {
    return L"\\\\.\\pipe\\" + server_name;
}

void allow_primary_foreground(const std::wstring& server_name) {
    DWORD pid = 0;
    std::ifstream in(pid_file_path(server_name));
    if (in >> pid && pid > 0) {
        if (::AllowSetForegroundWindow(pid)) return;
    }
    ::AllowSetForegroundWindow(ASFW_ANY);
}

// Build a Windows SECURITY_ATTRIBUTES granting GENERIC_ALL exclusively to the current user SID.
struct CurrentUserSecurityAttributes {
    SECURITY_ATTRIBUTES sa{};
    PSECURITY_DESCRIPTOR sd = nullptr;
    bool valid = false;

    CurrentUserSecurityAttributes() {
        HANDLE token = nullptr;
        if (!::OpenProcessToken(::GetCurrentProcess(), TOKEN_QUERY, &token)) return;
        UniqueHandle tok_guard(token);

        DWORD needed = 0;
        ::GetTokenInformation(token, TokenUser, nullptr, 0, &needed);
        if (needed == 0) return;
        std::vector<uint8_t> buf(needed);
        if (!::GetTokenInformation(token, TokenUser, buf.data(), needed, &needed)) return;

        auto* tu = reinterpret_cast<TOKEN_USER*>(buf.data());
        LPWSTR sid_str = nullptr;
        if (!::ConvertSidToStringSidW(tu->User.Sid, &sid_str) || !sid_str) return;
        std::wstring sddl = L"D:(A;;GA;;;" + std::wstring(sid_str) + L")";
        ::LocalFree(sid_str);

        if (::ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) {
            sa.nLength = sizeof(SECURITY_ATTRIBUTES);
            sa.lpSecurityDescriptor = sd;
            sa.bInheritHandle = FALSE;
            valid = true;
        }
    }

    ~CurrentUserSecurityAttributes() {
        if (sd) ::LocalFree(sd);
    }

    SECURITY_ATTRIBUTES* get() noexcept { return valid ? &sa : nullptr; }
};

// Synchronously cancel and drain an in-flight overlapped IRP so the kernel NEVER writes
// completion status into a destroyed stack OVERLAPPED or buffer.
void cancel_and_drain_io(HANDLE hPipe, OVERLAPPED& ov) noexcept {
    ::CancelIoEx(hPipe, &ov);
    DWORD dummy = 0;
    ::GetOverlappedResult(hPipe, &ov, &dummy, TRUE);
}

std::string json_escape_utf8(std::string_view s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", c);
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    return out;
}

bool parse_hex4(std::string_view s, size_t pos, unsigned int& out) noexcept {
    if (pos + 4 > s.size()) return false;
    unsigned int val = 0;
    for (int k = 0; k < 4; ++k) {
        char h = s[pos + k];
        val <<= 4;
        if (h >= '0' && h <= '9') val |= static_cast<unsigned int>(h - '0');
        else if (h >= 'a' && h <= 'f') val |= static_cast<unsigned int>(h - 'a' + 10);
        else if (h >= 'A' && h <= 'F') val |= static_cast<unsigned int>(h - 'A' + 10);
        else return false;
    }
    out = val;
    return true;
}

void append_utf8_codepoint(std::string& res, uint32_t cp) {
    if (cp < 0x80u) {
        res.push_back(static_cast<char>(cp));
    } else if (cp < 0x800u) {
        res.push_back(static_cast<char>(0xC0u | (cp >> 6)));
        res.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else if (cp < 0x10000u) {
        res.push_back(static_cast<char>(0xE0u | (cp >> 12)));
        res.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        res.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else if (cp <= 0x10FFFFu) {
        res.push_back(static_cast<char>(0xF0u | (cp >> 18)));
        res.push_back(static_cast<char>(0x80u | ((cp >> 12) & 0x3Fu)));
        res.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        res.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    }
}

bool parse_json_path_field(std::string_view line, std::string& out_path) {
    const size_t key_pos = line.find("\"path\"");
    if (key_pos == std::string_view::npos) return false;
    const size_t colon = line.find(':', key_pos + 6);
    if (colon == std::string_view::npos) return false;
    size_t i = colon + 1;
    while (i < line.size() && (line[i] == ' ' || line[i] == '\t')) ++i;
    if (i >= line.size() || line[i] != '"') return false;
    ++i;
    std::string res;
    while (i < line.size()) {
        char c = line[i++];
        if (c == '"') {
            out_path = std::move(res);
            return true;
        }
        if (c == '\\' && i < line.size()) {
            char esc = line[i++];
            switch (esc) {
                case '"': res.push_back('"'); break;
                case '\\': res.push_back('\\'); break;
                case '/': res.push_back('/'); break;
                case 'b': res.push_back('\b'); break;
                case 'f': res.push_back('\f'); break;
                case 'n': res.push_back('\n'); break;
                case 'r': res.push_back('\r'); break;
                case 't': res.push_back('\t'); break;
                case 'u': {
                    unsigned int cp = 0;
                    if (parse_hex4(line, i, cp)) {
                        i += 4;
                        // Combine UTF-16 surrogate pairs for non-BMP characters (e.g. emoji in filenames)
                        if (cp >= 0xD800u && cp <= 0xDBFFu &&
                            i + 6 <= line.size() && line[i] == '\\' && line[i + 1] == 'u') {
                            unsigned int low = 0;
                            if (parse_hex4(line, i + 2, low) && low >= 0xDC00u && low <= 0xDFFFu) {
                                i += 6;
                                uint32_t full = 0x10000u + (((cp - 0xD800u) << 10) | (low - 0xDC00u));
                                append_utf8_codepoint(res, full);
                                break;
                            }
                        }
                        append_utf8_codepoint(res, cp);
                    }
                    break;
                }
                default: res.push_back(esc); break;
            }
        } else {
            res.push_back(c);
        }
    }
    return false;
}

} // namespace

std::wstring default_ipc_server_name() {
    wchar_t buf[256]{};
    DWORD len = 256;
    std::wstring raw = L"user";
    if (::GetUserNameW(buf, &len) && len > 1) {
        raw.assign(buf, len - 1);
    }
    std::wstring safe;
    safe.reserve(raw.size());
    for (wchar_t ch : raw) {
        if ((ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z') || (ch >= L'0' && ch <= L'9') || ch == L'_') {
            safe.push_back(ch);
        } else {
            safe.push_back(L'_');
        }
    }
    if (safe.empty()) safe = L"user";
    return L"Viewra_IPC_" + safe;
}

bool try_send_to_primary(
    const std::wstring& server_name,
    const std::optional<std::filesystem::path>& file_path,
    int timeout_ms
) {
    const std::wstring pipe_name = pipe_full_path(server_name);
    const ULONGLONG deadline = ::GetTickCount64() + static_cast<ULONGLONG>(std::max(100, timeout_ms));

    HANDLE hPipe = INVALID_HANDLE_VALUE;
    for (;;) {
        hPipe = ::CreateFileW(
            pipe_name.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
            OPEN_EXISTING, FILE_FLAG_OVERLAPPED, nullptr);
        if (hPipe != INVALID_HANDLE_VALUE) break;

        const DWORD err = ::GetLastError();
        if (err == ERROR_PIPE_BUSY) {
            const ULONGLONG now = ::GetTickCount64();
            if (now >= deadline) return false;
            const DWORD remain = static_cast<DWORD>(std::min<ULONGLONG>(deadline - now, 250ULL));
            if (!::WaitNamedPipeW(pipe_name.c_str(), remain)) {
                if (::GetTickCount64() >= deadline) return false;
            }
            continue;
        }
        return false;
    }

    UniqueHandle guard(hPipe);
    allow_primary_foreground(server_name);

    std::string path_utf8;
    if (file_path.has_value() && !file_path->empty()) {
        std::error_code ec;
        auto resolved = std::filesystem::weakly_canonical(*file_path, ec);
        path_utf8 = wide_to_utf8(ec ? file_path->wstring() : resolved.wstring());
    }
    std::string payload = "{\"path\":\"" + json_escape_utf8(path_utf8) + "\"}\n";

    UniqueHandle ev(::CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!ev) return false;

    OVERLAPPED ov{};
    ov.hEvent = ev.get();
    DWORD written = 0;
    if (!::WriteFile(hPipe, payload.data(), static_cast<DWORD>(payload.size()), &written, &ov)) {
        if (::GetLastError() != ERROR_IO_PENDING) return false;
        if (::WaitForSingleObject(ev.get(), static_cast<DWORD>(timeout_ms)) != WAIT_OBJECT_0) {
            cancel_and_drain_io(hPipe, ov);
            return false;
        }
        if (!::GetOverlappedResult(hPipe, &ov, &written, FALSE) || written == 0) return false;
    }

    ::ResetEvent(ev.get());
    ov = {};
    ov.hEvent = ev.get();
    char ack_buf[32]{};
    DWORD got = 0;
    bool read_ok = false;
    if (::ReadFile(hPipe, ack_buf, sizeof(ack_buf) - 1, &got, &ov)) {
        read_ok = true;
    } else if (::GetLastError() == ERROR_IO_PENDING) {
        if (::WaitForSingleObject(ev.get(), static_cast<DWORD>(timeout_ms)) == WAIT_OBJECT_0) {
            read_ok = ::GetOverlappedResult(hPipe, &ov, &got, FALSE) != 0;
        } else {
            cancel_and_drain_io(hPipe, ov);
        }
    }
    if (!read_ok || got == 0) return false;
    std::string_view ack(ack_buf, got);
    return ack.find("OK") != std::string_view::npos;
}

// ---------------------------------------------------------------------------
// PrimaryElectionLock
// ---------------------------------------------------------------------------

PrimaryElectionLock::PrimaryElectionLock(std::wstring server_name)
    : server_name_(std::move(server_name)) {}

PrimaryElectionLock::~PrimaryElectionLock() {
    unlock();
}

bool PrimaryElectionLock::try_lock() {
    if (locked_) return true;
    CurrentUserSecurityAttributes sec;
    std::wstring mutex_name = L"Local\\" + server_name_ + L"_PrimaryMutex";
    HANDLE h = ::CreateMutexW(sec.get(), FALSE, mutex_name.c_str());
    if (!h) return false;
    DWORD wait = ::WaitForSingleObject(h, 0);
    if (wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED) {
        mutex_ = h;
        locked_ = true;
        std::ofstream out(pid_file_path(server_name_), std::ios::trunc);
        out << ::GetCurrentProcessId();
        return true;
    }
    ::CloseHandle(h);
    return false;
}

void PrimaryElectionLock::unlock() {
    if (mutex_) {
        if (locked_) {
            ::ReleaseMutex(mutex_);
            std::error_code ec;
            std::filesystem::remove(pid_file_path(server_name_), ec);
        }
        ::CloseHandle(mutex_);
        mutex_ = nullptr;
    }
    locked_ = false;
}

// ---------------------------------------------------------------------------
// IpcServer
// ---------------------------------------------------------------------------

IpcServer::IpcServer(std::wstring server_name, OpenCallback on_open)
    : server_name_(std::move(server_name)), on_open_(std::move(on_open)) {}

IpcServer::~IpcServer() {
    stop();
}

bool IpcServer::start() {
    if (running_.load()) return true;
    stop_event_ = ::CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!stop_event_) return false;
    running_.store(true);
    listener_ = std::thread([this]() { listen_loop(); });
    return true;
}

void IpcServer::stop() {
    if (!running_.exchange(false)) return;
    if (stop_event_) ::SetEvent(stop_event_);
    if (listener_.joinable()) listener_.join();
    if (stop_event_) {
        ::CloseHandle(stop_event_);
        stop_event_ = nullptr;
    }
}

void IpcServer::listen_loop() {
    const std::wstring pipe_name = pipe_full_path(server_name_);
    UniqueHandle io_event(::CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!io_event) return;

    CurrentUserSecurityAttributes sec;

    // Keep the named pipe instance alive across connections via DisconnectNamedPipe
    // so concurrent Explorer multi-select launches see ERROR_PIPE_BUSY instead of ERROR_FILE_NOT_FOUND.
    HANDLE hPipe = INVALID_HANDLE_VALUE;
    while (running_.load()) {
        if (hPipe == INVALID_HANDLE_VALUE) {
            hPipe = ::CreateNamedPipeW(
                pipe_name.c_str(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                sec.get()
            );
            if (hPipe == INVALID_HANDLE_VALUE) {
                if (::WaitForSingleObject(stop_event_, 50) == WAIT_OBJECT_0) break;
                continue;
            }
        }

        ::ResetEvent(io_event.get());
        OVERLAPPED ov{};
        ov.hEvent = io_event.get();

        bool connected = false;
        if (::ConnectNamedPipe(hPipe, &ov)) {
            connected = true;
        } else {
            DWORD err = ::GetLastError();
            if (err == ERROR_PIPE_CONNECTED) {
                connected = true;
            } else if (err == ERROR_IO_PENDING) {
                HANDLE waits[2] = {stop_event_, io_event.get()};
                DWORD w = ::WaitForMultipleObjects(2, waits, FALSE, INFINITE);
                if (w == WAIT_OBJECT_0) {
                    cancel_and_drain_io(hPipe, ov);
                    break;
                }
                if (w == WAIT_OBJECT_0 + 1) {
                    DWORD dummy = 0;
                    connected = ::GetOverlappedResult(hPipe, &ov, &dummy, FALSE) != 0;
                }
            } else {
                // Pipe broken; recreate cleanly
                ::CloseHandle(hPipe);
                hPipe = INVALID_HANDLE_VALUE;
                continue;
            }
        }

        if (!connected || !running_.load()) {
            ::DisconnectNamedPipe(hPipe);
            continue;
        }

        std::string buf;
        char chunk[1024];
        for (;;) {
            ::ResetEvent(io_event.get());
            ov = {};
            ov.hEvent = io_event.get();
            DWORD got = 0;
            bool ok = ::ReadFile(hPipe, chunk, sizeof(chunk), &got, &ov) != 0;
            if (!ok) {
                if (::GetLastError() == ERROR_IO_PENDING) {
                    HANDLE waits[2] = {stop_event_, io_event.get()};
                    DWORD w = ::WaitForMultipleObjects(2, waits, FALSE, 1500);
                    if (w == WAIT_OBJECT_0 + 1) {
                        ok = ::GetOverlappedResult(hPipe, &ov, &got, FALSE) != 0;
                    } else {
                        cancel_and_drain_io(hPipe, ov);
                        break;
                    }
                } else {
                    break;
                }
            }
            if (!ok || got == 0) break;
            buf.append(chunk, got);
            if (buf.find('\n') != std::string::npos || buf.size() > 65536) break;
        }

        if (!buf.empty()) {
            const char ack[] = "OK\n";
            ::ResetEvent(io_event.get());
            ov = {};
            ov.hEvent = io_event.get();
            DWORD written = 0;
            if (!::WriteFile(hPipe, ack, 3, &written, &ov) && ::GetLastError() == ERROR_IO_PENDING) {
                if (::WaitForSingleObject(io_event.get(), 500) != WAIT_OBJECT_0) {
                    cancel_and_drain_io(hPipe, ov);
                } else {
                    ::GetOverlappedResult(hPipe, &ov, &written, FALSE);
                }
            }
            ::FlushFileBuffers(hPipe);
            ::DisconnectNamedPipe(hPipe);
            handle_payload(buf);
        } else {
            ::DisconnectNamedPipe(hPipe);
        }
    }

    if (hPipe != INVALID_HANDLE_VALUE) {
        ::CloseHandle(hPipe);
    }
}

void IpcServer::handle_payload(const std::string& raw) {
    size_t start = 0;
    while (start < raw.size()) {
        size_t nl = raw.find('\n', start);
        std::string_view line = (nl == std::string::npos)
                                    ? std::string_view(raw).substr(start)
                                    : std::string_view(raw).substr(start, nl - start);
        start = (nl == std::string::npos) ? raw.size() : (nl + 1);

        std::string path_utf8;
        if (!parse_json_path_field(line, path_utf8)) continue;
        if (!on_open_) continue;

        if (path_utf8.empty()) {
            on_open_(std::nullopt);
        } else {
            std::filesystem::path p(utf8_to_wide(path_utf8));
            std::error_code ec;
            if (std::filesystem::is_regular_file(p, ec)) {
                on_open_(p);
            }
        }
    }
}

void activate_windows_window(HWND hwnd) {
    if (!hwnd || !::IsWindow(hwnd)) return;
    if (::IsIconic(hwnd)) {
        ::ShowWindow(hwnd, SW_RESTORE);
    }
    ::BringWindowToTop(hwnd);
    if (::SetForegroundWindow(hwnd)) return;

    HWND fg = ::GetForegroundWindow();
    if (!fg || fg == hwnd) return;
    DWORD fg_tid = ::GetWindowThreadProcessId(fg, nullptr);
    DWORD cur_tid = ::GetCurrentThreadId();
    if (fg_tid && fg_tid != cur_tid) {
        BOOL attached = ::AttachThreadInput(fg_tid, cur_tid, TRUE);
        ::BringWindowToTop(hwnd);
        ::SetForegroundWindow(hwnd);
        if (attached) {
            ::AttachThreadInput(fg_tid, cur_tid, FALSE);
        }
    }
}

} // namespace viewra::win32
