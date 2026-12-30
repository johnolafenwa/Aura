//! `aura run --sandbox`: a whole program in a process of its own, under the
//! limits the command and the `[sandbox]` section of `Aura.toml` give
//! (ADR-0315).

use std::path::{Path, PathBuf};
use std::process;

use aura_compiler::diag::Diagnostic;
use aura_compiler::mir_runtime::{sandboxed_program, SandboxedProgram};
use aura_compiler::sandbox::limits::{
    parse_memory, parse_time, resolve_path, Failure, Limits, NetRule,
};
use serde_json::{json, Value as JsonValue};

use super::{print_usage_and_exit, source_diagnostics, DiagnosticFormat, Input};

/// The limits as they are written, on the command line or in `Aura.toml`. A
/// key that is not given leaves its limit out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    memory: Option<String>,
    cpu: Option<String>,
    wall: Option<String>,
    read: Option<Vec<String>>,
    write: Option<Vec<String>>,
    net: Option<Vec<String>>,
    env: Option<Vec<String>>,
    allow_partial: Option<bool>,
}

impl Settings {
    /// Takes `--sandbox` and its limits out of the arguments of `aura run`
    /// before `--`. None when the run is not sandboxed.
    pub(super) fn take(args: Vec<String>) -> (Option<Self>, Vec<String>) {
        if !args.iter().any(|arg| arg == "--sandbox") {
            return (None, args);
        }
        let mut settings = Self::default();
        let mut kept = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().unwrap_or_else(|| print_usage_and_exit(2));
            match arg.as_str() {
                "--sandbox" => {}
                "--memory" => settings.memory = Some(value()),
                "--cpu" => settings.cpu = Some(value()),
                "--wall" => settings.wall = Some(value()),
                "--read" => settings.read.get_or_insert_default().push(value()),
                "--write" => settings.write.get_or_insert_default().push(value()),
                "--net" => settings.net.get_or_insert_default().push(value()),
                "--env" => settings.env.get_or_insert_default().push(value()),
                "--allow-partial" => settings.allow_partial = Some(true),
                _ => kept.push(arg),
            }
        }
        (Some(settings), kept)
    }

    /// The `[sandbox]` section of the nearest `Aura.toml` above `path`. Its
    /// paths start from the manifest's directory.
    fn of_package(path: &Path) -> Result<Self, Diagnostic> {
        let start = std::path::absolute(path)
            .map_err(|error| Diagnostic::coded("AU2152", error.to_string()))?;
        for directory in start.ancestors().skip(1) {
            let manifest = directory.join("Aura.toml");
            let text = match std::fs::read_to_string(&manifest) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(section_error(&manifest, &error.to_string())),
            };
            return Self::from_manifest(&manifest, &text);
        }
        Ok(Self::default())
    }

    fn from_manifest(manifest: &Path, text: &str) -> Result<Self, Diagnostic> {
        let error = |message: &str| section_error(manifest, message);
        let mut table = text
            .strip_prefix('\u{feff}')
            .unwrap_or(text)
            .parse::<toml::Table>()
            .map_err(|failure| error(failure.message()))?;
        let mut settings = Self::default();
        let Some(section) = table.remove("sandbox") else {
            return Ok(settings);
        };
        let toml::Value::Table(section) = section else {
            return Err(error("`sandbox` is not a section"));
        };
        let directory = manifest.parent().unwrap_or(Path::new("."));
        for (key, value) in section {
            let text = |value: toml::Value| match value {
                toml::Value::String(text) => Ok(Some(text)),
                _ => Err(error(&format!("`{key}` takes text"))),
            };
            let list = |value: toml::Value| {
                value
                    .try_into::<Vec<String>>()
                    .map_err(|_| error(&format!("`{key}` takes a list of text")))
            };
            let paths = |value| {
                list(value).map(|paths| {
                    Some(
                        paths
                            .iter()
                            .map(|path| directory.join(path).to_string_lossy().into_owned())
                            .collect(),
                    )
                })
            };
            match key.as_str() {
                "memory" => settings.memory = text(value)?,
                "cpu" => settings.cpu = text(value)?,
                "wall" => settings.wall = text(value)?,
                "read" => settings.read = paths(value)?,
                "write" => settings.write = paths(value)?,
                "net" => settings.net = Some(list(value)?),
                "env" => settings.env = Some(list(value)?),
                "allow_partial" => {
                    settings.allow_partial = Some(
                        value
                            .as_bool()
                            .ok_or_else(|| error("`allow_partial` takes `true` or `false`"))?,
                    )
                }
                _ => return Err(error(&format!("`{key}` is not a key of the section"))),
            }
        }
        Ok(settings)
    }

    /// The limits of a run: each one the command gives, else the package's.
    pub(super) fn limits(self, path: &Path) -> Result<Limits, Diagnostic> {
        let package = Self::of_package(path)?;
        let invalid = |failure: Failure| match failure {
            Failure::Invalid(message) => Diagnostic::coded("AU2152", message),
            other => Diagnostic::coded("AU2152", format!("{other:?}")),
        };
        let time = |name, text: Option<String>| {
            text.map(|text| parse_time(name, &text))
                .transpose()
                .map_err(invalid)
        };
        let paths = |name, paths: Option<Vec<String>>| {
            paths
                .unwrap_or_default()
                .iter()
                .map(|path| resolve_path(name, path))
                .collect::<Result<Vec<_>, _>>()
                .map_err(invalid)
        };
        Ok(Limits {
            memory: self
                .memory
                .or(package.memory)
                .map(|text| parse_memory(&text))
                .transpose()
                .map_err(invalid)?,
            cpu: time("cpu", self.cpu.or(package.cpu))?,
            wall: time("wall", self.wall.or(package.wall))?,
            read: paths("read", self.read.or(package.read))?,
            write: paths("write", self.write.or(package.write))?,
            net: self
                .net
                .or(package.net)
                .unwrap_or_default()
                .iter()
                .map(|entry| NetRule::parse(entry))
                .collect::<Result<_, _>>()
                .map_err(invalid)?,
            env: self.env.or(package.env).unwrap_or_default(),
            allow_partial: self
                .allow_partial
                .or(package.allow_partial)
                .unwrap_or_default(),
        })
    }
}

fn section_error(manifest: &Path, message: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU2152",
        format!(
            "invalid `[sandbox]` section in `{}`: {message}",
            manifest.display()
        ),
    )
    .with_note(
        "`[sandbox]` takes `memory`, `cpu`, `wall`, `read`, `write`, `net`, `env` and \
         `allow_partial`",
    )
}

/// Runs the program with the interpreter in a sandboxed process. Gives the
/// status to exit with.
pub(super) fn interpret(
    input: &Input,
    arguments: &[String],
    limits: Limits,
    format: DiagnosticFormat,
) -> Result<i32, Diagnostic> {
    let program = sandboxed_program(
        Path::new(&input.path),
        input.from_stdin.then_some(input.source.as_str()),
        arguments.to_vec(),
        json!({
            "path": input.path,
            "source": input.source,
            "json": format == DiagnosticFormat::Json,
            "warnings": source_diagnostics::held_warnings(),
        }),
    )?;
    let body = serde_json::to_vec(&program).expect("a program is plain data");
    start(limits, &body, None, Vec::new())
}

/// The other side of `interpret`: runs the program in the sandboxed process,
/// reports a trap as `aura run` does, and ends the process.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn run_program(program: SandboxedProgram) -> ! {
    let child = aura_compiler::sandbox::child::current().expect("the process is a sandbox");
    let report = program.report.clone();
    let text = |key: &str| report[key].as_str().unwrap_or_default();
    let format = if report["json"] == true {
        DiagnosticFormat::Json
    } else {
        DiagnosticFormat::Human
    };
    source_diagnostics::hold_warnings(
        serde_json::from_value(report["warnings"].clone()).unwrap_or_default(),
    );
    let sink = std::sync::Arc::new(|chunk: &str| super::write_stdout(chunk));
    child.finish_status(match program.run(sink) {
        Ok(output) => {
            source_diagnostics::json_outcome(JsonValue::Null);
            match output.value {
                super::Value::Int(code) => code.as_i128().unwrap_or(1) as i32,
                _ => 0,
            }
        }
        Err(error) => {
            super::emit_diagnostic(format, text("path"), text("source"), &error);
            1
        }
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn run_program(_program: SandboxedProgram) -> ! {
    unreachable!("this system starts no sandboxed process")
}

/// Runs a built program that can be its own sandbox. Gives the status to
/// exit with.
pub(super) fn launch(
    binary: &Path,
    arguments: &[String],
    limits: &Limits,
) -> Result<i32, Diagnostic> {
    start(
        limits.clone(),
        &[],
        Some(binary.to_path_buf()),
        arguments.to_vec(),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn start(
    limits: Limits,
    body: &[u8],
    executable: Option<PathBuf>,
    arguments: Vec<String>,
) -> Result<i32, Diagnostic> {
    use aura_compiler::sandbox::supervisor::{run, Launch, Reply};
    use aura_compiler::sandbox::wire::{Start, Target};

    let start = Start {
        target: Target::Program,
        limits,
    };
    let launch = Launch {
        executable,
        arguments,
    };
    let never = std::sync::atomic::AtomicBool::new(false);
    match run(&start, &[body], &launch, &never) {
        Ok(Reply::Status(status)) => Ok(status),
        Ok(Reply::Value(_)) => Err(stopped("the sandbox process sent a bad message")),
        // The program ended its own process.
        Err(Failure::Exited(status)) => Ok(status as i32),
        Err(failure) => Err(explain(failure)),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn start(
    _limits: Limits,
    _body: &[u8],
    _executable: Option<PathBuf>,
    _arguments: Vec<String>,
) -> Result<i32, Diagnostic> {
    Err(explain(Failure::unsupported(
        "sandbox",
        "this system has no sandbox yet; Linux and macOS do",
    )))
}

fn stopped(message: impl Into<String>) -> Diagnostic {
    Diagnostic::coded("AU4011", message)
}

fn explain(failure: Failure) -> Diagnostic {
    match failure {
        Failure::OutOfMemory => stopped("the program used more memory than its sandbox allows"),
        Failure::OutOfCpu => stopped("the program used more CPU time than its sandbox allows"),
        Failure::TimedOut => stopped("the program ran longer than its sandbox allows"),
        Failure::Crashed(signal) => stopped(format!("signal {signal} ended the program")),
        Failure::Unsupported { limit, reason } => {
            let error = stopped(format!("cannot enforce `{limit}`: {reason}"));
            if limit == "memory" {
                error.with_help("add `--allow-partial` to accept that")
            } else {
                error
            }
        }
        Failure::Invalid(message) | Failure::Failed(message) => stopped(message),
        // A program reports its own traps, and nothing cancels a run.
        Failure::Trapped(_) | Failure::Cancelled | Failure::Exited(_) => {
            stopped("the sandbox process sent a bad message")
        }
    }
}

/// Ends a run whose program did not start, or was stopped.
pub(super) fn fail(format: DiagnosticFormat, input: &Input, error: &Diagnostic) -> ! {
    super::emit_diagnostic(format, &input.path, &input.source, error);
    process::exit(1);
}

#[cfg(test)]
#[path = "sandbox_run_tests.rs"]
mod tests;
