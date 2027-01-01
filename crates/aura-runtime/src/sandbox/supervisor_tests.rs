use super::super::limits::NetRule;
use super::*;

fn message(tag: u8, payload: &[u8]) -> Message {
    Message {
        tag,
        payload: payload.to_vec(),
        descriptor: None,
    }
}

fn watch(limits: &Limits, running: bool) -> Watch<'_> {
    Watch {
        limits,
        channel: wire::socket_pair().unwrap().0,
        reader: Reader::default(),
        begun: Instant::now(),
        running: running.then(|| Running {
            since: Instant::now(),
            usage: system::Usage::default(),
        }),
        connecting: Arc::new(AtomicUsize::new(0)),
        over: Arc::new(AtomicBool::new(false)),
    }
}

fn request(address: &str) -> Vec<u8> {
    serde_json::to_vec(&wire::ConnectRequest {
        address: address.to_string(),
        timeout_ms: None,
    })
    .unwrap()
}

fn process() -> Process {
    Process(
        Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
        #[cfg(target_os = "macos")]
        Arc::new(wire::socket_pair().unwrap().0),
    )
}

#[test]
fn each_way_a_process_ends_has_its_own_error() {
    let limited = Limits {
        memory: Some(1 << 20),
        cpu: Some(1),
        ..Limits::default()
    };
    let none = Limits::default();
    let explain = |limits, status| watch(limits, true).explain(ExitStatus::from_raw(status));
    let refused = OUT_OF_MEMORY_STATUS << 8;
    assert_eq!(explain(&limited, refused), Failure::OutOfMemory);
    assert_eq!(
        explain(&none, refused),
        Failure::Exited(i64::from(OUT_OF_MEMORY_STATUS))
    );
    assert_eq!(explain(&none, 3 << 8), Failure::Exited(3));
    assert_eq!(explain(&limited, libc::SIGXCPU), Failure::OutOfCpu);
    assert_eq!(
        explain(&none, libc::SIGXCPU),
        Failure::Crashed(i64::from(libc::SIGXCPU))
    );
    assert_eq!(explain(&none, libc::SIGSEGV), Failure::Crashed(11));
}

#[test]
fn a_message_counts_only_when_it_is_due() {
    let limits = Limits::default();
    let process = process();
    let receive = |running, tag, payload: &[u8]| {
        watch(&limits, running)
            .receive(message(tag, payload), &process)
            .expect("the message ends the call")
    };
    let bad = Err(Failure::Failed(
        "the sandbox process sent a bad message".to_string(),
    ));
    for (running, tag, payload) in [
        (false, wire::RESULT, &b""[..]),
        (false, wire::STATUS, &[0; 4]),
        (false, wire::UNSUPPORTED, b"{"),
        (true, wire::UNSUPPORTED, b"{}"),
        (true, wire::READY, b""),
        (true, wire::STATUS, &[0; 3]),
        (true, wire::TRAP, b"{"),
        (true, 99, b""),
    ] {
        assert_eq!(receive(running, tag, payload), bad, "{running} {tag}");
    }
    assert_eq!(
        receive(true, wire::STATUS, &[7, 0, 0, 0]),
        Ok(Reply::Status(7))
    );
    assert_eq!(
        receive(false, wire::FAILED, b"no library"),
        Err(Failure::Failed("no library".to_string()))
    );
    let refused = serde_json::to_vec(&wire::Unsupported {
        limit: "read".to_string(),
        reason: "old system".to_string(),
    });
    assert_eq!(
        receive(false, wire::UNSUPPORTED, &refused.unwrap()),
        Err(Failure::unsupported("read", "old system"))
    );
}

#[test]
fn a_connection_request_that_makes_no_sense_ends_the_call() {
    let limits = Limits {
        net: vec![NetRule::parse("*").unwrap()],
        ..Limits::default()
    };
    let mut watch = watch(&limits, true);
    assert!(!watch.connect(message(wire::CONNECT, b"{}")));
    let (_, theirs) = wire::socket_pair().unwrap();
    let bad = Message {
        descriptor: Some(theirs),
        ..message(wire::CONNECT, b"{")
    };
    assert!(matches!(
        watch.receive(bad, &process()),
        Some(Err(Failure::Failed(_)))
    ));

    // One process gets only so many attempts at a time.
    watch.connecting.store(MAX_CONNECTING, Ordering::SeqCst);
    let (ours, theirs) = wire::socket_pair().unwrap();
    assert!(watch.connect(Message {
        descriptor: Some(theirs),
        ..message(wire::CONNECT, &request("127.0.0.1:1"))
    }));
    let error = read_answer(ours.as_raw_fd()).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EMFILE));
    assert_eq!(watch.connecting.load(Ordering::SeqCst), MAX_CONNECTING);
}

#[test]
fn a_full_answer_socket_does_not_hold_the_caller() {
    let limits = Limits::default();
    let watch = watch(&limits, true);
    let (_ours, theirs) = wire::socket_pair().unwrap();
    set_nonblocking(&theirs).unwrap();
    while wire::send_with_descriptor(theirs.as_raw_fd(), &[0; 4096], None, 0).is_ok() {}
    // The process can always make its socket one that waits.
    // SAFETY: changes the flags of the test's own socket.
    unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_SETFL, 0) };
    for connecting in [0, MAX_CONNECTING] {
        watch.connecting.store(connecting, Ordering::SeqCst);
        let asked = Instant::now();
        assert!(watch.connect(Message {
            descriptor: Some(theirs.try_clone().unwrap()),
            ..message(wire::CONNECT, &request("127.0.0.1:1"))
        }));
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn an_error_with_no_number_crosses_as_text() {
    let (ours, theirs) = wire::socket_pair().unwrap();
    answer(&theirs, Err(io::Error::other("the name has no address")));
    let error = read_answer(ours.as_raw_fd()).unwrap_err();
    assert_eq!(error.to_string(), "the name has no address");
}

#[test]
fn an_attempt_to_connect_ends_with_its_call() {
    // Nothing answers at an address kept for examples.
    let nowhere = Address::parse("192.0.2.1:9").unwrap();
    let begun = Instant::now();
    let over = AtomicBool::new(false);
    assert!(connect(&nowhere, Duration::from_millis(100), &over).is_err());
    over.store(true, Ordering::SeqCst);
    assert!(connect(&nowhere, Duration::from_secs(60), &over).is_err());
    assert!(begun.elapsed() < Duration::from_secs(20));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let here = Address::parse(&format!("127.0.0.1:{port}")).unwrap();
    over.store(false, Ordering::SeqCst);
    let stream = connect(&here, Duration::from_secs(20), &over).unwrap();
    assert_eq!(stream.peer_addr().unwrap().port(), port);
    drop(listener);
    let refused = connect(&here, Duration::from_secs(20), &over).unwrap_err();
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn a_stop_waits_for_the_end_of_the_call() {
    let stop = Arc::new(Stop::new().unwrap());
    let call = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            wait_for(stop.wake.as_raw_fd(), 0, &stop, Duration::from_secs(20));
            assert!(stop.asked());
            stop.finish();
        })
    };
    let begun = Instant::now();
    stop.ask();
    stop.wait();
    assert!(begun.elapsed() < Duration::from_secs(5));
    call.join().unwrap();
}

#[test]
fn a_process_that_does_not_start_is_given_up() {
    let limits = Limits::default();
    let mut watch = watch(&limits, false);
    let mut process = process();
    let stop = Stop::new().unwrap();
    assert_eq!(watch.check(&process, &stop), Ok(LONGEST_WAIT));
    watch.begun = Instant::now().checked_sub(STARTUP_LIMIT * 2).unwrap();
    assert!(matches!(
        watch.check(&process, &stop),
        Err(Failure::Failed(_))
    ));
    // It is still there when its limits stop it.
    assert!(matches!(
        watch.ended(&mut process, &stop),
        Failure::Failed(_)
    ));
    watch.begun = Instant::now();
    process.0.stdin = None;
    let Failure::Failed(reason) = watch.ended(&mut process, &stop) else {
        panic!("the process never ran the function");
    };
    assert!(reason.contains("did not start"), "{reason}");
    stop.ask();
    assert_eq!(watch.check(&process, &stop), Err(Failure::Cancelled));
}
