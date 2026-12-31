use pixglide_core::{ImageBuffer, ImageMetadata, format_file_size};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, ID2D1Brush, ID2D1DeviceContext5, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
    IDWriteTextLayout,
};
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Time::FileTimeToSystemTime;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};
use windows::core::{BOOL, PCWSTR};

use crate::icons::{IconId, IconRenderer};
use crate::render_context::RenderContext;
use crate::theme::ThemePalette;
use crate::widgets::{
    WidgetState, draw_badge_chip, draw_icon_button, draw_line, draw_scrollbar_v, draw_text,
    fill_rect, fill_rounded, make_brush, measure_text_width, point_f, rect_contains, rect_f,
    stroke_rounded, with_clip,
};

const HIST_BINS: usize = 64;

#[derive(Debug, Clone)]
pub struct HistogramData {
    pub r: [f32; HIST_BINS],
    pub g: [f32; HIST_BINS],
    pub b: [f32; HIST_BINS],
    pub luma: [f32; HIST_BINS],
    pub valid: bool,
}

impl Default for HistogramData {
    fn default() -> Self {
        Self {
            r: [0.0; HIST_BINS],
            g: [0.0; HIST_BINS],
            b: [0.0; HIST_BINS],
            luma: [0.0; HIST_BINS],
            valid: false,
        }
    }
}

impl HistogramData {
    pub fn from_buffer(buf: &ImageBuffer) -> Self {
        let mut out = Self::default();
        if buf.is_empty() {
            return out;
        }
        let total_pixels = (buf.width as usize).saturating_mul(buf.height as usize);
        if total_pixels == 0 {
            return out;
        }
        // Sample up to ~65,536 pixels evenly so even 50 MP images compute in <1ms.
        let step = (total_pixels / 65_536).max(1);
        let mut rc = [0u32; HIST_BINS];
        let mut gc = [0u32; HIST_BINS];
        let mut bc = [0u32; HIST_BINS];
        let mut lc = [0u32; HIST_BINS];

        let w = buf.width as usize;
        let mut idx = 0usize;
        while idx < total_pixels {
            let y = idx / w;
            let x = idx % w;
            let off = y * buf.stride + x * 4;
            if off + 3 >= buf.pixels.len() {
                break;
            }
            let b = buf.pixels[off];
            let g = buf.pixels[off + 1];
            let r = buf.pixels[off + 2];
            let luma = ((r as u32 * 54 + g as u32 * 183 + b as u32 * 19) >> 8) as u8;
            rc[(r >> 2) as usize] += 1;
            gc[(g >> 2) as usize] += 1;
            bc[(b >> 2) as usize] += 1;
            lc[(luma >> 2) as usize] += 1;
            idx += step;
        }

        // Ignore extreme 0 and 63 clipping spikes slightly when normalizing so midtones stay readable.
        let mut peak = 1u32;
        for i in 1..(HIST_BINS - 1) {
            peak = peak.max(rc[i]).max(gc[i]).max(bc[i]).max(lc[i]);
        }
        if peak <= 1 {
            for i in 0..HIST_BINS {
                peak = peak.max(rc[i]).max(gc[i]).max(bc[i]).max(lc[i]);
            }
        }
        let inv = 1.0 / (peak as f32).max(1.0);
        for i in 0..HIST_BINS {
            out.r[i] = (rc[i] as f32 * inv).min(1.0);
            out.g[i] = (gc[i] as f32 * inv).min(1.0);
            out.b[i] = (bc[i] as f32 * inv).min(1.0);
            out.luma[i] = (lc[i] as f32 * inv).min(1.0);
        }
        out.valid = true;
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Badges,
    Histogram,
    Section,
    Divider,
    KeyValue,
    Empty,
}

struct LayoutRow {
    kind: RowKind,
    key: String,
    value: String,
    value_u16: Vec<u16>,
    top: f32,
    height: f32,
    val_top: f32,
    val_layout: Option<IDWriteTextLayout>,
}

/// Fixed 284px right-hand collapsible Image Properties & EXIF metadata panel.
/// Supports lazy rebuild when hidden, smooth vertical scrolling, and mouse text selection for Ctrl+C.
pub struct InfoPanel {
    visible: bool,
    dirty: bool,
    bounds: D2D_RECT_F,
    header_rect: D2D_RECT_F,
    close_btn_rect: D2D_RECT_F,
    scroll_rect: D2D_RECT_F,
    thumb_rect: D2D_RECT_F,

    metadata: Option<ImageMetadata>,
    histogram: HistogramData,
    badges: Vec<(String, f32)>,
    rows: Vec<LayoutRow>,
    content_height: f32,
    scroll_y: f32,

    close_hovered: bool,
    close_pressed: bool,
    scroll_hovered: bool,
    dragging_thumb: bool,
    thumb_drag_offset: f32,

    hovered_row: i32,
    hovered_copy_btn: bool,
    copied_row: i32,
    copied_until_ms: u64,
    pending_copy_text: Option<String>,

    sel_row: i32,
    sel_anchor: u32,
    sel_caret: u32,
    selecting_text: bool,
}

impl Default for InfoPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl InfoPanel {
    pub const WIDTH: f32 = 284.0;

    pub fn new() -> Self {
        Self {
            visible: false,
            dirty: true,
            bounds: D2D_RECT_F::default(),
            header_rect: D2D_RECT_F::default(),
            close_btn_rect: D2D_RECT_F::default(),
            scroll_rect: D2D_RECT_F::default(),
            thumb_rect: D2D_RECT_F::default(),
            metadata: None,
            histogram: HistogramData::default(),
            badges: Vec::new(),
            rows: Vec::new(),
            content_height: 0.0,
            scroll_y: 0.0,
            close_hovered: false,
            close_pressed: false,
            scroll_hovered: false,
            dragging_thumb: false,
            thumb_drag_offset: 0.0,
            hovered_row: -1,
            hovered_copy_btn: false,
            copied_row: -1,
            copied_until_ms: 0,
            pending_copy_text: None,
            sel_row: -1,
            sel_anchor: 0,
            sel_caret: 0,
            selecting_text: false,
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !self.visible {
            self.close_hovered = false;
            self.close_pressed = false;
            self.dragging_thumb = false;
            self.scroll_hovered = false;
            self.hovered_row = -1;
            self.hovered_copy_btn = false;
            self.clear_selection();
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_bounds(&mut self, rect: D2D_RECT_F) {
        if ((self.bounds.right - self.bounds.left) - (rect.right - rect.left)).abs() > 0.5 {
            self.dirty = true;
        }
        self.bounds = rect;
        self.header_rect = rect_f(rect.left + 1.0, rect.top, rect.right, rect.top + 56.0);
        self.close_btn_rect = rect_f(
            rect.right - 10.0 - 32.0,
            rect.top + 12.0,
            rect.right - 10.0,
            rect.top + 44.0,
        );
        self.scroll_rect = rect_f(
            rect.left + 1.0,
            self.header_rect.bottom + 1.0,
            rect.right,
            rect.bottom,
        );
        self.clamp_scroll();
    }

    pub fn bounds(&self) -> D2D_RECT_F {
        self.bounds
    }

    pub fn set_metadata(&mut self, meta: Option<ImageMetadata>) {
        if meta.is_none() {
            self.histogram = HistogramData::default();
            self.badges.clear();
        }
        self.metadata = meta;
        self.rows.clear();
        self.content_height = 0.0;
        self.dirty = true;
        self.scroll_y = 0.0;
        self.hovered_row = -1;
        self.hovered_copy_btn = false;
        self.copied_row = -1;
        self.copied_until_ms = 0;
        self.clear_selection();
    }

    pub fn has_histogram(&self) -> bool {
        self.histogram.valid
    }

    pub fn clear_copied_indicator(&mut self) -> bool {
        if self.copied_row != -1 {
            self.copied_row = -1;
            self.copied_until_ms = 0;
            true
        } else {
            false
        }
    }

    pub fn set_histogram_from_buffer(&mut self, buf: &ImageBuffer) {
        self.histogram = HistogramData::from_buffer(buf);
        self.dirty = true;
    }

    pub fn take_pending_copy(&mut self) -> Option<String> {
        self.pending_copy_text.take()
    }

    fn copy_btn_rect_for_row(&self, row: &LayoutRow) -> D2D_RECT_F {
        let ry = self.scroll_rect.top + row.top - self.scroll_y;
        let right = self.scroll_rect.right - 14.0;
        rect_f(right - 22.0, ry - 2.0, right, ry + 20.0)
    }

    pub fn clear_selection(&mut self) {
        self.sel_row = -1;
        self.sel_anchor = 0;
        self.sel_caret = 0;
        self.selecting_text = false;
    }

    fn clamp_scroll(&mut self) {
        let vp_h = (self.scroll_rect.bottom - self.scroll_rect.top).max(1.0);
        let max_scroll = (self.content_height - vp_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn rebuild_layout(&mut self, rc: &RenderContext) {
        self.dirty = false;
        self.rows.clear();

        let text_w = ((self.scroll_rect.right - self.scroll_rect.left) - 32.0).max(80.0);
        let mut y = 12.0_f32;

        let val_fmt = rc.create_wrapping_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            DWRITE_WORD_WRAPPING_EMERGENCY_BREAK,
        );

        let Some(meta) = self.metadata.as_ref() else {
            self.rows.push(LayoutRow {
                kind: RowKind::Empty,
                key: String::new(),
                value: "No image loaded.".to_string(),
                value_u16: Vec::new(),
                top: y,
                height: 24.0,
                val_top: y,
                val_layout: None,
            });
            self.content_height = y + 36.0;
            self.clamp_scroll();
            return;
        };

        let mut rows = Vec::new();

        // Compact summary badges (`[FORMAT]`, `[W × H]`, `[SIZE]`, `[COLOR]`) with cached widths
        self.badges.clear();
        let mut push_badge = |label: String| {
            let cw = measure_text_width(rc, &label, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0;
            self.badges.push((label, cw));
        };
        if !meta.image_format.is_empty() {
            push_badge(meta.image_format.to_ascii_uppercase());
        }
        if meta.width > 0 && meta.height > 0 {
            push_badge(format!("{} × {}", meta.width, meta.height));
        }
        if meta.file_size > 0 {
            push_badge(format_file_size(meta.file_size));
        }
        if !meta.color_mode.is_empty() {
            push_badge(meta.color_mode.clone());
        }
        if !self.badges.is_empty() {
            // Estimate wrapped chip rows height using cached widths
            let mut bx = 0.0_f32;
            let mut chip_rows = 1usize;
            for &(_, cw) in &self.badges {
                if bx > 0.0 && bx + cw > text_w {
                    chip_rows += 1;
                    bx = 0.0;
                }
                bx += cw + 6.0;
            }
            let bh = (chip_rows as f32) * 26.0 + 4.0;
            rows.push(LayoutRow {
                kind: RowKind::Badges,
                key: String::new(),
                value: String::new(),
                value_u16: Vec::new(),
                top: y,
                height: bh,
                val_top: y,
                val_layout: None,
            });
            y += bh + 8.0;
        }

        // Real-time RGB + Luminance Histogram card
        if self.histogram.valid {
            rows.push(LayoutRow {
                kind: RowKind::Histogram,
                key: String::new(),
                value: String::new(),
                value_u16: Vec::new(),
                top: y,
                height: 78.0,
                val_top: y,
                val_layout: None,
            });
            y += 88.0;
        }

        let add_section = |rows: &mut Vec<LayoutRow>, title: &str, y_cur: &mut f32| {
            let top = *y_cur + 6.0;
            let height = 20.0;
            *y_cur = top + height + 6.0;
            rows.push(LayoutRow {
                kind: RowKind::Section,
                key: title.to_string(),
                value: String::new(),
                value_u16: Vec::new(),
                top,
                height,
                val_top: top,
                val_layout: None,
            });
        };

        let add_kv = |rows: &mut Vec<LayoutRow>, k: String, v: String, y_cur: &mut f32| {
            let top = *y_cur;
            let val_top = top + 17.0;
            let value_u16: Vec<u16> = v.encode_utf16().collect();
            let val_layout = val_fmt
                .as_ref()
                .and_then(|fmt| rc.create_text_layout(&value_u16, fmt, text_w, 400.0));
            let mut vh = 18.0_f32;
            if let Some(layout) = &val_layout {
                let mut tm = DWRITE_TEXT_METRICS::default();
                // SAFETY: Reading metrics from a valid `IDWriteTextLayout`.
                if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
                    vh = tm.height.max(18.0);
                }
            }
            let height = 17.0 + vh + 10.0;
            *y_cur += height;
            rows.push(LayoutRow {
                kind: RowKind::KeyValue,
                key: k,
                value: v,
                value_u16,
                top,
                height,
                val_top,
                val_layout,
            });
        };

        add_section(&mut rows, "FILE DETAILS", &mut y);
        add_kv(
            &mut rows,
            "File Name".to_string(),
            meta.file_name.clone(),
            &mut y,
        );
        let parent_dir = meta
            .file_path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        add_kv(&mut rows, "Path".to_string(), parent_dir, &mut y);
        add_kv(
            &mut rows,
            "File Size".to_string(),
            format!(
                "{} ({} bytes)",
                format_file_size(meta.file_size),
                format_with_commas(meta.file_size)
            ),
            &mut y,
        );
        add_kv(
            &mut rows,
            "Dimensions".to_string(),
            format!("{} \u{00D7} {} px", meta.width, meta.height),
            &mut y,
        );
        let fmt_s = if meta.is_animated {
            format!("{} (Animated)", meta.image_format)
        } else {
            meta.image_format.clone()
        };
        add_kv(&mut rows, "Format".to_string(), fmt_s, &mut y);
        add_kv(
            &mut rows,
            "Color Mode".to_string(),
            meta.color_mode.clone(),
            &mut y,
        );
        add_kv(
            &mut rows,
            "Modified Date".to_string(),
            format_timestamp(meta.modified_timestamp),
            &mut y,
        );

        rows.push(LayoutRow {
            kind: RowKind::Divider,
            key: String::new(),
            value: String::new(),
            value_u16: Vec::new(),
            top: y + 2.0,
            height: 1.0,
            val_top: y + 2.0,
            val_layout: None,
        });
        y += 12.0;

        add_section(&mut rows, "EXIF METADATA", &mut y);
        if meta.exif_info.is_empty() {
            rows.push(LayoutRow {
                kind: RowKind::Empty,
                key: String::new(),
                value: "No EXIF metadata available.".to_string(),
                value_u16: Vec::new(),
                top: y,
                height: 24.0,
                val_top: y,
                val_layout: None,
            });
            y += 28.0;
        } else {
            for kv in &meta.exif_info {
                add_kv(&mut rows, kv.key.clone(), kv.value.clone(), &mut y);
            }
        }

        self.rows = rows;
        self.content_height = y + 16.0;
        self.clamp_scroll();
    }

    pub fn paint(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        icons: &mut IconRenderer,
        p: &ThemePalette,
    ) {
        if !self.visible {
            return;
        }
        if self.dirty {
            self.rebuild_layout(rc);
        }

        let (Some(pri_b), Some(sec_b)) = (
            make_brush(dc, p.text_primary),
            make_brush(dc, p.text_secondary),
        ) else {
            return;
        };

        let mut dpi_x = 96.0_f32;
        let mut dpi_y = 96.0_f32;
        // SAFETY: Querying DPI from valid Direct2D device context.
        unsafe {
            dc.GetDpi(&mut dpi_x, &mut dpi_y);
        }
        let sx = (dpi_x / 96.0).max(1.0);
        let sy = (dpi_y / 96.0).max(1.0);
        let px_x = 1.0 / sx;
        let px_y = 1.0 / sy;
        let snap_x = |v: f32| (v * sx).round() / sx;
        let snap_y = |v: f32| (v * sy).round() / sy;

        let lx = snap_x(self.bounds.left);
        fill_rect(dc, self.bounds, p.surface_toolbar);
        fill_rect(
            dc,
            rect_f(lx, self.bounds.top, lx + px_x, self.bounds.bottom),
            p.border_subtle,
        );

        // Header
        if let Some(title_fmt) = rc.create_text_format(
            16.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) {
            let tr = rect_f(
                snap_x(self.header_rect.left + 16.0),
                snap_y(self.header_rect.top),
                snap_x(self.close_btn_rect.left - 8.0),
                snap_y(self.header_rect.bottom),
            );
            draw_text(
                dc,
                "Image Properties",
                &title_fmt,
                tr,
                &pri_b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        let close_st = WidgetState {
            hovered: self.close_hovered,
            pressed: self.close_pressed,
            ..Default::default()
        };
        draw_icon_button(
            dc,
            icons,
            self.close_btn_rect,
            IconId::Close,
            16.0,
            &close_st,
            p,
            false,
            false,
        );

        let hy = snap_y(self.header_rect.bottom);
        fill_rect(
            dc,
            rect_f(lx + px_x, hy, self.bounds.right, hy + px_y),
            p.border_subtle,
        );
        with_clip(dc, self.scroll_rect, || {
            let sec_fmt = rc.create_text_format(
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            );
            let key_fmt = rc.create_text_format(
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            );
            let empty_fmt = rc.create_text_format(
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            );

            let content_left = snap_x(self.scroll_rect.left + 16.0);
            let content_right = snap_x(self.scroll_rect.right - 16.0);
            let pri_base_brush: ID2D1Brush = pri_b.clone().into();

            for (idx, r) in self.rows.iter().enumerate() {
                let i = idx as i32;
                let ry = snap_y(self.scroll_rect.top + r.top - self.scroll_y);
                if ry + r.height < self.scroll_rect.top || ry > self.scroll_rect.bottom {
                    continue;
                }

                match r.kind {
                    RowKind::Badges => {
                        let mut bx = content_left;
                        let mut by = ry;
                        for (bi, (badge, cw)) in self.badges.iter().enumerate() {
                            if bx > content_left && bx + *cw > content_right {
                                bx = content_left;
                                by += 26.0;
                            }
                            draw_badge_chip(
                                dc,
                                rc,
                                rect_f(bx, by, (bx + *cw).min(content_right), by + 22.0),
                                badge,
                                p,
                                bi == 0,
                            );
                            bx += *cw + 6.0;
                        }
                    }
                    RowKind::Histogram => {
                        let card = rect_f(content_left, ry, content_right, ry + r.height);
                        fill_rounded(dc, card, 8.0, p.surface_card);
                        stroke_rounded(dc, card, 8.0, p.border_subtle, 1.0);
                        let inner = rect_f(
                            card.left + 8.0,
                            card.top + 8.0,
                            card.right - 8.0,
                            card.bottom - 8.0,
                        );
                        let iw = (inner.right - inner.left).max(1.0);
                        let ih = (inner.bottom - inner.top).max(1.0);
                        // Subtle quartile vertical lines
                        for q in 1..=3 {
                            let gx = inner.left + iw * (q as f32 / 4.0);
                            draw_line(
                                dc,
                                point_f(gx, inner.top),
                                point_f(gx, inner.bottom),
                                p.border_hairline,
                                1.0,
                            );
                        }
                        let bar_w = iw / (HIST_BINS as f32);
                        let rb = make_brush(
                            dc,
                            D2D1_COLOR_F {
                                r: 0.94,
                                g: 0.34,
                                b: 0.36,
                                a: 0.42,
                            },
                        );
                        let gb = make_brush(
                            dc,
                            D2D1_COLOR_F {
                                r: 0.28,
                                g: 0.82,
                                b: 0.48,
                                a: 0.42,
                            },
                        );
                        let bb = make_brush(
                            dc,
                            D2D1_COLOR_F {
                                r: 0.32,
                                g: 0.62,
                                b: 0.98,
                                a: 0.46,
                            },
                        );
                        let lb = make_brush(
                            dc,
                            if p.is_dark {
                                D2D1_COLOR_F {
                                    r: 0.95,
                                    g: 0.95,
                                    b: 0.97,
                                    a: 0.30,
                                }
                            } else {
                                D2D1_COLOR_F {
                                    r: 0.15,
                                    g: 0.16,
                                    b: 0.20,
                                    a: 0.22,
                                }
                            },
                        );
                        // SAFETY: Drawing translucent RGB + Luminance histogram bars.
                        unsafe {
                            for bin in 0..HIST_BINS {
                                let x0 = inner.left + (bin as f32) * bar_w;
                                let x1 = (x0 + bar_w.max(1.0)).min(inner.right);
                                if let Some(b) = &rb {
                                    let bh = self.histogram.r[bin] * ih;
                                    if bh > 0.5 {
                                        dc.FillRectangle(
                                            &rect_f(x0, inner.bottom - bh, x1, inner.bottom),
                                            b,
                                        );
                                    }
                                }
                                if let Some(b) = &gb {
                                    let bh = self.histogram.g[bin] * ih;
                                    if bh > 0.5 {
                                        dc.FillRectangle(
                                            &rect_f(x0, inner.bottom - bh, x1, inner.bottom),
                                            b,
                                        );
                                    }
                                }
                                if let Some(b) = &bb {
                                    let bh = self.histogram.b[bin] * ih;
                                    if bh > 0.5 {
                                        dc.FillRectangle(
                                            &rect_f(x0, inner.bottom - bh, x1, inner.bottom),
                                            b,
                                        );
                                    }
                                }
                                if let Some(b) = &lb {
                                    let bh = self.histogram.luma[bin] * ih;
                                    if bh > 0.5 {
                                        dc.FillRectangle(
                                            &rect_f(x0, inner.bottom - bh, x1, inner.bottom),
                                            b,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    RowKind::Section => {
                        if let Some(fmt) = &sec_fmt {
                            draw_text(
                                dc,
                                &r.key,
                                fmt,
                                rect_f(content_left, ry, content_right, ry + r.height),
                                &sec_b,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                    }
                    RowKind::Divider => {
                        fill_rect(
                            dc,
                            rect_f(content_left, ry, content_right, ry + px_y),
                            p.border_subtle,
                        );
                    }
                    RowKind::Empty => {
                        if let Some(fmt) = &empty_fmt {
                            draw_text(
                                dc,
                                &r.value,
                                fmt,
                                rect_f(content_left, ry, content_right, ry + r.height),
                                &sec_b,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                    }
                    RowKind::KeyValue => {
                        // SAFETY: Querying monotonic tick for 1-click copy checkmark feedback.
                        let now_ms = unsafe { GetTickCount64() };
                        let show_copied = i == self.copied_row && now_ms < self.copied_until_ms;
                        let show_copy_btn =
                            (i == self.hovered_row || show_copied) && !r.value.is_empty();
                        let key_right = if show_copy_btn {
                            content_right - 26.0
                        } else {
                            content_right
                        };
                        if let Some(fmt) = &key_fmt {
                            draw_text(
                                dc,
                                &r.key,
                                fmt,
                                rect_f(content_left, ry, key_right, ry + 17.0),
                                &sec_b,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                        if show_copy_btn {
                            let cbr = self.copy_btn_rect_for_row(r);
                            if show_copied {
                                icons.draw_icon(
                                    dc,
                                    IconId::Check,
                                    rect_f(
                                        cbr.left + 4.0,
                                        cbr.top + 4.0,
                                        cbr.right - 4.0,
                                        cbr.bottom - 4.0,
                                    ),
                                    p.success,
                                );
                            } else {
                                let st = WidgetState {
                                    hovered: self.hovered_copy_btn && i == self.hovered_row,
                                    ..Default::default()
                                };
                                draw_icon_button(
                                    dc,
                                    icons,
                                    cbr,
                                    IconId::Copy,
                                    13.0,
                                    &st,
                                    p,
                                    false,
                                    false,
                                );
                            }
                        }
                        let vy = snap_y(self.scroll_rect.top + r.val_top - self.scroll_y);
                        if let Some(layout) = &r.val_layout {
                            if i == self.sel_row && self.sel_anchor != self.sel_caret {
                                let s0 = self.sel_anchor.min(self.sel_caret);
                                let s1 = self.sel_anchor.max(self.sel_caret);
                                let mut hit_count = 0u32;
                                // SAFETY: Querying required buffer size for hit-test metrics.
                                let _ = unsafe {
                                    layout.HitTestTextRange(
                                        s0,
                                        s1 - s0,
                                        content_left,
                                        vy,
                                        None,
                                        &mut hit_count,
                                    )
                                };
                                if hit_count > 0 {
                                    let mut htm = vec![
                                        DWRITE_HIT_TEST_METRICS::default();
                                        hit_count as usize
                                    ];
                                    // SAFETY: Filling allocated hit-test metrics slice.
                                    if unsafe {
                                        layout.HitTestTextRange(
                                            s0,
                                            s1 - s0,
                                            content_left,
                                            vy,
                                            Some(&mut htm),
                                            &mut hit_count,
                                        )
                                    }
                                    .is_ok()
                                    {
                                        for h in htm.iter().take(hit_count as usize) {
                                            fill_rounded(
                                                dc,
                                                rect_f(
                                                    h.left,
                                                    h.top,
                                                    h.left + h.width,
                                                    h.top + h.height,
                                                ),
                                                2.0,
                                                p.accent_subtle,
                                            );
                                        }
                                    }
                                }
                            }
                            // SAFETY: Drawing pre-laid-out DirectWrite text layout onto device context.
                            unsafe {
                                ID2D1RenderTarget::DrawTextLayout(
                                    dc,
                                    point_f(content_left, vy),
                                    layout,
                                    &pri_base_brush,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                );
                            }
                        }
                    }
                }
            }

            let vp_h = (self.scroll_rect.bottom - self.scroll_rect.top).max(1.0);
            draw_scrollbar_v(
                dc,
                rect_f(
                    self.scroll_rect.right - 8.0,
                    self.scroll_rect.top,
                    self.scroll_rect.right - 2.0,
                    self.scroll_rect.bottom,
                ),
                self.content_height,
                vp_h,
                self.scroll_y,
                self.scroll_hovered || self.dragging_thumb,
                p,
                Some(&mut self.thumb_rect),
            );
        });
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, need_repaint: &mut bool) -> bool {
        if !self.visible {
            return false;
        }
        let in_panel = rect_contains(self.bounds, x, y);

        if self.dragging_thumb {
            let track_h = ((self.scroll_rect.bottom - self.scroll_rect.top) - 4.0).max(1.0);
            let thumb_h = (self.thumb_rect.bottom - self.thumb_rect.top).max(1.0);
            let vp_h = (self.scroll_rect.bottom - self.scroll_rect.top).max(1.0);
            let max_scroll = (self.content_height - vp_h).max(0.0);
            let frac = ((y - self.scroll_rect.top - 2.0 - self.thumb_drag_offset)
                / (track_h - thumb_h).max(1.0))
            .clamp(0.0, 1.0);
            self.scroll_y = frac * max_scroll;
            *need_repaint = true;
            return true;
        }

        if self.selecting_text
            && self.sel_row >= 0
            && (self.sel_row as usize) < self.rows.len()
            && let Some(layout) = &self.rows[self.sel_row as usize].val_layout
        {
            let content_left = self.scroll_rect.left + 16.0;
            let vy =
                self.scroll_rect.top + self.rows[self.sel_row as usize].val_top - self.scroll_y;
            let mut trailing = BOOL(0);
            let mut inside = BOOL(0);
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            // SAFETY: Hit-testing point on valid DirectWrite text layout.
            let _ = unsafe {
                layout.HitTestPoint(
                    x - content_left,
                    y - vy,
                    &mut trailing,
                    &mut inside,
                    &mut htm,
                )
            };
            let next_caret = htm.textPosition + if trailing.as_bool() { htm.length } else { 0 };
            if next_caret != self.sel_caret {
                self.sel_caret = next_caret;
                *need_repaint = true;
            }
            return true;
        }

        let ch = rect_contains(self.close_btn_rect, x, y);
        if ch != self.close_hovered {
            self.close_hovered = ch;
            *need_repaint = true;
        }
        let sh = rect_contains(self.thumb_rect, x, y);
        if sh != self.scroll_hovered {
            self.scroll_hovered = sh;
            *need_repaint = true;
        }
        let mut next_hrow = -1i32;
        let mut next_hcopy = false;
        if rect_contains(self.scroll_rect, x, y) {
            for (idx, r) in self.rows.iter().enumerate() {
                if r.kind != RowKind::KeyValue {
                    continue;
                }
                let ry = self.scroll_rect.top + r.top - self.scroll_y;
                if y >= ry - 2.0 && y <= ry + r.height {
                    next_hrow = idx as i32;
                    next_hcopy = rect_contains(self.copy_btn_rect_for_row(r), x, y);
                    break;
                }
            }
        }
        if next_hrow != self.hovered_row || next_hcopy != self.hovered_copy_btn {
            self.hovered_row = next_hrow;
            self.hovered_copy_btn = next_hcopy;
            *need_repaint = true;
        }
        in_panel
    }

    pub fn on_mouse_down(&mut self, x: f32, y: f32, need_repaint: &mut bool) -> bool {
        if !self.visible || !rect_contains(self.bounds, x, y) {
            if self.sel_row >= 0 {
                self.clear_selection();
                *need_repaint = true;
            }
            return false;
        }

        if rect_contains(self.close_btn_rect, x, y) {
            self.close_pressed = true;
            *need_repaint = true;
            return true;
        }

        if rect_contains(self.thumb_rect, x, y) {
            self.dragging_thumb = true;
            self.thumb_drag_offset = y - self.thumb_rect.top;
            *need_repaint = true;
            return true;
        }

        if rect_contains(self.scroll_rect, x, y) {
            let content_left = self.scroll_rect.left + 16.0;
            for (idx, r) in self.rows.iter().enumerate() {
                if r.kind != RowKind::KeyValue {
                    continue;
                }
                // 1-Click Copy button hit test
                if !r.value.is_empty() && rect_contains(self.copy_btn_rect_for_row(r), x, y) {
                    self.pending_copy_text = Some(r.value.clone());
                    self.copied_row = idx as i32;
                    // SAFETY: Recording monotonic tick for 1.2s emerald checkmark feedback.
                    self.copied_until_ms = unsafe { GetTickCount64() } + 1200;
                    *need_repaint = true;
                    return true;
                }
                let Some(layout) = &r.val_layout else {
                    continue;
                };
                let vy = self.scroll_rect.top + r.val_top - self.scroll_y;
                let bottom = self.scroll_rect.top + r.top + r.height - self.scroll_y;
                if y >= vy && y <= bottom && x >= content_left && x <= self.scroll_rect.right - 12.0
                {
                    let mut trailing = BOOL(0);
                    let mut inside = BOOL(0);
                    let mut htm = DWRITE_HIT_TEST_METRICS::default();
                    // SAFETY: Hit-testing point on valid DirectWrite text layout.
                    let _ = unsafe {
                        layout.HitTestPoint(
                            x - content_left,
                            y - vy,
                            &mut trailing,
                            &mut inside,
                            &mut htm,
                        )
                    };
                    self.sel_row = idx as i32;
                    let pos = htm.textPosition + if trailing.as_bool() { htm.length } else { 0 };
                    self.sel_anchor = pos;
                    self.sel_caret = pos;
                    self.selecting_text = true;
                    *need_repaint = true;
                    return true;
                }
            }
        }

        self.clear_selection();
        *need_repaint = true;
        true
    }

    pub fn on_mouse_up(
        &mut self,
        x: f32,
        y: f32,
        close_clicked: &mut bool,
        need_repaint: &mut bool,
    ) {
        *close_clicked = false;
        if self.close_pressed {
            self.close_pressed = false;
            *close_clicked = rect_contains(self.close_btn_rect, x, y);
            *need_repaint = true;
        }
        if self.dragging_thumb {
            self.dragging_thumb = false;
            self.scroll_hovered = rect_contains(self.thumb_rect, x, y);
            *need_repaint = true;
        }
        self.selecting_text = false;
    }

    pub fn cancel_drag(&mut self, need_repaint: &mut bool) {
        if self.close_pressed || self.dragging_thumb || self.selecting_text {
            self.close_pressed = false;
            self.dragging_thumb = false;
            self.selecting_text = false;
            *need_repaint = true;
        }
    }

    pub fn on_mouse_wheel(&mut self, delta: i32, need_repaint: &mut bool) -> bool {
        if !self.visible {
            return false;
        }
        let prev = self.scroll_y;
        self.scroll_y -= (delta as f32 / 120.0) * 44.0;
        self.clamp_scroll();
        if (self.scroll_y - prev).abs() > 0.1 {
            *need_repaint = true;
        }
        true
    }

    pub fn on_mouse_leave(&mut self, need_repaint: &mut bool) {
        if self.close_hovered
            || self.scroll_hovered
            || self.hovered_row != -1
            || self.hovered_copy_btn
        {
            self.close_hovered = false;
            self.scroll_hovered = false;
            self.hovered_row = -1;
            self.hovered_copy_btn = false;
            *need_repaint = true;
        }
    }

    pub fn has_selected_text(&self) -> bool {
        !self.selected_text().is_empty()
    }

    pub fn selected_text(&self) -> String {
        if self.sel_row < 0
            || (self.sel_row as usize) >= self.rows.len()
            || self.sel_anchor == self.sel_caret
        {
            return String::new();
        }
        let val = &self.rows[self.sel_row as usize].value_u16;
        let s0 = (self.sel_anchor as usize).min(val.len());
        let s1 = (self.sel_caret as usize).min(val.len());
        let lo = s0.min(s1);
        let hi = s0.max(s1);
        String::from_utf16_lossy(&val[lo..hi])
    }

    pub fn close_button_rect(&self) -> D2D_RECT_F {
        self.close_btn_rect
    }

    pub fn is_close_hovered(&self) -> bool {
        self.close_hovered
    }

    pub fn cursor_at(&self, x: f32, y: f32) -> PCWSTR {
        if rect_contains(self.close_btn_rect, x, y) {
            return IDC_HAND;
        }
        if rect_contains(self.scroll_rect, x, y) {
            let content_left = self.scroll_rect.left + 16.0;
            for r in &self.rows {
                if r.kind != RowKind::KeyValue {
                    continue;
                }
                if !r.value.is_empty() && rect_contains(self.copy_btn_rect_for_row(r), x, y) {
                    return IDC_HAND;
                }
                let vy = self.scroll_rect.top + r.val_top - self.scroll_y;
                let bottom = self.scroll_rect.top + r.top + r.height - self.scroll_y;
                if y >= vy && y <= bottom && x >= content_left && x <= self.scroll_rect.right - 14.0
                {
                    return IDC_IBEAM;
                }
            }
        }
        IDC_ARROW
    }
}

fn format_with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_timestamp(unix_sec: i64) -> String {
    // Convert Unix epoch seconds to Windows FILETIME (100-ns intervals since 1601-01-01).
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    let Some(win_secs) = unix_sec.checked_add(EPOCH_DIFF_SECS) else {
        return "-".to_string();
    };
    if win_secs < 0 {
        return "-".to_string();
    }
    let ticks = (win_secs as u64).saturating_mul(10_000_000);
    let ft_utc = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut ft_local = FILETIME::default();
    let mut st = SYSTEMTIME::default();
    // SAFETY: Standard Win32 FILETIME -> local SYSTEMTIME conversion.
    let ok = unsafe {
        FileTimeToLocalFileTime(&ft_utc, &mut ft_local).is_ok()
            && FileTimeToSystemTime(&ft_local, &mut st).is_ok()
    };
    if !ok {
        return "-".to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}
