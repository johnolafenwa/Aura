#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <libproc.h>
#include <mach/mach.h>
static uint64_t vsize(void){ struct mach_task_basic_info i; mach_msg_type_number_t c=MACH_TASK_BASIC_INFO_COUNT; task_info(mach_task_self(),MACH_TASK_BASIC_INFO,(task_info_t)&i,&c); return i.virtual_size; }
static uint64_t foot(void){ struct rusage_info_v4 r; proc_pid_rusage(getpid(),RUSAGE_INFO_V4,(void*)&r); return r.ri_phys_footprint;}
static void t(size_t sz){
  pid_t p=fork(); if(p){int s;waitpid(p,&s,0);printf("size %zu child status %x\n",sz,s);return;}
  uint64_t base=vsize(); struct rlimit r; r.rlim_cur=r.rlim_max=base+(256ull<<20); setrlimit(RLIMIT_AS,&r);
  size_t got=0,next=128u<<20; for(;;){ char*m=malloc(sz); if(!m){printf("size %zu null after %zuMB footprint %lluMB\n",sz,got>>20,foot()>>20);_exit(0);} memset(m,1,sz); got+=sz; if(got>next){printf("size %zu at %zuMB footprint %lluMB\n",sz,got>>20,foot()>>20);next+=128u<<20;} if(got>(1ull<<30))_exit(0);}
}
int main(){ setvbuf(stdout,0,_IONBF,0); size_t s[]={64,1024,16384,65536,262144,1<<20,4<<20,32<<20}; for(int i=0;i<8;i++)t(s[i]);
 { uint64_t base=vsize(); struct rlimit r; r.rlim_cur=r.rlim_max=base+(256ull<<20); printf("rc %d\n",setrlimit(RLIMIT_AS,&r)); void*m=mmap(0,257u<<20,3,MAP_ANON|MAP_PRIVATE,-1,0); printf("probe over %d\n",m==MAP_FAILED); m=mmap(0,200u<<20,3,MAP_ANON|MAP_PRIVATE,-1,0); printf("probe under ok %d\n",m!=MAP_FAILED);
   mach_vm_address_t a=0; extern kern_return_t mach_vm_allocate(vm_map_t,mach_vm_address_t*,mach_vm_size_t,int); printf("mach_vm_allocate 257MB kr=%d\n",mach_vm_allocate(mach_task_self(),&a,257ull<<20,VM_FLAGS_ANYWHERE)); }
 return 0;}
