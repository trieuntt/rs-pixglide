use super::*;

impl MainWindow {
    pub(super) fn is_toolbar_btn_enabled_state(st: &MainWindowState, id: usize) -> bool {
        let has_img = st.canvas.has_image();
        let has_file = st.current_path.is_some();
        let has_multi = st.image_list.len() > 1;
        match id {
            BTN_PREV | BTN_NEXT => has_multi,
            BTN_ZOOM_OUT => st.canvas.camera().can_zoom_out(),
            BTN_ZOOM_PILL => has_img,
            BTN_ZOOM_IN => st.canvas.camera().can_zoom_in(),
            BTN_ROTATE_LEFT | BTN_ROTATE_RIGHT | BTN_EDIT => has_img,
            BTN_EXPLORER => has_file,
            BTN_DELETE => has_file && !st.is_loading,
            BTN_FILMSTRIP => !st.image_list.is_empty(),
            _ => true,
        }
    }

    pub(super) fn toolbar_tooltip(id: usize) -> &'static str {
        match id {
            BTN_PREV => "Previous Image (Left)",
            BTN_NEXT => "Next Image (Right)",
            BTN_ZOOM_OUT => "Zoom Out (-)",
            BTN_ZOOM_PILL => "Toggle Fit / 100% (0 / 1)",
            BTN_ZOOM_IN => "Zoom In (+)",
            BTN_ROTATE_LEFT => "Rotate Left (Shift+R)",
            BTN_ROTATE_RIGHT => "Rotate Right (R)",
            BTN_EDIT => "Edit & Tools (C / T / Ctrl+R)",
            BTN_BACKDROP => "Cycle Canvas Backdrop (B)",
            BTN_EXPLORER => "Show in File Explorer",
            BTN_DELETE => "Move to Recycle Bin (Delete)",
            BTN_FILMSTRIP => "Toggle Filmstrip Drawer (G)",
            BTN_INFO => "Image Properties & Histogram (I)",
            BTN_FULLSCREEN => "Toggle Fullscreen (F11)",
            BTN_SETTINGS => "Settings",
            _ => "",
        }
    }

    pub(super) fn handle_toolbar_click(&self, id: usize) {
        let anim = !is_reduced_motion_enabled();
        match id {
            BTN_PREV => self.navigate_step(-1),
            BTN_NEXT => self.navigate_step(1),
            BTN_ZOOM_OUT => {
                self.state.borrow_mut().canvas.camera_mut().zoom_out(anim);
                self.start_zoom_timer();
                self.invalidate();
            }
            BTN_ZOOM_PILL => {
                self.state
                    .borrow_mut()
                    .canvas
                    .camera_mut()
                    .toggle_fit_actual(anim);
                self.start_zoom_timer();
                self.invalidate();
            }
            BTN_ZOOM_IN => {
                self.state.borrow_mut().canvas.camera_mut().zoom_in(anim);
                self.start_zoom_timer();
                self.invalidate();
            }
            BTN_ROTATE_LEFT => self.rotate_current(-1),
            BTN_ROTATE_RIGHT => self.rotate_current(1),
            BTN_EDIT => self.open_edit_menu(),
            BTN_BACKDROP => self.cycle_backdrop(),
            BTN_EXPLORER => self.show_in_explorer(),
            BTN_DELETE => self.delete_current_image(),
            BTN_FILMSTRIP => self.toggle_filmstrip(),
            BTN_INFO => self.toggle_info_panel(),
            BTN_FULLSCREEN => self.toggle_fullscreen(),
            BTN_SETTINGS => self.open_settings_dialog(),
            _ => {}
        }
    }

    pub(super) fn cycle_backdrop(&self) {
        let next = {
            let mut st = self.state.borrow_mut();
            let n = st.canvas.backdrop().next();
            st.canvas.set_backdrop(n);
            n
        };
        self.settings.set_canvas_backdrop(next.as_setting());
        self.show_toast(&format!("Backdrop: {}", next.label()), 1600);
        self.invalidate();
    }

    pub(super) fn toggle_filmstrip(&self) {
        let now_vis = {
            let mut st = self.state.borrow_mut();
            let next = !st.filmstrip.is_visible();
            st.filmstrip.set_visible(next);
            next
        };
        self.settings.set_show_filmstrip(now_vis);
        self.update_layout();
        if now_vis {
            let mut st = self.state.borrow_mut();
            let idx = st.current_index;
            let len = st.image_list.len();
            st.filmstrip.ensure_index_visible(idx, len);
        }
        self.request_filmstrip_thumbs();
        self.invalidate();
    }

    pub(super) fn request_filmstrip_thumbs(&self) {
        let mut st = self.state.borrow_mut();
        let hwnd = st.hwnd;
        let MainWindowState {
            ref mut filmstrip,
            ref image_list,
            ..
        } = *st;
        filmstrip.request_visible_thumbs(image_list, hwnd, MSG_THUMB_DECODED);
    }

    pub(super) fn open_command_palette(&self) {
        self.tooltip.hide();
        let hwnd = {
            let mut st = self.state.borrow_mut();
            if st.inline_editor.is_active() {
                return;
            }
            st.tooltip_pending_tb = -1;
            st.tooltip_pending_info_close = false;
            if st.cmd_palette.is_open() {
                st.cmd_palette.close();
            } else {
                let has_img = st.canvas.has_image();
                let dpi = if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 };
                let win_w = (st.rt.pixel_width as f32) * 96.0 / dpi;
                let win_h = (st.rt.pixel_height as f32) * 96.0 / dpi;
                let MainWindowState {
                    ref mut cmd_palette,
                    ref image_list,
                    ..
                } = *st;
                if win_w > 0.0 && win_h > 0.0 {
                    cmd_palette.set_viewport(win_w, win_h);
                }
                cmd_palette.open(has_img, image_list);
            }
            st.hwnd
        };
        if !hwnd.0.is_null() {
            // SAFETY: Canceling hover tooltip timer when opening/closing command palette.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
            }
        }
        self.invalidate();
    }

    pub(super) fn execute_palette_command(&self, cmd: PaletteCommand) {
        match cmd {
            PaletteCommand::OpenFile => self.open_file_dialog(),
            PaletteCommand::Crop => self.enter_inline_crop(),
            PaletteCommand::Transform => self.enter_inline_transform(),
            PaletteCommand::Resize => self.open_resize_dialog(),
            PaletteCommand::SaveAs => self.save_image_as(),
            PaletteCommand::CopyImage => self.copy_action(),
            PaletteCommand::CopyPath => {
                let (hwnd, path_s) = {
                    let st = self.state.borrow();
                    (
                        st.hwnd,
                        st.current_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned()),
                    )
                };
                if let Some(s) = path_s
                    && copy_text_to_clipboard(hwnd, &s)
                {
                    self.show_toast("File path copied", 1800);
                }
            }
            PaletteCommand::RotateLeft => self.rotate_current(-1),
            PaletteCommand::RotateRight => self.rotate_current(1),
            PaletteCommand::CycleBackdrop => self.cycle_backdrop(),
            PaletteCommand::ToggleFilmstrip => self.toggle_filmstrip(),
            PaletteCommand::ToggleInfo => self.toggle_info_panel(),
            PaletteCommand::ToggleFullscreen => self.toggle_fullscreen(),
            PaletteCommand::RevealInExplorer => self.show_in_explorer(),
            PaletteCommand::OpenSettings => self.open_settings_dialog(),
            PaletteCommand::DeleteFile => self.delete_current_image(),
            PaletteCommand::JumpToImage(idx) => {
                let valid = {
                    let mut st = self.state.borrow_mut();
                    if idx < st.image_list.len() {
                        st.current_index = idx as i32;
                        true
                    } else {
                        false
                    }
                };
                if valid {
                    self.load_current_index();
                }
            }
        }
    }

    pub(super) fn enter_inline_crop(&self) {
        self.tooltip.hide();
        let hwnd_ok = {
            let mut st = self.state.borrow_mut();
            if !st.canvas.has_image() {
                return;
            }
            st.tooltip_pending_tb = -1;
            st.tooltip_pending_info_close = false;
            let was_anim = st.canvas.is_playing_animation();
            if was_anim {
                st.canvas.set_animation_paused(true);
            }
            let Some(preview) = st.canvas.create_gpu_preview_bitmap(&self.rc, 2560) else {
                if was_anim {
                    st.canvas.set_animation_paused(false);
                }
                return;
            };
            let w = st.canvas.effective_width();
            let h = st.canvas.effective_height();
            let can_ow = st
                .current_path
                .as_deref()
                .map(|p| can_overwrite_in_place(p).0)
                .unwrap_or(false);
            st.inline_editor.enter_crop(preview, w, h, can_ow);
            Some(st.hwnd)
        };
        if let Some(hwnd) = hwnd_ok {
            if !hwnd.0.is_null() {
                // SAFETY: Canceling hover tooltip timer on entering inline crop.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                }
            }
            self.update_layout();
            self.invalidate();
        }
    }

    pub(super) fn enter_inline_transform(&self) {
        self.tooltip.hide();
        let hwnd_ok = {
            let mut st = self.state.borrow_mut();
            if !st.canvas.has_image() {
                return;
            }
            st.tooltip_pending_tb = -1;
            st.tooltip_pending_info_close = false;
            let was_anim = st.canvas.is_playing_animation();
            if was_anim {
                st.canvas.set_animation_paused(true);
            }
            let Some(preview) = st.canvas.create_gpu_preview_bitmap(&self.rc, 2560) else {
                if was_anim {
                    st.canvas.set_animation_paused(false);
                }
                return;
            };
            let w = st.canvas.effective_width();
            let h = st.canvas.effective_height();
            let can_ow = st
                .current_path
                .as_deref()
                .map(|p| can_overwrite_in_place(p).0)
                .unwrap_or(false);
            st.inline_editor.enter_transform(preview, w, h, can_ow);
            Some(st.hwnd)
        };
        if let Some(hwnd) = hwnd_ok {
            if !hwnd.0.is_null() {
                // SAFETY: Canceling hover tooltip timer on entering inline transform.
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
                }
            }
            self.update_layout();
            self.invalidate();
        }
    }

    pub(super) fn handle_inline_action(&self, action: InlineEditAction) {
        if !matches!(action, InlineEditAction::None | InlineEditAction::Repaint) {
            let hwnd = self.state.borrow().hwnd;
            // SAFETY: Releasing any active mouse capture before exiting inline edit or opening Save As.
            unsafe {
                if !hwnd.0.is_null() && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
        match action {
            InlineEditAction::None => {}
            InlineEditAction::Repaint => self.invalidate(),
            InlineEditAction::Cancel => {
                {
                    let mut st = self.state.borrow_mut();
                    st.inline_editor.exit();
                    st.canvas.set_animation_paused(false);
                }
                self.sync_anim_timer();
                self.update_layout();
                self.invalidate();
            }
            InlineEditAction::CommitCrop { x, y, w, h, mode } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.inline_editor.exit();
                    st.canvas.set_animation_paused(false);
                }
                // SAFETY: Wait cursor during crop.
                let prev_cur =
                    unsafe { LoadCursorW(None, IDC_WAIT).ok().map(|c| SetCursor(Some(c))) };
                self.cache_manager.flush_pending_saves(true);
                let buf = {
                    let st = self.state.borrow();
                    st.rt
                        .dc
                        .as_ref()
                        .map(|dc| st.canvas.capture_current_buffer(dc, &self.rc))
                        .unwrap_or_default()
                };
                let cropped = if !buf.is_empty() {
                    crop_buffer(&buf, x as i32, y as i32, w as i32, h as i32).unwrap_or_default()
                } else {
                    ImageBuffer::default()
                };
                if let Some(prev) = prev_cur {
                    // SAFETY: Restoring previous cursor.
                    unsafe {
                        SetCursor(Some(prev));
                    }
                }
                if !cropped.is_empty() {
                    self.commit_edited_buffer(&cropped, mode == EditSaveMode::SaveAs, "Cropped");
                }
                self.sync_anim_timer();
                self.update_layout();
                self.invalidate();
            }
            InlineEditAction::CommitTransform {
                rot90,
                flip_h,
                flip_v,
                angle_deg,
                mode,
            } => {
                {
                    let mut st = self.state.borrow_mut();
                    st.inline_editor.exit();
                    st.canvas.set_animation_paused(false);
                }
                // SAFETY: Wait cursor during transform.
                let prev_cur =
                    unsafe { LoadCursorW(None, IDC_WAIT).ok().map(|c| SetCursor(Some(c))) };
                self.cache_manager.flush_pending_saves(true);
                let buf = {
                    let st = self.state.borrow();
                    st.rt
                        .dc
                        .as_ref()
                        .map(|dc| st.canvas.capture_current_buffer(dc, &self.rc))
                        .unwrap_or_default()
                };
                let xformed = if !buf.is_empty() {
                    transform_buffer(&buf, rot90, flip_h, flip_v, angle_deg as f64)
                        .unwrap_or_default()
                } else {
                    ImageBuffer::default()
                };
                if let Some(prev) = prev_cur {
                    // SAFETY: Restoring previous cursor.
                    unsafe {
                        SetCursor(Some(prev));
                    }
                }
                if !xformed.is_empty() {
                    self.commit_edited_buffer(
                        &xformed,
                        mode == EditSaveMode::SaveAs,
                        "Transformed",
                    );
                }
                self.sync_anim_timer();
                self.update_layout();
                self.invalidate();
            }
        }
    }

    pub fn open_image(&self, path: &Path) {
        let target = normalize_canonical(path);
        if !target.is_file() {
            self.show_toast("File not found", 2200);
            return;
        }
        if let Some(parent) = target.parent() {
            self.settings.set_last_directory(&parent.to_string_lossy());
            self.settings.push_recent_file(&target.to_string_lossy());
            let recents: Vec<PathBuf> = self
                .settings
                .recent_files()
                .into_iter()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .collect();
            let mut folder = scan_directory(parent);
            let idx = if let Some(pos) = folder.iter().position(|p| paths_equal_icase(p, &target)) {
                pos as i32
            } else {
                folder.push(target.clone());
                (folder.len() - 1) as i32
            };
            {
                let mut st = self.state.borrow_mut();
                if st.inline_editor.is_active() {
                    st.inline_editor.exit();
                    st.canvas.set_animation_paused(false);
                }
                if st.cmd_palette.is_open() {
                    st.cmd_palette.close();
                }
                let prev_dir = st
                    .current_path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf);
                if prev_dir
                    .as_deref()
                    .is_none_or(|pd| !paths_equal_icase(pd, parent))
                {
                    st.filmstrip.clear_folder();
                }
                st.recent_paths = recents;
                st.image_list = folder;
                st.current_index = idx;
            }
            self.update_layout();
            {
                let mut st = self.state.borrow_mut();
                let idx = st.current_index;
                let len = st.image_list.len();
                st.filmstrip.ensure_index_visible(idx, len);
            }
            self.load_current_index();
            self.request_filmstrip_thumbs();
        }
    }

    pub(super) fn load_current_index(&self) {
        self.stop_zoom_timer();
        let (hwnd, target_opt, exited_inline) = {
            let mut st = self.state.borrow_mut();
            let exited_inline = st.inline_editor.is_active();
            if exited_inline {
                st.inline_editor.exit();
                st.canvas.set_animation_paused(false);
            }
            if st.cmd_palette.is_open() {
                st.cmd_palette.close();
            }
            let hwnd = st.hwnd;
            if st.image_list.is_empty()
                || st.current_index < 0
                || (st.current_index as usize) >= st.image_list.len()
            {
                st.current_path = None;
                st.current_meta = None;
                st.canvas.clear();
                st.info_panel.set_metadata(None);
                (hwnd, None, exited_inline)
            } else {
                let target = st.image_list[st.current_index as usize].clone();
                st.current_path = Some(target.clone());
                st.current_meta = None;
                st.canvas.clear();
                st.info_panel.set_metadata(None);
                (hwnd, Some(target), exited_inline)
            }
        };
        if exited_inline {
            self.update_layout();
        }

        // SAFETY: Canceling animation timer on owned HWND.
        if !hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            }
        }

        match target_opt {
            None => {
                self.set_loading(false);
                if !hwnd.0.is_null() {
                    let title = to_wide_null("PixGlide");
                    // SAFETY: Setting window title on owned HWND.
                    unsafe {
                        let _ = SetWindowTextW(hwnd, PCWSTR(title.as_ptr()));
                    }
                }
                self.invalidate();
            }
            Some(target) => {
                if !hwnd.0.is_null() {
                    let fname = target
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "PixGlide".to_string());
                    let title = to_wide_null(&fname);
                    // SAFETY: Setting window title to opened filename.
                    unsafe {
                        let _ = SetWindowTextW(hwnd, PCWSTR(title.as_ptr()));
                    }
                }
                self.set_loading(true);
                self.invalidate();
                self.cache_manager.load_image(&target);
            }
        }
    }

    pub(super) fn on_image_loaded_ui(&self, path: PathBuf, loaded: LoadedImage) {
        let matches = self
            .state
            .borrow()
            .current_path
            .as_ref()
            .is_some_and(|p| paths_equal_icase(p, &path));
        if !matches {
            return;
        }
        self.set_loading(false);
        let mut is_anim = false;
        let mut upload_failed = false;
        {
            let mut st = self.state.borrow_mut();
            st.current_meta = loaded.metadata.clone();
            if let Some(dc) = st.rt.dc.clone() {
                if loaded.metadata.as_ref().is_some_and(|m| m.is_animated)
                    && loaded.anim_frames.len() > 1
                {
                    st.canvas.set_animated_image(
                        &dc,
                        &self.rc,
                        &loaded.image,
                        loaded.anim_frames,
                        true,
                    );
                    is_anim = st.canvas.is_playing_animation();
                } else {
                    st.canvas
                        .set_image(&dc, &self.rc, &loaded.image, true, false);
                }
                upload_failed = !st.canvas.has_image();
            }
            let meta = st.current_meta.clone();
            st.info_panel.set_histogram_from_buffer(&loaded.image);
            st.info_panel.set_metadata(meta);
            let idx = st.current_index;
            let len = st.image_list.len();
            st.filmstrip.ensure_index_visible(idx, len);
        }
        if is_anim {
            self.sync_anim_timer();
        }
        self.request_filmstrip_thumbs();
        self.invalidate();
        if upload_failed {
            self.show_toast("Image exceeds GPU texture limits", 3200);
        }
    }

    pub(super) fn on_image_load_failed_ui(&self, path: PathBuf, error: String) {
        let matches = self
            .state
            .borrow()
            .current_path
            .as_ref()
            .is_some_and(|p| paths_equal_icase(p, &path));
        if !matches {
            return;
        }
        self.set_loading(false);
        {
            let mut st = self.state.borrow_mut();
            st.current_meta = None;
            st.canvas.clear();
            st.info_panel.set_metadata(None);
        }
        self.invalidate();
        let msg = if error.is_empty() {
            "Failed to load image"
        } else {
            error.as_str()
        };
        self.show_toast(msg, 3200);
    }

    pub(super) fn on_rotation_saved_ui(&self, path: PathBuf, ok: bool, message: String) {
        if ok {
            // Always invalidate the rotated path's cached filmstrip thumbnail even if the user
            // has already navigated to another image in the folder.
            self.state.borrow_mut().filmstrip.invalidate_path(&path);
            self.request_filmstrip_thumbs();
        }
        let matches = self
            .state
            .borrow()
            .current_path
            .as_ref()
            .is_some_and(|p| paths_equal_icase(p, &path));
        if !matches {
            if ok {
                self.invalidate();
            }
            return;
        }
        if !ok && !message.is_empty() {
            self.show_toast(&message, 2800);
        } else if ok {
            let mut updated = false;
            {
                let mut st = self.state.borrow_mut();
                if let Some(meta) = st.current_meta.as_mut() {
                    if let Ok(md) = std::fs::metadata(&path) {
                        meta.file_size = md.len();
                        if let Ok(mt) = md.modified()
                            && let Ok(d) = mt.duration_since(UNIX_EPOCH)
                        {
                            meta.modified_timestamp = d.as_secs() as i64;
                        }
                    }
                    let copy = Some(meta.clone());
                    st.info_panel.set_metadata(copy);
                    updated = true;
                }
            }
            if updated {
                self.invalidate();
            }
        }
    }

    pub(super) fn navigate_step(&self, step: i32) {
        let (total, cur) = {
            let st = self.state.borrow();
            (st.image_list.len() as i32, st.current_index)
        };
        if total <= 1 {
            return;
        }
        let mut next = cur + step;
        if next < 0 {
            if !self.settings.loop_navigation() {
                self.state.borrow_mut().canvas.trigger_edge_bounce(-1.0);
                self.start_zoom_timer();
                self.show_toast("Start of folder", 1400);
                self.invalidate();
                return;
            }
            next = total - 1;
        } else if next >= total {
            if !self.settings.loop_navigation() {
                self.state.borrow_mut().canvas.trigger_edge_bounce(1.0);
                self.start_zoom_timer();
                self.show_toast("End of folder", 1400);
                self.invalidate();
                return;
            }
            next = 0;
        }
        self.state.borrow_mut().current_index = next;
        self.load_current_index();
    }

    pub(super) fn navigate_first(&self) {
        let (empty, cur) = {
            let st = self.state.borrow();
            (st.image_list.is_empty(), st.current_index)
        };
        if empty {
            return;
        }
        if cur == 0 {
            self.show_toast("First image in folder", 2200);
            return;
        }
        self.state.borrow_mut().current_index = 0;
        self.load_current_index();
    }

    pub(super) fn navigate_last(&self) {
        let (total, cur) = {
            let st = self.state.borrow();
            (st.image_list.len() as i32, st.current_index)
        };
        if total == 0 {
            return;
        }
        let last = total - 1;
        if cur == last {
            self.show_toast("Last image in folder", 2200);
            return;
        }
        self.state.borrow_mut().current_index = last;
        self.load_current_index();
    }

    pub(super) fn rotate_current(&self, delta_cw: i32) {
        let cur_path = {
            let mut st = self.state.borrow_mut();
            if !st.canvas.has_image() {
                return;
            }
            st.canvas.rotate_visual_90(delta_cw);
            if let Some(meta) = st.current_meta.as_mut()
                && delta_cw % 2 != 0
            {
                std::mem::swap(&mut meta.width, &mut meta.height);
                let copy = Some(meta.clone());
                st.info_panel.set_metadata(copy);
            }
            st.current_path.clone()
        };
        if let Some(p) = cur_path {
            self.cache_manager.request_rotation(&p, delta_cw);
        }
        self.invalidate();
    }

    pub(super) fn open_file_dialog(&self) {
        let _guard = ModalGuard::enter(self);
        let hwnd = self.state.borrow().hwnd;
        let last_dir = self.settings.last_directory();
        if let Some(chosen) = open_image_file_dialog(hwnd, &last_dir) {
            self.open_image(&chosen);
        }
    }

    pub(super) fn prompt_save_as_buffer(&self, buf: &ImageBuffer, toast_prefix: &str) -> bool {
        let _guard = ModalGuard::enter(self);
        let (hwnd, cur_path) = {
            let st = self.state.borrow();
            (st.hwnd, st.current_path.clone())
        };
        let Some(dest) = save_image_file_dialog(hwnd, cur_path.as_deref()) else {
            return false;
        };

        // SAFETY: Showing wait cursor during file encoding/saving.
        let prev_cur = unsafe { LoadCursorW(None, IDC_WAIT).ok().map(|c| SetCursor(Some(c))) };
        let (ok, msg) = save_image_to_path(buf, &dest, 92, cur_path.as_deref());
        if let Some(prev) = prev_cur {
            // SAFETY: Restoring previous cursor.
            unsafe {
                SetCursor(Some(prev));
            }
        }
        if !ok {
            self.show_toast(&msg, 3200);
            return false;
        }

        let resolved = normalize_canonical(&dest);
        match cur_path {
            None => self.open_image(&resolved),
            Some(ref cp) if paths_equal_icase(&resolved, cp) => {
                self.apply_saved_buffer_to_current(buf, &resolved);
            }
            Some(ref cp)
                if resolved
                    .parent()
                    .zip(cp.parent())
                    .is_some_and(|(a, b)| paths_equal_icase(a, b)) =>
            {
                if let Some(parent) = cp.parent() {
                    let folder = scan_directory(parent);
                    if let Some(pos) = folder.iter().position(|p| paths_equal_icase(p, cp)) {
                        {
                            let mut st = self.state.borrow_mut();
                            let len = folder.len();
                            st.image_list = folder;
                            st.current_index = pos as i32;
                            st.filmstrip.ensure_index_visible(pos as i32, len);
                        }
                        self.request_filmstrip_thumbs();
                    }
                }
            }
            Some(_) => {}
        }
        let fname = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.show_toast(&format!("{toast_prefix} \"{fname}\""), 2200);
        true
    }

    pub(super) fn apply_saved_buffer_to_current(&self, buf: &ImageBuffer, path: &Path) {
        let hwnd = {
            let mut st = self.state.borrow_mut();
            st.filmstrip.invalidate_path(path);
            if let Some(dc) = st.rt.dc.clone() {
                st.canvas.set_image(&dc, &self.rc, buf, true, false);
            }
            if let Some(meta) = st.current_meta.as_mut() {
                meta.width = buf.width;
                meta.height = buf.height;
                meta.is_animated = false;
                if let Ok(md) = std::fs::metadata(path) {
                    meta.file_size = md.len();
                }
                meta.modified_timestamp = now_unix_secs();
                for kv in &mut meta.exif_info {
                    if kv.key == "Orientation" {
                        kv.value = "Normal (0\u{00B0})".to_string();
                    }
                }
                let copy = Some(meta.clone());
                st.info_panel.set_histogram_from_buffer(buf);
                st.info_panel.set_metadata(copy);
            }
            st.hwnd
        };
        if !hwnd.0.is_null() {
            // SAFETY: Stopping animation timer after replacing buffer with static edit result.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            }
        }
        self.request_filmstrip_thumbs();
        self.invalidate();
    }

    pub(super) fn commit_edited_buffer(
        &self,
        edited: &ImageBuffer,
        save_as: bool,
        action_label: &str,
    ) -> bool {
        if edited.is_empty() {
            return false;
        }
        let cur_path = self.state.borrow().current_path.clone();
        if save_as || cur_path.is_none() {
            return self.prompt_save_as_buffer(edited, &format!("{action_label} and saved as"));
        }
        let Some(cp) = cur_path else {
            return false;
        };
        // SAFETY: Showing wait cursor while flushing and saving.
        let prev_cur = unsafe { LoadCursorW(None, IDC_WAIT).ok().map(|c| SetCursor(Some(c))) };
        self.cache_manager.flush_pending_saves(true);
        let (ok, msg) = save_image_to_path(edited, &cp, 92, Some(&cp));
        if let Some(prev) = prev_cur {
            // SAFETY: Restoring previous cursor.
            unsafe {
                SetCursor(Some(prev));
            }
        }
        if !ok {
            self.show_toast(&msg, 3200);
            return false;
        }
        self.apply_saved_buffer_to_current(edited, &cp);
        let dims = format!("{} \u{00D7} {} px", edited.width, edited.height);
        if action_label == "Transformed" {
            self.show_toast(&format!("Transform saved ({dims})"), 2200);
        } else {
            self.show_toast(&format!("{action_label} to {dims}"), 2200);
        }
        true
    }

    pub(super) fn save_image_as(&self) {
        if !self.state.borrow().canvas.has_image() {
            return;
        }
        self.cache_manager.flush_pending_saves(true);
        let buf = {
            let st = self.state.borrow();
            st.rt
                .dc
                .as_ref()
                .map(|dc| st.canvas.capture_current_buffer(dc, &self.rc))
                .unwrap_or_default()
        };
        if !buf.is_empty() {
            self.prompt_save_as_buffer(&buf, "Saved as");
        }
    }

    pub(super) fn open_edit_menu(&self) {
        if !self.state.borrow().canvas.has_image() {
            return;
        }
        let sel = {
            let _guard = ModalGuard::enter(self);
            let (hwnd, scale, r) = {
                let st = self.state.borrow();
                (st.hwnd, st.rt.dpi / 96.0, st.tb_rects[BTN_EDIT])
            };
            let mut anchor = POINT {
                x: (r.left * scale).round() as i32,
                y: ((r.top - 4.0) * scale).round() as i32,
            };
            // SAFETY: Converting toolbar button anchor to screen coordinates.
            unsafe {
                let _ = ClientToScreen(hwnd, &mut anchor);
            }
            let items = [
                PopupMenuItem::with_icon_shortcut("Crop (Inline)", IconId::Crop, "C", true),
                PopupMenuItem::with_icon_shortcut(
                    "Straighten & Transform",
                    IconId::Transform,
                    "T",
                    true,
                ),
                PopupMenuItem::with_icon_shortcut("Resize…", IconId::Resize, "Ctrl+R", true),
                PopupMenuItem::with_icon_shortcut("Save As…", IconId::SaveAs, "Ctrl+S", true),
            ];
            let chosen = show_fluent_popup_menu(
                hwnd,
                &self.rc,
                &self.theme_mgr.palette(),
                &items,
                anchor,
                true,
                210,
            );
            self.state.borrow_mut().hovered_tb = -1;
            self.invalidate();
            chosen
        };
        if self.state.borrow().close_pending {
            return;
        }
        match sel {
            0 => self.enter_inline_crop(),
            1 => self.enter_inline_transform(),
            2 => self.open_resize_dialog(),
            3 => self.save_image_as(),
            _ => {}
        }
    }

    pub(super) fn open_resize_dialog(&self) {
        if !self.state.borrow().canvas.has_image() {
            return;
        }
        let _guard = ModalGuard::enter(self);
        let (hwnd, was_anim, orig_w, orig_h, cur_path) = {
            let mut st = self.state.borrow_mut();
            let was_anim = st.canvas.is_playing_animation();
            if was_anim {
                st.canvas.set_animation_paused(true);
            }
            (
                st.hwnd,
                was_anim,
                st.canvas.effective_width(),
                st.canvas.effective_height(),
                st.current_path.clone(),
            )
        };
        if was_anim {
            self.sync_anim_timer();
        }
        if orig_w == 0 || orig_h == 0 {
            if was_anim {
                self.state.borrow_mut().canvas.set_animation_paused(false);
                self.sync_anim_timer();
            }
            return;
        }

        let (allow_ow, reason) = match cur_path.as_deref() {
            Some(p) => can_overwrite_in_place(p),
            None => (false, "Clipboard image \u{2014} use Save As".to_string()),
        };
        let res = show_resize_dialog(
            hwnd,
            self.rc.clone(),
            &self.theme_mgr,
            orig_w,
            orig_h,
            allow_ow,
            &reason,
        );
        if res.mode != EditSaveMode::Cancelled {
            // SAFETY: Showing wait cursor during resize operation.
            let prev_cur = unsafe { LoadCursorW(None, IDC_WAIT).ok().map(|c| SetCursor(Some(c))) };
            self.cache_manager.flush_pending_saves(true);
            let buf = {
                let st = self.state.borrow();
                st.rt
                    .dc
                    .as_ref()
                    .map(|dc| st.canvas.capture_current_buffer(dc, &self.rc))
                    .unwrap_or_default()
            };
            let resized = if !buf.is_empty() {
                resize_buffer_lanczos3(&buf, res.width as i32, res.height as i32)
                    .unwrap_or_default()
            } else {
                ImageBuffer::default()
            };
            if let Some(prev) = prev_cur {
                // SAFETY: Restoring previous cursor.
                unsafe {
                    SetCursor(Some(prev));
                }
            }
            if !resized.is_empty() {
                self.commit_edited_buffer(&resized, res.mode == EditSaveMode::SaveAs, "Resized");
            }
        }
        if was_anim {
            self.state.borrow_mut().canvas.set_animation_paused(false);
            self.sync_anim_timer();
        }
    }

    pub(super) fn open_settings_dialog(&self) {
        let _guard = ModalGuard::enter(self);
        let hwnd = self.state.borrow().hwnd;
        show_settings_dialog(
            hwnd,
            &self.rc,
            &self.theme_mgr,
            &self.settings,
            &self.file_assoc,
        );
        {
            let mut st = self.state.borrow_mut();
            st.wheel_nav.reset();
            st.canvas.set_backdrop(CanvasBackdrop::from_setting(
                &self.settings.canvas_backdrop(),
            ));
            st.filmstrip.set_visible(self.settings.show_filmstrip());
            st.recent_paths = self
                .settings
                .recent_files()
                .into_iter()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .collect();
        }
        self.update_layout();
        self.request_filmstrip_thumbs();
        self.invalidate();
    }

    pub(super) fn copy_action(&self) {
        let (hwnd, selected_txt) = {
            let st = self.state.borrow();
            let sel = if st.info_panel.is_visible() && st.info_panel.has_selected_text() {
                Some(st.info_panel.selected_text())
            } else {
                None
            };
            (st.hwnd, sel)
        };
        if let Some(txt) = selected_txt {
            if copy_text_to_clipboard(hwnd, &txt) {
                self.show_toast("Text copied to clipboard", 2200);
            }
            return;
        }
        let buf = {
            let st = self.state.borrow();
            if st.canvas.has_image() {
                st.rt
                    .dc
                    .as_ref()
                    .map(|dc| st.canvas.capture_current_buffer(dc, &self.rc))
            } else {
                None
            }
        };
        if let Some(b) = buf
            && !b.is_empty()
            && copy_image_to_clipboard(hwnd, &b)
        {
            self.show_toast("Image copied to clipboard", 2200);
        }
    }

    pub(super) fn paste_from_clipboard(&self) {
        let hwnd = self.state.borrow().hwnd;
        let clip = read_clipboard_image_or_file(hwnd);
        if let Some(fp) = clip.file_path {
            self.open_image(&fp);
            return;
        }
        let Some(clip_img) = clip.image.filter(|img| !img.is_empty()) else {
            self.show_toast("No image in clipboard", 2200);
            return;
        };

        self.cache_manager.flush_pending_saves(false);
        self.cache_manager.cancel_active_load();
        self.set_loading(false);
        self.stop_zoom_timer();

        {
            let mut st = self.state.borrow_mut();
            if st.inline_editor.is_active() {
                st.inline_editor.exit();
                st.canvas.set_animation_paused(false);
            }
            if st.cmd_palette.is_open() {
                st.cmd_palette.close();
            }
            st.filmstrip.clear_folder();
            st.current_path = None;
            st.image_list.clear();
            st.current_index = -1;

            let meta = ImageMetadata {
                file_name: "Clipboard Image".to_string(),
                file_path: PathBuf::from("Clipboard"),
                file_size: clip_img.byte_size() as u64,
                width: clip_img.width,
                height: clip_img.height,
                image_format: "CLIPBOARD".to_string(),
                color_mode: if clip_img.has_alpha {
                    "RGBA".to_string()
                } else {
                    "RGB".to_string()
                },
                modified_timestamp: now_unix_secs(),
                is_animated: false,
                exif_info: vec![ExifEntry {
                    key: "Source".to_string(),
                    value: "System Clipboard".to_string(),
                }],
            };
            st.current_meta = Some(meta.clone());
            st.info_panel.set_histogram_from_buffer(&clip_img);
            if let Some(dc) = st.rt.dc.clone() {
                st.canvas.set_clipboard_image(&dc, &self.rc, clip_img);
            }
            st.info_panel.set_metadata(Some(meta));
        }
        self.update_layout();

        if !hwnd.0.is_null() {
            let title = to_wide_null("Clipboard Image");
            // SAFETY: Setting title of owned window.
            unsafe {
                let _ = SetWindowTextW(hwnd, PCWSTR(title.as_ptr()));
            }
        }
        self.invalidate();
        self.show_toast("Image pasted from clipboard", 2200);
    }

    pub(super) fn delete_current_image(&self) {
        let (hwnd, target_opt, is_loading) = {
            let st = self.state.borrow();
            (st.hwnd, st.current_path.clone(), st.is_loading)
        };
        let Some(target) = target_opt else {
            return;
        };
        if is_loading {
            return;
        }
        let fname = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        if self.settings.confirm_delete() {
            let _guard = ModalGuard::enter(self);
            let msg = format!("Move \"{fname}\" to the Recycle Bin?");
            if !show_confirm_dialog(hwnd, &self.rc, &self.theme_mgr, "Move to Recycle Bin", &msg) {
                return;
            }
        }
        if self.state.borrow().close_pending {
            return;
        }

        self.cache_manager.cancel_active_load();
        self.cache_manager.invalidate(&target);
        if !self.cache_manager.wait_for_save(&target, 3000) {
            self.show_toast(
                &format!("Saving \"{fname}\" \u{2014} try again shortly"),
                3000,
            );
            return;
        }
        if !move_to_recycle_bin(&target) {
            self.show_toast(&format!("Failed to move \"{fname}\" to Recycle Bin"), 3000);
            return;
        }

        let now_empty = {
            let mut st = self.state.borrow_mut();
            st.filmstrip.invalidate_path(&target);
            if st.current_index >= 0 && (st.current_index as usize) < st.image_list.len() {
                let idx = st.current_index as usize;
                st.image_list.remove(idx);
            }
            if st.image_list.is_empty() {
                st.current_index = -1;
                true
            } else {
                if st.current_index as usize >= st.image_list.len() {
                    st.current_index = (st.image_list.len() - 1) as i32;
                }
                false
            }
        };
        self.load_current_index();
        if now_empty {
            self.update_layout();
            self.invalidate();
        }
        self.show_toast(&format!("Moved \"{fname}\" to Recycle Bin"), 2200);
    }

    pub(super) fn show_in_explorer(&self) {
        let cur = self.state.borrow().current_path.clone();
        if let Some(p) = cur
            && !show_in_explorer(&p)
        {
            self.show_toast("Failed to open File Explorer", 2200);
        }
    }

    pub(super) fn toggle_info_panel(&self) {
        let hwnd = {
            let mut st = self.state.borrow_mut();
            let next = !st.info_panel.is_visible();
            st.info_panel.set_visible(next);
            st.tooltip_pending_info_close = false;
            st.hwnd
        };
        self.tooltip.hide();
        if !hwnd.0.is_null() {
            // SAFETY: Canceling hover tooltip timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
            }
        }
        self.update_layout();
        self.invalidate();
    }

    pub(super) fn toggle_fullscreen(&self) {
        self.tooltip.hide();
        let (hwnd, entering) = {
            let mut st = self.state.borrow_mut();
            st.tooltip_pending_tb = -1;
            st.tooltip_pending_info_close = false;
            (st.hwnd, !st.is_fullscreen)
        };
        if !hwnd.0.is_null() {
            // SAFETY: Canceling hover tooltip timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_TOOLTIP);
            }
        }
        if hwnd.0.is_null() {
            return;
        }

        if entering {
            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            // SAFETY: Reading window placement, styles, and monitor bounds.
            let (saved_style, saved_ex, mi) = unsafe {
                let _ = GetWindowPlacement(hwnd, &mut wp);
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = GetMonitorInfoW(mon, &mut mi);
                (style, ex, mi)
            };
            {
                let mut st = self.state.borrow_mut();
                st.saved_placement = wp;
                st.saved_style = saved_style;
                st.saved_ex_style = saved_ex;
                st.is_fullscreen = true;
                st.canvas.camera_mut().set_fill_viewport_on_fit(true);
            }
            let new_style = saved_style & !((WS_OVERLAPPEDWINDOW.0 | WS_MAXIMIZE.0) as isize);
            let new_ex = saved_ex
                & !((WS_EX_DLGMODALFRAME.0
                    | WS_EX_WINDOWEDGE.0
                    | WS_EX_CLIENTEDGE.0
                    | WS_EX_STATICEDGE.0) as isize);
            // SAFETY: Switching window to borderless monitor-spanning fullscreen.
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    mi.rcMonitor.left,
                    mi.rcMonitor.top,
                    mi.rcMonitor.right - mi.rcMonitor.left,
                    mi.rcMonitor.bottom - mi.rcMonitor.top,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
            apply_dwm_fullscreen_frame(hwnd);
            self.update_layout();
            self.state
                .borrow_mut()
                .canvas
                .camera_mut()
                .fit_to_window(false);
            self.invalidate();
        } else {
            let (saved_style, saved_ex, saved_wp) = {
                let mut st = self.state.borrow_mut();
                st.is_fullscreen = false;
                st.canvas.camera_mut().set_fill_viewport_on_fit(false);
                (st.saved_style, st.saved_ex_style, st.saved_placement)
            };
            // SAFETY: Restoring window styles, borderless DWM frame, and saved placement in one pass.
            unsafe {
                SetWindowLongPtrW(hwnd, GWL_STYLE, saved_style & !(WS_MAXIMIZE.0 as isize));
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved_ex);
            }
            self.theme_mgr.apply_borderless_window_frame(hwnd);
            // SAFETY: Applying saved placement and triggering a single `WM_NCCALCSIZE` pass.
            unsafe {
                let _ = SetWindowPlacement(hwnd, &saved_wp);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
            }
            self.update_layout();
            {
                let mut st = self.state.borrow_mut();
                if st.canvas.camera().is_fit_mode() {
                    st.canvas.camera_mut().fit_to_window(false);
                }
            }
            self.invalidate();
        }
    }

    pub(super) fn handle_escape(&self) {
        if self.state.borrow().is_fullscreen {
            self.toggle_fullscreen();
            return;
        }
        self.close_window();
    }

    pub(super) fn show_toast(&self, text: &str, duration_ms: u32) {
        if text.is_empty() {
            return;
        }
        let hwnd = {
            let mut st = self.state.borrow_mut();
            if st.hwnd.0.is_null() {
                return;
            }
            st.toast_text = text.to_string();
            st.toast_visible = true;
            st.hwnd
        };
        // SAFETY: Arming or clearing toast auto-hide timer on owned HWND.
        unsafe {
            if duration_ms > 0 {
                let _ = SetTimer(Some(hwnd), TIMER_TOAST, duration_ms, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_TOAST);
            }
        }
        self.invalidate();
    }

    pub(super) fn set_loading(&self, loading: bool) {
        let hwnd = {
            let mut st = self.state.borrow_mut();
            st.is_loading = loading;
            st.hwnd
        };
        if hwnd.0.is_null() {
            return;
        }
        // SAFETY: Starting or stopping spinner timer on owned HWND.
        unsafe {
            if loading {
                let _ = SetTimer(Some(hwnd), TIMER_SPINNER, 16, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_SPINNER);
            }
        }
    }

    pub(super) fn start_zoom_timer(&self) {
        let arm_hwnd = {
            let mut st = self.state.borrow_mut();
            if st.hwnd.0.is_null()
                || !(st.canvas.camera().is_animating() || st.canvas.is_rubber_banding())
                || st.zoom_timer_active
            {
                None
            } else {
                st.zoom_timer_active = true;
                st.zoom_last_instant = Instant::now();
                Some(st.hwnd)
            }
        };
        if let Some(hwnd) = arm_hwnd {
            // SAFETY: Arming 8ms high-refresh zoom animation timer.
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ZOOM, 8, None);
            }
        }
    }

    pub(super) fn stop_zoom_timer(&self) {
        let kill_hwnd = {
            let mut st = self.state.borrow_mut();
            if st.zoom_timer_active {
                st.zoom_timer_active = false;
                if !st.hwnd.0.is_null() {
                    Some(st.hwnd)
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(hwnd) = kill_hwnd {
            // SAFETY: Stopping zoom animation timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ZOOM);
            }
        }
    }

    pub(super) fn sync_anim_timer(&self) {
        let (hwnd, playing, delay) = {
            let st = self.state.borrow();
            // SAFETY: Thread-safe monotonic tick count.
            let now = unsafe { GetTickCount64() };
            (
                st.hwnd,
                st.canvas.is_playing_animation(),
                st.canvas.next_animation_delay_ms(now),
            )
        };
        if hwnd.0.is_null() {
            return;
        }
        // SAFETY: Updating animation playback timer on owned HWND.
        unsafe {
            if playing {
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, delay, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            }
        }
    }
}
