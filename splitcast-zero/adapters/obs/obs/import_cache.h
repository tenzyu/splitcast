#ifndef ZC_IMPORT_CACHE_H
#define ZC_IMPORT_CACHE_H
#include "lease_protocol.h"
#include <stdbool.h>
#include <stddef.h>
#define ZC_CACHE_CAPACITY 4
/* Import objects, not frame contents. The retained FD prevents inode reuse.
 * Call get only inside a fresh authorized read lease; no stale-image accessor. */
struct zc_cache_entry {
    struct zc_frame layout;
    void *texture;
    int fd;
    uint64_t used;
};
struct zc_cache {
    struct zc_cache_entry entries[ZC_CACHE_CAPACITY];
    uint64_t clock, hits, misses, evictions;
};
typedef void *(*zc_import_fn)(const struct zc_frame *, int fd);
typedef void (*zc_destroy_fn)(void *texture);
void *zc_cache_get(struct zc_cache *cache, const struct zc_frame *frame, int fd,
                   zc_import_fn import, zc_destroy_fn destroy);
void zc_cache_clear(struct zc_cache *cache, zc_destroy_fn destroy);
/* Only after graphics context replacement: release our FD pins, never delete
 * GL objects against an unrelated device. Restart OBS to recover. */
void zc_cache_abandon(struct zc_cache *cache);
#endif
