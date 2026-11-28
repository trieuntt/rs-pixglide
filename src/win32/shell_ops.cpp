#include "win32/shell_ops.hpp"
#include "win32/win_utils.hpp"
#include "core/codec_wic.hpp"
#include "core/image_ops.hpp"

#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <wrl/client.h>

#include <array>
#include <cstring>

using Microsoft::WRL::ComPtr;

namespace viewra::win32 {
namespace {

struct SaveFilterDef {
    const wchar_t* label;
    const wchar_t* spec;
    const wchar_t* default_ext;
};

constexpr std::array<SaveFilterDef, 8> kSaveAsFilters = {{
    {L"PNG Image (*.png)", L"*.png", L".png"},
    {L"JPEG Image (*.jpg *.jpeg)", L"*.jpg;*.jpeg", L".jpg"},
    {L"WebP Image (*.webp)", L"*.webp", L".webp"},
    {L"BMP Image (*.bmp)", L"*.bmp", L".bmp"},
    {L"TIFF Image (*.tif *.tiff)", L"*.tif;*.tiff", L".tif"},
    {L"GIF Image (*.gif)", L"*.gif", L".gif"},
    {L"ICO Icon (*.ico)", L"*.ico", L".ico"},
    {L"All Files (*.*)", L"*.*", L".png"},
}};

} // namespace

bool move_to_recycle_bin(const std::filesystem::path& path) {
    // Strictly use IFileOperation + FOFX_RECYCLEONDELETE so files that cannot enter the
    // Recycle Bin (USB drives, network shares, over-quota files) fail safely instead of
    // being silently permanently deleted.
    ComPtr<IFileOperation> op;
    if (FAILED(::CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&op)))) {
        return false;
    }
    op->SetOperationFlags(FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOFX_RECYCLEONDELETE);
    ComPtr<IShellItem> item;
    if (FAILED(::SHCreateItemFromParsingName(path.c_str(), nullptr, IID_PPV_ARGS(&item)))) {
        return false;
    }
    if (FAILED(op->DeleteItem(item.Get(), nullptr))) return false;
    if (FAILED(op->PerformOperations())) return false;
    BOOL aborted = FALSE;
    op->GetAnyOperationsAborted(&aborted);
    if (aborted) return false;
    std::error_code ec;
    return !std::filesystem::exists(path, ec);
}

bool show_in_explorer(const std::filesystem::path& path) {
    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) return false;

    PIDLIST_ABSOLUTE pidl = nullptr;
    if (SUCCEEDED(::SHParseDisplayName(path.c_str(), nullptr, &pidl, 0, nullptr)) && pidl) {
        HRESULT hr = ::SHOpenFolderAndSelectItems(pidl, 0, nullptr, 0);
        ::CoTaskMemFree(pidl);
        if (SUCCEEDED(hr)) return true;
    }

    std::wstring args = L"/select,\"" + path.wstring() + L"\"";
    auto res = reinterpret_cast<INT_PTR>(::ShellExecuteW(nullptr, L"open", L"explorer.exe", args.c_str(), nullptr, SW_SHOWNORMAL));
    return res > 32;
}

std::optional<std::filesystem::path> open_image_file_dialog(HWND owner, const std::wstring& start_dir) {
    ComPtr<IFileOpenDialog> dlg;
    if (FAILED(::CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&dlg)))) {
        return std::nullopt;
    }

    DWORD opts = 0;
    if (SUCCEEDED(dlg->GetOptions(&opts))) {
        dlg->SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
    }
    dlg->SetTitle(L"Open Image");

    std::wstring patterns;
    for (size_t i = 0; i < kSupportedExtensions.size(); ++i) {
        if (i > 0) patterns += L";";
        patterns += L"*";
        patterns += kSupportedExtensions[i];
    }
    COMDLG_FILTERSPEC filters[2] = {
        {L"Image Files", patterns.c_str()},
        {L"All Files (*.*)", L"*.*"},
    };
    dlg->SetFileTypes(2, filters);
    dlg->SetFileTypeIndex(1);

    std::wstring dir = start_dir.empty() ? get_user_home_dir().wstring() : start_dir;
    ComPtr<IShellItem> folder;
    if (SUCCEEDED(::SHCreateItemFromParsingName(dir.c_str(), nullptr, IID_PPV_ARGS(&folder)))) {
        dlg->SetFolder(folder.Get());
    }

    if (FAILED(dlg->Show(owner))) return std::nullopt;

    ComPtr<IShellItem> item;
    if (FAILED(dlg->GetResult(&item))) return std::nullopt;
    PWSTR raw_path = nullptr;
    if (FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &raw_path)) || !raw_path) return std::nullopt;
    std::filesystem::path res(raw_path);
    ::CoTaskMemFree(raw_path);
    return res;
}

std::optional<std::filesystem::path> save_image_file_dialog(HWND owner, const std::filesystem::path* current_path) {
    ComPtr<IFileSaveDialog> dlg;
    if (FAILED(::CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&dlg)))) {
        return std::nullopt;
    }

    DWORD opts = 0;
    if (SUCCEEDED(dlg->GetOptions(&opts))) {
        dlg->SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
    }
    dlg->SetTitle(L"Save Image As");

    COMDLG_FILTERSPEC specs[kSaveAsFilters.size()];
    for (size_t i = 0; i < kSaveAsFilters.size(); ++i) {
        specs[i] = {kSaveAsFilters[i].label, kSaveAsFilters[i].spec};
    }
    dlg->SetFileTypes(static_cast<UINT>(kSaveAsFilters.size()), specs);

    UINT selected_idx = 1;
    std::wstring default_ext = L".png";
    std::wstring default_name = L"image.png";
    std::wstring default_dir = get_user_home_dir().wstring();

    if (current_path && !current_path->empty()) {
        default_dir = current_path->parent_path().wstring();
        std::wstring ext = to_lower_ascii(current_path->extension().wstring());
        for (size_t i = 0; i < kSaveAsFilters.size() - 1; ++i) {
            if (ext == kSaveAsFilters[i].default_ext ||
                ((ext == L".jpeg" || ext == L".jfif") && std::wstring_view(kSaveAsFilters[i].default_ext) == L".jpg") ||
                (ext == L".tiff" && std::wstring_view(kSaveAsFilters[i].default_ext) == L".tif")) {
                selected_idx = static_cast<UINT>(i + 1);
                default_ext = (ext == L".jfif") ? L".jpg" : ext;
                break;
            }
        }
        default_name = current_path->stem().wstring() + default_ext;
    }

    dlg->SetFileTypeIndex(selected_idx);
    dlg->SetDefaultExtension(default_ext.size() > 1 ? default_ext.c_str() + 1 : L"png");
    dlg->SetFileName(default_name.c_str());

    ComPtr<IShellItem> folder;
    if (!default_dir.empty() && SUCCEEDED(::SHCreateItemFromParsingName(default_dir.c_str(), nullptr, IID_PPV_ARGS(&folder)))) {
        dlg->SetFolder(folder.Get());
    }

    if (FAILED(dlg->Show(owner))) return std::nullopt;

    ComPtr<IShellItem> item;
    if (FAILED(dlg->GetResult(&item))) return std::nullopt;
    PWSTR raw_path = nullptr;
    if (FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &raw_path)) || !raw_path) return std::nullopt;
    std::filesystem::path dest(raw_path);
    ::CoTaskMemFree(raw_path);

    if (!dest.has_extension()) {
        UINT chosen_idx = 1;
        dlg->GetFileTypeIndex(&chosen_idx);
        const size_t idx = (chosen_idx >= 1 && chosen_idx <= kSaveAsFilters.size()) ? (chosen_idx - 1) : 0;
        dest.replace_extension(kSaveAsFilters[idx].default_ext);
    }
    return dest;
}

bool copy_text_to_clipboard(HWND owner, std::wstring_view text) {
    if (!::OpenClipboard(owner)) return false;
    ::EmptyClipboard();
    const size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL hMem = ::GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!hMem) {
        ::CloseClipboard();
        return false;
    }
    void* dst = ::GlobalLock(hMem);
    if (!dst) {
        ::GlobalFree(hMem);
        ::CloseClipboard();
        return false;
    }
    std::memcpy(dst, text.data(), text.size() * sizeof(wchar_t));
    static_cast<wchar_t*>(dst)[text.size()] = L'\0';
    ::GlobalUnlock(hMem);

    bool ok = ::SetClipboardData(CF_UNICODETEXT, hMem) != nullptr;
    if (!ok) ::GlobalFree(hMem);
    ::CloseClipboard();
    return ok;
}

bool copy_image_to_clipboard(HWND owner, const ImageBuffer& img) {
    if (img.empty()) return false;
    if (!::OpenClipboard(owner)) return false;
    ::EmptyClipboard();

    // Flatten onto white for broad CF_DIB compatibility (Paint, Discord, Word, etc.)
    ImageBuffer flat_owned;
    const ImageBuffer* flat_ptr = &img;
    if (img.has_alpha) {
        flat_owned = flatten_alpha_white(img);
        if (flat_owned.empty()) {
            ::CloseClipboard();
            return false;
        }
        flat_ptr = &flat_owned;
    }
    const ImageBuffer& flat = *flat_ptr;

    const size_t pixel_bytes = static_cast<size_t>(flat.width) * static_cast<size_t>(flat.height) * 4;
    HGLOBAL hDib = ::GlobalAlloc(GMEM_MOVEABLE, sizeof(BITMAPINFOHEADER) + pixel_bytes);
    if (!hDib) {
        ::CloseClipboard();
        return false;
    }

    auto* dst = static_cast<uint8_t*>(::GlobalLock(hDib));
    if (!dst) {
        ::GlobalFree(hDib);
        ::CloseClipboard();
        return false;
    }

    BITMAPINFOHEADER bih{};
    bih.biSize = sizeof(BITMAPINFOHEADER);
    bih.biWidth = flat.width;
    bih.biHeight = flat.height; // positive = bottom-up DIB
    bih.biPlanes = 1;
    bih.biBitCount = 32;
    bih.biCompression = BI_RGB;
    bih.biSizeImage = static_cast<DWORD>(pixel_bytes);
    std::memcpy(dst, &bih, sizeof(bih));

    uint8_t* px_dst = dst + sizeof(bih);
    for (int y = 0; y < flat.height; ++y) {
        const uint8_t* srow = flat.pixels.data() + static_cast<size_t>(flat.height - 1 - y) * flat.stride;
        std::memcpy(px_dst + static_cast<size_t>(y) * flat.stride, srow, static_cast<size_t>(flat.stride));
    }
    ::GlobalUnlock(hDib);

    bool ok = ::SetClipboardData(CF_DIB, hDib) != nullptr;
    if (!ok) ::GlobalFree(hDib);
    ::CloseClipboard();
    return ok;
}

ClipboardReadResult read_clipboard_image_or_file(HWND owner) {
    ClipboardReadResult res;
    if (!::OpenClipboard(owner)) return res;

    // 1. Prefer CF_HDROP local image file path
    if (::IsClipboardFormatAvailable(CF_HDROP)) {
        HANDLE hDrop = ::GetClipboardData(CF_HDROP);
        if (hDrop) {
            auto drop = reinterpret_cast<HDROP>(hDrop);
            UINT count = ::DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
            for (UINT i = 0; i < count; ++i) {
                UINT len = ::DragQueryFileW(drop, i, nullptr, 0);
                if (len == 0) continue;
                std::wstring buf(len + 1, L'\0');
                ::DragQueryFileW(drop, i, buf.data(), len + 1);
                buf.resize(len);
                std::filesystem::path p(buf);
                std::error_code ec;
                if (is_supported_extension(p.extension().wstring()) && std::filesystem::is_regular_file(p, ec)) {
                    res.file_path = std::move(p);
                    ::CloseClipboard();
                    return res;
                }
            }
        }
    }

    // 2. Prefer registered "PNG" clipboard format (preserves exact alpha from browsers, Figma, Photoshop)
    static const UINT cf_png = ::RegisterClipboardFormatW(L"PNG");
    if (cf_png != 0 && ::IsClipboardFormatAvailable(cf_png)) {
        HANDLE hPng = ::GetClipboardData(cf_png);
        if (hPng) {
            const SIZE_T sz = ::GlobalSize(hPng);
            const void* ptr = ::GlobalLock(hPng);
            if (ptr && sz > 8) {
                auto dec = decode_wic_memory(
                    std::span<const uint8_t>(static_cast<const uint8_t*>(ptr), sz), L".png");
                ::GlobalUnlock(hPng);
                if (dec.error.empty() && !dec.image.empty()) {
                    res.image = std::move(dec.image);
                    ::CloseClipboard();
                    return res;
                }
            } else if (ptr) {
                ::GlobalUnlock(hPng);
            }
        }
    }

    // 3. Fall back to CF_BITMAP (always force opaque alpha = 255 to avoid GDI garbage alpha corruption)
    HANDLE hBmp = ::GetClipboardData(CF_BITMAP);
    if (hBmp) {
        BITMAP bm{};
        if (::GetObjectW(hBmp, sizeof(bm), &bm) && bm.bmWidth > 0 && bm.bmHeight > 0) {
            ImageBuffer img = ImageBuffer::allocate(bm.bmWidth, bm.bmHeight, false);
            if (!img.empty()) {
                BITMAPINFO bmi{};
                bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                bmi.bmiHeader.biWidth = bm.bmWidth;
                bmi.bmiHeader.biHeight = -bm.bmHeight; // top-down
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;

                HDC hdc = ::GetDC(nullptr);
                int lines = ::GetDIBits(hdc, reinterpret_cast<HBITMAP>(hBmp), 0, static_cast<UINT>(bm.bmHeight), img.pixels.data(), &bmi, DIB_RGB_COLORS);
                ::ReleaseDC(nullptr, hdc);
                if (lines > 0) {
                    const size_t total = static_cast<size_t>(img.width) * static_cast<size_t>(img.height);
                    for (size_t i = 0; i < total; ++i) img.pixels[i * 4 + 3] = 255;
                    img.has_alpha = false;
                    res.image = std::move(img);
                }
            }
        }
    }

    ::CloseClipboard();
    return res;
}

} // namespace viewra::win32
