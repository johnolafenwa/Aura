//! `aura build --dev`: a build that is quick to repeat after an edit
//! (ADR-0330, ADR-0331).
//!
//! The program compiles without optimization, in units whose objects stay
//! in the cache, so a build after an edit compiles the units the edit
//! changed. On Linux and macOS the runtime is linked once, as a shared
//! library in the cache, and each program links against it. The program is
//! verified on another thread while it compiles.
//!
//! A development binary names the shared runtime by its path in the cache,
//! so it runs on the machine that built it, while the cache keeps the file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use aura_compiler::diag::Diagnostic;
use aura_compiler::mir::MirModule;

use super::{
    acquire_native_cache_build_lock, acquire_native_runtime_build_lock,
    create_private_cache_directory_all, ensure_native_runtime_artifacts, foreign_link_args,
    linker_failure_text, native_cache_root, native_runtime_identity_for_cache,
    native_runtime_identity_material, runtime_archive_digest, system_time_nanos, verify_gate,
    write_private_file, DiagnosticFormat, Input, NativeRuntimeArtifacts, NativeRuntimeIdentity,
};

/// The directory of the cache that holds development builds.
const DEV_CACHE: &str = "dev";

/// Part of the shared runtime's key: change it when its link changes.
const SHARED_RUNTIME_FORMAT: &str = "aura-dev-runtime-v1";

/// A program's objects, and a shared runtime, that no build used for this
/// long are removed.
const KEEP_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The stack of the thread that compiles, large enough for the deepest
/// source the parser accepts.
const COMPILE_STACK: usize = 64 << 20;

/// Takes `--dev` out of `args`, and says whether it was there.
pub(super) fn take_flag(args: Vec<String>) -> (bool, Vec<String>) {
    let before = args.len();
    let rest = args
        .into_iter()
        .filter(|arg| arg != "--dev")
        .collect::<Vec<_>>();
    (rest.len() != before, rest)
}

/// The reason `--dev` does not go with another option of the build.
pub(super) fn refusal(
    debug: bool,
    library: bool,
    other_target: bool,
    remove_checks: bool,
) -> Option<&'static str> {
    if debug {
        Some("`--dev` and `--debug` cannot be used together")
    } else if remove_checks {
        Some("`--dev` keeps every check; `--remove-proved-checks` does not apply")
    } else if library {
        Some("`--dev` builds a program; it does not apply to `aura build --lib`")
    } else if other_target {
        Some("`--dev` builds for this machine; `--target` does not apply")
    } else {
        None
    }
}

/// How many units a build had, and how many of them it compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Units {
    pub all: usize,
    pub compiled: usize,
}

/// Why a development build stopped.
pub(super) enum Stop {
    /// Verification stopped it, and has said why.
    Verification,
    /// The program does not compile.
    Program(Diagnostic),
    /// The build itself failed.
    Build(String),
}

/// Verifies and compiles `input` at the same time, then links it as
/// `output`. The program is linked only once verification has passed.
pub(super) fn build(
    input: &Input,
    output: &Path,
    embed_rpath: bool,
    format: DiagnosticFormat,
    no_verify: bool,
    on_wait: &mut (dyn FnMut() + Send),
) -> Result<Units, Stop> {
    let config = aura_compiler::current_build_config();
    let compile = move || {
        // The build's flags belong to a thread.
        let _config = config.enter();
        let path = Path::new(&input.path);
        let mir = if input.from_stdin {
            aura_compiler::lower_path_with_source_to_mir(path, &input.source)
        } else {
            aura_compiler::lower_path_to_mir(path)
        };
        let mir = mir.map_err(Stop::Program)?;
        let program = Program::compile(input, &mir, on_wait).map_err(Stop::Build)?;
        Ok((mir, program))
    };
    let (verified, compiled) = std::thread::scope(|scope| {
        let compiling = std::thread::Builder::new()
            .name("aura-dev-compile".to_string())
            .stack_size(COMPILE_STACK)
            .spawn_scoped(scope, compile);
        let verified = verify_gate::verify(&input.gate_entry(), format, no_verify);
        let compiled = match compiling {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => Err(Stop::Build(format!(
                "failed to start the compiling thread: {error}"
            ))),
        };
        (verified, compiled)
    });
    let verified = verified.map_err(|verify_gate::Stopped| Stop::Verification)?;
    if format == DiagnosticFormat::Human {
        if let Some(line) = verified.as_ref().and_then(verify_gate::summary) {
            eprintln!("{line}");
        }
    }
    let (mir, program) = compiled?;
    program
        .link(&mir, output, embed_rpath)
        .map_err(Stop::Build)?;
    Ok(program.units)
}

/// A compiled program: its objects in the cache, and the runtime to link.
struct Program {
    objects: Vec<PathBuf>,
    runtime: Runtime,
    units: Units,
    /// Keeps another build of the program from replacing the objects.
    _lock: Option<super::NativeBuildLock>,
}

/// The runtime a development binary links.
struct Runtime {
    library: PathBuf,
    link_args: Vec<String>,
    /// Held while the link reads the runtime of a source checkout, which
    /// another process may rebuild. A shared runtime needs none.
    _lock: Option<super::NativeBuildLock>,
}

impl Program {
    fn compile(
        input: &Input,
        mir: &MirModule,
        on_wait: &mut (dyn FnMut() + Send),
    ) -> Result<Self, String> {
        let root = native_cache_root()
            .ok_or(
                "`--dev` keeps compiled code in Aura's cache directory, which is not available: \
                 set `AURA_CACHE_DIR` to a directory only you can write",
            )?
            .join(DEV_CACHE);
        let source = fs::canonicalize(&input.path).unwrap_or_else(|_| PathBuf::from(&input.path));
        let name = aura_compiler::sha256_hex(source.as_os_str().as_encoded_bytes());
        let lock =
            acquire_native_cache_build_lock(&format!("dev-{name}"), Some(&mut || on_wait()))?;
        let programs = root.join("programs");
        let directory = programs.join(&name);
        if !directory.exists() {
            remove_unused(&programs, "", SystemTime::now());
        }
        create_private_cache_directory_all(&directory)
            .map_err(|error| format!("failed to create `{}`: {error}", directory.display()))?;
        mark_used(&directory);
        let held = |key: &str| {
            fs::symlink_metadata(object_path(&directory, key))
                .is_ok_and(|metadata| metadata.is_file())
        };
        let objects = aura_compiler::emit_host_dev_objects(
            mir,
            &input.path,
            &input.source,
            &compiler_identity()?,
            &held,
        )?;
        let mut units = Units {
            all: objects.len(),
            compiled: 0,
        };
        let mut paths = Vec::with_capacity(objects.len());
        for object in objects {
            let path = object_path(&directory, &object.key);
            if let Some(bytes) = object.bytes {
                units.compiled += 1;
                publish(&path, |temporary| {
                    write_private_file(temporary, &bytes).map_err(|error| error.to_string())
                })?;
            }
            paths.push(path);
        }
        remove_other_objects(&directory, &paths);
        let runtime = prepare_runtime(&root, on_wait)?;
        Ok(Self {
            objects: paths,
            runtime,
            units,
            _lock: lock,
        })
    }

    fn link(&self, mir: &MirModule, output: &Path, embed_rpath: bool) -> Result<(), String> {
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "failed to create output directory `{}`: {error}",
                    parent.display()
                )
            })?;
        }
        let mut command = self.link_command(mir, output, embed_rpath)?;
        run_linker(&mut command)
    }

    #[cfg(unix)]
    fn link_command(
        &self,
        mir: &MirModule,
        output: &Path,
        embed_rpath: bool,
    ) -> Result<std::process::Command, String> {
        let mut command = c_compiler();
        command.args(&self.objects).arg("-o").arg(output);
        command.arg(&self.runtime.library);
        command.args(&self.runtime.link_args);
        command.args(foreign_link_args(
            &mir.foreign_link,
            std::env::consts::OS,
            embed_rpath,
        )?);
        Ok(command)
    }

    #[cfg(windows)]
    fn link_command(
        &self,
        mir: &MirModule,
        output: &Path,
        embed_rpath: bool,
    ) -> Result<std::process::Command, String> {
        super::native_link_command(
            &self.objects,
            &self.runtime.library,
            output,
            &self.runtime.link_args,
            &mir.foreign_link,
            false,
            embed_rpath,
        )
    }
}

fn object_path(directory: &Path, key: &str) -> PathBuf {
    directory.join(format!("{key}.o"))
}

/// This compiler, for the keys of the objects it writes: its version and
/// commit, and the size and time of its file, which a rebuilt compiler
/// changes.
fn compiler_identity() -> Result<String, String> {
    let describe = |error: std::io::Error| format!("failed to read the aura executable: {error}");
    let path = std::env::current_exe().map_err(describe)?;
    let metadata = fs::metadata(&path).map_err(describe)?;
    let changed = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos());
    Ok(format!(
        "{} {} {} {changed}",
        env!("CARGO_PKG_VERSION"),
        env!("AURA_BUILD_COMMIT"),
        metadata.len()
    ))
}

/// Makes `path` with `write`, which gets a private name beside it, so a
/// file under its own name is always whole.
fn publish(path: &Path, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let mut name = std::ffi::OsString::from(format!(
        ".partial-{}-{}-",
        std::process::id(),
        system_time_nanos()
    ));
    name.push(path.file_name().unwrap_or_default());
    let temporary = path.with_file_name(name);
    let written = write(&temporary).and_then(|()| {
        fs::rename(&temporary, path)
            .map_err(|error| format!("failed to write `{}`: {error}", path.display()))
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Removes what earlier builds of the program left in `directory`.
fn remove_other_objects(directory: &Path, kept: &[PathBuf]) {
    let kept = kept.iter().collect::<std::collections::HashSet<_>>();
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        if !kept.contains(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Records that a build used the directory `path`. A system that cannot
/// change a directory's time removes it earlier, and the next build makes
/// it again.
fn mark_used(path: &Path) {
    if let Ok(directory) = fs::File::open(path) {
        let _ = directory.set_modified(SystemTime::now());
    }
}

/// Removes each directory in `parent` whose name starts with `prefix` and
/// that no build used for [`KEEP_UNUSED`].
fn remove_unused(parent: &Path, prefix: &str, now: SystemTime) {
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(prefix);
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|used| now.duration_since(used).is_ok_and(|age| age > KEEP_UNUSED));
        if ours && old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The runtime for a development link. On Linux and macOS that is a shared
/// library made once from this runtime's archive.
fn prepare_runtime(root: &Path, on_wait: &mut (dyn FnMut() + Send)) -> Result<Runtime, String> {
    let lock = acquire_native_runtime_build_lock(Some(&mut || on_wait()))?;
    let artifacts = ensure_native_runtime_artifacts()?;
    if !cfg!(unix) {
        return Ok(Runtime {
            library: artifacts.staticlib,
            link_args: artifacts.native_link_args,
            _lock: lock,
        });
    }
    let identity = match native_runtime_identity_for_cache() {
        Some(identity) => identity,
        None => NativeRuntimeIdentity {
            archive_digest: runtime_archive_digest(&fs::read(&artifacts.staticlib).map_err(
                |error| {
                    format!(
                        "failed to read Aura runtime library `{}`: {error}",
                        artifacts.staticlib.display()
                    )
                },
            )?),
            native_link_args: artifacts.native_link_args.clone(),
        },
    };
    let library = shared_runtime(root, &artifacts, &identity, on_wait)?;
    Ok(Runtime {
        library,
        link_args: artifacts.native_link_args,
        _lock: None,
    })
}

/// The shared library of the runtime `identity` names, linked on first use.
fn shared_runtime(
    root: &Path,
    artifacts: &NativeRuntimeArtifacts,
    identity: &NativeRuntimeIdentity,
    on_wait: &mut (dyn FnMut() + Send),
) -> Result<PathBuf, String> {
    let mut material = SHARED_RUNTIME_FORMAT.as_bytes().to_vec();
    material.push(0);
    material.extend(
        native_runtime_identity_material(identity)
            .ok_or("failed to describe the Aura runtime library")?,
    );
    let key = aura_compiler::sha256_hex(&material);
    let directory = root.join(format!("runtime-{key}"));
    let library = directory.join(format!("libaura_runtime{}", std::env::consts::DLL_SUFFIX));
    let made = || fs::symlink_metadata(&library).is_ok_and(|metadata| metadata.is_file());
    if made() {
        mark_used(&directory);
        return Ok(library);
    }
    let _lock =
        acquire_native_cache_build_lock(&format!("dev-runtime-{key}"), Some(&mut || on_wait()))?;
    if made() {
        return Ok(library);
    }
    remove_unused(root, "runtime-", SystemTime::now());
    create_private_cache_directory_all(&directory)
        .map_err(|error| format!("failed to create `{}`: {error}", directory.display()))?;
    publish(&library, |temporary| {
        let mut command = c_compiler();
        command.args(shared_runtime_args(
            std::env::consts::OS,
            &artifacts.staticlib,
            &library,
        ));
        command.arg("-o").arg(temporary);
        command.args(&artifacts.native_link_args);
        run_linker(&mut command)
    })?;
    Ok(library)
}

/// The arguments that make a shared library of the whole archive `staticlib`
/// for programs that find it at `library`.
fn shared_runtime_args(os: &str, staticlib: &Path, library: &Path) -> Vec<std::ffi::OsString> {
    let joined = |prefix: &str, path: &Path| {
        let mut argument = std::ffi::OsString::from(prefix);
        argument.push(path);
        argument
    };
    if os == "macos" {
        vec![
            "-dynamiclib".into(),
            joined("-Wl,-force_load,", staticlib),
            joined("-Wl,-install_name,", library),
        ]
    } else {
        // The runtime's own calls stay inside it, whatever the program and
        // its C libraries define. With no name of its own, the library is
        // recorded in a program by the path the program's link gives.
        vec![
            "-shared".into(),
            "-Wl,-Bsymbolic".into(),
            "-Wl,--whole-archive".into(),
            staticlib.into(),
            "-Wl,--no-whole-archive".into(),
        ]
    }
}

fn c_compiler() -> std::process::Command {
    std::process::Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
}

fn run_linker(command: &mut std::process::Command) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("failed to run native linker for direct backend: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "direct backend link failed:\n{}",
        linker_failure_text(&output.stdout, &output.stderr)
    ))
}

#[cfg(test)]
#[path = "dev_build_tests.rs"]
mod tests;
