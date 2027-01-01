use std::borrow::Cow;
#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::str;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration as StdDuration, Instant};

use crate::ast::{BinaryOp, UnaryOp};
use crate::builtin_modules::host_builtin_metadata;
use crate::call::BuiltinAssociatedFunction;
use crate::diag::{
    Diagnostic, Result, RuntimeCallFrame, RuntimeSourceSpan, RuntimeTaskFrame, Span,
};
use crate::ffi::{FfiError, FfiSignature, FfiType, FfiValue};
use crate::integer::{
    IntegerKind, IntegerPowerError, IntegerRepresentation, IntegerShiftError, IntegerValue,
};
use crate::json_codec;
use crate::list_field_sort;
use crate::list_sort;
use crate::mir::{
    CallTarget, CleanupAction, CleanupCallee, Instruction, ManagerExitResult, MethodDispatch,
    MirArg, MirClass, MirExternCall, MirExternParam, MirFormatPart, MirFunction, MirMethod,
    MirModule, MirParam, MirReceiverKind, MirTraitImpl, Operand, Rvalue, Terminator,
    MIR_LOOP_SAFEPOINT_INTERVAL,
};
use crate::randomness::{self, SecureRandomError};
use crate::runtime_ops::{
    builtin_function_for_name, builtin_member_for_receiver, ArgDefault, FunctionOp, RuntimeOp,
    StrOp, ASSIGN_MEMBER, ASSIGN_WORDS_MEMBER, FIELD_ORDER_MEMBER, INDEX_MEMBER, PERMUTE_MEMBER,
    SELECT_MEMBER, SELECT_WORDS_MEMBER, SLICE_STEP_MEMBER, SORT_BY_KEYS_MEMBER, SORT_MEMBER,
    UPDATE_WORDS_MEMBER,
};
use crate::runtime_value::{
    append_string_checked, captured_value, cast_numeric_value, catch_lightweight_task_failure,
    claim_task_result_observations, clone_json_codec_source, concat_text_checked,
    decode_process_restart_policy, decode_process_stdio, divmod_numeric_values,
    duration_to_host_timer, duration_to_milliseconds, duration_to_seconds,
    evaluate_bytes_host_builtin_ref, evaluate_host_builtin_with_program_args,
    evaluate_string_to_bytes_host_ref, evaluate_unsafe_host_builtin_with_program_args,
    float_floor_divmod, float_power, flush_buffered_files, format_runtime_value_with,
    generator_yield, host_process_args, io_error, io_read_line, json_array_metadata_is_exact,
    json_dump_error_to_diagnostic, json_int_metadata_is_exact, json_object_metadata_is_exact,
    json_parse_owned_to_runtime, lookup_found, lookup_missing, manager_exit_failure_note,
    nominal_runtime_base_name, optional_absent, optional_bytes_value, optional_present,
    optional_str_value, optional_value, poll_cancellation, poll_ready, poll_unavailable,
    prepare_json_codec_source, process_error_cancelled, process_error_io, process_error_no_command,
    process_error_spawn, process_error_timed_out, process_exit_status, process_stdio_inherit,
    process_stdio_null, process_stdio_pipe, process_supervisor_event_failed,
    process_supervisor_wait_cancelled, process_supervisor_wait_event,
    process_supervisor_wait_timed_out, process_wait_cancelled, process_wait_exited,
    process_wait_failed, process_wait_timed_out, queue_receive_cancelled, queue_receive_closed,
    queue_receive_item, queue_receive_timed_out, read_file_limited,
    recv_for_registered_producers_iteration, recv_for_task_group_iteration, render_float,
    render_float32, result_err, result_ok, round_numeric_value, run_blocking_io,
    run_lightweight_root_task, runtime_value_to_json, select_runtime_values, send_error_cancelled,
    send_error_closed, send_error_full, send_error_timed_out, sleep_with_runtime_scheduler,
    slice_string_owned, slice_text_step, slice_vec_owned, slice_vec_owned_step,
    spawn_lightweight_task, spawn_lightweight_task_with_result_repeatability_registered,
    spawn_lightweight_task_with_stack_and_result_repeatability_registered,
    task_group_cleanup_should_cancel, task_result_cancelled, task_result_error, task_result_ready,
    task_result_timed_out, try_array_buffer, try_clone_array_containing_value, wait_all_cancelled,
    wait_all_error, wait_all_ready, wait_all_timed_out, wait_any_cancelled, wait_any_error,
    wait_any_ready, wait_any_timed_out, wait_for_runtime_scheduler,
    yield_now_with_runtime_scheduler, ArrayBinaryOp, ArrayDType, ArrayReduction, ArrayValue,
    CancellationContext, ChannelValue, ClosureCaptureValue, ClosureEnvironment, DictEntries,
    EnumVariantValue, FfiHandleValue, FileValue, FloatPowerWidth, FunctionValue, GeneratorValue,
    HttpExchangeValue, HttpListenerValue, InstanceValue, IntegerArithmeticMode, MapValue,
    ProcessChildValue, ProcessChildWaitStatus, ProcessCompletedValue, ProcessPipeValue,
    ProcessSupervisorValue, ProcessSupervisorWaitStatus, RangeValue, RecvValueResult, RngValue,
    RunOutput, RuntimeName, RuntimeSchedulerWakeReason, SendValueError, SetElements, SetValue,
    TaskCancelledSignal, TaskGroupValue, TaskValue, TaskWaitStatus, TcpListenerValue,
    TcpStreamValue, TlsListenerValue, TlsStreamValue, TraitObjectValue, TupleValue,
    UdpDatagramValue, UdpSocketValue, UnixListenerValue, UnixStreamValue, Value, VecValue,
    WebSocketListenerValue, WebSocketValue, INTERPRETED_GENERATOR_STACK_BYTES,
    NANOS_PER_MILLISECOND, NANOS_PER_MINUTE, NANOS_PER_SECOND,
};
use crate::sema::{substitute_type, Type};
use crate::text_methods;
use aura_runtime::array_views::{ArrayAxisSelection, ARRAY_SELECTION_INLINE_WORDS};

const MIR_FLOOR_DIVISION_OPERANDS_ERROR: &str =
    "MIR floor division requires matching numeric operands";

macro_rules! io_timeout_or_return {
    ($value:expr, $label:expr) => {
        match expect_io_optional_timeout($value, $label) {
            Ok(timeout) => timeout,
            Err(error) => return Ok(result_err(error)),
        }
    };
}

mod const_eval;
mod const_memory;
pub(crate) use const_eval::evaluate_constants;

pub type StdoutSink = Arc<dyn Fn(&str) + Send + Sync + 'static>;

pub fn run(module: &MirModule) -> Result<RunOutput> {
    run_with_stdout_sink(module, None)
}

pub(crate) fn run_trusted(module: &MirModule) -> Result<RunOutput> {
    run_with_stdout_sink_trusted(module, None)
}

pub fn run_with_stdout_sink(
    module: &MirModule,
    stdout_sink: Option<StdoutSink>,
) -> Result<RunOutput> {
    run_with_stdout_sink_and_program_args(module, stdout_sink, Vec::new())
}

pub(crate) fn run_with_stdout_sink_trusted(
    module: &MirModule,
    stdout_sink: Option<StdoutSink>,
) -> Result<RunOutput> {
    run_with_stdout_sink_and_program_args_trusted(module, stdout_sink, Vec::new())
}

pub fn run_with_stdout_sink_and_program_args(
    module: &MirModule,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    run_entry_with_stdout_sink_and_program_args(module, None, stdout_sink, program_args)
}

pub(crate) fn run_with_stdout_sink_and_program_args_trusted(
    module: &MirModule,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    run_entry_with_stdout_sink_and_program_args_trusted(module, None, stdout_sink, program_args)
}

/// Runs `module`, entering at `entry` instead of its ordinary entry point.
///
/// `entry` names a parameterless top-level function. It exists so a test runner
/// can execute one `def test_*()` at a time through exactly the same runtime,
/// scheduler, and trap handling an ordinary run uses, rather than a parallel
/// execution path that could diverge.
pub fn run_entry_with_stdout_sink_and_program_args(
    module: &MirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    reject_untrusted_extern_calls(module, entry)?;
    let mut module = module.clone();
    // Hand-built MIR may still spell resolved operations as named or member
    // calls. Resolve them as the native emitter does, so both boundaries
    // validate and run the same form.
    crate::mir::resolve_runtime_ops(&mut module);
    reject_untrusted_extern_calls(&module, entry)?;
    run_resolved_entry(module, entry, stdout_sink, program_args, false)
}

pub(crate) fn run_entry_with_stdout_sink_and_program_args_trusted(
    module: &MirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    let mut module = module.clone();
    // Hand-built MIR may still spell resolved operations as named or member
    // calls. Resolve them as the native emitter does, so both boundaries
    // validate and run the same form.
    crate::mir::resolve_runtime_ops(&mut module);
    run_resolved_entry(module, entry, stdout_sink, program_args, true)
}

/// Runs a module `lower_implicit` just made. Lowering already resolved its
/// runtime ops and bound their arguments, so this skips doing it again.
/// Runs `entry` of a module that [`validate_interpreter_module`] already
/// accepted: a checked module is validated once, when it is built, rather
/// than again on every entry it runs (each test of a file is one entry).
pub(crate) fn run_lowered_entry(
    module: &MirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    run_validated_entry(module.clone(), entry, stdout_sink, program_args, true)
}

fn run_resolved_entry(
    module: MirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
    trusted_ffi: bool,
) -> Result<RunOutput> {
    validate_interpreter_module(&module)?;
    run_validated_entry(module, entry, stdout_sink, program_args, trusted_ffi)
}

/// Checks that `module` keeps the loan, ownership and check rules the
/// interpreter relies on.
pub(crate) fn validate_interpreter_module(module: &MirModule) -> Result<()> {
    crate::mir::validate_for_interpreter(module).map_err(|error| match error {
        crate::mir::BoundaryError::LoanFlow(error) => {
            Diagnostic::coded("AU4001", format!("invalid MIR loan flow: {error}"))
        }
        crate::mir::BoundaryError::Ownership(error) => {
            Diagnostic::coded("AU4001", format!("invalid MIR ownership: {error}"))
        }
        crate::mir::BoundaryError::Checks(error) => {
            Diagnostic::coded("AU4001", format!("invalid MIR checks: {error}"))
        }
    })
}

fn run_validated_entry(
    module: MirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
    trusted_ffi: bool,
) -> Result<RunOutput> {
    crate::runtime_config::validate_runtime_configuration()?;
    load_foreign_libraries(&module.foreign_link)?;
    let entry = entry.map(|name| name.to_string());
    let program_args = Arc::new(program_args);
    let handle = match thread::Builder::new()
        .stack_size(MIR_RUNTIME_STACK_SIZE)
        .spawn(move || {
            // A program with no tasks runs on this thread's own stack.
            let _stack_bounds =
                crate::runtime_value::enter_thread_stack_bounds(MIR_RUNTIME_STACK_SIZE);
            let result = panic::catch_unwind(AssertUnwindSafe(move || {
                let stdout = Arc::new(Mutex::new(String::new()));
                let task_stdout = stdout.clone();
                let task_stdout_sink = stdout_sink.clone();
                let task_entry = entry.clone();
                let value_result = if module_uses_lightweight_tasks(&module) {
                    crate::runtime_value::set_root_task_stack_size(MIR_RUNTIME_STACK_SIZE);
                    run_lightweight_root_task(move || {
                        let mut runtime = MirRuntime::new_with_stdout_sink_and_program_args(
                            module,
                            task_stdout,
                            task_stdout_sink,
                            CancellationContext::default(),
                            program_args,
                            trusted_ffi,
                        );
                        runtime.raw_memory_allowed = trusted_ffi;
                        runtime.run_entry(task_entry.as_deref())
                    })
                } else {
                    let mut runtime = MirRuntime::new_with_stdout_sink_and_program_args(
                        module,
                        task_stdout,
                        task_stdout_sink,
                        CancellationContext::default(),
                        program_args,
                        trusted_ffi,
                    );
                    runtime.raw_memory_allowed = trusted_ffi;
                    catch_lightweight_task_failure(|| runtime.run_entry(entry.as_deref()))
                };
                let rendered_stdout = lock_stdout(&stdout).clone();
                match value_result {
                    Ok(value) => Ok(RunOutput {
                        value,
                        stdout: rendered_stdout,
                    }),
                    Err(error) => Err(error.with_partial_stdout(rendered_stdout)),
                }
            }));
            match result {
                Ok(result) => result,
                Err(_) => Err(Diagnostic::new(
                    "Aura MIR runtime panicked while executing the program",
                )),
            }
        }) {
        Ok(handle) => handle,
        Err(error) => {
            return Err(Diagnostic::coded(
                "AU4001",
                format!("failed to start MIR runtime thread: {}", error),
            ));
        }
    };
    let result = match handle.join() {
        Ok(result) => result.map_err(Diagnostic::into_runtime_trap),
        Err(payload) => std::panic::resume_unwind(payload),
    };
    crate::runtime_value::representation_stats::report_if_requested("mir");
    result
}

/// Loads the libraries a package-checked program links, so its extern
/// calls find their symbols here as they do in a built program.
fn load_foreign_libraries(plan: &crate::package::ForeignLinkPlan) -> Result<()> {
    crate::ffi::load_libraries(&plan.libraries, &plan.library_paths, &plan.frameworks)
        .map_err(|error| Diagnostic::coded("AU4005", format!("cannot start the program: {error}")))
}

fn is_mem_symbol(name: &str) -> bool {
    name.starts_with("mem::")
}

fn untrusted_mem_runtime_op(op: RuntimeOp) -> Option<&'static str> {
    match op {
        RuntimeOp::Host(builtin) if is_mem_symbol(builtin.name()) => Some(builtin.name()),
        _ => None,
    }
}

fn untrusted_ffi_in_operand(operand: &Operand) -> Option<&str> {
    match operand {
        Operand::Function { name, .. } if is_mem_symbol(name) => Some(name.as_str()),
        Operand::Place(_)
        | Operand::MovePlace(_)
        | Operand::Function { .. }
        | Operand::Int(_)
        | Operand::Duration(_)
        | Operand::Float(_)
        | Operand::Bool(_)
        | Operand::String(_)
        | Operand::Unit
        | Operand::Default(_) => None,
    }
}

fn untrusted_ffi_in_method_dispatch(dispatch: &MethodDispatch) -> Option<&str> {
    match dispatch {
        MethodDispatch::Static { function } if is_mem_symbol(function) => Some(function.as_str()),
        MethodDispatch::Runtime(op) => untrusted_mem_runtime_op(*op),
        MethodDispatch::Union(arms) => arms.iter().find_map(untrusted_ffi_in_method_dispatch),
        MethodDispatch::Candidates { candidates, .. } => candidates.iter().find_map(|candidate| {
            is_mem_symbol(&candidate.function).then_some(candidate.function.as_str())
        }),
        MethodDispatch::Static { .. } | MethodDispatch::Nothing | MethodDispatch::UnionClone => {
            None
        }
    }
}

fn untrusted_ffi_in_rvalue(value: &Rvalue) -> Option<&str> {
    match value {
        Rvalue::Use(operand)
        | Rvalue::CallableAdapt { value: operand, .. }
        | Rvalue::TraitObject { value: operand, .. }
        | Rvalue::TraitObjectHolds { value: operand, .. }
        | Rvalue::TraitObjectTake { value: operand, .. }
        | Rvalue::UnionInject { value: operand, .. }
        | Rvalue::NoneTest { value: operand }
        | Rvalue::Unary { value: operand, .. }
        | Rvalue::Cast { value: operand, .. }
        | Rvalue::TupleElement { tuple: operand, .. }
        | Rvalue::VariantPayload {
            scrutinee: operand, ..
        }
        | Rvalue::Member {
            object: operand, ..
        } => untrusted_ffi_in_operand(operand),
        Rvalue::Try { value, from, .. } => untrusted_ffi_in_operand(value)
            .or_else(|| from.as_deref().filter(|name| is_mem_symbol(name))),
        Rvalue::ModuleConstant { initializer, .. } => {
            is_mem_symbol(initializer).then_some(initializer.as_str())
        }
        Rvalue::Closure {
            function, captures, ..
        } => is_mem_symbol(function)
            .then_some(function.as_str())
            .or_else(|| {
                captures
                    .iter()
                    .find_map(|capture| untrusted_ffi_in_operand(&capture.value))
            }),
        Rvalue::FormatString { parts } => parts
            .iter()
            .flat_map(MirFormatPart::operands)
            .find_map(untrusted_ffi_in_operand),
        Rvalue::StartTask {
            stack_size,
            task_group,
            function,
            args,
            ..
        } => stack_size
            .as_ref()
            .and_then(untrusted_ffi_in_operand)
            .or_else(|| untrusted_ffi_in_operand(task_group))
            .or_else(|| untrusted_ffi_in_operand(function))
            .or_else(|| {
                args.iter()
                    .find_map(|arg| untrusted_ffi_in_operand(&arg.value))
            }),
        Rvalue::Binary { left, right, .. } => {
            untrusted_ffi_in_operand(left).or_else(|| untrusted_ffi_in_operand(right))
        }
        Rvalue::Call { callee, args, .. } => {
            let target = match callee {
                CallTarget::Extern(call) => Some(call.symbol.as_str()),
                CallTarget::Name(name) if is_mem_symbol(name) => Some(name.as_str()),
                CallTarget::Name(_) => None,
                CallTarget::Value(operand) => untrusted_ffi_in_operand(operand),
                CallTarget::Member {
                    object, dispatch, ..
                }
                | CallTarget::TraitMember {
                    object, dispatch, ..
                } => untrusted_ffi_in_operand(object)
                    .or_else(|| dispatch.as_ref().and_then(untrusted_ffi_in_method_dispatch)),
                CallTarget::Runtime { op, receiver, .. } => untrusted_mem_runtime_op(*op)
                    .or_else(|| receiver.as_ref().and_then(untrusted_ffi_in_operand)),
            };
            target.or_else(|| {
                args.iter()
                    .find_map(|arg| untrusted_ffi_in_operand(&arg.value))
            })
        }
        Rvalue::VecLiteral { elements, .. }
        | Rvalue::TupleLiteral { elements, .. }
        | Rvalue::SetLiteral { elements, .. }
        | Rvalue::EnumVariant {
            payloads: elements, ..
        } => elements.iter().find_map(untrusted_ffi_in_operand),
        Rvalue::MapLiteral { entries, .. } => entries.iter().find_map(|entry| {
            untrusted_ffi_in_operand(&entry.key).or_else(|| untrusted_ffi_in_operand(&entry.value))
        }),
        Rvalue::Construct { fields, .. } => fields
            .iter()
            .find_map(|field| untrusted_ffi_in_operand(&field.value)),
        // Raw pointer reads, writes and field addresses are raw memory.
        Rvalue::CPointerAccess { .. } => Some("mem::pointer_access"),
        Rvalue::CFieldAddress { .. } => Some("mem::field_address"),
        Rvalue::ModuleStore { value, .. } => untrusted_ffi_in_operand(value),
        Rvalue::ModuleLoad { .. }
        | Rvalue::ModuleAddress { .. }
        | Rvalue::UnionTagTest { .. }
        | Rvalue::UnionTakePayload { .. }
        | Rvalue::TupleTakeElement { .. } => None,
    }
}

fn untrusted_ffi_in_terminator(terminator: &Terminator) -> Option<&str> {
    match terminator {
        Terminator::Return(operand)
        | Terminator::Branch {
            condition: operand, ..
        }
        | Terminator::ForRange {
            iterable: operand, ..
        }
        | Terminator::Match {
            scrutinee: operand, ..
        } => untrusted_ffi_in_operand(operand),
        Terminator::AssertFail {
            message, captures, ..
        } => message
            .as_ref()
            .and_then(untrusted_ffi_in_operand)
            .or_else(|| {
                captures
                    .iter()
                    .find_map(|capture| untrusted_ffi_in_operand(&capture.value))
            }),
        Terminator::Goto(_) | Terminator::Unreachable => None,
    }
}

fn untrusted_ffi_diagnostic(symbol: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4001",
        format!(
            "public MIR execution rejects the untrusted FFI or raw memory reference `{symbol}`; FFI and `mem` must be authorized by a manifest-rooted package with `[package] allow_ffi = true` and executed through a path-based API"
        ),
    )
    .into_runtime_trap()
}

fn reject_untrusted_extern_calls(module: &MirModule, entry: Option<&str>) -> Result<()> {
    if module.foreign_link.asm_arch.is_some() {
        return Err(Diagnostic::coded(
            "AU2090",
            "machine assembly requires freestanding native code",
        ));
    }
    // Loading a library runs its initializers, so only MIR lowered from a
    // package whose manifest opted in may name one.
    if !module.foreign_link.is_empty() {
        return Err(Diagnostic::coded(
            "AU4001",
            "MIR that names native libraries can run only through a package-checked path API",
        ));
    }
    if let Some(entry_name) = entry.filter(|name| is_mem_symbol(name)) {
        return Err(untrusted_ffi_diagnostic(entry_name));
    }
    for constant in &module.constants {
        if is_mem_symbol(&constant.initializer) {
            return Err(untrusted_ffi_diagnostic(&constant.initializer));
        }
    }
    for class in &module.classes {
        for method in &class.methods {
            if is_mem_symbol(&method.function_name) {
                return Err(untrusted_ffi_diagnostic(&method.function_name));
            }
        }
    }
    for trait_impl in &module.trait_impls {
        for method in &trait_impl.methods {
            if is_mem_symbol(&method.function_name) {
                return Err(untrusted_ffi_diagnostic(&method.function_name));
            }
        }
    }
    let symbol = module
        .functions
        .iter()
        .chain(module.top_level.iter())
        .find_map(|function| {
            if is_mem_symbol(&function.name) {
                return Some(function.name.as_str());
            }
            if let Some(default_fn) = function
                .params
                .iter()
                .filter_map(|param| param.default_function.as_deref())
                .find(|name| is_mem_symbol(name))
            {
                return Some(default_fn);
            }
            function.blocks.iter().find_map(|block| {
                block
                    .instructions
                    .iter()
                    .find_map(|instruction| match instruction {
                        Instruction::Assign { value, .. }
                        | Instruction::WriteLoan { value, .. } => untrusted_ffi_in_rvalue(value),
                        Instruction::Eval { value }
                        | Instruction::BeginElementLoan {
                            selector: value, ..
                        }
                        | Instruction::ReborrowElement {
                            selector: value, ..
                        } => untrusted_ffi_in_operand(value),
                        Instruction::PushCleanup {
                            callee: Some(callee),
                            ..
                        } => match callee {
                            CleanupCallee::Method { function } if is_mem_symbol(function) => {
                                Some(function.as_str())
                            }
                            CleanupCallee::Runtime(op) => untrusted_mem_runtime_op(*op),
                            CleanupCallee::Method { .. }
                            | CleanupCallee::CloseTaskGroup
                            | CleanupCallee::Nothing => None,
                        },
                        Instruction::InlineAsm { .. } => Some("asm"),
                        Instruction::Safepoint
                        | Instruction::ProofStep(_)
                        | Instruction::SourceLocation { .. }
                        | Instruction::ArmDrop { .. }
                        | Instruction::EndOwner { .. }
                        | Instruction::SourceName { .. }
                        | Instruction::Retain { .. }
                        | Instruction::Release { .. }
                        | Instruction::Lend { .. }
                        | Instruction::EndLend { .. }
                        | Instruction::IndexInRange { .. }
                        | Instruction::BeginLoan { .. }
                        | Instruction::BeginReturnedLoan { .. }
                        | Instruction::Reborrow { .. }
                        | Instruction::ReadLoan { .. }
                        | Instruction::EndLoan { .. }
                        | Instruction::ReturnLoan { .. }
                        | Instruction::PushCleanup { callee: None, .. }
                        | Instruction::PopCleanup { .. } => None,
                    })
                    .or_else(|| untrusted_ffi_in_terminator(&block.terminator))
            })
        });

    match symbol {
        Some(symbol) => Err(untrusted_ffi_diagnostic(symbol)),
        None => Ok(()),
    }
}

fn module_uses_lightweight_tasks(module: &MirModule) -> bool {
    module
        .functions
        .iter()
        .chain(module.top_level.iter())
        // Runtime-provided declarations receive forwarding MIR bodies so
        // first-class builtin values dispatch through the same implementation
        // as direct calls. Those wrappers are not source reachability: in
        // particular, the always-present `process::run` wrapper must not force
        // every otherwise-synchronous program onto a 768 KiB task stack. A
        // user function named like a builtin, such as `set`, is source.
        .filter(|function| {
            !(crate::mir::is_builtin_wrapper(function)
                && crate::mir::has_runtime_named_function(&function.name))
        })
        .any(function_uses_lightweight_tasks)
}

fn function_uses_lightweight_tasks(function: &MirFunction) -> bool {
    function.blocks.iter().any(|block| {
        block
            .instructions
            .iter()
            .any(|instruction| match instruction {
                Instruction::Assign { value, .. } => rvalue_uses_lightweight_tasks(value),
                Instruction::InlineAsm { .. } => false,
                Instruction::Safepoint
                | Instruction::ProofStep(_)
                | Instruction::SourceLocation { .. }
                | Instruction::ArmDrop { .. }
                | Instruction::EndOwner { .. }
                | Instruction::SourceName { .. }
                | Instruction::Retain { .. }
                | Instruction::Release { .. }
                | Instruction::Lend { .. }
                | Instruction::EndLend { .. }
                | Instruction::IndexInRange { .. }
                | Instruction::BeginLoan { .. }
                | Instruction::BeginElementLoan { .. }
                | Instruction::BeginReturnedLoan { .. }
                | Instruction::Reborrow { .. }
                | Instruction::ReborrowElement { .. }
                | Instruction::ReadLoan { .. }
                | Instruction::WriteLoan { .. }
                | Instruction::EndLoan { .. }
                | Instruction::ReturnLoan { .. }
                | Instruction::Eval { .. }
                | Instruction::PushCleanup { .. }
                | Instruction::PopCleanup { .. } => false,
            })
    })
}

fn rvalue_uses_lightweight_tasks(value: &Rvalue) -> bool {
    matches!(value, Rvalue::StartTask { .. })
        || matches!(
            value,
            Rvalue::Call {
                callee: CallTarget::Name(name),
                ..
            } if name == "process::run"
        )
        || matches!(
            value,
            Rvalue::Call {
                callee: CallTarget::Runtime {
                    op: RuntimeOp::Function(FunctionOp::ProcessRun),
                    ..
                },
                ..
            }
        )
        || rvalue_materializes_process_run(value)
}

fn operand_is_process_run_function(operand: &Operand) -> bool {
    matches!(
        operand,
        Operand::Function { name, .. } if name == "process::run"
    )
}

fn args_materialize_process_run(args: &[MirArg]) -> bool {
    args.iter()
        .any(|argument| operand_is_process_run_function(&argument.value))
}

fn rvalue_materializes_process_run(value: &Rvalue) -> bool {
    match value {
        Rvalue::UnionTagTest { .. }
        | Rvalue::UnionTakePayload { .. }
        | Rvalue::NoneTest { .. }
        | Rvalue::TraitObjectHolds { .. } => false,
        Rvalue::Use(value)
        | Rvalue::CallableAdapt { value, .. }
        | Rvalue::TraitObject { value, .. }
        | Rvalue::TraitObjectTake { value, .. }
        | Rvalue::UnionInject { value, .. }
        | Rvalue::Unary { value, .. }
        | Rvalue::Cast { value, .. }
        | Rvalue::Try { value, .. }
        | Rvalue::TupleElement { tuple: value, .. }
        | Rvalue::VariantPayload {
            scrutinee: value, ..
        }
        | Rvalue::Member { object: value, .. } => operand_is_process_run_function(value),
        Rvalue::Closure { captures, .. } => captures
            .iter()
            .any(|capture| operand_is_process_run_function(&capture.value)),
        Rvalue::FormatString { parts } => parts
            .iter()
            .flat_map(crate::mir::MirFormatPart::operands)
            .any(operand_is_process_run_function),
        // `rvalue_uses_lightweight_tasks` recognizes every `StartTask` before
        // consulting this recursive materialization helper. Inspecting its
        // operands here was therefore unreachable, and obscured the simpler
        // contract: starting any task already requires the scheduler.
        Rvalue::StartTask { .. } => false,
        Rvalue::Binary { left, right, .. } => {
            operand_is_process_run_function(left) || operand_is_process_run_function(right)
        }
        Rvalue::Call { callee, args, .. } => {
            let callee_materializes = match callee {
                CallTarget::Name(_) | CallTarget::Extern(_) => false,
                CallTarget::Value(value) => operand_is_process_run_function(value),
                CallTarget::Member { object, .. } | CallTarget::TraitMember { object, .. } => {
                    operand_is_process_run_function(object)
                }
                CallTarget::Runtime { receiver, .. } => receiver
                    .as_ref()
                    .is_some_and(operand_is_process_run_function),
            };
            callee_materializes || args_materialize_process_run(args)
        }
        Rvalue::VecLiteral { elements, .. }
        | Rvalue::TupleLiteral { elements, .. }
        | Rvalue::SetLiteral { elements, .. }
        | Rvalue::EnumVariant {
            payloads: elements, ..
        } => elements.iter().any(operand_is_process_run_function),
        Rvalue::MapLiteral { entries, .. } => entries.iter().any(|entry| {
            operand_is_process_run_function(&entry.key)
                || operand_is_process_run_function(&entry.value)
        }),
        Rvalue::Construct { fields, .. } => fields
            .iter()
            .any(|field| operand_is_process_run_function(&field.value)),
        Rvalue::CPointerAccess { .. } => false,
        Rvalue::CFieldAddress { .. } => false,
        Rvalue::ModuleStore { value, .. } => operand_is_process_run_function(value),
        Rvalue::ModuleLoad { .. } | Rvalue::ModuleAddress { .. } => false,
        Rvalue::TupleTakeElement { .. } | Rvalue::ModuleConstant { .. } => false,
    }
}

fn lock_stdout(stdout: &Arc<Mutex<String>>) -> std::sync::MutexGuard<'_, String> {
    match stdout.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub fn run_serialized_mir(mir_json: &[u8], source_path: &str, source: &str) -> Result<RunOutput> {
    let module = deserialize_runtime_module(mir_json)?;
    validate_runtime_module_complexity(&module).map_err(Diagnostic::into_runtime_trap)?;
    let _ = source_path;
    let _ = source;
    run_with_stdout_sink_and_program_args(&module, None, host_process_args())
}

fn deserialize_runtime_module(mir_json: &[u8]) -> Result<MirModule> {
    let mut module = match serde_json::from_slice::<MirModule>(mir_json) {
        Ok(module) => module,
        Err(error) => {
            return Err(Diagnostic::coded(
                "AU4001",
                format!("failed to deserialize embedded MIR: {}", error),
            ))
        }
    };
    // Embedded MIR from another compiler build, or written by hand, may
    // still spell resolved operations as member calls.
    crate::mir::resolve_runtime_ops(&mut module);
    Ok(module)
}

/// The call frames a trap keeps from each end of a deeper call chain.
const TRACE_FRAMES_PER_END: usize = 128;
/// Writable coroutine stack the interpreter requires before entering another
/// Aura call, so an exhausted task stack becomes a diagnostic instead of a
/// guard-page fault. It must exceed the stack one call transition consumes
/// between two consecutive probes, which is a property of the interpreter's
/// own frames and therefore of the build profile: an unoptimized build gives
/// every local its own slot and measures 172-187 KiB per transition, an
/// optimized build far less. The reserve must also stay below the first-call
/// headroom of the 256 KiB opt-in minimum stack, or that stack could never
/// run a single call. `runtime_value_task_stack_tests` measures both bounds
/// under whichever profile runs the suite.
pub(crate) const TASK_STACK_HEADROOM_RESERVE: usize = if cfg!(debug_assertions) {
    224 * 1024
} else {
    128 * 1024
};
/// The stack the interpreter reserves for the program's entry: the thread
/// of a program with no tasks, and the root task's coroutine otherwise. An
/// interpreted call takes about 11 KiB in an optimized build, so this holds
/// about 20,000 nested calls. The pages are committed as they are used.
pub(crate) const MIR_RUNTIME_STACK_SIZE: usize = 256 * 1024 * 1024;
const MAX_RUNTIME_BLOCKS: usize = 1_000_000;
const MAX_RUNTIME_INSTRUCTIONS: usize = 1_000_000;
const MAX_RUNTIME_TERMINATOR_ARMS: usize = 1_000_000;
const MAX_RUNTIME_LOAN_PROJECTIONS: usize = 100_000;
const MAX_RUNTIME_LOAN_PATH_BYTES: usize = 1 << 20;

#[derive(Clone, Copy)]
struct RuntimeModuleLimits {
    max_blocks: usize,
    max_instructions: usize,
    max_terminator_arms: usize,
}

const DEFAULT_RUNTIME_MODULE_LIMITS: RuntimeModuleLimits = RuntimeModuleLimits {
    max_blocks: MAX_RUNTIME_BLOCKS,
    max_instructions: MAX_RUNTIME_INSTRUCTIONS,
    max_terminator_arms: MAX_RUNTIME_TERMINATOR_ARMS,
};

#[derive(Clone, Copy, Debug, Default)]
struct RuntimeLoanExpansion {
    alternatives: usize,
    path_bytes: usize,
}

fn runtime_append_loan_projection(
    base: RuntimeLoanExpansion,
    projection: &str,
) -> RuntimeLoanExpansion {
    RuntimeLoanExpansion {
        alternatives: base.alternatives,
        path_bytes: base.path_bytes.saturating_add(
            base.alternatives.saturating_mul(
                ((!projection.is_empty()) as usize).saturating_add(projection.len()),
            ),
        ),
    }
}

fn runtime_returned_loan_expansion(
    base: RuntimeLoanExpansion,
    projections: &[String],
) -> RuntimeLoanExpansion {
    let projections = projections
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let projection_count = projections.len();
    let projection_bytes = projections.iter().fold(0usize, |total, projection| {
        total.saturating_add(((!projection.is_empty()) as usize).saturating_add(projection.len()))
    });
    RuntimeLoanExpansion {
        alternatives: base.alternatives.saturating_mul(projection_count),
        path_bytes: base
            .path_bytes
            .saturating_mul(projection_count)
            .saturating_add(base.alternatives.saturating_mul(projection_bytes)),
    }
}

fn runtime_loan_expansion_for_name<'a>(
    name: &'a str,
    definitions: &BTreeMap<&'a str, Vec<&'a Instruction>>,
    memo: &mut BTreeMap<&'a str, RuntimeLoanExpansion>,
    visiting: &mut BTreeSet<&'a str>,
) -> RuntimeLoanExpansion {
    if let Some(expansion) = memo.get(name) {
        return *expansion;
    }
    if visiting.len() >= 256 {
        return RuntimeLoanExpansion {
            alternatives: crate::mir::MAX_VALIDATED_LOAN_ALTERNATIVES.saturating_add(1),
            path_bytes: crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES.saturating_add(1),
        };
    }
    if !visiting.insert(name) {
        return RuntimeLoanExpansion {
            alternatives: crate::mir::MAX_VALIDATED_LOAN_ALTERNATIVES.saturating_add(1),
            path_bytes: crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES.saturating_add(1),
        };
    }
    let mut maximum = RuntimeLoanExpansion {
        alternatives: 1,
        path_bytes: name.len(),
    };
    if let Some(candidates) = definitions.get(name) {
        maximum = RuntimeLoanExpansion::default();
        for instruction in candidates {
            let candidate =
                runtime_loan_expansion_for_instruction(instruction, definitions, memo, visiting);
            maximum.alternatives = maximum.alternatives.max(candidate.alternatives);
            maximum.path_bytes = maximum.path_bytes.max(candidate.path_bytes);
        }
    }
    visiting.remove(name);
    memo.insert(name, maximum);
    maximum
}

fn runtime_loan_expansion_for_place<'a>(
    place: &'a str,
    definitions: &BTreeMap<&'a str, Vec<&'a Instruction>>,
    memo: &mut BTreeMap<&'a str, RuntimeLoanExpansion>,
    visiting: &mut BTreeSet<&'a str>,
) -> RuntimeLoanExpansion {
    let (root, projection) = place.split_once('.').unwrap_or((place, ""));
    let base = if definitions.contains_key(root) {
        runtime_loan_expansion_for_name(root, definitions, memo, visiting)
    } else {
        RuntimeLoanExpansion {
            alternatives: 1,
            path_bytes: root.len(),
        }
    };
    runtime_append_loan_projection(base, projection)
}

fn runtime_loan_expansion_for_instruction<'a>(
    instruction: &'a Instruction,
    definitions: &BTreeMap<&'a str, Vec<&'a Instruction>>,
    memo: &mut BTreeMap<&'a str, RuntimeLoanExpansion>,
    visiting: &mut BTreeSet<&'a str>,
) -> RuntimeLoanExpansion {
    match instruction {
        Instruction::BeginLoan { source, .. } => RuntimeLoanExpansion {
            alternatives: 1,
            path_bytes: source.len(),
        },
        Instruction::BeginReturnedLoan {
            origin,
            projections,
            ..
        } => runtime_returned_loan_expansion(
            runtime_loan_expansion_for_place(origin, definitions, memo, visiting),
            projections,
        ),
        Instruction::Reborrow {
            parent, projection, ..
        } => runtime_append_loan_projection(
            runtime_loan_expansion_for_name(parent, definitions, memo, visiting),
            projection,
        ),
        _ => RuntimeLoanExpansion::default(),
    }
}

fn validate_runtime_loan_expansion_complexity(
    function: &MirFunction,
) -> std::result::Result<usize, Diagnostic> {
    let mut definitions = BTreeMap::<&str, Vec<&Instruction>>::new();
    for instruction in function
        .blocks
        .iter()
        .flat_map(|block| block.instructions.iter())
    {
        let loan = match instruction {
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginElementLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => loan,
            _ => continue,
        };
        definitions.entry(loan).or_default().push(instruction);
    }

    let mut memo = BTreeMap::new();
    let mut total_path_bytes = 0usize;
    for instruction in function
        .blocks
        .iter()
        .flat_map(|block| block.instructions.iter())
        .filter(|instruction| {
            matches!(
                instruction,
                Instruction::BeginReturnedLoan { .. } | Instruction::Reborrow { .. }
            )
        })
    {
        let expansion = runtime_loan_expansion_for_instruction(
            instruction,
            &definitions,
            &mut memo,
            &mut BTreeSet::new(),
        );
        if expansion.alternatives > crate::mir::MAX_VALIDATED_LOAN_ALTERNATIVES {
            return Err(Diagnostic::new(format!(
                "embedded MIR exceeds the supported expanded loan alternative limit of {}",
                crate::mir::MAX_VALIDATED_LOAN_ALTERNATIVES
            )));
        }
        total_path_bytes = total_path_bytes.saturating_add(expansion.path_bytes);
        if total_path_bytes > crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES {
            return Err(Diagnostic::new(format!(
                "embedded MIR exceeds the supported expanded loan-path byte limit of {}",
                crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES
            )));
        }
    }
    Ok(total_path_bytes)
}

fn validate_runtime_module_complexity(module: &MirModule) -> Result<()> {
    validate_runtime_module_complexity_with_limits(module, DEFAULT_RUNTIME_MODULE_LIMITS)
}

fn validate_runtime_module_complexity_with_limits(
    module: &MirModule,
    limits: RuntimeModuleLimits,
) -> Result<()> {
    let mut total_blocks = 0usize;
    let mut total_instructions = 0usize;
    let mut total_arms = 0usize;
    let mut total_loan_projections = 0usize;
    let mut total_loan_path_bytes = 0usize;
    let mut total_expanded_loan_path_bytes = 0usize;
    for function in module.functions.iter().chain(module.top_level.iter()) {
        total_blocks = total_blocks.saturating_add(function.blocks.len());
        if total_blocks > limits.max_blocks {
            return Err(Diagnostic::new(format!(
                "embedded MIR exceeds the supported block limit of {}",
                limits.max_blocks
            )));
        }
        for block in &function.blocks {
            total_instructions = total_instructions.saturating_add(block.instructions.len());
            if total_instructions > limits.max_instructions {
                return Err(Diagnostic::new(format!(
                    "embedded MIR exceeds the supported instruction limit of {}",
                    limits.max_instructions
                )));
            }
            total_arms = total_arms.saturating_add(match &block.terminator {
                Terminator::Match { arms, .. } => arms.len(),
                _ => 0,
            });
            if total_arms > limits.max_terminator_arms {
                return Err(Diagnostic::new(format!(
                    "embedded MIR exceeds the supported branching-arm limit of {}",
                    limits.max_terminator_arms
                )));
            }
            for instruction in &block.instructions {
                match instruction {
                    Instruction::BeginLoan { source, .. } => {
                        total_loan_path_bytes = total_loan_path_bytes.saturating_add(source.len());
                    }
                    Instruction::BeginReturnedLoan {
                        origin,
                        projections,
                        ..
                    } => {
                        total_loan_projections =
                            total_loan_projections.saturating_add(projections.len());
                        total_loan_path_bytes = total_loan_path_bytes
                            .saturating_add(origin.len())
                            .saturating_add(projections.iter().map(String::len).sum::<usize>());
                    }
                    Instruction::Reborrow {
                        parent, projection, ..
                    } => {
                        total_loan_path_bytes = total_loan_path_bytes
                            .saturating_add(parent.len())
                            .saturating_add(projection.len());
                    }
                    _ => {}
                }
                if total_loan_projections > MAX_RUNTIME_LOAN_PROJECTIONS {
                    return Err(Diagnostic::new(format!(
                        "embedded MIR exceeds the supported returned-loan projection limit of {}",
                        MAX_RUNTIME_LOAN_PROJECTIONS
                    )));
                }
                if total_loan_path_bytes > MAX_RUNTIME_LOAN_PATH_BYTES {
                    return Err(Diagnostic::new(format!(
                        "embedded MIR exceeds the supported loan-path byte limit of {}",
                        MAX_RUNTIME_LOAN_PATH_BYTES
                    )));
                }
            }
        }
        total_expanded_loan_path_bytes = total_expanded_loan_path_bytes
            .saturating_add(validate_runtime_loan_expansion_complexity(function)?);
        if total_expanded_loan_path_bytes > crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES {
            return Err(Diagnostic::new(format!(
                "embedded MIR exceeds the supported expanded loan-path byte limit of {}",
                crate::mir::MAX_VALIDATED_EXPANDED_LOAN_PATH_BYTES
            )));
        }
    }
    Ok(())
}

#[path = "mir_runtime_drop.rs"]
mod class_drop;

struct MirRuntime {
    raw_memory_allowed: bool,
    borrowed_raw_cells: raw_cells::SharedCells,
    raw_parameters: Arc<raw_cells::ParameterLayouts>,
    has_owner_hooks: bool,
    module: Arc<MirModule>,
    /// Explicit-tag layout plans keyed by canonical union identity
    /// (ADR-0052 A9); an injection into an unplanned union is refused.
    union_layouts: Arc<HashMap<String, crate::union_layout::MirUnionLayout>>,
    safepoints_enabled: bool,
    /// The functions on a call cycle (see `mir::recursion`), found at the
    /// first call while safepoints are enabled and shared with child tasks.
    recursive_functions: Option<Arc<HashSet<String>>>,
    functions: Arc<HashMap<String, MirFunction>>,
    /// Runtime nominal type name to its synthesized `Display` wrapper.
    display_functions: Arc<HashMap<String, String>>,
    /// The `float32` fields and payloads the program declares, which render
    /// with `float32` digits.
    float32_slots: Arc<crate::runtime_value::Float32Slots>,
    classes: Arc<HashMap<String, MirClass>>,
    trait_impls: Arc<Vec<MirTraitImpl>>,
    stdout: Arc<Mutex<String>>,
    stdout_sink: Option<StdoutSink>,
    cancellation: CancellationContext,
    program_args: Arc<Vec<String>>,
    call_depth: usize,
    call_stack: Vec<RuntimeCallFrame>,
    task_ancestry: Vec<RuntimeTaskFrame>,
    return_type_stack: Vec<Type>,
    constant_states: Arc<Mutex<HashMap<String, MirConstantState>>>,
    eval_budget: Option<const_eval::Budget>,
    /// Projection returned by the most recently completed child call and
    /// awaiting BeginReturnedLoan in the current frame.
    pending_returned_view_projection: Option<String>,
    /// Projection selected by ReturnLoan for the current function itself.
    outgoing_returned_view_projection: Option<String>,
    /// Whether this runtime runs a generator body, whose traps also name
    /// the calls that resumed it.
    generator_body: bool,
    /// Runtime-scoped libffi callback trampolines shared across tasks in this
    /// execution and released when the runtime drops.
    callback_closures:
        Arc<Mutex<HashMap<(String, crate::ffi::CCallback), crate::ffi::ScopedCallback>>>,
    /// Whether this runtime executes package-checked MIR authorized for FFI
    /// and raw memory builtins.
    trusted_ffi: bool,
}

thread_local! {
    /// For each generator body running on this thread, innermost last, the
    /// call frames (innermost first) of the code that resumed it.
    static GENERATOR_RESUMERS: std::cell::RefCell<Vec<Vec<RuntimeCallFrame>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The interpreter's per-frame exit-action stack: each registered place
/// with its typed action, innermost last.
type CleanupStack = Vec<(String, CleanupAction)>;

#[derive(Clone)]
enum MirConstantState {
    Initializing,
    Ready(Arc<Value>),
    Failed(Diagnostic),
}

struct CallOutcome {
    value: CallValueOutcome,
    updated_receiver: Option<Value>,
    updated_params: Vec<(usize, Value)>,
    returned_view_projection: Option<String>,
}

enum CallValueOutcome {
    Completed(Result<Value>),
    Cancelled,
}

impl CallValueOutcome {
    fn into_result(self) -> Result<Value> {
        match self {
            Self::Completed(result) => result,
            Self::Cancelled => panic::panic_any(TaskCancelledSignal),
        }
    }
}

#[derive(Clone)]
struct EvaluatedMirArg {
    name: Option<String>,
    value: Value,
    ty: Option<Type>,
    writeback_place: Option<String>,
}

struct StartTaskRequest<'a> {
    recover: bool,
    returns_handle: bool,
    result_is_repeatable: bool,
    stack_size: Option<usize>,
    task_group: &'a Operand,
    function: &'a Operand,
    args: &'a [MirArg],
    spawn_span: Span,
}

fn mir_function_value(name: &str, signature: &Type) -> Value {
    Value::Function(Arc::new(FunctionValue {
        name: name.to_string(),
        signature: signature.clone(),
        source_path: None,
        entry_span: Span::new(0, 0),
        direct_thunk: None,
        direct_default_binder: None,
        closure_environment: None,
        direct_callable: None,
    }))
}

enum RvalueOutcome {
    Value(Value),
    SharedModuleConstant(Arc<Value>),
    Return(Value),
}

fn try_clone_mir_value(value: &Value) -> Result<Value> {
    try_clone_array_containing_value(value)
}

#[path = "mir_runtime_raw_cells.rs"]
mod raw_cells;

#[derive(Default)]
struct Env {
    raw_cells: raw_cells::SharedCells,
    lexical_owners: BTreeSet<String>,
    owner_order: Vec<String>,
    values: HashMap<String, Value>,
    shared_values: HashMap<String, Arc<Value>>,
    types: HashMap<String, Type>,
    loans: BTreeMap<String, RuntimeLoan>,
    type_args: HashMap<String, Type>,
}

#[derive(Clone)]
struct RuntimeLoan {
    source: String,
    mutable: bool,
    parent: Option<String>,
}

#[cfg(test)]
std::thread_local! {
    static MIR_VALUE_CLONE_COUNT: Cell<usize> = const { Cell::new(0) };
    static MIR_ARRAY_PLACE_CLONE_COUNT: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
fn mir_value_clone_count() -> usize {
    MIR_VALUE_CLONE_COUNT.with(Cell::get)
}

#[cfg(test)]
fn mir_array_place_clone_count() -> usize {
    MIR_ARRAY_PLACE_CLONE_COUNT.with(Cell::get)
}

impl Env {
    fn resolve_loan_place(&self, place: &str) -> Result<String> {
        let mut resolved = place.to_string();
        let mut seen = std::collections::BTreeSet::new();
        loop {
            let (root, suffix) = resolved
                .split_once('.')
                .map(|(root, suffix)| (root, Some(suffix)))
                .unwrap_or((resolved.as_str(), None));
            let Some(loan) = self.loans.get(root) else {
                return Ok(resolved);
            };
            if !seen.insert(root.to_string()) {
                return Err(Diagnostic::new(format!(
                    "cyclic MIR loan descriptor rooted at `{root}`"
                )));
            }
            resolved = match suffix {
                Some(suffix) if !suffix.is_empty() => format!("{}.{}", loan.source, suffix),
                _ => loan.source.clone(),
            };
        }
    }

    /// Begins a loan of one list element or dictionary entry of the
    /// collection at `source` (a place or an active loan), selected by
    /// `selector`. Bounds or presence are checked once here, before the loan
    /// exists, with the diagnostics a direct read raises; the loan's source
    /// then names the selected slot, which reads and writes reach through
    /// the place walkers (ADR-0061, 2026-09-21 section, A2).
    fn begin_element_loan(
        &mut self,
        loan: &str,
        source: &str,
        selector: Value,
        projection: &str,
        mutable: bool,
        span: crate::diag::Span,
    ) -> Result<()> {
        let resolved = self.resolve_loan_place(source)?;
        let collection = &*self.place_ref(&resolved)?;
        let segment = match collection {
            Value::Vec(vector) => {
                let Value::Int(value) = &selector else {
                    return Err(Diagnostic::new("list indices must be integers"));
                };
                let Some(supplied) = value.as_i128() else {
                    return Err(Diagnostic::new(
                        "list index is outside the supported signed range",
                    ));
                };
                let len = vector.elements.len() as i128;
                let normalized = if supplied < 0 {
                    len + supplied
                } else {
                    supplied
                };
                let Some(index) = usize::try_from(normalized)
                    .ok()
                    .filter(|index| *index < vector.elements.len())
                else {
                    return Err(Diagnostic::coded_at(
                        "AU4003",
                        span,
                        format!(
                            "list index `{supplied}` is out of bounds for length `{}`",
                            vector.elements.len()
                        ),
                    ));
                };
                element_index_segment(index)
            }
            Value::Map(map) => {
                // The stored key names the entry, so a later lookup by its
                // encoding finds exactly this entry.
                let Some((stored, _)) = map.entries.find(&selector) else {
                    return Err(Diagnostic::coded_at(
                        "AU4003",
                        span,
                        format!("dict key `{}` was not present", selector.render()),
                    ));
                };
                entry_key_segment(stored)?
            }
            _ => {
                return Err(Diagnostic::new(format!(
                    "cannot begin element loan `{loan}` on non-collection MIR place `{source}`"
                )));
            }
        };
        let place = if projection.is_empty() {
            format!("{source}.{segment}")
        } else {
            format!("{source}.{segment}.{projection}")
        };
        self.begin_loan(loan, &place, mutable)
    }

    fn begin_loan(&mut self, loan: &str, source: &str, mutable: bool) -> Result<()> {
        if loan.is_empty() || loan.contains('.') {
            return Err(Diagnostic::new(format!(
                "MIR loan descriptor `{loan}` must be one undotted local identifier"
            )));
        }
        split_place_segments(source)?;
        if self.loans.contains_key(loan) {
            return Err(Diagnostic::new(format!(
                "cannot begin already-active MIR loan `{loan}`"
            )));
        }
        let source_root = source.split('.').next().unwrap_or_default();
        if loan == source_root {
            return Err(Diagnostic::new(format!(
                "MIR loan descriptor `{loan}` cannot shadow its source root"
            )));
        }
        let parent = self
            .loans
            .contains_key(source_root)
            .then(|| source_root.to_string());
        if mutable
            && parent
                .as_deref()
                .and_then(|parent| self.loans.get(parent))
                .is_some_and(|parent| !parent.mutable)
        {
            return Err(Diagnostic::new(format!(
                "cannot create mutable MIR reborrow `{loan}` from shared loan `{source_root}`"
            )));
        }
        let source = self.resolve_loan_place(source)?;
        if !self
            .values
            .contains_key(source.split('.').next().unwrap_or_default())
            && !self
                .shared_values
                .contains_key(source.split('.').next().unwrap_or_default())
        {
            return Err(Diagnostic::new(format!(
                "cannot begin MIR loan `{loan}` from unknown place `{source}`"
            )));
        }
        let mut ancestors = std::collections::BTreeSet::new();
        let mut current = parent.as_deref();
        while let Some(name) = current {
            if !ancestors.insert(name.to_string()) {
                break;
            }
            current = self.loans.get(name).and_then(|loan| loan.parent.as_deref());
        }
        for (active_name, active) in &self.loans {
            if ancestors.contains(active_name) {
                continue;
            }
            if crate::mir::mir_place_paths_overlap(&source, &active.source)
                && (mutable || active.mutable)
            {
                return Err(Diagnostic::new(format!(
                    "cannot begin MIR loan `{loan}` because it overlaps active {} loan `{active_name}`",
                    if active.mutable { "mutable" } else { "shared" }
                )));
            }
        }
        self.loans.insert(
            loan.to_string(),
            RuntimeLoan {
                source,
                mutable,
                parent,
            },
        );
        Ok(())
    }

    fn loan_has_active_child(&self, loan: &str) -> bool {
        self.loans.keys().any(|candidate| {
            let mut current = self
                .loans
                .get(candidate)
                .and_then(|loan| loan.parent.as_deref());
            let mut seen = std::collections::BTreeSet::new();
            while let Some(parent) = current {
                if !seen.insert(parent.to_string()) {
                    return false;
                }
                if parent == loan {
                    return true;
                }
                current = self
                    .loans
                    .get(parent)
                    .and_then(|loan| loan.parent.as_deref());
            }
            false
        })
    }

    fn loan_is_suspended(&self, loan: &str) -> bool {
        self.loans.get(loan).is_some_and(|loan| loan.mutable) && self.loan_has_active_child(loan)
    }

    /// Whether a child reborrow keeps `place`, a path through `loan`, from
    /// being used: any but one that covers other places alone, and any but a
    /// shared one where `place` is read.
    fn place_is_suspended(&self, loan: &str, place: &str, reads: bool) -> Result<bool> {
        if !self.loan_is_suspended(loan) {
            return Ok(false);
        }
        let place = self.resolve_loan_place(place)?;
        Ok(self.loans.values().any(|child| {
            if reads && !child.mutable {
                return false;
            }
            let mut parent = child.parent.as_deref();
            while let Some(name) = parent {
                if name == loan {
                    return crate::mir::mir_place_paths_overlap(&place, &child.source);
                }
                parent = self.loans.get(name).and_then(|loan| loan.parent.as_deref());
            }
            false
        }))
    }

    fn returned_view_projection(&self, loan: &str, origin: &str) -> Result<String> {
        let source = self.resolve_loan_place(loan)?;
        let origin = self.resolve_loan_place(origin)?;
        if source == origin {
            return Ok(String::new());
        }
        source
            .strip_prefix(&format!("{origin}."))
            .map(str::to_string)
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "returned MIR loan `{loan}` resolves to `{source}`, outside declared origin `{origin}`"
                ))
            })
    }

    fn end_loan(&mut self, loan: &str) -> Result<()> {
        if self.loan_has_active_child(loan) {
            return Err(Diagnostic::new(format!(
                "cannot end MIR loan `{loan}` while a child reborrow remains active"
            )));
        }
        self.loans
            .remove(loan)
            .map(|_| ())
            .ok_or_else(|| Diagnostic::new(format!("cannot end unknown MIR loan `{loan}`")))
    }

    fn define_typed(&mut self, name: impl Into<String>, ty: Type, value: Value) {
        let name = name.into();
        self.types.insert(name.clone(), ty);
        self.shared_values.remove(&name);
        self.values.insert(name, value);
    }

    fn read_member(&self, place: &str, field: &str) -> Result<Value> {
        // The object place may pass through a proven union payload, such as
        // `target.__union_payload_0.inner` after `target is not None`.
        let current = &*self.place_ref(place)?;
        let Value::Instance(instance) = current else {
            return Err(Diagnostic::new(format!(
                "cannot access field `{}` on non-instance MIR place `{}`",
                field, place
            )));
        };
        match instance.fields.map().get(field) {
            Some(value) => try_clone_mir_value(value),
            None => Err(Diagnostic::new(format!(
                "class `{}` has no field `{}` in MIR place `{}`",
                instance.class_name, field, place
            ))),
        }
    }

    /// The value at `place`. An element of a scalar list is built from its
    /// bits, so the result may be owned.
    fn place_ref(&self, place: &str) -> Result<Cow<'_, Value>> {
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        let mut value = if let Some(value) = self.shared_values.get(root) {
            value.as_ref()
        } else {
            self.values
                .get(root)
                .ok_or_else(|| Diagnostic::new(format!("unknown MIR place `{}`", place)))?
        };
        let mut index = 0usize;
        while index < rest.len() {
            let segment = &rest[index];
            value = match value {
                Value::EnumVariant(variant) => {
                    let index = enum_projection_index(variant, segment)?;
                    &variant.payloads[index]
                }
                Value::Union(union) => {
                    check_union_projection(union, segment)?;
                    &union.payload
                }
                Value::Instance(instance) => {
                    instance.fields.map().get(segment).ok_or_else(|| {
                        Diagnostic::new(format!(
                            "class `{}` has no field `{}` in MIR place `{}`",
                            instance.class_name, segment, place
                        ))
                    })?
                }
                Value::Vec(vector) if segment.starts_with('[') => {
                    let position = parse_element_index_segment(segment, place)?;
                    match vector.elements.get(position) {
                        Some(Cow::Borrowed(element)) => element,
                        Some(Cow::Owned(element)) => {
                            // A scalar has no fields or elements.
                            if let Some(next) = rest.get(index + 1) {
                                return Err(Diagnostic::new(format!(
                                    "cannot access field `{next}` on non-instance MIR place `{place}`"
                                )));
                            }
                            return Ok(Cow::Owned(element));
                        }
                        None => {
                            return Err(Diagnostic::new(format!(
                                "list MIR place `{place}` has no element at index {position}"
                            )))
                        }
                    }
                }
                Value::Map(map) if segment.starts_with('[') => {
                    let key = parse_entry_key_segment(segment, place)?;
                    entry_key_position(&map.entries, &key)
                        .map(|slot| &map.entries.at_slot(slot).1)
                        .ok_or_else(|| {
                            Diagnostic::new(format!(
                                "dict MIR place `{place}` has no entry for the loaned key"
                            ))
                        })?
                }
                Value::Tuple(tuple) => {
                    let tuple_index = segment.parse::<usize>().map_err(|_| {
                        Diagnostic::new(format!(
                            "tuple projection `{segment}` is not a fixed position in MIR place `{place}`"
                        ))
                    })?;
                    tuple.elements.get(tuple_index).ok_or_else(|| {
                        Diagnostic::new(format!(
                            "tuple MIR place `{place}` has no element at index {tuple_index}"
                        ))
                    })?
                }
                _ => {
                    return Err(Diagnostic::new(format!(
                        "cannot access field `{segment}` on non-instance MIR place `{place}`"
                    )))
                }
            };
            index += 1;
        }
        Ok(Cow::Borrowed(value))
    }

    /// The value at `place`, borrowed. Only a scalar list element is built
    /// instead of borrowed, and no caller expects a scalar there.
    fn place_borrow(&self, place: &str) -> Result<&Value> {
        match self.place_ref(place)? {
            Cow::Borrowed(value) => Ok(value),
            Cow::Owned(value) => Err(Diagnostic::new(format!(
                "MIR place `{place}` holds the scalar `{}`, which cannot be borrowed",
                value.render()
            ))),
        }
    }

    fn read_place(&self, place: &str) -> Result<Value> {
        let original_root = place.split('.').next().unwrap_or_default();
        if self.place_is_suspended(original_root, place, true)? {
            return Err(Diagnostic::new(format!(
                "cannot read suspended MIR loan `{original_root}` while a child reborrow remains active"
            )));
        }
        if !self.loans.contains_key(original_root) {
            let resolved = self.resolve_loan_place(place)?;
            if self.loans.values().any(|loan| {
                loan.mutable && crate::mir::mir_place_paths_overlap(&resolved, &loan.source)
            }) {
                return Err(Diagnostic::new(format!(
                    "cannot read MIR place `{place}` while a mutable loan remains active"
                )));
            }
        }
        #[cfg(test)]
        MIR_VALUE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        let value = &*self.place_ref(place)?;
        #[cfg(test)]
        if matches!(value, Value::Array(_)) {
            MIR_ARRAY_PLACE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        }
        try_clone_mir_value(value)
    }

    fn take_place(&mut self, place: &str) -> Result<Value> {
        self.ensure_place_move_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        if rest.is_empty() {
            if self.shared_values.contains_key(root) {
                return Err(Diagnostic::new(format!(
                    "shared MIR place `{place}` reached a consuming context"
                )));
            }
            return self
                .values
                .remove(root)
                .ok_or_else(|| Diagnostic::new(format!("unknown MIR place `{}`", place)));
        }
        let value = self.values.get_mut(root).ok_or_else(|| {
            if self.shared_values.contains_key(root) {
                Diagnostic::new(format!("shared MIR place `{place}` cannot be mutated"))
            } else {
                Diagnostic::new(format!("unknown MIR place `{}`", place))
            }
        })?;
        take_nested_place(value, rest, place)
    }

    fn place_mut(&mut self, place: &str) -> Result<&mut Value> {
        self.ensure_place_mutation_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        let value = self.values.get_mut(root).ok_or_else(|| {
            if self.shared_values.contains_key(root) {
                Diagnostic::new(format!("shared MIR place `{place}` cannot be mutated"))
            } else {
                Diagnostic::new(format!("unknown MIR place `{place}`"))
            }
        })?;
        nested_place_mut(value, rest, place)
    }

    /// Runs `edit` on the value at `place`. Unlike [`Env::place_mut`], it
    /// reaches through list elements and dictionary entries too: a list may
    /// keep an element in a box that has to follow the change.
    fn edit_place<R>(
        &mut self,
        place: &str,
        edit: impl FnOnce(&mut Value) -> Result<R>,
    ) -> Result<R> {
        self.ensure_place_mutation_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        let value = self.values.get_mut(root).ok_or_else(|| {
            if self.shared_values.contains_key(root) {
                Diagnostic::new(format!("shared MIR place `{place}` cannot be mutated"))
            } else {
                Diagnostic::new(format!("unknown MIR place `{place}`"))
            }
        })?;
        edit_nested_place(value, rest, place, edit)
    }

    fn take_variant_payload(&mut self, place: &str, index: usize) -> Result<Value> {
        self.ensure_place_move_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        let value = self
            .values
            .get_mut(root)
            .ok_or_else(|| Diagnostic::new(format!("unknown MIR place `{}`", place)))?;
        let value = nested_place_mut(value, rest, place)?;
        let Value::EnumVariant(variant) = value else {
            return Err(Diagnostic::new(format!(
                "cannot take enum payload from non-enum MIR place `{place}`"
            )));
        };
        let payload = variant
            .payloads
            .values_mut()
            .get_mut(index)
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "enum variant `{}.{}` does not carry a payload at index {}",
                    variant.enum_name, variant.variant_name, index
                ))
            })?;
        Ok(std::mem::replace(payload, Value::Unit))
    }

    fn tuple_element(&self, place: &str, index: usize) -> Result<Value> {
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let value = &*self.place_ref(place)?;
        let Value::Tuple(tuple) = value else {
            return Err(Diagnostic::new(format!(
                "cannot project a tuple element from non-tuple MIR place `{place}`"
            )));
        };
        tuple
            .elements
            .get(index)
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "tuple MIR place `{place}` has no element at index {index}"
                ))
            })
            .and_then(try_clone_mir_value)
    }

    /// Moves element `index`, of type `element_type`, out of the tuple at
    /// `place`, which keeps `None` in its place.
    fn take_tuple_element(
        &mut self,
        place: &str,
        index: usize,
        element_type: &Type,
    ) -> Result<Value> {
        // An element whose own value is `None`, also as the type argument of
        // a generic function, says nothing about an earlier move.
        let may_hold_none = matches!(
            substitute_type(element_type, &self.type_args),
            Type::Unit | Type::TypeParam(_)
        );
        self.ensure_place_move_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");
        let value = self
            .values
            .get_mut(root)
            .ok_or_else(|| Diagnostic::new(format!("unknown MIR place `{place}`")))?;
        let value = nested_place_mut(value, rest, place)?;
        let Value::Tuple(tuple) = value else {
            return Err(Diagnostic::new(format!(
                "cannot take a tuple element from non-tuple MIR place `{place}`"
            )));
        };
        let element = tuple.elements.get_mut(index).ok_or_else(|| {
            Diagnostic::new(format!(
                "tuple MIR place `{place}` has no element at index {index}"
            ))
        })?;
        if matches!(element, Value::Unit) && !may_hold_none {
            return Err(Diagnostic::new(format!(
                "tuple element `{place}[{index}]` has already been moved"
            )));
        }
        Ok(std::mem::replace(element, Value::Unit))
    }

    fn write_place(&mut self, place: &str, value: Value) -> Result<()> {
        let _ = self.write_place_replacing(place, value)?;
        Ok(())
    }

    fn write_place_replacing(&mut self, place: &str, value: Value) -> Result<Option<Value>> {
        self.ensure_place_mutation_allowed(place)?;
        let resolved_place = self.resolve_loan_place(place)?;
        let place = resolved_place.as_str();
        let segments = split_place_segments(place)?;
        let (root, rest) = segments
            .split_first()
            .expect("split_place_segments rejects empty MIR places");

        if self.raw_cells.contains_key(root) {
            self.write_raw_cell(root, rest, place, &value)?;
        }
        if rest.is_empty() {
            self.shared_values.remove(root);
            let replaced = self.values.insert((*root).to_string(), value);
            self.update_addressed_members(root)?;
            return Ok(replaced);
        }

        let root_value = self
            .values
            .get_mut(root)
            .ok_or_else(|| Diagnostic::new(format!("unknown MIR place `{place}`")))?;
        let rest_refs = rest
            .iter()
            .map(|segment| segment.as_str())
            .collect::<Vec<_>>();
        let replaced = write_nested_place_replacing(root_value, &rest_refs, value, place)?;
        self.update_addressed_members(root)?;
        Ok(replaced)
    }

    fn ensure_place_mutation_allowed(&self, place: &str) -> Result<()> {
        let original_root = place.split('.').next().unwrap_or_default();
        if let Some(loan) = self.loans.get(original_root) {
            if !loan.mutable {
                return Err(Diagnostic::new(format!(
                    "cannot write through shared MIR loan `{original_root}`"
                )));
            }
            if self.place_is_suspended(original_root, place, false)? {
                return Err(Diagnostic::new(format!(
                    "cannot write suspended MIR loan `{original_root}` while a child reborrow remains active"
                )));
            }
            return Ok(());
        }
        let resolved = self.resolve_loan_place(place)?;
        if self
            .loans
            .values()
            .any(|loan| crate::mir::mir_place_paths_overlap(&resolved, &loan.source))
        {
            return Err(Diagnostic::new(format!(
                "cannot write locked MIR place `{place}` while a loan remains active"
            )));
        }
        Ok(())
    }

    fn ensure_place_move_allowed(&self, place: &str) -> Result<()> {
        let original_root = place.split('.').next().unwrap_or_default();
        if self.loans.contains_key(original_root) {
            return Err(Diagnostic::new(format!(
                "cannot move through active MIR loan `{original_root}`"
            )));
        }
        let resolved = self.resolve_loan_place(place)?;
        if self
            .loans
            .values()
            .any(|loan| crate::mir::mir_place_paths_overlap(&resolved, &loan.source))
        {
            return Err(Diagnostic::new(format!(
                "cannot move locked MIR place `{place}` while a loan remains active"
            )));
        }
        Ok(())
    }

    #[cfg(test)]
    fn write_shared_place(&mut self, place: &str, value: Arc<Value>) -> Result<()> {
        let _ = self.write_shared_place_replacing(place, value)?;
        Ok(())
    }

    fn write_shared_place_replacing(
        &mut self,
        place: &str,
        value: Arc<Value>,
    ) -> Result<Option<Value>> {
        if place.contains('.') {
            return Err(Diagnostic::new(format!(
                "module constant reference cannot be assigned to nested MIR place `{place}`"
            )));
        }
        let replaced = self.values.remove(place);
        self.shared_values.insert(place.to_string(), value);
        Ok(replaced)
    }

    fn place_type(&self, place: &str) -> Option<&Type> {
        self.types.get(place)
    }

    fn set_place_type(&mut self, place: &str, ty: Type) {
        self.types.insert(place.to_string(), ty);
    }
}

fn checked_mir_array_ref(value: &Value) -> &ArrayValue {
    let Value::Array(array) = value else {
        unreachable!("semantic analysis and MIR lowering preserve Array place variants")
    };
    array
}

fn checked_mir_array_mut(value: &mut Value) -> &mut ArrayValue {
    let Value::Array(array) = value else {
        unreachable!("semantic analysis and MIR lowering preserve Array place variants")
    };
    array
}

fn checked_mir_vec_ref(value: &Value) -> &VecValue {
    let Value::Vec(vector) = value else {
        unreachable!("semantic analysis and MIR lowering preserve checked Vec operands")
    };
    vector
}

fn checked_mir_tuple_ref(value: &Value) -> &TupleValue {
    let Value::Tuple(tuple) = value else {
        unreachable!("semantic analysis and MIR lowering preserve checked tuple operands")
    };
    tuple
}

fn checked_mir_function_ref(value: &Value) -> &FunctionValue {
    let Value::Function(function) = value else {
        unreachable!("semantic analysis and MIR lowering preserve checked function operands")
    };
    function
}

fn checked_mir_integer_ref(value: &Value) -> &IntegerValue {
    let Value::Int(integer) = value else {
        unreachable!("semantic analysis and MIR lowering preserve checked integer operands")
    };
    integer
}

fn checked_mir_function_return_type(signature: &Type) -> &Type {
    let (Type::Function { return_type, .. } | Type::Closure { return_type, .. }) = signature else {
        unreachable!("checked MIR function values carry function or closure signatures")
    };
    return_type
}

fn checked_mir_array_dtype(result_type: Option<&Type>) -> ArrayDType {
    let result_type = result_type.expect("checked MIR Array constructors carry a result type");
    let Type::Named(name, arguments) = result_type else {
        unreachable!("checked MIR Array constructors return Array[T]")
    };
    debug_assert_eq!(name, "Array");
    debug_assert_eq!(arguments.len(), 1);
    ArrayDType::from_type(&arguments[0])
        .expect("semantic analysis restricts Array elements to supported numeric dtypes")
}

fn array_place_ref<'a>(env: &'a Env, place: &str) -> Result<&'a ArrayValue> {
    Ok(checked_mir_array_ref(env.place_borrow(place)?))
}

/// Runs `edit` on the Array at `place`, which may lie in an element of a
/// list or an entry of a dictionary.
fn edit_array_place<R>(
    env: &mut Env,
    place: &str,
    edit: impl FnOnce(&mut ArrayValue) -> Result<R>,
) -> Result<R> {
    env.edit_place(place, |value| edit(checked_mir_array_mut(value)))
}

/// The place segment naming a loaned list element: `[i:<index>]`.
fn element_index_segment(index: usize) -> String {
    format!("[i:{index}]")
}

/// The place segment naming a loaned dictionary entry: the key encoded so
/// that no `.` can split it. Scalar keys keep a readable form
/// (`[k:i:<int>]` with the full integer value, `[k:b:<bool>]`,
/// `[k:s:<hex utf-8>]`, `[k:f:<hex f64 bits>]`); every other key admitted by
/// dictionary equality is `[k:v:<hex>]` of a canonical, length-prefixed
/// encoding.
fn entry_key_segment(key: &Value) -> Result<String> {
    Ok(match key {
        Value::Int(value) => format!("[k:i:{value}]"),
        Value::Bool(value) => format!("[k:b:{value}]"),
        Value::String(value) => format!("[k:s:{}]", hex_bytes(value.as_bytes())),
        Value::Float(value) => format!("[k:f:{:016x}]", value.to_bits()),
        other => {
            let mut encoded = Vec::new();
            encode_entry_key(other, &mut encoded)?;
            format!("[k:v:{}]", hex_bytes(&encoded))
        }
    })
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A canonical, injective encoding of a dictionary key value: each value
/// starts with a tag and every variable-length part carries its length.
fn encode_entry_key(key: &Value, out: &mut Vec<u8>) -> Result<()> {
    fn text(out: &mut Vec<u8>, value: &str) {
        out.extend_from_slice(format!("{}:", value.len()).as_bytes());
        out.extend_from_slice(value.as_bytes());
    }
    match key {
        Value::Int(value) => out.extend_from_slice(format!("i{value};").as_bytes()),
        Value::Float(value) => {
            out.extend_from_slice(format!("f{:016x}", value.to_bits()).as_bytes())
        }
        Value::Bool(value) => out.extend_from_slice(if *value { b"b1" } else { b"b0" }),
        Value::String(value) => {
            out.push(b's');
            text(out, value);
        }
        Value::Duration(value) => out.extend_from_slice(format!("d{value};").as_bytes()),
        Value::Unit => out.push(b'u'),
        Value::Tuple(tuple) => {
            out.extend_from_slice(format!("t{};", tuple.elements.len()).as_bytes());
            for element in &tuple.elements {
                encode_entry_key(element, out)?;
            }
        }
        Value::EnumVariant(variant) => {
            out.push(b'e');
            text(out, &variant.enum_name);
            text(out, &variant.variant_name);
            out.extend_from_slice(format!("{};", variant.payloads.len()).as_bytes());
            for payload in variant.payloads.values() {
                encode_entry_key(payload, out)?;
            }
        }
        Value::Union(union) => {
            out.extend_from_slice(format!("n{};", union.member_index).as_bytes());
            encode_entry_key(&union.payload, out)?;
        }
        Value::Instance(instance) => {
            out.push(b'c');
            text(out, &instance.class_name);
            out.extend_from_slice(format!("{};", instance.fields.len()).as_bytes());
            for (name, value) in instance.fields.map() {
                text(out, name);
                encode_entry_key(value, out)?;
            }
        }
        other => {
            return Err(Diagnostic::new(format!(
                "dict entry loans cannot encode key `{}`",
                other.render()
            )))
        }
    }
    Ok(())
}

fn parse_element_index_segment(segment: &str, place: &str) -> Result<usize> {
    segment
        .strip_prefix("[i:")
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|digits| digits.parse::<usize>().ok())
        .ok_or_else(|| {
            Diagnostic::new(format!(
                "invalid element selector `{segment}` in MIR place `{place}`"
            ))
        })
}

/// A parsed entry selector: a scalar key compared with dictionary
/// equality, or a canonical encoding compared with each stored key's own
/// encoding.
#[derive(Debug, PartialEq)]
enum EntryKeySelector {
    Key(Value),
    Encoded(String),
}

/// The slot of the entry `key` selects. A key selector uses the hash
/// index; an encoded selector compares each key's encoding.
fn entry_key_position(entries: &DictEntries, key: &EntryKeySelector) -> Option<usize> {
    match key {
        EntryKeySelector::Key(key) => entries.position(key),
        EntryKeySelector::Encoded(_) => entries.slot_where(|(candidate, _)| key.matches(candidate)),
    }
}

impl EntryKeySelector {
    fn matches(&self, candidate: &Value) -> bool {
        match self {
            Self::Key(key) => candidate == key,
            Self::Encoded(segment) => {
                entry_key_segment(candidate).is_ok_and(|encoded| encoded == *segment)
            }
        }
    }
}

fn parse_entry_key_segment(segment: &str, place: &str) -> Result<EntryKeySelector> {
    let invalid = || {
        Diagnostic::new(format!(
            "invalid entry selector `{segment}` in MIR place `{place}`"
        ))
    };
    let body = segment
        .strip_prefix("[k:")
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(invalid)?;
    if let Some(digits) = body.strip_prefix("i:") {
        let value = if digits.starts_with('-') {
            IntegerValue::from_signed(digits.parse::<i128>().map_err(|_| invalid())?)
        } else {
            IntegerValue::from_literal(digits.parse::<u128>().map_err(|_| invalid())?)
        };
        return Ok(EntryKeySelector::Key(Value::Int(value)));
    }
    if let Some(flag) = body.strip_prefix("b:") {
        return match flag {
            "true" => Ok(EntryKeySelector::Key(Value::Bool(true))),
            "false" => Ok(EntryKeySelector::Key(Value::Bool(false))),
            _ => Err(invalid()),
        };
    }
    if let Some(hex) = body.strip_prefix("s:") {
        return String::from_utf8(parse_hex_bytes(hex).ok_or_else(invalid)?)
            .map(|text| EntryKeySelector::Key(Value::String(text.into())))
            .map_err(|_| invalid());
    }
    if let Some(bits) = body.strip_prefix("f:") {
        if bits.len() != 16 || !bits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let bits = u64::from_str_radix(bits, 16).map_err(|_| invalid())?;
        return Ok(EntryKeySelector::Key(Value::Float(f64::from_bits(bits))));
    }
    if let Some(hex) = body.strip_prefix("v:") {
        if hex.is_empty() || parse_hex_bytes(hex).is_none() {
            return Err(invalid());
        }
        return Ok(EntryKeySelector::Encoded(segment.to_string()));
    }
    Err(invalid())
}

fn parse_hex_bytes(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

fn split_place_segments(place: &str) -> Result<Vec<String>> {
    if place.is_empty() {
        return Err(Diagnostic::new("empty MIR place"));
    }

    let bytes = place.as_bytes();
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'.' {
            if current.is_empty() {
                return Err(Diagnostic::new(format!("invalid MIR place `{}`", place)));
            }
            segments.push(current);
            current = String::new();
        } else {
            current.push(bytes[index] as char);
        }
        index += 1;
    }
    if current.is_empty() {
        return Err(Diagnostic::new(format!("invalid MIR place `{}`", place)));
    }
    segments.push(current);
    for segment in segments.iter().skip(1) {
        if segment.bytes().all(|byte| byte.is_ascii_digit()) {
            let canonical = segment
                .parse::<usize>()
                .map_err(|_| Diagnostic::new(format!("invalid MIR place `{place}`")))?
                .to_string();
            if canonical != *segment {
                return Err(Diagnostic::new(format!(
                    "non-canonical tuple projection `{segment}` in MIR place `{place}`"
                )));
            }
        }
    }
    Ok(segments)
}

fn check_union_projection(union: &crate::runtime_value::UnionValue, segment: &str) -> Result<()> {
    let index = segment
        .strip_prefix("__union_payload_")
        .and_then(|value| value.parse::<usize>().ok());
    if index == Some(union.member_index)
        && segment == format!("__union_payload_{}", union.member_index)
    {
        return Ok(());
    }
    // A value tagged by a generic frame keeps that frame's symbolic layout
    // until an operation in this frame retags it; the validated tag proof
    // that dominates this projection already selected the active member.
    let symbolic = matches!(&*union.union_type, Type::Union(target)
        if target.members.iter().any(|member| matches!(member, Type::TypeParam(_))));
    if index.is_some() && symbolic {
        return Ok(());
    }
    Err(Diagnostic::new(
        "union payload projection does not select the active member",
    ))
}

fn enum_projection_index(
    variant: &crate::runtime_value::EnumVariantValue,
    segment: &str,
) -> Result<usize> {
    let Some((name, index)) = crate::mir::enum_payload_projection(segment) else {
        return Err(Diagnostic::new("invalid enum payload projection"));
    };
    if name != variant.variant_name || index >= variant.payloads.len() {
        return Err(Diagnostic::new(
            "enum payload projection does not select the active variant",
        ));
    }
    Ok(index)
}

fn write_nested_place(
    current: &mut Value,
    segments: &[&str],
    value: Value,
    full_place: &str,
) -> Result<()> {
    let _ = write_nested_place_replacing(current, segments, value, full_place)?;
    Ok(())
}

fn write_nested_place_replacing(
    current: &mut Value,
    segments: &[&str],
    value: Value,
    full_place: &str,
) -> Result<Option<Value>> {
    let Some((segment, rest)) = segments.split_first() else {
        return Err(Diagnostic::new(format!(
            "cannot assign empty nested MIR place `{full_place}`"
        )));
    };
    match current {
        Value::EnumVariant(variant) => {
            let index = enum_projection_index(variant, segment)?;
            if rest.is_empty() {
                Ok(Some(std::mem::replace(&mut variant.payloads[index], value)))
            } else {
                write_nested_place_replacing(&mut variant.payloads[index], rest, value, full_place)
            }
        }
        Value::Union(union) => {
            check_union_projection(union, segment)?;
            if rest.is_empty() {
                Ok(Some(std::mem::replace(&mut union.payload, value)))
            } else {
                write_nested_place_replacing(&mut union.payload, rest, value, full_place)
            }
        }
        Value::Instance(instance) => {
            if rest.is_empty() {
                return Ok(instance
                    .fields
                    .map_mut()
                    .insert((*segment).to_string(), value));
            }
            let child = instance.fields.map_mut().get_mut(*segment).ok_or_else(|| {
                Diagnostic::new(format!(
                    "class `{}` has no field `{}` in MIR place `{}`",
                    instance.class_name, segment, full_place
                ))
            })?;
            write_nested_place_replacing(child, rest, value, full_place)
        }
        Value::Vec(vector) if segment.starts_with('[') => {
            let index = parse_element_index_segment(segment, full_place)?;
            let mut slot = vector.elements.get_mut(index).ok_or_else(|| {
                Diagnostic::new(format!(
                    "list MIR place `{full_place}` has no element at index {index}"
                ))
            })?;
            if rest.is_empty() {
                Ok(Some(std::mem::replace(&mut *slot, value)))
            } else {
                write_nested_place_replacing(&mut slot, rest, value, full_place)
            }
        }
        Value::Map(map) if segment.starts_with('[') => {
            let key = parse_entry_key_segment(segment, full_place)?;
            let slot = entry_key_position(&map.entries, &key)
                .map(|position| map.entries.value_at_mut(position))
                .ok_or_else(|| {
                    Diagnostic::new(format!(
                        "dict MIR place `{full_place}` has no entry for the loaned key"
                    ))
                })?;
            if rest.is_empty() {
                Ok(Some(std::mem::replace(slot, value)))
            } else {
                write_nested_place_replacing(slot, rest, value, full_place)
            }
        }
        Value::Tuple(tuple) => {
            let index = segment.parse::<usize>().map_err(|_| {
                Diagnostic::new(format!(
                    "tuple projection `{segment}` is not a fixed position in MIR place `{full_place}`"
                ))
            })?;
            let child = tuple.elements.get_mut(index).ok_or_else(|| {
                Diagnostic::new(format!(
                    "tuple MIR place `{full_place}` has no element at index {index}"
                ))
            })?;
            if rest.is_empty() {
                Ok(Some(std::mem::replace(child, value)))
            } else {
                write_nested_place_replacing(child, rest, value, full_place)
            }
        }
        _ => Err(Diagnostic::new(format!(
            "cannot assign nested MIR place `{full_place}` on non-instance value"
        ))),
    }
}

fn take_nested_place(value: &mut Value, segments: &[String], full_place: &str) -> Result<Value> {
    let Some((segment, rest)) = segments.split_first() else {
        return Err(Diagnostic::new(format!(
            "cannot move empty nested MIR place `{full_place}`"
        )));
    };
    match value {
        Value::Union(_) => Err(Diagnostic::new(
            "union payload moves require a checked UnionTakePayload operation",
        )),
        Value::Instance(instance) => {
            if rest.is_empty() {
                return instance.fields.remove(segment).ok_or_else(|| {
                    Diagnostic::new(format!(
                        "class `{}` has no field `{}` in MIR place `{}`",
                        instance.class_name, segment, full_place
                    ))
                });
            }
            let child = instance.fields.map_mut().get_mut(segment).ok_or_else(|| {
                Diagnostic::new(format!(
                    "class `{}` has no field `{}` in MIR place `{}`",
                    instance.class_name, segment, full_place
                ))
            })?;
            take_nested_place(child, rest, full_place)
        }
        Value::Tuple(tuple) => {
            let index = segment.parse::<usize>().map_err(|_| {
                Diagnostic::new(format!(
                    "tuple projection `{segment}` is not a fixed position in MIR place `{full_place}`"
                ))
            })?;
            let child = tuple.elements.get_mut(index).ok_or_else(|| {
                Diagnostic::new(format!(
                    "tuple MIR place `{full_place}` has no element at index {index}"
                ))
            })?;
            if rest.is_empty() {
                Ok(std::mem::replace(child, Value::Unit))
            } else {
                take_nested_place(child, rest, full_place)
            }
        }
        _ => Err(Diagnostic::new(format!(
            "cannot move nested MIR place `{full_place}` from a non-instance value"
        ))),
    }
}

/// An edit of one value in place, named so that [`edit_nested_place`] can
/// pass it on to itself.
type PlaceEdit<'a, R> = Box<dyn FnOnce(&mut Value) -> Result<R> + 'a>;

/// Runs `edit` on the value `segments` leads to inside `value`.
fn edit_nested_place<R>(
    value: &mut Value,
    segments: &[String],
    full_place: &str,
    edit: impl FnOnce(&mut Value) -> Result<R>,
) -> Result<R> {
    let mut value = value;
    let mut segments = segments;
    while let Some((segment, rest)) = segments.split_first() {
        if !segment.starts_with('[') {
            value = nested_place_mut(value, std::slice::from_ref(segment), full_place)?;
            segments = rest;
            continue;
        }
        value = match value {
            Value::Vec(vector) => {
                let index = parse_element_index_segment(segment, full_place)?;
                let mut slot = vector.elements.get_mut(index).ok_or_else(|| {
                    Diagnostic::new(format!(
                        "list MIR place `{full_place}` has no element at index {index}"
                    ))
                })?;
                // The slot shows the change to its box when it is dropped.
                let edit: PlaceEdit<'_, R> = Box::new(edit);
                return edit_nested_place(&mut slot, rest, full_place, edit);
            }
            Value::Map(map) => {
                let key = parse_entry_key_segment(segment, full_place)?;
                let position = entry_key_position(&map.entries, &key).ok_or_else(|| {
                    Diagnostic::new(format!(
                        "dict MIR place `{full_place}` has no entry for the loaned key"
                    ))
                })?;
                map.entries.value_at_mut(position)
            }
            _ => {
                return Err(Diagnostic::new(format!(
                    "cannot access nested MIR place `{full_place}` on a non-instance value"
                )))
            }
        };
        segments = rest;
    }
    edit(value)
}

fn nested_place_mut<'a>(
    value: &'a mut Value,
    segments: &[String],
    full_place: &str,
) -> Result<&'a mut Value> {
    let Some((segment, rest)) = segments.split_first() else {
        return Ok(value);
    };
    let child = match value {
        Value::EnumVariant(variant) => {
            let index = enum_projection_index(variant, segment)?;
            &mut variant.payloads[index]
        }
        Value::Union(union) => {
            check_union_projection(union, segment)?;
            &mut union.payload
        }
        Value::Instance(instance) => {
            instance.fields.map_mut().get_mut(segment).ok_or_else(|| {
                Diagnostic::new(format!(
                    "class `{}` has no field `{}` in MIR place `{full_place}`",
                    instance.class_name, segment
                ))
            })?
        }
        Value::Tuple(tuple) => {
            let index = segment.parse::<usize>().map_err(|_| {
                Diagnostic::new(format!(
                    "tuple projection `{segment}` is not a fixed position in MIR place `{full_place}`"
                ))
            })?;
            tuple.elements.get_mut(index).ok_or_else(|| {
                Diagnostic::new(format!(
                    "tuple MIR place `{full_place}` has no element at index {index}"
                ))
            })?
        }
        _ => {
            return Err(Diagnostic::new(format!(
                "cannot access nested MIR place `{full_place}` on a non-instance value"
            )))
        }
    };
    nested_place_mut(child, rest, full_place)
}

enum MirBorrowedOperand<'a> {
    Place(&'a Value),
    Immediate(Value),
}

impl MirBorrowedOperand<'_> {
    fn as_value(&self) -> &Value {
        match self {
            Self::Place(value) => value,
            Self::Immediate(value) => value,
        }
    }

    #[cfg(test)]
    fn is_borrowed_place(&self) -> bool {
        matches!(self, Self::Place(_))
    }
}

fn borrow_mir_operand<'a>(operand: &'a Operand, env: &'a Env) -> Result<MirBorrowedOperand<'a>> {
    Ok(match operand {
        Operand::Place(place) => match env.place_ref(place)? {
            Cow::Borrowed(value) => MirBorrowedOperand::Place(value),
            Cow::Owned(value) => MirBorrowedOperand::Immediate(value),
        },
        Operand::MovePlace(place) => {
            return Err(Diagnostic::new(format!(
                "cannot borrow consuming MIR operand `{place}`"
            )))
        }
        Operand::Function { name, signature } => {
            MirBorrowedOperand::Immediate(mir_function_value(name, signature))
        }
        Operand::Int(value) => {
            MirBorrowedOperand::Immediate(Value::Int(IntegerValue::from_literal(*value)))
        }
        Operand::Duration(value) => MirBorrowedOperand::Immediate(Value::Duration(*value)),
        Operand::Float(value) => MirBorrowedOperand::Immediate(Value::Float(*value)),
        Operand::Bool(value) => MirBorrowedOperand::Immediate(Value::Bool(*value)),
        Operand::String(value) => {
            #[cfg(test)]
            MIR_VALUE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
            MirBorrowedOperand::Immediate(Value::String(value.clone().into()))
        }
        Operand::Unit => MirBorrowedOperand::Immediate(Value::Unit),
        Operand::Default(default) => MirBorrowedOperand::Immediate(arg_default_value(*default)?),
    })
}

fn mir_operand_is_array(operand: &Operand, env: &Env) -> Result<bool> {
    match operand {
        Operand::Place(place) | Operand::MovePlace(place) => {
            Ok(matches!(*env.place_ref(place)?, Value::Array(_)))
        }
        _ => Ok(false),
    }
}

fn borrow_mir_string<'a>(operand: &'a Operand, env: &'a Env, call: &str) -> Result<&'a str> {
    match operand {
        Operand::Place(place) => match env.place_borrow(place)? {
            Value::String(value) => Ok(value),
            other => Err(Diagnostic::coded(
                "AU4001",
                format!("`{call}` expects `str`, found `{}`", other.render()),
            )),
        },
        Operand::MovePlace(place) => Err(Diagnostic::new(format!(
            "cannot borrow consuming MIR operand `{place}` in `{call}`"
        ))),
        Operand::String(value) => Ok(value),
        _ => {
            let value = borrow_mir_operand(operand, env)?;
            Err(Diagnostic::coded(
                "AU4001",
                format!(
                    "`{call}` expects `str`, found `{}`",
                    value.as_value().render()
                ),
            ))
        }
    }
}

fn evaluate_borrowed_length_member(
    receiver: &Value,
    field: &str,
    args: &[MirArg],
) -> Option<Result<Value>> {
    let length = match (receiver, field) {
        (Value::String(text), "len") => text.chars().count(),
        (Value::String(text), "byte_len") => text.len(),
        (Value::Vec(vector), "len") => vector.elements.len(),
        (Value::Array(array), "len") => array.len(),
        (Value::Map(map), "len") => map.entries.len(),
        (Value::Set(set), "len") => set.elements.len(),
        _ => return None,
    };
    if !args.is_empty() {
        return Some(Err(Diagnostic::new(format!(
            "`{field}` does not take arguments"
        ))));
    }
    Some(Ok(Value::Int(IntegerValue::from_literal(length as u128))))
}

fn take_mir_operand(operand: &Operand, env: &mut Env) -> Result<Value> {
    match operand {
        Operand::Place(place) => env.read_place(place),
        Operand::MovePlace(place) => env.take_place(place),
        Operand::Function { name, signature } => Ok(mir_function_value(name, signature)),
        Operand::Int(value) => Ok(Value::Int(IntegerValue::from_literal(*value))),
        Operand::Duration(value) => Ok(Value::Duration(*value)),
        Operand::Float(value) => Ok(Value::Float(*value)),
        Operand::Bool(value) => Ok(Value::Bool(*value)),
        Operand::String(value) => Ok(Value::String(value.clone().into())),
        Operand::Unit => Ok(Value::Unit),
        Operand::Default(default) => arg_default_value(*default),
    }
}

/// The arguments of a resolved op's call, which MIR binds in parameter
/// order, named after their parameters, without the omitted ones. The
/// built-in evaluators then apply their own defaults for those.
fn name_bound_args(op: RuntimeOp, args: &[MirArg]) -> Vec<MirArg> {
    op.params()
        .iter()
        .zip(args)
        .filter(|(_, argument)| argument.value != Operand::Default(ArgDefault::Omitted))
        .map(|(param, argument)| MirArg {
            name: Some(param.name.to_string()),
            ..argument.clone()
        })
        .collect()
}

/// The value a default argument stands for. An omitted one has none: the
/// runtime op call leaves it out before it binds its arguments.
fn arg_default_value(default: ArgDefault) -> Result<Value> {
    Ok(match default {
        ArgDefault::Omitted => {
            return Err(Diagnostic::new(
                "an omitted MIR argument has no value outside a runtime operation call",
            ))
        }
        ArgDefault::Int64(value) => Value::Int(IntegerValue::from_i64(value)),
        ArgDefault::Int32(value) => Value::Int(IntegerValue::from_i32(value)),
        ArgDefault::EmptyStrDict => Value::Map(MapValue {
            key_type: Type::named("str").into(),
            value_type: Type::named("str").into(),
            entries: DictEntries::new(),
        }),
        ArgDefault::StdioNull => process_stdio_null(),
        ArgDefault::StdioInherit => process_stdio_inherit(),
        ArgDefault::RestartOnFailure => Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from_static("process.RestartPolicy"),
            variant_name: RuntimeName::from_static("OnFailure"),
            payloads: Vec::new().into(),
        }),
        ArgDefault::Milliseconds(milliseconds) => {
            Value::Duration(i128::from(milliseconds) * crate::runtime_value::NANOS_PER_MILLISECOND)
        }
    })
}

fn bind_mir_arg_refs<'a>(expected_names: &[&str], args: &'a [MirArg]) -> Result<Vec<&'a MirArg>> {
    let mut values = vec![None; expected_names.len()];
    let mut next_positional = 0usize;
    for argument in args {
        if let Some(name) = argument.name.as_deref() {
            let Some(index) = expected_names
                .iter()
                .position(|candidate| *candidate == name)
            else {
                return Err(Diagnostic::new(format!("unknown MIR argument `{name}`")));
            };
            values[index] = Some(argument);
            continue;
        }
        while next_positional < values.len() && values[next_positional].is_some() {
            next_positional += 1;
        }
        if next_positional >= values.len() {
            return Err(Diagnostic::new("too many MIR arguments"));
        }
        values[next_positional] = Some(argument);
        next_positional += 1;
    }
    values
        .into_iter()
        .map(|argument| argument.ok_or_else(|| Diagnostic::new("missing MIR argument")))
        .collect()
}

fn mir_json_variant<'a>(value: &'a Value, call: &str) -> Result<&'a EnumVariantValue> {
    match value {
        Value::EnumVariant(variant)
            if nominal_runtime_base_name(&variant.enum_name) == "json.Value" =>
        {
            Ok(variant)
        }
        other => Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`{call}` expected a runtime `json.Value`, found `{}`",
                other.render()
            ),
        )),
    }
}

fn mir_json_exact_payload<'a>(
    value: &'a Value,
    expected_variant: &str,
    call: &str,
) -> Result<Option<&'a Value>> {
    let variant = mir_json_variant(value, call)?;
    if variant.variant_name != expected_variant {
        return Ok(None);
    }
    match variant.payloads.values() {
        [payload] => Ok(Some(payload)),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value.{expected_variant}` payload in `{call}`"),
        )),
    }
}

fn mir_json_into_exact_payload(
    value: Value,
    expected_variant: &str,
    call: &str,
) -> Result<Option<Value>> {
    let Value::EnumVariant(mut variant) = value else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{call}` expected a runtime `json.Value`"),
        ));
    };
    if nominal_runtime_base_name(&variant.enum_name) != "json.Value" {
        return Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`{call}` expected enum `json.Value`, found `{}`",
                nominal_runtime_base_name(&variant.enum_name)
            ),
        ));
    }
    if variant.variant_name != expected_variant {
        return Ok(None);
    }
    if variant.payloads.len() != 1 {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value.{expected_variant}` payload in `{call}`"),
        ));
    }
    Ok(variant.payloads.values_mut().pop())
}

fn mir_json_indent(value: &Value) -> Result<Option<i64>> {
    let payload = match value {
        Value::Unit => return Ok(None),
        Value::Union(union) => match &*union.payload {
            Value::Unit => return Ok(None),
            payload => payload,
        },
        other => other,
    };
    match payload {
        Value::Int(value) if json_int_metadata_is_exact(value) => value
            .as_i128()
            .and_then(|value| i64::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| {
                Diagnostic::coded(
                    "AU4001",
                    "`json::dumps` expects `indent` to contain an `int64`",
                )
            }),
        Value::Int(_) => Err(Diagnostic::coded(
            "AU4001",
            "`json::dumps` expects `indent` to contain an `int64`",
        )),
        _ => Err(Diagnostic::coded(
            "AU4001",
            "`json::dumps` expects `indent` to be `int64 | None`",
        )),
    }
}

fn malformed_json_variant_metadata(expected: &str, call: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4001",
        format!("malformed runtime `json.Value.{expected}` payload in `{call}`"),
    )
}

fn evaluate_json_mir_host_call(
    name: &str,
    args: &[MirArg],
    env: &mut Env,
) -> Option<Result<Value>> {
    let result = match name {
        "json::parse" => {
            let bound = match bind_mir_arg_refs(&["text"], args) {
                Ok(bound) => bound,
                Err(error) => return Some(Err(error)),
            };
            if aura_runtime::builtin_limit::active() {
                return Some(
                    borrow_mir_string(&bound[0].value, env, name)
                        .and_then(aura_runtime::runtime_value::json_parse_on_caller),
                );
            }
            let prepared = prepare_json_codec_source(|| {
                borrow_mir_string(&bound[0].value, env, name).and_then(clone_json_codec_source)
            });
            let (text, reservation) = match prepared {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            json_parse_owned_to_runtime(text, reservation)
        }
        "json::dumps" => {
            let bound = match bind_mir_arg_refs(&["value", "indent"], args) {
                Ok(bound) => bound,
                Err(error) => return Some(Err(error)),
            };
            let indent = match borrow_mir_operand(&bound[1].value, env) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let indent = match mir_json_indent(indent.as_value()) {
                Ok(indent) => indent,
                Err(error) => return Some(Err(error)),
            };
            let value = match borrow_mir_operand(&bound[0].value, env) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let converted = match runtime_value_to_json(value.as_value()) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            json_codec::dumps(&converted, indent)
                .map(Value::string)
                .map_err(json_dump_error_to_diagnostic)
        }
        "json::is_null" => {
            let bound = match bind_mir_arg_refs(&["value"], args) {
                Ok(bound) => bound,
                Err(error) => return Some(Err(error)),
            };
            let value = match borrow_mir_operand(&bound[0].value, env) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let variant = match mir_json_variant(value.as_value(), name) {
                Ok(variant) => variant,
                Err(error) => return Some(Err(error)),
            };
            if variant.variant_name == "Null" && !variant.payloads.is_empty() {
                return Some(Err(Diagnostic::coded(
                    "AU4001",
                    "malformed runtime `json.Value.Null` payload in `json::is_null`",
                )));
            }
            Ok(Value::Bool(variant.variant_name == "Null"))
        }
        "json::as_bool" | "json::as_int" | "json::as_float" => {
            let bound = match bind_mir_arg_refs(&["value"], args) {
                Ok(bound) => bound,
                Err(error) => return Some(Err(error)),
            };
            let value = match borrow_mir_operand(&bound[0].value, env) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let expected = match name {
                "json::as_bool" => "Bool",
                "json::as_int" => "Int",
                "json::as_float" => "Float",
                _ => unreachable!(),
            };
            let member = match expected {
                "Bool" => Type::named("bool"),
                "Int" => Type::named("int64"),
                _ => Type::named("float64"),
            };
            match mir_json_exact_payload(value.as_value(), expected, name) {
                Ok(Some(Value::Bool(value))) if expected == "Bool" => {
                    Ok(optional_present(member, Value::Bool(*value)))
                }
                Ok(Some(Value::Int(value)))
                    if expected == "Int" && json_int_metadata_is_exact(value) =>
                {
                    Ok(optional_present(member, Value::Int(*value)))
                }
                Ok(Some(Value::Float(value))) if expected == "Float" => {
                    Ok(optional_present(member, Value::Float(*value)))
                }
                Ok(Some(_)) => Err(malformed_json_variant_metadata(expected, name)),
                Ok(None) => Ok(optional_absent(member)),
                Err(error) => Err(error),
            }
        }
        "json::into_string" | "json::into_array" | "json::into_object" => {
            let bound = match bind_mir_arg_refs(&["value"], args) {
                Ok(bound) => bound,
                Err(error) => return Some(Err(error)),
            };
            let value = match take_mir_operand(&bound[0].value, env) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let expected = match name {
                "json::into_string" => "String",
                "json::into_array" => "Array",
                "json::into_object" => "Object",
                _ => unreachable!(),
            };
            let member = crate::runtime_value::json_into_member_type(expected);
            match mir_json_into_exact_payload(value, expected, name) {
                Ok(Some(Value::String(value))) if expected == "String" => {
                    Ok(optional_present(member, Value::String(value)))
                }
                Ok(Some(Value::Vec(value)))
                    if expected == "Array" && json_array_metadata_is_exact(&value) =>
                {
                    Ok(optional_present(member, Value::Vec(value)))
                }
                Ok(Some(Value::Map(value)))
                    if expected == "Object" && json_object_metadata_is_exact(&value) =>
                {
                    Ok(optional_present(member, Value::Map(value)))
                }
                Ok(Some(_)) => Err(malformed_json_variant_metadata(expected, name)),
                Ok(None) => Ok(optional_absent(member)),
                Err(error) => Err(error),
            }
        }
        _ => return None,
    };
    Some(result)
}

fn evaluate_bytes_mir_host_call(name: &str, args: &[MirArg], env: &Env) -> Option<Result<Value>> {
    if text_methods::is_bytes_search_builtin(name) {
        let pattern_name = match name {
            "bytes::starts_with" => "prefix",
            "bytes::ends_with" => "suffix",
            _ => "needle",
        };
        let bound = match bind_mir_arg_refs(&["value", pattern_name], args) {
            Ok(bound) => bound,
            Err(error) => return Some(Err(error)),
        };
        let mut operands = Vec::with_capacity(2);
        for argument in &bound {
            let operand = borrow_mir_operand(&argument.value, env)
                .and_then(|value| text_methods::bytes_search_operand(name, value.as_value()));
            match operand {
                Ok(operand) => operands.push(operand),
                Err(error) => return Some(Err(error)),
            }
        }
        return Some(Ok(text_methods::evaluate_bytes_search(
            name,
            &operands[0],
            &operands[1],
        )));
    }
    let expected_name = match name {
        "bytes::hex_encode" | "bytes::base64_encode" | "bytes::sha256" | "str.to_bytes" => "value",
        "bytes::hex_decode" | "bytes::base64_decode" | "bytes::sha256_string" => "text",
        "str.from_bytes" => "bytes",
        _ => return None,
    };
    let bound = match bind_mir_arg_refs(&[expected_name], args) {
        Ok(bound) => bound,
        Err(error) => return Some(Err(error)),
    };
    if name == "str.to_bytes" {
        if let Operand::String(text) = &bound[0].value {
            return Some(evaluate_string_to_bytes_host_ref(text));
        }
    }
    let value = match borrow_mir_operand(&bound[0].value, env) {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    evaluate_bytes_host_builtin_ref(name, value.as_value())
}

fn collect_queue_handles(value: &Value, queues: &mut Vec<ChannelValue>) {
    match value {
        Value::Channel(queue) => queues.push(queue.clone()),
        Value::Tuple(tuple) => {
            for element in &tuple.elements {
                collect_queue_handles(element, queues);
            }
        }
        Value::Vec(vector) => {
            for element in vector.elements.value_refs().unwrap_or_default() {
                collect_queue_handles(element, queues);
            }
        }
        Value::Set(set) => {
            for element in &set.elements {
                collect_queue_handles(element, queues);
            }
        }
        Value::Map(map) => {
            for (key, value) in &map.entries {
                collect_queue_handles(key, queues);
                collect_queue_handles(value, queues);
            }
        }
        Value::Instance(instance) => {
            for value in instance.fields.map().values() {
                collect_queue_handles(value, queues);
            }
        }
        Value::EnumVariant(variant) => {
            for payload in variant.payloads.values() {
                collect_queue_handles(payload, queues);
            }
        }
        _ => {}
    }
}

impl MirRuntime {
    #[cfg(test)]
    fn new(
        module: MirModule,
        stdout: Arc<Mutex<String>>,
        cancellation: CancellationContext,
    ) -> Self {
        Self::new_with_stdout_sink(module, stdout, None, cancellation)
    }

    #[cfg(test)]
    fn new_with_stdout_sink(
        module: MirModule,
        stdout: Arc<Mutex<String>>,
        stdout_sink: Option<StdoutSink>,
        cancellation: CancellationContext,
    ) -> Self {
        Self::new_with_stdout_sink_and_program_args(
            module,
            stdout,
            stdout_sink,
            cancellation,
            Arc::new(Vec::new()),
            true,
        )
    }

    fn new_with_stdout_sink_and_program_args(
        module: MirModule,
        stdout: Arc<Mutex<String>>,
        stdout_sink: Option<StdoutSink>,
        cancellation: CancellationContext,
        program_args: Arc<Vec<String>>,
        trusted_ffi: bool,
    ) -> Self {
        let safepoints_enabled = module_uses_lightweight_tasks(&module);
        let mut functions = HashMap::new();
        for function in &module.functions {
            functions.insert(function.name.clone(), function.clone());
        }
        let display_functions = Arc::new(
            module
                .functions
                .iter()
                .filter_map(|function| {
                    crate::mir::display_wrapper_type_name(&function.name)
                        .map(|type_name| (type_name.to_string(), function.name.clone()))
                })
                .collect::<HashMap<_, _>>(),
        );
        let float32_slots = Arc::new(crate::mir::float32_slots(&module));
        let mut classes = HashMap::new();
        for class in &module.classes {
            classes.insert(class.name.clone(), class.clone());
        }
        let trait_impls = module.trait_impls.clone();
        let union_layouts = Arc::new(
            module
                .unions
                .iter()
                .map(|plan| {
                    (
                        crate::union_layout::union_plan_key(&plan.union_type),
                        plan.clone(),
                    )
                })
                .collect::<HashMap<_, _>>(),
        );
        Self {
            raw_memory_allowed: true,
            borrowed_raw_cells: Default::default(),
            raw_parameters: Arc::new(raw_cells::parameter_layouts(&module)),
            has_owner_hooks: module.classes.iter().any(|class| {
                class
                    .methods
                    .iter()
                    .any(|method| method.name == crate::sema::DROP_HOOK)
            }),
            module: Arc::new(module),
            union_layouts,
            safepoints_enabled,
            recursive_functions: None,
            functions: Arc::new(functions),
            display_functions,
            float32_slots,
            classes: Arc::new(classes),
            trait_impls: Arc::new(trait_impls),
            stdout,
            stdout_sink,
            cancellation,
            program_args,
            call_depth: 0,
            call_stack: Vec::new(),
            task_ancestry: Vec::new(),
            return_type_stack: Vec::new(),
            eval_budget: None,
            constant_states: Arc::new(Mutex::new(HashMap::new())),
            pending_returned_view_projection: None,
            outgoing_returned_view_projection: None,
            generator_body: false,
            callback_closures: Arc::new(Mutex::new(HashMap::new())),
            trusted_ffi,
        }
    }

    /// Lightweight placeholder swapped into `self` while ownership of the live
    /// interpreter is temporarily transferred to `CALLBACK_RUNTIME` during an
    /// `extern "C"` call.
    fn placeholder_from(other: &Self) -> Self {
        Self {
            module: Arc::clone(&other.module),
            union_layouts: Arc::clone(&other.union_layouts),
            safepoints_enabled: other.safepoints_enabled,
            recursive_functions: other.recursive_functions.clone(),
            functions: Arc::clone(&other.functions),
            display_functions: Arc::clone(&other.display_functions),
            float32_slots: Arc::clone(&other.float32_slots),
            classes: Arc::clone(&other.classes),
            trait_impls: Arc::clone(&other.trait_impls),
            stdout: Arc::clone(&other.stdout),
            stdout_sink: None,
            cancellation: other.cancellation.clone(),
            program_args: Arc::clone(&other.program_args),
            call_depth: 0,
            call_stack: Vec::new(),
            task_ancestry: Vec::new(),
            return_type_stack: Vec::new(),
            constant_states: Arc::clone(&other.constant_states),
            pending_returned_view_projection: None,
            outgoing_returned_view_projection: None,
            generator_body: false,
            callback_closures: Arc::clone(&other.callback_closures),
            trusted_ffi: other.trusted_ffi,
            raw_memory_allowed: other.raw_memory_allowed,
            borrowed_raw_cells: Default::default(),
            raw_parameters: Arc::clone(&other.raw_parameters),
            has_owner_hooks: other.has_owner_hooks,
            eval_budget: None,
        }
    }

    /// Renders a value for `print`, `str`, and f-strings: every class
    /// instance or enum variant whose type implements `Display` renders
    /// through its implementation, at any depth.
    fn render_display(&mut self, value: &Value) -> Result<String> {
        let float32_slots = Arc::clone(&self.float32_slots);
        if self.display_functions.is_empty() {
            return value.render_with_slots(None, &float32_slots);
        }
        let display_functions = self.display_functions.clone();
        value.render_with_slots(
            Some(&mut |type_name, node| {
                let function_name = display_functions.get(type_name)?;
                Some(self.call_display_function(function_name, node))
            }),
            &float32_slots,
        )
    }

    fn call_display_function(&mut self, function_name: &str, value: &Value) -> Result<String> {
        let function =
            self.functions.get(function_name).cloned().ok_or_else(|| {
                Diagnostic::new(format!("unknown MIR function `{function_name}`"))
            })?;
        let outcome = self.call_function(
            &function,
            None,
            vec![EvaluatedMirArg {
                name: None,
                value: value.clone(),
                ty: None,
                writeback_place: None,
            }],
        )?;
        match outcome.value.into_result()? {
            Value::String(text) => Ok(text.into_string()),
            other => Err(Diagnostic::new(format!(
                "`Display.display` returned `{}` instead of `str`",
                other.render()
            ))),
        }
    }

    fn read_module_constant(&mut self, key: &str, initializer: &str) -> Result<Arc<Value>> {
        {
            let states = self
                .constant_states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match states.get(key) {
                Some(MirConstantState::Ready(value)) => return Ok(value.clone()),
                Some(MirConstantState::Failed(error)) => return Err(error.clone()),
                Some(MirConstantState::Initializing) => {
                    return Err(Diagnostic::coded(
                        "AU4001",
                        format!(
                        "module constant `{key}` was read while its module was still initializing"
                    ),
                    ))
                }
                None => {}
            }
        }
        if let Some(frozen) = self
            .module
            .constants
            .iter()
            .find(|constant| constant.key == key)
            .and_then(|constant| constant.frozen.as_ref())
        {
            let value = Arc::new(frozen.thaw());
            self.constant_states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key.to_string(), MirConstantState::Ready(value.clone()));
            return Ok(value);
        }
        self.constant_states
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.to_string(), MirConstantState::Initializing);
        let function = self.functions.get(initializer).cloned().ok_or_else(|| {
            Diagnostic::new(format!(
                "missing MIR initializer `{initializer}` for module constant `{key}`"
            ))
        })?;
        match self
            .call_function(&function, None, Vec::new())
            .and_then(|outcome| outcome.value.into_result())
        {
            Ok(value) => {
                let stored = Arc::new(value);
                self.constant_states
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key.to_string(), MirConstantState::Ready(stored.clone()));
                Ok(stored)
            }
            Err(error) => {
                self.constant_states
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(key.to_string(), MirConstantState::Failed(error.clone()));
                Err(error)
            }
        }
    }

    fn initialize_module_constants(&mut self) -> Result<()> {
        if self
            .module
            .constants
            .iter()
            .any(|cell| cell.state.is_some())
        {
            return Err(Diagnostic::coded(
                "AU4030",
                "mutable module storage requires freestanding execution",
            ));
        }
        let module = Arc::clone(&self.module);
        for constant in &module.constants {
            if constant.frozen.is_some() {
                continue;
            }
            let _ = self.read_module_constant(&constant.key, &constant.initializer)?;
        }
        Ok(())
    }

    fn cleanup_module_constants(&mut self) {
        let mut states = self
            .constant_states
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for constant in self.module.constants.iter().rev() {
            states.remove(&constant.key);
        }
    }

    fn annotate_runtime_trap_once(&self, mut error: Diagnostic) -> Diagnostic {
        if error.capture_runtime_frames_once(Vec::new(), Vec::new()) {
            // A trap propagates through each suspended interpreter call. Take
            // its snapshot once, copying only the frames the diagnostic keeps.
            let mut snapshot = |outer: &[RuntimeCallFrame]| {
                let chain = self.call_stack.iter().rev().chain(outer.iter());
                let total = self.call_stack.len() + outer.len();
                if total <= 2 * TRACE_FRAMES_PER_END {
                    error.call_frames = chain.cloned().collect();
                } else {
                    let inner = chain.clone().take(TRACE_FRAMES_PER_END);
                    let outer = chain.skip(total - TRACE_FRAMES_PER_END);
                    error.call_frames = inner.chain(outer).cloned().collect();
                    error.set_omitted_call_frames(
                        TRACE_FRAMES_PER_END,
                        total - 2 * TRACE_FRAMES_PER_END,
                    );
                }
            };
            if self.generator_body {
                GENERATOR_RESUMERS.with(|frames| {
                    snapshot(
                        frames
                            .borrow()
                            .last()
                            .map(Vec::as_slice)
                            .unwrap_or_default(),
                    )
                });
            } else {
                snapshot(&[]);
            }
            error.task_ancestry = self.task_ancestry.iter().rev().cloned().collect();
        }
        error
    }

    fn find_trait_impl_method(&self, receiver_ty: &Type, field: &str) -> Option<&MirMethod> {
        self.find_trait_impl_method_for_trait(receiver_ty, None, field, &[])
    }

    fn find_trait_impl_method_for_trait(
        &self,
        receiver_ty: &Type,
        trait_name: Option<&str>,
        field: &str,
        trait_args: &[Type],
    ) -> Option<&MirMethod> {
        let mut best = None;
        let mut best_specificity = 0usize;
        for trait_impl in self.trait_impls.iter() {
            if trait_name.is_some_and(|name| trait_impl.trait_name != name) {
                continue;
            }
            let mut type_params = std::collections::BTreeSet::new();
            collect_type_params_from_type(&trait_impl.for_type, &mut type_params);
            let mut substitutions = HashMap::new();
            if !crate::sema::type_pattern_matches(
                &trait_impl.for_type,
                receiver_ty,
                &type_params,
                &mut substitutions,
            ) {
                continue;
            }
            if !trait_impl.matches_trait_args(trait_args, &substitutions) {
                continue;
            }
            for method in &trait_impl.methods {
                if method.name == field {
                    let specificity = crate::sema::trait_impl_specificity_parts(
                        &trait_impl.for_type,
                        &trait_impl.trait_args,
                    );
                    if best.is_none() || specificity > best_specificity {
                        best = Some(method);
                        best_specificity = specificity;
                    }
                }
            }
        }
        best
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_resolved_trait_method_call(
        &mut self,
        receiver: Value,
        receiver_ty: &Type,
        trait_object: Option<Arc<Type>>,
        field: &str,
        method: MirMethod,
        receiver_place: Option<&str>,
        args: &[MirArg],
        expected_return_type: Option<&Type>,
        env: &mut Env,
    ) -> Result<Value> {
        let function = self
            .functions
            .get(&method.function_name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "unknown MIR method body `{}`",
                    method.function_name
                ))
            })?;
        let evaluated_args = evaluate_named_args(args, env)?;
        let writeback_places = evaluated_args
            .iter()
            .map(|argument| argument.writeback_place.clone())
            .collect::<Vec<_>>();
        self.lend_argument_owners(env, &evaluated_args)?;
        if method.receiver == Some(MirReceiverKind::BorrowMut) {
            self.lend_mutable_owner(env, receiver_place, &receiver)?;
        }
        let outcome = self.call_function_with_receiver_type(
            &function,
            Some(receiver),
            evaluated_args,
            expected_return_type,
            None,
            Some(receiver_ty),
            false,
        )?;
        if method.receiver == Some(MirReceiverKind::BorrowMut) {
            let updated = outcome.updated_receiver.ok_or_else(|| {
                Diagnostic::new(format!(
                    "mutable MIR method `{}` did not return an updated receiver",
                    field
                ))
            })?;
            if let Some(place) = receiver_place {
                let updated = match trait_object {
                    Some(held) => Value::TraitObject(Box::new(TraitObjectValue {
                        held,
                        value: updated,
                    })),
                    None => updated,
                };
                env.write_place(place, updated)?;
            }
        }
        self.apply_borrowed_param_writebacks(
            &function.params,
            &writeback_places,
            outcome.updated_params,
            env,
        )?;
        let value = outcome.value.into_result()?;
        self.publish_returned_view_projection(outcome.returned_view_projection);
        Ok(value)
    }

    fn find_from_trait_impl_method(
        &self,
        source_ty: &Type,
        target_ty: &Type,
    ) -> Option<MirFunction> {
        let mut best = None;
        let mut best_specificity = 0usize;
        for trait_impl in self.trait_impls.iter() {
            if trait_impl.trait_name != "From" || trait_impl.trait_args.len() != 1 {
                continue;
            }
            let mut type_params = std::collections::BTreeSet::new();
            collect_type_params_from_type(&trait_impl.for_type, &mut type_params);
            for trait_arg in &trait_impl.trait_args {
                collect_type_params_from_type(trait_arg, &mut type_params);
            }
            let mut substitutions = HashMap::new();
            if !crate::sema::type_pattern_matches(
                &trait_impl.for_type,
                target_ty,
                &type_params,
                &mut substitutions,
            ) {
                continue;
            }
            if crate::sema::substitute_type(&trait_impl.trait_args[0], &substitutions) != *source_ty
            {
                continue;
            }
            for method in &trait_impl.methods {
                if method.name == "from" {
                    if let Some(function) = self.functions.get(&method.function_name) {
                        let specificity = crate::sema::trait_impl_specificity_parts(
                            &trait_impl.for_type,
                            &trait_impl.trait_args,
                        );
                        if best.is_none() || specificity > best_specificity {
                            best = Some(function.clone());
                            best_specificity = specificity;
                        }
                    }
                }
            }
        }
        best
    }

    fn current_return_type(&self) -> Option<&Type> {
        self.return_type_stack.last()
    }

    fn convert_try_error_via_from(&mut self, payload: Value, source_ty: &Type) -> Result<Value> {
        let Some(Type::Named(return_name, return_args)) = self.current_return_type() else {
            return Err(Diagnostic::new(
                "MIR `try` is only allowed inside a function returning `Result`",
            ));
        };
        if return_name != "Result" || return_args.len() != 2 {
            return Err(Diagnostic::new(
                "MIR `try` is only allowed inside a function returning `Result`",
            ));
        }
        let target_error_ty = return_args[1].clone();
        if source_ty == &target_error_ty {
            return Ok(payload);
        }
        let Some(function) = self.find_from_trait_impl_method(source_ty, &target_error_ty) else {
            return Err(Diagnostic::new(format!(
                "`try` error type `{}` does not match enclosing `Result` error type `{}`",
                source_ty, target_error_ty
            )));
        };
        let outcome = self.call_function_for_target(
            &function,
            None,
            vec![EvaluatedMirArg {
                name: None,
                value: payload,
                ty: Some(source_ty.clone()),
                writeback_place: None,
            }],
            None,
        )?;
        outcome.value.into_result()
    }

    fn find_trait_impl_method_for_class_name(
        &self,
        class_name: &str,
        field: &str,
    ) -> Option<&MirMethod> {
        let mut best = None;
        let mut best_specificity = 0usize;
        let mut ambiguous = false;
        for trait_impl in self.trait_impls.iter() {
            match &trait_impl.for_type {
                Type::Named(name, _) if name == class_name => {
                    for method in &trait_impl.methods {
                        if method.name == field {
                            let specificity = crate::sema::trait_impl_specificity_parts(
                                &trait_impl.for_type,
                                &trait_impl.trait_args,
                            );
                            if best.is_none() || specificity > best_specificity {
                                best = Some(method);
                                best_specificity = specificity;
                                ambiguous = false;
                            } else if specificity == best_specificity {
                                ambiguous = true;
                            }
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        if ambiguous {
            None
        } else {
            best
        }
    }

    /// Enters the module at `entry`, or at its ordinary entry point when
    /// `entry` is absent.
    fn run_entry(&mut self, entry: Option<&str>) -> Result<Value> {
        if let Err(error) = self.initialize_module_constants() {
            self.cleanup_module_constants();
            return Err(error);
        }
        let result = if let Some(entry) = entry {
            let function = self.functions.get(entry).cloned().ok_or_else(|| {
                Diagnostic::new(format!("no entry function named `{entry}` was found"))
            });
            function.and_then(|function| {
                self.call_function(&function, None, Vec::new())
                    .and_then(|outcome| outcome.value.into_result())
            })
        } else {
            self.run_main()
        };
        self.cleanup_module_constants();
        result
    }

    fn run_main(&mut self) -> Result<Value> {
        if let Some(main_fn) = self.functions.get("main").cloned() {
            return self
                .call_function(&main_fn, None, Vec::new())?
                .value
                .into_result();
        }

        let Some(top_level) = self.module.top_level.clone() else {
            return Err(Diagnostic::new(
                "no `main` function or top-level script statements were found",
            ));
        };
        self.call_function(&top_level, None, Vec::new())?
            .value
            .into_result()
    }

    fn infer_value_type(value: &Value) -> Option<Type> {
        match value {
            Value::Union(union) => Some(Type::clone(&union.union_type)),
            Value::Int(value) => Some(Type::named(value.runtime_type_name().unwrap_or("int64"))),
            Value::Float(_) => Some(Type::named("float64")),
            Value::Bool(_) => Some(Type::named("bool")),
            Value::String(_) => Some(Type::named("str")),
            Value::Tuple(tuple) => Some(Type::Tuple(tuple.element_types.to_vec())),
            Value::Vec(vector) => Some(Type::Named(
                "list".to_string(),
                vec![Type::clone(&vector.element_type)],
            )),
            Value::Array(array) => {
                Some(Type::Named("Array".to_string(), vec![array.element_type()]))
            }
            Value::Set(set) => Some(Type::Named(
                "set".to_string(),
                vec![Type::clone(&set.element_type)],
            )),
            Value::Map(map) => Some(Type::Named(
                "dict".to_string(),
                vec![Type::clone(&map.key_type), Type::clone(&map.value_type)],
            )),
            Value::Duration(_) => Some(Type::named("Duration")),
            Value::Rng(_) => Some(Type::named("random.Rng")),
            Value::CollectionStore(_) => Some(Type::named("collections.__Store")),
            Value::Generator(_) => Some(Type::named("iter.GeneratorHandle")),
            Value::TraitObject(object) => Some(Type::clone(&object.held)),
            Value::Range(_) => Some(Type::named("Range")),
            Value::ModuleNamespace(_) => None,
            Value::Function(function) => Some(function.signature.clone()),
            Value::Unit => Some(Type::Unit),
            Value::FfiHandle(handle) => Some(Type::named(handle.type_name())),
            Value::Instance(instance) => Some(Type::named(&instance.class_name)),
            Value::EnumVariant(variant) => match (
                variant.enum_name.as_str(),
                variant.variant_name.as_str(),
                variant.single_payload(),
            ) {
                ("Lookup", "Found", Some(payload)) => Self::infer_value_type(payload)
                    .map(|inner| Type::Named("Lookup".to_string(), vec![inner])),
                ("Lookup", "Missing", _) => {
                    Some(Type::Named("Lookup".to_string(), vec![Type::Unit]))
                }
                ("Poll", "Ready", Some(payload)) => Self::infer_value_type(payload)
                    .map(|inner| Type::Named("Poll".to_string(), vec![inner])),
                ("Poll", "Unavailable", _) => {
                    Some(Type::Named("Poll".to_string(), vec![Type::Unit]))
                }
                ("Result", "Ok", Some(payload)) => Self::infer_value_type(payload)
                    .map(|ok| Type::Named("Result".to_string(), vec![ok, Type::Unit])),
                ("Result", "Err", Some(payload)) => Self::infer_value_type(payload)
                    .map(|err| Type::Named("Result".to_string(), vec![Type::Unit, err])),
                ("SendError", "Closed" | "Cancelled", Some(payload)) => {
                    Self::infer_value_type(payload)
                        .map(|inner| Type::Named("SendError".to_string(), vec![inner]))
                }
                ("Stdio", _, _) => Some(Type::Named("process.Stdio".to_string(), Vec::new())),
                ("ExitStatus", _, _) => {
                    Some(Type::Named("process.ExitStatus".to_string(), Vec::new()))
                }
                ("Wait", _, _) => Some(Type::Named("process.Wait".to_string(), Vec::new())),
                ("Error" | "process.Error", _, _) => {
                    Some(Type::Named("process.Error".to_string(), Vec::new()))
                }
                _ => Some(Type::named(&variant.enum_name)),
            },
            Value::Channel(_) | Value::Task(_) | Value::TaskGroup(_) => None,
            Value::File(_) => Some(Type::Named("fs.File".to_string(), Vec::new())),
            Value::TcpListener(_) => Some(Type::Named("net.TcpListener".to_string(), Vec::new())),
            Value::TcpStream(_) => Some(Type::Named("net.TcpStream".to_string(), Vec::new())),
            Value::UdpSocket(_) => Some(Type::Named("net.UdpSocket".to_string(), Vec::new())),
            Value::UdpDatagram(_) => Some(Type::Named("net.UdpDatagram".to_string(), Vec::new())),
            Value::HttpListener(_) => Some(Type::Named("net.HttpListener".to_string(), Vec::new())),
            Value::HttpExchange(_) => Some(Type::Named("net.HttpExchange".to_string(), Vec::new())),
            Value::HttpResponse(_) => Some(Type::Named("http.Stream".to_string(), Vec::new())),
            Value::Tensor(_) => Some(Type::Named("tensor.Node".to_string(), Vec::new())),
            Value::Sync(handle) => Some(Type::named(handle.type_name())),
            Value::WebSocketListener(_) => {
                Some(Type::Named("net.WebSocketListener".to_string(), Vec::new()))
            }
            Value::WebSocket(_) => Some(Type::Named("net.WebSocket".to_string(), Vec::new())),
            Value::UnixListener(_) => Some(Type::Named("net.UnixListener".to_string(), Vec::new())),
            Value::UnixStream(_) => Some(Type::Named("net.UnixStream".to_string(), Vec::new())),
            Value::TlsListener(_) => Some(Type::Named("net.TlsListener".to_string(), Vec::new())),
            Value::TlsStream(_) => Some(Type::Named("net.TlsStream".to_string(), Vec::new())),
            Value::ProcessChild(_) => Some(Type::Named("process.Child".to_string(), Vec::new())),
            Value::ProcessPipe(_) => Some(Type::Named("process.Pipe".to_string(), Vec::new())),
            Value::ProcessCompleted(_) => {
                Some(Type::Named("process.Completed".to_string(), Vec::new()))
            }
            Value::ProcessSupervisor(_) => {
                Some(Type::Named("process.Supervisor".to_string(), Vec::new()))
            }
        }
    }

    fn infer_instance_type(&self, instance: &InstanceValue) -> Option<Type> {
        let class = self.classes.get(instance.class_name.as_str())?;
        if class.type_params.is_empty() {
            return Some(Type::named(&instance.class_name));
        }

        let mut substitutions = HashMap::new();
        for field in &class.fields {
            let actual_value = instance.fields.map().get(&field.name)?;
            let actual_ty = self.infer_runtime_value_type(actual_value)?;
            collect_runtime_type_substitutions(&field.ty, &actual_ty, &mut substitutions);
        }

        let resolved_args = class
            .type_params
            .iter()
            .map(|type_param| match substitutions.get(type_param).cloned() {
                Some(ty) => ty,
                None => Type::named("Unknown"),
            })
            .collect();
        Some(Type::Named(instance.class_name.to_string(), resolved_args))
    }

    /// Whether the trait object `value` holds a value of exactly `ty`.
    fn trait_object_holds(value: &Value, ty: &Type) -> bool {
        let Value::TraitObject(object) = value else {
            return false;
        };
        let no_params = std::collections::BTreeSet::new();
        crate::sema::type_pattern_matches(ty, &object.held, &no_params, &mut HashMap::new())
    }

    /// The trait object that holds `value`. `static_type` is the type the
    /// value has where it converts, when the frame knows it; a value the
    /// frame knows only by a type parameter is typed by what it holds.
    fn trait_object_value(&self, value: Value, static_type: Option<Type>) -> Value {
        match value {
            Value::TraitObject(_) => value,
            // A trait object holds the active member, never the union.
            Value::Union(union) => {
                let member = crate::union_runtime::active_member_type(&union).cloned();
                self.trait_object_value(union.payload.into_value(), member)
            }
            value => {
                // A value with no type to name cannot be dispatched on, and
                // a call on it says so.
                let held = static_type
                    .filter(|ty| !matches!(ty, Type::TypeParam(_) | Type::Union(_)))
                    .or_else(|| self.infer_runtime_value_type(&value))
                    .unwrap_or_else(|| Type::named("Unknown"));
                Value::TraitObject(Box::new(TraitObjectValue {
                    held: Arc::new(held),
                    value,
                }))
            }
        }
    }

    fn infer_runtime_value_type(&self, value: &Value) -> Option<Type> {
        match value {
            Value::Instance(instance) => self.infer_instance_type(instance),
            Value::EnumVariant(_variant) => Self::infer_value_type(value).map(|ty| match ty {
                Type::Named(name, args)
                    if matches!(name.as_str(), "Lookup" | "Poll") && args == vec![Type::Unit] =>
                {
                    Type::Named(name, vec![Type::named("Unknown")])
                }
                Type::Named(name, args) if name == "Result" && args.contains(&Type::Unit) => {
                    Type::Named(
                        name,
                        args.into_iter()
                            .map(|arg| {
                                if arg == Type::Unit {
                                    Type::named("Unknown")
                                } else {
                                    arg
                                }
                            })
                            .collect(),
                    )
                }
                other => other,
            }),
            _ => Self::infer_value_type(value),
        }
    }

    fn validate_value_fits_type(
        &self,
        value: &Value,
        ty: &Type,
        span: Option<crate::diag::Span>,
    ) -> Result<()> {
        if let Some(bounds) = crate::sema::integer_type_bounds(ty) {
            let Value::Int(value) = value else {
                return Ok(());
            };
            if !value.fits_bounds(bounds) {
                let message = format!("integer value `{}` does not fit in `{}`", value, ty);
                return Err(match span {
                    Some(span) => Diagnostic::at(span, message),
                    None => Diagnostic::new(message),
                });
            }
        }
        Ok(())
    }

    fn coerce_value_to_type(
        &self,
        value: Value,
        ty: &Type,
        span: Option<crate::diag::Span>,
    ) -> Result<Value> {
        let coerced = match (&value, ty) {
            (Value::Int(value), Type::Named(name, args))
                if args.is_empty() && (name.starts_with("int") || name.starts_with("uint")) =>
            {
                match IntegerKind::from_runtime_type_name(name)
                    .and_then(|kind| (*value).with_runtime_kind(kind))
                {
                    Some(value) => Value::Int(value),
                    None => Value::Int(*value),
                }
            }
            (Value::Float(_), Type::Named(name, _)) if name == "float32" || name == "float64" => {
                cast_numeric_value(value, ty, span)?
            }
            (Value::Int(_), Type::Named(name, _)) if name == "float32" || name == "float64" => {
                cast_numeric_value(value, ty, span)?
            }
            (Value::Float(_), Type::Named(name, _))
                if name.starts_with("int") || name.starts_with("uint") =>
            {
                cast_numeric_value(value, ty, span)?
            }
            (Value::Tuple(_), Type::Tuple(element_types)) => {
                let Value::Tuple(tuple) = value else {
                    unreachable!("tuple coercion arm validates the runtime value")
                };
                if tuple.elements.len() != element_types.len() {
                    return Err(Diagnostic::new(format!(
                        "tuple value has {} elements but target type expects {}",
                        tuple.elements.len(),
                        element_types.len()
                    )));
                }
                let elements = tuple
                    .elements
                    .into_iter()
                    .zip(element_types)
                    .map(|(element, element_ty)| {
                        self.coerce_value_to_type(element, element_ty, span)
                    })
                    .collect::<Result<Vec<_>>>()?;
                Value::Tuple(TupleValue {
                    element_types: element_types.clone().into(),
                    elements,
                })
            }
            (Value::Function(function), Type::Function { .. }) => {
                let mut function = function.clone();
                Arc::make_mut(&mut function).signature = ty.clone();
                Value::Function(function)
            }
            (Value::Function(function), Type::Closure { .. }) => {
                let mut function = function.clone();
                Arc::make_mut(&mut function).signature = ty.clone();
                Value::Function(function)
            }
            (Value::Union(_), _) | (_, Type::Union(_)) => {
                crate::union_runtime::coerce_union_boundary(value, ty)
            }
            _ => value,
        };
        self.validate_value_fits_type(&coerced, ty, span)?;
        Ok(coerced)
    }

    fn resolve_place_type(&self, place: &str, env: &Env) -> Option<Type> {
        let segments = split_place_segments(place).ok()?;
        let (root, rest) = segments.split_first()?;
        let mut current = if let Some(ty) = env.place_type(root).cloned() {
            ty
        } else {
            let value = env.read_place(root).ok()?;
            self.infer_runtime_value_type(&value)?
        };

        let mut index = 0usize;
        while index < rest.len() {
            let segment = &rest[index];
            current = match current {
                Type::Tuple(elements) => {
                    let tuple_index = segment.parse::<usize>().ok()?;
                    elements.get(tuple_index)?.clone()
                }
                Type::Named(class_name, args) => {
                    let class = self.classes.get(&class_name)?;
                    let field = class.fields.iter().find(|field| field.name == *segment)?;
                    let substitutions = class
                        .type_params
                        .iter()
                        .cloned()
                        .zip(args)
                        .collect::<HashMap<_, _>>();
                    substitute_type(&field.ty, &substitutions)
                }
                _ => return None,
            };
            index += 1;
        }

        Some(current)
    }

    fn resolve_operand_type(&self, operand: &Operand, env: &Env) -> Option<Type> {
        match operand {
            Operand::Place(place) | Operand::MovePlace(place) => {
                self.resolve_place_type(place, env)
            }
            Operand::Function { signature, .. } => Some(signature.as_ref().clone()),
            Operand::Int(_) => Some(Type::named("int64")),
            Operand::Duration(_) => Some(Type::named("Duration")),
            Operand::Float(_) => Some(Type::named("float64")),
            Operand::Bool(_) => Some(Type::named("bool")),
            Operand::String(_) => Some(Type::named("str")),
            Operand::Unit => Some(Type::Unit),
            Operand::Default(default) => default.ty(),
        }
    }

    fn call_function(
        &mut self,
        function: &MirFunction,
        receiver: Option<Value>,
        args: Vec<EvaluatedMirArg>,
    ) -> Result<CallOutcome> {
        self.call_function_for_target(function, receiver, args, None)
    }

    fn call_function_for_target(
        &mut self,
        function: &MirFunction,
        receiver: Option<Value>,
        args: Vec<EvaluatedMirArg>,
        expected_return_type: Option<&Type>,
    ) -> Result<CallOutcome> {
        self.call_function_with_receiver_type(
            function,
            receiver,
            args,
            expected_return_type,
            None,
            None,
            false,
        )
    }

    fn call_function_for_value(
        &mut self,
        function: &MirFunction,
        args: Vec<EvaluatedMirArg>,
        signature: &Type,
        expected_return_type: Option<&Type>,
    ) -> Result<CallOutcome> {
        self.call_function_with_receiver_type(
            function,
            None,
            args,
            expected_return_type,
            Some(signature),
            None,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn call_function_with_receiver_type(
        &mut self,
        function: &MirFunction,
        receiver: Option<Value>,
        args: Vec<EvaluatedMirArg>,
        expected_return_type: Option<&Type>,
        concrete_function_type: Option<&Type>,
        receiver_type: Option<&Type>,
        registered_exit: bool,
    ) -> Result<CallOutcome> {
        // A returned-view projection belongs to one Aura invocation. In
        // particular, cleanup runs after ReturnLoan and may itself call a
        // returned-view function. Keep that nested handoff inside the nested
        // call and return the completed descriptor alongside the value.
        let caller_projection = self.pending_returned_view_projection.take();
        let caller_outgoing_projection = self.outgoing_returned_view_projection.take();
        let outcome = self.call_function_with_receiver_type_unscoped(
            function,
            receiver,
            args,
            expected_return_type,
            concrete_function_type,
            receiver_type,
            registered_exit,
        );
        // A callee can directly consume a returned view without forwarding
        // it. Discard that unconsumed child token; only ReturnLoan constitutes
        // this invocation's outgoing handoff.
        self.pending_returned_view_projection = None;
        let returned_view_projection = self.outgoing_returned_view_projection.take();
        self.pending_returned_view_projection = caller_projection;
        self.outgoing_returned_view_projection = caller_outgoing_projection;
        outcome.map(|mut outcome| {
            outcome.returned_view_projection = returned_view_projection;
            outcome
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn call_function_with_receiver_type_unscoped(
        &mut self,
        function: &MirFunction,
        receiver: Option<Value>,
        args: Vec<EvaluatedMirArg>,
        expected_return_type: Option<&Type>,
        concrete_function_type: Option<&Type>,
        receiver_type: Option<&Type>,
        registered_exit: bool,
    ) -> Result<CallOutcome> {
        if let Some(budget) = &self.eval_budget {
            budget.check_memory((self.call_depth + 1).saturating_mul(128 * 1024))?;
        }
        let borrowed_cells = std::mem::take(&mut self.borrowed_raw_cells);
        // The headroom excludes the allocator's guard layout, so a probe that
        // passes leaves at least the reserve of writable stack for the frames
        // this call pushes before its own callees probe again.
        // Nothing else bounds the depth of calls: a call chain may be as
        // deep as the stack it runs on allows.
        if let Some(headroom) = crate::runtime_value::task_stack_headroom() {
            // A frame that registers an Aura exit must have room to enter the
            // exit before it releases its own interpreter frames. Keep the
            // ordinary guard in force for the exit and everything it calls.
            // A registered exit spends the extra space already set aside.
            // MIR without resolved cleanup callees can also call Aura code.
            let needs_exit_space = !registered_exit
                && headroom < 2 * TASK_STACK_HEADROOM_RESERVE
                && function.blocks.iter().any(|block| {
                    block.instructions.iter().any(|instruction| {
                        matches!(
                            instruction,
                            Instruction::PushCleanup {
                                callee: None | Some(crate::mir::CleanupCallee::Method { .. }),
                                ..
                            }
                        )
                    })
                });
            if headroom < TASK_STACK_HEADROOM_RESERVE || needs_exit_space {
                return Err(Diagnostic::coded_at(
                    "AU4005",
                    function.span,
                    format!(
                        "call stack exhausted while calling `{}`",
                        public_runtime_function_name(&function.name),
                    ),
                )
                .with_help(
                    "the calls are nested too deeply for this task's stack; a task started with `start_with_stack` gets a larger one",
                ));
            }
        }
        // Supplied arguments have already been evaluated in source order.
        // Bind them to declaration slots, then evaluate target-owned defaults
        // freshly in declaration order before entering the selected function's
        // call frame.
        let bound_args =
            self.bind_function_args(function, args, expected_return_type, concrete_function_type)?;
        let public_function_name = public_runtime_function_name(&function.name);
        self.call_stack.push(RuntimeCallFrame {
            function: public_function_name,
            span: RuntimeSourceSpan::point(function.source_path.clone(), function.span),
        });
        self.call_depth += 1;
        let outcome = (|| {
            let mut substitutions = HashMap::new();
            if let Some(receiver_type) = receiver_type {
                if let Some(receiver_local) = function
                    .local_types
                    .iter()
                    .find(|local| local.name == "self")
                {
                    collect_runtime_type_substitutions(
                        &receiver_local.ty,
                        receiver_type,
                        &mut substitutions,
                    );
                }
            }
            if let Some(expected_return_type) = expected_return_type {
                collect_runtime_type_substitutions(
                    &function.return_type,
                    expected_return_type,
                    &mut substitutions,
                );
            }
            collect_function_signature_substitutions(
                function,
                concrete_function_type,
                &mut substitutions,
            );
            for (param, argument) in function.params.iter().zip(bound_args.iter()) {
                if let Some(actual_ty) = argument
                    .ty
                    .clone()
                    .or_else(|| self.infer_runtime_value_type(&argument.value))
                {
                    collect_runtime_type_substitutions(&param.ty, &actual_ty, &mut substitutions);
                }
            }

            let mut env = Env {
                raw_cells: borrowed_cells,
                ..Default::default()
            };
            if self.has_owner_hooks {
                env.lexical_owners.extend(
                    function
                        .blocks
                        .iter()
                        .flat_map(|block| &block.instructions)
                        .filter_map(|instruction| match instruction {
                            Instruction::EndOwner { place } => Some(place.clone()),
                            _ => None,
                        }),
                );
                if env.lexical_owners.contains("self") {
                    env.owner_order.push("self".to_string());
                }
            }
            for local in &function.local_types {
                env.set_place_type(&local.name, substitute_type(&local.ty, &substitutions));
            }
            if function.receiver.is_some() {
                let Some(receiver) = receiver else {
                    return Err(Diagnostic::new(format!(
                        "MIR function `{}` is missing its receiver",
                        function.name
                    )));
                };
                let receiver_ty = receiver_type
                    .cloned()
                    .or_else(|| self.infer_runtime_value_type(&receiver))
                    .unwrap_or(Type::named("Unknown"));
                env.define_typed("self", receiver_ty, receiver);
            }

            for (param, argument) in function.params.iter().zip(bound_args) {
                if env.lexical_owners.contains(&param.name) {
                    env.owner_order.push(param.name.clone());
                }
                let ty = substitute_type(&param.ty, &substitutions);
                let value = self.coerce_value_to_type(argument.value, &ty, None)?;
                env.define_typed(&param.name, ty, value);
            }

            let return_type = substitute_type(&function.return_type, &substitutions);
            self.return_type_stack.push(return_type);
            env.type_args = substitutions;
            let value = match panic::catch_unwind(AssertUnwindSafe(|| {
                self.execute_function(function, &mut env)
            })) {
                Ok(result) => CallValueOutcome::Completed(result),
                Err(payload) if payload.is::<TaskCancelledSignal>() => CallValueOutcome::Cancelled,
                Err(payload) => panic::resume_unwind(payload),
            };
            self.return_type_stack.pop();
            let updated_receiver = if function.receiver == Some(MirReceiverKind::BorrowMut) {
                Some(try_clone_mir_value(&*env.place_ref("self")?)?)
            } else {
                None
            };
            let mut updated_params = Vec::new();
            for (index, param) in function.params.iter().enumerate() {
                if param.passing == MirReceiverKind::BorrowMut {
                    updated_params
                        .push((index, try_clone_mir_value(&*env.place_ref(&param.name)?)?));
                }
            }
            let value = match value {
                CallValueOutcome::Completed(Ok(return_value)) => {
                    let mut generator_places = env
                        .values
                        .iter()
                        .filter(|(name, held)| {
                            let borrowed_self = name.as_str() == "self"
                                && matches!(
                                    function.receiver,
                                    Some(MirReceiverKind::Borrow | MirReceiverKind::BorrowMut)
                                );
                            let borrowed_param = function.params.iter().any(|param| {
                                &param.name == *name && param.passing != MirReceiverKind::Value
                            });
                            !borrowed_self && !borrowed_param && owns_generator(held)
                        })
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<_>>();
                    // Close in the reverse of the order the places were first
                    // assigned, as the end of a scope releases its values.
                    generator_places.sort();
                    if generator_places.len() > 1 {
                        let first_assigned = |place: &String| {
                            function
                                .blocks
                                .iter()
                                .flat_map(|block| &block.instructions)
                                .position(|instruction| {
                                    matches!(
                                        instruction,
                                        Instruction::Assign { target, .. } if target == place
                                    )
                                })
                                .unwrap_or(usize::MAX)
                        };
                        generator_places
                            .sort_by_cached_key(|place| std::cmp::Reverse(first_assigned(place)));
                    }
                    let mut close_error = None;
                    for place in generator_places {
                        if let Some(released) = env.values.remove(&place) {
                            if let Err(error) = self.close_released_generators(released) {
                                close_error = Some(self.annotate_runtime_trap_once(error));
                                break;
                            }
                        }
                    }
                    match close_error {
                        Some(error) => CallValueOutcome::Completed(Err(error)),
                        None => CallValueOutcome::Completed(Ok(return_value)),
                    }
                }
                other => other,
            };
            let value = if self.has_owner_hooks {
                match (value, self.drop_frame_owners(&mut env)) {
                    (CallValueOutcome::Completed(Ok(_)), Err(error)) => {
                        CallValueOutcome::Completed(Err(error))
                    }
                    (outcome, _) => outcome,
                }
            } else {
                value
            };
            Ok(CallOutcome {
                value,
                updated_receiver,
                updated_params,
                returned_view_projection: None,
            })
        })();
        self.call_depth -= 1;
        let outcome = outcome.map_err(|error| self.annotate_runtime_trap_once(error));
        self.call_stack.pop();
        outcome
    }

    fn publish_returned_view_projection(&mut self, projection: Option<String>) {
        self.pending_returned_view_projection = projection;
    }

    fn bind_function_args(
        &mut self,
        function: &MirFunction,
        args: Vec<EvaluatedMirArg>,
        expected_return_type: Option<&Type>,
        concrete_function_type: Option<&Type>,
    ) -> Result<Vec<EvaluatedMirArg>> {
        let mut bound = bind_optional_function_args(&function.params, args)?;
        let mut substitutions = HashMap::new();
        if let Some(expected_return_type) = expected_return_type {
            collect_runtime_type_substitutions(
                &function.return_type,
                expected_return_type,
                &mut substitutions,
            );
        }
        collect_function_signature_substitutions(
            function,
            concrete_function_type,
            &mut substitutions,
        );
        for (param, argument) in function.params.iter().zip(bound.iter()) {
            let Some(argument) = argument else {
                continue;
            };
            if let Some(actual_ty) = argument
                .ty
                .clone()
                .or_else(|| self.infer_runtime_value_type(&argument.value))
            {
                collect_runtime_type_substitutions(&param.ty, &actual_ty, &mut substitutions);
            }
        }
        for (index, param) in function.params.iter().enumerate() {
            if bound[index].is_some() {
                continue;
            }
            let default_name = param.default_function.as_ref().ok_or_else(|| {
                Diagnostic::new(format!(
                    "missing MIR argument `{}` for function `{}`",
                    param.name, function.name
                ))
            })?;
            let default_function = self.functions.get(default_name).cloned().ok_or_else(|| {
                Diagnostic::new(format!(
                    "unknown MIR default function `{default_name}` for `{}`",
                    function.name
                ))
            })?;
            let expected = substitute_type(&param.ty, &substitutions);
            let value = self
                .call_function_for_target(&default_function, None, Vec::new(), Some(&expected))?
                .value
                .into_result()?;
            bound[index] = Some(EvaluatedMirArg {
                name: Some(param.name.clone()),
                value,
                ty: Some(expected),
                writeback_place: None,
            });
        }
        Ok(bound
            .into_iter()
            .map(|argument| argument.expect("every function argument is supplied or has a default"))
            .collect())
    }

    /// Yields at an entry of `function` when it lies on a call cycle, so
    /// deep recursion with no loop yields like a loop does. An interpreted
    /// call costs far more than a yield, so the interpreter keeps no call
    /// fuel. A task's own first call never yields: the call graph is
    /// conservative and counts most task entry functions, and a child that
    /// gave its turn back before its first operation would let a parent
    /// cancel it before it started. Like a loop safepoint, it does not
    /// observe cancellation.
    fn call_safepoint(&mut self, function: &MirFunction) {
        if !self.safepoints_enabled || self.call_depth <= 1 {
            return;
        }
        let module = &self.module;
        let recursive = self
            .recursive_functions
            .get_or_insert_with(|| Arc::new(crate::mir::recursion::recursive_functions(module)));
        if recursive.contains(&function.name) {
            yield_now_with_runtime_scheduler();
        }
    }

    fn execute_function(&mut self, function: &MirFunction, env: &mut Env) -> Result<Value> {
        self.call_safepoint(function);
        let block_map = function
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (block.label.clone(), index))
            .collect::<HashMap<_, _>>();
        let mut current_label = function.entry.clone();
        let mut loop_state = HashMap::<String, i128>::new();
        let mut cleanup_stack = CleanupStack::new();
        let mut safepoint_fuel = MIR_LOOP_SAFEPOINT_INTERVAL;

        loop {
            let block_index = block_map.get(&current_label).copied().ok_or_else(|| {
                Diagnostic::new(format!(
                    "unknown MIR block `{}` in function `{}`",
                    current_label, function.name
                ))
            })?;
            let block = &function.blocks[block_index];
            for instruction in &block.instructions {
                let instruction_result = panic::catch_unwind(AssertUnwindSafe(|| {
                    env.refresh_raw_cells()?;
                    // A generator the instruction drops, such as an element
                    // of a cleared list, closes there. A trap from its exits
                    // traps this instruction unless it already failed.
                    let (result, drop_trap) =
                        crate::runtime_value::capture_generator_drop_trap(|| {
                            self.execute_instruction(
                                instruction,
                                env,
                                &mut cleanup_stack,
                                &mut safepoint_fuel,
                            )
                        });
                    match (result, drop_trap) {
                        (Ok(_), Some(trap)) => Err(trap),
                        (result, _) => result,
                    }
                }));
                let instruction_result = match instruction_result {
                    Ok(result) => result,
                    Err(payload) if payload.is::<TaskCancelledSignal>() => {
                        env.loans.clear();
                        let _ =
                            self.unwind_cleanups(&mut cleanup_stack, env, true, &mut Vec::new());
                        panic::resume_unwind(payload);
                    }
                    Err(payload) => panic::resume_unwind(payload),
                };
                let instruction_result = if self.has_owner_hooks {
                    instruction_result.and_then(|result| self.drain_owner_hooks().map(|()| result))
                } else {
                    instruction_result
                };
                match instruction_result {
                    Ok(Some(value)) => {
                        self.unwind_cleanups(&mut cleanup_stack, env, true, &mut Vec::new())?;
                        return Ok(value);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let error = self.annotate_runtime_trap_once(error);
                        // A trap exits the entire frame, so every lexical loan
                        // in that frame ends before managed-resource cleanup.
                        // Leaving a mutable descriptor active would otherwise
                        // prevent cleanup from observing a writeback that the
                        // trapping child call already published.
                        env.loans.clear();
                        return Err(self.unwind_cleanups_after_trap(
                            Some(function),
                            &mut cleanup_stack,
                            env,
                            error,
                        ));
                    }
                }
            }

            env.refresh_raw_cells()?;
            let outcome = match self.execute_terminator(
                &block.label,
                &block.terminator,
                env,
                &mut loop_state,
                &mut cleanup_stack,
            ) {
                Ok(outcome) => outcome,
                Err(error) => {
                    let error = self.annotate_runtime_trap_once(error);
                    env.loans.clear();
                    return Err(self.unwind_cleanups_after_trap(
                        Some(function),
                        &mut cleanup_stack,
                        env,
                        error,
                    ));
                }
            };
            match outcome {
                BlockOutcome::Return(value) => {
                    self.unwind_cleanups(&mut cleanup_stack, env, true, &mut Vec::new())?;
                    return Ok(value);
                }
                BlockOutcome::Goto(next) => {
                    Self::clear_exited_for_range_states(
                        function,
                        &block.label,
                        &next,
                        &mut loop_state,
                    );
                    current_label = next;
                }
            }
        }
    }

    fn clear_exited_for_range_states(
        function: &MirFunction,
        current_label: &str,
        next_label: &str,
        loop_state: &mut HashMap<String, i128>,
    ) {
        for block in &function.blocks {
            let Terminator::ForRange { exit_label, .. } = &block.terminator else {
                continue;
            };
            if block.label != current_label && exit_label == next_label {
                loop_state.remove(&block.label);
            }
        }
    }

    fn execute_instruction(
        &mut self,
        instruction: &Instruction,
        env: &mut Env,
        cleanup_stack: &mut CleanupStack,
        safepoint_fuel: &mut u64,
    ) -> Result<Option<Value>> {
        if let Some(budget) = &mut self.eval_budget {
            budget.instruction(instruction, env, self.call_depth)?;
        }
        match instruction {
            // The interpreter's values own themselves, so a retain has
            // nothing to do; releasing a sole-owned generator closes it at
            // the exact scope boundary so its `with` exits run in order and
            // any trap reaches the enclosing frame.
            Instruction::ArmDrop { place, function } => {
                let Value::Instance(value) = env.place_mut(place)? else {
                    return Err(Diagnostic::new("drop hook receiver must be a class"));
                };
                value.arm_drop(
                    aura_runtime::runtime_value::class_drop::DropMethod::Interpreted(
                        function.clone(),
                    ),
                );
                Ok(None)
            }
            Instruction::EndOwner { place } => {
                env.owner_order.retain(|owner| owner != place);
                env.shared_values.remove(place);
                env.values.remove(place);
                Ok(None)
            }
            Instruction::Retain { .. } => Ok(None),
            Instruction::Release { place } => {
                let on_cleanup_stack = cleanup_stack.iter().any(|(active, _)| active == place);
                if self.has_owner_hooks
                    && !on_cleanup_stack
                    && env.values.get(place).is_some_and(class_drop::holds_owner)
                {
                    env.values.remove(place);
                    return Ok(None);
                }
                if !on_cleanup_stack
                    && !env.loans.contains_key(place)
                    && env.values.get(place).is_some_and(owns_generator)
                {
                    if let Some(released) = env.values.remove(place) {
                        self.close_released_generators(released)?;
                    }
                }
                Ok(None)
            }
            // The interpreter lends a copy: the call reads the temporary,
            // and a mutable lend writes the call's change back.
            Instruction::Lend { place, temp, .. } => {
                let value = env.read_place(place)?;
                if let Some(ty) = self.resolve_place_type(place, env) {
                    env.set_place_type(temp, ty);
                }
                env.write_place(temp, value)?;
                Ok(None)
            }
            Instruction::EndLend {
                place,
                temp,
                mutable,
            } => {
                let value = env.take_place(temp)?;
                if *mutable {
                    env.write_place(place, value)?;
                }
                Ok(None)
            }
            Instruction::InlineAsm { span, .. } => Err(Diagnostic::coded_at(
                "AU2090",
                *span,
                "machine assembly requires freestanding native code",
            )),
            Instruction::SourceLocation { .. } | Instruction::SourceName { .. } => Ok(None),
            Instruction::ProofStep(_) => Ok(None),
            Instruction::Safepoint => {
                if self.safepoints_enabled {
                    *safepoint_fuel -= 1;
                    if *safepoint_fuel == 0 {
                        *safepoint_fuel = MIR_LOOP_SAFEPOINT_INTERVAL;
                        yield_now_with_runtime_scheduler();
                    }
                }
                Ok(None)
            }
            Instruction::BeginElementLoan {
                loan,
                source,
                selector,
                projection,
                mutable,
                span,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                selector,
                projection,
                mutable,
                span,
                ..
            } => {
                let selector = self.evaluate_operand(selector, env)?;
                env.begin_element_loan(loan, source, selector, projection, *mutable, *span)?;
                Ok(None)
            }
            Instruction::BeginLoan {
                loan,
                source,
                mutable,
            } => {
                env.begin_loan(loan, source, *mutable)?;
                Ok(None)
            }
            Instruction::BeginReturnedLoan {
                loan,
                origin,
                projections,
                mutable,
            } => {
                let projection = self
                    .pending_returned_view_projection
                    .take()
                    .ok_or_else(|| {
                        Diagnostic::new(format!(
                            "MIR returned loan `{loan}` has no transferred projection"
                        ))
                    })?;
                if !projections
                    .iter()
                    .any(|declared| crate::mir::returned_projection_matches(declared, &projection))
                {
                    return Err(Diagnostic::new(format!(
                        "MIR returned loan `{loan}` selected undeclared projection `{projection}`"
                    )));
                }
                let source = if projection.is_empty() {
                    origin.clone()
                } else {
                    format!("{origin}.{projection}")
                };
                env.begin_loan(loan, &source, *mutable)?;
                Ok(None)
            }
            Instruction::Reborrow {
                loan,
                parent,
                projection,
                mutable,
            } => {
                let source = if projection.is_empty() {
                    parent.clone()
                } else {
                    format!("{parent}.{projection}")
                };
                env.begin_loan(loan, &source, *mutable)?;
                Ok(None)
            }
            Instruction::ReadLoan { target, loan } => {
                let value = env.read_place(loan)?;
                env.write_place(target, value)?;
                Ok(None)
            }
            Instruction::WriteLoan { loan, value } => {
                let target_ty = self.resolve_place_type(loan, env);
                let evaluated =
                    match self.evaluate_rvalue_for_target(value, env, target_ty.as_ref())? {
                        RvalueOutcome::Value(value) => value,
                        RvalueOutcome::SharedModuleConstant(value) => {
                            try_clone_mir_value(value.as_ref())?
                        }
                        RvalueOutcome::Return(value) => return Ok(Some(value)),
                    };
                let evaluated = if let Some(target_ty) = target_ty {
                    self.coerce_value_to_type(evaluated, &target_ty, None)?
                } else {
                    evaluated
                };
                if let Some(replaced) = env.write_place_replacing(loan, evaluated)? {
                    if owns_generator(&replaced) {
                        self.close_released_generators(replaced)?;
                    }
                }
                Ok(None)
            }
            Instruction::EndLoan { loan } => {
                let source = env.loans.get(loan).map(|active| active.source.clone());
                env.end_loan(loan)?;
                // The hidden list a view of a mapped file lends keeps the
                // mapping alive, and the view was its only use, so it goes
                // with the view, as in generated code. A `close()` that
                // follows then unmaps the file (ADR-0240).
                // The interpreter's reads of the loan copy the list into
                // hidden temporaries too, such as a loop's, and those go
                // with it. A program's own names never hold these bytes:
                // every way out of a span copies them.
                let mapped = source
                    .filter(|source| source.starts_with('%') && !source.contains('.'))
                    .and_then(|source| env.values.get(&source).and_then(external_bytes_address));
                if let Some(address) = mapped {
                    let stale = env
                        .values
                        .iter()
                        .filter(|(name, value)| {
                            name.starts_with('%')
                                && external_bytes_address(value) == Some(address)
                                && !env.loans.values().any(|active| {
                                    crate::mir::mir_place_paths_overlap(&active.source, name)
                                })
                        })
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<_>>();
                    for name in stale {
                        env.values.remove(&name);
                    }
                }
                Ok(None)
            }
            Instruction::ReturnLoan { loan, origin } => {
                let projection = env.returned_view_projection(loan, origin)?;
                let loan_root = loan.split('.').next().unwrap_or_default();
                if env.loans.contains_key(loan_root) {
                    env.end_loan(loan_root)?;
                }
                self.outgoing_returned_view_projection = Some(projection);
                Ok(None)
            }
            Instruction::Assign { target, value } => {
                if self.has_owner_hooks
                    && env.lexical_owners.contains(target)
                    && !env.owner_order.contains(target)
                {
                    env.owner_order.push(target.clone());
                }
                let target_ty = self.resolve_place_type(target, env);
                match self.evaluate_rvalue_for_target(value, env, target_ty.as_ref())? {
                    RvalueOutcome::Value(evaluated) => {
                        let span = match value {
                            Rvalue::Unary { span, .. } | Rvalue::Binary { span, .. } => Some(*span),
                            _ => None,
                        };
                        let evaluated = if let Some(target_ty) = target_ty {
                            let coerced = self.coerce_value_to_type(evaluated, &target_ty, span)?;
                            if !target.contains('.') {
                                env.set_place_type(target, target_ty);
                            }
                            coerced
                        } else {
                            if !target.contains('.') {
                                if let Some(inferred_ty) = self.infer_runtime_value_type(&evaluated)
                                {
                                    env.set_place_type(target, inferred_ty);
                                }
                            }
                            evaluated
                        };
                        if let Some(replaced) = env.write_place_replacing(target, evaluated)? {
                            if owns_generator(&replaced) {
                                self.close_released_generators(replaced)?;
                            }
                        }
                        Ok(None)
                    }
                    RvalueOutcome::SharedModuleConstant(evaluated) => {
                        if let Some(target_ty) = target_ty {
                            if !target.contains('.') {
                                env.set_place_type(target, target_ty);
                            }
                        }
                        if let Some(replaced) =
                            env.write_shared_place_replacing(target, evaluated)?
                        {
                            if owns_generator(&replaced) {
                                self.close_released_generators(replaced)?;
                            }
                        }
                        Ok(None)
                    }
                    RvalueOutcome::Return(value) => Ok(Some(value)),
                }
            }
            Instruction::Eval { value } => {
                if let Operand::Place(place) = value {
                    if place.starts_with("%t")
                        && !cleanup_stack.iter().any(|(active, _)| active == place)
                        && !env.loans.contains_key(place)
                        && env.values.get(place).is_some_and(owns_generator)
                    {
                        if let Some(released) = env.values.remove(place) {
                            self.close_released_generators(released)?;
                        }
                        return Ok(None);
                    }
                }
                let _ = self.evaluate_owned_operand(value, env)?;
                Ok(None)
            }
            Instruction::IndexInRange { list, index } => {
                let len = match &*env.place_ref(list)? {
                    Value::Vec(vector) => vector.elements.len(),
                    _ => {
                        return Err(Diagnostic::new(format!(
                            "invalid MIR claims an in-range index into non-list `{list}`"
                        )))
                    }
                };
                let position = match &*env.place_ref(index)? {
                    Value::Int(position) => position.as_i128(),
                    _ => None,
                };
                if position.is_none_or(|position| position < 0 || position >= len as i128) {
                    return Err(Diagnostic::new(format!(
                        "invalid MIR claims `{index}` is in range for `{list}` of length {len}"
                    )));
                }
                Ok(None)
            }
            Instruction::PushCleanup { place, action, .. } => {
                cleanup_stack.push((place.clone(), action.clone()));
                Ok(None)
            }
            Instruction::PopCleanup {
                place,
                cancel_before_cleanup,
                run,
            } => {
                self.pop_cleanup(place, cleanup_stack, env, *cancel_before_cleanup, *run)?;
                Ok(None)
            }
        }
    }

    fn execute_terminator(
        &mut self,
        block_label: &str,
        terminator: &Terminator,
        env: &mut Env,
        loop_state: &mut HashMap<String, i128>,
        _cleanup_stack: &mut CleanupStack,
    ) -> Result<BlockOutcome> {
        if let Some(budget) = &mut self.eval_budget {
            budget.step()?;
        }
        match terminator {
            Terminator::Return(value) => Ok(BlockOutcome::Return(
                self.evaluate_owned_operand(value, env)?,
            )),
            Terminator::Goto(label) => Ok(BlockOutcome::Goto(label.clone())),
            Terminator::Branch {
                condition,
                then_label,
                else_label,
            } => match self.evaluate_operand(condition, env)? {
                Value::Bool(true) => Ok(BlockOutcome::Goto(then_label.clone())),
                Value::Bool(false) => Ok(BlockOutcome::Goto(else_label.clone())),
                other => Err(Diagnostic::new(format!(
                    "MIR branch condition must evaluate to `bool`, found `{}`",
                    other.render()
                ))),
            },
            Terminator::ForRange {
                binding,
                iterable,
                body_label,
                exit_label,
            } => {
                let iterable = self.evaluate_operand(iterable, env)?;
                let Value::Range(range) = iterable else {
                    return Err(Diagnostic::new(format!(
                        "MIR `for` requires a `Range`, found `{}`",
                        iterable.render()
                    )));
                };
                let next = loop_state
                    .entry(block_label.to_string())
                    .or_insert(range.start);
                let cursor = RangeValue {
                    start: *next,
                    ..range
                };
                if cursor.has_next() {
                    let current = *next;
                    *next += cursor.step;
                    env.write_place(binding, Value::Int(IntegerValue::from_signed(current)))?;
                    Ok(BlockOutcome::Goto(body_label.clone()))
                } else {
                    loop_state.remove(block_label);
                    Ok(BlockOutcome::Goto(exit_label.clone()))
                }
            }
            Terminator::Match {
                scrutinee,
                arms,
                otherwise,
            } => {
                let scrutinee = self.evaluate_operand(scrutinee, env)?;
                let Value::EnumVariant(variant) = scrutinee else {
                    return Err(Diagnostic::new(format!(
                        "MIR `match` expected an enum value, found `{}`",
                        scrutinee.render()
                    )));
                };
                for arm in arms {
                    if arm.wildcard
                        || (arm.enum_name.is_none()
                            && arm.variant_name.as_deref() == Some(variant.variant_name.as_str()))
                        || (arm.enum_name.as_deref() == Some(variant.enum_name.as_str())
                            && arm.variant_name.as_deref() == Some(variant.variant_name.as_str()))
                    {
                        return Ok(BlockOutcome::Goto(arm.label.clone()));
                    }
                }
                Ok(BlockOutcome::Goto(otherwise.clone()))
            }
            Terminator::AssertFail {
                message,
                captures,
                span,
                kind,
            } => {
                if !matches!(captures.len(), 0 | 2) {
                    return Err(Diagnostic::coded_at(
                        "AU4001",
                        *span,
                        format!(
                            "MIR assertion captures must contain zero or two operands, found {}",
                            captures.len()
                        ),
                    ));
                }
                if let [left, right] = captures.as_slice() {
                    let labels = (left.label.as_str(), right.label.as_str());
                    if !matches!(labels, ("left", "right") | ("item", "collection")) {
                        return Err(Diagnostic::coded_at(
                            "AU4001",
                            *span,
                            format!(
                                "MIR assertion captures use invalid labels `{}` and `{}`",
                                left.label, right.label,
                            ),
                        ));
                    }
                }
                let mut rendered_captures = Vec::with_capacity(captures.len());
                for capture in captures {
                    let rendered = match self.evaluate_owned_operand(&capture.value, env)? {
                        Value::String(rendered) => rendered,
                        other => {
                            return Err(Diagnostic::coded_at(
                                "AU4001",
                                *span,
                                format!(
                                    "MIR assertion capture `{}` must evaluate to rendered `str`, found `{}`",
                                    capture.label,
                                    other.render()
                                ),
                            ))
                        }
                    };
                    rendered_captures.push((capture, rendered));
                }
                let message = match message {
                    Some(message) => match self.evaluate_owned_operand(message, env)? {
                        Value::String(message) => message.into_string(),
                        other => {
                            return Err(Diagnostic::coded_at(
                                "AU4001",
                                *span,
                                format!(
                                    "MIR assertion message must evaluate to `str`, found `{}`",
                                    other.render()
                                ),
                            ))
                        }
                    },
                    None => "assertion failed".to_string(),
                };
                let mut diagnostic = Diagnostic::coded_at(kind.code(), *span, message);
                for (capture, rendered) in rendered_captures {
                    diagnostic = diagnostic.with_assertion_operand(
                        capture.label.clone(),
                        capture.ty.to_string(),
                        rendered,
                    );
                }
                Err(diagnostic)
            }
            Terminator::Unreachable => Err(Diagnostic::new("reached unreachable MIR block")),
        }
    }

    fn pop_cleanup(
        &mut self,
        place: &str,
        cleanup_stack: &mut CleanupStack,
        env: &mut Env,
        cancel_before_cleanup: bool,
        run: bool,
    ) -> Result<()> {
        let Some((active_place, action)) = cleanup_stack.pop() else {
            return Err(Diagnostic::new(format!(
                "MIR cleanup stack underflow while closing `{}`",
                place
            )));
        };
        if active_place != place {
            return Err(Diagnostic::new(format!(
                "MIR cleanup stack mismatch: expected `{}`, found `{}`",
                place, active_place
            )));
        }
        if !run {
            return Ok(());
        }
        self.run_cleanup_place(&active_place, &action, env, cancel_before_cleanup)
            .map(|_| ())
    }

    /// Drains every registered exit action in reverse order. A manager exit
    /// that returns `Result.Err` while the frame is already leaving does not
    /// replace the frame's outcome; its rendered failure is collected in
    /// `exit_failures` for a trap to attach (checkpoint F5).
    fn unwind_cleanups(
        &mut self,
        cleanup_stack: &mut CleanupStack,
        env: &mut Env,
        cancel_before_cleanup: bool,
        exit_failures: &mut Vec<String>,
    ) -> Result<()> {
        while let Some((place, action)) = cleanup_stack.pop() {
            match self.run_cleanup_place(&place, &action, env, cancel_before_cleanup) {
                Ok(Some(failure)) => exit_failures.push(failure),
                Ok(None) => {}
                // A trapping exit fails the frame, and the exits below it
                // still run, as they do after any other trap.
                Err(error) => {
                    let error = self.annotate_runtime_trap_once(error);
                    env.loans.clear();
                    return Err(self.unwind_cleanups_after_trap(None, cleanup_stack, env, error));
                }
            }
        }
        Ok(())
    }

    /// Runs the frame's exit actions after a trap. The trap stays primary,
    /// and each exit failure is attached to it as a note. An exit that traps
    /// too cannot replace it, and every exit below that one still runs.
    fn unwind_cleanups_after_trap(
        &mut self,
        function: Option<&MirFunction>,
        cleanup_stack: &mut CleanupStack,
        env: &mut Env,
        error: Diagnostic,
    ) -> Diagnostic {
        // A generator a local of the frame owns closes first, as the native
        // backend runs a suspended body's exits before its caller's. The
        // receiver and parameters stay: the caller may write them back.
        // A trap in an exit (no `function`) leaves the frame's generators to
        // the frame's own drop.
        let generators = env
            .values
            .iter()
            .filter(|(name, value)| {
                function.is_some_and(|function| {
                    name.as_str() != "self"
                        && !function.params.iter().any(|param| &param.name == *name)
                }) && owns_generator(value)
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        for name in generators {
            drop(env.values.remove(&name));
        }
        let mut exit_failures = Vec::new();
        while let Some((place, action)) = cleanup_stack.pop() {
            if let Ok(Some(failure)) = self.run_cleanup_place(&place, &action, env, true) {
                exit_failures.push(failure);
            }
        }
        exit_failures
            .into_iter()
            .fold(error, |error, failure| error.with_note(failure))
    }

    /// Runs one exit action. Returns the rendered failure of a manager exit
    /// that returned `Result.Err`.
    fn run_cleanup_place(
        &mut self,
        place: &str,
        action: &CleanupAction,
        env: &mut Env,
        cancel_before_cleanup: bool,
    ) -> Result<Option<String>> {
        let resource_type = self.resolve_place_type(place, env);
        let resource = env.read_place(place)?;
        if let CleanupAction::ManagerExit { exit_result } = action {
            return self.run_manager_exit(
                place,
                resource,
                resource_type.as_ref(),
                *exit_result,
                env,
            );
        }
        match resource {
            Value::TaskGroup(group) => self
                .close_task_group(group, cancel_before_cleanup)
                .map(|()| None),
            Value::File(file) => {
                file.close();
                Ok(None)
            }
            Value::TcpListener(listener) => {
                listener.close();
                Ok(None)
            }
            Value::TcpStream(stream) => {
                stream.close();
                Ok(None)
            }
            Value::UdpSocket(socket) => {
                socket.close();
                Ok(None)
            }
            Value::HttpListener(listener) => {
                listener.close();
                Ok(None)
            }
            Value::HttpExchange(_) => Ok(None),
            Value::HttpResponse(_) => Ok(None),
            Value::Tensor(_) => Ok(None),
            Value::WebSocketListener(_) => Ok(None),
            Value::WebSocket(socket) => {
                let _ = socket.close();
                Ok(None)
            }
            Value::UnixListener(listener) => {
                listener.close();
                Ok(None)
            }
            Value::UnixStream(stream) => {
                stream.close();
                Ok(None)
            }
            Value::TlsListener(listener) => {
                listener.close();
                Ok(None)
            }
            Value::TlsStream(stream) => {
                stream.close();
                Ok(None)
            }
            Value::ProcessChild(child) => {
                child.close();
                Ok(None)
            }
            Value::ProcessPipe(pipe) => {
                pipe.close();
                Ok(None)
            }
            Value::ProcessCompleted(_) => Ok(None),
            Value::ProcessSupervisor(supervisor) => {
                supervisor.close();
                Ok(None)
            }
            Value::Instance(instance) => self
                .call_instance_exit(place, instance, "close", resource_type.as_ref(), env)
                .map(|_| None),
            _ => Err(Diagnostic::new(format!(
                "MIR cleanup place `{}` is not a managed resource",
                place
            ))),
        }
    }

    /// Runs a manager's `__exit__` from the action stack, on a path that is
    /// already leaving the frame. A `Result.Err` from the exit is returned as
    /// rendered text, never as the frame's outcome.
    fn run_manager_exit(
        &mut self,
        place: &str,
        resource: Value,
        resource_type: Option<&Type>,
        exit_result: ManagerExitResult,
        env: &mut Env,
    ) -> Result<Option<String>> {
        let Value::Instance(instance) = resource else {
            return Err(Diagnostic::new(format!(
                "MIR manager exit place `{}` is not a class instance",
                place
            )));
        };
        let (class_name, value) =
            self.call_instance_exit(place, instance, "__exit__", resource_type, env)?;
        Ok(match (exit_result, value) {
            (ManagerExitResult::Result, Value::EnumVariant(variant))
                if variant.enum_name == "Result" && variant.variant_name == "Err" =>
            {
                Some(manager_exit_failure_note(&class_name, &variant))
            }
            _ => None,
        })
    }

    /// Calls a class instance's exit method, `close` or `__exit__`, with the
    /// managed place as its `mut self` receiver and writes the receiver back.
    /// Returns the class name and the method's result.
    fn call_instance_exit(
        &mut self,
        place: &str,
        instance: InstanceValue,
        method_name: &str,
        resource_type: Option<&Type>,
        env: &mut Env,
    ) -> Result<(String, Value)> {
        let class = self
            .classes
            .get(instance.class_name.as_str())
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!("unknown MIR class `{}`", instance.class_name))
            })?;
        let method = class
            .methods
            .iter()
            .find(|method| method.name == method_name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "class `{}` cannot be used with MIR `with` because it has no `{}` method",
                    class.name, method_name
                ))
            })?;
        let function = self
            .functions
            .get(&method.function_name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!(
                    "unknown MIR method body `{}`",
                    method.function_name
                ))
            })?;
        let receiver = Value::Instance(instance);
        if method.receiver == Some(MirReceiverKind::BorrowMut) {
            self.lend_mutable_owner(env, Some(place), &receiver)?;
        }
        let outcome = self.call_function_with_receiver_type(
            &function,
            Some(receiver),
            Vec::new(),
            None,
            None,
            resource_type,
            true,
        )?;
        if let Some(updated_receiver) = outcome.updated_receiver {
            env.write_place(place, updated_receiver)?;
        }
        Ok((class.name, outcome.value.into_result()?))
    }

    #[cfg(test)]
    fn evaluate_rvalue(&mut self, value: &Rvalue, env: &mut Env) -> Result<RvalueOutcome> {
        self.evaluate_rvalue_for_target(value, env, None)
    }

    fn evaluate_rvalue_for_target(
        &mut self,
        value: &Rvalue,
        env: &mut Env,
        expected_type: Option<&Type>,
    ) -> Result<RvalueOutcome> {
        if let Some(budget) = &self.eval_budget {
            return aura_runtime::builtin_limit::with_allowance(budget.output_allowance(), || {
                self.evaluate_rvalue_body(value, env, expected_type)
            });
        }
        self.evaluate_rvalue_body(value, env, expected_type)
    }

    fn evaluate_rvalue_body(
        &mut self,
        value: &Rvalue,
        env: &mut Env,
        expected_type: Option<&Type>,
    ) -> Result<RvalueOutcome> {
        match value {
            Rvalue::Use(operand) | Rvalue::CallableAdapt { value: operand, .. } => Ok(
                RvalueOutcome::Value(self.evaluate_owned_operand(operand, env)?),
            ),
            Rvalue::TraitObject {
                value: operand,
                held,
            } => {
                // A type the conversion could not name, a type parameter of
                // an unspecialized body, is the one the operand has in this
                // frame.
                let held = if crate::sema::has_unresolved_type_params(held) {
                    self.resolve_operand_type(operand, env)
                } else {
                    Some(held.clone())
                };
                let value = self.evaluate_owned_operand(operand, env)?;
                Ok(RvalueOutcome::Value(self.trait_object_value(value, held)))
            }
            Rvalue::TraitObjectHolds { value, ty } => {
                let holds = match value {
                    Operand::Place(place) | Operand::MovePlace(place) => {
                        Self::trait_object_holds(&*env.place_ref(place)?, ty)
                    }
                    other => {
                        Self::trait_object_holds(&self.evaluate_owned_operand(other, env)?, ty)
                    }
                };
                Ok(RvalueOutcome::Value(Value::Bool(holds)))
            }
            Rvalue::TraitObjectTake { value, .. } => {
                let held = match self.evaluate_owned_operand(value, env)? {
                    Value::TraitObject(object) => object.value,
                    value => value,
                };
                Ok(RvalueOutcome::Value(held))
            }
            Rvalue::NoneTest { value } => {
                let is_none = match value {
                    Operand::Place(place) | Operand::MovePlace(place) => {
                        crate::union_runtime::is_none_value(&*env.place_ref(place)?)
                    }
                    other => crate::union_runtime::is_none_value(
                        &self.evaluate_owned_operand(other, env)?,
                    ),
                };
                Ok(RvalueOutcome::Value(Value::Bool(is_none)))
            }
            Rvalue::CPointerAccess { .. } | Rvalue::CFieldAddress { .. }
                if !self.raw_memory_allowed =>
            {
                Err(raw_cells::permission_error())
            }
            Rvalue::CPointerAccess {
                address,
                store,
                layout,
                volatile,
            } => {
                let word = self.evaluate_operand(address, env)?;
                let value = store
                    .as_ref()
                    .map(|operand| self.evaluate_operand(operand, env))
                    .transpose()?;
                Ok(RvalueOutcome::Value(raw_cells::access(
                    &word,
                    value.as_ref(),
                    layout,
                    *volatile,
                )?))
            }
            Rvalue::CFieldAddress {
                root,
                layout,
                offset,
            } => {
                let addr = env.raw_field_address(root, layout, *offset)?;
                Ok(RvalueOutcome::Value(Value::Int(IntegerValue::from_u64(
                    addr,
                ))))
            }
            Rvalue::ModuleStore { .. }
            | Rvalue::ModuleLoad { .. }
            | Rvalue::ModuleAddress { .. } => Err(Diagnostic::coded(
                "AU4030",
                "mutable module storage requires freestanding execution",
            )),
            Rvalue::ModuleConstant { key, initializer } => Ok(RvalueOutcome::SharedModuleConstant(
                self.read_module_constant(key, initializer)?,
            )),
            Rvalue::Closure {
                function,
                signature,
                captures,
                consuming,
                mutable: _,
            } => {
                let mut captured = Vec::with_capacity(captures.len());
                for capture in captures {
                    let source_place = match &capture.source_place {
                        Some(source) if capture.resolve_source_at_capture => {
                            Some(env.resolve_loan_place(source)?)
                        }
                        source => source.clone(),
                    };
                    captured.push(ClosureCaptureValue {
                        name: capture.name.clone(),
                        ty: capture.ty.clone(),
                        value: self.evaluate_owned_operand(&capture.value, env)?,
                        source_place,
                        mutable: capture.passing == MirReceiverKind::BorrowMut || capture.mutated,
                    });
                }
                let metadata = self.functions.get(function);
                Ok(RvalueOutcome::Value(Value::Function(Arc::new(
                    FunctionValue {
                        name: function.clone(),
                        signature: signature.clone(),
                        source_path: metadata.and_then(|function| function.source_path.clone()),
                        entry_span: metadata
                            .map(|function| function.span)
                            .unwrap_or(Span::new(0, 0)),
                        direct_thunk: None,
                        direct_default_binder: None,
                        closure_environment: Some(Arc::new(ClosureEnvironment::new(
                            captured, *consuming,
                        ))),
                        direct_callable: None,
                    },
                ))))
            }
            Rvalue::FormatString { parts } => {
                let mut rendered = String::new();
                for part in parts {
                    match part {
                        MirFormatPart::Literal(text) => append_string_checked(&mut rendered, text)?,
                        MirFormatPart::Value(value) | MirFormatPart::Int64(value) => {
                            let value = self.evaluate_operand(value, env)?;
                            let value = self.render_display(&value)?;
                            append_string_checked(&mut rendered, &value)?;
                        }
                        MirFormatPart::Formatted {
                            value,
                            spec,
                            value_type,
                        } => {
                            let value = self.evaluate_operand(value, env)?;
                            let formatted = format_runtime_value_with(
                                &value,
                                value_type,
                                spec,
                                &mut |value| self.render_display(value),
                            )?;
                            append_string_checked(&mut rendered, &formatted)?;
                        }
                        MirFormatPart::Dynamic {
                            value,
                            spec,
                            value_type,
                        } => {
                            let value = self.evaluate_operand(value, env)?;
                            let spec = match self.evaluate_operand(spec, env)? {
                                Value::String(spec) => spec,
                                other => {
                                    return Err(Diagnostic::new(format!(
                                        "internal error: a run-time format spec is `{other:?}`, not `str`"
                                    )))
                                }
                            };
                            let formatted = format_runtime_value_with(
                                &value,
                                value_type,
                                &spec,
                                &mut |value| self.render_display(value),
                            )?;
                            append_string_checked(&mut rendered, &formatted)?;
                        }
                    }
                }
                Ok(RvalueOutcome::Value(Value::String(rendered.into())))
            }
            Rvalue::Unary {
                op, value, span, ..
            } => {
                let value = self.evaluate_operand(value, env)?;
                let value = if *op == UnaryOp::BitNot {
                    match expected_type {
                        Some(expected) => {
                            self.coerce_value_to_type(value, expected, Some(*span))?
                        }
                        None => value,
                    }
                } else {
                    value
                };
                let result = match (op, value) {
                    (UnaryOp::Not, Value::Bool(value)) => Value::Bool(!value),
                    (UnaryOp::Neg, Value::Int(value)) => Value::Int(
                        value
                            .checked_neg()
                            .ok_or(Diagnostic::new("integer overflow"))?,
                    ),
                    (UnaryOp::Neg, Value::Float(value)) => Value::Float(-value),
                    (UnaryOp::BitNot, Value::Int(value)) => Value::Int(value.bitnot().ok_or(
                        Diagnostic::coded("AU4001", "invalid typed integer for unary `~`"),
                    )?),
                    (UnaryOp::Not, other) => {
                        return Err(Diagnostic::new(format!(
                            "`not` expects `bool`, found `{}`",
                            other.render()
                        )))
                    }
                    (UnaryOp::Neg, other) => {
                        return Err(Diagnostic::new(format!(
                            "unary `-` expects a numeric value, found `{}`",
                            other.render()
                        )))
                    }
                    (UnaryOp::BitNot, other) => {
                        return Err(Diagnostic::coded(
                            "AU2003",
                            format!(
                                "unary `~` expects an integer value, found `{}`",
                                other.render()
                            ),
                        ))
                    }
                };
                Ok(RvalueOutcome::Value(result))
            }
            Rvalue::Cast { value, ty, span } => {
                let value = self.evaluate_operand(value, env)?;
                let address = Type::named("uint64");
                let ty = if ty.as_raw_pointer().is_some() {
                    &address
                } else {
                    ty
                };
                Ok(RvalueOutcome::Value(cast_numeric_value(
                    value,
                    ty,
                    Some(*span),
                )?))
            }
            Rvalue::Try { value, .. } => {
                let source_error_ty = match self.resolve_operand_type(value, env) {
                    Some(Type::Named(name, args)) if name == "Result" && args.len() == 2 => {
                        args.get(1).cloned()
                    }
                    _ => None,
                };
                let value = self.evaluate_owned_operand(value, env)?;
                let Value::EnumVariant(variant) = value else {
                    return Err(Diagnostic::new(format!(
                        "MIR `try` requires a `Result` value at runtime, found `{}`",
                        value.render()
                    )));
                };
                if variant.enum_name != "Result" {
                    return Err(Diagnostic::new(format!(
                        "MIR `try` requires a `Result` value at runtime, found `{}`",
                        variant.enum_name
                    )));
                }
                let EnumVariantValue {
                    variant_name,
                    mut payloads,
                    ..
                } = variant;
                if payloads.len() != 1 {
                    return Err(Diagnostic::new(
                        "MIR `try` encountered an invalid `Result` payload at runtime",
                    ));
                }
                let payload = payloads
                    .values_mut()
                    .pop()
                    .expect("validated Result variant should carry one payload");
                match variant_name.as_str() {
                    "Ok" => Ok(RvalueOutcome::Value(payload)),
                    "Err" => {
                        let source_ty = source_error_ty
                            .or_else(|| self.infer_runtime_value_type(&payload))
                            .unwrap_or(Type::named("Unknown"));
                        let payload = self.convert_try_error_via_from(payload, &source_ty)?;
                        Ok(RvalueOutcome::Return(Value::EnumVariant(
                            EnumVariantValue {
                                enum_name: RuntimeName::from_static("Result"),
                                variant_name: RuntimeName::from_static("Err"),
                                payloads: vec![payload].into(),
                            },
                        )))
                    }
                    _ => Err(Diagnostic::new(
                        "MIR `try` encountered an invalid `Result` payload at runtime",
                    )),
                }
            }
            Rvalue::StartTask {
                recover,
                returns_handle,
                result_is_copy,
                stack_size,
                task_group,
                function,
                args,
                span,
            } => {
                let stack_size = stack_size
                    .as_ref()
                    .map(|operand| self.evaluate_task_stack_size(operand, env))
                    .transpose()?;
                Ok(RvalueOutcome::Value(self.start_task(
                    StartTaskRequest {
                        recover: *recover,
                        returns_handle: *returns_handle,
                        result_is_repeatable: *result_is_copy,
                        stack_size,
                        task_group,
                        function,
                        args,
                        spawn_span: *span,
                    },
                    env,
                )?))
            }
            Rvalue::Binary {
                op,
                left,
                right,
                span,
                ..
            } => {
                if mir_operand_is_array(left, env)? || mir_operand_is_array(right, env)? {
                    let left = borrow_mir_operand(left, env)?;
                    let right = borrow_mir_operand(right, env)?;
                    return Ok(RvalueOutcome::Value(self.eval_array_binary(
                        *op,
                        left.as_value(),
                        right.as_value(),
                        Some(*span),
                    )?));
                }
                let mut left = self.evaluate_operand(left, env)?;
                let mut right = self.evaluate_operand(right, env)?;
                let coerce_operands = matches!(
                    op,
                    BinaryOp::Pow
                        | BinaryOp::BitAnd
                        | BinaryOp::BitOr
                        | BinaryOp::BitXor
                        | BinaryOp::Shl
                        | BinaryOp::Shr
                );
                if coerce_operands {
                    if let Some(expected) = expected_type {
                        left = self.coerce_value_to_type(left, expected, Some(*span))?;
                        right = self.coerce_value_to_type(right, expected, Some(*span))?;
                    }
                }
                if *op == BinaryOp::Pow {
                    if let (Value::Float(left), Value::Float(right)) = (&left, &right) {
                        let width = match expected_type {
                            Some(Type::Named(name, args))
                                if name == "float32" && args.is_empty() =>
                            {
                                FloatPowerWidth::Float32
                            }
                            _ => FloatPowerWidth::Float64,
                        };
                        return float_power(*left, *right, width)
                            .map(Value::Float)
                            .map(RvalueOutcome::Value)
                            .map_err(|error| with_optional_diagnostic_span(error, Some(*span)));
                    }
                }
                Ok(RvalueOutcome::Value(self.eval_binary(
                    *op,
                    left,
                    right,
                    Some(*span),
                )?))
            }
            Rvalue::Call {
                callee: CallTarget::Name(op),
                args,
                type_args,
            } if crate::mir::fixed_arrays::is_operation(op) => self
                .evaluate_fixed(op, args, type_args.get("array"), env)
                .map(RvalueOutcome::Value),
            Rvalue::Call { callee, args, .. } => Ok(RvalueOutcome::Value(
                self.evaluate_call_for_target(callee, args, env, expected_type)?,
            )),
            Rvalue::VecLiteral {
                elements,
                element_type,
            } => Ok(RvalueOutcome::Value(Value::Vec(VecValue {
                element_type: aura_runtime::runtime_value::SharedType::from(element_type.clone()),
                elements: elements
                    .iter()
                    .map(|operand| self.evaluate_owned_operand(operand, env))
                    .collect::<Result<Vec<_>>>()?
                    .into(),
                str_view: Default::default(),
            }))),
            Rvalue::TupleLiteral {
                elements,
                element_types,
            } => {
                if elements.len() != element_types.len() {
                    return Err(Diagnostic::new(format!(
                        "MIR tuple literal has {} values but {} element types",
                        elements.len(),
                        element_types.len()
                    )));
                }
                let mut values = Vec::with_capacity(elements.len());
                for operand in elements {
                    values.push(self.evaluate_owned_operand(operand, env)?);
                }
                Ok(RvalueOutcome::Value(Value::Tuple(TupleValue {
                    element_types: element_types.clone().into(),
                    elements: values,
                })))
            }
            Rvalue::TupleElement {
                tuple,
                index,
                element_type: _,
            } => {
                let element = match tuple {
                    Operand::Place(place) => env.tuple_element(place, *index)?,
                    _ => {
                        let value = self.evaluate_operand(tuple, env)?;
                        return Err(Diagnostic::new(format!(
                            "MIR tuple projection expected a tuple, found `{}`",
                            value.render()
                        )));
                    }
                };
                Ok(RvalueOutcome::Value(element))
            }
            Rvalue::TupleTakeElement {
                place,
                index,
                element_type,
            } => Ok(RvalueOutcome::Value(env.take_tuple_element(
                place,
                *index,
                element_type,
            )?)),
            Rvalue::SetLiteral {
                elements,
                element_type,
            } => {
                let mut values = SetElements::new();
                for operand in elements {
                    let value = self.evaluate_owned_operand(operand, env)?;
                    values.insert(value);
                }
                Ok(RvalueOutcome::Value(Value::Set(SetValue {
                    element_type: aura_runtime::runtime_value::SharedType::from(
                        element_type.clone(),
                    ),
                    elements: values,
                })))
            }
            Rvalue::MapLiteral {
                entries,
                key_type,
                value_type,
            } => {
                let mut values = DictEntries::new();
                for entry in entries {
                    let key = self.evaluate_owned_operand(&entry.key, env)?;
                    let value = self.evaluate_owned_operand(&entry.value, env)?;
                    values.insert(key, value);
                }
                Ok(RvalueOutcome::Value(Value::Map(MapValue {
                    key_type: key_type.clone().into(),
                    value_type: value_type.clone().into(),
                    entries: values,
                })))
            }
            Rvalue::Construct { class_name, fields } => {
                let mut values = BTreeMap::new();
                for field in fields {
                    values.insert(
                        field.name.clone(),
                        self.evaluate_owned_operand(&field.value, env)?,
                    );
                }
                Ok(RvalueOutcome::Value(Value::Instance(InstanceValue {
                    class_name: aura_runtime::runtime_value::RuntimeName::from(class_name.clone()),
                    fields: values.into(),
                })))
            }
            Rvalue::UnionTagTest {
                place,
                union_type,
                member_index,
            } => {
                let Type::Union(target) = union_type else {
                    return Err(Diagnostic::new("union tag test requires a union type"));
                };
                // Align the value to this frame's union so the payload
                // projections proved by this test address the active member
                // (ADR-0052 A7); a value that cannot be retagged in place is
                // still tested structurally.
                let active = match env.place_mut(place) {
                    Ok(value) => {
                        crate::union_runtime::align_union_value(value, target, "union tag test")
                    }
                    Err(_) => crate::union_runtime::aligned_member_index(
                        &*env.place_ref(place)?,
                        target,
                        "union tag test",
                    ),
                }
                .map_err(Diagnostic::new)?;
                Ok(RvalueOutcome::Value(Value::Bool(active == *member_index)))
            }
            Rvalue::UnionTakePayload {
                place,
                union_type,
                member_index,
                ..
            } => {
                let Type::Union(target) = union_type else {
                    return Err(Diagnostic::new("union take requires a union type"));
                };
                let active = crate::union_runtime::align_union_value(
                    env.place_mut(place)?,
                    target,
                    "union take",
                )
                .map_err(Diagnostic::new)?;
                if active != *member_index {
                    return Err(Diagnostic::new(
                        "union take member or type identity mismatch",
                    ));
                }
                let Value::Union(union) = env.take_place(place)? else {
                    unreachable!("checked union take")
                };
                Ok(RvalueOutcome::Value(union.payload.into_value()))
            }
            Rvalue::UnionInject {
                value,
                union_type,
                member_index,
                ..
            } => {
                let Type::Union(target) = union_type else {
                    return Err(Diagnostic::new("union injection requires a union type"));
                };
                // The plan both backends share must exist for every union a
                // module builds (ADR-0052 A9).
                if !self
                    .union_layouts
                    .contains_key(&crate::union_layout::union_plan_key(union_type))
                {
                    return Err(Diagnostic::new(format!(
                        "union `{union_type}` has no layout plan in this module"
                    )));
                }
                let payload = self.evaluate_owned_operand(value, env)?;
                crate::union_runtime::inject_union_member(target, *member_index, payload)
                    .map(RvalueOutcome::Value)
                    .map_err(Diagnostic::new)
            }
            Rvalue::EnumVariant {
                enum_name,
                variant_name,
                payloads,
            } => Ok(RvalueOutcome::Value(Value::EnumVariant(EnumVariantValue {
                enum_name: enum_name.as_str().into(),
                variant_name: variant_name.as_str().into(),
                payloads: (payloads
                    .iter()
                    .map(|payload| take_mir_operand(payload, env))
                    .collect::<Result<Vec<_>>>()?)
                .into(),
            }))),
            Rvalue::VariantPayload {
                scrutinee,
                variant_name: _,
                index,
            } => {
                if let Operand::MovePlace(place) = scrutinee {
                    return Ok(RvalueOutcome::Value(
                        env.take_variant_payload(place, *index)?,
                    ));
                }
                let scrutinee = self.evaluate_owned_operand(scrutinee, env)?;
                let Value::EnumVariant(variant) = scrutinee else {
                    return Err(Diagnostic::new(format!(
                        "MIR variant payload extraction expected an enum value, found `{}`",
                        scrutinee.render()
                    )));
                };
                let payload = variant
                    .payloads
                    .into_vec()
                    .into_iter()
                    .nth(*index)
                    .ok_or_else(|| {
                        Diagnostic::new(format!(
                            "enum variant `{}.{}` does not carry a payload at index {}",
                            variant.enum_name, variant.variant_name, index
                        ))
                    })?;
                Ok(RvalueOutcome::Value(payload))
            }
            Rvalue::Member { object, field } => match object {
                Operand::Place(place) => Ok(RvalueOutcome::Value(env.read_member(place, field)?)),
                // Lowering materializes every composite value in a place, so
                // no non-place Operand can contain an Instance. Keep the
                // public forged-MIR diagnostic without retaining an
                // impossible successful extraction branch.
                _ => {
                    let object = self.evaluate_operand(object, env)?;
                    Err(Diagnostic::new(format!(
                        "cannot access field `{}` on non-instance value `{}`",
                        field,
                        object.render()
                    )))
                }
            },
        }
    }

    #[cfg(test)]
    fn evaluate_call(
        &mut self,
        callee: &CallTarget,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        self.evaluate_call_for_target(callee, args, env, None)
    }

    /// Whether a function of the program, not a builtin wrapper, is named
    /// `name`.
    fn declares_user_function(&self, name: &str) -> bool {
        self.functions
            .get(name)
            .is_some_and(|function| !crate::mir::is_builtin_wrapper(function))
    }

    /// Runs the built-in function a named call or named runtime op calls.
    fn evaluate_named_builtin(
        &mut self,
        name: &str,
        args: &[MirArg],
        env: &mut Env,
        expected_return_type: Option<&Type>,
    ) -> Result<Value> {
        if let Some(budget) = &self.eval_budget {
            // The source wrappers use lists for their portable fallback. Choosing
            // it keeps their normal class fields usable on the target without
            // transporting opaque runtime collection storage.
            if name == "collections::__aura_supported" {
                return Ok(Value::Bool(false));
            }
            let available = budget.output_allowance();
            if const_memory::host_output_bound(name, args, env) > available {
                return Err(const_eval::Budget::memory_error());
            }
            let value = aura_runtime::builtin_limit::with_allowance(available, || {
                self.evaluate_named_builtin_body(name, args, env, expected_return_type)
            })?;
            self.eval_budget.as_mut().unwrap().builtin_result(&value)?;
            return Ok(value);
        }
        self.evaluate_named_builtin_body(name, args, env, expected_return_type)
    }

    fn evaluate_named_builtin_body(
        &mut self,
        name: &str,
        args: &[MirArg],
        env: &mut Env,
        expected_return_type: Option<&Type>,
    ) -> Result<Value> {
        if let Some(operation) = name.strip_prefix("iter::__aura_generator_") {
            return self.evaluate_generator_builtin(operation, args, env);
        }
        if name == "control::__retry_cancel_if_requested" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            if poll_cancellation(&self.cancellation) {
                panic::panic_any(TaskCancelledSignal);
            }
            return Ok(Value::Unit);
        }
        if name == "callable::__aura_captured" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["callable", "path"], values)?;
            let path = match &bound[1].value {
                Value::Int(path) => match path.representation() {
                    IntegerRepresentation::Unsigned(path) => i64::try_from(path).unwrap_or(0),
                    IntegerRepresentation::Signed(_) => 0,
                },
                _ => 0,
            };
            return captured_value(&bound[0].value, path);
        }
        if name == "eprint" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["value"], values)?;
            let Value::String(text) = &bound[0].value else {
                return Err(Diagnostic::new("MIR `eprint` expects rendered text"));
            };
            use std::io::Write as _;
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "{text}");
            return Ok(Value::Unit);
        }
        if name == "print" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["value"], values)?;
            let rendered_value = match (&bound[0].value, bound[0].ty.as_ref()) {
                (Value::Float(value), Some(Type::Named(name, args)))
                    if name == "float32" && args.is_empty() =>
                {
                    render_float32(*value as f32)
                }
                (Value::Float(value), _) => render_float(*value),
                (value, _) => self.render_display(value)?,
            };
            let rendered = format!("{}\n", rendered_value);
            let mut stdout = lock_stdout(&self.stdout);
            stdout.push_str(&rendered);
            drop(stdout);
            if let Some(sink) = &self.stdout_sink {
                sink(&rendered);
            }
            return Ok(Value::Unit);
        }

        if name == "range" {
            let values = evaluate_named_args(args, env)?;
            return build_range(values);
        }

        if name == "Queue" {
            let values = evaluate_named_args(args, env)?;
            if values.len() > 1 {
                return Err(Diagnostic::new(format!(
                    "`{}()` expects at most one optional `capacity` argument",
                    name
                )));
            }
            let capacity = match values.as_slice() {
                [] => None,
                [argument] => {
                    if argument.name.as_deref() != Some("capacity") && argument.name.is_some() {
                        return Err(Diagnostic::new(
                            "`Queue()` expects an optional `capacity=` argument",
                        ));
                    }
                    let capacity = expect_i32_value(&argument.value, "Queue(capacity=...)")?;
                    if capacity <= 0 {
                        return Err(Diagnostic::new(
                            "`Queue(capacity=...)` expects a positive `int32`",
                        ));
                    }
                    Some(capacity as usize)
                }
                _ => unreachable!(),
            };
            return Ok(Value::Channel(match capacity {
                Some(capacity) => ChannelValue::with_capacity(capacity),
                None => ChannelValue::new(),
            }));
        }

        if name == "list" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(Value::Vec(VecValue {
                element_type: aura_runtime::runtime_value::SharedType::from(Type::named("Unknown")),
                elements: Vec::new().into(),
                str_view: Default::default(),
            }));
        }

        if name == "set" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(Value::Set(SetValue {
                element_type: aura_runtime::runtime_value::SharedType::from(Type::named("Unknown")),
                elements: SetElements::new(),
            }));
        }

        if name == "dict" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(Value::Map(MapValue {
                key_type: Type::named("Unknown").into(),
                value_type: Type::named("Unknown").into(),
                entries: DictEntries::new(),
            }));
        }

        if name == "TaskGroup" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(Value::TaskGroup(TaskGroupValue::new(&self.cancellation)));
        }

        if name == "random::Rng" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["seed"], values)?;
            let seed = expect_i64_value(&bound[0].value, "random.Rng(seed=...)")?;
            return Ok(Value::Rng(RngValue::from_seed(seed)));
        }

        if name == "random::secure_int" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["lo", "hi"], values)?;
            let lo = expect_i64_value(&bound[0].value, "random.secure_int(...)")?;
            let hi = expect_i64_value(&bound[1].value, "random.secure_int(...)")?;
            return randomness::secure_int(lo, hi)
                .map(|value| Value::Int(IntegerValue::from_signed(i128::from(value))))
                .map_err(|error| random_resource_error_to_diagnostic(error, Some((lo, hi))));
        }

        if name == "random::secure_bytes" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["n"], values)?;
            let count = expect_i64_value(&bound[0].value, "random.secure_bytes(n)")?;
            if count < 0 {
                return Err(Diagnostic::coded(
                    "AU4003",
                    format!(
                        "`random.secure_bytes(n)` requires a non-negative byte count, found `{count}`"
                    ),
                ));
            }
            // Every supported Aura release target is 64-bit, so a
            // validated non-negative int64 always fits usize.
            let count = count as usize;
            return randomness::secure_bytes(count)
                .map(bytes_vec_value)
                .map_err(|error| random_resource_error_to_diagnostic(error, None));
        }

        if let Some((_, member_name)) = name
            .split_once('.')
            .filter(|(type_name, _)| *type_name == "Array")
        {
            let dtype = checked_mir_array_dtype(expected_return_type);
            let values = evaluate_named_args(args, env)?;
            let array = if member_name == "zeros" {
                let bound = bind_builtin_args(&["shape"], values)?;
                let shape = array_shape_from_runtime(&bound[0].value)?;
                ArrayValue::zeros(dtype, shape)?
            } else if member_name == "full" {
                let bound = bind_builtin_args(&["shape", "value"], values)?;
                let shape = array_shape_from_runtime(&bound[0].value)?;
                ArrayValue::full(dtype, shape, &bound[1].value)?
            } else {
                debug_assert_eq!(member_name, "from_list");
                let bound = bind_builtin_args(&["values", "shape"], values)?;
                let vector = checked_mir_vec_ref(&bound[0].value);
                debug_assert_eq!(ArrayDType::from_type(&vector.element_type), Some(dtype));
                let shape = array_shape_from_runtime(&bound[1].value)?;
                ArrayValue::from_vec(vector, Some(&shape))?
            };
            return Ok(Value::Array(array));
        }

        if let Some((type_name, member_name)) = name
            .split_once('.')
            .filter(|(type_name, _)| *type_name == "Duration")
        {
            if let Some(constructor) = BuiltinAssociatedFunction::resolve(type_name, member_name) {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                let value = match &bound[0].value {
                    Value::Int(value) => *value,
                    _ => {
                        return Err(Diagnostic::new(format!(
                            "`Duration.{}` expects `int64`",
                            constructor.name()
                        )))
                    }
                };
                let value = value
                    .as_i128()
                    .filter(|value| i64::try_from(*value).is_ok())
                    .ok_or_else(|| {
                        Diagnostic::new(format!(
                            "`Duration.{}` expects `int64`",
                            constructor.name()
                        ))
                    })?;
                let scale = if member_name == "ms" {
                    NANOS_PER_MILLISECOND
                } else if member_name == "seconds" {
                    NANOS_PER_SECOND
                } else {
                    debug_assert_eq!(member_name, "minutes");
                    NANOS_PER_MINUTE
                };
                // `value` is int64 and the largest scale is 60e9, so the
                // product is strictly inside the i128 Duration range.
                return Ok(Value::Duration(value * scale));
            }
        }

        if let Some((type_name, "with_capacity")) = name
            .split_once('.')
            .filter(|(type_name, _)| matches!(*type_name, "list" | "dict" | "set"))
        {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["minimum"], values)?;
            let minimum =
                expect_i64_value(&bound[0].value, &format!("{type_name}.with_capacity(...)"))?;
            let minimum = usize::try_from(minimum).map_err(|_| {
                Diagnostic::coded("AU4003", "collection capacity cannot be negative")
            })?;
            return match (type_name, expected_return_type) {
                ("list", Some(Type::Named(_, args))) if args.len() == 1 => {
                    let mut elements = Vec::new();
                    elements.try_reserve(minimum).map_err(|_| {
                        Diagnostic::coded("AU4005", "list capacity allocation failed")
                    })?;
                    Ok(Value::Vec(VecValue {
                        element_type: aura_runtime::runtime_value::SharedType::from(
                            args[0].clone(),
                        ),
                        elements: elements.into(),
                        str_view: Default::default(),
                    }))
                }
                ("dict", Some(Type::Named(_, args))) if args.len() == 2 => {
                    let mut entries = DictEntries::new();
                    entries.try_reserve(minimum).map_err(|_| {
                        Diagnostic::coded("AU4005", "dictionary capacity allocation failed")
                    })?;
                    Ok(Value::Map(MapValue {
                        key_type: args[0].clone().into(),
                        value_type: args[1].clone().into(),
                        entries,
                    }))
                }
                ("set", Some(Type::Named(_, args))) if args.len() == 1 => {
                    let mut elements = SetElements::new();
                    elements.try_reserve(minimum).map_err(|_| {
                        Diagnostic::coded("AU4005", "set capacity allocation failed")
                    })?;
                    Ok(Value::Set(SetValue {
                        element_type: aura_runtime::runtime_value::SharedType::from(
                            args[0].clone(),
                        ),
                        elements,
                    }))
                }
                _ => Err(Diagnostic::new("invalid collection capacity constructor")),
            };
        }

        if name == "cancelled" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(Value::Bool(poll_cancellation(&self.cancellation)));
        }

        if name == "yield_now" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            yield_now_with_runtime_scheduler();
            return Ok(Value::Unit);
        }

        if name == "sleep" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["duration"], values)?;
            let duration = match bound[0].value {
                Value::Duration(duration) => duration_to_host_timer(duration, "sleep(...)")
                    .map_err(|error| Diagnostic::coded("AU4001", error.to_string()))?,
                _ => {
                    return Err(Diagnostic::new(
                        "`sleep(...)` expects a duration value in MIR runtime",
                    ))
                }
            };
            sleep_with_runtime_scheduler(duration, Some(&self.cancellation))
                .map_err(timer_error_to_diagnostic)?;
            return Ok(Value::Unit);
        }

        if name == "select" {
            let values = evaluate_named_args(args, env)?;
            return select_runtime_values(
                validate_mir_select_sources(values)?,
                Some(&self.cancellation),
            );
        }

        if matches!(name, "wait_any" | "wait_all") {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["tasks", "timeout"], values)?;
            let tasks = self.expect_task_list(&bound[0].value, name)?;
            let timeout =
                expect_optional_timeout(Some(&bound[1].value), &format!("{name}(timeout=...)"))?;
            return if name == "wait_any" {
                self.wait_any(tasks, timeout)
            } else {
                self.wait_all(tasks, timeout)
            };
        }

        if name == "abs" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["value"], values)?;
            return match bound[0].value.clone() {
                Value::Int(value) => match value.representation() {
                    IntegerRepresentation::Signed(signed) if signed < 0 => {
                        if signed == i128::MIN {
                            return Err(Diagnostic::new(
                                "`abs(...)` overflowed the signed integer range",
                            ));
                        }
                        value.checked_neg().map(Value::Int).ok_or(Diagnostic::new(
                            "`abs(...)` overflowed the signed integer range",
                        ))
                    }
                    IntegerRepresentation::Signed(_) | IntegerRepresentation::Unsigned(_) => {
                        Ok(Value::Int(value))
                    }
                },
                Value::Float(value) => Ok(Value::Float(value.abs())),
                other => Err(Diagnostic::new(format!(
                    "`abs(...)` expects an integer or float value, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "min" || name == "max" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["left", "right"], values)?;
            return match (&bound[0].value, &bound[1].value) {
                (Value::Int(left), Value::Int(right)) => Ok(
                    if (name == "min" && left <= right) || (name == "max" && left >= right) {
                        bound[0].value.clone()
                    } else {
                        bound[1].value.clone()
                    },
                ),
                (Value::Float(left), Value::Float(right)) => Ok(
                    if (name == "min" && left <= right) || (name == "max" && left >= right) {
                        bound[0].value.clone()
                    } else {
                        bound[1].value.clone()
                    },
                ),
                _ => Err(Diagnostic::new(format!(
                    "`{}` expects matching numeric arguments",
                    name
                ))),
            };
        }

        if name == "sqrt" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["value"], values)?;
            return match bound[0].value.clone() {
                Value::Float(value) => Ok(Value::Float(value.sqrt())),
                other => Err(Diagnostic::new(format!(
                    "`sqrt(...)` expects `float32` or `float64`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "round" {
            return evaluate_round_builtin(args, env);
        }

        if name == "divmod" {
            return evaluate_divmod_builtin(args, env);
        }

        if name == "ord" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["text"], values)?;
            return match &bound[0].value {
                Value::String(text) => {
                    Ok(Value::Int(IntegerValue::from_i64(text_methods::ord(text)?)))
                }
                other => Err(Diagnostic::new(format!(
                    "`ord(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "chr" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["code"], values)?;
            return text_methods::chr(expect_i64_value(&bound[0].value, "chr(...)")?);
        }

        if name == "parse_int32" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["text"], values)?;
            return match &bound[0].value {
                Value::String(text) => match text.parse::<i32>() {
                    Ok(value) => Ok(result_ok(Value::Int(IntegerValue::from_signed(
                        value as i128,
                    )))),
                    Err(error) => Ok(result_err(Value::String(error.to_string().into()))),
                },
                other => Err(Diagnostic::new(format!(
                    "`parse_int32(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "parse_int64" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["text"], values)?;
            return match &bound[0].value {
                Value::String(text) => match text.parse::<i64>() {
                    Ok(value) => Ok(result_ok(Value::Int(IntegerValue::from_signed(
                        value as i128,
                    )))),
                    Err(error) => Ok(result_err(Value::String(error.to_string().into()))),
                },
                other => Err(Diagnostic::new(format!(
                    "`parse_int64(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "parse_float64" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["text"], values)?;
            return match &bound[0].value {
                Value::String(text) => match text.parse::<f64>() {
                    Ok(value) if value.is_finite() => Ok(result_ok(Value::Float(value))),
                    Ok(_) => Ok(result_err(Value::String(
                        "float must be finite".to_string().into(),
                    ))),
                    Err(error) => Ok(result_err(Value::String(error.to_string().into()))),
                },
                other => Err(Diagnostic::new(format!(
                    "`parse_float64(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "io::write" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["text"], values)?;
            return match &bound[0].value {
                Value::String(text) => {
                    let mut stdout = lock_stdout(&self.stdout);
                    stdout.push_str(text);
                    drop(stdout);
                    if let Some(sink) = &self.stdout_sink {
                        sink(text);
                    }
                    Ok(result_ok(Value::Unit))
                }
                other => Err(Diagnostic::new(format!(
                    "`io.write(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if name == "io::flush" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return Ok(result_ok(Value::Unit));
        }

        if name == "io::read_line" {
            let values = evaluate_named_args(args, env)?;
            bind_builtin_args(&[], values)?;
            return match io_read_line() {
                Ok(Some(line)) => Ok(result_ok(optional_str_value(Some(line)))),
                Ok(None) => Ok(result_ok(optional_str_value(None))),
                Err(error) => Ok(result_err(io_error(error))),
            };
        }

        if name == "fs::exists" {
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&["path"], values)?;
            return match &bound[0].value {
                Value::String(path) => Ok(Value::Bool(std::path::Path::new(path).exists())),
                other => Err(Diagnostic::new(format!(
                    "`fs.exists(...)` expects `str`, found `{}`",
                    other.render()
                ))),
            };
        }

        if let Some(result) = evaluate_bytes_mir_host_call(name, args, env) {
            return result;
        }

        if let Some(result) = evaluate_json_mir_host_call(name, args, env) {
            return result;
        }

        if is_mem_symbol(name) && !self.trusted_ffi {
            return Err(untrusted_ffi_diagnostic(name));
        }

        if let Some(metadata) = host_builtin_metadata(name) {
            let is_mem = is_mem_symbol(&metadata.qualified_name);
            if is_mem && !self.trusted_ffi {
                return Err(untrusted_ffi_diagnostic(&metadata.qualified_name));
            }
            // Checked MIR materializes builtin defaults before runtime dispatch, so
            // optional metadata parameters are present in this argument list too.
            let arg_names = metadata
                .params
                .iter()
                .map(|param| param.name.as_str())
                .collect::<Vec<_>>();
            let values = evaluate_named_args(args, env)?;
            let bound = bind_builtin_args(&arg_names, values)?;
            if let Some(budget) = &self.eval_budget {
                if name.starts_with("path::") {
                    return budget.path_builtin(name, &bound);
                }
            }
            let evaluated_args: Vec<_> = bound.into_iter().map(|argument| argument.value).collect();
            if is_mem {
                // SAFETY: `self.trusted_ffi` confirmed the package opted into
                // `allow_ffi = true` and executed through a path-checked API;
                // `host_mem` checks null and alignment before dereferencing.
                return unsafe {
                    evaluate_unsafe_host_builtin_with_program_args(
                        &metadata.qualified_name,
                        evaluated_args,
                        self.program_args.as_slice(),
                    )
                };
            }
            return evaluate_host_builtin_with_program_args(
                &metadata.qualified_name,
                evaluated_args,
                self.program_args.as_slice(),
            );
        }

        if matches!(
            name,
            "fs::read_to_string"
                | "fs::read_bytes"
                | "fs::write_string"
                | "fs::write_bytes"
                | "fs::append_string"
                | "fs::append_bytes"
                | "fs::create_dir"
                | "fs::read_dir"
                | "fs::remove_file"
                | "fs::rename"
                | "fs::open"
                | "fs::create"
                | "fs::append"
                | "net::connect"
                | "net::connect_timeout"
                | "net::listen"
                | "net::udp_bind"
                | "net::unix_listen"
                | "net::unix_connect"
                | "net::unix_connect_timeout"
                | "net::tls_listen"
                | "net::tls_connect"
                | "net::tls_connect_timeout"
                | "net::http_listen"
                | "net::websocket_listen"
                | "net::websocket_connect"
                | "net::websocket_connect_timeout"
                | "process::inherit"
                | "process::null"
                | "process::pipe"
                | "process::supervisor"
                | "process::start"
                | "process::run"
        ) {
            let values = evaluate_named_args(args, env)?;
            return self.evaluate_builtin_io_call(name, values);
        }

        Err(Diagnostic::new(format!(
            "unknown MIR built-in function `{name}`"
        )))
    }

    fn evaluate_call_for_target(
        &mut self,
        callee: &CallTarget,
        args: &[MirArg],
        env: &mut Env,
        expected_return_type: Option<&Type>,
    ) -> Result<Value> {
        match callee {
            CallTarget::Name(name) => {
                if builtin_function_for_name(name, |name| self.declares_user_function(name))
                    .is_some()
                {
                    return self.evaluate_named_builtin(name, args, env, expected_return_type);
                }
                let function =
                    self.functions.get(name).cloned().ok_or_else(|| {
                        Diagnostic::new(format!("unknown MIR function `{}`", name))
                    })?;
                let evaluated_args = evaluate_named_args(args, env)?;
                let writeback_places =
                    bind_function_writeback_places(&function.params, &evaluated_args)?;
                let borrowed_cells = if !env.raw_cells.is_empty()
                    || self.raw_parameters.contains_key(&function.name)
                {
                    Some(env.borrowed_cells(
                        &function,
                        args,
                        self.raw_parameters.get(&function.name),
                    )?)
                } else {
                    None
                };
                self.lend_argument_owners(env, &evaluated_args)?;
                if let Some(cells) = borrowed_cells {
                    self.borrowed_raw_cells = cells;
                }
                let outcome = self.call_function_for_target(
                    &function,
                    None,
                    evaluated_args,
                    expected_return_type,
                )?;
                self.apply_borrowed_param_writebacks(
                    &function.params,
                    &writeback_places,
                    outcome.updated_params,
                    env,
                )?;
                let value = outcome.value.into_result()?;
                self.publish_returned_view_projection(outcome.returned_view_projection);
                Ok(value)
            }
            CallTarget::Extern(call) => self.evaluate_extern_call(call, args, env),
            CallTarget::Value(function) => {
                self.evaluate_function_value_call(function, args, env, expected_return_type)
            }
            // A resolved operation runs the built-in method it names, so the
            // interpreter keeps one implementation per method.
            CallTarget::Runtime {
                op,
                receiver,
                receiver_place,
            } => {
                let named_args;
                let args = if args
                    .iter()
                    .any(|argument| argument.value == Operand::Default(ArgDefault::Omitted))
                {
                    named_args = name_bound_args(*op, args);
                    &named_args[..]
                } else {
                    args
                };
                // A named op runs the built-in its name calls.
                let Some(object) = receiver else {
                    if op.has_receiver() {
                        return Err(Diagnostic::new(format!(
                            "MIR runtime operation `{op}` has no receiver"
                        )));
                    }
                    return self.evaluate_named_builtin(op.name(), args, env, expected_return_type);
                };
                // A collection op reads, slices, or writes its receiver
                // where it lies, as its member spelling does.
                if matches!(
                    op,
                    RuntimeOp::List(_)
                        | RuntimeOp::Dict(_)
                        | RuntimeOp::Set(_)
                        | RuntimeOp::Array(_)
                        | RuntimeOp::Span(_)
                        | RuntimeOp::Str(StrOp::Slice | StrOp::SliceStep)
                ) {
                    return self.evaluate_member_call(
                        object,
                        op.name(),
                        receiver_place.as_deref(),
                        args,
                        expected_return_type,
                        env,
                        true,
                    );
                }
                // A `str` length is measured where the string lies.
                let borrowed_length = match (op, object) {
                    (RuntimeOp::Str(StrOp::Len | StrOp::ByteLen), Operand::Place(place)) => {
                        evaluate_borrowed_length_member(&*env.place_ref(place)?, op.name(), args)
                    }
                    _ => None,
                };
                if let Some(result) = borrowed_length {
                    return result;
                }
                let receiver_static_ty = self
                    .resolve_operand_type(object, env)
                    .filter(|ty| !matches!(ty, Type::TypeParam(_)));
                let mut receiver = self.evaluate_owned_operand(object, env)?;
                if self.has_owner_hooks
                    && matches!(
                        op,
                        RuntimeOp::Value(
                            crate::runtime_ops::ValueOp::Copy | crate::runtime_ops::ValueOp::Clone
                        )
                    )
                    && class_drop::holds_owner(&receiver)
                {
                    aura_runtime::runtime_value::class_drop::renew_owners(&mut receiver);
                }
                self.evaluate_receiver_method(
                    receiver,
                    receiver_static_ty,
                    op.name(),
                    receiver_place.as_deref(),
                    args,
                    expected_return_type,
                    env,
                )
            }
            CallTarget::Member {
                object,
                field,
                receiver_place,
                ..
            }
            | CallTarget::TraitMember {
                object,
                field,
                receiver_place,
                ..
            } => {
                if let CallTarget::TraitMember {
                    trait_name,
                    trait_args,
                    ..
                } = callee
                {
                    let receiver_static_ty = self
                        .resolve_operand_type(object, env)
                        .filter(|ty| !matches!(ty, Type::TypeParam(_) | Type::Union(_)));
                    let mut receiver = self.evaluate_owned_operand(object, env)?;
                    // A union receiver dispatches on its active member
                    // (ADR-0052 A8): the payload is the receiver, and a
                    // mutable method writes back through the payload
                    // projection so the tag cannot change during the call.
                    let mut union_receiver_place = None;
                    if let Value::Union(union) = receiver {
                        union_receiver_place = receiver_place
                            .as_deref()
                            .map(|place| format!("{place}.__union_payload_{}", union.member_index));
                        receiver = union.payload.into_value();
                    }
                    // A trait object says which type it holds. The method
                    // runs on the value, and a changed value goes back into
                    // the same object.
                    let mut held = None;
                    if let Value::TraitObject(object) = receiver {
                        held = Some(Arc::clone(&object.held));
                        receiver = object.value;
                    }
                    let resolved_receiver_ty = held
                        .as_deref()
                        .cloned()
                        .or(receiver_static_ty)
                        .or_else(|| self.infer_runtime_value_type(&receiver))
                        .ok_or_else(|| {
                            Diagnostic::new(format!(
                                "cannot resolve MIR trait receiver type for `{trait_name}.{field}`"
                            ))
                        })?;
                    let method = self
                        .find_trait_impl_method_for_trait(
                            &resolved_receiver_ty,
                            Some(trait_name),
                            field,
                            &trait_args.iter().map(|ty| substitute_type(ty, &env.type_args)).collect::<Vec<_>>(),
                        )
                        .cloned()
                        .ok_or_else(|| {
                            Diagnostic::new(format!(
                                "type `{resolved_receiver_ty}` has no MIR implementation of `{trait_name}.{field}`"
                            ))
                        })?;
                    let effective_receiver_place = union_receiver_place
                        .as_deref()
                        .or(receiver_place.as_deref());
                    return self.evaluate_resolved_trait_method_call(
                        receiver,
                        &resolved_receiver_ty,
                        held,
                        field,
                        method,
                        effective_receiver_place,
                        args,
                        expected_return_type,
                        env,
                    );
                }
                self.evaluate_member_call(
                    object,
                    field,
                    receiver_place.as_deref(),
                    args,
                    expected_return_type,
                    env,
                    false,
                )
            }
        }
    }

    /// Runs a member call that names no trait: a built-in method, a private
    /// collection operation, or a class or trait method. `resolved` says the
    /// call is a resolved runtime operation, which no trait method shadows.
    /// Lengths and slices of a place are read where the value lies, and an
    /// `Array` method runs on its place.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_member_call(
        &mut self,
        object: &Operand,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        expected_return_type: Option<&Type>,
        env: &mut Env,
        resolved: bool,
    ) -> Result<Value> {
        if matches!(field, "len" | "byte_len") {
            if let Operand::Place(place) = object {
                if let Some(result) =
                    evaluate_borrowed_length_member(&*env.place_ref(place)?, field, args)
                {
                    return result;
                }
            }
        }

        if field == "to_bytes" {
            if let Operand::Place(place) = object {
                let receiver = &*env.place_ref(place)?;
                if let Value::String(text) = receiver {
                    if !args.is_empty() {
                        return Err(Diagnostic::new("`to_bytes` does not take arguments"));
                    }
                    return evaluate_string_to_bytes_host_ref(text);
                }
            }
        }

        if field == "__slice" {
            if let Operand::Place(place) = object {
                let values = evaluate_named_args(args, env)?;
                let (start, end, span) = self.mir_slice_args(values)?;
                let result = match &*env.place_ref(place)? {
                    Value::Vec(vector) => slice_vec_owned(vector, start, end).map(Value::Vec),
                    Value::Array(array) => array.slice_first_axis(start, end).map(Value::Array),
                    Value::String(text) => slice_string_owned(text, start, end).map(Value::string),
                    other => {
                        return Err(Diagnostic::new(format!(
                            "unsupported MIR member call `__slice` on `{}`",
                            other.render()
                        )))
                    }
                };
                return result.map_err(|mut error| {
                    error.span = Some(span);
                    error
                });
            }
        }

        if field == SLICE_STEP_MEMBER {
            let values = evaluate_named_args(args, env)?;
            let (start, end, step, span) = self.mir_slice_step_args(values)?;
            let sliced = |value: &Value| match value {
                Value::Vec(vector) => {
                    slice_vec_owned_step(vector, start, end, step).map(Value::Vec)
                }
                Value::String(text) => slice_text_step(text, start, end, step).map(Value::String),
                other => Err(Diagnostic::new(format!(
                    "unsupported MIR member call `{SLICE_STEP_MEMBER}` on `{}`",
                    other.render()
                ))),
            };
            let result = match object {
                Operand::Place(place) => sliced(&*env.place_ref(place)?),
                _ => sliced(&self.evaluate_owned_operand(object, env)?),
            };
            return result.map_err(|mut error| {
                error.span = Some(span);
                error
            });
        }

        if let Operand::Place(place) = object {
            if matches!(*env.place_ref(place)?, Value::Array(_)) {
                return self.evaluate_array_place_method(place, field, args, env);
            }
        }

        // An element read clones the element, not the list: a list whose
        // elements may hold an `Array` cannot share its storage, so cloning
        // it would copy every element.
        if field == INDEX_MEMBER {
            if let Operand::Place(place) = object {
                if matches!(*env.place_ref(place)?, Value::Vec(_)) {
                    let values = evaluate_named_args(args, env)?;
                    if let Value::Vec(vector) = &*env.place_ref(place)? {
                        return self.evaluate_vec_index(vector, values);
                    }
                }
            }
        }

        let receiver_static_ty = self
            .resolve_operand_type(object, env)
            .filter(|ty| !matches!(ty, Type::TypeParam(_)));
        let mut receiver = self.evaluate_owned_operand(object, env)?;

        // A generic publisher checks the class of its actual payload.
        if field == crate::ast::CLASS_INVARIANT_METHOD
            && !matches!(&receiver,
            Value::Instance(instance) if self.classes.get(instance.class_name.as_str())
                .is_some_and(|class| class.methods.iter().any(|method| method.name == field)))
        {
            return Ok(Value::Unit);
        }

        if field == "clone" && matches!(receiver, Value::Union(_)) {
            // A union clones as its active member (ADR-0052 A6); the
            // checker admits this only when every member clones.
            if !args.is_empty() {
                return Err(Diagnostic::new("`clone` does not take arguments"));
            }
            return Ok(receiver);
        }

        if field == "__take_index_option" {
            let receiver = std::mem::replace(&mut receiver, Value::Unit);
            return match receiver {
                Value::Vec(vector) => {
                    self.evaluate_vec_method(vector, field, receiver_place, args, env)
                }
                Value::Set(set) => self.evaluate_set_method(set, field, receiver_place, args, env),
                other => Err(Diagnostic::new(format!(
                    "unsupported MIR member call `{}` on `{}`",
                    field,
                    other.render()
                ))),
            };
        }

        if field == "__slice" {
            let receiver = std::mem::replace(&mut receiver, Value::Unit);
            return match receiver {
                Value::Vec(vector) => self.evaluate_vec_method(vector, field, None, args, env),
                Value::String(text) => {
                    self.evaluate_string_method(text.into_string(), field, args, env)
                }
                other => Err(Diagnostic::new(format!(
                    "unsupported MIR member call `__slice` on `{}`",
                    other.render()
                ))),
            };
        }

        if !resolved && !matches!(receiver, Value::Instance(_)) {
            let resolved_receiver_ty = receiver_static_ty
                .clone()
                .or_else(|| self.infer_runtime_value_type(&receiver));
            if let Some(resolved_receiver_ty) = resolved_receiver_ty {
                // An instance receiver was handled above, so no class
                // method shadows the built-in member here.
                if builtin_member_for_receiver(&resolved_receiver_ty, field, |_| false).is_none() {
                    if let Some(method) = self
                        .find_trait_impl_method(&resolved_receiver_ty, field)
                        .cloned()
                    {
                        return self.evaluate_resolved_trait_method_call(
                            receiver,
                            &resolved_receiver_ty,
                            None,
                            field,
                            method,
                            receiver_place,
                            args,
                            expected_return_type,
                            env,
                        );
                    }
                }
            }
        }

        self.evaluate_receiver_method(
            receiver,
            receiver_static_ty,
            field,
            receiver_place,
            args,
            expected_return_type,
            env,
        )
    }

    /// Runs a built-in method, or a class method on an instance, on an
    /// evaluated receiver. Every member call that no trait or private
    /// operation path handled ends here, and so does every resolved runtime
    /// operation, under its source member name.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_receiver_method(
        &mut self,
        receiver: Value,
        receiver_static_ty: Option<Type>,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        expected_return_type: Option<&Type>,
        env: &mut Env,
    ) -> Result<Value> {
        let mut receiver = match receiver {
            Value::Vec(vector) => {
                return self.evaluate_vec_method(vector, field, receiver_place, args, env)
            }
            Value::Map(map) => {
                return self.evaluate_map_method(map, field, receiver_place, args, env)
            }
            Value::Set(set) => {
                return self.evaluate_set_method(set, field, receiver_place, args, env)
            }
            receiver => receiver,
        };
        if let (Value::Int(value), Some(method)) =
            (&receiver, aura_core::integer_bits::BitMethod::of(field))
        {
            return integer_bits::evaluate(method, *value, receiver_static_ty.as_ref(), args, env);
        }
        match &receiver {
            Value::Float(value) if field == "sqrt" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`sqrt` does not take arguments"));
                }
                Ok(Value::Float(value.sqrt()))
            }
            Value::Int(value) if field == "to_string" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_string` does not take arguments"));
                }
                Ok(Value::String(value.to_string().into()))
            }
            Value::Int(value) if field == "to_float" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_float` does not take arguments"));
                }
                Ok(Value::Float(value.to_f64()))
            }
            Value::Int(value)
                if matches!(
                    field,
                    "wrapping_add"
                        | "wrapping_sub"
                        | "wrapping_mul"
                        | "saturating_add"
                        | "saturating_sub"
                        | "saturating_mul"
                ) =>
            {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["rhs"], values)?;
                macro_rules! mismatch {
                    () => {
                        Diagnostic::coded(
                            "AU4001",
                            format!("`{field}` expects matching fixed-width integer operands"),
                        )
                    };
                }
                let Some(receiver_kind) = receiver_static_ty
                    .as_ref()
                    .and_then(|ty| match ty {
                        Type::Named(name, args) if args.is_empty() => {
                            IntegerKind::from_runtime_type_name(name)
                        }
                        _ => None,
                    })
                    .or_else(|| value.runtime_kind())
                else {
                    return Err(mismatch!());
                };
                // Call checking has already made `rhs` exactly the receiver type, but a
                // contextual integer literal can still arrive through a materialized MIR
                // place carrying its default `int64` runtime tag. Direct emission loads
                // that operand as the checked receiver type; mirror that coercion here.
                let with_receiver_kind =
                    |operand: IntegerValue| operand.with_runtime_kind(receiver_kind);
                let Some(left) = with_receiver_kind(*value) else {
                    return Err(mismatch!());
                };
                let Value::Int(rhs) = &bound[0].value else {
                    return Err(mismatch!());
                };
                let Some(rhs) = with_receiver_kind(*rhs) else {
                    return Err(mismatch!());
                };
                let result = match field {
                    "wrapping_add" => left.wrapping_add(rhs),
                    "wrapping_sub" => left.wrapping_sub(rhs),
                    "wrapping_mul" => left.wrapping_mul(rhs),
                    "saturating_add" => left.saturating_add(rhs),
                    "saturating_sub" => left.saturating_sub(rhs),
                    _ => {
                        debug_assert_eq!(field, "saturating_mul");
                        left.saturating_mul(rhs)
                    }
                };
                let Some(result) = result else {
                    return Err(mismatch!());
                };
                Ok(Value::Int(result))
            }
            Value::Int(value)
                if matches!(
                    field,
                    "wrapping_shl" | "wrapping_shr" | "saturating_shl" | "saturating_shr"
                ) =>
            {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["count"], values)?;
                macro_rules! mismatch {
                    () => {
                        Diagnostic::coded(
                            "AU4001",
                            format!("`{field}` expects matching fixed-width integer operands"),
                        )
                    };
                }
                let Some(receiver_kind) = receiver_static_ty
                    .as_ref()
                    .and_then(|ty| match ty {
                        Type::Named(name, args) if args.is_empty() => {
                            IntegerKind::from_runtime_type_name(name)
                        }
                        _ => None,
                    })
                    .or_else(|| value.runtime_kind())
                else {
                    return Err(mismatch!());
                };
                let with_receiver_kind =
                    |operand: IntegerValue| operand.with_runtime_kind(receiver_kind);
                let Some(left) = with_receiver_kind(*value) else {
                    return Err(mismatch!());
                };
                let Value::Int(count) = &bound[0].value else {
                    return Err(mismatch!());
                };
                let Some(count) = with_receiver_kind(*count) else {
                    return Err(mismatch!());
                };
                let result = match field {
                    "wrapping_shl" => left.wrapping_shl(count),
                    "wrapping_shr" => left.wrapping_shr(count),
                    "saturating_shl" => left.saturating_shl(count),
                    _ => {
                        debug_assert_eq!(field, "saturating_shr");
                        left.saturating_shr(count)
                    }
                };
                result
                    .map(Value::Int)
                    .map_err(|error| integer_shift_diagnostic(error, None))
            }
            Value::Float(value) if field == "to_string" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_string` does not take arguments"));
                }
                Ok(Value::String(Value::Float(*value).render().into()))
            }
            Value::Bool(value) if field == "to_string" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_string` does not take arguments"));
                }
                Ok(Value::String(value.to_string().into()))
            }
            Value::Duration(value) if field == "to_ms" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_ms` does not take arguments"));
                }
                Ok(Value::Float(duration_to_milliseconds(*value)))
            }
            Value::Duration(value) if field == "to_seconds" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_seconds` does not take arguments"));
                }
                Ok(Value::Float(duration_to_seconds(*value)))
            }
            Value::Rng(rng) => self.evaluate_rng_method(rng.clone(), field, args, env),
            Value::String(value) => {
                self.evaluate_string_method(value.to_string(), field, args, env)
            }
            Value::Channel(channel) => {
                self.evaluate_channel_method(channel.clone(), field, args, env)
            }
            Value::Task(task) => self.evaluate_task_method(task.clone(), field, args, env),
            Value::TaskGroup(group) => {
                self.evaluate_task_group_method(group.clone(), field, args, env)
            }
            Value::File(file) => self.evaluate_file_method(file.clone(), field, args, env),
            Value::TcpListener(listener) => {
                self.evaluate_tcp_listener_method(listener.clone(), field, args, env)
            }
            Value::TcpStream(stream) => {
                self.evaluate_tcp_stream_method(stream.clone(), field, args, env)
            }
            Value::UdpSocket(socket) => {
                self.evaluate_udp_socket_method(socket.clone(), field, args, env)
            }
            Value::UdpDatagram(datagram) => {
                self.evaluate_udp_datagram_method(datagram.clone(), field, args, env)
            }
            Value::HttpListener(listener) => {
                self.evaluate_http_listener_method(listener.clone(), field, args, env)
            }
            Value::HttpExchange(exchange) => {
                self.evaluate_http_exchange_method(exchange.clone(), field, args, env)
            }
            Value::WebSocketListener(listener) => {
                self.evaluate_websocket_listener_method(listener.clone(), field, args, env)
            }
            Value::WebSocket(socket) => {
                self.evaluate_websocket_method(socket.clone(), field, args, env)
            }
            Value::UnixListener(listener) => {
                self.evaluate_unix_listener_method(listener.clone(), field, args, env)
            }
            Value::UnixStream(stream) => {
                self.evaluate_unix_stream_method(stream.clone(), field, args, env)
            }
            Value::TlsListener(listener) => {
                self.evaluate_tls_listener_method(listener.clone(), field, args, env)
            }
            Value::TlsStream(stream) => {
                self.evaluate_tls_stream_method(stream.clone(), field, args, env)
            }
            Value::ProcessChild(child) => {
                self.evaluate_process_child_method(child.clone(), field, args, env)
            }
            Value::ProcessPipe(pipe) => {
                self.evaluate_process_pipe_method(pipe.clone(), field, args, env)
            }
            Value::ProcessCompleted(completed) => {
                self.evaluate_process_completed_method(completed.clone(), field, args, env)
            }
            Value::ProcessSupervisor(supervisor) => {
                self.evaluate_process_supervisor_method(supervisor.clone(), field, args, env)
            }
            Value::Instance(instance) => {
                let resolved_receiver_ty = receiver_static_ty
                    .clone()
                    .unwrap_or(Type::named(&instance.class_name));
                let class = self
                    .classes
                    .get(instance.class_name.as_str())
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::new(format!("unknown MIR class `{}`", instance.class_name))
                    })?;
                let method = class
                    .methods
                    .iter()
                    .find(|method| method.name == *field)
                    .cloned()
                    .or_else(|| {
                        self.find_trait_impl_method(&resolved_receiver_ty, field)
                            .or_else(|| {
                                self.find_trait_impl_method_for_class_name(
                                    &instance.class_name,
                                    field,
                                )
                            })
                            .cloned()
                    })
                    .ok_or_else(|| {
                        Diagnostic::new(format!(
                            "class `{}` has no MIR method `{}`",
                            class.name, field
                        ))
                    })?;
                let function = self
                    .functions
                    .get(&method.function_name)
                    .cloned()
                    .ok_or_else(|| {
                        Diagnostic::new(format!(
                            "unknown MIR method body `{}`",
                            method.function_name
                        ))
                    })?;
                let evaluated_args = evaluate_named_args(args, env)?;
                let writeback_places = evaluated_args
                    .iter()
                    .map(|argument| argument.writeback_place.clone())
                    .collect::<Vec<_>>();
                self.lend_argument_owners(env, &evaluated_args)?;
                let lent = method.receiver == Some(MirReceiverKind::BorrowMut)
                    && self.lend_mutable_owner(env, receiver_place, &receiver)?;
                let outcome = self.call_function_with_receiver_type(
                    &function,
                    Some(if lent || method.receiver == Some(MirReceiverKind::Value) {
                        std::mem::replace(&mut receiver, Value::Unit)
                    } else {
                        try_clone_mir_value(&receiver)?
                    }),
                    evaluated_args,
                    expected_return_type,
                    None,
                    Some(&resolved_receiver_ty),
                    false,
                )?;
                if method.receiver == Some(MirReceiverKind::BorrowMut) {
                    let updated = outcome.updated_receiver.ok_or_else(|| {
                        Diagnostic::new(format!(
                            "mutable MIR method `{}` did not return an updated receiver",
                            field
                        ))
                    })?;
                    if let Some(place) = receiver_place {
                        env.write_place(place, updated)?;
                    }
                }
                self.apply_borrowed_param_writebacks(
                    &function.params,
                    &writeback_places,
                    outcome.updated_params,
                    env,
                )?;
                let value = outcome.value.into_result()?;
                self.publish_returned_view_projection(outcome.returned_view_projection);
                Ok(value)
            }
            // Checked non-instance trait calls return through the trait-dispatch
            // block above before reaching this exhaustive runtime-value match.
            other => Err(Diagnostic::new(format!(
                "unsupported MIR member call `{}` on `{}`",
                field,
                other.render()
            ))),
        }
    }

    fn evaluate_extern_call(
        &mut self,
        call: &MirExternCall,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        if !self.trusted_ffi {
            return Err(untrusted_ffi_diagnostic(&call.symbol));
        }
        // A member of a union read or stored, which calls no C function.
        if call.symbol == crate::ffi::REINTERPRET_SYMBOL {
            let mut named = call.clone();
            named.symbol = crate::ffi::reinterpret_label(&call.name);
            return self.evaluate_extern_call_with(&named, args, env, |_, signature, arguments| {
                crate::ffi::reinterpret(signature, arguments)
            });
        }
        self.evaluate_extern_call_with(call, args, env, |symbol, signature, arguments| {
            let mut invoke = || {
                if signature.needs_aligned_stack() {
                    return ffi_stack::call(symbol, signature, arguments);
                }
                // SAFETY: the package author promises the declared C signature.
                unsafe { crate::ffi::call_process_symbol(symbol, signature, arguments) }
            };
            if !call.blocking {
                return invoke();
            }
            let mut result = None;
            // SAFETY: the blocking declaration permits these marshalled C
            // arguments, including opaque handles, on a pool thread. No Aura
            // callback can run there. The call joins before writeback.
            unsafe {
                aura_runtime::runtime_value::run_blocking_foreign(|| result = Some(invoke()))
            }
            .map_err(|error| FfiError::CallAdapter(error.to_string()))?;
            result.expect("successful foreign call has a result")
        })
    }

    fn evaluate_extern_call_with<F>(
        &mut self,
        call: &MirExternCall,
        args: &[MirArg],
        env: &mut Env,
        dispatch: F,
    ) -> Result<Value>
    where
        F: FnOnce(&str, &FfiSignature, &mut [FfiValue]) -> std::result::Result<FfiValue, FfiError>,
    {
        if call.abi != "C" {
            return Err(Diagnostic::coded(
                "AU4005",
                format!(
                    "FFI call to `{}` failed: unsupported runtime ABI `{}`",
                    call.symbol, call.abi
                ),
            ));
        }
        let evaluated = evaluate_named_args(args, env)?;
        let names = call
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>();
        let ordered = bind_builtin_args(&names, evaluated).map_err(|error| {
            Diagnostic::coded(
                "AU4005",
                format!("FFI call to `{}` failed: {}", call.symbol, error.message),
            )
        })?;

        let parameter_types = call
            .params
            .iter()
            .map(ffi_type_for_extern_param)
            .collect::<Result<Vec<_>>>()?;
        let result_type = match &call.c_struct_result {
            Some(layout) => FfiType::Struct(layout.interned()),
            None => ffi_type_for_extern_result(&call.return_type, call.c_string_result)?,
        };
        let signature = FfiSignature::new(parameter_types, result_type);
        let mut arguments = ordered
            .iter()
            .zip(&call.params)
            .map(|(argument, param)| match (&param.c_struct, param.pointer) {
                _ if matches!(param.ty, Type::Function { .. }) => {
                    ffi_callback_from_runtime(&self.callback_closures, &argument.value, &param.ty)
                }
                (Some(layout), true) => ffi_struct_elements_from_runtime(&argument.value, layout),
                (Some(layout), false) => ffi_struct_from_runtime(&argument.value, layout),
                (None, true) => ffi_elements_from_runtime(&argument.value, &param.ty),
                (None, false) => ffi_value_from_runtime(&argument.value, &param.ty),
            })
            .collect::<Result<Vec<_>>>()?;

        // The foreign function owns each handle it takes as `own` from
        // here on, so the handle's `drop` function does not run for it.
        for (argument, param) in ordered.iter().zip(&call.params) {
            if let (MirReceiverKind::Value, Value::FfiHandle(handle)) =
                (param.passing, &argument.value)
            {
                if handle.take_ptr().is_null() {
                    return Err(Diagnostic::coded(
                        "AU4005",
                        format!(
                            "FFI call to `{}` failed: opaque handle `{}` has already been released",
                            call.symbol,
                            handle.type_name()
                        ),
                    ));
                }
            }
        }

        // A callback the foreign function calls re-enters this interpreter.
        // Move ownership of `self` into the thread-local slot for the duration
        // of `dispatch` with an RAII guard so nested callbacks never alias
        // `&mut MirRuntime` and panics always restore the interpreter.
        let result = {
            let _callback_scope = CallbackRuntimeScope::enter(self);
            dispatch(&call.symbol, &signature, &mut arguments)
        };
        let callback_failure = CALLBACK_FAILURE.take();

        // Commit opaque handle ownership updates and wrap any returned owned
        // handle before running potentially-trapping out-parameter validations
        // (such as bool or struct checks), so mid-writeback traps neither
        // double-free a replaced handle nor leak a newly returned one.
        let mut result = result;
        let mut owned_handle_result = if matches!(result, Ok(FfiValue::OpaqueHandle(_))) {
            let Ok(value) = std::mem::replace(&mut result, Ok(FfiValue::Unit)) else {
                unreachable!("matched Ok(OpaqueHandle) above");
            };
            Some(
                runtime_value_from_ffi_with(value, &call.return_type, &call.handle_drops).map_err(
                    |error| {
                        Diagnostic::coded(
                            "AU4005",
                            format!("FFI call to `{}` failed: {}", call.symbol, error.message),
                        )
                    },
                )?,
            )
        } else {
            None
        };
        let mut deferred_writebacks = Vec::new();
        for (((index, param), argument), ffi_value) in
            call.params.iter().enumerate().zip(&ordered).zip(arguments)
        {
            if param.passing != MirReceiverKind::BorrowMut {
                continue;
            }
            if signature.parameters()[index] == FfiType::OpaqueHandleOut {
                let written = match stored_handle(&argument.value, &ffi_value) {
                    Some(kept) => kept,
                    None => runtime_value_from_ffi_with(ffi_value, &param.ty, &call.handle_drops)
                        .map_err(|error| {
                        Diagnostic::coded(
                            "AU4005",
                            format!("FFI call to `{}` failed: {}", call.symbol, error.message),
                        )
                    })?,
                };
                let place = argument.writeback_place.as_deref().ok_or_else(|| {
                    Diagnostic::coded(
                        "AU4005",
                        format!(
                            "FFI call to `{}` failed: mutable parameter `{}` requires a writeback place",
                            call.symbol, param.name
                        ),
                    )
                })?;
                env.write_place(place, written)?;
            } else {
                deferred_writebacks.push((param, argument, ffi_value));
            }
        }

        // A `mut` parameter is copy-in/out: fixed-length bytes, one
        // scalar, or one struct/array. Apply what the engine read back
        // to the original Aura place before interpreting the foreign
        // return, so both backends share the same post-call state even
        // when return validation traps.
        let mut writeback_error: Option<Diagnostic> = None;
        for (param, argument, ffi_value) in deferred_writebacks {
            let written = match ffi_value {
                FfiValue::Bytes(bytes) => Ok(bytes_runtime_value(&bytes)),
                FfiValue::Elements(scalar, words) => match &argument.value {
                    Value::Array(passed) => array_elements_runtime_value(scalar, &words, passed),
                    _ => elements_runtime_value(scalar, &words, &param.ty, &call.symbol),
                },
                FfiValue::Struct(layout, bytes) if param.pointer => {
                    aura_runtime::c_values::unpack_elements(layout, &bytes)
                        .map_err(|error| c_value_diagnostic(&call.symbol, error))
                }
                FfiValue::Struct(layout, bytes) => {
                    struct_runtime_value(layout, &bytes, &call.symbol)
                }
                other => runtime_value_from_ffi_with(other, &param.ty, &call.handle_drops).map_err(
                    |error| {
                        Diagnostic::coded(
                            "AU4005",
                            format!("FFI call to `{}` failed: {}", call.symbol, error.message),
                        )
                    },
                ),
            };
            let written = match written {
                Ok(value) => value,
                Err(error) => {
                    if writeback_error.is_none() {
                        writeback_error = Some(error);
                    }
                    continue;
                }
            };
            let place = argument.writeback_place.as_deref().ok_or_else(|| {
                Diagnostic::coded(
                    "AU4005",
                    format!(
                        "FFI call to `{}` failed: mutable parameter `{}` requires a writeback place",
                        call.symbol, param.name
                    ),
                )
            })?;
            env.write_place(place, written)?;
        }
        if let Some(error) = writeback_error {
            return Err(error);
        }

        if let Some(failure) = callback_failure {
            return Err(failure);
        }
        if let Some(value) = owned_handle_result.take() {
            return Ok(value);
        }
        let result = result.map_err(|error| ffi_runtime_diagnostic(&call.symbol, error))?;
        if let FfiValue::Struct(layout, bytes) = &result {
            return struct_runtime_value(layout, bytes, &call.symbol);
        }
        runtime_value_from_ffi_with(result, &call.return_type, &call.handle_drops).map_err(
            |error| {
                Diagnostic::coded(
                    "AU4005",
                    format!("FFI call to `{}` failed: {}", call.symbol, error.message),
                )
            },
        )
    }

    /// Calls the function `name` with the arguments C passed in `frame`,
    /// and leaves its result and what it wrote to its `mut` parameters
    /// there.
    fn call_from_c(
        &mut self,
        name: &str,
        signature: &crate::ffi::CCallback,
        frame: &mut [u64],
    ) -> Result<()> {
        let function = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| Diagnostic::new(format!("unknown MIR function `{name}`")))?;
        let mut args = Vec::with_capacity(signature.params.len());
        for (param, word) in signature.params.iter().zip(frame.iter()) {
            if param.text {
                // SAFETY: the C caller passed this address as C text, which
                // it keeps valid for the length of the callback.
                let text = unsafe { crate::ffi::callback_text(*word as usize) }
                    .map_err(|error| ffi_runtime_diagnostic(name, error))?;
                args.push(EvaluatedMirArg {
                    name: None,
                    value: Value::String(text.into()),
                    ty: Some(Type::named("str")),
                    writeback_place: None,
                });
                continue;
            }
            let ty = scalar_field_type(param.scalar);
            // C code can pass any byte as a `bool`. Nonzero is true.
            let word = match param.scalar {
                crate::ffi::FfiScalar::Bool => u64::from(*word as u8 != 0),
                _ => *word,
            };
            let crossed = param
                .scalar
                .value(word)
                .map_err(|error| ffi_runtime_diagnostic(name, error))?;
            args.push(EvaluatedMirArg {
                name: None,
                value: runtime_value_from_ffi(crossed, &ty)?,
                ty: Some(ty),
                writeback_place: None,
            });
        }
        let outcome = self.call_function(&function, None, args)?;
        for (index, value) in outcome.updated_params {
            let scalar = signature.params[index].scalar;
            let crossed = ffi_value_from_runtime(&value, &scalar_field_type(scalar))?;
            frame[index] = scalar.word(&crossed).unwrap_or_default();
        }
        let value = outcome.value.into_result()?;
        if let Some(scalar) = signature.result {
            let crossed = ffi_value_from_runtime(&value, &scalar_field_type(scalar))?;
            frame[signature.params.len()] = scalar.word(&crossed).unwrap_or_default();
        }
        Ok(())
    }

    fn evaluate_function_value_call(
        &mut self,
        function: &Operand,
        args: &[MirArg],
        env: &mut Env,
        expected_return_type: Option<&Type>,
    ) -> Result<Value> {
        let function_value = self.evaluate_owned_operand(function, env)?;
        let Value::Function(function_value) = function_value else {
            return Err(Diagnostic::new(format!(
                "indirect MIR call expected a function value, found `{}`",
                function_value.render()
            )));
        };
        let evaluated_args = evaluate_named_args(args, env)?;
        self.evaluate_function_value_with_args(
            Arc::unwrap_or_clone(function_value),
            evaluated_args,
            expected_return_type,
            env,
        )
    }

    fn evaluate_function_value_with_args(
        &mut self,
        function_value: FunctionValue,
        mut evaluated_args: Vec<EvaluatedMirArg>,
        expected_return_type: Option<&Type>,
        env: &mut Env,
    ) -> Result<Value> {
        let function = self
            .functions
            .get(&function_value.name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!("unknown MIR function `{}`", function_value.name))
            })?;
        if let Some(closure) = &function_value.closure_environment {
            let captures = closure.arguments(&function_value.name)?;
            let capture_count = captures.len();
            let mut combined = Vec::with_capacity(captures.len() + evaluated_args.len());
            for capture in captures {
                let value = match &capture.source_place {
                    Some(source) => env.read_place(source)?,
                    None => capture.value,
                };
                combined.push(EvaluatedMirArg {
                    name: None,
                    value,
                    ty: Some(capture.ty),
                    writeback_place: capture.mutable.then_some(capture.source_place).flatten(),
                });
            }
            combined.append(&mut evaluated_args);
            let writeback_places = bind_function_writeback_places(&function.params, &combined)?;
            self.lend_argument_owners(env, &combined)?;
            let outcome =
                self.call_function_for_target(&function, None, combined, expected_return_type)?;
            // Environment-owned mutable captures have no caller place: their
            // updated values return to the closure environment (C2).
            let mut place_updates = Vec::with_capacity(outcome.updated_params.len());
            for (index, value) in outcome.updated_params {
                if index < capture_count
                    && writeback_places.get(index).is_some_and(Option::is_none)
                    && function.params[index].passing == MirReceiverKind::BorrowMut
                {
                    closure.write_back_mutable(index, value)?;
                } else {
                    place_updates.push((index, value));
                }
            }
            self.apply_borrowed_param_writebacks(
                &function.params,
                &writeback_places,
                place_updates,
                env,
            )?;
            let value = outcome.value.into_result()?;
            self.publish_returned_view_projection(outcome.returned_view_projection);
            return Ok(value);
        }
        let writeback_places = bind_function_writeback_places(&function.params, &evaluated_args)?;
        self.lend_argument_owners(env, &evaluated_args)?;
        let outcome = self.call_function_for_value(
            &function,
            evaluated_args,
            &function_value.signature,
            expected_return_type,
        )?;
        self.apply_borrowed_param_writebacks(
            &function.params,
            &writeback_places,
            outcome.updated_params,
            env,
        )?;
        let value = outcome.value.into_result()?;
        self.publish_returned_view_projection(outcome.returned_view_projection);
        Ok(value)
    }

    /// Start with fresh call frames while sharing the immutable program and
    /// its indices, output and program-wide constant states.
    fn fork_for_child(&self, cancellation: CancellationContext) -> MirRuntime {
        MirRuntime {
            raw_memory_allowed: self.raw_memory_allowed,
            borrowed_raw_cells: Default::default(),
            raw_parameters: Arc::clone(&self.raw_parameters),
            has_owner_hooks: self.has_owner_hooks,
            module: Arc::clone(&self.module),
            union_layouts: Arc::clone(&self.union_layouts),
            safepoints_enabled: self.safepoints_enabled,
            recursive_functions: self.recursive_functions.clone(),
            functions: Arc::clone(&self.functions),
            display_functions: Arc::clone(&self.display_functions),
            float32_slots: Arc::clone(&self.float32_slots),
            classes: Arc::clone(&self.classes),
            trait_impls: Arc::clone(&self.trait_impls),
            stdout: Arc::clone(&self.stdout),
            stdout_sink: self.stdout_sink.clone(),
            cancellation,
            program_args: Arc::clone(&self.program_args),
            call_depth: 0,
            call_stack: Vec::new(),
            task_ancestry: self.task_ancestry.clone(),
            return_type_stack: Vec::new(),
            eval_budget: None,
            constant_states: Arc::clone(&self.constant_states),
            pending_returned_view_projection: None,
            outgoing_returned_view_projection: None,
            generator_body: false,
            callback_closures: Arc::clone(&self.callback_closures),
            trusted_ffi: self.trusted_ffi,
        }
    }

    fn fork_for_generator(&self) -> MirRuntime {
        MirRuntime {
            generator_body: true,
            ..self.fork_for_child(self.cancellation.clone())
        }
    }

    /// A runtime that runs the function of a `control.recover` call. Its
    /// call chain starts at that function, so a trap it reports names the
    /// calls the recovery covers and nothing outside them.
    fn fork_for_recovered_call(&self) -> MirRuntime {
        self.fork_for_child(self.cancellation.clone())
    }

    /// This runtime's active calls, innermost first, followed by those of
    /// the code that resumed it when it runs a generator body.
    fn call_chain(&self) -> Vec<RuntimeCallFrame> {
        let mut frames = self.call_stack.iter().rev().cloned().collect::<Vec<_>>();
        if self.generator_body {
            GENERATOR_RESUMERS.with(|resumers| {
                if let Some(outer) = resumers.borrow().last() {
                    frames.extend(outer.iter().cloned());
                }
            });
        }
        frames
    }

    /// Runs `work`, a resume or close of a generator, with this runtime's
    /// calls recorded as the body's resumer.
    fn with_generator_resumer<T>(&self, work: impl FnOnce() -> T) -> T {
        let chain = self.call_chain();
        GENERATOR_RESUMERS.with(|resumers| resumers.borrow_mut().push(chain));
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                GENERATOR_RESUMERS.with(|resumers| {
                    resumers.borrow_mut().pop();
                });
            }
        }
        let _pop = Pop;
        work()
    }

    /// The `iter.__aura_generator_*` helpers behind `Generator[T]`.
    fn evaluate_generator_builtin(
        &mut self,
        operation: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        // Generic helpers carry their type arguments in the call name.
        let operation = operation.split('[').next().unwrap_or(operation);
        let values = evaluate_named_args(args, env)?;
        match operation {
            "start" => {
                let mut bound = bind_builtin_args(&["body"], values)?;
                let body = bound.remove(0).value;
                // The checker types these helpers' arguments.
                let Value::Function(body) = body else {
                    unreachable!("a generator starts from its body closure");
                };
                let function = self
                    .functions
                    .get(&body.name)
                    .cloned()
                    .expect("a generator body names a lowered function");
                let mut supplied = Vec::new();
                if let Some(environment) = &body.closure_environment {
                    supplied.extend(environment.arguments(&body.name)?.into_iter().map(
                        |capture| EvaluatedMirArg {
                            name: None,
                            value: capture.value,
                            ty: Some(capture.ty),
                            writeback_place: None,
                        },
                    ));
                }
                let bound_args = self.bind_function_args(&function, supplied, None, None)?;
                let mut runtime = self.fork_for_generator();
                let run = move || {
                    runtime
                        .call_function_for_target(&function, None, bound_args, None)
                        .and_then(|outcome| outcome.value.into_result())
                        .map(|_| ())
                };
                Ok(Value::Generator(GeneratorValue::new(
                    run,
                    INTERPRETED_GENERATOR_STACK_BYTES,
                    true,
                    None,
                )))
            }
            "yield" => {
                let mut bound = bind_builtin_args(&["item"], values)?;
                generator_yield(bound.remove(0).value).map(Value::Bool)
            }
            "resume" | "take" | "close" => {
                let bound = bind_builtin_args(&["handle"], values)?;
                let Value::Generator(generator) = &bound[0].value else {
                    unreachable!("a generator helper takes a generator");
                };
                match operation {
                    "resume" => self
                        .with_generator_resumer(|| generator.resume())
                        .map(Value::Bool),
                    "take" => generator.take_item(),
                    _ => self
                        .with_generator_resumer(|| generator.close())
                        .map(|()| Value::Unit),
                }
            }
            _ => unreachable!("unknown generator helper `{operation}`"),
        }
    }

    fn start_task(&mut self, request: StartTaskRequest<'_>, env: &mut Env) -> Result<Value> {
        let StartTaskRequest {
            recover,
            returns_handle,
            result_is_repeatable,
            stack_size,
            task_group,
            function,
            args,
            spawn_span,
        } = request;
        let function_value = self.evaluate_operand(function, env)?;
        let Value::Function(function_value) = function_value else {
            return Err(Diagnostic::new(format!(
                "MIR task start expected a function value, found `{}`",
                function_value.render()
            )));
        };
        let function = self
            .functions
            .get(&function_value.name)
            .cloned()
            .ok_or_else(|| {
                Diagnostic::new(format!("unknown MIR function `{}`", function_value.name))
            })?;
        // Environment-owned captures of a Mutable stored target are child-owned
        // state (C8); only public mutable parameters imply a parent writeback.
        let capture_count = function_value
            .closure_environment
            .as_ref()
            .map_or(0, |environment| environment.capture_count());
        self.require_task_startable_function(&function, capture_count)?;
        // Capture evaluation and target-owned defaults both happen in the
        // parent task. The child receives a complete declaration-ordered
        // argument vector, so a dynamically selected target cannot defer its
        // default side effects until after scheduling.
        let mut supplied_args = evaluate_named_args(args, env)?;
        let is_closure = function_value.closure_environment.is_some();
        if let Some(environment) = &function_value.closure_environment {
            let captures = environment.arguments(&function_value.name)?;
            let mut combined = Vec::with_capacity(captures.len() + supplied_args.len());
            combined.extend(captures.into_iter().map(|capture| EvaluatedMirArg {
                name: None,
                value: capture.value,
                ty: Some(capture.ty),
                writeback_place: None,
            }));
            combined.append(&mut supplied_args);
            supplied_args = combined;
        }
        let bound_args = self.bind_function_args(
            &function,
            supplied_args,
            None,
            (!is_closure).then_some(&function_value.signature),
        )?;
        if recover {
            // `control.recover` (ADR-0104): the function runs here, in a
            // runtime of its own, so a trap leaves this runtime's calls as
            // they are. A cancelled task unwinds past this as a panic.
            let locks = crate::runtime_value::sync_host::mark_held_cells();
            let mut runtime = self.fork_for_recovered_call();
            let outcome = if is_closure {
                runtime.call_function_for_target(&function, None, bound_args, None)
            } else {
                runtime.call_function_for_value(
                    &function,
                    bound_args,
                    &function_value.signature,
                    None,
                )
            }
            .and_then(|outcome| outcome.value.into_result());
            return Ok(match outcome {
                Ok(value) => crate::runtime_value::result_ok(value),
                Err(trap) => {
                    crate::runtime_value::sync_host::abandon_held_cells_since(locks);
                    let trap = runtime.annotate_runtime_trap_once(trap);
                    crate::runtime_value::result_err(crate::runtime_value::recovered_trap_value(
                        trap,
                    ))
                }
            });
        }
        let mut producer_queues = Vec::new();
        for argument in &bound_args {
            collect_queue_handles(&argument.value, &mut producer_queues);
        }

        let value = self.evaluate_operand(task_group, env)?;
        let Value::TaskGroup(group_value) = value else {
            return Err(Diagnostic::new(
                "MIR task start requires a task-group value",
            ));
        };

        let mut runtime = self.fork_for_child(group_value.child_cancellation());
        let function_signature = function_value.signature.clone();
        let parent_frame = self
            .call_stack
            .last()
            .expect("task starts only while an Aura call frame is active");
        runtime.task_ancestry.push(RuntimeTaskFrame {
            task_function: function.name.clone(),
            task_entry_span: RuntimeSourceSpan::point(function.source_path.clone(), function.span),
            parent_function: parent_frame.function.clone(),
            spawn_span: RuntimeSourceSpan::point(parent_frame.span.path.clone(), spawn_span),
        });
        let entry = move || {
            if is_closure {
                runtime
                    .call_function_for_target(&function, None, bound_args, None)
                    .and_then(|outcome| outcome.value.into_result())
            } else {
                runtime
                    .call_function_for_value(&function, bound_args, &function_signature, None)
                    .and_then(|outcome| outcome.value.into_result())
            }
        };
        let register_before_submit = |task: &TaskValue| {
            group_value.register_task(task.clone());
            for queue in &producer_queues {
                queue.register_producer_task(task);
                queue.register_task_handle(task);
            }
        };
        let task = match stack_size {
            Some(stack_size) => {
                spawn_lightweight_task_with_stack_and_result_repeatability_registered(
                    stack_size,
                    result_is_repeatable,
                    entry,
                    register_before_submit,
                )
            }
            None => spawn_lightweight_task_with_result_repeatability_registered(
                result_is_repeatable,
                entry,
                register_before_submit,
            ),
        }?;

        if returns_handle {
            Ok(Value::Task(task))
        } else {
            Ok(Value::Unit)
        }
    }

    fn evaluate_task_stack_size(&self, operand: &Operand, env: &Env) -> Result<usize> {
        let value = self.evaluate_operand(operand, env)?;
        let Value::Int(bytes) = value else {
            return Err(Diagnostic::coded(
                "AU4005",
                "task stack size must evaluate to an int64 value",
            ));
        };
        let bytes = bytes.as_i128().ok_or_else(|| {
            Diagnostic::coded("AU4005", "task stack size must evaluate to an int64 value")
        })?;
        if bytes < i128::from(crate::call::MIN_TASK_STACK_BYTES)
            || bytes > i128::from(crate::call::MAX_TASK_STACK_BYTES)
        {
            return Err(Diagnostic::coded(
                "AU4005",
                format!(
                    "task stack size must be between {} and {} bytes, found {}",
                    crate::call::MIN_TASK_STACK_BYTES,
                    crate::call::MAX_TASK_STACK_BYTES,
                    bytes
                ),
            ));
        }
        usize::try_from(bytes)
            .map_err(|_| Diagnostic::coded("AU4005", "task stack size does not fit this platform"))
    }

    fn apply_borrowed_param_writebacks(
        &mut self,
        params: &[MirParam],
        writeback_places: &[Option<String>],
        updated_params: Vec<(usize, Value)>,
        env: &mut Env,
    ) -> Result<()> {
        for (index, value) in updated_params {
            let Some(param) = params.get(index) else {
                continue;
            };
            if param.passing != MirReceiverKind::BorrowMut {
                continue;
            }
            let place = writeback_places
                .get(index)
                .and_then(Option::as_deref)
                .ok_or_else(|| {
                    Diagnostic::new(format!(
                        "mutable borrowed MIR parameter `{}` requires a writeback place",
                        param.name
                    ))
                })?;
            env.write_place(place, value)?;
        }
        Ok(())
    }

    fn require_task_startable_function(
        &self,
        function: &MirFunction,
        capture_count: usize,
    ) -> Result<()> {
        if let Some(param) = function
            .params
            .iter()
            .skip(capture_count)
            .find(|param| param.passing == MirReceiverKind::BorrowMut)
        {
            return Err(Diagnostic::coded(
                "AU3002",
                format!(
                "task starting does not support mutable MIR parameter `{}` on function `{}`; child tasks cannot write back through the starting call frame",
                param.name, function.name
            ),
            ));
        }
        Ok(())
    }

    fn evaluate_rng_method(
        &mut self,
        rng: RngValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "next_int" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["lo", "hi"], values)?;
                let lo = expect_i64_value(&bound[0].value, "Rng.next_int(...)")?;
                let hi = expect_i64_value(&bound[1].value, "Rng.next_int(...)")?;
                rng.next_int(lo, hi)
                    .map(|value| Value::Int(IntegerValue::from_signed(i128::from(value))))
                    .map_err(|_| invalid_random_bounds_diagnostic(lo, hi))
            }
            "next_float" => {
                let values = evaluate_named_args(args, env)?;
                bind_builtin_args(&[], values)?;
                Ok(Value::Float(rng.next_float()))
            }
            "shuffle" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["values"], values)?;
                let mut vector = match &bound[0].value {
                    Value::Vec(vector) => vector.clone(),
                    other => {
                        return Err(Diagnostic::new(format!(
                            "`Rng.shuffle(...)` expects `list[T]`, found `{}`",
                            other.render()
                        )))
                    }
                };
                let place = bound[0].writeback_place.as_deref().ok_or_else(|| {
                    Diagnostic::new("`Rng.shuffle(...)` requires a mutable list place")
                })?;
                rng.shuffle(&mut vector.elements);
                env.write_place(place, Value::Vec(vector))?;
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported Rng method `{field}` in MIR runtime"
            ))),
        }
    }

    fn evaluate_channel_method(
        &mut self,
        channel: ChannelValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "put" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["value", "timeout"], values)?.into_iter();
                let value = bound
                    .next()
                    .expect("bound Queue.put value should exist")
                    .value;
                let timeout_arg = bound.next().expect("bound Queue.put timeout should exist");
                let timeout =
                    expect_optional_timeout(Some(&timeout_arg.value), "put(timeout=...)")?;
                let outcome = channel
                    .send_with_timeout(value, timeout, Some(&self.cancellation))
                    .map_err(timer_error_to_diagnostic)?;
                match outcome {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(SendValueError::Closed(value)) => Ok(result_err(send_error_closed(*value))),
                    Err(SendValueError::Cancelled(value)) => {
                        Ok(result_err(send_error_cancelled(*value)))
                    }
                    Err(SendValueError::TimedOut(value)) => {
                        Ok(result_err(send_error_timed_out(*value)))
                    }
                    Err(SendValueError::Full(value)) => Ok(result_err(send_error_full(*value))),
                }
            }
            "try_put" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                let value = bound
                    .into_iter()
                    .next()
                    .expect("bound Queue.try_put value should exist")
                    .value;
                match channel.try_send_result(value) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(SendValueError::Closed(value)) => Ok(result_err(send_error_closed(*value))),
                    Err(SendValueError::Full(value)) => Ok(result_err(send_error_full(*value))),
                    Err(SendValueError::Cancelled(value)) => {
                        Ok(result_err(send_error_cancelled(*value)))
                    }
                    Err(SendValueError::TimedOut(value)) => {
                        Ok(result_err(send_error_timed_out(*value)))
                    }
                }
            }
            "get" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["timeout"], values)?;
                let timeout = expect_optional_timeout(Some(&bound[0].value), "get(timeout=...)")?;
                let outcome = channel
                    .recv_result_with_cancellation(timeout, Some(&self.cancellation))
                    .map_err(timer_error_to_diagnostic)?;
                Ok(match outcome {
                    RecvValueResult::Value(value) => queue_receive_item(value),
                    RecvValueResult::Closed => queue_receive_closed(),
                    RecvValueResult::TimedOut => queue_receive_timed_out(),
                    RecvValueResult::Cancelled => queue_receive_cancelled(),
                })
            }
            "__get_in_task_group" => {
                let [task_group_arg] = args else {
                    return Err(Diagnostic::new(
                        "internal queue iteration helper expects one task-group argument",
                    ));
                };
                let task_group = self.evaluate_operand(&task_group_arg.value, env)?;
                let Value::TaskGroup(group) = task_group else {
                    return Err(Diagnostic::new(format!(
                        "internal queue iteration helper expected `TaskGroup`, found `{}`",
                        task_group.render()
                    )));
                };
                Ok(
                    match recv_for_task_group_iteration(&channel, &self.cancellation, &group) {
                        RecvValueResult::Value(value) => queue_receive_item(value),
                        RecvValueResult::Closed => queue_receive_closed(),
                        RecvValueResult::TimedOut => queue_receive_timed_out(),
                        RecvValueResult::Cancelled => queue_receive_cancelled(),
                    },
                )
            }
            "__get_with_registered_producers" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new(
                        "internal queue producer iteration helper expects no arguments",
                    ));
                }
                Ok(
                    match recv_for_registered_producers_iteration(&channel, &self.cancellation) {
                        RecvValueResult::Value(value) => queue_receive_item(value),
                        RecvValueResult::Closed => queue_receive_closed(),
                        RecvValueResult::TimedOut => queue_receive_timed_out(),
                        RecvValueResult::Cancelled => queue_receive_cancelled(),
                    },
                )
            }
            "poll" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["timeout"], values)?;
                let timeout = expect_optional_timeout(Some(&bound[0].value), "poll(timeout=...)")?;
                let outcome = if args.is_empty() {
                    if self.cancellation.is_cancelled() {
                        RecvValueResult::Cancelled
                    } else {
                        match channel.try_recv() {
                            crate::runtime_value::TryRecvResult::Value(value) => {
                                RecvValueResult::Value(value)
                            }
                            crate::runtime_value::TryRecvResult::Closed => RecvValueResult::Closed,
                            crate::runtime_value::TryRecvResult::Empty => RecvValueResult::TimedOut,
                        }
                    }
                } else {
                    channel
                        .recv_result_with_cancellation(timeout, Some(&self.cancellation))
                        .map_err(timer_error_to_diagnostic)?
                };
                Ok(match outcome {
                    RecvValueResult::Value(value) => poll_ready(value),
                    RecvValueResult::Closed
                    | RecvValueResult::TimedOut
                    | RecvValueResult::Cancelled => poll_unavailable(),
                })
            }
            "get_or" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["default", "timeout"], values)?.into_iter();
                let default = bound
                    .next()
                    .expect("bound Queue.get_or default should exist")
                    .value;
                let timeout_arg = bound
                    .next()
                    .expect("bound Queue.get_or timeout should exist");
                let timeout =
                    expect_optional_timeout(Some(&timeout_arg.value), "get_or(timeout=...)")?;
                let outcome = if args.len() == 1 && args[0].name.as_deref() != Some("timeout") {
                    if self.cancellation.is_cancelled() {
                        RecvValueResult::Cancelled
                    } else {
                        match channel.try_recv() {
                            crate::runtime_value::TryRecvResult::Value(value) => {
                                RecvValueResult::Value(value)
                            }
                            crate::runtime_value::TryRecvResult::Closed => RecvValueResult::Closed,
                            crate::runtime_value::TryRecvResult::Empty => RecvValueResult::TimedOut,
                        }
                    }
                } else {
                    channel
                        .recv_result_with_cancellation(timeout, Some(&self.cancellation))
                        .map_err(timer_error_to_diagnostic)?
                };
                Ok(match outcome {
                    RecvValueResult::Value(value) => value,
                    RecvValueResult::Closed
                    | RecvValueResult::TimedOut
                    | RecvValueResult::Cancelled => default,
                })
            }
            "close" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`close` does not take arguments"));
                }
                channel.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported channel method `{}`",
                field
            ))),
        }
    }

    fn evaluate_array_place_method(
        &mut self,
        object_place: &str,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "shape" => {
                debug_assert!(args.is_empty());
                array_place_ref(env, object_place)?.shape_value()
            }
            "clone" => {
                debug_assert!(args.is_empty());
                array_place_ref(env, object_place)?
                    .clone_member()
                    .map(Value::Array)
            }
            "get" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let coordinates = array_coordinates_from_runtime(&bound[0].value)?;
                let array = array_place_ref(env, object_place)?;
                let member = array.element_type();
                Ok(optional_value(member, array.get_optional(&coordinates)?))
            }
            "__index_option" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let coordinates = array_coordinates_from_runtime(&bound[0].value)?;
                Ok(array_place_ref(env, object_place)?
                    .get_optional(&coordinates)?
                    .map(lookup_found)
                    .unwrap_or_else(lookup_missing))
            }
            "__index" => {
                let values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), 3);
                let coordinates = array_coordinates_from_runtime(&values[0].value)?;
                let line = self.mir_index_from_value(values[1].value.clone())?;
                let column = self.mir_index_from_value(values[2].value.clone())?;
                array_place_ref(env, object_place)?
                    .get(&coordinates)
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })
            }
            "set" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index", "value"], values)?;
                let coordinates = array_coordinates_from_runtime(&bound[0].value)?;
                let member = array_place_ref(env, object_place)?.element_type();
                let previous = edit_array_place(env, object_place, |array| {
                    array.set(&coordinates, bound[1].value.clone())
                })?;
                Ok(optional_present(member, previous))
            }
            "__set_index" => {
                let values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), 4);
                let coordinates = array_coordinates_from_runtime(&values[0].value)?;
                let line = self.mir_index_from_value(values[2].value.clone())?;
                let column = self.mir_index_from_value(values[3].value.clone())?;
                edit_array_place(env, object_place, |array| {
                    array.set(&coordinates, values[1].value.clone())
                })
                .map_err(|mut error| {
                    error.span = Some(Span::new(line, column));
                    error
                })?;
                Ok(Value::Unit)
            }
            crate::runtime_ops::READ_AT_MEMBER | crate::runtime_ops::WRITE_AT_MEMBER => {
                use crate::runtime_ops as ops;
                let values = evaluate_named_args(args, env)?;
                let write = field == ops::WRITE_AT_MEMBER;
                debug_assert_eq!(
                    values.len(),
                    3 + ops::ARRAY_COORDINATE_WORDS + usize::from(write)
                );
                let mut words = [0_i64; ops::ARRAY_COORDINATE_WORDS];
                for (word, value) in words.iter_mut().zip(&values[1..]) {
                    *word = array_selection_word(&value.value)?;
                }
                let rank = usize::try_from(array_selection_word(&values[0].value)?)
                    .ok()
                    .filter(|rank| (1..=words.len()).contains(rank))
                    .ok_or_else(|| Diagnostic::coded("AU4001", "invalid Array coordinate count"))?;
                let coordinates = &words[..rank];
                let leading = values.len() - 2;
                let line = self.mir_index_from_value(values[leading].value.clone())?;
                let column = self.mir_index_from_value(values[leading + 1].value.clone())?;
                let result = if write {
                    edit_array_place(env, object_place, |array| {
                        array.set(coordinates, values[ops::WRITE_AT_VALUE].value.clone())
                    })
                    .map(|_| Value::Unit)
                } else {
                    array_place_ref(env, object_place)?.get(coordinates)
                };
                result.map_err(|mut error| {
                    error.span = Some(Span::new(line, column));
                    error
                })
            }
            SELECT_MEMBER => {
                let values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), 3);
                let words = array_coordinates_from_runtime(&values[0].value)?;
                let line = self.mir_index_from_value(values[1].value.clone())?;
                let column = self.mir_index_from_value(values[2].value.clone())?;
                ArrayAxisSelection::decode(&words)
                    .and_then(|selection| array_place_ref(env, object_place)?.select(&selection))
                    .map(Value::Array)
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })
            }
            SELECT_WORDS_MEMBER => {
                let values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), ARRAY_SELECTION_INLINE_WORDS + 2);
                let mut words = [0_i64; ARRAY_SELECTION_INLINE_WORDS];
                for (word, value) in words.iter_mut().zip(&values) {
                    *word = array_selection_word(&value.value)?;
                }
                let line =
                    self.mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS].value.clone())?;
                let column = self
                    .mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS + 1].value.clone())?;
                ArrayAxisSelection::decode_inline(words)
                    .and_then(|(selection, count)| {
                        array_place_ref(env, object_place)?.select(&selection[..count])
                    })
                    .map(Value::Array)
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })
            }
            ASSIGN_WORDS_MEMBER => {
                let mut values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), ARRAY_SELECTION_INLINE_WORDS + 3);
                let mut words = [0_i64; ARRAY_SELECTION_INLINE_WORDS];
                for (word, value) in words.iter_mut().zip(&values) {
                    *word = array_selection_word(&value.value)?;
                }
                let line = self
                    .mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS + 1].value.clone())?;
                let column = self
                    .mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS + 2].value.clone())?;
                let value =
                    std::mem::replace(&mut values[ARRAY_SELECTION_INLINE_WORDS].value, Value::Unit);
                ArrayAxisSelection::decode_inline(words)
                    .and_then(|(selection, count)| {
                        edit_array_place(env, object_place, |array| {
                            array.assign_owned(&selection[..count], value)
                        })
                    })
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })?;
                Ok(Value::Unit)
            }
            crate::runtime_ops::REDUCE_AXIS_MEMBER
            | crate::runtime_ops::MEAN_AXIS_MEMBER
            | crate::runtime_ops::UNARY_MEMBER
            | crate::runtime_ops::UNARY_INT64_MEMBER
            | crate::runtime_ops::UNARY_FLOAT64_MEMBER
            | crate::runtime_ops::PAIRWISE_MEMBER
            | crate::runtime_ops::COMPARE_MEMBER
            | crate::runtime_ops::MASK_TEST_MEMBER
            | crate::runtime_ops::MASK_COUNT_MEMBER
            | crate::runtime_ops::CHOOSE_MEMBER
            | crate::runtime_ops::CAST_INT32_MEMBER
            | crate::runtime_ops::CAST_INT64_MEMBER
            | crate::runtime_ops::CAST_FLOAT32_MEMBER
            | crate::runtime_ops::CAST_FLOAT64_MEMBER => {
                use crate::runtime_ops as ops;
                use crate::runtime_value::{
                    ArrayCompareOp, ArrayMaskOp, ArrayPairOp, ArrayUnaryOp,
                };
                let values = evaluate_named_args(args, env)?;
                // Every member ends with its source line and column.
                let leading = values.len() - 2;
                let line = self.mir_index_from_value(values[leading].value.clone())?;
                let column = self.mir_index_from_value(values[leading + 1].value.clone())?;
                let word = |index: usize| array_selection_word(&values[index].value);
                let unknown = || Diagnostic::coded("AU4001", "invalid Array member code");
                let array = array_place_ref(env, object_place)?;
                let result = match field {
                    ops::REDUCE_AXIS_MEMBER | ops::MEAN_AXIS_MEMBER => {
                        let axis = word(1)?;
                        ArrayReduction::from_code(word(0)?)
                            .ok_or_else(unknown)
                            .and_then(|reduction| array.reduce_axis(reduction, axis))
                            .map(Value::Array)
                    }
                    ops::UNARY_MEMBER | ops::UNARY_INT64_MEMBER | ops::UNARY_FLOAT64_MEMBER => {
                        ArrayUnaryOp::from_code(word(0)?)
                            .ok_or_else(unknown)
                            .and_then(|operation| array.unary(operation))
                            .map(Value::Array)
                    }
                    ops::PAIRWISE_MEMBER => ArrayPairOp::from_code(word(1)?)
                        .ok_or_else(unknown)
                        .and_then(|operation| array.pairwise(&values[0].value, operation))
                        .map(Value::Array),
                    ops::COMPARE_MEMBER => ArrayCompareOp::from_code(word(1)?)
                        .ok_or_else(unknown)
                        .and_then(|operation| array.compare(&values[0].value, operation))
                        .map(Value::Array),
                    ops::MASK_TEST_MEMBER | ops::MASK_COUNT_MEMBER => {
                        ArrayMaskOp::from_code(word(0)?)
                            .ok_or_else(unknown)
                            .and_then(|operation| array.mask_reduce(operation))
                    }
                    ops::CHOOSE_MEMBER => ArrayDType::from_code(word(2)?)
                        .ok_or_else(unknown)
                        .and_then(|dtype| array.choose(&values[0].value, &values[1].value, dtype))
                        .map(Value::Array),
                    ops::CAST_INT32_MEMBER => array.cast(ArrayDType::Int32).map(Value::Array),
                    ops::CAST_INT64_MEMBER => array.cast(ArrayDType::Int64).map(Value::Array),
                    ops::CAST_FLOAT32_MEMBER => array.cast(ArrayDType::Float32).map(Value::Array),
                    _ => array.cast(ArrayDType::Float64).map(Value::Array),
                };
                result.map_err(|mut error| {
                    error.span = Some(Span::new(line, column));
                    error
                })
            }
            UPDATE_WORDS_MEMBER => {
                let mut values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), ARRAY_SELECTION_INLINE_WORDS + 4);
                let mut words = [0_i64; ARRAY_SELECTION_INLINE_WORDS];
                for (word, value) in words.iter_mut().zip(&values) {
                    *word = array_selection_word(&value.value)?;
                }
                let operation =
                    array_selection_word(&values[ARRAY_SELECTION_INLINE_WORDS + 1].value)?;
                let line = self
                    .mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS + 2].value.clone())?;
                let column = self
                    .mir_index_from_value(values[ARRAY_SELECTION_INLINE_WORDS + 3].value.clone())?;
                let value =
                    std::mem::replace(&mut values[ARRAY_SELECTION_INLINE_WORDS].value, Value::Unit);
                ArrayBinaryOp::from_code(operation)
                    .ok_or_else(|| {
                        Diagnostic::coded("AU4001", "invalid Array binary operation code")
                    })
                    .and_then(|operation| {
                        let (selection, count) = ArrayAxisSelection::decode_inline(words)?;
                        edit_array_place(env, object_place, |array| {
                            array.update(
                                &selection[..count],
                                value,
                                operation,
                                IntegerArithmeticMode::Checked,
                            )
                        })
                    })
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })?;
                Ok(Value::Unit)
            }
            ASSIGN_MEMBER => {
                let mut values = evaluate_named_args(args, env)?;
                debug_assert_eq!(values.len(), 4);
                let words = array_coordinates_from_runtime(&values[0].value)?;
                let line = self.mir_index_from_value(values[2].value.clone())?;
                let column = self.mir_index_from_value(values[3].value.clone())?;
                let value = std::mem::replace(&mut values[1].value, Value::Unit);
                ArrayAxisSelection::decode(&words)
                    .and_then(|selection| {
                        edit_array_place(env, object_place, |array| {
                            array.assign_owned(&selection, value)
                        })
                    })
                    .map_err(|mut error| {
                        error.span = Some(Span::new(line, column));
                        error
                    })?;
                Ok(Value::Unit)
            }
            "reshape" | "permute" => {
                let values = evaluate_named_args(args, env)?;
                let name = if field == "reshape" { "shape" } else { "axes" };
                let bound = bind_builtin_args(&[name], values)?;
                let axes = array_coordinates_from_runtime(&bound[0].value)?;
                let array = array_place_ref(env, object_place)?;
                if field == "reshape" {
                    array.reshape(&axes)
                } else {
                    array.permute(&axes)
                }
                .map(Value::Array)
            }
            "flatten" => {
                debug_assert!(args.is_empty());
                array_place_ref(env, object_place)?
                    .reshape(&[-1])
                    .map(Value::Array)
            }
            "transpose" => {
                debug_assert!(args.is_empty());
                array_place_ref(env, object_place)?
                    .transpose()
                    .map(Value::Array)
            }
            "fill" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                edit_array_place(env, object_place, |array| {
                    array.fill(bound[0].value.clone())
                })?;
                Ok(Value::Unit)
            }
            "map" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["f"], values)?;
                let callback = checked_mir_function_ref(&bound[0].value);
                let output_type = checked_mir_function_return_type(&callback.signature).clone();
                debug_assert!(ArrayDType::from_type(&output_type).is_some());
                let (input_type, len, shape) = {
                    let array = array_place_ref(env, object_place)?;
                    (array.element_type(), array.len(), array.try_shape()?)
                };
                let mut mapped = try_array_buffer(len, "Array.map result")?;
                for index in 0..len {
                    let element = array_place_ref(env, object_place)?.value_at_flat(index);
                    mapped.push(self.evaluate_function_value_with_args(
                        callback.clone(),
                        vec![EvaluatedMirArg {
                            name: None,
                            value: element,
                            ty: Some(input_type.clone()),
                            writeback_place: None,
                        }],
                        Some(&output_type),
                        env,
                    )?);
                }
                ArrayValue::from_values(&output_type, shape, mapped).map(Value::Array)
            }
            "dot" | "matmul" => {
                let bound = bind_mir_arg_refs(&["other"], args)?;
                let other = borrow_mir_operand(&bound[0].value, env)?;
                let array = array_place_ref(env, object_place)?;
                let Value::Array(other) = other.as_value() else {
                    unreachable!("semantic analysis types an Array product operand as an Array")
                };
                if field == "dot" {
                    array.dot(other)
                } else {
                    array.matmul(other).map(Value::Array)
                }
            }
            "sum" | "min" | "max" | "mean" | "fast_sum" | "fast_mean" => {
                debug_assert!(args.is_empty());
                let reduction = match field {
                    "sum" => ArrayReduction::Sum,
                    "min" => ArrayReduction::Min,
                    "max" => ArrayReduction::Max,
                    "fast_sum" => ArrayReduction::FastSum,
                    "fast_mean" => ArrayReduction::FastMean,
                    _ => {
                        debug_assert_eq!(field, "mean");
                        ArrayReduction::Mean
                    }
                };
                array_place_ref(env, object_place)?.reduce(reduction)
            }
            "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "saturating_add"
            | "saturating_sub" | "saturating_mul" => {
                let bound = bind_mir_arg_refs(&["rhs"], args)?;
                let rhs = borrow_mir_operand(&bound[0].value, env)?;
                let operation = match field {
                    "wrapping_add" | "saturating_add" => ArrayBinaryOp::Add,
                    "wrapping_sub" | "saturating_sub" => ArrayBinaryOp::Sub,
                    _ => {
                        debug_assert!(matches!(field, "wrapping_mul" | "saturating_mul"));
                        ArrayBinaryOp::Mul
                    }
                };
                let mode = if field.starts_with("wrapping_") {
                    IntegerArithmeticMode::Wrapping
                } else {
                    IntegerArithmeticMode::Saturating
                };
                let array = array_place_ref(env, object_place)?;
                let result = match rhs.as_value() {
                    Value::Array(right) => array.binary(right, operation, mode),
                    scalar => array.scalar_binary(scalar, false, operation, mode),
                }?;
                Ok(Value::Array(result))
            }
            _ => unreachable!("semantic analysis lowers only supported Array methods"),
        }
    }

    /// `vector[index]` for the `__index` member: `values` holds the index
    /// and the line and column a bounds failure reports.
    fn evaluate_vec_index(&self, vector: &VecValue, values: Vec<EvaluatedMirArg>) -> Result<Value> {
        if values.len() != 3 {
            return Err(Diagnostic::new(
                "internal vector indexing requires index, line, and column operands",
            ));
        }
        let line = self.mir_index_from_value(values[1].value.clone())?;
        let column = self.mir_index_from_value(values[2].value.clone())?;
        let (supplied_index, index) =
            self.mir_vec_index_from_value(values[0].value.clone(), vector.elements.len())?;
        let value = index
            .and_then(|index| vector.elements.get(index))
            .ok_or_else(|| {
                Diagnostic::at(
                    crate::diag::Span::new(line, column),
                    format!(
                        "list index `{}` is out of bounds for length `{}`",
                        supplied_index,
                        vector.elements.len()
                    ),
                )
            })?;
        try_clone_mir_value(&value)
    }

    fn evaluate_vec_method(
        &mut self,
        vector: VecValue,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        if field.starts_with("__span_") {
            return self.evaluate_span_method(vector, field, receiver_place, args, env);
        }
        match field {
            "len" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`len` does not take arguments"));
                }
                Ok(Value::Int(IntegerValue::from_literal(
                    vector.elements.len() as u128,
                )))
            }
            "is_empty" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`is_empty` does not take arguments"));
                }
                Ok(Value::Bool(vector.elements.is_empty()))
            }
            "copy" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`copy` does not take arguments"));
                }
                Ok(Value::Vec(vector))
            }
            "append" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                let mut updated = vector;
                let Some(value) = bound.into_iter().next().map(|arg| arg.value) else {
                    return Err(Diagnostic::new(
                        "internal error: `append` should bind one argument",
                    ));
                };
                updated.elements.push(value);
                let updated_value = Value::Vec(updated);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`append` requires a mutable list place"));
                };
                env.write_place(place, updated_value)?;
                Ok(Value::Unit)
            }
            "pop" => {
                let values = evaluate_named_args(args, env)?;
                let mut updated = vector;
                let index_value = if values.is_empty() {
                    Value::Int(IntegerValue::from_signed(-1))
                } else {
                    bind_builtin_args(&["index"], values)?[0].value.clone()
                };
                let (supplied_index, index) =
                    self.mir_vec_index_from_value(index_value, updated.elements.len())?;
                let Some(index) = index.filter(|index| *index < updated.elements.len()) else {
                    return Err(Diagnostic::coded(
                        "AU4003",
                        format!(
                            "list pop index `{supplied_index}` is out of bounds for length `{}`",
                            updated.elements.len()
                        ),
                    ));
                };
                let value = updated.elements.remove(index);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`pop` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(value)
            }
            "get" | "__index_option" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let (_, index) =
                    self.mir_vec_index_from_value(bound[0].value.clone(), vector.elements.len())?;
                match index.and_then(|index| vector.elements.get(index)) {
                    Some(value) => try_clone_mir_value(&value).map(lookup_found),
                    None => Ok(lookup_missing()),
                }
            }
            "__take_index_option" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let mut updated = vector;
                let (_, index) =
                    self.mir_vec_index_from_value(bound[0].value.clone(), updated.elements.len())?;
                let value = index
                    .filter(|index| *index < updated.elements.len())
                    .map(|index| updated.elements.remove(index));
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(
                        "owned vector iteration requires its private source place",
                    ));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(value.map(lookup_found).unwrap_or_else(lookup_missing))
            }
            "__index" => {
                let values = evaluate_named_args(args, env)?;
                self.evaluate_vec_index(&vector, values)
            }
            "__slice" => {
                let values = evaluate_named_args(args, env)?;
                let (start, end, span) = self.mir_slice_args(values)?;
                slice_vec_owned(&vector, start, end)
                    .map(Value::Vec)
                    .map_err(|mut error| {
                        error.span = Some(span);
                        error
                    })
            }
            "set" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["index", "value"], values)?.into_iter();
                let index_value = bound
                    .next()
                    .expect("bound Vec.set index should exist")
                    .value;
                let value = bound
                    .next()
                    .expect("bound Vec.set value should exist")
                    .value;
                let mut updated = vector;
                let (supplied_index, index) =
                    self.mir_vec_index_from_value(index_value, updated.elements.len())?;
                let Some(index) = index.filter(|index| *index < updated.elements.len()) else {
                    return Err(Diagnostic::new(format!(
                        "list set index `{}` is out of bounds for length `{}`",
                        supplied_index,
                        updated.elements.len()
                    )));
                };
                let previous = updated.elements.replace(index, value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`set` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(previous)
            }
            "__set_index" => {
                let values = evaluate_named_args(args, env)?;
                if values.len() != 4 {
                    return Err(Diagnostic::new(
                        "internal indexed assignment requires index, value, line, and column operands",
                    ));
                }
                let mut values = values.into_iter();
                let index_value = values.next().expect("index argument should exist").value;
                let value = values.next().expect("value argument should exist").value;
                let line =
                    self.mir_index_from_value(values.next().expect("line should exist").value)?;
                let column =
                    self.mir_index_from_value(values.next().expect("column should exist").value)?;
                let mut updated = vector;
                let (supplied_index, index) =
                    self.mir_vec_index_from_value(index_value, updated.elements.len())?;
                let Some(index) = index.filter(|index| *index < updated.elements.len()) else {
                    return Err(Diagnostic::at(
                        crate::diag::Span::new(line, column),
                        format!(
                            "list index `{}` is out of bounds for length `{}`",
                            supplied_index,
                            updated.elements.len()
                        ),
                    ));
                };
                updated.elements.replace(index, value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(
                        "indexed assignment requires a mutable list place",
                    ));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "remove" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                let mut updated = vector;
                let Some(index) = updated
                    .elements
                    .iter()
                    .position(|candidate| *candidate == bound[0].value)
                else {
                    return Err(
                        Diagnostic::coded("AU4008", "collection value was not found").with_help(
                            "check `value in values` before removing when absence is expected",
                        ),
                    );
                };
                updated.elements.remove(index);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`remove` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "index" | "count" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                if field == "count" {
                    let count = vector
                        .elements
                        .iter()
                        .filter(|candidate| **candidate == bound[0].value)
                        .count();
                    return Ok(Value::Int(IntegerValue::from_literal(count as u128)));
                }
                let Some(index) = vector
                    .elements
                    .iter()
                    .position(|candidate| *candidate == bound[0].value)
                else {
                    return Err(
                        Diagnostic::coded("AU4008", "collection value was not found").with_help(
                            "check `value in values` before searching when absence is expected",
                        ),
                    );
                };
                Ok(Value::Int(IntegerValue::from_literal(index as u128)))
            }
            "swap" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["first", "second"], values)?;
                let mut updated = vector;
                let (supplied_first, first) =
                    self.mir_vec_index_from_value(bound[0].value.clone(), updated.elements.len())?;
                let (supplied_second, second) =
                    self.mir_vec_index_from_value(bound[1].value.clone(), updated.elements.len())?;
                let (Some(first), Some(second)) = (
                    first.filter(|index| *index < updated.elements.len()),
                    second.filter(|index| *index < updated.elements.len()),
                ) else {
                    return Err(Diagnostic::new(format!(
                        "list swap indices `{}` and `{}` are out of bounds for length `{}`",
                        supplied_first,
                        supplied_second,
                        updated.elements.len()
                    )));
                };
                updated.elements.swap(first, second);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`swap` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "contains" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                Ok(Value::Bool(
                    vector
                        .elements
                        .iter()
                        .any(|candidate| *candidate == bound[0].value),
                ))
            }
            "insert" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["index", "value"], values)?.into_iter();
                let index_value = bound
                    .next()
                    .expect("bound Vec.insert index should exist")
                    .value;
                let value = bound
                    .next()
                    .expect("bound Vec.insert value should exist")
                    .value;
                let mut updated = vector;
                let supplied_index = expect_i64_value(&index_value, "list.insert index")? as i128;
                let len = updated.elements.len() as i128;
                let adjusted = if supplied_index < 0 {
                    len.saturating_add(supplied_index)
                } else {
                    supplied_index
                };
                let index = adjusted.clamp(0, len) as usize;
                updated.elements.insert(index, value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`insert` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "clear" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`clear` does not take arguments"));
                }
                let mut updated = vector;
                updated.elements.clear();
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`clear` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "reverse" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`reverse` does not take arguments"));
                }
                let mut updated = vector;
                updated.elements.reverse();
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`reverse` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            FIELD_ORDER_MEMBER => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["fields", "reverse"], values)?;
                let Value::String(fields) = &bound[0].value else {
                    return Err(Diagnostic::new("`__field_order` requires a `str`"));
                };
                let reverse = expect_bool_value(&bound[1].value, "sort reverse")?;
                let order = list_field_sort::field_order(&vector.elements, fields, reverse);
                Ok(Value::Vec(VecValue {
                    element_type: aura_runtime::runtime_value::SharedType::named("int64"),
                    elements: aura_runtime::list_elements::ListElements::Int64(
                        order.unwrap_or_default().into(),
                    ),
                    str_view: Default::default(),
                }))
            }
            SORT_MEMBER | SORT_BY_KEYS_MEMBER | PERMUTE_MEMBER => {
                let values = evaluate_named_args(args, env)?;
                let list_arg = |value: &Value| match value {
                    Value::Vec(list) => Ok(list.elements.clone()),
                    _ => Err(Diagnostic::new(format!(
                        "`{field}` requires a list argument"
                    ))),
                };
                let mut updated = vector;
                match field {
                    SORT_MEMBER => {
                        let bound = bind_builtin_args(&["reverse"], values)?;
                        let reverse = expect_bool_value(&bound[0].value, "sort reverse")?;
                        list_sort::sort_elements(&mut updated.elements, reverse)?;
                    }
                    SORT_BY_KEYS_MEMBER => {
                        let bound = bind_builtin_args(&["keys", "reverse"], values)?;
                        let keys = list_arg(&bound[0].value)?;
                        let reverse = expect_bool_value(&bound[1].value, "sort reverse")?;
                        list_sort::sort_elements_by_keys(&mut updated.elements, &keys, reverse)?;
                    }
                    _ => {
                        let bound = bind_builtin_args(&["order"], values)?;
                        let order = list_arg(&bound[0].value)?;
                        list_sort::permute_elements(&mut updated.elements, &order)?;
                    }
                }
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(format!(
                        "`{field}` requires a mutable list place"
                    )));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "extend" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["other"], values)?;
                let Value::Vec(other) = bound
                    .into_iter()
                    .next()
                    .expect("bound Vec.extend value should exist")
                    .value
                else {
                    return Err(Diagnostic::new("`extend` requires another `list[T]` value"));
                };
                let mut updated = vector;
                if updated.elements.try_append(other.elements).is_err() {
                    return Err(Diagnostic::coded(
                        "AU4005",
                        "list capacity allocation failed",
                    ));
                }
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`extend` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            "reserve" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["additional"], values)?;
                let additional = expect_i64_value(&bound[0].value, "list.reserve(...)")?;
                let additional = usize::try_from(additional).map_err(|_| {
                    Diagnostic::coded("AU4003", "collection capacity cannot be negative")
                })?;
                let mut updated = vector;
                updated
                    .elements
                    .try_reserve(additional)
                    .map_err(|_| Diagnostic::coded("AU4005", "list capacity allocation failed"))?;
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`reserve` requires a mutable list place"));
                };
                env.write_place(place, Value::Vec(updated))?;
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported vector method `{}`",
                field
            ))),
        }
    }

    fn evaluate_map_method(
        &mut self,
        map: MapValue,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "len" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`len` does not take arguments"));
                }
                Ok(Value::Int(IntegerValue::from_literal(
                    map.entries.len() as u128
                )))
            }
            "is_empty" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`is_empty` does not take arguments"));
                }
                Ok(Value::Bool(map.entries.is_empty()))
            }
            "copy" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`copy` does not take arguments"));
                }
                Ok(Value::Map(map))
            }
            "get" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["key"], values)?;
                match map.entries.value_of(&bound[0].value) {
                    Some(value) => try_clone_mir_value(value).map(lookup_found),
                    None => Ok(lookup_missing()),
                }
            }
            "__index" => {
                let values = evaluate_named_args(args, env)?;
                if values.len() != 3 {
                    return Err(Diagnostic::new(
                        "internal map indexing requires key, line, and column operands",
                    ));
                }
                let key = values[0].value.clone();
                let line = self.mir_index_from_value(values[1].value.clone())?;
                let column = self.mir_index_from_value(values[2].value.clone())?;
                let value = map
                    .entries
                    .iter()
                    .find(|(candidate_key, _)| *candidate_key == key)
                    .map(|(_, value)| value)
                    .ok_or_else(|| {
                        Diagnostic::coded_at(
                            "AU4003",
                            crate::diag::Span::new(line, column),
                            format!("dict key `{}` was not present", key.render()),
                        )
                    })?;
                try_clone_mir_value(value)
            }
            "set" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["key", "value"], values)?.into_iter();
                let key = bound.next().expect("bound Map.set key should exist").value;
                let value = bound
                    .next()
                    .expect("bound Map.set value should exist")
                    .value;
                let mut updated = map;
                let previous = updated.entries.insert(key, value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(
                        "indexed assignment requires a mutable dict place",
                    ));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(previous.map(lookup_found).unwrap_or_else(lookup_missing))
            }
            "__set_index" => {
                let values = evaluate_named_args(args, env)?;
                if values.len() != 4 {
                    return Err(Diagnostic::new(
                        "internal map indexed assignment requires key, value, line, and column operands",
                    ));
                }
                let mut values = values.into_iter();
                let mut updated = map;
                let key = values.next().expect("map key should exist").value;
                let value = values.next().expect("map value should exist").value;
                updated.entries.insert(key, value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(
                        "indexed assignment requires a mutable dict place",
                    ));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(Value::Unit)
            }
            "remove" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["key"], values)?;
                let mut updated = map;
                let removed = updated
                    .entries
                    .remove(&bound[0].value)
                    .map(|(_, value)| value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`remove` requires a mutable dict place"));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(removed.map(lookup_found).unwrap_or_else(lookup_missing))
            }
            "contains_key" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["key"], values)?;
                Ok(Value::Bool(map.entries.contains_key(&bound[0].value)))
            }
            "keys" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`keys` does not take arguments"));
                }
                let mut elements =
                    try_array_buffer(map.entries.len(), "Array-containing Map key copy")?;
                for (key, _) in &map.entries {
                    elements.push(try_clone_mir_value(key)?);
                }
                Ok(Value::Vec(VecValue {
                    element_type: aura_runtime::runtime_value::SharedType::from(Type::clone(
                        &map.key_type,
                    )),
                    elements: elements.into(),
                    str_view: Default::default(),
                }))
            }
            "values" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`values` does not take arguments"));
                }
                let mut elements =
                    try_array_buffer(map.entries.len(), "Array-containing Map value copy")?;
                for (_, value) in &map.entries {
                    elements.push(try_clone_mir_value(value)?);
                }
                Ok(Value::Vec(VecValue {
                    element_type: aura_runtime::runtime_value::SharedType::from(Type::clone(
                        &map.value_type,
                    )),
                    elements: elements.into(),
                    str_view: Default::default(),
                }))
            }
            "items" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new(format!(
                        "`{}` does not take arguments",
                        field
                    )));
                }
                let mut elements =
                    try_array_buffer(map.entries.len(), "Array-containing Map entry copy")?;
                for (key, value) in &map.entries {
                    elements.push(Value::Tuple(TupleValue {
                        element_types: vec![
                            Type::clone(&map.key_type),
                            Type::clone(&map.value_type),
                        ]
                        .into(),
                        elements: vec![try_clone_mir_value(key)?, try_clone_mir_value(value)?],
                    }));
                }
                Ok(Value::Vec(VecValue {
                    element_type: aura_runtime::runtime_value::SharedType::from(Type::Tuple(vec![
                        Type::clone(&map.key_type),
                        Type::clone(&map.value_type),
                    ])),
                    elements: elements.into(),
                    str_view: Default::default(),
                }))
            }
            "clear" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`clear` does not take arguments"));
                }
                let mut updated = map;
                updated.entries.clear();
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`clear` requires a mutable map place"));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(Value::Unit)
            }
            "update" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["other"], values)?;
                let Value::Map(other) = bound
                    .into_iter()
                    .next()
                    .expect("bound dict.update value should exist")
                    .value
                else {
                    return Err(Diagnostic::new(
                        "`update` requires another `dict[K, V]` value",
                    ));
                };
                let mut updated = map;
                for (key, value) in other.entries {
                    updated.entries.insert(key, value);
                }
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`update` requires a mutable dict place"));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(Value::Unit)
            }
            "reserve" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["additional"], values)?;
                let additional = expect_i64_value(&bound[0].value, "dict.reserve(...)")?;
                let additional = usize::try_from(additional).map_err(|_| {
                    Diagnostic::coded("AU4003", "collection capacity cannot be negative")
                })?;
                let mut updated = map;
                updated.entries.try_reserve(additional).map_err(|_| {
                    Diagnostic::coded("AU4005", "dictionary capacity allocation failed")
                })?;
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`reserve` requires a mutable dict place"));
                };
                env.write_place(place, Value::Map(updated))?;
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported dict method `{}`",
                field
            ))),
        }
    }

    fn evaluate_string_method(
        &mut self,
        text: String,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "len" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`len` does not take arguments"));
                }
                Ok(Value::Int(IntegerValue::from_literal(
                    text.chars().count() as u128
                )))
            }
            "byte_len" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`byte_len` does not take arguments"));
                }
                Ok(Value::Int(IntegerValue::from_literal(text.len() as u128)))
            }
            "__slice" => {
                let values = evaluate_named_args(args, env)?;
                let (start, end, span) = self.mir_slice_args(values)?;
                slice_string_owned(&text, start, end)
                    .map(Value::string)
                    .map_err(|mut error| {
                        error.span = Some(span);
                        error
                    })
            }
            "contains" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(needle) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`contains` requires a `str` argument"));
                };
                Ok(Value::Bool(text.contains(needle.as_str())))
            }
            "starts_with" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(prefix) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`starts_with` requires a `str` argument"));
                };
                Ok(Value::Bool(text.starts_with(prefix.as_str())))
            }
            "ends_with" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(suffix) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`ends_with` requires a `str` argument"));
                };
                Ok(Value::Bool(text.ends_with(suffix.as_str())))
            }
            "split" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(separator) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`split` requires a `str` argument"));
                };
                Ok(Value::Vec(VecValue {
                    element_type: aura_runtime::runtime_value::SharedType::from(Type::named("str")),
                    elements: text.split(separator.as_str()).map(Value::string).collect(),
                    str_view: Default::default(),
                }))
            }
            "replace" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["from", "to"], values)?;
                let Value::String(from) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`replace` requires `str` for `from`"));
                };
                let Value::String(to) = bound[1].value.clone() else {
                    return Err(Diagnostic::new("`replace` requires `str` for `to`"));
                };
                Ok(Value::String(
                    aura_runtime::text_methods::replace_checked(
                        text.as_str(),
                        from.as_str(),
                        to.as_str(),
                    )?
                    .into(),
                ))
            }
            "to_lower" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_lower` does not take arguments"));
                }
                Ok(Value::String(
                    aura_runtime::text_methods::change_case_checked(text.as_str(), false)?.into(),
                ))
            }
            "to_upper" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`to_upper` does not take arguments"));
                }
                Ok(Value::String(
                    aura_runtime::text_methods::change_case_checked(text.as_str(), true)?.into(),
                ))
            }
            "join" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["parts"], values)?;
                let Value::Vec(parts) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`join` requires `list[str]`"));
                };
                let mut rendered_parts = Vec::new();
                for value in parts.elements {
                    let Value::String(part) = value else {
                        return Err(Diagnostic::new("`join` requires `list[str]`"));
                    };
                    rendered_parts.push(part);
                }
                Ok(Value::String(
                    aura_runtime::text_methods::join_checked(&rendered_parts, text.as_str())?
                        .into(),
                ))
            }
            "add" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["other"], values)?;
                let Value::String(other) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`add` requires a `str` argument"));
                };
                Ok(Value::string(text + &other))
            }
            "strip_prefix" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(prefix) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`strip_prefix` requires a `str` argument"));
                };
                Ok(optional_str_value(
                    text.strip_prefix(prefix.as_str()).map(str::to_string),
                ))
            }
            "strip_suffix" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["text"], values)?;
                let Value::String(suffix) = bound[0].value.clone() else {
                    return Err(Diagnostic::new("`strip_suffix` requires a `str` argument"));
                };
                Ok(optional_str_value(
                    text.strip_suffix(suffix.as_str()).map(str::to_string),
                ))
            }
            "trim" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`trim` does not take arguments"));
                }
                Ok(Value::String(text.trim().to_string().into()))
            }
            "trim_start" | "trim_end" | "split_once" | "rsplit_once" | "lines" | "chars"
            | "split_whitespace" | "find" | "count" | "repeat" | "char_at" => {
                let parameters: &[&str] = match field {
                    "split_once" | "rsplit_once" => &["separator"],
                    "find" | "count" => &["text"],
                    "repeat" => &["count"],
                    "char_at" => &["index"],
                    _ => &[],
                };
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(parameters, values)?;
                let (argument, count) = match (field, bound.first()) {
                    ("repeat", Some(argument)) => {
                        (None, expect_i64_value(&argument.value, "str.repeat(...)")?)
                    }
                    ("char_at", Some(argument)) => {
                        (None, expect_i64_value(&argument.value, "str.char_at(...)")?)
                    }
                    (_, Some(argument)) => {
                        let Value::String(argument) = &argument.value else {
                            return Err(Diagnostic::new(format!(
                                "`{field}` requires a `str` argument"
                            )));
                        };
                        (Some(argument.as_str()), 0)
                    }
                    (_, None) => (None, 0),
                };
                text_methods::evaluate_text_method(field, &text, argument, count)
            }
            "clone" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`clone` does not take arguments"));
                }
                Ok(Value::String(text.into()))
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported string method `{}`",
                field
            ))),
        }
    }

    fn evaluate_set_method(
        &mut self,
        set: SetValue,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "len" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`len` does not take arguments"));
                }
                Ok(Value::Int(IntegerValue::from_literal(
                    set.elements.len() as u128
                )))
            }
            "is_empty" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`is_empty` does not take arguments"));
                }
                Ok(Value::Bool(set.elements.is_empty()))
            }
            "copy" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`copy` does not take arguments"));
                }
                Ok(Value::Set(set))
            }
            "contains" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                Ok(Value::Bool(set.elements.contains_key(&bound[0].value)))
            }
            "add" => {
                let values = evaluate_named_args(args, env)?;
                let value = bind_builtin_args(&["value"], values)?
                    .into_iter()
                    .next()
                    .expect("bound set.add value should exist")
                    .value;
                let mut updated = set;
                let inserted = updated.elements.insert(value);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`add` requires a mutable set place"));
                };
                env.write_place(place, Value::Set(updated))?;
                let _ = inserted;
                Ok(Value::Unit)
            }
            "remove" | "discard" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["value"], values)?;
                let mut updated = set;
                let removed = updated.elements.remove(&bound[0].value).is_some();
                if !removed && field == "remove" {
                    return Err(
                        Diagnostic::coded("AU4008", "collection value was not found").with_help(
                            "check `value in values` before removing when absence is expected",
                        ),
                    );
                }
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`remove` requires a mutable set place"));
                };
                env.write_place(place, Value::Set(updated))?;
                Ok(Value::Unit)
            }
            "union"
            | "intersection"
            | "difference"
            | "symmetric_difference"
            | "is_subset"
            | "is_superset"
            | "is_disjoint"
            | "update" => {
                let values = evaluate_named_args(args, env)?;
                let Value::Set(other) = bind_builtin_args(&["other"], values)?
                    .into_iter()
                    .next()
                    .expect("bound set argument should exist")
                    .value
                else {
                    return Err(Diagnostic::new(format!(
                        "`{field}` requires another `set[T]` value"
                    )));
                };
                if field == "update" {
                    let mut updated = set;
                    for element in other.elements.into_vec() {
                        updated.elements.insert(element);
                    }
                    let Some(place) = receiver_place else {
                        return Err(Diagnostic::new("`update` requires a mutable set place"));
                    };
                    env.write_place(place, Value::Set(updated))?;
                    return Ok(Value::Unit);
                }
                use aura_runtime::collection_index::{set_algebra, SetAlgebra};
                match set_algebra(field, &set.elements, &other.elements)
                    .expect("the arm names set-algebra methods")
                {
                    SetAlgebra::Elements(elements) => Ok(Value::Set(SetValue {
                        element_type: set.element_type,
                        elements,
                    })),
                    SetAlgebra::Holds(holds) => Ok(Value::Bool(holds)),
                }
            }
            "clear" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`clear` does not take arguments"));
                }
                let mut updated = set;
                updated.elements.clear();
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`clear` requires a mutable set place"));
                };
                env.write_place(place, Value::Set(updated))?;
                Ok(Value::Unit)
            }
            "reserve" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["additional"], values)?;
                let additional = expect_i64_value(&bound[0].value, "set.reserve(...)")?;
                let additional = usize::try_from(additional).map_err(|_| {
                    Diagnostic::coded("AU4003", "collection capacity cannot be negative")
                })?;
                let mut updated = set;
                updated
                    .elements
                    .try_reserve(additional)
                    .map_err(|_| Diagnostic::coded("AU4005", "set capacity allocation failed"))?;
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new("`reserve` requires a mutable set place"));
                };
                env.write_place(place, Value::Set(updated))?;
                Ok(Value::Unit)
            }
            "__index_option" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let index = self.mir_index_from_value(bound[0].value.clone())?;
                match set.elements.get(index) {
                    Some(value) => try_clone_mir_value(value).map(lookup_found),
                    None => Ok(lookup_missing()),
                }
            }
            "__take_index_option" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["index"], values)?;
                let index = self.mir_index_from_value(bound[0].value.clone())?;
                let mut updated = set;
                let value = updated.elements.remove_index(index);
                let Some(place) = receiver_place else {
                    return Err(Diagnostic::new(
                        "owned set iteration requires its private source place",
                    ));
                };
                env.write_place(place, Value::Set(updated))?;
                Ok(value.map(lookup_found).unwrap_or_else(lookup_missing))
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported set method `{}`",
                field
            ))),
        }
    }

    /// The private range operations of `Span[T]` views (ADR-0061, B2).
    fn evaluate_span_method(
        &mut self,
        mut vector: VecValue,
        field: &str,
        receiver_place: Option<&str>,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        let values = evaluate_named_args(args, env)?
            .into_iter()
            .map(|argument| argument.value)
            .collect::<Vec<_>>();
        let int = |index: usize| -> Result<i128> {
            match values.get(index) {
                Some(Value::Int(value)) => value
                    .as_i128()
                    .ok_or_else(|| Diagnostic::new("span operand is outside the signed range")),
                _ => Err(Diagnostic::new(format!(
                    "internal span operation `{field}` expects an integer operand {index}"
                ))),
            }
        };
        let flag = |index: usize| int(index).is_ok_and(|value| value != 0);
        let located = |result: Result<Value>, line: usize, column: usize| {
            result.map_err(|mut error| {
                error.span = Some(Span::new(line, column));
                error
            })
        };
        let list_len = vector.elements.len();
        let write_back = |env: &mut Env, vector: VecValue| -> Result<()> {
            let Some(place) = receiver_place else {
                return Err(Diagnostic::new(format!(
                    "`{field}` requires a mutable list place"
                )));
            };
            env.write_place(place, Value::Vec(vector))
        };
        match field {
            "__span_start" | "__span_stop" => {
                let line = self.mir_index_from_value(values[6].clone())?;
                let column = self.mir_index_from_value(values[7].clone())?;
                let bound = crate::runtime_value::span_bound(
                    list_len,
                    int(0)?,
                    int(1)?,
                    flag(3).then(|| int(2)).transpose()?,
                    flag(5).then(|| int(4)).transpose()?,
                    field == "__span_stop",
                )
                .map(|bound| Value::Int(IntegerValue::from_signed(bound)));
                located(bound, line, column)
            }
            "__span_index" => {
                let line = self.mir_index_from_value(values[3].clone())?;
                let column = self.mir_index_from_value(values[4].clone())?;
                let index = crate::runtime_value::span_index(list_len, int(0)?, int(1)?, int(2)?)
                    .map(|index| Value::Int(IntegerValue::from_signed(index)));
                located(index, line, column)
            }
            "__span_contains" | "__span_find" | "__span_count" => {
                let elements = crate::runtime_value::span_elements(&vector, int(0)?, int(1)?)?;
                crate::runtime_value::span_search(&elements, &values[2], field)
            }
            "__span_eq" => {
                let left = crate::runtime_value::span_elements(&vector, int(0)?, int(1)?)?;
                let Value::Vec(other) = &values[2] else {
                    return Err(Diagnostic::new("span equality expects a list operand"));
                };
                let other_len = match int(4)? {
                    -1 => other.elements.len() as i128,
                    len => len,
                };
                let right = crate::runtime_value::span_elements(other, int(3)?, other_len)?;
                Ok(Value::Bool(left == right))
            }
            "__span_extract" => {
                let taken = crate::runtime_value::span_extract(&mut vector, int(0)?, int(1)?)?;
                write_back(env, vector)?;
                Ok(Value::Vec(taken))
            }
            "__span_restore" => {
                let Value::Vec(restored) = values[1].clone() else {
                    return Err(Diagnostic::new("span restore expects a list operand"));
                };
                crate::runtime_value::span_restore(&mut vector, int(0)?, restored)?;
                write_back(env, vector)?;
                Ok(Value::Unit)
            }
            "__span_fill" => {
                crate::runtime_value::span_fill(&mut vector, int(0)?, int(1)?, &values[2])?;
                write_back(env, vector)?;
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unknown internal span operation `{field}`"
            ))),
        }
    }

    fn mir_slice_args(
        &self,
        values: Vec<EvaluatedMirArg>,
    ) -> Result<(Option<i128>, Option<i128>, Span)> {
        let Ok([start, has_start, end, has_end, line, column]) =
            <Vec<EvaluatedMirArg> as TryInto<[EvaluatedMirArg; 6]>>::try_into(values)
        else {
            return Err(Diagnostic::new(
                "internal slicing requires start, has_start, end, has_end, line, and column operands",
            ));
        };
        let Value::Int(start) = start.value else {
            return Err(Diagnostic::new(
                "internal slice start operand must be an integer",
            ));
        };
        let start = start
            .as_i128()
            .ok_or_else(|| Diagnostic::new("slice start is outside the supported signed range"))?;
        let Value::Bool(has_start) = has_start.value else {
            return Err(Diagnostic::new(
                "internal slice has_start operand must be bool",
            ));
        };
        let Value::Int(end) = end.value else {
            return Err(Diagnostic::new(
                "internal slice end operand must be an integer",
            ));
        };
        let end = end
            .as_i128()
            .ok_or_else(|| Diagnostic::new("slice end is outside the supported signed range"))?;
        let Value::Bool(has_end) = has_end.value else {
            return Err(Diagnostic::new(
                "internal slice has_end operand must be bool",
            ));
        };
        let line = self.mir_index_from_value(line.value)?;
        let column = self.mir_index_from_value(column.value)?;
        Ok((
            has_start.then_some(start),
            has_end.then_some(end),
            Span::new(line, column),
        ))
    }

    /// The arguments of `__slice_step`: a slice's, with the step before the
    /// line and column.
    fn mir_slice_step_args(
        &self,
        mut values: Vec<EvaluatedMirArg>,
    ) -> Result<(Option<i128>, Option<i128>, i128, Span)> {
        if values.len() != 7 {
            return Err(Diagnostic::new(
                "internal stepped slicing requires start, has_start, end, has_end, step, line, and column operands",
            ));
        }
        let Value::Int(step) = values.remove(4).value else {
            return Err(Diagnostic::new(
                "internal slice step operand must be an integer",
            ));
        };
        let step = step
            .as_i128()
            .ok_or_else(|| Diagnostic::new("slice step is outside the supported signed range"))?;
        let (start, end, span) = self.mir_slice_args(values)?;
        Ok((start, end, step, span))
    }

    fn mir_index_from_value(&self, value: Value) -> Result<usize> {
        let Value::Int(value) = value else {
            return Err(Diagnostic::new("list indices must be integers"));
        };
        let Some(index) = value.as_i128() else {
            return Err(Diagnostic::new(
                "list index is outside the supported signed range",
            ));
        };
        if index < 0 {
            return Err(Diagnostic::new(format!(
                "list index `{}` cannot be negative",
                index
            )));
        }
        usize::try_from(index)
            .map_err(|_| Diagnostic::new("list index does not fit in the MIR address space"))
    }

    fn mir_vec_index_from_value(&self, value: Value, len: usize) -> Result<(i128, Option<usize>)> {
        let Value::Int(value) = value else {
            return Err(Diagnostic::new("list indices must be integers"));
        };
        let Some(supplied) = value.as_i128() else {
            return Err(Diagnostic::new(
                "list index is outside the supported signed range",
            ));
        };
        // Rust's supported pointer widths fit losslessly in i128, so this conversion
        // has no runtime failure case to defend or cover.
        let len = len as i128;
        let normalized = if supplied < 0 {
            // `len` is non-negative and `supplied` is negative, so this sum
            // cannot overflow either end of the i128 range.
            len + supplied
        } else {
            supplied
        };
        Ok((supplied, usize::try_from(normalized).ok()))
    }

    fn evaluate_task_method(
        &mut self,
        task: TaskValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "result" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["timeout"], values)?;
                let timeout =
                    expect_optional_timeout(Some(&bound[0].value), "result(timeout=...)")?;
                self.join_task(task, timeout)
            }
            "poll" => {
                let values = evaluate_named_args(args, env)?;
                let bound = bind_builtin_args(&["timeout"], values)?;
                let timeout = expect_optional_timeout(Some(&bound[0].value), "poll(timeout=...)")?;
                task.claim_result_observation()?;
                let outcome = if args.is_empty() {
                    if self.cancellation.is_cancelled() {
                        TaskWaitStatus::Cancelled
                    } else if let Some(result) = task.completed_result_observed() {
                        TaskWaitStatus::Ready(match result {
                            crate::runtime_value::TaskExecutionResult::Ready(result) => result,
                            crate::runtime_value::TaskExecutionResult::Cancelled => {
                                return Ok(poll_unavailable());
                            }
                        })
                    } else {
                        TaskWaitStatus::TimedOut
                    }
                } else {
                    task.wait_result_with_cancellation_observed(timeout, Some(&self.cancellation))
                        .map_err(timer_error_to_diagnostic)?
                };
                Ok(match outcome {
                    TaskWaitStatus::Ready(result) => result
                        .map(poll_ready)
                        .unwrap_or_else(|_| poll_unavailable()),
                    TaskWaitStatus::TimedOut | TaskWaitStatus::Cancelled => poll_unavailable(),
                })
            }
            "result_or" => {
                let values = evaluate_named_args(args, env)?;
                let mut bound = bind_builtin_args(&["default", "timeout"], values)?.into_iter();
                let default = bound
                    .next()
                    .expect("bound Task.result_or default should exist")
                    .value;
                let timeout_arg = bound
                    .next()
                    .expect("bound Task.result_or timeout should exist");
                let timeout =
                    expect_optional_timeout(Some(&timeout_arg.value), "result_or(timeout=...)")?;
                task.claim_result_observation()?;
                let outcome = if args.len() == 1 && args[0].name.as_deref() != Some("timeout") {
                    if self.cancellation.is_cancelled() {
                        TaskWaitStatus::Cancelled
                    } else if let Some(result) = task.completed_result_observed() {
                        match result {
                            crate::runtime_value::TaskExecutionResult::Ready(result) => {
                                TaskWaitStatus::Ready(result)
                            }
                            crate::runtime_value::TaskExecutionResult::Cancelled => {
                                TaskWaitStatus::Cancelled
                            }
                        }
                    } else {
                        TaskWaitStatus::TimedOut
                    }
                } else {
                    task.wait_result_with_cancellation_observed(timeout, Some(&self.cancellation))
                        .map_err(timer_error_to_diagnostic)?
                };
                Ok(match outcome {
                    TaskWaitStatus::Ready(result) => result.unwrap_or(default),
                    TaskWaitStatus::TimedOut | TaskWaitStatus::Cancelled => default,
                })
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported task method `{}`",
                field
            ))),
        }
    }

    fn evaluate_task_group_method(
        &mut self,
        group: TaskGroupValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "cancel" => {
                if !args.is_empty() {
                    return Err(Diagnostic::new("`cancel` does not take arguments"));
                }
                group.cancel();
                Ok(Value::Unit)
            }
            "start" => {
                if args.is_empty() {
                    return Err(Diagnostic::new(format!(
                        "`{}` expects a target function followed by its arguments",
                        field
                    )));
                }
                Err(Diagnostic::new(
                    "task-group start should lower to MIR `Spawn` directly",
                ))
            }
            _ => {
                let _ = env;
                Err(Diagnostic::new(format!(
                    "unsupported task-group method `{}`",
                    field
                )))
            }
        }
    }

    fn evaluate_builtin_io_call(
        &mut self,
        name: &str,
        values: Vec<EvaluatedMirArg>,
    ) -> Result<Value> {
        if name.starts_with("fs::") {
            // A filesystem operation sees every buffered `fs.File` write,
            // as in a native build.
            flush_buffered_files();
        }
        match name {
            "process::inherit" => {
                bind_builtin_args(&[], values)?;
                Ok(process_stdio_inherit())
            }
            "process::null" => {
                bind_builtin_args(&[], values)?;
                Ok(process_stdio_null())
            }
            "process::pipe" => {
                bind_builtin_args(&[], values)?;
                Ok(process_stdio_pipe())
            }
            "process::supervisor" => {
                bind_builtin_args(&[], values)?;
                Ok(Value::ProcessSupervisor(ProcessSupervisorValue::new()))
            }
            "process::start" => {
                let bound = bind_builtin_args(
                    &[
                        "command", "cwd", "env", "stdin", "stdout", "stderr", "group",
                    ],
                    values,
                )?;
                let command = expect_command_vec(&bound[0].value, "process.start(...)")?;
                if command.is_empty() {
                    return Ok(result_err(process_error_no_command()));
                }
                let cwd = expect_optional_string_value(&bound[1].value, "process.start(...)")?;
                let env = expect_headers_map(&bound[2].value, "process.start(...)")?;
                let stdin = decode_process_stdio(&bound[3].value, "process.start(...)")?;
                let stdout = decode_process_stdio(&bound[4].value, "process.start(...)")?;
                let stderr = decode_process_stdio(&bound[5].value, "process.start(...)")?;
                let group = expect_bool_value(&bound[6].value, "process.start(...)")?;
                match ProcessChildValue::spawn(command, cwd, env, stdin, stdout, stderr, group) {
                    Ok(child) => Ok(result_ok(Value::ProcessChild(child))),
                    Err(error) => Ok(result_err(process_error_spawn(error.to_string()))),
                }
            }
            "process::run" => {
                let bound = bind_builtin_args(
                    &[
                        "command", "cwd", "env", "stdin", "stdout", "stderr", "timeout", "group",
                    ],
                    values,
                )?;
                let command = expect_command_vec(&bound[0].value, "process.run(...)")?;
                if command.is_empty() {
                    return Ok(result_err(process_error_no_command()));
                }
                let cwd = expect_optional_string_value(&bound[1].value, "process.run(...)")?;
                let env = expect_headers_map(&bound[2].value, "process.run(...)")?;
                let stdin = decode_process_stdio(&bound[3].value, "process.run(...)")?;
                let stdout = decode_process_stdio(&bound[4].value, "process.run(...)")?;
                let stderr = decode_process_stdio(&bound[5].value, "process.run(...)")?;
                let timeout =
                    match expect_process_optional_timeout(&bound[6].value, "process.run(...)") {
                        Ok(timeout) => timeout,
                        Err(error) => return Ok(result_err(error)),
                    };
                let group = expect_bool_value(&bound[7].value, "process.run(...)")?;
                let child =
                    match ProcessChildValue::spawn(command, cwd, env, stdin, stdout, stderr, group)
                    {
                        Ok(child) => child,
                        Err(error) => {
                            return Ok(result_err(process_error_spawn(error.to_string())))
                        }
                    };
                let stdout_task = child
                    .stdout()
                    .map(|pipe| {
                        let cancellation = self.cancellation.clone();
                        spawn_lightweight_task(move || {
                            match pipe.read_all_bytes(Some(&cancellation)) {
                                Ok(bytes) => Ok(bytes_vec_value(bytes)),
                                Err(error) => Err(Diagnostic::new(format!(
                                    "process stdout capture failed: {}",
                                    error
                                ))),
                            }
                        })
                    })
                    .transpose()?;
                let stderr_task = child
                    .stderr()
                    .map(|pipe| {
                        let cancellation = self.cancellation.clone();
                        spawn_lightweight_task(move || {
                            match pipe.read_all_bytes(Some(&cancellation)) {
                                Ok(bytes) => Ok(bytes_vec_value(bytes)),
                                Err(error) => Err(Diagnostic::new(format!(
                                    "process stderr capture failed: {}",
                                    error
                                ))),
                            }
                        })
                    })
                    .transpose()?;
                let status = match child.wait(timeout, Some(&self.cancellation)) {
                    ProcessChildWaitStatus::Exited(status) => status,
                    ProcessChildWaitStatus::TimedOut => {
                        child.close();
                        return Ok(result_err(process_error_timed_out()));
                    }
                    ProcessChildWaitStatus::Cancelled => {
                        child.close();
                        return Ok(result_err(process_error_cancelled()));
                    }
                    ProcessChildWaitStatus::Failed(error) => {
                        child.close();
                        return Ok(result_err(process_error_io(error)));
                    }
                };
                let stdout = self.await_process_capture_task(stdout_task, "stdout")?;
                let stderr = self.await_process_capture_task(stderr_task, "stderr")?;
                Ok(result_ok(Value::ProcessCompleted(
                    ProcessCompletedValue::new(
                        crate::runtime_value::process_exit_status(status),
                        stdout,
                        stderr,
                    ),
                )))
            }
            "fs::read_to_string" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "fs.read_to_string(...)")?;
                match run_blocking_io(
                    move || {
                        let bytes = read_file_limited(&path, "fs.read_to_string")?;
                        String::from_utf8(bytes)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
                    },
                    Some(&self.cancellation),
                ) {
                    Ok(text) => Ok(result_ok(Value::String(text.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::read_bytes" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "fs.read_bytes(...)")?;
                match run_blocking_io(
                    move || read_file_limited(&path, "fs.read_bytes"),
                    Some(&self.cancellation),
                ) {
                    Ok(bytes) => Ok(result_ok(bytes_vec_value(bytes))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::write_string" | "fs::append_string" => {
                let bound = bind_builtin_args(&["path", "text"], values)?;
                let (path, text) = match (&bound[0].value, &bound[1].value) {
                    (Value::String(path), Value::String(text)) => (path, text),
                    (other, _) if !matches!(other, Value::String(_)) => {
                        return Err(Diagnostic::new(format!(
                            "`{}` expects `str` for `path`",
                            name
                        )))
                    }
                    (_, other) => {
                        return Err(Diagnostic::new(format!(
                            "`{}` expects `str` for `text`, found `{}`",
                            name,
                            other.render()
                        )))
                    }
                };
                let path = path.clone();
                let text = text.clone();
                let write_name = name.to_string();
                let outcome = run_blocking_io(
                    move || {
                        if write_name == "fs::write_string" {
                            std::fs::write(path, text)
                        } else {
                            use std::io::Write;
                            std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                                .and_then(|mut file| file.write_all(text.as_bytes()))
                        }
                    },
                    Some(&self.cancellation),
                );
                match outcome {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::write_bytes" | "fs::append_bytes" => {
                let bound = bind_builtin_args(&["path", "bytes"], values)?;
                let path = expect_string_value(&bound[0].value, name)?;
                let bytes = expect_bytes_value(&bound[1].value, name)?;
                let write_name = name.to_string();
                let outcome = run_blocking_io(
                    move || {
                        if write_name == "fs::write_bytes" {
                            std::fs::write(path, bytes)
                        } else {
                            use std::io::Write;
                            std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                                .and_then(|mut file| file.write_all(&bytes))
                        }
                    },
                    Some(&self.cancellation),
                );
                match outcome {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::create_dir" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "fs.create_dir(...)")?;
                match run_blocking_io(
                    move || crate::runtime_value::create_dir_once(path),
                    Some(&self.cancellation),
                ) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::read_dir" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "fs.read_dir(...)")?;
                match run_blocking_io(
                    move || {
                        let mut names = std::fs::read_dir(path)?
                            .map(|entry| {
                                entry.map(|entry| entry.file_name().to_string_lossy().to_string())
                            })
                            .collect::<std::io::Result<Vec<_>>>()?;
                        names.sort();
                        Ok(names)
                    },
                    Some(&self.cancellation),
                ) {
                    Ok(names) => Ok(result_ok(Value::Vec(VecValue {
                        element_type: aura_runtime::runtime_value::SharedType::from(Type::named(
                            "str",
                        )),
                        elements: names.into_iter().map(Value::string).collect(),
                        str_view: Default::default(),
                    }))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::remove_file" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "fs.remove_file(...)")?;
                match run_blocking_io(
                    move || crate::runtime_value::remove_file_checked(path),
                    Some(&self.cancellation),
                ) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::rename" => {
                let bound = bind_builtin_args(&["source", "target"], values)?;
                let source = expect_string_value(&bound[0].value, "fs.rename(...)")?;
                let target = expect_string_value(&bound[1].value, "fs.rename(...)")?;
                match run_blocking_io(
                    move || std::fs::rename(source, target),
                    Some(&self.cancellation),
                ) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "fs::open" | "fs::create" | "fs::append" => {
                let bound = bind_builtin_args(&["path"], values)?;
                match &bound[0].value {
                    Value::String(path) => {
                        let opened = match name {
                            "fs::open" => FileValue::open(path),
                            "fs::create" => FileValue::create(path),
                            "fs::append" => FileValue::append(path),
                            _ => unreachable!(),
                        };
                        match opened {
                            Ok(file) => Ok(result_ok(Value::File(file))),
                            Err(error) => Ok(result_err(io_error(error))),
                        }
                    }
                    other => Err(Diagnostic::new(format!(
                        "`{}` expects `str`, found `{}`",
                        name,
                        other.render()
                    ))),
                }
            }
            "net::connect" => {
                let bound = bind_builtin_args(&["address"], values)?;
                match &bound[0].value {
                    Value::String(address) => {
                        match TcpStreamValue::connect(address, None, Some(&self.cancellation)) {
                            Ok(stream) => Ok(result_ok(Value::TcpStream(stream))),
                            Err(error) => Ok(result_err(io_error(error))),
                        }
                    }
                    other => Err(Diagnostic::new(format!(
                        "`net.connect(...)` expects `str`, found `{}`",
                        other.render()
                    ))),
                }
            }
            "net::connect_timeout" => {
                let bound = bind_builtin_args(&["address", "timeout"], values)?;
                let address = expect_string_value(&bound[0].value, "net.connect_timeout(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "net.connect_timeout(...)");
                match TcpStreamValue::connect(&address, timeout, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::TcpStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::listen" => {
                let bound = bind_builtin_args(&["address"], values)?;
                match &bound[0].value {
                    Value::String(address) => match TcpListenerValue::bind(address) {
                        Ok(listener) => Ok(result_ok(Value::TcpListener(listener))),
                        Err(error) => Ok(result_err(io_error(error))),
                    },
                    other => Err(Diagnostic::new(format!(
                        "`net.listen(...)` expects `str`, found `{}`",
                        other.render()
                    ))),
                }
            }
            "net::udp_bind" => {
                let bound = bind_builtin_args(&["address"], values)?;
                let address = expect_string_value(&bound[0].value, "net.udp_bind(...)")?;
                match UdpSocketValue::bind(&address) {
                    Ok(socket) => Ok(result_ok(Value::UdpSocket(socket))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::unix_listen" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "net.unix_listen(...)")?;
                match UnixListenerValue::bind(&path) {
                    Ok(listener) => Ok(result_ok(Value::UnixListener(listener))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::unix_connect" => {
                let bound = bind_builtin_args(&["path"], values)?;
                let path = expect_string_value(&bound[0].value, "net.unix_connect(...)")?;
                match UnixStreamValue::connect(&path, None, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::UnixStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::unix_connect_timeout" => {
                let bound = bind_builtin_args(&["path", "timeout"], values)?;
                let path = expect_string_value(&bound[0].value, "net.unix_connect_timeout(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "net.unix_connect_timeout(...)");
                match UnixStreamValue::connect(&path, timeout, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::UnixStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::tls_listen" => {
                let bound =
                    bind_builtin_args(&["address", "cert_pem_path", "key_pem_path"], values)?;
                let address = expect_string_value(&bound[0].value, "net.tls_listen(...)")?;
                let cert = expect_string_value(&bound[1].value, "net.tls_listen(...)")?;
                let key = expect_string_value(&bound[2].value, "net.tls_listen(...)")?;
                match TlsListenerValue::bind(&address, &cert, &key) {
                    Ok(listener) => Ok(result_ok(Value::TlsListener(listener))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::tls_connect" => {
                let bound = bind_builtin_args(&["address", "server_name", "ca_pem_path"], values)?;
                let address = expect_string_value(&bound[0].value, "net.tls_connect(...)")?;
                let server_name = expect_string_value(&bound[1].value, "net.tls_connect(...)")?;
                let ca = expect_string_value(&bound[2].value, "net.tls_connect(...)")?;
                match TlsStreamValue::connect(
                    &address,
                    &server_name,
                    Some(&ca),
                    None,
                    Some(&self.cancellation),
                ) {
                    Ok(stream) => Ok(result_ok(Value::TlsStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::tls_connect_timeout" => {
                let bound = bind_builtin_args(
                    &["address", "server_name", "ca_pem_path", "timeout"],
                    values,
                )?;
                let address = expect_string_value(&bound[0].value, "net.tls_connect_timeout(...)")?;
                let server_name =
                    expect_string_value(&bound[1].value, "net.tls_connect_timeout(...)")?;
                let ca = expect_string_value(&bound[2].value, "net.tls_connect_timeout(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[3].value), "net.tls_connect_timeout(...)");
                match TlsStreamValue::connect(
                    &address,
                    &server_name,
                    Some(&ca),
                    timeout,
                    Some(&self.cancellation),
                ) {
                    Ok(stream) => Ok(result_ok(Value::TlsStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::http_listen" => {
                let bound = bind_builtin_args(&["address"], values)?;
                let address = expect_string_value(&bound[0].value, "net.http_listen(...)")?;
                match HttpListenerValue::bind(&address) {
                    Ok(listener) => Ok(result_ok(Value::HttpListener(listener))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::websocket_listen" => {
                let bound = bind_builtin_args(&["address"], values)?;
                let address = expect_string_value(&bound[0].value, "net.websocket_listen(...)")?;
                match WebSocketListenerValue::bind(&address) {
                    Ok(listener) => Ok(result_ok(Value::WebSocketListener(listener))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::websocket_connect" => {
                let bound = bind_builtin_args(&["url"], values)?;
                let url = expect_string_value(&bound[0].value, "net.websocket_connect(...)")?;
                match WebSocketValue::connect(&url, None) {
                    Ok(socket) => Ok(result_ok(Value::WebSocket(socket))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "net::websocket_connect_timeout" => {
                let bound = bind_builtin_args(&["url", "timeout"], values)?;
                let url =
                    expect_string_value(&bound[0].value, "net.websocket_connect_timeout(...)")?;
                let timeout = io_timeout_or_return!(
                    Some(&bound[1].value),
                    "net.websocket_connect_timeout(...)"
                );
                match WebSocketValue::connect(&url, timeout) {
                    Ok(socket) => Ok(result_ok(Value::WebSocket(socket))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported builtin I/O call `{}`",
                name
            ))),
        }
    }

    fn await_process_capture_task(&self, task: Option<TaskValue>, label: &str) -> Result<Vec<u8>> {
        let Some(task) = task else {
            return Ok(Vec::new());
        };
        let outcome = task
            .wait_result_with_cancellation(None, Some(&self.cancellation))
            .map_err(timer_error_to_diagnostic)?;
        match outcome {
            TaskWaitStatus::Ready(Ok(Value::Vec(vector)))
                if vector.element_type == Type::named("uint8") =>
            {
                vector
                    .elements
                    .into_iter()
                    .map(|value| match value {
                        Value::Int(value) => value
                            .as_i128()
                            .and_then(|value| u8::try_from(value).ok())
                            .ok_or_else(|| {
                                Diagnostic::new(format!(
                                    "process {} capture returned a non-byte integer",
                                    label
                                ))
                            }),
                        other => Err(Diagnostic::new(format!(
                            "process {} capture returned `{}` inside `list[uint8]`",
                            label,
                            other.render()
                        ))),
                    })
                    .collect()
            }
            TaskWaitStatus::Ready(Ok(other)) => Err(Diagnostic::new(format!(
                "process {} capture returned `{}` instead of `list[uint8]`",
                label,
                other.render()
            ))),
            TaskWaitStatus::Ready(Err(error)) => Err(error),
            TaskWaitStatus::TimedOut => Err(Diagnostic::new(format!(
                "process {} capture timed out unexpectedly",
                label
            ))),
            TaskWaitStatus::Cancelled => Err(Diagnostic::new(format!(
                "process {} capture was cancelled unexpectedly",
                label
            ))),
        }
    }

    fn evaluate_file_method(
        &mut self,
        file: FileValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "read_all" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.read_all() {
                    Ok(text) => Ok(result_ok(Value::String(text.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_bytes" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.read_bytes() {
                    Ok(bytes) => Ok(result_ok(bytes_vec_value(bytes))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_line" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.read_line() {
                    Ok(line) => Ok(result_ok(optional_str_value(line))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_lines" => {
                let bound = bind_builtin_args(&["max_lines"], evaluate_named_args(args, env)?)?;
                let max_lines = expect_i64_value(&bound[0].value, "read_lines(...)")?;
                match file.read_lines(max_lines) {
                    Ok(lines) => Ok(result_ok(lines)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_chunk" => {
                let bound = bind_builtin_args(&["max_bytes"], evaluate_named_args(args, env)?)?;
                let max_bytes = expect_i64_value(&bound[0].value, "read_chunk(...)")?;
                match file.read_chunk(max_bytes) {
                    Ok(chunk) => Ok(result_ok(optional_bytes_value(chunk.map(bytes_vec_value)))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "write_all" => {
                let bound = bind_builtin_args(&["text"], evaluate_named_args(args, env)?)?;
                match &bound[0].value {
                    Value::String(text) => match file.write_all(text) {
                        Ok(()) => Ok(result_ok(Value::Unit)),
                        Err(error) => Ok(result_err(io_error(error))),
                    },
                    other => Err(Diagnostic::new(format!(
                        "`write_all(...)` expects `str`, found `{}`",
                        other.render()
                    ))),
                }
            }
            "write_bytes" => {
                let bound = bind_builtin_args(&["bytes"], evaluate_named_args(args, env)?)?;
                let bytes = expect_bytes_value(&bound[0].value, "write_bytes(...)")?;
                match file.write_bytes(&bytes) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "flush" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.flush() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "sync" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.sync() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "seek" | "seek_relative" | "seek_from_end" => {
                let bound = bind_builtin_args(&["offset"], evaluate_named_args(args, env)?)?;
                let offset = expect_i64_value(&bound[0].value, &format!("{field}(...)"))?;
                let target = match field {
                    "seek" => u64::try_from(offset).map(io::SeekFrom::Start).map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "file seek requires an offset of zero or more",
                        )
                    }),
                    "seek_relative" => Ok(io::SeekFrom::Current(offset)),
                    _ => Ok(io::SeekFrom::End(offset)),
                };
                match target.and_then(|target| file.seek(target)) {
                    Ok(position) => Ok(result_ok(Value::Int(IntegerValue::from_i64(
                        i64::try_from(position).unwrap_or(i64::MAX),
                    )))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "tell" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match file.tell() {
                    Ok(position) => Ok(result_ok(Value::Int(IntegerValue::from_i64(
                        i64::try_from(position).unwrap_or(i64::MAX),
                    )))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "truncate" => {
                let bound = bind_builtin_args(&["size"], evaluate_named_args(args, env)?)?;
                let size = expect_i64_value(&bound[0].value, "truncate(...)")?;
                match file.truncate(size) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                file.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR file method `{}`",
                field
            ))),
        }
    }

    fn evaluate_process_child_method(
        &mut self,
        child: ProcessChildValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "stdin" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(child
                    .stdin()
                    .map(Value::ProcessPipe)
                    .map(|pipe| optional_present(Type::named("process.Pipe"), pipe))
                    .unwrap_or_else(|| optional_absent(Type::named("process.Pipe"))))
            }
            "stdout" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(child
                    .stdout()
                    .map(Value::ProcessPipe)
                    .map(|pipe| optional_present(Type::named("process.Pipe"), pipe))
                    .unwrap_or_else(|| optional_absent(Type::named("process.Pipe"))))
            }
            "stderr" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(child
                    .stderr()
                    .map(Value::ProcessPipe)
                    .map(|pipe| optional_present(Type::named("process.Pipe"), pipe))
                    .unwrap_or_else(|| optional_absent(Type::named("process.Pipe"))))
            }
            "wait" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    match expect_process_optional_timeout(&bound[0].value, "wait(timeout=...)") {
                        Ok(timeout) => timeout,
                        Err(error) => return Ok(process_wait_failed(error)),
                    };
                Ok(match child.wait(timeout, Some(&self.cancellation)) {
                    ProcessChildWaitStatus::Exited(status) => process_wait_exited(status),
                    ProcessChildWaitStatus::TimedOut => process_wait_timed_out(),
                    ProcessChildWaitStatus::Cancelled => process_wait_cancelled(),
                    ProcessChildWaitStatus::Failed(error) => {
                        process_wait_failed(process_error_from_io(error))
                    }
                })
            }
            "wait_or_none" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = match expect_process_optional_timeout(
                    &bound[0].value,
                    "wait_or_none(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match child.wait_or_none(timeout, Some(&self.cancellation)) {
                    Ok(Some(status)) => Ok(result_ok(optional_present(
                        Type::named("process.ExitStatus"),
                        process_exit_status(status),
                    ))),
                    Ok(None) => Ok(result_ok(optional_absent(Type::named(
                        "process.ExitStatus",
                    )))),
                    Err(error) => Ok(result_err(error)),
                }
            }
            "wait_ok" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = match expect_process_optional_timeout(
                    &bound[0].value,
                    "wait_ok(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match child.wait_ok(timeout, Some(&self.cancellation)) {
                    Ok(status) => Ok(result_ok(process_exit_status(status))),
                    Err(error) => Ok(result_err(error)),
                }
            }
            "kill" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match child.kill() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "terminate" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match child.terminate() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                child.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR process child method `{}`",
                field
            ))),
        }
    }

    fn evaluate_process_pipe_method(
        &mut self,
        pipe: ProcessPipeValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "read_all" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match pipe.read_all(Some(&self.cancellation)) {
                    Ok(text) => Ok(result_ok(Value::String(text.into()))),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "read_line" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = match expect_process_optional_timeout(
                    &bound[0].value,
                    "read_line(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match pipe.read_line(timeout, Some(&self.cancellation)) {
                    Ok(Some(line)) => Ok(result_ok(optional_str_value(Some(line)))),
                    Ok(None) => Ok(result_ok(optional_str_value(None))),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "read_bytes" => {
                let bound =
                    bind_builtin_args(&["max_bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let max_bytes = expect_i32_value(&bound[0].value, "read_bytes(...)")?;
                let max_bytes = usize::try_from(max_bytes).map_err(|_| {
                    Diagnostic::new("`read_bytes(...)` expects a non-negative `max_bytes`")
                })?;
                let timeout = match expect_process_optional_timeout(
                    &bound[1].value,
                    "read_bytes(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match pipe.read_bytes(max_bytes, timeout, Some(&self.cancellation)) {
                    Ok(Some(bytes)) => Ok(result_ok(optional_bytes_value(Some(bytes_vec_value(
                        bytes,
                    ))))),
                    Ok(None) => Ok(result_ok(optional_bytes_value(None))),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "write_all" => {
                let bound =
                    bind_builtin_args(&["text", "timeout"], evaluate_named_args(args, env)?)?;
                let text = expect_string_value(&bound[0].value, "write_all(...)")?;
                let timeout = match expect_process_optional_timeout(
                    &bound[1].value,
                    "write_all(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match pipe.write_all(&text, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "write_bytes" => {
                let bound =
                    bind_builtin_args(&["bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let bytes = expect_bytes_value(&bound[0].value, "write_bytes(...)")?;
                let timeout = match expect_process_optional_timeout(
                    &bound[1].value,
                    "write_bytes(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match pipe.write_bytes(&bytes, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "flush" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match pipe.flush() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(process_error_from_io(error))),
                }
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                pipe.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR process pipe method `{}`",
                field
            ))),
        }
    }

    fn evaluate_process_completed_method(
        &mut self,
        completed: ProcessCompletedValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "status" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(completed.status())
            }
            "success" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(Value::Bool(completed.success()))
            }
            "stdout" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                completed
                    .stdout()
                    .map(Value::string)
                    .map_err(|error| Diagnostic::coded("AU4005", error.to_string()))
            }
            "stderr" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                completed
                    .stderr()
                    .map(Value::string)
                    .map_err(|error| Diagnostic::coded("AU4005", error.to_string()))
            }
            "stdout_bytes" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(bytes_vec_value(completed.stdout_bytes()))
            }
            "stderr_bytes" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(bytes_vec_value(completed.stderr_bytes()))
            }
            "check" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match completed.check() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(error)),
                }
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR process completed method `{}`",
                field
            ))),
        }
    }

    fn evaluate_process_supervisor_method(
        &mut self,
        supervisor: ProcessSupervisorValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "start" => {
                // MIR binds every `start` parameter, filling each omitted one
                // with its default.
                let mut bound = bind_builtin_args(
                    &[
                        "name",
                        "command",
                        "cwd",
                        "env",
                        "stdin",
                        "stdout",
                        "stderr",
                        "restart",
                        "backoff",
                        "max_restarts",
                        "group",
                    ],
                    evaluate_named_args(args, env)?,
                )?
                .into_iter()
                .map(|argument| argument.value);
                let mut next = || bound.next().expect("`start` binds eleven parameters");
                let name = expect_owned_string_value(next(), "start(...)")?;
                let command = expect_owned_command_vec(next(), "start(...)")?;
                let cwd = expect_owned_optional_string_value(next(), "start(...)")?;
                let env = expect_owned_headers_map(next(), "start(...)")?;
                let stdin = decode_process_stdio(&next(), "start(...)")?;
                let stdout = decode_process_stdio(&next(), "start(...)")?;
                let stderr = decode_process_stdio(&next(), "start(...)")?;
                let restart = decode_process_restart_policy(&next(), "start(...)")?;
                let backoff = match expect_duration_value(&next(), "start(...)") {
                    Ok(backoff) => backoff,
                    Err(error) => return Ok(result_err(error)),
                };
                let max_restarts = expect_supervisor_max_restarts(&next(), "start(...)")?;
                let group = expect_bool_value(&next(), "start(...)")?;
                match supervisor.start(
                    name,
                    command,
                    cwd,
                    env,
                    stdin,
                    stdout,
                    stderr,
                    restart,
                    backoff,
                    max_restarts,
                    group,
                ) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(error)),
                }
            }
            "wait" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    match expect_process_optional_timeout(&bound[0].value, "wait(timeout=...)") {
                        Ok(timeout) => timeout,
                        Err(error) => {
                            return Ok(process_supervisor_wait_event(
                                process_supervisor_event_failed(
                                    "<supervisor>".to_string(),
                                    error,
                                    IntegerValue::from_signed(0),
                                ),
                            ))
                        }
                    };
                Ok(match supervisor.wait(timeout, Some(&self.cancellation)) {
                    ProcessSupervisorWaitStatus::Event(event) => {
                        process_supervisor_wait_event(event)
                    }
                    ProcessSupervisorWaitStatus::TimedOut => process_supervisor_wait_timed_out(),
                    ProcessSupervisorWaitStatus::Cancelled => process_supervisor_wait_cancelled(),
                })
            }
            "wait_or_none" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = match expect_process_optional_timeout(
                    &bound[0].value,
                    "wait_or_none(timeout=...)",
                ) {
                    Ok(timeout) => timeout,
                    Err(error) => return Ok(result_err(error)),
                };
                match supervisor.wait_or_none(timeout, Some(&self.cancellation)) {
                    Ok(Some(event)) => Ok(result_ok(optional_present(
                        Type::named("process.SupervisorEvent"),
                        event,
                    ))),
                    Ok(None) => Ok(result_ok(optional_absent(Type::named(
                        "process.SupervisorEvent",
                    )))),
                    Err(error) => Ok(result_err(error)),
                }
            }
            "stop" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match supervisor.stop() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(error)),
                }
            }
            "is_empty" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(Value::Bool(supervisor.is_empty()))
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                supervisor.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR process supervisor method `{}`",
                field
            ))),
        }
    }

    fn evaluate_tcp_listener_method(
        &mut self,
        listener: TcpListenerValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "accept" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(
                    bound.first().map(|argument| &argument.value),
                    "accept(timeout=...)"
                );
                match listener.accept(timeout, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::TcpStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match listener.local_addr() {
                    Ok(address) => Ok(result_ok(Value::String(address.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                listener.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR tcp listener method `{}`",
                field
            ))),
        }
    }

    fn evaluate_tcp_stream_method(
        &mut self,
        stream: TcpStreamValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "read_all" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(
                    bound.first().map(|argument| &argument.value),
                    "read_all(timeout=...)"
                );
                match stream.read_all(timeout, Some(&self.cancellation)) {
                    Ok(text) => Ok(result_ok(Value::String(text.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_line" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(
                    bound.first().map(|argument| &argument.value),
                    "read_line(timeout=...)"
                );
                match stream.read_line(timeout, Some(&self.cancellation)) {
                    Ok(Some(line)) => Ok(result_ok(optional_str_value(Some(line)))),
                    Ok(None) => Ok(result_ok(optional_str_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_bytes" => {
                let bound =
                    bind_builtin_args(&["max_bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let max_bytes =
                    usize::try_from(expect_i32_value(&bound[0].value, "read_bytes(...)")?)
                        .map_err(|_| {
                            Diagnostic::new("`read_bytes(...)` requires a non-negative max_bytes")
                        })?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "read_bytes(timeout=...)");
                match stream.read_bytes(max_bytes, timeout, Some(&self.cancellation)) {
                    Ok(Some(bytes)) => Ok(result_ok(optional_bytes_value(Some(bytes_vec_value(
                        bytes,
                    ))))),
                    Ok(None) => Ok(result_ok(optional_bytes_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_exact" => {
                let bound =
                    bind_builtin_args(&["count", "timeout"], evaluate_named_args(args, env)?)?;
                let count = usize::try_from(expect_i32_value(&bound[0].value, "read_exact(...)")?)
                    .map_err(|_| {
                        Diagnostic::new("`read_exact(...)` requires a non-negative count")
                    })?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "read_exact(timeout=...)");
                match stream.read_exact(count, timeout, Some(&self.cancellation)) {
                    Ok(bytes) => Ok(result_ok(bytes_vec_value(bytes))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "write_all" => {
                let bound =
                    bind_builtin_args(&["text", "timeout"], evaluate_named_args(args, env)?)?;
                match &bound[0].value {
                    Value::String(text) => {
                        let timeout =
                            io_timeout_or_return!(Some(&bound[1].value), "write_all(timeout=...)");
                        match stream.write_all(text, timeout, Some(&self.cancellation)) {
                            Ok(()) => Ok(result_ok(Value::Unit)),
                            Err(error) => Ok(result_err(io_error(error))),
                        }
                    }
                    other => Err(Diagnostic::new(format!(
                        "`write_all(...)` expects `str`, found `{}`",
                        other.render()
                    ))),
                }
            }
            "write_bytes" => {
                let bound =
                    bind_builtin_args(&["bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let bytes = expect_bytes_value(&bound[0].value, "write_bytes(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "write_bytes(timeout=...)");
                match stream.write_bytes(&bytes, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "flush" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.flush() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.local_addr() {
                    Ok(address) => Ok(result_ok(Value::String(address.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "peer_addr" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.peer_addr() {
                    Ok(address) => Ok(result_ok(Value::String(address.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "shutdown_read" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.shutdown_read() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "set_nodelay" => {
                let bound = bind_builtin_args(&["enabled"], evaluate_named_args(args, env)?)?;
                let enabled = expect_bool_value(&bound[0].value, "set_nodelay(...)")?;
                match stream.set_nodelay(enabled) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "shutdown_write" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.shutdown_write() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "shutdown_both" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match stream.shutdown_both() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                stream.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR tcp stream method `{}`",
                field
            ))),
        }
    }

    fn evaluate_udp_socket_method(
        &mut self,
        socket: UdpSocketValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "send_text" => {
                let bound = bind_builtin_args(
                    &["address", "text", "timeout"],
                    evaluate_named_args(args, env)?,
                )?;
                let address = expect_string_value(&bound[0].value, "send_text(...)")?;
                let text = expect_string_value(&bound[1].value, "send_text(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[2].value), "send_text(timeout=...)");
                match socket.send_to_text(&address, &text, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "send_bytes" => {
                let bound = bind_builtin_args(
                    &["address", "bytes", "timeout"],
                    evaluate_named_args(args, env)?,
                )?;
                let address = expect_string_value(&bound[0].value, "send_bytes(...)")?;
                let bytes = expect_bytes_value(&bound[1].value, "send_bytes(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[2].value), "send_bytes(timeout=...)");
                match socket.send_to_bytes(&address, &bytes, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "recv" => {
                let bound =
                    bind_builtin_args(&["max_bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let max_bytes = usize::try_from(expect_i32_value(&bound[0].value, "recv(...)")?)
                    .map_err(|_| {
                        Diagnostic::new("`recv(...)` requires a non-negative max_bytes")
                    })?;
                let timeout = io_timeout_or_return!(Some(&bound[1].value), "recv(timeout=...)");
                match socket.recv(max_bytes, timeout, Some(&self.cancellation)) {
                    Ok(Some(bytes)) => Ok(result_ok(optional_bytes_value(Some(bytes_vec_value(
                        bytes,
                    ))))),
                    Ok(None) => Ok(result_ok(optional_bytes_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "recv_from" => {
                let bound =
                    bind_builtin_args(&["max_bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let max_bytes =
                    usize::try_from(expect_i32_value(&bound[0].value, "recv_from(...)")?).map_err(
                        |_| Diagnostic::new("`recv_from(...)` requires a non-negative max_bytes"),
                    )?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "recv_from(timeout=...)");
                match socket.recv_from(max_bytes, timeout, Some(&self.cancellation)) {
                    Ok(Some(datagram)) => Ok(result_ok(optional_present(
                        Type::named("net.UdpDatagram"),
                        Value::UdpDatagram(datagram),
                    ))),
                    Ok(None) => Ok(result_ok(optional_absent(Type::named("net.UdpDatagram")))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => match socket.local_addr() {
                Ok(address) => Ok(result_ok(Value::String(address.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            "peer_addr" => match socket.peer_addr() {
                Ok(address) => Ok(result_ok(Value::String(address.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            "close" => {
                socket.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR udp socket method `{}`",
                field
            ))),
        }
    }

    fn evaluate_udp_datagram_method(
        &mut self,
        datagram: UdpDatagramValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
        match field {
            "address" => Ok(Value::String(datagram.address().into())),
            "bytes" => Ok(bytes_vec_value(datagram.bytes())),
            "text" => match datagram.text() {
                Ok(text) => Ok(result_ok(Value::String(text.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR udp datagram method `{}`",
                field
            ))),
        }
    }

    fn evaluate_http_listener_method(
        &mut self,
        listener: HttpListenerValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "accept" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(Some(&bound[0].value), "accept(timeout=...)");
                match listener.accept(timeout, Some(&self.cancellation)) {
                    Ok(exchange) => Ok(result_ok(Value::HttpExchange(exchange))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => match listener.local_addr() {
                Ok(address) => Ok(result_ok(Value::String(address.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            "close" => {
                listener.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR http listener method `{}`",
                field
            ))),
        }
    }

    fn evaluate_http_exchange_method(
        &mut self,
        exchange: HttpExchangeValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "method" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(Value::String(exchange.method().into()))
            }
            "path" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(Value::String(exchange.path().into()))
            }
            "headers" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(headers_map_value(exchange.header_map()))
            }
            "body_text" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match exchange.body_text() {
                    Ok(text) => Ok(result_ok(Value::String(text.into()))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "body_bytes" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(bytes_vec_value(exchange.body_bytes()))
            }
            "header_items" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                Ok(exchange.header_items_value())
            }
            "start_response" => {
                let bound =
                    bind_builtin_args(&["status", "headers"], evaluate_named_args(args, env)?)?;
                let status = expect_i32_value(&bound[0].value, "start_response(...)")?;
                let headers = &bound[1].value;
                match exchange.start_response_value(status, headers) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "write_chunk" => {
                let bound = bind_builtin_args(&["bytes"], evaluate_named_args(args, env)?)?;
                let bytes = expect_bytes_value(&bound[0].value, "write_chunk(...)")?;
                match exchange.write_chunk(&bytes) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "finish_response" => {
                bind_builtin_args(&[], evaluate_named_args(args, env)?)?;
                match exchange.finish_response() {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "respond_text" => {
                let bound = bind_builtin_args(
                    &["status", "text", "headers"],
                    evaluate_named_args(args, env)?,
                )?;
                let mut bound = bound.into_iter();
                let status_arg = bound.next().expect("HTTP status argument should exist");
                let status = expect_i32_value(&status_arg.value, "respond_text(...)")?;
                let text = expect_owned_string_value(
                    bound.next().expect("HTTP text argument should exist").value,
                    "respond_text(...)",
                )?;
                let headers = expect_owned_headers_map(
                    bound
                        .next()
                        .expect("HTTP headers argument should exist")
                        .value,
                    "respond_text(...)",
                )?;
                match exchange.respond_text(status, &text, headers) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "respond_bytes" => {
                let bound = bind_builtin_args(
                    &["status", "bytes", "headers"],
                    evaluate_named_args(args, env)?,
                )?;
                let mut bound = bound.into_iter();
                let status_arg = bound.next().expect("HTTP status argument should exist");
                let status = expect_i32_value(&status_arg.value, "respond_bytes(...)")?;
                let bytes = expect_owned_bytes_value(
                    bound
                        .next()
                        .expect("HTTP bytes argument should exist")
                        .value,
                    "respond_bytes(...)",
                )?;
                let headers = expect_owned_headers_map(
                    bound
                        .next()
                        .expect("HTTP headers argument should exist")
                        .value,
                    "respond_bytes(...)",
                )?;
                match exchange.respond_bytes(status, &bytes, headers) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR http exchange method `{}`",
                field
            ))),
        }
    }

    fn evaluate_websocket_listener_method(
        &mut self,
        listener: WebSocketListenerValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "accept" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(Some(&bound[0].value), "accept(timeout=...)");
                match listener.accept(timeout) {
                    Ok(socket) => Ok(result_ok(Value::WebSocket(socket))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => match listener.local_addr() {
                Ok(address) => Ok(result_ok(Value::String(address.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR websocket listener method `{}`",
                field
            ))),
        }
    }

    fn evaluate_websocket_method(
        &mut self,
        socket: WebSocketValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "send_text" => {
                let bound =
                    bind_builtin_args(&["text", "timeout"], evaluate_named_args(args, env)?)?;
                let text = expect_string_value(&bound[0].value, "send_text(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "send_text(timeout=...)");
                match socket.send_text(&text, timeout) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "send_bytes" => {
                let bound =
                    bind_builtin_args(&["bytes", "timeout"], evaluate_named_args(args, env)?)?;
                let bytes = expect_bytes_value(&bound[0].value, "send_bytes(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "send_bytes(timeout=...)");
                match socket.send_bytes(&bytes, timeout) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "recv_text" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[0].value), "recv_text(timeout=...)");
                match socket.recv_text(timeout) {
                    Ok(Some(text)) => Ok(result_ok(optional_str_value(Some(text)))),
                    Ok(None) => Ok(result_ok(optional_str_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "recv_bytes" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[0].value), "recv_bytes(timeout=...)");
                match socket.recv_bytes(timeout) {
                    Ok(Some(bytes)) => Ok(result_ok(optional_bytes_value(Some(bytes_vec_value(
                        bytes,
                    ))))),
                    Ok(None) => Ok(result_ok(optional_bytes_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                let _ = socket.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR websocket method `{}`",
                field
            ))),
        }
    }

    fn evaluate_unix_listener_method(
        &mut self,
        listener: UnixListenerValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "accept" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(Some(&bound[0].value), "accept(timeout=...)");
                match listener.accept(timeout, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::UnixStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                listener.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR unix listener method `{}`",
                field
            ))),
        }
    }

    fn evaluate_unix_stream_method(
        &mut self,
        stream: UnixStreamValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "read_line" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[0].value), "read_line(timeout=...)");
                match stream.read_line(timeout, Some(&self.cancellation)) {
                    Ok(Some(text)) => Ok(result_ok(optional_str_value(Some(text)))),
                    Ok(None) => Ok(result_ok(optional_str_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_exact" => {
                let bound =
                    bind_builtin_args(&["count", "timeout"], evaluate_named_args(args, env)?)?;
                let count = usize::try_from(expect_i32_value(&bound[0].value, "read_exact(...)")?)
                    .map_err(|_| {
                        Diagnostic::new("`read_exact(...)` requires a non-negative count")
                    })?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "read_exact(timeout=...)");
                match stream.read_exact(count, timeout, Some(&self.cancellation)) {
                    Ok(bytes) => Ok(result_ok(bytes_vec_value(bytes))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "write_all" => {
                let bound =
                    bind_builtin_args(&["text", "timeout"], evaluate_named_args(args, env)?)?;
                let text = expect_string_value(&bound[0].value, "write_all(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "write_all(timeout=...)");
                match stream.write_all(&text, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                stream.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR unix stream method `{}`",
                field
            ))),
        }
    }

    fn evaluate_tls_listener_method(
        &mut self,
        listener: TlsListenerValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "accept" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout = io_timeout_or_return!(Some(&bound[0].value), "accept(timeout=...)");
                match listener.accept(timeout, Some(&self.cancellation)) {
                    Ok(stream) => Ok(result_ok(Value::TlsStream(stream))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "local_addr" => match listener.local_addr() {
                Ok(address) => Ok(result_ok(Value::String(address.into()))),
                Err(error) => Ok(result_err(io_error(error))),
            },
            "close" => {
                listener.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR tls listener method `{}`",
                field
            ))),
        }
    }

    fn evaluate_tls_stream_method(
        &mut self,
        stream: TlsStreamValue,
        field: &str,
        args: &[MirArg],
        env: &mut Env,
    ) -> Result<Value> {
        match field {
            "read_line" => {
                let bound = bind_builtin_args(&["timeout"], evaluate_named_args(args, env)?)?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[0].value), "read_line(timeout=...)");
                match stream.read_line(timeout, Some(&self.cancellation)) {
                    Ok(Some(text)) => Ok(result_ok(optional_str_value(Some(text)))),
                    Ok(None) => Ok(result_ok(optional_str_value(None))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "read_exact" => {
                let bound =
                    bind_builtin_args(&["count", "timeout"], evaluate_named_args(args, env)?)?;
                let count = usize::try_from(expect_i32_value(&bound[0].value, "read_exact(...)")?)
                    .map_err(|_| {
                        Diagnostic::new("`read_exact(...)` requires a non-negative count")
                    })?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "read_exact(timeout=...)");
                match stream.read_exact(count, timeout, Some(&self.cancellation)) {
                    Ok(bytes) => Ok(result_ok(bytes_vec_value(bytes))),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "write_all" => {
                let bound =
                    bind_builtin_args(&["text", "timeout"], evaluate_named_args(args, env)?)?;
                let text = expect_string_value(&bound[0].value, "write_all(...)")?;
                let timeout =
                    io_timeout_or_return!(Some(&bound[1].value), "write_all(timeout=...)");
                match stream.write_all(&text, timeout, Some(&self.cancellation)) {
                    Ok(()) => Ok(result_ok(Value::Unit)),
                    Err(error) => Ok(result_err(io_error(error))),
                }
            }
            "close" => {
                stream.close();
                Ok(Value::Unit)
            }
            _ => Err(Diagnostic::new(format!(
                "unsupported MIR tls stream method `{}`",
                field
            ))),
        }
    }

    fn expect_task_list(&self, value: &Value, label: &str) -> Result<Vec<TaskValue>> {
        let Value::Vec(tasks) = value else {
            return Err(Diagnostic::new(format!(
                "`{label}` expects `list[Task[T]]`, found `{}`",
                value.render()
            )));
        };
        let mut resolved = Vec::with_capacity(tasks.elements.len());
        for task in &tasks.elements {
            let Value::Task(task) = &*task else {
                return Err(Diagnostic::new(format!(
                    "`{label}` expects `list[Task[T]]`, found `{}`",
                    value.render()
                )));
            };
            resolved.push(task.clone());
        }
        Ok(resolved)
    }

    fn join_task(&mut self, task: TaskValue, timeout: Option<StdDuration>) -> Result<Value> {
        task.claim_result_observation()?;
        let outcome = task
            .wait_result_with_cancellation_observed(timeout, Some(&self.cancellation))
            .map_err(timer_error_to_diagnostic)?;
        Ok(match outcome {
            TaskWaitStatus::Ready(result) => match result {
                Ok(value) => task_result_ready(value),
                Err(error) => task_result_error(error.message),
            },
            TaskWaitStatus::TimedOut => task_result_timed_out(),
            TaskWaitStatus::Cancelled => task_result_cancelled(),
        })
    }

    fn wait_any(&mut self, tasks: Vec<TaskValue>, timeout: Option<StdDuration>) -> Result<Value> {
        claim_task_result_observations(&tasks)?;
        if tasks.is_empty() {
            return if poll_cancellation(&self.cancellation) {
                Ok(wait_any_cancelled())
            } else {
                Ok(wait_any_timed_out())
            };
        }
        let deadline = runtime_deadline_after_timeout(timeout)?;
        loop {
            for (index, task) in tasks.iter().enumerate() {
                if let Some(result) = task.completed_result_observed() {
                    // Rust allocations cannot contain more than isize::MAX elements, so
                    // every real list index is representable as Aura's int64.
                    let index = i64::try_from(index).expect("task-list index must fit int64");
                    return match result {
                        crate::runtime_value::TaskExecutionResult::Ready(result) => match result {
                            Ok(value) => Ok(wait_any_ready(index, value)),
                            Err(error) => Ok(wait_any_error(index, error.message)),
                        },
                        crate::runtime_value::TaskExecutionResult::Cancelled => {
                            Ok(wait_any_cancelled())
                        }
                    };
                }
            }

            match wait_for_runtime_scheduler(
                Vec::new(),
                false,
                Vec::new(),
                tasks.clone(),
                deadline,
                Some(&self.cancellation),
            ) {
                RuntimeSchedulerWakeReason::Ready => {}
                RuntimeSchedulerWakeReason::TimedOut => return Ok(wait_any_timed_out()),
                RuntimeSchedulerWakeReason::Cancelled => return Ok(wait_any_cancelled()),
            }
        }
    }

    fn wait_all(&mut self, tasks: Vec<TaskValue>, timeout: Option<StdDuration>) -> Result<Value> {
        claim_task_result_observations(&tasks)?;
        let deadline = runtime_deadline_after_timeout(timeout)?;
        let mut results = Vec::with_capacity(tasks.len());
        for (index, task) in tasks.into_iter().enumerate() {
            let remaining = deadline.and_then(|deadline| {
                deadline
                    .checked_duration_since(Instant::now())
                    .or(Some(StdDuration::from_millis(0)))
            });
            let outcome = task
                .wait_result_with_cancellation_observed(remaining, Some(&self.cancellation))
                .map_err(timer_error_to_diagnostic)?;
            match outcome {
                TaskWaitStatus::Ready(result) => match result {
                    Ok(value) => results.push(value),
                    Err(error) => {
                        // Rust allocations cannot contain more than isize::MAX elements, so
                        // every real list index is representable as Aura's int64.
                        let index = i64::try_from(index).expect("task-list index must fit int64");
                        return Ok(wait_all_error(index, error.message));
                    }
                },
                TaskWaitStatus::TimedOut => return Ok(wait_all_timed_out()),
                TaskWaitStatus::Cancelled => return Ok(wait_all_cancelled()),
            }
        }
        Ok(wait_all_ready(results))
    }

    fn close_task_group(
        &mut self,
        group: TaskGroupValue,
        cancel_before_cleanup: bool,
    ) -> Result<()> {
        let tasks = group.drain_tasks();
        let mut cancel_group = cancel_before_cleanup;
        if !cancel_group && task_group_cleanup_should_cancel(&tasks, &self.cancellation) {
            cancel_group = true;
        }
        if cancel_group {
            group.cancel();
        }
        for task in tasks {
            let outcome = task
                .wait_result_with_cancellation(None, Some(&self.cancellation))
                .map_err(timer_error_to_diagnostic)?;
            match outcome {
                TaskWaitStatus::Ready(_result) => {
                    if let Some(error) = task.unobserved_error() {
                        return Err(error);
                    }
                }
                TaskWaitStatus::TimedOut | TaskWaitStatus::Cancelled => {}
            }
        }
        Ok(())
    }

    fn evaluate_operand(&self, operand: &Operand, env: &Env) -> Result<Value> {
        match operand {
            Operand::Place(place) => env.read_place(place),
            Operand::MovePlace(place) => Err(Diagnostic::new(format!(
                "consuming MIR operand `{place}` reached a non-consuming context"
            ))),
            Operand::Function { name, signature } => Ok(mir_function_value(name, signature)),
            Operand::Int(value) => Ok(Value::Int(IntegerValue::from_literal(*value))),
            Operand::Duration(value) => Ok(Value::Duration(*value)),
            Operand::Float(value) => Ok(Value::Float(*value)),
            Operand::Bool(value) => Ok(Value::Bool(*value)),
            Operand::String(value) => Ok(Value::String(value.clone().into())),
            Operand::Unit => Ok(Value::Unit),
            Operand::Default(default) => arg_default_value(*default),
        }
    }

    fn evaluate_owned_operand(&self, operand: &Operand, env: &mut Env) -> Result<Value> {
        match operand {
            Operand::MovePlace(place) => env.take_place(place),
            _ => self.evaluate_operand(operand, env),
        }
    }

    fn eval_array_binary(
        &self,
        op: crate::ast::BinaryOp,
        left: &Value,
        right: &Value,
        span: Option<crate::diag::Span>,
    ) -> Result<Value> {
        use crate::ast::BinaryOp;

        let operation = match op {
            BinaryOp::Add => ArrayBinaryOp::Add,
            BinaryOp::Sub => ArrayBinaryOp::Sub,
            BinaryOp::Mul => ArrayBinaryOp::Mul,
            _ => {
                debug_assert_eq!(op, BinaryOp::Div);
                ArrayBinaryOp::Div
            }
        };
        let result = if let Value::Array(left_array) = left {
            if let Value::Array(right_array) = right {
                left_array.binary(right_array, operation, IntegerArithmeticMode::Checked)
            } else {
                left_array.scalar_binary(right, false, operation, IntegerArithmeticMode::Checked)
            }
        } else {
            checked_mir_array_ref(right).scalar_binary(
                left,
                true,
                operation,
                IntegerArithmeticMode::Checked,
            )
        };
        result
            .map(Value::Array)
            .map_err(|error| with_optional_diagnostic_span(error, span))
    }

    fn eval_binary(
        &self,
        op: crate::ast::BinaryOp,
        left: Value,
        right: Value,
        span: Option<crate::diag::Span>,
    ) -> Result<Value> {
        use crate::ast::BinaryOp;

        let arithmetic_error = |message: &'static str| match span {
            Some(span) => Diagnostic::at(span, message),
            None => Diagnostic::new(message),
        };

        match op {
            BinaryOp::And => match (left, right) {
                (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left && right)),
                _ => Err(Diagnostic::new(
                    "MIR logical operands must both have type `bool`",
                )),
            },
            BinaryOp::Or => match (left, right) {
                (Value::Bool(left), Value::Bool(right)) => Ok(Value::Bool(left || right)),
                _ => Err(Diagnostic::new(
                    "MIR logical operands must both have type `bool`",
                )),
            },
            BinaryOp::Eq => Ok(Value::Bool(left == right)),
            BinaryOp::NotEq => Ok(Value::Bool(left != right)),
            BinaryOp::Add => match (left, right) {
                (Value::Int(left), Value::Int(right)) => match left.checked_add(right) {
                    Some(value) => Ok(Value::Int(value)),
                    None => Err(match span {
                        Some(span) => Diagnostic::at(span, "integer overflow"),
                        None => Diagnostic::new("integer overflow"),
                    }),
                },
                (Value::Float(left), Value::Float(right)) => Ok(Value::Float(left + right)),
                (Value::String(left), Value::String(right)) => {
                    Ok(Value::String(concat_text_checked(left, &right)?))
                }
                (Value::Duration(left), Value::Duration(right)) => left
                    .checked_add(right)
                    .map(Value::Duration)
                    .ok_or_else(|| arithmetic_error("duration overflow")),
                _ => Err(Diagnostic::new(
                    "MIR binary add requires matching supported operand types",
                )),
            },
            BinaryOp::Sub => match (left, right) {
                (Value::Int(left), Value::Int(right)) => match left.checked_sub(right) {
                    Some(value) => Ok(Value::Int(value)),
                    None => Err(match span {
                        Some(span) => Diagnostic::at(span, "integer overflow"),
                        None => Diagnostic::new("integer overflow"),
                    }),
                },
                (Value::Float(left), Value::Float(right)) => Ok(Value::Float(left - right)),
                (Value::Duration(left), Value::Duration(right)) => left
                    .checked_sub(right)
                    .map(Value::Duration)
                    .ok_or_else(|| arithmetic_error("duration overflow")),
                _ => Err(Diagnostic::new(
                    "MIR binary subtraction requires matching numeric operands",
                )),
            },
            BinaryOp::Mul => match (left, right) {
                (Value::Int(left), Value::Int(right)) => match left.checked_mul(right) {
                    Some(value) => Ok(Value::Int(value)),
                    None => Err(match span {
                        Some(span) => Diagnostic::at(span, "integer overflow"),
                        None => Diagnostic::new("integer overflow"),
                    }),
                },
                (Value::Float(left), Value::Float(right)) => Ok(Value::Float(left * right)),
                (Value::Duration(duration), Value::Int(multiplier))
                | (Value::Int(multiplier), Value::Duration(duration)) => {
                    let Some(multiplier) = duration_int64_scalar(multiplier) else {
                        return Err(arithmetic_error(
                            "Duration multiplication requires an int64 scalar",
                        ));
                    };
                    duration
                        .checked_mul(multiplier)
                        .map(Value::Duration)
                        .ok_or_else(|| arithmetic_error("duration overflow"))
                }
                _ => Err(Diagnostic::new(
                    "MIR binary multiplication requires matching numeric operands",
                )),
            },
            BinaryOp::Div => match (left, right) {
                (Value::Int(_left), Value::Int(right)) if right.is_zero() => Err(match span {
                    Some(span) => Diagnostic::at(span, "division by zero"),
                    None => Diagnostic::new("division by zero"),
                }),
                (Value::Int(left), Value::Int(right)) => Ok(Value::Int(
                    left.checked_div(right)
                        .expect("non-zero integer division is total"),
                )),
                (Value::Float(left), Value::Float(right)) => Ok(Value::Float(left / right)),
                _ => Err(Diagnostic::new(
                    "MIR binary division requires matching numeric operands",
                )),
            },
            BinaryOp::FloorDiv => match (left, right) {
                (Value::Int(_), Value::Int(right)) if right.is_zero() => Err(match span {
                    Some(span) => Diagnostic::at(span, "division by zero"),
                    None => Diagnostic::new("division by zero"),
                }),
                (Value::Int(left), Value::Int(right)) => Ok(Value::Int(
                    left.checked_floor_div(right)
                        .expect("non-zero matching integer floor division is total"),
                )),
                (Value::Float(left), Value::Float(right)) => {
                    Ok(Value::Float(float_floor_divmod(left, right).0))
                }
                (Value::Duration(_), Value::Int(divisor)) if divisor.is_zero() => {
                    Err(arithmetic_error("division by zero"))
                }
                (Value::Duration(duration), Value::Int(divisor)) => {
                    let Some(divisor) = duration_int64_scalar(divisor) else {
                        return Err(arithmetic_error(
                            "Duration floor division requires an int64 divisor",
                        ));
                    };
                    checked_duration_floor_div(duration, divisor)
                        .map(Value::Duration)
                        .ok_or_else(|| arithmetic_error("duration overflow"))
                }
                _ => Err(Diagnostic::new(MIR_FLOOR_DIVISION_OPERANDS_ERROR)),
            },
            BinaryOp::Mod => match (left, right) {
                (Value::Int(_left), Value::Int(right)) if right.is_zero() => Err(match span {
                    Some(span) => Diagnostic::at(span, "division by zero"),
                    None => Diagnostic::new("division by zero"),
                }),
                (Value::Int(left), Value::Int(right)) => Ok(Value::Int(
                    left.checked_floor_rem(right)
                        .expect("non-zero integer remainder is total"),
                )),
                (Value::Float(left), Value::Float(right)) => {
                    Ok(Value::Float(float_floor_divmod(left, right).1))
                }
                _ => Err(Diagnostic::new(
                    "MIR binary remainder requires matching numeric operands",
                )),
            },
            BinaryOp::Pow => match (left, right) {
                (Value::Int(left), Value::Int(right)) => left
                    .checked_pow(right)
                    .map(Value::Int)
                    .map_err(|error| integer_power_diagnostic(error, span)),
                (Value::Float(left), Value::Float(right)) => {
                    match float_power(left, right, FloatPowerWidth::Float64) {
                        Ok(value) => Ok(Value::Float(value)),
                        Err(error) => Err(with_optional_diagnostic_span(error, span)),
                    }
                }
                _ => Err(Diagnostic::coded(
                    "AU2003",
                    "MIR power requires matching numeric operands",
                )),
            },
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor => match (left, right) {
                (Value::Int(left), Value::Int(right)) => {
                    let result = match op {
                        BinaryOp::BitAnd => left.checked_bitand(right),
                        BinaryOp::BitOr => left.checked_bitor(right),
                        BinaryOp::BitXor => left.checked_bitxor(right),
                        _ => unreachable!(),
                    };
                    let Some(result) = result else {
                        return Err(Diagnostic::coded(
                            "AU2002",
                            "bitwise integer operand types must match",
                        ));
                    };
                    Ok(Value::Int(result))
                }
                _ => Err(Diagnostic::coded(
                    "AU2003",
                    "bitwise operators require matching integer operands",
                )),
            },
            BinaryOp::Shl | BinaryOp::Shr => match (left, right) {
                (Value::Int(left), Value::Int(right)) => {
                    let result = if op == BinaryOp::Shl {
                        left.checked_shl(right)
                    } else {
                        left.checked_shr(right)
                    };
                    result
                        .map(Value::Int)
                        .map_err(|error| integer_shift_diagnostic(error, span))
                }
                _ => Err(Diagnostic::coded(
                    "AU2003",
                    "shift operators require matching integer operands",
                )),
            },
            BinaryOp::Less => eval_ordering(BinaryOp::Less, left, right),
            BinaryOp::LessEq => eval_ordering(BinaryOp::LessEq, left, right),
            BinaryOp::Greater => eval_ordering(BinaryOp::Greater, left, right),
            BinaryOp::GreaterEq => eval_ordering(BinaryOp::GreaterEq, left, right),
        }
    }
}

fn integer_power_diagnostic(error: IntegerPowerError, span: Option<Span>) -> Diagnostic {
    let (code, message) = match error {
        IntegerPowerError::MismatchedKinds => {
            ("AU2002", "integer power operand types must match")
        }
        IntegerPowerError::NegativeExponent => (
            "AU4001",
            "runtime negative integer exponent; use explicit floating operands for fractional power",
        ),
        IntegerPowerError::Overflow => ("AU4002", "integer power overflow"),
    };
    match span {
        Some(span) => Diagnostic::coded_at(code, span, message),
        None => Diagnostic::coded(code, message),
    }
}

fn integer_shift_diagnostic(error: IntegerShiftError, span: Option<Span>) -> Diagnostic {
    let (code, message) = match error {
        IntegerShiftError::MismatchedKinds => {
            ("AU2002", "shift operand types must match".to_string())
        }
        IntegerShiftError::InvalidCount { count, width } => (
            "AU4002",
            format!("integer shift count `{count}` is outside the required range `0..{width}`"),
        ),
        IntegerShiftError::Overflow => ("AU4002", "integer left shift overflow".to_string()),
    };
    match span {
        Some(span) => Diagnostic::coded_at(code, span, message),
        None => Diagnostic::coded(code, message),
    }
}

fn with_optional_diagnostic_span(mut diagnostic: Diagnostic, span: Option<Span>) -> Diagnostic {
    if diagnostic.span.is_none() {
        diagnostic.span = span;
    }
    diagnostic
}

fn runtime_deadline_after_timeout(timeout: Option<StdDuration>) -> Result<Option<Instant>> {
    match timeout {
        Some(timeout) => crate::runtime_value::host_deadline_after(Instant::now(), timeout)
            .map(Some)
            .ok_or_else(|| {
                Diagnostic::coded("AU4001", "timeout overflows the MIR runtime deadline range")
            }),
        None => Ok(None),
    }
}

enum BlockOutcome {
    Return(Value),
    Goto(String),
}

fn ffi_type_for_extern_param(param: &MirExternParam) -> Result<FfiType> {
    if matches!(param.ty, Type::Function { .. }) {
        return Ok(FfiType::Callback);
    }
    if let Some(layout) = &param.c_struct {
        // A `ptr[Name]` parameter points to the first struct of a run.
        return Ok(match (param.passing, param.pointer) {
            (MirReceiverKind::BorrowMut, _) | (_, true) => {
                FfiType::StructPointer(layout.interned())
            }
            _ => FfiType::Struct(layout.interned()),
        });
    }
    if param.pointer {
        let scalar = pointer_element(&param.ty)?.1;
        return Ok(match param.passing {
            MirReceiverKind::BorrowMut => FfiType::PointerMut(scalar),
            _ => FfiType::Pointer(scalar),
        });
    }
    let by_value = ffi_type_for_extern_result(&param.ty, param.c_string)?;
    if param.passing != MirReceiverKind::BorrowMut {
        return Ok(by_value);
    }
    // A `mut` parameter passes a pointer the function reads and writes.
    match by_value {
        FfiType::BytesView => Ok(FfiType::BytesViewMut),
        FfiType::NullableOpaqueHandle => Ok(FfiType::OpaqueHandleOut),
        other => crate::ffi::FfiScalar::of(other)
            .map(FfiType::Out)
            .ok_or_else(|| {
                Diagnostic::coded(
                    "AU4005",
                    format!(
                        "mutable FFI parameter type `{}` reached MIR execution",
                        param.ty
                    ),
                )
            }),
    }
}

/// The boundary type of a result of source type `ty`, which is also the
/// by-value boundary type of a parameter. `c_string` marks a `str` or
/// `str | None` that crosses as NUL-terminated text.
fn ffi_type_for_extern_result(ty: &Type, c_string: bool) -> Result<FfiType> {
    if ty.as_raw_pointer().is_some() {
        return Ok(FfiType::U64);
    }
    if c_string {
        return Ok(match ty {
            Type::Union(_) => FfiType::NullableCString,
            _ => FfiType::CString,
        });
    }
    let ffi_type = match ty {
        Type::Unit => FfiType::Unit,
        Type::Named(name, args) if args.is_empty() => match name.as_str() {
            "bool" => FfiType::Bool,
            "int8" => FfiType::I8,
            "int16" => FfiType::I16,
            "int32" => FfiType::I32,
            "int" | "int64" => FfiType::I64,
            "uint8" => FfiType::U8,
            "uint16" => FfiType::U16,
            "uint32" => FfiType::U32,
            "uint64" => FfiType::U64,
            "float32" => FfiType::F32,
            "float64" => FfiType::F64,
            "str" => FfiType::StringView,
            // Every other argument-less nominal admitted by semantic analysis
            // is a declared extern opaque handle.
            _ => FfiType::OpaqueHandle,
        },
        Type::Named(name, args) if name == "list" && args.as_slice() == [Type::named("uint8")] => {
            FfiType::BytesView
        }
        // Semantic analysis admits exactly `Handle | None` as a union result.
        Type::Union(union)
            if union.members.len() == 2
                && union.members.contains(&Type::Unit)
                && union
                    .members
                    .iter()
                    .any(|member| matches!(member, Type::Named(_, args) if args.is_empty())) =>
        {
            FfiType::NullableOpaqueHandle
        }
        other => {
            return Err(Diagnostic::coded(
                "AU4005",
                format!("unsupported FFI source type `{other}` reached MIR execution"),
            ))
        }
    };
    Ok(ffi_type)
}

fn ffi_value_from_runtime(value: &Value, ty: &Type) -> Result<FfiValue> {
    if ty.as_raw_pointer().is_some() {
        return ffi_value_from_runtime(value, &Type::named("uint64"));
    }
    let mismatch = || {
        Diagnostic::coded(
            "AU4005",
            format!(
                "FFI value for source type `{ty}` has incompatible runtime shape `{}`",
                value.render()
            ),
        )
    };
    match ty {
        Type::Unit => matches!(value, Value::Unit)
            .then_some(FfiValue::Unit)
            .ok_or_else(mismatch),
        Type::Named(name, args) if args.is_empty() => match name.as_str() {
            "bool" => match value {
                Value::Bool(value) => Ok(FfiValue::Bool(*value)),
                _ => Err(mismatch()),
            },
            "int8" => runtime_signed_integer(value)
                .and_then(|value| i8::try_from(value).ok())
                .map(FfiValue::I8)
                .ok_or_else(mismatch),
            "int16" => runtime_signed_integer(value)
                .and_then(|value| i16::try_from(value).ok())
                .map(FfiValue::I16)
                .ok_or_else(mismatch),
            "int32" => runtime_signed_integer(value)
                .and_then(|value| i32::try_from(value).ok())
                .map(FfiValue::I32)
                .ok_or_else(mismatch),
            "int" | "int64" => runtime_signed_integer(value)
                .and_then(|value| i64::try_from(value).ok())
                .map(FfiValue::I64)
                .ok_or_else(mismatch),
            "uint8" => runtime_unsigned_integer(value)
                .and_then(|value| u8::try_from(value).ok())
                .map(FfiValue::U8)
                .ok_or_else(mismatch),
            "uint16" => runtime_unsigned_integer(value)
                .and_then(|value| u16::try_from(value).ok())
                .map(FfiValue::U16)
                .ok_or_else(mismatch),
            "uint32" => runtime_unsigned_integer(value)
                .and_then(|value| u32::try_from(value).ok())
                .map(FfiValue::U32)
                .ok_or_else(mismatch),
            "uint64" => runtime_unsigned_integer(value)
                .and_then(|value| u64::try_from(value).ok())
                .map(FfiValue::U64)
                .ok_or_else(mismatch),
            "float32" => match value {
                Value::Float(value) => Ok(FfiValue::F32(*value as f32)),
                _ => Err(mismatch()),
            },
            "float64" => match value {
                Value::Float(value) => Ok(FfiValue::F64(*value)),
                _ => Err(mismatch()),
            },
            "str" => match value {
                Value::String(value) => Ok(FfiValue::String(value.to_string())),
                _ => Err(mismatch()),
            },
            _ => opaque_handle_from_runtime(value).ok_or_else(mismatch),
        },
        Type::Named(name, args) if name == "list" && args.as_slice() == [Type::named("uint8")] => {
            let Value::Vec(vector) = value else {
                return Err(mismatch());
            };
            let bytes = vector
                .elements
                .iter()
                .map(|element| {
                    runtime_unsigned_integer(&element)
                        .and_then(|value| u8::try_from(value).ok())
                        .ok_or_else(mismatch)
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(FfiValue::Bytes(bytes))
        }
        // `Handle | None` or `cstr | None`: the active member crosses, and
        // `None` crosses as a null pointer.
        Type::Union(_) => match value {
            Value::Union(union) => ffi_nullable_from_runtime(&union.payload),
            bare => ffi_nullable_from_runtime(bare),
        }
        .ok_or_else(mismatch),
        _ => Err(mismatch()),
    }
}

thread_local! {
    /// The interpreter whose foreign call is running on this thread: the
    /// one a callback from C re-enters. `None` outside a foreign call or
    /// while an active callback owns the runtime.
    static CALLBACK_RUNTIME: std::cell::RefCell<Option<MirRuntime>> =
        const { std::cell::RefCell::new(None) };
    /// The failure of a callback that ran during the current foreign
    /// call. It is raised when the foreign function returns.
    static CALLBACK_FAILURE: std::cell::RefCell<Option<Diagnostic>> =
        const { std::cell::RefCell::new(None) };
}

/// Transfers ownership of `MirRuntime` into `CALLBACK_RUNTIME` for the duration
/// of a foreign call and unconditionally restores it on drop.
struct CallbackRuntimeScope<'a> {
    slot: &'a mut MirRuntime,
    previous: Option<MirRuntime>,
}

impl<'a> CallbackRuntimeScope<'a> {
    fn enter(runtime: &'a mut MirRuntime) -> Self {
        let placeholder = MirRuntime::placeholder_from(runtime);
        let owned = std::mem::replace(runtime, placeholder);
        let previous = CALLBACK_RUNTIME.with(|cell| cell.borrow_mut().replace(owned));
        Self {
            slot: runtime,
            previous,
        }
    }
}

impl Drop for CallbackRuntimeScope<'_> {
    fn drop(&mut self) {
        let returned = CALLBACK_RUNTIME.with(|cell| {
            let mut slot = cell.borrow_mut();
            let returned = slot.take();
            *slot = self.previous.take();
            returned
        });
        if let Some(returned) = returned {
            *self.slot = returned;
        }
    }
}

/// Holds exclusive ownership of `MirRuntime` during a single C callback
/// invocation and restores it to `CALLBACK_RUNTIME` on exit or unwind.
struct ActiveCallbackRuntime {
    runtime: Option<MirRuntime>,
}

impl Drop for ActiveCallbackRuntime {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            CALLBACK_RUNTIME.with(|cell| {
                *cell.borrow_mut() = Some(runtime);
            });
        }
    }
}

/// The C signature of a callback parameter of type `ty`, a function type
/// the checker admitted: scalars by value or through `mut`, and a scalar
/// or no result.
pub(crate) fn callback_signature(ty: &Type) -> Option<crate::ffi::CCallback> {
    use crate::ffi::{CCallback, CCallbackParam, FfiScalar};
    let scalar = |ty: &Type| match ty {
        _ if ty.as_raw_pointer().is_some() => Some(FfiScalar::U64),
        Type::Named(name, args) if args.is_empty() => {
            let name = if name == "int" {
                "int64"
            } else {
                name.as_str()
            };
            [
                FfiScalar::Bool,
                FfiScalar::I8,
                FfiScalar::I16,
                FfiScalar::I32,
                FfiScalar::I64,
                FfiScalar::U8,
                FfiScalar::U16,
                FfiScalar::U32,
                FfiScalar::U64,
                FfiScalar::F32,
                FfiScalar::F64,
            ]
            .into_iter()
            .find(|scalar| scalar.ffi_type().to_string() == name)
        }
        _ => None,
    };
    let Type::Function {
        params,
        return_type,
    } = ty
    else {
        return None;
    };
    let params = params
        .iter()
        .map(|param| {
            let pointer = param.passing == crate::ast::ReceiverKind::BorrowMut;
            // `cstr` in a callback type is `str` here: C text the callback
            // gets a copy of.
            if param.ty == Type::named("str") {
                return (!pointer).then_some(CCallbackParam {
                    scalar: FfiScalar::U64,
                    pointer: false,
                    text: true,
                });
            }
            Some(CCallbackParam {
                scalar: scalar(&param.ty)?,
                pointer,
                text: false,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let result = match &**return_type {
        Type::Unit => None,
        other => Some(scalar(other)?),
    };
    Some(CCallback { params, result })
}

/// The address of C code that calls the named function `value` holds, for
/// a callback parameter of type `ty`. One trampoline serves every call
/// that passes the same function with the same signature within `closures`.
fn ffi_callback_from_runtime(
    closures: &Mutex<HashMap<(String, crate::ffi::CCallback), crate::ffi::ScopedCallback>>,
    value: &Value,
    ty: &Type,
) -> Result<FfiValue> {
    let mismatch = || {
        Diagnostic::coded(
            "AU4005",
            format!(
                "FFI callback of type `{ty}` needs a named function, found `{}`",
                value.render()
            ),
        )
    };
    let (Value::Function(function), Some(signature)) = (value, callback_signature(ty)) else {
        return Err(mismatch());
    };
    if function.closure_environment.is_some() {
        return Err(mismatch());
    }
    let name = function.name.clone();
    let mut codes = closures.lock().unwrap_or_else(|poison| poison.into_inner());
    let code = codes
        .entry((name.clone(), signature.clone()))
        .or_insert_with(|| {
            let shape = signature.clone();
            crate::ffi::callback_code_scoped(
                signature,
                Box::new(move |frame| run_callback(&name, &shape, frame)),
            )
        })
        .code();
    Ok(FfiValue::Callback(code))
}

/// Runs the Aura function `name` for one call from C. The frame holds the
/// arguments and takes the results, as `callback_code` describes.
fn run_callback(name: &str, signature: &crate::ffi::CCallback, frame: &mut [u64]) {
    // After one callback fails, C gets zeros until its function returns.
    if CALLBACK_FAILURE.with(|failure| failure.borrow().is_some()) {
        return;
    }
    let Some(runtime) = CALLBACK_RUNTIME.with(|cell| cell.borrow_mut().take()) else {
        return;
    };
    let mut active = ActiveCallbackRuntime {
        runtime: Some(runtime),
    };
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        active
            .runtime
            .as_mut()
            .expect("active callback runtime is present")
            .call_from_c(name, signature, frame)
    }));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(diagnostic)) => CALLBACK_FAILURE.set(Some(diagnostic)),
        Err(_) => CALLBACK_FAILURE.set(Some(Diagnostic::coded(
            "AU4001",
            format!("FFI callback `{name}` panicked during execution"),
        ))),
    }
}

/// The Aura type of a scalar field of a C struct.
fn scalar_field_type(scalar: crate::ffi::FfiScalar) -> Type {
    Type::named(scalar.ffi_type().to_string())
}

/// The instance `value` as the bytes of the C struct `layout`.
fn ffi_struct_from_runtime(value: &Value, layout: &crate::c_layout::CStruct) -> Result<FfiValue> {
    let layout = layout.interned();
    let mut bytes = vec![0_u8; layout.size()];
    write_struct_bytes(value, layout, &mut bytes)?;
    Ok(FfiValue::Struct(layout, bytes))
}

/// The diagnostic for a value that did not cross as a C struct.
fn c_value_diagnostic(symbol: &str, error: aura_runtime::c_values::CValueError) -> Diagnostic {
    use aura_runtime::c_values::CValueError;
    match error {
        CValueError::BadBool(byte) => {
            ffi_runtime_diagnostic(symbol, FfiError::NonCanonicalBoolReturn(byte))
        }
        other => Diagnostic::coded(other.code(), other.to_string()),
    }
}

/// Writes each field of the instance `value` at its offset in `bytes`,
/// which holds the C struct `layout`.
fn write_struct_bytes(
    value: &Value,
    layout: &crate::c_layout::CStruct,
    bytes: &mut [u8],
) -> Result<()> {
    aura_runtime::c_values::pack(value, layout, bytes)
        .map_err(|error| c_value_diagnostic(&layout.name, error))
}

/// The instance the bytes of the C struct `layout` describe, as a foreign
/// function left them.
fn struct_runtime_value(
    layout: &crate::c_layout::CStruct,
    bytes: &[u8],
    symbol: &str,
) -> Result<Value> {
    aura_runtime::c_values::unpack(layout, bytes).map_err(|error| c_value_diagnostic(symbol, error))
}

/// The list `value` as a C array of `layout`, for a `ptr[Name]` parameter.
fn ffi_struct_elements_from_runtime(
    value: &Value,
    layout: &crate::c_layout::CStruct,
) -> Result<FfiValue> {
    let bytes = aura_runtime::c_values::pack_elements(value, layout)
        .map_err(|error| c_value_diagnostic(&layout.name, error))?;
    Ok(FfiValue::Struct(layout.interned(), bytes))
}

/// The element type of `ty`, the `list[T]` of a `ptr[T]` parameter, and the
/// scalar it crosses as.
fn pointer_element(ty: &Type) -> Result<(&Type, crate::ffi::FfiScalar)> {
    let element = match ty {
        Type::Named(_, args) => args.first(),
        _ => None,
    };
    element
        .and_then(|element| {
            let by_value = ffi_type_for_extern_result(element, false).ok()?;
            Some((element, crate::ffi::FfiScalar::of(by_value)?))
        })
        .ok_or_else(|| {
            Diagnostic::coded(
                "AU4005",
                format!("pointer FFI parameter type `{ty}` reached MIR execution"),
            )
        })
}

/// The scalars of the list `value` for a `ptr[T]` parameter of type `ty`.
fn ffi_elements_from_runtime(value: &Value, ty: &Type) -> Result<FfiValue> {
    let (element_type, scalar) = pointer_element(ty)?;
    let mismatch = || {
        Diagnostic::coded(
            "AU4005",
            format!(
                "FFI value for source type `{ty}` has incompatible runtime shape `{}`",
                value.render()
            ),
        )
    };
    // An `Array[T]` parameter passes its elements in row-major order.
    if let Value::Array(array) = value {
        use crate::ffi::FfiScalar;
        use aura_runtime::runtime_value::ArrayStorage;
        let words = match (&*array.elements()?, scalar) {
            (ArrayStorage::Int32(values), FfiScalar::I32) => values
                .iter()
                .map(|value| u64::from(*value as u32))
                .collect(),
            (ArrayStorage::Int64(values), FfiScalar::I64) => {
                values.iter().map(|value| *value as u64).collect()
            }
            (ArrayStorage::Float32(values), FfiScalar::F32) => values
                .iter()
                .map(|value| u64::from(value.to_bits()))
                .collect(),
            (ArrayStorage::Float64(values), FfiScalar::F64) => {
                values.iter().map(|value| value.to_bits()).collect()
            }
            _ => return Err(mismatch()),
        };
        return Ok(FfiValue::Elements(scalar, words));
    }
    let Value::Vec(vector) = value else {
        return Err(mismatch());
    };
    let words = vector
        .elements
        .iter()
        .map(|element| {
            let element = ffi_value_from_runtime(&element, element_type)?;
            scalar.word(&element).ok_or_else(mismatch)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(FfiValue::Elements(scalar, words))
}

/// The Array a `mut Array[T]` argument holds after the call: the shape of
/// `passed` with the elements the function left in `words`.
fn array_elements_runtime_value(
    scalar: crate::ffi::FfiScalar,
    words: &[u64],
    passed: &ArrayValue,
) -> Result<Value> {
    use crate::ffi::FfiScalar;
    use aura_runtime::runtime_value::ArrayStorage;
    let storage = match scalar {
        FfiScalar::I32 => ArrayStorage::Int32(words.iter().map(|word| *word as i32).collect()),
        FfiScalar::I64 => ArrayStorage::Int64(words.iter().map(|word| *word as i64).collect()),
        FfiScalar::F32 => ArrayStorage::Float32(
            words
                .iter()
                .map(|word| f32::from_bits(*word as u32))
                .collect(),
        ),
        FfiScalar::F64 => {
            ArrayStorage::Float64(words.iter().map(|word| f64::from_bits(*word)).collect())
        }
        other => {
            return Err(Diagnostic::coded(
                "AU4005",
                format!("an Array cannot hold FFI scalar `{}`", other.ffi_type()),
            ))
        }
    };
    ArrayValue::new(passed.shape.clone(), storage).map(Value::Array)
}

/// The list a `mut ptr[T]` argument of type `ty` holds after the call.
fn elements_runtime_value(
    scalar: crate::ffi::FfiScalar,
    words: &[u64],
    ty: &Type,
    symbol: &str,
) -> Result<Value> {
    let element_type = pointer_element(ty)?.0.clone();
    let elements = words
        .iter()
        .map(|word| {
            let element = scalar
                .value(*word)
                .map_err(|error| ffi_runtime_diagnostic(symbol, error))?;
            runtime_value_from_ffi(element, &element_type)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Value::Vec(VecValue {
        element_type: aura_runtime::runtime_value::SharedType::from(element_type),
        elements: elements.into_iter().collect(),
        str_view: Default::default(),
    }))
}

fn ffi_nullable_from_runtime(payload: &Value) -> Option<FfiValue> {
    match payload {
        Value::Unit => Some(FfiValue::Unit),
        Value::String(text) => Some(FfiValue::String(text.to_string())),
        other => opaque_handle_from_runtime(other),
    }
}

fn runtime_signed_integer(value: &Value) -> Option<i128> {
    let Value::Int(value) = value else {
        return None;
    };
    value.as_i128()
}

fn runtime_unsigned_integer(value: &Value) -> Option<u128> {
    let Value::Int(value) = value else {
        return None;
    };
    match value.representation() {
        IntegerRepresentation::Signed(value) => u128::try_from(value).ok(),
        IntegerRepresentation::Unsigned(value) => Some(value),
    }
}

fn opaque_handle_from_runtime(value: &Value) -> Option<FfiValue> {
    let Value::FfiHandle(handle) = value else {
        return None;
    };
    let handle = crate::ffi::OpaqueHandle::new(handle.as_ptr())?;
    Some(FfiValue::OpaqueHandle(handle))
}

fn bytes_runtime_value(bytes: &[u8]) -> Value {
    Value::Vec(VecValue {
        element_type: aura_runtime::runtime_value::SharedType::from(Type::named("uint8")),
        elements: bytes
            .iter()
            .copied()
            .map(|value| {
                Value::Int(
                    IntegerValue::from_typed_unsigned(value.into(), IntegerKind::Uint8)
                        .expect("every byte is representable as uint8"),
                )
            })
            .collect(),
        str_view: Default::default(),
    })
}

fn runtime_value_from_ffi(value: FfiValue, ty: &Type) -> Result<Value> {
    runtime_value_from_ffi_with(value, ty, &BTreeMap::new())
}

/// What a `mut Handle | None` place holds after a foreign call that left
/// `written` in it, when that is decided by the handle it held `before`.
/// An address the function did not change keeps that handle. Any other
/// address ends the program's ownership of the object the place held.
fn stored_handle(before: &Value, written: &FfiValue) -> Option<Value> {
    let held = match before {
        Value::Union(union) => &union.payload,
        bare => bare,
    };
    let Value::FfiHandle(handle) = held else {
        return None;
    };
    if matches!(written, FfiValue::OpaqueHandle(now) if now.as_ptr() == handle.as_ptr()) {
        return Some(before.clone());
    }
    handle.give_up();
    None
}

/// A new handle of the opaque type `class_name` for a non-null address a
/// foreign function returned. `drops` names the function that releases a
/// handle of the type, when its declaration has a `drop` clause.
fn ffi_handle_value(
    class_name: &str,
    handle: &crate::ffi::OpaqueHandle,
    drops: &BTreeMap<String, String>,
) -> Result<Value> {
    let drop = match drops.get(class_name) {
        // SAFETY: the checker admits only an extern function that takes
        // the handle as its one parameter.
        Some(symbol) => Some(
            unsafe { crate::ffi::handle_drop(symbol) }
                .map_err(|error| ffi_runtime_diagnostic(symbol, error))?,
        ),
        None => None,
    };
    FfiHandleValue::owned(class_name.to_string(), handle.as_ptr(), drop)
        .map(Value::FfiHandle)
        .ok_or_else(|| Diagnostic::coded("AU4005", "FFI function returned a null opaque handle"))
}

/// The Aura value of `value`, which a foreign function returned or stored,
/// as the type `ty`.
fn runtime_value_from_ffi_with(
    value: FfiValue,
    ty: &Type,
    drops: &BTreeMap<String, String>,
) -> Result<Value> {
    let mismatch = |actual: FfiType| {
        Diagnostic::coded(
            "AU4005",
            format!("FFI result `{actual}` does not match source return type `{ty}`"),
        )
    };
    match (value, ty) {
        (FfiValue::U64(address), ty) if ty.as_raw_pointer().is_some() => {
            Ok(Value::Int(IntegerValue::from_u64(address)))
        }
        (FfiValue::Unit, Type::Unit) => Ok(Value::Unit),
        (FfiValue::Bool(value), Type::Named(name, args)) if name == "bool" && args.is_empty() => {
            Ok(Value::Bool(value))
        }
        (FfiValue::I8(value), Type::Named(name, args)) if name == "int8" && args.is_empty() => {
            Ok(Value::Int(
                IntegerValue::from_typed_signed(value.into(), IntegerKind::Int8)
                    .expect("every i8 is representable as int8"),
            ))
        }
        (FfiValue::I16(value), Type::Named(name, args)) if name == "int16" && args.is_empty() => {
            Ok(Value::Int(
                IntegerValue::from_typed_signed(value.into(), IntegerKind::Int16)
                    .expect("every i16 is representable as int16"),
            ))
        }
        (FfiValue::I32(value), Type::Named(name, args)) if name == "int32" && args.is_empty() => {
            Ok(Value::Int(IntegerValue::from_i32(value)))
        }
        (FfiValue::I64(value), Type::Named(name, args))
            if matches!(name.as_str(), "int" | "int64") && args.is_empty() =>
        {
            Ok(Value::Int(IntegerValue::from_i64(value)))
        }
        (FfiValue::U8(value), Type::Named(name, args)) if name == "uint8" && args.is_empty() => {
            Ok(Value::Int(
                IntegerValue::from_typed_unsigned(value.into(), IntegerKind::Uint8)
                    .expect("every u8 is representable as uint8"),
            ))
        }
        (FfiValue::U16(value), Type::Named(name, args)) if name == "uint16" && args.is_empty() => {
            Ok(Value::Int(
                IntegerValue::from_typed_unsigned(value.into(), IntegerKind::Uint16)
                    .expect("every u16 is representable as uint16"),
            ))
        }
        (FfiValue::U32(value), Type::Named(name, args)) if name == "uint32" && args.is_empty() => {
            Ok(Value::Int(
                IntegerValue::from_typed_unsigned(value.into(), IntegerKind::Uint32)
                    .expect("every u32 is representable as uint32"),
            ))
        }
        (FfiValue::U64(value), Type::Named(name, args)) if name == "uint64" && args.is_empty() => {
            Ok(Value::Int(IntegerValue::from_u64(value)))
        }
        (FfiValue::F32(value), Type::Named(name, args)) if name == "float32" && args.is_empty() => {
            Ok(Value::Float(f64::from(value)))
        }
        (FfiValue::F64(value), Type::Named(name, args)) if name == "float64" && args.is_empty() => {
            Ok(Value::Float(value))
        }
        (FfiValue::String(text), Type::Named(name, args)) if name == "str" && args.is_empty() => {
            Ok(Value::String(text.into()))
        }
        (FfiValue::String(text), Type::Union(union)) => {
            if !union.members.contains(&Type::named("str")) {
                return Err(mismatch(FfiType::NullableCString));
            }
            Ok(crate::union_runtime::coerce_union_boundary(
                Value::String(text.into()),
                ty,
            ))
        }
        (FfiValue::OpaqueHandle(handle), Type::Named(class_name, args)) if args.is_empty() => {
            ffi_handle_value(class_name, &handle, drops)
        }
        // A `Handle | None` result (ADR-0052 A10): non-null constructs the
        // owned handle member, null constructs `None`.
        (FfiValue::OpaqueHandle(handle), Type::Union(union)) => {
            let (index, member) = union
                .members
                .iter()
                .enumerate()
                .find(|(_, member)| matches!(member, Type::Named(_, args) if args.is_empty()))
                .ok_or_else(|| mismatch(FfiType::NullableOpaqueHandle))?;
            let Type::Named(class_name, _) = member else {
                unreachable!("checked handle member")
            };
            let payload = ffi_handle_value(class_name, &handle, drops)?;
            crate::union_runtime::inject_union_member(union, index, payload)
                .map_err(|message| Diagnostic::coded("AU4005", message))
        }
        (FfiValue::Unit, Type::Union(union)) => {
            let index = union
                .members
                .iter()
                .position(|member| *member == Type::Unit)
                .ok_or_else(|| mismatch(FfiType::NullableOpaqueHandle))?;
            crate::union_runtime::inject_union_member(union, index, Value::Unit)
                .map_err(|message| Diagnostic::coded("AU4005", message))
        }
        (value, _) => Err(mismatch(value.ffi_type())),
    }
}

fn ffi_runtime_diagnostic(symbol: &str, error: FfiError) -> Diagnostic {
    let code = if matches!(error, FfiError::NonCanonicalBoolReturn(_)) {
        "AU4001"
    } else {
        "AU4005"
    };
    Diagnostic::coded(code, format!("FFI call to `{symbol}` failed: {error}"))
}

fn array_shape_from_runtime(value: &Value) -> Result<Box<[usize]>> {
    let vector = checked_mir_vec_ref(value);
    debug_assert_eq!(vector.element_type, Type::named("int64"));
    vector
        .elements
        .iter()
        .enumerate()
        .map(|(axis, value)| {
            let value = checked_mir_integer_ref(&value);
            debug_assert!(matches!(
                value.runtime_kind(),
                None | Some(IntegerKind::Int64)
            ));
            let dimension = value
                .as_i128()
                .expect("int64 runtime values always fit i128");
            usize::try_from(dimension).map_err(|_| {
                Diagnostic::coded(
                    "AU4007",
                    format!("Array shape axis {axis} cannot be negative, found {dimension}"),
                )
            })
        })
        .collect::<Result<Vec<_>>>()
        .map(Vec::into_boxed_slice)
}

/// One word of an `Array` selection that travels as plain arguments.
fn array_selection_word(value: &Value) -> Result<i64> {
    match value {
        Value::Int(word) => word
            .as_i128()
            .and_then(|word| i64::try_from(word).ok())
            .ok_or_else(|| Diagnostic::coded("AU4001", "malformed Array selection words")),
        _ => Err(Diagnostic::coded(
            "AU4001",
            "malformed Array selection words",
        )),
    }
}

fn array_coordinates_from_runtime(value: &Value) -> Result<Box<[i64]>> {
    fn coordinate(value: &Value) -> i64 {
        let value = checked_mir_integer_ref(value);
        debug_assert!(matches!(
            value.runtime_kind(),
            None | Some(IntegerKind::Int64)
        ));
        i64::try_from(
            value
                .as_i128()
                .expect("int64 runtime values always fit i128"),
        )
        .expect("semantic analysis validates int64 coordinate literal bounds")
    }

    if matches!(value, Value::Int(_)) {
        return Ok(vec![coordinate(value)].into_boxed_slice());
    }
    let listed;
    let elements = if let Value::Vec(vector) = value {
        debug_assert_eq!(vector.element_type, Type::named("int64"));
        listed = vector.elements.to_vec();
        listed.as_slice()
    } else {
        let tuple = checked_mir_tuple_ref(value);
        debug_assert_eq!(tuple.element_types.len(), tuple.elements.len());
        debug_assert!(tuple
            .element_types
            .iter()
            .all(|ty| *ty == Type::named("int64")));
        tuple.elements.as_slice()
    };
    Ok(elements
        .iter()
        .map(coordinate)
        .collect::<Vec<_>>()
        .into_boxed_slice())
}

/// Whether `value` holds a generator handle or a `Generator[T]` wrapper.
/// The walk keeps its own list, so a value nested as deep as the program
/// built it, such as a long chain of `indirect` variants, is walked without
/// recursion.
/// The address of the bytes `value` reads in place from storage it does
/// not own, if it is such a list: the hidden base list of a view of a mapped
/// file, or a copy of it.
fn external_bytes_address(value: &Value) -> Option<usize> {
    match value {
        Value::Vec(vector) => match &vector.elements {
            aura_runtime::list_elements::ListElements::Uint8(bytes) if bytes.is_external() => {
                Some(bytes.as_ptr() as usize)
            }
            _ => None,
        },
        _ => None,
    }
}

fn owns_generator(value: &Value) -> bool {
    use std::borrow::Cow;
    let mut pending: Vec<Cow<'_, Value>> = vec![Cow::Borrowed(value)];
    while let Some(value) = pending.pop() {
        let value = match value {
            Cow::Borrowed(value) => value,
            // A value read out of a layout is a scalar or a plain record.
            Cow::Owned(value) => {
                if owns_generator(&value) {
                    return true;
                }
                continue;
            }
        };
        match value {
            Value::Generator(_) => return true,
            Value::Instance(instance)
                if matches!(
                    instance.fields,
                    crate::runtime_value::InstanceFields::Recovered(_)
                ) => {}
            Value::Instance(instance) => {
                if instance.class_name == "iter.Generator" {
                    return true;
                }
                pending.extend(instance.fields.iter().map(|(_, field)| field.into_part()));
            }
            Value::Tuple(tuple) => pending.extend(tuple.elements.iter().map(Cow::Borrowed)),
            // Scalars and plain records hold no generator, so a list that
            // keeps them unboxed is not walked: a mapped file's bytes can be
            // gigabytes long.
            Value::Vec(vec)
                if !matches!(
                    vec.elements,
                    aura_runtime::list_elements::ListElements::Values(_)
                        | aura_runtime::list_elements::ListElements::Boxes(_)
                        | aura_runtime::list_elements::ListElements::Typed(_)
                        | aura_runtime::list_elements::ListElements::Instances(_)
                ) => {}
            Value::Vec(vec) => pending.extend(vec.elements.iter()),
            Value::EnumVariant(variant) => pending.extend(variant.payloads.iter()),
            Value::Union(union) => pending.push(Cow::Borrowed(&union.payload)),
            Value::Map(map) => pending.extend(map.entries.iter().map(|(_, v)| Cow::Borrowed(v))),
            Value::TraitObject(object) => pending.push(Cow::Borrowed(&object.value)),
            Value::Function(function)
                if function
                    .closure_environment
                    .as_ref()
                    .is_some_and(|env| env.any_capture(owns_generator)) =>
            {
                return true;
            }
            Value::CollectionStore(store) if store.any_value(owns_generator) => return true,
            _ => {}
        }
    }
    false
}

impl MirRuntime {
    /// Closes each generator `value` holds whose last handle it is, in the
    /// order the value holds them. The walk keeps its own list, as
    /// [`owns_generator`] does.
    fn close_released_generators(&self, value: Value) -> Result<()> {
        let mut pending = vec![value];
        while let Some(value) = pending.pop() {
            let start = pending.len();
            match value {
                Value::Generator(generator) if generator.should_close_on_release() => {
                    self.with_generator_resumer(|| generator.close())?;
                }
                Value::Instance(instance) => match instance.fields {
                    crate::runtime_value::InstanceFields::Map(fields) => {
                        pending.extend(fields.into_values());
                    }
                    // A recovered snapshot contains only text, integers and a
                    // list of text. Mutation first converts it to an ordinary map.
                    crate::runtime_value::InstanceFields::Hooked(_)
                    | crate::runtime_value::InstanceFields::Recovered(_) => {}
                    crate::runtime_value::InstanceFields::Typed(typed) => {
                        pending.extend(typed.into_map().into_values());
                    }
                },
                Value::Tuple(tuple) => pending.extend(tuple.elements),
                Value::Vec(vec) if !vec.elements.is_shared() => {
                    pending.extend(vec.elements.into_vec());
                }
                Value::Map(map) if !map.entries.is_shared() => {
                    pending.extend(map.entries.into_vec().into_iter().map(|(_, entry)| entry));
                }
                Value::EnumVariant(variant) => pending.extend(variant.payloads.into_vec()),
                Value::Union(union) => pending.push(union.payload.into_value()),
                Value::TraitObject(object) => pending.push(object.value),
                Value::Function(function) => {
                    if let Ok(function) = Arc::try_unwrap(function) {
                        if let Some(env) = function.closure_environment {
                            pending.extend(env.into_captured_values());
                        }
                    }
                }
                Value::CollectionStore(store) => pending.extend(store.into_owned_values()),
                _ => {}
            }
            // The parts were pushed in order; the first is taken next.
            pending[start..].reverse();
        }
        Ok(())
    }
}

fn evaluate_named_args(args: &[MirArg], env: &mut Env) -> Result<Vec<EvaluatedMirArg>> {
    args.iter()
        .map(|arg| {
            let ty = match &arg.value {
                Operand::Place(place) | Operand::MovePlace(place) => env.place_type(place).cloned(),
                Operand::Function { signature, .. } => Some(signature.as_ref().clone()),
                Operand::Int(_) => Some(Type::named("int64")),
                Operand::Duration(_) => Some(Type::named("Duration")),
                Operand::Float(_) => Some(Type::named("float64")),
                Operand::Bool(_) => Some(Type::named("bool")),
                Operand::String(_) => Some(Type::named("str")),
                Operand::Unit => Some(Type::Unit),
                Operand::Default(default) => default.ty(),
            };
            let value = match &arg.value {
                Operand::Place(place) => env.read_place(place)?,
                Operand::MovePlace(place) => env.take_place(place)?,
                Operand::Function { name, signature } => mir_function_value(name, signature),
                Operand::Int(value) => Value::Int(IntegerValue::from_literal(*value)),
                Operand::Duration(value) => Value::Duration(*value),
                Operand::Float(value) => Value::Float(*value),
                Operand::Bool(value) => Value::Bool(*value),
                Operand::String(value) => Value::String(value.clone().into()),
                Operand::Unit => Value::Unit,
                Operand::Default(default) => arg_default_value(*default)?,
            };
            Ok(EvaluatedMirArg {
                name: arg.name.clone(),
                value,
                ty,
                writeback_place: arg.writeback_place.clone(),
            })
        })
        .collect()
}

#[inline(never)]
fn evaluate_round_builtin(args: &[MirArg], env: &mut Env) -> Result<Value> {
    let values = evaluate_named_args(args, env)?;
    let bound = bind_builtin_args(&["value"], values)?;
    round_numeric_value(&bound[0].value)
}

#[inline(never)]
fn evaluate_divmod_builtin(args: &[MirArg], env: &mut Env) -> Result<Value> {
    let values = evaluate_named_args(args, env)?;
    let bound = bind_builtin_args(&["left", "right"], values)?;
    let operand_type = match bound[0].ty.clone() {
        Some(ty) => ty,
        None => match &bound[0].value {
            Value::Int(value) => Type::named(value.runtime_type_name().unwrap_or("int64")),
            Value::Float(_) => Type::named("float64"),
            _ => Type::named("Unknown"),
        },
    };
    divmod_numeric_values(&bound[0].value, &bound[1].value, &operand_type)
}

fn validate_mir_select_sources(args: Vec<EvaluatedMirArg>) -> Result<Vec<Value>> {
    let mut queue_payload_type = None;
    let mut task_result_type = None;
    let mut sources = Vec::with_capacity(args.len());

    for (index, argument) in args.into_iter().enumerate() {
        if argument.name.is_some() {
            return Err(Diagnostic::coded(
                "AU4001",
                "`select` expects positional source values in MIR runtime",
            ));
        }

        let ty = argument.ty.ok_or_else(|| {
            Diagnostic::coded(
                "AU4001",
                format!(
                    "`select` MIR source {index} is missing source type metadata; \
                     expected `Queue[T]`, `Task[T]`, or `Duration`"
                ),
            )
        })?;

        match (&ty, &argument.value) {
            (Type::Named(name, args), Value::Channel(_)) if name == "Queue" && args.len() == 1 => {
                let payload_type = &args[0];
                if let Some(expected) = queue_payload_type.as_ref() {
                    if payload_type != expected {
                        return Err(Diagnostic::coded(
                            "AU4001",
                            format!(
                                "`select` MIR sources require a common Queue payload type; \
                                 source {index} uses `{payload_type}`, expected `{expected}`"
                            ),
                        ));
                    }
                } else {
                    queue_payload_type = Some(payload_type.clone());
                }
            }
            (Type::Named(name, args), Value::Task(_)) if name == "Task" && args.len() == 1 => {
                let result_type = &args[0];
                if let Some(expected) = task_result_type.as_ref() {
                    if result_type != expected {
                        return Err(Diagnostic::coded(
                            "AU4001",
                            format!(
                                "`select` MIR sources require a common Task result type; \
                                 source {index} uses `{result_type}`, expected `{expected}`"
                            ),
                        ));
                    }
                } else {
                    task_result_type = Some(result_type.clone());
                }
            }
            (Type::Named(name, args), Value::Duration(_))
                if name == "Duration" && args.is_empty() => {}
            (Type::Named(name, args), _) if name == "Queue" && args.len() != 1 => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} has malformed Queue descriptor `{ty}`; \
                         expected `Queue[T]`"
                    ),
                ));
            }
            (Type::Named(name, args), _) if name == "Task" && args.len() != 1 => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} has malformed Task descriptor `{ty}`; \
                         expected `Task[T]`"
                    ),
                ));
            }
            (Type::Named(name, args), _) if name == "Duration" && !args.is_empty() => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} has malformed Duration descriptor `{ty}`; \
                         expected `Duration`"
                    ),
                ));
            }
            (Type::Named(name, args), _) if name == "Queue" && args.len() == 1 => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} is described as `{ty}` but is not a queue \
                         runtime value"
                    ),
                ));
            }
            (Type::Named(name, args), _) if name == "Task" && args.len() == 1 => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} is described as `{ty}` but is not a task \
                         runtime value"
                    ),
                ));
            }
            (Type::Named(name, args), _) if name == "Duration" && args.is_empty() => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} is described as `Duration` but is not a \
                         duration runtime value"
                    ),
                ));
            }
            _ => {
                return Err(Diagnostic::coded(
                    "AU4001",
                    format!(
                        "`select` MIR source {index} has type `{ty}`; expected `Queue[T]`, \
                         `Task[T]`, or `Duration`"
                    ),
                ));
            }
        }

        sources.push(argument.value);
    }

    Ok(sources)
}

fn bind_optional_function_args(
    params: &[MirParam],
    args: Vec<EvaluatedMirArg>,
) -> Result<Vec<Option<EvaluatedMirArg>>> {
    let names = params
        .iter()
        .map(|param| param.name.as_str())
        .collect::<Vec<_>>();
    let mut values = vec![None; names.len()];
    let mut next_positional = 0usize;
    let mut saw_named = false;
    for argument in args {
        if let Some(name) = argument.name.as_deref() {
            saw_named = true;
            let Some(index) = names.iter().position(|candidate| *candidate == name) else {
                return Err(Diagnostic::new(format!("unknown MIR argument `{name}`")));
            };
            if values[index].is_some() {
                return Err(Diagnostic::new(format!("duplicate MIR argument `{name}`")));
            }
            values[index] = Some(argument);
            continue;
        }
        if saw_named {
            return Err(Diagnostic::new(
                "positional MIR argument cannot follow a named argument",
            ));
        }
        while next_positional < values.len() && values[next_positional].is_some() {
            next_positional += 1;
        }
        if next_positional >= values.len() {
            return Err(Diagnostic::new("too many MIR arguments"));
        }
        values[next_positional] = Some(argument);
        next_positional += 1;
    }
    Ok(values)
}

#[cfg(test)]
fn bind_args(params: &[MirParam], args: Vec<EvaluatedMirArg>) -> Result<Vec<EvaluatedMirArg>> {
    bind_optional_function_args(params, args)?
        .into_iter()
        .enumerate()
        .map(|(index, argument)| {
            argument.ok_or_else(|| {
                Diagnostic::new(format!(
                    "missing MIR argument `{}`",
                    params
                        .get(index)
                        .map(|param| param.name.as_str())
                        .unwrap_or("<unknown>")
                ))
            })
        })
        .collect()
}

fn bind_function_writeback_places(
    params: &[MirParam],
    args: &[EvaluatedMirArg],
) -> Result<Vec<Option<String>>> {
    let names = params
        .iter()
        .map(|param| param.name.as_str())
        .collect::<Vec<_>>();
    let mut places = vec![None; names.len()];
    let mut occupied = vec![false; names.len()];
    let mut next_positional = 0usize;
    let mut saw_named = false;
    for argument in args {
        let index = if let Some(name) = argument.name.as_deref() {
            saw_named = true;
            names
                .iter()
                .position(|candidate| *candidate == name)
                .ok_or_else(|| Diagnostic::new(format!("unknown MIR argument `{name}`")))?
        } else {
            if saw_named {
                return Err(Diagnostic::new(
                    "positional MIR argument cannot follow a named argument",
                ));
            }
            while next_positional < occupied.len() && occupied[next_positional] {
                next_positional += 1;
            }
            if next_positional >= occupied.len() {
                return Err(Diagnostic::new("too many MIR arguments"));
            }
            let index = next_positional;
            next_positional += 1;
            index
        };
        if occupied[index] {
            let name = argument
                .name
                .as_deref()
                .unwrap_or(names.get(index).copied().unwrap_or("<unknown>"));
            return Err(Diagnostic::new(format!("duplicate MIR argument `{name}`")));
        }
        occupied[index] = true;
        places[index] = argument.writeback_place.clone();
    }
    Ok(places)
}

fn bind_builtin_args(
    expected_names: &[&str],
    args: Vec<EvaluatedMirArg>,
) -> Result<Vec<EvaluatedMirArg>> {
    let mut values = vec![None; expected_names.len()];
    let mut next_positional = 0;

    for argument in args {
        let EvaluatedMirArg {
            name,
            value,
            ty,
            writeback_place,
        } = argument;
        if let Some(name) = name {
            let Some(index) = expected_names
                .iter()
                .position(|candidate| *candidate == name)
            else {
                return Err(Diagnostic::new(format!("unknown MIR argument `{}`", name)));
            };
            values[index] = Some(EvaluatedMirArg {
                name: Some(name),
                value,
                ty,
                writeback_place,
            });
            continue;
        }

        while next_positional < values.len() && values[next_positional].is_some() {
            next_positional += 1;
        }
        if next_positional >= values.len() {
            return Err(Diagnostic::new("too many MIR arguments"));
        }
        values[next_positional] = Some(EvaluatedMirArg {
            name: None,
            value,
            ty,
            writeback_place,
        });
        next_positional += 1;
    }

    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            value
                .or_else(|| {
                    (expected_names.get(index) == Some(&"timeout")).then(|| EvaluatedMirArg {
                        name: Some("timeout".to_string()),
                        value: Value::Unit,
                        ty: Some(Type::Unit),
                        writeback_place: None,
                    })
                })
                .ok_or_else(|| Diagnostic::new("missing MIR argument"))
        })
        .collect()
}

fn expect_string_value(value: &Value, label: &str) -> Result<String> {
    match value {
        Value::String(text) => Ok(text.to_string()),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `str`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_owned_string_value(value: Value, label: &str) -> Result<String> {
    match value {
        Value::String(text) => Ok(text.into_string()),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `str`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_command_vec(value: &Value, label: &str) -> Result<Vec<String>> {
    match value {
        Value::Vec(vector) if vector.element_type == Type::named("str") => vector
            .elements
            .iter()
            .map(|element| expect_string_value(&element, label))
            .collect(),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `list[str]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_owned_command_vec(value: Value, label: &str) -> Result<Vec<String>> {
    match value {
        Value::Vec(vector) if vector.element_type == Type::named("str") => vector
            .elements
            .into_iter()
            .map(|element| expect_owned_string_value(element, label))
            .collect(),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `list[str]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_bytes_value(value: &Value, label: &str) -> Result<Vec<u8>> {
    match value {
        Value::Vec(vector)
            if (vector.element_type == Type::named("uint8")
                || vector.element_type == Type::named("Unknown"))
                && vector
                    .elements
                    .iter()
                    .all(|element| matches!(*element, Value::Int(_))) =>
        {
            let mut bytes = Vec::with_capacity(vector.elements.len());
            for element in &vector.elements {
                let Value::Int(value) = *element else {
                    unreachable!()
                };
                let byte = value
                    .as_i128()
                    .ok_or_else(|| Diagnostic::new(format!("`{}` expects `list[uint8]`", label)))?;
                let byte = u8::try_from(byte)
                    .map_err(|_| Diagnostic::new(format!("`{}` expects `list[uint8]`", label)))?;
                bytes.push(byte);
            }
            Ok(bytes)
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `list[uint8]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_owned_bytes_value(value: Value, label: &str) -> Result<Vec<u8>> {
    match value {
        Value::Vec(vector)
            if (vector.element_type == Type::named("uint8")
                || vector.element_type == Type::named("Unknown"))
                && vector
                    .elements
                    .iter()
                    .all(|element| matches!(*element, Value::Int(_))) =>
        {
            let mut bytes = Vec::with_capacity(vector.elements.len());
            for element in vector.elements {
                let Value::Int(value) = element else {
                    unreachable!()
                };
                let byte = value
                    .as_i128()
                    .ok_or_else(|| Diagnostic::new(format!("`{}` expects `list[uint8]`", label)))?;
                let byte = u8::try_from(byte)
                    .map_err(|_| Diagnostic::new(format!("`{}` expects `list[uint8]`", label)))?;
                bytes.push(byte);
            }
            Ok(bytes)
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `list[uint8]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_bool_value(value: &Value, label: &str) -> Result<bool> {
    match value {
        Value::Bool(value) => Ok(*value),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `bool`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_optional_string_value(value: &Value, label: &str) -> Result<Option<String>> {
    match value {
        Value::Unit => Ok(None),
        Value::Union(union) => match &*union.payload {
            Value::Unit => Ok(None),
            payload => Ok(Some(expect_string_value(payload, label)?)),
        },
        Value::String(_) => Ok(Some(expect_string_value(value, label)?)),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `str | None`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_owned_optional_string_value(value: Value, label: &str) -> Result<Option<String>> {
    match value {
        Value::Unit => Ok(None),
        Value::Union(union) => match union.payload.into_value() {
            Value::Unit => Ok(None),
            payload => Ok(Some(expect_owned_string_value(payload, label)?)),
        },
        Value::String(_) => Ok(Some(expect_owned_string_value(value, label)?)),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `str | None`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_i32_value(value: &Value, label: &str) -> Result<i32> {
    match value {
        Value::Int(number) => {
            let value = number
                .as_i128()
                .ok_or_else(|| Diagnostic::new(format!("`{}` expects `int32`", label)))?;
            i32::try_from(value)
                .map_err(|_| Diagnostic::new(format!("`{}` expects `int32`", label)))
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `int32`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_i64_value(value: &Value, label: &str) -> Result<i64> {
    match value {
        Value::Int(number) => {
            let value = number
                .as_i128()
                .ok_or_else(|| Diagnostic::new(format!("`{label}` expects `int64`")))?;
            i64::try_from(value).map_err(|_| Diagnostic::new(format!("`{label}` expects `int64`")))
        }
        other => Err(Diagnostic::new(format!(
            "`{label}` expects `int64`, found `{}`",
            other.render()
        ))),
    }
}

fn invalid_random_bounds_diagnostic(lo: i64, hi: i64) -> Diagnostic {
    Diagnostic::coded(
        "AU4003",
        format!("random bounds require `lo < hi`, found `{lo} >= {hi}`"),
    )
}

fn random_resource_error_to_diagnostic(
    error: SecureRandomError,
    bounds: Option<(i64, i64)>,
) -> Diagnostic {
    match error {
        SecureRandomError::InvalidRange => match bounds {
            Some((lo, hi)) => invalid_random_bounds_diagnostic(lo, hi),
            None => Diagnostic::coded("AU4003", "random bounds require `lo < hi`"),
        },
        error @ SecureRandomError::RequestExceedsCeiling { .. } => {
            Diagnostic::coded("AU4005", error.to_string())
        }
        SecureRandomError::Allocation(error) => Diagnostic::coded(
            "AU4005",
            format!("secure random allocation failed: {error}"),
        ),
        SecureRandomError::Entropy(error) => Diagnostic::coded(
            "AU4005",
            format!("operating-system random source failed: {error}"),
        ),
    }
}

#[allow(clippy::result_large_err)]
fn expect_process_optional_timeout(
    value: &Value,
    label: &str,
) -> std::result::Result<Option<StdDuration>, Value> {
    match value {
        Value::Unit => Ok(None),
        Value::Duration(duration) => duration_to_host_timer(*duration, label)
            .map(Some)
            .map_err(process_error_from_io),
        other => Err(process_error_from_io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("`{}` expects `Duration`, found `{}`", label, other.render()),
        ))),
    }
}

#[allow(clippy::result_large_err)]
fn expect_duration_value(value: &Value, label: &str) -> std::result::Result<StdDuration, Value> {
    match value {
        Value::Duration(duration) => {
            duration_to_host_timer(*duration, label).map_err(process_error_from_io)
        }
        other => Err(process_error_from_io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("`{}` expects `Duration`, found `{}`", label, other.render()),
        ))),
    }
}

#[allow(clippy::result_large_err)]
fn expect_io_optional_timeout(
    value: Option<&Value>,
    label: &str,
) -> std::result::Result<Option<StdDuration>, Value> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Unit => Ok(None),
        Value::Duration(duration) => duration_to_host_timer(*duration, label)
            .map(Some)
            .map_err(io_error),
        other => Err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("`{}` expects `Duration`, found `{}`", label, other.render()),
        ))),
    }
}

fn timer_error_to_diagnostic(error: io::Error) -> Diagnostic {
    Diagnostic::coded("AU4001", error.to_string())
}

fn expect_supervisor_max_restarts(value: &Value, label: &str) -> Result<Option<i32>> {
    let value = expect_i32_value(value, label)?;
    if value < -1 {
        return Err(Diagnostic::new(format!(
            "`{}` expects `max_restarts` to be -1 or greater",
            label
        )));
    }
    Ok((value >= 0).then_some(value))
}

fn expect_optional_timeout(value: Option<&Value>, label: &str) -> Result<Option<StdDuration>> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Unit => Ok(None),
        Value::Duration(duration) => duration_to_host_timer(*duration, label)
            .map(Some)
            .map_err(|error| Diagnostic::coded("AU4001", error.to_string())),
        other => Err(Diagnostic::new(format!(
            "`{}` expects `Duration`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn process_error_from_io(error: std::io::Error) -> Value {
    match error.kind() {
        std::io::ErrorKind::TimedOut => process_error_timed_out(),
        std::io::ErrorKind::Interrupted => process_error_cancelled(),
        _ => process_error_io(error),
    }
}

fn expect_headers_map(value: &Value, label: &str) -> Result<Vec<(String, String)>> {
    match value {
        Value::Map(map)
            if (map.key_type == Type::named("str") && map.value_type == Type::named("str"))
                || map.entries.is_empty() =>
        {
            let mut headers = Vec::with_capacity(map.entries.len());
            for (key, value) in &map.entries {
                headers.push((
                    expect_string_value(key, label)?,
                    expect_string_value(value, label)?,
                ));
            }
            Ok(headers)
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `dict[str, str]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn expect_owned_headers_map(value: Value, label: &str) -> Result<Vec<(String, String)>> {
    match value {
        Value::Map(map)
            if (map.key_type == Type::named("str") && map.value_type == Type::named("str"))
                || map.entries.is_empty() =>
        {
            let mut headers = Vec::with_capacity(map.entries.len());
            for (key, value) in map.entries {
                headers.push((
                    expect_owned_string_value(key, label)?,
                    expect_owned_string_value(value, label)?,
                ));
            }
            Ok(headers)
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `dict[str, str]`, found `{}`",
            label,
            other.render()
        ))),
    }
}

fn headers_map_value(headers: Vec<(String, String)>) -> Value {
    Value::Map(MapValue {
        key_type: Type::named("str").into(),
        value_type: Type::named("str").into(),
        entries: headers
            .into_iter()
            .map(|(key, value)| (Value::String(key.into()), Value::String(value.into())))
            .collect(),
    })
}

fn bytes_vec_value(bytes: Vec<u8>) -> Value {
    Value::Vec(VecValue {
        element_type: aura_runtime::runtime_value::SharedType::from(Type::named("uint8")),
        elements: bytes
            .into_iter()
            .map(|byte| {
                Value::Int(
                    IntegerValue::from_typed_unsigned(byte as u128, IntegerKind::Uint8)
                        .expect("every byte fits the uint8 runtime kind"),
                )
            })
            .collect(),
        str_view: Default::default(),
    })
}

fn collect_runtime_type_substitutions(
    pattern: &Type,
    actual: &Type,
    substitutions: &mut HashMap<String, Type>,
) {
    match pattern {
        Type::Union(_) => {}
        Type::TypeParam(name) => {
            substitutions
                .entry(name.clone())
                .or_insert_with(|| actual.clone());
        }
        Type::Named(name, pattern_args) => {
            let Type::Named(actual_name, actual_args) = actual else {
                return;
            };
            if name != actual_name || pattern_args.len() != actual_args.len() {
                return;
            }
            for (pattern_arg, actual_arg) in pattern_args.iter().zip(actual_args.iter()) {
                collect_runtime_type_substitutions(pattern_arg, actual_arg, substitutions);
            }
        }
        Type::Tuple(pattern_elements) => {
            let Type::Tuple(actual_elements) = actual else {
                return;
            };
            if pattern_elements.len() != actual_elements.len() {
                return;
            }
            for (pattern_element, actual_element) in pattern_elements.iter().zip(actual_elements) {
                collect_runtime_type_substitutions(pattern_element, actual_element, substitutions);
            }
        }
        Type::Function {
            params: pattern_params,
            return_type: pattern_return,
            ..
        } => {
            let Type::Function {
                params: actual_params,
                return_type: actual_return,
                ..
            } = actual
            else {
                return;
            };
            if pattern_params.len() != actual_params.len() {
                return;
            }
            for (pattern_param, actual_param) in pattern_params.iter().zip(actual_params.iter()) {
                if pattern_param.passing != actual_param.passing {
                    return;
                }
                collect_runtime_type_substitutions(
                    &pattern_param.ty,
                    &actual_param.ty,
                    substitutions,
                );
            }
            collect_runtime_type_substitutions(pattern_return, actual_return, substitutions);
        }
        Type::ReturnedView(view) => {
            if let Type::ReturnedView(actual_view) = actual {
                collect_runtime_type_substitutions(
                    &view.pointee,
                    &actual_view.pointee,
                    substitutions,
                );
            }
        }
        Type::Callable(pattern_callable) => {
            let Type::Callable(actual_callable) = actual else {
                return;
            };
            if pattern_callable.params.len() != actual_callable.params.len() {
                return;
            }
            for (pattern_param, actual_param) in
                pattern_callable.params.iter().zip(&actual_callable.params)
            {
                collect_runtime_type_substitutions(
                    &pattern_param.ty,
                    &actual_param.ty,
                    substitutions,
                );
            }
            collect_runtime_type_substitutions(
                &pattern_callable.return_type,
                &actual_callable.return_type,
                substitutions,
            );
        }
        Type::Closure {
            params: pattern_params,
            return_type: pattern_return,
            captures: pattern_captures,
            ..
        } => {
            let Type::Closure {
                params: actual_params,
                return_type: actual_return,
                captures: actual_captures,
                ..
            } = actual
            else {
                return;
            };
            if pattern_params.len() != actual_params.len()
                || pattern_captures.len() != actual_captures.len()
            {
                return;
            }
            for (pattern_param, actual_param) in pattern_params.iter().zip(actual_params.iter()) {
                if pattern_param.passing != actual_param.passing {
                    return;
                }
                collect_runtime_type_substitutions(
                    &pattern_param.ty,
                    &actual_param.ty,
                    substitutions,
                );
            }
            for (pattern_capture, actual_capture) in
                pattern_captures.iter().zip(actual_captures.iter())
            {
                collect_runtime_type_substitutions(
                    &pattern_capture.ty,
                    &actual_capture.ty,
                    substitutions,
                );
            }
            collect_runtime_type_substitutions(pattern_return, actual_return, substitutions);
        }
        Type::Unit | Type::Module(_) => {}
    }
}

fn collect_function_signature_substitutions(
    function: &MirFunction,
    concrete_function_type: Option<&Type>,
    substitutions: &mut HashMap<String, Type>,
) {
    let Some(Type::Function {
        params,
        return_type,
    }) = concrete_function_type
    else {
        return;
    };
    if function.params.len() != params.len() {
        return;
    }
    for (declared, concrete) in function.params.iter().zip(params) {
        let concrete_passing = match concrete.passing {
            crate::ast::ReceiverKind::Borrow => MirReceiverKind::Borrow,
            crate::ast::ReceiverKind::BorrowMut => MirReceiverKind::BorrowMut,
            crate::ast::ReceiverKind::Value => MirReceiverKind::Value,
        };
        if declared.passing != concrete_passing {
            return;
        }
        collect_runtime_type_substitutions(&declared.ty, &concrete.ty, substitutions);
    }
    collect_runtime_type_substitutions(&function.return_type, return_type, substitutions);
}

fn public_runtime_function_name(name: &str) -> String {
    crate::mir::public_function_name(name)
}

fn collect_type_params_from_type(ty: &Type, collected: &mut std::collections::BTreeSet<String>) {
    match ty {
        Type::Union(union) => {
            for member in &union.members {
                collect_type_params_from_type(member, collected);
            }
        }
        Type::TypeParam(name) => {
            collected.insert(name.clone());
        }
        Type::Named(_, args) => {
            for arg in args {
                collect_type_params_from_type(arg, collected);
            }
        }
        Type::Tuple(elements) => {
            for element in elements {
                collect_type_params_from_type(element, collected);
            }
        }
        Type::Function {
            params,
            return_type,
            ..
        } => {
            for param in params.iter() {
                collect_type_params_from_type(&param.ty, collected);
            }
            collect_type_params_from_type(return_type, collected);
        }
        Type::ReturnedView(view) => collect_type_params_from_type(&view.pointee, collected),
        Type::Callable(callable) => {
            for param in &callable.params {
                collect_type_params_from_type(&param.ty, collected);
            }
            collect_type_params_from_type(&callable.return_type, collected);
        }
        Type::Closure {
            params,
            return_type,
            captures,
            ..
        } => {
            for param in params.iter() {
                collect_type_params_from_type(&param.ty, collected);
            }
            for capture in captures.iter() {
                collect_type_params_from_type(&capture.ty, collected);
            }
            collect_type_params_from_type(return_type, collected);
        }
        Type::Unit | Type::Module(_) => {}
    }
}

fn build_range(args: Vec<EvaluatedMirArg>) -> Result<Value> {
    let mut start = None;
    let mut stop = None;
    let mut step = None;
    let mut next_positional = 0;

    for argument in args {
        let EvaluatedMirArg { name, value, .. } = argument;
        let Value::Int(value) = value else {
            return Err(Diagnostic::new(
                "`range` requires integer arguments in MIR runtime",
            ));
        };
        match name.as_deref() {
            Some("start") => start = Some(value),
            Some("stop") => stop = Some(value),
            Some("step") => step = Some(value),
            Some(other) => {
                return Err(Diagnostic::new(format!(
                    "unknown MIR `range` argument `{}`",
                    other
                )))
            }
            None => {
                if next_positional == 0 {
                    stop = Some(value);
                } else if next_positional == 1 {
                    start = stop.take();
                    stop = Some(value);
                } else if next_positional == 2 {
                    step = Some(value);
                } else {
                    return Err(Diagnostic::new("`range` takes at most three arguments"));
                }
                next_positional += 1;
            }
        }
    }

    let (start, stop) = match (start, stop) {
        (Some(start), Some(stop)) => (start, stop),
        (None, Some(stop)) => (IntegerValue::zero(), stop),
        _ => return Err(Diagnostic::new("`range` requires `stop` in MIR runtime")),
    };
    let step = match step {
        Some(step) => step.as_i128().ok_or_else(|| {
            Diagnostic::new("`range` step must fit in signed index space in MIR runtime")
        })?,
        None => 1,
    };
    if step == 0 {
        return Err(Diagnostic::new("`range` step must not be zero"));
    }

    Ok(Value::Range(RangeValue {
        start: start.as_i128().ok_or_else(|| {
            Diagnostic::new("`range` start must fit in signed index space in MIR runtime")
        })?,
        end: stop.as_i128().ok_or_else(|| {
            Diagnostic::new("`range` stop must fit in signed index space in MIR runtime")
        })?,
        step,
    }))
}

fn eval_ordering(op: crate::ast::BinaryOp, left: Value, right: Value) -> Result<Value> {
    match (left, right) {
        (Value::Int(left), Value::Int(right)) => Ok(Value::Bool(match op {
            crate::ast::BinaryOp::Less => left < right,
            crate::ast::BinaryOp::LessEq => left <= right,
            crate::ast::BinaryOp::Greater => left > right,
            crate::ast::BinaryOp::GreaterEq => left >= right,
            _ => unreachable!("non-ordering op passed to eval_ordering"),
        })),
        (Value::Float(left), Value::Float(right)) => Ok(Value::Bool(match op {
            crate::ast::BinaryOp::Less => left < right,
            crate::ast::BinaryOp::LessEq => left <= right,
            crate::ast::BinaryOp::Greater => left > right,
            crate::ast::BinaryOp::GreaterEq => left >= right,
            _ => unreachable!("non-ordering op passed to eval_ordering"),
        })),
        (Value::Duration(left), Value::Duration(right)) => Ok(Value::Bool(match op {
            crate::ast::BinaryOp::Less => left < right,
            crate::ast::BinaryOp::LessEq => left <= right,
            crate::ast::BinaryOp::Greater => left > right,
            crate::ast::BinaryOp::GreaterEq => left >= right,
            _ => unreachable!("non-ordering op passed to eval_ordering"),
        })),
        // UTF-8 byte order is the order of the Unicode scalar values.
        (Value::String(left), Value::String(right)) => Ok(Value::Bool(match op {
            crate::ast::BinaryOp::Less => left < right,
            crate::ast::BinaryOp::LessEq => left <= right,
            crate::ast::BinaryOp::Greater => left > right,
            crate::ast::BinaryOp::GreaterEq => left >= right,
            _ => unreachable!("non-ordering op passed to eval_ordering"),
        })),
        (Value::Tuple(left), Value::Tuple(right)) => {
            let equal_result = matches!(
                op,
                crate::ast::BinaryOp::LessEq | crate::ast::BinaryOp::GreaterEq
            );
            crate::runtime_value::tuple_ordering(
                &left.elements,
                &right.elements,
                equal_result,
                &mut |left, right| match eval_ordering(op, left.clone(), right.clone()) {
                    Ok(Value::Bool(result)) => Some(result),
                    _ => None,
                },
            )
            .map(Value::Bool)
            .ok_or_else(|| {
                Diagnostic::new("MIR tuple ordering requires elements with a built-in order")
            })
        }
        _ => Err(Diagnostic::new(
            "MIR ordering comparisons require matching numeric, Duration, str, or tuple operands",
        )),
    }
}

fn duration_int64_scalar(value: IntegerValue) -> Option<i128> {
    value
        .as_i128()
        .filter(|value| i64::try_from(*value).is_ok())
}

fn checked_duration_floor_div(dividend: i128, divisor: i128) -> Option<i128> {
    let quotient = dividend.checked_div(divisor)?;
    let remainder = dividend.checked_rem(divisor)?;
    if remainder != 0 && (remainder < 0) != (divisor < 0) {
        quotient.checked_sub(1)
    } else {
        Some(quotient)
    }
}

#[cfg(test)]
#[path = "mir_runtime_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mir_runtime_task_stack_tests.rs"]
mod task_stack_tests;

#[path = "mir_runtime_fixed_arrays.rs"]
mod fixed_arrays;
#[path = "mir_integer_bits.rs"]
mod integer_bits;

#[path = "mir_ffi_stack.rs"]
mod ffi_stack;
