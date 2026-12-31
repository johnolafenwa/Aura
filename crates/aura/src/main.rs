mod bench_command;
mod build_options;
mod dev_build;
mod freestanding_args;
mod library_build;
mod lint_command;
mod native_link_size;
mod proved_checks;
mod repl_command;
mod sandbox_run;
mod source_diagnostics;
mod test_coverage;
mod verify_gate;
mod wasm_build;

use std::fs;
use std::io::Write;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use aura_compiler::format::{format_source_with_settings, FormatError, FormatSettings};
use aura_compiler::{
    analyze_path_source, check_path, check_path_with_source, complete_path_source,
    emit_host_native_debug_objects_with_metadata, emit_host_native_objects_with_metadata,
    lower_path_to_checked_mir, lower_path_to_mir, lower_path_to_mir_with_source_locations,
    lower_path_with_source_to_mir, lower_path_with_source_to_mir_with_source_locations,
    parse_source, run_checked_mir_entry_with_stdout_sink_and_program_args,
    run_path_with_source_and_stdout_sink_and_program_args,
    run_path_with_stdout_sink_and_program_args, update_git_dependencies_in_working_dir,
    CheckedMirModule, Diagnostic, MirModule, StructuredDiagnostic, Value,
};
use serde_json::Value as JsonValue;

mod check_all_targets;
mod doc_html;

struct Input {
    path: String,
    source: String,
    from_stdin: bool,
}

impl Input {
    fn gate_entry(&self) -> verify_gate::Entry<'_> {
        verify_gate::Entry {
            path: &self.path,
            source: &self.source,
            from_stdin: self.from_stdin,
            gate_self: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiagnosticFormat {
    Human,
    Json,
}

fn main() {
    // A process that is a sandbox runs what it was started for and ends here.
    if let Some(program) = aura_compiler::mir_runtime::enter_sandbox() {
        sandbox_run::run_program(program);
    }
    let raw_args = std::env::args().skip(1).collect::<Vec<_>>();
    let delimiter = raw_args.iter().position(|argument| argument == "--");
    let head_end = delimiter.unwrap_or(raw_args.len());
    let mut filtered_args = Vec::with_capacity(raw_args.len());
    for (index, argument) in raw_args.into_iter().enumerate() {
        if index < head_end && argument == "--offline" {
            aura_compiler::set_offline_mode(true);
        } else {
            filtered_args.push(argument);
        }
    }
    let mut args = filtered_args.into_iter();
    let Some(command) = args.next() else {
        print_usage_and_exit(2);
    };
    let rest = args.as_slice().to_vec();
    if rest
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| argument == "--help" || argument == "-h")
    {
        print_command_usage_and_exit(&command);
    }
    let mut config = aura_compiler::current_build_config();
    let mut args = if matches!(
        command.as_str(),
        "build" | "run" | "check" | "test" | "bench"
    ) {
        build_options::take_cfg(rest.clone(), &mut config)
            .unwrap_or_else(|error| {
                let (format, _) = parse_diagnostic_format(rest);
                emit_diagnostic(format, "<command line>", "", &error);
                process::exit(2);
            })
            .into_iter()
    } else {
        args
    };
    let _config = config.enter();
    let diagnostic_options;
    (diagnostic_options, args) = if matches!(command.as_str(), "check" | "build" | "run") {
        let (options, remaining) = source_diagnostics::Options::take(&command, args.collect());
        (Some(options), remaining.into_iter())
    } else {
        (None, args)
    };
    match command.as_str() {
        "help" | "--help" | "-h" => print_usage_and_exit(0),
        "version" | "--version" | "-V" => print_version_and_exit(),
        "lsp" => handle_lsp_service(),
        "new" => handle_new_command(args.collect()),
        "upgrade" => handle_upgrade_command(args.collect()),
        "fmt" => handle_fmt_command(args.collect()),
        "doc" => handle_doc_command(args.collect()),
        "test" => handle_test_command(args.collect()),
        "bench" => process::exit(bench_command::run(args.collect())),
        "lint" => process::exit(lint_command::run(args.collect())),
        "repl" => process::exit(repl_command::run(args.collect())),
        "verify" => handle_verify_command(args.collect()),
        "spec" => {
            let mut spec_args = vec![SPEC_ONLY_FLAG.to_string()];
            spec_args.extend(args);
            handle_verify_command(spec_args)
        }
        "deps" => {
            let remaining = args.collect::<Vec<_>>();
            handle_deps_command(remaining);
        }
        "check" => {
            let (diagnostic_format, input_args) = parse_diagnostic_format(args.collect::<Vec<_>>());
            let freestanding = input_args.iter().any(|arg| arg == "--freestanding");
            let all_targets = input_args.iter().any(|arg| arg == "--all-targets");
            let input_args = input_args
                .into_iter()
                .filter(|arg| arg != "--all-targets")
                .collect::<Vec<_>>();
            let (_target_scope, input_args) = if freestanding {
                let (target, rest) = freestanding_args::take_target(input_args);
                (Some(build_options::bare_target_scope(target)), rest)
            } else {
                (None, input_args)
            };
            let mut input = read_input(&mut input_args.into_iter());
            let options = diagnostic_options.unwrap();
            if all_targets {
                check_all_targets::check(&input, diagnostic_format, &options);
                return;
            }
            let warnings = options.check(&mut input, diagnostic_format);
            if freestanding {
                checked_freestanding_program(&input, diagnostic_format);
            } else {
                // The diagnostic pass never publishes a program or a lockfile.
                let result = if input.from_stdin {
                    check_path_with_source(Path::new(&input.path), &input.source)
                } else {
                    check_path(Path::new(&input.path))
                };
                if let Err(error) = result {
                    emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                    process::exit(1);
                }
            }
            source_diagnostics::success(&input, diagnostic_format, warnings);
        }
        "run" => {
            let remaining = args.collect::<Vec<_>>();
            let delimiter = remaining.iter().position(|argument| argument == "--");
            let (input_args, program_args) = match delimiter {
                Some(index) => (&remaining[..index], &remaining[index + 1..]),
                None => (remaining.as_slice(), &[][..]),
            };
            let (diagnostic_format, input_args) = parse_diagnostic_format(input_args.to_vec());
            let (no_verify, input_args) = verify_gate::take_no_verify(input_args);
            let (sandbox, input_args) = sandbox_run::Settings::take(input_args);
            if sandbox.is_some() {
                // The program gets no connection it was not given, and nor
                // does its package: what it depends on has to be here.
                aura_compiler::set_offline_mode(true);
            }
            let input_args = apply_target_cpu(input_args);
            let (mut run_backend, input_args) = parse_run_backend(input_args);
            if sandbox.is_some() && diagnostic_format == DiagnosticFormat::Json {
                // Only the interpreter reports a trap as JSON from inside a
                // sandbox.
                if run_backend == RunBackend::Direct {
                    eprintln!("aura run --sandbox --format json does not take `--backend direct`");
                    process::exit(2);
                }
                run_backend = RunBackend::Mir;
            }
            let input = read_input(&mut input_args.into_iter());
            let sandbox = sandbox.map(|settings| {
                settings
                    .limits(Path::new(&input.path), native_cache_root().as_deref())
                    .unwrap_or_else(|error| sandbox_run::fail(diagnostic_format, &input, &error))
            });
            let _package = (run_backend != RunBackend::Mir)
                .then(|| build_options::package_scope(Path::new(&input.path), diagnostic_format));
            diagnostic_options
                .unwrap()
                .before_build(&input, diagnostic_format);
            verify_gate::verify_or_exit(&input.gate_entry(), diagnostic_format, no_verify);
            let mut json_native_fallback = None;
            if run_backend != RunBackend::Mir {
                let mut native_progress = Vec::new();
                match run_through_native_backend(
                    &input,
                    program_args,
                    sandbox.as_ref(),
                    run_backend,
                    diagnostic_format == DiagnosticFormat::Human,
                    diagnostic_format == DiagnosticFormat::Json,
                    &mut native_progress,
                ) {
                    NativeRunOutcome::Ran(code) => {
                        if diagnostic_format == DiagnosticFormat::Json {
                            source_diagnostics::json_outcome(if native_progress.is_empty() {
                                JsonValue::Null
                            } else {
                                serde_json::json!({"schema_version":1,"progress":native_progress})
                            });
                        }
                        process::exit(code);
                    }
                    NativeRunOutcome::Failed(message) => {
                        let mut error = Diagnostic::new(message);
                        if diagnostic_format == DiagnosticFormat::Json {
                            for progress in native_progress {
                                error = error.with_note(progress);
                            }
                        }
                        emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                        process::exit(1);
                    }
                    NativeRunOutcome::Diagnostic(mut error) => {
                        if diagnostic_format == DiagnosticFormat::Json {
                            for progress in native_progress {
                                error = error.with_note(progress);
                            }
                        }
                        emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                        process::exit(1);
                    }
                    NativeRunOutcome::StructuredDiagnostic(mut error) => {
                        debug_assert_eq!(diagnostic_format, DiagnosticFormat::Json);
                        error.notes.extend(native_progress);
                        emit_structured_diagnostic(*error);
                        process::exit(1);
                    }
                    NativeRunOutcome::FellBack(reason) => {
                        if diagnostic_format == DiagnosticFormat::Json {
                            json_native_fallback = Some((native_progress, reason));
                        } else {
                            eprintln!(
                                "aura: direct backend unavailable; using the MIR runtime:\n{}",
                                reason
                            );
                        }
                    }
                }
            }
            if let Some(sandbox) = sandbox {
                match sandbox_run::interpret(&input, program_args, sandbox, diagnostic_format) {
                    Ok(status) => process::exit(status),
                    Err(error) => sandbox_run::fail(diagnostic_format, &input, &error),
                }
            }
            let stdout_sink = std::sync::Arc::new(|chunk: &str| write_stdout(chunk));
            let result = if input.from_stdin {
                run_path_with_source_and_stdout_sink_and_program_args(
                    Path::new(&input.path),
                    &input.source,
                    stdout_sink,
                    program_args.to_vec(),
                )
            } else {
                run_path_with_stdout_sink_and_program_args(
                    Path::new(&input.path),
                    stdout_sink,
                    program_args.to_vec(),
                )
            };
            match result {
                Ok(output) => {
                    if let Some((progress, reason)) = json_native_fallback {
                        source_diagnostics::json_outcome(serde_json::json!({
                            "schema_version":1,"progress":progress,
                            "fallback":{"from":"direct","to":"mir","reason":reason}
                        }));
                    } else {
                        source_diagnostics::json_outcome(JsonValue::Null);
                    }
                    if let Value::Int(code) = output.value {
                        process::exit(code.as_i128().unwrap_or(1) as i32);
                    }
                }
                Err(mut error) => {
                    if let Some((progress, reason)) = json_native_fallback {
                        for message in progress {
                            error = error.with_note(message);
                        }
                        error = error.with_note(format!(
                            "direct backend unavailable; MIR fallback reason: {reason}"
                        ));
                    }
                    emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                    process::exit(1);
                }
            }
        }
        "build" => {
            let mut remaining = args.collect::<Vec<_>>();
            // `--` ends the options: the one argument after it is the source
            // path, even when it begins with `-`.
            let literal_path = remaining
                .iter()
                .position(|arg| arg == "--")
                .map(|delimiter| {
                    let tail = remaining.split_off(delimiter);
                    match <[String; 2]>::try_from(tail) {
                        Ok([_, path]) => path,
                        Err(_) => print_usage_and_exit(2),
                    }
                });
            if let Some(path) = &literal_path {
                if remaining.iter().any(|arg| arg == "--freestanding") {
                    // `build_freestanding` reads its own path argument.
                    remaining.push(path.clone());
                }
            }
            if remaining.iter().any(|arg| arg == "--freestanding") {
                build_freestanding(remaining, diagnostic_options.unwrap());
                return;
            }
            let (diagnostic_format, remaining) = parse_diagnostic_format(remaining);
            let (no_verify, remaining) = verify_gate::take_no_verify(remaining);
            let (library, remaining) = library_build::take_library_args(remaining);
            let (proved_checks, remaining) = proved_checks::take_choice_or_exit(remaining);
            let (wasm, remaining) = wasm_build::target(
                remaining,
                library.as_ref(),
                literal_path.as_deref(),
                diagnostic_format,
            );
            let remaining = apply_build_target(remaining);
            let remaining = apply_target_cpu(remaining);
            let (dev, remaining) = dev_build::take_flag(remaining);
            let (output_path, debug, embed_rpath, input_args) = parse_build_args(remaining);
            if dev {
                let other_target = wasm.is_some() || aura_compiler::hosted_target().is_some();
                let remove_checks = proved_checks == proved_checks::Choice::Remove;
                if let Some(refusal) =
                    dev_build::refusal(debug, library.is_some(), other_target, remove_checks)
                {
                    eprintln!("aura: {refusal}");
                    process::exit(2);
                }
            }
            if library.is_some() && wasm.is_none() {
                let refusal = if debug {
                    Some("`--debug` does not apply to `aura build --lib` yet")
                } else if aura_compiler::hosted_target().is_some() {
                    Some("`aura build --lib` builds for this machine; `--target` does not apply")
                } else {
                    None
                };
                if let Some(refusal) = refusal {
                    eprintln!("aura: {refusal}");
                    process::exit(2);
                }
                if let Err(message) = library_build::library_kind(&output_path) {
                    eprintln!("aura: {message}");
                    process::exit(2);
                }
            }
            let input = match literal_path {
                Some(path) if input_args.is_empty() => read_input_path(path),
                Some(_) => print_usage_and_exit(2),
                None => read_input(&mut input_args.into_iter()),
            };
            let _target = build_options::target_scope(
                wasm.map(|t| t.name())
                    .or_else(|| aura_compiler::hosted_target().map(|target| target.name())),
                debug || dev,
            );
            diagnostic_options
                .unwrap()
                .before_build(&input, diagnostic_format);
            if dev {
                build_dev_or_exit(
                    &input,
                    &output_path,
                    embed_rpath,
                    diagnostic_format,
                    no_verify,
                );
                return;
            }
            let verified =
                verify_gate::verify_or_exit(&input.gate_entry(), diagnostic_format, no_verify);
            if diagnostic_format == DiagnosticFormat::Human {
                if let Some(line) = verified.as_ref().and_then(verify_gate::summary) {
                    eprintln!("{line}");
                }
            }
            let lower = || match (input.from_stdin, debug) {
                (true, false) => {
                    lower_path_with_source_to_mir(Path::new(&input.path), &input.source)
                }
                (true, true) => lower_path_with_source_to_mir_with_source_locations(
                    Path::new(&input.path),
                    &input.source,
                ),
                (false, false) => lower_path_to_mir(Path::new(&input.path)),
                (false, true) => lower_path_to_mir_with_source_locations(Path::new(&input.path)),
            };
            let result = if let Some(options) = proved_checks.options(verified.is_some(), debug) {
                match aura_compiler::lower_path_to_mir_with_proved_checks(
                    Path::new(&input.path),
                    input.from_stdin.then_some(input.source.as_str()),
                    false,
                    &options,
                ) {
                    Ok((mir, removed)) => {
                        proved_checks.report(removed, diagnostic_format);
                        Ok(mir)
                    }
                    Err(error) if proved_checks.keeps_checks_after(&error) => {
                        proved_checks::report_kept(&error, diagnostic_format);
                        lower()
                    }
                    Err(error) => Err(error),
                }
            } else {
                lower()
            };
            match result {
                Ok(mir) if wasm.is_some() => {
                    if let Err(errors) =
                        wasm_build::build(&input, &mir, &output_path, wasm.unwrap())
                    {
                        emit_diagnostics(diagnostic_format, &input.path, &input.source, errors);
                        process::exit(1);
                    }
                }
                Ok(mir) if library.is_some() => {
                    let options = library.expect("checked above");
                    build_library_or_exit(&input, &mir, &output_path, &options, diagnostic_format);
                }
                Ok(mir) => {
                    let mut build_progress = Vec::new();
                    let build = {
                        let mut progress_reporter = NativeProgressReporter {
                            report_human: diagnostic_format == DiagnosticFormat::Human,
                            messages: &mut build_progress,
                            wait_reported: false,
                            rebuild_reported: false,
                        };
                        build_binary(
                            &input.path,
                            &input.source,
                            &mir,
                            &output_path,
                            debug,
                            embed_rpath,
                            || progress_reporter.wait(),
                        )
                    };
                    match build {
                        Ok(()) => {
                            if diagnostic_format == DiagnosticFormat::Json {
                                source_diagnostics::json_outcome(JsonValue::Null);
                                return;
                            }
                            eprintln!(
                                "aura: built `{}` with direct backend{}{}",
                                output_path.display(),
                                aura_compiler::hosted_target()
                                    .map(|target| format!(" for {}", target.name()))
                                    .unwrap_or_default(),
                                if debug { " (debug)" } else { "" }
                            );
                        }
                        Err(message) => {
                            let mut error = Diagnostic::new(message);
                            if diagnostic_format == DiagnosticFormat::Json {
                                for progress in build_progress {
                                    error = error.with_note(progress);
                                }
                            }
                            emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                            process::exit(1);
                        }
                    }
                }
                Err(error) => {
                    emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
                    process::exit(1);
                }
            }
        }
        "ast" => {
            let input = read_input(&mut args);
            match parse_source(&input.source) {
                Ok(module) => {
                    write_stdout(&format!("{:#?}\n", module));
                }
                Err(error) => {
                    eprintln!("{}", render_error(&input.path, &input.source, &error));
                    process::exit(1);
                }
            }
        }
        "ast-json" => {
            let input = read_input(&mut args);
            match parse_source(&input.source) {
                Ok(module) => {
                    match serde_json::to_string_pretty(&module) {
                        Ok(json) => write_stdout(&json),
                        Err(error) => {
                            eprintln!("failed to serialize AST to JSON: {}", error);
                            process::exit(1);
                        }
                    }
                    write_stdout("\n");
                }
                Err(error) => {
                    eprintln!("{}", render_error(&input.path, &input.source, &error));
                    process::exit(1);
                }
            }
        }
        "mir" => {
            let input = read_input(&mut args);
            let result = if input.from_stdin {
                lower_path_with_source_to_mir(Path::new(&input.path), &input.source)
            } else {
                lower_path_to_mir(Path::new(&input.path))
            };
            match result {
                Ok(module) => {
                    write_stdout(&format!("{:#?}\n", module));
                }
                Err(error) => {
                    eprintln!("{}", render_error(&input.path, &input.source, &error));
                    process::exit(1);
                }
            }
        }
        "analyze" => {
            let input = read_input(&mut args);
            let analysis = analyze_path_source(Path::new(&input.path), &input.source);
            match serde_json::to_string(&analysis) {
                Ok(json) => write_stdout(&json),
                Err(error) => {
                    eprintln!("failed to serialize analysis to JSON: {}", error);
                    process::exit(1);
                }
            }
            write_stdout("\n");
        }
        "signature-help" | "references" | "prepare-rename" | "rename" => {
            let mut remaining = args.collect::<Vec<_>>();
            let mut extra = serde_json::Map::new();
            let mut index = 0;
            while index < remaining.len() {
                match remaining[index].as_str() {
                    "--new-name" => {
                        remaining.remove(index);
                        if index == remaining.len() {
                            print_usage_and_exit(2);
                        }
                        extra.insert(
                            "new_name".to_owned(),
                            JsonValue::String(remaining.remove(index)),
                        );
                    }
                    "--include-declaration" => {
                        remaining.remove(index);
                        extra.insert("include_declaration".to_owned(), JsonValue::Bool(true));
                    }
                    _ => index += 1,
                }
            }
            let (line, character, _, input_args) = parse_complete_args(remaining);
            let input = read_input(&mut input_args.into_iter());
            extra.insert("line".to_owned(), serde_json::json!(line));
            extra.insert("character".to_owned(), serde_json::json!(character));
            match editor_request(
                &command,
                &input.path,
                &input.source,
                &JsonValue::Object(extra),
            ) {
                Ok(result) => write_stdout(&format!("{result}\n")),
                Err(error) => {
                    eprintln!("{error}");
                    process::exit(1);
                }
            }
        }
        "complete" => {
            let remaining = args.collect::<Vec<_>>();
            let (line, character, trigger, input_args) = parse_complete_args(remaining);
            let input = read_input(&mut input_args.into_iter());
            match complete_path_source(
                Path::new(&input.path),
                &input.source,
                line,
                character,
                trigger,
            ) {
                Ok(completions) => {
                    match serde_json::to_string(&completions) {
                        Ok(json) => write_stdout(&json),
                        Err(error) => {
                            eprintln!("failed to serialize completions to JSON: {}", error);
                            process::exit(1);
                        }
                    }
                    write_stdout("\n");
                }
                Err(error) => {
                    eprintln!("{}", render_error(&input.path, &input.source, &error));
                    process::exit(1);
                }
            }
        }
        _ => print_usage_and_exit(2),
    }
}

const DEFAULT_UPGRADE_INSTALLER_URL: &str = "https://johnolafenwa.github.io/Aura/install.sh";
const MAX_UPGRADE_INSTALLER_BYTES: u64 = 1024 * 1024;

struct UpgradeWorkspace {
    path: PathBuf,
}

impl Drop for UpgradeWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn handle_upgrade_command(args: Vec<String>) {
    if !args.is_empty() {
        eprintln!("`aura upgrade` does not accept arguments");
        process::exit(2);
    }

    if let Err(error) = run_upgrade() {
        eprintln!("Aura upgrade failed: {error}");
        process::exit(1);
    }
    write_stdout("Aura upgrade complete\n");
}

fn validate_and_build_curl_args(
    url: &str,
    output_path: &Path,
) -> Result<Vec<std::ffi::OsString>, String> {
    let trimmed = url.trim();
    let proto_args: &[&str] = if trimmed.starts_with("https://") {
        &["--proto", "=https", "--tlsv1.2"]
    } else if trimmed.starts_with("file://") {
        &["--proto", "=file"]
    } else {
        return Err(format!(
            "refusing insecure installer URL `{url}`; expected an `https://` URL"
        ));
    };
    let mut args = Vec::with_capacity(proto_args.len() + 5);
    args.push("-fsSL".into());
    for flag in proto_args {
        args.push((*flag).into());
    }
    args.push("-o".into());
    args.push(output_path.as_os_str().to_owned());
    args.push("--".into());
    args.push(trimmed.into());
    Ok(args)
}

/// The command that upgrades an Aura installed by a package manager.
///
/// A Homebrew, apt or Chocolatey package leaves `lib/aura/install-manager`
/// beside the runtime, holding the manager's name. The package manager owns
/// those files, so `aura upgrade` must not replace them with the installer.
fn package_manager_upgrade_hint(prefix: &Path) -> Option<(&'static str, &'static str)> {
    let marker =
        fs::read_to_string(prefix.join("lib").join("aura").join("install-manager")).ok()?;
    match marker.trim() {
        "homebrew" => Some(("Homebrew", "brew upgrade aura")),
        "apt" => Some((
            "apt",
            "sudo apt-get update && sudo apt-get install --only-upgrade aura",
        )),
        "chocolatey" => Some(("Chocolatey", "choco upgrade aura --pre")),
        _ => None,
    }
}

fn run_upgrade() -> Result<(), String> {
    if let Some((manager, command)) =
        active_install_prefix().and_then(|prefix| package_manager_upgrade_hint(&prefix))
    {
        return Err(format!(
            "this copy of Aura was installed with {manager}; upgrade it with `{command}`"
        ));
    }
    let installer_url = std::env::var("AURA_UPGRADE_INSTALLER_URL")
        .unwrap_or_else(|_| DEFAULT_UPGRADE_INSTALLER_URL.to_string());
    let workspace = create_upgrade_workspace()
        .map_err(|error| format!("could not create a private temporary directory: {error}"))?;
    let installer_path = workspace.path.join("install.sh");
    let curl_args = validate_and_build_curl_args(&installer_url, &installer_path)?;

    write_stdout(&format!(
        "Downloading the Aura installer from {installer_url}\n"
    ));
    let download = Command::new("curl")
        .args(curl_args)
        .status()
        .map_err(|error| format!("could not start curl; install curl and try again: {error}"))?;
    if !download.success() {
        return Err(format!(
            "could not download the installer (curl exited with {download})"
        ));
    }

    let metadata = fs::symlink_metadata(&installer_path)
        .map_err(|error| format!("could not inspect the downloaded installer: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err("the downloaded installer is not a regular file".to_string());
    }
    if metadata.len() == 0 || metadata.len() > MAX_UPGRADE_INSTALLER_BYTES {
        return Err(format!(
            "the downloaded installer has an invalid size of {} bytes",
            metadata.len()
        ));
    }

    let mut install = Command::new("sh");
    install.arg(&installer_path);
    if std::env::var_os("AURA_INSTALL_PREFIX").is_none() {
        if let Some(prefix) = active_install_prefix() {
            install.env("AURA_INSTALL_PREFIX", prefix);
        }
    }
    let status = install
        .status()
        .map_err(|error| format!("could not start the installer with `sh`: {error}"))?;
    if !status.success() {
        return Err(format!("the installer exited with {status}"));
    }
    Ok(())
}

fn active_install_prefix() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let bin_directory = executable.parent()?;
    if bin_directory.file_name()?.to_str()? != "bin" {
        return None;
    }
    bin_directory.parent().map(Path::to_path_buf)
}

fn create_upgrade_workspace() -> io::Result<UpgradeWorkspace> {
    let root = std::env::temp_dir();
    for attempt in 0..16_u32 {
        let path = root.join(format!(
            "aura-upgrade-{}-{}-{attempt}",
            std::process::id(),
            system_time_nanos()
        ));
        match create_private_directory(&path) {
            Ok(()) => return Ok(UpgradeWorkspace { path }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique upgrade workspace",
    ))
}

fn handle_new_command(args: Vec<String>) {
    let [path] = args.as_slice() else {
        eprintln!("usage: aura new <project-path>");
        process::exit(2);
    };
    let project = PathBuf::from(path);
    if project.exists() {
        eprintln!(
            "refusing to overwrite existing path `{}`",
            project.display()
        );
        process::exit(1);
    }
    let Some(package_name) = project.file_name().and_then(|name| name.to_str()) else {
        eprintln!("project path must end in a valid UTF-8 package name");
        process::exit(2);
    };
    let valid_name = package_name.chars().enumerate().all(|(index, character)| {
        character.is_ascii_alphanumeric() || character == '_' || (character == '-' && index > 0)
    }) && package_name
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic());
    if !valid_name {
        eprintln!(
            "package name `{package_name}` must start with a letter and contain only ASCII letters, digits, `_`, or `-`"
        );
        process::exit(2);
    }
    let manifest_name = package_name.replace('-', "_");

    let source_dir = project.join("src");
    let tests_dir = project.join("tests");
    if let Err(error) =
        fs::create_dir_all(&source_dir).and_then(|()| fs::create_dir_all(&tests_dir))
    {
        eprintln!("failed to create `{}`: {error}", source_dir.display());
        process::exit(1);
    }
    // A new package starts at `strict` (ADR-0294): every check is proved and
    // every public function has a contract.
    let manifest = format!(
        "[package]\nname = \"{manifest_name}\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[verify]\nlevel = \"strict\"\n"
    );
    if let Err(error) = fs::write(project.join("Aura.toml"), manifest)
        .and_then(|()| fs::write(project.join(".gitignore"), "target/\n"))
        .and_then(|()| {
            fs::write(
                source_dir.join("main.au"),
                "def main() -> int32:\n    print(\"Hello from Aura\")\n    return 0\n",
            )
        })
        .and_then(|()| {
            fs::write(
                tests_dir.join("smoke.au"),
                "def main() -> int32:\n    return 0\n",
            )
        })
    {
        let _ = fs::remove_dir_all(&project);
        eprintln!(
            "failed to create Aura project `{}`: {error}",
            project.display()
        );
        process::exit(1);
    }
    write_stdout(&format!("created `{}`\n", project.display()));
}

fn handle_fmt_command(args: Vec<String>) {
    let mut check_only = false;
    let mut from_stdin = false;
    let mut inputs = Vec::new();
    for argument in args {
        if argument == "--check" {
            check_only = true;
        } else if argument == "--stdin" {
            from_stdin = true;
        } else if argument.starts_with('-') {
            eprintln!("unknown aura fmt option `{argument}`");
            process::exit(2);
        } else {
            inputs.push(PathBuf::from(argument));
        }
    }
    if from_stdin {
        if !inputs.is_empty() {
            eprintln!("aura fmt --stdin does not take source paths");
            process::exit(2);
        }
        let mut source = String::new();
        io::stdin()
            .read_to_string(&mut source)
            .unwrap_or_else(|error| {
                eprintln!("failed to read standard input: {error}");
                process::exit(1);
            });
        let formatted = format_or_exit(
            "<stdin>",
            &source,
            FormatSettings::for_directory(Path::new(".")),
        );
        if check_only {
            if formatted != source {
                eprintln!("would format `<stdin>`");
                process::exit(1);
            }
        } else {
            write_stdout(&formatted);
        }
        return;
    }
    if inputs.is_empty() {
        inputs.push(PathBuf::from("."));
    }
    let paths = collect_aura_source_paths(&inputs).unwrap_or_else(|error| {
        eprintln!("{error}");
        process::exit(1);
    });
    let mut changed = Vec::new();
    for path in paths {
        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            eprintln!("failed to read `{}`: {error}", path.display());
            process::exit(1);
        });
        let formatted = format_or_exit(
            &path.display().to_string(),
            &source,
            FormatSettings::for_path(&path),
        );
        if source != formatted {
            changed.push(path.clone());
            if !check_only {
                fs::write(&path, formatted).unwrap_or_else(|error| {
                    eprintln!("failed to write `{}`: {error}", path.display());
                    process::exit(1);
                });
            }
        }
    }
    if check_only && !changed.is_empty() {
        for path in changed {
            eprintln!("would format `{}`", path.display());
        }
        process::exit(1);
    }
}

/// `aura doc`: checks each source and writes one API page per module.
fn handle_doc_command(args: Vec<String>) {
    let mut json = false;
    let mut out_dir = None;
    let mut html_dir = None;
    let mut inputs = Vec::new();
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        if argument == "--json" {
            json = true;
        } else if argument == "--out" {
            let Some(dir) = args.next() else {
                eprintln!("aura doc --out requires a directory");
                process::exit(2);
            };
            out_dir = Some(PathBuf::from(dir));
        } else if argument == "--html" {
            let Some(dir) = args.next().filter(|dir| !dir.starts_with('-')) else {
                eprintln!("aura doc --html requires a directory");
                process::exit(2);
            };
            html_dir = Some(PathBuf::from(dir));
        } else if argument.starts_with('-') {
            eprintln!("unknown aura doc option `{argument}`");
            process::exit(2);
        } else {
            inputs.push(PathBuf::from(argument));
        }
    }
    if html_dir.is_some() && (json || out_dir.is_some()) {
        eprintln!("aura doc --html cannot be combined with --json or --out");
        process::exit(2);
    }
    if inputs.is_empty() {
        inputs.push(PathBuf::from("."));
    }
    let mut names = std::collections::BTreeSet::new();
    let mut pages: Vec<(String, String)> = Vec::new();
    let mut html_modules = Vec::new();
    for input in &inputs {
        let package_sources = input.join("src");
        let input = if html_dir.is_some()
            && input.join("Aura.toml").is_file()
            && package_sources.is_dir()
        {
            &package_sources
        } else {
            input
        };
        let paths =
            collect_aura_source_paths(std::slice::from_ref(input)).unwrap_or_else(|error| {
                eprintln!("{error}");
                process::exit(1);
            });
        for path in paths {
            let name = doc_module_name(input, &path);
            let program = check_path(&path).unwrap_or_else(|error| {
                let display = path.display().to_string();
                let source = fs::read_to_string(&path).unwrap_or_default();
                emit_diagnostic(DiagnosticFormat::Human, &display, &source, &error);
                process::exit(1);
            });
            if !names.insert(name.clone()) {
                eprintln!("aura doc found two modules named `{name}`; document them separately");
                process::exit(1);
            }
            let module = aura_compiler::analysis::api_module_from_program(&name, &program);
            if html_dir.is_some() {
                let source = fs::read_to_string(&path).unwrap_or_else(|error| {
                    eprintln!("failed to read `{}`: {error}", path.display());
                    process::exit(1);
                });
                html_modules.push(doc_html::Module::new(module, &program, source));
                continue;
            }
            let page = if json {
                serde_json::to_string(&module).expect("API documentation serializes") + "\n"
            } else {
                aura_compiler::analysis::render_api_markdown(&module)
            };
            pages.push((name, page));
        }
    }
    if let Some(directory) = html_dir {
        doc_html::write_site(&directory, &mut html_modules).unwrap_or_else(|error| {
            eprintln!(
                "failed to write the API site in `{}`: {error}",
                directory.display()
            );
            process::exit(1);
        });
        write_stdout(&format!(
            "wrote {}\n",
            directory.join("index.html").display()
        ));
        return;
    }
    let Some(out_dir) = out_dir else {
        let separator = if json { "" } else { "\n" };
        let text = pages
            .into_iter()
            .map(|(_, page)| page)
            .collect::<Vec<_>>()
            .join(separator);
        write_stdout(&text);
        return;
    };
    fs::create_dir_all(&out_dir).unwrap_or_else(|error| {
        eprintln!("failed to create `{}`: {error}", out_dir.display());
        process::exit(1);
    });
    for (name, page) in pages {
        let path = out_dir.join(format!("{name}.{}", if json { "json" } else { "md" }));
        fs::write(&path, page).unwrap_or_else(|error| {
            eprintln!("failed to write `{}`: {error}", path.display());
            process::exit(1);
        });
        write_stdout(&format!("wrote {}\n", path.display()));
    }
}

/// A module's documentation name: the file stem for a file argument, or the
/// dotted path below a directory argument.
fn doc_module_name(input: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(input).unwrap_or(path);
    let relative = if relative.as_os_str().is_empty() {
        Path::new(path.file_name().unwrap_or_default())
    } else {
        relative
    };
    relative
        .with_extension("")
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(".")
}

fn format_or_exit(
    label: &str,
    source: &str,
    settings: Result<FormatSettings, Diagnostic>,
) -> String {
    match format_with_settings(source, settings) {
        Ok(formatted) => formatted,
        Err(FormatError::Syntax(error)) => {
            eprintln!("{}", error.render_with_source(label, source));
            process::exit(1);
        }
        Err(FormatError::Unstable(message)) => {
            eprintln!("`{label}`: {message}");
            process::exit(1);
        }
    }
}

/// Syntax and settings errors share the formatter's existing diagnostic path.
fn format_with_settings(
    source: &str,
    settings: Result<FormatSettings, Diagnostic>,
) -> Result<String, FormatError> {
    let settings = settings.map_err(FormatError::Syntax)?;
    format_source_with_settings(source, &settings)
}

fn collect_aura_source_paths(inputs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    const MAX_SOURCE_WALK_DEPTH: usize = 64;

    fn visit(
        path: &Path,
        paths: &mut Vec<PathBuf>,
        visited_dirs: &mut std::collections::BTreeSet<PathBuf>,
        depth: usize,
        is_top_level: bool,
    ) -> Result<(), String> {
        if depth > MAX_SOURCE_WALK_DEPTH {
            return Ok(());
        }
        if !is_top_level {
            let Ok(meta) = fs::symlink_metadata(path) else {
                return Ok(());
            };
            if meta.file_type().is_symlink() {
                return Ok(());
            }
        }
        if path.is_file() {
            if path.extension().and_then(|extension| extension.to_str()) == Some("au") {
                paths.push(path.to_path_buf());
            }
            return Ok(());
        }
        if !path.is_dir() {
            return Err(format!(
                "Aura source path `{}` does not exist",
                path.display()
            ));
        }
        let canonical =
            aura_compiler::host_path::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !visited_dirs.insert(canonical) {
            return Ok(());
        }
        for entry in fs::read_dir(path)
            .map_err(|error| format!("failed to read `{}`: {error}", path.display()))?
        {
            let entry = entry.map_err(|error| {
                format!("failed to read entry under `{}`: {error}", path.display())
            })?;
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let child = entry.path();
            let name = child
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if file_type.is_dir()
                && (name.starts_with('.') || matches!(name, "target" | "node_modules"))
            {
                continue;
            }
            visit(&child, paths, visited_dirs, depth + 1, false)?;
        }
        Ok(())
    }

    let mut paths = Vec::new();
    let mut visited_dirs = std::collections::BTreeSet::new();
    for input in inputs {
        visit(input, &mut paths, &mut visited_dirs, 0, true)?;
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

fn handle_test_command(args: Vec<String>) {
    #[path = "test_contracts_cmd/mod.rs"]
    mod test_contracts_cmd;
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--contracts")
    {
        process::exit(test_contracts_cmd::run(args));
    }
    let mut timeout_ms = 30_000u64;
    let mut filter = None;
    let mut format = TestReportFormat::Human;
    let mut verify = false;
    let mut no_verify = false;
    let mut coverage_options = test_coverage::Options::default();
    let mut inputs = Vec::new();
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        if argument == "--timeout-ms" {
            timeout_ms = args
                .next()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|value| *value > 0)
                .unwrap_or_else(|| {
                    eprintln!("aura test --timeout-ms requires a positive integer");
                    process::exit(2);
                });
        } else if argument == "-k" {
            if filter.is_some() {
                eprintln!("aura test -k may appear only once");
                process::exit(2);
            }
            let value = args.next().unwrap_or_else(|| {
                eprintln!("aura test -k requires a non-empty substring");
                process::exit(2);
            });
            if value.is_empty() {
                eprintln!("aura test -k requires a non-empty substring");
                process::exit(2);
            }
            filter = Some(value);
        } else if argument == "--format" {
            let value = args.next().unwrap_or_else(|| {
                eprintln!("aura test --format requires `json`");
                process::exit(2);
            });
            if value != "json" || format == TestReportFormat::Json {
                eprintln!("aura test --format accepts `json` exactly once");
                process::exit(2);
            }
            format = TestReportFormat::Json;
        } else if argument == "--verify" {
            verify = true;
        } else if argument == verify_gate::NO_VERIFY {
            no_verify = true;
        } else {
            match coverage_options.consume(&argument, &mut args) {
                Ok(true) => {}
                Ok(false) if !argument.starts_with('-') => inputs.push(PathBuf::from(argument)),
                Ok(false) => {
                    eprintln!("unknown aura test option `{argument}`");
                    process::exit(2);
                }
                Err(error) => {
                    eprintln!("aura test: error[AU2112]: {error}");
                    process::exit(2);
                }
            }
        }
    }
    if let Err(error) = coverage_options.validate() {
        eprintln!("aura test: error[AU2112]: {error}");
        process::exit(2);
    }
    // `--verify` proves the package's checks first. A failed check fails
    // the run before any test starts.
    let verification = verify.then(|| {
        let options = aura_compiler::verify::Options {
            cache_dir: verify_cache_root(),
            ..aura_compiler::verify::Options::default()
        };
        let package = verify_package(&[], &options);
        let passes = package.passes(aura_compiler::verify::Deny::default());
        let verify_format = match format {
            TestReportFormat::Human => Some(DiagnosticFormat::Human),
            TestReportFormat::Json if !passes => Some(DiagnosticFormat::Json),
            TestReportFormat::Json => None,
        };
        if let Some(verify_format) = verify_format {
            write_package_verification(verify_format, &package, false);
        }
        if !passes {
            process::exit(1);
        }
        package.totals()
    });
    // With no inputs, the package's own modules run their `example`
    // clauses too (ADR-0232).
    let example_sources = if inputs.is_empty() && Path::new("src").is_dir() {
        collect_aura_source_paths(&[PathBuf::from("src")]).unwrap_or_default()
    } else {
        Vec::new()
    };
    let inputs = if inputs.is_empty() {
        vec![PathBuf::from("tests")]
    } else {
        inputs
    };
    let mut paths = collect_aura_source_paths(&inputs).unwrap_or_else(|error| {
        if example_sources.is_empty() {
            eprintln!("{error}");
            process::exit(1);
        }
        Vec::new()
    });
    let test_paths = paths.len();
    let extra: Vec<PathBuf> = example_sources
        .into_iter()
        .filter(|path| has_example_clause(path) && !paths.contains(path))
        .collect();
    paths.extend(extra);
    if paths.is_empty() {
        eprintln!("no Aura test files found");
        process::exit(1);
    }
    // Each test program is verified at its package's level before any
    // test runs (ADR-0224).
    let gate_format = match format {
        TestReportFormat::Human => DiagnosticFormat::Human,
        TestReportFormat::Json => DiagnosticFormat::Json,
    };
    if no_verify {
        verify_gate::verify_or_exit(
            &verify_gate::Entry {
                path: "tests",
                source: "",
                from_stdin: false,
                gate_self: false,
            },
            gate_format,
            true,
        );
    } else {
        for path in &paths {
            let path = path.display().to_string();
            verify_gate::verify_or_exit(
                &verify_gate::Entry {
                    path: &path,
                    source: "",
                    from_stdin: false,
                    gate_self: false,
                },
                gate_format,
                false,
            );
        }
    }

    let mut records = Vec::new();
    let mut discovery_outputs = Vec::new();
    let mut coverage = coverage_options
        .enabled
        .then(aura_compiler::mir_coverage::Coverage::default);
    for (index, path) in paths.into_iter().enumerate() {
        let examples_only = index >= test_paths;
        let source = fs::read_to_string(&path).unwrap_or_else(|error| {
            eprintln!("failed to read `{}`: {error}", path.display());
            process::exit(1);
        });
        let rendered = normalized_test_display_path(&path);

        let lowered = match &mut coverage {
            Some(coverage) => coverage.lower_test_file(&path),
            None => lower_path_to_checked_mir(&path),
        };
        let checked = match lowered {
            Ok(module) => module,
            Err(error) => {
                records.push(TestRecord::failed_diagnostic(
                    rendered.clone(),
                    rendered,
                    0,
                    error,
                    source,
                ));
                continue;
            }
        };
        let _package = build_options::package_scope(&path, DiagnosticFormat::Human);
        let syntax = aura_compiler::parse_path_with_source(&path, &source)
            .expect("a source module that lowered successfully must still parse successfully");
        let checked = std::sync::Arc::new(checked);

        let hooks = match discover_test_hooks(&syntax) {
            Ok(hooks) => hooks,
            Err(error) => {
                records.push(TestRecord::failed_diagnostic(
                    rendered.clone(),
                    rendered,
                    0,
                    error,
                    source,
                ));
                continue;
            }
        };
        let discovery = if examples_only {
            Ok(TestDiscovery {
                cases: Vec::new(),
                outputs: Vec::new(),
                declared_tests: true,
            })
        } else {
            discover_test_cases(&path, checked.clone(), &syntax, timeout_ms)
        };
        let discovery = match discovery {
            Ok(discovery) => discovery,
            Err(failure) => {
                let registration_name = failure.name.clone();
                records.push(TestRecord::from_execution(
                    registration_name,
                    rendered,
                    source,
                    failure.execution,
                ));
                continue;
            }
        };
        let declared_tests = discovery.declared_tests;
        let cases = discovery.cases;
        discovery_outputs.extend(discovery.outputs);
        let examples = example_cases(&rendered, &syntax);
        // A module whose only cases are its examples is not run whole.
        let mut cases = if !declared_tests && examples.is_empty() {
            vec![DiscoveredTestCase {
                name: rendered.clone(),
                entry: None,
            }]
        } else {
            cases
        };
        cases.extend(examples);
        for case in cases {
            if !test_name_matches_filter(&case.name, filter.as_deref()) {
                continue;
            }
            let execution = run_test_case(
                &path,
                checked.clone(),
                case.entry,
                hooks.clone(),
                timeout_ms,
            );
            records.push(TestRecord::from_execution(
                case.name,
                rendered.clone(),
                source.clone(),
                execution,
            ));
        }
    }

    let passed = records
        .iter()
        .filter(|record| record.failure.is_none())
        .count();
    let failed = records.len() - passed;
    let coverage = coverage.map(|coverage| coverage.report());
    let coverage_error = coverage
        .as_ref()
        .and_then(|files| coverage_options.write_reports(files).err());
    match format {
        TestReportFormat::Human => {
            for output in &discovery_outputs {
                write_stdout(&output.stdout);
            }
            for record in &records {
                record.write_human();
            }
            write_stdout(&format!("{passed} passed; {failed} failed\n"));
            if let Some(files) = &coverage {
                write_stdout(&test_coverage::human_summary(files));
            }
        }
        TestReportFormat::Json => {
            let tests = records.iter().map(TestRecord::json).collect::<Vec<_>>();
            let mut report = serde_json::json!({
                "schema_version": 1,
                "summary": {
                    "selected": records.len(),
                    "passed": passed,
                    "failed": failed,
                },
                "tests": tests,
            });
            if let Some(totals) = &verification {
                report["verification"] = verify_totals_json(totals);
            }
            if let Some(files) = &coverage {
                report["coverage"] = test_coverage::json_summary(files);
            }
            if !discovery_outputs.is_empty() {
                report["discovery"] = JsonValue::Array(
                    discovery_outputs
                        .iter()
                        .map(TestDiscoveryOutput::json)
                        .collect(),
                );
            }
            write_stdout(&format!("{report}\n"));
        }
    }
    if let Some(error) = &coverage_error {
        eprintln!("aura test: error[AU4041]: failed to write coverage report: {error}");
    }
    if failed > 0 || coverage_error.is_some() {
        process::exit(1);
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TestReportFormat {
    Human,
    Json,
}

#[derive(Clone, Default)]
struct TestHooks {
    setup: Option<String>,
    teardown: Option<String>,
}

struct DiscoveredTestCase {
    name: String,
    entry: Option<String>,
}

struct DiscoveryFailure {
    name: String,
    execution: TestExecution,
}

struct TestDiscovery {
    declared_tests: bool,
    cases: Vec<DiscoveredTestCase>,
    outputs: Vec<TestDiscoveryOutput>,
}

struct TestDiscoveryOutput {
    name: String,
    file: String,
    stdout: String,
}

impl TestDiscoveryOutput {
    fn json(&self) -> JsonValue {
        serde_json::json!({
            "name": self.name,
            "file": self.file,
            "stdout": self.stdout,
        })
    }
}

fn test_name_matches_filter(name: &str, filter: Option<&str>) -> bool {
    filter.is_none_or(|filter| name.contains(filter))
}

fn normalized_test_display_path(path: &Path) -> String {
    let absolute =
        aura_compiler::host_path::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let display = std::env::current_dir()
        .ok()
        .and_then(|cwd| aura_compiler::host_path::canonicalize(cwd).ok())
        .and_then(|cwd| absolute.strip_prefix(cwd).ok().map(Path::to_path_buf))
        .unwrap_or(absolute);
    display.to_string_lossy().replace('\\', "/")
}

fn discover_test_hooks(syntax: &aura_compiler::ast::Module) -> Result<TestHooks, Diagnostic> {
    use aura_compiler::ast::{AssignTarget, Item, Stmt};

    for constant in &syntax.constants {
        if matches!(constant.name.as_str(), "setup" | "teardown") {
            return Err(Diagnostic::coded_at(
                "AU2999",
                constant.span,
                format!("test hook `{}` must be a module function", constant.name),
            ));
        }
    }
    for item in &syntax.items {
        if !matches!(item, Item::Function(_)) && matches!(item.name(), "setup" | "teardown") {
            return Err(Diagnostic::coded_at(
                "AU2999",
                match item {
                    Item::TypeAlias(decl) => decl.span,
                    Item::Class(decl) => decl.span,
                    Item::Enum(decl) => decl.span,
                    Item::ExternFunction(decl) => decl.name_span,
                    Item::ExternOpaqueClass(decl) => decl.name_span,
                    Item::Trait(decl) => decl.span,
                    Item::Impl(decl) => decl.span,
                    Item::Function(_) => unreachable!("function items were excluded"),
                },
                format!("test hook `{}` must be a module function", item.name()),
            ));
        }
    }
    for statement in &syntax.top_level_stmts {
        let (name, span) = match statement {
            Stmt::Assign(assign) => match &assign.target {
                AssignTarget::Name(name) => (name.as_str(), assign.span),
                _ => continue,
            },
            Stmt::Destructure(destructure) => match destructure.target.name() {
                Some(name) => (name, destructure.span),
                None => continue,
            },
            _ => continue,
        };
        if matches!(name, "setup" | "teardown") {
            return Err(Diagnostic::coded_at(
                "AU2999",
                span,
                format!("test hook `{name}` must be a module function"),
            ));
        }
    }

    let mut hooks = TestHooks::default();
    for function in syntax.items.iter().filter_map(|item| match item {
        Item::Function(function) => Some(function),
        _ => None,
    }) {
        let slot = match function.name.as_str() {
            "setup" => &mut hooks.setup,
            "teardown" => &mut hooks.teardown,
            _ => continue,
        };
        if function.receiver.is_some()
            || !function.params.is_empty()
            || !is_none_type_ref(&function.return_type)
        {
            return Err(Diagnostic::coded_at(
                "AU2999",
                function.span,
                format!(
                    "test hook `{}` must be parameterless and return `None`",
                    function.name
                ),
            ));
        }
        *slot = Some(function.name.clone());
    }
    Ok(hooks)
}

/// Whether the module at `path` may hold an `example` clause: a cheap
/// look at its text before the module is compiled for `aura test`.
fn has_example_clause(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|source| {
        source.lines().any(|line| {
            line.trim_start()
                .strip_prefix(aura_compiler::ast::EXAMPLE_KEYWORD)
                .is_some_and(|rest| rest.starts_with(' '))
        })
    })
}

/// A test case for each `example` clause of the module: each runs the
/// hidden function that asserts the example (ADR-0232).
fn example_cases(rendered: &str, syntax: &aura_compiler::ast::Module) -> Vec<DiscoveredTestCase> {
    syntax
        .items
        .iter()
        .filter_map(|item| match item {
            aura_compiler::ast::Item::Function(function) => {
                let (owner, _) = aura_compiler::ast::example_owner(&function.name)?;
                Some(DiscoveredTestCase {
                    name: format!("{rendered}::example {owner} (line {})", function.span.line),
                    entry: Some(function.name.clone()),
                })
            }
            _ => None,
        })
        .collect()
}

fn discover_test_cases(
    path: &Path,
    checked: std::sync::Arc<CheckedMirModule>,
    syntax: &aura_compiler::ast::Module,
    timeout_ms: u64,
) -> Result<TestDiscovery, Box<DiscoveryFailure>> {
    use aura_compiler::ast::Item;

    let rendered = normalized_test_display_path(path);
    let mut cases = Vec::new();
    let mut outputs = Vec::new();
    let test_functions = syntax
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(function) if function.name.starts_with("test_") => Some(function),
            _ => None,
        })
        .collect::<Vec<_>>();
    let declared_tests = !test_functions.is_empty();
    for function in test_functions {
        let base_name = format!("{rendered}::{}", function.name);
        if !function.params.is_empty() {
            return Err(discovery_reason(
                base_name,
                format!("test function `{}` must be parameterless", function.name),
            ));
        }
        if is_none_type_ref(&function.return_type) {
            cases.push(DiscoveredTestCase {
                name: base_name,
                entry: Some(function.name.clone()),
            });
            continue;
        }
        if !is_test_registration_type_ref(&function.return_type) {
            return Err(discovery_reason(
                base_name,
                format!(
                    "test function `{}` must return `None` or `list[(str, def() -> None)]`",
                    function.name
                ),
            ));
        }

        let registration = run_test_entry_with_timeout(
            path,
            checked.clone(),
            Some(function.name.clone()),
            timeout_ms,
        );
        let registration_stdout = registration.stdout.clone();
        let output = match registration.failure {
            None => registration.value.expect("a successful entry has a value"),
            Some(failure) => {
                return Err(Box::new(DiscoveryFailure {
                    name: base_name,
                    execution: TestExecution {
                        failure: Some(failure),
                        secondary_failure: None,
                        stdout: registration.stdout,
                        duration_ms: registration.duration_ms,
                    },
                }));
            }
        };
        if !registration_stdout.is_empty() {
            outputs.push(TestDiscoveryOutput {
                name: base_name.clone(),
                file: rendered.clone(),
                stdout: registration_stdout,
            });
        }
        let Value::Vec(entries) = output else {
            return Err(discovery_reason(
                base_name,
                "test registration did not return a list".to_string(),
            ));
        };
        let mut labels = std::collections::BTreeSet::new();
        for entry in entries.elements {
            let Value::Tuple(mut tuple) = entry else {
                return Err(discovery_reason(
                    base_name,
                    "test registration entries must be `(str, def() -> None)` tuples".to_string(),
                ));
            };
            if tuple.elements.len() != 2 {
                return Err(discovery_reason(
                    base_name,
                    "test registration entries must contain exactly a label and case".to_string(),
                ));
            }
            let case_value = tuple.elements.pop().expect("tuple length checked");
            let label_value = tuple.elements.pop().expect("tuple length checked");
            let Value::String(label) = label_value else {
                return Err(discovery_reason(
                    base_name,
                    "test registration labels must be strings".to_string(),
                ));
            };
            if label.is_empty() {
                return Err(discovery_reason(
                    base_name,
                    "test registration labels must be non-empty".to_string(),
                ));
            }
            if !labels.insert(label.clone()) {
                return Err(discovery_reason(
                    base_name,
                    format!("duplicate test registration label `{label}`"),
                ));
            }
            let Value::Function(case) = case_value else {
                return Err(discovery_reason(
                    base_name,
                    "test registration cases must be function values".to_string(),
                ));
            };
            // The runner calls each case by name in a fresh run, so a case
            // cannot carry a closure's captured values.
            if case.closure_environment.is_some() {
                return Err(discovery_reason(
                    base_name,
                    format!(
                        "test case `{label}` captures values; register a named function or a capture-free lambda"
                    ),
                ));
            }
            if !is_parameterless_none_callable(&case.signature) {
                return Err(discovery_reason(
                    base_name,
                    format!("registered case `{label}` must be parameterless and return `None`"),
                ));
            }
            cases.push(DiscoveredTestCase {
                name: format!("{base_name}[{label}]"),
                entry: Some(case.name.clone()),
            });
        }
    }
    Ok(TestDiscovery {
        declared_tests,
        cases,
        outputs,
    })
}

fn is_none_type_ref(ty: &aura_compiler::ast::TypeRef) -> bool {
    matches!(
        &ty.kind,
        aura_compiler::ast::TypeRefKind::Named { name, args }
            if name == "None" && args.is_empty()
    )
}

fn is_test_registration_type_ref(ty: &aura_compiler::ast::TypeRef) -> bool {
    use aura_compiler::ast::TypeRefKind;
    let TypeRefKind::Named { name, args } = &ty.kind else {
        return false;
    };
    if name != "list" || args.len() != 1 {
        return false;
    }
    let TypeRefKind::Tuple(elements) = &args[0].kind else {
        return false;
    };
    if elements.len() != 2 {
        return false;
    }
    let label_is_str = matches!(
        &elements[0].kind,
        TypeRefKind::Named { name, args } if name == "str" && args.is_empty()
    );
    let case_is_function = matches!(
        &elements[1].kind,
        TypeRefKind::Function { params, return_type, .. }
            if params.is_empty() && is_none_type_ref(return_type)
    );
    label_is_str && case_is_function
}

fn is_parameterless_none_callable(ty: &aura_compiler::sema::Type) -> bool {
    use aura_compiler::sema::Type;
    match ty {
        Type::Function {
            params,
            return_type,
        } => params.is_empty() && **return_type == Type::Unit,
        _ => false,
    }
}

fn discovery_reason(name: String, reason: String) -> Box<DiscoveryFailure> {
    Box::new(DiscoveryFailure {
        name,
        execution: TestExecution::failed(TestFailure::Reason(reason), 0, String::new()),
    })
}

enum TestFailure {
    Reason(String),
    Diagnostic(Diagnostic),
}

struct TestEntryExecution {
    value: Option<Value>,
    failure: Option<TestFailure>,
    stdout: String,
    duration_ms: u64,
}

struct TestExecution {
    failure: Option<TestFailure>,
    secondary_failure: Option<TestFailure>,
    stdout: String,
    duration_ms: u64,
}

impl TestExecution {
    fn failed(failure: TestFailure, duration_ms: u64, stdout: String) -> Self {
        Self {
            failure: Some(failure),
            secondary_failure: None,
            stdout,
            duration_ms,
        }
    }
}

fn run_test_case(
    path: &Path,
    checked: std::sync::Arc<CheckedMirModule>,
    entry: Option<String>,
    hooks: TestHooks,
    timeout_ms: u64,
) -> TestExecution {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let captured_stdout = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let worker_stdout = captured_stdout.clone();
    let started_at = std::time::Instant::now();
    let started = std::thread::Builder::new()
        .name(format!("aura-test-{}", path.display()))
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let mut primary = None;
            let mut secondary = None;
            if let Some(setup) = hooks.setup.as_deref() {
                let stage = run_test_entry(
                    &checked,
                    Some(setup),
                    Some(test_stdout_sink(worker_stdout.clone())),
                );
                primary = stage.failure;
            }
            if primary.is_none() {
                let stage = run_test_entry(
                    &checked,
                    entry.as_deref(),
                    Some(test_stdout_sink(worker_stdout.clone())),
                );
                primary = stage.failure;
            }
            if let Some(teardown) = hooks.teardown.as_deref() {
                let stage = run_test_entry(
                    &checked,
                    Some(teardown),
                    Some(test_stdout_sink(worker_stdout)),
                );
                if let Some(teardown_failure) = stage.failure {
                    if primary.is_some() {
                        secondary = Some(teardown_failure);
                    } else {
                        primary = Some(teardown_failure);
                    }
                }
            }
            let _ = sender.send((primary, secondary));
        });
    if let Err(error) = started {
        return TestExecution::failed(
            TestFailure::Reason(format!("failed to start test: {error}")),
            0,
            String::new(),
        );
    }

    match receiver.recv_timeout(std::time::Duration::from_millis(timeout_ms)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => TestExecution::failed(
            TestFailure::Reason(format!("timed out after {timeout_ms}ms")),
            elapsed_millis(started_at),
            snapshot_test_stdout(&captured_stdout),
        ),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => TestExecution::failed(
            TestFailure::Reason("test worker disconnected".to_string()),
            elapsed_millis(started_at),
            snapshot_test_stdout(&captured_stdout),
        ),
        Ok((failure, secondary_failure)) => TestExecution {
            failure,
            secondary_failure,
            stdout: snapshot_test_stdout(&captured_stdout),
            duration_ms: elapsed_millis(started_at),
        },
    }
}

fn test_stdout_sink(stdout: std::sync::Arc<std::sync::Mutex<String>>) -> aura_compiler::StdoutSink {
    std::sync::Arc::new(move |chunk: &str| {
        stdout
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_str(chunk);
    })
}

fn snapshot_test_stdout(stdout: &std::sync::Arc<std::sync::Mutex<String>>) -> String {
    stdout
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn run_test_entry(
    checked: &CheckedMirModule,
    entry: Option<&str>,
    stdout_sink: Option<aura_compiler::StdoutSink>,
) -> TestEntryExecution {
    let result = run_checked_mir_entry_with_stdout_sink_and_program_args(
        checked,
        entry,
        stdout_sink,
        Vec::new(),
    );
    match result {
        Ok(output) => {
            let failure = match &output.value {
                Value::Int(code) if code.as_i128() != Some(0) => {
                    Some(TestFailure::Reason("non-zero main return".to_string()))
                }
                _ => None,
            };
            TestEntryExecution {
                value: Some(output.value),
                failure,
                stdout: String::new(),
                duration_ms: 0,
            }
        }
        Err(error) => TestEntryExecution {
            value: None,
            failure: Some(TestFailure::Diagnostic(error)),
            stdout: String::new(),
            duration_ms: 0,
        },
    }
}

fn run_test_entry_with_timeout(
    path: &Path,
    checked: std::sync::Arc<CheckedMirModule>,
    entry: Option<String>,
    timeout_ms: u64,
) -> TestEntryExecution {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let path = path.to_path_buf();
    let captured_stdout = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let worker_stdout = captured_stdout.clone();
    let started_at = std::time::Instant::now();
    let started = std::thread::Builder::new()
        .name(format!("aura-test-registration-{}", path.display()))
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let _ = sender.send(run_test_entry(
                &checked,
                entry.as_deref(),
                Some(test_stdout_sink(worker_stdout)),
            ));
        });
    if let Err(error) = started {
        return TestEntryExecution {
            value: None,
            failure: Some(TestFailure::Reason(format!(
                "failed to start test registration: {error}"
            ))),
            stdout: snapshot_test_stdout(&captured_stdout),
            duration_ms: 0,
        };
    }
    match receiver.recv_timeout(std::time::Duration::from_millis(timeout_ms)) {
        Ok(mut execution) => {
            execution.stdout = snapshot_test_stdout(&captured_stdout);
            execution.duration_ms = elapsed_millis(started_at);
            execution
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => TestEntryExecution {
            value: None,
            failure: Some(TestFailure::Reason(format!(
                "test registration timed out after {timeout_ms}ms"
            ))),
            stdout: snapshot_test_stdout(&captured_stdout),
            duration_ms: elapsed_millis(started_at),
        },
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => TestEntryExecution {
            value: None,
            failure: Some(TestFailure::Reason(
                "test registration worker disconnected".to_string(),
            )),
            stdout: snapshot_test_stdout(&captured_stdout),
            duration_ms: elapsed_millis(started_at),
        },
    }
}

fn elapsed_millis(started_at: std::time::Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

struct TestRecord {
    name: String,
    file: String,
    source: String,
    duration_ms: u64,
    stdout: String,
    failure: Option<TestFailure>,
    secondary_failure: Option<TestFailure>,
}

impl TestRecord {
    fn from_execution(
        name: String,
        file: String,
        source: String,
        execution: TestExecution,
    ) -> Self {
        Self {
            name,
            file,
            source,
            duration_ms: execution.duration_ms,
            stdout: execution.stdout,
            failure: execution.failure,
            secondary_failure: execution.secondary_failure,
        }
    }

    fn failed_diagnostic(
        name: String,
        file: String,
        duration_ms: u64,
        diagnostic: Diagnostic,
        source: String,
    ) -> Self {
        Self {
            name,
            file,
            source,
            duration_ms,
            stdout: String::new(),
            failure: Some(TestFailure::Diagnostic(diagnostic)),
            secondary_failure: None,
        }
    }

    fn write_human(&self) {
        if !self.stdout.is_empty() {
            write_stdout(&self.stdout);
        }
        match &self.failure {
            None => write_stdout(&format!("ok {}\n", self.name)),
            Some(TestFailure::Reason(reason)) => eprintln!("FAILED {} ({reason})", self.name),
            Some(TestFailure::Diagnostic(error)) => eprintln!(
                "FAILED {}\n{}",
                self.name,
                error.render_with_source(&self.file, &self.source)
            ),
        }
        if let Some(secondary) = &self.secondary_failure {
            match secondary {
                TestFailure::Reason(reason) => {
                    eprintln!("teardown also failed for {} ({reason})", self.name)
                }
                TestFailure::Diagnostic(error) => eprintln!(
                    "teardown also failed for {}\n{}",
                    self.name,
                    error.render_with_source(&self.file, &self.source)
                ),
            }
        }
    }

    fn json(&self) -> JsonValue {
        let mut record = serde_json::json!({
            "name": self.name,
            "file": self.file,
            "outcome": if self.failure.is_some() { "failed" } else { "passed" },
            "duration_ms": self.duration_ms,
        });
        match &self.failure {
            None => {}
            Some(TestFailure::Reason(reason)) => record["reason"] = JsonValue::from(reason.clone()),
            Some(TestFailure::Diagnostic(error)) => {
                record["diagnostic"] = serde_json::to_value(error.structured(&self.file))
                    .expect("structured diagnostics are JSON serializable");
            }
        }
        if !self.stdout.is_empty() {
            record["stdout"] = JsonValue::from(self.stdout.clone());
        }
        if let Some(secondary) = &self.secondary_failure {
            let mut rendered = serde_json::json!({"stage": "teardown"});
            match secondary {
                TestFailure::Reason(reason) => {
                    rendered["reason"] = JsonValue::from(reason.clone());
                }
                TestFailure::Diagnostic(error) => {
                    rendered["diagnostic"] = serde_json::to_value(error.structured(&self.file))
                        .expect("structured diagnostics are JSON serializable");
                }
            }
            record["secondary"] = rendered;
        }
        record
    }
}

fn handle_lsp_service() {
    // A language-server restart selects a new target for every open buffer.
    let _target = std::env::var("AURA_LSP_FREESTANDING_TARGET")
        .ok()
        .filter(|name| !name.is_empty())
        .map(|name| {
            let target = aura_compiler::FreestandingTarget::parse(&name).unwrap_or_else(|| {
                eprintln!("aura lsp: unknown freestanding target `{name}`");
                process::exit(2);
            });
            aura_compiler::enter_freestanding_target(target)
        });
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut writer = stdout.lock();

    for line in stdin.lock().lines() {
        let response = match line {
            Ok(line) => lsp_response_for_line(&line),
            Err(error) => serde_json::json!({
                "id": JsonValue::Null,
                "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
                "error": format!("failed to read LSP compiler request: {error}")
            }),
        };
        let write_result = serde_json::to_writer(&mut writer, &response)
            .map_err(io::Error::other)
            .and_then(|_| writer.write_all(b"\n"))
            .and_then(|_| writer.flush());
        if let Err(error) = write_result {
            if error.kind() == io::ErrorKind::BrokenPipe {
                return;
            }
            eprintln!("failed to write LSP compiler response: {error}");
            process::exit(1);
        }
    }
}

fn lsp_response_for_line(line: &str) -> JsonValue {
    let request = match serde_json::from_str::<JsonValue>(line) {
        Ok(request) => request,
        Err(error) => {
            return serde_json::json!({
                "id": JsonValue::Null,
                "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
                "error": format!("invalid LSP compiler request JSON: {error}")
            });
        }
    };
    let id = request.get("id").cloned().unwrap_or(JsonValue::Null);
    let result = lsp_result_for_request(&request);
    match result {
        Ok(result) => serde_json::json!({
            "id": id,
            "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
            "result": result
        }),
        Err(error) => serde_json::json!({
            "id": id,
            "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
            "error": error
        }),
    }
}

fn lsp_result_for_request(request: &JsonValue) -> Result<JsonValue, String> {
    let request_schema = request
        .get("semantic_interface_version")
        .and_then(JsonValue::as_u64);
    if request_schema != Some(u64::from(aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION)) {
        let reported = request_schema
            .map(|version| version.to_string())
            .unwrap_or_else(|| "<missing>".to_string());
        return Err(format!(
            "Aura semantic schema mismatch: client reported `{reported}`, compiler requires `{}`",
            aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION
        ));
    }
    let method = request
        .get("method")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "LSP compiler request requires string field `method`".to_string())?;
    let path = request
        .get("path")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "LSP compiler request requires string field `path`".to_string())?;
    let source = request
        .get("source")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "LSP compiler request requires string field `source`".to_string())?;
    let overlays = lsp_source_overlays(request)?;

    let selected = aura_compiler::freestanding_check_target();
    let freestanding = selected.is_some()
        || request
            .get("freestanding")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
    let _target = if freestanding && selected.is_none() {
        aura_compiler::FreestandingTarget::host().map(aura_compiler::enter_freestanding_target)
    } else {
        None
    };
    aura_compiler::analysis::with_freestanding_analysis(freestanding, || {
        aura_compiler::with_source_overlays(overlays, || {
            lsp_method_result(method, path, source, request)
        })
    })
}

/// Unsaved editor buffers for other files, as `overlays: [{path, source}]`.
fn lsp_source_overlays(request: &JsonValue) -> Result<Vec<(PathBuf, String)>, String> {
    let Some(overlays) = request.get("overlays") else {
        return Ok(Vec::new());
    };
    let entries = overlays
        .as_array()
        .ok_or_else(|| "LSP compiler request field `overlays` must be an array".to_string())?;
    entries
        .iter()
        .map(|entry| {
            let field = |name: &str| {
                entry.get(name).and_then(JsonValue::as_str).ok_or_else(|| {
                    format!(
                        "each LSP compiler request `overlays` entry requires string field `{name}`"
                    )
                })
            };
            Ok((PathBuf::from(field("path")?), field("source")?.to_owned()))
        })
        .collect()
}

fn lsp_method_result(
    method: &str,
    path: &str,
    source: &str,
    request: &JsonValue,
) -> Result<JsonValue, String> {
    match method {
        "analyze" => serde_json::to_value(analyze_path_source(Path::new(path), source))
            .map_err(|error| format!("failed to serialize compiler analysis: {error}")),
        "complete" => {
            let line = request
                .get("line")
                .and_then(JsonValue::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| {
                    "completion request requires non-negative integer field `line`".to_string()
                })?;
            let character = request
                .get("character")
                .and_then(JsonValue::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .ok_or_else(|| {
                    "completion request requires non-negative integer field `character`".to_string()
                })?;
            let trigger = request
                .get("trigger")
                .and_then(JsonValue::as_str)
                .and_then(|value| value.chars().next());
            let completions =
                complete_path_source(Path::new(path), source, line, character, trigger)
                    .map_err(|error| error.render_with_source(path, source))?;
            serde_json::to_value(completions)
                .map_err(|error| format!("failed to serialize compiler completions: {error}"))
        }
        "signature-help" | "references" | "prepare-rename" | "rename" => {
            editor_request(method, path, source, request)
        }
        "format" => {
            let settings = if Path::new(path).is_absolute() {
                FormatSettings::for_path(Path::new(path))
            } else {
                // The editor protocol passes non-file URIs for untitled buffers.
                Ok(FormatSettings::default())
            };
            Ok(match format_with_settings(source, settings) {
                Ok(formatted) => serde_json::json!({ "formatted": formatted }),
                Err(FormatError::Syntax(error)) => serde_json::json!({
                    "formatted": JsonValue::Null,
                    "error": error.render_with_source(path, source)
                }),
                Err(FormatError::Unstable(message)) => serde_json::json!({
                    "formatted": JsonValue::Null,
                    "error": message
                }),
            })
        }
        _ => Err(format!("unknown LSP compiler request method `{method}`")),
    }
}

fn editor_request(
    method: &str,
    path: &str,
    source: &str,
    request: &JsonValue,
) -> std::result::Result<JsonValue, String> {
    let position = |field: &str| {
        request
            .get(field)
            .and_then(JsonValue::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| {
                format!("{method} request requires non-negative integer field `{field}`")
            })
    };
    let line = position("line")?;
    let character = position("character")?;
    let path = Path::new(path);
    match method {
        "signature-help" => serde_json::to_value(aura_compiler::signature_help_path_source(
            path, source, line, character,
        )),
        "references" => serde_json::to_value(aura_compiler::references_path_source(
            path,
            source,
            line,
            character,
            request
                .get("include_declaration")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
        )),
        "prepare-rename" => serde_json::to_value(aura_compiler::prepare_rename_path_source(
            path, source, line, character,
        )),
        "rename" => {
            let name = request
                .get("new_name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "rename request requires string field `new_name`".to_owned())?;
            serde_json::to_value(aura_compiler::rename_path_source(
                path, source, line, character, name,
            ))
        }
        _ => unreachable!("editor verbs are selected before dispatch"),
    }
    .map_err(|error| format!("failed to serialize editor response: {error}"))
}

fn handle_deps_command(args: Vec<String>) -> ! {
    let Some(subcommand) = args.first() else {
        print_usage_and_exit(2);
    };
    if subcommand != "update" || args.len() > 2 {
        print_usage_and_exit(2);
    }

    let target_package = args.get(1).map(String::as_str);
    let current_dir = std::env::current_dir().unwrap_or_else(|error| {
        eprintln!("failed to determine current directory: {}", error);
        process::exit(1);
    });

    match update_git_dependencies_in_working_dir(&current_dir, target_package) {
        Ok(result) => {
            if result.updated_packages.is_empty() {
                write_stdout("Aura.lock is already up to date\n");
            } else {
                for package in result.updated_packages {
                    write_stdout(&format!("updated {}\n", package));
                }
            }
            process::exit(0);
        }
        Err(error) => {
            eprintln!(
                "{}",
                error.render_with_source(&current_dir.display().to_string(), "")
            );
            process::exit(1);
        }
    }
}

fn parse_complete_args(args: Vec<String>) -> (usize, usize, Option<char>, Vec<String>) {
    let mut line = None;
    let mut character = None;
    let mut trigger = None;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--line" => {
                index += 1;
                line = Some(
                    args.get(index)
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or_else(|| print_usage_and_exit(2)),
                );
                index += 1;
            }
            "--character" => {
                index += 1;
                character = Some(
                    args.get(index)
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or_else(|| print_usage_and_exit(2)),
                );
                index += 1;
            }
            "--trigger" => {
                index += 1;
                trigger = Some(
                    args.get(index)
                        .and_then(|value| value.chars().next())
                        .unwrap_or_else(|| print_usage_and_exit(2)),
                );
                index += 1;
            }
            _ => break,
        }
    }

    (
        line.unwrap_or_else(|| print_usage_and_exit(2)),
        character.unwrap_or_else(|| print_usage_and_exit(2)),
        trigger,
        args[index..].to_vec(),
    )
}

/// The backend `aura run` uses to execute a program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RunBackend {
    /// Execute the lowered MIR directly.
    Mir,
    /// Build a native binary with the direct backend and execute it.
    Direct,
    /// Prefer the direct backend and fall back to the MIR runtime, reporting
    /// the fallback on stderr.
    Auto,
}

enum NativeRunOutcome {
    /// The native binary ran to completion with this exit code.
    Ran(i32),
    /// The Aura program could not be lowered. Keep the compiler diagnostic
    /// intact rather than degrading it into a host-backend message.
    Diagnostic(Diagnostic),
    /// The native runtime reported an Aura trap over the private structured
    /// channel used by JSON-mode `aura run`.
    StructuredDiagnostic(Box<StructuredDiagnostic>),
    /// The requested backend could not produce a binary.
    Failed(String),
    /// `auto` could not use the direct backend and the MIR runtime should run.
    FellBack(String),
}

#[derive(Debug)]
struct VerifiedNativeLaunchError {
    message: String,
    invalidates_cache: bool,
    post_launch: bool,
}

impl VerifiedNativeLaunchError {
    fn environment(message: String) -> Self {
        Self {
            message,
            invalidates_cache: false,
            post_launch: false,
        }
    }

    fn launch(binary: &Path, error: io::Error) -> Self {
        Self {
            invalidates_cache: native_launch_error_invalidates_cache(&error),
            post_launch: false,
            message: format!(
                "failed to execute the verified direct binary `{}`: {}",
                binary.display(),
                error
            ),
        }
    }

    fn after_launch(message: String) -> Self {
        Self {
            message,
            invalidates_cache: false,
            post_launch: true,
        }
    }
}

/// `aura run`'s default backend.
///
/// This stays on the MIR runtime rather than `auto`. A cold miss costs about
/// 1.3s, and integrity-preserving warm hits measured about 0.81s after reading,
/// hashing, and privately materializing a roughly 57 MB direct hello-world
/// binary. CI and the test suites are also dominated by programs each seen
/// once. The earlier 0.01s resident-path measurement predates per-hit
/// verification and is not a current guarantee.
const DEFAULT_RUN_BACKEND: RunBackend = RunBackend::Mir;

/// The target CPU `args` or the environment asks for, and `args` without
/// the option: `--target-cpu <name>`, `--target-cpu=<name>`, or else the
/// `AURA_TARGET_CPU` environment variable. `Err` holds the option's usage
/// when it has no name.
fn take_target_cpu(
    args: Vec<String>,
    environment: Option<String>,
) -> std::result::Result<(Option<String>, Vec<String>), String> {
    let mut requested = environment.filter(|name| !name.is_empty());
    let mut rest = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        if argument == "--target-cpu" {
            let name = args
                .next()
                .ok_or_else(|| "`--target-cpu` needs a CPU name".to_string())?;
            requested = Some(name);
        } else if let Some(name) = argument.strip_prefix("--target-cpu=") {
            requested = Some(name.to_string());
        } else {
            rest.push(argument);
        }
    }
    Ok((requested, rest))
}

/// Compiles this process's native code for the CPU that `args` or
/// `AURA_TARGET_CPU` names (ADR-0085), and returns `args` without the
/// option. An unknown name ends the process.
fn apply_target_cpu(args: Vec<String>) -> Vec<String> {
    let requested = take_target_cpu(args, std::env::var("AURA_TARGET_CPU").ok()).and_then(
        |(requested, rest)| match requested {
            Some(name) => aura_compiler::set_native_target_cpu(&name).map(|()| rest),
            None => Ok(rest),
        },
    );
    match requested {
        Ok(rest) => rest,
        Err(error) => {
            eprintln!("aura: {error}");
            process::exit(2);
        }
    }
}

/// The target `args` asks for, and `args` without the option: `--target
/// <name>` or `--target=<name>`. `Err` holds the option's usage when it
/// has no name.
fn take_build_target(
    args: Vec<String>,
) -> std::result::Result<(Option<String>, Vec<String>), String> {
    let mut requested = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        if argument == "--target" {
            let name = args
                .next()
                .ok_or_else(|| "`--target` needs a target name".to_string())?;
            requested = Some(name);
        } else if let Some(name) = argument.strip_prefix("--target=") {
            requested = Some(name.to_string());
        } else {
            rest.push(argument);
        }
    }
    Ok((requested, rest))
}

/// The machine `aura build --target <name>` builds for on a host with
/// `host_os` and `host_arch` (ADR-0101). `None` is the build machine
/// itself.
fn resolve_build_target(
    name: &str,
    host_os: &str,
    host_arch: &str,
) -> std::result::Result<Option<aura_compiler::HostedTarget>, String> {
    let Some(target) = aura_compiler::HostedTarget::parse(name) else {
        if aura_compiler::FreestandingTarget::parse(name).is_some() {
            return Err(format!(
                "`{name}` is a freestanding target; pass `--freestanding` to build for it"
            ));
        }
        return Err(format!(
            "unknown target `{name}`; the targets are {}",
            aura_compiler::HostedTarget::ALL
                .iter()
                .map(|target| format!("`{}`", target.name()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };
    if host_os != "linux" {
        return Err(format!(
            "`--target {name}` builds a Linux program and needs a Linux host"
        ));
    }
    if target.arch() == host_arch && !target.is_musl() {
        return Ok(None);
    }
    Ok(Some(target))
}

/// Builds this process's native code for the machine `--target` names,
/// and returns `args` without the option. An unknown name ends the
/// process.
fn apply_build_target(args: Vec<String>) -> Vec<String> {
    let resolved = take_build_target(args).and_then(|(requested, rest)| match requested {
        Some(name) => resolve_build_target(&name, std::env::consts::OS, std::env::consts::ARCH)
            .map(|target| {
                aura_compiler::set_hosted_target(target);
                rest
            }),
        None => Ok(rest),
    });
    match resolved {
        Ok(rest) => rest,
        Err(error) => {
            eprintln!("aura: {error}");
            process::exit(2);
        }
    }
}

fn parse_run_backend(args: Vec<String>) -> (RunBackend, Vec<String>) {
    let mut backend = DEFAULT_RUN_BACKEND;
    let mut rest = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--backend" {
            index += 1;
            let value = args
                .get(index)
                .cloned()
                .unwrap_or_else(|| print_usage_and_exit(2));
            backend = match value.as_str() {
                "mir" => RunBackend::Mir,
                "direct" => RunBackend::Direct,
                "auto" => RunBackend::Auto,
                _ => print_usage_and_exit(2),
            };
            index += 1;
            continue;
        }
        rest.push(args[index].clone());
        index += 1;
    }
    (backend, rest)
}

/// Builds and executes the program through the direct native backend. Under
/// `auto` a build failure is reported as a fallback rather than an error, so
/// the MIR runtime still runs the program.
fn run_through_native_backend(
    input: &Input,
    program_args: &[String],
    sandbox: Option<&sandbox_run::Sandbox>,
    backend: RunBackend,
    report_progress: bool,
    capture_structured_diagnostics: bool,
    progress: &mut Vec<String>,
) -> NativeRunOutcome {
    let mir = if input.from_stdin {
        lower_path_with_source_to_mir(Path::new(&input.path), &input.source)
    } else {
        lower_path_to_mir(Path::new(&input.path))
    };
    let mut mir = match mir {
        Ok(mir) => mir,
        // A compile failure is the program's, not the backend's, so it is
        // reported the same way whichever backend was requested.
        Err(error) => return NativeRunOutcome::Diagnostic(error),
    };
    mir.sandboxed = sandbox.is_some();
    if let Some(sandbox) = sandbox {
        // Asked before the linker reads any library of the package's.
        let brings_some = !mir.foreign_link.is_blank();
        if let Err(error) = sandbox_run::check_native_code(sandbox, brings_some) {
            return NativeRunOutcome::Diagnostic(error);
        }
    }
    let sandbox = sandbox.map(|sandbox| &sandbox.limits);

    let caching_available = native_cache_root().is_some();
    let mut launch_invalidated_entry = None;
    let mut progress = NativeProgressReporter {
        report_human: report_progress,
        messages: progress,
        wait_reported: false,
        rebuild_reported: false,
    };
    loop {
        // A stable runtime memo plus a fully verified program entry is enough
        // for a warm launch. The memo reader validates the archive stamp
        // before and after reading (or hashes stable bytes after a harmless
        // restamp), so this optimistic path need not wait behind unrelated
        // Cargo/runtime establishment. Misses and invalid launches still enter
        // the single-writer protocol below.
        if launch_invalidated_entry.is_none() {
            let optimistic_key = native_runtime_identity_for_cache()
                .as_ref()
                .and_then(|runtime_identity| native_cache_key(&mir, runtime_identity));
            if let Some(cached) = optimistic_key
                .as_deref()
                .and_then(peek_cached_native_binary)
            {
                match launch_verified_native_binary(
                    &cached,
                    program_args,
                    sandbox,
                    capture_structured_diagnostics,
                ) {
                    Ok(outcome) => return native_execution_outcome(outcome),
                    Err(error) if error.invalidates_cache => {
                        launch_invalidated_entry = Some(cached);
                    }
                    Err(error) => {
                        return verified_native_execution_failure(backend, error);
                    }
                }
            }
        }

        // Derive the content key under the short workspace-runtime lease. No
        // cache-key lock is held while this potentially waits, which keeps the
        // lock order acyclic across sibling processes.
        let acquired_runtime_lock = {
            let mut on_wait = || progress.wait();
            acquire_native_runtime_build_lock(Some(&mut on_wait))
        };
        let first_runtime_lock = match acquired_runtime_lock {
            Ok(lock) => lock,
            Err(error) => return native_backend_failure(backend, error),
        };
        let initial_key = native_runtime_identity_for_cache()
            .as_ref()
            .and_then(|runtime_identity| native_cache_key(&mir, runtime_identity));

        if initial_key.is_none() && caching_available {
            progress.rebuild();
            let established = establish_native_runtime_identity_memo();
            drop(first_runtime_lock);
            if let Err(error) = established {
                return native_backend_failure(backend, error);
            }
            // Re-enter through the ordinary key path. The shared memo now
            // supplies the same content identity to every cache root.
            continue;
        }
        drop(first_runtime_lock);

        let mut cache_lock = match initial_key.as_deref() {
            Some(key) => {
                let acquired_cache_lock = {
                    let mut on_wait = || progress.wait();
                    acquire_native_cache_build_lock(key, Some(&mut on_wait))
                };
                match acquired_cache_lock {
                    Ok(lock) => lock,
                    Err(error) => return native_backend_failure(backend, error),
                }
            }
            None => None,
        };

        // A waiter must recheck the runtime identity after obtaining the
        // per-key lease. If Cargo changed the content key meanwhile, release
        // this obsolete key and retry rather than publishing under it.
        let acquired_runtime_lock = {
            let mut on_wait = || progress.wait();
            acquire_native_runtime_build_lock(Some(&mut on_wait))
        };
        let runtime_lock = match acquired_runtime_lock {
            Ok(lock) => lock,
            Err(error) => return native_backend_failure(backend, error),
        };
        let cache_key = native_runtime_identity_for_cache()
            .as_ref()
            .and_then(|runtime_identity| native_cache_key(&mir, runtime_identity));
        if cache_key != initial_key {
            drop(runtime_lock);
            drop(cache_lock);
            continue;
        }

        if let Some(invalidated) = launch_invalidated_entry.take() {
            // A plausible native header can still fail the exec probe. Remove
            // exactly the entry we launched only after reacquiring the writer
            // lock; a concurrent verified replacement is preserved.
            invalidate_cached_native_binary(&invalidated);
        }

        if let Some(cached) = cache_key.as_deref().and_then(cached_native_binary) {
            // Launching is outside the establishment lock. Long-running Aura
            // programs must not prevent unrelated processes from consulting or
            // populating the cache after these bytes have been privately staged.
            drop(runtime_lock);
            drop(cache_lock);
            match launch_verified_native_binary(
                &cached,
                program_args,
                sandbox,
                capture_structured_diagnostics,
            ) {
                Ok(outcome) => return native_execution_outcome(outcome),
                Err(error) if error.invalidates_cache => {
                    launch_invalidated_entry = Some(cached);
                    continue;
                }
                Err(error) => {
                    return verified_native_execution_failure(backend, error);
                }
            }
        }

        progress.rebuild();
        let workspace = match create_private_run_workspace(&input.path) {
            Ok(workspace) => workspace,
            Err(error) => {
                return native_backend_failure(
                    backend,
                    format!("failed to create private run staging directory: {error}"),
                );
            }
        };
        let output_path = workspace.binary_path.clone();
        let build = build_direct_native_binary_with_identity(
            &input.path,
            &input.source,
            &mir,
            &output_path,
            runtime_lock,
        );
        let build = build.and_then(|runtime_identity| {
            let final_key = native_cache_key(&mir, &runtime_identity);
            if final_key != cache_key {
                // Cargo may legitimately replace the runtime with different
                // bytes while establishing it. The shared memo is already
                // updated, so release the obsolete key before waiting for the
                // final content key; old-key waiters will recheck and follow.
                drop(cache_lock.take());
                cache_lock = match final_key.as_deref() {
                    Some(key) => {
                        let mut on_wait = || progress.wait();
                        acquire_native_cache_build_lock(key, Some(&mut on_wait))?
                    }
                    None => None,
                };
            }
            if let Some(key) = final_key {
                if cached_native_binary(&key).is_none() {
                    store_native_binary(&key, &output_path);
                }
            }
            Ok(())
        });
        // Cache establishment and the runtime-identity memo are complete.
        // Release before executing arbitrary user code.
        drop(cache_lock);
        let outcome = match build {
            Ok(()) => {
                let launched = match sandbox {
                    Some(limits) => Ok(launch_sandboxed(&output_path, program_args, limits)),
                    None => launch_native_binary(
                        &output_path,
                        program_args,
                        capture_structured_diagnostics,
                    ),
                };
                launched
                    .map(native_execution_outcome)
                    .unwrap_or_else(|error| native_execution_failure(backend, error))
            }
            Err(reason) => native_backend_failure(backend, reason),
        };
        drop(workspace);
        return outcome;
    }
}

struct NativeProgressReporter<'a> {
    report_human: bool,
    messages: &'a mut Vec<String>,
    wait_reported: bool,
    rebuild_reported: bool,
}

impl NativeProgressReporter<'_> {
    fn wait(&mut self) {
        if self.wait_reported {
            return;
        }
        self.wait_reported = true;
        self.report("aura: waiting for a concurrent build...");
    }

    fn rebuild(&mut self) {
        if self.rebuild_reported {
            return;
        }
        self.rebuild_reported = true;
        self.report("aura: building native program...");
    }

    fn report(&mut self, message: &str) {
        self.messages.push(message.to_string());
        if self.report_human {
            let mut stderr = io::stderr().lock();
            let _ = writeln!(stderr, "{message}");
            let _ = stderr.flush();
        }
    }
}

fn native_backend_failure(backend: RunBackend, reason: String) -> NativeRunOutcome {
    match backend {
        RunBackend::Auto => NativeRunOutcome::FellBack(reason),
        _ => NativeRunOutcome::Failed(reason),
    }
}

struct NativeExecutionError {
    message: String,
    post_launch: bool,
}

fn native_execution_failure(backend: RunBackend, error: NativeExecutionError) -> NativeRunOutcome {
    if error.post_launch {
        NativeRunOutcome::Failed(error.message)
    } else {
        native_backend_failure(backend, error.message)
    }
}

fn verified_native_execution_failure(
    backend: RunBackend,
    error: VerifiedNativeLaunchError,
) -> NativeRunOutcome {
    if error.post_launch {
        NativeRunOutcome::Failed(error.message)
    } else {
        native_backend_failure(backend, error.message)
    }
}

fn native_execution_outcome(outcome: NativeExecutionOutcome) -> NativeRunOutcome {
    match outcome {
        NativeExecutionOutcome::Exited(code) => NativeRunOutcome::Ran(code),
        NativeExecutionOutcome::Trapped(diagnostic) => {
            NativeRunOutcome::StructuredDiagnostic(diagnostic)
        }
        NativeExecutionOutcome::Stopped(diagnostic) => NativeRunOutcome::Diagnostic(diagnostic),
    }
}

#[derive(Debug)]
enum NativeExecutionOutcome {
    Exited(i32),
    Trapped(Box<StructuredDiagnostic>),
    /// Its sandbox ended the program, or could not start it.
    Stopped(Diagnostic),
}

fn launch_sandboxed(
    binary: &Path,
    program_args: &[String],
    limits: &aura_compiler::sandbox::limits::Limits,
) -> NativeExecutionOutcome {
    match sandbox_run::launch(binary, program_args, limits) {
        Ok(status) => NativeExecutionOutcome::Exited(status),
        Err(error) => NativeExecutionOutcome::Stopped(error),
    }
}

struct SpawnedNativeBinary {
    child: process::Child,
    diagnostic_reader: Option<fs::File>,
    diagnostic_signal_reader: Option<fs::File>,
}

fn launch_native_binary(
    binary: &Path,
    program_args: &[String],
    capture_structured_diagnostics: bool,
) -> std::result::Result<NativeExecutionOutcome, NativeExecutionError> {
    let spawned = spawn_native_binary_with_diagnostic_mode(
        binary,
        program_args,
        capture_structured_diagnostics,
    )
    .map_err(|error| NativeExecutionError {
        message: format!(
            "failed to execute the direct binary `{}`: {}",
            binary.display(),
            error
        ),
        post_launch: false,
    })?;
    wait_for_native_binary(spawned).map_err(|error| NativeExecutionError {
        message: format!(
            "failed to collect the direct binary `{}`: {}",
            binary.display(),
            error
        ),
        post_launch: true,
    })
}

#[cfg(all(unix, test))]
fn spawn_verified_native_binary_with_lease(
    binary: &Path,
    program_args: &[String],
    lease: &fs::File,
) -> io::Result<process::Child> {
    use std::os::fd::AsRawFd;

    spawn_unix_native_binary_without_shell_fallback(
        binary,
        program_args,
        Some(lease.as_raw_fd()),
        false,
    )
    .map(|spawned| spawned.child)
}

#[cfg(unix)]
fn spawn_native_binary_with_diagnostic_mode(
    binary: &Path,
    program_args: &[String],
    capture_structured_diagnostics: bool,
) -> io::Result<SpawnedNativeBinary> {
    spawn_unix_native_binary_without_shell_fallback(
        binary,
        program_args,
        None,
        capture_structured_diagnostics,
    )
}

#[cfg(unix)]
fn spawn_verified_native_binary_with_diagnostic_mode(
    binary: &Path,
    program_args: &[String],
    lease: &fs::File,
    capture_structured_diagnostics: bool,
) -> io::Result<SpawnedNativeBinary> {
    use std::os::fd::AsRawFd;

    spawn_unix_native_binary_without_shell_fallback(
        binary,
        program_args,
        Some(lease.as_raw_fd()),
        capture_structured_diagnostics,
    )
}

#[cfg(unix)]
fn spawn_unix_native_binary_without_shell_fallback(
    binary: &Path,
    program_args: &[String],
    inherited_lease_fd: Option<std::os::fd::RawFd>,
    capture_structured_diagnostics: bool,
) -> io::Result<SpawnedNativeBinary> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;

    fn cloexec_pipe() -> io::Result<(fs::File, fs::File)> {
        let mut file_descriptors = [-1; 2];
        // SAFETY: `pipe` initializes both descriptors on success.
        if unsafe { libc::pipe(file_descriptors.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both descriptors were returned by the successful `pipe`.
        let reader = unsafe { fs::File::from_raw_fd(file_descriptors[0]) };
        let writer = unsafe { fs::File::from_raw_fd(file_descriptors[1]) };
        for fd in [reader.as_raw_fd(), writer.as_raw_fd()] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if flags == -1
                || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok((reader, writer))
    }

    let executable = CString::new(binary.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "executable path contains NUL"))?;
    let mut arguments = Vec::with_capacity(program_args.len() + 1);
    arguments.push(executable.clone());
    for argument in program_args {
        arguments.push(CString::new(argument.as_bytes()).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "program argument contains NUL")
        })?);
    }
    // Store pointer bits as `usize` so the pre-exec closure remains Send +
    // Sync. The `CString` buffers remain owned by `arguments` and therefore
    // stable until `execv` replaces the child process.
    let mut argument_pointers = arguments
        .iter()
        .map(|argument| argument.as_ptr() as usize)
        .collect::<Vec<_>>();
    argument_pointers.push(0);

    let diagnostic_pipe = if capture_structured_diagnostics {
        Some(cloexec_pipe()?)
    } else {
        None
    };
    let diagnostic_signal_pipe = if capture_structured_diagnostics {
        Some(cloexec_pipe()?)
    } else {
        None
    };
    let inherited_diagnostic_fd = diagnostic_pipe
        .as_ref()
        .map(|(_, writer)| writer.as_raw_fd());
    let inherited_diagnostic_signal_fd = diagnostic_signal_pipe
        .as_ref()
        .map(|(_, writer)| writer.as_raw_fd());

    // Build the exact environment used by `execve` in the parent. In
    // particular, strip any caller-supplied value for the private channel so a
    // normal/human launch cannot be tricked into writing to an unrelated fd.
    let internal_data_key = aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV.as_bytes();
    let internal_signal_key = aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV.as_bytes();
    let mut environment = std::env::vars_os()
        .filter_map(|(key, value)| {
            let key = key.as_os_str().as_bytes();
            if key == internal_data_key || key == internal_signal_key {
                return None;
            }
            let mut entry = Vec::with_capacity(key.len() + value.as_os_str().as_bytes().len() + 1);
            entry.extend_from_slice(key);
            entry.push(b'=');
            entry.extend_from_slice(value.as_os_str().as_bytes());
            CString::new(entry).ok()
        })
        .collect::<Vec<_>>();
    if let Some(fd) = inherited_diagnostic_fd {
        environment.push(
            CString::new(format!(
                "{}={fd}",
                aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV
            ))
            .expect("the internal diagnostic fd environment entry cannot contain NUL"),
        );
    }
    if let Some(fd) = inherited_diagnostic_signal_fd {
        environment.push(
            CString::new(format!(
                "{}={fd}",
                aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV
            ))
            .expect("the internal diagnostic signal fd environment entry cannot contain NUL"),
        );
    }
    let mut environment_pointers = environment
        .iter()
        .map(|entry| entry.as_ptr() as usize)
        .collect::<Vec<_>>();
    environment_pointers.push(0);

    let mut command = process::Command::new(binary);
    // SAFETY: after fork the closure calls only async-signal-safe `fcntl`,
    // `execve`, and `last_os_error`; all strings and pointer storage were
    // allocated before `pre_exec`. `execve`, unlike `execvp`, never interprets
    // ENOEXEC bytes as a shell script.
    unsafe {
        command.pre_exec(move || {
            let _keep_arguments_alive = &arguments;
            let _keep_environment_alive = &environment;
            if let Some(fd) = inherited_lease_fd {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags == -1 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(fd) = inherited_diagnostic_fd {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags == -1 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(fd) = inherited_diagnostic_signal_fd {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags == -1 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            libc::execve(
                executable.as_ptr(),
                argument_pointers.as_ptr().cast::<*const libc::c_char>(),
                environment_pointers.as_ptr().cast::<*const libc::c_char>(),
            );
            Err(io::Error::last_os_error())
        });
    }
    let child = command.spawn()?;
    let diagnostic_reader = diagnostic_pipe.map(|(reader, _writer)| reader);
    let diagnostic_signal_reader = diagnostic_signal_pipe.map(|(reader, _writer)| reader);
    Ok(SpawnedNativeBinary {
        child,
        diagnostic_reader,
        diagnostic_signal_reader,
    })
}

/// Starts `binary`. With `capture_structured_diagnostics`, the child
/// inherits the write ends of two pipes and reads their handle values from
/// its environment; the read ends stay here. `CreateProcess` runs only an
/// executable image, so there is no shell fallback to avoid.
#[cfg(windows)]
fn spawn_native_binary_with_diagnostic_mode(
    binary: &Path,
    program_args: &[String],
    capture_structured_diagnostics: bool,
) -> io::Result<SpawnedNativeBinary> {
    use std::os::windows::io::{AsRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};

    let mut command = process::Command::new(binary);
    // A caller-supplied value for the private channel must never reach a
    // normal launch, which would write to an unrelated handle.
    command
        .args(program_args)
        .env_remove(aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV)
        .env_remove(aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV);
    let mut pipes = Vec::new();
    if capture_structured_diagnostics {
        for key in [
            aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV,
            aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
        ] {
            let (reader, writer) = io::pipe()?;
            let handle = writer.as_raw_handle();
            // SAFETY: `handle` is the open write end owned by `writer`.
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            command.env(key, (handle as isize).to_string());
            pipes.push((reader, writer));
        }
    }
    let child = command.spawn()?;
    // Dropping the write ends here leaves the child as their only owner, so
    // each reader sees the end of its pipe when the child exits.
    let mut readers = pipes
        .into_iter()
        .map(|(reader, _writer)| fs::File::from(OwnedHandle::from(reader)));
    Ok(SpawnedNativeBinary {
        child,
        diagnostic_reader: readers.next(),
        diagnostic_signal_reader: readers.next(),
    })
}

fn wait_for_native_binary(mut spawned: SpawnedNativeBinary) -> io::Result<NativeExecutionOutcome> {
    let diagnostic_reader = spawned.diagnostic_reader.take().map(|reader| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            reader
                .take(
                    u64::try_from(aura_compiler::MAX_INTERNAL_DIAGNOSTIC_BYTES)
                        .unwrap_or(u64::MAX)
                        .saturating_add(1),
                )
                .read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        })
    });
    let diagnostic_signal_reader = spawned.diagnostic_signal_reader.take().map(|reader| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            reader.take(2).read_to_end(&mut bytes)?;
            Ok::<_, io::Error>(bytes)
        })
    });

    let status = spawned.child.wait()?;

    let diagnostic_bytes = match diagnostic_reader {
        Some(reader) => reader
            .join()
            .map_err(|_| io::Error::other("the native diagnostic-channel reader panicked"))??,
        None => Vec::new(),
    };
    let signal_bytes = match diagnostic_signal_reader {
        Some(reader) => reader.join().map_err(|_| {
            io::Error::other("the native diagnostic signal-channel reader panicked")
        })??,
        None => Vec::new(),
    };
    if status.code().is_none() {
        return Err(io::Error::other(
            "native program terminated by a host signal",
        ));
    }
    if signal_bytes.len() > 1
        || signal_bytes
            .first()
            .is_some_and(|marker| *marker != aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_MARKER)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid native diagnostic trap-intent marker",
        ));
    }
    let trap_intended = !signal_bytes.is_empty();
    if diagnostic_bytes.len() > aura_compiler::MAX_INTERNAL_DIAGNOSTIC_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "native diagnostic-channel record exceeded the {}-byte limit",
                aura_compiler::MAX_INTERNAL_DIAGNOSTIC_BYTES
            ),
        ));
    }
    if status.success() && (trap_intended || !diagnostic_bytes.is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native diagnostic channel was used during a successful exit",
        ));
    }
    if !trap_intended && diagnostic_bytes.is_empty() {
        return Ok(NativeExecutionOutcome::Exited(
            status.code().expect("signal exits were rejected above"),
        ));
    }
    if trap_intended && diagnostic_bytes.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native runtime signaled a trap without a diagnostic record",
        ));
    }
    if !trap_intended {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "native runtime emitted a diagnostic record without signaling a trap",
        ));
    }
    let diagnostic =
        serde_json::from_slice::<StructuredDiagnostic>(&diagnostic_bytes).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid native diagnostic-channel record: {error}"),
            )
        })?;
    Ok(NativeExecutionOutcome::Trapped(Box::new(diagnostic)))
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn native_launch_error_invalidates_cache(error: &io::Error) -> bool {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ENOEXEC) {
        return true;
    }
    #[cfg(target_os = "macos")]
    if matches!(
        error.raw_os_error(),
        Some(libc::EBADEXEC)
            | Some(libc::EBADARCH)
            | Some(libc::EBADMACHO)
            | Some(libc::ESHLIBVERS)
    ) {
        return true;
    }
    #[cfg(target_os = "linux")]
    if error.raw_os_error() == Some(libc::ELIBBAD) {
        return true;
    }
    // Windows reports a file that is not a usable program image with one
    // of these codes: ERROR_INVALID_EXE_SIGNATURE, ERROR_EXE_MARKED_INVALID,
    // ERROR_BAD_EXE_FORMAT and ERROR_EXE_MACHINE_TYPE_MISMATCH.
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(191 | 192 | 193 | 216)) {
        return true;
    }
    false
}

/// Decides what a native run does when the build or the launch fails. Only
/// `auto` degrades to the MIR runtime; a forced `direct` run reports the
/// failure so a parity or benchmark caller never silently measures the wrong
/// backend.
#[cfg(test)]
fn select_run_outcome(
    backend: RunBackend,
    build: impl FnOnce() -> std::result::Result<(), String>,
    execute: impl FnOnce() -> std::result::Result<i32, String>,
) -> NativeRunOutcome {
    let degrade = |reason: String| match backend {
        RunBackend::Auto => NativeRunOutcome::FellBack(reason),
        _ => NativeRunOutcome::Failed(reason),
    };
    if let Err(reason) = build() {
        return degrade(reason);
    }
    match execute() {
        Ok(code) => NativeRunOutcome::Ran(code),
        Err(reason) => degrade(reason),
    }
}

/// The directory holding cached native binaries. `AURA_CACHE_DIR` overrides
/// the default so a sandbox or a test can keep its own cache.
fn native_cache_root() -> Option<PathBuf> {
    let root = if let Some(explicit) = std::env::var_os("AURA_CACHE_DIR") {
        let explicit = PathBuf::from(explicit);
        (!explicit.as_os_str().is_empty()).then_some(explicit)?
    } else {
        let home = PathBuf::from(aura_compiler::host_path::home_dir()?);
        if home.as_os_str().is_empty() {
            return None;
        }
        home.join(".cache").join("aura").join("native")
    };
    create_private_cache_directory_all(&root).ok()?;
    Some(root)
}

const NATIVE_RUNTIME_BUILD_LOCK: &str = ".aura-native-runtime-build.lock";
const NATIVE_CACHE_LOCKS: &str = "locks";

#[derive(Debug)]
struct NativeBuildLock {
    _file: fs::File,
}

/// Acquires the cross-process single-writer lease for native runtime identity
/// and cache establishment.
///
/// The first non-blocking attempt distinguishes a genuinely uncontended
/// acquisition from a wait, so users hear about the latter before the process
/// blocks in the kernel.
fn acquire_native_cache_build_lock(
    key: &str,
    on_wait: Option<&mut dyn FnMut()>,
) -> std::result::Result<Option<NativeBuildLock>, String> {
    let Some(root) = native_cache_root() else {
        // An unavailable cache retains the historical direct-build fallback.
        // Runtime artifact access is still protected by the shared lease.
        return Ok(None);
    };
    let locks = root.join(NATIVE_CACHE_LOCKS);
    create_private_cache_directory_all(&locks).map_err(|error| {
        format!(
            "failed to create native cache lock directory `{}`: {error}",
            locks.display()
        )
    })?;
    acquire_native_build_lock_at(&locks.join(format!("{key}.lock")), on_wait).map(Some)
}

fn acquire_native_runtime_build_lock(
    on_wait: Option<&mut dyn FnMut()>,
) -> std::result::Result<Option<NativeBuildLock>, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("failed to locate the running aura executable: {error}"))?;
    let directory = match resolve_installed_runtime_artifacts_from_executable(&executable)? {
        // Installed runtime artifacts are immutable inputs. Optional native
        // caching must not become mandatory merely to obtain a runtime lock.
        Some(_) => return Ok(None),
        None => {
            let directory = native_runtime_target_dir();
            fs::create_dir_all(&directory).map_err(|error| {
                format!(
                    "failed to create native runtime target directory `{}` for build locking: {error}",
                    directory.display()
                )
            })?;
            directory
        }
    };
    acquire_native_build_lock_at(&directory.join(NATIVE_RUNTIME_BUILD_LOCK), on_wait).map(Some)
}

fn acquire_native_build_lock_at(
    path: &Path,
    mut on_wait: Option<&mut dyn FnMut()>,
) -> std::result::Result<NativeBuildLock, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|error| {
        format!(
            "failed to open native build lock `{}`: {error}",
            path.display()
        )
    })?;
    let metadata = file.metadata().map_err(|error| {
        format!(
            "failed to inspect native build lock `{}`: {error}",
            path.display()
        )
    })?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "native build lock `{}` is not a regular file",
            path.display()
        ));
    }

    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.permissions().mode() & 0o022 != 0
        {
            return Err(format!(
                "native build lock `{}` must be owned by the current user and not group- or world-writable",
                path.display()
            ));
        }
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| {
                format!(
                    "failed to secure native build lock `{}`: {error}",
                    path.display()
                )
            })?;

        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
            let error = io::Error::last_os_error();
            if !matches!(
                error.raw_os_error(),
                Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN
            ) {
                return Err(format!(
                    "failed to acquire native build lock `{}`: {error}",
                    path.display()
                ));
            }
            if let Some(on_wait) = on_wait.as_mut() {
                on_wait();
            }
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == -1 {
                return Err(format!(
                    "failed to wait for native build lock `{}`: {}",
                    path.display(),
                    io::Error::last_os_error()
                ));
            }
        }
        Ok(NativeBuildLock { _file: file })
    }

    #[cfg(not(unix))]
    {
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                if let Some(on_wait) = on_wait.as_mut() {
                    on_wait();
                }
                file.lock().map_err(|error| {
                    format!(
                        "failed to wait for native build lock `{}`: {error}",
                        path.display()
                    )
                })?;
            }
            Err(fs::TryLockError::Error(error)) => {
                return Err(format!(
                    "failed to acquire native build lock `{}`: {error}",
                    path.display()
                ));
            }
        }
        Ok(NativeBuildLock { _file: file })
    }
}

fn create_private_cache_directory_all(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        // Apply the private mode at each mkdir operation so a permissive
        // process umask cannot expose any newly-created parent component.
        builder.mode(0o700);
    }
    builder.create(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::other(format!(
            "native cache path `{}` is not a directory",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.permissions().mode() & 0o022 != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "native cache directory `{}` must be owned by the current user and not group- or world-writable",
                    path.display()
                ),
            ));
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    cleanup_stale_native_cache_artifacts(path);
    Ok(())
}

fn cleanup_stale_native_cache_artifacts(directory: &Path) {
    cleanup_stale_native_cache_artifacts_at(directory, system_time_nanos(), native_process_is_live);
}

fn cleanup_stale_native_cache_artifacts_at(
    directory: &Path,
    now_nanos: u128,
    process_is_live: impl Fn(u32) -> bool,
) {
    const STALE_AFTER_NANOS: u128 = 24 * 60 * 60 * 1_000_000_000;
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some((owner, created_nanos)) = name
            .to_str()
            .and_then(parse_native_cache_transient_identity)
        else {
            continue;
        };
        if process_is_live(owner) || now_nanos.saturating_sub(created_nanos) < STALE_AFTER_NANOS {
            continue;
        }
        remove_native_cache_path(&entry.path());
    }
}

fn parse_native_cache_transient_identity(name: &str) -> Option<(u32, u128)> {
    let tail = if let Some(tail) = name.strip_prefix(".runtime-identity-") {
        tail
    } else if let Some(tail) = name.strip_prefix(".discard-") {
        let (key, tail) = tail.split_once('-')?;
        if !is_sha256_hex(key) {
            return None;
        }
        tail
    } else {
        let tail = name.strip_prefix('.')?;
        let (key, tail) = tail.split_once('-')?;
        if !is_sha256_hex(key) {
            return None;
        }
        tail
    };
    let (owner, created_nanos) = tail.split_once('-')?;
    if created_nanos.contains('-') {
        return None;
    }
    let owner = owner.parse::<u32>().ok().filter(|owner| *owner > 0)?;
    let created_nanos = created_nanos.parse::<u128>().ok()?;
    Some((owner, created_nanos))
}

fn native_process_is_live(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        windows_process_is_live(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

/// Reports whether a Windows process with this identifier is still running.
/// A process that cannot be opened for any reason other than not existing
/// counts as live, so cleanup never removes what it cannot inspect.
#[cfg(windows)]
fn windows_process_is_live(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return io::Error::last_os_error().raw_os_error() != Some(ERROR_INVALID_PARAMETER as i32);
    }
    let live = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
    unsafe { CloseHandle(handle) };
    live
}

/// Writes `contents` to a new file that only its owner can read. It refuses a
/// path that already exists, so a file another user planted in a shared
/// temporary directory is never written through.
fn write_private_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
    }
    let result = file.write_all(contents).and_then(|()| file.flush());
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Content-addressed identity of a native build.
///
/// Every input that can change the emitted binary contributes: the cache
/// format, this compiler's version, the host target, the backend and its code
/// generator, the runtime archive's identity, its ordered native link
/// arguments, and the complete lowered program. Lowering already
/// incorporates the entry source and every resolved dependency source, so
/// hashing the module covers the whole dependency set without walking it
/// again. Returning `None` disables caching rather than risking a key that
/// omits an input.
#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeRuntimeIdentity {
    archive_digest: String,
    native_link_args: Vec<String>,
}

fn native_cache_key(mir: &MirModule, runtime_identity: &NativeRuntimeIdentity) -> Option<String> {
    native_cache_key_for_semantic_schema(
        mir,
        runtime_identity,
        aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
    )
}

fn native_cache_key_for_semantic_schema(
    mir: &MirModule,
    runtime_identity: &NativeRuntimeIdentity,
    semantic_schema_version: u32,
) -> Option<String> {
    let lowered = serde_json::to_vec(mir).ok()?;
    let runtime = native_runtime_identity_material(runtime_identity)?;
    let semantic_schema = semantic_schema_version.to_le_bytes();
    let retain_symbols = native_keep_symbols();
    let keep_symbols = [u8::from(retain_symbols)];
    let target_cpu = aura_compiler::native_target_cpu_identity();
    let config = aura_compiler::current_build_config().cache_key_material();
    let mut material = Vec::with_capacity(lowered.len() + 256);
    for part in [
        NATIVE_CACHE_FORMAT.as_bytes(),
        semantic_schema.as_slice(),
        env!("CARGO_PKG_VERSION").as_bytes(),
        std::env::consts::ARCH.as_bytes(),
        std::env::consts::OS.as_bytes(),
        b"direct",
        b"llvm",
        keep_symbols.as_slice(),
        target_cpu.as_bytes(),
        config.as_slice(),
        runtime.as_slice(),
    ] {
        material.extend_from_slice(part);
        material.push(0);
    }
    if aura_compiler::hosted_target().is_none()
        && native_link_size::prune_metadata(std::env::consts::OS, mir, retain_symbols)
    {
        material.extend_from_slice(b"pruned-link-metadata-v2\0");
    }
    material.extend_from_slice(&lowered);
    Some(aura_compiler::sha256_hex(&material))
}

fn native_runtime_identity_material(identity: &NativeRuntimeIdentity) -> Option<Vec<u8>> {
    serde_json::to_vec(&(identity.archive_digest.as_str(), &identity.native_link_args)).ok()
}

// The compiler-owned semantic schema version is an additional, independent
// key component, so checked-source changes do not require a cache-container
// format change.
const NATIVE_CACHE_FORMAT: &str = "aura-native-cache-v10";

/// The exact runtime inputs that a warm native-cache lookup may reuse.
///
/// Packaged runs can read both inputs directly. Source-checkout runs reuse only
/// an identity memo written by a completed cold build, avoiding a Cargo query
/// on every hit while never inventing an `unresolved` cache identity.
fn native_runtime_identity_for_cache() -> Option<NativeRuntimeIdentity> {
    // Packaged executables link the runtime installed beside `bin/aura`;
    // source-checkout executables use the current workspace archive. Cache
    // lookup must fingerprint the same selection the builder will make.
    let executable = std::env::current_exe().ok()?;
    let (path, installed_link_args, memo) =
        match resolve_installed_runtime_artifacts_from_executable(&executable) {
            Ok(Some(artifacts)) => (
                artifacts.staticlib,
                Some(artifacts.native_link_args),
                native_cache_root()?.join(RUNTIME_IDENTITY_MEMO),
            ),
            Ok(None) => {
                let target = native_runtime_target_dir();
                (
                    resolve_static_library_path_in_target_dir(target.clone(), current_profile())
                        .ok()?,
                    None,
                    target.join(RUNTIME_IDENTITY_MEMO),
                )
            }
            // An incomplete or invalid installed layout must not be hidden by a
            // cache hit labeled with unrelated workspace artifacts.
            Err(_) => return None,
        };
    let metadata = fs::metadata(&path).ok()?;
    let stamp = runtime_archive_memo_stamp(&path, &metadata)?;
    if let Some(mut identity) = read_runtime_identity_memo(&memo, &stamp) {
        let stamp_after = fs::metadata(&path)
            .ok()
            .and_then(|metadata| runtime_archive_memo_stamp(&path, &metadata));
        if stamp_after.as_deref() == Some(stamp.as_str()) {
            if let Some(link_args) = installed_link_args.as_ref() {
                identity.native_link_args = link_args.clone();
            }
            return Some(identity);
        }
    }
    if installed_link_args.is_none() {
        // Cargo may replace an unchanged archive inode while another cache
        // root is being established. Under the shared runtime lease, compare
        // bytes before treating that cheap-stamp change as a semantic change.
        if let Some(identity) = read_runtime_identity_memo_by_content(&memo, &stamp, &path) {
            return Some(identity);
        }
    }

    // Workspace link arguments are known only after the cold Cargo query.
    // Without its matching memo, disable lookup and let that build establish
    // the authoritative identity. Installed manifests already carry them.
    let native_link_args = installed_link_args?;
    let contents = fs::read(&path).ok()?;
    let identity = NativeRuntimeIdentity {
        archive_digest: runtime_archive_digest(&contents),
        native_link_args,
    };
    write_runtime_identity_memo(&memo, &stamp, &identity);
    Some(identity)
}

/// The content digest of a runtime archive, which the native cache keys on.
/// BLAKE3 hashes the 62 MB archive about 20 times faster than SHA-256, so
/// a build that must hash it stays fast.
fn runtime_archive_digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

const RUNTIME_IDENTITY_MEMO: &str = "runtime-identity";
const MAX_RUNTIME_IDENTITY_MEMO_BYTES: u64 = 8192;

fn runtime_archive_memo_stamp(path: &Path, metadata: &fs::Metadata) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        Some(format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            path.display(),
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec()
        ))
    }
    #[cfg(windows)]
    {
        let _ = metadata;
        windows_archive_memo_stamp(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, metadata);
        // Platforms without a stable file-identity/change token rehash rather
        // than reuse a memo that could alias different archive contents.
        None
    }
}

/// The Windows form of the archive stamp: the volume and file identifiers,
/// the size, and the creation, write and change times of the open file.
#[cfg(windows)]
fn windows_archive_memo_stamp(path: &Path) -> Option<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
    };

    let file = fs::File::open(path).ok()?;
    let handle = file.as_raw_handle();
    let mut identity: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle, &mut identity) } == 0 {
        return None;
    }
    let mut times: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    let times_size = u32::try_from(std::mem::size_of::<FILE_BASIC_INFO>()).ok()?;
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            std::ptr::from_mut(&mut times).cast(),
            times_size,
        )
    } == 0
    {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        path.display(),
        identity.dwVolumeSerialNumber,
        (u64::from(identity.nFileIndexHigh) << 32) | u64::from(identity.nFileIndexLow),
        (u64::from(identity.nFileSizeHigh) << 32) | u64::from(identity.nFileSizeLow),
        times.CreationTime,
        times.LastWriteTime,
        times.ChangeTime,
        identity.nNumberOfLinks
    ))
}

fn read_runtime_identity_memo(memo: &Path, stamp: &str) -> Option<NativeRuntimeIdentity> {
    let (recorded_stamp, identity) = parse_runtime_identity_memo(memo)?;
    (recorded_stamp == stamp).then_some(identity)
}

fn read_runtime_identity_memo_by_content(
    memo: &Path,
    stamp: &str,
    archive: &Path,
) -> Option<NativeRuntimeIdentity> {
    let (_, identity) = parse_runtime_identity_memo(memo)?;
    let before = fs::metadata(archive)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(archive, &metadata))?;
    let contents = fs::read(archive).ok()?;
    let after = fs::metadata(archive)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(archive, &metadata))?;
    if before != stamp
        || after != stamp
        || runtime_archive_digest(&contents) != identity.archive_digest
    {
        return None;
    }
    write_runtime_identity_memo(memo, stamp, &identity);
    Some(identity)
}

fn parse_runtime_identity_memo(memo: &Path) -> Option<(String, NativeRuntimeIdentity)> {
    let recorded = read_limited_regular_file(memo, MAX_RUNTIME_IDENTITY_MEMO_BYTES, false)?;
    let recorded = std::str::from_utf8(&recorded).ok()?;
    let mut lines = recorded.lines();
    let recorded_stamp = lines.next()?;
    let archive_digest = lines.next()?;
    let native_link_args = lines.next()?;
    if !is_sha256_hex(archive_digest) || lines.next().is_some() {
        return None;
    }
    Some((
        recorded_stamp.to_string(),
        NativeRuntimeIdentity {
            archive_digest: archive_digest.to_string(),
            native_link_args: serde_json::from_str(native_link_args).ok()?,
        },
    ))
}

/// The memo that warm lookups consult for the runtime this executable links.
fn authoritative_runtime_identity_memo() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok();
    let installed = executable
        .as_deref()
        .and_then(|path| {
            resolve_installed_runtime_artifacts_from_executable(path)
                .ok()
                .flatten()
        })
        .is_some();
    if installed {
        native_cache_root().map(|root| root.join(RUNTIME_IDENTITY_MEMO))
    } else {
        Some(native_runtime_target_dir().join(RUNTIME_IDENTITY_MEMO))
    }
}

fn write_runtime_identity_memos(stamp: &str, identity: &NativeRuntimeIdentity) {
    let authoritative = authoritative_runtime_identity_memo();
    if let Some(memo) = authoritative.as_ref() {
        write_runtime_identity_memo(memo, stamp, identity);
    }
    // Keep the cache-local memo for the existing cache layout contract and
    // installed packages. Workspace lookup is authoritative at the target
    // root so sibling cache roots refresh one shared content identity.
    if let Some(cache_memo) = native_cache_root().map(|root| root.join(RUNTIME_IDENTITY_MEMO)) {
        if authoritative.as_ref() != Some(&cache_memo) {
            write_runtime_identity_memo(&cache_memo, stamp, identity);
        }
    }
}

fn establish_native_runtime_identity_memo() -> std::result::Result<NativeRuntimeIdentity, String> {
    let native_runtime = ensure_native_runtime_artifacts()?;
    let before = fs::metadata(&native_runtime.staticlib)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(&native_runtime.staticlib, &metadata))
        .ok_or_else(|| {
            format!(
                "failed to fingerprint Aura runtime library `{}`",
                native_runtime.staticlib.display()
            )
        })?;
    let contents = fs::read(&native_runtime.staticlib).map_err(|error| {
        format!(
            "failed to read Aura runtime library `{}`: {error}",
            native_runtime.staticlib.display()
        )
    })?;
    let after = fs::metadata(&native_runtime.staticlib)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(&native_runtime.staticlib, &metadata))
        .ok_or_else(|| {
            format!(
                "failed to recheck Aura runtime library `{}`",
                native_runtime.staticlib.display()
            )
        })?;
    if before != after {
        return Err(format!(
            "Aura runtime library `{}` changed while its identity was being established",
            native_runtime.staticlib.display()
        ));
    }
    let identity = NativeRuntimeIdentity {
        archive_digest: runtime_archive_digest(&contents),
        native_link_args: native_runtime.native_link_args,
    };
    write_runtime_identity_memos(&after, &identity);
    Ok(identity)
}

fn write_runtime_identity_memo(memo: &Path, stamp: &str, identity: &NativeRuntimeIdentity) {
    let Some(parent) = memo.parent() else {
        return;
    };
    if create_private_cache_directory_all(parent).is_err() {
        return;
    }
    let staged = parent.join(format!(
        ".{}-{}-{}",
        RUNTIME_IDENTITY_MEMO,
        std::process::id(),
        system_time_nanos()
    ));
    let Ok(native_link_args) = serde_json::to_string(&identity.native_link_args) else {
        return;
    };
    if write_private_file(
        &staged,
        format!("{stamp}\n{}\n{native_link_args}\n", identity.archive_digest).as_bytes(),
    )
    .is_err()
    {
        return;
    }
    if fs::rename(&staged, memo).is_err() {
        let _ = fs::remove_file(&staged);
    }
}

/// Cached program binaries live under their own directory so the cache can
/// hold its own bookkeeping without either colliding with a content key.
const NATIVE_CACHE_PROGRAMS: &str = "programs";
#[cfg(not(windows))]
const NATIVE_CACHE_PROGRAM: &str = "program";
/// Windows starts a program only from a file with an executable extension.
#[cfg(windows)]
const NATIVE_CACHE_PROGRAM: &str = "program.exe";
const NATIVE_CACHE_DIGEST: &str = "program.sha256";
const NATIVE_CACHE_ENTRY_ID: &str = "entry-id";
const MAX_NATIVE_CACHE_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_NATIVE_CACHE_DIGEST_BYTES: u64 = 65;
const MAX_NATIVE_CACHE_ENTRY_ID_BYTES: u64 = 130;

struct VerifiedNativeBinary {
    contents: Vec<u8>,
    entry: PathBuf,
    entry_id: String,
}

/// Returns the cached binary for `key` only after its bytes and native launch
/// shape have been verified.
///
/// An invalid entry is disposable cache state, not a program artifact. It is
/// removed and reported as a miss so the caller rebuilds before executing.
fn cached_native_binary(key: &str) -> Option<VerifiedNativeBinary> {
    inspect_cached_native_binary(key, true)
}

fn peek_cached_native_binary(key: &str) -> Option<VerifiedNativeBinary> {
    inspect_cached_native_binary(key, false)
}

fn inspect_cached_native_binary(
    key: &str,
    invalidate_invalid: bool,
) -> Option<VerifiedNativeBinary> {
    let programs = native_cache_root()?.join(NATIVE_CACHE_PROGRAMS);
    cleanup_stale_native_cache_artifacts(&programs);
    let entry = programs.join(key);
    let candidate = entry.join(NATIVE_CACHE_PROGRAM);
    let digest_path = entry.join(NATIVE_CACHE_DIGEST);
    let entry_metadata = fs::symlink_metadata(&entry).ok()?;
    if !entry_metadata.file_type().is_dir() {
        remove_native_cache_entry_if_unchanged(&entry, None);
        return None;
    }
    // Keep the raw observed identity for exact-entry invalidation even when
    // its embedded key is wrong. If we discarded it here, quarantine would
    // mistake the corrupt entry for a concurrent replacement and restore it.
    let observed_entry_id = read_native_cache_entry_id(&entry);
    let entry_id = observed_entry_id
        .as_ref()
        .filter(|entry_id| {
            entry_id
                .split_once(':')
                .is_some_and(|(entry_key, _)| entry_key == key)
        })
        .cloned();

    let recorded_digest =
        read_limited_regular_file(&digest_path, MAX_NATIVE_CACHE_DIGEST_BYTES, false)
            .and_then(|bytes| parse_native_cache_digest(&bytes).map(str::to_owned));
    let contents = read_limited_regular_file(&candidate, MAX_NATIVE_CACHE_ARTIFACT_BYTES, true);
    let verified = recorded_digest
        .as_deref()
        .zip(entry_id.as_deref())
        .zip(contents.as_deref())
        .is_some_and(|((recorded_digest, _), contents)| {
            recorded_digest == aura_compiler::sha256_hex(contents)
                && native_binary_has_expected_shape(contents)
        });
    if verified {
        Some(VerifiedNativeBinary {
            contents: contents.expect("verified cache entry has program bytes"),
            entry,
            entry_id: entry_id.expect("verified cache entry has an identity"),
        })
    } else if invalidate_invalid {
        remove_native_cache_entry_if_unchanged(&entry, observed_entry_id.as_deref());
        None
    } else {
        None
    }
}

fn read_native_cache_entry_id(entry: &Path) -> Option<String> {
    if !fs::symlink_metadata(entry).ok()?.file_type().is_dir() {
        return None;
    }
    let contents = read_limited_regular_file(
        &entry.join(NATIVE_CACHE_ENTRY_ID),
        MAX_NATIVE_CACHE_ENTRY_ID_BYTES,
        false,
    )?;
    let contents = contents.strip_suffix(b"\n").unwrap_or(&contents);
    let entry_id = std::str::from_utf8(contents).ok()?;
    let (key, nonce) = entry_id.split_once(':')?;
    if !is_sha256_hex(key) || !is_sha256_hex(nonce) {
        return None;
    }
    Some(entry_id.to_string())
}

fn read_limited_regular_file(path: &Path, limit: u64, executable: bool) -> Option<Vec<u8>> {
    let path_metadata = fs::symlink_metadata(path).ok()?;
    if !path_metadata.file_type().is_file()
        || path_metadata.len() > limit
        || (executable && !native_binary_metadata_is_executable(&path_metadata))
    {
        return None;
    }

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        // O_NOFOLLOW closes the metadata/open symlink race. O_NONBLOCK means a
        // racing replacement with a FIFO or device cannot hang the cache hit
        // before the opened handle is checked again below.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.file_type().is_file()
        || metadata.len() > limit
        || (executable && !native_binary_metadata_is_executable(&metadata))
    {
        return None;
    }

    let initial_capacity = usize::try_from(metadata.len().min(limit)).ok()?;
    let mut contents = Vec::with_capacity(initial_capacity);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut contents)
        .ok()?;
    (u64::try_from(contents.len()).ok()? <= limit).then_some(contents)
}

fn parse_native_cache_digest(contents: &[u8]) -> Option<&str> {
    let contents = contents.strip_suffix(b"\n").unwrap_or(contents);
    let digest = std::str::from_utf8(contents).ok()?;
    is_sha256_hex(digest).then_some(digest)
}

fn launch_verified_native_binary(
    verified: &VerifiedNativeBinary,
    program_args: &[String],
    sandbox: Option<&aura_compiler::sandbox::limits::Limits>,
    capture_structured_diagnostics: bool,
) -> std::result::Result<NativeExecutionOutcome, VerifiedNativeLaunchError> {
    let launch_root = std::env::temp_dir();
    cleanup_stale_verified_native_directories(&launch_root);
    let directory = launch_root.join(format!(
        "aura-verified-native-{}-{}",
        std::process::id(),
        system_time_nanos()
    ));
    create_private_directory(&directory).map_err(|error| {
        VerifiedNativeLaunchError::environment(format!(
            "failed to create private verified-native directory `{}`: {}",
            directory.display(),
            error
        ))
    })?;

    let launch_lease = match create_verified_native_launch_lease(&directory) {
        Ok(lease) => lease,
        Err(error) => {
            remove_private_native_launch(&directory.join(NATIVE_CACHE_PROGRAM), &directory);
            return Err(VerifiedNativeLaunchError::environment(format!(
                "failed to create verified-native launch lease in `{}`: {}",
                directory.display(),
                error
            )));
        }
    };

    let private_binary = directory.join(NATIVE_CACHE_PROGRAM);
    if let Err(error) = write_private_native_binary(&private_binary, &verified.contents) {
        remove_private_native_launch(&private_binary, &directory);
        return Err(VerifiedNativeLaunchError::environment(error));
    }

    if let Some(limits) = sandbox {
        // This process holds the lease until the program has ended.
        let outcome = launch_sandboxed(&private_binary, program_args, limits);
        drop(launch_lease);
        remove_private_native_launch(&private_binary, &directory);
        return Ok(outcome);
    }

    // These are the already verified in-memory bytes inside a private
    // directory, so launching this file cannot observe later replacement of
    // the shared cache pathname.
    let child_result = {
        #[cfg(unix)]
        {
            spawn_verified_native_binary_with_diagnostic_mode(
                &private_binary,
                program_args,
                &launch_lease,
                capture_structured_diagnostics,
            )
        }
        #[cfg(not(unix))]
        {
            spawn_native_binary_with_diagnostic_mode(
                &private_binary,
                program_args,
                capture_structured_diagnostics,
            )
        }
    };
    let child = match child_result {
        Ok(child) => child,
        Err(error) => {
            remove_private_native_launch(&private_binary, &directory);
            return Err(VerifiedNativeLaunchError::launch(&private_binary, error));
        }
    };

    let outcome = match wait_for_native_binary(child) {
        Ok(outcome) => outcome,
        Err(error) => {
            // A failed wait is not proof that the child stopped. Leave the
            // directory and its inherited lease for a later safe collector.
            return Err(VerifiedNativeLaunchError::after_launch(format!(
                "failed to wait for verified direct binary `{}`: {}",
                private_binary.display(),
                error
            )));
        }
    };

    // Clean after exit. Removing an executing Mach-O can cause an otherwise
    // successful child to terminate with status 1 on macOS. Interrupted
    // parents are handled by the bounded stale-launch collector on the next
    // verified run. A Unix child inherits the lease; elsewhere this process
    // holds it for the life of the child and releases it here, because an
    // open file can keep its directory from being removed.
    #[cfg(not(unix))]
    drop(launch_lease);
    remove_private_native_launch(&private_binary, &directory);

    Ok(outcome)
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        // The creation mode prevents exposure; this restores owner access if a
        // restrictive umask removed bits that the launch/store requires.
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

const VERIFIED_NATIVE_LAUNCH_LEASE: &str = ".lease";

#[cfg(unix)]
fn create_verified_native_launch_lease(directory: &Path) -> io::Result<fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let path = directory.join(VERIFIED_NATIVE_LAUNCH_LEASE);
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create_new(true).mode(0o600);
    let file = options.open(&path)?;
    if let Err(error) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == -1 {
        let error = io::Error::last_os_error();
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(file)
}

#[cfg(not(unix))]
fn create_verified_native_launch_lease(directory: &Path) -> io::Result<fs::File> {
    let path = directory.join(VERIFIED_NATIVE_LAUNCH_LEASE);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    if let Err(error) = file.lock() {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok(file)
}

fn write_private_native_binary(path: &Path, contents: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o700);
    }
    let mut file = options.open(path).map_err(|error| {
        format!(
            "failed to create private verified native binary `{}`: {}",
            path.display(),
            error
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        file.set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|error| {
                format!(
                    "failed to secure private verified native binary `{}`: {}",
                    path.display(),
                    error
                )
            })?;
    }
    let result = file
        .write_all(contents)
        .and_then(|()| file.flush())
        .map_err(|error| {
            format!(
                "failed to materialize private verified native binary `{}`: {}",
                path.display(),
                error
            )
        });
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn remove_private_native_launch(binary: &Path, directory: &Path) {
    let _ = fs::remove_file(binary);
    let _ = fs::remove_file(directory.join(VERIFIED_NATIVE_LAUNCH_LEASE));
    let _ = fs::remove_dir(directory);
}

fn cleanup_stale_verified_native_directories(root: &Path) {
    const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("aura-verified-native-") {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.file_type().is_dir() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            if metadata.uid() != unsafe { libc::geteuid() } {
                continue;
            }
        }
        if verified_native_launch_owner_is_live(name) {
            continue;
        }

        match acquire_abandoned_verified_native_launch_lease(&path) {
            Ok(VerifiedNativeLaunchLeaseState::Busy) | Err(_) => continue,
            Ok(VerifiedNativeLaunchLeaseState::Acquired(_lease)) => {
                // Hold the acquired lease until the directory has gone so a
                // concurrent collector cannot race this decision.
                let _ = fs::remove_dir_all(path);
                continue;
            }
            Ok(VerifiedNativeLaunchLeaseState::Missing) => {}
        }

        // A lockless directory can only precede lease creation; no child is
        // spawned until the lease exists. Give an interrupted creator a
        // bounded grace period before collecting that incomplete directory.
        let old_enough = metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_AFTER);
        if old_enough {
            let _ = fs::remove_dir_all(path);
        }
    }
}

enum VerifiedNativeLaunchLeaseState {
    Missing,
    Busy,
    Acquired(fs::File),
}

#[cfg(unix)]
fn acquire_abandoned_verified_native_launch_lease(
    directory: &Path,
) -> io::Result<VerifiedNativeLaunchLeaseState> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let path = directory.join(VERIFIED_NATIVE_LAUNCH_LEASE);
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(VerifiedNativeLaunchLeaseState::Missing);
        }
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.file_type().is_file() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "verified-native launch lease is not a current-user regular file",
        ));
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(VerifiedNativeLaunchLeaseState::Acquired(file));
    }
    let error = io::Error::last_os_error();
    let raw_error = error.raw_os_error();
    if raw_error == Some(libc::EWOULDBLOCK) || raw_error == Some(libc::EAGAIN) {
        Ok(VerifiedNativeLaunchLeaseState::Busy)
    } else {
        Err(error)
    }
}

#[cfg(not(unix))]
fn acquire_abandoned_verified_native_launch_lease(
    directory: &Path,
) -> io::Result<VerifiedNativeLaunchLeaseState> {
    let path = directory.join(VERIFIED_NATIVE_LAUNCH_LEASE);
    let file = match fs::OpenOptions::new().read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(VerifiedNativeLaunchLeaseState::Missing);
        }
        Err(error) => return Err(error),
    };
    if !file.metadata()?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "verified-native launch lease is not a regular file",
        ));
    }
    match file.try_lock() {
        Ok(()) => Ok(VerifiedNativeLaunchLeaseState::Acquired(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(VerifiedNativeLaunchLeaseState::Busy),
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

fn verified_native_launch_owner_is_live(name: &str) -> bool {
    #[cfg(unix)]
    {
        let Some(pid) = name
            .strip_prefix("aura-verified-native-")
            .and_then(|suffix| suffix.split_once('-').map(|(pid, _)| pid))
            .and_then(|pid| pid.parse::<libc::pid_t>().ok())
        else {
            return true;
        };
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        name.strip_prefix("aura-verified-native-")
            .and_then(|suffix| suffix.split_once('-').map(|(pid, _)| pid))
            .and_then(|pid| pid.parse::<u32>().ok())
            .is_none_or(native_process_is_live)
    }
}

#[cfg(unix)]
fn native_binary_metadata_is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn native_binary_metadata_is_executable(_metadata: &fs::Metadata) -> bool {
    true
}

/// Publishes `built` into the cache under `key`.
///
/// The binary and the digest of the copied bytes are written into a unique
/// temporary directory and then renamed together, so a concurrent run either
/// sees no entry or a complete, self-verifiable one. A failure to publish is
/// not a build failure: the run continues with the binary it already has.
fn store_native_binary(key: &str, built: &Path) {
    let Some(root) = native_cache_root().map(|root| root.join(NATIVE_CACHE_PROGRAMS)) else {
        return;
    };
    if create_private_cache_directory_all(&root).is_err() {
        return;
    }
    let nonce = system_time_nanos();
    let staged = root.join(format!(".{}-{}-{}", key, std::process::id(), nonce));
    if create_private_directory(&staged).is_err() {
        return;
    }
    let staged_binary = staged.join(NATIVE_CACHE_PROGRAM);
    let staged_digest = staged.join(NATIVE_CACHE_DIGEST);
    let staged_entry_id = staged.join(NATIVE_CACHE_ENTRY_ID);
    let copied = fs::copy(built, &staged_binary)
        .ok()
        .and_then(|_| {
            read_limited_regular_file(&staged_binary, MAX_NATIVE_CACHE_ARTIFACT_BYTES, true)
        })
        .filter(|contents| native_binary_has_expected_shape(contents));
    let Some(contents) = copied else {
        remove_native_cache_path(&staged);
        return;
    };
    let digest = aura_compiler::sha256_hex(&contents);
    if write_private_file(&staged_digest, format!("{digest}\n").as_bytes()).is_err() {
        remove_native_cache_path(&staged);
        return;
    }
    let entry_nonce =
        aura_compiler::sha256_hex(format!("{key}:{}:{nonce}", std::process::id()).as_bytes());
    let entry_id = format!("{key}:{entry_nonce}");
    if write_private_file(&staged_entry_id, format!("{entry_id}\n").as_bytes()).is_err() {
        remove_native_cache_path(&staged);
        return;
    }
    if fs::rename(&staged, root.join(key)).is_err() {
        remove_native_cache_path(&staged);
    }
}

fn invalidate_cached_native_binary(verified: &VerifiedNativeBinary) {
    remove_native_cache_entry_if_unchanged(&verified.entry, Some(&verified.entry_id));
}

fn remove_native_cache_entry_if_unchanged(entry: &Path, expected_entry_id: Option<&str>) {
    let Some(parent) = entry.parent() else {
        return;
    };
    let name = entry
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("entry");
    let quarantined = parent.join(format!(
        ".discard-{}-{}-{}",
        name,
        std::process::id(),
        system_time_nanos()
    ));
    if fs::rename(entry, &quarantined).is_err() {
        return;
    }
    let moved_entry_id = read_native_cache_entry_id(&quarantined);
    if moved_entry_id.as_deref() == expected_entry_id {
        remove_native_cache_path(&quarantined);
        return;
    }

    // Another process replaced the original entry before this process could
    // quarantine it. Never delete that replacement. Restore it if the
    // canonical key is still vacant; otherwise leave the quarantined copy for
    // the bounded stale-cache cleanup rather than destroying known-good data.
    if fs::symlink_metadata(entry).is_err() {
        let _ = fs::rename(&quarantined, entry);
    }
}

fn remove_native_cache_path(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = fs::remove_file(path);
        }
        Err(_) => {}
    }
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn native_binary_has_expected_shape(contents: &[u8]) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(magic) = contents.get(..4) else {
            return false;
        };
        matches!(
            magic,
            b"\xfe\xed\xfa\xce"
                | b"\xce\xfa\xed\xfe"
                | b"\xfe\xed\xfa\xcf"
                | b"\xcf\xfa\xed\xfe"
                | b"\xca\xfe\xba\xbe"
                | b"\xbe\xba\xfe\xca"
                | b"\xca\xfe\xba\xbf"
                | b"\xbf\xba\xfe\xca"
        )
    }
    #[cfg(target_os = "linux")]
    {
        contents.starts_with(b"\x7fELF")
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        !contents.is_empty()
    }
}

struct PrivateRunWorkspace {
    dir: PathBuf,
    binary_path: PathBuf,
}

impl Drop for PrivateRunWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn create_private_run_workspace(source_path: &str) -> io::Result<PrivateRunWorkspace> {
    let stem = Path::new(source_path)
        .file_stem()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("aura-run");
    let root = native_cache_root()
        .and_then(|cache_root| {
            let staging = cache_root.join("run-staging");
            create_private_cache_directory_all(&staging)
                .ok()
                .map(|()| staging)
        })
        .unwrap_or_else(std::env::temp_dir);
    for attempt in 0..16_u32 {
        let dir = root.join(format!(
            "aura-run-{}-{}-{attempt}",
            std::process::id(),
            system_time_nanos()
        ));
        match create_private_directory(&dir) {
            Ok(()) => {
                let binary_path = dir.join(stem);
                return Ok(PrivateRunWorkspace { dir, binary_path });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "exhausted private run staging directory attempts",
    ))
}

/// The output path, whether the build is a debug build, whether `-rpath` is
/// embedded, and the input arguments of `aura build`.
fn parse_build_args(args: Vec<String>) -> (PathBuf, bool, bool, Vec<String>) {
    let mut output = None;
    let mut debug = false;
    let mut embed_rpath = true;
    let mut input_args = Vec::new();
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "-o" | "--output" => {
                index += 1;
                output = Some(PathBuf::from(
                    args.get(index)
                        .cloned()
                        .unwrap_or_else(|| print_usage_and_exit(2)),
                ));
                index += 1;
            }
            "--backend" => {
                index += 1;
                let value = args
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| print_usage_and_exit(2));
                // Every build emits directly. `auto` and `direct` stay
                // accepted spellings of that one backend.
                if !matches!(value.as_str(), "auto" | "direct") {
                    print_usage_and_exit(2);
                }
                index += 1;
            }
            "--debug" => {
                debug = true;
                index += 1;
            }
            "--no-rpath" => {
                embed_rpath = false;
                index += 1;
            }
            _ => {
                input_args.push(args[index].clone());
                index += 1;
            }
        }
    }

    let output = output.unwrap_or_else(|| print_usage_and_exit(2));
    // `read_input` rejects a missing path.
    (output, debug, embed_rpath, input_args)
}

fn read_input(args: &mut impl Iterator<Item = String>) -> Input {
    let Some(first) = args.next() else {
        print_usage_and_exit(2);
    };

    if first == "--stdin" {
        let Some(virtual_path) = args.next() else {
            print_usage_and_exit(2);
        };
        if args.next().is_some() {
            print_usage_and_exit(2);
        }
        let mut source = String::new();
        if let Err(error) = io::stdin().read_to_string(&mut source) {
            eprintln!("failed to read source from stdin: {}", error);
            process::exit(1);
        }
        return Input {
            path: virtual_path,
            source,
            from_stdin: true,
        };
    }

    if args.next().is_some() {
        print_usage_and_exit(2);
    }

    read_input_path(first)
}

/// Reads the source file at `path`, a literal path rather than an option.
fn read_input_path(path: String) -> Input {
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("failed to read `{}`: {}", path, error);
            process::exit(1);
        }
    };

    Input {
        path,
        source,
        from_stdin: false,
    }
}

/// `aura verify`: proves the program's checks with an SMT solver and
/// reports each check it could not prove. With one file it exits 1 unless
/// every check was proved. With a directory, several files, or no path it
/// verifies each module of the package and exits 1 when a check failed or
/// has an outcome `--deny` names.
fn handle_verify_command(args: Vec<String>) {
    #[path = "verify_mutate_cmd.rs"]
    mod verify_mutate_cmd;
    if verify_mutate_cmd::requested(&args) {
        process::exit(verify_mutate_cmd::run(args));
    }
    let (diagnostic_format, args) = parse_diagnostic_format(args);
    let freestanding = args.iter().any(|arg| arg == "--freestanding");
    let (_target_scope, args) = if freestanding {
        let (target, args) = freestanding_args::take_target(args);
        (Some(build_options::bare_target_scope(target)), args)
    } else {
        (None, args)
    };
    let mut options = aura_compiler::verify::Options {
        cache_dir: verify_cache_root(),
        ..aura_compiler::verify::Options::default()
    };
    let mut deny = aura_compiler::verify::Deny::default();
    let spec_only = args.first().is_some_and(|arg| arg == SPEC_ONLY_FLAG);
    let args: Vec<String> = args.into_iter().skip(usize::from(spec_only)).collect();
    options.spec_only = spec_only;
    let mut per_function = false;
    let mut explain: Option<String> = None;
    let mut std_modules: Vec<String> = Vec::new();
    let mut rest = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let value = || {
            args.get(index + 1)
                .cloned()
                .unwrap_or_else(|| print_usage_and_exit(2))
        };
        match args[index].as_str() {
            "--solver" => {
                options.solver = Some(value());
                index += 2;
            }
            "--timeout" => {
                options.timeout_ms = value().parse().unwrap_or_else(|_| print_usage_and_exit(2));
                index += 2;
            }
            "--function" => {
                options.function_filter = Some(value());
                index += 2;
            }
            "--deny" => {
                if !deny.add(&value()) {
                    eprintln!("aura verify --deny accepts `not-modeled`, `undecided`, or `all`");
                    process::exit(2);
                }
                index += 2;
            }
            "--must-verify" => {
                eprintln!("aura verify: `--must-verify` is gone; write `@verified` above the function instead");
                process::exit(2);
            }
            "--report" => {
                per_function = true;
                index += 1;
            }
            "--std" => {
                std_modules.push(value());
                index += 2;
            }
            "--explain" => {
                explain = Some(value());
                index += 2;
            }
            "--no-cache" => {
                options.cache_dir = None;
                index += 1;
            }
            "--strict" | "--deny-warnings" => {
                options.spec_lints = aura_compiler::verify::SpecLints::Error;
                index += 1;
            }
            "--no-lints" => {
                options.spec_lints = aura_compiler::verify::SpecLints::Off;
                index += 1;
            }
            "--cross-check" => {
                options.cross_check = true;
                index += 1;
            }
            "--stability" => {
                options.stability = true;
                index += 1;
            }
            "--cross-solver" => {
                options.cross_check = true;
                options.cross_solver = Some(value());
                index += 2;
            }
            "--engine" => {
                options.engine =
                    aura_compiler::verify::EngineMode::parse(&value()).unwrap_or_else(|| {
                        eprintln!("aura verify --engine accepts `on`, `off`, or `check`");
                        process::exit(2);
                    });
                index += 2;
            }
            _ => {
                rest.push(args[index].clone());
                index += 1;
            }
        }
    }
    if !std_modules.is_empty() {
        if !rest.is_empty() {
            eprintln!("aura verify --std takes module names, not paths");
            process::exit(2);
        }
        process::exit(verify_std_modules(
            &std_modules,
            &options,
            diagnostic_format,
            per_function,
        ));
    }
    if options.spec_lints == aura_compiler::verify::SpecLints::Warn
        && aura_compiler::deny_warnings(Path::new(rest.last().map_or(".", String::as_str)))
    {
        options.spec_lints = aura_compiler::verify::SpecLints::Error;
    }
    let single = match rest.as_slice() {
        [first, ..] if first == "--stdin" => true,
        [path] => !Path::new(path).is_dir(),
        _ => false,
    };
    if !single {
        let package = verify_package(&rest, &options);
        if let Some(id) = &explain {
            let found = package.files.iter().find_map(|file| {
                let report = file.result.as_ref().ok()?;
                let obligation = report.obligations.iter().find(|ob| &ob.id == id)?;
                Some((
                    normalized_test_display_path(&file.path),
                    &file.source,
                    report,
                    obligation,
                ))
            });
            explain_or_exit(diagnostic_format, id, found);
            return;
        }
        if spec_only {
            write_package_spec(diagnostic_format, &package);
        } else {
            write_package_verification(diagnostic_format, &package, per_function);
        }
        if !package.passes(deny) {
            process::exit(1);
        }
        return;
    }
    let input = read_input(&mut rest.into_iter());
    let result = if freestanding {
        let program = checked_freestanding_program(&input, diagnostic_format);
        aura_compiler::verify_program(&program, &options)
    } else if input.from_stdin {
        aura_compiler::verify_path_with_source(Path::new(&input.path), &input.source, &options)
    } else {
        aura_compiler::verify_path(Path::new(&input.path), &options)
    };
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            emit_diagnostic(diagnostic_format, &input.path, &input.source, &error);
            process::exit(1);
        }
    };
    if let Some(id) = &explain {
        let found = report
            .obligations
            .iter()
            .find(|obligation| &obligation.id == id)
            .map(|obligation| (input.path.clone(), &input.source, &report, obligation));
        explain_or_exit(diagnostic_format, id, found);
        return;
    }
    match diagnostic_format {
        DiagnosticFormat::Human => {
            for diagnostic in &report.diagnostics() {
                eprintln!("{}", render_error(&input.path, &input.source, diagnostic));
            }
            if per_function {
                write_stdout(&function_status_table(&report));
            }
            if spec_only {
                write_stdout(&spec_summary(&input.path, &input.source, &report));
                if !report.passes(deny) {
                    process::exit(1);
                }
                return;
            }
            write_stdout(&verify_summary(&input.path, &report));
            // The bodies of imported modules are verified only in a run
            // of their own.
            if !report.unchecked_modules.is_empty() {
                write_stdout(&format!(
                    "imported modules not checked: {} ({}); `aura verify` with no path checks every module\n",
                    report.unchecked_modules.len(),
                    report.unchecked_modules.join(", ")
                ));
            }
        }
        DiagnosticFormat::Json => {
            write_stdout(&format!("{}\n", verify_report_json(&input.path, &report)));
        }
    }
    let passes = if spec_only {
        report.passes(deny)
    } else {
        report.is_proved() && report.lint_errors() == 0
    };
    if !passes {
        process::exit(1);
    }
}

/// `aura verify --std <module>`: proves the Aura-source part of each named
/// standard library module (`all` names every one) against its own
/// contracts (ADR-0238). Returns 1 when a function of one has the status
/// failed, so a contract its body breaks, and 0 otherwise.
fn verify_std_modules(
    names: &[String],
    options: &aura_compiler::verify::Options,
    diagnostic_format: DiagnosticFormat,
    per_function: bool,
) -> i32 {
    let all = aura_compiler::std_source_modules();
    let mut modules: Vec<&str> = Vec::new();
    for name in names {
        if name == "all" {
            modules.extend(all.iter().copied());
        } else if let Some(found) = all.iter().find(|module| *module == name) {
            modules.push(found);
        } else {
            eprintln!(
                "aura verify --std: `{name}` has no Aura source; modules with one: {}",
                all.join(", ")
            );
            return 2;
        }
    }
    modules.dedup();
    let mut code = 0;
    let mut json = Vec::new();
    for module in modules {
        let path = format!("std/{module}.au");
        let source = aura_compiler::std_module_source(module).unwrap_or_default();
        let report = match aura_compiler::verify_std_module(module, options) {
            Some(Ok(report)) => report,
            Some(Err(error)) => {
                emit_diagnostic(diagnostic_format, &path, source, &error);
                code = 1;
                continue;
            }
            None => continue,
        };
        if report.count_status(aura_compiler::verify::FunctionStatus::Failed) > 0 {
            code = 1;
        }
        // With `--strict`, the library gate (ADR-0291): every function
        // proved or trusted with a reason, and no spec lint. A program
        // does not check the `ensures` of a proved library function again.
        let strict = options.spec_lints == aura_compiler::verify::SpecLints::Error;
        let open: Vec<&aura_compiler::verify::FunctionReport> = if strict {
            report
                .function_reports
                .iter()
                .filter(|function| {
                    function.status == aura_compiler::verify::FunctionStatus::RuntimeChecked
                })
                .collect()
        } else {
            Vec::new()
        };
        if !open.is_empty() || report.lint_errors() > 0 {
            code = 1;
        }
        if diagnostic_format == DiagnosticFormat::Human {
            for function in &open {
                eprintln!(
                    "error[AU5240]: library function `{}` in {path} is runtime-checked; prove its checks, or mark it `@trusted(\"reason\")`",
                    function.name
                );
            }
            if strict {
                for lint in &report.lints {
                    eprintln!("error[{}]: {path}: {}", lint.kind.code(), lint.message);
                }
            }
        }
        match diagnostic_format {
            DiagnosticFormat::Human => {
                // Only the checks of a function that breaks its contract:
                // the other open checks stay as runtime checks.
                let failed: Vec<&str> = report
                    .function_reports
                    .iter()
                    .filter(|function| {
                        function.status == aura_compiler::verify::FunctionStatus::Failed
                    })
                    .map(|function| function.name.as_str())
                    .collect();
                for diagnostic in report.diagnostics() {
                    let in_failed = report.obligations.iter().any(|obligation| {
                        Some(obligation.span) == diagnostic.span
                            && failed.contains(&obligation.function.as_str())
                    });
                    if in_failed {
                        eprintln!("{}", render_error(&path, source, &diagnostic));
                    }
                }
                if per_function {
                    write_stdout(&function_status_table(&report));
                }
                write_stdout(&verify_summary(&path, &report));
            }
            DiagnosticFormat::Json => json.push(verify_report_json(&path, &report)),
        }
    }
    if diagnostic_format == DiagnosticFormat::Json {
        write_stdout(&format!("{}\n", serde_json::Value::Array(json)));
    }
    code
}

/// The first argument `aura spec` hands the verify command: check
/// contracts without bodies (ADR-0233).
const SPEC_ONLY_FLAG: &str = "--spec-only";

/// `aura spec`'s summary of one file: its contracts and examples, the
/// functions whose body is still a `todo` stub, and its lints.
fn spec_summary(path: &str, source: &str, report: &aura_compiler::verify::Report) -> String {
    use aura_compiler::verify::{ObligationKind, Status};
    let count = |kind: ObligationKind, proved: bool| {
        report
            .obligations
            .iter()
            .filter(|obligation| {
                obligation.kind == kind && (obligation.status == Status::Proved) == proved
            })
            .count()
    };
    let examples = count(ObligationKind::Example, true) + count(ObligationKind::Example, false);
    let contradicted = report
        .obligations
        .iter()
        .filter(|obligation| {
            obligation.kind == ObligationKind::Example
                && matches!(obligation.status, Status::Failed { .. })
        })
        .count();
    let impossible = count(ObligationKind::Satisfiable, false);
    let todos = todo_stub_count(path, source);
    let mut summary = format!(
        "spec {path}: {} functions, {todos} with a `todo` body; {} of {examples} examples agree with their contracts
",
        report.functions,
        examples - contradicted,
    );
    let lints = report.lints.len();
    summary.push_str(&format!(
        "contracts that can never hold: {impossible}; examples the contract rules out: {contradicted}; lints: {lints}{}
",
        if report.lint_errors() > 0 { " (errors)" } else { "" }
    ));
    let open = report
        .obligations
        .iter()
        .filter(|obligation| matches!(obligation.status, Status::Unknown | Status::Unsupported(_)));
    let open = open.count();
    if open > 0 {
        summary.push_str(&format!(
            "not decided: {open}; `aura spec` passes without them, and `aura verify` reports each
"
        ));
    }
    summary
}

/// How many functions of the module at `path` have a `todo` stub as the
/// first statement of their body.
fn todo_stub_count(path: &str, source: &str) -> usize {
    use aura_compiler::ast::{Item, Stmt};
    let Ok(module) = aura_compiler::parse_path_with_source(Path::new(path), source) else {
        return 0;
    };
    let is_stub = |body: &[Stmt]| matches!(body.first(), Some(Stmt::Assert(assert)) if assert.todo);
    module
        .items
        .iter()
        .map(|item| match item {
            Item::Function(function) => usize::from(is_stub(&function.body)),
            Item::Class(class) => class
                .methods
                .iter()
                .filter(|method| is_stub(&method.body))
                .count(),
            _ => 0,
        })
        .sum()
}

/// `aura spec` over several files: each file's diagnostics and summary.
fn write_package_spec(format: DiagnosticFormat, package: &aura_compiler::verify::PackageReport) {
    if format == DiagnosticFormat::Json {
        write_package_verification(format, package, false);
        return;
    }
    let mut lints = 0;
    for file in &package.files {
        let path = normalized_test_display_path(&file.path);
        match &file.result {
            Ok(report) => {
                for diagnostic in &report.diagnostics() {
                    eprintln!("{}", render_error(&path, &file.source, diagnostic));
                }
                lints += report.lints.len();
                write_stdout(&spec_summary(&path, &file.source, report));
            }
            Err(error) => {
                eprintln!("{}", render_error(&path, &file.source, error));
                write_stdout(&format!("not checked {path}: {}\n", error.message));
            }
        }
    }
    let totals = package.totals();
    write_stdout(&format!(
        "spec checked {} files: {} functions; {} failed; lints: {lints}\n",
        totals.files - totals.errors,
        totals.functions,
        totals.failed,
    ));
}

/// The summary of one verified file: its counts, and the open checks by
/// outcome when there are any.
fn verify_summary(path: &str, report: &aura_compiler::verify::Report) -> String {
    let cached = match report.cached {
        0 => String::new(),
        count => format!(", {count} from the proof cache"),
    };
    let mut summary = format!(
        "verified {path}: {} of {} checks proved in {} functions{cached} ({})\n",
        report.proved(),
        report.obligations.len(),
        report.functions,
        report.solver
    );
    summary.push_str(&format!("functions: {}\n", status_counts(report)));
    if !report.lints.is_empty() {
        let kind = if report.lint_errors() > 0 {
            "errors"
        } else {
            "warnings"
        };
        summary.push_str(&format!(
            "spec lints: {} ({kind}); `@allow(\"name\")` turns one off for a function\n",
            report.lints.len()
        ));
    }
    if !report.unstable.is_empty() {
        summary.push_str(&format!(
            "unstable proofs: {} (proved, but not proved again with another seed or a smaller limit)\n",
            report.unstable.len()
        ));
    }
    if !report.is_proved() {
        let todos = match report.todos() {
            0 => String::new(),
            count => format!(", {count} todo"),
        };
        summary.push_str(&format!(
            "not proved: {} failed, {} not modeled, {} undecided{todos}\n",
            report.failed(),
            report.not_modeled(),
            report.undecided()
        ));
        if !report.disputes.is_empty() {
            summary.push_str(&format!(
                "the solvers disagree about {} of the undecided checks\n",
                report.disputes.len()
            ));
        }
    }
    summary
}

/// How many functions have each status, as `2 proved, 1 runtime-checked,
/// 0 trusted, 0 failed`.
fn status_counts(report: &aura_compiler::verify::Report) -> String {
    statuses_text(std::array::from_fn(|index| {
        report.count_status(aura_compiler::verify::FunctionStatus::ALL[index])
    }))
}

fn statuses_text(counts: [usize; 4]) -> String {
    aura_compiler::verify::FunctionStatus::ALL
        .iter()
        .zip(counts)
        .map(|(status, count)| format!("{count} {}", status.name()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `aura verify --report`: each function's status and proved share of its
/// checks, then the share of the file's functions that are proved.
fn function_status_table(report: &aura_compiler::verify::Report) -> String {
    use aura_compiler::verify::FunctionStatus;
    let width = report
        .function_reports
        .iter()
        .map(|function| function.name.len())
        .max()
        .unwrap_or(0)
        .max("function".len());
    let mut table = format!("{:<width$}  {:<15}  checks proved\n", "function", "status");
    for function in &report.function_reports {
        let checks = match function.status {
            FunctionStatus::Trusted => "not checked".to_string(),
            _ => format!("{} of {}", function.proved, function.checks),
        };
        let mut line = format!(
            "{:<width$}  {:<15}  {checks}",
            function.name,
            function.status.name()
        );
        match &function.marker {
            Some(aura_compiler::ast::ProofMarker::Trusted { reason, .. }) => {
                line.push_str(&format!("  (trusted: {reason})"));
            }
            Some(aura_compiler::ast::ProofMarker::Verified { .. }) => {
                line.push_str("  (@verified)")
            }
            None => {}
        }
        table.push_str(line.trim_end());
        table.push('\n');
    }
    let open: Vec<_> = report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != aura_compiler::verify::Status::Proved)
        .collect();
    if !open.is_empty() {
        table.push_str("open checks (`aura verify --explain <id>` tells more):\n");
        for obligation in open {
            table.push_str(&format!(
                "  {}  line {}  {} in `{}`: {}\n",
                obligation.id,
                obligation.span.line,
                obligation.kind.name(),
                obligation.function,
                obligation.fix.category()
            ));
        }
    }
    table.push_str(&format!(
        "proved share: {}\n",
        proved_share(
            report.count_status(FunctionStatus::Proved),
            report
                .function_reports
                .iter()
                .filter(|function| !function.is_example())
                .count()
        )
    ));
    table
}

/// `aura verify --explain <id>`: prints what is known of one check, or
/// exits 2 when no check has the id.
fn explain_or_exit(
    format: DiagnosticFormat,
    id: &str,
    found: Option<(
        String,
        &String,
        &aura_compiler::verify::Report,
        &aura_compiler::verify::ObligationReport,
    )>,
) {
    let Some((path, source, report, obligation)) = found else {
        eprintln!("aura verify: no check has the id `{id}`; `aura verify --report` lists the ids of open checks");
        process::exit(2);
    };
    match format {
        DiagnosticFormat::Json => {
            let index = report
                .obligations
                .iter()
                .position(|candidate| std::ptr::eq(candidate, obligation))
                .unwrap_or_default();
            let entry = verify_report_json(&path, report)["obligations"][index].clone();
            let output = serde_json::json!({
                "schema_version": VERIFY_SCHEMA_VERSION,
                "path": path,
                "obligation": entry,
            });
            write_stdout(&format!("{output}\n"));
        }
        DiagnosticFormat::Human => write_stdout(&explain_obligation(&path, source, obligation)),
    }
}

/// The human explanation of one check: where it is, what the verifier
/// showed, the inputs and branches of a failing run, and what to try.
fn explain_obligation(
    path: &str,
    source: &str,
    obligation: &aura_compiler::verify::ObligationReport,
) -> String {
    use aura_compiler::verify::Status;
    let line_text = |line: usize| {
        source
            .lines()
            .nth(line.wrapping_sub(1))
            .unwrap_or("")
            .trim()
    };
    let mut text = format!(
        "{}: {} in `{}` at {path}:{}:{}\n  {}\n  {}\n",
        obligation.id,
        obligation.kind.name(),
        obligation.function,
        obligation.span.line,
        obligation.span.column,
        line_text(obligation.span.line),
        obligation.message
    );
    match &obligation.status {
        Status::Proved => text.push_str("status: proved\n"),
        Status::Unknown => {
            text.push_str("status: undecided: the solver gave up within the limit\n")
        }
        Status::Unsupported(reason) => text.push_str(&format!("status: not modeled: {reason}\n")),
        Status::Failed {
            counterexample,
            path: steps,
        } => {
            text.push_str("status: failed\n");
            if !counterexample.is_empty() {
                text.push_str("counterexample:\n");
                for (name, value) in counterexample {
                    text.push_str(&format!("  {name} = {value}\n"));
                }
            }
            if !steps.is_empty() {
                text.push_str("path to the failure:\n");
                for step in steps {
                    text.push_str(&format!(
                        "  line {}: {}  {}\n",
                        step.line,
                        if step.taken { "true " } else { "false" },
                        line_text(step.line)
                    ));
                }
            }
        }
    }
    if obligation.fix != aura_compiler::verify::Fix::None {
        text.push_str(&format!(
            "fix ({}): {}\n",
            obligation.fix.category(),
            obligation.fix.hint()
        ));
    }
    text
}

/// `3 of 4 functions proved (75%)`.
fn proved_share(proved: usize, functions: usize) -> String {
    let percent = (proved * 100).checked_div(functions).unwrap_or(100);
    format!("{proved} of {functions} functions proved ({percent}%)")
}

fn function_reports_json(report: &aura_compiler::verify::Report) -> JsonValue {
    JsonValue::Array(
        report
            .function_reports
            .iter()
            .map(|function| {
                let (marker, reason) = match &function.marker {
                    Some(aura_compiler::ast::ProofMarker::Trusted { reason, .. }) => {
                        (JsonValue::from("trusted"), JsonValue::from(reason.as_str()))
                    }
                    Some(aura_compiler::ast::ProofMarker::Verified { .. }) => {
                        (JsonValue::from("verified"), JsonValue::Null)
                    }
                    None => (JsonValue::Null, JsonValue::Null),
                };
                serde_json::json!({
                    "name": function.name,
                    "line": function.span.line,
                    "column": function.span.column,
                    "status": function.status.name(),
                    "marker": marker,
                    "reason": reason,
                    "checks": function.checks,
                    "proved": function.proved,
                })
            })
            .collect(),
    )
}

fn status_counts_json(counts: [usize; 4]) -> JsonValue {
    let mut object = serde_json::Map::new();
    for (status, count) in aura_compiler::verify::FunctionStatus::ALL
        .iter()
        .zip(counts)
    {
        object.insert(status.name().replace('-', "_"), JsonValue::from(count));
    }
    JsonValue::Object(object)
}

/// The version of the JSON that `aura verify --format json` writes. 2 adds
/// stable obligation ids, typed counterexample values, the path a failing
/// run takes and a fix category (ADR-0222).
const VERIFY_SCHEMA_VERSION: u32 = 2;

/// One input of a counterexample as JSON: its name, the value as the
/// report prints it, and the value typed as JSON where it is a number or a
/// truth value.
fn counterexample_value_json(name: &str, text: &str) -> JsonValue {
    let (kind, value) = if let Ok(number) = text.parse::<i64>() {
        ("int", JsonValue::from(number))
    } else if text.parse::<i128>().is_ok() {
        ("int", JsonValue::String(text.to_string()))
    } else if let Ok(truth) = text.parse::<bool>() {
        ("bool", JsonValue::Bool(truth))
    } else if let Some(number) = text
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .and_then(serde_json::Number::from_f64)
    {
        ("float", JsonValue::Number(number))
    } else {
        ("other", JsonValue::String(text.to_string()))
    };
    serde_json::json!({"name": name, "type": kind, "value": value, "text": text})
}

/// One file's report as JSON.
fn verify_report_json(path: &str, report: &aura_compiler::verify::Report) -> JsonValue {
    let obligations = report
        .obligations
        .iter()
        .enumerate()
        .map(|(index, obligation)| {
            let (status, detail) = match &obligation.status {
                // The solvers of a cross-check disagree about this one.
                _ if report.disputed_by(index).is_some() => (
                    "disputed",
                    JsonValue::String(report.disputed_by(index).unwrap_or_default().to_string()),
                ),
                aura_compiler::verify::Status::Proved => ("proved", JsonValue::Null),
                aura_compiler::verify::Status::Failed { counterexample, .. } => (
                    "failed",
                    serde_json::json!(counterexample
                        .iter()
                        .map(|(name, value)| counterexample_value_json(name, value))
                        .collect::<Vec<_>>()),
                ),
                aura_compiler::verify::Status::Unsupported(reason)
                    if obligation.kind == aura_compiler::verify::ObligationKind::Todo =>
                {
                    ("todo", JsonValue::String(reason.clone()))
                }
                aura_compiler::verify::Status::Unknown => ("unknown", JsonValue::Null),
                aura_compiler::verify::Status::Unsupported(reason) => {
                    ("unsupported", JsonValue::String(reason.clone()))
                }
            };
            let path = match &obligation.status {
                aura_compiler::verify::Status::Failed { path, .. } => path
                    .iter()
                    .map(|step| serde_json::json!({"line": step.line, "taken": step.taken}))
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            let fix = match &obligation.fix {
                aura_compiler::verify::Fix::None => JsonValue::Null,
                fix => {
                    let mut entry = serde_json::json!({
                        "category": fix.category(),
                        "hint": fix.hint(),
                    });
                    if let aura_compiler::verify::Fix::StrengthenCalleeEnsures(callee) = fix {
                        entry["callee"] = JsonValue::String(callee.clone());
                    }
                    entry
                }
            };
            serde_json::json!({
                "id": obligation.id,
                "kind": obligation.kind.name(),
                "function": obligation.function,
                "line": obligation.span.line,
                "column": obligation.span.column,
                "message": obligation.message,
                "status": status,
                "detail": detail,
                "path": path,
                "fix": fix,
            })
        })
        .collect::<Vec<_>>();
    let must_verify = report
        .must_verify
        .iter()
        .map(|marked| {
            serde_json::json!({
                "function": marked.function,
                "line": marked.span.line,
                "open": marked.open,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "schema_version": VERIFY_SCHEMA_VERSION,
        "solver": report.solver,
        "functions": report.functions,
        "cached": report.cached,
        "engine_proved": report.engine_proved,
        "proved": report.proved(),
        "failed": report.failed(),
        "not_modeled": report.not_modeled(),
        "undecided": report.undecided(),
        "todo": report.todos(),
        "obligations": obligations,
        "must_verify": must_verify,
        "function_statuses": function_reports_json(report),
        "status_counts": status_counts_json(std::array::from_fn(|index| {
            report.count_status(aura_compiler::verify::FunctionStatus::ALL[index])
        })),
        "unchecked_modules": report.unchecked_modules,
        "unstable": report
            .unstable
            .iter()
            .map(|unstable| {
                serde_json::json!({
                    "id": report.obligations[unstable.obligation].id,
                    "variants": unstable.variants,
                })
            })
            .collect::<Vec<_>>(),
        "lints": report
            .lints
            .iter()
            .map(|lint| {
                serde_json::json!({
                    "code": lint.kind.code(),
                    "name": lint.kind.name(),
                    "function": lint.function,
                    "line": lint.span.line,
                    "column": lint.span.column,
                    "message": lint.message,
                    "error": report.lint_errors() > 0,
                })
            })
            .collect::<Vec<_>>(),
        "diagnostics": report
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.structured(path))
            .collect::<Vec<_>>(),
    })
}

/// Verifies every module of a package: each `.au` file under each input,
/// where a directory stands for its `src` directory when it has one. No
/// input means the current directory.
fn verify_package(
    inputs: &[String],
    options: &aura_compiler::verify::Options,
) -> aura_compiler::verify::PackageReport {
    let current = [".".to_string()];
    let inputs = if inputs.is_empty() { &current } else { inputs };
    let roots = inputs
        .iter()
        .map(|input| {
            let path = PathBuf::from(input);
            if path.is_dir() {
                aura_compiler::verify::package_source_root(&path)
            } else {
                path
            }
        })
        .collect::<Vec<_>>();
    let paths = collect_aura_source_paths(&roots).unwrap_or_else(|error| {
        eprintln!("{error}");
        process::exit(1);
    });
    if paths.is_empty() {
        eprintln!("no Aura source files found");
        process::exit(1);
    }
    aura_compiler::verify::verify_files(&paths, options)
}

/// Prints the result of a run over several files: each file's diagnostics
/// and summary, then one line of totals; or one JSON document.
fn write_package_verification(
    format: DiagnosticFormat,
    package: &aura_compiler::verify::PackageReport,
    per_function: bool,
) {
    let totals = package.totals();
    match format {
        DiagnosticFormat::Human => {
            for file in &package.files {
                let path = normalized_test_display_path(&file.path);
                match &file.result {
                    Ok(report) => {
                        for diagnostic in &report.diagnostics() {
                            eprintln!("{}", render_error(&path, &file.source, diagnostic));
                        }
                        if per_function {
                            write_stdout(&function_status_table(report));
                        }
                        write_stdout(&verify_summary(&path, report));
                    }
                    Err(error) => {
                        eprintln!("{}", render_error(&path, &file.source, error));
                        write_stdout(&format!("not verified {path}: {}\n", error.message));
                    }
                }
            }
            let cached = match totals.cached {
                0 => String::new(),
                count => format!(", {count} from the proof cache"),
            };
            let errors = match totals.errors {
                0 => String::new(),
                count => format!(", {count} files not verified"),
            };
            write_stdout(&format!(
                "verified {} files: {} of {} checks proved in {} functions{cached}; {} failed, {} not modeled, {} undecided{errors}\n",
                totals.files - totals.errors,
                totals.proved,
                totals.checks,
                totals.functions,
                totals.failed,
                totals.not_modeled,
                totals.undecided,
            ));
            write_stdout(&format!(
                "functions: {}; {}\n",
                statuses_text(totals.statuses),
                proved_share(totals.statuses[0], totals.statuses.iter().sum())
            ));
        }
        DiagnosticFormat::Json => {
            let files = package
                .files
                .iter()
                .map(|file| {
                    let path = normalized_test_display_path(&file.path);
                    let mut entry = match &file.result {
                        Ok(report) => verify_report_json(&path, report),
                        Err(error) => serde_json::json!({
                            "schema_version": VERIFY_SCHEMA_VERSION,
                            "error": error.structured(&path),
                        }),
                    };
                    entry["path"] = JsonValue::String(path);
                    entry
                })
                .collect::<Vec<_>>();
            let output = serde_json::json!({
                "schema_version": VERIFY_SCHEMA_VERSION,
                "files": files,
                "totals": verify_totals_json(&totals),
            });
            write_stdout(&format!("{output}\n"));
        }
    }
}

fn verify_totals_json(totals: &aura_compiler::verify::Totals) -> JsonValue {
    serde_json::json!({
        "files": totals.files,
        "errors": totals.errors,
        "functions": totals.functions,
        "cached": totals.cached,
        "engine_proved": totals.engine_proved,
        "checks": totals.checks,
        "proved": totals.proved,
        "failed": totals.failed,
        "not_modeled": totals.not_modeled,
        "undecided": totals.undecided,
        "status_counts": status_counts_json(totals.statuses),
    })
}

/// The proof cache of `aura verify`: `verify` under `AURA_CACHE_DIR` when
/// it is set, else `~/.cache/aura/verify`.
fn verify_cache_root() -> Option<PathBuf> {
    match std::env::var_os("AURA_CACHE_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir).join("verify")),
        None => aura_compiler::host_path::home_dir().map(|home| {
            PathBuf::from(home)
                .join(".cache")
                .join("aura")
                .join("verify")
        }),
    }
}

fn parse_diagnostic_format(args: Vec<String>) -> (DiagnosticFormat, Vec<String>) {
    let mut format = DiagnosticFormat::Human;
    let mut remaining = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--format" {
            let value = args
                .get(index + 1)
                .unwrap_or_else(|| print_usage_and_exit(2));
            format = match value.as_str() {
                "human" => DiagnosticFormat::Human,
                "json" => DiagnosticFormat::Json,
                _ => print_usage_and_exit(2),
            };
            index += 2;
        } else {
            remaining.push(args[index].clone());
            index += 1;
        }
    }
    (format, remaining)
}

fn emit_diagnostic(format: DiagnosticFormat, path: &str, source: &str, error: &Diagnostic) {
    match format {
        DiagnosticFormat::Human => eprintln!("{}", render_error(path, source, error)),
        DiagnosticFormat::Json => {
            let report = serde_json::json!({
                "schema_version": 1,
                "diagnostics": [error.structured(path)],
            });
            source_diagnostics::json_outcome(report);
        }
    }
}

/// Reports what a freestanding build of `input` cannot compile, and exits
/// when it finds anything (ADR-0094). A program an ordinary check rejects
/// reports that error.
fn checked_freestanding_program(
    input: &Input,
    format: DiagnosticFormat,
) -> aura_compiler::sema::Program {
    let result = aura_compiler::check_freestanding_path(
        Path::new(&input.path),
        input.from_stdin.then_some(input.source.as_str()),
    );
    let program = result.unwrap_or_else(|error| {
        emit_diagnostics(format, &input.path, &input.source, vec![error]);
        process::exit(1);
    });
    let problems = aura_compiler::check_freestanding(
        &aura_compiler::mir::lower_with_source_locations(&program),
    );
    if !problems.is_empty() {
        emit_diagnostics(format, &input.path, &input.source, problems);
        process::exit(1);
    }
    program
}

/// Reports `errors` together: each as text, or all in one JSON report. An
/// error in another file of the program is shown with that file's source.
fn emit_diagnostics(format: DiagnosticFormat, path: &str, source: &str, errors: Vec<Diagnostic>) {
    let errors = errors
        .into_iter()
        .map(|error| match error.render_path.clone() {
            Some(other) if other != path && error.render_source.is_none() => {
                match fs::read_to_string(&other) {
                    Ok(text) => error.with_render_context(other, text),
                    Err(_) => error,
                }
            }
            _ => error,
        })
        .collect::<Vec<_>>();
    match format {
        DiagnosticFormat::Human => {
            for error in &errors {
                eprintln!("{}", render_error(path, source, error));
            }
        }
        DiagnosticFormat::Json => {
            let report = serde_json::json!({
                "schema_version": 1,
                "diagnostics": errors
                    .iter()
                    .map(|error| error.structured(path))
                    .collect::<Vec<_>>(),
            });
            source_diagnostics::json_outcome(report);
        }
    }
}

/// `aura build --lib`: checks `mir` can be a library, builds it at
/// `output` and writes its header, or reports why not and exits.
fn build_library_or_exit(
    input: &Input,
    mir: &MirModule,
    output: &Path,
    options: &library_build::LibraryOptions,
    diagnostic_format: DiagnosticFormat,
) {
    let name = options
        .name
        .clone()
        .unwrap_or_else(|| aura_compiler::c_library::default_library_name(output));
    let problems = aura_compiler::c_library::check_library(mir, &name);
    if !problems.is_empty() {
        for problem in &problems {
            emit_diagnostic(diagnostic_format, &input.path, &input.source, problem);
        }
        process::exit(1);
    }
    let header = library_build::header_path(output, options);
    let mut wait_reported = false;
    let mut on_wait = || {
        if !wait_reported && diagnostic_format == DiagnosticFormat::Human {
            eprintln!("aura: waiting for another build of the Aura runtime");
            wait_reported = true;
        }
    };
    match library_build::build_library(
        &input.path,
        &input.source,
        mir,
        output,
        &name,
        &header,
        &mut on_wait,
    ) {
        Ok(()) => eprintln!(
            "aura: built library `{}` with header `{}`",
            output.display(),
            header.display()
        ),
        Err(message) => {
            emit_diagnostic(
                diagnostic_format,
                &input.path,
                &input.source,
                &Diagnostic::new(message),
            );
            process::exit(1);
        }
    }
}

/// `aura build --dev`: builds the program as `dev_build` describes and
/// reports how, or exits 1.
fn build_dev_or_exit(
    input: &Input,
    output: &Path,
    embed_rpath: bool,
    format: DiagnosticFormat,
    no_verify: bool,
) {
    let mut progress = Vec::new();
    let built = {
        let mut reporter = NativeProgressReporter {
            report_human: format == DiagnosticFormat::Human,
            messages: &mut progress,
            wait_reported: false,
            rebuild_reported: false,
        };
        dev_build::build(input, output, embed_rpath, format, no_verify, &mut || {
            reporter.wait()
        })
    };
    let error = match built {
        Ok(_) if format == DiagnosticFormat::Json => {
            source_diagnostics::json_outcome(JsonValue::Null);
            return;
        }
        Ok(units) => {
            eprintln!(
                "aura: built `{}` with direct backend (dev, compiled {} of {} units)",
                output.display(),
                units.compiled,
                units.all
            );
            return;
        }
        Err(dev_build::Stop::Verification) => process::exit(1),
        Err(dev_build::Stop::Program(error)) => error,
        Err(dev_build::Stop::Build(message)) => {
            let mut error = Diagnostic::new(message);
            if format == DiagnosticFormat::Json {
                for message in progress {
                    error = error.with_note(message);
                }
            }
            error
        }
    };
    emit_diagnostic(format, &input.path, &input.source, &error);
    process::exit(1);
}

/// `aura build --freestanding`: writes one relocatable object for a
/// machine with no operating system, and links nothing (ADR-0094).
fn build_freestanding(args: Vec<String>, diagnostics: source_diagnostics::Options) {
    let (diagnostic_format, args) = parse_diagnostic_format(args);
    let (target, args) = freestanding_args::take_target(args);
    let _target_scope = build_options::bare_target_scope(target);
    let (proved_checks, rest) = proved_checks::take_choice_or_exit(args);
    let (dev, rest) = dev_build::take_flag(rest);
    let (output_path, debug, _, input_args) = parse_build_args(rest);
    if debug || dev {
        let flag = if debug { "--debug" } else { "--dev" };
        eprintln!("aura: `{flag}` does not apply to a freestanding build");
        process::exit(2);
    }
    let input = read_input(&mut input_args.into_iter());
    diagnostics.before_build(&input, diagnostic_format);
    let program = checked_freestanding_program(&input, diagnostic_format);
    // No verification runs before a freestanding build, so it keeps every
    // check unless asked.
    let lowered = if let Some(options) = proved_checks.options(false, false) {
        aura_compiler::lower_program_to_mir_with_proved_checks(&program, false, &options).map(
            |(mir, removed)| {
                proved_checks.report(removed, diagnostic_format);
                mir
            },
        )
    } else {
        Ok(aura_compiler::lower_to_mir(&program))
    };
    let object = lowered.map_err(|error| vec![error]).and_then(|mir| {
        aura_compiler::emit_freestanding_object(&mir, &input.path, &input.source, target)
    });
    let written = object.and_then(|object| {
        fs::write(&output_path, &object).map_err(|error| {
            vec![Diagnostic::new(format!(
                "failed to write `{}`: {error}",
                output_path.display()
            ))]
        })?;
        Ok(object.len())
    });
    match written {
        Ok(bytes) => eprintln!(
            "aura: built `{}` for `{}` (freestanding object, {bytes} bytes)",
            output_path.display(),
            target.name()
        ),
        Err(errors) => {
            emit_diagnostics(diagnostic_format, &input.path, &input.source, errors);
            process::exit(1);
        }
    }
}

fn emit_structured_diagnostic(error: StructuredDiagnostic) {
    let report = serde_json::json!({
        "schema_version": 1,
        "diagnostics": [error],
    });
    source_diagnostics::json_outcome(report);
}

fn render_error(path: &str, source: &str, error: &Diagnostic) -> String {
    error.render_with_source(path, source)
}

fn build_binary(
    path: &str,
    source: &str,
    mir: &MirModule,
    output_path: &Path,
    debug: bool,
    embed_rpath: bool,
    mut on_wait: impl FnMut(),
) -> std::result::Result<(), String> {
    let runtime_lock = acquire_native_runtime_build_lock(Some(&mut on_wait))?;
    link_direct_native_binary(
        path,
        source,
        mir,
        output_path,
        runtime_lock,
        debug,
        embed_rpath,
    )
    .map(|_| ())
}

#[cfg(test)]
fn build_direct_native_binary(
    path: &str,
    source: &str,
    mir: &MirModule,
    output_path: &Path,
    on_wait: Option<&mut dyn FnMut()>,
) -> std::result::Result<(), String> {
    let runtime_lock = acquire_native_runtime_build_lock(on_wait)?;
    build_direct_native_binary_with_identity(path, source, mir, output_path, runtime_lock)
        .map(|_| ())
}

fn build_direct_native_binary_with_identity(
    path: &str,
    source: &str,
    mir: &MirModule,
    output_path: &Path,
    runtime_lock: Option<NativeBuildLock>,
) -> std::result::Result<NativeRuntimeIdentity, String> {
    link_direct_native_binary(path, source, mir, output_path, runtime_lock, false, true)
}

/// Emits `mir`, links it with the runtime at `output_path`, and returns the
/// runtime's identity. A `debug` build keeps its DWARF: the objects are
/// unoptimized, nothing is stripped, and on macOS `dsymutil` collects the
/// DWARF into `<output>.dSYM` before the objects are removed.
fn link_direct_native_binary(
    path: &str,
    source: &str,
    mir: &MirModule,
    output_path: &Path,
    runtime_lock: Option<NativeBuildLock>,
    debug: bool,
    embed_rpath: bool,
) -> std::result::Result<NativeRuntimeIdentity, String> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "failed to create output directory `{}`: {}",
                parent.display(),
                error
            )
        })?;
    }

    let native_runtime = ensure_native_runtime_artifacts()?;
    let objects = if debug {
        emit_host_native_debug_objects_with_metadata(mir, path, source)?
    } else {
        emit_host_native_objects_with_metadata(mir, path, source)?
    };
    let temp_objects = (0..objects.len())
        .map(|unit| temporary_direct_object_path(output_path, unit))
        .collect::<Vec<_>>();
    let remove_temp_objects = || {
        for temp_object in &temp_objects {
            let _ = fs::remove_file(temp_object);
        }
    };
    for (temp_object, object_bytes) in temp_objects.iter().zip(objects) {
        if let Err(error) = write_private_file(temp_object, &object_bytes) {
            remove_temp_objects();
            return Err(format!(
                "failed to write direct backend object `{}`: {}",
                temp_object.display(),
                error
            ));
        }
    }
    let temp_staticlib = temporary_direct_staticlib_path(output_path);
    let archive_stamp_before = fs::metadata(&native_runtime.staticlib)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(&native_runtime.staticlib, &metadata));
    let staticlib_bytes = fs::read(&native_runtime.staticlib).map_err(|error| {
        format!(
            "failed to read Aura runtime library `{}`: {}",
            native_runtime.staticlib.display(),
            error
        )
    })?;
    let archive_stamp_after = fs::metadata(&native_runtime.staticlib)
        .ok()
        .and_then(|metadata| runtime_archive_memo_stamp(&native_runtime.staticlib, &metadata));
    // The identity memo describes the build machine's archive, which a
    // `--target` build does not read.
    let stable_archive_stamp = archive_stamp_before
        .filter(|before| archive_stamp_after.as_ref() == Some(before))
        .filter(|_| aura_compiler::hosted_target().is_none());
    // Return the identity of the exact bytes staged for this link. A Cargo
    // refresh can replace the workspace archive after pre-build lookup, so
    // storing under the earlier identity would make the immediate warm run
    // miss and could associate the binary with the wrong runtime. A memo whose
    // stamp held across the read describes these bytes, exactly as a warm
    // lookup trusts it, so only a missing or stale memo rehashes the archive.
    let memo_digest = stable_archive_stamp.as_deref().and_then(|stamp| {
        let memo = authoritative_runtime_identity_memo()?;
        read_runtime_identity_memo(&memo, stamp).map(|identity| identity.archive_digest)
    });
    let runtime_identity = NativeRuntimeIdentity {
        archive_digest: memo_digest.unwrap_or_else(|| runtime_archive_digest(&staticlib_bytes)),
        native_link_args: native_runtime.native_link_args.clone(),
    };
    write_private_file(&temp_staticlib, &staticlib_bytes).map_err(|error| {
        format!(
            "failed to stage Aura runtime library `{}` as `{}`: {}",
            native_runtime.staticlib.display(),
            temp_staticlib.display(),
            error
        )
    })?;
    if let Some(stamp) = stable_archive_stamp {
        let current_stamp = fs::metadata(&native_runtime.staticlib)
            .ok()
            .and_then(|metadata| runtime_archive_memo_stamp(&native_runtime.staticlib, &metadata));
        if current_stamp.as_deref() == Some(stamp.as_str()) {
            write_runtime_identity_memos(&stamp, &runtime_identity);
        }
    }
    // The linker consumes the private staticlib snapshot written above. Once
    // that snapshot and its identity memo exist, another process may refresh
    // the workspace runtime without changing this build's inputs.
    drop(runtime_lock);

    let mut command = match native_link_command(
        &temp_objects,
        &temp_staticlib,
        output_path,
        &native_runtime.native_link_args,
        &mir.foreign_link,
        debug,
        embed_rpath,
    ) {
        Ok(command) => command,
        Err(error) => {
            let _ = fs::remove_file(&temp_staticlib);
            remove_temp_objects();
            return Err(error);
        }
    };

    let prune_metadata = !debug
        && aura_compiler::hosted_target().is_none()
        && native_link_size::prune_metadata(std::env::consts::OS, mir, native_keep_symbols());
    if prune_metadata && cfg!(target_os = "macos") {
        command.arg("-Wl,-dead_strip_dylibs");
    }
    let result = command
        .output()
        .map_err(|error| format!("failed to run native linker for direct backend: {}", error));
    let _ = fs::remove_file(&temp_staticlib);

    let linked = result.and_then(|output| {
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "direct backend link failed:\n{}",
                linker_failure_text(&output.stdout, &output.stderr)
            ))
        }
    });
    // A macOS link leaves the DWARF in the objects, so the bundle must be
    // made while they still exist.
    let collected = linked.and_then(|()| {
        if debug && std::env::consts::OS == "macos" {
            collect_debug_symbols(output_path)
        } else {
            Ok(())
        }
    });
    remove_temp_objects();
    collected?;
    if !debug {
        strip_user_binary(output_path, prune_metadata)?;
    }
    Ok(runtime_identity)
}

/// The command that links a program's objects with the runtime library: the
/// C compiler driver named by `CC`, or `cc`.
#[cfg(not(windows))]
fn native_link_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output_path: &Path,
    native_link_args: &[String],
    foreign: &aura_compiler::ForeignLinkPlan,
    debug: bool,
    embed_rpath: bool,
) -> std::result::Result<Command, String> {
    let target = aura_compiler::hosted_target();
    let cc = match target {
        Some(target) => target_link_driver(target)?,
        None => std::env::var_os("CC").unwrap_or_else(|| "cc".into()),
    };
    let mut command = Command::new(cc);
    let musl = target.and_then(musl_support_dir);
    if let Some(directory) = &musl {
        command.args(MUSL_LINK_MODE);
        command.args(MUSL_START_OBJECTS.map(|name| directory.join(name)));
    }
    command.args(objects).arg("-o").arg(output_path);
    command.args(target_link_args(target, debug, native_keep_symbols()));
    if let Some(directory) = &musl {
        // The C library calls compiler support routines that the runtime
        // library holds, so the linker reads the two as one group.
        command.arg("-L").arg(directory).arg("-Wl,--start-group");
    }
    command.arg(staticlib);
    for arg in native_link_args {
        command.arg(arg);
    }
    if let Some(directory) = &musl {
        // C objects in the runtime library call the compiler's support
        // library, which `-nostdlib` leaves out.
        command.arg("-lgcc").arg("-Wl,--end-group");
        command.args(MUSL_END_OBJECTS.map(|name| directory.join(name)));
    }
    command.args(foreign_link_args(
        foreign,
        std::env::consts::OS,
        embed_rpath,
    )?);
    if debug {
        command.args(debug_binary_link_args(std::env::consts::OS));
    } else {
        command.args(user_binary_link_args(std::env::consts::OS));
    }
    Ok(command)
}

/// The command that links a program's objects with the runtime library:
/// the Microsoft linker, found through the Visual Studio installation with
/// the library paths of the C runtime and the Windows SDK set. A Windows
/// program loads a library from its own directory or `PATH`, so there is no
/// run path to embed.
#[cfg(windows)]
fn native_link_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output_path: &Path,
    native_link_args: &[String],
    foreign: &aura_compiler::ForeignLinkPlan,
    debug: bool,
    _embed_rpath: bool,
) -> std::result::Result<Command, String> {
    let mut command =
        find_msvc_tools::find("x86_64-pc-windows-msvc", "link.exe").ok_or_else(|| {
            "cannot find the Microsoft linker `link.exe`: install the Visual Studio Build Tools \
             with the \"Desktop development with C++\" workload"
                .to_string()
        })?;
    command.args(msvc_link_args(
        objects,
        staticlib,
        output_path,
        native_link_args,
        foreign,
        debug,
    )?);
    // An installed runtime keeps the import libraries it names beside it. A
    // source checkout finds them in the Cargo registry they were built from.
    let mut search = Vec::new();
    search.extend(staticlib.parent().map(Path::to_path_buf));
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".cargo")));
    if let Some(cargo_home) = cargo_home {
        search.extend(windows_import_library_dirs(native_link_args, &cargo_home));
    }
    for directory in search {
        let mut argument = std::ffi::OsString::from("/LIBPATH:");
        argument.push(directory);
        command.arg(argument);
    }
    Ok(command)
}

/// The Cargo registry directories that hold the `windows.<version>.lib`
/// import libraries among `native_link_args`. The Rust `windows-targets`
/// crates ship those libraries, and the runtime's static library names them
/// without carrying them.
#[cfg(any(windows, test))]
fn windows_import_library_dirs(native_link_args: &[String], cargo_home: &Path) -> Vec<PathBuf> {
    let Ok(registries) = fs::read_dir(cargo_home.join("registry").join("src")) else {
        return Vec::new();
    };
    let registries = registries
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    let mut directories = Vec::new();
    for argument in native_link_args {
        let Some(_version) = argument
            .strip_prefix("windows.")
            .and_then(|rest| rest.strip_suffix(".lib"))
            .filter(|version| {
                !version.is_empty()
                    && version
                        .chars()
                        .all(|character| character.is_ascii_digit() || character == '.')
            })
        else {
            continue;
        };
        // A crate's version can differ from the one in its library's name.
        for registry in &registries {
            let Ok(crates) = fs::read_dir(registry) else {
                continue;
            };
            let mut found = crates
                .flatten()
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| name.starts_with("windows_x86_64_msvc-"))
                })
                .map(|entry| entry.path().join("lib"))
                .filter(|directory| directory.join(argument).is_file())
                .collect::<Vec<_>>();
            found.sort();
            for directory in found {
                if !directories.contains(&directory) {
                    directories.push(directory);
                }
            }
        }
    }
    directories
}

/// The arguments of a Microsoft linker run: the objects, the runtime
/// library, the output, the system libraries the runtime names, then each
/// package library search path and library. A release link drops
/// unreferenced code; a debug link keeps it, writes a program database, and
/// links the runtime's `aura_debug_render` in for the debugger.
#[cfg(any(windows, test))]
fn msvc_link_args(
    objects: &[PathBuf],
    staticlib: &Path,
    output_path: &Path,
    native_link_args: &[String],
    foreign: &aura_compiler::ForeignLinkPlan,
    debug: bool,
) -> std::result::Result<Vec<std::ffi::OsString>, String> {
    let mut args: Vec<std::ffi::OsString> = vec![
        "/NOLOGO".into(),
        "/SUBSYSTEM:CONSOLE".into(),
        // The main thread gets the 8 MiB stack it has on Linux and macOS.
        // The Windows default is 1 MiB.
        "/STACK:8388608".into(),
    ];
    args.extend(objects.iter().map(|object| object.clone().into_os_string()));
    args.push(staticlib.as_os_str().to_owned());
    let mut output = std::ffi::OsString::from("/OUT:");
    output.push(output_path);
    args.push(output);
    args.extend(native_link_args.iter().map(std::ffi::OsString::from));
    for path in &foreign.library_paths {
        let mut search = std::ffi::OsString::from("/LIBPATH:");
        search.push(path);
        args.push(search);
    }
    for name in &foreign.libraries {
        if !aura_compiler::is_valid_link_name(name) {
            return Err(format!(
                "cannot link native library `{}`: the name is not a plain library name",
                name.escape_default()
            ));
        }
        args.push(format!("{name}.lib").into());
    }
    if debug {
        args.extend(["/DEBUG".into(), "/INCLUDE:aura_debug_render".into()]);
    } else {
        args.extend(["/OPT:REF".into(), "/OPT:ICF".into()]);
    }
    Ok(args)
}

/// Runs `dsymutil` on a linked debug build, which writes `<output>.dSYM`
/// beside it for lldb to find.
fn collect_debug_symbols(output_path: &Path) -> std::result::Result<(), String> {
    let output = Command::new("dsymutil")
        .arg(output_path)
        .output()
        .map_err(|error| format!("failed to run dsymutil for the debug build: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "dsymutil failed for the debug build:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn user_binary_strip_command(path: &Path, prune_metadata: bool, os: &str) -> Command {
    let mut command = Command::new("strip");
    if prune_metadata && os == "linux" {
        // ELF keeps the dynamic symbol table separate.
        command.arg("--strip-all");
    } else if prune_metadata {
        // The dynamic linker needs undefined and dynamically referenced symbols.
        command.args(["-u", "-r"]);
    } else {
        // Package-authorized FFI may resolve process-global symbols.
        command.args(["-S", "-x"]);
    }
    command.arg(path);
    command
}

fn strip_user_binary(path: &Path, prune_metadata: bool) -> std::result::Result<(), String> {
    if native_keep_symbols()
        || !matches!(std::env::consts::OS, "macos" | "linux")
        || aura_compiler::hosted_target().is_some()
    {
        return Ok(());
    }
    let output = user_binary_strip_command(path, prune_metadata, std::env::consts::OS)
        .output()
        .map_err(|error| format!("failed to strip user binary: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "user binary stripping failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

fn native_keep_symbols() -> bool {
    std::env::var_os("AURA_NATIVE_KEEP_SYMBOLS").is_some_and(|value| value == "1")
}

/// The text a failed linker printed. The Microsoft linker reports its errors
/// on standard output, so that stream follows standard error.
fn linker_failure_text(stdout: &[u8], stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = String::from_utf8_lossy(stdout);
    [stderr.trim_end(), stdout.trim_end()]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The link arguments of a debug build: no section garbage collection, and
/// the runtime's `aura_debug_render`, which nothing in the program calls,
/// linked in for the debugger's formatter.
#[cfg_attr(windows, allow(dead_code))]
fn debug_binary_link_args(os: &str) -> &'static [&'static str] {
    match os {
        "macos" => &["-Wl,-u,_aura_debug_render"],
        _ => &["-Wl,-u,aura_debug_render"],
    }
}

/// The linker arguments for the native libraries a program's packages name
/// under `[ffi]`: each search path, optionally recorded as a run path so the
/// program finds a library there when it starts, then each library, then
/// each macOS framework. The names are checked again here, so nothing but
/// a library name follows `-l`.
#[cfg_attr(windows, allow(dead_code))]
fn foreign_link_args(
    plan: &aura_compiler::ForeignLinkPlan,
    os: &str,
    embed_rpath: bool,
) -> std::result::Result<Vec<std::ffi::OsString>, String> {
    let mut args = Vec::new();
    for path in &plan.library_paths {
        args.push("-L".into());
        args.push(path.clone().into_os_string());
        if embed_rpath {
            // A run path splits at `:` and expands `$ORIGIN`-style tokens,
            // so a directory that holds either cannot be recorded as one.
            let text = path.to_string_lossy();
            if text.contains(':') || text.contains('$') {
                return Err(format!(
                    "cannot record library path `{}` as a run path because it contains `:` or `$`; build with `--no-rpath` and set the library search path when the program runs",
                    text.escape_default()
                ));
            }
            // `-Xlinker` passes the path as its own argument, so a comma in it
            // cannot split a `-Wl,` option.
            for part in ["-Xlinker", "-rpath", "-Xlinker"] {
                args.push(part.into());
            }
            args.push(path.clone().into_os_string());
        }
    }
    for (kind, names) in [
        ("library", &plan.libraries),
        ("framework", &plan.frameworks),
    ] {
        for name in names {
            if !aura_compiler::is_valid_link_name(name) {
                return Err(format!(
                    "cannot link native {kind} `{}`: the name is not a plain {kind} name",
                    name.escape_default()
                ));
            }
            match kind {
                "library" => args.push(format!("-l{name}").into()),
                _ if os == "macos" => {
                    args.push("-framework".into());
                    args.push(name.into());
                }
                _ => {}
            }
        }
    }
    Ok(args)
}

#[cfg_attr(windows, allow(dead_code))]
fn user_binary_link_args(os: &str) -> &'static [&'static str] {
    match os {
        "macos" => &["-Wl,-dead_strip"],
        "linux" => &["-Wl,--gc-sections"],
        _ => &[],
    }
}

/// A musl program is linked without the driver's own C library and start
/// files: the ones in the musl support directory take their place. The
/// unwinder finds a frame's unwind table through the `.eh_frame_hdr`
/// program header, which a driver leaves out of a static link.
#[cfg_attr(windows, allow(dead_code))]
const MUSL_LINK_MODE: [&str; 5] = [
    "-static",
    "-no-pie",
    "-nostdlib",
    "-nostartfiles",
    "-Wl,--eh-frame-hdr",
];
#[cfg_attr(windows, allow(dead_code))]
const MUSL_START_OBJECTS: [&str; 3] = ["crt1.o", "crti.o", "crtbegin.o"];
#[cfg_attr(windows, allow(dead_code))]
const MUSL_END_OBJECTS: [&str; 2] = ["crtend.o", "crtn.o"];

/// The directory with the musl C library, its start files and
/// `libunwind.a` for a musl `target`: beside the runtime library of an
/// installed `aura`, or in the Rust toolchain of a source checkout.
#[cfg_attr(windows, allow(dead_code))]
fn musl_support_dir(target: aura_compiler::HostedTarget) -> Option<PathBuf> {
    if !target.is_musl() {
        return None;
    }
    let executable = std::env::current_exe().ok()?;
    let installed = executable.parent().and_then(Path::parent).map(|prefix| {
        prefix
            .join("lib")
            .join("aura")
            .join("targets")
            .join(target.name())
    });
    if let Some(installed) = installed.filter(|directory| directory.is_dir()) {
        return Some(installed);
    }
    let output = Command::new("rustc")
        .current_dir(repo_root())
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let sysroot = String::from_utf8(output.stdout).ok()?;
    Some(
        Path::new(sysroot.trim())
            .join("lib")
            .join("rustlib")
            .join(target.name())
            .join("lib")
            .join("self-contained"),
    )
}

/// The link arguments only a `--target` build takes. The linker strips
/// the program, since the build machine's `strip` may not read another
/// architecture.
#[cfg_attr(windows, allow(dead_code))]
fn target_link_args(
    target: Option<aura_compiler::HostedTarget>,
    debug: bool,
    keep_symbols: bool,
) -> Vec<&'static str> {
    let mut args = Vec::new();
    if target.is_none() {
        return args;
    }
    if !debug && !keep_symbols {
        args.push("-Wl,--strip-debug");
        args.push("-Wl,--discard-all");
    }
    args
}

fn temporary_direct_object_path(output_path: &Path, unit: usize) -> PathBuf {
    let file_name = output_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("aura-output");
    let unique = format!(
        "aura-direct-object-{}-{}-{}-{}.{}",
        file_name,
        std::process::id(),
        system_time_nanos(),
        unit,
        if cfg!(windows) { "obj" } else { "o" }
    );
    std::env::temp_dir().join(unique)
}

fn temporary_direct_staticlib_path(output_path: &Path) -> PathBuf {
    let file_name = output_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("aura-output");
    let unique = format!(
        "aura-direct-runtime-{}-{}-{}.{}",
        file_name,
        std::process::id(),
        system_time_nanos(),
        if cfg!(windows) { "lib" } else { "a" }
    );
    std::env::temp_dir().join(unique)
}

fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(root) = manifest_dir.parent().and_then(|path| path.parent()) {
        return root.to_path_buf();
    }
    manifest_dir
}

fn system_time_nanos() -> u128 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos(),
        Err(_) => 0,
    }
}

struct NativeRuntimeArtifacts {
    staticlib: PathBuf,
    native_link_args: Vec<String>,
}

fn ensure_native_runtime_artifacts() -> std::result::Result<NativeRuntimeArtifacts, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("failed to locate the running aura executable: {}", error))?;
    let target = aura_compiler::hosted_target();
    if let Some(installed) = resolve_installed_runtime_artifacts_from_executable(&executable)? {
        let Some(target) = target else {
            return Ok(installed);
        };
        return resolve_installed_target_runtime_artifacts(&executable, target);
    }

    let staticlib = build_native_runtime_staticlib()?
        .or_else(|| {
            let mut target_dir = native_runtime_target_dir();
            if let Some(target) = target {
                target_dir.push(target.name());
            }
            resolve_static_library_path_in_target_dir(target_dir, current_profile()).ok()
        })
        .ok_or_else(|| {
            format!(
                "failed to locate compiled Aura runtime library from Cargo artifact output or `{}`",
                repo_root()
                    .join("target")
                    .join(current_profile())
                    .join(static_library_file_name())
                    .display()
            )
        })?;
    if !staticlib.exists() {
        return Err(format!(
            "failed to locate compiled Aura runtime library `{}` after build",
            staticlib.display()
        ));
    }

    let native_link_args = query_native_runtime_link_args()?;

    Ok(NativeRuntimeArtifacts {
        staticlib,
        native_link_args,
    })
}

/// The runtime library an installed `aura` holds for `target`, in
/// `lib/aura/targets/<target>` beside the build machine's own.
fn resolve_installed_target_runtime_artifacts(
    executable: &Path,
    target: aura_compiler::HostedTarget,
) -> std::result::Result<NativeRuntimeArtifacts, String> {
    let runtime_dir = executable
        .parent()
        .and_then(Path::parent)
        .map(|prefix| {
            prefix
                .join("lib")
                .join("aura")
                .join("targets")
                .join(target.name())
        })
        .unwrap_or_default();
    let artifacts = resolve_runtime_artifacts_in(&runtime_dir)?.ok_or_else(|| {
        format!(
            "this Aura installation has no runtime library for `{}`: expected `{}`; install the target pack of this release (see `aura build --target` in the manual)",
            target.name(),
            runtime_dir.join(static_library_file_name()).display()
        )
    })?;
    // A target pack names the `aura` it was built with. A runtime library
    // of another build does not hold the functions this compiler calls.
    if let Ok(pack_version) = fs::read_to_string(runtime_dir.join("aura-version")) {
        let own_version = version_line();
        if pack_version.trim() != own_version {
            return Err(format!(
                "the installed target pack for `{}` is from `{}` and this is `{own_version}`: install the target pack of this release",
                target.name(),
                pack_version.trim()
            ));
        }
    }
    Ok(artifacts)
}

fn resolve_installed_runtime_artifacts_from_executable(
    executable: &Path,
) -> std::result::Result<Option<NativeRuntimeArtifacts>, String> {
    let Some(prefix) = executable.parent().and_then(Path::parent) else {
        return Ok(None);
    };
    resolve_runtime_artifacts_in(&prefix.join("lib").join("aura"))
}

/// The runtime library and its link manifest in `runtime_dir`, or `None`
/// when the directory holds neither.
fn resolve_runtime_artifacts_in(
    runtime_dir: &Path,
) -> std::result::Result<Option<NativeRuntimeArtifacts>, String> {
    let staticlib = runtime_dir.join(static_library_file_name());
    let manifest = runtime_dir.join("native-link-args.json");
    let staticlib_exists = staticlib.is_file();
    let manifest_exists = manifest.is_file();

    if !staticlib_exists && !manifest_exists {
        return Ok(None);
    }
    if !staticlib_exists || !manifest_exists {
        return Err(format!(
            "incomplete Aura runtime installation in `{}`: expected both `{}` and `{}`",
            runtime_dir.display(),
            staticlib.display(),
            manifest.display()
        ));
    }

    let manifest_bytes = fs::read(&manifest).map_err(|error| {
        format!(
            "failed to read Aura runtime link manifest `{}`: {}",
            manifest.display(),
            error
        )
    })?;
    let native_link_args =
        serde_json::from_slice::<Vec<String>>(&manifest_bytes).map_err(|error| {
            format!(
                "invalid Aura runtime link manifest `{}`: {}",
                manifest.display(),
                error
            )
        })?;
    let native_link_args = validate_native_link_args(native_link_args).map_err(|error| {
        format!(
            "invalid Aura runtime link manifest `{}`: {error}",
            manifest.display()
        )
    })?;

    Ok(Some(NativeRuntimeArtifacts {
        staticlib,
        native_link_args,
    }))
}

fn build_native_runtime_staticlib() -> std::result::Result<Option<PathBuf>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(repo_root());
    configure_native_runtime_cargo(
        &mut command,
        std::env::var_os("LLVM_PROFILE_FILE").is_some(),
    );
    command
        .arg("build")
        .arg("-q")
        .arg("-p")
        .arg("aura-runtime")
        .arg("--lib")
        .arg("--message-format=json-render-diagnostics");
    if current_profile() == "release" {
        command.arg("--release");
    }
    configure_runtime_cargo_target(&mut command);

    let output = command
        .output()
        .map_err(|error| format!("failed to build Aura runtime artifacts: {}", error))?;

    if !output.status.success() {
        return Err(format!(
            "failed to build Aura runtime artifacts:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    Ok(parse_static_library_artifact_path(&output.stdout))
}

fn query_native_runtime_link_args() -> std::result::Result<Vec<String>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(repo_root());
    configure_native_runtime_cargo(
        &mut command,
        std::env::var_os("LLVM_PROFILE_FILE").is_some(),
    );
    command
        .arg("rustc")
        .arg("-q")
        .arg("-p")
        .arg("aura-runtime")
        .arg("--lib");
    if current_profile() == "release" {
        command.arg("--release");
    }
    configure_runtime_cargo_target(&mut command);
    command.arg("--").arg("--print").arg("native-static-libs");

    let output = command
        .output()
        .map_err(|error| format!("failed to query Aura runtime link args: {}", error))?;
    if !output.status.success() {
        return Err(format!(
            "failed to query Aura runtime link args:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    parse_native_static_libs(&String::from_utf8_lossy(&output.stderr))
}

/// Points a Cargo build of the runtime at the `--target` machine. The C
/// sources among the runtime's dependencies of a glibc target are compiled
/// with the driver that links the program, unless the environment names
/// another. A musl target needs a musl C compiler, which Cargo's build
/// scripts find by their own rules.
fn configure_runtime_cargo_target(command: &mut Command) {
    let Some(target) = aura_compiler::hosted_target() else {
        return;
    };
    command.arg("--target").arg(target.name());
    let variable = format!("CC_{}", target.name().replace('-', "_"));
    if !target.is_musl() && std::env::var_os(&variable).is_none() {
        if let Ok(driver) = target_link_driver(target) {
            command.env(variable, driver);
        }
    }
}

/// The C compiler driver that links programs for `target`:
/// `AURA_TARGET_CC` when set, or else `CC` or `cc` for the build
/// machine's architecture and `<arch>-linux-gnu-gcc` for another. A musl
/// program links against the C library the runtime ships, so the driver
/// of a glibc toolchain serves it too.
fn target_link_driver(
    target: aura_compiler::HostedTarget,
) -> std::result::Result<std::ffi::OsString, String> {
    find_target_link_driver(
        target,
        std::env::var_os("AURA_TARGET_CC"),
        std::env::var_os("CC"),
        std::env::var_os("PATH"),
        std::env::consts::ARCH,
    )
}

fn find_target_link_driver(
    target: aura_compiler::HostedTarget,
    named: Option<std::ffi::OsString>,
    host_cc: Option<std::ffi::OsString>,
    path: Option<std::ffi::OsString>,
    host_arch: &str,
) -> std::result::Result<std::ffi::OsString, String> {
    if let Some(named) = named.filter(|named| !named.is_empty()) {
        return Ok(named);
    }
    if target.arch() == host_arch {
        return Ok(host_cc.unwrap_or_else(|| "cc".into()));
    }
    let name = format!("{}-linux-gnu-gcc", target.arch());
    let found = path.as_deref().is_some_and(|path| {
        std::env::split_paths(path).any(|directory| directory.join(&name).is_file())
    });
    if found {
        return Ok(name.into());
    }
    Err(format!(
        "cannot find a C compiler for `{}`: install `{name}` or name one in `AURA_TARGET_CC`",
        target.name()
    ))
}

fn configure_native_runtime_cargo(command: &mut Command, coverage_active: bool) {
    // Cargo's inherited terminal-color setting affects even captured output.
    // Link arguments are machine-readable inputs, so every runtime Cargo
    // subprocess must produce deterministic, uncolored output.
    command.env("CARGO_TERM_COLOR", "never");

    if !coverage_active {
        return;
    }

    for variable in [
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_LLVM_COV",
        "CARGO_LLVM_COV_BUILD_DIR",
        "CARGO_LLVM_COV_SHOW_ENV",
        "CARGO_LLVM_COV_TARGET_DIR",
        "LLVM_PROFILE_FILE",
        "RUSTC_WRAPPER",
        "RUSTDOCFLAGS",
        "RUSTFLAGS",
        "__CARGO_LLVM_COV_RUSTC_WRAPPER",
        "__CARGO_LLVM_COV_RUSTC_WRAPPER_CRATE_NAMES",
        "__CARGO_LLVM_COV_RUSTC_WRAPPER_RUSTFLAGS",
    ] {
        command.env_remove(variable);
    }
    command.env(
        "CARGO_TARGET_DIR",
        repo_root().join("target/native-runtime-uninstrumented"),
    );
}

fn parse_static_library_artifact_path(stdout: &[u8]) -> Option<PathBuf> {
    let stdout = std::str::from_utf8(stdout).ok()?;
    let mut candidate = None;
    for line in stdout.lines() {
        let Ok(message) = serde_json::from_str::<JsonValue>(line) else {
            continue;
        };
        if message.get("reason").and_then(|value| value.as_str()) != Some("compiler-artifact") {
            continue;
        }
        let Some(target) = message.get("target") else {
            continue;
        };
        if target.get("name").and_then(|value| value.as_str()) != Some("aura_runtime") {
            continue;
        }
        let Some(filenames) = message.get("filenames").and_then(|value| value.as_array()) else {
            continue;
        };
        for filename in filenames {
            let Some(path) = filename.as_str() else {
                continue;
            };
            let path = PathBuf::from(path);
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if name.starts_with(RUNTIME_ARCHIVE_STEM) && name.ends_with(RUNTIME_ARCHIVE_SUFFIX) {
                candidate = Some(path);
            }
        }
    }
    candidate
}

fn current_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

/// How the host names the runtime's static library: `libaura_runtime.a`,
/// or `aura_runtime.lib` on Windows. Cargo puts a hash between the two
/// parts for the copy under `deps`.
const RUNTIME_ARCHIVE_STEM: &str = if cfg!(windows) {
    "aura_runtime"
} else {
    "libaura_runtime"
};
const RUNTIME_ARCHIVE_SUFFIX: &str = if cfg!(windows) { ".lib" } else { ".a" };

fn static_library_file_name() -> &'static str {
    if cfg!(windows) {
        "aura_runtime.lib"
    } else {
        "libaura_runtime.a"
    }
}

#[cfg(test)]
fn resolve_static_library_path(
    root: PathBuf,
    profile: &str,
) -> std::result::Result<PathBuf, String> {
    resolve_static_library_path_in_target_dir(root.join("target"), profile)
}

fn native_runtime_target_dir() -> PathBuf {
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        return repo_root().join("target/native-runtime-uninstrumented");
    }
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if Path::new(&target).is_absolute() => PathBuf::from(target),
        Some(target) => repo_root().join(target),
        None => repo_root().join("target"),
    }
}

fn resolve_static_library_path_in_target_dir(
    target_dir: PathBuf,
    profile: &str,
) -> std::result::Result<PathBuf, String> {
    let primary = target_dir.join(profile).join(static_library_file_name());
    if primary.exists() {
        return Ok(primary);
    }

    let deps_dir = target_dir.join(profile).join("deps");
    let mut candidates = fs::read_dir(&deps_dir)
        .map_err(|error| {
            format!(
                "failed to inspect Aura runtime library directory `{}`: {}",
                deps_dir.display(),
                error
            )
        })?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(|name| {
                    name.strip_prefix(RUNTIME_ARCHIVE_STEM)
                        .is_some_and(|rest| rest.starts_with('-'))
                        && name.ends_with(RUNTIME_ARCHIVE_SUFFIX)
                })
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    if candidates.len() == 1 {
        if let Some(candidate) = candidates.pop() {
            return Ok(candidate);
        }
    }
    if !candidates.is_empty() {
        candidates.sort();
        return Err(format!(
            "found multiple hashed Aura runtime archives in `{}` but no canonical `{}`: {}; rebuild the workspace so the current static runtime path is unambiguous",
            deps_dir.display(),
            primary.display(),
            candidates
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    Err(format!(
        "failed to locate compiled Aura runtime library `{}` or a matching archive in `{}`",
        primary.display(),
        deps_dir.display()
    ))
}

fn strip_ansi_escape_sequences(output: &str) -> String {
    let bytes = output.as_bytes();
    let mut clean = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != 0x1b {
            clean.push(bytes[cursor]);
            cursor += 1;
            continue;
        }

        let escape_start = cursor;
        cursor += 1;
        let Some(introducer) = bytes.get(cursor).copied() else {
            clean.push(0x1b);
            break;
        };
        cursor += 1;
        let sequence_end = match introducer {
            // CSI grammar: parameter bytes, then intermediate bytes, then one
            // final byte. Anything else is malformed and must survive for
            // control-character validation.
            b'[' => {
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| (0x30..=0x3f).contains(byte))
                {
                    cursor += 1;
                }
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| (0x20..=0x2f).contains(byte))
                {
                    cursor += 1;
                }
                bytes
                    .get(cursor)
                    .filter(|&&byte| (0x40..=0x7e).contains(&byte))
                    .map(|_| cursor + 1)
            }
            // OSC can end with BEL or ST. The other ANSI string controls end
            // with ST. Embedded controls or a non-terminating ESC make the
            // sequence malformed rather than content to discard.
            b']' | b'P' | b'X' | b'^' | b'_' => {
                let allow_bel = introducer == b']';
                let payload_start = cursor;
                let mut end = None;
                while cursor < bytes.len() {
                    if bytes[cursor] == 0x1b {
                        if bytes.get(cursor + 1) == Some(&b'\\') {
                            let valid_payload = output
                                .get(payload_start..cursor)
                                .is_some_and(|payload| !payload.chars().any(char::is_control));
                            if valid_payload {
                                end = Some(cursor + 2);
                            }
                        }
                        break;
                    }
                    if bytes[cursor] == 0x07 {
                        if allow_bel {
                            let valid_payload = output
                                .get(payload_start..cursor)
                                .is_some_and(|payload| !payload.chars().any(char::is_control));
                            if valid_payload {
                                end = Some(cursor + 1);
                            }
                        }
                        break;
                    }
                    cursor += 1;
                }
                end
            }
            // A general ANSI escape may contain zero or more intermediate
            // bytes followed by one final byte.
            0x20..=0x2f => {
                while bytes
                    .get(cursor)
                    .is_some_and(|byte| (0x20..=0x2f).contains(byte))
                {
                    cursor += 1;
                }
                bytes
                    .get(cursor)
                    .filter(|&&byte| (0x30..=0x7e).contains(&byte))
                    .map(|_| cursor + 1)
            }
            0x30..=0x7e => Some(cursor),
            _ => None,
        };
        if let Some(sequence_end) = sequence_end {
            cursor = sequence_end;
        } else {
            // Preserve the ESC and rescan the rest as ordinary text. That
            // guarantees malformed input reaches link-argument validation.
            clean.push(bytes[escape_start]);
            cursor = escape_start + 1;
        }
    }
    String::from_utf8(clean).expect("removing ASCII escape sequences preserves UTF-8")
}

fn validate_native_link_args(
    native_link_args: Vec<String>,
) -> std::result::Result<Vec<String>, String> {
    if let Some(argument) = native_link_args
        .iter()
        .find(|argument| argument.chars().any(char::is_control))
    {
        return Err(format!(
            "Aura runtime link argument {argument:?} contains a control character"
        ));
    }
    Ok(native_link_args)
}

fn parse_native_static_libs(output: &str) -> std::result::Result<Vec<String>, String> {
    let output = strip_ansi_escape_sequences(output);
    let native_link_args = output
        .lines()
        .rev()
        .find_map(|line| line.split_once("native-static-libs:"))
        .map(|(_, libs)| {
            libs.split_whitespace()
                .map(|item| item.to_string())
                .collect()
        })
        .unwrap_or_default();
    validate_native_link_args(native_link_args)
}

fn write_stdout(text: &str) {
    let mut stdout = io::stdout().lock();
    if let Err(error) = stdout
        .write_all(text.as_bytes())
        .and_then(|_| stdout.flush())
    {
        if error.kind() == io::ErrorKind::BrokenPipe {
            process::exit(0);
        }
        eprintln!("failed to write to stdout: {}", error);
        process::exit(1);
    }
}

fn usage_text() -> &'static str {
    "usage: aura <check|run> [--max-errors N] [--deny-warnings] [--offline] [--cfg name[=value]] [--format human|json] <file.au>\n\
       or: aura <ast|ast-json|mir|analyze> <file.au>\n\
       or: aura <check|run|ast|ast-json|mir|analyze> --stdin <virtual-path>\n\
       or: aura run [--cfg name[=value]] [--backend mir|direct|auto] [--target-cpu <name>] [--offline] <file.au> [-- <program-args>...]\n\
       or: aura run --sandbox [--memory <size>] [--cpu <time>] [--wall <time>] [--read <path>]... [--write <path>]... [--net <host:port>]... [--env <name>]... [--allow-partial] [--package-grants] [--allow-ffi] <file.au> [-- <program-args>...]\n\
       or: aura build -o <output> [--max-errors N] [--deny-warnings] [--cfg name[=value]] [--backend auto|direct] [--dev | --debug] [--no-rpath] [--keep-proved-checks | --remove-proved-checks] [--target <name>] [--target-cpu <name>] [--offline] [--format human|json] <file.au>\n\
       or: aura build -o <output> [--max-errors N] [--deny-warnings] [--cfg name[=value]] [--backend auto|direct] [--dev | --debug] [--no-rpath] [--keep-proved-checks | --remove-proved-checks] [--target <name>] [--target-cpu <name>] [--offline] [--format human|json] --stdin <virtual-path>\n\
       or: aura build -o <output> --lib [--name <c-name>] [--header <file.h>] [--cfg name[=value]] [--keep-proved-checks | --remove-proved-checks] [--offline] [--format human|json] <file.au>\n\
       or: aura build -o <output> [--max-errors N] [--deny-warnings] [--cfg name[=value]] --freestanding [--target <name>] [--kernel] [--keep-proved-checks | --remove-proved-checks] [--format human|json] <file.au>\n\
       or: aura check [--fix] [--all-targets | --freestanding [--target <name>] [--kernel]] [--format human|json] <file.au>\n\
       or: aura complete --line <n> --character <n> [--trigger .] <file.au>\n\
       or: aura complete --line <n> --character <n> [--trigger .] --stdin <virtual-path>\n\
       or: aura <signature-help|references|prepare-rename|rename> --line <n> --character <n> [--new-name <name>] [--include-declaration] [--stdin] <path>\n\
       or: aura lsp\n\
       or: aura new <project-path>\n\
       or: aura fmt [--check] [path ...]\n\
       or: aura fmt --stdin [--check]\n\
       or: aura lint [--format human|json] [--fix] [--allow <rule>] [--warn <rule>] [--deny <rule>] [--rules] [path ...]\n\
       or: aura repl [--load <file.au>]\n\
       or: aura doc [--out <dir>] [--json] [path ...]\n\
       or: aura doc --html <dir> [path ...]\n\
       or: aura test [--cfg name[=value]] [-k <substring>] [--format json] [--timeout-ms <n>] [--verify] [--coverage [--coverage-lcov <path>] [--coverage-html <dir>]] [path ...]\n\
       or: aura bench [--cfg name[=value]] [-k <substring>] [--json] [--save <name>] [--compare <name>] [--fail-threshold <percent>] [path ...]\n\
       or: aura verify [--freestanding [--target <name>] [--kernel]] [--solver <path>] [--timeout <ms>] [--function <name>] [--deny not-modeled|undecided|all] [--report] [--cross-check] [--cross-solver <path>] [--stability] [--engine on|off|check] [--strict | --no-lints] [--no-cache] [--format human|json] [--std <module|all>] [path ...]\n\
       or: aura spec [--strict | --no-lints] [--solver <path>] [--format human|json] [path ...]\n\
       or: aura deps update [--offline] [package]\n\
       or: aura upgrade\n\
       or: aura help\n\
       or: aura version"
}

fn print_usage_and_exit(exit_code: i32) -> ! {
    if exit_code == 0 {
        write_stdout(&format!("{}\n", usage_text()));
    } else {
        eprintln!("{}", usage_text());
    }
    process::exit(exit_code);
}

/// `aura <command> --help` prints the usage lines for that command, or the
/// whole usage when the command is unknown.
fn print_command_usage_and_exit(command: &str) -> ! {
    let lines = usage_text()
        .lines()
        .map(|line| {
            line.trim_start()
                .trim_start_matches("usage:")
                .trim_start_matches("or:")
                .trim()
        })
        .filter(|line| {
            line.strip_prefix("aura ").is_some_and(|rest| {
                let word = rest.split_whitespace().next().unwrap_or("");
                word == command
                    || (word.starts_with('<')
                        && word
                            .trim_matches(|c| c == '<' || c == '>')
                            .split('|')
                            .any(|name| name == command))
            })
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        print_usage_and_exit(0);
    }
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        text.push_str(if index == 0 { "usage: " } else { "   or: " });
        text.push_str(line);
        text.push('\n');
    }
    write_stdout(&text);
    process::exit(0);
}

/// What `aura --version` prints, without the line end.
fn version_line() -> String {
    format!(
        "aura {}-{} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("AURA_BUILD_CHANNEL"),
        env!("AURA_BUILD_COMMIT")
    )
}

fn print_version_and_exit() -> ! {
    write_stdout(&format!("{}\n", version_line()));
    process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::msvc_link_args;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[cfg(any(target_os = "macos", windows))]
    use super::native_launch_error_invalidates_cache;
    #[cfg(unix)]
    use super::{
        acquire_native_build_lock_at, create_private_directory,
        create_verified_native_launch_lease, spawn_native_binary_with_diagnostic_mode,
        spawn_verified_native_binary_with_lease, wait_for_native_binary, NativeExecutionOutcome,
    };
    use super::{
        cleanup_stale_native_cache_artifacts_at, cleanup_stale_verified_native_directories,
        configure_native_runtime_cargo, create_private_cache_directory_all, is_sha256_hex,
        lsp_response_for_line, native_cache_key, native_cache_key_for_semantic_schema,
        native_execution_failure, native_runtime_identity_material, parse_native_static_libs,
        parse_run_backend, parse_static_library_artifact_path, query_native_runtime_link_args,
        remove_native_cache_entry_if_unchanged,
        resolve_installed_runtime_artifacts_from_executable, resolve_static_library_path,
        runtime_archive_digest, runtime_archive_memo_stamp, select_run_outcome,
        verified_native_execution_failure, NativeExecutionError, NativeRunOutcome,
        NativeRuntimeIdentity, RunBackend, VerifiedNativeLaunchError, NATIVE_CACHE_ENTRY_ID,
    };

    fn unique_temp_dir(name: &str) -> PathBuf {
        let unique = format!(
            "aura-aura-tests-{}-{}-{}",
            name,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time should be after unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("temp dir should exist");
        path
    }

    #[test]
    fn user_binary_link_flags_collect_unused_sections_on_supported_hosts() {
        assert_eq!(super::user_binary_link_args("macos"), &["-Wl,-dead_strip"]);
        assert_eq!(
            super::user_binary_link_args("linux"),
            &["-Wl,--gc-sections"]
        );
        assert!(super::user_binary_link_args("windows").is_empty());
        assert_eq!(
            super::debug_binary_link_args("macos"),
            &["-Wl,-u,_aura_debug_render"]
        );
        assert_eq!(
            super::debug_binary_link_args("linux"),
            &["-Wl,-u,aura_debug_render"]
        );
    }

    #[test]
    fn linux_release_strip_discards_static_symbols_only_for_plain_programs() {
        let mut mir = aura_compiler::lower_source_to_mir("def main() -> None:\n    pass\n")
            .expect("plain Aura program");
        assert!(super::native_link_size::prune_metadata(
            "linux", &mir, false
        ));
        assert!(!super::native_link_size::prune_metadata(
            "linux", &mir, true
        ));
        mir.foreign_link.libraries.push("example".into());
        assert!(!super::native_link_size::prune_metadata(
            "linux", &mir, false
        ));
        let command =
            super::user_binary_strip_command(std::path::Path::new("program"), true, "linux");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["--strip-all", "program"]
        );
    }

    #[test]
    fn macos_release_link_flags_discard_unused_dylibs() {
        let mut mir = aura_compiler::lower_source_to_mir("def main() -> None:\n    pass\n")
            .expect("plain Aura program");
        assert!(super::native_link_size::prune_metadata(
            "macos", &mir, false
        ));
        assert!(!super::native_link_size::prune_metadata(
            "macos", &mir, true
        ));
        assert!(!super::native_link_size::prune_metadata(
            "windows", &mir, false
        ));
        mir.foreign_link.frameworks.push("Security".into());
        assert!(!super::native_link_size::prune_metadata(
            "macos", &mir, false
        ));
    }

    #[test]
    fn macos_release_link_flags_keep_dylibs_for_extern_calls() {
        let root = unique_temp_dir("macos-extern-call");
        fs::write(
            root.join("Aura.toml"),
            "[package]\nname = \"ffi_call\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
        )
        .unwrap();
        let source = root.join("src");
        fs::create_dir(&source).unwrap();
        let entry = source.join("main.au");
        fs::write(
            &entry,
            "extern \"C\" def getpid() -> int32\n\ndef main() -> None:\n    print(getpid())\n",
        )
        .unwrap();
        let mir = aura_compiler::lower_path_to_mir(&entry);
        fs::remove_dir_all(root).unwrap();
        let mir = mir.expect("authorized extern call");
        assert!(mir.foreign_link.is_blank());
        assert!(!super::native_link_size::prune_metadata(
            "macos", &mir, false
        ));
    }

    #[test]
    fn user_binary_strip_command_keeps_global_symbols_for_ffi() {
        let command =
            super::user_binary_strip_command(std::path::Path::new("program"), false, "linux");
        assert_eq!(command.get_program(), "strip");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["-S", "-x", "program"]
        );
    }

    #[test]
    fn macos_release_strip_keeps_symbols_used_by_the_dynamic_linker() {
        let command =
            super::user_binary_strip_command(std::path::Path::new("program"), true, "macos");
        assert_eq!(command.get_program(), "strip");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["-u", "-r", "program"]
        );
    }

    #[test]
    fn stripped_direct_binaries_keep_source_frames_without_source_files() {
        let root = unique_temp_dir("stripped-runtime-frames");
        let source =
            "def fail():\n    assert false, \"kept diagnostic\"\n\ndef main():\n    fail()\n";
        let source_path = root.join("removed.au");
        let mir = aura_compiler::lower_source_to_mir(source).unwrap();
        let binary = root.join("direct");
        super::build_direct_native_binary(
            source_path.to_str().unwrap(),
            source,
            &mir,
            &binary,
            None,
        )
        .unwrap();
        assert!(!source_path.exists());
        let output = Command::new(&binary)
            .current_dir(&root)
            .env("CARGO", root.join("no-cargo"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("AU4001"), "{stderr}");
        assert!(stderr.contains("kept diagnostic"), "{stderr}");
        assert!(stderr.contains("fail"), "{stderr}");
        assert!(stderr.contains("main"), "{stderr}");
        assert!(stderr.contains("removed.au"), "{stderr}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolve_static_library_path_prefers_primary_staticlib() {
        let root = unique_temp_dir("primary-staticlib");
        let target = root.join("target").join("debug");
        let deps = target.join("deps");
        fs::create_dir_all(&deps).expect("deps dir should exist");
        let primary = target.join(super::static_library_file_name());
        fs::write(&primary, b"primary").expect("primary staticlib should write");
        fs::write(
            deps.join(hashed_runtime_archive("old")),
            b"stale hashed archive",
        )
        .expect("hashed archive should write");

        let resolved = resolve_static_library_path(root.clone(), "debug")
            .expect("should resolve runtime library");
        assert_eq!(resolved, primary);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn runtime_archive_digest_is_blake3() {
        // Changing the digest changes every native cache key, which needs a
        // new `NATIVE_CACHE_FORMAT`.
        assert_eq!(
            runtime_archive_digest(b"abc"),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
        assert!(is_sha256_hex(&runtime_archive_digest(b"")));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn runtime_archive_memo_stamp_detects_same_size_same_mtime_replacement() {
        let root = unique_temp_dir("runtime-memo-stamp");
        let archive = root.join("libaura_runtime.a");
        let replacement = root.join("replacement.a");
        fs::write(&archive, b"archive-a").expect("first archive should write");
        let first_metadata = fs::metadata(&archive).expect("first metadata should exist");
        let first_modified = first_metadata
            .modified()
            .expect("first archive should have an mtime");
        let first_stamp = runtime_archive_memo_stamp(&archive, &first_metadata)
            .expect("archive metadata should have a reliable stamp");

        fs::write(&replacement, b"archive-b").expect("replacement archive should write");
        let replacement_file = fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .expect("replacement archive should reopen");
        replacement_file
            .set_times(fs::FileTimes::new().set_modified(first_modified))
            .expect("replacement mtime should be restorable");
        drop(replacement_file);
        fs::rename(&replacement, &archive).expect("replacement should install atomically");

        let second_metadata = fs::metadata(&archive).expect("replacement metadata should exist");
        assert_eq!(second_metadata.len(), first_metadata.len());
        assert_eq!(
            second_metadata.modified().expect("replacement mtime"),
            first_modified
        );
        let second_stamp = runtime_archive_memo_stamp(&archive, &second_metadata)
            .expect("replacement should have a reliable stamp");
        assert_ne!(
            second_stamp, first_stamp,
            "file identity or ctime must invalidate a same-size, same-mtime archive memo"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn native_build_lock_rejects_symlinks_and_shared_writable_files() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let root = unique_temp_dir("native-build-lock-safety");
        let target = root.join("target");
        let symlink_lock = root.join("symlink.lock");
        fs::write(&target, b"external").expect("symlink target should be writable");
        symlink(&target, &symlink_lock).expect("lock symlink should be creatable");
        let symlink_error = acquire_native_build_lock_at(&symlink_lock, None)
            .expect_err("a lock symlink must be rejected");
        assert!(
            symlink_error.contains("failed to open native build lock"),
            "{symlink_error}"
        );

        let writable_lock = root.join("writable.lock");
        fs::write(&writable_lock, []).expect("writable lock should be creatable");
        fs::set_permissions(&writable_lock, fs::Permissions::from_mode(0o666))
            .expect("writable lock permissions should be configurable");
        let writable_error = acquire_native_build_lock_at(&writable_lock, None)
            .expect_err("a shared-writable lock must be rejected");
        assert!(
            writable_error.contains("not group- or world-writable"),
            "{writable_error}"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_runtime_identity_preserves_archive_and_ordered_link_inputs() {
        let identity = |hash: &str, args: &[&str]| NativeRuntimeIdentity {
            archive_digest: hash.repeat(64),
            native_link_args: args.iter().map(|arg| (*arg).to_string()).collect(),
        };
        let base = native_runtime_identity_material(&identity("a", &["-lone", "-ltwo"]))
            .expect("runtime identity should serialize");

        for changed in [
            identity("b", &["-lone", "-ltwo"]),
            identity("a", &["-ltwo", "-lone"]),
            identity("a", &["-lone", "-ltwo", "-ltwo"]),
            identity("a", &["-lon", "e-ltwo"]),
        ] {
            assert_ne!(
                native_runtime_identity_material(&changed)
                    .expect("changed runtime identity should serialize"),
                base,
                "archive bytes, argument order, duplication, and boundaries must contribute independently"
            );
        }
    }

    #[test]
    fn native_cache_key_independently_tracks_the_semantic_interface_schema() {
        let mir = aura_compiler::lower_source_to_mir("def main() -> int32:\n    return 0\n")
            .expect("cache-key fixture should lower");
        let runtime_identity = NativeRuntimeIdentity {
            archive_digest: "a".repeat(64),
            native_link_args: vec!["-laura_runtime".to_string()],
        };

        let old_key = native_cache_key_for_semantic_schema(&mir, &runtime_identity, 1)
            .expect("old-schema key should serialize");
        let current_key = native_cache_key_for_semantic_schema(
            &mir,
            &runtime_identity,
            aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
        )
        .expect("current-schema key should serialize");
        let production_key =
            native_cache_key(&mir, &runtime_identity).expect("production key should serialize");

        assert_ne!(
            old_key, current_key,
            "identical MIR and runtime inputs must not reuse an artifact across semantic schemas"
        );
        assert_eq!(
            production_key, current_key,
            "every production native key must bind the compiler-owned semantic schema"
        );
    }

    #[test]
    fn lsp_service_rejects_a_client_from_another_semantic_schema() {
        let response = lsp_response_for_line(
            &serde_json::json!({
                "id": 7,
                "semantic_interface_version": 1,
                "method": "analyze",
                "path": "/virtual/main.au",
                "source": "def main():\n    pass\n"
            })
            .to_string(),
        );

        assert_eq!(response["id"], 7);
        assert_eq!(
            response["semantic_interface_version"],
            aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION
        );
        assert!(
            response["error"]
                .as_str()
                .is_some_and(|message| message.contains("semantic schema mismatch")),
            "mismatched clients must receive an explicit schema error: {response}"
        );
    }

    #[test]
    fn lsp_service_checks_against_open_dependency_overlays() {
        let root = unique_temp_dir("lsp-overlays");
        let library = root.join("library.au");
        fs::write(&library, "public def answer() -> int64:\n    return 42\n")
            .expect("library should be written");
        let main = root.join("main.au");
        let source = "from library import answer\n\ndef main():\n    print(answer() + 1)\n";
        fs::write(&main, source).expect("main should be written");
        let request = |overlays: serde_json::Value| {
            let mut request = serde_json::json!({
                "id": 9,
                "semantic_interface_version": aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION,
                "method": "analyze",
                "path": main.display().to_string(),
                "source": source
            });
            if !overlays.is_null() {
                request["overlays"] = overlays;
            }
            lsp_response_for_line(&request.to_string())
        };

        let saved = request(serde_json::Value::Null);
        assert_eq!(saved["result"]["diagnostics"], serde_json::json!([]));
        let unsaved = request(serde_json::json!([{
            "path": library.display().to_string(),
            "source": "public def answer() -> str:\n    return \"forty-two\"\n"
        }]));
        let diagnostics = unsaved["result"]["diagnostics"]
            .as_array()
            .expect("analysis diagnostics should be an array");
        assert_eq!(diagnostics.len(), 1, "{unsaved}");
        assert_eq!(
            request(serde_json::json!([]))["result"]["diagnostics"],
            serde_json::json!([])
        );

        for malformed in [
            serde_json::json!({ "path": "x" }),
            serde_json::json!([{ "path": "x" }]),
            serde_json::json!([{ "source": "x" }]),
        ] {
            assert!(
                request(malformed)["error"]
                    .as_str()
                    .is_some_and(|message| message.contains("overlays")),
                "malformed overlays must be rejected"
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn every_lsp_service_error_identifies_the_compiler_semantic_schema() {
        let malformed = lsp_response_for_line("not JSON");
        assert_eq!(
            malformed["semantic_interface_version"],
            aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION
        );
        assert!(malformed["error"].is_string());

        let missing_schema = lsp_response_for_line(
            &serde_json::json!({
                "id": 8,
                "method": "analyze",
                "path": "/virtual/main.au",
                "source": "def main():\n    pass\n"
            })
            .to_string(),
        );
        assert_eq!(
            missing_schema["semantic_interface_version"],
            aura_compiler::SEMANTIC_INTERFACE_SCHEMA_VERSION
        );
        assert!(missing_schema["error"]
            .as_str()
            .is_some_and(|message| message.contains("client reported `<missing>`")));
    }

    #[cfg(windows)]
    #[test]
    fn windows_executable_shape_errors_invalidate_native_cache_entries() {
        for raw_error in [191, 192, 193, 216] {
            assert!(
                native_launch_error_invalidates_cache(&io::Error::from_raw_os_error(raw_error)),
                "Windows executable-format error {raw_error} must rebuild the cache entry"
            );
        }
        // ERROR_ACCESS_DENIED says nothing about the file's shape.
        assert!(!native_launch_error_invalidates_cache(
            &io::Error::from_raw_os_error(5)
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_executable_shape_errors_invalidate_native_cache_entries() {
        for raw_error in [
            libc::ENOEXEC,
            libc::EBADEXEC,
            libc::EBADARCH,
            libc::EBADMACHO,
            libc::ESHLIBVERS,
        ] {
            assert!(
                native_launch_error_invalidates_cache(&io::Error::from_raw_os_error(raw_error)),
                "macOS executable-format error {raw_error} must rebuild the cache entry"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn stale_verified_launch_cleanup_never_removes_a_live_owner() {
        let root = unique_temp_dir("live-verified-launch");
        let launch = root.join(format!("aura-verified-native-{}-1", std::process::id()));
        fs::create_dir(&launch).expect("launch directory should exist");
        fs::File::open(&launch)
            .expect("launch directory should open")
            .set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH))
            .expect("launch directory should be backdated");

        cleanup_stale_verified_native_directories(&root);
        assert!(
            launch.is_dir(),
            "age must never override proof that a launch owner is still live"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn verified_launch_lease_survives_parent_handle_until_native_child_exits() {
        let root = unique_temp_dir("inherited-verified-launch-lease");
        let launch = root.join(format!("aura-verified-native-{}-1", libc::pid_t::MAX));
        create_private_directory(&launch).expect("launch directory should be private");
        let lease =
            create_verified_native_launch_lease(&launch).expect("launch lease should exist");
        let mut child = spawn_verified_native_binary_with_lease(
            PathBuf::from("/bin/sleep").as_path(),
            &["1".to_string()],
            &lease,
        )
        .expect("native child should start with the inherited lease");

        // Simulate the aura parent dying after spawn: only the exec'd child
        // retains the open-file-description lock.
        drop(lease);
        cleanup_stale_verified_native_directories(&root);
        assert!(
            launch.is_dir(),
            "cleanup must preserve a launch directory while its native child holds the lease"
        );

        let status = child.wait().expect("native child should remain waitable");
        assert!(status.success());
        cleanup_stale_verified_native_directories(&root);
        assert!(
            !launch.exists(),
            "the abandoned launch directory should be collected after the child releases its lease"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    fn hold_file_descriptors_above_posix_shell_redirection_limit() -> Vec<std::fs::File> {
        (0..16)
            .map(|_| {
                std::fs::File::open("/dev/null")
                    .expect("the high-descriptor regression needs /dev/null")
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn private_native_diagnostic_channel_distinguishes_status_from_a_trap() {
        let ordinary = spawn_native_binary_with_diagnostic_mode(
            PathBuf::from("/bin/sh").as_path(),
            &["-c".to_string(), "exit 1".to_string()],
            true,
        )
        .expect("ordinary nonzero native child should start");
        assert!(matches!(
            wait_for_native_binary(ordinary).expect("ordinary status should collect"),
            NativeExecutionOutcome::Exited(1)
        ));

        let _high_descriptor_guard = hold_file_descriptors_above_posix_shell_redirection_limit();
        let record = r#"{"code":"AU4001","severity":"error","message":"native trap","primary_span":null,"secondary_spans":[],"notes":[],"help":[],"edits":[],"call_frames":[],"task_ancestry":[]}"#;
        let script = format!(
            "printf '\\001' > \"/dev/fd/${}\"; \
             printf '%s' \"$1\" > \"/dev/fd/${}\"; exit 1",
            aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
            aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV,
        );
        let trapped = spawn_native_binary_with_diagnostic_mode(
            PathBuf::from("/bin/sh").as_path(),
            &[
                "-c".to_string(),
                script,
                "aura-channel-test".to_string(),
                record.to_string(),
            ],
            true,
        )
        .expect("diagnostic-writing native child should start");
        match wait_for_native_binary(trapped).expect("valid trap record should collect") {
            NativeExecutionOutcome::Trapped(diagnostic) => {
                assert_eq!(diagnostic.code, "AU4001");
                assert_eq!(diagnostic.message, "native trap");
            }
            NativeExecutionOutcome::Stopped(error) => panic!("no sandbox ran: {error:?}"),
            NativeExecutionOutcome::Exited(code) => {
                panic!("a valid record must not be mistaken for ordinary status {code}")
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_native_diagnostic_channel_rejects_malformed_multiple_and_oversized_records() {
        let _high_descriptor_guard = hold_file_descriptors_above_posix_shell_redirection_limit();
        let malformed_cases = [
            ("malformed", "not-json".to_string()),
            (
                "multiple",
                concat!(
                    r#"{"code":"AU4001","severity":"error","message":"first","primary_span":null,"secondary_spans":[],"notes":[],"help":[],"edits":[],"call_frames":[],"task_ancestry":[]}"#,
                    r#"{"code":"AU4001","severity":"error","message":"second","primary_span":null,"secondary_spans":[],"notes":[],"help":[],"edits":[],"call_frames":[],"task_ancestry":[]}"#
                )
                .to_string(),
            ),
        ];
        for (label, record) in malformed_cases {
            let script = format!(
                "printf '\\001' > \"/dev/fd/${}\"; \
                 printf '%s' \"$1\" > \"/dev/fd/${}\"; exit 1",
                aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
                aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV,
            );
            let spawned = spawn_native_binary_with_diagnostic_mode(
                PathBuf::from("/bin/sh").as_path(),
                &[
                    "-c".to_string(),
                    script,
                    "aura-channel-test".to_string(),
                    record,
                ],
                true,
            )
            .unwrap_or_else(|error| panic!("{label} native child should start: {error}"));
            let error = wait_for_native_binary(spawned)
                .err()
                .unwrap_or_else(|| panic!("{label} record must be rejected"));
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{label}");
        }

        let script = format!(
            "printf '\\001' > \"/dev/fd/${}\"; \
             dd if=/dev/zero bs={} count=1 of=\"/dev/fd/${}\" 2>/dev/null; exit 1",
            aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
            aura_compiler::MAX_INTERNAL_DIAGNOSTIC_BYTES + 1,
            aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV,
        );
        let spawned = spawn_native_binary_with_diagnostic_mode(
            PathBuf::from("/bin/sh").as_path(),
            &["-c".to_string(), script],
            true,
        )
        .expect("oversized-record native child should start");
        let error = wait_for_native_binary(spawned)
            .expect_err("oversized record must be rejected before JSON decoding");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(
            error.to_string().contains("exceeded"),
            "oversized-record error should identify the bound: {error}"
        );

        for (label, script) in [
            (
                "missing data after trap intent",
                format!(
                    "printf '\\001' > \"/dev/fd/${}\"; exit 1",
                    aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV
                ),
            ),
            (
                "data without trap intent",
                format!(
                    "printf '%s' \"$1\" > \"/dev/fd/${}\"; exit 1",
                    aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV
                ),
            ),
        ] {
            let spawned = spawn_native_binary_with_diagnostic_mode(
                PathBuf::from("/bin/sh").as_path(),
                &[
                    "-c".to_string(),
                    script,
                    "aura-channel-test".to_string(),
                    r#"{"code":"AU4001","severity":"error","message":"trap","primary_span":null,"secondary_spans":[],"notes":[],"help":[],"edits":[],"call_frames":[],"task_ancestry":[]}"#.to_string(),
                ],
                true,
            )
            .unwrap_or_else(|error| panic!("{label} child should start: {error}"));
            let error = wait_for_native_binary(spawned)
                .err()
                .unwrap_or_else(|| panic!("{label} must be rejected"));
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{label}");
            assert!(matches!(
                native_execution_failure(
                    RunBackend::Auto,
                    NativeExecutionError {
                        message: error.to_string(),
                        post_launch: true,
                    },
                ),
                NativeRunOutcome::Failed(_)
            ));
        }

        let record = r#"{"code":"AU4001","severity":"error","message":"trap","primary_span":null,"secondary_spans":[],"notes":[],"help":[],"edits":[],"call_frames":[],"task_ancestry":[]}"#;
        for (label, marker, exit_status) in [
            ("record with successful exit", "\\001", 0),
            ("invalid trap marker", "X", 1),
            ("multiple trap markers", "\\001\\001", 1),
        ] {
            let script = format!(
                "printf '{marker}' > \"/dev/fd/${}\"; \
                 printf '%s' \"$1\" > \"/dev/fd/${}\"; exit {exit_status}",
                aura_compiler::INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
                aura_compiler::INTERNAL_DIAGNOSTIC_FD_ENV,
            );
            let spawned = spawn_native_binary_with_diagnostic_mode(
                PathBuf::from("/bin/sh").as_path(),
                &[
                    "-c".to_string(),
                    script,
                    "aura-channel-test".to_string(),
                    record.to_string(),
                ],
                true,
            )
            .unwrap_or_else(|error| panic!("{label} child should start: {error}"));
            let error = wait_for_native_binary(spawned)
                .err()
                .unwrap_or_else(|| panic!("{label} must be rejected"));
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{label}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn native_signal_termination_is_a_hard_post_launch_failure() {
        let spawned = spawn_native_binary_with_diagnostic_mode(
            PathBuf::from("/bin/sh").as_path(),
            &["-c".to_string(), "kill -TERM $$".to_string()],
            true,
        )
        .expect("signal-terminating native child should start");
        let error =
            wait_for_native_binary(spawned).expect_err("a signal exit is not an Aura status");
        assert!(error.to_string().contains("host signal"));
        assert!(matches!(
            native_execution_failure(
                RunBackend::Auto,
                NativeExecutionError {
                    message: error.to_string(),
                    post_launch: true,
                },
            ),
            NativeRunOutcome::Failed(_)
        ));
    }

    #[test]
    fn cache_invalidation_does_not_delete_a_replacement_entry() {
        let root = unique_temp_dir("conditional-cache-invalidation");
        let entry = root.join("programs").join("a".repeat(64));
        fs::create_dir_all(&entry).expect("replacement entry should exist");
        let key = "a".repeat(64);
        let old_id = format!("{}:{}", key, "b".repeat(64));
        let replacement_id = format!("{}:{}", key, "c".repeat(64));
        fs::write(
            entry.join(NATIVE_CACHE_ENTRY_ID),
            format!("{replacement_id}\n"),
        )
        .expect("replacement identity should write");

        remove_native_cache_entry_if_unchanged(&entry, Some(&old_id));
        assert!(
            entry.is_dir(),
            "an invalidator holding the old identity must restore the replacement"
        );
        assert_eq!(
            fs::read_to_string(entry.join(NATIVE_CACHE_ENTRY_ID))
                .expect("replacement identity should remain")
                .trim(),
            replacement_id
        );

        remove_native_cache_entry_if_unchanged(&entry, Some(&replacement_id));
        assert!(
            !entry.exists(),
            "an invalidator with the current identity should remove that exact entry"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_cache_cleanup_removes_only_old_dead_exact_transients() {
        const DAY_NANOS: u128 = 24 * 60 * 60 * 1_000_000_000;

        let root = unique_temp_dir("native-cache-transient-cleanup");
        let key = "a".repeat(64);
        let owner = 42;
        let old = 1;
        let now = DAY_NANOS * 2;
        let memo = root.join(format!(".runtime-identity-{owner}-{old}"));
        let publish = root.join(format!(".{key}-{owner}-{old}"));
        let discard = root.join(format!(".discard-{key}-{owner}-{old}"));
        let canonical = root.join(&key);
        let malformed = root.join(format!(".discard-not-a-key-{owner}-{old}"));
        let recent = root.join(format!(".runtime-identity-{owner}-{now}"));
        fs::write(&memo, b"partial memo").expect("memo stage should write");
        fs::create_dir(&publish).expect("publish stage should exist");
        fs::create_dir(&discard).expect("discard stage should exist");
        fs::create_dir(&canonical).expect("canonical entry should exist");
        fs::create_dir(&malformed).expect("malformed lookalike should exist");
        fs::write(&recent, b"recent memo").expect("recent memo stage should write");

        cleanup_stale_native_cache_artifacts_at(&root, now, |_| false);
        for transient in [&memo, &publish, &discard] {
            assert!(
                !transient.exists(),
                "old dead transient `{}` should be removed",
                transient.display()
            );
        }
        for preserved in [&canonical, &malformed, &recent] {
            assert!(
                preserved.exists(),
                "non-transient or recent path `{}` must be preserved",
                preserved.display()
            );
        }

        let live = root.join(format!(".{key}-{owner}-{old}"));
        fs::create_dir(&live).expect("live publish stage should exist");
        cleanup_stale_native_cache_artifacts_at(&root, now, |pid| pid == owner);
        assert!(
            live.is_dir(),
            "a positively live owner must override transient age"
        );

        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn native_cache_rejects_group_or_world_writable_roots() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let root = unique_temp_dir("native-cache-trust");
        let writable = root.join("writable");
        fs::create_dir(&writable).expect("cache root should be creatable");
        fs::set_permissions(&writable, fs::Permissions::from_mode(0o777))
            .expect("cache root permissions should be adjustable");
        let error = create_private_cache_directory_all(&writable)
            .expect_err("shared-writable cache roots must be rejected");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            fs::metadata(&writable)
                .expect("rejected root should remain")
                .permissions()
                .mode()
                & 0o777,
            0o777,
            "rejection must not chmod a caller-owned shared directory"
        );

        let real = root.join("real");
        let linked = root.join("linked");
        fs::create_dir(&real).expect("symlink target should exist");
        symlink(&real, &linked).expect("cache-root symlink should be creatable");
        create_private_cache_directory_all(&linked)
            .expect_err("a cache root symlink must not be trusted as a private directory");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn coverage_builds_isolate_uninstrumented_native_runtime_artifacts() {
        let mut command = Command::new("cargo");
        command.env("CARGO_TERM_COLOR", "always");
        command.env("LLVM_PROFILE_FILE", "coverage.profraw");
        command.env("RUSTC_WRAPPER", "cargo-llvm-cov");
        configure_native_runtime_cargo(&mut command, true);

        let environments = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().to_string(),
                    value.map(|value| value.to_string_lossy().to_string()),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(environments.get("LLVM_PROFILE_FILE"), Some(&None));
        assert_eq!(environments.get("RUSTC_WRAPPER"), Some(&None));
        assert_eq!(
            environments
                .get("CARGO_TERM_COLOR")
                .and_then(Option::as_ref)
                .map(String::as_str),
            Some("never")
        );
        assert!(environments
            .get("CARGO_TARGET_DIR")
            .and_then(Option::as_ref)
            .is_some_and(|path| path.ends_with("target/native-runtime-uninstrumented")));
    }

    #[cfg(unix)]
    #[test]
    fn native_link_arg_capture_overrides_inherited_always_color_and_strips_ansi() {
        const CHILD_MARKER: &str = "AURA_NATIVE_LINK_CAPTURE_CHILD";
        if std::env::var_os(CHILD_MARKER).is_some() {
            assert_eq!(
                query_native_runtime_link_args().expect("fake Cargo capture should succeed"),
                vec!["-lc", "-lm"]
            );
            return;
        }

        use std::os::unix::fs::PermissionsExt;

        let root = unique_temp_dir("native-link-color");
        let fake_cargo = root.join("cargo");
        fs::write(
            &fake_cargo,
            b"#!/bin/sh\n\
if [ \"${CARGO_TERM_COLOR:-}\" != never ]; then\n\
  echo \"capture inherited CARGO_TERM_COLOR=${CARGO_TERM_COLOR:-unset}\" >&2\n\
  exit 71\n\
fi\n\
printf 'native-static-libs: -lc\\033[0m -lm\\n' >&2\n",
        )
        .expect("fake Cargo should write");
        fs::set_permissions(&fake_cargo, fs::Permissions::from_mode(0o755))
            .expect("fake Cargo should be executable");

        let output = Command::new(std::env::current_exe().expect("test executable should resolve"))
            .arg("--exact")
            .arg("tests::native_link_arg_capture_overrides_inherited_always_color_and_strips_ansi")
            .arg("--nocapture")
            .env(CHILD_MARKER, "1")
            .env("CARGO", &fake_cargo)
            .env("CARGO_TERM_COLOR", "always")
            .output()
            .expect("capture regression child should run");
        assert!(
            output.status.success(),
            "capture regression child failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_link_arg_capture_rejects_remaining_control_characters_by_token() {
        for (output, rendered_token) in [
            ("native-static-libs: -lc\0-tainted", "\"-lc\\0-tainted\""),
            ("native-static-libs: -lm\x1b", "\"-lm\\u{1b}\""),
        ] {
            let error = parse_native_static_libs(output)
                .expect_err("non-ANSI control characters must never become linker inputs");
            assert!(error.contains(rendered_token), "{error}");
            assert!(error.contains("control character"), "{error}");
        }
    }

    #[test]
    fn native_link_arg_capture_rejects_malformed_ansi_sequences() {
        for (output, rendered_prefix, rendered_control) in [
            ("native-static-libs: -lc\x1b[\0m", "\"-lc", "\\0"),
            (
                "native-static-libs: -lm\x1b]title\x01\x07",
                "\"-lm",
                "\\u{1}",
            ),
        ] {
            let error = parse_native_static_libs(output)
                .expect_err("malformed ANSI must remain visible to link-arg validation");
            assert!(error.contains(rendered_prefix), "{error}");
            assert!(error.contains(rendered_control), "{error}");
            assert!(error.contains("control character"), "{error}");
        }
    }

    #[test]
    fn native_link_arg_capture_strips_complete_ansi_string_controls() {
        for introducer in ['P', 'X', '^', '_'] {
            let output = format!("native-static-libs: -lc\x1b{introducer}payload\x1b\\ -lm");
            assert_eq!(
                parse_native_static_libs(&output).expect("complete ANSI string should be stripped"),
                vec!["-lc", "-lm"],
                "introducer {introducer:?}"
            );
        }
        for terminator in ["\x07", "\x1b\\"] {
            let output = format!("native-static-libs: -lc\x1b]title{terminator} -lm");
            assert_eq!(
                parse_native_static_libs(&output).expect("complete OSC should be stripped"),
                vec!["-lc", "-lm"]
            );
        }
    }

    #[test]
    fn build_target_option_is_taken_from_the_arguments() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(
            super::take_build_target(args(&["--target", "x86_64-unknown-linux-musl", "app.au"])),
            Ok((
                Some("x86_64-unknown-linux-musl".to_string()),
                args(&["app.au"])
            ))
        );
        assert_eq!(
            super::take_build_target(args(&["app.au", "--target=aarch64-unknown-linux-gnu"])),
            Ok((
                Some("aarch64-unknown-linux-gnu".to_string()),
                args(&["app.au"])
            ))
        );
        assert_eq!(
            super::take_build_target(args(&["app.au"])),
            Ok((None, args(&["app.au"])))
        );
        assert_eq!(
            super::take_build_target(args(&["app.au", "--target"])),
            Err("`--target` needs a target name".to_string())
        );
    }

    #[test]
    fn build_targets_resolve_against_the_build_machine() {
        use aura_compiler::HostedTarget;
        let resolve = super::resolve_build_target;
        assert_eq!(
            resolve("x86_64-unknown-linux-musl", "linux", "x86_64"),
            Ok(Some(HostedTarget::X86_64LinuxMusl))
        );
        assert_eq!(
            resolve("aarch64-unknown-linux-gnu", "linux", "x86_64"),
            Ok(Some(HostedTarget::Aarch64LinuxGnu))
        );
        // The build machine's own target is an ordinary build.
        assert_eq!(
            resolve("x86_64-unknown-linux-gnu", "linux", "x86_64"),
            Ok(None)
        );
        assert_eq!(
            resolve("aarch64-unknown-linux-gnu", "linux", "aarch64"),
            Ok(None)
        );
        assert_eq!(
            resolve("x86_64-unknown-linux-gnu", "macos", "x86_64"),
            Err(
                "`--target x86_64-unknown-linux-gnu` builds a Linux program and needs a Linux host"
                    .to_string()
            )
        );
        assert_eq!(
            resolve("x86_64-unknown-none", "linux", "x86_64"),
            Err(
                "`x86_64-unknown-none` is a freestanding target; pass `--freestanding` to build for it"
                    .to_string()
            )
        );
        assert_eq!(
            resolve("sparc-sun-solaris", "linux", "x86_64"),
            Err("unknown target `sparc-sun-solaris`; the targets are \
                 `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, \
                 `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`"
                .to_string())
        );
    }

    #[test]
    fn target_link_driver_is_named_or_follows_the_architecture() {
        use aura_compiler::HostedTarget;
        let root = unique_temp_dir("target-link-driver");
        let tools = root.join("tools");
        fs::create_dir_all(&tools).expect("tool dir should exist");
        fs::write(tools.join("aarch64-linux-gnu-gcc"), b"driver").expect("driver should write");
        let path = std::env::join_paths([root.join("empty"), tools]).expect("paths should join");
        let find = super::find_target_link_driver;
        // The build machine's own architecture links with its C compiler.
        assert_eq!(
            find(HostedTarget::X86_64LinuxMusl, None, None, None, "x86_64"),
            Ok("cc".into())
        );
        assert_eq!(
            find(
                HostedTarget::X86_64LinuxMusl,
                None,
                Some("clang".into()),
                None,
                "x86_64"
            ),
            Ok("clang".into())
        );
        for target in [
            HostedTarget::Aarch64LinuxGnu,
            HostedTarget::Aarch64LinuxMusl,
        ] {
            assert_eq!(
                find(
                    target,
                    None,
                    Some("clang".into()),
                    Some(path.clone()),
                    "x86_64"
                ),
                Ok("aarch64-linux-gnu-gcc".into())
            );
        }
        assert_eq!(
            find(
                HostedTarget::Aarch64LinuxGnu,
                Some("/opt/cross/bin/cc".into()),
                None,
                None,
                "x86_64"
            ),
            Ok("/opt/cross/bin/cc".into())
        );
        assert_eq!(
            find(
                HostedTarget::X86_64LinuxGnu,
                Some("".into()),
                None,
                Some(path),
                "aarch64"
            ),
            Err(
                "cannot find a C compiler for `x86_64-unknown-linux-gnu`: install \
                 `x86_64-linux-gnu-gcc` or name one in `AURA_TARGET_CC`"
                    .to_string()
            )
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn target_builds_strip_in_the_linker() {
        use aura_compiler::HostedTarget;
        let args = super::target_link_args;
        assert!(args(None, false, false).is_empty());
        for target in [HostedTarget::X86_64LinuxMusl, HostedTarget::Aarch64LinuxGnu] {
            assert_eq!(
                args(Some(target), false, false),
                ["-Wl,--strip-debug", "-Wl,--discard-all"]
            );
            assert!(args(Some(target), true, false).is_empty());
            assert!(args(Some(target), false, true).is_empty());
        }
        assert_eq!(super::musl_support_dir(HostedTarget::Aarch64LinuxGnu), None);
    }

    #[test]
    fn installed_target_runtime_resolves_beside_the_host_runtime() {
        use aura_compiler::HostedTarget;
        let root = unique_temp_dir("installed-target-runtime");
        let executable = root.join("bin").join("aura");
        let target = HostedTarget::X86_64LinuxMusl;
        let error = super::resolve_installed_target_runtime_artifacts(&executable, target)
            .err()
            .expect("a missing target runtime should be reported");
        assert!(
            error.starts_with(
                "this Aura installation has no runtime library for `x86_64-unknown-linux-musl`: expected `"
            ),
            "{error}"
        );

        let runtime_dir = root
            .join("lib")
            .join("aura")
            .join("targets")
            .join(target.name());
        fs::create_dir_all(&runtime_dir).expect("runtime dir should exist");
        let staticlib = runtime_dir.join(super::static_library_file_name());
        fs::write(&staticlib, b"test runtime").expect("test runtime should write");
        fs::write(runtime_dir.join("native-link-args.json"), br#"["-lc"]"#)
            .expect("runtime manifest should write");
        let artifacts = super::resolve_installed_target_runtime_artifacts(&executable, target)
            .expect("the target runtime should resolve");
        assert_eq!(artifacts.staticlib, staticlib);
        assert_eq!(artifacts.native_link_args, vec!["-lc"]);

        // A pack names the `aura` it was built with.
        fs::write(
            runtime_dir.join("aura-version"),
            format!("{}\n", super::version_line()),
        )
        .expect("pack version should write");
        super::resolve_installed_target_runtime_artifacts(&executable, target)
            .expect("a pack of this build should resolve");
        fs::write(
            runtime_dir.join("aura-version"),
            "aura 0.1.0-preview (000000000000)\n",
        )
        .expect("pack version should write");
        let error = super::resolve_installed_target_runtime_artifacts(&executable, target)
            .err()
            .expect("a pack of another build should be refused");
        assert!(
            error.starts_with(
                "the installed target pack for `x86_64-unknown-linux-musl` is from `aura 0.1.0-preview (000000000000)` and this is `aura "
            ),
            "{error}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn installed_runtime_artifacts_resolve_relative_to_packaged_executable() {
        let root = unique_temp_dir("installed-runtime");
        let executable = root.join("bin").join("aura");
        let runtime_dir = root.join("lib").join("aura");
        fs::create_dir_all(executable.parent().expect("binary should have a parent"))
            .expect("bin dir should exist");
        fs::create_dir_all(&runtime_dir).expect("runtime dir should exist");
        fs::write(&executable, b"test executable").expect("test executable should write");
        let staticlib = runtime_dir.join(super::static_library_file_name());
        fs::write(&staticlib, b"test runtime").expect("test runtime should write");
        fs::write(
            runtime_dir.join("native-link-args.json"),
            br#"["-framework","Security","-lc"]"#,
        )
        .expect("runtime manifest should write");

        let artifacts = resolve_installed_runtime_artifacts_from_executable(&executable)
            .expect("installed runtime manifest should be valid")
            .expect("installed runtime should resolve");
        assert_eq!(artifacts.staticlib, staticlib);
        assert_eq!(
            artifacts.native_link_args,
            vec!["-framework", "Security", "-lc"]
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn run_backend_parsing_defaults_to_mir_and_accepts_every_selector() {
        assert_eq!(
            parse_run_backend(vec!["main.au".to_string()]),
            (RunBackend::Mir, vec!["main.au".to_string()])
        );
        for (value, expected) in [
            ("mir", RunBackend::Mir),
            ("direct", RunBackend::Direct),
            ("auto", RunBackend::Auto),
        ] {
            assert_eq!(
                parse_run_backend(vec![
                    "--backend".to_string(),
                    value.to_string(),
                    "main.au".to_string()
                ]),
                (expected, vec!["main.au".to_string()]),
                "{value}"
            );
        }
    }

    #[test]
    fn only_auto_run_degrades_to_the_mir_runtime() {
        // A forced direct run reports a build failure instead of silently
        // measuring the MIR runtime.
        assert!(matches!(
            select_run_outcome(
                RunBackend::Direct,
                || Err("no linker".to_string()),
                || panic!("a failed build must not be executed"),
            ),
            NativeRunOutcome::Failed(reason) if reason == "no linker"
        ));
        assert!(matches!(
            select_run_outcome(
                RunBackend::Auto,
                || Err("no linker".to_string()),
                || panic!("a failed build must not be executed"),
            ),
            NativeRunOutcome::FellBack(reason) if reason == "no linker"
        ));

        // A launch failure degrades the same way a build failure does.
        assert!(matches!(
            select_run_outcome(
                RunBackend::Auto,
                || Ok(()),
                || Err("exec failed".to_string()),
            ),
            NativeRunOutcome::FellBack(reason) if reason == "exec failed"
        ));
        assert!(matches!(
            select_run_outcome(RunBackend::Direct, || Ok(()), || Ok(7)),
            NativeRunOutcome::Ran(7)
        ));

        // Once a child has launched, wait and channel failures are execution
        // failures. `auto` must never rerun the Aura program through MIR,
        // whether the child came from a fresh build or a verified cache hit.
        assert!(matches!(
            native_execution_failure(
                RunBackend::Auto,
                NativeExecutionError {
                    message: "malformed channel".to_string(),
                    post_launch: true,
                },
            ),
            NativeRunOutcome::Failed(reason) if reason == "malformed channel"
        ));
        assert!(matches!(
            verified_native_execution_failure(
                RunBackend::Auto,
                VerifiedNativeLaunchError::after_launch("missing record".to_string()),
            ),
            NativeRunOutcome::Failed(reason) if reason == "missing record"
        ));
    }

    #[test]
    fn resolve_static_library_path_uses_single_hashed_archive_when_primary_missing() {
        let root = unique_temp_dir("single-hashed");
        let deps = root.join("target").join("debug").join("deps");
        fs::create_dir_all(&deps).expect("deps dir should exist");
        let archive = deps.join(hashed_runtime_archive("only"));
        fs::write(&archive, b"archive").expect("hashed archive should write");

        let resolved = resolve_static_library_path(root.clone(), "debug")
            .expect("should resolve the only hashed runtime library");
        assert_eq!(resolved, archive);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn resolve_static_library_path_rejects_ambiguous_hashed_archives() {
        let root = unique_temp_dir("ambiguous-hashed");
        let deps = root.join("target").join("debug").join("deps");
        fs::create_dir_all(&deps).expect("deps dir should exist");
        let first = deps.join(hashed_runtime_archive("first"));
        fs::write(&first, b"first").expect("first archive should write");
        thread::sleep(Duration::from_millis(10));
        let second = deps.join(hashed_runtime_archive("second"));
        fs::write(&second, b"second").expect("second archive should write");

        let error = resolve_static_library_path(root.clone(), "debug")
            .expect_err("ambiguous hashed archives should be rejected");
        assert!(
            error.contains("multiple hashed Aura runtime archives"),
            "unexpected error message: {}",
            error
        );

        let _ = fs::remove_dir_all(root);
    }

    /// The name Cargo gives the runtime archive under `deps` on this host.
    fn hashed_runtime_archive(hash: &str) -> String {
        format!(
            "{}-{hash}{}",
            super::RUNTIME_ARCHIVE_STEM,
            super::RUNTIME_ARCHIVE_SUFFIX
        )
    }

    #[test]
    fn parse_static_library_artifact_path_prefers_cargo_reported_archive() {
        let archive = hashed_runtime_archive("abc123");
        let stdout = format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"aura_runtime"}},"filenames":["/tmp/libaura_runtime-abc123.rlib","/tmp/{archive}"]}}
{{"reason":"compiler-artifact","target":{{"name":"other"}},"filenames":["/tmp/libother.a","/tmp/other.lib"]}}"#
        );
        let resolved = parse_static_library_artifact_path(stdout.as_bytes())
            .expect("cargo artifact output should expose a static archive");
        assert_eq!(resolved, PathBuf::from(format!("/tmp/{archive}")));
    }

    #[test]
    fn foreign_link_args_refuse_run_paths_that_split_or_expand() {
        for path in ["/pkg/lib:/tmp", "/pkg/$ORIGIN/lib"] {
            let plan = aura_compiler::ForeignLinkPlan {
                libraries: vec!["probe".to_string()],
                library_paths: vec![PathBuf::from(path)],
                ..Default::default()
            };
            let error = super::foreign_link_args(&plan, "linux", true)
                .expect_err("a run path with `:` or `$` is refused");
            assert!(error.contains("--no-rpath"), "{error}");
            // Without a run path the directory is only searched at link time.
            assert!(super::foreign_link_args(&plan, "linux", false).is_ok());
        }
    }

    #[test]
    fn foreign_link_args_name_paths_libraries_and_macos_frameworks() {
        let plan = aura_compiler::ForeignLinkPlan {
            libraries: vec!["sqlite3".to_string(), "stdc++".to_string()],
            library_paths: vec![PathBuf::from("/pkg/native,lib")],
            frameworks: vec!["Accelerate".to_string()],
            ..Default::default()
        };
        let text = |args: Vec<std::ffi::OsString>| {
            args.into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let shared = [
            "-L",
            "/pkg/native,lib",
            "-Xlinker",
            "-rpath",
            "-Xlinker",
            "/pkg/native,lib",
            "-lsqlite3",
            "-lstdc++",
        ];
        assert_eq!(
            text(super::foreign_link_args(&plan, "linux", true).expect("the plan is valid")),
            shared
        );
        assert_eq!(
            text(super::foreign_link_args(&plan, "linux", false).expect("the plan is valid")),
            ["-L", "/pkg/native,lib", "-lsqlite3", "-lstdc++"]
        );
        let mut macos = shared.to_vec();
        macos.extend(["-framework", "Accelerate"]);
        assert_eq!(
            text(super::foreign_link_args(&plan, "macos", true).expect("the plan is valid")),
            macos
        );
        assert_eq!(
            super::foreign_link_args(&aura_compiler::ForeignLinkPlan::default(), "linux", true),
            Ok(Vec::new())
        );
    }

    #[test]
    fn windows_import_library_dirs_find_the_registry_copies_the_runtime_names() {
        let root = std::env::temp_dir().join(format!(
            "aura-import-libs-{}-{}",
            std::process::id(),
            super::system_time_nanos()
        ));
        let library_dir = root
            .join("registry")
            .join("src")
            .join("index.crates.io-0000")
            .join("windows_x86_64_msvc-0.48.5")
            .join("lib");
        std::fs::create_dir_all(&library_dir).expect("registry directory should be created");
        std::fs::write(library_dir.join("windows.0.48.5.lib"), b"")
            .expect("import library should be written");
        let newer_dir = library_dir
            .parent()
            .and_then(std::path::Path::parent)
            .expect("registry directory")
            .join("windows_x86_64_msvc-0.52.6")
            .join("lib");
        std::fs::create_dir_all(&newer_dir).expect("registry directory should be created");
        std::fs::write(newer_dir.join("windows.0.52.0.lib"), b"")
            .expect("import library should be written");
        let args = [
            "kernel32.lib".to_string(),
            "windows.0.48.5.lib".to_string(),
            "windows.0.52.0.lib".to_string(),
            "windows.0.53.0.lib".to_string(),
            "windows.evil.lib".to_string(),
        ];
        assert_eq!(
            super::windows_import_library_dirs(&args, &root),
            vec![library_dir, newer_dir]
        );
        assert!(super::windows_import_library_dirs(&args, &root.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn linker_failure_text_reports_both_output_streams() {
        assert_eq!(
            super::linker_failure_text(b"LINK : fatal error LNK1181\r\n", b""),
            "LINK : fatal error LNK1181"
        );
        assert_eq!(
            super::linker_failure_text(b"note\n", b"ld: error\n"),
            "ld: error\nnote"
        );
    }

    #[test]
    fn msvc_link_args_order_inputs_output_libraries_and_mode() {
        let plan = aura_compiler::ForeignLinkPlan {
            library_paths: vec![PathBuf::from("C:/deps/lib")],
            libraries: vec!["sqlite3".to_string()],
            frameworks: vec!["Metal".to_string()],
            ..Default::default()
        };
        let text = |args: Vec<std::ffi::OsString>| {
            args.into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let objects = [PathBuf::from("a.obj"), PathBuf::from("b.obj")];
        let system = ["kernel32.lib".to_string(), "/defaultlib:libcmt".to_string()];
        let release = msvc_link_args(
            &objects,
            Path::new("aura_runtime.lib"),
            Path::new("out/app.exe"),
            &system,
            &plan,
            false,
        )
        .expect("release arguments");
        assert_eq!(
            text(release),
            [
                "/NOLOGO",
                "/SUBSYSTEM:CONSOLE",
                "/STACK:8388608",
                "a.obj",
                "b.obj",
                "aura_runtime.lib",
                "/OUT:out/app.exe",
                "kernel32.lib",
                "/defaultlib:libcmt",
                "/LIBPATH:C:/deps/lib",
                "sqlite3.lib",
                "/OPT:REF",
                "/OPT:ICF",
            ]
        );
        let debug = msvc_link_args(
            &objects[..1],
            Path::new("aura_runtime.lib"),
            Path::new("app.exe"),
            &[],
            &aura_compiler::ForeignLinkPlan::default(),
            true,
        )
        .expect("debug arguments");
        assert_eq!(
            text(debug),
            [
                "/NOLOGO",
                "/SUBSYSTEM:CONSOLE",
                "/STACK:8388608",
                "a.obj",
                "aura_runtime.lib",
                "/OUT:app.exe",
                "/DEBUG",
                "/INCLUDE:aura_debug_render",
            ]
        );
        let hostile = aura_compiler::ForeignLinkPlan {
            libraries: vec!["/DEFAULTLIB:evil".to_string()],
            ..aura_compiler::ForeignLinkPlan::default()
        };
        let error = msvc_link_args(
            &objects,
            Path::new("r.lib"),
            Path::new("o"),
            &[],
            &hostile,
            false,
        )
        .expect_err("a name that is a linker option is refused");
        assert!(error.contains("not a plain library name"), "{error}");
    }

    #[test]
    fn foreign_link_args_refuse_names_that_could_be_linker_options() {
        for (libraries, frameworks, message) in [
            (
                vec!["-Wl,--version".to_string()],
                Vec::new(),
                "cannot link native library `-Wl,--version`: the name is not a plain library name",
            ),
            (
                Vec::new(),
                vec!["a b".to_string()],
                "cannot link native framework `a b`: the name is not a plain framework name",
            ),
        ] {
            let plan = aura_compiler::ForeignLinkPlan {
                libraries,
                library_paths: Vec::new(),
                frameworks,
                ..Default::default()
            };
            for os in ["linux", "macos"] {
                assert_eq!(
                    super::foreign_link_args(&plan, os, true),
                    Err(message.to_string())
                );
            }
        }
    }

    #[test]
    fn target_cpu_comes_from_the_option_then_the_environment() {
        use super::take_target_cpu;
        let args = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            take_target_cpu(args(&["-o", "app", "app.au"]), None),
            Ok((None, args(&["-o", "app", "app.au"])))
        );
        assert_eq!(
            take_target_cpu(args(&["--target-cpu", "native", "app.au"]), None),
            Ok((Some("native".to_string()), args(&["app.au"])))
        );
        assert_eq!(
            take_target_cpu(args(&["app.au", "--target-cpu=x86-64-v3"]), None),
            Ok((Some("x86-64-v3".to_string()), args(&["app.au"])))
        );
        assert_eq!(
            take_target_cpu(args(&["app.au"]), Some("native".to_string())),
            Ok((Some("native".to_string()), args(&["app.au"])))
        );
        assert_eq!(
            take_target_cpu(args(&["app.au"]), Some(String::new())),
            Ok((None, args(&["app.au"])))
        );
        assert_eq!(
            take_target_cpu(
                args(&["--target-cpu", "generic", "app.au"]),
                Some("native".to_string())
            ),
            Ok((Some("generic".to_string()), args(&["app.au"])))
        );
        assert_eq!(
            take_target_cpu(args(&["app.au", "--target-cpu"]), None),
            Err("`--target-cpu` needs a CPU name".to_string())
        );
    }

    #[test]
    fn upgrade_defers_to_the_package_manager_that_installed_aura() {
        let prefix = std::env::temp_dir().join(format!(
            "aura-install-manager-test-{}-{}",
            std::process::id(),
            super::system_time_nanos()
        ));
        let runtime_dir = prefix.join("lib").join("aura");
        fs::create_dir_all(&runtime_dir).expect("runtime directory should be created");
        assert_eq!(super::package_manager_upgrade_hint(&prefix), None);
        for (marker, expected) in [
            ("homebrew\n", Some(("Homebrew", "brew upgrade aura"))),
            (
                "apt\n",
                Some((
                    "apt",
                    "sudo apt-get update && sudo apt-get install --only-upgrade aura",
                )),
            ),
            (
                "chocolatey\r\n",
                Some(("Chocolatey", "choco upgrade aura --pre")),
            ),
            ("something else\n", None),
        ] {
            fs::write(runtime_dir.join("install-manager"), marker)
                .expect("marker should be written");
            assert_eq!(super::package_manager_upgrade_hint(&prefix), expected);
        }
        fs::remove_dir_all(&prefix).expect("test prefix should be removed");
    }

    #[test]
    fn validate_and_build_curl_args_enforces_scheme_and_option_terminator() {
        let out = std::path::Path::new("/tmp/install.sh");
        let https_args = super::validate_and_build_curl_args("https://example.com/install.sh", out)
            .expect("https URL must succeed");
        assert_eq!(
            https_args,
            vec![
                std::ffi::OsString::from("-fsSL"),
                std::ffi::OsString::from("--proto"),
                std::ffi::OsString::from("=https"),
                std::ffi::OsString::from("--tlsv1.2"),
                std::ffi::OsString::from("-o"),
                std::ffi::OsString::from("/tmp/install.sh"),
                std::ffi::OsString::from("--"),
                std::ffi::OsString::from("https://example.com/install.sh"),
            ]
        );
        for bad in [
            "http://example.com/install.sh",
            "-K/tmp/curlrc",
            "ftp://example.com/a",
        ] {
            assert!(
                super::validate_and_build_curl_args(bad, out).is_err(),
                "expected {bad} to be rejected"
            );
        }
    }

    #[test]
    fn private_run_workspace_uses_restricted_permissions_and_cleans_up_on_drop() {
        let dir_path = {
            let workspace = super::create_private_run_workspace("examples/hello.au")
                .expect("private run workspace should be created");
            assert!(workspace.dir.is_dir());
            assert_eq!(
                workspace.binary_path.file_name().and_then(|n| n.to_str()),
                Some("hello")
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&workspace.dir)
                    .expect("workspace metadata")
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o700, "private run workspace must be mode 0700");
            }
            workspace.dir.clone()
        };
        assert!(
            !dir_path.exists(),
            "private run workspace should be removed on drop"
        );
    }

    #[cfg(unix)]
    #[test]
    fn collect_aura_source_paths_skips_symlink_cycles() {
        let root = unique_temp_dir("source-walk-symlink-loop");
        let sub = root.join("sub");
        fs::create_dir_all(&sub).expect("create sub dir");
        let main_au = root.join("main.au");
        fs::write(&main_au, "def main():\n    pass\n").expect("write main.au");
        std::os::unix::fs::symlink(&root, sub.join("loop")).expect("create directory symlink loop");
        std::os::unix::fs::symlink(root.join("nonexistent.au"), sub.join("dangling.au"))
            .expect("create dangling file symlink");

        let found = super::collect_aura_source_paths(std::slice::from_ref(&root))
            .expect("directory walk must terminate cleanly on symlink cycles");
        let _ = fs::remove_dir_all(&root);
        assert_eq!(found, vec![main_au]);
    }
}
