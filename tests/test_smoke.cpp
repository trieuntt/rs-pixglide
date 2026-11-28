#include <gtest/gtest.h>
#include <libheif/heif.h>
#include <webp/decode.h>
#include <lunasvg.h>

TEST(SmokeTest, CodecsLinkAndInitialize) {
    EXPECT_GT(WebPGetDecoderVersion(), 0);
    EXPECT_GE(heif_get_version_number(), 0x01000000u);
    auto doc = lunasvg::Document::loadFromData(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"></svg>");
    ASSERT_NE(doc, nullptr);
    EXPECT_EQ(static_cast<int>(doc->width()), 16);
}
