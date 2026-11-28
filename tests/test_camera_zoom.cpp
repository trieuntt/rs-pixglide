#include <gtest/gtest.h>
#include "core/camera.hpp"

TEST(CameraZoom, FitScaleWindowedVsFullscreen) {
    viewra::Camera cam;
    cam.set_viewport(1000.0, 800.0);
    // Small image stays at 100% in windowed mode
    cam.set_image_size(200, 100, true);
    EXPECT_DOUBLE_EQ(cam.zoom_factor(), 1.0);
    EXPECT_FALSE(cam.can_zoom_out());
    EXPECT_TRUE(cam.can_zoom_in());

    // In fullscreen fill mode, small image scales up to fill viewport (min(1000/200, 800/100) = 5.0)
    cam.set_fill_viewport_on_fit(true);
    cam.fit_to_window(false);
    EXPECT_DOUBLE_EQ(cam.zoom_factor(), 5.0);

    // Large image fits inside viewport
    cam.set_fill_viewport_on_fit(false);
    cam.set_image_size(4000, 2000, true);
    EXPECT_DOUBLE_EQ(cam.zoom_factor(), 0.25);
    EXPECT_FALSE(cam.can_zoom_out());
}

TEST(CameraZoom, InertialZoomPreservesCursorAnchorAndConverges) {
    viewra::Camera cam;
    cam.set_viewport(1000.0, 800.0);
    cam.set_image_size(2000, 1600, true); // fit = 0.5

    viewra::Point2D cursor{650.0, 300.0};
    auto img_before = cam.viewport_to_image(cursor);

    ASSERT_TRUE(cam.wheel_zoom(120 * 4, cursor));
    EXPECT_TRUE(cam.is_animating());
    for (int i = 0; i < 60 && cam.is_animating(); ++i) {
        cam.step_animation(0.016);
    }
    EXPECT_FALSE(cam.is_animating());
    EXPECT_GT(cam.zoom_factor(), 0.7);

    auto vp_after = cam.image_to_viewport(img_before);
    EXPECT_NEAR(vp_after.x, cursor.x, 1.0);
    EXPECT_NEAR(vp_after.y, cursor.y, 1.0);
}

TEST(CameraZoom, PixelSharpThresholdAndPanClamping) {
    viewra::Camera cam;
    cam.set_viewport(800.0, 600.0);
    cam.set_image_size(400, 300, true);
    EXPECT_FALSE(cam.is_pixel_sharp());
    EXPECT_FALSE(cam.can_pan());

    cam.set_zoom_factor(4.0);
    EXPECT_TRUE(cam.is_pixel_sharp());
    EXPECT_TRUE(cam.can_pan());

    cam.pan_by(99999.0, 99999.0);
    EXPECT_DOUBLE_EQ(cam.offset_x(), 0.0);
    EXPECT_DOUBLE_EQ(cam.offset_y(), 0.0);
}

TEST(CameraZoom, WheelNavAccumulatorDetentAndReset) {
    viewra::WheelNavAccumulator acc;
    EXPECT_EQ(acc.add_delta(60, 1000), 0);
    EXPECT_EQ(acc.add_delta(60, 1100), -1); // scroll up -> prev
    EXPECT_EQ(acc.add_delta(-60, 1200), 0);
    // Timeout > 250ms resets partial delta
    EXPECT_EQ(acc.add_delta(-60, 1600), 0);
    EXPECT_EQ(acc.add_delta(-60, 1700), 1); // scroll down -> next
}

TEST(CameraZoom, RotateNonFitEnforcesFitScaleFloor) {
    viewra::Camera cam;
    cam.set_viewport(1200.0, 800.0);
    cam.set_image_size(800, 4000, true); // fit = 800/4000 = 0.20
    cam.set_zoom_factor(0.25);           // non-fit zoom > 0.20
    ASSERT_FALSE(cam.is_fit_mode());

    // Rotate 90 deg -> 4000 x 800 where new fit_scale = 1200/4000 = 0.30 > 0.25
    cam.on_image_rotated_90(4000, 800);
    EXPECT_TRUE(cam.is_fit_mode());
    EXPECT_GE(cam.zoom_factor(), cam.compute_fit_scale() - 1e-6);
}

TEST(CameraZoom, WheelZoomOutsideImageRectCentersWithoutDrift) {
    viewra::Camera cam;
    cam.set_viewport(1600.0, 900.0);
    cam.set_image_size(1000, 2000, true); // fit = 0.45, drawn at x in [575, 1025]

    // Scroll mouse wheel while cursor is in the empty right letterbox margin (x=1400 > 1025)
    viewra::Point2D outside_cursor{1400.0, 450.0};
    ASSERT_TRUE(cam.wheel_zoom(120 * 10, outside_cursor));
    for (int i = 0; i < 80 && cam.is_animating(); ++i) {
        cam.step_animation(0.016);
        const double cx = cam.offset_x() + 1000.0 * cam.zoom_factor() * 0.5;
        const double cy = cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5;
        EXPECT_NEAR(cx, 800.0, 1e-4);
        EXPECT_NEAR(cy, 450.0, 1e-4);
    }
    EXPECT_FALSE(cam.is_animating());
    EXPECT_GT(cam.zoom_factor(), 1.5);
    EXPECT_NEAR(cam.offset_x() + 1000.0 * cam.zoom_factor() * 0.5, 800.0, 1e-4);
    EXPECT_NEAR(cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5, 450.0, 1e-4);
}

TEST(CameraZoom, StepZoomInAndOutPreservesExactCenter) {
    viewra::Camera cam;
    cam.set_viewport(1200.0, 800.0);
    cam.set_image_size(3000, 2000, true);

    for (int step = 0; step < 6; ++step) {
        cam.zoom_in(true);
        for (int i = 0; i < 60 && cam.is_animating(); ++i) {
            cam.step_animation(0.016);
            EXPECT_NEAR(cam.offset_x() + 3000.0 * cam.zoom_factor() * 0.5, 600.0, 1e-4);
            EXPECT_NEAR(cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5, 400.0, 1e-4);
        }
    }
    for (int step = 0; step < 6; ++step) {
        cam.zoom_out(true);
        for (int i = 0; i < 60 && cam.is_animating(); ++i) {
            cam.step_animation(0.016);
            EXPECT_NEAR(cam.offset_x() + 3000.0 * cam.zoom_factor() * 0.5, 600.0, 1e-4);
            EXPECT_NEAR(cam.offset_y() + 2000.0 * cam.zoom_factor() * 0.5, 400.0, 1e-4);
        }
    }
    EXPECT_TRUE(cam.is_fit_mode());
}
