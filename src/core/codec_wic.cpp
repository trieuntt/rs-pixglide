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

bool pixel_format_has_alpha(const WICPixelFormatGUID& fmt) {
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

bool check_any_translucent(const ImageBuffer& buf) {
    const size_t total = static_cast<size_t>(buf.width) * static_cast<size_t>(buf.height);
    for (size_t i = 0; i < total; ++i) {
        if (buf.pixels[i * 4 + 3] < 255) return true;
    }
    return false;
}

bool encode_ico_png(const ImageBuffer& img, std::vector<uint8_t>& out_bytes, std::string& error) {
    ImageBuffer scaled = img;
    int max_dim = std::max(img.width, img.height);
    if (max_dim > 256) {
        double ratio = 256.0 / static_cast<double>(max_dim);
        int nw = std::max(1, static_cast<int>(std::llround(img.width * ratio)));
        int nh = std::max(1, static_cast<int>(std::llround(img.height * ratio)));
        scaled = resize_buffer_lanczos3(img, nw, nh);
    }

    std::vector<uint8_t> payload;
    if (scaled.width >= 256 || scaled.height >= 256) {
        if (!encode_wic_bytes(scaled, L".png", 92, {}, {}, payload, error)) {
            return false;
        }
    } else {
        // Standard 32-bit BGRA DIB ICO frame (BITMAPINFOHEADER + bottom-up XOR + 1-bit AND mask)
        // Guarantees universal Windows WIC + Explorer decoding for all sizes < 256px.
        std::vector<uint8_t> straight_bgra;
        unpremultiply_bgra_to_bgra(scaled, straight_bgra);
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
            const uint8_t* srow = straight_bgra.data() + static_cast<size_t>(src_y) * static_cast<size_t>(w) * 4;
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

} // namespace

bool is_srgb_icc_profile(std::span<const uint8_t> icc_profile) {
    if (icc_profile.size() < 128) return false;
    // Fast heuristic: check ICC description text for standard sRGB identifiers and not Display P3 / AdobeRGB
    std::string_view sv(reinterpret_cast<const char*>(icc_profile.data()), icc_profile.size());
    auto contains_icase = [&](std::string_view needle) {
        auto it = std::search(
            sv.begin(), sv.end(), needle.begin(), needle.end(),
            [](char a, char b) {
                if (a >= 'A' && a <= 'Z') a = static_cast<char>(a - 'A' + 'a');
                if (b >= 'A' && b <= 'Z') b = static_cast<char>(b - 'A' + 'a');
                return a == b;
            });
        return it != sv.end();
    };
    if (contains_icase("display p3") || contains_icase("adobe rgb") || contains_icase("prophoto")) {
        return false;
    }
    return contains_icase("srgb");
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

    // Color transform operates cleanly on straight BGRA, then re-premultiply if needed
    std::vector<uint8_t> straight;
    if (buf.has_alpha) {
        unpremultiply_bgra_to_bgra(buf, straight);
    } else {
        straight = buf.pixels;
    }

    ComPtr<IWICBitmap> src_bmp;
    if (FAILED(factory->CreateBitmapFromMemory(
            static_cast<UINT>(buf.width),
            static_cast<UINT>(buf.height),
            GUID_WICPixelFormat32bppBGRA,
            static_cast<UINT>(buf.stride),
            static_cast<UINT>(straight.size()),
            straight.data(),
            &src_bmp))) {
        return;
    }

    ComPtr<IWICColorTransform> xform;
    if (FAILED(factory->CreateColorTransformer(&xform))) return;
    if (FAILED(xform->Initialize(src_bmp.Get(), src_ctx.Get(), dst_ctx.Get(), GUID_WICPixelFormat32bppPBGRA))) {
        return;
    }

    std::vector<uint8_t> converted(buf.pixels.size());
    if (SUCCEEDED(xform->CopyPixels(nullptr, static_cast<UINT>(buf.stride), static_cast<UINT>(converted.size()), converted.data()))) {
        if (!buf.has_alpha) {
            const size_t total = static_cast<size_t>(buf.width) * static_cast<size_t>(buf.height);
            for (size_t i = 0; i < total; ++i) {
                converted[i * 4 + 3] = 255;
            }
        }
        buf.pixels = std::move(converted);
    }
}

WicDecodedInfo decode_wic_memory(std::span<const uint8_t> bytes, std::wstring_view ext_hint) {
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
    const bool src_may_have_alpha = pixel_format_has_alpha(src_fmt);
    info.color_mode = src_may_have_alpha ? "RGBA" : "RGB";

    ComPtr<IWICFormatConverter> converter;
    if (FAILED(factory->CreateFormatConverter(&converter)) ||
        FAILED(converter->Initialize(
            frame.Get(),
            GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            nullptr,
            0.0,
            WICBitmapPaletteTypeCustom))) {
        info.error = "Unable to convert image pixel format.";
        return info;
    }

    ImageBuffer buf = ImageBuffer::allocate(static_cast<int>(w), static_cast<int>(h), src_may_have_alpha);
    if (FAILED(converter->CopyPixels(
            nullptr,
            static_cast<UINT>(buf.stride),
            static_cast<UINT>(buf.pixels.size()),
            buf.pixels.data()))) {
        info.error = "Unable to copy decoded pixels.";
        return info;
    }

    buf.has_alpha = src_may_have_alpha && check_any_translucent(buf);
    if (!buf.has_alpha) {
        info.color_mode = "RGB";
    }

    info.icc_profile = read_frame_icc(factory.Get(), frame.Get());
    if (!info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    // Extract EXIF (JPEG APP1 or TIFF direct)
    int orientation = 1;
    if (container_guid == GUID_ContainerFormatJpeg) {
        info.raw_exif_tiff = extract_jpeg_exif_raw(bytes);
        auto ex = extract_jpeg_exif(bytes);
        orientation = ex.orientation;
        info.exif_info = std::move(ex.summary);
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

std::vector<AnimationFrame> decode_gif_animation_frames(std::span<const uint8_t> bytes) {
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

    // Logical screen dimensions from container metadata (fallback to frame 0 size)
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
    ImageBuffer saved_prev = canvas;

    for (UINT i = 0; i < count; ++i) {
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
            if (SUCCEEDED(conv->CopyPixels(nullptr, static_cast<UINT>(fbuf.stride), static_cast<UINT>(fbuf.pixels.size()), fbuf.pixels.data()))) {
                // Alpha-composite fbuf onto canvas at (fx, fy)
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
        frames.push_back(std::move(af));

        // Apply post-frame disposal
        if (disposal == 2) {
            // Clear frame rect to transparent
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

    return frames;
}

bool encode_wic_bytes(
    const ImageBuffer& img,
    std::wstring_view ext,
    int quality,
    std::span<const uint8_t> icc_srgb,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
) {
    if (img.empty()) {
        error = "No image data to save.";
        return false;
    }

    const std::wstring lower = to_lower_ascii(ext);
    if (lower == L".ico") {
        return encode_ico_png(img, out_bytes, error);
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

    if (!icc_srgb.empty() && container != GUID_ContainerFormatBmp && container != GUID_ContainerFormatGif) {
        ComPtr<IWICColorContext> ctx;
        if (SUCCEEDED(factory->CreateColorContext(&ctx)) &&
            SUCCEEDED(ctx->InitializeFromMemory(icc_srgb.data(), static_cast<UINT>(icc_srgb.size())))) {
            IWICColorContext* raw = ctx.Get();
            frame->SetColorContexts(1, &raw);
        }
    }

    ImageBuffer src = needs_flatten ? flatten_alpha_white(img) : img;
    WICPixelFormatGUID desired_fmt = (needs_flatten || !src.has_alpha)
                                         ? GUID_WICPixelFormat24bppBGR
                                         : GUID_WICPixelFormat32bppBGRA;
    WICPixelFormatGUID actual_fmt = desired_fmt;
    frame->SetPixelFormat(&actual_fmt);

    std::vector<uint8_t> straight_bgra;
    unpremultiply_bgra_to_bgra(src, straight_bgra);

    ComPtr<IWICBitmap> src_bmp;
    if (FAILED(factory->CreateBitmapFromMemory(
            static_cast<UINT>(src.width),
            static_cast<UINT>(src.height),
            GUID_WICPixelFormat32bppBGRA,
            static_cast<UINT>(src.stride),
            static_cast<UINT>(straight_bgra.size()),
            straight_bgra.data(),
            &src_bmp))) {
        error = "Could not create source bitmap for WIC encoding.";
        return false;
    }

    if (FAILED(frame->WriteSource(src_bmp.Get(), nullptr)) ||
        FAILED(frame->Commit()) ||
        FAILED(encoder->Commit())) {
        error = "WIC encoder failed to commit image data.";
        return false;
    }

    HGLOBAL hMem = nullptr;
    if (FAILED(::GetHGlobalFromStream(mem_stream.Get(), &hMem)) || !hMem) {
        error = "Could not read encoded memory stream.";
        return false;
    }
    const SIZE_T byte_len = ::GlobalSize(hMem);
    const void* locked = ::GlobalLock(hMem);
    if (!locked || byte_len == 0) {
        if (locked) ::GlobalUnlock(hMem);
        error = "Encoded image stream is empty.";
        return false;
    }
    out_bytes.resize(byte_len);
    std::memcpy(out_bytes.data(), locked, byte_len);
    ::GlobalUnlock(hMem);

    // Preserve normalized EXIF APP1 inside JPEG output if provided
    if (container == GUID_ContainerFormatJpeg && !exif_tiff.empty() && out_bytes.size() >= 4 &&
        out_bytes[0] == 0xFF && out_bytes[1] == 0xD8 && exif_tiff.size() + 8 <= 65535) {
        auto norm_exif = normalize_exif_orientation_to_1(exif_tiff);
        const uint16_t seg_len = static_cast<uint16_t>(norm_exif.size() + 8);
        std::vector<uint8_t> with_exif;
        with_exif.reserve(out_bytes.size() + seg_len + 2);
        with_exif.push_back(0xFF);
        with_exif.push_back(0xD8);
        with_exif.push_back(0xFF);
        with_exif.push_back(0xE1);
        with_exif.push_back(static_cast<uint8_t>((seg_len >> 8) & 0xFF));
        with_exif.push_back(static_cast<uint8_t>(seg_len & 0xFF));
        const char hdr[6] = {'E', 'x', 'i', 'f', '\0', '\0'};
        with_exif.insert(with_exif.end(), hdr, hdr + 6);
        with_exif.insert(with_exif.end(), norm_exif.begin(), norm_exif.end());
        with_exif.insert(with_exif.end(), out_bytes.begin() + 2, out_bytes.end());
        out_bytes = std::move(with_exif);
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
