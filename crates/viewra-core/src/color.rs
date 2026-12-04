use std::sync::OnceLock;

use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};

use crate::types::ImageBuffer;

fn read_be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

fn read_icc_xyz_tag(icc: &[u8], off: u32, sz: u32) -> Option<(f64, f64, f64)> {
    let off = off as usize;
    let sz = sz as usize;
    if sz < 20 || off.checked_add(20)? > icc.len() {
        return None;
    }
    if &icc[off..off + 4] != b"XYZ " {
        return None;
    }
    let s15f16 = |slice: &[u8]| -> f64 { (read_be32(slice) as i32) as f64 / 65536.0 };
    Some((
        s15f16(&icc[off + 8..off + 12]),
        s15f16(&icc[off + 12..off + 16]),
        s15f16(&icc[off + 16..off + 20]),
    ))
}

fn extract_icc_desc_lower(icc: &[u8], off: u32, sz: u32) -> String {
    let off = off as usize;
    let sz = sz as usize;
    let Some(end) = off.checked_add(sz) else {
        return String::new();
    };
    if sz < 12 || end > icc.len() {
        return String::new();
    }
    let base = &icc[off..end];
    let mut out = String::new();
    if &base[0..4] == b"desc" && sz >= 12 {
        let ascii_len = read_be32(&base[8..12]) as usize;
        let avail = ascii_len.min(sz - 12);
        out.reserve(avail);
        for &b in &base[12..12 + avail] {
            if b == 0 {
                break;
            }
            out.push((b as char).to_ascii_lowercase());
        }
    } else if &base[0..4] == b"mluc" && sz >= 28 {
        let rec_count = read_be32(&base[8..12]);
        let rec_size = read_be32(&base[12..16]) as usize;
        if rec_count > 0 && rec_size >= 12 && 16 + rec_size <= sz {
            let str_len = read_be32(&base[20..24]) as usize;
            let str_off = read_be32(&base[24..28]) as usize;
            if let Some(str_end) = str_off.checked_add(str_len)
                && str_end <= sz
            {
                out.reserve(str_len / 2);
                for pair in base[str_off..str_end].as_chunks::<2>().0 {
                    let ch = u16::from_be_bytes([pair[0], pair[1]]);
                    if ch == 0 {
                        break;
                    }
                    if ch < 128 {
                        out.push((ch as u8 as char).to_ascii_lowercase());
                    }
                }
            }
        }
    }
    out
}

/// Returns `true` if `icc_profile` represents standard sRGB
/// (parses ICC v2/v4 `desc`/`mluc` descriptions and D50-adapted XYZ primaries).
pub fn is_srgb_icc_profile(icc_profile: &[u8]) -> bool {
    if icc_profile.len() < 132 {
        return false;
    }
    // ICC profile signature 'acsp' at offset 36
    if &icc_profile[36..40] != b"acsp" {
        return false;
    }
    // Only RGB color space profiles can be sRGB
    if &icc_profile[16..20] != b"RGB " {
        return false;
    }

    let tag_count = read_be32(&icc_profile[128..132]) as usize;
    if tag_count == 0
        || tag_count > 256
        || 132usize
            .checked_add(tag_count.saturating_mul(12))
            .is_none_or(|end| end > icc_profile.len())
    {
        return false;
    }

    let mut r_xyz = None;
    let mut g_xyz = None;
    let mut b_xyz = None;
    let mut any_trc_non_srgb = false;
    let mut desc = String::new();

    for i in 0..tag_count {
        let entry = &icc_profile[132 + i * 12..132 + (i + 1) * 12];
        let tag = &entry[0..4];
        let off = read_be32(&entry[4..8]);
        let sz = read_be32(&entry[8..12]);
        match tag {
            b"rXYZ" => r_xyz = read_icc_xyz_tag(icc_profile, off, sz),
            b"gXYZ" => g_xyz = read_icc_xyz_tag(icc_profile, off, sz),
            b"bXYZ" => b_xyz = read_icc_xyz_tag(icc_profile, off, sz),
            b"rTRC" | b"gTRC" | b"bTRC" => {
                if is_linear_or_non_srgb_trc(icc_profile, off, sz) {
                    any_trc_non_srgb = true;
                }
            }
            b"desc" => desc = extract_icc_desc_lower(icc_profile, off, sz),
            _ => {}
        }
    }

    if any_trc_non_srgb {
        return false;
    }

    // Reject explicit wide-gamut or non-sRGB-TRC descriptions immediately
    if !desc.is_empty()
        && (desc.contains("display p3")
            || desc.contains("p3")
            || desc.contains("adobe rgb")
            || desc.contains("prophoto")
            || desc.contains("rec2020")
            || desc.contains("bt.2020")
            || desc.contains("2020")
            || desc.contains("linear")
            || desc.contains("scrgb")
            || desc.contains("pq")
            || desc.contains("hlg")
            || desc.contains("1.8"))
    {
        return false;
    }

    // Primary check: D50-adapted sRGB XYZ matrix primaries (IEC 61966-2-1)
    if let (Some((rx, ry, rz)), Some((gx, gy, gz)), Some((bx, by, bz))) = (r_xyz, g_xyz, b_xyz) {
        const EPS: f64 = 0.015;
        let match_r =
            (rx - 0.4361).abs() < EPS && (ry - 0.2225).abs() < EPS && (rz - 0.0139).abs() < EPS;
        let match_g =
            (gx - 0.3851).abs() < EPS && (gy - 0.7169).abs() < EPS && (gz - 0.0971).abs() < EPS;
        let match_b =
            (bx - 0.1431).abs() < EPS && (by - 0.0606).abs() < EPS && (bz - 0.7141).abs() < EPS;
        return match_r && match_g && match_b;
    }

    desc.contains("srgb")
}

fn is_linear_or_non_srgb_trc(data: &[u8], off: u32, size: u32) -> bool {
    let off = off as usize;
    let sz = size as usize;
    let Some(end) = off.checked_add(sz) else {
        return false;
    };
    if sz < 12 || end > data.len() {
        return false;
    }
    let tag = &data[off..end];
    if &tag[0..4] == b"curv" {
        let count = read_be32(&tag[8..12]) as usize;
        if count == 0 {
            return true; // Identity / linear gamma 1.0
        }
        if count == 1 && sz >= 14 {
            let gamma = u16::from_be_bytes([tag[12], tag[13]]) as f64 / 256.0;
            // sRGB approximate pure-gamma is ~2.2; reject linear (1.0) or gamma 1.8 etc.
            return (gamma - 2.2).abs() > 0.25;
        }
        if count == 2 {
            // 2-point LUT is always piecewise-linear (gamma 1.0), never sRGB.
            return true;
        }
        if count > 2 {
            let mid_idx = count / 2;
            let byte_off = 12 + mid_idx * 2;
            if byte_off + 2 <= sz {
                let mid = u16::from_be_bytes([tag[byte_off], tag[byte_off + 1]]) as f64 / 65535.0;
                // sRGB EOTF at x = 0.5 is ~0.2140; allow gamma ~2.0..2.4 tolerance (~0.17..0.27).
                return !(0.17..=0.27).contains(&mid);
            }
        }
    } else if &tag[0..4] == b"para" && sz >= 16 {
        let g = (read_be32(&tag[12..16]) as i32) as f64 / 65536.0;
        // Standard sRGB parametric curve has g ~= 2.4 (or simple gamma ~= 2.2); reject linear ~1.0 or ~1.8
        return !(1.95..=2.65).contains(&g);
    }
    false
}

fn srgb_profile() -> &'static ColorProfile {
    static SRGB: OnceLock<ColorProfile> = OnceLock::new();
    SRGB.get_or_init(ColorProfile::new_srgb)
}

/// Applies an embedded ICC v2/v4 profile -> sRGB color transform in-place on a `PBGRA8888` buffer
/// using `moxcms` with perceptual intent. No-op if the profile is empty, invalid, non-RGB, or already sRGB.
pub fn apply_icc_to_srgb(buf: &mut ImageBuffer, icc_profile: &[u8]) {
    if buf.is_empty() || icc_profile.is_empty() || is_srgb_icc_profile(icc_profile) {
        return;
    }

    let Ok(src_profile) = ColorProfile::new_from_slice(icc_profile) else {
        return;
    };
    if src_profile.color_space != DataColorSpace::Rgb {
        return;
    }

    let options = TransformOptions {
        rendering_intent: RenderingIntent::Perceptual,
        ..TransformOptions::default()
    };
    let Ok(xform) =
        src_profile.create_in_place_transform_8bit(Layout::Rgba, srgb_profile(), options)
    else {
        return;
    };

    if buf.has_alpha {
        // Process row-by-row with a single-row RGBA scratch buffer (zero full-image duplicate RAM)
        let row_bytes = (buf.width as usize) * 4;
        let mut row_rgba = vec![0u8; row_bytes];
        for y in 0..buf.height as usize {
            let row = &mut buf.pixels[y * buf.stride..y * buf.stride + row_bytes];
            for (dst, src) in row_rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<4>().0.iter())
            {
                let a = src[3];
                if a == 0 {
                    *dst = [0, 0, 0, 0];
                } else if a == 255 {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = 255;
                } else {
                    let av = u32::from(a);
                    let half = av / 2;
                    dst[0] = ((u32::from(src[2]) * 255 + half) / av).min(255) as u8;
                    dst[1] = ((u32::from(src[1]) * 255 + half) / av).min(255) as u8;
                    dst[2] = ((u32::from(src[0]) * 255 + half) / av).min(255) as u8;
                    dst[3] = a;
                }
            }
            if xform.transform(&mut row_rgba).is_ok() {
                for (dst, src) in row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(row_rgba.as_chunks::<4>().0.iter())
                {
                    let a = src[3];
                    if a == 0 {
                        *dst = [0, 0, 0, 0];
                    } else if a == 255 {
                        dst[0] = src[2];
                        dst[1] = src[1];
                        dst[2] = src[0];
                        dst[3] = 255;
                    } else {
                        let av = u32::from(a);
                        dst[0] = ((u32::from(src[2]) * av + 127) / 255) as u8;
                        dst[1] = ((u32::from(src[1]) * av + 127) / 255) as u8;
                        dst[2] = ((u32::from(src[0]) * av + 127) / 255) as u8;
                        dst[3] = a;
                    }
                }
            }
        }
    } else {
        // In-place swizzle BGRA <-> RGBA around moxcms in-place transform (zero allocation)
        for px in buf.pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let _ = xform.transform(&mut buf.pixels);
        for px in buf.pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_be32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_be_bytes());
    }

    #[test]
    fn icc_v4_mluc_display_p3_and_srgb_primaries_detected() {
        // Build minimal ICC v4 header + mluc UTF-16BE "Display P3" desc tag
        let mut p3 = vec![0u8; 256];
        let p3_len = p3.len() as u32;
        put_be32(&mut p3, 0, p3_len);
        p3[16..20].copy_from_slice(b"RGB ");
        p3[36..40].copy_from_slice(b"acsp");
        put_be32(&mut p3, 128, 1);
        p3[132..136].copy_from_slice(b"desc");
        put_be32(&mut p3, 136, 148);
        put_be32(&mut p3, 140, 48);
        p3[148..152].copy_from_slice(b"mluc");
        put_be32(&mut p3, 156, 1);
        put_be32(&mut p3, 160, 12);
        put_be32(&mut p3, 168, 20);
        put_be32(&mut p3, 172, 28);
        for (i, &b) in b"Display P3".iter().enumerate() {
            p3[176 + i * 2] = 0;
            p3[176 + i * 2 + 1] = b;
        }
        assert!(!is_srgb_icc_profile(&p3));

        // Build minimal ICC profile with exact sRGB D50 XYZ primaries (no ASCII "sRGB" string)
        let mut srgb = vec![0u8; 256];
        let write_xyz = |buf: &mut [u8], off: usize, x: f64, y: f64, z: f64| {
            buf[off..off + 4].copy_from_slice(b"XYZ ");
            put_be32(buf, off + 8, (x * 65536.0) as i32 as u32);
            put_be32(buf, off + 12, (y * 65536.0) as i32 as u32);
            put_be32(buf, off + 16, (z * 65536.0) as i32 as u32);
        };
        let srgb_len = srgb.len() as u32;
        put_be32(&mut srgb, 0, srgb_len);
        srgb[16..20].copy_from_slice(b"RGB ");
        srgb[36..40].copy_from_slice(b"acsp");
        put_be32(&mut srgb, 128, 3);
        srgb[132..136].copy_from_slice(b"rXYZ");
        put_be32(&mut srgb, 136, 172);
        put_be32(&mut srgb, 140, 20);
        srgb[144..148].copy_from_slice(b"gXYZ");
        put_be32(&mut srgb, 148, 192);
        put_be32(&mut srgb, 152, 20);
        srgb[156..160].copy_from_slice(b"bXYZ");
        put_be32(&mut srgb, 160, 212);
        put_be32(&mut srgb, 164, 20);
        write_xyz(&mut srgb, 172, 0.4361, 0.2225, 0.0139);
        write_xyz(&mut srgb, 192, 0.3851, 0.7169, 0.0971);
        write_xyz(&mut srgb, 212, 0.1431, 0.0606, 0.7141);
        assert!(is_srgb_icc_profile(&srgb));
    }

    #[test]
    fn moxcms_converts_display_p3_to_srgb_accurately() {
        let p3_profile = ColorProfile::new_display_p3();
        let p3_icc = p3_profile.encode().expect("encode Display P3 ICC");
        assert!(!p3_icc.is_empty());
        assert!(!is_srgb_icc_profile(&p3_icc));

        let mut buf = ImageBuffer::allocate(16, 16, false).expect("alloc");
        for px in buf.pixels.as_chunks_mut::<4>().0 {
            px[0] = 60; // B
            px[1] = 220; // G
            px[2] = 180; // R
            px[3] = 255; // A
        }
        let orig = [buf.pixels[0], buf.pixels[1], buf.pixels[2]];

        apply_icc_to_srgb(&mut buf, &p3_icc);

        let shifted =
            buf.pixels[0] != orig[0] || buf.pixels[1] != orig[1] || buf.pixels[2] != orig[2];
        assert!(shifted);
        assert_eq!(buf.pixels[3], 255);
    }

    #[test]
    fn linear_srgb_icc_profile_is_not_skipped() {
        // sRGB D50 primaries paired with linear `curv` (count == 0) must NOT be treated as gamma sRGB.
        let mut lin = vec![0u8; 288];
        let write_xyz = |buf: &mut [u8], off: usize, x: f64, y: f64, z: f64| {
            buf[off..off + 4].copy_from_slice(b"XYZ ");
            put_be32(buf, off + 8, (x * 65536.0) as i32 as u32);
            put_be32(buf, off + 12, (y * 65536.0) as i32 as u32);
            put_be32(buf, off + 16, (z * 65536.0) as i32 as u32);
        };
        let len = lin.len() as u32;
        put_be32(&mut lin, 0, len);
        lin[16..20].copy_from_slice(b"RGB ");
        lin[36..40].copy_from_slice(b"acsp");
        put_be32(&mut lin, 128, 4);
        lin[132..136].copy_from_slice(b"rXYZ");
        put_be32(&mut lin, 136, 184);
        put_be32(&mut lin, 140, 20);
        lin[144..148].copy_from_slice(b"gXYZ");
        put_be32(&mut lin, 148, 204);
        put_be32(&mut lin, 152, 20);
        lin[156..160].copy_from_slice(b"bXYZ");
        put_be32(&mut lin, 160, 224);
        put_be32(&mut lin, 164, 20);
        lin[168..172].copy_from_slice(b"rTRC");
        put_be32(&mut lin, 172, 244);
        put_be32(&mut lin, 176, 12);
        write_xyz(&mut lin, 184, 0.4361, 0.2225, 0.0139);
        write_xyz(&mut lin, 204, 0.3851, 0.7169, 0.0971);
        write_xyz(&mut lin, 224, 0.1431, 0.0606, 0.7141);
        lin[244..248].copy_from_slice(b"curv");
        put_be32(&mut lin, 252, 0); // count = 0 => linear identity TRC
        assert!(!is_srgb_icc_profile(&lin));
    }
}
