#include "core/image_loader.hpp"
#include "core/codec_heif.hpp"
#include "core/codec_jpeg.hpp"
#include "core/codec_jxl.hpp"
#include "core/codec_raw.hpp"
#include "core/codec_svg.hpp"
#include "core/codec_webp.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <windows.h>

#include <algorithm>
#include <chrono>
#include <cstring>
#include <fstream>
#include <random>
#include <thread>

namespace viewra {
namespace {

enum class MagicFormat {
    Unknown,
    Heif,
    Webp,
    Jxl,
    Raw,
    Svg,
    Jpeg,
    Png,
    Gif,
    Bmp,
    Tiff,
    Ico,
};

MagicFormat sniff_magic(std::span<const uint8_t> bytes, std::wstring_view lower_ext) {
    if (bytes.size() >= 12) {
        if (std::memcmp(bytes.data(), "RIFF", 4) == 0 && std::memcmp(bytes.data() + 8, "WEBP", 4) == 0) {
            return MagicFormat::Webp;
        }
        // JPEG XL ISOBMFF container signature
        static constexpr uint8_t kJxlContainer[12] = {0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A};
        if (std::memcmp(bytes.data(), kJxlContainer, 12) == 0) {
            return MagicFormat::Jxl;
        }
        if (std::memcmp(bytes.data() + 4, "ftyp", 4) == 0) {
            const char* brand = reinterpret_cast<const char*>(bytes.data() + 8);
            if (std::memcmp(brand, "heic", 4) == 0 || std::memcmp(brand, "heix", 4) == 0 ||
                std::memcmp(brand, "hevc", 4) == 0 || std::memcmp(brand, "hevx", 4) == 0 ||
                std::memcmp(brand, "mif1", 4) == 0 || std::memcmp(brand, "msf1", 4) == 0 ||
                std::memcmp(brand, "avif", 4) == 0 || std::memcmp(brand, "avis", 4) == 0) {
                return MagicFormat::Heif;
            }
            if (std::memcmp(brand, "crx ", 4) == 0) {
                return MagicFormat::Raw; // Canon CR3
            }
        }
    }
    if (bytes.size() >= 2 && bytes[0] == 0xFF && bytes[1] == 0x0A) return MagicFormat::Jxl; // Naked JXL codestream
    if (bytes.size() >= 8 && std::memcmp(bytes.data(), "\x89PNG\r\n\x1A\n", 8) == 0) return MagicFormat::Png;
    if (bytes.size() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF) return MagicFormat::Jpeg;
    if (bytes.size() >= 6 && (std::memcmp(bytes.data(), "GIF87a", 6) == 0 || std::memcmp(bytes.data(), "GIF89a", 6) == 0)) return MagicFormat::Gif;
    if (bytes.size() >= 2 && bytes[0] == 'B' && bytes[1] == 'M') return MagicFormat::Bmp;
    // Check Camera RAW extensions BEFORE generic TIFF magic, because DNG/CR2/NEF/ARW/ORF/RW2/PEF/SRW use TIFF headers!
    if (is_raw_extension(lower_ext)) return MagicFormat::Raw;
    if (bytes.size() >= 16 && std::memcmp(bytes.data(), "FUJIFILMCCD-RAW ", 16) == 0) return MagicFormat::Raw;
    if (bytes.size() >= 4 && ((bytes[0] == 'I' && bytes[1] == 'I' && bytes[2] == 42 && bytes[3] == 0) ||
                              (bytes[0] == 'M' && bytes[1] == 'M' && bytes[2] == 0 && bytes[3] == 42))) return MagicFormat::Tiff;
    if (bytes.size() >= 4 && bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 1 && bytes[3] == 0) return MagicFormat::Ico;

    if (lower_ext == L".svg") return MagicFormat::Svg;
    if (lower_ext == L".jxl") return MagicFormat::Jxl;
    if (lower_ext == L".heic" || lower_ext == L".heif" || lower_ext == L".avif") return MagicFormat::Heif;
    if (lower_ext == L".webp") return MagicFormat::Webp;
    return MagicFormat::Unknown;
}

std::wstring magic_to_wic_ext(MagicFormat m) {
    switch (m) {
        case MagicFormat::Png: return L".png";
        case MagicFormat::Bmp: return L".bmp";
        case MagicFormat::Tiff: return L".tiff";
        case MagicFormat::Jpeg: return L".jpg";
        case MagicFormat::Gif: return L".gif";
        case MagicFormat::Ico: return L".ico";
        default: return {};
    }
}

bool read_file_all_bytes(const std::filesystem::path& path, std::vector<uint8_t>& out, uint64_t& file_size, int64_t& mtime) {
    HANDLE hFile = ::CreateFileW(
        path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    BY_HANDLE_FILE_INFORMATION fi{};
    if (!::GetFileInformationByHandle(hFile, &fi)) {
        ::CloseHandle(hFile);
        return false;
    }
    file_size = (static_cast<uint64_t>(fi.nFileSizeHigh) << 32) | fi.nFileSizeLow;
    ULARGE_INTEGER ft{};
    ft.LowPart = fi.ftLastWriteTime.dwLowDateTime;
    ft.HighPart = fi.ftLastWriteTime.dwHighDateTime;
    constexpr uint64_t kEpochDiff = 116444736000000000ULL;
    mtime = (ft.QuadPart >= kEpochDiff) ? static_cast<int64_t>((ft.QuadPart - kEpochDiff) / 10000000ULL) : 0;

    if (file_size > 512ULL * 1024ULL * 1024ULL) {
        ::CloseHandle(hFile);
        return false;
    }

    try {
        out.resize(static_cast<size_t>(file_size));
    } catch (const std::bad_alloc&) {
        ::CloseHandle(hFile);
        return false;
    }

    size_t total_read = 0;
    bool read_ok = true;
    while (total_read < out.size()) {
        DWORD chunk = static_cast<DWORD>(std::min<size_t>(out.size() - total_read, 16u * 1024u * 1024u));
        DWORD got = 0;
        if (!::ReadFile(hFile, out.data() + total_read, chunk, &got, nullptr)) {
            read_ok = false;
            break;
        }
        if (got == 0) {
            break; // EOF (file shrank concurrently)
        }
        total_read += got;
    }
    ::CloseHandle(hFile);
    if (!read_ok) {
        out.clear();
        return false;
    }
    out.resize(total_read);
    return true;
}

bool is_file_writable(const std::filesystem::path& path) {
    DWORD attrs = ::GetFileAttributesW(path.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return false;
    if ((attrs & FILE_ATTRIBUTE_READONLY) != 0 || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) return false;
    HANDLE h = ::CreateFileW(
        path.c_str(),
        GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (h == INVALID_HANDLE_VALUE) return false;
    ::CloseHandle(h);
    return true;
}

bool write_file_atomic(
    const std::filesystem::path& dest,
    std::wstring_view temp_prefix,
    std::span<const uint8_t> data,
    std::string& error
) {
    std::error_code ec;
    if (!dest.parent_path().empty()) {
        std::filesystem::create_directories(dest.parent_path(), ec);
    }

    thread_local std::mt19937_64 rng(std::random_device{}());
    std::filesystem::path tmp_path;
    HANDLE hTmp = INVALID_HANDLE_VALUE;
    for (int attempt = 0; attempt < 16; ++attempt) {
        std::wstring fname = std::wstring(temp_prefix) + std::to_wstring(rng()) + dest.extension().wstring();
        tmp_path = dest.parent_path() / fname;
        hTmp = ::CreateFileW(
            tmp_path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hTmp != INVALID_HANDLE_VALUE) break;
    }
    if (hTmp == INVALID_HANDLE_VALUE) {
        error = "Could not create temporary file for atomic save.";
        return false;
    }

    size_t written_total = 0;
    bool write_ok = true;
    while (written_total < data.size()) {
        DWORD chunk = static_cast<DWORD>(std::min<size_t>(data.size() - written_total, 16u * 1024u * 1024u));
        DWORD written = 0;
        if (!::WriteFile(hTmp, data.data() + written_total, chunk, &written, nullptr) || written != chunk) {
            write_ok = false;
            break;
        }
        written_total += written;
    }
    ::FlushFileBuffers(hTmp);
    ::CloseHandle(hTmp);

    if (!write_ok) {
        ::DeleteFileW(tmp_path.c_str());
        error = "Failed writing image bytes to disk.";
        return false;
    }

    // Retry briefly on transient Windows Defender / Explorer thumbnailer sharing locks.
    // Prefer ReplaceFileW when destination already exists to preserve NTFS ACLs and CreationTime.
    const bool dest_exists = (::GetFileAttributesW(dest.c_str()) != INVALID_FILE_ATTRIBUTES);
    bool replaced = false;
    for (int attempt = 0; attempt < 5; ++attempt) {
        if (dest_exists) {
            if (::ReplaceFileW(dest.c_str(), tmp_path.c_str(), nullptr, REPLACEFILE_IGNORE_MERGE_ERRORS, nullptr, nullptr)) {
                replaced = true;
                break;
            }
            const DWORD err = ::GetLastError();
            if (err != ERROR_SHARING_VIOLATION && err != ERROR_ACCESS_DENIED && err != ERROR_LOCK_VIOLATION) {
                // Fallback to MoveFileExW for filesystems that do not support ReplaceFileW
                if (::MoveFileExW(tmp_path.c_str(), dest.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
                    replaced = true;
                    break;
                }
            }
        } else {
            if (::MoveFileExW(tmp_path.c_str(), dest.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
                replaced = true;
                break;
            }
        }
        const DWORD err = ::GetLastError();
        if (err != ERROR_SHARING_VIOLATION && err != ERROR_ACCESS_DENIED && err != ERROR_LOCK_VIOLATION) {
            break;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(30 * (attempt + 1)));
    }

    if (!replaced) {
        ::DeleteFileW(tmp_path.c_str());
        error = "Could not replace destination file atomically.";
        return false;
    }
    return true;
}

std::string wide_to_utf8_local(std::wstring_view ws) {
    if (ws.empty()) return {};
    int len = ::WideCharToMultiByte(CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    ::WideCharToMultiByte(CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), out.data(), len, nullptr, nullptr);
    return out;
}

std::string upper_ext_str(const std::filesystem::path& path) {
    std::string s = wide_to_utf8_local(path.extension().wstring());
    for (char& c : s) {
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 'a' + 'A');
    }
    return s;
}

} // namespace

LoadedImage load_image_sync(const std::filesystem::path& path) {
    LoadedImage out;
    out.path = path;

    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        out.error = "File does not exist.";
        return out;
    }

    std::vector<uint8_t> bytes;
    uint64_t file_size = 0;
    int64_t mtime = 0;
    if (!read_file_all_bytes(path, bytes, file_size, mtime)) {
        out.error = "Unable to read image file from disk.";
        return out;
    }

    const std::wstring lower_ext = to_lower_ascii(path.extension().wstring());
    const MagicFormat magic = sniff_magic(bytes, lower_ext);

    ImageMetadata meta;
    meta.file_name = path.filename().wstring();
    meta.file_path = path;
    meta.file_size = file_size;
    meta.modified_timestamp = mtime;

    if (magic == MagicFormat::Svg) {
        auto svg = decode_svg_memory(bytes);
        if (!svg.error.empty() || svg.image.empty()) {
            out.error = svg.error.empty() ? "Unable to open SVG image." : svg.error;
            return out;
        }
        meta.width = svg.image.width;
        meta.height = svg.image.height;
        meta.image_format = "SVG";
        meta.color_mode = "Vector (RGBA)";
        meta.is_animated = false;
        meta.exif_info = std::move(svg.exif_info);
        out.image = std::move(svg.image);
        out.metadata = std::move(meta);
        return out;
    }

    if (magic == MagicFormat::Heif) {
        auto heif = decode_heif_memory(bytes, lower_ext);
        if (!heif.error.empty() || heif.image.empty()) {
            out.error = heif.error.empty() ? "Unable to open HEIF/AVIF image." : heif.error;
            return out;
        }
        meta.width = heif.image.width;
        meta.height = heif.image.height;
        meta.image_format = std::move(heif.image_format);
        meta.color_mode = std::move(heif.color_mode);
        meta.is_animated = false;
        meta.exif_info = std::move(heif.exif_info);
        out.image = std::move(heif.image);
        out.metadata = std::move(meta);
        return out;
    }

    if (magic == MagicFormat::Webp) {
        auto webp = decode_webp_memory(bytes);
        if (!webp.error.empty() || webp.image.empty()) {
            out.error = webp.error.empty() ? "Unable to open WebP image." : webp.error;
            return out;
        }
        meta.width = webp.image.width;
        meta.height = webp.image.height;
        meta.image_format = "WEBP";
        meta.color_mode = std::move(webp.color_mode);
        meta.is_animated = webp.is_animated;
        meta.exif_info = std::move(webp.exif_info);
        if (meta.is_animated) {
            // Pre-decode frames off the UI thread within the 32 MiB budget
            bool complete = false;
            out.anim_frames = decode_webp_animation_frames(bytes, kAnimFrameCacheMaxBytes, &complete);
            out.anim_frames_complete = complete;
            out.raw_bytes = std::move(bytes);
        }
        out.image = std::move(webp.image);
        out.metadata = std::move(meta);
        return out;
    }

    if (magic == MagicFormat::Jxl) {
        auto jxl = decode_jxl_memory(bytes);
        if (!jxl.error.empty() || jxl.image.empty()) {
            out.error = jxl.error.empty() ? "Unable to open JPEG XL image." : jxl.error;
            return out;
        }
        meta.width = jxl.image.width;
        meta.height = jxl.image.height;
        meta.image_format = "JXL";
        meta.color_mode = std::move(jxl.color_mode);
        meta.is_animated = jxl.is_animated;
        meta.exif_info = std::move(jxl.exif_info);
        if (meta.is_animated) {
            bool complete = false;
            out.anim_frames = decode_jxl_animation_frames(bytes, kAnimFrameCacheMaxBytes, &complete);
            out.anim_frames_complete = complete;
            out.raw_bytes = std::move(bytes);
        }
        out.image = std::move(jxl.image);
        out.metadata = std::move(meta);
        return out;
    }

    if (magic == MagicFormat::Raw) {
        auto raw = decode_raw_memory(bytes, lower_ext);
        if (!raw.error.empty() || raw.image.empty()) {
            out.error = raw.error.empty() ? "Unable to open RAW image." : raw.error;
            return out;
        }
        meta.width = raw.image.width;
        meta.height = raw.image.height;
        meta.image_format = std::move(raw.image_format);
        meta.color_mode = std::move(raw.color_mode);
        meta.is_animated = false;
        meta.exif_info = std::move(raw.exif_info);
        out.image = std::move(raw.image);
        out.metadata = std::move(meta);
        return out;
    }

    if (magic == MagicFormat::Jpeg) {
        auto jpeg = decode_jpeg_memory(bytes);
        if (!jpeg.fallback_to_wic && jpeg.error.empty() && !jpeg.image.empty()) {
            meta.width = jpeg.image.width;
            meta.height = jpeg.image.height;
            meta.image_format = "JPEG";
            meta.color_mode = std::move(jpeg.color_mode);
            meta.is_animated = false;
            meta.exif_info = std::move(jpeg.exif_info);
            out.image = std::move(jpeg.image);
            out.metadata = std::move(meta);
            return out;
        }
        if (!jpeg.fallback_to_wic && !jpeg.error.empty()) {
            out.error = jpeg.error;
            return out;
        }
        // Fallback to WIC for CMYK / exotic JPEG encodings
    }

    // Default: WIC (PNG, BMP, TIFF, GIF, ICO, and CMYK JPEG fallback)
    auto wic = decode_wic_memory(bytes, lower_ext);
    if (!wic.error.empty() || wic.image.empty()) {
        out.error = wic.error.empty() ? "Unable to open image." : wic.error;
        return out;
    }
    meta.width = wic.image.width;
    meta.height = wic.image.height;
    meta.image_format = std::move(wic.image_format);
    meta.color_mode = std::move(wic.color_mode);
    meta.is_animated = wic.is_animated;
    meta.exif_info = std::move(wic.exif_info);
    if (meta.is_animated) {
        bool complete = false;
        out.anim_frames = decode_gif_animation_frames(bytes, kAnimFrameCacheMaxBytes, &complete);
        out.anim_frames_complete = complete;
        out.raw_bytes = std::move(bytes);
    }
    out.image = std::move(wic.image);
    out.metadata = std::move(meta);
    return out;
}

std::vector<AnimationFrame> decode_animation_frames(
    std::span<const uint8_t> raw_bytes,
    std::wstring_view ext_hint,
    size_t max_total_bytes,
    bool* out_complete
) {
    auto magic = sniff_magic(raw_bytes, to_lower_ascii(ext_hint));
    if (magic == MagicFormat::Webp) {
        return decode_webp_animation_frames(raw_bytes, max_total_bytes, out_complete);
    }
    if (magic == MagicFormat::Jxl) {
        return decode_jxl_animation_frames(raw_bytes, max_total_bytes, out_complete);
    }
    return decode_gif_animation_frames(raw_bytes, max_total_bytes, out_complete);
}

std::pair<bool, std::string> can_overwrite_in_place(const std::filesystem::path& path) {
    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        return {false, "File does not exist."};
    }
    if (!is_file_writable(path)) {
        return {false, "File is read-only."};
    }
    const std::wstring lower_ext = to_lower_ascii(path.extension().wstring());
    if (lower_ext == L".svg") {
        return {false, "Vector .SVG files cannot be overwritten as raster pixels."};
    }
    if (!is_writable_overwrite_extension(lower_ext)) {
        return {false, "Direct overwrite is not supported for " + upper_ext_str(path) + "; use Save As."};
    }

    std::vector<uint8_t> bytes;
    uint64_t sz = 0;
    int64_t mt = 0;
    if (!read_file_all_bytes(path, bytes, sz, mt)) {
        return {false, "Cannot inspect target file."};
    }
    auto magic = sniff_magic(bytes, lower_ext);
    if (magic == MagicFormat::Webp && probe_webp_frame_count(bytes) > 1) {
        return {false, "Animated images cannot be overwritten; use Save As."};
    }
    if (magic == MagicFormat::Gif && probe_wic_frame_count(bytes) > 1) {
        return {false, "Animated images cannot be overwritten; use Save As."};
    }
    if (magic == MagicFormat::Tiff && probe_wic_frame_count(bytes) > 1) {
        return {false, "Multi-page TIFF files cannot be overwritten in place; use Save As."};
    }
    return {true, ""};
}

std::pair<bool, std::string> save_image_to_path(
    const ImageBuffer& img,
    const std::filesystem::path& dest,
    int quality,
    const std::filesystem::path* source_path
) {
    if (img.empty()) {
        return {false, "No image data to save."};
    }

    const std::wstring lower_ext = to_lower_ascii(dest.extension().wstring());
    if (!is_writable_overwrite_extension(lower_ext)) {
        std::string ext_s = upper_ext_str(dest);
        return {false, "Unsupported output format: " + (ext_s.empty() ? "(none)" : ext_s)};
    }

    // Preserve sRGB-only ICC and EXIF from source file using lightweight metadata-only extractors (zero pixel decode!)
    std::vector<uint8_t> icc_srgb;
    std::vector<uint8_t> exif_tiff;
    if (source_path && !source_path->empty()) {
        const std::wstring src_ext = to_lower_ascii(source_path->extension().wstring());
        if (src_ext != L".svg") {
            std::vector<uint8_t> src_bytes;
            uint64_t ssz = 0;
            int64_t smt = 0;
            if (read_file_all_bytes(*source_path, src_bytes, ssz, smt) && !src_bytes.empty()) {
                auto smagic = sniff_magic(src_bytes, src_ext);
                std::vector<uint8_t> raw_icc;
                if (smagic == MagicFormat::Webp) {
                    extract_webp_metadata_only(src_bytes, raw_icc, exif_tiff);
                } else if (smagic == MagicFormat::Heif) {
                    extract_heif_metadata_only(src_bytes, raw_icc, exif_tiff);
                } else if (smagic == MagicFormat::Jxl) {
                    extract_jxl_metadata_only(src_bytes, raw_icc, exif_tiff);
                } else if (smagic == MagicFormat::Jpeg) {
                    raw_icc = extract_jpeg_icc_profile(src_bytes);
                    exif_tiff = extract_jpeg_exif_raw(src_bytes);
                } else if (smagic != MagicFormat::Svg && smagic != MagicFormat::Raw) {
                    extract_wic_metadata_only(src_bytes, src_ext, raw_icc, exif_tiff);
                }
                if (is_srgb_icc_profile(raw_icc)) {
                    icc_srgb = std::move(raw_icc);
                }
            }
        }
    }

    std::vector<uint8_t> encoded;
    std::string err;
    bool ok = false;
    if (lower_ext == L".webp") {
        ok = encode_webp_bytes(img, false, quality, icc_srgb, exif_tiff, encoded, err);
    } else if (lower_ext == L".jpg" || lower_ext == L".jpeg" || lower_ext == L".jfif") {
        ok = encode_jpeg_bytes(img, quality, icc_srgb, exif_tiff, encoded, err);
    } else {
        ok = encode_wic_bytes(img, lower_ext, quality, icc_srgb, exif_tiff, encoded, err);
    }
    if (!ok) {
        return {false, "Could not save image: " + err};
    }

    if (!write_file_atomic(dest, L".viewra_save_", encoded, err)) {
        return {false, "Could not save image: " + err};
    }

    return {true, "Saved \"" + wide_to_utf8_local(dest.filename().wstring()) + "\"."};
}

std::pair<bool, std::string> save_rotation_lossless(
    const std::filesystem::path& path,
    int steps_cw
) {
    const int steps = ((steps_cw % 4) + 4) % 4;
    if (steps == 0) {
        return {true, "No rotation change to save."};
    }

    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        return {false, "File no longer exists."};
    }
    if (!is_file_writable(path)) {
        return {false, "File is read-only; rotation applied for display only."};
    }

    const std::wstring lower_ext = to_lower_ascii(path.extension().wstring());
    if (lower_ext == L".svg") {
        return {false, "Lossless auto-save is skipped for .SVG; display rotated only."};
    }

    std::vector<uint8_t> bytes;
    uint64_t sz = 0;
    int64_t mt = 0;
    if (!read_file_all_bytes(path, bytes, sz, mt)) {
        return {false, "Cannot read image for rotation save."};
    }

    // Dispatch by actual file magic bytes so misnamed files are handled safely without format corruption
    const MagicFormat magic = sniff_magic(bytes, lower_ext);

    // 1. JPEG: true lossless DCT block rotation via TurboJPEG (TJXOPT_PERFECT),
    // with automatic lossless EXIF Orientation patch fallback for non-MCU-aligned dimensions.
    if (magic == MagicFormat::Jpeg) {
        std::vector<uint8_t> rotated;
        std::string err;
        bool used_dct = false;
        if (!rotate_jpeg_lossless_dct(bytes, steps, rotated, err, &used_dct)) {
            return {false, "Could not save JPEG rotation: " + err};
        }
        if (!write_file_atomic(path, L".viewra_rot_", rotated, err)) {
            return {false, "Could not save JPEG rotation: " + err};
        }
        return {true, used_dct ? "Saved rotation losslessly (DCT)." : "Saved rotation losslessly (EXIF updated)."};
    }

    // 2. Lossless raster formats: PNG, BMP, single-page TIFF, static WEBP
    // Decode as raw straight BGRA without ICC conversion so wide-gamut ICC and translucent RGB remain bit-exact!
    if (magic == MagicFormat::Webp) {
        auto dec = decode_webp_memory(bytes, /*raw_straight_no_icc=*/true);
        if (!dec.error.empty() || dec.image.empty()) {
            return {false, "Could not save rotation: " + dec.error};
        }
        if (dec.is_animated) {
            return {false, "Animated image cannot be saved rotated; display rotated only."};
        }
        ImageBuffer rotated = rotate_buffer_90(dec.image, steps);
        std::vector<uint8_t> encoded;
        std::string err;
        if (!encode_webp_bytes(rotated, true, 100, dec.icc_profile, dec.raw_exif_tiff, encoded, err, /*input_is_straight=*/true)) {
            return {false, "Could not save rotation: " + err};
        }
        if (!write_file_atomic(path, L".viewra_rot_", encoded, err)) {
            return {false, "Could not save rotation: " + err};
        }
        return {true, "Saved WEBP rotation losslessly."};
    }

    if (magic == MagicFormat::Png || magic == MagicFormat::Bmp || magic == MagicFormat::Tiff) {
        if (magic == MagicFormat::Tiff && probe_wic_frame_count(bytes) > 1) {
            return {false, "Multi-page TIFF cannot be auto-saved rotated; display rotated only."};
        }
        const std::wstring encode_ext = magic_to_wic_ext(magic);
        auto dec = decode_wic_memory(bytes, encode_ext, /*raw_straight_no_icc=*/true);
        if (!dec.error.empty() || dec.image.empty()) {
            return {false, "Could not save rotation: " + dec.error};
        }
        ImageBuffer rotated = rotate_buffer_90(dec.image, steps);
        std::vector<uint8_t> encoded;
        std::string err;
        if (!encode_wic_bytes(rotated, encode_ext, 100, dec.icc_profile, dec.raw_exif_tiff, encoded, err, /*input_is_straight=*/true)) {
            return {false, "Could not save rotation: " + err};
        }
        if (!write_file_atomic(path, L".viewra_rot_", encoded, err)) {
            return {false, "Could not save rotation: " + err};
        }
        return {true, "Saved " + dec.image_format + " rotation losslessly."};
    }

    // 3. GIF check for animation message
    if (magic == MagicFormat::Gif && probe_wic_frame_count(bytes) > 1) {
        return {false, "Animated image cannot be saved rotated; display rotated only."};
    }

    return {false, "Lossless auto-save is skipped for " + upper_ext_str(path) + "; display rotated only."};
}

} // namespace viewra
