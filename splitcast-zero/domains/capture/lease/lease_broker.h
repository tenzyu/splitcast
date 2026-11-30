#ifndef ZC_LEASE_BROKER_H
#define ZC_LEASE_BROKER_H
#include <stdint.h>
/* The client owns reuse eligibility through wl_buffer.release; two pins maximum. */
int zc_broker_start(int listener, const char *arm_path);
int zc_broker_register(int fd, uint32_t stride, uint32_t offset, uint64_t modifier,
                       uint64_t device, uint64_t inode, int wake_eventfd);
/* 0 published/ignored, 1 capture disabled, -1 leased allocation conflict. */
int zc_broker_publish(int slot, uint64_t generation, uint64_t commit_ns);
/* 0 forward now; 1 defer; -1 protocol conflict. Never wait for a read. */
int zc_broker_retire(int slot);
/* Consume a deferred release exactly once, only after pin completion. */
int zc_broker_release_ready(int slot);
int zc_broker_pinned(int slot);
int zc_broker_unregister(int slot);
int zc_broker_alias(uint64_t device, uint64_t inode);
/* Invalidate offers only. Existing pins/deferred releases are unchanged. */
void zc_broker_forget_live(void);
int zc_broker_disable(void);
int zc_broker_active(void);
int zc_broker_disabled(void);
void zc_broker_summary(void);
#endif
