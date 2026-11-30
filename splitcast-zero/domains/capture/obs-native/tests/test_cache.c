#define _GNU_SOURCE
#include "../obs/import_cache.h"
#include "../obs/epoch.h"
#include <assert.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <unistd.h>
static int imports, destroys;
static void *import(const struct zc_frame *f, int fd) {
    (void)f; assert(fcntl(fd, F_GETFD) & FD_CLOEXEC); imports++; return malloc(1);
}
static void destroy(void *p) { destroys++; free(p); }
int main(void) {
    struct zc_cache c = {0};
    struct zc_epoch e = {0};
    struct zc_frame f = {.session=1, .generation=10, .width=1366, .height=768, .stride=5504, .modifier=ZC_MODIFIER, .format=ZC_FORMAT};
    char path[]="/tmp/zc-cache.XXXXXX";
    int fd=mkstemp(path); assert(fd>=0); unlink(path);
    struct stat st; assert(!fstat(fd,&st)); f.device=st.st_dev; f.inode=st.st_ino;
    assert(zc_cache_get(&c,&f,fd,import,destroy));
    int retained=-1;
    for(int i=0;i<ZC_CACHE_CAPACITY;i++)if(c.entries[i].texture)retained=c.entries[i].fd;
    assert(retained>=0 && retained!=fd);
    zc_epoch_drawn(&e,100,&f); assert(zc_target(&e,100)==10);
    f.generation=11;
    assert(!zc_epoch_accept(&e,100,&f)); assert(zc_epoch_accept(&e,101,&f));
    assert(zc_cache_get(&c,&f,fd,import,destroy)); assert(c.hits==1 && imports==1);
    close(fd); assert(!fstat(retained,&st)); /* lifetime pin survives incoming FD */
    fd=dup(retained); assert(fd>=0);
    f.session=2; assert(!zc_epoch_accept(&e,100,&f)); assert(zc_epoch_accept(&e,101,&f));
    assert(zc_cache_get(&c,&f,fd,import,destroy)); assert(imports==2);
    f.stride++; assert(zc_cache_get(&c,&f,fd,import,destroy)); assert(imports==3);
    f.stride++; assert(zc_cache_get(&c,&f,fd,import,destroy));
    f.stride++; assert(zc_cache_get(&c,&f,fd,import,destroy));
    assert(imports==5 && destroys==1 && c.evictions==1);
    zc_cache_clear(&c,destroy); assert(destroys==imports);
    close(fd);
    puts("PASS: session/generation coherence, layout key, FD pin, bounded LRU eviction");
}
