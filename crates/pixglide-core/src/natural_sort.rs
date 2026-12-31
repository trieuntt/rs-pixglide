use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use crate::types::is_supported_extension;

/// Windows Explorer-identical natural filename comparison using `StrCmpLogicalW`.
pub fn natural_compare(a: &str, b: &str) -> Ordering {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::StrCmpLogicalW;
        use windows::core::PCWSTR;

        let wa: Vec<u16> = a.encode_utf16().chain(std::iter::once(0)).collect();
        let wb: Vec<u16> = b.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: Both `wa` and `wb` are valid null-terminated UTF-16 buffers that outlive the call.
        let cmp = unsafe { StrCmpLogicalW(PCWSTR(wa.as_ptr()), PCWSTR(wb.as_ptr())) };
        cmp.cmp(&0)
    }

    #[cfg(not(windows))]
    {
        natural_compare_fallback(a, b)
    }
}

#[cfg(not(windows))]
fn natural_compare_fallback(a: &str, b: &str) -> Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();
    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), Some(_)) => {
                let ca = ia.next().unwrap_or_default().to_ascii_lowercase();
                let cb = ib.next().unwrap_or_default().to_ascii_lowercase();
                let ord = ca.cmp(&cb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Non-recursively scans `directory` for the 15 supported image formats, sorted naturally by filename
/// using Windows Explorer collation (`StrCmpLogicalW`).
pub fn scan_directory(directory: &Path) -> Vec<PathBuf> {
    if directory.as_os_str().is_empty() {
        return Vec::new();
    }

    let entries = match std::fs::read_dir(directory) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::StrCmpLogicalW;
        use windows::core::PCWSTR;

        let mut items: Vec<(OsString, Vec<u16>)> = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                continue;
            }
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();
            let Some(dot_idx) = name_str.rfind('.') else {
                continue;
            };
            if is_supported_extension(&name_str[dot_idx..]) {
                let wide: Vec<u16> = file_name.encode_wide().chain(std::iter::once(0)).collect();
                items.push((file_name, wide));
            }
        }

        items.sort_by(|a, b| {
            // SAFETY: Pre-encoded null-terminated UTF-16 buffers live for the duration of the sort.
            let cmp = unsafe { StrCmpLogicalW(PCWSTR(a.1.as_ptr()), PCWSTR(b.1.as_ptr())) };
            cmp.cmp(&0)
        });
        items
            .into_iter()
            .map(|(name, _)| directory.join(name))
            .collect()
    }

    #[cfg(not(windows))]
    {
        let mut names: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                continue;
            }
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();
            let Some(dot_idx) = name_str.rfind('.') else {
                continue;
            };
            if is_supported_extension(&name_str[dot_idx..]) {
                names.push(name_str.into_owned());
            }
        }

        names.sort_by(|a, b| natural_compare(a, b));
        names.into_iter().map(|name| directory.join(name)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn natural_sort_matches_windows_explorer() {
        let tmp = std::env::temp_dir().join("pixglide_rs_nat_sort_test_ảnh");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create temp dir");

        for name in [
            "img10.jpg",
            "img2.jpg",
            "img1.PNG",
            "notes.txt",
            "ảnh2.heic",
            "ảnh10.heic",
        ] {
            fs::write(tmp.join(name), b"x").expect("write test file");
        }

        let files = scan_directory(&tmp);
        assert_eq!(files.len(), 5);
        // StrCmpLogicalW collates base letter 'ả' ('a') before 'i', and 2 before 10.
        let names: Vec<String> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "ảnh2.heic",
                "ảnh10.heic",
                "img1.PNG",
                "img2.jpg",
                "img10.jpg"
            ]
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
