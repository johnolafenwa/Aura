//! WebAssembly exports use the freestanding word representation internally.
//! The outer signature follows the scalar C ABI, with i32 text offsets.
use super::*;
use crate::diag::Diagnostic;
use freestanding_values::TEXT_CLASS;

pub(super) fn roots(
    module: &mut MirModule,
    target: FreestandingTarget,
) -> Result<(), Vec<Diagnostic>> {
    let error = |message| vec![Diagnostic::coded("AU3101", message)];
    if module.top_level.is_some() {
        return Err(error(
            "WebAssembly requires explicit entry points; move top-level statements into a function",
        ));
    }
    if target == FreestandingTarget::Wasi {
        if !module.functions.iter().any(|f| {
            f.name == "main"
                && f.params.is_empty()
                && (f.return_type == Type::Unit || f.return_type == Type::named("int32"))
        }) {
            return Err(error("a WASI command needs main() returning None or int32"));
        }
        module.foreign_link.exports = vec![crate::package::ForeignExport {
            function: "main".into(),
            symbol: "aura_wasm_main".into(),
        }];
    } else if module.foreign_link.exports.is_empty() {
        return Err(error(
            "a WebAssembly library needs an export \"C\" def function",
        ));
    } else if module.foreign_link.exports.iter().any(|e| {
        e.symbol.starts_with("aura_")
            || matches!(
                e.symbol.as_str(),
                "memory" | "memcpy" | "memset" | "memmove"
            )
    }) {
        return Err(error(
            "rename the export; memory, memory routines and aura_ names are reserved",
        ));
    }
    Ok(())
}

fn hook(
    builder: &mut dyn FunctionBackend,
    name: &str,
    params: &[ScalarType],
    result: Option<ScalarType>,
    args: &[Val],
) -> Result<Vec<Val>, String> {
    let mut signature = Signature::new(CallConv::C);
    signature.params = params.to_vec();
    signature.returns = result.into_iter().collect();
    let id = builder
        .module()
        .declare_function(name, Linkage::Import, &signature)?;
    let id = builder.import_function(id);
    Ok(builder.call(id, args).results)
}

impl NativeCodegen<'_> {
    // WebAssembly links by exact function type, including indirect calls.
    pub(super) fn declare_wasm_hooks(&mut self) -> Result<(), String> {
        let backend = self.module_backend()?;
        let mut trap = Signature::new(CallConv::C);
        trap.params = vec![types::I64; 5];
        backend.declare_function(freestanding::TRAP_HOOK, Linkage::Import, &trap)?;
        for symbol in &freestanding_heap::HEAP_SYMBOLS[..3] {
            backend.declare_function(
                symbol.symbol,
                Linkage::Import,
                &freestanding_heap::heap_signature(symbol),
            )?;
        }
        Ok(())
    }

    pub(super) fn define_wasm_export(
        &mut self,
        function: &MirFunction,
        symbol: &str,
        target: FreestandingTarget,
    ) -> Result<(), String> {
        let text = Type::named(TEXT_CLASS);
        let mut abi = function.clone();
        for param in &mut abi.params {
            if param.passing == MirReceiverKind::BorrowMut {
                return Err(freestanding::refusal(format!(
                    "mutable parameter in export {symbol}"
                )));
            }
            if param.ty == text {
                param.ty = Type::named("uint32");
            }
        }
        if abi.return_type == text {
            abi.return_type = Type::named("uint32");
        }
        let callback = freestanding::export_signature(&abi)
            .ok_or_else(|| freestanding::refusal(format!("non-scalar export {symbol}")))?;
        let (mut signature, _) = foreign::callback_signatures(&callback);
        if target == FreestandingTarget::Wasi {
            signature.returns = vec![types::I32];
        }
        let id = self
            .module_backend()?
            .declare_function(symbol, Linkage::Export, &signature)?;
        let body = self.functions[&function.name];
        let borrows = self.module.borrowing.contains(&function.name);
        self.define_body(id, &signature, symbol, |_, builder| {
            let entry = builder.create_block();
            builder.append_block_params_for_function_params(entry);
            builder.switch_to_block(entry);
            builder.seal_block(entry);
            let mut words = vec![];
            let mut borrowed = vec![];
            for ((param, arg), original) in callback
                .params
                .iter()
                .zip(builder.block_params(entry))
                .zip(&function.params)
            {
                words.push(if original.ty == text {
                    if borrows && original.passing == MirReceiverKind::Borrow {
                        borrowed.push(arg);
                    }
                    hook(
                        builder,
                        "aura_wasm_input",
                        &[types::I32],
                        Some(types::I64),
                        &[arg],
                    )?[0]
                } else {
                    let scalar = foreign::foreign_scalar(param.scalar.ffi_type()).unwrap();
                    foreign::callback_word(builder, &scalar, arg)
                });
            }
            let body = builder.import_function(body);
            let results = builder.call(body, &words).results;
            for ptr in borrowed {
                hook(builder, "aura_wasm_free", &[types::I32], None, &[ptr])?;
            }
            if let Some(&ty) = signature.returns.first() {
                let result = if function.return_type == text {
                    hook(
                        builder,
                        "aura_wasm_output",
                        &[types::I64],
                        Some(types::I32),
                        &[results[0]],
                    )?[0]
                } else if function.return_type == Type::Unit {
                    builder.iconst(types::I32, 0)
                } else {
                    foreign::callback_narrow(builder, ty, results[0])
                };
                builder.return_(&[result]);
            } else {
                builder.return_(&[]);
            }
            Ok(())
        })
    }
}

impl FunctionCompiler<'_> {
    fn wasi_text(&mut self, operand: &Operand) -> Result<[Val; 2], String> {
        if let Operand::String(s) = operand {
            let (ptr, len) = self.string_constant(s.as_bytes())?;
            return Ok([ptr, len]);
        }
        let value = self.load_operand(operand)?;
        if !matches!(value.ty, DirectType::PlainClass(ref c) if c.class_name == TEXT_CLASS) {
            return Err(freestanding::refusal(
                "WASI expects text or a scalar".into(),
            ));
        }
        let block = value.values[0];
        let offset = self.builder.iconst(types::I64, 16);
        Ok([
            self.builder.iadd(block, offset),
            self.builder.load(types::I64, MemFlags::trusted(), block, 8),
        ])
    }

    pub(super) fn wasi_print(
        &mut self,
        kind: PrintKind,
        args: &[MirArg],
    ) -> Result<ValueRef, String> {
        let [arg] = args else {
            return Err("expected one print argument".into());
        };
        let (name, ty) = match kind {
            PrintKind::Int => ("aura_wasm_print_i64", types::I64),
            PrintKind::Uint64 => ("aura_wasm_print_u64", types::I64),
            PrintKind::Bool => ("aura_wasm_print_bool", types::I64),
            PrintKind::Float32 => ("aura_wasm_print_float32", types::F64),
            PrintKind::Float64 => ("aura_wasm_print_float", types::F64),
            PrintKind::Value => {
                let view = self.wasi_text(&arg.value)?;
                hook(
                    self.builder,
                    "aura_wasm_write",
                    &[types::I64; 2],
                    None,
                    &view,
                )?;
                return Ok(unit_value(self.builder));
            }
        };
        let word = self.load_operand(&arg.value)?.values[0];
        hook(self.builder, name, &[ty], None, &[word])?;
        Ok(unit_value(self.builder))
    }
}

pub(super) fn wasi_symbol(name: &str) -> Option<&'static str> {
    match name {
        "fs::exists" => Some("aura_wasm_fs_exists"),
        "sys::env" => Some("aura_wasm_env"),
        "sys::unix_time_ms" => Some("aura_wasm_unix_time_ms"),
        "sys::monotonic_time_ms" => Some("aura_wasm_monotonic_time_ms"),
        _ => None,
    }
}

impl FunctionCompiler<'_> {
    pub(super) fn wasi_host(
        &mut self,
        symbol: &str,
        args: &[MirArg],
        target: &DirectType,
    ) -> Result<ValueRef, String> {
        let words = match args {
            [] => vec![],
            [arg] => self.wasi_text(&arg.value)?.to_vec(),
            _ => return Err(format!("unexpected arguments to {symbol}")),
        };
        let mut values = hook(
            self.builder,
            symbol,
            &vec![types::I64; words.len()],
            Some(types::I64),
            &words,
        )?;
        if symbol == "aura_wasm_env" {
            // Optional text becomes a union tag followed by a text block.
            let DirectType::PlainClass(class) = target else {
                return Err("expected optional text from sys.env".into());
            };
            let text = i64::from(class.fields[1].name == "member_1");
            let missing = self.builder.icmp_imm(IntCC::Equal, values[0], 0);
            let none = self.builder.iconst(types::I64, 1 - text);
            let some = self.builder.iconst(types::I64, text);
            values.insert(0, self.builder.select(missing, none, some));
        }
        Ok(ValueRef {
            values,
            ty: target.clone(),
        })
    }
}
