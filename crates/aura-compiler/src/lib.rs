pub mod analysis;
pub mod ast;
pub mod build_config;
pub mod c_library;
pub use build_config::{current_build_config, with_build_config, BuildConfig};
mod builtin_modules;
mod builtin_sources;
mod host_contracts;
pub(crate) use aura_runtime::bytes_codec;
pub mod call;
pub use aura_core::diag;
pub use aura_core::host_path;
pub use aura_runtime::c_layout;
pub use aura_runtime::ffi;
mod fixes;
pub mod format;
pub use aura_core::integer;
pub(crate) use aura_runtime::json_codec;
pub use fixes::{apply_fixes, suggest_fixes};
mod freestanding_mode;
mod hardware;
pub(crate) mod inline_asm;
pub mod lexer;
pub mod limits;
pub mod lint;
mod machine_attributes;
mod machine_data;
pub mod mir;
mod mir_copies;
pub mod mir_coverage;
pub mod mir_runtime;
mod native_backend;
mod native_codegen;
mod runtime_abi;
pub mod runtime_ops;
use aura_runtime::native_runtime;
mod package;
pub mod parser;
pub use parser::parse_recovering;
mod proof_markers;
pub(crate) use aura_runtime::list_field_sort;
pub(crate) use aura_runtime::list_sort;
use aura_runtime::randomness;
pub(crate) use aura_runtime::runtime_config;
pub use aura_runtime::runtime_value;
pub mod sema;
mod semantic_diagnostics;
pub(crate) use aura_runtime::text_methods;
pub use semantic_diagnostics::{fix_source_root, semantic_diagnostics, source_diagnostics};
pub mod union_layout;
pub mod verify;
pub(crate) use aura_runtime::union_runtime;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{collections::BTreeMap, collections::BTreeSet, collections::HashMap};

pub use analysis::{
    analyze_path_source, analyze_program, analyze_source, complete_path_source, complete_source,
    prepare_rename_path_source, references_path_source, rename_path_source,
    signature_help_path_source, AnalysisCompletion, AnalysisOutput, AnalysisRename,
    AnalysisSignatureHelp,
};
pub use diag::{
    AssertionOperand, Diagnostic, Result, RuntimeCallFrame, RuntimeSourceSpan, RuntimeTaskFrame,
    Span, StructuredDiagnostic, StructuredEdit, StructuredRuntimeCallFrame,
    StructuredRuntimeSourceSpan, StructuredRuntimeTaskFrame, StructuredSpan,
};
pub use freestanding_mode::{
    enter_freestanding_target, freestanding_check_target, with_freestanding_target,
    FreestandingScope,
};
pub use mir::{lower as lower_to_mir, MirModule};
pub use mir_runtime::{
    run as run_mir, run_entry_with_stdout_sink_and_program_args as run_mir_entry,
    run_serialized_mir, run_with_stdout_sink as run_mir_with_stdout_sink,
    run_with_stdout_sink_and_program_args as run_mir_with_stdout_sink_and_program_args, StdoutSink,
};
pub use native_backend::DevObject;
pub use native_backend::{
    hosted_target, set_hosted_target, target_arch as native_target_arch, FreestandingTarget,
    HostedTarget,
};
pub use native_backend::{
    set_target_cpu as set_native_target_cpu, target_cpu as native_target_cpu,
    target_cpu_identity as native_target_cpu_identity, target_cpu_names as native_target_cpu_names,
};
pub use native_codegen::{check_freestanding, emit_freestanding_object};
pub use native_codegen::{
    emit_host_debug_objects_with_metadata as emit_host_native_debug_objects_with_metadata,
    emit_host_dev_objects, emit_host_library_objects, emit_host_object as emit_host_native_object,
    emit_host_object_with_metadata as emit_host_native_object_with_metadata,
    emit_host_objects_with_metadata as emit_host_native_objects_with_metadata,
};
pub use runtime_value::{RunOutput, Value};

/// MIR whose imports, package graph, and FFI permissions were checked through
/// the manifest-rooted path loader.
///
/// The inner module is deliberately private so caller-supplied MIR cannot be
/// promoted into the trusted runtime route.
pub struct CheckedMirModule(MirModule);

impl CheckedMirModule {
    /// Wraps `module` once the interpreter's MIR rules accept it, so its
    /// entries run without validating the whole module again each time.
    fn validated(module: MirModule) -> Result<Self> {
        mir_runtime::validate_interpreter_module(&module)?;
        Ok(Self(module))
    }
}

#[cfg(test)]
fn timing_limit_for_hosted_ci(
    local_limit: std::time::Duration,
    hosted_ci: bool,
) -> std::time::Duration {
    if hosted_ci {
        local_limit.saturating_mul(4)
    } else {
        local_limit
    }
}

#[cfg(test)]
pub(crate) fn hosted_ci_timing_limit(local_limit: std::time::Duration) -> std::time::Duration {
    timing_limit_for_hosted_ci(local_limit, std::env::var_os("GITHUB_ACTIONS").is_some())
}

#[doc(hidden)]
pub use aura_runtime::{
    INTERNAL_DIAGNOSTIC_FD_ENV, INTERNAL_DIAGNOSTIC_SIGNAL_FD_ENV,
    INTERNAL_DIAGNOSTIC_SIGNAL_MARKER, MAX_INTERNAL_DIAGNOSTIC_BYTES,
};

/// Version of the compiler's exported semantic interface.
///
/// Every persisted artifact or long-lived tooling cache that can contain
/// compiler semantic metadata must bind this value. Bump it whenever the
/// meaning or representation of checked source changes incompatibly.
pub const SEMANTIC_INTERFACE_SCHEMA_VERSION: u32 = 20;

/// Lowercase hexadecimal SHA-256 of `bytes`, for content-addressed identities.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = bytes_codec::sha256_bytes(bytes).expect("SHA-256 output always fits its buffer");
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}
pub use sema::{ImportedBinding, ModuleContext, ModuleNamespace, Program, SharedNamespace};

use ast::{ImportKind, Item};
use package::PackageGraph;
pub use package::{
    is_offline_mode, is_valid_link_name, set_offline_mode, DependencyUpdateResult, ForeignExport,
    ForeignLinkPlan,
};

#[cfg(coverage)]
#[doc(hidden)]
pub mod native_runtime_coverage {
    pub use super::native_runtime::aura_direct_tag_value_type;
    pub use super::native_runtime::DirectScalarKind;
    pub use super::native_runtime::DIRECT_VALUE_LIVE_COUNT;
    pub use super::native_runtime::{
        aura_direct_arg_buffer_new, aura_direct_arg_buffer_store_owned,
        aura_direct_array_assign_in_place, aura_direct_array_assign_words_in_place,
        aura_direct_array_binary, aura_direct_array_cast, aura_direct_array_choose,
        aura_direct_array_clone, aura_direct_array_compare, aura_direct_array_dot,
        aura_direct_array_fill_in_place, aura_direct_array_from_vec, aura_direct_array_full,
        aura_direct_array_get, aura_direct_array_index, aura_direct_array_len,
        aura_direct_array_map, aura_direct_array_mask_reduce, aura_direct_array_matmul,
        aura_direct_array_pairwise, aura_direct_array_reduce, aura_direct_array_reduce_axis,
        aura_direct_array_relayout, aura_direct_array_reshape, aura_direct_array_select,
        aura_direct_array_select_words, aura_direct_array_set_in_place,
        aura_direct_array_set_index_in_place, aura_direct_array_shape, aura_direct_array_slice,
        aura_direct_array_unary, aura_direct_array_update_words_in_place, aura_direct_array_zeros,
        aura_direct_binary_value, aura_direct_binary_value_at, aura_direct_box_bool,
        aura_direct_box_f64, aura_direct_box_i32, aura_direct_box_i64, aura_direct_box_u64,
        aura_direct_cast_float_to_integer, aura_direct_cast_integer_to_float,
        aura_direct_cast_integer_to_integer, aura_direct_cast_value, aura_direct_channel_new,
        aura_direct_channel_recv, aura_direct_channel_send_timeout_value,
        aura_direct_channel_try_send, aura_direct_close_value, aura_direct_compare_str_literal,
        aura_direct_compare_values, aura_direct_coverage_clone_value,
        aura_direct_coverage_share_value, aura_direct_duration_from_i64,
        aura_direct_duration_literal, aura_direct_duration_to_float, aura_direct_enum_variant,
        aura_direct_file_close, aura_direct_file_flush, aura_direct_file_read_all,
        aura_direct_file_write_all, aura_direct_fs_append_string, aura_direct_fs_create,
        aura_direct_fs_create_dir, aura_direct_fs_open, aura_direct_fs_read_dir,
        aura_direct_function_default_binder, aura_direct_function_thunk,
        aura_direct_function_value, aura_direct_http_listener_accept,
        aura_direct_http_listener_close, aura_direct_http_listener_local_addr,
        aura_direct_instance_get_field, aura_direct_instance_new, aura_direct_integer_to_float,
        aura_direct_integer_width_binary, aura_direct_io_flush, aura_direct_io_write,
        aura_direct_map_clear_in_place, aura_direct_map_contains_key, aura_direct_map_empty,
        aura_direct_map_extend_in_place, aura_direct_map_get, aura_direct_map_index,
        aura_direct_map_is_empty, aura_direct_map_items, aura_direct_map_keys, aura_direct_map_len,
        aura_direct_map_remove_in_place, aura_direct_map_set_in_place,
        aura_direct_map_set_index_in_place, aura_direct_map_values, aura_direct_monotonic_time_ms,
        aura_direct_net_connect, aura_direct_net_http_listen, aura_direct_net_listen,
        aura_direct_net_udp_bind, aura_direct_net_unix_connect, aura_direct_net_unix_listen,
        aura_direct_net_websocket_connect, aura_direct_net_websocket_listen,
        aura_direct_process_child_close, aura_direct_process_child_stderr,
        aura_direct_process_child_stdin, aura_direct_process_child_stdout,
        aura_direct_process_child_wait, aura_direct_process_child_wait_ok,
        aura_direct_process_child_wait_or_none, aura_direct_process_completed_check,
        aura_direct_process_completed_status, aura_direct_process_completed_stderr,
        aura_direct_process_completed_stderr_bytes, aura_direct_process_completed_stdout,
        aura_direct_process_completed_stdout_bytes, aura_direct_process_completed_success,
        aura_direct_process_null, aura_direct_process_pipe, aura_direct_process_pipe_close,
        aura_direct_process_pipe_flush, aura_direct_process_pipe_read_all,
        aura_direct_process_pipe_read_bytes, aura_direct_process_pipe_write_all,
        aura_direct_process_pipe_write_bytes, aura_direct_process_run, aura_direct_process_start,
        aura_direct_random_secure_bytes, aura_direct_random_secure_int, aura_direct_release_value,
        aura_direct_rng_new, aura_direct_rng_next_float, aura_direct_rng_next_int,
        aura_direct_rng_shuffle, aura_direct_select, aura_direct_set_contains,
        aura_direct_set_empty, aura_direct_set_index_option, aura_direct_set_insert_in_place,
        aura_direct_set_is_empty, aura_direct_set_len, aura_direct_sleep_ms,
        aura_direct_sleep_value, aura_direct_sleep_value_void, aura_direct_string_byte_len,
        aura_direct_string_len, aura_direct_string_literal, aura_direct_string_slice,
        aura_direct_tcp_listener_accept, aura_direct_tcp_listener_close,
        aura_direct_tcp_listener_local_addr, aura_direct_tcp_stream_close,
        aura_direct_tcp_stream_flush, aura_direct_tcp_stream_local_addr,
        aura_direct_tcp_stream_peer_addr, aura_direct_tcp_stream_read_all,
        aura_direct_tcp_stream_read_exact, aura_direct_tcp_stream_set_nodelay,
        aura_direct_tcp_stream_shutdown_read, aura_direct_tcp_stream_shutdown_write,
        aura_direct_tcp_stream_write_all, aura_direct_tcp_stream_write_bytes,
        aura_direct_tuple_element, aura_direct_tuple_new, aura_direct_tuple_take_element,
        aura_direct_udp_datagram_address, aura_direct_udp_datagram_bytes,
        aura_direct_udp_datagram_text, aura_direct_udp_socket_close,
        aura_direct_udp_socket_local_addr, aura_direct_udp_socket_recv,
        aura_direct_udp_socket_recv_from, aura_direct_udp_socket_send_bytes,
        aura_direct_unary_value, aura_direct_unary_value_at, aura_direct_unbox_bool,
        aura_direct_unbox_f64, aura_direct_unbox_i64, aura_direct_unbox_int64,
        aura_direct_unbox_u64, aura_direct_union_inject, aura_direct_union_inject_copy,
        aura_direct_unix_listener_accept, aura_direct_unix_listener_close,
        aura_direct_unix_stream_close, aura_direct_unix_stream_read_exact,
        aura_direct_unix_stream_write_all, aura_direct_value_as_condition,
        aura_direct_variant_payload, aura_direct_vec_clear_in_place, aura_direct_vec_contains,
        aura_direct_vec_empty, aura_direct_vec_extend_in_place, aura_direct_vec_get,
        aura_direct_vec_index, aura_direct_vec_index_option, aura_direct_vec_index_scalar,
        aura_direct_vec_insert_in_place, aura_direct_vec_is_empty, aura_direct_vec_len,
        aura_direct_vec_push_in_place, aura_direct_vec_reverse_in_place,
        aura_direct_vec_set_in_place, aura_direct_vec_set_index_in_place, aura_direct_vec_slice,
        aura_direct_vec_span, aura_direct_vec_swap_in_place, aura_direct_vec_take_index_in_place,
        aura_direct_wait_all, aura_direct_wait_all_timeout_value, aura_direct_wait_any,
        aura_direct_wait_any_timeout_value, aura_direct_websocket_close,
        aura_direct_websocket_listener_accept, aura_direct_websocket_listener_local_addr,
        aura_direct_websocket_recv_bytes, aura_direct_websocket_recv_text,
        aura_direct_websocket_send_bytes, aura_direct_websocket_send_text, aura_direct_yield_now,
        aura_host_sys_args, OpaqueValue,
    };
    pub use super::native_runtime::{
        aura_direct_format_value, aura_direct_instance_empty, aura_direct_register_display,
        aura_direct_stringify_value,
    };
}

pub mod const_eval;

pub fn parse_source(source: &str) -> Result<ast::Module> {
    parser::parse(source)
}

pub fn check_source(source: &str) -> Result<Program> {
    let module = parse_source(source)?;
    reject_source_only_ffi(&module)?;
    let program = check_module_with_builtin_imports(module)?;
    if program.type_definitions.uses_raw_pointer.get() {
        return Err(Diagnostic::coded(
            "AU2084",
            "typed raw pointers require a manifest-rooted package with allow_ffi = true",
        ));
    }
    Ok(program)
}

fn reject_source_only_ffi(module: &ast::Module) -> Result<()> {
    if module.uses_ffi() {
        return Err(Diagnostic::coded(
            "AU2999",
            "FFI declarations require a manifest-rooted Aura package; add `Aura.toml` with `[package] allow_ffi = true` and use a path-based compiler API",
        ));
    }
    Ok(())
}

pub fn run_source(source: &str) -> Result<RunOutput> {
    let program = check_source(source)?;
    let mir = mir::lower_implicit(&program);
    run_mir(&mir)
}

pub fn run_source_with_stdout_sink(source: &str, stdout_sink: StdoutSink) -> Result<RunOutput> {
    let program = check_source(source)?;
    let mir = mir::lower_implicit(&program);
    run_mir_with_stdout_sink(&mir, Some(stdout_sink))
}

pub fn run_path_with_source(path: &Path, source: &str) -> Result<RunOutput> {
    let program = check_path_with_source(path, source)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_trusted(&mir)
}

pub fn run_path_with_source_and_stdout_sink(
    path: &Path,
    source: &str,
    stdout_sink: StdoutSink,
) -> Result<RunOutput> {
    let program = check_path_with_source(path, source)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_with_stdout_sink_trusted(&mir, Some(stdout_sink))
}

pub fn run_path_with_source_and_stdout_sink_and_program_args(
    path: &Path,
    source: &str,
    stdout_sink: StdoutSink,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    let program = check_path_with_source(path, source)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_with_stdout_sink_and_program_args_trusted(
        &mir,
        Some(stdout_sink),
        program_args,
    )
}

pub fn lower_source_to_mir(source: &str) -> Result<MirModule> {
    let program = check_source(source)?;
    Ok(lower_to_mir(&program))
}

fn builtin_imports(module: &ast::Module) -> Result<BTreeMap<String, ImportedBinding>> {
    builtin_imports_with(module, true)
}

/// Binds `module`'s builtin imports. Without `with_source_parts`, each
/// module binds its host part only, as the Aura-source parts themselves
/// import it.
fn builtin_imports_with(
    module: &ast::Module,
    with_source_parts: bool,
) -> Result<BTreeMap<String, ImportedBinding>> {
    let mut bindings = BTreeMap::new();
    for import in &module.imports {
        match &import.kind {
            ImportKind::Module { path, alias } => {
                let namespace = if with_source_parts {
                    builtin_sources::importable_builtin_namespace(path)
                } else {
                    builtin_modules::builtin_module_namespace(path).map(Into::into)
                };
                if let Some(namespace) = namespace {
                    if let Some(alias) = alias {
                        insert_aliased_namespace_import(
                            &mut bindings,
                            alias,
                            namespace,
                            import.span,
                        )?;
                    } else {
                        insert_namespace_import(&mut bindings, path, namespace, import.span)?;
                    }
                }
            }
            ImportKind::From { module_path, names } => {
                if builtin_modules::builtin_module_namespace(module_path).is_some() {
                    for imported_name in names {
                        let binding = builtin_modules::builtin_imported_binding(
                            module_path,
                            &imported_name.name,
                            import.span,
                        )?;
                        let local_name =
                            imported_name.alias.as_ref().unwrap_or(&imported_name.name);
                        if bindings.insert(local_name.clone(), binding).is_some() {
                            return Err(Diagnostic::at(
                                imported_name.span,
                                format!("duplicate import binding `{}`", local_name),
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(bindings)
}

/// Says why a name of a local module was looked for in the standard library,
/// where `error` is about a module in `unread`.
fn explain_unread_modules(error: Diagnostic, unread: &[(String, PathBuf)]) -> Diagnostic {
    let named = unread.iter().find(|(module, _)| {
        error.message.contains(&format!("module `{module}`"))
            || error.message.contains(&format!("`{module}."))
    });
    let Some((module, file)) = named else {
        return error;
    };
    let file = file.file_name().unwrap_or(file.as_os_str());
    error.with_help(format!(
        "`{module}` is a module of the standard library, so the import does not read the local file `{}`; rename the file to import it",
        file.to_string_lossy()
    ))
}

fn check_module_with_builtin_imports(module: ast::Module) -> Result<Program> {
    let imported_bindings = builtin_imports(&module)?;
    let module_registry =
        builtin_sources::builtin_registry(&builtin_sources::imported_source_parts(&module));
    let mut program = sema::check_with_context(
        module,
        ModuleContext {
            module_name: "<main>".to_string(),
            imported_bindings,
            module_registry,
            is_entry_module: true,
        },
    )?;
    const_eval::evaluate(&mut program)?;
    Ok(program)
}

pub fn lower_path_with_source_to_mir(path: &Path, source: &str) -> Result<MirModule> {
    let program = check_path_with_source(path, source)?;
    Ok(lower_to_mir(&program))
}

/// Proves the checks of the program at `path` with an SMT solver
/// (`aura verify`).
pub fn verify_path(path: &Path, options: &verify::Options) -> Result<verify::Report> {
    verify_file(path, None, options)
}

/// `verify_path` for source text that stands in for the file at `path`.
pub fn verify_path_with_source(
    path: &Path,
    source: &str,
    options: &verify::Options,
) -> Result<verify::Report> {
    verify_file(path, Some(source), options)
}

fn verify_file(
    path: &Path,
    source: Option<&str>,
    options: &verify::Options,
) -> Result<verify::Report> {
    let mut loader = ModuleLoader::new_with_source(path, source)?;
    loader.verifying = true;
    let _config = loader.package_config();
    let program = loader.load_program_internal(path, source)?;
    loader.write_lockfile()?;
    verify_program(&program, options)
}

/// Lowers `path` for a native build as [`lower_path_to_mir`] does, or with
/// source locations for a `debug` build, and removes each check `aura
/// verify` proves cannot fail: element bounds, integer overflow and
/// divisors, and `assert`s and clause checks. Returns the module and how
/// many checks of each kind it removed.
pub fn lower_path_to_mir_with_proved_checks(
    path: &Path,
    source: Option<&str>,
    debug: bool,
    options: &verify::Options,
) -> Result<(MirModule, mir::ProvedChecks)> {
    let program = match source {
        Some(source) => check_path_with_source(path, source)?,
        None => check_path(path)?,
    };
    lower_program_to_mir_with_proved_checks(&program, debug, options)
}

pub fn lower_program_to_mir_with_proved_checks(
    program: &Program,
    debug: bool,
    options: &verify::Options,
) -> Result<(MirModule, mir::ProvedChecks)> {
    let options = verify::Options {
        prove_sites: true,
        sites_only: true,
        ..options.clone()
    };
    mir::lower_with_proved_checks(program, debug, |module| {
        match verify::verify_module(program, module, &options) {
            Ok(report) => Ok(report.proved_sites),
            Err(error) if error.code == "AU4035" => Ok(BTreeSet::new()),
            Err(error) => Err(error),
        }
    })
}

/// The builtin modules whose Aura-source part `aura verify --std` proves.
pub fn std_source_modules() -> Vec<&'static str> {
    builtin_sources::source_module_names()
}

/// The Aura source of builtin module `name`, as `std/<name>.au` holds it.
pub fn std_module_source(name: &str) -> Option<&'static str> {
    builtin_sources::module_source(name)
}

/// Proves the Aura-source part of builtin module `name` against its own
/// contracts (`aura verify --std`, ADR-0238). `None` when the module has no
/// Aura-source part.
pub fn verify_std_module(name: &str, options: &verify::Options) -> Option<Result<verify::Report>> {
    let mut program = builtin_sources::checked_source_program(name)?;
    Some(
        const_eval::evaluate(&mut program)
            .and_then(|()| verify::with_std_module(name, || verify_program(&program, options))),
    )
}

pub fn verify_program(program: &Program, options: &verify::Options) -> Result<verify::Report> {
    let module = mir::lower_for_verification(program);
    verify::verify_module(program, &module, options)
}

/// Parse a file's selected declarations, resolving only imports needed by its guards.
pub fn parse_path_with_source(path: &Path, source: &str) -> Result<ast::Module> {
    let mut loader = ModuleLoader::new_with_source(path, Some(source))?;
    let _config = loader.package_config();
    let path = absolutize(path);
    loader.stack.push(path.clone());
    let declaration_module = loader.freestanding;
    parser::parse_for_path(source, &mut loader, &path, declaration_module)
}

pub fn check_path(path: &Path) -> Result<Program> {
    let mut loader = ModuleLoader::new(path)?;
    let program = loader.load_program(path)?;
    loader.write_lockfile()?;
    Ok(program)
}

/// Finds the first error in the program at `path`, or in `source` in its
/// place. Quicker than `check_path`: it gives no program to build.
pub fn check_path_for_errors(path: &Path, source: Option<&str>) -> Result<()> {
    let mut loader = ModuleLoader::new_with_source(path, source)?;
    loader.checked_for = sema::CheckedFor::Errors;
    match source {
        Some(source) => loader.load_program_with_source(path, source)?,
        None => loader.load_program(path)?,
    };
    loader.write_lockfile()
}

pub fn check_path_with_source(path: &Path, source: &str) -> Result<Program> {
    check_path_with_source_inner(path, source, true)
}

/// The program in `source` as an editor asks about it: as written, without
/// the forms a build runs.
pub(crate) fn check_editor_source(path: &Path, source: &str) -> Result<Program> {
    let mut loader = ModuleLoader::new_with_source(path, Some(source))?;
    loader.checked_for = sema::CheckedFor::Errors;
    loader.load_program_with_source(path, source)
}

#[cfg(test)]
fn check_path_with_source_without_lockfile(path: &Path, source: &str) -> Result<Program> {
    check_path_with_source_without_lockfile_profile(
        path,
        source,
        current_build_config().freestanding,
    )
}

pub(crate) fn check_path_with_source_without_lockfile_profile(
    path: &Path,
    source: &str,
    freestanding: bool,
) -> Result<Program> {
    let _target = if freestanding {
        enter_freestanding_build_config()
    } else {
        None
    };
    let mut loader = ModuleLoader::new_with_source(path, Some(source))?;
    loader.freestanding = freestanding;
    loader.load_program_with_source(path, source)
}

/// Use the active freestanding target, or the bare triple for the selected architecture.
pub(crate) fn enter_freestanding_build_config() -> Option<build_config::BuildConfigGuard> {
    let current = current_build_config();
    let target = freestanding_check_target().or_else(|| {
        FreestandingTarget::ALL
            .into_iter()
            .find(|target| target.arch() == current.arch)
    })?;
    if current.target == target.name() {
        return None;
    }
    let mut bare = BuildConfig::for_target(target.name(), current.debug)?;
    bare.cfg = current.cfg;
    Some(bare.enter())
}

/// Loads a freestanding program with the same package and FFI checks as a hosted build.
pub fn check_freestanding_path(path: &Path, source: Option<&str>) -> Result<Program> {
    let _target = enter_freestanding_build_config();
    let mut loader = ModuleLoader::new_with_source(path, source)?;
    loader.freestanding = true;
    let _config = loader.package_config();
    let program = loader.load_program_internal(path, source)?;
    loader.write_lockfile()?;
    Ok(Rc::unwrap_or_clone(program))
}

thread_local! {
    static SOURCE_OVERLAYS: std::cell::RefCell<HashMap<PathBuf, String>> =
        std::cell::RefCell::new(HashMap::new());
    static SOURCE_READS: std::cell::RefCell<Option<BTreeSet<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `operation` with in-memory text standing in for the named source
/// files. An editor uses this to check a file against the unsaved buffers of
/// the modules it imports. The overlays apply to the current thread and end
/// when `operation` returns. Source passed directly for the checked file
/// still takes precedence over an overlay for that file.
pub fn with_source_overlays<T>(
    overlays: impl IntoIterator<Item = (PathBuf, String)>,
    operation: impl FnOnce() -> T,
) -> T {
    struct Restore(HashMap<PathBuf, String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = std::mem::take(&mut self.0);
            SOURCE_OVERLAYS.with(|current| *current.borrow_mut() = previous);
        }
    }
    let overlays = overlays
        .into_iter()
        .map(|(path, source)| (absolutize(&path), source))
        .collect();
    let _restore = Restore(SOURCE_OVERLAYS.with(|current| current.replace(overlays)));
    operation()
}

/// Runs `operation` and returns the source files it read, as absolute paths.
pub(crate) fn with_source_reads<T>(operation: impl FnOnce() -> T) -> (T, BTreeSet<PathBuf>) {
    struct Restore(Option<Option<BTreeSet<PathBuf>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                SOURCE_READS.with(|reads| *reads.borrow_mut() = previous);
            }
        }
    }
    let mut restore = Restore(Some(
        SOURCE_READS.with(|reads| reads.replace(Some(BTreeSet::new()))),
    ));
    let result = operation();
    let previous = restore.0.take().unwrap_or_default();
    let reads = SOURCE_READS.with(|reads| reads.replace(previous));
    (result, reads.unwrap_or_default())
}

fn record_source_read(path: &Path) {
    SOURCE_READS.with(|reads| {
        if let Some(reads) = reads.borrow_mut().as_mut() {
            reads.insert(absolutize(path));
        }
    });
}

/// Reads a source file, preferring an active overlay for the same file.
pub(crate) fn read_source_file(path: &Path) -> std::io::Result<String> {
    record_source_read(path);
    let overlay = SOURCE_OVERLAYS.with(|overlays| {
        let overlays = overlays.borrow();
        if overlays.is_empty() {
            None
        } else {
            overlays.get(&absolutize(path)).cloned()
        }
    });
    match overlay {
        Some(source) => Ok(source),
        None => fs::read_to_string(path),
    }
}

fn check_path_with_source_inner(
    path: &Path,
    source: &str,
    write_lockfile: bool,
) -> Result<Program> {
    let mut loader = ModuleLoader::new_with_source(path, Some(source))?;
    let program = loader.load_program_with_source(path, source)?;
    if write_lockfile {
        loader.write_lockfile()?;
    }
    Ok(program)
}

pub fn run_path(path: &Path) -> Result<RunOutput> {
    let program = check_path(path)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_trusted(&mir)
}

pub fn run_path_with_stdout_sink(path: &Path, stdout_sink: StdoutSink) -> Result<RunOutput> {
    let program = check_path(path)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_with_stdout_sink_trusted(&mir, Some(stdout_sink))
}

pub fn run_path_with_stdout_sink_and_program_args(
    path: &Path,
    stdout_sink: StdoutSink,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    run_path_entry_with_stdout_sink_and_program_args(path, None, Some(stdout_sink), program_args)
}

/// Runs one parameterless top-level entry from a manifest-checked path.
///
/// Unlike the arbitrary-MIR execution APIs, this path-based API may execute
/// FFI because package loading has already enforced the root opt-in and
/// dependency-report contract before MIR is lowered.
pub fn run_path_entry_with_stdout_sink_and_program_args(
    path: &Path,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    let program = check_path(path)?;
    let mir = mir::lower_implicit(&program);
    mir_runtime::run_lowered_entry(&mir, entry, stdout_sink, program_args)
}

/// Runs one parameterless entry from a previously path-checked MIR module.
///
/// This is the reusable form of [`run_path_entry_with_stdout_sink_and_program_args`]:
/// package loading and semantic checking happen once, while multiple entries
/// may execute through the same trusted module.
pub fn run_checked_mir_entry_with_stdout_sink_and_program_args(
    module: &CheckedMirModule,
    entry: Option<&str>,
    stdout_sink: Option<StdoutSink>,
    program_args: Vec<String>,
) -> Result<RunOutput> {
    mir_runtime::run_lowered_entry(&module.0, entry, stdout_sink, program_args)
}

/// Loads, manifest-checks, semantically checks, and lowers a path into opaque
/// MIR that is eligible for repeated trusted entry execution.
pub fn lower_path_to_checked_mir(path: &Path) -> Result<CheckedMirModule> {
    let program = check_path(path)?;
    CheckedMirModule::validated(mir::lower_implicit(&program))
}

pub fn lower_path_to_mir(path: &Path) -> Result<MirModule> {
    let program = check_path(path)?;
    Ok(lower_to_mir(&program))
}

/// Lowers `path` as [`lower_path_to_mir`] does, with the statement source
/// locations a debug build's line table needs.
pub fn lower_path_to_mir_with_source_locations(path: &Path) -> Result<MirModule> {
    let program = check_path(path)?;
    Ok(mir::lower_with_source_locations(&program))
}

/// Lowers `source` for `path` as [`lower_path_with_source_to_mir`] does,
/// with the statement source locations a debug build's line table needs.
pub fn lower_path_with_source_to_mir_with_source_locations(
    path: &Path,
    source: &str,
) -> Result<MirModule> {
    let program = check_path_with_source(path, source)?;
    Ok(mir::lower_with_source_locations(&program))
}

pub fn update_git_dependencies_in_working_dir(
    path: &Path,
    target_package: Option<&str>,
) -> Result<DependencyUpdateResult> {
    package::update_git_dependencies_in_working_dir(path, target_package)
}

struct LoadedModule {
    program: Rc<Program>,
    /// The namespace each import path gives this module. Every importer
    /// shares the one built for the first import.
    exports: RefCell<BTreeMap<String, SharedNamespace>>,
}

impl LoadedModule {
    fn new(program: Rc<Program>) -> Self {
        Self {
            program,
            exports: RefCell::default(),
        }
    }

    fn namespace(&self, path: &[String]) -> SharedNamespace {
        self.exports
            .borrow_mut()
            .entry(path.join("."))
            .or_insert_with(|| exported_namespace(path, &self.program).into())
            .clone()
    }
}

/// The builtin part of the module registry and the inputs that decide it.
struct BuiltinRegistry {
    source_parts: BTreeSet<String>,
    config: BuildConfig,
    namespaces: BTreeMap<String, SharedNamespace>,
}

struct ModuleLoader {
    diagnostics: Option<semantic_diagnostics::Reports>,
    verifying: bool,
    freestanding: bool,
    checked_for: sema::CheckedFor,
    package_root: PathBuf,
    package_graph: Option<PackageGraph>,
    cache: HashMap<PathBuf, LoadedModule>,
    stack: Vec<PathBuf>,
    /// The builtin modules with an Aura-source part that a loaded module
    /// imports, so the registry must carry those parts.
    source_parts: BTreeSet<String>,
    builtin_registry: RefCell<Option<BuiltinRegistry>>,
}

impl ModuleLoader {
    fn new(entry_path: &Path) -> Result<Self> {
        Self::new_with_source(entry_path, None)
    }

    fn new_with_source(entry_path: &Path, source_override: Option<&str>) -> Result<Self> {
        let absolute_entry = absolutize(entry_path);
        let package_graph = PackageGraph::discover_for_entry(&absolute_entry)?;
        let package_root = if let Some(graph) = &package_graph {
            graph.root_source_root.clone()
        } else {
            infer_package_root(&absolute_entry, source_override)?
        };
        Ok(Self {
            diagnostics: None,
            verifying: false,
            freestanding: current_build_config().freestanding,
            checked_for: sema::CheckedFor::Build,
            package_root,
            package_graph,
            cache: HashMap::new(),
            stack: Vec::new(),
            source_parts: BTreeSet::new(),
            builtin_registry: RefCell::default(),
        })
    }

    fn package_config(&self) -> Option<build_config::BuildConfigGuard> {
        if !self.stack.is_empty() {
            return None;
        }
        let defaults = self.package_graph.as_ref()?.entry_cfg();
        (!defaults.is_empty()).then(|| current_build_config().with_manifest(defaults).enter())
    }

    fn load_program(&mut self, path: &Path) -> Result<Program> {
        let _config = self.package_config();
        self.load_program_internal(path, None)
            .map(Rc::unwrap_or_clone)
    }

    fn load_program_with_source(&mut self, path: &Path, source: &str) -> Result<Program> {
        let _config = self.package_config();
        self.load_program_internal(path, Some(source))
            .map(Rc::unwrap_or_clone)
    }

    fn load_program_internal(
        &mut self,
        path: &Path,
        source_override: Option<&str>,
    ) -> Result<Rc<Program>> {
        let path = absolutize(path);
        if let Some(loaded) = self.cache.get(&path) {
            return Ok(Rc::clone(&loaded.program));
        }
        if self.stack.contains(&path) {
            return Err(Diagnostic::new(format!(
                "cyclic import involving `{}`",
                path.display()
            )));
        }

        self.stack.push(path.clone());
        let is_entry_module = self.stack.len() == 1;

        let source = if let Some(source) = source_override {
            source.to_string()
        } else {
            read_source_file(&path).map_err(|error| {
                Diagnostic::new(format!("failed to read `{}`: {}", path.display(), error))
            })?
        };
        let display_path = path.display().to_string();
        let declaration_module = self.freestanding || !is_entry_module;
        let mut poisoned = BTreeSet::new();
        let mut failed_locals = Vec::new();
        let mut syntax_failure = None;
        let module = if let Some(limit) = self.diagnostics.as_ref().map(|reports| reports.limit) {
            let (module, errors) = parser::parse_for_path_recovering(
                &source,
                Some((self, &path)),
                declaration_module,
                limit,
            );
            for (span, name) in parser::failed_bindings(&source, &errors) {
                let line = source.lines().nth(span.line - 1).unwrap_or_default();
                let indent = line.len() - line.trim_start().len();
                if indent == 0 {
                    poisoned.insert(name);
                    continue;
                }
                // Only later statements within the same suite can read a
                // failed local. The same spelling elsewhere is independent.
                let end = source
                    .lines()
                    .enumerate()
                    .skip(span.line)
                    .find(|(_, text)| {
                        let trimmed = text.trim_start();
                        !trimmed.is_empty()
                            && !trimmed.starts_with('#')
                            && text.len() - trimmed.len() < indent
                    })
                    .map_or(usize::MAX, |(index, _)| index + 1);
                failed_locals.push((span.line + 1..end, name));
            }
            let reports = self.diagnostics.as_mut().unwrap();
            for error in &errors {
                reports.push(error.clone(), &path, &source);
            }
            syntax_failure = errors
                .into_iter()
                .next()
                .map(|error| error.with_render_context(display_path.clone(), source.clone()));
            match module {
                Some(module) => module,
                None => return Err(syntax_failure.expect("failed parsing has a diagnostic")),
            }
        } else {
            parser::parse_for_path(&source, self, &path, declaration_module).map_err(|error| {
                if error.render_path.is_some() {
                    error
                } else {
                    error.with_render_context(display_path.clone(), source.clone())
                }
            })?
        };
        if self.verifying {
            if let Some(span) = module.asm_span {
                return Err(
                    verify::assembly_boundary(span).with_render_context(display_path, source)
                );
            }
        }
        if module.uses_ffi() {
            match &self.package_graph {
                Some(graph) => graph.ensure_ffi_allowed_for_path(&path)?,
                None => {
                    return Err(Diagnostic::coded(
                        "AU2999",
                        format!(
                            "FFI declarations in `{}` require an Aura package manifest; add `Aura.toml` with `[package] allow_ffi = true`",
                            path.display()
                        ),
                    ));
                }
            }
        }
        let module_name = self.module_name_for_path(&path);
        let unread = self.unread_local_modules(&module, &path);
        let imported_bindings = if self.diagnostics.is_some() {
            self.collect_imports(&module, &path, &source, &mut poisoned)
        } else {
            self.resolve_imports(&module, &path)
                .map_err(|error| explain_unread_modules(error, &unread))?
        };
        let context = ModuleContext {
            module_name,
            imported_bindings,
            module_registry: self.build_module_registry(),
            is_entry_module,
        };
        let program = if let Some(reports) = &mut self.diagnostics {
            let mut errors = Vec::new();
            let result = sema::diagnostics::collect(
                module,
                context,
                self.freestanding,
                poisoned,
                failed_locals,
                &mut errors,
                reports.limit,
            );
            for error in errors {
                reports.push(explain_unread_modules(error, &unread), &path, &source);
            }
            result
        } else {
            sema::check_with_profile(module, context, self.freestanding, self.checked_for)
        }
        .map_err(|error| explain_unread_modules(error, &unread))
        .map_err(|error| error.with_render_context(display_path, source.clone()))?;
        // A recovered module can contribute local errors. Publishing its
        // partial namespace would turn dropped declarations into bogus
        // missing members at each import site.
        if let Some(error) = syntax_failure {
            return Err(error);
        }
        let mut program = program;
        if program.type_definitions.uses_raw_pointer.get() {
            match &self.package_graph {
                Some(graph) => graph.ensure_ffi_allowed_for_path(&path)?,
                None => return Err(Diagnostic::coded(
                    "AU2084",
                    "typed raw pointers require a manifest-rooted package with allow_ffi = true",
                )),
            }
        }
        // A check imports the prelude when the module needs it. The modules
        // that import this one build its calls, so they need it as well.
        if program
            .module_registry
            .get("prelude")
            .is_some_and(|prelude| !prelude.trait_impls.is_empty())
        {
            self.source_parts.insert("prelude".to_string());
        }
        self.qualify_program_imported_modules(&path, &mut program);
        program.source_path = Some(path.display().to_string());

        let mut program = Rc::new(program);
        self.cache
            .insert(path.clone(), LoadedModule::new(Rc::clone(&program)));
        if is_entry_module && self.diagnostics.is_none() {
            self.prepare_entry(&path, Rc::make_mut(&mut program))?;
            self.cache
                .insert(path.clone(), LoadedModule::new(Rc::clone(&program)));
        }
        self.stack.pop();
        Ok(program)
    }

    fn prepare_entry(&self, path: &Path, program: &mut Program) -> Result<()> {
        if let Some(graph) = &self.package_graph {
            program.foreign_link = graph.foreign_link_plan();
        }
        program.constant_init_plan =
            self.build_constant_init_plan(path, &mut |import, dependency| {
                if import != path {
                    inline_asm::append_module(dependency, &mut program.foreign_link);
                }
            })?;
        const_eval::evaluate(program)
    }

    fn build_constant_init_plan(
        &self,
        entry_path: &Path,
        visit_module: &mut dyn FnMut(&Path, &Program),
    ) -> Result<Vec<sema::ConstantInfo>> {
        fn visit(
            loader: &ModuleLoader,
            path: &Path,
            imported: bool,
            visited: &mut BTreeSet<PathBuf>,
            plan: &mut Vec<sema::ConstantInfo>,
            visit_module: &mut dyn FnMut(&Path, &Program),
        ) -> Result<()> {
            let path = absolutize(path);
            if !visited.insert(path.clone()) {
                return Ok(());
            }
            let loaded = loader.cache.get(&path).ok_or_else(|| {
                Diagnostic::new(format!(
                    "module constant initialization plan is missing loaded module `{}`",
                    path.display()
                ))
            })?;
            for import in &loaded.program.module.imports {
                let (module_path, selected_names) = match &import.kind {
                    ImportKind::From { module_path, names } => (module_path, Some(names)),
                    ImportKind::Module { path, .. } => (path, None),
                };
                if let Some(namespace) = builtin_modules::builtin_module_namespace(module_path) {
                    if let Some(names) = selected_names {
                        plan.extend(names.iter().filter_map(|imported| {
                            namespace.constants.get(&imported.name).cloned()
                        }));
                    } else {
                        plan.extend(namespace.all_constants.into_values());
                    }
                    continue;
                }
                let dependency = loader.resolve_import_path(&path, module_path)?;
                visit(loader, &dependency, true, visited, plan, visit_module)?;
            }
            visit_module(&path, &loaded.program);
            let mut local = loaded
                .program
                .constants
                .values()
                .filter(|constant| constant.module_name == loaded.program.module_name)
                .map(|constant| {
                    // A dependency's initializer and every read must agree on
                    // the module-qualified nominal types in its signature.
                    if imported {
                        qualify_constant_info_for_export(&loaded.program, constant)
                    } else {
                        constant.clone()
                    }
                })
                .collect::<Vec<_>>();
            local.sort_by_key(|constant| (constant.decl.span.line, constant.decl.span.column));
            plan.extend(local);
            Ok(())
        }

        let mut visited = BTreeSet::new();
        let mut plan = Vec::new();
        visit(
            self,
            entry_path,
            false,
            &mut visited,
            &mut plan,
            visit_module,
        )?;
        let mut seen = BTreeSet::new();
        plan.retain(|constant| {
            seen.insert((constant.module_name.clone(), constant.decl.name.clone()))
        });
        Ok(plan)
    }

    fn resolve_imports(
        &mut self,
        module: &ast::Module,
        current_path: &Path,
    ) -> Result<BTreeMap<String, ImportedBinding>> {
        let mut bindings = BTreeMap::new();
        self.resolve_import_set(&module.imports, current_path, &mut bindings)?;
        Ok(bindings)
    }

    fn resolve_import_set(
        &mut self,
        imports: &[ast::ImportDecl],
        current_path: &Path,
        bindings: &mut BTreeMap<String, ImportedBinding>,
    ) -> Result<()> {
        let config = current_build_config();
        for import in imports {
            if config.arch == "wasm32" {
                let path = match &import.kind {
                    ImportKind::From { module_path, .. } => module_path,
                    ImportKind::Module { path, .. } => path,
                };
                let root = path[0].as_str();
                if builtin_modules::is_builtin_root_module(root)
                    && !matches!(root, "build" | "math")
                    && !(config.os == "wasi" && matches!(root, "fs" | "sys"))
                {
                    return Err(Diagnostic::coded_at(
                        "AU3100",
                        import.span,
                        format!("module {root} is unavailable on {}", config.target),
                    )
                    .with_help("remove the import or build for a native target"));
                }
            }
            match &import.kind {
                ImportKind::From { module_path, names } => {
                    if builtin_modules::builtin_module_namespace(module_path).is_some() {
                        if builtin_sources::needs_registry_entry(module_path) {
                            self.source_parts.insert(module_path[0].clone());
                        }
                        for imported_name in names {
                            let binding = builtin_modules::builtin_imported_binding(
                                module_path,
                                &imported_name.name,
                                import.span,
                            )?;
                            let local_name =
                                imported_name.alias.as_ref().unwrap_or(&imported_name.name);
                            if bindings.insert(local_name.clone(), binding).is_some() {
                                return Err(Diagnostic::at(
                                    imported_name.span,
                                    format!("duplicate import binding `{}`", local_name),
                                ));
                            }
                        }
                        continue;
                    }
                    let imported =
                        self.load_imported_module(current_path, module_path, import.span)?;
                    for imported_name in names {
                        let binding =
                            exported_binding(&imported, &imported_name.name).ok_or_else(|| {
                                let logical_name = module_path.join(".");
                                if local_item_exists(&imported, &imported_name.name) {
                                    Diagnostic::at(
                                        imported_name.span,
                                        format!(
                                            "item `{}` is private in module `{}`",
                                            imported_name.name, logical_name
                                        ),
                                    )
                                } else {
                                    Diagnostic::at(
                                        imported_name.span,
                                        format!(
                                            "module `{}` has no export named `{}`",
                                            logical_name, imported_name.name
                                        ),
                                    )
                                }
                            })?;
                        let local_name =
                            imported_name.alias.as_ref().unwrap_or(&imported_name.name);
                        if bindings.insert(local_name.clone(), binding).is_some() {
                            return Err(Diagnostic::at(
                                imported_name.span,
                                format!("duplicate import binding `{}`", local_name),
                            ));
                        }
                    }
                }
                ImportKind::Module { path, alias } => {
                    if let Some(leaf) = builtin_sources::importable_builtin_namespace(path) {
                        if builtin_sources::needs_registry_entry(path) {
                            self.source_parts.insert(path[0].clone());
                        }
                        if let Some(alias) = alias {
                            insert_aliased_namespace_import(bindings, alias, leaf, import.span)?;
                        } else {
                            insert_namespace_import(bindings, path, leaf, import.span)?;
                        }
                        continue;
                    }
                    let file = self.load_module_file(current_path, path, import.span)?;
                    let leaf = self.cache[&file].namespace(path);
                    if let Some(alias) = alias {
                        insert_aliased_namespace_import(bindings, alias, leaf, import.span)?;
                    } else {
                        insert_namespace_import(bindings, path, leaf, import.span)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn build_module_registry(&self) -> BTreeMap<String, SharedNamespace> {
        let config = current_build_config();
        let mut builtin = self.builtin_registry.borrow_mut();
        if builtin.as_ref().is_none_or(|builtin| {
            builtin.source_parts != self.source_parts || builtin.config != config
        }) {
            *builtin = Some(BuiltinRegistry {
                source_parts: self.source_parts.clone(),
                namespaces: builtin_sources::builtin_registry(&self.source_parts),
                config,
            });
        }
        let mut registry = builtin
            .as_ref()
            .map(|builtin| builtin.namespaces.clone())
            .unwrap_or_default();
        registry.extend(self.cache.values().map(|loaded| {
            let path = loaded
                .program
                .module_name
                .split('.')
                .map(|segment| segment.to_string())
                .collect::<Vec<_>>();
            (loaded.program.module_name.clone(), loaded.namespace(&path))
        }));
        registry
    }

    fn load_imported_module(
        &mut self,
        current_path: &Path,
        module_path: &[String],
        span: Span,
    ) -> Result<Rc<Program>> {
        let file = self.load_module_file(current_path, module_path, span)?;
        Ok(Rc::clone(&self.cache[&file].program))
    }

    /// Loads the module an import names and returns its key in the cache.
    fn load_module_file(
        &mut self,
        current_path: &Path,
        module_path: &[String],
        span: Span,
    ) -> Result<PathBuf> {
        let path = self.resolve_import_path(current_path, module_path)?;
        if !path.exists() {
            return Err(Diagnostic::at(
                span,
                format!(
                    "cannot resolve module `{}` at `{}`",
                    module_path.join("."),
                    path.display()
                ),
            ));
        }
        let _config = self.package_config();
        self.load_program_internal(&path, None)?;
        Ok(absolutize(&path))
    }

    /// The standard library modules `module` imports whose name a local file
    /// has as well. The file can't be imported under that name.
    fn unread_local_modules(&self, module: &ast::Module, path: &Path) -> Vec<(String, PathBuf)> {
        module
            .imports
            .iter()
            .map(|import| match &import.kind {
                ImportKind::Module { path, .. } => path,
                ImportKind::From { module_path, .. } => module_path,
            })
            .filter(|imported| builtin_modules::builtin_module_namespace(imported).is_some())
            .filter_map(|imported| {
                let file = self.resolve_import_path(path, imported).ok()?;
                (file.is_file() && file != path).then(|| (imported.join("."), file))
            })
            .collect()
    }

    fn resolve_import_path(&self, current_path: &Path, module_path: &[String]) -> Result<PathBuf> {
        if let Some(graph) = &self.package_graph {
            return graph.resolve_import_path(current_path, module_path);
        }
        checked_module_path(&self.package_root, module_path)
    }

    fn module_name_for_path(&self, path: &Path) -> String {
        self.package_graph
            .as_ref()
            .and_then(|graph| graph.module_name_for_path(path))
            .unwrap_or_else(|| logical_module_name(&self.package_root, path))
    }

    fn qualify_program_imported_modules(&self, path: &Path, program: &mut Program) {
        let Some(graph) = &self.package_graph else {
            return;
        };
        let Some(package) = graph.source_for_path(path) else {
            return;
        };
        let Some(prefix) = package.external_prefix.as_deref() else {
            return;
        };
        let dependency_aliases = graph.dependency_aliases_for_path(path);
        let dependency_bindings = program
            .module
            .imports
            .iter()
            .filter_map(|import| {
                let ImportKind::Module {
                    path: imported_path,
                    alias,
                } = &import.kind
                else {
                    return None;
                };
                let root = imported_path.first()?;
                dependency_aliases
                    .contains(root)
                    .then(|| alias.as_ref().unwrap_or(root).clone())
            })
            .collect::<BTreeSet<_>>();
        qualify_imported_module_namespaces(
            &mut program.imported_modules,
            prefix,
            &dependency_bindings,
        );
    }

    fn write_lockfile(&self) -> Result<()> {
        if let Some(graph) = &self.package_graph {
            graph.write_lockfile()?;
        }
        Ok(())
    }
}

fn absolutize(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(current) => current.join(path),
            Err(_) => path.to_path_buf(),
        }
    };
    if let Ok(canonical) = aura_core::host_path::canonicalize(&absolute) {
        return canonical;
    }

    let mut existing_ancestor = absolute.as_path();
    while !existing_ancestor.exists() {
        let Some(parent) = existing_ancestor.parent() else {
            return absolute;
        };
        existing_ancestor = parent;
    }

    let Ok(canonical_ancestor) = aura_core::host_path::canonicalize(existing_ancestor) else {
        return absolute;
    };
    let Ok(suffix) = absolute.strip_prefix(existing_ancestor) else {
        return absolute;
    };
    if suffix.as_os_str().is_empty() {
        canonical_ancestor
    } else {
        canonical_ancestor.join(suffix)
    }
}

fn infer_package_root(entry_path: &Path, source_override: Option<&str>) -> Result<PathBuf> {
    let entry_dir = entry_path.parent().unwrap_or(Path::new("."));

    let import_paths = source_override
        .map(str::to_string)
        .or_else(|| fs::read_to_string(entry_path).ok())
        .and_then(|source| parser::root_imports(&source).ok());

    if let Some(import_paths) = import_paths {
        if !import_paths.is_empty() {
            for candidate in entry_dir.ancestors() {
                if import_paths
                    .iter()
                    .all(|import_path| import_exists_from_root(candidate, import_path))
                {
                    return canonicalize_if_exists(candidate);
                }
            }
        }
    }

    canonicalize_if_exists(entry_dir)
}

fn import_exists_from_root(root: &Path, module_path: &[String]) -> bool {
    checked_module_path(root, module_path)
        .map(|path| path.exists())
        .unwrap_or(false)
}

fn logical_module_name(package_root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(package_root).unwrap_or(path);
    let mut without_extension = relative.to_path_buf();
    without_extension.set_extension("");
    without_extension
        .iter()
        .map(|segment| segment.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(".")
}

fn checked_module_path(package_root: &Path, module_path: &[String]) -> Result<PathBuf> {
    let canonical_root = canonicalize_if_exists(package_root)?;
    let mut path = package_root.to_path_buf();
    for segment in module_path {
        path.push(segment);
    }
    path.set_extension("au");
    let canonical = canonicalize_if_exists(&path)?;
    if !canonical.starts_with(&canonical_root) {
        return Err(Diagnostic::new(format!(
            "resolved import path `{}` escapes package source root `{}`",
            canonical.display(),
            canonical_root.display()
        )));
    }
    Ok(canonical)
}

fn canonicalize_if_exists(path: &Path) -> Result<PathBuf> {
    if let Ok(canonical) = aura_core::host_path::canonicalize(path) {
        return Ok(canonical);
    }

    let mut existing_ancestor = path;
    while !existing_ancestor.exists() {
        let Some(parent) = existing_ancestor.parent() else {
            return Ok(path.to_path_buf());
        };
        existing_ancestor = parent;
    }

    let canonical_ancestor = match aura_core::host_path::canonicalize(existing_ancestor) {
        Ok(canonical) => canonical,
        Err(error) => {
            return Err(Diagnostic::new(format!(
                "failed to resolve path `{}`: {}",
                existing_ancestor.display(),
                error
            )));
        }
    };
    let Ok(suffix) = path.strip_prefix(existing_ancestor) else {
        return Ok(path.to_path_buf());
    };
    Ok(if suffix.as_os_str().is_empty() {
        canonical_ancestor
    } else {
        canonical_ancestor.join(suffix)
    })
}

fn qualify_imported_module_namespaces(
    modules: &mut BTreeMap<String, SharedNamespace>,
    prefix: &str,
    dependency_aliases: &BTreeSet<String>,
) {
    for (name, namespace) in modules.iter_mut() {
        // Dependency aliases already carry their own package prefix, and
        // builtin modules such as `fs` have no package: their functions
        // dispatch on the bare `fs::exists` name in every package.
        if dependency_aliases.contains(name)
            || builtin_modules::builtin_module_namespace(std::slice::from_ref(&namespace.path))
                .is_some()
        {
            continue;
        }
        qualify_namespace_path(namespace, prefix);
    }
}

fn qualify_namespace_path(namespace: &mut ModuleNamespace, prefix: &str) {
    namespace.path = format!("{}.{}", prefix, namespace.path);
    for module in namespace.modules.values_mut() {
        qualify_namespace_path(module, prefix);
    }
}

fn local_item_exists(program: &Program, name: &str) -> bool {
    program.module.items.iter().any(|item| item.name() == name)
        || program
            .module
            .constants
            .iter()
            .any(|item| item.name == name)
}

fn is_builtin_export_type(name: &str) -> bool {
    matches!(
        name,
        "bool"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "int128"
            | "intsize"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uint128"
            | "uintsize"
            | "float32"
            | "float64"
            | "str"
            | "Range"
            | "Lookup"
            | "Poll"
            | "Result"
            | "Task"
            | "SendError"
            | "TaskGroup"
            | "Duration"
    )
}

fn find_type_namespace_path(
    modules: &BTreeMap<String, SharedNamespace>,
    name: &str,
    found: &mut Option<String>,
    ambiguous: &mut bool,
) {
    for namespace in modules.values() {
        if namespace.classes.contains_key(name)
            || namespace.all_classes.contains_key(name)
            || namespace.enums.contains_key(name)
            || namespace.all_enums.contains_key(name)
            || namespace.traits.contains_key(name)
            || namespace.all_traits.contains_key(name)
        {
            if let Some(existing) = found {
                if existing != &namespace.path {
                    *ambiguous = true;
                }
            } else {
                *found = Some(namespace.path.clone());
            }
        }
        find_type_namespace_path(&namespace.modules, name, found, ambiguous);
    }
}

/// A recorded generic use names its type arguments as the recording module
/// spells them; the importer that specializes it needs qualified names.
fn qualify_type_param_call_for_export(
    program: &Program,
    call: &sema::TypeParamCall,
) -> sema::TypeParamCall {
    match call {
        sema::TypeParamCall::Generic {
            owner,
            callee_module,
            callee,
            type_args,
            kind,
        } => sema::TypeParamCall::Generic {
            owner: owner.clone(),
            callee_module: callee_module.clone(),
            callee: callee.clone(),
            type_args: type_args
                .iter()
                .map(|(name, ty)| (name.clone(), qualify_export_type(program, ty)))
                .collect(),
            kind: *kind,
        },
        other => other.clone(),
    }
}

/// Whether `name` is a type this module declares. A name brought in with
/// `from other import Name` also sits in the module's tables, but it belongs
/// to `other` and is qualified through the imported namespaces instead.
fn program_declares_type(program: &Program, name: &str) -> bool {
    let declared_here = |module_name: &str| module_name == program.module_name;
    program
        .classes
        .get(name)
        .is_some_and(|info| declared_here(&info.module_name))
        || program
            .enums
            .get(name)
            .is_some_and(|info| declared_here(&info.module_name))
        || program
            .traits
            .get(name)
            .is_some_and(|info| declared_here(&info.module_name))
        || program
            .opaque_handles
            .get(name)
            .is_some_and(|info| declared_here(&info.module_name))
}

/// The declaring module of a class or enum this module brought in with
/// `from other import Name`.
fn imported_type_module(program: &Program, name: &str) -> Option<String> {
    let module_name = program
        .classes
        .get(name)
        .map(|info| &info.module_name)
        .or_else(|| program.enums.get(name).map(|info| &info.module_name))
        .or_else(|| program.traits.get(name).map(|info| &info.module_name))?;
    (module_name != &program.module_name && !module_name.is_empty()).then(|| module_name.clone())
}

fn qualify_export_type(program: &Program, ty: &sema::Type) -> sema::Type {
    match ty {
        sema::Type::Union(union) => {
            let mut qualified = union.clone();
            qualified.members = union
                .members
                .iter()
                .map(|member| qualify_export_type(program, member))
                .collect();
            sema::Type::Union(qualified)
        }
        sema::Type::Named(name, args) => {
            let qualified_args = args
                .iter()
                .map(|arg| qualify_export_type(program, arg))
                .collect::<Vec<_>>();
            if name.contains('.') || is_builtin_export_type(name) {
                return sema::Type::Named(name.clone(), qualified_args);
            }
            if program_declares_type(program, name) {
                return sema::Type::Named(
                    format!("{}.{}", program.module_name, name),
                    qualified_args,
                );
            }
            if let Some(module_name) = imported_type_module(program, name) {
                return sema::Type::Named(format!("{module_name}.{name}"), qualified_args);
            }
            let mut found = None;
            let mut ambiguous = false;
            find_type_namespace_path(&program.imported_modules, name, &mut found, &mut ambiguous);
            if let (Some(path), false) = (found, ambiguous) {
                return sema::Type::Named(format!("{}.{}", path, name), qualified_args);
            }
            sema::Type::Named(name.clone(), qualified_args)
        }
        sema::Type::Tuple(elements) => sema::Type::Tuple(
            elements
                .iter()
                .map(|element| qualify_export_type(program, element))
                .collect(),
        ),
        sema::Type::Function {
            params,
            return_type,
        } => sema::Type::Function {
            params: params
                .iter()
                .map(|param| sema::FunctionParamContract {
                    keyword_only: param.keyword_only,
                    name: param.name.clone(),
                    ty: qualify_export_type(program, &param.ty),
                    passing: param.passing,
                    has_default: param.has_default,
                })
                .collect(),
            return_type: Box::new(qualify_export_type(program, return_type)),
        },
        sema::Type::ReturnedView(view) => {
            sema::Type::ReturnedView(Box::new(sema::ReturnedViewType {
                mutable: view.mutable,
                pointee: qualify_export_type(program, &view.pointee),
                origin: view.origin,
            }))
        }
        sema::Type::Callable(callable) => sema::Type::Callable(Box::new(sema::CallableType {
            task: callable.task,
            call_kind: callable.call_kind,
            params: callable
                .params
                .iter()
                .map(|param| sema::FunctionParamContract {
                    keyword_only: param.keyword_only,
                    name: param.name.clone(),
                    ty: qualify_export_type(program, &param.ty),
                    passing: param.passing,
                    has_default: param.has_default,
                })
                .collect(),
            return_type: qualify_export_type(program, &callable.return_type),
        })),
        sema::Type::Closure {
            params,
            return_type,
            captures,
            call_kind,
        } => sema::Type::Closure {
            params: Box::new(
                params
                    .iter()
                    .map(|param| sema::FunctionParamContract {
                        keyword_only: param.keyword_only,
                        name: param.name.clone(),
                        ty: qualify_export_type(program, &param.ty),
                        passing: param.passing,
                        has_default: param.has_default,
                    })
                    .collect(),
            ),
            return_type: Box::new(qualify_export_type(program, return_type)),
            captures: Box::new(
                captures
                    .iter()
                    .map(|capture| sema::ClosureCapture {
                        name: capture.name.clone(),
                        ty: qualify_export_type(program, &capture.ty),
                        mode: capture.mode,
                        span: capture.span,
                        mutated: capture.mutated,
                    })
                    .collect(),
            ),
            call_kind: *call_kind,
        },
        sema::Type::TypeParam(name) => sema::Type::TypeParam(name.clone()),
        sema::Type::Module(path) => sema::Type::Module(path.clone()),
        sema::Type::Unit => sema::Type::Unit,
    }
}

fn qualify_export_type_ref(program: &Program, type_ref: &ast::TypeRef) -> ast::TypeRef {
    let mut qualified = type_ref.clone();
    match &mut qualified.kind {
        ast::TypeRefKind::Callable { signature, .. } => {
            **signature = qualify_export_type_ref(program, signature);
        }
        ast::TypeRefKind::Tuple(elements) | ast::TypeRefKind::Union(elements) => {
            *elements = elements
                .iter()
                .map(|element| qualify_export_type_ref(program, element))
                .collect();
        }
        ast::TypeRefKind::Function {
            params,
            return_type,
            ..
        } => {
            for param in params {
                param.ty = qualify_export_type_ref(program, &param.ty);
            }
            **return_type = qualify_export_type_ref(program, return_type);
        }
        ast::TypeRefKind::Named { name, args } => {
            *args = args
                .iter()
                .map(|arg| qualify_export_type_ref(program, arg))
                .collect();
            if name.contains('.') || name == "str" || is_builtin_export_type(name) {
                return qualified;
            }
            if program_declares_type(program, name) && !program.opaque_handles.contains_key(name) {
                *name = format!("{}.{}", program.module_name, name);
                return qualified;
            }
            if let Some(module_name) = imported_type_module(program, name) {
                *name = format!("{module_name}.{name}");
                return qualified;
            }
            let mut found = None;
            let mut ambiguous = false;
            find_type_namespace_path(&program.imported_modules, name, &mut found, &mut ambiguous);
            if let (Some(path), false) = (found, ambiguous) {
                *name = format!("{}.{}", path, name);
            }
        }
    }
    qualified
}

fn qualify_export_bounds(
    program: &Program,
    bounds: &BTreeMap<String, Vec<ast::TypeRef>>,
) -> BTreeMap<String, Vec<ast::TypeRef>> {
    bounds
        .iter()
        .map(|(name, refs)| {
            (
                name.clone(),
                refs.iter()
                    .map(|type_ref| qualify_export_type_ref(program, type_ref))
                    .collect(),
            )
        })
        .collect()
}

fn qualify_function_decl_for_export(
    program: &Program,
    decl: &ast::FunctionDecl,
) -> ast::FunctionDecl {
    let mut qualified = decl.clone();
    qualified.type_param_bounds = qualify_export_bounds(program, &qualified.type_param_bounds);
    qualified.params = qualified
        .params
        .iter()
        .map(|param| {
            let mut qualified_param = param.clone();
            qualified_param.ty = qualify_export_type_ref(program, &qualified_param.ty);
            qualified_param
        })
        .collect();
    qualified.return_type = qualify_export_type_ref(program, &qualified.return_type);
    qualified
}

fn qualify_class_decl_for_export(program: &Program, decl: &ast::ClassDecl) -> ast::ClassDecl {
    let mut qualified = decl.clone();
    qualified.type_param_bounds = qualify_export_bounds(program, &qualified.type_param_bounds);
    qualified.fields = qualified
        .fields
        .iter()
        .map(|field| {
            let mut qualified_field = field.clone();
            qualified_field.ty = qualify_export_type_ref(program, &qualified_field.ty);
            qualified_field
        })
        .collect();
    qualified.methods = qualified
        .methods
        .iter()
        .map(|method| qualify_function_decl_for_export(program, method))
        .collect();
    qualified
}

fn qualify_enum_decl_for_export(program: &Program, decl: &ast::EnumDecl) -> ast::EnumDecl {
    let mut qualified = decl.clone();
    qualified.type_param_bounds = qualify_export_bounds(program, &qualified.type_param_bounds);
    qualified.variants = qualified
        .variants
        .iter()
        .map(|variant| {
            let mut qualified_variant = variant.clone();
            qualified_variant.payloads = qualified_variant
                .payloads
                .iter()
                .map(|payload| {
                    let mut qualified_payload = payload.clone();
                    qualified_payload.ty = qualify_export_type_ref(program, &payload.ty);
                    qualified_payload
                })
                .collect();
            qualified_variant
        })
        .collect();
    qualified
}

fn qualify_trait_decl_for_export(program: &Program, decl: &ast::TraitDecl) -> ast::TraitDecl {
    let mut qualified = decl.clone();
    qualified.methods = qualified
        .methods
        .iter()
        .map(|method| qualify_function_decl_for_export(program, method))
        .collect();
    qualified
}

fn qualify_impl_decl_for_export(program: &Program, decl: &ast::ImplDecl) -> ast::ImplDecl {
    let mut qualified = decl.clone();
    qualified.type_param_bounds = qualify_export_bounds(program, &qualified.type_param_bounds);
    qualified.trait_args = qualified
        .trait_args
        .iter()
        .map(|arg| qualify_export_type_ref(program, arg))
        .collect();
    qualified.for_type = qualify_export_type_ref(program, &qualified.for_type);
    qualified.methods = qualified
        .methods
        .iter()
        .map(|method| qualify_function_decl_for_export(program, method))
        .collect();
    qualified
}

fn qualify_checked_trait_bound(program: &Program, bound: &sema::TraitBound) -> sema::TraitBound {
    let qualified = qualify_export_type(
        program,
        &sema::Type::Named(bound.trait_name.clone(), bound.trait_args.clone()),
    );
    let sema::Type::Named(trait_name, trait_args) = qualified else {
        unreachable!("qualification preserves named trait identity")
    };
    sema::TraitBound {
        trait_name,
        trait_args,
    }
}

fn qualify_checked_bounds(
    program: &Program,
    bounds: &BTreeMap<String, Vec<sema::TraitBound>>,
) -> BTreeMap<String, Vec<sema::TraitBound>> {
    bounds
        .iter()
        .map(|(param, bounds)| {
            (
                param.clone(),
                bounds
                    .iter()
                    .map(|bound| qualify_checked_trait_bound(program, bound))
                    .collect(),
            )
        })
        .collect()
}

fn qualify_function_info_for_export(
    program: &Program,
    info: &sema::FunctionInfo,
) -> sema::FunctionInfo {
    let mut qualified = info.clone();
    qualified.type_param_bounds = qualify_checked_bounds(program, &info.type_param_bounds);
    qualified.decl = qualify_function_decl_for_export(program, &qualified.decl);
    qualified.signature.params = qualified
        .signature
        .params
        .iter()
        .map(|ty| qualify_export_type(program, ty))
        .collect();
    qualified.signature.return_type =
        qualify_export_type(program, &qualified.signature.return_type);
    qualified
}

fn qualify_export_layout(program: &Program, layout: &mut c_layout::CStruct) {
    fn qualify_kind(program: &Program, kind: &mut c_layout::CFieldKind) {
        match kind {
            c_layout::CFieldKind::Scalar(_) => {}
            c_layout::CFieldKind::Struct(inner) => qualify_export_layout(program, inner),
            c_layout::CFieldKind::Array(element, _) => qualify_kind(program, element),
        }
    }
    if !layout.name.contains('.') && program_declares_type(program, &layout.name) {
        layout.name = format!("{}.{}", program.module_name, layout.name);
    }
    for field in &mut layout.fields {
        qualify_kind(program, &mut field.kind);
    }
}

fn qualify_extern_function_info_for_export(
    program: &Program,
    info: &sema::ExternFunctionInfo,
) -> sema::ExternFunctionInfo {
    let mut qualified = info.clone();
    for param in &mut qualified.decl.params {
        param.ty = qualify_export_type_ref(program, &param.ty);
    }
    qualified.decl.return_type = qualify_export_type_ref(program, &qualified.decl.return_type);
    qualified.signature.params = qualified
        .signature
        .params
        .iter()
        .map(|ty| qualify_export_type(program, ty))
        .collect();
    qualified.signature.return_type =
        qualify_export_type(program, &qualified.signature.return_type);
    // A value read from C carries the name of its class, which an importer
    // knows by the qualified name.
    for layout in qualified
        .c_struct_params
        .iter_mut()
        .flatten()
        .chain(&mut qualified.c_struct_result)
    {
        qualify_export_layout(program, layout);
    }
    qualified
}

fn qualify_class_info_for_export(program: &Program, info: &sema::ClassInfo) -> sema::ClassInfo {
    let mut qualified = info.clone();
    qualified.type_param_bounds = qualify_checked_bounds(program, &info.type_param_bounds);
    qualified.decl = qualify_class_decl_for_export(program, &qualified.decl);
    for field in qualified.fields.values_mut() {
        field.ty = qualify_export_type(program, &field.ty);
    }
    for method in qualified.methods.values_mut() {
        method.type_param_bounds = qualify_checked_bounds(program, &method.type_param_bounds);
        method.decl = qualify_function_decl_for_export(program, &method.decl);
        method.signature.params = method
            .signature
            .params
            .iter()
            .map(|ty| qualify_export_type(program, ty))
            .collect();
        method.signature.return_type = qualify_export_type(program, &method.signature.return_type);
    }
    qualified
}

fn qualify_enum_info_for_export(program: &Program, info: &sema::EnumInfo) -> sema::EnumInfo {
    let mut qualified = info.clone();
    qualified.type_param_bounds = qualify_checked_bounds(program, &info.type_param_bounds);
    qualified.decl = qualify_enum_decl_for_export(program, &qualified.decl);
    for variant in qualified.variants.values_mut() {
        variant.payloads = variant
            .payloads
            .iter()
            .map(|payload| sema::EnumPayloadFieldInfo {
                name: payload.name.clone(),
                ty: qualify_export_type(program, &payload.ty),
                span: payload.span,
            })
            .collect();
    }
    qualified
}

fn qualify_trait_info_for_export(program: &Program, info: &sema::TraitInfo) -> sema::TraitInfo {
    let mut qualified = info.clone();
    qualified.decl = qualify_trait_decl_for_export(program, &qualified.decl);
    for method in qualified.methods.values_mut() {
        method.type_param_bounds = qualify_checked_bounds(program, &method.type_param_bounds);
        method.decl = qualify_function_decl_for_export(program, &method.decl);
        method.signature.params = method
            .signature
            .params
            .iter()
            .map(|ty| qualify_export_type(program, ty))
            .collect();
        method.signature.return_type = qualify_export_type(program, &method.signature.return_type);
    }
    qualified
}

fn qualify_trait_impl_info_for_export(
    program: &Program,
    info: &sema::TraitImplInfo,
) -> sema::TraitImplInfo {
    let mut qualified = info.clone();
    qualified.type_param_bounds = qualify_checked_bounds(program, &info.type_param_bounds);
    qualified.decl = qualify_impl_decl_for_export(program, &qualified.decl);
    qualified.trait_args = qualified
        .trait_args
        .iter()
        .map(|ty| qualify_export_type(program, ty))
        .collect();
    qualified.for_type = qualify_export_type(program, &qualified.for_type);
    for method in qualified.methods.values_mut() {
        method.type_param_bounds = qualify_checked_bounds(program, &method.type_param_bounds);
        method.decl = qualify_function_decl_for_export(program, &method.decl);
        method.signature.params = method
            .signature
            .params
            .iter()
            .map(|ty| qualify_export_type(program, ty))
            .collect();
        method.signature.return_type = qualify_export_type(program, &method.signature.return_type);
    }
    qualified
}

fn qualify_constant_info_for_export(
    program: &Program,
    info: &sema::ConstantInfo,
) -> sema::ConstantInfo {
    let mut qualified = info.clone();
    qualified.ty = qualify_export_type(program, &qualified.ty);
    qualified
}

fn qualify_alias_info_for_export(program: &Program, alias: &sema::AliasInfo) -> sema::AliasInfo {
    let mut qualified = alias.clone();
    qualified.target = qualify_export_type(program, &alias.target);
    qualified.type_param_bounds = qualify_checked_bounds(program, &alias.type_param_bounds);
    qualified.decl.type_param_bounds =
        qualify_export_bounds(program, &alias.decl.type_param_bounds);
    qualified
}

fn exported_binding(program: &Program, name: &str) -> Option<ImportedBinding> {
    if let Some(alias) = program
        .aliases
        .get(name)
        .filter(|alias| alias.module_name == program.module_name && alias.decl.public)
    {
        return Some(ImportedBinding::Alias(qualify_alias_info_for_export(
            program, alias,
        )));
    }
    if let Some(constant) = program
        .constants
        .get(name)
        .filter(|constant| constant.module_name == program.module_name && constant.decl.public)
    {
        return Some(ImportedBinding::Constant(qualify_constant_info_for_export(
            program, constant,
        )));
    }
    for item in &program.module.items {
        match item {
            Item::ExternFunction(decl) if decl.name == name && decl.public => {
                return program
                    .extern_functions
                    .get(name)
                    .map(|info| qualify_extern_function_info_for_export(program, info))
                    .map(ImportedBinding::ExternFunction);
            }
            Item::ExternOpaqueClass(decl) if decl.name == name && decl.public => {
                return program
                    .opaque_handles
                    .get(name)
                    .cloned()
                    .map(ImportedBinding::OpaqueHandle);
            }
            Item::Function(decl) if decl.name == name && decl.public => {
                return program
                    .functions
                    .get(name)
                    .map(|info| qualify_function_info_for_export(program, info))
                    .map(ImportedBinding::Function);
            }
            Item::Class(decl) if decl.name == name && decl.public => {
                return program
                    .classes
                    .get(name)
                    .map(|info| qualify_class_info_for_export(program, info))
                    .map(ImportedBinding::Class);
            }
            Item::Enum(decl) if decl.name == name && decl.public => {
                return program
                    .enums
                    .get(name)
                    .map(|info| qualify_enum_info_for_export(program, info))
                    .map(ImportedBinding::Enum);
            }
            Item::Trait(decl) if decl.name == name && decl.public => {
                return program
                    .traits
                    .get(name)
                    .map(|info| qualify_trait_info_for_export(program, info))
                    .map(ImportedBinding::Trait);
            }
            _ => {}
        }
    }
    None
}

fn exported_namespace(path: &[String], program: &Program) -> ModuleNamespace {
    let name = path
        .last()
        .cloned()
        .unwrap_or_else(|| program.module_name.clone());
    let mut namespace = ModuleNamespace {
        union_injections: program.type_definitions.union_injections.borrow().clone(),
        // A read is recorded with the names its module writes, and lowering
        // compares it with qualified types.
        narrowed_reads: program
            .type_definitions
            .narrowed_reads
            .borrow()
            .iter()
            .map(|(id, read)| {
                let read = sema::NarrowedRead {
                    union_type: qualify_export_type(program, &read.union_type),
                    member_type: qualify_export_type(program, &read.member_type),
                    member_index: read.member_index,
                };
                (id.clone(), read)
            })
            .collect(),
        type_param_calls: program
            .type_definitions
            .type_param_calls
            .borrow()
            .iter()
            .map(|(id, call)| {
                (
                    id.clone(),
                    qualify_type_param_call_for_export(program, call),
                )
            })
            .collect(),
        all_aliases: program
            .aliases_in_scope()
            .map(|(name, info)| (name.clone(), qualify_alias_info_for_export(program, info)))
            .collect(),
        aliases: program
            .aliases
            .iter()
            .filter(|(_, info)| info.module_name == program.module_name && info.decl.public)
            .map(|(name, info)| (name.clone(), qualify_alias_info_for_export(program, info)))
            .collect(),
        constants: program
            .constants
            .iter()
            .filter(|(_, info)| info.module_name == program.module_name && info.decl.public)
            .map(|(name, info)| {
                (
                    name.clone(),
                    qualify_constant_info_for_export(program, info),
                )
            })
            .collect(),
        // Every constant a name in the module can mean, its own and those
        // `from` imports bring in, as for functions and classes below.
        all_constants: program
            .constants
            .iter()
            .map(|(name, info)| {
                (
                    name.clone(),
                    qualify_constant_info_for_export(program, info),
                )
            })
            .collect(),
        imported_constants: program
            .constants
            .iter()
            .filter(|(_, info)| info.module_name != program.module_name)
            .map(|(name, info)| {
                (
                    name.clone(),
                    qualify_constant_info_for_export(program, info),
                )
            })
            .collect(),
        name,
        path: path.join("."),
        source_path: program.source_path.clone(),
        modules: BTreeMap::new(),
        functions: BTreeMap::new(),
        extern_functions: BTreeMap::new(),
        opaque_handles: BTreeMap::new(),
        classes: BTreeMap::new(),
        enums: BTreeMap::new(),
        traits: BTreeMap::new(),
        trait_impls: program
            .trait_impls
            .iter()
            .map(|info| qualify_trait_impl_info_for_export(program, info))
            .collect(),
        all_functions: program
            .functions
            .iter()
            .map(|(name, info)| {
                (
                    name.clone(),
                    qualify_function_info_for_export(program, info),
                )
            })
            .collect(),
        all_extern_functions: program
            .extern_functions
            .iter()
            .map(|(name, info)| {
                (
                    name.clone(),
                    qualify_extern_function_info_for_export(program, info),
                )
            })
            .collect(),
        all_opaque_handles: program.opaque_handles.clone(),
        all_classes: program
            .classes
            .iter()
            .map(|(name, info)| (name.clone(), qualify_class_info_for_export(program, info)))
            .collect(),
        all_enums: program
            .enums
            .iter()
            .map(|(name, info)| (name.clone(), qualify_enum_info_for_export(program, info)))
            .collect(),
        all_traits: program
            .traits
            .iter()
            .map(|(name, info)| (name.clone(), qualify_trait_info_for_export(program, info)))
            .collect(),
        imported_modules: program.imported_modules.clone(),
        closures: program
            .closures
            .iter()
            .map(|(id, info)| {
                let mut qualified = info.clone();
                qualified.params = qualified
                    .params
                    .iter()
                    .map(|param| sema::FunctionParamContract {
                        keyword_only: param.keyword_only,
                        name: param.name.clone(),
                        ty: qualify_export_type(program, &param.ty),
                        passing: param.passing,
                        has_default: param.has_default,
                    })
                    .collect();
                qualified.return_type = qualify_export_type(program, &qualified.return_type);
                qualified.captures = qualified
                    .captures
                    .iter()
                    .map(|capture| sema::ClosureCapture {
                        name: capture.name.clone(),
                        ty: qualify_export_type(program, &capture.ty),
                        mode: capture.mode,
                        span: capture.span,
                        mutated: capture.mutated,
                    })
                    .collect();
                (id.clone(), qualified)
            })
            .collect(),
        comprehensions: program
            .comprehensions
            .iter()
            .map(|(id, info)| {
                let mut qualified = info.clone();
                qualified.result_type = qualify_export_type(program, &qualified.result_type);
                qualified.clauses = qualified
                    .clauses
                    .iter()
                    .map(|clause| sema::ComprehensionClauseInfo {
                        binding_type: qualify_export_type(program, &clause.binding_type),
                        receive_owned: clause.receive_owned,
                    })
                    .collect();
                (id.clone(), qualified)
            })
            .collect(),
    };

    for item in &program.module.items {
        match item {
            Item::ExternFunction(decl) if decl.public => {
                if let Some(info) = program.extern_functions.get(&decl.name) {
                    namespace.extern_functions.insert(
                        decl.name.clone(),
                        qualify_extern_function_info_for_export(program, info),
                    );
                }
            }
            Item::ExternOpaqueClass(decl) if decl.public => {
                if let Some(info) = program.opaque_handles.get(&decl.name) {
                    namespace
                        .opaque_handles
                        .insert(decl.name.clone(), info.clone());
                }
            }
            Item::Function(decl) if decl.public => {
                if let Some(info) = program.functions.get(&decl.name) {
                    namespace.functions.insert(
                        decl.name.clone(),
                        qualify_function_info_for_export(program, info),
                    );
                }
            }
            Item::Class(decl) if decl.public => {
                if let Some(info) = program.classes.get(&decl.name) {
                    namespace.classes.insert(
                        decl.name.clone(),
                        qualify_class_info_for_export(program, info),
                    );
                }
            }
            Item::Enum(decl) if decl.public => {
                if let Some(info) = program.enums.get(&decl.name) {
                    namespace.enums.insert(
                        decl.name.clone(),
                        qualify_enum_info_for_export(program, info),
                    );
                }
            }
            Item::Trait(decl) if decl.public => {
                if let Some(info) = program.traits.get(&decl.name) {
                    namespace.traits.insert(
                        decl.name.clone(),
                        qualify_trait_info_for_export(program, info),
                    );
                }
            }
            _ => {}
        }
    }

    namespace
}

fn insert_namespace_import(
    bindings: &mut BTreeMap<String, ImportedBinding>,
    path: &[String],
    leaf: SharedNamespace,
    span: Span,
) -> Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    let root_name = path[0].clone();
    let root = bindings.entry(root_name.clone()).or_insert_with(|| {
        ImportedBinding::Module(SharedNamespace::from(ModuleNamespace {
            union_injections: Default::default(),
            narrowed_reads: Default::default(),
            type_param_calls: Default::default(),
            all_aliases: BTreeMap::new(),
            aliases: BTreeMap::new(),
            constants: BTreeMap::new(),
            all_constants: BTreeMap::new(),
            imported_constants: BTreeMap::new(),
            name: root_name.clone(),
            path: root_name.clone(),
            source_path: None,
            modules: BTreeMap::new(),
            functions: BTreeMap::new(),
            extern_functions: BTreeMap::new(),
            opaque_handles: BTreeMap::new(),
            classes: BTreeMap::new(),
            enums: BTreeMap::new(),
            traits: BTreeMap::new(),
            trait_impls: Vec::new(),
            all_functions: BTreeMap::new(),
            all_extern_functions: BTreeMap::new(),
            all_opaque_handles: BTreeMap::new(),
            all_classes: BTreeMap::new(),
            all_enums: BTreeMap::new(),
            all_traits: BTreeMap::new(),
            imported_modules: BTreeMap::new(),
            closures: BTreeMap::new(),
            comprehensions: BTreeMap::new(),
        }))
    });
    let ImportedBinding::Module(root_namespace) = root else {
        return Err(Diagnostic::at(
            span,
            format!("duplicate import binding `{}`", root_name),
        ));
    };

    if path.len() == 1 {
        *root_namespace = leaf;
        return Ok(());
    }

    let mut current = root_namespace;
    let mut prefix = root_name.clone();
    for segment in &path[1..path.len() - 1] {
        prefix = format!("{}.{}", prefix, segment);
        current = current.modules.entry(segment.clone()).or_insert_with(|| {
            SharedNamespace::from(ModuleNamespace {
                union_injections: Default::default(),
                narrowed_reads: Default::default(),
                type_param_calls: Default::default(),
                all_aliases: BTreeMap::new(),
                aliases: BTreeMap::new(),
                constants: BTreeMap::new(),
                all_constants: BTreeMap::new(),
                imported_constants: BTreeMap::new(),
                name: segment.clone(),
                path: prefix.clone(),
                source_path: None,
                modules: BTreeMap::new(),
                functions: BTreeMap::new(),
                extern_functions: BTreeMap::new(),
                opaque_handles: BTreeMap::new(),
                classes: BTreeMap::new(),
                enums: BTreeMap::new(),
                traits: BTreeMap::new(),
                trait_impls: Vec::new(),
                all_functions: BTreeMap::new(),
                all_extern_functions: BTreeMap::new(),
                all_opaque_handles: BTreeMap::new(),
                all_classes: BTreeMap::new(),
                all_enums: BTreeMap::new(),
                all_traits: BTreeMap::new(),
                imported_modules: BTreeMap::new(),
                closures: BTreeMap::new(),
                comprehensions: BTreeMap::new(),
            })
        });
    }
    let last = path[path.len() - 1].clone();
    current.modules.insert(last, leaf);
    Ok(())
}

fn insert_aliased_namespace_import(
    bindings: &mut BTreeMap<String, ImportedBinding>,
    alias: &str,
    namespace: SharedNamespace,
    span: Span,
) -> Result<()> {
    if bindings
        .insert(alias.to_string(), ImportedBinding::Module(namespace))
        .is_some()
    {
        return Err(Diagnostic::at(
            span,
            format!("duplicate import binding `{alias}`"),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "compile_limits_tests.rs"]
mod compile_limits_tests;

#[cfg(test)]
#[path = "shared_imports_tests.rs"]
mod shared_imports_tests;

#[cfg(test)]
use aura_runtime::array_kernel_corpus;

#[cfg(test)]
mod conditional_tests;

#[cfg(test)]
mod inline_asm_tests;

#[cfg(test)]
mod hardware_tests;

pub(crate) mod warnings;
pub use package::deny_warnings;
pub use warnings::source_warnings;

#[cfg(test)]
mod warning_cases;
