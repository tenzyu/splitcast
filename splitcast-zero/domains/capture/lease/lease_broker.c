#define _GNU_SOURCE
#include "lease_broker.h"
#include "lease_protocol.h"
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/stat.h>
#include <sys/random.h>
#include <unistd.h>

#define CAPACITY 16
#define PINS 2
struct allocation {
    int fd, wake;
    bool registered, valid, live, pinned, deferred, closing;
    struct zc_frame frame;
};
struct worker { int slot, conn; pthread_cond_t ready; };
static struct {
    pthread_mutex_t lock;
    struct allocation allocations[CAPACITY];
    struct worker workers[PINS];
    int listener;
    bool disabled, trace;
    char *arm;
    uint64_t session, accepted, cancelled, missed, deferred, forwarded, pin_high_water;
} broker = {.lock = PTHREAD_MUTEX_INITIALIZER};

static bool armed(void) {
    struct stat st;
    return !broker.disabled && !lstat(broker.arm, &st) && S_ISREG(st.st_mode) && st.st_uid == getuid();
}
static unsigned pins(void) {
    unsigned n = 0;
    for (int i = 0; i < CAPACITY; i++) n += broker.allocations[i].pinned;
    return n;
}
static void clear(struct allocation *a) {
    close(a->fd); close(a->wake); *a = (struct allocation){0};
}
static void unpin(int slot) {
    struct allocation *a = &broker.allocations[slot];
    a->pinned = false;
    if (a->closing) { clear(a); return; }
    if (a->deferred && eventfd_write(a->wake, 1) && errno != EAGAIN) {
        perror("FATAL deferred release notification"); _exit(1);
    }
}
static void *complete(void *data) {
    struct worker *w = data;
    for (;;) {
        pthread_mutex_lock(&broker.lock);
        while (w->conn < 0) pthread_cond_wait(&w->ready, &broker.lock);
        int conn = w->conn, slot = w->slot;
        struct zc_frame frame = broker.allocations[slot].frame;
        pthread_mutex_unlock(&broker.lock);
        int result = zc_finish(conn);
        if (result < 0) {
            fprintf(stderr, "FATAL pin ownership uncertain; no release generation=%" PRIu64 "\n", frame.generation);
            _exit(1);
        }
        pthread_mutex_lock(&broker.lock);
        if (result == 1) broker.accepted++; else broker.cancelled++;
        unpin(slot);
        w->conn = -1; w->slot = -1;
        pthread_mutex_unlock(&broker.lock);
        if (broker.trace) fprintf(stderr, "ZC_PIN_DONE generation=%" PRIu64 " result=%d\n", frame.generation, result);
    }
}
static int choose(const struct zc_request *r) {
    int best = -1;
    for (int i = 0; i < CAPACITY; i++) {
        const struct allocation *a = &broker.allocations[i];
        if (!a->registered || !a->valid || !a->live || a->pinned || a->deferred ||
            (r->generation && a->frame.generation <= r->generation) || !zc_ready(a->fd)) continue;
        if (best < 0 || a->frame.generation > broker.allocations[best].frame.generation) best = i;
    }
    return best;
}
static void *serve(void *unused) {
    (void)unused;
    for (;;) {
        struct pollfd p = {.fd = broker.listener, .events = POLLIN};
        int r = poll(&p, 1, -1);
        if (r < 0 && errno == EINTR) continue;
        if (r <= 0 || (p.revents & (POLLERR | POLLNVAL | POLLHUP))) _exit(1);
        struct zc_request request;
        int conn = zc_accept(broker.listener, &request);
        if (conn < 0) continue;
        pthread_mutex_lock(&broker.lock);
        int slot = -1, fd = -1, worker = -1;
        struct zc_frame frame = {0};
        for (int i = 0; i < PINS; i++) if (broker.workers[i].conn < 0) { worker = i; break; }
        if (worker >= 0 && armed() && (!request.session || request.session == broker.session) && zc_now_ns() < request.deadline_ns) {
            slot = choose(&request);
            if (slot >= 0) {
                struct allocation *a = &broker.allocations[slot];
                a->pinned = true;
                fd = a->fd;
                frame = a->frame; frame.admission_ns = zc_now_ns();
                unsigned n = pins(); if (n > broker.pin_high_water) broker.pin_high_water = n;
            }
        }
        pthread_mutex_unlock(&broker.lock);
        if (slot < 0) {
            pthread_mutex_lock(&broker.lock); broker.missed++; pthread_mutex_unlock(&broker.lock);
            close(conn); continue;
        }
        /* Reserve before releasing lock; send outside lock. The producer cannot
           reuse this BO even if its compositor release races with the offer. */
        if (frame.admission_ns >= request.deadline_ns || zc_offer(conn, fd, &frame)) {
            pthread_mutex_lock(&broker.lock); unpin(slot); broker.missed++; pthread_mutex_unlock(&broker.lock);
            close(conn); continue;
        }
        pthread_mutex_lock(&broker.lock);
        struct worker *w = &broker.workers[worker];
        w->slot = slot; w->conn = conn; pthread_cond_signal(&w->ready);
        pthread_mutex_unlock(&broker.lock);
        if (broker.trace) fprintf(stderr, "ZC_PIN generation=%" PRIu64 "\n", frame.generation);
    }
}
int zc_broker_start(int listener, const char *arm_path) {
    broker.arm = strdup(arm_path);
    if (!broker.arm) return -1;
    broker.listener = listener;
    if (getrandom(&broker.session, sizeof(broker.session), 0) != sizeof(broker.session) || !broker.session) return -1;
    const char *trace = getenv("ZC_TRACE"); broker.trace = trace && !strcmp(trace, "1");
    for (int i = 0; i < PINS; i++) {
        pthread_t t; struct worker *w = &broker.workers[i]; w->conn = w->slot = -1;
        if (pthread_cond_init(&w->ready, NULL) || pthread_create(&t, NULL, complete, w)) return -1;
        pthread_detach(t);
    }
    pthread_t t;
    if (pthread_create(&t, NULL, serve, NULL)) return -1;
    pthread_detach(t);
    fprintf(stderr, "ZC_POLICY retained max_pins=%d\n", PINS);
    return 0;
}
int zc_broker_register(int fd, uint32_t stride, uint32_t offset, uint64_t modifier,
                       uint64_t device, uint64_t inode, int wake) {
    struct stat st;
    if (fstat(fd, &st) || (uint64_t)st.st_dev != device || (uint64_t)st.st_ino != inode ||
        stride != ZC_STRIDE || offset || modifier != ZC_MODIFIER || wake < 0) return -1;
    pthread_mutex_lock(&broker.lock);
    int slot = -1;
    for (int i = 0; i < CAPACITY; i++) {
        struct allocation *a = &broker.allocations[i];
        if ((a->registered || a->closing) && a->frame.device == device && a->frame.inode == inode) {slot = -1;break;}
        if (!a->registered && !a->closing && slot < 0) slot = i;
    }
    if (slot >= 0 && !broker.disabled) {
        int owned = fcntl(fd, F_DUPFD_CLOEXEC, 0), notify = fcntl(wake, F_DUPFD_CLOEXEC, 0);
        if (owned < 0 || notify < 0) { if (owned >= 0) close(owned); if (notify >= 0) close(notify); slot = -1; }
        else broker.allocations[slot] = (struct allocation){.fd = owned, .wake = notify, .registered = true, .valid = true,
            .frame = {.session = broker.session, .device = device, .inode = inode, .modifier = modifier, .width = ZC_WIDTH,
                      .height = ZC_HEIGHT, .stride = stride, .offset = offset, .format = ZC_FORMAT, .version = ZC_WIRE_VERSION}};
    } else slot = -1;
    pthread_mutex_unlock(&broker.lock);
    return slot;
}
int zc_broker_publish(int slot, uint64_t generation, uint64_t commit_ns) {
    if (slot < 0 || slot >= CAPACITY) return -1;
    pthread_mutex_lock(&broker.lock);
    struct allocation *a = &broker.allocations[slot];
    int r = 0;
    if (a->pinned || a->deferred) r = -1;
    else if (a->registered && a->valid && !broker.disabled) {
        a->frame.generation = generation; a->frame.commit_ns = commit_ns; a->live = true;
    }
    pthread_mutex_unlock(&broker.lock); return r;
}
int zc_broker_retire(int slot) {
    if (slot < 0 || slot >= CAPACITY) return -1;
    pthread_mutex_lock(&broker.lock);
    struct allocation *a = &broker.allocations[slot];
    int r = -1;
    if (a->registered && !a->deferred) {
        a->live = false;
        r = a->pinned;
        if (r) { a->deferred = true; broker.deferred++; }
    }
    pthread_mutex_unlock(&broker.lock); return r;
}
int zc_broker_release_ready(int slot) {
    if (slot < 0 || slot >= CAPACITY) return 0;
    pthread_mutex_lock(&broker.lock);
    struct allocation *a = &broker.allocations[slot];
    bool ready = a->registered && a->deferred && !a->pinned;
    if (ready) { a->deferred = false; broker.forwarded++; }
    pthread_mutex_unlock(&broker.lock); return ready;
}
int zc_broker_pinned(int slot) {
    if (slot < 0 || slot >= CAPACITY) return 0;
    pthread_mutex_lock(&broker.lock); int r = broker.allocations[slot].pinned; pthread_mutex_unlock(&broker.lock); return r;
}
int zc_broker_unregister(int slot) {
    if (slot < 0 || slot >= CAPACITY) return 0;
    pthread_mutex_lock(&broker.lock);
    struct allocation *a = &broker.allocations[slot];
    int pinned = a->pinned;
    if (a->registered) {
        a->registered = a->valid = a->live = a->deferred = false;
        if (a->pinned) {
            a->closing = true;
            /* Stop stale offers, not authorization. The selected source can
               recover; this slot stays closing until genuine completion. */
            for (int i = 0; i < CAPACITY; i++) broker.allocations[i].live = false;
        } else clear(a);
    }
    pthread_mutex_unlock(&broker.lock); return pinned;
}
int zc_broker_alias(uint64_t device, uint64_t inode) {
    pthread_mutex_lock(&broker.lock);
    int r = 0;
    for (int i = 0; i < CAPACITY; i++) {
        struct allocation *a = &broker.allocations[i];
        if ((a->registered || a->closing) && a->frame.device == device && a->frame.inode == inode) {
            a->live = a->valid = false;
            if (a->pinned || a->deferred) r = -1;
        }
    }
    pthread_mutex_unlock(&broker.lock); return r;
}
void zc_broker_forget_live(void) {
    pthread_mutex_lock(&broker.lock);
    for (int i = 0; i < CAPACITY; i++) broker.allocations[i].live = false;
    pthread_mutex_unlock(&broker.lock);
}
int zc_broker_disable(void) {
    pthread_mutex_lock(&broker.lock); broker.disabled = true; int n = pins(); pthread_mutex_unlock(&broker.lock); return n;
}
int zc_broker_active(void) {
    pthread_mutex_lock(&broker.lock); int n = pins(); pthread_mutex_unlock(&broker.lock); return n;
}
void zc_broker_summary(void) {
    pthread_mutex_lock(&broker.lock);
    fprintf(stderr, "ZC_BROKER accepted=%" PRIu64 " cancelled=%" PRIu64 " missed=%" PRIu64
        " deferred_releases=%" PRIu64 " ready_releases=%" PRIu64 " pin_high_water=%" PRIu64 " active=%u\n",
        broker.accepted, broker.cancelled, broker.missed, broker.deferred, broker.forwarded, broker.pin_high_water, pins());
    pthread_mutex_unlock(&broker.lock);
}
