#ifndef ZC_TRANSPORT_H
#define ZC_TRANSPORT_H
#include <stdint.h>
#define ZC_WIDTH 1366u
#define ZC_HEIGHT 768u
#define ZC_STRIDE 5504u
#define ZC_FORMAT 0x34325258u
#define ZC_MODIFIER UINT64_C(0x0100000000000002)
#define ZC_WAIT_MS 6
#define ZC_WATCHDOG_MS 2000
struct zc_frame {
    uint64_t generation, device, inode, commit_ns, admission_ns, modifier;
    uint32_t width, height, stride, offset, format, version;
};
/* Linux local same-ABI protocol. Each connection represents exactly one render demand. */
int zc_listen(const char *path);
int zc_offer(int listener, int dmabuf, uint32_t stride, uint32_t offset,
             uint64_t modifier, uint64_t generation, uint64_t device,
             uint64_t inode, uint64_t commit_ns);
/* 1: successful read completed, 0: no read, -1: ownership uncertain. Closes lease. */
int zc_finish(int lease);
int zc_connect(const char *path);
int zc_receive(int connection, struct zc_frame *frame, int *dmabuf);
/* no_read may only be called before ANY GPU operation on the offered allocation. */
int zc_no_read(int connection);
/* Enqueue intent successfully before ANY import/draw operation. */
int zc_begin_read(int connection);
int zc_done(int connection, int fence);
uint64_t zc_now_ns(void);
#endif
