//! A hosted program built as a C library (ADR-0205).
//!
//! In place of `main`, the object defines:
//!
//! - one C function for each `export "C" def`, under its own name. It
//!   writes its arguments to a frame as Aura words and hands the frame and
//!   the export's body to the runtime, which runs the body as a task on the
//!   library's workers (see `aura_direct_library_call`);
//! - a setup function the runtime runs once before the first call: what a
//!   program's `main` does before it runs its entry;
//! - `<name>_init`, `<name>_shutdown`, `<name>_last_error` and
//!   `<name>_free`, which forward to the runtime.
use super::*;
use crate::ffi::{CCallback, FfiScalar};
use foreign::{CallbackText, EntryGuard};

/// The C signature of an exported function in a library, and whether it
/// returns text, or `None` when a parameter or the result has no C form.
pub(crate) fn export_signature(function: &MirFunction) -> Option<(CCallback, bool)> {
    let text_result = function.return_type == Type::named("str");
    let ty = Type::Function {
        params: function
            .params
            .iter()
            .map(|param| FunctionParamContract {
                name: param.name.clone(),
                ty: param.ty.clone(),
                passing: match param.passing {
                    MirReceiverKind::BorrowMut => ReceiverKind::BorrowMut,
                    _ => ReceiverKind::Value,
                },
                has_default: false,
                keyword_only: false,
            })
            .collect(),
        return_type: Box::new(match text_result {
            true => Type::Unit,
            false => function.return_type.clone(),
        }),
    };
    let mut callback = crate::mir_runtime::callback_signature(&ty)?;
    if text_result {
        callback.result = Some(FfiScalar::U64);
    }
    Some((callback, text_result))
}

/// The names of the functions every library defines besides its exports.
pub(crate) fn service_symbols(name: &str) -> [String; 4] {
    [
        format!("{name}_init"),
        format!("{name}_shutdown"),
        format!("{name}_last_error"),
        format!("{name}_free"),
    ]
}

impl NativeCodegen<'_> {
    /// Defines the setup, an entry and a body for each export, and the
    /// service functions of the library `name`.
    pub(super) fn define_library_entries(&mut self, name: &str) -> std::result::Result<(), String> {
        let setup_signature = Signature::new(CallConv::C);
        let setup = try_or_string_error!(
            self.module_backend()?.declare_function(
                &mangle_symbol("aura_library_setup"),
                Linkage::Local,
                &setup_signature
            ),
            "failed to declare the library setup: {}"
        );
        self.define_body(
            setup,
            &setup_signature,
            "library setup",
            |codegen, builder| {
                let block = builder.create_block();
                builder.switch_to_block(block);
                builder.seal_block(block);
                codegen.emit_runtime_setup(builder)?;
                builder.return_(&[]);
                Ok(())
            },
        )?;

        for export in self.module.foreign_link.exports.clone() {
            let function = self
                .module
                .functions
                .iter()
                .find(|function| function.name == export.function)
                .ok_or_else(|| {
                    format!(
                        "library build cannot find exported function `{}`",
                        export.function
                    )
                })?;
            let (callback, text_result) = export_signature(function).ok_or_else(|| {
                format!(
                    "library build cannot export `{}`: a parameter or the result has no C form",
                    export.function
                )
            })?;
            let (entry_signature, body_signature) = foreign::callback_signatures(&callback);
            let entry = try_or_string_error!(
                self.module_backend()?.declare_function(
                    &export.symbol,
                    Linkage::Export,
                    &entry_signature
                ),
                "failed to declare export `{}`: {}",
                export.symbol
            );
            let body = try_or_string_error!(
                self.module_backend()?.declare_function(
                    &mangle_symbol(&format!("{}_library_body", export.function)),
                    Linkage::Local,
                    &body_signature
                ),
                "failed to declare the body of export `{}`: {}",
                export.symbol
            );
            let target = self.functions[&export.function];
            let function_name = export.function.clone();
            self.define_body(
                body,
                &body_signature,
                &format!("library body for `{}`", export.symbol),
                |codegen, builder| {
                    let text = match callback.params.iter().any(|param| param.text) {
                        true => Some(CallbackText {
                            copy: codegen.runtime[RuntimeFn::FfiCallbackText],
                            name: string_data_id(
                                builder.module(),
                                &mut codegen.string_data,
                                function_name.as_bytes(),
                            )?,
                            name_length: function_name.len(),
                        }),
                        false => None,
                    };
                    let convert =
                        text_result.then(|| codegen.runtime[RuntimeFn::LibraryTextResult]);
                    foreign::emit_callback_body(builder, &callback, target, text, convert);
                    Ok(())
                },
            )?;
            self.define_body(
                entry,
                &entry_signature,
                &format!("export `{}`", export.symbol),
                |codegen, builder| {
                    codegen.emit_callback_entry(
                        builder,
                        &callback,
                        body,
                        EntryGuard::Library(setup),
                        text_result,
                    );
                    Ok(())
                },
            )?;
        }
        self.define_library_service(name, setup)
    }

    /// Defines `<name>_init`, `<name>_shutdown`, `<name>_last_error` and
    /// `<name>_free`.
    fn define_library_service(
        &mut self,
        name: &str,
        setup: FuncHandle,
    ) -> std::result::Result<(), String> {
        let [init, shutdown, last_error, free] = service_symbols(name);
        let mut signature = Signature::new(CallConv::C);
        signature.returns.push(types::I32);
        let runtime = self.runtime[RuntimeFn::LibraryInit];
        self.define_forwarder(&init, &signature, |builder| {
            let setup = builder.import_function(setup);
            let setup = builder.func_addr(types::I64, setup);
            let runtime = builder.import_function(runtime);
            builder.call(runtime, &[setup]).results
        })?;

        let runtime = self.runtime[RuntimeFn::LibraryShutdown];
        self.define_forwarder(&shutdown, &Signature::new(CallConv::C), |builder| {
            let runtime = builder.import_function(runtime);
            builder.call(runtime, &[]);
            Vec::new()
        })?;

        let mut signature = Signature::new(CallConv::C);
        signature.returns.push(types::I64);
        let runtime = self.runtime[RuntimeFn::LibraryLastError];
        self.define_forwarder(&last_error, &signature, |builder| {
            let runtime = builder.import_function(runtime);
            builder.call(runtime, &[]).results
        })?;

        let mut signature = Signature::new(CallConv::C);
        signature.params.push(types::I64);
        let runtime = self.runtime[RuntimeFn::LibraryFreeText];
        self.define_forwarder(&free, &signature, |builder| {
            let block = builder.current_block().expect("the forwarder's block");
            let text = builder.block_params(block)[0];
            let runtime = builder.import_function(runtime);
            builder.call(runtime, &[text]);
            Vec::new()
        })
    }

    /// Defines the exported C function `symbol`, whose body `call` emits
    /// and whose result it returns.
    fn define_forwarder(
        &mut self,
        symbol: &str,
        signature: &Signature,
        call: impl FnOnce(&mut dyn FunctionBackend) -> Vec<Val>,
    ) -> std::result::Result<(), String> {
        let id = try_or_string_error!(
            self.module_backend()?
                .declare_function(symbol, Linkage::Export, signature),
            "failed to declare `{}`: {}",
            symbol
        );
        self.define_body(id, signature, symbol, |_, builder| {
            let block = builder.create_block();
            builder.append_block_params_for_function_params(block);
            builder.switch_to_block(block);
            builder.seal_block(block);
            let results = call(builder);
            builder.return_(&results);
            Ok(())
        })
    }
}
