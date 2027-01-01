//! The messages between a caller and its sandboxed process.
//!
//! They cross a Unix socket pair: a tag, a length, and that many bytes. A
//! message can carry one file descriptor.

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};

use serde::{Deserialize, Serialize};

use super::codec::CallTypes;
use super::limits::Limits;

/// From the caller, once: what to run and under which limits.
pub const START: u8 = 1;
/// The process is locked down and the function starts now.
pub const READY: u8 = 2;
/// The system cannot enforce a limit, so nothing ran.
pub const UNSUPPORTED: u8 = 3;
/// Something else stopped the process before the function started.
pub const FAILED: u8 = 4;
/// Asks the caller for a connection. Carries the socket the answer goes to.
pub const CONNECT: u8 = 5;
/// The function's value.
pub const RESULT: u8 = 6;
pub const TRAP: u8 = 7;
/// The status of a program's `main`.
pub const STATUS: u8 = 8;

const HEADER: usize = 9;

/// The most bytes of a function's value the caller reads. The process may be
/// under the control of what it runs, and the caller holds the bytes in
/// memory.
pub const MAX_RESULT: usize = 64 << 20;

/// The most bytes of each kind of message the caller reads.
pub fn most_bytes(tag: u8) -> usize {
    match tag {
        STATUS => 4,
        CONNECT => 4 << 10,
        UNSUPPORTED | FAILED => 64 << 10,
        TRAP => 1 << 20,
        RESULT => MAX_RESULT,
        _ => 0,
    }
}

/// The most descriptors that wait for the message they came with.
const MAX_WAITING_DESCRIPTORS: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Start {
    pub target: Target,
    pub limits: Limits,
}

/// What the new process runs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Target {
    /// A function of a built program, by the distance of its entry from a
    /// function of the runtime, with the first bytes of its code: they show
    /// that both processes run the same program.
    Native {
        offset: i64,
        code: Vec<u8>,
        types: CallTypes,
    },
    /// A function of an interpreted program. The program follows the
    /// arguments, which take this many bytes.
    Interpreted {
        function: String,
        types: CallTypes,
        arguments_len: usize,
    },
    /// A program's `main`, with the caller's standard input.
    Program,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Unsupported {
    pub limit: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectRequest {
    pub address: String,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug)]
pub struct Message {
    pub tag: u8,
    pub payload: Vec<u8>,
    pub descriptor: Option<OwnedFd>,
}

/// A connected pair of sockets that no other program inherits.
pub fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let (left, right) = std::os::unix::net::UnixStream::pair()?;
    Ok((left.into(), right.into()))
}

/// Sends one message, waiting while the socket is full.
pub fn send(
    socket: BorrowedFd<'_>,
    tag: u8,
    payload: &[&[u8]],
    descriptor: Option<BorrowedFd<'_>>,
) -> io::Result<()> {
    let full = || Err(io::ErrorKind::WouldBlock.into());
    send_with(socket, tag, payload, descriptor, &full)
}

/// Sends one message. When the socket does not wait, `wait` runs each time
/// it is full.
pub fn send_with(
    socket: BorrowedFd<'_>,
    tag: u8,
    payload: &[&[u8]],
    descriptor: Option<BorrowedFd<'_>>,
    wait: &dyn Fn() -> io::Result<()>,
) -> io::Result<()> {
    let len = payload.iter().map(|part| part.len() as u64).sum::<u64>();
    let mut header = [0; HEADER];
    header[0] = tag;
    header[1..].copy_from_slice(&len.to_le_bytes());
    // The descriptor goes with the first byte the system takes.
    let mut descriptor = descriptor;
    for mut part in std::iter::once(&header[..]).chain(payload.iter().copied()) {
        while !part.is_empty() {
            match send_with_descriptor(socket.as_raw_fd(), part, descriptor, 0) {
                Ok(sent) => {
                    descriptor = None;
                    part = &part[sent..];
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => wait()?,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Room for one descriptor's control message, aligned as the system asks.
#[repr(C, align(8))]
struct ControlBuffer([u8; 64]);

/// Sends some of `bytes`, never raising `SIGPIPE`. `flags` can say not to
/// wait, whatever the socket is set to.
pub fn send_with_descriptor(
    socket: RawFd,
    bytes: &[u8],
    descriptor: Option<BorrowedFd<'_>>,
    flags: libc::c_int,
) -> io::Result<usize> {
    let mut part = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    let mut control = ControlBuffer([0; 64]);
    // SAFETY: every field of `msghdr` may be zero, and each pointer set below
    // names a buffer that outlives the call.
    let sent = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut part;
        message.msg_iovlen = 1;
        if let Some(descriptor) = descriptor {
            let size = std::mem::size_of::<RawFd>() as u32;
            message.msg_control = control.0.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(size) as _;
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size) as _;
            libc::CMSG_DATA(header)
                .cast::<RawFd>()
                .write_unaligned(descriptor.as_raw_fd());
        }
        loop {
            let sent = libc::sendmsg(socket, &message, flags | send_flags());
            if sent >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break sent;
            }
        }
    };
    usize::try_from(sent).map_err(|_| io::Error::last_os_error())
}

/// macOS has no flag for it: the runtime ignores `SIGPIPE` there already, as
/// every Rust program does.
fn send_flags() -> libc::c_int {
    #[cfg(target_os = "linux")]
    return libc::MSG_NOSIGNAL;
    #[cfg(not(target_os = "linux"))]
    0
}

/// Reads up to `buffer.len()` bytes and the descriptors that came with them.
/// Zero bytes is the end.
pub fn receive_with_descriptors(
    socket: RawFd,
    buffer: &mut [u8],
    descriptors: &mut VecDeque<OwnedFd>,
) -> io::Result<usize> {
    let mut part = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut control = ControlBuffer([0; 64]);
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = 0;
    // SAFETY: as in `send_with_descriptor`. The system wrote each control
    // message it left in the buffer, and hands over the descriptors in it.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut part;
        message.msg_iovlen = 1;
        message.msg_control = control.0.as_mut_ptr().cast();
        message.msg_controllen = control.0.len() as _;
        let received = libc::recvmsg(socket, &mut message, flags);
        let received = usize::try_from(received).map_err(|_| io::Error::last_os_error())?;
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header);
                let bytes = (*header).cmsg_len as usize - (data as usize - header as usize);
                for index in 0..bytes / std::mem::size_of::<RawFd>() {
                    let raw = data.cast::<RawFd>().add(index).read_unaligned();
                    let descriptor = OwnedFd::from_raw_fd(raw);
                    #[cfg(not(target_os = "linux"))]
                    libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC);
                    descriptors.push_back(descriptor);
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
        if message.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(io::Error::other("too many descriptors in one message"));
        }
        Ok(received)
    }
}

/// Puts messages together from the bytes that have arrived.
#[derive(Default)]
pub struct Reader {
    bytes: Vec<u8>,
    /// How many of the bytes `take` has given out.
    taken: usize,
    descriptors: VecDeque<OwnedFd>,
}

/// What one read found.
#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Read,
    Nothing,
    End,
}

impl Reader {
    /// Reads what has arrived, without waiting when the socket does not.
    pub fn fill(&mut self, socket: BorrowedFd<'_>) -> io::Result<Progress> {
        self.bytes.drain(..std::mem::take(&mut self.taken));
        let mut chunk = [0; 64 << 10];
        match receive_with_descriptors(socket.as_raw_fd(), &mut chunk, &mut self.descriptors) {
            Ok(0) => Ok(Progress::End),
            Ok(received) => {
                self.bytes.extend_from_slice(&chunk[..received]);
                if self.descriptors.len() > MAX_WAITING_DESCRIPTORS {
                    return Err(io::Error::other("too many descriptors"));
                }
                Ok(Progress::Read)
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(Progress::Nothing)
            }
            // The other side closed with bytes of ours unread.
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => Ok(Progress::End),
            Err(error) => Err(error),
        }
    }

    /// The next whole message. One longer than `most` allows for its tag is
    /// refused as soon as its header is there.
    pub fn take(&mut self, most: impl Fn(u8) -> usize) -> io::Result<Option<Message>> {
        let waiting = &self.bytes[self.taken..];
        let Some((header, rest)) = waiting.split_first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let tag = header[0];
        let len = u64::from_le_bytes(header[1..].try_into().expect("eight bytes"));
        let len = usize::try_from(len)
            .ok()
            .filter(|len| *len <= most(tag))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a message is too large"))?;
        let Some(payload) = rest.get(..len) else {
            return Ok(None);
        };
        let payload = payload.to_vec();
        self.taken += HEADER + len;
        // Only this message carries a descriptor.
        let descriptor = (tag == CONNECT)
            .then(|| self.descriptors.pop_front())
            .flatten();
        Ok(Some(Message {
            tag,
            payload,
            descriptor,
        }))
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
