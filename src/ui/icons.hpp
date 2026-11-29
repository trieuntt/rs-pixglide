#pragma once

#include <d2d1_3.h>
#include <d2d1svg.h>
#include <wrl/client.h>

#include <cstdint>
#include <unordered_map>

namespace viewra::ui {

enum class IconId : uint8_t {
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    Explorer,
    Edit,
    SaveAs,
    Resize,
    Crop,
    Transform,
    Delete,
    Info,
    Settings,
    Fullscreen,
    ExitFullscreen,
    Close,
    ImagePlaceholder,
    // Control glyphs
    Check,
    ChevronDown,
};

// Dedicated hand-crafted optical pixel sizes selected automatically by physical DPI size.
// Odd strokes (1px @ 16/20, 3px @ 48) align on .5 pixel centers; even strokes (2px @ 24/32) align on integer pixels.
enum class IconOpticalSize : uint8_t {
    Px16 = 16,
    Px20 = 20,
    Px24 = 24,
    Px32 = 32,
    Px48 = 48,
};

// Multi-size optical GPU vector SVG icon renderer using Direct2D 1.3 ID2D1SvgDocument.
// Automatically chooses the exact hand-tuned optical grid (16/20/24/32/48 px) for the current DPI.
class IconRenderer {
public:
    void clear() { cache_.clear(); }

    [[nodiscard]] static IconOpticalSize select_optical_size(int physical_px) noexcept;

    void draw_icon(
        ID2D1DeviceContext5* dc,
        IconId id,
        D2D1_RECT_F dst_rect,
        D2D1_COLOR_F color
    );

private:
    struct CacheKey {
        uint8_t id = 0;
        uint8_t optical_px = 0;
        uint32_t rgba = 0;
        bool operator==(const CacheKey&) const = default;
    };
    struct CacheHash {
        size_t operator()(const CacheKey& k) const noexcept {
            return (static_cast<size_t>(k.id) << 40) ^
                   (static_cast<size_t>(k.optical_px) << 32) ^
                   static_cast<size_t>(k.rgba);
        }
    };

    std::unordered_map<CacheKey, Microsoft::WRL::ComPtr<ID2D1SvgDocument>, CacheHash> cache_;
};

} // namespace viewra::ui
