//! The new process's side: what runs before, around and after the function.
//!
//! `enter` runs first in `main`, before the process has a second thread. It
//! gives up every right the call does not grant, for the whole life of the
//! process, and returns with the program's own start-up still to come.

use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use super::limits::{attempt, shorten, Failure, Trap};
use super::supervisor::{lock, read_answer, CHANNEL_VARIABLE, LIBRARY_PATHS};
use super::system;
use super::wire::{self, ConnectRequest, Progress, Reader, Start, Target, Unsupported};

/// What the caller sent, kept for the program's own start-up to pick up.
pub struct Child {
    pub start: Start,
    /// The bytes that followed the start message.
    pub body: Vec<u8>,
    channel: Mutex<OwnedFd>,
}

static CHILD: OnceLock<Child> = OnceLock::new();

/// Whether this program can be its own sandbox: its `main` calls `enter`.
static HOST: AtomicBool = AtomicBool::new(false);

/// Whether an allocation the system refuses ends the process.
static MEMORY_LIMITED: AtomicBool = AtomicBool::new(false);

pub fn is_host() -> bool {
    HOST.load(Ordering::Relaxed)
}

/// The call this process was started for. None in any other process.
pub fn current() -> Option<&'static Child> {
    CHILD.get()
}

/// Turns the process into the sandbox its caller asked for, or returns at
/// once when it has none. `prepare` runs with the process's full rights, for
/// what the caller's own program does before its code runs, such as loading
/// the libraries it names. The function has not run yet, so nothing here
/// needs to distrust the process.
pub fn enter(prepare: impl FnOnce(&Start, &[u8]) -> Result<(), String>) {
    HOST.store(true, Ordering::Relaxed);
    #[cfg(target_os = "macos")]
    super::guard::enter();
    let Some(channel) = take_channel() else {
        return;
    };
    // Give each thread the same heap. glibc reserves 64 MiB of address space
    // for a new one, which would count against the memory limit.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: the process has one thread.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
    let closed = system::close_descriptors_except(channel.as_raw_fd());
    #[cfg(coverage)]
    super::coverage::open();
    let Some((start, body)) = read_start(&channel) else {
        // The caller is gone.
        exit(1);
    };
    let locked = attempt("close files", closed)
        .and_then(|()| prepare(&start, &body).map_err(Failure::Failed))
        .and_then(|()| system::lock_down(&start.limits));
    for name in LIBRARY_PATHS {
        if !start.limits.env.iter().any(|kept| kept == name) {
            std::env::remove_var(name);
        }
    }
    let child = CHILD.get_or_init(|| Child {
        start,
        body,
        channel: Mutex::new(channel),
    });
    if let Err(failure) = locked {
        child.refuse(failure);
    }
    child.watch_caller();
    let _ = crate::runtime_value::SANDBOX_CONNECT.set(connect);
}

/// The socket to the caller, when the environment names one. Later code in
/// the process does not see the variable.
fn take_channel() -> Option<OwnedFd> {
    let number = std::env::var(CHANNEL_VARIABLE).ok()?;
    std::env::remove_var(CHANNEL_VARIABLE);
    let number = number.parse::<i32>().ok().filter(|number| *number > 2)?;
    // SAFETY: plain system calls. The descriptor is a Unix socket nothing
    // else in this new process knows of.
    unsafe {
        let mut kind: libc::c_int = 0;
        let mut size = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        let found = libc::getsockopt(
            number,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&mut kind as *mut libc::c_int).cast(),
            &mut size,
        );
        if found != 0 || kind != libc::SOCK_STREAM {
            return None;
        }
        libc::fcntl(number, libc::F_SETFD, libc::FD_CLOEXEC);
        Some(OwnedFd::from_raw_fd(number))
    }
}

fn read_start(channel: &OwnedFd) -> Option<(Start, Vec<u8>)> {
    let mut reader = Reader::default();
    let message = loop {
        // The caller is trusted, so its message has no limit.
        if let Some(message) = reader.take(|_| usize::MAX).ok()? {
            break message;
        }
        if reader.fill(channel.as_fd()).ok()? == Progress::End {
            return None;
        }
    };
    let (len, rest) = message.payload.split_first_chunk::<8>()?;
    let (header, body) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*len)).ok()?)?;
    let start = serde_json::from_slice(header).ok()?;
    Some((start, body.to_vec()))
}

impl Child {
    /// Ends the process when the caller ends: the socket then reads as
    /// closed. Linux sends a signal as well.
    fn watch_caller(&self) {
        let channel = lock(&self.channel).as_raw_fd();
        let _ = std::thread::Builder::new()
            .name("aura-sandbox-caller".to_string())
            .stack_size(64 << 10)
            .spawn(move || loop {
                let mut byte = [0u8; 1];
                // SAFETY: the process never closes the socket.
                let read = unsafe { libc::read(channel, byte.as_mut_ptr().cast(), 1) };
                if read >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    exit(1);
                }
            });
    }

    fn send(&self, tag: u8, payload: &[u8]) -> io::Result<()> {
        let channel = lock(&self.channel);
        wire::send(channel.as_fd(), tag, &[payload], None)
    }

    /// Sends the message that ends the call, and ends the process. The
    /// caller stops reading after it.
    fn send_last(&self, tag: u8, payload: &[u8]) -> ! {
        // The caller ends the process once it has the message.
        #[cfg(coverage)]
        super::coverage::write();
        let sent = self.send(tag, payload);
        exit(i32::from(sent.is_err()))
    }

    /// Ends a call whose limits this process cannot hold.
    fn refuse(&self, failure: Failure) -> ! {
        match failure {
            Failure::Unsupported { limit, reason } => {
                let message = Unsupported { limit, reason };
                let message = serde_json::to_vec(&message).unwrap_or_default();
                self.send_last(wire::UNSUPPORTED, &message)
            }
            Failure::Failed(reason) => self.send_failed(reason),
            other => self.send_failed(format!("{other:?}")),
        }
    }

    fn send_failed(&self, mut reason: String) -> ! {
        shorten(&mut reason, wire::most_bytes(wire::FAILED));
        self.send_last(wire::FAILED, reason.as_bytes())
    }

    /// The function runs next: its memory is counted from here, and the
    /// caller starts its clocks.
    pub fn begin(&self) {
        if let Some(limit) = self.start.limits.memory {
            if let Err(failure) = system::limit_memory(limit) {
                self.refuse(failure);
            }
            MEMORY_LIMITED.store(true, Ordering::SeqCst);
        }
        if self.send(wire::READY, &[]).is_err() {
            exit(1);
        }
    }

    pub fn finish_value(&self, bytes: &[u8]) -> ! {
        flush();
        self.send_last(wire::RESULT, bytes)
    }

    pub fn finish_trap(&self, trap: Trap) -> ! {
        flush();
        let trap = serde_json::to_vec(&trap.bounded()).unwrap_or_default();
        self.send_last(wire::TRAP, &trap)
    }

    pub fn finish_failed(&self, reason: &str) -> ! {
        flush();
        self.send_failed(reason.to_string())
    }

    /// Ends a program whose `main` returned `status`.
    pub fn finish_status(&self, status: i32) -> ! {
        flush();
        self.send_last(wire::STATUS, &status.to_le_bytes())
    }

    /// Whether the process runs a whole program, not one function.
    pub fn runs_program(&self) -> bool {
        matches!(self.start.target, Target::Program)
    }
}

impl Trap {
    /// The trap that ended the function, as the caller sees it.
    pub fn of(diagnostic: crate::diag::Diagnostic) -> Self {
        use crate::runtime_value::{recovered_trap_fields, Value};
        let fields = recovered_trap_fields(diagnostic);
        let text = |name: &str| match fields.get(name) {
            Some(Value::String(text)) => text.as_str().to_string(),
            _ => String::new(),
        };
        let number = |name: &str| match fields.get(name) {
            Some(Value::Int(number)) => number.as_i128().unwrap_or_default() as i64,
            _ => 0,
        };
        Trap {
            code: text("code"),
            message: text("message"),
            path: text("path"),
            line: number("line"),
            column: number("column"),
            frames: match fields.get("frames") {
                Some(Value::Vec(frames)) => frames
                    .elements
                    .iter()
                    .filter_map(|frame| match &*frame {
                        Value::String(text) => Some(text.as_str().to_string()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            },
        }
    }
}

/// Writes out what the function printed: `exit` skips every handler.
fn flush() {
    crate::runtime_value::flush_buffered_files();
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    // SAFETY: null names every open C stream.
    unsafe {
        libc::fflush(std::ptr::null_mut());
    }
}

fn exit(status: i32) -> ! {
    #[cfg(coverage)]
    super::coverage::write();
    // SAFETY: ends the process.
    unsafe { libc::_exit(status) }
}

/// Called when the system refuses memory. Under a limit the process says so
/// with its exit status: it may have no memory left for a message.
#[cold]
pub(crate) fn memory_refused() {
    if MEMORY_LIMITED.load(Ordering::Relaxed) {
        exit(super::supervisor::OUT_OF_MEMORY_STATUS);
    }
}

/// Opens a connection through the caller. The process cannot make a socket
/// itself, so the caller decides by the address the program wrote, and
/// passes the connected socket back.
fn connect(
    address: &str,
    deadline: Option<Instant>,
    wait: &dyn Fn(i32) -> io::Result<()>,
) -> io::Result<std::net::TcpStream> {
    let child = current().ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
    let (ours, theirs) = wire::socket_pair()?;
    let request = serde_json::to_vec(&ConnectRequest {
        address: address.to_string(),
        timeout_ms: deadline.map(|deadline| {
            let left = deadline.saturating_duration_since(Instant::now());
            u64::try_from(left.as_millis()).unwrap_or(u64::MAX)
        }),
    })
    .map_err(io::Error::other)?;
    {
        let channel = lock(&child.channel);
        wire::send(
            channel.as_fd(),
            wire::CONNECT,
            &[&request],
            Some(theirs.as_fd()),
        )?;
    }
    drop(theirs);
    wait(ours.as_raw_fd())?;
    read_answer(ours.as_raw_fd())
}

/// How far `thunk` is from the start of the program, and the start of its
/// code. The system moves a program each time it starts, but not the parts of
/// its file apart.
pub fn native_entry(thunk: i64) -> (i64, Vec<u8>) {
    let offset = thunk.wrapping_sub(anchor());
    // SAFETY: the entry of a function, which has at least this much code
    // before the end of the program's text.
    let code = unsafe { std::slice::from_raw_parts(thunk as *const u8, ENTRY_BYTES) };
    (offset, code.to_vec())
}

const ENTRY_BYTES: usize = 16;

/// An address in the program's own file. The runtime can be a library, which
/// the system moves apart from the program, so its addresses do not serve.
#[cfg(target_os = "linux")]
fn anchor() -> i64 {
    // SAFETY: reads a value the kernel gave this process.
    unsafe { libc::getauxval(libc::AT_PHDR) as i64 }
}

#[cfg(target_os = "macos")]
fn anchor() -> i64 {
    unsafe extern "C" {
        /// The header of the main program, from `crt_externs.h`.
        fn _NSGetMachExecuteHeader() -> *const libc::c_void;
    }
    // SAFETY: takes nothing and returns an address.
    unsafe { _NSGetMachExecuteHeader() as i64 }
}

/// The function `native_entry` described, in this process. None when this
/// is another program: its file changed under the caller.
pub fn native_target(offset: i64, code: &[u8]) -> Option<i64> {
    let thunk = anchor().wrapping_add(offset);
    (native_entry(thunk).1 == code).then_some(thunk)
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
