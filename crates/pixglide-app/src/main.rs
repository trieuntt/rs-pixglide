#![windows_subsystem = "windows"]

mod coordinator;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pixglide_core::{
    ImageBuffer, decode_svg_memory, is_avif_decoder_ready, is_heif_decoder_ready,
    is_jxl_decoder_ready, load_image_sync, save_image_to_path,
};
use pixglide_ui::{RenderContext, ThemeManager};
use pixglide_win32::{
    DEFAULT_CLASSES_ROOT, DEFAULT_SETTINGS_ROOT, FileAssociationManager, PrimaryElectionLock,
    SettingsManager, default_ipc_server_name, to_wide_null, try_send_to_primary,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MB_ICONERROR, MB_OK, MSG, MessageBoxW, TranslateMessage,
};
use windows::core::PCWSTR;

use crate::coordinator::WindowCoordinator;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn run_self_test(report_path: &Path) -> ExitCode {
    // SAFETY: Initializing single-threaded COM apartment for WIC codecs during self-test.
    let com_init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let result = run_self_test_inner();
    let exit_code = match result {
        Ok(summary) => {
            let _ = std::fs::write(report_path, summary.as_bytes());
            ExitCode::SUCCESS
        }
        Err(err) => {
            let _ = std::fs::write(report_path, format!("FAIL: {err}").as_bytes());
            ExitCode::FAILURE
        }
    };
    if com_init {
        // SAFETY: Matching `CoInitializeEx` on the same thread.
        unsafe {
            CoUninitialize();
        }
    }
    exit_code
}

fn run_self_test_inner() -> Result<String, String> {
    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = std::env::temp_dir().join(format!("pixglide_rs_selftest_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let _dir_guard = TempDirGuard(dir.clone());
    let sample = dir.join("selftest.png");

    let mut img = ImageBuffer::allocate(320, 120, false)
        .ok_or_else(|| "ImageBuffer::allocate failed".to_string())?;
    for px in img.pixels.as_chunks_mut::<4>().0 {
        px[0] = 210;
        px[1] = 120;
        px[2] = 40;
        px[3] = 255;
    }

    let (sok, smsg) = save_image_to_path(&img, &sample, 92, None);
    if !sok {
        return Err(format!("save_image_to_path failed: {smsg}"));
    }
    let loaded = load_image_sync(&sample);

    if !loaded.error.is_empty() {
        return Err(format!("load_image_sync failed: {}", loaded.error));
    }
    if loaded.image.is_empty() {
        return Err("load_image_sync returned empty image".to_string());
    }
    if loaded.image.width != 320 || loaded.image.height != 120 {
        return Err(format!(
            "Unexpected dimensions: {}x{}",
            loaded.image.width, loaded.image.height
        ));
    }
    if !is_avif_decoder_ready() {
        return Err("AVIF decoder not ready".to_string());
    }
    if !is_heif_decoder_ready() {
        return Err("HEIF decoder not ready".to_string());
    }
    if !is_jxl_decoder_ready() {
        return Err("JXL decoder not ready".to_string());
    }

    let svg_doc = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0078d4"/></svg>"##;
    let svg = decode_svg_memory(svg_doc).map_err(|e| format!("SVG decode failed: {e}"))?;
    if svg.image.width != 1024 || svg.image.height != 1024 {
        return Err(format!(
            "Unexpected SVG dimensions: {}x{}",
            svg.image.width, svg.image.height
        ));
    }

    Ok(
        "OK: Image Loader + AVIF + HEIF + JXL + SVG + moxcms + zune-jpeg + mimalloc ready"
            .to_string(),
    )
}

fn parse_initial_file() -> Option<PathBuf> {
    let arg = std::env::args_os().nth(1)?;
    if arg.is_empty() {
        return None;
    }
    let cand = PathBuf::from(arg);
    if cand.is_file() { Some(cand) } else { None }
}

fn main() -> ExitCode {
    // 1. Optional build/CI self-test hook (`PIXGLIDE_SELF_TEST_OUT`)
    if let Some(report_path) = std::env::var_os("PIXGLIDE_SELF_TEST_OUT")
        && !report_path.is_empty()
    {
        return run_self_test(Path::new(&report_path));
    }

    let initial_file = parse_initial_file();
    let server_name = default_ipc_server_name();

    // 2. Fast-path: hand off to running primary process before GUI/GPU init
    if try_send_to_primary(&server_name, initial_file.as_deref(), 1500) {
        return ExitCode::SUCCESS;
    }

    // 3. Primary-election lock coalesces concurrent Explorer launches into one process
    let mut primary_lock = PrimaryElectionLock::new(&server_name);
    if !primary_lock.try_lock() {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if try_send_to_primary(&server_name, initial_file.as_deref(), 1500) {
                return ExitCode::SUCCESS;
            }
            if primary_lock.try_lock() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !primary_lock.is_locked()
            && try_send_to_primary(&server_name, initial_file.as_deref(), 1500)
        {
            return ExitCode::SUCCESS;
        }
    }

    // 4. Primary process initialization
    let aumid = to_wide_null("PixGlide.DesktopImageViewer.1");
    // SAFETY: Configuring PerMonitorV2 DPI awareness, taskbar AUMID, and STA COM apartment at startup.
    let com_init = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(aumid.as_ptr()));
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok()
    };

    let exit_code = {
        let render_ctx = Rc::new(RenderContext::new());
        if !render_ctx.initialize() {
            let msg = to_wide_null("Failed to initialize Direct2D / Direct3D11 graphics.");
            let title = to_wide_null("PixGlide");
            // SAFETY: Displaying fatal startup error dialog with null-terminated UTF-16 strings.
            unsafe {
                let _ = MessageBoxW(
                    None,
                    PCWSTR(msg.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_ICONERROR | MB_OK,
                );
            }
            ExitCode::FAILURE
        } else {
            let settings = Rc::new(SettingsManager::new(DEFAULT_SETTINGS_ROOT));
            let theme_mgr = Rc::new(ThemeManager::new(&settings.theme_mode()));
            let file_assoc = Rc::new(FileAssociationManager::new(DEFAULT_CLASSES_ROOT, None));

            let coordinator =
                WindowCoordinator::new(render_ctx, settings, theme_mgr, file_assoc, server_name);
            if primary_lock.is_locked() {
                let _ = coordinator.start_server();
            }
            if !coordinator.open_window(initial_file.as_deref()) {
                coordinator.shutdown();
                ExitCode::FAILURE
            } else {
                let mut msg = MSG::default();
                // SAFETY: Standard Win32 main UI message loop.
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                    // SAFETY: Translating and dispatching window messages on the UI thread.
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                coordinator.shutdown();
                ExitCode::SUCCESS
            }
        }
    };

    if com_init {
        // SAFETY: Matching `CoInitializeEx` on the same thread after all COM objects have been dropped.
        unsafe {
            CoUninitialize();
        }
    }
    primary_lock.unlock();
    exit_code
}
