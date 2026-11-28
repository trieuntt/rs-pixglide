#include <gtest/gtest.h>
#include "core/image_ops.hpp"

namespace {

viewra::ImageBuffer make_solid_bgra(int w, int h, uint8_t b, uint8_t g, uint8_t r, uint8_t a) {
    auto img = viewra::ImageBuffer::allocate(w, h, a < 255);
    for (int y = 0; y < h; ++y) {
        for (int x = 0; x < w; ++x) {
            uint8_t* p = &img.pixels[static_cast<size_t>(y) * img.stride + static_cast<size_t>(x) * 4];
            p[0] = b; p[1] = g; p[2] = r; p[3] = a;
        }
    }
    return img;
}

} // namespace

TEST(ImageOps, RotatedBoundingSizeMatchesSpecFormula) {
    EXPECT_EQ(viewra::rotated_bounding_size(1000, 600, 0, 0.0), std::make_pair(1000, 600));
    EXPECT_EQ(viewra::rotated_bounding_size(1000, 600, 1, 0.0), std::make_pair(600, 1000));
    EXPECT_EQ(viewra::rotated_bounding_size(1000, 600, 0, 90.0), std::make_pair(600, 1000));
    EXPECT_EQ(viewra::rotated_bounding_size(1000, 600, 0, 180.0), std::make_pair(1000, 600));

    auto [w15, h15] = viewra::rotated_bounding_size(1000, 600, 0, 15.0);
    EXPECT_GT(w15, 700);
    EXPECT_LT(w15, 1000);
    EXPECT_GT(h15, 300);
    EXPECT_LT(h15, 600);

    auto [w45, h45] = viewra::rotated_bounding_size(800, 800, 0, 45.0);
    EXPECT_NEAR(w45, 564, 2);
    EXPECT_NEAR(h45, 564, 2);
}

TEST(ImageOps, Lanczos3ResizePreservesUniformColorAndClamps) {
    auto src = make_solid_bgra(120, 80, 40, 120, 210, 255);
    auto resized = viewra::resize_buffer_lanczos3(src, 60, 40);
    EXPECT_EQ(resized.width, 60);
    EXPECT_EQ(resized.height, 40);
    EXPECT_FALSE(resized.has_alpha);
    const uint8_t* p = &resized.pixels[(20 * 60 + 30) * 4];
    EXPECT_NEAR(p[0], 40, 1);
    EXPECT_NEAR(p[1], 120, 1);
    EXPECT_NEAR(p[2], 210, 1);
    EXPECT_EQ(p[3], 255);
}

TEST(ImageOps, CropClampsCleanly) {
    auto src = make_solid_bgra(100, 50, 10, 20, 30, 255);
    auto cropped = viewra::crop_buffer(src, 80, 30, 500, 500);
    EXPECT_EQ(cropped.width, 20);
    EXPECT_EQ(cropped.height, 20);
}

TEST(ImageOps, FreeAngleTransformHasNoEmptyCornerTriangles) {
    auto src = make_solid_bgra(200, 120, 30, 160, 240, 255);
    auto out = viewra::transform_buffer(src, 0, false, false, 23.0);
    auto [ew, eh] = viewra::rotated_bounding_size(200, 120, 0, 23.0);
    EXPECT_EQ(out.width, ew);
    EXPECT_EQ(out.height, eh);

    // Every single corner pixel must still match the solid source color (no black/empty triangles)
    const int corners[4][2] = {{0, 0}, {out.width - 1, 0}, {0, out.height - 1}, {out.width - 1, out.height - 1}};
    for (auto [cx, cy] : corners) {
        const uint8_t* p = &out.pixels[static_cast<size_t>(cy) * out.stride + static_cast<size_t>(cx) * 4];
        EXPECT_NEAR(p[0], 30, 2);
        EXPECT_NEAR(p[1], 160, 2);
        EXPECT_NEAR(p[2], 240, 2);
        EXPECT_EQ(p[3], 255);
    }
}

TEST(ImageOps, FlattenAlphaWhiteCompositesCorrectly) {
    // Premultiplied 50% alpha red (B=0, G=0, R=128, A=128) over white -> (B=127, G=127, R=255, A=255)
    auto src = make_solid_bgra(4, 4, 0, 0, 128, 128);
    auto flat = viewra::flatten_alpha_white(src);
    EXPECT_FALSE(flat.has_alpha);
    EXPECT_EQ(flat.pixels[0], 127);
    EXPECT_EQ(flat.pixels[1], 127);
    EXPECT_EQ(flat.pixels[2], 255);
    EXPECT_EQ(flat.pixels[3], 255);
}
