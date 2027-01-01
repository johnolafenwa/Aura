//! `sandbox.run` in the interpreter (ADR-0315). The new process is this
//! program again, and gets the module it interprets from its caller.

use super::*;

impl MirRuntime {
    pub(super) fn call_sandbox(&mut self, args: &[MirArg], env: &mut Env) -> Result<Value> {
        let values = evaluate_named_args(args, env)?
            .into_iter()
            .map(|argument| argument.value)
            .collect();
        let program = || {
            serde_json::to_vec(&(self.trusted_ffi, &*self.module)).expect("a module is plain data")
        };
        aura_runtime::sandbox::host::call(values, Some(&program))
    }
}

/// A whole program for `aura run --sandbox`, as `aura` sends it to the
/// process it starts.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SandboxedProgram {
    module: MirModule,
    arguments: Vec<String>,
    /// What the new process needs to report how the program ended.
    pub report: serde_json::Value,
}

/// Compiles the program at `path`, or `source` when it is given, for a
/// sandboxed process.
pub fn sandboxed_program(
    path: &std::path::Path,
    source: Option<&str>,
    arguments: Vec<String>,
    report: serde_json::Value,
) -> Result<SandboxedProgram> {
    let program = match source {
        Some(source) => crate::check_path_with_source(path, source)?,
        None => crate::check_path(path)?,
    };
    Ok(SandboxedProgram {
        module: crate::mir::lower_implicit(&program),
        arguments,
        report,
    })
}

impl SandboxedProgram {
    /// Whether the program brings C libraries or assembly. Their own code can
    /// run while they load, before any limit holds.
    pub fn loads_native_code(&self) -> bool {
        !self.module.foreign_link.is_blank()
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl SandboxedProgram {
    /// Runs the program, which this process holds after `enter_sandbox`.
    pub fn run(self, stdout_sink: StdoutSink) -> Result<RunOutput> {
        let child = aura_runtime::sandbox::child::current()
            .expect("only a sandboxed process gets a program");
        let entry = Entry::Call(Box::new(move |runtime: &mut MirRuntime| {
            child.begin();
            // The program's own code computes them, so they count.
            runtime.initialize_module_constants()?;
            runtime.run_entry(None)
        }));
        run_validated_entry(self.module, entry, Some(stdout_sink), self.arguments, true)
    }
}

/// Runs the function a caller started this process for as its sandbox, and
/// ends the process. Returns a whole program for `aura` to run, and `None`
/// in any other process, which can then use sandboxes itself. A program
/// calls it before it starts a thread.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn enter_sandbox() -> Option<SandboxedProgram> {
    use aura_runtime::sandbox::{child, wire::Target};

    fn read<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> std::result::Result<T, String> {
        serde_json::from_slice(bytes).map_err(|error| format!("cannot read the program: {error}"))
    }
    // A library loads from anywhere, so it loads before the files are held.
    fn load(module: &MirModule) -> std::result::Result<(), String> {
        load_foreign_libraries(&module.foreign_link).map_err(|error| error.message)
    }

    let mut program = None;
    let mut function = None;
    child::enter(|start, body| {
        match &start.target {
            Target::Program => {
                let sent = read::<SandboxedProgram>(body)?;
                load(&sent.module)?;
                program = Some(sent);
            }
            Target::Interpreted { arguments_len, .. } => {
                let sent = read::<(bool, MirModule)>(body.get(*arguments_len..).unwrap_or(&[]))?;
                load(&sent.1)?;
                function = Some(sent);
            }
            Target::Native { .. } => return Err("the caller is another program".to_string()),
        }
        Ok(())
    });
    if let (Some(child), Some((trusted_ffi, module))) = (child::current(), function) {
        run_sandboxed_function(child, module, trusted_ffi);
    }
    program
}

/// Other systems have no sandbox yet.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn enter_sandbox() -> Option<SandboxedProgram> {
    None
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run_sandboxed_function(
    child: &'static aura_runtime::sandbox::child::Child,
    module: MirModule,
    trusted_ffi: bool,
) -> ! {
    use aura_runtime::sandbox::{host::decode_arguments, limits::Trap, wire::Target};

    let Target::Interpreted {
        function, types, ..
    } = &child.start.target
    else {
        unreachable!("the caller read the program of an interpreted target");
    };
    let entry = Entry::Call(Box::new(move |runtime: &mut MirRuntime| {
        let arguments = decode_arguments(types, &child.body)
            .unwrap_or_else(|reason| child.finish_failed(&reason));
        let args = arguments
            .into_iter()
            .zip(&types.params)
            .map(|(value, ty)| EvaluatedMirArg {
                name: None,
                value,
                ty: Some(ty.clone()),
                writeback_place: None,
            })
            .collect();
        let function = runtime
            .functions
            .get(function)
            .cloned()
            .unwrap_or_else(|| child.finish_failed("the program has no such function"));
        child.begin();
        // The program's own code computes them, so they count.
        runtime.initialize_module_constants()?;
        let value = runtime
            .call_function(&function, None, args)?
            .value
            .into_result()?;
        match types.encode(&value, &types.result) {
            Ok(bytes) => child.finish_value(&bytes),
            Err(reason) => child.finish_failed(&reason),
        }
    }));
    let sink = Arc::new(|text: &str| {
        let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
    });
    match run_validated_entry(module, entry, Some(sink), Vec::new(), trusted_ffi) {
        Err(trap) => child.finish_trap(Trap::of(trap)),
        Ok(_) => child.finish_failed("the function ended without a value"),
    }
}
