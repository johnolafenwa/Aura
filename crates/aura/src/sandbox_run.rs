//! `aura run --sandbox`: a whole program in a process of its own, under the
//! limits the command and the `[sandbox]` section of `Aura.toml` give
//! (ADR-0315).

use std::path::{Path, PathBuf};
use std::process;

use aura_compiler::diag::Diagnostic;
use aura_compiler::mir_runtime::{sandboxed_program, SandboxedProgram};
use aura_compiler::sandbox::limits::{
    check_variable, parse_memory, parse_time, resolve_path, Failure, Limits, NetRule,
};
use serde_json::json;

use super::{print_usage_and_exit, source_diagnostics, DiagnosticFormat, Input};

/// The limits as they are written, on the command line or in `Aura.toml`. A
/// key that is not given leaves its limit out. The last two come only from
/// the command: they say how far the person trusts the package.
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
    package_grants: bool,
    allow_ffi: bool,
}

/// The limits of a run, checked, and whether it may load C libraries.
pub(super) struct Sandbox {
    pub(super) limits: Limits,
    pub(super) allow_ffi: bool,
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
            // Both `--memory 1GB` and `--memory=1GB`.
            let (name, joined) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (arg.as_str(), None),
            };
            if let Some(once) = match name {
                "--memory" => Some(&mut settings.memory),
                "--cpu" => Some(&mut settings.cpu),
                "--wall" => Some(&mut settings.wall),
                _ => None,
            } {
                let value = joined.or_else(|| args.next());
                // Of two sizes, either could be the one that was meant.
                if once.is_some() || value.is_none() {
                    print_usage_and_exit(2);
                }
                *once = value;
                continue;
            }
            if let Some(list) = match name {
                "--read" => Some(&mut settings.read),
                "--write" => Some(&mut settings.write),
                "--net" => Some(&mut settings.net),
                "--env" => Some(&mut settings.env),
                _ => None,
            } {
                let value = joined.or_else(|| args.next());
                let value = value.unwrap_or_else(|| print_usage_and_exit(2));
                list.get_or_insert_default().push(value);
                continue;
            }
            match arg.as_str() {
                "--sandbox" => {}
                "--allow-partial" => settings.allow_partial = Some(true),
                "--package-grants" => settings.package_grants = true,
                "--allow-ffi" => settings.allow_ffi = true,
                _ => kept.push(arg),
            }
        }
        (Some(settings), kept)
    }

    /// The `[sandbox]` section of the nearest `Aura.toml` above `path`. Its
    /// paths start from the manifest's directory.
    fn of_package(path: &Path) -> Result<Self, Diagnostic> {
        // The package of the file a link leads to, as the compiler finds it.
        // Source from standard input may name no file.
        let start = path
            .canonicalize()
            .or_else(|_| std::path::absolute(path))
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

    /// Takes out what the package asks for beyond the least a sandbox gives,
    /// and names it. Its limits stay: they only take more away.
    fn take_grants(&mut self) -> Vec<&'static str> {
        let mut asked = Vec::new();
        for (name, list) in [
            ("read", &mut self.read),
            ("write", &mut self.write),
            ("net", &mut self.net),
            ("env", &mut self.env),
        ] {
            if list.take().is_some_and(|list| !list.is_empty()) {
                asked.push(name);
            }
        }
        if self.allow_partial.take() == Some(true) {
            asked.push("allow_partial");
        }
        asked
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
                let paths = list(value)?;
                if paths.iter().any(String::is_empty) {
                    return Err(error(&format!("a path in `{key}` is empty")));
                }
                let join = |path: &String| directory.join(path).to_string_lossy().into_owned();
                Ok(Some(paths.iter().map(join).collect()))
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
    /// What the package asks to reach counts only when the command says so:
    /// the package may be what the person does not trust. `cache` holds the
    /// programs `aura` built.
    pub(super) fn limits(self, path: &Path, cache: Option<&Path>) -> Result<Sandbox, Diagnostic> {
        let mut package = Self::of_package(path)?;
        if !self.package_grants {
            let asked = package.take_grants();
            if !asked.is_empty() {
                eprintln!(
                    "aura: the package's `[sandbox]` section also asks for `{}`, which this run \
                     does not give; add `--package-grants` to give it",
                    asked.join("`, `")
                );
            }
        }
        let allow_ffi = self.allow_ffi;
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
        let limits = Limits {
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
            env: self
                .env
                .or(package.env)
                .unwrap_or_default()
                .iter()
                .map(|name| check_variable(name))
                .collect::<Result<_, _>>()
                .map_err(invalid)?,
            allow_partial: self
                .allow_partial
                .or(package.allow_partial)
                .unwrap_or_default(),
        };
        if let Some(cache) = cache.and_then(|cache| cache.canonicalize().ok()) {
            let holds =
                |path: &&String| cache.starts_with(path) || Path::new(path).starts_with(&cache);
            if let Some(path) = limits.write.iter().find(holds) {
                return Err(Diagnostic::coded(
                    "AU2152",
                    format!(
                        "`{path}` in `write` cannot be used: `{}` is there, where `aura` keeps \
                         the programs it built, and the next run would start a changed one",
                        cache.display()
                    ),
                )
                .with_help("name a directory that only this program uses"));
            }
        }
        Ok(Sandbox { limits, allow_ffi })
    }
}

/// Refuses a program that brings C libraries or assembly, unless the command
/// allows them.
pub(super) fn check_native_code(sandbox: &Sandbox, brings_some: bool) -> Result<(), Diagnostic> {
    if !brings_some || sandbox.allow_ffi {
        return Ok(());
    }
    Err(Diagnostic::coded(
        "AU2152",
        "the program loads C libraries or assembly, which can run code before the sandbox's \
         limits hold",
    )
    .with_help("add `--allow-ffi` if you trust that code"))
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
    sandbox: Sandbox,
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
    check_native_code(&sandbox, program.loads_native_code())?;
    let body = serde_json::to_vec(&program).expect("a program is plain data");
    start(sandbox.limits, &body, None, Vec::new())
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
            source_diagnostics::json_outcome(serde_json::Value::Null);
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
    use aura_compiler::sandbox::supervisor::{run, Launch, Reply, Stop};
    use aura_compiler::sandbox::wire::{Start, Target};

    let start = Start {
        target: Target::Program,
        limits,
    };
    let launch = Launch {
        executable,
        arguments,
    };
    let never = Stop::new().map_err(|error| stopped(error.to_string()))?;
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
