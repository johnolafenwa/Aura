//! What a sandboxed process prints, carried to the caller's own output.
//!
//! The process gets pipes, not the caller's streams. With those it could
//! read what is typed at a terminal, or empty the file the output goes to.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::Child;
use std::thread::JoinHandle;

use super::wire;

/// How much is carried at a time.
const PART: usize = 64 << 10;

/// Dropped once the process has ended, it waits until all that the process
/// printed is written.
pub struct Output {
    ended: Option<OwnedFd>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    /// Carries what `child` prints to the streams of this process.
    pub fn carry(child: &mut Child) -> io::Result<Self> {
        let out = child.stdout.take().map(|pipe| (pipe.into(), 1));
        let error = child.stderr.take().map(|pipe| (pipe.into(), 2));
        Self::start([out, error])
    }

    fn start(streams: [Option<(OwnedFd, RawFd)>; 2]) -> io::Result<Self> {
        for (pipe, _) in streams.iter().flatten() {
            super::supervisor::set_nonblocking(pipe)?;
        }
        let (ended, end) = wire::socket_pair()?;
        let thread = std::thread::Builder::new()
            .name("aura-sandbox-output".to_string())
            .stack_size(PART + (64 << 10))
            .spawn(move || carry(streams, &end))?;
        Ok(Self {
            ended: Some(ended),
            thread: Some(thread),
        })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.ended = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Runs until both pipes are closed, or `end` is and the pipes are empty:
/// another program the caller starts meanwhile can hold a pipe open.
fn carry(mut streams: [Option<(OwnedFd, RawFd)>; 2], end: &OwnedFd) {
    let mut part = [0u8; PART];
    while streams.iter().any(Option::is_some) {
        let entry = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // The system skips an entry of -1.
        let of = |stream: &Option<(OwnedFd, RawFd)>| {
            entry(stream.as_ref().map_or(-1, |(pipe, _)| pipe.as_raw_fd()))
        };
        let mut entries = [of(&streams[0]), of(&streams[1]), entry(end.as_raw_fd())];
        // SAFETY: `entries` holds three.
        unsafe { libc::poll(entries.as_mut_ptr(), 3, -1) };
        let ended = entries[2].revents != 0;
        for stream in &mut streams {
            while let Some((pipe, target)) = stream {
                // SAFETY: `part` has room for what is read.
                let read =
                    unsafe { libc::read(pipe.as_raw_fd(), part.as_mut_ptr().cast(), part.len()) };
                match usize::try_from(read) {
                    // Closing the pipe tells the process, as the stream
                    // itself would.
                    Ok(read) if read == 0 || write_all(*target, &part[..read]).is_err() => {
                        *stream = None;
                    }
                    Ok(_) if ended => {}
                    Ok(_) => break,
                    Err(_) => match io::Error::last_os_error().kind() {
                        io::ErrorKind::Interrupted => {}
                        io::ErrorKind::WouldBlock => break,
                        _ => *stream = None,
                    },
                }
            }
        }
        if ended {
            return;
        }
    }
}

fn write_all(target: RawFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        // SAFETY: writes the bytes given.
        let written = unsafe { libc::write(target, bytes.as_ptr().cast(), bytes.len()) };
        match usize::try_from(written) {
            Ok(written) => bytes = &bytes[written..],
            Err(_) => match io::Error::last_os_error() {
                error if error.kind() == io::ErrorKind::Interrupted => {}
                error if error.kind() == io::ErrorKind::WouldBlock => {
                    let mut entry = libc::pollfd {
                        fd: target,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    // SAFETY: names one entry.
                    unsafe { libc::poll(&mut entry, 1, -1) };
                }
                error => return Err(error),
            },
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
