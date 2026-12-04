use std::f64::consts::PI;

use crate::types::ImageBuffer;

const MIN_RESIZE_DIM: i32 = 1;
const MAX_RESIZE_DIM: i32 = 16_384;

#[inline]
fn clamp_u8_f(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

#[inline]
fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-8 {
        return 1.0;
    }
    let px = PI * x;
    px.sin() / px
}

#[inline]
fn lanczos3(x: f64) -> f64 {
    let ax = x.abs();
    if ax >= 3.0 {
        return 0.0;
    }
    sinc(ax) * sinc(ax / 3.0)
}

#[inline]
fn catmull_rom_f(x: f32) -> f32 {
    let ax = x.abs();
    if ax < 1.0 {
        (1.5 * ax - 2.5) * ax * ax + 1.0
    } else if ax < 2.0 {
        ((-0.5 * ax + 2.5) * ax - 4.0) * ax + 2.0
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct TapDesc {
    start: usize,
    count: usize,
    offset: usize,
}

struct FlatTaps {
    descs: Vec<TapDesc>,
    weights: Vec<f32>,
}

fn build_lanczos3_taps(src_len: usize, dst_len: usize) -> FlatTaps {
    let mut descs = Vec::with_capacity(dst_len);
    let ratio = src_len as f64 / dst_len as f64;
    let filter_scale = ratio.max(1.0);
    let support = 3.0 * filter_scale;
    let approx_taps = (2.0 * support + 2.0).ceil() as usize;
    let mut weights = Vec::with_capacity(dst_len.saturating_mul(approx_taps));

    for i in 0..dst_len {
        let center = (i as f64 + 0.5) * ratio - 0.5;
        let left = (center - support).floor().max(0.0) as usize;
        let right = (center + support).ceil().min((src_len - 1) as f64).max(0.0) as usize;
        let count = right.saturating_sub(left) + 1;
        let offset = weights.len();

        descs.push(TapDesc {
            start: left,
            count,
            offset,
        });

        let mut sum = 0.0f64;
        for k in 0..count {
            let d = ((left + k) as f64 - center) / filter_scale;
            let w = lanczos3(d);
            weights.push(w as f32);
            sum += w;
        }
        if sum.abs() > 1e-8 {
            let inv = (1.0 / sum) as f32;
            for w in &mut weights[offset..offset + count] {
                *w *= inv;
            }
        } else if count > 0 {
            weights[offset] = 1.0;
        }
    }

    FlatTaps { descs, weights }
}

/// Rotates a `PBGRA8888` buffer by `steps_cw * 90°` clockwise using cache-friendly 32×32 tiles.
pub fn rotate_buffer_90(src: &ImageBuffer, steps_cw: i32) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    let steps = steps_cw.rem_euclid(4);
    if steps == 0 {
        return Some(src.clone());
    }

    let sw = src.width as usize;
    let sh = src.height as usize;
    let (dw, dh) = if steps % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let mut dst = ImageBuffer::allocate(dw as u32, dh as u32, src.has_alpha)?;

    const TILE: usize = 32;
    let sp = &src.pixels;
    let dp = &mut dst.pixels;
    let src_stride = src.stride;
    let dst_stride = dst.stride;

    if steps == 1 {
        // 90° CW: (x, y) -> (sh - 1 - y, x)
        for by in (0..sh).step_by(TILE) {
            let y_end = sh.min(by + TILE);
            for bx in (0..sw).step_by(TILE) {
                let x_end = sw.min(bx + TILE);
                for y in by..y_end {
                    let srow = &sp[y * src_stride..y * src_stride + sw * 4];
                    let dx = sh - 1 - y;
                    for x in bx..x_end {
                        let di = x * dst_stride + dx * 4;
                        let si = x * 4;
                        dp[di..di + 4].copy_from_slice(&srow[si..si + 4]);
                    }
                }
            }
        }
    } else if steps == 2 {
        // 180°: (x, y) -> (sw - 1 - x, sh - 1 - y)
        for y in 0..sh {
            let srow = &sp[y * src_stride..y * src_stride + sw * 4];
            let dy = sh - 1 - y;
            let drow = &mut dp[dy * dst_stride..dy * dst_stride + dw * 4];
            for x in 0..sw {
                let dx = sw - 1 - x;
                drow[dx * 4..dx * 4 + 4].copy_from_slice(&srow[x * 4..x * 4 + 4]);
            }
        }
    } else {
        // 270° CW (90° CCW): (x, y) -> (y, sw - 1 - x)
        for by in (0..sh).step_by(TILE) {
            let y_end = sh.min(by + TILE);
            for bx in (0..sw).step_by(TILE) {
                let x_end = sw.min(bx + TILE);
                for y in by..y_end {
                    let srow = &sp[y * src_stride..y * src_stride + sw * 4];
                    for x in bx..x_end {
                        let di = (sw - 1 - x) * dst_stride + y * 4;
                        let si = x * 4;
                        dp[di..di + 4].copy_from_slice(&srow[si..si + 4]);
                    }
                }
            }
        }
    }

    Some(dst)
}

/// Flips a `PBGRA8888` buffer horizontally and/or vertically.
pub fn flip_buffer(src: &ImageBuffer, flip_h: bool, flip_v: bool) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    if !flip_h && !flip_v {
        return Some(src.clone());
    }
    let mut dst = ImageBuffer::allocate(src.width, src.height, src.has_alpha)?;
    let sw = src.width as usize;
    let sh = src.height as usize;

    for y in 0..sh {
        let dy = if flip_v { sh - 1 - y } else { y };
        let srow = &src.pixels[y * src.stride..(y + 1) * src.stride];
        let drow = &mut dst.pixels[dy * dst.stride..(dy + 1) * dst.stride];
        if !flip_h {
            drow.copy_from_slice(srow);
        } else {
            for x in 0..sw {
                let dx = sw - 1 - x;
                drow[dx * 4..dx * 4 + 4].copy_from_slice(&srow[x * 4..x * 4 + 4]);
            }
        }
    }
    Some(dst)
}

/// Applies EXIF Orientation (`1..=8`) to a `PBGRA8888` buffer.
pub fn apply_exif_orientation(src: &ImageBuffer, orientation: u16) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    match orientation {
        2 => flip_buffer(src, true, false),
        3 => rotate_buffer_90(src, 2),
        4 => flip_buffer(src, false, true),
        5 => {
            let rot = rotate_buffer_90(src, 1)?;
            flip_buffer(&rot, true, false)
        }
        6 => rotate_buffer_90(src, 1),
        7 => {
            let rot = rotate_buffer_90(src, 3)?;
            flip_buffer(&rot, true, false)
        }
        8 => rotate_buffer_90(src, 3),
        _ => Some(src.clone()),
    }
}

/// Crops `src` to clamped pixel rectangle `[x, y, w, h]`.
pub fn crop_buffer(src: &ImageBuffer, x: i32, y: i32, w: i32, h: i32) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    let sw = src.width as i32;
    let sh = src.height as i32;
    let cx = x.clamp(0, sw - 1);
    let cy = y.clamp(0, sh - 1);
    let cw = w.clamp(1, sw - cx) as usize;
    let ch = h.clamp(1, sh - cy) as usize;

    let mut dst = ImageBuffer::allocate(cw as u32, ch as u32, src.has_alpha)?;
    let cx_u = cx as usize;
    let cy_u = cy as usize;
    for row in 0..ch {
        let s_off = (cy_u + row) * src.stride + cx_u * 4;
        let d_off = row * dst.stride;
        dst.pixels[d_off..d_off + cw * 4].copy_from_slice(&src.pixels[s_off..s_off + cw * 4]);
    }
    Some(dst)
}

/// High-quality separable Lanczos-3 resize clamped to `[1..=16384]`.
pub fn resize_buffer_lanczos3(
    src: &ImageBuffer,
    target_w: i32,
    target_h: i32,
) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    let tw = target_w.clamp(MIN_RESIZE_DIM, MAX_RESIZE_DIM) as usize;
    let th = target_h.clamp(MIN_RESIZE_DIM, MAX_RESIZE_DIM) as usize;
    let sw = src.width as usize;
    let sh = src.height as usize;
    if sw == tw && sh == th {
        return Some(src.clone());
    }

    let mut dst = ImageBuffer::allocate(tw as u32, th as u32, src.has_alpha)?;
    let x_taps = build_lanczos3_taps(sw, tw);
    let y_taps = build_lanczos3_taps(sh, th);

    let h_first_pixels = (tw as u64).checked_mul(sh as u64)?;
    let v_first_pixels = (sw as u64).checked_mul(th as u64)?;
    const MAX_H_FIRST_TMP_BYTES: u64 = 64 * 1024 * 1024;
    let h_first_bytes = h_first_pixels.checked_mul(16);

    if h_first_pixels <= v_first_pixels
        && h_first_bytes.is_some_and(|bytes| bytes <= MAX_H_FIRST_TMP_BYTES)
    {
        let tmp_len = usize::try_from(h_first_pixels.checked_mul(4)?).ok()?;
        let mut tmp = Vec::new();
        tmp.try_reserve_exact(tmp_len).ok()?;
        tmp.resize(tmp_len, 0.0f32);

        // Pass 1: Horizontal (sw x sh) -> (tw x sh)
        let tmp_row_floats = tw * 4;
        for y in 0..sh {
            let srow = &src.pixels[y * src.stride..(y + 1) * src.stride];
            let drow = &mut tmp[y * tmp_row_floats..(y + 1) * tmp_row_floats];
            for (x, tap) in x_taps.descs.iter().enumerate() {
                let wslice = &x_taps.weights[tap.offset..tap.offset + tap.count];
                let mut b = 0.0f32;
                let mut g = 0.0f32;
                let mut r = 0.0f32;
                let mut a = 0.0f32;
                let mut p_idx = tap.start * 4;
                for &w in wslice {
                    b += w * f32::from(srow[p_idx]);
                    g += w * f32::from(srow[p_idx + 1]);
                    r += w * f32::from(srow[p_idx + 2]);
                    a += w * f32::from(srow[p_idx + 3]);
                    p_idx += 4;
                }
                drow[x * 4] = b;
                drow[x * 4 + 1] = g;
                drow[x * 4 + 2] = r;
                drow[x * 4 + 3] = a;
            }
        }

        // Pass 2: Vertical (tw x sh) -> (tw x th)
        let mut acc = vec![0.0f32; tmp_row_floats];
        for (y, tap) in y_taps.descs.iter().enumerate() {
            let wslice = &y_taps.weights[tap.offset..tap.offset + tap.count];
            acc.fill(0.0);
            for (k, &w) in wslice.iter().enumerate() {
                let srow =
                    &tmp[(tap.start + k) * tmp_row_floats..(tap.start + k + 1) * tmp_row_floats];
                for (dst_f, &src_f) in acc.iter_mut().zip(srow.iter()) {
                    *dst_f += w * src_f;
                }
            }
            let drow = &mut dst.pixels[y * dst.stride..(y + 1) * dst.stride];
            if src.has_alpha {
                for x in 0..tw {
                    let out_a = clamp_u8_f(acc[x * 4 + 3]);
                    let max_c = f32::from(out_a);
                    drow[x * 4] = clamp_u8_f(acc[x * 4].min(max_c));
                    drow[x * 4 + 1] = clamp_u8_f(acc[x * 4 + 1].min(max_c));
                    drow[x * 4 + 2] = clamp_u8_f(acc[x * 4 + 2].min(max_c));
                    drow[x * 4 + 3] = out_a;
                }
            } else {
                for x in 0..tw {
                    drow[x * 4] = clamp_u8_f(acc[x * 4]);
                    drow[x * 4 + 1] = clamp_u8_f(acc[x * 4 + 1]);
                    drow[x * 4 + 2] = clamp_u8_f(acc[x * 4 + 2]);
                    drow[x * 4 + 3] = 255;
                }
            }
        }
    } else {
        // Vertical-first avoids huge intermediates on extreme aspect ratios
        let tmp_row_floats = sw * 4;
        let mut row_acc = vec![0.0f32; tmp_row_floats];
        for (y, ytap) in y_taps.descs.iter().enumerate() {
            let yw = &y_taps.weights[ytap.offset..ytap.offset + ytap.count];
            row_acc.fill(0.0);
            for (k, &w) in yw.iter().enumerate() {
                let srow =
                    &src.pixels[(ytap.start + k) * src.stride..(ytap.start + k + 1) * src.stride];
                for (dst_f, &src_b) in row_acc.iter_mut().zip(srow.iter()) {
                    *dst_f += w * f32::from(src_b);
                }
            }
            let drow = &mut dst.pixels[y * dst.stride..(y + 1) * dst.stride];
            for (x, xtap) in x_taps.descs.iter().enumerate() {
                let xw = &x_taps.weights[xtap.offset..xtap.offset + xtap.count];
                let mut b = 0.0f32;
                let mut g = 0.0f32;
                let mut r = 0.0f32;
                let mut a = 0.0f32;
                let mut p_idx = xtap.start * 4;
                for &w in xw {
                    b += w * row_acc[p_idx];
                    g += w * row_acc[p_idx + 1];
                    r += w * row_acc[p_idx + 2];
                    a += w * row_acc[p_idx + 3];
                    p_idx += 4;
                }
                let out_a = if src.has_alpha { clamp_u8_f(a) } else { 255 };
                let max_c = f32::from(out_a);
                drow[x * 4] = clamp_u8_f(b.min(max_c));
                drow[x * 4 + 1] = clamp_u8_f(g.min(max_c));
                drow[x * 4 + 2] = clamp_u8_f(r.min(max_c));
                drow[x * 4 + 3] = out_a;
            }
        }
    }

    Some(dst)
}

/// Computes largest inscribed axis-aligned `(width, height)` after rotation with zero empty corners (`1 px` inset).
pub fn rotated_bounding_size(
    width: i32,
    height: i32,
    rot90_steps: i32,
    angle_deg: f64,
) -> (u32, u32) {
    let (mut w1, mut h1) = if rot90_steps % 2 != 0 {
        (height, width)
    } else {
        (width, height)
    };
    w1 = w1.max(1);
    h1 = h1.max(1);

    if !angle_deg.is_finite() {
        return (w1 as u32, h1 as u32);
    }

    let mut norm_angle = angle_deg % 360.0;
    if norm_angle < 0.0 {
        norm_angle += 360.0;
    }

    if norm_angle.abs() < 1e-6
        || (norm_angle - 360.0).abs() < 1e-6
        || (norm_angle - 180.0).abs() < 1e-6
    {
        return (w1 as u32, h1 as u32);
    }
    if (norm_angle - 90.0).abs() < 1e-6 || (norm_angle - 270.0).abs() < 1e-6 {
        return (h1 as u32, w1 as u32);
    }

    let rad = norm_angle * (PI / 180.0);
    let cos_a = rad.cos().abs();
    let sin_a = rad.sin().abs();
    let sin_2a = 2.0 * sin_a * cos_a;
    let cos_2a = (cos_a * cos_a - sin_a * sin_a).abs();

    let (crop_w, crop_h) =
        if f64::from(w1.min(h1)) <= sin_2a * f64::from(w1.max(h1)) || cos_2a < 1e-6 {
            let half_min = 0.5 * f64::from(w1.min(h1));
            if w1 < h1 {
                (half_min / cos_a, half_min / sin_a)
            } else {
                (half_min / sin_a, half_min / cos_a)
            }
        } else {
            let signed_cos_2a = cos_a * cos_a - sin_a * sin_a;
            (
                (f64::from(w1) * cos_a - f64::from(h1) * sin_a) / signed_cos_2a,
                (f64::from(h1) * cos_a - f64::from(w1) * sin_a) / signed_cos_2a,
            )
        };

    let out_w = ((crop_w.abs() + 1e-6).floor() as i32 - 1).max(1) as u32;
    let out_h = ((crop_h.abs() + 1e-6).floor() as i32 - 1).max(1) as u32;
    (out_w, out_h)
}

/// Applies 90° turns, screen-space mirror/flip, and free angle (`-180°..=+180°`) with inscribed auto-crop.
pub fn transform_buffer(
    src: &ImageBuffer,
    rot90_steps: i32,
    flip_horizontal: bool,
    flip_vertical: bool,
    angle_deg: f64,
) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }

    let steps = rot90_steps.rem_euclid(4);
    let mut current: Option<ImageBuffer> = None;
    if steps != 0 {
        current = Some(rotate_buffer_90(src, steps)?);
    }
    if flip_horizontal || flip_vertical {
        let base = current.as_ref().unwrap_or(src);
        current = Some(flip_buffer(base, flip_horizontal, flip_vertical)?);
    }
    let img = current.as_ref().unwrap_or(src);

    let clamped = if angle_deg.is_finite() {
        angle_deg.clamp(-180.0, 180.0)
    } else {
        0.0
    };
    let mut norm = clamped % 360.0;
    if norm < 0.0 {
        norm += 360.0;
    }

    if norm.abs() < 1e-6 || (norm - 360.0).abs() < 1e-6 {
        return Some(current.unwrap_or_else(|| src.clone()));
    }
    if (norm - 90.0).abs() < 1e-6 {
        return rotate_buffer_90(img, 1);
    }
    if (norm - 180.0).abs() < 1e-6 {
        return rotate_buffer_90(img, 2);
    }
    if (norm - 270.0).abs() < 1e-6 {
        return rotate_buffer_90(img, 3);
    }

    let (out_w, out_h) = rotated_bounding_size(img.width as i32, img.height as i32, 0, clamped);
    let mut out = ImageBuffer::allocate(out_w, out_h, img.has_alpha)?;

    let rad = -clamped * (PI / 180.0);
    let cos_d = rad.cos();
    let sin_d = rad.sin();
    let scx = f64::from(img.width) * 0.5;
    let scy = f64::from(img.height) * 0.5;
    let dcx = f64::from(out_w) * 0.5;
    let dcy = f64::from(out_h) * 0.5;
    let max_x = (img.width - 1) as i32;
    let max_y = (img.height - 1) as i32;
    let src_stride = img.stride;
    let src_base = &img.pixels;
    let has_alpha = img.has_alpha;

    for dy in 0..out_h as usize {
        let ry = (dy as f64 + 0.5) - dcy;
        let rx0 = 0.5 - dcx;
        let mut sx = rx0 * cos_d - ry * sin_d + scx - 0.5;
        let mut sy = rx0 * sin_d + ry * cos_d + scy - 0.5;
        let drow = &mut out.pixels[dy * out.stride..(dy + 1) * out.stride];

        for dx in 0..out_w as usize {
            let ix = sx.floor() as i32;
            let iy = sy.floor() as i32;
            let fx = (sx - f64::from(ix)) as f32;
            let fy = (sy - f64::from(iy)) as f32;

            let wx0 = catmull_rom_f(fx + 1.0);
            let wx1 = catmull_rom_f(fx);
            let wx2 = catmull_rom_f(fx - 1.0);
            let wx3 = catmull_rom_f(fx - 2.0);
            let wy = [
                catmull_rom_f(fy + 1.0),
                catmull_rom_f(fy),
                catmull_rom_f(fy - 1.0),
                catmull_rom_f(fy - 2.0),
            ];

            let (mut b, mut g, mut r, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            if ix >= 1 && ix + 2 <= max_x && iy >= 1 && iy + 2 <= max_y {
                let mut row_off = (iy - 1) as usize * src_stride + (ix - 1) as usize * 4;
                for &w_y in &wy {
                    let row = &src_base[row_off..row_off + 16];
                    let rb = wx0 * f32::from(row[0])
                        + wx1 * f32::from(row[4])
                        + wx2 * f32::from(row[8])
                        + wx3 * f32::from(row[12]);
                    let rg = wx0 * f32::from(row[1])
                        + wx1 * f32::from(row[5])
                        + wx2 * f32::from(row[9])
                        + wx3 * f32::from(row[13]);
                    let rr = wx0 * f32::from(row[2])
                        + wx1 * f32::from(row[6])
                        + wx2 * f32::from(row[10])
                        + wx3 * f32::from(row[14]);
                    b += w_y * rb;
                    g += w_y * rg;
                    r += w_y * rr;
                    if has_alpha {
                        let ra = wx0 * f32::from(row[3])
                            + wx1 * f32::from(row[7])
                            + wx2 * f32::from(row[11])
                            + wx3 * f32::from(row[15]);
                        a += w_y * ra;
                    }
                    row_off += src_stride;
                }
            } else {
                let wx = [wx0, wx1, wx2, wx3];
                for (ky, &w_y) in wy.iter().enumerate() {
                    let py = (iy + ky as i32 - 1).clamp(0, max_y) as usize;
                    let srow = &src_base[py * src_stride..(py + 1) * src_stride];
                    for (kx, &w_x) in wx.iter().enumerate() {
                        let px = (ix + kx as i32 - 1).clamp(0, max_x) as usize;
                        let w = w_y * w_x;
                        let p = &srow[px * 4..px * 4 + 4];
                        b += w * f32::from(p[0]);
                        g += w * f32::from(p[1]);
                        r += w * f32::from(p[2]);
                        if has_alpha {
                            a += w * f32::from(p[3]);
                        }
                    }
                }
            }

            let out_a = if has_alpha { clamp_u8_f(a) } else { 255 };
            let max_c = f32::from(out_a);
            drow[dx * 4] = clamp_u8_f(b.min(max_c));
            drow[dx * 4 + 1] = clamp_u8_f(g.min(max_c));
            drow[dx * 4 + 2] = clamp_u8_f(r.min(max_c));
            drow[dx * 4 + 3] = out_a;

            sx += cos_d;
            sy += sin_d;
        }
    }

    Some(out)
}

/// Composites a premultiplied `PBGRA8888` image onto opaque white (`#FFFFFF`) for non-alpha formats.
pub fn flatten_alpha_white(src: &ImageBuffer) -> Option<ImageBuffer> {
    if src.is_empty() {
        return None;
    }
    let mut dst = ImageBuffer::allocate(src.width, src.height, false)?;
    for (sp, dp) in src
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.pixels.as_chunks_mut::<4>().0.iter_mut())
    {
        if !src.has_alpha || sp[3] == 255 {
            dp[0] = sp[0];
            dp[1] = sp[1];
            dp[2] = sp[2];
            dp[3] = 255;
        } else {
            let inv_a = 255u16 - u16::from(sp[3]);
            dp[0] = (u16::from(sp[0]) + inv_a).min(255) as u8;
            dp[1] = (u16::from(sp[1]) + inv_a).min(255) as u8;
            dp[2] = (u16::from(sp[2]) + inv_a).min(255) as u8;
            dp[3] = 255;
        }
    }
    Some(dst)
}

/// Converts straight BGRA to premultiplied `PBGRA8888` in-place and updates `buf.has_alpha`.
pub fn premultiply_bgra_inplace(buf: &mut ImageBuffer) {
    if buf.is_empty() {
        return;
    }
    let mut any_translucent = false;
    for p in buf.pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a < 255 {
            any_translucent = true;
            p[0] = ((u32::from(p[0]) * a + 127) / 255) as u8;
            p[1] = ((u32::from(p[1]) * a + 127) / 255) as u8;
            p[2] = ((u32::from(p[2]) * a + 127) / 255) as u8;
        }
    }
    buf.has_alpha = any_translucent;
}

const UNPREMUL_RECIP: [u32; 256] = {
    let mut lut = [0u32; 256];
    let mut a = 1usize;
    while a < 256 {
        lut[a] = ((255u32 << 16) + (a as u32 / 2)) / (a as u32);
        a += 1;
    }
    lut
};

/// Unpremultiplies `PBGRA8888` into straight `RGBA8888`.
pub fn unpremultiply_bgra_to_rgba(src: &ImageBuffer) -> Vec<u8> {
    let mut out = vec![0u8; src.pixels.len()];
    for (sp, dp) in src
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = if src.has_alpha { sp[3] } else { 255 };
        if a == 0 {
            dp.fill(0);
        } else if a == 255 {
            dp[0] = sp[2]; // R
            dp[1] = sp[1]; // G
            dp[2] = sp[0]; // B
            dp[3] = 255;
        } else {
            let recip = UNPREMUL_RECIP[a as usize];
            dp[0] = ((u32::from(sp[2]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[1] = ((u32::from(sp[1]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[2] = ((u32::from(sp[0]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[3] = a;
        }
    }
    out
}

/// Unpremultiplies `PBGRA8888` into straight `BGRA8888`.
pub fn unpremultiply_bgra_to_bgra(src: &ImageBuffer) -> Vec<u8> {
    let mut out = vec![0u8; src.pixels.len()];
    for (sp, dp) in src
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = if src.has_alpha { sp[3] } else { 255 };
        if a == 0 {
            dp.fill(0);
        } else if a == 255 {
            dp[0] = sp[0];
            dp[1] = sp[1];
            dp[2] = sp[2];
            dp[3] = 255;
        } else {
            let recip = UNPREMUL_RECIP[a as usize];
            dp[0] = ((u32::from(sp[0]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[1] = ((u32::from(sp[1]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[2] = ((u32::from(sp[2]) * recip + 0x8000) >> 16).min(255) as u8;
            dp[3] = a;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_solid_bgra(w: u32, h: u32, b: u8, g: u8, r: u8, a: u8) -> ImageBuffer {
        let mut img = ImageBuffer::allocate(w, h, a < 255).expect("alloc");
        for p in img.pixels.as_chunks_mut::<4>().0 {
            p[0] = b;
            p[1] = g;
            p[2] = r;
            p[3] = a;
        }
        img
    }

    #[test]
    fn rotated_bounding_size_matches_spec_formula() {
        assert_eq!(rotated_bounding_size(1000, 600, 0, 0.0), (1000, 600));
        assert_eq!(rotated_bounding_size(1000, 600, 1, 0.0), (600, 1000));
        assert_eq!(rotated_bounding_size(1000, 600, 0, 90.0), (600, 1000));
        assert_eq!(rotated_bounding_size(1000, 600, 0, 180.0), (1000, 600));

        let (w15, h15) = rotated_bounding_size(1000, 600, 0, 15.0);
        assert!(w15 > 700 && w15 < 1000);
        assert!(h15 > 300 && h15 < 600);

        let (w45, h45) = rotated_bounding_size(800, 800, 0, 45.0);
        assert!((w45 as i32 - 564).abs() <= 2);
        assert!((h45 as i32 - 564).abs() <= 2);
    }

    #[test]
    fn lanczos3_resize_preserves_uniform_color_and_clamps() {
        let src = make_solid_bgra(120, 80, 40, 120, 210, 255);
        let resized = resize_buffer_lanczos3(&src, 60, 40).expect("resize");
        assert_eq!(resized.width, 60);
        assert_eq!(resized.height, 40);
        assert!(!resized.has_alpha);
        let p = &resized.pixels[(20 * 60 + 30) * 4..];
        assert!((i16::from(p[0]) - 40).abs() <= 1);
        assert!((i16::from(p[1]) - 120).abs() <= 1);
        assert!((i16::from(p[2]) - 210).abs() <= 1);
        assert_eq!(p[3], 255);
    }

    #[test]
    fn crop_clamps_cleanly() {
        let src = make_solid_bgra(100, 50, 10, 20, 30, 255);
        let cropped = crop_buffer(&src, 80, 30, 500, 500).expect("crop");
        assert_eq!(cropped.width, 20);
        assert_eq!(cropped.height, 20);
    }

    #[test]
    fn free_angle_transform_has_no_empty_corner_triangles() {
        let src = make_solid_bgra(200, 120, 30, 160, 240, 255);
        let out = transform_buffer(&src, 0, false, false, 23.0).expect("transform");
        let (ew, eh) = rotated_bounding_size(200, 120, 0, 23.0);
        assert_eq!(out.width, ew);
        assert_eq!(out.height, eh);

        let corners = [
            (0usize, 0usize),
            (out.width as usize - 1, 0),
            (0, out.height as usize - 1),
            (out.width as usize - 1, out.height as usize - 1),
        ];
        for (cx, cy) in corners {
            let p = &out.pixels[cy * out.stride + cx * 4..];
            assert!((i16::from(p[0]) - 30).abs() <= 2);
            assert!((i16::from(p[1]) - 160).abs() <= 2);
            assert!((i16::from(p[2]) - 240).abs() <= 2);
            assert_eq!(p[3], 255);
        }
    }

    #[test]
    fn flatten_alpha_white_composites_correctly() {
        let src = make_solid_bgra(4, 4, 0, 0, 128, 128);
        let flat = flatten_alpha_white(&src).expect("flatten");
        assert!(!flat.has_alpha);
        assert_eq!(flat.pixels[0], 127);
        assert_eq!(flat.pixels[1], 127);
        assert_eq!(flat.pixels[2], 255);
        assert_eq!(flat.pixels[3], 255);
    }

    #[test]
    fn non_finite_angles_and_unpremul_lut_are_safe_and_exact() {
        assert_eq!(rotated_bounding_size(120, 80, 0, f64::NAN), (120, 80));
        assert_eq!(rotated_bounding_size(120, 80, 1, f64::INFINITY), (80, 120));
        let src = make_solid_bgra(16, 12, 40, 80, 120, 255);
        let safe_nan = transform_buffer(&src, 0, false, false, f64::NAN).expect("nan transform");
        assert_eq!((safe_nan.width, safe_nan.height), (16, 12));

        let mut alpha_buf = ImageBuffer::allocate(256, 1, true).expect("alloc");
        for a in 0u32..256 {
            let off = (a as usize) * 4;
            let c = (a / 2) as u8;
            alpha_buf.pixels[off] = c;
            alpha_buf.pixels[off + 1] = c;
            alpha_buf.pixels[off + 2] = c;
            alpha_buf.pixels[off + 3] = a as u8;
        }
        let straight = unpremultiply_bgra_to_rgba(&alpha_buf);
        for a in 1u32..255 {
            let c = a / 2;
            let expected = ((c * 255 + a / 2) / a).min(255) as u8;
            let got = straight[(a as usize) * 4];
            assert!(
                (i16::from(got) - i16::from(expected)).abs() <= 1,
                "alpha={a}: expected={expected}, got={got}"
            );
        }
    }
}
