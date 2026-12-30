//! What a sandboxed process can and cannot do, tried from inside one.
//!
//! The program starts itself again for each case. A case names a function
//! below, which runs under the case's limits and answers with text.

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() {
    cases::main();
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod cases {
    use std::collections::BTreeMap;
    use std::ffi::CString;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use aura_core::diag::Span;
    use aura_core::types::Type;
    use aura_runtime::native_runtime::{
        aura_direct_box_i32, aura_direct_box_integer, aura_direct_sandbox_enter,
        aura_direct_sandbox_run_root, OpaqueValue,
    };
    use aura_runtime::runtime_value::{FunctionValue, TcpStreamValue, TupleValue, Value};
    use aura_runtime::sandbox::codec::CallTypes;
    use aura_runtime::sandbox::limits::{Failure, Limits, NetRule, Trap};
    use aura_runtime::sandbox::supervisor::{run, Launch, Reply};
    use aura_runtime::sandbox::wire::{Start, Target};
    use aura_runtime::sandbox::{child, host};

    const MACOS: bool = cfg!(target_os = "macos");

    pub fn main() {
        aura_direct_sandbox_enter();
        if let Some(child) = child::current() {
            let Target::Interpreted { function, .. } = &child.start.target else {
                // SAFETY: a program's own `main` starts this way.
                unsafe { aura_direct_sandbox_run_root(native_main as *const () as i64) };
                unreachable!("the call ends the process");
            };
            let argument = String::from_utf8(child.body.clone()).unwrap();
            child.begin();
            let answer = inside(function, &argument);
            child.finish_value(answer.as_bytes());
        }
        let only = std::env::args()
            .nth(1)
            .filter(|name| !name.starts_with('-'));
        let mut failed = 0;
        for (name, case) in CASES {
            if only
                .as_ref()
                .is_some_and(|only| !name.contains(only.as_str()))
            {
                continue;
            }
            let begun = Instant::now();
            let passed = std::panic::catch_unwind(case).is_ok();
            let word = if passed { "ok" } else { "FAILED" };
            println!("test {name} ... {word} ({:?})", begun.elapsed());
            failed += usize::from(!passed);
        }
        if failed > 0 {
            println!("{failed} cases failed");
            std::process::exit(1);
        }
    }

    type Case = (&'static str, fn());

    const CASES: &[Case] = &[
        ("a_call_returns_its_value", a_call_returns_its_value),
        ("a_failure_comes_back", a_failure_comes_back),
        ("a_trap_comes_back", a_trap_comes_back),
        ("native_functions_run", native_functions_run),
        (
            "a_native_program_ends_with_its_status",
            a_native_program_ends_with_its_status,
        ),
        ("memory_is_limited", memory_is_limited),
        ("c_memory_is_limited", c_memory_is_limited),
        ("memory_counts_every_thread", memory_counts_every_thread),
        (
            "a_call_within_its_memory_succeeds",
            a_call_within_its_memory_succeeds,
        ),
        ("cpu_time_is_limited", cpu_time_is_limited),
        ("cpu_time_counts_every_thread", cpu_time_counts_every_thread),
        ("wall_time_is_limited", wall_time_is_limited),
        (
            "an_exit_and_a_crash_are_told_apart",
            an_exit_and_a_crash_are_told_apart,
        ),
        ("files_are_held_to_the_call", files_are_held_to_the_call),
        (
            "a_writable_directory_stays_inside_itself",
            a_writable_directory_stays_inside_itself,
        ),
        ("one_file_can_be_allowed", one_file_can_be_allowed),
        (
            "the_caller_stays_private_when_every_file_is_allowed",
            the_caller_stays_private_when_every_file_is_allowed,
        ),
        (
            "other_processes_are_out_of_reach",
            other_processes_are_out_of_reach,
        ),
        ("the_network_is_closed", the_network_is_closed),
        (
            "allowed_connections_go_through_the_caller",
            allowed_connections_go_through_the_caller,
        ),
        ("the_environment_is_cleared", the_environment_is_cleared),
        ("inherited_files_are_closed", inherited_files_are_closed),
        (
            "a_cancelled_call_ends_its_process",
            a_cancelled_call_ends_its_process,
        ),
        (
            "the_caller_distrusts_the_process",
            the_caller_distrusts_the_process,
        ),
        (
            "the_process_ends_with_its_caller",
            the_process_ends_with_its_caller,
        ),
    ];

    fn call(function: &str, argument: &str, limits: Limits) -> Result<String, Failure> {
        call_until(function, argument, limits, &AtomicBool::new(false))
    }

    fn call_until(
        function: &str,
        argument: &str,
        limits: Limits,
        cancelled: &AtomicBool,
    ) -> Result<String, Failure> {
        let start = Start {
            target: Target::Interpreted {
                function: function.to_string(),
                types: CallTypes {
                    params: Vec::new(),
                    result: Type::Unit,
                    classes: BTreeMap::new(),
                    enums: BTreeMap::new(),
                },
                arguments_len: 0,
            },
            limits,
        };
        match run(
            &start,
            &[argument.as_bytes()],
            &Launch::default(),
            cancelled,
        )? {
            Reply::Value(bytes) => Ok(String::from_utf8(bytes).unwrap()),
            Reply::Status(status) => panic!("unexpected status {status}"),
        }
    }

    /// A native program's `main`, as the compiler builds one.
    unsafe extern "C-unwind" fn native_main(_: *const i64, _: usize) -> *mut OpaqueValue {
        aura_direct_box_i32(3)
    }

    /// A native function that returns its argument.
    unsafe extern "C-unwind" fn native_same(args: *const i64, _: usize) -> *mut OpaqueValue {
        // SAFETY: the caller passes one owned value.
        unsafe { *args as usize as *mut OpaqueValue }
    }

    /// A native function that ends with a trap.
    unsafe extern "C-unwind" fn native_trap(_: *const i64, _: usize) -> *mut OpaqueValue {
        aura_direct_box_integer(1, -1)
    }

    type NativeFunction = unsafe extern "C-unwind" fn(*const i64, usize) -> *mut OpaqueValue;

    /// What `sandbox.run` gives a native program that calls `function`.
    fn call_native(function: NativeFunction, argument: Value, result: &str) -> String {
        let named = |name: &str| Type::Named(name.to_string(), Vec::new());
        let types = CallTypes {
            params: vec![named("str")],
            result: named(result),
            classes: BTreeMap::new(),
            enums: BTreeMap::new(),
        };
        let function = FunctionValue {
            name: "native".to_string(),
            signature: Type::Unit,
            source_path: None,
            entry_span: Span::new(1, 1),
            direct_thunk: Some(function as *const () as i64),
            direct_default_binder: None,
            closure_environment: None,
            direct_callable: None,
        };
        let arguments = TupleValue {
            element_types: vec![named("str")],
            elements: vec![argument],
        };
        let arguments = vec![
            Value::Unit,
            Value::Function(Arc::new(function)),
            Value::Tuple(arguments),
            Value::string(serde_json::to_string(&types).unwrap()),
        ];
        host::call(arguments, None).unwrap().render()
    }

    fn native_functions_run() {
        let text = || Value::string("text");
        let answer = call_native(native_same, text(), "str");
        assert_eq!(answer, "Result.Ok(text)");
        let answer = call_native(native_same, text(), "bool");
        assert!(answer.contains("Failed("), "{answer}");
        let answer = call_native(native_same, Value::Bool(true), "str");
        assert!(answer.contains("Failed("), "{answer}");
        let answer = call_native(native_trap, text(), "str");
        assert!(answer.contains("Trapped("), "{answer}");
    }

    fn a_native_program_ends_with_its_status() {
        let start = Start {
            target: Target::Program,
            limits: memory(1 << 30),
        };
        let reply = run(&start, &[], &Launch::default(), &AtomicBool::new(false));
        assert_eq!(reply, Ok(Reply::Status(3)));
    }

    fn none() -> Limits {
        Limits::default()
    }

    fn seconds(count: f64) -> Option<u64> {
        Some((count * 1e9) as u64)
    }

    fn resolved(path: &Path) -> String {
        path.canonicalize().unwrap().to_str().unwrap().to_string()
    }

    /// A new directory of the test's own.
    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("aura-sandbox-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// The functions that run in a sandbox.
    fn inside(function: &str, argument: &str) -> String {
        let done = |outcome: std::io::Result<()>| match outcome {
            Ok(()) => "ok".to_string(),
            Err(error) => format!("{:?}", error.kind()),
        };
        let c_call = |result: i64| {
            if result < 0 {
                format!("{:?}", std::io::Error::last_os_error().kind())
            } else {
                "ok".to_string()
            }
        };
        let path = || CString::new(argument).unwrap();
        match function {
            "reverse" => argument.chars().rev().collect(),
            "trap" => child::current().unwrap().finish_trap(&Trap {
                code: "AU4001".to_string(),
                message: "overflow".to_string(),
                line: 7,
                ..Trap::default()
            }),
            "allocate" => {
                let bytes = argument.parse::<usize>().unwrap();
                let mut blocks = Vec::new();
                for _ in 0..bytes / 10_000 {
                    blocks.push(vec![1u8; 10_000]);
                }
                blocks.len().to_string()
            }
            "allocate c" => {
                let bytes = argument.parse::<usize>().unwrap();
                for _ in 0..bytes / 10_000 {
                    // SAFETY: a block is written only when there is one.
                    unsafe {
                        let block = libc::malloc(10_000);
                        if block.is_null() {
                            return "refused".to_string();
                        }
                        libc::memset(block, 1, 10_000);
                    }
                }
                "ok".to_string()
            }
            "allocate on threads" => {
                let size = argument.parse::<usize>().unwrap();
                let threads = [(); 4].map(|()| {
                    std::thread::spawn(move || {
                        let blocks = (0..size / (4 << 20)).map(|_| vec![1u8; 1 << 20]);
                        blocks.collect::<Vec<_>>().len()
                    })
                });
                let blocks = threads.map(|thread| thread.join().unwrap());
                blocks.iter().sum::<usize>().to_string()
            }
            "spin" => {
                for _ in 1..argument.parse::<usize>().unwrap() {
                    std::thread::spawn(|| loop {
                        std::hint::spin_loop();
                    });
                }
                loop {
                    std::hint::spin_loop();
                }
            }
            "sleep" => loop {
                std::thread::sleep(Duration::from_secs(1));
            },
            // SAFETY: ends the process.
            "exit" => unsafe { libc::_exit(argument.parse().unwrap()) },
            "abort" => std::process::abort(),
            "read" => match std::fs::read_to_string(argument) {
                Ok(text) => text,
                Err(error) => format!("{:?}", error.kind()),
            },
            "list" => done(std::fs::read_dir(argument).map(drop)),
            "write" => done(std::fs::write(argument, "changed")),
            "append" => done(
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(argument)
                    .map(drop),
            ),
            // SAFETY: the calls below pass strings that end with zero.
            "truncate" => c_call(unsafe { libc::truncate(path().as_ptr(), 0) }.into()),
            "chmod" => c_call(unsafe { libc::chmod(path().as_ptr(), 0o777) }.into()),
            "utimes" => c_call(unsafe { libc::utimes(path().as_ptr(), std::ptr::null()) }.into()),
            "remove" => done(std::fs::remove_file(argument)),
            "mkdir" => done(std::fs::create_dir(argument)),
            "rename" => {
                let (from, to) = argument.split_once('|').unwrap();
                done(std::fs::rename(from, to))
            }
            "hard link" => {
                let (from, to) = argument.split_once('|').unwrap();
                match std::fs::hard_link(from, to) {
                    Ok(()) => done(std::fs::write(to, "changed")),
                    Err(error) => format!("{:?}", error.kind()),
                }
            }
            "symbolic link" => {
                let (from, to) = argument.split_once('|').unwrap();
                match std::os::unix::fs::symlink(from, to) {
                    Ok(()) => done(std::fs::write(to, "changed")),
                    Err(error) => format!("{:?}", error.kind()),
                }
            }
            "command" => done(std::process::Command::new(argument).status().map(drop)),
            "shell" => format!("{}", unsafe {
                libc::system(
                    CString::new(format!("echo x > {argument}"))
                        .unwrap()
                        .as_ptr(),
                )
            }),
            "fork" => match unsafe { libc::fork() } {
                0 => unsafe { libc::_exit(0) },
                other => c_call(other.into()),
            },
            "exec" => {
                let arguments = [path().into_raw() as *const libc::c_char, std::ptr::null()];
                c_call(unsafe { libc::execv(arguments[0], arguments.as_ptr()) }.into())
            }
            "kill" => c_call(unsafe { libc::kill(argument.parse().unwrap(), 9) }.into()),
            "kill group" => c_call(unsafe { libc::kill(0, 9) }.into()),
            "send" => {
                // SAFETY: plain system calls on a socket and an address of
                // their own.
                unsafe {
                    let last = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    let mut address: libc::sockaddr_in = std::mem::zeroed();
                    address.sin_family = libc::AF_INET as _;
                    address.sin_port = argument.parse::<u16>().unwrap().to_be();
                    address.sin_addr.s_addr = u32::from_be_bytes([127, 0, 0, 1]).to_be();
                    let size = std::mem::size_of::<libc::sockaddr_in>() as u32;
                    let address = (&raw const address).cast::<libc::sockaddr>();
                    let mut answers = Vec::new();
                    for connect in [false, true] {
                        let socket = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
                        if socket < 0 {
                            answers.push(format!("socket {}", last()));
                            continue;
                        }
                        let bytes = b"x".as_ptr().cast();
                        let sent = if connect {
                            if libc::connect(socket, address, size) != 0 {
                                answers.push(format!("connect {}", last()));
                            }
                            libc::send(socket, bytes, 1, 0)
                        } else {
                            libc::sendto(socket, bytes, 1, 0, address, size)
                        };
                        answers.push(match sent {
                            1 => "sent".to_string(),
                            _ => format!("send {}", last()),
                        });
                    }
                    answers.join(", ")
                }
            }
            "listen" => match TcpListener::bind("127.0.0.1:0") {
                Ok(_) => "ok".to_string(),
                Err(error) => format!("{:?}", error.kind()),
            },
            "unix" => match std::os::unix::net::UnixStream::connect(argument) {
                Ok(_) => "ok".to_string(),
                Err(error) => format!("{:?}", error.kind()),
            },
            "connect" => {
                let mut answer = Vec::new();
                for address in argument.split('|') {
                    let timeout = Some(Duration::from_secs(5));
                    answer.push(match TcpStreamValue::connect(address, timeout, None) {
                        Ok(_) => "ok".to_string(),
                        Err(error) => format!("{:?}", error.kind()),
                    });
                }
                answer.join(" ")
            }
            "env" => std::env::vars()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join(","),
            "descriptors" => (3..200)
                .filter(|descriptor| unsafe { libc::fcntl(*descriptor, libc::F_GETFD) } >= 0)
                .count()
                .to_string(),
            "fail" => {
                let child = child::current().unwrap();
                assert!(!child.runs_program());
                child.finish_failed(argument)
            }
            "write to the caller" => {
                // Writes raw bytes to every socket the process holds.
                let bytes = match argument {
                    "garbage" => vec![0xff; 100],
                    "a large message" => {
                        let mut bytes = vec![6];
                        bytes.extend_from_slice(&(1u64 << 40).to_le_bytes());
                        bytes
                    }
                    "a bad trap" => {
                        let mut bytes = vec![7];
                        bytes.extend_from_slice(&3u64.to_le_bytes());
                        bytes.extend_from_slice(b"[1]");
                        bytes
                    }
                    "ready twice" => [&[2][..], &[0; 8]].concat(),
                    other => panic!("no message {other}"),
                };
                for descriptor in 3..200 {
                    unsafe {
                        libc::send(descriptor, bytes.as_ptr().cast(), bytes.len(), 0);
                    }
                }
                std::thread::sleep(Duration::from_secs(5));
                "ignored".to_string()
            }
            "start a sandbox" => format!("{:?}", call("reverse", "abc", none()).is_err()),
            other => panic!("no function {other}"),
        }
    }

    fn a_call_returns_its_value() {
        assert_eq!(call("reverse", "héllo", none()), Ok("olléh".to_string()));
        let long = "ab".repeat(1 << 20);
        assert_eq!(call("reverse", &long, none()).unwrap().len(), long.len());
    }

    fn a_failure_comes_back() {
        let failed = Failure::Failed("no such function".to_string());
        assert_eq!(call("fail", "no such function", none()), Err(failed));
        if !MACOS {
            // A file that went away after the limits were read.
            let limits = Limits {
                read: vec!["/no/such/file".to_string()],
                ..none()
            };
            let Err(Failure::Failed(reason)) = call("reverse", "ab", limits) else {
                panic!("the process cannot hold these limits");
            };
            assert!(reason.contains("cannot open `/no/such/file`"), "{reason}");
        }
    }

    fn a_trap_comes_back() {
        let Err(Failure::Trapped(trap)) = call("trap", "", none()) else {
            panic!("expected a trap");
        };
        assert_eq!((trap.code.as_str(), trap.line), ("AU4001", 7));
    }

    fn memory(bytes: u64) -> Limits {
        Limits {
            memory: Some(bytes),
            allow_partial: true,
            ..none()
        }
    }

    fn memory_is_limited() {
        let outcome = call("allocate", "2000000000", memory(100 << 20));
        assert_eq!(outcome, Err(Failure::OutOfMemory));
        if MACOS {
            let strict = Limits {
                allow_partial: false,
                ..memory(100 << 20)
            };
            assert!(matches!(
                call("allocate", "1", strict),
                Err(Failure::Unsupported { limit, .. }) if limit == "memory"
            ));
        }
    }

    fn c_memory_is_limited() {
        match call("allocate c", "2000000000", memory(100 << 20)) {
            Err(Failure::OutOfMemory) => {}
            Ok(answer) if answer == "refused" => {}
            other => panic!("{other:?}"),
        }
    }

    fn memory_counts_every_thread() {
        let outcome = call("allocate on threads", "4000000000", memory(256 << 20));
        assert_eq!(outcome, Err(Failure::OutOfMemory));
    }

    fn a_call_within_its_memory_succeeds() {
        let outcome = call("allocate", "80000000", memory(100 << 20));
        assert_eq!(outcome, Ok("8000".to_string()));
    }

    fn cpu_time_is_limited() {
        let limits = Limits {
            cpu: seconds(0.2),
            ..none()
        };
        let begun = Instant::now();
        assert_eq!(call("spin", "1", limits.clone()), Err(Failure::OutOfCpu));
        assert!(begun.elapsed() < Duration::from_secs(5));
        // Waiting uses none.
        let limits = Limits {
            wall: seconds(0.5),
            ..limits
        };
        assert_eq!(call("sleep", "", limits), Err(Failure::TimedOut));
    }

    fn cpu_time_counts_every_thread() {
        let limits = Limits {
            cpu: seconds(1.0),
            ..none()
        };
        assert_eq!(call("spin", "4", limits), Err(Failure::OutOfCpu));
    }

    fn wall_time_is_limited() {
        let limits = Limits {
            wall: seconds(0.2),
            ..none()
        };
        let begun = Instant::now();
        assert_eq!(call("sleep", "", limits), Err(Failure::TimedOut));
        assert!(begun.elapsed() >= Duration::from_millis(200));
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    fn an_exit_and_a_crash_are_told_apart() {
        assert_eq!(call("exit", "3", none()), Err(Failure::Exited(3)));
        assert_eq!(call("exit", "0", none()), Err(Failure::Exited(0)));
        assert!(matches!(
            call("abort", "", none()),
            Err(Failure::Crashed(signal)) if signal > 0
        ));
    }

    const DENIED: &str = "PermissionDenied";

    fn files_are_held_to_the_call() {
        let root = scratch("files");
        let (open, closed) = (root.join("open"), root.join("closed"));
        std::fs::create_dir(&open).unwrap();
        std::fs::create_dir(&closed).unwrap();
        std::fs::write(open.join("a"), "inside").unwrap();
        std::fs::write(closed.join("b"), "outside").unwrap();
        std::os::unix::fs::symlink(closed.join("b"), open.join("link")).unwrap();
        std::os::unix::fs::symlink(&closed, open.join("directory")).unwrap();
        let limits = || Limits {
            read: vec![resolved(&open)],
            ..none()
        };
        let name = |path: &str| root.join(path).to_str().unwrap().to_string();
        let try_ = |function: &str, path: &str| call(function, &name(path), limits()).unwrap();
        assert_eq!(try_("read", "open/a"), "inside");
        assert_eq!(try_("list", "open"), "ok");
        for path in [
            "closed/b",
            "open/link",
            "open/directory/b",
            "open/../closed/b",
        ] {
            assert_eq!(try_("read", path), DENIED, "{path}");
        }
        assert_eq!(try_("list", "closed"), DENIED);
        // Reading grants no writing.
        for function in ["write", "append", "truncate", "remove", "chmod", "utimes"] {
            assert_eq!(try_(function, "open/a"), DENIED, "{function}");
        }
        assert_eq!(try_("mkdir", "open/new"), DENIED);
        for path in ["/etc/passwd", "/etc", "/"] {
            let function = if path == "/etc/passwd" {
                "read"
            } else {
                "list"
            };
            // macOS programs cannot start without listing `/`.
            if MACOS && path == "/" {
                continue;
            }
            assert_eq!(call(function, path, limits()).unwrap(), DENIED, "{path}");
        }
        assert_eq!(std::fs::read_to_string(open.join("a")).unwrap(), "inside");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn a_writable_directory_stays_inside_itself() {
        let root = scratch("write");
        let (open, closed) = (root.join("open"), root.join("closed"));
        std::fs::create_dir(&open).unwrap();
        std::fs::create_dir(&closed).unwrap();
        std::fs::write(closed.join("b"), "outside").unwrap();
        let limits = || Limits {
            write: vec![resolved(&open)],
            ..none()
        };
        let name = |path: &str| root.join(path).to_str().unwrap().to_string();
        let try_ = |function: &str, path: &str| call(function, &name(path), limits()).unwrap();
        assert_eq!(try_("write", "open/a"), "ok");
        assert_eq!(try_("read", "open/a"), "changed");
        assert_eq!(try_("mkdir", "open/sub"), "ok");
        let pair = |from: &str, to: &str| format!("{}|{}", name(from), name(to));
        let two = |function: &str, from: &str, to: &str| {
            call(function, &pair(from, to), limits()).unwrap()
        };
        assert_eq!(two("rename", "open/a", "open/sub/a"), "ok");
        // Nothing leaves, and nothing outside comes in.
        assert_ne!(two("rename", "open/sub/a", "closed/a"), "ok");
        assert_ne!(two("rename", "closed/b", "open/b"), "ok");
        assert_ne!(two("hard link", "closed/b", "open/hard"), "ok");
        assert_eq!(two("symbolic link", "closed/b", "open/soft"), DENIED);
        assert_eq!(try_("write", "closed/b"), DENIED);
        assert_eq!(try_("write", "open/../closed/c"), DENIED);
        // Who may use a file is not the call's to change.
        assert_eq!(try_("chmod", "open/sub/a"), DENIED);
        assert_eq!(try_("utimes", "open/sub/a"), DENIED);
        assert_eq!(try_("remove", "open/sub/a"), "ok");
        assert_eq!(
            std::fs::read_to_string(closed.join("b")).unwrap(),
            "outside"
        );
        assert!(!closed.join("a").exists() && !closed.join("c").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn one_file_can_be_allowed() {
        let root = scratch("one");
        for name in ["a", "ab", "c"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        let limits = || Limits {
            read: vec![resolved(&root.join("a"))],
            write: vec![resolved(&root.join("c"))],
            ..none()
        };
        let try_ = |function: &str, path: &str| {
            call(function, root.join(path).to_str().unwrap(), limits()).unwrap()
        };
        assert_eq!(try_("read", "a"), "a");
        assert_eq!(try_("read", "ab"), DENIED);
        assert_eq!(try_("write", "a"), DENIED);
        assert_eq!(try_("write", "c"), "ok");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A call that may read every file still cannot read the caller's memory
    /// or its environment through `/proc`.
    fn the_caller_stays_private_when_every_file_is_allowed() {
        if MACOS {
            return;
        }
        let limits = Limits {
            read: vec!["/".to_string()],
            ..none()
        };
        for file in ["mem", "environ", "maps"] {
            let path = format!("/proc/{}/{file}", std::process::id());
            let answer = call("read", &path, limits.clone());
            assert_eq!(answer, Ok("PermissionDenied".to_string()), "{file}");
        }
    }

    fn other_processes_are_out_of_reach() {
        let root = scratch("processes");
        let everything = || Limits {
            read: vec!["/".to_string()],
            write: vec![resolved(&root)],
            ..none()
        };
        let own = std::process::id().to_string();
        assert_eq!(call("kill", &own, everything()).unwrap(), DENIED);
        // macOS lets the signal through to the process itself and no other.
        match call("kill", "-1", everything()) {
            Ok(answer) => assert_eq!(answer, DENIED),
            Err(failure) => assert!(MACOS && failure == Failure::Crashed(9), "{failure:?}"),
        }
        for program in ["/bin/echo", "/bin/sh"] {
            assert_eq!(call("command", program, everything()).unwrap(), DENIED);
            assert_eq!(call("exec", program, everything()).unwrap(), DENIED);
        }
        assert_eq!(call("fork", "", everything()).unwrap(), DENIED);
        let file = root.join("made");
        call("shell", file.to_str().unwrap(), everything()).unwrap();
        assert!(!file.exists());
        if !MACOS {
            let memory = format!("/proc/{own}/mem");
            assert_eq!(call("append", &memory, everything()).unwrap(), DENIED);
            let environment = format!("/proc/{own}/environ");
            assert_eq!(call("read", &environment, everything()).unwrap(), DENIED);
        }
        assert_eq!(
            call("start a sandbox", "", everything()).unwrap(),
            "true",
            "a sandbox cannot start another"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn the_network_is_closed() {
        let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let port = receiver.local_addr().unwrap().port().to_string();
        let answer = call("send", &port, none()).unwrap();
        assert!(!answer.contains("sent"), "{answer}");
        assert!(receiver.recv(&mut [0]).is_err(), "{answer}");
        assert_eq!(call("listen", "", none()).unwrap(), DENIED);
        let root = scratch("network");
        let path = root.join("socket");
        let _server = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let limits = Limits {
            write: vec![resolved(&root)],
            ..none()
        };
        assert_eq!(call("unix", &resolved(&path), limits).unwrap(), DENIED);
        std::fs::remove_dir_all(&root).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        assert_eq!(call("connect", &address, none()).unwrap(), DENIED);
    }

    fn allowed_connections_go_through_the_caller() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut byte = [0];
            stream.read(&mut byte).unwrap()
        });
        let limits = Limits {
            net: vec![NetRule::parse(&format!("localhost:{port}")).unwrap()],
            ..none()
        };
        // The name is allowed. Its address, and other ports, are not.
        let asked = format!("localhost:{port}|127.0.0.1:{port}|localhost:1");
        assert_eq!(
            call("connect", &asked, limits).unwrap(),
            format!("ok {DENIED} {DENIED}")
        );
        assert_eq!(served.join().unwrap(), 0);
        let limits = Limits {
            net: vec![NetRule::parse("*").unwrap()],
            ..none()
        };
        assert_eq!(
            call("connect", "127.0.0.1:1", limits).unwrap(),
            "ConnectionRefused"
        );
    }

    fn the_environment_is_cleared() {
        std::env::set_var("AURA_TEST_KEPT", "kept");
        std::env::set_var("AURA_TEST_SECRET", "secret");
        let limits = Limits {
            env: vec!["AURA_TEST_KEPT".to_string(), "AURA_TEST_ABSENT".to_string()],
            ..none()
        };
        let answer = call("env", "", limits).unwrap();
        assert!(answer.contains("AURA_TEST_KEPT=kept"), "{answer}");
        assert!(
            !answer.contains("SECRET") && !answer.contains("CHANNEL"),
            "{answer}"
        );
    }

    fn inherited_files_are_closed() {
        let file = std::fs::File::open("/etc/passwd").unwrap();
        // SAFETY: lets a new process inherit the file, as a C library might.
        unsafe {
            use std::os::fd::AsRawFd;
            libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0);
        }
        // Only the socket to the caller is left, and the file a coverage
        // build writes to.
        let left = if cfg!(coverage) { "2" } else { "1" };
        assert_eq!(call("descriptors", "", none()).unwrap(), left);
    }

    fn a_cancelled_call_ends_its_process() {
        let cancelled = AtomicBool::new(false);
        let begun = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                cancelled.store(true, Ordering::SeqCst);
            });
            let outcome = call_until("sleep", "", none(), &cancelled);
            assert_eq!(outcome, Err(Failure::Cancelled));
        });
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    fn the_caller_distrusts_the_process() {
        for message in ["garbage", "a large message", "a bad trap", "ready twice"] {
            let begun = Instant::now();
            let outcome = call("write to the caller", message, none());
            assert!(
                matches!(outcome, Err(Failure::Failed(_))),
                "{message}: {outcome:?}"
            );
            assert!(begun.elapsed() < Duration::from_secs(4), "{message}");
        }
        assert_eq!(call("reverse", "ab", none()), Ok("ba".to_string()));
    }

    /// Kills a caller in the middle of a call and looks for its sandbox.
    fn the_process_ends_with_its_caller() {
        let root = scratch("caller");
        let mark = root.join("mark");
        // SAFETY: the new process only starts a call and is killed.
        let caller = unsafe { libc::fork() };
        if caller == 0 {
            let limits = Limits {
                write: vec![resolved(&root)],
                ..none()
            };
            let _ = call("write", mark.to_str().unwrap(), limits.clone());
            let _ = call("sleep", "", limits);
            unsafe { libc::_exit(0) };
        }
        let begun = Instant::now();
        while !mark.exists() && begun.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(300));
        let children = || {
            let output = std::process::Command::new("ps")
                .args(["-A", "-o", "pid=,command="])
                .output()
                .unwrap();
            let name = std::env::args().next().unwrap();
            let own = std::process::id().to_string();
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| line.contains(&name) && !line.contains("defunct"))
                .filter(|line| line.split_whitespace().next() != Some(own.as_str()))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert!(children().len() >= 2, "{:?}", children());
        unsafe {
            libc::kill(caller, libc::SIGKILL);
            libc::waitpid(caller, std::ptr::null_mut(), 0);
        }
        let begun = Instant::now();
        while !children().is_empty() && begun.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(children(), Vec::<String>::new());
        std::io::stdout().flush().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }
}
