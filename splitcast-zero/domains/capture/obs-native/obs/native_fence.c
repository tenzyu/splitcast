#include "native_fence.h"
#include <GL/gl.h>
#include <string.h>

static bool has_ext(const char *list, const char *ext) {
    if (!list) return false;
    size_t n = strlen(ext);
    const char *p = list;
    while ((p = strstr(p, ext))) {
        if ((p == list || p[-1] == ' ') && (p[n] == ' ' || !p[n])) return true;
        p += n;
    }
    return false;
}
bool zc_fence_init(struct zc_fence_context *ctx) {
    EGLDisplay d = eglGetCurrentDisplay();
    EGLContext c = eglGetCurrentContext();
    if (d == EGL_NO_DISPLAY || c == EGL_NO_CONTEXT) return false;
    if (ctx->context != EGL_NO_CONTEXT) return ctx->display == d && ctx->context == c;
    const char *extensions = eglQueryString(d, EGL_EXTENSIONS);
    if (!has_ext(extensions, "EGL_ANDROID_native_fence_sync") || !has_ext(extensions, "EGL_KHR_fence_sync")) return false;
    *ctx = (struct zc_fence_context){d, c,
        (PFNEGLCREATESYNCKHRPROC)eglGetProcAddress("eglCreateSyncKHR"),
        (PFNEGLDESTROYSYNCKHRPROC)eglGetProcAddress("eglDestroySyncKHR"),
        (PFNEGLDUPNATIVEFENCEFDANDROIDPROC)eglGetProcAddress("eglDupNativeFenceFDANDROID")};
    return ctx->create && ctx->destroy && ctx->duplicate;
}
int zc_fence_submit(const struct zc_fence_context *ctx) {
    const EGLint attrs[] = {EGL_NONE};
    EGLSyncKHR sync = ctx->create(ctx->display, EGL_SYNC_NATIVE_FENCE_ANDROID, attrs);
    if (sync == EGL_NO_SYNC_KHR) return -1;
    glFlush();
    int fd = ctx->duplicate(ctx->display, sync);
    ctx->destroy(ctx->display, sync);
    return fd;
}
