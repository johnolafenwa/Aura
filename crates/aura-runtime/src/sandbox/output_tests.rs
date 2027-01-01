use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;

use super::*;

fn pipe() -> (UnixStream, OwnedFd) {
    let (writer, reader) = UnixStream::pair().unwrap();
    (writer, reader.into())
}

#[test]
fn both_streams_are_carried_to_the_end() {
    let (mut out, out_pipe) = pipe();
    let (mut error, error_pipe) = pipe();
    let (mut seen_out, out_target) = UnixStream::pair().unwrap();
    let (mut seen_error, error_target) = UnixStream::pair().unwrap();
    // A stream of the caller may be one that does not wait.
    out_target.set_nonblocking(true).unwrap();
    let targets = [out_target.into_raw_fd(), error_target.into_raw_fd()];
    let output = Output::start([Some((out_pipe, targets[0])), Some((error_pipe, targets[1]))]);
    let output = output.unwrap();
    let bytes = vec![b'a'; 1 << 20];
    let len = bytes.len();
    let reader = std::thread::spawn(move || {
        let mut seen = vec![0; len];
        seen_out.read_exact(&mut seen).unwrap();
        seen
    });
    out.write_all(&bytes).unwrap();
    error.write_all(b"careful").unwrap();
    // `out` stays open, as another program might hold it.
    drop(error);
    drop(output);
    assert_eq!(reader.join().unwrap(), bytes);
    let mut seen = [0; 7];
    seen_error.read_exact(&mut seen).unwrap();
    assert_eq!(&seen, b"careful");
}

#[test]
fn a_stream_that_fails_closes_its_pipe() {
    let (mut out, pipe) = pipe();
    let full = File::open("/dev/null").unwrap().into_raw_fd();
    let output = Output::start([Some((pipe, full)), None]).unwrap();
    out.write_all(b"lost").unwrap();
    let mut rest = Vec::new();
    // The end of the other side, or an error for the bytes it never read.
    let _ = out.read_to_end(&mut rest);
    assert!(rest.is_empty());
    drop(output);
}
