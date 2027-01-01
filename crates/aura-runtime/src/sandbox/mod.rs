//! `sandbox.run` and `aura run --sandbox`: Aura code in a process of its own,
//! under limits the operating system enforces (ADR-0315).
//!
//! The caller starts its own program again. The new process reads what to
//! run from a socket, gives up every right the call does not grant, and only
//! then runs the function. The caller watches time and memory from outside,
//! makes the network connections it allows, and reads the result back. The
//! caller trusts nothing the process sends once the function has started.
//!
//! `codec` carries the values, `limits` holds what a call may use, `host`
//! is the operation both ways of running a program call, `wire` has the
//! messages, `supervisor` is the caller's side with `output` and `guard`,
//! and `child` the new process, which `linux` and `macos` lock down.

pub mod codec;
pub mod host;
pub mod limits;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod child;
#[cfg(all(coverage, any(target_os = "linux", target_os = "macos")))]
mod coverage;
#[cfg(target_os = "macos")]
mod guard;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod output;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod supervisor;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod wire;
