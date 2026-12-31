use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LocalFree,
    WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentProcessId,
    GetCurrentThreadId, INFINITE, OpenProcessToken, ReleaseMutex, ResetEvent, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::WindowsProgramming::GetUserNameW;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, IsWindow, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

use crate::utils::{OwnedHandle, dunce_canonicalize, to_wide_null, wide_slice_to_string};

fn pid_file_path(server_name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{server_name}.pid"))
}

fn pipe_full_path(server_name: &str) -> String {
    format!(r"\\.\pipe\{server_name}")
}

fn allow_primary_foreground(server_name: &str) {
    if let Ok(text) = std::fs::read_to_string(pid_file_path(server_name))
        && let Ok(pid) = text.trim().parse::<u32>()
        && pid > 0
    {
        // SAFETY: `AllowSetForegroundWindow` accepts any PID safely.
        if unsafe { AllowSetForegroundWindow(pid).is_ok() } {
            return;
        }
    }
    // SAFETY: `ASFW_ANY` is a documented Win32 sentinel value.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Builds a Windows `SECURITY_ATTRIBUTES` granting `GENERIC_ALL` exclusively to the current user SID.
struct CurrentUserSecurityAttributes {
    sa: SECURITY_ATTRIBUTES,
    sd: PSECURITY_DESCRIPTOR,
    valid: bool,
}

impl CurrentUserSecurityAttributes {
    fn new() -> Self {
        let mut out = Self {
            sa: SECURITY_ATTRIBUTES::default(),
            sd: PSECURITY_DESCRIPTOR::default(),
            valid: false,
        };

        // SAFETY: Standard Win32 token query + SDDL conversion; all allocated handles/buffers are freed cleanly.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return out;
            }
            let _tok_guard = OwnedHandle(token);

            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                return out;
            }
            let mut buf = vec![0usize; (needed as usize).div_ceil(std::mem::size_of::<usize>())];
            if GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
            .is_err()
            {
                return out;
            }

            let tu = &*(buf.as_ptr().cast::<TOKEN_USER>());
            let mut sid_str = PWSTR::null();
            if ConvertSidToStringSidW(tu.User.Sid, &mut sid_str).is_err() || sid_str.0.is_null() {
                return out;
            }
            let sid_rust = sid_str.to_string().unwrap_or_default();
            let _ = LocalFree(Some(HLOCAL(sid_str.0.cast())));
            if sid_rust.is_empty() {
                return out;
            }

            let sddl = to_wide_null(&format!("D:(A;;GA;;;{sid_rust})"));
            let mut sd = PSECURITY_DESCRIPTOR::default();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
            {
                out.sd = sd;
                out.sa.nLength = std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32;
                out.sa.lpSecurityDescriptor = sd.0;
                out.sa.bInheritHandle = BOOL(0);
                out.valid = true;
            }
        }
        out
    }

    fn as_ptr(&self) -> Option<*const SECURITY_ATTRIBUTES> {
        if self.valid {
            Some(&self.sa as *const SECURITY_ATTRIBUTES)
        } else {
            None
        }
    }
}

impl Drop for CurrentUserSecurityAttributes {
    fn drop(&mut self) {
        if !self.sd.0.is_null() {
            // SAFETY: `self.sd` was allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.sd.0)));
            }
            self.sd = PSECURITY_DESCRIPTOR::default();
        }
    }
}

/// Synchronously cancels and drains an in-flight overlapped IRP so the kernel NEVER writes
/// completion status into a destroyed stack `OVERLAPPED` or buffer.
fn cancel_and_drain_io(hpipe: HANDLE, ov: &mut OVERLAPPED) {
    // SAFETY: `hpipe` is an open overlapped pipe handle and `ov` is live on stack until drained.
    unsafe {
        let _ = CancelIoEx(hpipe, Some(ov as *const OVERLAPPED));
        let mut dummy = 0u32;
        let _ = GetOverlappedResult(hpipe, ov, &mut dummy, true);
    }
}

fn json_escape_utf8(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0C' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn parse_hex4(bytes: &[u8], pos: usize) -> Option<u32> {
    if pos + 4 > bytes.len() {
        return None;
    }
    let mut val = 0u32;
    for &b in &bytes[pos..pos + 4] {
        val <<= 4;
        val |= match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'a'..=b'f' => u32::from(b - b'a' + 10),
            b'A'..=b'F' => u32::from(b - b'A' + 10),
            _ => return None,
        };
    }
    Some(val)
}

fn parse_json_path_field(line: &str) -> Option<String> {
    let key_pos = line.find("\"path\"")?;
    let colon = line[key_pos + 6..].find(':')? + key_pos + 6;
    let bytes = line.as_bytes();
    let mut i = colon + 1;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;

    let mut raw_out: Vec<u8> = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b == b'"' {
            return String::from_utf8(raw_out).ok();
        }
        if b == b'\\' && i < bytes.len() {
            let esc = bytes[i];
            i += 1;
            match esc {
                b'"' => raw_out.push(b'"'),
                b'\\' => raw_out.push(b'\\'),
                b'/' => raw_out.push(b'/'),
                b'b' => raw_out.push(0x08),
                b'f' => raw_out.push(0x0C),
                b'n' => raw_out.push(b'\n'),
                b'r' => raw_out.push(b'\r'),
                b't' => raw_out.push(b'\t'),
                b'u' => {
                    let cp = parse_hex4(bytes, i)?;
                    i += 4;
                    let mut full_cp = cp;
                    if (0xD800..=0xDBFF).contains(&cp)
                        && i + 6 <= bytes.len()
                        && bytes[i] == b'\\'
                        && bytes[i + 1] == b'u'
                        && let Some(low) = parse_hex4(bytes, i + 2)
                        && (0xDC00..=0xDFFF).contains(&low)
                    {
                        i += 6;
                        full_cp = 0x10000 + (((cp - 0xD800) << 10) | (low - 0xDC00));
                    }
                    if let Some(ch) = char::from_u32(full_cp) {
                        let mut utf8_buf = [0u8; 4];
                        raw_out.extend_from_slice(ch.encode_utf8(&mut utf8_buf).as_bytes());
                    }
                }
                other => raw_out.push(other),
            }
        } else {
            raw_out.push(b);
        }
    }
    None
}

/// Returns the per-user Windows Named Pipe identifier: `"PixGlide_IPC_<safe_user>"`.
pub fn default_ipc_server_name() -> String {
    let mut buf = [0u16; 257];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is a writable UTF-16 buffer of length `len`.
    let raw = unsafe {
        if GetUserNameW(Some(PWSTR(buf.as_mut_ptr())), &mut len).is_ok() && len > 1 {
            wide_slice_to_string(&buf[..(len as usize - 1)])
        } else {
            "user".to_string()
        }
    };

    let mut safe = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            safe.push(ch);
        } else {
            safe.push('_');
        }
    }
    if safe.is_empty() {
        safe.push_str("user");
    }
    format!("PixGlide_IPC_{safe}")
}

/// Forwards an open request to an already-running primary PixGlide process.
/// Waits for `"OK\n"` ACK so payload is never truncated when the secondary process exits immediately.
pub fn try_send_to_primary(server_name: &str, file_path: Option<&Path>, timeout_ms: u32) -> bool {
    let pipe_wide = to_wide_null(&pipe_full_path(server_name));
    let timeout = timeout_ms.max(100);
    // SAFETY: `GetTickCount64` is a thread-safe monotonic millisecond counter.
    let deadline = unsafe { GetTickCount64() }.saturating_add(u64::from(timeout));

    let hpipe = loop {
        // SAFETY: Valid null-terminated pipe path; overlapped handle managed via `OwnedHandle`.
        let res = unsafe {
            CreateFileW(
                PCWSTR(pipe_wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        match res {
            Ok(h) if !h.is_invalid() => break h,
            _ => {
                // SAFETY: Reading thread-local last Win32 error after failed `CreateFileW`.
                let err = unsafe { GetLastError() };
                if err == ERROR_PIPE_BUSY {
                    let now = unsafe { GetTickCount64() };
                    if now >= deadline {
                        return false;
                    }
                    let remain = (deadline - now).min(250) as u32;
                    // SAFETY: Valid null-terminated pipe path.
                    let waited = unsafe { WaitNamedPipeW(PCWSTR(pipe_wide.as_ptr()), remain) };
                    if !waited.as_bool() && unsafe { GetTickCount64() } >= deadline {
                        return false;
                    }
                    continue;
                }
                return false;
            }
        }
    };
    let _pipe_guard = OwnedHandle(hpipe);
    allow_primary_foreground(server_name);

    let path_utf8 = match file_path {
        Some(p) if !p.as_os_str().is_empty() => {
            dunce_canonicalize(p).to_string_lossy().into_owned()
        }
        _ => String::new(),
    };
    let payload = format!("{{\"path\":\"{}\"}}\n", json_escape_utf8(&path_utf8));

    // SAFETY: Creating an anonymous manual-reset Win32 event wrapped in `OwnedHandle`.
    let Ok(ev_raw) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        return false;
    };
    let ev = OwnedHandle(ev_raw);

    // Write complete JSON line with overlapped I/O within remaining overall deadline
    let payload_bytes = payload.as_bytes();
    let mut total_written = 0usize;
    while total_written < payload_bytes.len() {
        // SAFETY: `GetTickCount64` is a thread-safe monotonic clock.
        let now = unsafe { GetTickCount64() };
        if now >= deadline {
            return false;
        }
        let remain = (deadline - now).min(u64::from(u32::MAX)) as u32;
        let mut ov = OVERLAPPED {
            hEvent: ev.raw(),
            ..Default::default()
        };
        let mut chunk_written = 0u32;
        // SAFETY: `payload_bytes` and `ov` live until I/O completes or is cancelled & drained.
        // Passing `None` for `lpNumberOfBytesWritten` per MSDN `FILE_FLAG_OVERLAPPED` contract.
        unsafe {
            let _ = ResetEvent(ev.raw());
            let ok = if WriteFile(
                hpipe,
                Some(&payload_bytes[total_written..]),
                None,
                Some(&mut ov),
            )
            .is_ok()
            {
                GetOverlappedResult(hpipe, &ov, &mut chunk_written, true).is_ok()
            } else if GetLastError() == ERROR_IO_PENDING {
                if WaitForSingleObject(ev.raw(), remain) == WAIT_OBJECT_0 {
                    GetOverlappedResult(hpipe, &ov, &mut chunk_written, false).is_ok()
                } else {
                    cancel_and_drain_io(hpipe, &mut ov);
                    false
                }
            } else {
                false
            };
            if !ok || chunk_written == 0 {
                return false;
            }
        }
        total_written += chunk_written as usize;
    }

    // Read "OK\n" ACK with overlapped I/O within remaining overall deadline
    let mut ack_acc = Vec::<u8>::with_capacity(32);
    let mut ack_chunk = [0u8; 32];
    while ack_acc.len() < 32 {
        // SAFETY: `GetTickCount64` is a thread-safe monotonic clock.
        let now = unsafe { GetTickCount64() };
        if now >= deadline {
            break;
        }
        let remain = (deadline - now).min(u64::from(u32::MAX)) as u32;
        let mut ov = OVERLAPPED {
            hEvent: ev.raw(),
            ..Default::default()
        };
        let mut got = 0u32;
        // SAFETY: `ack_chunk` and `ov` live until I/O completes or is cancelled & drained.
        let read_ok = unsafe {
            let _ = ResetEvent(ev.raw());
            if ReadFile(hpipe, Some(&mut ack_chunk), None, Some(&mut ov)).is_ok() {
                GetOverlappedResult(hpipe, &ov, &mut got, true).is_ok()
            } else if GetLastError() == ERROR_IO_PENDING {
                if WaitForSingleObject(ev.raw(), remain) == WAIT_OBJECT_0 {
                    GetOverlappedResult(hpipe, &ov, &mut got, false).is_ok()
                } else {
                    cancel_and_drain_io(hpipe, &mut ov);
                    false
                }
            } else {
                false
            }
        };
        if !read_ok || got == 0 {
            break;
        }
        ack_acc.extend_from_slice(&ack_chunk[..got as usize]);
        if ack_acc.contains(&b'\n') {
            break;
        }
    }

    if ack_acc.is_empty() {
        return false;
    }
    let ack = String::from_utf8_lossy(&ack_acc);
    ack.contains("OK")
}

// ---------------------------------------------------------------------------
// PrimaryElectionLock
// ---------------------------------------------------------------------------

/// Primary-election named mutex + PID file so concurrent Explorer launches coalesce into one process.
pub struct PrimaryElectionLock {
    server_name: String,
    mutex: Option<HANDLE>,
    locked: bool,
}

impl PrimaryElectionLock {
    pub fn new(server_name: impl Into<String>) -> Self {
        Self {
            server_name: server_name.into(),
            mutex: None,
            locked: false,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn try_lock(&mut self) -> bool {
        if self.locked {
            return true;
        }
        let sec = CurrentUserSecurityAttributes::new();
        let mutex_name = to_wide_null(&format!(r"Local\{}_PrimaryMutex", self.server_name));

        // SAFETY: Valid security attributes and null-terminated mutex name.
        unsafe {
            let Ok(h) = CreateMutexW(sec.as_ptr(), false, PCWSTR(mutex_name.as_ptr())) else {
                return false;
            };
            let wait = WaitForSingleObject(h, 0);
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                self.mutex = Some(h);
                self.locked = true;
                let pid = GetCurrentProcessId();
                let _ = std::fs::write(pid_file_path(&self.server_name), pid.to_string());
                return true;
            }
            let _ = CloseHandle(h);
        }
        false
    }

    pub fn unlock(&mut self) {
        if let Some(h) = self.mutex.take() {
            // SAFETY: `h` is a valid mutex handle owned by `self`.
            unsafe {
                if self.locked {
                    let _ = std::fs::remove_file(pid_file_path(&self.server_name));
                    let _ = ReleaseMutex(h);
                }
                let _ = CloseHandle(h);
            }
        }
        self.locked = false;
    }
}

impl Drop for PrimaryElectionLock {
    fn drop(&mut self) {
        self.unlock();
    }
}

// ---------------------------------------------------------------------------
// IpcServer
// ---------------------------------------------------------------------------

pub type OpenCallback = Arc<dyn Fn(Option<PathBuf>) + Send + Sync + 'static>;

/// Raw Win32 event handle wrapper that is safe to pass to the IPC listener thread.
struct SendHandle(HANDLE);
// SAFETY: Win32 Event kernel handles (`HANDLE`) are thread-safe to wait on and signal across threads.
unsafe impl Send for SendHandle {}
// SAFETY: Win32 Event kernel handles (`HANDLE`) can be signaled safely from any thread.
unsafe impl Sync for SendHandle {}

impl Drop for SendHandle {
    fn drop(&mut self) {
        if !self.0.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `SendHandle` owns this Win32 kernel handle for its lifetime.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Async Named Pipe server receiving `{"path": "..."}\n` lines and acknowledging with `"OK\n"`.
pub struct IpcServer {
    server_name: String,
    on_open: OpenCallback,
    stop_event: Option<Arc<SendHandle>>,
    listener: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl IpcServer {
    pub fn new(server_name: impl Into<String>, on_open: OpenCallback) -> Self {
        Self {
            server_name: server_name.into(),
            on_open,
            stop_event: None,
            listener: None,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn start(&mut self) -> bool {
        if self.running.load(Ordering::SeqCst) {
            return true;
        }
        // SAFETY: Creating an anonymous manual-reset stop event.
        let Ok(ev) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
            return false;
        };
        let stop_ev = Arc::new(SendHandle(ev));
        self.stop_event = Some(Arc::clone(&stop_ev));
        self.running.store(true, Ordering::SeqCst);

        let server_name = self.server_name.clone();
        let on_open = Arc::clone(&self.on_open);
        let running = Arc::clone(&self.running);

        self.listener = Some(thread::spawn(move || {
            listen_loop(&server_name, &on_open, &running, stop_ev.0);
        }));
        true
    }

    pub fn stop(&mut self) {
        if !self.running.swap(false, Ordering::SeqCst) {
            return;
        }
        if let Some(ref ev) = self.stop_event {
            // SAFETY: Signals the valid stop event to wake the listener thread immediately.
            unsafe {
                let _ = SetEvent(ev.0);
            }
        }
        if let Some(handle) = self.listener.take() {
            let _ = handle.join();
        }
        let _ = self.stop_event.take();
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn listen_loop(
    server_name: &str,
    on_open: &OpenCallback,
    running: &Arc<AtomicBool>,
    stop_event: HANDLE,
) {
    let pipe_wide = to_wide_null(&pipe_full_path(server_name));
    // SAFETY: Creating manual-reset I/O completion event wrapped in `OwnedHandle`.
    let Ok(io_raw) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
        return;
    };
    let io_event = OwnedHandle(io_raw);
    let sec = CurrentUserSecurityAttributes::new();

    // Keep the named pipe instance alive across connections via DisconnectNamedPipe
    // so concurrent Explorer multi-select launches see ERROR_PIPE_BUSY instead of ERROR_FILE_NOT_FOUND.
    // Wrapped in `Option<OwnedHandle>` so even an unwind closes the handle cleanly.
    let mut hpipe_guard: Option<OwnedHandle> = None;

    while running.load(Ordering::SeqCst) {
        // SAFETY: All Win32 pipe / overlapped operations check error codes and cancel+drain before stack unwinding.
        unsafe {
            if hpipe_guard.is_none() {
                let created = CreateNamedPipeW(
                    PCWSTR(pipe_wide.as_ptr()),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    4096,
                    4096,
                    0,
                    sec.as_ptr(),
                );
                if created == INVALID_HANDLE_VALUE || created.0.is_null() {
                    if WaitForSingleObject(stop_event, 50) == WAIT_OBJECT_0 {
                        break;
                    }
                    continue;
                }
                hpipe_guard = Some(OwnedHandle(created));
            }
            let hpipe = match hpipe_guard.as_ref() {
                Some(g) => g.raw(),
                None => continue,
            };

            let _ = ResetEvent(io_event.raw());
            let mut ov = OVERLAPPED {
                hEvent: io_event.raw(),
                ..Default::default()
            };

            let connected = if ConnectNamedPipe(hpipe, Some(&mut ov)).is_ok() {
                true
            } else {
                let err = GetLastError();
                if err == ERROR_PIPE_CONNECTED {
                    true
                } else if err == ERROR_IO_PENDING {
                    let waits = [stop_event, io_event.raw()];
                    let w = WaitForMultipleObjects(&waits, false, INFINITE);
                    if w == WAIT_OBJECT_0 {
                        cancel_and_drain_io(hpipe, &mut ov);
                        break;
                    }
                    if w.0 == WAIT_OBJECT_0.0 + 1 {
                        let mut dummy = 0u32;
                        GetOverlappedResult(hpipe, &ov, &mut dummy, false).is_ok()
                    } else {
                        cancel_and_drain_io(hpipe, &mut ov);
                        false
                    }
                } else {
                    hpipe_guard = None;
                    continue;
                }
            };

            if !connected || !running.load(Ordering::SeqCst) {
                let _ = DisconnectNamedPipe(hpipe);
                continue;
            }

            let mut buf = Vec::<u8>::new();
            let mut chunk = [0u8; 1024];
            loop {
                let _ = ResetEvent(io_event.raw());
                let mut ov = OVERLAPPED {
                    hEvent: io_event.raw(),
                    ..Default::default()
                };
                let mut got = 0u32;
                let ok = if ReadFile(hpipe, Some(&mut chunk), None, Some(&mut ov)).is_ok() {
                    GetOverlappedResult(hpipe, &ov, &mut got, true).is_ok()
                } else if GetLastError() == ERROR_IO_PENDING {
                    let waits = [stop_event, io_event.raw()];
                    let w = WaitForMultipleObjects(&waits, false, 1500);
                    if w.0 == WAIT_OBJECT_0.0 + 1 {
                        GetOverlappedResult(hpipe, &ov, &mut got, false).is_ok()
                    } else {
                        cancel_and_drain_io(hpipe, &mut ov);
                        false
                    }
                } else {
                    false
                };
                if !ok || got == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..got as usize]);
                if buf.contains(&b'\n') || buf.len() > 65536 {
                    break;
                }
            }

            if !buf.is_empty() && running.load(Ordering::SeqCst) {
                let ack = b"OK\n";
                let _ = ResetEvent(io_event.raw());
                let mut ov = OVERLAPPED {
                    hEvent: io_event.raw(),
                    ..Default::default()
                };
                let mut written = 0u32;
                if WriteFile(hpipe, Some(ack), None, Some(&mut ov)).is_ok() {
                    let _ = GetOverlappedResult(hpipe, &ov, &mut written, true);
                } else if GetLastError() == ERROR_IO_PENDING {
                    let waits = [stop_event, io_event.raw()];
                    if WaitForMultipleObjects(&waits, false, 500).0 != WAIT_OBJECT_0.0 + 1 {
                        cancel_and_drain_io(hpipe, &mut ov);
                    } else {
                        let _ = GetOverlappedResult(hpipe, &ov, &mut written, false);
                    }
                }
                // Wait briefly for the client to read the ACK and close its end instead of
                // blocking indefinitely in `FlushFileBuffers` on a stalled peer.
                let _ = ResetEvent(io_event.raw());
                let mut eof_ov = OVERLAPPED {
                    hEvent: io_event.raw(),
                    ..Default::default()
                };
                let mut eof_byte = [0u8; 1];
                let mut eof_got = 0u32;
                if ReadFile(hpipe, Some(&mut eof_byte), None, Some(&mut eof_ov)).is_ok() {
                    let _ = GetOverlappedResult(hpipe, &eof_ov, &mut eof_got, true);
                } else if GetLastError() == ERROR_IO_PENDING {
                    let waits = [stop_event, io_event.raw()];
                    if WaitForMultipleObjects(&waits, false, 250).0 != WAIT_OBJECT_0.0 + 1 {
                        cancel_and_drain_io(hpipe, &mut eof_ov);
                    } else {
                        let _ = GetOverlappedResult(hpipe, &eof_ov, &mut eof_got, false);
                    }
                }
                let _ = DisconnectNamedPipe(hpipe);
                let raw_str = String::from_utf8_lossy(&buf);
                handle_payload(&raw_str, on_open);
            } else {
                let _ = DisconnectNamedPipe(hpipe);
            }
        }
    }
}

fn handle_payload(raw: &str, on_open: &OpenCallback) {
    for line in raw.split('\n') {
        if line.is_empty() {
            continue;
        }
        let Some(path_utf8) = parse_json_path_field(line) else {
            continue;
        };
        if path_utf8.is_empty() {
            on_open(None);
        } else {
            let p = PathBuf::from(path_utf8);
            if p.is_file() {
                on_open(Some(p));
            }
        }
    }
}

/// Ensures a top-level `HWND` actually takes Windows foreground focus (with `AttachThreadInput` fallback).
pub fn activate_windows_window(hwnd: HWND) {
    // SAFETY: Validates `hwnd` with `IsWindow` before invoking Win32 focus APIs.
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(hwnd);
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == hwnd {
            return;
        }
        let fg_tid = GetWindowThreadProcessId(fg, None);
        let cur_tid = GetCurrentThreadId();
        if fg_tid != 0 && fg_tid != cur_tid {
            let attached = AttachThreadInput(fg_tid, cur_tid, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(fg_tid, cur_tid, false);
            }
        }
    }
}
