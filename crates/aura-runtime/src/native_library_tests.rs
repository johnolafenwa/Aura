use super::*;
use std::ffi::CStr;

unsafe extern "C-unwind" fn setup() {}

unsafe extern "C-unwind" fn double(frame: *mut u64) {
    unsafe { *frame *= 2 };
}

unsafe extern "C-unwind" fn fail(_frame: *mut u64) {
    runtime_diagnostic_error(Diagnostic::coded("AU4001", "the test call failed"));
}

unsafe extern "C-unwind" fn nested(frame: *mut u64) {
    // A call from a task thread runs inline.
    let status = unsafe { aura_direct_library_call(setup, double, frame) };
    unsafe { *frame += status as u64 };
}

unsafe extern "C-unwind" fn nested_failure(frame: *mut u64) {
    let status = unsafe { aura_direct_library_call(setup, fail, frame) };
    unsafe { *frame = status as u64 + 10 };
}

unsafe extern "C-unwind" fn text(frame: *mut u64) {
    let value = aura_direct_string_literal("hi".as_ptr(), 2);
    unsafe { *frame = aura_direct_library_text_result(value) as u64 };
}

unsafe extern "C-unwind" fn not_text(frame: *mut u64) {
    let value = aura_direct_box_i64(3);
    unsafe { *frame = aura_direct_library_text_result(value) as u64 };
}

unsafe extern "C-unwind" fn nul_text(frame: *mut u64) {
    let value = aura_direct_string_literal("a\0b".as_ptr(), 3);
    unsafe { *frame = aura_direct_library_text_result(value) as u64 };
}

fn last_error() -> Option<String> {
    let error = aura_direct_library_last_error();
    (!error.is_null()).then(|| {
        unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned()
    })
}

fn call(body: LibraryBody, value: u64) -> (i32, u64) {
    let mut frame = [value];
    let status = unsafe { aura_direct_library_call(setup, body, frame.as_mut_ptr()) };
    (status, frame[0])
}

// The library's workers are one per process and do not start again after a
// shutdown, so one test walks the whole life of a library, in a process of
// its own: the shutdown clears state other tests share.
#[test]
fn a_library_serves_calls_from_any_thread_until_it_shuts_down() {
    const HELPER: &str = "library-lifecycle";
    if std::env::var("AURA_DIRECT_RUNTIME_HELPER").as_deref() != Ok(HELPER) {
        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .arg("--exact")
            .arg("native_runtime::library::tests::a_library_serves_calls_from_any_thread_until_it_shuts_down")
            .arg("--nocapture")
            .env("AURA_DIRECT_RUNTIME_HELPER", HELPER)
            .output()
            .expect("isolated library test should run");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "isolated library test failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    assert_eq!(unsafe { aura_direct_library_init(setup) }, 0);
    assert_eq!(last_error(), None);
    assert_eq!(unsafe { aura_direct_library_init(setup) }, 0);

    assert_eq!(call(double, 21), (0, 42));
    assert_eq!(last_error(), None);

    let (status, _) = call(fail, 1);
    assert_eq!(status, 1);
    assert!(last_error().unwrap().contains("the test call failed"));
    assert_eq!(call(double, 2), (0, 4));
    assert_eq!(last_error(), None);

    assert_eq!(call(nested, 5), (0, 10));
    assert_eq!(call(nested_failure, 5), (0, 11));

    let (status, address) = call(text, 0);
    assert_eq!(status, 0);
    let copy = address as *mut c_char;
    assert_eq!(unsafe { CStr::from_ptr(copy) }.to_str().unwrap(), "hi");
    unsafe { aura_direct_library_free_text(copy) };
    unsafe { aura_direct_library_free_text(std::ptr::null_mut()) };

    assert_eq!(call(not_text, 0).0, 1);
    assert!(last_error().unwrap().contains("where C expects text"));
    assert_eq!(call(nul_text, 0).0, 1);
    assert!(last_error().unwrap().contains("NUL byte"));

    let threads: Vec<_> = (0..8u64)
        .map(|n| {
            thread::spawn(move || {
                (0..50)
                    .map(|i| call(double, n * 100 + i))
                    .all(|(status, value)| status == 0 && value % 2 == 0)
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap());
    }

    aura_direct_library_shutdown();
    let (status, value) = call(double, 3);
    assert_eq!((status, value), (1, 3));
    assert!(last_error().unwrap().contains("shut down"));
    assert_eq!(unsafe { aura_direct_library_init(setup) }, 1);
    aura_direct_library_shutdown();
}

#[test]
fn failures_render_their_payload() {
    let signal = LightweightTaskFailureSignal(Diagnostic::coded("AU4001", "signalled"));
    assert!(panic_text(&signal).contains("signalled"));
    assert!(panic_text(&"plain").contains("internal error in the Aura runtime: plain"));
    assert!(panic_text(&"owned".to_string()).contains("owned"));
    assert!(panic_text(&5u8).contains("unknown failure"));
    set_last_error(Some("a\0b".to_string()));
    assert_eq!(last_error().as_deref(), Some("a b"));
    set_last_error(None);
}
