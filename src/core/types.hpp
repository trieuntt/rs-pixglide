#pragma once

#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cwctype>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace viewra {

// Contiguous 32-bit BGRA pixel buffer (PBGRA8888: premultiplied alpha when has_alpha == true,
// or B,G,R,0xFF opaque when has_alpha == false). Ready for zero-copy upload to Direct2D ID2D1Bitmap1.
struct ImageBuffer {
    int width = 0;
    int height = 0;
    int stride = 0;
    bool has_alpha = false;
    std::vector<uint8_t> pixels;

    [[nodiscard]] bool empty() const noexcept {
        return width <= 0 || height <= 0 || pixels.empty();
    }

    [[nodiscard]] size_t byte_size() const noexcept {
        return pixels.size();
    }

    static ImageBuffer allocate(int w, int h, bool alpha) {
        ImageBuffer buf;
        if (w <= 0 || h <= 0) return buf;
        buf.width = w;
        buf.height = h;
        buf.stride = w * 4;
        buf.has_alpha = alpha;
        buf.pixels.resize(static_cast<size_t>(buf.stride) * static_cast<size_t>(h), 0);
        return buf;
    }
};

struct ExifEntry {
    std::string key;
    std::string value;
};

struct ImageMetadata {
    std::wstring file_name;
    std::filesystem::path file_path;
    uint64_t file_size = 0;
    int width = 0;
    int height = 0;
    std::string image_format;
    std::string color_mode;
    int64_t modified_timestamp = 0;
    bool is_animated = false;
    std::vector<ExifEntry> exif_info;
};

struct AnimationFrame {
    ImageBuffer image;
    uint32_t delay_ms = 100;
};

struct LoadedImage {
    std::filesystem::path path;
    ImageBuffer image;
    std::optional<ImageMetadata> metadata;
    std::string error;
    std::vector<uint8_t> raw_bytes;
};

inline constexpr std::array<std::wstring_view, 14> kSupportedExtensions = {
    L".jpg", L".jpeg", L".jfif", L".png", L".webp", L".avif", L".svg",
    L".bmp", L".tif",  L".tiff", L".gif", L".ico",  L".heic", L".heif",
};

inline constexpr std::array<std::wstring_view, 10> kWritableOverwriteExtensions = {
    L".png", L".jpg", L".jpeg", L".jfif", L".webp",
    L".bmp", L".tif", L".tiff", L".gif",  L".ico",
};

inline std::wstring to_lower_ascii(std::wstring_view s) {
    std::wstring out;
    out.reserve(s.size());
    for (wchar_t ch : s) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

inline bool is_supported_extension(std::wstring_view ext) {
    auto lower = to_lower_ascii(ext);
    return std::find(kSupportedExtensions.begin(), kSupportedExtensions.end(), lower) !=
           kSupportedExtensions.end();
}

inline bool is_writable_overwrite_extension(std::wstring_view ext) {
    auto lower = to_lower_ascii(ext);
    return std::find(kWritableOverwriteExtensions.begin(), kWritableOverwriteExtensions.end(), lower) !=
           kWritableOverwriteExtensions.end();
}

inline std::string format_file_size(uint64_t num_bytes) {
    char buf[64]{};
    if (num_bytes < 1024ULL) {
        std::snprintf(buf, sizeof(buf), "%llu B", static_cast<unsigned long long>(num_bytes));
        return buf;
    }
    double kb = static_cast<double>(num_bytes) / 1024.0;
    if (kb < 1024.0) {
        std::snprintf(buf, sizeof(buf), "%.1f KB", kb);
        return buf;
    }
    double mb = kb / 1024.0;
    if (mb < 1024.0) {
        std::snprintf(buf, sizeof(buf), "%.2f MB", mb);
        return buf;
    }
    double gb = mb / 1024.0;
    std::snprintf(buf, sizeof(buf), "%.2f GB", gb);
    return buf;
}

} // namespace viewra
