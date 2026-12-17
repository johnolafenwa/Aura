//! WASI Preview 1 command entry and host operations.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn aura_wasm_main() -> i32;
}

#[unsafe(no_mangle)]
extern "C" fn __main_void() -> i32 {
    // SAFETY: the compiler emits the command entry with this signature.
    unsafe { aura_wasm_main() }
}

// SAFETY: generated code lends a UTF-8 view for the duration of a call.
// A literal may live in static data without a reference-counted header.
unsafe fn text<'a>(ptr: u64, len: u64) -> &'a str {
    if len == 0 {
        return "";
    }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) })
        .unwrap()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_write(ptr: u64, len: u64) {
    println!("{}", unsafe { text(ptr, len) });
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_print_i64(value: i64) {
    println!("{value}");
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_print_u64(value: u64) {
    println!("{value}");
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_print_bool(value: i64) {
    println!("{}", value != 0);
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_print_float(value: f64) {
    println!("{value:?}");
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_print_float32(value: f64) {
    println!("{:?}", value as f32);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_fs_exists(ptr: u64, len: u64) -> i64 {
    i64::from(std::path::Path::new(unsafe { text(ptr, len) }).exists())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_env(ptr: u64, len: u64) -> u64 {
    let Ok(value) = std::env::var(unsafe { text(ptr, len) }) else {
        return 0;
    };
    let dest = super::aura_wasm_alloc(value.len() as u32 + 1);
    if dest == 0 {
        std::arch::wasm32::unreachable();
    }
    // SAFETY: the fresh block has room for the value and its trailing NUL.
    unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), dest as *mut u8, value.len()) };
    u64::from(dest - super::HEADER)
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_unix_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_monotonic_time_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .try_into()
        .unwrap()
}
