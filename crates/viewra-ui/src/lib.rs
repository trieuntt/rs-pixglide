#![cfg(windows)]

pub mod canvas;
pub mod command_palette;
pub mod dialogs;
pub mod filmstrip;
pub mod icons;
pub mod info_panel;
pub mod inline_edit;
pub mod main_window;
pub mod popup;
pub mod render_context;
pub mod theme;
pub mod widgets;

pub use canvas::ImageCanvas;
pub use command_palette::{CommandPalette, PaletteAction, PaletteCommand};
pub use dialogs::{
    EditSaveMode, NOTICE_DIALOG_CLASS, RESIZE_DIALOG_CLASS, ResizeDialogResult,
    SETTINGS_DIALOG_CLASS, show_confirm_dialog, show_notice_dialog, show_resize_dialog,
    show_settings_dialog,
};
pub use filmstrip::{FilmstripDrawer, ThumbPayload};
pub use icons::{IconId, IconOpticalSize, IconRenderer};
pub use info_panel::{HistogramData, InfoPanel};
pub use inline_edit::{InlineEditAction, InlineEditKind, InlineEditor};
pub use main_window::{
    BTN_BACKDROP, BTN_COUNT, BTN_DELETE, BTN_EDIT, BTN_EXPLORER, BTN_FILMSTRIP, BTN_FULLSCREEN,
    BTN_INFO, BTN_NEXT, BTN_PREV, BTN_ROTATE_LEFT, BTN_ROTATE_RIGHT, BTN_SETTINGS, BTN_ZOOM_IN,
    BTN_ZOOM_OUT, BTN_ZOOM_PILL, MAIN_WINDOW_CLASS, MainWindow, OnClosedCallback,
};
pub use popup::{
    FluentToolTip, LayeredSurface, POPUP_MENU_CLASS, PopupMenuItem, dpi_for_hwnd, get_x_lparam,
    get_y_lparam, monitor_work_area_for_point, show_fluent_popup_menu,
};
pub use render_context::{DeviceLostCallbacks, RenderContext, WindowRenderTarget};
pub use theme::{
    CanvasBackdrop, ThemeListener, ThemeManager, ThemePalette, apply_system_accent, dark_palette,
    light_palette, rgb_cr, rgb_f, rgba_f,
};
pub use widgets::{ButtonVariant, WidgetState};
