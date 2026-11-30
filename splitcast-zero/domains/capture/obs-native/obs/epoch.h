#ifndef ZC_EPOCH_H
#define ZC_EPOCH_H
#include "../transport.h"
#include <stdbool.h>
/* An OBS render epoch is not a producer presentation timestamp. */
struct zc_epoch { uint64_t tick, session, generation; bool valid; };
static inline uint64_t zc_target(const struct zc_epoch *e, uint64_t tick) {
    return e->valid && e->tick == tick ? e->generation : 0;
}
static inline bool zc_epoch_accept(const struct zc_epoch *e, uint64_t tick, const struct zc_frame *f) {
    if (!e->valid) return true;
    if (e->tick == tick) return f->session == e->session && f->generation == e->generation;
    return f->session != e->session || f->generation >= e->generation;
}
static inline void zc_epoch_drawn(struct zc_epoch *e, uint64_t tick, const struct zc_frame *f) {
    *e = (struct zc_epoch){tick, f->session, f->generation, true};
}
#endif
