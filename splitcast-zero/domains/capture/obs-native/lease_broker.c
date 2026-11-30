#define _GNU_SOURCE
#include "lease_broker.h"
#include "transport.h"
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/random.h>
#include <time.h>
#include <unistd.h>

#define CAPACITY 16
struct allocation {
    int fd;
    bool registered, valid, live;
    struct zc_frame frame;
    uint64_t grants;
};
static struct {
    pthread_mutex_t lock;
    pthread_cond_t changed;
    struct allocation allocations[CAPACITY];
    int listener, active;
    bool disabled, waiting, trace, prior_only;
    uint64_t newest_generation;
    char *arm;
    uint64_t session, accepted, cancelled, missed, releases, gate_max_ns;
} broker = {.lock = PTHREAD_MUTEX_INITIALIZER, .active = -1};

static bool armed(void) {
    struct stat st;
    return !broker.disabled && !lstat(broker.arm, &st) && S_ISREG(st.st_mode) && st.st_uid == getuid();
}

static int choose(uint64_t generation, const char **reason) {
    int best = -1;
    *reason = "no_eligible";
    for (int i = 0; i < CAPACITY; i++) {
        const struct allocation *a = &broker.allocations[i];
        if (!a->registered || !a->valid || !a->live ||
            (generation && a->frame.generation != generation) ||
            (broker.prior_only && a->frame.generation >= broker.newest_generation)) continue;
        if (!zc_ready(a->fd)) { *reason = "not_ready"; continue; }
        if (best < 0 || a->frame.generation > broker.allocations[best].frame.generation) best = i;
    }
    return best;
}

static bool target_live(uint64_t generation) {
    for (int i = 0; i < CAPACITY; i++) {
        const struct allocation *a = &broker.allocations[i];
        if (a->registered && a->valid && a->live && a->frame.generation == generation) return true;
    }
    return false;
}

static void wake_waiter(void) {
    if (broker.waiting) pthread_cond_signal(&broker.changed);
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
        int slot = -1;
        const char *reason = "deadline_or_disarmed";
        struct zc_frame frame = {0};
        broker.waiting = true;
        while (armed() && (!request.session || request.session == broker.session) && zc_now_ns() < request.deadline_ns) {
            slot = choose(request.generation, &reason);
            if (slot >= 0) {
                frame = broker.allocations[slot].frame;
                frame.admission_ns = zc_now_ns();
                if (frame.admission_ns >= request.deadline_ns ||
                    zc_offer(conn, broker.allocations[slot].fd, &frame)) { slot = -1; reason = "offer_failed_or_expired"; }
                else { broker.active = slot; broker.allocations[slot].grants++; }
                break;
            }
            /* Exact retired generations can never be published again. */
            if (request.generation && !target_live(request.generation)) { reason = "exact_retired"; break; }
            /* Commit/release notifications wake the waiter. GPU readiness can change
               without a Wayland event, so recheck at most once per 0.5 ms of live demand. */
            uint64_t until = zc_now_ns() + 500000;
            if (until > request.deadline_ns) until = request.deadline_ns;
            struct timespec ts = {(time_t)(until / 1000000000), (long)(until % 1000000000)};
            pthread_cond_timedwait(&broker.changed, &broker.lock, &ts);
        }
        broker.waiting = false;
        if (slot < 0) {
            broker.missed++;
            if (broker.trace) {
                if (!armed()) reason = "disarmed";
                else if (request.session && request.session != broker.session) reason = "session_mismatch";
            }
        }
        pthread_mutex_unlock(&broker.lock);
        if (slot < 0) {
            if (broker.trace) fprintf(stderr, "ZC_MISS target=%" PRIu64 " session=%" PRIu64 " deadline_ns=%" PRIu64 " end_ns=%" PRIu64 " reason=%s\n",
                request.generation, request.session, request.deadline_ns, zc_now_ns(), reason);
            close(conn);continue;
        }
        int result = zc_finish(conn);
        if (result < 0) {
            fprintf(stderr, "FATAL ownership uncertain; no release generation=%" PRIu64 "\n", frame.generation);
            _exit(1);
        }
        uint64_t elapsed = zc_now_ns() - frame.admission_ns;
        pthread_mutex_lock(&broker.lock);
        if (result == 1) broker.accepted++; else broker.cancelled++;
        broker.active = -1;
        pthread_cond_broadcast(&broker.changed);
        pthread_mutex_unlock(&broker.lock);
        if (broker.trace) fprintf(stderr, "ZC_LEASE session=%" PRIu64 " generation=%" PRIu64 " dev=%" PRIu64
            " inode=%" PRIu64 " commit_ns=%" PRIu64 " result=%d lease_ms=%.6f\n",
            frame.session, frame.generation, frame.device, frame.inode, frame.commit_ns, result, elapsed / 1e6);
    }
}

int zc_broker_start(int listener, const char *arm_path) {
    pthread_condattr_t attr;
    if (pthread_condattr_init(&attr)) return -1;
    int r = pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    if (!r) r = pthread_cond_init(&broker.changed, &attr);
    pthread_condattr_destroy(&attr);
    if (r) return -1;
    broker.arm = strdup(arm_path);
    if (!broker.arm) return -1;
    broker.listener = listener;
    if (getrandom(&broker.session, sizeof(broker.session), 0) != sizeof(broker.session) || !broker.session) return -1;
    const char *trace = getenv("ZC_TRACE");
    broker.trace = trace && !strcmp(trace, "1");
    const char *policy = getenv("ZC_SELECTION");
    if (policy && strcmp(policy, "latest") && strcmp(policy, "prior")) return -1;
    broker.prior_only = policy && !strcmp(policy, "prior");
    fprintf(stderr, "ZC_POLICY %s\n", broker.prior_only ? "prior" : "latest");
    pthread_t thread;
    if (pthread_create(&thread, NULL, serve, NULL)) return -1;
    pthread_detach(thread);
    return 0;
}

int zc_broker_register(int fd, uint32_t stride, uint32_t offset, uint64_t modifier,
                       uint64_t device, uint64_t inode) {
    struct stat st;
    if (fstat(fd, &st) || (uint64_t)st.st_dev != device || (uint64_t)st.st_ino != inode ||
        stride != ZC_STRIDE || offset || modifier != ZC_MODIFIER) return -1;
    pthread_mutex_lock(&broker.lock);
    int slot = -1;
    for (int i = 0; i < CAPACITY; i++) {
        struct allocation *a = &broker.allocations[i];
        if (a->registered && a->frame.device == device && a->frame.inode == inode) {slot = -1;break;}
        if (!a->registered && slot < 0) slot = i;
    }
    if (slot >= 0 && !broker.disabled) {
        int owned = fcntl(fd, F_DUPFD_CLOEXEC, 0);
        if (owned < 0) slot = -1;
        else broker.allocations[slot] = (struct allocation){.fd = owned, .registered = true, .valid = true,
            .frame = {.session = broker.session, .device = device, .inode = inode, .modifier = modifier, .width = ZC_WIDTH,
                      .height = ZC_HEIGHT, .stride = stride, .offset = offset, .format = ZC_FORMAT,
                      .version = ZC_WIRE_VERSION}};
    } else slot = -1;
    pthread_mutex_unlock(&broker.lock);
    return slot;
}

int zc_broker_publish(int slot, uint64_t generation, uint64_t commit_ns) {
    if (slot < 0 || slot >= CAPACITY) return 0;
    pthread_mutex_lock(&broker.lock);
    struct allocation *a = &broker.allocations[slot];
    int r = 0;
    if (broker.active == slot) r = -1;
    else if (a->registered && a->valid && !broker.disabled) {
        a->grants = 0;
        a->frame.generation = generation;
        if (generation > broker.newest_generation) broker.newest_generation = generation;
        a->frame.commit_ns = commit_ns;
        a->live = true;
        wake_waiter();
    }
    pthread_mutex_unlock(&broker.lock);
    return r;
}

static uint64_t retire_locked(int slot) {
    struct allocation *a = &broker.allocations[slot];
    if (!a->registered) return 0;
    bool was_live = a->live;
    a->live = false;
    uint64_t generation = a->frame.generation;
    uint64_t elapsed = 0;
    if (broker.active == slot) {
        uint64_t start = zc_now_ns();
        while (broker.active == slot) pthread_cond_wait(&broker.changed, &broker.lock);
        elapsed = zc_now_ns() - start;
        broker.releases++;
        if (elapsed > broker.gate_max_ns) broker.gate_max_ns = elapsed;
    }
    if (was_live && a->grants && broker.trace) {
        fprintf(stderr, "ZC_RELEASE session=%" PRIu64 " generation=%" PRIu64 " grants=%" PRIu64
            " release_gate_ms=%.6f\n", a->frame.session, generation, a->grants, elapsed / 1e6);
    }
    a->grants = 0;
    return was_live ? generation : 0;
}
uint64_t zc_broker_retire(int slot) {
    if (slot < 0 || slot >= CAPACITY) return 0;
    pthread_mutex_lock(&broker.lock);
    uint64_t generation = retire_locked(slot);
    pthread_mutex_unlock(&broker.lock);
    return generation;
}
void zc_broker_unregister(int slot) {
    if (slot < 0 || slot >= CAPACITY) return;
    pthread_mutex_lock(&broker.lock);
    retire_locked(slot);
    if (broker.allocations[slot].registered) {
        close(broker.allocations[slot].fd);
        broker.allocations[slot] = (struct allocation){0};
    }
    pthread_mutex_unlock(&broker.lock);
}
int zc_broker_alias(uint64_t device, uint64_t inode) {
    pthread_mutex_lock(&broker.lock);
    int r = 0;
    for (int i = 0; i < CAPACITY; i++) {
        struct allocation *a = &broker.allocations[i];
        if (a->registered && a->frame.device == device && a->frame.inode == inode) {
            a->live = a->valid = false;
            if (broker.active == i) r = -1;
        }
    }
    pthread_mutex_unlock(&broker.lock);
    return r;
}
int zc_broker_disable(void) {
    pthread_mutex_lock(&broker.lock);
    broker.disabled = true;
    wake_waiter();
    int active = broker.active >= 0;
    pthread_mutex_unlock(&broker.lock);
    return active;
}
int zc_broker_active(void) {
    pthread_mutex_lock(&broker.lock);
    int active = broker.active >= 0;
    pthread_mutex_unlock(&broker.lock);
    return active;
}
void zc_broker_summary(void) {
    pthread_mutex_lock(&broker.lock);
    fprintf(stderr, "ZC_BROKER accepted=%" PRIu64 " cancelled=%" PRIu64 " missed=%" PRIu64
        " blocked_releases=%" PRIu64 " gate_max_ns=%" PRIu64 " active=%d\n",
        broker.accepted, broker.cancelled, broker.missed, broker.releases, broker.gate_max_ns, broker.active);
    pthread_mutex_unlock(&broker.lock);
}
