mod actions;
mod input;
mod paint;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pixglide_core::{
    CacheCallbacks, ExifEntry, ImageBuffer, ImageCacheManager, ImageMetadata, LoadedImage, Point2D,
    WheelNavAccumulator, WorkerPool, can_overwrite_in_place, crop_buffer, format_file_size,
    is_supported_extension, resize_buffer_lanczos3, save_image_to_path, scan_directory,
    transform_buffer,
};
use pixglide_win32::{
    FileAssociationManager, SettingsManager, activate_windows_window, apply_dwm_fullscreen_frame,
    copy_image_to_clipboard, copy_text_to_clipboard, flush_dwm, is_reduced_motion_enabled,
    move_to_recycle_bin, open_image_file_dialog, read_clipboard_image_or_file,
    save_image_file_dialog, set_dwm_window_cloaked, show_in_explorer, to_wide_null,
    wide_slice_to_string,
};
use windows::Win32::Foundation::{
    D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, GetMonitorInfoW, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, MonitorFromWindow, PAINTSTRUCT,
    ScreenToClient, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_ADD, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_F11, VK_HOME, VK_LEFT,
    VK_MENU, VK_NUMPAD0, VK_NUMPAD1, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS,
    VK_RIGHT, VK_SHIFT, VK_SUBTRACT,
};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_DBLCLKS, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, GetWindowPlacement,
    GetWindowRect, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOP, IDC_ARROW, IDC_HAND, IDC_WAIT, IMAGE_ICON,
    IsIconic, IsWindow, IsZoomed, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MINMAXINFO,
    MSG, NCCALCSIZE_PARAMS, PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassExW,
    SIZE_MINIMIZED, SW_MINIMIZE, SW_RESTORE, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetTimer,
    SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE,
    WINDOWPLACEMENT, WM_ACTIVATE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE,
    WM_NCCALCSIZE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR,
    WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_EX_ACCEPTFILES, WS_EX_CLIENTEDGE,
    WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_WINDOWEDGE, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW,
};
use windows::core::PCWSTR;

use crate::canvas::ImageCanvas;
use crate::command_palette::{CommandPalette, PaletteAction, PaletteCommand};
use crate::dialogs::{
    EditSaveMode, load_app_icon, show_confirm_dialog, show_resize_dialog, show_settings_dialog,
};
use crate::filmstrip::{FilmstripDrawer, ThumbPayload};
use crate::icons::{IconId, IconRenderer};
use crate::info_panel::InfoPanel;
use crate::inline_edit::{InlineEditAction, InlineEditor};
use crate::popup::{
    FluentToolTip, PopupMenuItem, dpi_for_hwnd, get_x_lparam, get_y_lparam, show_fluent_popup_menu,
};
use crate::render_context::{DeviceLostCallbacks, RenderContext, WindowRenderTarget};
use crate::theme::{CanvasBackdrop, ThemeManager, ThemePalette, rgb_f};
use crate::widgets::{
    ButtonVariant, CaptionGlyph, WidgetState, draw_badge_chip, draw_bitmap, draw_button,
    draw_caption_glyph, draw_glass_pill, draw_icon_button, draw_loading_spinner, draw_tabular_text,
    draw_text, draw_toast_pill, fill_circle, fill_rect, fill_rounded, make_brush,
    measure_text_width, point_f, rect_contains, rect_f, snap_rect_px, stroke_circle,
    stroke_rounded,
};

pub const MAIN_WINDOW_CLASS: &str = "PixGlideMainWindow";
const TITLEBAR_HEIGHT: f32 = 38.0;
const PILL_HEIGHT: f32 = 46.0;
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;

const MSG_IMAGE_LOADED: u32 = WM_APP + 10;
const MSG_IMAGE_FAILED: u32 = WM_APP + 11;
const MSG_ROTATION_SAVED: u32 = WM_APP + 12;
const MSG_THUMB_DECODED: u32 = WM_APP + 13;

const TIMER_ZOOM: usize = 1;
const TIMER_SPINNER: usize = 2;
const TIMER_TOAST: usize = 3;
const TIMER_ANIM: usize = 4;
const TIMER_TOOLTIP: usize = 5;
const TIMER_INFO_COPY: usize = 6;

pub const BTN_PREV: usize = 0;
pub const BTN_NEXT: usize = 1;
pub const BTN_ZOOM_OUT: usize = 2;
pub const BTN_ZOOM_PILL: usize = 3;
pub const BTN_ZOOM_IN: usize = 4;
pub const BTN_ROTATE_LEFT: usize = 5;
pub const BTN_ROTATE_RIGHT: usize = 6;
pub const BTN_EDIT: usize = 7;
pub const BTN_EXPLORER: usize = 8;
pub const BTN_DELETE: usize = 9;
pub const BTN_INFO: usize = 10;
pub const BTN_FULLSCREEN: usize = 11;
pub const BTN_SETTINGS: usize = 12;
pub const BTN_BACKDROP: usize = 13;
pub const BTN_FILMSTRIP: usize = 14;
pub const BTN_COUNT: usize = 15;

struct LoadedPayload {
    path: PathBuf,
    loaded: LoadedImage,
}

struct FailedPayload {
    path: PathBuf,
    error: String,
}

struct RotatedPayload {
    path: PathBuf,
    ok: bool,
    message: String,
}

pub type OnClosedCallback = Box<dyn Fn(HWND)>;

struct MainWindowState {
    hwnd: HWND,
    rt: WindowRenderTarget,
    icons: IconRenderer,
    canvas: ImageCanvas,
    info_panel: InfoPanel,
    filmstrip: FilmstripDrawer,
    inline_editor: InlineEditor,
    cmd_palette: CommandPalette,
    wheel_nav: WheelNavAccumulator,
    device_lost_listener_id: u64,

    image_list: Vec<PathBuf>,
    current_index: i32,
    current_path: Option<PathBuf>,
    current_meta: Option<ImageMetadata>,
    is_loading: bool,
    spinner_angle: f32,

    modal_depth: i32,
    close_pending: bool,

    is_fullscreen: bool,
    saved_style: isize,
    saved_ex_style: isize,
    saved_placement: WINDOWPLACEMENT,

    titlebar_rect: D2D_RECT_F,
    btn_search_rect: D2D_RECT_F,
    btn_cap_min: D2D_RECT_F,
    btn_cap_max: D2D_RECT_F,
    btn_cap_close: D2D_RECT_F,
    hovered_cap: i32,
    pressed_cap: i32,
    hovered_search: bool,

    canvas_rect: D2D_RECT_F,
    toolbar_rect: D2D_RECT_F,
    empty_open_btn: D2D_RECT_F,
    recent_paths: Vec<PathBuf>,
    recent_rects: Vec<D2D_RECT_F>,
    hovered_recent: i32,
    tb_rects: [D2D_RECT_F; BTN_COUNT],

    mouse_x: f32,
    mouse_y: f32,
    near_left: bool,
    near_right: bool,
    near_pill: bool,
    pending_high_surrogate: Option<u16>,
    hovered_tb: i32,
    pressed_tb: i32,
    hovered_empty_btn: bool,
    tracking_mouse_leave: bool,
    tooltip_pending_tb: i32,
    tooltip_pending_info_close: bool,
    current_cursor: PCWSTR,

    toast_text: String,
    toast_visible: bool,

    zoom_last_instant: Instant,
    zoom_timer_active: bool,

    on_closed: Option<OnClosedCallback>,
}

/// Primary PixGlide image viewer window (`PixGlideMainWindow`).
/// Content-first borderless gallery chrome with floating glass pill, edge chevrons,
/// inline Crop/Transform editor, async Filmstrip, Info Histogram + 1-click Copy, and Command Palette.
pub struct MainWindow {
    rc: Rc<RenderContext>,
    settings: Rc<SettingsManager>,
    theme_mgr: Rc<ThemeManager>,
    file_assoc: Rc<FileAssociationManager>,
    cache_manager: ImageCacheManager,
    tooltip: FluentToolTip,
    wnd_attached: Cell<bool>,
    close_posted: Cell<bool>,
    state: RefCell<MainWindowState>,
}

struct ModalGuard<'a> {
    win: &'a MainWindow,
}

impl<'a> ModalGuard<'a> {
    fn enter(win: &'a MainWindow) -> Self {
        win.state.borrow_mut().modal_depth += 1;
        Self { win }
    }
}

impl Drop for ModalGuard<'_> {
    fn drop(&mut self) {
        let should_post_close = {
            let mut st = self.win.state.borrow_mut();
            st.modal_depth -= 1;
            if st.modal_depth == 0
                && st.close_pending
                && !self.win.close_posted.get()
                && !st.hwnd.0.is_null()
                // SAFETY: Validating HWND before deferred WM_CLOSE post.
                && unsafe { IsWindow(Some(st.hwnd)) }.as_bool()
            {
                self.win.close_posted.set(true);
                Some(st.hwnd)
            } else {
                None
            }
        };
        if let Some(hwnd) = should_post_close {
            // SAFETY: Posting deferred `WM_CLOSE` to live owned window.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl MainWindow {
    pub fn new(
        rc: Rc<RenderContext>,
        settings: Rc<SettingsManager>,
        theme_mgr: Rc<ThemeManager>,
        file_assoc: Rc<FileAssociationManager>,
        shared_pool: Option<Arc<WorkerPool>>,
        on_closed: Option<OnClosedCallback>,
    ) -> Rc<Self> {
        let saved_placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut canvas = ImageCanvas::new();
        canvas.set_backdrop(CanvasBackdrop::from_setting(&settings.canvas_backdrop()));
        let mut filmstrip = FilmstripDrawer::new();
        filmstrip.set_visible(settings.show_filmstrip());
        let recent_paths: Vec<PathBuf> = settings
            .recent_files()
            .into_iter()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();

        Rc::new(Self {
            tooltip: FluentToolTip::new(rc.clone()),
            rc,
            settings,
            theme_mgr,
            file_assoc,
            cache_manager: ImageCacheManager::new(shared_pool, 500),
            wnd_attached: Cell::new(false),
            close_posted: Cell::new(false),
            state: RefCell::new(MainWindowState {
                hwnd: HWND::default(),
                rt: WindowRenderTarget::new(),
                icons: IconRenderer::new(),
                canvas,
                info_panel: InfoPanel::new(),
                filmstrip,
                inline_editor: InlineEditor::new(),
                cmd_palette: CommandPalette::new(),
                wheel_nav: WheelNavAccumulator::new(),
                device_lost_listener_id: 0,
                image_list: Vec::new(),
                current_index: -1,
                current_path: None,
                current_meta: None,
                is_loading: false,
                spinner_angle: 0.0,
                modal_depth: 0,
                close_pending: false,
                is_fullscreen: false,
                saved_style: 0,
                saved_ex_style: 0,
                saved_placement,
                titlebar_rect: D2D_RECT_F::default(),
                btn_search_rect: D2D_RECT_F::default(),
                btn_cap_min: D2D_RECT_F::default(),
                btn_cap_max: D2D_RECT_F::default(),
                btn_cap_close: D2D_RECT_F::default(),
                hovered_cap: -1,
                pressed_cap: -1,
                hovered_search: false,
                canvas_rect: D2D_RECT_F::default(),
                toolbar_rect: D2D_RECT_F::default(),
                empty_open_btn: D2D_RECT_F::default(),
                recent_paths,
                recent_rects: Vec::new(),
                hovered_recent: -1,
                tb_rects: [D2D_RECT_F::default(); BTN_COUNT],
                mouse_x: -1.0,
                mouse_y: -1.0,
                near_left: false,
                near_right: false,
                near_pill: false,
                pending_high_surrogate: None,
                hovered_tb: -1,
                pressed_tb: -1,
                hovered_empty_btn: false,
                tracking_mouse_leave: false,
                tooltip_pending_tb: -1,
                tooltip_pending_info_close: false,
                current_cursor: IDC_ARROW,
                toast_text: String::new(),
                toast_visible: false,
                zoom_last_instant: Instant::now(),
                zoom_timer_active: false,
                on_closed,
            }),
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.state.borrow().hwnd
    }

    pub fn is_empty_window(&self) -> bool {
        let st = self.state.borrow();
        st.current_path.is_none() && !st.canvas.has_image()
    }

    // Test peer accessors matching C++ `MainWindowTestPeer`
    pub fn toolbar_btn_rect(&self, btn_id: usize) -> D2D_RECT_F {
        self.state.borrow().tb_rects[btn_id]
    }

    pub fn pressed_toolbar_btn(&self) -> i32 {
        self.state.borrow().pressed_tb
    }

    pub fn info_panel_visible(&self) -> bool {
        self.state.borrow().info_panel.is_visible()
    }

    pub fn info_close_rect(&self) -> D2D_RECT_F {
        self.state.borrow().info_panel.close_button_rect()
    }

    pub fn dpi_scale(&self) -> f32 {
        let dpi = self.state.borrow().rt.dpi;
        (if dpi > 0.0 { dpi } else { 96.0 }) / 96.0
    }

    fn listener_key(&self) -> usize {
        (self as *const Self) as usize
    }

    fn invalidate(&self) {
        let hwnd = self.state.borrow().hwnd;
        // SAFETY: Validating and invalidating live HWND.
        if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            // SAFETY: Invalidating client area of live owned window.
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    pub fn create_and_show(self: &Rc<Self>, show: bool) -> bool {
        self.create_and_show_with_path(show, None)
    }

    pub fn create_and_show_with_path(
        self: &Rc<Self>,
        show: bool,
        initial_path: Option<&Path>,
    ) -> bool {
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        let class_wide = to_wide_null(MAIN_WINDOW_CLASS);
        REGISTERED.call_once(|| {
            // SAFETY: Registering `PixGlideMainWindow` window class once per process.
            unsafe {
                let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                let small_icon = LoadImageW(
                    Some(hinst),
                    PCWSTR(101usize as *const u16),
                    IMAGE_ICON,
                    16,
                    16,
                    LR_DEFAULTCOLOR,
                )
                .map(|h| HICON(h.0))
                .unwrap_or_default();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(main_wnd_proc),
                    hInstance: hinst,
                    hIcon: load_app_icon(hinst),
                    hIconSm: small_icon,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: PCWSTR(class_wide.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            }
        });

        // SAFETY: Querying system DPI for initial window sizing.
        let sys_dpi = unsafe { GetDpiForSystem() }.max(96);
        let scale = sys_dpi as f32 / 96.0;
        let init_w = (1120.0 * scale).round() as i32;
        let init_h = (740.0 * scale).round() as i32;
        let title_wide = to_wide_null("PixGlide");

        // Pass an owned `Rc<MainWindow>` into `GWLP_USERDATA` (reclaimed on `WM_NCDESTROY`).
        let raw_self = Rc::into_raw(Rc::clone(self));
        // SAFETY: Creating top-level `PixGlideMainWindow` with drag-and-drop support.
        let hwnd = unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            CreateWindowExW(
                WS_EX_ACCEPTFILES,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                init_w,
                init_h,
                None,
                None,
                Some(hinst),
                Some(raw_self.cast()),
            )
            .unwrap_or_default()
        };
        if hwnd.0.is_null() {
            // Reclaim Rc ONLY if `WM_NCCREATE` never attached `raw_self` to `GWLP_USERDATA`.
            // If `WM_NCCREATE` ran before creation failed, `WM_NCDESTROY` already dropped it.
            if !self.wnd_attached.get() {
                // SAFETY: `WM_NCCREATE` did not attach `raw_self`, so we still own it.
                unsafe {
                    drop(Rc::from_raw(raw_self));
                }
            }
            return false;
        }

        let weak_theme = Rc::downgrade(self);
        self.theme_mgr.add_listener(
            self.listener_key(),
            Rc::new(move |_| {
                if let Some(w) = weak_theme.upgrade() {
                    w.tooltip.hide();
                    w.invalidate();
                }
            }),
        );

        let weak_rel = Rc::downgrade(self);
        let weak_res = Rc::downgrade(self);
        let dl_id = self.rc.add_device_lost_listener(DeviceLostCallbacks {
            on_release: Some(Rc::new(move || {
                if let Some(w) = weak_rel.upgrade() {
                    w.tooltip.release_gpu_resources();
                    let mut st = w.state.borrow_mut();
                    st.icons.clear();
                    st.canvas.release_gpu_resources();
                    st.filmstrip.release_gpu_resources();
                    st.inline_editor.release_gpu_resources();
                    st.rt.reset();
                }
            })),
            on_restore: Some(Rc::new(move || {
                if let Some(w) = weak_res.upgrade() {
                    w.restore_after_device_reset();
                }
            })),
        });
        self.state.borrow_mut().device_lost_listener_id = dl_id;

        // Wire async worker callbacks -> post safely to this HWND on UI thread.
        let target_hwnd_raw = hwnd.0 as isize;
        self.cache_manager.set_callbacks(CacheCallbacks {
            on_loaded: Some(Arc::new(move |p, img| {
                let payload = Box::into_raw(Box::new(LoadedPayload {
                    path: p.to_path_buf(),
                    loaded: img,
                }));
                let target = HWND(target_hwnd_raw as *mut std::ffi::c_void);
                // SAFETY: Posting heap-allocated payload pointer owned by receiver on UI thread.
                if unsafe {
                    PostMessageW(
                        Some(target),
                        MSG_IMAGE_LOADED,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    )
                }
                .is_err()
                {
                    // SAFETY: Reclaiming payload when `PostMessageW` fails.
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            })),
            on_failed: Some(Arc::new(move |p, err| {
                let payload = Box::into_raw(Box::new(FailedPayload {
                    path: p.to_path_buf(),
                    error: err.to_string(),
                }));
                let target = HWND(target_hwnd_raw as *mut std::ffi::c_void);
                // SAFETY: Posting heap-allocated payload pointer owned by receiver on UI thread.
                if unsafe {
                    PostMessageW(
                        Some(target),
                        MSG_IMAGE_FAILED,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    )
                }
                .is_err()
                {
                    // SAFETY: Reclaiming payload when `PostMessageW` fails.
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            })),
            on_rotated: Some(Arc::new(move |p, ok, msg| {
                let payload = Box::into_raw(Box::new(RotatedPayload {
                    path: p.to_path_buf(),
                    ok,
                    message: msg.to_string(),
                }));
                let target = HWND(target_hwnd_raw as *mut std::ffi::c_void);
                // SAFETY: Posting heap-allocated payload pointer owned by receiver on UI thread.
                if unsafe {
                    PostMessageW(
                        Some(target),
                        MSG_ROTATION_SAVED,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    )
                }
                .is_err()
                {
                    // SAFETY: Reclaiming payload when `PostMessageW` fails.
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            })),
        });

        struct DwmCloakGuard(HWND);
        impl Drop for DwmCloakGuard {
            fn drop(&mut self) {
                set_dwm_window_cloaked(self.0, false);
            }
        }

        // Cloak before showing so DWM never displays an intermediate un-presented or pre-frame
        // surface; all placement, borderless frame setup, swap-chain creation, initial image
        // routing, and the first GPU Present() finish off-screen before revealing the window.
        let cloak_guard = if show {
            set_dwm_window_cloaked(hwnd, true);
            Some(DwmCloakGuard(hwnd))
        } else {
            None
        };

        self.theme_mgr.apply_borderless_window_frame(hwnd);

        if show {
            let mut restored = false;
            if self.settings.remember_window_state()
                && let Some(mut wp) = self.settings.window_placement()
            {
                if wp.showCmd == windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINIMIZED.0 as u32
                {
                    wp.showCmd = SW_SHOWNORMAL.0 as u32;
                }
                // SAFETY: Restoring saved `WINDOWPLACEMENT` to owned cloaked HWND.
                if unsafe { SetWindowPlacement(hwnd, &wp) }.is_ok() {
                    restored = true;
                }
            }
            if !restored {
                // SAFETY: Maximizing cloaked window by default per spec.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWMAXIMIZED);
                }
            }
        }

        // Trigger a single `WM_NCCALCSIZE` frame calculation at the final window placement while
        // still hidden/cloaked so the visible titlebar and client area never shift after reveal.
        // SAFETY: Recomputing window frame geometry on owned HWND before revealing.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }

        let mut cr = RECT::default();
        // SAFETY: Querying final client rect after placement and borderless frame setup.
        unsafe {
            let _ = GetClientRect(hwnd, &mut cr);
        }
        let dpi = dpi_for_hwnd(hwnd);
        let target_ok = {
            let mut st = self.state.borrow_mut();
            let pw = cr.right.max(1) as u32;
            let ph = cr.bottom.max(1) as u32;
            if st.rt.valid() {
                self.rc.resize_window_target(&mut st.rt, pw, ph, dpi)
            } else {
                self.rc.create_window_target(hwnd, pw, ph, dpi, &mut st.rt)
            }
        };
        if !target_ok {
            drop(cloak_guard);
            // SAFETY: Destroying window if initial D2D swap chain creation fails.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return false;
        }

        self.update_layout();
        if let Some(path) = initial_path
            && path.is_file()
        {
            self.open_image(path);
        }
        self.invalidate();
        if show {
            // SAFETY: Presenting the complete initial Direct2D frame synchronously while cloaked.
            unsafe {
                let _ = UpdateWindow(hwnd);
            }
            flush_dwm();
            drop(cloak_guard);
        }
        true
    }

    pub fn bring_to_front(&self) {
        let hwnd = self.state.borrow().hwnd;
        if !hwnd.0.is_null() {
            activate_windows_window(hwnd);
        }
    }

    pub fn close_window(&self) {
        let hwnd = self.state.borrow().hwnd;
        // SAFETY: Posting `WM_CLOSE` to live owned window.
        if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn restore_after_device_reset(&self) {
        let hwnd = self.state.borrow().hwnd;
        // SAFETY: Validating HWND before rebuilding target.
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return;
        }
        let mut cr = RECT::default();
        // SAFETY: Querying client dimensions of valid HWND.
        unsafe {
            let _ = GetClientRect(hwnd, &mut cr);
        }
        let dpi = dpi_for_hwnd(hwnd);
        let (reload_path, unpaused_anim) = {
            let mut st = self.state.borrow_mut();
            if !self.rc.create_window_target(
                hwnd,
                cr.right.max(1) as u32,
                cr.bottom.max(1) as u32,
                dpi,
                &mut st.rt,
            ) {
                return;
            }
            let mut unpaused = false;
            if let Some(dc) = st.rt.dc.clone() {
                st.canvas.reupload_after_device_reset(&dc, &self.rc);
                if st.inline_editor.is_active() {
                    if let Some(preview) = st.canvas.create_gpu_preview_bitmap(&self.rc, 2560) {
                        st.inline_editor.set_preview_bitmap(preview);
                    } else {
                        st.inline_editor.exit();
                        st.canvas.set_animation_paused(false);
                        unpaused = true;
                    }
                }
            } else if st.inline_editor.is_active() {
                st.inline_editor.exit();
                st.canvas.set_animation_paused(false);
                unpaused = true;
            }
            let reload = if !st.canvas.has_image() {
                st.current_path.clone()
            } else {
                None
            };
            (reload, unpaused)
        };
        if unpaused_anim {
            self.sync_anim_timer();
        }
        self.update_layout();
        if let Some(p) = reload_path {
            self.cache_manager.load_image(&p);
        }
        self.request_filmstrip_thumbs();
        self.invalidate();
    }

    fn handle_device_lost_recovery(&self) {
        let (hwnd, seen_gen) = {
            let st = self.state.borrow();
            (st.hwnd, st.rt.device_generation)
        };
        // SAFETY: Validating HWND before recovery.
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return;
        }
        if !self.rc.recover_device_lost(seen_gen) {
            return;
        }
        let needs_local = {
            let st = self.state.borrow();
            st.rt.device_generation != self.rc.device_generation() || !st.rt.valid()
        };
        if needs_local {
            self.tooltip.release_gpu_resources();
            {
                let mut st = self.state.borrow_mut();
                st.icons.clear();
                st.canvas.release_gpu_resources();
                st.filmstrip.release_gpu_resources();
                st.inline_editor.release_gpu_resources();
                st.rt.reset();
            }
            self.restore_after_device_reset();
        }
    }
}

impl Drop for MainWindow {
    fn drop(&mut self) {
        let (hwnd, dl_id) = {
            let mut st = self.state.borrow_mut();
            let id = st.device_lost_listener_id;
            st.device_lost_listener_id = 0;
            (st.hwnd, id)
        };
        if dl_id != 0 {
            self.rc.remove_device_lost_listener(dl_id);
        }
        self.cache_manager.shutdown();
        self.theme_mgr.remove_listener(self.listener_key());
        // SAFETY: Destroying window if still alive during drop.
        if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            self.theme_mgr.untrack_window(hwnd);
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
        let mut st = self.state.borrow_mut();
        st.hwnd = HWND::default();
        st.filmstrip.shutdown();
        st.inline_editor.release_gpu_resources();
        st.canvas.clear();
        self.tooltip.release_gpu_resources();
        st.icons.clear();
        st.rt.reset();
    }
}

unsafe extern "system" fn main_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: `lp` points to `CREATESTRUCTW` whose `lpCreateParams` is an `Rc::into_raw` pointer.
        let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
        let ptr = cs.lpCreateParams as *const MainWindow;
        if !ptr.is_null() {
            // SAFETY: Storing the owned `Rc` raw pointer in `GWLP_USERDATA` and recording attachment.
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                (*ptr).wnd_attached.set(true);
                (*ptr).state.borrow_mut().hwnd = hwnd;
            }
        }
    }

    // SAFETY: Reading `MainWindow` raw pointer stored during `WM_NCCREATE`.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const MainWindow;
    if ptr.is_null() {
        // SAFETY: Forwarding messages prior to `WM_NCCREATE` or after `WM_NCDESTROY`.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }

    // Clone an `Rc<MainWindow>` for the duration of this message so `self` cannot be dropped
    // while `handle_message` is still on the stack (even if `on_closed` drops the App's Rc).
    // SAFETY: `ptr` holds a live strong count owned by `GWLP_USERDATA` until `WM_NCDESTROY`.
    let this = unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    };

    if msg == WM_NCDESTROY {
        // SAFETY: Detaching and releasing the `GWLP_USERDATA` strong reference on final destruction.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(ptr));
        }
    }

    this.handle_message(hwnd, msg, wp, lp)
}

fn paths_equal_icase(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

fn normalize_canonical(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(p) => {
            // Strip Windows extended-length `\\?\` prefix so paths stay clean for Explorer/titlebar/registry.
            let s = p.to_string_lossy();
            if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{stripped}"))
            } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
                PathBuf::from(stripped)
            } else {
                p
            }
        }
        Err(_) => path.to_path_buf(),
    }
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
