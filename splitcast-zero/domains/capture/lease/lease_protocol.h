#ifndef ZC_TRANSPORT_H
#define ZC_TRANSPORT_H
#include <stdint.h>
#define ZC_WIDTH 1366u
#define ZC_HEIGHT 768u
#define ZC_STRIDE 5504u
#define ZC_FORMAT 0x34325258u
#define ZC_MODIFIER UINT64_C(0x0100000000000002)
#define ZC_WAIT_MS 6
#define ZC_DEFAULT_WAIT_MS 1
#define ZC_WATCHDOG_MS 2000
#define ZC_WIRE_VERSION 3u
/* Optional v3 request capability. Older brokers reject it before granting. */
#define ZC_REQUEST_SYNC_COMPLETION 1u
struct zc_frame {
    uint64_t session, generation, device, inode, commit_ns, admission_ns, modifier;
    uint32_t width, height, stride, offset, format, version;
};
struct zc_request {
    uint64_t session, generation, deadline_ns;
    uint32_t version, reserved;
};
int zc_listen(const char *path);
int zc_connect(const char *path);
/* One connection, one explicitly bounded demand. Generation 0 means latest; otherwise strictly newer in that session. */
int zc_request_frame(int connection, uint64_t session, uint64_t generation, uint64_t deadline_ns);
int zc_request_frame_sync(int connection, uint64_t session, uint64_t generation, uint64_t deadline_ns);
int zc_accept(int listener, struct zc_request *request);
int zc_ready(int dmabuf);
int zc_offer(int connection, int dmabuf, const struct zc_frame *frame);
int zc_receive(int connection, struct zc_frame *frame, int *dmabuf, uint64_t deadline_ns);
/* 2: negotiated synchronous completion, 1: fenced read, 0: no read,
 * -1: uncertain. Closes connection. Legacy clients use zc_finish. */
int zc_finish(int connection);
int zc_finish_mode(int connection, uint32_t request_flags);
int zc_no_read(int connection);
int zc_begin_read(int connection);
int zc_done(int connection, int fence);
/* Trusted synchronous consumer only: all GPU reads have completed. */
int zc_done_sync(int connection);
/* A retained pin is valid only while its authority connection is alive. */
int zc_pin_alive(int connection);
uint64_t zc_now_ns(void);
#endif
