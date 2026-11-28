#pragma once

#include <cstdint>
#include <utility>

namespace viewra {

struct Point2D {
    double x = 0.0;
    double y = 0.0;
};

// Pure sub-pixel floating-point camera engine with log-space inertial zoom and pan clamping.
class Camera {
public:
    static constexpr double kMinZoom = 0.05;
    static constexpr double kMaxZoom = 20.0;
    static constexpr double kZoomStep = 1.25;
    static constexpr double kWheelZoomFactor = 1.14;
    static constexpr double kZoomTauWheelS = 0.060;
    static constexpr double kZoomTauStepS = 0.050;
    static constexpr double kZoomInitialDtS = 0.008;
    static constexpr double kZoomMaxDtS = 0.050;
    static constexpr double kZoomSettleLogEps = 0.0012;
    static constexpr double kPixelSharpThreshold = 4.0;

    void set_viewport(double width, double height);
    void set_image_size(int img_w, int img_h, bool reset_view = true);
    void set_fill_viewport_on_fit(bool enabled);

    void fit_to_window(bool animate = false);
    void zoom_actual_size(bool animate = true);
    void zoom_in(bool animate = true);
    void zoom_out(bool animate = true);
    void toggle_fit_actual(bool animate = true);
    void set_zoom_factor(double new_factor);
    bool wheel_zoom(int wheel_delta, Point2D cursor_vp);

    // Advance inertial zoom animation by dt seconds. Returns true if still animating.
    bool step_animation(double dt_seconds);
    void stop_animation();
    void finish_animation();

    void pan_by(double dx, double dy);
    void on_image_rotated_90(int new_img_w, int new_img_h);

    [[nodiscard]] bool has_image() const noexcept { return img_w_ > 0 && img_h_ > 0; }
    [[nodiscard]] bool is_fit_mode() const noexcept { return fit_mode_; }
    [[nodiscard]] bool is_animating() const noexcept { return animating_; }
    [[nodiscard]] double zoom_factor() const noexcept { return zoom_; }
    [[nodiscard]] double target_zoom_factor() const noexcept;
    [[nodiscard]] double offset_x() const noexcept { return offset_x_; }
    [[nodiscard]] double offset_y() const noexcept { return offset_y_; }
    [[nodiscard]] bool is_pixel_sharp() const noexcept { return zoom_ >= kPixelSharpThreshold - 1e-4; }
    [[nodiscard]] bool can_zoom_in() const noexcept;
    [[nodiscard]] bool can_zoom_out() const noexcept;
    [[nodiscard]] bool can_pan() const noexcept;
    [[nodiscard]] double compute_fit_scale() const noexcept;

    [[nodiscard]] Point2D image_to_viewport(Point2D img_pt) const noexcept;
    [[nodiscard]] Point2D viewport_to_image(Point2D vp_pt) const noexcept;

private:
    void center_image();
    void clamp_offset();
    void apply_fit_transform();
    void apply_zoom_exact(double new_factor, bool has_anchor, Point2D anchor_vp, Point2D anchor_img);
    void start_zoom_animation(double target_factor, bool has_mouse_anchor, Point2D mouse_vp, bool target_fit, double tau_s);

    double vp_w_ = 1.0;
    double vp_h_ = 1.0;
    int img_w_ = 0;
    int img_h_ = 0;

    bool fit_mode_ = true;
    bool fill_viewport_on_fit_ = false;
    double zoom_ = 1.0;
    double offset_x_ = 0.0;
    double offset_y_ = 0.0;

    bool animating_ = false;
    double target_log_ = 0.0;
    bool target_fit_ = false;
    double tau_s_ = kZoomTauWheelS;
    bool has_anchor_ = false;
    bool anchor_is_mouse_ = false;
    Point2D anchor_vp_{};
    Point2D anchor_img_{};
};

// Accumulates mouse wheel deltas into discrete navigation steps (-1 prev, +1 next) with 250ms reset.
class WheelNavAccumulator {
public:
    static constexpr int kDetent = 120;
    static constexpr int64_t kResetMs = 250;

    void reset() noexcept { accum_ = 0; last_ms_ = -1; }
    int add_delta(int delta, int64_t now_ms) noexcept;

private:
    int accum_ = 0;
    int64_t last_ms_ = -1;
};

} // namespace viewra
