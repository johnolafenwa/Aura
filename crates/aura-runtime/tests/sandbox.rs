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
    use std::io::{Read, Seek, Write};
    use std::net::TcpListener;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::path::{Path, PathBuf};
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
    use aura_runtime::sandbox::supervisor::{run, Launch, Reply, Stop};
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
            "limits_hold_after_the_process_hangs_up",
            limits_hold_after_the_process_hangs_up,
        ),
        ("the_output_only_takes_text", the_output_only_takes_text),
        ("the_caller_keeps_its_streams", the_caller_keeps_its_streams),
        #[cfg(target_os = "linux")]
        (
            "the_rest_of_the_system_is_out_of_reach",
            the_rest_of_the_system_is_out_of_reach,
        ),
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
        call_until(function, argument, limits, &Stop::new().unwrap())
    }

    fn call_until(
        function: &str,
        argument: &str,
        limits: Limits,
        stop: &Stop,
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
        match run(&start, &[argument.as_bytes()], &Launch::default(), stop)? {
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
        let reply = run(&start, &[], &Launch::default(), &Stop::new().unwrap());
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
            "trap" => child::current().unwrap().finish_trap(Trap {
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
            "replace with a directory" => {
                let (_, to) = argument.split_once('|').unwrap();
                let _ = std::fs::remove_file(to);
                done(std::fs::create_dir(to))
            }
            "replace with a link" => {
                let (from, to) = argument.split_once('|').unwrap();
                let _ = std::fs::remove_file(to);
                done(std::os::unix::fs::symlink(from, to))
            }
            "pipe" => c_call(unsafe { libc::mkfifo(path().as_ptr(), 0o600) }.into()),
            #[cfg(target_os = "macos")]
            "access list" => c_call(unsafe { add_access_list(&path()) }.into()),
            #[cfg(target_os = "macos")]
            "settings" => settings(argument),
            "take over the output" => {
                // SAFETY: plain system calls on the process's own streams.
                unsafe {
                    let file = std::fs::File::from_raw_fd(1);
                    let answers = [
                        libc::ftruncate(1, 0) == 0,
                        libc::lseek(1, 0, libc::SEEK_SET) == 0,
                        libc::read(1, [0u8; 8].as_mut_ptr().cast(), 8) > 0,
                    ];
                    (&file).write_all(b"inside").unwrap();
                    std::mem::forget(file);
                    format!("{answers:?}")
                }
            }
            "outlive" => {
                #[cfg(target_os = "macos")]
                suspend_other_threads();
                std::fs::write(argument, "started").unwrap();
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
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
            "hang up" => {
                // SAFETY: plain system calls. Nothing here sends again.
                unsafe {
                    for descriptor in 3..200 {
                        libc::shutdown(descriptor, libc::SHUT_WR);
                    }
                    libc::usleep(argument.parse().unwrap());
                    libc::_exit(0)
                }
            }
            // SAFETY: changes flags of a stream.
            "stop waiting" => c_call(
                unsafe { libc::fcntl(1, libc::F_SETFL, libc::O_WRONLY | libc::O_NONBLOCK) }.into(),
            ),
            #[cfg(target_os = "linux")]
            "reach out" => reach_out(argument),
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
            "descriptors" => (3..2_000)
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

    /// Adds a rule to the access list of a file.
    #[cfg(target_os = "macos")]
    unsafe fn add_access_list(path: &std::ffi::CStr) -> libc::c_int {
        const EXTENDED: libc::c_int = 0x100;
        type List = *mut libc::c_void;
        extern "C" {
            fn acl_from_text(text: *const libc::c_char) -> List;
            fn acl_set_file(
                path: *const libc::c_char,
                kind: libc::c_int,
                list: List,
            ) -> libc::c_int;
        }
        let list = acl_from_text(
            c"!#acl 1\ngroup:ABCDEFAB-CDEF-ABCD-EFAB-CDEF0000000C:everyone:12:deny:delete\n"
                .as_ptr(),
        );
        assert!(!list.is_null());
        acl_set_file(path.as_ptr(), EXTENDED, list)
    }

    /// The settings of the system a process can read, of those that tell of
    /// the computer's owner or of other processes.
    #[cfg(target_os = "macos")]
    fn settings(caller: &str) -> String {
        let mut seen = Vec::new();
        // SAFETY: the system fills no more than the room it is told of.
        unsafe {
            let mut room = vec![0u8; 1 << 20];
            for name in [
                c"kern.hostname",
                c"kern.boottime",
                c"net.inet.tcp.pcblist_n",
                c"net.local.stream.pcblist_n",
            ] {
                let mut size = room.len();
                let null = std::ptr::null_mut();
                let list = room.as_mut_ptr().cast();
                if libc::sysctlbyname(name.as_ptr(), list, &mut size, null, 0) == 0 && size > 0 {
                    seen.push(name.to_str().unwrap().to_string());
                }
            }
            let caller = caller.parse().unwrap();
            for (name, mut path) in [
                (
                    "arguments",
                    vec![libc::CTL_KERN, libc::KERN_PROCARGS2, caller],
                ),
                (
                    "processes",
                    vec![libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0],
                ),
            ] {
                let mut size = room.len();
                let null = std::ptr::null_mut();
                let list = room.as_mut_ptr().cast();
                let count = path.len() as u32;
                if libc::sysctl(path.as_mut_ptr(), count, list, &mut size, null, 0) == 0 && size > 0
                {
                    seen.push(name.to_string());
                }
            }
        }
        seen.join(" ")
    }

    /// Stops every other thread of the process, as code in C can.
    #[cfg(target_os = "macos")]
    fn suspend_other_threads() {
        extern "C" {
            static mach_task_self_: u32;
            fn mach_thread_self() -> u32;
            fn task_threads(task: u32, threads: *mut *mut u32, count: *mut u32) -> libc::c_int;
            fn thread_suspend(thread: u32) -> libc::c_int;
        }
        // SAFETY: the system fills the list and its length.
        unsafe {
            let (mut threads, mut count) = (std::ptr::null_mut(), 0);
            assert_eq!(task_threads(mach_task_self_, &mut threads, &mut count), 0);
            let own = mach_thread_self();
            for thread in std::slice::from_raw_parts(threads, count as usize) {
                if *thread != own {
                    assert_eq!(thread_suspend(*thread), 0);
                }
            }
        }
    }

    /// Tries calls that reach outside the process by other ways than a path
    /// that is opened or a socket. Each has to fail.
    #[cfg(target_os = "linux")]
    fn reach_out(file: &str) -> String {
        let path = CString::new(file).unwrap();
        let mut buffer = [0u8; 256];
        let room = buffer.as_mut_ptr();
        let name = c"user.note".as_ptr();
        // SAFETY: each call gets strings that end with zero, and room it
        // does not write past.
        let answers = unsafe {
            let mut pair = [0; 2];
            [
                (
                    "datagrams",
                    libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, pair.as_mut_ptr()) as i64,
                ),
                ("no access", libc::open(path.as_ptr(), 3).into()),
                (
                    "empty",
                    libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_TRUNC).into(),
                ),
                (
                    "attribute",
                    libc::getxattr(path.as_ptr(), name, room.cast(), 256) as i64,
                ),
                (
                    "attributes",
                    libc::listxattr(path.as_ptr(), room.cast(), 256) as i64,
                ),
                (
                    "owner",
                    libc::fcntl(1, libc::F_SETOWN, libc::getppid()).into(),
                ),
                ("terminal", libc::ioctl(1, libc::TCXONC, 0).into()),
                ("mounts", libc::syscall(458, room, room, 1, 0)),
                ("watch", libc::inotify_init1(0).into()),
                ("lock", libc::mlock(room.cast(), 1).into()),
                ("pipe size", {
                    libc::pipe(pair.as_mut_ptr());
                    libc::fcntl(pair[0], libc::F_SETPIPE_SZ, 1 << 20).into()
                }),
            ]
        };
        answers
            .iter()
            .filter(|(_, answer)| *answer >= 0)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[cfg(target_os = "linux")]
    fn the_rest_of_the_system_is_out_of_reach() {
        let root = scratch("reach");
        let file = root.join("a");
        std::fs::write(&file, "inside").unwrap();
        let limits = Limits {
            read: vec![resolved(&root)],
            ..none()
        };
        let answer = call("reach out", file.to_str().unwrap(), limits);
        assert_eq!(answer, Ok(String::new()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "inside");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn limits_hold_after_the_process_hangs_up() {
        let limits = Limits {
            wall: seconds(0.1),
            ..none()
        };
        let outcome = call("hang up", "600000", limits);
        assert_eq!(outcome, Err(Failure::TimedOut));
    }

    /// The output of a call reaches the caller's file, which the call cannot
    /// empty, rewrite or read.
    fn the_output_only_takes_text() {
        let root = scratch("output");
        let path = root.join("log");
        std::fs::write(&path, "before ").unwrap();
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.seek(std::io::SeekFrom::End(0)).unwrap();
        std::io::stdout().flush().unwrap();
        // SAFETY: puts the file in the place of the output for one call.
        let answer = unsafe {
            let kept = libc::dup(1);
            libc::dup2(file.as_raw_fd(), 1);
            let answer = call("take over the output", "", none());
            libc::dup2(kept, 1);
            libc::close(kept);
            answer
        };
        assert_eq!(answer.unwrap(), "[false, false, false]");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "before inside");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn the_caller_keeps_its_streams() {
        // SAFETY: asks for the flags of a stream.
        let flags = || unsafe { libc::fcntl(1, libc::F_GETFL) };
        let before = flags();
        assert_eq!(call("stop waiting", "", none()).unwrap(), "ok");
        assert_eq!(flags(), before);
    }

    fn a_call_returns_its_value() {
        assert_eq!(call("reverse", "héllo", none()), Ok("olléh".to_string()));
        let long = "ab".repeat(1 << 20);
        assert_eq!(call("reverse", &long, none()).unwrap().len(), long.len());
    }

    fn a_failure_comes_back() {
        let failed = Failure::Failed("no such function".to_string());
        assert_eq!(call("fail", "no such function", none()), Err(failed));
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
        // A link would lead whoever reads the directory next out of it.
        assert_eq!(two("symbolic link", "closed/b", "open/soft"), DENIED);
        assert!(!open.join("soft").is_symlink());
        assert_eq!(try_("write", "closed/b"), DENIED);
        assert_eq!(try_("write", "open/../closed/c"), DENIED);
        // Who may use a file is not the call's to change.
        assert_eq!(try_("chmod", "open/sub/a"), DENIED);
        assert_eq!(try_("utimes", "open/sub/a"), DENIED);
        #[cfg(target_os = "macos")]
        assert_eq!(try_("access list", "open/sub/a"), DENIED);
        // A pipe would hold up whoever opens it next.
        assert_eq!(try_("pipe", "open/pipe"), DENIED);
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
        // Its place in the directory is not the call's.
        assert_eq!(try_("remove", "c"), DENIED);
        let path = |name: &str| root.join(name).to_str().unwrap().to_string();
        let moved = format!("{}|{}", path("c"), path("d"));
        assert_ne!(call("rename", &moved, limits()).unwrap(), "ok");
        assert_eq!(std::fs::read_to_string(root.join("c")).unwrap(), "changed");
        // Nothing can take its place once it is gone.
        let allowed = limits();
        let gone = format!("{}|{}", path("a"), path("c"));
        for function in ["replace with a directory", "replace with a link"] {
            assert_ne!(call(function, &gone, allowed.clone()).unwrap(), "ok");
            assert!(root.join("c").is_file(), "{function}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A call that may read every file still cannot read the caller's memory
    /// or its environment through `/proc`.
    fn the_caller_stays_private_when_every_file_is_allowed() {
        let limits = Limits {
            read: vec!["/".to_string()],
            ..none()
        };
        if MACOS {
            let own = std::process::id().to_string();
            assert_eq!(call("settings", &own, limits), Ok(String::new()));
            return;
        }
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
        // The loader reads these. The function does not see them.
        let paths = [
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
            "DYLD_FRAMEWORK_PATH",
        ];
        for name in paths {
            std::env::set_var(name, "/SECRET");
        }
        let limits = Limits {
            env: vec!["AURA_TEST_KEPT".to_string(), "AURA_TEST_ABSENT".to_string()],
            ..none()
        };
        let answer = call("env", "", limits).unwrap();
        for name in paths {
            std::env::remove_var(name);
        }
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
            libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0);
        }
        // One can be past the limit, when that was higher before.
        // SAFETY: plain system calls on a descriptor of the test's own.
        let answer = unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            let set = |most| {
                let changed = libc::rlimit {
                    rlim_cur: most,
                    ..limit
                };
                assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &changed), 0);
            };
            set(2_000);
            let high = libc::dup2(file.as_raw_fd(), 1_500);
            assert_eq!(high, 1_500);
            set(256);
            let answer = call("descriptors", "", none());
            set(limit.rlim_cur);
            libc::close(high);
            answer
        };
        // Only the socket to the caller is left, and the file a coverage
        // build writes to.
        let left = if cfg!(coverage) { "2" } else { "1" };
        assert_eq!(answer.unwrap(), left);
    }

    fn a_cancelled_call_ends_its_process() {
        let stop = Stop::new().unwrap();
        let begun = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                stop.ask();
            });
            let outcome = call_until("sleep", "", none(), &stop);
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
            let _ = call("outlive", mark.to_str().unwrap(), limits);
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
