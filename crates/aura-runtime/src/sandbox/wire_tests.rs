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
        while let Some(message) = reader.take(MAX_MESSAGE).unwrap() {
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
        if let Some(message) = reader.take(10).unwrap() {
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
    let mut header = vec![RESULT];
    header.extend_from_slice(&u64::MAX.to_le_bytes());
    send_with_descriptor(left.as_raw_fd(), &header, None).unwrap();
    let mut reader = Reader::default();
    reader.fill(right.as_fd()).unwrap();
    assert_eq!(
        reader.take(MAX_MESSAGE).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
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
