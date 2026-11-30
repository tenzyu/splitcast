#ifndef ZC_LEASE_BROKER_H
#define ZC_LEASE_BROKER_H
#include <stdint.h>
/* Process-local capture authority. No OBS or Wayland dependency. */
int zc_broker_start(int listener, const char *arm_path);
int zc_broker_register(int fd, uint32_t stride, uint32_t offset, uint64_t modifier,
                       uint64_t device, uint64_t inode);
/* Publish only while producer owns an unreleased generation. -1: conflicting active lease. */
int zc_broker_publish(int slot, uint64_t generation, uint64_t commit_ns);
/* Invalidate before forwarding release/destroy. Wait only for an already granted read. */
uint64_t zc_broker_retire(int slot);
void zc_broker_unregister(int slot);
/* An alias may never acquire. -1: alias while active (fatal protocol conflict). */
int zc_broker_alias(uint64_t device, uint64_t inode);
/* Stop future grants. Returns 1 if a read lease is still outstanding. */
int zc_broker_disable(void);
int zc_broker_active(void);
void zc_broker_summary(void);
#endif
