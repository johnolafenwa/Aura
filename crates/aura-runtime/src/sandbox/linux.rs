//! What Linux enforces: Landlock holds the files, a system-call filter holds
//! everything else a process can reach, and `RLIMIT_AS` holds memory.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::process::Child;

use super::limits::{Failure, Limits};

/// `RLIMIT_AS` refuses memory before it is used, so nobody has to watch.
pub const MEMORY_IS_WATCHED: bool = false;

/// Files every function can read: the zone files of `time` and `tz`.
const ALWAYS_READABLE: [&str; 2] = ["/usr/share/zoneinfo", "/etc/localtime"];

/// The most descriptors a sandboxed process holds. Each can keep memory in
/// the kernel, which `RLIMIT_AS` does not count.
const MOST_DESCRIPTORS: u64 = 256;

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// Nanoseconds of CPU time over every thread.
    pub cpu: u64,
    pub memory: u64,
}

/// What `child` has used. None when it has ended.
pub fn usage(child: &Child) -> Option<Usage> {
    // SAFETY: plain system calls that fill the values given.
    unsafe {
        let mut clock = 0;
        let mut time: libc::timespec = std::mem::zeroed();
        if libc::clock_getcpuclockid(child.id() as libc::pid_t, &mut clock) != 0
            || libc::clock_gettime(clock, &mut time) != 0
        {
            return None;
        }
        Some(Usage {
            cpu: time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64,
            memory: 0,
        })
    }
}

/// Whether this system can hold a call to `limits`, asked before anything
/// starts. Linux enforces every limit, so nothing here is partial.
pub fn check(_limits: &Limits) -> Result<(), Failure> {
    if filter::ARCHITECTURE == 0 {
        return Err(Failure::unsupported(
            "sandbox",
            "this processor has no system-call filter",
        ));
    }
    match landlock_version() {
        Ok(_) => Ok(()),
        Err(error) => Err(Failure::unsupported(
            "read",
            format!(
                "this system cannot hold a process to a set of files: Landlock, which came \
                 with Linux 5.13, is not available ({error})"
            ),
        )),
    }
}

/// Closes what the process inherited, apart from the standard streams and
/// `kept`.
pub fn close_descriptors_except(kept: RawFd) {
    let kept = kept as u32;
    let close = |first: u32, last: u32| {
        if first > last {
            return;
        }
        // SAFETY: the process has just begun, so nothing owns these yet.
        unsafe {
            if libc::syscall(libc::SYS_close_range, first, last, 0) != 0 {
                // Linux before 5.9. `last` is then bounded by the limit.
                let mut limit: libc::rlimit = std::mem::zeroed();
                libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
                for descriptor in first..=last.min(limit.rlim_cur.min(1 << 20) as u32) {
                    libc::close(descriptor as RawFd);
                }
            }
        }
    };
    close(3, kept - 1);
    close(kept + 1, u32::MAX);
}

/// Gives up every right the call does not grant. The process has one thread,
/// and every later one inherits this.
pub fn lock_down(limits: &Limits) -> Result<(), Failure> {
    let failed = |what: &str| {
        let error = io::Error::last_os_error();
        Failure::Failed(format!("cannot {what} in the sandbox process: {error}"))
    };
    // SAFETY: plain system calls on this process.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(failed("give up new privileges"));
        }
        // The process ends without leaving its memory in a file.
        set_limit(libc::RLIMIT_CORE, 0).map_err(|_| failed("turn off core files"))?;
        set_limit(libc::RLIMIT_NOFILE, MOST_DESCRIPTORS)
            .map_err(|_| failed("limit descriptors"))?;
        if let Some(cpu) = limits.cpu {
            // The caller watches the time closely. This holds if it cannot.
            set_limit(libc::RLIMIT_CPU, cpu.div_ceil(1_000_000_000) + 2)
                .map_err(|_| failed("limit CPU time"))?;
        }
        restrict_files(limits)?;
        drop_capabilities().map_err(|_| failed("drop capabilities"))?;
        filter::install().map_err(|_| failed("install the system-call filter"))?;
    }
    Ok(())
}

/// Sets both values of a limit, without raising either.
/// What names a limit: C libraries differ on its type.
#[cfg(target_env = "gnu")]
type Resource = libc::__rlimit_resource_t;
#[cfg(not(target_env = "gnu"))]
type Resource = libc::c_int;

fn set_limit(resource: Resource, value: u64) -> io::Result<()> {
    // SAFETY: plain system calls that read and write the value given.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(resource, &mut limit) != 0 {
            return Err(io::Error::last_os_error());
        }
        let value = (value as libc::rlim_t).min(limit.rlim_max);
        limit.rlim_cur = value;
        limit.rlim_max = value;
        if libc::setrlimit(resource, &limit) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Lets the process map `limit` bytes more than it has now.
pub fn limit_memory(limit: u64) -> Result<(), String> {
    let failed = |error: io::Error| format!("cannot limit memory in the sandbox process: {error}");
    let mapped = MAPPED.get().copied().unwrap_or_default();
    // `/proc` is out of reach by now, so the descriptor was opened before.
    let mut text = [0; 256];
    // SAFETY: reads into the buffer given.
    let read = unsafe { libc::pread(mapped, text.as_mut_ptr().cast(), text.len(), 0) };
    let pages = usize::try_from(read)
        .ok()
        .and_then(|read| std::str::from_utf8(&text[..read]).ok())
        .and_then(|text| text.split(' ').next())
        .and_then(|pages| pages.parse::<u64>().ok())
        .ok_or_else(|| failed(io::Error::last_os_error()))?;
    // SAFETY: closes the descriptor `lock_down` kept, which nothing else uses,
    // and asks for a constant.
    let page = unsafe {
        libc::close(mapped);
        libc::sysconf(libc::_SC_PAGESIZE) as u64
    };
    set_limit(libc::RLIMIT_AS, (pages * page).saturating_add(limit)).map_err(failed)
}

/// `/proc/self/statm`, open from before the files are held.
static MAPPED: std::sync::OnceLock<RawFd> = std::sync::OnceLock::new();

const CREATE_RULESET_VERSION: libc::c_uint = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

const EXECUTE: u64 = 1 << 0;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const REMOVE_DIR: u64 = 1 << 4;
const REMOVE_FILE: u64 = 1 << 5;
const MAKE_CHAR: u64 = 1 << 6;
const MAKE_DIR: u64 = 1 << 7;
const MAKE_REG: u64 = 1 << 8;
const MAKE_SOCK: u64 = 1 << 9;
const MAKE_FIFO: u64 = 1 << 10;
const MAKE_BLOCK: u64 = 1 << 11;
const MAKE_SYM: u64 = 1 << 12;
/// Landlock 2: move or link a file into another directory.
const REFER: u64 = 1 << 13;
/// Landlock 3.
const TRUNCATE: u64 = 1 << 14;
/// Landlock 5.
const IOCTL_DEV: u64 = 1 << 15;

/// Landlock 6: signals and abstract sockets outside the process.
const SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1 << 0;
const SCOPE_SIGNAL: u64 = 1 << 1;

#[repr(C)]
#[derive(Default)]
struct RulesetAttributes {
    files: u64,
    network: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttributes {
    allowed: u64,
    parent: RawFd,
}

fn landlock_version() -> io::Result<i64> {
    // SAFETY: asks for a number.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    if version < 1 {
        return Err(io::Error::last_os_error());
    }
    Ok(version)
}

/// Holds the process to the files of the call.
fn restrict_files(limits: &Limits) -> Result<(), Failure> {
    let failed = |what: &str, error: io::Error| {
        Failure::Failed(format!("cannot {what} in the sandbox process: {error}"))
    };
    if limits.memory.is_some() {
        let statm = open(c"/proc/self/statm", libc::O_RDONLY)
            .map_err(|error| failed("read the size of memory", error))?;
        let _ = MAPPED.set(std::os::fd::IntoRawFd::into_raw_fd(statm));
    }

    let version = landlock_version().map_err(|error| failed("hold the files", error))?;
    let mut handled = EXECUTE
        | WRITE_FILE
        | READ_FILE
        | READ_DIR
        | REMOVE_DIR
        | REMOVE_FILE
        | MAKE_CHAR
        | MAKE_DIR
        | MAKE_REG
        | MAKE_SOCK
        | MAKE_FIFO
        | MAKE_BLOCK
        | MAKE_SYM;
    if version >= 2 {
        handled |= REFER;
    }
    if version >= 3 {
        handled |= TRUNCATE;
    }
    if version >= 5 {
        handled |= IOCTL_DEV;
    }
    let attributes = RulesetAttributes {
        files: handled,
        network: 0,
        scoped: if version >= 6 {
            SCOPE_ABSTRACT_UNIX_SOCKET | SCOPE_SIGNAL
        } else {
            0
        },
    };
    // The first version knew only the first field.
    let size = if version >= 6 { 24 } else { 8usize };
    // SAFETY: `size` bytes of `attributes` are there to read, and the result
    // is a new descriptor.
    let ruleset = unsafe {
        let ruleset = libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attributes as *const RulesetAttributes,
            size,
            0,
        );
        if ruleset < 0 {
            return Err(failed("hold the files", io::Error::last_os_error()));
        }
        OwnedFd::from_raw_fd(ruleset as RawFd)
    };

    let read = READ_FILE | READ_DIR;
    let write = read
        | WRITE_FILE
        | REMOVE_DIR
        | REMOVE_FILE
        | MAKE_DIR
        | MAKE_REG
        | MAKE_SYM
        | REFER
        | TRUNCATE;
    for path in ALWAYS_READABLE {
        // A system without zone files has nothing to allow.
        let _ = allow_beneath(&ruleset, path, read & handled);
    }
    for (paths, rights) in [(&limits.read, read), (&limits.write, write)] {
        for path in paths {
            allow_beneath(&ruleset, path, rights & handled)
                .map_err(|error| failed(&format!("open `{path}`"), error))?;
        }
    }
    // SAFETY: a plain system call on the ruleset.
    if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0) } != 0 {
        return Err(failed("hold the files", io::Error::last_os_error()));
    }
    Ok(())
}

fn open(path: &std::ffi::CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: opens a new descriptor.
    unsafe {
        let descriptor = libc::open(path.as_ptr(), flags | libc::O_CLOEXEC);
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(descriptor))
    }
}

fn allow_beneath(ruleset: &OwnedFd, path: &str, rights: u64) -> io::Result<()> {
    let path = CString::new(path).map_err(io::Error::other)?;
    let parent = open(&path, libc::O_PATH)?;
    // SAFETY: `fstat` fills the value given.
    let directory = unsafe {
        let mut status: libc::stat = std::mem::zeroed();
        if libc::fstat(parent.as_raw_fd(), &mut status) != 0 {
            return Err(io::Error::last_os_error());
        }
        status.st_mode & libc::S_IFMT == libc::S_IFDIR
    };
    // The rights of a directory cannot be given on a file.
    let rights = if directory {
        rights
    } else {
        rights & (READ_FILE | WRITE_FILE | TRUNCATE)
    };
    let attributes = PathBeneathAttributes {
        allowed: rights,
        parent: parent.as_raw_fd(),
    };
    // SAFETY: a plain system call that reads `attributes`.
    let added = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd(),
            RULE_PATH_BENEATH,
            &attributes as *const PathBeneathAttributes,
            0,
        )
    };
    if added != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Gives up what the superuser can do. A process of an ordinary user has
/// none of it already.
fn drop_capabilities() -> io::Result<()> {
    #[repr(C)]
    struct Header {
        version: u32,
        process: libc::c_int,
    }
    const VERSION_3: u32 = 0x2008_0522;
    let header = Header {
        version: VERSION_3,
        process: 0,
    };
    // Two sets of the effective, permitted and inheritable halves.
    let none = [0u32; 6];
    // SAFETY: a plain system call that reads both values.
    if unsafe { libc::syscall(libc::SYS_capset, &header as *const Header, none.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The system-call filter, as the small programs the kernel runs for each
/// call.
mod filter {
    use std::io;

    #[cfg(target_arch = "x86_64")]
    pub const ARCHITECTURE: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    pub const ARCHITECTURE: u32 = 0xc000_00b7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub const ARCHITECTURE: u32 = 0;

    /// Every call added to Linux after `mseal`, the newest one looked at
    /// here, answers as an old kernel does.
    const NEWEST_KNOWN: u32 = 462;

    const NUMBER: u32 = 0;
    const ARCHITECTURE_FIELD: u32 = 4;
    /// The low half of argument `index`.
    const fn argument(index: u32) -> u32 {
        16 + index * 8
    }

    const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    const JUMP_EQUAL: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
    const JUMP_ABOVE: u16 = (libc::BPF_JMP | libc::BPF_JGT | libc::BPF_K) as u16;
    const JUMP_ANY_BIT: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
    const RETURN: u16 = (libc::BPF_RET | libc::BPF_K) as u16;

    const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
    const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
    const MISSING: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
    const KILL: u32 = libc::SECCOMP_RET_KILL_PROCESS;

    const fn step(code: u16, k: u32, yes: u8, no: u8) -> libc::sock_filter {
        libc::sock_filter {
            code,
            jt: yes,
            jf: no,
            k,
        }
    }

    // `libc` names these two only for some systems.
    const FCHMODAT2: libc::c_long = 452;
    const KEXEC_FILE_LOAD: libc::c_long = if cfg!(target_arch = "x86_64") {
        320
    } else {
        294
    };

    /// Calls no function has. Each reaches outside the process, or gives
    /// the kernel more to get wrong than the function is worth.
    const DENIED: &[libc::c_long] = &[
        // New programs.
        libc::SYS_execve,
        libc::SYS_execveat,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_fork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_vfork,
        // Other processes.
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_process_madvise,
        libc::SYS_process_mrelease,
        libc::SYS_kcmp,
        libc::SYS_pidfd_open,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_tkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
        libc::SYS_setpgid,
        libc::SYS_setsid,
        libc::SYS_setpriority,
        libc::SYS_ioprio_set,
        libc::SYS_sched_setattr,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setscheduler,
        libc::SYS_migrate_pages,
        libc::SYS_move_pages,
        libc::SYS_get_robust_list,
        // The network. The caller makes the connections.
        libc::SYS_socket,
        libc::SYS_connect,
        libc::SYS_bind,
        libc::SYS_listen,
        libc::SYS_accept,
        libc::SYS_accept4,
        // Memory shared by name, and queues.
        libc::SYS_memfd_create,
        libc::SYS_memfd_secret,
        libc::SYS_shmget,
        libc::SYS_shmat,
        libc::SYS_shmctl,
        libc::SYS_semget,
        libc::SYS_semctl,
        libc::SYS_semop,
        libc::SYS_semtimedop,
        libc::SYS_msgget,
        libc::SYS_msgctl,
        libc::SYS_msgsnd,
        libc::SYS_msgrcv,
        libc::SYS_mq_open,
        libc::SYS_mq_unlink,
        // Who may use a file, and its times. Landlock does not hold these.
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chmod,
        libc::SYS_fchmod,
        libc::SYS_fchmodat,
        FCHMODAT2,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chown,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lchown,
        libc::SYS_fchown,
        libc::SYS_fchownat,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_utime,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_utimes,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_futimesat,
        libc::SYS_utimensat,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        libc::SYS_name_to_handle_at,
        libc::SYS_open_by_handle_at,
        libc::SYS_inotify_add_watch,
        libc::SYS_fanotify_init,
        libc::SYS_fanotify_mark,
        // File systems and namespaces.
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_mount_setattr,
        libc::SYS_move_mount,
        libc::SYS_open_tree,
        libc::SYS_fsopen,
        libc::SYS_fsconfig,
        libc::SYS_fsmount,
        libc::SYS_fspick,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_quotactl,
        libc::SYS_quotactl_fd,
        libc::SYS_swapon,
        libc::SYS_swapoff,
        // The kernel itself.
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_userfaultfd,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_seccomp,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
        libc::SYS_kexec_load,
        KEXEC_FILE_LOAD,
        libc::SYS_reboot,
        libc::SYS_syslog,
        libc::SYS_acct,
        libc::SYS_personality,
        libc::SYS_settimeofday,
        libc::SYS_clock_settime,
        libc::SYS_adjtimex,
        libc::SYS_clock_adjtime,
        libc::SYS_sethostname,
        libc::SYS_setdomainname,
        libc::SYS_vhangup,
        libc::SYS_nfsservctl,
        libc::SYS_lookup_dcookie,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_iopl,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_ioperm,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_modify_ldt,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_uselib,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_ustat,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_sysfs,
    ];

    /// Adds the steps for one call: `rest` runs only for it, and starts
    /// with the call's number loaded.
    fn for_call(
        program: &mut Vec<libc::sock_filter>,
        call: libc::c_long,
        rest: &[libc::sock_filter],
    ) {
        program.push(step(JUMP_EQUAL, call as u32, 0, rest.len() as u8));
        program.extend_from_slice(rest);
    }

    /// The filter for a process with the id `own`.
    pub(super) fn program(own: u32, truncate_is_held: bool) -> Vec<libc::sock_filter> {
        let deny = step(RETURN, DENY, 0, 0);
        let allow = step(RETURN, ALLOW, 0, 0);
        let mut program = vec![
            // A call in another architecture's numbers would mean another
            // call here.
            step(LOAD, ARCHITECTURE_FIELD, 0, 0),
            step(JUMP_EQUAL, ARCHITECTURE, 1, 0),
            step(RETURN, KILL, 0, 0),
            step(LOAD, NUMBER, 0, 0),
            // Newer calls, and the x32 calls, which have a high bit set.
            step(JUMP_ABOVE, NEWEST_KNOWN, 0, 1),
            step(RETURN, MISSING, 0, 0),
        ];
        for call in DENIED {
            for_call(&mut program, *call, &[deny]);
        }
        if !truncate_is_held {
            // Landlock 3 holds it by path. `ftruncate` needs an open file.
            for_call(&mut program, libc::SYS_truncate, &[deny]);
        }
        // Threads, but no processes. The arguments of `clone3` are in memory
        // a filter cannot read, and the C library falls back to `clone`.
        for_call(
            &mut program,
            libc::SYS_clone3,
            &[step(RETURN, MISSING, 0, 0)],
        );
        for_call(
            &mut program,
            libc::SYS_clone,
            &[
                step(LOAD, argument(0), 0, 0),
                step(JUMP_ANY_BIT, libc::CLONE_THREAD as u32, 0, 1),
                allow,
                deny,
            ],
        );
        // Signals to the process itself: `abort` sends one.
        for call in [libc::SYS_kill, libc::SYS_tgkill] {
            for_call(
                &mut program,
                call,
                &[
                    step(LOAD, argument(0), 0, 0),
                    step(JUMP_EQUAL, own, 0, 1),
                    allow,
                    deny,
                ],
            );
        }
        // Limits and processors of the process itself, named by 0.
        for call in [libc::SYS_prlimit64, libc::SYS_sched_setaffinity] {
            for_call(
                &mut program,
                call,
                &[
                    step(LOAD, argument(0), 0, 0),
                    step(JUMP_EQUAL, 0, 1, 0),
                    step(JUMP_EQUAL, own, 0, 1),
                    allow,
                    deny,
                ],
            );
        }
        // Sending with this flag can open a connection by itself.
        for (call, flags) in [
            (libc::SYS_sendto, 3),
            (libc::SYS_sendmsg, 2),
            (libc::SYS_sendmmsg, 3),
        ] {
            for_call(
                &mut program,
                call,
                &[
                    step(LOAD, argument(flags), 0, 0),
                    step(JUMP_ANY_BIT, libc::MSG_FASTOPEN as u32, 0, 1),
                    deny,
                    allow,
                ],
            );
        }
        // The signal that ends the process with its caller stays set.
        for_call(
            &mut program,
            libc::SYS_prctl,
            &[
                step(LOAD, argument(0), 0, 0),
                step(JUMP_EQUAL, libc::PR_SET_PDEATHSIG as u32, 0, 1),
                deny,
                allow,
            ],
        );
        // Typing into the terminal of the caller.
        for_call(
            &mut program,
            libc::SYS_ioctl,
            &[
                step(LOAD, argument(1), 0, 0),
                step(JUMP_EQUAL, libc::TIOCSTI as u32, 2, 0),
                step(JUMP_EQUAL, libc::TIOCLINUX as u32, 1, 0),
                allow,
                deny,
            ],
        );
        program.push(allow);
        program
    }

    pub(super) fn install() -> io::Result<()> {
        let truncate_is_held = super::landlock_version().is_ok_and(|version| version >= 3);
        let steps = program(std::process::id(), truncate_is_held);
        let filter = libc::sock_fprog {
            len: steps.len() as libc::c_ushort,
            filter: steps.as_ptr().cast_mut(),
        };
        // SAFETY: a plain system call that reads the program.
        let installed = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                // Also stops a library's thread from keeping its rights.
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &filter as *const libc::sock_fprog,
            )
        };
        match installed {
            0 => Ok(()),
            -1 => Err(io::Error::last_os_error()),
            thread => Err(io::Error::other(format!(
                "thread {thread} started before the sandbox"
            ))),
        }
    }
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
