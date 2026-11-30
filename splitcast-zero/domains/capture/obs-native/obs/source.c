#define _GNU_SOURCE
#include <obs-module.h>
#include <graphics/graphics.h>
#include <inttypes.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "../transport.h"
#include "epoch.h"
#include "import_cache.h"
#include "native_fence.h"

OBS_DECLARE_MODULE()
MODULE_EXPORT const char *obs_module_description(void) { return "Splitcast Zero original Wayland buffer capture (PoC)"; }

struct source {
    obs_source_t *obs;
    struct zc_cache cache;
    struct zc_epoch epoch;
    struct zc_fence_context fence;
    graphics_t *graphics;
    atomic_uint_fast64_t last_use;
    uint64_t drawn, missed, incoherent, wait_ns, wait_max_ns;
    unsigned wait_ms;
    bool failed, trace;
};
static const char *name(void *unused) { (void)unused; return "Splitcast Zero (osu! / trial)"; }
static void *create(obs_data_t *settings, obs_source_t *obs) {
    (void)settings;
    struct source *s = calloc(1, sizeof(*s));
    if (!s) return NULL;
    s->obs = obs;
    atomic_init(&s->last_use, 0);
    const char *trace = getenv("ZC_TRACE");
    s->trace = trace && !strcmp(trace, "1");
    s->wait_ms = ZC_DEFAULT_WAIT_MS;
    const char *wait = getenv("ZC_DEMAND_WAIT_MS");
    if (wait && wait[0] >= '1' && wait[0] <= '6' && !wait[1]) s->wait_ms = (unsigned)(wait[0] - '0');
    return s;
}
static void texture_destroy(void *texture) { gs_texture_destroy(texture); }
static void *texture_import(const struct zc_frame *f, int fd) {
    return gs_texture_create_from_dmabuf(f->width, f->height, f->format, GS_BGRX, 1, &fd,
        &f->stride, &f->offset, &f->modifier);
}
static void clear_cache(struct source *s) {
    if (s->graphics && (s->graphics != gs_get_context() || s->fence.context != eglGetCurrentContext())) {
        zc_cache_abandon(&s->cache);
        if (!s->failed) blog(LOG_ERROR, "[splitcast-zero] graphics context replaced; restart OBS");
        s->failed = true;
    } else zc_cache_clear(&s->cache, texture_destroy);
    atomic_store_explicit(&s->last_use, 0, memory_order_relaxed);
}
static void destroy(void *data) {
    struct source *s = data;
    obs_enter_graphics();
    clear_cache(s);
    obs_leave_graphics();
    blog(LOG_INFO, "[splitcast-zero] summary drawn=%"PRIu64" missed=%"PRIu64" incoherent=%"PRIu64
        " cache_hits=%"PRIu64" cache_misses=%"PRIu64" cache_evictions=%"PRIu64
        " wait_total_ns=%"PRIu64" wait_max_ns=%"PRIu64,
        s->drawn, s->missed, s->incoherent, s->cache.hits, s->cache.misses, s->cache.evictions,
        s->wait_ns, s->wait_max_ns);
    free(s);
}
static uint32_t width(void *data) { (void)data; return ZC_WIDTH; }
static uint32_t height(void *data) { (void)data; return ZC_HEIGHT; }
static bool armed_path(char *path, size_t n) {
    const char *runtime = getenv("XDG_RUNTIME_DIR");
    if (!runtime) return false;
    char dir[256], arm[256];
    struct stat st;
    int r = snprintf(dir, sizeof(dir), "%s/splitcast-zero-obs", runtime);
    if (r < 0 || (size_t)r >= sizeof(dir) || lstat(dir, &st) || !S_ISDIR(st.st_mode) || st.st_uid != getuid() || (st.st_mode & 077)) return false;
    r = snprintf(arm, sizeof(arm), "%s/ARM", dir);
    if (r < 0 || (size_t)r >= sizeof(arm) || lstat(arm, &st) || !S_ISREG(st.st_mode) || st.st_uid != getuid()) return false;
    r = snprintf(path, n, "%s/socket", dir);
    return r >= 0 && (size_t)r < n;
}
static void tick(void *data, float seconds) {
    (void)seconds;
    struct source *s = data;
    uint64_t last = atomic_load_explicit(&s->last_use, memory_order_relaxed);
    if (last && (!obs_source_showing(s->obs) || zc_now_ns() - last > UINT64_C(1000000000))) {
        obs_enter_graphics();
        last = atomic_load_explicit(&s->last_use, memory_order_relaxed);
        if (last && (!obs_source_showing(s->obs) || zc_now_ns() - last > UINT64_C(1000000000))) clear_cache(s);
        obs_leave_graphics();
    }
}
static bool draw_sdr(gs_texture_t *texture) {
    gs_effect_t *effect = obs_get_base_effect(OBS_EFFECT_OPAQUE);
    gs_eparam_t *image = effect ? gs_effect_get_param_by_name(effect, "image") : NULL;
    if (!image) return false;
    bool previous = gs_framebuffer_srgb_enabled();
    bool linear = !gs_get_linear_srgb();
    gs_enable_framebuffer_srgb(linear);
    if (linear) gs_effect_set_texture_srgb(image, texture); else gs_effect_set_texture(image, texture);
    bool drawn = false;
    while (gs_effect_loop(effect, "Draw")) { gs_draw_sprite(texture, 0, 0, 0); drawn = true; }
    gs_effect_set_texture(image, NULL);
    gs_enable_framebuffer_srgb(previous);
    return drawn;
}
static void miss(struct source *s, uint64_t tick, uint64_t target, const char *reason) {
    s->missed++;
    if (s->trace) blog(LOG_DEBUG, "[splitcast-zero] miss tick_ns=%"PRIu64" target=%"PRIu64" reason=%s end_ns=%"PRIu64,
        tick, target, reason, zc_now_ns());
}
static void render(void *data, gs_effect_t *ignored) {
    (void)ignored;
    struct source *s = data;
    char path[256];
    if (s->failed || !obs_source_showing(s->obs) || !armed_path(path, sizeof(path))) { clear_cache(s); return; }
    if ((s->graphics && s->graphics != gs_get_context()) || !zc_fence_init(&s->fence) || gs_get_color_space() != GS_CS_SRGB) {
        s->failed = true;
        blog(LOG_ERROR, "[splitcast-zero] unsupported/changed EGL context or non-SDR canvas; restart source");
        return;
    }
    s->graphics = gs_get_context();
    uint64_t tick_ns = obs_get_video_frame_time();
    uint64_t target = zc_target(&s->epoch, tick_ns);
    uint64_t request_ns = zc_now_ns();
    uint64_t deadline_ns = request_ns + s->wait_ms * UINT64_C(1000000);
    int conn = zc_connect(path);
    if (conn < 0) { miss(s, tick_ns, target, "connect"); return; }
    struct zc_frame frame;
    int fd = -1;
    int got = zc_request_frame(conn, target ? s->epoch.session : 0, target, deadline_ns) == 0 ?
        zc_receive(conn, &frame, &fd, deadline_ns) : -1;
    uint64_t waited = zc_now_ns() - request_ns;
    s->wait_ns += waited;
    if (waited > s->wait_max_ns) s->wait_max_ns = waited;
    const char *reason = got == 0 ? "no_offer" : got != 1 ? "wire_error" :
        !armed_path(path, sizeof(path)) ? "disarmed" : zc_now_ns() >= deadline_ns ? "deadline" :
        !zc_epoch_accept(&s->epoch, tick_ns, &frame) ? "epoch" : NULL;
    if (reason) {
        if (got == 1 && !zc_epoch_accept(&s->epoch, tick_ns, &frame)) s->incoherent++;
        if (fd >= 0) close(fd);
        (void)zc_no_read(conn);
        close(conn);
        miss(s, tick_ns, target, reason);
        return;
    }
    if (zc_begin_read(conn) != 0) { close(fd); close(conn); miss(s, tick_ns, target, "begin_read"); return; }
    if (s->epoch.valid && s->epoch.session != frame.session) clear_cache(s);
    gs_texture_t *texture = zc_cache_get(&s->cache, &frame, fd, texture_import, texture_destroy);
    close(fd);
    bool drawn = texture && draw_sdr(texture);
    /* Even an unsuccessful import may have submitted work. The lease must be fenced. */
    int fence = zc_fence_submit(&s->fence);
    if (fence < 0 || zc_done(conn, fence) != 0) {
        s->failed = true;
        blog(LOG_ERROR, "[splitcast-zero] completion fence unavailable; proxy must fail closed");
    } else if (!drawn) {
        s->failed = true;
        blog(LOG_ERROR, "[splitcast-zero] import/draw failed; fenced, restore fallback");
    } else {
        s->drawn++;
        zc_epoch_drawn(&s->epoch, tick_ns, &frame);
        atomic_store_explicit(&s->last_use, zc_now_ns(), memory_order_relaxed);
        if (s->trace) blog(LOG_DEBUG, "[splitcast-zero] draw session=%"PRIu64" generation=%"PRIu64
            " dev=%"PRIu64" inode=%"PRIu64" commit_ns=%"PRIu64" admission_ns=%"PRIu64
            " request_ns=%"PRIu64" tick_ns=%"PRIu64" fence_submit_ns=%"PRIu64,
            frame.session, frame.generation, frame.device, frame.inode, frame.commit_ns,
            frame.admission_ns, request_ns, tick_ns, zc_now_ns());
    }
    if (fence >= 0) close(fence);
    close(conn);
}
static struct obs_source_info info = {
    .id = "splitcast_zero_osu_trial", .type = OBS_SOURCE_TYPE_INPUT,
    .output_flags = OBS_SOURCE_VIDEO | OBS_SOURCE_CUSTOM_DRAW | OBS_SOURCE_SRGB | OBS_SOURCE_DO_NOT_DUPLICATE,
    .get_name = name, .create = create, .destroy = destroy, .get_width = width, .get_height = height,
    .video_tick = tick, .video_render = render,
};
bool obs_module_load(void) {
    obs_register_source(&info);
    blog(LOG_INFO, "[splitcast-zero] PoC loaded; wire v2; private local only");
    return true;
}
