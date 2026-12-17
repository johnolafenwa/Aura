//! Link a WebAssembly core module with Rust's bundled wasm-ld.
use super::*;
use aura_compiler::FreestandingTarget;

pub(super) fn target(
    args: Vec<String>,
    library: Option<&library_build::LibraryOptions>,
    literal: Option<&str>,
    diagnostic_format: DiagnosticFormat,
) -> (Option<FreestandingTarget>, Vec<String>) {
    let Ok((Some(name), mut rest)) = take_build_target(args.clone()) else {
        return (None, args);
    };
    let Some(target) = FreestandingTarget::wasm(&name) else {
        return (None, args);
    };
    if library.is_some() != (target == FreestandingTarget::Wasm)
        || library.is_some_and(|opts| opts.header.is_some() || opts.name.is_some())
        || rest
            .iter()
            .any(|arg| arg == "--debug" || arg.starts_with("--target-cpu"))
    {
        let diagnostic = Diagnostic::coded("AU3101", "use wasm32-wasip1 for commands or wasm32-unknown-unknown with --lib, without --debug, --target-cpu, --header or --name");
        emit_diagnostic(diagnostic_format, "aura build", "", &diagnostic);
        process::exit(2);
    }
    if !rest
        .iter()
        .any(|arg| matches!(arg.as_str(), "-o" | "--output"))
    {
        let input = literal
            .or_else(|| rest.last().map(String::as_str))
            .unwrap_or("main");
        let output = Path::new(input).with_extension("wasm");
        rest.extend(["-o".into(), output.to_string_lossy().into_owned()]);
    }
    (Some(target), rest)
}

fn libdir(target: Option<&str>) -> Result<PathBuf, String> {
    let mut rustc = Command::new("rustc");
    if let Some(name) = target {
        rustc.args(["--target", name]);
    }
    let out = rustc
        .args(["--print", "target-libdir"])
        .output()
        .map_err(|e| format!("cannot run rustc: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

fn link(
    target: FreestandingTarget,
    mir: &MirModule,
    object: &Path,
    output: &Path,
) -> Result<(), String> {
    let linker = libdir(None)?
        .with_file_name("bin")
        .join("gcc-ld")
        .join(format!("wasm-ld{}", std::env::consts::EXE_SUFFIX));
    let root = std::env::var_os("AURA_WASM_RUNTIME_DIR")
        .or_else(|| std::env::var_os("CARGO_TARGET_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let runtime = root
        .join(target.name())
        .join("release")
        .join("libaura_runtime.a");
    let mut command = Command::new(&linker);
    command
        .args(["--stack-first", "--strip-all", "--fatal-warnings", "-o"])
        .arg(output);
    if target == FreestandingTarget::Wasi {
        let wasi = libdir(Some(target.name()))?.join("self-contained");
        command
            .args(["--entry=_start", "--export=_start"])
            .arg(wasi.join("crt1-command.o"))
            .arg(object)
            .arg(runtime)
            .arg(wasi.join("libc.a"));
    } else {
        command.args([
            "--no-entry",
            "--export-memory",
            "--export=aura_wasm_alloc",
            "--export=aura_wasm_len",
            "--export=aura_wasm_free",
        ]);
        for export in &mir.foreign_link.exports {
            command.arg(format!("--export={}", export.symbol));
        }
        command.arg(object).arg(runtime);
    }
    let result = command
        .output()
        .map_err(|e| format!("cannot run {}: {e}", linker.display()))?;
    if result.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).into_owned())
    }
}

pub(super) fn build(
    input: &Input,
    mir: &MirModule,
    output: &Path,
    target: FreestandingTarget,
) -> Result<(), Vec<Diagnostic>> {
    let bytes = aura_compiler::emit_freestanding_object(mir, &input.path, &input.source, target)
        .map_err(|mut errors| {
            for error in &mut errors {
                if error.code == "AU2052" {
                    error.code = "AU3100".into();
                }
            }
            errors
        })?;
    let object = temporary_direct_object_path(output, 0);
    let result = fs::write(&object, bytes)
        .map_err(|e| e.to_string())
        .and_then(|_| link(target, mir, &object, output));
    let _ = fs::remove_file(object);
    result.map_err(|message| {
        vec![Diagnostic::coded("AU4110", message).with_help(
            "run bash scripts/install-wasm.sh in the Aura checkout and check AURA_WASM_RUNTIME_DIR",
        )]
    })
}
