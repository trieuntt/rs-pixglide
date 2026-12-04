#![cfg(windows)]

pub mod dwm;
pub mod file_assoc;
pub mod ipc;
pub mod settings;
pub mod shell;
pub mod utils;

pub use dwm::{
    apply_dwm_borderless_window_frame, apply_dwm_fullscreen_frame, apply_dwm_titlebar_theme,
    flush_dwm, get_windows_accent_color, is_reduced_motion_enabled, is_windows_apps_dark_mode,
    set_dwm_window_cloaked,
};
pub use file_assoc::{
    CAPABILITIES_PATH, DEFAULT_CLASSES_ROOT, EXPLORER_FILE_EXTS_PATH, FileAssociationManager,
    REGISTERED_APPS_PATH,
};
pub use ipc::{
    IpcServer, OpenCallback, PrimaryElectionLock, activate_windows_window, default_ipc_server_name,
    try_send_to_primary,
};
pub use settings::{
    BACKDROP_AUTO, BACKDROP_BLACK, BACKDROP_CHECKERBOARD, BACKDROP_GRAY18, BACKDROP_WHITE,
    DEFAULT_SETTINGS_ROOT, SettingsManager, THEME_DARK, THEME_LIGHT, THEME_SYSTEM, WHEEL_NAVIGATE,
    WHEEL_ZOOM,
};
pub use shell::{
    ClipboardReadResult, copy_image_to_clipboard, copy_text_to_clipboard, move_to_recycle_bin,
    open_image_file_dialog, read_clipboard_image_or_file, read_text_from_clipboard,
    save_image_file_dialog, show_in_explorer,
};
pub use utils::{
    OwnedHKey, OwnedHandle, get_current_exe_path, get_user_home_dir, get_windows_build_number,
    os_to_wide_null, to_wide_null, wide_slice_to_string,
};
