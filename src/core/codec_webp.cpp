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

void extract_webp_metadata_only(
    std::span<const uint8_t> bytes,
    std::vector<uint8_t>& out_icc,
    std::vector<uint8_t>& out_exif_tiff
) {
    out_icc.clear();
    out_exif_tiff.clear();
    if (bytes.empty()) return;

    WebPData data{bytes.data(), bytes.size()};
    std::unique_ptr<WebPDemuxer, DemuxDeleter> demux(WebPDemux(&data));
    if (!demux) return;

    const uint32_t flags = WebPDemuxGetI(demux.get(), WEBP_FF_FORMAT_FLAGS);
    WebPChunkIterator chunk{};
    if ((flags & ICCP_FLAG) && WebPDemuxGetChunk(demux.get(), "ICCP", 1, &chunk)) {
        out_icc.assign(chunk.chunk.bytes, chunk.chunk.bytes + chunk.chunk.size);
        WebPDemuxReleaseChunkIterator(&chunk);
    }
    if ((flags & EXIF_FLAG) && WebPDemuxGetChunk(demux.get(), "EXIF", 1, &chunk)) {
        out_exif_tiff.assign(chunk.chunk.bytes, chunk.chunk.bytes + chunk.chunk.size);
        WebPDemuxReleaseChunkIterator(&chunk);
    }
}

WebpDecodedInfo decode_webp_memory(std::span<const uint8_t> bytes, bool raw_straight_no_icc) {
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

    // Decode first composited frame (premultiplied BGRA for display, straight BGRA for lossless rotation)
    WebPAnimDecoderOptions dec_opts{};
    WebPAnimDecoderOptionsInit(&dec_opts);
    dec_opts.color_mode = raw_straight_no_icc ? MODE_BGRA : MODE_bgrA;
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

    const int w = static_cast<int>(anim_info.canvas_width);
    const int h = static_cast<int>(anim_info.canvas_height);
    const bool may_alpha = (flags & ALPHA_FLAG) != 0;
    ImageBuffer buf = ImageBuffer::allocate(w, h, may_alpha);
    if (buf.empty()) {
        info.error = "WebP image dimensions exceed safe memory limits.";
        return info;
    }

    uint8_t* frame_buf = nullptr;
    int timestamp = 0;
    if (!WebPAnimDecoderGetNext(dec.get(), &frame_buf, &timestamp) || !frame_buf) {
        info.error = "Unable to decode WebP frame.";
        return info;
    }

    std::memcpy(buf.pixels.data(), frame_buf, buf.pixels.size());

    if (may_alpha) {
        bool any_alpha = false;
        const size_t total = static_cast<size_t>(w) * static_cast<size_t>(h);
        for (size_t i = 0; i < total; ++i) {
            if (buf.pixels[i * 4 + 3] < 255) { any_alpha = true; break; }
        }
        buf.has_alpha = any_alpha;
    }

    if (!raw_straight_no_icc && !info.icc_profile.empty()) {
        apply_icc_to_srgb(buf, info.icc_profile);
    }

    if (!info.is_animated && orientation >= 2 && orientation <= 8) {
        buf = apply_exif_orientation(buf, orientation);
    }

    info.color_mode = buf.has_alpha ? "RGBA" : "RGB";
    info.image = std::move(buf);
    return info;
}

std::vector<AnimationFrame> decode_webp_animation_frames(
    std::span<const uint8_t> bytes,
    size_t max_total_bytes,
    bool* out_complete
) {
    if (out_complete) *out_complete = false;
    std::vector<AnimationFrame> frames;
    if (bytes.empty()) return frames;

    std::vector<uint8_t> icc_profile;
    std::vector<uint8_t> unused_exif;
    extract_webp_metadata_only(bytes, icc_profile, unused_exif);
    const bool apply_icc = !icc_profile.empty() && !is_srgb_icc_profile(icc_profile);

    WebPData data{bytes.data(), bytes.size()};
    WebPAnimDecoderOptions dec_opts{};
    WebPAnimDecoderOptionsInit(&dec_opts);
    dec_opts.color_mode = MODE_bgrA;
    dec_opts.use_threads = 1;

    std::unique_ptr<WebPAnimDecoder, AnimDecDeleter> dec(WebPAnimDecoderNew(&data, &dec_opts));
    if (!dec) return frames;

    WebPAnimInfo anim_info{};
    if (!WebPAnimDecoderGetInfo(dec.get(), &anim_info) || anim_info.canvas_width == 0 || anim_info.canvas_height == 0) {
        return frames;
    }

    const int w = static_cast<int>(anim_info.canvas_width);
    const int h = static_cast<int>(anim_info.canvas_height);
    const uint64_t frame_bytes = static_cast<uint64_t>(w) * static_cast<uint64_t>(h) * 4ULL;
    if (frame_bytes == 0 || frame_bytes > kMaxImageBytes) return frames;

    int prev_ts = 0;
    size_t total_bytes = 0;
    bool hit_budget = false;

    while (WebPAnimDecoderHasMoreFrames(dec.get())) {
        if (!frames.empty() && max_total_bytes > 0 && total_bytes + frame_bytes > max_total_bytes) {
            hit_budget = true;
            break;
        }
        uint8_t* frame_buf = nullptr;
        int ts = 0;
        if (!WebPAnimDecoderGetNext(dec.get(), &frame_buf, &ts) || !frame_buf) break;
        int delta = ts - prev_ts;
        prev_ts = ts;
        uint32_t delay_ms = (delta <= 10) ? 100u : static_cast<uint32_t>(delta);

        AnimationFrame af;
        af.image = ImageBuffer::allocate(w, h, true);
        if (af.image.empty()) {
            hit_budget = true;
            break;
        }
        std::memcpy(af.image.pixels.data(), frame_buf, af.image.pixels.size());
        if (apply_icc) {
            apply_icc_to_srgb(af.image, icc_profile);
        }
        af.delay_ms = delay_ms;
        total_bytes += af.image.byte_size();
        frames.push_back(std::move(af));
    }

    if (out_complete) *out_complete = !hit_budget;
    return frames;
}

bool encode_webp_bytes(
    const ImageBuffer& img,
    bool lossless,
    int quality,
    std::span<const uint8_t> icc_profile,
    std::span<const uint8_t> exif_tiff,
    std::vector<uint8_t>& out_bytes,
    std::string& error,
    bool input_is_straight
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
    const uint8_t* import_ptr = img.pixels.data();
    if (!input_is_straight && img.has_alpha) {
        unpremultiply_bgra_to_bgra(img, straight_bgra);
        import_ptr = straight_bgra.data();
    }

    if (!WebPPictureImportBGRA(&pic, import_ptr, img.stride)) {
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
