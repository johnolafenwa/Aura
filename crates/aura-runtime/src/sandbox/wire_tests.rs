use std::io::{Read, Write};
use std::os::fd::AsFd;

use super::*;

#[test]
fn messages_arrive_whole_and_in_order() {
    let (left, right) = socket_pair().unwrap();
    let large = vec![7; 300_000];
    let sender = std::thread::spawn(move || {
        send(left.as_fd(), READY, &[], None).unwrap();
        send(left.as_fd(), RESULT, &[b"head", &large], None).unwrap();
    });
    let mut reader = Reader::default();
    let mut messages = Vec::new();
    while reader.fill(right.as_fd()).unwrap() != Progress::End {
        while let Some(message) = reader.take(most_bytes).unwrap() {
            messages.push(message);
        }
    }
    sender.join().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!((messages[0].tag, messages[0].payload.len()), (READY, 0));
    assert_eq!(messages[1].tag, RESULT);
    assert_eq!(&messages[1].payload[..5], b"head\x07");
    assert_eq!(messages[1].payload.len(), 300_004);
}

#[test]
fn a_descriptor_crosses_with_its_message() {
    let (left, right) = socket_pair().unwrap();
    let (kept, passed) = socket_pair().unwrap();
    send(left.as_fd(), CONNECT, &[b"x"], Some(passed.as_fd())).unwrap();
    drop(passed);
    let mut reader = Reader::default();
    assert_eq!(reader.fill(right.as_fd()).unwrap(), Progress::Read);
    let message = loop {
        if let Some(message) = reader.take(most_bytes).unwrap() {
            break message;
        }
        reader.fill(right.as_fd()).unwrap();
    };
    let mut passed = std::os::unix::net::UnixStream::from(message.descriptor.unwrap());
    passed.write_all(b"hello").unwrap();
    drop(passed);
    let mut text = String::new();
    std::os::unix::net::UnixStream::from(kept)
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello");
}

#[test]
fn a_message_over_the_limit_is_refused_before_it_is_read() {
    let (left, right) = socket_pair().unwrap();
    for (tag, len) in [
        (RESULT, u64::MAX),
        (RESULT, MAX_RESULT as u64 + 1),
        (READY, 1),
        (STATUS, 5),
        (CONNECT, 8 << 10),
        (99, 1),
    ] {
        let mut header = vec![tag];
        header.extend_from_slice(&len.to_le_bytes());
        send_with_descriptor(left.as_raw_fd(), &header, None, 0).unwrap();
        let mut reader = Reader::default();
        reader.fill(right.as_fd()).unwrap();
        assert_eq!(
            reader.take(most_bytes).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn a_full_socket_waits_or_gives_up() {
    let (left, right) = socket_pair().unwrap();
    std::os::unix::net::UnixStream::from(left.try_clone().unwrap())
        .set_nonblocking(true)
        .unwrap();
    let large = vec![0; 4 << 20];
    let error = send(left.as_fd(), RESULT, &[&large], None).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    drop(right);

    let (left, right) = socket_pair().unwrap();
    std::os::unix::net::UnixStream::from(left.try_clone().unwrap())
        .set_nonblocking(true)
        .unwrap();
    let reader = std::cell::RefCell::new(Reader::default());
    let wait = || reader.borrow_mut().fill(right.as_fd()).map(drop);
    send_with(left.as_fd(), RESULT, &[&large], None, &wait).unwrap();
    let mut reader = reader.into_inner();
    let message = loop {
        if let Some(message) = reader.take(most_bytes).unwrap() {
            break message;
        }
        reader.fill(right.as_fd()).unwrap();
    };
    assert_eq!(message.payload, large);
}

#[test]
fn unclaimed_descriptors_are_bounded() {
    let (left, right) = socket_pair().unwrap();
    let mut reader = Reader::default();
    let outcome = (0..=MAX_WAITING_DESCRIPTORS).try_for_each(|_| {
        send(left.as_fd(), READY, &[], Some(left.as_fd())).unwrap();
        reader.fill(right.as_fd()).map(drop)
    });
    assert!(outcome.is_err());
}
