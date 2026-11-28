#include "core/codec_webp.hpp"
#include "core/codec_wic.hpp"
#include "core/exif.hpp"
#include "core/image_ops.hpp"

#include <webp/decode.h>
#include <webp/demux.h>
#include <webp/encode.h>
#include <webp/mux.h>

#include <algorithm>
#include <cstring>
#include <memory>

namespace viewra {
namespace {

struct DemuxDeleter {
    void operator()(WebPDemuxer* p) const noexcept { if (p) WebPDemuxDelete(p); }
};
struct AnimDecDeleter {
    void operator()(WebPAnimDecoder* p) const noexcept { if (p) WebPAnimDecoderDelete(p); }
};
struct MuxDeleter {
    void operator()(WebPMux* p) const noexcept { if (p) WebPMuxDelete(p); }
};

} // namespace

int probe_webp_frame_count(std::span<const uint8_t> bytes) {
    if (bytes.empty()) return 0;
    WebPData data{bytes.data(), bytes.size()};
    std::unique_ptr<WebPDemuxer, DemuxDeleter> demux(WebPDemux(&data));
    if (!demux) return 0;
    return static_cast<int>(WebPDemuxGetI(demux.get(), WEBP_FF_FRAME_COUNT));
}

WebpDecodedInfo decode_webp_memory(std::span<const uint8_t> bytes) {
    WebpDecodedInfo info;
    if (bytes.empty()) {
        info.error = "Unable to open WebP image: file is empty.";
        return info;
    }

    WebPData data{bytes.data(), bytes.size()};
    std::unique_ptr<WebPDemuxer, DemuxDeleter> demux(WebPDemux(&data));
    if (!demux) {
        info.error = "Unable to open WebP image: invalid or corrupted WebP data.";
        return info;
    }

    const uint32_t flags = WebPDemuxGetI(demux.get(), WEBP_FF_FORMAT_FLAGS);
    const uint32_t frame_count = WebPDemuxGetI(demux.get(), WEBP_FF_FRAME_COUNT);
    info.is_animated = ((flags & ANIMATION_FLAG) != 0) && frame_count > 1;

    // Extract ICCP & EXIF chunks
    WebPChunkIterator chunk{};
    if ((flags & ICCP_FLAG) && WebPDemuxGetChunk(demux.get(), "ICCP", 1, &chunk)) {
        info.icc_profile.assign(chunk.chunk.bytes, chunk.chunk.bytes + chunk.chunk.size);
        WebPDemuxReleaseChunkIterator(&chunk);
    }
    int orientation = 1;
    if ((flags & EXIF_FLAG) && WebPDemuxGetChunk(demux.get(), "EXIF", 1, &chunk)) {
        auto span = std::span<const uint8_t>(chunk.chunk.bytes, chunk.chunk.size);
        info.raw_exif_tiff.assign(span.begin(), span.end());
        auto parsed = parse_exif_tiff(span);
        orientation = parsed.orientation;
        info.exif_info = std::move(parsed.summary);
        WebPDemuxReleaseChunkIterator(&chunk);
    }

    // Decode first composited frame into premultiplied BGRA
    WebPAnimDecoderOptions dec_opts{};
    WebPAnimDecoderOptionsInit(&dec_opts);
    dec_opts.color_mode = MODE_bgrA; // premultiplied BGRA directly!
    dec_opts.use_threads = 1;

    std::unique_ptr<WebPAnimDecoder, AnimDecDeleter> dec(WebPAnimDecoderNew(&data, &dec_opts));
    if (!dec) {
        info.error = "Unable to initialize WebP decoder.";
        return info;
    }

    WebPAnimInfo anim_info{};
    if (!WebPAnimDecoderGetInfo(dec.get(), &anim_info) || anim_info.canvas_width == 0 || anim_info.canvas_height == 0) {
        info.error = "Unable to read WebP dimensions.";
        return info;
    }

    uint8_t* frame_buf = nullptr;
    int timestamp = 0;
    if (!WebPAnimDecoderGetNext(dec.get(), &frame_buf, &timestamp) || !frame_buf) {
        info.error = "Unable to decode WebP frame.";
        return info;
    }

    const int w = static_cast<int>(anim_info.canvas_width);
    const int h = static_cast<int>(anim_info.canvas_height);
    const bool may_alpha = (flags & ALPHA_FLAG) != 0;
    ImageBuffer buf = ImageBuffer::allocate(w, h, may_alpha);
    std::memcpy(buf.pixels.data(), frame_buf, buf.pixels.size());

    if (may_alpha) {
        bool any_alpha = false;
        const size_t total = static_cast<size_t>(w) * static_cast<size_t>(h);
        for (size_t i = 0; i < total; ++i) {
            if (buf.pixels[i * 4 + 3] < 255) { any_alpha = true; break; }
        }
        buf.has_alpha = any_alpha;
    }

    if (!info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    if (!info.is_animated && orientation >= 2 && orientation <= 8) {
        buf = apply_exif_orientation(buf, orientation);
    }

    info.color_mode = buf.has_alpha ? "RGBA" : "RGB";
    info.image = std::move(buf);
    return info;
}

std::vector<AnimationFrame> decode_webp_animation_frames(std::span<const uint8_t> bytes) {
    std::vector<AnimationFrame> frames;
    if (bytes.empty()) return frames;

    WebPData data{bytes.data(), bytes.size()};
    WebPAnimDecoderOptions dec_opts{};
    WebPAnimDecoderOptionsInit(&dec_opts);
    dec_opts.color_mode = MODE_bgrA;
    dec_opts.use_threads = 1;

    std::unique_ptr<WebPAnimDecoder, AnimDecDeleter> dec(WebPAnimDecoderNew(&data, &dec_opts));
    if (!dec) return frames;

    WebPAnimInfo anim_info{};
    if (!WebPAnimDecoderGetInfo(dec.get(), &anim_info)) return frames;

    const int w = static_cast<int>(anim_info.canvas_width);
    const int h = static_cast<int>(anim_info.canvas_height);
    int prev_ts = 0;

    while (WebPAnimDecoderHasMoreFrames(dec.get())) {
        uint8_t* frame_buf = nullptr;
        int ts = 0;
        if (!WebPAnimDecoderGetNext(dec.get(), &frame_buf, &ts) || !frame_buf) break;
        int delta = ts - prev_ts;
        prev_ts = ts;
        uint32_t delay_ms = (delta <= 10) ? 100u : static_cast<uint32_t>(delta);

        AnimationFrame af;
        af.image = ImageBuffer::allocate(w, h, true);
        std::memcpy(af.image.pixels.data(), frame_buf, af.image.pixels.size());
        af.delay_ms = delay_ms;
        frames.push_back(std::move(af));
    }
    return frames;
}

bool encode_webp_bytes(
    const ImageBuffer& img,
    bool lossless,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error
) {
    if (img.empty()) {
        error = "No image data to save.";
        return false;
    }

    WebPConfig config{};
    if (!WebPConfigInit(&config)) {
        error = "Failed to initialize WebP encoder config.";
        return false;
    }
    config.lossless = lossless ? 1 : 0;
    config.quality = lossless ? 75.0f : static_cast<float>(std::clamp(quality, 1, 100));
    config.method = 4;
    if (!WebPValidateConfig(&config)) {
        error = "Invalid WebP encoder configuration.";
        return false;
    }

    WebPPicture pic{};
    if (!WebPPictureInit(&pic)) {
        error = "Failed to initialize WebP picture.";
        return false;
    }
    pic.use_argb = 1;
    pic.width = img.width;
    pic.height = img.height;

    std::vector<uint8_t> straight_bgra;
    unpremultiply_bgra_to_bgra(img, straight_bgra);

    if (!WebPPictureImportBGRA(&pic, straight_bgra.data(), img.stride)) {
        WebPPictureFree(&pic);
        error = "Failed to import BGRA pixels into WebP encoder.";
        return false;
    }

    WebPMemoryWriter writer{};
    WebPMemoryWriterInit(&writer);
    pic.writer = WebPMemoryWrite;
    pic.custom_ptr = &writer;

    const int ok = WebPEncode(&config, &pic);
    WebPPictureFree(&pic);
    if (!ok) {
        WebPMemoryWriterClear(&writer);
        error = "WebP encoding failed.";
        return false;
    }

    if (icc_profile.empty() && exif_tiff.empty()) {
        out_bytes.assign(writer.mem, writer.mem + writer.size);
        WebPMemoryWriterClear(&writer);
        return true;
    }

    // Attach ICCP and/or EXIF via WebPMux
    std::unique_ptr<WebPMux, MuxDeleter> mux(WebPMuxNew());
    WebPData img_data{writer.mem, writer.size};
    if (!mux || WebPMuxSetImage(mux.get(), &img_data, 0) != WEBP_MUX_OK) {
        out_bytes.assign(writer.mem, writer.mem + writer.size);
        WebPMemoryWriterClear(&writer);
        return true;
    }

    if (!icc_profile.empty()) {
        WebPData icc{icc_profile.data(), icc_profile.size()};
        WebPMuxSetChunk(mux.get(), "ICCP", &icc, 0);
    }
    std::vector<uint8_t> norm_exif;
    if (!exif_tiff.empty()) {
        norm_exif = normalize_exif_orientation_to_1(exif_tiff);
        WebPData ex{norm_exif.data(), norm_exif.size()};
        WebPMuxSetChunk(mux.get(), "EXIF", &ex, 0);
    }

    WebPData assembled{};
    if (WebPMuxAssemble(mux.get(), &assembled) == WEBP_MUX_OK && assembled.bytes && assembled.size > 0) {
        out_bytes.assign(assembled.bytes, assembled.bytes + assembled.size);
        WebPDataClear(&assembled);
    } else {
        out_bytes.assign(writer.mem, writer.mem + writer.size);
    }
    WebPMemoryWriterClear(&writer);
    return true;
}

} // namespace viewra
