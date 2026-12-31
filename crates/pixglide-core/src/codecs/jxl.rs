use std::io::Cursor;

use jxl_oxide::{AuxBoxData, ExtraChannelType, JxlImage, Moxcms, Render};

use crate::codecs::DecodedImage;
use crate::color::apply_icc_to_srgb;
use crate::error::{PixGlideError, Result};
use crate::exif::parse_exif_tiff;
use crate::ops::premultiply_bgra_inplace;
use crate::types::{AnimationFrame, ImageBuffer, validate_bgra_dimensions};

/// Returns true because pure-Rust `jxl-oxide` decoder is statically compiled in.
pub fn is_jxl_decoder_ready() -> bool {
    true
}

fn f32_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn render_to_pbgra(render: &Render, icc_profile: &[u8]) -> Result<ImageBuffer> {
    let color_ch = render.color_channels().len();
    let (extra_meta, _) = render.extra_channels();
    let mut alpha_info: Option<(usize, bool)> = None;
    let mut black_idx: Option<usize> = None;
    for (idx, ec) in extra_meta.iter().enumerate() {
        match ec.ty() {
            ExtraChannelType::Alpha { alpha_associated } if alpha_info.is_none() => {
                alpha_info = Some((color_ch + idx, alpha_associated));
            }
            ExtraChannelType::Black if black_idx.is_none() => {
                black_idx = Some(color_ch + idx);
            }
            _ => {}
        }
    }

    let fb = render.image_all_channels();
    let w = u32::try_from(fb.width()).map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    let h = u32::try_from(fb.height()).map_err(|_| PixGlideError::AllocationLimitExceeded)?;
    let ch = fb.channels();
    if ch == 0 || color_ch == 0 {
        return Err(PixGlideError::Decode(
            "Unable to decode JPEG XL image: zero color channels.".into(),
        ));
    }
    let samples = fb.buf();

    let mut buf = ImageBuffer::allocate(w, h, alpha_info.is_some())
        .ok_or(PixGlideError::AllocationLimitExceeded)?;

    let mut any_translucent = false;
    let alpha_is_associated = alpha_info.is_some_and(|(_, assoc)| assoc);

    for (dst, src) in buf
        .pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(samples.chunks_exact(ch))
    {
        let (r, g, b) = if color_ch == 1 {
            let v = f32_to_u8(src[0]);
            (v, v, v)
        } else if let Some(k_idx) = black_idx
            && color_ch >= 3
            && k_idx < ch
        {
            // CMYK: jxl-oxide stores C, M, Y, K in [0, 1]
            let c = src[0].clamp(0.0, 1.0);
            let m = src[1].clamp(0.0, 1.0);
            let y = src[2].clamp(0.0, 1.0);
            let k = src[k_idx].clamp(0.0, 1.0);
            (
                f32_to_u8((1.0 - c) * (1.0 - k)),
                f32_to_u8((1.0 - m) * (1.0 - k)),
                f32_to_u8((1.0 - y) * (1.0 - k)),
            )
        } else {
            (f32_to_u8(src[0]), f32_to_u8(src[1]), f32_to_u8(src[2]))
        };
        let a = match alpha_info {
            Some((a_idx, _)) if a_idx < ch => f32_to_u8(src[a_idx]),
            _ => 255,
        };
        if a < 255 {
            any_translucent = true;
        }
        if alpha_is_associated {
            // Clamp associated-alpha RGB <= A to guarantee valid PBGRA8888 invariants.
            dst[0] = b.min(a);
            dst[1] = g.min(a);
            dst[2] = r.min(a);
        } else {
            dst[0] = b;
            dst[1] = g;
            dst[2] = r;
        }
        dst[3] = a;
    }

    buf.has_alpha = any_translucent;
    if buf.has_alpha && !alpha_is_associated {
        premultiply_bgra_inplace(&mut buf);
    }
    if !icc_profile.is_empty() {
        apply_icc_to_srgb(&mut buf, icc_profile);
    }
    Ok(buf)
}

fn extract_jxl_exif(image: &JxlImage) -> Vec<u8> {
    if let Ok(AuxBoxData::Data(raw_exif)) = image.aux_boxes().first_exif() {
        let off = raw_exif.tiff_header_offset() as usize;
        let payload = raw_exif.payload();
        if off < payload.len() {
            return payload[off..].to_vec();
        }
    }
    Vec::new()
}

/// Extracts ICC profile and EXIF TIFF payload from JPEG XL without rendering pixels.
pub fn extract_jxl_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if bytes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let Ok(image) = JxlImage::builder().read(Cursor::new(bytes)) else {
        return (Vec::new(), Vec::new());
    };
    let icc = image.rendered_icc();
    let exif = extract_jxl_exif(&image);
    (icc, exif)
}

/// Decodes static or first frame of a JPEG XL image (bare codestream or ISOBMFF container) via `jxl-oxide`.
pub fn decode_jxl_memory(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open JPEG XL image: file is empty.".into(),
        ));
    }

    let mut image = JxlImage::builder()
        .read(Cursor::new(bytes))
        .map_err(|e| PixGlideError::Decode(format!("Unable to open JPEG XL image: {e}")))?;
    image.set_cms(Moxcms);

    let w = image.width();
    let h = image.height();
    if !validate_bgra_dimensions(w, h) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let is_animated =
        image.image_header().metadata.animation.is_some() && image.num_loaded_keyframes() > 1;
    let icc_profile = image.rendered_icc();
    let raw_exif_tiff = extract_jxl_exif(&image);
    let exif_info = if !raw_exif_tiff.is_empty() {
        parse_exif_tiff(&raw_exif_tiff).summary
    } else {
        Vec::new()
    };

    let render = image
        .render_frame(0)
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode JPEG XL frame: {e}")))?;
    let buf = render_to_pbgra(&render, &icc_profile)?;
    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };

    Ok(DecodedImage {
        image: buf,
        image_format: "JXL".into(),
        color_mode: color_mode.into(),
        is_animated,
        exif_info,
        icc_profile,
        raw_exif_tiff,
    })
}

/// Decodes composited frames of an animated JPEG XL up to `max_total_bytes` (default 32 MiB).
/// Returns `(frames, complete)`.
pub fn decode_jxl_animation_frames(
    bytes: &[u8],
    max_total_bytes: usize,
) -> (Vec<AnimationFrame>, bool) {
    let mut frames = Vec::new();
    if bytes.is_empty() {
        return (frames, false);
    }

    let Ok(mut image) = JxlImage::builder().read(Cursor::new(bytes)) else {
        return (frames, false);
    };
    image.set_cms(Moxcms);

    let w = image.width();
    let h = image.height();
    if !validate_bgra_dimensions(w, h) {
        return (frames, false);
    }
    let frame_bytes = (w as usize) * (h as usize) * 4;

    let icc_profile = image.rendered_icc();
    let anim_tps = image
        .image_header()
        .metadata
        .animation
        .as_ref()
        .map(|a| (a.tps_numerator, a.tps_denominator));
    let num_keyframes = image.num_loaded_keyframes();
    let mut total_bytes = 0usize;
    let mut hit_budget = false;

    for idx in 0..num_keyframes {
        if !frames.is_empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes
        {
            hit_budget = true;
            break;
        }
        let Ok(render) = image.render_frame(idx) else {
            break;
        };
        let duration_ticks = render.duration();
        let delay_ms = if let Some((tps_num, tps_den)) = anim_tps
            && tps_num > 0
        {
            let ms = (f64::from(duration_ticks) * f64::from(tps_den) * 1000.0) / f64::from(tps_num);
            if ms <= 10.0 { 100 } else { ms.round() as u32 }
        } else {
            100
        };

        let Ok(buf) = render_to_pbgra(&render, &icc_profile) else {
            hit_budget = true;
            break;
        };
        total_bytes += buf.byte_size();
        frames.push(AnimationFrame {
            image: buf,
            delay_ms,
        });
    }

    (frames, !hit_budget)
}
