//! What a sandboxed call may use, and how it can end.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The least memory a call can be limited to. Below it the function could
/// not start: its own stack takes this much.
const LEAST_MEMORY: u64 = 1 << 20;

/// The limits of one call, checked: sizes are bytes, times nanoseconds, and
/// paths absolute with every link in them followed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub memory: Option<u64>,
    pub cpu: Option<u64>,
    pub wall: Option<u64>,
    pub read: Vec<String>,
    pub write: Vec<String>,
    /// The places the caller connects to for the call.
    #[serde(skip)]
    pub net: Vec<NetRule>,
    /// The names of the environment variables the process keeps.
    #[serde(skip)]
    pub env: Vec<String>,
    #[serde(skip)]
    pub allow_partial: bool,
}

/// How a sandboxed call failed. The variants are those of `sandbox.Error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Trapped(Trap),
    OutOfMemory,
    OutOfCpu,
    TimedOut,
    Exited(i64),
    Crashed(i64),
    Unsupported {
        limit: String,
        reason: String,
    },
    Invalid(String),
    Failed(String),
    /// The task that made the call was cancelled. The caller never sees it.
    Cancelled,
}

/// The parts of a trap, as `control.Trap` holds them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trap {
    pub code: String,
    pub message: String,
    pub path: String,
    pub line: i64,
    pub column: i64,
    pub frames: Vec<String>,
}

impl Failure {
    pub fn unsupported(limit: &str, reason: impl Into<String>) -> Self {
        Failure::Unsupported {
            limit: limit.to_string(),
            reason: reason.into(),
        }
    }
}

/// `done`, with an error told as what the sandbox process cannot do.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn attempt<T>(what: &str, done: std::io::Result<T>) -> Result<T, Failure> {
    match done {
        Ok(value) => Ok(value),
        Err(error) => Err(Failure::Failed(format!(
            "the sandbox process cannot {what}: {error}"
        ))),
    }
}

/// The bytes a size such as `256MB` names. `KB`, `MB` and `GB` are powers of
/// 1000, `KiB`, `MiB` and `GiB` powers of 1024, and a bare number is bytes.
pub fn parse_memory(text: &str) -> Result<u64, Failure> {
    let bad = || {
        Failure::Invalid(format!(
            "`{text}` is not a memory size; write a number and a unit, such as `256MB`"
        ))
    };
    let trimmed = text.trim();
    let digits = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let number: u64 = trimmed[..digits].parse().map_err(|_| bad())?;
    let unit: u64 = match trimmed[digits..].trim_start() {
        "" | "B" => 1,
        "KB" => 1_000,
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return Err(bad()),
    };
    let bytes = number.checked_mul(unit).ok_or_else(bad)?;
    if bytes < LEAST_MEMORY {
        return Err(Failure::Invalid(format!(
            "`{text}` is too little memory; the least is `1MiB`"
        )));
    }
    // Half the address space is more than any system maps.
    if bytes > i64::MAX as u64 {
        return Err(bad());
    }
    Ok(bytes)
}

/// The nanoseconds a time such as `500ms` or `2s` names, for the places that
/// hold a limit as text.
pub fn parse_time(name: &str, text: &str) -> Result<u64, Failure> {
    let trimmed = text.trim();
    let digits = trimmed
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let unit: i128 = match &trimmed[digits..] {
        "ms" => 1_000_000,
        "s" => 1_000_000_000,
        "m" => 60_000_000_000,
        "h" => 3_600_000_000_000,
        _ => 0,
    };
    match trimmed[..digits].parse::<u64>() {
        Ok(number) if unit > 0 => check_time(name, i128::from(number) * unit),
        _ => Err(Failure::Invalid(format!(
            "`{text}` is not a time; write a whole number and a unit, such as `500ms`, `2s` or \
             `1m`"
        ))),
    }
}

/// The nanoseconds of a time limit.
pub fn check_time(name: &str, nanoseconds: i128) -> Result<u64, Failure> {
    if nanoseconds <= 0 {
        return Err(Failure::Invalid(format!(
            "the `{name}` limit must be more than zero"
        )));
    }
    // More than 290 years is no limit.
    Ok(u64::try_from(nanoseconds)
        .unwrap_or(u64::MAX)
        .min(i64::MAX as u64))
}

/// The file or directory `path` names now, as an absolute path with no links
/// in it. A path that names nothing is refused: the system attaches the right
/// to a file that exists, and a silent miss would be hard to find.
pub fn resolve_path(name: &str, path: &str) -> Result<String, Failure> {
    let resolved = std::fs::canonicalize(Path::new(path)).map_err(|error| {
        Failure::Invalid(format!(
            "`{path}` in `{name}` cannot be used: {error}; name a file or directory that exists"
        ))
    })?;
    resolved.into_os_string().into_string().map_err(|_| {
        Failure::Invalid(format!(
            "`{path}` in `{name}` leads to a path that is not UTF-8"
        ))
    })
}

/// One entry of `net`: a host, or any, and a port, or any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRule {
    host: Option<String>,
    port: Option<u16>,
}

impl NetRule {
    pub fn parse(entry: &str) -> Result<Self, Failure> {
        let bad = || {
            Failure::Invalid(format!(
                "`{entry}` in `net` is not `host:port`; write a name and a port, such as \
                 `api.example.com:443`, or `*` for any host or port"
            ))
        };
        if entry == "*" {
            return Ok(Self {
                host: None,
                port: None,
            });
        }
        let (host, port) = split_address(entry).ok_or_else(bad)?;
        let port = match port {
            "*" => None,
            port => Some(port.parse().map_err(|_| bad())?),
        };
        // A star stands for a whole host. `*.example.com` would look like it
        // worked and match nothing.
        if host != "*" && host.contains('*') {
            return Err(bad());
        }
        Ok(Self {
            host: (host != "*").then(|| canonical_host(host)),
            port,
        })
    }

    /// Whether the rule covers `address`, as the program wrote it. A rule for
    /// a name does not cover the addresses the name stands for.
    pub fn allows(&self, address: &str) -> bool {
        let Some((host, port)) = split_address(address) else {
            return false;
        };
        let Ok(port) = port.parse::<u16>() else {
            return false;
        };
        self.port.is_none_or(|allowed| allowed == port)
            && self
                .host
                .as_ref()
                .is_none_or(|allowed| *allowed == canonical_host(host))
    }
}

/// `host:port` in two. An IPv6 host is in brackets, which stay out.
fn split_address(address: &str) -> Option<(&str, &str)> {
    let (host, port) = address.rsplit_once(':')?;
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.strip_suffix(']')?,
        None if host.contains(':') => return None,
        None => host,
    };
    (!host.is_empty() && !port.is_empty()).then_some((host, port))
}

/// One spelling for each host: names ignore case and a final dot, and an
/// address has one short form.
fn canonical_host(host: &str) -> String {
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        return address.to_string();
    }
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
