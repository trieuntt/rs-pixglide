use std::collections::BTreeSet;
use std::path::PathBuf;

use viewra_core::{SUPPORTED_EXTENSIONS, is_supported_extension, normalize_ext_lower};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
    REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCreateKeyExW, RegDeleteTreeW,
    RegDeleteValueW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, PWSTR};

use crate::utils::{OwnedHKey, get_current_exe_path, to_wide_null, wide_slice_to_string};

pub const DEFAULT_CLASSES_ROOT: &str = r"Software\Classes";
pub const CAPABILITIES_PATH: &str = r"Software\Viewra\Capabilities";
pub const REGISTERED_APPS_PATH: &str = r"Software\RegisteredApplications";
pub const EXPLORER_FILE_EXTS_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts";

fn normalize_ext_list(list: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for &raw in list {
        let ext = normalize_ext_lower(raw);
        if is_supported_extension(&ext) && seen.insert(ext.clone()) {
            out.push(ext);
        }
    }
    out
}

fn set_reg_sz(key_path: &str, value_name: &str, data: &str) {
    let wpath = to_wide_null(key_path);
    let wname = to_wide_null(value_name);
    let wdata = to_wide_null(data);
    let mut hkey = HKEY::default();

    // SAFETY: Valid null-terminated UTF-16 strings; `OwnedHKey` closes key on drop.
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
        let bytes = std::slice::from_raw_parts(wdata.as_ptr().cast::<u8>(), wdata.len() * 2);
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_SZ, Some(bytes));
    }
}

fn delete_reg_value(key_path: &str, value_name: &str) {
    let wpath = to_wide_null(key_path);
    let wname = to_wide_null(value_name);
    let mut hkey = HKEY::default();

    // SAFETY: Standard HKCU delete-value call with RAII `OwnedHKey`.
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wpath.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        ) == ERROR_SUCCESS
        {
            let _guard = OwnedHKey(hkey);
            let _ = RegDeleteValueW(hkey, PCWSTR(wname.as_ptr()));
        }
    }
}

fn delete_reg_tree(key_path: &str) {
    let wpath = to_wide_null(key_path);
    // SAFETY: Valid null-terminated HKCU subkey path.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wpath.as_ptr()));
    }
}

fn query_reg_sz(key_path: &str, value_name: &str) -> Option<String> {
    let wpath = to_wide_null(key_path);
    let wname = to_wide_null(value_name);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut bytes = 0u32;

    // SAFETY: Standard HKCU query-size + read-string pattern.
    unsafe {
        if RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(wpath.as_ptr()),
            PCWSTR(wname.as_ptr()),
            flags,
            None,
            None,
            Some(&mut bytes),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        if bytes == 0 {
            return Some(String::new());
        }
        if bytes > 1024 * 1024 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let mut buf_bytes = (buf.len() * 2) as u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(wpath.as_ptr()),
            PCWSTR(wname.as_ptr()),
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut buf_bytes),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        buf.truncate((buf_bytes as usize) / 2);
        Some(wide_slice_to_string(&buf))
    }
}

fn reg_value_exists(hive: HKEY, key_path: &str, value_name: &str) -> bool {
    let wpath = to_wide_null(key_path);
    let wname = to_wide_null(value_name);
    let mut hkey = HKEY::default();

    // SAFETY: Read-only registry existence check with RAII `OwnedHKey`.
    unsafe {
        if RegOpenKeyExW(hive, PCWSTR(wpath.as_ptr()), None, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let _guard = OwnedHKey(hkey);
        RegQueryValueExW(hkey, PCWSTR(wname.as_ptr()), None, None, None, None) == ERROR_SUCCESS
    }
}

fn reg_key_exists(hive: HKEY, key_path: &str) -> bool {
    let wpath = to_wide_null(key_path);
    let mut hkey = HKEY::default();

    // SAFETY: Read-only registry key open check with RAII `OwnedHKey`.
    unsafe {
        if RegOpenKeyExW(hive, PCWSTR(wpath.as_ptr()), None, KEY_READ, &mut hkey) == ERROR_SUCCESS {
            let _guard = OwnedHKey(hkey);
            true
        } else {
            false
        }
    }
}

/// Per-user HKCU Windows File Association (`Viewra.Image.<ext>`) and Explorer `"Open with"` manager.
pub struct FileAssociationManager {
    classes_root: String,
    prog_id: String,
    app_key_name: String,
    exe_path: PathBuf,
    manage_registered_apps: bool,
}

impl FileAssociationManager {
    pub fn new(classes_root: impl Into<String>, executable_path: Option<PathBuf>) -> Self {
        let classes_root = classes_root.into();
        let manage_registered_apps = classes_root == DEFAULT_CLASSES_ROOT;
        let exe_path = match executable_path {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => get_current_exe_path(),
        };
        Self {
            classes_root,
            prog_id: "Viewra.Image".to_string(),
            app_key_name: "Viewra.exe".to_string(),
            exe_path,
            manage_registered_apps,
        }
    }

    pub fn prog_id_for_ext(&self, ext: &str) -> String {
        let norm = normalize_ext_lower(ext);
        if let Some(stripped) = norm.strip_prefix('.')
            && !stripped.is_empty()
        {
            return format!("{}.{stripped}", self.prog_id);
        }
        self.prog_id.clone()
    }

    pub fn type_name_for_ext(ext: &str) -> String {
        let norm = normalize_ext_lower(ext);
        match norm.as_str() {
            ".jpg" => "JPG Image".into(),
            ".jpeg" => "JPEG Image".into(),
            ".jfif" => "JFIF Image".into(),
            ".png" => "PNG Image".into(),
            ".webp" => "WebP Image".into(),
            ".avif" => "AVIF Image".into(),
            ".jxl" => "JPEG XL Image".into(),
            ".svg" => "SVG Vector Image".into(),
            ".bmp" => "BMP Image".into(),
            ".tif" => "TIF Image".into(),
            ".tiff" => "TIFF Image".into(),
            ".gif" => "GIF Image".into(),
            ".ico" => "ICO Icon".into(),
            ".heic" => "HEIC Image".into(),
            ".heif" => "HEIF Image".into(),
            _ => {
                let upper = norm
                    .strip_prefix('.')
                    .filter(|s| !s.is_empty())
                    .unwrap_or("IMAGE")
                    .to_ascii_uppercase();
                format!("{upper} Image")
            }
        }
    }

    pub fn open_command(&self) -> String {
        format!("\"{}\" \"%1\"", self.exe_path.display())
    }

    fn icon_location(&self) -> String {
        if self.exe_path.as_os_str().is_empty() {
            String::new()
        } else {
            format!("\"{}\",0", self.exe_path.display())
        }
    }

    /// Syncs exact File Association and Explorer `"Open with"` sets to HKCU (no admin rights required).
    pub fn apply_associations(
        &self,
        associated_extensions: &[&str],
        open_with_extensions: &[&str],
    ) -> (Vec<String>, Vec<String>) {
        if self.exe_path.as_os_str().is_empty() {
            return (Vec::new(), Vec::new());
        }

        let assoc_list = normalize_ext_list(associated_extensions);
        let ow_list = normalize_ext_list(open_with_extensions);
        let assoc_set: BTreeSet<&str> = assoc_list.iter().map(String::as_str).collect();
        let ow_set: BTreeSet<&str> = ow_list.iter().map(String::as_str).collect();

        let cmd = self.open_command();
        let icon = self.icon_location();

        // Clean legacy generic ProgId
        delete_reg_tree(&format!("{}\\{}", self.classes_root, self.prog_id));

        for ext in SUPPORTED_EXTENSIONS {
            let ext_prog = self.prog_id_for_ext(ext);
            let type_name = Self::type_name_for_ext(ext);
            let prog_root = format!("{}\\{ext_prog}", self.classes_root);
            let ext_key = format!("{}\\{ext}", self.classes_root);
            let owp_key = format!("{ext_key}\\OpenWithProgids");
            delete_reg_value(&owp_key, &self.prog_id);

            if assoc_set.contains(ext) {
                set_reg_sz(&prog_root, "", &type_name);
                set_reg_sz(&prog_root, "FriendlyTypeName", &type_name);
                set_reg_sz(
                    &format!("{prog_root}\\Application"),
                    "ApplicationName",
                    "Viewra",
                );
                if !icon.is_empty() {
                    set_reg_sz(
                        &format!("{prog_root}\\Application"),
                        "ApplicationIcon",
                        &icon,
                    );
                    set_reg_sz(&format!("{prog_root}\\DefaultIcon"), "", &icon);
                }
                set_reg_sz(
                    &format!("{prog_root}\\shell\\open"),
                    "FriendlyAppName",
                    "Viewra",
                );
                if !icon.is_empty() {
                    set_reg_sz(&format!("{prog_root}\\shell\\open"), "Icon", &icon);
                }
                set_reg_sz(&format!("{prog_root}\\shell\\open\\command"), "", &cmd);

                set_reg_sz(&ext_key, "", &ext_prog);
                set_reg_sz(&owp_key, &ext_prog, "");
            } else {
                delete_reg_tree(&prog_root);
                delete_reg_value(&owp_key, &ext_prog);
                if let Some(cur_val) = query_reg_sz(&ext_key, "")
                    && (cur_val == self.prog_id || cur_val == ext_prog)
                {
                    delete_reg_value(&ext_key, "");
                }
            }
        }

        if self.manage_registered_apps {
            if !assoc_list.is_empty() {
                set_reg_sz(CAPABILITIES_PATH, "ApplicationName", "Viewra");
                set_reg_sz(
                    CAPABILITIES_PATH,
                    "ApplicationDescription",
                    "Ultra-lightweight native image viewer.",
                );
                if !icon.is_empty() {
                    set_reg_sz(CAPABILITIES_PATH, "ApplicationIcon", &icon);
                }
                let fa_path = format!("{CAPABILITIES_PATH}\\FileAssociations");
                delete_reg_tree(&fa_path);
                for ext in &assoc_list {
                    set_reg_sz(&fa_path, ext, &self.prog_id_for_ext(ext));
                }
                set_reg_sz(REGISTERED_APPS_PATH, "Viewra", CAPABILITIES_PATH);
            } else {
                delete_reg_value(REGISTERED_APPS_PATH, "Viewra");
                delete_reg_tree(CAPABILITIES_PATH);
            }
        }

        // Explorer "Open with >"
        let app_root = format!("{}\\Applications\\{}", self.classes_root, self.app_key_name);
        if !ow_list.is_empty() {
            set_reg_sz(&app_root, "FriendlyAppName", "Viewra");
            set_reg_sz(
                &format!("{app_root}\\Application"),
                "ApplicationName",
                "Viewra",
            );
            if !icon.is_empty() {
                set_reg_sz(
                    &format!("{app_root}\\Application"),
                    "ApplicationIcon",
                    &icon,
                );
                set_reg_sz(&format!("{app_root}\\DefaultIcon"), "", &icon);
            }
            set_reg_sz(
                &format!("{app_root}\\shell\\open"),
                "FriendlyAppName",
                "Viewra",
            );
            if !icon.is_empty() {
                set_reg_sz(&format!("{app_root}\\shell\\open"), "Icon", &icon);
            }
            set_reg_sz(&format!("{app_root}\\shell\\open\\command"), "", &cmd);
            let st_key = format!("{app_root}\\SupportedTypes");
            delete_reg_tree(&st_key);
            for ext in &ow_list {
                set_reg_sz(&st_key, ext, "");
            }
        } else {
            delete_reg_tree(&app_root);
        }

        for ext in SUPPORTED_EXTENSIONS {
            let owl = format!(
                "{}\\{ext}\\OpenWithList\\{}",
                self.classes_root, self.app_key_name
            );
            delete_reg_tree(&format!(
                "{}\\SystemFileAssociations\\{ext}\\shell\\OpenWithViewra",
                self.classes_root
            ));
            if ow_set.contains(ext) {
                set_reg_sz(&owl, "", "");
            } else {
                delete_reg_tree(&owl);
            }
        }

        if self.manage_registered_apps {
            // SAFETY: Standard Shell notification refreshing Explorer file association icons/menus.
            unsafe {
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }
        }

        (assoc_list, ow_list)
    }

    /// Queries the current `(associated, open_with)` extension sets from HKCU (and HKLM when using default root).
    pub fn get_integration_state(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut associated = BTreeSet::new();
        let mut open_with = BTreeSet::new();
        let check_hklm = self.manage_registered_apps;

        for ext in SUPPORTED_EXTENSIONS {
            let owp_key = format!("{}\\{ext}\\OpenWithProgids", self.classes_root);
            let ext_pid = self.prog_id_for_ext(ext);
            if reg_value_exists(HKEY_CURRENT_USER, &owp_key, &ext_pid)
                || reg_value_exists(HKEY_CURRENT_USER, &owp_key, &self.prog_id)
                || (check_hklm
                    && (reg_value_exists(HKEY_LOCAL_MACHINE, &owp_key, &ext_pid)
                        || reg_value_exists(HKEY_LOCAL_MACHINE, &owp_key, &self.prog_id)))
            {
                associated.insert(ext.to_string());
            }

            let owl_key = format!(
                "{}\\{ext}\\OpenWithList\\{}",
                self.classes_root, self.app_key_name
            );
            if reg_key_exists(HKEY_CURRENT_USER, &owl_key)
                || (check_hklm && reg_key_exists(HKEY_LOCAL_MACHINE, &owl_key))
            {
                open_with.insert(ext.to_string());
            }
        }

        let scan_supported_types = |hive: HKEY, open_with: &mut BTreeSet<String>| {
            let st_key = format!(
                "{}\\Applications\\{}\\SupportedTypes",
                self.classes_root, self.app_key_name
            );
            let wpath = to_wide_null(&st_key);
            let mut hkey = HKEY::default();
            // SAFETY: Enumerates registry value names into fixed stack buffer `name_buf`.
            unsafe {
                if RegOpenKeyExW(hive, PCWSTR(wpath.as_ptr()), None, KEY_READ, &mut hkey)
                    != ERROR_SUCCESS
                {
                    return;
                }
                let _guard = OwnedHKey(hkey);
                let mut idx = 0u32;
                let mut name_buf = [0u16; 256];
                loop {
                    let mut name_len = name_buf.len() as u32;
                    let status = RegEnumValueW(
                        hkey,
                        idx,
                        Some(PWSTR(name_buf.as_mut_ptr())),
                        &mut name_len,
                        None,
                        None,
                        None,
                        None,
                    );
                    if status == ERROR_MORE_DATA {
                        idx += 1;
                        continue;
                    }
                    if status != ERROR_SUCCESS {
                        break;
                    }
                    idx += 1;
                    let ext =
                        normalize_ext_lower(&wide_slice_to_string(&name_buf[..name_len as usize]));
                    if is_supported_extension(&ext) {
                        open_with.insert(ext);
                    }
                }
            }
        };

        scan_supported_types(HKEY_CURRENT_USER, &mut open_with);
        if check_hklm {
            scan_supported_types(HKEY_LOCAL_MACHINE, &mut open_with);
        }

        (associated, open_with)
    }

    /// Returns any extensions in `extensions` currently overridden by Windows `UserChoice` / `UserChoiceLatest`.
    pub fn get_extensions_overridden_by_user_choice(&self, extensions: &[&str]) -> Vec<String> {
        if !self.manage_registered_apps {
            return Vec::new();
        }
        let mut overridden = Vec::new();
        for ext in normalize_ext_list(extensions) {
            let ucl_key = format!("{EXPLORER_FILE_EXTS_PATH}\\{ext}\\UserChoiceLatest\\ProgId");
            let mut pid = query_reg_sz(&ucl_key, "ProgId").unwrap_or_default();
            if pid.is_empty() {
                let uc_key = format!("{EXPLORER_FILE_EXTS_PATH}\\{ext}\\UserChoice");
                pid = query_reg_sz(&uc_key, "ProgId")
                    .or_else(|| query_reg_sz(&uc_key, "Progid"))
                    .unwrap_or_default();
            }
            if pid.is_empty() {
                continue;
            }
            let ext_pid = self.prog_id_for_ext(&ext);
            if !pid.eq_ignore_ascii_case(&self.prog_id) && !pid.eq_ignore_ascii_case(&ext_pid) {
                overridden.push(ext);
            }
        }
        overridden
    }

    /// Opens Windows Settings -> Default Apps (`ms-settings:defaultapps`).
    pub fn open_windows_default_apps() -> bool {
        let verb = to_wide_null("open");
        let target = to_wide_null("ms-settings:defaultapps");
        // SAFETY: Valid null-terminated UTF-16 verb and URI.
        let res = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        (res.0 as isize) > 32
    }
}
