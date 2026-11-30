#define _GNU_SOURCE
#include <obs-module.h>
#include <graphics/graphics.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/gl.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "../transport.h"

OBS_DECLARE_MODULE()
MODULE_EXPORT const char *obs_module_description(void) {return "Splitcast Zero original Wayland buffer capture (trial)";}
struct source {obs_source_t *obs; uint64_t drawn, missed; bool failed;};
static const char *name(void *unused) {(void)unused;return "Splitcast Zero (osu! / trial)";}
static void *create(obs_data_t *settings, obs_source_t *obs) {
    (void)settings;struct source *s=calloc(1,sizeof(*s));if(s)s->obs=obs;return s;
}
static void destroy(void *data) {struct source *s=data;blog(LOG_INFO,"[splitcast-zero] summary drawn=%"PRIu64" missed=%"PRIu64,s->drawn,s->missed);free(s);}
static uint32_t width(void *data){(void)data;return ZC_WIDTH;}
static uint32_t height(void *data){(void)data;return ZC_HEIGHT;}
static bool armed_path(char *path,size_t n){
    const char *runtime=getenv("XDG_RUNTIME_DIR");if(!runtime)return false;
    char dir[256], arm[256];struct stat st;
    int r=snprintf(dir,sizeof(dir),"%s/splitcast-zero-obs",runtime);
    if(r<0||(size_t)r>=sizeof(dir)||lstat(dir,&st)||!S_ISDIR(st.st_mode)||st.st_uid!=getuid()||(st.st_mode&077))return false;
    r=snprintf(arm,sizeof(arm),"%s/ARM",dir);
    if(r<0||(size_t)r>=sizeof(arm)||lstat(arm,&st)||!S_ISREG(st.st_mode)||st.st_uid!=getuid())return false;
    r=snprintf(path,n,"%s/socket",dir);
    return r>=0&&(size_t)r<n;
}
static bool has_ext(const char *list,const char *ext){
    if(!list)return false;
    size_t n=strlen(ext);const char *p=list;
    while((p=strstr(p,ext))){if((p==list||p[-1]==' ')&&(p[n]==' '||!p[n]))return true;p+=n;}
    return false;
}
static void render(void *data,gs_effect_t *ignored){
    (void)ignored;struct source *s=data;char path[256];
    if(s->failed||!obs_source_showing(s->obs)||!armed_path(path,sizeof(path)))return;
    EGLDisplay d=eglGetCurrentDisplay();
    PFNEGLCREATESYNCKHRPROC create_sync=(PFNEGLCREATESYNCKHRPROC)eglGetProcAddress("eglCreateSyncKHR");
    PFNEGLDESTROYSYNCKHRPROC destroy_sync=(PFNEGLDESTROYSYNCKHRPROC)eglGetProcAddress("eglDestroySyncKHR");
    PFNEGLDUPNATIVEFENCEFDANDROIDPROC dup_fence=(PFNEGLDUPNATIVEFENCEFDANDROIDPROC)eglGetProcAddress("eglDupNativeFenceFDANDROID");
    if(d==EGL_NO_DISPLAY||eglGetCurrentContext()==EGL_NO_CONTEXT||!create_sync||!destroy_sync||!dup_fence||!has_ext(eglQueryString(d,EGL_EXTENSIONS),"EGL_ANDROID_native_fence_sync")||!has_ext(eglQueryString(d,EGL_EXTENSIONS),"EGL_KHR_fence_sync")){
        s->failed=true;blog(LOG_ERROR,"[splitcast-zero] unsupported OBS EGL native fence context; no capture");return;
    }
    /* The trial is SDR only, with the opaque effect and no extra render target. */
    if(gs_get_color_space()!=GS_CS_SRGB){s->failed=true;blog(LOG_ERROR,"[splitcast-zero] non-SDR canvas unsupported");return;}
    int conn=zc_connect(path);if(conn<0){s->missed++;return;}
    struct zc_frame f;int fd=-1;uint64_t request=zc_now_ns();uint64_t tick=obs_get_video_frame_time();
    int got=zc_receive(conn,&f,&fd);
    if(got!=1||!armed_path(path,sizeof(path))){
        if(fd>=0)close(fd);
        (void)zc_no_read(conn);close(conn);s->missed++;return;
    }
    if(zc_begin_read(conn)!=0){close(fd);close(conn);s->missed++;return;}
    gs_texture_t *tex=gs_texture_create_from_dmabuf(f.width,f.height,f.format,GS_BGRX,1,&fd,&f.stride,&f.offset,&f.modifier);
    close(fd);
    bool drawn=false;
    if(tex){
        gs_effect_t *effect=obs_get_base_effect(OBS_EFFECT_OPAQUE);
        gs_eparam_t *image=effect?gs_effect_get_param_by_name(effect,"image"):NULL;
        if(image){
            bool previous=gs_framebuffer_srgb_enabled();
            bool linear=!gs_get_linear_srgb();
            gs_enable_framebuffer_srgb(linear);
            if(linear)gs_effect_set_texture_srgb(image,tex);else gs_effect_set_texture(image,tex);
            while(gs_effect_loop(effect,"Draw")){gs_draw_sprite(tex,0,0,0);drawn=true;}
            gs_effect_set_texture(image,NULL);
            gs_enable_framebuffer_srgb(previous);
        }
        gs_texture_destroy(tex);
    }
    /* Even an unsuccessful import may have submitted work. Never send CANCEL after import. */
    const EGLint attrib[]={EGL_NONE};
    EGLSyncKHR sync=create_sync(d,EGL_SYNC_NATIVE_FENCE_ANDROID,attrib);
    int fence=-1;
    if(sync!=EGL_NO_SYNC_KHR){glFlush();fence=dup_fence(d,sync);destroy_sync(d,sync);}
    if(fence<0||zc_done(conn,fence)!=0){
        s->failed=true;blog(LOG_ERROR,"[splitcast-zero] completion fence unavailable; proxy must fail closed");
    } else if(!drawn){s->failed=true;blog(LOG_ERROR,"[splitcast-zero] import/draw failed; fenced, disable source and restore fallback");}
    else {
        s->drawn++;
        blog(LOG_DEBUG,"[splitcast-zero] draw generation=%"PRIu64" dev=%"PRIu64" inode=%"PRIu64" commit_ns=%"PRIu64" admission_ns=%"PRIu64" request_ns=%"PRIu64" tick_ns=%"PRIu64" fence_submit_ns=%"PRIu64,f.generation,f.device,f.inode,f.commit_ns,f.admission_ns,request,tick,zc_now_ns());
    }
    if(fence>=0)close(fence);
    close(conn);
}
static struct obs_source_info info={.id="splitcast_zero_osu_trial",.type=OBS_SOURCE_TYPE_INPUT,.output_flags=OBS_SOURCE_VIDEO|OBS_SOURCE_CUSTOM_DRAW|OBS_SOURCE_SRGB|OBS_SOURCE_DO_NOT_DUPLICATE,.get_name=name,.create=create,.destroy=destroy,.get_width=width,.get_height=height,.video_render=render};
bool obs_module_load(void){obs_register_source(&info);blog(LOG_INFO,"[splitcast-zero] trial loaded; private local only");return true;}
