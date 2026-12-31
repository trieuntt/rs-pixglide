#![cfg(windows)]

use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::time::Instant;

use pixglide_core::ImageBuffer;
use pixglide_ui::{
    BTN_FULLSCREEN, BTN_INFO, BTN_SETTINGS, BTN_ZOOM_OUT, CanvasBackdrop, CommandPalette,
    EditSaveMode, FilmstripDrawer, HistogramData, IconId, IconOpticalSize, IconRenderer,
    ImageCanvas, InfoPanel, InlineEditAction, InlineEditKind, InlineEditor, MainWindow,
    NOTICE_DIALOG_CLASS, POPUP_MENU_CLASS, PaletteAction, PaletteCommand, PopupMenuItem,
    RESIZE_DIALOG_CLASS, RenderContext, SETTINGS_DIALOG_CLASS, ThemeManager, apply_system_accent,
    dark_palette, dpi_for_hwnd, light_palette, show_confirm_dialog, show_fluent_popup_menu,
    show_resize_dialog, show_settings_dialog,
};
use pixglide_win32::{FileAssociationManager, SettingsManager, to_wide_null};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, IsWindowEnabled, VK_ESCAPE, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClientRect, IsWindow, KillTimer, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage,
    SC_CLOSE, SendMessageW, SetTimer, WM_CAPTURECHANGED, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_QUIT, WM_SYSCOMMAND,
};
use windows::core::PCWSTR;

const MK_LBUTTON: usize = 0x0001;

/// Serialize Win32 GUI/capture/modal tests so parallel cargo test threads never fight over desktop focus or capture.
static GUI_TEST_LOCK: Mutex<()> = Mutex::new(());

fn make_lparam(x: i32, y: i32) -> LPARAM {
    LPARAM(((x as u16) as isize) | (((y as u16) as isize) << 16))
}

fn rect_center_lparam(r: D2D_RECT_F, scale: f32) -> LPARAM {
    let px = (((r.left + r.right) * 0.5) * scale).round() as i32;
    let py = (((r.top + r.bottom) * 0.5) * scale).round() as i32;
    make_lparam(px, py)
}

fn delete_test_reg_tree(subkey: &str) {
    let w = to_wide_null(subkey);
    // SAFETY: Removing isolated test HKCU key tree.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()));
    }
}

#[test]
fn theme_palettes_and_manager_parity() {
    let dark = dark_palette();
    let light = light_palette();
    assert!(dark.is_dark);
    assert!(!light.is_dark);
    // Verify True Neutral Gallery tokens
    assert_eq!(dark.cr_surface_toolbar.0, 0x0016_1414);
    assert_eq!(light.cr_surface_toolbar.0, 0x00FB_FAFA);
    assert!((dark.accent_subtle.a - 0.15).abs() < 1e-4);
    assert!((light.accent_subtle.a - 0.11).abs() < 1e-4);

    // Verify dynamic Windows System Accent derivation (vivid teal vs near-gray fallback)
    let vivid_dark = apply_system_accent(*dark, Some((0x10, 0x88, 0x70)));
    assert_ne!(vivid_dark.accent, dark.accent);
    let gray_fallback = apply_system_accent(*dark, Some((0x80, 0x80, 0x82)));
    assert_eq!(gray_fallback.accent, dark.accent);

    // Verify CanvasBackdrop 5-way cycle & setting round-trip
    let mut bd = CanvasBackdrop::Auto;
    for expected in [
        CanvasBackdrop::Black,
        CanvasBackdrop::Gray18,
        CanvasBackdrop::White,
        CanvasBackdrop::Checkerboard,
        CanvasBackdrop::Auto,
    ] {
        bd = bd.next();
        assert_eq!(bd, expected);
        assert_eq!(CanvasBackdrop::from_setting(bd.as_setting()), bd);
    }

    let tm = ThemeManager::new("dark");
    assert!(tm.is_dark());
    assert_eq!(tm.mode(), "dark");

    let notified = Rc::new(AtomicI32::new(0));
    let notified_clone = notified.clone();
    tm.add_listener(
        42,
        Rc::new(move |pal| {
            notified_clone.store(if pal.is_dark { 1 } else { 2 }, Ordering::SeqCst);
        }),
    );
    tm.set_mode("light");
    assert!(!tm.is_dark());
    assert_eq!(notified.load(Ordering::SeqCst), 2);
    tm.remove_listener(42);
}

#[test]
fn toolbar_and_info_close_clicks_survive_synchronous_capture_changed() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());

    let reg_settings = r"Software\PixGlide_RustTest_UiInput_Settings";
    let reg_assoc = r"Software\PixGlide_RustTest_UiInput_Assoc";
    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);

    let settings = Rc::new(SettingsManager::new(reg_settings));
    let theme_mgr = Rc::new(ThemeManager::new(&settings.theme_mode()));
    let file_assoc = Rc::new(FileAssociationManager::new(reg_assoc, None));

    {
        let win = MainWindow::new(rc.clone(), settings, theme_mgr, file_assoc, None, None);
        assert!(win.create_and_show(false));
        let hwnd = win.hwnd();
        assert!(!hwnd.0.is_null());

        let sc = win.dpi_scale();
        let info_btn = win.toolbar_btn_rect(BTN_INFO);
        assert!(info_btn.right > info_btn.left);
        assert!(info_btn.bottom > info_btn.top);
        let info_lp = rect_center_lparam(info_btn, sc);

        // 1. Clicking Info toolbar button: SetCapture -> ReleaseCapture (fires WM_CAPTURECHANGED synchronously)
        // must NOT swallow the click!
        assert!(!win.info_panel_visible());
        // SAFETY: Sending synthetic mouse press/release to owned test window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(MK_LBUTTON)),
                Some(info_lp),
            );
            assert_eq!(win.pressed_toolbar_btn(), BTN_INFO as i32);
            assert_eq!(GetCapture(), hwnd);

            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(info_lp));
            assert_ne!(GetCapture(), hwnd);
        }
        assert_eq!(win.pressed_toolbar_btn(), -1);
        assert!(win.info_panel_visible());

        // 2. Clicking InfoPanel's close (X) button must also survive ReleaseCapture -> WM_CAPTURECHANGED.
        let close_btn = win.info_close_rect();
        assert!(close_btn.right > close_btn.left);
        let close_lp = rect_center_lparam(close_btn, sc);

        // SAFETY: Sending synthetic click on InfoPanel close button.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(MK_LBUTTON)),
                Some(close_lp),
            );
            assert_eq!(GetCapture(), hwnd);
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(close_lp));
            assert_ne!(GetCapture(), hwnd);
        }
        assert!(!win.info_panel_visible());

        // 3. Rapid double-click on a toolbar button (WM_LBUTTONDBLCLK + WM_LBUTTONUP) must still activate it.
        // SAFETY: Sending synthetic double-click on Info toolbar button.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDBLCLK,
                Some(WPARAM(MK_LBUTTON)),
                Some(info_lp),
            );
            assert_eq!(win.pressed_toolbar_btn(), BTN_INFO as i32);
            assert_eq!(GetCapture(), hwnd);
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(info_lp));
            assert_ne!(GetCapture(), hwnd);
        }
        assert!(win.info_panel_visible());

        // 4. Dragging off the button before release must NOT trigger the action.
        // SAFETY: Sending press on button and release off-button.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(MK_LBUTTON)),
                Some(info_lp),
            );
            assert_eq!(win.pressed_toolbar_btn(), BTN_INFO as i32);
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(make_lparam(4, 4)));
            assert_ne!(GetCapture(), hwnd);
        }
        assert_eq!(win.pressed_toolbar_btn(), -1);
        assert!(win.info_panel_visible());

        // 5. External capture loss (WM_CAPTURECHANGED before WM_LBUTTONUP) must cancel the press cleanly.
        // SAFETY: Sending external capture loss before release.
        unsafe {
            SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                Some(WPARAM(MK_LBUTTON)),
                Some(info_lp),
            );
            assert_eq!(win.pressed_toolbar_btn(), BTN_INFO as i32);
            SendMessageW(hwnd, WM_CAPTURECHANGED, Some(WPARAM(0)), Some(LPARAM(0)));
            assert_eq!(win.pressed_toolbar_btn(), -1);
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(info_lp));
        }
        assert!(win.info_panel_visible());
    }

    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);
}

#[test]
fn gpu_preview_bitmap_downscales_large_rotated_image_without_cpu_readback() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());

    let dev = rc.d2d_device().expect("D2D device must be initialized");
    // SAFETY: Creating a Direct2D device context on the valid test device.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
        .expect("CreateDeviceContext must succeed");

    let large = ImageBuffer::allocate(4000, 3000, false).expect("allocate 4000x3000");
    let mut canvas = ImageCanvas::new();
    canvas.set_bounds(D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: 1200.0,
        bottom: 800.0,
    });
    canvas.set_image(&dc, &rc, &large, true, false);
    canvas.rotate_visual_90(1); // effective size is now 3000x4000

    assert_eq!(canvas.effective_width(), 3000);
    assert_eq!(canvas.effective_height(), 4000);

    let t0 = Instant::now();
    let preview = canvas
        .create_gpu_preview_bitmap(&rc, 1920)
        .expect("GPU preview bitmap must be created");
    let ms = t0.elapsed().as_millis();

    // SAFETY: Querying immutable bitmap dimensions.
    let psz = unsafe { preview.GetPixelSize() };
    assert_eq!(psz.width, 1440);
    assert_eq!(psz.height, 1920);
    assert!(ms < 500, "GPU preview generation unexpectedly slow: {ms}ms");
}

static RESIZE_TEST_TIMER: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn resize_dialog_drive_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    let cls = to_wide_null(RESIZE_DIALOG_CLASS);
    let title = to_wide_null("Resize Image");
    // SAFETY: Finding our test Resize dialog window and sending synthetic keyboard input.
    unsafe {
        let Ok(dlg) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr())) else {
            return;
        };
        if dlg.0.is_null() {
            return;
        }
        let _ = KillTimer(None, id);
        RESIZE_TEST_TIMER.store(0, Ordering::SeqCst);

        // 1. Initial focus is Width ("1920" all-selected); type "800" -> Height syncs to 450
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'8' as usize)), Some(LPARAM(0)));
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'0' as usize)), Some(LPARAM(0)));
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'0' as usize)), Some(LPARAM(0)));

        // 2. Press Tab to move focus to Height (selects "450"), type "600" -> Width syncs to 1067
        SendMessageW(
            dlg,
            WM_KEYDOWN,
            Some(WPARAM(VK_TAB.0 as usize)),
            Some(LPARAM(0)),
        );
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'6' as usize)), Some(LPARAM(0)));
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'0' as usize)), Some(LPARAM(0)));
        SendMessageW(dlg, WM_CHAR, Some(WPARAM(b'0' as usize)), Some(LPARAM(0)));

        // 3. Press Enter to commit
        SendMessageW(
            dlg,
            WM_KEYDOWN,
            Some(WPARAM(VK_RETURN.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}

#[test]
fn resize_dialog_direct2d_inputs_accept_focus_typing_and_tab_sync() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());
    let theme_mgr = ThemeManager::new("dark");

    // SAFETY: Installing a thread timer to drive the modal Resize dialog.
    let tid = unsafe { SetTimer(None, 0, 25, Some(resize_dialog_drive_timer)) };
    assert_ne!(tid, 0);
    RESIZE_TEST_TIMER.store(tid, Ordering::SeqCst);

    let res = show_resize_dialog(HWND::default(), rc, &theme_mgr, 1920, 1080, true, "");
    let leftover = RESIZE_TEST_TIMER.swap(0, Ordering::SeqCst);
    if leftover != 0 {
        // SAFETY: Cleaning up thread timer if still active.
        unsafe {
            let _ = KillTimer(None, leftover);
        }
    }

    assert_eq!(res.mode, EditSaveMode::Overwrite);
    assert_eq!(res.width, 1067);
    assert_eq!(res.height, 600);
}

#[test]
fn multi_size_optical_icons_select_exact_grid_and_render_crisply() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1. Optical bucket selection hits exact 1:1 for all standard Windows DPI sizes (16/20/24/32/48)
    assert_eq!(IconRenderer::select_optical_size(16), IconOpticalSize::Px16);
    assert_eq!(IconRenderer::select_optical_size(20), IconOpticalSize::Px20);
    assert_eq!(IconRenderer::select_optical_size(24), IconOpticalSize::Px24);
    assert_eq!(IconRenderer::select_optical_size(32), IconOpticalSize::Px32);
    assert_eq!(IconRenderer::select_optical_size(48), IconOpticalSize::Px48);

    let rc = RenderContext::new();
    assert!(rc.initialize());

    let dev = rc.d2d_device().expect("D2D device");
    // SAFETY: Creating offscreen Direct2D DC.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
        .expect("CreateDeviceContext");

    let all_icons = IconId::ALL;
    let sizes: Vec<i32> = IconOpticalSize::ALL.iter().map(|s| *s as i32).collect();

    let cols = all_icons.len();
    let rows = sizes.len();
    let cell = 56usize;
    let kw = (cols * cell) as u32;
    let kh = (rows * cell) as u32;

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: Creating offscreen icon contact-sheet target bitmap.
    let sheet = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: kw,
                height: kh,
            },
            None,
            0,
            &props,
        )
    }
    .expect("CreateBitmap");

    let p = dark_palette();
    let mut icons = IconRenderer::new();

    // SAFETY: Rendering all 105 icon variants onto the offscreen target bitmap.
    unsafe {
        dc.SetTarget(&sheet);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
        dc.Clear(Some(&p.surface_toolbar));
    }
    for (r, &sz_i) in sizes.iter().enumerate() {
        let sz = sz_i as f32;
        for (c, &icon_id) in all_icons.iter().enumerate() {
            let x = (c * cell) as f32 + ((cell as f32 - sz) * 0.5).floor();
            let y = (r * cell) as f32 + ((cell as f32 - sz) * 0.5).floor();
            icons.draw_icon(
                &dc,
                icon_id,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + sz,
                    bottom: y + sz,
                },
                p.icon_toolbar,
            );
        }
    }
    // SAFETY: Ending draw batch.
    unsafe { dc.EndDraw(None, None) }.expect("EndDraw");

    let rendered = rc.readback_bitmap(&dc, &sheet, false);
    assert_eq!(rendered.width, kw);
    assert_eq!(rendered.height, kh);

    // Verify EVERY single cell (all 21 icons x 5 optical sizes = 105 variants) rendered non-empty pixels
    for (r, &sz) in sizes.iter().enumerate() {
        for c in 0..cols {
            let mut lit = 0usize;
            for y in (r * cell)..((r + 1) * cell) {
                for x in (c * cell)..((c + 1) * cell) {
                    let off = y * rendered.stride + x * 4;
                    if rendered.pixels[off] > 120
                        || rendered.pixels[off + 1] > 120
                        || rendered.pixels[off + 2] > 120
                    {
                        lit += 1;
                    }
                }
            }
            assert!(
                lit > 8,
                "Icon col={c} size={sz} rendered empty/blank (lit={lit})"
            );
        }
    }

    // Verify ZoomIn 16x16 '+' center pixel (6,6) is 100% solid and its 4 arms are symmetric!
    let c = 3usize; // ZoomIn
    let r = 0usize; // 16x16
    let ox = c * cell + (cell - 16) / 2;
    let oy = r * cell + (cell - 16) / 2;
    let luma = |lx: usize, ly: usize| -> u8 {
        rendered.pixels[(oy + ly) * rendered.stride + (ox + lx) * 4 + 2]
    };
    assert!(luma(6, 6) > 200);
    assert_eq!(luma(5, 6), luma(7, 6));
    assert_eq!(luma(6, 5), luma(6, 7));
    assert!(luma(5, 5) < 60);
    assert!(luma(7, 5) < 60);
    assert!(luma(5, 7) < 60);
    assert!(luma(7, 7) < 60);
}

#[test]
fn gallery_redesign_histogram_command_palette_and_inline_editor() {
    // 1. Histogram calculation on synthetic bright-red buffer
    let mut buf = ImageBuffer::allocate(64, 64, false).expect("alloc");
    for px in buf.pixels.as_chunks_mut::<4>().0 {
        px[0] = 20; // B
        px[1] = 100; // G
        px[2] = 220; // R
        px[3] = 255;
    }
    let hist = HistogramData::from_buffer(&buf);
    assert!(hist.valid);
    assert!(hist.r[(220 >> 2) as usize] > 0.9);
    assert!(hist.g[(100 >> 2) as usize] > 0.9);
    assert!(hist.b[(20 >> 2) as usize] > 0.9);

    // 2. Command Palette fuzzy filtering of commands and folder filenames
    let mut pal = CommandPalette::new();
    let files = vec![
        std::path::PathBuf::from(r"C:\PixGlide\sunset_beach.jpg"),
        std::path::PathBuf::from(r"C:\PixGlide\portrait_01.png"),
    ];
    pal.open(true, &files);
    assert!(pal.is_open());
    for ch in "sunset".chars() {
        assert_eq!(pal.on_char(ch), PaletteAction::Repaint);
    }
    assert_eq!(
        pal.on_key_down(VK_RETURN.0),
        PaletteAction::Execute(PaletteCommand::JumpToImage(0))
    );
    assert!(!pal.is_open());

    // 3. Inline Editor (Crop & Transform keyboard flow + Space Before/After)
    let rc = RenderContext::new();
    assert!(rc.initialize());
    let dev = rc.d2d_device().expect("d2d_device");
    // SAFETY: Creating offscreen Direct2D device context for test bitmap upload.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }.expect("dc");
    let bmp = rc.upload_bitmap(&dc, &buf).expect("upload");

    let mut editor = InlineEditor::new();
    assert!(!editor.is_active());
    editor.enter_transform(bmp, 64, 64, true);
    assert_eq!(editor.kind(), InlineEditKind::Transform);
    assert_eq!(editor.on_key_down(0x27), InlineEditAction::Repaint); // VK_RIGHT -> +1 deg
    assert_eq!(editor.on_key_down(0x20), InlineEditAction::Repaint); // VK_SPACE -> Before
    assert!(editor.on_key_up(0x20));
    match editor.on_key_down(VK_RETURN.0) {
        InlineEditAction::CommitTransform {
            angle_deg, mode, ..
        } => {
            assert_eq!(angle_deg, 1);
            assert_eq!(mode, EditSaveMode::Overwrite);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    editor.exit();
    assert!(!editor.is_active());
}

#[test]
fn high_zoom_uses_smooth_cubic_interpolation_without_pixel_blockiness() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    assert_eq!(
        ImageCanvas::select_interpolation_mode(0.5, false),
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
    );
    assert_eq!(
        ImageCanvas::select_interpolation_mode(4.0, false),
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
    );
    assert_eq!(
        ImageCanvas::select_interpolation_mode(8.0, false),
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
    );
    assert_eq!(
        ImageCanvas::select_interpolation_mode(8.0, true),
        D2D1_INTERPOLATION_MODE_LINEAR
    );

    let rc = RenderContext::new();
    assert!(rc.initialize());
    let dev = rc.d2d_device().expect("D2D device");
    // SAFETY: Creating offscreen Direct2D DC.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
        .expect("CreateDeviceContext");

    // 4x4 step edge image (left half dark=40, right half bright=220) zoomed to 800% (32x32)
    let mut src = ImageBuffer::allocate(4, 4, false).expect("allocate 4x4");
    for y in 0..4usize {
        for x in 0..4usize {
            let off = y * src.stride + x * 4;
            let v = if x < 2 { 40u8 } else { 220u8 };
            src.pixels[off] = v;
            src.pixels[off + 1] = v;
            src.pixels[off + 2] = v;
            src.pixels[off + 3] = 255;
        }
    }

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: Creating 64x64 offscreen render target bitmap.
    let target = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: 64,
                height: 64,
            },
            None,
            0,
            &props,
        )
    }
    .expect("CreateBitmap");

    let mut canvas = ImageCanvas::new();
    canvas.set_bounds(D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: 64.0,
        bottom: 64.0,
    });
    canvas.set_image(&dc, &rc, &src, true, false);
    canvas.camera_mut().set_zoom_factor(8.0);

    // SAFETY: Rendering zoomed canvas to offscreen target.
    unsafe {
        dc.SetTarget(&target);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
    }
    canvas.paint(&dc, dark_palette());
    // SAFETY: Ending draw batch.
    unsafe { dc.EndDraw(None, None) }.expect("EndDraw");

    let out = rc.readback_bitmap(&dc, &target, false);
    let mut transition_px = 0usize;
    let row_off = 32 * out.stride;
    for x in 16..48usize {
        let v = out.pixels[row_off + x * 4 + 2];
        if v > 55 && v < 205 {
            transition_px += 1;
        }
    }
    assert!(
        transition_px >= 4,
        "expected >=4 smooth cubic transition pixels, got {transition_px}"
    );
}

static POPUP_TEST_TIMER: AtomicUsize = AtomicUsize::new(0);
static POPUP_TEST_STAGE: AtomicI32 = AtomicI32::new(0);
static POPUP_STAYED_OPEN_AFTER_DOWN: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn popup_menu_drive_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    let cls = to_wide_null(POPUP_MENU_CLASS);
    let empty = [0u16];
    // SAFETY: Finding our modal popup menu HWND and driving down/up clicks.
    unsafe {
        let popup = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(empty.as_ptr())).unwrap_or_default();
        if popup.0.is_null() {
            if POPUP_TEST_STAGE.load(Ordering::SeqCst) > 0 {
                let _ = KillTimer(None, id);
                POPUP_TEST_TIMER.store(0, Ordering::SeqCst);
            }
            return;
        }
        let mut cr = RECT::default();
        let _ = GetClientRect(popup, &mut cr);
        let mid = make_lparam((cr.left + cr.right) / 2, (cr.top + cr.bottom) / 2);

        if POPUP_TEST_STAGE.load(Ordering::SeqCst) == 0 {
            POPUP_TEST_STAGE.store(1, Ordering::SeqCst);
            SendMessageW(popup, WM_LBUTTONDOWN, Some(WPARAM(MK_LBUTTON)), Some(mid));
            return;
        }
        // Second tick: popup must still be open waiting for WM_LBUTTONUP (no premature close on down)
        POPUP_STAYED_OPEN_AFTER_DOWN.store(IsWindow(Some(popup)).as_bool(), Ordering::SeqCst);
        let _ = KillTimer(None, id);
        POPUP_TEST_TIMER.store(0, Ordering::SeqCst);
        SendMessageW(popup, WM_LBUTTONUP, Some(WPARAM(0)), Some(mid));
    }
}

static SETTINGS_TEST_TIMER: AtomicUsize = AtomicUsize::new(0);
static SETTINGS_ORPHAN_OPENED_POPUP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn integration_drive_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    let cls = to_wide_null(SETTINGS_DIALOG_CLASS);
    let title = to_wide_null("Settings");
    // SAFETY: Finding our modal Settings dialog HWND and driving the Integration tab via keyboard and pointer.
    unsafe {
        let dlg = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr())).unwrap_or_default();
        if dlg.0.is_null() {
            return;
        }
        let _ = KillTimer(None, id);

        let scale = dpi_for_hwnd(dlg) / 96.0;
        let click = |x: f32, y: f32| {
            let pos = make_lparam((x * scale).round() as i32, (y * scale).round() as i32);
            SendMessageW(dlg, WM_LBUTTONDOWN, Some(WPARAM(MK_LBUTTON)), Some(pos));
            SendMessageW(dlg, WM_LBUTTONUP, Some(WPARAM(0)), Some(pos));
        };
        click(70.0, 114.0);
        // Paint to refresh the hit rectangles after changing tabs.
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(dlg);
        if INTEGRATION_USE_MOUSE.load(Ordering::SeqCst) {
            click(220.0, 158.0);
        } else {
            for key in [VK_TAB, VK_RETURN] {
                SendMessageW(
                    dlg,
                    WM_KEYDOWN,
                    Some(WPARAM(key.0 as usize)),
                    Some(LPARAM(0)),
                );
            }
        }
        SendMessageW(
            dlg,
            WM_KEYDOWN,
            Some(WPARAM(VK_ESCAPE.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}

static INTEGRATION_USE_MOUSE: AtomicBool = AtomicBool::new(false);

#[test]
fn integration_switch_registers_on_click_and_unregisters_by_keyboard() {
    use pixglide_win32::IntegrationState;
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rc = RenderContext::new();
    assert!(rc.initialize());
    let root = format!(r"Software\PixGlide_IntegrationUI_{}", std::process::id());
    let assoc = FileAssociationManager::new(&root, None);
    let settings = SettingsManager::new(format!(r"{root}\Settings"));
    for (mouse, theme, expected) in [
        (true, "dark", IntegrationState::User),
        (false, "light", IntegrationState::Off),
    ] {
        INTEGRATION_USE_MOUSE.store(mouse, Ordering::SeqCst);
        // SAFETY: Drive only this test's modal Settings window on its UI thread.
        let timer = unsafe { SetTimer(None, 0, 40, Some(integration_drive_timer)) };
        assert_ne!(timer, 0);
        show_settings_dialog(
            HWND::default(),
            &rc,
            &ThemeManager::new(theme),
            &settings,
            &assoc,
        );
        assert_eq!(assoc.integration_state(), expected);
    }
    delete_test_reg_tree(&root);
}

unsafe extern "system" fn settings_orphan_up_drive_timer(
    _hwnd: HWND,
    _msg: u32,
    id: usize,
    _time: u32,
) {
    let cls = to_wide_null(SETTINGS_DIALOG_CLASS);
    let title = to_wide_null("Settings");
    let popup_cls = to_wide_null(POPUP_MENU_CLASS);
    let empty = [0u16];
    // SAFETY: Finding our modal Settings dialog HWND and sending orphan WM_LBUTTONUP messages.
    unsafe {
        let dlg = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr())).unwrap_or_default();
        if dlg.0.is_null() {
            return;
        }
        let _ = KillTimer(None, id);
        SETTINGS_TEST_TIMER.store(0, Ordering::SeqCst);

        let mut cr = RECT::default();
        let _ = GetClientRect(dlg, &mut cr);
        let scale = dpi_for_hwnd(dlg) / 96.0;
        let combo_x = cr.right - (90.0 * scale).round() as i32;

        let mut dip_y = 60;
        while dip_y <= 280 {
            let py = (dip_y as f32 * scale).round() as i32;
            SendMessageW(
                dlg,
                WM_LBUTTONUP,
                Some(WPARAM(0)),
                Some(make_lparam(combo_x, py)),
            );
            let found_popup =
                FindWindowW(PCWSTR(popup_cls.as_ptr()), PCWSTR(empty.as_ptr())).unwrap_or_default();
            if !found_popup.0.is_null() {
                SETTINGS_ORPHAN_OPENED_POPUP.store(true, Ordering::SeqCst);
                break;
            }
            dip_y += 20;
        }
        SendMessageW(
            dlg,
            WM_KEYDOWN,
            Some(WPARAM(VK_ESCAPE.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}

#[test]
fn popup_menu_commits_on_mouse_up_and_settings_ignores_orphan_mouse_up() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = RenderContext::new();
    assert!(rc.initialize());

    // 1. Popup menu must stay open on WM_LBUTTONDOWN and commit selection only on WM_LBUTTONUP.
    POPUP_TEST_STAGE.store(0, Ordering::SeqCst);
    POPUP_STAYED_OPEN_AFTER_DOWN.store(false, Ordering::SeqCst);
    // SAFETY: Installing thread timer to drive modal popup menu.
    let ptid = unsafe { SetTimer(None, 0, 25, Some(popup_menu_drive_timer)) };
    assert_ne!(ptid, 0);
    POPUP_TEST_TIMER.store(ptid, Ordering::SeqCst);

    let items = [
        PopupMenuItem {
            selected: true,
            ..PopupMenuItem::text("System")
        },
        PopupMenuItem::text("Dark"),
        PopupMenuItem::text("Light"),
    ];
    let chosen = show_fluent_popup_menu(
        HWND::default(),
        &rc,
        dark_palette(),
        &items,
        POINT { x: 200, y: 200 },
        false,
        160,
    );
    let leftover = POPUP_TEST_TIMER.swap(0, Ordering::SeqCst);
    if leftover != 0 {
        // SAFETY: Cleaning up thread timer if still active.
        unsafe {
            let _ = KillTimer(None, leftover);
        }
    }
    assert!(POPUP_STAYED_OPEN_AFTER_DOWN.load(Ordering::SeqCst));
    assert_eq!(chosen, 1);

    // 2. SettingsDialog must ignore any orphan WM_LBUTTONUP without a matching WM_LBUTTONDOWN.
    let reg_settings = r"Software\PixGlide_RustTest_SettingsOrphanUp";
    let reg_assoc = r"Software\PixGlide_RustTest_SettingsOrphanUp_Assoc";
    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);

    let settings = SettingsManager::new(reg_settings);
    let initial_loop = settings.loop_navigation();
    let initial_filmstrip = settings.show_filmstrip();
    let theme_mgr = ThemeManager::new("dark");
    let assoc = FileAssociationManager::new(reg_assoc, None);

    SETTINGS_ORPHAN_OPENED_POPUP.store(false, Ordering::SeqCst);
    // SAFETY: Installing thread timer to drive modal Settings dialog.
    let stid = unsafe { SetTimer(None, 0, 25, Some(settings_orphan_up_drive_timer)) };
    assert_ne!(stid, 0);
    SETTINGS_TEST_TIMER.store(stid, Ordering::SeqCst);

    show_settings_dialog(HWND::default(), &rc, &theme_mgr, &settings, &assoc);
    let leftover_s = SETTINGS_TEST_TIMER.swap(0, Ordering::SeqCst);
    if leftover_s != 0 {
        // SAFETY: Cleaning up thread timer if still active.
        unsafe {
            let _ = KillTimer(None, leftover_s);
        }
    }
    assert!(!SETTINGS_ORPHAN_OPENED_POPUP.load(Ordering::SeqCst));
    assert_eq!(settings.loop_navigation(), initial_loop);
    assert_eq!(settings.show_filmstrip(), initial_filmstrip);

    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);
}

#[test]
fn review_regression_rubber_band_inline_crop_ratio_filmstrip_palette_and_info() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1. Rubber-band edge bounce triggers & decays smoothly to rest
    let mut canvas = ImageCanvas::new();
    assert!(!canvas.is_rubber_banding());
    canvas.trigger_edge_bounce(1.0);
    assert!(canvas.is_rubber_banding());
    for _ in 0..80 {
        canvas.tick_rubber_band(0.016);
    }
    assert!(!canvas.is_rubber_banding());

    // 2. InlineEditor Space Before/After preserves original dims + Crop 1:1 ratio lock holds on corner drag
    let rc = RenderContext::new();
    assert!(rc.initialize());
    let dev = rc.d2d_device().expect("d2d_device");
    // SAFETY: Creating offscreen Direct2D DC for bitmap upload.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }.expect("dc");
    let buf = ImageBuffer::allocate(200, 100, false).expect("alloc 200x100");
    let bmp = rc.upload_bitmap(&dc, &buf).expect("upload");

    let mut editor = InlineEditor::new();
    editor.enter_transform(bmp.clone(), 200, 100, true);
    let view = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: 900.0,
        bottom: 650.0,
    };
    // Click Rotate Right (bottom-left of bar) to make effective dims 100x200
    assert_eq!(editor.effective_dims(), (200, 100));
    let _ = editor.on_mouse_down(135.0, 606.0, view);
    assert_eq!(editor.effective_dims(), (100, 200));
    // Hold Space -> Before/After original dimensions must NOT stretch to 100x200!
    assert_eq!(editor.on_key_down(0x20), InlineEditAction::Repaint);
    assert_eq!(editor.effective_dims(), (200, 100));
    assert!(editor.on_key_up(0x20));
    assert_eq!(editor.effective_dims(), (100, 200));

    // Crop with 1:1 preset (second chip) + verify non-drag and exact 1:1 ratio
    editor.enter_crop(bmp, 200, 100, true);
    let _ = editor.on_mouse_down(155.0, 606.0, view); // select "1:1" chip
    assert!(!editor.is_dragging());
    if let InlineEditAction::CommitCrop { w, h, .. } = editor.on_key_down(VK_RETURN.0) {
        assert!(
            (w as i32 - h as i32).abs() <= 2,
            "1:1 crop preset drifted: {w}x{h}"
        );
    } else {
        panic!("expected CommitCrop");
    }
    editor.exit();

    // 3. FilmstripDrawer never infinitely re-queues unreadable/failed thumbnails
    let bad_path = std::path::PathBuf::from(r"Z:\nonexistent_pixglide_thumb_test.png");
    let mut strip = FilmstripDrawer::new();
    strip.set_visible(true);
    strip.set_bounds(D2D_RECT_F {
        left: 0.0,
        top: 500.0,
        right: 800.0,
        bottom: 572.0,
    });
    strip.on_thumb_decoded(&dc, &rc, bad_path.clone(), &ImageBuffer::default());
    assert!(strip.is_failed(&bad_path));
    strip.request_visible_thumbs(
        std::slice::from_ref(&bad_path),
        HWND(std::ptr::dangling_mut::<core::ffi::c_void>()),
        0x8000,
    );
    assert!(!strip.is_in_flight(&bad_path));
    strip.invalidate_path(&bad_path);
    assert!(!strip.is_failed(&bad_path));
    strip.shutdown();

    // 4. CommandPalette Unicode case-insensitive search (Vietnamese diacritics)
    let mut pal = CommandPalette::new();
    pal.open(
        true,
        &[std::path::PathBuf::from("C:\\PixGlide\\Ảnh_Đẹp_2026.png")],
    );
    for ch in "ảnh đẹp".chars() {
        let _ = pal.on_char(ch);
    }
    assert!(pal.filtered_len() >= 1);
    assert_eq!(
        pal.on_key_down(VK_RETURN.0),
        PaletteAction::Execute(PaletteCommand::JumpToImage(0))
    );

    // 5. InfoPanel clears histogram on set_metadata(None) and HistogramData respects padded stride
    let mut info = InfoPanel::new();
    info.set_histogram_from_buffer(&buf);
    assert!(info.has_histogram());
    info.set_metadata(None);
    assert!(!info.has_histogram());

    let mut padded = ImageBuffer {
        width: 2,
        height: 2,
        stride: 16, // 8 bytes pixel data + 8 bytes padding per row
        has_alpha: false,
        pixels: vec![0u8; 32],
    };
    // Fill only the active 2x2 pixels with pure red (B=0, G=0, R=255), padding stays 0
    for y in 0..2 {
        for x in 0..2 {
            let off = y * padded.stride + x * 4;
            padded.pixels[off + 2] = 255;
            padded.pixels[off + 3] = 255;
        }
    }
    let hist = HistogramData::from_buffer(&padded);
    assert!(hist.valid);
    assert!(
        hist.r[63] > 0.9,
        "expected red peak at bin 63, got {}",
        hist.r[63]
    );
    assert_eq!(hist.r[0], 0.0, "padding zero bytes leaked into red bin 0!");
}

#[test]
fn theme_palettes_meet_wcag_aa_and_aaa_contrast() {
    use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

    fn lin(c: f32) -> f64 {
        let v = f64::from(c.clamp(0.0, 1.0));
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    fn rel_lum(c: D2D1_COLOR_F) -> f64 {
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }
    fn contrast(a: D2D1_COLOR_F, b: D2D1_COLOR_F) -> f64 {
        let la = rel_lum(a);
        let lb = rel_lum(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    for (name, p) in [("dark", dark_palette()), ("light", light_palette())] {
        assert!(
            contrast(p.text_primary, p.surface_toolbar) >= 14.0,
            "{name} text_primary on toolbar contrast too low"
        );
        assert!(
            contrast(p.text_primary, p.surface_card) >= 14.0,
            "{name} text_primary on card contrast too low"
        );
        assert!(
            contrast(p.text_secondary, p.surface_toolbar) >= 7.0,
            "{name} text_secondary on toolbar must meet WCAG AAA (>=7.0:1)"
        );
        assert!(
            contrast(p.text_secondary, p.surface_card) >= 6.8,
            "{name} text_secondary on card must exceed WCAG AA (>=6.8:1)"
        );
        assert!(
            contrast(p.accent, p.surface_card) >= 4.5,
            "{name} accent on card must meet WCAG AA (>=4.5:1)"
        );
        assert!(
            contrast(p.accent_text, p.accent) >= 4.5,
            "{name} accent_text on accent must meet WCAG AA (>=4.5:1)"
        );
        assert!(
            contrast(p.danger_text, p.danger) >= 4.5,
            "{name} danger_text on danger must meet WCAG AA (>=4.5:1)"
        );
    }
}

static SC_CLOSE_DRIVE_TIMER: AtomicUsize = AtomicUsize::new(0);
static SC_CLOSE_WATCHDOG_TIMER: AtomicUsize = AtomicUsize::new(0);
static SC_CLOSE_OWNER_RAW: AtomicUsize = AtomicUsize::new(0);
static SC_CLOSE_OWNER_DISABLED_WHILE_OPEN: AtomicBool = AtomicBool::new(false);
static SC_CLOSE_TIMED_OUT: AtomicBool = AtomicBool::new(false);
static SC_CLOSE_TARGET_KIND: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn sc_close_drive_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    let (cls_name, title_name) = match SC_CLOSE_TARGET_KIND.load(Ordering::SeqCst) {
        1 => (SETTINGS_DIALOG_CLASS, "Settings"),
        2 => (RESIZE_DIALOG_CLASS, "Resize Image"),
        _ => (NOTICE_DIALOG_CLASS, "Confirm Close"),
    };
    let cls = to_wide_null(cls_name);
    let title = to_wide_null(title_name);
    // SAFETY: Finding our modal dialog on the test UI thread and sending `WM_SYSCOMMAND(SC_CLOSE)`.
    unsafe {
        let Ok(dlg) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR(title.as_ptr())) else {
            return;
        };
        if dlg.0.is_null() {
            return;
        }
        let _ = KillTimer(None, id);
        SC_CLOSE_DRIVE_TIMER.store(0, Ordering::SeqCst);

        let owner = HWND(SC_CLOSE_OWNER_RAW.load(Ordering::SeqCst) as *mut core::ffi::c_void);
        if !owner.0.is_null() && !IsWindowEnabled(owner).as_bool() {
            SC_CLOSE_OWNER_DISABLED_WHILE_OPEN.store(true, Ordering::SeqCst);
        }

        // Exact re-entrancy path triggered when clicking the titlebar 'X' button:
        // WM_SYSCOMMAND(SC_CLOSE) -> DefWindowProcW -> synchronous WM_CLOSE.
        SendMessageW(
            dlg,
            WM_SYSCOMMAND,
            Some(WPARAM(SC_CLOSE as usize)),
            Some(LPARAM(0)),
        );
    }
}

unsafe extern "system" fn sc_close_watchdog_timer(_hwnd: HWND, _msg: u32, id: usize, _time: u32) {
    // SAFETY: Aborting a hung modal loop if a regression occurs so tests fail fast instead of hanging.
    unsafe {
        let _ = KillTimer(None, id);
        SC_CLOSE_WATCHDOG_TIMER.store(0, Ordering::SeqCst);
        SC_CLOSE_TIMED_OUT.store(true, Ordering::SeqCst);
        PostQuitMessage(0);
    }
}

fn run_with_sc_close_timers<F: FnOnce()>(owner: HWND, target_kind: usize, f: F) {
    SC_CLOSE_OWNER_RAW.store(owner.0 as usize, Ordering::SeqCst);
    SC_CLOSE_OWNER_DISABLED_WHILE_OPEN.store(false, Ordering::SeqCst);
    SC_CLOSE_TIMED_OUT.store(false, Ordering::SeqCst);
    SC_CLOSE_TARGET_KIND.store(target_kind, Ordering::SeqCst);

    // SAFETY: Installing drive + watchdog thread timers for the modal dialog test.
    let drive_tid = unsafe { SetTimer(None, 0, 25, Some(sc_close_drive_timer)) };
    let watch_tid = unsafe { SetTimer(None, 0, 3000, Some(sc_close_watchdog_timer)) };
    assert_ne!(drive_tid, 0);
    assert_ne!(watch_tid, 0);
    SC_CLOSE_DRIVE_TIMER.store(drive_tid, Ordering::SeqCst);
    SC_CLOSE_WATCHDOG_TIMER.store(watch_tid, Ordering::SeqCst);

    f();

    for slot in [&SC_CLOSE_DRIVE_TIMER, &SC_CLOSE_WATCHDOG_TIMER] {
        let leftover = slot.swap(0, Ordering::SeqCst);
        if leftover != 0 {
            // SAFETY: Cleaning up thread timer after modal exit.
            unsafe {
                let _ = KillTimer(None, leftover);
            }
        }
    }
    // Drain any watchdog WM_QUIT if it fired so later tests stay clean.
    let mut m = MSG::default();
    // SAFETY: Draining any queued WM_QUIT from current test thread.
    unsafe { while PeekMessageW(&mut m, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool() {} }

    assert!(
        !SC_CLOSE_TIMED_OUT.load(Ordering::SeqCst),
        "Modal dialog (kind={target_kind}) hung after WM_SYSCOMMAND(SC_CLOSE)!"
    );
    assert!(
        SC_CLOSE_OWNER_DISABLED_WHILE_OPEN.load(Ordering::SeqCst),
        "Owner window should be disabled while modal dialog (kind={target_kind}) is open"
    );
    // SAFETY: Verifying owner window is re-enabled after modal closes.
    assert!(
        unsafe { IsWindowEnabled(owner) }.as_bool(),
        "Owner window remained permanently disabled after closing modal dialog (kind={target_kind})!"
    );
}

#[test]
fn settings_sits_between_search_and_minimize_and_leaves_the_pill() {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        HTCAPTION, HTCLIENT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, WM_NCHITTEST,
    };
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());
    let root = format!(r"Software\PixGlide_Test_Titlebar_{}", std::process::id());
    let settings = Rc::new(SettingsManager::new(&root));
    let theme = Rc::new(ThemeManager::new(&settings.theme_mode()));
    let assoc = Rc::new(FileAssociationManager::new(
        format!(r"{root}\Classes"),
        None,
    ));
    {
        let win = MainWindow::new(rc, settings, theme, assoc, None, None);
        assert!(win.create_and_show(false));
        let hwnd = win.hwnd();
        let scale = win.dpi_scale();
        // SAFETY: Resize and send hit tests to our own UI-thread window only.
        unsafe {
            for width in [920.0_f32, 500.0] {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    (width * scale).round() as i32,
                    (500.0 * scale).round() as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .unwrap();
                let mut client = RECT::default();
                GetClientRect(hwnd, &mut client).unwrap();
                let w = client.right as f32 / scale;
                let mut origin = POINT::default();
                assert!(ClientToScreen(hwnd, &mut origin).as_bool());
                let hit = |x: f32, y: f32| {
                    let pt = make_lparam(
                        origin.x + (x * scale).round() as i32,
                        origin.y + (y * scale).round() as i32,
                    );
                    SendMessageW(hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(pt)).0
                };
                let gear = win.toolbar_btn_rect(BTN_SETTINGS);
                let pixel = 1.0 / scale;
                assert!((gear.right - gear.left - 36.0).abs() <= pixel);
                assert!((gear.bottom - gear.top - 36.0).abs() <= pixel);
                assert!((w - 3.0 * 46.0 - gear.right - 12.0).abs() <= pixel);
                let cx = (gear.left + gear.right) * 0.5;
                for y in [2.0, 19.0, 35.0] {
                    assert_eq!(hit(cx, y), HTCLIENT as isize);
                }
                assert_eq!(hit(gear.right + 6.0, 19.0), HTCAPTION as isize);
                assert_eq!(hit(gear.left - 4.0, 19.0), HTCAPTION as isize);
                let search_left = gear.left - 8.0 - if w >= 680.0 { 112.0 } else { 32.0 };
                assert_eq!(hit(search_left + 3.0, 19.0), HTCLIENT as isize);
                assert_eq!(hit(gear.left - 10.0, 19.0), HTCLIENT as isize);
                assert_eq!(hit(search_left - 6.0, 19.0), HTCAPTION as isize);
                let first = win.toolbar_btn_rect(BTN_ZOOM_OUT);
                let last = win.toolbar_btn_rect(BTN_FULLSCREEN);
                assert!(last.top > gear.bottom);
                // The last button should end as far from the right edge as zoom starts from the left.
                assert!((first.left + last.right - w).abs() <= 2.0 * pixel);
                SendMessageW(
                    hwnd,
                    WM_LBUTTONDOWN,
                    Some(WPARAM(MK_LBUTTON)),
                    Some(rect_center_lparam(gear, scale)),
                );
                assert_eq!(win.pressed_toolbar_btn(), BTN_SETTINGS as i32);
                let gap = make_lparam(
                    ((gear.left - 4.0) * scale).round() as i32,
                    (19.0 * scale).round() as i32,
                );
                SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(gap));
                assert_eq!(win.pressed_toolbar_btn(), -1);
                assert_ne!(GetCapture(), hwnd);
            }
            let f11 = WPARAM(windows::Win32::UI::Input::KeyboardAndMouse::VK_F11.0 as usize);
            SendMessageW(hwnd, WM_KEYDOWN, Some(f11), Some(LPARAM(0)));
            let hidden = win.toolbar_btn_rect(BTN_SETTINGS);
            assert_eq!(hidden.left, hidden.right);
            SendMessageW(hwnd, WM_KEYDOWN, Some(f11), Some(LPARAM(0)));
            let shown = win.toolbar_btn_rect(BTN_SETTINGS);
            assert!(shown.right > shown.left);
        }
    }
    delete_test_reg_tree(&root);
}

#[test]
fn modal_dialogs_close_via_sc_close_without_hanging_or_locking_owner() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());

    let reg_settings = r"Software\PixGlide_RustTest_ModalClose_Settings";
    let reg_assoc = r"Software\PixGlide_RustTest_ModalClose_Assoc";
    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);

    let settings = Rc::new(SettingsManager::new(reg_settings));
    let theme_mgr = Rc::new(ThemeManager::new(&settings.theme_mode()));
    let file_assoc = Rc::new(FileAssociationManager::new(reg_assoc, None));

    {
        let win = MainWindow::new(
            rc.clone(),
            settings.clone(),
            theme_mgr.clone(),
            file_assoc.clone(),
            None,
            None,
        );
        assert!(win.create_and_show(false));
        let owner = win.hwnd();
        assert!(!owner.0.is_null());
        // SAFETY: Querying owner enabled state.
        assert!(unsafe { IsWindowEnabled(owner) }.as_bool());

        // Exercise the actual Settings control and release capture before entering its modal loop.
        let gear = win.toolbar_btn_rect(BTN_SETTINGS);
        let center = rect_center_lparam(gear, win.dpi_scale());
        run_with_sc_close_timers(owner, 1, || {
            // SAFETY: Synthetic client mouse input on the owned test window.
            unsafe {
                SendMessageW(
                    owner,
                    WM_LBUTTONDOWN,
                    Some(WPARAM(MK_LBUTTON)),
                    Some(center),
                );
                assert_eq!(GetCapture(), owner);
                SendMessageW(owner, WM_LBUTTONUP, Some(WPARAM(0)), Some(center));
                assert_ne!(GetCapture(), owner);
            }
        });

        // 2. Resize dialog closed via WM_SYSCOMMAND(SC_CLOSE)
        run_with_sc_close_timers(owner, 2, || {
            let res = show_resize_dialog(owner, rc.clone(), &theme_mgr, 800, 600, true, "");
            assert_eq!(res.mode, EditSaveMode::Cancelled);
        });

        // 3. Confirm/Notice dialog closed via WM_SYSCOMMAND(SC_CLOSE)
        run_with_sc_close_timers(owner, 3, || {
            let accepted =
                show_confirm_dialog(owner, &rc, &theme_mgr, "Confirm Close", "Regression check");
            assert!(!accepted);
        });

        // 4. Verify MainWindow remains fully clickable after closing all three modal dialogs
        let sc = win.dpi_scale();
        let info_lp = rect_center_lparam(win.toolbar_btn_rect(BTN_INFO), sc);
        assert!(!win.info_panel_visible());
        // SAFETY: Clicking Info toolbar button on the restored owner window.
        unsafe {
            SendMessageW(
                owner,
                WM_LBUTTONDOWN,
                Some(WPARAM(MK_LBUTTON)),
                Some(info_lp),
            );
            SendMessageW(owner, WM_LBUTTONUP, Some(WPARAM(0)), Some(info_lp));
        }
        assert!(
            win.info_panel_visible(),
            "MainWindow failed to respond to click after closing modal dialogs!"
        );
    }

    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);
}

#[test]
fn review_regressions_format_cache_isolation_filmstrip_bounds_inline_clamp_and_palette() {
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_WRAP,
    };

    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rc = RenderContext::new();
    assert!(rc.initialize());

    // 1. Wrapping text formats must not alias or mutate each other in RenderContext cache
    let wrap_fmt = rc
        .create_wrapping_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_WRAP,
        )
        .expect("wrap fmt");
    let emerg_fmt = rc
        .create_wrapping_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        )
        .expect("emergency break fmt");
    // SAFETY: Reading immutable word wrapping mode from valid IDWriteTextFormat instances.
    unsafe {
        assert_eq!(wrap_fmt.GetWordWrapping(), DWRITE_WORD_WRAPPING_WRAP);
        assert_eq!(
            emerg_fmt.GetWordWrapping(),
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK
        );
    }

    // 2. RenderContext::upload_bitmap rejects malformed truncated ImageBuffer cleanly
    let dev = rc.d2d_device().expect("D2D device");
    // SAFETY: Creating offscreen DC.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }.expect("DC");
    let bad_buf = ImageBuffer {
        width: 32,
        height: 32,
        stride: 128,
        has_alpha: false,
        pixels: vec![0u8; 64],
    };
    assert!(rc.upload_bitmap(&dc, &bad_buf).is_none());

    // 3. FilmstripDrawer::request_visible_thumbs does not panic when image_list shrinks below scroll_x
    let mut strip = FilmstripDrawer::new();
    strip.set_visible(true);
    strip.set_bounds(D2D_RECT_F {
        left: 0.0,
        top: 500.0,
        right: 400.0,
        bottom: 572.0,
    });
    strip.ensure_index_visible(99, 100);
    let shrunk = [std::path::PathBuf::from(r"C:\nonexistent_a.png")];
    // Passing a non-null dummy HWND isn't needed; call ensure_index_visible + on_wheel + hit_test
    assert!(strip.hit_test(5.0, 520.0, shrunk.len()).is_none()); // side margin excluded
    assert!(strip.on_wheel(100.0, 520.0, -120, shrunk.len())); // clamps stale scroll_x -> 0.0
    assert!(!strip.on_wheel(100.0, 520.0, -120, shrunk.len())); // now unscrollable -> returns false

    // 4. InlineEditor Free crop drag on extreme panorama (10000x100) must never panic on clamp
    let mut editor = InlineEditor::new();
    let bmp = rc
        .upload_bitmap(&dc, &ImageBuffer::allocate(64, 4, false).expect("alloc"))
        .expect("bmp");
    let canvas_r = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: 800.0,
        bottom: 600.0,
    };
    editor.enter_crop(bmp, 10_000, 100, true);
    // Paint once to compute layout rects
    let target_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: Creating offscreen target to drive InlineEditor layout.
    let target = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: 800,
                height: 600,
            },
            None,
            0,
            &target_props,
        )
    }
    .expect("target");
    let mut icons = IconRenderer::new();
    // SAFETY: Painting InlineEditor once to populate button/image layout rects.
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
        editor.paint(&dc, &rc, &mut icons, canvas_r, dark_palette());
        let _ = dc.EndDraw(None, None);
    }
    // Select 9:16 preset (creates tiny normalized width < 0.04 on 10000x100 panorama), then Free, then drag
    // Ratio chips start near left of bar (bar_t ~ 526, chips: Free, 1:1, 4:3, 16:9, 3:2, 9:16)
    let _ = editor.on_mouse_down(295.0, 555.0, canvas_r); // 9:16 chip
    let _ = editor.on_mouse_down(50.0, 555.0, canvas_r); // Free chip
    let _ = editor.on_mouse_down(400.0, 270.0, canvas_r);
    let _ = editor.on_mouse_move(10.0, 270.0, canvas_r);
    let _ = editor.on_mouse_up();
    let _ = editor.on_mouse_down(40.0, 270.0, canvas_r);
    let _ = editor.on_mouse_move(5.0, 270.0, canvas_r);
    let _ = editor.on_mouse_up();

    // 5. CommandPalette::on_mouse_down clicking bottom padding below MAX_VISIBLE_ROWS must not execute hidden item
    let mut pal = CommandPalette::new();
    pal.set_viewport(1000.0, 700.0);
    let files: Vec<std::path::PathBuf> = (0..20)
        .map(|i| std::path::PathBuf::from(format!("img_{i:02}.png")))
        .collect();
    pal.open(true, &files);
    assert!(pal.filtered_len() > 8);
    // panel_rect top = clamp(700*0.16=112, 52, 120) = 112; list_rect top = 112+54 = 166;
    // 8 rows * 36 = 288 => rows end at 454; padding extends to list_rect bottom = 112 + (56 + 288 + 16) - 8 = 464.
    let pad_act = pal.on_mouse_down(500.0, 458.0);
    assert_eq!(
        pad_act,
        PaletteAction::None,
        "clicking in bottom padding must not execute hidden row 8"
    );
}

#[test]
fn app_icon_and_gpu_gaussian_pill_shadow_invariants() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());

    let dev = rc.d2d_device().expect("D2D device must be initialized");
    // SAFETY: Creating an offscreen Direct2D device context on the valid test device.
    let dc = unsafe { dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }
        .expect("CreateDeviceContext must succeed");

    // 1. Embedded app icon (`assets/pixglide.png`) decodes, uploads to GPU, and has real multi-color pixels.
    let icon_bmp = rc
        .app_icon_bitmap(&dc)
        .expect("embedded app icon must upload cleanly");
    let icon_buf = rc.readback_bitmap(&dc, &icon_bmp, true);
    assert!(icon_buf.width >= 64 && icon_buf.height >= 64);
    let mut distinct_colors = std::collections::HashSet::new();
    for y in (0..icon_buf.height as usize).step_by(8) {
        for x in (0..icon_buf.width as usize).step_by(8) {
            let off = y * icon_buf.stride + x * 4;
            let a = icon_buf.pixels[off + 3];
            if a > 200 {
                distinct_colors.insert((
                    icon_buf.pixels[off] / 16,
                    icon_buf.pixels[off + 1] / 16,
                    icon_buf.pixels[off + 2] / 16,
                ));
            }
        }
    }
    assert!(
        distinct_colors.len() >= 8,
        "app icon must contain multi-color artwork rather than a flat solid square, got {} buckets",
        distinct_colors.len()
    );

    // 2. GPU rounded drop shadow: zero interior bleed-through + smooth monotonic Gaussian falloff.
    let w = 240.0_f32;
    let h = 46.0_f32;
    let radius = 23.0_f32;
    let sh = rc
        .get_or_create_rounded_shadow(w, h, radius, 6.0, 3.0, 96.0)
        .expect("GPU Gaussian shadow bitmap must build cleanly");
    let sh_buf = rc.readback_bitmap(&dc, &sh.bitmap, true);
    assert!(!sh_buf.is_empty());

    let alpha_at = |x: usize, y: usize| -> u8 { sh_buf.pixels[y * sh_buf.stride + x * 4 + 3] };
    let pad = sh.pad_dip.round() as usize;
    let cx = pad + (w as usize) / 2;
    let pill_top = pad;
    let pill_bot = pad + (h as usize);

    // Interior pixels (including right near the top edge where old unblurred shadows bled through) must be empty.
    for dy in [2usize, 4, 10, 23, 40, 44] {
        assert_eq!(
            alpha_at(cx, pill_top + dy),
            0,
            "shadow must be punched out inside pill at interior dy={dy}"
        );
    }

    // Outside bottom edge: smooth monotonic Gaussian falloff with many intermediate alpha levels (no hard steps).
    let mut prev_a = 255u8;
    let mut distinct_steps = std::collections::HashSet::new();
    for dy in 1..=16usize {
        let a = alpha_at(cx, pill_bot + dy);
        assert!(
            a <= prev_a.saturating_add(1),
            "shadow alpha must decrease smoothly moving away from bottom edge (dy={dy}: {a} > {prev_a})"
        );
        distinct_steps.insert(a);
        prev_a = a;
    }
    assert!(
        alpha_at(cx, pill_bot + 1) >= 120,
        "peak shadow alpha right below pill should be visible"
    );
    assert!(
        distinct_steps.len() >= 10,
        "true Gaussian blur should produce smooth gradient levels, got only {} distinct values",
        distinct_steps.len()
    );
    assert!(
        alpha_at(cx, (sh_buf.height as usize) - 1) <= 2,
        "shadow must fade near zero before bitmap edge (no hard clipping)"
    );

    // 3. Full `draw_glass_pill` over a solid backdrop must have uniform interior translucency (no top-edge shadow banding).
    let target_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: Creating offscreen render target to measure actual rendered glass pill pixels.
    let target = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: 320,
                height: 120,
            },
            None,
            0,
            &target_props,
        )
    }
    .expect("target");
    let pill = D2D_RECT_F {
        left: 40.0,
        top: 30.0,
        right: 280.0,
        bottom: 76.0,
    };
    // SAFETY: Rendering backdrop + glass pill onto offscreen target.
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.Clear(Some(
            &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                r: 0.90,
                g: 0.90,
                b: 0.92,
                a: 1.0,
            },
        ));
        pixglide_ui::widgets::draw_glass_pill(&dc, &rc, pill, 23.0, light_palette(), 0.86);
        dc.EndDraw(None, None).expect("EndDraw");
        dc.SetTarget(None);
    }
    let rendered = rc.readback_bitmap(&dc, &target, false);
    let rgb_at = |x: usize, y: usize| -> (u8, u8, u8) {
        let off = y * rendered.stride + x * 4;
        (
            rendered.pixels[off + 2],
            rendered.pixels[off + 1],
            rendered.pixels[off],
        )
    };
    // Compare interior rows just inside top border (y=33), middle (y=53), and near bottom (y=72)
    let top_in = rgb_at(160, 33);
    let mid_in = rgb_at(160, 53);
    let bot_in = rgb_at(160, 72);
    assert_eq!(
        top_in, mid_in,
        "translucent glass pill must not show horizontal shadow band near top edge"
    );
    assert_eq!(
        mid_in, bot_in,
        "translucent glass pill interior must stay uniform from top to bottom"
    );

    // 4. Caption glyphs (Minimize / Restore / Close) snap strictly to physical pixels with full ink contrast.
    let cap_target = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: 138,
                height: 38,
            },
            None,
            0,
            &target_props,
        )
    }
    .expect("caption target");
    // SAFETY: Drawing all 3 caption buttons onto crisp white 96 DPI target.
    unsafe {
        dc.SetTarget(&cap_target);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
        dc.Clear(Some(
            &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        ));
        let black = pixglide_ui::rgb_f(0, 0, 0);
        pixglide_ui::widgets::draw_caption_glyph(
            &dc,
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: 46.0,
                bottom: 38.0,
            },
            pixglide_ui::widgets::CaptionGlyph::Minimize,
            black,
        );
        pixglide_ui::widgets::draw_caption_glyph(
            &dc,
            D2D_RECT_F {
                left: 46.0,
                top: 0.0,
                right: 92.0,
                bottom: 38.0,
            },
            pixglide_ui::widgets::CaptionGlyph::Restore,
            black,
        );
        pixglide_ui::widgets::draw_caption_glyph(
            &dc,
            D2D_RECT_F {
                left: 92.0,
                top: 0.0,
                right: 138.0,
                bottom: 38.0,
            },
            pixglide_ui::widgets::CaptionGlyph::Close,
            black,
        );
        dc.EndDraw(None, None).expect("EndDraw caption");
        dc.SetTarget(None);
    }
    let cap_buf = rc.readback_bitmap(&dc, &cap_target, false);
    let cap_luma = |x: usize, y: usize| -> u8 { cap_buf.pixels[y * cap_buf.stride + x * 4] };
    // Minimize center column (x=23): must have exactly ONE pure-black (0) pixel row and zero gray-smeared rows.
    let mut min_black_rows = 0usize;
    let mut min_gray_rows = 0usize;
    for y in 0..38usize {
        let v = cap_luma(23, y);
        if v == 0 {
            min_black_rows += 1;
        } else if v < 255 {
            min_gray_rows += 1;
        }
    }
    assert_eq!(
        min_black_rows, 1,
        "Minimize bar must be exactly 1 solid black pixel tall at 96 DPI"
    );
    assert_eq!(
        min_gray_rows, 0,
        "Minimize bar must have zero sub-pixel anti-aliased gray smear"
    );
    // Restore button (x=46..92): must contain pure-black (0) strokes with zero gray smear.
    let mut restore_black = 0usize;
    let mut restore_gray = 0usize;
    for y in 0..38usize {
        for x in 46..92usize {
            let v = cap_luma(x, y);
            if v == 0 {
                restore_black += 1;
            } else if v < 255 {
                restore_gray += 1;
            }
        }
    }
    assert!(
        restore_black >= 40,
        "Restore icon must draw full crisp front+back squares"
    );
    assert_eq!(
        restore_gray, 0,
        "Restore icon must have zero sub-pixel gray blur"
    );
    // Close button (`×`, x=92..138): crisp dark core (< 50) with light AA shoulders (>= 180 on white).
    let mut close_dark_core = 0usize;
    let mut close_heavy_mid = 0usize;
    for y in 0..38usize {
        for x in 92..138usize {
            let v = cap_luma(x, y);
            if v < 50 {
                close_dark_core += 1;
            } else if v < 180 {
                close_heavy_mid += 1;
            }
        }
    }
    assert!(
        close_dark_core >= 16,
        "Close icon must have crisp dark diagonal core pixels"
    );
    assert_eq!(
        close_heavy_mid, 0,
        "Close icon must not have heavy over-thickened AA shoulders"
    );

    // 5. Restore icon at non-standard custom DPI (115% = 110.4 DPI) still snaps cleanly with zero gray smear.
    let dpi_115 = 96.0 * 1.15;
    let target_115_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: dpi_115,
        dpiY: dpi_115,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        colorContext: std::mem::ManuallyDrop::new(None),
    };
    // SAFETY: Creating 115% DPI offscreen target to verify fractional-DPI Restore glyph alignment.
    let target_115 = unsafe {
        dc.CreateBitmap(
            D2D_SIZE_U {
                width: 64,
                height: 48,
            },
            None,
            0,
            &target_115_props,
        )
    }
    .expect("115% target");
    // SAFETY: Drawing Restore glyph at 115% DPI.
    unsafe {
        dc.SetTarget(&target_115);
        dc.SetDpi(dpi_115, dpi_115);
        dc.BeginDraw();
        dc.Clear(Some(
            &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        ));
        pixglide_ui::widgets::draw_caption_glyph(
            &dc,
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: 46.0,
                bottom: 38.0,
            },
            pixglide_ui::widgets::CaptionGlyph::Restore,
            pixglide_ui::rgb_f(0, 0, 0),
        );
        dc.EndDraw(None, None).expect("EndDraw 115%");
        dc.SetTarget(None);
    }
    let buf_115 = rc.readback_bitmap(&dc, &target_115, false);
    let mut black_115 = 0usize;
    let mut gray_115 = 0usize;
    for y in 0..buf_115.height as usize {
        for x in 0..buf_115.width as usize {
            let v = buf_115.pixels[y * buf_115.stride + x * 4];
            if v == 0 {
                black_115 += 1;
            } else if v < 255 {
                gray_115 += 1;
            }
        }
    }
    assert!(
        black_115 >= 48,
        "115% DPI Restore glyph must draw crisp black strokes"
    );
    assert_eq!(
        gray_115, 0,
        "115% DPI Restore glyph must have zero gray smear"
    );
}

#[test]
fn borderless_startup_has_zero_native_nc_inset_and_uncloaks_at_final_geometry() {
    let _guard = GUI_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let rc = Rc::new(RenderContext::new());
    assert!(rc.initialize());

    let reg_settings = r"Software\PixGlide_RustTest_StartupFrame_Settings";
    let reg_assoc = r"Software\PixGlide_RustTest_StartupFrame_Assoc";
    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);

    let settings = Rc::new(SettingsManager::new(reg_settings));
    let theme_mgr = Rc::new(ThemeManager::new("light"));
    let file_assoc = Rc::new(FileAssociationManager::new(reg_assoc, None));

    {
        let win = MainWindow::new(rc.clone(), settings, theme_mgr, file_assoc, None, None);
        assert!(win.create_and_show(true));
        let hwnd = win.hwnd();
        assert!(!hwnd.0.is_null());

        // 1. Window must be cleanly uncloaked after initial cloaked Present().
        let mut cloaked: u32 = 1;
        // SAFETY: Querying `DWMWA_CLOAKED` (14) on valid owned HWND.
        let dwm_ok = unsafe {
            windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(14),
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
        };
        if dwm_ok {
            assert_eq!(cloaked, 0, "window must not remain cloaked after startup");
        }

        // 2. Client origin and size must already match final monitor work area with zero top inset.
        let mut origin_before = POINT::default();
        let mut cr_before = RECT::default();
        // SAFETY: Querying client rect and screen origin on valid owned HWND.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin_before);
            let _ = GetClientRect(hwnd, &mut cr_before);
        }
        assert!(cr_before.right > 0 && cr_before.bottom > 0);

        // 3. `WM_NCCALCSIZE` with wParam=0 must leave rect unchanged (zero 31px native titlebar).
        let mut probe_rect = RECT {
            left: 100,
            top: 100,
            right: 1220,
            bottom: 840,
        };
        // SAFETY: Sending synthetic `WM_NCCALCSIZE` (wParam=0) to verify borderless contract.
        unsafe {
            let _ = SendMessageW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_NCCALCSIZE,
                Some(WPARAM(0)),
                Some(LPARAM(&mut probe_rect as *mut RECT as isize)),
            );
        }
        assert_eq!(
            probe_rect.top, 100,
            "WM_NCCALCSIZE(wp=0) must not reserve a native OS titlebar inset"
        );

        // 4. Activation (`bring_to_front` + `WM_NCACTIVATE` + message pump) must never shift client origin or size.
        win.bring_to_front();
        let mut msg = MSG::default();
        // SAFETY: Pumping queued startup messages on owned test window.
        unsafe {
            while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
                let _ = windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
            }
        }
        let mut origin_after = POINT::default();
        let mut cr_after = RECT::default();
        // SAFETY: Re-querying client rect and screen origin after activation and message pump.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin_after);
            let _ = GetClientRect(hwnd, &mut cr_after);
        }
        assert_eq!(
            (origin_before.x, origin_before.y),
            (origin_after.x, origin_after.y),
            "client origin must never shift downward after startup reveal"
        );
        assert_eq!(
            (cr_before.right, cr_before.bottom),
            (cr_after.right, cr_after.bottom),
            "client dimensions must never change after startup reveal"
        );
    }

    delete_test_reg_tree(reg_settings);
    delete_test_reg_tree(reg_assoc);
}
