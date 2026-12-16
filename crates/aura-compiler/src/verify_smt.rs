//! The external SMT solver that `aura verify` talks to (checkpoint D1).
//!
//! The verifier writes SMT-LIB 2 text to Z3 or cvc5 on standard input and
//! reads one answer per query. Nothing is linked into the compiler. The
//! solver is `AURA_SMT_SOLVER` when it is set, else `z3`, else `cvc5`, found
//! first in the `solver` folder next to the `aura` executable, where release
//! archives put the pinned Z3, then on `PATH` (ADR-0225).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The environment variable that names the solver to run.
pub const SOLVER_ENV: &str = "AURA_SMT_SOLVER";

/// The solver families the verifier knows how to drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolverKind {
    Z3,
    Cvc5,
}

/// A solver program found on this machine.
#[derive(Clone, Debug)]
pub struct SolverCommand {
    pub kind: SolverKind,
    pub program: PathBuf,
}

impl SolverCommand {
    /// The solver to run: `explicit` when given, else `AURA_SMT_SOLVER`,
    /// else `z3` or `cvc5` on `PATH`. A value is a program name or a path;
    /// its file name decides whether it is driven as Z3 or as cvc5.
    pub fn find(explicit: Option<&str>) -> Result<Self, String> {
        let from_env = std::env::var(SOLVER_ENV).ok();
        Self::find_in(explicit, from_env.as_deref(), &search_path())
    }

    /// `find` with `AURA_SMT_SOLVER` and `PATH` given.
    pub fn find_in(
        explicit: Option<&str>,
        from_env: Option<&str>,
        path: &std::ffi::OsStr,
    ) -> Result<Self, String> {
        let requested = explicit.or(from_env.filter(|value| !value.is_empty()));
        if let Some(requested) = requested {
            let program = resolve_program(requested, path).ok_or_else(|| {
                format!("SMT solver `{requested}` was not found; install Z3 or cvc5, or set {SOLVER_ENV} to its path")
            })?;
            let kind = kind_of(&program).ok_or_else(|| {
                format!("`{requested}` is not a supported SMT solver; use Z3 or cvc5")
            })?;
            return Ok(Self { kind, program });
        }
        [("z3", SolverKind::Z3), ("cvc5", SolverKind::Cvc5)]
            .into_iter()
            .find_map(|(name, kind)| resolve_program(name, path).map(|program| Self { kind, program }))
            .ok_or_else(|| {
                format!("no SMT solver found; install Z3 or cvc5 on PATH, or set {SOLVER_ENV} to its path")
            })
    }

    /// The second solver of a cross-check: `explicit` when given, else the
    /// other one of Z3 and cvc5, found on `PATH`.
    pub fn second(&self, explicit: Option<&str>) -> Result<Self, String> {
        self.second_in(explicit, &search_path())
    }

    /// `second` with `PATH` given.
    pub fn second_in(
        &self,
        explicit: Option<&str>,
        path: &std::ffi::OsStr,
    ) -> Result<Self, String> {
        if explicit.is_some() {
            return Self::find_in(explicit, None, path);
        }
        let other = match self.kind {
            SolverKind::Z3 => "cvc5",
            SolverKind::Cvc5 => "z3",
        };
        Self::find_in(Some(other), None, path).map_err(|_| {
            format!("`--cross-check` asks a second solver, and `{other}` was not found on PATH; install it, or name one with `--cross-solver <path>`")
        })
    }

    /// The solver's version line, for reports and the proof cache key.
    pub fn version(&self) -> String {
        let flag = "--version";
        Command::new(&self.program)
            .arg(flag)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|text| text.lines().next().map(str::trim).map(str::to_string))
            .unwrap_or_else(|| "unknown version".to_string())
    }
}

/// The folder next to the `aura` executable that release archives ship the
/// pinned solver in.
pub const BUNDLED_SOLVER_DIR: &str = "solver";

/// The directories searched for a solver by name: the bundled solver
/// folder next to the running executable (and next to the file a link to
/// it points at), then `PATH`.
fn search_path() -> std::ffi::OsString {
    let exe = std::env::current_exe().ok();
    let resolved = exe.as_ref().and_then(|exe| exe.canonicalize().ok());
    with_bundled(
        [exe.as_deref(), resolved.as_deref()],
        &std::env::var_os("PATH").unwrap_or_default(),
    )
}

/// `path` with the bundled solver folder beside each of `executables`
/// that has one put first.
pub fn with_bundled(executables: [Option<&Path>; 2], path: &std::ffi::OsStr) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for exe in executables.into_iter().flatten() {
        let Some(dir) = exe.parent().map(|dir| dir.join(BUNDLED_SOLVER_DIR)) else {
            continue;
        };
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.extend(std::env::split_paths(path));
    std::env::join_paths(dirs).unwrap_or_else(|_| path.to_os_string())
}

fn kind_of(program: &Path) -> Option<SolverKind> {
    let name = program.file_stem()?.to_str()?.to_ascii_lowercase();
    if name.starts_with("z3") {
        Some(SolverKind::Z3)
    } else if name.starts_with("cvc5") {
        Some(SolverKind::Cvc5)
    } else {
        None
    }
}

fn resolve_program(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let program = Path::new(name);
    if program.components().count() > 1 {
        return program.is_file().then(|| program.to_path_buf());
    }
    // A Windows program file carries the `.exe` extension the name leaves out.
    let with_extension = cfg!(windows).then(|| format!("{name}.exe"));
    std::env::split_paths(path)
        .flat_map(|dir| {
            [
                Some(dir.join(name)),
                with_extension.as_ref().map(|name| dir.join(name)),
            ]
        })
        .flatten()
        .find(|candidate| candidate.is_file())
}

/// What the solver said about one query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SatResult {
    Sat,
    Unsat,
    /// The solver gave up or ran out of time.
    Unknown,
}

/// How much longer than its own time limit a solver may take to answer
/// before it is stopped: Z3 does not always keep to its limit on string
/// queries.
pub const WATCHDOG_MARGIN_MS: u64 = 2_000;

/// A running solver process.
pub struct Solver {
    child: Child,
    stdin: ChildStdin,
    /// The lines the solver prints, read on a thread of their own so a
    /// solver that never answers cannot block the verifier.
    lines: Receiver<std::io::Result<String>>,
    /// How long one answer may take before the process is killed.
    patience: Duration,
    marker: u64,
    /// The answer being read, when a command was sent and its answer is
    /// not complete yet.
    pending: Option<Pending>,
    /// Whether a write to the process or a read from it found it gone.
    stopped: bool,
}

/// An answer being read: the line that ends it, when the watchdog stops
/// waiting for it, and what came so far.
struct Pending {
    marker: String,
    deadline: Instant,
    output: String,
}

/// Z3 resource units for each millisecond of a time limit. A limit is a
/// budget of Z3's deterministic resource count (`:rlimit`), so a check the
/// solver gives up on gives up on every machine. About 4 million units take
/// a second on a 2026 x86-64 laptop.
pub const RLIMIT_PER_MS: u64 = 4_000;

/// How many times a time limit the wall clock may run before Z3 is stopped
/// regardless of its budget. It catches a machine much slower than the
/// budget assumes, and the few queries, mostly over bit-vectors, whose
/// work barely moves Z3's resource count: those still end on the clock,
/// and a longer clock lets them grow until memory runs out.
pub const WALL_CLOCK_FACTOR: u64 = 2;

/// The wall-clock limit that stands behind a time limit of `timeout_ms`.
pub fn wall_clock_ms(kind: SolverKind, timeout_ms: u64) -> u64 {
    match kind {
        SolverKind::Z3 => timeout_ms.saturating_mul(WALL_CLOCK_FACTOR),
        SolverKind::Cvc5 => timeout_ms,
    }
}

/// The options that set the limit of the next checks to `timeout_ms`: for
/// Z3 a resource budget and a wall-clock backstop.
pub fn limit_options(kind: SolverKind, timeout_ms: u64) -> String {
    match kind {
        SolverKind::Z3 => format!(
            "(set-option :rlimit {})\n(set-option :timeout {})\n",
            timeout_ms.saturating_mul(RLIMIT_PER_MS),
            wall_clock_ms(kind, timeout_ms)
        ),
        SolverKind::Cvc5 => String::new(),
    }
}

impl Solver {
    /// Starts `command` with a per-query limit of `timeout_ms`.
    pub fn start(command: &SolverCommand, timeout_ms: u64) -> Result<Self, String> {
        Self::start_seeded(command, timeout_ms, 0)
    }

    /// Starts `command` as [`Solver::start`] does, with Z3's random seeds
    /// at `seed`. The stability report (ADR-0244) asks again with other
    /// seeds; every other run uses seed 0.
    pub fn start_seeded(
        command: &SolverCommand,
        timeout_ms: u64,
        seed: u32,
    ) -> Result<Self, String> {
        let mut process = Command::new(&command.program);
        match command.kind {
            SolverKind::Z3 => {
                process.args(["-in", "-smt2"]);
            }
            SolverKind::Cvc5 => {
                process.args([
                    "--lang=smt2",
                    "--incremental",
                    "--produce-models",
                    &format!("--tlimit-per={timeout_ms}"),
                ]);
            }
        }
        let mut child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                format!(
                    "could not start SMT solver `{}`: {error}",
                    command.program.display()
                )
            })?;
        let stdin = child.stdin.take().expect("piped solver stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped solver stdout"));
        let (sender, lines) = std::sync::mpsc::channel();
        // The thread ends at the end of the output, which killing the
        // process brings, or once nobody listens. A line that is not
        // text is reported and the reading goes on.
        std::thread::spawn(move || loop {
            let mut line = String::new();
            let read = stdout.read_line(&mut line);
            let more = !matches!(read, Ok(0));
            if sender.send(read.map(|_| line)).is_err() || !more {
                break;
            }
        });
        let mut solver = Self {
            child,
            stdin,
            lines,
            patience: Duration::from_millis(
                wall_clock_ms(command.kind, timeout_ms) + WATCHDOG_MARGIN_MS,
            ),
            marker: 0,
            pending: None,
            stopped: false,
        };
        let mut setup = String::from("(set-option :print-success false)\n");
        if command.kind == SolverKind::Z3 {
            setup.push_str("(set-option :produce-models true)\n");
            // Fixed seeds and a resource budget in place of wall-clock
            // time make the answers the same on every machine.
            setup.push_str(&format!(
                "(set-option :smt.random_seed {seed})\n(set-option :sat.random_seed {seed})\n"
            ));
            setup.push_str(&limit_options(command.kind, timeout_ms));
        }
        setup.push_str("(set-logic ALL)\n");
        solver.send(&setup)?;
        Ok(solver)
    }

    /// Writes commands that print nothing.
    pub fn send(&mut self, text: &str) -> Result<(), String> {
        let written = self
            .stdin
            .write_all(format!("{text}\n").as_bytes())
            .and_then(|()| self.stdin.flush());
        written.map_err(|error| {
            let ended = self.ended();
            format!("the SMT solver stopped: {error}{ended}")
        })
    }

    /// Whether the process was found gone: it closed its input or its
    /// output. Nothing more can be asked of it, whether or not it has
    /// finished exiting.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// Records that the process is gone, and says how it ended when that
    /// is known: ` (exit status: 3)`, or nothing.
    fn ended(&mut self) -> String {
        self.stopped = true;
        self.exit_status()
            .map_or(String::new(), |status| format!(" ({status})"))
    }

    /// Sends `text`, then reads everything the solver prints for it.
    /// `None` when the solver did not answer in time: the watchdog then
    /// kills it, and it counts as stopped.
    fn exchange(&mut self, text: &str) -> Result<Option<String>, String> {
        self.begin(text)?;
        loop {
            if let Some(answer) = self.poll(self.patience)? {
                return Ok(answer);
            }
        }
    }

    /// Sends `text` and a marker to wait for, without waiting.
    fn begin(&mut self, text: &str) -> Result<(), String> {
        self.marker += 1;
        let marker = format!("aura-done-{}", self.marker);
        self.send(&format!("{text}\n(echo \"{marker}\")"))?;
        self.pending = Some(Pending {
            marker,
            deadline: Instant::now() + self.patience,
            output: String::new(),
        });
        Ok(())
    }

    /// Reads the answer `begin` asked for, for at most `wait`. `None` while
    /// it is not complete, `Some(None)` when the watchdog stopped the
    /// solver, and `Some(Some(answer))` once it is.
    fn poll(&mut self, wait: Duration) -> Result<Option<Option<String>>, String> {
        let mut pending = self.pending.take().expect("an answer was asked for");
        let until = pending.deadline.min(Instant::now() + wait);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Err(RecvTimeoutError::Timeout) if Instant::now() < pending.deadline => {
                    self.pending = Some(pending);
                    return Ok(None);
                }
                Err(RecvTimeoutError::Timeout) => {
                    let _ = self.child.kill();
                    self.stopped = true;
                    return Ok(Some(None));
                }
                // The reader stops at the end of the output.
                read => read
                    .unwrap_or_else(|_| Ok(String::new()))
                    .map_err(|error| format!("could not read the SMT solver's answer: {error}"))?,
            };
            if line.is_empty() {
                let ended = self.ended();
                return Err(format!("the SMT solver exited before answering{ended}"));
            }
            if line.trim().trim_matches('"') == pending.marker {
                return Ok(Some(Some(pending.output)));
            }
            pending.output.push_str(&line);
        }
    }

    /// How the solver process ended, once it has: its exit code or the
    /// signal that stopped it. `None` while it still runs. A solver that
    /// closed its output is given a moment to finish exiting.
    pub fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        for _ in 0..50 {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => return None,
            }
        }
        None
    }

    /// Runs `(check-sat)`.
    pub fn check(&mut self) -> Result<SatResult, String> {
        let answer = self.exchange("(check-sat)")?;
        verdict(answer)
    }

    /// Starts `(check-sat)` without waiting for the answer, which
    /// [`Solver::poll_check`] reads.
    pub fn start_check(&mut self) -> Result<(), String> {
        self.begin("(check-sat)")
    }

    /// The answer to the query [`Solver::start_check`] started, once it
    /// is there: waits for it at most `wait`.
    pub fn poll_check(&mut self, wait: Duration) -> Result<Option<SatResult>, String> {
        self.poll(wait)?.map(verdict).transpose()
    }
}

/// What the answer to a `(check-sat)` says. `None` is no answer: the
/// watchdog stopped the solver.
fn verdict(answer: Option<String>) -> Result<SatResult, String> {
    let Some(answer) = answer else {
        return Ok(SatResult::Unknown);
    };
    let answer = answer.trim();
    // A query stopped at the time limit answers `unknown`, after an
    // error that says so. Z3's limit can also cancel a `push` or an
    // `assert` sent before the query, under load, and then it answers
    // for a different set of facts: that answer is not trusted either.
    if answer.contains("canceled") {
        return Ok(SatResult::Unknown);
    }
    if answer.contains("(error") {
        return Err(format!("the SMT solver refused a query: {answer}"));
    }
    Ok(match answer.lines().last().map(str::trim) {
        Some("unsat") => SatResult::Unsat,
        Some("sat") => SatResult::Sat,
        _ => SatResult::Unknown,
    })
}

impl Solver {
    /// The model's value of each term, after a `sat` answer, as the solver
    /// printed them. `None` when the solver gives no model.
    pub fn values(&mut self, terms: &[String]) -> Option<Vec<String>> {
        if terms.is_empty() {
            return Some(Vec::new());
        }
        let answer = self
            .exchange(&format!("(get-value ({}))", terms.join(" ")))
            .ok()??;
        if answer.contains("(error") {
            return None;
        }
        parse_values(&answer, terms.len())
    }
}

impl Drop for Solver {
    fn drop(&mut self) {
        let _ = self.stdin.write_all(b"(exit)\n");
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Splits a `get-value` answer `((t1 v1) (t2 v2))` into its values.
fn parse_values(answer: &str, count: usize) -> Option<Vec<String>> {
    let items = parse_sexpr_list(answer.trim())?;
    let values = items
        .into_iter()
        .map(|item| {
            let pair = parse_sexpr_list(&item)?;
            (pair.len() == 2).then(|| pair[1].clone())
        })
        .collect::<Option<Vec<_>>>()?;
    (values.len() == count).then_some(values)
}

/// The top-level items of a parenthesized list.
fn parse_sexpr_list(text: &str) -> Option<Vec<String>> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for ch in inner.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.checked_sub(1)?;
                current.push(ch);
                if depth == 0 {
                    items.push(std::mem::take(&mut current).trim().to_string());
                }
            }
            ch if ch.is_whitespace() && depth == 0 => {
                if !current.trim().is_empty() {
                    items.push(std::mem::take(&mut current).trim().to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        items.push(current.trim().to_string());
    }
    Some(items)
}

/// Renders a solver integer value such as `(- 5)` as `-5`, and a
/// floating-point value such as `(fp #b0 #b01111111111 #x0000000000000)`
/// as the float it stands for.
pub fn render_int(value: &str) -> String {
    let value = value.trim();
    if let Some(float) = render_float(value) {
        return float;
    }
    if let Some(inner) = value
        .strip_prefix("(-")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        format!("-{}", inner.trim())
    } else {
        value.to_string()
    }
}

/// A solver `FloatingPoint` value as a float, when it is one.
fn render_float(value: &str) -> Option<String> {
    if let Some(special) = value.strip_prefix("(_ ") {
        let name = special.split_whitespace().next()?;
        return Some(
            match name {
                "+zero" => "0.0",
                "-zero" => "-0.0",
                "+oo" => "inf",
                "-oo" => "-inf",
                "NaN" => "nan",
                _ => return None,
            }
            .to_string(),
        );
    }
    let fields = parse_sexpr_list(value)?;
    let [head, sign, exponent, significand] = fields.as_slice() else {
        return None;
    };
    if head != "fp" {
        return None;
    }
    let bits = |field: &str| -> Option<(u64, u32)> {
        if let Some(binary) = field.strip_prefix("#b") {
            Some((u64::from_str_radix(binary, 2).ok()?, binary.len() as u32))
        } else {
            let hex = field.strip_prefix("#x")?;
            Some((u64::from_str_radix(hex, 16).ok()?, hex.len() as u32 * 4))
        }
    };
    let (sign, _) = bits(sign)?;
    let (exponent, exponent_width) = bits(exponent)?;
    let (significand, significand_width) = bits(significand)?;
    // A very large or very small value reads better with an exponent than
    // as hundreds of digits.
    let plain = |size: f64| size == 0.0 || (1e-5..1e16).contains(&size) || !size.is_finite();
    let rendered = match (exponent_width, significand_width) {
        (11, 52) => {
            let value = f64::from_bits(sign << 63 | exponent << 52 | significand);
            if plain(value.abs()) {
                value.to_string()
            } else {
                format!("{value:e}")
            }
        }
        (8, 23) => {
            let value = f32::from_bits((sign << 31 | exponent << 23 | significand) as u32);
            if plain(f64::from(value.abs())) {
                value.to_string()
            } else {
                format!("{value:e}")
            }
        }
        _ => return None,
    };
    Some(rendered)
}
