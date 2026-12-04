use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext5, ID2D1SvgDocument};
use windows::Win32::UI::Shell::SHCreateMemStream;

use crate::widgets::{mat_mul, mat_scale, mat_translation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum IconId {
    Prev = 0,
    Next = 1,
    ZoomIn = 2,
    ZoomOut = 3,
    RotateLeft = 4,
    RotateRight = 5,
    Explorer = 6,
    Edit = 7,
    SaveAs = 8,
    Resize = 9,
    Crop = 10,
    Transform = 11,
    Delete = 12,
    Info = 13,
    Settings = 14,
    Fullscreen = 15,
    ExitFullscreen = 16,
    Close = 17,
    ImagePlaceholder = 18,
    Check = 19,
    ChevronDown = 20,
    Search = 21,
    Filmstrip = 22,
    Backdrop = 23,
    Copy = 24,
}

impl IconId {
    pub const ALL: [IconId; 25] = [
        IconId::Prev,
        IconId::Next,
        IconId::ZoomIn,
        IconId::ZoomOut,
        IconId::RotateLeft,
        IconId::RotateRight,
        IconId::Explorer,
        IconId::Edit,
        IconId::SaveAs,
        IconId::Resize,
        IconId::Crop,
        IconId::Transform,
        IconId::Delete,
        IconId::Info,
        IconId::Settings,
        IconId::Fullscreen,
        IconId::ExitFullscreen,
        IconId::Close,
        IconId::ImagePlaceholder,
        IconId::Check,
        IconId::ChevronDown,
        IconId::Search,
        IconId::Filmstrip,
        IconId::Backdrop,
        IconId::Copy,
    ];
}

/// Dedicated hand-crafted optical pixel sizes selected automatically by physical DPI size.
/// Odd strokes (1px @ 16/20, 3px @ 48) align on .5 pixel centers; even strokes (2px @ 24/32) align on integer pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum IconOpticalSize {
    Px16 = 16,
    Px20 = 20,
    Px24 = 24,
    Px32 = 32,
    Px48 = 48,
}

impl IconOpticalSize {
    pub const ALL: [IconOpticalSize; 5] = [
        IconOpticalSize::Px16,
        IconOpticalSize::Px20,
        IconOpticalSize::Px24,
        IconOpticalSize::Px32,
        IconOpticalSize::Px48,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    id: u8,
    optical_px: u8,
    rgba: u32,
}

/// Multi-size optical GPU vector SVG icon renderer using Direct2D 1.3 `ID2D1SvgDocument`.
/// Automatically chooses the exact hand-tuned optical grid (16/20/24/32/48 px) for the current DPI.
#[derive(Default)]
pub struct IconRenderer {
    cache: HashMap<CacheKey, ID2D1SvgDocument>,
}

impl IconRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn select_optical_size(physical_px: i32) -> IconOpticalSize {
        if physical_px <= 18 {
            IconOpticalSize::Px16
        } else if physical_px <= 22 {
            IconOpticalSize::Px20
        } else if physical_px <= 28 {
            IconOpticalSize::Px24
        } else if physical_px <= 40 {
            IconOpticalSize::Px32
        } else {
            IconOpticalSize::Px48
        }
    }

    pub fn draw_icon(
        &mut self,
        dc: &ID2D1DeviceContext5,
        id: IconId,
        dst_rect: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) {
        let raw_w = dst_rect.right - dst_rect.left;
        let raw_h = dst_rect.bottom - dst_rect.top;
        if raw_w <= 0.0 || raw_h <= 0.0 {
            return;
        }

        // Snap target origin and pixel dimensions to exact physical device pixels,
        // then select the matching hand-crafted optical SVG grid (16 / 20 / 24 / 32 / 48 px).
        let mut dpi_x = 96.0_f32;
        let mut dpi_y = 96.0_f32;
        // SAFETY: Querying DPI from a valid Direct2D device context.
        unsafe {
            dc.GetDpi(&mut dpi_x, &mut dpi_y);
        }
        let sx = (dpi_x / 96.0).max(1.0);
        let sy = (dpi_y / 96.0).max(1.0);

        let phys_w = ((raw_w * sx).round() as i32).max(1);
        let phys_h = ((raw_h * sy).round() as i32).max(1);
        let opt = Self::select_optical_size(phys_w.min(phys_h));
        let view_dim = (opt as u8) as f32;

        let key = CacheKey {
            id: id as u8,
            optical_px: opt as u8,
            rgba: pack_rgba(color),
        };

        let svg = if let Some(cached) = self.cache.get(&key) {
            cached.clone()
        } else {
            let mut xml = build_svg_for_size(id, opt, &color_to_hex(color));
            if color.a < 0.999 {
                let alpha = color.a.clamp(0.0, 1.0);
                xml = xml.replacen("<svg ", &format!("<svg opacity=\"{alpha:.3}\" "), 1);
            }
            let bytes = xml.as_bytes();
            // SAFETY: `SHCreateMemStream` copies the SVG XML bytes into an owned `IStream`.
            let Some(stream) = (unsafe { SHCreateMemStream(Some(bytes)) }) else {
                return;
            };
            let viewport = D2D_SIZE_F {
                width: view_dim,
                height: view_dim,
            };
            // SAFETY: Valid `IStream` and viewport dimensions passed to `ID2D1DeviceContext5::CreateSvgDocument`.
            let Ok(doc) = (unsafe { dc.CreateSvgDocument(&stream, viewport) }) else {
                return;
            };
            if self.cache.len() >= 512 {
                self.cache.clear();
            }
            self.cache.insert(key, doc.clone());
            doc
        };

        let snap_left = (dst_rect.left * sx).round() / sx;
        let snap_top = (dst_rect.top * sy).round() / sy;
        let snap_w = (phys_w as f32) / sx;
        let snap_h = (phys_h as f32) / sy;

        let mut prev_xf = Default::default();
        // SAFETY: Saving, updating, drawing SVG, and restoring the Direct2D transform.
        unsafe {
            dc.GetTransform(&mut prev_xf);
            let scale_xf = mat_scale(snap_w / view_dim, snap_h / view_dim);
            let trans_xf = mat_translation(snap_left, snap_top);
            let xf = mat_mul(mat_mul(scale_xf, trans_xf), prev_xf);
            dc.SetTransform(&xf);
            dc.DrawSvgDocument(&svg);
            dc.SetTransform(&prev_xf);
        }
    }
}

fn color_to_hex(c: D2D1_COLOR_F) -> String {
    let ch = |v: f32| -> u8 { (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8 };
    format!("#{:02X}{:02X}{:02X}", ch(c.r), ch(c.g), ch(c.b))
}

fn pack_rgba(c: D2D1_COLOR_F) -> u32 {
    let ch = |v: f32| -> u32 { (v * 255.0 + 0.5).clamp(0.0, 255.0) as u32 };
    (ch(c.r) << 24) | (ch(c.g) << 16) | (ch(c.b) << 8) | ch(c.a)
}

fn wrap_svg(dim: i32, stroke_w: &str, hex: &str, body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 180);
    out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ");
    out.push_str(&dim.to_string());
    out.push(' ');
    out.push_str(&dim.to_string());
    out.push_str("\" fill=\"none\" stroke=\"");
    out.push_str(hex);
    out.push_str("\" stroke-width=\"");
    out.push_str(stroke_w);
    out.push_str("\" stroke-linecap=\"round\" stroke-linejoin=\"round\">");
    out.push_str(body);
    out.push_str("</svg>");
    out
}

// ============================================================================
// 16x16 Optical Grid — exact 1px solid strokes on .5 pixel centers
// ============================================================================
fn build_svg_16(id: IconId, hex: &str) -> String {
    match id {
        IconId::Prev => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<polyline points="10.5 3 5.5 8 10.5 13"/>"#,
        ),
        IconId::Next => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<polyline points="5.5 3 10.5 8 5.5 13"/>"#,
        ),
        IconId::ZoomIn => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<circle cx="6.5" cy="6.5" r="5"/>"#,
                r#"<line x1="10.2" y1="10.2" x2="14.5" y2="14.5"/>"#,
                r#"<line x1="4.5" y1="6.5" x2="8.5" y2="6.5"/>"#,
                r#"<line x1="6.5" y1="4.5" x2="6.5" y2="8.5"/>"#,
            ),
        ),
        IconId::ZoomOut => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<circle cx="6.5" cy="6.5" r="5"/>"#,
                r#"<line x1="10.2" y1="10.2" x2="14.5" y2="14.5"/>"#,
                r#"<line x1="4.5" y1="6.5" x2="8.5" y2="6.5"/>"#,
            ),
        ),
        IconId::RotateLeft => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M3.5 8.5a5 5 0 1 0 1-3"/>"#,
                r#"<polyline points="4.5 2.5 4.5 5.5 7.5 5.5"/>"#,
            ),
        ),
        IconId::RotateRight => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M12.5 8.5a5 5 0 1 1-1-3"/>"#,
                r#"<polyline points="11.5 2.5 11.5 5.5 8.5 5.5"/>"#,
            ),
        ),
        IconId::Explorer => wrap_svg(
            16,
            "1",
            hex,
            r#"<path d="M1.5 4.5a1 1 0 0 1 1-1h3.5l1.5 2h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/>"#,
        ),
        IconId::Edit => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M8.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5"/>"#,
                r#"<path d="M12.5 1.5l2 2-6.5 6.5-2.5.5.5-2.5z"/>"#,
            ),
        ),
        IconId::SaveAs => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M2.5 3.5a1 1 0 0 1 1-1h8l2 2v8a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1z"/>"#,
                r#"<path d="M5.5 2.5v3h5v-3"/>"#,
                r#"<path d="M4.5 13.5v-4h7v4"/>"#,
            ),
        ),
        IconId::Resize => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/>"#,
                r#"<path d="M2.5 8.5h4a1 1 0 0 1 1 1v4"/>"#,
                r#"<polyline points="9.5 4.5 11.5 4.5 11.5 6.5"/>"#,
                r#"<line x1="11.5" y1="4.5" x2="8.5" y2="7.5"/>"#,
            ),
        ),
        IconId::Crop => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M4.5 1.5v9a1 1 0 0 0 1 1h9"/>"#,
                r#"<path d="M1.5 4.5h9a1 1 0 0 1 1 1v9"/>"#,
            ),
        ),
        IconId::Transform => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<line x1="7.5" y1="2" x2="7.5" y2="14" stroke-dasharray="1.5 2"/>"#,
                r#"<path d="M5.5 4.5L1.5 12.5h4z"/>"#,
                r#"<path d="M9.5 4.5L13.5 12.5h-4z"/>"#,
            ),
        ),
        IconId::Delete => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<line x1="2.5" y1="4.5" x2="13.5" y2="4.5"/>"#,
                r#"<path d="M6.5 4.5v-1a1 1 0 0 1 1-1h1a1 1 0 0 1 1 1v1"/>"#,
                r#"<path d="M3.5 4.5l.8 8a1 1 0 0 0 1 1h5.4a1 1 0 0 0 1-1l.8-8"/>"#,
                r#"<line x1="6.5" y1="7.5" x2="6.5" y2="11.5"/>"#,
                r#"<line x1="9.5" y1="7.5" x2="9.5" y2="11.5"/>"#,
            ),
        ),
        IconId::Info => {
            let body = format!(
                r#"<circle cx="7.5" cy="7.5" r="6"/><line x1="7.5" y1="7.5" x2="7.5" y2="10.5"/><circle cx="7.5" cy="4.7" r="0.75" fill="{hex}" stroke="none"/>"#
            );
            wrap_svg(16, "1", hex, &body)
        }
        IconId::Settings => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<path d="M6.76 3.52 L6.85 1.5 L9.15 1.5 L9.24 3.52 A4.65 4.65 0 0 1 11.26 4.68 L13.06 3.76 L14.2 5.74 L12.5 6.84 A4.65 4.65 0 0 1 12.5 9.16 L14.2 10.26 L13.06 12.24 L11.26 11.32 A4.65 4.65 0 0 1 9.24 12.48 L9.15 14.5 L6.85 14.5 L6.76 12.48 A4.65 4.65 0 0 1 4.74 11.32 L2.94 12.24 L1.8 10.26 L3.5 9.16 A4.65 4.65 0 0 1 3.5 6.84 L1.8 5.74 L2.94 3.76 L4.74 4.68 A4.65 4.65 0 0 1 6.76 3.52Z"/>"#,
                r#"<circle cx="8" cy="8" r="2.05"/>"#,
            ),
        ),
        IconId::Fullscreen => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<polyline points="9.5 2.5 13.5 2.5 13.5 6.5"/>"#,
                r#"<line x1="13.5" y1="2.5" x2="9.5" y2="6.5"/>"#,
                r#"<polyline points="6.5 13.5 2.5 13.5 2.5 9.5"/>"#,
                r#"<line x1="2.5" y1="13.5" x2="6.5" y2="9.5"/>"#,
            ),
        ),
        IconId::ExitFullscreen => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<polyline points="2.5 9.5 6.5 9.5 6.5 13.5"/>"#,
                r#"<line x1="6.5" y1="9.5" x2="2.5" y2="13.5"/>"#,
                r#"<polyline points="13.5 6.5 9.5 6.5 9.5 2.5"/>"#,
                r#"<line x1="9.5" y1="6.5" x2="13.5" y2="2.5"/>"#,
            ),
        ),
        IconId::Close => wrap_svg(
            16,
            "1.25",
            hex,
            concat!(
                r#"<line x1="3.5" y1="3.5" x2="12.5" y2="12.5"/>"#,
                r#"<line x1="12.5" y1="3.5" x2="3.5" y2="12.5"/>"#,
            ),
        ),
        IconId::ImagePlaceholder => wrap_svg(
            16,
            "1",
            hex,
            concat!(
                r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/>"#,
                r#"<circle cx="10.5" cy="5.5" r="1"/>"#,
                r#"<path d="M2.5 11.5l3-3 2 2 2-2 4 3"/>"#,
            ),
        ),
        IconId::Check => wrap_svg(
            16,
            "1.6",
            hex,
            r#"<polyline points="3.5 8.5 6.5 11.5 12.5 4.5"/>"#,
        ),
        IconId::ChevronDown => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<polyline points="4 6.5 8 10.5 12 6.5"/>"#,
        ),
        IconId::Search => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<circle cx="7" cy="7" r="4.5"/><line x1="10.5" y1="10.5" x2="14" y2="14"/>"#,
        ),
        IconId::Filmstrip => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<rect x="2" y="3.5" width="12" height="9" rx="1.5"/><line x1="6" y1="3.5" x2="6" y2="12.5"/><line x1="10" y1="3.5" x2="10" y2="12.5"/>"#,
        ),
        IconId::Backdrop => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5"/><line x1="8" y1="2.5" x2="8" y2="13.5"/><line x1="2.5" y1="8" x2="13.5" y2="8"/>"#,
        ),
        IconId::Copy => wrap_svg(
            16,
            "1.25",
            hex,
            r#"<rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 5.5V3.5A1 1 0 0 0 9.5 2.5H3.5A1 1 0 0 0 2.5 3.5V9.5A1 1 0 0 0 3.5 10.5H5.5"/>"#,
        ),
    }
}

// ============================================================================
// 20x20 Optical Grid — exact 1px solid strokes on .5 pixel centers (125% DPI)
// ============================================================================
fn build_svg_20(id: IconId, hex: &str) -> String {
    match id {
        IconId::Prev => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<polyline points="12.5 4 6.5 10 12.5 16"/>"#,
        ),
        IconId::Next => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<polyline points="7.5 4 13.5 10 7.5 16"/>"#,
        ),
        IconId::ZoomIn => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<circle cx="8.5" cy="8.5" r="6"/>"#,
                r#"<line x1="12.8" y1="12.8" x2="17.5" y2="17.5"/>"#,
                r#"<line x1="5.5" y1="8.5" x2="11.5" y2="8.5"/>"#,
                r#"<line x1="8.5" y1="5.5" x2="8.5" y2="11.5"/>"#,
            ),
        ),
        IconId::ZoomOut => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<circle cx="8.5" cy="8.5" r="6"/>"#,
                r#"<line x1="12.8" y1="12.8" x2="17.5" y2="17.5"/>"#,
                r#"<line x1="5.5" y1="8.5" x2="11.5" y2="8.5"/>"#,
            ),
        ),
        IconId::RotateLeft => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<path d="M4.5 10.5a6 6 0 1 0 1.2-3.6L5.5 6.5"/>"#,
                r#"<polyline points="5.5 3.5 5.5 6.5 8.5 6.5"/>"#,
            ),
        ),
        IconId::RotateRight => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<path d="M15.5 10.5a6 6 0 1 1-1.2-3.6L14.5 6.5"/>"#,
                r#"<polyline points="14.5 3.5 14.5 6.5 11.5 6.5"/>"#,
            ),
        ),
        IconId::Explorer => wrap_svg(
            20,
            "1",
            hex,
            r#"<path d="M2.5 5.5a1 1 0 0 1 1-1h4l2 2h7a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-13a1 1 0 0 1-1-1z"/>"#,
        ),
        IconId::Edit => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<path d="M10.5 3.5h-6a1 1 0 0 0-1 1v11a1 1 0 0 0 1 1h11a1 1 0 0 0 1-1v-6"/>"#,
                r#"<path d="M15 2.5l2.5 2.5-8 8-3 .5.5-3z"/>"#,
            ),
        ),
        IconId::SaveAs => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<path d="M3.5 4.5a1 1 0 0 1 1-1h9.5l2.5 2.5v9.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/>"#,
                r#"<path d="M6.5 3.5v4h7v-4"/>"#,
                r#"<path d="M5.5 16.5v-5h9v5"/>"#,
            ),
        ),
        IconId::Resize => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<rect x="2.5" y="2.5" width="15" height="15" rx="2"/>"#,
                r#"<path d="M2.5 10.5h6a1 1 0 0 1 1 1v6"/>"#,
                r#"<polyline points="11.5 5.5 14.5 5.5 14.5 8.5"/>"#,
                r#"<line x1="14.5" y1="5.5" x2="10.5" y2="9.5"/>"#,
            ),
        ),
        IconId::Crop => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<path d="M5.5 2.5v11a1 1 0 0 0 1 1h11"/>"#,
                r#"<path d="M2.5 5.5h11a1 1 0 0 1 1 1v11"/>"#,
            ),
        ),
        IconId::Transform => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<line x1="9.5" y1="2.5" x2="9.5" y2="17.5" stroke-dasharray="2 2"/>"#,
                r#"<path d="M7.5 5.5L2.5 15.5h5z"/>"#,
                r#"<path d="M11.5 5.5L16.5 15.5h-5z"/>"#,
            ),
        ),
        IconId::Delete => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<line x1="3.5" y1="5.5" x2="16.5" y2="5.5"/>"#,
                r#"<path d="M7.5 5.5v-1a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v1"/>"#,
                r#"<path d="M4.5 5.5l1 10a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1l1-10"/>"#,
                r#"<line x1="8.5" y1="8.5" x2="8.5" y2="13.5"/>"#,
                r#"<line x1="11.5" y1="8.5" x2="11.5" y2="13.5"/>"#,
            ),
        ),
        IconId::Info => {
            let body = format!(
                r#"<circle cx="9.5" cy="9.5" r="7"/><line x1="9.5" y1="9.5" x2="9.5" y2="13.5"/><circle cx="9.5" cy="6.2" r="0.85" fill="{hex}" stroke="none"/>"#
            );
            wrap_svg(20, "1", hex, &body)
        }
        IconId::Settings => wrap_svg(
            20,
            "1.15",
            hex,
            concat!(
                r#"<path d="M8.5 4.76 L8.61 2.5 L11.39 2.5 L11.5 4.76 A5.45 5.45 0 0 1 13.79 6.08 L15.8 5.05 L17.19 7.45 L15.29 8.68 A5.45 5.45 0 0 1 15.29 11.32 L17.19 12.55 L15.8 14.95 L13.79 13.92 A5.45 5.45 0 0 1 11.5 15.24 L11.39 17.5 L8.61 17.5 L8.5 15.24 A5.45 5.45 0 0 1 6.21 13.92 L4.2 14.95 L2.81 12.55 L4.71 11.32 A5.45 5.45 0 0 1 4.71 8.68 L2.81 7.45 L4.2 5.05 L6.21 6.08 A5.45 5.45 0 0 1 8.5 4.76Z"/>"#,
                r#"<circle cx="10" cy="10" r="2.45"/>"#,
            ),
        ),
        IconId::Fullscreen => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<polyline points="12.5 3.5 16.5 3.5 16.5 7.5"/>"#,
                r#"<line x1="16.5" y1="3.5" x2="11.5" y2="8.5"/>"#,
                r#"<polyline points="7.5 16.5 3.5 16.5 3.5 12.5"/>"#,
                r#"<line x1="3.5" y1="16.5" x2="8.5" y2="11.5"/>"#,
            ),
        ),
        IconId::ExitFullscreen => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<polyline points="3.5 11.5 8.5 11.5 8.5 16.5"/>"#,
                r#"<line x1="8.5" y1="11.5" x2="3.5" y2="16.5"/>"#,
                r#"<polyline points="16.5 8.5 11.5 8.5 11.5 3.5"/>"#,
                r#"<line x1="11.5" y1="8.5" x2="16.5" y2="3.5"/>"#,
            ),
        ),
        IconId::Close => wrap_svg(
            20,
            "1.25",
            hex,
            concat!(
                r#"<line x1="4.5" y1="4.5" x2="15.5" y2="15.5"/>"#,
                r#"<line x1="15.5" y1="4.5" x2="4.5" y2="15.5"/>"#,
            ),
        ),
        IconId::ImagePlaceholder => wrap_svg(
            20,
            "1",
            hex,
            concat!(
                r#"<rect x="2.5" y="2.5" width="15" height="15" rx="2"/>"#,
                r#"<circle cx="13.5" cy="6.5" r="1.5"/>"#,
                r#"<path d="M2.5 14.5l4-4 3 3 2-2 6 3"/>"#,
            ),
        ),
        IconId::Check => wrap_svg(20, "2", hex, r#"<polyline points="4 10 8 14 16 6"/>"#),
        IconId::ChevronDown => wrap_svg(20, "1.25", hex, r#"<polyline points="5 8 10 13 15 8"/>"#),
        IconId::Search => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<circle cx="8.5" cy="8.5" r="5.5"/><line x1="12.8" y1="12.8" x2="17" y2="17"/>"#,
        ),
        IconId::Filmstrip => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<rect x="2.5" y="4.5" width="15" height="11" rx="2"/><line x1="7.5" y1="4.5" x2="7.5" y2="15.5"/><line x1="12.5" y1="4.5" x2="12.5" y2="15.5"/>"#,
        ),
        IconId::Backdrop => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<rect x="3" y="3" width="14" height="14" rx="2"/><line x1="10" y1="3" x2="10" y2="17"/><line x1="3" y1="10" x2="17" y2="10"/>"#,
        ),
        IconId::Copy => wrap_svg(
            20,
            "1.25",
            hex,
            r#"<rect x="7" y="7" width="10" height="10" rx="1.8"/><path d="M13 7V4.5A1.5 1.5 0 0 0 11.5 3H4.5A1.5 1.5 0 0 0 3 4.5V11.5A1.5 1.5 0 0 0 4.5 13H7"/>"#,
        ),
    }
}

// ============================================================================
// 24x24 Optical Grid — exact 2px solid strokes on integer pixel coordinates
// ============================================================================
fn build_svg_24(id: IconId, hex: &str) -> String {
    match id {
        IconId::Prev => wrap_svg(24, "2", hex, r#"<polyline points="15 5 8 12 15 19"/>"#),
        IconId::Next => wrap_svg(24, "2", hex, r#"<polyline points="9 5 16 12 9 19"/>"#),
        IconId::ZoomIn => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<circle cx="10" cy="10" r="7"/>"#,
                r#"<line x1="15" y1="15" x2="21" y2="21"/>"#,
                r#"<line x1="7" y1="10" x2="13" y2="10"/>"#,
                r#"<line x1="10" y1="7" x2="10" y2="13"/>"#,
            ),
        ),
        IconId::ZoomOut => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<circle cx="10" cy="10" r="7"/>"#,
                r#"<line x1="15" y1="15" x2="21" y2="21"/>"#,
                r#"<line x1="7" y1="10" x2="13" y2="10"/>"#,
            ),
        ),
        IconId::RotateLeft => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<path d="M4 12a8 8 0 1 0 1.6-4.8L5 8"/>"#,
                r#"<polyline points="5 4 5 8 9 8"/>"#,
            ),
        ),
        IconId::RotateRight => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<path d="M20 12a8 8 0 1 1-1.6-4.8L19 8"/>"#,
                r#"<polyline points="19 4 19 8 15 8"/>"#,
            ),
        ),
        IconId::Explorer => wrap_svg(
            24,
            "2",
            hex,
            r#"<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
        ),
        IconId::Edit => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<path d="M12 4H5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-7"/>"#,
                r#"<path d="M18 3l3 3-9 9-4 1 1-4z"/>"#,
            ),
        ),
        IconId::SaveAs => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<path d="M4 5a2 2 0 0 1 2-2h11l3 3v13a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/>"#,
                r#"<path d="M8 3v5h8V3"/>"#,
                r#"<path d="M7 21v-6h10v6"/>"#,
            ),
        ),
        IconId::Resize => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/>"#,
                r#"<path d="M3 13h7a1 1 0 0 1 1 1v7"/>"#,
                r#"<polyline points="14 7 17 7 17 10"/>"#,
                r#"<line x1="17" y1="7" x2="13" y2="11"/>"#,
            ),
        ),
        IconId::Crop => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<path d="M7 3v12a2 2 0 0 0 2 2h12"/>"#,
                r#"<path d="M3 7h12a2 2 0 0 1 2 2v12"/>"#,
            ),
        ),
        IconId::Transform => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<line x1="12" y1="3" x2="12" y2="21" stroke-dasharray="2 3"/>"#,
                r#"<path d="M9 6L3 18h6z"/>"#,
                r#"<path d="M15 6L21 18h-6z"/>"#,
            ),
        ),
        IconId::Delete => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<line x1="4" y1="7" x2="20" y2="7"/>"#,
                r#"<path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>"#,
                r#"<path d="M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12"/>"#,
                r#"<line x1="10" y1="11" x2="10" y2="17"/>"#,
                r#"<line x1="14" y1="11" x2="14" y2="17"/>"#,
            ),
        ),
        IconId::Info => {
            let body = format!(
                r#"<circle cx="12" cy="12" r="9"/><line x1="12" y1="12" x2="12" y2="16"/><circle cx="12" cy="8" r="1.1" fill="{hex}" stroke="none"/>"#
            );
            wrap_svg(24, "2", hex, &body)
        }
        IconId::Settings => wrap_svg(
            24,
            "1.8",
            hex,
            concat!(
                r#"<path d="M10.19 5.7 L10.33 3 L13.67 3 L13.81 5.7 A6.55 6.55 0 0 1 16.55 7.29 L18.96 6.06 L20.63 8.94 L18.36 10.42 A6.55 6.55 0 0 1 18.36 13.58 L20.63 15.06 L18.96 17.94 L16.55 16.71 A6.55 6.55 0 0 1 13.81 18.3 L13.67 21 L10.33 21 L10.19 18.3 A6.55 6.55 0 0 1 7.45 16.71 L5.04 17.94 L3.37 15.06 L5.64 13.58 A6.55 6.55 0 0 1 5.64 10.42 L3.37 8.94 L5.04 6.06 L7.45 7.29 A6.55 6.55 0 0 1 10.19 5.7Z"/>"#,
                r#"<circle cx="12" cy="12" r="3"/>"#,
            ),
        ),
        IconId::Fullscreen => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<polyline points="15 4 20 4 20 9"/>"#,
                r#"<line x1="20" y1="4" x2="14" y2="10"/>"#,
                r#"<polyline points="9 20 4 20 4 15"/>"#,
                r#"<line x1="4" y1="20" x2="10" y2="14"/>"#,
            ),
        ),
        IconId::ExitFullscreen => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<polyline points="4 14 10 14 10 20"/>"#,
                r#"<line x1="10" y1="14" x2="4" y2="20"/>"#,
                r#"<polyline points="20 10 14 10 14 4"/>"#,
                r#"<line x1="14" y1="10" x2="20" y2="4"/>"#,
            ),
        ),
        IconId::Close => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<line x1="6" y1="6" x2="18" y2="18"/>"#,
                r#"<line x1="18" y1="6" x2="6" y2="18"/>"#,
            ),
        ),
        IconId::ImagePlaceholder => wrap_svg(
            24,
            "2",
            hex,
            concat!(
                r#"<rect x="3" y="3" width="18" height="18" rx="3"/>"#,
                r#"<circle cx="16" cy="8" r="2"/>"#,
                r#"<path d="M3 16l5-5 4 4 2-2 7 4"/>"#,
            ),
        ),
        IconId::Check => wrap_svg(24, "2.5", hex, r#"<polyline points="5 12 10 17 19 7"/>"#),
        IconId::ChevronDown => wrap_svg(24, "2", hex, r#"<polyline points="6 9 12 15 18 9"/>"#),
        IconId::Search => wrap_svg(
            24,
            "2",
            hex,
            r#"<circle cx="10.5" cy="10.5" r="6.5"/><line x1="15.5" y1="15.5" x2="20.5" y2="20.5"/>"#,
        ),
        IconId::Filmstrip => wrap_svg(
            24,
            "2",
            hex,
            r#"<rect x="3" y="5" width="18" height="14" rx="2"/><line x1="9" y1="5" x2="9" y2="19"/><line x1="15" y1="5" x2="15" y2="19"/>"#,
        ),
        IconId::Backdrop => wrap_svg(
            24,
            "2",
            hex,
            r#"<rect x="3.5" y="3.5" width="17" height="17" rx="2"/><line x1="12" y1="3.5" x2="12" y2="20.5"/><line x1="3.5" y1="12" x2="20.5" y2="12"/>"#,
        ),
        IconId::Copy => wrap_svg(
            24,
            "2",
            hex,
            r#"<rect x="8.5" y="8.5" width="12" height="12" rx="2"/><path d="M15.5 8.5V5.5A2 2 0 0 0 13.5 3.5H5.5A2 2 0 0 0 3.5 5.5V13.5A2 2 0 0 0 5.5 15.5H8.5"/>"#,
        ),
    }
}

// ============================================================================
// 32x32 Optical Grid — exact 2px solid strokes on integer pixel coordinates (200% DPI)
// ============================================================================
fn build_svg_32(id: IconId, hex: &str) -> String {
    match id {
        IconId::Prev => wrap_svg(32, "2", hex, r#"<polyline points="20 6 10 16 20 26"/>"#),
        IconId::Next => wrap_svg(32, "2", hex, r#"<polyline points="12 6 22 16 12 26"/>"#),
        IconId::ZoomIn => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<circle cx="13" cy="13" r="9"/>"#,
                r#"<line x1="19.5" y1="19.5" x2="28" y2="28"/>"#,
                r#"<line x1="9" y1="13" x2="17" y2="13"/>"#,
                r#"<line x1="13" y1="9" x2="13" y2="17"/>"#,
            ),
        ),
        IconId::ZoomOut => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<circle cx="13" cy="13" r="9"/>"#,
                r#"<line x1="19.5" y1="19.5" x2="28" y2="28"/>"#,
                r#"<line x1="9" y1="13" x2="17" y2="13"/>"#,
            ),
        ),
        IconId::RotateLeft => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M7 17a10 10 0 1 0 2-6"/>"#,
                r#"<polyline points="9 5 9 11 15 11"/>"#,
            ),
        ),
        IconId::RotateRight => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M25 17a10 10 0 1 1-2-6"/>"#,
                r#"<polyline points="23 5 23 11 17 11"/>"#,
            ),
        ),
        IconId::Explorer => wrap_svg(
            32,
            "2",
            hex,
            r#"<path d="M4 9a2 2 0 0 1 2-2h6l3 3h11a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/>"#,
        ),
        IconId::Edit => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M16 5H7a2 2 0 0 0-2 2v18a2 2 0 0 0 2 2h18a2 2 0 0 0 2-2v-9"/>"#,
                r#"<path d="M24 4l4 4-13 13-5 1 1-5z"/>"#,
            ),
        ),
        IconId::SaveAs => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M5 7a2 2 0 0 1 2-2h15l5 5v15a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2z"/>"#,
                r#"<path d="M11 5v6h10V5"/>"#,
                r#"<path d="M9 27v-8h14v8"/>"#,
            ),
        ),
        IconId::Resize => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<rect x="5" y="5" width="22" height="22" rx="3"/>"#,
                r#"<path d="M5 17h8a2 2 0 0 1 2 2v8"/>"#,
                r#"<polyline points="19 9 23 9 23 13"/>"#,
                r#"<line x1="23" y1="9" x2="17" y2="15"/>"#,
            ),
        ),
        IconId::Crop => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M9 3v18a2 2 0 0 0 2 2h18"/>"#,
                r#"<path d="M3 9h18a2 2 0 0 1 2 2v18"/>"#,
            ),
        ),
        IconId::Transform => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<line x1="16" y1="4" x2="16" y2="28" stroke-dasharray="3 4"/>"#,
                r#"<path d="M12 8L4 24h8z"/>"#,
                r#"<path d="M20 8L28 24h-8z"/>"#,
            ),
        ),
        IconId::Delete => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<line x1="5" y1="9" x2="27" y2="9"/>"#,
                r#"<path d="M12 9V7a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#,
                r#"<path d="M7 9l1.6 16a2 2 0 0 0 2 2h10.8a2 2 0 0 0 2-2L25 9"/>"#,
                r#"<line x1="13" y1="14" x2="13" y2="22"/>"#,
                r#"<line x1="19" y1="14" x2="19" y2="22"/>"#,
            ),
        ),
        IconId::Info => {
            let body = format!(
                r#"<circle cx="16" cy="16" r="11"/><line x1="16" y1="15" x2="16" y2="22"/><circle cx="16" cy="10.5" r="1.3" fill="{hex}" stroke="none"/>"#
            );
            wrap_svg(32, "2", hex, &body)
        }
        IconId::Settings => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<path d="M13.59 7.59 L13.78 4 L18.22 4 L18.41 7.59 A8.75 8.75 0 0 1 22.08 9.71 L25.28 8.07 L27.5 11.93 L24.49 13.88 A8.75 8.75 0 0 1 24.49 18.12 L27.5 20.07 L25.28 23.93 L22.08 22.29 A8.75 8.75 0 0 1 18.41 24.41 L18.22 28 L13.78 28 L13.59 24.41 A8.75 8.75 0 0 1 9.92 22.29 L6.72 23.93 L4.5 20.07 L7.51 18.12 A8.75 8.75 0 0 1 7.51 13.88 L4.5 11.93 L6.72 8.07 L9.92 9.71 A8.75 8.75 0 0 1 13.59 7.59Z"/>"#,
                r#"<circle cx="16" cy="16" r="4"/>"#,
            ),
        ),
        IconId::Fullscreen => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<polyline points="19 5 27 5 27 13"/>"#,
                r#"<line x1="27" y1="5" x2="19" y2="13"/>"#,
                r#"<polyline points="13 27 5 27 5 19"/>"#,
                r#"<line x1="5" y1="27" x2="13" y2="19"/>"#,
            ),
        ),
        IconId::ExitFullscreen => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<polyline points="5 19 13 19 13 27"/>"#,
                r#"<line x1="13" y1="19" x2="5" y2="27"/>"#,
                r#"<polyline points="27 13 19 13 19 5"/>"#,
                r#"<line x1="19" y1="13" x2="27" y2="5"/>"#,
            ),
        ),
        IconId::Close => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<line x1="7" y1="7" x2="25" y2="25"/>"#,
                r#"<line x1="25" y1="7" x2="7" y2="25"/>"#,
            ),
        ),
        IconId::ImagePlaceholder => wrap_svg(
            32,
            "2",
            hex,
            concat!(
                r#"<rect x="4" y="4" width="24" height="24" rx="4"/>"#,
                r#"<circle cx="21" cy="11" r="2.5"/>"#,
                r#"<path d="M4 22l7-7 5 5 3-3 9 5"/>"#,
            ),
        ),
        IconId::Check => wrap_svg(
            32,
            "3",
            hex,
            r#"<polyline points="7 16.5 13 22.5 25 9.5"/>"#,
        ),
        IconId::ChevronDown => wrap_svg(32, "2", hex, r#"<polyline points="9 13 16 20 23 13"/>"#),
        IconId::Search => wrap_svg(
            32,
            "2",
            hex,
            r#"<circle cx="14" cy="14" r="8.5"/><line x1="20.5" y1="20.5" x2="27" y2="27"/>"#,
        ),
        IconId::Filmstrip => wrap_svg(
            32,
            "2",
            hex,
            r#"<rect x="4" y="7" width="24" height="18" rx="2.5"/><line x1="12" y1="7" x2="12" y2="25"/><line x1="20" y1="7" x2="20" y2="25"/>"#,
        ),
        IconId::Backdrop => wrap_svg(
            32,
            "2",
            hex,
            r#"<rect x="5" y="5" width="22" height="22" rx="2.5"/><line x1="16" y1="5" x2="16" y2="27"/><line x1="5" y1="16" x2="27" y2="16"/>"#,
        ),
        IconId::Copy => wrap_svg(
            32,
            "2",
            hex,
            r#"<rect x="11" y="11" width="16" height="16" rx="2.5"/><path d="M21 11V7A2 2 0 0 0 19 5H7A2 2 0 0 0 5 7V19A2 2 0 0 0 7 21H11"/>"#,
        ),
    }
}

// ============================================================================
// 48x48 Optical Grid — exact 3px solid strokes on .5 pixel centers (Empty state / Hero)
// ============================================================================
fn build_svg_48(id: IconId, hex: &str) -> String {
    match id {
        IconId::Prev => wrap_svg(
            48,
            "3",
            hex,
            r#"<polyline points="30.5 9.5 16.5 23.5 30.5 37.5"/>"#,
        ),
        IconId::Next => wrap_svg(
            48,
            "3",
            hex,
            r#"<polyline points="17.5 9.5 31.5 23.5 17.5 37.5"/>"#,
        ),
        IconId::ZoomIn => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<circle cx="19.5" cy="19.5" r="14"/>"#,
                r#"<line x1="29.5" y1="29.5" x2="42.5" y2="42.5"/>"#,
                r#"<line x1="13.5" y1="19.5" x2="25.5" y2="19.5"/>"#,
                r#"<line x1="19.5" y1="13.5" x2="19.5" y2="25.5"/>"#,
            ),
        ),
        IconId::ZoomOut => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<circle cx="19.5" cy="19.5" r="14"/>"#,
                r#"<line x1="29.5" y1="29.5" x2="42.5" y2="42.5"/>"#,
                r#"<line x1="13.5" y1="19.5" x2="25.5" y2="19.5"/>"#,
            ),
        ),
        IconId::RotateLeft => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M10.5 25.5a15 15 0 1 0 3-9"/>"#,
                r#"<polyline points="13.5 7.5 13.5 16.5 22.5 16.5"/>"#,
            ),
        ),
        IconId::RotateRight => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M37.5 25.5a15 15 0 1 1-3-9"/>"#,
                r#"<polyline points="34.5 7.5 34.5 16.5 25.5 16.5"/>"#,
            ),
        ),
        IconId::Explorer => wrap_svg(
            48,
            "3",
            hex,
            r#"<path d="M5.5 13.5a3 3 0 0 1 3-3h9l4 4h18a3 3 0 0 1 3 3v18a3 3 0 0 1-3 3h-31a3 3 0 0 1-3-3z"/>"#,
        ),
        IconId::Edit => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M24.5 7.5h-14a3 3 0 0 0-3 3v27a3 3 0 0 0 3 3h27a3 3 0 0 0 3-3v-14"/>"#,
                r#"<path d="M35.5 6.5l6 6-19 19-7 1 1-7z"/>"#,
            ),
        ),
        IconId::SaveAs => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M7.5 10.5a3 3 0 0 1 3-3h23l7 7v23a3 3 0 0 1-3 3h-27a3 3 0 0 1-3-3z"/>"#,
                r#"<path d="M16.5 7.5v9h15v-9"/>"#,
                r#"<path d="M13.5 40.5v-12h21v12"/>"#,
            ),
        ),
        IconId::Resize => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<rect x="7.5" y="7.5" width="33" height="33" rx="4"/>"#,
                r#"<path d="M7.5 25.5h12a3 3 0 0 1 3 3v12"/>"#,
                r#"<polyline points="28.5 13.5 34.5 13.5 34.5 19.5"/>"#,
                r#"<line x1="34.5" y1="13.5" x2="25.5" y2="22.5"/>"#,
            ),
        ),
        IconId::Crop => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M13.5 4.5v27a3 3 0 0 0 3 3h27"/>"#,
                r#"<path d="M4.5 13.5h27a3 3 0 0 1 3 3v27"/>"#,
            ),
        ),
        IconId::Transform => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<line x1="23.5" y1="6" x2="23.5" y2="42" stroke-dasharray="4 6"/>"#,
                r#"<path d="M17.5 12.5L5.5 36.5h12z"/>"#,
                r#"<path d="M29.5 12.5L41.5 36.5h-12z"/>"#,
            ),
        ),
        IconId::Delete => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<line x1="7.5" y1="13.5" x2="40.5" y2="13.5"/>"#,
                r#"<path d="M18.5 13.5v-3a3 3 0 0 1 3-3h5a3 3 0 0 1 3 3v3"/>"#,
                r#"<path d="M10.5 13.5l2.5 24a3 3 0 0 0 3 3h16a3 3 0 0 0 3-3l2.5-24"/>"#,
                r#"<line x1="19.5" y1="21.5" x2="19.5" y2="33.5"/>"#,
                r#"<line x1="28.5" y1="21.5" x2="28.5" y2="33.5"/>"#,
            ),
        ),
        IconId::Info => {
            let body = format!(
                r#"<circle cx="23.5" cy="23.5" r="17"/><line x1="23.5" y1="22.5" x2="23.5" y2="32.5"/><circle cx="23.5" cy="15.5" r="2" fill="{hex}" stroke="none"/>"#
            );
            wrap_svg(48, "3", hex, &body)
        }
        IconId::Settings => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<path d="M20.29 11.07 L20.57 5.5 L27.43 5.5 L27.71 11.07 A13.45 13.45 0 0 1 33.34 14.32 L38.31 11.78 L41.74 17.72 L37.05 20.75 A13.45 13.45 0 0 1 37.05 27.25 L41.74 30.28 L38.31 36.22 L33.34 33.68 A13.45 13.45 0 0 1 27.71 36.93 L27.43 42.5 L20.57 42.5 L20.29 36.93 A13.45 13.45 0 0 1 14.66 33.68 L9.69 36.22 L6.26 30.28 L10.95 27.25 A13.45 13.45 0 0 1 10.95 20.75 L6.26 17.72 L9.69 11.78 L14.66 14.32 A13.45 13.45 0 0 1 20.29 11.07Z"/>"#,
                r#"<circle cx="24" cy="24" r="6.1"/>"#,
            ),
        ),
        IconId::Fullscreen => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<polyline points="28.5 7.5 40.5 7.5 40.5 19.5"/>"#,
                r#"<line x1="40.5" y1="7.5" x2="28.5" y2="19.5"/>"#,
                r#"<polyline points="19.5 40.5 7.5 40.5 7.5 28.5"/>"#,
                r#"<line x1="7.5" y1="40.5" x2="19.5" y2="28.5"/>"#,
            ),
        ),
        IconId::ExitFullscreen => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<polyline points="7.5 28.5 19.5 28.5 19.5 40.5"/>"#,
                r#"<line x1="19.5" y1="28.5" x2="7.5" y2="40.5"/>"#,
                r#"<polyline points="40.5 19.5 28.5 19.5 28.5 7.5"/>"#,
                r#"<line x1="28.5" y1="19.5" x2="40.5" y2="7.5"/>"#,
            ),
        ),
        IconId::Close => wrap_svg(
            48,
            "3",
            hex,
            concat!(
                r#"<line x1="10.5" y1="10.5" x2="37.5" y2="37.5"/>"#,
                r#"<line x1="37.5" y1="10.5" x2="10.5" y2="37.5"/>"#,
            ),
        ),
        IconId::ImagePlaceholder => wrap_svg(
            48,
            "2.5",
            hex,
            concat!(
                r#"<rect x="5.5" y="5.5" width="37" height="37" rx="6"/>"#,
                r#"<circle cx="31.5" cy="16.5" r="3.5"/>"#,
                r#"<path d="M5.5 33.5l10-10a2.5 2.5 0 0 1 3.5 0l7.5 7.5a2.5 2.5 0 0 0 3.5 0l4.5-4.5a2.5 2.5 0 0 1 3.5 0l4.5 4.5"/>"#,
            ),
        ),
        IconId::Check => wrap_svg(48, "4", hex, r#"<polyline points="10 25 19 34 38 14"/>"#),
        IconId::ChevronDown => wrap_svg(
            48,
            "3",
            hex,
            r#"<polyline points="13.5 19.5 24 30 34.5 19.5"/>"#,
        ),
        IconId::Search => wrap_svg(
            48,
            "3",
            hex,
            r#"<circle cx="21" cy="21" r="12.5"/><line x1="30.5" y1="30.5" x2="40" y2="40"/>"#,
        ),
        IconId::Filmstrip => wrap_svg(
            48,
            "3",
            hex,
            r#"<rect x="6" y="10.5" width="36" height="27" rx="3.5"/><line x1="18" y1="10.5" x2="18" y2="37.5"/><line x1="30" y1="10.5" x2="30" y2="37.5"/>"#,
        ),
        IconId::Backdrop => wrap_svg(
            48,
            "3",
            hex,
            r#"<rect x="7.5" y="7.5" width="33" height="33" rx="3.5"/><line x1="24" y1="7.5" x2="24" y2="40.5"/><line x1="7.5" y1="24" x2="40.5" y2="24"/>"#,
        ),
        IconId::Copy => wrap_svg(
            48,
            "3",
            hex,
            r#"<rect x="16.5" y="16.5" width="24" height="24" rx="3.5"/><path d="M31.5 16.5V10.5A3 3 0 0 0 28.5 7.5H10.5A3 3 0 0 0 7.5 10.5V28.5A3 3 0 0 0 10.5 31.5H16.5"/>"#,
        ),
    }
}

fn build_svg_for_size(id: IconId, opt: IconOpticalSize, hex: &str) -> String {
    match opt {
        IconOpticalSize::Px16 => build_svg_16(id, hex),
        IconOpticalSize::Px20 => build_svg_20(id, hex),
        IconOpticalSize::Px24 => build_svg_24(id, hex),
        IconOpticalSize::Px32 => build_svg_32(id, hex),
        IconOpticalSize::Px48 => build_svg_48(id, hex),
    }
}
