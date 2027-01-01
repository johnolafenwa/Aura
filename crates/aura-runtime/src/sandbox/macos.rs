//! What macOS enforces: a Seatbelt profile holds the files, the network and
//! other processes. Memory is held only in part: the caller watches what the
//! process really uses and ends it when that goes over.

use std::ffi::{c_char, c_int, CStr, CString};
use std::fmt::Write;
use std::io;
use std::os::fd::RawFd;
use std::process::Child;

use super::limits::{attempt, Failure, Limits};

/// The caller has to look: the system refuses nothing at the limit.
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

fn usage_of(process: c_int) -> io::Result<Option<Usage>> {
    // SAFETY: both calls fill the values given.
    unsafe {
        let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
        if libc::proc_pid_rusage(
            process,
            libc::RUSAGE_INFO_V4,
            (&mut usage as *mut libc::rusage_info_v4).cast(),
        ) != 0
        {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::ESRCH) => Ok(None),
                _ => Err(error),
            };
        }
        // The times count ticks of the processor's clock.
        let mut scale = Timebase { numer: 0, denom: 0 };
        mach_timebase_info(&mut scale);
        let ticks = u128::from(usage.ri_user_time) + u128::from(usage.ri_system_time);
        Ok(Some(Usage {
            cpu: (ticks * u128::from(scale.numer) / u128::from(scale.denom.max(1))) as u64,
            memory: usage.ri_phys_footprint,
        }))
    }
}

/// What `child` has used. None when it has ended.
pub fn usage(child: &Child) -> io::Result<Option<Usage>> {
    usage_of(child.id() as c_int)
}

/// Whether this system can hold a call to `limits`, asked before anything
/// starts.
pub fn check(limits: &Limits) -> Result<(), Failure> {
    if limits.memory.is_some() && !limits.allow_partial {
        return Err(Failure::unsupported(
            "memory",
            "macOS cannot stop every allocation at the limit; the sandbox ends a process soon \
             after it goes over, which `allow_partial=true` accepts",
        ));
    }
    Ok(())
}

/// Closes what the process inherited, apart from the standard streams and
/// `kept`.
pub fn close_descriptors_except(kept: RawFd) -> io::Result<()> {
    // The limit on descriptors says nothing of those that are open: it may
    // have been higher when they were opened. So the system lists them.
    loop {
        let size = std::mem::size_of::<libc::proc_fdinfo>();
        // SAFETY: with no room to fill, the system answers with the room it
        // needs. The list then has room for a few more.
        let needed = unsafe { list_descriptors(std::ptr::null_mut(), 0)? };
        let mut open = Vec::<libc::proc_fdinfo>::with_capacity(needed / size + 32);
        // SAFETY: the system fills whole entries, up to the room given.
        unsafe {
            let filled = list_descriptors(open.as_mut_ptr(), open.capacity() * size)?;
            open.set_len(filled / size);
        }
        open.retain(|entry| entry.proc_fd > 2 && entry.proc_fd != kept);
        if open.is_empty() {
            return Ok(());
        }
        for entry in &open {
            // SAFETY: the process has just begun, so nothing owns these yet.
            unsafe { libc::close(entry.proc_fd) };
        }
    }
}

unsafe fn list_descriptors(list: *mut libc::proc_fdinfo, room: usize) -> io::Result<usize> {
    let filled = libc::proc_pidinfo(
        libc::getpid(),
        libc::PROC_PIDLISTFDS,
        0,
        list.cast(),
        room as c_int,
    );
    // Zero is an error here.
    match usize::try_from(filled) {
        Ok(filled) if filled > 0 => Ok(filled),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Gives up every right the call does not grant.
pub fn lock_down(limits: &Limits) -> Result<(), Failure> {
    attempt("turn off core files", set_limit(libc::RLIMIT_CORE, 0))?;
    attempt(
        "limit descriptors",
        set_limit(libc::RLIMIT_NOFILE, MOST_DESCRIPTORS),
    )?;
    if let Some(cpu) = limits.cpu {
        // The caller watches the time closely. This holds if it cannot.
        let seconds = cpu.div_ceil(1_000_000_000) + 2;
        // The first gives a signal that names the reason.
        attempt(
            "limit CPU time",
            set_limits(libc::RLIMIT_CPU, seconds, seconds + 1),
        )?;
    }
    apply_profile(limits)
}

/// Sets both values of a limit, without raising either.
fn set_limit(resource: c_int, value: u64) -> io::Result<()> {
    set_limits(resource, value, value)
}

fn set_limits(resource: c_int, soft: u64, hard: u64) -> io::Result<()> {
    // SAFETY: plain system calls that read and write the value given.
    unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(resource, &mut limit) != 0 {
            return Err(io::Error::last_os_error());
        }
        limit.rlim_max = hard.min(limit.rlim_max);
        limit.rlim_cur = soft.min(limit.rlim_max);
        if libc::setrlimit(resource, &limit) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The caller watches the memory, so the process has nothing to set.
///
/// `RLIMIT_AS` would count address space, and the system's allocator
/// reserves hundreds of megabytes of that at times it chooses, without using
/// them. About one correct call in 170 failed on macOS 15 for that reason.
pub fn limit_memory(_limit: u64) -> Result<(), Failure> {
    Ok(())
}

/// What every process gets: the system's own libraries and settings, which
/// hold nothing of the user's. Everything not allowed is refused.
///
/// The names of files and their sizes stay visible, as on Linux. Of the
/// system's settings a process sees what describes the processor and the
/// system's version, not its name, its connections or other processes.
///
/// The default leaves out the three below it. The first would show the
/// arguments and the environment of the caller.
const PROFILE: &str = r#"(version 1)
(deny default)
(deny process-info*)
(deny iokit-get-properties)
(deny nvram*)
(allow file-read-metadata)
(allow sysctl-read
  (sysctl-name-prefix "hw.")
  (sysctl-name-prefix "machdep.cpu.")
  (sysctl-name "kern.argmax")
  (sysctl-name "kern.maxfilesperproc")
  (sysctl-name "kern.osproductversion")
  (sysctl-name "kern.osrelease")
  (sysctl-name "kern.ostype")
  (sysctl-name "kern.osversion")
  (sysctl-name "kern.version")
  (sysctl-name "kern.usrstack64")
  (sysctl-name "sysctl.proc_cputype")
  (sysctl-name "vm.loadavg"))
(allow signal (target self))
(allow process-info-pidinfo (target self))
(allow process-info-rusage (target self))
(allow file-read*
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
/// where the call may write. It makes files and directories only: a link it
/// leaves would lead whoever reads there next to a file it never had, and
/// opening a pipe it leaves would wait forever. A later rule wins.
const KEPT: &str = "(deny file-write-mode file-write-owner file-write-flags file-write-times \
                    file-write-setugid file-write-xattr file-write-acl file-link)\n\
                    (deny file-write-create (require-not (require-any \
                    (vnode-type REGULAR-FILE) (vnode-type DIRECTORY))))\n";

/// The profile for `limits`. A path is a parameter, never part of the text.
///
/// The caller followed every link in the paths. The system compares names,
/// so a path that leads elsewhere by now is refused.
fn profile(limits: &Limits) -> Result<(String, Vec<(String, String)>), Failure> {
    let mut text = PROFILE.to_string();
    let mut parameters = Vec::new();
    for (writes, name, paths) in [
        (false, "READ", &limits.read),
        (true, "WRITE", &limits.write),
    ] {
        for (index, path) in paths.iter().enumerate() {
            let what = format!("open `{path}`");
            let resolved = attempt(&what, std::fs::canonicalize(path))?;
            if resolved.as_os_str() != path.as_str() {
                return attempt(&what, Err(io::Error::other("it leads elsewhere now")));
            }
            let directory = attempt(&what, std::fs::symlink_metadata(path))?.is_dir();
            // The right to a file is to its contents. Removing it or putting
            // another in its place takes the right to its directory.
            let (operations, reach) = match (writes, directory) {
                (false, true) => ("file-read*", "subpath"),
                (false, false) => ("file-read*", "literal"),
                (true, true) => ("file-read* file-write*", "subpath"),
                (true, false) => ("file-read* file-write-data", "literal"),
            };
            let name = format!("{name}{index}");
            let _ = writeln!(text, "(allow {operations} ({reach} (param \"{name}\")))");
            parameters.push((name, path.clone()));
        }
    }
    text.push_str(KEPT);
    Ok((text, parameters))
}

fn apply_profile(limits: &Limits) -> Result<(), Failure> {
    let (text, parameters) = profile(limits)?;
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
                "sandbox",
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
        let root = std::env::temp_dir().join(format!("aura-profile-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let file = root.join("a\")(allow default)");
        std::fs::write(&file, "").unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let name = |path: &std::path::Path| path.to_str().unwrap().to_string();
        let limits = |read| Limits {
            read: vec![read],
            write: vec![name(&root), name(&file)],
            ..Limits::default()
        };
        let (text, parameters) = profile(&limits(name(&file))).unwrap();
        assert!(!text.contains("allow default") && !text.contains("aura-profile"));
        for rule in [
            "(allow file-read* (literal (param \"READ0\")))",
            "(allow file-read* file-write* (subpath (param \"WRITE0\")))",
            "(allow file-read* file-write-data (literal (param \"WRITE1\")))",
        ] {
            assert!(text.contains(rule), "{rule}");
        }
        assert!(text.ends_with(KEPT));
        assert_eq!(parameters[1], ("WRITE0".to_string(), name(&root)));
        // Names that changed since the caller looked.
        for changed in [name(&link), name(&root.join("gone"))] {
            assert!(profile(&limits(changed)).is_err());
        }
        std::fs::remove_dir_all(&root).unwrap();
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
