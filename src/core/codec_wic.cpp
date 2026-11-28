#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstring>

using Microsoft::WRL::ComPtr;

namespace viewra {
namespace {

struct ComInitGuard {
    bool should_uninit = false;
    ComInitGuard() {
        HRESULT hr = ::CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (SUCCEEDED(hr)) {
            should_uninit = true;
        }
    }
    ~ComInitGuard() {
        if (should_uninit) {
            ::CoUninitialize();
        }
    }
};

ComPtr<IWICImagingFactory> create_wic_factory() {
    ComPtr<IWICImagingFactory> factory;
    HRESULT hr = ::CoCreateInstance(
        CLSID_WICImagingFactory2, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory));
    if (FAILED(hr)) {
        ::CoCreateInstance(
            CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory));
    }
    return factory;
}

bool pixel_format_supports_alpha(IWICImagingFactory* factory, const WICPixelFormatGUID& fmt) {
    if (factory) {
        ComPtr<IWICComponentInfo> info;
        if (SUCCEEDED(factory->CreateComponentInfo(fmt, &info))) {
            ComPtr<IWICPixelFormatInfo2> pf2;
            if (SUCCEEDED(info.As(&pf2))) {
                BOOL supports = FALSE;
                if (SUCCEEDED(pf2->SupportsTransparency(&supports))) {
                    return supports != FALSE;
                }
            }
        }
    }
    return fmt == GUID_WICPixelFormat32bppBGRA ||
           fmt == GUID_WICPixelFormat32bppPBGRA ||
           fmt == GUID_WICPixelFormat32bppRGBA ||
           fmt == GUID_WICPixelFormat32bppPRGBA ||
           fmt == GUID_WICPixelFormat64bppRGBA ||
           fmt == GUID_WICPixelFormat64bppBGRA ||
           fmt == GUID_WICPixelFormat64bppPRGBA ||
           fmt == GUID_WICPixelFormat64bppPBGRA ||
           fmt == GUID_WICPixelFormat128bppRGBAFloat ||
           fmt == GUID_WICPixelFormat128bppPRGBAFloat ||
           fmt == GUID_WICPixelFormat8bppIndexed ||
           fmt == GUID_WICPixelFormat4bppIndexed ||
           fmt == GUID_WICPixelFormat1bppIndexed;
}

std::string container_guid_to_format(const GUID& g, std::wstring_view ext_hint) {
    if (g == GUID_ContainerFormatJpeg) return "JPEG";
    if (g == GUID_ContainerFormatPng) return "PNG";
    if (g == GUID_ContainerFormatBmp) return "BMP";
    if (g == GUID_ContainerFormatTiff) return "TIFF";
    if (g == GUID_ContainerFormatGif) return "GIF";
    if (g == GUID_ContainerFormatIco) return "ICO";
    if (g == GUID_ContainerFormatWebp) return "WEBP";
    std::string out;
    for (wchar_t ch : ext_hint) {
        if (ch == L'.') continue;
        if (ch >= L'a' && ch <= L'z') out.push_back(static_cast<char>(ch - L'a' + L'A'));
        else if (ch < 128) out.push_back(static_cast<char>(ch));
    }
    return out.empty() ? "IMAGE" : out;
}

std::vector<uint8_t> read_frame_icc(IWICImagingFactory* factory, IWICBitmapFrameDecode* frame) {
    UINT count = 0;
    if (FAILED(frame->GetColorContexts(0, nullptr, &count)) || count == 0) {
        return {};
    }
    std::vector<ComPtr<IWICColorContext>> contexts(count);
    std::vector<IWICColorContext*> raw_ptrs(count, nullptr);
    for (UINT i = 0; i < count; ++i) {
        if (FAILED(factory->CreateColorContext(&contexts[i]))) return {};
        raw_ptrs[i] = contexts[i].Get();
    }
    if (FAILED(frame->GetColorContexts(count, raw_ptrs.data(), &count))) {
        return {};
    }
    for (UINT i = 0; i < count; ++i) {
        WICColorContextType type = WICColorContextUninitialized;
        if (SUCCEEDED(contexts[i]->GetType(&type)) && type == WICColorContextProfile) {
            UINT sz = 0;
            if (SUCCEEDED(contexts[i]->GetProfileBytes(0, nullptr, &sz)) && sz > 0) {
                std::vector<uint8_t> bytes(sz);
                if (SUCCEEDED(contexts[i]->GetProfileBytes(sz, bytes.data(), &sz))) {
                    return bytes;
                }
            }
        }
    }
    return {};
}

uint32_t read_be32(const uint8_t* p) noexcept {
    return (static_cast<uint32_t>(p[0]) << 24) |
           (static_cast<uint32_t>(p[1]) << 16) |
           (static_cast<uint32_t>(p[2]) << 8) |
           static_cast<uint32_t>(p[3]);
}

void write_be32(uint8_t* p, uint32_t v) noexcept {
    p[0] = static_cast<uint8_t>((v >> 24) & 0xFF);
    p[1] = static_cast<uint8_t>((v >> 16) & 0xFF);
    p[2] = static_cast<uint8_t>((v >> 8) & 0xFF);
    p[3] = static_cast<uint8_t>(v & 0xFF);
}

uint32_t crc32_ieee(const uint8_t* data, size_t len) noexcept {
    static const uint32_t* table = []() {
        static uint32_t t[256];
        for (uint32_t i = 0; i < 256; ++i) {
            uint32_t c = i;
            for (int k = 0; k < 8; ++k) {
                c = (c & 1u) ? (0xEDB88320u ^ (c >> 1)) : (c >> 1);
            }
            t[i] = c;
        }
        return t;
    }();
    uint32_t crc = 0xFFFFFFFFu;
    for (size_t i = 0; i < len; ++i) {
        crc = table[(crc ^ data[i]) & 0xFFu] ^ (crc >> 8);
    }
    return crc ^ 0xFFFFFFFFu;
}

// Extract raw TIFF EXIF payload from a PNG eXIf chunk if present.
std::vector<uint8_t> extract_png_exif_raw(std::span<const uint8_t> png) {
    if (png.size() < 8 || std::memcmp(png.data(), "\x89PNG\r\n\x1A\n", 8) != 0) {
        return {};
    }
    size_t pos = 8;
    while (pos + 12 <= png.size()) {
        const uint32_t len = read_be32(png.data() + pos);
        const uint8_t* type = png.data() + pos + 4;
        if (pos + 12 + static_cast<size_t>(len) > png.size()) break;
        if (std::memcmp(type, "eXIf", 4) == 0 && len >= 8) {
            return std::vector<uint8_t>(png.data() + pos + 8, png.data() + pos + 8 + len);
        }
        if (std::memcmp(type, "IEND", 4) == 0) break;
        pos += 12 + static_cast<size_t>(len);
    }
    return {};
}

// Insert a PNG eXIf chunk immediately before the first IDAT chunk.
void insert_png_exif_chunk(std::vector<uint8_t>& png, std::span<const uint8_t> tiff_bytes) {
    if (tiff_bytes.empty() || png.size() < 33 || std::memcmp(png.data(), "\x89PNG\r\n\x1A\n", 8) != 0) {
        return;
    }
    size_t pos = 8;
    size_t insert_pos = 0;
    while (pos + 12 <= png.size()) {
        const uint32_t len = read_be32(png.data() + pos);
        const uint8_t* type = png.data() + pos + 4;
        if (pos + 12 + static_cast<size_t>(len) > png.size()) break;
        if (std::memcmp(type, "eXIf", 4) == 0) return; // already present
        if (std::memcmp(type, "IDAT", 4) == 0) {
            insert_pos = pos;
            break;
        }
        pos += 12 + static_cast<size_t>(len);
    }
    if (insert_pos == 0) return;

    auto norm = normalize_exif_orientation_to_1(tiff_bytes);
    if (norm.empty()) return;

    std::vector<uint8_t> chunk(12 + norm.size());
    write_be32(chunk.data(), static_cast<uint32_t>(norm.size()));
    std::memcpy(chunk.data() + 4, "eXIf", 4);
    std::memcpy(chunk.data() + 8, norm.data(), norm.size());
    const uint32_t crc = crc32_ieee(chunk.data() + 4, 4 + norm.size());
    write_be32(chunk.data() + 8 + norm.size(), crc);
    png.insert(png.begin() + static_cast<std::ptrdiff_t>(insert_pos), chunk.begin(), chunk.end());
}

bool check_any_translucent(const ImageBuffer& buf) {
    const size_t total = static_cast<size_t>(buf.width) * static_cast<size_t>(buf.height);
    for (size_t i = 0; i < total; ++i) {
        if (buf.pixels[i * 4 + 3] < 255) return true;
    }
    return false;
}

bool encode_ico_png(const ImageBuffer& img, bool input_is_straight, std::vector<uint8_t>& out_bytes, std::string& error) {
    ImageBuffer scaled_owned;
    const ImageBuffer* src_ptr = &img;
    const int max_dim = std::max(img.width, img.height);
    if (max_dim > 256) {
        double ratio = 256.0 / static_cast<double>(max_dim);
        int nw = std::max(1, static_cast<int>(std::llround(img.width * ratio)));
        int nh = std::max(1, static_cast<int>(std::llround(img.height * ratio)));
        scaled_owned = resize_buffer_lanczos3(img, nw, nh);
        if (scaled_owned.empty()) {
            error = "Unable to resize image for ICO output.";
            return false;
        }
        src_ptr = &scaled_owned;
    }
    const ImageBuffer& scaled = *src_ptr;

    std::vector<uint8_t> payload;
    if (scaled.width >= 256 || scaled.height >= 256) {
        if (!encode_wic_bytes(scaled, L".png", 92, {}, {}, payload, error, input_is_straight)) {
            return false;
        }
    } else {
        // Standard 32-bit BGRA DIB ICO frame (BITMAPINFOHEADER + bottom-up XOR + 1-bit AND mask)
        std::vector<uint8_t> straight_bgra;
        const uint8_t* bgra_ptr = scaled.pixels.data();
        if (!input_is_straight && scaled.has_alpha) {
            unpremultiply_bgra_to_bgra(scaled, straight_bgra);
            bgra_ptr = straight_bgra.data();
        }
        const int w = scaled.width;
        const int h = scaled.height;
        const size_t xor_size = static_cast<size_t>(w) * static_cast<size_t>(h) * 4;
        const size_t and_stride = ((static_cast<size_t>(w) + 31u) / 32u) * 4u;
        const size_t and_size = and_stride * static_cast<size_t>(h);

        payload.resize(40 + xor_size + and_size, 0);
        BITMAPINFOHEADER bih{};
        bih.biSize = 40;
        bih.biWidth = w;
        bih.biHeight = h * 2; // XOR + AND combined height
        bih.biPlanes = 1;
        bih.biBitCount = 32;
        bih.biCompression = BI_RGB;
        bih.biSizeImage = static_cast<DWORD>(xor_size + and_size);
        std::memcpy(payload.data(), &bih, 40);

        uint8_t* xor_dst = payload.data() + 40;
        uint8_t* and_dst = xor_dst + xor_size;
        for (int y = 0; y < h; ++y) {
            const int src_y = h - 1 - y;
            const uint8_t* srow = bgra_ptr + static_cast<size_t>(src_y) * static_cast<size_t>(w) * 4;
            std::memcpy(xor_dst + static_cast<size_t>(y) * static_cast<size_t>(w) * 4, srow, static_cast<size_t>(w) * 4);
            for (int x = 0; x < w; ++x) {
                if (srow[x * 4 + 3] == 0) {
                    and_dst[static_cast<size_t>(y) * and_stride + static_cast<size_t>(x >> 3)] |=
                        static_cast<uint8_t>(0x80u >> (x & 7));
                }
            }
        }
    }

    // Standard ICO header (6) + 1 ICONDIRENTRY (16) + payload
    out_bytes.clear();
    out_bytes.resize(22 + payload.size(), 0);
    out_bytes[2] = 1;
    out_bytes[4] = 1;
    out_bytes[6] = (scaled.width >= 256) ? 0 : static_cast<uint8_t>(scaled.width);
    out_bytes[7] = (scaled.height >= 256) ? 0 : static_cast<uint8_t>(scaled.height);
    out_bytes[10] = 1;
    out_bytes[12] = 32;
    uint32_t sz = static_cast<uint32_t>(payload.size());
    uint32_t off = 22;
    std::memcpy(&out_bytes[14], &sz, 4);
    std::memcpy(&out_bytes[18], &off, 4);
    std::memcpy(&out_bytes[22], payload.data(), payload.size());
    return true;
}

bool read_icc_xyz_tag(std::span<const uint8_t> icc, uint32_t off, uint32_t sz, double& x, double& y, double& z) noexcept {
    if (sz < 20 || static_cast<size_t>(off) + 20 > icc.size()) return false;
    if (std::memcmp(icc.data() + off, "XYZ ", 4) != 0) return false;
    auto s15f16 = [](const uint8_t* p) -> double {
        int32_t v = static_cast<int32_t>(read_be32(p));
        return static_cast<double>(v) / 65536.0;
    };
    x = s15f16(icc.data() + off + 8);
    y = s15f16(icc.data() + off + 12);
    z = s15f16(icc.data() + off + 16);
    return true;
}

std::string extract_icc_desc_lower(std::span<const uint8_t> icc, uint32_t off, uint32_t sz) {
    if (sz < 12 || static_cast<size_t>(off) + sz > icc.size()) return {};
    const uint8_t* base = icc.data() + off;
    std::string out;
    if (std::memcmp(base, "desc", 4) == 0 && sz >= 12) {
        const uint32_t ascii_len = read_be32(base + 8);
        const size_t avail = std::min<size_t>(ascii_len, sz - 12);
        out.reserve(avail);
        for (size_t i = 0; i < avail && base[12 + i] != 0; ++i) {
            char c = static_cast<char>(base[12 + i]);
            if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
            out.push_back(c);
        }
    } else if (std::memcmp(base, "mluc", 4) == 0 && sz >= 28) {
        const uint32_t rec_count = read_be32(base + 8);
        const uint32_t rec_size = read_be32(base + 12);
        if (rec_count > 0 && rec_size >= 12 && 16 + rec_size <= sz) {
            const uint32_t str_len = read_be32(base + 20);
            const uint32_t str_off = read_be32(base + 24);
            if (static_cast<size_t>(str_off) + str_len <= sz) {
                out.reserve(str_len / 2);
                for (uint32_t i = 0; i + 1 < str_len; i += 2) {
                    uint16_t ch = static_cast<uint16_t>((static_cast<uint16_t>(base[str_off + i]) << 8) | base[str_off + i + 1]);
                    if (ch == 0) break;
                    if (ch < 128) {
                        char c = static_cast<char>(ch);
                        if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
                        out.push_back(c);
                    }
                }
            }
        }
    }
    return out;
}

} // namespace

bool is_srgb_icc_profile(std::span<const uint8_t> icc_profile) {
    if (icc_profile.size() < 132) return false;
    // ICC profile signature 'acsp' at offset 36
    if (std::memcmp(icc_profile.data() + 36, "acsp", 4) != 0) return false;
    // Only RGB color space profiles can be sRGB
    if (std::memcmp(icc_profile.data() + 16, "RGB ", 4) != 0) return false;

    const uint32_t tag_count = read_be32(icc_profile.data() + 128);
    if (tag_count == 0 || tag_count > 256 || 132 + static_cast<size_t>(tag_count) * 12 > icc_profile.size()) {
        return false;
    }

    bool has_r = false, has_g = false, has_b = false;
    double rx = 0, ry = 0, rz = 0;
    double gx = 0, gy = 0, gz = 0;
    double bx = 0, by = 0, bz = 0;
    std::string desc;

    for (uint32_t i = 0; i < tag_count; ++i) {
        const uint8_t* entry = icc_profile.data() + 132 + static_cast<size_t>(i) * 12;
        const uint32_t off = read_be32(entry + 4);
        const uint32_t sz = read_be32(entry + 8);
        if (std::memcmp(entry, "rXYZ", 4) == 0) has_r = read_icc_xyz_tag(icc_profile, off, sz, rx, ry, rz);
        else if (std::memcmp(entry, "gXYZ", 4) == 0) has_g = read_icc_xyz_tag(icc_profile, off, sz, gx, gy, gz);
        else if (std::memcmp(entry, "bXYZ", 4) == 0) has_b = read_icc_xyz_tag(icc_profile, off, sz, bx, by, bz);
        else if (std::memcmp(entry, "desc", 4) == 0) desc = extract_icc_desc_lower(icc_profile, off, sz);
    }

    // Reject explicit wide-gamut descriptions immediately (handles both v2 ASCII and v4 mluc UTF-16BE)
    if (!desc.empty()) {
        if (desc.find("display p3") != std::string::npos ||
            desc.find("p3") != std::string::npos ||
            desc.find("adobe rgb") != std::string::npos ||
            desc.find("prophoto") != std::string::npos ||
            desc.find("rec2020") != std::string::npos ||
            desc.find("bt.2020") != std::string::npos ||
            desc.find("2020") != std::string::npos) {
            return false;
        }
    }

    // Primary check: D50-adapted sRGB XYZ matrix primaries (IEC 61966-2-1)
    if (has_r && has_g && has_b) {
        constexpr double kEps = 0.015;
        const bool match_r = std::abs(rx - 0.4361) < kEps && std::abs(ry - 0.2225) < kEps && std::abs(rz - 0.0139) < kEps;
        const bool match_g = std::abs(gx - 0.3851) < kEps && std::abs(gy - 0.7169) < kEps && std::abs(gz - 0.0971) < kEps;
        const bool match_b = std::abs(bx - 0.1431) < kEps && std::abs(by - 0.0606) < kEps && std::abs(bz - 0.7141) < kEps;
        return match_r && match_g && match_b;
    }

    return desc.find("srgb") != std::string::npos;
}

void apply_icc_to_srgb(ImageBuffer& buf, std::span<const uint8_t> icc_profile) {
    if (buf.empty() || icc_profile.empty() || is_srgb_icc_profile(icc_profile)) {
        return;
    }
    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) return;

    ComPtr<IWICColorContext> src_ctx, dst_ctx;
    if (FAILED(factory->CreateColorContext(&src_ctx)) || FAILED(factory->CreateColorContext(&dst_ctx))) {
        return;
    }
    if (FAILED(src_ctx->InitializeFromMemory(icc_profile.data(), static_cast<UINT>(icc_profile.size())))) {
        return;
    }
    if (FAILED(dst_ctx->InitializeFromExifColorSpace(1))) { // 1 = sRGB
        return;
    }

    // IWICColorTransform requires straight 32bppBGRA as BOTH source and destination
    // (32bppPBGRA fails Initialize with WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT!).
    std::vector<uint8_t> straight;
    uint8_t* src_ptr = buf.pixels.data();
    size_t src_bytes = buf.pixels.size();
    if (buf.has_alpha) {
        unpremultiply_bgra_to_bgra(buf, straight);
        src_ptr = straight.data();
        src_bytes = straight.size();
    }

    ComPtr<IWICBitmap> src_bmp;
    if (FAILED(factory->CreateBitmapFromMemory(
            static_cast<UINT>(buf.width),
            static_cast<UINT>(buf.height),
            GUID_WICPixelFormat32bppBGRA,
            static_cast<UINT>(buf.stride),
            static_cast<UINT>(src_bytes),
            src_ptr,
            &src_bmp))) {
        return;
    }

    ComPtr<IWICColorTransform> xform;
    if (FAILED(factory->CreateColorTransformer(&xform))) return;
    if (FAILED(xform->Initialize(src_bmp.Get(), src_ctx.Get(), dst_ctx.Get(), GUID_WICPixelFormat32bppBGRA))) {
        return;
    }

    std::vector<uint8_t> converted;
    try {
        converted.resize(buf.pixels.size());
    } catch (const std::bad_alloc&) {
        return;
    }
    if (SUCCEEDED(xform->CopyPixels(
            nullptr,
            static_cast<UINT>(buf.stride),
            static_cast<UINT>(converted.size()),
            converted.data()))) {
        const bool had_alpha = buf.has_alpha;
        buf.pixels = std::move(converted);
        if (had_alpha) {
            premultiply_bgra_inplace(buf);
        } else {
            const size_t total = static_cast<size_t>(buf.width) * static_cast<size_t>(buf.height);
            for (size_t i = 0; i < total; ++i) {
                buf.pixels[i * 4 + 3] = 255;
            }
        }
    }
}

void extract_wic_metadata_only(
    std::span<const uint8_t> bytes,
    std::wstring_view /*ext_hint*/,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
) {
    out_icc.clear();
    out_exif_tiff.clear();
    if (bytes.empty()) return;

    // Fast path for JPEG/PNG EXIF without touching WIC pixel decoder
    if (bytes.size() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF) {
        out_exif_tiff = extract_jpeg_exif_raw(bytes);
    } else if (bytes.size() >= 8 && std::memcmp(bytes.data(), "\x89PNG\r\n\x1A\n", 8) == 0) {
        out_exif_tiff = extract_png_exif_raw(bytes);
    }

    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) return;

    ComPtr<IWICStream> stream;
    if (FAILED(factory->CreateStream(&stream)) ||
        FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(bytes.data()), static_cast<DWORD>(bytes.size())))) {
        return;
    }
    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder))) {
        return;
    }
    ComPtr<IWICBitmapFrameDecode> frame;
    if (SUCCEEDED(decoder->GetFrame(0, &frame))) {
        out_icc = read_frame_icc(factory.Get(), frame.Get());
    }
}

WicDecodedInfo decode_wic_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint, bool raw_straight_no_icc) {
    WicDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open image: file is empty.";
        return info;
    }

    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) {
        info.error = "Unable to initialize Windows Imaging Component.";
        return info;
    }

    ComPtr<IWICStream> stream;
    if (FAILED(factory->CreateStream(&stream)) ||
        FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(bytes.data()), static_cast<DWORD>(bytes.size())))) {
        info.error = "Unable to create memory stream for image.";
        return info;
    }

    ComPtr<IWICBitmapDecoder> decoder;
    HRESULT hr = factory->CreateDecoderFromStream(
        stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder);
    if (FAILED(hr)) {
        info.error = "Unable to open image: unsupported or corrupted file.";
        return info;
    }

    GUID container_guid{};
    decoder->GetContainerFormat(&container_guid);
    info.image_format = container_guid_to_format(container_guid, ext_hint);

    UINT frame_count = 0;
    decoder->GetFrameCount(&frame_count);
    info.is_animated = (frame_count > 1 && container_guid == GUID_ContainerFormatGif);

    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, &frame))) {
        info.error = "Unable to decode primary image frame.";
        return info;
    }

    UINT w = 0, h = 0;
    if (FAILED(frame->GetSize(&w, &h)) || w == 0 || h == 0) {
        info.error = "Unable to determine image dimensions.";
        return info;
    }

    WICPixelFormatGUID src_fmt{};
    frame->GetPixelFormat(&src_fmt);
    const bool src_may_have_alpha = pixel_format_supports_alpha(factory.Get(), src_fmt);
    info.color_mode = src_may_have_alpha ? "RGBA" : "RGB";

    ComPtr<IWICFormatConverter> converter;
    const WICPixelFormatGUID target_fmt = raw_straight_no_icc ? GUID_WICPixelFormat32bppBGRA : GUID_WICPixelFormat32bppPBGRA;
    if (FAILED(factory->CreateFormatConverter(&converter)) ||
        FAILED(converter->Initialize(
            frame.Get(),
            target_fmt,
            WICBitmapDitherTypeNone,
            nullptr,
            0.0,
            WICBitmapPaletteTypeCustom))) {
        info.error = "Unable to convert image pixel format.";
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(static_cast<int>(w), static_cast<int>(h), src_may_have_alpha);
    if (buf.empty()) {
        info.error = "Image dimensions exceed safe memory limits.";
        return info;
    }
    if (FAILED(converter->CopyPixels(
            nullptr,
            static_cast<UINT>(buf.stride),
            static_cast<UINT>(buf.pixels.size()),
            buf.pixels.data()))) {
        info.error = "Unable to copy decoded pixels.";
        return info;
    }

    // For animated GIFs where frame 0 is a sub-rect of the logical screen, composite frame 0 onto the full logical screen
    if (info.is_animated) {
        UINT canvas_w = w, canvas_h = h;
        UINT fx = 0, fy = 0;
        ComPtr<IWICMetadataQueryReader> global_meta;
        if (SUCCEEDED(decoder->GetMetadataQueryReader(&global_meta))) {
            PROPVARIANT pv;
            PropVariantInit(&pv);
            if (SUCCEEDED(global_meta->GetMetadataByName(L"/logscrdesc/Width", &pv)) && pv.vt == VT_UI2 && pv.uiVal > 0) {
                canvas_w = pv.uiVal;
            }
            PropVariantClear(&pv);
            if (SUCCEEDED(global_meta->GetMetadataByName(L"/logscrdesc/Height", &pv)) && pv.vt == VT_UI2 && pv.uiVal > 0) {
                canvas_h = pv.uiVal;
            }
            PropVariantClear(&pv);
        }
        ComPtr<IWICMetadataQueryReader> fmeta;
        if (SUCCEEDED(frame->GetMetadataQueryReader(&fmeta))) {
            PROPVARIANT pv;
            PropVariantInit(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/imgdesc/Left", &pv)) && pv.vt == VT_UI2) fx = pv.uiVal;
            PropVariantClear(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/imgdesc/Top", &pv)) && pv.vt == VT_UI2) fy = pv.uiVal;
            PropVariantClear(&pv);
        }
        if (canvas_w != w || canvas_h != h || fx != 0 || fy != 0) {
            ImageBuffer full = ImageBuffer::allocate(static_cast<int>(canvas_w), static_cast<int>(canvas_h), true);
            if (!full.empty()) {
                for (UINT y = 0; y < h && (fy + y) < canvas_h; ++y) {
                    UINT copy_w = std::min(w, (fx < canvas_w) ? (canvas_w - fx) : 0u);
                    if (copy_w > 0) {
                        std::memcpy(
                            full.pixels.data() + static_cast<size_t>(fy + y) * full.stride + static_cast<size_t>(fx) * 4,
                            buf.pixels.data() + static_cast<size_t>(y) * buf.stride,
                            static_cast<size_t>(copy_w) * 4);
                    }
                }
                buf = std::move(full);
            }
        }
    }

    buf.has_alpha = check_any_translucent(buf);
    if (!buf.has_alpha) {
        info.color_mode = "RGB";
    } else {
        info.color_mode = "RGBA";
    }

    info.icc_profile = read_frame_icc(factory.Get(), frame.Get());
    if (!raw_straight_no_icc && !info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    // Extract EXIF (JPEG APP1, PNG eXIf, or TIFF direct)
    int orientation = 1;
    if (container_guid == GUID_ContainerFormatJpeg) {
        info.raw_exif_tiff = extract_jpeg_exif_raw(bytes);
        auto ex = extract_jpeg_exif(bytes);
        orientation = ex.orientation;
        info.exif_info = std::move(ex.summary);
    } else if (container_guid == GUID_ContainerFormatPng) {
        info.raw_exif_tiff = extract_png_exif_raw(bytes);
        if (!info.raw_exif_tiff.empty()) {
            auto ex = parse_exif_tiff(info.raw_exif_tiff);
            orientation = ex.orientation;
            info.exif_info = std::move(ex.summary);
        }
    } else if (container_guid == GUID_ContainerFormatTiff) {
        auto ex = parse_exif_tiff(bytes);
        orientation = ex.orientation;
        info.exif_info = std::move(ex.summary);
    }

    if (orientation >= 2 && orientation <= 8) {
        buf = apply_exif_orientation(buf, orientation);
    }

    info.image = std::move(buf);
    return info;
}

std::vector<AnimationFrame> decode_gif_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes,
    bool* out_complete
) {
    if (out_complete) *out_complete = false;
    std::vector<AnimationFrame> frames;
    if (bytes.empty()) return frames;

    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) return frames;

    ComPtr<IWICStream> stream;
    if (FAILED(factory->CreateStream(&stream)) ||
        FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(bytes.data()), static_cast<DWORD>(bytes.size())))) {
        return frames;
    }

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder))) {
        return frames;
    }

    UINT count = 0;
    if (FAILED(decoder->GetFrameCount(&count)) || count == 0) return frames;

    UINT canvas_w = 0, canvas_h = 0;
    ComPtr<IWICMetadataQueryReader> global_meta;
    if (SUCCEEDED(decoder->GetMetadataQueryReader(&global_meta))) {
        PROPVARIANT pv;
        PropVariantInit(&pv);
        if (SUCCEEDED(global_meta->GetMetadataByName(L"/logscrdesc/Width", &pv)) && pv.vt == VT_UI2) {
            canvas_w = pv.uiVal;
        }
        PropVariantClear(&pv);
        if (SUCCEEDED(global_meta->GetMetadataByName(L"/logscrdesc/Height", &pv)) && pv.vt == VT_UI2) {
            canvas_h = pv.uiVal;
        }
        PropVariantClear(&pv);
    }

    ComPtr<IWICBitmapFrameDecode> first_frame;
    if (SUCCEEDED(decoder->GetFrame(0, &first_frame))) {
        UINT fw = 0, fh = 0;
        if (SUCCEEDED(first_frame->GetSize(&fw, &fh))) {
            if (canvas_w == 0) canvas_w = fw;
            if (canvas_h == 0) canvas_h = fh;
        }
    }
    if (canvas_w == 0 || canvas_h == 0) return frames;

    ImageBuffer canvas = ImageBuffer::allocate(static_cast<int>(canvas_w), static_cast<int>(canvas_h), true);
    if (canvas.empty()) return frames;
    ImageBuffer saved_prev = canvas;
    const size_t frame_bytes = canvas.byte_size();
    size_t total_bytes = 0;
    bool hit_budget = false;

    for (UINT i = 0; i < count; ++i) {
        if (!frames.empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes) {
            hit_budget = true;
            break;
        }

        ComPtr<IWICBitmapFrameDecode> frame;
        if (FAILED(decoder->GetFrame(i, &frame))) break;

        UINT fx = 0, fy = 0, fw = 0, fh = 0;
        frame->GetSize(&fw, &fh);
        uint32_t delay_ms = 100;
        uint8_t disposal = 0;

        ComPtr<IWICMetadataQueryReader> fmeta;
        if (SUCCEEDED(frame->GetMetadataQueryReader(&fmeta))) {
            PROPVARIANT pv;
            PropVariantInit(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/imgdesc/Left", &pv)) && pv.vt == VT_UI2) fx = pv.uiVal;
            PropVariantClear(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/imgdesc/Top", &pv)) && pv.vt == VT_UI2) fy = pv.uiVal;
            PropVariantClear(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/grctlext/Delay", &pv)) && pv.vt == VT_UI2) {
                delay_ms = static_cast<uint32_t>(pv.uiVal) * 10u;
                if (delay_ms <= 10u) delay_ms = 100u;
            }
            PropVariantClear(&pv);
            if (SUCCEEDED(fmeta->GetMetadataByName(L"/grctlext/Disposal", &pv)) && pv.vt == VT_UI1) {
                disposal = pv.bVal;
            }
            PropVariantClear(&pv);
        }

        if (disposal == 3) {
            saved_prev = canvas;
        }

        ComPtr<IWICFormatConverter> conv;
        if (SUCCEEDED(factory->CreateFormatConverter(&conv)) &&
            SUCCEEDED(conv->Initialize(
                frame.Get(), GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
            ImageBuffer fbuf = ImageBuffer::allocate(static_cast<int>(fw), static_cast<int>(fh), true);
            if (!fbuf.empty() &&
                SUCCEEDED(conv->CopyPixels(nullptr, static_cast<UINT>(fbuf.stride), static_cast<UINT>(fbuf.pixels.size()), fbuf.pixels.data()))) {
                for (UINT y = 0; y < fh; ++y) {
                    UINT cy = fy + y;
                    if (cy >= canvas_h) break;
                    const uint8_t* srow = fbuf.pixels.data() + static_cast<size_t>(y) * fbuf.stride;
                    uint8_t* drow = canvas.pixels.data() + static_cast<size_t>(cy) * canvas.stride;
                    for (UINT x = 0; x < fw; ++x) {
                        UINT cx = fx + x;
                        if (cx >= canvas_w) break;
                        const uint8_t* sp = srow + x * 4;
                        uint8_t* dp = drow + cx * 4;
                        const uint32_t sa = sp[3];
                        if (sa == 255) {
                            std::memcpy(dp, sp, 4);
                        } else if (sa > 0) {
                            const uint32_t inv_a = 255 - sa;
                            dp[0] = static_cast<uint8_t>(std::min<uint32_t>(255, sp[0] + (dp[0] * inv_a + 127) / 255));
                            dp[1] = static_cast<uint8_t>(std::min<uint32_t>(255, sp[1] + (dp[1] * inv_a + 127) / 255));
                            dp[2] = static_cast<uint8_t>(std::min<uint32_t>(255, sp[2] + (dp[2] * inv_a + 127) / 255));
                            dp[3] = static_cast<uint8_t>(std::min<uint32_t>(255, sa + (dp[3] * inv_a + 127) / 255));
                        }
                    }
                }
            }
        }

        AnimationFrame af;
        af.image = canvas;
        af.delay_ms = delay_ms;
        total_bytes += af.image.byte_size();
        frames.push_back(std::move(af));

        if (disposal == 2) {
            for (UINT y = 0; y < fh && (fy + y) < canvas_h; ++y) {
                uint8_t* drow = canvas.pixels.data() + static_cast<size_t>(fy + y) * canvas.stride;
                UINT max_x = std::min(canvas_w, fx + fw);
                if (fx < max_x) {
                    std::memset(drow + fx * 4, 0, static_cast<size_t>(max_x - fx) * 4);
                }
            }
        } else if (disposal == 3) {
            canvas = saved_prev;
        }
    }

    if (out_complete) *out_complete = !hit_budget;
    return frames;
}

bool encode_wic_bytes(
    const ImageBuffer& img,
    std::wstring_view ext,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool input_is_straight
) {
    if (img.empty()) {
        error = "No image data to save.";
        return false;
    }

    const std::wstring lower = to_lower_ascii(ext);
    if (lower == L".ico") {
        return encode_ico_png(img, input_is_straight, out_bytes, error);
    }

    GUID container{};
    bool needs_flatten = false;
    if (lower == L".png") { container = GUID_ContainerFormatPng; }
    else if (lower == L".jpg" || lower == L".jpeg" || lower == L".jfif") { container = GUID_ContainerFormatJpeg; needs_flatten = true; }
    else if (lower == L".bmp") { container = GUID_ContainerFormatBmp; needs_flatten = true; }
    else if (lower == L".tif" || lower == L".tiff") { container = GUID_ContainerFormatTiff; }
    else if (lower == L".gif") { container = GUID_ContainerFormatGif; }
    else {
        error = "Unsupported WIC output format.";
        return false;
    }

    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) {
        error = "Could not initialize WIC encoder.";
        return false;
    }

    ComPtr<IStream> mem_stream;
    if (FAILED(::CreateStreamOnHGlobal(nullptr, TRUE, &mem_stream))) {
        error = "Could not allocate output memory stream.";
        return false;
    }

    ComPtr<IWICBitmapEncoder> encoder;
    if (FAILED(factory->CreateEncoder(container, nullptr, &encoder)) ||
        FAILED(encoder->Initialize(mem_stream.Get(), WICBitmapEncoderNoCache))) {
        error = "Could not initialize WIC encoder for format.";
        return false;
    }

    ComPtr<IWICBitmapFrameEncode> frame;
    ComPtr<IPropertyBag2> props;
    if (FAILED(encoder->CreateNewFrame(&frame, &props))) {
        error = "Could not create WIC encoder frame.";
        return false;
    }

    if (props) {
        if (container == GUID_ContainerFormatJpeg) {
            const float q = static_cast<float>(std::clamp(quality, 1, 100)) / 100.0f;
            PROPBAG2 opt{};
            opt.pstrName = const_cast<LPOLESTR>(L"ImageQuality");
            VARIANT var;
            VariantInit(&var);
            var.vt = VT_R4;
            var.fltVal = q;
            props->Write(1, &opt, &var);

            if (quality >= 90) {
                PROPBAG2 sub{};
                sub.pstrName = const_cast<LPOLESTR>(L"JpegYCrCbSubsampling");
                VARIANT svar;
                VariantInit(&svar);
                svar.vt = VT_UI1;
                svar.bVal = WICJpegYCrCbSubsampling444;
                props->Write(1, &sub, &svar);
            }
        } else if (container == GUID_ContainerFormatTiff) {
            PROPBAG2 opt{};
            opt.pstrName = const_cast<LPOLESTR>(L"TiffCompressionMethod");
            VARIANT var;
            VariantInit(&var);
            var.vt = VT_UI1;
            var.bVal = WICTiffCompressionZIP;
            props->Write(1, &opt, &var);
        }
    }

    if (FAILED(frame->Initialize(props.Get())) ||
        FAILED(frame->SetSize(static_cast<UINT>(img.width), static_cast<UINT>(img.height)))) {
        error = "Could not configure WIC encoder frame.";
        return false;
    }

    if (!icc_profile.empty() && container != GUID_ContainerFormatBmp && container != GUID_ContainerFormatGif) {
        ComPtr<IWICColorContext> ctx;
        if (SUCCEEDED(factory->CreateColorContext(&ctx)) &&
            SUCCEEDED(ctx->InitializeFromMemory(icc_profile.data(), static_cast<UINT>(icc_profile.size())))) {
            IWICColorContext* raw = ctx.Get();
            frame->SetColorContexts(1, &raw);
        }
    }

    ImageBuffer flattened_owned;
    const ImageBuffer* src_ptr = &img;
    if (needs_flatten && img.has_alpha) {
        flattened_owned = flatten_alpha_white(img);
        if (flattened_owned.empty()) {
            error = "Unable to allocate buffer for alpha flattening.";
            return false;
        }
        src_ptr = &flattened_owned;
    }
    const ImageBuffer& src = *src_ptr;

    WICPixelFormatGUID desired_fmt = (needs_flatten || !src.has_alpha)
                                         ? GUID_WICPixelFormat24bppBGR
                                         : GUID_WICPixelFormat32bppBGRA;
    WICPixelFormatGUID actual_fmt = desired_fmt;
    frame->SetPixelFormat(&actual_fmt);

    std::vector<uint8_t> straight_bgra;
    const uint8_t* src_pixels = src.pixels.data();
    size_t src_bytes = src.pixels.size();
    if (!input_is_straight && src.has_alpha && !needs_flatten) {
        unpremultiply_bgra_to_bgra(src, straight_bgra);
        src_pixels = straight_bgra.data();
        src_bytes = straight_bgra.size();
    }

    ComPtr<IWICBitmap> src_bmp;
    if (FAILED(factory->CreateBitmapFromMemory(
            static_cast<UINT>(src.width),
            static_cast<UINT>(src.height),
            GUID_WICPixelFormat32bppBGRA,
            static_cast<UINT>(src.stride),
            static_cast<UINT>(src_bytes),
            const_cast<BYTE*>(src_pixels),
            &src_bmp))) {
        error = "Could not create source bitmap for WIC encoding.";
        return false;
    }

    // For GIF output, generate an adaptive 256-color palette for much better color fidelity
    if (container == GUID_ContainerFormatGif) {
        ComPtr<IWICPalette> pal;
        if (SUCCEEDED(factory->CreatePalette(&pal)) &&
            SUCCEEDED(pal->InitializeFromBitmap(src_bmp.Get(), 256, src.has_alpha ? TRUE : FALSE))) {
            frame->SetPalette(pal.Get());
        }
    }

    if (FAILED(frame->WriteSource(src_bmp.Get(), nullptr)) ||
        FAILED(frame->Commit()) ||
        FAILED(encoder->Commit())) {
        error = "WIC encoder failed to commit image data.";
        return false;
    }

    // Use IStream::Stat to get EXACT written byte count (never GlobalSize, which includes heap slack!)
    STATSTG stat{};
    if (FAILED(mem_stream->Stat(&stat, STATFLAG_NONAME)) || stat.cbSize.QuadPart == 0) {
        error = "Encoded image stream is empty.";
        return false;
    }
    HGLOBAL hMem = nullptr;
    if (FAILED(::GetHGlobalFromStream(mem_stream.Get(), &hMem)) || !hMem) {
        error = "Could not read encoded memory stream.";
        return false;
    }
    const SIZE_T exact_len = std::min<SIZE_T>(static_cast<SIZE_T>(stat.cbSize.QuadPart), ::GlobalSize(hMem));
    const void* locked = ::GlobalLock(hMem);
    if (!locked || exact_len == 0) {
        if (locked) ::GlobalUnlock(hMem);
        error = "Encoded image stream is empty.";
        return false;
    }
    out_bytes.resize(exact_len);
    std::memcpy(out_bytes.data(), locked, exact_len);
    ::GlobalUnlock(hMem);

    // Preserve normalized EXIF inside JPEG (after JFIF APP0) or PNG (eXIf chunk)
    if (container == GUID_ContainerFormatJpeg && !exif_tiff.empty() && out_bytes.size() >= 4 &&
        out_bytes[0] == 0xFF && out_bytes[1] == 0xD8 && exif_tiff.size() + 8 <= 65535) {
        auto norm_exif = normalize_exif_orientation_to_1(exif_tiff);
        const uint16_t seg_len = static_cast<uint16_t>(norm_exif.size() + 8);
        const size_t ins_off = jpeg_app1_insert_offset(out_bytes);
        std::vector<uint8_t> with_exif;
        with_exif.reserve(out_bytes.size() + seg_len + 2);
        with_exif.insert(with_exif.end(), out_bytes.begin(), out_bytes.begin() + static_cast<std::ptrdiff_t>(ins_off));
        with_exif.push_back(0xFF);
        with_exif.push_back(0xE1);
        with_exif.push_back(static_cast<uint8_t>((seg_len >> 8) & 0xFF));
        with_exif.push_back(static_cast<uint8_t>(seg_len & 0xFF));
        const char hdr[6] = {'E', 'x', 'i', 'f', '\0', '\0'};
        with_exif.insert(with_exif.end(), hdr, hdr + 6);
        with_exif.insert(with_exif.end(), norm_exif.begin(), norm_exif.end());
        with_exif.insert(with_exif.end(), out_bytes.begin() + static_cast<std::ptrdiff_t>(ins_off), out_bytes.end());
        out_bytes = std::move(with_exif);
    } else if (container == GUID_ContainerFormatPng && !exif_tiff.empty()) {
        insert_png_exif_chunk(out_bytes, exif_tiff);
    }

    return true;
}

int probe_wic_frame_count(std::span<const uint8_t> bytes) {
    if (bytes.empty()) return 0;
    ComInitGuard com;
    auto factory = create_wic_factory();
    if (!factory) return 0;
    ComPtr<IWICStream> stream;
    if (FAILED(factory->CreateStream(&stream)) ||
        FAILED(stream->InitializeFromMemory(const_cast<BYTE*>(bytes.data()), static_cast<DWORD>(bytes.size())))) {
        return 0;
    }
    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder))) {
        return 0;
    }
    UINT count = 0;
    decoder->GetFrameCount(&count);
    return static_cast<int>(count);
}

} // namespace viewra
