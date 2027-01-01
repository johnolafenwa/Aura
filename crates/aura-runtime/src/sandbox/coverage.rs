//! What a sandboxed process ran, for a build that measures test coverage. The
//! process cannot open a file once it is locked down and ends without the
//! usual handlers, so it opens its file first and fills it at the end.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::sync::Mutex;

/// Where the measured programs write, with `%p` for the process.
pub const FILE_VARIABLE: &str = "LLVM_PROFILE_FILE";

/// The open file, and room for its content: a process that ran out of memory
/// gets no more.
static FILE: Mutex<Option<(File, Vec<u8>)>> = Mutex::new(None);

extern "C" {
    fn __llvm_profile_get_size_for_buffer() -> u64;
    fn __llvm_profile_write_buffer(buffer: *mut u8) -> libc::c_int;
}

pub fn open() {
    let pattern = std::env::var(FILE_VARIABLE).unwrap_or_default();
    if let Some((start, _)) = pattern.split_once("%p") {
        let path = format!("{start}sandbox-{}.profraw", std::process::id());
        // SAFETY: reads the size of the program's counters.
        let size = unsafe { __llvm_profile_get_size_for_buffer() };
        *FILE.lock().unwrap() = File::create(path)
            .ok()
            .map(|file| (file, vec![0; size as usize]));
        // A process that the caller stops still leaves a whole file.
        write();
    }
}

/// Writes the counters over the ones written before. Another thread that
/// ends the process does it for this one.
pub fn write() {
    let Ok(mut open) = FILE.try_lock() else {
        return;
    };
    let Some((file, data)) = open.as_mut() else {
        return;
    };
    // SAFETY: the buffer has the size the profile runtime asked for.
    unsafe {
        __llvm_profile_write_buffer(data.as_mut_ptr());
    }
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.write_all(data);
}
