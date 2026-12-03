//! `aura build --lib`: a hosted program built as a C library (ADR-0205).
//!
//! The output's extension picks the kind: `.so`, `.dylib` or `.dll` is a
//! shared library that exports only the program's `export "C"` functions
//! and the library's own four; `.a` or `.lib` is a static library that
//! holds the program and the whole runtime. Either way a C header is
//! written beside it.

use super::*;

/// The kind of library an output path asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LibraryKind {
    Shared,
    Static,
}

/// The options of `aura build --lib`.
#[derive(Debug, Default)]
pub(super) struct LibraryOptions {
    pub(super) name: Option<String>,
    pub(super) header: Option<PathBuf>,
}

/// Takes `--lib`, `--name <name>` and `--header <path>` out of `args`.
/// Returns `None` for the options when `--lib` is absent.
pub(super) fn take_library_args(args: Vec<String>) -> (Option<LibraryOptions>, Vec<String>) {
    let mut library = false;
    let mut options = LibraryOptions::default();
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--lib" => library = true,
            "--name" => {
                options.name = Some(args.next().unwrap_or_else(|| print_usage_and_exit(2)));
            }
            "--header" => {
                options.header = Some(PathBuf::from(
                    args.next().unwrap_or_else(|| print_usage_and_exit(2)),
                ));
            }
            _ => rest.push(arg),
        }
    }
    if !library && (options.name.is_some() || options.header.is_some()) {
        eprintln!("aura: `--name` and `--header` apply only to `aura build --lib`");
        process::exit(2);
    }
    (library.then_some(options), rest)
}

/// The kind of library `output` names by its extension.
pub(super) fn library_kind(output: &Path) -> std::result::Result<LibraryKind, String> {
    match output.extension().and_then(|extension| extension.to_str()) {
        Some("so" | "dylib" | "dll") => Ok(LibraryKind::Shared),
        Some("a" | "lib") => Ok(LibraryKind::Static),
        _ => Err(format!(
            "`aura build --lib` writes a shared library (`.so`, `.dylib`, `.dll`) or a static one (`.a`, `.lib`); `{}` is neither",
            output.display()
        )),
    }
}

/// The header path of a library written to `output`, unless `--header`
/// names one: the output with the extension `.h`.
pub(super) fn header_path(output: &Path, options: &LibraryOptions) -> PathBuf {
    options
        .header
        .clone()
        .unwrap_or_else(|| output.with_extension("h"))
}

/// A unique path in the temporary directory, with no character a linker
/// script or an archiver script reads specially.
fn temporary_path(label: &str, extension: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "aura-library-{label}-{}-{}-{unique}.{extension}",
        std::process::id(),
        system_time_nanos(),
    ))
}

/// Files the build writes and removes again, however it ends.
struct TemporaryFiles(Vec<PathBuf>);

impl TemporaryFiles {
    fn add(
        &mut self,
        label: &str,
        extension: &str,
        contents: &[u8],
    ) -> std::result::Result<PathBuf, String> {
        let path = temporary_path(label, extension);
        write_private_file(&path, contents)
            .map_err(|error| format!("failed to write `{}`: {error}", path.display()))?;
        self.0.push(path.clone());
        Ok(path)
    }
}

impl Drop for TemporaryFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// The C symbols a library exports: its functions, then its own four.
fn exported_symbols(mir: &MirModule, name: &str) -> Vec<String> {
    let mut symbols = mir
        .foreign_link
        .exports
        .iter()
        .map(|export| export.symbol.clone())
        .collect::<Vec<_>>();
    symbols.extend([
        format!("{name}_init"),
        format!("{name}_shutdown"),
        format!("{name}_last_error"),
        format!("{name}_free"),
    ]);
    symbols
}

/// Builds `mir` from the source file `path` as the library `output`, and
/// writes its header. Returns the header's path and the line the header
/// gives on linking.
pub(super) fn build_library(
    path: &str,
    source: &str,
    mir: &MirModule,
    output: &Path,
    name: &str,
    header: &Path,
    on_wait: &mut dyn FnMut(),
) -> std::result::Result<(), String> {
    let kind = library_kind(output)?;
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "failed to create output directory `{}`: {error}",
                parent.display()
            )
        })?;
    }
    let mut temporary = TemporaryFiles(Vec::new());
    let runtime_lock = acquire_native_runtime_build_lock(Some(on_wait))?;
    let runtime = ensure_native_runtime_artifacts()?;
    let staticlib_bytes = fs::read(&runtime.staticlib).map_err(|error| {
        format!(
            "failed to read Aura runtime library `{}`: {error}",
            runtime.staticlib.display()
        )
    })?;
    let staticlib = temporary.add("runtime", static_library_extension(), &staticlib_bytes)?;
    drop(staticlib_bytes);
    drop(runtime_lock);

    let objects = aura_compiler::emit_host_library_objects(mir, path, source, name)?;
    let objects = objects
        .iter()
        .enumerate()
        .map(|(unit, bytes)| {
            temporary.add(
                &format!("unit{unit}"),
                if cfg!(windows) { "obj" } else { "o" },
                bytes,
            )
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let symbols = exported_symbols(mir, name);

    let _ = fs::remove_file(output);
    let mut command = match kind {
        LibraryKind::Shared => shared_link_command(
            &objects,
            &staticlib,
            output,
            &runtime,
            &mir.foreign_link,
            &symbols,
            &mut temporary,
        )?,
        LibraryKind::Static => {
            static_archive_command(&objects, &staticlib, output, &runtime, &mut temporary)?
        }
    };
    let result = command.output().map_err(|error| {
        format!(
            "failed to run `{}`: {error}",
            command.get_program().to_string_lossy()
        )
    })?;
    if !result.status.success() {
        return Err(format!(
            "library link failed:\n{}",
            linker_failure_text(&result.stdout, &result.stderr)
        ));
    }
    if kind == LibraryKind::Shared {
        strip_shared_library(output)?;
    }

    let hint = link_hint(kind, output, name, &runtime, &mir.foreign_link);
    let source_name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let text = aura_compiler::c_library::library_header(mir, name, &source_name, Some(&hint));
    if let Some(parent) = header
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "failed to create header directory `{}`: {error}",
                parent.display()
            )
        })?;
    }
    fs::write(header, text)
        .map_err(|error| format!("failed to write header `{}`: {error}", header.display()))
}

fn static_library_extension() -> &'static str {
    if cfg!(windows) {
        "lib"
    } else {
        "a"
    }
}

/// What the header says about linking the library.
fn link_hint(
    kind: LibraryKind,
    output: &Path,
    name: &str,
    runtime: &NativeRuntimeArtifacts,
    foreign: &aura_compiler::ForeignLinkPlan,
) -> String {
    let file = output
        .file_name()
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_default();
    match kind {
        LibraryKind::Shared => {
            format!("Link with {file}. Call {name}_shutdown() before unloading it.")
        }
        LibraryKind::Static => {
            let mut libraries = runtime.native_link_args.clone();
            if !cfg!(windows) {
                libraries.extend(
                    foreign_link_args(foreign, std::env::consts::OS, false)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|arg| arg.to_string_lossy().into_owned()),
                );
            } else {
                libraries.extend(foreign.libraries.iter().map(|name| format!("{name}.lib")));
                libraries.retain(|library| !library.starts_with("windows."));
            }
            format!(
                "Link {file} with these system libraries: {}",
                libraries.join(" ")
            )
        }
    }
}

/// The command that links a shared library on Linux or macOS. Only
/// `symbols` are exported: the runtime's own symbols stay inside, so two
/// Aura libraries load into one process side by side.
#[cfg(not(windows))]
fn shared_link_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output: &Path,
    runtime: &NativeRuntimeArtifacts,
    foreign: &aura_compiler::ForeignLinkPlan,
    symbols: &[String],
    temporary: &mut TemporaryFiles,
) -> std::result::Result<Command, String> {
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let mut command = Command::new(cc);
    let file_name = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match std::env::consts::OS {
        "macos" => {
            let list = symbols
                .iter()
                .map(|symbol| format!("_{symbol}\n"))
                .collect::<String>();
            let list = temporary.add("exports", "txt", list.as_bytes())?;
            command.arg("-dynamiclib");
            command.arg(format!("-Wl,-install_name,@rpath/{file_name}"));
            command.arg("-Wl,-exported_symbols_list").arg(&list);
            command.arg("-Wl,-dead_strip");
        }
        _ => {
            let script = format!(
                "{{\n  global:\n{}  local: *;\n}};\n",
                symbols
                    .iter()
                    .map(|symbol| format!("    {symbol};\n"))
                    .collect::<String>()
            );
            let script = temporary.add("exports", "map", script.as_bytes())?;
            command.arg("-shared");
            command.arg(format!("-Wl,-soname,{file_name}"));
            let mut version_script = std::ffi::OsString::from("-Wl,--version-script=");
            version_script.push(&script);
            command.arg(version_script);
            command.arg("-Wl,--gc-sections");
            // The runtime's code stays bound to its own definitions.
            command.arg("-Wl,-Bsymbolic");
        }
    }
    command.args(objects).arg("-o").arg(output);
    command.arg(staticlib);
    command.args(&runtime.native_link_args);
    command.args(foreign_link_args(foreign, std::env::consts::OS, true)?);
    Ok(command)
}

/// The command that links a DLL with the Microsoft linker. It also writes
/// the import library C programs link against, as `<output>.lib`.
#[cfg(windows)]
fn shared_link_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output: &Path,
    runtime: &NativeRuntimeArtifacts,
    foreign: &aura_compiler::ForeignLinkPlan,
    symbols: &[String],
    _temporary: &mut TemporaryFiles,
) -> std::result::Result<Command, String> {
    let mut command = native_link_command(
        objects,
        staticlib,
        output,
        &runtime.native_link_args,
        foreign,
        false,
        false,
    )?;
    command.arg("/DLL");
    for symbol in symbols {
        command.arg(format!("/EXPORT:{symbol}"));
    }
    Ok(command)
}

/// The command that writes a static library holding the program's objects
/// and every member of the runtime library.
#[cfg(not(windows))]
fn static_archive_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output: &Path,
    _runtime: &NativeRuntimeArtifacts,
    temporary: &mut TemporaryFiles,
) -> std::result::Result<Command, String> {
    if std::env::consts::OS == "macos" {
        // Apple's `libtool` merges archives into one.
        let mut command = Command::new("libtool");
        command.args(["-static", "-no_warning_for_no_symbols", "-o"]);
        command.arg(output).args(objects).arg(staticlib);
        return Ok(command);
    }
    // GNU and LLVM `ar` merge archives through a script. The script cannot
    // quote a path, so the archive is written under a plain temporary name
    // and `aura` moves it into place: the command is a shell that does both.
    let archive = temporary_path("archive", "a");
    let mut script = format!("CREATE {}\n", archive.display());
    script.push_str(&format!("ADDLIB {}\n", staticlib.display()));
    for object in objects {
        script.push_str(&format!("ADDMOD {}\n", object.display()));
    }
    script.push_str("SAVE\nEND\n");
    let script = temporary.add("archive", "mri", script.as_bytes())?;
    temporary.0.push(archive.clone());
    let ar = std::env::var_os("AR").unwrap_or_else(|| "ar".into());
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(r#""$0" -M < "$1" && mv -f "$2" "$3""#)
        .arg(ar)
        .arg(&script)
        .arg(&archive)
        .arg(output);
    Ok(command)
}

/// The command that writes a static library with the Microsoft librarian,
/// with the import libraries the runtime names that are not part of the
/// Windows SDK merged in.
#[cfg(windows)]
fn static_archive_command(
    objects: &[PathBuf],
    staticlib: &Path,
    output: &Path,
    runtime: &NativeRuntimeArtifacts,
    _temporary: &mut TemporaryFiles,
) -> std::result::Result<Command, String> {
    let mut command =
        find_msvc_tools::find("x86_64-pc-windows-msvc", "lib.exe").ok_or_else(|| {
            "cannot find the Microsoft librarian `lib.exe`: install the Visual Studio Build Tools \
             with the \"Desktop development with C++\" workload"
                .to_string()
        })?;
    command.arg("/NOLOGO");
    let mut out = std::ffi::OsString::from("/OUT:");
    out.push(output);
    command.arg(out);
    command.args(objects).arg(staticlib);
    let mut search = Vec::new();
    search.extend(staticlib.parent().map(Path::to_path_buf));
    search.extend(runtime.staticlib.parent().map(Path::to_path_buf));
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".cargo")));
    if let Some(cargo_home) = cargo_home {
        search.extend(windows_import_library_dirs(
            &runtime.native_link_args,
            &cargo_home,
        ));
    }
    for library in runtime
        .native_link_args
        .iter()
        .filter(|library| library.starts_with("windows."))
    {
        if let Some(found) = search
            .iter()
            .map(|directory| directory.join(library))
            .find(|candidate| candidate.is_file())
        {
            command.arg(found);
        }
    }
    Ok(command)
}

/// Strips a shared library's local symbols and debug information; its
/// exported symbols stay.
fn strip_shared_library(path: &Path) -> std::result::Result<(), String> {
    if native_keep_symbols() || !matches!(std::env::consts::OS, "macos" | "linux") {
        return Ok(());
    }
    let mut command = Command::new("strip");
    match std::env::consts::OS {
        "macos" => command.args(["-S", "-x"]),
        _ => command.arg("--strip-unneeded"),
    };
    let output = command
        .arg(path)
        .output()
        .map_err(|error| format!("failed to strip library: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "library stripping failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}
