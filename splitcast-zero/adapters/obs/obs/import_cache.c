#define _GNU_SOURCE
#include "import_cache.h"
#include <fcntl.h>
#include <unistd.h>

static bool same_layout(const struct zc_frame *a, const struct zc_frame *b) {
    return a->session == b->session && a->device == b->device && a->inode == b->inode &&
        a->width == b->width && a->height == b->height && a->stride == b->stride &&
        a->offset == b->offset && a->format == b->format && a->modifier == b->modifier;
}
static void discard(struct zc_cache_entry *e, zc_destroy_fn destroy) {
    if (!e->texture) return;
    destroy(e->texture);
    close(e->fd);
    *e = (struct zc_cache_entry){0};
}
void zc_cache_clear(struct zc_cache *c, zc_destroy_fn destroy) {
    for (size_t i = 0; i < ZC_CACHE_CAPACITY; i++) discard(&c->entries[i], destroy);
}
void zc_cache_abandon(struct zc_cache *c) {
    for (size_t i = 0; i < ZC_CACHE_CAPACITY; i++) {
        struct zc_cache_entry *e = &c->entries[i];
        if (e->texture) { close(e->fd); *e = (struct zc_cache_entry){0}; }
    }
}
void *zc_cache_get(struct zc_cache *c, const struct zc_frame *f, int fd,
                   zc_import_fn import, zc_destroy_fn destroy) {
    size_t victim = 0;
    for (size_t i = 0; i < ZC_CACHE_CAPACITY; i++) {
        struct zc_cache_entry *e = &c->entries[i];
        if (e->texture && same_layout(&e->layout, f)) {
            e->used = ++c->clock;
            c->hits++;
            return e->texture;
        }
        if (!e->texture || (c->entries[victim].texture && e->used < c->entries[victim].used)) victim = i;
    }
    c->misses++;
    int retained = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (retained < 0) return NULL;
    void *texture = import(f, retained);
    if (!texture) { close(retained); return NULL; }
    struct zc_cache_entry *e = &c->entries[victim];
    if (e->texture) { c->evictions++; discard(e, destroy); }
    *e = (struct zc_cache_entry){.layout = *f, .texture = texture, .fd = retained, .used = ++c->clock};
    return texture;
}
