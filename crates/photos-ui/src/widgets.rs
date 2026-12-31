use std::f32::consts::PI;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT, ID2D1Bitmap1, ID2D1Brush,
    ID2D1DeviceContext, ID2D1DeviceContext5, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, IDWriteTextFormat,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::icons::{IconId, IconRenderer};
use crate::render_context::RenderContext;
use crate::theme::ThemePalette;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WidgetState {
    pub hovered: bool,
    pub pressed: bool,
    pub disabled: bool,
    pub checked: bool,
    /// Visible 2px accent ring only for keyboard focus.
    pub focused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
    ZoomPill,
    PresetChip,
}

#[inline]
pub fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[inline]
pub fn point_f(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

#[inline]
pub fn rect_contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[inline]
pub fn lerp_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

#[inline]
pub fn mat_identity() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
    }
}

#[inline]
pub fn mat_translation(x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: x,
        M32: y,
    }
}

#[inline]
pub fn mat_scale(sx: f32, sy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: sx,
        M12: 0.0,
        M21: 0.0,
        M22: sy,
        M31: 0.0,
        M32: 0.0,
    }
}

#[inline]
pub fn mat_rotation(deg: f32) -> Matrix3x2 {
    let rad = deg * (PI / 180.0);
    let c = rad.cos();
    let s = rad.sin();
    Matrix3x2 {
        M11: c,
        M12: s,
        M21: -s,
        M22: c,
        M31: 0.0,
        M32: 0.0,
    }
}

#[inline]
pub fn mat_rotation_around(deg: f32, cx: f32, cy: f32) -> Matrix3x2 {
    mat_mul(
        mat_mul(mat_translation(-cx, -cy), mat_rotation(deg)),
        mat_translation(cx, cy),
    )
}

#[inline]
pub fn mat_mul(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

pub fn make_brush(dc: &ID2D1DeviceContext5, c: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
    // SAFETY: Creating a solid-color brush on a valid Direct2D device context.
    unsafe { dc.CreateSolidColorBrush(&c, None) }.ok()
}

pub fn draw_text_u16(
    dc: &ID2D1DeviceContext5,
    wide: &[u16],
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
    options: D2D1_DRAW_TEXT_OPTIONS,
) {
    let base_brush: ID2D1Brush = brush.clone().into();
    // SAFETY: Disambiguating `ID2D1RenderTarget::DrawText` from `ID2D1DeviceContext4::DrawText`.
    unsafe {
        ID2D1RenderTarget::DrawText(
            dc,
            wide,
            fmt,
            &rect,
            &base_brush,
            options,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

pub fn draw_text(
    dc: &ID2D1DeviceContext5,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
    options: D2D1_DRAW_TEXT_OPTIONS,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    draw_text_u16(dc, &wide, fmt, rect, brush, options);
}

/// Draws text using OpenType Tabular Figures (`tnum`) so changing numeric readouts never jump horizontally.
pub fn draw_tabular_text(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
    options: D2D1_DRAW_TEXT_OPTIONS,
) {
    let w = (rect.right - rect.left).max(1.0);
    let h = (rect.bottom - rect.top).max(1.0);
    if let Some(layout) = rc.create_tabular_text_layout_str(text, fmt, w, h) {
        let base_brush: ID2D1Brush = brush.clone().into();
        // SAFETY: Disambiguating `ID2D1RenderTarget::DrawTextLayout` on valid DC, layout, and brush.
        unsafe {
            ID2D1RenderTarget::DrawTextLayout(
                dc,
                point_f(rect.left, rect.top),
                &layout,
                &base_brush,
                options,
            );
        }
    } else {
        draw_text(dc, text, fmt, rect, brush, options);
    }
}

/// Draws a true GPU Gaussian-blurred outer drop shadow for a rounded rectangle.
/// Because the interior is punched out in the cached shadow bitmap, translucent surfaces
/// drawn on top never exhibit shadow edge bleed-through or hard stepped layers.
pub fn draw_rounded_shadow(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    rect: D2D_RECT_F,
    radius: f32,
    blur_std_dev: f32,
    offset_y: f32,
    shadow_opacity: f32,
) {
    let op = shadow_opacity.clamp(0.0, 1.0);
    if op <= 0.005 {
        return;
    }
    let sr = snap_rect_px(dc, rect);
    let w = sr.right - sr.left;
    let h = sr.bottom - sr.top;
    if w <= 0.5 || h <= 0.5 {
        return;
    }
    let mut dpi_x = 96.0_f32;
    let mut dpi_y = 96.0_f32;
    // SAFETY: Querying DPI from a valid Direct2D device context.
    unsafe {
        dc.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    if let Some(sh) = rc.get_or_create_rounded_shadow(w, h, radius, blur_std_dev, offset_y, dpi_x) {
        let dst = rect_f(
            sr.left - sh.pad_dip,
            sr.top - sh.pad_dip,
            sr.left - sh.pad_dip + sh.bmp_w_dip,
            sr.top - sh.pad_dip + sh.bmp_h_dip,
        );
        draw_bitmap(dc, &sh.bitmap, dst, op, D2D1_INTERPOLATION_MODE_LINEAR);
    }
}

/// Draws an elevated frosted-glass floating pill/panel with a smooth GPU Gaussian outer drop shadow
/// and a single crisp 1px hairline border (no stepped shadow plates or double borders).
pub fn draw_glass_pill(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    rect: D2D_RECT_F,
    radius: f32,
    p: &ThemePalette,
    opacity: f32,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.01 {
        return;
    }
    let sr = snap_rect_px(dc, rect);
    draw_rounded_shadow(dc, rc, sr, radius, 6.0, 3.0, p.shadow_color.a * op);

    let mut fill = p.surface_glass;
    fill.a *= op;
    fill_rounded(dc, sr, radius, fill);

    let mut border = p.border_hairline;
    border.a *= op;
    stroke_rounded(dc, sr, radius, border, 1.0);
}

/// Draws a compact metadata badge chip (e.g., `[WEBP]`, `[3840 × 2160]`, `[1.84 MB]`) using tabular numerals.
pub fn draw_badge_chip(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    rect: D2D_RECT_F,
    text: &str,
    p: &ThemePalette,
    accent: bool,
) {
    let bg = if accent {
        p.accent_subtle
    } else {
        p.surface_card
    };
    let border = if accent {
        let mut c = p.accent;
        c.a = 0.35;
        c
    } else {
        p.border_subtle
    };
    let fg = if accent { p.accent } else { p.text_primary };

    fill_rounded(dc, rect, 6.0, bg);
    stroke_rounded(dc, rect, 6.0, border, 1.0);

    if let (Some(fmt), Some(brush)) = (
        rc.create_text_format(
            11.0,
            if accent {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ),
        make_brush(dc, fg),
    ) {
        draw_tabular_text(
            dc,
            rc,
            text,
            &fmt,
            rect,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

pub fn snap_rect_px(dc: &ID2D1DeviceContext5, r: D2D_RECT_F) -> D2D_RECT_F {
    let mut dpi_x = 96.0_f32;
    let mut dpi_y = 96.0_f32;
    // SAFETY: Reading DPI from a valid Direct2D device context.
    unsafe {
        dc.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    let sx = (dpi_x / 96.0).max(1.0);
    let sy = (dpi_y / 96.0).max(1.0);
    D2D_RECT_F {
        left: (r.left * sx).round() / sx,
        top: (r.top * sy).round() / sy,
        right: (r.right * sx).round() / sx,
        bottom: (r.bottom * sy).round() / sy,
    }
}

pub fn fill_rect(dc: &ID2D1DeviceContext5, r: D2D_RECT_F, fill: D2D1_COLOR_F) {
    if fill.a <= 0.001 {
        return;
    }
    let Some(brush) = make_brush(dc, fill) else {
        return;
    };
    // SAFETY: Filling a rectangle on a valid Direct2D device context.
    unsafe {
        dc.FillRectangle(&r, &brush);
    }
}

pub fn stroke_rect(dc: &ID2D1DeviceContext5, r: D2D_RECT_F, stroke: D2D1_COLOR_F, width: f32) {
    if stroke.a <= 0.001 || width <= 0.0 {
        return;
    }
    let Some(brush) = make_brush(dc, stroke) else {
        return;
    };
    // SAFETY: Stroking a rectangle on a valid Direct2D device context.
    unsafe {
        dc.DrawRectangle(&r, &brush, width, None);
    }
}

pub fn draw_line(
    dc: &ID2D1DeviceContext5,
    p0: Vector2,
    p1: Vector2,
    stroke: D2D1_COLOR_F,
    width: f32,
) {
    if stroke.a <= 0.001 || width <= 0.0 {
        return;
    }
    let Some(brush) = make_brush(dc, stroke) else {
        return;
    };
    // SAFETY: Drawing a line segment on a valid Direct2D device context.
    unsafe {
        dc.DrawLine(p0, p1, &brush, width, None);
    }
}

pub fn fill_circle(dc: &ID2D1DeviceContext5, cx: f32, cy: f32, radius: f32, fill: D2D1_COLOR_F) {
    if fill.a <= 0.001 || radius <= 0.0 {
        return;
    }
    let Some(brush) = make_brush(dc, fill) else {
        return;
    };
    let ell = D2D1_ELLIPSE {
        point: point_f(cx, cy),
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: Drawing a filled circle on a valid Direct2D device context.
    unsafe {
        dc.FillEllipse(&ell, &brush);
    }
}

pub fn stroke_circle(
    dc: &ID2D1DeviceContext5,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke: D2D1_COLOR_F,
    width: f32,
) {
    if stroke.a <= 0.001 || radius <= 0.0 || width <= 0.0 {
        return;
    }
    let Some(brush) = make_brush(dc, stroke) else {
        return;
    };
    let ell = D2D1_ELLIPSE {
        point: point_f(cx, cy),
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: Drawing a stroked circle on a valid Direct2D device context.
    unsafe {
        dc.DrawEllipse(&ell, &brush, width, None);
    }
}

pub fn draw_bitmap(
    dc: &ID2D1DeviceContext5,
    bmp: &ID2D1Bitmap1,
    dst: D2D_RECT_F,
    opacity: f32,
    mode: D2D1_INTERPOLATION_MODE,
) {
    if opacity <= 0.001 {
        return;
    }
    // SAFETY: Drawing a GPU bitmap onto a valid Direct2D device context.
    unsafe {
        ID2D1DeviceContext::DrawBitmap(dc, bmp, Some(&dst), opacity, mode, None, None);
    }
}

/// Pushes an axis-aligned clip rect for the duration of `f` and guarantees `PopAxisAlignedClip`
/// via an RAII drop guard so clips can never become unbalanced on early return.
pub fn with_clip<R>(dc: &ID2D1DeviceContext5, rect: D2D_RECT_F, f: impl FnOnce() -> R) -> R {
    struct ClipGuard<'a>(&'a ID2D1DeviceContext5);
    impl Drop for ClipGuard<'_> {
        fn drop(&mut self) {
            // SAFETY: Matching `PopAxisAlignedClip` for the `PushAxisAlignedClip` pushed below.
            unsafe {
                self.0.PopAxisAlignedClip();
            }
        }
    }
    // SAFETY: Pushing an axis-aligned clip onto a valid Direct2D device context.
    unsafe {
        dc.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED);
    }
    let _guard = ClipGuard(dc);
    f()
}

pub fn fill_rounded(dc: &ID2D1DeviceContext5, r: D2D_RECT_F, radius: f32, fill: D2D1_COLOR_F) {
    if fill.a <= 0.001 {
        return;
    }
    let Some(brush) = make_brush(dc, fill) else {
        return;
    };
    let sr = snap_rect_px(dc, r);
    let rr = D2D1_ROUNDED_RECT {
        rect: sr,
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: Drawing a filled rounded rectangle on a valid device context.
    unsafe {
        dc.FillRoundedRectangle(&rr, &brush);
    }
}

pub fn stroke_rounded(
    dc: &ID2D1DeviceContext5,
    r: D2D_RECT_F,
    radius: f32,
    stroke: D2D1_COLOR_F,
    width: f32,
) {
    if stroke.a <= 0.001 || width <= 0.0 {
        return;
    }
    let Some(brush) = make_brush(dc, stroke) else {
        return;
    };
    let mut dpi_x = 96.0_f32;
    let mut dpi_y = 96.0_f32;
    // SAFETY: Reading DPI from a valid Direct2D device context.
    unsafe {
        dc.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    let sx = (dpi_x / 96.0).max(1.0);
    let sy = (dpi_y / 96.0).max(1.0);
    let sw = (width * sx).round().max(1.0) / sx;
    let sh = (width * sy).round().max(1.0) / sy;
    let sr = snap_rect_px(dc, r);
    let inset = D2D_RECT_F {
        left: sr.left + sw * 0.5,
        top: sr.top + sh * 0.5,
        right: sr.right - sw * 0.5,
        bottom: sr.bottom - sh * 0.5,
    };
    let rad = (radius - sw * 0.5).max(0.0);
    let rr = D2D1_ROUNDED_RECT {
        rect: inset,
        radiusX: rad,
        radiusY: rad,
    };
    // SAFETY: Drawing a stroked rounded rectangle on a valid device context.
    unsafe {
        dc.DrawRoundedRectangle(&rr, &brush, sw, None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionGlyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// Draws a pixel-snapped native Windows caption glyph (`—`, `□`, `❐`, `×`) with exact integer
/// physical stroke widths so horizontal and vertical bars never smear across two half-coverage rows.
pub fn draw_caption_glyph(
    dc: &ID2D1DeviceContext5,
    rect: D2D_RECT_F,
    glyph: CaptionGlyph,
    color: D2D1_COLOR_F,
) {
    let Some(pen) = make_brush(dc, color) else {
        return;
    };
    let mut dpi_x = 96.0_f32;
    let mut dpi_y = 96.0_f32;
    // SAFETY: Reading DPI from a valid Direct2D device context.
    unsafe {
        dc.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    let scale = (dpi_x / 96.0).max(1.0);
    let px_snap = |v: f32| (v * scale).round() / scale;
    let t = (1.0 * scale).round().max(1.0) / scale;
    let glyph_sz = (10.0 * scale).round() / scale;
    let restore_off = (2.0 * scale).round().max(1.0) / scale;
    let restore_front = glyph_sz - restore_off;

    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let x0 = px_snap(cx - glyph_sz * 0.5);
    let y0 = px_snap(cy - glyph_sz * 0.5);
    let x1 = x0 + glyph_sz;
    let y1 = y0 + glyph_sz;

    // SAFETY: Drawing pixel-aligned Windows caption glyphs on valid Direct2D device context.
    unsafe {
        let fill_rect = |l: f32, top: f32, r: f32, b: f32| {
            dc.FillRectangle(&rect_f(l, top, r, b), &pen);
        };
        match glyph {
            CaptionGlyph::Minimize => {
                let my = px_snap(cy - t * 0.5);
                fill_rect(x0, my, x1, my + t);
            }
            CaptionGlyph::Maximize => {
                fill_rect(x0, y0, x1, y0 + t);
                fill_rect(x0, y1 - t, x1, y1);
                fill_rect(x0, y0, x0 + t, y1);
                fill_rect(x1 - t, y0, x1, y1);
            }
            CaptionGlyph::Restore => {
                let fx0 = x0;
                let fy0 = y0 + restore_off;
                let fx1 = fx0 + restore_front;
                let fy1 = fy0 + restore_front;
                fill_rect(fx0, fy0, fx1, fy0 + t);
                fill_rect(fx0, fy1 - t, fx1, fy1);
                fill_rect(fx0, fy0, fx0 + t, fy1);
                fill_rect(fx1 - t, fy0, fx1, fy1);

                let bx0 = fx0 + restore_off;
                let by0 = y0;
                let bx1 = x1;
                let by1 = fy1 - restore_off;
                fill_rect(bx0, by0, bx0 + t, fy0);
                fill_rect(bx0, by0, bx1, by0 + t);
                fill_rect(bx1 - t, by0, bx1, by1);
                fill_rect(fx1, by1 - t, bx1, by1);
            }
            CaptionGlyph::Close => {
                // On a 45-degree diagonal, a 1px perpendicular stroke has a sqrt(2)-wide
                // scanline footprint; scaling to 0.85*t matches the exact visual weight of
                // 1px axis-aligned Minimize/Restore strokes and native Windows 11 Close (`×`).
                let inset = t * 0.15;
                let diag_w = t * 0.85;
                dc.DrawLine(
                    point_f(x0 + inset, y0 + inset),
                    point_f(x1 - inset, y1 - inset),
                    &pen,
                    diag_w,
                    None,
                );
                dc.DrawLine(
                    point_f(x1 - inset, y0 + inset),
                    point_f(x0 + inset, y1 - inset),
                    &pen,
                    diag_w,
                    None,
                );
            }
        }
    }
}

pub fn draw_focus_ring(dc: &ID2D1DeviceContext5, r: D2D_RECT_F, radius: f32, p: &ThemePalette) {
    let outer = rect_f(r.left - 2.0, r.top - 2.0, r.right + 2.0, r.bottom + 2.0);
    stroke_rounded(dc, outer, radius + 2.0, p.accent, 2.0);
}

pub fn draw_card(dc: &ID2D1DeviceContext5, r: D2D_RECT_F, p: &ThemePalette, radius: f32) {
    fill_rounded(dc, r, radius, p.surface_card);
    stroke_rounded(dc, r, radius, p.border_subtle, 1.0);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_icon_button(
    dc: &ID2D1DeviceContext5,
    icons: &mut IconRenderer,
    rect: D2D_RECT_F,
    icon: IconId,
    icon_size: f32,
    st: &WidgetState,
    p: &ThemePalette,
    is_danger: bool,
    accent_when_checked: bool,
) {
    let mut bg = D2D1_COLOR_F {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    if !st.disabled {
        if is_danger {
            if st.pressed || st.hovered {
                bg = p.danger_subtle;
            }
        } else if st.pressed {
            bg = p.surface_pressed;
        } else if st.checked {
            bg = p.accent_subtle;
        } else if st.hovered {
            bg = p.surface_hover;
        }
    }
    fill_rounded(dc, rect, 6.0, bg);

    let mut ic_col = p.icon_toolbar;
    if st.disabled {
        ic_col = p.text_disabled;
    } else if st.checked && accent_when_checked {
        ic_col = p.accent;
    }

    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let half = icon_size * 0.5;
    icons.draw_icon(
        dc,
        icon,
        rect_f(cx - half, cy - half, cx + half, cy + half),
        ic_col,
    );

    if st.focused && !st.disabled {
        draw_focus_ring(dc, rect, 6.0, p);
    }
}

pub fn draw_button(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    rect: D2D_RECT_F,
    label: &str,
    variant: ButtonVariant,
    st: &WidgetState,
    p: &ThemePalette,
) {
    let mut bg = D2D1_COLOR_F::default();
    let mut border = D2D1_COLOR_F::default();
    let fg;
    let mut font_size = 13.0_f32;
    let weight = if variant == ButtonVariant::Primary {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };

    match variant {
        ButtonVariant::Primary => {
            if st.disabled {
                bg = p.surface_hover;
                fg = p.text_disabled;
            } else {
                bg = if st.pressed {
                    lerp_color(p.accent, p.surface_pressed, 0.14)
                } else if st.hovered {
                    p.accent_hover
                } else {
                    p.accent
                };
                fg = p.accent_text;
            }
        }
        ButtonVariant::Secondary => {
            border = if st.hovered && !st.disabled {
                p.border_strong
            } else {
                p.border_subtle
            };
            bg = if st.disabled {
                p.surface_card
            } else if st.pressed {
                p.control_pressed
            } else if st.hovered {
                p.control_hover
            } else {
                p.control_bg
            };
            fg = if st.disabled {
                p.text_disabled
            } else {
                p.text_primary
            };
        }
        ButtonVariant::Danger => {
            bg = if st.pressed {
                lerp_color(p.danger, p.surface_pressed, 0.16)
            } else if st.hovered {
                p.danger_hover
            } else {
                p.danger
            };
            fg = p.danger_text;
        }
        ButtonVariant::ZoomPill => {
            font_size = 12.0;
            if st.disabled {
                fg = p.text_disabled;
            } else {
                if st.pressed {
                    bg = p.surface_pressed;
                } else if st.hovered {
                    bg = p.surface_hover;
                }
                fg = p.text_primary;
            }
        }
        ButtonVariant::PresetChip => {
            font_size = 12.0;
            if st.checked {
                bg = p.accent_subtle;
                border = p.accent;
                fg = p.accent;
            } else if st.pressed {
                bg = p.control_pressed;
                border = p.border_strong;
                fg = p.text_primary;
            } else if st.hovered {
                bg = p.control_hover;
                border = p.border_strong;
                fg = p.text_primary;
            } else {
                bg = p.control_bg;
                border = p.border_subtle;
                fg = p.text_secondary;
            }
        }
    }

    let radius = match variant {
        ButtonVariant::ZoomPill => 14.0,
        ButtonVariant::PresetChip => 12.0,
        _ => 6.0,
    };
    fill_rounded(dc, rect, radius, bg);
    if border.a > 0.001 {
        stroke_rounded(dc, rect, radius, border, 1.0);
    }

    if let (Some(fmt), Some(brush)) = (
        rc.create_text_format(
            font_size,
            weight,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ),
        make_brush(dc, fg),
    ) {
        if matches!(variant, ButtonVariant::ZoomPill | ButtonVariant::PresetChip) {
            draw_tabular_text(
                dc,
                rc,
                label,
                &fmt,
                rect,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        } else {
            draw_text(dc, label, &fmt, rect, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    if st.focused && !st.disabled {
        draw_focus_ring(dc, rect, radius, p);
    }
}

pub fn draw_checkbox(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    icons: &mut IconRenderer,
    rect: D2D_RECT_F,
    label: &str,
    st: &WidgetState,
    p: &ThemePalette,
) {
    let cy = (rect.top + rect.bottom) * 0.5;
    let box_sz = 16.0_f32;
    let bx = if label.is_empty() {
        rect_f(
            (rect.left + rect.right - box_sz) * 0.5,
            cy - box_sz * 0.5,
            (rect.left + rect.right + box_sz) * 0.5,
            cy + box_sz * 0.5,
        )
    } else {
        rect_f(
            rect.left,
            cy - box_sz * 0.5,
            rect.left + box_sz,
            cy + box_sz * 0.5,
        )
    };

    if st.checked {
        let fill = if st.hovered { p.accent_hover } else { p.accent };
        fill_rounded(dc, bx, 3.5, fill);
        icons.draw_icon(dc, IconId::Check, bx, p.accent_text);
    } else {
        fill_rounded(dc, bx, 3.5, p.surface_panel);
        stroke_rounded(
            dc,
            bx,
            3.5,
            if st.hovered {
                p.accent
            } else {
                p.border_strong
            },
            1.0,
        );
    }

    if !label.is_empty() {
        let text_rect = rect_f(bx.right + 8.0, rect.top, rect.right, rect.bottom);
        if let (Some(fmt), Some(brush)) = (
            rc.create_text_format(
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            make_brush(
                dc,
                if st.disabled {
                    p.text_disabled
                } else {
                    p.text_primary
                },
            ),
        ) {
            draw_text(
                dc,
                label,
                &fmt,
                text_rect,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    if st.focused && !st.disabled {
        draw_focus_ring(dc, if label.is_empty() { bx } else { rect }, 4.0, p);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_combobox(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    icons: &mut IconRenderer,
    rect: D2D_RECT_F,
    text: &str,
    is_open: bool,
    st: &WidgetState,
    p: &ThemePalette,
) {
    let bg = if is_open || st.pressed {
        p.control_pressed
    } else if st.hovered {
        p.control_hover
    } else {
        p.control_bg
    };
    let border = if is_open || st.focused {
        p.accent
    } else if st.hovered {
        p.border_strong
    } else {
        p.border_subtle
    };
    fill_rounded(dc, rect, 4.0, bg);
    stroke_rounded(dc, rect, 4.0, border, 1.0);

    let text_rect = rect_f(rect.left + 10.0, rect.top, rect.right - 28.0, rect.bottom);
    if let (Some(fmt), Some(brush)) = (
        rc.create_text_format(
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ),
        make_brush(dc, p.text_primary),
    ) {
        draw_text(
            dc,
            text,
            &fmt,
            text_rect,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }

    let cy = (rect.top + rect.bottom) * 0.5;
    let cx = rect.right - 14.0;
    icons.draw_icon(
        dc,
        IconId::ChevronDown,
        rect_f(cx - 8.0, cy - 8.0, cx + 8.0, cy + 8.0),
        p.icon_toolbar,
    );

    if st.focused && !is_open {
        draw_focus_ring(dc, rect, 4.0, p);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_scrollbar_v(
    dc: &ID2D1DeviceContext5,
    track_rect: D2D_RECT_F,
    content_h: f32,
    viewport_h: f32,
    scroll_y: f32,
    hovered: bool,
    p: &ThemePalette,
    out_thumb_rect: Option<&mut D2D_RECT_F>,
) {
    let mut out = out_thumb_rect;
    if let Some(ref mut r) = out {
        **r = D2D_RECT_F::default();
    }
    if content_h <= viewport_h + 1.0 || viewport_h <= 1.0 {
        return;
    }

    let track_h = ((track_rect.bottom - track_rect.top) - 4.0).max(1.0);
    let thumb_h = (track_h * (viewport_h / content_h)).max(28.0);
    let max_scroll = (content_h - viewport_h).max(1.0);
    let frac = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let ty = track_rect.top + 2.0 + frac * (track_h - thumb_h).max(0.0);

    let thumb = rect_f(track_rect.right - 6.0, ty, track_rect.right, ty + thumb_h);
    if let Some(ref mut r) = out {
        **r = thumb;
    }
    fill_rounded(
        dc,
        thumb,
        3.0,
        if hovered {
            p.scrollbar_handle_hover
        } else {
            p.scrollbar_handle
        },
    );
}

pub fn draw_loading_spinner(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    center: Vector2,
    angle_deg: f32,
    p: &ThemePalette,
) {
    let Some(brush) = make_brush(dc, p.surface_toolbar) else {
        return;
    };
    let mut bg = p.surface_toolbar;
    bg.a = 235.0 / 255.0;

    let badge = D2D1_ELLIPSE {
        point: center,
        radiusX: 21.0,
        radiusY: 21.0,
    };
    let track = D2D1_ELLIPSE {
        point: center,
        radiusX: 12.0,
        radiusY: 12.0,
    };
    let mut track_col = p.border_strong;
    track_col.a = 115.0 / 255.0;

    // SAFETY: Drawing spinner badge, track, and rotated arc geometry on valid device context.
    unsafe {
        brush.SetColor(&bg);
        dc.FillEllipse(&badge, &brush);
        brush.SetColor(&p.border_subtle);
        dc.DrawEllipse(&badge, &brush, 1.0, None);
        brush.SetColor(&track_col);
        dc.DrawEllipse(&track, &brush, 2.6, None);

        if let Some(arc) = rc.spinner_arc_geometry() {
            let mut prev = Matrix3x2::default();
            dc.GetTransform(&mut prev);
            let xf = mat_mul(
                mat_mul(mat_rotation(angle_deg), mat_translation(center.X, center.Y)),
                prev,
            );
            dc.SetTransform(&xf);
            brush.SetColor(&p.accent);
            let stroke_style = rc.round_stroke_style();
            dc.DrawGeometry(&arc, &brush, 2.6, stroke_style.as_ref());
            dc.SetTransform(&prev);
        }
    }
}

pub fn draw_toast_pill(
    dc: &ID2D1DeviceContext5,
    rc: &RenderContext,
    canvas_rect: D2D_RECT_F,
    text: &str,
    p: &ThemePalette,
) {
    if text.is_empty() {
        return;
    }
    let Some(fmt) = rc.create_text_format(
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        return;
    };
    let max_w = ((canvas_rect.right - canvas_rect.left) - 48.0).max(120.0);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let Some(layout) = rc.create_text_layout(&wide, &fmt, max_w, 80.0) else {
        return;
    };
    let mut tm = DWRITE_TEXT_METRICS::default();
    // SAFETY: Reading metrics from a valid `IDWriteTextLayout`.
    if unsafe { layout.GetMetrics(&mut tm) }.is_err() {
        return;
    }
    let pill_w = (tm.width + 36.0).min(max_w + 36.0);
    let pill_h = (tm.height + 16.0).max(34.0);
    let x = ((canvas_rect.left + canvas_rect.right - pill_w) * 0.5).max(canvas_rect.left + 12.0);
    let y = canvas_rect.top + 14.0;
    let pill = rect_f(x, y, x + pill_w, y + pill_h);

    draw_glass_pill(dc, rc, pill, pill_h * 0.5, p, 1.0);

    if let Some(fg) = make_brush(dc, p.text_primary) {
        draw_text_u16(dc, &wide, &fmt, pill, &fg, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_angle_slider(
    dc: &ID2D1DeviceContext5,
    rect: D2D_RECT_F,
    value_deg: i32,
    min_deg: i32,
    max_deg: i32,
    tick_interval: i32,
    st: &WidgetState,
    p: &ThemePalette,
) {
    const PAD_X: f32 = 10.0;
    let cy = (rect.top + rect.bottom) * 0.5;
    let x0 = rect.left + PAD_X;
    let x1 = (rect.right - PAD_X).max(x0 + 1.0);
    let span = (max_deg - min_deg).max(1) as f32;
    let val_to_x = |v: i32| -> f32 {
        let frac = ((v - min_deg) as f32 / span).clamp(0.0, 1.0);
        x0 + frac * (x1 - x0)
    };

    // 1. Precision dial ticks (-180..+180 every 45 deg, prominent 0 deg center tick)
    if tick_interval > 0 {
        let tick_b = make_brush(dc, p.border_strong);
        let zero_b = make_brush(dc, p.text_secondary);
        let mut tv = min_deg;
        while tv <= max_deg {
            let tx = val_to_x(tv);
            let is_zero = tv == 0;
            let half_h = if is_zero { 6.0 } else { 3.8 };
            let b = if is_zero {
                zero_b.as_ref()
            } else {
                tick_b.as_ref()
            };
            if let Some(brush) = b {
                // SAFETY: Drawing slider dial tick on valid device context.
                unsafe {
                    dc.DrawLine(
                        point_f(tx, cy - half_h),
                        point_f(tx, cy + half_h),
                        brush,
                        if is_zero { 1.5 } else { 1.0 },
                        None,
                    );
                }
            }
            tv += tick_interval;
        }
    }

    // 2. Groove track (4px tall, pill-rounded)
    fill_rounded(dc, rect_f(x0, cy - 2.0, x1, cy + 2.0), 2.0, p.border_strong);

    // 3. Active accent fill from 0 deg to current value
    let x_zero = val_to_x(0);
    let x_val = val_to_x(value_deg);
    if (x_val - x_zero).abs() > 0.5 {
        fill_rounded(
            dc,
            rect_f(x_zero.min(x_val), cy - 2.0, x_zero.max(x_val), cy + 2.0),
            2.0,
            p.accent,
        );
    }

    // 4. Circular thumb (7.5px rest, 8.5px hover/drag, 1.8px surface_panel rim)
    let r = if st.hovered || st.pressed { 8.5 } else { 7.5 };
    let thumb = D2D1_ELLIPSE {
        point: point_f(x_val, cy),
        radiusX: r,
        radiusY: r,
    };
    if let Some(thumb_b) = make_brush(
        dc,
        if st.hovered || st.pressed {
            p.accent_hover
        } else {
            p.accent
        },
    ) {
        // SAFETY: Drawing slider thumb fill on valid device context.
        unsafe {
            dc.FillEllipse(&thumb, &thumb_b);
        }
    }
    if let Some(rim_b) = make_brush(dc, p.surface_panel) {
        // SAFETY: Drawing slider thumb rim on valid device context.
        unsafe {
            dc.DrawEllipse(&thumb, &rim_b, 1.8, None);
        }
    }

    if st.focused {
        draw_focus_ring(dc, rect, 4.0, p);
    }
}

pub fn angle_slider_x_to_value(rect: D2D_RECT_F, x: f32, min_deg: i32, max_deg: i32) -> i32 {
    const PAD_X: f32 = 10.0;
    let track_w = ((rect.right - rect.left) - 2.0 * PAD_X).max(1.0);
    let frac = ((x - (rect.left + PAD_X)) / track_w).clamp(0.0, 1.0);
    let raw = (min_deg as f32) + frac * ((max_deg - min_deg) as f32);
    (raw.round() as i32).clamp(min_deg, max_deg)
}

pub fn measure_text_width(
    rc: &RenderContext,
    text: &str,
    size_dip: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> f32 {
    let fallback = (text.encode_utf16().count() as f32) * size_dip * 0.55;
    let Some(fmt) = rc.create_text_format(
        size_dip,
        weight,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        return fallback;
    };
    let Some(layout) = rc.create_text_layout_str(text, &fmt, 4000.0, 100.0) else {
        return fallback;
    };
    let mut tm = DWRITE_TEXT_METRICS::default();
    // SAFETY: Querying metrics on a valid `IDWriteTextLayout`.
    if unsafe { layout.GetMetrics(&mut tm) }.is_err() {
        return fallback;
    }
    tm.widthIncludingTrailingWhitespace
}
