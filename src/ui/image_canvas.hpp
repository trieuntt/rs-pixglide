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
// O(1) GPU matrix visual rotation, high-quality cubic resampling at all zoom levels,
// and off-UI-thread pre-decoded animations.
class ImageCanvas {
public:
    [[nodiscard]] static D2D1_INTERPOLATION_MODE select_interpolation_mode(float zoom, bool interacting) noexcept;

    void set_bounds(D2D1_RECT_F rect);
    [[nodiscard]] D2D1_RECT_F bounds() const noexcept { return bounds_; }

    void set_image(
        ID2D1DeviceContext5* dc,
        const RenderContext& rc,
        const ImageBuffer& buf,
        bool reset_view = true,
        bool keep_cpu_backup = false
    );
    void set_animated_image(
        ID2D1DeviceContext5* dc,
        const RenderContext& rc,
        const ImageBuffer& first_frame,
        std::vector<AnimationFrame> predecoded_frames,
        bool reset_view = true
    );
    void clear();

    // Instant O(1) GPU matrix rotation (zero GPU->CPU readback or texture re-upload).
    void rotate_visual_90(int delta_cw);
    void release_gpu_resources();
    void reupload_after_device_reset(ID2D1DeviceContext5* dc, const RenderContext& rc);

    // Tick animation playback; returns true if frame changed and redraw is needed.
    bool tick_animation(ID2D1DeviceContext5* dc, const RenderContext& rc, uint64_t now_ms);
    [[nodiscard]] bool is_playing_animation() const noexcept { return anim_active_ && !anim_paused_; }
    void set_animation_paused(bool paused) noexcept { anim_paused_ = paused; }
    [[nodiscard]] uint32_t next_animation_delay_ms(uint64_t now_ms = 0) const noexcept;

    void paint(ID2D1DeviceContext5* dc, const ThemePalette& palette);

    // On-demand CPU readback (applies pending visual_rot_steps_ only when Copy / Save As / Edit is invoked).
    ImageBuffer capture_current_buffer(ID2D1DeviceContext5* dc, const RenderContext& rc) const;

    // Fast GPU-to-GPU preview bitmap (<= max_side, applies pending visual_rot_steps_) with zero CPU readback.
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> create_gpu_preview_bitmap(const RenderContext& rc, int max_side = 1920) const;

    [[nodiscard]] int effective_width() const noexcept;
    [[nodiscard]] int effective_height() const noexcept;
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
    void stop_animation();

    D2D1_RECT_F bounds_{};
    Camera camera_;
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> bitmap_;
    bool has_alpha_ = false;
    int visual_rot_steps_ = 0; // 0..3 clockwise 90-degree visual rotation applied via GPU transform
    ImageBuffer backup_for_reset_; // Kept for pasted clipboard images (no disk path)

    bool panning_ = false;
    float pan_last_x_ = 0.0f;
    float pan_last_y_ = 0.0f;

    // In-memory animation state (pre-decoded off UI thread within 32 MiB budget)
    bool anim_active_ = false;
    bool anim_paused_ = false;
    size_t anim_frame_idx_ = 0;
    uint64_t anim_next_ms_ = 0;
    std::vector<AnimationFrame> anim_frames_;
    std::vector<Microsoft::WRL::ComPtr<ID2D1Bitmap1>> anim_bitmaps_;
};

} // namespace viewra::ui
