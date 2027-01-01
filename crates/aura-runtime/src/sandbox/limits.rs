//! What a sandboxed call may use, and how it can end.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Trap {
    /// The trap cut to a size that crosses in one message. The caller does
    /// it too: it cannot rely on the process.
    pub(super) fn bounded(mut self) -> Self {
        self.frames.truncate(100);
        for text in [&mut self.code, &mut self.message, &mut self.path] {
            shorten(text, 16 << 10);
        }
        for text in &mut self.frames {
            shorten(text, 1 << 10);
        }
        self
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
/// Cuts `text` to at most `most` bytes, between two characters.
pub(super) fn shorten(text: &mut String, most: usize) {
    if text.len() > most {
        let end = (0..=most)
            .rev()
            .find(|end| text.is_char_boundary(*end))
            .unwrap_or(0);
        text.truncate(end);
    }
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
    host: Option<Host>,
    port: Option<u16>,
}

/// A place to connect to, in one form for each: names ignore case and a
/// final dot, and an IP address is a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    host: Host,
    port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Host {
    Ip(IpAddr),
    Name(String),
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
        let (host, port) = entry.rsplit_once(':').ok_or_else(bad)?;
        // A star stands for a whole host. `*.example.com` would look like it
        // worked and match nothing.
        Ok(Self {
            host: match host {
                "*" => None,
                host => Some(Host::parse(host).ok_or_else(bad)?),
            },
            port: match port {
                "*" => None,
                port => Some(parse_port(port).ok_or_else(bad)?),
            },
        })
    }

    /// Whether the rule covers `address`, as the program wrote it. A rule for
    /// a name does not cover the addresses the name stands for.
    pub fn allows(&self, address: &Address) -> bool {
        self.port.is_none_or(|allowed| allowed == address.port)
            && self
                .host
                .as_ref()
                .is_none_or(|allowed| *allowed == address.host)
    }
}

impl Address {
    /// `host:port`. None for anything the system could read another way than
    /// a rule does.
    pub fn parse(address: &str) -> Option<Self> {
        let (host, port) = address.rsplit_once(':')?;
        Some(Self {
            host: Host::parse(host)?,
            port: parse_port(port)?,
        })
    }

    /// The addresses to try. Only a name is looked up.
    pub fn resolve(&self) -> std::io::Result<Vec<SocketAddr>> {
        match &self.host {
            Host::Ip(address) => Ok(vec![SocketAddr::new(*address, self.port)]),
            Host::Name(name) => Ok((name.as_str(), self.port).to_socket_addrs()?.collect()),
        }
    }
}

impl Host {
    /// A name, an IPv4 address, or an IPv6 address in brackets.
    fn parse(host: &str) -> Option<Self> {
        if let Some(rest) = host.strip_prefix('[') {
            let address = rest.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?;
            return Some(Self::Ip(address.into()));
        }
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            return Some(Self::Ip(address.into()));
        }
        let name = host.strip_suffix('.').unwrap_or(host);
        let label = |label: &str| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        };
        // The system reads a name that ends in a number, such as `127.1`, as
        // an address.
        let last = name.rsplit('.').next().unwrap_or(name);
        let number = last.starts_with(|first: char| first.is_ascii_digit())
            && (last.bytes().all(|byte| byte.is_ascii_digit())
                || last.starts_with("0x")
                || last.starts_with("0X"));
        (name.len() <= 253 && name.split('.').all(label) && !number)
            .then(|| Self::Name(name.to_ascii_lowercase()))
    }
}

fn parse_port(port: &str) -> Option<u16> {
    let digits = port.bytes().all(|byte| byte.is_ascii_digit());
    port.parse().ok().filter(|port| digits && *port != 0)
}

/// Checks the name of an environment variable a call keeps.
pub fn check_variable(name: &str) -> Result<String, Failure> {
    let loader = name.starts_with("LD_") || name.starts_with("DYLD_");
    // These two are harmless, and the process starts with them anyway.
    let library_path = matches!(name, "LD_LIBRARY_PATH" | "DYLD_LIBRARY_PATH");
    if name.is_empty() || name.contains(['=', '\0']) {
        return Err(Failure::Invalid(format!(
            "`{name}` in `env` is not the name of an environment variable"
        )));
    }
    if loader && !library_path {
        return Err(Failure::Invalid(format!(
            "`{name}` in `env` cannot be used: it can load code into the process before its \
             limits hold"
        )));
    }
    Ok(name.to_string())
}

#[cfg(test)]
#[path = "limits_tests.rs"]
mod tests;
