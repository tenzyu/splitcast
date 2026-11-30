#ifndef TEST_OBS_MODULE_H
#define TEST_OBS_MODULE_H
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
typedef struct { bool showing; } obs_source_t;
typedef void obs_data_t;
typedef void gs_effect_t;
#define OBS_DECLARE_MODULE()
#define MODULE_EXPORT
#define OBS_SOURCE_TYPE_INPUT 0
#define OBS_SOURCE_VIDEO 1
#define OBS_SOURCE_CUSTOM_DRAW 2
#define OBS_SOURCE_SRGB 4
#define OBS_SOURCE_DO_NOT_DUPLICATE 8
#define LOG_INFO 0
#define LOG_ERROR 1
#define LOG_DEBUG 2
struct obs_source_info {
    const char *id; int type; unsigned output_flags;
    const char *(*get_name)(void *); void *(*create)(obs_data_t *, obs_source_t *);
    void (*destroy)(void *); uint32_t (*get_width)(void *); uint32_t (*get_height)(void *);
    void (*video_tick)(void *, float); void (*video_render)(void *, gs_effect_t *);
};
bool obs_source_showing(obs_source_t *);
uint64_t obs_get_video_frame_time(void);
void obs_enter_graphics(void); void obs_leave_graphics(void);
void obs_register_source(struct obs_source_info *);
void blog(int level, const char *fmt, ...);
#endif
