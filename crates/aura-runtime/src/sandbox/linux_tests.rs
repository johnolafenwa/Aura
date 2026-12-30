use super::filter::{program, ARCHITECTURE};

/// Runs the filter as the kernel does, for the steps it has.
fn answer(call: libc::c_long, arguments: [u64; 6]) -> u32 {
    let program = program(1234, true);
    let load = |offset: u32| match offset {
        0 => call as u32,
        4 => ARCHITECTURE,
        offset => {
            let (index, half) = ((offset - 16) / 8, (offset - 16) % 8);
            assert_eq!(half, 0, "only the low half is read");
            arguments[index as usize] as u32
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
            0x06 => return step.k,
            code => panic!("step {code:#x}"),
        }
    }
}

const ALLOWED: u32 = libc::SECCOMP_RET_ALLOW;
const DENIED: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
const MISSING: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;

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
    let thread = i64::from(libc::CLONE_VM | libc::CLONE_THREAD);
    assert_eq!(answer(libc::SYS_clone, first(thread)), ALLOWED);
    assert_eq!(answer(libc::SYS_clone, first(17)), DENIED);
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
    assert_eq!(
        answer(libc::SYS_ioctl, [0, libc::TIOCSTI as u64, 0, 0, 0, 0]),
        DENIED
    );
    assert_eq!(
        answer(libc::SYS_ioctl, [0, libc::TIOCGWINSZ as u64, 0, 0, 0, 0]),
        ALLOWED
    );
}
