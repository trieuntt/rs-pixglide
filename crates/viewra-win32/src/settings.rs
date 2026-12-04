use std::cell::RefCell;
use std::rc::Rc;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_DWORD, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RegCreateKeyExW, RegGetValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT;
use windows::core::PCWSTR;

use crate::utils::{OwnedHKey, to_wide_null, wide_slice_to_string};

pub const DEFAULT_SETTINGS_ROOT: &str = r"Software\Viewra\Viewra";
const MAX_REG_STRING_BYTES: u32 = 1024 * 1024;

pub const THEME_SYSTEM: &str = "system";
pub const THEME_DARK: &str = "dark";
pub const THEME_LIGHT: &str = "light";

pub const WHEEL_ZOOM: &str = "zoom";
pub const WHEEL_NAVIGATE: &str = "navigate";

pub const BACKDROP_AUTO: &str = "auto";
pub const BACKDROP_BLACK: &str = "black";
pub const BACKDROP_GRAY18: &str = "gray18";
pub const BACKDROP_WHITE: &str = "white";
pub const BACKDROP_CHECKERBOARD: &str = "checkerboard";

const GEOMETRY_MAGIC: [u8; 4] = *b"VRW1";

fn normalize_backdrop(v: &str) -> &'static str {
    match v {
        BACKDROP_BLACK => BACKDROP_BLACK,
        BACKDROP_GRAY18 => BACKDROP_GRAY18,
        BACKDROP_WHITE => BACKDROP_WHITE,
        BACKDROP_CHECKERBOARD => BACKDROP_CHECKERBOARD,
        _ => BACKDROP_AUTO,
    }
}

fn normalize_theme(v: &str) -> &'static str {
    match v {
        THEME_DARK => THEME_DARK,
        THEME_LIGHT => THEME_LIGHT,
        _ => THEME_SYSTEM,
    }
}

fn normalize_wheel(v: &str) -> &'static str {
    match v {
        WHEEL_NAVIGATE => WHEEL_NAVIGATE,
        _ => WHEEL_ZOOM,
    }
}

type StringCallback = Rc<dyn Fn(&str) + 'static>;

/// Typed `HKCU\Software\Viewra\Viewra` persistence manager matching Viewra 1.0.0 registry schema
/// and Qt `QSettings` string-bool compatibility.
pub struct SettingsManager {
    root: String,
    theme_cbs: RefCell<Vec<StringCallback>>,
    wheel_cbs: RefCell<Vec<StringCallback>>,
}

impl SettingsManager {
    pub fn new(reg_root: impl Into<String>) -> Self {
        Self {
            root: reg_root.into(),
            theme_cbs: RefCell::new(Vec::new()),
            wheel_cbs: RefCell::new(Vec::new()),
        }
    }

    pub fn on_theme_changed<F>(&self, cb: F)
    where
        F: Fn(&str) + 'static,
    {
        self.theme_cbs.borrow_mut().push(Rc::new(cb));
    }

    pub fn on_wheel_action_changed<F>(&self, cb: F)
    where
        F: Fn(&str) + 'static,
    {
        self.wheel_cbs.borrow_mut().push(Rc::new(cb));
    }

    fn full_key(&self, subkey: &str) -> String {
        if subkey.is_empty() {
            self.root.clone()
        } else {
            format!("{}\\{subkey}", self.root)
        }
    }

    fn read_string(&self, subkey: &str, name: &str, default: &str) -> String {
        let wpath = to_wide_null(&self.full_key(subkey));
        let wname = to_wide_null(name);
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
        let mut bytes: u32 = 0;

        // SAFETY: Valid null-terminated UTF-16 strings; first call queries required byte size.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                PCWSTR(wname.as_ptr()),
                flags,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS
            || (bytes as usize) < std::mem::size_of::<u16>()
            || bytes > MAX_REG_STRING_BYTES
        {
            return default.to_string();
        }

        let u16_len = (bytes as usize).div_ceil(2);
        let mut buf = vec![0u16; u16_len];
        let mut buf_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is sized to `buf_bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                PCWSTR(wname.as_ptr()),
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut buf_bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return default.to_string();
        }
        buf.truncate((buf_bytes as usize) / 2);
        wide_slice_to_string(&buf)
    }

    fn write_string(&self, subkey: &str, name: &str, value: &str) {
        let wpath = to_wide_null(&self.full_key(subkey));
        let wname = to_wide_null(name);
        let wval = to_wide_null(value);
        let mut hkey = HKEY::default();

        // SAFETY: Valid null-terminated UTF-16 strings; `OwnedHKey` closes the created key on drop.
        unsafe {
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            ) != ERROR_SUCCESS
            {
                return;
            }
            let _guard = OwnedHKey(hkey);
            let byte_slice = std::slice::from_raw_parts(wval.as_ptr().cast::<u8>(), wval.len() * 2);
            let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_SZ, Some(byte_slice));
        }
    }

    fn read_bool(&self, subkey: &str, name: &str, default: bool) -> bool {
        let wpath = to_wide_null(&self.full_key(subkey));
        let wname = to_wide_null(name);
        let mut hkey = HKEY::default();

        // SAFETY: Standard HKCU read-only registry query with RAII `OwnedHKey`.
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return default;
            }
            let _guard = OwnedHKey(hkey);

            let mut val_type = REG_VALUE_TYPE(0);
            let mut bytes: u32 = 0;
            if RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut bytes),
            ) != ERROR_SUCCESS
            {
                return default;
            }

            if val_type == REG_DWORD && bytes == 4 {
                let mut v: u32 = 0;
                if RegQueryValueExW(
                    hkey,
                    PCWSTR(wname.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some((&mut v as *mut u32).cast::<u8>()),
                    Some(&mut bytes),
                ) == ERROR_SUCCESS
                {
                    return v != 0;
                }
            } else if (val_type == REG_SZ || val_type == REG_EXPAND_SZ) && bytes >= 2 {
                let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
                let mut buf_bytes = (buf.len() * 2) as u32;
                if RegQueryValueExW(
                    hkey,
                    PCWSTR(wname.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr().cast::<u8>()),
                    Some(&mut buf_bytes),
                ) == ERROR_SUCCESS
                {
                    buf.truncate((buf_bytes as usize) / 2);
                    let lower = wide_slice_to_string(&buf).to_ascii_lowercase();
                    match lower.as_str() {
                        "true" | "1" | "yes" | "on" => return true,
                        "false" | "0" | "no" | "off" => return false,
                        _ => {}
                    }
                }
            }
        }
        default
    }

    fn write_bool(&self, subkey: &str, name: &str, value: bool) {
        // Store as "true"/"false" REG_SZ for full compatibility with existing Viewra / QSettings entries
        self.write_string(subkey, name, if value { "true" } else { "false" });
    }

    fn read_binary(&self, subkey: &str, name: &str) -> Vec<u8> {
        let wpath = to_wide_null(&self.full_key(subkey));
        let wname = to_wide_null(name);
        let mut hkey = HKEY::default();

        // SAFETY: Standard HKCU binary value read with RAII `OwnedHKey`.
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                None,
                KEY_READ,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return Vec::new();
            }
            let _guard = OwnedHKey(hkey);

            let mut val_type = REG_VALUE_TYPE(0);
            let mut bytes: u32 = 0;
            if RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut bytes),
            ) != ERROR_SUCCESS
                || val_type != REG_BINARY
                || bytes == 0
            {
                return Vec::new();
            }

            let mut out = vec![0u8; bytes as usize];
            let mut buf_bytes = bytes;
            if RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut val_type),
                Some(out.as_mut_ptr()),
                Some(&mut buf_bytes),
            ) != ERROR_SUCCESS
            {
                return Vec::new();
            }
            out.truncate(buf_bytes as usize);
            out
        }
    }

    fn write_binary(&self, subkey: &str, name: &str, data: &[u8]) {
        let wpath = to_wide_null(&self.full_key(subkey));
        let wname = to_wide_null(name);
        let mut hkey = HKEY::default();

        // SAFETY: Standard HKCU binary value write with RAII `OwnedHKey`.
        unsafe {
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            ) != ERROR_SUCCESS
            {
                return;
            }
            let _guard = OwnedHKey(hkey);
            let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_BINARY, Some(data));
        }
    }

    pub fn theme_mode(&self) -> String {
        normalize_theme(&self.read_string("appearance", "theme", THEME_SYSTEM)).to_string()
    }

    pub fn set_theme_mode(&self, mode: &str) {
        let norm = normalize_theme(mode);
        if norm == self.theme_mode() {
            return;
        }
        self.write_string("appearance", "theme", norm);
        let cbs = self.theme_cbs.borrow().clone();
        for cb in cbs {
            cb(norm);
        }
    }

    pub fn remember_window_state(&self) -> bool {
        self.read_bool("window", "remember_state", false)
    }

    pub fn set_remember_window_state(&self, enabled: bool) {
        if enabled == self.remember_window_state() {
            return;
        }
        self.write_bool("window", "remember_state", enabled);
    }

    pub fn window_placement(&self) -> Option<WINDOWPLACEMENT> {
        let wp_size = std::mem::size_of::<WINDOWPLACEMENT>();
        let blob = self.read_binary("window", "geometry");
        if blob.len() != 4 + wp_size || blob[..4] != GEOMETRY_MAGIC {
            return None; // Safely ignores untagged legacy Qt QByteArray geometry blobs
        }
        let mut wp = WINDOWPLACEMENT::default();
        // SAFETY: `WINDOWPLACEMENT` is a plain POD Win32 struct (`#[repr(C)]`) and `blob[4..]` has exact size `wp_size`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                blob.as_ptr().add(4),
                (&mut wp as *mut WINDOWPLACEMENT).cast::<u8>(),
                wp_size,
            );
        }
        if wp.length as usize != wp_size {
            return None;
        }
        Some(wp)
    }

    pub fn set_window_placement(&self, wp: &WINDOWPLACEMENT) {
        let wp_size = std::mem::size_of::<WINDOWPLACEMENT>();
        let mut copy = *wp;
        copy.length = wp_size as u32;
        let mut blob = Vec::with_capacity(4 + wp_size);
        blob.extend_from_slice(&GEOMETRY_MAGIC);
        // SAFETY: `WINDOWPLACEMENT` is a `#[repr(C)]` POD struct; copying its initialized bytes into `blob`.
        let wp_bytes = unsafe {
            std::slice::from_raw_parts((&copy as *const WINDOWPLACEMENT).cast::<u8>(), wp_size)
        };
        blob.extend_from_slice(wp_bytes);
        self.write_binary("window", "geometry", &blob);
    }

    pub fn wheel_action(&self) -> String {
        normalize_wheel(&self.read_string("interaction", "wheel_action", WHEEL_ZOOM)).to_string()
    }

    pub fn set_wheel_action(&self, action: &str) {
        let norm = normalize_wheel(action);
        if norm == self.wheel_action() {
            return;
        }
        self.write_string("interaction", "wheel_action", norm);
        let cbs = self.wheel_cbs.borrow().clone();
        for cb in cbs {
            cb(norm);
        }
    }

    pub fn loop_navigation(&self) -> bool {
        self.read_bool("navigation", "loop", false)
    }

    pub fn set_loop_navigation(&self, enabled: bool) {
        if enabled == self.loop_navigation() {
            return;
        }
        self.write_bool("navigation", "loop", enabled);
    }

    pub fn confirm_delete(&self) -> bool {
        self.read_bool("behavior", "confirm_delete", true)
    }

    pub fn set_confirm_delete(&self, enabled: bool) {
        if enabled == self.confirm_delete() {
            return;
        }
        self.write_bool("behavior", "confirm_delete", enabled);
    }

    pub fn last_directory(&self) -> String {
        self.read_string("session", "last_directory", "")
    }

    pub fn set_last_directory(&self, dir: &str) {
        self.write_string("session", "last_directory", dir);
    }

    pub fn canvas_backdrop(&self) -> String {
        normalize_backdrop(&self.read_string("appearance", "canvas_backdrop", BACKDROP_AUTO))
            .to_string()
    }

    pub fn set_canvas_backdrop(&self, backdrop: &str) {
        let norm = normalize_backdrop(backdrop);
        if norm == self.canvas_backdrop() {
            return;
        }
        self.write_string("appearance", "canvas_backdrop", norm);
    }

    pub fn show_filmstrip(&self) -> bool {
        self.read_bool("appearance", "show_filmstrip", false)
    }

    pub fn set_show_filmstrip(&self, enabled: bool) {
        if enabled == self.show_filmstrip() {
            return;
        }
        self.write_bool("appearance", "show_filmstrip", enabled);
    }

    pub fn recent_files(&self) -> Vec<String> {
        let raw = self.read_string("session", "recent_files", "");
        raw.lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .take(6)
            .map(ToString::to_string)
            .collect()
    }

    pub fn push_recent_file(&self, path: &str) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        let stripped = trimmed
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"))
            .or_else(|| trimmed.strip_prefix(r"\\?\").map(ToString::to_string))
            .unwrap_or_else(|| trimmed.to_string());
        let normalized = stripped.replace('/', r"\");
        let mut items = self.recent_files();
        items.retain(|p| !p.replace('/', r"\").eq_ignore_ascii_case(&normalized));
        items.insert(0, normalized);
        items.truncate(6);
        self.write_string("session", "recent_files", &items.join("\n"));
    }

    pub fn clear_recent_files(&self) {
        self.write_string("session", "recent_files", "");
    }
}
