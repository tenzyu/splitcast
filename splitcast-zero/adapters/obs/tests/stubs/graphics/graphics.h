#ifndef TEST_GRAPHICS_H
#define TEST_GRAPHICS_H
#include <obs-module.h>
typedef struct { unsigned id; } gs_texture_t;
typedef void graphics_t;
typedef void gs_eparam_t;
#define GS_BGRX 0
#define GS_CS_SRGB 0
#define OBS_EFFECT_OPAQUE 0
void gs_texture_destroy(gs_texture_t *);
gs_texture_t *gs_texture_create_from_dmabuf(uint32_t, uint32_t, uint32_t, int, uint32_t, const int *, const uint32_t *, const uint32_t *, const uint64_t *);
graphics_t *gs_get_context(void);
int gs_get_color_space(void);
gs_effect_t *obs_get_base_effect(int);
gs_eparam_t *gs_effect_get_param_by_name(gs_effect_t *, const char *);
bool gs_framebuffer_srgb_enabled(void); bool gs_get_linear_srgb(void);
void gs_enable_framebuffer_srgb(bool);
void gs_effect_set_texture_srgb(gs_eparam_t *, gs_texture_t *);
void gs_effect_set_texture(gs_eparam_t *, gs_texture_t *);
bool gs_effect_loop(gs_effect_t *, const char *);
void gs_draw_sprite(gs_texture_t *, uint32_t, uint32_t, uint32_t);
#endif
