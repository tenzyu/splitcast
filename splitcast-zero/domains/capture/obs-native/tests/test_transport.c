#define _GNU_SOURCE
#include "../transport.h"
#include <assert.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <pthread.h>
static int listener, file;static struct stat st;
static int offer(void){return zc_offer(listener,file,ZC_STRIDE,0,ZC_MODIFIER,1,st.st_dev,st.st_ino,zc_now_ns());}
static void *cancel(void *arg){int s=*(int*)arg;struct zc_frame f;int fd;int r=zc_receive(s,&f,&fd);if(fd>=0)close(fd);assert(r==0||r==1||r==-1);(void)zc_no_read(s);close(s);return NULL;}
int main(void){char dir[]="/tmp/zc-test.XXXXXX",path[108];assert(mkdtemp(dir));snprintf(path,sizeof(path),"%s/s",dir);listener=zc_listen(path);assert(listener>=0);file=open("/dev/null",O_RDONLY|O_CLOEXEC);assert(file>=0&&!fstat(file,&st));
    assert(offer()<0);
    int s=zc_connect(path);assert(s>=0);int l=offer();assert(l>=0);struct zc_frame f;int fd;assert(zc_receive(s,&f,&fd)==1);assert(fd>=0&&f.generation==1&&f.inode==(uint64_t)st.st_ino);assert(fcntl(fd,F_GETFD)&FD_CLOEXEC);close(fd);assert(zc_no_read(s)==0);close(s);assert(zc_finish(l)==0);
    s=zc_connect(path);assert(s>=0);l=offer();assert(l>=0);assert(zc_receive(s,&f,&fd)==1);close(fd);assert(zc_begin_read(s)==0);assert(zc_done(s,file)==0);close(s);assert(zc_finish(l)==-1); /* readable FD is not a sync_file */
    s=zc_connect(path);assert(s>=0);l=offer();assert(l>=0);assert(zc_receive(s,&f,&fd)==1);close(fd);assert(zc_begin_read(s)==0);close(s);assert(zc_finish(l)==-1); /* missing ACK cannot release */
    s=zc_connect(path);assert(s>=0);assert(zc_no_read(s)==0);close(s);assert(offer()<0); /* cancelled before offer */
    for(int i=0;i<200;i++){s=zc_connect(path);assert(s>=0);l=offer();assert(l>=0);assert(zc_no_read(s)==0);close(s);assert(zc_finish(l)==0);}
    for(int i=0;i<200;i++){s=zc_connect(path);assert(s>=0);l=offer();assert(l>=0);assert(zc_receive(s,&f,&fd)==1);close(fd);assert(zc_begin_read(s)==0);close(s);assert(zc_finish(l)==-1);}
    int grants=0,cancelled=0,uncertain=0;
    for(int i=0;i<200;i++){s=zc_connect(path);assert(s>=0);pthread_t t;assert(!pthread_create(&t,NULL,cancel,&s));if(i%3==0)usleep(6500);else if(i%3==1)usleep(5500);l=offer();assert(!pthread_join(t,NULL));if(l>=0){grants++;if(zc_finish(l)==0)cancelled++;else uncertain++;}}
    printf("cancel race: grants=%d acknowledged=%d uncertain=%d (uncertain must fail closed)\n",grants,cancelled,uncertain);
    assert(uncertain==0);
    close(file);close(listener);unlink(path);rmdir(dir);puts("PASS: fd identity, CLOEXEC, cancel, absent ACK, invalid fence, bounded socket demand");
}
