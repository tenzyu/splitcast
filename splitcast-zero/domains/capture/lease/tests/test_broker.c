#define _GNU_SOURCE
#include "../lease_broker.h"
#include "../lease_protocol.h"
#include <assert.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/eventfd.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

static char path[108], arm[108], files[3][108];
static int wake[3], slots[3];
static void setup(const char *dir) {
    snprintf(path, sizeof(path), "%s/socket", dir);
    snprintf(arm, sizeof(arm), "%s/ARM", dir);
    int fd = open(arm, O_CREAT | O_WRONLY, 0600); assert(fd >= 0); close(fd);
    int listener = zc_listen(path); assert(listener >= 0 && !zc_broker_start(listener, arm));
    for (int i = 0; i < 3; i++) {
        snprintf(files[i], sizeof(files[i]), "%s/bo%d", dir, i);
        fd = open(files[i], O_RDWR | O_CREAT | O_CLOEXEC, 0600);
        struct stat st; assert(fd >= 0 && !fstat(fd, &st));
        wake[i] = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK); assert(wake[i] >= 0);
        slots[i] = zc_broker_register(fd, ZC_STRIDE, 0, ZC_MODIFIER, st.st_dev, st.st_ino, wake[i]);
        assert(slots[i] >= 0); close(fd);
    }
}
static int demand_mode(uint64_t session, uint64_t generation, struct zc_frame *frame, int sync) {
    uint64_t deadline = zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000);
    int s = zc_connect(path);
    assert(s >= 0);
    assert(!(sync ? zc_request_frame_sync(s, session, generation, deadline) : zc_request_frame(s, session, generation, deadline)));
    int fd = -1;
    if (zc_receive(s, frame, &fd, deadline) != 1) { (void)zc_no_read(s); close(s); return -1; }
    assert(fd >= 0 && zc_pin_alive(s)); close(fd); return s;
}
static int demand(uint64_t session, uint64_t generation, struct zc_frame *frame) { return demand_mode(session, generation, frame, 0); }
static void cancel(int s) { assert(s >= 0 && !zc_no_read(s)); close(s); }
static void notification(int n) {
    struct pollfd p = {.fd = wake[n], .events = POLLIN};
    assert(poll(&p, 1, 1000) == 1 && (p.revents & POLLIN));
    eventfd_t value; assert(!eventfd_read(wake[n], &value) && value == 1);
    assert(zc_broker_release_ready(slots[n]) == 1);
    assert(zc_broker_release_ready(slots[n]) == 0); /* exactly once */
}
static void no_notification(int n) {
    struct pollfd p = {.fd = wake[n], .events = POLLIN}; assert(poll(&p, 1, 0) == 0);
}
static void run(const char *dir) {
    alarm(10);
    setup(dir);
    struct zc_frame f;
    int a = slots[0], b = slots[1], c = slots[2];
    assert(zc_broker_retire(c) == 0); /* no lease, immediate forward */
    assert(!zc_broker_publish(a, 10, zc_now_ns()));
    int old = demand(0, 0, &f); assert(old >= 0 && f.generation == 10);
    uint64_t session = f.session;
    /* Returns before cancellation: no GPU/consumer wait on this path. */
    assert(zc_broker_retire(a) == 1);
    assert(zc_broker_release_ready(a) == 0); no_notification(0);
    assert(zc_broker_publish(a, 11, zc_now_ns()) == -1);
    assert(demand(session, 10, &f) < 0); /* retain old pin, no newer frame */
    assert(zc_pin_alive(old) && zc_broker_pinned(a));
    assert(!zc_broker_publish(b, 11, zc_now_ns()));
    zc_broker_forget_live();
    assert(demand(session, 10, &f) < 0);
    assert(zc_pin_alive(old) && zc_broker_pinned(a));
    assert(!zc_broker_publish(b, 11, zc_now_ns()));
    int next = demand(session, 10, &f); assert(next >= 0 && f.generation == 11);
    assert(zc_broker_retire(b) == 1);
    assert(!zc_broker_publish(c, 12, zc_now_ns()));
    assert(demand(session, 11, &f) < 0); /* pin cap, do not acquire third */
    assert(zc_broker_active() == 2); no_notification(0); no_notification(1);
    cancel(old); notification(0); no_notification(1);
    assert(zc_broker_active() == 1 && zc_pin_alive(next));
    int third = demand(session, 11, &f); assert(third >= 0 && f.generation == 12);
    assert(zc_broker_retire(c) == 1);
    cancel(next); notification(1);
    cancel(third); notification(2);
    assert(!zc_broker_active());
    assert(demand(0, 0, &f) < 0); /* no post-release sampling */
    assert(!zc_broker_publish(a, 13, zc_now_ns()));
    assert(demand(session == 1 ? 2 : 1, 12, &f) < 0);
    int s = demand(session, 12, &f); assert(s >= 0 && f.generation == 13);
    assert(zc_broker_retire(a) == 1);
    assert(zc_broker_unregister(a) == 1); /* destroyed object, still pinned */
    assert(zc_broker_active() == 1 && zc_pin_alive(s));
    assert(demand(0, 0, &f) < 0);
    assert(!zc_broker_release_ready(a)); no_notification(0);
    struct stat identity; assert(!stat(files[0], &identity));
    assert(zc_broker_alias(identity.st_dev, identity.st_ino) < 0);
    assert(!zc_broker_publish(b, 14, zc_now_ns()));
    int resumed = demand(session, 13, &f); assert(resumed >= 0 && f.generation == 14);
    assert(zc_broker_active() == 2);
    cancel(s);
    assert(zc_broker_retire(b) == 1);
    cancel(resumed); notification(1);
    for (int i = 0; i < 1000 && zc_broker_active(); i++) usleep(1000);
    assert(!zc_broker_active()); no_notification(0);
    assert(!zc_broker_release_ready(a)); /* never release a destroyed object */
    assert(zc_broker_disable() == 0);
    assert(zc_broker_publish(c, 15, zc_now_ns()) == 1);
    assert(demand(0, 0, &f) < 0);
    for (int i = 0; i < 3; i++) { assert(!zc_broker_unregister(slots[i])); close(wake[i]); }
    zc_broker_summary();
    puts("PASS: deferred release, distinct wake targets, exactly-once forwarding, two-pin cap, strict freshness, disarm");
    fflush(stdout); _exit(0);
}
static void isolation(const char *dir, int mode) {
    alarm(10); setup(dir);
    assert(!zc_broker_publish(slots[0], 1, zc_now_ns()));
    struct zc_frame f; int sync = mode >= 2;
    int s = demand_mode(0, 0, &f, sync); assert(s >= 0);
    assert(!zc_begin_read(s));
    assert(zc_broker_retire(slots[0]) == 1);
    assert(!zc_broker_publish(slots[1], 2, zc_now_ns()));
    if (sync) {
        assert(demand_mode(0, 0, &f, 1) < 0);
        assert(demand(0, 0, &f) < 0);
        assert(zc_broker_active() == 1);
    } else {
        assert(demand_mode(0, 0, &f, 1) < 0);
    }
    /* Normal synchronous completion releases exactly once. */
    if (mode == 2) {
        assert(!zc_done_sync(s)); close(s); notification(0);
        assert(!zc_broker_disabled() && !zc_broker_active());
        int next = demand(0, 0, &f); assert(next >= 0 && f.generation == 2);
        cancel(next); puts("PASS: negotiated completion, exclusive single pin, legacy resume"); fflush(stdout); _exit(0);
    }
    /* Legacy retained read is not constrained by synchronous watchdog. */
    if (mode == 1) { usleep((ZC_WATCHDOG_MS + 200) * 1000); assert(zc_broker_pinned(slots[0])); assert(zc_pin_alive(s)); }
    if (mode == 0) { int fd = open("/dev/null", O_RDONLY); assert(fd >= 0 && !zc_done(s, fd)); close(fd); }
    /* Mode 4 leaves the synchronous consumer connected through the timeout. */
    if (mode == 5) {
        /* The consumer endpoint is held by a distinct process that dies
         * after R. The parent relinquishes its copy before SIGKILL. */
        int ready[2]; assert(!pipe(ready));
        pid_t child = fork(); assert(child >= 0);
        if (!child) {
            close(ready[0]);
            if (write(ready[1], "x", 1) != 1) _exit(91);
            close(ready[1]);
            for (;;) pause();
        }
        close(ready[1]); char byte; assert(read(ready[0], &byte, 1) == 1); close(ready[0]);
        close(s); assert(!kill(child, SIGKILL));
        int status; assert(waitpid(child, &status, 0) == child && WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL);
    } else if (mode != 4) close(s);
    for (int i = 0; i < 4000 && !zc_broker_disabled(); i++) usleep(1000);
    assert(zc_broker_disabled() && zc_broker_active() == 1);
    if (mode == 4) close(s);
    char blocked[108]; snprintf(blocked, sizeof(blocked), "%s/BLOCKED", dir);
    assert(access(arm, F_OK) == -1 && access(blocked, F_OK) == 0);
    assert(zc_broker_pinned(slots[0]) && !zc_broker_release_ready(slots[0])); no_notification(0);
    assert(zc_broker_publish(slots[1], 3, zc_now_ns()) == 1);
    assert(demand(0, 0, &f) < 0);
    /* Other BOs still follow immediate ordinary producer release. */
    assert(zc_broker_retire(slots[1]) == 0);
    assert(zc_broker_unregister(slots[0]) == 1);
    assert(zc_broker_active() == 1); no_notification(0);
    zc_broker_summary();
    puts("PASS: capture-only quarantine; proxy alive, no false release or new admission"); fflush(stdout); _exit(0);
}
static void scenario(int mode) {
    char dir[] = "/tmp/zc-pins.XXXXXX"; assert(mkdtemp(dir));
    pid_t p = fork(); assert(p >= 0);
    if (!p) { if (mode < 0) run(dir); else isolation(dir, mode); }
    int status; assert(waitpid(p, &status, 0) == p);
    assert(WIFEXITED(status) && WEXITSTATUS(status) == 0);
    char file[108];
    for (const char *const *n = (const char *const[]){"socket", "ARM", "BLOCKED", "bo0", "bo1", "bo2", NULL}; *n; n++) {
        snprintf(file, sizeof(file), "%s/%s", dir, *n); unlink(file);
    }
    assert(!rmdir(dir));
}
int main(void) {
    scenario(-1); scenario(0); scenario(1); scenario(2); scenario(3); scenario(4); scenario(5);
    puts("PASS: invalid/missing/timeout completion isolates capture; retained legacy read outlives watchdog");
}
