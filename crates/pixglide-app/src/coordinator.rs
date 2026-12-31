use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Once};

use pixglide_core::WorkerPool;
use pixglide_ui::{MainWindow, RenderContext, ThemeManager};
use pixglide_win32::{FileAssociationManager, IpcServer, SettingsManager, to_wide_null};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, HWND_MESSAGE, IsWindow, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_NCCREATE, WM_NCDESTROY, WNDCLASSEXW,
};
use windows::core::PCWSTR;

const COORD_MSG_CLASS: &str = "PixGlideCoordinatorMsgWindow";
const MSG_IPC_OPEN: u32 = WM_APP + 100;
const MSG_WINDOW_CLOSED: u32 = WM_APP + 101;

struct IpcOpenPayload {
    path: Option<PathBuf>,
}

struct CoordinatorState {
    msg_hwnd: HWND,
    ipc_server: Option<IpcServer>,
    windows: Vec<(HWND, Rc<MainWindow>)>,
}

/// Single-process multi-window coordinator hosting shared GPU device, worker thread pool,
/// settings, theme manager, file associations, and Named-Pipe IPC listener.
pub struct WindowCoordinator {
    rc: Rc<RenderContext>,
    settings: Rc<SettingsManager>,
    theme_mgr: Rc<ThemeManager>,
    file_assoc: Rc<FileAssociationManager>,
    shared_pool: Arc<WorkerPool>,
    server_name: String,
    msg_wnd_attached: Cell<bool>,
    state: RefCell<CoordinatorState>,
}

impl WindowCoordinator {
    pub fn new(
        rc: Rc<RenderContext>,
        settings: Rc<SettingsManager>,
        theme_mgr: Rc<ThemeManager>,
        file_assoc: Rc<FileAssociationManager>,
        server_name: String,
    ) -> Rc<Self> {
        static REGISTERED: Once = Once::new();
        let class_wide = to_wide_null(COORD_MSG_CLASS);
        REGISTERED.call_once(|| {
            // SAFETY: Registering the hidden coordinator message-only window class once per process.
            unsafe {
                let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(coord_msg_wnd_proc),
                    hInstance: hinst,
                    lpszClassName: PCWSTR(class_wide.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            }
        });

        let coord = Rc::new(Self {
            rc,
            settings,
            theme_mgr,
            file_assoc,
            shared_pool: WorkerPool::new(0),
            server_name,
            msg_wnd_attached: Cell::new(false),
            state: RefCell::new(CoordinatorState {
                msg_hwnd: HWND::default(),
                ipc_server: None,
                windows: Vec::new(),
            }),
        });

        let raw_self = Weak::into_raw(Rc::downgrade(&coord));
        // SAFETY: Creating a hidden `HWND_MESSAGE` coordinator window with `raw_self` as `lpCreateParams`
        // (stored into `GWLP_USERDATA` during `WM_NCCREATE` and reclaimed on `WM_NCDESTROY`).
        let hwnd = unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                Some(raw_self.cast()),
            )
            .unwrap_or_default()
        };

        if hwnd.0.is_null() {
            // SAFETY: Reclaim the `Weak` only if `WM_NCCREATE` never stored it into `GWLP_USERDATA`.
            if !coord.msg_wnd_attached.get() {
                unsafe {
                    drop(Weak::from_raw(raw_self));
                }
            }
        } else {
            coord.state.borrow_mut().msg_hwnd = hwnd;
        }

        coord
    }

    pub fn start_server(&self) -> bool {
        let msg_hwnd = self.state.borrow().msg_hwnd;
        if msg_hwnd.0.is_null() {
            return false;
        }
        let prev = self.state.borrow_mut().ipc_server.take();
        drop(prev);
        let target_raw = msg_hwnd.0 as isize;
        let mut server = IpcServer::new(
            self.server_name.clone(),
            Arc::new(move |path| {
                let target = HWND(target_raw as *mut core::ffi::c_void);
                let payload = Box::into_raw(Box::new(IpcOpenPayload { path }));
                // SAFETY: Posting heap-allocated `IpcOpenPayload` pointer to the UI thread's message window.
                // Reclaimed on `MSG_IPC_OPEN` receipt or drained in `shutdown()`; reclaimed immediately on failure.
                let ok = unsafe {
                    PostMessageW(
                        Some(target),
                        MSG_IPC_OPEN,
                        WPARAM(0),
                        LPARAM(payload as isize),
                    )
                    .is_ok()
                };
                if !ok {
                    // SAFETY: `PostMessageW` failed so the message queue does not own `payload`.
                    unsafe {
                        drop(Box::from_raw(payload));
                    }
                }
            }),
        );
        let started = server.start();
        let prev2 = self.state.borrow_mut().ipc_server.replace(server);
        drop(prev2);
        started
    }

    pub fn open_window(self: &Rc<Self>, file_path: Option<&Path>) -> bool {
        // Reuse lone empty window ONLY if it is enabled (not currently blocked by a modal dialog).
        let reuse_win = {
            let st = self.state.borrow();
            if file_path.is_some() && st.windows.len() == 1 {
                let (tracked_hwnd, first) = &st.windows[0];
                let hwnd = first.hwnd();
                // SAFETY: Checking whether the live top-level window is currently enabled (not modal-blocked).
                let enabled = !hwnd.0.is_null()
                    && hwnd == *tracked_hwnd
                    && unsafe { IsWindowEnabled(hwnd) }.as_bool();
                if first.is_empty_window() && enabled {
                    Some(Rc::clone(first))
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let (Some(win), Some(path)) = (reuse_win, file_path) {
            win.open_image(path);
            win.bring_to_front();
            return true;
        }

        let coord_hwnd = self.state.borrow().msg_hwnd;
        let weak_self = Rc::downgrade(self);
        let win = MainWindow::new(
            Rc::clone(&self.rc),
            Rc::clone(&self.settings),
            Rc::clone(&self.theme_mgr),
            Rc::clone(&self.file_assoc),
            Some(Arc::clone(&self.shared_pool)),
            Some(Box::new(move |closed_hwnd: HWND| {
                // Defer removal until `MainWindow::handle_message` has completely unwound.
                // SAFETY: Validating and posting deferred close notification to coordinator message window.
                let posted = !coord_hwnd.0.is_null()
                    && unsafe { IsWindow(Some(coord_hwnd)) }.as_bool()
                    && unsafe {
                        PostMessageW(
                            Some(coord_hwnd),
                            MSG_WINDOW_CLOSED,
                            WPARAM(0),
                            LPARAM(closed_hwnd.0 as isize),
                        )
                        .is_ok()
                    };
                if !posted && let Some(coord) = weak_self.upgrade() {
                    coord.on_window_closed(closed_hwnd);
                }
            })),
        );

        let initial_file = file_path.filter(|p| p.is_file());
        if !win.create_and_show_with_path(true, initial_file) {
            return false;
        }

        self.state
            .borrow_mut()
            .windows
            .push((win.hwnd(), Rc::clone(&win)));
        win.bring_to_front();
        true
    }

    fn on_window_closed(self: &Rc<Self>, closed_hwnd: HWND) {
        let (removed, is_empty) = {
            let mut st = self.state.borrow_mut();
            let mut removed = Vec::new();
            let mut idx = 0;
            while idx < st.windows.len() {
                if st.windows[idx].0 == closed_hwnd {
                    removed.push(st.windows.swap_remove(idx));
                } else {
                    idx += 1;
                }
            }
            (removed, st.windows.is_empty())
        };
        // Drop removed windows after releasing `RefCell` borrow.
        drop(removed);
        if is_empty {
            // Stop IPC server first so no secondary process gets an ACK while we are exiting,
            // then process any already-queued `MSG_IPC_OPEN` requests before deciding to quit.
            let (server, msg_hwnd) = {
                let mut st = self.state.borrow_mut();
                (st.ipc_server.take(), st.msg_hwnd)
            };
            let had_server = server.is_some();
            if let Some(mut srv) = server {
                srv.stop();
            }

            if !msg_hwnd.0.is_null() {
                let mut pending = Vec::new();
                // SAFETY: Draining queued `MSG_IPC_OPEN` payloads from our message-only HWND.
                unsafe {
                    let mut m = MSG::default();
                    while PeekMessageW(
                        &mut m,
                        Some(msg_hwnd),
                        MSG_IPC_OPEN,
                        MSG_IPC_OPEN,
                        PM_REMOVE,
                    )
                    .as_bool()
                    {
                        if m.lParam.0 != 0 {
                            pending.push(Box::from_raw(m.lParam.0 as *mut IpcOpenPayload));
                        }
                    }
                }
                for payload in pending {
                    let _ = self.open_window(payload.path.as_deref());
                }
            }

            if !self.state.borrow().windows.is_empty() {
                if had_server {
                    let _ = self.start_server();
                }
                return;
            }

            // SAFETY: Posting standard Win32 quit message once no windows or queued opens remain.
            unsafe {
                PostQuitMessage(0);
            }
        }
    }

    pub fn shutdown(&self) {
        let server = self.state.borrow_mut().ipc_server.take();
        if let Some(mut srv) = server {
            srv.stop();
        }

        // Destroy any remaining live HWNDs cleanly before clearing window references.
        let live_hwnds: Vec<HWND> = {
            let st = self.state.borrow();
            st.windows
                .iter()
                .map(|(_, w)| w.hwnd())
                // SAFETY: Checking whether each tracked HWND is still alive.
                .filter(|&h| !h.0.is_null() && unsafe { IsWindow(Some(h)) }.as_bool())
                .collect()
        };
        for h in live_hwnds {
            // SAFETY: Destroying remaining live window during coordinator shutdown.
            unsafe {
                if IsWindow(Some(h)).as_bool() {
                    let _ = DestroyWindow(h);
                }
            }
        }

        let remaining = std::mem::take(&mut self.state.borrow_mut().windows);
        drop(remaining);

        self.shared_pool.shutdown();

        let msg_hwnd = {
            let mut st = self.state.borrow_mut();
            let h = st.msg_hwnd;
            st.msg_hwnd = HWND::default();
            h
        };
        if !msg_hwnd.0.is_null() {
            // SAFETY: Draining any queued IPC payloads so none leak, then destroying the message window.
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(
                    &mut m,
                    Some(msg_hwnd),
                    MSG_IPC_OPEN,
                    MSG_IPC_OPEN,
                    PM_REMOVE,
                )
                .as_bool()
                {
                    if m.lParam.0 != 0 {
                        drop(Box::from_raw(m.lParam.0 as *mut IpcOpenPayload));
                    }
                }
                if IsWindow(Some(msg_hwnd)).as_bool() {
                    let _ = DestroyWindow(msg_hwnd);
                }
            }
        }
    }
}

impl Drop for WindowCoordinator {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe extern "system" fn coord_msg_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: `lp` points to a valid `CREATESTRUCTW` during `WM_NCCREATE`.
        let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
        let ptr = cs.lpCreateParams as *const WindowCoordinator;
        // SAFETY: Storing owned `Weak<WindowCoordinator>` pointer into `GWLP_USERDATA`.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            if !ptr.is_null() {
                let weak = Weak::from_raw(ptr);
                if let Some(coord) = weak.upgrade() {
                    coord.msg_wnd_attached.set(true);
                }
                let _ = Weak::into_raw(weak);
            }
        }
        // SAFETY: Deferring `WM_NCCREATE` to default window procedure.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }

    // SAFETY: Reading coordinator pointer previously stored in `GWLP_USERDATA`.
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowCoordinator;
    if msg == WM_NCDESTROY {
        // SAFETY: Clearing `GWLP_USERDATA` and reclaiming the owned `Weak<WindowCoordinator>`.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if !raw.is_null() {
                let weak = Weak::from_raw(raw);
                if let Some(coord) = weak.upgrade()
                    && let Ok(mut st) = coord.state.try_borrow_mut()
                {
                    st.msg_hwnd = HWND::default();
                }
            }
        }
        // SAFETY: Deferring `WM_NCDESTROY` to default window procedure.
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }

    if !raw.is_null() {
        // SAFETY: Borrowing the `Weak` stored in `GWLP_USERDATA` without consuming it.
        let coord_opt = unsafe {
            let weak = Weak::from_raw(raw);
            let upgraded = weak.upgrade();
            let _ = Weak::into_raw(weak);
            upgraded
        };
        if msg == MSG_IPC_OPEN {
            if lp.0 != 0 {
                // SAFETY: Reclaiming heap-allocated `IpcOpenPayload` posted by `IpcServer`.
                let payload = unsafe { Box::from_raw(lp.0 as *mut IpcOpenPayload) };
                if let Some(coord) = coord_opt {
                    let _ = coord.open_window(payload.path.as_deref());
                }
            }
            return LRESULT(0);
        }
        if msg == MSG_WINDOW_CLOSED {
            if let Some(coord) = coord_opt {
                let closed_hwnd = HWND(lp.0 as *mut core::ffi::c_void);
                coord.on_window_closed(closed_hwnd);
            }
            return LRESULT(0);
        }
    }

    // SAFETY: Standard default message processing.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, TranslateMessage, WM_CLOSE, WM_QUIT,
    };

    fn delete_test_reg_tree(subkey: &str) {
        let w = to_wide_null(subkey);
        // SAFETY: Removing isolated test HKCU key tree.
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()));
        }
    }

    #[test]
    fn closing_last_window_removes_it_and_posts_wm_quit() {
        let rc = Rc::new(RenderContext::new());
        assert!(rc.initialize());

        let reg_settings = r"Software\PixGlide_RustTest_CoordClose_Settings";
        let reg_assoc = r"Software\PixGlide_RustTest_CoordClose_Assoc";
        delete_test_reg_tree(reg_settings);
        delete_test_reg_tree(reg_assoc);

        let settings = Rc::new(SettingsManager::new(reg_settings));
        let theme_mgr = Rc::new(ThemeManager::new(&settings.theme_mode()));
        let file_assoc = Rc::new(FileAssociationManager::new(reg_assoc, None));

        let coord = WindowCoordinator::new(
            rc,
            settings,
            theme_mgr,
            file_assoc,
            "PixGlide_RustTest_CoordClose_Pipe".to_string(),
        );
        assert!(coord.open_window(None));
        assert_eq!(coord.state.borrow().windows.len(), 1);

        let win_hwnd = coord.state.borrow().windows[0].0;
        assert!(!win_hwnd.0.is_null());

        // Close the sole window and pump the message loop until WM_QUIT arrives.
        // SAFETY: Posting WM_CLOSE to the owned test viewer window.
        unsafe {
            let _ = PostMessageW(Some(win_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut saw_quit = false;
        let mut msg = MSG::default();
        while Instant::now() < deadline {
            // SAFETY: Draining messages on the test UI thread.
            let has_msg = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool();
            if has_msg {
                if msg.message == WM_QUIT {
                    saw_quit = true;
                    break;
                }
                // SAFETY: Standard Win32 message dispatch.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        assert!(
            saw_quit,
            "Closing the last MainWindow did not post WM_QUIT (process would leak as zombie)"
        );
        assert!(
            coord.state.borrow().windows.is_empty(),
            "Closed window was not removed from WindowCoordinator"
        );

        coord.shutdown();
        delete_test_reg_tree(reg_settings);
        delete_test_reg_tree(reg_assoc);
    }
}
