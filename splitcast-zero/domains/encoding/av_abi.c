/* Diagnostic-only FFmpeg adapter. The initialized display and NV12 ID
 * are borrowed from the caller and outlive codec drain and destruction. */
#include <errno.h>
#include <limits.h>
#include <stdint.h>
#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <libavutil/opt.h>

static int open_codec(void *display, int w, int h, int cw, int ch, int64_t rate,
                      int gop, int persistent, AVCodecContext **out) {
    AVBufferRef *device = NULL, *frames = NULL;
    AVCodecContext *ctx = NULL;
    const AVCodec *codec = avcodec_find_encoder_by_name("h264_vaapi");
    int r = AVERROR(ENOMEM);
    *out = NULL;
    if (!codec) return AVERROR_ENCODER_NOT_FOUND;
    if (rate <= 0 || rate > INT_MAX) return AVERROR(EINVAL);
    device = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VAAPI);
    if (!device) goto done;
    AVHWDeviceContext *dev = (AVHWDeviceContext *)device->data;
    ((AVVAAPIDeviceContext *)dev->hwctx)->display = display;
    r = av_hwdevice_ctx_init(device);
    if (r < 0) goto done;
    r = AVERROR(ENOMEM);
    frames = av_hwframe_ctx_alloc(device);
    if (!frames) goto done;
    AVHWFramesContext *hw = (AVHWFramesContext *)frames->data;
    hw->format = AV_PIX_FMT_VAAPI;
    hw->sw_format = AV_PIX_FMT_NV12;
    hw->width = cw;
    hw->height = ch;
    r = av_hwframe_ctx_init(frames);
    if (r < 0) goto done;
    r = AVERROR(ENOMEM);
    ctx = avcodec_alloc_context3(codec);
    if (!ctx) goto done;
    ctx->width = w; ctx->height = h;
    ctx->pix_fmt = AV_PIX_FMT_VAAPI;
    ctx->time_base = (AVRational){1,persistent ? 1000000 : 60};
    ctx->framerate = (AVRational){60,1};
    ctx->gop_size = gop; ctx->max_b_frames = 0;
    /* The transport owns the target. Match the R10 OBS reference's
     * one-second HRD/CPB instead of implicitly selecting unconstrained AVBR.
     * This is a coded-rate constraint, not a frame queue or pacer. */
    ctx->bit_rate = rate;
    ctx->rc_max_rate = rate;
    ctx->rc_buffer_size = (int)rate;
    ctx->rc_initial_buffer_occupancy = (int)rate;
    r = av_opt_set(ctx->priv_data, "rc_mode", "CBR", 0);
    if (r < 0) goto done;
    if (persistent) ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
    ctx->color_primaries = AVCOL_PRI_BT709;
    ctx->color_trc = AVCOL_TRC_BT709;
    ctx->colorspace = AVCOL_SPC_BT709;
    ctx->color_range = AVCOL_RANGE_MPEG;
    ctx->hw_frames_ctx = av_buffer_ref(frames);
    if (!ctx->hw_frames_ctx) goto done;
    r = av_opt_set_int(ctx->priv_data, "async_depth", 1, 0);
    if (r < 0) goto done;
    r = avcodec_open2(ctx, codec, NULL);
    if (r < 0) goto done;
    *out = ctx; ctx = NULL;
done:
    avcodec_free_context(&ctx);
    av_buffer_unref(&frames);
    av_buffer_unref(&device);
    return r;
}
int zc_av_open(void *display, int w, int h, int cw, int ch, AVCodecContext **out) {
    return open_codec(display,w,h,cw,ch,12000000,60,0,out);
}
int zc_av_open_persistent(void *display, int w, int h, int cw, int ch,
                          int64_t rate, int gop, AVCodecContext **out) {
    if (rate <= 0 || gop <= 0) return AVERROR(EINVAL);
    return open_codec(display,w,h,cw,ch,rate,gop,1,out);
}
int zc_av_available(void) { return avcodec_find_encoder_by_name("h264_vaapi") != NULL; }
static void borrowed_surface(void *opaque, uint8_t *data) {
    (void)opaque; (void)data;
}
/* Borrowed hardware frame. Caller keeps the surface alive until codec close
 * and real native completion; no CPU mapping or raw image transfer. */
int zc_av_encode_once(AVCodecContext *ctx, uint32_t id, uint64_t *bytes,
                      unsigned *packets, unsigned *keys) {
    AVFrame *frame = av_frame_alloc();
    AVPacket *packet = av_packet_alloc();
    int r = AVERROR(ENOMEM), draining = 0;
    *bytes = 0; *packets = 0; *keys = 0;
    if (!frame || !packet) goto done;
    frame->format = AV_PIX_FMT_VAAPI;
    frame->width = ctx->width; frame->height = ctx->height;
    frame->pts = 0; frame->pict_type = AV_PICTURE_TYPE_I;
    frame->color_primaries = ctx->color_primaries;
    frame->color_trc = ctx->color_trc;
    frame->colorspace = ctx->colorspace;
    frame->color_range = ctx->color_range;
    frame->hw_frames_ctx = av_buffer_ref(ctx->hw_frames_ctx);
    frame->buf[0] = av_buffer_create((uint8_t *)(uintptr_t)id, sizeof(id),
        borrowed_surface, NULL, AV_BUFFER_FLAG_READONLY);
    if (!frame->hw_frames_ctx || !frame->buf[0]) goto done;
    frame->data[3] = frame->buf[0]->data;
    r = avcodec_send_frame(ctx, frame);
    if (r < 0) goto done;
    for (;;) {
        r = avcodec_receive_packet(ctx, packet);
        if (r == AVERROR(EAGAIN) && !draining) {
            r = avcodec_send_frame(ctx, NULL);
            if (r < 0) goto done;
            draining = 1;
            continue;
        }
        if (r == AVERROR_EOF && draining) { r = 0; break; }
        if (r < 0) goto done;
        if (packet->size <= 0 || *packets >= 1) { r = AVERROR_INVALIDDATA; goto done; }
        *bytes += (uint64_t)packet->size;
        ++*packets;
        if (packet->flags & AV_PKT_FLAG_KEY) ++*keys;
        av_packet_unref(packet);
    }
    if (*packets != 1 || *keys != 1 || !*bytes) r = AVERROR_INVALIDDATA;
done:
    av_packet_free(&packet);
    av_frame_free(&frame);
    return r;
}
void zc_av_close(AVCodecContext *ctx) { avcodec_free_context(&ctx); }

/* One native input, one immediate coded AU; never drain/reopen on a normal
 * submission. A retained AVBuffer reference is an explicit negative result.
 * On ANY error the caller must close the codec before releasing the input.
 * The caller also synchronizes the VA surface before releasing its owner. */
struct zc_av_packet {
    AVPacket *packet;
    const uint8_t *data;
    size_t size;
    int64_t pts, dts;
};
int zc_av_picture(AVCodecContext *ctx, uint32_t id, int64_t pts, int force,
                  struct zc_av_packet *out) {
    AVFrame *frame = av_frame_alloc();
    AVPacket *packet = av_packet_alloc();
    AVBufferRef *guard = NULL;
    int r = AVERROR(ENOMEM);
    *out = (struct zc_av_packet){0};
    if (!frame || !packet) goto done;
    frame->format = AV_PIX_FMT_VAAPI;
    frame->width = ctx->width; frame->height = ctx->height;
    frame->pts = pts; frame->pict_type = force ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
    frame->color_primaries = ctx->color_primaries;
    frame->color_trc = ctx->color_trc;
    frame->colorspace = ctx->colorspace;
    frame->color_range = ctx->color_range;
    frame->hw_frames_ctx = av_buffer_ref(ctx->hw_frames_ctx);
    frame->buf[0] = av_buffer_create((uint8_t *)(uintptr_t)id, sizeof(id),
        borrowed_surface, NULL, AV_BUFFER_FLAG_READONLY);
    if (!frame->hw_frames_ctx || !frame->buf[0]) goto done;
    guard = av_buffer_ref(frame->buf[0]);
    if (!guard) goto done;
    frame->data[3] = frame->buf[0]->data;
    r = avcodec_send_frame(ctx, frame);
    if (r < 0) goto done;
    av_frame_free(&frame);
    r = avcodec_receive_packet(ctx, packet);
    if (r < 0) goto done;
    if (packet->size <= 0 || packet->pts != pts || packet->dts != pts ||
        av_buffer_get_ref_count(guard) != 1) {
        r = AVERROR_INVALIDDATA; goto done;
    }
    out->packet = packet; packet = NULL;
    out->data = out->packet->data;
    out->size = (size_t)out->packet->size;
    out->pts = out->packet->pts; out->dts = out->packet->dts;
    r = 0;
done:
    av_buffer_unref(&guard);
    av_packet_free(&packet);
    av_frame_free(&frame);
    return r;
}
void zc_av_packet_free(struct zc_av_packet *p) {
    av_packet_free(&p->packet);
    *p = (struct zc_av_packet){0};
}
