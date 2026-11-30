#define _GNU_SOURCE
#include "../lease_broker.h"
#include "../transport.h"
#include <assert.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

static char path[108], arm[108];
static int a, b;
static atomic_bool retired;
static void *retire(void *unused) {
    (void)unused;
    zc_broker_retire(a);
    atomic_store(&retired, true);
    return NULL;
}
static int allocation(const char *file) {
    struct stat st;
    int fd = open(file, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
    assert(fd >= 0 && !fstat(fd, &st));
    int slot = zc_broker_register(fd, ZC_STRIDE, 0, ZC_MODIFIER, st.st_dev, st.st_ino);
    close(fd);
    assert(slot >= 0);
    return slot;
}
static int demand(uint64_t session, uint64_t generation, struct zc_frame *frame) {
    uint64_t deadline = zc_now_ns() + ZC_WAIT_MS * UINT64_C(1000000);
    int s = zc_connect(path);
    assert(s >= 0 && zc_request_frame(s, session, generation, deadline) == 0);
    int fd = -1;
    int got = zc_receive(s, frame, &fd, deadline);
    if (got != 1) { (void)zc_no_read(s); close(s); return -1; }
    assert(fd >= 0); close(fd);
    return s;
}
static void wait_idle(void) {
    for (int i = 0; i < 100 && zc_broker_active(); i++) usleep(1000);
    assert(!zc_broker_active());
}
static void cancel(int s) { assert(s >= 0 && zc_no_read(s) == 0); close(s); wait_idle(); }
static void run(void) {
    char dir[] = "/tmp/zc-broker.XXXXXX", x[108], y[108];
    assert(mkdtemp(dir));
    snprintf(path, sizeof(path), "%s/socket", dir);
    snprintf(arm, sizeof(arm), "%s/ARM", dir);
    snprintf(x, sizeof(x), "%s/a", dir);
    snprintf(y, sizeof(y), "%s/b", dir);
    int listener = zc_listen(path); assert(listener >= 0);
    assert(zc_broker_start(listener, arm) == 0);
    a = allocation(x); b = allocation(y); assert(a != b);
    assert(zc_broker_publish(a, 10, zc_now_ns()) == 0);
    struct zc_frame f;
    assert(demand(0, 0, &f) < 0); /* disarmed */
    int armfd = open(arm, O_CREAT | O_WRONLY, 0600); assert(armfd >= 0); close(armfd);
    int s = demand(0, 0, &f); assert(s >= 0 && f.generation == 10);
    uint64_t epoch = f.session; cancel(s);
    /* No new publication or commit: the live static BO is still grantable. */
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 10); cancel(s);
    assert(zc_broker_publish(b, 11, zc_now_ns()) == 0);
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 11); cancel(s);
    s = demand(epoch, 10, &f); assert(s >= 0 && f.generation == 10);
    pthread_t t; atomic_store(&retired, false); assert(!pthread_create(&t, NULL, retire, NULL));
    usleep(2000); assert(!atomic_load(&retired));
    assert(zc_broker_publish(a, 12, zc_now_ns()) < 0); /* cannot reuse leased generation */
    assert(zc_no_read(s) == 0); close(s); assert(!pthread_join(t, NULL)); assert(atomic_load(&retired));
    assert(demand(epoch, 10, &f) < 0); /* no stale regrant after release */
    assert(demand(epoch == 1 ? 2 : 1, 11, &f) < 0); /* reconnect epoch mismatch */
    assert(zc_broker_publish(a, 12, zc_now_ns()) == 0);
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 12); cancel(s);
    assert(zc_broker_alias(f.device, f.inode) == 0);
    assert(demand(epoch, 12, &f) < 0); /* aliases invalidated */
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 11); cancel(s);
    zc_broker_retire(b); assert(demand(0, 0, &f) < 0); /* no valid producer frame */
    assert(zc_broker_disable() == 0); assert(zc_broker_publish(b, 13, zc_now_ns()) == 0);
    assert(demand(0, 0, &f) < 0);
    zc_broker_unregister(a); zc_broker_unregister(b);
    unlink(arm); unlink(x); unlink(y); unlink(path); rmdir(dir);
    zc_broker_summary();
    puts("PASS: static demand, generation targeting, latest selection, retire gate, session mismatch, alias, disable");
    fflush(stdout);
    _exit(0); /* production broker lifetime equals process lifetime */
}
static void prior_run(void) {
    char dir[] = "/tmp/zc-prior.XXXXXX", x[108], y[108];
    assert(mkdtemp(dir));
    snprintf(path, sizeof(path), "%s/socket", dir);
    snprintf(arm, sizeof(arm), "%s/ARM", dir);
    snprintf(x, sizeof(x), "%s/a", dir);
    snprintf(y, sizeof(y), "%s/b", dir);
    assert(setenv("ZC_SELECTION", "prior", 1) == 0);
    int armfd = open(arm, O_CREAT | O_WRONLY, 0600); assert(armfd >= 0); close(armfd);
    int listener = zc_listen(path); assert(listener >= 0 && zc_broker_start(listener, arm) == 0);
    a = allocation(x); b = allocation(y);
    struct zc_frame f;
    assert(zc_broker_publish(a, 10, zc_now_ns()) == 0);
    assert(demand(0, 0, &f) < 0); /* no superseded BO */
    assert(zc_broker_publish(b, 11, zc_now_ns()) == 0);
    int s = demand(0, 0, &f); assert(s >= 0 && f.generation == 10);
    uint64_t session = f.session; cancel(s);
    assert(demand(session, 11, &f) < 0); /* exact cannot bypass policy */
    s = demand(session, 10, &f); assert(s >= 0 && f.generation == 10); cancel(s);
    assert(zc_broker_retire(a) == 10);
    assert(zc_broker_retire(a) == 0);
    assert(demand(session, 10, &f) < 0);
    assert(demand(0, 0, &f) < 0); /* newest remains excluded */
    assert(zc_broker_publish(a, 12, zc_now_ns()) == 0);
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 11); cancel(s);
    zc_broker_retire(a);
    s = demand(0, 0, &f); assert(s >= 0 && f.generation == 11); cancel(s);
    zc_broker_retire(b); assert(demand(0, 0, &f) < 0);
    zc_broker_unregister(a); zc_broker_unregister(b);
    unlink(arm); unlink(x); unlink(y); unlink(path); rmdir(dir);
    puts("PASS: prior-only admission, exact policy, no released BO reuse"); fflush(stdout); _exit(0);
}
static void fatal_run(const char *dir) {
    char x[108];
    snprintf(path, sizeof(path), "%s/socket", dir);
    snprintf(arm, sizeof(arm), "%s/ARM", dir);
    snprintf(x, sizeof(x), "%s/a", dir);
    int fd = open(arm, O_CREAT | O_WRONLY, 0600); assert(fd >= 0); close(fd);
    int listener = zc_listen(path); assert(listener >= 0 && zc_broker_start(listener, arm) == 0);
    a = allocation(x);
    assert(zc_broker_publish(a, 1, zc_now_ns()) == 0);
    struct zc_frame f;
    int s = demand(0, 0, &f); assert(s >= 0);
    assert(zc_begin_read(s) == 0);
    fd = open("/dev/null", O_RDONLY); assert(fd >= 0 && zc_done(s, fd) == 0);
    close(fd); close(s);
    zc_broker_retire(a);
    _exit(99); /* A release must never be forwarded after an invalid fence. */
}
int main(void) {
    assert(unsetenv("ZC_SELECTION") == 0);
    pid_t p = fork(); assert(p >= 0); if (!p) run();
    int st; assert(waitpid(p,&st,0)==p); assert(WIFEXITED(st)&&WEXITSTATUS(st)==0);
    p = fork(); assert(p >= 0); if (!p) prior_run();
    assert(waitpid(p,&st,0)==p); assert(WIFEXITED(st)&&WEXITSTATUS(st)==0);
    char dir[] = "/tmp/zc-fatal.XXXXXX"; assert(mkdtemp(dir));
    p = fork(); assert(p >= 0); if (!p) fatal_run(dir);
    assert(waitpid(p,&st,0)==p); assert(WIFEXITED(st)&&WEXITSTATUS(st)==1);
    char file[108];
    for (const char *const *name = (const char *const[]){"socket", "ARM", "a", NULL}; *name; name++) {
        snprintf(file, sizeof(file), "%s/%s", dir, *name); unlink(file);
    }
    rmdir(dir);
    puts("PASS: invalid read completion terminates broker before release returns");
}
