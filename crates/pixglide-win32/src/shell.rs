use std::path::{Path, PathBuf};

use pixglide_core::{
    ImageBuffer, MAX_INPUT_FILE_BYTES, SUPPORTED_EXTENSIONS, decode_png_memory,
    flatten_alpha_white, is_supported_extension, normalize_ext_lower,
};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, GetDIBits, GetObjectW,
    HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    DragQueryFileW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    FOFX_RECYCLEONDELETE, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FileOpenDialog, FileOperation, FileSaveDialog, HDROP, IFileOpenDialog, IFileOperation,
    IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, SHOpenFolderAndSelectItems,
    SHParseDisplayName, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

use crate::utils::{
    dunce_canonicalize, get_user_home_dir, os_to_wide_null, to_wide_null, wide_slice_to_string,
};

struct ClipboardGuard;
impl ClipboardGuard {
    fn open(owner: HWND) -> Option<Self> {
        // SAFETY: Standard Win32 `OpenClipboard`; paired with `CloseClipboard` in `Drop`.
        unsafe { OpenClipboard(Some(owner)).ok().map(|()| Self) }
    }
}
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Matches successful `OpenClipboard`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct GlobalLockGuard {
    hmem: HGLOBAL,
    ptr: *mut std::ffi::c_void,
}
impl GlobalLockGuard {
    fn lock(hmem: HGLOBAL) -> Option<Self> {
        // SAFETY: Locks an `HGLOBAL` handle; paired with `GlobalUnlock` in `Drop`.
        let ptr = unsafe { GlobalLock(hmem) };
        if ptr.is_null() {
            None
        } else {
            Some(Self { hmem, ptr })
        }
    }
    fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.ptr
    }
}
impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        // SAFETY: Matches successful `GlobalLock`.
        unsafe {
            let _ = GlobalUnlock(self.hmem);
        }
    }
}

fn system_explorer_path() -> PathBuf {
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a writable UTF-16 buffer for `GetWindowsDirectoryW`.
    let len = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        PathBuf::from(wide_slice_to_string(&buf[..len])).join("explorer.exe")
    } else {
        PathBuf::from(r"C:\Windows\explorer.exe")
    }
}

struct ComStaGuard(bool);
impl ComStaGuard {
    fn init() -> Self {
        // SAFETY: Initializes STA COM if not already initialized on this thread.
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self(ok)
    }
}
impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Matches successful `CoInitializeEx` on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

struct SaveFilterDef {
    label: &'static str,
    spec: &'static str,
    default_ext: &'static str,
}

const SAVE_AS_FILTERS: [SaveFilterDef; 8] = [
    SaveFilterDef {
        label: "PNG Image (*.png)",
        spec: "*.png",
        default_ext: ".png",
    },
    SaveFilterDef {
        label: "JPEG Image (*.jpg *.jpeg)",
        spec: "*.jpg;*.jpeg",
        default_ext: ".jpg",
    },
    SaveFilterDef {
        label: "WebP Image (*.webp)",
        spec: "*.webp",
        default_ext: ".webp",
    },
    SaveFilterDef {
        label: "BMP Image (*.bmp)",
        spec: "*.bmp",
        default_ext: ".bmp",
    },
    SaveFilterDef {
        label: "TIFF Image (*.tif *.tiff)",
        spec: "*.tif;*.tiff",
        default_ext: ".tif",
    },
    SaveFilterDef {
        label: "GIF Image (*.gif)",
        spec: "*.gif",
        default_ext: ".gif",
    },
    SaveFilterDef {
        label: "ICO Icon (*.ico)",
        spec: "*.ico",
        default_ext: ".ico",
    },
    SaveFilterDef {
        label: "All Files (*.*)",
        spec: "*.*",
        default_ext: ".png",
    },
];

/// Result of reading either a local image file path or bitmap pixels from the Windows clipboard.
#[derive(Debug, Clone, Default)]
pub struct ClipboardReadResult {
    pub file_path: Option<PathBuf>,
    pub image: Option<ImageBuffer>,
}

/// Moves `path` to the Windows Recycle Bin strictly via `IFileOperation` + `FOFX_RECYCLEONDELETE`
/// so files that cannot enter the Recycle Bin fail safely instead of permanent deletion.
pub fn move_to_recycle_bin(path: &Path) -> bool {
    let _com = ComStaGuard::init();
    let canon = dunce_canonicalize(path);
    let wpath = os_to_wide_null(&canon);

    // SAFETY: Standard Shell COM `IFileOperation` recycle-bin delete.
    unsafe {
        let Ok(op): windows::core::Result<IFileOperation> =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
        else {
            return false;
        };
        let flags =
            FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOFX_RECYCLEONDELETE;
        if op.SetOperationFlags(flags).is_err() {
            return false;
        }
        let Ok(item): windows::core::Result<IShellItem> =
            SHCreateItemFromParsingName(PCWSTR(wpath.as_ptr()), None)
        else {
            return false;
        };
        if op.DeleteItem(&item, None).is_err() {
            return false;
        }
        if op.PerformOperations().is_err() {
            return false;
        }
        if op.GetAnyOperationsAborted().is_ok_and(|b| b.as_bool()) {
            return false;
        }
    }

    !path.exists()
}

/// Opens Windows Explorer and highlights `path`.
pub fn show_in_explorer(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let _com = ComStaGuard::init();
    let canon = dunce_canonicalize(path);
    let wpath = os_to_wide_null(&canon);

    // SAFETY: Parses PIDL and opens Explorer folder selection, freeing PIDL with `CoTaskMemFree`.
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wpath.as_ptr()), None, &mut pidl, 0, None).is_ok()
            && !pidl.is_null()
        {
            let hr = SHOpenFolderAndSelectItems(pidl, None, 0);
            CoTaskMemFree(Some(pidl.cast()));
            if hr.is_ok() {
                return true;
            }
        }

        let verb = to_wide_null("open");
        let explorer_exe = system_explorer_path();
        let exe = os_to_wide_null(&explorer_exe);
        let canon_str = canon.to_string_lossy();
        let safe_arg = if canon_str.len() > 3 && canon_str.ends_with('\\') {
            canon_str.trim_end_matches('\\')
        } else {
            canon_str.as_ref()
        };
        let args = to_wide_null(&format!("/select,\"{safe_arg}\""));
        let res = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        (res.0 as isize) > 32
    }
}

/// Shows the modern Windows `IFileOpenDialog` filtered to all 15 supported image extensions.
pub fn open_image_file_dialog(owner: HWND, start_dir: &str) -> Option<PathBuf> {
    let _com = ComStaGuard::init();
    let patterns: String = SUPPORTED_EXTENSIONS
        .iter()
        .map(|ext| format!("*{ext}"))
        .collect::<Vec<_>>()
        .join(";");

    let w_title = to_wide_null("Open Image");
    let w_label1 = to_wide_null("Image Files");
    let w_spec1 = to_wide_null(&patterns);
    let w_label2 = to_wide_null("All Files (*.*)");
    let w_spec2 = to_wide_null("*.*");

    let filters = [
        COMDLG_FILTERSPEC {
            pszName: PCWSTR(w_label1.as_ptr()),
            pszSpec: PCWSTR(w_spec1.as_ptr()),
        },
        COMDLG_FILTERSPEC {
            pszName: PCWSTR(w_label2.as_ptr()),
            pszSpec: PCWSTR(w_spec2.as_ptr()),
        },
    ];

    let dir_str = if start_dir.is_empty() {
        get_user_home_dir().to_string_lossy().into_owned()
    } else {
        start_dir.to_string()
    };
    let w_dir = to_wide_null(&dir_str);

    // SAFETY: Standard Windows Common Item Dialog (`IFileOpenDialog`).
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(opts) = dlg.GetOptions() {
            let _ = dlg.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        }
        let _ = dlg.SetTitle(PCWSTR(w_title.as_ptr()));
        let _ = dlg.SetFileTypes(&filters);
        let _ = dlg.SetFileTypeIndex(1);

        if let Ok(folder) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w_dir.as_ptr()), None)
        {
            let _ = dlg.SetFolder(&folder);
        }

        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let raw_path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_res = raw_path.to_string();
        CoTaskMemFree(Some(raw_path.0.cast()));
        let path_str = path_res.ok()?;
        Some(PathBuf::from(path_str))
    }
}

/// Shows the modern Windows `IFileSaveDialog` with the 8 Save As format filters.
pub fn save_image_file_dialog(owner: HWND, current_path: Option<&Path>) -> Option<PathBuf> {
    let _com = ComStaGuard::init();

    let w_labels: Vec<Vec<u16>> = SAVE_AS_FILTERS
        .iter()
        .map(|f| to_wide_null(f.label))
        .collect();
    let w_specs: Vec<Vec<u16>> = SAVE_AS_FILTERS
        .iter()
        .map(|f| to_wide_null(f.spec))
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = w_labels
        .iter()
        .zip(w_specs.iter())
        .map(|(l, s)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(l.as_ptr()),
            pszSpec: PCWSTR(s.as_ptr()),
        })
        .collect();

    let mut selected_idx = 1u32;
    let mut default_ext = ".png".to_string();
    let mut default_name = "image.png".to_string();
    let mut default_dir = get_user_home_dir().to_string_lossy().into_owned();

    if let Some(cur) = current_path
        && !cur.as_os_str().is_empty()
    {
        if let Some(parent) = cur.parent().filter(|p| !p.as_os_str().is_empty()) {
            default_dir = parent.to_string_lossy().into_owned();
        }
        let ext = cur
            .extension()
            .map(|e| normalize_ext_lower(&e.to_string_lossy()))
            .unwrap_or_default();
        for (i, f) in SAVE_AS_FILTERS[..SAVE_AS_FILTERS.len() - 1]
            .iter()
            .enumerate()
        {
            if ext == f.default_ext
                || ((ext == ".jpeg" || ext == ".jfif") && f.default_ext == ".jpg")
                || (ext == ".tiff" && f.default_ext == ".tif")
            {
                selected_idx = (i + 1) as u32;
                default_ext = if ext == ".jfif" {
                    ".jpg".into()
                } else {
                    ext.clone()
                };
                break;
            }
        }
        let stem = cur
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".into());
        default_name = format!("{stem}{default_ext}");
    }

    let w_title = to_wide_null("Save Image As");
    let w_def_ext = to_wide_null(default_ext.trim_start_matches('.'));
    let w_def_name = to_wide_null(&default_name);
    let w_def_dir = to_wide_null(&default_dir);

    // SAFETY: Standard Windows Common Item Dialog (`IFileSaveDialog`).
    unsafe {
        let dlg: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        if let Ok(opts) = dlg.GetOptions() {
            let _ = dlg.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        }
        let _ = dlg.SetTitle(PCWSTR(w_title.as_ptr()));
        let _ = dlg.SetFileTypes(&specs);
        let _ = dlg.SetFileTypeIndex(selected_idx);
        let _ = dlg.SetDefaultExtension(PCWSTR(w_def_ext.as_ptr()));
        let _ = dlg.SetFileName(PCWSTR(w_def_name.as_ptr()));

        if !default_dir.is_empty()
            && let Ok(folder) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w_def_dir.as_ptr()), None)
        {
            let _ = dlg.SetFolder(&folder);
        }

        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let raw_path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_res = raw_path.to_string();
        CoTaskMemFree(Some(raw_path.0.cast()));
        let path_str = path_res.ok()?;

        let mut dest = PathBuf::from(path_str);
        if dest.extension().is_none() {
            let chosen = dlg.GetFileTypeIndex().unwrap_or(1) as usize;
            let idx = if (1..=SAVE_AS_FILTERS.len()).contains(&chosen) {
                chosen - 1
            } else {
                0
            };
            dest.set_extension(SAVE_AS_FILTERS[idx].default_ext.trim_start_matches('.'));
        }
        Some(dest)
    }
}

/// Copies UTF-8 text to the Windows clipboard as `CF_UNICODETEXT`.
pub fn copy_text_to_clipboard(owner: HWND, text: &str) -> bool {
    let wide = to_wide_null(text);
    let bytes = wide.len() * std::mem::size_of::<u16>();

    let Some(_clip) = ClipboardGuard::open(owner) else {
        return false;
    };
    // SAFETY: Standard Win32 clipboard ownership protocol; RAII guards ensure unlock/close on unwind.
    unsafe {
        let _ = EmptyClipboard();
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            return false;
        };
        {
            let Some(lock) = GlobalLockGuard::lock(hmem) else {
                let _ = GlobalFree(Some(hmem));
                return false;
            };
            std::ptr::copy_nonoverlapping(
                wide.as_ptr().cast::<u8>(),
                lock.as_ptr().cast::<u8>(),
                bytes,
            );
        }

        let ok = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(hmem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        ok
    }
}

/// Reads UTF-8 text from the Windows clipboard (`CF_UNICODETEXT`) if available.
pub fn read_text_from_clipboard(owner: HWND) -> Option<String> {
    let _clip = ClipboardGuard::open(owner)?;
    // SAFETY: Standard Win32 clipboard read; handle belongs to the clipboard and is unlocked/closed by RAII guards.
    unsafe {
        if let Ok(h) = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            && !h.0.is_null()
        {
            let hmem = HGLOBAL(h.0);
            let sz = GlobalSize(hmem);
            if let Some(lock) = GlobalLockGuard::lock(hmem)
                && sz >= 2
            {
                let slice = std::slice::from_raw_parts(lock.as_ptr().cast::<u16>(), sz / 2);
                return Some(wide_slice_to_string(slice));
            }
        }
        None
    }
}

/// Copies a `PBGRA8888` `ImageBuffer` to the Windows clipboard as a 32-bit bottom-up `CF_DIB`
/// (flattening premultiplied alpha onto `#FFFFFF` for broad compatibility with Paint/Word/Discord).
pub fn copy_image_to_clipboard(owner: HWND, img: &ImageBuffer) -> bool {
    if img.is_empty() {
        return false;
    }

    let flat_owned = if img.has_alpha {
        match flatten_alpha_white(img) {
            Some(f) => Some(f),
            None => return false,
        }
    } else {
        None
    };
    let flat = flat_owned.as_ref().unwrap_or(img);

    if flat.width == 0
        || flat.height == 0
        || flat.width > i32::MAX as u32
        || flat.height > i32::MAX as u32
    {
        return false;
    }

    let bih_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let Some(row_bytes) = (flat.width as usize).checked_mul(4) else {
        return false;
    };
    let h = flat.height as usize;
    let Some(pixel_bytes) = row_bytes.checked_mul(h) else {
        return false;
    };
    let Some(src_min_bytes) = flat.stride.checked_mul(h) else {
        return false;
    };
    if pixel_bytes > u32::MAX as usize
        || flat.stride < row_bytes
        || flat.pixels.len() < src_min_bytes
    {
        return false;
    }
    let Some(total_bytes) = bih_size.checked_add(pixel_bytes) else {
        return false;
    };

    let Some(_clip) = ClipboardGuard::open(owner) else {
        return false;
    };

    // SAFETY: Standard Win32 `CF_DIB` clipboard allocation & bounds-checked bottom-up scanline copy.
    unsafe {
        let _ = EmptyClipboard();

        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total_bytes) else {
            return false;
        };
        {
            let Some(lock) = GlobalLockGuard::lock(hmem) else {
                let _ = GlobalFree(Some(hmem));
                return false;
            };
            let dst = lock.as_ptr().cast::<u8>();

            let bih = BITMAPINFOHEADER {
                biSize: bih_size as u32,
                biWidth: flat.width as i32,
                biHeight: flat.height as i32, // positive = bottom-up DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: pixel_bytes as u32,
                ..Default::default()
            };
            std::ptr::copy_nonoverlapping(
                (&bih as *const BITMAPINFOHEADER).cast::<u8>(),
                dst,
                bih_size,
            );

            let px_dst = dst.add(bih_size);
            for y in 0..h {
                let src_y = h - 1 - y;
                let row_start = src_y * flat.stride;
                let srow = &flat.pixels[row_start..row_start + row_bytes];
                std::ptr::copy_nonoverlapping(srow.as_ptr(), px_dst.add(y * row_bytes), row_bytes);
            }
        }

        let ok = SetClipboardData(u32::from(CF_DIB.0), Some(HANDLE(hmem.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        ok
    }
}

/// Reads an image file path (`CF_HDROP`) or bitmap (`"PNG"` format -> `CF_BITMAP`) from the clipboard.
pub fn read_clipboard_image_or_file(owner: HWND) -> ClipboardReadResult {
    let mut res = ClipboardReadResult::default();

    // 1. Collect CF_HDROP candidate paths & optional PNG bytes while holding clipboard briefly,
    //    then release the clipboard BEFORE performing filesystem `is_file()` checks or PNG decoding.
    let mut hdrop_candidates: Vec<PathBuf> = Vec::new();
    let mut png_bytes_copy: Option<Vec<u8>> = None;
    {
        let Some(_clip) = ClipboardGuard::open(owner) else {
            return res;
        };
        // SAFETY: Standard Win32 clipboard reads bounded by `ClipboardGuard` and `GlobalLockGuard`.
        unsafe {
            if IsClipboardFormatAvailable(u32::from(CF_HDROP.0)).is_ok()
                && let Ok(hdrop_raw) = GetClipboardData(u32::from(CF_HDROP.0))
                && !hdrop_raw.0.is_null()
            {
                let drop = HDROP(hdrop_raw.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                for i in 0..count {
                    let len = DragQueryFileW(drop, i, None);
                    let Some(alloc_len) = (len as usize).checked_add(1) else {
                        continue;
                    };
                    if len == 0 || alloc_len > 65_536 {
                        continue;
                    }
                    let mut buf = vec![0u16; alloc_len];
                    let written = DragQueryFileW(drop, i, Some(&mut buf)).min(len) as usize;
                    let p = PathBuf::from(wide_slice_to_string(&buf[..written]));
                    let ext = p
                        .extension()
                        .map(|e| e.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if is_supported_extension(&ext) {
                        hdrop_candidates.push(p);
                    }
                }
            }

            if hdrop_candidates.is_empty() {
                let png_fmt_name = to_wide_null("PNG");
                let cf_png = RegisterClipboardFormatW(PCWSTR(png_fmt_name.as_ptr()));
                if cf_png != 0
                    && IsClipboardFormatAvailable(cf_png).is_ok()
                    && let Ok(hpng) = GetClipboardData(cf_png)
                    && !hpng.0.is_null()
                {
                    let hmem = HGLOBAL(hpng.0);
                    let sz = GlobalSize(hmem);
                    if sz > 8
                        && (sz as u64) <= MAX_INPUT_FILE_BYTES
                        && let Some(lock) = GlobalLockGuard::lock(hmem)
                    {
                        let bytes = std::slice::from_raw_parts(lock.as_ptr().cast::<u8>(), sz);
                        png_bytes_copy = Some(bytes.to_vec());
                    }
                }
            }
        }
    }

    for p in hdrop_candidates {
        if p.is_file() {
            res.file_path = Some(p);
            return res;
        }
    }

    if let Some(png_bytes) = png_bytes_copy
        && let Ok(dec) = decode_png_memory(&png_bytes, false)
        && !dec.image.is_empty()
    {
        res.image = Some(dec.image);
        return res;
    }

    // 3. Fall back to CF_BITMAP (force opaque alpha = 255 to avoid GDI garbage alpha)
    let Some(_clip) = ClipboardGuard::open(owner) else {
        return res;
    };
    // SAFETY: Standard Win32 `CF_BITMAP` -> `GetDIBits` read inside `ClipboardGuard`.
    unsafe {
        if let Ok(hbmp_raw) = GetClipboardData(u32::from(CF_BITMAP.0))
            && !hbmp_raw.0.is_null()
        {
            let mut bm = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(hbmp_raw.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            );
            if got > 0
                && bm.bmWidth > 0
                && bm.bmHeight > 0
                && let Some(mut img) =
                    ImageBuffer::allocate(bm.bmWidth as u32, bm.bmHeight as u32, false)
            {
                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: bm.bmWidth,
                        biHeight: -bm.bmHeight, // top-down
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };

                let hdc = GetDC(None);
                if !hdc.0.is_null() {
                    let lines = GetDIBits(
                        hdc,
                        HBITMAP(hbmp_raw.0),
                        0,
                        bm.bmHeight as u32,
                        Some(img.pixels.as_mut_ptr().cast()),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    );
                    let _ = ReleaseDC(None, hdc);
                    if lines == bm.bmHeight {
                        for px in img.pixels.as_chunks_mut::<4>().0 {
                            px[3] = 255;
                        }
                        img.has_alpha = false;
                        res.image = Some(img);
                    }
                }
            }
        }
    }

    res
}
