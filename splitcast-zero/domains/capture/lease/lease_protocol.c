#define _GNU_SOURCE
#include "lease_protocol.h"
#include <errno.h>
#include <fcntl.h>
#include <linux/sync_file.h>
#include <poll.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

_Static_assert(sizeof(struct zc_frame) == 80, "wire ABI");
uint64_t zc_now_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts)) return 0;
    return (uint64_t)ts.tv_sec * UINT64_C(1000000000) + (uint64_t)ts.tv_nsec;
}
static int wait_read(int fd, int events, int ms) {
    uint64_t end = zc_now_ns() + (uint64_t)ms * 1000000;
    for (;;) {
        struct pollfd p = {.fd=fd,.events=(short)events};
        int r = poll(&p, 1, ms);
        if (r >= 0) return r == 1 && (p.revents & events) && !(p.revents & (POLLERR|POLLNVAL)) ? 1 : 0;
        if (errno != EINTR) return -1;
        uint64_t now=zc_now_ns();
        if(now>=end) return 0;
        ms=(int)((end-now+999999)/1000000);
    }
}
static int peer_ok(int fd) {
    struct ucred cred; socklen_t n=sizeof(cred);
    return getsockopt(fd,SOL_SOCKET,SO_PEERCRED,&cred,&n)==0 && n==sizeof(cred) && cred.uid==getuid();
}
static int socket_at(const char *path, int server) {
    struct sockaddr_un a={.sun_family=AF_UNIX};
    if(!path || strlen(path)>=sizeof(a.sun_path)) {errno=ENAMETOOLONG;return -1;}
    strcpy(a.sun_path,path);
    int fd=socket(AF_UNIX,SOCK_SEQPACKET|SOCK_CLOEXEC|SOCK_NONBLOCK,0);
    if(fd<0)return -1;
    if(server) {
        if(bind(fd,(struct sockaddr*)&a,sizeof(a)) || chmod(path,0600) || listen(fd,1)) {close(fd);return -1;}
    } else if(connect(fd,(struct sockaddr*)&a,sizeof(a)) || !peer_ok(fd)) {close(fd);return -1;}
    return fd;
}
int zc_listen(const char *path){return socket_at(path,1);}
int zc_connect(const char *path){return socket_at(path,0);}
static int send_packet(int sock,const void *p,size_t n,int fd){
    struct iovec iov={.iov_base=(void*)p,.iov_len=n};
    union {struct cmsghdr a; char buf[CMSG_SPACE(sizeof(int))];} ctl={0};
    struct msghdr m={.msg_iov=&iov,.msg_iovlen=1};
    if(fd>=0){m.msg_control=ctl.buf;m.msg_controllen=sizeof(ctl.buf);struct cmsghdr *c=CMSG_FIRSTHDR(&m);c->cmsg_level=SOL_SOCKET;c->cmsg_type=SCM_RIGHTS;c->cmsg_len=CMSG_LEN(sizeof(int));memcpy(CMSG_DATA(c),&fd,sizeof(fd));}
    return sendmsg(sock,&m,MSG_NOSIGNAL)==(ssize_t)n ? 0:-1;
}
/* Reject malformed packets; close every received fd, even on truncation. */
static int receive_packet(int sock,void *p,size_t n,int *fd){
    struct iovec iov={.iov_base=p,.iov_len=n};
    union {struct cmsghdr a; char buf[CMSG_SPACE(16*sizeof(int))];} ctl={0};
    struct msghdr m={.msg_iov=&iov,.msg_iovlen=1,.msg_control=ctl.buf,.msg_controllen=sizeof(ctl.buf)};
    ssize_t r=recvmsg(sock,&m,MSG_CMSG_CLOEXEC);int count=0,bad=0;*fd=-1;
    if(r==0 || (r<0 && errno==ECONNRESET))return -2;
    if(r<0)return -1;
    for(struct cmsghdr *c=CMSG_FIRSTHDR(&m);c;c=CMSG_NXTHDR(&m,c)){
        if(c->cmsg_level!=SOL_SOCKET||c->cmsg_type!=SCM_RIGHTS||c->cmsg_len<CMSG_LEN(0)){bad=1;continue;}
        size_t bytes=c->cmsg_len-CMSG_LEN(0);if(bytes%sizeof(int))bad=1;
        for(size_t i=0;i<bytes/sizeof(int);i++){int x;memcpy(&x,CMSG_DATA(c)+i*sizeof(int),sizeof(x));if(count++==0)*fd=x;else close(x);}
    }
    if(r!=(ssize_t)n||count>1||bad||(m.msg_flags&(MSG_TRUNC|MSG_CTRUNC))){if(*fd>=0)close(*fd);*fd=-1;return -1;}
    return 0;
}
_Static_assert(sizeof(struct zc_request) == 32, "request wire ABI");
static int request_frame(int s, uint64_t session, uint64_t generation, uint64_t deadline_ns, uint32_t flags) {
    uint64_t now = zc_now_ns();
    if (deadline_ns <= now || deadline_ns - now > ZC_WAIT_MS * UINT64_C(1000000) ||
        (!!session != !!generation)) return -1;
    struct zc_request req = {session, generation, deadline_ns,
                             ZC_WIRE_VERSION, flags};
    return send_packet(s, &req, sizeof(req), -1);
}
int zc_request_frame(int s, uint64_t session, uint64_t generation, uint64_t deadline_ns) {
    return request_frame(s, session, generation, deadline_ns, 0);
}
int zc_request_frame_sync(int s, uint64_t session, uint64_t generation, uint64_t deadline_ns) {
    return request_frame(s, session, generation, deadline_ns, ZC_REQUEST_SYNC_COMPLETION);
}
int zc_accept(int listener, struct zc_request *req) {
    int s = accept4(listener, NULL, NULL, SOCK_CLOEXEC | SOCK_NONBLOCK);
    if (s < 0) return -1;
    if (!peer_ok(s) || wait_read(s, POLLIN, ZC_WAIT_MS) != 1) {close(s);return -1;}
    int fd = -1;
    int r = receive_packet(s, req, sizeof(*req), &fd);
    if (fd >= 0) close(fd);
    uint64_t now = zc_now_ns();
    if (r || fd >= 0 || req->version != ZC_WIRE_VERSION || (req->reserved & ~ZC_REQUEST_SYNC_COMPLETION) || (!!req->session != !!req->generation) ||
        req->deadline_ns < now || req->deadline_ns - now > ZC_WAIT_MS * UINT64_C(1000000)) {
        close(s);return -1;
    }
    return s;
}
int zc_ready(int dmabuf) {return wait_read(dmabuf, POLLIN, 0) == 1;}
int zc_offer(int s, int dmabuf, const struct zc_frame *frame) {
    /* A queued cancellation or EOF forbids a grant. No GPU work happens here. */
    char c;
    ssize_t p = recv(s, &c, 1, MSG_PEEK | MSG_DONTWAIT);
    if (p >= 0 || (errno != EAGAIN && errno != EWOULDBLOCK)) return -1;
    struct stat st;
    if (fstat(dmabuf, &st) || (uint64_t)st.st_dev != frame->device ||
        (uint64_t)st.st_ino != frame->inode) return -1;
    if (send_packet(s, frame, sizeof(*frame), dmabuf)) return -1;
    return 0;
}
static bool wait_until(int fd, uint64_t deadline_ns) {
    for (;;) {
        uint64_t now = zc_now_ns();
        if (now >= deadline_ns || deadline_ns - now > ZC_WAIT_MS * UINT64_C(1000000)) return false;
        uint64_t left = deadline_ns - now;
        struct timespec ts = {(time_t)(left / 1000000000), (long)(left % 1000000000)};
        struct pollfd p = {.fd = fd, .events = POLLIN};
        int r = ppoll(&p, 1, &ts, NULL);
        if (r < 0 && errno == EINTR) continue;
        return r == 1 && (p.revents & POLLIN) && !(p.revents & (POLLERR | POLLNVAL)) && zc_now_ns() < deadline_ns;
    }
}
int zc_receive(int s, struct zc_frame *f, int *fd, uint64_t deadline_ns) {
    *fd = -1;
    if (!wait_until(s, deadline_ns)) return 0;
    if (receive_packet(s, f, sizeof(*f), fd) || *fd < 0) return -1;
    struct stat st;
    if (f->version != ZC_WIRE_VERSION || f->width != ZC_WIDTH || f->height != ZC_HEIGHT ||
        f->stride != ZC_STRIDE || f->offset || f->format != ZC_FORMAT || f->modifier != ZC_MODIFIER ||
        !f->session || !f->generation || !f->commit_ns || f->admission_ns < f->commit_ns || fstat(*fd,&st) ||
        (uint64_t)st.st_dev != f->device || (uint64_t)st.st_ino != f->inode) {
        close(*fd);*fd = -1;return -1;
    }
    if (zc_now_ns() >= deadline_ns) { close(*fd); *fd = -1; return 0; }
    return 1;
}
int zc_no_read(int s){return send_packet(s,"C",1,-1);}
int zc_begin_read(int s){return send_packet(s,"R",1,-1);}
int zc_done(int s,int fence){return fence>=0?send_packet(s,"F",1,fence):-1;}
int zc_done_sync(int s){return send_packet(s,"S",1,-1);}
int zc_pin_alive(int s) {
    char c; ssize_t r;
    do { r=recv(s,&c,1,MSG_PEEK|MSG_DONTWAIT); } while(r<0 && errno==EINTR);
    return r<0 && (errno==EAGAIN || errno==EWOULDBLOCK);
}
static int receive_control(int s,char *c,int *fd,int timeout){
    struct pollfd p={.fd=s,.events=POLLIN};
    int r; do { r=poll(&p,1,timeout); } while (r<0 && errno==EINTR);
    if(r<=0)return -1;
    return receive_packet(s,c,1,fd);
}
int zc_finish_mode(int lease, uint32_t flags){
    char c=0;int fd=-1,result=-1;
    int r=receive_control(lease,&c,&fd,ZC_WATCHDOG_MS);
    /* A cooperative receiver MUST consume the sole outbound packet and enqueue R
       before touching the GPU. No server packet remains unread after R. Linux
       AF_UNIX seqpacket delivers queued messages in order before EOF. An early
       EOF/reset before R is therefore a no-read cancellation, not a release timeout. */
    if(r==-2 || (r==0 && c=='C' && fd<0))result=0;
    else if(r==0 && c=='R' && fd<0){
        const bool sync = flags == ZC_REQUEST_SYNC_COMPLETION;
        /* A synchronous conversion has a bounded response time; timeout
           quarantines the BO, never proves completion. Retained legacy OBS
           reads remain unbounded until final F. */
        if(receive_control(lease,&c,&fd,sync ? ZC_WATCHDOG_MS : -1)==0) {
            if(sync && c=='S' && fd<0) result=2;
            else if(c=='F' && fd>=0 && wait_read(fd,POLLIN,ZC_WATCHDOG_MS)==1){
                struct sync_file_info info={0};
                if(ioctl(fd,SYNC_IOC_FILE_INFO,&info)==0 && info.status==1)result=1;
            }
        }
    }
    if(fd>=0)close(fd);
    close(lease);
    return result;
}

int zc_finish(int lease){return zc_finish_mode(lease,0);}
