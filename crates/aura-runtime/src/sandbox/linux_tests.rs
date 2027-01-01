use super::filter::{program, ARCHITECTURE};

/// Runs the filter as the kernel does, for the steps it has.
fn answer(call: libc::c_long, arguments: [u64; 6]) -> u32 {
    answer_in(ARCHITECTURE, call, arguments)
}

fn answer_in(architecture: u32, call: libc::c_long, arguments: [u64; 6]) -> u32 {
    let program = program(1234, true);
    let load = |offset: u32| match offset {
        0 => call as u32,
        4 => architecture,
        offset => {
            let (index, half) = ((offset - 16) / 8, (offset - 16) % 8);
            (arguments[index as usize] >> (half * 8)) as u32
        }
    };
    let (mut at, mut held) = (0, 0u32);
    loop {
        let step = program[at];
        at += 1;
        let jump = |taken: bool| usize::from(if taken { step.jt } else { step.jf });
        match u32::from(step.code) & 0xf7 {
            0x20 => held = load(step.k),
            0x15 => at += jump(held == step.k),
            0x25 => at += jump(held > step.k),
            0x45 => at += jump(held & step.k != 0),
            0x54 => held &= step.k,
            0x06 => return step.k,
            code => panic!("step {code:#x}"),
        }
    }
}

const ALLOWED: u32 = libc::SECCOMP_RET_ALLOW;
const DENIED: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
const MISSING: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;

/// The C library decides how wide the number of a request is.
#[allow(clippy::unnecessary_cast)]
fn answer_device(request: libc::Ioctl) -> u32 {
    answer(libc::SYS_ioctl, [1, request as u64, 0, 0, 0, 0])
}

#[test]
fn the_filter_answers_each_kind_of_call() {
    let none = [0; 6];
    for call in [
        libc::SYS_read,
        libc::SYS_mmap,
        libc::SYS_openat,
        libc::SYS_futex,
    ] {
        assert_eq!(answer(call, none), ALLOWED);
    }
    for call in [
        libc::SYS_execve,
        libc::SYS_socket,
        libc::SYS_ptrace,
        libc::SYS_fchmodat,
        libc::SYS_memfd_create,
    ] {
        assert_eq!(answer(call, none), DENIED);
    }
    // Calls newer than the filter, and the calls of the x32 interface.
    assert_eq!(answer(5_000, none), MISSING);
    assert_eq!(answer(0x4000_0000 + 59, none), MISSING);
    assert_eq!(answer(libc::SYS_clone3, none), MISSING);
}

#[test]
fn the_filter_reads_the_arguments_that_matter() {
    let first = |value: i64| [value as u64, 0, 0, 0, 0, 0];
    let shared = libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SIGHAND;
    let thread = i64::from(shared | libc::CLONE_FILES);
    assert_eq!(answer(libc::SYS_clone, first(thread)), ALLOWED);
    assert_eq!(answer(libc::SYS_clone, first(17)), DENIED);
    // One with files of its own would have more of them.
    assert_eq!(answer(libc::SYS_clone, first(shared.into())), DENIED);
    assert_eq!(answer(libc::SYS_close_range, [3, 9, 0, 0, 0, 0]), ALLOWED);
    assert_eq!(answer(libc::SYS_close_range, [3, 9, 2, 0, 0, 0]), DENIED);
    for call in [libc::SYS_kill, libc::SYS_tgkill] {
        assert_eq!(answer(call, first(1234)), ALLOWED);
        assert_eq!(answer(call, first(1)), DENIED);
        assert_eq!(answer(call, first(0)), DENIED);
        assert_eq!(answer(call, first(-1)), DENIED);
    }
    for call in [libc::SYS_prlimit64, libc::SYS_sched_setaffinity] {
        assert_eq!(answer(call, first(0)), ALLOWED);
        assert_eq!(answer(call, first(1234)), ALLOWED);
        assert_eq!(answer(call, first(1)), DENIED);
    }
    assert_eq!(answer(libc::SYS_prctl, first(1)), DENIED);
    assert_eq!(answer(libc::SYS_prctl, first(15)), ALLOWED);
    let fast_open = libc::MSG_FASTOPEN as u64;
    assert_eq!(answer(libc::SYS_sendto, [3, 0, 1, fast_open, 0, 0]), DENIED);
    assert_eq!(answer(libc::SYS_sendto, [3, 0, 1, 0, 0, 0]), ALLOWED);
    assert_eq!(
        answer(libc::SYS_sendmsg, [3, 0, fast_open, 0, 0, 0]),
        DENIED
    );
    assert_eq!(answer_device(libc::TIOCSTI), DENIED);
    assert_eq!(answer_device(libc::TIOCGWINSZ), ALLOWED);
}

#[test]
fn the_filter_belongs_to_one_architecture() {
    let kill = libc::SECCOMP_RET_KILL_PROCESS;
    // 32-bit x86, and 32-bit ARM.
    for other in [0x4000_0003, 0x4000_0028] {
        assert_eq!(answer_in(other, libc::SYS_read, [0; 6]), kill);
    }
}

#[test]
fn a_file_opens_to_read_or_to_write() {
    let open = |flags: i32| answer(libc::SYS_openat, [0, 1, flags as u64, 0, 0, 0]);
    for flags in [
        libc::O_RDONLY,
        libc::O_RDONLY | libc::O_CLOEXEC,
        libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
        libc::O_RDWR | libc::O_TRUNC,
    ] {
        assert_eq!(open(flags), ALLOWED, "{flags:o}");
    }
    for flags in [
        libc::O_RDONLY | libc::O_TRUNC,
        libc::O_ACCMODE,
        libc::O_ACCMODE | libc::O_NONBLOCK,
    ] {
        assert_eq!(open(flags), DENIED, "{flags:o}");
    }
    #[cfg(target_arch = "x86_64")]
    assert_eq!(answer(libc::SYS_open, [1, 3, 0, 0, 0, 0]), DENIED);
    assert_eq!(answer(libc::SYS_openat2, [0; 6]), MISSING);
}

#[test]
fn only_connected_streams_are_made() {
    let pair = |family: i32, kind: i32, protocol: u64| {
        let arguments = [family as u64, kind as u64, protocol, 0, 0, 0];
        answer(libc::SYS_socketpair, arguments)
    };
    let stream = libc::SOCK_STREAM;
    assert_eq!(pair(libc::AF_UNIX, stream, 0), ALLOWED);
    let flags = libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    assert_eq!(pair(libc::AF_UNIX, stream | flags, 0), ALLOWED);
    assert_eq!(pair(libc::AF_UNIX, libc::SOCK_DGRAM, 0), DENIED);
    assert_eq!(pair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0), DENIED);
    assert_eq!(pair(libc::AF_UNIX, stream, 1), DENIED);
    assert_eq!(pair(libc::AF_INET, stream, 0), DENIED);
    // Nor is a message sent to a place it names.
    for address in [1, 1 << 32] {
        let arguments = [3, 0, 1, 0, address, 16];
        assert_eq!(answer(libc::SYS_sendto, arguments), DENIED);
    }
}

#[test]
fn an_open_file_sends_no_signals() {
    let request = |request: i32, argument: i32| {
        answer(
            libc::SYS_fcntl,
            [1, request as u64, argument as u64, 0, 0, 0],
        )
    };
    assert_eq!(request(libc::F_SETFL, libc::O_NONBLOCK), ALLOWED);
    assert_eq!(request(libc::F_GETFL, 0), ALLOWED);
    assert_eq!(request(libc::F_DUPFD_CLOEXEC, 3), ALLOWED);
    assert_eq!(request(libc::F_SETFL, libc::O_ASYNC), DENIED);
    for refused in [
        libc::F_SETOWN,
        15, // F_SETOWN_EX
        10, // F_SETSIG
        libc::F_NOTIFY,
        libc::F_SETLEASE,
        libc::F_SETPIPE_SZ,
    ] {
        assert_eq!(request(refused, 1), DENIED, "{refused}");
    }
    for allowed in [libc::TCGETS, libc::FIONBIO, libc::FIONREAD, libc::FIOCLEX] {
        assert_eq!(answer_device(allowed), ALLOWED);
    }
    for refused in [
        libc::TCSETS,
        libc::TIOCSWINSZ,
        libc::TIOCEXCL,
        libc::TIOCSPGRP,
        libc::FIOASYNC,
        0x8901, // FIOSETOWN
        0x8902, // SIOCSPGRP
        0x8912, // SIOCGIFCONF
    ] {
        assert_eq!(answer_device(refused), DENIED, "{refused:#x}");
    }
    let option = |level: i32, option: i32| {
        answer(
            libc::SYS_setsockopt,
            [3, level as u64, option as u64, 0, 0, 0],
        )
    };
    assert_eq!(option(libc::SOL_SOCKET, libc::SO_KEEPALIVE), ALLOWED);
    assert_eq!(option(libc::IPPROTO_TCP, libc::TCP_NODELAY), ALLOWED);
    assert_eq!(option(libc::SOL_SOCKET, libc::SO_SNDBUF), DENIED);
    assert_eq!(option(libc::SOL_SOCKET, libc::SO_RCVBUF), DENIED);
}

#[test]
fn a_rule_does_not_follow_a_link() {
    let root = std::env::temp_dir().join(format!("aura-link-{}", std::process::id()));
    std::fs::create_dir_all(root.join("real")).unwrap();
    let link = root.join("link");
    let _ = std::os::unix::fs::symlink(root.join("real"), &link);
    let text = |path: &std::path::Path| path.to_str().unwrap().to_string();
    let open = |path: &str| super::open_path(path, libc::RESOLVE_NO_SYMLINKS);
    let real = text(&root.join("real").canonicalize().unwrap());
    assert!(open(&real).is_ok());
    let error = open(&text(&link)).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_thread_that_is_already_there_is_noticed() {
    // The one that runs this test is the second at least.
    assert!(super::only_thread().is_err());
}

#[test]
fn every_limit_can_be_held_here() {
    assert!(super::filter::available().is_ok());
    let mut own = std::process::Command::new("/bin/true").spawn().unwrap();
    assert!(super::usage(&own).unwrap().is_some());
    own.wait().unwrap();
    assert!(super::usage(&own).unwrap().is_none());
}
