//! The caller's side of a sandboxed call: it starts the process, watches it
//! from outside, makes the connections it asks for, and ends it.

use std::io;
use std::net::TcpStream;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::limits::{attempt, Address, Failure, Limits, Trap};
use super::output::Output;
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

/// The most connections one call opens at a time, the most that every call
/// of the program does, and the longest one takes.
const MAX_CONNECTING: usize = 64;
const MAX_CONNECTING_EVERYWHERE: usize = 256;
const CONNECT_LIMIT: Duration = Duration::from_secs(75);

/// The variables by which the loader finds the libraries of a program. They
/// are gone when the function runs, unless the call grants them.
pub(super) const LIBRARY_PATHS: [&str; 3] = [
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
];

/// A program other than this one to start as the sandbox.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub executable: Option<PathBuf>,
    pub arguments: Vec<String>,
}

/// Ends a call from another thread, and waits until its process is gone.
pub struct Stop {
    asked: AtomicBool,
    /// Has something to read once `asked` is set, which wakes the caller's
    /// side of the call.
    wake: OwnedFd,
    waker: OwnedFd,
    finished: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    pub fn new() -> io::Result<Self> {
        let (wake, waker) = wire::socket_pair()?;
        // `ask` can come many times, and never waits.
        set_nonblocking(&waker)?;
        Ok(Self {
            asked: AtomicBool::new(false),
            wake,
            waker,
            finished: Mutex::new(false),
            changed: Condvar::new(),
        })
    }

    pub fn ask(&self) {
        self.asked.store(true, Ordering::SeqCst);
        let _ = wire::send_with_descriptor(self.waker.as_raw_fd(), &[0], None, 0);
    }

    fn asked(&self) -> bool {
        self.asked.load(Ordering::SeqCst)
    }

    /// Says that the call is over, whether or not it ever started.
    pub fn finish(&self) {
        *lock(&self.finished) = true;
        self.changed.notify_all();
    }

    /// Waits until the call is over: its process can then change nothing
    /// more. The system ends a process at once, so the limit is for a system
    /// that does not.
    pub fn wait(&self) {
        let limit = Duration::from_secs(5);
        let _ = self
            .changed
            .wait_timeout_while(lock(&self.finished), limit, |finished| !*finished);
    }
}

/// Runs `start` in a process of its own. `body` follows it on the wire. Ends
/// the process when `stop` asks for it.
pub fn run(start: &Start, body: &[&[u8]], launch: &Launch, stop: &Stop) -> Result<Reply, Failure> {
    system::check(&start.limits)?;
    let (channel, theirs) = attempt("be reached", wire::socket_pair())?;
    attempt("be reached", set_nonblocking(&channel))?;
    let begun = Instant::now();
    let _input = matches!(start.target, Target::Program).then(SharedInput::keep);
    // Ends after the process, whose last words it still carries.
    let _output;
    let mut process = attempt("start", spawn(start, launch, theirs))?;
    _output = attempt("be heard", Output::carry(&mut process.0))?;
    let header = serde_json::to_vec(start).expect("a start message is plain data");
    let header_len = (header.len() as u64).to_le_bytes();
    let mut parts: Vec<&[u8]> = vec![&header_len, &header];
    parts.extend_from_slice(body);
    let wait = || {
        if stop.asked() || begun.elapsed() > STARTUP_LIMIT {
            return Err(io::ErrorKind::TimedOut.into());
        }
        wait_for(channel.as_raw_fd(), libc::POLLOUT, stop, LONGEST_WAIT);
        Ok(())
    };
    // A process that ended early cannot read this. How it ended says more
    // than the error here, and so does what stopped the wait.
    let _ = wire::send_with(channel.as_fd(), wire::START, &parts, None, &wait);
    Watch {
        limits: &start.limits,
        channel,
        reader: Reader::default(),
        begun,
        running: None,
        connecting: Arc::new(AtomicUsize::new(0)),
        over: Arc::new(AtomicBool::new(false)),
    }
    .run(&mut process, stop)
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
struct Process(Child, #[cfg(target_os = "macos")] Arc<OwnedFd>);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        #[cfg(target_os = "macos")]
        super::guard::end(&self.1, self.0.id());
    }
}

/// Whether standard input waits when it is empty. A whole program shares it
/// with the caller, and can change that for both, so the caller puts it back
/// when the last such program ends.
struct SharedInput;

/// How many programs run, and the flags of the input before the first.
static INPUT: Mutex<(usize, libc::c_int)> = Mutex::new((0, -1));

impl SharedInput {
    fn keep() -> Self {
        let mut input = lock(&INPUT);
        if input.0 == 0 {
            // SAFETY: asks for flags, which gives -1 for a closed stream.
            input.1 = unsafe { libc::fcntl(0, libc::F_GETFL) };
        }
        input.0 += 1;
        Self
    }
}

impl Drop for SharedInput {
    fn drop(&mut self) {
        let mut input = lock(&INPUT);
        input.0 -= 1;
        if input.0 == 0 && input.1 >= 0 {
            // SAFETY: a plain system call on a stream of this process.
            unsafe { libc::fcntl(0, libc::F_SETFL, input.1) };
        }
    }
}

fn spawn(start: &Start, launch: &Launch, channel: OwnedFd) -> io::Result<Process> {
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
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.env_clear();
    #[cfg(coverage)]
    let own = [super::coverage::FILE_VARIABLE];
    #[cfg(not(coverage))]
    let own: [&str; 0] = [];
    for name in LIBRARY_PATHS
        .into_iter()
        .chain(own)
        .chain(start.limits.env.iter().map(String::as_str))
    {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let descriptor = channel.as_raw_fd();
    command.env(CHANNEL_VARIABLE, descriptor.to_string());
    let caller = std::process::id();
    #[cfg(target_os = "macos")]
    let guard = super::guard::socket()?;
    #[cfg(target_os = "macos")]
    let guard_socket = guard.as_raw_fd();
    // SAFETY: the closure only makes system calls, which are allowed between
    // a fork and an exec.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "macos")]
            super::guard::begin(guard_socket)?;
            prepare_child(descriptor, program, caller)
        });
    }
    Ok(Process(
        command.spawn()?,
        #[cfg(target_os = "macos")]
        guard,
    ))
}

/// Runs in the new process before it becomes the program.
fn prepare_child(channel: RawFd, program: bool, caller: u32) -> io::Result<()> {
    // SAFETY: plain system calls on this process.
    unsafe {
        #[cfg(target_os = "linux")]
        {
            // A library of the caller may have opened files that programs
            // inherit. Linux before 5.11 cannot do this in one call, and the
            // new process then closes them once it runs.
            libc::syscall(
                libc::SYS_close_range,
                3,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            );
            // A program with rights of its own would also lose the signal
            // set below.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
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
        }
        // The caller may have ended before this process was tied to it.
        if libc::getppid() as u32 != caller {
            libc::_exit(1);
        }
    }
    Ok(())
}

pub(super) fn set_nonblocking(socket: &OwnedFd) -> io::Result<()> {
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

/// Waits until `socket` is ready, the call has to stop, or `wait` has passed.
fn wait_for(socket: RawFd, events: libc::c_short, stop: &Stop, wait: Duration) {
    let entry = |fd, events| libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let mut entries = [
        entry(socket, events),
        entry(stop.wake.as_raw_fd(), libc::POLLIN),
    ];
    // Rounded up, so that a wait shorter than a millisecond is not none.
    let milliseconds = wait.as_micros().div_ceil(1000).min(60_000) as libc::c_int;
    // SAFETY: `entries` holds two.
    unsafe {
        libc::poll(entries.as_mut_ptr(), 2, milliseconds);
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
    /// Set when the call ends, for the threads that still connect for it.
    over: Arc<AtomicBool>,
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
    }
}

impl Watch<'_> {
    fn run(&mut self, process: &mut Process, stop: &Stop) -> Result<Reply, Failure> {
        loop {
            let progress = attempt("be read", self.reader.fill(self.channel.as_fd()))?;
            while let Some(message) = self.next_message()? {
                if let Some(ended) = self.receive(message, process) {
                    return ended;
                }
            }
            if progress == Progress::End {
                return Err(self.ended(process, stop));
            }
            let wait = self.check(process, stop)?;
            if progress == Progress::Nothing {
                wait_for(self.channel.as_raw_fd(), libc::POLLIN, stop, wait);
            }
        }
    }

    fn next_message(&mut self) -> Result<Option<Message>, Failure> {
        self.reader.take(wire::most_bytes).map_err(|_| {
            Failure::Failed(format!(
                "the sandbox process sent a message that is too large; a result can take {} MiB",
                wire::MAX_RESULT >> 20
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
                    usage: system::usage(&process.0).ok().flatten().unwrap_or_default(),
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
                return (!self.connect(message)).then(|| Err(malformed()));
            }
            wire::RESULT if running => Ok(Reply::Value(message.payload)),
            wire::STATUS if running => match <[u8; 4]>::try_from(message.payload.as_slice()) {
                Ok(status) => Ok(Reply::Status(i32::from_le_bytes(status))),
                Err(_) => Err(malformed()),
            },
            wire::TRAP if running => Err(match serde_json::from_slice::<Trap>(&message.payload) {
                Ok(trap) => Failure::Trapped(trap.bounded()),
                Err(_) => malformed(),
            }),
            _ => Err(malformed()),
        })
    }

    /// Stops a call that is cancelled or past a limit. Returns how long to wait before the next
    /// look.
    fn check(&self, process: &Process, stop: &Stop) -> Result<Duration, Failure> {
        if stop.asked() {
            return Err(Failure::Cancelled);
        }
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
        let Some(usage) = attempt("be watched", system::usage(&process.0))? else {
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

    /// Why a process that closed its socket with no result ended. It may
    /// still run, so its limits hold until it is gone.
    fn ended(&self, process: &mut Process, stop: &Stop) -> Failure {
        let closed = Instant::now();
        let status = loop {
            match process.0.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if closed.elapsed() < EXIT_GRACE => {
                    if let Err(failure) = self.check(process, stop) {
                        return failure;
                    }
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

    /// Answers a request for a connection from a thread of its own. False
    /// when the request makes no sense.
    fn connect(&self, message: Message) -> bool {
        let Some(reply) = message.descriptor else {
            return false;
        };
        let Ok(request) = serde_json::from_slice::<wire::ConnectRequest>(&message.payload) else {
            return false;
        };
        let address = Address::parse(&request.address)
            .filter(|address| self.limits.net.iter().any(|rule| rule.allows(address)));
        let slot = ConnectSlot(self.connecting.clone());
        // The slot gives back both counts.
        let mine = slot.0.fetch_add(1, Ordering::SeqCst);
        let everywhere = CONNECTING.fetch_add(1, Ordering::SeqCst);
        if mine >= MAX_CONNECTING || everywhere >= MAX_CONNECTING_EVERYWHERE {
            // Closing the socket says so.
            return true;
        }
        let mut limit = request
            .timeout_ms
            .map_or(CONNECT_LIMIT, Duration::from_millis)
            .min(CONNECT_LIMIT);
        if let (Some(wall), Some(running)) = (self.limits.wall, &self.running) {
            limit = limit.min(Duration::from_nanos(wall).saturating_sub(running.since.elapsed()));
        }
        let over = self.over.clone();
        let _ = std::thread::Builder::new()
            .name("aura-sandbox-connect".to_string())
            .spawn(move || {
                let _slot = slot;
                let outcome = match address {
                    Some(address) => connect(&address, limit, &over),
                    None => Err(io::Error::from_raw_os_error(libc::EACCES)),
                };
                answer(&reply, outcome);
            });
        true
    }
}

/// The connections every call of the program opens now.
static CONNECTING: AtomicUsize = AtomicUsize::new(0);

struct ConnectSlot(Arc<AtomicUsize>);

impl Drop for ConnectSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        CONNECTING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Connects to the first address of a name that answers, until the call is
/// `over`. Nothing can stop the system's search for a name, so a thread can
/// outlive its call by that long.
fn connect(address: &Address, limit: Duration, over: &AtomicBool) -> io::Result<TcpStream> {
    let begun = Instant::now();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the name has no address");
    for candidate in address.resolve()? {
        match mio::net::TcpStream::connect(candidate)
            .and_then(|stream| connected(stream, begun + limit, over))
        {
            Err(error) if error.kind() != io::ErrorKind::TimedOut => last = error,
            ended => return ended,
        }
    }
    Err(last)
}

/// Waits until `stream` is connected, and makes it one that waits.
fn connected(
    stream: mio::net::TcpStream,
    deadline: Instant,
    over: &AtomicBool,
) -> io::Result<TcpStream> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || over.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut poll = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        let wait = left.min(LONGEST_WAIT).as_millis() as libc::c_int + 1;
        // SAFETY: `poll` names one entry.
        if unsafe { libc::poll(&mut poll, 1, wait) } > 0 {
            if let Some(error) = stream.take_error()? {
                return Err(error);
            }
            // SAFETY: the descriptor has no other owner.
            let stream = unsafe { TcpStream::from_raw_fd(stream.into_raw_fd()) };
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
    }
}

/// One message on the socket the request came with: `0` and the connection,
/// or the number of an error (0 when it has none) and its text. The socket
/// is the process's own and can be full. macOS may then wait even so, which
/// is why a thread of its own answers: it goes on when the process ends.
fn answer(reply: &OwnedFd, outcome: io::Result<TcpStream>) {
    let (reply, flags) = (reply.as_raw_fd(), libc::MSG_DONTWAIT);
    let _ = match outcome {
        Ok(stream) => wire::send_with_descriptor(reply, &[0], Some(stream.as_fd()), flags),
        Err(error) => {
            let mut bytes = vec![1];
            bytes.extend_from_slice(&error.raw_os_error().unwrap_or(0).to_le_bytes());
            bytes.extend(error.to_string().bytes().take(1_000));
            wire::send_with_descriptor(reply, &bytes, None, flags)
        }
    };
}

/// Reads an answer. The reply socket has one, or was closed.
pub fn read_answer(socket: RawFd) -> io::Result<TcpStream> {
    let mut bytes = [0; 1_024];
    let mut descriptors = std::collections::VecDeque::new();
    let received = wire::receive_with_descriptors(socket, &mut bytes, &mut descriptors)?;
    match (received, descriptors.pop_front()) {
        (1.., Some(stream)) if bytes[0] == 0 => {
            // SAFETY: the descriptor was just received and has no other owner.
            Ok(unsafe { TcpStream::from_raw_fd(stream.into_raw_fd()) })
        }
        (5.., _) => {
            let code = i32::from_le_bytes(bytes[1..5].try_into().expect("four bytes"));
            Err(if code == 0 {
                io::Error::other(String::from_utf8_lossy(&bytes[5..received]).into_owned())
            } else {
                io::Error::from_raw_os_error(code)
            })
        }
        // The caller has too many connections to open.
        (0, _) => Err(io::Error::from_raw_os_error(libc::EMFILE)),
        _ => Err(io::Error::other("the sandbox's caller sent a bad answer")),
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
