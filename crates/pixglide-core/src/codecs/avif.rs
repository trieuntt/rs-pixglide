use crate::codecs::DecodedImage;
use crate::color::apply_icc_to_srgb;
use crate::error::{PixGlideError, Result};
use crate::exif::parse_exif_tiff;
use crate::ops::premultiply_bgra_inplace;
use crate::types::{ImageBuffer, validate_bgra_dimensions};

/// Returns true because pure-Rust `av1oxide` AVIF decoder is statically compiled in.
pub fn is_avif_decoder_ready() -> bool {
    true
}

/// Extracts ICC profile and EXIF TIFF bytes from an AVIF container without decoding pixels.
pub fn extract_avif_metadata_only(bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let Ok(info) = av1oxide::avif::parse_info(bytes) else {
        return (Vec::new(), Vec::new());
    };
    (
        info.icc_profile.unwrap_or_default(),
        info.exif.unwrap_or_default(),
    )
}

/// Decodes a static AVIF image (8/10/12-bit, alpha, grid, ICC, EXIF) using 100% pure-Rust `av1oxide`.
pub fn decode_avif_memory(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(PixGlideError::Decode(
            "Unable to open AVIF image: file is empty.".into(),
        ));
    }

    let info = av1oxide::avif::parse_info(bytes)
        .map_err(|e| PixGlideError::Decode(format!("Unable to open AVIF image: {e}")))?;

    if !validate_bgra_dimensions(info.width, info.height) {
        return Err(PixGlideError::AllocationLimitExceeded);
    }

    let icc_profile = info.icc_profile.unwrap_or_default();
    let raw_exif_tiff = info.exif.unwrap_or_default();
    let exif_info = if !raw_exif_tiff.is_empty() {
        parse_exif_tiff(&raw_exif_tiff).summary
    } else {
        Vec::new()
    };

    let rgba = av1oxide::avif::decode_rgba8(bytes)
        .map_err(|e| PixGlideError::Decode(format!("Unable to decode AVIF pixels: {e}")))?;

    let mut buf = ImageBuffer::allocate(rgba.width, rgba.height, info.has_alpha)
        .ok_or(PixGlideError::AllocationLimitExceeded)?;

    let mut any_translucent = false;
    for (dst, src) in buf
        .pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(rgba.pixels.as_chunks::<4>().0.iter())
    {
        dst[0] = src[2]; // B
        dst[1] = src[1]; // G
        dst[2] = src[0]; // R
        let a = if info.has_alpha { src[3] } else { 255 };
        dst[3] = a;
        if a < 255 {
            any_translucent = true;
        }
    }

    if info.has_alpha {
        if info.premultiplied_alpha {
            buf.has_alpha = any_translucent;
        } else {
            premultiply_bgra_inplace(&mut buf);
        }
    } else {
        buf.has_alpha = false;
    }

    if !icc_profile.is_empty() {
        apply_icc_to_srgb(&mut buf, &icc_profile);
    }

    let color_mode = if buf.has_alpha { "RGBA" } else { "RGB" };
    Ok(DecodedImage {
        image: buf,
        image_format: "AVIF".into(),
        color_mode: color_mode.into(),
        is_animated: false,
        exif_info,
        icc_profile,
        raw_exif_tiff,
    })
}
