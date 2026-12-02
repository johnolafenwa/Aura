//! Command-line scheduling and reporting for spec mutation testing.

use aura_mutate::{classify_statuses, generate, select, Mutant, Outcome, Selection, OPERATOR_IDS};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Options {
    selection: Selection,
    paths: Vec<PathBuf>,
    max: Option<usize>,
    jobs: usize,
    seed: u64,
    timeout_ms: u64,
    json: bool,
    tests: bool,
    min_score: Option<f64>,
}

impl Options {
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut result = Self {
            selection: Selection::default(),
            paths: Vec::new(),
            max: None,
            jobs: std::thread::available_parallelism().map_or(1, usize::from),
            seed: 0,
            timeout_ms: 10_000,
            json: false,
            tests: false,
            min_score: None,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} requires a value"));
            match arg.as_str() {
                "--mutate" => {}
                "--all-functions" => result.selection.all_functions = true,
                "--mutate-tests" => result.tests = true,
                "--operators" => {
                    let names = value()?;
                    for name in names.split(',') {
                        if !OPERATOR_IDS.contains(&name) {
                            return Err(format!(
                                "unknown operator `{name}` (choose from {})",
                                OPERATOR_IDS.join(", ")
                            ));
                        }
                        result.selection.operators.push(name.to_owned());
                    }
                }
                "--function" => {
                    let name = value()?;
                    if name.is_empty() {
                        return Err("--function requires a nonempty name".into());
                    }
                    result.selection.function = Some(name);
                }
                "--max-mutants" => {
                    result.max = Some(value()?.parse().map_err(|_| "invalid --max-mutants")?);
                }
                "--jobs" => {
                    result.jobs = value()?.parse().map_err(|_| "invalid --jobs")?;
                    if result.jobs == 0 {
                        return Err("--jobs must be positive".into());
                    }
                }
                "--seed" => result.seed = value()?.parse().map_err(|_| "invalid --seed")?,
                "--timeout" => {
                    result.timeout_ms = value()?.parse().map_err(|_| "invalid --timeout")?;
                    if result.timeout_ms == 0 {
                        return Err("--timeout must be positive".into());
                    }
                }
                "--format" => match value()?.as_str() {
                    "json" => result.json = true,
                    "human" => result.json = false,
                    _ => return Err("--format accepts human or json".into()),
                },
                "--min-score" => {
                    let minimum = value()?.parse().map_err(|_| "invalid --min-score")?;
                    if !(0.0..=100.0).contains(&minimum) {
                        return Err("--min-score must be between 0 and 100".into());
                    }
                    result.min_score = Some(minimum);
                }
                "--" => {
                    result.paths.extend(args.map(PathBuf::from));
                    break;
                }
                _ if arg.starts_with('-') => return Err(format!("unknown option `{arg}`")),
                _ => result.paths.push(PathBuf::from(arg)),
            }
        }
        if result.paths.is_empty() {
            result.paths.push(".".into());
        }
        for path in &mut result.paths {
            let source = path.join("src");
            if source.is_dir() {
                *path = source;
            }
        }
        Ok(result)
    }
}

struct Input {
    source: String,
    path: PathBuf,
    package: Option<PackageInput>,
}

struct PackageInput {
    snapshot: PathBuf,
    relative_path: PathBuf,
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("aura-mutate-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ignored_dir(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".git" | ".aura" | "target" | "node_modules")
    )
}

fn copy_tree(source: &Path, destination: &Path) -> io::Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if kind.is_dir() && !ignored_dir(&entry.file_name()) && !destination.starts_with(&from) {
            copy_tree(&from, &to)?;
        } else if kind.is_file() {
            fs::copy(from, to)?;
        }
    }
    Ok(())
}

fn use_workspace_lockfile(package: &Path, copy: &Path) -> io::Result<()> {
    for root in package.ancestors().skip(1) {
        let path = root.join("Aura.toml");
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let manifest = contents
            .parse::<toml::Table>()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let members = manifest
            .get("workspace")
            .and_then(|workspace| workspace.get("members"))
            .and_then(toml::Value::as_array);
        if let Some(members) = members {
            let contains_package = members
                .iter()
                .filter_map(toml::Value::as_str)
                .any(|member| {
                    aura_compiler::host_path::canonicalize(root.join(member))
                        .is_ok_and(|member| member == package)
                });
            if contains_package {
                let workspace_lock = root.join("Aura.lock");
                let package_lock = copy.join("Aura.lock");
                if workspace_lock.is_file() {
                    fs::copy(workspace_lock, package_lock)?;
                } else if package_lock.is_file() {
                    fs::remove_file(package_lock)?;
                }
                break;
            }
        }
    }
    Ok(())
}

// Keep sibling or other external path dependencies resolvable from the copy.
// Paths contained in the package already resolve inside its copy.
fn copy_package(source: &Path, destination: &Path) -> Result<(), String> {
    copy_tree(source, destination)
        .map_err(|error| format!("could not copy {}: {error}", source.display()))?;
    use_workspace_lockfile(source, destination).map_err(|error| {
        format!(
            "could not copy the lockfile for {}: {error}",
            source.display()
        )
    })?;
    let manifest_path = destination.join("Aura.toml");
    let contents = fs::read_to_string(&manifest_path).map_err(|error| error.to_string())?;
    let mut manifest = contents.parse::<toml::Table>().map_err(|error| {
        format!(
            "could not read {}: {error}",
            source.join("Aura.toml").display()
        )
    })?;
    let mut changed = false;
    if let Some(dependencies) = manifest
        .get_mut("dependencies")
        .and_then(toml::Value::as_table_mut)
    {
        for (_, dependency) in dependencies.iter_mut() {
            if let Some(path) = dependency.get_mut("path") {
                if let Some(name) = path.as_str().filter(|name| Path::new(name).is_relative()) {
                    let absolute = source.join(name);
                    if let Ok(absolute) = aura_compiler::host_path::canonicalize(&absolute) {
                        if !absolute.starts_with(source) {
                            *path = toml::Value::String(absolute.to_string_lossy().into_owned());
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    if changed {
        fs::write(&manifest_path, manifest.to_string()).map_err(|error| error.to_string())?;
    }
    Ok(())
}

struct CommandOutput {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

fn run_bounded(
    command: &mut Command,
    scratch: &Path,
    stdin: Option<&str>,
    timeout: Duration,
) -> io::Result<Option<CommandOutput>> {
    let io = Scratch::new(scratch)?;
    let stdout = io.0.join("stdout");
    let stderr = io.0.join("stderr");
    command
        .stdout(File::create(&stdout)?)
        .stderr(File::create(&stderr)?);
    if let Some(text) = stdin {
        let input = io.0.join("stdin");
        fs::write(&input, text)?;
        command.stdin(File::open(input)?);
    } else {
        command.stdin(std::process::Stdio::null());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Solver descendants inherit this group and share the wall deadline.
        command.process_group(0);
    }
    let started = Instant::now();
    let mut child = command.spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= timeout {
            #[cfg(unix)]
            if let Ok(pid) = libc::pid_t::try_from(child.id()) {
                // SAFETY: the child created this process group. It is still
                // owned by this Child and has not been reaped.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
            #[cfg(windows)]
            let _ = Command::new("taskkill")
                .args(["/PID", &child.id().to_string(), "/T", "/F"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5).min(timeout.saturating_sub(started.elapsed())));
    };
    Ok(Some(CommandOutput {
        status,
        stdout: String::from_utf8_lossy(&fs::read(stdout)?).into_owned(),
        stderr: String::from_utf8_lossy(&fs::read(stderr)?).into_owned(),
    }))
}

fn verify_result(output: &CommandOutput, function: &str) -> Result<Outcome, String> {
    if let Ok(report) = serde_json::from_str::<Value>(&output.stdout) {
        if !matches!(report["schema_version"].as_u64(), Some(1 | 2)) {
            return Err("unsupported aura verify JSON schema".into());
        }
        let obligations = report["obligations"]
            .as_array()
            .ok_or("missing verify obligations")?;
        let checks: Vec<_> = obligations
            .iter()
            .filter(|obligation| obligation["function"].as_str() == Some(function))
            .map(|obligation| obligation["status"].as_str().unwrap_or_default())
            .collect();
        if !checks.is_empty() || output.status.success() {
            return Ok(classify_statuses(checks));
        }
        return Ok(Outcome::Undecided);
    }
    if let Ok(report) = serde_json::from_str::<Value>(&output.stderr) {
        if !matches!(report["schema_version"].as_u64(), Some(1 | 2)) {
            return Err("unsupported aura verify diagnostic schema".into());
        }
        if let Some(diagnostic) = report["diagnostics"]
            .as_array()
            .and_then(|entries| entries.first())
        {
            return match diagnostic["code"].as_str() {
                Some("AU5103") => Err(diagnostic["message"]
                    .as_str()
                    .unwrap_or("solver unavailable")
                    .into()),
                Some("AU4035") => Ok(Outcome::Undecided),
                Some(_) => Ok(Outcome::Invalid),
                None => Err("missing aura verify diagnostic code".into()),
            };
        }
    }
    Err(format!(
        "aura verify exited {}: {}",
        output.status,
        output.stderr.trim()
    ))
}

struct Verifier<'a> {
    executable: &'a Path,
    scratch: &'a Path,
    timeout: Duration,
}

impl Verifier<'_> {
    fn command(&self) -> Command {
        let mut command = Command::new(self.executable);
        if aura_compiler::is_offline_mode() {
            command.arg("--offline");
        }
        command
    }

    fn verify(
        &self,
        copies: &mut BTreeMap<PathBuf, Scratch>,
        input: &Input,
        source: &str,
        function: &str,
    ) -> Result<Outcome, String> {
        let verification_path = if let Some(package) = &input.package {
            // The public verifier can write Aura.lock. Give each worker a
            // private copy to keep concurrent processes off the same lockfile.
            use std::collections::btree_map::Entry;
            let copy = match copies.entry(package.snapshot.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let scratch = Scratch::new(self.scratch).map_err(|error| error.to_string())?;
                    copy_tree(&package.snapshot, &scratch.0.join("package")).map_err(|error| {
                        format!("could not copy package for verification: {error}")
                    })?;
                    entry.insert(scratch)
                }
            };
            copy.0.join("package").join(&package.relative_path)
        } else {
            input.path.clone()
        };
        let mut command = self.command();
        command.args([
            "verify",
            "--no-cache",
            "--format",
            "json",
            "--function",
            function,
            "--must-verify",
            function,
            "--timeout",
            &self.timeout.as_millis().to_string(),
            "--stdin",
        ]);
        command.arg(verification_path);
        match run_bounded(&mut command, self.scratch, Some(source), self.timeout)
            .map_err(|error| format!("could not run aura verify: {error}"))?
        {
            Some(output) => verify_result(&output, function),
            None => Ok(Outcome::Undecided),
        }
    }

    fn tests(&self, input: &Input, source: &str) -> Result<Option<&'static str>, String> {
        let Some(package) = input
            .package
            .as_ref()
            .filter(|package| package.snapshot.join("tests").is_dir())
        else {
            return Ok(None);
        };
        let scratch = Scratch::new(self.scratch).map_err(|error| error.to_string())?;
        let copy = scratch.0.join("package");
        copy_tree(&package.snapshot, &copy)
            .map_err(|error| format!("could not copy package for tests: {error}"))?;
        fs::write(copy.join(&package.relative_path), source).map_err(|error| error.to_string())?;
        let mut command = self.command();
        command.current_dir(copy).args(["test", "--format", "json"]);
        let tests = run_bounded(&mut command, self.scratch, None, Duration::from_secs(180))
            .map_err(|error| format!("could not run aura test: {error}"))?;
        let Some(tests) = tests else {
            return Ok(Some("undecided"));
        };
        if let Ok(report) = serde_json::from_str::<Value>(&tests.stdout) {
            if report["summary"]["failed"]
                .as_u64()
                .is_some_and(|failed| failed > 0)
            {
                return Ok(Some("killed"));
            }
            if tests.status.success()
                && report["summary"]["passed"]
                    .as_u64()
                    .is_some_and(|passed| passed > 0)
            {
                return Ok(Some("passed"));
            }
        }
        Ok(Some("undecided"))
    }
}

fn map_parallel<T: Sync, R: Send>(
    jobs: usize,
    items: &[T],
    work: impl Fn(&mut BTreeMap<PathBuf, Scratch>, &T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut rows = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs.min(items.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut copies = BTreeMap::new();
                    let mut results = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            break;
                        };
                        results.push((index, work(&mut copies, item)));
                    }
                    results
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>()
    });
    rows.sort_unstable_by_key(|(index, _)| *index);
    rows.into_iter().map(|(_, row)| row).collect()
}

struct ResultRow {
    outcome: Outcome,
    tests: Option<&'static str>,
    original_proved: bool,
}

fn prepare(
    options: &Options,
    scratch: &Path,
) -> Result<(BTreeMap<PathBuf, Input>, Vec<Mutant>), String> {
    let paths = crate::collect_aura_source_paths(&options.paths)?;
    if paths.is_empty() {
        return Err("no Aura source files found".into());
    }
    let mut inputs = BTreeMap::new();
    let mut copies = BTreeMap::<PathBuf, PathBuf>::new();
    let mut mutants = Vec::new();
    let mut seen = BTreeSet::new();
    for path in paths {
        let absolute = aura_compiler::host_path::canonicalize(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if !seen.insert(absolute.clone()) {
            continue;
        }
        let source =
            fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let found = generate(&path, &source, &options.selection)
            .map_err(|error| error.render_with_source(&path.display().to_string(), &source))?;
        if found.is_empty() {
            continue;
        }
        let package = absolute
            .ancestors()
            .skip(1)
            .find(|parent| parent.join("Aura.toml").is_file())
            .map(Path::to_path_buf);
        let package = if let Some(root) = package {
            let snapshot = if let Some(copy) = copies.get(&root) {
                copy.clone()
            } else {
                let copy = scratch.join(format!("package-{}", copies.len()));
                copy_package(&root, &copy)?;
                copies.insert(root.clone(), copy.clone());
                copy
            };
            let relative_path = absolute
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .to_path_buf();
            Some(PackageInput {
                snapshot,
                relative_path,
            })
        } else {
            None
        };
        inputs.insert(
            path,
            Input {
                source,
                path: absolute,
                package,
            },
        );
        mutants.extend(found);
    }
    Ok((inputs, mutants))
}

fn execute(options: Options) -> Result<i32, String> {
    let scratch = Scratch::new(&std::env::temp_dir()).map_err(|error| error.to_string())?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let verifier = Verifier {
        executable: &executable,
        scratch: &scratch.0,
        timeout: Duration::from_millis(options.timeout_ms),
    };
    let (inputs, mut mutants) = prepare(&options, &scratch.0)?;
    select(&mut mutants, options.max, options.seed);

    let targets: Vec<_> = mutants
        .iter()
        .map(|mutant| (mutant.path.clone(), mutant.function.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let checks = map_parallel(options.jobs, &targets, |copies, (path, function)| {
        let input = &inputs[path];
        verifier.verify(copies, input, &input.source, function)
    });
    let baseline: BTreeMap<_, _> = targets
        .into_iter()
        .zip(checks.into_iter().collect::<Result<Vec<_>, _>>()?)
        .collect();
    if let Some(((path, function), _)) = baseline
        .iter()
        .find(|(_, outcome)| **outcome == Outcome::Invalid)
    {
        return Err(format!(
            "original source {} does not compile for `{function}`",
            path.display()
        ));
    }

    let rows = map_parallel(options.jobs, &mutants, |copies, mutant| {
        let original_proved =
            baseline[&(mutant.path.clone(), mutant.function.clone())] == Outcome::Survived;
        let input = &inputs[&mutant.path];
        let source = mutant.apply(&input.source);
        let mut outcome = verifier.verify(copies, input, &source, &mutant.function)?;
        if !original_proved && outcome != Outcome::Invalid {
            outcome = Outcome::Undecided;
        }
        let tests = if options.tests && outcome == Outcome::Survived {
            verifier.tests(input, &source)?
        } else {
            None
        };
        if tests == Some("passed") {
            outcome = Outcome::EquivalentSuspect;
        }
        Ok(ResultRow {
            outcome,
            tests,
            original_proved,
        })
    })
    .into_iter()
    .collect::<Result<Vec<_>, String>>()?;
    let rows: Vec<_> = mutants.iter().zip(rows).collect();
    let count = |outcome| {
        rows.iter()
            .filter(|(_, row)| row.outcome == outcome)
            .count()
    };
    let killed = count(Outcome::Killed);
    let equivalent = count(Outcome::EquivalentSuspect);
    let survived = count(Outcome::Survived) + equivalent;
    let invalid = count(Outcome::Invalid);
    let undecided = count(Outcome::Undecided);
    let score = (killed + survived != 0).then(|| killed as f64 / (killed + survived) as f64);
    if options.json {
        let mutations: Vec<_> = rows
            .iter()
            .map(|(mutant, row)| {
                let mut value = json!(mutant);
                value["outcome"] = json!(row.outcome);
                value["tests"] = json!(row.tests);
                value["original_proved"] = json!(row.original_proved);
                value
            })
            .collect();
        println!(
            "{}",
            json!({
                "schema_version": 1,
                "summary": {
                    "mutants": rows.len(), "killed": killed, "survived": survived,
                    "invalid": invalid, "undecided": undecided, "equivalent_suspect": equivalent,
                    "score": score,
                },
                "mutants": mutations,
            })
        );
    } else {
        for (mutant, row) in &rows {
            if matches!(row.outcome, Outcome::Survived | Outcome::EquivalentSuspect) {
                println!(
                    "{}:{}:{}: {} in {} ({})",
                    mutant.path.display(),
                    mutant.line,
                    mutant.column,
                    mutant.operator,
                    mutant.function,
                    if row.outcome == Outcome::Survived {
                        "survived"
                    } else {
                        "equivalent-suspect"
                    }
                );
                println!("  {:?} -> {:?}", mutant.original, mutant.replacement);
                for clause in &mutant.ensures {
                    println!("  ensures {clause}");
                }
                println!("  {}", mutant.hint);
                if let Some(tests) = row.tests {
                    println!("  tests: {tests}");
                }
            }
        }
        let score = score.map_or_else(
            || "unscored".into(),
            |score| format!("{:.2}%", score * 100.0),
        );
        println!("mutation score {score}: {killed} killed, {survived} survived ({equivalent} equivalent suspects), {invalid} invalid, {undecided} undecided");
    }
    Ok(i32::from(options.min_score.is_some_and(|minimum| {
        score.unwrap_or(0.0) * 100.0 < minimum
    })))
}

// Values of ordinary verify options are never interpreted as mutation flags.
pub(crate) fn requested(args: &[String]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mutate" => return true,
            "--stdin" | "--" => return false,
            "--format" | "--solver" | "--timeout" | "--function" | "--deny" | "--must-verify"
            | "--cross-solver" | "--target" => {
                args.next();
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn run(args: Vec<String>) -> i32 {
    match Options::parse(args) {
        Ok(options) => execute(options).unwrap_or_else(|error| {
            eprintln!("aura verify --mutate: {error}");
            1
        }),
        Err(error) => {
            eprintln!("aura verify --mutate: {error}");
            2
        }
    }
}
