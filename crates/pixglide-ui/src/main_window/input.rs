use super::*;

impl MainWindow {
    pub(super) fn handle_keydown(&self, vk: u16) {
        // SAFETY: Reading modifier key states early so `Ctrl+K` can toggle the palette closed.
        let (alt, ctrl, shift) = unsafe {
            (
                GetKeyState(VK_MENU.0 as i32) < 0,
                GetKeyState(VK_CONTROL.0 as i32) < 0,
                GetKeyState(VK_SHIFT.0 as i32) < 0,
            )
        };
        if ctrl && !shift && !alt && vk == b'K' as u16 && self.state.borrow().cmd_palette.is_open()
        {
            self.open_command_palette();
            return;
        }

        // 1. Command Palette takes top keyboard priority when open
        let pal_act = {
            let mut st = self.state.borrow_mut();
            if st.cmd_palette.is_open() {
                Some(st.cmd_palette.on_key_down(vk))
            } else {
                None
            }
        };
        if let Some(act) = pal_act {
            match act {
                PaletteAction::None => {}
                PaletteAction::Repaint | PaletteAction::Close => self.invalidate(),
                PaletteAction::Execute(cmd) => {
                    self.invalidate();
                    self.execute_palette_command(cmd);
                }
            }
            return;
        }

        // 2. Inline Edit mode intercepts Escape, Space (Before/After), Enter, Left/Right
        let inline_act = {
            let mut st = self.state.borrow_mut();
            if st.inline_editor.is_active() {
                Some(st.inline_editor.on_key_down(vk))
            } else {
                None
            }
        };
        if let Some(act) = inline_act {
            self.handle_inline_action(act);
            return;
        }

        if alt {
            return;
        }
        if ctrl && shift && vk == b'S' as u16 {
            self.save_image_as();
            return;
        }
        if ctrl && shift && vk == b'C' as u16 {
            self.execute_palette_command(PaletteCommand::CopyPath);
            return;
        }
        if ctrl && !shift {
            let anim = !is_reduced_motion_enabled();
            match vk {
                x if x == b'K' as u16 => self.open_command_palette(),
                x if x == b'O' as u16 => self.open_file_dialog(),
                x if x == b'S' as u16 => self.save_image_as(),
                x if x == b'R' as u16 => self.open_resize_dialog(),
                x if x == b'E' as u16 => self.enter_inline_transform(),
                x if x == VK_OEM_COMMA.0 => self.rotate_current(-1),
                x if x == VK_OEM_PERIOD.0 => self.rotate_current(1),
                x if x == b'C' as u16 => self.copy_action(),
                x if x == b'V' as u16 => self.paste_from_clipboard(),
                x if x == b'0' as u16 || x == VK_NUMPAD0.0 => {
                    self.state
                        .borrow_mut()
                        .canvas
                        .camera_mut()
                        .fit_to_window(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == b'1' as u16 || x == VK_NUMPAD1.0 => {
                    self.state
                        .borrow_mut()
                        .canvas
                        .camera_mut()
                        .zoom_actual_size(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == VK_OEM_PLUS.0 || x == VK_ADD.0 => {
                    self.state.borrow_mut().canvas.camera_mut().zoom_in(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == VK_OEM_MINUS.0 || x == VK_SUBTRACT.0 => {
                    self.state.borrow_mut().canvas.camera_mut().zoom_out(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                _ => {}
            }
            return;
        }
        if !ctrl {
            let anim = !is_reduced_motion_enabled();
            match vk {
                x if x == VK_LEFT.0 => self.navigate_step(-1),
                x if x == VK_RIGHT.0 => self.navigate_step(1),
                x if x == VK_HOME.0 => self.navigate_first(),
                x if x == VK_END.0 => self.navigate_last(),
                x if x == b'0' as u16 || x == VK_NUMPAD0.0 => {
                    self.state
                        .borrow_mut()
                        .canvas
                        .camera_mut()
                        .fit_to_window(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == b'1' as u16 || x == VK_NUMPAD1.0 => {
                    self.state
                        .borrow_mut()
                        .canvas
                        .camera_mut()
                        .zoom_actual_size(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == VK_OEM_PLUS.0 || x == VK_ADD.0 => {
                    self.state.borrow_mut().canvas.camera_mut().zoom_in(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == VK_OEM_MINUS.0 || x == VK_SUBTRACT.0 => {
                    self.state.borrow_mut().canvas.camera_mut().zoom_out(anim);
                    self.start_zoom_timer();
                    self.invalidate();
                }
                x if x == b'C' as u16 => self.enter_inline_crop(),
                x if x == b'T' as u16 => self.enter_inline_transform(),
                x if x == b'B' as u16 => self.cycle_backdrop(),
                x if x == b'G' as u16 => self.toggle_filmstrip(),
                x if x == b'R' as u16 => self.rotate_current(if shift { -1 } else { 1 }),
                x if x == VK_DELETE.0 => self.delete_current_image(),
                x if x == b'I' as u16 => self.toggle_info_panel(),
                x if x == VK_F11.0 => self.toggle_fullscreen(),
                x if x == VK_ESCAPE.0 => self.handle_escape(),
                _ => {}
            }
        }
    }

    pub(super) fn handle_message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let scale = self.dpi_scale();

        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_SETCURSOR => {
                if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                    let cur = self.state.borrow().current_cursor;
                    // SAFETY: Setting Win32 cursor handle.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, cur) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(1);
                }
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    self.tooltip.hide();
                    let dirty = {
                        let mut st = self.state.borrow_mut();
                        st.tooltip_pending_tb = -1;
                        st.tooltip_pending_info_close = false;
                        st.pending_high_surrogate = None;
                        let mut d = st.inline_editor.clear_space_hold();
                        if st.canvas.is_panning() {
                            st.canvas.end_pan();
                            d = true;
                        }
                        if st.pressed_tb != -1 {
                            st.pressed_tb = -1;
                            d = true;
                        }
                        if st.pressed_cap != -1 {
                            st.pressed_cap = -1;
                            d = true;
                        }
                        d
                    };
                    // SAFETY: Stopping hover tooltip timer and releasing mouse capture on deactivation.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                        if GetCapture() == hwnd {
                            let _ = ReleaseCapture();
                        }
                    }
                    if dirty {
                        self.invalidate();
                    }
                }
                // Fall through to `DefWindowProcW` so Win32 restores keyboard focus on activation.
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                let dirty = {
                    let mut st = self.state.borrow_mut();
                    let mut d = false;
                    if st.canvas.is_panning() {
                        st.canvas.end_pan();
                        d = true;
                    }
                    if st.pressed_tb != -1 {
                        st.pressed_tb = -1;
                        d = true;
                    }
                    if st.pressed_cap != -1 {
                        st.pressed_cap = -1;
                        d = true;
                    }
                    if st.inline_editor.cancel_interaction() {
                        d = true;
                    }
                    st.info_panel.cancel_drag(&mut d);
                    d
                };
                if dirty {
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                // SAFETY: Standard BeginPaint / EndPaint pair.
                unsafe {
                    let _ = BeginPaint(hwnd, &mut ps);
                }
                self.paint();
                // SAFETY: Matching EndPaint.
                unsafe {
                    let _ = EndPaint(hwnd, &ps);
                }
                return LRESULT(0);
            }
            WM_NCACTIVATE => {
                // Suppress DefWindowProcW's classic non-client caption bar repaint on activation
                // changes by passing `LPARAM(-1)` while still letting Win32 update focus state.
                // SAFETY: `IsIconic` and `DefWindowProcW` are standard Win32 calls on owned HWND.
                if !self.state.borrow().is_fullscreen && !unsafe { IsIconic(hwnd) }.as_bool() {
                    return unsafe { DefWindowProcW(hwnd, msg, wp, LPARAM(-1)) };
                }
            }
            WM_NCCALCSIZE => {
                if !self.state.borrow().is_fullscreen {
                    if wp.0 != 0 {
                        // SAFETY: `lp` points to `NCCALCSIZE_PARAMS` when `wParam == TRUE`.
                        unsafe {
                            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                            if IsZoomed(hwnd).as_bool() {
                                let mon =
                                    MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                                let mut mi = MONITORINFO {
                                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                    ..Default::default()
                                };
                                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                                    params.rgrc[0] = mi.rcWork;
                                }
                            }
                        }
                    }
                    return LRESULT(0);
                }
            }
            WM_NCHITTEST => {
                if !self.state.borrow().is_fullscreen {
                    let mut wr = RECT::default();
                    // SAFETY: Querying outer window bounds for borderless resize & caption hit-testing.
                    unsafe {
                        let _ = GetWindowRect(hwnd, &mut wr);
                    }
                    let sx = get_x_lparam(lp);
                    let sy = get_y_lparam(lp);
                    let mut pt = POINT { x: sx, y: sy };
                    // SAFETY: Converting screen coordinates to client coordinates for titlebar hit-testing.
                    unsafe {
                        let _ = ScreenToClient(hwnd, &mut pt);
                    }
                    let cx = pt.x as f32 / scale;
                    let cy = pt.y as f32 / scale;
                    // The gear extends into the top resize band. Keep its entire target clickable.
                    if rect_contains(self.state.borrow().tb_rects[BTN_SETTINGS], cx, cy) {
                        return LRESULT(HTCLIENT as isize);
                    }
                    let is_max = unsafe { IsZoomed(hwnd) }.as_bool();
                    let border = (6.0 * scale).round() as i32;
                    if !is_max {
                        let left = sx < wr.left + border;
                        let right = sx >= wr.right - border;
                        let top = sy < wr.top + border;
                        let bottom = sy >= wr.bottom - border;
                        if top && left {
                            return LRESULT(HTTOPLEFT as isize);
                        }
                        if top && right {
                            return LRESULT(HTTOPRIGHT as isize);
                        }
                        if bottom && left {
                            return LRESULT(HTBOTTOMLEFT as isize);
                        }
                        if bottom && right {
                            return LRESULT(HTBOTTOMRIGHT as isize);
                        }
                        if top {
                            return LRESULT(HTTOP as isize);
                        }
                        if bottom {
                            return LRESULT(HTBOTTOM as isize);
                        }
                        if left {
                            return LRESULT(HTLEFT as isize);
                        }
                        if right {
                            return LRESULT(HTRIGHT as isize);
                        }
                    }
                    let is_caption = {
                        let st = self.state.borrow();
                        !st.cmd_palette.is_open()
                            && rect_contains(st.titlebar_rect, cx, cy)
                            && !rect_contains(st.btn_search_rect, cx, cy)
                            && !rect_contains(st.btn_cap_min, cx, cy)
                            && !rect_contains(st.btn_cap_max, cx, cy)
                            && !rect_contains(st.btn_cap_close, cx, cy)
                    };
                    if is_caption {
                        return LRESULT(HTCAPTION as isize);
                    }
                    return LRESULT(HTCLIENT as isize);
                }
            }
            WM_DWMCOLORIZATIONCOLORCHANGED => {
                self.theme_mgr.on_system_theme_changed();
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let mscale = dpi_for_hwnd(hwnd) / 96.0;
                // SAFETY: `lp` points to `MINMAXINFO`.
                let mmi = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                mmi.ptMinTrackSize.x = (480.0 * mscale).round() as i32;
                mmi.ptMinTrackSize.y = (360.0 * mscale).round() as i32;
                return LRESULT(0);
            }
            WM_SIZE => {
                if wp.0 as u32 != SIZE_MINIMIZED {
                    let pw = (lp.0 & 0xFFFF) as u32;
                    let ph = ((lp.0 >> 16) & 0xFFFF) as u32;
                    if pw > 0 && ph > 0 {
                        let dpi = dpi_for_hwnd(hwnd);
                        let ok = {
                            let mut st = self.state.borrow_mut();
                            if !st.rt.valid() {
                                self.rc.create_window_target(hwnd, pw, ph, dpi, &mut st.rt)
                            } else {
                                self.rc.resize_window_target(&mut st.rt, pw, ph, dpi)
                            }
                        };
                        if !ok {
                            self.handle_device_lost_recovery();
                            return LRESULT(0);
                        }
                        self.update_layout();
                        self.invalidate();
                    }
                }
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let new_dpi = ((wp.0 >> 16) & 0xFFFF) as f32;
                // SAFETY: `lp` points to suggested DPI `RECT`.
                let sug = unsafe { *(lp.0 as *const RECT) };
                let mut cr = RECT::default();
                // SAFETY: Resizing window to suggested DPI rect and reading client bounds.
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        sug.left,
                        sug.top,
                        sug.right - sug.left,
                        sug.bottom - sug.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let _ = GetClientRect(hwnd, &mut cr);
                }
                let ok = self.rc.resize_window_target(
                    &mut self.state.borrow_mut().rt,
                    cr.right.max(1) as u32,
                    cr.bottom.max(1) as u32,
                    new_dpi,
                );
                if !ok {
                    self.handle_device_lost_recovery();
                    return LRESULT(0);
                }
                self.state.borrow_mut().icons.clear();
                self.update_layout();
                self.invalidate();
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                if lp.0 != 0 {
                    // SAFETY: `lp` points to a NUL-terminated UTF-16 setting name on `WM_SETTINGCHANGE`.
                    let name = unsafe {
                        let p = lp.0 as *const u16;
                        let mut len = 0usize;
                        while len < 64 && *p.add(len) != 0 {
                            len += 1;
                        }
                        wide_slice_to_string(std::slice::from_raw_parts(p, len))
                    };
                    if name == "ImmersiveColorSet" {
                        self.theme_mgr.on_system_theme_changed();
                    }
                }
                return LRESULT(0);
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as *mut std::ffi::c_void);
                // SAFETY: Querying dropped files from valid `HDROP` handle and finishing drop.
                let dropped_path = unsafe {
                    let count = DragQueryFileW(drop, 0xFFFF_FFFF, None);
                    let mut chosen = None;
                    for i in 0..count {
                        let len = DragQueryFileW(drop, i, None);
                        if len == 0 {
                            continue;
                        }
                        let mut buf = vec![0u16; (len as usize) + 1];
                        let copied = DragQueryFileW(drop, i, Some(&mut buf));
                        if copied > 0 {
                            let s = wide_slice_to_string(&buf[..copied as usize]);
                            let p = PathBuf::from(s);
                            let ext = p
                                .extension()
                                .map(|e| format!(".{}", e.to_string_lossy()))
                                .unwrap_or_default();
                            if is_supported_extension(&ext) && p.is_file() {
                                chosen = Some(p);
                                break;
                            }
                        }
                    }
                    DragFinish(drop);
                    chosen
                };
                if let Some(p) = dropped_path {
                    self.open_image(&p);
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let need_track = {
                    let mut st = self.state.borrow_mut();
                    if !st.tracking_mouse_leave {
                        st.tracking_mouse_leave = true;
                        true
                    } else {
                        false
                    }
                };
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: Registering `WM_MOUSELEAVE` tracking.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                }
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;

                // 0. Command Palette hover path
                let pal_handled = {
                    let mut st = self.state.borrow_mut();
                    st.mouse_x = x;
                    st.mouse_y = y;
                    if st.cmd_palette.is_open() {
                        let changed = st.cmd_palette.on_mouse_move(x, y);
                        let cur = st.cmd_palette.cursor_at(x, y);
                        st.current_cursor = cur;
                        Some((changed, cur))
                    } else {
                        None
                    }
                };
                if let Some((changed, cur)) = pal_handled {
                    if changed {
                        self.invalidate();
                    }
                    // SAFETY: Updating cursor over command palette.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, cur) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(0);
                }

                // 0b. Inline Edit hover/drag path (keep titlebar Settings/Min/Max/Close responsive when not dragging!)
                let inline_handled = {
                    let mut st = self.state.borrow_mut();
                    if st.inline_editor.is_active()
                        && (st.inline_editor.is_dragging()
                            || !rect_contains(st.tb_rects[BTN_SETTINGS], x, y))
                    {
                        let left_settings = st.hovered_tb == BTN_SETTINGS as i32;
                        if left_settings {
                            st.hovered_tb = -1;
                            st.tooltip_pending_tb = -1;
                        }
                        let mut dirty = left_settings;
                        let ncap = if !st.is_fullscreen
                            && !st.inline_editor.is_dragging()
                            && rect_contains(st.titlebar_rect, x, y)
                        {
                            if rect_contains(st.btn_cap_min, x, y) {
                                0
                            } else if rect_contains(st.btn_cap_max, x, y) {
                                1
                            } else if rect_contains(st.btn_cap_close, x, y) {
                                2
                            } else {
                                -1
                            }
                        } else {
                            -1
                        };
                        if ncap != st.hovered_cap {
                            st.hovered_cap = ncap;
                            dirty = true;
                        }
                        let c_rect = st.canvas_rect;
                        if st.inline_editor.on_mouse_move(x, y, c_rect) {
                            dirty = true;
                        }
                        let cur = if ncap >= 0 {
                            IDC_HAND
                        } else {
                            st.inline_editor.cursor_at(x, y)
                        };
                        st.current_cursor = cur;
                        Some((dirty, cur, left_settings))
                    } else {
                        None
                    }
                };
                if let Some((moved, cur, left_settings)) = inline_handled {
                    if left_settings {
                        self.tooltip.hide();
                        // SAFETY: The hover timer belongs to this window.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                        }
                    }
                    if moved {
                        self.invalidate();
                    }
                    // SAFETY: Setting active inline-editor cursor.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, cur) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(0);
                }

                // Panning path
                let pan_res = {
                    let mut st = self.state.borrow_mut();
                    if st.canvas.is_panning() {
                        let moved = st.canvas.update_pan(x, y);
                        let cur = st.canvas.cursor_id();
                        st.current_cursor = cur;
                        Some((moved, cur))
                    } else {
                        None
                    }
                };
                if let Some((moved, cur)) = pan_res {
                    if moved {
                        self.invalidate();
                    }
                    // SAFETY: Updating pan cursor.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, cur) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(0);
                }

                // InfoPanel hover / drag path
                let mut dirty = false;
                let mut hide_tip = false;
                let mut kill_tip_timer = false;
                let mut arm_tip_timer = false;
                let mut handled_info: Option<PCWSTR> = None;

                {
                    let mut st = self.state.borrow_mut();
                    if st.info_panel.is_visible() && st.info_panel.on_mouse_move(x, y, &mut dirty) {
                        if st.hovered_tb != -1 {
                            st.hovered_tb = -1;
                            st.tooltip_pending_tb = -1;
                            hide_tip = true;
                            kill_tip_timer = true;
                            dirty = true;
                        }
                        let over_close = st.info_panel.is_close_hovered();
                        if over_close != st.tooltip_pending_info_close {
                            st.tooltip_pending_info_close = over_close;
                            hide_tip = true;
                            kill_tip_timer = true;
                            if over_close {
                                arm_tip_timer = true;
                            }
                        }
                        let cur = st.info_panel.cursor_at(x, y);
                        st.current_cursor = cur;
                        handled_info = Some(cur);
                    }
                }

                if let Some(cur) = handled_info {
                    if hide_tip {
                        self.tooltip.hide();
                    }
                    if kill_tip_timer {
                        // SAFETY: Canceling hover tooltip timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                        }
                    }
                    if arm_tip_timer {
                        // SAFETY: Arming hover tooltip timer.
                        unsafe {
                            let _ = SetTimer(Some(hwnd), TIMER_TOOLTIP, 420, None);
                        }
                    }
                    if dirty {
                        self.invalidate();
                    }
                    // SAFETY: Updating cursor over info panel.
                    unsafe {
                        if let Ok(c) = LoadCursorW(None, cur) {
                            SetCursor(Some(c));
                        }
                    }
                    return LRESULT(0);
                }

                let cur = {
                    let mut st = self.state.borrow_mut();
                    if st.tooltip_pending_info_close {
                        st.tooltip_pending_info_close = false;
                        hide_tip = true;
                        kill_tip_timer = true;
                    }

                    // Custom titlebar hover (Search, Settings and Min/Max/Close caption buttons)
                    let ncap = if !st.is_fullscreen && rect_contains(st.titlebar_rect, x, y) {
                        if rect_contains(st.btn_cap_min, x, y) {
                            0
                        } else if rect_contains(st.btn_cap_max, x, y) {
                            1
                        } else if rect_contains(st.btn_cap_close, x, y) {
                            2
                        } else {
                            -1
                        }
                    } else {
                        -1
                    };
                    if ncap != st.hovered_cap {
                        st.hovered_cap = ncap;
                        dirty = true;
                    }
                    let nsearch = !st.is_fullscreen && rect_contains(st.btn_search_rect, x, y);
                    if nsearch != st.hovered_search {
                        st.hovered_search = nsearch;
                        dirty = true;
                    }

                    // Filmstrip hover
                    let (in_strip, strip_dirty) = {
                        let len = st.image_list.len();
                        st.filmstrip.on_mouse_move(x, y, len)
                    };
                    if strip_dirty {
                        dirty = true;
                    }

                    // Shared button hit testing (only the gear is laid out during inline editing).
                    let mut ntb = -1;
                    if !st.is_fullscreen {
                        for (i, r) in st.tb_rects.iter().enumerate() {
                            if (i == BTN_PREV || i == BTN_NEXT) && st.image_list.len() <= 1 {
                                continue;
                            }
                            if rect_contains(*r, x, y) {
                                ntb = i as i32;
                                break;
                            }
                        }
                    }
                    if ntb != st.hovered_tb {
                        st.hovered_tb = ntb;
                        dirty = true;
                        hide_tip = true;
                        kill_tip_timer = true;
                        st.tooltip_pending_tb = ntb;
                        if ntb >= 0 {
                            arm_tip_timer = true;
                        }
                    }

                    // Repaint for edge chevron / floating pill proximity ONLY when a zone state flips
                    if st.canvas.has_image() {
                        let new_near_left = x >= st.canvas_rect.left
                            && x <= st.canvas_rect.left + 130.0
                            && y >= st.canvas_rect.top
                            && y <= st.canvas_rect.bottom;
                        let new_near_right = x >= st.canvas_rect.right - 130.0
                            && x <= st.canvas_rect.right
                            && y >= st.canvas_rect.top
                            && y <= st.canvas_rect.bottom;
                        let new_near_pill = !st.is_fullscreen
                            && y >= st.toolbar_rect.top - 42.0
                            && y <= st.toolbar_rect.bottom + 24.0;
                        if new_near_left != st.near_left
                            || new_near_right != st.near_right
                            || new_near_pill != st.near_pill
                        {
                            st.near_left = new_near_left;
                            st.near_right = new_near_right;
                            st.near_pill = new_near_pill;
                            dirty = true;
                        }
                    }

                    let is_empty = st.current_path.is_none() && !st.canvas.has_image();
                    let n_empty = is_empty && rect_contains(st.empty_open_btn, x, y);
                    if n_empty != st.hovered_empty_btn {
                        st.hovered_empty_btn = n_empty;
                        dirty = true;
                    }
                    let mut n_recent = -1i32;
                    if is_empty {
                        for (idx, rr) in st.recent_rects.iter().enumerate() {
                            if rect_contains(*rr, x, y) {
                                n_recent = idx as i32;
                                break;
                            }
                        }
                    }
                    if n_recent != st.hovered_recent {
                        st.hovered_recent = n_recent;
                        dirty = true;
                    }

                    let cur = if (ntb >= 0 && Self::is_toolbar_btn_enabled_state(&st, ntb as usize))
                        || n_empty
                        || n_recent >= 0
                        || nsearch
                        || ncap >= 0
                        || in_strip
                    {
                        IDC_HAND
                    } else if rect_contains(st.canvas_rect, x, y) && st.canvas.has_image() {
                        st.canvas.cursor_id()
                    } else {
                        IDC_ARROW
                    };
                    st.current_cursor = cur;
                    cur
                };

                if hide_tip {
                    self.tooltip.hide();
                }
                if kill_tip_timer {
                    // SAFETY: Canceling tooltip timer.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                    }
                }
                if arm_tip_timer {
                    // SAFETY: Arming tooltip timer.
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_TOOLTIP, 420, None);
                    }
                }
                if dirty {
                    self.invalidate();
                }
                // SAFETY: Setting active cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cur) {
                        SetCursor(Some(c));
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                let dirty = {
                    let mut st = self.state.borrow_mut();
                    st.tracking_mouse_leave = false;
                    let mut d = false;
                    st.info_panel.on_mouse_leave(&mut d);
                    if st.filmstrip.clear_hover() {
                        d = true;
                    }
                    if st.inline_editor.clear_hover() {
                        d = true;
                    }
                    if st.hovered_tb != -1
                        || st.hovered_empty_btn
                        || st.hovered_cap != -1
                        || st.hovered_search
                        || st.hovered_recent != -1
                        || st.near_left
                        || st.near_right
                        || st.near_pill
                    {
                        st.hovered_tb = -1;
                        st.hovered_empty_btn = false;
                        st.hovered_cap = -1;
                        st.hovered_search = false;
                        st.hovered_recent = -1;
                        st.near_left = false;
                        st.near_right = false;
                        st.near_pill = false;
                        d = true;
                    }
                    st.mouse_x = -1.0;
                    st.mouse_y = -1.0;
                    st.tooltip_pending_tb = -1;
                    st.tooltip_pending_info_close = false;
                    d
                };
                self.tooltip.hide();
                // SAFETY: Stopping hover tooltip timer.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                }
                if dirty {
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK | WM_LBUTTONDOWN => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;

                // 0. Command Palette click handling
                let pal_act = {
                    let mut st = self.state.borrow_mut();
                    if st.cmd_palette.is_open() {
                        Some(st.cmd_palette.on_mouse_down(x, y))
                    } else {
                        None
                    }
                };
                if let Some(act) = pal_act {
                    match act {
                        PaletteAction::None => {}
                        PaletteAction::Repaint | PaletteAction::Close => self.invalidate(),
                        PaletteAction::Execute(cmd) => {
                            self.invalidate();
                            self.execute_palette_command(cmd);
                        }
                    }
                    return LRESULT(0);
                }

                // 0b. Inline Edit click handling (allow titlebar Settings/Min/Max/Close caption buttons through)
                let inline_res = {
                    let mut st = self.state.borrow_mut();
                    if st.inline_editor.is_active() {
                        let hit_cap = !st.is_fullscreen
                            && !st.inline_editor.is_dragging()
                            && (rect_contains(st.tb_rects[BTN_SETTINGS], x, y)
                                || rect_contains(st.btn_cap_min, x, y)
                                || rect_contains(st.btn_cap_max, x, y)
                                || rect_contains(st.btn_cap_close, x, y));
                        if hit_cap {
                            None
                        } else {
                            let c_rect = st.canvas_rect;
                            let act = st.inline_editor.on_mouse_down(x, y, c_rect);
                            let dragging = st.inline_editor.is_dragging();
                            Some((act, dragging))
                        }
                    } else {
                        None
                    }
                };
                if let Some((act, dragging)) = inline_res {
                    self.handle_inline_action(act);
                    if dragging && self.state.borrow().inline_editor.is_dragging() {
                        // SAFETY: Capturing mouse strictly during active inline crop/slider drag.
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                    }
                    return LRESULT(0);
                }

                if msg == WM_LBUTTONDBLCLK {
                    let toggled = {
                        let mut st = self.state.borrow_mut();
                        let over_chrome = !st.is_fullscreen
                            && (rect_contains(st.toolbar_rect, x, y)
                                || rect_contains(st.titlebar_rect, x, y)
                                || (st.filmstrip.is_visible()
                                    && rect_contains(st.filmstrip.bounds(), x, y))
                                || (st.image_list.len() > 1
                                    && (rect_contains(st.tb_rects[BTN_PREV], x, y)
                                        || rect_contains(st.tb_rects[BTN_NEXT], x, y))));
                        if !over_chrome
                            && rect_contains(st.canvas_rect, x, y)
                            && st.canvas.has_image()
                        {
                            st.canvas.smart_toggle_double_click(x, y);
                            true
                        } else {
                            false
                        }
                    };
                    if toggled {
                        self.start_zoom_timer();
                        self.invalidate();
                        return LRESULT(0);
                    }
                }

                // Normal left-button press (and double-click fallthrough outside canvas).
                self.tooltip.hide();
                // SAFETY: Canceling hover tooltip timer on press.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                }
                enum DownAction {
                    None,
                    Capture { dirty: bool, cursor: Option<PCWSTR> },
                    OpenFile,
                    OpenRecent(PathBuf),
                    OpenPalette,
                    JumpFilmstrip(usize),
                    CopyInfoText(String),
                    StopZoom,
                }

                let (action, info_dirty) = {
                    let mut st = self.state.borrow_mut();
                    st.tooltip_pending_tb = -1;
                    st.tooltip_pending_info_close = false;

                    let mut dirty = false;
                    // Custom titlebar buttons (Search, Settings and Min/Max/Close)
                    let act = if !st.is_fullscreen && rect_contains(st.btn_search_rect, x, y) {
                        DownAction::OpenPalette
                    } else if !st.is_fullscreen && rect_contains(st.btn_cap_min, x, y) {
                        st.pressed_cap = 0;
                        DownAction::Capture {
                            dirty: true,
                            cursor: None,
                        }
                    } else if !st.is_fullscreen && rect_contains(st.btn_cap_max, x, y) {
                        st.pressed_cap = 1;
                        DownAction::Capture {
                            dirty: true,
                            cursor: None,
                        }
                    } else if !st.is_fullscreen && rect_contains(st.btn_cap_close, x, y) {
                        st.pressed_cap = 2;
                        DownAction::Capture {
                            dirty: true,
                            cursor: None,
                        }
                    } else if st.info_panel.is_visible()
                        && st.info_panel.on_mouse_down(x, y, &mut dirty)
                    {
                        if let Some(txt) = st.info_panel.take_pending_copy() {
                            DownAction::CopyInfoText(txt)
                        } else {
                            DownAction::Capture {
                                dirty,
                                cursor: None,
                            }
                        }
                    } else if !st.is_fullscreen
                        && st.filmstrip.is_visible()
                        && let Some(idx) = st.filmstrip.hit_test(x, y, st.image_list.len())
                    {
                        DownAction::JumpFilmstrip(idx)
                    } else if !st.is_fullscreen {
                        let mut hit_tb = None;
                        for i in 0..BTN_COUNT {
                            if (i == BTN_PREV || i == BTN_NEXT) && st.image_list.len() <= 1 {
                                continue;
                            }
                            if rect_contains(st.tb_rects[i], x, y)
                                && Self::is_toolbar_btn_enabled_state(&st, i)
                            {
                                hit_tb = Some(i as i32);
                                break;
                            }
                        }
                        if let Some(id) = hit_tb {
                            st.pressed_tb = id;
                            DownAction::Capture {
                                dirty: true,
                                cursor: None,
                            }
                        } else if rect_contains(st.toolbar_rect, x, y) {
                            DownAction::None
                        } else if st.current_path.is_none() && !st.canvas.has_image() {
                            if rect_contains(st.empty_open_btn, x, y) {
                                DownAction::OpenFile
                            } else if let Some((idx, _)) = st
                                .recent_rects
                                .iter()
                                .enumerate()
                                .find(|(_, rr)| rect_contains(**rr, x, y))
                                && let Some(rp) = st.recent_paths.get(idx).cloned()
                            {
                                DownAction::OpenRecent(rp)
                            } else {
                                DownAction::None
                            }
                        } else if rect_contains(st.canvas_rect, x, y) && st.canvas.has_image() {
                            st.canvas.begin_pan(x, y);
                            if st.canvas.is_panning() {
                                let cur = st.canvas.cursor_id();
                                st.current_cursor = cur;
                                DownAction::Capture {
                                    dirty: false,
                                    cursor: Some(cur),
                                }
                            } else {
                                DownAction::StopZoom
                            }
                        } else {
                            DownAction::None
                        }
                    } else if rect_contains(st.canvas_rect, x, y) && st.canvas.has_image() {
                        st.canvas.begin_pan(x, y);
                        if st.canvas.is_panning() {
                            let cur = st.canvas.cursor_id();
                            st.current_cursor = cur;
                            DownAction::Capture {
                                dirty: false,
                                cursor: Some(cur),
                            }
                        } else {
                            DownAction::StopZoom
                        }
                    } else {
                        DownAction::None
                    };
                    (act, dirty)
                };

                match action {
                    DownAction::Capture { dirty, cursor } => {
                        if dirty || info_dirty {
                            self.invalidate();
                        }
                        // SAFETY: Capturing mouse for toolbar/info/pan/caption interaction.
                        unsafe {
                            let _ = SetCapture(hwnd);
                            if let Some(cur) = cursor
                                && let Ok(c) = LoadCursorW(None, cur)
                            {
                                SetCursor(Some(c));
                            }
                        }
                        if cursor.is_some() {
                            self.stop_zoom_timer();
                        }
                    }
                    DownAction::OpenFile => self.open_file_dialog(),
                    DownAction::OpenRecent(p) => self.open_image(&p),
                    DownAction::OpenPalette => self.open_command_palette(),
                    DownAction::JumpFilmstrip(idx) => {
                        self.state.borrow_mut().current_index = idx as i32;
                        self.load_current_index();
                    }
                    DownAction::CopyInfoText(txt) => {
                        if copy_text_to_clipboard(hwnd, &txt) {
                            self.show_toast("Copied to clipboard", 1400);
                        }
                        // SAFETY: Arming timer so the InfoPanel checkmark always clears after 1200ms.
                        unsafe {
                            let _ = SetTimer(Some(hwnd), TIMER_INFO_COPY, 1200, None);
                        }
                        self.invalidate();
                    }
                    DownAction::StopZoom => {
                        self.stop_zoom_timer();
                        if info_dirty {
                            self.invalidate();
                        }
                    }
                    DownAction::None => {
                        if info_dirty {
                            self.invalidate();
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let x = get_x_lparam(lp) as f32 / scale;
                let y = get_y_lparam(lp) as f32 / scale;

                // Consume press/drag state BEFORE `ReleaseCapture()`, because `ReleaseCapture()`
                // synchronously sends `WM_CAPTURECHANGED` which cancels any still-active state.
                let (mut dirty, close_info, pan_cursor, trigger_tb, trigger_cap) = {
                    let mut st = self.state.borrow_mut();
                    let mut dirty = false;
                    let mut close_info = false;
                    if st.inline_editor.on_mouse_up() {
                        dirty = true;
                    }
                    st.info_panel.on_mouse_up(x, y, &mut close_info, &mut dirty);

                    let pan_cursor = if st.canvas.is_panning() {
                        st.canvas.end_pan();
                        let cur = st.canvas.cursor_id();
                        st.current_cursor = cur;
                        Some(cur)
                    } else {
                        None
                    };

                    let clicked_cap = st.pressed_cap;
                    if st.pressed_cap >= 0 {
                        st.pressed_cap = -1;
                        dirty = true;
                    }
                    let trigger_cap = match clicked_cap {
                        0 if rect_contains(st.btn_cap_min, x, y) => Some(0),
                        1 if rect_contains(st.btn_cap_max, x, y) => Some(1),
                        2 if rect_contains(st.btn_cap_close, x, y) => Some(2),
                        _ => None,
                    };

                    let clicked_tb = st.pressed_tb;
                    if st.pressed_tb >= 0 {
                        st.pressed_tb = -1;
                        dirty = true;
                    }

                    let trigger_tb = if clicked_tb >= 0
                        && rect_contains(st.tb_rects[clicked_tb as usize], x, y)
                        && Self::is_toolbar_btn_enabled_state(&st, clicked_tb as usize)
                    {
                        Some(clicked_tb as usize)
                    } else {
                        None
                    };

                    (dirty, close_info, pan_cursor, trigger_tb, trigger_cap)
                };

                // Release capture BEFORE invoking click actions (menus / modal dialogs / fullscreen)
                // so MainWindow never retains mouse capture while a popup or dialog is open.
                // SAFETY: Releasing mouse capture on owned HWND (may synchronously fire `WM_CAPTURECHANGED`).
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                    if let Some(cur) = pan_cursor
                        && let Ok(c) = LoadCursorW(None, cur)
                    {
                        SetCursor(Some(c));
                    }
                }

                if let Some(cap) = trigger_cap {
                    // SAFETY: Performing standard window Minimize / Maximize-Restore / Close caption action.
                    unsafe {
                        match cap {
                            0 => {
                                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                            }
                            1 => {
                                let cmd = if IsZoomed(hwnd).as_bool() {
                                    SW_RESTORE
                                } else {
                                    SW_SHOWMAXIMIZED
                                };
                                let _ = ShowWindow(hwnd, cmd);
                            }
                            2 => {
                                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                            _ => {}
                        }
                    }
                    return LRESULT(0);
                }

                if close_info {
                    self.toggle_info_panel();
                    return LRESULT(0);
                }

                if let Some(btn_id) = trigger_tb {
                    self.handle_toolbar_click(btn_id);
                    dirty = true;
                }
                if dirty {
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                self.tooltip.hide();
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                if delta == 0 {
                    return LRESULT(0);
                }
                let mut pt = POINT {
                    x: get_x_lparam(lp),
                    y: get_y_lparam(lp),
                };
                // SAFETY: Converting screen wheel coordinates to client coordinates.
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let x = pt.x as f32 / scale;
                let y = pt.y as f32 / scale;

                let handled_overlay = {
                    let mut st = self.state.borrow_mut();
                    if st.cmd_palette.is_open() {
                        Some((st.cmd_palette.on_wheel(delta), false))
                    } else if st.inline_editor.is_active() {
                        Some((false, false))
                    } else if st.filmstrip.is_visible()
                        && rect_contains(st.filmstrip.bounds(), x, y)
                    {
                        let len = st.image_list.len();
                        let moved = st.filmstrip.on_wheel(x, y, delta, len);
                        Some((moved, moved))
                    } else if st.info_panel.is_visible()
                        && rect_contains(st.info_panel.bounds(), x, y)
                    {
                        let mut dirty = false;
                        st.info_panel.on_mouse_wheel(delta, &mut dirty);
                        Some((dirty, false))
                    } else {
                        None
                    }
                };
                if let Some((dirty, req_thumbs)) = handled_overlay {
                    if req_thumbs {
                        self.request_filmstrip_thumbs();
                    }
                    if dirty {
                        self.invalidate();
                    }
                    return LRESULT(0);
                }

                // SAFETY: Querying Control key state.
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                if self.settings.wheel_action() == "navigate" && !ctrl {
                    // SAFETY: Thread-safe monotonic tick count.
                    let now_ms = unsafe { GetTickCount64() } as i64;
                    let step = self.state.borrow_mut().wheel_nav.add_delta(delta, now_ms);
                    if step != 0 {
                        self.navigate_step(step);
                    }
                    return LRESULT(0);
                }

                let zoomed = {
                    let mut st = self.state.borrow_mut();
                    let left = st.canvas_rect.left;
                    let top = st.canvas_rect.top;
                    if st.canvas.has_image() {
                        st.canvas.camera_mut().wheel_zoom(
                            delta,
                            Point2D {
                                x: (x - left) as f64,
                                y: (y - top) as f64,
                            },
                        )
                    } else {
                        false
                    }
                };
                if zoomed {
                    self.start_zoom_timer();
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                self.tooltip.hide();
                {
                    let mut st = self.state.borrow_mut();
                    st.tooltip_pending_tb = -1;
                    st.tooltip_pending_info_close = false;
                }
                // SAFETY: Canceling pending hover tooltip timer on key input.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                }
                self.handle_keydown(wp.0 as u16);
                return LRESULT(0);
            }
            WM_KEYUP => {
                if self.state.borrow_mut().inline_editor.on_key_up(wp.0 as u16) {
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                let code = (wp.0 & 0xFFFF) as u16;
                let decoded_char = {
                    let mut st = self.state.borrow_mut();
                    if (0xD800..=0xDBFF).contains(&code) {
                        st.pending_high_surrogate = Some(code);
                        None
                    } else if (0xDC00..=0xDFFF).contains(&code) {
                        if let Some(hi) = st.pending_high_surrogate.take() {
                            let cp = 0x10000
                                + (((u32::from(hi) - 0xD800) << 10) | (u32::from(code) - 0xDC00));
                            char::from_u32(cp)
                        } else {
                            None
                        }
                    } else {
                        st.pending_high_surrogate = None;
                        char::from_u32(u32::from(code))
                    }
                };
                if let Some(ch) = decoded_char {
                    let act = self.state.borrow_mut().cmd_palette.on_char(ch);
                    if act == PaletteAction::Repaint {
                        self.invalidate();
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_ZOOM => {
                        let keep_going = {
                            let mut st = self.state.borrow_mut();
                            let now = Instant::now();
                            let dt = now.duration_since(st.zoom_last_instant).as_secs_f64();
                            st.zoom_last_instant = now;
                            let cam_go = st.canvas.camera_mut().step_animation(dt);
                            let rb_go = st.canvas.tick_rubber_band(dt as f32);
                            cam_go || rb_go
                        };
                        if !keep_going {
                            self.stop_zoom_timer();
                        }
                        self.invalidate();
                        return LRESULT(0);
                    }
                    TIMER_SPINNER => {
                        {
                            let mut st = self.state.borrow_mut();
                            st.spinner_angle = (st.spinner_angle + 9.0) % 360.0;
                        }
                        self.invalidate();
                        return LRESULT(0);
                    }
                    TIMER_TOAST => {
                        // SAFETY: Stopping toast timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_TOAST);
                        }
                        self.state.borrow_mut().toast_visible = false;
                        self.invalidate();
                        return LRESULT(0);
                    }
                    TIMER_ANIM => {
                        // SAFETY: Monotonic tick count.
                        let now = unsafe { GetTickCount64() };
                        let (changed, playing, next_delay) = {
                            let mut st = self.state.borrow_mut();
                            let changed = if let Some(dc) = st.rt.dc.clone() {
                                st.canvas.tick_animation(&dc, &self.rc, now)
                            } else {
                                false
                            };
                            (
                                changed,
                                st.canvas.is_playing_animation(),
                                st.canvas.next_animation_delay_ms(now),
                            )
                        };
                        if changed {
                            self.invalidate();
                        }
                        // SAFETY: Re-arming animation timer for exact remaining frame delay.
                        unsafe {
                            if playing {
                                let _ = SetTimer(Some(hwnd), TIMER_ANIM, next_delay, None);
                            } else {
                                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                            }
                        }
                        return LRESULT(0);
                    }
                    TIMER_TOOLTIP => {
                        // SAFETY: Stopping one-shot hover tooltip timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                        }
                        let tip_req = {
                            let st = self.state.borrow();
                            if st.cmd_palette.is_open()
                                || (st.inline_editor.is_active()
                                    && st.hovered_tb != BTN_SETTINGS as i32)
                            {
                                None
                            } else if st.tooltip_pending_info_close
                                && st.info_panel.is_visible()
                                && st.info_panel.is_close_hovered()
                            {
                                Some(("Close Properties (I)", st.info_panel.close_button_rect()))
                            } else if st.hovered_tb >= 0 && st.hovered_tb == st.tooltip_pending_tb {
                                let id = st.hovered_tb as usize;
                                Some((Self::toolbar_tooltip(id), st.tb_rects[id]))
                            } else {
                                None
                            }
                        };
                        if let Some((text, r)) = tip_req {
                            let mut tl = POINT {
                                x: (r.left * scale).round() as i32,
                                y: (r.top * scale).round() as i32,
                            };
                            let mut br = POINT {
                                x: (r.right * scale).round() as i32,
                                y: (r.bottom * scale).round() as i32,
                            };
                            // SAFETY: Converting control bounds to screen coordinates.
                            unsafe {
                                let _ = ClientToScreen(hwnd, &mut tl);
                                let _ = ClientToScreen(hwnd, &mut br);
                            }
                            self.tooltip.show_for_rect(
                                hwnd,
                                text,
                                RECT {
                                    left: tl.x,
                                    top: tl.y,
                                    right: br.x,
                                    bottom: br.y,
                                },
                                &self.theme_mgr.palette(),
                            );
                        }
                        return LRESULT(0);
                    }
                    TIMER_INFO_COPY => {
                        // SAFETY: Stopping one-shot info-copy checkmark timer.
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_INFO_COPY);
                        }
                        if self.state.borrow_mut().info_panel.clear_copied_indicator() {
                            self.invalidate();
                        }
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            MSG_IMAGE_LOADED => {
                if lp.0 != 0 {
                    // SAFETY: Reclaiming heap payload posted by `ImageCacheManager` worker.
                    let payload = unsafe { Box::from_raw(lp.0 as *mut LoadedPayload) };
                    self.on_image_loaded_ui(payload.path, payload.loaded);
                }
                return LRESULT(0);
            }
            MSG_IMAGE_FAILED => {
                if lp.0 != 0 {
                    // SAFETY: Reclaiming heap payload posted by `ImageCacheManager` worker.
                    let payload = unsafe { Box::from_raw(lp.0 as *mut FailedPayload) };
                    self.on_image_load_failed_ui(payload.path, payload.error);
                }
                return LRESULT(0);
            }
            MSG_ROTATION_SAVED => {
                if lp.0 != 0 {
                    // SAFETY: Reclaiming heap payload posted by `ImageCacheManager` worker.
                    let payload = unsafe { Box::from_raw(lp.0 as *mut RotatedPayload) };
                    self.on_rotation_saved_ui(payload.path, payload.ok, payload.message);
                }
                return LRESULT(0);
            }
            MSG_THUMB_DECODED => {
                if lp.0 != 0 {
                    // SAFETY: Reclaiming heap thumbnail payload posted by `FilmstripDrawer` worker.
                    let payload = unsafe { Box::from_raw(lp.0 as *mut ThumbPayload) };
                    {
                        let mut st = self.state.borrow_mut();
                        if let Some(dc) = st.rt.dc.clone() {
                            st.filmstrip.on_thumb_payload(&dc, &self.rc, *payload);
                        }
                    }
                    self.request_filmstrip_thumbs();
                    self.invalidate();
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                // Defer close if a modal dialog or popup is currently on the call stack (prevents UAF).
                {
                    let mut st = self.state.borrow_mut();
                    if st.modal_depth > 0 {
                        st.close_pending = true;
                        return LRESULT(0);
                    }
                }
                if self.settings.remember_window_state() {
                    if self.state.borrow().is_fullscreen {
                        self.toggle_fullscreen();
                    }
                    let mut wp_save = WINDOWPLACEMENT {
                        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                        ..Default::default()
                    };
                    // SAFETY: Querying window placement before closing.
                    if unsafe { GetWindowPlacement(hwnd, &mut wp_save) }.is_ok() {
                        self.settings.set_window_placement(&wp_save);
                    }
                }
                self.set_loading(false);
                self.stop_zoom_timer();
                // SAFETY: Killing active timers on closing HWND.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                    let _ = KillTimer(Some(hwnd), TIMER_TOAST);
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                    let _ = KillTimer(Some(hwnd), TIMER_INFO_COPY);
                }
                self.tooltip.hide();
                {
                    let mut st = self.state.borrow_mut();
                    st.inline_editor.exit();
                    st.filmstrip.shutdown();
                    st.canvas.clear();
                }
                self.cache_manager.shutdown();
                self.theme_mgr.remove_listener(self.listener_key());
                self.theme_mgr.untrack_window(hwnd);
                let dl_id = {
                    let mut st = self.state.borrow_mut();
                    let id = st.device_lost_listener_id;
                    st.device_lost_listener_id = 0;
                    id
                };
                if dl_id != 0 {
                    self.rc.remove_device_lost_listener(dl_id);
                }
                // SAFETY: Destroying owned window after full cleanup.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                // Stop workers and unregister listeners BEFORE draining queued `WM_APP` payloads so
                // direct `DestroyWindow` teardown (without `WM_CLOSE`) can never leak newly posted boxes.
                self.tooltip.hide();
                let dl_id = {
                    let mut st = self.state.borrow_mut();
                    st.filmstrip.shutdown();
                    let id = st.device_lost_listener_id;
                    st.device_lost_listener_id = 0;
                    id
                };
                if dl_id != 0 {
                    self.rc.remove_device_lost_listener(dl_id);
                }
                self.cache_manager.shutdown();
                self.theme_mgr.remove_listener(self.listener_key());
                self.theme_mgr.untrack_window(hwnd);

                // Drain any pending posted worker payloads for this closing HWND so nothing leaks.
                let mut pending = MSG::default();
                // SAFETY: Peeking and reclaiming any undelivered `WM_APP` payloads for this HWND.
                unsafe {
                    while PeekMessageW(
                        &mut pending,
                        Some(hwnd),
                        MSG_IMAGE_LOADED,
                        MSG_THUMB_DECODED,
                        PM_REMOVE,
                    )
                    .as_bool()
                    {
                        if pending.lParam.0 != 0 {
                            match pending.message {
                                MSG_IMAGE_LOADED => {
                                    drop(Box::from_raw(pending.lParam.0 as *mut LoadedPayload));
                                }
                                MSG_IMAGE_FAILED => {
                                    drop(Box::from_raw(pending.lParam.0 as *mut FailedPayload));
                                }
                                MSG_ROTATION_SAVED => {
                                    drop(Box::from_raw(pending.lParam.0 as *mut RotatedPayload));
                                }
                                MSG_THUMB_DECODED => {
                                    drop(Box::from_raw(pending.lParam.0 as *mut ThumbPayload));
                                }
                                _ => {}
                            }
                        }
                    }
                }

                let on_closed = {
                    let mut st = self.state.borrow_mut();
                    st.hwnd = HWND::default();
                    st.inline_editor.release_gpu_resources();
                    st.icons.clear();
                    st.rt.reset();
                    st.on_closed.take()
                };
                self.tooltip.release_gpu_resources();
                if let Some(cb) = on_closed {
                    cb(hwnd);
                }
                return LRESULT(0);
            }
            _ => {}
        }

        // SAFETY: Forwarding remaining messages to `DefWindowProcW`.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }
}
