#![cfg(windows)]

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use viewra_core::ImageBuffer;
use viewra_win32::{
    FileAssociationManager, IpcServer, PrimaryElectionLock, SettingsManager,
    copy_image_to_clipboard, copy_text_to_clipboard, default_ipc_server_name,
    read_clipboard_image_or_file, read_text_from_clipboard, to_wide_null, try_send_to_primary,
    wide_slice_to_string,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, RECT};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNORMAL, WINDOWPLACEMENT};
use windows::core::PCWSTR;

struct ScopedRegCleanup {
    path: String,
}

impl ScopedRegCleanup {
    fn new(path: &str) -> Self {
        let w = to_wide_null(path);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()));
        }
        Self {
            path: path.to_string(),
        }
    }
}

impl Drop for ScopedRegCleanup {
    fn drop(&mut self) {
        let w = to_wide_null(&self.path);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()));
        }
    }
}

// ---------------------------------------------------------------------------
// Settings & File Associations parity (test_settings_and_assoc.cpp)
// ---------------------------------------------------------------------------

#[test]
fn settings_round_trip_and_legacy_geometry_fallback() {
    let root = format!(
        r"Software\Viewra_Rs_UnitTest_Settings_{}",
        std::process::id()
    );
    let _cleanup = ScopedRegCleanup::new(&root);

    let mgr = SettingsManager::new(&root);
    assert_eq!(mgr.theme_mode(), "system");
    assert!(!mgr.remember_window_state());
    assert_eq!(mgr.wheel_action(), "zoom");
    assert!(!mgr.loop_navigation());
    assert!(mgr.confirm_delete());
    assert!(mgr.window_placement().is_none());

    let observed_theme = Rc::new(RefCell::new(String::new()));
    let obs_clone = Rc::clone(&observed_theme);
    mgr.on_theme_changed(move |t| {
        *obs_clone.borrow_mut() = t.to_string();
    });
    mgr.set_theme_mode("dark");
    assert_eq!(*observed_theme.borrow(), "dark");
    assert_eq!(mgr.theme_mode(), "dark");

    let observed_wheel = Rc::new(RefCell::new(String::new()));
    let obs_w = Rc::clone(&observed_wheel);
    mgr.on_wheel_action_changed(move |w| {
        *obs_w.borrow_mut() = w.to_string();
    });
    mgr.set_remember_window_state(true);
    mgr.set_wheel_action("navigate");
    assert_eq!(*observed_wheel.borrow(), "navigate");
    mgr.set_loop_navigation(true);
    mgr.set_confirm_delete(false);
    mgr.set_last_directory(r"C:\Ảnh\Test");

    let wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        showCmd: SW_SHOWNORMAL.0 as u32,
        rcNormalPosition: RECT {
            left: 100,
            top: 120,
            right: 1220,
            bottom: 860,
        },
        ..Default::default()
    };
    mgr.set_window_placement(&wp);

    let mgr2 = SettingsManager::new(&root);
    assert_eq!(mgr2.theme_mode(), "dark");
    assert!(mgr2.remember_window_state());
    assert_eq!(mgr2.wheel_action(), "navigate");
    assert!(mgr2.loop_navigation());
    assert!(!mgr2.confirm_delete());
    assert_eq!(mgr2.last_directory(), r"C:\Ảnh\Test");

    let restored = mgr2.window_placement().expect("restored placement");
    assert_eq!(restored.rcNormalPosition.left, 100);
    assert_eq!(restored.rcNormalPosition.right, 1220);

    // Simulate legacy Qt QByteArray blob (no "VRW1" magic) -> must return None cleanly
    unsafe {
        let mut hk = HKEY::default();
        let wsub = to_wide_null(&format!(r"{root}\window"));
        assert_eq!(
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wsub.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hk,
                None,
            ),
            ERROR_SUCCESS
        );
        let legacy_qt: [u8; 16] = [
            0x01, 0xD9, 0xD0, 0xCB, 0x00, 0x03, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let wname = to_wide_null("geometry");
        assert_eq!(
            RegSetValueExW(
                hk,
                PCWSTR(wname.as_ptr()),
                None,
                REG_BINARY,
                Some(&legacy_qt)
            ),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(hk);
    }
    assert!(mgr2.window_placement().is_none());
}

#[test]
fn file_associations_sync_and_preserve_foreign_defaults() {
    let classes_root = format!(
        r"Software\Viewra_Rs_UnitTest_Classes_{}",
        std::process::id()
    );
    let _cleanup = ScopedRegCleanup::new(&classes_root);

    // Plant a foreign default on .bmp to ensure unchecking does not delete it
    let foreign = "OtherApp.BMP";
    unsafe {
        let mut hk = HKEY::default();
        let wbmp = to_wide_null(&format!(r"{classes_root}\.bmp"));
        assert_eq!(
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wbmp.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hk,
                None,
            ),
            ERROR_SUCCESS
        );
        let wforeign = to_wide_null(foreign);
        let bytes = std::slice::from_raw_parts(wforeign.as_ptr().cast::<u8>(), wforeign.len() * 2);
        let wempty = to_wide_null("");
        assert_eq!(
            RegSetValueExW(hk, PCWSTR(wempty.as_ptr()), None, REG_SZ, Some(bytes)),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(hk);
    }

    let fa =
        FileAssociationManager::new(&classes_root, Some(PathBuf::from(r"C:\Viewra\Viewra.exe")));
    assert_eq!(fa.prog_id_for_ext(".PNG"), "Viewra.Image.png");
    assert_eq!(
        FileAssociationManager::type_name_for_ext(".jxl"),
        "JPEG XL Image"
    );
    assert_eq!(fa.open_command(), r#""C:\Viewra\Viewra.exe" "%1""#);

    let (saved_a, saved_ow) = fa.apply_associations(&[".png", ".heic"], &[".png", ".webp"]);
    assert_eq!(saved_a.len(), 2);
    assert_eq!(saved_ow.len(), 2);

    let (got_a, got_ow) = fa.get_integration_state();
    assert!(got_a.contains(".png"));
    assert!(got_a.contains(".heic"));
    assert!(!got_a.contains(".bmp"));
    assert!(got_ow.contains(".png"));
    assert!(got_ow.contains(".webp"));

    // Clear all -> foreign .bmp default must remain intact
    fa.apply_associations(&[], &[]);
    let (got_a2, got_ow2) = fa.get_integration_state();
    assert!(got_a2.is_empty());
    assert!(got_ow2.is_empty());

    unsafe {
        let mut hk = HKEY::default();
        let wbmp = to_wide_null(&format!(r"{classes_root}\.bmp"));
        assert_eq!(
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wbmp.as_ptr()),
                None,
                KEY_READ,
                &mut hk
            ),
            ERROR_SUCCESS
        );
        let mut buf = [0u16; 64];
        let mut sz = (buf.len() * 2) as u32;
        let wempty = to_wide_null("");
        assert_eq!(
            RegQueryValueExW(
                hk,
                PCWSTR(wempty.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&mut sz),
            ),
            ERROR_SUCCESS
        );
        let _ = RegCloseKey(hk);
        assert_eq!(wide_slice_to_string(&buf), foreign);
    }
}

// ---------------------------------------------------------------------------
// Named Pipe IPC & PrimaryElectionLock parity (test_ipc.cpp)
// ---------------------------------------------------------------------------

#[test]
fn named_pipe_round_trip_unicode_path_and_primary_lock() {
    assert!(default_ipc_server_name().starts_with("Viewra_IPC_"));

    let pipe_name = format!("Viewra_Rs_UnitTest_IPC_{}", std::process::id());

    let mut lock1 = PrimaryElectionLock::new(&pipe_name);
    assert!(lock1.try_lock());
    assert!(lock1.is_locked());
    lock1.unlock();
    assert!(!lock1.is_locked());

    let tmp_file = std::env::temp_dir().join("viewra_rs_ipc_ảnh_test.png");
    fs::write(&tmp_file, b"x").expect("write tmp file");

    let recv_state = Arc::new((Mutex::new((false, None::<PathBuf>)), Condvar::new()));
    let rs_cb = Arc::clone(&recv_state);

    let mut server = IpcServer::new(
        &pipe_name,
        Arc::new(move |p| {
            let (mtx, cv) = &*rs_cb;
            let mut g = mtx.lock().unwrap();
            *g = (true, p);
            cv.notify_all();
        }),
    );
    assert!(server.start());
    thread::sleep(Duration::from_millis(40));

    assert!(try_send_to_primary(&pipe_name, Some(&tmp_file), 1500));

    let received_path = {
        let (mtx, cv) = &*recv_state;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut g = mtx.lock().unwrap();
        while !g.0 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for IPC delivery");
            let (ng, _) = cv.wait_timeout(g, rem).unwrap();
            g = ng;
        }
        g.1.clone()
    };

    let got = received_path.expect("expected received path");
    assert_eq!(
        got.file_name().unwrap().to_string_lossy(),
        "viewra_rs_ipc_ảnh_test.png"
    );

    server.stop();
    let _ = fs::remove_file(&tmp_file);
}

#[test]
fn concurrent_burst_clients_all_delivered_without_pipe_gap() {
    let pipe_name = format!("Viewra_Rs_UnitTest_Burst_{}", std::process::id());
    let tmp_file = std::env::temp_dir().join("viewra_rs_ipc_burst.png");
    fs::write(&tmp_file, b"x").expect("write tmp file");

    const CLIENTS: usize = 8;
    let recv_state = Arc::new((Mutex::new(0usize), Condvar::new()));
    let rs_cb = Arc::clone(&recv_state);

    let mut server = IpcServer::new(
        &pipe_name,
        Arc::new(move |p| {
            if p.is_some() {
                let (mtx, cv) = &*rs_cb;
                let mut g = mtx.lock().unwrap();
                *g += 1;
                cv.notify_all();
            }
        }),
    );
    assert!(server.start());
    thread::sleep(Duration::from_millis(40));

    // Launch 8 concurrent clients simulating Windows Explorer multi-select open
    let sent_ok = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::with_capacity(CLIENTS);
    for _ in 0..CLIENTS {
        let pn = pipe_name.clone();
        let tf = tmp_file.clone();
        let so = Arc::clone(&sent_ok);
        handles.push(thread::spawn(move || {
            if try_send_to_primary(&pn, Some(&tf), 3000) {
                so.fetch_add(1, Ordering::SeqCst);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let received_count = {
        let (mtx, cv) = &*recv_state;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut g = mtx.lock().unwrap();
        while *g < CLIENTS {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let (ng, _) = cv.wait_timeout(g, rem).unwrap();
            g = ng;
        }
        *g
    };

    assert_eq!(sent_ok.load(Ordering::SeqCst), CLIENTS);
    assert_eq!(received_count, CLIENTS);

    // Verify cross-thread PrimaryElectionLock contention
    let mut lock_main = PrimaryElectionLock::new(&pipe_name);
    assert!(lock_main.try_lock());
    let pn_other = pipe_name.clone();
    let other_acquired = thread::spawn(move || {
        let mut lock_other = PrimaryElectionLock::new(&pn_other);
        lock_other.try_lock()
    })
    .join()
    .unwrap();
    assert!(!other_acquired);
    lock_main.unlock();

    server.stop();
    let _ = fs::remove_file(&tmp_file);
}

// ---------------------------------------------------------------------------
// Shell / Clipboard round-trip tests
// ---------------------------------------------------------------------------

#[test]
fn clipboard_text_and_dib_image_round_trip() {
    let hwnd = HWND::default();

    // 1. Unicode text round-trip
    let sample = "Camera: Canon EOS R5 — Ảnh 2026";
    if copy_text_to_clipboard(hwnd, sample) {
        let got = read_text_from_clipboard(hwnd);
        assert_eq!(got.as_deref(), Some(sample));
    }

    // 2. CF_DIB image copy + CF_BITMAP read round-trip
    let mut img = ImageBuffer::allocate(16, 12, false).expect("alloc");
    for px in img.pixels.as_chunks_mut::<4>().0 {
        px[0] = 40; // B
        px[1] = 150; // G
        px[2] = 220; // R
        px[3] = 255; // A
    }
    if copy_image_to_clipboard(hwnd, &img) {
        let read_back = read_clipboard_image_or_file(hwnd);
        let got_img = read_back.image.expect("clipboard bitmap read");
        assert_eq!(got_img.width, 16);
        assert_eq!(got_img.height, 12);
        assert_eq!(got_img.pixels[0], 40);
        assert_eq!(got_img.pixels[1], 150);
        assert_eq!(got_img.pixels[2], 220);
        assert_eq!(got_img.pixels[3], 255);
    }

    // 3. Truncated ImageBuffer must be rejected cleanly without panicking or locking clipboard
    let bad = ImageBuffer {
        width: 16,
        height: 16,
        stride: 64,
        has_alpha: false,
        pixels: vec![0u8; 32], // far shorter than 16 * 64
    };
    assert!(!copy_image_to_clipboard(hwnd, &bad));
}
