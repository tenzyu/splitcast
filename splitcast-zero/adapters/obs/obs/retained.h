#ifndef ZC_RETAINED_H
#define ZC_RETAINED_H
#include <stdbool.h>
#include "lease_protocol.h"
struct zc_retained;
struct zc_retained_value { struct zc_frame frame; void *texture; int pin; };
typedef bool (*zc_retire_fn)(void *, int);
struct zc_retained *zc_retained_new(void);
const struct zc_retained_value *zc_retained_current(const struct zc_retained *);
bool zc_retained_commit(struct zc_retained *, const struct zc_retained_value *, void *, zc_retire_fn);
void zc_retained_free(struct zc_retained *);
#endif
