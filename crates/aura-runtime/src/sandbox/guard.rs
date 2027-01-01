//! Ends the sandboxes of a program that is killed, on macOS.
//!
//! Linux ends a process with its caller. macOS has nothing like that, and a
//! thread inside the sandbox is under the control of the code it runs with.
//! So the first call of a program starts one more process of the program,
//! which runs none of its code: it knows the sandboxes that run, waits for
//! the program to end, and ends what is left.

use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::supervisor::{lock, LIBRARY_PATHS};
use super::{system, wire};

/// Tells a new process that it is a guard: the number of its socket, and
/// the process it waits for.
const GUARD_VARIABLE: &str = "AURA_SANDBOX_GUARD";

const BEGIN: u8 = 1;
const END: u8 = 2;
const MESSAGE: usize = 5;

struct Guard {
    /// The program it was started for: a copy made with `fork` needs its own.
    caller: u32,
    socket: Arc<OwnedFd>,
}

static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

/// The guard's socket. Starts the guard when there is none.
pub fn socket() -> io::Result<Arc<OwnedFd>> {
    let caller = std::process::id();
    let mut guard = lock(&GUARD);
    if let Some(guard) = guard.as_ref().filter(|guard| guard.caller == caller) {
        // The guard sends nothing more, so only its end can be read.
        let mut entry = libc::pollfd {
            fd: guard.socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: names one entry.
        if unsafe { libc::poll(&mut entry, 1, 0) } == 0 {
            return Ok(guard.socket.clone());
        }
    }
    let socket = Arc::new(start(caller)?);
    *guard = Some(Guard {
        caller,
        socket: socket.clone(),
    });
    Ok(socket)
}

fn start(caller: u32) -> io::Result<OwnedFd> {
    let (mut ours, theirs) = UnixStream::pair()?;
    let descriptor = theirs.as_raw_fd();
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg0("aura-sandbox-guard")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .env(GUARD_VARIABLE, format!("{descriptor}:{caller}"));
    for name in LIBRARY_PATHS {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    // SAFETY: the closure only makes system calls.
    unsafe {
        command.pre_exec(move || {
            // A key that stops the program must not stop its guard first.
            if libc::fcntl(descriptor, libc::F_SETFD, 0) < 0 || libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut process = command.spawn()?;
    drop(theirs);
    ours.set_read_timeout(Some(Duration::from_secs(60)))?;
    if let Err(error) = ours.read_exact(&mut [0]) {
        let _ = process.kill();
        let _ = process.wait();
        return Err(error);
    }
    Ok(ours.into())
}

fn message(kind: u8, process: u32) -> [u8; MESSAGE] {
    let mut bytes = [kind; MESSAGE];
    bytes[1..].copy_from_slice(&process.to_le_bytes());
    bytes
}

/// Names this process to the guard, between a fork and an exec, so that no
/// moment passes in which the guard does not know of it.
pub fn begin(socket: RawFd) -> io::Result<()> {
    // SAFETY: asks for the number of this process.
    let process = unsafe { libc::getpid() } as u32;
    match wire::send_with_descriptor(socket, &message(BEGIN, process), None, 0)? {
        MESSAGE => Ok(()),
        _ => Err(io::ErrorKind::WriteZero.into()),
    }
}

/// Forgets a process that has ended.
pub fn end(socket: &OwnedFd, process: u32) {
    let _ = wire::send_with_descriptor(socket.as_raw_fd(), &message(END, process), None, 0);
}

/// Turns the process into a guard when it was started as one. It then never
/// returns.
pub fn enter() {
    let Ok(text) = std::env::var(GUARD_VARIABLE) else {
        return;
    };
    let parsed = text
        .split_once(':')
        .and_then(|(socket, caller)| Some((socket.parse().ok()?, caller.parse().ok()?)));
    let status = match parsed {
        Some((socket, caller)) => i32::from(watch(socket, caller).is_err()),
        None => 1,
    };
    // SAFETY: ends the process.
    unsafe { libc::_exit(status) }
}

fn watch(socket: RawFd, caller: libc::pid_t) -> io::Result<()> {
    system::close_descriptors_except(socket)?;
    let mut processes = Vec::new();
    // SAFETY: plain system calls. Each gets the number of events it is
    // given room for, and the socket is this process's own.
    unsafe {
        let mut socket = UnixStream::from_raw_fd(socket);
        socket.set_nonblocking(true)?;
        let queue = libc::kqueue();
        if queue < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut read: libc::kevent = std::mem::zeroed();
        read.ident = socket.as_raw_fd() as usize;
        read.filter = libc::EVFILT_READ;
        read.flags = libc::EV_ADD;
        let mut exit = read;
        exit.ident = caller as usize;
        exit.filter = libc::EVFILT_PROC;
        exit.fflags = libc::NOTE_EXIT;
        let none = std::ptr::null_mut();
        // An error for `exit` says that the caller has ended already.
        let mut gone = libc::kevent(queue, &read, 1, none, 0, std::ptr::null()) < 0
            || libc::kevent(queue, &exit, 1, none, 0, std::ptr::null()) < 0
            || libc::getppid() != caller;
        wire::send_with_descriptor(socket.as_raw_fd(), &[0], None, 0)?;
        while !gone {
            let mut event = read;
            let count = libc::kevent(queue, std::ptr::null(), 0, &mut event, 1, std::ptr::null());
            gone = count == 1 && event.filter == libc::EVFILT_PROC;
            // The caller's last messages are still there after its end.
            loop {
                let mut bytes = [0; MESSAGE];
                match socket.read(&mut bytes) {
                    Ok(MESSAGE) => {
                        let process = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
                        processes.retain(|known| *known != process);
                        if bytes[0] == BEGIN {
                            processes.push(process);
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    _ => {
                        gone = true;
                        break;
                    }
                }
            }
        }
        for process in processes.into_iter().filter(|process| *process > 1) {
            libc::kill(process, libc::SIGKILL);
        }
    }
    Ok(())
}
