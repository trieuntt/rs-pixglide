use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Registry::{HKEY, RegCloseKey};
use windows::Win32::System::SystemInformation::OSVERSIONINFOEXW;
use windows::Win32::UI::Shell::{FOLDERID_Profile, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{PCSTR, PCWSTR};

/// Encodes a UTF-8 `&str` into a null-terminated UTF-16 `Vec<u16>`.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Encodes an `&OsStr` or `&Path` into a null-terminated UTF-16 `Vec<u16>`.
pub fn os_to_wide_null(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Decodes a UTF-16 slice (stopping at the first NUL if present) into a UTF-8 `String`.
pub fn wide_slice_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

/// RAII wrapper around a Win32 `HANDLE` calling `CloseHandle` on drop.
#[derive(Debug)]
pub struct OwnedHandle(pub HANDLE);

impl OwnedHandle {
    pub fn is_valid(&self) -> bool {
        !self.0.is_invalid() && !self.0.0.is_null()
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            // SAFETY: `self.0` is a valid owned Win32 kernel handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = INVALID_HANDLE_VALUE;
        }
    }
}

/// RAII wrapper around a Win32 `HKEY` calling `RegCloseKey` on drop.
#[derive(Debug)]
pub struct OwnedHKey(pub HKEY);

impl Drop for OwnedHKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an owned registry key handle opened via RegOpenKeyExW/RegCreateKeyExW.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
            self.0 = HKEY::default();
        }
    }
}

/// Returns the true Windows build number via `ntdll!RtlGetVersion` (unaffected by compatibility shims).
/// Cached once per process; defaults to `19041` (Win10 2004) on failure.
pub fn get_windows_build_number() -> u32 {
    static CACHED_BUILD: OnceLock<u32> = OnceLock::new();
    *CACHED_BUILD.get_or_init(|| {
        type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOEXW) -> i32;

        // SAFETY: `ntdll.dll` is permanently loaded in every Win32 process; `RtlGetVersion` takes a valid
        // `OSVERSIONINFOEXW` initialized with its struct size.
        unsafe {
            let ntdll_name = to_wide_null("ntdll.dll");
            let Ok(ntdll) = GetModuleHandleW(PCWSTR(ntdll_name.as_ptr())) else {
                return 19041;
            };
            let Some(proc_addr) = GetProcAddress(ntdll, PCSTR(c"RtlGetVersion".as_ptr().cast()))
            else {
                return 19041;
            };
            let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc_addr);
            let mut info = OSVERSIONINFOEXW {
                dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOEXW>() as u32,
                ..Default::default()
            };
            if rtl_get_version(&mut info) == 0 && info.dwBuildNumber > 0 {
                return info.dwBuildNumber;
            }
        }
        19041
    })
}

/// Returns the canonical path of the currently running executable.
pub fn get_current_exe_path() -> PathBuf {
    let mut buf = vec![0u16; 32768];
    // SAFETY: `buf` is a valid writable UTF-16 buffer of length `buf.len()`.
    let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return std::env::current_exe().unwrap_or_default();
    }
    let raw = PathBuf::from(wide_slice_to_string(&buf[..len]));
    dunce_canonicalize(&raw)
}

/// Canonicalizes a path if possible, stripping Win32 `\\?\` verbatim prefix for clean UI/IPC strings.
pub(crate) fn dunce_canonicalize(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(canon) => {
            let s = canon.to_string_lossy();
            if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{stripped}"))
            } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
                PathBuf::from(stripped)
            } else {
                canon
            }
        }
        Err(_) => path.to_path_buf(),
    }
}

/// Returns the current user's profile directory (`FOLDERID_Profile`), falling back to CWD or `C:\`.
pub fn get_user_home_dir() -> PathBuf {
    // SAFETY: `SHGetKnownFolderPath` allocates a wide string freed via `CoTaskMemFree`.
    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_Profile, KF_FLAG_DEFAULT, None) {
            let s = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0.cast()));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from(r"C:\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip_and_system_queries_work() {
        let s = "C:\\Ảnh\\PixGlide_テスト.png";
        let w = to_wide_null(s);
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(wide_slice_to_string(&w), s);

        let build = get_windows_build_number();
        assert!(build >= 10240, "unexpected build number: {build}");

        let exe = get_current_exe_path();
        assert!(!exe.as_os_str().is_empty());
        assert!(exe.exists());

        let home = get_user_home_dir();
        assert!(home.exists());
    }
}
