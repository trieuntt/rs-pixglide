#pragma once

#include "core/camera.hpp"
#include "core/types.hpp"
#include "ui/render_context.hpp"
#include "ui/theme.hpp"

#include <d2d1_3.h>
#include <wrl/client.h>

#include <cstdint>
#include <filesystem>
#include <vector>

namespace viewra::ui {

// GPU-accelerated Direct2D 1.3 image viewport with inertial log-space zoom, sub-pixel pan,
// nearest-neighbor >=400% mode, and in-memory GIF/WebP animation playback (zero disk file lock).
class ImageCanvas {
public:
    void set_bounds(D2D1_RECT_F rect);
    [[nodiscard]] D2D1_RECT_F bounds() const noexcept { return bounds_; }

    void set_image(ID2D1DeviceContext5* dc, const RenderContext& rc, const ImageBuffer& buf, bool reset_view = true);
    void set_animated_image(
        ID2D1DeviceContext5* dc,
        const RenderContext& rc,
        const ImageBuffer& first_frame,
        std::vector<uint8_t> raw_bytes,
        std::wstring_view ext_hint,
        bool reset_view = true
    );
    void clear();

    void rotate_visual_90(ID2D1DeviceContext5* dc, const RenderContext& rc, int delta_cw);
    void release_gpu_resources();
    void reupload_after_device_reset(ID2D1DeviceContext5* dc, const RenderContext& rc);

    // Tick animation playback; returns true if frame changed and redraw is needed.
    bool tick_animation(ID2D1DeviceContext5* dc, const RenderContext& rc, uint64_t now_ms);
    [[nodiscard]] bool is_playing_animation() const noexcept { return anim_active_ && !anim_paused_; }
    void set_animation_paused(bool paused) noexcept { anim_paused_ = paused; }
    [[nodiscard]] uint32_t next_animation_delay_ms() const noexcept;

    void paint(ID2D1DeviceContext5* dc, const ThemePalette& palette);

    // On-demand CPU readback for Copy / Save As / Edit dialogs (zero idle duplicate RAM).
    ImageBuffer capture_current_buffer(ID2D1DeviceContext5* dc, const RenderContext& rc) const;

    [[nodiscard]] bool has_image() const noexcept { return bitmap_ != nullptr && camera_.has_image(); }
    [[nodiscard]] Camera& camera() noexcept { return camera_; }
    [[nodiscard]] const Camera& camera() const noexcept { return camera_; }

    // Pan interaction state
    void begin_pan(float x, float y);
    bool update_pan(float x, float y);
    void end_pan();
    [[nodiscard]] bool is_panning() const noexcept { return panning_; }
    [[nodiscard]] LPCWSTR cursor_id() const noexcept;

private:
    static constexpr size_t kAnimCacheMaxBytes = 32u * 1024u * 1024u;

    void stop_animation();

    D2D1_RECT_F bounds_{};
    Camera camera_;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> bitmap_;
    bool has_alpha_ = false;
    ImageBuffer backup_for_reset_; // Kept only when animated frame is active or small

    bool panning_ = false;
    float pan_last_x_ = 0.0f;
    float pan_last_y_ = 0.0f;

    // In-memory animation state
    bool anim_active_ = false;
    bool anim_paused_ = false;
    int anim_rot_steps_ = 0;
    size_t anim_frame_idx_ = 0;
    uint64_t anim_next_ms_ = 0;
    std::vector<AnimationFrame> anim_frames_;
    std::vector<Microsoft::WRL::ComPtr<ID2D1Bitmap1>> anim_bitmaps_;
};

} // namespace viewra::ui
