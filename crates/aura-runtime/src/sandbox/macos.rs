//! What macOS enforces: a Seatbelt profile holds the files, the network and
//! other processes. Memory is held only in part. The system refuses most
//! new mappings past the limit, and the caller watches what the process
//! really uses and ends it when that goes over.

use std::ffi::{c_char, c_int, CStr, CString};
use std::fmt::Write;
use std::io;
use std::os::fd::RawFd;
use std::process::Child;

use super::limits::{Failure, Limits};

/// The caller has to look: some allocations are not refused at the limit.
pub const MEMORY_IS_WATCHED: bool = true;

/// The most descriptors a sandboxed process holds.
const MOST_DESCRIPTORS: u64 = 256;

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// Nanoseconds of CPU time over every thread.
    pub cpu: u64,
    /// Bytes of memory the process has to itself.
    pub memory: u64,
}

fn usage_of(process: c_int) -> Option<Usage> {
    // SAFETY: both calls fill the values given.
    unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        if libc::proc_pid_rusage(
            process,
            libc::RUSAGE_INFO_V4,
            (&mut usage as *mut libc::rusage_info_v4).cast(),
        ) != 0
        {
            return None;
        }
        // The times count ticks of the processor's clock.
        let mut scale = Timebase { numer: 0, denom: 0 };
        mach_timebase_info(&mut scale);
        let ticks = u128::from(usage.ri_user_time) + u128::from(usage.ri_system_time);
        Some(Usage {
            cpu: (ticks * u128::from(scale.numer) / u128::from(scale.denom.max(1))) as u64,
            memory: usage.ri_phys_footprint,
        })
    }
}

/// What `child` has used. None when it has ended.
pub fn usage(child: &Child) -> Option<Usage> {
    usage_of(child.id() as c_int)
}

/// Whether this system can hold a call to `limits`, asked before anything
/// starts.
pub fn check(limits: &Limits) -> Result<(), Failure> {
    if limits.memory.is_some() && !limits.allow_partial {
        return Err(Failure::unsupported(
            "memory",
            "macOS cannot stop every allocation at the limit; the sandbox ends a process soon \
             after it goes over, which `allow_partial=True` accepts",
        ));
    }
    Ok(())
}

/// Closes what the process inherited, apart from the standard streams and
/// `kept`.
pub fn close_descriptors_except(kept: RawFd) {
    // SAFETY: the process has just begun, so nothing owns these yet.
    unsafe {
        let last = libc::getdtablesize().min(1 << 16);
        for descriptor in 3..last {
            if descriptor != kept {
                libc::close(descriptor);
            }
        }
    }
}

/// Gives up every right the call does not grant.
pub fn lock_down(limits: &Limits) -> Result<(), Failure> {
    let failed = |what: &str, error: io::Error| {
        Failure::Failed(format!("cannot {what} in the sandbox process: {error}"))
    };
    set_limit(libc::RLIMIT_CORE, 0).map_err(|error| failed("turn off core files", error))?;
    set_limit(libc::RLIMIT_NOFILE, MOST_DESCRIPTORS)
        .map_err(|error| failed("limit descriptors", error))?;
    if let Some(cpu) = limits.cpu {
        // The caller watches the time closely. This holds if it cannot.
        set_limit(libc::RLIMIT_CPU, cpu.div_ceil(1_000_000_000) + 2)
            .map_err(|error| failed("limit CPU time", error))?;
    }
    apply_profile(limits)
}

fn set_limit(resource: c_int, value: u64) -> io::Result<()> {
    // SAFETY: plain system calls that read and write the value given.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(resource, &mut limit) != 0 {
            return Err(io::Error::last_os_error());
        }
        let value = value.min(limit.rlim_max);
        limit.rlim_cur = value;
        limit.rlim_max = value;
        if libc::setrlimit(resource, &limit) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Lets the process map `limit` bytes more than it has now. The caller
/// watches the rest.
pub fn limit_memory(limit: u64) -> Result<(), String> {
    let failed = |error: io::Error| format!("cannot limit memory in the sandbox process: {error}");
    // SAFETY: fills the value given with facts of this process.
    let mapped = unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_taskinfo>() as c_int;
        let filled = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            (&mut info as *mut libc::proc_taskinfo).cast(),
            size,
        );
        if filled != size {
            return Err(failed(io::Error::last_os_error()));
        }
        info.pti_virtual_size
    };
    set_limit(libc::RLIMIT_AS, mapped.saturating_add(limit)).map_err(failed)
}

/// What every process gets: the system's own libraries and settings, which
/// hold nothing of the user's. Everything not allowed is refused.
///
/// The names of files and their sizes stay visible, as on Linux.
const PROFILE: &str = r#"(version 1)
(deny default)
(allow file-read-metadata)
(allow sysctl-read)
(allow signal (target self))
(allow process-info-pidinfo (target self))
(allow process-info-rusage (target self))
(allow file-read*
  (literal "/")
  (literal "/dev/urandom")
  (literal "/dev/random")
  (literal "/dev/null")
  (subpath "/usr/lib")
  (subpath "/System/Library")
  (subpath "/System/Volumes/Preboot/Cryptexes/OS")
  (subpath "/usr/share/zoneinfo")
  (subpath "/usr/share/zoneinfo.default")
  (subpath "/private/var/db/timezone"))
(allow file-write-data (literal "/dev/null"))
"#;

/// Who may use a file, its times and its attributes stay as they are, even
/// where the call may write. A later rule wins.
const KEPT: &str = "(deny file-write-mode file-write-owner file-write-flags file-write-times \
                    file-write-setugid file-write-xattr file-link)\n";

/// The profile for `limits`. A path is a parameter, never part of the text.
fn profile(limits: &Limits) -> (String, Vec<(String, String)>) {
    let mut text = PROFILE.to_string();
    let mut parameters = Vec::new();
    for (operations, name, paths) in [
        ("file-read*", "READ", &limits.read),
        ("file-read* file-write*", "WRITE", &limits.write),
    ] {
        for (index, path) in paths.iter().enumerate() {
            let name = format!("{name}{index}");
            // `subpath` covers a file as well as all that a directory holds.
            let _ = writeln!(text, "(allow {operations} (subpath (param \"{name}\")))");
            parameters.push((name, path.clone()));
        }
    }
    text.push_str(KEPT);
    (text, parameters)
}

fn apply_profile(limits: &Limits) -> Result<(), Failure> {
    let (text, parameters) = profile(limits);
    let bad_path = |_| Failure::Failed("a path has a zero byte in it".to_string());
    let text = CString::new(text).map_err(bad_path)?;
    let parameters = parameters
        .into_iter()
        .flat_map(|(name, value)| [name, value])
        .map(CString::new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(bad_path)?;
    let mut pointers = parameters
        .iter()
        .map(|parameter| parameter.as_ptr())
        .collect::<Vec<_>>();
    pointers.push(std::ptr::null());
    // SAFETY: the profile and the parameters end with zero bytes, the list
    // ends with null, and the system fills `reason` when it fails.
    unsafe {
        let mut reason: *mut c_char = std::ptr::null_mut();
        if sandbox_init_with_parameters(text.as_ptr(), 0, pointers.as_ptr(), &mut reason) != 0 {
            let reason = if reason.is_null() {
                "no reason given".to_string()
            } else {
                CStr::from_ptr(reason).to_string_lossy().into_owned()
            };
            return Err(Failure::unsupported(
                "read",
                format!("macOS did not accept the sandbox profile: {reason}"),
            ));
        }
    }
    Ok(())
}

#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

extern "C" {
    fn mach_timebase_info(info: *mut Timebase) -> c_int;
    fn sandbox_init_with_parameters(
        profile: *const c_char,
        flags: u64,
        parameters: *const *const c_char,
        error: *mut *mut c_char,
    ) -> c_int;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_out_of_the_profile_text() {
        let limits = Limits {
            read: vec!["/tmp/a\")(allow default)".to_string()],
            write: vec!["/tmp/b".to_string()],
            ..Limits::default()
        };
        let (text, parameters) = profile(&limits);
        assert!(!text.contains("/tmp"));
        assert!(text.contains("(allow file-read* (subpath (param \"READ0\")))"));
        assert!(text.ends_with(KEPT));
        assert_eq!(parameters[1], ("WRITE0".to_string(), "/tmp/b".to_string()));
    }

    #[test]
    fn a_memory_limit_is_partial() {
        let mut limits = Limits {
            memory: Some(1 << 28),
            ..Limits::default()
        };
        assert!(matches!(
            check(&limits),
            Err(Failure::Unsupported { limit, .. }) if limit == "memory"
        ));
        limits.allow_partial = true;
        assert!(check(&limits).is_ok());
    }
}
