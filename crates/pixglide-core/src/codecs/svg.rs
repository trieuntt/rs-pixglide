use std::sync::{Arc, OnceLock};

use resvg::{tiny_skia, usvg};

use crate::codecs::DecodedImage;
use crate::error::{PixGlideError, Result};
use crate::types::{ExifEntry, ImageBuffer};

fn shared_system_fontdb() -> Arc<usvg::fontdb::Database> {
    static FONTDB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    Arc::clone(FONTDB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }))
}

/// Rasterizes an SVG document in memory using pure-Rust `resvg` + `tiny-skia`.
/// Matches PixGlide C++ sizing behavior: scales up small SVGs so `max_dim == 1024`,
/// clamps oversized SVGs so `max_dim <= 4096`, and records `"Vector ViewBox"` when scaled.
pub fn decode_svg_memory(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open SVG image: invalid or corrupted SVG.".into(),
        ));
    }

    let opt = usvg::Options {
        fontdb: shared_system_fontdb(),
        ..usvg::Options::default()
    };

    let tree = usvg::Tree::from_data(bytes, &opt).map_err(|_| {
        PixGlideError::Decode("Unable to open SVG image: invalid or corrupted SVG.".into())
    })?;

    let size = tree.size();
    let mut base_w = f64::from(size.width());
    let mut base_h = f64::from(size.height());
    if !base_w.is_finite() || !base_h.is_finite() || base_w <= 0.0 || base_h <= 0.0 {
        if let Some(bbox) = tree.root().bounding_box()
            && bbox.width().is_finite()
            && bbox.height().is_finite()
            && bbox.width() > 0.0
            && bbox.height() > 0.0
        {
            base_w = f64::from(bbox.width());
            base_h = f64::from(bbox.height());
        } else {
            base_w = 512.0;
            base_h = 512.0;
        }
    }

    let max_dim = base_w.max(base_h);
    let scale = if max_dim < 1024.0 {
        1024.0 / max_dim
    } else if max_dim > 4096.0 {
        4096.0 / max_dim
    } else {
        1.0
    };

    let render_w = ((base_w * scale).round() as i64).clamp(1, 4096) as u32;
    let render_h = ((base_h * scale).round() as i64).clamp(1, 4096) as u32;

    let mut pixmap = tiny_skia::Pixmap::new(render_w, render_h)
        .ok_or_else(|| PixGlideError::Decode("Unable to render SVG image.".into()))?;

    let sx = render_w as f32 / base_w as f32;
    let sy = render_h as f32 / base_h as f32;
    let transform = tiny_skia::Transform::from_scale(sx, sy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // tiny-skia Pixmap stores premultiplied RGBA8888 -> swizzle R<->B in-place for zero extra allocation
    let mut pixels = pixmap.take();
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buf = ImageBuffer {
        pixels,
        width: render_w,
        height: render_h,
        stride: (render_w as usize) * 4,
        has_alpha: true,
    };

    let mut exif_info = Vec::new();
    let orig_w = base_w.round() as u32;
    let orig_h = base_h.round() as u32;
    if orig_w != render_w || orig_h != render_h {
        exif_info.push(ExifEntry::new(
            "Vector ViewBox",
            format!("{orig_w} × {orig_h}"),
        ));
    }

    Ok(DecodedImage {
        image: buf,
        image_format: "SVG".into(),
        color_mode: "Vector (RGBA)".into(),
        is_animated: false,
        exif_info,
        icc_profile: Vec::new(),
        raw_exif_tiff: Vec::new(),
    })
}
