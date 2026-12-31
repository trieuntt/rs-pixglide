#![cfg(windows)]

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pixglide_core::ImageBuffer;
use pixglide_win32::{
    FileAssociationManager, IpcServer, PrimaryElectionLock, SettingsManager,
    copy_image_to_clipboard, copy_text_to_clipboard, default_ipc_server_name,
    read_clipboard_image_or_file, read_text_from_clipboard, to_wide_null, try_send_to_primary,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, RECT};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE, RegCloseKey,
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW,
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
        r"Software\PixGlide_Rs_UnitTest_Settings_{}",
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

    // Simulate legacy Qt QByteArray blob (no "PGW1" magic) -> must return None cleanly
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
        r"Software\PixGlide_Rs_UnitTest_Classes_{}",
        std::process::id()
    );
    let _cleanup = ScopedRegCleanup::new(&classes_root);

    use pixglide_win32::IntegrationState;
    use winreg::{RegKey, enums::HKEY_CURRENT_USER as HKCU};
    let user = RegKey::predef(HKCU);
    let (root, _) = user.create_subkey(&classes_root).unwrap();
    let (png, _) = root.create_subkey(".png").unwrap();
    png.set_value("", &"OtherApp.PNG").unwrap();
    let (other, _) = png.create_subkey("OpenWithProgids").unwrap();
    other.set_value("Another.PNG", &"").unwrap();

    let fa = FileAssociationManager::new(
        &classes_root,
        Some(PathBuf::from(r"C:\PixGlide\PixGlide.exe")),
    );
    assert_eq!(fa.prog_id_for_ext(".PNG"), "PixGlide.Image.png");
    assert_eq!(fa.open_command(), r#""C:\PixGlide\PixGlide.exe" "%1""#);
    assert_eq!(fa.integration_state(), IntegrationState::Off);
    fa.set_registered(true).unwrap();
    assert_eq!(fa.integration_state(), IntegrationState::User);
    assert_eq!(png.get_value::<String, _>("").unwrap(), "OtherApp.PNG");
    for ext in pixglide_core::SUPPORTED_EXTENSIONS {
        let pid = fa.prog_id_for_ext(ext);
        assert!(
            root.open_subkey(format!(r"{ext}\OpenWithProgids"))
                .unwrap()
                .get_raw_value(&pid)
                .is_ok()
        );
        assert!(
            root.open_subkey(format!(r"{ext}\OpenWithList\PixGlide.exe"))
                .is_err()
        );
        assert_eq!(
            root.open_subkey(format!(r"{pid}\shell\open\command"))
                .unwrap()
                .get_value::<String, _>("")
                .unwrap(),
            fa.open_command()
        );
    }
    let another = FileAssociationManager::new(
        &classes_root,
        Some(PathBuf::from(r"D:\Portable\PixGlide.exe")),
    );
    assert_eq!(
        another.integration_state(),
        IntegrationState::OtherInstallation
    );
    assert!(another.set_registered(false).is_err());
    assert!(another.set_registered(true).is_err());
    assert_eq!(fa.integration_state(), IntegrationState::User);

    let (foreign, _) = png.create_subkey(r"OpenWithList\Another.exe").unwrap();
    foreign.set_value("", &"").unwrap();
    assert!(root.open_subkey(".jxl").unwrap().get_raw_value("").is_err());
    assert_eq!(
        root.open_subkey(r"Capabilities\FileAssociations")
            .unwrap()
            .get_value::<String, _>(".png")
            .unwrap(),
        "PixGlide.Image.png"
    );
    assert!(
        root.open_subkey(r"RegisteredApplications")
            .unwrap()
            .get_raw_value("PixGlide")
            .is_ok()
    );
    other.delete_value("PixGlide.Image.png").unwrap();
    assert_eq!(fa.integration_state(), IntegrationState::Partial);
    fa.set_registered(true).unwrap();
    assert_eq!(fa.integration_state(), IntegrationState::User);
    fa.set_registered(false).unwrap();
    assert_eq!(fa.integration_state(), IntegrationState::Off);
    assert_eq!(png.get_value::<String, _>("").unwrap(), "OtherApp.PNG");
    assert!(other.get_raw_value("Another.PNG").is_ok());
    assert!(other.get_raw_value("PixGlide.Image.png").is_err());
    assert!(root.open_subkey("PixGlide.Image.png").is_err());
    assert!(png.open_subkey(r"OpenWithList\Another.exe").is_ok());
    assert!(root.open_subkey("Capabilities").is_err());
    assert!(
        root.open_subkey(r"RegisteredApplications")
            .unwrap()
            .get_raw_value("PixGlide")
            .is_err()
    );
    fa.set_registered(false).unwrap();
}

#[test]
fn named_pipe_round_trip_unicode_path_and_primary_lock() {
    assert!(default_ipc_server_name().starts_with("PixGlide_IPC_"));

    let pipe_name = format!("PixGlide_Rs_UnitTest_IPC_{}", std::process::id());

    let mut lock1 = PrimaryElectionLock::new(&pipe_name);
    assert!(lock1.try_lock());
    assert!(lock1.is_locked());
    lock1.unlock();
    assert!(!lock1.is_locked());

    let tmp_file = std::env::temp_dir().join("pixglide_rs_ipc_ảnh_test.png");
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
        "pixglide_rs_ipc_ảnh_test.png"
    );

    server.stop();
    let _ = fs::remove_file(&tmp_file);
}

#[test]
fn concurrent_burst_clients_all_delivered_without_pipe_gap() {
    let pipe_name = format!("PixGlide_Rs_UnitTest_Burst_{}", std::process::id());
    let tmp_file = std::env::temp_dir().join("pixglide_rs_ipc_burst.png");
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
