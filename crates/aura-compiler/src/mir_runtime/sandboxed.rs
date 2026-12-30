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

/// Runs what a caller started this process for as its sandbox, and ends the
/// process. Returns in any other process, which can then use sandboxes
/// itself. A program calls it before it starts a thread.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn enter_sandbox() {
    use aura_runtime::sandbox::{child, wire::Target};

    let mut program = None;
    child::enter(|start, body| {
        let Target::Interpreted { arguments_len, .. } = &start.target else {
            return Ok(());
        };
        let (trusted_ffi, module) = serde_json::from_slice::<(bool, MirModule)>(
            body.get(*arguments_len..).unwrap_or_default(),
        )
        .map_err(|error| format!("cannot read the program: {error}"))?;
        // A library loads from anywhere, so it loads before the files are
        // held.
        load_foreign_libraries(&module.foreign_link).map_err(|error| error.message)?;
        program = Some((trusted_ffi, module));
        Ok(())
    });
    if let (Some(child), Some((trusted_ffi, module))) = (child::current(), program) {
        run_sandboxed_function(child, module, trusted_ffi);
    }
}

/// Other systems have no sandbox yet.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn enter_sandbox() {}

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
        Err(trap) => child.finish_trap(&Trap::of(trap)),
        Ok(_) => child.finish_failed("the function ended without a value"),
    }
}
