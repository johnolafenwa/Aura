#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include <signal.h>
#include <spawn.h>
#include <pthread.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <sys/ioctl.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <libproc.h>
#include <sys/random.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
extern char **environ;
int sandbox_init_with_parameters(const char *profile, uint64_t flags, const char *const parameters[], char **errorbuf);
static uint64_t vsize(void){ struct mach_task_basic_info i; mach_msg_type_number_t c=MACH_TASK_BASIC_INFO_COUNT; task_info(mach_task_self(),MACH_TASK_BASIC_INFO,(task_info_t)&i,&c); return i.virtual_size; }
static void limit_probe(int which,const char*name){
  pid_t p=fork(); if(p){int s;waitpid(p,&s,0);printf("%s child status %x\n",name,s);fflush(stdout);return;}
  uint64_t base=vsize(); struct rlimit r; 
  for(int rel=0;rel<2;rel++){ r.rlim_cur=r.rlim_max=(rel?0:base)+256ull<<20; if(!rel) r.rlim_cur=r.rlim_max=base+(256ull<<20);
    int rc=setrlimit(which,&r); printf("%s base=%lluMB set=%lluMB rc=%d errno=%d\n",name,base>>20,(unsigned long long)r.rlim_cur>>20,rc,rc?errno:0);}
  size_t got=0; for(int i=0;i<64;i++){ char*m=mmap(0,16<<20,PROT_READ|PROT_WRITE,MAP_ANON|MAP_PRIVATE,-1,0); if(m==MAP_FAILED){printf("%s mmap fails after %zuMB errno=%d\n",name,got>>20,errno);break;} memset(m,1,16<<20); got+=16<<20;}
  printf("%s mmap touched %zuMB\n",name,got>>20);
  got=0; for(int i=0;i<4096;i++){ char*m=malloc(256<<10); if(!m){printf("%s malloc fails after %zuMB\n",name,got>>20);break;} memset(m,1,256<<10); got+=256<<10;}
  printf("%s malloc touched %zuMB\n",name,got>>20); fflush(stdout); _exit(0);
}
static void *thr(void*a){return a;}
int main(int argc,char**argv){
  setvbuf(stdout,0,_IONBF,0);
  limit_probe(RLIMIT_AS,"RLIMIT_AS"); limit_probe(RLIMIT_DATA,"RLIMIT_DATA");
  int l=socket(AF_INET,SOCK_STREAM,0); struct sockaddr_in a={0}; a.sin_len=sizeof a;a.sin_family=AF_INET;a.sin_addr.s_addr=htonl(INADDR_LOOPBACK); bind(l,(void*)&a,sizeof a);listen(l,4); socklen_t n=sizeof a; getsockname(l,(void*)&a,&n);
  int c=socket(AF_INET,SOCK_STREAM,0); connect(c,(void*)&a,sizeof a); int s=accept(l,0,0);
  mkdir("/private/tmp/sbx-ok",0755);mkdir("/private/tmp/sbx-no",0755); close(open("/private/tmp/sbx-no/f",O_CREAT|O_WRONLY,0644)); close(open("/private/tmp/sbx-ok/f",O_CREAT|O_WRONLY,0644)); symlink("/private/tmp/sbx-no/f","/private/tmp/sbx-ok/link");
  pid_t parent=getpid();
  int up[2]; socketpair(AF_UNIX,SOCK_STREAM,0,up);
  pid_t p=fork();
  if(!p){
    close(c);
    const char*prof="(version 1)(deny default)(allow file-read-metadata)(allow sysctl-read)(allow signal (target self))(allow file-read* (subpath \"/usr/lib\")(subpath \"/System/Library\")(literal \"/dev/urandom\"))(allow file-read* (subpath (param \"R0\")))";
    const char*params[]={"R0","/private/tmp/sbx-ok",0}; char*err=0;
    int rc=sandbox_init_with_parameters(prof,0,params,&err); printf("sandbox rc=%d err=%s\n",rc,err?err:"-");
#define T(label,expr) do{errno=0;long v=(long)(expr);printf("%s -> %ld errno=%d %s\n",label,v,errno,errno?strerror(errno):"");}while(0)
    T("open ok",open("/private/tmp/sbx-ok/f",O_RDONLY)); T("open ok write",open("/private/tmp/sbx-ok/f",O_RDWR)); T("open no",open("/private/tmp/sbx-no/f",O_RDONLY)); T("open link",open("/private/tmp/sbx-ok/link",O_RDONLY)); T("open dotdot",open("/private/tmp/sbx-ok/../sbx-no/f",O_RDONLY));
    T("chmod no",chmod("/private/tmp/sbx-no/f",0777)); T("truncate no",truncate("/private/tmp/sbx-no/f",0)); T("stat no",access("/private/tmp/sbx-no/f",F_OK));
    int k=socket(AF_INET,SOCK_STREAM,0);T("socket",k);T("connect",connect(k,(void*)&a,sizeof a));T("bind",bind(k,(void*)&a,sizeof a));
    int u=socket(AF_INET,SOCK_DGRAM,0);T("udp send",sendto(u,"x",1,0,(void*)&a,sizeof a));
    char*av[]={"/usr/bin/true",0};pid_t q; T("posix_spawn",posix_spawn(&q,"/usr/bin/true",0,0,av,environ)); T("fork",fork()); T("exec",execv("/usr/bin/true",av)); T("kill parent",kill(parent,0));
    pthread_t t; T("pthread",pthread_create(&t,0,thr,0));
    char d; struct iovec io={&d,1}; char cb[CMSG_SPACE(4)]; struct msghdr m={0}; m.msg_iov=&io;m.msg_iovlen=1;m.msg_control=cb;m.msg_controllen=sizeof cb; T("recvmsg",recvmsg(up[1],&m,0)); int fd=*(int*)CMSG_DATA(CMSG_FIRSTHDR(&m)); T("write passed",write(fd,"hi",2)); char b[8]; T("read passed",read(fd,b,8));
    struct sockaddr un={0};un.sa_len=sizeof un;un.sa_family=AF_UNSPEC; T("af_unspec",connect(fd,(void*)&un,sizeof un)); T("disconnect",disconnectx(fd,SAE_ASSOCID_ANY,SAE_CONNID_ANY)); T("reconnect",connect(fd,(void*)&a,sizeof a));
    int ks=getpriority(PRIO_PROCESS,0); T("ncpu",sysconf(_SC_NPROCESSORS_ONLN)); unsigned char rnd[8]; T("getentropy",getentropy(rnd,8)); T("isatty",isatty(1)); T("shm_open",shm_open("/sbx",O_CREAT|O_RDWR,0600));
    (void)ks; _exit(0);
  }
  char d='x'; struct iovec io={&d,1}; char cb[CMSG_SPACE(4)]={0}; struct msghdr m={0}; m.msg_iov=&io;m.msg_iovlen=1;m.msg_control=cb;m.msg_controllen=sizeof cb; struct cmsghdr*h=CMSG_FIRSTHDR(&m);h->cmsg_level=SOL_SOCKET;h->cmsg_type=SCM_RIGHTS;h->cmsg_len=CMSG_LEN(4);*(int*)CMSG_DATA(h)=c; write(s,"yo",2); sendmsg(up[0],&m,0);
  int st;waitpid(p,&st,0);printf("sandbox child status %x\n",st);
  p=fork(); if(!p){ size_t g=0; for(;;){char*q=mmap(0,1<<20,3,MAP_ANON|MAP_PRIVATE,-1,0);memset(q,1,1<<20);g++; if(g>4096)_exit(0);} }
  mach_timebase_info_data_t tb;mach_timebase_info(&tb); printf("timebase %u/%u\n",tb.numer,tb.denom);
  uint64_t t0=mach_absolute_time(),peak=0;int polls=0; for(;;){ struct rusage_info_v4 r; if(proc_pid_rusage(p,RUSAGE_INFO_V4,(void*)&r))break; polls++; peak=r.ri_phys_footprint; if(peak>(256ull<<20)){kill(p,9);break;} usleep(2000);} wait4(p,&st,0,0); struct rusage ru;getrusage(RUSAGE_CHILDREN,&ru);
  printf("watch stop at %lluMB after %d polls maxrss %ldMB\n",peak>>20,polls,ru.ru_maxrss>>20);
  return 0;}
