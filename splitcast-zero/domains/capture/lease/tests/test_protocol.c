#define _GNU_SOURCE
#include "../lease_protocol.h"
#include <assert.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <unistd.h>

static int listener, file;
static struct stat st;
static int connect_request(const char *path) {
    int s = zc_connect(path);
    assert(s >= 0 && zc_request_frame(s, 0, 0, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 0);
    return s;
}
static int offer_mode(uint32_t flags) {
    struct zc_request req;
    int s = zc_accept(listener, &req);
    if (s < 0) return -1;
    assert(req.reserved == flags);
    struct zc_frame f = {.session = 42, .generation = 1, .device = st.st_dev, .inode = st.st_ino,
        .commit_ns = zc_now_ns(), .modifier = ZC_MODIFIER, .width = ZC_WIDTH, .height = ZC_HEIGHT,
        .stride = ZC_STRIDE, .format = ZC_FORMAT, .version = ZC_WIRE_VERSION};
    f.admission_ns = zc_now_ns();
    if (zc_offer(s, file, &f)) { close(s); return -1; }
    return s;
}
static int offer(void) { return offer_mode(0); }
static void *cancel(void *arg) {
    int s = *(int *)arg;
    struct zc_frame f;
    int fd;
    (void)zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000));
    if (fd >= 0) close(fd);
    (void)zc_no_read(s);
    close(s);
    return NULL;
}
int main(void) {
    char dir[] = "/tmp/zc-test.XXXXXX", path[108];
    assert(mkdtemp(dir));
    snprintf(path, sizeof(path), "%s/s", dir);
    listener = zc_listen(path); assert(listener >= 0);
    file = open("/dev/null", O_RDONLY | O_CLOEXEC); assert(file >= 0 && !fstat(file, &st));
    assert(offer() < 0);
    int s = connect_request(path), l = offer(); assert(l >= 0);
    struct zc_frame f; int fd;
    assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1);
    assert(fd >= 0 && f.generation == 1 && f.session == 42 && f.inode == (uint64_t)st.st_ino);
    assert(fcntl(fd, F_GETFD) & FD_CLOEXEC); close(fd);
    assert(zc_no_read(s) == 0); close(s); assert(zc_finish(l) == 0);
    s = connect_request(path); l = offer(); assert(l >= 0);
    assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1); close(fd);
    assert(zc_begin_read(s) == 0 && zc_done(s, file) == 0); close(s);
    assert(zc_finish(l) == -1); /* readable FD is not a sync_file */
    s = connect_request(path); l = offer(); assert(l >= 0);
    assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1); close(fd);
    assert(zc_begin_read(s) == 0); close(s); assert(zc_finish(l) == -1);
    /* Legacy F-only requests must reject S; S without R must never release. */
    s = connect_request(path); l = offer(); assert(l >= 0);
    assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1); close(fd);
    assert(!zc_begin_read(s) && !zc_done_sync(s)); close(s); assert(zc_finish(l) == -1);
    for (int mode = 0; mode < 3; mode++) {
        s = zc_connect(path); assert(s >= 0);
        assert(!zc_request_frame_sync(s, 0, 0, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)));
        l = offer_mode(ZC_REQUEST_SYNC_COMPLETION); assert(l >= 0);
        assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1); close(fd);
        if (mode != 1) assert(!zc_begin_read(s));
        if (mode != 2) assert(!zc_done_sync(s));
        close(s);
        assert(zc_finish_mode(l, ZC_REQUEST_SYNC_COMPLETION) == (mode == 0 ? 2 : -1));
    }
    s = connect_request(path); assert(zc_no_read(s) == 0); close(s); assert(offer() < 0);
    for (int i = 0; i < 200; i++) {
        s = connect_request(path); l = offer(); assert(l >= 0);
        assert(zc_no_read(s) == 0); close(s); assert(zc_finish(l) == 0);
    }
    for (int i = 0; i < 200; i++) {
        s = connect_request(path); l = offer(); assert(l >= 0);
        assert(zc_receive(s, &f, &fd, zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000)) == 1); close(fd);
        assert(zc_begin_read(s) == 0); close(s); assert(zc_finish(l) == -1);
    }
    s = connect_request(path); l = offer(); assert(l >= 0);
    uint64_t expired = zc_now_ns();
    assert(zc_receive(s, &f, &fd, expired) == 0 && fd == -1);
    assert(zc_no_read(s) == 0); close(s); assert(zc_finish(l) == 0);
    int grants = 0;
    for (int i = 0; i < 200; i++) {
        s = connect_request(path); pthread_t t; assert(!pthread_create(&t, NULL, cancel, &s));
        if (i % 3 == 0) usleep(6500); else if (i % 3 == 1) usleep(5500);
        l = offer(); assert(!pthread_join(t, NULL));
        if (l >= 0) { grants++; assert(zc_finish(l) == 0); }
    }
    printf("PASS: wire v3 identity, CLOEXEC, cancellation race (%d grants), invalid fence, missing ACK\n", grants);
    close(file); close(listener); unlink(path); rmdir(dir);
}
