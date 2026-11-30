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
#include "import_cache.h"
#include "native_fence.h"

OBS_DECLARE_MODULE()
MODULE_EXPORT const char *obs_module_description(void) { return "Splitcast Zero original Wayland buffer capture (PoC)"; }

struct source {
    obs_source_t *obs;
    struct zc_cache cache;
    struct zc_frame held;
    gs_texture_t *texture;
    int pin;
    uint64_t attempted_tick;
    bool attempted;
    dev_t arm_dev;
    ino_t arm_ino;
    struct zc_fence_context fence;
    graphics_t *graphics;
    atomic_uint_fast64_t last_use;
    uint64_t drawn, repeated, missed, acquired, wait_ns, wait_max_ns;
    unsigned wait_ms;
    bool failed, trace;
};
static atomic_bool source_exists;
static const char *name(void *unused) { (void)unused; return "Splitcast Zero (osu! / trial)"; }
static void *create(obs_data_t *settings, obs_source_t *obs) {
    (void)settings;
    if (atomic_exchange(&source_exists, true)) return NULL;
    struct source *s = calloc(1, sizeof(*s));
    if (!s) { atomic_store(&source_exists, false); return NULL; }
    s->obs = obs;
    s->pin = -1;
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
static bool finish_pin(struct source *s, int pin) {
    int fence = zc_fence_submit(&s->fence);
    bool ok = fence >= 0 && zc_done(pin, fence) == 0;
    if (fence >= 0) close(fence);
    close(pin);
    if (!ok) { s->failed = true; blog(LOG_ERROR, "[splitcast-zero] pin completion uncertain; fail closed"); }
    return ok;
}
static void clear_cache(struct source *s) {
    if (s->graphics && (s->graphics != gs_get_context() || s->fence.context != eglGetCurrentContext())) {
        if (s->pin >= 0) close(s->pin); /* no completion claim on an unrelated context */
        zc_cache_abandon(&s->cache);
        if (!s->failed) blog(LOG_ERROR, "[splitcast-zero] graphics context replaced; restart OBS");
        s->failed = true;
    } else {
        if (s->pin >= 0) (void)finish_pin(s, s->pin);
        zc_cache_clear(&s->cache, texture_destroy);
    }
    s->pin = -1; s->texture = NULL; s->held = (struct zc_frame){0}; s->attempted = false;
    atomic_store_explicit(&s->last_use, 0, memory_order_relaxed);
}
static void destroy(void *data) {
    struct source *s = data;
    obs_enter_graphics();
    clear_cache(s);
    obs_leave_graphics();
    blog(LOG_INFO, "[splitcast-zero] summary drawn=%"PRIu64" missed=%"PRIu64" acquired=%"PRIu64" repeated=%"PRIu64
        " cache_hits=%"PRIu64" cache_misses=%"PRIu64" cache_evictions=%"PRIu64
        " wait_total_ns=%"PRIu64" wait_max_ns=%"PRIu64,
        s->drawn, s->missed, s->acquired, s->repeated, s->cache.hits, s->cache.misses, s->cache.evictions,
        s->wait_ns, s->wait_max_ns);
    free(s);
    atomic_store(&source_exists, false);
}
static uint32_t width(void *data) { (void)data; return ZC_WIDTH; }
static uint32_t height(void *data) { (void)data; return ZC_HEIGHT; }
static bool armed_path(char *path, size_t n, struct stat *identity) {
    const char *runtime = getenv("XDG_RUNTIME_DIR");
    if (!runtime) return false;
    char dir[256], arm[256];
    struct stat st;
    int r = snprintf(dir, sizeof(dir), "%s/splitcast-zero-obs", runtime);
    if (r < 0 || (size_t)r >= sizeof(dir) || lstat(dir, &st) || !S_ISDIR(st.st_mode) || st.st_uid != getuid() || (st.st_mode & 077)) return false;
    r = snprintf(arm, sizeof(arm), "%s/ARM", dir);
    if (r < 0 || (size_t)r >= sizeof(arm) || lstat(arm, &st) || !S_ISREG(st.st_mode) || st.st_uid != getuid()) return false;
    if (identity) *identity = st;
    r = snprintf(path, n, "%s/socket", dir);
    return r >= 0 && (size_t)r < n;
}
static void tick(void *data, float seconds) {
    (void)seconds;
    struct source *s = data;
    uint64_t last = atomic_load_explicit(&s->last_use, memory_order_relaxed);
    char path[256];
    if (last && (!obs_source_showing(s->obs) || !armed_path(path, sizeof(path), NULL) || zc_now_ns() - last > UINT64_C(1000000000))) {
        obs_enter_graphics();
        last = atomic_load_explicit(&s->last_use, memory_order_relaxed);
        if (last && (!obs_source_showing(s->obs) || !armed_path(path, sizeof(path), NULL) || zc_now_ns() - last > UINT64_C(1000000000))) clear_cache(s);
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
static bool refresh(struct source *s, const char *path, uint64_t tick) {
    uint64_t request_ns = zc_now_ns();
    uint64_t deadline_ns = request_ns + s->wait_ms * UINT64_C(1000000);
    int conn = zc_connect(path);
    if (conn < 0) return false;
    struct zc_frame frame;
    int fd = -1;
    int got = zc_request_frame(conn, s->held.session, s->held.generation, deadline_ns) == 0 ?
        zc_receive(conn, &frame, &fd, deadline_ns) : -1;
    uint64_t waited = zc_now_ns() - request_ns;
    s->wait_ns += waited;
    if (waited > s->wait_max_ns) s->wait_max_ns = waited;
    char current[256];
    if (got != 1 || !armed_path(current, sizeof(current), NULL) || zc_now_ns() >= deadline_ns ||
        (s->pin >= 0 && (frame.session != s->held.session || frame.generation <= s->held.generation))) {
        if (fd >= 0) close(fd);
        (void)zc_no_read(conn); close(conn); return false;
    }
    if (zc_begin_read(conn) != 0) { close(fd); close(conn); return false; }
    /* The old held texture was the most recently acquired cache entry. Cache
       misses cannot evict it (capacity >=2, no other callers of zc_cache_get). */
    _Static_assert(ZC_CACHE_CAPACITY >= 2, "old pin must survive replacement import");
    gs_texture_t *texture = zc_cache_get(&s->cache, &frame, fd, texture_import, texture_destroy);
    close(fd);
    if (!texture) { (void)finish_pin(s, conn); return false; }
    if (s->pin >= 0 && !finish_pin(s, s->pin)) {
        s->pin = -1; s->texture = NULL; (void)finish_pin(s, conn); return false;
    }
    s->pin = conn; s->held = frame; s->texture = texture; s->acquired++;
    if (s->trace) blog(LOG_DEBUG, "[splitcast-zero] acquired session=%"PRIu64" generation=%"PRIu64" tick_ns=%"PRIu64,
        frame.session, frame.generation, tick);
    return true;
}
static void render(void *data, gs_effect_t *ignored) {
    (void)ignored;
    struct source *s = data;
    char path[256];
    if (s->failed || !obs_source_showing(s->obs)) { clear_cache(s); return; }
    struct stat arm;
    if (!armed_path(path, sizeof(path), &arm)) { clear_cache(s); return; }
    if ((s->graphics && s->graphics != gs_get_context()) || !zc_fence_init(&s->fence) || gs_get_color_space() != GS_CS_SRGB) {
        s->failed = true; clear_cache(s);
        blog(LOG_ERROR, "[splitcast-zero] unsupported/changed EGL context or non-SDR canvas; restart source");
        return;
    }
    s->graphics = gs_get_context();
    if (s->pin >= 0 && (!zc_pin_alive(s->pin) || s->arm_dev != arm.st_dev || s->arm_ino != arm.st_ino)) {
        clear_cache(s); return;
    }
    uint64_t tick_ns = obs_get_video_frame_time();
    if (!s->attempted || s->attempted_tick != tick_ns) {
        s->attempted = true; s->attempted_tick = tick_ns;
        if (!refresh(s, path, tick_ns)) { s->missed++; if (s->pin >= 0) s->repeated++; }
    }
    /* No fresh offer is normal. Do not drop the last authorized image. All
       preview/program/filter renders within this tick use the same pin. */
    struct stat after;
    if (s->failed || !armed_path(path, sizeof(path), &after) || after.st_dev != arm.st_dev || after.st_ino != arm.st_ino ||
        (s->pin >= 0 && !zc_pin_alive(s->pin))) { clear_cache(s); return; }
    s->arm_dev = arm.st_dev; s->arm_ino = arm.st_ino;
    if (s->pin < 0) return; /* initial acquisition only, or deliberate fail closed */
    if (!draw_sdr(s->texture)) { s->failed = true; clear_cache(s); return; }
    s->drawn++;
    atomic_store_explicit(&s->last_use, zc_now_ns(), memory_order_relaxed);
    if (s->trace) blog(LOG_DEBUG, "[splitcast-zero] draw session=%"PRIu64" generation=%"PRIu64" tick_ns=%"PRIu64,
        s->held.session, s->held.generation, tick_ns);
}
static struct obs_source_info info = {
    .id = "splitcast_zero_osu_trial", .type = OBS_SOURCE_TYPE_INPUT,
    .output_flags = OBS_SOURCE_VIDEO | OBS_SOURCE_CUSTOM_DRAW | OBS_SOURCE_SRGB | OBS_SOURCE_DO_NOT_DUPLICATE,
    .get_name = name, .create = create, .destroy = destroy, .get_width = width, .get_height = height,
    .video_tick = tick, .video_render = render,
};
bool obs_module_load(void) {
    obs_register_source(&info);
    blog(LOG_INFO, "[splitcast-zero] PoC loaded; wire v3 retained; private local only");
    return true;
}
