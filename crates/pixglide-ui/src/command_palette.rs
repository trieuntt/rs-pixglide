use std::path::PathBuf;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_CLIP, ID2D1DeviceContext5};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};
use windows::core::PCWSTR;

use crate::icons::{IconId, IconRenderer};
use crate::render_context::RenderContext;
use crate::theme::ThemePalette;
use crate::widgets::{
    draw_glass_pill, draw_text, fill_rect, fill_rounded, make_brush, measure_text_width,
    rect_contains, rect_f, stroke_rounded, with_clip,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteCommand {
    OpenFile,
    Crop,
    Transform,
    Resize,
    SaveAs,
    CopyImage,
    CopyPath,
    RotateLeft,
    RotateRight,
    CycleBackdrop,
    ToggleFilmstrip,
    ToggleInfo,
    ToggleFullscreen,
    RevealInExplorer,
    OpenSettings,
    DeleteFile,
    JumpToImage(usize),
}

#[derive(Debug, Clone)]
struct PaletteEntry {
    label: String,
    label_lower: String,
    category: &'static str,
    category_lower: String,
    shortcut: &'static str,
    icon: IconId,
    cmd: PaletteCommand,
}

impl PaletteEntry {
    fn new(
        label: impl Into<String>,
        category: &'static str,
        shortcut: &'static str,
        icon: IconId,
        cmd: PaletteCommand,
    ) -> Self {
        let label = label.into();
        let label_lower = label.to_lowercase();
        let category_lower = category.to_lowercase();
        Self {
            label,
            label_lower,
            category,
            category_lower,
            shortcut,
            icon,
            cmd,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    None,
    Repaint,
    Close,
    Execute(PaletteCommand),
}

/// Instant zero-flicker Direct2D Command Palette (`Ctrl+K`) for fuzzy-searching
/// both viewer actions and every image in the current directory.
#[derive(Default)]
pub struct CommandPalette {
    open: bool,
    query: String,
    entries: Vec<PaletteEntry>,
    filtered: Vec<usize>,
    selected: usize,
    scroll: usize,
    panel_rect: D2D_RECT_F,
    input_rect: D2D_RECT_F,
    list_rect: D2D_RECT_F,
    last_win_w: f32,
    last_win_h: f32,
    hovered_visible_row: i32,
}

const ROW_H: f32 = 36.0;
const MAX_VISIBLE_ROWS: usize = 8;

impl CommandPalette {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, has_image: bool, image_list: &[PathBuf]) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.scroll = 0;
        self.hovered_visible_row = -1;
        self.entries.clear();

        self.entries.push(PaletteEntry::new(
            "Open Image…",
            "File",
            "Ctrl+O",
            IconId::Explorer,
            PaletteCommand::OpenFile,
        ));
        if has_image {
            self.entries.push(PaletteEntry::new(
                "Crop Image (Inline)",
                "Edit",
                "C",
                IconId::Crop,
                PaletteCommand::Crop,
            ));
            self.entries.push(PaletteEntry::new(
                "Straighten & Transform (Inline)",
                "Edit",
                "T",
                IconId::Transform,
                PaletteCommand::Transform,
            ));
            self.entries.push(PaletteEntry::new(
                "Resize Image…",
                "Edit",
                "Ctrl+R",
                IconId::Resize,
                PaletteCommand::Resize,
            ));
            self.entries.push(PaletteEntry::new(
                "Save As…",
                "File",
                "Ctrl+S",
                IconId::SaveAs,
                PaletteCommand::SaveAs,
            ));
            self.entries.push(PaletteEntry::new(
                "Rotate Left 90°",
                "Edit",
                "Ctrl+,",
                IconId::RotateLeft,
                PaletteCommand::RotateLeft,
            ));
            self.entries.push(PaletteEntry::new(
                "Rotate Right 90°",
                "Edit",
                "Ctrl+.",
                IconId::RotateRight,
                PaletteCommand::RotateRight,
            ));
            self.entries.push(PaletteEntry::new(
                "Copy Image to Clipboard",
                "Edit",
                "Ctrl+C",
                IconId::Copy,
                PaletteCommand::CopyImage,
            ));
            self.entries.push(PaletteEntry::new(
                "Copy File Path",
                "File",
                "Ctrl+Shift+C",
                IconId::Copy,
                PaletteCommand::CopyPath,
            ));
            self.entries.push(PaletteEntry::new(
                "Cycle Canvas Backdrop",
                "View",
                "B",
                IconId::Backdrop,
                PaletteCommand::CycleBackdrop,
            ));
            self.entries.push(PaletteEntry::new(
                "Toggle Filmstrip Drawer",
                "View",
                "G",
                IconId::Filmstrip,
                PaletteCommand::ToggleFilmstrip,
            ));
            self.entries.push(PaletteEntry::new(
                "Toggle Image Properties",
                "View",
                "I",
                IconId::Info,
                PaletteCommand::ToggleInfo,
            ));
            self.entries.push(PaletteEntry::new(
                "Reveal in File Explorer",
                "File",
                "",
                IconId::Explorer,
                PaletteCommand::RevealInExplorer,
            ));
            self.entries.push(PaletteEntry::new(
                "Move to Recycle Bin",
                "File",
                "Del",
                IconId::Delete,
                PaletteCommand::DeleteFile,
            ));
        }
        self.entries.push(PaletteEntry::new(
            "Toggle Fullscreen",
            "View",
            "F11",
            IconId::Fullscreen,
            PaletteCommand::ToggleFullscreen,
        ));
        self.entries.push(PaletteEntry::new(
            "Open Settings",
            "App",
            "",
            IconId::Settings,
            PaletteCommand::OpenSettings,
        ));

        for (idx, p) in image_list.iter().enumerate() {
            if let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) {
                self.entries.push(PaletteEntry::new(
                    name,
                    "Image",
                    "",
                    IconId::ImagePlaceholder,
                    PaletteCommand::JumpToImage(idx),
                ));
            }
        }
        self.rebuild_filter();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.hovered_visible_row = -1;
    }

    pub fn filtered_len(&self) -> usize {
        self.filtered.len()
    }

    pub fn cursor_at(&self, x: f32, y: f32) -> PCWSTR {
        if !self.open {
            return IDC_ARROW;
        }
        if rect_contains(self.input_rect, x, y) {
            return IDC_IBEAM;
        }
        if rect_contains(self.list_rect, x, y) {
            let vis = ((y - self.list_rect.top) / ROW_H) as i32;
            let count =
                (self.filtered.len().saturating_sub(self.scroll)).min(MAX_VISIBLE_ROWS) as i32;
            if vis >= 0 && vis < count {
                return IDC_HAND;
            }
        }
        IDC_ARROW
    }

    fn rebuild_filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        self.filtered.clear();
        for (i, e) in self.entries.iter().enumerate() {
            if q.is_empty()
                || e.label_lower.contains(&q)
                || e.category_lower.contains(&q)
                || fuzzy_subsequence(&e.label_lower, &q)
            {
                self.filtered.push(i);
            }
        }
        self.selected = 0;
        self.scroll = 0;
        if self.last_win_w > 0.0 && self.last_win_h > 0.0 {
            self.compute_layout(self.last_win_w, self.last_win_h);
        }
    }

    pub fn set_viewport(&mut self, win_w: f32, win_h: f32) {
        self.last_win_w = win_w;
        self.last_win_h = win_h;
        if self.open && win_w > 0.0 && win_h > 0.0 {
            self.compute_layout(win_w, win_h);
        }
    }

    fn compute_layout(&mut self, win_w: f32, win_h: f32) {
        self.last_win_w = win_w;
        self.last_win_h = win_h;
        let pw = (win_w - 48.0).clamp(320.0, 520.0);
        let vis_rows = self.filtered.len().clamp(1, MAX_VISIBLE_ROWS);
        let ph = 56.0 + (vis_rows as f32) * ROW_H + 16.0;
        let pl = (win_w - pw) * 0.5;
        let pt = ((win_h * 0.16).clamp(52.0, 120.0)).min((win_h - ph - 20.0).max(20.0));
        self.panel_rect = rect_f(pl, pt, pl + pw, pt + ph);
        self.input_rect = rect_f(pl + 12.0, pt + 10.0, pl + pw - 12.0, pt + 46.0);
        self.list_rect = rect_f(pl + 8.0, pt + 54.0, pl + pw - 8.0, pt + ph - 8.0);
    }

    pub fn paint(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        icons: &mut IconRenderer,
        win_w: f32,
        win_h: f32,
        p: &ThemePalette,
    ) {
        if !self.open {
            return;
        }
        self.compute_layout(win_w, win_h);

        // Subtle backdrop dim scrim
        fill_rect(
            dc,
            rect_f(0.0, 0.0, win_w, win_h),
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: if p.is_dark { 0.45 } else { 0.18 },
            },
        );

        draw_glass_pill(dc, rc, self.panel_rect, 14.0, p, 1.0);

        // Search box (immediately keyboard-focused with crisp accent focus border)
        fill_rounded(dc, self.input_rect, 8.0, p.input_focus);
        stroke_rounded(dc, self.input_rect, 8.0, p.accent, 1.5);
        let iy = (self.input_rect.top + self.input_rect.bottom) * 0.5 - 8.0;
        icons.draw_icon(
            dc,
            IconId::Search,
            rect_f(
                self.input_rect.left + 10.0,
                iy,
                self.input_rect.left + 26.0,
                iy + 16.0,
            ),
            p.text_secondary,
        );

        let text_r = rect_f(
            self.input_rect.left + 34.0,
            self.input_rect.top,
            self.input_rect.right - 12.0,
            self.input_rect.bottom,
        );
        if let (Some(fmt), Some(pri_b), Some(sec_b)) = (
            rc.create_text_format(
                14.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            make_brush(dc, p.text_primary),
            make_brush(dc, p.text_secondary),
        ) {
            if self.query.is_empty() {
                draw_text(
                    dc,
                    "Type a command or image filename…",
                    &fmt,
                    text_r,
                    &sec_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            } else {
                draw_text(
                    dc,
                    &self.query,
                    &fmt,
                    text_r,
                    &pri_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let cx = text_r.left
                + if self.query.is_empty() {
                    0.0
                } else {
                    measure_text_width(rc, &self.query, 14.0, DWRITE_FONT_WEIGHT_NORMAL)
                };
            let cx = cx.min(text_r.right - 2.0);
            fill_rect(
                dc,
                rect_f(
                    cx,
                    self.input_rect.top + 8.0,
                    cx + 1.5,
                    self.input_rect.bottom - 8.0,
                ),
                p.accent,
            );
        }

        // Results list
        let row_fmt = rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let sc_fmt = rc.create_text_format(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let cat_fmt = rc.create_text_format(
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        );
        let pri_b = make_brush(dc, p.text_primary);
        let sec_b = make_brush(dc, p.text_secondary);

        with_clip(dc, self.list_rect, || {
            if self.filtered.is_empty() {
                if let (Some(fmt), Some(b)) = (row_fmt.as_ref(), sec_b.as_ref()) {
                    draw_text(
                        dc,
                        "No matching commands or images.",
                        fmt,
                        rect_f(
                            self.list_rect.left + 12.0,
                            self.list_rect.top,
                            self.list_rect.right - 12.0,
                            self.list_rect.top + ROW_H,
                        ),
                        b,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            } else {
                let end = (self.scroll + MAX_VISIBLE_ROWS).min(self.filtered.len());
                for (vis_idx, &entry_idx) in self.filtered[self.scroll..end].iter().enumerate() {
                    let global_idx = self.scroll + vis_idx;
                    let entry = &self.entries[entry_idx];
                    let ry = self.list_rect.top + (vis_idx as f32) * ROW_H;
                    let row = rect_f(self.list_rect.left, ry, self.list_rect.right, ry + ROW_H);
                    let is_sel = global_idx == self.selected;
                    let is_hov = vis_idx as i32 == self.hovered_visible_row;

                    if is_sel {
                        fill_rounded(dc, row, 7.0, p.accent_subtle);
                        fill_rounded(
                            dc,
                            rect_f(
                                row.left + 2.0,
                                row.top + 8.0,
                                row.left + 5.0,
                                row.bottom - 8.0,
                            ),
                            1.5,
                            p.accent,
                        );
                    } else if is_hov {
                        fill_rounded(dc, row, 7.0, p.surface_hover);
                    }

                    let icon_y = ry + (ROW_H - 15.0) * 0.5;
                    icons.draw_icon(
                        dc,
                        entry.icon,
                        rect_f(row.left + 12.0, icon_y, row.left + 27.0, icon_y + 15.0),
                        if is_sel { p.accent } else { p.icon_toolbar },
                    );

                    let lbl_r = rect_f(row.left + 36.0, row.top, row.right - 96.0, row.bottom);
                    if let (Some(fmt), Some(b)) = (row_fmt.as_ref(), pri_b.as_ref()) {
                        draw_text(dc, &entry.label, fmt, lbl_r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }

                    let right_r = rect_f(row.right - 94.0, row.top, row.right - 12.0, row.bottom);
                    if !entry.shortcut.is_empty() {
                        if let (Some(fmt), Some(b)) = (sc_fmt.as_ref(), sec_b.as_ref()) {
                            draw_text(
                                dc,
                                entry.shortcut,
                                fmt,
                                right_r,
                                b,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            );
                        }
                    } else if let (Some(fmt), Some(b)) = (cat_fmt.as_ref(), sec_b.as_ref()) {
                        draw_text(
                            dc,
                            entry.category,
                            fmt,
                            right_r,
                            b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                }
            }
        });
    }

    pub fn on_key_down(&mut self, vk: u16) -> PaletteAction {
        if !self.open {
            return PaletteAction::None;
        }
        if vk == VK_ESCAPE.0 {
            self.close();
            return PaletteAction::Close;
        }
        if vk == VK_BACK.0 {
            if self.query.pop().is_some() {
                self.rebuild_filter();
                return PaletteAction::Repaint;
            }
            return PaletteAction::None;
        }
        if vk == VK_DOWN.0 {
            if !self.filtered.is_empty() {
                self.selected = (self.selected + 1) % self.filtered.len();
                self.ensure_selected_visible();
                return PaletteAction::Repaint;
            }
            return PaletteAction::None;
        }
        if vk == VK_UP.0 {
            if !self.filtered.is_empty() {
                self.selected = if self.selected == 0 {
                    self.filtered.len() - 1
                } else {
                    self.selected - 1
                };
                self.ensure_selected_visible();
                return PaletteAction::Repaint;
            }
            return PaletteAction::None;
        }
        if vk == VK_RETURN.0 {
            if let Some(&entry_idx) = self.filtered.get(self.selected) {
                let cmd = self.entries[entry_idx].cmd.clone();
                self.close();
                return PaletteAction::Execute(cmd);
            }
            self.close();
            return PaletteAction::Close;
        }
        PaletteAction::None
    }

    pub fn on_char(&mut self, ch: char) -> PaletteAction {
        if !self.open || ch.is_control() {
            return PaletteAction::None;
        }
        if self.query.chars().count() < 80 {
            self.query.push(ch);
            self.rebuild_filter();
            return PaletteAction::Repaint;
        }
        PaletteAction::None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if !self.open {
            return false;
        }
        let next = if rect_contains(self.list_rect, x, y) {
            let vis = ((y - self.list_rect.top) / ROW_H) as i32;
            let count =
                (self.filtered.len().saturating_sub(self.scroll)).min(MAX_VISIBLE_ROWS) as i32;
            if vis >= 0 && vis < count { vis } else { -1 }
        } else {
            -1
        };
        if next != self.hovered_visible_row {
            self.hovered_visible_row = next;
            if next >= 0 {
                self.selected = self.scroll + next as usize;
            }
            return true;
        }
        false
    }

    pub fn on_mouse_down(&mut self, x: f32, y: f32) -> PaletteAction {
        if !self.open {
            return PaletteAction::None;
        }
        if !rect_contains(self.panel_rect, x, y) {
            self.close();
            return PaletteAction::Close;
        }
        if rect_contains(self.list_rect, x, y) {
            let vis = ((y - self.list_rect.top) / ROW_H) as usize;
            let count = (self.filtered.len().saturating_sub(self.scroll)).min(MAX_VISIBLE_ROWS);
            if vis < count {
                let idx = self.scroll + vis;
                if let Some(&entry_idx) = self.filtered.get(idx) {
                    let cmd = self.entries[entry_idx].cmd.clone();
                    self.close();
                    return PaletteAction::Execute(cmd);
                }
            }
        }
        PaletteAction::None
    }

    pub fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.open || self.filtered.len() <= MAX_VISIBLE_ROWS {
            return false;
        }
        let max_scroll = self.filtered.len() - MAX_VISIBLE_ROWS;
        if delta < 0 {
            self.scroll = (self.scroll + 2).min(max_scroll);
        } else {
            self.scroll = self.scroll.saturating_sub(2);
        }
        true
    }

    fn ensure_selected_visible(&mut self) {
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + MAX_VISIBLE_ROWS {
            self.scroll = self.selected + 1 - MAX_VISIBLE_ROWS;
        }
    }
}

fn fuzzy_subsequence(haystack: &str, needle: &str) -> bool {
    let mut h_chars = haystack.chars();
    for nc in needle.chars() {
        if nc.is_whitespace() {
            continue;
        }
        if !h_chars.any(|hc| hc == nc) {
            return false;
        }
    }
    true
}
