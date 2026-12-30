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
    }
}

fn process() -> Process {
    Process(
        Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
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
fn a_connection_request_that_makes_no_sense_is_dropped() {
    let limits = Limits {
        net: vec![NetRule::parse("*").unwrap()],
        ..Limits::default()
    };
    let watch = watch(&limits, true);
    watch.connect(message(wire::CONNECT, b"{}"));
    let (ours, theirs) = wire::socket_pair().unwrap();
    watch.connect(Message {
        descriptor: Some(theirs),
        ..message(wire::CONNECT, b"{")
    });
    assert!(read_answer(ours.as_raw_fd()).is_err());

    // One process gets only so many attempts at a time.
    watch.connecting.store(MAX_CONNECTING, Ordering::SeqCst);
    let (ours, theirs) = wire::socket_pair().unwrap();
    let request = serde_json::to_vec(&wire::ConnectRequest {
        address: "127.0.0.1:1".to_string(),
        timeout_ms: None,
    });
    watch.connect(Message {
        descriptor: Some(theirs),
        ..message(wire::CONNECT, &request.unwrap())
    });
    let error = read_answer(ours.as_raw_fd()).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EMFILE));
}

#[test]
fn an_error_with_no_number_crosses_as_text() {
    let (ours, theirs) = wire::socket_pair().unwrap();
    answer(&theirs, Err(io::Error::other("the name has no address")));
    let error = read_answer(ours.as_raw_fd()).unwrap_err();
    assert_eq!(error.to_string(), "the name has no address");
    let late = connect("127.0.0.1:1", Duration::ZERO).unwrap_err();
    assert_eq!(late.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn a_process_that_does_not_start_is_given_up() {
    let limits = Limits::default();
    let mut watch = watch(&limits, false);
    let mut process = process();
    assert_eq!(watch.check_limits(&process), Ok(LONGEST_WAIT));
    watch.begun = Instant::now().checked_sub(STARTUP_LIMIT * 2).unwrap();
    assert!(matches!(
        watch.check_limits(&process),
        Err(Failure::Failed(_))
    ));
    process.0.stdin = None;
    let Failure::Failed(reason) = watch.ended(&mut process) else {
        panic!("the process never ran the function");
    };
    assert!(reason.contains("did not start"), "{reason}");
}
