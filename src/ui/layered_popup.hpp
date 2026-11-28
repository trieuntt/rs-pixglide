#pragma once

#include "ui/icons.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"

#include <windows.h>
#include <d2d1_3.h>
#include <wrl/client.h>

#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace viewra::ui {

// Native per-pixel alpha layered popup window (WS_EX_LAYERED + UpdateLayeredWindow).
// Persists its own ID2D1DeviceContext5 and offscreen/staging bitmaps across hover repaints
// so IconRenderer SVG caches stay bound to a stable device context with zero per-hover churn.
class LayeredSurface {
public:
    void reset() noexcept;

    bool render_to_hwnd(
        HWND hwnd,
        RenderContext& rc,
        int screen_x,
        int screen_y,
        int logical_w,
        int logical_h,
        float dpi,
        const std::function<void(ID2D1DeviceContext5* dc, float w, float h)>& paint_fn
    );

private:
    Microsoft::WRL::ComPtr<ID2D1DeviceContext5> dc_;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> target_;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> stage_;
    uint64_t device_gen_ = 0;
    int cached_w_ = 0;
    int cached_h_ = 0;
    float cached_dpi_ = 0.0f;
};

// Frameless translucent Fluent tooltip (auto-hides after 6000ms, click-through, non-activating).
class FluentToolTip {
public:
    explicit FluentToolTip(RenderContext& rc);
    ~FluentToolTip();

    void show_for_rect(HWND owner, const std::wstring& text, RECT control_screen_rect, const ThemePalette& palette);
    void hide();
    void release_gpu_resources() noexcept { surface_.reset(); }
    [[nodiscard]] bool is_visible() const noexcept { return visible_; }

private:
    static LRESULT CALLBACK wnd_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    void ensure_created();

    RenderContext& rc_;
    LayeredSurface surface_;
    HWND hwnd_ = nullptr;
    bool visible_ = false;
    std::wstring last_text_;
};

struct PopupMenuItem {
    std::wstring label;
    IconId icon = IconId::Edit;
    bool has_icon = false;
    bool enabled = true;
    bool selected = false;
};

// Shows a modal-loop Fluent rounded popup menu (EditMenu or ComboBox dropdown).
// Returns chosen item index [0..N-1], or -1 if dismissed.
int show_fluent_popup_menu(
    HWND owner,
    RenderContext& rc,
    const ThemePalette& palette,
    const std::vector<PopupMenuItem>& items,
    POINT anchor_screen,
    bool open_upwards,
    int min_width_dip
);

} // namespace viewra::ui
