#pragma once

#include "core/types.hpp"

#include <windows.h>
#include <d2d1_3.h>
#include <d3d11.h>
#include <dwrite_3.h>
#include <dxgi1_2.h>
#include <wrl/client.h>

#include <cstdint>
#include <functional>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace viewra::ui {

struct WindowRenderTarget {
    HWND hwnd = nullptr;
    Microsoft::WRL::ComPtr<IDXGISwapChain1> swap_chain;
    Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> target_bitmap;
    uint32_t pixel_width = 0;
    uint32_t pixel_height = 0;
    float dpi = 96.0f;
    uint64_t device_generation = 0;

    [[nodiscard]] bool valid() const noexcept { return swap_chain && dc && target_bitmap; }
    void reset() noexcept {
        if (dc) dc->SetTarget(nullptr);
        target_bitmap.Reset();
        swap_chain.Reset();
        dc.Reset();
        hwnd = nullptr;
        pixel_width = 0;
        pixel_height = 0;
    }
};

// Shared process-wide Direct3D11 + Direct2D 1.3 + DirectWrite 3 device shared by all windows.
// Coordinates multi-window device-lost recovery via a monotonic device_generation_ counter
// so two windows never ping-pong recreate_device().
class RenderContext {
public:
    struct DeviceLostCallbacks {
        std::function<void()> on_release;
        std::function<void()> on_restore;
    };

    bool initialize();
    bool recreate_device();

    // Coordinated multi-window device-lost recovery.
    // Returns true if the shared device is healthy afterwards.
    bool recover_device_lost(uint64_t seen_generation);

    uint64_t add_device_lost_listener(DeviceLostCallbacks cb);
    void remove_device_lost_listener(uint64_t id);

    [[nodiscard]] uint64_t device_generation() const noexcept { return device_generation_; }
    [[nodiscard]] bool valid() const noexcept { return d3d_device_ && d2d_device_ && dwrite_factory_; }
    [[nodiscard]] ID2D1Factory6* d2d_factory() const noexcept { return d2d_factory_.Get(); }
    [[nodiscard]] ID2D1Device5* d2d_device() const noexcept { return d2d_device_.Get(); }
    [[nodiscard]] IDWriteFactory3* dwrite() const noexcept { return dwrite_factory_.Get(); }
    [[nodiscard]] ID2D1PathGeometry* spinner_arc_geometry() const noexcept { return spinner_arc_.Get(); }
    [[nodiscard]] ID2D1StrokeStyle* round_stroke_style() const noexcept { return round_stroke_.Get(); }

    bool create_window_target(HWND hwnd, uint32_t px_w, uint32_t px_h, float dpi, WindowRenderTarget& out);
    bool resize_window_target(WindowRenderTarget& target, uint32_t px_w, uint32_t px_h, float dpi);
    HRESULT present(WindowRenderTarget& target, bool vsync = false);

    // Apply monitor-calibrated DirectWrite rendering parameters (ClearType for opaque windows,
    // high-contrast crisp grayscale for per-pixel-alpha layered popups).
    void apply_crisp_text_params(ID2D1DeviceContext5* dc, HWND hwnd, float dpi, bool opaque_target) const;

    // Cached O(1) DirectWrite text format lookup (zero COM churn per paint frame).
    Microsoft::WRL::ComPtr<IDWriteTextFormat> create_text_format(
        float size_dip,
        DWRITE_FONT_WEIGHT weight = DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT text_align = DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT para_align = DWRITE_PARAGRAPH_ALIGNMENT_CENTER
    ) const;

    Microsoft::WRL::ComPtr<IDWriteTextFormat> create_ellipsis_text_format(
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
    void init_shared_factory_resources();

    Microsoft::WRL::ComPtr<ID2D1Factory6> d2d_factory_;
    Microsoft::WRL::ComPtr<IDWriteFactory3> dwrite_factory_;
    Microsoft::WRL::ComPtr<ID3D11Device> d3d_device_;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3d_context_;
    Microsoft::WRL::ComPtr<IDXGIDevice> dxgi_device_;
    Microsoft::WRL::ComPtr<ID2D1Device5> d2d_device_;
    Microsoft::WRL::ComPtr<ID2D1PathGeometry> spinner_arc_;
    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> round_stroke_;
    std::wstring font_family_ = L"Segoe UI Variable Text";

    uint64_t device_generation_ = 0;
    bool recovering_ = false;
    uint64_t next_listener_id_ = 1;
    std::vector<std::pair<uint64_t, DeviceLostCallbacks>> listeners_;

    mutable std::unordered_map<uint64_t, Microsoft::WRL::ComPtr<IDWriteTextFormat>> text_format_cache_;
};

} // namespace viewra::ui
