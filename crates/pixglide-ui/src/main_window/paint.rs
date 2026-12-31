use super::*;

impl MainWindow {
    pub(super) fn update_layout(&self) {
        let mut st = self.state.borrow_mut();
        if !st.rt.valid() {
            return;
        }
        let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;
        let snap = |v: f32| (v * scale).round() / scale;

        let w = st.rt.pixel_width as f32 * 96.0 / st.rt.dpi;
        let h = st.rt.pixel_height as f32 * 96.0 / st.rt.dpi;

        let cap_h = if st.is_fullscreen {
            0.0
        } else {
            TITLEBAR_HEIGHT
        };
        st.titlebar_rect = rect_f(0.0, 0.0, w, cap_h);

        // Use the same hit rectangles for all icon buttons, including the titlebar gear.
        let mut rects = [D2D_RECT_F::default(); BTN_COUNT];
        if !st.is_fullscreen {
            let cw = 46.0;
            st.btn_cap_close = rect_f(snap(w - cw), 0.0, w, cap_h);
            st.btn_cap_max = rect_f(snap(w - cw * 2.0), 0.0, snap(w - cw), cap_h);
            st.btn_cap_min = rect_f(snap(w - cw * 3.0), 0.0, snap(w - cw * 2.0), cap_h);
            let search_w = if w >= 680.0 { 112.0 } else { 32.0 };
            let gear_size = 36.0;
            let gear_top = (cap_h - gear_size) * 0.5;
            let gear_right = snap(st.btn_cap_min.left - 12.0);
            rects[BTN_SETTINGS] = rect_f(
                snap(gear_right - gear_size),
                snap(gear_top),
                gear_right,
                snap(gear_top + gear_size),
            );
            let search_r = snap(rects[BTN_SETTINGS].left - 8.0);
            st.btn_search_rect = rect_f(
                snap((search_r - search_w).max(120.0)),
                snap(6.0),
                search_r,
                snap(cap_h - 6.0),
            );
        } else {
            st.btn_cap_close = D2D_RECT_F::default();
            st.btn_cap_max = D2D_RECT_F::default();
            st.btn_cap_min = D2D_RECT_F::default();
            st.btn_search_rect = D2D_RECT_F::default();
        }

        let info_w = if st.info_panel.is_visible() {
            InfoPanel::WIDTH
        } else {
            0.0
        };

        // Content-first full-bleed canvas beneath the custom titlebar!
        let canvas_rect = rect_f(0.0, cap_h, snap((w - info_w).max(1.0)), h);
        st.canvas_rect = canvas_rect;
        st.canvas.set_bounds(canvas_rect);

        if st.info_panel.is_visible() {
            st.info_panel
                .set_bounds(rect_f(canvas_rect.right, cap_h, w, h));
        }

        // Optional bottom Filmstrip Drawer
        let show_strip = !st.is_fullscreen
            && st.filmstrip.is_visible()
            && !st.image_list.is_empty()
            && !st.inline_editor.is_active();
        let strip_reserve = if show_strip {
            let sw = ((canvas_rect.right - canvas_rect.left) - 28.0).clamp(240.0, 960.0);
            let sl = snap(canvas_rect.left + ((canvas_rect.right - canvas_rect.left) - sw) * 0.5);
            let sb = snap(h - 12.0);
            st.filmstrip.set_bounds(rect_f(
                sl,
                snap(sb - FilmstripDrawer::HEIGHT),
                snap(sl + sw),
                sb,
            ));
            FilmstripDrawer::HEIGHT + 22.0
        } else {
            st.filmstrip.set_bounds(D2D_RECT_F::default());
            14.0
        };

        // Floating Bottom Glass Pill Bar + Edge Navigation Chevrons
        if !st.is_fullscreen && !st.inline_editor.is_active() {
            // Edge Navigation Chevrons (40x40 circular glass buttons centered on canvas edges)
            let mid_y = snap((canvas_rect.top + canvas_rect.bottom) * 0.5);
            let ch_sz = 40.0;
            rects[BTN_PREV] = rect_f(
                snap(canvas_rect.left + 16.0),
                snap(mid_y - ch_sz * 0.5),
                snap(canvas_rect.left + 16.0 + ch_sz),
                snap(mid_y + ch_sz * 0.5),
            );
            rects[BTN_NEXT] = rect_f(
                snap(canvas_rect.right - 16.0 - ch_sz),
                snap(mid_y - ch_sz * 0.5),
                snap(canvas_rect.right - 16.0),
                snap(mid_y + ch_sz * 0.5),
            );

            // Floating Glass Pill Bar: centered to the window so toggling the Info Panel
            // never shifts buttons sideways under the user's cursor (clamps smoothly on narrow windows).
            let cw = canvas_rect.right - canvas_rect.left;
            let compact = cw < 580.0;
            let btn_sz = if compact { 30.0 } else { 34.0 };
            let pill_btn_w = if compact { 46.0 } else { 54.0 };
            let gap = if compact { 3.0 } else { 4.0 };
            let sep_w = 8.0;
            let pad_x = 10.0;

            // The zoom readout sits between 11 icon buttons, leaving 11 gaps.
            let inner_w: f32 = 11.0 * (btn_sz + gap) + pill_btn_w + 2.0 * sep_w;
            let bar_w = (inner_w + pad_x * 2.0).min((cw - 16.0).max(200.0));
            let ideal_l = (w - bar_w) * 0.5;
            let max_l = (canvas_rect.right - bar_w - 12.0).max(canvas_rect.left + 8.0);
            let bar_l = snap(ideal_l.clamp(canvas_rect.left + 8.0, max_l));
            let bar_b = snap(h - strip_reserve);
            let bar_t = snap(bar_b - PILL_HEIGHT);
            st.toolbar_rect = rect_f(bar_l, bar_t, snap(bar_l + bar_w), bar_b);

            let cy = (bar_t + bar_b) * 0.5;
            let mut x = bar_l + pad_x;
            let place = |rects: &mut [D2D_RECT_F; BTN_COUNT],
                         x_cur: &mut f32,
                         id: usize,
                         bw: f32,
                         bh: f32| {
                let bx = snap(*x_cur);
                let by = snap(cy - bh * 0.5);
                rects[id] = rect_f(bx, by, snap(bx + bw), snap(by + bh));
                *x_cur += bw + gap;
            };

            place(&mut rects, &mut x, BTN_ZOOM_OUT, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_ZOOM_PILL, pill_btn_w, 32.0);
            place(&mut rects, &mut x, BTN_ZOOM_IN, btn_sz, btn_sz);
            x += sep_w;
            place(&mut rects, &mut x, BTN_ROTATE_LEFT, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_ROTATE_RIGHT, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_EDIT, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_BACKDROP, btn_sz, btn_sz);
            x += sep_w;
            place(&mut rects, &mut x, BTN_EXPLORER, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_DELETE, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_FILMSTRIP, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_INFO, btn_sz, btn_sz);
            place(&mut rects, &mut x, BTN_FULLSCREEN, btn_sz, btn_sz);
        } else {
            st.toolbar_rect = D2D_RECT_F::default();
        }
        st.tb_rects = rects;

        // Empty State layout (hero + clickable Recent Files list)
        let ecx = snap((st.canvas_rect.left + st.canvas_rect.right) * 0.5);
        let has_recents = !st.recent_paths.is_empty();
        let ecy = snap(
            (st.canvas_rect.top + st.canvas_rect.bottom) * 0.5
                - if has_recents { 68.0 } else { 20.0 },
        );
        st.empty_open_btn = rect_f(
            snap(ecx - 96.0),
            snap(ecy + 44.0),
            snap(ecx + 96.0),
            snap(ecy + 80.0),
        );
        st.recent_rects.clear();
        if has_recents {
            let list_w = 340.0_f32
                .min((st.canvas_rect.right - st.canvas_rect.left) - 48.0)
                .max(200.0);
            let mut ry = st.empty_open_btn.bottom + 54.0;
            let count = st.recent_paths.len();
            for _ in 0..count {
                st.recent_rects.push(rect_f(
                    snap(ecx - list_w * 0.5),
                    snap(ry),
                    snap(ecx + list_w * 0.5),
                    snap(ry + 34.0),
                ));
                ry += 38.0;
            }
        }
    }

    pub(super) fn paint(&self) {
        if !self.state.borrow().rt.valid() {
            self.handle_device_lost_recovery();
            return;
        }

        let need_recovery = {
            let mut st = self.state.borrow_mut();
            let pal = self.theme_mgr.palette();
            let p = &pal;
            let w = st.rt.pixel_width as f32 * 96.0 / st.rt.dpi;
            let h = st.rt.pixel_height as f32 * 96.0 / st.rt.dpi;
            let Some(dc) = st.rt.dc.clone() else {
                return;
            };

            // SAFETY: Beginning Direct2D frame on valid swap chain device context.
            unsafe {
                dc.BeginDraw();
            }

            if st.inline_editor.is_active() {
                let c_rect = st.canvas_rect;
                let MainWindowState {
                    ref mut inline_editor,
                    ref mut icons,
                    ..
                } = *st;
                inline_editor.paint(&dc, &self.rc, icons, c_rect, p);
            } else {
                st.canvas.paint(&dc, p);

                if st.current_path.is_none() && !st.canvas.has_image() {
                    Self::paint_empty_overlay(&dc, &self.rc, &mut st, p);
                }

                if st.is_loading {
                    let center = point_f(
                        (st.canvas_rect.left + st.canvas_rect.right) * 0.5,
                        (st.canvas_rect.top + st.canvas_rect.bottom) * 0.5,
                    );
                    draw_loading_spinner(&dc, &self.rc, center, st.spinner_angle, p);
                }

                if !st.is_fullscreen {
                    Self::paint_edge_chevrons(&dc, &mut st, p);
                    if st.filmstrip.is_visible() && !st.image_list.is_empty() {
                        st.filmstrip
                            .paint(&dc, &self.rc, &st.image_list, st.current_index, p);
                    }
                    Self::paint_floating_pill(&dc, &self.rc, &mut st, p);
                }
            }

            if st.toast_visible && !st.toast_text.is_empty() {
                let toast_rect = rect_f(
                    st.canvas_rect.left,
                    st.canvas_rect.top + 8.0,
                    st.canvas_rect.right,
                    st.canvas_rect.bottom - if st.is_fullscreen { 20.0 } else { 72.0 },
                );
                draw_toast_pill(&dc, &self.rc, toast_rect, &st.toast_text, p);
            }

            if st.info_panel.is_visible() {
                let MainWindowState {
                    ref mut info_panel,
                    ref mut icons,
                    ..
                } = *st;
                info_panel.paint(&dc, &self.rc, icons, p);
            }

            if !st.is_fullscreen {
                Self::paint_titlebar(&dc, &self.rc, &mut st, w, p);
            }

            if st.cmd_palette.is_open() {
                let MainWindowState {
                    ref mut cmd_palette,
                    ref mut icons,
                    ..
                } = *st;
                cmd_palette.paint(&dc, &self.rc, icons, w, h, p);
            }

            // SAFETY: Ending Direct2D draw batch.
            let end_res = unsafe { dc.EndDraw(None, None) };
            if let Err(e) = end_res {
                e.code() == D2DERR_RECREATE_TARGET
            } else {
                let use_vsync = st.zoom_timer_active || st.is_loading;
                let hr = self.rc.present(&st.rt, use_vsync);
                hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET
            }
        };

        if need_recovery {
            self.handle_device_lost_recovery();
        }
    }

    pub(super) fn paint_titlebar(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        rc: &RenderContext,
        st: &mut MainWindowState,
        w: f32,
        p: &ThemePalette,
    ) {
        let r = st.titlebar_rect;
        fill_rect(dc, r, p.surface_toolbar);
        fill_rect(
            dc,
            rect_f(0.0, r.bottom - 1.0, w, r.bottom),
            p.border_hairline,
        );

        // App icon (embedded pixglide.png) + Filename + Tabular Counter + Resolution badge
        let icon_rect = snap_rect_px(dc, rect_f(12.0, 10.0, 30.0, 28.0));
        if let Some(app_icon) = rc.app_icon_bitmap(dc) {
            draw_bitmap(
                dc,
                &app_icon,
                icon_rect,
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            );
        }
        let mut x = 38.0;
        let max_left = (st.btn_search_rect.left - 12.0).max(x + 40.0);

        let title_str = st
            .current_path
            .as_ref()
            .and_then(|cp| cp.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| {
                if st.canvas.has_image() {
                    Some("Clipboard Image".to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "PixGlide".to_string());

        let title_w = measure_text_width(rc, &title_str, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)
            .min((max_left - x).max(40.0));
        if let (Some(fmt), Some(pb)) = (
            rc.create_ellipsis_text_format(
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            make_brush(dc, p.text_primary),
        ) {
            draw_text(
                dc,
                &title_str,
                &fmt,
                rect_f(x, r.top, (x + title_w + 6.0).min(max_left), r.bottom),
                &pb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        x += title_w + 14.0;

        let total = st.image_list.len() as i32;
        if total > 0 && st.current_index >= 0 && x + 64.0 < max_left {
            let counter = format!("{} / {}", st.current_index + 1, total);
            let cw = measure_text_width(rc, &counter, 11.0, DWRITE_FONT_WEIGHT_NORMAL) + 14.0;
            draw_badge_chip(
                dc,
                rc,
                rect_f(x, 9.0, (x + cw).min(max_left), 29.0),
                &counter,
                p,
                false,
            );
            x += cw + 10.0;
        }

        if let Some(m) = &st.current_meta
            && x + 120.0 < max_left
        {
            let meta_s = format!(
                "{}  ·  {} × {}  ·  {}",
                m.image_format,
                m.width,
                m.height,
                format_file_size(m.file_size)
            );
            if let (Some(fmt), Some(sb)) = (
                rc.create_ellipsis_text_format(
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                make_brush(dc, p.text_secondary),
            ) {
                draw_tabular_text(
                    dc,
                    rc,
                    &meta_s,
                    &fmt,
                    rect_f(x, r.top, max_left, r.bottom),
                    &sb,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }

        // Command Palette Search pill (`Ctrl+K`)
        let sr = st.btn_search_rect;
        if sr.right - sr.left >= 24.0 {
            let sbg = if st.hovered_search {
                p.surface_hover
            } else {
                p.surface_card
            };
            let sbd = if st.hovered_search {
                p.border_strong
            } else {
                p.border_subtle
            };
            let sfg = if st.hovered_search {
                p.text_primary
            } else {
                p.text_secondary
            };
            fill_rounded(dc, sr, 6.0, sbg);
            stroke_rounded(dc, sr, 6.0, sbd, 1.0);
            let sy = (sr.top + sr.bottom) * 0.5 - 7.0;
            st.icons.draw_icon(
                dc,
                IconId::Search,
                rect_f(sr.left + 8.0, sy, sr.left + 22.0, sy + 14.0),
                sfg,
            );
            if sr.right - sr.left >= 80.0
                && let (Some(fmt), Some(sb)) = (
                    rc.create_text_format(
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    ),
                    make_brush(dc, sfg),
                )
            {
                draw_text(
                    dc,
                    "Ctrl+K",
                    &fmt,
                    rect_f(sr.left + 28.0, sr.top, sr.right - 6.0, sr.bottom),
                    &sb,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }

        draw_icon_button(
            dc,
            &mut st.icons,
            st.tb_rects[BTN_SETTINGS],
            IconId::Settings,
            16.0,
            &WidgetState {
                hovered: st.hovered_tb == BTN_SETTINGS as i32,
                pressed: st.pressed_tb == BTN_SETTINGS as i32,
                ..Default::default()
            },
            p,
            false,
            false,
        );

        // Native Windows 11 Caption Buttons (Minimize, Maximize/Restore, Close)
        let is_max = !st.hwnd.0.is_null() && unsafe { IsZoomed(st.hwnd) }.as_bool();
        let draw_cap = |rect: D2D_RECT_F, id: i32, is_close: bool| {
            let hov = st.hovered_cap == id;
            let prs = st.pressed_cap == id;
            let bg = if is_close {
                if prs {
                    p.danger_hover
                } else if hov {
                    p.danger
                } else {
                    D2D1_COLOR_F::default()
                }
            } else if prs {
                p.surface_pressed
            } else if hov {
                p.surface_hover
            } else {
                D2D1_COLOR_F::default()
            };
            fill_rect(dc, rect, bg);
            let fg = if (is_close && (hov || prs)) || p.is_dark {
                rgb_f(0xFF, 0xFF, 0xFF)
            } else {
                rgb_f(0x00, 0x00, 0x00)
            };
            let glyph = match id {
                0 => CaptionGlyph::Minimize,
                1 if is_max => CaptionGlyph::Restore,
                1 => CaptionGlyph::Maximize,
                _ => CaptionGlyph::Close,
            };
            draw_caption_glyph(dc, rect, glyph, fg);
        };
        draw_cap(st.btn_cap_min, 0, false);
        draw_cap(st.btn_cap_max, 1, false);
        draw_cap(st.btn_cap_close, 2, true);
    }

    pub(super) fn paint_edge_chevrons(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        st: &mut MainWindowState,
        p: &ThemePalette,
    ) {
        if st.image_list.len() <= 1 || !st.canvas.has_image() {
            return;
        }
        let near_left = st.mouse_x >= st.canvas_rect.left
            && st.mouse_x <= st.canvas_rect.left + 130.0
            && st.mouse_y >= st.canvas_rect.top
            && st.mouse_y <= st.canvas_rect.bottom;
        let near_right = st.mouse_x >= st.canvas_rect.right - 130.0
            && st.mouse_x <= st.canvas_rect.right
            && st.mouse_y >= st.canvas_rect.top
            && st.mouse_y <= st.canvas_rect.bottom;

        for (id, icon, hot) in [
            (
                BTN_PREV,
                IconId::Prev,
                near_left || st.hovered_tb == BTN_PREV as i32,
            ),
            (
                BTN_NEXT,
                IconId::Next,
                near_right || st.hovered_tb == BTN_NEXT as i32,
            ),
        ] {
            let r = st.tb_rects[id];
            let opacity = if st.hovered_tb == id as i32 || st.pressed_tb == id as i32 {
                1.0
            } else if hot {
                0.90
            } else {
                0.32
            };
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let mut fill = if st.pressed_tb == id as i32 {
                p.control_pressed
            } else if st.hovered_tb == id as i32 {
                p.control_hover
            } else {
                p.surface_glass
            };
            fill.a *= opacity;
            fill_circle(dc, cx, cy, 20.0, fill);
            let mut bd = p.border_hairline;
            bd.a *= opacity;
            stroke_circle(dc, cx, cy, 20.0, bd, 1.0);
            let mut ic = p.icon_toolbar;
            ic.a *= opacity.max(0.35);
            st.icons
                .draw_icon(dc, icon, rect_f(cx - 8.5, cy - 8.5, cx + 8.5, cy + 8.5), ic);
        }
    }

    pub(super) fn paint_empty_overlay(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        rc: &RenderContext,
        st: &mut MainWindowState,
        p: &ThemePalette,
    ) {
        let cx = (st.canvas_rect.left + st.canvas_rect.right) * 0.5;
        let cy = st.empty_open_btn.top - 44.0;

        st.icons.draw_icon(
            dc,
            IconId::ImagePlaceholder,
            rect_f(cx - 24.0, cy - 68.0, cx + 24.0, cy - 20.0),
            p.text_secondary,
        );

        let pri_b = make_brush(dc, p.text_primary);
        let sec_b = make_brush(dc, p.text_secondary);
        if let (Some(t_fmt), Some(pb)) = (
            rc.create_text_format(
                20.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            &pri_b,
        ) {
            draw_text(
                dc,
                "Open or drop an image",
                &t_fmt,
                rect_f(cx - 220.0, cy - 14.0, cx + 220.0, cy + 16.0),
                pb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        if let (Some(h_fmt), Some(sb)) = (
            rc.create_text_format(
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            &sec_b,
        ) {
            draw_text(
                dc,
                "Ctrl+O Open   ·   Ctrl+V Paste   ·   Ctrl+K Command Palette",
                &h_fmt,
                rect_f(cx - 260.0, cy + 16.0, cx + 260.0, cy + 38.0),
                sb,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        draw_button(
            dc,
            rc,
            st.empty_open_btn,
            "Open Image",
            ButtonVariant::Primary,
            &WidgetState {
                hovered: st.hovered_empty_btn,
                ..Default::default()
            },
            p,
        );

        // Recent Files quick-open list
        if !st.recent_paths.is_empty() && !st.recent_rects.is_empty() {
            let hdr_y = st.recent_rects[0].top - 22.0;
            if let (Some(rf), Some(sb)) = (
                rc.create_text_format(
                    11.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                &sec_b,
            ) {
                draw_text(
                    dc,
                    "RECENT FILES",
                    &rf,
                    rect_f(
                        st.recent_rects[0].left + 6.0,
                        hdr_y,
                        st.recent_rects[0].right,
                        hdr_y + 18.0,
                    ),
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let row_fmt = rc.create_ellipsis_text_format(
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            );
            for (idx, (rp, rr)) in st
                .recent_paths
                .iter()
                .zip(st.recent_rects.iter())
                .enumerate()
            {
                let hov = st.hovered_recent == idx as i32;
                fill_rounded(
                    dc,
                    *rr,
                    7.0,
                    if hov { p.surface_hover } else { p.surface_card },
                );
                stroke_rounded(
                    dc,
                    *rr,
                    7.0,
                    if hov {
                        p.border_strong
                    } else {
                        p.border_subtle
                    },
                    1.0,
                );
                let iy = (rr.top + rr.bottom) * 0.5 - 7.0;
                st.icons.draw_icon(
                    dc,
                    IconId::ImagePlaceholder,
                    rect_f(rr.left + 10.0, iy, rr.left + 24.0, iy + 14.0),
                    if hov { p.accent } else { p.text_secondary },
                );
                let fname = rp
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| rp.to_string_lossy().into_owned());
                if let (Some(fmt), Some(pb)) = (&row_fmt, &pri_b) {
                    draw_text(
                        dc,
                        &fname,
                        fmt,
                        rect_f(rr.left + 32.0, rr.top, rr.right - 10.0, rr.bottom),
                        pb,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }
    }

    pub(super) fn paint_floating_pill(
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5,
        rc: &RenderContext,
        st: &mut MainWindowState,
        p: &ThemePalette,
    ) {
        let has_img = st.canvas.has_image();
        let in_pill = |id: i32| id >= 2 && id != BTN_SETTINGS as i32;
        let near_pill = !has_img
            || in_pill(st.hovered_tb)
            || in_pill(st.pressed_tb)
            || (st.mouse_y >= st.toolbar_rect.top - 42.0
                && st.mouse_y <= st.toolbar_rect.bottom + 24.0);
        let pill_opacity = if near_pill { 1.0 } else { 0.86 };
        draw_glass_pill(dc, rc, st.toolbar_rect, PILL_HEIGHT * 0.5, p, pill_opacity);

        let scale = (if st.rt.dpi > 0.0 { st.rt.dpi } else { 96.0 }) / 96.0;
        let px1 = 1.0 / scale;
        let snap = |v: f32| (v * scale).round() / scale;

        for (left_btn, right_btn) in [(BTN_ZOOM_IN, BTN_ROTATE_LEFT), (BTN_BACKDROP, BTN_EXPLORER)]
        {
            let sx = snap((st.tb_rects[left_btn].right + st.tb_rects[right_btn].left) * 0.5);
            fill_rect(
                dc,
                rect_f(
                    sx,
                    snap(st.toolbar_rect.top + 11.0),
                    sx + px1,
                    snap(st.toolbar_rect.bottom - 11.0),
                ),
                p.border_hairline,
            );
        }

        let enabled: [bool; BTN_COUNT] =
            std::array::from_fn(|id| Self::is_toolbar_btn_enabled_state(st, id));
        let hovered_tb = st.hovered_tb;
        let pressed_tb = st.pressed_tb;
        let rects = st.tb_rects;
        let pct = ((st.canvas.camera().zoom_factor() * 100.0).round() as i32).max(1);
        let info_vis = st.info_panel.is_visible();
        let strip_vis = st.filmstrip.is_visible();
        let bd_custom = st.canvas.backdrop() != CanvasBackdrop::Auto;

        let draw_ic = |icons: &mut IconRenderer,
                       id: usize,
                       ic: IconId,
                       danger: bool,
                       checked: bool,
                       accent_chk: bool| {
            let ws = WidgetState {
                hovered: hovered_tb == id as i32,
                pressed: pressed_tb == id as i32,
                disabled: !enabled[id],
                checked,
                focused: false,
            };
            draw_icon_button(dc, icons, rects[id], ic, 16.0, &ws, p, danger, accent_chk);
        };

        draw_ic(
            &mut st.icons,
            BTN_ZOOM_OUT,
            IconId::ZoomOut,
            false,
            false,
            false,
        );
        let ztxt = format!("{pct}%");
        draw_button(
            dc,
            rc,
            rects[BTN_ZOOM_PILL],
            &ztxt,
            ButtonVariant::ZoomPill,
            &WidgetState {
                hovered: hovered_tb == BTN_ZOOM_PILL as i32,
                pressed: pressed_tb == BTN_ZOOM_PILL as i32,
                disabled: !has_img,
                ..Default::default()
            },
            p,
        );
        draw_ic(
            &mut st.icons,
            BTN_ZOOM_IN,
            IconId::ZoomIn,
            false,
            false,
            false,
        );
        draw_ic(
            &mut st.icons,
            BTN_ROTATE_LEFT,
            IconId::RotateLeft,
            false,
            false,
            false,
        );
        draw_ic(
            &mut st.icons,
            BTN_ROTATE_RIGHT,
            IconId::RotateRight,
            false,
            false,
            false,
        );
        draw_ic(&mut st.icons, BTN_EDIT, IconId::Edit, false, false, false);
        draw_ic(
            &mut st.icons,
            BTN_BACKDROP,
            IconId::Backdrop,
            false,
            bd_custom,
            true,
        );
        draw_ic(
            &mut st.icons,
            BTN_EXPLORER,
            IconId::Explorer,
            false,
            false,
            false,
        );
        draw_ic(
            &mut st.icons,
            BTN_DELETE,
            IconId::Delete,
            true,
            false,
            false,
        );
        draw_ic(
            &mut st.icons,
            BTN_FILMSTRIP,
            IconId::Filmstrip,
            false,
            strip_vis,
            true,
        );
        draw_ic(&mut st.icons, BTN_INFO, IconId::Info, false, info_vis, true);
        draw_ic(
            &mut st.icons,
            BTN_FULLSCREEN,
            IconId::Fullscreen,
            false,
            false,
            true,
        );
    }
}
