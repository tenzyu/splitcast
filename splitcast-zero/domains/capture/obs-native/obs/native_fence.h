#ifndef ZC_NATIVE_FENCE_H
#define ZC_NATIVE_FENCE_H
#include <stdbool.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
struct zc_fence_context {
    EGLDisplay display;
    EGLContext context;
    PFNEGLCREATESYNCKHRPROC create;
    PFNEGLDESTROYSYNCKHRPROC destroy;
    PFNEGLDUPNATIVEFENCEFDANDROIDPROC duplicate;
};
bool zc_fence_init(struct zc_fence_context *ctx);
int zc_fence_submit(const struct zc_fence_context *ctx);
#endif
