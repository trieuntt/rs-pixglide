use pixglide_core::rotated_bounding_size;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1,
    ID2D1DeviceContext, ID2D1DeviceContext5,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
};
use windows::core::PCWSTR;
use windows_numerics::Matrix3x2;

use crate::dialogs::EditSaveMode;
use crate::icons::{IconId, IconRenderer};
use crate::render_context::RenderContext;
use crate::theme::ThemePalette;
use crate::widgets::{
    ButtonVariant, WidgetState, angle_slider_x_to_value, draw_angle_slider, draw_button,
    draw_glass_pill, draw_icon_button, draw_tabular_text, draw_text, fill_rounded, make_brush,
    mat_mul, mat_rotation, mat_scale, mat_translation, measure_text_width, point_f, rect_contains,
    rect_f,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InlineEditKind {
    #[default]
    None,
    Crop,
    Transform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineEditAction {
    None,
    Repaint,
    Cancel,
    CommitCrop {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        mode: EditSaveMode,
    },
    CommitTransform {
        rot90: i32,
        flip_h: bool,
        flip_v: bool,
        angle_deg: i32,
        mode: EditSaveMode,
    },
}

const CROP_RATIOS: [(&str, f32); 6] = [
    ("Free", 0.0),
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("3:2", 1.5),
    ("16:9", 16.0 / 9.0),
    ("9:16", 9.0 / 16.0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum CropDrag {
    #[default]
    None,
    Move,
    NW,
    NE,
    SW,
    SE,
    N,
    S,
    W,
    E,
}

/// Full-canvas inline Crop (`C`) and Straighten/Transform (`T`) editor drawn directly inside the
/// main Direct2D viewport with floating glass controls and Space-bar Before/After comparison.
#[derive(Default)]
pub struct InlineEditor {
    kind: InlineEditKind,
    preview_bmp: Option<ID2D1Bitmap1>,
    src_w: u32,
    src_h: u32,
    can_overwrite: bool,
    holding_space: bool,

    // Crop normalized box in [0.0, 1.0]
    crop_x0: f32,
    crop_y0: f32,
    crop_x1: f32,
    crop_y1: f32,
    crop_ratio_idx: usize,
    crop_drag: CropDrag,
    drag_start_x: f32,
    drag_start_y: f32,
    drag_init_box: (f32, f32, f32, f32),

    // Transform state
    rot90: i32,
    flip_h: bool,
    flip_v: bool,
    angle_deg: i32,
    dragging_slider: bool,

    // Cached layout rects
    img_rect: D2D_RECT_F,
    bar_rect: D2D_RECT_F,
    ratio_rects: [D2D_RECT_F; 6],
    slider_rect: D2D_RECT_F,
    btn_rot_l: D2D_RECT_F,
    btn_rot_r: D2D_RECT_F,
    btn_flip_h: D2D_RECT_F,
    btn_flip_v: D2D_RECT_F,
    btn_reset: D2D_RECT_F,
    btn_cancel: D2D_RECT_F,
    btn_save_as: D2D_RECT_F,
    btn_save: D2D_RECT_F,

    hover_x: f32,
    hover_y: f32,
    hovered_ctrl: i32,
}

impl InlineEditor {
    pub fn new() -> Self {
        Self {
            hovered_ctrl: -1,
            ..Self::default()
        }
    }

    pub fn is_active(&self) -> bool {
        self.kind != InlineEditKind::None
    }

    pub fn is_dragging(&self) -> bool {
        self.crop_drag != CropDrag::None || self.dragging_slider
    }

    pub fn cancel_interaction(&mut self) -> bool {
        let changed =
            self.crop_drag != CropDrag::None || self.dragging_slider || self.holding_space;
        self.crop_drag = CropDrag::None;
        self.dragging_slider = false;
        self.holding_space = false;
        changed
    }

    pub fn clear_space_hold(&mut self) -> bool {
        if self.holding_space {
            self.holding_space = false;
            true
        } else {
            false
        }
    }

    pub fn clear_hover(&mut self) -> bool {
        if self.hovered_ctrl != -1 {
            self.hovered_ctrl = -1;
            self.hover_x = -1.0;
            self.hover_y = -1.0;
            true
        } else {
            false
        }
    }

    pub fn kind(&self) -> InlineEditKind {
        self.kind
    }

    pub fn release_gpu_resources(&mut self) {
        self.preview_bmp = None;
    }

    pub fn set_preview_bitmap(&mut self, bmp: ID2D1Bitmap1) {
        self.preview_bmp = Some(bmp);
    }

    pub fn enter_crop(
        &mut self,
        preview_bmp: ID2D1Bitmap1,
        src_w: u32,
        src_h: u32,
        can_overwrite: bool,
    ) {
        self.kind = InlineEditKind::Crop;
        self.preview_bmp = Some(preview_bmp);
        self.src_w = src_w.max(1);
        self.src_h = src_h.max(1);
        self.can_overwrite = can_overwrite;
        self.holding_space = false;
        self.crop_x0 = 0.08;
        self.crop_y0 = 0.08;
        self.crop_x1 = 0.92;
        self.crop_y1 = 0.92;
        self.crop_ratio_idx = 0;
        self.crop_drag = CropDrag::None;
        self.hovered_ctrl = -1;
    }

    pub fn enter_transform(
        &mut self,
        preview_bmp: ID2D1Bitmap1,
        src_w: u32,
        src_h: u32,
        can_overwrite: bool,
    ) {
        self.kind = InlineEditKind::Transform;
        self.preview_bmp = Some(preview_bmp);
        self.src_w = src_w.max(1);
        self.src_h = src_h.max(1);
        self.can_overwrite = can_overwrite;
        self.holding_space = false;
        self.rot90 = 0;
        self.flip_h = false;
        self.flip_v = false;
        self.angle_deg = 0;
        self.dragging_slider = false;
        self.hovered_ctrl = -1;
    }

    pub fn exit(&mut self) {
        self.kind = InlineEditKind::None;
        self.preview_bmp = None;
        self.crop_drag = CropDrag::None;
        self.dragging_slider = false;
        self.holding_space = false;
        self.hovered_ctrl = -1;
    }

    pub fn effective_dims(&self) -> (u32, u32) {
        if self.kind == InlineEditKind::Transform && !self.holding_space {
            let (ow, oh) = rotated_bounding_size(
                self.src_w as i32,
                self.src_h as i32,
                self.rot90,
                self.angle_deg as f64,
            );
            (ow.max(1), oh.max(1))
        } else {
            (self.src_w, self.src_h)
        }
    }

    fn hit_control(&self, x: f32, y: f32) -> i32 {
        if rect_contains(self.btn_reset, x, y) {
            return 1;
        }
        if rect_contains(self.btn_cancel, x, y) {
            return 2;
        }
        if rect_contains(self.btn_save_as, x, y) {
            return 3;
        }
        if rect_contains(self.btn_save, x, y) {
            return 4;
        }
        if self.kind == InlineEditKind::Crop {
            for (i, &r) in self.ratio_rects.iter().enumerate() {
                if rect_contains(r, x, y) {
                    return 10 + i as i32;
                }
            }
        } else if self.kind == InlineEditKind::Transform {
            if rect_contains(self.slider_rect, x, y) {
                return 20;
            }
            if rect_contains(self.btn_rot_l, x, y) {
                return 21;
            }
            if rect_contains(self.btn_rot_r, x, y) {
                return 22;
            }
            if rect_contains(self.btn_flip_h, x, y) {
                return 23;
            }
            if rect_contains(self.btn_flip_v, x, y) {
                return 24;
            }
        }
        -1
    }

    fn crop_pixel_rect(&self) -> (u32, u32, u32, u32) {
        let sw = self.src_w as f32;
        let sh = self.src_h as f32;
        let x0 = (self.crop_x0 * sw).round().clamp(0.0, sw - 1.0) as u32;
        let y0 = (self.crop_y0 * sh).round().clamp(0.0, sh - 1.0) as u32;
        let x1 = (self.crop_x1 * sw).round().clamp((x0 + 1) as f32, sw) as u32;
        let y1 = (self.crop_y1 * sh).round().clamp((y0 + 1) as f32, sh) as u32;
        (x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    fn compute_layout(&mut self, canvas_rect: D2D_RECT_F) {
        let cw = (canvas_rect.right - canvas_rect.left).max(1.0);
        let bar_w = (cw - 32.0)
            .min(760.0)
            .max((cw - 16.0).min(300.0))
            .max(240.0)
            .min(cw);
        let stacked = match self.kind {
            InlineEditKind::Crop => bar_w < 644.0,
            InlineEditKind::Transform => bar_w < 544.0,
            InlineEditKind::None => false,
        };
        let bar_h = match (self.kind, stacked) {
            (InlineEditKind::Transform, false) => 94.0,
            (InlineEditKind::Transform, true) => 132.0,
            (InlineEditKind::Crop, true) => 94.0,
            _ => 56.0,
        };
        let bar_l = canvas_rect.left + ((cw - bar_w) * 0.5).max(0.0);
        let bar_b = canvas_rect.bottom - 18.0;
        let bar_t = bar_b - bar_h;
        self.bar_rect = rect_f(bar_l, bar_t, bar_l + bar_w, bar_b);

        // Compute image display rect above the floating edit bar with generous breathing room.
        let avail_l = canvas_rect.left + 32.0;
        let avail_t = canvas_rect.top + 46.0;
        let avail_r = canvas_rect.right - 32.0;
        let avail_b = (bar_t - 24.0).max(avail_t + 80.0);
        let avail_w = (avail_r - avail_l).max(64.0);
        let avail_h = (avail_b - avail_t).max(64.0);

        let (ew, eh) = self.effective_dims();
        let scale = (avail_w / (ew as f32)).min(avail_h / (eh as f32)).min(4.0);
        let dw = (ew as f32) * scale;
        let dh = (eh as f32) * scale;
        let ix = avail_l + (avail_w - dw) * 0.5;
        let iy = avail_t + (avail_h - dh) * 0.5;
        self.img_rect = rect_f(ix, iy, ix + dw, iy + dh);

        // Action buttons on right side of bottom row
        let row_b = bar_b - 11.0;
        let row_t = row_b - 34.0;
        let mut rx = self.bar_rect.right - 12.0;

        let save_w = 70.0;
        self.btn_save = rect_f(rx - save_w, row_t, rx, row_b);
        rx -= save_w + 8.0;

        let save_as_w = 82.0;
        self.btn_save_as = rect_f(rx - save_as_w, row_t, rx, row_b);
        rx -= save_as_w + 8.0;

        let cancel_w = 68.0;
        self.btn_cancel = rect_f(rx - cancel_w, row_t, rx, row_b);
        rx -= cancel_w + 8.0;

        let reset_w = 58.0;
        self.btn_reset = rect_f(rx - reset_w, row_t, rx, row_b);

        let left_row_t = if stacked { row_t - 38.0 } else { row_t };
        let left_row_b = if stacked { row_b - 38.0 } else { row_b };

        if self.kind == InlineEditKind::Crop {
            let mut lx = self.bar_rect.left + 12.0;
            for (i, &(label, _)) in CROP_RATIOS.iter().enumerate() {
                let chip_w = if label.len() <= 3 { 42.0 } else { 48.0 };
                self.ratio_rects[i] = rect_f(lx, left_row_t + 2.0, lx + chip_w, left_row_b - 2.0);
                lx += chip_w + 6.0;
            }
            self.slider_rect = D2D_RECT_F::default();
        } else if self.kind == InlineEditKind::Transform {
            // Top row: smooth straighten slider across the bar
            let top_t = bar_t + 10.0;
            self.slider_rect = rect_f(
                self.bar_rect.left + 72.0,
                top_t,
                (self.bar_rect.right - 68.0).max(self.bar_rect.left + 100.0),
                top_t + 30.0,
            );
            // Bottom-left (or middle row when stacked): Rotate L/R, Flip H/V
            let mut lx = self.bar_rect.left + 12.0;
            self.btn_rot_l = rect_f(lx, left_row_t, lx + 34.0, left_row_b);
            lx += 38.0;
            self.btn_rot_r = rect_f(lx, left_row_t, lx + 34.0, left_row_b);
            lx += 44.0;
            self.btn_flip_h = rect_f(lx, left_row_t, lx + 56.0, left_row_b);
            lx += 62.0;
            self.btn_flip_v = rect_f(lx, left_row_t, lx + 56.0, left_row_b);
        }
    }

    fn crop_screen_rect(&self) -> D2D_RECT_F {
        let iw = self.img_rect.right - self.img_rect.left;
        let ih = self.img_rect.bottom - self.img_rect.top;
        rect_f(
            self.img_rect.left + self.crop_x0 * iw,
            self.img_rect.top + self.crop_y0 * ih,
            self.img_rect.left + self.crop_x1 * iw,
            self.img_rect.top + self.crop_y1 * ih,
        )
    }

    fn hit_crop_handle(&self, x: f32, y: f32) -> CropDrag {
        let r = self.crop_screen_rect();
        let pad = 12.0;
        let near_l = (x - r.left).abs() <= pad;
        let near_r = (x - r.right).abs() <= pad;
        let near_t = (y - r.top).abs() <= pad;
        let near_b = (y - r.bottom).abs() <= pad;
        let in_x = x >= r.left - pad && x <= r.right + pad;
        let in_y = y >= r.top - pad && y <= r.bottom + pad;

        if near_l && near_t {
            CropDrag::NW
        } else if near_r && near_t {
            CropDrag::NE
        } else if near_l && near_b {
            CropDrag::SW
        } else if near_r && near_b {
            CropDrag::SE
        } else if near_t && in_x {
            CropDrag::N
        } else if near_b && in_x {
            CropDrag::S
        } else if near_l && in_y {
            CropDrag::W
        } else if near_r && in_y {
            CropDrag::E
        } else if rect_contains(r, x, y) {
            CropDrag::Move
        } else {
            CropDrag::None
        }
    }

    fn apply_ratio_preset(&mut self, idx: usize) {
        self.crop_ratio_idx = idx;
        let ratio = CROP_RATIOS[idx].1;
        if ratio <= 0.0 {
            return;
        }
        let img_aspect = (self.src_w as f32) / (self.src_h as f32).max(1.0);
        let cx = (self.crop_x0 + self.crop_x1) * 0.5;
        let cy = (self.crop_y0 + self.crop_y1) * 0.5;
        let mut nw = self.crop_x1 - self.crop_x0;
        let mut nh = (nw * img_aspect) / ratio;
        if nh > 0.96 {
            nh = 0.96;
            nw = (nh * ratio) / img_aspect;
        }
        if nw > 0.96 {
            nw = 0.96;
            nh = (nw * img_aspect) / ratio;
        }
        let x0 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
        let y0 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
        self.crop_x0 = x0;
        self.crop_y0 = y0;
        self.crop_x1 = (x0 + nw).min(1.0);
        self.crop_y1 = (y0 + nh).min(1.0);
    }

    pub fn paint(
        &mut self,
        dc: &ID2D1DeviceContext5,
        rc: &RenderContext,
        icons: &mut IconRenderer,
        canvas_rect: D2D_RECT_F,
        p: &ThemePalette,
    ) {
        if !self.is_active() {
            return;
        }
        self.compute_layout(canvas_rect);

        if let Some(bg) = make_brush(dc, p.canvas_bg) {
            // SAFETY: Filling full inline-edit backdrop.
            unsafe {
                dc.FillRectangle(&canvas_rect, &bg);
            }
        }

        let Some(bmp) = &self.preview_bmp else {
            return;
        };

        // 1. Draw image (or original if holding Space for Before/After!)
        if self.kind == InlineEditKind::Crop || self.holding_space {
            // SAFETY: Drawing crisp GPU preview bitmap.
            unsafe {
                ID2D1DeviceContext::DrawBitmap(
                    dc,
                    bmp,
                    Some(&self.img_rect),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            }
        } else if self.kind == InlineEditKind::Transform {
            let cx = (self.img_rect.left + self.img_rect.right) * 0.5;
            let cy = (self.img_rect.top + self.img_rect.bottom) * 0.5;
            let (ew, _) = self.effective_dims();
            let scale = (self.img_rect.right - self.img_rect.left) / (ew as f32).max(1.0);
            let draw_w = (self.src_w as f32) * scale;
            let draw_h = (self.src_h as f32) * scale;
            let rot90_deg = (self.rot90 * 90) as f32;
            let free_deg = self.angle_deg as f32;
            let sx = if self.flip_h { -1.0 } else { 1.0 };
            let sy = if self.flip_v { -1.0 } else { 1.0 };
            let interp = if self.dragging_slider {
                D2D1_INTERPOLATION_MODE_LINEAR
            } else {
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
            };
            // Match `transform_buffer`: rotate90 -> flip(screen-space) -> free angle -> translate.
            // SAFETY: Drawing GPU-transformed bitmap clipped to inscribed output bounds.
            unsafe {
                dc.PushAxisAlignedClip(&self.img_rect, D2D1_ANTIALIAS_MODE_ALIASED);
                let mut prev = Matrix3x2::default();
                dc.GetTransform(&mut prev);
                let xform = mat_mul(
                    mat_mul(
                        mat_mul(
                            mat_mul(mat_rotation(rot90_deg), mat_scale(sx, sy)),
                            mat_rotation(free_deg),
                        ),
                        mat_translation(cx, cy),
                    ),
                    prev,
                );
                dc.SetTransform(&xform);
                let dst = rect_f(-draw_w * 0.5, -draw_h * 0.5, draw_w * 0.5, draw_h * 0.5);
                ID2D1DeviceContext::DrawBitmap(dc, bmp, Some(&dst), 1.0, interp, None, None);
                dc.SetTransform(&prev);
                dc.PopAxisAlignedClip();
            }

            // Crisp alignment grid (3x3 primary + subtle 9x9 when dragging angle)
            if let Some(grid_b) = make_brush(
                dc,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: if self.dragging_slider { 0.42 } else { 0.24 },
                },
            ) {
                let divs = if self.dragging_slider { 9 } else { 3 };
                let r = self.img_rect;
                // SAFETY: Drawing straight alignment grid lines.
                unsafe {
                    for i in 1..divs {
                        let t = i as f32 / divs as f32;
                        let gx = r.left + (r.right - r.left) * t;
                        let gy = r.top + (r.bottom - r.top) * t;
                        dc.DrawLine(
                            point_f(gx, r.top),
                            point_f(gx, r.bottom),
                            &grid_b,
                            1.0,
                            None,
                        );
                        dc.DrawLine(
                            point_f(r.left, gy),
                            point_f(r.right, gy),
                            &grid_b,
                            1.0,
                            None,
                        );
                    }
                }
            }
            if let Some(ab) = make_brush(dc, p.accent) {
                // SAFETY: Outlining output bounding rectangle.
                unsafe {
                    dc.DrawRectangle(&self.img_rect, &ab, 1.5, None);
                }
            }
        }

        // 2. Crop overlay (dark scrim + Rule-of-Thirds + 8 accent handles)
        if self.kind == InlineEditKind::Crop && !self.holding_space {
            let cr = self.crop_screen_rect();
            let ir = self.img_rect;
            if let Some(scrim) = make_brush(
                dc,
                D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.62,
                },
            ) {
                // SAFETY: Dimming exterior regions outside the crop box.
                unsafe {
                    dc.FillRectangle(&rect_f(ir.left, ir.top, ir.right, cr.top), &scrim);
                    dc.FillRectangle(&rect_f(ir.left, cr.bottom, ir.right, ir.bottom), &scrim);
                    dc.FillRectangle(&rect_f(ir.left, cr.top, cr.left, cr.bottom), &scrim);
                    dc.FillRectangle(&rect_f(cr.right, cr.top, ir.right, cr.bottom), &scrim);
                }
            }

            // 3x3 Rule-of-Thirds grid
            if let Some(gb) = make_brush(
                dc,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.38,
                },
            ) {
                // SAFETY: Drawing 3x3 rule-of-thirds crop guide lines.
                unsafe {
                    for i in 1..=2 {
                        let t = i as f32 / 3.0;
                        let gx = cr.left + (cr.right - cr.left) * t;
                        let gy = cr.top + (cr.bottom - cr.top) * t;
                        dc.DrawLine(point_f(gx, cr.top), point_f(gx, cr.bottom), &gb, 1.0, None);
                        dc.DrawLine(point_f(cr.left, gy), point_f(cr.right, gy), &gb, 1.0, None);
                    }
                }
            }

            // Crisp crop frame + L-corner handles
            if let Some(wb) = make_brush(
                dc,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.92,
                },
            ) {
                // SAFETY: Outlining active crop box.
                unsafe {
                    dc.DrawRectangle(&cr, &wb, 1.5, None);
                }
            }
            if let Some(ab) = make_brush(dc, p.accent) {
                let arm = 14.0_f32
                    .min((cr.right - cr.left) * 0.3)
                    .min((cr.bottom - cr.top) * 0.3);
                let thick = 3.0;
                // SAFETY: Drawing 4 corner L-handles.
                unsafe {
                    dc.DrawLine(
                        point_f(cr.left, cr.top),
                        point_f(cr.left + arm, cr.top),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.left, cr.top),
                        point_f(cr.left, cr.top + arm),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.right, cr.top),
                        point_f(cr.right - arm, cr.top),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.right, cr.top),
                        point_f(cr.right, cr.top + arm),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.left, cr.bottom),
                        point_f(cr.left + arm, cr.bottom),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.left, cr.bottom),
                        point_f(cr.left, cr.bottom - arm),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.right, cr.bottom),
                        point_f(cr.right - arm, cr.bottom),
                        &ab,
                        thick,
                        None,
                    );
                    dc.DrawLine(
                        point_f(cr.right, cr.bottom),
                        point_f(cr.right, cr.bottom - arm),
                        &ab,
                        thick,
                        None,
                    );
                }
            }
        }

        // 3. Top status badge ("Original (Space)" OR live dimensions with tabular figures)
        let badge_text = if self.holding_space {
            "Original (Before)".to_string()
        } else if self.kind == InlineEditKind::Crop {
            let (_, _, w, h) = self.crop_pixel_rect();
            format!("Crop  ·  {w} × {h} px  ·  Hold Space for Original")
        } else {
            let (w, h) = self.effective_dims();
            let total_deg = self.rot90 * 90 + self.angle_deg;
            format!("Transform  ·  {total_deg}°  ·  {w} × {h} px  ·  Hold Space for Original")
        };
        let canvas_w = (canvas_rect.right - canvas_rect.left).max(160.0);
        let measured_w =
            measure_text_width(rc, &badge_text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 34.0;
        let badge_w = measured_w.clamp(160.0, (canvas_w - 32.0).max(160.0));
        let badge_r = rect_f(
            canvas_rect.left + (canvas_w - badge_w) * 0.5,
            canvas_rect.top + 10.0,
            canvas_rect.left + (canvas_w + badge_w) * 0.5,
            canvas_rect.top + 38.0,
        );
        draw_glass_pill(dc, rc, badge_r, 14.0, p, 1.0);
        if let (Some(fmt), Some(tb)) = (
            rc.create_text_format(
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            make_brush(
                dc,
                if self.holding_space {
                    p.accent
                } else {
                    p.text_primary
                },
            ),
        ) {
            draw_tabular_text(
                dc,
                rc,
                &badge_text,
                &fmt,
                badge_r,
                &tb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        // 4. Floating Glass Edit Control Bar
        draw_glass_pill(dc, rc, self.bar_rect, 16.0, p, 1.0);

        if self.kind == InlineEditKind::Crop {
            for (i, &(label, _)) in CROP_RATIOS.iter().enumerate() {
                let r = self.ratio_rects[i];
                let st = WidgetState {
                    hovered: rect_contains(r, self.hover_x, self.hover_y),
                    checked: self.crop_ratio_idx == i,
                    ..Default::default()
                };
                draw_button(dc, rc, r, label, ButtonVariant::PresetChip, &st, p);
            }
        } else if self.kind == InlineEditKind::Transform {
            if let (Some(fmt), Some(sb), Some(ab)) = (
                rc.create_text_format(
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                make_brush(dc, p.text_secondary),
                make_brush(dc, p.accent),
            ) {
                let lbl_r = rect_f(
                    self.bar_rect.left + 12.0,
                    self.slider_rect.top,
                    self.slider_rect.left - 4.0,
                    self.slider_rect.bottom,
                );
                draw_text(dc, "Angle", &fmt, lbl_r, &sb, D2D1_DRAW_TEXT_OPTIONS_NONE);
                let val_r = rect_f(
                    self.slider_rect.right + 4.0,
                    self.slider_rect.top,
                    self.bar_rect.right - 12.0,
                    self.slider_rect.bottom,
                );
                let deg_str = if self.angle_deg > 0 {
                    format!("+{}°", self.angle_deg)
                } else {
                    format!("{}°", self.angle_deg)
                };
                draw_tabular_text(
                    dc,
                    rc,
                    &deg_str,
                    &fmt,
                    val_r,
                    &ab,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let sl_st = WidgetState {
                hovered: rect_contains(self.slider_rect, self.hover_x, self.hover_y),
                pressed: self.dragging_slider,
                ..Default::default()
            };
            draw_angle_slider(
                dc,
                self.slider_rect,
                self.angle_deg,
                -180,
                180,
                45,
                &sl_st,
                p,
            );

            let rot_l_st = WidgetState {
                hovered: rect_contains(self.btn_rot_l, self.hover_x, self.hover_y),
                ..Default::default()
            };
            draw_icon_button(
                dc,
                icons,
                self.btn_rot_l,
                IconId::RotateLeft,
                16.0,
                &rot_l_st,
                p,
                false,
                false,
            );
            let rot_r_st = WidgetState {
                hovered: rect_contains(self.btn_rot_r, self.hover_x, self.hover_y),
                ..Default::default()
            };
            draw_icon_button(
                dc,
                icons,
                self.btn_rot_r,
                IconId::RotateRight,
                16.0,
                &rot_r_st,
                p,
                false,
                false,
            );

            let fh_st = WidgetState {
                hovered: rect_contains(self.btn_flip_h, self.hover_x, self.hover_y),
                checked: self.flip_h,
                ..Default::default()
            };
            draw_button(
                dc,
                rc,
                self.btn_flip_h,
                "Flip H",
                ButtonVariant::PresetChip,
                &fh_st,
                p,
            );
            let fv_st = WidgetState {
                hovered: rect_contains(self.btn_flip_v, self.hover_x, self.hover_y),
                checked: self.flip_v,
                ..Default::default()
            };
            draw_button(
                dc,
                rc,
                self.btn_flip_v,
                "Flip V",
                ButtonVariant::PresetChip,
                &fv_st,
                p,
            );
        }

        // Right-side Reset / Cancel / Save As / Save buttons
        let st_reset = WidgetState {
            hovered: rect_contains(self.btn_reset, self.hover_x, self.hover_y),
            ..Default::default()
        };
        draw_button(
            dc,
            rc,
            self.btn_reset,
            "Reset",
            ButtonVariant::Secondary,
            &st_reset,
            p,
        );

        let st_cancel = WidgetState {
            hovered: rect_contains(self.btn_cancel, self.hover_x, self.hover_y),
            ..Default::default()
        };
        draw_button(
            dc,
            rc,
            self.btn_cancel,
            "Cancel",
            ButtonVariant::Secondary,
            &st_cancel,
            p,
        );

        let st_save_as = WidgetState {
            hovered: rect_contains(self.btn_save_as, self.hover_x, self.hover_y),
            ..Default::default()
        };
        draw_button(
            dc,
            rc,
            self.btn_save_as,
            "Save As",
            if self.can_overwrite {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Primary
            },
            &st_save_as,
            p,
        );

        let st_save = WidgetState {
            hovered: rect_contains(self.btn_save, self.hover_x, self.hover_y),
            disabled: !self.can_overwrite,
            ..Default::default()
        };
        draw_button(
            dc,
            rc,
            self.btn_save,
            "Save",
            ButtonVariant::Primary,
            &st_save,
            p,
        );

        // Subtle separator before Reset button
        let sep_x = self.btn_reset.left - 8.0;
        fill_rounded(
            dc,
            rect_f(
                sep_x,
                self.btn_reset.top + 4.0,
                sep_x + 1.0,
                self.btn_reset.bottom - 4.0,
            ),
            0.5,
            p.border_hairline,
        );
    }

    pub fn on_mouse_down(&mut self, x: f32, y: f32, canvas_rect: D2D_RECT_F) -> InlineEditAction {
        if !self.is_active() {
            return InlineEditAction::None;
        }
        self.compute_layout(canvas_rect);
        self.hover_x = x;
        self.hover_y = y;

        if rect_contains(self.btn_cancel, x, y) {
            return InlineEditAction::Cancel;
        }
        if rect_contains(self.btn_reset, x, y) {
            if self.kind == InlineEditKind::Crop {
                self.crop_x0 = 0.0;
                self.crop_y0 = 0.0;
                self.crop_x1 = 1.0;
                self.crop_y1 = 1.0;
                self.crop_ratio_idx = 0;
            } else {
                self.rot90 = 0;
                self.flip_h = false;
                self.flip_v = false;
                self.angle_deg = 0;
            }
            return InlineEditAction::Repaint;
        }
        if rect_contains(self.btn_save, x, y) && self.can_overwrite {
            return self.build_commit(EditSaveMode::Overwrite);
        }
        if rect_contains(self.btn_save_as, x, y) {
            return self.build_commit(EditSaveMode::SaveAs);
        }

        if self.kind == InlineEditKind::Crop {
            for (i, &r) in self.ratio_rects.iter().enumerate() {
                if rect_contains(r, x, y) {
                    self.apply_ratio_preset(i);
                    return InlineEditAction::Repaint;
                }
            }
            let drag = self.hit_crop_handle(x, y);
            if drag != CropDrag::None {
                self.crop_drag = drag;
                self.drag_start_x = x;
                self.drag_start_y = y;
                self.drag_init_box = (self.crop_x0, self.crop_y0, self.crop_x1, self.crop_y1);
                return InlineEditAction::Repaint;
            }
        } else if self.kind == InlineEditKind::Transform {
            if rect_contains(self.slider_rect, x, y) {
                self.dragging_slider = true;
                self.angle_deg = angle_slider_x_to_value(self.slider_rect, x, -180, 180);
                return InlineEditAction::Repaint;
            }
            if rect_contains(self.btn_rot_l, x, y) {
                self.rot90 = (self.rot90 + 3).rem_euclid(4);
                return InlineEditAction::Repaint;
            }
            if rect_contains(self.btn_rot_r, x, y) {
                self.rot90 = (self.rot90 + 1).rem_euclid(4);
                return InlineEditAction::Repaint;
            }
            if rect_contains(self.btn_flip_h, x, y) {
                self.flip_h = !self.flip_h;
                return InlineEditAction::Repaint;
            }
            if rect_contains(self.btn_flip_v, x, y) {
                self.flip_v = !self.flip_v;
                return InlineEditAction::Repaint;
            }
        }
        InlineEditAction::None
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32, canvas_rect: D2D_RECT_F) -> bool {
        if !self.is_active() {
            return false;
        }
        self.compute_layout(canvas_rect);
        self.hover_x = x;
        self.hover_y = y;

        if self.kind == InlineEditKind::Transform && self.dragging_slider {
            self.angle_deg = angle_slider_x_to_value(self.slider_rect, x, -180, 180);
            return true;
        }
        if self.kind == InlineEditKind::Crop && self.crop_drag != CropDrag::None {
            let iw = (self.img_rect.right - self.img_rect.left).max(1.0);
            let ih = (self.img_rect.bottom - self.img_rect.top).max(1.0);
            let dx = (x - self.drag_start_x) / iw;
            let dy = (y - self.drag_start_y) / ih;
            let (ix0, iy0, ix1, iy1) = self.drag_init_box;
            let min_sz = 0.04_f32;
            let ratio = CROP_RATIOS[self.crop_ratio_idx].1;
            let img_aspect = (self.src_w as f32) / (self.src_h as f32).max(1.0);
            // Normalized aspect factor `k = nw / nh` when aspect ratio is locked.
            let k = if ratio > 0.0 { ratio / img_aspect } else { 0.0 };
            let min_w = if k > 0.0 {
                min_sz.max(min_sz * k)
            } else {
                min_sz
            };
            let min_h = if k > 0.0 { min_w / k } else { min_sz };
            let prefer_x = dx.abs() * iw >= dy.abs() * ih;

            match self.crop_drag {
                CropDrag::Move => {
                    let w = ix1 - ix0;
                    let h = iy1 - iy0;
                    let nx0 = (ix0 + dx).clamp(0.0, 1.0 - w);
                    let ny0 = (iy0 + dy).clamp(0.0, 1.0 - h);
                    self.crop_x0 = nx0;
                    self.crop_y0 = ny0;
                    self.crop_x1 = nx0 + w;
                    self.crop_y1 = ny0 + h;
                }
                CropDrag::NW => {
                    if k > 0.0 {
                        let cap_w = ix1.min(iy1 * k);
                        let raw_w = ix1 - (ix0 + dx);
                        let raw_h = iy1 - (iy0 + dy);
                        let desired_w = if prefer_x { raw_w } else { raw_h * k };
                        let nw = desired_w.clamp(min_w.min(cap_w), cap_w);
                        let nh = nw / k;
                        self.crop_x0 = (ix1 - nw).clamp(0.0, ix1);
                        self.crop_y0 = (iy1 - nh).clamp(0.0, iy1);
                        self.crop_x1 = ix1;
                        self.crop_y1 = iy1;
                    } else {
                        self.crop_x0 = (ix0 + dx).clamp(0.0, (ix1 - min_sz).max(0.0));
                        self.crop_y0 = (iy0 + dy).clamp(0.0, (iy1 - min_sz).max(0.0));
                    }
                }
                CropDrag::NE => {
                    if k > 0.0 {
                        let cap_w = (1.0 - ix0).min(iy1 * k);
                        let raw_w = (ix1 + dx) - ix0;
                        let raw_h = iy1 - (iy0 + dy);
                        let desired_w = if prefer_x { raw_w } else { raw_h * k };
                        let nw = desired_w.clamp(min_w.min(cap_w), cap_w);
                        let nh = nw / k;
                        self.crop_x0 = ix0;
                        self.crop_x1 = (ix0 + nw).clamp(ix0, 1.0);
                        self.crop_y0 = (iy1 - nh).clamp(0.0, iy1);
                        self.crop_y1 = iy1;
                    } else {
                        self.crop_x1 = (ix1 + dx).clamp((ix0 + min_sz).min(1.0), 1.0);
                        self.crop_y0 = (iy0 + dy).clamp(0.0, (iy1 - min_sz).max(0.0));
                    }
                }
                CropDrag::SW => {
                    if k > 0.0 {
                        let cap_w = ix1.min((1.0 - iy0) * k);
                        let raw_w = ix1 - (ix0 + dx);
                        let raw_h = (iy1 + dy) - iy0;
                        let desired_w = if prefer_x { raw_w } else { raw_h * k };
                        let nw = desired_w.clamp(min_w.min(cap_w), cap_w);
                        let nh = nw / k;
                        self.crop_x0 = (ix1 - nw).clamp(0.0, ix1);
                        self.crop_x1 = ix1;
                        self.crop_y0 = iy0;
                        self.crop_y1 = (iy0 + nh).clamp(iy0, 1.0);
                    } else {
                        self.crop_x0 = (ix0 + dx).clamp(0.0, (ix1 - min_sz).max(0.0));
                        self.crop_y1 = (iy1 + dy).clamp((iy0 + min_sz).min(1.0), 1.0);
                    }
                }
                CropDrag::SE => {
                    if k > 0.0 {
                        let cap_w = (1.0 - ix0).min((1.0 - iy0) * k);
                        let raw_w = (ix1 + dx) - ix0;
                        let raw_h = (iy1 + dy) - iy0;
                        let desired_w = if prefer_x { raw_w } else { raw_h * k };
                        let nw = desired_w.clamp(min_w.min(cap_w), cap_w);
                        let nh = nw / k;
                        self.crop_x0 = ix0;
                        self.crop_x1 = (ix0 + nw).clamp(ix0, 1.0);
                        self.crop_y0 = iy0;
                        self.crop_y1 = (iy0 + nh).clamp(iy0, 1.0);
                    } else {
                        self.crop_x1 = (ix1 + dx).clamp((ix0 + min_sz).min(1.0), 1.0);
                        self.crop_y1 = (iy1 + dy).clamp((iy0 + min_sz).min(1.0), 1.0);
                    }
                }
                CropDrag::N => {
                    if k > 0.0 {
                        let max_h = iy1.min(1.0 / k);
                        let nh = (iy1 - (iy0 + dy)).clamp(min_h.min(max_h), max_h);
                        let nw = (nh * k).min(1.0);
                        let cx = (ix0 + ix1) * 0.5;
                        self.crop_y0 = (iy1 - nh).clamp(0.0, iy1);
                        self.crop_y1 = iy1;
                        self.crop_x0 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
                        self.crop_x1 = self.crop_x0 + nw;
                    } else {
                        self.crop_y0 = (iy0 + dy).clamp(0.0, (iy1 - min_sz).max(0.0));
                    }
                }
                CropDrag::S => {
                    if k > 0.0 {
                        let max_h = (1.0 - iy0).min(1.0 / k);
                        let nh = ((iy1 + dy) - iy0).clamp(min_h.min(max_h), max_h);
                        let nw = (nh * k).min(1.0);
                        let cx = (ix0 + ix1) * 0.5;
                        self.crop_y0 = iy0;
                        self.crop_y1 = (iy0 + nh).clamp(iy0, 1.0);
                        self.crop_x0 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
                        self.crop_x1 = self.crop_x0 + nw;
                    } else {
                        self.crop_y1 = (iy1 + dy).clamp((iy0 + min_sz).min(1.0), 1.0);
                    }
                }
                CropDrag::W => {
                    if k > 0.0 {
                        let max_w = ix1.min(k);
                        let nw = (ix1 - (ix0 + dx)).clamp(min_w.min(max_w), max_w);
                        let nh = (nw / k).min(1.0);
                        let cy = (iy0 + iy1) * 0.5;
                        self.crop_x0 = (ix1 - nw).clamp(0.0, ix1);
                        self.crop_x1 = ix1;
                        self.crop_y0 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
                        self.crop_y1 = self.crop_y0 + nh;
                    } else {
                        self.crop_x0 = (ix0 + dx).clamp(0.0, (ix1 - min_sz).max(0.0));
                    }
                }
                CropDrag::E => {
                    if k > 0.0 {
                        let max_w = (1.0 - ix0).min(k);
                        let nw = ((ix1 + dx) - ix0).clamp(min_w.min(max_w), max_w);
                        let nh = (nw / k).min(1.0);
                        let cy = (iy0 + iy1) * 0.5;
                        self.crop_x0 = ix0;
                        self.crop_x1 = (ix0 + nw).clamp(ix0, 1.0);
                        self.crop_y0 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
                        self.crop_y1 = self.crop_y0 + nh;
                    } else {
                        self.crop_x1 = (ix1 + dx).clamp((ix0 + min_sz).min(1.0), 1.0);
                    }
                }
                CropDrag::None => {}
            }
            return true;
        }
        let next_ctrl = self.hit_control(x, y);
        if next_ctrl != self.hovered_ctrl {
            self.hovered_ctrl = next_ctrl;
            return true;
        }
        false
    }

    pub fn on_mouse_up(&mut self) -> bool {
        let was_dragging = self.crop_drag != CropDrag::None || self.dragging_slider;
        self.crop_drag = CropDrag::None;
        self.dragging_slider = false;
        was_dragging
    }

    pub fn on_key_down(&mut self, vk: u16) -> InlineEditAction {
        if !self.is_active() {
            return InlineEditAction::None;
        }
        if vk == VK_ESCAPE.0 {
            return InlineEditAction::Cancel;
        }
        if vk == VK_SPACE.0 {
            if !self.holding_space {
                self.holding_space = true;
                return InlineEditAction::Repaint;
            }
            return InlineEditAction::None;
        }
        if vk == VK_RETURN.0 {
            let mode = if self.can_overwrite {
                EditSaveMode::Overwrite
            } else {
                EditSaveMode::SaveAs
            };
            return self.build_commit(mode);
        }
        if self.kind == InlineEditKind::Transform {
            if vk == VK_LEFT.0 {
                self.angle_deg = (self.angle_deg - 1).clamp(-180, 180);
                return InlineEditAction::Repaint;
            }
            if vk == VK_RIGHT.0 {
                self.angle_deg = (self.angle_deg + 1).clamp(-180, 180);
                return InlineEditAction::Repaint;
            }
        }
        InlineEditAction::None
    }

    pub fn on_key_up(&mut self, vk: u16) -> bool {
        if self.is_active() && vk == VK_SPACE.0 && self.holding_space {
            self.holding_space = false;
            return true;
        }
        false
    }

    pub fn cursor_at(&self, x: f32, y: f32) -> PCWSTR {
        if rect_contains(self.bar_rect, x, y) {
            let ctrl = self.hit_control(x, y);
            let interactive = (ctrl != 0 && !(ctrl == 1 && !self.can_overwrite))
                || (self.kind == InlineEditKind::Transform
                    && rect_contains(self.slider_rect, x, y));
            return if interactive { IDC_HAND } else { IDC_ARROW };
        }
        if self.kind == InlineEditKind::Crop {
            match self.hit_crop_handle(x, y) {
                CropDrag::NW | CropDrag::SE => IDC_SIZENWSE,
                CropDrag::NE | CropDrag::SW => IDC_SIZENESW,
                CropDrag::N | CropDrag::S => IDC_SIZENS,
                CropDrag::W | CropDrag::E => IDC_SIZEWE,
                CropDrag::Move => IDC_SIZEALL,
                CropDrag::None => IDC_ARROW,
            }
        } else {
            IDC_ARROW
        }
    }

    fn build_commit(&self, mode: EditSaveMode) -> InlineEditAction {
        match self.kind {
            InlineEditKind::Crop => {
                let (x, y, w, h) = self.crop_pixel_rect();
                InlineEditAction::CommitCrop { x, y, w, h, mode }
            }
            InlineEditKind::Transform => InlineEditAction::CommitTransform {
                rot90: self.rot90,
                flip_h: self.flip_h,
                flip_v: self.flip_v,
                angle_deg: self.angle_deg,
                mode,
            },
            InlineEditKind::None => InlineEditAction::None,
        }
    }
}
