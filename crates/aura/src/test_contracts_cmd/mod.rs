//! Generate calls to contracted functions and run them as isolated MIR tests.
mod inputs;

use super::{
    collect_aura_source_paths, normalized_test_display_path, run_test_case, verify_gate,
    DiagnosticFormat, TestFailure, TestHooks,
};
use aura_compiler::ast::{FunctionDecl, Item, ParamMode, Stmt};
use aura_compiler::verify::{FunctionStatus, Options};
use aura_compiler::{
    lower_path_to_checked_mir, parse_source, verify_path_with_source, CheckedMirModule,
};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

struct Settings {
    paths: Vec<PathBuf>,
    cases: usize,
    seed: u64,
    timeout_ms: u64,
    json: bool,
}

impl Settings {
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut settings = Self {
            paths: Vec::new(),
            cases: 100,
            seed: 0,
            timeout_ms: 10_000,
            json: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--contracts" => (),
                "--cases" => {
                    settings.cases = value()?
                        .parse()
                        .ok()
                        .filter(|n| (1..=10_000).contains(n))
                        .ok_or("--cases must be between 1 and 10000")?;
                }
                "--seed" => settings.seed = value()?.parse().map_err(|_| "invalid --seed")?,
                "--timeout" => {
                    settings.timeout_ms = value()?
                        .parse()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("--timeout must be positive")?
                }
                "--format" => {
                    settings.json = match value()?.as_str() {
                        "json" => true,
                        "human" => false,
                        _ => return Err("--format accepts human or json".into()),
                    }
                }
                "--" => {
                    settings.paths.extend(args.map(PathBuf::from));
                    break;
                }
                _ if arg.starts_with('-') => {
                    return Err(format!("unknown contract test option `{arg}`"))
                }
                _ => settings.paths.push(PathBuf::from(arg)),
            }
        }
        if settings.paths.is_empty() {
            settings.paths.push(PathBuf::from("src"));
        }
        for path in &mut settings.paths {
            if path.is_dir() && path.join("Aura.toml").is_file() {
                path.push("src");
            }
        }
        Ok(settings)
    }
}

pub(super) fn run(args: Vec<String>) -> i32 {
    let settings = match Settings::parse(args) {
        Ok(s) => s,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    let rows = match run_files(&settings) {
        Ok(rows) => rows,
        Err(error) => {
            if settings.json {
                println!("{}", json!({"schema_version":1,"error":error}));
            } else {
                eprintln!("{error}");
            }
            return 1;
        }
    };
    let failed = rows.iter().filter(|f| f.get("failure").is_some()).count();
    if settings.json {
        println!(
            "{}",
            json!({"schema_version":1,"seed":settings.seed,"failed":failed,"functions":rows})
        );
    } else {
        for row in rows {
            let label = format!(
                "{} {}",
                row["path"].as_str().unwrap(),
                row["function"].as_str().unwrap()
            );
            if let Some(reason) = row["skip"].as_str() {
                println!("SKIP {label} ({reason})");
            } else if let Some(failure) = row["failure"].as_str() {
                println!("FAILED {label} {} {failure}", row["inputs"]);
            } else {
                println!(
                    "{label}: {} passed, {} rejected",
                    row["passed"], row["rejected"]
                );
            }
        }
    }
    i32::from(failed != 0)
}

fn has_loop_contract(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::While(s) => !s.contracts.is_empty() || has_loop_contract(&s.body),
        Stmt::For(s) => !s.contracts.is_empty() || has_loop_contract(&s.body),
        Stmt::If(s) => {
            s.branches.iter().any(|b| has_loop_contract(&b.body))
                || s.else_body.as_deref().is_some_and(has_loop_contract)
        }
        Stmt::Match(s) => s.arms.iter().any(|a| has_loop_contract(&a.body)),
        Stmt::With(s) => has_loop_contract(&s.body),
        _ => false,
    })
}

fn run_files(settings: &Settings) -> Result<Vec<Value>, String> {
    let paths = collect_aura_source_paths(&settings.paths)?;
    if paths.is_empty() {
        return Err("no Aura source files found".into());
    }
    let format = if settings.json {
        DiagnosticFormat::Json
    } else {
        DiagnosticFormat::Human
    };
    let mut modules = Vec::new();
    for path in paths {
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let checked = verify_gate::verify_or_exit(
            &verify_gate::Entry {
                path: &path.display().to_string(),
                source: &source,
                from_stdin: true,
                gate_self: true,
            },
            format,
            false,
        );
        modules.push((path, source, checked.is_some()));
    }

    let mut rows = Vec::new();
    for (path, source, checked) in modules {
        let _scope = super::build_options::package_scope(&path, format);
        let syntax = parse_source(&source).map_err(|e| e.to_string())?;
        let report = if checked {
            Some(
                verify_path_with_source(
                    &path,
                    &source,
                    &Options {
                        cache_dir: super::verify_cache_root(),
                        timeout_ms: settings.timeout_ms,
                        engine_without_solver: true,
                        solver_lints: false,
                        ..Options::default()
                    },
                )
                .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let mut targets = Vec::new();
        for item in &syntax.items {
            let functions = match item {
                Item::Function(f) => std::slice::from_ref(f),
                Item::Class(c) => c.methods.as_slice(),
                Item::Impl(i) => i.methods.as_slice(),
                Item::Trait(t) => t.methods.as_slice(),
                _ => continue,
            };
            for f in functions {
                if f.contracts.is_empty() && !has_loop_contract(&f.body) {
                    continue;
                }
                let status = report.as_ref().and_then(|r| {
                    r.function_reports
                        .iter()
                        .find(|r| r.span.line == f.span.line)
                        .map(|r| r.status)
                });
                targets.push((f, status, !matches!(item, Item::Function(_))));
            }
        }
        targets.sort_by_key(|(_, s, _)| matches!(s, Some(FunctionStatus::Proved)));
        for (f, status, method) in targets {
            let mut row = json!({"path":normalized_test_display_path(&path),"function":f.name,
                "line":f.span.line,"status":status.map(FunctionStatus::name),"passed":0,"rejected":0});
            let candidates = if matches!(f.body.as_slice(),[Stmt::Assert(a)] if a.todo) {
                Err("todo".into())
            } else if method
                || f.spec
                || f.lemma
                || !f.type_params.is_empty()
                || f.params.iter().any(|p| p.mode == ParamMode::BorrowMut)
            {
                Err("unsupported signature".into())
            } else {
                inputs::candidates(f, settings.seed, settings.cases, settings.timeout_ms)
            };
            match candidates {
                Ok(args) => exercise(&path, &source, f, &args, settings, &mut row)?,
                Err(reason) => row["skip"] = json!(reason),
            }
            rows.push(row);
        }
    }
    Ok(rows)
}

/// Compile a batch of parameterless test entries with the source. A sibling
/// file keeps imports and private functions available under the same manifest.
fn harness(
    path: &Path,
    source: &str,
    f: &FunctionDecl,
    batch: &[Vec<String>],
) -> Result<Arc<CheckedMirModule>, String> {
    let sibling = path.with_file_name(format!("aura_contract_{}.au", std::process::id()));
    let mut file =
        fs::File::create_new(&sibling).map_err(|e| format!("{}: {e}", sibling.display()))?;
    let write = || -> std::io::Result<()> {
        writeln!(file, "{source}")?;
        for (i, args) in batch.iter().enumerate() {
            let params = f
                .params
                .iter()
                .zip(args)
                .map(|(p, value)| {
                    if p.keyword_only {
                        format!("{}={value}", p.name)
                    } else {
                        value.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                file,
                "\ndef aura_contract_case_{i}():\n    {}({params})",
                f.name
            )?;
        }
        drop(file);
        Ok(())
    };
    let module = write().map_err(|e| e.to_string()).and_then(|()| {
        lower_path_to_checked_mir(&sibling)
            .map_err(|e| format!("{}: {}: {}", f.name, e.code, e.message))
    });
    fs::remove_file(&sibling).map_err(|e| format!("{}: {e}", sibling.display()))?;
    module.map(Arc::new)
}

fn exercise(
    path: &Path,
    source: &str,
    f: &FunctionDecl,
    candidates: &[Vec<String>],
    settings: &Settings,
    row: &mut Value,
) -> Result<(), String> {
    let mut passed = 0;
    let mut rejected = 0;
    'batches: for batch in candidates.chunks(settings.cases.min(128)) {
        let module = harness(path, source, f, batch)?;
        for (index, args) in batch.iter().enumerate() {
            let entry = format!("aura_contract_case_{index}");
            let execution = run_test_case(
                path,
                module.clone(),
                Some(entry),
                TestHooks::default(),
                settings.timeout_ms,
            );
            match execution.failure {
                None => {
                    passed += 1;
                    if passed == settings.cases {
                        break 'batches;
                    }
                    continue;
                }
                // The first frame must be the target, and the only caller
                // its wrapper. A recursive call can break the same clause.
                Some(TestFailure::Diagnostic(d))
                    if d.code == "AU4009"
                        && d.message.starts_with("`requires`")
                        && d.call_frames.len() == 2
                        && d.call_frames[0].function == f.name =>
                {
                    rejected += 1;
                    continue;
                }
                Some(TestFailure::Diagnostic(d)) => {
                    row["code"] = json!(d.code);
                    row["failure"] = json!(format!("{}: {}", d.code, d.message));
                }
                Some(TestFailure::Reason(reason)) => row["failure"] = json!(reason),
            }
            row["inputs"] = Value::Object(
                f.params
                    .iter()
                    .zip(args)
                    .map(|(p, v)| (p.name.clone(), json!(v)))
                    .collect(),
            );
            break 'batches;
        }
    }
    row["passed"] = json!(passed);
    row["rejected"] = json!(rejected);
    if passed == 0 && row.get("failure").is_none() {
        row["skip"] = json!("no accepted inputs");
    }
    Ok(())
}
