//! The caller's side of a sandboxed call: it starts the process, watches it
//! from outside, makes the connections it asks for, and ends it.

use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::limits::{Failure, Limits, NetRule, Trap};
use super::system;
use super::wire::{self, Message, Progress, Reader, Start, Target};

/// The variable that tells a new process it is a sandbox, by the number of
/// the socket to its caller.
pub const CHANNEL_VARIABLE: &str = "AURA_SANDBOX_CHANNEL";

/// The status of a process that ran out of memory: it has none left to say
/// so with. A program can end with it too, which costs it only a wrong
/// message.
pub const OUT_OF_MEMORY_STATUS: i32 = 86;

/// How long the process has to lock itself down.
const STARTUP_LIMIT: Duration = Duration::from_secs(60);

/// How long a process may live on after it closed its socket.
const EXIT_GRACE: Duration = Duration::from_secs(1);

/// The longest the caller sleeps before it looks at the call's limits.
const LONGEST_WAIT: Duration = Duration::from_millis(50);
const SHORTEST_WAIT: Duration = Duration::from_millis(2);

/// The most connections one call opens at a time, and the longest one takes.
const MAX_CONNECTING: usize = 64;
const CONNECT_LIMIT: Duration = Duration::from_secs(75);

/// A program other than this one to start as the sandbox.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub executable: Option<PathBuf>,
    pub arguments: Vec<String>,
}

/// Runs `start` in a process of its own. `body` follows it on the wire. Ends
/// the process when `cancelled` is set.
pub fn run(
    start: &Start,
    body: &[&[u8]],
    launch: &Launch,
    cancelled: &AtomicBool,
) -> Result<Reply, Failure> {
    system::check(&start.limits)?;
    let failed = |what: &str, error: io::Error| Failure::Failed(format!("{what}: {error}"));
    let (channel, theirs) =
        wire::socket_pair().map_err(|error| failed("cannot open a socket", error))?;
    let mut process = Process(
        spawn(start, launch, theirs)
            .map_err(|error| failed("cannot start the sandbox process", error))?,
    );
    let header = serde_json::to_vec(start).expect("a start message is plain data");
    let header_len = (header.len() as u64).to_le_bytes();
    let mut parts: Vec<&[u8]> = vec![&header_len, &header];
    parts.extend_from_slice(body);
    // A process that ended early cannot read this. How it ended says more
    // than the error here.
    let _ = wire::send(channel.as_fd(), wire::START, &parts, None);
    set_nonblocking(&channel).map_err(|error| failed("cannot set up a socket", error))?;
    Watch {
        limits: &start.limits,
        channel,
        reader: Reader::default(),
        begun: Instant::now(),
        running: None,
        connecting: Arc::new(AtomicUsize::new(0)),
    }
    .run(&mut process, cancelled)
}

/// What a call that ended well sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    /// The bytes of the function's value.
    Value(Vec<u8>),
    /// The status a program's `main` ended with.
    Status(i32),
}

/// The process, ended and reaped wherever the call stops.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(start: &Start, launch: &Launch, channel: OwnedFd) -> io::Result<Child> {
    let program = matches!(start.target, Target::Program);
    let executable = match &launch.executable {
        Some(executable) => executable.clone(),
        // The running file itself, even when its path now names another.
        None if cfg!(target_os = "linux") => PathBuf::from("/proc/self/exe"),
        None => std::env::current_exe()?,
    };
    let mut command = Command::new(&executable);
    if launch.executable.is_none() {
        if let Some(name) = std::env::args_os().next() {
            command.arg0(name);
        }
    }
    command.args(&launch.arguments);
    if !program {
        command.stdin(Stdio::null());
    }
    command.env_clear();
    // The loader finds the program's libraries by these.
    let passed = [
        "LD_LIBRARY_PATH",
        "DYLD_LIBRARY_PATH",
        "DYLD_FRAMEWORK_PATH",
        #[cfg(coverage)]
        super::coverage::FILE_VARIABLE,
    ];
    for name in passed
        .into_iter()
        .chain(start.limits.env.iter().map(String::as_str))
    {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let descriptor = channel.as_raw_fd();
    command.env(CHANNEL_VARIABLE, descriptor.to_string());
    let caller = std::process::id();
    // SAFETY: the closure only makes system calls, which are allowed between
    // a fork and an exec.
    unsafe {
        command.pre_exec(move || prepare_child(descriptor, program, caller));
    }
    command.spawn()
}

/// Runs in the new process before it becomes the program.
fn prepare_child(channel: RawFd, program: bool, caller: u32) -> io::Result<()> {
    // SAFETY: plain system calls on this process.
    unsafe {
        if libc::fcntl(channel, libc::F_SETFD, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
        // A function does not share the caller's terminal. A whole program
        // does: the person at it stops both with one key.
        if !program && libc::setsid() < 0 {
            return Err(io::Error::last_os_error());
        }
        #[cfg(target_os = "linux")]
        {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(io::Error::last_os_error());
            }
            // The caller may have ended before the line above.
            if libc::getppid() as u32 != caller {
                libc::_exit(1);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = caller;
    }
    Ok(())
}

fn set_nonblocking(socket: &OwnedFd) -> io::Result<()> {
    // SAFETY: plain system calls on a descriptor this owns.
    unsafe {
        let flags = libc::fcntl(socket.as_raw_fd(), libc::F_GETFL);
        if flags < 0 || libc::fcntl(socket.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Waits until `socket` has something to read or `wait` has passed.
fn wait_readable(socket: RawFd, wait: Duration) {
    let mut poll = libc::pollfd {
        fd: socket,
        events: libc::POLLIN,
        revents: 0,
    };
    // Rounded up, so that a wait shorter than a millisecond is not none.
    let milliseconds = wait.as_micros().div_ceil(1000).min(60_000) as libc::c_int;
    // SAFETY: `poll` names one entry.
    unsafe {
        libc::poll(&mut poll, 1, milliseconds);
    }
}

/// The function runs since `since`, and had used `usage` by then.
struct Running {
    since: Instant,
    usage: system::Usage,
}

struct Watch<'a> {
    limits: &'a Limits,
    channel: OwnedFd,
    reader: Reader,
    begun: Instant,
    running: Option<Running>,
    connecting: Arc<AtomicUsize>,
}

impl Watch<'_> {
    fn run(&mut self, process: &mut Process, cancelled: &AtomicBool) -> Result<Reply, Failure> {
        loop {
            let progress = self
                .reader
                .fill(self.channel.as_fd())
                .map_err(|error| Failure::Failed(format!("lost the sandbox process: {error}")))?;
            while let Some(message) = self.next_message()? {
                if let Some(ended) = self.receive(message, process) {
                    return ended;
                }
            }
            if progress == Progress::End {
                return Err(self.ended(process));
            }
            if cancelled.load(Ordering::SeqCst) {
                return Err(Failure::Cancelled);
            }
            let wait = self.check_limits(process)?;
            if progress == Progress::Nothing {
                wait_readable(self.channel.as_raw_fd(), wait);
            }
        }
    }

    fn next_message(&mut self) -> Result<Option<Message>, Failure> {
        self.reader.take(wire::MAX_MESSAGE).map_err(|_| {
            Failure::Failed(format!(
                "the result is larger than {} MiB",
                wire::MAX_MESSAGE >> 20
            ))
        })
    }

    /// Acts on one message. Some when it ends the call.
    fn receive(&mut self, message: Message, process: &Process) -> Option<Result<Reply, Failure>> {
        let running = self.running.is_some();
        let malformed = || Failure::Failed("the sandbox process sent a bad message".to_string());
        Some(match message.tag {
            wire::READY if !running => {
                self.running = Some(Running {
                    since: Instant::now(),
                    usage: system::usage(&process.0).unwrap_or_default(),
                });
                return None;
            }
            wire::UNSUPPORTED if !running => Err(match serde_json::from_slice(&message.payload) {
                Ok(wire::Unsupported { limit, reason }) => Failure::Unsupported { limit, reason },
                Err(_) => malformed(),
            }),
            wire::FAILED => Err(Failure::Failed(
                String::from_utf8_lossy(&message.payload).into_owned(),
            )),
            wire::CONNECT if running => {
                self.connect(message);
                return None;
            }
            wire::RESULT if running => Ok(Reply::Value(message.payload)),
            wire::STATUS if running => match <[u8; 4]>::try_from(message.payload.as_slice()) {
                Ok(status) => Ok(Reply::Status(i32::from_le_bytes(status))),
                Err(_) => Err(malformed()),
            },
            wire::TRAP if running => Err(match serde_json::from_slice::<Trap>(&message.payload) {
                Ok(trap) => Failure::Trapped(trap),
                Err(_) => malformed(),
            }),
            _ => Err(malformed()),
        })
    }

    /// Stops a call past a limit. Returns how long to wait before the next
    /// look.
    fn check_limits(&self, process: &Process) -> Result<Duration, Failure> {
        let Some(running) = &self.running else {
            if self.begun.elapsed() > STARTUP_LIMIT {
                return Err(Failure::Failed(
                    "the sandbox process did not start in time".to_string(),
                ));
            }
            return Ok(LONGEST_WAIT);
        };
        let mut wait = LONGEST_WAIT;
        if let Some(limit) = self.limits.wall {
            let left = Duration::from_nanos(limit).saturating_sub(running.since.elapsed());
            if left.is_zero() {
                return Err(Failure::TimedOut);
            }
            wait = wait.min(left);
        }
        if self.limits.cpu.is_none() && !system::MEMORY_IS_WATCHED {
            return Ok(wait);
        }
        // None once the process has ended, which the socket reports.
        let Some(usage) = system::usage(&process.0) else {
            return Ok(wait);
        };
        if let Some(limit) = self.limits.cpu {
            let used = usage.cpu.saturating_sub(running.usage.cpu);
            if used >= limit {
                return Err(Failure::OutOfCpu);
            }
            // Every core can work for the process at once.
            let cores = std::thread::available_parallelism().map_or(1, usize::from) as u64;
            wait = wait.min(Duration::from_nanos((limit - used) / cores).max(SHORTEST_WAIT));
        }
        if let Some(limit) = self.limits.memory.filter(|_| system::MEMORY_IS_WATCHED) {
            if usage.memory.saturating_sub(running.usage.memory) > limit {
                return Err(Failure::OutOfMemory);
            }
            wait = wait.min(SHORTEST_WAIT);
        }
        Ok(wait)
    }

    /// Why a process that closed its socket with no result ended.
    fn ended(&self, process: &mut Process) -> Failure {
        let closed = Instant::now();
        let status = loop {
            match process.0.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if closed.elapsed() < EXIT_GRACE => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                _ => {
                    return Failure::Failed("the sandbox process stopped answering".to_string());
                }
            }
        };
        if self.running.is_none() {
            return Failure::Failed(format!("the sandbox process did not start: {status}"));
        }
        self.explain(status)
    }

    fn explain(&self, status: ExitStatus) -> Failure {
        match (status.code(), status.signal()) {
            (Some(OUT_OF_MEMORY_STATUS), _) if self.limits.memory.is_some() => Failure::OutOfMemory,
            (Some(code), _) => Failure::Exited(i64::from(code)),
            // The system's own limit, a little past the one watched here.
            (_, Some(libc::SIGXCPU)) if self.limits.cpu.is_some() => Failure::OutOfCpu,
            (_, signal) => Failure::Crashed(i64::from(signal.unwrap_or_default())),
        }
    }

    /// Answers a request for a connection from a thread of its own.
    fn connect(&self, message: Message) {
        let Some(reply) = message.descriptor else {
            return;
        };
        let Ok(request) = serde_json::from_slice::<wire::ConnectRequest>(&message.payload) else {
            return;
        };
        if !allowed(&self.limits.net, &request.address) {
            return answer(&reply, Err(io::Error::from_raw_os_error(libc::EACCES)));
        }
        let slot = ConnectSlot(self.connecting.clone());
        if slot.0.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTING {
            return answer(&reply, Err(io::Error::from_raw_os_error(libc::EMFILE)));
        }
        let limit = request
            .timeout_ms
            .map_or(CONNECT_LIMIT, Duration::from_millis)
            .min(CONNECT_LIMIT);
        let _ = std::thread::Builder::new()
            .name("aura-sandbox-connect".to_string())
            .spawn(move || {
                let _slot = slot;
                answer(&reply, connect(&request.address, limit));
            });
    }
}

struct ConnectSlot(Arc<AtomicUsize>);

impl Drop for ConnectSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn allowed(rules: &[NetRule], address: &str) -> bool {
    rules.iter().any(|rule| rule.allows(address))
}

/// Connects to the first address of a name that answers.
fn connect(address: &str, limit: Duration) -> io::Result<std::net::TcpStream> {
    use std::net::ToSocketAddrs;
    let begun = Instant::now();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the name has no address");
    for candidate in address.to_socket_addrs()? {
        let left = limit.saturating_sub(begun.elapsed());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match std::net::TcpStream::connect_timeout(&candidate, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// One message on the socket the request came with: `0` and the connection,
/// or the number of an error (0 when it has none) and its text.
fn answer(reply: &OwnedFd, outcome: io::Result<std::net::TcpStream>) {
    let _ = match outcome {
        Ok(stream) => wire::send_with_descriptor(reply.as_raw_fd(), &[0], Some(stream.as_fd())),
        Err(error) => {
            let mut bytes = vec![1];
            bytes.extend_from_slice(&error.raw_os_error().unwrap_or(0).to_le_bytes());
            bytes.extend(error.to_string().bytes().take(1_000));
            wire::send_with_descriptor(reply.as_raw_fd(), &bytes, None)
        }
    };
}

/// Reads an answer. The reply socket has one, or was closed.
pub fn read_answer(socket: RawFd) -> io::Result<std::net::TcpStream> {
    let mut bytes = [0; 1_024];
    let mut descriptors = std::collections::VecDeque::new();
    let received = wire::receive_with_descriptors(socket, &mut bytes, &mut descriptors)?;
    match (received, descriptors.pop_front()) {
        (1.., Some(stream)) if bytes[0] == 0 => {
            use std::os::fd::IntoRawFd;
            // SAFETY: the descriptor was just received and has no other owner.
            Ok(unsafe { std::net::TcpStream::from_raw_fd(stream.into_raw_fd()) })
        }
        (5.., _) => {
            let code = i32::from_le_bytes(bytes[1..5].try_into().expect("four bytes"));
            Err(if code == 0 {
                io::Error::other(String::from_utf8_lossy(&bytes[5..received]).into_owned())
            } else {
                io::Error::from_raw_os_error(code)
            })
        }
        _ => Err(io::Error::other("the sandbox's caller did not answer")),
    }
}

/// Locks a mutex whether or not a thread panicked while it held it.
pub(super) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
#[path = "supervisor_tests.rs"]
mod tests;
