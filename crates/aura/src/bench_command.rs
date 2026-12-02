use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use aura_compiler::ast::{Item, Module, ParamMode, TypeRef, TypeRefKind};
use aura_compiler::Diagnostic;
use serde_json::{json, Value};

use super::{
    build_binary, collect_aura_source_paths, create_private_directory, is_none_type_ref,
    normalized_test_display_path, system_time_nanos, write_private_file, write_stdout,
};

const SAMPLE_COUNT: usize = 15;
const MAX_ITERATIONS: u64 = 1_048_576;

#[derive(Default)]
struct Options {
    inputs: Vec<PathBuf>,
    filter: Option<String>,
    json: bool,
    save: Option<String>,
    compare: Option<String>,
    threshold: Option<f64>,
}

impl Options {
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--" => {
                    options.inputs.extend(args.map(PathBuf::from));
                    break;
                }
                "--json" if !options.json => options.json = true,
                "-k" => options.filter = Some(read_option(&arg, &mut args, &options.filter)?),
                "--save" => options.save = Some(baseline_name(&arg, &mut args, &options.save)?),
                "--compare" => {
                    options.compare = Some(baseline_name(&arg, &mut args, &options.compare)?);
                }
                "--fail-threshold" => {
                    let raw = read_option(&arg, &mut args, &options.threshold)?;
                    options.threshold = Some(
                        raw.parse::<f64>()
                            .ok()
                            .filter(|value| value.is_finite() && *value >= 0.0)
                            .ok_or_else(|| {
                                format!("{arg} requires a finite nonnegative percent")
                            })?,
                    );
                }
                _ if arg.starts_with('-') => return Err(format!("unexpected option `{arg}`")),
                _ => options.inputs.push(PathBuf::from(arg)),
            }
        }
        if options.threshold.is_some() && options.compare.is_none() {
            return Err("--fail-threshold requires --compare".into());
        }
        if options.inputs.is_empty() {
            options.inputs.push(PathBuf::from("tests"));
        }
        Ok(options)
    }
}

fn read_option<T>(
    flag: &str,
    args: &mut impl Iterator<Item = String>,
    previous: &Option<T>,
) -> Result<String, String> {
    if previous.is_some() {
        return Err(format!("{flag} may appear only once"));
    }
    args.next()
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn baseline_name(
    flag: &str,
    args: &mut impl Iterator<Item = String>,
    previous: &Option<String>,
) -> Result<String, String> {
    let name = read_option(flag, args, previous)?;
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let mut bytes = name.bytes();
    if name.len() > 64
        || !bytes.next().is_some_and(allowed)
        || !bytes.all(|byte| allowed(byte) || matches!(byte, b'_' | b'-'))
    {
        return Err(format!("invalid baseline name `{name}`"));
    }
    // These names refer to devices even with a .json extension on Windows.
    if matches!(name.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].into_iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && suffix.bytes().all(|b| b.is_ascii_digit())
            })
        })
    {
        return Err(format!("reserved baseline name `{name}`"));
    }
    Ok(name)
}

pub(super) fn run(args: Vec<String>) -> i32 {
    let options = match Options::parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("aura bench: {error}");
            return 2;
        }
    };
    match measure(&options) {
        Ok(regressed) => i32::from(regressed),
        Err(error) => {
            eprintln!("aura bench: {error}");
            1
        }
    }
}

struct Benchmark {
    name: String,
    function: String,
    seeded: bool,
}

fn discover(
    syntax: &Module,
    path: &str,
    filter: Option<&str>,
) -> Result<Vec<Benchmark>, Diagnostic> {
    let mut benchmarks = Vec::new();
    for item in &syntax.items {
        let Item::Function(function) = item else {
            continue;
        };
        if !function.name.starts_with("bench_") {
            continue;
        }
        let name = format!("{path}::{}", function.name);
        if filter.is_some_and(|filter| !name.contains(filter)) {
            continue;
        }
        let seeded = match function.params.as_slice() {
            [parameter] => {
                !parameter.keyword_only
                    && parameter.mode != ParamMode::BorrowMut
                    && is_int64(&parameter.ty)
                    && is_int64(&function.return_type)
            }
            _ => false,
        };
        let effectful = function.params.is_empty() && is_none_type_ref(&function.return_type);
        if function.spec
            || function.lemma
            || function.receiver.is_some()
            || !function.type_params.is_empty()
            || !(seeded || effectful)
        {
            return Err(Diagnostic::coded_at(
                "AU2110",
                function.span,
                format!(
                    "benchmark `{}` must have signature `def() -> None` or `def(int64) -> int64`",
                    function.name
                ),
            ));
        }
        benchmarks.push(Benchmark {
            name,
            function: function.name.clone(),
            seeded,
        });
    }

    if !benchmarks.is_empty() {
        let entry = syntax.items.iter().find_map(|item| match item {
            Item::Function(function) if function.name == "main" => Some(function.span),
            _ => None,
        });
        if entry.is_some() || !syntax.top_level_stmts.is_empty() {
            let mut error = Diagnostic::coded(
                "AU2111",
                "move benchmarks into a file without `main` or executable top-level statements",
            );
            error.span = entry;
            return Err(error);
        }
    }
    Ok(benchmarks)
}

fn is_int64(ty: &TypeRef) -> bool {
    matches!(&ty.kind, TypeRefKind::Named { name, args } if name == "int64" && args.is_empty())
}

struct ScratchDirectory(PathBuf);

impl ScratchDirectory {
    fn new() -> Result<Self, String> {
        let directory = std::env::temp_dir().join(format!(
            "aura-bench-{}-{}",
            std::process::id(),
            system_time_nanos(),
        ));
        create_private_directory(&directory).map_err(|error| {
            format!(
                "failed to create benchmark directory `{}`: {error}",
                directory.display()
            )
        })?;
        Ok(Self(directory))
    }
}

impl Drop for ScratchDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn harness_source(source: &str, benchmarks: &[Benchmark]) -> String {
    let prefix = (0..)
        .map(|index| format!("_aura_bench_{index}_"))
        .find(|prefix| !source.contains(prefix))
        .expect("the input source is finite");
    let harness = include_str!("bench_harness.au.in")
        .replace("@prefix@", &prefix)
        .replace("@samples@", &SAMPLE_COUNT.to_string())
        .replace("@max_iterations@", &MAX_ITERATIONS.to_string());
    let mut generated = format!("{source}\n\n{harness}");
    for (index, benchmark) in benchmarks.iter().enumerate() {
        writeln!(
            generated,
            "\ndef {prefix}batch_{index}(iterations: int64, initial_seed: int64) -> int64:",
        )
        .unwrap();
        if benchmark.seeded {
            writeln!(
                generated,
                "    mut seed = initial_seed\n    for _ in range(iterations):\n        seed = {}(seed)\n    return seed",
                benchmark.function
            )
            .unwrap();
        } else {
            writeln!(
                generated,
                "    for _ in range(iterations):\n        {}()\n    return initial_seed",
                benchmark.function
            )
            .unwrap();
        }
    }
    writeln!(
        generated,
        "\ndef main() -> int32:\n    args = {prefix}sys.args()\n    seed = parse_int64(args[2]).unwrap_or(1)\n    match args[0]:"
    )
    .unwrap();
    for index in 0..benchmarks.len() {
        writeln!(
            generated,
            "        case \"{index}\":\n            return {prefix}measure({prefix}batch_{index}, args[1], seed)"
        )
        .unwrap();
    }
    generated.push_str("        case _:\n            return 1\n");
    generated
}

struct Measurement {
    name: String,
    median_ns: f64,
    spread_ns: f64,
    iterations: u64,
}

fn run_benchmark(
    binary: &Path,
    index: usize,
    report_path: &Path,
    benchmark: Benchmark,
) -> Result<Measurement, String> {
    let status = Command::new(binary)
        .arg(index.to_string())
        .arg(report_path)
        // A run-time argument keeps the initial seed opaque to LLVM.
        .arg("1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map_err(|error| format!("failed to run `{}`: {error}", benchmark.name))?;
    if !status.success() {
        return Err(format!("benchmark `{}` failed ({status})", benchmark.name));
    }

    let report = fs::read_to_string(report_path).map_err(|error| {
        format!(
            "failed to read measurements for `{}`: {error}",
            benchmark.name
        )
    })?;
    fs::remove_file(report_path).map_err(|error| {
        format!(
            "failed to remove measurements for `{}`: {error}",
            benchmark.name
        )
    })?;
    parse_measurement(benchmark.name, &report)
}

fn parse_measurement(name: String, report: &str) -> Result<Measurement, String> {
    let bad_report = || format!("invalid measurements from benchmark `{name}`");
    let mut fields = report.split_ascii_whitespace();
    let batch = fields
        .next()
        .and_then(|field| field.parse::<u64>().ok())
        .filter(|batch| (1..=MAX_ITERATIONS).contains(batch))
        .ok_or_else(bad_report)?;
    let mut samples = [0.0; SAMPLE_COUNT];
    for sample in &mut samples {
        let millis = fields
            .next()
            .and_then(|field| field.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or_else(bad_report)?;
        *sample = millis / batch as f64 * 1_000_000.0;
        if !sample.is_finite() {
            return Err(bad_report());
        }
    }
    if fields
        .next()
        .and_then(|field| field.parse::<i64>().ok())
        .is_none()
        || fields.next().is_some()
    {
        return Err(bad_report());
    }
    samples.sort_by(f64::total_cmp);
    Ok(Measurement {
        name,
        median_ns: samples[SAMPLE_COUNT / 2],
        spread_ns: samples[SAMPLE_COUNT * 3 / 4] - samples[SAMPLE_COUNT / 4],
        iterations: batch * SAMPLE_COUNT as u64,
    })
}

fn measure(options: &Options) -> Result<bool, String> {
    let _release = super::build_options::target_scope(None, false);
    let baseline = options.compare.as_deref().map(read_baseline).transpose()?;
    let paths = collect_aura_source_paths(&options.inputs)?;
    let scratch = ScratchDirectory::new()?;
    let mut seen_paths = BTreeSet::new();
    let mut measurements = Vec::new();
    for (file_index, path) in paths.iter().enumerate() {
        let display = normalized_test_display_path(path);
        if !seen_paths.insert(display.clone()) {
            continue;
        }
        let source = fs::read_to_string(path)
            .map_err(|error| format!("failed to read `{display}`: {error}"))?;
        let syntax = aura_compiler::parse_path_with_source(path, &source)
            .map_err(|error| error.render_with_source(&display, &source))?;
        let benchmarks = discover(&syntax, &display, options.filter.as_deref())
            .map_err(|error| error.render_with_source(&display, &source))?;
        if benchmarks.is_empty() {
            continue;
        }

        let harness = harness_source(&source, &benchmarks);
        let mir = aura_compiler::lower_path_with_source_to_mir(path, &harness)
            .map_err(|error| error.render_with_source(&display, &harness))?;
        let binary = scratch.0.join(format!(
            "bench-{file_index}{}",
            std::env::consts::EXE_SUFFIX
        ));
        build_binary(
            &path.to_string_lossy(),
            &harness,
            &mir,
            &binary,
            false,
            true,
            || {},
        )?;
        let report_path = scratch.0.join("measurement.txt");
        for (index, benchmark) in benchmarks.into_iter().enumerate() {
            measurements.push(run_benchmark(&binary, index, &report_path, benchmark)?);
        }
        let _ = fs::remove_file(&binary);
    }
    drop(scratch);
    if measurements.is_empty() {
        return Err("no matching benchmark functions found".into());
    }
    measurements.sort_by(|left, right| left.name.cmp(&right.name));
    write_report(options, baseline.as_ref(), &measurements)
}

fn baseline_path(name: &str) -> PathBuf {
    PathBuf::from(".aura")
        .join("bench")
        .join(format!("{name}.json"))
}

fn read_baseline(name: &str) -> Result<BTreeMap<String, f64>, String> {
    let path = baseline_path(name);
    let data = fs::read(&path)
        .map_err(|error| format!("failed to read baseline `{}`: {error}", path.display()))?;
    let invalid = || format!("invalid benchmark baseline `{}`", path.display());
    let value: Value = serde_json::from_slice(&data).map_err(|_| invalid())?;
    if value["schema_version"] != 1 {
        return Err(invalid());
    }
    let mut medians = BTreeMap::new();
    for entry in value["benchmarks"].as_array().ok_or_else(invalid)? {
        let name = entry["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(invalid)?;
        let median = entry["median_ns"]
            .as_f64()
            .filter(|median| *median >= 0.0)
            .ok_or_else(invalid)?;
        if medians.insert(name.to_owned(), median).is_some() {
            return Err(invalid());
        }
    }
    Ok(medians)
}

fn save_baseline(name: &str, report: &str) -> Result<(), String> {
    let path = baseline_path(name);
    let parent = path.parent().expect("baseline path has a parent");
    let staged = parent.join(format!(
        ".stage-{}-{}",
        std::process::id(),
        system_time_nanos()
    ));
    let failed = |error| format!("failed to save baseline `{}`: {error}", path.display());
    fs::create_dir_all(parent).map_err(failed)?;
    write_private_file(&staged, report.as_bytes()).map_err(failed)?;
    if let Err(error) = fs::rename(&staged, &path) {
        let _ = fs::remove_file(&staged);
        return Err(failed(error));
    }
    Ok(())
}

fn write_report(
    options: &Options,
    baseline: Option<&BTreeMap<String, f64>>,
    measurements: &[Measurement],
) -> Result<bool, String> {
    let mut records = Vec::new();
    let mut human = String::new();
    let mut regressed = false;
    for result in measurements {
        let Measurement {
            name,
            median_ns,
            spread_ns,
            iterations,
        } = result;
        let mut record = json!({
            "name": name,
            "median_ns": median_ns,
            "spread_ns": spread_ns,
            "iterations": iterations,
        });
        write!(
            human,
            "{name}: median {median_ns:.2} ns, spread {spread_ns:.2} ns, {iterations} iterations"
        )
        .unwrap();
        if let Some(baseline) = baseline {
            let change = baseline
                .get(name)
                .filter(|median| **median > 0.0)
                .map(|median| ((median_ns - median) / median) * 100.0);
            if change.is_some_and(|percent| !percent.is_finite()) {
                return Err(format!(
                    "baseline for `{name}` yields an out-of-range percentage change"
                ));
            }
            let failed = change
                .zip(options.threshold)
                .is_some_and(|(change, threshold)| change > threshold);
            regressed |= failed;
            record["change_percent"] = json!(change);
            record["regressed"] = json!(failed);
            if let Some(change) = change {
                write!(human, ", change {change:+.2}%").unwrap();
            } else {
                human.push_str(", no comparable baseline");
            }
            if failed {
                human.push_str(" (regression)");
            }
        }
        human.push('\n');
        records.push(record);
    }
    let report = format!("{}\n", json!({"schema_version": 1, "benchmarks": records}));
    if let Some(name) = options.save.as_deref() {
        save_baseline(name, &report)?;
    }
    write_stdout(if options.json { &report } else { &human });
    Ok(regressed)
}
