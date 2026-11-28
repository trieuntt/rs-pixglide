#pragma once

#include "core/types.hpp"

#include <windows.h>
#include <d2d1_3.h>
#include <d3d11.h>
#include <dwrite_3.h>
#include <dxgi1_2.h>
#include <wrl/client.h>

#include <cstdint>
#include <string_view>

namespace viewra::ui {

struct WindowRenderTarget {
    Microsoft::WRL::ComPtr<IDXGISwapChain1> swap_chain;
    Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> target_bitmap;
    uint32_t pixel_width = 0;
    uint32_t pixel_height = 0;
    float dpi = 96.0f;

    [[nodiscard]] bool valid() const noexcept { return swap_chain && dc && target_bitmap; }
    void reset() noexcept {
        if (dc) dc->SetTarget(nullptr);
        target_bitmap.Reset();
        swap_chain.Reset();
        dc.Reset();
        pixel_width = 0;
        pixel_height = 0;
    }
};

// Shared process-wide Direct3D11 + Direct2D 1.3 + DirectWrite 3 device shared by all windows.
class RenderContext {
public:
    bool initialize();
    bool recreate_device();

    [[nodiscard]] bool valid() const noexcept { return d3d_device_ && d2d_device_ && dwrite_factory_; }
    [[nodiscard]] ID2D1Factory6* d2d_factory() const noexcept { return d2d_factory_.Get(); }
    [[nodiscard]] ID2D1Device5* d2d_device() const noexcept { return d2d_device_.Get(); }
    [[nodiscard]] IDWriteFactory3* dwrite() const noexcept { return dwrite_factory_.Get(); }

    bool create_window_target(HWND hwnd, uint32_t px_w, uint32_t px_h, float dpi, WindowRenderTarget& out);
    bool resize_window_target(WindowRenderTarget& target, uint32_t px_w, uint32_t px_h, float dpi);
    HRESULT present(WindowRenderTarget& target, bool vsync = false);

    Microsoft::WRL::ComPtr<IDWriteTextFormat> create_text_format(
        float size_dip,
        DWRITE_FONT_WEIGHT weight = DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT text_align = DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT para_align = DWRITE_PARAGRAPH_ALIGNMENT_CENTER
    ) const;

    Microsoft::WRL::ComPtr<IDWriteTextLayout> create_text_layout(
        std::wstring_view text,
        IDWriteTextFormat* fmt,
        float max_w,
        float max_h
    ) const;

    Microsoft::WRL::ComPtr<ID2D1Bitmap1> upload_bitmap(
        ID2D1DeviceContext5* dc,
        const ImageBuffer& buf
    ) const;

    // On-demand GPU->CPU readback via temporary staging bitmap (zero idle duplicate RAM).
    ImageBuffer readback_bitmap(
        ID2D1DeviceContext5* dc,
        ID2D1Bitmap1* bmp,
        bool has_alpha
    ) const;

private:
    bool bind_backbuffer(WindowRenderTarget& target);

    Microsoft::WRL::ComPtr<ID2D1Factory6> d2d_factory_;
    Microsoft::WRL::ComPtr<IDWriteFactory3> dwrite_factory_;
    Microsoft::WRL::ComPtr<ID3D11Device> d3d_device_;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3d_context_;
    Microsoft::WRL::ComPtr<IDXGIDevice> dxgi_device_;
    Microsoft::WRL::ComPtr<ID2D1Device5> d2d_device_;
    std::wstring font_family_ = L"Segoe UI Variable Text";
};

} // namespace viewra::ui
