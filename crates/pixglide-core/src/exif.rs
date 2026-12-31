use crate::error::{PixGlideError, Result};
use crate::types::ExifEntry;

const TAG_MAKE: u16 = 0x010F;
const TAG_MODEL: u16 = 0x0110;
const TAG_ORIENTATION: u16 = 0x0112;
const TAG_DATE_TIME: u16 = 0x0132;
const TAG_EXIF_IFD_POINTER: u16 = 0x8769;
const TAG_EXPOSURE_TIME: u16 = 0x829A;
const TAG_F_NUMBER: u16 = 0x829D;
const TAG_ISO_SPEED: u16 = 0x8827;
const TAG_PHOTOGRAPHIC_SENSITIVITY: u16 = 0x8832;
const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;
const TAG_FOCAL_LENGTH: u16 = 0x920A;

const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;
const TYPE_SRATIONAL: u16 = 10;

/// Parsed EXIF orientation (1..=8) and formatted display rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExifData {
    pub orientation: u16,
    pub summary: Vec<ExifEntry>,
}

impl Default for ExifData {
    fn default() -> Self {
        Self {
            orientation: 1,
            summary: Vec::new(),
        }
    }
}

fn read_u16(data: &[u8], off: usize, le: bool) -> u16 {
    let Some(slice) = data.get(off..off + 2) else {
        return 0;
    };
    if le {
        u16::from_le_bytes([slice[0], slice[1]])
    } else {
        u16::from_be_bytes([slice[0], slice[1]])
    }
}

fn read_u32(data: &[u8], off: usize, le: bool) -> u32 {
    let Some(slice) = data.get(off..off + 4) else {
        return 0;
    };
    if le {
        u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
    } else {
        u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
    }
}

fn write_u16(dst: &mut [u8], val: u16, le: bool) {
    let b = if le {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    };
    dst[0] = b[0];
    dst[1] = b[1];
}

fn write_u32(dst: &mut [u8], val: u32, le: bool) {
    let b = if le {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    };
    dst[0..4].copy_from_slice(&b);
}

fn trim_exif_str(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let s = String::from_utf8_lossy(&raw[..end]);
    s.trim_matches(|c: char| matches!(c, '\0' | ' ' | '\t' | '\r' | '\n'))
        .to_string()
}

fn starts_with_icase(text: &str, prefix: &str) -> bool {
    let tb = text.as_bytes();
    let pb = prefix.as_bytes();
    if pb.len() > tb.len() {
        return false;
    }
    tb[..pb.len()].eq_ignore_ascii_case(pb)
}

fn strip_exif_header(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(b"Exif\0\0") {
        &bytes[6..]
    } else {
        bytes
    }
}

fn read_ascii_tag(tiff: &[u8], entry_off: usize, count: u32, le: bool) -> String {
    if count == 0 {
        return String::new();
    }
    let data_off = if count <= 4 {
        entry_off + 8
    } else {
        read_u32(tiff, entry_off + 8, le) as usize
    };
    if data_off >= tiff.len() {
        return String::new();
    }
    let avail = (count as usize).min(tiff.len() - data_off);
    trim_exif_str(&tiff[data_off..data_off + avail])
}

fn read_rational_tag(tiff: &[u8], entry_off: usize, typ: u16, count: u32, le: bool) -> Option<f64> {
    if count == 0 {
        return None;
    }
    let data_off = read_u32(tiff, entry_off + 8, le) as usize;
    if data_off.checked_add(8)? > tiff.len() {
        return None;
    }
    if typ == TYPE_RATIONAL {
        let num = read_u32(tiff, data_off, le);
        let den = read_u32(tiff, data_off + 4, le);
        if den == 0 {
            return None;
        }
        return Some(f64::from(num) / f64::from(den));
    }
    if typ == TYPE_SRATIONAL {
        let num = read_u32(tiff, data_off, le) as i32;
        let den = read_u32(tiff, data_off + 4, le) as i32;
        if den == 0 {
            return None;
        }
        return Some(f64::from(num) / f64::from(den));
    }
    None
}

fn read_int_tag(tiff: &[u8], entry_off: usize, typ: u16, count: u32, le: bool) -> Option<u32> {
    if count == 0 {
        return None;
    }
    if typ == TYPE_SHORT {
        if count <= 2 {
            return Some(u32::from(read_u16(tiff, entry_off + 8, le)));
        }
        let off = read_u32(tiff, entry_off + 8, le) as usize;
        if off.checked_add(2)? > tiff.len() {
            return None;
        }
        return Some(u32::from(read_u16(tiff, off, le)));
    }
    if typ == TYPE_LONG {
        if count == 1 {
            return Some(read_u32(tiff, entry_off + 8, le));
        }
        let off = read_u32(tiff, entry_off + 8, le) as usize;
        if off.checked_add(4)? > tiff.len() {
            return None;
        }
        return Some(read_u32(tiff, off, le));
    }
    None
}

#[derive(Default)]
struct ParsedRawFields {
    make: String,
    model: String,
    date_time: String,
    date_time_original: String,
    exposure: Option<f64>,
    f_number: Option<f64>,
    iso: Option<u32>,
    focal_length: Option<f64>,
    orientation: Option<u16>,
    exif_ifd_offset: u32,
}

fn parse_ifd(tiff: &[u8], ifd_off: usize, le: bool, out: &mut ParsedRawFields) {
    if ifd_off.saturating_add(2) > tiff.len() {
        return;
    }
    let num_entries = read_u16(tiff, ifd_off, le);
    let mut pos = ifd_off + 2;
    for _ in 0..num_entries {
        if pos.saturating_add(12) > tiff.len() {
            break;
        }
        let tag = read_u16(tiff, pos, le);
        let typ = read_u16(tiff, pos + 2, le);
        let count = read_u32(tiff, pos + 4, le);

        match tag {
            TAG_MAKE if typ == TYPE_ASCII => out.make = read_ascii_tag(tiff, pos, count, le),
            TAG_MODEL if typ == TYPE_ASCII => out.model = read_ascii_tag(tiff, pos, count, le),
            TAG_DATE_TIME if typ == TYPE_ASCII => {
                out.date_time = read_ascii_tag(tiff, pos, count, le)
            }
            TAG_DATE_TIME_ORIGINAL if typ == TYPE_ASCII => {
                out.date_time_original = read_ascii_tag(tiff, pos, count, le)
            }
            TAG_ORIENTATION => {
                if let Some(v) = read_int_tag(tiff, pos, typ, count, le)
                    && (1..=8).contains(&v)
                {
                    out.orientation = Some(v as u16);
                }
            }
            TAG_EXIF_IFD_POINTER => {
                if let Some(v) = read_int_tag(tiff, pos, typ, count, le) {
                    out.exif_ifd_offset = v;
                }
            }
            TAG_EXPOSURE_TIME => out.exposure = read_rational_tag(tiff, pos, typ, count, le),
            TAG_F_NUMBER => out.f_number = read_rational_tag(tiff, pos, typ, count, le),
            TAG_ISO_SPEED | TAG_PHOTOGRAPHIC_SENSITIVITY => {
                if out.iso.is_none() {
                    out.iso = read_int_tag(tiff, pos, typ, count, le);
                }
            }
            TAG_FOCAL_LENGTH => out.focal_length = read_rational_tag(tiff, pos, typ, count, le),
            _ => {}
        }
        pos += 12;
    }
}

struct JpegApp1Location {
    marker_offset: usize,
    payload_offset: usize,
    payload_size: usize,
}

fn find_jpeg_exif_app1(jpeg: &[u8]) -> Option<JpegApp1Location> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 2 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            break;
        }
        while pos < jpeg.len() && jpeg[pos] == 0xFF {
            pos += 1;
        }
        if pos >= jpeg.len() {
            break;
        }
        let marker = jpeg[pos];
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            break; // EOI or SOS
        }
        if marker == 0x00 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        if pos + 2 > jpeg.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([jpeg[pos], jpeg[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > jpeg.len() {
            break;
        }
        let payload_off = pos + 2;
        let payload_sz = seg_len - 2;
        if marker == 0xE1 && payload_sz >= 14 && jpeg[payload_off..].starts_with(b"Exif\0\0") {
            return Some(JpegApp1Location {
                marker_offset: pos - 2,
                payload_offset: payload_off,
                payload_size: payload_sz,
            });
        }
        pos += seg_len;
    }
    None
}

fn build_minimal_exif_app1(orientation: u16) -> Vec<u8> {
    let mut seg = vec![0u8; 2 + 2 + 6 + 8 + 2 + 12 + 4];
    seg[0] = 0xFF;
    seg[1] = 0xE1;
    let seg_len = (seg.len() - 2) as u16; // 34
    seg[2..4].copy_from_slice(&seg_len.to_be_bytes());
    seg[4..10].copy_from_slice(b"Exif\0\0");
    // TIFF Little-Endian header at offset 10
    seg[10] = b'I';
    seg[11] = b'I';
    write_u16(&mut seg[12..], 42, true);
    write_u32(&mut seg[14..], 8, true); // IFD0 offset = 8
    // IFD0 at offset 18
    write_u16(&mut seg[18..], 1, true); // 1 entry
    write_u16(&mut seg[20..], TAG_ORIENTATION, true);
    write_u16(&mut seg[22..], TYPE_SHORT, true);
    write_u32(&mut seg[24..], 1, true);
    write_u16(&mut seg[28..], orientation, true);
    seg
}

/// Computes the new EXIF Orientation tag (1..=8) after `steps_cw * 90°` clockwise turns.
pub fn rotate_orientation_tag(current: u16, steps_cw: i32) -> u16 {
    const CW_MAP: [u16; 9] = [1, 6, 7, 8, 5, 2, 3, 4, 1];
    let mut orient = if (1..=8).contains(&current) {
        current
    } else {
        1
    };
    let steps = steps_cw.rem_euclid(4);
    for _ in 0..steps {
        orient = CW_MAP[orient as usize];
    }
    orient
}

/// Human-readable orientation description matching PixGlide's spec.
pub fn orientation_label(orientation: u16) -> &'static str {
    match orientation {
        1 => "Normal (0°)",
        2 => "Flipped Horizontal",
        3 => "Rotated 180°",
        4 => "Flipped Vertical",
        5 => "Transposed",
        6 => "Rotated 90° CW",
        7 => "Transverse",
        8 => "Rotated 90° CCW",
        _ => "",
    }
}

/// Parses raw TIFF EXIF bytes (starting at `"II"` or `"MM"`, or preceded by `"Exif\0\0"`).
pub fn parse_exif_tiff(bytes: &[u8]) -> ExifData {
    let mut result = ExifData::default();
    let tiff = strip_exif_header(bytes);
    if tiff.len() < 8 {
        return result;
    }

    let le = if tiff[0] == b'I' && tiff[1] == b'I' {
        true
    } else if tiff[0] == b'M' && tiff[1] == b'M' {
        false
    } else {
        return result;
    };

    if read_u16(tiff, 2, le) != 42 {
        return result;
    }
    let ifd0_off = read_u32(tiff, 4, le) as usize;
    if ifd0_off < 8 || ifd0_off >= tiff.len() {
        return result;
    }

    let mut raw = ParsedRawFields::default();
    parse_ifd(tiff, ifd0_off, le, &mut raw);
    let exif_off = raw.exif_ifd_offset as usize;
    if exif_off >= 8 && exif_off < tiff.len() {
        parse_ifd(tiff, exif_off, le, &mut raw);
    }

    if let Some(ori) = raw.orientation {
        result.orientation = ori;
    }

    if !raw.make.is_empty() && !raw.model.is_empty() {
        let cam = if starts_with_icase(&raw.model, &raw.make) {
            raw.model
        } else {
            format!("{} {}", raw.make, raw.model)
        };
        result.summary.push(ExifEntry::new("Camera", cam));
    } else if !raw.model.is_empty() || !raw.make.is_empty() {
        let cam = if !raw.model.is_empty() {
            raw.model
        } else {
            raw.make
        };
        result.summary.push(ExifEntry::new("Camera", cam));
    }

    let dt = if !raw.date_time_original.is_empty() {
        &raw.date_time_original
    } else {
        &raw.date_time
    };
    if !dt.is_empty() {
        result.summary.push(ExifEntry::new("Date Taken", dt));
    }

    if let Some(exp) = raw.exposure
        && exp.is_finite()
        && exp > 0.0
    {
        if (1e-6..1.0).contains(&exp) {
            let denom = (1.0 / exp).round() as i64;
            if denom > 0 {
                result
                    .summary
                    .push(ExifEntry::new("Exposure", format!("1/{denom} s")));
            }
        } else if exp >= 1.0 {
            result
                .summary
                .push(ExifEntry::new("Exposure", format!("{exp:.2} s")));
        }
    }

    if let Some(fnum) = raw.f_number
        && fnum > 0.0
    {
        result
            .summary
            .push(ExifEntry::new("Aperture", format!("f/{fnum:.1}")));
    }

    if let Some(iso) = raw.iso
        && iso > 0
    {
        result
            .summary
            .push(ExifEntry::new("ISO", format!("ISO {iso}")));
    }

    if let Some(fl) = raw.focal_length
        && fl > 0.0
    {
        result
            .summary
            .push(ExifEntry::new("Focal Length", format!("{fl:.1} mm")));
    }

    if let Some(ori) = raw.orientation {
        let lbl = orientation_label(ori);
        if !lbl.is_empty() {
            result.summary.push(ExifEntry::new("Orientation", lbl));
        }
    }

    result
}

/// Extracts EXIF metadata from a JPEG byte stream (walks markers until SOS, parses APP1 `"Exif\0\0"`).
pub fn extract_jpeg_exif(jpeg_bytes: &[u8]) -> ExifData {
    let Some(loc) = find_jpeg_exif_app1(jpeg_bytes) else {
        return ExifData::default();
    };
    parse_exif_tiff(&jpeg_bytes[loc.payload_offset..loc.payload_offset + loc.payload_size])
}

/// Extracts raw TIFF EXIF payload (starting at `"II"`/`"MM"`) from JPEG bytes if present.
pub fn extract_jpeg_exif_raw(jpeg_bytes: &[u8]) -> Vec<u8> {
    let Some(loc) = find_jpeg_exif_app1(jpeg_bytes) else {
        return Vec::new();
    };
    if loc.payload_size <= 6 {
        return Vec::new();
    }
    jpeg_bytes[loc.payload_offset + 6..loc.payload_offset + loc.payload_size].to_vec()
}

/// Returns the byte offset in a JPEG where a new APP1 Exif segment should be inserted
/// (after SOI and any immediately-following JFIF APP0 segment to preserve JFIF 1.02 ordering).
pub fn jpeg_app1_insert_offset(jpeg_bytes: &[u8]) -> usize {
    if jpeg_bytes.len() < 2 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8 {
        return 0;
    }
    let mut pos = 2usize;
    if pos + 4 <= jpeg_bytes.len() && jpeg_bytes[pos] == 0xFF && jpeg_bytes[pos + 1] == 0xE0 {
        let seg_len = u16::from_be_bytes([jpeg_bytes[pos + 2], jpeg_bytes[pos + 3]]) as usize;
        if seg_len >= 2 && pos + 2 + seg_len <= jpeg_bytes.len() {
            pos += 2 + seg_len;
        }
    }
    pos
}

/// Builds a normalized copy of raw TIFF EXIF bytes with Orientation tag (`0x0112`) set to `1` (if present).
pub fn normalize_exif_orientation_to_1(tiff_bytes: &[u8]) -> Vec<u8> {
    let mut out = strip_exif_header(tiff_bytes).to_vec();
    if out.len() < 8 {
        return out;
    }
    let is_le = out[0] == b'I' && out[1] == b'I';
    let is_be = out[0] == b'M' && out[1] == b'M';
    if (!is_le && !is_be) || read_u16(&out, 2, is_le) != 42 {
        return out;
    }
    let ifd0_off = read_u32(&out, 4, is_le) as usize;
    if ifd0_off < 8 || ifd0_off + 2 > out.len() {
        return out;
    }
    let num_entries = read_u16(&out, ifd0_off, is_le);
    for i in 0..num_entries {
        let eoff = ifd0_off + 2 + usize::from(i) * 12;
        if eoff + 12 > out.len() {
            break;
        }
        if read_u16(&out, eoff, is_le) == TAG_ORIENTATION
            && read_u16(&out, eoff + 2, is_le) == TYPE_SHORT
            && read_u32(&out, eoff + 4, is_le) == 1
        {
            write_u16(&mut out[eoff + 8..], 1, is_le);
            break;
        }
    }
    out
}

/// Losslessly rotates a JPEG by updating ONLY its EXIF Orientation tag (`0x0112`) without re-encoding pixels.
/// - Case 1: Orientation tag already exists in APP1 -> patches 2 bytes in place (zero size change).
/// - Case 2: Valid APP1 exists without Orientation tag -> appends a word-aligned IFD0 at end of TIFF.
/// - Case 3: No valid EXIF APP1 present -> inserts minimal valid APP1 after SOI (and any JFIF APP0).
pub fn patch_jpeg_exif_orientation(jpeg_bytes: &[u8], steps_cw: i32) -> Result<Vec<u8>> {
    if jpeg_bytes.len() < 4 || jpeg_bytes[0] != 0xFF || jpeg_bytes[1] != 0xD8 {
        return Err(PixGlideError::Exif("Not a valid JPEG file.".into()));
    }

    let steps = steps_cw.rem_euclid(4);
    if steps == 0 {
        return Ok(jpeg_bytes.to_vec());
    }

    if let Some(app1) = find_jpeg_exif_app1(jpeg_bytes) {
        let tiff_start = app1.payload_offset + 6;
        let tiff_size = app1.payload_size - 6;
        if tiff_size >= 8 {
            let tiff = &jpeg_bytes[tiff_start..tiff_start + tiff_size];
            let is_le = tiff[0] == b'I' && tiff[1] == b'I';
            let is_be = tiff[0] == b'M' && tiff[1] == b'M';
            if (is_le || is_be) && read_u16(tiff, 2, is_le) == 42 {
                let ifd0_off = read_u32(tiff, 4, is_le) as usize;
                if ifd0_off >= 8 && ifd0_off + 2 <= tiff_size {
                    let num_entries = read_u16(tiff, ifd0_off, is_le);
                    // Case 1: Orientation tag already exists -> patch 2 bytes in place!
                    for i in 0..num_entries {
                        let entry_off = ifd0_off + 2 + usize::from(i) * 12;
                        if entry_off + 12 > tiff_size {
                            break;
                        }
                        let tag = read_u16(tiff, entry_off, is_le);
                        let typ = read_u16(tiff, entry_off + 2, is_le);
                        let count = read_u32(tiff, entry_off + 4, is_le);
                        if tag == TAG_ORIENTATION && typ == TYPE_SHORT && count == 1 {
                            let cur = read_u16(tiff, entry_off + 8, is_le);
                            let next = rotate_orientation_tag(cur, steps);
                            let mut out = jpeg_bytes.to_vec();
                            write_u16(&mut out[tiff_start + entry_off + 8..], next, is_le);
                            return Ok(out);
                        }
                    }

                    // Case 2: Valid APP1 exists without Orientation tag -> append word-aligned IFD0 at end of TIFF
                    let align_pad = tiff_size & 1;
                    let new_ifd0_off = tiff_size + align_pad;
                    let new_ifd0_size = 2 + (usize::from(num_entries) + 1) * 12 + 4;
                    let new_payload_size = app1.payload_size + align_pad + new_ifd0_size;
                    if ifd0_off + 2 + usize::from(num_entries) * 12 + 4 <= tiff_size {
                        if new_payload_size + 2 > 65535 {
                            return Err(PixGlideError::Exif(
                                "EXIF APP1 segment is too large to add Orientation tag without losing metadata."
                                    .into(),
                            ));
                        }

                        let mut entries: Vec<(u16, [u8; 12])> =
                            Vec::with_capacity(usize::from(num_entries) + 1);
                        for i in 0..num_entries {
                            let eoff = ifd0_off + 2 + usize::from(i) * 12;
                            let tag = read_u16(tiff, eoff, is_le);
                            let mut bytes12 = [0u8; 12];
                            bytes12.copy_from_slice(&tiff[eoff..eoff + 12]);
                            entries.push((tag, bytes12));
                        }

                        let mut orient_bytes = [0u8; 12];
                        write_u16(&mut orient_bytes[0..], TAG_ORIENTATION, is_le);
                        write_u16(&mut orient_bytes[2..], TYPE_SHORT, is_le);
                        write_u32(&mut orient_bytes[4..], 1, is_le);
                        write_u16(
                            &mut orient_bytes[8..],
                            rotate_orientation_tag(1, steps),
                            is_le,
                        );
                        entries.push((TAG_ORIENTATION, orient_bytes));
                        entries.sort_by_key(|(tag, _)| *tag);

                        let next_ifd_ptr =
                            read_u32(tiff, ifd0_off + 2 + usize::from(num_entries) * 12, is_le);

                        let mut new_tiff = tiff.to_vec();
                        new_tiff.resize(new_ifd0_off + new_ifd0_size, 0);
                        write_u32(&mut new_tiff[4..], new_ifd0_off as u32, is_le);
                        write_u16(&mut new_tiff[new_ifd0_off..], entries.len() as u16, is_le);
                        for (i, (_, eb)) in entries.iter().enumerate() {
                            let dst = new_ifd0_off + 2 + i * 12;
                            new_tiff[dst..dst + 12].copy_from_slice(eb);
                        }
                        write_u32(
                            &mut new_tiff[new_ifd0_off + 2 + entries.len() * 12..],
                            next_ifd_ptr,
                            is_le,
                        );

                        let mut out =
                            Vec::with_capacity(jpeg_bytes.len() + align_pad + new_ifd0_size);
                        out.extend_from_slice(&jpeg_bytes[..app1.marker_offset]);
                        out.push(0xFF);
                        out.push(0xE1);
                        let new_seg_len = (new_payload_size + 2) as u16;
                        out.extend_from_slice(&new_seg_len.to_be_bytes());
                        out.extend_from_slice(b"Exif\0\0");
                        out.extend_from_slice(&new_tiff);
                        let after_app1 = app1.payload_offset + app1.payload_size;
                        out.extend_from_slice(&jpeg_bytes[after_app1..]);
                        return Ok(out);
                    }
                }
            }
        }
    }

    // Case 3: No valid EXIF APP1 present -> insert clean minimal APP1 after SOI (and any JFIF APP0)
    let new_orient = rotate_orientation_tag(1, steps);
    let min_app1 = build_minimal_exif_app1(new_orient);
    let ins_off = jpeg_app1_insert_offset(jpeg_bytes);
    let mut out = Vec::with_capacity(jpeg_bytes.len() + min_app1.len());
    out.extend_from_slice(&jpeg_bytes[..ins_off]);
    out.extend_from_slice(&min_app1);
    out.extend_from_slice(&jpeg_bytes[ins_off..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_jpeg_no_exif() -> Vec<u8> {
        vec![
            0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xDE, 0xAD,
            0xBE, 0xEF, 0xFF, 0xD9,
        ]
    }

    fn make_tiff_exif_sample(little_endian: bool) -> Vec<u8> {
        let mut buf = vec![0u8; 256];
        let put16 = |b: &mut [u8], off: usize, v: u16| write_u16(&mut b[off..], v, little_endian);
        let put32 = |b: &mut [u8], off: usize, v: u32| write_u32(&mut b[off..], v, little_endian);

        buf[0] = if little_endian { b'I' } else { b'M' };
        buf[1] = if little_endian { b'I' } else { b'M' };
        put16(&mut buf, 2, 42);
        put32(&mut buf, 4, 8);

        // IFD0: 4 entries
        put16(&mut buf, 8, 4);
        put16(&mut buf, 10, 0x010F);
        put16(&mut buf, 12, 2);
        put32(&mut buf, 14, 6);
        put32(&mut buf, 18, 160);

        put16(&mut buf, 22, 0x0110);
        put16(&mut buf, 24, 2);
        put32(&mut buf, 26, 13);
        put32(&mut buf, 30, 168);

        put16(&mut buf, 34, 0x0112);
        put16(&mut buf, 36, 3);
        put32(&mut buf, 38, 1);
        put16(&mut buf, 42, 6);

        put16(&mut buf, 46, 0x8769);
        put16(&mut buf, 48, 4);
        put32(&mut buf, 50, 1);
        put32(&mut buf, 54, 70);

        // Exif Sub-IFD at 70: 5 entries
        put16(&mut buf, 70, 5);
        put16(&mut buf, 72, 0x829A);
        put16(&mut buf, 74, 5);
        put32(&mut buf, 76, 1);
        put32(&mut buf, 80, 184);

        put16(&mut buf, 84, 0x829D);
        put16(&mut buf, 86, 5);
        put32(&mut buf, 88, 1);
        put32(&mut buf, 92, 192);

        put16(&mut buf, 96, 0x8827);
        put16(&mut buf, 98, 3);
        put32(&mut buf, 100, 1);
        put16(&mut buf, 104, 400);

        put16(&mut buf, 108, 0x9003);
        put16(&mut buf, 110, 2);
        put32(&mut buf, 112, 20);
        put32(&mut buf, 116, 208);

        put16(&mut buf, 120, 0x920A);
        put16(&mut buf, 122, 5);
        put32(&mut buf, 124, 1);
        put32(&mut buf, 128, 200);

        buf[160..166].copy_from_slice(b"Canon\0");
        buf[168..181].copy_from_slice(b"Canon EOS R5\0");
        put32(&mut buf, 184, 1);
        put32(&mut buf, 188, 250);
        put32(&mut buf, 192, 28);
        put32(&mut buf, 196, 10);
        put32(&mut buf, 200, 50);
        put32(&mut buf, 204, 1);
        buf[208..228].copy_from_slice(b"2026:11:28 10:20:30\0");
        buf
    }

    #[test]
    fn orientation_cycles() {
        assert_eq!(rotate_orientation_tag(1, 1), 6);
        assert_eq!(rotate_orientation_tag(6, 1), 3);
        assert_eq!(rotate_orientation_tag(3, 1), 8);
        assert_eq!(rotate_orientation_tag(8, 1), 1);
        assert_eq!(rotate_orientation_tag(1, -1), 8);
        assert_eq!(rotate_orientation_tag(2, 1), 7);
        assert_eq!(rotate_orientation_tag(7, 1), 4);
        assert_eq!(rotate_orientation_tag(4, 1), 5);
        assert_eq!(rotate_orientation_tag(5, 1), 2);
    }

    #[test]
    fn parses_little_and_big_endian_tiff_exif() {
        for le in [true, false] {
            let tiff = make_tiff_exif_sample(le);
            let parsed = parse_exif_tiff(&tiff);
            assert_eq!(parsed.orientation, 6);
            let find_val = |k: &str| -> String {
                parsed
                    .summary
                    .iter()
                    .find(|e| e.key == k)
                    .map(|e| e.value.clone())
                    .unwrap_or_default()
            };
            assert_eq!(find_val("Camera"), "Canon EOS R5");
            assert_eq!(find_val("Date Taken"), "2026:11:28 10:20:30");
            assert_eq!(find_val("Exposure"), "1/250 s");
            assert_eq!(find_val("Aperture"), "f/2.8");
            assert_eq!(find_val("ISO"), "ISO 400");
            assert_eq!(find_val("Focal Length"), "50.0 mm");
            assert_eq!(find_val("Orientation"), "Rotated 90° CW");
        }
    }

    #[test]
    fn lossless_jpeg_patch_preserves_entropy_bytes() {
        let orig = make_synthetic_jpeg_no_exif();
        let rotated1 = patch_jpeg_exif_orientation(&orig, 1).expect("patch 1");
        assert_eq!(extract_jpeg_exif(&rotated1).orientation, 6);
        assert!(rotated1.len() > orig.len());
        assert_eq!(&orig[2..], &rotated1[rotated1.len() - (orig.len() - 2)..]);

        // Rotate again in-place on existing APP1 (must not grow size)
        let rotated2 = patch_jpeg_exif_orientation(&rotated1, 1).expect("patch 2");
        assert_eq!(rotated2.len(), rotated1.len());
        assert_eq!(extract_jpeg_exif(&rotated2).orientation, 3);
    }

    #[test]
    fn handles_corrupted_and_empty_inputs_safely() {
        assert_eq!(parse_exif_tiff(&[]).orientation, 1);
        let garbage = [0x01u8, 0x02, 0x03, 0xFF, 0xD8, 0xFF];
        assert!(patch_jpeg_exif_orientation(&garbage, 1).is_err());
    }

    #[test]
    fn inserts_app1_after_jfif_app0_and_handles_case2_and_normalize() {
        let jfif = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x02, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00,
            0x3F, 0x00, 0xAA, 0xBB, 0xFF, 0xD9,
        ];
        let out = patch_jpeg_exif_orientation(&jfif, 1).expect("patch jfif");
        assert_eq!(out[2], 0xFF);
        assert_eq!(out[3], 0xE0);
        assert_eq!(out[20], 0xFF);
        assert_eq!(out[21], 0xE1);
        assert_eq!(extract_jpeg_exif(&out).orientation, 6);

        // Big-endian TIFF normalization resets Orientation tag to 1
        let be_tiff = make_tiff_exif_sample(false);
        assert_eq!(parse_exif_tiff(&be_tiff).orientation, 6);
        let norm = normalize_exif_orientation_to_1(&be_tiff);
        assert_eq!(parse_exif_tiff(&norm).orientation, 1);

        // Case 2: APP1 Exif exists WITHOUT Orientation tag + odd TIFF size
        let mut odd_tiff = vec![0u8; 31];
        odd_tiff[0] = b'I';
        odd_tiff[1] = b'I';
        odd_tiff[2] = 42;
        odd_tiff[4] = 8;
        odd_tiff[8] = 1;
        odd_tiff[10] = 0x0F;
        odd_tiff[11] = 0x01;
        odd_tiff[12] = 2;
        odd_tiff[14] = 3;
        odd_tiff[18] = b'H';
        odd_tiff[19] = b'i';

        let mut jpeg_case2 = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let seg_len = (2 + 6 + odd_tiff.len()) as u16;
        jpeg_case2.extend_from_slice(&seg_len.to_be_bytes());
        jpeg_case2.extend_from_slice(b"Exif\0\0");
        jpeg_case2.extend_from_slice(&odd_tiff);
        jpeg_case2.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x01, 0x02, 0xFF, 0xD9]);

        let patched2 = patch_jpeg_exif_orientation(&jpeg_case2, 3).expect("patch case2");
        let ex2 = extract_jpeg_exif(&patched2);
        assert_eq!(ex2.orientation, 8);
        assert!(
            ex2.summary
                .iter()
                .any(|e| e.key == "Camera" && e.value == "Hi")
        );
    }
}
