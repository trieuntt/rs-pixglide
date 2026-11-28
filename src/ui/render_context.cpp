#include "ui/render_context.hpp"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <numbers>

using Microsoft::WRL::ComPtr;

namespace viewra::ui {
namespace {

uint64_t make_format_key(
    float size_dip,
    DWRITE_FONT_WEIGHT weight,
    DWRITE_TEXT_ALIGNMENT text_align,
    DWRITE_PARAGRAPH_ALIGNMENT para_align,
    bool ellipsis
) noexcept {
    const uint64_t sz = static_cast<uint64_t>(std::max(1, static_cast<int>(std::lround(size_dip * 10.0f))));
    const uint64_t wt = static_cast<uint64_t>(weight) & 0xFFFFu;
    const uint64_t ta = static_cast<uint64_t>(text_align) & 0xFFu;
    const uint64_t pa = static_cast<uint64_t>(para_align) & 0xFFu;
    const uint64_t el = ellipsis ? 1ULL : 0ULL;
    return (sz << 33) | (wt << 17) | (ta << 9) | (pa << 1) | el;
}

} // namespace

bool RenderContext::initialize() {
    if (!d2d_factory_) {
        D2D1_FACTORY_OPTIONS opts{};
        if (FAILED(::D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, __uuidof(ID2D1Factory6), &opts, &d2d_factory_))) {
            return false;
        }
        init_shared_factory_resources();
    }
    if (!dwrite_factory_) {
        if (FAILED(::DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory3), &dwrite_factory_))) {
            return false;
        }
        // Prefer classic TrueType-hinted "Segoe UI" over unhinted variable fonts so small UI text
        // (11-14 DIP) snaps cleanly to the pixel grid on 100%-125% DPI monitors (matching native Win32/Explorer).
        font_family_ = L"Segoe UI";
        ComPtr<IDWriteFontCollection> coll;
        if (SUCCEEDED(dwrite_factory_->GetSystemFontCollection(&coll)) && coll) {
            UINT32 idx = 0;
            BOOL exists = FALSE;
            if (FAILED(coll->FindFamilyName(L"Segoe UI", &idx, &exists)) || !exists) {
                if (SUCCEEDED(coll->FindFamilyName(L"Segoe UI Variable Text", &idx, &exists)) && exists) {
                    font_family_ = L"Segoe UI Variable Text";
                }
            }
        }
    }
    return recreate_device();
}

void RenderContext::init_shared_factory_resources() {
    if (!d2d_factory_) return;
    if (!round_stroke_) {
        D2D1_STROKE_STYLE_PROPERTIES sp = D2D1::StrokeStyleProperties(D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND);
        d2d_factory_->CreateStrokeStyle(sp, nullptr, 0, &round_stroke_);
    }
    if (!spinner_arc_) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(d2d_factory_->CreatePathGeometry(&spinner_arc_)) && SUCCEEDED(spinner_arc_->Open(&sink))) {
            constexpr float r = 12.0f;
            const float a1 = 105.0f * (std::numbers::pi_v<float> / 180.0f);
            D2D1_POINT_2F p0{r, 0.0f};
            D2D1_POINT_2F p1{r * std::cos(a1), r * std::sin(a1)};
            sink->BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddArc(D2D1::ArcSegment(p1, D2D1::SizeF(r, r), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            sink->Close();
        }
    }
}

bool RenderContext::recreate_device() {
    d2d_device_.Reset();
    dxgi_device_.Reset();
    d3d_context_.Reset();
    d3d_device_.Reset();

    const UINT flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    const D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    };

    HRESULT hr = ::D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
        levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
        &d3d_device_, nullptr, &d3d_context_);
    if (FAILED(hr)) {
        hr = ::D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
            levels, ARRAYSIZE(levels), D3D11_SDK_VERSION,
            &d3d_device_, nullptr, &d3d_context_);
        if (FAILED(hr)) return false;
    }

    if (FAILED(d3d_device_.As(&dxgi_device_))) return false;
    if (FAILED(d2d_factory_->CreateDevice(dxgi_device_.Get(), &d2d_device_))) return false;
    ++device_generation_;
    return true;
}

uint64_t RenderContext::add_device_lost_listener(DeviceLostCallbacks cb) {
    const uint64_t id = next_listener_id_++;
    listeners_.emplace_back(id, std::move(cb));
    return id;
}

void RenderContext::remove_device_lost_listener(uint64_t id) {
    listeners_.erase(
        std::remove_if(listeners_.begin(), listeners_.end(), [id](const auto& item) { return item.first == id; }),
        listeners_.end());
}

bool RenderContext::recover_device_lost(uint64_t seen_generation) {
    if (recovering_) return valid();
    if (seen_generation < device_generation_ && valid()) {
        // Another window already recreated the shared device; caller only needs to rebuild its own target.
        return true;
    }

    recovering_ = true;
    auto snapshot = listeners_;
    for (auto& [_, cb] : snapshot) {
        if (cb.on_release) cb.on_release();
    }

    const bool ok = recreate_device();

    if (ok) {
        auto restore_snap = listeners_;
        for (auto& [_, cb] : restore_snap) {
            if (cb.on_restore) cb.on_restore();
        }
    }
    recovering_ = false;
    return ok;
}

void RenderContext::apply_crisp_text_params(
    ID2D1DeviceContext5* dc,
    HWND hwnd,
    float dpi,
    bool opaque_target
) const {
    if (!dc || !dwrite_factory_) return;

    HMONITOR mon = (hwnd && ::IsWindow(hwnd))
                       ? ::MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
                       : ::MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);

    ComPtr<IDWriteRenderingParams> base_params;
    if (mon) {
        dwrite_factory_->CreateMonitorRenderingParams(mon, &base_params);
    }
    if (!base_params) {
        dwrite_factory_->CreateRenderingParams(&base_params);
    }

    const float gamma = base_params ? base_params->GetGamma() : 1.8f;
    const float contrast = std::max(0.65f, base_params ? base_params->GetEnhancedContrast() : 0.5f);
    const float ct_level = opaque_target ? std::max(0.85f, base_params ? base_params->GetClearTypeLevel() : 1.0f) : 0.0f;
    const DWRITE_PIXEL_GEOMETRY geom =
        opaque_target
            ? ((base_params && base_params->GetPixelGeometry() != DWRITE_PIXEL_GEOMETRY_FLAT)
                   ? base_params->GetPixelGeometry()
                   : DWRITE_PIXEL_GEOMETRY_RGB)
            : DWRITE_PIXEL_GEOMETRY_FLAT;

    // At 100%-125% DPI (<=120 DPI), GDI_NATURAL aligns glyph stems strictly to the pixel grid
    // for razor-sharp text matching native Win32/Explorer/IrfanView. At 150%+ HiDPI, NATURAL_SYMMETRIC
    // yields crisp proportional rendering without distortion.
    const DWRITE_RENDERING_MODE mode =
        opaque_target
            ? ((dpi <= 120.5f) ? DWRITE_RENDERING_MODE_CLEARTYPE_GDI_NATURAL
                               : DWRITE_RENDERING_MODE_CLEARTYPE_NATURAL_SYMMETRIC)
            : DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC;

    ComPtr<IDWriteRenderingParams> custom;
    if (SUCCEEDED(dwrite_factory_->CreateCustomRenderingParams(gamma, contrast, ct_level, geom, mode, &custom)) && custom) {
        dc->SetTextRenderingParams(custom.Get());
    }
    dc->SetTextAntialiasMode(opaque_target ? D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE : D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
}

bool RenderContext::bind_backbuffer(WindowRenderTarget& target) {
    ComPtr<IDXGISurface> surface;
    if (FAILED(target.swap_chain->GetBuffer(0, IID_PPV_ARGS(&surface)))) return false;

    // Opaque HWND swap chain uses DXGI_ALPHA_MODE_IGNORE; match with D2D1_ALPHA_MODE_IGNORE
    D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
        target.dpi,
        target.dpi);

    if (FAILED(target.dc->CreateBitmapFromDxgiSurface(surface.Get(), &props, &target.target_bitmap))) {
        return false;
    }
    target.dc->SetTarget(target.target_bitmap.Get());
    target.dc->SetDpi(target.dpi, target.dpi);
    apply_crisp_text_params(target.dc.Get(), target.hwnd, target.dpi, /*opaque_target=*/true);
    return true;
}

bool RenderContext::create_window_target(
    HWND hwnd,
    uint32_t px_w,
    uint32_t px_h,
    float dpi,
    WindowRenderTarget& out
) {
    out.reset();
    if (!valid() || !hwnd) return false;

    ComPtr<IDXGIAdapter> adapter;
    ComPtr<IDXGIFactory2> factory;
    if (FAILED(dxgi_device_->GetAdapter(&adapter)) || FAILED(adapter->GetParent(IID_PPV_ARGS(&factory)))) {
        return false;
    }

    const uint32_t safe_w = std::max<uint32_t>(1, px_w);
    const uint32_t safe_h = std::max<uint32_t>(1, px_h);

    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = safe_w;
    desc.Height = safe_h;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 2;
    desc.Scaling = DXGI_SCALING_NONE;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;

    HRESULT hr = factory->CreateSwapChainForHwnd(d3d_device_.Get(), hwnd, &desc, nullptr, nullptr, &out.swap_chain);
    if (FAILED(hr)) {
        desc.Scaling = DXGI_SCALING_STRETCH;
        desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        hr = factory->CreateSwapChainForHwnd(d3d_device_.Get(), hwnd, &desc, nullptr, nullptr, &out.swap_chain);
        if (FAILED(hr)) return false;
    }
    factory->MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);

    if (FAILED(d2d_device_->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, &out.dc))) {
        out.reset();
        return false;
    }

    out.hwnd = hwnd;
    out.pixel_width = safe_w;
    out.pixel_height = safe_h;
    out.dpi = std::max(96.0f, dpi);
    out.device_generation = device_generation_;
    if (!bind_backbuffer(out)) {
        out.reset();
        return false;
    }
    return true;
}

bool RenderContext::resize_window_target(
    WindowRenderTarget& target,
    uint32_t px_w,
    uint32_t px_h,
    float dpi
) {
    if (!target.swap_chain || !target.dc) return false;
    const uint32_t safe_w = std::max<uint32_t>(1, px_w);
    const uint32_t safe_h = std::max<uint32_t>(1, px_h);
    const float safe_dpi = std::max(96.0f, dpi);

    if (safe_w == target.pixel_width && safe_h == target.pixel_height && std::abs(safe_dpi - target.dpi) < 0.01f) {
        return true;
    }

    target.dc->SetTarget(nullptr);
    target.target_bitmap.Reset();

    if (safe_w != target.pixel_width || safe_h != target.pixel_height) {
        HRESULT hr = target.swap_chain->ResizeBuffers(0, safe_w, safe_h, DXGI_FORMAT_UNKNOWN, 0);
        if (FAILED(hr)) return false;
        target.pixel_width = safe_w;
        target.pixel_height = safe_h;
    }
    target.dpi = safe_dpi;
    return bind_backbuffer(target);
}

HRESULT RenderContext::present(WindowRenderTarget& target, bool vsync) {
    if (!target.swap_chain) return E_FAIL;
    return target.swap_chain->Present(vsync ? 1 : 0, 0);
}

ComPtr<IDWriteTextFormat> RenderContext::create_text_format(
    float size_dip,
    DWRITE_FONT_WEIGHT weight,
    DWRITE_TEXT_ALIGNMENT text_align,
    DWRITE_PARAGRAPH_ALIGNMENT para_align
) const {
    if (!dwrite_factory_) return {};
    const uint64_t key = make_format_key(size_dip, weight, text_align, para_align, false);
    auto it = text_format_cache_.find(key);
    if (it != text_format_cache_.end()) return it->second;

    ComPtr<IDWriteTextFormat> fmt;
    if (SUCCEEDED(dwrite_factory_->CreateTextFormat(
            font_family_.c_str(),
            nullptr,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_dip,
            L"",
            &fmt))) {
        fmt->SetTextAlignment(text_align);
        fmt->SetParagraphAlignment(para_align);
        text_format_cache_[key] = fmt;
    }
    return fmt;
}

ComPtr<IDWriteTextFormat> RenderContext::create_ellipsis_text_format(
    float size_dip,
    DWRITE_FONT_WEIGHT weight,
    DWRITE_TEXT_ALIGNMENT text_align,
    DWRITE_PARAGRAPH_ALIGNMENT para_align
) const {
    if (!dwrite_factory_) return {};
    const uint64_t key = make_format_key(size_dip, weight, text_align, para_align, true);
    auto it = text_format_cache_.find(key);
    if (it != text_format_cache_.end()) return it->second;

    ComPtr<IDWriteTextFormat> fmt;
    if (SUCCEEDED(dwrite_factory_->CreateTextFormat(
            font_family_.c_str(),
            nullptr,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size_dip,
            L"",
            &fmt))) {
        fmt->SetTextAlignment(text_align);
        fmt->SetParagraphAlignment(para_align);
        fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        ComPtr<IDWriteInlineObject> ellipsis;
        if (SUCCEEDED(dwrite_factory_->CreateEllipsisTrimmingSign(fmt.Get(), &ellipsis))) {
            DWRITE_TRIMMING trim{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
            fmt->SetTrimming(&trim, ellipsis.Get());
        }
        text_format_cache_[key] = fmt;
    }
    return fmt;
}

ComPtr<IDWriteTextLayout> RenderContext::create_text_layout(
    std::wstring_view text,
    IDWriteTextFormat* fmt,
    float max_w,
    float max_h
) const {
    ComPtr<IDWriteTextLayout> layout;
    if (!dwrite_factory_ || !fmt) return layout;
    dwrite_factory_->CreateTextLayout(
        text.data(), static_cast<UINT32>(text.size()), fmt,
        std::max(1.0f, max_w), std::max(1.0f, max_h), &layout);
    return layout;
}

ComPtr<ID2D1Bitmap1> RenderContext::upload_bitmap(
    ID2D1DeviceContext5* dc,
    const ImageBuffer& buf
) const {
    ComPtr<ID2D1Bitmap1> bmp;
    if (!dc || buf.empty()) return bmp;
    D2D1_BITMAP_PROPERTIES1 props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_NONE,
        D2D1::PixelFormat(
            DXGI_FORMAT_B8G8R8A8_UNORM,
            buf.has_alpha ? D2D1_ALPHA_MODE_PREMULTIPLIED : D2D1_ALPHA_MODE_IGNORE),
        96.0f, 96.0f);
    dc->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(buf.width), static_cast<UINT32>(buf.height)),
        buf.pixels.data(),
        static_cast<UINT32>(buf.stride),
        &props,
        &bmp);
    return bmp;
}

ImageBuffer RenderContext::readback_bitmap(
    ID2D1DeviceContext5* dc,
    ID2D1Bitmap1* bmp,
    bool has_alpha
) const {
    if (!dc || !bmp) return {};
    const auto sz = bmp->GetPixelSize();
    if (sz.width == 0 || sz.height == 0) return {};

    D2D1_BITMAP_PROPERTIES1 stage_props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        bmp->GetPixelFormat(),
        96.0f, 96.0f);
    ComPtr<ID2D1Bitmap1> stage;
    if (FAILED(dc->CreateBitmap(sz, nullptr, 0, &stage_props, &stage))) return {};
    if (FAILED(stage->CopyFromBitmap(nullptr, bmp, nullptr))) return {};

    D2D1_MAPPED_RECT mapped{};
    if (FAILED(stage->Map(D2D1_MAP_OPTIONS_READ, &mapped))) return {};

    ImageBuffer out = ImageBuffer::allocate(static_cast<int>(sz.width), static_cast<int>(sz.height), has_alpha);
    if (!out.empty()) {
        for (uint32_t y = 0; y < sz.height; ++y) {
            std::memcpy(
                out.pixels.data() + static_cast<size_t>(y) * out.stride,
                mapped.bits + static_cast<size_t>(y) * mapped.pitch,
                static_cast<size_t>(out.stride));
        }
    }
    stage->Unmap();
    return out;
}

} // namespace viewra::ui
