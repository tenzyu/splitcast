/* Compile the actual adapter with mocked graphics/transport boundaries.
 * No claim about real EGL/OBS ABI, GPU fences or physical presentation. */
#include "../obs/source.c"
#include <assert.h>
#include <fcntl.h>
#include <sys/eventfd.h>
static uint64_t now = 100000000, tick_id = 1, offered = 1, target;
static unsigned draws, last_draw, requests, completes, imports, begin_reads;
static bool offer_available = true, peer_alive = true, loop;
static int storage[3];
static char source_marker[512];
static bool rotate_offer, fail_completion;
static void rotate_source(void) {
    assert(!unlink(source_marker));
    int f = open(source_marker, O_CREAT | O_EXCL | O_WRONLY, 0600);
    assert(f >= 0); close(f);
}
bool obs_source_showing(obs_source_t *o) { return o->showing; }
uint64_t obs_get_video_frame_time(void) { return tick_id; }
void obs_enter_graphics(void) {} void obs_leave_graphics(void) {}
void obs_register_source(struct obs_source_info *s) { (void)s; }
void blog(int level, const char *fmt, ...) { (void)level; (void)fmt; }
void gs_texture_destroy(gs_texture_t *t) { free(t); }
gs_texture_t *gs_texture_create_from_dmabuf(uint32_t w, uint32_t h, uint32_t f, int c, uint32_t n, const int *fd, const uint32_t *stride, const uint32_t *off, const uint64_t *mod) {
    (void)w;(void)h;(void)f;(void)c;(void)n;(void)fd;(void)stride;(void)off;(void)mod;
    gs_texture_t *t = malloc(sizeof(*t)); assert(t); t->id = ++imports; return t;
}
graphics_t *gs_get_context(void) { return (void *)1; }
int gs_get_color_space(void) { return GS_CS_SRGB; }
gs_effect_t *obs_get_base_effect(int x) { (void)x; return (void *)1; }
gs_eparam_t *gs_effect_get_param_by_name(gs_effect_t *e, const char *n) { (void)e; (void)n; return (void *)1; }
bool gs_framebuffer_srgb_enabled(void) { return false; } bool gs_get_linear_srgb(void) { return false; }
void gs_enable_framebuffer_srgb(bool x) { (void)x; }
void gs_effect_set_texture_srgb(gs_eparam_t *p, gs_texture_t *t) { (void)p;(void)t; }
void gs_effect_set_texture(gs_eparam_t *p, gs_texture_t *t) { (void)p;(void)t; }
bool gs_effect_loop(gs_effect_t *e, const char *n) { (void)e; (void)n; loop = !loop; return loop; }
void gs_draw_sprite(gs_texture_t *t, uint32_t flags, uint32_t w, uint32_t h) { (void)flags;(void)w;(void)h; draws++; last_draw=t->id; }
EGLContext eglGetCurrentContext(void) { return (void *)1; }
bool zc_fence_init(struct zc_fence_context *c) { c->context = eglGetCurrentContext(); return true; }
int zc_fence_submit(const struct zc_fence_context *c) { (void)c; return eventfd(0, EFD_CLOEXEC); }
uint64_t zc_now_ns(void) { return now += 1000; }
int zc_connect(const char *p) { (void)p; return eventfd(0,EFD_CLOEXEC); }
int zc_request_frame(int s, uint64_t session, uint64_t generation, uint64_t deadline) { (void)s;(void)deadline; assert((session == 0) == (generation == 0)); requests++; target=generation; return 0; }
int zc_receive(int s, struct zc_frame *f, int *fd, uint64_t deadline) {
    (void)s;(void)deadline; *fd=-1;
    if (!offer_available || offered <= target) return 0;
    if (rotate_offer) { rotate_source(); rotate_offer = false; }
    *fd = dup(storage[offered % 3]); struct stat st; assert(!fstat(*fd,&st));
    *f=(struct zc_frame){.session=42,.generation=offered,.device=st.st_dev,.inode=st.st_ino,.width=ZC_WIDTH,.height=ZC_HEIGHT,.format=ZC_FORMAT,.stride=ZC_STRIDE,.modifier=ZC_MODIFIER}; return 1;
}
int zc_begin_read(int s) { assert(s>=0); begin_reads++; return 0; }
int zc_no_read(int s) { (void)s; return 0; }
int zc_done(int s,int f) { assert(s>=0&&f>=0); completes++; return fail_completion ? -1 : 0; }
int zc_pin_alive(int s) { return peer_alive && fcntl(s,F_GETFD)>=0; }
int main(void) {
    char dir[]="/tmp/zc-source.XXXXXX", root[256], arm[512]; assert(mkdtemp(dir));
    assert(setenv("XDG_RUNTIME_DIR",dir,1)==0);
    snprintf(root,sizeof(root),"%s/splitcast-zero-obs",dir); assert(!mkdir(root,0700));
    snprintf(arm,sizeof(arm),"%s/ARM",root); int f=open(arm,O_CREAT|O_WRONLY,0600);assert(f>=0);close(f);
    snprintf(source_marker,sizeof(source_marker),"%s/SOURCE",root);
    f=open(source_marker,O_CREAT|O_WRONLY,0600);assert(f>=0);close(f);
    for (int i=0;i<3;i++) {char p[]="/tmp/zc-bo.XXXXXX";storage[i]=mkstemp(p);assert(storage[i]>=0);unlink(p);}
    obs_source_t o={.showing=true}; struct source *s=create(NULL,&o);assert(s);
    assert(!create(NULL,&o)); /* single consumer bounds pin count */
    render(s,NULL); assert(draws==1&&last_draw==1&&requests==1&&begin_reads==1&&completes==0);
    render(s,NULL); assert(draws==2&&last_draw==1&&requests==1&&completes==0);
    tick_id++; offer_available=false; render(s,NULL);render(s,NULL);
    assert(draws==4&&last_draw==1&&requests==2&&s->repeated==1&&completes==0);
    tick_id++; offer_available=true;offered=2;render(s,NULL);
    assert(draws==5&&last_draw==2&&requests==3&&begin_reads==2&&completes==1);
    render(s,NULL);assert(draws==6&&requests==3&&completes==1);
    assert(!unlink(arm));tick_id++;render(s,NULL);assert(draws==6&&completes==2&&!has_pin(s));
    f=open(arm,O_CREAT|O_WRONLY,0600);assert(f>=0);close(f);offered=3;tick_id++;render(s,NULL);
    assert(draws==7&&has_pin(s));peer_alive=false;tick_id++;render(s,NULL);assert(draws==7&&!has_pin(s));
    peer_alive=true; offered=4; tick_id++; render(s,NULL); assert(draws==8&&has_pin(s));
    /* Source epoch can change without removing process authorization. */
    rotate_source(); tick_id++; render(s,NULL); assert(draws==8&&!has_pin(s)&&!access(arm,F_OK));
    offered=5; tick_id++; render(s,NULL); assert(draws==9&&has_pin(s));
    /* Revocation racing an offer must not begin reading that offer. */
    unsigned before_reads=begin_reads;
    rotate_offer=true; offered=6; tick_id++; render(s,NULL);
    assert(draws==9&&!has_pin(s)&&begin_reads==before_reads&&!access(arm,F_OK));
    offered=7; tick_id++; render(s,NULL); assert(draws==10&&has_pin(s));
    offered=8; tick_id++; fail_completion=true;
    unsigned before_completes=completes;
    render(s,NULL);
    assert(draws==10 && !has_pin(s) && s->failed && completes==before_completes+2);
    fail_completion=false; tick_id++; render(s,NULL);
    assert(draws==10 && !has_pin(s));
    destroy(s);for(int i=0;i<3;i++)close(storage[i]);unlink(source_marker);unlink(arm);rmdir(root);rmdir(dir);
    puts("PASS: actual adapter retains image across miss, once-per-tick request, atomic pin switch, disarm/peer-loss suppression (mock graphics)");
}
