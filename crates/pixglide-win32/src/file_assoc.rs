use pixglide_core::{SUPPORTED_EXTENSIONS, normalize_ext_lower};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE},
};

use crate::utils::{get_current_exe_path, get_windows_build_number, to_wide_null};

pub const DEFAULT_CLASSES_ROOT: &str = r"Software\Classes";
pub const CAPABILITIES_PATH: &str = r"Software\PixGlide\Capabilities";
pub const REGISTERED_APPS_PATH: &str = r"Software\RegisteredApplications";

const APPLICATION: &str = r"Applications\PixGlide.exe";
const DEFAULT_APPS: &str = "ms-settings:defaultapps";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrationState {
    Off,
    Partial,
    User,
    Machine,
    OtherInstallation,
}

impl IntegrationState {
    pub fn editable(self) -> bool {
        matches!(self, Self::Off | Self::Partial | Self::User)
    }

    pub fn registered(self) -> bool {
        matches!(self, Self::User | Self::Machine)
    }

    // Windows 11 21H2 / 22H2 gained per-app links with the April 2023 update.
    fn settings_uri(self, build: u32, revision: u32) -> &'static str {
        if build < 22631
            && !(build == 22000 && revision >= 1817 || build == 22621 && revision >= 1555)
        {
            return DEFAULT_APPS;
        }
        match self {
            Self::User => "ms-settings:defaultapps?registeredAppUser=PixGlide",
            Self::Machine => "ms-settings:defaultapps?registeredAppMachine=PixGlide",
            _ => DEFAULT_APPS,
        }
    }
}

fn read(hive: &RegKey, path: &str, name: &str) -> Option<String> {
    hive.open_subkey(path).ok()?.get_value(name).ok()
}

fn write(hive: &RegKey, path: &str, name: &str, value: &str) -> io::Result<()> {
    hive.create_subkey(path)?.0.set_value(name, &value)
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn remove_value(hive: &RegKey, path: &str, name: &str) -> io::Result<()> {
    ignore_missing(
        hive.open_subkey_with_flags(path, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(name)),
    )
}

/// PixGlide advertises available handlers. Only Windows UI selects the user's default.
pub struct FileAssociationManager {
    classes_root: String,
    prog_id: String,
    exe_path: PathBuf,
    capabilities: String,
    registered_apps: String,
}

impl FileAssociationManager {
    pub fn new(classes_root: impl Into<String>, executable_path: Option<PathBuf>) -> Self {
        let classes_root = classes_root.into();
        // Nonstandard roots isolate all registry writes for integration tests.
        let (capabilities, registered_apps) = if classes_root == DEFAULT_CLASSES_ROOT {
            (CAPABILITIES_PATH.into(), REGISTERED_APPS_PATH.into())
        } else {
            (
                format!(r"{classes_root}\Capabilities"),
                format!(r"{classes_root}\RegisteredApplications"),
            )
        };
        Self {
            classes_root,
            prog_id: "PixGlide.Image".to_string(),
            exe_path: executable_path
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(get_current_exe_path),
            capabilities,
            registered_apps,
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

    fn class(&self, name: &str) -> String {
        format!(r"{}\{name}", self.classes_root)
    }

    fn state_in(&self, hive: &RegKey) -> IntegrationState {
        let cmd = self.open_command();
        let command = |pid: &str| self.class(&format!(r"{pid}\shell\open\command"));
        let app = read(hive, &command(APPLICATION), "");
        let caps = read(hive, &self.registered_apps, "PixGlide");
        let mut any = app.is_some() || caps.is_some();
        let mut complete = app.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(&cmd))
            && caps.as_deref() == Some(&self.capabilities)
            && read(hive, &self.capabilities, "ApplicationDescription")
                .is_some_and(|s| !s.is_empty());
        let belongs_elsewhere = |value: &str| !value.eq_ignore_ascii_case(&cmd);
        if app.as_deref().is_some_and(belongs_elsewhere)
            || caps
                .as_deref()
                .is_some_and(|v| !v.eq_ignore_ascii_case(&self.capabilities))
        {
            return IntegrationState::OtherInstallation;
        }
        if let Some(icon) = read(hive, &self.capabilities, "ApplicationIcon")
            && !icon
                .trim_end_matches(",0")
                .trim_matches('"')
                .eq_ignore_ascii_case(&self.exe_path.to_string_lossy())
        {
            return IntegrationState::OtherInstallation;
        }
        let types = self.class(&format!(r"{APPLICATION}\SupportedTypes"));
        let mappings = format!(r"{}\FileAssociations", self.capabilities);
        for ext in SUPPORTED_EXTENSIONS {
            let pid = self.prog_id_for_ext(ext);
            let handler = read(hive, &command(&pid), "");
            if handler.as_deref().is_some_and(belongs_elsewhere) {
                return IntegrationState::OtherInstallation;
            }
            let offered =
                read(hive, &self.class(&format!(r"{ext}\OpenWithProgids")), &pid).is_some();
            let supported = read(hive, &types, ext).is_some();
            let mapping = read(hive, &mappings, ext);
            any |= handler.is_some() || offered || supported || mapping.is_some();
            complete &=
                handler.is_some() && offered && supported && mapping.as_deref() == Some(&pid);
        }
        if complete {
            IntegrationState::User
        } else if any {
            IntegrationState::Partial
        } else {
            IntegrationState::Off
        }
    }

    pub fn integration_state(&self) -> IntegrationState {
        let user = self.state_in(&RegKey::predef(HKEY_CURRENT_USER));
        if user != IntegrationState::Off || self.classes_root != DEFAULT_CLASSES_ROOT {
            return user;
        }
        match self.state_in(&RegKey::predef(HKEY_LOCAL_MACHINE)) {
            IntegrationState::User => IntegrationState::Machine,
            IntegrationState::Partial => IntegrationState::OtherInstallation,
            state => state,
        }
    }

    fn register(&self, hive: &RegKey) -> io::Result<()> {
        let cmd = self.open_command();
        let icon = self.icon_location();
        let app = self.class(APPLICATION);
        write(hive, &app, "FriendlyAppName", "PixGlide")?;
        write(hive, &format!(r"{app}\shell\open\command"), "", &cmd)?;
        write(hive, &format!(r"{app}\DefaultIcon"), "", &icon)?;
        write(hive, &self.capabilities, "ApplicationName", "PixGlide")?;
        write(
            hive,
            &self.capabilities,
            "ApplicationDescription",
            "Native image viewer for Windows.",
        )?;
        write(hive, &self.capabilities, "ApplicationIcon", &icon)?;
        for ext in SUPPORTED_EXTENSIONS {
            let pid = self.prog_id_for_ext(ext);
            let root = self.class(&pid);
            let label = Self::type_name_for_ext(ext);
            write(hive, &root, "", &label)?;
            write(hive, &root, "FriendlyTypeName", &label)?;
            write(
                hive,
                &format!(r"{root}\Application"),
                "ApplicationName",
                "PixGlide",
            )?;
            write(
                hive,
                &format!(r"{root}\Application"),
                "ApplicationIcon",
                &icon,
            )?;
            write(hive, &format!(r"{root}\DefaultIcon"), "", &icon)?;
            write(
                hive,
                &format!(r"{root}\shell\open"),
                "FriendlyAppName",
                "PixGlide",
            )?;
            write(hive, &format!(r"{root}\shell\open\command"), "", &cmd)?;
            write(hive, &format!(r"{app}\SupportedTypes"), ext, "")?;
            write(
                hive,
                &format!(r"{}\FileAssociations", self.capabilities),
                ext,
                &pid,
            )?;
            write(
                hive,
                &self.class(&format!(r"{ext}\OpenWithProgids")),
                &pid,
                "",
            )?;
        }
        write(hive, &self.registered_apps, "PixGlide", &self.capabilities)
    }

    fn unregister(&self, hive: &RegKey) -> io::Result<()> {
        remove_value(hive, &self.registered_apps, "PixGlide")?;
        ignore_missing(hive.delete_subkey_all(&self.capabilities))?;
        for ext in SUPPORTED_EXTENSIONS {
            let pid = self.prog_id_for_ext(ext);
            remove_value(hive, &self.class(&format!(r"{ext}\OpenWithProgids")), &pid)?;
            ignore_missing(hive.delete_subkey_all(self.class(&pid)))?;
        }
        ignore_missing(hive.delete_subkey_all(self.class(APPLICATION)))
    }

    pub fn set_registered(&self, enabled: bool) -> io::Result<()> {
        let before = self.integration_state();
        if !enabled && before == IntegrationState::Off {
            return Ok(());
        }
        if !before.editable() || self.exe_path.as_os_str().is_empty() {
            return Err(io::Error::from(ErrorKind::PermissionDenied));
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let result = if enabled {
            self.register(&user)
        } else {
            self.unregister(&user)
        };
        if self.classes_root == DEFAULT_CLASSES_ROOT {
            // SAFETY: Association changes carry no item pointers.
            unsafe {
                SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            }
        }
        result?;
        let after = self.integration_state();
        if (enabled && after != IntegrationState::User)
            || (!enabled && after == IntegrationState::Partial)
        {
            return Err(io::Error::other(
                "PixGlide registration could not be verified.",
            ));
        }
        Ok(())
    }

    pub fn open_windows_default_apps(&self) -> bool {
        let state = self.integration_state();
        let build = get_windows_build_number();
        let revision = if matches!(build, 22000 | 22621) {
            RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
                .and_then(|key| key.get_value::<u32, _>("UBR"))
                .unwrap_or(0)
        } else {
            0
        };
        let uri = state.settings_uri(build, revision);
        Self::launch_settings(uri) || (uri != DEFAULT_APPS && Self::launch_settings(DEFAULT_APPS))
    }

    fn launch_settings(uri: &str) -> bool {
        let verb = to_wide_null("open");
        let target = to_wide_null(uri);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_apps_links_follow_windows_version_and_registration_scope() {
        for (build, revision) in [(19045, 6000), (22000, 1816), (22621, 1554)] {
            assert_eq!(
                IntegrationState::User.settings_uri(build, revision),
                DEFAULT_APPS
            );
        }
        for (build, revision) in [(22000, 1817), (22621, 1555), (22631, 0), (26100, 0)] {
            assert_eq!(
                IntegrationState::Off.settings_uri(build, revision),
                DEFAULT_APPS
            );
            assert_eq!(
                IntegrationState::Partial.settings_uri(build, revision),
                DEFAULT_APPS
            );
            assert_eq!(
                IntegrationState::User.settings_uri(build, revision),
                "ms-settings:defaultapps?registeredAppUser=PixGlide"
            );
            assert_eq!(
                IntegrationState::Machine.settings_uri(build, revision),
                "ms-settings:defaultapps?registeredAppMachine=PixGlide"
            );
        }
        assert!(!IntegrationState::Machine.editable());
        assert!(IntegrationState::Machine.registered());
    }
}
