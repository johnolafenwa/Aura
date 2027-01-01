use super::{
    absolutize, analyze_path_source, builtin_imports, canonicalize_if_exists, check_path,
    check_path_with_source, check_source, emit_host_native_object, exported_binding,
    exported_namespace, find_type_namespace_path, import_exists_from_root, infer_package_root,
    insert_namespace_import, is_builtin_export_type, local_item_exists, logical_module_name,
    lower_path_to_checked_mir, lower_path_to_mir, lower_path_with_source_to_mir,
    lower_source_to_mir, parse_source, qualify_enum_decl_for_export, qualify_export_bounds,
    qualify_export_type, qualify_export_type_ref, qualify_impl_decl_for_export,
    qualify_imported_module_namespaces, run_checked_mir_entry_with_stdout_sink_and_program_args,
    run_mir, run_path, run_path_entry_with_stdout_sink_and_program_args, run_path_with_source,
    run_path_with_source_and_stdout_sink, run_path_with_source_and_stdout_sink_and_program_args,
    run_path_with_stdout_sink, run_path_with_stdout_sink_and_program_args, run_serialized_mir,
    run_source, run_source_with_stdout_sink, sha256_hex, update_git_dependencies_in_working_dir,
    ModuleLoader, StdoutSink, Value,
};
use crate::ast::TypeRef;
use crate::diag::Span;
use crate::integer::IntegerValue;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration as StdDuration, Instant, SystemTime, UNIX_EPOCH};

const POINT_SOURCE: &str = include_str!("../../../examples/point.au");
const BASIC_ADDITION_SOURCE: &str = include_str!("../../../examples/basic_addition.au");
const TOP_LEVEL_ADDITION_SOURCE: &str = include_str!("../../../examples/top_level_addition.au");
const CONTROL_FLOW_SOURCE: &str = include_str!("../../../examples/control_flow.au");
static IO_EXAMPLE_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn recover_preserves_caught_values_call_frames_cleanup_and_cancellation() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");
    for case in [
        "control_recover_scalar_results",
        "control_recover_call_chains",
        "control_recover_cleanup",
        "control_recover_generator_cleanup",
        "control_recover_tasks",
        "control_recover_cancellation",
    ] {
        let path = fixtures.join(format!("{case}.au"));
        let output = run_path(&path).unwrap_or_else(|error| panic!("{case}: {error}"));
        let expected = fs::read_to_string(path.with_extension("stdout")).expect("expected output");
        assert_eq!(output.stdout, expected, "{case}");
    }
}

#[test]
fn trap_unwinds_the_inner_and_outer_managers_without_hiding_the_body_failure() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/run-pass/control_recover_generator_cleanup.au");
    let module = lower_path_to_mir(&path).expect("the fixture should lower");
    let trap = crate::run_mir_entry(&module, Some("broken"), None, Vec::new())
        .expect_err("calling the failing function outside recovery propagates its trap");
    assert_eq!(trap.code, "AU4001");
    assert_eq!(trap.message, "primary failure");
    assert_eq!(
        trap.notes,
        [
            "`Sink.__exit__` also failed during cleanup: inner",
            "`Sink.__exit__` also failed during cleanup: outer",
        ]
    );
}

#[test]
fn recover_rejects_invalid_targets_and_arguments() {
    for (case, code) in [
        ("argument_move", "AU3001"),
        ("file_result", "AU3008"),
        ("missing_target", "AU2004"),
        ("mut_parameter", "AU3002"),
        ("named_target", "AU2004"),
        ("type_args", "AU2004"),
    ] {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "tests/fixtures/check-fail/control_recover_{case}.au"
        ));
        let error = check_path(&fixture).expect_err(case);
        assert_eq!(error.code, code, "{case}: {error:?}");
    }
}

#[test]
fn public_sha256_hex_is_lowercase_and_preserves_leading_zeroes() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"Aura"),
        "224ea01e4a299102cf8da1698a931bad291415dcefea7493576c17cf1fa960b9"
    );
    assert_eq!(sha256_hex(&[0]).len(), 64);
}

fn lock_io_example() -> std::sync::MutexGuard<'static, ()> {
    IO_EXAMPLE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn hosted_ci_timing_policy_preserves_local_limits_and_scales_runner_limits() {
    let local = StdDuration::from_millis(125);
    assert_eq!(crate::timing_limit_for_hosted_ci(local, false), local);
    assert_eq!(
        crate::timing_limit_for_hosted_ci(local, true),
        StdDuration::from_millis(500)
    );
}

fn captured_stdout_sink() -> (Arc<Mutex<String>>, StdoutSink) {
    let captured = Arc::new(Mutex::new(String::new()));
    let sink_capture = captured.clone();
    let sink: StdoutSink = Arc::new(move |chunk| {
        sink_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_str(chunk);
    });
    (captured, sink)
}

#[test]
fn public_path_entry_and_dependency_update_facades_preserve_results() {
    let temp = TempDir::new("aura-public-path-facades");
    fs::create_dir_all(temp.path().join("src")).expect("package source directory should exist");
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"facades\"\nversion = \"0.3.0\"\nedition = \"2026\"\n",
    )
    .expect("package manifest should be written");
    let entry_path = temp.path().join("src/main.au");
    fs::write(
        &entry_path,
        concat!(
            "import sys\n\n",
            "def selected() -> int64:\n",
            "    print(\"selected\")\n",
            "    print(sys.args().len())\n",
            "    return 17\n\n",
            "def main() -> int32:\n",
            "    return 0\n",
        ),
    )
    .expect("package entry should be written");

    let (captured, sink) = captured_stdout_sink();
    let output = run_path_entry_with_stdout_sink_and_program_args(
        &entry_path,
        Some("selected"),
        Some(sink),
        vec!["first".to_string(), "second".to_string()],
    )
    .expect("the public path facade should execute the selected entry");
    assert_eq!(output.stdout, "selected\n2\n");
    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(17)));
    assert_eq!(
        captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "selected\n2\n"
    );

    let update = update_git_dependencies_in_working_dir(temp.path(), None)
        .expect("the public update facade should write a lock for the package");
    assert!(update.updated_packages.is_empty());
    assert_eq!(
        update.lockfile_root,
        aura_core::host_path::canonicalize(temp.path()).expect("package root should canonicalize")
    );
    let lockfile = fs::read_to_string(temp.path().join("Aura.lock"))
        .expect("the public update facade should write Aura.lock");
    assert!(lockfile.contains("name = \"facades\""));
}

#[test]
fn source_only_public_apis_reject_unmanifested_ffi() {
    let source = "extern \"C\" def getpid() -> int32\n";
    for (api, result) in [
        ("check_source", check_source(source).map(|_| ())),
        (
            "lower_source_to_mir",
            lower_source_to_mir(source).map(|_| ()),
        ),
        ("run_source", run_source(source).map(|_| ())),
    ] {
        let diagnostic = result.expect_err("source-only FFI must require a package manifest");
        assert_eq!(diagnostic.code, "AU2999", "{api}: {diagnostic:?}");
        assert!(
            diagnostic.message.contains("Aura.toml")
                && diagnostic.message.contains("allow_ffi = true"),
            "{api}: {}",
            diagnostic.message
        );
    }
}

#[test]
fn exported_bindings_preserve_public_opaque_handle_identity_and_privacy() {
    let module = parse_source(
        "public extern \"C\" opaque class PublicHandle\nextern \"C\" opaque class PrivateHandle\n",
    )
    .expect("opaque handle declarations should parse");
    let program = super::check_module_with_builtin_imports(module)
        .expect("opaque handle declarations should type check");

    match exported_binding(&program, "PublicHandle").expect("public opaque handle should export") {
        crate::sema::ImportedBinding::OpaqueHandle(info) => {
            assert_eq!(info.module_name, "<main>");
            assert_eq!(info.decl.name, "PublicHandle");
            assert!(info.decl.public);
        }
        other => panic!("expected opaque handle export, found {other:?}"),
    }
    assert!(
        exported_binding(&program, "PrivateHandle").is_none(),
        "private opaque handles must not become import bindings"
    );
}

#[test]
fn manifest_authorized_path_run_uses_the_trusted_ffi_runtime_route() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/packages/ffi_getpid/src/main.au");
    let output = run_path(&path).expect("the maintained FFI package should run by path");
    assert_eq!(output.stdout, "true\n");
    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
}

#[cfg(unix)]
#[test]
fn runtime_wrapper_matrix_preserves_sinks_args_entries_and_manifest_authorized_ffi() {
    let (source_capture, source_sink) = captured_stdout_sink();
    let source_output =
        run_source_with_stdout_sink("def main():\n    print(\"source-safe\")\n", source_sink)
            .expect("source-only stdout wrapper should run ordinary safe source");
    assert_eq!(source_output.stdout, "source-safe\n");
    assert_eq!(
        source_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "source-safe\n"
    );

    let temp = TempDir::new("aura-runtime-wrapper-matrix");
    fs::write(
        temp.path().join("Aura.toml"),
        r#"[package]
name = "runtime_wrapper_matrix"
version = "0.1.0"
edition = "2026"
allow_ffi = true
"#,
    )
    .expect("test package manifest should be written");
    fs::create_dir_all(temp.path().join("src")).expect("test package source dir should be created");
    let main_path = temp.path().join("src/main.au");
    fs::write(
        &main_path,
        r#"import sys

extern "C" def getpid() -> int32

def selected():
    print(getpid() > 0)
    print(sys.args().len())

def main():
    print(getpid() > 0)
    print(sys.args().len())
"#,
    )
    .expect("test package entry should be written");
    let override_source = r#"import sys

extern "C" def getpid() -> int32

def main():
    print(getpid() > 0)
    print(sys.args().len())
"#;

    let overridden = run_path_with_source(&main_path, override_source)
        .expect("manifest-authorized source override should execute FFI");
    assert_eq!(overridden.stdout, "true\n0\n");

    let (override_capture, override_sink) = captured_stdout_sink();
    let overridden_with_sink =
        run_path_with_source_and_stdout_sink(&main_path, override_source, override_sink)
            .expect("manifest-authorized source override should preserve its stdout sink");
    assert_eq!(overridden_with_sink.stdout, "true\n0\n");
    assert_eq!(
        override_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "true\n0\n"
    );

    let (override_args_capture, override_args_sink) = captured_stdout_sink();
    let overridden_with_args = run_path_with_source_and_stdout_sink_and_program_args(
        &main_path,
        override_source,
        override_args_sink,
        vec!["alpha".to_string(), "beta".to_string()],
    )
    .expect("manifest-authorized source override should receive explicit program args");
    assert_eq!(overridden_with_args.stdout, "true\n2\n");
    assert_eq!(
        override_args_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "true\n2\n"
    );

    let (path_capture, path_sink) = captured_stdout_sink();
    let path_output = run_path_with_stdout_sink(&main_path, path_sink)
        .expect("manifest-authorized path should preserve its stdout sink");
    assert_eq!(path_output.stdout, "true\n0\n");
    assert_eq!(
        path_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "true\n0\n"
    );

    let (path_args_capture, path_args_sink) = captured_stdout_sink();
    let path_with_args = run_path_with_stdout_sink_and_program_args(
        &main_path,
        path_args_sink,
        vec!["one".to_string(), "two".to_string(), "three".to_string()],
    )
    .expect("manifest-authorized path should receive explicit program args");
    assert_eq!(path_with_args.stdout, "true\n3\n");
    assert_eq!(
        path_args_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "true\n3\n"
    );

    let (entry_capture, entry_sink) = captured_stdout_sink();
    let selected = run_path_entry_with_stdout_sink_and_program_args(
        &main_path,
        Some("selected"),
        Some(entry_sink),
        vec!["entry".to_string()],
    )
    .expect("manifest-authorized selected entry should execute FFI with explicit args");
    assert_eq!(selected.stdout, "true\n1\n");
    assert_eq!(
        entry_capture
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_str(),
        "true\n1\n"
    );

    let checked_mir = lower_path_to_checked_mir(&main_path)
        .expect("manifest checking should produce an opaque trusted MIR module");
    let first = run_checked_mir_entry_with_stdout_sink_and_program_args(
        &checked_mir,
        Some("selected"),
        None,
        vec!["first".to_string()],
    )
    .expect("checked MIR should preserve manifest-authorized FFI for a selected entry");
    let second = run_checked_mir_entry_with_stdout_sink_and_program_args(
        &checked_mir,
        Some("main"),
        None,
        vec!["one".to_string(), "two".to_string()],
    )
    .expect("the same checked MIR should be reusable for another selected entry");
    assert_eq!(first.stdout, "true\n1\n");
    assert_eq!(second.stdout, "true\n2\n");
}

const EXAMPLE_CASES: &[(&str, &str)] = &[
    (
        "examples/basics/top_level_script.au",
        include_str!("../../../examples/basics/top_level_script.au"),
    ),
    (
        "examples/basics/main_function.au",
        include_str!("../../../examples/basics/main_function.au"),
    ),
    (
        "examples/basics/mutable_bindings.au",
        include_str!("../../../examples/basics/mutable_bindings.au"),
    ),
    (
        "examples/basics/default_arguments.au",
        include_str!("../../../examples/basics/default_arguments.au"),
    ),
    (
        "examples/basics/pass_keyword.au",
        include_str!("../../../examples/basics/pass_keyword.au"),
    ),
    (
        "examples/classes/point_distance.au",
        include_str!("../../../examples/classes/point_distance.au"),
    ),
    (
        "examples/classes/default_fields.au",
        include_str!("../../../examples/classes/default_fields.au"),
    ),
    (
        "examples/classes/methods.au",
        include_str!("../../../examples/classes/methods.au"),
    ),
    (
        "examples/control_flow/if_elif_else.au",
        include_str!("../../../examples/control_flow/if_elif_else.au"),
    ),
    (
        "examples/control_flow/for_range.au",
        include_str!("../../../examples/control_flow/for_range.au"),
    ),
    (
        "examples/control_flow/while_break_continue.au",
        include_str!("../../../examples/control_flow/while_break_continue.au"),
    ),
    (
        "examples/enums/result_match.au",
        include_str!("../../../examples/enums/result_match.au"),
    ),
    (
        "examples/enums/result_option.au",
        include_str!("../../../examples/enums/result_option.au"),
    ),
    (
        "examples/enums/explicit_type_args.au",
        include_str!("../../../examples/enums/explicit_type_args.au"),
    ),
    (
        "examples/generics/box_and_wrapper.au",
        include_str!("../../../examples/generics/box_and_wrapper.au"),
    ),
    (
        "examples/traits/greeter.au",
        include_str!("../../../examples/traits/greeter.au"),
    ),
    (
        "examples/traits/multiple_bounds.au",
        include_str!("../../../examples/traits/multiple_bounds.au"),
    ),
    (
        "examples/numbers/float_sqrt.au",
        include_str!("../../../examples/numbers/float_sqrt.au"),
    ),
    (
        "examples/numbers/float32_values.au",
        include_str!("../../../examples/numbers/float32_values.au"),
    ),
    (
        "examples/numbers/numeric_casts.au",
        include_str!("../../../examples/numbers/numeric_casts.au"),
    ),
    (
        "examples/strings/greeting.au",
        include_str!("../../../examples/strings/greeting.au"),
    ),
    (
        "examples/concurrency/task_group_queue_sum.au",
        include_str!("../../../examples/concurrency/task_group_queue_sum.au"),
    ),
    (
        "examples/concurrency/task_group_cancel.au",
        include_str!("../../../examples/concurrency/task_group_cancel.au"),
    ),
    (
        "examples/concurrency/queue_get_timeout.au",
        include_str!("../../../examples/concurrency/queue_get_timeout.au"),
    ),
    (
        "examples/concurrency/sleep_builtin.au",
        include_str!("../../../examples/concurrency/sleep_builtin.au"),
    ),
    (
        "examples/concurrency/send_result.au",
        include_str!("../../../examples/concurrency/send_result.au"),
    ),
    (
        "examples/concurrency/bounded_queue.au",
        include_str!("../../../examples/concurrency/bounded_queue.au"),
    ),
    (
        "examples/concurrency/task_group_start_soon.au",
        include_str!("../../../examples/concurrency/task_group_start_soon.au"),
    ),
    (
        "examples/concurrency/queue_put_timeout.au",
        include_str!("../../../examples/concurrency/queue_put_timeout.au"),
    ),
    (
        "examples/enums/wildcard_match.au",
        include_str!("../../../examples/enums/wildcard_match.au"),
    ),
    (
        "examples/generics/generic_method_calls.au",
        include_str!("../../../examples/generics/generic_method_calls.au"),
    ),
    (
        "examples/generics/bounded_types.au",
        include_str!("../../../examples/generics/bounded_types.au"),
    ),
    (
        "examples/traits/marker_trait.au",
        include_str!("../../../examples/traits/marker_trait.au"),
    ),
    (
        "examples/traits/specialized_generic_impl.au",
        include_str!("../../../examples/traits/specialized_generic_impl.au"),
    ),
    (
        "examples/concurrency/minute_duration.au",
        include_str!("../../../examples/concurrency/minute_duration.au"),
    ),
    (
        "examples/traits/generic_dispatch_multiple_types.au",
        include_str!("../../../examples/traits/generic_dispatch_multiple_types.au"),
    ),
    (
        "examples/strings/string_methods.au",
        include_str!("../../../examples/strings/string_methods.au"),
    ),
    (
        "examples/numbers/numeric_builtins.au",
        include_str!("../../../examples/numbers/numeric_builtins.au"),
    ),
    (
        "examples/collections/dict_basics.au",
        include_str!("../../../examples/collections/dict_basics.au"),
    ),
    (
        "examples/collections/set_basics.au",
        include_str!("../../../examples/collections/set_basics.au"),
    ),
    (
        "examples/strings/string_parsing_and_formatting.au",
        include_str!("../../../examples/strings/string_parsing_and_formatting.au"),
    ),
    (
        "examples/traits/generic_trait_bounds.au",
        include_str!("../../../examples/traits/generic_trait_bounds.au"),
    ),
    (
        "examples/traits/operator_traits.au",
        include_str!("../../../examples/traits/operator_traits.au"),
    ),
    (
        "examples/traits/ordering_traits.au",
        include_str!("../../../examples/traits/ordering_traits.au"),
    ),
    (
        "examples/basics/copy_return_selection.au",
        include_str!("../../../examples/basics/copy_return_selection.au"),
    ),
    (
        "examples/io/process_run.au",
        include_str!("../../../examples/io/process_run.au"),
    ),
    (
        "examples/io/process_pipes.au",
        include_str!("../../../examples/io/process_pipes.au"),
    ),
];
const ADDITIONAL_EXAMPLE_CASES: &[(&str, &str, &str)] = &[
    (
        "examples/basic_addition.au",
        include_str!("../../../examples/basic_addition.au"),
        "16\n",
    ),
    (
        "examples/bytes/codecs_and_hashing.au",
        include_str!("../../../examples/bytes/codecs_and_hashing.au"),
        "4175726120f09f8c8c\nAura 🌌\nAAH+/w==\n0001feff\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n4175726120f09f8c8c\n[0, 1, 254, 255]\n",
    ),
    (
        "examples/basics/assertions.au",
        include_str!("../../../examples/basics/assertions.au"),
        "checking\nall assertions passed\n",
    ),
    (
        "examples/basics/multiline_expressions.au",
        include_str!("../../../examples/basics/multiline_expressions.au"),
        "80\n20\n",
    ),
    (
        "examples/control_flow/conditional_expressions.au",
        include_str!("../../../examples/control_flow/conditional_expressions.au"),
        "ready\nhigh\nmid\nlow\n",
    ),
    (
        "examples/basics/borrow_parameters.au",
        include_str!("../../../examples/basics/borrow_parameters.au"),
        "41\n42\n42\n",
    ),
    (
        "examples/basics/named_arguments.au",
        include_str!("../../../examples/basics/named_arguments.au"),
        "hello, aura\n7\n",
    ),
    (
        "examples/basics/named_builtin_arguments.au",
        include_str!("../../../examples/basics/named_builtin_arguments.au"),
        "10\n",
    ),
    (
        "examples/basics/none_values.au",
        include_str!("../../../examples/basics/none_values.au"),
        "1\n",
    ),
    (
        "examples/basics/simple_example.au",
        include_str!("../../../examples/basics/simple_example.au"),
        "Ayoola Olafenwa\n834.6\n",
    ),
    (
        "examples/classes/copy_class.au",
        include_str!("../../../examples/classes/copy_class.au"),
        "1\n2\n",
    ),
    (
        "examples/classes/indirect_recursive.au",
        include_str!("../../../examples/classes/indirect_recursive.au"),
        "2\n",
    ),
    (
        "examples/classes/mutating_methods.au",
        include_str!("../../../examples/classes/mutating_methods.au"),
        "6\n1\n",
    ),
    (
        "examples/collections/list_basics.au",
        include_str!("../../../examples/collections/list_basics.au"),
        "3\n1\n2\n2\n20\n1\n99\nfalse\n",
    ),
    (
        "examples/collections/list_iteration.au",
        include_str!("../../../examples/collections/list_iteration.au"),
        "Ada\nGrace\n2\n4\n5\n2\n",
    ),
    (
        "examples/collections/list_polish.au",
        include_str!("../../../examples/collections/list_polish.au"),
        "Ada\nGrace\ntrue\n4\n1\n14\n13\n12\n11\ntrue\n100\ntrue\ntrue\n",
    ),
    (
        "examples/collections/slices.au",
        include_str!("../../../examples/collections/slices.au"),
        "[20, 30]\n[10, 20]\n[30, 40]\n[10, 20, 30, 40]\n[10, 20, 30, 40]\n[99, 30]\n🎉\nA🎉\n🎉Z\nA🎉Z\nA🎉Z\n",
    ),
    (
        "examples/collections/new_lists.au",
        include_str!("../../../examples/collections/new_lists.au"),
        "[ada, bo, cy]\n[ada, cy, bo]\n[bo, ada, cy]\n[3]\n[0, 1, 2]\n[cy, ada, bo, di]\n[0, 0, 0]\n[bo, ada, cy]\ndesserts\n[cy, ada, bo, eve]\n[cy, ada, bo]\n",
    ),
    (
        "examples/collections/span_views.au",
        include_str!("../../../examples/collections/span_views.au"),
        "18\n27\n3\n[1, 5, 7]\n[4, 9, 1, 5, 7]\n[40, 90, 1, 5, 7]\n[90, 1, 5]\ntrue\n",
    ),
    (
        "examples/concurrency/queue_iteration.au",
        include_str!("../../../examples/concurrency/queue_iteration.au"),
        "1\n2\n",
    ),
    (
        "examples/concurrency/task_group_start.au",
        include_str!("../../../examples/concurrency/task_group_start.au"),
        "2\n4\n6\n",
    ),
    (
        "examples/concurrency/queue_timeout.au",
        include_str!("../../../examples/concurrency/queue_timeout.au"),
        "timeout\n",
    ),
    (
        "examples/concurrency/bounded_queue.au",
        include_str!("../../../examples/concurrency/bounded_queue.au"),
        "queued 1\nqueued 2\n3\n",
    ),
    (
        "examples/concurrency/queue_get_timeout_named.au",
        include_str!("../../../examples/concurrency/queue_get_timeout_named.au"),
        "Poll.Unavailable\n",
    ),
    (
        "examples/control_flow.au",
        include_str!("../../../examples/control_flow.au"),
        "ok\n",
    ),
    (
        "examples/control_flow/boolean_logic.au",
        include_str!("../../../examples/control_flow/boolean_logic.au"),
        "ready\ntrue\n",
    ),
    (
        "examples/control_flow/match_literals.au",
        include_str!("../../../examples/control_flow/match_literals.au"),
        "negative\nzero\nmany\nyes\nno\nrepo\nother\n",
    ),
    (
        "examples/enums/match_borrow.au",
        include_str!("../../../examples/enums/match_borrow.au"),
        "ok\n",
    ),
    (
        "examples/error_handling/try_result.au",
        include_str!("../../../examples/error_handling/try_result.au"),
        "6\ndivision by zero\n",
    ),
    (
        "examples/generics/generic_constructor_specialization.au",
        include_str!("../../../examples/generics/generic_constructor_specialization.au"),
        "42\n",
    ),
    (
        "examples/io/tcp_echo.au",
        include_str!("../../../examples/io/tcp_echo.au"),
        "echo:ping\n",
    ),
    (
        "examples/io/bytes_file_io.au",
        include_str!("../../../examples/io/bytes_file_io.au"),
        "4\n65\n67\n5\n68\n",
    ),
    (
        "examples/io/atomic_save.au",
        include_str!("../../../examples/io/atomic_save.au"),
        "second\nfalse\nio.Error.NotFound\n",
    ),
    (
        "examples/io/tcp_bytes.au",
        include_str!("../../../examples/io/tcp_bytes.au"),
        "4\n116\n",
    ),
    (
        "examples/io/udp_echo.au",
        include_str!("../../../examples/io/udp_echo.au"),
        "udp:ping\nping\n",
    ),
    (
        "examples/io/http_roundtrip.au",
        include_str!("../../../examples/io/http_roundtrip.au"),
        "200\nPOST:/hello:body:ok\n",
    ),
    (
        "examples/io/websocket_roundtrip.au",
        include_str!("../../../examples/io/websocket_roundtrip.au"),
        "ws:hi\n",
    ),
    (
        "examples/numbers/uint128_values.au",
        include_str!("../../../examples/numbers/uint128_values.au"),
        "340282366920938463463374607431768211455\n340282366920938463463374607431768211455\n",
    ),
    (
        "examples/numbers/unary_minus.au",
        include_str!("../../../examples/numbers/unary_minus.au"),
        "-5\n-3.5\n2\n",
    ),
    (
        "examples/point.au",
        include_str!("../../../examples/point.au"),
        "5.0\n",
    ),
    (
        "examples/simple_addition.au",
        include_str!("../../../examples/simple_addition.au"),
        "156\n",
    ),
    (
        "examples/strings/borrow_str.au",
        include_str!("../../../examples/strings/borrow_str.au"),
        "Hello, Aura\n",
    ),
    (
        "examples/strings/f_strings.au",
        include_str!("../../../examples/strings/f_strings.au"),
        "Hello, Aura 42\n",
    ),
    (
        "examples/strings/string_clone.au",
        include_str!("../../../examples/strings/string_clone.au"),
        "aura\n",
    ),
    (
        "examples/top_level_addition.au",
        include_str!("../../../examples/top_level_addition.au"),
        "16\n",
    ),
    (
        "examples/traits/generic_trait_impl.au",
        include_str!("../../../examples/traits/generic_trait_impl.au"),
        "11\n",
    ),
    (
        "examples/traits/specialized_trait_dispatch.au",
        include_str!("../../../examples/traits/specialized_trait_dispatch.au"),
        "7\nhi\n",
    ),
    (
        "examples/traits/trait_associated_factory.au",
        include_str!("../../../examples/traits/trait_associated_factory.au"),
        "7\n",
    ),
    (
        "examples/traits/associated_through_type_param.au",
        include_str!("../../../examples/traits/associated_through_type_param.au"),
        "443\nnot a mode: append\n",
    ),
    (
        "examples/json/typed_codec.au",
        include_str!("../../../examples/json/typed_codec.au"),
        "search aura limit 3\n{\"limit\":3,\"query\":\"aura\"}\n$: missing field `query`\n$.query: expected string, found another kind\n$: expected object, found another kind\n{\"properties\":{\"limit\":{\"type\":\"integer\"},\"query\":{\"type\":\"string\"}},\"type\":\"object\"}\n",
    ),
    (
        "examples/json/derived_codec.au",
        include_str!("../../../examples/json/derived_codec.au"),
        "search aura limit 10 filters 1\n{\"cursor\":null,\"filters\":[{\"field\":\"lang\",\"values\":[\"en\"]}],\"limit\":10,\"query\":\"aura\",\"sort\":\"Relevance\"}\n$.limit: number out of range for uint8\n$.filters[0].values[0]: expected string, found integer\n$.sort: unknown variant `Oldest`\n$: unknown field `page`\n{\"$defs\":{\"Filter\":{\"additionalProperties\":false,\"properties\":{\"field\":{\"type\":\"string\"},\"values\":{\"items\":{\"type\":\"string\"},\"type\":\"array\"}},\"required\":[\"field\",\"values\"],\"type\":\"object\"},\"Sort\":{\"enum\":[\"Relevance\",\"Newest\"]}},\"additionalProperties\":false,\"properties\":{\"cursor\":{\"anyOf\":[{\"type\":\"string\"},{\"type\":\"null\"}]},\"filters\":{\"items\":{\"$ref\":\"#/$defs/Filter\"},\"type\":\"array\"},\"limit\":{\"maximum\":255,\"minimum\":0,\"type\":\"integer\"},\"query\":{\"type\":\"string\"},\"sort\":{\"$ref\":\"#/$defs/Sort\"}},\"required\":[\"query\"],\"type\":\"object\"}\n",
    ),
    (
        "examples/traits/builtin_target_traits.au",
        include_str!("../../../examples/traits/builtin_target_traits.au"),
        "list of 2\ntext of 5\n",
    ),
    (
        "examples/control_flow/membership_and_chains.au",
        include_str!("../../../examples/control_flow/membership_and_chains.au"),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\n",
    ),
    (
        "examples/control_flow/enumerate_and_zip.au",
        include_str!("../../../examples/control_flow/enumerate_and_zip.au"),
        "0: alpha\n1: beta\nalpha:80\nbeta:443\n3\n",
    ),
    (
        "examples/basics/len_and_str.au",
        include_str!("../../../examples/basics/len_and_str.au"),
        "2\n4\n2\n[alpha, beta]\n",
    ),
    (
        "examples/basics/decorators.au",
        include_str!("../../../examples/basics/decorators.au"),
        "evaluate offset(100)\nevaluate offset(10)\napply offset(10)\napply offset(100)\n112\ncall 2\ncall 1\ncall 0\n0\n",
    ),
    (
        "examples/basics/stored_closures.au",
        include_str!("../../../examples/basics/stored_closures.au"),
        "slow: 1\nover the limit: 2\n1\n12\ntrue\n",
    ),
    (
        "examples/basics/retry_decorator.au",
        include_str!("../../../examples/basics/retry_decorator.au"),
        "8080\nattempt 1 failed\nattempt 2 failed\nbad port http\n",
    ),
];

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let unique = format!(
            "{}-{}-{}",
            prefix,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system time should be after unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("failed to create temp dir");
        Self { path }
    }

    fn path(&self) -> &PathBuf {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn zero_exit_value() -> Value {
    Value::Int(crate::integer::IntegerValue::zero())
}

#[test]
fn source_overlays_replace_imported_files_for_one_scope() {
    let temp = TempDir::new("aura-source-overlays");
    let library = temp.path().join("library.au");
    fs::write(&library, "public def answer() -> int64:\n    return 42\n").expect("write library");
    let main = temp.path().join("main.au");
    let main_source = "from library import answer\n\ndef main():\n    print(answer() + 1)\n";
    fs::write(&main, main_source).expect("write main");
    check_path_with_source(&main, main_source).expect("the files on disk check");

    let text_library = "public def answer() -> str:\n    return \"forty-two\"\n";
    let overlays = || [(library.clone(), text_library.to_string())];
    let overlaid = crate::with_source_overlays(overlays(), || {
        let inner = crate::with_source_overlays(Vec::new(), || {
            check_path_with_source(&main, main_source).is_ok()
        });
        assert!(
            inner,
            "a nested scope without overlays reads the files on disk"
        );
        check_path_with_source(&main, main_source)
    });
    assert!(
        overlaid.is_err(),
        "the overlay text replaces the imported file on disk"
    );
    let analysis =
        crate::with_source_overlays(overlays(), || analyze_path_source(&main, main_source));
    assert_eq!(analysis.diagnostics.len(), 1, "{:?}", analysis.diagnostics);
    check_path_with_source(&main, main_source).expect("overlays end with their scope");

    let entry_overlay = crate::with_source_overlays(
        [(
            main.clone(),
            "def main():\n    print(missing)\n".to_string(),
        )],
        || check_path_with_source(&main, main_source),
    );
    assert!(
        entry_overlay.is_ok(),
        "the requested source wins over an overlay for the same file"
    );
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("compiler crate should live under repo root")
        .to_path_buf()
}

fn run_with_large_stack<T, F>(operation: F) -> T
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(operation)
        .expect("large-stack helper thread should spawn")
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

enum TimedCaseOutcome<T> {
    Completed(T),
    Panicked,
}

fn run_corpus_case_with_timeout<T, F>(
    operation: &str,
    path: &std::path::Path,
    action: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let timeout = corpus_case_timeout_for_environment(
        cfg!(coverage),
        std::env::var_os("GITHUB_ACTIONS").is_some(),
    );
    run_corpus_case_with_timeout_duration(operation, path, timeout, action)
}

/// How long a case may run before it counts as hung. The slowest example
/// takes 20 s in an unoptimized compiler on an idle machine, and a hosted
/// runner shares its cores with the rest of the tests.
fn corpus_case_timeout_for_environment(coverage: bool, hosted_ci: bool) -> StdDuration {
    let local = StdDuration::from_secs(10);
    if coverage || hosted_ci {
        local.saturating_mul(12)
    } else {
        local
    }
}

fn run_corpus_case_with_timeout_duration<T, F>(
    operation: &str,
    path: &std::path::Path,
    timeout: StdDuration,
    action: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let handle = thread::Builder::new()
        .name(format!("aura-corpus-{operation}"))
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let outcome = match catch_unwind(AssertUnwindSafe(action)) {
                Ok(value) => TimedCaseOutcome::Completed(value),
                Err(_) => TimedCaseOutcome::Panicked,
            };
            let _ = sender.send(outcome);
        })
        .map_err(|error| {
            format!(
                "failed to start {operation} for {}: {error}",
                path.display()
            )
        })?;

    match receiver.recv_timeout(timeout) {
        Ok(TimedCaseOutcome::Completed(value)) => {
            handle.join().map_err(|_| {
                format!(
                    "{operation} helper thread panicked after reporting completion for {}",
                    path.display()
                )
            })?;
            Ok(value)
        }
        Ok(TimedCaseOutcome::Panicked) => {
            let _ = handle.join();
            Err(format!("{operation} panicked for {}", path.display()))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "{operation} timed out after {} milliseconds for {}",
            timeout.as_millis(),
            path.display()
        )),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(format!(
            "{operation} helper disconnected for {}",
            path.display()
        )),
    }
}

#[test]
fn corpus_case_timeout_reports_the_operation_and_path() {
    let path = PathBuf::from("slow.au");
    let error = run_corpus_case_with_timeout_duration(
        "runtime probe",
        &path,
        StdDuration::from_millis(10),
        || thread::sleep(StdDuration::from_millis(100)),
    )
    .expect_err("slow corpus operation should time out");
    assert!(error.contains("runtime probe timed out"));
    assert!(error.contains("slow.au"));
}

#[test]
fn corpus_case_timeout_scales_for_coverage_and_hosted_ci() {
    assert_eq!(
        corpus_case_timeout_for_environment(false, false),
        StdDuration::from_secs(10)
    );
    assert_eq!(
        corpus_case_timeout_for_environment(true, false),
        StdDuration::from_secs(120)
    );
    assert_eq!(
        corpus_case_timeout_for_environment(false, true),
        StdDuration::from_secs(120)
    );
    assert_eq!(
        corpus_case_timeout_for_environment(true, true),
        StdDuration::from_secs(120)
    );
}

fn escape_aura_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "linux")]
fn current_process_thread_count() -> usize {
    fs::read_dir("/proc/self/task")
        .expect("linux thread directory should exist")
        .count()
}

#[cfg(target_os = "macos")]
fn current_process_thread_count() -> usize {
    let output = Command::new("ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps should report process threads");
    assert!(
        output.status.success(),
        "ps should succeed when counting threads"
    );
    let stdout = String::from_utf8(output.stdout).expect("ps output should be utf-8");
    stdout.lines().skip(1).count()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn current_process_thread_count() -> usize {
    1
}

fn type_ref(name: &str) -> TypeRef {
    TypeRef::named(name, vec![], false, crate::diag::Span::new(1, 1))
}

fn named_ref_name(type_ref: &TypeRef) -> &str {
    type_ref
        .named_parts()
        .map(|(name, _)| name)
        .expect("test expected a named type reference")
}

fn collect_aura_files(dir: &PathBuf) -> Vec<PathBuf> {
    let mut files = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("failed to read {}: {}", dir.display(), error))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let is_aura = path.extension().and_then(|ext| ext.to_str()) == Some("au");
            if is_aura {
                Some(path)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

fn collect_aura_files_recursive(dir: &std::path::Path) -> Vec<PathBuf> {
    fn visit(dir: &std::path::Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("failed to read {}: {}", dir.display(), error))
        {
            let path = entry
                .unwrap_or_else(|error| {
                    panic!("failed to read entry under {}: {}", dir.display(), error)
                })
                .path();
            if path.is_dir() {
                visit(&path, files);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) == Some("au") {
                files.push(path);
            }
        }
    }

    let mut files = Vec::new();
    visit(dir, &mut files);
    files.sort();
    files
}

fn should_execute_runtime_corpus_case(path: &std::path::Path) -> bool {
    let root = repo_root();
    let relative = path
        .strip_prefix(&root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    !include_str!("../tests/runtime-corpus-exclusions.txt")
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('|'))
        .any(|(excluded, _reason)| excluded.trim() == relative)
}

#[test]
fn runtime_corpus_exclusions_are_explicit_not_filename_heuristics() {
    let root = repo_root();
    assert!(
        should_execute_runtime_corpus_case(&root.join("test_edge/test09_sleep.au")),
        "short sleep fixtures should execute even when their filename contains sleep"
    );
    assert!(
        !should_execute_runtime_corpus_case(&root.join("test_recheck/gap4b_minute_literal.au")),
        "the explicit one-minute fixture should remain classified as a long-running case"
    );
}

#[test]
fn path_wrapper_functions_cover_success_and_loader_error_paths() {
    let temp = TempDir::new("aura-lib-coverage");
    let main_path = temp.path().join("main.au");
    fs::write(&main_path, "def main():\n    print(1)\n").expect("failed to write main file");

    check_source(
        "from fs import exists\n\ndef main() -> None:\n    if exists(\"missing\"):\n        pass\n",
    )
    .expect("source-level builtin from imports should type-check");
    let duplicate_source_builtin = check_source("from fs import exists\nfrom fs import exists\n")
        .expect_err("duplicate source-level builtin imports should fail");
    assert!(duplicate_source_builtin
        .message
        .contains("duplicate import binding `exists`"));
    let duplicate_source_module_alias = check_source("import fs as files\nimport fs as files\n")
        .expect_err("duplicate source-level builtin module aliases should fail");
    assert!(duplicate_source_module_alias
        .message
        .contains("duplicate import binding `files`"));
    let missing_source_builtin =
        check_source("from fs import definitely_missing\n").expect_err("unknown builtin export");
    assert!(missing_source_builtin
        .message
        .contains("module `fs` has no export named `definitely_missing`"));

    let builtin_from_path = temp.path().join("builtin_from.au");
    fs::write(
        &builtin_from_path,
        "from fs import exists\n\ndef main() -> None:\n    if exists(\"missing\"):\n        pass\n",
    )
    .expect("failed to write builtin-from import file");
    check_path(&builtin_from_path).expect("path-level builtin from imports should type-check");

    let duplicate_builtin_from_path = temp.path().join("duplicate_builtin_from.au");
    fs::write(
        &duplicate_builtin_from_path,
        "from fs import exists\nfrom fs import exists\n",
    )
    .expect("failed to write duplicate builtin-from import file");
    let duplicate_builtin = check_path(&duplicate_builtin_from_path)
        .expect_err("duplicate path-level builtin from imports should fail");
    assert!(duplicate_builtin
        .message
        .contains("duplicate import binding `exists`"));

    let missing_builtin_from_path = temp.path().join("missing_builtin_from.au");
    fs::write(
        &missing_builtin_from_path,
        "from fs import definitely_missing\n",
    )
    .expect("failed to write missing builtin-from import file");
    let missing_builtin = check_path(&missing_builtin_from_path)
        .expect_err("unknown path-level builtin from imports should fail");
    assert!(missing_builtin
        .message
        .contains("module `fs` has no export named `definitely_missing`"));

    let non_builtin_from =
        parse_source("from local import Thing\n").expect("non-builtin from import should parse");
    assert!(builtin_imports(&non_builtin_from)
        .expect("non-builtin from imports should be ignored by builtin collection")
        .is_empty());

    check_path(&main_path).expect("check_path should succeed");
    check_path_with_source(&main_path, "def main():\n    print(2)\n")
        .expect("check_path_with_source should succeed");

    let path_output = run_path(&main_path).expect("run_path should succeed");
    assert_eq!(path_output.stdout, "1\n");
    let override_output = run_path_with_source(&main_path, "def main():\n    print(2)\n")
        .expect("run_path_with_source should succeed");
    assert_eq!(override_output.stdout, "2\n");

    lower_path_to_mir(&main_path).expect("lower_path_to_mir should succeed");
    lower_path_with_source_to_mir(&main_path, "def main():\n    print(4)\n")
        .expect("lower_path_with_source_to_mir should succeed");

    let cyclic_dir = TempDir::new("aura-lib-cycle");
    let a_path = cyclic_dir.path().join("a.au");
    let b_path = cyclic_dir.path().join("b.au");
    fs::write(&a_path, "import b\n\ndef main():\n    pass\n").expect("write a");
    fs::write(&b_path, "import a\n\ndef helper():\n    pass\n").expect("write b");
    let cyclic = check_path(&a_path).expect_err("cyclic imports should fail");
    assert!(cyclic.message.contains("cyclic import involving"));
}

#[test]
fn module_loader_package_qualification_ignores_paths_outside_graph_sources() {
    let temp = TempDir::new("aura-lib-package-qualification");
    let src_dir = temp.path().join("src");
    fs::create_dir_all(&src_dir).expect("failed to create package src");
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"rootpkg\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .expect("failed to write manifest");
    let main_path = src_dir.join("main.au");
    fs::write(&main_path, "def main():\n    pass\n").expect("failed to write main module");

    let loader = ModuleLoader::new(&main_path).expect("package loader should initialize");
    let canonical_main =
        aura_core::host_path::canonicalize(&main_path).expect("main path should canonicalize");
    assert_eq!(loader.module_name_for_path(&canonical_main), "main");
    let mut program = check_source("def main():\n    pass\n").expect("program should check");
    let outside_path = temp.path().join("outside.au");
    fs::write(&outside_path, "def helper():\n    pass\n").expect("failed to write outside file");
    loader.qualify_program_imported_modules(&outside_path, &mut program);
    assert!(program.imported_modules.is_empty());
    loader.qualify_program_imported_modules(&canonical_main, &mut program);
    assert!(program.imported_modules.is_empty());
}

#[test]
fn a_local_file_with_a_standard_module_name_is_named_in_the_error() {
    let temp = TempDir::new("aura-local-metrics");
    let main = temp.path().join("main.au");
    fs::write(
        temp.path().join("metrics.au"),
        "public def page() -> str:\n    return \"mine\"\n",
    )
    .expect("write local module");
    let explains = |source: &str| {
        fs::write(&main, source).expect("write main");
        let error = check_path(&main).expect_err("the standard module has no such name");
        let told = |help: &[String]| {
            help.iter()
                .any(|line| line.contains("does not read the local file `metrics.au`"))
        };
        let analysis = analyze_path_source(&main, source);
        assert_eq!(
            told(&error.help),
            analysis
                .diagnostics
                .iter()
                .any(|diagnostic| told(&diagnostic.help)),
            "{source}"
        );
        told(&error.help)
    };
    for source in [
        "import metrics\n\ndef main():\n    print(metrics.page())\n",
        "from metrics import page\n\ndef main():\n    print(page())\n",
        "import metrics\n\ndef show(page: metrics.Page):\n    pass\n",
    ] {
        assert!(explains(source), "{source}");
    }
    // Another error in the same file says nothing of the module.
    assert!(!explains(
        "import metrics\n\ndef main():\n    print(missing)\n"
    ));
}

#[test]
fn module_constant_plan_is_dependency_first_import_ordered_and_diamond_safe() {
    let temp = TempDir::new("aura-module-constant-plan");
    let main_path = temp.path().join("main.au");
    fs::write(temp.path().join("shared.au"), "public marker = 1\n").expect("write shared module");
    fs::write(
        temp.path().join("beta.au"),
        "import shared\npublic marker = shared.marker + 1\n",
    )
    .expect("write beta module");
    fs::write(
        temp.path().join("alpha.au"),
        "import shared\npublic marker = shared.marker + 2\n",
    )
    .expect("write alpha module");
    fs::write(
        &main_path,
        "import beta\nimport alpha\nroot = beta.marker + alpha.marker\n\ndef main():\n    print(root)\n",
    )
    .expect("write entry module");

    let program = check_path(&main_path).expect("constant modules should check");
    let plan = program
        .constant_init_plan
        .iter()
        .map(|constant| format!("{}::{}", constant.module_name, constant.decl.name))
        .collect::<Vec<_>>();
    assert_eq!(
        plan,
        [
            "shared::marker",
            "beta::marker",
            "alpha::marker",
            "main::root",
        ]
    );

    let mir = lower_path_to_mir(&main_path).expect("constant modules should lower");
    assert_eq!(
        mir.constants
            .iter()
            .map(|constant| constant.key.as_str())
            .collect::<Vec<_>>(),
        plan
    );
}

#[test]
fn module_constant_plan_reports_an_entry_missing_from_the_loader_cache() {
    let temp = TempDir::new("aura-module-constant-plan-missing-cache");
    let main_path = temp.path().join("main.au");
    fs::write(&main_path, "root = 1\n").expect("write entry module");
    let loader = ModuleLoader::new(&main_path).expect("package loader should initialize");

    let error = loader
        .build_constant_init_plan(&main_path, &mut |_, _| {})
        .expect_err("an unloaded entry must not produce a partial constant plan");
    assert!(
        error
            .message
            .contains("constant initialization plan is missing loaded module"),
        "unexpected invariant diagnostic: {error:?}"
    );
    // The loader names the module by its resolved path.
    let resolved = aura_core::host_path::canonicalize(&main_path).expect("the module exists");
    assert!(
        error.message.contains(&resolved.display().to_string()),
        "the invariant diagnostic should identify the missing module: {error:?}"
    );
}

#[test]
fn imported_rng_clone_obligations_and_qualified_wrapper_identity_survive_namespaces() {
    let temp = TempDir::new("aura-rng-clone-obligation-imports");
    let utils_path = temp.path().join("utils.au");
    let wrapped_path = temp.path().join("wrapped.au");
    let other_path = temp.path().join("other.au");
    fs::write(
        &utils_path,
        r#"public def duplicate[T](values: list[T]) -> list[T]:
    return values.copy()

public class Duplicator:
    public def duplicate[T](values: list[T]) -> list[T]:
        return values.copy()
"#,
    )
    .expect("write generic clone helper module");
    fs::write(
        &wrapped_path,
        r#"import random

public class Holder:
    public generator: random.Rng

public enum Status:
    Value(random.Rng)
"#,
    )
    .expect("write wrapped Rng module");
    fs::write(
        &other_path,
        r#"import random

public class Holder:
    public generator: int64

public enum Status:
    Value(int64)
"#,
    )
    .expect("write same-leaf nominal collision module");

    let safe_path = temp.path().join("safe.au");
    fs::write(
        &safe_path,
        r#"import utils
from utils import Duplicator

def main() -> int32:
    values = [1, 2]
    function_copies = utils.duplicate(values)
    method_copies = Duplicator.duplicate(values)
    print(function_copies)
    print(method_copies)
    return 0
"#,
    )
    .expect("write safe imported generic use");
    check_path(&safe_path).expect("safe imported function and method instantiations should check");

    for (file_name, extra_import, helper) in [
        ("bad_function.au", "", "utils.duplicate"),
        (
            "bad_method.au",
            "from utils import Duplicator\n",
            "Duplicator.duplicate",
        ),
    ] {
        let path = temp.path().join(file_name);
        fs::write(
            &path,
            format!(
                "import random\nimport utils\n{extra_import}\ndef main() -> int32:\n    values = [random.Rng(seed=1)]\n    copies = {helper}(values)\n    print(copies)\n    return 0\n"
            ),
        )
        .expect("write rejected imported generic use");
        let error = check_path(&path)
            .expect_err("imported clone obligations must reject Rng instantiations");
        assert_eq!(error.code, "AU3007", "unexpected diagnostic for {helper}");
    }

    let collision_path = temp.path().join("collision.au");
    fs::write(
        &collision_path,
        r#"import random
import other
import wrapped

class Holder:
    value: int32

def main() -> int32:
    holders = [wrapped.Holder(random.Rng(seed=1))]
    copies = holders.copy()
    print(copies)
    return 0
"#,
    )
    .expect("write qualified wrapper collision use");
    let collision = check_path(&collision_path)
        .expect_err("a qualified imported wrapper must not collapse to a same-leaf local class");
    assert_eq!(collision.code, "AU3007");
    assert!(collision.message.contains("wrapped.Holder"));

    let enum_collision_path = temp.path().join("enum_collision.au");
    fs::write(
        &enum_collision_path,
        r#"import random
import other
import wrapped

enum Status:
    Ready

def main() -> int32:
    statuses = [wrapped.Status.Value(random.Rng(seed=1))]
    copies = statuses.copy()
    print(copies)
    return 0
"#,
    )
    .expect("write qualified enum collision use");
    let enum_collision = check_path(&enum_collision_path)
        .expect_err("a qualified imported enum must not collapse to a same-leaf local enum");
    assert_eq!(enum_collision.code, "AU3007");
    assert!(enum_collision.message.contains("wrapped.Status"));

    let from_import_path = temp.path().join("from_import.au");
    fs::write(
        &from_import_path,
        r#"import random
from wrapped import Holder

def make() -> Holder:
    return Holder(random.Rng(seed=1))

def main() -> int32:
    holders = [make()]
    copies = holders.copy()
    print(copies)
    return 0
"#,
    )
    .expect("write from-import constructor use");
    let from_import = check_path(&from_import_path).expect_err(
        "a from-import constructor result must retain its defining module's nominal identity",
    );
    assert_eq!(from_import.code, "AU3007");
    assert!(from_import.message.contains("wrapped.Holder"));
}

#[test]
fn imported_same_leaf_class_identity_survives_mir_and_direct_lowering() {
    let temp = TempDir::new("aura-imported-same-leaf-class-identity");
    let named_path = temp.path().join("named.au");
    let remote_path = temp.path().join("remote.au");
    let main_path = temp.path().join("main.au");
    fs::write(
        &named_path,
        r#"public trait Named:
    def name(self) -> str
"#,
    )
    .expect("write shared trait module");
    fs::write(
        &remote_path,
        r#"from named import Named

public class User:
    public label: str

    public def associated() -> str:
        return "remote-associated"

    public def inherent(self) -> str:
        return f"remote-inherent:{self.label}"

impl Named for User:
    def name(self) -> str:
        return f"remote:{self.label}"
"#,
    )
    .expect("write remote same-leaf class module");
    fs::write(
        &main_path,
        r#"from named import Named
import remote

class User:
    label: str

    def associated() -> str:
        return "local-associated"

    def inherent(self) -> str:
        return f"local-inherent:{self.label}"

impl Named for User:
    def name(self) -> str:
        return f"local:{self.label}"

def main() -> int32:
    local = User(label="L")
    imported = remote.User(label="R")
    print(User.associated())
    print(remote.User.associated())
    print(local.inherent())
    print(imported.inherent())
    print(local.name())
    print(imported.name())
    return 0
"#,
    )
    .expect("write same-leaf dispatch entry module");

    let output = run_path(&main_path).expect("same-leaf class identities should run distinctly");
    assert_eq!(
        output.stdout,
        "local-associated\nremote-associated\nlocal-inherent:L\nremote-inherent:R\nlocal:L\nremote:R\n"
    );

    let mir = lower_path_to_mir(&main_path).expect("same-leaf class identities should lower");
    assert!(mir.classes.iter().any(|class| class.name == "User"));
    assert!(mir.classes.iter().any(|class| class.name == "remote.User"));
    assert!(emit_host_native_object(&mir).is_ok());
}

#[test]
fn qualified_inherent_associated_methods_use_class_type_arguments_for_clone_safety() {
    let temp = TempDir::new("aura-qualified-associated-clone-safety");
    let factory_path = temp.path().join("factory.au");
    fs::write(
        &factory_path,
        r#"public class Factory[T]:
    public def probe() -> int32:
        values = list[T]()
        copies = values.copy()
        print(copies)
        return 0
"#,
    )
    .expect("write generic associated-method module");

    let safe_path = temp.path().join("safe.au");
    fs::write(
        &safe_path,
        r#"import factory

def main() -> int32:
    print(factory.Factory[int64].probe())
    with group = TaskGroup():
        group.start_soon(factory.Factory[int64].probe)
    return 0
"#,
    )
    .expect("write safe qualified associated-method use");
    check_path(&safe_path)
        .expect("a qualified associated method should use its safe class specialization");

    let unsafe_path = temp.path().join("unsafe.au");
    fs::write(
        &unsafe_path,
        r#"import factory
import random

def main() -> int32:
    print(factory.Factory[random.Rng].probe())
    return 0
"#,
    )
    .expect("write unsafe qualified associated-method use");
    let error = check_path(&unsafe_path)
        .expect_err("a qualified associated method must reject an unsafe class specialization");
    assert_eq!(error.code, "AU3007");
    assert!(error.message.contains("non-cloneable `random.Rng`"));

    let task_path = temp.path().join("unsafe_task.au");
    fs::write(
        &task_path,
        r#"import factory
import random

def main() -> int32:
    with group = TaskGroup():
        group.start_soon(factory.Factory[random.Rng].probe)
    return 0
"#,
    )
    .expect("write unsafe qualified associated-method task target");
    let task_error = check_path(&task_path).expect_err(
        "a qualified associated-method task target must reject an unsafe specialization",
    );
    assert_eq!(task_error.code, "AU3007");
    assert!(task_error.message.contains("non-cloneable `random.Rng`"));
}

#[test]
fn module_loader_helper_functions_cover_namespace_and_export_paths() {
    let temp = TempDir::new("aura-lib-helpers");
    let pkg_dir = temp.path().join("pkg");
    fs::create_dir_all(&pkg_dir).expect("failed to create pkg dir");
    let user_path = pkg_dir.join("user.au");
    let named_path = pkg_dir.join("named.au");

    fs::write(
        &named_path,
        "public trait Named:\n    def name(self) -> str\n",
    )
    .expect("write named module");
    fs::write(
        &user_path,
        [
            "from pkg.named import Named",
            "",
            "public answer = 42",
            "",
            "public class Box[T]:",
            "    value: T",
            "    public def read(own self) -> T:",
            "        return self.value",
            "",
            "class Hidden:",
            "    value: int32",
            "",
            "public enum Flag[T]:",
            "    Ready",
            "    Value(Box[T])",
            "",
            "enum Secret:",
            "    Hidden",
            "",
            "public trait Show[T]:",
            "    def render(self, other: T) -> str",
            "",
            "trait HiddenTrait:",
            "    def hide(self)",
            "",
            "public def wrap(value: own Box[int32]) -> Box[int32]:",
            "    return value",
            "",
            "def hidden() -> int32:",
            "    return 0",
            "",
            "impl[T] Show[T] for Box[T]:",
            "    def render(self, other: T) -> str:",
            "        return \"ok\"",
        ]
        .join("\n"),
    )
    .expect("write user module");

    let relative_path = pkg_dir
        .strip_prefix(std::env::current_dir().expect("cwd"))
        .unwrap_or(&pkg_dir)
        .join("user.au");
    assert!(absolutize(&relative_path).is_absolute());
    assert_eq!(
        absolutize(&user_path),
        aura_core::host_path::canonicalize(&user_path).expect("user path should canonicalize")
    );
    assert_eq!(
        canonicalize_if_exists(&user_path).expect("existing helper paths should canonicalize"),
        aura_core::host_path::canonicalize(&user_path).expect("user path should canonicalize")
    );
    let canonical_temp =
        aura_core::host_path::canonicalize(temp.path()).expect("temp root should canonicalize");
    let missing_nested = temp.path().join("missing").join("leaf.au");
    assert_eq!(
        absolutize(&missing_nested),
        canonical_temp.join("missing").join("leaf.au")
    );
    assert_eq!(
        canonicalize_if_exists(&temp.path().join("future.au"))
            .expect("missing file under existing root should resolve against root"),
        canonical_temp.join("future.au")
    );
    assert_eq!(
        canonicalize_if_exists(temp.path()).expect("existing roots should canonicalize"),
        canonical_temp
    );
    let missing_leaf = PathBuf::from(format!(
        "aura-lib-missing-leaf-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be monotonic enough for a test")
            .as_nanos()
    ));
    assert_eq!(
        canonicalize_if_exists(&missing_leaf)
            .expect("single missing helper leaves should pass through"),
        missing_leaf
    );

    let inferred_root =
        infer_package_root(&user_path, Some(&fs::read_to_string(&user_path).unwrap()))
            .expect("package root should infer");
    assert_eq!(
        inferred_root,
        aura_core::host_path::canonicalize(temp.path()).expect("temp root should canonicalize")
    );
    assert!(import_exists_from_root(
        temp.path(),
        &["pkg".to_string(), "named".to_string()]
    ));
    assert_eq!(logical_module_name(temp.path(), &user_path), "pkg.user");
    assert!(is_builtin_export_type("str"));
    assert!(is_builtin_export_type("int"));
    assert!(!is_builtin_export_type("Box"));

    let mut program = check_path(&user_path).expect("user module should check");
    assert!(local_item_exists(&program, "Box"));
    assert!(local_item_exists(&program, "answer"));
    assert!(!local_item_exists(&program, "missing"));

    let imported_named = check_path(&named_path).expect("named module should check");
    let remote_namespace =
        exported_namespace(&["pkg".to_string(), "named".to_string()], &imported_named);
    let mut remote_only_namespace = remote_namespace.clone();
    remote_only_namespace.classes.insert(
        "Remote".to_string(),
        program.classes.get("Box").expect("box info").clone(),
    );
    remote_only_namespace.all_classes.insert(
        "Remote".to_string(),
        program.classes.get("Box").expect("box info").clone(),
    );
    program
        .imported_modules
        .insert("named".to_string(), remote_only_namespace.clone().into());
    program.module_name = "pkg.user".to_string();
    program.source_path = Some(user_path.display().to_string());

    let qualified_local = qualify_export_type(
        &program,
        &crate::sema::Type::Named("Box".to_string(), vec![crate::sema::Type::named("int32")]),
    );
    assert_eq!(
        qualified_local,
        crate::sema::Type::Named(
            "pkg.user.Box".to_string(),
            vec![crate::sema::Type::named("int32")]
        )
    );

    let qualified_imported = qualify_export_type(&program, &crate::sema::Type::named("Remote"));
    assert_eq!(
        qualified_imported,
        crate::sema::Type::named("pkg.named.Remote")
    );
    let qualified_function = qualify_export_type(
        &program,
        &crate::sema::Type::Function {
            params: vec![
                crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: "local".to_string(),
                    ty: crate::sema::Type::named("Box"),
                    passing: crate::ast::ReceiverKind::BorrowMut,
                    has_default: true,
                },
                crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: "remote".to_string(),
                    ty: crate::sema::Type::Tuple(vec![crate::sema::Type::named("Remote")]),
                    passing: crate::ast::ReceiverKind::Value,
                    has_default: false,
                },
            ],
            return_type: Box::new(crate::sema::Type::Function {
                params: Vec::new(),
                return_type: Box::new(crate::sema::Type::named("Box")),
            }),
        },
    );
    assert_eq!(
        qualified_function,
        crate::sema::Type::Function {
            params: vec![
                crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: "local".to_string(),
                    ty: crate::sema::Type::named("pkg.user.Box"),
                    passing: crate::ast::ReceiverKind::BorrowMut,
                    has_default: true,
                },
                crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: "remote".to_string(),
                    ty: crate::sema::Type::Tuple(vec![crate::sema::Type::named(
                        "pkg.named.Remote"
                    )]),
                    passing: crate::ast::ReceiverKind::Value,
                    has_default: false,
                },
            ],
            return_type: Box::new(crate::sema::Type::Function {
                params: Vec::new(),
                return_type: Box::new(crate::sema::Type::named("pkg.user.Box")),
            }),
        }
    );

    let mut ambiguous_modules = BTreeMap::new();
    let mut first = remote_namespace.clone();
    first.path = "pkg.named".to_string();
    let mut second = remote_namespace.clone();
    second.path = "pkg.alt".to_string();
    ambiguous_modules.insert(first.name.clone(), first.into());
    ambiguous_modules.insert("alt".to_string(), second.into());
    let mut found = None;
    let mut ambiguous = false;
    find_type_namespace_path(&ambiguous_modules, "Named", &mut found, &mut ambiguous);
    assert!(found.is_some());
    assert!(ambiguous);

    let qualified_ref = qualify_export_type_ref(
        &program,
        &TypeRef::named(
            "Box",
            vec![type_ref("int32")],
            false,
            crate::diag::Span::new(1, 1),
        ),
    );
    assert_eq!(named_ref_name(&qualified_ref), "pkg.user.Box");
    assert_eq!(
        named_ref_name(&qualified_ref.named_parts().expect("named ref").1[0]),
        "int32"
    );
    let qualified_function_ref = qualify_export_type_ref(
        &program,
        &TypeRef::function(
            vec![
                type_ref("Box"),
                TypeRef::tuple(vec![type_ref("Remote")], false, Span::new(1, 1)),
            ],
            TypeRef::function(Vec::new(), type_ref("Box"), Span::new(1, 1)),
            Span::new(1, 1),
        ),
    );
    let (params, nested_return) = qualified_function_ref
        .function_parts()
        .expect("qualified function type should remain structural");
    assert_eq!(named_ref_name(&params[0].ty), "pkg.user.Box");
    assert_eq!(
        named_ref_name(
            &params[1]
                .ty
                .elements()
                .expect("tuple parameter should remain structural")[0]
        ),
        "pkg.named.Remote"
    );
    let (nested_params, return_type) = nested_return
        .function_parts()
        .expect("nested function return should remain structural");
    assert!(nested_params.is_empty());
    assert_eq!(named_ref_name(return_type), "pkg.user.Box");
    assert_eq!(
        named_ref_name(&qualify_export_type_ref(&program, &type_ref("str"))),
        "str"
    );
    assert_eq!(
        qualify_export_type(&program, &crate::sema::Type::TypeParam("T".to_string())),
        crate::sema::Type::TypeParam("T".to_string())
    );
    assert_eq!(
        qualify_export_type(
            &program,
            &crate::sema::Type::Module("pkg.named".to_string())
        ),
        crate::sema::Type::Module("pkg.named".to_string())
    );
    assert_eq!(
        qualify_export_type(&program, &crate::sema::Type::Unit),
        crate::sema::Type::Unit
    );
    let mut type_param_bounds = BTreeMap::new();
    type_param_bounds.insert(
        "T".to_string(),
        vec![type_ref("Box"), type_ref("Remote"), type_ref("str")],
    );
    let qualified_bounds = qualify_export_bounds(&program, &type_param_bounds);
    let qualified_bound_names = qualified_bounds
        .get("T")
        .expect("bounds should preserve type parameter")
        .iter()
        .map(named_ref_name)
        .collect::<Vec<_>>();
    assert_eq!(
        qualified_bound_names,
        vec!["pkg.user.Box", "pkg.named.Remote", "str"]
    );
    let qualified_enum =
        qualify_enum_decl_for_export(&program, &program.enums.get("Flag").expect("flag").decl);
    assert_eq!(
        named_ref_name(&qualified_enum.variants[1].payloads[0].ty),
        "pkg.user.Box"
    );
    let qualified_impl = qualify_impl_decl_for_export(&program, &program.trait_impls[0].decl);
    assert_eq!(qualified_impl.trait_name, "Show");
    assert_eq!(named_ref_name(&qualified_impl.trait_args[0]), "T");

    let mut namespace_map = BTreeMap::new();
    let mut local_namespace = remote_namespace.clone();
    local_namespace.name = "local".to_string();
    local_namespace.path = "pkg.local".to_string();
    namespace_map.insert("named".to_string(), remote_namespace.clone().into());
    namespace_map.insert("local".to_string(), local_namespace.into());
    qualify_imported_module_namespaces(
        &mut namespace_map,
        "dep",
        &BTreeSet::from(["named".to_string()]),
    );
    assert_eq!(
        namespace_map.get("named").expect("dependency alias").path,
        "pkg.named"
    );
    assert_eq!(
        namespace_map.get("local").expect("local namespace").path,
        "dep.pkg.local"
    );

    match exported_binding(&program, "wrap").expect("public function export") {
        crate::sema::ImportedBinding::Function(info) => {
            assert_eq!(named_ref_name(&info.decl.return_type), "pkg.user.Box");
        }
        other => panic!("expected function binding, found {other:?}"),
    }
    assert!(exported_binding(&program, "hidden").is_none());

    let namespace = exported_namespace(&["pkg".to_string(), "user".to_string()], &program);
    assert!(namespace.functions.contains_key("wrap"));
    assert!(namespace.classes.contains_key("Box"));
    assert!(namespace.enums.contains_key("Flag"));
    assert!(namespace.traits.contains_key("Show"));
    assert!(!namespace.functions.contains_key("hidden"));
    assert!(!namespace.classes.contains_key("Hidden"));
    assert_eq!(namespace.path, "pkg.user");

    let root_namespace = exported_namespace(&[], &program);
    assert_eq!(root_namespace.name, "pkg.user");
    assert_eq!(root_namespace.path, "");
    assert!(root_namespace.all_classes.contains_key("Box"));

    let mut bindings = BTreeMap::new();
    insert_namespace_import(
        &mut bindings,
        &[],
        namespace.clone().into(),
        crate::diag::Span::new(1, 1),
    )
    .expect("empty namespace import should be ignored");
    insert_namespace_import(
        &mut bindings,
        &["pkg".to_string()],
        namespace.clone().into(),
        crate::diag::Span::new(1, 1),
    )
    .expect("single-segment namespace import should work");
    insert_namespace_import(
        &mut bindings,
        &["pkg".to_string(), "user".to_string()],
        namespace.clone().into(),
        crate::diag::Span::new(1, 1),
    )
    .expect("nested namespace import should work");
    let root = match bindings.get("pkg").expect("pkg binding") {
        crate::sema::ImportedBinding::Module(root) => root,
        other => panic!("expected module binding, found {other:?}"),
    };
    assert!(root.modules.contains_key("user"));

    bindings.insert(
        "pkg".to_string(),
        crate::sema::ImportedBinding::Function(
            program.functions.get("wrap").expect("wrap info").clone(),
        ),
    );
    let duplicate = insert_namespace_import(
        &mut bindings,
        &["pkg".to_string(), "other".to_string()],
        namespace.into(),
        crate::diag::Span::new(1, 1),
    )
    .expect_err("non-module root bindings should reject namespace imports");
    assert!(duplicate.message.contains("duplicate import binding `pkg`"));
}

#[test]
fn exported_callable_types_are_qualified_in_imported_analysis_hovers() {
    let temp = TempDir::new("aura-lib-exported-callable-analysis");
    let pkg_dir = temp.path().join("pkg");
    fs::create_dir_all(&pkg_dir).expect("failed to create pkg dir");
    let api_path = pkg_dir.join("api.au");
    let main_path = temp.path().join("main.au");
    fs::write(
        &api_path,
        [
            "public class Token:",
            "    public value: int32",
            "",
            "public def identity(value: own Token) -> Token:",
            "    return value",
            "",
            "public def choose(transform: def(own Token) -> Token) -> def(own Token) -> Token:",
            "    return transform",
        ]
        .join("\n"),
    )
    .expect("write exported callable API");
    let source = [
        "import pkg.api",
        "",
        "def main() -> int32:",
        "    selected = pkg.api.choose",
        "    transform = selected(Transform(pkg.api.identity))",
        "    token = pkg.api.Token(value=1)",
        "    result = transform(token)",
        "    print(result.value)",
        "    return 0",
        "type Transform = def(own pkg.api.Token) -> pkg.api.Token",
    ]
    .join("\n");
    fs::write(&main_path, &source).expect("write callable API consumer");

    let analysis = analyze_path_source(&main_path, &source);
    let serialized = serde_json::to_value(&analysis).expect("analysis should serialize");
    assert_eq!(serialized["diagnostics"], serde_json::json!([]));
    let hovers = serialized["occurrences"]
        .as_array()
        .expect("occurrences should serialize as an array")
        .iter()
        .filter_map(|occurrence| occurrence["hover"].as_str())
        .collect::<Vec<_>>();
    assert!(
        hovers.contains(
            &"```aura\nbinding selected: def(transform: def(own pkg.api.Token) -> pkg.api.Token) -> def(own pkg.api.Token) -> pkg.api.Token\n```"
        ),
        "the imported higher-order function value must expose qualified parameter and return types: {hovers:?}"
    );
    assert!(
        hovers
            .contains(&"```aura\nbinding transform: def(own pkg.api.Token) -> pkg.api.Token\n```"),
        "the indirect call must preserve the qualified callable return type: {hovers:?}"
    );
    assert!(
        hovers.contains(&"```aura\nbinding result: pkg.api.Token\n```"),
        "calling the imported function value must preserve its qualified result type: {hovers:?}"
    );
    assert!(
        hovers
            .iter()
            .any(|hover| hover.contains("field value: int32")),
        "the qualified result must still resolve the exported Token field"
    );
}

#[test]
fn module_loader_reports_import_resolution_and_export_errors() {
    let temp = TempDir::new("aura-lib-import-errors");
    let pkg_dir = temp.path().join("pkg");
    fs::create_dir_all(&pkg_dir).expect("failed to create pkg dir");
    let module_path = pkg_dir.join("mod.au");
    fs::write(
        &module_path,
        [
            "def hidden() -> int32:",
            "    return 0",
            "",
            "public class Box:",
            "    value: int32",
            "",
            "public enum Flag:",
            "    Ready",
            "",
            "public trait Show:",
            "    def render(self) -> str",
        ]
        .join("\n"),
    )
    .expect("write module");

    let private_main = temp.path().join("private.au");
    fs::write(&private_main, "from pkg.mod import hidden\n").expect("write private main");
    let private_error = check_path(&private_main).expect_err("private imports should fail");
    assert!(private_error
        .message
        .contains("item `hidden` is private in module `pkg.mod`"));

    let missing_main = temp.path().join("missing.au");
    fs::write(&missing_main, "from pkg.mod import Missing\n").expect("write missing main");
    let missing_error = check_path(&missing_main).expect_err("missing exports should fail");
    assert!(missing_error
        .message
        .contains("module `pkg.mod` has no export named `Missing`"));

    let duplicate_main = temp.path().join("duplicate.au");
    fs::write(
        &duplicate_main,
        "from pkg.mod import Box\nfrom pkg.mod import Box\n",
    )
    .expect("write duplicate main");
    let duplicate_error =
        check_path(&duplicate_main).expect_err("duplicate import bindings should fail");
    assert!(duplicate_error
        .message
        .contains("duplicate import binding `Box`"));

    let unresolved_main = temp.path().join("unresolved.au");
    fs::write(&unresolved_main, "import pkg.missing\n").expect("write unresolved main");
    let unresolved_error = check_path(&unresolved_main).expect_err("missing modules should fail");
    assert!(unresolved_error
        .message
        .contains("cannot resolve module `pkg.missing`"));

    let fallback_root = infer_package_root(&duplicate_main, Some("not: valid: aura"))
        .expect("invalid override should fall back to the entry dir");
    assert_eq!(
        fallback_root,
        aura_core::host_path::canonicalize(temp.path()).expect("temp root should canonicalize")
    );

    let program = check_path(&module_path).expect("module should check");
    assert!(matches!(
        exported_binding(&program, "Box"),
        Some(crate::sema::ImportedBinding::Class(_))
    ));
    assert!(matches!(
        exported_binding(&program, "Flag"),
        Some(crate::sema::ImportedBinding::Enum(_))
    ));
    assert!(matches!(
        exported_binding(&program, "Show"),
        Some(crate::sema::ImportedBinding::Trait(_))
    ));
}

#[cfg(unix)]
#[test]
fn module_loader_rejects_symlinked_import_that_escapes_root_without_manifest() {
    let temp = TempDir::new("aura-lib-import-symlink-escape");
    let root = temp.path().join("root");
    let outside = temp.path().join("outside");
    fs::create_dir_all(&root).expect("failed to create package root");
    fs::create_dir_all(&outside).expect("failed to create outside dir");

    let outside_module = outside.join("evil.au");
    fs::write(
        &outside_module,
        "public def helper() -> int32:\n    return 1\n",
    )
    .expect("failed to write outside module");
    std::os::unix::fs::symlink(&outside_module, root.join("evil.au"))
        .expect("failed to create escaping module symlink");

    let main_path = root.join("main.au");
    fs::write(
        &main_path,
        "from evil import helper\n\ndef main() -> None:\n    print(helper())\n",
    )
    .expect("failed to write main module");

    let error = check_path(&main_path).expect_err("symlinked import should be rejected");
    assert!(error.message.contains("escapes package source root"));
}

#[test]
fn parses_the_point_milestone() {
    let module = parse_source(POINT_SOURCE).expect("point program should parse");
    assert_eq!(module.items.len(), 3);
    assert_eq!(module.top_level_stmts.len(), 0);
}

#[test]
fn type_checks_the_point_milestone() {
    check_source(POINT_SOURCE).expect("point program should type-check");
}

#[test]
fn runs_the_point_milestone() {
    let output = run_source(POINT_SOURCE).expect("point program should run");
    assert_eq!(output.stdout, "5.0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn explicit_mir_runtime_runs_the_point_milestone() {
    let mir = lower_source_to_mir(POINT_SOURCE).expect("point program should lower to MIR");
    let output = run_mir(&mir).expect("point program should run via explicit MIR runtime");
    assert_eq!(output.stdout, "5.0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn omitted_none_return_type_is_allowed() {
    let module = parse_source(BASIC_ADDITION_SOURCE).expect("basic addition should parse");
    assert_eq!(module.items.len(), 1);
    assert_eq!(module.top_level_stmts.len(), 0);

    let output = run_source(BASIC_ADDITION_SOURCE).expect("basic addition should run");
    assert_eq!(output.stdout, "16\n");
    assert_eq!(output.value, Value::Unit);
}

#[test]
fn top_level_scripts_run_without_main() {
    let module = parse_source(TOP_LEVEL_ADDITION_SOURCE).expect("top-level addition should parse");
    assert_eq!(module.items.len(), 0);
    assert_eq!(module.constants.len(), 3);
    assert_eq!(module.top_level_stmts.len(), 1);

    let output = run_source(TOP_LEVEL_ADDITION_SOURCE).expect("top-level addition should run");
    assert_eq!(output.stdout, "16\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn script_mode_mutable_locals_coexist_with_module_constants() {
    let source = "limit: int32 = 3\nmut counter: int32 = 0\nwhile counter < limit:\n    counter += 1\nprint(counter)\n";
    let module = parse_source(source).expect("script source should parse");
    assert_eq!(module.constants.len(), 1);
    assert_eq!(module.top_level_stmts.len(), 3);

    check_source(source).expect("script source should type-check");
    let output = run_source(source).expect("script source should run");
    assert_eq!(output.stdout, "3\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn top_level_script_plain_and_compound_reassignment_share_the_mutable_local() {
    let source = "mut count = 0\ncount = count + 1\ncount += 1\nprint(count)\n";

    check_source(source).expect("both top-level reassignment forms should type-check");
    let output = run_source(source).expect("both top-level reassignment forms should run");
    assert_eq!(output.stdout, "2\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mutable_top_level_binding_cannot_be_module_storage_beside_main() {
    let error = check_source("mut counter: int32 = 0\ndef main():\n    print(counter)\n")
        .expect_err("hosted mutable module bindings require a sharing diagnostic");
    assert_eq!(error.code, "AU3030");
    assert_eq!(error.span, Some(crate::diag::Span::new(1, 5)));
    assert!(error.message.contains("module bindings are immutable"));
}

#[test]
fn control_flow_example_runs() {
    check_source(CONTROL_FLOW_SOURCE).expect("control flow example should type-check");
    let output = run_source(CONTROL_FLOW_SOURCE).expect("control flow example should run");
    assert_eq!(output.stdout, "ok\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_recursion_deeper_than_the_old_call_limit() {
    // 400 nested calls, which the 256-call limit used to reject. An
    // unoptimized interpreter spends close to 200 KiB of stack on each.
    let source = "def count_down(n: int32) -> int32:\n    if n <= 0:\n        return 0\n    return count_down(n=n - 1)\n\ndef main() -> int32:\n    print(count_down(n=400))\n    return 0\n";
    let output = run_source(source).expect("400 nested calls fit the entry stack");
    assert_eq!(output.stdout, "0\n");
}

#[test]
fn mir_runtime_reports_unbounded_recursion_before_overflowing_the_host_stack() {
    let source = "def count_down(n: int64) -> int64:\n    return count_down(n=n + 1)\n\ndef main() -> int32:\n    print(count_down(n=0))\n    return 0\n";
    let error = run_source(source).expect_err("unbounded recursion ends with a diagnostic");
    assert_eq!(error.code, "AU4005");
    assert_eq!(
        error.message,
        "call stack exhausted while calling `count_down`"
    );
    assert!(
        error
            .help
            .iter()
            .any(|help| help.contains("start_with_stack")),
        "{error:?}"
    );
    // The chain keeps both ends and counts the middle.
    let (before, omitted) = error
        .omitted_call_frames
        .expect("a chain this deep leaves calls out");
    assert_eq!(before, 128);
    assert!(omitted > 0);
    assert_eq!(error.call_frames.len(), 256);
    assert_eq!(error.call_frames.last().unwrap().function, "main");
    let rendered = error.render_with_source("recursion.au", source);
    assert!(rendered.contains("more calls ..."), "{rendered}");
}

#[test]
fn mir_runtime_still_supports_medium_recursion_below_the_limit() {
    let source = "def count_down(n: int32) -> int32:\n    if n <= 0:\n        return 0\n    return count_down(n=n - 1)\n\ndef main() -> int32:\n    print(count_down(n=120))\n    return 0\n";
    let output = run_source(source).expect("medium recursion below the limit should succeed");
    assert_eq!(output.stdout, "0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_class_methods_example() {
    let source = include_str!("../../../examples/classes/methods.au");
    let mir = lower_source_to_mir(source).expect("methods example should lower to MIR");
    let output = run_mir(&mir).expect("methods example should run via explicit MIR runtime");
    assert_eq!(output.stdout, "4\n8\n0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_enum_match_example() {
    let source = include_str!("../../../examples/enums/result_match.au");
    let mir = lower_source_to_mir(source).expect("enum match example should lower to MIR");
    let output = run_mir(&mir).expect("enum match example should run via explicit MIR runtime");
    assert_eq!(output.stdout, "42\nbad\n0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_try_example_natively() {
    let source = include_str!("../../../examples/error_handling/try_result.au");
    let mir = lower_source_to_mir(source).expect("try example should lower to MIR");
    let output = run_mir(&mir).expect("try example should run directly through MIR");
    assert_eq!(output.stdout, "6\ndivision by zero\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn public_run_path_runs_try_example_natively() {
    let source = include_str!("../../../examples/error_handling/try_result.au");
    let output = run_source(source).expect("try example should run through the public run path");
    assert_eq!(output.stdout, "6\ndivision by zero\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn public_run_path_runs_with_example_natively() {
    let source = include_str!("../../../examples/resources/with_resource.au");
    let output = run_source(source).expect("with example should run through the public run path");
    assert_eq!(output.stdout, "demo\nclosed demo\ndone\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_with_example_natively() {
    let source = include_str!("../../../examples/resources/with_resource.au");
    let mir = lower_source_to_mir(source).expect("with example should lower to MIR");
    let output = run_mir(&mir).expect("with example should run directly through MIR");
    assert_eq!(output.stdout, "demo\nclosed demo\ndone\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_queues_example_natively() {
    let source = include_str!("../../../examples/concurrency/task_group_start.au");
    let mir = lower_source_to_mir(source).expect("queue example should lower to MIR");
    let output = run_mir(&mir).expect("queue example should run directly through MIR");
    assert_eq!(output.stdout, "2\n4\n6\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_send_result_example_natively() {
    let source = include_str!("../../../examples/concurrency/send_result.au");
    let mir = lower_source_to_mir(source).expect("send_result example should lower to MIR");
    let output = run_mir(&mir).expect("send_result example should run directly through MIR");
    assert_eq!(output.stdout, "7\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_task_group_start_soon_example_natively() {
    let source = include_str!("../../../examples/concurrency/task_group_start_soon.au");
    let mir =
        lower_source_to_mir(source).expect("task_group_start_soon example should lower to MIR");
    let output =
        run_mir(&mir).expect("task_group_start_soon example should run directly through MIR");
    assert_eq!(output.stdout, "9\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_queue_get_timeout_example_natively() {
    let source = include_str!("../../../examples/concurrency/queue_get_timeout.au");
    let mir = lower_source_to_mir(source).expect("queue_get_timeout example should lower to MIR");
    let output = run_mir(&mir).expect("queue_get_timeout example should run directly through MIR");
    assert_eq!(output.stdout, "Poll.Unavailable\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_queue_put_timeout_example_natively() {
    let source = include_str!("../../../examples/concurrency/queue_put_timeout.au");
    let mir = lower_source_to_mir(source).expect("queue_put_timeout example should lower to MIR");
    let output = run_mir(&mir).expect("queue_put_timeout example should run directly through MIR");
    assert_eq!(output.stdout, "sent\n4\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_task_group_queue_sum_example_natively() {
    let source = include_str!("../../../examples/concurrency/task_group_queue_sum.au");
    let mir =
        lower_source_to_mir(source).expect("task_group_queue_sum example should lower to MIR");
    let output =
        run_mir(&mir).expect("task_group_queue_sum example should run directly through MIR");
    assert_eq!(output.stdout, "3\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_runtime_runs_task_group_cancel_example_natively() {
    let source = include_str!("../../../examples/concurrency/task_group_cancel.au");
    let mir = lower_source_to_mir(source).expect("task_group_cancel example should lower to MIR");
    let output = run_mir(&mir).expect("task_group_cancel example should run directly through MIR");
    assert_eq!(output.stdout, "0\n1\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn serialized_mir_runner_executes_point_example() {
    let source = include_str!("../../../examples/point.au");
    let mir = lower_source_to_mir(source).expect("point example should lower to MIR");
    let mir_json = serde_json::to_vec(&mir).expect("MIR should serialize to JSON bytes");
    let output = run_serialized_mir(&mir_json, "/virtual/point.au", source)
        .expect("serialized MIR runner should execute point example");
    assert_eq!(output.stdout, "5.0\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn serialized_mir_runner_reports_invalid_embedded_mir() {
    let error = run_serialized_mir(b"{not json", "/virtual/bad.au", "print(value=1)\n")
        .expect_err("invalid embedded MIR should return a diagnostic");
    assert!(
        error.message.contains("failed to deserialize embedded MIR"),
        "unexpected diagnostic: {}",
        error
    );
}

#[test]
fn path_with_source_mir_lowering_resolves_local_module_imports() {
    let temp = TempDir::new("aura-compiler-lower-path-source");
    fs::create_dir_all(temp.path().join("helpers")).expect("failed to create helper dir");
    fs::write(
        temp.path().join("helpers/math.au"),
        "public def double(value: int32) -> int32:\n    return value * 2\n",
    )
    .expect("failed to write helper module");
    let main_path = temp.path().join("main.au");
    let source = "import helpers.math\n\ndef main() -> int32:\n    print(helpers.math.double(value=5))\n    return 0\n";
    let mir = lower_path_with_source_to_mir(&main_path, source)
        .expect("path-aware MIR lowering should resolve local imports");
    let output = run_mir(&mir).expect("path-aware MIR lowering should produce runnable MIR");
    assert_eq!(output.stdout, "10\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn imported_function_return_types_keep_members_visible_across_modules() {
    let temp = TempDir::new("aura-compiler-imported-return-members");
    fs::create_dir_all(temp.path().join("helpers")).expect("failed to create helper dir");
    fs::write(
        temp.path().join("helpers/counter.au"),
        [
            "public class Counter:",
            "    public value: int32",
            "",
            "public def make_counter() -> Counter:",
            "    return Counter(value=41)",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write helper module");
    let main_path = temp.path().join("main.au");
    fs::write(
        &main_path,
        [
            "from helpers.counter import make_counter",
            "",
            "def main() -> int32:",
            "    counter = make_counter()",
            "    print(counter.value)",
            "    return 0",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write main module");

    let checked = check_path(&main_path)
        .expect("return type members from imported functions should stay visible");
    assert!(
        checked.functions.contains_key("main"),
        "main should still type-check"
    );

    let output = run_path(&main_path).expect("module program should run");
    assert_eq!(output.stdout, "41\n");
    assert_eq!(output.value, zero_exit_value());

    let mir = lower_path_to_mir(&main_path).expect("module program should lower to MIR");
    let mir_output = run_mir(&mir).expect("module program should run through explicit MIR runtime");
    assert_eq!(mir_output.stdout, "41\n");
    assert_eq!(mir_output.value, zero_exit_value());
}

#[test]
fn imported_tuple_signatures_qualify_each_element_across_modules() {
    let temp = TempDir::new("aura-compiler-imported-tuple-signatures");
    fs::create_dir_all(temp.path().join("helpers")).expect("failed to create helper dir");
    fs::write(
        temp.path().join("helpers/token.au"),
        [
            "public class Token:",
            "    public value: int32",
            "",
            "public def make_token() -> (Token, int32):",
            "    return (Token(value=40), 2)",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write helper module");
    let main_path = temp.path().join("main.au");
    fs::write(
        &main_path,
        [
            "from helpers.token import make_token",
            "",
            "def main() -> int32:",
            "    token, delta = make_token()",
            "    print(token.value + delta)",
            "    return 0",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write main module");

    let checked = check_path(&main_path)
        .expect("tuple elements in imported signatures should keep qualified class types");
    let make_token = checked
        .functions
        .get("make_token")
        .expect("imported tuple-returning function should be present");
    assert_eq!(
        make_token.signature.return_type,
        crate::sema::Type::Tuple(vec![
            crate::sema::Type::named("helpers.token.Token"),
            crate::sema::Type::named("int32"),
        ])
    );

    let direct = run_path(&main_path).expect("imported tuple signature should run directly");
    assert_eq!(direct.stdout, "42\n");
    assert_eq!(direct.value, zero_exit_value());

    let mir = lower_path_to_mir(&main_path)
        .expect("imported tuple signature should lower through module boundaries");
    let mir_output = run_mir(&mir).expect("imported tuple signature should run through MIR");
    assert_eq!(mir_output.stdout, "42\n");
    assert_eq!(mir_output.value, zero_exit_value());
}

#[test]
fn imported_nested_closures_preserve_qualified_capture_types_on_both_runtimes() {
    let temp = TempDir::new("aura-compiler-imported-nested-closure-captures");
    fs::create_dir_all(temp.path().join("helpers")).expect("failed to create helper dir");
    fs::write(
        temp.path().join("helpers/token.au"),
        [
            "public class Token:",
            "    public value: int32",
            "",
            "public def nested_value(value: int32) -> int32:",
            "    token = Token(value=value)",
            "    inner: def(int32) -> int32 = lambda delta: token.value + delta",
            "    outer: def(int32) -> int32 = lambda extra: inner(extra) + 1",
            "    return outer(0)",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write closure helper module");
    let main_path = temp.path().join("main.au");
    fs::write(
        &main_path,
        [
            "from helpers.token import nested_value",
            "",
            "def main() -> int32:",
            "    print(nested_value(value=41))",
            "    return 0",
            "",
        ]
        .join("\n"),
    )
    .expect("failed to write closure consumer");

    let checked = check_path(&main_path)
        .expect("nested closure capture metadata should remain valid across module qualification");
    assert!(
        checked
            .module_registry
            .values()
            .flat_map(|module| module.closures.values())
            .any(|closure| {
                closure.captures.iter().any(|capture| {
                    matches!(
                        &capture.ty,
                        crate::sema::Type::Closure { captures, .. }
                            if captures.iter().any(|nested| {
                                nested.ty
                                    == crate::sema::Type::named("helpers.token.Token")
                            })
                    )
                })
            }),
        "the exported outer closure should retain the fully qualified nested capture type"
    );

    let direct = run_path(&main_path).expect("nested imported closures should run directly");
    assert_eq!(direct.stdout, "42\n");
    assert_eq!(direct.value, zero_exit_value());

    let mir = lower_path_to_mir(&main_path)
        .expect("nested imported closures should lower through module boundaries");
    let mir_output =
        run_mir(&mir).expect("nested imported closures should run through the MIR runtime");
    assert_eq!(mir_output.stdout, "42\n");
    assert_eq!(mir_output.value, zero_exit_value());
}

#[test]
fn broad_scratch_corpus_checks_analysis_and_mir_lowering_do_not_panic() {
    run_with_large_stack(|| {
        let repo_root = repo_root();
        let corpus_dirs = [repo_root.join("test_edge"), repo_root.join("test_recheck")];

        let mut file_count = 0usize;
        let mut checked_ok = 0usize;
        let mut lowered_ok = 0usize;
        let mut emitted_ok = 0usize;

        for dir in corpus_dirs {
            for path in collect_aura_files(&dir) {
                file_count += 1;
                let source = fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("failed to read {}: {}", path.display(), error));

                let _ = analyze_path_source(&path, &source);

                if check_path(&path).is_ok() {
                    checked_ok += 1;
                }

                if let Ok(mir) = lower_path_to_mir(&path) {
                    lowered_ok += 1;
                    let emission =
                        run_corpus_case_with_timeout("direct object emission", &path, move || {
                            emit_host_native_object(&mir)
                        })
                        .unwrap_or_else(|error| panic!("{error}"));
                    if emission.is_ok() {
                        emitted_ok += 1;
                    }
                }
            }
        }

        assert!(file_count >= 800, "expected large scratch corpus");
        assert!(checked_ok > 0, "expected some scratch files to type-check");
        assert!(
            lowered_ok > 0,
            "expected some scratch files to lower to MIR"
        );
        assert!(
            emitted_ok > 0,
            "expected some scratch files to emit native direct objects"
        );
    });
}

#[test]
fn broad_scratch_corpus_runtime_paths_do_not_panic() {
    run_with_large_stack(|| {
        let repo_root = repo_root();
        let corpus_dirs = [repo_root.join("test_edge"), repo_root.join("test_recheck")];

        let mut runnable = 0usize;
        let mut run_completed = 0usize;
        let mut explicit_mir_completed = 0usize;

        for dir in corpus_dirs {
            for path in collect_aura_files(&dir) {
                if !should_execute_runtime_corpus_case(&path) {
                    continue;
                }
                if check_path(&path).is_err() {
                    continue;
                }
                runnable += 1;
                if runnable.is_multiple_of(50) {
                    eprintln!(
                        "runtime corpus progress: processed {} runnable files (current: {})",
                        runnable,
                        path.display()
                    );
                }

                let run_path_result = run_corpus_case_with_timeout("public run", &path, {
                    let path = path.clone();
                    move || run_path(&path)
                })
                .unwrap_or_else(|error| panic!("{error}"));
                match run_path_result {
                    Ok(_) | Err(_) => run_completed += 1,
                }

                let explicit_mir_result =
                    run_corpus_case_with_timeout("explicit MIR run", &path, {
                        let path = path.clone();
                        move || lower_path_to_mir(&path).and_then(|mir| run_mir(&mir))
                    })
                    .unwrap_or_else(|error| panic!("{error}"));
                match explicit_mir_result {
                    Ok(_) | Err(_) => explicit_mir_completed += 1,
                }
            }
        }

        assert!(runnable > 0, "expected runnable scratch programs");
        assert!(
            run_completed > 0 && explicit_mir_completed > 0,
            "expected runtime corpus to exercise both execution paths"
        );
    });
}

#[test]
fn maintained_example_tree_public_paths_do_not_panic() {
    let repo_root = repo_root();
    let examples_dir = repo_root.join("examples");

    let mut file_count = 0usize;
    let mut checked_ok = 0usize;
    let mut lowered_ok = 0usize;
    let mut emitted_ok = 0usize;
    let mut run_completed = 0usize;
    let mut explicit_mir_completed = 0usize;
    let package_examples_dir = examples_dir.join("packages");

    for path in collect_aura_files_recursive(&examples_dir) {
        if path.starts_with(&package_examples_dir) {
            continue;
        }
        file_count += 1;
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {}", path.display(), error));

        let analysis = analyze_path_source(&path, &source);
        assert!(
            analysis
                .diagnostics
                .iter()
                .all(|diag| !diag.message.contains("internal")),
            "analysis should not report internal diagnostics for {}: {:?}",
            path.display(),
            analysis.diagnostics
        );

        let _ = crate::analysis::complete_path_source(&path, &source, 0, 0, None);

        if check_path(&path).is_ok() {
            checked_ok += 1;
        }

        if let Ok(mir) = lower_path_to_mir(&path) {
            lowered_ok += 1;
            let emission = run_corpus_case_with_timeout(
                "maintained example direct object emission",
                &path,
                move || emit_host_native_object(&mir),
            )
            .unwrap_or_else(|error| panic!("{error}"));
            if emission.is_ok() {
                emitted_ok += 1;
            }
        }

        let run_result = run_corpus_case_with_timeout("maintained example public run", &path, {
            let path = path.clone();
            move || run_path(&path)
        })
        .unwrap_or_else(|error| panic!("{error}"));
        match run_result {
            Ok(_) | Err(_) => run_completed += 1,
        }

        let explicit_mir_result =
            run_corpus_case_with_timeout("maintained example explicit MIR run", &path, {
                let path = path.clone();
                move || lower_path_to_mir(&path).and_then(|mir| run_mir(&mir))
            })
            .unwrap_or_else(|error| panic!("{error}"));
        match explicit_mir_result {
            Ok(_) | Err(_) => explicit_mir_completed += 1,
        }
    }

    assert!(
        file_count >= 80,
        "expected maintained example tree to stay broad"
    );
    assert!(
        checked_ok > 0,
        "expected some maintained examples to type-check"
    );
    assert!(
        lowered_ok > 0,
        "expected some maintained examples to lower to MIR"
    );
    assert!(
        emitted_ok > 0,
        "expected some maintained examples to emit native direct objects"
    );
    assert!(
        run_completed > 0 && explicit_mir_completed > 0,
        "expected maintained examples to exercise both runtime paths"
    );
}

#[test]
fn public_run_path_runs_queues_example_natively() {
    let source = include_str!("../../../examples/concurrency/task_group_start.au");
    let output = run_source(source).expect("queue example should run through the public run path");
    assert_eq!(output.stdout, "2\n4\n6\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn public_run_path_executes_file_io_example_with_path_context() {
    let fixture = repo_root().join("examples/io/read_text_file.au");
    let _guard = lock_io_example();
    let output =
        run_path(&fixture).expect("file io example should run through the public run path");
    assert_eq!(output.stdout, "true\ntrue\n");
    assert_eq!(output.value, zero_exit_value());
}

#[cfg(unix)]
#[test]
fn public_run_path_executes_unix_and_tls_example_with_path_context() {
    let fixture = repo_root().join("examples/io/unix_tls_roundtrip.au");
    let _guard = lock_io_example();
    let output =
        run_path(&fixture).expect("unix/tls example should run through the public run path");
    assert_eq!(output.stdout, "unix:ping\n9\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn mir_lowering_creates_blocks_for_control_flow() {
    let mir = lower_source_to_mir(CONTROL_FLOW_SOURCE).expect("control flow MIR should lower");
    let script = mir
        .top_level
        .expect("top-level script MIR should be present for control flow example");

    assert!(script.blocks.len() >= 4);
    assert!(script
        .blocks
        .iter()
        .any(|block| block.label.contains("while_cond")));
    assert!(script
        .blocks
        .iter()
        .any(|block| block.label.contains("if_then")));
}

#[test]
fn categorized_examples_type_check() {
    for (path, source) in EXAMPLE_CASES {
        check_source(source).unwrap_or_else(|error| {
            panic!("{} should type-check: {}", path, error);
        });
    }
}

#[test]
fn categorized_examples_run_with_expected_output() {
    let cases = [
            (
                "examples/basics/top_level_script.au",
                EXAMPLE_CASES[0].1,
                "156\n",
            ),
            (
                "examples/basics/main_function.au",
                EXAMPLE_CASES[1].1,
                "16\n",
            ),
            (
                "examples/basics/mutable_bindings.au",
                EXAMPLE_CASES[2].1,
                "5\n",
            ),
            (
                "examples/basics/default_arguments.au",
                EXAMPLE_CASES[3].1,
                "hello world\nhello aura\n6\n12\n",
            ),
            ("examples/basics/pass_keyword.au", EXAMPLE_CASES[4].1, "0\n"),
            (
                "examples/classes/point_distance.au",
                EXAMPLE_CASES[5].1,
                "5.0\n",
            ),
            (
                "examples/classes/default_fields.au",
                EXAMPLE_CASES[6].1,
                "localhost\n8080\n",
            ),
            (
                "examples/classes/methods.au",
                EXAMPLE_CASES[7].1,
                "4\n8\n0\n",
            ),
            (
                "examples/control_flow/if_elif_else.au",
                EXAMPLE_CASES[8].1,
                "high\n",
            ),
            (
                "examples/control_flow/for_range.au",
                EXAMPLE_CASES[9].1,
                "7\n",
            ),
            (
                "examples/control_flow/while_break_continue.au",
                EXAMPLE_CASES[10].1,
                "ok\n",
            ),
            (
                "examples/enums/result_match.au",
                EXAMPLE_CASES[11].1,
                "42\nbad\n0\n",
            ),
            (
                "examples/enums/result_option.au",
                EXAMPLE_CASES[12].1,
                "4\ndivision by zero\n7\n",
            ),
            (
                "examples/enums/explicit_type_args.au",
                EXAMPLE_CASES[13].1,
                "7\nbad\n",
            ),
            (
                "examples/generics/box_and_wrapper.au",
                EXAMPLE_CASES[14].1,
                "7\nok\n",
            ),
            (
                "examples/traits/greeter.au",
                EXAMPLE_CASES[15].1,
                "hello aura\nhello aura\n",
            ),
            (
                "examples/traits/multiple_bounds.au",
                EXAMPLE_CASES[16].1,
                "9\n",
            ),
            (
                "examples/numbers/float_sqrt.au",
                EXAMPLE_CASES[17].1,
                "9.0\n",
            ),
            (
                "examples/numbers/float32_values.au",
                EXAMPLE_CASES[18].1,
                "3.25\n2.0\n5.0\n",
            ),
            (
                "examples/numbers/numeric_casts.au",
                EXAMPLE_CASES[19].1,
                "7\n3.0\n1.25\n2.0\n",
            ),
            (
                "examples/strings/greeting.au",
                EXAMPLE_CASES[20].1,
                "hello, aura\n",
            ),
            (
                "examples/concurrency/task_group_queue_sum.au",
                EXAMPLE_CASES[21].1,
                "3\n",
            ),
            (
                "examples/concurrency/task_group_cancel.au",
                EXAMPLE_CASES[22].1,
                "0\n1\n",
            ),
            (
                "examples/concurrency/queue_get_timeout.au",
                EXAMPLE_CASES[23].1,
                "Poll.Unavailable\n",
            ),
            (
                "examples/concurrency/sleep_builtin.au",
                EXAMPLE_CASES[24].1,
                "start\nend\n",
            ),
            (
                "examples/concurrency/send_result.au",
                EXAMPLE_CASES[25].1,
                "7\n",
            ),
            (
                "examples/concurrency/bounded_queue.au",
                EXAMPLE_CASES[26].1,
                "queued 1\nqueued 2\n3\n",
            ),
            (
                "examples/concurrency/task_group_start_soon.au",
                EXAMPLE_CASES[27].1,
                "9\n",
            ),
            (
                "examples/concurrency/queue_put_timeout.au",
                EXAMPLE_CASES[28].1,
                "sent\n4\n",
            ),
            (
                "examples/enums/wildcard_match.au",
                EXAMPLE_CASES[29].1,
                "2\n",
            ),
            (
                "examples/generics/generic_method_calls.au",
                EXAMPLE_CASES[30].1,
                "7\n",
            ),
            (
                "examples/generics/bounded_types.au",
                EXAMPLE_CASES[31].1,
                "aura\nempty\n",
            ),
            (
                "examples/traits/marker_trait.au",
                EXAMPLE_CASES[32].1,
                "1\n",
            ),
            (
                "examples/traits/specialized_generic_impl.au",
                EXAMPLE_CASES[33].1,
                "hello\n",
            ),
            (
                "examples/concurrency/minute_duration.au",
                EXAMPLE_CASES[34].1,
                "120000ms\n",
            ),
            (
                "examples/traits/generic_dispatch_multiple_types.au",
                EXAMPLE_CASES[35].1,
                "dog\ncat\n",
            ),
            (
                "examples/strings/string_methods.au",
                EXAMPLE_CASES[36].1,
                "13\ntrue\ntrue\ntrue\naura repo\n2\naura\nrepo\naura lang\naura repo\nAURA REPO\nrepo\nnone\naura\nnone\n9\n",
            ),
            (
                "examples/numbers/numeric_builtins.au",
                EXAMPLE_CASES[37].1,
                "7\n3.5\n2\n12\n9.0\n9.0\n",
            ),
            (
                "examples/collections/dict_basics.au",
                EXAMPLE_CASES[38].1,
                "3\ntrue\n1\n1\n5\n(aura, 5)\n(repo, 3)\n3\n3\n3\ntrue\n",
            ),
            (
                "examples/collections/set_basics.au",
                EXAMPLE_CASES[39].1,
                "3\ntrue\nfalse\ntrue\ntrue\n9\ntrue\ntrue\n1\n",
            ),
            (
                "examples/strings/string_parsing_and_formatting.au",
                EXAMPLE_CASES[40].1,
                "42\n-9000000000\n3.5\ntrue\naura-lang-tests\ntrue\n12\n4\n9\n3.0\n",
            ),
            (
                "examples/traits/generic_trait_bounds.au",
                EXAMPLE_CASES[41].1,
                "20\n",
            ),
            (
                "examples/traits/operator_traits.au",
                EXAMPLE_CASES[42].1,
                "6\n8\n-6\n-8\n",
            ),
            (
                "examples/traits/ordering_traits.au",
                EXAMPLE_CASES[43].1,
                "true\ntrue\ntrue\ntrue\n2\n",
            ),
            (
                "examples/basics/copy_return_selection.au",
                EXAMPLE_CASES[44].1,
                "7\n",
            ),
            (
                "examples/io/process_run.au",
                EXAMPLE_CASES[45].1,
                if cfg!(windows) {
                    "aura process\n14\n0\nExitStatus.Exited(0)\n"
                } else {
                    "aura process\n13\n0\nExitStatus.Exited(0)\n"
                },
            ),
            (
                "examples/io/process_pipes.au",
                EXAMPLE_CASES[46].1,
                "ping\nExitStatus.Exited(0)\n",
            ),
        ];

    for (path, source, expected_stdout) in cases {
        if path != "examples/io/process_run.au" && example_needs_unix_paths(source) {
            continue;
        }
        let output = run_source(source).unwrap_or_else(|error| {
            panic!("{} should run: {}", path, error);
        });
        assert_eq!(
            output.stdout, expected_stdout,
            "unexpected stdout for {}",
            path
        );
    }
}

/// Whether an example cannot run on this host because it names a Unix
/// path, such as `/bin/echo` or a file under `/tmp`. These still
/// type-check on every host.
fn example_needs_unix_paths(source: &str) -> bool {
    cfg!(windows)
        && ["\"/tmp/", "\"/bin/", "\"/usr/"]
            .iter()
            .any(|path| source.contains(path))
}

#[test]
fn additional_categorized_examples_type_check() {
    for (path, source, _) in ADDITIONAL_EXAMPLE_CASES {
        check_source(source).unwrap_or_else(|error| {
            panic!("{} should type-check: {}", path, error);
        });
    }
}

#[test]
fn additional_categorized_examples_run_with_expected_output() {
    let _guard = lock_io_example();
    for (path, source, expected_stdout) in ADDITIONAL_EXAMPLE_CASES {
        if example_needs_unix_paths(source) {
            continue;
        }
        let output = run_source(source).unwrap_or_else(|error| {
            panic!("{} should run: {}", path, error);
        });
        assert_eq!(
            output.stdout, *expected_stdout,
            "unexpected stdout for {}",
            path
        );
    }
}

#[test]
fn runtime_member_surface_matrix_runs_consistently_through_public_and_explicit_mir_paths() {
    let source = r#"
def worker(value: int32) -> int32:
    return value + 1

def main() -> int32:
    text = "  Aura Repo  "
    trimmed = text.trim()
    print(trimmed.len())
    print(trimmed.contains("Repo"))
    print(trimmed.starts_with("Aura"))
    print(trimmed.ends_with("Repo"))
    print(trimmed.replace("Repo", "Lang"))
    print(trimmed.to_lower())
    print(trimmed.to_upper())
    words = trimmed.split(" ")
    print("/".join(words))
    match trimmed.strip_prefix("Aura "):
        case str as rest:
            print(rest)
        case None:
            print("missing")
    match trimmed.strip_suffix(" Repo"):
        case str as rest:
            print(rest)
        case None:
            print("missing")

    mut numbers = [1, 2]
    print(numbers.len())
    print(numbers.is_empty())
    mut clone_numbers = numbers.copy()
    clone_numbers.append(3)
    print(clone_numbers.pop())
    print(clone_numbers.get(0))
    print(clone_numbers[1])
    print(clone_numbers.set(0, 9))
    clone_numbers[1] = 8
    print(clone_numbers.remove(9))
    print(clone_numbers.swap(0, 0))
    print(clone_numbers.contains(8))
    print(clone_numbers.insert(1, 7))
    clone_numbers.reverse()
    clone_numbers.extend([5, 6])
    clone_numbers.clear()
    print(clone_numbers.is_empty())

    mut counts = {"a": 1}
    print(counts.len())
    print(counts.is_empty())
    copy_counts = counts.copy()
    print(copy_counts.get("a"))
    print(copy_counts["a"])
    print(counts["a"])
    counts["a"] = 2
    counts["b"] = 3
    print(counts.remove("a"))
    print("b" in counts)
    print(counts.keys().len())
    print(counts.values().len())
    print(counts.items().len())
    counts.update({"c": 4})
    counts.clear()
    print(counts.is_empty())

    mut seen = {"x"}
    print(seen.len())
    print(seen.is_empty())
    copy_seen = seen.copy()
    print("x" in copy_seen)
    print(seen.add("y"))
    print(seen.remove("x"))
    print("y" in seen)

    jobs = Queue[int32]()
    jobs_copy = jobs
    print(jobs_copy.put(1))
    print(jobs.get())
    jobs.close()

    with TaskGroup() as group:
        task = group.start(worker, 4)
        task_copy = task
        print(task_copy.result())
        group.cancel()

    return 0
"#;

    let public_output = run_source(source).expect("runtime member matrix should run");
    let mir = lower_source_to_mir(source).expect("runtime member matrix should lower to MIR");
    let explicit_output = run_mir(&mir).expect("runtime member matrix should run via MIR");

    assert_eq!(explicit_output.value, public_output.value);
    assert_eq!(explicit_output.stdout, public_output.stdout);
}

#[test]
fn runtime_call_writeback_and_cleanup_surface_runs_consistently_through_public_and_explicit_mir_paths(
) {
    let source = r#"
class Counter:
    value: int32

class Resource:
    closed: bool = false
    def close(mut self):
        self.closed = true

def bump(counter: mut Counter, amount: int32 = 2) -> int32:
    counter.value += amount
    return counter.value

def copy_into(source: Counter, target: mut Counter):
    target.value = source.value

def worker(value: int32) -> int32:
    return value + 1

def main() -> int32:
    mut first = Counter(value=1)
    mut second = Counter(value=0)
    print(bump(counter=first))
    copy_into(source=first, target=second)
    print(second.value)

    mut total: int64 = 0
    for i in range(stop=3):
        total += i
    print(total)

    print(abs(-3))
    print(min(8, 2))
    print(max(8, 2))
    print(parse_int32("12"))
    print(cancelled())

    jobs = Queue[int32]()
    print(jobs.put(7))
    print(jobs.get())
    jobs.close()

    sleep(0ms)

    with Resource() as resource:
        print(resource.closed)

    with TaskGroup() as group:
        task = group.start(worker, 4)
        print(task.result())
        group.cancel()

    return second.value
"#;

    let public_output = run_source(source)
        .expect("writeback/cleanup matrix should run through the public run path");
    let mir =
        lower_source_to_mir(source).expect("writeback/cleanup matrix should lower to explicit MIR");
    let explicit_output =
        run_mir(&mir).expect("writeback/cleanup matrix should run via explicit MIR runtime");

    assert_eq!(explicit_output.value, public_output.value);
    assert_eq!(explicit_output.stdout, public_output.stdout);
}

#[test]
fn cancellation_wakes_sleep_tasks_promptly() {
    let blocked_sleep = crate::hosted_ci_timing_limit(StdDuration::from_millis(250));
    let wake_limit = crate::hosted_ci_timing_limit(StdDuration::from_millis(120));
    let source = format!(
        r#"
import time

def sleeper(started: Queue[str], finished: Queue[str]) -> None:
    _ = started.put("sleep")
    sleep({blocked_sleep_ms}ms)
    _ = finished.put("sleep")
def wait_for_one(queue: Queue[str]):
    while true:
        match queue.get():
            case QueueReceive.Item(_):
                return
            case QueueReceive.Closed:
                return
            case QueueReceive.TimedOut:
                pass
            case QueueReceive.Cancelled:
                pass

def main() -> int32:
    started = Queue[str]()
    mut cancel_start = 0ms
    with TaskGroup() as group:
        finished = Queue[str]()
        group.start(sleeper, started, finished)
        wait_for_one(started)
        cancel_start = time.monotonic()
        group.cancel()
    elapsed = time.monotonic() - cancel_start
    assert elapsed < {wake_limit_ms}ms, f"sleep cancellation took {{elapsed.to_ms()}} ms"
    return 0
"#,
        blocked_sleep_ms = blocked_sleep.as_millis(),
        wake_limit_ms = wake_limit.as_millis(),
    );

    let output = run_source(&source).expect("sleep cancellation source should run");

    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
}

#[test]
fn cancellation_wakes_queue_wait_tasks_promptly() {
    let blocked_wait = crate::hosted_ci_timing_limit(StdDuration::from_millis(250));
    let wake_limit = crate::hosted_ci_timing_limit(StdDuration::from_millis(120));
    let source = format!(
        r#"
import time

def waiter(started: Queue[str], jobs: Queue[int32], finished: Queue[str]) -> None:
    _ = started.put("wait")
    while not cancelled():
        match jobs.get(timeout={blocked_wait_ms}ms):
            case QueueReceive.Item(_):
                pass
            case QueueReceive.TimedOut:
                pass
            case QueueReceive.Closed:
                pass
            case QueueReceive.Cancelled:
                pass
    _ = finished.put("wait")
def wait_for_one(queue: Queue[str]):
    while true:
        match queue.get():
            case QueueReceive.Item(_):
                return
            case QueueReceive.Closed:
                return
            case QueueReceive.TimedOut:
                pass
            case QueueReceive.Cancelled:
                pass

def main() -> int32:
    started = Queue[str]()
    finished = Queue[str]()
    jobs = Queue[int32]()
    mut cancel_start = 0ms
    with TaskGroup() as group:
        group.start(waiter, started, jobs, finished)
        wait_for_one(started)
        cancel_start = time.monotonic()
        group.cancel()
    wait_for_one(finished)
    elapsed = time.monotonic() - cancel_start
    assert elapsed < {wake_limit_ms}ms, f"queue cancellation took {{elapsed.to_ms()}} ms"
    return 0
"#,
        blocked_wait_ms = blocked_wait.as_millis(),
        wake_limit_ms = wake_limit.as_millis(),
    );

    let output = run_source(&source).expect("queue-wait cancellation source should run");

    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
}

#[test]
fn bounded_queue_blocks_second_put_until_capacity_frees() {
    let temp = TempDir::new("aura-bounded-queue");
    let consumer_drained_path = temp.path().join("consumer-drained.txt");
    let second_put_started_path = temp.path().join("second-put-started.txt");
    let second_put_finished_path = temp.path().join("second-put-finished.txt");
    let release_consumer_path = temp.path().join("release-consumer.txt");
    let consumer_drained_literal = escape_aura_string(&consumer_drained_path.display().to_string());
    let second_put_started_literal =
        escape_aura_string(&second_put_started_path.display().to_string());
    let second_put_finished_literal =
        escape_aura_string(&second_put_finished_path.display().to_string());
    let release_consumer_literal = escape_aura_string(&release_consumer_path.display().to_string());
    let source = format!(
        r#"
import fs

def consumer(
    jobs: Queue[int32],
    after_get_path: str,
    release_path: str
) -> None:
    while not fs.exists(release_path):
        sleep(5ms)
    match jobs.get():
        case QueueReceive.Item(_):
            pass
        case QueueReceive.Closed:
            pass
        case QueueReceive.TimedOut:
            pass
        case QueueReceive.Cancelled:
            pass
    match fs.write_string(after_get_path, "drained"):
        case Result.Ok(_):
            pass
        case Result.Err(_):
            pass

def main() -> int32:
    jobs = Queue[int32](capacity=1)
    with TaskGroup() as group:
        group.start(
            consumer,
            jobs,
            "{consumer_drained_path}",
            "{release_consumer_path}"
        )
        match jobs.put(1):
            case Result.Ok(_):
                pass
            case Result.Err(_):
                return 1
        match fs.write_string("{second_put_started_path}", "before-second"):
            case Result.Ok(_):
                pass
            case Result.Err(_):
                return 2
        match jobs.put(2):
            case Result.Ok(_):
                pass
            case Result.Err(_):
                return 3
        match fs.write_string("{second_put_finished_path}", "finished"):
            case Result.Ok(_):
                pass
            case Result.Err(_):
                return 4
        print("second-put-finished")
    return 0
"#,
        consumer_drained_path = consumer_drained_literal,
        second_put_started_path = second_put_started_literal,
        second_put_finished_path = second_put_finished_literal,
        release_consumer_path = release_consumer_literal
    );

    let handle = thread::spawn(move || run_source(&source));
    let deadline = Instant::now() + StdDuration::from_secs(3);
    while Instant::now() < deadline && !second_put_started_path.exists() {
        thread::sleep(StdDuration::from_millis(5));
    }

    let second_put_started = second_put_started_path.exists();
    let second_put_finished_before_release = second_put_finished_path.exists();
    fs::write(&release_consumer_path, "release")
        .expect("the host should release the queue consumer");
    let output = handle
        .join()
        .expect("bounded queue runtime thread should join")
        .expect("bounded queue source should run");

    assert!(
        second_put_started,
        "bounded queue source never reached the second put"
    );
    assert!(
        !second_put_finished_before_release,
        "second put should remain blocked until the consumer is released"
    );
    assert!(
        consumer_drained_path.exists(),
        "the released consumer should drain the first queued value"
    );
    assert!(
        second_put_finished_path.exists(),
        "the second put should finish after the consumer frees capacity"
    );
    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
    assert_eq!(output.stdout.trim(), "second-put-finished");
}

#[cfg(unix)]
#[test]
fn async_file_io_keeps_the_scheduler_running_while_a_fifo_read_waits() {
    use std::os::unix::fs::OpenOptionsExt;

    let _guard = lock_io_example();
    let temp = TempDir::new("aura-async-file-io");
    let fifo_path = temp.path().join("events.fifo");
    let ready_path = temp.path().join("ready.txt");
    let connected_path = temp.path().join("reader-connected.txt");
    let fifo_literal = escape_aura_string(&fifo_path.display().to_string());
    let ready_literal = escape_aura_string(&ready_path.display().to_string());
    let connected_literal = escape_aura_string(&connected_path.display().to_string());
    let watchdog = crate::hosted_ci_timing_limit(StdDuration::from_secs(30));

    let status = Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("mkfifo should be available");
    assert!(status.success(), "mkfifo should succeed");

    let source = format!(
        r#"
import fs

def wait_for_text(path: str):
    match fs.read_to_string(path):
        case Result.Ok(text):
            print(text)
        case Result.Err(err):
            print(err)

def mark_ready(connected: str, path: str):
    while not fs.exists(connected):
        sleep(1ms)
    match fs.write_string(path, "ready"):
        case Result.Ok(_):
            pass
        case Result.Err(_):
            pass

def main() -> int32:
    with TaskGroup() as group:
        reader = group.start(wait_for_text, "{fifo_path}")
        group.start_soon(mark_ready, "{connected_path}", "{ready_path}")
        match reader.result():
            case TaskResult.Ready(_):
                pass
            case TaskResult.Error(_message):
                pass
            case TaskResult.Cancelled:
                pass
            case TaskResult.TimedOut:
                pass
    return 0
"#,
        fifo_path = fifo_literal,
        ready_path = ready_literal,
        connected_path = connected_literal
    );

    let handle = thread::spawn(move || run_source(&source));
    // A write-only FIFO open succeeds only once a reader is waiting. Keep
    // the writer open and empty while the other Aura task marks its progress.
    let connect_deadline = Instant::now() + watchdog;
    let mut writer = loop {
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo_path)
        {
            Ok(writer) => break writer,
            Err(error)
                if error.raw_os_error() == Some(libc::ENXIO)
                    && !handle.is_finished()
                    && Instant::now() < connect_deadline =>
            {
                thread::sleep(StdDuration::from_millis(5));
            }
            Err(error) => panic!("the Aura reader should open the FIFO: {error}"),
        }
    };
    fs::write(connected_path, "connected").expect("signal the waiting Aura task");
    let ready_deadline = Instant::now() + watchdog;
    while !ready_path.exists() && Instant::now() < ready_deadline {
        thread::sleep(StdDuration::from_millis(5));
    }
    let ready_seen = ready_path.exists();
    writer.write_all(b"ping").expect("release the FIFO reader");
    drop(writer);
    let output = handle
        .join()
        .expect("async file I/O runtime thread should join")
        .expect("async file I/O source should run");

    assert!(
        ready_seen,
        "scheduler should keep running other tasks while a FIFO read waits"
    );
    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
    assert_eq!(output.stdout.trim(), "ping");
}

#[test]
fn lightweight_tasks_scale_to_thousands_of_waiting_tasks() {
    let source = r#"
def sleeper(started: Queue[int32]) -> None:
    _ = started.put(1)
    while not cancelled():
        sleep(10s)

def wait_for_count(queue: Queue[int32], expected: int32):
    mut seen: int32 = 0
    while seen < expected:
        match queue.get():
            case QueueReceive.Item(_):
                seen = seen + 1
            case QueueReceive.Closed:
                pass
            case QueueReceive.TimedOut:
                pass
            case QueueReceive.Cancelled:
                pass

def main() -> int32:
    started = Queue[int32]()
    with TaskGroup() as group:
        for i in range(3000):
            group.start(sleeper, started)
        wait_for_count(started, 3000)
        print("ready")
        group.cancel()
    return 0
"#;

    let baseline_threads = current_process_thread_count();
    let (thread_counts, sampled) = std::sync::mpsc::channel();
    let sink: StdoutSink = Arc::new(move |chunk| {
        if chunk == "ready\n" {
            // The caller is still in the task group until this print returns.
            thread_counts.send(current_process_thread_count()).unwrap();
        }
    });
    let output =
        run_corpus_case_with_timeout("lightweight task stress", Path::new(file!()), move || {
            run_source_with_stdout_sink(source, sink)
        })
        .expect("the task group should finish")
        .expect("lightweight task stress source should run");
    assert_eq!(output.value, Value::Int(IntegerValue::from_signed(0)));
    let running_threads = sampled
        .try_recv()
        .expect("all 3,000 tasks should signal readiness before cancellation");
    assert!(
        running_threads <= baseline_threads + 32,
        "lightweight task stress should stay near the baseline thread count; baseline {}, running {}",
        baseline_threads,
        running_threads
    );
}

#[test]
fn additional_module_examples_run_with_expected_output() {
    let cases = [
        ("examples/modules/namespace_import_types.au", "4\ntrue\n1\n"),
        ("examples/modules/trait_impl_imports.au", "Ada\nAda\n"),
        (
            "examples/modules/documented_api.au",
            "empty\nlow\nfull\ntea x13\n",
        ),
    ];

    for (relative_path, expected_stdout) in cases {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../")
            .join(relative_path);
        check_path(&path).unwrap_or_else(|error| {
            panic!("{} should type-check: {}", relative_path, error);
        });
        let output = run_path(&path).unwrap_or_else(|error| {
            panic!("{} should run: {}", relative_path, error);
        });
        assert_eq!(
            output.stdout, expected_stdout,
            "unexpected stdout for {}",
            relative_path
        );
    }
}

#[test]
fn module_example_runs_with_expected_output() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/modules/simple_import.au");
    let output = run_path(&path).expect("module example should run");
    assert_eq!(output.stdout, "10\n2\n");
    assert_eq!(output.value, zero_exit_value());
}

#[test]
fn lib_helper_paths_cover_relative_paths_missing_reads_and_import_qualification() {
    let relative = Path::new("examples/basics/main_function.au");
    assert_eq!(
        absolutize(relative),
        std::env::current_dir()
            .expect("cwd should be available")
            .join(relative)
    );

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be monotonic enough")
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("aura-lib-coverage-{}", unique));
    fs::create_dir_all(&temp_dir).expect("temp dir should be created");

    let read_error = check_path(&temp_dir).expect_err("directories should not be readable");
    assert!(read_error.message.contains("failed to read"));

    let imported = check_source("public class Imported:\n    value: int32\n")
        .expect("imported module should type-check");
    let mut program =
        check_source("def main() -> None:\n    pass\n").expect("program should type-check");
    program.imported_modules.insert(
        "dep".to_string(),
        exported_namespace(&["dep".to_string()], &imported).into(),
    );

    let qualified = qualify_export_type(
        &program,
        &crate::sema::Type::Named("Imported".to_string(), Vec::new()),
    );
    assert_eq!(
        qualified,
        crate::sema::Type::Named("dep.Imported".to_string(), Vec::new())
    );

    let qualified_ref = qualify_export_type_ref(
        &program,
        &TypeRef::named("Imported", Vec::new(), false, Span::new(1, 1)),
    );
    assert_eq!(named_ref_name(&qualified_ref), "dep.Imported");

    let unknown = qualify_export_type(
        &program,
        &crate::sema::Type::Named("Unknown".to_string(), Vec::new()),
    );
    assert_eq!(
        unknown,
        crate::sema::Type::Named("Unknown".to_string(), Vec::new())
    );
    assert_eq!(
        qualify_export_type(&program, &crate::sema::Type::Module("pkg.dep".to_string())),
        crate::sema::Type::Module("pkg.dep".to_string())
    );
    assert_eq!(
        qualify_export_type(&program, &crate::sema::Type::Unit),
        crate::sema::Type::Unit
    );

    let bounds = BTreeMap::from([(
        "T".to_string(),
        vec![TypeRef::named(
            "Imported",
            Vec::new(),
            false,
            Span::new(2, 3),
        )],
    )]);
    let qualified_bounds = super::qualify_export_bounds(&program, &bounds);
    assert_eq!(named_ref_name(&qualified_bounds["T"][0]), "dep.Imported");
}

#[test]
fn maintained_hello_world_example_runs() {
    let source = include_str!("../../../examples/basics/hello_world.au");
    assert_eq!(crate::run_source(source).unwrap().stdout, "Hello, world!\n");
}

#[test]
fn absolutize_joins_relative_paths_onto_the_canonical_current_directory() {
    let relative = Path::new("aura-lib-relative-probe").join("leaf.au");
    let current = std::env::current_dir().expect("current directory");
    let canonical_current =
        aura_core::host_path::canonicalize(&current).expect("current directory canonicalizes");
    assert_eq!(absolutize(&relative), canonical_current.join(&relative));
}

#[test]
fn canonicalize_if_exists_resolves_missing_leaves_under_existing_directories() {
    let temp = TempDir::new("aura-lib-canonicalize-leaf");
    let canonical_root =
        aura_core::host_path::canonicalize(temp.path()).expect("temp root canonicalizes");
    let missing = temp.path().join("missing").join("leaf.au");
    assert_eq!(
        canonicalize_if_exists(&missing).expect("missing leaves resolve against the root"),
        canonical_root.join("missing").join("leaf.au")
    );
}

#[test]
fn qualify_namespace_paths_recurse_into_nested_modules() {
    let program = check_source("def main():\n    pass\n").expect("program checks");
    let leaf = exported_namespace(&["user".to_string()], &program);
    let leaf_path = leaf.path.clone();
    let mut parent = exported_namespace(&["pkg".to_string()], &program);
    let parent_path = parent.path.clone();
    parent.modules.insert("user".to_string(), leaf.into());
    let mut modules = BTreeMap::from([("pkg".to_string(), parent.into())]);
    qualify_imported_module_namespaces(&mut modules, "dep", &BTreeSet::new());
    let parent = modules.get("pkg").expect("parent namespace");
    assert_eq!(parent.path, format!("dep.{parent_path}"));
    assert_eq!(
        parent.modules.get("user").expect("nested namespace").path,
        format!("dep.{leaf_path}")
    );
}

#[test]
fn export_qualification_covers_returned_views_and_callable_type_refs() {
    let program =
        check_source("class Box:\n    value: int64\n\ndef main():\n    pass\n").expect("checks");
    let qualified_box = format!("{}.Box", program.module_name);
    let view = crate::sema::Type::ReturnedView(Box::new(crate::sema::ReturnedViewType {
        mutable: true,
        pointee: crate::sema::Type::named("Box"),
        origin: 1,
    }));
    let crate::sema::Type::ReturnedView(qualified) = qualify_export_type(&program, &view) else {
        panic!("returned views stay returned views");
    };
    assert!(qualified.mutable);
    assert_eq!(qualified.origin, 1);
    assert_eq!(
        qualified.pointee,
        crate::sema::Type::named(qualified_box.as_str())
    );

    let callable_ref = TypeRef::callable(
        false,
        crate::ast::ReceiverKind::Borrow,
        TypeRef::function(vec![type_ref("Box")], type_ref("Box"), Span::new(1, 1)),
        Span::new(1, 1),
    );
    let qualified_ref = qualify_export_type_ref(&program, &callable_ref);
    let crate::ast::TypeRefKind::Callable { signature, .. } = &qualified_ref.kind else {
        panic!("callable refs stay callable refs");
    };
    let (params, return_type) = signature
        .function_parts()
        .expect("callable signature stays structural");
    assert_eq!(named_ref_name(&params[0].ty), qualified_box);
    assert_eq!(named_ref_name(return_type), qualified_box);
}

#[test]
fn sequence_builtin_programs_run_in_the_library_interpreter() {
    let source = r#"class Person:
    name: str
    age: int64


def by_age(person: Person) -> int64:
    return person.age


def numbers() -> list[int64]:
    return [5, 4, 9]


def main() -> None:
    names = ["b", "a", "c"]
    print(sorted(names))
    print(sorted(names, reverse=true))
    print(names)
    print(sorted(numbers()))
    print(sorted({3, 1, 2}))
    print(sorted(range(3), reverse=true))
    print(reversed(names))
    print(reversed(range(4)))
    print(list(names))
    print(list(range(4)))
    print(len(list({7, 8})))

    people = [Person(name="ada", age=36), Person(name="bo", age=19), Person(name="cy", age=36)]
    by_years = sorted(people, key=by_age)
    print(f"{by_years[0].name} {by_years[1].name} {by_years[2].name}")
    by_name = sorted(people, key=lambda person: person.name.clone(), reverse=true)
    print(f"{by_name[0].name} {by_name[2].name}")

    view middle = names[1:]
    print(sorted(middle))
    print(reversed(middle))

    values = [0, 1, 2, 3, 4, 5, 6]
    print(values[::2])
    print(values[::-1])
    print(values[1:6:2])
    print(values[5:1:-2])
    print(values[-1::-3])
    print(values[::10])
    print(values[3:3:-1])
    print(names[::-1])
    print(middle[::-1])
    print("héllo wörld"[::-1])
    print("abcdef"[1::2])
    empty: list[int64] = []
    print(empty[::-1])

    print(values[:2] + values[5:])
    print(names + ["d"])
    print([0] * 3)
    print(2 * names)
    print(names * 0)
    times: int32 = 2
    print([1, 2] * times)

    mut collected: list[str] = []
    collected += names
    collected += ["z"]
    collected += collected
    print(collected)
"#;
    assert_eq!(
        crate::run_source(source)
            .expect("sequence_builtins runs")
            .stdout,
        r#"[a, b, c]
[c, b, a]
[b, a, c]
[4, 5, 9]
[1, 2, 3]
[2, 1, 0]
[c, a, b]
[3, 2, 1, 0]
[b, a, c]
[0, 1, 2, 3]
2
bo ada cy
cy ada
[a, c]
[c, a]
[0, 2, 4, 6]
[6, 5, 4, 3, 2, 1, 0]
[1, 3, 5]
[5, 3]
[6, 3, 0]
[0]
[]
[c, a, b]
[c, a]
dlröw olléh
bdf
[]
[0, 1, 5, 6]
[b, a, c, d]
[0, 0, 0]
[b, a, c, b, a, c]
[]
[1, 2, 1, 2]
[b, a, c, z, b, a, c, z]
"#
    );
    crate::lower_source_to_mir(source).expect("sequence_builtins lowers");
    let source = r#"def every_other(values: Span[int64]) -> list[int64]:
    picked = values[::2]
    return picked


def main() -> None:
    words = {"b", "a", "c"}
    copied = list(words)
    print(len(copied))
    print(sorted(words))
    print(sorted(words, reverse=true))
    nested = [[1], [2, 3], [4]]
    print(list(nested))
    view middle = nested[0:]
    stepped = middle[::2]
    print(stepped)
    picked = "abcdef"[::2]
    print(picked)
    print(reversed(sorted(words)))
    print(len(nested * 2))
    print(len(2 * list(words)))
    count = 2
    print(len(copied * count))
    print("abc"[::1])
    print(every_other([1, 2, 3, 4, 5]))
"#;
    assert_eq!(
        crate::run_source(source)
            .expect("sequence_builtins_owned_elements runs")
            .stdout,
        r#"3
[a, b, c]
[c, b, a]
[[1], [2, 3], [4]]
[[1], [4]]
ace
[c, b, a]
6
6
6
abc
[1, 3, 5]
"#
    );
    crate::lower_source_to_mir(source).expect("sequence_builtins_owned_elements lowers");
}

#[test]
fn debug_builds_emit_line_tables_and_variables_for_every_value_kind() {
    let source = r#"class Point:
    x: int64
    y: float64

class Tag:
    name: str

def scale(point: Point, by: float64) -> float64:
    total = point.y * by
    return total

def main() -> None:
    flag = true
    small: uint8 = 7
    mut count: int32 = 3
    words = ["a", "b"]
    tag = Tag(name="t")
    p = Point(x=1, y=2.5)
    for word in words:
        print(word)
    count = count + 1
    print(f"{flag} {small} {count} {tag.name} {scale(p, 2.0)}")
"#;
    let path = std::path::Path::new("/tmp/debug_value_kinds.au");
    let module = crate::lower_path_with_source_to_mir_with_source_locations(path, source)
        .expect("the program lowers with source locations");
    let objects = crate::emit_host_native_debug_objects_with_metadata(
        &module,
        &path.display().to_string(),
        source,
    )
    .expect("the program emits debug objects");
    assert_eq!(objects.len(), 1);
    let has = |needle: &[u8]| {
        objects[0]
            .windows(needle.len())
            .any(|window| window == needle)
    };
    assert!(has(b"debug_line"));
    assert!(has(b"debug_info"));
    for name in ["AuraValue", "Point", "word", "total", "flag", "small"] {
        assert!(has(name.as_bytes()), "debug info names `{name}`");
    }
}

#[test]
fn eprint_writes_to_stderr_and_leaves_stdout_alone() {
    let output = run_source(
        "def main():\n    eprint(f\"warn {1}\")\n    print(\"out\")\n    eprint([2, 3])\n",
    )
    .expect("eprint should run");
    assert_eq!(output.stdout, "out\n");
}

#[test]
fn a_consumer_trap_closes_its_paused_generator_first_on_the_interpreter() {
    let error = run_source(include_str!(
        "../tests/fixtures/run-fail/generator_caller_trap.au"
    ))
    .expect_err("the consumer traps");
    assert_eq!(error.message, "assertion failed");
    assert_eq!(
        error.partial_stdout.as_deref(),
        Some(include_str!(
            "../tests/fixtures/run-fail/generator_caller_trap.stdout"
        ))
    );
}

#[test]
fn generator_bodies_wait_on_the_interpreter() {
    let output = run_source(include_str!(
        "../tests/fixtures/run-pass/generator_waits.au"
    ))
    .expect("generator waits run");
    assert_eq!(
        output.stdout,
        include_str!("../tests/fixtures/run-pass/generator_waits.stdout")
    );
}

#[test]
fn bounded_iterator_type_params_loop_and_match_on_the_interpreter() {
    let source = concat!(
        "from iter import Generator, Iterator, Step\n",
        "\n",
        "def total[I: Iterator[int64]](it: own I) -> int64:\n",
        "    mut sum = 0\n",
        "    for x in it:\n",
        "        sum += x\n",
        "    return sum\n",
        "\n",
        "def first[I: Iterator[int64]](it: own I) -> int64:\n",
        "    mut src = it\n",
        "    match own src.next():\n",
        "        case Item(x):\n",
        "            return x\n",
        "        case _:\n",
        "            return -1\n",
        "\n",
        "def count(n: int64) -> Generator[int64]:\n",
        "    for i in range(n):\n",
        "        yield i\n",
        "\n",
        "def main():\n",
        "    print(total(count(4)))\n",
        "    print(first(count(0)))\n",
        "    print(first(count(3)))\n",
    );
    let output = run_source(source).expect("bounded iterator loops run");
    assert_eq!(output.stdout, "6\n-1\n0\n");
}

#[test]
fn iterator_loops_rewrite_inside_every_statement_form_on_the_interpreter() {
    let source = concat!(
        "from iter import Iterator, Step\n",
        "\n",
        "class Countdown:\n",
        "    n: int64\n",
        "\n",
        "impl Iterator[int64] for Countdown:\n",
        "    def next(mut self) -> Step[int64]:\n",
        "        if self.n == 0:\n",
        "            return Step.End\n",
        "        self.n -= 1\n",
        "        return Step.Item(self.n)\n",
        "\n",
        "trait Summer:\n",
        "    def total(self) -> int64:\n",
        "        mut s = 0\n",
        "        for x in Countdown(n=3):\n",
        "            s += x\n",
        "        return s\n",
        "\n",
        "class Bag:\n",
        "    v: int64\n",
        "\n",
        "impl Summer for Bag:\n",
        "    pass\n",
        "\n",
        "def main():\n",
        "    mut xs = [0, 0]\n",
        "    xs[0] = 1\n",
        "    view first = xs\n",
        "    a, b = (1, 2)\n",
        "    match a:\n",
        "        case 1 if b == 2:\n",
        "            print(\"guard\")\n",
        "        case _:\n",
        "            print(\"other\")\n",
        "    if a == 0:\n",
        "        print(\"then\")\n",
        "    else:\n",
        "        print(\"else\")\n",
        "    for x in Countdown(n=2):\n",
        "        print(x + first[0])\n",
        "    print(Bag(v=1).total())\n",
    );
    let output = run_source(source).expect("iterator loops in trait defaults run");
    assert_eq!(output.stdout, "guard\nelse\n2\n1\n3\n");
}

#[test]
fn into_iterator_sources_and_associated_types_run_on_the_interpreter() {
    let output = run_source(include_str!("../tests/fixtures/run-pass/into_iterator.au"))
        .expect("into_iterator runs");
    assert_eq!(
        output.stdout,
        include_str!("../tests/fixtures/run-pass/into_iterator.stdout")
    );
}

#[test]
fn associated_type_bounds_run_on_the_interpreter() {
    for (source, expected) in [
        (
            include_str!("../tests/fixtures/run-pass/into_iterator_bounds.au"),
            include_str!("../tests/fixtures/run-pass/into_iterator_bounds.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/associated_type_bounds.au"),
            include_str!("../tests/fixtures/run-pass/associated_type_bounds.stdout"),
        ),
    ] {
        let output = run_source(source).expect("associated type bounds run");
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn fast_iteration_forms_run_on_the_interpreter() {
    for (source, expected) in [
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_edges.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_edges.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_scopes.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_scopes.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_text.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_text.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_values.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_values.stdout"),
        ),
    ] {
        let output = run_source(source).expect("fast iteration runs");
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn generator_values_lists_classes_and_pipelines_check_in_fast_form() {
    crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.borrow_mut().clear());
    let source = include_str!("../tests/fixtures/run-pass/fast_iteration_values.au");
    let output = run_source(source).expect("fast iteration runs");
    assert_eq!(
        output.stdout,
        include_str!("../tests/fixtures/run-pass/fast_iteration_values.stdout")
    );
    let fallbacks = crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.take());
    assert!(fallbacks.is_empty(), "fast forms fell back: {fallbacks:?}");
}

/// The MIR of `main` and the functions it reads iterators in, with the
/// module that holds them, checked without a fall back to a slower form.
fn lowered_in_fast_form(source: &str) -> crate::MirModule {
    crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.borrow_mut().clear());
    let module = lower_source_to_mir(source).expect("the program lowers");
    let fallbacks = crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.take());
    assert!(fallbacks.is_empty(), "fast forms fell back: {fallbacks:?}");
    module
}

#[test]
fn iterator_pipelines_ends_and_frames_check_in_fast_form() {
    for (source, expected) in [
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_pipelines.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_pipelines.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_ends.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_ends.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/fast_iteration_frames.au"),
            include_str!("../tests/fixtures/run-pass/fast_iteration_frames.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/generators_held_and_returned.au"),
            include_str!("../tests/fixtures/run-pass/generators_held_and_returned.stdout"),
        ),
    ] {
        let module = lowered_in_fast_form(source);
        let output = crate::run_mir(&module).expect("fast iteration runs");
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn a_generator_read_for_its_items_never_runs_as_a_coroutine() {
    // Each body reads generators in one of the ways that need no `Step`.
    let bodies = [
        "for v in numbers(n).map(lambda v: v + 1).filter(lambda v: v > 2).take(3):\n        total += v",
        "for v in numbers(n).skip(1).skip_while(lambda v: v < 2).take_while(lambda v: v < 4):\n        total += v",
        "for (i, v) in numbers(n).enumerated():\n        total += i * v",
        "for (i, v) in enumerate(numbers(n)):\n        total += i * v",
        "for (a, b) in zip(numbers(n), numbers(n).map(lambda v: v * v)):\n        total += a * b",
        "for (a, b) in pairs(n):\n        total += a * b",
        "for (a, b) in pairs(n).filter(lambda p: p[1] == 1):\n        total += a * b",
        "kept = numbers(n).map(lambda v: v * 3).filter(lambda v: v % 2 == 0)\n    for v in kept.take(4):\n        total += v",
        "mut source = numbers(n)\n    for v in mut source:\n        total += v\n        if v == 2:\n            break\n    for v in mut source:\n        total -= v",
        "total = len(numbers(n).filter(lambda v: v > 1).collect())",
        "total = numbers(n).filter(lambda v: v > 1).count()",
        "total = numbers(n).map(lambda v: v + 1).fold(0, lambda a, v: a + v)",
        "if numbers(n).any(lambda v: v == 3):\n        total = 1",
        "if numbers(n).map(lambda v: v + 1).all(lambda v: v < 9):\n        total = 1",
        "total = sum(numbers(n).map(lambda v: v * 2))",
        "total = len([v for v in numbers(n).map(lambda v: v * 2) if v > 2])",
        "for w in words([\"a bc\", \"d e\"]):\n        total += w.byte_len()",
        "for run in runs(n):\n        total += len(run)",
        "mut source = numbers(n)\n    while true:\n        match own source.next():\n            case Item(v):\n                total += v\n            case _:\n                break",
        // Functions and methods that hand on a generator.
        "for v in few(n):\n        total += v",
        "total = sum(few(n).map(lambda v: v * 2))",
        "mut source = few(n)\n    for v in mut source:\n        total += v",
        "log = Log(size=n)\n    for v in log.readings():\n        total += v",
        "log = Log(size=n)\n    total = log.readings().filter(lambda v: v > 1).count()",
    ];
    for body in bodies {
        let source = format!(
            "from iter import Generator\n\n\
             def numbers(n: int64) -> Generator[int64]:\n    mut i = 0\n    while i < n:\n        yield i\n        i += 1\n\n\
             def few(n: int64) -> Generator[int64]:\n    if n > 4:\n        return numbers(4)\n    return numbers(n)\n\n\
             class Log:\n    size: int64\n\n    def readings(self) -> Generator[int64]:\n        return few(self.size)\n\n\
             def pairs(n: int64) -> Generator[(int64, int64)]:\n    for i in range(n):\n        yield (i, i % 2)\n\n\
             def words(lines: own list[str]) -> Generator[str]:\n    for line in lines:\n        for word in line.split(\" \"):\n            yield word.clone()\n\n\
             def runs(n: int64) -> Generator[list[int64]]:\n    mut run: list[int64] = []\n    for i in range(n):\n        run.append(i)\n        if len(run) == 2:\n            yield run\n            run = []\n    yield run\n\n\
             def main():\n    n = 6\n    mut total = 0\n    {body}\n    print(total)\n"
        );
        let module = lowered_in_fast_form(&source);
        let main = module
            .functions
            .iter()
            .find(|function| function.name == "main")
            .expect("main is lowered");
        let main = format!("{main:?}");
        for slow in [
            "iter.Generator",
            "iter.MapIter",
            "iter.FilterIter",
            "iter.Step",
        ] {
            assert!(!main.contains(slow), "{slow} in `{body}`");
        }
    }
}

#[test]
fn a_match_on_the_next_item_of_a_generator_makes_no_step() {
    let program = |arms: &str| {
        format!(
            "from iter import Generator\n\n\
             def numbers(n: int64) -> Generator[int64]:\n    for i in range(n):\n        yield i\n\n\
             class Reader:\n    source: Generator[int64]\n\n    def pull(mut self) -> int64:\n        match own self.source.next():\n{arms}\n\n\
             def main():\n    mut reader = Reader(source=numbers(2))\n    print(f\"{{reader.pull()}} {{reader.pull()}} {{reader.pull()}}\")\n"
        )
    };
    let item = "            case Item(value):\n                return value";
    let end = "            case End:\n                return -1";
    let rest = "            case _:\n                return -1";
    let zero = "            case Item(0):\n                return 0\n            case Item(value):\n                return value";
    for (arms, split) in [
        (format!("{item}\n{rest}"), true),
        (format!("{item}\n{end}"), true),
        (format!("{end}\n{item}"), true),
        // A pattern that may refuse the item needs the whole `Step`.
        (format!("{zero}\n{rest}"), false),
    ] {
        let module = lowered_in_fast_form(&program(&arms));
        let pull = module
            .functions
            .iter()
            .find(|function| function.name == "Reader.pull")
            .expect("the method is lowered");
        assert_eq!(!format!("{pull:?}").contains("iter.Step"), split, "{arms}");
        let output = crate::run_mir(&module).expect("the program runs");
        assert_eq!(output.stdout, "0 1 -1\n", "{arms}");
    }
}

#[test]
fn a_generator_of_class_items_alone_gets_a_frame() {
    // Nothing else in this module needs the extended form.
    let source = concat!(
        "from iter import Generator\n\n",
        "copy class Event:\n    time: int64\n    kind: int64\n\n",
        "def count(n: int64) -> Generator[Event]:\n",
        "    for i in range(n):\n",
        "        yield Event(time=i, kind=2)\n\n",
        "def main():\n",
        "    mut total = 0\n",
        "    for event in count(5):\n",
        "        total += event.time * event.kind\n",
        "    print(total)\n",
    );
    let module = lower_source_to_mir(source).expect("the program lowers");
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main is lowered");
    assert!(!format!("{main:?}").contains("Generator"));
    assert_eq!(
        crate::run_mir(&module).expect("the program runs").stdout,
        "20\n"
    );
}

#[test]
fn a_generator_of_copy_class_items_checks_in_fast_form() {
    crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.borrow_mut().clear());
    let source = include_str!("../tests/fixtures/run-pass/fast_iteration_copy_classes.au");
    let module = lower_source_to_mir(source).expect("the program lowers");
    let fallbacks = crate::sema::FAST_FALLBACKS.with(|fallbacks| fallbacks.take());
    assert!(fallbacks.is_empty(), "fast forms fell back: {fallbacks:?}");
    let output = crate::run_mir(&module).expect("fast iteration runs");
    assert_eq!(
        output.stdout,
        include_str!("../tests/fixtures/run-pass/fast_iteration_copy_classes.stdout")
    );
}

#[test]
fn generators_run_lazily_and_close_on_the_interpreter() {
    let source = concat!(
        "from iter import Generator, Step\n",
        "\n",
        "class Tracer:\n",
        "    def __enter__(mut self) -> None:\n",
        "        print(\"enter\")\n",
        "\n",
        "    def __exit__(mut self) -> None:\n",
        "        print(\"exit\")\n",
        "\n",
        "def count(n: int64) -> Generator[int64]:\n",
        "    print(\"start\")\n",
        "    with Tracer() as t:\n",
        "        for i in range(n):\n",
        "            yield i\n",
        "\n",
        "def main():\n",
        "    mut g = count(3)\n",
        "    print(\"made\")\n",
        "    match g.next():\n",
        "        case Step.Item(v):\n",
        "            print(v)\n",
        "        case _:\n",
        "            pass\n",
        "    g.close()\n",
        "    g.close()\n",
        "    match g.next():\n",
        "        case Step.Item(v):\n",
        "            print(v)\n",
        "        case _:\n",
        "            print(\"end\")\n",
        "    for x in count(2):\n",
        "        print(x)\n",
    );
    let output = run_source(source).expect("generators run");
    assert_eq!(
        output.stdout,
        "made\nstart\nenter\n0\nexit\nend\nstart\nenter\n0\n1\nexit\n"
    );

    let trap = run_source(concat!(
        "from iter import Generator\n",
        "\n",
        "def bad() -> Generator[int64]:\n",
        "    yield 1\n",
        "    assert false, \"broke\"\n",
        "\n",
        "def main():\n",
        "    for x in bad():\n",
        "        print(x)\n",
    ))
    .expect_err("the body traps");
    assert!(trap.message.contains("broke"), "{trap:?}");
    let chain = aura_core::diag::visible_call_frames(&trap.call_frames)
        .into_iter()
        .map(|frame| frame.function)
        .collect::<Vec<_>>();
    assert_eq!(chain, ["bad", "main"], "{trap:?}");
}

/// Programs that used to fail after checking: a lambda that calls a method
/// on an element of a captured list, a local bound to a name a shared
/// `match` binds or to a borrowed value, an `impl` for a union type, an
/// explicit type argument that names the enclosing function's type
/// parameter, and `for` invariants that hold when the loop runs out. The
/// fixture suites run the same files through both backends.
#[test]
fn programs_the_checker_accepted_but_lowering_refused_run() {
    macro_rules! run_pass {
        ($name:literal) => {
            (
                $name,
                include_str!(concat!("../tests/fixtures/run-pass/", $name, ".au")),
                include_str!(concat!("../tests/fixtures/run-pass/", $name, ".stdout")),
            )
        };
    }
    let fixtures = [
        run_pass!("lambda_element_method_calls"),
        run_pass!("match_shared_binding_aliases"),
        run_pass!("union_type_trait_impls"),
        run_pass!("explicit_enclosing_type_arguments"),
        run_pass!("for_invariants_at_loop_end"),
    ];
    for (name, source, expected) in fixtures {
        let output = run_source(source).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(
            output.stdout.replace("\r\n", "\n").trim_end(),
            expected.replace("\r\n", "\n").trim_end(),
            "{name}"
        );
    }
}

/// A parameter or a local with the name of a module means the binding, in the
/// entry file and in modules it imports.
#[test]
fn a_binding_with_the_name_of_a_module_is_not_the_module() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");
    let output = run_path(&fixtures.join("names_like_modules.au")).expect("the program runs");
    assert_eq!(
        output.stdout.replace("\r\n", "\n"),
        include_str!("../tests/fixtures/run-pass/names_like_modules.stdout").replace("\r\n", "\n"),
    );
}

#[test]
fn a_for_invariant_that_ignores_the_target_is_checked_when_the_loop_runs_out() {
    let failed = run_source(include_str!(
        "../tests/fixtures/run-fail/for_invariant_fails_at_end.au"
    ))
    .expect_err("the invariant fails after the last element");
    assert_eq!(failed.code, "AU4009", "{failed:?}");
    assert!(
        failed
            .message
            .contains("`invariant` clause failed: `last >= 0`"),
        "{failed:?}"
    );

    // The clause is checked before the first element too, and an empty
    // loop checks it once.
    let entry = run_source(concat!(
        "def main():\n",
        "    limit = 0 - 1\n",
        "    for value in list[int64]():\n",
        "        invariant limit >= 0\n",
        "        print(value)\n",
    ))
    .expect_err("the invariant fails on entry");
    assert_eq!(entry.code, "AU4009", "{entry:?}");

    // A clause that reads the target is checked only with the target
    // bound, so nothing checks it once the loop runs out.
    let output = run_source(concat!(
        "def main():\n",
        "    mut last = 0\n",
        "    for value in [1, 2, 3]:\n",
        "        invariant value > last\n",
        "        last = value\n",
        "    for index, value in enumerate([5, 6]):\n",
        "        invariant index >= 0 and value > index\n",
        "        last = value\n",
        "    print(last)\n",
    ))
    .expect("target invariants hold in the body");
    assert_eq!(output.stdout, "6\n");
}

#[test]
fn ordered_collections_use_their_declared_order_and_own_elements() {
    for (source, expected) in [
        (
            include_str!("../tests/fixtures/run-pass/ordered_collections.au"),
            include_str!("../tests/fixtures/run-pass/ordered_collections.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/ordered_collections_rebalance.au"),
            include_str!("../tests/fixtures/run-pass/ordered_collections_rebalance.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/ordered_collection_keys.au"),
            include_str!("../tests/fixtures/run-pass/ordered_collection_keys.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/ordered_collection_snapshots.au"),
            include_str!("../tests/fixtures/run-pass/ordered_collection_snapshots.stdout"),
        ),
        (
            include_str!("../tests/fixtures/run-pass/ordered_scalar_swaps.au"),
            include_str!("../tests/fixtures/run-pass/ordered_scalar_swaps.stdout"),
        ),
    ] {
        assert_eq!(
            run_source(source)
                .expect("ordered collection fixture should run")
                .stdout,
            expected
        );
    }
    for source in [
        include_str!("../tests/fixtures/check-fail/ordered_heap_requires_order.au"),
        include_str!("../tests/fixtures/check-fail/sorted_key_requires_order.au"),
    ] {
        let error = check_source(source).expect_err("unordered keys should be rejected");
        assert!(error.message.contains("does not implement trait `Ord["));
    }
    let error = check_source(include_str!(
        "../tests/fixtures/check-fail/ordered_lookup_owns_clone.au"
    ))
    .expect_err("reading a retained non-cloneable RNG must fail");
    assert_eq!(error.code, "AU3007");
    let error = check_source(include_str!(
        "../tests/fixtures/check-fail/ordered_storage_is_private.au"
    ))
    .expect_err("the type-erased collection storage must be private");
    assert!(error.message.contains("private"));
    let error = check_source(include_str!(
        "../tests/fixtures/check-fail/ordered_storage_type_is_private.au"
    ))
    .expect_err("the store definition is internal even in a type annotation");
    assert!(error.message.contains("collections.__Store"));
}

#[test]
fn platform_examples_select_the_targets_process_abi_and_command() {
    use crate::const_eval::FrozenValue;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (target, symbol, command) in [
        ("x86_64-pc-windows-msvc", "_getpid", "cmd.exe"),
        ("aarch64-unknown-linux-gnu", "getpid", "/bin/echo"),
    ] {
        let config = crate::BuildConfig::for_target(target, false).unwrap();
        crate::with_build_config(config, || {
            let program = check_path(&root.join("packages/ffi_getpid/src/main.au")).unwrap();
            let declaration = &program.extern_functions["getpid"].decl;
            assert!(
                matches!(&declaration.return_type.kind, crate::ast::TypeRefKind::Named { name, args } if name == "int32" && args.is_empty())
            );
            assert_eq!(
                declaration.symbol.as_ref().unwrap_or(&declaration.name),
                symbol
            );
            let program = check_path(&root.join("io/process_run.au")).unwrap();
            let (_, FrozenValue::List(_, argv)) = program
                .frozen_constants
                .iter()
                .find(|(key, _)| key.ends_with("::echo_command"))
                .expect("the selected command is compiled into the example")
            else {
                panic!("expected a command argument list");
            };
            assert_eq!(argv.first(), Some(&FrozenValue::Str(command.into())));
        });
    }
}

#[test]
fn bare_board_examples_freeze_their_uart_address_and_decimal_divisors() {
    use crate::const_eval::FrozenValue;

    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/freestanding/kernel/src/main.au");
    for (target, uart) in [
        ("aarch64-unknown-none", 0x0900_0000),
        ("riscv64gc-unknown-none-elf", 0x1000_0000),
    ] {
        crate::with_build_config(
            crate::BuildConfig::for_target(target, false).unwrap(),
            || {
                let program = check_path(&source).unwrap();
                let value =
                    |name| &program.frozen_constants[&format!("{}::{name}", program.module_name)];
                assert!(
                    matches!(value("serial_port"), FrozenValue::Int(n) if n.as_i128() == Some(uart))
                );
                let FrozenValue::List(_, powers) = value("decimal_powers") else {
                    panic!("expected the decimal power table");
                };
                assert_eq!(powers.len(), 20);
                for (i, entry) in powers.iter().enumerate() {
                    assert!(
                        matches!(entry, FrozenValue::Int(n) if n.as_i128() == Some(10i128.pow(i as u32)))
                    );
                }
            },
        );
    }
}

#[test]
fn verification_names_assembly_in_an_import_and_in_editor_source() {
    let temp = TempDir::new("aura-verify-machine-source");
    let main = temp.path().join("main.au");
    let driver = temp.path().join("driver.au");
    fs::write(&main, "import driver\n").unwrap();
    fs::write(&driver, "module_asm(\"nop\")\n").unwrap();
    let options = crate::verify::Options::default();
    let imported = crate::verify_path(&main, &options).expect_err("assembly is opaque to proof");
    assert_eq!(imported.code, "AU4035");
    let reported_path = imported
        .render_path
        .as_deref()
        .expect("imported source path");
    assert_eq!(
        fs::canonicalize(reported_path).unwrap(),
        fs::canonicalize(&driver).unwrap()
    );
    assert_eq!(imported.span.unwrap().line, 1);
    let direct =
        crate::verify_path_with_source(&main, "def f() -> None:\n    asm(\"nop\")\n", &options)
            .unwrap_err();
    assert_eq!(direct.code, "AU4035");
    assert_eq!(direct.span.unwrap().line, 2);
}

#[test]
fn machine_code_in_lowered_imports_stops_proof_before_solver_or_cache() {
    use crate::inline_asm::MachineAsm;
    use crate::mir::Instruction;
    let program = check_source("def f() -> None:\n    pass\n").unwrap();
    let mut mir = crate::mir::lower_for_verification(&program);
    let options = crate::verify::Options {
        solver: Some("missing-solver-for-assembly-boundary".to_owned()),
        ..Default::default()
    };
    mir.foreign_link.module_asm.push("nop".into());
    assert_eq!(
        crate::verify::verify_module(&program, &mir, &options)
            .unwrap_err()
            .code,
        "AU4035"
    );

    mir.foreign_link.module_asm.clear();
    let span = Span::new(3, 5);
    mir.functions[0].blocks[0]
        .instructions
        .push(Instruction::InlineAsm {
            asm: MachineAsm {
                arch: "x86_64".into(),
                noreturn: false,
                template: "nop".into(),
                constraints: "~{memory}".into(),
                pure: false,
                input_widths: vec![],
                output_widths: vec![],
            },
            inputs: vec![],
            outputs: vec![],
            span,
        });
    let error = crate::verify::verify_module(&program, &mir, &options).unwrap_err();
    assert_eq!(error.code, "AU4035");
    assert_eq!(error.span, Some(span));
}

#[test]
fn diamond_import_adds_module_assembly_once_and_checks_its_package_grant() {
    let temp = TempDir::new("aura-shared-assembly");
    let src = temp.path().join("src");
    fs::create_dir(&src).unwrap();
    let manifest = "[package]\nname = \"bits\"\nversion = \"1.0.0\"\nedition = \"2026\"\n";
    let path = temp.path().join("Aura.toml");
    fs::write(&path, format!("{manifest}allow_ffi = true\n")).unwrap();
    fs::write(
        src.join("common.au"),
        "module_asm(\".text\\n.globl single_noop\\nsingle_noop: ret\")\n",
    )
    .unwrap();
    for name in ["left", "right"] {
        fs::write(src.join(format!("{name}.au")), "import common\n").unwrap();
    }
    let entry = src.join("main.au");
    fs::write(&entry, "import left\nimport right\n").unwrap();
    let target = crate::FreestandingTarget::X86_64;
    let mir = crate::with_freestanding_target(target, || {
        crate::lower_path_to_mir_with_source_locations(&entry)
    })
    .unwrap();
    assert_eq!(mir.foreign_link.module_asm.len(), 1);
    crate::emit_freestanding_object(&mir, "main.au", "", target).unwrap();
    fs::write(path, manifest).unwrap();
    let error = crate::with_freestanding_target(target, || crate::check_path(&entry)).unwrap_err();
    assert!(error.message.contains("allow_ffi"), "{error:?}");
}

pub(super) fn disassemble_asm_entry(bytes: &[u8]) -> String {
    use std::process::Command;
    let temp = TempDir::new("aura-asm-disassembly");
    let obj = temp.path().join("entry.o");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let libdir = Command::new(rustc)
        .args(["--print", "target-libdir"])
        .output()
        .unwrap();
    assert!(libdir.status.success());
    let libdir = String::from_utf8(libdir.stdout).unwrap();
    let objdump = Path::new(libdir.trim())
        .parent()
        .unwrap()
        .join("bin")
        .join(format!("llvm-objdump{}", std::env::consts::EXE_SUFFIX));
    fs::write(&obj, bytes).unwrap();
    let output = Command::new(&objdump)
        .args(["-d", "--disassemble-symbols=entry"])
        .arg(&obj)
        .output()
        .expect("rustup llvm-tools-preview supplies llvm-objdump");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn disassembles_inline_assembly_in_the_export_on_each_target() {
    for (target, instruction) in [
        (crate::FreestandingTarget::X86_64, "pause"),
        (crate::FreestandingTarget::Aarch64, "yield"),
        (crate::FreestandingTarget::Riscv64, "wfi"),
    ] {
        let source = format!("export \"C\" def entry() -> None:\n    asm(\"{instruction}\")\n");
        let program = crate::with_freestanding_target(target, || {
            crate::check_module_with_builtin_imports(parse_source(&source).unwrap())
        })
        .unwrap();
        let module = crate::mir::lower_with_source_locations(&program);
        let bytes = crate::emit_freestanding_object(&module, "entry.au", &source, target).unwrap();
        let listing = disassemble_asm_entry(&bytes);
        assert!(
            listing
                .lines()
                .any(|line| line.split_whitespace().last() == Some(instruction)),
            "{listing}"
        );
    }
}

#[test]
fn unused_imported_machine_routines_do_not_block_proof() {
    use crate::inline_asm::MachineAsm;
    use crate::mir::Instruction;

    let program = check_source("def entry() -> None:\n    assert true\n").unwrap();
    let mut module = crate::mir::lower_for_verification(&program);
    let mut routine = module.functions[0].clone();
    routine.module_name = "mem".into();
    routine.name = "mem::halt".into();
    routine.blocks[0].instructions = vec![Instruction::InlineAsm {
        asm: MachineAsm {
            arch: "x86_64".into(),
            noreturn: false,
            template: "hlt".into(),
            constraints: "~{memory}".into(),
            pure: false,
            input_widths: vec![],
            output_widths: vec![],
        },
        inputs: vec![],
        outputs: vec![],
        span: Span::new(1, 1),
    }];
    module.functions.push(routine);

    // Reaching the normal solver lookup proves the unused routine was ignored.
    let options = crate::verify::Options {
        solver: Some("missing-solver-for-unused-routine".into()),
        ..Default::default()
    };
    assert_eq!(
        crate::verify::verify_module(&program, &module, &options)
            .unwrap_err()
            .code,
        "AU5103"
    );
}

#[test]
fn imported_c_layout_queries_use_public_types_and_respect_shadowing() {
    let temp = TempDir::new("aura-layout-query-imports");
    fs::create_dir(temp.path().join("src")).unwrap();
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"layouts\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
    )
    .unwrap();
    fs::write(
        temp.path().join("src/records.au"),
        "public extern \"C\" packed class Header:\n    tag: uint8\n    word: uint32\n\nextern \"C\" class Hidden:\n    word: uint32\n",
    )
    .unwrap();
    let imports = "import mem as m\nimport records as r\n";
    let main = temp.path().join("src/main.au");
    let source = format!(
        "{imports}\nrecord_bytes = m.size_of(fixed[r.Header, 3])\ndef main():\n    print(record_bytes)\n    print(m.align_of(r.Header))\n    print(m.offset_of(r.Header, word))\n"
    );
    fs::write(&main, &source).unwrap();
    assert_eq!(run_path(&main).unwrap().stdout, "15\n1\n1\n");
    for (param, query) in [
        ("", "m.size_of(r.Hidden)"),
        ("", "m.size_of(r.Header.word)"),
        ("", "m.size_of(r.Header[uint8])"),
        ("", "m.size_of(fixed[uint32, 2, 1])"),
        ("r: int32", "m.size_of(r.Header)"),
    ] {
        let probe = format!("{imports}\ndef probe({param}) -> uint64:\n    return {query}\n");
        assert_eq!(
            check_path_with_source(&main, &probe).unwrap_err().code,
            "AU2086",
            "{probe}"
        );
    }
}

#[test]
fn freestanding_state_selection_uses_the_target_and_the_entry_packages_flags() {
    use crate::{
        check_freestanding_path, const_eval::FrozenValue, current_build_config, with_build_config,
        BuildConfig,
    };

    let temp = TempDir::new("aura-conditional-module-state");
    fs::create_dir(temp.path().join("src")).unwrap();
    fs::write(temp.path().join("Aura.toml"),
        "[package]\nname = \"board\"\nversion = \"0.1.0\"\nedition = \"2026\"\n[build.cfg]\nboard_state = true\n").unwrap();
    let path = temp.path().join("src/main.au");
    fs::write(&path, "import build\nif build.freestanding and \"board_state\" in build.cfg:\n    public mut ticks: uint64 = 0\nelse:\n    public const ticks: uint64 = 9\nconst arch = build.arch.clone()\n").unwrap();

    let hosted = BuildConfig::for_target("aarch64-unknown-linux-gnu", false).unwrap();
    with_build_config(hosted.clone(), || {
        let program = check_path(&path).unwrap();
        assert!(!program.constants["ticks"].decl.mutable);
        let bare = check_freestanding_path(&path, None).unwrap();
        assert!(bare.constants["ticks"].state.is_some());
        assert_eq!(current_build_config(), hosted);
    });
    let riscv = BuildConfig::for_target("riscv64gc-unknown-none-elf", false).unwrap();
    with_build_config(riscv, || {
        for program in [
            check_path(&path).unwrap(),
            check_freestanding_path(&path, None).unwrap(),
        ] {
            assert!(program.constants["ticks"].state.is_some());
            assert_eq!(
                program.frozen_constants[&format!("{}::arch", program.module_name)],
                FrozenValue::Str("riscv64".into())
            );
        }
    });
}

#[test]
fn wasm_rejects_unsupported_imports_before_reachability() {
    let temp = TempDir::new("aura-wasm-imports");
    let path = temp.path().join("main.au");
    for (name, import) in [
        ("wasm32-unknown-unknown", "from fs import exists"),
        ("wasm32-wasip1", "import process"),
    ] {
        let config = crate::BuildConfig::for_target(name, false).unwrap();
        crate::with_build_config(config, || {
            let source = format!("{import}\n\ndef main():\n    print(1)\n");
            let error = check_path_with_source(&path, &source).unwrap_err();
            assert_eq!(error.code, "AU3100");
            assert!(error.message.contains(name));
        });
    }
}

#[test]
fn semantic_diagnostics_recover_in_source_order_without_cascades() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/diagnostics/ten-independent.au");
    let source = fs::read_to_string(&path).unwrap();
    let errors = super::semantic_diagnostics(&path, &source, 50);
    assert_eq!(
        errors
            .iter()
            .map(|error| error.span.unwrap().line)
            .collect::<Vec<_>>(),
        [2, 5, 7, 8, 9, 12, 13, 14, 15, 16],
        "{errors:#?}"
    );
    assert_eq!(super::semantic_diagnostics(&path, &source, 3), errors[..3]);
    assert!(super::semantic_diagnostics(&path, &source, 0).is_empty());
    assert!(super::semantic_diagnostics(&path, "def main():\n    print(1)\n", 50).is_empty());
}

#[test]
fn semantic_diagnostics_visit_sibling_imports_once() {
    let temp = TempDir::new("aura-diagnostics");
    for name in ["left.au", "right.au"] {
        fs::write(
            temp.path().join(name),
            "pub def read() -> int64:\n    return absent\n",
        )
        .unwrap();
    }
    let source =
        "import right\nimport left\ndef main():\n    print(left.read())\n    print(failed)\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    let files = errors
        .iter()
        .map(|error| {
            Path::new(error.render_path.as_ref().unwrap())
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(files, ["left.au", "main.au", "right.au"], "{errors:#?}");
}

#[test]
fn semantic_diagnostics_skip_bad_signatures_and_recover_bad_imports() {
    let temp = TempDir::new("aura-signatures");
    let source = "import missing\nimport absent\ndef f(x: Bad):\n    pass\ndef g() -> Wrong:\n    pass\ndef main():\n    missing.run()\n    print(unbound)\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    assert_eq!(
        errors
            .iter()
            .map(|error| error.span.unwrap().line)
            .collect::<Vec<_>>(),
        [1, 2, 3, 5, 9],
        "{errors:#?}"
    );
}

#[test]
fn semantic_diagnostics_check_unimported_modules_with_the_entry_overlay() {
    let temp = TempDir::new("aura-unimported");
    let root = temp.path().join("src");
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    let entry = root.join("main.au");
    fs::write(&entry, "def main():\n    print(stale)\n").unwrap();
    fs::write(
        root.join("data").join("table.au"),
        "def table():\n    print(absent)\n",
    )
    .unwrap();
    fs::write(root.join("ignore.txt"), "not Aura").unwrap();
    let errors = super::semantic_diagnostics(&entry, "def main():\n    print(current)\n", 50);
    assert_eq!(errors.len(), 2, "{errors:#?}");
    assert!(errors[0].message.contains("absent"));
    assert!(errors[1].message.contains("current"));
    fs::write(temp.path().join("Aura.toml"), "invalid!").unwrap();
    assert_eq!(super::semantic_diagnostics(&entry, "", 50).len(), 1);
}

#[test]
fn semantic_diagnostics_handle_methods_views_and_destructuring() {
    let temp = TempDir::new("aura-methods");
    let source = "class Table:\n    count: int64\n    def read(self) -> int64:\n        view val = absent\n        print(val)\n        return missing\n    def other(self):\n        first, second = unknown\n        print(first)\n        print(second)\n        print(unbound)\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    assert_eq!(
        errors
            .iter()
            .map(|error| error.span.unwrap().line)
            .collect::<Vec<_>>(),
        [4, 6, 8, 11],
        "{errors:#?}"
    );
}

#[test]
fn semantic_diagnostics_preserve_the_first_error_from_check_fail_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/check-fail");
    let mut failures = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "au") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        let golden = fs::read_to_string(path.with_extension("diag")).unwrap();
        let heading = golden.lines().next().unwrap();
        let location = golden.lines().nth(1).unwrap();
        let errors = super::semantic_diagnostics(&path, &source, 50);
        // The single-error API reports the first error reached by the
        // checker. In these fixtures an independent error in a later
        // checking pass is earlier in the file. Pin each such location.
        let fixture = path.file_stem().unwrap().to_str().unwrap();
        let preceding: &[(&str, usize)] = match fixture {
            "spawn_detached_task_type" => &[("AU2018", 2), ("AU2001", 6)],
            "ambiguous_floor_division_trait_impls_are_rejected" => {
                &[("AU3002", 10), ("AU3002", 14)]
            }
            "generic_join_callable_contract_mismatch" => &[("AU3002", 3), ("AU3002", 4)],
            "trait_object_method_not_callable" => &[("AU3002", 66)],
            "bound_method_generic_owner" => &[("AU3002", 5)],
            "trait_delegation_view" => &[("AU3010", 9)],
            "json_derive_initializer" => &[("AU2999", 8)],
            "task_stored_target_default_resource" => &[("AU2019", 3)],
            "bound_method_view_result" => &[("AU3010", 5)],
            _ => &[],
        };
        // The only other independent errors are later uses in these
        // fixtures. Reject follow-on errors anywhere in the suite.
        let following: &[(&str, usize)] = match fixture {
            "borrowed_return_ambiguous_source" => &[("AU3002", 4)],
            "contract_ensures_on_view" => &[("AU3010", 6)],
            "union_narrow_view_overlap" => &[("AU2999", 6)],
            _ => &[],
        };
        if !errors
            .iter()
            .skip(preceding.len() + 1)
            .map(|error| (error.code.as_str(), error.span.unwrap().line))
            .eq(following.iter().copied())
            || !errors
                .iter()
                .take(preceding.len())
                .map(|error| (error.code.as_str(), error.span.unwrap().line))
                .eq(preceding.iter().copied())
            || errors.get(preceding.len()).is_none_or(|error| {
                let suffix = error
                    .span
                    .map_or_else(|| ".au".to_string(), |span| format!(".au:{span}"));
                !heading.starts_with(&format!("error[{}]:", error.code))
                    || !location.ends_with(&suffix)
            })
        {
            failures.push(format!(
                "{}: expected {heading} {location}, found {:?}",
                path.display(),
                errors
                    .iter()
                    .map(|error| (&error.code, error.span, &error.message))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn semantic_diagnostics_check_independent_operands() {
    let temp = TempDir::new("aura-operands");
    let source =
        "def main():\n    broken = first + second\n    value = broken + third\n    print(value)\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    assert_eq!(errors.len(), 3, "{errors:#?}");
    for (error, name) in errors.iter().zip(["first", "second", "third"]) {
        assert!(error.message.contains(name));
    }
}

#[test]
fn semantic_diagnostics_visit_contracts_and_body() {
    let temp = TempDir::new("aura-clauses");
    let source =
        "def f(n: int64) -> int64:\n    requires first\n    ensures second\n    return third\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    assert_eq!(
        errors
            .iter()
            .map(|error| error.span.unwrap().line)
            .collect::<Vec<_>>(),
        [2, 3, 4],
        "{errors:#?}"
    );
}

#[test]
fn source_diagnostics_keep_warnings_from_checked_modules() {
    let temp = TempDir::new("aura-mixed-diagnostics");
    let root = temp.path().join("src");
    fs::create_dir_all(&root).unwrap();
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(root.join("inventory.au"), "def read():\n    unused = 1\n").unwrap();
    let entry = root.join("main.au");
    let source = "def main():\n    print(absent)\n";
    let diagnostics = super::source_diagnostics(&entry, source, 50, false);
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["AU5001", "AU2001"]
    );
    let denied = super::source_diagnostics(&entry, source, 1, true);
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].code, "AU5001");
    assert_eq!(denied[0].severity, crate::diag::DiagnosticSeverity::Error);
}

#[test]
fn failed_local_does_not_hide_errors_in_other_functions() {
    let source =
        "def first():\n    broken =\n    print(broken)\n\ndef second():\n    print(broken)\n";
    let reports = super::source_diagnostics(Path::new("scopes.au"), source, 50, false);
    assert_eq!(
        reports
            .iter()
            .map(|error| error.span.unwrap().line)
            .collect::<Vec<_>>(),
        [2, 6],
        "{reports:?}"
    );
}

#[test]
fn semantic_diagnostics_suppress_dependent_errors() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/check-fail");
    for name in [
        "non_exhaustive_match",
        "alias_cycle_nested",
        "generator_borrowed_param",
        "json_derive_union_field",
        "json_derive_positional_payload",
        "json_codec_missing_schema",
        "decorator_generic_result",
        "decorator_reads_slot",
        "trait_impl_tuple_target",
    ] {
        let path = root.join(format!("{name}.au"));
        let source = fs::read_to_string(&path).unwrap();
        let errors = super::semantic_diagnostics(&path, &source, 50);
        assert_eq!(errors.len(), 1, "{name}: {errors:#?}");
    }
}

#[test]
fn semantic_diagnostics_rejected_manager_does_not_invent_a_missing_return() {
    let temp = TempDir::new("aura-with-flow");
    let source = "import fs\nimport io\n\ndef line_count(path: str) -> Result[int64, io.Error]:\n    with file = fs.open(path):\n        text = try file.read_all()\n        return Result.Ok(len(text))\n";
    let errors = super::semantic_diagnostics(&temp.path().join("main.au"), source, 50);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].code, "AU2017");
}

#[test]
fn diagnostic_package_read_failures_and_missing_exports_do_not_hide_other_errors() {
    let temp = TempDir::new("aura-report-files");
    let root = temp.path().join("src");
    let entry = root.join("main.au");
    fs::create_dir_all(&root).unwrap();
    let source =
        "from absent import item as alias\ndef main():\n    print(alias)\n    print((other))\n";
    assert_eq!(super::fix_source_root(&entry), None);
    let manifest = temp.path().join("Aura.toml");
    fs::write(
        &manifest,
        "[package]\nname = \"reports\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(&entry, source).unwrap();
    assert_eq!(
        super::fix_source_root(&entry),
        Some(aura_core::host_path::canonicalize(&root).unwrap())
    );
    fs::write(root.join("broken.au"), [0xff]).unwrap();
    let errors = super::source_diagnostics(&entry, source, 50, false);
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors[0]
        .render_path
        .as_ref()
        .unwrap()
        .ends_with("broken.au"));
    assert_eq!(errors[1].span.unwrap().line, 1);
    assert_eq!(errors[2].span.unwrap().line, 4);
    fs::write(manifest, "[package").unwrap();
    assert!(super::source_warnings(&entry, source).is_empty());
}

#[test]
fn a_match_on_a_mut_parameter_may_write_back_only_what_it_took_out() {
    let program = |arm: &str| {
        format!(
            "enum Shelf:\n    Numbers(items: list[int64])\n    Empty\n\
             \n\
             def push(target: mut Shelf, other: Shelf):\n    match {arm}\n\
             \n\
             def main():\n    print(\"ready\")\n"
        )
    };
    // The variant is built again from the list that came out of `target`.
    let own = program(
        "mut target:\n        case Shelf.Numbers(items):\n            items.append(1)\n        case Shelf.Empty:\n            pass",
    );
    crate::lower_source_to_mir(&own).expect("the parameter keeps its own list");
    // A list of a borrowed parameter would be held twice.
    let foreign = program(
        "other:\n        case Shelf.Numbers(items):\n            target = Shelf.Numbers(items=items)\n        case Shelf.Empty:\n            pass",
    );
    let error = crate::lower_source_to_mir(&foreign).expect_err("the list is borrowed");
    assert_eq!(error.code, "AU3002");
}
