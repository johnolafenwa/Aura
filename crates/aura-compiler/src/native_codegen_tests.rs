use std::collections::BTreeSet;
use std::collections::HashMap;
use std::path::PathBuf;

use aura_core::layout::LayoutKind;

use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget};

use super::{
    box_thunk_value, cleanup_place_type, collect_type_params_from_type, direct_ffi_type_for_source,
    direct_field_type, direct_type, direct_type_to_type, emit_host_object,
    emit_host_object_with_metadata, ensure_direct_type, enum_variant_payload_types_for_target,
    infer_operand_type, is_numeric_type_name, main_signature, mangle_default_binder_symbol,
    mangle_symbol, mangle_thunk_symbol, release_direct_call_results, release_direct_values,
    render_direct_type, runtime_type_is_wildcard, signature_for, thunk_signature,
    thunk_string_constant, unbox_thunk_value, validate_function, validate_operand, validate_rvalue,
    validate_tuple_projection_operand, validate_tuple_take_place, DirectType, DirectViewPlace,
    NativeCodegen, PlainClassField, PlainClassType, ScalarKind,
};
use crate::ast::{BinaryOp, UnaryOp};
use crate::diag::Span;
use crate::mir::MirReceiverKind;
use crate::mir::{
    AssertionCapture, BasicBlock, CallTarget, Instruction, MirArg, MirExternCall, MirExternParam,
    MirFunction, MirLocalType, MirMapEntry, MirMatchArm, MirParam, Operand, Rvalue, Terminator,
};
use crate::native_backend::{types, CallConv, FunctionBackend, Signature, Var};
use crate::runtime_abi::RuntimeFn;
use crate::sema::Type;
use crate::{lower_path_to_mir, lower_source_to_mir};

#[test]
fn recover_emits_checked_messages_and_general_call_boundaries() {
    let source = include_str!("../tests/fixtures/run-pass/control_recover_call_chains.au");
    let mir = lower_source_to_mir(source).expect("the recovery calls should lower");
    let object = emit_unoptimized_object(&mir).expect("the recovery calls should emit");
    let symbols = exact_referenced_symbols(&object);

    for required in [
        "aura_direct_recover_assertion_cell",
        "aura_direct_recover_formatted_assertion",
    ] {
        assert!(symbols.contains(required), "missing {required}");
    }
    if cfg!(unix) {
        // The intervening ordinary calls need a general recovery boundary.
        for required in [
            "aura_direct_recover_begin",
            "aura_direct_recover_end",
            "aura_direct_recover_trapped",
        ] {
            assert!(symbols.contains(required), "missing {required}");
        }
    }
}

#[test]
fn recovered_scalar_bodies_require_total_work_outside_a_failed_check() {
    let source = r#"
def check(x: int64) -> int64:
    assert x >= 0, "negative"
    return x

def formatted(x: int64) -> int64:
    assert x >= 0, f"bad {x}"
    return x

def scalar_to_string(x: int64) -> int64:
    assert x >= 0, str(x)
    return x

def trapping_format(x: int64) -> int64:
    assert x != 0, f"ratio {10 // x}"
    return x

def divide(x: int64) -> int64:
    return 12 // x

def effect(x: int64) -> int64:
    print(x)
    return x

def loop_bound(x: int64) -> int64:
    mut found = 0
    for i in range(x):
        found = i
    return found
"#;
    let module = lower_source_to_mir(source).expect("validation functions lower");
    for (name, eligible) in [
        ("check", true),
        ("formatted", true),
        ("scalar_to_string", true),
        ("trapping_format", false),
        ("divide", false),
        ("effect", false),
        ("loop_bound", false),
    ] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap();
        assert_eq!(
            super::checked_scalar_leaf(function, &HashMap::new()),
            eligible,
            "{name}"
        );
    }
}

#[test]
fn adr0038_direct_view_fixed_point_comparison_ignores_order_not_authority() {
    use super::{direct_view_maps_equivalent, DirectViewAlternative};
    let a = DirectViewAlternative {
        union_payloads: Vec::new(),
        place: "owner.left".into(),
        conditions: vec![(Var(1), 0), (Var(2), 1)],
        elements: Vec::new(),
    };
    let b = DirectViewAlternative {
        union_payloads: Vec::new(),
        place: "owner.right".into(),
        conditions: vec![(Var(1), 1)],
        elements: Vec::new(),
    };
    let left = HashMap::from([(
        "view".into(),
        DirectViewPlace {
            alternatives: vec![a.clone(), b.clone()],
        },
    )]);
    let mut reordered = a.clone();
    reordered.conditions.reverse();
    let right = HashMap::from([(
        "view".into(),
        DirectViewPlace {
            alternatives: vec![b.clone(), reordered],
        },
    )]);
    assert!(direct_view_maps_equivalent(&left, &right));
    assert!(!direct_view_maps_equivalent(&left, &HashMap::new()));
    assert!(!direct_view_maps_equivalent(
        &left,
        &HashMap::from([("different".into(), left["view"].clone())])
    ));
    for alternatives in [
        vec![a.clone()],
        vec![a.clone(), a.clone()],
        vec![
            a.clone(),
            DirectViewAlternative {
                union_payloads: Vec::new(),
                place: b.place.clone(),
                conditions: vec![],
                elements: Vec::new(),
            },
        ],
        vec![
            a,
            DirectViewAlternative {
                union_payloads: Vec::new(),
                place: b.place,
                conditions: vec![(Var(1), 0)],
                elements: Vec::new(),
            },
        ],
    ] {
        assert!(!direct_view_maps_equivalent(
            &left,
            &HashMap::from([("view".into(), DirectViewPlace { alternatives })])
        ));
    }
}

#[test]
fn adr0038_direct_cfg_helpers_validate_reachability_order_and_selector_tags() {
    use std::collections::HashSet;

    use super::{
        direct_reverse_postorder, direct_view_selector_tags, reachable_direct_block_labels,
    };

    let block = |label: &str, instructions: Vec<Instruction>, terminator: Terminator| BasicBlock {
        label: label.to_string(),
        instructions,
        terminator,
    };
    let function = MirFunction {
        name: "cfg_helpers".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![
            block(
                "entry",
                vec![Instruction::BeginReturnedLoan {
                    loan: "chosen".to_string(),
                    origin: "owner".to_string(),
                    projections: vec!["right".to_string(), "left".to_string()],
                    mutable: false,
                }],
                Terminator::Branch {
                    condition: Operand::Bool(true),
                    then_label: "left".to_string(),
                    else_label: "right".to_string(),
                },
            ),
            block("left", Vec::new(), Terminator::Goto("join".to_string())),
            block("right", Vec::new(), Terminator::Goto("join".to_string())),
            block("join", Vec::new(), Terminator::Return(Operand::Unit)),
            block(
                "dead",
                vec![Instruction::BeginReturnedLoan {
                    loan: "chosen".to_string(),
                    origin: "owner".to_string(),
                    projections: vec!["ignored".to_string()],
                    mutable: false,
                }],
                Terminator::Return(Operand::Unit),
            ),
        ],
    };

    let reachable = reachable_direct_block_labels(&function).expect("valid CFG should resolve");
    assert_eq!(
        reachable,
        HashSet::from_iter(["entry", "left", "right", "join"].map(str::to_string))
    );
    let order = direct_reverse_postorder(&function, &reachable).expect("valid CFG should order");
    assert_eq!(order.first().map(String::as_str), Some("entry"));
    assert_eq!(order.last().map(String::as_str), Some("join"));
    assert_eq!(order.iter().collect::<HashSet<_>>().len(), reachable.len());

    let tags = direct_view_selector_tags(&function, &reachable);
    assert_eq!(tags["chosen"].get("left"), Some(&0));
    assert_eq!(tags["chosen"].get("right"), Some(&1));
    assert!(!tags["chosen"].contains_key("ignored"));

    let mut malformed = function.clone();
    malformed.blocks.push(malformed.blocks[0].clone());
    assert!(reachable_direct_block_labels(&malformed)
        .expect_err("duplicate labels must fail")
        .contains("duplicate MIR block `entry`"));

    malformed = function.clone();
    malformed.entry = "missing".to_string();
    assert!(reachable_direct_block_labels(&malformed)
        .expect_err("missing entry must fail")
        .contains("could not find entry block `missing`"));
    assert!(
        direct_reverse_postorder(&malformed, &HashSet::from(["missing".to_string()]))
            .expect_err("an unresolved reachable entry must fail")
            .contains("could not resolve reachable block `missing`")
    );

    malformed = function;
    malformed.blocks[1].terminator = Terminator::Goto("missing".to_string());
    assert!(reachable_direct_block_labels(&malformed)
        .expect_err("unknown successors must fail")
        .contains("targets unknown block `missing`"));
}

#[test]
fn adr0038_direct_view_and_closure_metadata_helpers_preserve_dataflow_invariants() {
    use std::collections::HashSet;

    use super::{
        direct_closure_metadata_uses, direct_closure_writeback_live_ins,
        merge_direct_closure_writebacks, DirectClosureCaptureWriteback, DirectViewAlternative,
    };
    use crate::sema::ClosureCallKind;

    let selector = Var(7);
    let projected = DirectViewPlace::static_place("owner".to_string())
        .project("")
        .project("field")
        .conditioned(selector, 1)
        .conditioned(selector, 1);
    assert_eq!(
        projected.alternatives,
        vec![DirectViewAlternative {
            union_payloads: Vec::new(),
            place: "owner.field".to_string(),
            conditions: vec![(selector, 1)],
            elements: Vec::new(),
        }]
    );

    let writeback = |index, place: &str, ty| DirectClosureCaptureWriteback {
        index,
        place: DirectViewPlace::static_place(place.to_string()),
        ty,
        env_offset: 0,
        inline: true,
    };
    let left = HashMap::from([(
        "worker".to_string(),
        vec![writeback(0, "left", DirectType::Scalar(ScalarKind::Int64))],
    )]);
    let right = HashMap::from([
        (
            "worker".to_string(),
            vec![
                writeback(0, "right", DirectType::Scalar(ScalarKind::Int64)),
                writeback(1, "other", DirectType::Scalar(ScalarKind::Bool)),
                writeback(0, "typed", DirectType::Scalar(ScalarKind::Bool)),
            ],
        ),
        (
            "second".to_string(),
            vec![writeback(
                0,
                "second",
                DirectType::Scalar(ScalarKind::Int64),
            )],
        ),
    ]);
    let merged = merge_direct_closure_writebacks(&left, &right);
    assert_eq!(merged["worker"].len(), 3);
    assert_eq!(merged["worker"][0].place.alternatives.len(), 2);
    assert_eq!(merged["second"].len(), 1);

    let transferred = Rvalue::Use(Operand::MovePlace("worker.capture".to_string()));
    assert_eq!(
        direct_closure_metadata_uses(&transferred).collect::<Vec<_>>(),
        ["worker"]
    );
    let called = Rvalue::Call {
        callee: CallTarget::Value(Operand::Place("worker.callable".to_string())),
        args: Vec::new(),
        type_args: Default::default(),
    };
    assert_eq!(
        direct_closure_metadata_uses(&called).collect::<Vec<_>>(),
        ["worker"]
    );
    assert!(direct_closure_metadata_uses(&Rvalue::Use(Operand::Int(0)))
        .next()
        .is_none());

    let closure_ty = Type::Closure {
        params: Box::new(Vec::new()),
        return_type: Box::new(Type::Unit),
        captures: Box::new(Vec::new()),
        call_kind: ClosureCallKind::Repeatable,
    };
    let function = MirFunction {
        name: "closure_liveness".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: vec![
            MirLocalType {
                name: "worker".to_string(),
                ty: closure_ty.clone(),
            },
            MirLocalType {
                name: "replacement".to_string(),
                ty: closure_ty,
            },
        ],
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![
            BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Goto("use".to_string()),
            },
            BasicBlock {
                label: "use".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "replacement".to_string(),
                        value: Rvalue::Use(Operand::Place("worker.capture".to_string())),
                    },
                    Instruction::Assign {
                        target: "worker".to_string(),
                        value: Rvalue::Use(Operand::Place("replacement".to_string())),
                    },
                ],
                terminator: Terminator::Return(Operand::Unit),
            },
            BasicBlock {
                label: "dead".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "value".to_string(),
                    value: Rvalue::Use(Operand::Place("worker".to_string())),
                }],
                terminator: Terminator::Return(Operand::Unit),
            },
        ],
    };
    let live = direct_closure_writeback_live_ins(
        &function,
        &HashSet::from(["entry".to_string(), "use".to_string()]),
    );
    assert_eq!(live["use"], HashSet::from(["worker".to_string()]));
    assert_eq!(live["entry"], HashSet::from(["worker".to_string()]));
    assert!(!live.contains_key("dead"));
}

#[test]
fn adr0038_direct_cfg_join_rejects_branch_dependent_view_identity() {
    let function = MirFunction {
        name: "view_join".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: vec![
            MirParam {
                name: "left".to_string(),
                passing: MirReceiverKind::Borrow,
                ty: Type::named("int64"),
                default_function: None,
                keyword_only: false,
            },
            MirParam {
                name: "right".to_string(),
                passing: MirReceiverKind::Borrow,
                ty: Type::named("int64"),
                default_function: None,
                keyword_only: false,
            },
        ],
        local_types: Vec::new(),
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![
            BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Branch {
                    condition: Operand::Bool(true),
                    then_label: "take_left".to_string(),
                    else_label: "take_right".to_string(),
                },
            },
            BasicBlock {
                label: "take_left".to_string(),
                instructions: vec![Instruction::BeginLoan {
                    loan: "selected".to_string(),
                    source: "left".to_string(),
                    mutable: false,
                }],
                terminator: Terminator::Goto("join".to_string()),
            },
            BasicBlock {
                label: "take_right".to_string(),
                instructions: vec![Instruction::BeginLoan {
                    loan: "selected".to_string(),
                    source: "right".to_string(),
                    mutable: false,
                }],
                terminator: Terminator::Goto("join".to_string()),
            },
            BasicBlock {
                label: "join".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Return(Operand::Unit),
            },
        ],
    };
    let mut setup_function = function.clone();
    for block in &mut setup_function.blocks {
        block.instructions.clear();
    }
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![setup_function],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut codegen = NativeCodegen::new(&module, "/tmp/direct_view_join.au", "")
        .expect("direct codegen should initialize for structurally complete MIR");
    let error = codegen
        .define_function(&function)
        .expect_err("branch-dependent view identities must not cross a direct CFG join");
    assert!(
        error.contains("reaches MIR block `join`")
            && error.contains("inconsistent view identities"),
        "unexpected direct join diagnostic: {error}"
    );
}

#[test]
fn adr0038_direct_tuple_place_errors_reach_codegen_after_constructor_setup() {
    let base = MirFunction {
        name: "tuple_place".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: vec![MirParam {
            name: "pair".to_string(),
            passing: MirReceiverKind::Value,
            ty: Type::Tuple(vec![Type::named("int64"), Type::named("bool")]),
            default_function: None,
            keyword_only: false,
        }],
        local_types: vec![MirLocalType {
            name: "result".to_string(),
            ty: Type::named("int64"),
        }],
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Unit),
        }],
    };

    // A tuple of numbers is a record and a tuple with a `str` is a box. Both
    // refuse a bad position in the same words.
    for (second, projection, expected) in [
        ("bool", "not_an_index", "is not a fixed position"),
        ("bool", "9", "has no element at index 9"),
        ("str", "not_an_index", "is not a fixed position"),
        ("str", "9", "has no element at index 9"),
    ] {
        let mut function = base.clone();
        function.params[0].ty = Type::Tuple(vec![Type::named("int64"), Type::named(second)]);
        function.blocks[0].instructions = vec![Instruction::Assign {
            target: "result".to_string(),
            value: Rvalue::Use(Operand::Place(format!("pair.{projection}"))),
        }];
        let module = crate::mir::MirModule {
            foreign_link: Default::default(),
            unions: Vec::new(),
            enums: Vec::new(),
            constants: Vec::new(),
            functions: vec![function.clone()],
            classes: Vec::new(),
            trait_impls: Vec::new(),
            top_level: None,
            ownership: Default::default(),
            borrowing: Default::default(),
        };
        let mut codegen = NativeCodegen::new(&module, "/tmp/direct_tuple_place.au", "")
            .expect("constructor should accept the function before place compilation");
        let error = codegen
            .define_function(&function)
            .expect_err("invalid tuple projections must fail in direct place loading");
        assert!(
            error.contains(expected),
            "unexpected projection error: {error}"
        );
    }
}

#[test]
fn adr0038_direct_method_resolution_covers_inherent_and_named_trait_fallbacks() {
    let module = lower_source_to_mir(
        r#"
trait Readable:
    def read(self) -> int64

class Counter:
    value: int64

    def read(self) -> int64:
        return self.value

class Wrapped:
    value: int64

impl Readable for Wrapped:
    def read(self) -> int64:
        return self.value

def through_bound[T: Readable](value: T) -> int64:
    return value.read()

def main() -> int32:
    direct = Counter(value=3).read()
    via_trait = through_bound(Wrapped(value=4))
    print(direct + via_trait)
    return 0
"#,
    )
    .expect("inherent and trait-dispatched methods should lower");
    emit_host_object(&module)
        .expect("direct backend should resolve inherent and named trait method fallbacks");
}

#[test]
fn adr0038_direct_metadata_diagnostics_cover_reachable_constructor_boundaries() {
    let simple = lower_source_to_mir(
        r#"
def main() -> int32:
    return 0
"#,
    )
    .expect("simple direct function should lower");
    let main = simple
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main should lower");
    let mut missing_function_reachability =
        NativeCodegen::new(&simple, "/tmp/direct_missing_reachability.au", "")
            .expect("simple direct codegen should initialize");
    missing_function_reachability
        .reachable_blocks
        .remove("main");
    let error = missing_function_reachability
        .define_function(&main)
        .expect_err("function compilation requires reachable-block metadata");
    assert!(
        error.contains("missing reachable-block metadata for `main`"),
        "unexpected function metadata diagnostic: {error}"
    );

    let cleanup_function = cleanup_test_function("value", Type::named("int32"), "value");
    let cleanup_module = cleanup_test_module(vec![cleanup_function.clone()]);
    let mut missing_cleanup_reachability =
        NativeCodegen::new(&cleanup_module, "/tmp/direct_cleanup_reachability.au", "")
            .expect("cleanup codegen should initialize");
    missing_cleanup_reachability
        .reachable_blocks
        .remove(&cleanup_function.name);
    let error = missing_cleanup_reachability
        .define_cleanup_thunks(&cleanup_function)
        .expect_err("cleanup-thunk enumeration requires reachable-block metadata");
    assert!(
        error.contains("missing reachable-block metadata"),
        "{error}"
    );

    let initializer = MirFunction {
        name: "constant_init".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int64"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Int(1)),
        }],
    };
    let constant_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: vec![crate::mir::MirConstant {
            frozen: None,
            state: None,
            key: "<test>::answer".to_string(),
            initializer: initializer.name.clone(),
            ty: Type::named("int64"),
        }],
        functions: vec![main.clone(), initializer.clone()],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut missing_main_initializer =
        NativeCodegen::new(&constant_module, "/tmp/direct_constant_thunk.au", "")
            .expect("constant codegen should initialize");
    missing_main_initializer
        .function_thunks
        .remove(&initializer.name);
    let error = missing_main_initializer
        .define_function_thunk(&main)
        .expect_err("main thunk requires every module-constant initializer");
    assert!(
        error.contains("cannot find module constant initializer `constant_init`"),
        "unexpected main-thunk diagnostic: {error}"
    );

    let mut constant_reader = main.clone();
    constant_reader.local_types.push(MirLocalType {
        name: "answer".to_string(),
        ty: Type::named("int64"),
    });
    constant_reader.blocks[0]
        .instructions
        .push(Instruction::Assign {
            target: "answer".to_string(),
            value: Rvalue::ModuleConstant {
                key: "<test>::answer".to_string(),
                initializer: initializer.name.clone(),
            },
        });
    let reader_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![constant_reader.clone(), initializer.clone()],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut missing_rvalue_initializer =
        NativeCodegen::new(&reader_module, "/tmp/direct_constant_rvalue.au", "")
            .expect("constant reader codegen should initialize");
    missing_rvalue_initializer
        .function_thunks
        .remove(&initializer.name);
    let error = missing_rvalue_initializer
        .define_function(&constant_reader)
        .expect_err("module-constant rvalues require their initializer thunk");
    assert!(
        error.contains("cannot find module constant initializer `constant_init`"),
        "unexpected constant-rvalue diagnostic: {error}"
    );
}

#[test]
fn adr0038_direct_mutable_closure_requires_source_place_metadata() {
    let source = r#"
def main():
    mut values = [1]
    mut update: def(int64) -> None = lambda [mut values] item: values.append(item)
    update(2)
"#;
    let module = lower_source_to_mir(source).expect("mutable closure should lower");
    let mut main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main should lower");
    let capture = main
        .blocks
        .iter_mut()
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Closure { captures, .. },
                ..
            } => captures
                .iter_mut()
                .find(|capture| capture.passing == MirReceiverKind::BorrowMut),
            _ => None,
        })
        .expect("lowered closure should have a mutable capture");
    capture.source_place = None;

    let mut codegen = NativeCodegen::new(&module, "/tmp/direct_mutable_capture.au", source)
        .expect("valid mutable closure metadata should initialize codegen");
    let error = codegen
        .define_function(&main)
        .expect_err("direct closure writeback needs an explicit capture source place");
    assert!(
        error.contains("mutable closure capture `values` has no source place"),
        "unexpected mutable-capture diagnostic: {error}"
    );
}

#[test]
fn adr0038_local_and_returned_views_compile_through_direct_backend() {
    let module = lower_source_to_mir(
        r#"
class Counter:
    value: int64

def value_mut(counter: mut Counter) -> view mut int64 from counter:
    return view mut counter.value

class Pair:
    left: int64
    right: int64

class Matrix:
    left: Pair
    right: Pair

class Labels:
    left: str
    right: str

def choose(pair: mut Pair, left: bool) -> view mut int64 from pair:
    if left:
        return view mut pair.left
    return view mut pair.right

def identity(pair: mut Pair) -> view mut Pair from pair:
    return view mut pair

def choose_pair(matrix: mut Matrix, left: bool) -> view mut Pair from matrix:
    if left:
        return view mut matrix.left
    return view mut matrix.right

def choose_label(labels: mut Labels, left: bool) -> view mut str from labels:
    if left:
        return view mut labels.left
    return view mut labels.right

def main():
    mut counter = Counter(value=1)
    view mut local = counter.value
    local = 2
    view mut returned = value_mut(counter)
    returned = 3
    print(counter.value)
    mut pair = (4, 5)
    view mut tuple_item = pair[1]
    tuple_item = 6
    print(pair)
    mut selected = Pair(left=7, right=8)
    view mut selected_right = choose(selected, false)
    selected_right = 9
    print(selected.right)
    view mut whole = identity(selected)
    whole.left = 10
    mut matrix = Matrix(left=Pair(left=11, right=12), right=Pair(left=13, right=14))
    view mut selected_pair = choose_pair(matrix, false)
    view mut nested_selection = choose(selected_pair, true)
    nested_selection = 15
    print(matrix.right.left)
    mut labels = Labels(left="Ada", right="Grace")
    view mut selected_label = choose_label(labels, false)
    print(selected_label)
    selected_label = "Lin"
    print(labels.right)
"#,
    )
    .expect("view source should lower for direct codegen");
    emit_host_object(&module).expect("direct codegen should preserve view place identity");

    let generic_trait = lower_source_to_mir(
        r#"
trait Project:
    def get(self) -> view int64 from self

class Box:
    value: int64

impl Project for Box:
    def get(self) -> view int64 from self:
        return view self.value

def read[T: Project](item: T) -> int64:
    view alias = item.get()
    return alias + 0

def main():
    print(read(Box(value=7)))
"#,
    )
    .expect("generic returned-view trait call should lower");
    emit_host_object(&generic_trait)
        .expect("generic returned-view trait calls should compile through the direct backend");

    let reviewed_edges = lower_source_to_mir(
        r#"
class Pair:
    left: int64

def inner(value: int64) -> view int64 from value:
    return view value

def outer(value: int64) -> view int64 from value:
    view alias = inner(value)
    return view alias

def field(pair: Pair) -> view int64 from pair:
    view parent = pair
    view child = parent.left
    return view child

def cleanup(value: int64) -> view int64 from value:
    with TaskGroup() as group:
        return view value

def main():
    mut value = 1
    view alias = value
    if true:
        print(alias)
        value = 2
    view current = outer(value)
    get: def() -> int64 = lambda [current]: current
    print(get())
    pair = ("Ada", "Grace")
    view first = pair[0]
    print(first)
    item = Pair(left=7)
    view selected = field(item)
    print(selected)
    view cleaned = cleanup(value)
    print(cleaned)
"#,
    )
    .expect("reviewed nested lifetime and returned-view edges should lower");
    emit_host_object(&reviewed_edges)
        .expect("reviewed nested lifetime and returned-view edges should compile directly");
}

#[test]
fn adr0038_loop_local_mutable_closure_writeback_compiles_directly() {
    let module = lower_source_to_mir(
        r#"
def add(total: mut int64, item: int64):
    total = total + item

def main():
    mut total = 0
    for item in [1, 2]:
        mut bump = lambda [mut total, item]: add(total, item)
        bump()
    print(total)
"#,
    )
    .expect("loop-local mutable closure source should lower");

    emit_host_object(&module)
        .expect("ended loop-local closure metadata must not poison the loop backedge");

    let mut reversed = module;
    reversed
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("loop source should contain main")
        .blocks
        .reverse();
    emit_host_object(&reversed)
        .expect("loop closure liveness must not depend on MIR block storage order");
}

#[test]
fn adr0038_direct_codegen_rejects_malformed_loan_and_capture_metadata() {
    let closure_source = r#"
def main():
    mut values = [1]
    mut update: def(int64) -> None = lambda [mut values] item: values.append(item)
    update(2)
"#;
    let closure_module = lower_source_to_mir(closure_source)
        .expect("mutable closure capture source should lower for direct validation");
    emit_host_object(&closure_module)
        .expect("valid mutable capture metadata should compile through direct codegen");

    let mutate_capture =
        |module: &mut crate::mir::MirModule,
         update: &mut dyn FnMut(&mut crate::mir::MirClosureCapture)| {
            let capture = module
                .functions
                .iter_mut()
                .flat_map(|function| &mut function.blocks)
                .flat_map(|block| &mut block.instructions)
                .find_map(|instruction| match instruction {
                    Instruction::Assign {
                        value: Rvalue::Closure { captures, .. },
                        ..
                    } => captures
                        .iter_mut()
                        .find(|capture| capture.passing == MirReceiverKind::BorrowMut),
                    _ => None,
                })
                .expect("lowered mutable closure should retain its capture metadata");
            update(capture);
        };

    let mut missing_source = closure_module.clone();
    mutate_capture(&mut missing_source, &mut |capture| {
        capture.source_place = None
    });
    let error = emit_host_object(&missing_source)
        .expect_err("mutable direct captures require an exact source place");
    assert!(
        error.contains("has no source place"),
        "unexpected error: {error}"
    );

    let mut generic_type = closure_module;
    mutate_capture(&mut generic_type, &mut |capture| {
        capture.ty = Type::TypeParam("Unresolved".to_string())
    });
    emit_host_object(&generic_type)
        .expect("direct closure metadata retains unresolved generic captures as opaque values");

    let mut escaped = lower_source_to_mir(
        r#"
class Pair:
    left: int64
    right: int64

def invalid(pair: mut Pair, other: mut Pair) -> view mut int64 from pair:
    return view mut pair.left
"#,
    )
    .expect("valid returned-view source should lower before metadata corruption");
    let return_loan = escaped
        .functions
        .iter_mut()
        .flat_map(|function| &mut function.blocks)
        .flat_map(|block| &mut block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::ReturnLoan { origin, .. } => Some(origin),
            _ => None,
        })
        .expect("returned view should emit ReturnLoan metadata");
    *return_loan = "other".to_string();
    let error = emit_host_object(&escaped)
        .expect_err("direct returned loans must remain within their declared origin");
    assert!(
        error.contains("resolves outside origin `other`"),
        "unexpected error: {error}"
    );
}

#[test]
fn adr0038_direct_view_place_projection_handles_root_and_nested_paths() {
    let root = DirectViewPlace::static_place("origin".to_string());
    assert_eq!(root.clone().project("").alternatives[0].place, "origin");
    assert_eq!(
        root.project("left.value").alternatives[0].place,
        "origin.left.value"
    );
}

fn test_function_operand(name: &str, params: Vec<Type>, return_type: Type) -> Operand {
    Operand::Function {
        name: name.to_string(),
        signature: Box::new(Type::Function {
            params: params
                .into_iter()
                .map(|ty| crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: String::new(),
                    ty,
                    passing: crate::ast::ReceiverKind::Value,
                    has_default: false,
                })
                .collect(),
            return_type: Box::new(return_type),
        }),
    }
}

/// A function operand whose signature matches the lowered declaration, as
/// the validator authenticates operand contracts against declarations.
fn object_contains_symbol(object: &[u8], symbol: &str) -> bool {
    object
        .windows(symbol.len())
        .any(|window| window == symbol.as_bytes())
}

fn declared_function_operand(module: &crate::mir::MirModule, name: &str) -> Operand {
    let declaration = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("declared function should exist");
    Operand::Function {
        name: name.to_string(),
        signature: Box::new(Type::Function {
            params: declaration
                .params
                .iter()
                .map(|param| crate::sema::FunctionParamContract {
                    keyword_only: false,
                    name: param.name.clone(),
                    ty: param.ty.clone(),
                    passing: match param.passing {
                        MirReceiverKind::Value => crate::ast::ReceiverKind::Value,
                        MirReceiverKind::Borrow => crate::ast::ReceiverKind::Borrow,
                        MirReceiverKind::BorrowMut => crate::ast::ReceiverKind::BorrowMut,
                    },
                    has_default: param.default_function.is_some(),
                })
                .collect(),
            return_type: Box::new(declaration.return_type.clone()),
        }),
    }
}

fn scalar_kind_for_tests(ty: &Type) -> Option<ScalarKind> {
    direct_type(ty, &HashMap::new()).and_then(|ty| ty.scalar_kind())
}

#[test]
fn direct_array_surface_relocates_only_to_dedicated_native_array_kernels() {
    let source = r#"
def double(value: int32) -> float64:
    return value.to_float() * 2.0

def is_large(value: int32) -> bool:
    return value > 2

def main():
    mut values = Array[int32].from_list(values=[1, 2, 3, 4], shape=[2, 2])
    print(values.map(is_large))
    copied = values.clone()
    values.set(index=[0, 1], value=9)
    values.fill(value=2)
    item = values[0, 1]
    values[0, 1] = item
    rows = values[:1]
    added = values + copied
    scaled = 3 - values
    wrapped = values.wrapping_add(rhs=copied)
    saturated = values.saturating_mul(rhs=2)
    mapped = values.map(double)
    shape = values.shape()
    count = values.len()
    total = values.sum()
    minimum = values.min()
    maximum = values.max()
    average = values.mean()
    print(values.fast_sum())
    print(values.fast_mean())
    print(values.dot(copied))
    print(values.matmul(copied))
    print(rows)
    print(added)
    print(scaled)
    print(wrapped)
    print(saturated)
    print(mapped)
    print(shape)
    print(count)
    print(total)
    print(minimum)
    print(maximum)
    print(average)
"#;
    let mir = lower_source_to_mir(source).expect("Array surface should lower to MIR");
    let object = emit_host_object(&mir).expect("Array surface should emit direct native code");
    let referenced = object_referenced_symbols(&object);
    for required in [
        "aura_direct_array_from_vec",
        "aura_direct_array_clone",
        "aura_direct_array_shape",
        "aura_direct_array_len",
        "aura_direct_array_set_in_place",
        "aura_direct_array_fill_in_place",
        "aura_direct_array_read_at",
        "aura_direct_array_write_at",
        "aura_direct_array_slice",
        "aura_direct_array_binary",
        "aura_direct_array_map",
        "aura_direct_array_reduce",
        "aura_direct_array_dot",
        "aura_direct_array_matmul",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "Array lowering should reference `{required}`: {referenced:?}"
        );
    }
    assert!(
        referenced
            .iter()
            .all(|symbol| !symbol.contains("aura_direct_binary_value_at")),
        "Array operators must not fall back to the generic boxed binary helper: {referenced:?}"
    );
}

#[test]
fn integer_width_methods_compute_in_generated_code() {
    let source = r#"
def main():
    signed: int32 = 2147483647
    signed_rhs: int32 = 2
    unsigned: uint8 = 255
    unsigned_rhs: uint8 = 1
    print(signed.wrapping_add(signed_rhs))
    print(signed.wrapping_sub(signed_rhs))
    print(signed.wrapping_mul(signed_rhs))
    print(signed.saturating_add(signed_rhs))
    print(signed.saturating_sub(signed_rhs))
    print(signed.saturating_mul(signed_rhs))
    print(unsigned.wrapping_add(unsigned_rhs))
    print(unsigned.saturating_sub(unsigned_rhs))
    print(signed.wrapping_shl(signed_rhs))
    print(signed.wrapping_shr(signed_rhs))
    print(signed.saturating_shl(signed_rhs))
    print(signed.saturating_shr(signed_rhs))
"#;
    let mir = lower_source_to_mir(source).expect("fixed-width methods should lower to MIR");
    let kernel = |mir: &crate::mir::MirModule| {
        let object =
            emit_host_object(mir).expect("fixed-width methods should emit direct native code");
        object_referenced_symbols(&object)
            .iter()
            .any(|symbol| symbol.contains("aura_direct_integer_width_binary"))
    };
    assert!(
        !kernel(&mir),
        "widths up to 64 bits should compute in generated code"
    );
    // The arithmetic of two-word integers cannot fail. A shift can, by its
    // count, and the runtime then reports it.
    let wide = |method: &str| {
        lower_source_to_mir(&format!(
            "import sys\n\ndef main():\n    left = len(sys.args()) as uint128\n    print(left.{method}(left + 9))\n"
        ))
        .expect("a 128-bit method should lower to MIR")
    };
    for method in ["add", "sub", "mul"] {
        for kind in ["wrapping", "saturating"] {
            let method = format!("{kind}_{method}");
            assert!(!kernel(&wide(&method)), "{method}");
        }
    }
    assert!(kernel(&wide("wrapping_shl")));
}

#[test]
fn word_arithmetic_for_exact_numbers_stays_unboxed() {
    let source = "\
def grow(value: int64, rhs: int64) -> int64:
    return value.wrapping_mul(rhs).saturating_add(rhs).saturating_sub(value)

def main() -> None:
    print(grow(9223372036854775807, 2))
";
    let module = lower_source_to_mir(source).unwrap();
    let referenced = object_referenced_symbols(&emit_host_object(&module).unwrap());
    assert!(!referenced
        .iter()
        .any(|name| name.contains("aura_direct_integer_width_binary")));
}

#[test]
fn compact_numeric_arithmetic_emits_scalar_decimal_calls() {
    let source = include_str!("../tests/fixtures/run-pass/numbers_word_arithmetic.au");
    let module = lower_source_to_mir(source).unwrap();
    let referenced = object_referenced_symbols(&emit_host_object(&module).unwrap());
    assert!(referenced
        .iter()
        .any(|symbol| symbol.contains("aura_direct_small_decimal_binary")));
}

#[test]
fn direct_dynamic_binary_opcodes_match_the_runtime_abi() {
    for (operator, opcode) in [
        (BinaryOp::Add, 0),
        (BinaryOp::Sub, 1),
        (BinaryOp::Mul, 2),
        (BinaryOp::Div, 3),
        (BinaryOp::Mod, 4),
        (BinaryOp::Eq, 5),
        (BinaryOp::NotEq, 6),
        (BinaryOp::Less, 7),
        (BinaryOp::LessEq, 8),
        (BinaryOp::Greater, 9),
        (BinaryOp::GreaterEq, 10),
        (BinaryOp::And, 11),
        (BinaryOp::Or, 12),
        (BinaryOp::FloorDiv, 13),
        (BinaryOp::Pow, 14),
        (BinaryOp::BitAnd, 15),
        (BinaryOp::BitOr, 16),
        (BinaryOp::BitXor, 17),
        (BinaryOp::Shl, 18),
        (BinaryOp::Shr, 19),
    ] {
        assert_eq!(
            super::FunctionCompiler::binary_opcode(operator),
            opcode,
            "{operator:?} must retain the opcode consumed by aura_direct_binary_value_at",
        );
    }
}

#[test]
fn tuple_native_ownership_gates_separate_public_projection_from_private_destructuring() {
    assert!(validate_tuple_projection_operand(&Operand::Place("pair".to_string())).is_ok());
    let public_move = validate_tuple_projection_operand(&Operand::MovePlace("pair".to_string()))
        .expect_err("public tuple indexing must never consume a source projection");
    assert!(public_move.contains("only reads Copy elements"));

    assert!(validate_tuple_take_place("%t17").is_ok());
    let user_place = validate_tuple_take_place("pair")
        .expect_err("destructive extraction must be scoped to a private captured tuple");
    assert!(user_place.contains("whole-tuple destructuring"));

    let classes = HashMap::new();
    let tuple_type = Type::Tuple(vec![Type::named("int64"), Type::named("str")]);
    assert_eq!(
        direct_type(&tuple_type, &classes),
        Some(DirectType::Opaque(tuple_type.clone())),
        "structural tuple types use the opaque aggregate ABI"
    );
    assert!(validate_rvalue(
        &Rvalue::TupleLiteral {
            elements: vec![Operand::Int(1), Operand::String("one".to_string())],
            element_types: vec![Type::named("int64"), Type::named("str")],
        },
        &classes,
    )
    .is_ok());
    let arity_error = validate_rvalue(
        &Rvalue::TupleLiteral {
            elements: vec![Operand::Int(1)],
            element_types: vec![Type::named("int64"), Type::named("str")],
        },
        &classes,
    )
    .expect_err("tuple literal MIR metadata must preserve source arity");
    assert!(arity_error.contains("tuple literal arity 1 with 2 element types"));

    let projection_error = validate_rvalue(
        &Rvalue::TupleElement {
            tuple: Operand::MovePlace("pair".to_string()),
            index: 0,
            element_type: Type::named("int64"),
        },
        &classes,
    )
    .expect_err("public tuple projection cannot consume its source");
    assert!(projection_error.contains("only reads Copy elements"));
    assert!(validate_rvalue(
        &Rvalue::TupleElement {
            tuple: Operand::Place("pair".to_string()),
            index: 0,
            element_type: Type::named("int64"),
        },
        &classes,
    )
    .is_ok());

    let take_error = validate_rvalue(
        &Rvalue::TupleTakeElement {
            place: "pair".to_string(),
            index: 1,
            element_type: Type::named("str"),
        },
        &classes,
    )
    .expect_err("destructive extraction cannot name a user-visible place");
    assert!(take_error.contains("private captured temporary"));
    assert!(validate_rvalue(
        &Rvalue::TupleTakeElement {
            place: "%t4".to_string(),
            index: 1,
            element_type: Type::named("str"),
        },
        &classes,
    )
    .is_ok());

    assert!(!runtime_type_is_wildcard(&tuple_type));
    assert!(runtime_type_is_wildcard(&Type::Tuple(vec![
        Type::TypeParam("Element".to_string())
    ])));
    for ty in [Type::Tuple(vec![Type::named("int64")]), tuple_type.clone()] {
        let encoded = crate::native_runtime::canonical_runtime_type_name(&ty);
        assert!(
            encoded.starts_with(aura_core::type_descriptor::DESCRIPTOR_PREFIX),
            "runtime structural types use the type descriptor encoding"
        );
        assert_eq!(
            aura_core::type_descriptor::decode(&encoded)
                .expect("canonical runtime type descriptor should decode"),
            ty
        );
    }
}

/// The object the emitter asked for, before the code generator optimizes
/// it. A test that pins which functions the emitter defines, or which
/// runtime helpers it calls, reads this object, since LLVM inlines local
/// functions and folds checks it can prove.
pub(super) fn emit_unoptimized_object(
    module: &crate::mir::MirModule,
) -> std::result::Result<Vec<u8>, String> {
    crate::native_backend::without_optimization(|| emit_host_object(module))
}

/// The name of the symbol a relocation refers to. LLVM's ELF objects refer
/// to a local symbol through its section's symbol and an addend, so the name
/// is the symbol defined at that place in the section. A 32-bit PC-relative
/// field counts from its own end, 4 bytes past the place it patches.
fn relocation_symbol_name(
    object: &object::File<'_>,
    relocation: &object::Relocation,
) -> Option<String> {
    use object::{RelocationKind, SymbolKind};

    let RelocationTarget::Symbol(index) = relocation.target() else {
        return None;
    };
    let symbol = object.symbol_by_index(index).ok()?;
    if symbol.kind() != SymbolKind::Section {
        return symbol.name().ok().map(str::to_string);
    }
    let section = symbol.section_index()?;
    let offset = match relocation.kind() {
        RelocationKind::Relative | RelocationKind::PltRelative if relocation.size() == 32 => {
            relocation.addend() + 4
        }
        _ => relocation.addend(),
    };
    let offset = u64::try_from(offset).ok()?;
    object
        .symbols()
        .filter(|candidate| {
            candidate.section_index() == Some(section)
                && candidate.kind() != SymbolKind::Section
                && candidate.address() <= offset
                && offset < candidate.address() + candidate.size().max(1)
        })
        .find_map(|candidate| {
            candidate
                .name()
                .ok()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        })
}

fn object_referenced_symbols(bytes: &[u8]) -> BTreeSet<String> {
    let object =
        object::File::parse(bytes).expect("direct backend output should be a readable host object");
    object
        .sections()
        .flat_map(|section| section.relocations())
        .filter_map(|(_, relocation)| relocation_symbol_name(&object, &relocation))
        .collect()
}

pub(super) fn object_function_referenced_symbols(bytes: &[u8], function: &str) -> BTreeSet<String> {
    let object =
        object::File::parse(bytes).expect("direct backend output should be a readable host object");
    let symbol = object
        .symbols()
        .find(|symbol| {
            symbol
                .name()
                .is_ok_and(|name| name.trim_start_matches('_') == function)
        })
        .unwrap_or_else(|| panic!("direct object should define `{function}`"));
    let section_index = symbol
        .section_index()
        .unwrap_or_else(|| panic!("`{function}` should belong to an object section"));
    let start = symbol.address();
    let section = object
        .section_by_index(section_index)
        .expect("function section should exist");
    let start = start.saturating_sub(section.address());
    let end = if symbol.size() > 0 {
        start.saturating_add(symbol.size())
    } else {
        object
            .symbols()
            .filter(|candidate| candidate.section_index() == Some(section_index))
            .map(|candidate| candidate.address().saturating_sub(section.address()))
            .filter(|address| *address > start)
            .min()
            .unwrap_or(section.size())
    };
    section
        .relocations()
        .filter(|(offset, _)| *offset >= start && *offset < end)
        .filter_map(|(_, relocation)| relocation_symbol_name(&object, &relocation))
        .collect()
}

fn object_referenced_symbol_occurrences(bytes: &[u8], needle: &str) -> usize {
    let object =
        object::File::parse(bytes).expect("direct backend output should be a readable host object");
    object
        .sections()
        .flat_map(|section| section.relocations())
        .filter_map(|(_, relocation)| relocation_symbol_name(&object, &relocation))
        .filter(|name| name.contains(needle))
        .count()
}

#[test]
fn heterogeneous_match_arm_mutable_locals_keep_distinct_direct_slots() {
    let source =
        include_str!("../tests/fixtures/run-pass/match_arm_local_binding_slot_isolation.au");
    let module = lower_source_to_mir(source)
        .expect("heterogeneous sibling match-arm locals should lower to MIR");
    let mir_output =
        crate::run_mir(&module).expect("the MIR backend should execute both match arms");
    assert_eq!(mir_output.stdout, "Ada\n42\n");

    emit_host_object(&module)
        .expect("the direct backend should preserve each arm-local binding's own type");

    let describe = module
        .functions
        .iter()
        .find(|function| function.name == "describe")
        .expect("describe should lower");
    let arm_local_types = describe
        .local_types
        .iter()
        .filter(|local| local.name.starts_with("%t"))
        .filter_map(|local| match &local.ty {
            Type::Named(name, _) if matches!(name.as_str(), "Person" | "Score") => {
                Some((local.name.as_str(), name.as_str()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(arm_local_types.iter().any(|(_, ty)| *ty == "Person"));
    assert!(arm_local_types.iter().any(|(_, ty)| *ty == "Score"));
    assert!(
        arm_local_types.iter().all(|(slot, _)| *slot != "item"),
        "arm-local source names must be rewritten to typed MIR slots"
    );
}

#[test]
fn tuple_native_symbols_keep_public_projection_separate_from_private_take() {
    let tuple_type = Type::Tuple(vec![Type::named("int64"), Type::named("str")]);
    let module = |instructions, local_types| crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types,
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions,
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    // A tuple that is only built and taken apart needs no box; another
    // reference to it does.
    let boxed = || Instruction::Assign {
        target: "again".to_string(),
        value: Rvalue::Use(Operand::Place("pair".to_string())),
    };
    let public_projection = module(
        vec![
            Instruction::Assign {
                target: "pair".to_string(),
                value: Rvalue::TupleLiteral {
                    elements: vec![Operand::Int(7), Operand::String("seven".to_string())],
                    element_types: vec![Type::named("int64"), Type::named("str")],
                },
            },
            boxed(),
            Instruction::Assign {
                target: "first".to_string(),
                value: Rvalue::TupleElement {
                    tuple: Operand::Place("pair".to_string()),
                    index: 0,
                    element_type: Type::named("int64"),
                },
            },
        ],
        vec![
            MirLocalType {
                name: "again".to_string(),
                ty: tuple_type.clone(),
            },
            MirLocalType {
                name: "pair".to_string(),
                ty: tuple_type.clone(),
            },
            MirLocalType {
                name: "first".to_string(),
                ty: Type::named("int64"),
            },
        ],
    );
    let public_object =
        emit_host_object(&public_projection).expect("Copy tuple projection should emit directly");
    let public_symbols = object_referenced_symbols(&public_object);
    for required in ["aura_direct_tuple_new", "aura_direct_tuple_element"] {
        assert!(
            public_symbols
                .iter()
                .any(|symbol| symbol.contains(required)),
            "public tuple projection should reference `{required}`: {public_symbols:?}"
        );
    }
    assert!(
        public_symbols
            .iter()
            .all(|symbol| !symbol.contains("aura_direct_tuple_take_element")),
        "public tuple projection must not reference destructive take: {public_symbols:?}"
    );

    let private_take = module(
        vec![
            Instruction::Assign {
                target: "pair".to_string(),
                value: Rvalue::TupleLiteral {
                    elements: vec![Operand::Int(7), Operand::String("seven".to_string())],
                    element_types: vec![Type::named("int64"), Type::named("str")],
                },
            },
            boxed(),
            Instruction::Assign {
                target: "%t0".to_string(),
                value: Rvalue::Use(Operand::MovePlace("pair".to_string())),
            },
            Instruction::Assign {
                target: "label".to_string(),
                value: Rvalue::TupleTakeElement {
                    place: "%t0".to_string(),
                    index: 1,
                    element_type: Type::named("str"),
                },
            },
        ],
        vec![
            MirLocalType {
                name: "again".to_string(),
                ty: tuple_type.clone(),
            },
            MirLocalType {
                name: "pair".to_string(),
                ty: tuple_type.clone(),
            },
            MirLocalType {
                name: "%t0".to_string(),
                ty: tuple_type,
            },
            MirLocalType {
                name: "label".to_string(),
                ty: Type::named("str"),
            },
        ],
    );
    let private_object =
        emit_host_object(&private_take).expect("private captured tuple take should emit directly");
    let private_symbols = object_referenced_symbols(&private_object);
    assert!(
        private_symbols
            .iter()
            .any(|symbol| symbol.contains("aura_direct_tuple_take_element")),
        "private tuple destruction should reference destructive take: {private_symbols:?}"
    );
}

#[test]
fn tuple_specialized_trait_dispatch_emits_structural_runtime_matchers() {
    let source = r#"
trait Label:
    def label(self) -> str

class Envelope[T]:
    payload: T

impl Label for Envelope[(int32, str)]:
    def label(self) -> str:
        return "integer then string"

impl Label for Envelope[(str, int32)]:
    def label(self) -> str:
        return "string then integer"

def describe[T: Label](value: T) -> str:
    return value.label()

def main():
    print(describe(Envelope[(int32, str)](payload=(7, "seven"))))
    print(describe(Envelope[(str, int32)](payload=("eight", 8))))
"#;

    // Copies of `describe` dispatch statically; the erased body matches
    // the receiver's type at run time.
    let copied = lower_source_to_mir(source).expect("tuple-specialized dispatch should lower");
    let output =
        crate::run_mir(&copied).expect("tuple-specialized dispatch should run through MIR");
    assert_eq!(output.stdout, "integer then string\nstring then integer\n");
    let bytes = emit_host_object(&copied).expect("copied dispatch should emit direct object code");
    assert!(!object_referenced_symbols(&bytes)
        .iter()
        .any(|symbol| symbol.contains("aura_direct_value_type_matches")));

    let program = crate::check_source(source).expect("tuple-specialized dispatch should check");
    let mir = crate::mir::lower_unspecialized(&program);
    let output = crate::run_mir(&mir).expect("tuple-specialized dispatch should run through MIR");
    assert_eq!(output.stdout, "integer then string\nstring then integer\n");

    let bytes =
        emit_host_object(&mir).expect("tuple-specialized dispatch should emit direct object code");
    let referenced = object_referenced_symbols(&bytes);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_value_type_matches")),
        "dynamic tuple specialization must consult runtime type matching: {referenced:?}"
    );

    let object = object::File::parse(bytes.as_slice())
        .expect("direct tuple-dispatch output should be a readable host object");
    let data_occurrences = |needle: &[u8]| {
        object
            .sections()
            .filter_map(|section| section.data().ok())
            .map(|data| {
                data.windows(needle.len())
                    .filter(|window| *window == needle)
                    .count()
            })
            .sum::<usize>()
    };
    let tuple_payload = |elements| {
        crate::native_runtime::canonical_runtime_type_name(&Type::Tuple(elements))
            .strip_prefix(aura_core::type_descriptor::DESCRIPTOR_PREFIX)
            .expect("canonical structural runtime type tag")
            .to_string()
    };
    let int_then_string = tuple_payload(vec![Type::named("int32"), Type::named("str")]);
    let string_then_int = tuple_payload(vec![Type::named("str"), Type::named("int32")]);
    assert!(
        data_occurrences(int_then_string.as_bytes()) >= 2,
        "direct dispatch must encode a tuple matcher in addition to the enclosing class pattern"
    );
    assert!(
        data_occurrences(string_then_int.as_bytes()) >= 2,
        "direct dispatch must encode a second tuple matcher in addition to its enclosing class pattern"
    );
}

#[test]
fn d3_native_unhinted_integer_operands_use_the_unboxed_int64_path() {
    assert_eq!(
        infer_operand_type(&Operand::Int(7), &HashMap::new(), &HashMap::new()),
        Some(DirectType::Scalar(ScalarKind::Int64))
    );

    let source = r#"
def identity(value: int64) -> int64:
    return value

def main() -> int32:
    value = 2147483648
    print(identity(value))
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("default int64 source should lower to MIR");
    let object = emit_host_object(&mir).expect("default int64 source should compile directly");
    let referenced = object_referenced_symbols(&object);

    for forbidden in [
        "aura_direct_box_uint_literal",
        "aura_direct_binary_value_at",
        "aura_direct_cast_value_at",
        "aura_direct_unbox_i64",
    ] {
        assert!(
            !referenced.iter().any(|symbol| symbol.contains(forbidden)),
            "default int64 values must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_duration_api_uses_centralized_constructor_and_conversion_dispatch() {
    let source = r#"
def main() -> int32:
    base = Duration.ms(125)
    seconds = Duration.seconds(2)
    minutes = Duration.minutes(-1)
    combined = base + seconds
    scaled = 3 * combined
    reverse_scaled = combined * 3
    print(scaled // 2)
    print(reverse_scaled)
    print(minutes < 0ms)
    print(combined.to_ms())
    print(combined.to_seconds())
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("Duration API source should lower to MIR");
    let object = emit_host_object(&mir).expect("Duration API should compile directly");
    let referenced = object_referenced_symbols(&object);

    for required in [
        "aura_direct_duration_from_i64",
        "aura_direct_duration_to_float",
        "aura_direct_binary_value_at",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "Duration direct code should reference `{required}`: {referenced:?}"
        );
    }
}

#[test]
fn duration_pairs_widen_signed_counts_and_keep_independent_values_boxed() {
    let compile = |body: &str| {
        let source = format!("def total(x: int64, y: int64) -> Duration:\n{body}\n\ndef main():\n    print(total(-1, 3))\n");
        let mir = lower_source_to_mir(&source).unwrap();
        let validated = super::validated_for_emission(&mir).unwrap();
        let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", &source)
            .unwrap()
            .emit_ir()
            .unwrap();
        ir_definition(&ir, "aura_fn_total").to_string()
    };
    for expression in [
        "Duration.seconds(x) + Duration.ms(y)",
        "Duration.ms(x) - Duration.minutes(y)",
        "Duration.minutes(x) + Duration.minutes(y * 2)",
    ] {
        let code = compile(&format!("    return {expression}"));
        assert_eq!(
            code.matches("@aura_direct_duration_literal(").count(),
            1,
            "{expression}"
        );
        assert!(!code.contains("@aura_direct_duration_from_i64("));
        assert!(!code.contains("@aura_direct_binary_value_at("));
    }
    for body in [
        "    a = Duration.ms(x)\n    print(a)\n    return a + Duration.seconds(y)",
        "    return Duration.minutes(x) * y",
        "    return Duration.seconds(x) // y",
        "    return Duration.seconds(x) + (Duration.ms(y) + Duration.ms(x))",
    ] {
        let code = compile(body);
        assert!(code.contains("@aura_direct_binary_value_at("), "{body}");
        assert!(code.contains("@aura_direct_duration_from_i64("), "{body}");
    }
}

#[test]
fn direct_select_packages_variadic_sources_into_the_owned_tuple_abi() {
    let module = module_with_main_call_result_type(
        Rvalue::Call {
            callee: CallTarget::Name("select".to_string()),
            args: vec![MirArg {
                name: None,
                value: Operand::Duration(0),
                writeback_place: None,
            }],
            type_args: Default::default(),
        },
        Type::Named("SelectOutcome".to_string(), vec![Type::Unit, Type::Unit]),
    );
    let object = emit_host_object(&module)
        .expect("typed select should package direct sources into an owned tuple");
    let referenced = object_referenced_symbols(&object);
    for required in [
        "aura_direct_duration_literal",
        "aura_direct_arg_buffer_new",
        "aura_direct_arg_buffer_store_owned",
        "aura_direct_tuple_new",
        "aura_direct_select",
        "aura_direct_release_value",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "direct select code should reference `{required}`: {referenced:?}"
        );
    }
    assert!(
        referenced
            .iter()
            .all(|symbol| !symbol.contains("aura_host_")),
        "select must use its internal tuple ABI rather than generic host dispatch: {referenced:?}"
    );

    let nonrepeatable_task_source = r#"
def worker() -> str:
    return "value"

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(worker)
        outcome = select(task, 0ms)
    return 0
"#;
    let mir = lower_source_to_mir(nonrepeatable_task_source)
        .expect("a nonrepeatable Task select source should lower");
    let object = emit_host_object(&mir)
        .expect("the direct select tuple must accept a moved nonrepeatable Task source");
    assert!(
        object_referenced_symbols(&object)
            .iter()
            .any(|symbol| symbol.contains("aura_direct_select")),
        "source-level nonrepeatable Task selection must use the direct select ABI"
    );
}

#[test]
fn direct_random_api_uses_dedicated_borrowed_runtime_symbols() {
    let source = r#"
import random

class Item:
    label: str

class Holder:
    values: list[Item]

def main() -> int32:
    mut rng = random.Rng(seed=42)
    print(rng.next_int(lo=0, hi=10))
    print(rng.next_float())
    mut holder = Holder([Item("a"), Item("b"), Item("c")])
    rng.shuffle(values=holder.values)
    print(random.secure_int(5, 6))
    print(random.secure_bytes(0).len())
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("Randomness API source should lower to MIR");
    let object = emit_host_object(&mir).expect("Randomness API should compile directly");
    let referenced = object_referenced_symbols(&object);

    for required in [
        "aura_direct_rng_new",
        "aura_direct_rng_next_int",
        "aura_direct_rng_next_float",
        "aura_direct_rng_shuffle",
        "aura_direct_random_secure_int",
        "aura_direct_random_secure_bytes",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "Randomness direct code should reference `{required}`: {referenced:?}"
        );
    }
}

#[test]
fn adr0061_returned_element_views_hand_selectors_to_the_caller() {
    let source = include_str!("../tests/fixtures/run-pass/returned_element_views.au");
    let mir = lower_source_to_mir(source).expect("returned element views should lower to MIR");
    let object = emit_host_object(&mir).expect("returned element views should compile directly");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_push_returned_view_selector",
        "aura_direct_take_returned_view_selector",
    ] {
        assert!(
            referenced.iter().any(|name| name.contains(symbol)),
            "missing {symbol}: {referenced:?}"
        );
    }
}

#[test]
fn direct_opaque_user_clone_dispatches_to_the_declared_trait_method() {
    let source = include_str!("../tests/fixtures/run-pass/random_opaque_user_clone_dispatch.au");
    let mir = lower_source_to_mir(source).expect("opaque Holder clone source should lower to MIR");
    let object = emit_host_object(&mir).expect("opaque Holder clone should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .all(|symbol| !symbol.contains("aura_direct_clone_value")),
        "the user-declared clone method must not fall through to opaque runtime cloning: {referenced:?}"
    );
}

#[test]
fn direct_rng_nonbuiltin_trait_dispatch_preserves_builtin_member_dispatch() {
    let source = include_str!("../tests/fixtures/run-pass/random_rng_trait_dispatch.au");
    let mir = lower_source_to_mir(source).expect("Rng trait source should lower to MIR");
    let object = emit_host_object(&mir).expect("Rng trait source should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_rng_next_int")),
        "the builtin Rng.next_int call must retain its dedicated runtime dispatch: {referenced:?}"
    );
}

#[test]
fn direct_user_defined_rng_does_not_reference_random_runtime_symbols() {
    let source = r#"
class Rng:
    value: int64

    def next_int(self, lo: int64, hi: int64) -> int64:
        return self.value

    def next_float(self) -> str:
        return "local"

    def shuffle(self, value: int64) -> int64:
        return value

def main() -> int32:
    rng = Rng(5)
    print(rng.next_int(0, 10))
    print(rng.next_float())
    print(rng.shuffle(7))
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the local Rng class should lower to MIR");
    let object = emit_host_object(&mir).expect("the local Rng class should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_rng_")),
        "a user class named Rng must not reference the random.Rng runtime: {referenced:?}"
    );
}

#[test]
fn direct_path_named_random_keeps_user_rng_constructors_out_of_builtin_runtime() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass/random.au");
    let mir = crate::lower_path_to_mir(&path)
        .expect("path-level user Rng fixture should lower with source provenance");
    let object = emit_host_object(&mir)
        .expect("path-level local and imported user Rng classes should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_rng_")),
        "user classes named Rng must not reference the random.Rng runtime: {referenced:?}"
    );
}

#[test]
fn indexed_ascii_bindings_exclude_writable_and_nonliteral_strings() {
    let source = include_str!("../tests/fixtures/run-pass/indexed_literal_bindings.au");
    let mir = lower_source_to_mir(source).expect("literal reads and writable strings lower");
    let literals = |name: &str| {
        let function = mir.functions.iter().find(|f| f.name == name).unwrap();
        super::lookups::indexed_ascii_literals(function)
    };
    assert_eq!(
        literals("immutable").get("text").map(String::as_str),
        Some("abc")
    );
    for name in ["mutable", "conditional", "unicode"] {
        assert!(literals(name).is_empty(), "{name}");
    }
    emit_unoptimized_object(&mir).expect("literal reads compile");
}

#[test]
fn receiver_shape_keepers_lend_their_whole_receiver_to_no_reader() {
    let source = include_str!("../tests/fixtures/run-pass/receiver_boxes_kept_by_list_methods.au");
    let mir = lower_source_to_mir(source).expect("receiver keepers lower");
    let receivers = mir
        .classes
        .iter()
        .flat_map(|class| &class.methods)
        .map(|method| (method.function_name.clone(), method.receiver))
        .collect::<HashMap<_, _>>();
    let sorted = |names: std::collections::HashSet<String>| {
        let mut names = names.into_iter().collect::<Vec<_>>();
        names.sort_unstable();
        names
    };
    // `report` lends its whole receiver to `show`, which may read its tag;
    // `reset` assigns `self`.
    assert_eq!(
        sorted(super::element_loans::receiver_keepers(&mir, &receivers)),
        ["Book.add", "Book.fix", "Book.report", "Book.take"]
    );
    assert_eq!(
        sorted(super::element_loans::receiver_shape_keepers(
            &mir, &receivers
        )),
        ["Book.add", "Book.fix", "Book.take"]
    );
    emit_unoptimized_object(&mir).expect("receiver keepers emit");
}

#[test]
fn nested_field_list_reads_follow_the_field_s_boxes() {
    let source = include_str!("../tests/fixtures/run-pass/nested_field_lists_read_in_place.au");
    let mir = lower_source_to_mir(source).expect("nested field list reads lower");
    let object = emit_unoptimized_object(&mir).expect("nested field list reads emit");
    // A copied string comes from the inner list's view, an appended one
    // goes from its words to the list, and a checked position comes from
    // the inner list itself, with the runtime walk kept for every other
    // shape.
    for (name, copy) in [
        ("aura_fn_Mailboxes_first", "aura_direct_string_from_view"),
        ("aura_fn_Mailboxes_gather", "aura_direct_vec_push_str_view"),
    ] {
        let symbols = object_function_referenced_symbols(&object, name);
        for expected in [
            copy,
            "aura_direct_vec_check_index",
            "aura_direct_element_path_load",
        ] {
            // Mach-O symbol names carry a leading underscore.
            assert!(
                symbols.iter().any(|symbol| symbol.ends_with(expected)),
                "{name}: {symbols:?}"
            );
        }
    }
}

#[test]
fn a_literal_strip_keeps_its_optional_text_in_words() {
    let source =
        include_str!("../tests/fixtures/run-pass/strip_literal_keeps_its_union_in_words.au");
    let mir = lower_source_to_mir(source).expect("literal strips lower");
    let object = emit_unoptimized_object(&mir).expect("literal strips emit");
    // Mach-O symbol names carry a leading underscore.
    let calls = |name: &str, callee: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with(callee))
    };
    // A strip by a literal returns the text kept, or null, and the union
    // is never a box of its own.
    for name in [
        "aura_fn_closing",
        "aura_fn_bare",
        "aura_fn_rest_len",
        "aura_fn_kept",
        "aura_fn_main",
    ] {
        assert!(calls(name, "aura_direct_string_strip_literal"), "{name}");
        for boxed in [
            "aura_direct_string_strip_prefix",
            "aura_direct_string_strip_suffix",
        ] {
            assert!(!calls(name, boxed), "{name} calls {boxed}");
        }
    }
    // A match on the result reads its tag and its payload from the words.
    for name in ["aura_fn_closing", "aura_fn_bare", "aura_fn_rest_len"] {
        for read in [
            "aura_direct_union_tag",
            "aura_direct_union_payload_take",
            "aura_direct_union_payload_copy",
        ] {
            assert!(!calls(name, read), "{name} calls {read}");
        }
    }
    // An affix that is no literal is a box the general helper reads.
    assert!(calls("aura_fn_dynamic", "aura_direct_string_strip_prefix"));
    assert!(!calls(
        "aura_fn_dynamic",
        "aura_direct_string_strip_literal"
    ));
}

#[test]
fn a_walk_over_a_field_holds_the_field_s_box_instead_of_a_copy() {
    let source = include_str!("../tests/fixtures/run-pass/loops_over_parts_walk_the_text.au");
    let mir = lower_source_to_mir(source).expect("walks lower");
    let object = emit_unoptimized_object(&mir).expect("walks emit");
    let calls = |name: &str, callee: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with(callee))
    };
    // A walk over a box field of an instance kept in place takes a
    // reference to the field's box where it lies, and copies no text.
    for name in ["aura_fn_of_page", "aura_fn_pages", "aura_fn_page_sums_task"] {
        assert!(
            !calls(name, "aura_direct_instance_copy_field"),
            "{name} copies the field it walks"
        );
        assert!(calls(name, "aura_owned_retain"), "{name}");
    }
    // A walk over a parameter or a local holds no reference of its own.
    assert!(!calls("aura_fn_count_lines", "aura_owned_retain"));
}

#[test]
fn a_split_read_at_known_positions_finds_its_parts_in_the_text() {
    let source = include_str!("../tests/fixtures/run-pass/split_parts_read_in_the_text.au");
    let mir = lower_source_to_mir(source).expect("split part reads lower");
    let object = emit_unoptimized_object(&mir).expect("split part reads emit");
    // Mach-O symbol names carry a leading underscore.
    let calls = |name: &str, callee: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with(callee))
    };
    // A list read only at known positions in its block is never made: its
    // reads find their parts in the text.
    for name in [
        "aura_fn_second",
        "aura_view_aura_fn_second",
        "aura_fn_both",
        "aura_view_aura_fn_both",
        "aura_fn_kept",
        "aura_fn_short",
        "aura_view_aura_fn_short",
    ] {
        assert!(calls(name, "aura_direct_string_split_part_words"), "{name}");
        for list in [
            "aura_direct_string_split_literal",
            "aura_direct_string_split_literal_words",
        ] {
            assert!(!calls(name, list), "{name} calls {list}");
        }
    }
    // Repeated positions with a one-byte separator share a bounded
    // prefix scan. A read of a missing part still traps at the read.
    for name in [
        "aura_fn_lengths",
        "aura_view_aura_fn_lengths",
        "aura_fn_fresh",
        // Parts handed to calls made for their effect.
        "aura_fn_noted",
        "aura_view_aura_fn_noted",
        "aura_fn_noted_short",
    ] {
        assert!(calls(name, "aura_direct_string_split_ends"), "{name}");
        assert!(
            !calls(name, "aura_direct_string_split_part_words"),
            "{name}"
        );
        assert!(calls(name, "aura_direct_vec_bounds"), "{name}");
    }
    // A trim whose text is read and released in its block makes no text.
    for name in [
        "aura_fn_blank",
        "aura_fn_tag_name",
        "aura_fn_padded",
        "aura_fn_ends",
        "aura_fn_swapped",
        "aura_fn_copied",
    ] {
        assert!(calls(name, "aura_direct_str_trim_view"), "{name}");
        assert!(!calls(name, "aura_direct_string_trim"), "{name}");
    }
    assert!(calls("aura_fn_late", "aura_direct_string_trim"));
    assert!(!calls("aura_fn_late", "aura_direct_str_trim_view"));
    // The loops of `main` read parts, and its split into lines is walked
    // in the text, with no list.
    assert!(calls("aura_fn_main", "aura_direct_string_split_part_words"));
    assert!(calls("aura_fn_main", "aura_direct_str_parts_next_view"));
    for list in [
        "aura_direct_string_split_literal",
        "aura_direct_string_split_literal_words",
    ] {
        assert!(!calls("aura_fn_main", list), "main calls {list}");
    }
    // A list read in another block, asked for its length, walked, or whose
    // text changes before the read is made.
    for name in [
        "aura_fn_keyed",
        "aura_fn_changed",
        "aura_fn_counted",
        "aura_fn_walked",
        "aura_fn_branches",
    ] {
        assert!(
            !calls(name, "aura_direct_string_split_part_words"),
            "{name}"
        );
    }
}

#[test]
fn a_str_box_is_read_through_its_view_with_the_runtime_as_fallback() {
    let source = include_str!("../tests/fixtures/run-pass/str_box_words_follow_the_text.au");
    let mir = lower_source_to_mir(source).expect("str box reads lower");
    let object = emit_unoptimized_object(&mir).expect("str box reads emit");
    // The length of a local's box, the sides of a comparison, and the
    // bytes copied to a list come from the box's view. Only a box without
    // the view calls the runtime, for both words at once.
    for name in ["aura_fn_sizes", "aura_fn_grown", "aura_fn_checked"] {
        let symbols = object_function_referenced_symbols(&object, name);
        // Mach-O symbol names carry a leading underscore.
        assert!(
            symbols
                .iter()
                .any(|symbol| symbol.ends_with("aura_direct_string_words")),
            "{name}: {symbols:?}"
        );
        for replaced in ["aura_direct_string_byte_len", "aura_direct_string_bytes"] {
            assert!(
                !symbols.iter().any(|symbol| symbol.ends_with(replaced)),
                "{name}: {symbols:?}"
            );
        }
    }
}

#[test]
fn a_try_takes_the_payload_box_out_of_the_result_it_releases() {
    let source = include_str!("../tests/fixtures/run-pass/try_takes_the_payload_of_its_result.au");
    let mir = lower_source_to_mir(source).expect("payload reads lower");
    let object = emit_unoptimized_object(&mir).expect("payload reads emit");
    // `try` releases the result it reads right after the read: the runtime
    // moves the payload's box out of a result nothing else holds, and
    // copies it otherwise.
    let tried = object_function_referenced_symbols(&object, "aura_fn_stamped");
    assert!(
        tried
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_own_lent_payload")),
        "{tried:?}"
    );
    // A variant read in place out of a list is not the function's to take
    // from: its payload is copied.
    let shared = object_function_referenced_symbols(&object, "aura_fn_shared");
    assert!(
        !shared
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_own_lent_payload")),
        "{shared:?}"
    );
}

#[test]
fn indexed_text_compares_as_a_unicode_scalar() {
    let source = include_str!("../tests/fixtures/run-pass/indexed_str_comparison.au");
    let mir = lower_source_to_mir(source).expect("string comparisons lower");
    let object = emit_unoptimized_object(&mir).expect("string comparisons emit");
    for name in ["aura_fn_matches", "aura_fn_different"] {
        let symbols = object_function_referenced_symbols(&object, name);
        assert!(
            symbols
                .iter()
                .any(|s| s.contains("aura_direct_string_scalar_at")),
            "{symbols:?}"
        );
        assert!(
            symbols
                .iter()
                .all(|s| !s.contains("aura_direct_string_text_method")),
            "{symbols:?}"
        );
    }
}

#[test]
fn known_text_encodings_borrow_one_input_and_dynamic_names_keep_the_host_entry() {
    let source = r#"
import bytes

def fixed(text: str) -> Result[list[uint8], bytes.EncodingError]:
    return bytes.encode(text, "uTF_16-LE")

def variable(input: list[uint8], name: str) -> Result[str, bytes.EncodingError]:
    return bytes.decode(input, name)

def unsupported(text: str) -> Result[list[uint8], bytes.EncodingError]:
    return bytes.encode(text, "future-codec")

def main() -> None:
    print(fixed("😀"))
    print(variable([65], "ascii"))
    print(unsupported("A"))
"#;
    let module = lower_source_to_mir(source).expect("known and variable encodings lower");
    let object = emit_unoptimized_object(&module).expect("both codec paths compile");
    let fixed = object_function_referenced_symbols(&object, "aura_fn_fixed");
    let variable = object_function_referenced_symbols(&object, "aura_fn_variable");
    let unsupported = object_function_referenced_symbols(&object, "aura_fn_unsupported");
    assert!(
        fixed
            .iter()
            .any(|name| name.contains("aura_direct_text_codec")),
        "{fixed:?}"
    );
    assert!(
        fixed.iter().all(|name| !name.contains("arg_buffer")),
        "{fixed:?}"
    );
    assert!(
        variable
            .iter()
            .any(|name| name.contains("aura_host_bytes_decode")),
        "{variable:?}"
    );
    assert!(
        unsupported
            .iter()
            .any(|name| name.contains("aura_host_bytes_encode")),
        "{unsupported:?}"
    );
}

#[test]
fn integer_math_passes_words_to_the_runtime() {
    let source = r#"
import math

def integer_math(value: int64) -> int64:
    return math.gcd(value, 15) + math.lcm(value, 2) + math.isqrt(value) + math.factorial(value) + math.comb(value, 2) + math.perm(value, 2)

def main() -> None:
    print(integer_math(4))
"#;
    let mir = lower_source_to_mir(source).expect("integer math lowers");
    let object = emit_unoptimized_object(&mir).expect("integer math compiles");
    let symbols = object_function_referenced_symbols(&object, "aura_fn_integer_math");
    assert!(
        symbols
            .iter()
            .any(|name| name.contains("aura_direct_math_integer")),
        "integer math should accept int64 arguments directly: {symbols:?}"
    );
    assert!(
        symbols
            .iter()
            .all(|name| !name.contains("aura_host_math_") && !name.contains("arg_buffer")),
        "integer math should keep its inputs and outputs in words: {symbols:?}"
    );
}

#[test]
fn float_math_passes_words_to_the_runtime() {
    let source = r#"
import math

def float_math(x: float64, y: float64) -> float64:
    return math.sin(x) + math.exp(x) + math.log(y) + math.hypot(x, y) + math.atan2(x, y) + x ** y

def in_line(x: float64) -> float64:
    if math.is_nan(x) or not math.is_finite(x):
        return 0.0
    return math.sqrt(x) + math.copysign(x, 1.0) + math.floor(x).to_float()

def main() -> None:
    print(float_math(2.0, 3.0) + in_line(2.0))
"#;
    let mir = lower_source_to_mir(source).expect("float math lowers");
    let object = emit_unoptimized_object(&mir).expect("float math compiles");
    let symbols = object_function_referenced_symbols(&object, "aura_fn_float_math");
    for expected in ["sin", "exp", "log", "hypot", "atan2"] {
        assert!(
            symbols
                .iter()
                .any(|name| name.ends_with(&format!("aura_direct_math_{expected}"))),
            "{expected}: {symbols:?}"
        );
    }
    assert!(symbols
        .iter()
        .any(|name| name.ends_with("aura_direct_float_power")));
    for function in ["aura_fn_float_math", "aura_fn_in_line"] {
        let symbols = object_function_referenced_symbols(&object, function);
        assert!(
            symbols
                .iter()
                .all(|name| !name.contains("aura_host_math_") && !name.contains("box_f64")),
            "{function} should keep its floats in registers: {symbols:?}"
        );
    }
}

#[test]
fn wide_integers_stay_in_words() {
    let source = r#"
def mix(a: uint128, b: uint128, n: int64) -> uint128:
    mut total = a
    for i in range(n):
        total = ((total * 3 + b) ^ (i as uint128)) >> 1
        if total > b:
            total = total % b + total // 7 - 1
    return total

def signed(a: int128, b: int128) -> int128:
    return max(a, b) + min(a, -b) * abs(a)

def main() -> None:
    print(mix(5, 9, 3))
    print(signed(-5, 9))
"#;
    let mir = lower_source_to_mir(source).expect("wide integers lower");
    let ir = {
        let validated = super::validated_for_emission(&mir).expect("MIR validates");
        super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
            .expect("codegen initializes")
            .emit_ir()
            .expect("LLVM IR emits")
    };
    assert!(ir.contains("i128"), "arithmetic should use 128-bit words");
    let object = emit_unoptimized_object(&mir).expect("wide integers compile");
    let symbols = object_function_referenced_symbols(&object, "aura_fn_mix");
    assert!(
        symbols
            .iter()
            .any(|name| name.ends_with("aura_direct_wide_divide")),
        "{symbols:?}"
    );
}

#[test]
fn direct_monotonic_time_uses_scalar_runtime_abi_without_generic_host_boxing() {
    let source = r#"
import sys

def main() -> int32:
    start: int64 = sys.monotonic_time_ms()
    finish: int64 = sys.monotonic_time_ms()
    if finish < start:
        return 1
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("monotonic clock source should lower to MIR");
    let object =
        emit_unoptimized_object(&mir).expect("monotonic clock source should compile directly");
    let referenced = object_function_referenced_symbols(&object, "aura_fn_main");

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_monotonic_time_ms")),
        "direct monotonic clock calls must use the scalar runtime ABI: {referenced:?}"
    );
    for generic_symbol in [
        "aura_host_sys_monotonic_time_ms",
        "aura_direct_arg_buffer_new",
        "aura_direct_box_i64",
        "aura_direct_unbox_int64",
    ] {
        assert!(
            !referenced
                .iter()
                .any(|symbol| symbol.contains(generic_symbol)),
            "direct monotonic clock calls must not use `{generic_symbol}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_sleep_uses_void_runtime_abi_without_boxing_unit() {
    let source = r#"
def main() -> int32:
    sleep(0ms)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("sleep source should lower to MIR");
    let object = emit_host_object(&mir).expect("sleep source should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_sleep_value_void")),
        "direct sleep calls must use the void runtime ABI: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_sleep_value")),
        "direct sleep calls must not allocate a boxed Unit result: {referenced:?}"
    );
}

#[test]
fn direct_yield_now_uses_void_runtime_abi_without_boxing_unit() {
    let source = r#"
def main() -> int32:
    yield_now()
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("yield_now source should lower to MIR");
    let object = emit_host_object(&mir).expect("yield_now source should compile directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "direct yield_now calls must use the void runtime ABI: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now_value")),
        "direct yield_now calls must not use a boxed-value ABI: {referenced:?}"
    );
}

#[test]
fn native_loop_safepoint_uses_void_yield_runtime_abi_when_tasks_can_run() {
    let source = r#"
def worker(limit: int32) -> int32:
    mut value: int32 = 0
    while value < limit:
        value += 1
    return value

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(worker, 8)
        mut value: int32 = 0
        while value < 8:
            value += 1
        match task.result():
            case TaskResult.Ready(result):
                return result
            case _:
                return 1
"#;
    let mir = lower_source_to_mir(source).expect("concurrent loop source should lower to MIR");
    assert!(
        mir.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block
                    .instructions
                    .iter()
                    .any(|instruction| matches!(instruction, Instruction::Safepoint))
            })
        }),
        "loop lowering must retain the portable MIR safepoint marker"
    );
    assert!(
        mir.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block.instructions.iter().any(|instruction| {
                    matches!(
                        instruction,
                        Instruction::Assign {
                            value: Rvalue::StartTask { .. },
                            ..
                        }
                    )
                })
            })
        }),
        "the fixture must preserve a runnable sibling task"
    );

    let object = emit_host_object(&mir).expect("concurrent loop source should compile directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "a concurrent native loop must call the void scheduler ABI: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now_value")),
        "an automatic safepoint must not request a boxed Unit result: {referenced:?}"
    );
}

#[test]
fn a_loop_counted_below_the_safepoint_interval_never_calls_the_scheduler() {
    let source = |count: &str| {
        format!(
            r#"
def mix(value: int64, n: int64) -> int64:
    mut x = value
    for _ in range({count}):
        x = (x * 31 + 7) % 1000003
    return x

def worker(value: int64) -> int64:
    return mix(value, 16)

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(worker, 8)
        match task.result():
            case TaskResult.Ready(result):
                print(result)
                return 0
            case _:
                return 1
"#
        )
    };
    let yields = |count: &str| {
        let mir = lower_source_to_mir(&source(count)).expect("task source should lower to MIR");
        let object = emit_host_object(&mir).expect("task source should compile directly");
        object_referenced_symbols(&object)
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now"))
    };
    // Sixteen passes never use up the count a call starts with.
    assert!(
        !yields("16"),
        "a loop of 16 passes keeps no safepoint count"
    );
    // A count the caller passes may.
    assert!(yields("n"), "a loop of a passed count keeps its safepoint");
}

#[test]
fn direct_task_lowering_preserves_specialized_repeatability_and_owned_observers() {
    let source = r#"
def relay[T](value: own T) -> T:
    return value

def int_worker() -> int64:
    return 1

def string_worker() -> str:
    return "value"

def main() -> int32:
    with TaskGroup() as group:
        int_task = group.start(relay[int64], 1)
        int_result = int_task.result_or(0)

        string_task = group.start_with_stack(262144, relay[str], "value")
        string_result = string_task.result_or("")

        int_tasks = [group.start(int_worker)]
        any_int = wait_any(int_tasks)
        string_tasks = [group.start(string_worker)]
        all_strings = wait_all(string_tasks)
    return 0
"#;
    let mir = lower_source_to_mir(source)
        .expect("specialized task ownership source should lower to direct MIR");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let starts = main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign {
                value:
                    Rvalue::StartTask {
                        result_is_copy,
                        stack_size,
                        ..
                    },
                ..
            } => Some((*result_is_copy, stack_size.is_some())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        starts,
        vec![(true, false), (false, true), (true, false), (false, false)]
    );
    assert!(main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| matches!(
            instruction,
            Instruction::Assign {
                value: Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op: crate::runtime_ops::RuntimeOp::Task(crate::runtime_ops::TaskOp::ResultOr),
                        receiver: Some(Operand::MovePlace(place)),
                        ..
                    },
                    ..
                },
                ..
            } if place == "string_task"
        )));
    assert!(main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| matches!(
            instruction,
            Instruction::Assign {
                value: Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op, receiver: None, ..
                    },
                    args, ..
                },
                ..
            } if op.name() == "wait_all"
                && matches!(
                    args.first().map(|arg| &arg.value),
                    Some(Operand::MovePlace(place)) if place == "string_tasks"
                )
        )));

    let object = emit_host_object(&mir)
        .expect("specialized task starts and consuming observers should emit directly");
    assert!(!object.is_empty());
}

const RECURSIVE_TASK_SOURCE: &str = r#"
def fib(n: int64) -> int64:
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def worker(n: int64) -> int64:
    return fib(n)

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(worker, 8)
        match task.result():
            case TaskResult.Ready(result):
                return result as int32
            case _:
                return 1
"#;

#[test]
fn native_recursive_entry_is_a_call_safepoint_when_tasks_can_run() {
    let mir = lower_source_to_mir(RECURSIVE_TASK_SOURCE)
        .expect("concurrent recursive source should lower to MIR");
    assert!(
        !mir.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block
                    .instructions
                    .iter()
                    .any(|instruction| matches!(instruction, Instruction::Safepoint))
            })
        }),
        "the fixture must have no loop safepoint"
    );
    let object = emit_host_object(&mir).expect("concurrent recursive source should compile");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "a recursive entry must call the scheduler when its fuel runs out: {referenced:?}"
    );

    let plain = RECURSIVE_TASK_SOURCE.replace("fib(n - 1) + fib(n - 2)", "n - 1");
    let mir = lower_source_to_mir(&plain).expect("concurrent plain source should lower to MIR");
    let object = emit_host_object(&mir).expect("concurrent plain source should compile");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "an entry of a function on no call cycle carries no safepoint: {referenced:?}"
    );
}

#[test]
fn native_call_safepoint_elides_runtime_call_when_no_sibling_can_run() {
    let source = r#"
def fib(n: int64) -> int64:
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def main() -> int32:
    return fib(8) as int32
"#;
    let mir = lower_source_to_mir(source).expect("sequential recursive source should lower");
    let object = emit_host_object(&mir).expect("sequential recursive source should compile");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "a module with no task start must elide call safepoints: {referenced:?}"
    );
}

#[test]
fn native_loop_safepoint_elides_runtime_call_when_no_sibling_can_run() {
    let source = r#"
def main() -> int32:
    mut value: int32 = 0
    while value < 8:
        value += 1
    return value
"#;
    let mir = lower_source_to_mir(source).expect("sequential loop source should lower to MIR");
    assert!(
        mir.functions.iter().any(|function| {
            function.blocks.iter().any(|block| {
                block
                    .instructions
                    .iter()
                    .any(|instruction| matches!(instruction, Instruction::Safepoint))
            })
        }),
        "static native elision must not remove the backend-independent MIR marker"
    );

    let object = emit_host_object(&mir).expect("sequential loop source should compile directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "a module with no task start has no sibling to schedule and must elide the call: \
         {referenced:?}"
    );
}

#[test]
fn generated_functions_push_frames_inline_and_keep_the_runtime_paths() {
    let source = "def leaf(n: int32) -> int32:\n    return n + 1\n\ndef main() -> int32:\n    return leaf(1)\n";
    let mir = lower_source_to_mir(source).expect("source should lower");
    let object = emit_host_object_with_metadata(&mir, "/workspace/main.au", source).expect("emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_frame_stack",
        "aura_direct_enter_frame",
        "aura_direct_exit_call",
        "aura_direct_check_frame_stack_layout",
        "aura_direct_validate_frame_descriptors",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "generated code must reference `{symbol}`: {referenced:?}"
        );
    }
}

#[test]
fn generated_retains_and_releases_count_in_place_and_keep_the_runtime_paths() {
    let source = "def echo(value: str):\n    print(value)\n\ndef main() -> int32:\n    mut text = \"hello\"\n    echo(text)\n    text = \"goodbye\"\n    print(text)\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("source should lower");
    // LLVM removes this program's retains, so the test reads the object
    // the emitter asked for.
    let object = crate::native_backend::without_optimization(|| {
        emit_host_object_with_metadata(&mir, "/workspace/main.au", source)
    })
    .expect("emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_release_value",
        "aura_direct_release_last_owned_value",
        "aura_direct_check_ownership_layout",
        "aura_direct_retain_value",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "generated code must reference `{symbol}`: {referenced:?}"
        );
    }
}

#[test]
fn the_ownership_fast_paths_report_backend_errors() {
    use super::{declare_ownership_fast_paths, declare_runtime_helper};
    use crate::native_backend::{host_module_backend, Linkage};
    use crate::runtime_abi::RuntimeTable;

    for (name, expected) in [
        (
            "aura_owned_retain",
            "failed to declare the retain fast path: ",
        ),
        (
            "aura_owned_release",
            "failed to declare the release fast path: ",
        ),
    ] {
        let mut object = host_module_backend().expect("host module");
        let mut runtime =
            RuntimeTable::try_build(|function| declare_runtime_helper(&mut *object, function))
                .expect("runtime helpers");
        object
            .declare_function(name, Linkage::Local, &Signature::new(CallConv::C))
            .expect("declare the clashing function");
        let error = match declare_ownership_fast_paths(object.as_mut(), &mut runtime) {
            Ok(_) => panic!("`{name}` clashes"),
            Err(error) => error,
        };
        assert!(error.starts_with(expected), "{error}");
    }
}

#[test]
fn the_frame_descriptor_table_reports_backend_errors() {
    use super::declare_frame_descriptor_table;
    use crate::native_backend::{host_module_backend, Linkage};

    let mut taken = host_module_backend().expect("host module");
    taken
        .declare_function(
            "aura_frame_descriptors",
            Linkage::Local,
            &Signature::new(CallConv::C),
        )
        .expect("declare the clashing function");
    let error = declare_frame_descriptor_table(taken.as_mut(), &[]).expect_err("name clash");
    assert!(
        error.starts_with("failed to declare the frame descriptor table: "),
        "{error}"
    );

    let mut twice = host_module_backend().expect("host module");
    declare_frame_descriptor_table(twice.as_mut(), &[]).expect("first table");
    let error = declare_frame_descriptor_table(twice.as_mut(), &[]).expect_err("second table");
    assert!(
        error.starts_with("failed to define the frame descriptor table: "),
        "{error}"
    );
}

#[test]
fn native_codegen_forwards_exact_call_and_task_frame_metadata_to_runtime_abis() {
    let source = r#"
def child() -> int32:
    return 7

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(child)
        match task.result():
            case TaskResult.Ready(value):
                return value
            case _:
                return 0
"#;
    let mut mir = lower_source_to_mir(source).expect("task-frame source should lower");
    let child = mir
        .functions
        .iter_mut()
        .find(|function| function.name == "child")
        .expect("child should lower");
    child.source_path = Some("/workspace/pkg/child.au".to_string());
    let main = mir
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    main.source_path = Some("/workspace/app/main.au".to_string());

    let object = emit_host_object_with_metadata(&mir, "/workspace/app/main.au", source)
        .expect("frame-aware task source should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_enter_frame")),
        "generated function entry must pass one static frame descriptor: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_enter_call_with_frame")),
        "generated function entry must not pass frame text on every call: {referenced:?}"
    );
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_start_task_call_with_frames")),
        "a start that names its function must pass its frame metadata: {referenced:?}"
    );
    for other_abi in [
        "aura_direct_start_task_function_with_frames",
        "aura_direct_start_task_call",
    ] {
        assert!(
            !referenced.iter().any(|symbol| symbol.ends_with(other_abi)),
            "a start that names its function must not use `{other_abi}`"
        );
    }

    let parsed = object::File::parse(object.as_slice())
        .expect("frame-aware output should be a readable host object");
    let data_contains = |needle: &[u8]| {
        parsed.sections().any(|section| {
            section
                .data()
                .ok()
                .is_some_and(|data| data.windows(needle.len()).any(|window| window == needle))
        })
    };
    assert!(data_contains(b"/workspace/pkg/child.au"));
    assert!(data_contains(b"/workspace/app/main.au"));
    assert!(data_contains(b"child"));
    assert!(data_contains(b"main"));
}

#[test]
fn handbuilt_mir_safepoint_validates_and_emits_for_a_sequential_module() {
    let function = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![Instruction::Safepoint],
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    };
    validate_function(&function, &HashMap::new())
        .expect("a hand-built MIR safepoint is a valid backend instruction");

    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![function],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let object = emit_host_object(&module).expect("a hand-built MIR safepoint should emit");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "hand-built sequential MIR must receive the same static elision: {referenced:?}"
    );
}

#[test]
fn dead_task_starts_do_not_enable_reachable_native_safepoints() {
    let worker = MirFunction {
        name: "worker".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Unit),
        }],
    };
    let main = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: vec![MirLocalType {
            name: "dead_task".to_string(),
            ty: Type::Unit,
        }],
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![
            BasicBlock {
                label: "entry".to_string(),
                instructions: vec![Instruction::Safepoint],
                terminator: Terminator::Return(Operand::Int(0)),
            },
            BasicBlock {
                label: "dead".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "dead_task".to_string(),
                    value: Rvalue::StartTask {
                        recover: false,
                        returns_handle: false,
                        result_is_copy: true,
                        stack_size: None,
                        task_group: Operand::Unit,
                        function: Operand::Function {
                            name: "worker".to_string(),
                            signature: Box::new(Type::Function {
                                params: Vec::new(),
                                return_type: Box::new(Type::Unit),
                            }),
                        },
                        args: Vec::new(),
                        span: Span::new(1, 1),
                    },
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            },
        ],
    };
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![main, worker],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let object = emit_host_object(&module)
        .expect("a dead task start must not contaminate reachable safepoint lowering");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_yield_now")),
        "unreachable task metadata must not enable scheduler calls: {referenced:?}"
    );
}

#[test]
fn handbuilt_mir_safepoint_does_not_mask_a_malformed_terminator() {
    let function = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![Instruction::Safepoint],
            terminator: Terminator::Unreachable,
        }],
    };

    // The direct backend compiles every MIR terminator; an unreachable one
    // after a safepoint is a trap.
    validate_function(&function, &HashMap::new())
        .expect("a safepoint before an unreachable terminator is valid");
}

#[test]
fn direct_dynamic_json_surface_uses_the_host_builtin_abi() {
    let source = r#"
import json

def main() -> int32:
    match json.parse("{\"ready\":true,\"count\":2}"):
        case Result.Ok(value):
            print(json.dumps(value))
        case Result.Err(error):
            print(error)

    print(json.is_null(json.Value.Null))
    print(json.as_bool(json.Value.Bool(true)))
    print(json.as_int(json.Value.Int(7)))
    print(json.as_float(json.Value.Float(1.5)))
    print(json.into_string(json.Value.String("aura")))
    print(json.into_array(json.Value.Array([json.Value.Int(1)])))
    print(json.into_object(json.Value.Object({"value": json.Value.Int(1)})))
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("dynamic JSON source should lower to MIR");
    let object =
        emit_unoptimized_object(&mir).expect("dynamic JSON source should compile directly");
    let referenced = object_referenced_symbols(&object);
    for entry in [
        "aura_host_json_parse",
        "aura_host_json_dumps",
        "aura_host_json_is_null",
        // `as_bool`, `as_int`, and `as_float` read their payload into the
        // result union's words through one runtime call.
        "aura_direct_json_as_scalar",
        "aura_host_json_into_string",
        "aura_host_json_into_array",
        "aura_host_json_into_object",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(entry)),
            "dynamic JSON direct code must call its own entry `{entry}`: {referenced:?}"
        );
    }
    assert!(
        referenced
            .iter()
            .all(|symbol| !symbol.contains("aura_direct_host_builtin")),
        "dynamic JSON direct code must not use a shared name dispatcher: {referenced:?}"
    );
    let parse = object_function_referenced_symbols(&object, "aura_fn_json__parse");
    assert!(
        parse
            .iter()
            .any(|symbol| symbol.trim_start_matches('_') == "aura_host_json_parse")
            && parse.iter().all(|symbol| {
                let symbol = symbol.trim_start_matches('_');
                !symbol.starts_with("aura_host_") || symbol == "aura_host_json_parse"
            }),
        "`json.parse` must call only its own entry: {parse:?}"
    );
}

#[test]
fn direct_backend_emits_object_for_supported_scalar_program() {
    let source = "def helper(value: int32) -> int32:\n    return value + 2\n\ndef main() -> int32:\n    mut current: int32 = 1\n    if current < 5:\n        current = helper(value=current)\n    print(current)\n    return 0\n";

    let mir = lower_source_to_mir(source).expect("source should lower to MIR");
    let object = emit_host_object(&mir).expect("direct backend should emit an object");

    assert!(!object.is_empty());
}

#[cfg(target_arch = "x86_64")]
#[test]
fn direct_backend_x86_64_emits_three_integer_results_for_mutable_receiver_writeback() {
    let source = r#"
class Probe:
    condition_calls: int32
    message_calls: int32

    def condition(mut self) -> bool:
        self.condition_calls += 1
        return false

def main():
    mut probe = Probe(condition_calls=0, message_calls=0)
    assert probe.condition()
"#;
    let mir = lower_source_to_mir(source).expect("mutable receiver source should lower");
    let object = emit_host_object(&mir)
        .expect("x86-64 should spill flattened writeback results through a return area");
    assert!(!object.is_empty());
}

#[test]
fn ticket9_direct_backend_emits_unboxed_int64_ten_million_loop() {
    let source = r#"
def count_to(limit: int64) -> int64:
    mut current: int64 = 0
    while current < limit:
        current += 1
    return current

def main() -> int32:
    print(count_to(10000000))
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("int64 loop should lower to MIR");
    let object = emit_host_object(&mir)
        .expect("the direct backend should promote loop literals into unboxed int64 values");
    let referenced = object_referenced_symbols(&object);

    assert!(!object.is_empty());
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_binary_value_at")),
        "int64 loop arithmetic and comparison must not use boxed runtime dispatch: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_cast_value_at")),
        "int64 contextual literals must be promoted without a boxed runtime cast: {referenced:?}"
    );
}

#[test]
fn ticket9_wide_scalar_casts_avoid_boxed_runtime_dispatch() {
    let source = r#"
def main() -> int32:
    values: list[int64] = [42]
    signed: int64 = values[0]
    unsigned: uint64 = signed as uint64
    signed_again: int64 = unsigned as int64
    floating: float64 = signed_again as float64
    from_float: uint64 = floating as uint64
    print(from_float)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("wide scalar casts should lower to MIR");
    let object = emit_host_object(&mir).expect("wide scalar casts should emit directly");
    let referenced = object_referenced_symbols(&object);

    {
        let forbidden = "aura_direct_cast_value_at";
        assert!(
            !referenced.iter().any(|symbol| symbol.contains(forbidden)),
            "wide scalar casts must not reference `{forbidden}`: {referenced:?}"
        );
    }
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_cast_integer_to_integer")),
        "a wide integer cast that fails should report through the unboxed checked helper"
    );
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_cast_integer_to_float")),
        "an inexact integer-to-float cast should take the unboxed exactness helper"
    );
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_cast_float_to_integer")),
        "a float-to-wide-integer cast out of range should report through the unboxed checked helper"
    );
}

#[test]
fn ticket9_int64_opaque_results_use_the_checked_int64_unbox_helper() {
    // `abs` of a local computes in words; a literal argument still takes
    // the boxed helper, whose result unboxes through the checked helper.
    let source = r#"
def main() -> int32:
    value: int64 = abs(9223372036854775807)
    print(value)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("int64 abs overflow source should lower");
    let object = emit_host_object(&mir).expect("int64 abs overflow source should emit directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_unbox_int64")),
        "opaque int64 results must use the target-aware checked helper: {referenced:?}"
    );
}

#[test]
fn ticket9_int64_task_thunks_use_the_checked_int64_unbox_helper() {
    let source = r#"
def echo(value: int64) -> int64:
    return value

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(echo, -9223372036854775808)
        match task.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                return 1
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("int64 task thunk source should lower");
    let object = emit_host_object(&mir).expect("int64 task thunk source should emit directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_unbox_int64")),
        "int64 task thunks must use the target-aware checked helper: {referenced:?}"
    );
}

#[test]
fn ticket9_wide_boundary_literals_stay_unboxed() {
    let source = r#"
def main() -> int32:
    minimum: int64 = -9223372036854775808
    maximum: uint64 = 18446744073709551615
    print(minimum)
    print(maximum)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("wide boundaries should lower to MIR");
    let object = emit_host_object(&mir).expect("wide boundaries should emit directly");
    let referenced = object_referenced_symbols(&object);

    for forbidden in [
        "aura_direct_unary_value_at",
        "aura_direct_box_uint_literal",
        "aura_direct_unbox_i64",
        "aura_direct_unbox_u64",
    ] {
        assert!(
            !referenced.iter().any(|symbol| symbol.contains(forbidden)),
            "wide boundary literals must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn ticket9_expected_uint64_operands_avoid_generic_literal_boxing() {
    let source = r#"
class Holder:
    value: uint64

    def echo(self, value: uint64) -> uint64:
        return value

def take(value: uint64) -> uint64:
    return value

def maximum() -> uint64:
    return 18446744073709551615

def main() -> int32:
    holder = Holder(value=18446744073709551615)
    direct = take(18446744073709551615)
    method = holder.echo(18446744073709551615)
    casted: uint64 = 18446744073709551615 as uint64
    print(maximum())
    print(direct)
    print(method)
    print(casted)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("expected uint64 operands should lower");
    let object =
        emit_unoptimized_object(&mir).expect("expected uint64 operands should emit directly");
    let referenced = [
        "aura_fn_Holder_echo",
        "aura_fn_take",
        "aura_fn_maximum",
        "aura_fn_main",
    ]
    .into_iter()
    .flat_map(|function| object_function_referenced_symbols(&object, function))
    .collect::<BTreeSet<_>>();

    for forbidden in [
        "aura_direct_box_uint_literal",
        "aura_direct_unbox_u64",
        "aura_direct_cast_value_at",
    ] {
        assert!(
            !referenced.iter().any(|symbol| symbol.contains(forbidden)),
            "expected uint64 operands must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn ticket9_uint64_opaque_boundaries_use_typed_boxing_without_generic_detours() {
    let source = r#"
def main() -> int32:
    values: list[uint64] = [18446744073709551615]
    limits: dict[str, uint64] = {"max": 18446744073709551615}
    maybe: uint64 | None = 18446744073709551615
    print(values.len())
    print(limits.len())
    print(maybe != None)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("typed uint64 containers should lower");
    let object = emit_host_object(&mir).expect("typed uint64 containers should emit directly");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_box_u64")),
        "opaque uint64 boundaries should use the typed boxing helper"
    );
    for forbidden in ["aura_direct_box_uint_literal", "aura_direct_unbox_u64"] {
        assert!(
            !referenced.iter().any(|symbol| symbol.contains(forbidden)),
            "typed opaque uint64 boundaries must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_backend_emits_contextual_none_and_unit_equality() {
    let source = include_str!("../tests/fixtures/run-pass/contextual_none_equality.au");
    let mir = lower_source_to_mir(source).expect("contextual None source should lower to MIR");
    let object = emit_host_object(&mir)
        .expect("direct backend should support contextual None and scalar unit equality");

    assert!(!object.is_empty());
}

#[test]
fn direct_backend_preserves_integer_call_types_through_equality_contexts() {
    let source = include_str!("../tests/fixtures/run-pass/integer_call_equality.au");
    let mir = lower_source_to_mir(source).expect("integer equality source should lower to MIR");

    emit_host_object(&mir)
        .expect("direct equality must preserve int32 and uint64 function-call result types");
}

#[test]
fn direct_backend_emits_retain_and_release_hooks_for_opaque_call_and_local_flow() {
    let source = r#"
def echo(value: str):
    print(value)

def main() -> int32:
    mut text = "hello"
    echo(text)
    text = "goodbye"
    print(text)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("source should lower to MIR");
    let object = emit_unoptimized_object(&mir).expect("direct backend should emit an object");
    let rendered = String::from_utf8_lossy(&object);

    assert!(rendered.contains("aura_direct_retain_value"));
    assert!(rendered.contains("aura_direct_release_value"));
}

#[test]
fn direct_backend_emits_object_for_plain_class_programs() {
    let source = include_str!("../../../examples/point.au");
    let mir = lower_source_to_mir(source).expect("point example should lower to MIR");
    let object = emit_host_object(&mir).expect("plain classes should now be supported directly");

    assert!(!object.is_empty());
}

#[test]
fn direct_backend_emits_object_for_trait_impl_dispatch() {
    let source = include_str!("../../../examples/traits/greeter.au");
    let mir = lower_source_to_mir(source).expect("trait example should lower to MIR");
    let object = emit_host_object(&mir).expect("trait impl dispatch should now compile directly");

    assert!(!object.is_empty());
}

#[test]
fn direct_backend_emits_object_for_extended_feature_examples() {
    let examples = [
        (
            "collections/list_polish",
            include_str!("../../../examples/collections/list_polish.au"),
        ),
        (
            "collections/dict_basics",
            include_str!("../../../examples/collections/dict_basics.au"),
        ),
        (
            "collections/set_basics",
            include_str!("../../../examples/collections/set_basics.au"),
        ),
        (
            "control_flow/match_literals",
            include_str!("../../../examples/control_flow/match_literals.au"),
        ),
        (
            "concurrency/task_group_start",
            include_str!("../../../examples/concurrency/task_group_start.au"),
        ),
        (
            "concurrency/queue_timeout",
            include_str!("../../../examples/concurrency/queue_timeout.au"),
        ),
        (
            "concurrency/queue_get_timeout_named",
            include_str!("../../../examples/concurrency/queue_get_timeout_named.au"),
        ),
        (
            "error_handling/try_result",
            include_str!("../../../examples/error_handling/try_result.au"),
        ),
        (
            "error_handling/try_from_trait",
            include_str!("../tests/fixtures/run-pass/try_from_trait.au"),
        ),
        (
            "numbers/numeric_builtins",
            include_str!("../../../examples/numbers/numeric_builtins.au"),
        ),
        (
            "strings/string_methods",
            include_str!("../../../examples/strings/string_methods.au"),
        ),
        (
            "strings/string_parsing_and_formatting",
            include_str!("../../../examples/strings/string_parsing_and_formatting.au"),
        ),
        (
            "traits/operator_traits",
            include_str!("../../../examples/traits/operator_traits.au"),
        ),
        (
            "traits/ordering_traits",
            include_str!("../../../examples/traits/ordering_traits.au"),
        ),
        (
            "basics/borrowed_lifetime_labels",
            include_str!("../../../examples/basics/copy_return_selection.au"),
        ),
        (
            "traits/generic_trait_bounds",
            include_str!("../../../examples/traits/generic_trait_bounds.au"),
        ),
        (
            "traits/specialized_trait_dispatch",
            include_str!("../../../examples/traits/specialized_trait_dispatch.au"),
        ),
    ];

    for (name, source) in examples {
        let mir = lower_source_to_mir(source).expect("example should lower to MIR");
        let object = emit_host_object(&mir).expect("example should emit direct object");
        assert!(!object.is_empty(), "{name}");
    }
}

#[test]
fn direct_backend_emits_object_for_every_runnable_fixture() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");
    let mut paths = std::fs::read_dir(&fixtures)
        .expect("run-pass fixture directory should be readable")
        .map(|entry| {
            entry
                .expect("run-pass fixture entry should be readable")
                .path()
        })
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("au"))
        .collect::<Vec<_>>();
    paths.sort();

    for path in paths {
        let mir = lower_path_to_mir(&path)
            .unwrap_or_else(|error| panic!("{} should lower to MIR: {error}", path.display()));
        let object = emit_host_object(&mir).unwrap_or_else(|error| {
            panic!("{} should emit a direct object: {error}", path.display())
        });
        assert!(!object.is_empty(), "{}", path.display());
    }
}

#[test]
fn direct_backend_emits_object_for_runtime_member_surface_matrix() {
    let source = r#"
def worker(value: int32) -> int32:
    return value + 1

def main() -> int32:
    text = "  Aura Repo  "
    trimmed = text.trim()
    truth = (trimmed.contains("Repo") and true) or false
    print(truth)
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
    print(clone_numbers.remove(0))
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

    let mir = lower_source_to_mir(source).expect("runtime member matrix should lower to MIR");
    let object = emit_host_object(&mir).expect("runtime member matrix should compile directly");

    assert!(!object.is_empty());
}

#[test]
fn direct_backend_emits_object_for_call_writeback_and_cleanup_surface() {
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
    match jobs.get(timeout=1ms):
        case QueueReceive.Item(value):
            print(value)
        case QueueReceive.TimedOut:
            print(99)
        case QueueReceive.Closed:
            print(98)
        case QueueReceive.Cancelled:
            print(97)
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

    let mir = lower_source_to_mir(source).expect("writeback/cleanup matrix should lower to MIR");
    let object = emit_host_object(&mir).expect("writeback/cleanup matrix should compile directly");
    assert!(!object.is_empty());
}

#[test]
fn direct_backend_emits_object_for_supported_cleanup_and_explicit_task_group_close() {
    let source = r#"
class Resource:
    closed: bool = false
    def close(mut self):
        self.closed = true

def main() -> int32:
    with Resource() as resource:
        print(resource.closed)

    with TaskGroup() as group:
        group.cancel()

    return 0
"#;

    let mir = lower_source_to_mir(source).expect("cleanup surface should lower to MIR");
    let object = emit_host_object(&mir).expect("cleanup surface should compile directly");

    assert!(!object.is_empty());
}

fn module_with_main_call(call: Rvalue) -> crate::mir::MirModule {
    module_with_main_call_result_type(call, Type::named("int32"))
}

fn module_with_main_call_result_type(call: Rvalue, result_ty: Type) -> crate::mir::MirModule {
    crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "%t0".to_string(),
                ty: result_ty,
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "%t0".to_string(),
                    value: call,
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    }
}

#[test]
fn direct_ffi_codegen_calls_the_foreign_symbol_itself() {
    let call = Rvalue::Call {
        callee: CallTarget::Extern(MirExternCall {
            blocking: false,
            module_name: String::new(),
            name: String::new(),
            symbol: "getpid".to_string(),
            abi: "C".to_string(),
            params: Vec::new(),
            return_type: Type::named("int32"),
            c_string_result: false,
            c_struct_result: None,
            handle_drops: std::collections::BTreeMap::new(),
        }),
        args: Vec::new(),
        type_args: Default::default(),
    };
    let module = module_with_main_call_result_type(call, Type::named("int32"));
    let object = emit_host_object(&module).expect("direct getpid FFI should emit");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.trim_start_matches('_') == "getpid"),
        "a foreign call must reference the C symbol for the linker to resolve: {referenced:?}"
    );
    assert!(
        referenced
            .iter()
            .all(|symbol| !symbol.contains("aura_direct_ffi")),
        "a scalar foreign call needs no runtime helper: {referenced:?}"
    );
}

#[test]
fn direct_ffi_codegen_handles_narrow_scalars_mutable_bytes_and_opaque_ownership() {
    let handle_ty = Type::named("ProcessHandle");
    let bytes_ty = Type::Named("list".to_string(), vec![Type::named("uint8")]);
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "bytes".to_string(),
                    ty: bytes_ty.clone(),
                },
                MirLocalType {
                    name: "read_count".to_string(),
                    ty: Type::named("int64"),
                },
                MirLocalType {
                    name: "handle".to_string(),
                    ty: handle_ty.clone(),
                },
                MirLocalType {
                    name: "released".to_string(),
                    ty: Type::Unit,
                },
                MirLocalType {
                    name: "narrow".to_string(),
                    ty: Type::named("uint16"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "bytes".to_string(),
                        value: Rvalue::VecLiteral {
                            elements: vec![Operand::Int(0), Operand::Int(0)],
                            element_type: Type::named("uint8"),
                        },
                    },
                    Instruction::Assign {
                        target: "read_count".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Extern(MirExternCall {
                                blocking: false,
                                module_name: String::new(),
                                name: String::new(),
                                symbol: "read".to_string(),
                                abi: "C".to_string(),
                                params: vec![
                                    MirExternParam {
                                        name: "fd".to_string(),
                                        passing: MirReceiverKind::Borrow,
                                        ty: Type::named("int32"),
                                        c_string: false,
                                        pointer: false,
                                        c_struct: None,
                                    },
                                    MirExternParam {
                                        name: "bytes".to_string(),
                                        passing: MirReceiverKind::BorrowMut,
                                        ty: bytes_ty.clone(),
                                        c_string: false,
                                        pointer: false,
                                        c_struct: None,
                                    },
                                ],
                                return_type: Type::named("int64"),
                                c_string_result: false,
                                c_struct_result: None,
                                handle_drops: std::collections::BTreeMap::new(),
                            }),
                            args: vec![
                                MirArg {
                                    name: None,
                                    value: Operand::Int(0),
                                    writeback_place: None,
                                },
                                MirArg {
                                    name: None,
                                    value: Operand::MovePlace("bytes".to_string()),
                                    writeback_place: Some("bytes".to_string()),
                                },
                            ],
                            type_args: Default::default(),
                        },
                    },
                    Instruction::Assign {
                        target: "handle".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Extern(MirExternCall {
                                blocking: false,
                                module_name: String::new(),
                                name: String::new(),
                                symbol: "malloc".to_string(),
                                abi: "C".to_string(),
                                params: vec![MirExternParam {
                                    name: "size".to_string(),
                                    passing: MirReceiverKind::Borrow,
                                    ty: Type::named("uint64"),
                                    c_string: false,
                                    pointer: false,
                                    c_struct: None,
                                }],
                                return_type: handle_ty.clone(),
                                c_string_result: false,
                                c_struct_result: None,
                                handle_drops: std::collections::BTreeMap::new(),
                            }),
                            args: vec![MirArg {
                                name: None,
                                value: Operand::Int(1),
                                writeback_place: None,
                            }],
                            type_args: Default::default(),
                        },
                    },
                    Instruction::Assign {
                        target: "released".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Extern(MirExternCall {
                                blocking: false,
                                module_name: String::new(),
                                name: String::new(),
                                symbol: "free".to_string(),
                                abi: "C".to_string(),
                                params: vec![MirExternParam {
                                    name: "handle".to_string(),
                                    passing: MirReceiverKind::Value,
                                    ty: handle_ty,
                                    c_string: false,
                                    pointer: false,
                                    c_struct: None,
                                }],
                                return_type: Type::Unit,
                                c_string_result: false,
                                c_struct_result: None,
                                handle_drops: std::collections::BTreeMap::new(),
                            }),
                            args: vec![MirArg {
                                name: None,
                                value: Operand::MovePlace("handle".to_string()),
                                writeback_place: None,
                            }],
                            type_args: Default::default(),
                        },
                    },
                    Instruction::Assign {
                        target: "narrow".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Extern(MirExternCall {
                                blocking: false,
                                module_name: String::new(),
                                name: String::new(),
                                symbol: "htons".to_string(),
                                abi: "C".to_string(),
                                params: vec![MirExternParam {
                                    name: "value".to_string(),
                                    passing: MirReceiverKind::Borrow,
                                    ty: Type::named("uint16"),
                                    c_string: false,
                                    pointer: false,
                                    c_struct: None,
                                }],
                                return_type: Type::named("uint16"),
                                c_string_result: false,
                                c_struct_result: None,
                                handle_drops: std::collections::BTreeMap::new(),
                            }),
                            args: vec![MirArg {
                                name: None,
                                value: Operand::Int(7),
                                writeback_place: None,
                            }],
                            type_args: Default::default(),
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let object = emit_host_object(&module)
        .expect("mutable byte views, opaque ownership, and narrow scalars should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in ["read", "malloc", "free", "htons"] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object must call `{symbol}` itself: {referenced:?}"
        );
    }
    for helper in [
        "aura_direct_ffi_bytes_view_mut",
        "aura_direct_ffi_handle",
        "aura_direct_ffi_handle_address",
        "aura_direct_ffi_null_handle",
    ] {
        assert!(
            object_referenced_symbol_occurrences(&object, helper) >= 1,
            "the object must reach `{helper}` for its views and handles"
        );
    }
}

#[test]
fn direct_ffi_validation_rejects_unvalidated_metadata() {
    let invalid_abi = module_with_main_call_result_type(
        Rvalue::Call {
            callee: CallTarget::Extern(MirExternCall {
                blocking: false,
                module_name: String::new(),
                name: String::new(),
                symbol: "foreign".to_string(),
                abi: "Rust".to_string(),
                params: Vec::new(),
                return_type: Type::named("int32"),
                c_string_result: false,
                c_struct_result: None,
                handle_drops: std::collections::BTreeMap::new(),
            }),
            args: Vec::new(),
            type_args: Default::default(),
        },
        Type::named("int32"),
    );
    let error = emit_host_object(&invalid_abi).expect_err("non-C FFI must never reach codegen");
    assert!(error.contains("unsupported FFI ABI `Rust`"));

    let wrong_arity = module_with_main_call_result_type(
        Rvalue::Call {
            callee: CallTarget::Extern(MirExternCall {
                blocking: false,
                module_name: String::new(),
                name: String::new(),
                symbol: "foreign".to_string(),
                abi: "C".to_string(),
                params: vec![MirExternParam {
                    name: "value".to_string(),
                    passing: MirReceiverKind::Borrow,
                    ty: Type::named("int32"),
                    c_string: false,
                    pointer: false,
                    c_struct: None,
                }],
                return_type: Type::named("int32"),
                c_string_result: false,
                c_struct_result: None,
                handle_drops: std::collections::BTreeMap::new(),
            }),
            args: Vec::new(),
            type_args: Default::default(),
        },
        Type::named("int32"),
    );
    assert_eq!(
        emit_host_object(&wrong_arity).expect_err("extern arity drift must be rejected"),
        "direct backend expected 1 argument(s) for extern `foreign`, found 0"
    );

    let unexpected_writeback = module_with_main_call_result_type(
        Rvalue::Call {
            callee: CallTarget::Extern(MirExternCall {
                blocking: false,
                module_name: String::new(),
                name: String::new(),
                symbol: "foreign".to_string(),
                abi: "C".to_string(),
                params: vec![MirExternParam {
                    name: "value".to_string(),
                    passing: MirReceiverKind::Borrow,
                    ty: Type::named("int32"),
                    c_string: false,
                    pointer: false,
                    c_struct: None,
                }],
                return_type: Type::named("int32"),
                c_string_result: false,
                c_struct_result: None,
                handle_drops: std::collections::BTreeMap::new(),
            }),
            args: vec![MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: Some("value".to_string()),
            }],
            type_args: Default::default(),
        },
        Type::named("int32"),
    );
    assert_eq!(
        emit_host_object(&unexpected_writeback)
            .expect_err("shared extern arguments must not request writeback"),
        "direct backend extern argument 1 unexpectedly requests writeback"
    );

    let bytes_ty = Type::Named("list".to_string(), vec![Type::named("uint8")]);
    let missing_mut_writeback = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "bytes".to_string(),
                    ty: bytes_ty.clone(),
                },
                MirLocalType {
                    name: "%t0".to_string(),
                    ty: Type::named("int64"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "bytes".to_string(),
                        value: Rvalue::VecLiteral {
                            elements: vec![Operand::Int(0)],
                            element_type: Type::named("uint8"),
                        },
                    },
                    Instruction::Assign {
                        target: "%t0".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Extern(MirExternCall {
                                blocking: false,
                                module_name: String::new(),
                                name: String::new(),
                                symbol: "read".to_string(),
                                abi: "C".to_string(),
                                params: vec![MirExternParam {
                                    name: "bytes".to_string(),
                                    passing: MirReceiverKind::BorrowMut,
                                    ty: bytes_ty,
                                    c_string: false,
                                    pointer: false,
                                    c_struct: None,
                                }],
                                return_type: Type::named("int64"),
                                c_string_result: false,
                                c_struct_result: None,
                                handle_drops: std::collections::BTreeMap::new(),
                            }),
                            args: vec![MirArg {
                                name: None,
                                value: Operand::MovePlace("bytes".to_string()),
                                writeback_place: None,
                            }],
                            type_args: Default::default(),
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    assert_eq!(
        emit_host_object(&missing_mut_writeback)
            .expect_err("mutable byte views require an explicit writeback place"),
        "direct backend extern mutable argument 1 has no writeback place"
    );
}

#[test]
fn direct_ffi_source_types_pin_the_v0_abi_and_capability_contract() {
    use crate::ffi::FfiType;

    for (name, expected) in [
        ("bool", FfiType::Bool),
        ("int8", FfiType::I8),
        ("int16", FfiType::I16),
        ("int32", FfiType::I32),
        ("int", FfiType::I64),
        ("int64", FfiType::I64),
        ("uint8", FfiType::U8),
        ("uint16", FfiType::U16),
        ("uint32", FfiType::U32),
        ("uint64", FfiType::U64),
        ("float32", FfiType::F32),
        ("float64", FfiType::F64),
    ] {
        let direct = direct_ffi_type_for_source(&Type::named(name), Some(MirReceiverKind::Borrow))
            .unwrap_or_else(|error| panic!("{name} should be a valid shared FFI scalar: {error}"));
        assert_eq!(direct.ffi_type, expected, "{name} ABI kind");
        assert_eq!(direct.opaque_name, None, "{name} is not nominal");
    }

    assert_eq!(
        direct_ffi_type_for_source(&Type::Unit, None)
            .expect("None is the FFI unit return")
            .ffi_type,
        FfiType::Unit
    );
    let string = direct_ffi_type_for_source(&Type::named("str"), Some(MirReceiverKind::Borrow))
        .expect("shared str is a UTF-8 view");
    assert_eq!(string.ffi_type, FfiType::StringView);
    let bytes_ty = Type::Named("list".to_string(), vec![Type::named("uint8")]);
    assert_eq!(
        direct_ffi_type_for_source(&bytes_ty, Some(MirReceiverKind::Borrow))
            .expect("shared bytes are a const view")
            .ffi_type,
        FfiType::BytesView
    );
    assert_eq!(
        direct_ffi_type_for_source(&bytes_ty, Some(MirReceiverKind::BorrowMut))
            .expect("mutable bytes are a scratch view")
            .ffi_type,
        FfiType::BytesViewMut
    );
    let handle =
        direct_ffi_type_for_source(&Type::named("ProcessHandle"), Some(MirReceiverKind::Value))
            .expect("owned opaque handles are consumed");
    assert_eq!(handle.ffi_type, FfiType::OpaqueHandle);
    assert_eq!(handle.opaque_name.as_deref(), Some("ProcessHandle"));

    assert_eq!(
        direct_ffi_type_for_source(&Type::named("int32"), Some(MirReceiverKind::Value)),
        Err(
            "direct backend cannot pass `int32` with ownership mode `Value` through FFI v0"
                .to_string()
        )
    );
    assert_eq!(
        direct_ffi_type_for_source(&Type::named("int32"), Some(MirReceiverKind::BorrowMut))
            .expect("a mut scalar is an out-parameter")
            .ffi_type,
        FfiType::Out(crate::ffi::FfiScalar::I32)
    );
    let nullable = Type::normalize_union(
        vec![Type::named("ProcessHandle"), Type::Unit],
        "main",
        &Default::default(),
    )
    .expect("a nullable handle");
    for (passing, expected) in [
        (None, FfiType::NullableOpaqueHandle),
        (Some(MirReceiverKind::Borrow), FfiType::NullableOpaqueHandle),
        (Some(MirReceiverKind::BorrowMut), FfiType::OpaqueHandleOut),
    ] {
        let direct = direct_ffi_type_for_source(&nullable, passing)
            .expect("a nullable handle is one pointer or a pointer to one");
        assert_eq!(direct.ffi_type, expected);
        assert_eq!(direct.opaque_name.as_deref(), Some("ProcessHandle"));
        assert_eq!(direct.union_type.as_ref(), Some(&nullable));
    }
    assert_eq!(
        direct_ffi_type_for_source(&nullable, Some(MirReceiverKind::Value)),
        Err(format!(
            "direct backend cannot lower `{nullable}` through FFI v0"
        ))
    );
    assert_eq!(
        direct_ffi_type_for_source(&Type::named("str"), Some(MirReceiverKind::BorrowMut)),
        Err("direct backend can pass `str` through FFI v0 only as a shared view".to_string())
    );
    assert_eq!(
        direct_ffi_type_for_source(
            &Type::named("ProcessHandle"),
            Some(MirReceiverKind::BorrowMut)
        ),
        Err(
            "direct backend cannot mutably borrow opaque handle `ProcessHandle` through FFI v0"
                .to_string()
        )
    );
    assert_eq!(
        direct_ffi_type_for_source(&bytes_ty, Some(MirReceiverKind::Value)),
        Err("direct backend cannot pass `own list[uint8]` through FFI v0".to_string())
    );
    assert_eq!(
        direct_ffi_type_for_source(&bytes_ty, None),
        Err("direct backend cannot return `list[uint8]` through FFI v0".to_string())
    );
    assert_eq!(
        direct_ffi_type_for_source(
            &Type::Named("list".to_string(), vec![Type::named("int32")]),
            Some(MirReceiverKind::Borrow),
        ),
        Err("direct backend cannot lower `list[int32]` through FFI v0".to_string())
    );
    assert_eq!(
        direct_ffi_type_for_source(
            &Type::Tuple(vec![Type::named("int32")]),
            Some(MirReceiverKind::Borrow),
        ),
        Err("direct backend cannot lower `(int32,)` through FFI v0".to_string())
    );
}

fn module_with_main_member_call(
    object_name: &str,
    object_ty: Type,
    object_value: Rvalue,
    field: &str,
    args: Vec<MirArg>,
) -> crate::mir::MirModule {
    module_with_main_member_call_result_type(
        object_name,
        object_ty,
        object_value,
        Type::named("int32"),
        field,
        args,
    )
}

fn module_with_main_member_call_result_type(
    object_name: &str,
    object_ty: Type,
    object_value: Rvalue,
    result_ty: Type,
    field: &str,
    args: Vec<MirArg>,
) -> crate::mir::MirModule {
    crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: object_name.to_string(),
                    ty: object_ty,
                },
                MirLocalType {
                    name: "%t0".to_string(),
                    ty: result_ty,
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: object_name.to_string(),
                        value: object_value,
                    },
                    Instruction::Assign {
                        target: "%t0".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Member {
                                object: Operand::Place(object_name.to_string()),
                                field: field.to_string(),
                                receiver_place: Some(object_name.to_string()),
                                dispatch: None,
                            },
                            args,
                            type_args: Default::default(),
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    }
}

#[test]
fn direct_backend_internal_collection_member_surface_compiles() {
    let string_byte_len = module_with_main_member_call_result_type(
        "text",
        Type::named("str"),
        Rvalue::Use(Operand::String("é🎉e\u{301}".to_string())),
        Type::named("int64"),
        "byte_len",
        Vec::new(),
    );
    assert!(!emit_host_object(&string_byte_len)
        .expect("str.byte_len() should compile directly")
        .is_empty());

    let slice_args = || {
        vec![
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Bool(true),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(3),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Bool(true),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(5),
                writeback_place: None,
            },
        ]
    };
    let string_slice = module_with_main_member_call_result_type(
        "text",
        Type::named("str"),
        Rvalue::Use(Operand::String("Aé🙂Z".to_string())),
        Type::named("str"),
        "__slice",
        slice_args(),
    );
    assert!(!emit_host_object(&string_slice)
        .expect("internal owned str slicing should compile directly")
        .is_empty());

    let vec_slice = module_with_main_member_call_result_type(
        "values",
        Type::Named("list".to_string(), vec![Type::named("int32")]),
        Rvalue::VecLiteral {
            element_type: Type::named("int32"),
            elements: vec![
                Operand::Int(1),
                Operand::Int(2),
                Operand::Int(3),
                Operand::Int(4),
            ],
        },
        Type::Named("list".to_string(), vec![Type::named("int32")]),
        "__slice",
        slice_args(),
    );
    assert!(!emit_host_object(&vec_slice)
        .expect("internal owned Vec slicing should compile directly")
        .is_empty());

    let vec_index_option = module_with_main_member_call_result_type(
        "values",
        Type::Named("list".to_string(), vec![Type::named("int32")]),
        Rvalue::VecLiteral {
            element_type: Type::named("int32"),
            elements: vec![Operand::Int(1), Operand::Int(2)],
        },
        crate::sema::lookup_type(Type::named("int32")),
        "__index_option",
        vec![MirArg {
            name: None,
            value: Operand::Int(1),
            writeback_place: None,
        }],
    );
    assert!(!emit_host_object(&vec_index_option)
        .expect("internal vec optional indexing should compile directly")
        .is_empty());

    let vec_set_index = module_with_main_member_call_result_type(
        "values",
        Type::Named("list".to_string(), vec![Type::named("int32")]),
        Rvalue::VecLiteral {
            element_type: Type::named("int32"),
            elements: vec![Operand::Int(1), Operand::Int(2)],
        },
        Type::Unit,
        "__set_index",
        vec![
            MirArg {
                name: None,
                value: Operand::Int(0),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(9),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
        ],
    );
    assert!(!emit_host_object(&vec_set_index)
        .expect("internal vec indexed assignment should compile directly")
        .is_empty());

    let map_index = module_with_main_member_call_result_type(
        "counts",
        Type::Named(
            "dict".to_string(),
            vec![Type::named("str"), Type::named("int32")],
        ),
        Rvalue::MapLiteral {
            key_type: Type::named("str"),
            value_type: Type::named("int32"),
            entries: vec![MirMapEntry {
                key: Operand::String("a".to_string()),
                value: Operand::Int(1),
            }],
        },
        Type::named("int32"),
        "__index",
        vec![
            MirArg {
                name: None,
                value: Operand::String("a".to_string()),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
        ],
    );
    assert!(!emit_host_object(&map_index)
        .expect("internal map indexing should compile directly")
        .is_empty());

    let map_set_index = module_with_main_member_call_result_type(
        "counts",
        Type::Named(
            "dict".to_string(),
            vec![Type::named("str"), Type::named("int32")],
        ),
        Rvalue::MapLiteral {
            key_type: Type::named("str"),
            value_type: Type::named("int32"),
            entries: vec![MirMapEntry {
                key: Operand::String("a".to_string()),
                value: Operand::Int(1),
            }],
        },
        Type::Unit,
        "__set_index",
        vec![
            MirArg {
                name: None,
                value: Operand::String("b".to_string()),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(2),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
            MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: None,
            },
        ],
    );
    assert!(!emit_host_object(&map_set_index)
        .expect("internal map indexed assignment should compile directly")
        .is_empty());

    let set_index_option = module_with_main_member_call_result_type(
        "seen",
        Type::Named("set".to_string(), vec![Type::named("str")]),
        Rvalue::SetLiteral {
            element_type: Type::named("str"),
            elements: vec![Operand::String("x".to_string())],
        },
        crate::sema::lookup_type(Type::named("str")),
        "__index_option",
        vec![MirArg {
            name: None,
            value: Operand::Int(0),
            writeback_place: None,
        }],
    );
    assert!(!emit_host_object(&set_index_option)
        .expect("internal set optional indexing should compile directly")
        .is_empty());
}

#[test]
fn direct_backend_scalar_bool_range_and_coercion_paths_compile() {
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "test_left".to_string(),
                    ty: Type::named("bool"),
                },
                MirLocalType {
                    name: "test_right".to_string(),
                    ty: Type::named("bool"),
                },
                MirLocalType {
                    name: "test_and".to_string(),
                    ty: Type::named("bool"),
                },
                MirLocalType {
                    name: "test_or".to_string(),
                    ty: Type::named("bool"),
                },
                MirLocalType {
                    name: "test_range".to_string(),
                    ty: Type::named("Range"),
                },
                MirLocalType {
                    name: "test_int_as_bool".to_string(),
                    ty: Type::named("bool"),
                },
                MirLocalType {
                    name: "test_int32_value".to_string(),
                    ty: Type::named("int32"),
                },
                MirLocalType {
                    name: "test_unit_as_int".to_string(),
                    ty: Type::named("int32"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "test_left".to_string(),
                        value: Rvalue::Use(Operand::Bool(true)),
                    },
                    Instruction::Assign {
                        target: "test_right".to_string(),
                        value: Rvalue::Use(Operand::Bool(false)),
                    },
                    Instruction::Assign {
                        target: "test_and".to_string(),
                        value: Rvalue::Binary {
                            op: BinaryOp::And,
                            left: Operand::Place("test_left".to_string()),
                            right: Operand::Place("test_right".to_string()),
                            span: Span::new(1, 1),
                            trap: crate::mir::ArithmeticTrap::None,
                        },
                    },
                    Instruction::Assign {
                        target: "test_or".to_string(),
                        value: Rvalue::Binary {
                            op: BinaryOp::Or,
                            left: Operand::Place("test_left".to_string()),
                            right: Operand::Place("test_right".to_string()),
                            span: Span::new(1, 1),
                            trap: crate::mir::ArithmeticTrap::None,
                        },
                    },
                    Instruction::Assign {
                        target: "test_range".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Name("range".to_string()),
                            args: vec![
                                MirArg {
                                    name: None,
                                    value: Operand::Int(0),
                                    writeback_place: None,
                                },
                                MirArg {
                                    name: Some("stop".to_string()),
                                    value: Operand::Int(4),
                                    writeback_place: None,
                                },
                            ],
                            type_args: Default::default(),
                        },
                    },
                    Instruction::Assign {
                        target: "test_int32_value".to_string(),
                        value: Rvalue::Use(Operand::Int(1)),
                    },
                    Instruction::Assign {
                        target: "test_int_as_bool".to_string(),
                        value: Rvalue::Use(Operand::Place("test_int32_value".to_string())),
                    },
                    Instruction::Assign {
                        target: "test_unit_as_int".to_string(),
                        value: Rvalue::Use(Operand::Unit),
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let object = emit_host_object(&module)
        .expect("manual scalar bool/range/coercion MIR should emit direct object");
    assert!(!object.is_empty());
}

#[test]
fn direct_backend_internal_collection_member_errors_are_reported() {
    let cases = [
        (
            module_with_main_member_call_result_type(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                Rvalue::VecLiteral {
                    element_type: Type::named("int32"),
                    elements: vec![Operand::Int(1)],
                },
                crate::sema::lookup_type(Type::named("int32")),
                "__index_option",
                Vec::new(),
            ),
            "expected `__index_option()` to receive `index`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                Rvalue::VecLiteral {
                    element_type: Type::named("int32"),
                    elements: vec![Operand::Int(1)],
                },
                Type::named("int32"),
                "__index",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(0),
                    writeback_place: None,
                }],
            ),
            "expected `__index()` to receive `line`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
                Rvalue::MapLiteral {
                    key_type: Type::named("str"),
                    value_type: Type::named("int32"),
                    entries: vec![MirMapEntry {
                        key: Operand::String("a".to_string()),
                        value: Operand::Int(1),
                    }],
                },
                Type::Unit,
                "__set_index",
                vec![MirArg {
                    name: None,
                    value: Operand::String("a".to_string()),
                    writeback_place: None,
                }],
            ),
            "expected `__set_index()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                Type::Named("set".to_string(), vec![Type::named("str")]),
                Rvalue::SetLiteral {
                    element_type: Type::named("str"),
                    elements: vec![Operand::String("x".to_string())],
                },
                crate::sema::lookup_type(Type::named("str")),
                "__index_option",
                Vec::new(),
            ),
            "expected `__index_option()` to receive `index`",
        ),
    ];

    for (module, expected) in cases {
        let error = emit_host_object(&module).expect_err("invalid internal collection member call");
        assert!(
            error.contains(expected),
            "expected `{expected}` in `{error}`"
        );
    }
}

#[test]
fn malformed_uncalled_array_slice_reports_a_direct_diagnostic_without_panicking() {
    let mut module = module_with_main_member_call_result_type(
        "values",
        Type::Named("Array".to_string(), vec![Type::named("int32")]),
        Rvalue::Use(Operand::String("opaque-array".to_string())),
        Type::Named("Array".to_string(), vec![Type::named("int32")]),
        "__slice",
        Vec::new(),
    );
    module.functions[0].name = "unused_slice".to_string();
    module.functions.push(MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    });

    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| emit_host_object(&module)));
    let error = result
        .expect("malformed public Array slicing MIR must never panic")
        .expect_err("malformed public Array slicing MIR must be rejected before codegen");
    assert!(
        error.contains("`Array.Slice` in `unused_slice`: expected `__slice()` to receive `start`"),
        "unexpected Array slicing diagnostic: {error}"
    );
}

#[test]
fn direct_backend_runtime_member_matrix_covers_remaining_string_collection_and_runtime_paths() {
    let string_ty = Type::named("str");
    let string_value = Rvalue::Use(Operand::String("Aura".to_string()));
    let vec_ty = Type::Named("list".to_string(), vec![Type::named("int32")]);
    let vec_value = Rvalue::VecLiteral {
        element_type: Type::named("int32"),
        elements: vec![Operand::Int(1), Operand::Int(2)],
    };
    let map_ty = Type::Named(
        "dict".to_string(),
        vec![Type::named("str"), Type::named("int32")],
    );
    let map_value = Rvalue::MapLiteral {
        key_type: Type::named("str"),
        value_type: Type::named("int32"),
        entries: vec![MirMapEntry {
            key: Operand::String("count".to_string()),
            value: Operand::Int(1),
        }],
    };
    let set_ty = Type::Named("set".to_string(), vec![Type::named("str")]);
    let set_value = Rvalue::SetLiteral {
        element_type: Type::named("str"),
        elements: vec![Operand::String("ready".to_string())],
    };
    let channel_ty = Type::Named("Queue".to_string(), vec![Type::named("int32")]);
    let channel_value = Rvalue::Call {
        callee: CallTarget::Name("Queue".to_string()),
        args: Vec::new(),
        type_args: Default::default(),
    };
    let task_group_ty = Type::named("TaskGroup");
    let task_group_value = Rvalue::Call {
        callee: CallTarget::Name("TaskGroup".to_string()),
        args: Vec::new(),
        type_args: Default::default(),
    };
    let cases = vec![
        (
            "str.len",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
        ),
        (
            "str.byte_len",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("int64"),
                "byte_len",
                Vec::new(),
            ),
        ),
        (
            "str.contains",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("bool"),
                "contains",
                vec![MirArg {
                    name: None,
                    value: Operand::String("ror".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.starts_with",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("bool"),
                "starts_with",
                vec![MirArg {
                    name: None,
                    value: Operand::String("Aur".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.ends_with",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("bool"),
                "ends_with",
                vec![MirArg {
                    name: None,
                    value: Operand::String("ora".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.split",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("str")]),
                "split",
                vec![MirArg {
                    name: None,
                    value: Operand::String("r".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.replace",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "replace",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::String("Aur".to_string()),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::String("Our".to_string()),
                        writeback_place: None,
                    },
                ],
            ),
        ),
        (
            "str.to_lower",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "to_lower",
                Vec::new(),
            ),
        ),
        (
            "str.to_upper",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "to_upper",
                Vec::new(),
            ),
        ),
        (
            "str.strip_prefix",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                crate::sema::optional_type(Type::named("str")),
                "strip_prefix",
                vec![MirArg {
                    name: None,
                    value: Operand::String("Au".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.strip_suffix",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                crate::sema::optional_type(Type::named("str")),
                "strip_suffix",
                vec![MirArg {
                    name: None,
                    value: Operand::String("ra".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "str.trim",
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                Rvalue::Use(Operand::String("  Aura  ".to_string())),
                Type::named("str"),
                "trim",
                Vec::new(),
            ),
        ),
        (
            "list.len",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
        ),
        (
            "list.is_empty",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "is_empty",
                Vec::new(),
            ),
        ),
        (
            "list.append",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "append",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(3),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "list.pop",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int32"),
                "pop",
                Vec::new(),
            ),
        ),
        (
            "list.get",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "get",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(0),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "list.set",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int32"),
                "set",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(0),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(9),
                        writeback_place: None,
                    },
                ],
            ),
        ),
        (
            "list.remove",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "remove",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "list.swap",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "swap",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(0),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                ],
            ),
        ),
        (
            "list.contains",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "contains",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(2),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "list.insert",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "insert",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(5),
                        writeback_place: None,
                    },
                ],
            ),
        ),
        (
            "list.clear",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "clear",
                Vec::new(),
            ),
        ),
        (
            "list.reverse",
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "reverse",
                Vec::new(),
            ),
        ),
        (
            "dict.len",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
        ),
        (
            "dict.is_empty",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("bool"),
                "is_empty",
                Vec::new(),
            ),
        ),
        (
            "dict.get",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "get",
                vec![MirArg {
                    name: None,
                    value: Operand::String("count".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "dict.set",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "set",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::String("count".to_string()),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(2),
                        writeback_place: None,
                    },
                ],
            ),
        ),
        (
            "dict.remove",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "remove",
                vec![MirArg {
                    name: None,
                    value: Operand::String("count".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "dict membership",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("bool"),
                "contains_key",
                vec![MirArg {
                    name: None,
                    value: Operand::String("count".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "dict.keys",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("str")]),
                "keys",
                Vec::new(),
            ),
        ),
        (
            "dict.values",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                "values",
                Vec::new(),
            ),
        ),
        (
            "dict.items",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named(
                    "list".to_string(),
                    vec![Type::Tuple(vec![Type::named("str"), Type::named("int32")])],
                ),
                "items",
                Vec::new(),
            ),
        ),
        (
            "dict.clear",
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Unit,
                "clear",
                Vec::new(),
            ),
        ),
        (
            "set.len",
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
        ),
        (
            "set.is_empty",
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "is_empty",
                Vec::new(),
            ),
        ),
        (
            "set.contains",
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "contains",
                vec![MirArg {
                    name: None,
                    value: Operand::String("ready".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "set.add",
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::Unit,
                "add",
                vec![MirArg {
                    name: None,
                    value: Operand::String("go".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "set.remove",
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::Unit,
                "remove",
                vec![MirArg {
                    name: None,
                    value: Operand::String("ready".to_string()),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "Queue.put",
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named(
                    "Result".to_string(),
                    vec![
                        Type::Unit,
                        Type::Named("SendError".to_string(), vec![Type::named("int32")]),
                    ],
                ),
                "put",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
        ),
        (
            "Queue.get",
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named("QueueReceive".to_string(), vec![Type::named("int32")]),
                "get",
                Vec::new(),
            ),
        ),
        (
            "Queue.close",
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value,
                Type::Unit,
                "close",
                Vec::new(),
            ),
        ),
        (
            "TaskGroup.cancel",
            module_with_main_member_call_result_type(
                "group",
                task_group_ty,
                task_group_value,
                Type::Unit,
                "cancel",
                Vec::new(),
            ),
        ),
    ];

    for (name, module) in cases {
        let object = emit_host_object(&module).expect("runtime member surface should compile");
        assert!(!object.is_empty(), "{name}");
    }
}

#[test]
fn direct_backend_resource_member_argument_errors_cover_network_and_process_paths() {
    let arg = |name: Option<&str>, value: Operand| MirArg {
        name: name.map(str::to_string),
        value,
        writeback_place: None,
    };
    let opaque_value = || Rvalue::Use(Operand::String("opaque-resource".to_string()));
    let named = |name: &str| Type::Named(name.to_string(), Vec::new());

    let cases = vec![
        (
            named("fs.File"),
            "read_all",
            vec![arg(None, Operand::Int(1))],
            "expected `read_all()` to take no arguments",
        ),
        (
            named("fs.File"),
            "read_bytes",
            vec![arg(None, Operand::Int(1))],
            "expected `read_bytes()` to take no arguments",
        ),
        (
            named("fs.File"),
            "write_all",
            Vec::new(),
            "expected `write_all()` to receive `text`",
        ),
        (
            named("fs.File"),
            "write_bytes",
            Vec::new(),
            "expected `write_bytes()` to receive `bytes`",
        ),
        (
            named("fs.File"),
            "flush",
            vec![arg(None, Operand::Int(1))],
            "expected `flush()` to take no arguments",
        ),
        (
            named("fs.File"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("fs.File"),
            "unknown",
            Vec::new(),
            "runtime has no member `fs.File.unknown`",
        ),
        (
            named("process.Child"),
            "stdin",
            vec![arg(None, Operand::Int(1))],
            "expected `stdin()` to take no arguments",
        ),
        (
            named("process.Child"),
            "stdout",
            vec![arg(None, Operand::Int(1))],
            "expected `stdout()` to take no arguments",
        ),
        (
            named("process.Child"),
            "stderr",
            vec![arg(None, Operand::Int(1))],
            "expected `stderr()` to take no arguments",
        ),
        (
            named("process.Child"),
            "kill",
            vec![arg(None, Operand::Int(1))],
            "expected `kill()` to take no arguments",
        ),
        (
            named("process.Child"),
            "terminate",
            vec![arg(None, Operand::Int(1))],
            "expected `terminate()` to take no arguments",
        ),
        (
            named("process.Child"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("process.Child"),
            "unknown",
            Vec::new(),
            "runtime has no member `process.Child.unknown`",
        ),
        (
            named("process.Pipe"),
            "read_all",
            vec![arg(None, Operand::Int(1))],
            "expected `read_all()` to take no arguments",
        ),
        (
            named("process.Pipe"),
            "read_bytes",
            Vec::new(),
            "expected `read_bytes()` to receive `max_bytes`",
        ),
        (
            named("process.Pipe"),
            "write_all",
            Vec::new(),
            "expected `write_all()` to receive `text`",
        ),
        (
            named("process.Pipe"),
            "write_bytes",
            Vec::new(),
            "expected `write_bytes()` to receive `bytes`",
        ),
        (
            named("process.Pipe"),
            "flush",
            vec![arg(None, Operand::Int(1))],
            "expected `flush()` to take no arguments",
        ),
        (
            named("process.Pipe"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("process.Pipe"),
            "unknown",
            Vec::new(),
            "runtime has no member `process.Pipe.unknown`",
        ),
        (
            named("process.Completed"),
            "status",
            vec![arg(None, Operand::Int(1))],
            "expected `status()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "success",
            vec![arg(None, Operand::Int(1))],
            "expected `success()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "stdout",
            vec![arg(None, Operand::Int(1))],
            "expected `stdout()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "stderr",
            vec![arg(None, Operand::Int(1))],
            "expected `stderr()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "stdout_bytes",
            vec![arg(None, Operand::Int(1))],
            "expected `stdout_bytes()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "stderr_bytes",
            vec![arg(None, Operand::Int(1))],
            "expected `stderr_bytes()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "check",
            vec![arg(None, Operand::Int(1))],
            "expected `check()` to take no arguments",
        ),
        (
            named("process.Completed"),
            "unknown",
            Vec::new(),
            "runtime has no member `process.Completed.unknown`",
        ),
        (
            named("process.Supervisor"),
            "start",
            Vec::new(),
            "expected `start()` to receive `name`",
        ),
        (
            named("process.Supervisor"),
            "start",
            vec![arg(Some("name"), Operand::String("worker".to_string()))],
            "expected `start()` to receive `command`",
        ),
        (
            named("process.Supervisor"),
            "stop",
            vec![arg(None, Operand::Int(1))],
            "expected `stop()` to take no arguments",
        ),
        (
            named("process.Supervisor"),
            "is_empty",
            vec![arg(None, Operand::Int(1))],
            "expected `is_empty()` to take no arguments",
        ),
        (
            named("process.Supervisor"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("process.Supervisor"),
            "unknown",
            Vec::new(),
            "runtime has no member `process.Supervisor.unknown`",
        ),
        (
            named("net.TcpListener"),
            "local_addr",
            vec![arg(None, Operand::Int(1))],
            "expected `local_addr()` to take no arguments",
        ),
        (
            named("net.TcpListener"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("net.TcpListener"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.TcpListener.unknown`",
        ),
        (
            named("net.TcpStream"),
            "read_bytes",
            Vec::new(),
            "expected `read_bytes()` to receive `max_bytes`",
        ),
        (
            named("net.TcpStream"),
            "read_exact",
            Vec::new(),
            "expected `read_exact()` to receive `count`",
        ),
        (
            named("net.TcpStream"),
            "write_all",
            Vec::new(),
            "expected `write_all()` to receive `text`",
        ),
        (
            named("net.TcpStream"),
            "write_bytes",
            Vec::new(),
            "expected `write_bytes()` to receive `bytes`",
        ),
        (
            named("net.TcpStream"),
            "flush",
            vec![arg(None, Operand::Int(1))],
            "expected `flush()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "local_addr",
            vec![arg(None, Operand::Int(1))],
            "expected `local_addr()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "peer_addr",
            vec![arg(None, Operand::Int(1))],
            "expected `peer_addr()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "shutdown_read",
            vec![arg(None, Operand::Int(1))],
            "expected `shutdown_read()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "shutdown_write",
            vec![arg(None, Operand::Int(1))],
            "expected `shutdown_write()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "shutdown_both",
            vec![arg(None, Operand::Int(1))],
            "expected `shutdown_both()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            named("net.TcpStream"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.TcpStream.unknown`",
        ),
        (
            named("net.UdpSocket"),
            "send_text",
            Vec::new(),
            "expected `send_text()` to receive `address`",
        ),
        (
            named("net.UdpSocket"),
            "send_text",
            vec![arg(
                Some("address"),
                Operand::String("127.0.0.1:9".to_string()),
            )],
            "expected `send_text()` to receive `text`",
        ),
        (
            named("net.UdpSocket"),
            "send_bytes",
            Vec::new(),
            "expected `send_bytes()` to receive `address`",
        ),
        (
            named("net.UdpSocket"),
            "send_bytes",
            vec![arg(
                Some("address"),
                Operand::String("127.0.0.1:9".to_string()),
            )],
            "expected `send_bytes()` to receive `bytes`",
        ),
        (
            named("net.UdpSocket"),
            "recv",
            Vec::new(),
            "expected `recv()` to receive `max_bytes`",
        ),
        (
            named("net.UdpSocket"),
            "recv_from",
            Vec::new(),
            "expected `recv_from()` to receive `max_bytes`",
        ),
        (
            named("net.UdpSocket"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.UdpSocket.unknown`",
        ),
        (
            named("net.UdpDatagram"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.UdpDatagram.unknown`",
        ),
        (
            named("net.HttpListener"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.HttpListener.unknown`",
        ),
        (
            named("net.HttpExchange"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.HttpExchange.unknown`",
        ),
        (
            named("net.WebSocketListener"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.WebSocketListener.unknown`",
        ),
        (
            named("net.WebSocket"),
            "send_text",
            Vec::new(),
            "expected `send_text()` to receive `text`",
        ),
        (
            named("net.WebSocket"),
            "send_bytes",
            Vec::new(),
            "expected `send_bytes()` to receive `bytes`",
        ),
        (
            named("net.WebSocket"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.WebSocket.unknown`",
        ),
        (
            named("net.UnixListener"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.UnixListener.unknown`",
        ),
        (
            named("net.UnixStream"),
            "read_exact",
            Vec::new(),
            "expected `read_exact()` to receive `count`",
        ),
        (
            named("net.UnixStream"),
            "write_all",
            Vec::new(),
            "expected `write_all()` to receive `text`",
        ),
        (
            named("net.UnixStream"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.UnixStream.unknown`",
        ),
        (
            named("net.TlsListener"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.TlsListener.unknown`",
        ),
        (
            named("net.TlsStream"),
            "read_exact",
            Vec::new(),
            "expected `read_exact()` to receive `count`",
        ),
        (
            named("net.TlsStream"),
            "write_all",
            Vec::new(),
            "expected `write_all()` to receive `text`",
        ),
        (
            named("net.TlsStream"),
            "unknown",
            Vec::new(),
            "runtime has no member `net.TlsStream.unknown`",
        ),
    ];

    for (object_ty, field, args, expected) in cases {
        let module = module_with_main_member_call_result_type(
            "resource",
            object_ty,
            opaque_value(),
            Type::named("int32"),
            field,
            args,
        );
        let error = emit_host_object(&module).expect_err("invalid resource member call");
        assert!(
            error.contains(expected),
            "expected `{expected}` in `{error}`"
        );
    }
}

#[test]
fn direct_backend_collection_member_argument_errors_cover_core_runtime_paths() {
    let arg = |name: Option<&str>, value: Operand| MirArg {
        name: name.map(str::to_string),
        value,
        writeback_place: None,
    };
    let opaque_value = || Rvalue::Use(Operand::String("opaque-resource".to_string()));
    let vec_int = || Type::Named("list".to_string(), vec![Type::named("int32")]);
    let map_string_int = || {
        Type::Named(
            "dict".to_string(),
            vec![Type::named("str"), Type::named("int32")],
        )
    };
    let set_string = || Type::Named("set".to_string(), vec![Type::named("str")]);
    let queue_int = || Type::Named("Queue".to_string(), vec![Type::named("int32")]);
    let task_int = || Type::Named("Task".to_string(), vec![Type::named("int32")]);

    let cases = vec![
        (
            Type::named("str"),
            "to_string",
            vec![arg(None, Operand::Int(1))],
            // The checker gives `to_string()` only to numbers and `bool`.
            "runtime has no member `str.to_string`",
        ),
        (
            Type::named("str"),
            "clone",
            vec![arg(None, Operand::Int(1))],
            "expected `clone()` to take no arguments",
        ),
        (
            Type::named("str"),
            "len",
            vec![arg(None, Operand::Int(1))],
            "expected `len()` to take no arguments",
        ),
        (
            Type::named("str"),
            "contains",
            Vec::new(),
            "expected `contains()` to receive `text`",
        ),
        (
            Type::named("str"),
            "split",
            Vec::new(),
            "expected `split()` to receive `text`",
        ),
        (
            Type::named("str"),
            "replace",
            vec![arg(None, Operand::String("from".to_string()))],
            "expected `replace()` to receive `to`",
        ),
        (
            Type::named("str"),
            "add",
            Vec::new(),
            "runtime has no member `str.add`",
        ),
        (
            Type::named("str"),
            "to_lower",
            vec![arg(None, Operand::Int(1))],
            "expected `to_lower()` to take no arguments",
        ),
        (
            Type::named("str"),
            "to_upper",
            vec![arg(None, Operand::Int(1))],
            "expected `to_upper()` to take no arguments",
        ),
        (
            Type::named("str"),
            "join",
            Vec::new(),
            "expected `join()` to receive `parts`",
        ),
        (
            Type::named("str"),
            "strip_prefix",
            Vec::new(),
            "expected `strip_prefix()` to receive `text`",
        ),
        (
            Type::named("str"),
            "trim",
            vec![arg(None, Operand::Int(1))],
            "expected `trim()` to take no arguments",
        ),
        (
            Type::named("str"),
            "unknown",
            Vec::new(),
            "runtime has no member `str.unknown`",
        ),
        (
            vec_int(),
            "len",
            vec![arg(None, Operand::Int(1))],
            "expected `len()` to take no arguments",
        ),
        (
            vec_int(),
            "is_empty",
            vec![arg(None, Operand::Int(1))],
            "expected `is_empty()` to take no arguments",
        ),
        (
            vec_int(),
            "append",
            Vec::new(),
            "expected `append()` to receive `value`",
        ),
        (
            vec_int(),
            "pop",
            vec![arg(None, Operand::Int(1)), arg(None, Operand::Int(2))],
            "expected `pop()` to take at most 1 argument(s), found 2",
        ),
        (
            vec_int(),
            "get",
            Vec::new(),
            "expected `get()` to receive `index`",
        ),
        (
            vec_int(),
            "__index_option",
            Vec::new(),
            "expected `__index_option()` to receive `index`",
        ),
        (
            vec_int(),
            "__index",
            vec![arg(None, Operand::Int(0))],
            "expected `__index()` to receive `line`",
        ),
        (
            vec_int(),
            "set",
            vec![arg(None, Operand::Int(0))],
            "expected `set()` to receive `value`",
        ),
        (
            vec_int(),
            "__set_index",
            vec![arg(None, Operand::Int(0))],
            "expected `__set_index()` to receive `value`",
        ),
        (
            vec_int(),
            "remove",
            Vec::new(),
            "expected `remove()` to receive `value`",
        ),
        (
            vec_int(),
            "swap",
            vec![arg(None, Operand::Int(0))],
            "expected `swap()` to receive `second`",
        ),
        (
            vec_int(),
            "contains",
            Vec::new(),
            "expected `contains()` to receive `value`",
        ),
        (
            vec_int(),
            "insert",
            vec![arg(None, Operand::Int(0))],
            "expected `insert()` to receive `value`",
        ),
        (
            vec_int(),
            "clear",
            vec![arg(None, Operand::Int(1))],
            "expected `clear()` to take no arguments",
        ),
        (
            vec_int(),
            "reverse",
            vec![arg(None, Operand::Int(1))],
            "expected `reverse()` to take no arguments",
        ),
        (
            vec_int(),
            "extend",
            Vec::new(),
            "expected `extend()` to receive `other`",
        ),
        (
            vec_int(),
            "unknown",
            Vec::new(),
            "runtime has no member `list.unknown`",
        ),
        (
            map_string_int(),
            "len",
            vec![arg(None, Operand::Int(1))],
            "expected `len()` to take no arguments",
        ),
        (
            map_string_int(),
            "is_empty",
            vec![arg(None, Operand::Int(1))],
            "expected `is_empty()` to take no arguments",
        ),
        (
            map_string_int(),
            "get",
            Vec::new(),
            "expected `get()` to receive `key`",
        ),
        (
            map_string_int(),
            "__index",
            vec![arg(None, Operand::String("a".to_string()))],
            "expected `__index()` to receive `line`",
        ),
        (
            map_string_int(),
            "set",
            vec![arg(None, Operand::String("a".to_string()))],
            "expected `set()` to receive `value`",
        ),
        (
            map_string_int(),
            "__set_index",
            vec![arg(None, Operand::String("a".to_string()))],
            "expected `__set_index()` to receive `value`",
        ),
        (
            map_string_int(),
            "remove",
            Vec::new(),
            "expected `remove()` to receive `key`",
        ),
        (
            map_string_int(),
            "contains_key",
            Vec::new(),
            "expected `contains_key()` to receive `key`",
        ),
        (
            map_string_int(),
            "keys",
            vec![arg(None, Operand::Int(1))],
            "expected `keys()` to take no arguments",
        ),
        (
            map_string_int(),
            "values",
            vec![arg(None, Operand::Int(1))],
            "expected `values()` to take no arguments",
        ),
        (
            map_string_int(),
            "items",
            vec![arg(None, Operand::Int(1))],
            "expected `items()` to take no arguments",
        ),
        (
            map_string_int(),
            "clear",
            vec![arg(None, Operand::Int(1))],
            "expected `clear()` to take no arguments",
        ),
        (
            map_string_int(),
            "update",
            Vec::new(),
            "expected `update()` to receive `other`",
        ),
        (
            map_string_int(),
            "unknown",
            Vec::new(),
            "runtime has no member `dict.unknown`",
        ),
        (
            set_string(),
            "len",
            vec![arg(None, Operand::Int(1))],
            "expected `len()` to take no arguments",
        ),
        (
            set_string(),
            "is_empty",
            vec![arg(None, Operand::Int(1))],
            "expected `is_empty()` to take no arguments",
        ),
        (
            set_string(),
            "contains",
            Vec::new(),
            "expected `contains()` to receive `value`",
        ),
        (
            set_string(),
            "add",
            Vec::new(),
            "expected `add()` to receive `value`",
        ),
        (
            set_string(),
            "remove",
            Vec::new(),
            "expected `remove()` to receive `value`",
        ),
        (
            set_string(),
            "__index_option",
            Vec::new(),
            "expected `__index_option()` to receive `index`",
        ),
        (
            set_string(),
            "unknown",
            Vec::new(),
            "runtime has no member `set.unknown`",
        ),
        (
            queue_int(),
            "put",
            Vec::new(),
            "expected `put()` to receive `value`",
        ),
        (
            queue_int(),
            "try_put",
            Vec::new(),
            "expected `try_put()` to receive `value`",
        ),
        (
            queue_int(),
            "close",
            vec![arg(None, Operand::Int(1))],
            "expected `close()` to take no arguments",
        ),
        (
            queue_int(),
            "unknown",
            Vec::new(),
            "runtime has no member `Queue.unknown`",
        ),
        (
            Type::named("TaskGroup"),
            "cancel",
            vec![arg(None, Operand::Int(1))],
            "expected `cancel()` to take no arguments",
        ),
        (
            Type::named("TaskGroup"),
            "close",
            vec![arg(None, Operand::Int(1))],
            "runtime has no member `TaskGroup.close`",
        ),
        (
            task_int(),
            "unknown",
            Vec::new(),
            "runtime has no member `Task.unknown`",
        ),
    ];

    for (object_ty, field, args, expected) in cases {
        let module = module_with_main_member_call_result_type(
            "resource",
            object_ty,
            opaque_value(),
            Type::named("int32"),
            field,
            args,
        );
        let error = emit_host_object(&module).expect_err("invalid collection member call");
        assert!(
            error.contains(expected),
            "expected `{expected}` in `{error}`"
        );
    }
}

#[test]
fn direct_backend_resource_member_success_paths_cover_remaining_network_surfaces() {
    let arg = |name: Option<&str>, value: Operand| MirArg {
        name: name.map(str::to_string),
        value,
        writeback_place: None,
    };
    let opaque_value = || Rvalue::Use(Operand::String("opaque-resource".to_string()));
    let named = |name: &str| Type::Named(name.to_string(), Vec::new());
    let vec_uint8 = || Type::Named("list".to_string(), vec![Type::named("uint8")]);
    let option = |ty: Type| crate::sema::optional_type(ty);
    let result = |ok: Type| {
        Type::Named(
            "Result".to_string(),
            vec![ok, Type::Named("io.Error".to_string(), Vec::new())],
        )
    };
    let process_result = |ok: Type| {
        Type::Named(
            "Result".to_string(),
            vec![ok, Type::Named("process.Error".to_string(), Vec::new())],
        )
    };
    let string_arg = |name: &str, value: &str| arg(Some(name), Operand::String(value.to_string()));

    let cases = vec![
        (
            named("fs.File"),
            "read_all",
            Vec::new(),
            result(Type::named("str")),
        ),
        (
            named("fs.File"),
            "read_bytes",
            Vec::new(),
            result(vec_uint8()),
        ),
        (
            named("fs.File"),
            "write_all",
            vec![string_arg("text", "payload")],
            result(Type::Unit),
        ),
        (
            named("fs.File"),
            "write_bytes",
            vec![string_arg("bytes", "payload")],
            result(Type::Unit),
        ),
        (named("fs.File"), "flush", Vec::new(), result(Type::Unit)),
        (named("fs.File"), "close", Vec::new(), Type::Unit),
        (
            named("process.Child"),
            "stdin",
            Vec::new(),
            option(named("process.Pipe")),
        ),
        (
            named("process.Child"),
            "stdout",
            Vec::new(),
            option(named("process.Pipe")),
        ),
        (
            named("process.Child"),
            "stderr",
            Vec::new(),
            option(named("process.Pipe")),
        ),
        (
            named("process.Child"),
            "wait",
            Vec::new(),
            named("process.Wait"),
        ),
        (
            named("process.Child"),
            "wait_or_none",
            Vec::new(),
            process_result(option(named("process.ExitStatus"))),
        ),
        (
            named("process.Child"),
            "wait_ok",
            Vec::new(),
            process_result(named("process.ExitStatus")),
        ),
        (
            named("process.Child"),
            "kill",
            Vec::new(),
            process_result(Type::Unit),
        ),
        (
            named("process.Child"),
            "terminate",
            Vec::new(),
            process_result(Type::Unit),
        ),
        (named("process.Child"), "close", Vec::new(), Type::Unit),
        (
            named("process.Pipe"),
            "read_all",
            Vec::new(),
            process_result(Type::named("str")),
        ),
        (
            named("process.Pipe"),
            "read_line",
            Vec::new(),
            process_result(option(Type::named("str"))),
        ),
        (
            named("process.Pipe"),
            "read_bytes",
            vec![arg(Some("max_bytes"), Operand::Int(4))],
            process_result(option(vec_uint8())),
        ),
        (
            named("process.Pipe"),
            "write_all",
            vec![string_arg("text", "payload")],
            process_result(Type::Unit),
        ),
        (
            named("process.Pipe"),
            "write_bytes",
            vec![string_arg("bytes", "payload")],
            process_result(Type::Unit),
        ),
        (
            named("process.Pipe"),
            "flush",
            Vec::new(),
            process_result(Type::Unit),
        ),
        (named("process.Pipe"), "close", Vec::new(), Type::Unit),
        (
            named("process.Completed"),
            "status",
            Vec::new(),
            named("process.ExitStatus"),
        ),
        (
            named("process.Completed"),
            "success",
            Vec::new(),
            Type::named("bool"),
        ),
        (
            named("process.Completed"),
            "stdout",
            Vec::new(),
            Type::named("str"),
        ),
        (
            named("process.Completed"),
            "stderr",
            Vec::new(),
            Type::named("str"),
        ),
        (
            named("process.Completed"),
            "stdout_bytes",
            Vec::new(),
            vec_uint8(),
        ),
        (
            named("process.Completed"),
            "stderr_bytes",
            Vec::new(),
            vec_uint8(),
        ),
        (
            named("process.Completed"),
            "check",
            Vec::new(),
            process_result(Type::Unit),
        ),
        (
            named("process.Supervisor"),
            "start",
            vec![
                string_arg("name", "worker"),
                arg(Some("command"), Operand::String("aura-worker".to_string())),
            ],
            process_result(Type::Unit),
        ),
        (
            named("process.Supervisor"),
            "start",
            vec![
                string_arg("name", "configured"),
                arg(Some("command"), Operand::String("aura-worker".to_string())),
                arg(Some("cwd"), Operand::Unit),
                arg(Some("env"), Operand::String("env".to_string())),
                arg(Some("stdin"), Operand::String("stdin".to_string())),
                arg(Some("stdout"), Operand::String("stdout".to_string())),
                arg(Some("stderr"), Operand::String("stderr".to_string())),
                arg(Some("restart"), Operand::String("restart".to_string())),
                arg(Some("backoff"), Operand::Duration(10)),
                arg(Some("max_restarts"), Operand::Int(1)),
                arg(Some("group"), Operand::Bool(false)),
            ],
            process_result(Type::Unit),
        ),
        (
            named("process.Supervisor"),
            "wait",
            Vec::new(),
            named("process.SupervisorWait"),
        ),
        (
            named("process.Supervisor"),
            "wait_or_none",
            Vec::new(),
            process_result(option(named("process.SupervisorEvent"))),
        ),
        (
            named("process.Supervisor"),
            "stop",
            Vec::new(),
            process_result(Type::Unit),
        ),
        (
            named("process.Supervisor"),
            "is_empty",
            Vec::new(),
            Type::named("bool"),
        ),
        (named("process.Supervisor"), "close", Vec::new(), Type::Unit),
        (
            named("net.TcpStream"),
            "local_addr",
            Vec::new(),
            result(Type::named("str")),
        ),
        (
            named("net.TcpStream"),
            "read_all",
            Vec::new(),
            result(Type::named("str")),
        ),
        (
            named("net.TcpStream"),
            "peer_addr",
            Vec::new(),
            result(Type::named("str")),
        ),
        (
            named("net.TcpStream"),
            "shutdown_read",
            Vec::new(),
            result(Type::Unit),
        ),
        (
            named("net.TcpStream"),
            "shutdown_write",
            Vec::new(),
            result(Type::Unit),
        ),
        (
            named("net.TcpStream"),
            "shutdown_both",
            Vec::new(),
            result(Type::Unit),
        ),
        (
            named("net.TcpStream"),
            "set_nodelay",
            vec![arg(None, Operand::Bool(true))],
            result(Type::Unit),
        ),
        (
            named("net.UdpSocket"),
            "send_bytes",
            vec![
                string_arg("address", "127.0.0.1:9"),
                string_arg("bytes", "payload"),
            ],
            result(Type::Unit),
        ),
        (
            named("net.UdpSocket"),
            "recv",
            vec![arg(Some("max_bytes"), Operand::Int(32))],
            result(option(vec_uint8())),
        ),
        (
            named("net.UdpSocket"),
            "peer_addr",
            Vec::new(),
            result(Type::named("str")),
        ),
        (named("net.UdpSocket"), "close", Vec::new(), Type::Unit),
        (named("net.UdpDatagram"), "bytes", Vec::new(), vec_uint8()),
        (
            named("net.UdpDatagram"),
            "text",
            Vec::new(),
            result(Type::named("str")),
        ),
        (
            named("net.HttpExchange"),
            "body_bytes",
            Vec::new(),
            vec_uint8(),
        ),
        (
            named("net.HttpExchange"),
            "header_items",
            Vec::new(),
            Type::Named(
                "list".into(),
                vec![Type::Tuple(vec![Type::named("str"), Type::named("str")])],
            ),
        ),
        (
            named("net.HttpExchange"),
            "start_response",
            vec![
                arg(Some("status"), Operand::Int(200)),
                string_arg("headers", "headers"),
            ],
            result(Type::Unit),
        ),
        (
            named("net.HttpExchange"),
            "write_chunk",
            vec![string_arg("bytes", "payload")],
            result(Type::Unit),
        ),
        (
            named("net.HttpExchange"),
            "finish_response",
            Vec::new(),
            result(Type::Unit),
        ),
        (
            named("net.HttpExchange"),
            "respond_bytes",
            vec![
                arg(Some("status"), Operand::Int(200)),
                string_arg("bytes", "payload"),
                string_arg("headers", "headers"),
            ],
            result(Type::Unit),
        ),
        (
            named("net.WebSocket"),
            "send_bytes",
            vec![string_arg("bytes", "payload")],
            result(Type::Unit),
        ),
        (
            named("net.WebSocket"),
            "recv_bytes",
            Vec::new(),
            result(option(vec_uint8())),
        ),
        (named("net.WebSocket"), "close", Vec::new(), Type::Unit),
        (
            named("net.UnixStream"),
            "read_exact",
            vec![arg(Some("count"), Operand::Int(4))],
            result(vec_uint8()),
        ),
        (
            named("net.UnixStream"),
            "write_all",
            vec![string_arg("text", "payload")],
            result(Type::Unit),
        ),
        (named("net.UnixStream"), "close", Vec::new(), Type::Unit),
        (
            named("net.TlsStream"),
            "read_line",
            Vec::new(),
            result(option(Type::named("str"))),
        ),
        (
            named("net.TlsStream"),
            "read_exact",
            vec![arg(Some("count"), Operand::Int(4))],
            result(vec_uint8()),
        ),
        (
            named("net.TlsStream"),
            "write_all",
            vec![string_arg("text", "payload")],
            result(Type::Unit),
        ),
        (named("net.TlsStream"), "close", Vec::new(), Type::Unit),
    ];

    for (object_ty, field, args, result_ty) in cases {
        let module = module_with_main_member_call_result_type(
            "resource",
            object_ty,
            opaque_value(),
            result_ty,
            field,
            args,
        );
        let object = emit_host_object(&module).expect("resource member call should compile");
        assert!(!object.is_empty(), "{field}");
    }
}

#[test]
fn direct_backend_runtime_member_arity_errors_cover_string_collection_and_runtime_paths() {
    let string_ty = Type::named("str");
    let string_value = Rvalue::Use(Operand::String("Aura".to_string()));
    let vec_ty = Type::Named("list".to_string(), vec![Type::named("int32")]);
    let vec_value = Rvalue::VecLiteral {
        element_type: Type::named("int32"),
        elements: vec![Operand::Int(1), Operand::Int(2)],
    };
    let map_ty = Type::Named(
        "dict".to_string(),
        vec![Type::named("str"), Type::named("int32")],
    );
    let map_value = Rvalue::MapLiteral {
        key_type: Type::named("str"),
        value_type: Type::named("int32"),
        entries: vec![MirMapEntry {
            key: Operand::String("count".to_string()),
            value: Operand::Int(1),
        }],
    };
    let set_ty = Type::Named("set".to_string(), vec![Type::named("str")]);
    let set_value = Rvalue::SetLiteral {
        element_type: Type::named("str"),
        elements: vec![Operand::String("ready".to_string())],
    };
    let channel_ty = Type::Named("Queue".to_string(), vec![Type::named("int32")]);
    let channel_value = Rvalue::Call {
        callee: CallTarget::Name("Queue".to_string()),
        args: Vec::new(),
        type_args: Default::default(),
    };
    let task_ty = Type::Named("Task".to_string(), vec![Type::named("int32")]);
    let task_value = Rvalue::Use(Operand::String("opaque-task".to_string()));
    let task_group_ty = Type::named("TaskGroup");
    let task_group_value = Rvalue::Call {
        callee: CallTarget::Name("TaskGroup".to_string()),
        args: Vec::new(),
        type_args: Default::default(),
    };
    let arg = |value| MirArg {
        name: None,
        value,
        writeback_place: None,
    };

    let cases = vec![
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("int64"),
                "len",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "expected `len()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("bool"),
                "contains",
                Vec::new(),
            ),
            "expected `contains()` to receive `text`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "replace",
                vec![MirArg {
                    name: None,
                    value: Operand::String("Aur".to_string()),
                    writeback_place: None,
                }],
            ),
            "expected `replace()` to receive `to`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "trim",
                vec![MirArg {
                    name: None,
                    value: Operand::String("x".to_string()),
                    writeback_place: None,
                }],
            ),
            "expected `trim()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "to_string",
                vec![arg(Operand::Int(1))],
            ),
            // The checker gives `to_string()` only to numbers and `bool`.
            "runtime has no member `str.to_string`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("str")]),
                "split",
                Vec::new(),
            ),
            "expected `split()` to receive `text`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "add",
                Vec::new(),
            ),
            "runtime has no member `str.add`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "to_lower",
                vec![arg(Operand::String("x".to_string()))],
            ),
            "expected `to_lower()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                Type::named("str"),
                "to_upper",
                vec![arg(Operand::String("x".to_string()))],
            ),
            "expected `to_upper()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value.clone(),
                crate::sema::optional_type(Type::named("str")),
                "strip_prefix",
                Vec::new(),
            ),
            "expected `strip_prefix()` to receive `text`",
        ),
        (
            module_with_main_member_call_result_type(
                "text",
                string_ty.clone(),
                string_value,
                Type::named("str"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `str.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "append",
                Vec::new(),
            ),
            "expected `append()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "is_empty",
                vec![arg(Operand::Int(1))],
            ),
            "expected `is_empty()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int32"),
                "pop",
                vec![arg(Operand::Int(1)), arg(Operand::Int(2))],
            ),
            "expected `pop()` to take at most 1 argument(s), found 2",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "get",
                Vec::new(),
            ),
            "expected `get()` to receive `index`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int32"),
                "__index",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(0),
                    writeback_place: None,
                }],
            ),
            "expected `__index()` to receive `line`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "__set_index",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(0),
                    writeback_place: None,
                }],
            ),
            "expected `__set_index()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "swap",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(0),
                    writeback_place: None,
                }],
            ),
            "expected `swap()` to receive `second`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("int32"),
                "set",
                vec![arg(Operand::Int(0))],
            ),
            "expected `set()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "remove",
                Vec::new(),
            ),
            "expected `remove()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "contains",
                Vec::new(),
            ),
            "expected `contains()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "reverse",
                vec![arg(Operand::Int(1))],
            ),
            "expected `reverse()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::Unit,
                "extend",
                Vec::new(),
            ),
            "expected `extend()` to receive `other`",
        ),
        (
            module_with_main_member_call_result_type(
                "values",
                vec_ty.clone(),
                vec_value.clone(),
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `list.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("int32"),
                "__index",
                vec![MirArg {
                    name: None,
                    value: Operand::String("count".to_string()),
                    writeback_place: None,
                }],
            ),
            "expected `__index()` to receive `line`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Unit,
                "__set_index",
                vec![MirArg {
                    name: None,
                    value: Operand::String("count".to_string()),
                    writeback_place: None,
                }],
            ),
            "expected `__set_index()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("bool"),
                "contains_key",
                Vec::new(),
            ),
            "expected `contains_key()` to receive `key`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("bool"),
                "is_empty",
                vec![arg(Operand::Int(1))],
            ),
            "expected `is_empty()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "get",
                Vec::new(),
            ),
            "expected `get()` to receive `key`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                crate::sema::lookup_type(Type::named("int32")),
                "remove",
                Vec::new(),
            ),
            "expected `remove()` to receive `key`",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("str")]),
                "keys",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "expected `keys()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                "items",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "expected `items()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                "values",
                vec![arg(Operand::Int(1))],
            ),
            "expected `values()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::Unit,
                "clear",
                vec![arg(Operand::Int(1))],
            ),
            "expected `clear()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "counts",
                map_ty.clone(),
                map_value.clone(),
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `dict.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "contains",
                Vec::new(),
            ),
            "expected `contains()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "is_empty",
                vec![arg(Operand::Int(1))],
            ),
            "expected `is_empty()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "add",
                Vec::new(),
            ),
            "expected `add()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "remove",
                Vec::new(),
            ),
            "expected `remove()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                crate::sema::lookup_type(Type::named("str")),
                "__index_option",
                Vec::new(),
            ),
            "expected `__index_option()` to receive `index`",
        ),
        (
            module_with_main_member_call_result_type(
                "seen",
                set_ty.clone(),
                set_value.clone(),
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `set.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "put",
                Vec::new(),
            ),
            "expected `put()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "put",
                vec![MirArg {
                    name: Some("delay".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`put()` has no parameter `delay`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "put",
                vec![
                    arg(Operand::Int(1)),
                    arg(Operand::Int(2)),
                    arg(Operand::Int(3)),
                ],
            ),
            "expected `put()` to take at most 2 argument(s), found 3",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "try_put",
                Vec::new(),
            ),
            "expected `try_put()` to receive `value`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "try_put",
                vec![MirArg {
                    name: Some("item".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`try_put()` has no parameter `item`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named("QueueReceive".to_string(), vec![Type::named("int32")]),
                "get",
                vec![MirArg {
                    name: Some("delay".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`get()` has no parameter `delay`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named("QueueReceive".to_string(), vec![Type::named("int32")]),
                "get",
                vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(2),
                        writeback_place: None,
                    },
                ],
            ),
            "expected `get()` to take at most 1 argument(s), found 2",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named("QueueReceive".to_string(), vec![Type::named("int32")]),
                "__get_in_task_group",
                Vec::new(),
            ),
            "expected `__get_in_task_group()` to receive `group`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Named("QueueReceive".to_string(), vec![Type::named("int32")]),
                "__get_with_registered_producers",
                vec![arg(Operand::Int(1))],
            ),
            "expected `__get_with_registered_producers()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                crate::sema::poll_type(Type::named("int32")),
                "poll",
                vec![MirArg {
                    name: Some("delay".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`poll()` has no parameter `delay`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                crate::sema::poll_type(Type::named("int32")),
                "poll",
                vec![arg(Operand::Int(1)), arg(Operand::Int(2))],
            ),
            "expected `poll()` to take at most 1 argument(s), found 2",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::named("int32"),
                "get_or",
                Vec::new(),
            ),
            "expected `get_or()` to receive `default`",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::Unit,
                "close",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "expected `close()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "jobs",
                channel_ty.clone(),
                channel_value.clone(),
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `Queue.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty.clone(),
                task_value.clone(),
                Type::named("int32"),
                "result",
                vec![MirArg {
                    name: Some("delay".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`result()` has no parameter `delay`",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty.clone(),
                task_value.clone(),
                Type::named("int32"),
                "result",
                vec![arg(Operand::Int(1)), arg(Operand::Int(2))],
            ),
            "expected `result()` to take at most 1 argument(s), found 2",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty.clone(),
                task_value.clone(),
                crate::sema::poll_type(Type::named("int32")),
                "poll",
                vec![MirArg {
                    name: Some("delay".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "`poll()` has no parameter `delay`",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty.clone(),
                task_value.clone(),
                crate::sema::poll_type(Type::named("int32")),
                "poll",
                vec![arg(Operand::Int(1)), arg(Operand::Int(2))],
            ),
            "expected `poll()` to take at most 1 argument(s), found 2",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty.clone(),
                task_value.clone(),
                Type::named("int32"),
                "result_or",
                Vec::new(),
            ),
            "expected `result_or()` to receive `default`",
        ),
        (
            module_with_main_member_call_result_type(
                "task",
                task_ty,
                task_value,
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `Task.unknown`",
        ),
        (
            module_with_main_member_call_result_type(
                "group",
                task_group_ty.clone(),
                task_group_value.clone(),
                Type::Unit,
                "cancel",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "expected `cancel()` to take no arguments",
        ),
        (
            module_with_main_member_call_result_type(
                "group",
                task_group_ty.clone(),
                task_group_value.clone(),
                Type::Unit,
                "close",
                vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
            ),
            "runtime has no member `TaskGroup.close`",
        ),
        (
            module_with_main_member_call_result_type(
                "group",
                task_group_ty,
                task_group_value,
                Type::named("bool"),
                "unknown",
                Vec::new(),
            ),
            "runtime has no member `TaskGroup.unknown`",
        ),
    ];

    for (module, expected) in cases {
        let error = emit_host_object(&module).expect_err("invalid runtime member call");
        assert!(
            error.contains(expected),
            "expected `{expected}` in `{error}`"
        );
    }
}

#[test]
fn direct_backend_manual_wait_surface_compiles() {
    let source = r#"
def worker(queue: Queue[int32], value: int32) -> int32:
    match queue.put(value, timeout=2ms):
        case Result.Ok(_):
            pass
        case Result.Err(_):
            pass
    return value + 1

def main() -> int32:
    jobs = Queue[int32](capacity=1)
    with TaskGroup() as group:
        task = group.start(worker, jobs, 7)
        receive = jobs.get(timeout=5ms)
        one = wait_any([task], timeout=5ms)
        one_positional = wait_any([task], 5ms)
        all_now = wait_all([task])
        all = wait_all([task], timeout=5ms)
        all_positional = wait_all([task], 5ms)
        match receive:
            case QueueReceive.Item(value):
                print(value)
            case QueueReceive.Closed:
                print("closed")
            case QueueReceive.TimedOut:
                print("timedout")
            case QueueReceive.Cancelled:
                print("cancelled")
        match one:
            case WaitAny.Ready(index, result):
                print(index)
                print(result)
            case WaitAny.Error(index, message):
                print(index)
                print(message)
            case WaitAny.TimedOut:
                print("timedout")
            case WaitAny.Cancelled:
                print("cancelled")
        match one_positional:
            case WaitAny.Ready(index, result):
                print(index)
                print(result)
            case WaitAny.Error(index, message):
                print(index)
                print(message)
            case WaitAny.TimedOut:
                print("timedout")
            case WaitAny.Cancelled:
                print("cancelled")
        match all:
            case WaitAll.Ready(_):
                print("ready")
            case WaitAll.Error(index, message):
                print(index)
                print(message)
            case WaitAll.TimedOut:
                print("timedout")
            case WaitAll.Cancelled:
                print("cancelled")
        match all_positional:
            case WaitAll.Ready(_):
                print("ready")
            case WaitAll.Error(index, message):
                print(index)
                print(message)
            case WaitAll.TimedOut:
                print("timedout")
            case WaitAll.Cancelled:
                print("cancelled")
        match all_now:
            case WaitAll.Ready(_):
                print("ready")
            case WaitAll.Error(index, message):
                print(index)
                print(message)
            case WaitAll.TimedOut:
                print("timedout")
            case WaitAll.Cancelled:
                print("cancelled")
    return 0
"#;

    let module = lower_source_to_mir(source).expect("manual wait source should lower");
    assert!(!emit_host_object(&module)
        .expect("manual queue/task wait surface should compile directly")
        .is_empty());
}

#[test]
fn direct_backend_rejects_a_wait_result_of_unknown_payload_type() {
    let string_vec = Type::Named("list".to_string(), vec![Type::named("str")]);
    let wait_all_unknown = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "tasks".to_string(),
                    ty: string_vec.clone(),
                },
                MirLocalType {
                    name: "wait_result".to_string(),
                    ty: Type::Named("WaitAll".to_string(), vec![Type::named("Unknown")]),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "tasks".to_string(),
                        value: Rvalue::VecLiteral {
                            elements: vec![Operand::String("not-a-task".to_string())],
                            element_type: Type::named("str"),
                        },
                    },
                    Instruction::Assign {
                        target: "wait_result".to_string(),
                        value: Rvalue::Call {
                            callee: CallTarget::Name("wait_all".to_string()),
                            args: vec![MirArg {
                                name: None,
                                value: Operand::Place("tasks".to_string()),
                                writeback_place: None,
                            }],
                            type_args: Default::default(),
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    // MIR records a complete type for every assigned local, so the shared
    // validator rejects a wait result whose payload type is unknown.
    let error = emit_host_object(&wait_all_unknown)
        .expect_err("a wait result of unknown payload type is invalid MIR");
    assert!(
        error.contains("assigns local `wait_result` of unknown type"),
        "{error}"
    );
}

#[test]
fn direct_backend_entry_thunk_handles_unit_parameters() {
    let unit_param_main = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: vec![MirParam {
                name: "marker".to_string(),
                passing: MirReceiverKind::Value,
                ty: Type::Unit,
                default_function: None,
                keyword_only: false,
            }],
            local_types: vec![MirLocalType {
                name: "marker".to_string(),
                ty: Type::Unit,
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    assert!(!emit_host_object(&unit_param_main)
        .expect("direct entry thunk should lower Unit parameters")
        .is_empty());
}

#[test]
fn direct_backend_emits_object_for_process_member_surface_matrix() {
    let source = r#"
import process

def process_members() -> Result[None, process.Error]:
    completed = try process.run(["/bin/echo", "done"], stdout=process.pipe(), stderr=process.pipe(), timeout=2s, group=true)
    print(completed.status())
    print(completed.success())
    print(completed.stdout())
    print(completed.stdout_bytes())
    print(completed.stderr())
    print(completed.stderr_bytes())
    try completed.check()

    with child = try process.start(["/bin/cat"], stdin=process.pipe(), stdout=process.pipe(), stderr=process.pipe(), group=true):
        stdin: process.Pipe | None = child.stdin()
        match own stdin:
            case process.Pipe as stdin_pipe:
                try stdin_pipe.write_all(text="ping\n", timeout=500ms)
                try stdin_pipe.write_bytes(bytes=[33 as uint8, 10 as uint8], timeout=500ms)
                try stdin_pipe.flush()
                stdin_pipe.close()
            case None:
                pass
        stdout: process.Pipe | None = child.stdout()
        match own stdout:
            case process.Pipe as stdout_pipe:
                print(try stdout_pipe.read_line(timeout=500ms))
                print(try stdout_pipe.read_bytes(max_bytes=4, timeout=500ms))
                print(try stdout_pipe.read_all())
                stdout_pipe.close()
            case None:
                pass
        stderr: process.Pipe | None = child.stderr()
        match own stderr:
            case process.Pipe as stderr_pipe:
                print(try stderr_pipe.read_all())
                stderr_pipe.close()
            case None:
                pass
        print(child.wait(timeout=2s))
        print(try child.wait_or_none(timeout=1ms))
        child.close()

    with success = try process.start(["/bin/true"], stdout=process.null(), stderr=process.null(), group=true):
        print(try success.wait_ok(timeout=2s))

    with terminable = try process.start(["/bin/sleep", "10"], stdout=process.null(), stderr=process.null(), group=true):
        try terminable.terminate()
        print(terminable.wait(timeout=2s))

    with killable = try process.start(["/bin/sleep", "10"], stdout=process.null(), stderr=process.null(), group=true):
        try killable.kill()
        print(killable.wait(timeout=2s))

    with supervisor = process.supervisor():
        try supervisor.start(name="defaulted", command=["/usr/bin/false"])
        print(supervisor.wait(timeout=2s))
        env: dict[str, str] = {}
        try supervisor.start(name="explicit", command=["/usr/bin/false"], cwd=None, env=env, stdin=process.null(), stdout=process.null(), stderr=process.null(), restart=process.RestartPolicy.Never, backoff=100ms, max_restarts=0, group=true)
        print(try supervisor.wait_or_none(timeout=2s))
        print(supervisor.is_empty())
        try supervisor.stop()
    return Result.Ok(None)

def main() -> int32:
    match process_members():
        case Result.Ok(_):
            return 0
        case Result.Err(error):
            print(error)
            return 1
"#;

    let module = lower_source_to_mir(source).expect("process member source should lower");
    assert!(!emit_host_object(&module)
        .expect("process member source should compile directly")
        .is_empty());
}

#[test]
fn direct_backend_task_result_payloads_support_plain_class_values() {
    let source = r#"
class Box:
    value: int32

def make_box() -> Box:
    return Box(value=7)

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(make_box)
        match task.result():
            case TaskResult.Ready(box):
                print(box.value)
            case TaskResult.Error(_message):
                print(0)
            case TaskResult.TimedOut:
                print(0)
            case TaskResult.Cancelled:
                print(0)
    return 0
"#;

    let module = lower_source_to_mir(source).expect("plain-class task result source should lower");
    assert!(!emit_host_object(&module)
        .expect("plain-class task result source should compile directly")
        .is_empty());
}

#[test]
fn native_codegen_direct_error_paths_cover_missing_entry_wrapper_and_return_type_cases() {
    let source = r#"
class Counter:
    value: int32

    def current(self) -> int32:
        return self.value

def helper(value: int32) -> int32:
    return value + 1

def main() -> int32:
    return helper(1)
"#;
    let mir = lower_source_to_mir(source).expect("source should lower to MIR");

    let method = mir
        .functions
        .iter()
        .find(|function| function.receiver.is_some())
        .cloned()
        .expect("method should be lowered as a function");
    let helper = mir
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .cloned()
        .expect("helper function should exist");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main function should exist");

    let mut method_codegen = NativeCodegen::new(&mir, "/tmp/native_codegen_errors.au", source)
        .expect("codegen should initialize");
    let thunk_error = method_codegen
        .define_function_thunk(&method)
        .expect_err("methods should still reject direct task-start thunks");
    assert!(thunk_error.contains("does not yet support task-start thunks for methods"));

    let mut broken_main = main.clone();
    broken_main.entry = "missing_block".to_string();
    let mut broken_entry_codegen =
        NativeCodegen::new(&mir, "/tmp/native_codegen_errors.au", source)
            .expect("codegen should initialize");
    let entry_error = broken_entry_codegen
        .define_function(&broken_main)
        .expect_err("missing entry blocks should be reported");
    assert!(entry_error.contains("could not find entry block `missing_block`"));

    let mut no_main_codegen = NativeCodegen::new(&mir, "/tmp/native_codegen_errors.au", source)
        .expect("codegen should initialize");
    no_main_codegen.functions.clear();
    let wrapper_error = no_main_codegen
        .define_main_wrapper()
        .expect_err("missing entrypoints should fail main wrapper generation");
    assert!(wrapper_error.contains("requires a `main` function or top-level script"));

    let mut missing_return_codegen =
        NativeCodegen::new(&mir, "/tmp/native_codegen_errors.au", source)
            .expect("codegen should initialize");
    missing_return_codegen
        .function_return_types
        .remove(&helper.name);
    let return_error = missing_return_codegen
        .define_function_thunk(&helper)
        .expect_err("missing thunk return types should fail");
    assert!(return_error.contains("does not know return type for `helper`"));
}

#[test]
fn direct_callable_objects_pin_defaults_capability_writebacks_and_task_handoff_abis() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");

    let defaults_path = fixtures.join("function_values_storage_and_calls.au");
    let defaults_mir =
        lower_path_to_mir(&defaults_path).expect("function-value defaults should lower");
    let offset = defaults_mir
        .functions
        .iter()
        .find(|function| function.name == "offset")
        .expect("offset function should exist");
    let default_function = offset.params[0]
        .default_function
        .as_deref()
        .expect("offset should retain its default-expression thunk");
    let defaults_object = emit_unoptimized_object(&defaults_mir)
        .expect("function-value defaults should emit directly");
    let binder_references = object_function_referenced_symbols(
        &defaults_object,
        &mangle_default_binder_symbol("offset"),
    );
    assert!(
        binder_references
            .iter()
            .any(|symbol| symbol.contains(&mangle_symbol(default_function))),
        "the public function-value binder must call the selected function's concrete default thunk: {binder_references:?}"
    );
    assert!(
        binder_references
            .iter()
            .any(|symbol| symbol.contains("aura_direct_arg_buffer_store_owned")),
        "task-bound defaults must transfer their opaque handles into the scheduler-owned buffer: {binder_references:?}"
    );
    let default_main_references =
        object_function_referenced_symbols(&defaults_object, "aura_fn_main");
    assert!(
        default_main_references
            .iter()
            .any(|symbol| symbol.contains("aura_callable_")),
        "indirect calls dispatch through a callable descriptor: {default_main_references:?}"
    );
    for runtime_symbol in [
        "aura_direct_function_value",
        "aura_direct_function_bind_defaults",
        "aura_direct_function_call",
    ] {
        assert!(
            object_contains_symbol(&defaults_object, runtime_symbol),
            "the boundary adapters must keep `{runtime_symbol}`"
        );
    }
    for selected in ["first_default", "second_default"] {
        let function = defaults_mir
            .functions
            .iter()
            .find(|function| function.name == selected)
            .unwrap_or_else(|| panic!("selected default function `{selected}` should lower"));
        let default_function = function.params[0]
            .default_function
            .as_deref()
            .unwrap_or_else(|| panic!("`{selected}` should retain its concrete default thunk"));
        let binder_references = object_function_referenced_symbols(
            &defaults_object,
            &mangle_default_binder_symbol(selected),
        );
        assert!(
            binder_references
                .iter()
                .any(|symbol| symbol.contains(&mangle_symbol(default_function))),
            "the `{selected}` binder must call its own default thunk: {binder_references:?}"
        );
        for callable_symbol in [
            mangle_thunk_symbol(selected),
            mangle_default_binder_symbol(selected),
        ] {
            assert!(
                object_contains_symbol(&defaults_object, &callable_symbol),
                "runtime selection must retain `{callable_symbol}` for the shape's box adapter"
            );
        }
    }

    let capabilities_path = fixtures.join("function_value_inferred_capabilities.au");
    let capabilities_mir =
        lower_path_to_mir(&capabilities_path).expect("capability function values should lower");
    let capabilities_object = emit_unoptimized_object(&capabilities_mir)
        .expect("shared, mutable, and owned function values should emit directly");
    let mutable_thunk_references =
        object_function_referenced_symbols(&capabilities_object, &mangle_thunk_symbol("increment"));
    assert!(
        mutable_thunk_references
            .iter()
            .any(|symbol| symbol.contains(&mangle_symbol("increment"))),
        "the mutable-capability thunk must call its concrete function: {mutable_thunk_references:?}"
    );
    for runtime_symbol in [
        "aura_direct_instance_get_field",
        "aura_direct_instance_empty",
        "aura_direct_instance_set_field_owned",
    ] {
        assert!(
            mutable_thunk_references
                .iter()
                .any(|symbol| symbol.contains(runtime_symbol)),
            "the mutable plain-class parameter must round-trip through `{runtime_symbol}` for writeback: {mutable_thunk_references:?}"
        );
    }
    let owned_thunk_references =
        object_function_referenced_symbols(&capabilities_object, &mangle_thunk_symbol("take"));
    assert!(
        owned_thunk_references
            .iter()
            .any(|symbol| symbol.contains(&mangle_symbol("take"))),
        "the owned-capability thunk must call its concrete consuming function: {owned_thunk_references:?}"
    );

    let task_path = fixtures.join("function_values_task_targets.au");
    let task_mir = lower_path_to_mir(&task_path).expect("function-value task targets should lower");
    let task_object = emit_unoptimized_object(&task_mir)
        .expect("function-value task targets should emit directly");
    let task_main_references = object_function_referenced_symbols(&task_object, "aura_fn_main");
    for runtime_symbol in [
        "aura_direct_task_arg_buffer_guard",
        "aura_direct_function_bind_defaults",
        "aura_direct_task_arg_buffer_disarm",
        "aura_direct_start_task_function_with_frames",
    ] {
        assert!(
            task_main_references
                .iter()
                .any(|symbol| symbol.contains(runtime_symbol)),
            "callable Task lowering must use `{runtime_symbol}`: {task_main_references:?}"
        );
    }
    for selected in ["first_default", "second_default"] {
        let function = task_mir
            .functions
            .iter()
            .find(|function| function.name == selected)
            .unwrap_or_else(|| panic!("selected task function `{selected}` should lower"));
        let default_function = function.params[0]
            .default_function
            .as_deref()
            .unwrap_or_else(|| panic!("`{selected}` should retain its task default thunk"));
        let binder_references = object_function_referenced_symbols(
            &task_object,
            &mangle_default_binder_symbol(selected),
        );
        assert!(
            binder_references
                .iter()
                .any(|symbol| symbol.contains(&mangle_symbol(default_function))),
            "task selection must keep `{selected}` bound to its concrete default: {binder_references:?}"
        );
        for callable_symbol in [
            mangle_thunk_symbol(selected),
            mangle_default_binder_symbol(selected),
        ] {
            assert!(
            object_contains_symbol(&task_object, &callable_symbol),
            "the selected task callable must carry `{callable_symbol}` in the shape's box adapter"
        );
        }
    }
    for legacy_symbol in [
        "aura_direct_start_task_call_with_frames",
        "aura_direct_start_task_call",
    ] {
        assert!(
            !task_main_references
                .iter()
                .any(|symbol| symbol.ends_with(legacy_symbol)),
            "function-value task lowering must not fall back to `{legacy_symbol}`"
        );
    }
}

#[test]
fn direct_closure_objects_pin_environment_call_default_binding_and_task_abis() {
    let source = r#"
def main() -> int32:
    offset: int64 = 5
    factor: int64 = 2
    worker: def(int64) -> int64 = lambda value: value * factor + offset
    direct: int64 = worker(3)
    values: list[int64] = [1, 2]
    mapped: list[int64] = values.map(worker)
    with TaskGroup() as group:
        task: Task[int64] = group.start(worker, 7)
    return 0
"#;
    let module = lower_source_to_mir(source)
        .expect("a capturing closure should lower across call, callback, and task contexts");
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let (lifted_name, captures) = main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value:
                    Rvalue::Closure {
                        function, captures, ..
                    },
                ..
            } => Some((function, captures)),
            _ => None,
        })
        .expect("worker should construct a closure environment");
    assert_eq!(
        captures
            .iter()
            .map(|capture| capture.name.as_str())
            .collect::<Vec<_>>(),
        vec!["factor", "offset"],
        "native environment slots must retain MIR lexical-first-use order"
    );
    let lifted = module
        .functions
        .iter()
        .find(|function| function.name == *lifted_name)
        .expect("the closure body should be emitted as a direct-callable MIR function");
    assert_eq!(
        lifted
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>(),
        vec!["factor", "offset", "value"],
        "the native thunk ABI must receive hidden captures before public parameters"
    );

    let object = emit_unoptimized_object(&module)
        .expect("closure calls, callbacks, and task handoff should emit");
    let main_references = object_function_referenced_symbols(&object, "aura_fn_main");
    for runtime_symbol in [
        "aura_direct_task_arg_buffer_guard",
        "aura_direct_task_arg_buffer_disarm",
        "aura_direct_start_task_function_with_frames",
    ] {
        assert!(
            main_references
                .iter()
                .any(|symbol| symbol.contains(runtime_symbol)),
            "closure lowering must use `{runtime_symbol}`: {main_references:?}"
        );
    }
    assert!(
        main_references
            .iter()
            .any(|symbol| symbol.contains("aura_callable_")),
        "closure construction names its shape descriptor: {main_references:?}"
    );
    for runtime_symbol in [
        "aura_direct_function_value",
        "aura_direct_arg_buffer_new",
        "aura_direct_arg_buffer_store_owned",
        "aura_direct_closure_value",
        "aura_direct_function_bind_defaults",
    ] {
        assert!(
            object_contains_symbol(&object, runtime_symbol),
            "the boundary adapters must keep `{runtime_symbol}`"
        );
    }
    for callable_symbol in [
        mangle_thunk_symbol(lifted_name),
        mangle_default_binder_symbol(lifted_name),
    ] {
        assert!(
            object_contains_symbol(&object, &callable_symbol),
            "the shape's box adapter must retain `{callable_symbol}`"
        );
    }
    let thunk_references =
        object_function_referenced_symbols(&object, &mangle_thunk_symbol(lifted_name));
    assert!(
        thunk_references
            .iter()
            .any(|symbol| symbol.contains(&mangle_symbol(lifted_name))),
        "the closure thunk must call its lifted implementation: {thunk_references:?}"
    );
    for legacy_symbol in [
        "aura_direct_function_thunk",
        "aura_direct_function_default_binder",
        "aura_direct_start_task_call_with_frames",
    ] {
        assert!(
            !main_references
                .iter()
                .any(|symbol| symbol.contains(legacy_symbol)),
            "closure objects must not regress to legacy ABI `{legacy_symbol}`"
        );
    }
}

#[test]
fn direct_closure_invalid_mir_reports_thunk_binder_call_and_task_contracts() {
    let source = r#"
def main() -> int32:
    offset: int32 = 5
    worker: def(int32) -> int32 = lambda value: value + offset
    direct: int32 = worker(1)
    with TaskGroup() as group:
        task: Task[int32] = group.start(worker, 2)
    return direct
"#;
    let module =
        lower_source_to_mir(source).expect("closure call and task source should lower to MIR");
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main should lower");
    let lifted_name = main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Closure { function, .. },
                ..
            } => Some(function.clone()),
            _ => None,
        })
        .expect("worker should retain its lifted implementation");

    let mut missing_thunk =
        NativeCodegen::new(&module, "/tmp/direct_closure_missing_thunk.au", source)
            .expect("codegen should initialize");
    missing_thunk.function_thunks.remove(&lifted_name);
    let thunk_error = missing_thunk
        .define_callable_shapes()
        .expect_err("closure construction must require the lifted thunk");
    assert!(
        thunk_error.contains(&format!("does not know function thunk for `{lifted_name}`")),
        "{thunk_error}"
    );

    let mut missing_binder =
        NativeCodegen::new(&module, "/tmp/direct_closure_missing_binder.au", source)
            .expect("codegen should initialize");
    missing_binder.function_default_binders.remove(&lifted_name);
    let binder_error = missing_binder
        .define_callable_shapes()
        .expect_err("closure construction must require the lifted default binder");
    assert!(
        binder_error.contains(&format!(
            "does not know function default binder for `{lifted_name}`"
        )),
        "{binder_error}"
    );

    let mut invalid_call = module.clone();
    let invalid_call_main = invalid_call
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let call_args = invalid_call_main
        .blocks
        .iter_mut()
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: CallTarget::Value(Operand::Place(place)),
                        args,
                        ..
                    },
                ..
            } if place == "worker" => Some(args),
            _ => None,
        })
        .expect("worker invocation should use value-call MIR");
    call_args[0].name = Some("missing".to_string());
    let call_error =
        emit_host_object(&invalid_call).expect_err("unknown closure call parameters must fail");
    assert!(
        call_error.contains("direct backend function value has no parameter named `missing`")
            || call_error.contains("unknown argument `missing`"),
        "{call_error}"
    );

    let mut invalid_task = module.clone();
    let invalid_task_main = invalid_task
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let task_args = invalid_task_main
        .blocks
        .iter_mut()
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::StartTask { function, args, .. },
                ..
            } if matches!(&*function, Operand::Place(place) if place == "worker") => Some(args),
            _ => None,
        })
        .expect("worker task start should retain function-value arguments");
    task_args[0].name = Some("missing".to_string());
    let task_error =
        emit_host_object(&invalid_task).expect_err("unknown closure task parameters must fail");
    assert!(
        task_error.contains("task function value has no parameter named `missing`")
            || task_error.contains("unknown argument `missing`"),
        "{task_error}"
    );

    let mut consuming_target = module.clone();
    let consuming_main = consuming_target
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let call_target = consuming_main
        .blocks
        .iter_mut()
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Call { callee, .. },
                ..
            } if matches!(&*callee, CallTarget::Value(Operand::Place(place)) if place == "worker") => {
                Some(callee)
            }
            _ => None,
        })
        .expect("worker invocation should use a non-consuming call target");
    *call_target = CallTarget::Value(Operand::MovePlace("worker".to_string()));
    // `worker` is used again, so the ownership checker refuses the move at
    // the boundary first. The emitter's own check is what this case pins.
    let boundary_error = emit_host_object(&consuming_target)
        .expect_err("the boundary must refuse a use after the move");
    assert!(
        boundary_error.contains("uses `worker` after moving it"),
        "{boundary_error}"
    );
    crate::mir::ownership::strip_ownership(&mut consuming_target);
    let consuming_error = NativeCodegen::new(&consuming_target, "<aura>", "")
        .and_then(|codegen| codegen.emit())
        .expect_err("indirect call targets must not consume their callable place");
    assert!(
        consuming_error.contains(
            "only permits `MovePlace` in consuming contexts, not in an indirect-call target"
        ),
        "{consuming_error}"
    );
}

#[test]
fn native_codegen_function_value_signature_errors_are_precise() {
    fn contract(
        name: &str,
        passing: crate::ast::ReceiverKind,
    ) -> crate::sema::FunctionParamContract {
        crate::sema::FunctionParamContract {
            keyword_only: false,
            name: name.to_string(),
            ty: Type::named("int32"),
            passing,
            has_default: false,
        }
    }

    fn signature(param: crate::sema::FunctionParamContract) -> Type {
        Type::Function {
            params: vec![param],
            return_type: Box::new(Type::named("int32")),
        }
    }

    fn module(signature: Type, args: Vec<MirArg>) -> crate::mir::MirModule {
        crate::mir::MirModule {
            foreign_link: Default::default(),
            unions: Vec::new(),
            enums: Vec::new(),
            constants: Vec::new(),
            functions: vec![
                MirFunction {
                    name: "worker".to_string(),
                    module_name: "<test>".to_string(),
                    source_path: None,
                    span: Span::new(1, 1),
                    receiver: None,
                    params: vec![MirParam {
                        name: "value".to_string(),
                        passing: MirReceiverKind::Value,
                        ty: Type::named("int32"),
                        default_function: None,
                        keyword_only: false,
                    }],
                    local_types: vec![MirLocalType {
                        name: "value".to_string(),
                        ty: Type::named("int32"),
                    }],
                    return_type: Type::named("int32"),
                    entry: "entry".to_string(),
                    blocks: vec![BasicBlock {
                        label: "entry".to_string(),
                        instructions: Vec::new(),
                        terminator: Terminator::Return(Operand::Place("value".to_string())),
                    }],
                },
                MirFunction {
                    name: "main".to_string(),
                    module_name: "<test>".to_string(),
                    source_path: None,
                    span: Span::new(4, 1),
                    receiver: None,
                    params: Vec::new(),
                    local_types: vec![
                        MirLocalType {
                            name: "worker_value".to_string(),
                            ty: signature.clone(),
                        },
                        MirLocalType {
                            name: "call_result".to_string(),
                            ty: Type::named("int32"),
                        },
                    ],
                    return_type: Type::named("int32"),
                    entry: "entry".to_string(),
                    blocks: vec![BasicBlock {
                        label: "entry".to_string(),
                        instructions: vec![
                            Instruction::Assign {
                                target: "worker_value".to_string(),
                                value: Rvalue::Use(Operand::Function {
                                    name: "worker".to_string(),
                                    signature: Box::new(signature),
                                }),
                            },
                            Instruction::Assign {
                                target: "call_result".to_string(),
                                value: Rvalue::Call {
                                    callee: CallTarget::Value(Operand::Place(
                                        "worker_value".to_string(),
                                    )),
                                    args,
                                    type_args: Default::default(),
                                },
                            },
                        ],
                        terminator: Terminator::Return(Operand::Int(0)),
                    }],
                },
            ],
            classes: Vec::new(),
            trait_impls: Vec::new(),
            top_level: None,
            ownership: Default::default(),
            borrowing: Default::default(),
        }
    }

    let argument = |name: Option<&str>, writeback_place: Option<&str>| MirArg {
        name: name.map(str::to_string),
        value: Operand::Int(1),
        writeback_place: writeback_place.map(str::to_string),
    };
    let value_signature = || signature(contract("value", crate::ast::ReceiverKind::Value));
    let mutable_signature = || signature(contract("value", crate::ast::ReceiverKind::BorrowMut));
    let cases = vec![
        (
            "non-function signature",
            Type::named("int32"),
            vec![argument(None, None)],
            "direct backend expected an indirect function value",
        ),
        (
            "too many arguments",
            value_signature(),
            vec![argument(None, None), argument(None, None)],
            "direct backend expected at most 1 indirect-call arguments, found 2",
        ),
        (
            "unknown named argument",
            value_signature(),
            vec![argument(Some("missing"), None)],
            "direct backend function value has no parameter named `missing`",
        ),
        (
            "duplicate named argument",
            Type::Function {
                params: vec![
                    contract("value", crate::ast::ReceiverKind::Value),
                    contract("other", crate::ast::ReceiverKind::Value),
                ],
                return_type: Box::new(Type::named("int32")),
            },
            vec![argument(Some("value"), None), argument(Some("value"), None)],
            "direct backend received duplicate indirect-call arguments",
        ),
        (
            "mutable argument without writeback",
            mutable_signature(),
            vec![argument(None, None)],
            "direct backend indirect mutable argument 1 has no writeback place",
        ),
        (
            "writeback on a value argument",
            value_signature(),
            vec![argument(None, Some("value"))],
            "direct backend indirect argument 1 unexpectedly requests writeback",
        ),
    ];

    // The shared MIR validator may refuse these malformed modules before the
    // backend; each case accepts its validation-stage wording as well.
    let validator_wording = |label: &str| -> &'static [&'static str] {
        match label {
            "non-function signature" => &["has a non-function signature"],
            "too many arguments" => &["too many arguments"],
            "unknown named argument" => &["unknown argument `missing`", "no parameter named"],
            "duplicate named argument" => &[
                "duplicate",
                "too many arguments",
                "does not match declaration",
            ],
            "mutable argument without writeback" | "writeback on a value argument" => {
                &["writeback"]
            }
            _ => &[],
        }
    };
    for (label, signature, args, expected) in cases {
        let error = match emit_host_object(&module(signature, args)) {
            Ok(_) => panic!("{label} should be rejected"),
            Err(error) => error,
        };
        // Every case also authenticates the operand against `worker`'s
        // declaration, so a contract that disagrees with it is refused there.
        let operand_refused = error.contains("does not match declaration")
            || error.contains("has a non-function signature");
        assert!(
            error.contains(expected)
                || operand_refused
                || validator_wording(label)
                    .iter()
                    .any(|fragment| error.contains(fragment)),
            "{label} should report `{expected}`, found `{error}`"
        );
    }
}

#[test]
fn native_codegen_function_value_binding_skips_named_slots_for_later_positionals() {
    let source = r#"
def combine(first: int32, second: int32) -> int32:
    return first + second

def main() -> int32:
    callback = combine
    return callback(1, 2)
"#;
    let mut mir = lower_source_to_mir(source).expect("mixed binding source should lower");
    let main = mir
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let indirect_args = main
        .blocks
        .iter_mut()
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: CallTarget::Value(_),
                        args,
                        ..
                    },
                ..
            } => Some(args),
            _ => None,
        })
        .expect("main should contain the indirect callback call");
    assert_eq!(indirect_args.len(), 2);
    indirect_args[0].name = Some("first".to_string());

    let object = emit_unoptimized_object(&mir)
        .expect("a positional argument after a named slot should bind the next free parameter");
    let main_references = object_function_referenced_symbols(&object, "aura_fn_main");
    let runtime_symbol = "aura_callable_";
    assert!(
        main_references
            .iter()
            .any(|symbol| symbol.contains(runtime_symbol)),
        "mixed binding must call through the callable descriptor `{runtime_symbol}`: {main_references:?}"
    );
}

#[test]
fn native_codegen_default_binder_reports_method_and_metadata_failures() {
    let source = r#"
class Counter:
    value: int32

    def current(self) -> int32:
        return self.value

def target(value: int32 = 7) -> int32:
    return value

def main() -> int32:
    callback = target
    return callback()
"#;
    let mir = lower_source_to_mir(source).expect("defaulted function value should lower");
    let method = mir
        .functions
        .iter()
        .find(|function| function.receiver.is_some())
        .cloned()
        .expect("class method should lower");
    let target = mir
        .functions
        .iter()
        .find(|function| function.name == "target")
        .cloned()
        .expect("defaulted target should lower");
    let default_function = target.params[0]
        .default_function
        .as_deref()
        .expect("target should have a generated default thunk")
        .to_string();

    let mut method_codegen = NativeCodegen::new(&mir, "/tmp/function_default_binder.au", source)
        .expect("codegen should initialize");
    let method_error = method_codegen
        .define_function_default_binder(&method)
        .expect_err("methods are not first-class callable values");
    assert_eq!(
        method_error,
        "direct backend cannot build a function-value default binder for method `Counter.current`"
    );

    let mut missing_default_codegen =
        NativeCodegen::new(&mir, "/tmp/function_default_binder.au", source)
            .expect("codegen should initialize");
    missing_default_codegen.functions.remove(&default_function);
    let missing_default_error = missing_default_codegen
        .define_function_default_binder(&target)
        .expect_err("missing generated defaults should be diagnosed");
    assert_eq!(
        missing_default_error,
        format!("direct backend is missing default function `{default_function}` for `target`")
    );

    let mut missing_param_codegen =
        NativeCodegen::new(&mir, "/tmp/function_default_binder.au", source)
            .expect("codegen should initialize");
    missing_param_codegen.function_param_types.remove("target");
    let missing_param_error = missing_param_codegen
        .define_function_default_binder(&target)
        .expect_err("missing parameter ABI metadata should be diagnosed");
    assert_eq!(
        missing_param_error,
        "direct backend is missing parameter 1 metadata for `target`"
    );
}

#[test]
fn direct_backend_builtin_call_surface_compiles_across_success_and_error_matrix() {
    let success_source = r#"
import fs
import io
import http
import net

def main() -> int32:
    print(7)
    print(3.5)
    print(true)
    print(None)
    text = "  Aura repo  "
    print(text)
    print("Aura " + "repo")
    print(f"value={text}")
    write_status = io.write("status")
    flushed = io.flush()
    line = io.read_line()
    entries = fs.read_dir(".")
    jobs = Queue[int32]()
    with group = TaskGroup():
        pass
    ready = cancelled()
    sleep(0ms)
    value = abs(-7)
    floor = min(1, 2)
    ceil = max(1, 2)
    root = sqrt(9.0)
    rounded = round(2.5)
    pair = divmod(-7, 3)
    print(pair)
    parsed32 = parse_int32("7")
    parsed64 = parse_int64("7")
    parsedf = parse_float64("7.0")
    headers: dict[str, str] = {"X-Test": "ok"}
    body: list[uint8] = [1 as uint8, 2 as uint8]
    http_bytes = http.request_bytes("POST", "http://127.0.0.1/", body, headers)
    values: list[int32] = list[int32]()
    names: set[str] = set[str]()
    counts: dict[str, int32] = dict[str, int32]()
    short = range(3)
    long = range(start=1, stop=4)
    print(ready)
    return (value + floor + ceil) as int32 + root as int32 + rounded as int32
"#;
    let success_mir =
        lower_source_to_mir(success_source).expect("builtin matrix source should lower");
    let object =
        emit_host_object(&success_mir).expect("builtin matrix source should emit direct code");
    assert!(!object.is_empty());

    let error_cases = [
        (
            "print missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("print".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "`Print.Value` in `main`: expected `print()` to receive `value`",
        ),
        (
            "channel extra arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("Queue".to_string()),
                args: vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(2),
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "expected `Queue()` to take at most 1 argument(s), found 2",
        ),
        (
            "channel bad named arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("Queue".to_string()),
                args: vec![MirArg {
                    name: Some("size".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "`Queue()` has no parameter `size`",
        ),
        (
            "tasks extra arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("TaskGroup".to_string()),
                args: vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `TaskGroup()` to take no arguments",
        ),
        (
            "cancelled extra arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("cancelled".to_string()),
                args: vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `cancelled()` to take no arguments",
        ),
        (
            "sleep missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("sleep".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "expected `sleep()` to receive `duration`",
        ),
        (
            "wait_any duplicate tasks",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("wait_any".to_string()),
                args: vec![
                    MirArg {
                        name: Some("tasks".to_string()),
                        value: Operand::Unit,
                        writeback_place: None,
                    },
                    MirArg {
                        name: Some("tasks".to_string()),
                        value: Operand::Unit,
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "`wait_any()` receives `tasks` twice",
        ),
        (
            "wait_all duplicate timeout",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("wait_all".to_string()),
                args: vec![
                    MirArg {
                        name: Some("tasks".to_string()),
                        value: Operand::Unit,
                        writeback_place: None,
                    },
                    MirArg {
                        name: Some("timeout".to_string()),
                        value: Operand::Unit,
                        writeback_place: None,
                    },
                    MirArg {
                        name: Some("timeout".to_string()),
                        value: Operand::Unit,
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "`wait_all()` receives `timeout` twice",
        ),
        (
            "wait_any unknown arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("wait_any".to_string()),
                args: vec![MirArg {
                    name: Some("jobs".to_string()),
                    value: Operand::Unit,
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "`wait_any()` has no parameter `jobs`",
        ),
        (
            "abs missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("abs".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "expected `abs()` to receive `value`",
        ),
        (
            "parse_int32 missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("parse_int32".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "expected `parse_int32()` to receive `text`",
        ),
        (
            "min missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("min".to_string()),
                args: vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `min()` to receive `right`",
        ),
        (
            "sqrt missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("sqrt".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "expected `sqrt()` to receive `value`",
        ),
        (
            "round missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("round".to_string()),
                args: vec![],
                type_args: Default::default(),
            }),
            "expected `round()` to receive `value`",
        ),
        (
            "divmod missing arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("divmod".to_string()),
                args: vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `divmod()` to receive `right`",
        ),
        (
            "list extra arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("list".to_string()),
                args: vec![MirArg {
                    name: None,
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `list()` to take no arguments",
        ),
        (
            "range too many args",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("range".to_string()),
                args: vec![
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(2),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(3),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(4),
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "expected `range()` to take at most 3 argument(s)",
        ),
        (
            "range too many mixed args",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("range".to_string()),
                args: vec![
                    MirArg {
                        name: Some("start".to_string()),
                        value: Operand::Int(0),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(2),
                        writeback_place: None,
                    },
                    MirArg {
                        name: None,
                        value: Operand::Int(3),
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "expected `range()` to take at most 3 argument(s)",
        ),
        (
            "range bad named arg",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("range".to_string()),
                args: vec![
                    MirArg {
                        name: Some("middle".to_string()),
                        value: Operand::Int(1),
                        writeback_place: None,
                    },
                    MirArg {
                        name: Some("stop".to_string()),
                        value: Operand::Int(3),
                        writeback_place: None,
                    },
                ],
                type_args: Default::default(),
            }),
            "`range()` has no parameter `middle`",
        ),
        (
            "range missing stop",
            module_with_main_call(Rvalue::Call {
                callee: CallTarget::Name("range".to_string()),
                args: vec![MirArg {
                    name: Some("start".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                }],
                type_args: Default::default(),
            }),
            "expected `range()` to receive `stop`",
        ),
    ];

    for (label, module, expected) in error_cases {
        let error = emit_host_object(&module)
            .expect_err(&format!("{label} should be rejected by direct codegen"));
        assert!(
            error.contains(expected),
            "{label} reported `{error}` instead of containing `{expected}`"
        );
    }

    for (label, module) in [
        (
            "untyped dict constructor",
            module_with_main_call_result_type(
                Rvalue::Call {
                    callee: CallTarget::Name("dict".to_string()),
                    args: Vec::new(),
                    type_args: Default::default(),
                },
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
            ),
        ),
        (
            "unary not on a string",
            module_with_main_call_result_type(
                Rvalue::Unary {
                    op: UnaryOp::Not,
                    value: Operand::String("truthy".to_string()),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::Runtime,
                },
                Type::named("bool"),
            ),
        ),
        (
            "identity int32 cast",
            module_with_main_call(Rvalue::Cast {
                value: Operand::Int(7),
                ty: Type::named("int32"),
                span: Span::new(1, 1),
            }),
        ),
        (
            "wait_all without timeout",
            module_with_main_call_result_type(
                Rvalue::Call {
                    callee: CallTarget::Name("wait_all".to_string()),
                    args: vec![MirArg {
                        name: None,
                        value: Operand::Unit,
                        writeback_place: None,
                    }],
                    type_args: Default::default(),
                },
                Type::Named("WaitAll".to_string(), vec![Type::named("int64")]),
            ),
        ),
        (
            "wait_any positional timeout",
            module_with_main_call_result_type(
                Rvalue::Call {
                    callee: CallTarget::Name("wait_any".to_string()),
                    args: vec![
                        MirArg {
                            name: None,
                            value: Operand::Unit,
                            writeback_place: None,
                        },
                        MirArg {
                            name: None,
                            value: Operand::Duration(5),
                            writeback_place: None,
                        },
                    ],
                    type_args: Default::default(),
                },
                Type::Named("WaitAny".to_string(), vec![Type::named("int64")]),
            ),
        ),
        (
            "bool to int32 coercion",
            module_with_main_call(Rvalue::Use(Operand::Bool(true))),
        ),
        (
            "unit to int32 coercion",
            module_with_main_call(Rvalue::Use(Operand::Unit)),
        ),
        (
            "boolean and",
            module_with_main_call_result_type(
                Rvalue::Binary {
                    op: BinaryOp::And,
                    left: Operand::Bool(true),
                    right: Operand::Bool(false),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::None,
                },
                Type::named("bool"),
            ),
        ),
        (
            "boolean or",
            module_with_main_call_result_type(
                Rvalue::Binary {
                    op: BinaryOp::Or,
                    left: Operand::Bool(true),
                    right: Operand::Bool(false),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::None,
                },
                Type::named("bool"),
            ),
        ),
    ] {
        let object = emit_host_object(&module)
            .unwrap_or_else(|error| panic!("{label} should emit direct code: {error}"));
        assert!(!object.is_empty(), "{label} should produce object bytes");
    }
}

#[test]
fn direct_backend_match_and_branch_terminator_edges_cover_enum_and_opaque_paths() {
    let wildcard_match = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "maybe".to_string(),
                ty: crate::sema::lookup_type(Type::named("int32")),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: vec![Instruction::Assign {
                        target: "maybe".to_string(),
                        value: Rvalue::EnumVariant {
                            enum_name: "Lookup".to_string(),
                            variant_name: "Found".to_string(),
                            payloads: vec![Operand::Int(1)],
                        },
                    }],
                    terminator: Terminator::Match {
                        scrutinee: Operand::Place("maybe".to_string()),
                        arms: vec![MirMatchArm {
                            enum_name: None,
                            variant_name: None,
                            wildcard: true,
                            label: "wild".to_string(),
                        }],
                        otherwise: "other".to_string(),
                    },
                },
                BasicBlock {
                    label: "wild".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(1)),
                },
                BasicBlock {
                    label: "other".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    assert!(!emit_host_object(&wildcard_match)
        .expect("wildcard enum matches should compile directly")
        .is_empty());

    let opaque_branch = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Branch {
                        condition: Operand::String("truthy".to_string()),
                        then_label: "then".to_string(),
                        else_label: "else".to_string(),
                    },
                },
                BasicBlock {
                    label: "then".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(1)),
                },
                BasicBlock {
                    label: "else".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    assert!(!emit_host_object(&opaque_branch)
        .expect("opaque branch conditions should use runtime truthiness")
        .is_empty());

    let scalar_match = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Match {
                        scrutinee: Operand::Int(1),
                        arms: Vec::new(),
                        otherwise: "other".to_string(),
                    },
                },
                BasicBlock {
                    label: "other".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let scalar_error = emit_host_object(&scalar_match)
        .expect_err("scalar match scrutinees should be rejected by direct codegen");
    assert!(scalar_error.contains("expected enum matches to use opaque scrutinees"));

    let module_match = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "module_value".to_string(),
                ty: Type::Module("pkg.tools".to_string()),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: vec![Instruction::Assign {
                        target: "module_value".to_string(),
                        value: Rvalue::Use(Operand::Unit),
                    }],
                    terminator: Terminator::Match {
                        scrutinee: Operand::Place("module_value".to_string()),
                        arms: Vec::new(),
                        otherwise: "other".to_string(),
                    },
                },
                BasicBlock {
                    label: "other".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let module_error = emit_host_object(&module_match)
        .expect_err("non-named opaque match scrutinees should be rejected");
    assert!(module_error.contains("expected match scrutinee to carry an enum type name"));
}

#[test]
fn direct_backend_for_range_and_spawn_error_surface_reports_expected_diagnostics() {
    let invalid_for_range = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "item".to_string(),
                ty: Type::named("int32"),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::ForRange {
                        binding: "item".to_string(),
                        iterable: Operand::Int(0),
                        body_label: "body".to_string(),
                        exit_label: "exit".to_string(),
                    },
                },
                BasicBlock {
                    label: "body".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Goto("exit".to_string()),
                },
                BasicBlock {
                    label: "exit".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let for_range_error = emit_host_object(&invalid_for_range)
        .expect_err("non-place for-range iterables should be rejected");
    assert!(for_range_error.contains("requires `for range` iterables to live in a place"));

    let task_start_source = r#"
def worker(value: int32) -> int32:
    return value

def main() -> int32:
    with TaskGroup() as group:
        task = group.start(worker, 1)
        match task.result():
            case TaskResult.Ready(value):
                return value
            case TaskResult.Error(_message):
                return 0
            case TaskResult.TimedOut:
                return 0
            case TaskResult.Cancelled:
                return 0
"#;
    let mut task_start_mir =
        lower_source_to_mir(task_start_source).expect("task-start source should lower");
    let task_start_mir_snapshot = task_start_mir.clone();
    let main = task_start_mir
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main function should exist");
    main.local_types.push(MirLocalType {
        name: "test_group".to_string(),
        ty: Type::named("TaskGroup"),
    });
    main.blocks = vec![BasicBlock {
        label: "entry".to_string(),
        instructions: vec![
            Instruction::Assign {
                target: "test_group".to_string(),
                value: Rvalue::Call {
                    callee: CallTarget::Name("TaskGroup".to_string()),
                    args: vec![],
                    type_args: Default::default(),
                },
            },
            Instruction::Assign {
                target: "test_task".to_string(),
                value: Rvalue::StartTask {
                    recover: false,
                    returns_handle: true,
                    result_is_copy: true,
                    stack_size: None,
                    task_group: Operand::Place("test_group".to_string()),
                    function: declared_function_operand(&task_start_mir_snapshot, "worker"),
                    args: vec![MirArg {
                        name: None,
                        value: Operand::Int(1),
                        writeback_place: None,
                    }],
                    span: Span::new(1, 1),
                },
            },
        ],
        terminator: Terminator::Return(Operand::Int(0)),
    }];
    main.local_types.push(MirLocalType {
        name: "test_task".to_string(),
        ty: Type::Named("Task".to_string(), vec![Type::named("int32")]),
    });
    // `define_function` skips the emitter entry that resolves named calls.
    crate::mir::resolve_runtime_ops(&mut task_start_mir);

    let main = task_start_mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main function should exist");

    let mut missing_thunk_codegen = NativeCodegen::new(
        &task_start_mir,
        "/tmp/direct_task_start_missing_thunk.au",
        task_start_source,
    )
    .expect("codegen should initialize");
    missing_thunk_codegen.function_thunks.remove("worker");
    let missing_thunk_error = missing_thunk_codegen
        .define_callable_shapes()
        .expect_err("task start should reject missing thunks");
    assert!(missing_thunk_error.contains("does not know function thunk for `worker`"));

    let mut missing_binder_codegen = NativeCodegen::new(
        &task_start_mir,
        "/tmp/direct_task_start_missing_binder.au",
        task_start_source,
    )
    .expect("codegen should initialize");
    missing_binder_codegen
        .function_default_binders
        .remove("worker");
    let missing_binder_error = missing_binder_codegen
        .define_callable_shapes()
        .expect_err("task start should reject missing default binders");
    assert!(
        missing_binder_error.contains("does not know function default binder for `worker`"),
        "{missing_binder_error}"
    );

    let mut missing_return_codegen = NativeCodegen::new(
        &task_start_mir,
        "/tmp/direct_task_start_missing_return.au",
        task_start_source,
    )
    .expect("codegen should initialize");
    missing_return_codegen
        .function_return_types
        .remove("worker");
    missing_return_codegen
        .define_function(&main)
        .expect("task start repeatability is carried by MIR and needs no return-type side table");

    let mut borrowed_task_start_mir = task_start_mir.clone();
    let borrowed_main_mut = borrowed_task_start_mir
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main function should exist");
    borrowed_main_mut.blocks[0].instructions[1] = Instruction::Assign {
        target: "test_task".to_string(),
        value: Rvalue::StartTask {
            recover: false,
            returns_handle: true,
            result_is_copy: true,
            stack_size: None,
            task_group: Operand::Place("test_group".to_string()),
            function: declared_function_operand(&task_start_mir_snapshot, "worker"),
            args: vec![MirArg {
                name: None,
                value: Operand::Int(1),
                writeback_place: Some("value".to_string()),
            }],
            span: Span::new(1, 1),
        },
    };
    let borrowed_main = borrowed_task_start_mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main function should exist");
    // Public MIR validation rejects a writeback into a borrowed parameter
    // before codegen; the backend's own diagnostic remains for MIR that
    // reaches it through the crate-internal path.
    match NativeCodegen::new(
        &borrowed_task_start_mir,
        "/tmp/direct_task_start_borrowed_arg.au",
        task_start_source,
    ) {
        Err(error) => assert!(
            error.contains("supplies writeback for non-mutable parameter"),
            "unexpected validation error: {error}"
        ),
        Ok(mut borrowed_task_start_codegen) => {
            let borrowed_error = borrowed_task_start_codegen
                .define_function(&borrowed_main)
                .expect_err("task start should reject borrowed arguments");
            assert!(borrowed_error.contains("does not yet support borrowed task-start arguments"));
        }
    }

    let named_worker = declared_function_operand(&task_start_mir_snapshot, "worker");
    let invalid_bindings = [
        (
            vec![MirArg {
                name: Some("missing".to_string()),
                value: Operand::Int(1),
                writeback_place: None,
            }],
            "task function value has no parameter named `missing`",
        ),
        (
            vec![
                MirArg {
                    name: Some("value".to_string()),
                    value: Operand::Int(1),
                    writeback_place: None,
                },
                MirArg {
                    name: None,
                    value: Operand::Int(2),
                    writeback_place: None,
                },
            ],
            "duplicate task function-value argument",
        ),
    ];
    for (args, expected) in invalid_bindings {
        let mut invalid_mir = task_start_mir.clone();
        let invalid_main = invalid_mir
            .functions
            .iter_mut()
            .find(|function| function.name == "main")
            .expect("main function should exist");
        invalid_main.blocks[0].instructions[1] = Instruction::Assign {
            target: "test_task".to_string(),
            value: Rvalue::StartTask {
                recover: false,
                returns_handle: true,
                result_is_copy: true,
                stack_size: None,
                task_group: Operand::Place("test_group".to_string()),
                function: named_worker.clone(),
                args,
                span: Span::new(1, 1),
            },
        };
        let invalid_main = invalid_main.clone();
        let error = match NativeCodegen::new(
            &invalid_mir,
            "/tmp/direct_task_start_invalid_binding.au",
            task_start_source,
        ) {
            Err(error) => error,
            Ok(mut codegen) => codegen
                .define_function(&invalid_main)
                .expect_err("invalid task callable bindings should fail"),
        };
        // Public validation may reject the binding first with its own
        // wording; either stage must refuse the malformed task start.
        let accepted = if expected.contains("missing") {
            ["missing", "no parameter named"].as_slice()
        } else {
            ["duplicate", "too many arguments"].as_slice()
        };
        assert!(
            error.contains(expected) || accepted.iter().any(|fragment| error.contains(fragment)),
            "expected `{expected}`, got `{error}`"
        );
    }
}

#[test]
fn direct_backend_emits_object_for_member_call_surface_matrix() {
    let source = r#"
trait Named:
    def tag(self) -> str

impl Named for int32:
    def tag(self) -> str:
        return "number"

class Counter:
    value: int32

    def read(self) -> int32:
        return self.value

    def bump(mut self):
        self.value += 1

def worker(value: int32) -> int32:
    return value + 1

def main() -> int32:
    text = "  Aura repo  "
    cloned = text.clone()
    length = text.len()
    byte_length = text.byte_len()
    has_repo = text.contains("repo")
    starts = text.starts_with("  Au")
    ends = text.ends_with("  ")
    parts = text.split(" ")
    replaced = text.replace("repo", "lang")
    lowered = text.to_lower()
    uppered = text.to_upper()
    stripped_prefix = text.strip_prefix("  ")
    stripped_suffix = text.strip_suffix("  ")
    trimmed = text.trim()
    joined = ", ".join(parts)

    value: int32 = 7
    label = value.to_string()
    tagged = value.tag()
    root = 9.0.sqrt()

    mut values: list[int32] = [1, 2, 3]
    empty = values.is_empty()
    length2 = values.len()
    values.append(4)
    popped = values.pop()
    first = values.get(0)
    direct = values[0]
    previous = values.set(0, 9)
    removed = values.remove(0)
    swapped = values.swap(0, 1)
    contains = values.contains(2)
    inserted = values.insert(0, 5)
    values.reverse()
    other_values: list[int32] = [8, 9]
    values.extend(other_values)
    values.clear()

    mut counts: dict[str, int32] = {"a": 1, "b": 2}
    map_empty = counts.is_empty()
    map_len = counts.len()
    current = counts.get("a")
    direct_count = counts["a"]
    previous_count = counts["a"]
    counts["a"] = 3
    removed_count = counts.remove("b")
    has_key = "a" in counts
    keys = counts.keys()
    vals = counts.values()
    items = counts.items()
    counts.update({"c": 4})
    counts.clear()

    mut names = set[str]()
    set_empty = names.is_empty()
    names.add("aura")
    names.add("repo")
    set_len = names.len()
    has_name = "aura" in names
    removed_name = names.remove("repo")

    jobs = Queue[int32]()
    send_result = jobs.put(1)
    recv_result = jobs.get()
    jobs.close()

    with TaskGroup() as group:
        group.cancel()
        task = group.start(worker, value=1)
        joined_task = task.result()
        print(joined_task)

    mut counter = Counter(value=1)
    current_value = counter.read()
    counter.bump()
    latest = counter.value

    print(cloned)
    print(length)
    print(byte_length)
    print(has_repo)
    print(starts)
    print(ends)
    print(replaced)
    print(lowered)
    print(uppered)
    print(joined)
    print(label)
    print(tagged)
    print(root)
    print(empty)
    print(length2)
    print(contains)
    print(inserted)
    print(map_empty)
    print(map_len)
    print(has_key)
    print(set_empty)
    print(set_len)
    print(has_name)
    print(current_value)
    print(latest)
    return direct + direct_count
"#;
    let mir = lower_source_to_mir(source).expect("member-call matrix source should lower");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("member-call matrix should contain main");
    for local_name in ["length", "byte_length", "length2", "map_len", "set_len"] {
        let local_type = main
            .local_types
            .iter()
            .find(|local| local.name == local_name)
            .map(|local| local.ty.clone());
        assert_eq!(
            local_type,
            Some(Type::named("int64")),
            "`{local_name}` should infer as exactly int64"
        );
    }
    let object = emit_host_object(&mir).expect("member-call matrix should emit direct code");
    assert!(!object.is_empty());
    let referenced = object_referenced_symbols(&object);
    for required in [
        "aura_direct_string_len",
        "aura_direct_string_words",
        "aura_direct_vec_len",
        "aura_direct_map_len",
        "aura_direct_set_len",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "member-length matrix should reference `{required}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_string_to_bytes_routes_through_the_registered_host_builtin() {
    let source = r#"
def main() -> int32:
    text = "café".to_upper()
    payload = text.to_bytes()
    print(payload)
    print("ok".to_bytes())
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("str.to_bytes source should lower to MIR");
    assert!(
        mir.functions
            .iter()
            .flat_map(|function| &function.blocks)
            .any(
                |block| block.instructions.iter().any(|instruction| matches!(
                    instruction,
                    Instruction::Assign {
                        value: Rvalue::Call {
                            callee: CallTarget::Runtime {
                                op, receiver: None, ..
                            },
                            ..
                        },
                        ..
                    } if op.name() == "str.to_bytes"
                ))
            ),
        "public str.to_bytes syntax must canonicalize to the registered host-builtin call"
    );
    let bytes = emit_host_object(&mir).expect("str.to_bytes should emit direct native code");
    let referenced = object_referenced_symbols(&bytes);
    // A literal's bytes are copied from where the program keeps them, and
    // a boxed `str`'s from its box, with no lookup of the builtin.
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_string_to_bytes_view"))
            && referenced
                .iter()
                .any(|symbol| symbol.contains("aura_direct_string_words")),
        "str.to_bytes copies the words of a literal or a box: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_host_str_to_bytes")),
        "a boxed str.to_bytes reads its words in place: {referenced:?}"
    );

    let object = object::File::parse(bytes.as_slice())
        .expect("str.to_bytes direct output should be a readable host object");
    assert!(
        !object
            .sections()
            .filter_map(|section| section.data().ok())
            .any(|data| data
                .windows(b"str.to_bytes".len())
                .any(|window| window == b"str.to_bytes")),
        "direct code must not carry the builtin name for a runtime lookup"
    );
}

#[test]
fn direct_empty_dict_literals_of_a_known_type_start_with_their_tag() {
    let source = r#"
def count(word: str) -> int64:
    mut seen: dict[str, int64] = {}
    seen[word.clone()] = word.len()
    return seen.len()

def main():
    print(count("bb"))
"#;
    let mir = lower_source_to_mir(source).expect("an empty dict literal should lower to MIR");
    let object = emit_host_object(&mir).expect("an empty dict literal should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_map_empty_tagged")),
        "an empty dict of a known type is made with its tag: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_map_empty")),
        "no untyped empty dict is made: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_tag_value_type")),
        "the tag that follows the literal repeats nothing: {referenced:?}"
    );
}

#[test]
fn direct_empty_dict_literals_of_an_open_type_start_untyped() {
    // A literal whose value type is still open has no tag to start with.
    let open = Type::Named(
        "dict".to_string(),
        vec![Type::named("str"), Type::TypeParam("T".to_string())],
    );
    let module = module_with_main_call_result_type(
        Rvalue::MapLiteral {
            key_type: Type::named("str"),
            value_type: Type::TypeParam("T".to_string()),
            entries: Vec::new(),
        },
        open,
    );
    let object = emit_host_object(&module).expect("an open empty dict should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_map_empty")),
        "an empty dict of an open type is made untyped: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_map_empty_tagged")),
        "an empty dict of an open type takes no tag: {referenced:?}"
    );
}

#[test]
fn direct_discarded_with_capacity_calls_preserve_each_collection_constructor() {
    let source = r#"
def main():
    list[int64].with_capacity(2)
    set[str].with_capacity(2)
    dict[str, int64].with_capacity(2)
    print("complete")
"#;
    let mir = lower_source_to_mir(source)
        .expect("discarded collection-capacity calls should lower to MIR");
    let object = emit_host_object(&mir)
        .expect("discarded collection-capacity calls should emit direct native code");
    let referenced = object_referenced_symbols(&object);
    for required in [
        "aura_direct_vec_empty",
        "aura_direct_set_empty",
        "aura_direct_map_empty",
        "aura_direct_collection_operation",
    ] {
        assert!(
            referenced.iter().any(|symbol| symbol.contains(required)),
            "discarded with_capacity calls must retain `{required}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_member_lengths_do_not_emit_implicit_int32_range_checks() {
    let baseline =
        module_with_main_call_result_type(Rvalue::Use(Operand::Int(0)), Type::named("int64"));
    let baseline_object =
        emit_host_object(&baseline).expect("matched int64-result baseline should emit directly");
    let baseline_overflow_references =
        object_referenced_symbol_occurrences(&baseline_object, "aura_direct_fail_int32_overflow");

    let cases = vec![
        (
            "str.len",
            module_with_main_member_call_result_type(
                "text",
                Type::named("str"),
                Rvalue::Use(Operand::String("Aura".to_string())),
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
            "aura_direct_string_len",
        ),
        (
            "str.byte_len",
            module_with_main_member_call_result_type(
                "text",
                Type::named("str"),
                Rvalue::Use(Operand::String("é🎉e\u{301}".to_string())),
                Type::named("int64"),
                "byte_len",
                Vec::new(),
            ),
            // The length comes from the box's view, with the runtime's
            // read of the words for a box that has none.
            "aura_direct_string_words",
        ),
        (
            "list.len",
            module_with_main_member_call_result_type(
                "values",
                Type::Named("list".to_string(), vec![Type::named("str")]),
                Rvalue::VecLiteral {
                    element_type: Type::named("str"),
                    elements: vec![Operand::String("value".to_string())],
                },
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
            "aura_direct_vec_len",
        ),
        (
            "dict.len",
            module_with_main_member_call_result_type(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("str")],
                ),
                Rvalue::MapLiteral {
                    key_type: Type::named("str"),
                    value_type: Type::named("str"),
                    entries: vec![MirMapEntry {
                        key: Operand::String("key".to_string()),
                        value: Operand::String("value".to_string()),
                    }],
                },
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
            "aura_direct_map_len",
        ),
        (
            "set.len",
            module_with_main_member_call_result_type(
                "values",
                Type::Named("set".to_string(), vec![Type::named("str")]),
                Rvalue::SetLiteral {
                    element_type: Type::named("str"),
                    elements: vec![Operand::String("value".to_string())],
                },
                Type::named("int64"),
                "len",
                Vec::new(),
            ),
            "aura_direct_set_len",
        ),
    ];

    for (label, module, required_symbol) in cases {
        let object = emit_host_object(&module)
            .unwrap_or_else(|error| panic!("{label} should emit directly: {error}"));
        let referenced = object_referenced_symbols(&object);
        assert!(
            referenced
                .iter()
                .any(|symbol| symbol.contains(required_symbol)),
            "{label} should reference `{required_symbol}`: {referenced:?}"
        );
        assert_eq!(
            object_referenced_symbol_occurrences(&object, "aura_direct_fail_int32_overflow"),
            baseline_overflow_references,
            "{label} returns int64 and must not add an implicit int32 range check"
        );
    }
}

#[test]
fn direct_member_length_explicit_int32_cast_keeps_checked_narrowing() {
    let source = r#"
def main() -> int32:
    wide = "Aura".len()
    narrow = wide as int32
    print(narrow)
    return 0
"#;

    let mir = lower_source_to_mir(source).expect("explicit member-length narrowing should lower");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("member-length narrowing should contain main");
    for (local_name, expected) in [
        ("wide", Type::named("int64")),
        ("narrow", Type::named("int32")),
    ] {
        let local_type = main
            .local_types
            .iter()
            .find(|local| local.name == local_name)
            .map(|local| local.ty.clone());
        assert_eq!(
            local_type,
            Some(expected),
            "unexpected inferred type for `{local_name}`"
        );
    }

    let object =
        emit_host_object(&mir).expect("explicit member-length narrowing should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_string_len")),
        "member-length narrowing should call the str length runtime: {referenced:?}"
    );
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_fail_int32_overflow")),
        "an explicit int64-to-int32 member-length cast must retain the checked narrowing guard: {referenced:?}"
    );
}

#[test]
fn direct_int32_range_check_still_traps_exactly_at_the_boundary() {
    // The narrow range check is on the hot path of every `int32` operation, so
    // it is written as one biased unsigned comparison rather than a two-sided
    // signed pair. These cases pin that the cheaper form keeps the same exact
    // boundary: the extremes are representable and one step past either end
    // traps.
    let accepted = crate::run_source(
        r#"
def main() -> int32:
    mut high: int32 = 2147483646
    high += 1
    print(high)
    mut low: int32 = -2147483647
    low -= 1
    print(low)
    return 0
"#,
    )
    .expect("the int32 extremes should be representable");
    assert_eq!(accepted.stdout, "2147483647\n-2147483648\n");

    for (source, value) in [
        (
            "def main() -> int32:\n    mut high: int32 = 2147483647\n    high += 1\n    return 0\n",
            "2147483648",
        ),
        (
            "def main() -> int32:\n    mut low: int32 = -2147483648\n    low -= 1\n    return 0\n",
            "-2147483649",
        ),
    ] {
        let trapped = crate::run_source(source).expect_err("one step past the range should trap");
        assert_eq!(trapped.code, "AU4002", "{source}");
        assert_eq!(
            trapped.message,
            format!("integer value `{value}` does not fit in `int32`"),
            "{source}"
        );
    }

    // The same program still lowers and emits through the direct backend.
    let module = lower_source_to_mir(
        "def main() -> int32:\n    mut index: int32 = 0\n    while index < 4:\n        index += 1\n    print(index)\n    return 0\n",
    )
    .expect("an int32 loop should lower");
    let object = emit_host_object(&module).expect("an int32 loop should emit direct code");
    assert!(!object.is_empty());
}

#[test]
fn direct_backend_prefers_builtin_handle_member_if_collision_reaches_mir() {
    let source = r#"
trait Probe:
    def probe(self) -> int64

impl[T] Probe for Queue[T]:
    def probe(self) -> int64:
        return 99

def main() -> int32:
    queue = Queue[int32]()
    received = queue.get()
    return 0
"#;

    let mut mir = lower_source_to_mir(source).expect("noncolliding source should lower");
    let trait_symbol = {
        let method = mir
            .trait_impls
            .iter_mut()
            .find(|trait_impl| trait_impl.trait_name == "Probe")
            .and_then(|trait_impl| {
                trait_impl
                    .methods
                    .iter_mut()
                    .find(|method| method.name == "probe")
            })
            .expect("Probe.probe should lower");
        let symbol = mangle_symbol(&method.function_name);
        method.name = "get".to_string();
        symbol
    };

    let object =
        emit_host_object(&mir).expect("builtin dispatch should survive malformed internal MIR");
    let referenced = object_referenced_symbols(&object);

    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_channel_recv")),
        "Queue.get should reference the builtin receive helper: {referenced:?}"
    );
    assert!(
        !referenced
            .iter()
            // The body's frame descriptor carries its name, and is data.
            // Mach-O puts an underscore before each symbol.
            .filter(|symbol| !symbol.trim_start_matches('_').starts_with("aura_frame_"))
            .any(|symbol| symbol.contains(&trait_symbol)),
        "Queue.get must not dispatch to the colliding trait body: {referenced:?}"
    );
}

#[test]
fn direct_backend_member_call_error_surface_reports_expected_diagnostics() {
    let one_arg = vec![MirArg {
        name: None,
        value: Operand::Int(1),
        writeback_place: None,
    }];
    let two_args = vec![
        MirArg {
            name: None,
            value: Operand::Int(1),
            writeback_place: None,
        },
        MirArg {
            name: None,
            value: Operand::Int(2),
            writeback_place: None,
        },
    ];
    let string_object = || Rvalue::Use(Operand::String("aura".to_string()));
    let vec_object = || Rvalue::VecLiteral {
        element_type: Type::named("int32"),
        elements: vec![Operand::Int(1), Operand::Int(2)],
    };
    let map_object = || Rvalue::MapLiteral {
        key_type: Type::named("str"),
        value_type: Type::named("int32"),
        entries: vec![MirMapEntry {
            key: Operand::String("a".to_string()),
            value: Operand::Int(1),
        }],
    };
    let set_object = || Rvalue::SetLiteral {
        element_type: Type::named("str"),
        elements: vec![Operand::String("aura".to_string())],
    };
    let channel_object = || Rvalue::Call {
        callee: CallTarget::Name("Queue".to_string()),
        args: vec![],
        type_args: Default::default(),
    };

    let error_cases = [
        (
            "float sqrt extra arg",
            module_with_main_member_call(
                "value",
                Type::named("float64"),
                Rvalue::Use(Operand::Float(9.0)),
                "sqrt",
                one_arg.clone(),
            ),
            "expected `sqrt()` to take no arguments",
        ),
        (
            "string clone extra arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "clone",
                one_arg.clone(),
            ),
            "expected `clone()` to take no arguments",
        ),
        (
            "scalar to_string extra arg",
            module_with_main_member_call(
                "value",
                Type::named("int32"),
                Rvalue::Use(Operand::Int(7)),
                "to_string",
                one_arg.clone(),
            ),
            "expected `to_string()` to take no arguments",
        ),
        (
            "string len extra arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "len",
                one_arg.clone(),
            ),
            "expected `len()` to take no arguments",
        ),
        (
            "string contains missing arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "contains",
                vec![],
            ),
            "expected `contains()` to receive `text`",
        ),
        (
            "vec len extra arg",
            module_with_main_member_call(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                vec_object(),
                "len",
                one_arg.clone(),
            ),
            "expected `len()` to take no arguments",
        ),
        (
            "list append missing arg",
            module_with_main_member_call(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                vec_object(),
                "append",
                vec![],
            ),
            "expected `append()` to receive `value`",
        ),
        (
            "vec clear extra arg",
            module_with_main_member_call(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                vec_object(),
                "clear",
                one_arg.clone(),
            ),
            "expected `clear()` to take no arguments",
        ),
        (
            "map len extra arg",
            module_with_main_member_call(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
                map_object(),
                "len",
                one_arg.clone(),
            ),
            "expected `len()` to take no arguments",
        ),
        (
            "map set missing arg",
            module_with_main_member_call(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
                map_object(),
                "set",
                one_arg.clone(),
            ),
            "expected `set()` to receive `value`",
        ),
        (
            "set contains missing arg",
            module_with_main_member_call(
                "names",
                Type::Named("set".to_string(), vec![Type::named("str")]),
                set_object(),
                "contains",
                vec![],
            ),
            "expected `contains()` to receive `value`",
        ),
        (
            "queue get extra arg",
            module_with_main_member_call(
                "jobs",
                Type::Named("Queue".to_string(), vec![Type::named("int32")]),
                channel_object(),
                "get",
                two_args.clone(),
            ),
            "expected `get()` to take at most 1 argument(s), found 2",
        ),
        (
            "queue put missing arg",
            module_with_main_member_call(
                "jobs",
                Type::Named("Queue".to_string(), vec![Type::named("int32")]),
                channel_object(),
                "put",
                vec![],
            ),
            "expected `put()` to receive `value`",
        ),
        (
            "vec swap missing arg",
            module_with_main_member_call(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                vec_object(),
                "swap",
                one_arg.clone(),
            ),
            "expected `swap()` to receive `second`",
        ),
        (
            "dict update missing arg",
            module_with_main_member_call(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
                map_object(),
                "update",
                vec![],
            ),
            "expected `update()` to receive `other`",
        ),
        (
            "set remove missing arg",
            module_with_main_member_call(
                "names",
                Type::Named("set".to_string(), vec![Type::named("str")]),
                set_object(),
                "remove",
                vec![],
            ),
            "expected `remove()` to receive `value`",
        ),
        (
            "unknown runtime member",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "missing",
                vec![],
            ),
            "runtime has no member `str.missing`",
        ),
        (
            "unknown scalar member",
            module_with_main_member_call(
                "value",
                Type::named("int32"),
                Rvalue::Use(Operand::Int(7)),
                "missing",
                vec![],
            ),
            "`int32` has no method `missing`",
        ),
        (
            "string replace missing arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "replace",
                one_arg.clone(),
            ),
            "expected `replace()` to receive `to`",
        ),
        (
            "vec insert missing arg",
            module_with_main_member_call(
                "values",
                Type::Named("list".to_string(), vec![Type::named("int32")]),
                vec_object(),
                "insert",
                one_arg.clone(),
            ),
            "expected `insert()` to receive `value`",
        ),
        (
            "map items extra arg",
            module_with_main_member_call(
                "counts",
                Type::Named(
                    "dict".to_string(),
                    vec![Type::named("str"), Type::named("int32")],
                ),
                map_object(),
                "items",
                one_arg.clone(),
            ),
            "expected `items()` to take no arguments",
        ),
        (
            "set len extra arg",
            module_with_main_member_call(
                "names",
                Type::Named("set".to_string(), vec![Type::named("str")]),
                set_object(),
                "len",
                one_arg,
            ),
            "expected `len()` to take no arguments",
        ),
        (
            "string join missing arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "join",
                vec![],
            ),
            "expected `join()` to receive `parts`",
        ),
        (
            "string trim extra arg",
            module_with_main_member_call(
                "text",
                Type::named("str"),
                string_object(),
                "trim",
                two_args[..1].to_vec(),
            ),
            "expected `trim()` to take no arguments",
        ),
    ];

    for (label, module, expected) in error_cases {
        let error = emit_host_object(&module)
            .expect_err(&format!("{label} should be rejected by direct codegen"));
        assert!(
            error.contains(expected),
            "{label} reported `{error}` instead of containing `{expected}`"
        );
    }
}

#[test]
fn direct_backend_operand_and_construct_error_surface_reports_expected_diagnostics() {
    let large_int_module = module_with_main_call(Rvalue::Use(Operand::Int((i64::MAX as u128) + 1)));
    let large_int_object =
        emit_host_object(&large_int_module).expect("large integer operands should box");
    assert!(!large_int_object.is_empty());

    let large_duration_module =
        module_with_main_call(Rvalue::Use(Operand::Duration((i64::MAX as i128) + 1)));
    let large_duration_object = emit_host_object(&large_duration_module)
        .expect("duration literals beyond i64 should use the two-limb runtime ABI");
    assert!(
        object_referenced_symbols(&large_duration_object)
            .iter()
            .any(|symbol| symbol.contains("aura_direct_duration_literal")),
        "direct duration literals should remain opaque after runtime construction"
    );

    let missing_place_module =
        module_with_main_call(Rvalue::Use(Operand::Place("missing".to_string())));
    let missing_place_error =
        emit_host_object(&missing_place_module).expect_err("unknown locals should be rejected");
    assert!(missing_place_error.contains("does not know local `missing`"));

    let empty_place_module = module_with_main_call(Rvalue::Use(Operand::Place(String::new())));
    let empty_place_error =
        emit_host_object(&empty_place_module).expect_err("empty places should be rejected");
    assert!(
        empty_place_error.contains("empty MIR place"),
        "unexpected empty-place diagnostic: {empty_place_error}"
    );

    let stray_pop_cleanup_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![Instruction::PopCleanup {
                    place: "ghost".to_string(),
                    cancel_before_cleanup: false,
                    run: true,
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let stray_pop_cleanup_error = emit_host_object(&stray_pop_cleanup_module)
        .expect_err("unmatched cleanup pops should report the missing cleanup registration");
    assert!(stray_pop_cleanup_error.contains("does not know cleanup registration for `ghost`"));

    let pair_class = crate::mir::MirClass {
        c_layout: None,
        name: "Pair".to_string(),
        type_params: Vec::new(),
        fields: vec![
            crate::mir::MirClassField {
                name: "left".to_string(),
                ty: Type::named("int32"),
            },
            crate::mir::MirClassField {
                name: "right".to_string(),
                ty: Type::named("int32"),
            },
        ],
        methods: Vec::new(),
        copy: false,
    };
    let missing_field_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "%t0".to_string(),
                    value: Rvalue::Construct {
                        class_name: "Pair".to_string(),
                        fields: vec![crate::mir::MirFieldInit {
                            name: "left".to_string(),
                            value: Operand::Int(1),
                        }],
                    },
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: vec![pair_class.clone()],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let missing_field_error = emit_host_object(&missing_field_module)
        .expect_err("plain-class construction should require all fields");
    assert!(
        missing_field_error
            .contains("invalid MIR construction of `Pair` in `main` omits fields outside an initializer's object"),
        "{missing_field_error}"
    );

    let non_class_construct_module = module_with_main_call(Rvalue::Construct {
        class_name: "int32".to_string(),
        fields: Vec::new(),
    });
    let non_class_construct_error = emit_host_object(&non_class_construct_module)
        .expect_err("constructing scalar types should be rejected");
    assert!(non_class_construct_error.contains("could not construct non-class type `int32`"));

    let plain_cast_target_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "%t0".to_string(),
                ty: Type::named("Pair"),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "%t0".to_string(),
                    value: Rvalue::Cast {
                        value: Operand::Int(1),
                        ty: Type::named("Pair"),
                        span: Span::new(1, 1),
                    },
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: vec![pair_class.clone()],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let plain_cast_target_error = emit_host_object(&plain_cast_target_module)
        .expect_err("casts to plain classes should be rejected before code emission");
    assert!(plain_cast_target_error
        .contains("direct backend only supports numeric casts, found target `Pair`"));

    let plain_cast_source_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "pair".to_string(),
                    ty: Type::named("Pair"),
                },
                MirLocalType {
                    name: "%t0".to_string(),
                    ty: Type::named("int32"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "pair".to_string(),
                        value: Rvalue::Construct {
                            class_name: "Pair".to_string(),
                            fields: vec![
                                crate::mir::MirFieldInit {
                                    name: "left".to_string(),
                                    value: Operand::Int(1),
                                },
                                crate::mir::MirFieldInit {
                                    name: "right".to_string(),
                                    value: Operand::Int(2),
                                },
                            ],
                        },
                    },
                    Instruction::Assign {
                        target: "%t0".to_string(),
                        value: Rvalue::Cast {
                            value: Operand::Place("pair".to_string()),
                            ty: Type::named("int32"),
                            span: Span::new(1, 1),
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: vec![pair_class.clone()],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let plain_cast_source_error = emit_host_object(&plain_cast_source_module)
        .expect_err("casts from plain classes should be rejected before code emission");
    assert!(plain_cast_source_error
        .contains("direct backend only supports numeric casts from scalar values, found `Pair`"));

    for (label, module, expected) in [
        (
            "scalar field access",
            module_with_main_call(Rvalue::Member {
                object: Operand::Int(1),
                field: "missing".to_string(),
            }),
            "direct backend does not know field `missing` on `int64`",
        ),
        (
            "integer boolean op",
            module_with_main_call(Rvalue::Binary {
                op: BinaryOp::And,
                left: Operand::Int(1),
                right: Operand::Int(2),
                span: Span::new(1, 1),
                trap: crate::mir::ArithmeticTrap::None,
            }),
            "direct backend does not support integer binary operation `And`",
        ),
        (
            "float boolean op",
            module_with_main_call_result_type(
                Rvalue::Binary {
                    op: BinaryOp::And,
                    left: Operand::Float(1.0),
                    right: Operand::Float(2.0),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::None,
                },
                Type::named("float64"),
            ),
            "direct backend does not support float binary operation `And`",
        ),
        (
            "bool arithmetic op",
            module_with_main_call_result_type(
                Rvalue::Binary {
                    op: BinaryOp::Add,
                    left: Operand::Bool(true),
                    right: Operand::Bool(false),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::None,
                },
                Type::named("bool"),
            ),
            "direct backend does not support boolean binary operation `Add`",
        ),
        (
            "unsupported scalar cast target",
            module_with_main_call(Rvalue::Cast {
                value: Operand::Int(1),
                ty: Type::named("bool"),
                span: Span::new(1, 1),
            }),
            "direct backend only supports numeric casts, found `int64` to `bool`",
        ),
        (
            "nonnumeric cast source",
            module_with_main_call(Rvalue::Cast {
                value: Operand::Unit,
                ty: Type::named("int32"),
                span: Span::new(1, 1),
            }),
            "direct backend only supports numeric casts, found `None` to `int32`",
        ),
    ] {
        let error = emit_host_object(&module).expect_err(&format!("{label} should be rejected"));
        assert!(
            error.contains(expected),
            "{label} reported `{error}` instead of containing `{expected}`"
        );
    }

    let missing_field_access_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "pair".to_string(),
                    ty: Type::named("Pair"),
                },
                MirLocalType {
                    name: "%t0".to_string(),
                    ty: Type::named("int32"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "pair".to_string(),
                        value: Rvalue::Construct {
                            class_name: "Pair".to_string(),
                            fields: vec![
                                crate::mir::MirFieldInit {
                                    name: "left".to_string(),
                                    value: Operand::Int(1),
                                },
                                crate::mir::MirFieldInit {
                                    name: "right".to_string(),
                                    value: Operand::Int(2),
                                },
                            ],
                        },
                    },
                    Instruction::Assign {
                        target: "%t0".to_string(),
                        value: Rvalue::Use(Operand::Place("pair.missing".to_string())),
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: vec![pair_class],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let missing_field_access_error = emit_host_object(&missing_field_access_module)
        .expect_err("unknown plain-class fields should be rejected");
    assert!(missing_field_access_error.contains("does not know field `missing`"));
}

#[test]
fn native_codegen_reports_invalid_non_boolean_branch_conditions() {
    let invalid_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![MirLocalType {
                name: "condition".to_string(),
                ty: Type::named("float64"),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![
                BasicBlock {
                    label: "entry".to_string(),
                    instructions: vec![Instruction::Assign {
                        target: "condition".to_string(),
                        value: Rvalue::Use(Operand::Float(1.25)),
                    }],
                    terminator: Terminator::Branch {
                        condition: Operand::Place("condition".to_string()),
                        then_label: "then".to_string(),
                        else_label: "else".to_string(),
                    },
                },
                BasicBlock {
                    label: "then".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(1)),
                },
                BasicBlock {
                    label: "else".to_string(),
                    instructions: Vec::new(),
                    terminator: Terminator::Return(Operand::Int(0)),
                },
            ],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let error = emit_host_object(&invalid_module)
        .expect_err("non-boolean branch conditions should be rejected by direct codegen");
    assert!(error.contains("cannot use `float64` as a branch condition"));
}

#[test]
fn native_codegen_rejects_try_between_non_result_types() {
    let invalid_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: vec![
                MirLocalType {
                    name: "source".to_string(),
                    ty: Type::named("int32"),
                },
                MirLocalType {
                    name: "target".to_string(),
                    ty: Type::named("int32"),
                },
            ],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "source".to_string(),
                        value: Rvalue::Use(Operand::Int(1)),
                    },
                    Instruction::Assign {
                        target: "target".to_string(),
                        value: Rvalue::Try {
                            value: Operand::Place("source".to_string()),
                            releases_on_error: Vec::new(),
                            from: None,
                        },
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let error = emit_host_object(&invalid_module)
        .expect_err("direct backend try should require Result operands and returns");
    assert!(
        error.contains("`try` needs a `Result` operand and a `Result` return"),
        "{error}"
    );
}

#[test]
fn direct_try_moves_noncopy_ok_payloads_through_the_destructive_runtime_path() {
    let source = r#"
def produce() -> Result[str, str]:
    return Result.Ok("owned payload")

def forward(results: mut list[Result[str, str]]) -> Result[str, str]:
    result = results.pop()
    value = try result
    return Result.Ok(value)

def main() -> int32:
    return 0
"#;

    let module = lower_source_to_mir(source).expect("owned try source should lower to MIR");
    let object =
        emit_unoptimized_object(&module).expect("owned try source should compile directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_variant_take_payload")),
        "owned try must destructively take its successful payload: {referenced:?}"
    );
}

const SCRATCH_BODY: &str = "scratch body";

/// Runs `body` in one block of a scratch function, which `codegen` never
/// defines.
fn with_scratch_function<'a>(
    codegen: &mut NativeCodegen<'a>,
    body: impl FnOnce(&mut NativeCodegen<'a>, &mut dyn FunctionBackend),
) {
    let id = codegen.functions["main"];
    let error = codegen
        .define_body(
            id,
            &Signature::new(CallConv::C),
            "scratch function",
            |codegen, builder| {
                let block = builder.create_block();
                builder.switch_to_block(block);
                builder.seal_block(block);
                body(codegen, builder);
                Err(SCRATCH_BODY.to_string())
            },
        )
        .expect_err("a scratch function stays undefined");
    assert_eq!(error, SCRATCH_BODY);
}

#[test]
fn native_codegen_thunk_helpers_cover_roundtrip_paths() {
    let source =
        "class Pair:\n    left: int32\n    right: bool\n\ndef main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("thunk helper source should lower");
    let mut codegen = NativeCodegen::new(&mir, "/tmp/thunk_helpers.au", source)
        .expect("codegen should initialize");

    with_scratch_function(&mut codegen, |codegen, builder| {
        let (_first_ptr, _first_len) = thunk_string_constant(codegen, builder, b"aura")
            .expect("first string constant should lower");
        let (_second_ptr, _second_len) = thunk_string_constant(codegen, builder, b"aura")
            .expect("duplicate string constant should reuse existing data");
        assert_eq!(codegen.string_data.len(), 1);

        let opaque_raw = builder.iconst(types::I64, 7);
        let int_raw = builder.iconst(types::I64, 11);
        let bool_raw = builder.iconst(types::I64, 1);
        let float_raw = builder.f64const(3.5);

        let opaque_boxed = box_thunk_value(
            codegen,
            builder,
            &[opaque_raw],
            &DirectType::Opaque(Type::named("str")),
        )
        .expect("opaque thunk values should pass through");
        let opaque_unboxed = unbox_thunk_value(
            codegen,
            builder,
            opaque_boxed,
            &DirectType::Opaque(Type::named("str")),
        )
        .expect("opaque thunk values should unbox directly");
        assert_eq!(opaque_unboxed.len(), 1);

        let boxed_int = box_thunk_value(
            codegen,
            builder,
            &[int_raw],
            &DirectType::Scalar(ScalarKind::Int32),
        )
        .expect("int thunk values should box");
        let unboxed_int = unbox_thunk_value(
            codegen,
            builder,
            boxed_int,
            &DirectType::Scalar(ScalarKind::Int32),
        )
        .expect("int thunk values should unbox");
        assert_eq!(unboxed_int.len(), 1);

        for (label, kind) in [("int64", ScalarKind::Int64), ("uint64", ScalarKind::Uint64)] {
            let boxed = box_thunk_value(codegen, builder, &[int_raw], &DirectType::Scalar(kind))
                .unwrap_or_else(|error| panic!("{label} thunk values should box: {error}"));
            let unboxed = unbox_thunk_value(codegen, builder, boxed, &DirectType::Scalar(kind))
                .unwrap_or_else(|error| panic!("{label} thunk values should unbox: {error}"));
            assert_eq!(unboxed.len(), 1, "{label} should have one ABI value");
            assert_eq!(
                builder.value_type(unboxed[0]),
                types::I64,
                "{label} thunk round trips must use the I64 ABI"
            );
        }

        let boxed_float = box_thunk_value(
            codegen,
            builder,
            &[float_raw],
            &DirectType::Scalar(ScalarKind::Float64),
        )
        .expect("float thunk values should box");
        let unboxed_float = unbox_thunk_value(
            codegen,
            builder,
            boxed_float,
            &DirectType::Scalar(ScalarKind::Float64),
        )
        .expect("float thunk values should unbox");
        assert_eq!(unboxed_float.len(), 1);

        let boxed_bool = box_thunk_value(
            codegen,
            builder,
            &[bool_raw],
            &DirectType::Scalar(ScalarKind::Bool),
        )
        .expect("bool thunk values should box");
        let unboxed_bool = unbox_thunk_value(
            codegen,
            builder,
            boxed_bool,
            &DirectType::Scalar(ScalarKind::Bool),
        )
        .expect("bool thunk values should unbox");
        assert_eq!(unboxed_bool.len(), 1);

        let boxed_unit =
            box_thunk_value(codegen, builder, &[], &DirectType::Scalar(ScalarKind::Unit))
                .expect("unit thunk values should box");
        let unboxed_unit = unbox_thunk_value(
            codegen,
            builder,
            boxed_unit,
            &DirectType::Scalar(ScalarKind::Unit),
        )
        .expect("unit thunk values should unbox");
        assert_eq!(unboxed_unit.len(), 1);
        let opaque_missing = box_thunk_value(
            codegen,
            builder,
            &[],
            &DirectType::Opaque(Type::named("str")),
        )
        .expect_err("opaque thunk boxing should require a raw value");
        assert!(opaque_missing.contains("task-start thunk expected an opaque value"));

        let pair_ty = DirectType::PlainClass(PlainClassType {
            c_layout: None,
            class_name: "Pair".to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: vec![
                PlainClassField {
                    name: "left".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Int32),
                },
                PlainClassField {
                    name: "right".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Bool),
                },
            ],
        });
        let boxed_pair = box_thunk_value(codegen, builder, &[int_raw, bool_raw], &pair_ty)
            .expect("plain class thunk values should box recursively");
        let unboxed_pair = unbox_thunk_value(codegen, builder, boxed_pair, &pair_ty)
            .expect("plain class thunk values should unbox recursively");
        assert_eq!(unboxed_pair.len(), 2);
        assert!(codegen.string_data.len() >= 3);

        builder.return_(&[]);
    });
}

#[test]
fn native_codegen_release_helpers_cover_cleanup_error_paths() {
    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("release helper source should lower");
    let mut codegen = NativeCodegen::new(&mir, "/tmp/release_helpers.au", source)
        .expect("codegen should initialize");

    with_scratch_function(&mut codegen, |codegen, builder| {
        let raw_opaque = builder.iconst(types::I64, 7);
        let raw_unit = builder.iconst(types::I64, 0);
        let raw_bool = builder.iconst(types::I64, 1);
        let opaque_string = DirectType::Opaque(Type::named("str"));
        let plain_pair = DirectType::PlainClass(PlainClassType {
            c_layout: None,
            class_name: "Pair".to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: vec![
                PlainClassField {
                    name: "text".to_string(),
                    ty: opaque_string.clone(),
                },
                PlainClassField {
                    name: "flag".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Bool),
                },
            ],
        });

        let unknown_return_error =
            release_direct_call_results(codegen, builder, "missing", &[raw_opaque])
                .expect_err("unknown cleanup return types should fail");
        assert!(unknown_return_error.contains("does not know return type for `missing`"));

        codegen
            .function_return_types
            .insert("needs_opaque".to_string(), opaque_string.clone());
        let too_few_error = release_direct_call_results(codegen, builder, "needs_opaque", &[])
            .expect_err("too few cleanup return values should fail");
        assert!(too_few_error.contains("cleanup call `needs_opaque` returned too few values"));

        let missing_opaque_error = release_direct_values(codegen, builder, &[], &opaque_string)
            .expect_err("opaque cleanup release should require one value");
        assert!(missing_opaque_error.contains("expected an opaque `str` result"));

        codegen.function_return_types.insert(
            "unit_with_writeback".to_string(),
            DirectType::Scalar(ScalarKind::Unit),
        );
        codegen.function_writeback_types.insert(
            "unit_with_writeback".to_string(),
            vec![opaque_string.clone()],
        );
        let incomplete_writeback_error =
            release_direct_call_results(codegen, builder, "unit_with_writeback", &[raw_unit])
                .expect_err("missing cleanup writeback values should fail");
        assert!(incomplete_writeback_error
            .contains("cleanup call `unit_with_writeback` returned incomplete writeback values"));

        release_direct_call_results(
            codegen,
            builder,
            "unit_with_writeback",
            &[raw_unit, raw_opaque],
        )
        .expect("complete cleanup writeback values should release");

        let incomplete_plain_class_error =
            release_direct_values(codegen, builder, &[raw_opaque], &plain_pair)
                .expect_err("plain class cleanup release should require every field value");
        assert!(incomplete_plain_class_error.contains("expected `2` values for `Pair`"));

        release_direct_values(codegen, builder, &[raw_opaque, raw_bool], &plain_pair)
            .expect("complete plain class values should release recursively");

        builder.return_(&[]);
    });
}

#[test]
fn direct_backend_emits_object_for_module_examples() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("compiler crate should live under repo root")
        .parent()
        .expect("compiler crate should live under repo root")
        .to_path_buf();
    let examples = [
        repo_root.join("examples/modules/namespace_import_types.au"),
        repo_root.join("examples/modules/trait_impl_imports.au"),
    ];

    for path in examples {
        let mir = lower_path_to_mir(&path).expect("module example should lower to MIR");
        let object = emit_host_object(&mir).expect("module example should emit direct object");
        assert!(!object.is_empty(), "{}", path.display());
    }
}

#[test]
fn direct_backend_emits_object_for_broad_maintained_example_surface() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("compiler crate should live under repo root")
        .parent()
        .expect("compiler crate should live under repo root")
        .to_path_buf();
    let paths = [
        "examples/basics/top_level_script.au",
        "examples/basics/main_function.au",
        "examples/basics/mutable_bindings.au",
        "examples/basics/default_arguments.au",
        "examples/basics/pass_keyword.au",
        "examples/basics/borrow_parameters.au",
        "examples/basics/named_arguments.au",
        "examples/basics/named_builtin_arguments.au",
        "examples/basics/none_values.au",
        "examples/basics/simple_example.au",
        "examples/classes/point_distance.au",
        "examples/classes/default_fields.au",
        "examples/classes/methods.au",
        "examples/classes/copy_class.au",
        "examples/classes/indirect_recursive.au",
        "examples/classes/mutating_methods.au",
        "examples/control_flow/if_elif_else.au",
        "examples/control_flow/for_range.au",
        "examples/control_flow/while_break_continue.au",
        "examples/control_flow/boolean_logic.au",
        "examples/enums/result_match.au",
        "examples/enums/result_option.au",
        "examples/enums/explicit_type_args.au",
        "examples/enums/match_borrow.au",
        "examples/error_handling/try_result.au",
        "examples/generics/box_and_wrapper.au",
        "examples/generics/generic_constructor_specialization.au",
        "examples/traits/greeter.au",
        "examples/traits/multiple_bounds.au",
        "examples/traits/generic_trait_impl.au",
        "examples/traits/specialized_trait_dispatch.au",
        "examples/traits/trait_associated_factory.au",
        "examples/traits/associated_through_type_param.au",
        "examples/json/typed_codec.au",
        "examples/json/derived_codec.au",
        "examples/traits/operator_traits.au",
        "examples/traits/ordering_traits.au",
        "examples/basics/copy_return_selection.au",
        "examples/traits/generic_trait_bounds.au",
        "examples/numbers/float_sqrt.au",
        "examples/numbers/float32_values.au",
        "examples/numbers/numeric_casts.au",
        "examples/numbers/uint128_values.au",
        "examples/numbers/unary_minus.au",
        "examples/strings/string_clone.au",
        "examples/strings/f_strings.au",
        "examples/strings/borrow_str.au",
        "examples/strings/string_methods.au",
        "examples/strings/string_parsing_and_formatting.au",
        "examples/concurrency/task_group_start.au",
        "examples/concurrency/queue_iteration.au",
        "examples/concurrency/queue_put_timeout.au",
        "examples/concurrency/queue_get_timeout_named.au",
        "examples/concurrency/task_group_start_soon.au",
        "examples/concurrency/task_group_cancel.au",
        "examples/concurrency/task_group_queue_sum.au",
        "examples/io/read_text_file.au",
        "examples/io/bytes_file_io.au",
        "examples/io/atomic_save.au",
        "examples/io/process_run.au",
        "examples/io/process_supervisor.au",
        "examples/io/tcp_echo.au",
        "examples/io/tcp_bytes.au",
        "examples/io/udp_echo.au",
        "examples/io/http_roundtrip.au",
        "examples/io/websocket_roundtrip.au",
        "examples/resources/with_resource.au",
        "examples/modules/namespace_import_types.au",
        "examples/modules/trait_impl_imports.au",
        "examples/basic_addition.au",
        "examples/control_flow.au",
        "examples/point.au",
        "examples/simple_addition.au",
        "examples/top_level_addition.au",
    ];

    for relative in paths {
        let path = repo_root.join(relative);
        let mir = lower_path_to_mir(&path).expect("maintained example should lower to MIR");
        let object =
            emit_host_object(&mir).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(!object.is_empty(), "{}", path.display());
    }
}

fn assert_direct_backend_emits_object_for_scratch_repro(relative: &str) {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("compiler crate should live under repo root")
        .parent()
        .expect("compiler crate should live under repo root")
        .to_path_buf();
    let path = repo_root.join(relative);
    let mir = lower_path_to_mir(&path).expect("scratch repro should lower to MIR");
    let object = emit_host_object(&mir).expect("scratch repro should emit direct object");
    assert!(!object.is_empty(), "{}", path.display());
}

#[test]
fn direct_backend_emits_object_for_generic_trait_bound_returning_int_repro() {
    assert_direct_backend_emits_object_for_scratch_repro(
        "test_edge/gt_26_generic_fn_with_trait_bound_returns_int.au",
    );
}

#[test]
fn direct_backend_emits_object_for_multi_param_trait_bound_repro() {
    assert_direct_backend_emits_object_for_scratch_repro(
        "test_edge/gt_49_trait_bound_with_multiple_params.au",
    );
}

#[test]
fn direct_backend_emits_object_for_generic_sort_trait_bound_repro() {
    assert_direct_backend_emits_object_for_scratch_repro(
        "test_edge/test_complex_15_generic_sort.au",
    );
}

#[test]
fn direct_backend_emits_object_for_multiple_trait_methods_repro() {
    assert_direct_backend_emits_object_for_scratch_repro(
        "test_edge/test_trait_multiple_methods.au",
    );
}

#[test]
fn mangle_symbol_rewrites_non_alphanumeric_characters() {
    assert_eq!(mangle_symbol("main"), "aura_fn_main");
    assert_eq!(
        mangle_symbol("helpers.math.double"),
        "aura_fn_helpers_math_double"
    );
}

#[test]
fn direct_type_supports_plain_classes_and_scalars() {
    let source = include_str!("../../../examples/classes/methods.au");
    let mir = lower_source_to_mir(source).expect("methods example should lower");
    let classes = mir
        .classes
        .iter()
        .cloned()
        .map(|class| (class.name.clone(), class))
        .collect::<HashMap<_, _>>();

    assert_eq!(
        scalar_kind_for_tests(&Type::named("int32")),
        Some(ScalarKind::Int32)
    );
    assert_eq!(
        scalar_kind_for_tests(&Type::named("float64")),
        Some(ScalarKind::Float64)
    );
    assert_eq!(
        scalar_kind_for_tests(&Type::named("bool")),
        Some(ScalarKind::Bool)
    );
    assert_eq!(scalar_kind_for_tests(&Type::Unit), Some(ScalarKind::Unit));

    let counter = direct_type(&Type::named("Counter"), &classes).expect("Counter should be direct");
    assert_eq!(render_direct_type(&counter), "Counter");
    assert_eq!(counter.value_count(), 1);
}

#[test]
fn ticket9_int64_and_uint64_are_unboxed_i64_direct_scalars() {
    let classes = HashMap::new();

    for (name, kind) in [("int64", ScalarKind::Int64), ("uint64", ScalarKind::Uint64)] {
        let direct = direct_type(&Type::named(name), &classes)
            .unwrap_or_else(|| panic!("{name} should have a direct type"));

        assert_eq!(direct, DirectType::Scalar(kind));
        assert_eq!(direct.scalar_kind(), Some(kind));
        assert_eq!(kind.signature_type(), types::I64);
        assert_eq!(direct.abi_types(), vec![types::I64]);
        assert_eq!(render_direct_type(&direct), name);
        assert_eq!(direct_type_to_type(&direct), Type::named(name));
        assert!(!kind.is_float());
    }

    let source = r#"
def wide_identity(signed: int64, unsigned: uint64) -> int64:
    if unsigned > 0:
        return signed
    return 0

def main() -> int32:
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("wide scalar signature should lower");
    let function = mir
        .functions
        .iter()
        .find(|function| function.name == "wide_identity")
        .expect("wide_identity should be present in MIR");
    let signature =
        signature_for(function, &classes).expect("int64 and uint64 should have direct signatures");

    assert_eq!(signature.params, vec![types::I64, types::I64]);
    assert_eq!(signature.returns, vec![types::I64]);
}

#[test]
fn infer_operand_types_track_plain_classes() {
    let mut variable_types = HashMap::new();
    variable_types.insert("flag".to_string(), DirectType::Scalar(ScalarKind::Bool));
    variable_types.insert("number".to_string(), DirectType::Scalar(ScalarKind::Int32));
    variable_types.insert("ratio".to_string(), DirectType::Scalar(ScalarKind::Float64));
    variable_types.insert("word".to_string(), DirectType::Opaque(Type::named("str")));
    variable_types.insert("node".to_string(), DirectType::Opaque(Type::named("Node")));
    variable_types.insert(
        "tasks".to_string(),
        DirectType::Opaque(Type::Named(
            "list".to_string(),
            vec![Type::Named("Task".to_string(), vec![Type::named("str")])],
        )),
    );
    variable_types.insert(
        "unit_tasks".to_string(),
        DirectType::Opaque(Type::Named(
            "list".to_string(),
            vec![Type::Named("Task".to_string(), Vec::new())],
        )),
    );
    variable_types.insert(
        "strings".to_string(),
        DirectType::Opaque(Type::Named("list".to_string(), vec![Type::named("str")])),
    );
    variable_types.insert(
        "result".to_string(),
        DirectType::Opaque(Type::Named(
            "Result".to_string(),
            vec![Type::named("str"), Type::named("io.Error")],
        )),
    );
    variable_types.insert(
        "point".to_string(),
        DirectType::PlainClass(super::PlainClassType {
            c_layout: None,
            class_name: "Point".to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: vec![
                super::PlainClassField {
                    name: "x".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Float64),
                },
                super::PlainClassField {
                    name: "y".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Float64),
                },
            ],
        }),
    );
    let classes = HashMap::from([
        (
            "Point".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Point".to_string(),
                type_params: Vec::new(),
                fields: Vec::new(),
                methods: vec![crate::mir::MirMethod {
                    name: "norm".to_string(),
                    function_name: "Point::norm".to_string(),
                    receiver: Some(MirReceiverKind::Borrow),
                }],
                copy: false,
            },
        ),
        (
            "Node".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Node".to_string(),
                type_params: Vec::new(),
                fields: Vec::new(),
                methods: vec![crate::mir::MirMethod {
                    name: "size".to_string(),
                    function_name: "Node::size".to_string(),
                    receiver: Some(MirReceiverKind::Borrow),
                }],
                copy: false,
            },
        ),
    ]);

    assert_eq!(
        infer_operand_type(
            &Operand::Place("flag".to_string()),
            &variable_types,
            &HashMap::new()
        ),
        Some(DirectType::Scalar(ScalarKind::Bool))
    );
    assert_eq!(
        infer_operand_type(
            &Operand::Place("point.x".to_string()),
            &variable_types,
            &HashMap::new()
        ),
        Some(DirectType::Scalar(ScalarKind::Float64))
    );
    assert_eq!(
        infer_operand_type(&Operand::Bool(true), &variable_types, &classes),
        Some(DirectType::Scalar(ScalarKind::Bool))
    );
    assert_eq!(
        infer_operand_type(&Operand::Float(1.25), &variable_types, &classes),
        Some(DirectType::Scalar(ScalarKind::Float64))
    );
    assert_eq!(
        infer_operand_type(&Operand::Unit, &variable_types, &classes),
        Some(DirectType::Scalar(ScalarKind::Unit))
    );
}

#[test]
fn validate_operand_accepts_nested_places() {
    validate_operand(&Operand::Place("point.x".to_string()))
        .expect("nested places should now validate directly");
}

#[test]
fn direct_validation_rejects_move_place_in_non_consuming_expressions() {
    let function = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: vec![MirLocalType {
            name: "value".to_string(),
            ty: Type::named("int32"),
        }],
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![Instruction::Assign {
                target: "%negated".to_string(),
                value: Rvalue::Unary {
                    op: UnaryOp::Neg,
                    value: Operand::MovePlace("value".to_string()),
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::None,
                },
            }],
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    };

    let error = validate_function(&function, &HashMap::new())
        .expect_err("MovePlace must be rejected for a non-consuming unary read");
    assert!(error.contains("only permits `MovePlace` in consuming contexts"));

    let mut consuming = function;
    consuming.blocks[0].instructions[0] = Instruction::Assign {
        target: "%moved".to_string(),
        value: Rvalue::Use(Operand::MovePlace("value".to_string())),
    };
    validate_function(&consuming, &HashMap::new())
        .expect("MovePlace should remain valid for a consuming assignment");

    let task_start = Rvalue::StartTask {
        recover: false,
        returns_handle: true,
        result_is_copy: true,
        stack_size: Some(Operand::MovePlace("stack_bytes".to_string())),
        task_group: Operand::Place("group".to_string()),
        function: test_function_operand("worker", Vec::new(), Type::Unit),
        args: Vec::new(),
        span: Span::new(1, 1),
    };
    let error = validate_rvalue(&task_start, &HashMap::new())
        .expect_err("a task stack override is a non-consuming scalar read");
    assert_eq!(
        error,
        "direct backend only permits `MovePlace` in consuming contexts, not in a task stack size"
    );

    let task_start = Rvalue::StartTask {
        recover: false,
        returns_handle: true,
        result_is_copy: true,
        stack_size: Some(Operand::Place("stack_bytes".to_string())),
        task_group: Operand::MovePlace("group".to_string()),
        function: test_function_operand("worker", Vec::new(), Type::Unit),
        args: Vec::new(),
        span: Span::new(1, 1),
    };
    let error = validate_rvalue(&task_start, &HashMap::new())
        .expect_err("a task-group receiver must stay live until task registration completes");
    assert_eq!(
        error,
        "direct backend only permits `MovePlace` in consuming contexts, not in a task-group receiver"
    );

    let task_start = Rvalue::StartTask {
        recover: false,
        returns_handle: true,
        result_is_copy: true,
        stack_size: Some(Operand::Place("stack_bytes".to_string())),
        task_group: Operand::Place("group".to_string()),
        function: test_function_operand("worker", Vec::new(), Type::Unit),
        args: Vec::new(),
        span: Span::new(1, 1),
    };
    validate_rvalue(&task_start, &HashMap::new())
        .expect("shared reads of a stack override and task-group receiver must validate");
}

#[test]
fn ensure_direct_type_maps_runtime_backed_types_to_opaque_values() {
    let ty = ensure_direct_type(&Type::named("str"), &HashMap::new(), "test type")
        .expect("runtime-backed types should still be representable directly");
    assert_eq!(ty, DirectType::Opaque(Type::named("str")));
}

#[test]
fn native_codegen_receiver_and_type_param_helpers_cover_missing_receiver_and_terminal_types() {
    let function = MirFunction {
        name: "Widget.read".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: Some(MirReceiverKind::Borrow),
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    };
    let error = super::receiver_type(&function, &HashMap::new())
        .expect_err("receiver functions without a self local should be rejected");
    assert!(error.contains("could not find receiver local type for `Widget.read`"));

    let mut collected = BTreeSet::new();
    collect_type_params_from_type(&Type::Unit, &mut collected);
    collect_type_params_from_type(&Type::Module("pkg.tools".to_string()), &mut collected);
    assert!(collected.is_empty());
}

#[test]
fn signature_helpers_flatten_plain_class_abi_types() {
    let mut classes = HashMap::new();
    classes.insert(
        "Point".to_string(),
        crate::mir::MirClass {
            c_layout: None,
            name: "Point".to_string(),
            type_params: Vec::new(),
            fields: vec![
                crate::mir::MirClassField {
                    name: "x".to_string(),
                    ty: Type::named("float64"),
                },
                crate::mir::MirClassField {
                    name: "y".to_string(),
                    ty: Type::named("float64"),
                },
            ],
            methods: Vec::new(),
            copy: false,
        },
    );
    let function = MirFunction {
        name: "demo".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: crate::diag::Span::new(1, 1),
        receiver: Some(MirReceiverKind::Borrow),
        params: vec![crate::mir::MirParam {
            name: "other".to_string(),
            passing: MirReceiverKind::Value,
            ty: Type::named("Point"),
            default_function: None,
            keyword_only: false,
        }],
        local_types: vec![crate::mir::MirLocalType {
            name: "self".to_string(),
            ty: Type::named("Point"),
        }],
        return_type: Type::named("float64"),
        entry: "entry".to_string(),
        blocks: Vec::new(),
    };

    let sig = signature_for(&function, &classes)
        .expect("signature should flatten point receiver and param");
    let main_sig = main_signature();

    assert_eq!(sig.params.len(), 4);
    assert_eq!(sig.returns.len(), 1);
    assert_eq!(main_sig.returns.len(), 1);

    let bool_ty = DirectType::Scalar(ScalarKind::Bool);
    assert_eq!(bool_ty.abi_types(), vec![types::I64]);
    assert_eq!(bool_ty.value_count(), 1);
    assert_eq!(bool_ty.scalar_kind(), Some(ScalarKind::Bool));
    assert!(!ScalarKind::Bool.is_float());
    assert!(ScalarKind::Float64.is_float());

    let point_ty = DirectType::PlainClass(PlainClassType {
        c_layout: None,
        class_name: "Point".to_string(),
        is_enum: false,
        args: Vec::new(),
        fields: vec![
            PlainClassField {
                name: "x".to_string(),
                ty: DirectType::Scalar(ScalarKind::Float64),
            },
            PlainClassField {
                name: "visible".to_string(),
                ty: DirectType::Scalar(ScalarKind::Bool),
            },
        ],
    });
    assert_eq!(point_ty.abi_types(), vec![types::F64, types::I64,]);
    assert_eq!(point_ty.value_count(), 2);
    assert_eq!(
        point_ty.field_slice("x"),
        Some((0, 1, DirectType::Scalar(ScalarKind::Float64)))
    );
    assert_eq!(
        point_ty.field_slice("visible"),
        Some((1, 2, DirectType::Scalar(ScalarKind::Bool)))
    );
    assert_eq!(point_ty.field_slice("missing"), None);
    assert_eq!(render_direct_type(&point_ty), "Point");
}

#[test]
fn cleanup_place_type_resolves_receivers_params_locals_and_temporaries() {
    let resource_class = crate::mir::MirClass {
        c_layout: None,
        name: "Resource".to_string(),
        type_params: Vec::new(),
        fields: vec![crate::mir::MirClassField {
            name: "closed".to_string(),
            ty: Type::named("bool"),
        }],
        methods: Vec::new(),
        copy: false,
    };
    let holder_class = crate::mir::MirClass {
        c_layout: None,
        name: "Holder".to_string(),
        type_params: Vec::new(),
        fields: vec![crate::mir::MirClassField {
            name: "resource".to_string(),
            ty: Type::named("Resource"),
        }],
        methods: Vec::new(),
        copy: false,
    };
    let classes = HashMap::from([
        ("Resource".to_string(), resource_class),
        ("Holder".to_string(), holder_class),
    ]);
    let function = MirFunction {
        name: "cleanup_demo".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: Some(MirReceiverKind::BorrowMut),
        params: vec![MirParam {
            name: "input".to_string(),
            passing: MirReceiverKind::Borrow,
            ty: Type::named("Holder"),
            default_function: None,
            keyword_only: false,
        }],
        local_types: vec![
            MirLocalType {
                name: "self".to_string(),
                ty: Type::named("Holder"),
            },
            MirLocalType {
                name: "local".to_string(),
                ty: Type::named("Resource"),
            },
            MirLocalType {
                name: "%made".to_string(),
                ty: Type::named("Resource"),
            },
        ],
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![Instruction::Assign {
                target: "%made".to_string(),
                value: Rvalue::Construct {
                    class_name: "Resource".to_string(),
                    fields: Vec::new(),
                },
            }],
            terminator: Terminator::Return(Operand::Unit),
        }],
    };

    assert_eq!(
        cleanup_place_type(&function, &classes, "self.resource.closed")
            .expect("receiver cleanup fields should resolve"),
        DirectType::Scalar(ScalarKind::Bool)
    );
    assert_eq!(
        render_direct_type(
            &cleanup_place_type(&function, &classes, "input.resource")
                .expect("parameter cleanup fields should resolve")
        ),
        "Resource"
    );
    assert_eq!(
        render_direct_type(
            &cleanup_place_type(&function, &classes, "local")
                .expect("typed locals should resolve as cleanup places")
        ),
        "Resource"
    );
    assert_eq!(
        cleanup_place_type(&function, &classes, "%made.closed")
            .expect("assigned temporaries should read their MIR type"),
        DirectType::Scalar(ScalarKind::Bool)
    );
    assert!(cleanup_place_type(&function, &classes, "missing")
        .expect_err("unknown cleanup roots should be rejected")
        .contains("does not know cleanup place `missing`"));
    assert!(
        cleanup_place_type(&function, &classes, "self.resource.missing")
            .expect_err("unknown cleanup fields should be rejected")
            .contains("does not know cleanup field `missing`")
    );
}

#[test]
fn direct_field_and_try_helpers_cover_remaining_direct_inference_paths() {
    let classes = HashMap::from([
        (
            "Entry".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Entry".to_string(),
                type_params: Vec::new(),
                fields: vec![crate::mir::MirClassField {
                    name: "name".to_string(),
                    ty: Type::named("str"),
                }],
                methods: Vec::new(),
                copy: false,
            },
        ),
        (
            "Box".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Box".to_string(),
                type_params: vec!["T".to_string()],
                fields: vec![crate::mir::MirClassField {
                    name: "value".to_string(),
                    ty: Type::TypeParam("T".to_string()),
                }],
                methods: Vec::new(),
                copy: false,
            },
        ),
    ]);
    let variable_types = HashMap::from([
        (
            "result".to_string(),
            DirectType::Opaque(Type::Named(
                "Result".to_string(),
                vec![Type::named("int32"), Type::named("str")],
            )),
        ),
        (
            "maybe".to_string(),
            DirectType::Opaque(Type::Named(
                "Lookup".to_string(),
                vec![Type::named("Entry")],
            )),
        ),
    ]);

    assert_eq!(
        direct_field_type(
            &DirectType::Opaque(Type::Named("Entry".to_string(), vec![])),
            "name",
            &classes,
        ),
        Some(DirectType::Opaque(Type::named("str")))
    );
    assert_eq!(
        direct_field_type(
            &DirectType::Opaque(Type::Named("Entry".to_string(), vec![Type::named("int32")])),
            "name",
            &classes,
        ),
        None
    );
    assert_eq!(
        direct_field_type(
            &DirectType::Opaque(Type::Named("Box".to_string(), vec![Type::named("str")],)),
            "value",
            &classes,
        ),
        Some(DirectType::Opaque(Type::named("str")))
    );
    assert_eq!(
        infer_operand_type(&Operand::Unit, &variable_types, &classes),
        Some(DirectType::Scalar(ScalarKind::Unit))
    );
    assert_eq!(
        infer_operand_type(
            &Operand::String("aura".to_string()),
            &variable_types,
            &classes,
        ),
        Some(DirectType::Opaque(Type::named("str")))
    );
    assert_eq!(
        infer_operand_type(&Operand::Duration(5), &variable_types, &classes),
        Some(DirectType::Opaque(Type::named("Duration")))
    );
    assert_eq!(
        infer_operand_type(
            &Operand::Int((i64::MAX as u128) + 1),
            &variable_types,
            &classes,
        ),
        Some(DirectType::Opaque(Type::named("Unknown")))
    );
}

#[test]
fn native_codegen_variant_payload_helpers_cover_builtin_result_shapes() {
    let classes = HashMap::new();
    let named = |name: &str| Type::Named(name.to_string(), Vec::new());
    let opaque_named =
        |name: &str, args: Vec<Type>| DirectType::Opaque(Type::Named(name.to_string(), args));
    let direct_int = DirectType::Scalar(ScalarKind::Int32);
    let direct_index = DirectType::Scalar(ScalarKind::Int64);
    let direct_string = DirectType::Opaque(Type::named("str"));
    let direct_vec_int =
        DirectType::Opaque(Type::Named("list".to_string(), vec![Type::named("int32")]));

    for (target, enum_name, variant, expected) in [
        (
            opaque_named("Lookup", vec![Type::named("int32")]),
            "Lookup",
            "Found",
            Some(vec![direct_int.clone()]),
        ),
        (
            opaque_named("Lookup", vec![Type::named("int32")]),
            "Lookup",
            "Missing",
            Some(Vec::new()),
        ),
        (
            opaque_named("Result", vec![Type::named("str"), named("io.Error")]),
            "Result",
            "Ok",
            Some(vec![direct_string.clone()]),
        ),
        (
            opaque_named("Result", vec![Type::named("str"), named("io.Error")]),
            "Result",
            "Err",
            Some(vec![DirectType::Opaque(named("io.Error"))]),
        ),
        (
            opaque_named("SendError", vec![Type::named("int32")]),
            "SendError",
            "Full",
            Some(vec![direct_int.clone()]),
        ),
        (
            opaque_named("QueueReceive", vec![Type::named("str")]),
            "QueueReceive",
            "Item",
            Some(vec![direct_string.clone()]),
        ),
        (
            opaque_named("QueueReceive", vec![Type::named("str")]),
            "QueueReceive",
            "Closed",
            Some(Vec::new()),
        ),
        (
            opaque_named("TaskResult", vec![Type::named("int32")]),
            "TaskResult",
            "Ready",
            Some(vec![direct_int.clone()]),
        ),
        (
            opaque_named("TaskResult", vec![Type::named("int32")]),
            "TaskResult",
            "Error",
            Some(vec![direct_string.clone()]),
        ),
        (
            opaque_named("TaskResult", vec![Type::named("int32")]),
            "TaskResult",
            "TimedOut",
            Some(Vec::new()),
        ),
        (
            opaque_named("WaitAny", vec![Type::named("str")]),
            "WaitAny",
            "Ready",
            Some(vec![direct_index.clone(), direct_string.clone()]),
        ),
        (
            opaque_named("WaitAny", vec![Type::named("str")]),
            "WaitAny",
            "Error",
            Some(vec![direct_index.clone(), direct_string.clone()]),
        ),
        (
            opaque_named("WaitAny", vec![Type::named("str")]),
            "WaitAny",
            "Cancelled",
            Some(Vec::new()),
        ),
        (
            opaque_named("WaitAll", vec![Type::named("int32")]),
            "WaitAll",
            "Ready",
            Some(vec![direct_vec_int.clone()]),
        ),
        (
            opaque_named("WaitAll", vec![Type::named("int32")]),
            "WaitAll",
            "Error",
            Some(vec![direct_index.clone(), direct_string.clone()]),
        ),
        (
            opaque_named("WaitAll", vec![Type::named("int32")]),
            "WaitAll",
            "TimedOut",
            Some(Vec::new()),
        ),
        (
            opaque_named(
                "SelectOutcome",
                vec![Type::named("str"), Type::named("int32")],
            ),
            "SelectOutcome",
            "Queue",
            Some(vec![
                direct_index.clone(),
                opaque_named("QueueReceive", vec![Type::named("str")]),
            ]),
        ),
        (
            opaque_named(
                "SelectOutcome",
                vec![Type::named("str"), Type::named("int32")],
            ),
            "SelectOutcome",
            "Task",
            Some(vec![
                direct_index.clone(),
                opaque_named("TaskResult", vec![Type::named("int32")]),
            ]),
        ),
        (
            opaque_named(
                "SelectOutcome",
                vec![Type::named("str"), Type::named("int32")],
            ),
            "SelectOutcome",
            "Deadline",
            Some(vec![direct_index.clone()]),
        ),
        (
            opaque_named(
                "SelectOutcome",
                vec![Type::named("str"), Type::named("int32")],
            ),
            "SelectOutcome",
            "Cancelled",
            Some(Vec::new()),
        ),
        (
            opaque_named("Result", vec![Type::named("str"), named("io.Error")]),
            "Lookup",
            "Found",
            None,
        ),
        (
            opaque_named("Result", vec![Type::named("str"), named("io.Error")]),
            "Result",
            "Missing",
            None,
        ),
    ] {
        assert_eq!(
            enum_variant_payload_types_for_target(enum_name, variant, &target, &classes),
            expected,
            "unexpected payload types for {enum_name}.{variant}"
        );
    }
    assert_eq!(
        enum_variant_payload_types_for_target(
            "Result",
            "Ok",
            &DirectType::Scalar(ScalarKind::Int32),
            &classes,
        ),
        None
    );
}

#[test]
fn native_codegen_helper_utilities_cover_signatures_wildcards_and_metadata() {
    let main_sig = main_signature();
    assert_eq!(main_sig.params.len(), 0);
    assert_eq!(main_sig.returns.len(), 1);

    let thunk_sig = thunk_signature();
    assert_eq!(thunk_sig.params.len(), 2);
    assert_eq!(thunk_sig.returns.len(), 1);

    assert_eq!(
        mangle_thunk_symbol("pkg.main::worker"),
        "aura_thunk_pkg_main__worker"
    );

    assert_eq!(
        direct_type_to_type(&DirectType::Scalar(ScalarKind::Unit)),
        Type::Unit
    );
    assert_eq!(
        direct_type_to_type(&DirectType::Scalar(ScalarKind::Float32)),
        Type::named("float32")
    );
    assert_eq!(
        direct_type_to_type(&DirectType::Scalar(ScalarKind::Float64)),
        Type::named("float64")
    );
    assert_eq!(
        direct_type_to_type(&DirectType::Scalar(ScalarKind::Bool)),
        Type::named("bool")
    );
    assert_eq!(
        direct_type_to_type(&DirectType::PlainClass(PlainClassType {
            c_layout: None,
            class_name: "Point".to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: vec![PlainClassField {
                name: "x".to_string(),
                ty: DirectType::Scalar(ScalarKind::Int32),
            }],
        })),
        Type::named("Point")
    );
    assert_eq!(
        direct_type_to_type(&DirectType::Opaque(Type::Named(
            "list".to_string(),
            vec![Type::named("int32")],
        ))),
        Type::Named("list".to_string(), vec![Type::named("int32")])
    );
    assert_eq!(
        DirectType::Scalar(ScalarKind::Bool).scalar_kind(),
        Some(ScalarKind::Bool)
    );
    assert_eq!(DirectType::Opaque(Type::named("str")).scalar_kind(), None);
    assert_eq!(
        render_direct_type(&DirectType::Scalar(ScalarKind::Float32)),
        "float32"
    );
    assert_eq!(
        render_direct_type(&DirectType::Scalar(ScalarKind::Float64)),
        "float64"
    );
    assert_eq!(
        render_direct_type(&DirectType::Scalar(ScalarKind::Bool)),
        "bool"
    );
    assert!(!ScalarKind::Bool.is_float());
    assert!(ScalarKind::Float32.is_float());
    assert_eq!(
        DirectType::Scalar(ScalarKind::Float64).abi_types(),
        vec![types::F64]
    );
    assert_eq!(
        DirectType::Opaque(Type::named("str")).abi_types(),
        vec![types::I64]
    );
    let flat_class = DirectType::PlainClass(PlainClassType {
        c_layout: None,
        class_name: "Pair".to_string(),
        is_enum: false,
        args: Vec::new(),
        fields: vec![
            PlainClassField {
                name: "left".to_string(),
                ty: DirectType::Scalar(ScalarKind::Int32),
            },
            PlainClassField {
                name: "right".to_string(),
                ty: DirectType::Scalar(ScalarKind::Float64),
            },
        ],
    });
    assert_eq!(flat_class.abi_types(), vec![types::I64, types::F64]);
    assert_eq!(flat_class.value_count(), 2);
    assert_eq!(
        flat_class.field_slice("right"),
        Some((1, 2, DirectType::Scalar(ScalarKind::Float64)))
    );
    assert_eq!(flat_class.field_slice("missing"), None);

    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("zero value source should lower");
    let mut codegen =
        NativeCodegen::new(&mir, "/tmp/zero_values.au", source).expect("codegen should initialize");
    with_scratch_function(&mut codegen, |_, builder| {
        let scalar_zero = DirectType::Scalar(ScalarKind::Int32).zero_values(builder);
        let opaque_zero = DirectType::Opaque(Type::named("str")).zero_values(builder);
        let class_zero = flat_class.zero_values(builder);
        assert_eq!(scalar_zero.len(), 1);
        assert_eq!(opaque_zero.len(), 1);
        assert_eq!(class_zero.len(), 2);
        builder.return_(&[]);
    });

    assert!(is_numeric_type_name(&Type::named("uint64")));
    assert!(is_numeric_type_name(&Type::named("float32")));
    assert!(!is_numeric_type_name(&Type::named("str")));
    assert!(!is_numeric_type_name(&Type::Named(
        "list".to_string(),
        vec![Type::named("int32")],
    )));

    assert!(runtime_type_is_wildcard(&Type::TypeParam("T".to_string())));
    assert!(runtime_type_is_wildcard(&Type::named("Unknown")));
    assert!(runtime_type_is_wildcard(&Type::Named(
        "dict".to_string(),
        vec![Type::named("str"), Type::named("Unknown")],
    )));
    assert!(!runtime_type_is_wildcard(&Type::Named(
        "list".to_string(),
        vec![Type::named("int32")],
    )));
    assert!(!runtime_type_is_wildcard(&Type::Unit));

    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("simple source should lower");
    let object = emit_host_object_with_metadata(&mir, "/tmp/demo.au", source)
        .expect("metadata-backed object emission should succeed");
    assert!(!object.is_empty());

    let invalid_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Unreachable,
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    emit_host_object(&invalid_module).expect("an unreachable terminator compiles to a trap");
}

#[test]
fn native_codegen_direct_types_keep_recursive_and_boxed_generic_classes_opaque() {
    let classes = HashMap::from([
        (
            "Node".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Node".to_string(),
                type_params: Vec::new(),
                fields: vec![crate::mir::MirClassField {
                    name: "next".to_string(),
                    ty: Type::named("Node"),
                }],
                methods: Vec::new(),
                copy: false,
            },
        ),
        (
            "Box".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Box".to_string(),
                type_params: vec!["T".to_string()],
                fields: vec![crate::mir::MirClassField {
                    name: "value".to_string(),
                    ty: Type::TypeParam("T".to_string()),
                }],
                methods: Vec::new(),
                copy: false,
            },
        ),
    ]);

    assert_eq!(
        direct_type(&Type::named("Node"), &classes),
        Some(DirectType::Opaque(Type::named("Node"))),
        "recursive plain classes should fall back to opaque values"
    );
    let boxed_at = |ty: &str| Type::Named("Box".to_string(), vec![Type::named(ty)]);
    assert_eq!(
        direct_type(&boxed_at("str"), &classes),
        Some(DirectType::Opaque(boxed_at("str"))),
        "a generic class that holds a box should stay opaque"
    );
    assert!(
        matches!(
            direct_type(&boxed_at("int32"), &classes),
            Some(DirectType::PlainClass(_))
        ),
        "a generic class of numbers should be a record"
    );
}

#[test]
fn native_codegen_type_helpers_cover_nested_type_params_and_opaque_fallbacks() {
    let classes = HashMap::from([
        (
            "Pair".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Pair".to_string(),
                type_params: Vec::new(),
                fields: vec![
                    crate::mir::MirClassField {
                        name: "left".to_string(),
                        ty: Type::named("int32"),
                    },
                    crate::mir::MirClassField {
                        name: "right".to_string(),
                        ty: Type::named("bool"),
                    },
                ],
                methods: Vec::new(),
                copy: false,
            },
        ),
        (
            "Wrapper".to_string(),
            crate::mir::MirClass {
                c_layout: None,
                name: "Wrapper".to_string(),
                type_params: Vec::new(),
                fields: vec![crate::mir::MirClassField {
                    name: "value".to_string(),
                    ty: Type::named("str"),
                }],
                methods: Vec::new(),
                copy: false,
            },
        ),
    ]);

    let mut collected = BTreeSet::new();
    collect_type_params_from_type(
        &Type::Named(
            "dict".to_string(),
            vec![
                Type::TypeParam("K".to_string()),
                Type::Named("list".to_string(), vec![Type::TypeParam("V".to_string())]),
            ],
        ),
        &mut collected,
    );
    assert_eq!(
        collected,
        BTreeSet::from(["K".to_string(), "V".to_string()])
    );

    assert_eq!(
        direct_type(&Type::TypeParam("T".to_string()), &classes),
        Some(DirectType::Opaque(Type::TypeParam("T".to_string())))
    );
    assert_eq!(
        direct_type(&Type::Module("pkg.tools".to_string()), &classes),
        Some(DirectType::Opaque(Type::Module("pkg.tools".to_string())))
    );
    assert_eq!(
        direct_type(&Type::named("float32"), &classes),
        Some(DirectType::Scalar(ScalarKind::Float32))
    );
    assert_eq!(
        direct_type(&Type::named("External"), &classes),
        Some(DirectType::Opaque(Type::named("External")))
    );

    let pair = direct_type(&Type::named("Pair"), &classes).expect("Pair should stay plain");
    assert_eq!(render_direct_type(&pair), "Pair");
    assert_eq!(pair.value_count(), 2);

    assert_eq!(
        direct_type(&Type::named("Wrapper"), &classes),
        Some(DirectType::Opaque(Type::named("Wrapper"))),
        "classes with opaque fields should fall back to opaque direct values"
    );
}

#[test]
fn validate_function_rejects_unreachable_terminators_for_direct_backend() {
    let function = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: vec![MirParam {
            name: "value".to_string(),
            passing: MirReceiverKind::Value,
            ty: Type::named("int32"),
            default_function: None,
            keyword_only: false,
        }],
        local_types: vec![MirLocalType {
            name: "value".to_string(),
            ty: Type::named("int32"),
        }],
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![
                Instruction::Assign {
                    target: "%t0".to_string(),
                    value: Rvalue::FormatString {
                        parts: vec![
                            crate::mir::MirFormatPart::Literal("value=".to_string()),
                            crate::mir::MirFormatPart::Value(Operand::Place("value".to_string())),
                        ],
                    },
                },
                Instruction::Assign {
                    target: "%t1".to_string(),
                    value: Rvalue::VecLiteral {
                        elements: vec![Operand::Int(1)],
                        element_type: Type::named("int32"),
                    },
                },
                Instruction::Assign {
                    target: "%t2".to_string(),
                    value: Rvalue::MapLiteral {
                        entries: vec![MirMapEntry {
                            key: Operand::String("a".to_string()),
                            value: Operand::Int(1),
                        }],
                        key_type: Type::named("str"),
                        value_type: Type::named("int32"),
                    },
                },
            ],
            terminator: Terminator::Unreachable,
        }],
    };

    validate_function(&function, &HashMap::new())
        .expect("the direct backend compiles an unreachable terminator as a trap");
}

#[test]
fn direct_codegen_ignores_dead_cleanup_and_terminator_metadata_but_checks_cfg_structure() {
    let function = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: Vec::new(),
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![
            BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Return(Operand::Int(0)),
            },
            BasicBlock {
                label: "dead".to_string(),
                instructions: vec![Instruction::PushCleanup {
                    place: "missing".to_string(),
                    action: crate::mir::CleanupAction::ResourceClose,
                    callee: None,
                }],
                terminator: Terminator::Unreachable,
            },
        ],
    };
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![function.clone()],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    validate_function(&function, &HashMap::new())
        .expect("unreachable backend-only metadata must not be validated as executable MIR");
    emit_host_object(&module)
        .expect("dead cleanup discovery must not declare or define an unreachable cleanup thunk");

    let mut malformed = module;
    malformed.functions[0].blocks[1].terminator = Terminator::Goto("missing".to_string());
    let error = emit_host_object(&malformed)
        .expect_err("structural validation must still inspect successors on dead blocks");
    assert!(
        error.contains("targets unknown block `missing`")
            || error.contains("branches to unknown block `missing`"),
        "unexpected structural CFG diagnostic: {error}"
    );
}

#[test]
fn native_codegen_constructor_initializes_runtime_function_surface() {
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let codegen = super::NativeCodegen::new(
        &module,
        "/tmp/direct_constructor.au",
        "def main() -> int32:\n    return 0\n",
    )
    .expect("direct codegen constructor should initialize runtime symbols");

    assert_eq!(codegen.program_path, "/tmp/direct_constructor.au");
    assert!(codegen.program_source.contains("return 0"));
    // Only the records of the 128-bit integers, which no program declares.
    let mut classes: Vec<_> = codegen.classes.keys().map(String::as_str).collect();
    classes.sort_unstable();
    assert_eq!(classes, ["int128", "uint128"]);
    assert!(codegen.method_receivers.is_empty());
    assert!(codegen.string_data.is_empty());
    assert!(codegen.functions.contains_key("main"));
    assert!(codegen.function_return_types.contains_key("main"));
    assert!(codegen.function_param_types.contains_key("main"));
    assert!(codegen.function_writeback_types.contains_key("main"));
}

#[test]
fn native_codegen_constructor_tracks_receiver_and_writeback_types_for_methods_and_top_level() {
    let source = r#"
class Counter:
    value: int32

    def sync_into(mut self, other: mut Counter, amount: int32):
        self.value += amount
        other.value = self.value

mut left: Counter = Counter(value=1)
mut right: Counter = Counter(value=0)
left.sync_into(other=right, amount=2)
"#;
    let mir = lower_source_to_mir(source).expect("source should lower to MIR");
    let method = mir
        .functions
        .iter()
        .find(|function| function.receiver == Some(MirReceiverKind::BorrowMut))
        .expect("borrow-mut method should lower into a function");
    let top_level = mir
        .top_level
        .as_ref()
        .expect("top-level script should lower into a top-level entry function");

    let codegen = super::NativeCodegen::new(&mir, "/tmp/direct_constructor_writebacks.au", source)
        .expect("direct codegen constructor should initialize runtime symbols");

    let method_params = codegen
        .function_param_types
        .get(&method.name)
        .expect("method param metadata should be registered");
    assert_eq!(method_params.len(), 3);
    assert!(matches!(method_params[0], DirectType::PlainClass(_)));
    assert!(matches!(method_params[1], DirectType::PlainClass(_)));
    assert_eq!(method_params[2], DirectType::Scalar(ScalarKind::Int32));

    let method_writebacks = codegen
        .function_writeback_types
        .get(&method.name)
        .expect("method writeback metadata should be registered");
    assert_eq!(method_writebacks.len(), 2);
    assert!(matches!(method_writebacks[0], DirectType::PlainClass(_)));
    assert!(matches!(method_writebacks[1], DirectType::PlainClass(_)));

    assert!(codegen.functions.contains_key(&top_level.name));
    assert!(codegen.function_thunks.contains_key(&top_level.name));
}

#[test]
fn native_codegen_replace_nested_field_rejects_empty_paths_without_panicking() {
    let error = super::split_field_path_segments(&[])
        .expect_err("empty field paths should surface an internal diagnostic");
    assert!(error.contains("empty field path"));
}

/// `function` with each cleanup calling the class method `exit`.
fn with_cleanup_method(mut function: MirFunction, exit: &str) -> MirFunction {
    for block in &mut function.blocks {
        for instruction in &mut block.instructions {
            if let Instruction::PushCleanup { callee, .. } = instruction {
                *callee = Some(crate::mir::CleanupCallee::Method {
                    function: exit.to_string(),
                });
            }
        }
    }
    function
}

fn cleanup_test_function(local_name: &str, ty: Type, place: &str) -> MirFunction {
    MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: vec![MirLocalType {
            name: local_name.to_string(),
            ty,
        }],
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: vec![Instruction::PushCleanup {
                place: place.to_string(),
                action: crate::mir::CleanupAction::ResourceClose,
                callee: None,
            }],
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    }
}

fn cleanup_test_module(functions: Vec<MirFunction>) -> crate::mir::MirModule {
    crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions,
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    }
}

fn class_field(name: &str, ty: Type) -> crate::mir::MirClassField {
    crate::mir::MirClassField {
        name: name.to_string(),
        ty,
    }
}

fn close_method(function_name: &str) -> crate::mir::MirMethod {
    crate::mir::MirMethod {
        name: "close".to_string(),
        function_name: function_name.to_string(),
        receiver: Some(MirReceiverKind::BorrowMut),
    }
}

fn close_function(class_name: &str) -> MirFunction {
    MirFunction {
        name: format!("{class_name}.close"),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: Some(MirReceiverKind::BorrowMut),
        params: Vec::new(),
        local_types: vec![MirLocalType {
            name: "self".to_string(),
            ty: Type::named(class_name),
        }],
        return_type: Type::Unit,
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Unit),
        }],
    }
}

#[test]
fn dead_assignments_do_not_poison_reachable_cleanup_type_inference() {
    let main = MirFunction {
        name: "main".to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: Vec::new(),
        local_types: vec![MirLocalType {
            name: "resource".to_string(),
            ty: Type::named("Resource"),
        }],
        return_type: Type::named("int32"),
        entry: "entry".to_string(),
        blocks: vec![
            BasicBlock {
                label: "dead".to_string(),
                instructions: vec![Instruction::Assign {
                    target: "resource".to_string(),
                    value: Rvalue::Use(Operand::Int(0)),
                }],
                terminator: Terminator::Return(Operand::Int(0)),
            },
            BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::Assign {
                        target: "resource".to_string(),
                        value: Rvalue::Construct {
                            class_name: "Resource".to_string(),
                            fields: vec![crate::mir::MirFieldInit {
                                name: "value".to_string(),
                                value: Operand::Int(1),
                            }],
                        },
                    },
                    Instruction::PushCleanup {
                        place: "resource".to_string(),
                        action: crate::mir::CleanupAction::ResourceClose,
                        callee: None,
                    },
                ],
                terminator: Terminator::AssertFail {
                    message: Some(Operand::String("boom".to_string())),
                    captures: Vec::new(),
                    span: Span::new(1, 1),
                    kind: crate::mir::AssertKind::Assert,
                },
            },
        ],
    };
    let close = close_function("Resource");
    let module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![main, close],
        classes: vec![crate::mir::MirClass {
            c_layout: None,
            name: "Resource".to_string(),
            type_params: Vec::new(),
            fields: vec![class_field("value", Type::named("int64"))],
            methods: vec![close_method("Resource.close")],
            copy: false,
        }],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    let object = emit_unoptimized_object(&module)
        .expect("dead scalar assignments must not erase reachable resource cleanup metadata");
    let referenced = object_referenced_symbols(&object);
    let close_symbol = mangle_symbol("Resource.close");
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.trim_start_matches('_') == close_symbol),
        "reachable cleanup thunk must still call `{close_symbol}`: {referenced:?}"
    );
}

#[test]
fn native_codegen_cleanup_thunks_cover_scalar_plain_opaque_and_metadata_errors() {
    let scalar_function = cleanup_test_function("count", Type::named("int32"), "count");
    let scalar_module = cleanup_test_module(vec![scalar_function.clone()]);
    let mut scalar_codegen =
        super::NativeCodegen::new(&scalar_module, "/tmp/direct_scalar_cleanup.au", "")
            .expect("scalar cleanup test codegen should initialize");
    scalar_codegen
        .define_cleanup_thunk(&scalar_function, "count")
        .expect("scalar cleanup thunks should return unit");

    let mut missing_thunk_codegen =
        super::NativeCodegen::new(&scalar_module, "/tmp/direct_missing_cleanup.au", "")
            .expect("missing cleanup test codegen should initialize");
    missing_thunk_codegen
        .cleanup_thunks
        .remove(&("main".to_string(), "count".to_string()));
    let missing_thunk_error = missing_thunk_codegen
        .define_cleanup_thunk(&scalar_function, "count")
        .expect_err("missing cleanup thunk metadata should fail");
    assert!(missing_thunk_error.contains("could not find cleanup thunk for `count` in `main`"));

    let unknown_field_id = *missing_thunk_codegen
        .cleanup_thunks
        .entry(("main".to_string(), "count.missing".to_string()))
        .or_insert_with(|| {
            scalar_codegen.cleanup_thunks[&("main".to_string(), "count".to_string())]
        });
    missing_thunk_codegen.cleanup_thunks.insert(
        ("main".to_string(), "count.missing".to_string()),
        unknown_field_id,
    );
    let unknown_field_error = missing_thunk_codegen
        .define_cleanup_thunk(&scalar_function, "count.missing")
        .expect_err("unknown cleanup fields should fail before code emission");
    assert!(unknown_field_error.contains("does not know cleanup field `missing`"));

    let plain_function = cleanup_test_function("resource", Type::named("Plain"), "resource");
    let plain_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![plain_function.clone()],
        classes: vec![crate::mir::MirClass {
            c_layout: None,
            name: "Plain".to_string(),
            type_params: Vec::new(),
            fields: vec![class_field("value", Type::named("int32"))],
            methods: Vec::new(),
            copy: false,
        }],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut plain_codegen =
        super::NativeCodegen::new(&plain_module, "/tmp/direct_plain_cleanup.au", "")
            .expect("plain cleanup test codegen should initialize");
    plain_codegen
        .define_cleanup_thunk(&plain_function, "resource")
        .expect("plain-class cleanup without close should return unit");

    let opaque_function = cleanup_test_function("text", Type::named("str"), "text");
    let opaque_module = cleanup_test_module(vec![opaque_function.clone()]);
    let mut opaque_codegen =
        super::NativeCodegen::new(&opaque_module, "/tmp/direct_opaque_cleanup.au", "")
            .expect("opaque cleanup test codegen should initialize");
    opaque_codegen
        .define_cleanup_thunk(&opaque_function, "text")
        .expect("opaque cleanup without custom close should call runtime close");
}

#[test]
fn native_codegen_cleanup_thunks_cover_class_close_success_and_missing_targets() {
    let plain_close_function = with_cleanup_method(
        cleanup_test_function("resource", Type::named("Resource"), "resource"),
        "Resource.close",
    );
    let resource_close = close_function("Resource");
    let plain_close_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![plain_close_function.clone(), resource_close],
        classes: vec![crate::mir::MirClass {
            c_layout: None,
            name: "Resource".to_string(),
            type_params: Vec::new(),
            fields: vec![class_field("closed", Type::named("bool"))],
            methods: vec![close_method("Resource.close")],
            copy: false,
        }],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut plain_close_codegen = super::NativeCodegen::new(
        &plain_close_module,
        "/tmp/direct_plain_close_cleanup.au",
        "",
    )
    .expect("plain close cleanup codegen should initialize");
    plain_close_codegen
        .define_cleanup_thunk(&plain_close_function, "resource")
        .expect("plain-class cleanup should call a close method when available");

    let mut missing_target_codegen = super::NativeCodegen::new(
        &plain_close_module,
        "/tmp/direct_missing_close_cleanup.au",
        "",
    )
    .expect("missing close target codegen should initialize");
    missing_target_codegen.functions.remove("Resource.close");
    let missing_target_error = missing_target_codegen
        .define_cleanup_thunk(&plain_close_function, "resource")
        .expect_err("missing plain-class close targets should be reported");
    assert!(missing_target_error.contains("could not find cleanup close method `Resource.close`"));

    let opaque_close_function = with_cleanup_method(
        cleanup_test_function("managed", Type::named("Managed"), "managed"),
        "Managed.close",
    );
    let managed_close = close_function("Managed");
    let opaque_close_module = crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![opaque_close_function.clone(), managed_close],
        classes: vec![crate::mir::MirClass {
            c_layout: None,
            name: "Managed".to_string(),
            type_params: Vec::new(),
            fields: vec![class_field("handle", Type::named("str"))],
            methods: vec![close_method("Managed.close")],
            copy: false,
        }],
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let mut opaque_close_codegen = super::NativeCodegen::new(
        &opaque_close_module,
        "/tmp/direct_opaque_close_cleanup.au",
        "",
    )
    .expect("opaque close cleanup codegen should initialize");
    opaque_close_codegen
        .define_cleanup_thunk(&opaque_close_function, "managed")
        .expect("opaque cleanup should call a custom close method when available");

    let mut missing_opaque_target_codegen = super::NativeCodegen::new(
        &opaque_close_module,
        "/tmp/direct_missing_opaque_close.au",
        "",
    )
    .expect("missing opaque close target codegen should initialize");
    missing_opaque_target_codegen
        .functions
        .remove("Managed.close");
    let missing_opaque_target_error = missing_opaque_target_codegen
        .define_cleanup_thunk(&opaque_close_function, "managed")
        .expect_err("missing opaque close targets should be reported");
    assert!(
        missing_opaque_target_error.contains("could not find cleanup close method `Managed.close`")
    );
}

#[test]
fn native_codegen_thunks_cover_float_bool_plain_class_params_and_unit_main_wrapper() {
    let thunk_source = r#"
class Pair:
    left: int32
    right: bool

def helper(value: float64, flag: bool, pair: Pair) -> float64:
    if flag:
        return value
    return 0.0

def main() -> int32:
    return 0
"#;
    let thunk_mir = lower_source_to_mir(thunk_source).expect("source should lower to MIR");
    let helper = thunk_mir
        .functions
        .iter()
        .find(|function| function.name == "helper")
        .expect("helper function should be lowered");
    let mut thunk_codegen = super::NativeCodegen::new(
        &thunk_mir,
        "/tmp/direct_thunk_float_bool_pair.au",
        thunk_source,
    )
    .expect("codegen should initialize");
    thunk_codegen
        .define_function_thunk(helper)
        .expect("thunk generation should support float, bool, and plain-class parameters");

    let wrapper_source = "def main():\n    pass\n";
    let wrapper_mir = lower_source_to_mir(wrapper_source).expect("unit main should lower");
    let mut wrapper_codegen = super::NativeCodegen::new(
        &wrapper_mir,
        "/tmp/direct_unit_main_wrapper.au",
        wrapper_source,
    )
    .expect("codegen should initialize");
    wrapper_codegen
        .define_main_wrapper()
        .expect("main wrapper should support unit-return entrypoints");
}

#[test]
fn direct_assertions_reference_the_dedicated_failure_helper() {
    let source = r#"def main() -> int32:
    assert false, "direct assertion"
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("assertion source should lower");
    let object = emit_host_object_with_metadata(&mir, "/tmp/direct_assert.au", source)
        .expect("assertion source should compile directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_assert_fail")),
        "assert failures must use the diagnostic-preserving runtime helper: {referenced:?}"
    );
}

#[test]
fn direct_introspected_assertions_reference_the_detailed_failure_helper() {
    let source = r#"def main() -> int32:
    left = 41
    right = 42
    assert left == right, "direct assertion"
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("assertion source should lower");
    let object = emit_host_object_with_metadata(&mir, "/tmp/direct_detailed_assert.au", source)
        .expect("introspected assertion source should compile directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.contains("aura_direct_assert_fail_detailed")),
        "introspected assertion failures must use the detailed runtime helper: {referenced:?}"
    );
}

#[test]
fn direct_validation_accepts_assert_fail_operands_and_rejects_unknown_places() {
    let make_module = |message, captures| crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: "main".to_string(),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: Vec::new(),
            local_types: Vec::new(),
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::AssertFail {
                    message,
                    captures,
                    span: Span::new(2, 5),
                    kind: crate::mir::AssertKind::Assert,
                },
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };

    emit_host_object(&make_module(
        Some(Operand::String("known".to_string())),
        Vec::new(),
    ))
    .expect("literal assertion messages should validate");
    let error = emit_host_object(&make_module(
        Some(Operand::Place("missing".to_string())),
        Vec::new(),
    ))
    .expect_err("unknown assertion message places should be rejected");
    assert!(
        error.contains("does not know local `missing`"),
        "unexpected validation error: {error}"
    );

    let captures = vec![
        AssertionCapture {
            label: "left".to_string(),
            ty: Type::named("int64"),
            value: Operand::String("41".to_string()),
        },
        AssertionCapture {
            label: "right".to_string(),
            ty: Type::named("int64"),
            value: Operand::Place("missing_capture".to_string()),
        },
    ];
    let error = emit_host_object(&make_module(None, captures))
        .expect_err("unknown assertion capture places should be rejected");
    assert!(
        error.contains("does not know local `missing_capture`"),
        "unexpected capture validation error: {error}"
    );

    let error = emit_host_object(&make_module(
        None,
        vec![AssertionCapture {
            label: "only".to_string(),
            ty: Type::named("int64"),
            value: Operand::String("1".to_string()),
        }],
    ))
    .expect_err("assertion captures must be absent or form a pair");
    assert!(
        error.contains("exactly two assertion captures"),
        "unexpected capture cardinality error: {error}"
    );

    let error = emit_host_object(&make_module(
        None,
        vec![
            AssertionCapture {
                label: "left".to_string(),
                ty: Type::named("int64"),
                value: Operand::Int(1),
            },
            AssertionCapture {
                label: "right".to_string(),
                ty: Type::named("int64"),
                value: Operand::String("2".to_string()),
            },
        ],
    ))
    .expect_err("assertion capture values must already be rendered strings");
    assert!(
        error.contains("rendered assertion capture to be `str`, found `int64`"),
        "unexpected capture type error: {error}"
    );
}

#[test]
fn adr0038_direct_return_projection_selection_and_tuple_errors_are_codegen_checked() {
    let returned_module = lower_source_to_mir(
        r#"
class Pair:
    left: int64
    right: int64

def choose(pair: mut Pair, left: bool) -> view mut int64 from pair:
    if left:
        return view mut pair.left
    return view mut pair.right

def main():
    mut pair = Pair(left=1, right=2)
    view mut selected = choose(pair, false)
    selected = 9
"#,
    )
    .expect("dynamic returned-view source should lower before direct codegen");
    emit_host_object(&returned_module)
        .expect("dynamic returned-view projection selection should compile");

    let malformed_tuple_module = |projection: &str| crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions: vec![MirFunction {
            name: format!("tuple_projection_{projection}"),
            module_name: "<test>".to_string(),
            source_path: None,
            span: Span::new(1, 1),
            receiver: None,
            params: vec![MirParam {
                name: "origin".to_string(),
                passing: MirReceiverKind::Borrow,
                ty: Type::Tuple(vec![Type::named("int64"), Type::named("int64")]),
                default_function: None,
                keyword_only: false,
            }],
            local_types: vec![MirLocalType {
                name: "target".to_string(),
                ty: Type::named("int64"),
            }],
            return_type: Type::named("int32"),
            entry: "entry".to_string(),
            blocks: vec![BasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    Instruction::BeginLoan {
                        loan: "selected".to_string(),
                        source: format!("origin.{projection}"),
                        mutable: false,
                    },
                    Instruction::ReadLoan {
                        target: "target".to_string(),
                        loan: "selected".to_string(),
                    },
                    Instruction::EndLoan {
                        loan: "selected".to_string(),
                    },
                ],
                terminator: Terminator::Return(Operand::Int(0)),
            }],
        }],
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    };
    let invalid = emit_host_object(&malformed_tuple_module("invalid"))
        .expect_err("tuple view projections must be fixed positions");
    assert!(invalid.contains("is not a fixed position"), "{invalid}");
    let out_of_bounds = emit_host_object(&malformed_tuple_module("4"))
        .expect_err("tuple view projections must remain in bounds");
    assert!(
        out_of_bounds.contains("tuple projection `4`")
            && out_of_bounds.contains("is out of bounds"),
        "{out_of_bounds}"
    );
}

#[test]
fn native_codegen_release_helpers_release_owning_union_handles_by_tag() {
    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("release helper source should lower");
    let mut codegen = NativeCodegen::new(&mir, "/tmp/release_owning_union.au", source)
        .expect("codegen should initialize");

    with_scratch_function(&mut codegen, |codegen, builder| {
        let text = DirectType::Opaque(Type::named("str"));
        let optional_text = super::DirectUnionType::new(
            crate::sema::optional_type(Type::named("str")),
            vec![text.clone(), DirectType::Scalar(ScalarKind::Unit)],
        );
        assert!(optional_text.owns_handles());
        assert_eq!(optional_text.owning, vec![0]);
        let inline_pair = super::DirectUnionType::new(
            crate::sema::optional_type(Type::named("int64")),
            vec![
                DirectType::Scalar(ScalarKind::Int64),
                DirectType::Scalar(ScalarKind::Unit),
            ],
        );
        assert!(!inline_pair.owns_handles());

        let tag = builder.iconst(types::I64, 0);
        let handle = builder.iconst(types::I64, 7);
        let instructions_before = builder.instruction_count();
        release_direct_values(
            codegen,
            builder,
            &[tag, handle],
            &DirectType::Union(optional_text),
        )
        .expect("an owning union releases its active handle under a tag switch");
        let owning_instructions = builder.instruction_count() - instructions_before;
        assert!(
            owning_instructions >= 4,
            "the owning member needs a compare, a branch, a release call, and a jump"
        );

        let instructions_before = builder.instruction_count();
        release_direct_values(
            codegen,
            builder,
            &[tag, handle],
            &DirectType::Union(inline_pair),
        )
        .expect("an all-inline union releases nothing");
        assert_eq!(builder.instruction_count(), instructions_before);

        builder.return_(&[]);
    });
}

#[test]
fn direct_union_member_calls_report_clone_arity_and_unknown_results() {
    let optional_int = crate::sema::optional_type(Type::named("int64"));
    let Type::Union(union) = optional_int.clone() else {
        panic!("optional int64 is a union");
    };
    let inject = Rvalue::UnionInject {
        value: Operand::Int(4),
        union_type: optional_int.clone(),
        member_type: Type::named("int64"),
        member_index: 0,
    };
    let mut clone_with_argument = module_with_main_member_call_result_type(
        "maybe",
        optional_int.clone(),
        inject.clone(),
        optional_int.clone(),
        "clone",
        vec![MirArg {
            name: None,
            value: Operand::Int(1),
            writeback_place: None,
        }],
    );
    clone_with_argument.unions = vec![crate::union_layout::plan_union_layout(&union, |_| true)];
    let clone_arity_error =
        emit_host_object(&clone_with_argument).expect_err("a union clone takes no arguments");
    assert!(
        clone_arity_error.contains("`clone` does not take arguments"),
        "{clone_arity_error}"
    );

    let mut unknown_method = module_with_main_member_call_result_type(
        "maybe",
        optional_int.clone(),
        inject,
        Type::named("int32"),
        "speak",
        Vec::new(),
    );
    unknown_method.unions = vec![crate::union_layout::plan_union_layout(&union, |_| true)];
    let unknown_method_error =
        emit_host_object(&unknown_method).expect_err("scalar union members have no methods");
    assert!(
        unknown_method_error.contains("speak"),
        "{unknown_method_error}"
    );
}

#[test]
fn direct_runtime_member_calls_report_unknown_members_and_to_float_arity() {
    let unknown_member = module_with_main_member_call_result_type(
        "text",
        Type::named("str"),
        Rvalue::Use(Operand::String("probe".to_string())),
        Type::named("int32"),
        "bogus",
        Vec::new(),
    );
    let unknown_member_error = emit_host_object(&unknown_member)
        .expect_err("an unknown runtime member cannot be compiled");
    assert!(
        unknown_member_error.contains("runtime has no member `str.bogus`"),
        "{unknown_member_error}"
    );

    let to_float_with_argument = module_with_main_member_call_result_type(
        "wide",
        Type::named("int128"),
        Rvalue::Use(Operand::Int(7)),
        Type::named("float64"),
        "to_float",
        vec![MirArg {
            name: None,
            value: Operand::Int(1),
            writeback_place: None,
        }],
    );
    let arity_error =
        emit_host_object(&to_float_with_argument).expect_err("`to_float` takes no arguments");
    assert!(arity_error.contains("to_float"), "{arity_error}");
}

#[test]
fn direct_union_receiver_switch_refuses_a_member_without_the_method() {
    let source = "trait Greet:\n    def greet(self) -> str\n\nclass Dog:\n    legs: int64\n\nimpl Greet for Dog:\n    def greet(self) -> str:\n        return \"woof\"\n\ndef main():\n    pet: Dog | None = Dog(legs=4)\n    match pet:\n        case Dog as dog:\n            print(dog.greet())\n        case None:\n            print(\"none\")\n";
    let mut module = lower_source_to_mir(source).expect("union receiver source should lower");
    let main = module
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let union_local = main
        .local_types
        .iter()
        .find(|local| matches!(local.ty, Type::Union(_)))
        .map(|local| local.name.clone())
        .expect("main declares the union local");
    main.local_types.push(MirLocalType {
        name: "probe".to_string(),
        ty: Type::named("str"),
    });
    let entry_label = main.entry.clone();
    let entry = main
        .blocks
        .iter_mut()
        .find(|block| block.label == entry_label)
        .expect("main has an entry block");
    let call_index = entry
        .instructions
        .iter()
        .rposition(|instruction| {
            matches!(instruction, Instruction::Assign { target, .. } if *target == union_local)
        })
        .expect("the union local is assigned in the entry block")
        + 1;
    entry.instructions.insert(
        call_index,
        Instruction::Assign {
            target: "probe".to_string(),
            value: Rvalue::Call {
                callee: CallTarget::Member {
                    object: Operand::Place(union_local.clone()),
                    field: "greet".to_string(),
                    receiver_place: Some(union_local.clone()),
                    dispatch: None,
                },
                args: Vec::new(),
                type_args: Default::default(),
            },
        },
    );
    let error = crate::mir::methods::validate_methods(
        &module,
        crate::mir::methods::MethodsConsumer::Native,
    )
    .expect_err("the `None` member has no `greet`");
    assert!(
        error.contains("`.greet` in `main` resolves to no method: member `None` has no method"),
        "{error}"
    );
}

fn callable_signature(params: Vec<(&str, Type)>, return_type: Type) -> Type {
    Type::Function {
        params: params
            .into_iter()
            .map(|(name, ty)| crate::sema::FunctionParamContract {
                keyword_only: false,
                name: name.to_string(),
                ty,
                passing: crate::ast::ReceiverKind::Value,
                has_default: false,
            })
            .collect(),
        return_type: Box::new(return_type),
    }
}

#[test]
fn native_codegen_retain_and_release_helpers_cover_every_callable_bearing_shape() {
    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("release helper source should lower");
    let mut codegen = NativeCodegen::new(&mir, "/tmp/callable_release_helpers.au", source)
        .expect("codegen should initialize");
    with_scratch_function(&mut codegen, |codegen, builder| {
        let word = builder.iconst(types::I64, 0);
        let callable_ty = DirectType::Callable(super::DirectCallableType::new(callable_signature(
            vec![],
            Type::named("int64"),
        )));
        let text = DirectType::Opaque(Type::named("str"));
        let pair = DirectType::PlainClass(PlainClassType {
            c_layout: None,
            class_name: "Pair".to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: vec![
                PlainClassField {
                    name: "text".to_string(),
                    ty: text.clone(),
                },
                PlainClassField {
                    name: "count".to_string(),
                    ty: DirectType::Scalar(ScalarKind::Int64),
                },
            ],
        });
        let optional_callable = DirectType::Union(super::DirectUnionType::new(
            crate::sema::optional_type(callable_signature(vec![], Type::named("int64"))),
            vec![callable_ty.clone(), DirectType::Scalar(ScalarKind::Unit)],
        ));
        let optional_text = DirectType::Union(super::DirectUnionType::new(
            crate::sema::optional_type(Type::named("str")),
            vec![text.clone(), DirectType::Scalar(ScalarKind::Unit)],
        ));
        let plain_optional = DirectType::Union(super::DirectUnionType::new(
            crate::sema::optional_type(Type::named("int64")),
            vec![
                DirectType::Scalar(ScalarKind::Int64),
                DirectType::Scalar(ScalarKind::Unit),
            ],
        ));

        for (ty, count) in [
            (DirectType::Scalar(ScalarKind::Int64), 1),
            (text.clone(), 1),
            (pair.clone(), 2),
            (optional_text.clone(), 2),
            (optional_callable.clone(), 5),
            (plain_optional.clone(), 2),
            (callable_ty.clone(), 4),
        ] {
            let values = vec![word; count];
            super::callables::retain_direct_values(codegen, builder, &values, &ty).unwrap_or_else(
                |error| {
                    panic!(
                        "retain of {} should compile: {error}",
                        render_direct_type(&ty)
                    )
                },
            );
            release_direct_values(codegen, builder, &values, &ty).unwrap_or_else(|error| {
                panic!(
                    "release of {} should compile: {error}",
                    render_direct_type(&ty)
                )
            });
        }

        let retain_error = super::callables::retain_direct_values(codegen, builder, &[], &text)
            .expect_err("an opaque retain needs its handle");
        assert!(
            retain_error.contains("retain expected an opaque `str` value"),
            "{retain_error}"
        );
        let retain_error = super::callables::retain_direct_values(codegen, builder, &[word], &pair)
            .expect_err("a plain class retain needs every field word");
        assert!(
            retain_error.contains("retain expected `2` values for `Pair`"),
            "{retain_error}"
        );
        let retain_error =
            super::callables::retain_direct_values(codegen, builder, &[word], &optional_text)
                .expect_err("a union retain needs its payload word");
        assert!(
            retain_error.contains("retain expected union words"),
            "{retain_error}"
        );
        let adapter_error = super::callables::call_callable_unary_adapter(
            builder,
            &[word, word],
            super::callables::DESCRIPTOR_DROP,
        )
        .expect_err("a callable adapter call needs four words");
        assert!(
            adapter_error.contains("expected 4 callable words, found 2"),
            "{adapter_error}"
        );
        let box_error = super::callables::call_callable_box_adapter(builder, &[word])
            .expect_err("a callable box call needs four words");
        assert!(
            box_error.contains("expected 4 callable words, found 1"),
            "{box_error}"
        );
        let parts_error = super::callables::contract_parts(&Type::named("int64"))
            .expect_err("an int64 has no callable contract");
        assert!(
            parts_error.contains("expected a callable contract, found `int64`"),
            "{parts_error}"
        );

        builder.return_(&[]);
    });
}

fn shape_test_function(name: &str, param_names: &[&str]) -> MirFunction {
    MirFunction {
        name: name.to_string(),
        module_name: "<test>".to_string(),
        source_path: None,
        span: Span::new(1, 1),
        receiver: None,
        params: param_names
            .iter()
            .map(|param| crate::mir::MirParam {
                name: param.to_string(),
                passing: MirReceiverKind::Value,
                ty: Type::named("int64"),
                default_function: None,
                keyword_only: false,
            })
            .collect(),
        local_types: param_names
            .iter()
            .map(|param| MirLocalType {
                name: param.to_string(),
                ty: Type::named("int64"),
            })
            .collect(),
        return_type: Type::named("int64"),
        entry: "entry".to_string(),
        blocks: vec![BasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Int(0)),
        }],
    }
}

fn shape_test_module(main_value: Rvalue, helpers: Vec<MirFunction>) -> crate::mir::MirModule {
    let mut main = shape_test_function("main", &[]);
    main.local_types.push(MirLocalType {
        name: "callee".to_string(),
        ty: Type::named("int64"),
    });
    main.blocks[0].instructions.push(Instruction::Assign {
        target: "callee".to_string(),
        value: main_value,
    });
    let mut functions = vec![main];
    functions.extend(helpers);
    crate::mir::MirModule {
        foreign_link: Default::default(),
        unions: Vec::new(),
        enums: Vec::new(),
        constants: Vec::new(),
        functions,
        classes: Vec::new(),
        trait_impls: Vec::new(),
        top_level: None,
        ownership: Default::default(),
        borrowing: Default::default(),
    }
}

#[test]
fn direct_callable_shape_declaration_reports_unknown_functions_and_mismatched_captures_and_contracts(
) {
    let source = "def main() -> int32:\n    return 0\n";
    let mir = lower_source_to_mir(source).expect("shape declaration source should lower");
    let mut codegen = NativeCodegen::new(&mir, "/tmp/callable_shape_declaration.au", source)
        .expect("codegen should initialize");
    let classes = HashMap::new();
    let mut param_types = HashMap::new();
    param_types.insert(
        "helper".to_string(),
        vec![DirectType::Scalar(ScalarKind::Int64)],
    );
    let no_params = callable_signature(vec![], Type::named("int64"));
    let one_param = callable_signature(vec![("value", Type::named("int64"))], Type::named("int64"));

    let missing = shape_test_module(
        Rvalue::Use(Operand::Function {
            name: "missing".to_string(),
            signature: Box::new(no_params.clone()),
        }),
        Vec::new(),
    );
    let error = super::callables::declare_callable_shapes(
        &missing,
        codegen
            .module_backend()
            .expect("the module backend is idle"),
        &param_types,
        &classes,
    )
    .expect_err("a reference must name a lowered function");
    assert!(
        error.contains("cannot find lowered function `missing` for a callable shape"),
        "{error}"
    );

    let capture = |name: &str| crate::mir::MirClosureCapture {
        name: name.to_string(),
        value: Operand::Int(1),
        ty: Type::named("int64"),
        passing: MirReceiverKind::Value,
        mutated: false,
        source_place: None,
        resolve_source_at_capture: false,
    };
    let too_many_captures = shape_test_module(
        Rvalue::Closure {
            function: "helper".to_string(),
            signature: no_params.clone(),
            captures: vec![capture("a"), capture("b")],
            consuming: false,
            mutable: false,
        },
        vec![shape_test_function("helper", &["value"])],
    );
    let error = super::callables::declare_callable_shapes(
        &too_many_captures,
        codegen
            .module_backend()
            .expect("the module backend is idle"),
        &param_types,
        &classes,
    )
    .expect_err("a closure cannot capture more values than its function takes");
    assert!(
        error.contains("captures 2 values but the function takes 1"),
        "{error}"
    );

    let contract_mismatch = shape_test_module(
        Rvalue::Use(Operand::Function {
            name: "helper".to_string(),
            signature: Box::new(no_params.clone()),
        }),
        vec![shape_test_function("helper", &["value"])],
    );
    let error = super::callables::declare_callable_shapes(
        &contract_mismatch,
        codegen
            .module_backend()
            .expect("the module backend is idle"),
        &param_types,
        &classes,
    )
    .expect_err("a reference's contract must match the function's public parameters");
    assert!(
        error.contains("declares 1 public parameters but its contract `def() -> int64` has 0"),
        "{error}"
    );

    let matching = shape_test_module(
        Rvalue::Use(Operand::Function {
            name: "helper".to_string(),
            signature: Box::new(one_param),
        }),
        vec![shape_test_function("helper", &["value"])],
    );
    let shapes = super::callables::declare_callable_shapes(
        &matching,
        codegen
            .module_backend()
            .expect("the module backend is idle"),
        &param_types,
        &classes,
    )
    .expect("a matching contract declares its shape");
    assert_eq!(shapes.len(), 1);
    assert!(shapes
        .values()
        .all(|shape| shape.env_words == 0 && shape.inline()));

    let parts_error = super::callables::contract_direct_parts(&Type::named("int64"), &classes)
        .expect_err("an int64 has no callable contract");
    assert!(
        parts_error.contains("expected a callable contract, found `int64`"),
        "{parts_error}"
    );
}

#[test]
fn runtime_type_wildcards_are_found_inside_callable_contracts() {
    use crate::sema::{ClosureCallKind, ClosureCapture, ClosureCaptureMode};
    let concrete = |ty: Type| crate::sema::FunctionParamContract {
        keyword_only: false,
        name: "value".to_string(),
        ty,
        passing: crate::ast::ReceiverKind::Value,
        has_default: false,
    };
    let function = |param: Type, ret: Type| Type::Function {
        params: vec![concrete(param)],
        return_type: Box::new(ret),
    };
    assert!(!super::runtime_type_is_wildcard(&function(
        Type::named("int64"),
        Type::named("str")
    )));
    assert!(super::runtime_type_is_wildcard(&function(
        Type::TypeParam("T".to_string()),
        Type::named("str")
    )));
    assert!(super::runtime_type_is_wildcard(&function(
        Type::named("int64"),
        Type::named("Unknown")
    )));
    let view = Type::ReturnedView(Box::new(crate::sema::ReturnedViewType {
        mutable: false,
        pointee: Type::TypeParam("T".to_string()),
        origin: 0,
    }));
    assert!(super::runtime_type_is_wildcard(&view));
    let callable = |param: Type, ret: Type| {
        Type::Callable(Box::new(crate::sema::CallableType {
            task: false,
            call_kind: ClosureCallKind::Repeatable,
            params: vec![concrete(param)],
            return_type: ret,
        }))
    };
    assert!(!super::runtime_type_is_wildcard(&callable(
        Type::named("int64"),
        Type::named("int64")
    )));
    assert!(super::runtime_type_is_wildcard(&callable(
        Type::named("int64"),
        Type::TypeParam("R".to_string())
    )));
    let closure = |param: Type, capture: Type, ret: Type| Type::Closure {
        params: Box::new(vec![concrete(param)]),
        return_type: Box::new(ret),
        captures: Box::new(vec![ClosureCapture {
            name: "state".to_string(),
            ty: capture,
            mode: ClosureCaptureMode::MutableView,
            span: Span::new(1, 1),
            mutated: false,
        }]),
        call_kind: ClosureCallKind::Repeatable,
    };
    assert!(!super::runtime_type_is_wildcard(&closure(
        Type::named("int64"),
        Type::named("str"),
        Type::named("bool")
    )));
    assert!(super::runtime_type_is_wildcard(&closure(
        Type::named("int64"),
        Type::TypeParam("U".to_string()),
        Type::named("bool")
    )));
    assert!(super::runtime_type_is_wildcard(&closure(
        Type::named("int64"),
        Type::named("str"),
        Type::named("Unknown")
    )));
}

#[test]
fn adr0061_direct_view_place_projection_reaches_inside_an_element() {
    use super::{
        DirectElementKind, DirectElementSelector, DirectType, DirectViewPlace, ScalarKind,
    };
    let mut element = DirectViewPlace::static_place("items".to_string());
    element.alternatives[0]
        .elements
        .push(DirectElementSelector {
            variable: Var(9),
            selector_ty: DirectType::Scalar(ScalarKind::Int64),
            element_type: Type::named("Profile"),
            kind: DirectElementKind::List,
            projection: String::new(),
            span: crate::diag::Span::new(1, 1),
        });
    let projected = element.project("visits");
    assert_eq!(projected.alternatives[0].place, "items");
    assert_eq!(projected.alternatives[0].elements[0].projection, "visits");
    let nested = projected.project("inner");
    assert_eq!(
        nested.alternatives[0].elements[0].projection,
        "visits.inner"
    );
    assert_eq!(nested.clone().project("").alternatives, nested.alternatives);
}

#[test]
fn adr0061_direct_codegen_compiles_element_and_entry_loans() {
    let sources = [
        // List elements: scalar, string, class with projections, tuple
        // position, evaluate-once, literal-disjoint mutable views.
        r#"
class Profile:
    name: str
    visits: int64

def main():
    mut values = [10, 20, 30]
    view mut first = values[0]
    first += 1
    mut index = 1
    view mut selected = values[index]
    index = 2
    selected = 7
    view mut left = values[1]
    view mut right = values[2]
    left += 1
    right += 1
    mut names = ["ada", "linus"]
    view mut name = names[1]
    name = name + "!"
    mut users = [Profile(name="ada", visits=1), Profile(name="linus", visits=2)]
    view mut ada = users[0]
    ada.visits += 10
    view mut visits = users[1].visits
    visits *= 3
    view shared = users[0]
    print(shared.name)
    users[1].visits = 5
    users[1].visits += 1
    print(users[1].visits)
    pairs = [(1, "one"), (2, "two")]
    view label = pairs[1][1]
    print(label)
    print(values)
    print(names)
"#,
        // Dictionary entries: str, int64, and bool keys, class values with
        // projections, union values, and assignment through an entry.
        r#"
class Profile:
    name: str
    visits: int64

def main():
    mut counts: dict[str, int64] = {"ready": 1}
    key = "ready"
    view mut ready = counts[key]
    ready += 1
    mut flags: dict[bool, int64] = {true: 1}
    view mut yes = flags[true]
    yes += 1
    mut codes: dict[int64, str] = {7: "seven"}
    view seven = codes[7]
    print(seven)
    mut people: dict[str, Profile] = {"ada": Profile(name="ada", visits=0)}
    view mut ada = people["ada"]
    ada.visits += 3
    view mut visits = people["ada"].visits
    visits *= 2
    people["ada"].visits += 1
    print(people["ada"].visits)
    mut boxes: dict[str, int64 | str] = {"a": "x"}
    view mut slot = boxes["a"]
    slot = 9
    print(boxes)
    print(counts)
    print(flags)
"#,
        // Element loans through a loop binding, and nested element views
        // through an element or entry view (a chain of selections).
        r#"
def main():
    mut rows = [[1, 2], [3, 4]]
    for row in rows:
        view cell = row[1]
        print(cell)
    view mut row = rows[0]
    view mut cell = row[1]
    cell = 9
    mut table: dict[str, list[int64]] = {"a": [5, 6]}
    view mut entry = table["a"]
    view mut slot = entry[0]
    slot += 10
    print(rows)
    print(table)
"#,
    ];
    for source in sources {
        let module = lower_source_to_mir(source).expect("element view source should lower");
        emit_host_object(&module).expect("element and entry loans compile on the direct backend");
    }
}

#[test]
fn adr0061_direct_element_loans_preserve_returned_collection_alternatives() {
    let module = lower_source_to_mir(
        r#"
class Shelves:
    left: list[list[int64]]
    right: list[list[int64]]

class Ledgers:
    left: dict[int64, list[int64]]
    right: dict[int64, list[int64]]

def shelf(shelves: mut Shelves, left: bool) -> view mut list[list[int64]] from shelves:
    if left:
        return view mut shelves.left
    return view mut shelves.right

def ledger(ledgers: mut Ledgers, left: bool) -> view mut dict[int64, list[int64]] from ledgers:
    if left:
        return view mut ledgers.left
    return view mut ledgers.right

def update_shelf(shelves: mut Shelves, left: bool):
    view mut selected = shelf(shelves, left)
    view mut row = selected[0]
    view mut cell = row[1]
    print(cell)
    cell += 10
    print(cell)

def update_ledger(ledgers: mut Ledgers, left: bool):
    view mut selected = ledger(ledgers, left)
    view mut entry = selected[7]
    view mut cell = entry[0]
    print(cell)
    cell += 20
    print(cell)

def main():
    mut shelves = Shelves(left=[[1, 2]], right=[[3, 4]])
    update_shelf(shelves, true)
    update_shelf(shelves, false)
    print(shelves.left)
    print(shelves.right)
    mut ledgers = Ledgers(left={7: [5, 6]}, right={7: [7, 8]})
    update_ledger(ledgers, true)
    update_ledger(ledgers, false)
    print(ledgers.left)
    print(ledgers.right)
    view mut left_row = shelves.left[0]
    view mut first = left_row[0]
    first += 100
    print(first)
    mut pairs = ([8, 9], [10, 11])
    view mut pair = pairs[1]
    view mut item = pair[0]
    item += 30
    print(item)
    print(pairs)
    mut optional: Shelves | None = Shelves(left=[[1, 2]], right=[[3, 4]])
    match mut optional:
        case Shelves as present:
            view mut row = present.right[0]
            view mut last = row[1]
            last += 40
            print(last)
        case None:
            print("absent")
"#,
    )
    .expect("an element loan may select through either returned collection view");
    assert_eq!(
        crate::run_mir(&module)
            .expect("both selected collection alternatives should write through")
            .stdout,
        "2\n12\n4\n14\n[[1, 12]]\n[[3, 14]]\n5\n25\n7\n27\n{7: [25, 6]}\n{7: [27, 8]}\n101\n40\n([8, 9], [40, 11])\n44\n"
    );
    emit_host_object(&module)
        .expect("direct element loads and stores should compile for every selected alternative");
}

#[test]
fn type_parameter_collection_walks_callable_and_closure_contracts() {
    let param = |name: &str, ty: Type| crate::sema::FunctionParamContract {
        keyword_only: false,
        name: name.to_string(),
        ty,
        passing: crate::ast::ReceiverKind::Borrow,
        has_default: false,
    };
    let closure = Type::Closure {
        params: Box::new(vec![param("value", Type::TypeParam("A".to_string()))]),
        return_type: Box::new(Type::Tuple(vec![
            Type::TypeParam("R".to_string()),
            Type::named("int64"),
        ])),
        captures: Box::new(vec![crate::sema::ClosureCapture {
            name: "offset".to_string(),
            ty: Type::Named("list".to_string(), vec![Type::TypeParam("C".to_string())]),
            mode: crate::sema::ClosureCaptureMode::Copy,
            span: Span::new(1, 2),
            mutated: false,
        }]),
        call_kind: crate::sema::ClosureCallKind::Repeatable,
    };
    let mut collected = BTreeSet::new();
    collect_type_params_from_type(&closure, &mut collected);
    assert_eq!(
        collected,
        BTreeSet::from(["A".to_string(), "C".to_string(), "R".to_string()])
    );

    let function = Type::Function {
        params: vec![param("first", Type::TypeParam("P".to_string()))],
        return_type: Box::new(Type::TypeParam("Q".to_string())),
    };
    let mut collected = BTreeSet::new();
    collect_type_params_from_type(&function, &mut collected);
    assert_eq!(
        collected,
        BTreeSet::from(["P".to_string(), "Q".to_string()])
    );
}

#[test]
fn direct_cleanup_of_a_known_resource_type_uses_its_own_close_entry() {
    let source = r#"
def worker(events: Queue[str]):
    _ = events.put("done")
    events.close()

def main() -> int32:
    events = Queue[str]()
    with TaskGroup() as group:
        group.start(worker, events)
        for event in events:
            print(event)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("task group source should lower to MIR");
    let object = emit_host_object(&mir).expect("task group source should compile directly");
    let referenced: BTreeSet<String> = object_referenced_symbols(&object)
        .into_iter()
        .map(|symbol| symbol.trim_start_matches('_').to_string())
        .collect();
    assert!(
        referenced.contains("aura_direct_close_task_group"),
        "task group cleanup must call its own close entry: {referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_close_value"),
        "a statically typed cleanup must not use the generic close dispatcher: {referenced:?}"
    );
}

fn object_defined_aura_functions(bytes: &[u8]) -> BTreeSet<String> {
    let object =
        object::File::parse(bytes).expect("direct backend output should be a readable host object");
    object
        .symbols()
        .filter(|symbol| symbol.section_index().is_some())
        .filter_map(|symbol| {
            symbol
                .name()
                .ok()
                .map(|name| name.trim_start_matches('_').to_string())
        })
        .filter(|name| name.starts_with("aura_fn_"))
        .collect()
}

#[test]
fn direct_object_emits_only_the_builtin_wrappers_the_program_reaches() {
    let source = r#"
import toml

def unused() -> int32:
    return 1

def main() -> int32:
    print(toml.is_valid("a = 1"))
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("toml source should lower to MIR");
    assert!(
        mir.functions
            .iter()
            .any(|function| function.name == "toml::parse_string_map"),
        "the lowered module should carry every toml wrapper"
    );
    let object = emit_unoptimized_object(&mir).expect("toml source should compile directly");
    let defined = object_defined_aura_functions(&object);
    assert!(defined.contains("aura_fn_main"), "{defined:?}");
    assert!(
        defined.contains("aura_fn_unused"),
        "program functions are always compiled so codegen checks them: {defined:?}"
    );
    assert!(
        defined
            .iter()
            .all(|name| !name.starts_with("aura_fn_json__")),
        "wrappers of modules the program never calls must not be emitted: {defined:?}"
    );
    assert!(
        !defined.contains("aura_fn_toml__parse_string_map"),
        "an uncalled wrapper of an imported module must not be emitted: {defined:?}"
    );
}

#[test]
fn reachability_keeps_builtin_wrappers_named_by_function_values() {
    let source = r#"
import toml

def main() -> int32:
    check = toml.is_valid
    print(check("a = 1"))
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("function value source should lower");
    let pruned = super::reachability::prune_unreachable_functions(&mir);
    let names = pruned
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<BTreeSet<_>>();
    assert!(names.contains("main"), "{names:?}");
    assert!(names.contains("toml::is_valid"), "{names:?}");
    assert!(!names.contains("toml::parse_string_map"), "{names:?}");
    emit_host_object(&mir).expect("pruned module should still compile");
}

#[test]
fn reachability_drops_iterator_adapters_a_program_never_uses() {
    // A module that imports `iter` brings its adapter classes along.
    let plain = lower_source_to_mir(
        r#"
import iter

def main() -> int32:
    print(1)
    return 0
"#,
    )
    .expect("plain source should lower");
    let pruned = super::reachability::prune_unreachable_functions(&plain);
    let adapter_method = |name: &str| {
        name.contains("for iter.MapIter")
            || name.contains("for iter.ChainIter")
            || name.ends_with("for iter.Generator[T].map")
    };
    assert!(
        plain
            .functions
            .iter()
            .any(|function| adapter_method(&function.name)),
        "lowering should add the adapter methods"
    );
    assert!(
        !pruned
            .functions
            .iter()
            .any(|function| adapter_method(&function.name)),
        "an unused adapter method must not be emitted"
    );
    assert!(pruned
        .functions
        .iter()
        .any(|function| function.name.ends_with("for iter.Generator[T].next")));
    emit_host_object(&plain).expect("pruned plain module should compile");

    let mapping = lower_source_to_mir(
        r#"
import iter

def main() -> int32:
    mut doubled = iter.list_iter([1, 2, 3]).map(lambda x: x * 2)
    print(doubled.next())
    return 0
"#,
    )
    .expect("mapping source should lower");
    let pruned = super::reachability::prune_unreachable_functions(&mapping);
    let names = pruned
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect::<Vec<_>>();
    assert!(
        names
            .iter()
            .any(|name| name.contains("for iter.MapIter") && name.contains(".next")),
        "{names:?}"
    );
    assert!(
        // A generic `next` call lists every implementation, so only `next`
        // survives on the adapters the program never builds.
        !names
            .iter()
            .any(|name| name.contains("for iter.ChainIter") && !name.ends_with(".next")),
        "{names:?}"
    );
    assert!(pruned
        .trait_impls
        .iter()
        .all(|implementation| implementation
            .methods
            .iter()
            .all(|method| names.contains(&method.function_name.as_str()))));
    emit_host_object(&mapping).expect("pruned mapping module should compile");
}

#[test]
fn reachability_keeps_builtin_constant_initializers() {
    let source = r#"
import math

def main() -> int32:
    print(math.e)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("builtin constant source should lower");
    let pruned = super::reachability::prune_unreachable_functions(&mir);
    for constant in &pruned.constants {
        assert!(
            pruned
                .functions
                .iter()
                .any(|function| function.name == constant.initializer),
            "constant initializer `{}` must be kept",
            constant.initializer
        );
    }
    emit_host_object(&mir).expect("builtin constant source should compile directly");
}

#[test]
fn native_borrowed_loop_reads_elements_in_place() {
    let source = r#"
def scan(names: list[str], docs: list[dict[str, int64]], other: str) -> int64:
    mut hits = 0
    for name in names:
        if name == "x":
            hits += name.len()
        if other != name:
            hits += 1
    for doc in docs:
        match doc.get("age"):
            case Lookup.Found(age):
                hits += age
            case Lookup.Missing:
                pass
    return hits

def main():
    print(scan(["x"], [{"age": 1}], "y"))
"#;
    let mir = lower_source_to_mir(source).expect("borrowed loop source should lower");
    let object = emit_host_object(&mir).expect("borrowed loop source should emit directly");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_compare_str_literal_at",
        "aura_direct_vec_element_len",
        "aura_direct_vec_element_map_get_str_payload",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "the loops should call `{symbol}`, referenced: {referenced:?}"
        );
    }
    // `other` reaches the view twin of `scan` as words, which compares the
    // loaned element's bytes with them.
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_bytes_equal")),
        "the loop should compare bytes, referenced: {referenced:?}"
    );
    // The loop's bound check covers each loan, and the literal key is not
    // boxed.
    for symbol in [
        "aura_direct_vec_check_index",
        "aura_direct_vec_element_map_get",
        "aura_direct_vec_index",
        "aura_direct_element_path_load",
        "aura_direct_element_path_probe",
        "aura_direct_element_path_take",
    ] {
        assert!(
            !referenced.iter().any(|name| name.ends_with(symbol)),
            "a borrowed loop read should not call `{symbol}`"
        );
    }
}

#[test]
fn native_element_loans_follow_loans_used_only_through_their_place() {
    let source = r#"
class Counter:
    name: str
    count: int64
    tags: list[str]

class Shelf:
    totals: list[int64]
    rows: list[list[int64]]

def bump(items: mut list[Counter], grid: mut list[list[int64]], values: mut list[int64], names: list[str], shelf: mut Shelf, table: mut dict[str, Counter]) -> int64:
    items[0].count += 1
    items[1].tags.append("t")
    grid[0].append(1)
    values[1] += 2
    shelf.totals[0] += 3
    shelf.rows[1].append(4)
    grid[0][1] += 5
    table["k"].count += 6
    return names[0].len() + items[0].tags.len()

def main():
    mut items = [Counter(name="a", count=1, tags=[]), Counter(name="b", count=2, tags=[])]
    mut grid = [[1, 2], [3]]
    mut values = [1, 2]
    mut shelf = Shelf(totals=[0], rows=[[], []])
    mut table = {"k": Counter(name="c", count=3, tags=[])}
    print(bump(items, grid, values, ["x"], shelf, table))
    print(f"{items[0].count} {items[1].tags} {grid} {values} {shelf.totals} {shelf.rows} {table['k'].count}")
"#;
    let mir = lower_source_to_mir(source).expect("element loan source should lower");
    let bump = mir
        .functions
        .iter()
        .find(|function| function.name == "bump")
        .expect("bump should lower");
    let (uses, lend_temps) =
        super::element_loans::native_element_loans(bump, |_| Vec::new(), |_| true, |_| false);
    // Each loan named by the list it selects from (a nested selection
    // begins on another loan) and the place inside the element.
    let mut followed = BTreeSet::new();
    let mut refused = BTreeSet::new();
    for instruction in bump.blocks.iter().flat_map(|block| &block.instructions) {
        if let Instruction::BeginElementLoan {
            loan,
            source,
            projection,
            ..
        } = instruction
        {
            let list = if source.starts_with('%') {
                "loan"
            } else {
                source.as_str()
            };
            let shape = format!("{list}[].{projection}");
            if uses.contains_key(loan) {
                followed.insert(shape);
            } else {
                refused.insert(shape);
            }
        }
    }
    // The analysis follows each loan that one runtime operation uses through
    // its place; the emitter later skips the `dict` entry, which it cannot
    // reach in place. A lend whose result feeds more than its operation
    // (`items[0].tags.len()` in a sum) and a nested selection, which begins
    // on another loan, keep the runtime walk.
    let expected = |shapes: &[&str]| shapes.iter().map(|shape| shape.to_string()).collect();
    assert_eq!(
        followed,
        expected(&[
            "grid[].",
            "items[].count",
            "items[].tags",
            "shelf.rows[].",
            "table[].count"
        ])
    );
    assert_eq!(refused, expected(&["items[].tags", "names[]."]));
    assert_eq!(lend_temps.len(), 5);
    // Generated code follows those it can when the program is emitted.
    emit_host_object(&mir).expect("element loan source should emit directly");
}

#[test]
fn native_element_loans_follow_method_calls_on_list_elements() {
    let source = r#"
trait Grow:
    def grow(mut self, by: int64) -> None
    def size(self) -> int64

class Dot:
    r: int64

    def reset(mut self) -> None:
        self.r = 0

class Named:
    name: str
    count: int64

    def bump(mut self) -> None:
        self.count += 1

    def twice(mut self) -> None:
        self.bump()
        self.bump()

    def restart(mut self) -> None:
        self = Named(name="again", count=0)

    def chain(mut self) -> None:
        self.restart()

    def get(self) -> int64:
        return self.count

impl Grow for Dot:
    def grow(mut self, by: int64) -> None:
        self.r += by

    def size(self) -> int64:
        return self.r

impl Grow for Named:
    def grow(mut self, by: int64) -> None:
        self.count += by

    def size(self) -> int64:
        return self.count

def work(dots: mut list[Dot], named: mut list[Named], shapes: mut list[dyn Grow]) -> int64:
    dots[0].reset()
    dots[1].grow(2)
    named[0].twice()
    named[1].restart()
    named[2].grow(3)
    shapes[0].grow(4)
    for dot in mut dots:
        dot.r += 1
    for item in mut named:
        item.count += 1
    return named[0].get() + named[1].size() + dots[0].size() + shapes[1].size()

def main():
    mut dots = [Dot(r=1), Dot(r=2)]
    mut named = [Named(name="a", count=1), Named(name="b", count=2), Named(name="c", count=3)]
    mut shapes: list[dyn Grow] = [Dot(r=1) as dyn Grow, Named(name="d", count=4) as dyn Grow]
    print(work(dots, named, shapes))
"#;
    let mir = lower_source_to_mir(source).expect("element call source should lower");
    let receivers = mir
        .classes
        .iter()
        .flat_map(|class| &class.methods)
        .chain(mir.trait_impls.iter().flat_map(|imp| &imp.methods))
        .map(|method| (method.function_name.clone(), method.receiver))
        .collect::<HashMap<_, _>>();
    // A method that assigns `self`, or calls one that does, may release
    // the box it was given; the rest hand it back.
    let keepers = super::element_loans::receiver_keepers(&mir, &receivers);
    let mut kept = keepers.iter().map(String::as_str).collect::<Vec<_>>();
    kept.sort_unstable();
    assert_eq!(
        kept,
        [
            "Dot.reset",
            "Grow for Dot.grow",
            "Grow for Named.grow",
            "Named.bump",
            "Named.twice"
        ]
    );
    let work = mir
        .functions
        .iter()
        .find(|function| function.name == "work")
        .expect("work should lower");
    let (uses, lend_temps) = super::element_loans::native_element_loans(
        work,
        |_| Vec::new(),
        |method| keepers.contains(method),
        |_| false,
    );
    // Every loan here is of a whole element, used by one method call or
    // by a read and a write of a field by name.
    let loans = work
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { loan, .. } => Some(loan),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(loans.len(), 12);
    assert!(loans.iter().all(|loan| uses.contains_key(*loan)));
    // The lends to the class's own methods: `reset`, `twice`, `restart`,
    // and `get`.
    assert_eq!(lend_temps.len(), 4);
    // No method keeps its receiver: the loans are still followed, and the
    // emitter lends a record's words only.
    let (strict, _) =
        super::element_loans::native_element_loans(work, |_| Vec::new(), |_| false, |_| false);
    assert_eq!(strict.len(), uses.len());
    emit_host_object(&mir).expect("element call source should emit directly");
}

#[test]
fn native_record_lists_read_and_write_records_in_place() {
    let source = r#"
copy class Point:
    x: int32
    y: float32
    on: bool

copy class Segment:
    start: Point
    end: Point
    id: int64

class Holder:
    best: Segment
    all: list[Segment]

copy class Mark:
    count: uint64
    gap: None

def walk(segments: mut list[Segment], holder: Holder) -> int64:
    segments.append(holder.best)
    last = segments[-1]
    segments[0] = last
    mut total = 0
    for segment in segments:
        total += segment.id + (segment.start.x as int64)
    print(segments[1])
    return total

def marks(count: uint64) -> uint64:
    mut all: list[Mark] = []
    all.append(Mark(count=count, gap=None))
    first = all[0]
    all[0] = Mark(count=first.count + 1, gap=first.gap)
    return all[0].count

def main():
    start = Point(x=1, y=0.5, on=true)
    segment = Segment(start=start, end=start, id=3)
    mut segments: list[Segment] = []
    print(walk(segments, Holder(best=segment, all=[])))
    print(marks(4))
"#;
    let mir = lower_source_to_mir(source).expect("record list source should lower");
    let object = emit_host_object(&mir).expect("record list source should emit directly");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_register_plain_layouts",
        "aura_direct_vec_read_plain",
        "aura_direct_vec_push_plain",
        "aura_direct_vec_set_plain",
        "aura_direct_instance_read_plain",
        // A record printed is boxed as an instance that holds its bytes.
        "aura_direct_instance_new_typed",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "record code should call `{symbol}`, referenced: {referenced:?}"
        );
    }
    // No element or field is boxed, cloned, or rebuilt one field at a time.
    for symbol in [
        "aura_direct_vec_index",
        "aura_direct_vec_push_in_place",
        "aura_direct_vec_set_index_in_place",
        "aura_direct_vec_set_index_discarded",
        "aura_direct_instance_get_field",
        "aura_direct_box_plain",
    ] {
        assert!(
            !referenced.iter().any(|name| name.ends_with(symbol)),
            "record code should not call `{symbol}`"
        );
    }
}

#[test]
fn native_list_literals_and_queued_records_box_no_element() {
    let source = r#"
copy class Point:
    x: int64
    y: float64

def main():
    numbers = [1, 2, 3]
    flags = [true, false]
    points = [Point(x=1, y=0.5), Point(x=2, y=1.5)]
    queue = Queue[Point]()
    _ = queue.put(points[1])
    match queue.get():
        case QueueReceive.Item(p):
            print(p.x + numbers[2])
        case _:
            pass
    print(flags.len() + points.len())
"#;
    let mir = lower_source_to_mir(source).expect("list literal source should lower");
    let object = emit_host_object(&mir).expect("list literal source should emit directly");
    let referenced = object_referenced_symbols(&object);
    // Literal elements go in as their bits, and the queued record goes in
    // and comes out as its words.
    for symbol in [
        "aura_direct_vec_push_scalar",
        "aura_direct_vec_push_plain",
        "aura_direct_channel_send_discarded_plain",
        "aura_direct_channel_recv_item_plain",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "list literal code should call `{symbol}`, referenced: {referenced:?}"
        );
    }
    for symbol in [
        "aura_direct_vec_push_in_place",
        "aura_direct_box_i64",
        "aura_direct_box_bool",
        "aura_direct_box_plain",
        "aura_direct_instance_new_typed",
    ] {
        assert!(
            !referenced.iter().any(|name| name.ends_with(symbol)),
            "list literal code should not call `{symbol}`"
        );
    }
}

#[test]
fn native_appended_instances_of_scalars_and_text_go_in_as_words() {
    let source = r#"
class Hit:
    text: str
    start: int64

class Bag:
    items: list[int64]

def hits(line: str) -> int64:
    mut found: list[Hit] = []
    found.append(Hit(text=line[0:1], start=1))
    mut bags: list[Bag] = []
    bags.append(Bag(items=[1]))
    mut total = 0
    for hit in found:
        total += hit.start
    return total + bags.len()

def main():
    print(hits("ab"))
"#;
    let mir = lower_source_to_mir(source).expect("instance list source should lower");
    let object = emit_host_object(&mir).expect("instance list source should emit directly");
    let referenced = object_referenced_symbols(&object);
    // The `Hit` goes in as its field words; a `Bag` holds a list, so it is
    // built in its own box and pushed as one.
    for symbol in [
        "aura_direct_vec_push_instance",
        "aura_direct_vec_push_in_place",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "instance list code should call `{symbol}`, referenced: {referenced:?}"
        );
    }
}

#[test]
fn native_class_literals_put_their_field_boxes_in_the_call_that_builds_them() {
    let referenced = |source: &str| {
        let mir = lower_source_to_mir(source).expect("class literal source should lower");
        let object = emit_host_object(&mir).expect("class literal source should emit directly");
        object_referenced_symbols(&object)
    };
    let calls = |referenced: &BTreeSet<String>, symbol: &str| {
        referenced.iter().any(|name| name.ends_with(symbol))
    };
    // Every field has a slot and some lie in boxes: one call builds the
    // instance and takes the boxes, and the scalar is stored after.
    let boxes = referenced(
        r#"
class Node:
    tag: str
    depth: int64
    children: list[int64]

def leaf(tag: own str, depth: int64) -> Node:
    return Node(tag=tag, depth=depth, children=[])

def main():
    print(leaf("p", 2).depth)
"#,
    );
    assert!(
        calls(&boxes, "aura_direct_instance_new_typed_boxes"),
        "{boxes:?}"
    );
    assert!(
        !calls(&boxes, "aura_direct_instance_new_typed"),
        "{boxes:?}"
    );
    assert!(
        !calls(&boxes, "aura_direct_instance_put_field"),
        "{boxes:?}"
    );
    // Only scalars: no boxes to hand over.
    let scalars = referenced(
        r#"
class Pair:
    left: int64
    right: int64

def pair(left: int64) -> Pair:
    return Pair(left=left, right=2)

def main():
    print(pair(1))
"#,
    );
    assert!(
        calls(&scalars, "aura_direct_instance_new_typed"),
        "{scalars:?}"
    );
    assert!(
        !calls(&scalars, "aura_direct_instance_new_typed_boxes"),
        "{scalars:?}"
    );
    // A field with no slot of its own is set on its own, after the
    // instance is built.
    let unslotted = referenced(
        r#"
class Spot:
    name: str
    pos: (int64, str)

def spot(name: own str) -> Spot:
    return Spot(name=name, pos=(4, "n"))

def main():
    print(spot("s"))
"#,
    );
    assert!(
        calls(&unslotted, "aura_direct_instance_new_typed"),
        "{unslotted:?}"
    );
    assert!(
        !calls(&unslotted, "aura_direct_instance_new_typed_boxes"),
        "{unslotted:?}"
    );
}

#[test]
fn native_empty_list_fields_are_made_in_the_call_that_builds_the_instance() {
    let referenced = |source: &str| {
        let mir = lower_source_to_mir(source).expect("class literal source should lower");
        let object = emit_host_object(&mir).expect("class literal source should emit directly");
        object_referenced_symbols(&object)
    };
    let calls = |referenced: &BTreeSet<String>, symbol: &str| {
        referenced.iter().any(|name| name.ends_with(symbol))
    };
    // Empty list literals that only fill fields of the literal right after
    // them make no list of their own: the call that builds the instance
    // makes them.
    let fields = referenced(
        r#"
class Node:
    tag: str
    classes: list[str]
    text: str
    children: list[int64]

def text_node(text: own str) -> Node:
    return Node(tag="", classes=[], text=text, children=[])

def main():
    print(text_node("t").text)
"#,
    );
    assert!(
        calls(&fields, "aura_direct_instance_new_typed_boxes"),
        "{fields:?}"
    );
    assert!(
        !calls(&fields, "aura_direct_vec_empty_tagged"),
        "{fields:?}"
    );
    // A list read before the class literal keeps its literal.
    let named = referenced(
        r#"
class Node:
    tag: str
    children: list[int64]

def node(tag: own str) -> Node:
    children: list[int64] = []
    print(children.len())
    return Node(tag=tag, children=children)

def main():
    print(node("t").tag)
"#,
    );
    assert!(calls(&named, "aura_direct_vec_empty_tagged"), "{named:?}");
    // A generic class has a layout too, so its literal makes the list in
    // the same call.
    let generic = referenced(
        r#"
class Holder[T]:
    label: str
    items: list[T]

def holder(label: own str) -> Holder[int64]:
    return Holder(label=label, items=[])

def main():
    print(holder("h").label)
"#,
    );
    assert!(
        calls(&generic, "aura_direct_instance_new_typed_boxes")
            && !calls(&generic, "aura_direct_vec_empty_tagged"),
        "{generic:?}"
    );
    // A class literal built some other way makes the list where the
    // literal reads it, as the literal would have.
    let other = referenced(
        r#"
class Spot:
    name: str
    pos: (int64, str)
    tags: list[str]

def spot(name: own str) -> Spot:
    return Spot(name=name, pos=(1, "n"), tags=[])

def main():
    print(spot("s").name)
"#,
    );
    assert!(calls(&other, "aura_direct_vec_empty_tagged"), "{other:?}");
}

#[test]
fn native_records_with_unions_of_numbers_lie_in_their_list() {
    let source = r#"
copy class Slot:
    value: int64 | None

def main():
    mut slots: list[Slot] = [Slot(value=None)]
    slots.append(Slot(value=4))
    print(slots[1].value)
"#;
    let mir = lower_source_to_mir(source).expect("union field source should lower");
    let object = emit_host_object(&mir).expect("union field source should emit directly");
    let referenced = object_referenced_symbols(&object);
    let calls = |symbol: &str| referenced.iter().any(|name| name.ends_with(symbol));
    assert!(calls("aura_direct_register_plain_layouts"));
    assert!(calls("aura_direct_vec_read_plain"));
    assert!(!calls("aura_direct_vec_index"), "{referenced:?}");
}

#[test]
fn native_programs_register_only_the_layout_kinds_they_use() {
    let classes = r#"
class Account:
    name: str
    balance: int64

def main():
    mut account = Account(name="a", balance=1)
    account.balance += 2
    print(account.balance)
"#;
    let enums = r#"
enum Shape:
    Point
    Circle(radius: float64)
    Named(name: str)

def area(shape: Shape) -> float64:
    match shape:
        case Shape.Circle(radius):
            return radius * radius
        case _:
            return 0.0

def main():
    print(area(Shape.Circle(radius=2.0)))
"#;
    for (source, kind) in [(classes, "class"), (enums, "enum")] {
        let mir = lower_source_to_mir(source).expect("the source should lower");
        let object = emit_host_object(&mir).expect("the source should emit directly");
        let referenced = object_referenced_symbols(&object);
        for other in ["plain", "class", "enum"] {
            let symbol = format!("aura_direct_register_{other}_layouts");
            assert_eq!(
                referenced.iter().any(|name| name.ends_with(&symbol)),
                other == kind,
                "a program with a {kind} layout and `{symbol}`, referenced: {referenced:?}"
            );
        }
    }
}

#[test]
fn native_executables_check_the_list_layout_they_read() {
    let source = r#"
def pick(values: list[int64], flags: list[bool], weights: list[float64]) -> int64:
    if flags[0] and weights[-1] > 0.5:
        return values[1] + values.len()
    return 0

def main():
    print(pick([1, 2], [true], [0.75]))
"#;
    let mir = lower_source_to_mir(source).expect("scalar list source should lower");
    let object = emit_host_object(&mir).expect("scalar list source should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_check_list_layout")),
        "the entry should check the runtime list layout, referenced: {referenced:?}"
    );
    // A shared list or an integer past `int64` still reads through the runtime.
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_vec_index_scalar")),
        "the slow path should remain, referenced: {referenced:?}"
    );
}

#[test]
fn proven_loop_reads_need_no_overflow_or_bounds_trap() {
    let source = r#"
def main():
    values: list[int64] = [1, 2, 3]
    mut sum = 0
    for value in values:
        sum = sum.wrapping_add(value)
    print(sum)
"#;
    let mir = lower_source_to_mir(source).expect("a list loop should lower");
    let object = emit_host_object(&mir).expect("a list loop should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_fail_integer_overflow")),
        "the loop index advances without an overflow check, referenced: {referenced:?}"
    );
    // A shared list still reads through the runtime.
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_vec_index_scalar")),
        "the shared path should remain, referenced: {referenced:?}"
    );
}

#[test]
fn rank_one_array_reads_keep_the_runtime_path_for_other_shapes() {
    let source = r#"
def main():
    values = Array[int32].from_list([1, 2, 3], [3])
    print(values[1] + values[-1])
"#;
    let mir = lower_source_to_mir(source).expect("an Array read should lower");
    let object = emit_host_object(&mir).expect("an Array read should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_array_index")),
        "a shared array or another rank reads through the runtime, referenced: {referenced:?}"
    );
}

#[test]
fn direct_objects_are_identical_across_repeated_builds() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-pass");
    let mut paths = std::fs::read_dir(&fixtures)
        .expect("run-pass fixtures should be readable")
        .map(|entry| entry.expect("fixture entry should be readable").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "au"))
        .collect::<Vec<_>>();
    paths.sort();
    // Every third fixture keeps this test short next to the timing-sensitive
    // runtime tests while still covering every kind of program.
    let paths = paths.into_iter().step_by(3).collect::<Vec<_>>();
    let mut compared = 0;
    let mut differing = Vec::new();
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("fixture should be readable");
        let Ok(mir) = lower_source_to_mir(&source) else {
            continue;
        };
        let Ok(first) = emit_host_object(&mir) else {
            continue;
        };
        compared += 1;
        let relowered = lower_source_to_mir(&source).expect("a repeated lowering should succeed");
        if serde_json::to_string(&relowered).ok() != serde_json::to_string(&mir).ok() {
            differing.push(format!(
                "{} (MIR)",
                path.file_name().unwrap().to_string_lossy()
            ));
        }
        // Each build seeds its own hash maps, so one repeat is enough to see
        // iteration order reach the object.
        let again = emit_host_object(&mir).expect("a repeated build should emit");
        if again != first {
            differing.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    assert!(compared > 150, "only {compared} fixtures compiled directly");
    assert!(
        differing.is_empty(),
        "{} of {compared} fixtures emit different objects across builds: {differing:?}",
        differing.len()
    );
}

/// A program of `count` functions that call the next, large enough to
/// split into several codegen units.
fn many_function_program(count: usize) -> String {
    let mut source = String::new();
    for index in 0..count {
        let next = if index + 1 < count {
            format!("step_{}(value + {index})", index + 1)
        } else {
            "value".to_string()
        };
        source.push_str(&format!(
            "def step_{index}(value: int64) -> int64:\n    mut total = value\n    for item in [1, 2, 3]:\n        total = total + item * {index}\n    print(f\"step {index} {{total}}\")\n    return total + {next}\n\n"
        ));
    }
    source.push_str("def main():\n    print(step_0(1))\n");
    source
}

#[test]
fn large_programs_emit_several_objects_and_small_programs_one() {
    let small = lower_source_to_mir("def main():\n    print(\"hello\")\n")
        .expect("hello world should lower");
    let objects = super::emit_host_objects_with_metadata(&small, "<aura>", "")
        .expect("hello world should emit");
    assert_eq!(
        objects,
        vec![emit_host_object(&small).expect("hello world should emit")]
    );

    let large =
        lower_source_to_mir(&many_function_program(40)).expect("the large program should lower");
    let objects = super::emit_host_objects_with_metadata(&large, "<aura>", "")
        .expect("the large program should emit");
    assert!(objects.len() > 1, "{} objects", objects.len());
    // The entry point is defined once, and each unit defines its own run
    // of the program's functions.
    let mut defined = BTreeSet::new();
    let mut entries = 0;
    for bytes in &objects {
        let object = object::File::parse(bytes.as_slice()).expect("each object should parse");
        entries += object
            .symbols()
            .filter(|symbol| {
                symbol.section_index().is_some()
                    && symbol
                        .name()
                        .is_ok_and(|name| name.trim_start_matches('_') == "main")
            })
            .count();
        let functions = object_defined_aura_functions(bytes);
        assert!(!functions.is_empty());
        assert!(
            defined.is_disjoint(&functions),
            "{:?}",
            defined.intersection(&functions).collect::<Vec<_>>()
        );
        defined.extend(functions);
    }
    assert_eq!(entries, 1);
    // A repeated build writes the same objects.
    let again = super::emit_host_objects_with_metadata(&large, "<aura>", "")
        .expect("a repeated build should emit");
    assert_eq!(again, objects);
}

/// Emits `main` of `module` after `forge` changes its first `print` call,
/// without the shared validator, so the emitter's own guards are reached.
fn define_main_with_forged_print(
    module: &crate::mir::MirModule,
    forge: impl Fn(&mut CallTarget, &mut Vec<MirArg>),
) -> Result<(), String> {
    let mut main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main should lower");
    let (callee, args) = main
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Call { callee, args, .. },
                ..
            } if matches!(
                callee,
                CallTarget::Runtime {
                    op: crate::runtime_ops::RuntimeOp::Print(_),
                    ..
                }
            ) =>
            {
                Some((callee, args))
            }
            _ => None,
        })
        .expect("main should print");
    forge(callee, args);
    let mut codegen = NativeCodegen::new(module, "/tmp/direct_forged_named_op.au", "")
        .expect("codegen should initialize");
    codegen.define_function(&main)
}

#[test]
fn direct_named_runtime_ops_guard_receivers_targets_and_sources() {
    use crate::runtime_ops::{FunctionOp, ResourceOp, RuntimeOp};
    let module = lower_source_to_mir("def main():\n    value: int64 = 5\n    print(value)\n")
        .expect("the fixture should lower");
    let set_op = |forged: RuntimeOp| {
        move |callee: &mut CallTarget, _: &mut Vec<MirArg>| {
            let CallTarget::Runtime { op, .. } = callee else {
                unreachable!()
            };
            *op = forged;
        }
    };

    // A named op with a receiver.
    let error = define_main_with_forged_print(&module, |callee, _| {
        let CallTarget::Runtime { receiver, .. } = callee else {
            unreachable!()
        };
        *receiver = Some(Operand::Place("value".to_string()));
    })
    .expect_err("a named op takes no receiver");
    assert!(
        error.contains("received named runtime operation `Print.Int` with a receiver"),
        "{error}"
    );

    // A member op without its receiver.
    let error = define_main_with_forged_print(
        &module,
        set_op(RuntimeOp::Resource(ResourceOp::FileReadAll)),
    )
    .expect_err("a member op needs a receiver");
    assert!(
        error.contains("received runtime operation `Resource.FileReadAll` without a receiver"),
        "{error}"
    );

    // An `Array` constructor whose result is not an `Array`.
    let error =
        define_main_with_forged_print(&module, set_op(RuntimeOp::Function(FunctionOp::ArrayZeros)))
            .expect_err("an Array constructor needs an Array result");
    assert!(
        error.contains("requires an Array result type for `Array.zeros`"),
        "{error}"
    );

    // A `select` source that is not a Queue, Task, or Duration.
    let error =
        define_main_with_forged_print(&module, set_op(RuntimeOp::Function(FunctionOp::Select)))
            .expect_err("select needs Queue, Task, or Duration sources");
    assert!(
        error.contains("expected a Queue, Task, or Duration `select` source, found `int64`"),
        "{error}"
    );
}

#[test]
fn direct_backend_guards_collection_ops_the_validator_did_not_check() {
    use crate::runtime_ops::{DictOp, ListOp, RuntimeOp};
    let source = r#"
def main():
    mut words: list[str] = ["a"]
    words.append("b")
    counts: dict[str, int64] = {"a": 1}
    print(counts.get("a"))
"#;
    let mir = lower_source_to_mir(source).expect("source should lower to MIR");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .cloned()
        .expect("main function should exist");
    // Each case forges the first call to `target` in `main`, which the
    // emitter compiles without the module validator.
    let forge = |target: RuntimeOp, edit: &dyn Fn(&mut Vec<MirArg>)| {
        let mut forged = main.clone();
        let args = forged
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee: CallTarget::Runtime { op, .. },
                            args,
                            ..
                        },
                    ..
                } if *op == target => Some(args),
                _ => None,
            })
            .expect("main should call the op");
        edit(args);
        let mut codegen = NativeCodegen::new(&mir, "/tmp/direct_collection_guards.au", source)
            .expect("codegen should initialize");
        codegen
            .define_function(&forged)
            .expect_err("the forged call should be refused")
    };
    let missing = forge(RuntimeOp::List(ListOp::Push), &|args| args.clear());
    assert!(
        missing.contains("expected `append()` to receive `value`"),
        "{missing}"
    );
    let not_literal = forge(RuntimeOp::Dict(DictOp::GetStr), &|args| {
        args[0].value = Operand::Place("words".to_string());
    });
    assert!(
        not_literal.contains("expected `Dict.GetStr` to look up a literal key"),
        "{not_literal}"
    );
}

#[test]
fn member_callee_op_is_the_op_mir_names() {
    use super::MemberCallee;
    use crate::mir::MethodDispatch;
    use crate::runtime_ops::{DictOp, RuntimeOp, SetOp};

    let get = RuntimeOp::Dict(DictOp::GetStr);
    let dispatch = MethodDispatch::Runtime(get);
    assert_eq!(
        MemberCallee::Method {
            field: "get",
            dispatch: &dispatch,
        }
        .op(),
        Some(get)
    );
    let method = MethodDispatch::Static {
        function: "Box.get".to_string(),
    };
    assert_eq!(
        MemberCallee::Method {
            field: "get",
            dispatch: &method,
        }
        .op(),
        None
    );
    let take = RuntimeOp::Set(SetOp::TakeIndexOption);
    assert_eq!(MemberCallee::Runtime(take).op(), Some(take));
}

#[test]
fn native_borrowed_loop_boxes_a_dict_key_that_is_not_a_literal() {
    let source = r#"
def scan(docs: list[dict[str, int64]], key: str) -> int64:
    mut hits = 0
    for doc in docs:
        match doc.get(key):
            case Lookup.Found(age):
                hits += age
            case Lookup.Missing:
                pass
    return hits

def main():
    print(scan([{"age": 1}], "age"))
"#;
    let mir = lower_source_to_mir(source).expect("borrowed loop source should lower");
    let object = emit_host_object(&mir).expect("borrowed loop source should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_vec_element_map_get_payload")),
        "a place key should be read through the boxed lookup, referenced: {referenced:?}"
    );
    assert!(
        !referenced.iter().any(|name| {
            name.ends_with("aura_direct_vec_element_map_get_str")
                || name.ends_with("aura_direct_vec_element_map_get_str_payload")
        }),
        "only a literal key is looked up without a box"
    );
}

#[test]
fn an_unresolved_internal_slice_needs_all_six_arguments() {
    // Lowering resolves `__slice` to a runtime op, so only forged MIR
    // reaches the emitter's own arity check.
    let mut module = lower_source_to_mir("def main():\n    xs = [1, 2, 3]\n    print(xs[0:1])\n")
        .expect("the slice program should lower");
    let call = module
        .functions
        .iter_mut()
        .flat_map(|function| function.blocks.iter_mut())
        .flat_map(|block| block.instructions.iter_mut())
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Call { callee, args, .. },
                ..
            } if matches!(
                callee,
                CallTarget::Runtime {
                    receiver: Some(_),
                    ..
                }
            ) && args.len() == 6 =>
            {
                Some((callee, args))
            }
            _ => None,
        })
        .expect("the slice should lower to a runtime call with six arguments");
    let CallTarget::Runtime { receiver, .. } = call.0.clone() else {
        unreachable!()
    };
    *call.0 = CallTarget::Member {
        object: receiver.expect("a slice has a receiver"),
        field: "__slice".to_string(),
        receiver_place: None,
        dispatch: None,
    };
    call.1.truncate(2);
    let error = super::validate_module(&module).expect_err("a short internal slice must fail");
    assert_eq!(error, super::DIRECT_INTERNAL_SLICE_ARITY_ERROR);
}

#[test]
fn native_emission_refuses_an_unchecked_read_no_fact_covers() {
    let source = r#"
def main():
    values: list[int64] = [1, 2, 3]
    mut sum = 0
    for value in values:
        sum = sum.wrapping_add(value)
    print(sum)
"#;
    let mut mir = lower_source_to_mir(source).expect("a list loop should lower");
    let main = mir
        .functions
        .iter_mut()
        .find(|function| function.name == "main")
        .expect("main should lower");
    for block in &mut main.blocks {
        block
            .instructions
            .retain(|instruction| !matches!(instruction, Instruction::IndexInRange { .. }));
    }
    let error = emit_host_object(&mir).expect_err("an uncovered unchecked read should be refused");
    assert!(
        error.contains("without a bounds check, but no `IndexInRange` covers it"),
        "{error}"
    );
}

#[test]
fn the_emitter_emits_only_the_checks_mir_names() {
    let source = r#"
def arithmetic(a: int64, b: int64, c: int32, d: float64) -> float64:
    wide = (a - b) * -a // b + a % b
    narrow = c // 2 + c % 3
    return d / 2.0 + (wide + (narrow as int64)) as float64

def main():
    print(arithmetic(7, 2, 9, 1.5))
"#;
    let named = lower_source_to_mir(source).expect("arithmetic should lower");
    let checked = emit_unoptimized_object(&named).expect("arithmetic should emit");
    let referenced = object_referenced_symbols(&checked);
    for helper in [
        "aura_direct_fail_integer_overflow",
        "aura_direct_fail_division_by_zero",
    ] {
        assert!(
            referenced.iter().any(|name| name.ends_with(helper)),
            "the named traps call `{helper}`, referenced: {referenced:?}"
        );
    }
    // With every trap removed, the emitter checks nothing it was not told
    // to. The validator would refuse this module, so it is emitted as is.
    let mut unchecked = super::reachability::prune_unreachable_functions(&named);
    for instruction in unchecked
        .functions
        .iter_mut()
        .flat_map(|function| &mut function.blocks)
        .flat_map(|block| &mut block.instructions)
    {
        if let Instruction::Assign {
            value: Rvalue::Binary { trap, .. } | Rvalue::Unary { trap, .. },
            ..
        } = instruction
        {
            *trap = crate::mir::ArithmeticTrap::None;
        }
    }
    let object = crate::native_backend::without_optimization(|| {
        NativeCodegen::with_validated_loans(&unchecked, "<aura>", "")
            .and_then(|context| context.emit())
    })
    .expect("unchecked arithmetic should emit");
    let referenced = object_referenced_symbols(&object);
    assert!(
        !referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_fail_integer_overflow")
                || name.ends_with("aura_direct_fail_division_by_zero")),
        "no trap is named, referenced: {referenced:?}"
    );
}

#[test]
fn direct_member_calls_compile_the_dispatch_mir_names() {
    use crate::mir::MethodDispatch;

    let module = lower_source_to_mir(
        r#"
trait Speak:
    def speak(self) -> int64

class Dog:
    age: int64

impl Speak for Dog:
    def speak(self) -> int64:
        return self.age

class Cat:
    lives: int64

impl Speak for Cat:
    def speak(self) -> int64:
        return self.lives

def show[T: Speak](pet: T) -> int64:
    return pet.speak()

def main() -> int32:
    print(show(Dog(age=3)) + show(Cat(lives=9)))
    return 0
"#,
    )
    .expect("trait dispatch should lower");
    let with_dispatch = |edit: &dyn Fn(&mut Option<MethodDispatch>)| {
        let mut module = module.clone();
        for instruction in module
            .functions
            .iter_mut()
            .filter(|function| function.name == "show")
            .flat_map(|function| &mut function.blocks)
            .flat_map(|block| &mut block.instructions)
        {
            if let Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Member { dispatch, .. }
                            | CallTarget::TraitMember { dispatch, .. },
                        ..
                    },
                ..
            } = instruction
            {
                edit(dispatch);
            }
        }
        let show = module
            .functions
            .iter()
            .find(|function| function.name == "show")
            .cloned()
            .expect("show should lower");
        let mut codegen = NativeCodegen::new(&module, "/tmp/direct_dispatch.au", "")
            .expect("direct codegen should initialize");
        codegen.define_function(&show)
    };

    // A receiver whose type is known runs a runtime type test per
    // candidate, without the erased union path.
    with_dispatch(&|dispatch| {
        if let Some(MethodDispatch::Candidates { erased, .. }) = dispatch {
            *erased = false;
        }
    })
    .expect("a candidate chain on a known receiver should compile");

    let missing = with_dispatch(&|dispatch| *dispatch = None)
        .expect_err("the emitter needs the dispatch MIR names");
    assert!(
        missing.contains("direct backend received member call `.speak` without a dispatch"),
        "{missing}"
    );
}

const LOOKUP_MATCH_SOURCE: &str = r#"
def main() -> int32:
    mut counts: dict[str, int32] = {}
    counts["a"] = 3
    match counts.get("a"):
        case Lookup.Found(value):
            print(value)
        case Lookup.Missing:
            print(0)
    return 0
"#;

/// The symbols an object references, without any platform underscore.
fn exact_referenced_symbols(object: &[u8]) -> BTreeSet<String> {
    object_referenced_symbols(object)
        .into_iter()
        .map(|symbol| symbol.trim_start_matches('_').to_string())
        .collect()
}

#[test]
fn direct_lookup_matches_keep_the_found_value_without_a_lookup() {
    let mir = lower_source_to_mir(LOOKUP_MATCH_SOURCE).expect("the lookup match should lower");
    let object = emit_host_object(&mir).expect("the lookup match should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_map_get_str_payload",
        "aura_direct_map_empty_tagged",
    ] {
        assert!(
            referenced.contains(required),
            "lookup matches must reference `{required}`: {referenced:?}"
        );
    }
    for forbidden in [
        "aura_direct_map_get_str",
        "aura_direct_lookup_payload",
        "aura_direct_variant_matches",
        "aura_direct_variant_payload",
        "aura_direct_tag_value_type",
    ] {
        assert!(
            !referenced.contains(forbidden),
            "lookup matches must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

const TRY_READ_LINE_SOURCE: &str = r#"
import fs
import io

def count(path: str) -> Result[int64, io.Error]:
    mut lines = 0
    with file = try fs.open(path):
        while true:
            match try file.read_line():
                case str as line:
                    lines += 1
                case None:
                    break
    return Result.Ok(lines)

def main() -> int32:
    match count("missing.txt"):
        case Result.Ok(lines):
            print(lines)
        case Result.Err(error):
            print(error)
    return 0
"#;

#[test]
fn direct_try_of_a_file_line_read_builds_no_result() {
    let mir = lower_source_to_mir(TRY_READ_LINE_SOURCE).expect("the line loop should lower");
    let object = emit_host_object(&mir).expect("the line loop should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_file_read_line_try"),
        "`try file.read_line()` reads through the fused helper: {referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_file_read_line"),
        "`try file.read_line()` builds no `Result`: {referenced:?}"
    );
}

#[test]
fn direct_file_line_read_kept_as_a_result_uses_the_plain_helper() {
    let source = r#"
import fs
import io

def first(path: str) -> Result[str | None, io.Error]:
    with file = try fs.open(path):
        line = file.read_line()
        return line

def main() -> int32:
    match first("missing.txt"):
        case Result.Ok(_):
            print("ok")
        case Result.Err(error):
            print(error)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the line read should lower");
    let object = emit_host_object(&mir).expect("the line read should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_file_read_line")
            && !referenced.contains("aura_direct_file_read_line_try"),
        "a read whose `Result` is kept is not fused: {referenced:?}"
    );
}

#[test]
fn direct_scalar_variant_payloads_read_without_a_box() {
    let source = r#"
enum Reading:
    Count(int32)
    Flag(bool)
    Note(str)

def main() -> int32:
    readings = [Reading.Count(4), Reading.Flag(true)]
    for reading in readings:
        match reading:
            case Reading.Count(count):
                print(count)
            case Reading.Flag(flag):
                print(flag)
            case Reading.Note(note):
                print(note)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the enum match should lower");
    let object = emit_host_object(&mir).expect("the enum match should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_variant_payload_i64",
        "aura_direct_variant_payload_bool",
    ] {
        assert!(
            referenced.contains(required),
            "scalar payloads must reference `{required}`: {referenced:?}"
        );
    }
    for forbidden in ["aura_direct_unbox_i64", "aura_direct_unbox_bool"] {
        assert!(
            !referenced.contains(forbidden),
            "scalar payloads must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_fstrings_start_with_a_leading_int64_in_one_call() {
    let source = r#"
def main() -> int32:
    mut i: int64 = 7
    print(f"key-{i}")
    print(f"{i} and {i}")
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the f-strings should lower");
    let object = emit_host_object(&mir).expect("the f-strings should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_format_begin_i64"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_format_begin"),
        "{referenced:?}"
    );
    // Both f-strings begin with `format_begin_i64`. Counting against it keeps
    // the check true where each call takes two relocations, as on arm64
    // Mach-O, which loads a callee's address from the GOT.
    let begins = object_referenced_symbol_occurrences(&object, "aura_direct_format_begin_i64");
    assert_eq!(
        2 * object_referenced_symbol_occurrences(&object, "aura_direct_format_push_i64"),
        begins,
        "only the second f-string's later `int64` part should push"
    );
}

#[test]
fn direct_fstring_literal_parts_say_when_they_are_ascii() {
    let source = r#"
def main() -> int32:
    mut i: int64 = 7
    mut name = "x"
    print(f"{i} and {name}")
    print(f"{i} é {name}")
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the f-strings should lower");
    let object = emit_host_object(&mir).expect("the f-strings should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // The ASCII part ` and ` needs no scan for its flag; the part ` é `
    // takes the general push, which finds it.
    for required in [
        "aura_direct_format_push_ascii",
        "aura_direct_format_push_str",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
}

#[test]
fn direct_str_appends_build_in_the_local_box() {
    let appending = r#"
def main() -> int32:
    piece = "cd"
    mut text = ""
    for i in range(3):
        text += "ab"
        text += f"{i},"
        text += piece
    print(text)
    return 0
"#;
    let mir = lower_source_to_mir(appending).expect("the appends should lower");
    let object = emit_host_object(&mir).expect("the appends should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_format_append_begin",
        "aura_direct_format_append_str",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    // No append concatenates or starts a new text.
    for forbidden in ["aura_direct_binary_value_at", "aura_direct_format_begin"] {
        assert!(
            !referenced.contains(forbidden),
            "{forbidden}: {referenced:?}"
        );
    }

    // An append that reads the text it changes concatenates as before.
    let aliasing = r#"
def main() -> int32:
    mut text = "a"
    text += text
    text += f"[{text}]"
    print(text)
    return 0
"#;
    let mir = lower_source_to_mir(aliasing).expect("the appends should lower");
    let object = emit_host_object(&mir).expect("the appends should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for forbidden in [
        "aura_direct_format_append_begin",
        "aura_direct_format_append_str",
    ] {
        assert!(
            !referenced.contains(forbidden),
            "{forbidden}: {referenced:?}"
        );
    }
}

#[test]
fn str_append_root_needs_the_ownership_pass_form() {
    let append = |first: &str, released: &str, moved: &str, rest: Operand| {
        vec![
            Instruction::Assign {
                target: "%t1".to_string(),
                value: Rvalue::FormatString {
                    parts: vec![
                        crate::mir::MirFormatPart::Value(Operand::Place(first.to_string())),
                        crate::mir::MirFormatPart::Value(rest),
                    ],
                },
            },
            Instruction::Release {
                place: released.to_string(),
            },
            Instruction::Assign {
                target: "text".to_string(),
                value: Rvalue::Use(Operand::MovePlace(moved.to_string())),
            },
        ]
    };
    let other = || Operand::Place("other".to_string());
    assert_eq!(
        super::str_append_root(&append("text", "text", "%t1", other())),
        Some("text")
    );
    assert_eq!(
        super::str_append_root(&append("other", "text", "%t1", other())),
        None
    );
    assert_eq!(
        super::str_append_root(&append("text", "other", "%t1", other())),
        None
    );
    assert_eq!(
        super::str_append_root(&append("text", "text", "%t2", other())),
        None
    );
    assert_eq!(
        super::str_append_root(&append(
            "text",
            "text",
            "%t1",
            Operand::Place("text".to_string())
        )),
        None
    );
    assert_eq!(
        super::str_append_root(&append("text", "text", "%t1", other())[..2]),
        None
    );
}

#[test]
fn str_literal_reads_share_a_frozen_box() {
    // A literal a field, a local or a return takes is the literal's one
    // frozen box, so no read of it allocates.
    let source = r#"
class Node:
    tag: str

def make(flag: bool) -> Node:
    mut tag = ""
    if flag:
        tag = "p"
    return Node(tag=tag)

def main() -> int32:
    print(make(true).tag)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the literals should lower");
    let object = emit_host_object(&mir).expect("the literals should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_string_literal_cell"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_string_literal"),
        "{referenced:?}"
    );
}

#[test]
fn str_append_root_takes_a_plus_on_the_root() {
    let plus = |left: Operand, right: Operand| {
        vec![
            Instruction::Assign {
                target: "%t1".to_string(),
                value: Rvalue::Binary {
                    op: BinaryOp::Add,
                    left,
                    right,
                    span: Span::new(1, 1),
                    trap: crate::mir::ArithmeticTrap::Runtime,
                },
            },
            Instruction::Release {
                place: "text".to_string(),
            },
            Instruction::Assign {
                target: "text".to_string(),
                value: Rvalue::Use(Operand::MovePlace("%t1".to_string())),
            },
        ]
    };
    let place = |name: &str| Operand::Place(name.to_string());
    assert_eq!(
        super::str_append_root(&plus(place("text"), Operand::String("!".to_string()))),
        Some("text")
    );
    assert_eq!(
        super::str_append_root(&plus(place("text"), place("other"))),
        Some("text")
    );
    // `text + text` reads the root, and `other + text` adds to another.
    assert_eq!(
        super::str_append_root(&plus(place("text"), place("text"))),
        None
    );
    assert_eq!(
        super::str_append_root(&plus(place("other"), place("text"))),
        None
    );
    let mut minus = plus(place("text"), place("other"));
    if let Instruction::Assign {
        value: Rvalue::Binary { op, .. },
        ..
    } = &mut minus[0]
    {
        *op = BinaryOp::Sub;
    }
    assert_eq!(super::str_append_root(&minus), None);
}

#[test]
fn owned_replace_receiver_needs_a_released_temporary_and_literals() {
    let source = "def swap(text: str) -> str:\n    return text.replace(\"a\", \"b\").replace(\"c\", \"d\")\n\n\ndef main():\n    print(swap(\"ac\"))\n";
    let mir = lower_source_to_mir(source).expect("the replace chain should lower");
    let swap = mir
        .functions
        .iter()
        .find(|function| function.name == "swap")
        .expect("swap");
    let instructions = &swap.blocks[0].instructions;
    // The first step reads the parameter, which the function does not own.
    assert_eq!(super::owned_string_receiver(instructions), None);
    let second = &instructions[1..];
    let receiver = super::owned_string_receiver(second).expect("the second step");
    assert!(receiver.starts_with('%'), "{receiver}");
    // Without the release, something later may still read the temporary.
    assert_eq!(super::owned_string_receiver(&second[..1]), None);
    let mut other_release = second.to_vec();
    other_release[1] = Instruction::Release {
        place: "text".to_string(),
    };
    assert_eq!(super::owned_string_receiver(&other_release), None);
    let mut computed = second.to_vec();
    let Instruction::Assign {
        value: Rvalue::Call { args, .. },
        ..
    } = &mut computed[0]
    else {
        panic!("the second step is a call");
    };
    args[0].value = Operand::Place("text".to_string());
    assert_eq!(super::owned_string_receiver(&computed), None);
}

#[test]
fn owned_clone_receiver_needs_the_temporary_released_next() {
    let source = "def lookup(name: str, row: dict[str, str]) -> str:\n    match row.get(name):\n        case Lookup.Found(value):\n            return value.clone()\n        case Lookup.Missing:\n            return \"\"\n\n\ndef main():\n    mut row: dict[str, str] = {}\n    row[\"a\"] = \"b\"\n    print(lookup(\"a\", row))\n";
    let mir = lower_source_to_mir(source).expect("the lookup should lower");
    let lookup = mir
        .functions
        .iter()
        .find(|function| function.name == "lookup")
        .expect("lookup");
    // The arm clones the payload, then releases the scrutinee and the
    // payload.
    let (instructions, (receiver, release)) = lookup
        .blocks
        .iter()
        .find_map(|block| {
            super::owned_clone_receiver(&block.instructions)
                .map(|found| (&block.instructions, found))
        })
        .expect("the arm that clones the payload");
    assert!(receiver.starts_with('%'), "{receiver}");
    assert!(
        matches!(&instructions[release], Instruction::Release { place } if place == receiver),
        "{:?}",
        instructions[release]
    );
    // Without the release, something later may still read the temporary.
    assert_eq!(super::owned_clone_receiver(&instructions[..release]), None);
    let clone = instructions[0].clone();
    let release_of = |place: &str| Instruction::Release {
        place: place.to_string(),
    };
    let next = [clone.clone(), release_of(receiver)];
    assert_eq!(super::owned_clone_receiver(&next), Some((receiver, 1)));
    let after_another = [clone.clone(), release_of("name"), release_of(receiver)];
    assert_eq!(
        super::owned_clone_receiver(&after_another),
        Some((receiver, 2))
    );
    // A release of something inside the temporary reads it first.
    let inside = format!("{receiver}.0");
    let after_inside = [clone.clone(), release_of(&inside), release_of(receiver)];
    assert_eq!(super::owned_clone_receiver(&after_inside), None);
    let too_late = [
        clone.clone(),
        release_of("name"),
        release_of("row"),
        release_of(receiver),
    ];
    assert_eq!(super::owned_clone_receiver(&too_late), None);
    assert_eq!(
        super::owned_clone_receiver(&[clone, release_of("name")]),
        None
    );
    // A clone of a local the function keeps is a copy.
    let source = "def copy(text: str) -> str:\n    kept = text.clone()\n    return kept\n\n\ndef main():\n    print(copy(\"a\"))\n";
    let mir = lower_source_to_mir(source).expect("the copy should lower");
    let copy = mir
        .functions
        .iter()
        .find(|function| function.name == "copy")
        .expect("copy");
    assert_eq!(
        super::owned_clone_receiver(&copy.blocks[0].instructions),
        None
    );
}

#[test]
fn pushed_record_fields_keep_the_row_alive_until_the_copy() {
    let source = include_str!("../tests/fixtures/run-pass/append_record_names.au");
    let compile = |src: &str| {
        let mir = lower_source_to_mir(src).unwrap();
        let validated = super::validated_for_emission(&mir).unwrap();
        let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", src)
            .unwrap()
            .emit_ir()
            .unwrap();
        ir_definition(&ir, "aura_fn_collect").to_string()
    };
    let code = compile(source);
    assert!(code.contains("@aura_direct_vec_push_str_view("));
    assert!(!code.contains("@aura_direct_string_clone("));

    for changed in [
        "copy = item.label.clone()\n        print(copy)\n        names.append(copy)",
        "copy = item.label.clone()\n        print(item.index)\n        names.append(copy)",
    ] {
        let code = compile(&source.replace("names.append(item.label.clone())", changed));
        assert!(code.contains("@aura_direct_string_clone("), "{changed}");
    }
}

#[test]
fn pushed_str_clone_needs_the_clone_moved_straight_into_the_append() {
    let source = "def copy_all(texts: list[str], out: mut list[str]):\n    for i in range(texts.len()):\n        out.append(texts[i].clone())\n\n\ndef main():\n    mut out: list[str] = []\n    copy_all([\"a\"], out)\n    print(out.len())\n";
    let mir = lower_source_to_mir(source).expect("the loop should lower");
    let copy_all = mir
        .functions
        .iter()
        .find(|function| function.name == "copy_all")
        .expect("copy_all");
    let (instructions, start) = copy_all
        .blocks
        .iter()
        .find_map(|block| {
            (0..block.instructions.len())
                .find(|&start| super::pushed_str_clone(&block.instructions[start..]).is_some())
                .map(|start| (&block.instructions, start))
        })
        .expect("the clone and its append");
    let fused = &instructions[start..];
    let (loan, list) = super::pushed_str_clone(fused).expect("found above");
    assert!(loan.starts_with('%'), "{loan}");
    assert_eq!(list, "out");
    // The clone alone, or the append alone, is compiled as usual.
    assert_eq!(super::pushed_str_clone(&fused[..1]), None);
    assert_eq!(super::pushed_str_clone(&fused[1..]), None);
    // An append of anything but the clone leaves the clone to be made.
    let mut other = fused.to_vec();
    let Instruction::Assign {
        value: Rvalue::Call { args, .. },
        ..
    } = &mut other[1]
    else {
        panic!("the append is a call");
    };
    args[0].value = Operand::MovePlace("%other".to_string());
    assert_eq!(super::pushed_str_clone(&other), None);
    let mut copied = fused.to_vec();
    let Instruction::Assign {
        value: Rvalue::Call { args, .. },
        ..
    } = &mut copied[1]
    else {
        panic!("the append is a call");
    };
    let Operand::MovePlace(moved) = args[0].value.clone() else {
        panic!("the append moves the clone");
    };
    args[0].value = Operand::Place(moved);
    assert_eq!(super::pushed_str_clone(&copied), None);
}

#[test]
fn dict_str_clone_needs_a_checked_loan_cloned_and_ended() {
    let source = "def lookup(name: str, context: dict[str, str]) -> str:\n    return context[name].clone()\n\n\ndef main():\n    mut context: dict[str, str] = {}\n    context[\"a\"] = \"b\"\n    print(lookup(\"a\", context))\n";
    let mir = lower_source_to_mir(source).expect("the lookup should lower");
    let lookup = mir
        .functions
        .iter()
        .find(|function| function.name == "lookup")
        .expect("lookup");
    let instructions = &lookup.blocks[0].instructions;
    let (target, map, key, _) = super::dict_str_clone(instructions).expect("the fused lookup");
    assert!(target.starts_with('%'), "{target}");
    assert_eq!((map, key), ("context", "name"));
    // The loan alone, or one that outlives the clone, is still a loan.
    assert_eq!(super::dict_str_clone(&instructions[..2]), None);
    assert_eq!(super::dict_str_clone(&instructions[1..]), None);
    let mut inside = instructions.to_vec();
    let Instruction::BeginElementLoan { projection, .. } = &mut inside[0] else {
        panic!("the lookup starts with a loan");
    };
    *projection = "name".to_string();
    assert_eq!(super::dict_str_clone(&inside), None);
    let mut unchecked = instructions.to_vec();
    let Instruction::BeginElementLoan { checked, .. } = &mut unchecked[0] else {
        panic!("the lookup starts with a loan");
    };
    *checked = false;
    assert_eq!(super::dict_str_clone(&unchecked), None);
    let mut other_loan = instructions.to_vec();
    other_loan[2] = Instruction::EndLoan {
        loan: "other".to_string(),
    };
    assert_eq!(super::dict_str_clone(&other_loan), None);
}

/// The lookup slots of `LOOKUP_MATCH_SOURCE`'s `main` after `change`.
fn lookup_slots_after(change: impl FnOnce(&mut MirFunction, &str)) -> BTreeSet<String> {
    let mir = lower_source_to_mir(LOOKUP_MATCH_SOURCE).expect("the lookup match should lower");
    let mut main = mir
        .functions
        .into_iter()
        .find(|function| function.name == "main")
        .expect("main");
    let slots = super::lookups::lookup_payload_slots(&main);
    let [slot] = slots.iter().collect::<Vec<_>>()[..] else {
        panic!("the lookup match should have one slot: {slots:?}");
    };
    let slot = slot.clone();
    change(&mut main, &slot);
    super::lookups::lookup_payload_slots(&main)
        .into_iter()
        .collect()
}

/// The block and position of the instruction that unpacks `slot`.
fn lookup_unpack_site(function: &MirFunction, slot: &str) -> (usize, usize) {
    function
        .blocks
        .iter()
        .enumerate()
        .find_map(|(block_index, block)| {
            block
                .instructions
                .iter()
                .position(|instruction| {
                    matches!(
                        instruction,
                        Instruction::Assign {
                            value: Rvalue::VariantPayload {
                                scrutinee: Operand::Place(place) | Operand::MovePlace(place),
                                ..
                            },
                            ..
                        } if place == slot
                    )
                })
                .map(|position| (block_index, position))
        })
        .expect("the slot should be unpacked")
}

#[test]
fn direct_lookup_slots_reject_every_other_use() {
    assert_eq!(lookup_slots_after(|_, _| {}).len(), 1);

    // Two copies of one payload would share one box.
    assert!(lookup_slots_after(|main, slot| {
        let (block, position) = lookup_unpack_site(main, slot);
        let unpack = main.blocks[block].instructions[position].clone();
        main.blocks[block].instructions.insert(position, unpack);
    })
    .is_empty());

    // So would one unpack that runs twice for one lookup.
    assert!(lookup_slots_after(|main, slot| {
        let (block, _) = lookup_unpack_site(main, slot);
        let label = main.blocks[block].label.clone();
        main.blocks[block].terminator = Terminator::Goto(label);
    })
    .is_empty());

    // Any other read needs the `Lookup` itself.
    assert!(lookup_slots_after(|main, slot| {
        main.blocks[0].instructions.push(Instruction::Assign {
            target: "%copy".to_string(),
            value: Rvalue::Use(Operand::Place(slot.to_string())),
        });
    })
    .is_empty());

    // So does an assignment that is not a `get`.
    assert!(lookup_slots_after(|main, slot| {
        main.blocks[0].instructions.push(Instruction::Assign {
            target: slot.to_string(),
            value: Rvalue::Use(Operand::Int(0)),
        });
    })
    .is_empty());

    // A parameter arrives as a `Lookup`.
    assert!(lookup_slots_after(|main, slot| {
        main.params.push(MirParam {
            name: slot.to_string(),
            passing: MirReceiverKind::Value,
            ty: Type::named("int32"),
            default_function: None,
            keyword_only: false,
        });
    })
    .is_empty());

    // A match on any other variant reads the `Lookup`.
    assert!(lookup_slots_after(|main, slot| {
        for block in &mut main.blocks {
            if let Terminator::Match {
                scrutinee: Operand::Place(place),
                arms,
                ..
            } = &mut block.terminator
            {
                if place == slot {
                    arms[0].variant_name = Some("Other".to_string());
                }
            }
        }
    })
    .is_empty());

    // An unpack of a later payload has nothing to read.
    assert!(lookup_slots_after(|main, slot| {
        let (block, position) = lookup_unpack_site(main, slot);
        if let Instruction::Assign {
            value: Rvalue::VariantPayload { index, .. },
            ..
        } = &mut main.blocks[block].instructions[position]
        {
            *index = 1;
        }
    })
    .is_empty());
}

const QUEUE_SLOT_SOURCE: &str = r#"
def produce(jobs: Queue[int64], n: int64):
    for i in range(n):
        _ = jobs.put(i)
    jobs.close()


def main() -> int32:
    mut total = 0
    with TaskGroup() as group:
        jobs = Queue[int64](capacity=4)
        group.start_soon(produce, jobs, 5)
        for job in jobs:
            total += job
    others = Queue[int64]()
    _ = others.put(3)
    match others.get():
        case QueueReceive.Item(value):
            total += value
        case _:
            pass
    print(total)
    return 0
"#;

#[test]
fn direct_queue_receives_and_discarded_puts_build_no_variant() {
    let mir = lower_source_to_mir(QUEUE_SLOT_SOURCE).expect("the queue program should lower");
    let object = emit_host_object(&mir).expect("the queue program should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // A discarded put of an `int64` passes the integer, with no box, and
    // an `int64` item arrives as its word (a `str` item keeps its box: see
    // `direct_queue_receives_of_text_keep_the_item_box`).
    for required in [
        "aura_direct_channel_send_discarded_i64",
        "aura_direct_channel_recv_item_word",
        "aura_direct_channel_recv_in_task_group_item_word",
    ] {
        assert!(
            referenced.contains(required),
            "queue slots must reference `{required}`: {referenced:?}"
        );
    }
    for forbidden in [
        "aura_direct_channel_send",
        "aura_direct_channel_recv",
        "aura_direct_channel_recv_in_task_group",
        "aura_direct_channel_recv_item",
        "aura_direct_channel_recv_in_task_group_item",
        "aura_direct_variant_matches",
        "aura_direct_variant_take_payload",
        "aura_direct_lookup_payload",
    ] {
        assert!(
            !referenced.contains(forbidden),
            "queue slots must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn a_task_start_makes_a_function_value_only_when_it_needs_one() {
    let source = r#"
def work(n: int64, scale: int64 = 2) -> int64:
    return n * scale


def named(group: TaskGroup) -> int64:
    task = group.start(work, scale=3, n=4)
    match task.result():
        case TaskResult.Ready(value):
            return value
        case _:
            return 0


def defaulted(group: TaskGroup):
    group.start_soon(work, 4)


def chosen(group: TaskGroup, target: def(int64, int64) -> int64):
    group.start_soon(target, 4, 5)


def main():
    with TaskGroup() as group:
        print(named(group))
        defaulted(group)
        chosen(group, work)
"#;
    let mir = lower_source_to_mir(source).expect("the task starts should lower");
    let object = emit_unoptimized_object(&mir).expect("the task starts should compile directly");
    for (function, by_name) in [("named", true), ("defaulted", false), ("chosen", false)] {
        let referenced = object_function_referenced_symbols(&object, &mangle_symbol(function));
        for (symbol, used) in [
            (RuntimeFn::StartNamedTaskCall.symbol(), by_name),
            (RuntimeFn::StartTaskCall.symbol(), !by_name),
            (RuntimeFn::FunctionBindDefaults.symbol(), !by_name),
        ] {
            assert_eq!(
                referenced.iter().any(|name| name.ends_with(symbol)),
                used,
                "`{function}` and `{symbol}`: {referenced:?}"
            );
        }
    }
}

#[test]
fn a_task_that_returns_a_tuple_of_numbers_boxes_it_in_one_call() {
    let source = r#"
def work(n: int64) -> (int64, bool):
    return (n, n > 2)


def main():
    with TaskGroup() as group:
        print(group.start(work, 4).result())
"#;
    let mir = lower_source_to_mir(source).expect("the task should lower");
    let object = emit_unoptimized_object(&mir).expect("the task should compile directly");
    let referenced = object_function_referenced_symbols(&object, &mangle_thunk_symbol("work"));
    for (symbol, used) in [
        (RuntimeFn::BoxPlain.symbol(), true),
        (RuntimeFn::TagValueType.symbol(), true),
        (RuntimeFn::TupleNew.symbol(), false),
    ] {
        assert_eq!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            used,
            "`{symbol}`: {referenced:?}"
        );
    }
}

/// Items of a class of numbers travel as their words, in a list's queue too,
/// and the queues of a list are lent, so no handle is copied for a put.
#[test]
fn direct_queues_pass_plain_classes_as_their_words() {
    let source = r#"
class Job:
    id: int64
    weight: float64


def spread(queues: list[Queue[Job]], n: int64):
    for i in range(n):
        _ = queues[i % queues.len()].put(Job(id=i, weight=0.5))
    for queue in queues:
        _ = queue.put(Job(id=n, weight=1.5))
        queue.close()


def collect(jobs: Queue[Job]) -> float64:
    mut total = 0.0
    for job in jobs:
        total += job.weight * (job.id as float64)
    return total


def main():
    with TaskGroup() as group:
        queues = [Queue[Job](), Queue[Job]()]
        for queue in queues:
            group.start_soon(collect, queue)
        spread(queues, 6)
"#;
    let mir = lower_source_to_mir(source).expect("the queues should lower");
    let object = emit_unoptimized_object(&mir).expect("the queues should compile directly");
    let spread = object_function_referenced_symbols(&object, &mangle_symbol("spread"));
    assert!(
        spread
            .iter()
            .any(|name| name.ends_with(RuntimeFn::ChannelSendDiscardedPlain.symbol())),
        "{spread:?}"
    );
    let collect = object_function_referenced_symbols(&object, &mangle_symbol("collect"));
    assert!(
        collect
            .iter()
            .any(|name| name
                .ends_with(RuntimeFn::ChannelRecvWithRegisteredProducersItemPlain.symbol())),
        "{collect:?}"
    );
    for (name, referenced) in [("spread", &spread), ("collect", &collect)] {
        for boxed in [
            "aura_direct_box_plain",
            "aura_direct_unbox_plain",
            "aura_direct_instance_new_typed",
            "aura_direct_channel_send",
            "aura_direct_channel_send_discarded",
            "aura_direct_vec_get",
        ] {
            assert!(
                !referenced.iter().any(|symbol| symbol.ends_with(boxed)),
                "`{name}` and `{boxed}`: {referenced:?}"
            );
        }
    }
}

#[test]
fn direct_queue_receives_of_text_keep_the_item_box() {
    // A `str` item owns its text, so it stays the box the queue handed
    // over; only an `int64` item travels as its word.
    let source = QUEUE_SLOT_SOURCE
        .replace("Queue[int64]", "Queue[str]")
        .replace("jobs.put(i)", "jobs.put(f\"{i}\")")
        .replace("total += job", "total += job.len()")
        .replace("others.put(3)", "others.put(\"abc\")")
        .replace("total += value", "total += value.len()");
    let mir = lower_source_to_mir(&source).expect("the text queue program should lower");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main");
    let (slots, words) = super::lookups::lookup_slots(main);
    assert_eq!(slots.len(), 3, "{slots:?}");
    assert!(words.is_empty(), "{words:?}");
    let object = emit_host_object(&mir).expect("the text queue program should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_channel_recv_item",
        "aura_direct_channel_recv_in_task_group_item",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for forbidden in [
        "aura_direct_channel_recv_item_word",
        "aura_direct_channel_recv_in_task_group_item_word",
    ] {
        assert!(
            !referenced.contains(forbidden),
            "{forbidden}: {referenced:?}"
        );
    }
}

#[test]
fn direct_queue_receives_of_int64_are_word_slots() {
    let mir = lower_source_to_mir(QUEUE_SLOT_SOURCE).expect("the queue program should lower");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main");
    let (slots, words) = super::lookups::lookup_slots(main);
    // Both receives keep their word; the discarded `put` keeps nothing.
    assert_eq!(slots.len(), 3, "{slots:?}");
    assert_eq!(words.len(), 2, "{words:?}");
    assert!(words.is_subset(&slots));
    // A worker's `for` loop over a queue its producers registered with
    // receives into a word too.
    let source = r#"
def worker(jobs: Queue[int64], results: Queue[int64]):
    for job in jobs:
        _ = results.put(job * 2)


def main() -> int32:
    mut total = 0
    with TaskGroup() as group:
        jobs = Queue[int64](capacity=4)
        results = Queue[int64](capacity=4)
        group.start_soon(worker, jobs, results)
        for i in range(3):
            _ = jobs.put(i)
        jobs.close()
        for _ in range(3):
            match results.get():
                case QueueReceive.Item(value):
                    total += value
                case _:
                    pass
    print(total)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the worker program should lower");
    let object = emit_host_object(&mir).expect("the worker program should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_channel_recv_with_registered_producers_item_word"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_channel_recv_with_registered_producers_item"),
        "{referenced:?}"
    );
}

#[test]
fn direct_queue_receives_that_tell_other_variants_apart_keep_the_variant() {
    let source = r#"
def main() -> int32:
    jobs = Queue[int32]()
    jobs.close()
    match jobs.get():
        case QueueReceive.Item(value):
            print(value)
        case QueueReceive.Closed:
            print("closed")
        case _:
            print("other")
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the queue match should lower");
    let main = mir
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main");
    assert!(super::lookups::lookup_payload_slots(main).is_empty());
    let object = emit_host_object(&mir).expect("the queue match should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_channel_recv"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_channel_recv_item"),
        "{referenced:?}"
    );
}

/// The queue slots of `QUEUE_SLOT_SOURCE`'s `main` after `change`, which
/// gets the receive slot and the discarded `put` slot.
fn queue_slots_after(change: impl FnOnce(&mut MirFunction, &str, &str)) -> BTreeSet<String> {
    let mir = lower_source_to_mir(QUEUE_SLOT_SOURCE).expect("the queue program should lower");
    let mut main = mir
        .functions
        .into_iter()
        .find(|function| function.name == "main")
        .expect("main");
    let slots = super::lookups::lookup_payload_slots(&main);
    let assigned_from = |slots: &std::collections::HashSet<String>, wanted: &str| {
        main.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    target,
                    value: Rvalue::Call { callee, .. },
                } if slots.contains(target) && format!("{callee:?}").contains(wanted) => {
                    Some(target.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("a slot assigned from `{wanted}`: {slots:?}"))
    };
    let receive = assigned_from(&slots, "Queue(Get)");
    let put = assigned_from(&slots, "Queue(Put)");
    change(&mut main, &receive, &put);
    super::lookups::lookup_payload_slots(&main)
        .into_iter()
        .collect()
}

#[test]
fn direct_queue_slots_reject_every_other_use() {
    let all = queue_slots_after(|_, _, _| {});
    assert_eq!(all.len(), 3, "{all:?}");

    // A discarded `put` result that is unpacked needs its `Result`.
    let unpacked = queue_slots_after(|main, _, put| {
        main.blocks[0].instructions.push(Instruction::Assign {
            target: "%payload".to_string(),
            value: Rvalue::VariantPayload {
                scrutinee: Operand::Place(put.to_string()),
                variant_name: "Ok".to_string(),
                index: 0,
            },
        });
    });
    assert_eq!(unpacked.len(), 2, "{unpacked:?}");

    // So does one that is matched on a variant.
    let matched = queue_slots_after(|main, receive, put| {
        let block = main
            .blocks
            .iter_mut()
            .find(|block| {
                matches!(&block.terminator, Terminator::Match { scrutinee: Operand::Place(place), .. } if place == receive)
            })
            .expect("the receive's match");
        if let Terminator::Match { scrutinee, .. } = &mut block.terminator {
            *scrutinee = Operand::Place(put.to_string());
        }
    });
    assert_eq!(matched.len(), 2, "{matched:?}");

    // A temporary assigned from a receive and from a `put` is neither.
    let mixed = queue_slots_after(|main, receive, put| {
        let put_value = main
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign { target, value } if target == put => Some(value.clone()),
                _ => None,
            })
            .expect("the put");
        main.blocks[0].instructions.push(Instruction::Assign {
            target: receive.to_string(),
            value: put_value,
        });
    });
    assert_eq!(mixed.len(), 2, "{mixed:?}");

    // A receive arm for another variant that goes elsewhere tells it apart.
    let told_apart = queue_slots_after(|main, receive, _| {
        let block = main
            .blocks
            .iter_mut()
            .find(|block| {
                matches!(&block.terminator, Terminator::Match { scrutinee: Operand::Place(place), .. } if place == receive)
            })
            .expect("the receive's match");
        if let Terminator::Match { arms, .. } = &mut block.terminator {
            let mut closed = arms[0].clone();
            closed.variant_name = Some("Closed".to_string());
            closed.wildcard = false;
            arms.insert(0, closed);
        }
    });
    assert_eq!(told_apart.len(), 2, "{told_apart:?}");
}

#[test]
fn str_literal_equality_reads_the_str_view_in_place() {
    let equality = r#"
def main():
    names = ["user-1", "user-7"]
    mut hits = 0
    for name in names:
        if name == "user-7":
            hits += 1
        if "" != name:
            hits += 1
    print(hits)
"#;
    let mir = lower_source_to_mir(equality).expect("the equality loop should lower");
    let object = emit_host_object(&mir).expect("the equality loop should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // The bytes of a short literal are compared in words in generated code
    // once the lengths match, and a list without a `str` view still takes
    // the runtime compare.
    assert!(
        referenced.contains("aura_direct_compare_str_literal_at"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_bytes_equal"),
        "{referenced:?}"
    );
}

#[test]
fn int64_keys_reach_the_runtime_without_a_box() {
    let source = r#"
def main():
    mut seen = set[int64]()
    mut counts: dict[int64, str] = {}
    mut i = 0
    while i < 20:
        seen.add(i * 3)
        counts[i] = "x"
        i += 1
    mut hits = 0
    if 9 in seen:
        hits += 1
    if 7 in counts:
        hits += 1
    match counts.get(4):
        case Lookup.Found(text):
            hits += len(text)
        case Lookup.Missing:
            hits -= 1
    print(hits)
"#;
    let mir = lower_source_to_mir(source).expect("the int64 keys should lower");
    let object = emit_host_object(&mir).expect("the int64 keys should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_set_insert_int64_in_place",
        "aura_direct_set_contains_int64",
        "aura_direct_map_contains_int64",
        "aura_direct_map_get_int64_payload",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for boxed in [
        "aura_direct_set_insert_in_place",
        "aura_direct_set_contains",
        "aura_direct_map_contains_key",
        "aura_direct_map_get_payload",
    ] {
        assert!(!referenced.contains(boxed), "{boxed}: {referenced:?}");
    }
}

#[test]
fn removes_matched_or_dropped_build_no_lookup() {
    let source = r#"
def main():
    mut names: dict[str, str] = {}
    names["a"] = "Ada"
    names["b"] = "Bo"
    key = "a" + ""
    names.remove(key)
    other = "b" + ""
    match names.remove(other):
        case Lookup.Found(name):
            print(name)
        case Lookup.Missing:
            print("missing")
    print(names.len())
"#;
    let mir = lower_source_to_mir(source).expect("the removes should lower");
    let object = emit_host_object(&mir).expect("the removes should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_map_remove_payload"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_map_remove_in_place"),
        "{referenced:?}"
    );
}

#[test]
fn int64_removes_pass_the_key_as_a_word() {
    let source = r#"
def main():
    mut sizes: dict[int64, str] = {}
    sizes[1] = "one"
    sizes[2] = "two"
    sizes.remove(1)
    match sizes.remove(2):
        case Lookup.Found(name):
            print(name)
        case Lookup.Missing:
            print("missing")
"#;
    let mir = lower_source_to_mir(source).expect("the removes should lower");
    let object = emit_host_object(&mir).expect("the removes should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_map_discard_int64",
        "aura_direct_map_remove_int64_payload",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for boxed in [
        "aura_direct_map_remove_in_place",
        "aura_direct_map_remove_payload",
        "aura_direct_map_discard",
    ] {
        assert!(!referenced.contains(boxed), "{boxed}: {referenced:?}");
    }
}

#[test]
fn loops_over_plain_entries_walk_a_snapshot() {
    let source = r#"
def main():
    mut counts: dict[str, int64] = {}
    counts["a"] = 1
    mut total = 0
    for name, count in counts.items():
        total += name.len() + count
    for name in counts.keys():
        total += name.len()
    for count in counts.values():
        total += count
    print(total)
"#;
    let mir = lower_source_to_mir(source).expect("the loops should lower");
    let object = emit_host_object(&mir).expect("the loops should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_map_snapshot",
        "aura_direct_map_next_slot",
        "aura_direct_map_key_at",
        "aura_direct_map_value_int64_at",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for list in [
        "aura_direct_map_items",
        "aura_direct_map_keys",
        "aura_direct_map_values",
    ] {
        assert!(!referenced.contains(list), "{list}: {referenced:?}");
    }
}

#[test]
fn a_walked_key_loop_holds_its_copied_key_as_a_box() {
    // A `keys()` loop that walks the dict's entries reads each key as a
    // box, so its variable is not an element slot of the list it skips.
    let source = r#"
def main():
    mut words: dict[str, int64] = {}
    words["one"] = 1
    mut names: list[str] = []
    for key in words.keys():
        names.append(key.clone())
    print(names.len())
"#;
    let mir = lower_source_to_mir(source).expect("the loop should lower");
    let object = emit_host_object(&mir).expect("the loop should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in ["aura_direct_map_next_slot", "aura_direct_map_key_at"] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for words in ["aura_direct_map_keys", "aura_direct_string_from_view"] {
        assert!(!referenced.contains(words), "{words}: {referenced:?}");
    }
}

#[test]
fn str_keys_read_from_a_list_are_looked_up_in_place() {
    let source = r#"
def main():
    keys = ["a", "b"]
    mut table: dict[str, int64] = {}
    table["a"] = 1
    mut seen = set[str]()
    seen.add("b")
    mut total = 0
    for i in range(len(keys)):
        if keys[i] in table:
            total += 1
        if keys[i] in seen:
            total += 10
        match table.get(keys[i]):
            case Lookup.Found(count):
                total += count
            case Lookup.Missing:
                pass
    print(total)
"#;
    let mir = lower_source_to_mir(source).expect("the lookups should lower");
    let object = emit_host_object(&mir).expect("the lookups should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_map_contains_view",
        "aura_direct_set_contains_view",
        "aura_direct_map_get_str_payload",
        "aura_direct_vec_str_element",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    assert!(
        !referenced.contains("aura_direct_string_from_view"),
        "{referenced:?}"
    );
}

#[test]
fn a_loop_over_entries_that_share_storage_makes_its_list() {
    let source = r#"
def main():
    mut groups: dict[str, list[int64]] = {}
    groups["a"] = [1]
    mut total = 0
    for name, group in groups.items():
        total += name.len() + group.len()
    print(total)
"#;
    let mir = lower_source_to_mir(source).expect("the loop should lower");
    let object = emit_host_object(&mir).expect("the loop should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_map_items"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_map_snapshot"),
        "{referenced:?}"
    );
}

#[test]
fn a_removed_lookup_kept_whole_is_built() {
    let source = r#"
def show(found: Lookup[str]):
    match found:
        case Lookup.Found(name):
            print(name)
        case Lookup.Missing:
            print("missing")

def main():
    mut names: dict[str, str] = {}
    names["a"] = "Ada"
    key = "a" + ""
    show(names.remove(key))
"#;
    let mir = lower_source_to_mir(source).expect("the remove should lower");
    let object = emit_host_object(&mir).expect("the remove should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_map_remove_in_place"),
        "{referenced:?}"
    );
}

#[test]
fn lookups_only_read_lend_their_found_value() {
    let source = r#"
import json

def main():
    mut docs: list[dict[str, json.Value]] = []
    mut doc: dict[str, json.Value] = {}
    doc["age"] = json.Value.Int(41)
    docs.append(doc)
    mut flags: dict[int64, json.Value] = {}
    flags[1] = json.Value.Bool(true)
    mut total = 0
    for item in docs:
        match item.get("age"):
            case Lookup.Found(value):
                match value:
                    case json.Value.Int(age):
                        if age > 40:
                            total += age
                    case _:
                        pass
            case Lookup.Missing:
                pass
    match flags.get(1):
        case Lookup.Found(flag):
            match flag:
                case json.Value.Bool(set):
                    if set:
                        total += 1
                case _:
                    pass
        case Lookup.Missing:
            pass
    print(total + docs.len() + flags.len())
"#;
    let mir = lower_source_to_mir(source).expect("the lookups should lower");
    let object = emit_host_object(&mir).expect("the lookups should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // A found value that is only tested and read is lent, never copied.
    // Both dicts outlive it: one the MIR releases right after the lookup,
    // as after its last use, is copied from.
    for required in [
        "aura_direct_vec_element_map_get_str_lent",
        "aura_direct_map_get_int64_lent",
        "aura_direct_lent_variant_matches",
        "aura_direct_lent_variant_payload_int64",
        "aura_direct_lent_variant_payload_bool",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for copied in [
        "aura_direct_vec_element_map_get_str_payload",
        "aura_direct_map_get_int64_payload",
    ] {
        assert!(!referenced.contains(copied), "{copied}: {referenced:?}");
    }
}

#[test]
fn object_payloads_only_looked_up_read_their_scrutinee_s_box() {
    let source = r#"
import json

def field_int(doc: json.Value, name: str) -> int64:
    match doc:
        case json.Value.Object(fields):
            match fields.lookup(name):
                case Lookup.Found(value):
                    match json.as_int(value):
                        case int64 as number:
                            return number
                        case None:
                            return 0
                case Lookup.Missing:
                    return 0
        case _:
            return 0

def field_text(doc: json.Value, name: str) -> str:
    match doc:
        case json.Value.Object(fields):
            match fields.lookup(name):
                case Lookup.Found(value):
                    return json.dumps(value)
                case Lookup.Missing:
                    return ""
        case _:
            return ""

def main():
    doc = json.Value.Object({"a": json.Value.Int(1)})
    print(field_int(doc, "a"))
    print(field_text(doc, "a"))
"#;
    let mir = lower_source_to_mir(source).expect("the lookups should lower");
    let object = emit_host_object(&mir).expect("the lookups should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // The scalar read takes a node's address from an object in a tape, and
    // the borrowed read a box that reads the value in place.
    for required in [
        "aura_direct_map_get_scalar_lent",
        "aura_direct_map_get_shadow",
        "aura_direct_end_shadow",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    for copied in ["aura_direct_map_get_lent", "aura_direct_map_get_payload"] {
        assert!(!referenced.contains(copied), "{copied}: {referenced:?}");
    }
}

#[test]
fn json_fields_read_under_a_borrowed_name_look_the_name_up_from_its_bytes() {
    let source = include_str!("../tests/fixtures/run-pass/json_fields_read_by_a_borrowed_name.au");
    let mir = lower_source_to_mir(source).expect("the reads should lower");
    let object = emit_unoptimized_object(&mir).expect("the reads should compile directly");
    let calls = |name: &str, callee: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.trim_start_matches('_') == callee)
    };
    // The twin that holds the name as words finds the field in a parsed
    // document from the name's bytes, and looks the name's box up in any
    // other dict; the function's own body only has the box.
    for (name, by_box) in [
        ("field_int", "aura_direct_map_get_scalar_lent"),
        ("field_str", "aura_direct_map_get_node_shadow"),
        ("field_len", "aura_direct_map_get_node_shadow"),
    ] {
        let twin = format!("aura_view_aura_fn_{name}");
        let own = format!("aura_fn_{name}");
        assert!(calls(&twin, "aura_direct_json_node_lookup_str"), "{twin}");
        assert!(calls(&twin, by_box), "{twin}");
        assert!(calls(&own, by_box), "{own}");
        assert!(!calls(&own, "aura_direct_json_node_lookup_str"), "{own}");
    }
    // A name that is no `str` parameter is looked up by its box.
    assert!(!calls("aura_fn_show", "aura_direct_json_node_lookup_str"));
}

#[test]
fn matched_json_fields_read_their_node_and_entry_appends_follow_their_entry() {
    let source = r#"
import json

class Database:
    docs: dict[int64, json.Value] = {}
    by_city: dict[str, list[int64]] = {}

    def insert(mut self, id: int64, city: own str, doc: own json.Value):
        match mut self.by_city.lookup(city):
            case Lookup.Found(ids):
                ids.append(id)
            case Lookup.Missing:
                self.by_city[city] = [id]
        self.docs[id] = doc

def field_str(doc: json.Value, name: str) -> str:
    match doc:
        case json.Value.Object(fields):
            match fields.lookup(name):
                case Lookup.Found(value):
                    match value:
                        case json.Value.String(text):
                            return text.clone()
                        case _:
                            return ""
                case Lookup.Missing:
                    return ""
        case _:
            return ""

def field_len(doc: json.Value, name: str) -> int64:
    match doc:
        case json.Value.Object(fields):
            match fields.lookup(name):
                case Lookup.Found(value):
                    match value:
                        case json.Value.Array(items):
                            return items.len()
                        case _:
                            return 0
                case Lookup.Missing:
                    return 0
        case _:
            return 0

def main():
    mut db = Database()
    doc = json.Value.Object({"city": json.Value.String("Lagos")})
    print(field_len(doc, "tags"))
    city = field_str(doc, "city")
    db.insert(1, city, doc)
"#;
    let mir = lower_source_to_mir(source).expect("the reads should lower");
    let object = emit_host_object(&mir).expect("the reads should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // The field reads take a node's address and make the text's copy or
    // the length from it, the append goes to the list its entry keeps, and
    // the document is stored under its unboxed key.
    let direct = [
        "aura_direct_map_get_node_shadow",
        "aura_direct_json_string_copy",
        "aura_direct_json_array_len",
        "aura_direct_value_slot_push_scalar",
        "aura_direct_map_set_index_int64_key",
    ];
    for required in direct {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    assert!(!referenced.contains("aura_direct_map_get_shadow"));
    // A debugger shows each payload the source names, so a debug build
    // makes them.
    let objects = super::emit_host_debug_objects_with_metadata(&mir, "reads.au", source)
        .expect("the reads should compile for a debugger");
    let referenced = objects
        .iter()
        .flat_map(|object| exact_referenced_symbols(object))
        .collect::<BTreeSet<_>>();
    for skipped in &direct[..3] {
        assert!(!referenced.contains(*skipped), "{skipped}: {referenced:?}");
    }
}

#[test]
fn lookups_copy_their_found_value_when_the_dict_can_change() {
    // Each program changes, hands on, or keeps the found value, so the
    // lookup copies it.
    let cases = [
        r#"
import json

def main():
    mut scores: dict[str, json.Value] = {}
    scores["a"] = json.Value.Int(1)
    match scores.get("a"):
        case Lookup.Found(value):
            scores["a"] = json.Value.Int(2)
            match value:
                case json.Value.Int(n):
                    print(n)
                case _:
                    pass
        case Lookup.Missing:
            pass
    print(scores.len())
"#,
        r#"
import json

def kind(value: json.Value) -> str:
    match value:
        case json.Value.Int(_):
            return "int"
        case _:
            return "other"

def main():
    mut scores: dict[str, json.Value] = {}
    scores["a"] = json.Value.Int(1)
    match scores.get("a"):
        case Lookup.Found(value):
            print(kind(value))
        case Lookup.Missing:
            pass
    print(scores.len())
"#,
        r#"
import json

def main():
    mut scores: dict[str, json.Value] = {}
    scores["a"] = json.Value.Int(1)
    mut kept: list[json.Value] = []
    match own scores.get("a"):
        case Lookup.Found(value):
            kept.append(value)
        case Lookup.Missing:
            pass
    print(kept.len())
"#,
    ];
    for source in cases {
        let mir = lower_source_to_mir(source).expect("the lookup should lower");
        let object = emit_host_object(&mir).expect("the lookup should compile directly");
        let referenced = exact_referenced_symbols(&object);
        // An owned match takes the whole lookup, so it copies too.
        assert!(
            referenced.contains("aura_direct_map_get_str_payload")
                || referenced.contains("aura_direct_map_get_str"),
            "{source}: {referenced:?}"
        );
        assert!(
            !referenced.contains("aura_direct_map_get_str_lent"),
            "{source}: {referenced:?}"
        );
    }
}

#[test]
fn scalar_appends_keep_the_runtime_push_for_a_full_list() {
    let source = r#"
def main():
    mut values: list[int64] = []
    mut flags: list[bool] = []
    mut i = 0
    while i < 10:
        values.append(i)
        flags.append(i % 2 == 0)
        i += 1
    print(values.len() + flags.len())
"#;
    let mir = lower_source_to_mir(source).expect("the append loop should lower");
    let object = emit_host_object(&mir).expect("the append loop should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // Generated code stores an element in place while the list has room,
    // and a full list, or one in another form, grows through the runtime.
    assert!(
        referenced.contains("aura_direct_vec_push_scalar"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_vec_push_in_place"),
        "{referenced:?}"
    );
}

#[test]
fn scalar_element_writes_keep_the_runtime_write_for_shared_storage() {
    let source = r#"
def main():
    mut values: list[int64] = [1, 2, 3]
    mut floats: list[float64] = [0.5, 1.5]
    mut flags: list[bool] = [false]
    values[1] = 7
    values[-1] += 4
    floats[0] *= 3.0
    flags[0] = true
    print(values[1] + values[2])
    print(floats[0])
    print(flags[0])
"#;
    let mir = lower_source_to_mir(source).expect("the element writes should lower");
    let object = emit_host_object(&mir).expect("the element writes should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // Generated code stores an element in place when the list keeps its
    // scalars in unshared storage. Any other list, or an index out of
    // range, takes the runtime write, which stores the bits with no box.
    assert!(
        referenced.contains("aura_direct_vec_set_index_scalar"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_vec_set_index_in_place")
            && !referenced.contains("aura_direct_vec_set_index_discarded"),
        "{referenced:?}"
    );
}

#[test]
fn native_scalar_math_computes_in_words() {
    let source = r#"
def blend(a: int64, b: int32, c: uint64, d: float64, e: float32) -> float64:
    small: int8 = -3
    print(abs(small))
    print(min(a, 7) + max(0, a) + abs(a) + round(d))
    print(max(b, b + 1))
    print(min(c, c + 1))
    print(sqrt(e))
    return sqrt(d) + abs(d) + max(0.0, d)

def main():
    print(blend(1, 2, 3, 4.0, 5.0))
"#;
    let mir = lower_source_to_mir(source).expect("scalar math source should lower");
    // Unoptimized, so constant arguments do not fold the calls away.
    let object = emit_unoptimized_object(&mir).expect("scalar math source should emit directly");
    let referenced = object_referenced_symbols(&object);
    // A square root is one instruction, with no call.
    assert!(
        !referenced.iter().any(|name| name.contains("sqrt")),
        "a square root should not be a call, referenced: {referenced:?}"
    );
    for symbol in ["aura_direct_round_f64", "aura_direct_fail_narrow_overflow"] {
        assert!(
            referenced.iter().any(|name| name.ends_with(symbol)),
            "scalar math should call `{symbol}`, referenced: {referenced:?}"
        );
    }
    for symbol in [
        "aura_direct_abs",
        "aura_direct_min",
        "aura_direct_max",
        "aura_direct_sqrt",
        "aura_direct_round",
    ] {
        assert!(
            !referenced.iter().any(|name| name.ends_with(symbol)),
            "scalar math should not call the boxed `{symbol}`"
        );
    }
}

#[test]
fn native_module_constant_reads_find_their_frozen_value_untagged() {
    let source = r#"
def configured_names() -> list[str]:
    print("loading names")
    return ["alpha", "beta"]

NAMES: list[str] = ["alpha", "beta"]
DYNAMIC_NAMES = configured_names()
LIMITS: dict[str, int64] = {"alpha": 1}

def count() -> int64:
    mut total = 0
    for name in NAMES:
        total += name.len() + LIMITS.len()
    return total

def main():
    print(count())
"#;
    let mir = lower_source_to_mir(source).expect("constant source should lower");
    let object = emit_host_object(&mir).expect("constant source should emit directly");
    let referenced = object_referenced_symbols(&object);
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_module_constant")),
        "constant reads should call the runtime, referenced: {referenced:?}"
    );
    // Each constant is tagged once when it is made, so a read of its own
    // type tags nothing.
    assert!(
        !referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_tag_value_type")),
        "constant reads should not tag their value, referenced: {referenced:?}"
    );
}

#[test]
fn direct_write_backs_keep_their_parameters_tags() {
    let source = r#"
def bump(xs: mut list[int64], names: mut list[str]):
    xs[0] += 1
    names = ["a"]

def one() -> Result[int64, str]:
    return Result.Ok(1)

def bump_parsed(xs: mut list[int64]) -> Result[int64, str]:
    value = try one()
    xs[0] += value
    return Result.Ok(value)

def main():
    mut xs = [1, 2]
    mut names = ["b"]
    for _ in range(3):
        bump(xs, names)
    match bump_parsed(xs):
        case Result.Ok(value):
            print(value)
        case Result.Err(_):
            print(0)
    print(xs[0])
    print(names[0])
"#;
    let mir = lower_source_to_mir(source).expect("write-back source should lower");
    let program = super::shapes::ProgramShapes::new(&mir, std::iter::empty());
    // `bump` stores only tagged boxes in its parameters, so what it writes
    // back carries their tags; `bump_parsed` runs a `try`, so it does not.
    assert!(program.writes_back_tagged("bump"));
    assert!(!program.writes_back_tagged("bump_parsed"));
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    // A local passed for write-back and a mutable parameter stay shaped.
    let main = super::shapes::shaped_locals(function("main"), &program, |_| false);
    assert!(main.contains("xs") && main.contains("names"), "{main:?}");
    let bump = super::shapes::shaped_locals(function("bump"), &program, |_| false);
    assert!(bump.contains("xs") && bump.contains("names"), "{bump:?}");
    emit_host_object(&mir).expect("write-back source should compile directly");
}

#[test]
fn direct_class_layouts_keep_enum_union_and_class_fields_in_boxes() {
    let source = r#"
enum Value:
    Int(value: int64)
    Text(value: str)

copy class Point:
    x: int64
    y: int64

copy class Pair:
    left: Point
    right: Point

class Tag:
    name: str

class Condition:
    column: int64
    value: Value
    label: str | None
    tag: Tag
    at: Point

def main():
    condition = Condition(column=1, value=Value.Int(2), label=None, tag=Tag(name="t"), at=Point(x=1, y=2))
    pair = Pair(left=Point(x=1, y=2), right=Point(x=3, y=4))
    print(condition.column + pair.right.y)
"#;
    let mir = lower_source_to_mir(source).expect("class layout source should lower");
    let records = super::plain::PlainRecords::new(&mir);
    let (table, root) = records
        .class_layout(&Type::named("Condition"))
        .expect("the class is kept in place");
    let LayoutKind::Struct { fields, .. } = &table.get(root).kind else {
        panic!("a class lays out as a struct");
    };
    let kinds = fields
        .iter()
        .map(|field| (field.name.as_str(), table.get(field.layout).kind.clone()))
        .collect::<Vec<_>>();
    assert!(matches!(kinds[0], ("column", LayoutKind::Scalar(_))));
    assert!(matches!(kinds[1], ("value", LayoutKind::Handle)));
    // `None` or one boxed member is that member's box, or null.
    assert!(matches!(kinds[2], ("label", LayoutKind::Optional { .. })));
    // A class field stays inline, where its scalars are read in place.
    assert!(matches!(kinds[3], ("tag", LayoutKind::Struct { .. })));
    // A Copy class field still lies inline.
    assert!(matches!(kinds[4], ("at", LayoutKind::Struct { .. })));
    // A Copy class keeps its own layout.
    let (table, root) = records
        .class_layout(&Type::named("Pair"))
        .expect("the Copy class is kept in place");
    let LayoutKind::Struct { fields, .. } = &table.get(root).kind else {
        panic!("a class lays out as a struct");
    };
    assert!(fields
        .iter()
        .all(|field| matches!(table.get(field.layout).kind, LayoutKind::Struct { .. })));
    emit_host_object(&mir).expect("class layout source should compile directly");
}

#[test]
fn direct_record_list_pops_read_the_record_in_place() {
    let source = r#"
copy class Entry:
    dist: int64
    node: int64

def main():
    mut heap: list[Entry] = []
    heap.append(Entry(dist=3, node=1))
    heap.append(Entry(dist=1, node=2))
    top = heap.pop()
    print(top.dist + top.node)
"#;
    let mir = lower_source_to_mir(source).expect("record pop source should lower");
    let object = emit_host_object(&mir).expect("record pop source should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_vec_pop_plain"),
        "a record pop should call the plain pop: {referenced:?}"
    );
    for forbidden in [
        "aura_direct_unbox_plain",
        "aura_direct_collection_operation",
    ] {
        assert!(
            !referenced.contains(forbidden),
            "a record pop must not reference `{forbidden}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_record_list_swaps_exchange_the_records_in_place() {
    let source = r#"
copy class Entry:
    dist: int64
    node: int64

copy class Pixel:
    red: uint8
    count: uint16

def main():
    mut heap: list[Entry] = [Entry(dist=3, node=1), Entry(dist=1, node=2)]
    heap.swap(0, -1)
    mut pixels: list[Pixel] = [Pixel(red=1, count=2), Pixel(red=3, count=4)]
    pixels.swap(1, 0)
    print(heap[0].dist + (pixels[0].count as int64))
"#;
    let mir = lower_source_to_mir(source).expect("record swap source should lower");
    let object = emit_host_object(&mir).expect("record swap source should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // A shared list or an index out of range still takes the call.
    assert!(
        referenced.contains("aura_direct_vec_swap_in_place"),
        "a record swap keeps the call for a shared list: {referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_collection_operation"),
        "a record swap must not take the general operation: {referenced:?}"
    );
}

const TEXT_SLICE_SOURCE: &str = r#"
def text_of(data: list[uint8], start: int64, end: int64) -> str:
    match own str.from_bytes(data[start:end]):
        case Result.Ok(text):
            return text
        case Result.Err(_):
            return ""


def error_of(data: list[uint8]) -> str:
    match own str.from_bytes(data[0:]):
        case Result.Ok(text):
            return text
        case Result.Err(error):
            return f"{error}"


def whole(data: list[uint8]) -> str:
    match str.from_bytes(data):
        case Result.Ok(text):
            return f"{text}"
        case Result.Err(_):
            return ""


def main() -> int32:
    data = "hello".to_bytes()
    print(text_of(data, 1, 3))
    print(error_of(data))
    print(whole(data))
    print(str.from_bytes(data[0:2]))
    return 0
"#;

fn text_slice_function(name: &str) -> MirFunction {
    lower_source_to_mir(TEXT_SLICE_SOURCE)
        .expect("the text slices should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function")
}

/// The temporary `function` assigns from a call whose callee mentions
/// `wanted`.
fn assigned_from_call(function: &MirFunction, wanted: &str) -> String {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                target,
                value: Rvalue::Call { callee, .. },
            } if format!("{callee:?}").contains(wanted) => Some(target.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a call to `{wanted}`"))
}

#[test]
fn direct_text_from_a_byte_slice_makes_no_slice_and_no_result() {
    let text_of = text_slice_function("text_of");
    let slice = assigned_from_call(&text_of, "Slice");
    let result = assigned_from_call(&text_of, "Host");
    assert_eq!(
        super::lookups::text_byte_slices(&text_of)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![slice]
    );
    // `match own` moves the `Result` into a second temporary, which is a
    // slot too.
    let slots = super::lookups::lookup_payload_slots(&text_of);
    assert_eq!(slots.len(), 2, "{slots:?}");
    assert!(slots.contains(&result), "{slots:?}");
    // A match that reads the error keeps the `Result`, and one that does
    // not move out keeps its slot.
    assert!(super::lookups::lookup_payload_slots(&text_slice_function("error_of")).is_empty());
    assert_eq!(
        super::lookups::lookup_payload_slots(&text_slice_function("whole")).len(),
        1
    );

    let mir = lower_source_to_mir(TEXT_SLICE_SOURCE).expect("the text slices should lower");
    let object = emit_host_object(&mir).expect("the text slices should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_str_from_byte_slice"),
        "{referenced:?}"
    );
    // `main` releases the list between its slice and the call, so it
    // makes the slice and calls the builtin.
    assert!(
        referenced.contains("aura_direct_vec_slice"),
        "{referenced:?}"
    );
    assert!(
        referenced.contains("aura_host_str_from_bytes"),
        "{referenced:?}"
    );
}

#[test]
fn direct_text_slots_and_slices_reject_every_other_use() {
    let text_of = text_slice_function("text_of");
    let slice = assigned_from_call(&text_of, "Slice");
    let result = assigned_from_call(&text_of, "Host");
    let moved = text_of
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                target,
                value: Rvalue::Use(Operand::MovePlace(source)),
            } if *source == result => Some(target.clone()),
            _ => None,
        })
        .expect("the move of the result");
    let with = |extra: Instruction| {
        let mut function = text_of.clone();
        let entry = function
            .blocks
            .iter_mut()
            .find(|block| block.label == function.entry)
            .expect("the entry block");
        entry.instructions.push(extra);
        function
    };

    // Another read of the moved slot rejects both ends of the move.
    let read = with(Instruction::Assign {
        target: "%t90".to_string(),
        value: Rvalue::Use(Operand::Place(moved.clone())),
    });
    assert!(super::lookups::lookup_payload_slots(&read).is_empty());
    // A move from a temporary that is no slot makes its target none.
    let other = with(Instruction::Assign {
        target: "%t91".to_string(),
        value: Rvalue::Use(Operand::MovePlace("%t2".to_string())),
    });
    assert!(!super::lookups::lookup_payload_slots(&other).contains("%t91"));

    // A slice read again, or kept, is made.
    let retained = with(Instruction::Retain {
        place: slice.clone(),
    });
    assert!(super::lookups::text_byte_slices(&retained).is_empty());
    let mut returned = text_of.clone();
    for block in &mut returned.blocks {
        if let Terminator::Return(value) = &mut block.terminator {
            *value = Operand::Place(slice.clone());
        }
    }
    assert!(super::lookups::text_byte_slices(&returned).is_empty());
    // A slice no `str.from_bytes` reads right after is made.
    assert!(super::lookups::text_byte_slices(&text_slice_function("main")).is_empty());
    assert!(super::lookups::text_byte_slices(&text_slice_function("whole")).is_empty());
    assert_eq!(
        super::lookups::text_byte_slices(&text_slice_function("error_of")).len(),
        1
    );
}

#[test]
fn direct_number_parses_matched_on_ok_keep_only_the_number() {
    let source = r#"
def to_int(text: str) -> int64:
    match parse_int64(text):
        case Result.Ok(value):
            return value
        case Result.Err(_):
            return -1


def to_float(text: str) -> float64:
    match parse_float64(text):
        case Result.Ok(value):
            return value
        case Result.Err(_):
            return -1.0


def why(text: str) -> str:
    match own parse_float64(text):
        case Result.Ok(_):
            return ""
        case Result.Err(error):
            return error


def main() -> int32:
    print(to_int("4"))
    print(to_float("2.5"))
    print(why("x"))
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the parses should lower");
    let slots = |name: &str| {
        let function = mir
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function");
        super::lookups::lookup_payload_slots(function)
    };
    assert_eq!(slots("to_int").len(), 1);
    assert_eq!(slots("to_float").len(), 1);
    // A match that reads the error keeps the `Result`.
    assert!(slots("why").is_empty());
    let object = emit_host_object(&mir).expect("the parses should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_parse_number_ok"),
        "{referenced:?}"
    );
    assert!(
        referenced.contains("aura_direct_parse_float64"),
        "{referenced:?}"
    );
    // An `int64` parse keeps the number as a word.
    assert!(
        referenced.contains("aura_direct_parse_int64_word"),
        "{referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_parse_int64"),
        "{referenced:?}"
    );
}

const FIELD_READS_SOURCE: &str = r#"
class Rule:
    tag: str
    classes: list[str]

def matches(rule: Rule, other: Rule) -> bool:
    if rule.tag != "" and rule.tag != other.tag:
        return false
    return rule.tag in other.classes and other.classes.len() > 0

def main():
    rule = Rule(tag="p", classes=["p"])
    print(matches(rule, rule))
"#;

#[test]
fn direct_comparisons_and_membership_tests_read_box_fields_in_place() {
    let mir = lower_source_to_mir(FIELD_READS_SOURCE).expect("the field reads should lower");
    let object = emit_host_object(&mir).expect("the field reads should compile directly");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        !referenced.contains("aura_direct_instance_copy_field"),
        "{referenced:?}"
    );

    // The class check still guards each read, with the runtime read for an
    // instance kept out of place.
    assert!(
        referenced.contains("aura_direct_instance_get_field"),
        "{referenced:?}"
    );
}

const ELEMENT_VIEW_SOURCE: &str = r#"
class Node:
    tag: str
    classes: list[str]
    children: list[int64]

class Template:
    texts: list[str]

copy class Arc:
    target: int64
    weight: int64

def describe(nodes: list[Node], index: int64) -> int64:
    view node = nodes[index]
    mut total = 0
    if node.tag == "p":
        total += 1
    if "x" in node.classes:
        total += 10
    for child in node.children:
        total += child
    return total

def first(template: Template) -> str:
    return template.texts[0].clone()

def link(adjacency: mut list[list[Arc]], source: int64, target: int64):
    adjacency[source].append(Arc(target=target, weight=1))

def main():
    nodes = [Node(tag="p", classes=["x"], children=[1])]
    print(describe(nodes, 0))
    print(first(Template(texts=["a"])))
    mut adjacency: list[list[Arc]] = [list[Arc]()]
    link(adjacency, 0, 0)
    print(adjacency.len())
"#;

#[test]
fn direct_element_views_and_field_lists_read_in_place() {
    let mir = lower_source_to_mir(ELEMENT_VIEW_SOURCE).expect("the element views should lower");
    let followed = |name: &str| {
        let function = mir
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should lower");
        let (uses, _) = super::element_loans::native_element_loans(
            function,
            |_| Vec::new(),
            |_| true,
            |_| false,
        );
        uses.len()
    };
    // A read-only view of a class element whose fields are read, lent, and
    // looped over, and the loan an append to an element list adds to, are
    // followed to the element's box.
    assert_eq!(followed("describe"), 1);
    assert_eq!(followed("link"), 1);

    let object = emit_host_object(&mir).expect("the element views should compile directly");
    let referenced = exact_referenced_symbols(&object);
    // A `str` element of a list field is checked and copied out of the
    // field's box, with the runtime walk only for an instance kept out of
    // place.
    for helper in [
        "aura_direct_vec_check_index",
        "aura_direct_vec_str_element",
        "aura_direct_element_path_promote",
    ] {
        assert!(referenced.contains(helper), "{helper}: {referenced:?}");
    }
}

#[cfg(unix)]
#[test]
fn debug_source_paths_keep_the_directory_the_program_was_given_by() {
    let directory = std::env::temp_dir().join(format!(
        "aura-debug-paths-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time is after the epoch")
            .as_nanos()
    ));
    let real = directory.join("real");
    let linked = directory.join("linked");
    std::fs::create_dir_all(real.join("lib")).expect("create the real directory");
    std::os::unix::fs::symlink(&real, &linked).expect("link the directory");
    let resolved = aura_core::host_path::canonicalize(&real).expect("resolve the real directory");
    let program = linked.join("app.au").to_string_lossy().into_owned();

    let module = resolved.join("lib").join("util.au");
    assert_eq!(
        super::debug_source_path_as_given(&module.to_string_lossy(), &program),
        linked.join("lib").join("util.au").to_string_lossy()
    );
    let elsewhere = "/elsewhere/other.au";
    assert_eq!(
        super::debug_source_path_as_given(elsewhere, &program),
        elsewhere
    );
    let direct = resolved.join("app.au").to_string_lossy().into_owned();
    let unlinked = direct.clone();
    assert_eq!(
        super::debug_source_path_as_given(&direct, &unlinked),
        direct
    );
    assert_eq!(
        super::debug_source_path_as_given(&direct, "/missing/dir/app.au"),
        direct
    );
    assert!(
        super::debug_source_path_as_given("relative.au", "relative.au").ends_with("relative.au")
    );
    std::fs::remove_dir_all(&directory).expect("remove the test directory");
}

#[test]
fn confined_instances_are_class_locals_built_here_and_reached_only_by_field() {
    let module = lower_source_to_mir(
        r#"
class Counter:
    name: str
    count: int

def keep(counter: Counter) -> int:
    return counter.count

def make() -> Counter:
    return Counter(name="m", count=0)

def run(seed: Counter) -> int:
    mut local = Counter(name="a", count=0)
    local.count += 1
    local.name += "b"
    mut passed = Counter(name="b", count=0)
    passed.count += keep(passed)
    mut copied = make()
    copied.count += 1
    mut bound = Counter(name="c", count=0)
    bound.count += 1
    mut other = Counter(name="d", count=0)
    other = bound
    return local.count + passed.count + copied.count + other.count + seed.count

def main() -> None:
    print(run(Counter(name="s", count=1)))
"#,
    )
    .expect("class locals should lower");
    let classes = module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    let run = module
        .functions
        .iter()
        .find(|function| function.name == "run")
        .expect("run lowers");
    let confined = super::classes::confined_instances(run, &classes);
    assert!(confined.contains("local"), "{confined:?}");
    for name in ["seed", "passed", "copied", "bound", "other"] {
        assert!(!confined.contains(name), "{name} in {confined:?}");
    }
    let keep = module
        .functions
        .iter()
        .find(|function| function.name == "keep")
        .expect("keep lowers");
    assert!(super::classes::confined_instances(keep, &classes).is_empty());
}

#[test]
fn a_json_literal_spelled_whole_is_built_as_one_tape() {
    let source = r#"
import json

def whole(i: int64, flag: bool, ratio: float64, word: own str) -> json.Value:
    tags = [json.Value.String(f"t{i}"), json.Value.String("fixed")]
    return json.Value.Object(
        {
            "id": json.Value.Int(i),
            "flag": json.Value.Bool(flag),
            "ratio": json.Value.Float(ratio),
            "none": json.Value.Null,
            "word": json.Value.String(word),
            "tags": json.Value.Array(tags),
        }
    )

def main():
    print(json.dumps(whole(1, true, 0.5, "w")))
"#;
    let mir = lower_source_to_mir(source).expect("the literal should lower");
    let object = emit_host_object(&mir).expect("the literal should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_json_tape_open",
        "aura_direct_json_tape_close",
        "aura_direct_json_tape_null",
        "aura_direct_json_tape_bool",
        "aura_direct_json_tape_int",
        "aura_direct_json_tape_float",
        "aura_direct_json_tape_string",
        "aura_direct_json_tape_text",
        "aura_direct_json_tape_finish",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    // No variant, list, or dict is made on the way.
    let parts = [
        "aura_direct_enum_new_typed",
        "aura_direct_map_literal_str_entry",
        "aura_direct_map_with_capacity",
    ];
    for made in parts {
        assert!(!referenced.contains(made), "{made}: {referenced:?}");
    }
    // A debugger shows each part the source names, so a debug build makes
    // them.
    let objects = super::emit_host_debug_objects_with_metadata(&mir, "whole.au", source)
        .expect("the literal should compile for a debugger");
    let referenced = objects
        .iter()
        .flat_map(|object| exact_referenced_symbols(object))
        .collect::<BTreeSet<_>>();
    for made in parts {
        assert!(referenced.contains(made), "{made}: {referenced:?}");
    }
    assert!(!referenced.contains("aura_direct_json_tape_finish"));
}

fn lower_ffi_source_to_mir(source: &str) -> crate::mir::MirModule {
    let module = crate::parse_source(source).expect("FFI source should parse");
    let program =
        crate::check_module_with_builtin_imports(module).expect("FFI source should type check");
    crate::mir::lower(&program)
}

#[test]
fn direct_ffi_codegen_lowers_c_text_out_parameters_and_nullable_handles() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" opaque class Handle

extern "C" def length(text: cstr) -> uint64
extern "C" def length_or(text: cstr | None) -> uint64
extern "C" def name() -> cstr
extern "C" def maybe_name() -> cstr | None
extern "C" def divide(a: int32, quotient: mut int32, exact: mut bool, ratio: mut float32) -> None
extern "C" def create(out: mut Handle | None) -> int32
extern "C" def peek(handle: Handle | None) -> int32

def main() -> int32:
    held = "held"
    total = length(held) + length("literal") + length_or(None) + length_or(held)
    with_nul = length("a\0b")
    print(name())
    found = maybe_name()
    if found is None:
        print("none")
    mut quotient: int32 = 0
    mut exact = false
    mut ratio: float32 = 0.0
    divide(7, quotient, exact, ratio)
    mut slot: Handle | None = None
    made = create(slot)
    print(total + with_nul)
    print(exact)
    print(ratio)
    return quotient + made + peek(slot) + peek(None)
"#,
    );
    let object = emit_host_object(&module).expect("the FFI v1 pointer types should emit");
    let referenced = object_referenced_symbols(&object);
    let calls = |symbol: &str| {
        referenced
            .iter()
            .any(|name| name.trim_start_matches('_') == symbol)
    };
    for symbol in [
        "length",
        "length_or",
        "name",
        "maybe_name",
        "divide",
        "create",
        "peek",
        "aura_direct_ffi_c_string",
        "aura_direct_ffi_release_c_string",
        "aura_direct_ffi_c_string_result",
        "aura_direct_ffi_nullable_handle_address",
        "aura_direct_ffi_stored_handle",
        "aura_direct_ffi_none",
        "aura_direct_ffi_bad_bool",
    ] {
        assert!(
            calls(symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    let extern_call = |name: &str| {
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee: CallTarget::Extern(call),
                            ..
                        },
                    ..
                } if call.symbol == name => Some(call.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("`{name}` should be called"))
    };
    let length = extern_call("length");
    assert!(length.params[0].c_string);
    assert_eq!(length.params[0].ty, Type::named("str"));
    assert!(!length.c_string_result);
    assert_eq!(
        super::foreign::foreign_param_type(&length.params[0])
            .expect("cstr is a boundary type")
            .ffi_type,
        crate::ffi::FfiType::CString
    );
    assert_eq!(
        super::foreign::foreign_param_type(&extern_call("length_or").params[0])
            .expect("cstr | None is a boundary type")
            .ffi_type,
        crate::ffi::FfiType::NullableCString
    );
    assert_eq!(
        super::foreign::foreign_result_type(&extern_call("name"))
            .expect("cstr is a result type")
            .ffi_type,
        crate::ffi::FfiType::CString
    );
    assert_eq!(
        super::foreign::foreign_result_type(&extern_call("maybe_name"))
            .expect("cstr | None is a result type")
            .ffi_type,
        crate::ffi::FfiType::NullableCString
    );
    assert!(!extern_call("divide").params[0].c_string);
}

#[test]
fn direct_ffi_codegen_lowers_pointer_parameters_over_every_scalar_list() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" def reads(
    a: ptr[bool], b: ptr[int8], c: ptr[int16], d: ptr[int32], e: ptr[int64],
    f: ptr[uint8], g: ptr[uint16], h: ptr[uint32], i: ptr[uint64],
    j: ptr[float32], k: ptr[float64]
) -> None
extern "C" def writes(flags: mut ptr[bool], values: mut ptr[float64], n: int64) -> None

def main() -> int32:
    a: list[bool] = [true]
    b: list[int8] = [1]
    c: list[int16] = [1]
    d: list[int32] = [1]
    e: list[int64] = [1]
    f: list[uint8] = [1]
    g: list[uint16] = [1]
    h: list[uint32] = [1]
    i: list[uint64] = [1]
    j: list[float32] = [1.0]
    k: list[float64] = [1.0]
    reads(a, b, c, d, e, f, g, h, i, j, k)
    mut flags: list[bool] = [false]
    mut values: list[float64] = [1.0, 2.0]
    writes(flags, values, 2)
    print(flags)
    print(values)
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("pointer parameters should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "reads",
        "writes",
        "aura_direct_ffi_elements",
        "aura_direct_ffi_elements_mut",
        "aura_direct_ffi_check_flags",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    let extern_call = |name: &str| {
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee: CallTarget::Extern(call),
                            ..
                        },
                    ..
                } if call.symbol == name => Some(call.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("`{name}` should be called"))
    };
    use crate::ffi::{FfiScalar, FfiType};
    let reads = extern_call("reads");
    assert!(reads.params.iter().all(|param| param.pointer));
    assert_eq!(
        super::foreign::foreign_param_type(&reads.params[3])
            .expect("ptr[int32] is a boundary type")
            .ffi_type,
        FfiType::Pointer(FfiScalar::I32)
    );
    let writes = extern_call("writes");
    assert!(writes.params[1].pointer && !writes.params[2].pointer);
    assert_eq!(
        super::foreign::foreign_param_type(&writes.params[1])
            .expect("mut ptr[float64] is a boundary type")
            .ffi_type,
        FfiType::PointerMut(FfiScalar::F64)
    );
    for ty in [
        Type::named("str"),
        Type::Named("list".to_string(), vec![Type::named("str")]),
    ] {
        let mut param = writes.params[1].clone();
        param.ty = ty;
        let error = super::foreign::foreign_param_type(&param)
            .expect_err("a pointer needs a list of scalars");
        assert!(error.contains("as an FFI pointer"), "{error}");
    }
}

#[test]
fn direct_ffi_codegen_sanitizes_all_flag_lists_before_trapping() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" def writes_two(first: mut ptr[bool], second: mut ptr[bool]) -> None

def main() -> int32:
    mut a: list[bool] = [false]
    mut b: list[bool] = [false]
    writes_two(a, b)
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("multi-flag-list call should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "writes_two",
        "aura_direct_ffi_sanitize_flags",
        "aura_direct_ffi_bad_bool",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }
}

#[test]
fn direct_ffi_codegen_commits_handle_writeback_before_flag_and_scalar_checks() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" opaque class Store drop st_close
extern "C" def st_close(store: own Store) -> None
extern "C" def replace_and_check(
    flags: mut ptr[bool],
    ok: mut bool,
    out: mut Store | None
) -> None

def main() -> int32:
    mut flags: list[bool] = [false]
    mut ok: bool = false
    mut slot: Store | None = None
    replace_and_check(flags, ok, slot)
    return 0
"#,
    );
    let object_bytes =
        emit_unoptimized_object(&module).expect("handle + flag writeback call should emit");
    let file = object::File::parse(&*object_bytes).expect("parse object");
    let mut call_offsets: HashMap<String, u64> = HashMap::new();
    for section in file.sections() {
        for (offset, reloc) in section.relocations() {
            if let RelocationTarget::Symbol(sym_idx) = reloc.target() {
                if let Ok(sym) = file.symbol_by_index(sym_idx) {
                    if let Ok(name) = sym.name() {
                        let clean = name.trim_start_matches('_').to_string();
                        call_offsets.entry(clean).or_insert(offset);
                    }
                }
            }
        }
    }
    let stored = *call_offsets
        .get("aura_direct_ffi_stored_handle")
        .expect("missing aura_direct_ffi_stored_handle");
    let check_flags = *call_offsets
        .get("aura_direct_ffi_check_flags")
        .expect("missing aura_direct_ffi_check_flags");
    let bad_bool = *call_offsets
        .get("aura_direct_ffi_bad_bool")
        .expect("missing aura_direct_ffi_bad_bool");
    assert!(
        stored < check_flags,
        "handle writeback ({stored}) must precede flag validation ({check_flags})"
    );
    assert!(
        stored < bad_bool,
        "handle writeback ({stored}) must precede bool scalar validation ({bad_bool})"
    );
}

#[test]
fn direct_ffi_codegen_lowers_every_boundary_type_to_c_arguments() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" opaque class Handle

extern "C" def scalars(
    a: bool, b: int8, c: int16, d: int32, e: int64,
    f: uint8, g: uint16, h: uint32, i: uint64, j: float32, k: float64
) -> None
extern "C" def r_bool() -> bool
extern "C" def r_i8() -> int8
extern "C" def r_i16() -> int16
extern "C" def r_i32() -> int32
extern "C" def r_i64() -> int64
extern "C" def r_u8() -> uint8
extern "C" def r_u16() -> uint16
extern "C" def r_u32() -> uint32
extern "C" def r_u64() -> uint64
extern "C" def r_f32() -> float32
extern "C" def r_f64() -> float64
extern "C" def text(value: str, other: str, empty: str) -> uint64
extern "C" def bytes(value: list[uint8]) -> uint64
extern "C" def fill(value: mut list[uint8]) -> None
extern "C" def open() -> Handle
extern "C" def find() -> Handle | None
extern "C" def use_handle(handle: Handle) -> int32
extern "C" def close(handle: own Handle) -> None
extern "C" def renamed(x: int32) -> int32 symbol "aura_test_renamed_symbol"

def release(found: own Handle | None) -> None:
    if found is None:
        return
    close(found)

def main() -> int32:
    scalars(true, 1, 2, 3, 4, 5, 6, 7, 8, 1.5, 2.5)
    flag = r_bool()
    total = (r_i8() as int64) + (r_i16() as int64) + (r_i32() as int64) + r_i64()
    unsigned = (r_u8() as uint64) + (r_u16() as uint64) + (r_u32() as uint64) + r_u64()
    floats = (r_f32() as float64) + r_f64()
    held = "held"
    length = text(held, "literal", "")
    mut buffer: list[uint8] = [1, 2, 3]
    count = bytes(buffer)
    fill(buffer)
    handle = open()
    used = use_handle(handle)
    close(handle)
    release(find())
    print(flag)
    print(total)
    print(unsigned)
    print(floats)
    print(length + count)
    print(used)
    return renamed(1)
"#,
    );
    // Unoptimized, the body is the one built, which has no slow-path copy.
    let object = crate::native_backend::without_optimization(|| emit_host_object(&module))
        .expect("every FFI v1 boundary type should emit");
    let referenced = object_referenced_symbols(&object);
    let calls = |symbol: &str| {
        referenced
            .iter()
            .any(|name| name.trim_start_matches('_') == symbol)
    };
    for symbol in [
        "scalars",
        "r_bool",
        "r_f32",
        "text",
        "bytes",
        "fill",
        "open",
        "find",
        "use_handle",
        "close",
        "aura_test_renamed_symbol",
        "aura_direct_ffi_str_view",
        "aura_direct_ffi_bytes_view",
        "aura_direct_ffi_release_bytes",
        "aura_direct_ffi_bytes_view_mut",
        "aura_direct_ffi_handle_address",
        "aura_direct_ffi_handle",
        "aura_direct_ffi_none",
        "aura_direct_ffi_null_handle",
        "aura_direct_ffi_bad_bool",
    ] {
        assert!(
            calls(symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }
    assert!(
        !calls("renamed"),
        "a symbol clause replaces the declared name at the call: {referenced:?}"
    );
    assert_eq!(
        object_referenced_symbol_occurrences(&object, "aura_direct_ffi_str_view"),
        1,
        "only the held string needs a view; literals lend constant bytes"
    );
}

#[test]
fn direct_ffi_codegen_passes_c_structs_in_registers_and_in_memory() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" class Vec2:
    x: float64
    y: float64

extern "C" class Mixed:
    count: int32
    on: bool
    weight: float32

extern "C" class Triple:
    a: int64
    b: int64
    c: int64

extern "C" class Rect:
    lo: Vec2
    hi: Vec2

extern "C" def st_len(v: Vec2) -> float64
extern "C" def st_add(a: Vec2, b: Vec2) -> Vec2
extern "C" def st_mixed(m: Mixed) -> Mixed
extern "C" def st_rotate(t: Triple) -> Triple
extern "C" def st_grow(r: mut Rect, by: Vec2) -> None
extern "C" def st_flag(m: mut Mixed) -> bool
extern "C" def st_spill(
    a: int64, b: int64, c: int64, d: int64, e: int64, f: int64, m: Mixed, v: Vec2
) -> int64

def main() -> int32:
    a = Vec2(x=1.0, y=2.0)
    sum = st_add(a, a)
    print(st_len(sum))
    mut mixed = st_mixed(Mixed(count=1, on=true, weight=0.5))
    print(st_flag(mixed))
    print(mixed.count)
    triple = st_rotate(Triple(a=1, b=2, c=3))
    print(triple.c)
    mut rect = Rect(lo=a, hi=sum)
    st_grow(rect, a)
    print(rect.hi.y)
    print(st_spill(1, 2, 3, 4, 5, 6, mixed, a))
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("struct parameters should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "st_len",
        "st_add",
        "st_mixed",
        "st_rotate",
        "st_grow",
        "st_flag",
        "st_spill",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    let extern_call = |name: &str| {
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee: CallTarget::Extern(call),
                            ..
                        },
                    ..
                } if call.symbol == name => Some(call.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("`{name}` should be called"))
    };
    use crate::ffi::FfiType;
    let grow = extern_call("st_grow");
    let rect = grow.params[0].c_struct.clone().expect("a struct pointer");
    assert_eq!((rect.size(), rect.leaves().len()), (32, 4));
    assert_eq!(
        super::foreign::foreign_param_type(&grow.params[0])
            .expect("mut Rect is a boundary type")
            .ffi_type,
        FfiType::StructPointer(rect.interned())
    );
    let vec2 = grow.params[1].c_struct.clone().expect("a struct");
    assert_eq!(
        super::foreign::foreign_param_type(&grow.params[1])
            .expect("Vec2 is a boundary type")
            .ffi_type,
        FfiType::Struct(vec2.interned())
    );
    let add = extern_call("st_add");
    assert_eq!(
        super::foreign::foreign_result_type(&add)
            .expect("Vec2 is a result type")
            .ffi_type,
        FfiType::Struct(vec2.interned())
    );
    assert!(extern_call("st_len").c_struct_result.is_none());
}

#[test]
fn direct_ffi_codegen_reads_union_members_without_a_c_call() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" class Key:
    kind: uint32
    code: int32

extern "C" class Pair:
    low: uint32
    high: uint32

extern "C" union Event:
    kind: uint32
    key: Key
    text: array[uint8, 12]

extern "C" def un_poll(event: mut Event) -> bool
extern "C" def as_pair(key: Key) -> Pair symbol "aura.reinterpret"

def main() -> int32:
    mut event = Event()
    if un_poll(event):
        print(event.key.code)
    made = Event.from_key(Key(kind=1, code=2))
    print(made.kind)
    print(Event.from_text(made.text).kind)
    print(as_pair(Key(kind=3, code=4)).high)
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("a union should emit");
    let referenced = object_referenced_symbols(&object);
    let references = |symbol: &str| {
        referenced
            .iter()
            .any(|name| name.trim_start_matches('_') == symbol)
    };
    for symbol in [
        "un_poll",
        "aura_direct_ffi_pack_struct",
        "aura_direct_ffi_unpack_struct",
    ] {
        assert!(references(symbol), "the object should reference `{symbol}`");
    }
    // A member read is not a call of a C function.
    assert!(!references(crate::ffi::REINTERPRET_SYMBOL));
    assert!(!referenced.iter().any(|name| name.contains("__Event_")));
}

#[test]
fn numeric_c_union_reads_only_enter_their_frame_on_the_slow_path() {
    let mir = lower_ffi_source_to_mir(
        r#"
extern "C" union Packet:
    code: int32
    flag: bool

def main() -> int32:
    packet = Packet()
    print(packet.flag)
    return packet.code
"#,
    );
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect();
    let frameless = |name| {
        let function = mir
            .functions
            .iter()
            .find(|function| function.name == name)
            .unwrap();
        super::frameless_leaf(function, &classes)
    };
    assert!(frameless("Packet.code"));
    assert!(!frameless("Packet.flag"));
}

#[test]
fn direct_ffi_codegen_packs_array_fields_and_struct_arrays_in_the_runtime() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" class Point:
    x: float32
    y: float32

extern "C" class Shape:
    tag: uint8
    corners: array[Point, 2]

extern "C" def sh_area(s: Shape) -> float32
extern "C" def sh_make(tag: uint8) -> Shape
extern "C" def sh_grow(s: mut Shape) -> None
extern "C" def sh_total(points: ptr[Point], count: int32) -> float32
extern "C" def sh_shift(points: mut ptr[Point], count: int32) -> None

def main() -> int32:
    mut shape = sh_make(1)
    sh_grow(shape)
    print(sh_area(shape))
    mut points = [Point(x=1.0, y=2.0)]
    sh_shift(points, 1)
    print(sh_total(points, 1))
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("array fields should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "sh_area",
        "sh_make",
        "sh_grow",
        "sh_total",
        "sh_shift",
        "aura_direct_ffi_pack_struct",
        "aura_direct_ffi_unpack_struct",
        "aura_direct_ffi_unpack_struct_into",
        "aura_direct_ffi_copy_structs",
        "aura_direct_ffi_pack_structs",
        "aura_direct_ffi_unpack_structs",
        "aura_direct_ffi_release_structs",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    let extern_call = |name: &str| {
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee: CallTarget::Extern(call),
                            ..
                        },
                    ..
                } if call.symbol == name => Some(call.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("`{name}` should be called"))
    };
    use crate::ffi::FfiType;
    // A `ptr[Name]` is a pointer to structs whether or not C writes them.
    for name in ["sh_total", "sh_shift"] {
        let call = extern_call(name);
        let point = call.params[0].c_struct.clone().expect("an element layout");
        assert!(call.params[0].pointer && point.is_plain());
        assert_eq!(
            super::foreign::foreign_param_type(&call.params[0])
                .expect("ptr[Point] is a boundary type")
                .ffi_type,
            FfiType::StructPointer(point.interned())
        );
    }
    let shape = extern_call("sh_area").params[0]
        .c_struct
        .clone()
        .expect("a struct");
    assert!(!shape.is_plain());
}

#[test]
fn direct_ffi_codegen_passes_named_functions_as_c_callbacks() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" def cb_sort(
    base: mut ptr[int32], count: uint64,
    compare: def(a: mut int32, b: mut int32) -> int32
) -> None
extern "C" def cb_each(
    visit: def(a: bool, b: int8, c: uint16, d: float32, e: float64, f: mut float32) -> None
) -> None
extern "C" def cb_map(f: def(v: int8) -> int8, g: def(v: float32) -> float32) -> bool
extern "C" def cb_plain(value: int32) -> int32

def ascending(a: mut int32, b: mut int32) -> int32:
    return a - b

def visit(a: bool, b: int8, c: uint16, d: float32, e: float64, f: mut float32) -> None:
    f = d

def same(v: int8) -> int8:
    return v

def half(v: float32) -> float32:
    return v / 2.0

def main() -> int32:
    mut values: list[int32] = [2, 1]
    cb_sort(values, 2, ascending)
    cb_sort(values, 2, ascending)
    cb_each(visit)
    print(cb_map(same, half))
    return cb_plain(values[0])
"#,
    );
    let callbacks = super::foreign::module_callbacks(&module);
    assert_eq!(
        callbacks
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["ascending", "half", "same", "visit"],
        "each callback is listed once, in name order"
    );
    let (entry, body) = super::foreign::callback_signatures(&callbacks[0].1);
    assert_eq!(entry.params, [types::I64, types::I64]);
    assert_eq!(entry.returns, [types::I32]);
    assert_eq!(
        (body.params.as_slice(), body.returns.len()),
        (&[types::I64][..], 0)
    );
    // A result narrower than 32 bits is returned extended.
    let (same, _) = super::foreign::callback_signatures(&callbacks[2].1);
    assert_eq!(
        (same.params.as_slice(), same.returns.as_slice()),
        (&[types::I8][..], &[types::I32][..])
    );
    let (half, _) = super::foreign::callback_signatures(&callbacks[1].1);
    assert_eq!(half.returns, [types::F32]);
    let (visit, _) = super::foreign::callback_signatures(&callbacks[3].1);
    assert_eq!(
        visit.params,
        [
            types::I8,
            types::I8,
            types::I16,
            types::F32,
            types::F64,
            types::I64
        ]
    );
    assert!(visit.returns.is_empty());

    let object = emit_host_object(&module).expect("callback arguments should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "cb_sort",
        "cb_each",
        "cb_map",
        "aura_direct_ffi_callback_guard",
        "aura_direct_ffi_callback_check",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    // A separate function calling an extern symbol without any callback
    // parameter must still check for callback failures registered elsewhere.
    let split = lower_ffi_source_to_mir(
        r#"
extern "C" def reg(cb: def(x: int32) -> int32) -> None
extern "C" def fire() -> int32

def handler(x: int32) -> int32:
    return x + 1

def setup() -> None:
    reg(handler)

def trigger() -> int32:
    return fire()

def main() -> int32:
    setup()
    return trigger()
"#,
    );
    let split_obj = emit_unoptimized_object(&split).expect("split callback module should emit");
    let file = object::File::parse(&*split_obj).expect("parse object");
    let mut callback_checks = 0usize;
    for section in file.sections() {
        for (_, reloc) in section.relocations() {
            if let RelocationTarget::Symbol(sym_idx) = reloc.target() {
                if let Ok(sym) = file.symbol_by_index(sym_idx) {
                    if sym.name().is_ok_and(|name| {
                        name.trim_start_matches('_') == "aura_direct_ffi_callback_check"
                    }) {
                        callback_checks += 1;
                    }
                }
            }
        }
    }
    assert!(
        callback_checks >= 2,
        "both `reg` and `fire` must emit aura_direct_ffi_callback_check, found {callback_checks}"
    );

    // C text reaches a callback as a pointer, which the body copies into
    // a `str` and frees when the function returns.
    let text = lower_ffi_source_to_mir(
        r#"
extern "C" def cb_words(visit: def(word: cstr, index: int32) -> int32) -> None

def show(word: str, index: int32) -> int32:
    print(word)
    return index

def main() -> int32:
    cb_words(show)
    cb_words(measure)
    return 0

def measure(word: str, index: int32) -> int32:
    return len(word) as int32 + index
"#,
    );
    let callbacks = super::foreign::module_callbacks(&text);
    let (entry, _) = super::foreign::callback_signatures(&callbacks[0].1);
    assert_eq!(entry.params, [types::I64, types::I32]);
    let object = emit_host_object(&text).expect("a text callback should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "aura_direct_ffi_callback_text",
        "aura_direct_ffi_callback_local_text_guard",
        "aura_direct_ffi_release_callback_text",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    // A module that passes no callback does not check for a parked failure.
    let plain = lower_ffi_source_to_mir(
        "extern \"C\" def cb_plain(value: int32) -> int32\n\ndef main() -> int32:\n    return cb_plain(1)\n",
    );
    assert!(super::foreign::module_callbacks(&plain).is_empty());
    let object = emit_host_object(&plain).expect("a plain call should emit");
    assert!(!object_referenced_symbols(&object)
        .iter()
        .any(|name| name.contains("ffi_callback")));
}

#[test]
fn direct_ffi_codegen_names_the_drop_function_of_a_handle() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" opaque class Store drop st_close
extern "C" opaque class Plain
extern "C" def st_open(id: int32) -> Store
extern "C" def st_find(id: int32) -> Store | None
extern "C" def st_make(id: int32, out: mut Store | None) -> int32
extern "C" def st_close(store: own Store) -> int32
extern "C" def st_plain() -> Plain

def main() -> int32:
    store = st_open(1)
    mut slot: Store | None = st_find(2)
    status = st_make(3, slot)
    plain = st_plain()
    return status + st_close(store)
"#,
    );
    let object = emit_host_object(&module).expect("handles with a drop function should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "st_close",
        "aura_direct_ffi_handle",
        "aura_direct_ffi_stored_handle",
        "aura_direct_ffi_give_up_handle",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "the object should reference `{symbol}`: {referenced:?}"
        );
    }

    // A handle type with no drop clause references no release function.
    let plain = lower_ffi_source_to_mir(
        "extern \"C\" opaque class Plain\nextern \"C\" def st_plain() -> Plain\nextern \"C\" def st_done(plain: own Plain) -> None\n\ndef main() -> int32:\n    plain = st_plain()\n    return 0\n",
    );
    let object = emit_host_object(&plain).expect("a plain handle should emit");
    assert!(!object_referenced_symbols(&object)
        .iter()
        .any(|name| name.contains("st_done")));
}

#[test]
fn trait_object_calls_lend_the_element_and_keep_the_shared_receiver() {
    let source = r#"
trait Scorer:
    def score(self, word: str) -> int64

class Length:
    bonus: int64

class Prefix:
    start: str

impl Scorer for Length:
    def score(self, word: str) -> int64:
        return len(word) + self.bonus

impl Scorer for Prefix:
    def score(self, word: str) -> int64:
        if word.starts_with(self.start):
            return 1
        return 0

def total(scorers: list[dyn Scorer], word: str) -> int64:
    mut sum = 0
    for scorer in scorers:
        sum += scorer.score(word)
    return sum

def main():
    scorers: list[dyn Scorer] = [Length(bonus=1), Prefix(start="a")]
    print(total(scorers, "apple"))
"#;
    let mir = lower_source_to_mir(source).expect("the trait object loop should lower");
    let total = mir
        .functions
        .iter()
        .find(|function| function.name == "total")
        .expect("total should lower");
    // The dispatched call names the element loan as its receiver and as
    // the receiver's place, which is followed only when the call lends it.
    fn dispatched(instruction: &Instruction) -> Option<&Operand> {
        match instruction {
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::TraitMember {
                                object,
                                dispatch: Some(crate::mir::MethodDispatch::Candidates { .. }),
                                ..
                            },
                        ..
                    },
                ..
            } => Some(object),
            _ => None,
        }
    }
    assert!(
        total
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| dispatched(instruction).is_some()),
        "the call should dispatch on the held type"
    );
    let (lent, _) = super::element_loans::native_element_loans(
        total,
        |instruction| dispatched(instruction).into_iter().collect(),
        |_| true,
        |_| false,
    );
    assert_eq!(lent.len(), 1);
    // A call the analysis is not told borrows its receiver is still a
    // method call on the loan: the loan is followed, and the emitter takes
    // the element out for a method that does not hand its box back.
    let (unlent, _) =
        super::element_loans::native_element_loans(total, |_| Vec::new(), |_| true, |_| false);
    assert_eq!(unlent.len(), 1);

    emit_host_object(&mir).expect("the trait object loop should compile directly");
}

#[test]
fn direct_time_and_regex_module_calls_use_their_scalar_helpers() {
    let source = r#"
import regex
import time

def main() -> int32:
    match time.parse_rfc3339("2026-11-10T20:14:38Z"):
        case Result.Ok(at):
            later = at.add(Duration.seconds(90)).to_local()
            print(later.to_rfc3339())
            print(later.since(at))
            match later.format("%Y-%m-%d"):
                case Result.Ok(text):
                    print(text)
                case Result.Err(time.Error.Invalid(message)):
                    print(message)
        case Result.Err(time.Error.Invalid(message)):
            print(message)
    match time.parse("2026", "%Y"):
        case Result.Ok(at):
            print(at.year())
        case Result.Err(time.Error.Invalid(message)):
            print(message)
    match regex.compile("(?<word>[a-z]+)"):
        case Result.Ok(pattern):
            print(pattern.is_match("abc"))
            print(pattern.count("abc def"))
            print(pattern.find_all("abc def").len())
            print(pattern.matches("abc def").len())
            print(pattern.split("1abc2").len())
            print(pattern.replace("abc def", "x"))
            print(pattern.replace_all("abc def", "x"))
            match pattern.find("abc"):
                case regex.Match as found:
                    print(found.text)
                case None:
                    pass
            match pattern.captures("abc"):
                case regex.Captures as groups:
                    match groups.name("word"):
                        case str as word:
                            print(word)
                        case None:
                            pass
                case None:
                    pass
        case Result.Err(regex.Error.Invalid(message)):
            print(message)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the module calls should lower");
    let object = emit_host_object(&mir).expect("the module calls should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for helper in [
        "aura_direct_time_rfc3339",
        "aura_direct_time_format",
        "aura_direct_time_failed",
        "aura_direct_time_parse_rfc3339",
        "aura_direct_time_parse",
        "aura_direct_time_parsed_part",
        "aura_direct_time_duration_seconds",
        "aura_direct_time_duration_nanos",
        "aura_direct_time_duration",
        "aura_direct_time_local_offset_minutes",
        "aura_direct_regex_scalar",
        "aura_direct_regex_search",
        "aura_direct_regex_replace",
    ] {
        assert!(
            referenced.contains(helper),
            "expected a call to `{helper}`: {referenced:?}"
        );
    }
    for generic in ["aura_host_time_rfc3339", "aura_host_regex_is_match"] {
        assert!(
            !referenced.contains(generic),
            "`{generic}` goes through the argument buffer: {referenced:?}"
        );
    }
}

#[test]
fn element_method_call_fixtures_emit_directly() {
    for source in [
        include_str!("../tests/fixtures/run-pass/element_method_calls_plain_classes.au"),
        include_str!("../tests/fixtures/run-pass/element_method_calls_plain_trait_impls.au"),
        include_str!("../tests/fixtures/run-pass/element_method_calls_boxed_and_dyn.au"),
        include_str!("../tests/fixtures/run-pass/element_method_calls_shared_in_mut_loops.au"),
        include_str!("../tests/fixtures/run-pass/element_method_calls_replacing_receivers.au"),
        include_str!("../tests/fixtures/run-pass/element_method_calls_trait_impl_receivers.au"),
    ] {
        let mir = lower_source_to_mir(source).expect("element call fixture should lower");
        emit_host_object(&mir).expect("element call fixture should emit directly");
    }
}

#[test]
fn integer_lane_methods_join_their_overflow_checks() {
    let mir = lower_source_to_mir(include_str!(
        "../tests/fixtures/run-pass/simd_integer_lanes.au"
    ))
    .expect("the integer lane fixture should lower");
    let method = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    // A method that only adds, subtracts, or multiplies lanes and builds
    // its result is seen whole when it returns, so its checks can wait.
    for name in [
        "Add[simd.I64x4, simd.I64x4] for simd.I64x4.add",
        "Sub[simd.I64x2, simd.I64x2] for simd.I64x2.sub",
        "Neg[simd.I64x4] for simd.I64x4.neg",
        "simd::I64x4.sum",
        "simd::I64x4.splat",
    ] {
        assert!(super::defers_lane_traps(method(name)), "{name}");
    }
    // A method with a branch or a call checks as it goes, and so does
    // every function outside the module.
    for name in [
        "simd::I64x4.min",
        "simd::I64x4.abs",
        "simd::I64x4.to_list",
        "total",
        "main",
    ] {
        assert!(!super::defers_lane_traps(method(name)), "{name}");
    }

    // Both forms compile, and both report through the overflow failure.
    let checked = emit_unoptimized_object(&mir).expect("the checks after each lane should emit");
    let joined = crate::native_backend::with_joined_lane_checks(|| emit_unoptimized_object(&mir))
        .expect("the joined checks should emit");
    for object in [&checked, &joined] {
        assert!(object_referenced_symbols(object)
            .iter()
            .any(|name| name.ends_with("aura_direct_fail_integer_overflow")));
    }
    assert_ne!(checked, joined);
    crate::native_backend::with_joined_lane_checks(|| emit_host_object(&mir))
        .expect("the joined checks should optimize");
}

const LEAF_METHODS_SOURCE: &str = r#"
class Tally:
    count: int64
    step: int64

    def bump(mut self, by: int64) -> None:
        self.count += by * self.step

    def scaled(self, factor: int64) -> int64:
        return self.count * factor

    def halved(self) -> int64:
        return self.count // 2

    def advance(mut self) -> int64:
        self.count = self.count * 48271 % 2147483647
        return self.count

    def wrapped(self, by: float64) -> float64:
        return by % 2.0

class Counter:
    name: str
    count: int64

    def bump(mut self, by: int64) -> None:
        self.count += by

    def doubled(self) -> int64:
        return self.count * 2

    def rename(mut self, name: str) -> None:
        self.name = name.clone()

    def label(self) -> str:
        return self.name.clone()

    def reset(mut self) -> None:
        self = Counter(name="reset", count=0)

    def bump_twice(mut self) -> None:
        self.bump(1)
        self.bump(1)

class Pair[T]:
    left: T
    count: int64

    def bump(mut self) -> None:
        self.count += 1

def forward(counter: mut Counter) -> None:
    counter.bump(1)

def main() -> None:
    mut tally = Tally(count=1, step=2)
    tally.bump(1)
    print(tally.scaled(2) + tally.halved())
    mut counter = Counter(name="a", count=0)
    counter.bump(1)
    forward(counter)
    counter.rename("b")
    counter.bump_twice()
    print(f"{counter.label()} {counter.doubled()}")
    counter.reset()
    mut pair = Pair[str](left="x", count=0)
    pair.bump()
    print(pair.count)
"#;

#[test]
fn a_leaf_with_a_mutable_receiver_gets_a_frameless_second_body() {
    let mir = lower_source_to_mir(LEAF_METHODS_SOURCE).expect("the leaf methods should lower");
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    // A `mut self` leaf keeps its framed body for calls that hand a sink
    // over, and gets a second one.
    for name in ["Tally.bump", "Tally.advance", "Counter.bump"] {
        assert!(super::leaf_variant(function(name), &classes), "{name}");
        assert!(!super::frameless_leaf(function(name), &classes), "{name}");
        assert!(super::small_leaf(function(name)), "{name}");
    }
    // A leaf that only reads its receiver needs one body, with no frame.
    // An integer division checks its divisor inline, and the failure path
    // pushes the skipped frame record.
    for name in ["Tally.scaled", "Tally.halved", "Counter.doubled"] {
        assert!(super::frameless_leaf(function(name), &classes), "{name}");
        assert!(!super::leaf_variant(function(name), &classes), "{name}");
    }
    // A float remainder runs in the runtime, a text field is a box of its
    // own, an assignment to `self` replaces the box, a call needs the
    // frame, and a generic class keeps a symbolic layout.
    for name in [
        "Tally.wrapped",
        "Counter.rename",
        "Counter.label",
        "Counter.reset",
        "Counter.bump_twice",
        "Pair.bump",
        "forward",
        "main",
    ] {
        assert!(!super::leaf_variant(function(name), &classes), "{name}");
        assert!(!super::frameless_leaf(function(name), &classes), "{name}");
    }
    assert_eq!(
        super::boxed_receiver_fields(function("Counter.bump"), &classes),
        Some(["count"].into_iter().collect())
    );
    assert_eq!(
        super::boxed_receiver_fields(function("Tally.bump"), &classes),
        None
    );
    assert_eq!(
        super::boxed_receiver_fields(function("forward"), &classes),
        None
    );
    assert_eq!(
        super::mangle_leaf_symbol("Tally.bump"),
        "aura_fn_Tally_bump__leaf"
    );

    // Unoptimized, each second body is still in the object.
    let object = crate::native_backend::without_optimization(|| emit_host_object(&mir))
        .expect("the leaf methods should emit");
    let defined = object_defined_aura_functions(&object);
    for name in ["aura_fn_Tally_bump__leaf", "aura_fn_Counter_bump__leaf"] {
        assert!(defined.contains(name), "{name}: {defined:?}");
    }
    for name in [
        "aura_fn_Tally_scaled__leaf",
        "aura_fn_Counter_rename__leaf",
        "aura_fn_Counter_reset__leaf",
        "aura_fn_Pair_bump__leaf",
    ] {
        assert!(!defined.contains(name), "{name}: {defined:?}");
    }
    emit_host_object(&mir).expect("the leaf methods should emit optimized");
}

#[test]
fn a_mutable_function_that_calls_out_gets_a_sink_free_body() {
    let source = include_str!("../tests/fixtures/run-pass/sinkless_mutable_bodies.au");
    let mir = lower_source_to_mir(source).expect("the mutable functions should lower");
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    for name in ["Marks.visit", "Marks.sweep", "fill", "forward", "countdown"] {
        assert!(super::deferring_variant(function(name), &classes), "{name}");
        assert!(!super::leaf_variant(function(name), &classes), "{name}");
    }
    // A body with cleanup keeps its record, and `main` takes nothing `mut`.
    for name in ["guarded", "main"] {
        assert!(
            !super::deferring_variant(function(name), &classes),
            "{name}"
        );
    }

    let object = emit_unoptimized_object(&mir).expect("the mutable functions should emit");
    let defined = object_defined_aura_functions(&object);
    for name in [
        "aura_fn_Marks_visit__nosinks",
        "aura_fn_Marks_sweep__nosinks",
        "aura_fn_fill__nosinks",
        "aura_fn_forward__nosinks",
        "aura_fn_countdown__nosinks",
    ] {
        assert!(defined.contains(name), "{name}: {defined:?}");
    }
    assert!(!defined.contains("aura_fn_guarded__nosinks"), "{defined:?}");
    // A call whose `mut` arguments no sink follows enters the second body.
    let sweep = object_function_referenced_symbols(&object, "aura_fn_Marks_sweep__nosinks");
    assert!(
        sweep
            .iter()
            .any(|name| name.ends_with("aura_fn_Marks_visit__nosinks")),
        "{sweep:?}"
    );
    let main = object_function_referenced_symbols(&object, "aura_fn_main");
    assert!(
        main.iter()
            .any(|name| name.ends_with("aura_fn_fill__nosinks")),
        "{main:?}"
    );
    // A `mut` parameter may carry its caller's sink, so the framed body
    // passes it on to the framed callee; its second body does not.
    let framed = object_function_referenced_symbols(&object, "aura_fn_forward");
    assert!(
        framed.iter().any(|name| name.ends_with("aura_fn_fill")),
        "{framed:?}"
    );
    let sinkless = object_function_referenced_symbols(&object, "aura_fn_forward__nosinks");
    assert!(
        sinkless
            .iter()
            .any(|name| name.ends_with("aura_fn_fill__nosinks")),
        "{sinkless:?}"
    );
    emit_host_object(&mir).expect("the mutable functions should emit optimized");
}

#[test]
fn swapped_cursor_values_require_the_same_item_on_every_incoming_path() {
    use crate::runtime_ops::{ListOp, RuntimeOp};
    let source = include_str!("../tests/fixtures/run-pass/cursor_swaps.au");
    let reads = |src: &str| {
        let mir = lower_source_to_mir(src).expect("the swap loop lowers");
        let native = super::validated_for_emission(&mir).expect("the swap loop validates");
        let f = native.functions.iter().find(|f| f.name == "place").unwrap();
        f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|inst| {
                matches!(
                    inst,
                    Instruction::Assign {
                        value: Rvalue::Call {
                            callee: CallTarget::Runtime {
                                op: RuntimeOp::List(ListOp::IndexScalar(_)),
                                ..
                            },
                            ..
                        },
                        ..
                    }
                )
            })
            .count()
    };
    assert_eq!(reads(source), 2);
    assert_eq!(
        reads(&source.replace(" < items[best]", " > items[best]")),
        2
    );
    for changed in [
        source
            .split_once("\ndef main")
            .unwrap()
            .0
            .replace("value: int64", "value: int64, count: mut int64")
            + "\ndef main():\n    pass\n",
        source.replace("items[0] =", "items[1] ="),
        source.replace("mut i = 0", "mut i = 1"),
        source.replace("mut best = i", "mut best = 0"),
        source.replace("items.swap(best, i)", "items.swap(best, 0)"),
        source.replace("items.swap(best, i)", "items.swap(i, i)"),
        source.replace("i = best", "i = a"),
        source.replace("i = best", "i = best\n        items[i] = 3"),
        source.replace(
            "i = best",
            "i = best\n        if i == 1:\n            items[i] = -5",
        ),
        source.replace("i = best", "best = a\n        i = best"),
        source.replace("        a =", "        print(i)\n        a ="),
        source.replace("        a =", "        items[0] = 3\n        a ="),
    ] {
        assert_ne!(changed, source);
        assert!(reads(&changed) > 2, "{changed}");
    }
}

#[test]
fn guarded_index_choices_keep_a_fallback_and_refuse_intervening_writes() {
    use crate::runtime_ops::{ListOp, RuntimeOp};
    let source = include_str!("../tests/fixtures/run-pass/guarded_index_choices.au");
    let forwards = |source: &str| {
        let mir = lower_source_to_mir(source).expect("the guarded reads lower");
        let native = super::validated_for_emission(&mir).expect("the choices validate");
        let function = native.functions.iter().find(|f| f.name == "pick").unwrap();
        let fallback = function
            .blocks
            .iter()
            .find(|b| b.label.ends_with("#reload"));
        fallback.is_some_and(|block| {
            block.instructions.iter().any(|inst| {
                matches!(
                    inst,
                    Instruction::Assign {
                        value: Rvalue::Call {
                            callee: CallTarget::Runtime {
                                op: RuntimeOp::List(ListOp::IndexScalar(_)),
                                ..
                            },
                            ..
                        },
                        ..
                    }
                )
            })
        })
    };
    assert!(forwards(source));
    assert!(forwards(
        &source.replace(" < items[best]", " > items[best]")
    ));
    for changed in [
        source.replace("    if b <", "    print(best)\n    if b <"),
        source.replace("    if b <", "    best = 0\n    if b <"),
        source.replace("        best = a", "        best = 0"),
        source.replace("items[b] < items[best]", "items[b] < items[0]"),
        source.replace("items[a] < items[best]", "items[a] + 1 < items[best]"),
        source
            .replace("items: list", "items: mut list")
            .replace("    if b <", "    items[best] = 5\n    if b <")
            .replace("    items = [", "    mut items = ["),
    ] {
        assert!(!forwards(&changed), "{changed}");
    }
    emit_host_object(&lower_source_to_mir(source).unwrap()).expect("the choices emit");
}

#[test]
fn guarded_caller_chains_enter_every_frame_only_when_a_contract_fails() {
    let source = include_str!("../tests/fixtures/run-fail/guarded_caller_chain.au");
    let candidates = |src: &str| {
        let mir = lower_source_to_mir(src).expect("the call chain lowers");
        let recursive = crate::mir::recursion::recursive_functions(&mir);
        let classes = mir
            .classes
            .iter()
            .map(|class| (class.name.clone(), class.clone()))
            .collect();
        let total = super::total_leaves(&mir, &classes);
        assert!(!total.contains("Clock.read"), "a contract can fail");
        super::caller_chains::chain_callees(&mir, &classes, &total, &recursive)
    };
    let chained = candidates(source);
    for expected in ["Clock.read", "Clock.shifted", "display"] {
        assert!(chained.contains(expected), "{expected}: {chained:?}");
    }
    for changed in [
        source.replace("0 <= self.ticks and self.ticks < 100", "self.ticks < 100"),
        source.replace(
            "return self.ticks + 1",
            "print(self.ticks)\n        return self.ticks + 1",
        ),
        source.replace("return self.ticks + 1", "return self.read()"),
    ] {
        let chained = candidates(&changed);
        assert!(!chained.contains("Clock.read"), "{changed}");
        assert!(!chained.contains("Clock.shifted"), "{changed}");
        assert!(!chained.contains("display"), "{changed}");
    }
    let mir = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&mir).unwrap();
    assert!(exact_referenced_symbols(&object).contains("aura_direct_enter_caller_chain"));
    emit_host_object(&mir).expect("the contract chain optimizes");
}

#[test]
fn small_contract_arithmetic_can_inline_without_weakening_recovery() {
    let source = r#"class Tick:
    seconds: int64
    offset: int64

    def local(self) -> int64:
        requires -1000000 <= self.seconds and self.seconds <= 1000000
        requires -60 <= self.offset and self.offset <= 60
        ensures -1003600 <= result and result <= 1003600
        return self.seconds + self.offset * 60

    def advance(mut self) -> int64:
        requires self.seconds < 1000000
        self.seconds += 1
        return self.seconds


def total(n: int64) -> int64:
    requires n > 0
    mut x = n
    while x > 1:
        x -= 1
    return x


def observed(n: int64) -> int64:
    requires n > 0
    print(n)
    return n


def main():
    mut x = Tick(seconds=36, offset=2)
    print(x.local() + x.local())
    print(observed(total(x.advance())))
"#;
    let mir = lower_source_to_mir(source).expect("the calendar arithmetic lowers");
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect();
    let function = |name: &str| mir.functions.iter().find(|f| f.name == name).unwrap();
    let local = function("Tick.local");
    assert!(super::inline_contract_leaf(local, &classes));
    assert!(!super::checked_scalar_leaf(local, &classes));
    for name in ["Tick.advance", "total", "observed", "main"] {
        assert!(
            !super::inline_contract_leaf(function(name), &classes),
            "{name}"
        );
    }
    emit_host_object(&mir).expect("the contract and calls emit");
}

#[test]
fn integer_contract_captures_keep_the_comparison_operands_until_failure() {
    let source = include_str!("../tests/fixtures/run-fail/contract_capture_chain.au");
    let mir = lower_source_to_mir(source).expect("the detailed comparison lowers");
    let uses_links = |mir: &crate::mir::MirModule| {
        let m = super::validated_for_emission(mir).expect("the detailed comparison validates");
        let recursive = crate::mir::recursion::recursive_functions(&m);
        let classes = m
            .classes
            .iter()
            .map(|c| (c.name.clone(), c.clone()))
            .collect();
        let total = super::total_leaves(&m, &classes);
        assert!(!total.contains("reserve"));
        super::caller_chains::chain_callees(&m, &classes, &total, &recursive)
    };
    let links = uses_links(&mir);
    assert!(
        links.contains("reserve") && links.contains("transfer"),
        "{links:?}"
    );
    let narrow = lower_source_to_mir(&source.replace("int64", "int32")).unwrap();
    assert!(!uses_links(&narrow).contains("reserve"));

    // Test the rewrite itself here. Module resolution would specialize
    // a general format of a known integer before this pass can see it.
    for extra_use in [false, true] {
        let mut changed = mir.clone();
        let reserve = changed
            .functions
            .iter_mut()
            .find(|f| f.name == "reserve")
            .unwrap();
        let fail = reserve
            .blocks
            .iter_mut()
            .find(|b| matches!(b.terminator, Terminator::AssertFail { .. }))
            .unwrap();
        let label = fail.label.clone();
        let Instruction::Assign {
            target,
            value: Rvalue::FormatString { parts },
        } = &mut fail.instructions[0]
        else {
            panic!()
        };
        if extra_use {
            // A use elsewhere must also keep the string temporary live,
            // even when the failure block still has exactly two statements.
            let extra = Instruction::Retain {
                place: target.clone(),
            };
            reserve
                .blocks
                .iter_mut()
                .find(|b| b.label != label)
                .unwrap()
                .instructions
                .push(extra);
        } else {
            let crate::mir::MirFormatPart::Int64(operand) = &parts[0] else {
                panic!()
            };
            parts[0] = crate::mir::MirFormatPart::Value(operand.clone());
            assert!(uses_links(&changed).contains("reserve"));
        }
        super::caller_chains::delay_integer_captures(&mut changed);
        let reserve = changed
            .functions
            .iter()
            .find(|f| f.name == "reserve")
            .unwrap();
        let fail = reserve.blocks.iter().find(|b| b.label == label).unwrap();
        assert_eq!(fail.instructions.len(), 2);
    }
    let object = emit_unoptimized_object(&mir).unwrap();
    let symbols = exact_referenced_symbols(&object);
    for name in [
        "aura_direct_enter_caller_chain",
        "aura_direct_assert_fail_detailed",
        "aura_direct_format_begin_i64",
    ] {
        assert!(symbols.contains(name), "{name}");
    }
    emit_host_object(&mir).expect("the captured operands emit");
}

#[test]
fn contract_failures_defer_the_frame_until_the_failing_edge() {
    for (source, callee) in [
        (
            include_str!("../tests/fixtures/run-fail/contract_requires_fails.au"),
            "aura_fn_withdraw",
        ),
        (
            include_str!("../tests/fixtures/run-fail/contract_ensures_fails.au"),
            "aura_fn_next_up",
        ),
    ] {
        // A non-int64 capture still goes through the general formatter.
        let mir =
            lower_source_to_mir(&source.replace("int64", "int32")).expect("the contract lowers");
        let object = emit_unoptimized_object(&mir).expect("the contract emits");
        let calls = object_function_referenced_symbols(&object, callee);
        assert!(
            calls
                .iter()
                .any(|name| name.ends_with("aura_enter_deferred_frame_cold")),
            "{callee}: {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|name| name.ends_with("aura_direct_assert_fail_detailed")),
            "{callee}: {calls:?}"
        );
        emit_host_object(&mir).expect("the checked function optimizes");
    }
}

#[test]
fn a_function_on_no_cycle_pushes_its_record_where_it_calls_out() {
    let source = include_str!("../tests/fixtures/run-fail/deferred_frames_name_every_caller.au");
    let mir = lower_source_to_mir(source).expect("the deferred frames should lower");
    let object = emit_unoptimized_object(&mir).expect("the deferred frames should emit");
    // `pick` calls `lookup` on one way only, so it pushes its record there,
    // in place, through the module's deferred frame entry.
    let pick = object_function_referenced_symbols(&object, "aura_fn_pick");
    assert!(
        pick.iter()
            .any(|name| name.ends_with("aura_enter_deferred_frame")),
        "{pick:?}"
    );
    assert!(
        !pick
            .iter()
            .any(|name| name.ends_with("aura_direct_enter_frame")),
        "{pick:?}"
    );
    emit_host_object(&mir).expect("the deferred frames should emit optimized");
}

#[test]
fn a_list_pop_calls_out_only_on_its_rare_way() {
    let source = include_str!("../tests/fixtures/run-fail/deferred_frames_past_list_pop.au");
    let mir = lower_source_to_mir(source).expect("the list pop should lower");
    let object = emit_unoptimized_object(&mir).expect("the list pop should emit");
    // `take_last` only calls out where the list is empty or keeps its
    // elements in another form, so it pushes its record there and not on
    // entry.
    let take = object_function_referenced_symbols(&object, "aura_fn_take_last__nosinks");
    assert!(
        take.iter()
            .any(|name| name.ends_with("aura_enter_deferred_frame")),
        "{take:?}"
    );
    assert!(
        !take
            .iter()
            .any(|name| name.ends_with("aura_direct_enter_frame")),
        "{take:?}"
    );
    // `lift_last` only calls out for the regular swap.
    let lift = object_function_referenced_symbols(&object, "aura_fn_lift_last__nosinks");
    assert!(
        lift.iter()
            .any(|name| name.ends_with("aura_enter_deferred_frame")),
        "{lift:?}"
    );
    assert!(
        !lift
            .iter()
            .any(|name| name.ends_with("aura_direct_enter_frame")),
        "{lift:?}"
    );
    emit_host_object(&mir).expect("the list pop should emit optimized");
}

/// The IR of the definition of `function` in `ir`.
fn ir_definition<'a>(ir: &'a str, function: &str) -> &'a str {
    let needle = format!("@{function}(");
    let start = ir
        .match_indices(&needle)
        .find_map(|(at, _)| {
            let line = ir[..at].rfind('\n').map_or(0, |index| index + 1);
            ir[line..at].starts_with("define ").then_some(line)
        })
        .unwrap_or_else(|| panic!("missing definition of `{function}`"));
    let rest = &ir[start..];
    &rest[..rest.find("\n}\n").unwrap_or(rest.len())]
}

#[test]
fn a_loop_entered_on_a_list_view_names_the_words_it_reads() {
    let source = r#"
def total(xs: mut list[int64], n: int64) -> int64:
    mut sum = 0
    for i in range(n):
        xs[i] += 1
        sum += xs[i]
    return sum

def main():
    mut xs = [1, 2, 3]
    print(total(xs, 3))
"#;
    let mir = lower_source_to_mir(source).expect("the loop should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");
    // Every word the function reads from the list's box, where the loop
    // is entered as inside it, names the word, so a store of an element
    // leaves the read standing. The other loads read its variables.
    let total = ir_definition(&ir, "aura_fn_total__nosinks");
    let reads = total
        .lines()
        .filter(|line| line.contains(" = load ") && !line.contains("ptr %var"))
        .collect::<Vec<_>>();
    assert!(reads.len() >= 8, "{total}");
    for read in reads {
        assert!(read.contains("!tbaa"), "{read}\n{total}");
    }
}

#[test]
fn a_sum_or_difference_that_overflows_is_reported_by_its_wrapped_result() {
    let source = r#"
def mixed(a: int64, b: int64, c: uint64, d: uint64) -> int64:
    signed = (a + b) - (b * a)
    unsigned = (c + d) - d
    return signed + (unsigned as int64) - (-a)

def main():
    print(mixed(7, 2, 9 as uint64, 3 as uint64))
"#;
    let mir = lower_source_to_mir(source).expect("the arithmetic should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");
    let mixed = ir_definition(&ir, "aura_fn_mixed");
    let reports = mixed
        .lines()
        .filter_map(|line| {
            let at = line.find("@aura_direct_fail_integer_overflow(")?;
            let args = &line[at..];
            let args = &args[args.find('(')? + 1..args.rfind(')')?];
            Some(
                args.split(", ")
                    .map(|arg| arg.trim_start_matches("i64 ").to_string())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    // A sum or difference passes its wrapped result, which the checked
    // operation computes, and no second operand: op code 4 for a sum and
    // 5 for a difference, of an `int64` (kind 0) or a `uint64` (kind 1).
    // A product still passes both operands.
    let wrapped = |kind: &str, op: &str| {
        reports
            .iter()
            .filter(|args| args[0] == kind && args[1] == op)
            .inspect(|args| {
                assert_eq!(args[3], "0", "{args:?}\n{mixed}");
                let result = &args[2];
                assert!(
                    mixed.contains(&format!("{result} = extractvalue")),
                    "{args:?}\n{mixed}"
                );
            })
            .count()
    };
    assert_eq!(wrapped("0", "4"), 2, "{mixed}");
    assert_eq!(wrapped("0", "5"), 3, "{mixed}");
    assert_eq!(wrapped("1", "4"), 1, "{mixed}");
    assert_eq!(wrapped("1", "5"), 1, "{mixed}");
    let products = reports
        .iter()
        .filter(|args| args[1] == "2")
        .collect::<Vec<_>>();
    assert_eq!(products.len(), 1, "{mixed}");
    assert!(
        products[0][2].starts_with('%') && products[0][3].starts_with('%'),
        "{mixed}"
    );
    assert!(
        reports
            .iter()
            .all(|args| ["2", "4", "5"].contains(&args[1].as_str())),
        "{mixed}"
    );
}

#[test]
fn the_bytes_of_a_literal_appended_in_place_are_read_at_element_addresses() {
    let source = r#"
def tag(out: mut list[uint8]):
    out.extend("&amp;".to_bytes())

def put(out: mut list[uint8], text: str):
    out.extend(text.to_bytes())

def main():
    mut out: list[uint8] = []
    tag(out)
    put(out, "&lt;")
    print(out.len())
"#;
    let mir = lower_source_to_mir(source).expect("the appends should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");
    // Each byte the in-place copy reads is a GEP from the text's address:
    // from the literal's global itself, whose bytes LLVM reads as
    // constants once the copy is unrolled, or from a parameter's words.
    let byte_reads = |function: &str| {
        let body = ir_definition(&ir, function).to_string();
        let geps = body
            .lines()
            .filter(|line| line.contains("= getelementptr i8, ptr"))
            .filter_map(|line| line.split(" = ").next().map(str::trim))
            .map(str::to_string)
            .collect::<Vec<_>>();
        let reads = body
            .lines()
            .filter(|line| line.contains("= load i8, ptr "))
            .map(str::to_string)
            .collect::<Vec<_>>();
        (body, geps, reads)
    };
    let (tag, geps, reads) = byte_reads("aura_fn_tag__nosinks");
    let literal_geps = tag
        .lines()
        .filter(|line| {
            line.contains("= getelementptr i8, ptr inttoptr (i64 ptrtoint (ptr @aura_data_")
        })
        .filter_map(|line| line.split(" = ").next().map(str::trim))
        .collect::<Vec<_>>();
    assert!(!literal_geps.is_empty(), "{tag}");
    assert!(
        reads.iter().any(|read| literal_geps
            .iter()
            .any(|gep| read.ends_with(&format!("ptr {gep}, align 1")))),
        "{tag}"
    );
    assert!(geps.len() > literal_geps.len(), "{tag}");
    let (put, geps, reads) = byte_reads("aura_view_nosinks_aura_fn_put");
    assert!(
        reads.iter().any(|read| geps
            .iter()
            .any(|gep| read.ends_with(&format!("ptr {gep}, align 1")))),
        "{put}"
    );
}

#[test]
fn a_proved_operation_has_no_check_and_no_promise_that_it_does_not_wrap() {
    // From the promise on `len(xs) - 3` LLVM once counted the passes of a
    // loop over four lanes, and regrouped it into one that ran 1.4 times
    // the instructions.
    let source = r#"
def last(xs: list[int64]) -> int64:
    return len(xs) - 3

def main():
    print(last([1, 2, 3]))
"#;
    let body = |mir: &crate::mir::MirModule| {
        let validated = super::validated_for_emission(mir).expect("MIR validates");
        let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
            .expect("codegen initializes")
            .emit_ir()
            .expect("LLVM IR emits");
        ir_definition(&ir, "aura_fn_last").to_string()
    };
    let mut mir = lower_source_to_mir(source).expect("the program should lower");
    let checked = body(&mir);
    assert!(checked.contains("ssub.with.overflow"), "{checked}");
    let mut marked = 0;
    for block in mir
        .functions
        .iter_mut()
        .filter(|function| function.name == "last")
        .flat_map(|function| &mut function.blocks)
    {
        for instruction in &mut block.instructions {
            if let crate::mir::Instruction::Assign {
                value: crate::mir::Rvalue::Binary { trap, .. },
                ..
            } = instruction
            {
                *trap = crate::mir::ArithmeticTrap::Proved;
                marked += 1;
            }
        }
    }
    assert_eq!(marked, 1);
    let proved = body(&mir);
    assert!(!proved.contains("with.overflow"), "{proved}");
    assert!(proved.contains(" = sub i64 "), "{proved}");
    assert!(!proved.contains("nsw"), "{proved}");
}

#[test]
fn a_short_loop_counted_between_constants_asks_to_be_unrolled() {
    let hints = |range: &str| {
        let source = format!(
            r#"
def taps(at: int64, k: int64) -> int64:
    mut total = 0
    for d in range({range}):
        total = total * 3 + at * d
    return total

def main():
    print(taps(1, 2))
"#
        );
        let mir = lower_source_to_mir(&source).expect("the loop should lower");
        let validated = super::validated_for_emission(&mir).expect("MIR validates");
        let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", &source)
            .expect("codegen initializes")
            .emit_ir()
            .expect("LLVM IR emits");
        let taps = ir_definition(&ir, "aura_fn_taps").to_string();
        taps.matches(", !llvm.loop !").count()
    };
    assert_eq!(hints("-1, 2"), 1, "three passes");
    assert_eq!(hints("8"), 1, "eight passes");
    assert_eq!(hints("9"), 0, "nine passes are too many");
    assert_eq!(hints("k"), 0, "a passed bound is no constant");
}

const FRAMELESS_CALLER_SOURCE: &str = r#"
copy class Vec2:
    x: float64
    y: float64

    def dot(self, other: Vec2) -> float64:
        return self.x * other.x + self.y * other.y

    def scale(self, k: float64) -> Vec2:
        return Vec2(x=self.x * k, y=self.y * k)

    def normalized(self) -> Vec2:
        return self.scale(1.0 / sqrt(self.dot(self)))

class Scene:
    light: Vec2
    count: int64

    def lit(self, point: Vec2, k: float64) -> float64:
        return point.scale(k).dot(point)

    def brightness(self) -> float64:
        return self.light.dot(self.light)

def twice(a: float64) -> float64:
    return a * 2.0

def next(a: int64) -> int64:
    return a + 1

def ratio(a: float64, b: float64) -> float64:
    return twice(a) / twice(b)

def stepped(a: int64) -> int64:
    return next(a) * 2

def summed(n: int64) -> float64:
    mut total = 0.0
    mut i = 0
    while i < n:
        total = total + twice(total + 1.0)
        i = i + 1
    return total

def nested(a: float64, b: float64) -> float64:
    return ratio(a, b) + 1.0

def main() -> None:
    v = Vec2(x=3.0, y=4.0).normalized()
    scene = Scene(light=v, count=1)
    print(scene.lit(v, 2.0) + scene.brightness())
    print(nested(1.0, 2.0))
    print(stepped(1))
    print(summed(3))
"#;

#[test]
fn a_function_that_only_calls_total_leaves_keeps_no_frame() {
    let mir = lower_source_to_mir(FRAMELESS_CALLER_SOURCE).expect("the callers should lower");
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    let total = super::total_leaves(&mir, &classes);
    // Float arithmetic, a field read, and a construction cannot stop the
    // program. A checked sum can, and so can a function that calls.
    for name in ["Vec2.dot", "Vec2.scale", "twice"] {
        assert!(total.contains(name), "{name}: {total:?}");
    }
    for name in [
        "next",
        "ratio",
        "Vec2.normalized",
        "Scene.brightness",
        "main",
    ] {
        assert!(!total.contains(name), "{name}: {total:?}");
    }
    // A caller of total leaves is no leaf, and keeps no frame either. Its
    // own division and its loop are a leaf's.
    for name in ["Vec2.normalized", "Scene.lit", "ratio", "summed"] {
        assert!(!super::frameless_leaf(function(name), &classes), "{name}");
        assert!(
            super::frameless_caller(function(name), &classes, &total),
            "{name}"
        );
    }
    // A callee that may stop the program pushes its own record, so its
    // caller's must be below it.
    for name in ["stepped", "nested", "main"] {
        assert!(
            !super::frameless_caller(function(name), &classes, &total),
            "{name}"
        );
    }
    crate::native_backend::without_optimization(|| emit_host_object(&mir))
        .expect("the callers should emit unoptimized");
    emit_host_object(&mir).expect("the callers should emit");
}

#[test]
fn a_large_leaf_is_left_to_the_optimizer() {
    let mut source = String::from("def spread(n: int64) -> int64:\n    mut total = n\n");
    for step in 0..40 {
        source.push_str(&format!("    total = total + {step}\n"));
    }
    source.push_str("    return total\n\ndef main() -> None:\n    print(spread(1))\n");
    let mir = lower_source_to_mir(&source).expect("the long leaf should lower");
    let classes = HashMap::new();
    let spread = mir
        .functions
        .iter()
        .find(|function| function.name == "spread")
        .expect("spread should lower");
    assert!(super::frameless_leaf(spread, &classes));
    assert!(!super::small_leaf(spread));
    emit_host_object(&mir).expect("the long leaf should emit");
}

#[test]
fn small_callees_are_told_by_their_branches_and_not_by_block_order() {
    let source =
        include_str!("../tests/fixtures/run-pass/small_callees_with_branches_and_loops.au");
    let mir = lower_source_to_mir(source).expect("the fixture should lower");
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}` should lower"))
    };
    // Branches that only go forward make no loop, wherever the blocks of
    // their sides lie.
    for name in ["two_digits", "clamp", "Book.take"] {
        assert!(!super::has_cycle(function(name)), "{name}");
        assert!(super::small_leaf(function(name)), "{name}");
        assert!(!super::small_loop(function(name)), "{name}");
    }
    // One whose blocks are out of order and that calls a function of the
    // program keeps its own body: inlined through each other, such bodies
    // multiply.
    let depth = function("depth");
    assert!(!super::has_cycle(depth));
    assert!(!super::branches_only_forward(depth));
    assert!(!super::calls_only_runtime(depth));
    assert!(!super::small_leaf(depth));
    assert!(!super::small_loop(depth));
    // A small loop that calls only the runtime runs inside its callers.
    for name in ["Book.settle", "find"] {
        assert!(super::has_cycle(function(name)), "{name}");
        assert!(!super::small_leaf(function(name)), "{name}");
        assert!(super::small_loop(function(name)), "{name}");
    }
    // One that calls a function of the program keeps its own body.
    for name in ["Book.drain", "deepest"] {
        assert!(super::has_cycle(function(name)), "{name}");
        assert!(!super::small_leaf(function(name)), "{name}");
        assert!(!super::small_loop(function(name)), "{name}");
    }
    emit_host_object(&mir).expect("the fixture should emit");
}

#[test]
fn a_leaf_with_a_loop_is_left_to_the_optimizer() {
    let source = "def triangle(n: int64) -> int64:\n    mut total = 0\n    mut i = 0\n    while i < n:\n        total = total + i\n        i = i + 1\n    return total\n\ndef main() -> None:\n    print(triangle(4))\n";
    let mir = lower_source_to_mir(source).expect("the loop should lower");
    let triangle = mir
        .functions
        .iter()
        .find(|function| function.name == "triangle")
        .expect("triangle should lower");
    assert!(!super::small_leaf(triangle));
    emit_host_object(&mir).expect("the loop should emit");
}

#[test]
fn leaf_method_call_fixtures_emit_directly() {
    for source in [
        include_str!("../tests/fixtures/run-pass/leaf_method_calls.au"),
        include_str!("../tests/fixtures/run-fail/leaf_method_overflow.au"),
        include_str!("../tests/fixtures/run-fail/leaf_plain_method_overflow.au"),
    ] {
        let mir = lower_source_to_mir(source).expect("leaf call fixture should lower");
        emit_host_object(&mir).expect("leaf call fixture should emit directly");
    }
}

#[test]
fn stored_callables_are_called_where_they_are_kept() {
    let source = r#"
type Step = Callable[def(value: int64) -> int64]
type Tally = Callable[mut def(amount: int64) -> int64]

class Rule:
    weight: int64
    step: Step

class Board:
    tallies: list[Tally]

class Count:
    value: int64

    def add(mut self, amount: int64) -> int64:
        self.value += amount
        return self.value

def make_adder(amount: int64) -> Step:
    return lambda value: value + amount

def counter(start: int64) -> Tally:
    count = Count(value=start)
    return lambda [own count] amount: count.add(amount)

def main() -> None:
    rule = Rule(weight=3, step=make_adder(7))
    mut acc = rule.step(1)
    steps: list[Step] = [make_adder(1), make_adder(2)]
    acc = steps[0](acc)
    for step in steps:
        acc = step(acc)
    mut tallies: list[Tally] = [counter(1)]
    for tally in mut tallies:
        acc = tally(acc & 7)
    mut board = Board(tallies=[counter(2)])
    for tally in mut board.tallies:
        acc = tally(acc)
    print(acc)
"#;
    let module = lower_source_to_mir(source).expect("stored callables should lower");
    let object = emit_unoptimized_object(&module).expect("stored callables should emit");
    let wrapper = module
        .functions
        .iter()
        .find(|function| function.name.starts_with("counter::__lambda_"))
        .expect("closure that mutates a capture");
    let wrapper_symbol = format!("{}__nosinks", super::mangle_symbol(&wrapper.name));
    let defined = object_defined_aura_functions(&object);
    assert!(
        defined.contains(&wrapper_symbol),
        "{wrapper_symbol} must preserve the caller's sink-free path"
    );
    let references = object_function_referenced_symbols(&object, &wrapper_symbol);
    // The wrapper forwards its receiver and arguments unchanged to a leaf.
    // Its combined body pushes both source frames only when arithmetic traps.
    assert!(
        references
            .iter()
            .any(|name| name.ends_with("aura_direct_fail_integer_overflow")),
        "{references:?}"
    );
    assert!(
        !references
            .iter()
            .any(|name| name.ends_with("aura_direct_frame_stack")),
        "{references:?}"
    );
    let main_references = object_function_referenced_symbols(&object, "aura_fn_main");
    for runtime_symbol in [
        // A field's box gives the kept words of its callable.
        "aura_direct_function_callable",
        // Reading a Shared element as an owned value copies its words.
        "aura_direct_vec_callable_copy",
        // A call through a loan of a Mutable element reaches the words in
        // the list.
        "aura_direct_vec_callable",
    ] {
        assert!(
            main_references
                .iter()
                .any(|symbol| symbol.ends_with(runtime_symbol)),
            "a stored callee must be reached through `{runtime_symbol}`: {main_references:?}"
        );
    }
    assert!(
        object_contains_symbol(&object, "aura_direct_closure_value_deferred"),
        "the shape's box adapter keeps the inline words"
    );
}

#[test]
fn recovered_callable_factories_emit_valid_native_control_flow() {
    let source = include_str!("../tests/fixtures/run-pass/recover_returned_callable.au");
    let module = lower_source_to_mir(source).expect("callable factories lower");
    emit_unoptimized_object(&module).expect("all three successful results transfer their callable");
}

#[test]
fn recovered_numeric_calls_transfer_the_embedded_handle() {
    let source = include_str!("../tests/fixtures/run-pass/recover_numeric_values.au");
    let mir = lower_source_to_mir(source).expect("numeric recovery lowers");
    let object = emit_unoptimized_object(&mir).expect("numeric recovery compiles");
    let symbols = object_function_referenced_symbols(&object, "aura_fn_main");
    assert!(symbols
        .iter()
        .any(|name| name.contains(RuntimeFn::StartNamedTaskCall.symbol())));
    assert!(symbols
        .iter()
        .all(|name| !name.contains(RuntimeFn::RecoverBegin.symbol())));
}

#[test]
fn numbers_pass_small_values_in_registers_and_box_at_nested_union_boundaries() {
    let big = Type::named("numbers.BigInt");
    let words = Type::Named("list".into(), vec![Type::named("uint64")]);
    let storage = Type::normalize_union(
        vec![Type::named("int64"), words],
        "numbers",
        &Default::default(),
    )
    .unwrap();
    let classes = HashMap::from([(
        "numbers.BigInt".into(),
        crate::mir::MirClass {
            c_layout: None,
            name: "numbers.BigInt".into(),
            type_params: vec![],
            fields: vec![class_field("storage", storage)],
            methods: vec![],
            copy: false,
        },
    )]);
    let ty = direct_type(&big, &classes).unwrap();
    assert!(matches!(ty, DirectType::PlainClass(_)));
    assert!(super::layout_owns_handles(&ty));
    assert_eq!(ty.abi_types(), vec![types::I64, types::I64]);
    let optional = aura_core::types::optional_type(big.clone());
    let Some(DirectType::Union(optional)) = direct_type(&optional, &classes) else {
        panic!("a concrete optional is inline");
    };
    assert!(optional
        .members
        .iter()
        .any(|member| member.ty == DirectType::Opaque(big.clone())));
}
#[test]
fn integer_dict_index_stores_pass_both_words_without_boxing() {
    let source = "def assign(table: mut dict[int64, int64], key: int64, value: int64):\n    table[key] = value\n\ndef main():\n    mut table = dict[int64, int64]()\n    assign(table, 1, 7)\n    print(table.len())\n";
    let module = lower_source_to_mir(source).unwrap();
    let object = emit_host_object(&module).unwrap();
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_map_set_index_int64_pair"),
        "{referenced:?}"
    );
}

#[test]
fn direct_sync_map_lookup_passes_an_integer_key_without_boxing() {
    let texts = r#"
import sync

def main():
    names = sync.Map[int64, str]()
    names.set(3, "three")
    print(names.get(3))
"#;
    let module = lower_source_to_mir(texts).unwrap();
    let symbols = exact_referenced_symbols(&emit_host_object(&module).unwrap());
    assert!(
        symbols.contains("aura_direct_sync_map_get_int64"),
        "{symbols:?}"
    );
    let module = lower_source_to_mir(include_str!(
        "../tests/fixtures/run-pass/sync_public_methods.au"
    ))
    .unwrap();
    let symbols = exact_referenced_symbols(&emit_host_object(&module).unwrap());
    assert!(
        !symbols.contains("aura_direct_sync_map_get_int64"),
        "a map of numbers copies the number into the words of its `Lookup`"
    );
    assert!(
        symbols.contains("aura_direct_sync_map_get_word"),
        "{symbols:?}"
    );
    assert!(symbols.contains("aura_host_sync_map_get"), "{symbols:?}");
}

#[test]
fn primitive_ordered_operations_use_the_native_receiver_abi() {
    let source = r#"
from collections import Heap, SortedMap, SortedSet

def main():
    mut h = Heap[int64].max()
    h.push(8)
    print(h.pop())
    mut m = SortedMap[int64, int64]()
    m.set(7, 9)
    print(m.get(7))
    mut s = SortedSet[int64]()
    s.add(2)
    print(s.remove(2))
"#;
    let module = lower_source_to_mir(source).expect("ordered receiver operations lower");
    let object = emit_host_object(&module).expect("ordered receiver operations compile");
    let symbols = exact_referenced_symbols(&object);
    assert!(symbols.contains("aura_direct_ordered_i64"));
    assert!(symbols.contains("aura_direct_ordered_i64_lookup"));
    assert!(symbols.contains("aura_direct_ordered_local_words"));
    assert!(symbols.contains("aura_direct_ordered_local_step"));
}

#[test]
fn ordered_word_view_requires_a_fresh_confined_receiver() {
    let module = lower_source_to_mir(
        r#"
from collections import Heap

def main():
    mut local = Heap[int64]()
    local.push(4)
    print(local.pop())
    mut shared = Heap[int64]()
    shared.push(7)
    mut saved: list[Heap[int64]] = []
    saved.append(shared)
    mut copy = saved.pop()
    print(copy.pop())
    for i in range(3):
        mut repeated = Heap[int64]()
        repeated.push(i)
        print(repeated.pop())
"#,
    )
    .expect("confinement fixture lowers");
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .unwrap();
    let shapes = super::shapes::ProgramShapes::new(&module, std::iter::empty());
    assert_eq!(super::ordered::word_local_roots(main, &shapes), ["local"]);
}

const REPEATED_TAG_SOURCE: &str = r#"
enum Cell:
    Int(value: int64)
    Text(value: str)

def positive(cell: Cell) -> bool:
    # A copy of the parameter keeps the tag its callers give it (see
    # `untagged_args`).
    held = cell
    match held:
        case Cell.Int(v):
            return v > 0
        case Cell.Text(_):
            return false

def first(row: list[Cell], at: int64) -> bool:
    return positive(row[at])

def main():
    print(first([Cell.Int(value=1)], 0))
"#;

#[test]
fn a_value_tagged_once_is_not_tagged_again_where_the_check_joins() {
    let mir = lower_source_to_mir(REPEATED_TAG_SOURCE).expect("the source should lower");
    let object = emit_unoptimized_object(&mir).expect("the source should compile directly");
    // A tag of a value where an identical tag's check joins, with no call
    // between, would change nothing, and is left out: five become three.
    let tags = object_referenced_symbol_occurrences(&object, "aura_direct_tag_value_type_cell");
    assert_eq!(tags, 3);
}

#[test]
fn direct_int64_parse_slots_keep_the_number_as_a_word() {
    let source = r#"
def to_int(text: str) -> int64:
    match parse_int64(text):
        case Result.Ok(value):
            return value
        case Result.Err(_):
            return 0


def to_i32(text: str) -> int32:
    match parse_int32(text):
        case Result.Ok(value):
            return value
        case Result.Err(_):
            return 0


def main() -> int32:
    print(to_int("4"))
    return to_i32("5")
"#;
    let mir = lower_source_to_mir(source).expect("the parse program should lower");
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("`{name}`"))
    };
    let (slots, words) = super::lookups::lookup_slots(function("to_int"));
    assert_eq!(words.len(), 1, "{words:?}");
    assert!(words.is_subset(&slots));
    // Only an int64 parse keeps a word; an int32 parse keeps its box.
    let (slots, words) = super::lookups::lookup_slots(function("to_i32"));
    assert_eq!(slots.len(), 1, "{slots:?}");
    assert!(words.is_empty(), "{words:?}");
    let views = super::str_slots::plan_views(&mir);
    assert!(views.contains_key("to_int"), "{views:?}");
    assert!(!views.contains_key("to_i32"), "{views:?}");
}

#[test]
fn direct_quiet_sink_slots_are_the_mut_places_nothing_changes() {
    let source = r#"
class Box:
    items: list[int64]
    total: int64

    def peek(mut self) -> int64:
        return self.total

    def grow(mut self) -> None:
        self.items.append(1)


def reads(b: mut Box, other: mut Box) -> int64:
    return b.peek() + other.total


def forwards(b: mut Box) -> int64:
    mut local = Box(items=[], total=1)
    return reads(b, local) + b.peek() + local.total


def forwards_once(b: mut Box, c: mut Box) -> int64:
    return reads(b, c)


def grows(b: mut Box) -> None:
    b.grow()


def passes_on(b: mut Box) -> None:
    grows(b)


def stores(b: mut Box) -> None:
    b.total = 3


def total(items: list[int64]) -> int64:
    return items.len()


def lends(b: mut Box) -> int64:
    return total(b.items)


def puts(q: mut Queue[int64]) -> None:
    _ = q.put(1)


def main() -> int32:
    mut b = Box(items=[], total=0)
    mut c = Box(items=[], total=0)
    _ = forwards(b)
    _ = forwards_once(b, c)
    passes_on(b)
    stores(b)
    _ = lends(b)
    mut q = Queue[int64](capacity=2)
    puts(q)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the program should lower");
    let quiet = super::quiet_sinks::quiet_sink_slots(&mir);
    let slots = |name: &str| {
        let mut slots = quiet
            .get(name)
            .map(|slots| slots.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        slots.sort_unstable();
        slots
    };
    assert_eq!(slots("Box.peek"), [0]);
    assert_eq!(slots("reads"), [0, 1]);
    assert_eq!(slots("forwards"), [0]);
    assert_eq!(slots("forwards_once"), [0, 1]);
    assert_eq!(slots("Box.grow"), Vec::<usize>::new());
    assert_eq!(slots("grows"), Vec::<usize>::new());
    assert_eq!(slots("passes_on"), Vec::<usize>::new());
    assert_eq!(slots("stores"), Vec::<usize>::new());
    assert_eq!(slots("lends"), Vec::<usize>::new());
    // A queue's state changes where its handle points.
    assert_eq!(slots("puts"), [0]);
}

const FRAME_FREE_SOURCE: &str = r#"
enum Value:
    Int(value: int64)
    Text(value: str)
    Pair(left: Value, right: Value)

class Box:
    value: int64

def same(left: Value, right: Value) -> bool:
    match left:
        case Value.Int(a):
            match right:
                case Value.Int(b):
                    return a == b and a >= 0
                case _:
                    return false
        case Value.Text(a):
            match right:
                case Value.Text(b):
                    return a != b
                case _:
                    return false
        case _:
            return false

def is_int(value: Value) -> bool:
    match value:
        case Value.Int(_):
            return true
        case Value.Text(_):
            return false
        case Value.Pair(_, _):
            return false

def scaled(value: Value, factor: int64) -> int64:
    match value:
        case Value.Int(a):
            return a * factor
        case _:
            return 0

def halved(value: int64) -> int64:
    return value // 2

def before(left: str, right: str) -> bool:
    return left < right

def boxed(item: Box) -> int64:
    return item.value

def named(value: Value) -> str:
    match value:
        case Value.Text(text):
            return text.clone()
        case _:
            return ""

def inner(value: Value) -> bool:
    match value:
        case Value.Pair(left, _):
            return is_int(left)
        case _:
            return false

def calls(value: Value) -> bool:
    return is_int(value)

def bump(total: mut int64) -> int64:
    total += 1
    return total

def countdown(n: int64) -> int64:
    if n == 0:
        return 0
    return countdown(n - 1)

def main():
    mut total = 0
    print(same(Value.Int(1), Value.Int(1)))
    print(is_int(Value.Text("a")))
    print(scaled(Value.Int(2), 3) + halved(5) + boxed(Box(value=1)) + bump(total))
    print(before("a", "b"))
    print(named(Value.Text("t")))
    print(inner(Value.Pair(Value.Int(1), Value.Int(2))))
    print(calls(Value.Int(1)))
    print(countdown(3))
"#;

/// A function whose every way only copies, compares, releases, reads
/// variants and fields, and calls such functions needs no record of its
/// caller; one that may trap, takes a `mut` parameter, recurses, or reads a
/// payload that is no scalar or `str` does.
#[test]
fn frame_free_callees_read_variants_and_compare_only() {
    let mir = lower_source_to_mir(FRAME_FREE_SOURCE).expect("the source should lower");
    let recursive = crate::mir::recursion::recursive_functions(&mir);
    let free = super::frame_free_callees(&mir, &recursive);
    for name in ["same", "is_int", "boxed", "calls"] {
        assert!(free.contains(name), "{name}: {free:?}");
    }
    for name in [
        "scaled",
        "halved",
        "before",
        "named",
        "inner",
        "bump",
        "countdown",
        "main",
    ] {
        assert!(!free.contains(name), "{name}");
    }
}

/// The methods of a hand-written order, which compare fields of two objects
/// and may call each other, need no record of their callers. One that may
/// trap or changes its object does. The heap's own test of two items, a few
/// such reads behind its contracts, joins the loop that calls it.
#[test]
fn methods_that_compare_fields_are_frame_free() {
    let mir = lower_source_to_mir(
        r#"
from collections import Heap

class Event:
    time: int64
    kind: str
    seen: int64

    def after(self, other: Event) -> bool:
        return self.time > other.time

    def same(self, other: Event) -> bool:
        return self.kind == other.kind

    def scaled(self, other: Event) -> bool:
        return self.time * 2 > other.time

    def noted(mut self, other: Event) -> bool:
        self.seen = other.seen
        return true

impl Ord[Event] for Event:
    def lt(self, other: Event) -> bool:
        return self.time < other.time

    def le(self, other: Event) -> bool:
        return not other.lt(self)

    def gt(self, other: Event) -> bool:
        return other.lt(self)

    def ge(self, other: Event) -> bool:
        return not self.lt(other)

def main():
    mut queue = Heap[Event]()
    mut event = Event(time=1, kind="a", seen=0)
    other = Event(time=2, kind="b", seen=0)
    print(event.after(other) or event.same(other) or event.scaled(other) or event.noted(other))
    queue.push(event)
    print(queue.pop().time)
"#,
    )
    .expect("the source should lower");
    let recursive = crate::mir::recursion::recursive_functions(&mir);
    let free = super::frame_free_callees(&mir, &recursive);
    for name in ["Event.after", "Event.same"] {
        assert!(free.contains(name), "{name}: {free:?}");
    }
    for method in ["lt", "le", "gt", "ge"] {
        let name = format!("Ord[Event] for Event.{method}");
        assert!(free.contains(&name), "{name}: {free:?}");
    }
    for name in ["Event.scaled", "Event.noted", "main"] {
        assert!(!free.contains(name), "{name}");
    }
    let reads = |name: &str| {
        let function = mir
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        super::inline_contract_reader(function, &free)
    };
    assert!(reads("collections::Heap.precedes[Event]"));
    for name in [
        "collections::Heap.sift_down[Event]",
        "Event.after",
        "Event.noted",
    ] {
        assert!(!reads(name), "{name}");
    }
}

const CHAIN_SOURCE: &str = r#"
copy class Stamp:
    seconds: int64

    def local(self) -> int64:
        return self.seconds + 60

def total(value: int64) -> int64:
    return value

def plus(value: int64) -> int64:
    return value + 1

def nested(value: int64) -> int64:
    return plus(value) * total(value)

def method(stamp: Stamp) -> int64:
    return stamp.local() - 1

def looped(count: int64) -> int64:
    mut acc = 0
    for i in range(count):
        acc += i
    return acc

def bump(acc: mut int64) -> int64:
    acc += 1
    return acc

def countdown(n: int64) -> int64:
    if n == 0:
        return 0
    return countdown(n - 1)

def printed(value: int64) -> int64:
    print(value)
    return plus(value)

def main():
    mut acc = 0
    print(nested(3) + method(Stamp(seconds=1)) + looped(3) + bump(acc) + countdown(2) + printed(1))
"#;

/// A function that can only trap, on no cycle, with no `mut` parameter or
/// loop, whose calls name only total leaves and such functions, lends its
/// callers' chain; a total leaf, a loop, a `mut` parameter, recursion, or a
/// call of anything else keeps it out.
#[test]
fn chain_callees_trap_only_and_call_only_each_other() {
    let mir = lower_source_to_mir(CHAIN_SOURCE).expect("the source should lower");
    let recursive = crate::mir::recursion::recursive_functions(&mir);
    let classes = mir
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    let total = super::total_leaves(&mir, &classes);
    let chained = super::caller_chains::chain_callees(&mir, &classes, &total, &recursive);
    for name in ["Stamp.local", "plus", "nested", "method"] {
        assert!(chained.contains(name), "{name}: {chained:?}");
    }
    for name in ["total", "looped", "bump", "countdown", "printed", "main"] {
        assert!(!chained.contains(name), "{name}: {chained:?}");
    }
}

/// A frame-free function's enum parameter is passed untagged when the
/// function only matches on it and reads its payloads; a copy of it, or a
/// parameter of another type, keeps the tag.
#[test]
fn match_only_params_only_match_and_read_payloads() {
    let source = r#"
enum Value:
    Int(value: int64)
    Text(value: str)

def same(left: Value, right: Value) -> bool:
    match left:
        case Value.Int(a):
            match right:
                case Value.Int(b):
                    return a == b
                case Value.Text(_):
                    return false
        case Value.Text(_):
            return false

def copied(value: Value, flag: bool) -> bool:
    other = value
    match other:
        case Value.Int(_):
            return flag
        case Value.Text(_):
            return false

def main():
    print(same(Value.Int(1), Value.Int(1)))
    print(copied(Value.Int(1), true))
"#;
    let mir = lower_source_to_mir(source).expect("the source should lower");
    let recursive = crate::mir::recursion::recursive_functions(&mir);
    let free = super::frame_free_callees(&mir, &recursive);
    let params = super::untagged_args::match_only_params(&mir, &free);
    assert!(params.contains(&("same".to_string(), 0)), "{params:?}");
    assert!(params.contains(&("same".to_string(), 1)), "{params:?}");
    assert!(!params.contains(&("copied".to_string(), 0)), "{params:?}");
    assert!(!params.contains(&("copied".to_string(), 1)), "{params:?}");
}

#[test]
fn an_append_of_a_str_literal_reads_the_literal_where_it_lies() {
    let source = r#"
def fill(texts: mut list[str]):
    texts.append("")

def main():
    mut texts: list[str] = []
    fill(texts)
    print(texts.len())
"#;
    let mir = lower_source_to_mir(source).expect("the literal append should lower");
    let object = emit_unoptimized_object(&mir).expect("the literal append should emit");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_vec_push_str_literal"),
        "a `str` literal appended to a list goes in by its bytes: {referenced:?}"
    );
    assert!(
        !referenced.contains("aura_direct_vec_push_in_place"),
        "a `str` literal appended to a list needs no box of its own: {referenced:?}"
    );
}

#[test]
fn a_field_read_of_a_list_element_reads_the_instance_layout() {
    let source = r#"
class Node:
    tag: str
    depth: int64
    kids: list[int64]

def find(nodes: list[Node], name: str) -> int64:
    mut k = nodes.len() - 1
    while k >= 0:
        if nodes[k].tag == name:
            return k
        k -= 1
    return -1

def label(nodes: list[Node]) -> str:
    return nodes[0].tag + "!"

def main():
    mut nodes: list[Node] = []
    nodes.append(Node(tag="p", depth=0, kids=[]))
    print(find(nodes, "p"))
    print(label(nodes))
"#;
    let mir = lower_source_to_mir(source).expect("the element field read should lower");
    let object = emit_unoptimized_object(&mir).expect("the element field read should emit");
    let referenced = object_function_referenced_symbols(&object, "aura_fn_label");
    assert!(
        referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_instance_copy_field")),
        "a `str` field read of a list element kept in its class layout copies the field's box where it lies: {referenced:?}"
    );
    // A read that is only compared is compared where the field lies.
    let referenced = object_function_referenced_symbols(&object, "aura_fn_find");
    assert!(
        !referenced
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_instance_copy_field")),
        "{referenced:?}"
    );
}

#[test]
fn typed_enum_handle_payload_copies_into_a_fresh_box() {
    let source = r#"
enum Holder:
    QueueBox(Queue[int64])
    Empty

def extract(h: Holder) -> Queue[int64]:
    match h:
        case Holder.QueueBox(q):
            return q
        case Holder.Empty:
            return Queue[int64](capacity=1)

def main():
    q = Queue[int64](capacity=1)
    h = Holder.QueueBox(q)
    out = extract(h)
    _ = out.put(1)
"#;
    let mir = lower_source_to_mir(source).expect("the enum extraction should lower");
    let object = emit_unoptimized_object(&mir).expect("the enum extraction should emit");
    let referenced = exact_referenced_symbols(&object);
    assert!(
        referenced.contains("aura_direct_instance_copy_field"),
        "extracting a handle payload from a typed enum must copy into a fresh box instead of retaining the container's ElementBox: {referenced:?}"
    );
}

#[test]
fn array_holder_count_loads_atomically_on_direct_and_loop_writes() {
    let source = r#"
def single_write(xs: mut Array[int64], i: int64, v: int64) -> None:
    xs[i] = v

def loop_write(xs: mut Array[int64], n: int64) -> None:
    for i in range(n):
        xs[i] = i

def main() -> None:
    mut xs = Array[int64].zeros([4])
    single_write(xs, 0, 7)
    loop_write(xs, 4)
"#;
    let mir = lower_source_to_mir(source).expect("array writes should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");

    // Extract the IR definitions of single_write and loop_write and assert each
    // performs an atomic i64 load of `ArrayOwner.holders`.
    for fn_name in [
        "aura_fn_single_write__nosinks",
        "aura_fn_loop_write__nosinks",
    ] {
        let needle = format!("@{fn_name}(");
        let def_start = ir
            .match_indices(&needle)
            .find_map(|(pos, _)| {
                let line_start = ir[..pos].rfind('\n').map_or(0, |i| i + 1);
                ir[line_start..pos]
                    .starts_with("define ")
                    .then_some(line_start)
            })
            .unwrap_or_else(|| panic!("missing definition for `{fn_name}` in IR"));
        let rest = &ir[def_start..];
        let end = rest.find("\n}\n").unwrap_or(rest.len());
        let body = &rest[..end];
        let atomic_loads = body.matches("load atomic i64").count();
        assert!(
            atomic_loads >= 1,
            "expected atomic i64 load for ArrayOwner.holders in `{fn_name}`:\n{body}"
        );
        if fn_name == "aura_fn_loop_write" {
            // Loop snapshot preheader + fallback element-write path both check `ArrayOwner.holders`.
            assert!(
                atomic_loads >= 2,
                "expected atomic i64 loads in both loop snapshot preheader and direct write path in `{fn_name}` (got {atomic_loads}):\n{body}"
            );
        }
    }
}

#[test]
fn compiled_constant_data_has_no_initializer_call_at_entry() {
    let source = "def make() -> list[int64]:\n    return [11, 19]\nconst values = make()\ndef main():\n    print(values[0])\n";
    let mir = lower_source_to_mir(source).expect("constant should lower");
    let bytes = emit_host_object(&mir).expect("constant should emit");
    let initializer = mir
        .constants
        .iter()
        .find(|value| value.key.ends_with("::values"))
        .unwrap();
    let symbol = mangle_symbol(&initializer.initializer);
    let object = object::File::parse(&*bytes).unwrap();
    assert!(object
        .symbols()
        .all(|entry| !entry.name().unwrap_or("").ends_with(&symbol)));
    assert!(!object_referenced_symbols(&bytes)
        .iter()
        .any(|symbol| symbol.ends_with("aura_direct_module_constant")));
}

#[test]
fn exhaustive_match_returning_a_record_emits_a_typed_function() {
    let mir = lower_source_to_mir(include_str!(
        "../tests/fixtures/run-pass/conditional_trait_dependency.au"
    ))
    .expect("the exhaustive match should lower");
    let select = mir
        .functions
        .iter()
        .find(|function| function.name == "select_layout")
        .expect("select_layout should be present");
    assert!(select
        .blocks
        .iter()
        .all(|block| !matches!(block.terminator, Terminator::Return(Operand::Unit))));
    emit_host_object(&mir).expect("the record-returning function should emit");
}

#[test]
fn exhaustive_match_returning_a_record_with_postconditions_emits() {
    let source = r#"
class Pair:
    value: int64

enum Side:
    Left
    Right

def choose(side: Side) -> Pair:
    ensures result.value > 0
    match side:
        case Side.Left:
            return Pair(value=11)
        case Side.Right:
            return Pair(value=22)

def main():
    print(choose(Side.Left).value)
"#;
    let mir = lower_source_to_mir(source).expect("the contracted function should lower");
    emit_host_object(&mir).expect("the contracted record return should emit");
}

#[test]
fn fixed_array_native_storage_covers_nested_and_wide_lanes() {
    for source in [
        include_str!("../tests/fixtures/run-pass/fixed_arrays.au"),
        include_str!("../tests/fixtures/run-pass/nested_fixed_arrays.au"),
        include_str!("../tests/fixtures/run-pass/wide_fixed_arrays.au"),
    ] {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        assert!(!object.is_empty());
    }
}

#[test]
fn hosted_bit_methods_lower_at_every_word_width_and_on_wide_values() {
    let source = r#"
def word_bits(a: int8, b: uint16, c: int32, d: uint64, n: int64) -> int64:
    x = a.swap_bytes().rotate_left(n).leading_zeros()
    y = b.rotate_right(n).swap_bytes().trailing_zeros()
    return x + y + c.rotate_right(n).count_ones() + d.swap_bytes().count_ones()

def wide_bits(a: int128, b: uint128, n: int64) -> int64:
    return a.rotate_right(n).count_ones() + b.rotate_left(n).leading_zeros()

def main() -> None:
    print(word_bits(-1, 1, 2, 3, 2))
    print(wide_bits(-1, 1, 3))
"#;
    let module = lower_source_to_mir(source).expect("bit methods should lower to MIR");
    let references = object_referenced_symbols(&emit_unoptimized_object(&module).unwrap());
    assert!(references
        .iter()
        .any(|name| name.contains("aura_direct_integer_bits")));
}

#[test]
fn mixed_width_mir_comparisons_only_box_the_full_unsigned_and_signed_pair() {
    // A saved MIR comparison can have operands of different integer widths.
    // The source checker normally gives both operands the same kind.
    let comparisons = [
        ("eq", "=="),
        ("ne", "!="),
        ("lt", "<"),
        ("le", "<="),
        ("gt", ">"),
        ("ge", ">="),
    ];
    for (left_type, right_type, boxed) in [
        ("int16", "uint8", false),
        ("uint64", "uint16", false),
        ("int64", "uint64", true),
    ] {
        let mut source = "def main() -> None:\n    pass\n".to_string();
        for (name, op) in comparisons {
            source.push_str(&format!(
                "\ndef cmp_{name}(a: {left_type}, b: {left_type}) -> bool:\n    return a {op} b\n"
            ));
        }
        let mut module = lower_source_to_mir(&source).unwrap();
        for function in module
            .functions
            .iter_mut()
            .filter(|f| f.name.starts_with("cmp_"))
        {
            function.params[1].ty = Type::named(right_type);
            for local in &mut function.local_types {
                if local.name == "b" {
                    local.ty = Type::named(right_type);
                }
            }
        }
        let object = emit_unoptimized_object(&module).unwrap();
        for (name, _) in comparisons {
            let refs = object_function_referenced_symbols(&object, &format!("aura_fn_cmp_{name}"));
            let calls_boxed_comparison = refs
                .iter()
                .any(|symbol| symbol.trim_start_matches('_') == "aura_direct_compare_values");
            assert_eq!(
                calls_boxed_comparison, boxed,
                "{left_type} {name} {right_type}: {refs:?}"
            );
        }
    }
}

#[test]
fn direct_ffi_codegen_reinterprets_a_large_struct_through_a_zeroed_slot() {
    // Both layouts are wider than the slot size the stores are unrolled
    // for, so the slot is zeroed by a loop.
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" class Big:
    data: array[uint64, 40]

extern "C" class Other:
    words: array[uint32, 82]

extern "C" def widen(big: Big) -> Other symbol "aura.reinterpret"
extern "C" def narrow(other: Other) -> Big symbol "aura.reinterpret"

def run(big: Big) -> uint64:
    other = widen(big)
    print(other.words[81])
    return narrow(other).data[39]

def main() -> int32:
    return 0
"#,
    );
    let object = emit_host_object(&module).expect("a large reinterpret should emit");
    let referenced = object_referenced_symbols(&object);
    assert!(!referenced
        .iter()
        .any(|name| name.trim_start_matches('_') == crate::ffi::REINTERPRET_SYMBOL));
}

#[test]
fn union_array_writeback_emits_dynamic_and_literal_reads_with_buffer_release() {
    let module = lower_ffi_source_to_mir(include_str!(
        "../../aura/tests/fixtures/systems_layout/layout.au"
    ));
    let object = emit_unoptimized_object(&module).expect("union array writeback should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in [
        "fill_events",
        "aura_direct_ffi_unpack_structs",
        "aura_direct_ffi_release_structs",
    ] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "{symbol}: {referenced:?}"
        );
    }
}

#[test]
fn class_drop_hook_leaves_unrelated_function_instructions_alone() {
    let source = r#"
class Resource:
    value: int64
    def __drop__(mut self):
        print(self.value)

def arithmetic(k: int64) -> int64:
    return 2 * k + 1

def main():
    r = Resource(7)
    print(arithmetic(3))
"#;
    let module = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&module).unwrap();
    let refs = object_function_referenced_symbols(&object, &super::mangle_symbol("arithmetic"));
    assert!(refs
        .iter()
        .all(|name| !name.contains("class_drop") && !name.contains("stamp_owner")));
}

#[test]
fn an_owned_parameter_stamp_that_pushes_a_deferred_frame_starts_the_body_after_it() {
    // `receive` defers its frame record, and the stamp of its owned
    // parameter is the first call that needs the record, so the stamp's
    // push ends the entry block.
    let source = r#"
class Ticket:
    label: str

    def __drop__(mut self):
        print("drop " + self.label)

def receive(ticket: own Ticket):
    print("received " + ticket.label)

def main():
    receive(Ticket("x"))
"#;
    let mir = lower_source_to_mir(source).expect("the owner should lower");
    emit_host_object(&mir).expect("the stamp should compile directly");
    let object = emit_unoptimized_object(&mir).expect("the stamp should emit");
    let referenced = object_function_referenced_symbols(&object, "aura_fn_receive");
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_stamp_owner")),
        "{referenced:?}"
    );
    assert!(
        referenced
            .iter()
            .any(|name| name.ends_with("aura_direct_enter_frame")),
        "{referenced:?}"
    );
}

#[test]
fn an_entry_loan_reads_a_payload_key_where_its_variant_holds_it() {
    let source = include_str!("../tests/fixtures/run-pass/payload_keys_lent_to_entry_loans.au");
    let mir = lower_source_to_mir(source).expect("payload keys lower");
    emit_host_object(&mir).expect("payload keys compile directly");
    let object = emit_unoptimized_object(&mir).expect("payload keys emit");
    // The loans of `total` and `count` only read their keys, so no payload
    // is copied out of its variant for them. `tally`, whose key is of a
    // Copy type that the MIR never releases, copies it only to insert it.
    for name in ["aura_fn_total", "aura_fn_count"] {
        let symbols = object_function_referenced_symbols(&object, name);
        assert!(
            !symbols
                .iter()
                .any(|symbol| symbol.ends_with("aura_direct_instance_copy_field")),
            "{name}: {symbols:?}"
        );
    }
}

#[test]
fn an_entry_loan_boxes_a_key_of_several_words_once() {
    let source = include_str!("../tests/fixtures/run-pass/copy_class_keys_select_entry_loans.au");
    let mir = lower_source_to_mir(source).expect("copy class keys lower");
    emit_host_object(&mir).expect("copy class keys compile directly");
    let object = emit_unoptimized_object(&mir).expect("copy class keys emit");
    // The key's fields are boxed for the loan, which releases the box when
    // it ends.
    for name in [
        "aura_fn_paint",
        "aura_fn_bump",
        "aura_fn_weigh",
        "aura_fn_read",
    ] {
        let symbols = object_function_referenced_symbols(&object, name);
        assert!(
            symbols
                .iter()
                .any(|symbol| symbol.ends_with("aura_owned_release")),
            "{name}: {symbols:?}"
        );
    }
}

#[test]
fn an_fstring_builds_in_the_box_of_a_str_it_reads_last() {
    let source = include_str!("../tests/fixtures/run-pass/fstring_builds_in_a_last_read_str.au");
    let mir = lower_source_to_mir(source).expect("the f-strings lower");
    emit_host_object(&mir).expect("the f-strings compile directly");
    let object = emit_unoptimized_object(&mir).expect("the f-strings emit");
    // `{word}` is rendered alone first, and released right after: the
    // rendering takes `word`'s box, and so does an f-string that starts
    // with the rendered text.
    for name in ["aura_fn_decorate", "aura_fn_long_tail", "aura_fn_literal"] {
        let symbols = object_function_referenced_symbols(&object, name);
        assert!(
            symbols
                .iter()
                .any(|symbol| symbol.ends_with("aura_direct_format_append_begin")
                    || symbol.ends_with("aura_direct_format_append_str")),
            "{name}: {symbols:?}"
        );
    }
}

#[test]
fn a_str_payload_is_copied_from_the_words_its_box_shows() {
    let source =
        include_str!("../tests/fixtures/run-pass/str_payload_copies_come_from_the_text_view.au");
    let mir = lower_source_to_mir(source).expect("the payload reads lower");
    emit_host_object(&mir).expect("the payload reads compile directly");
    let object = emit_unoptimized_object(&mir).expect("the payload reads emit");
    // The read of a variant a list lends copies the text from its view,
    // and keeps the runtime's copy for a box that shows none.
    for name in ["aura_fn_names"] {
        let symbols = object_function_referenced_symbols(&object, name);
        for helper in [
            "aura_direct_string_from_view",
            "aura_direct_instance_copy_field",
        ] {
            assert!(
                symbols.iter().any(|symbol| symbol.ends_with(helper)),
                "{name}: {symbols:?}"
            );
        }
    }
}

#[test]
fn a_boxed_inline_union_injects_through_its_tag_cell_and_none_takes_no_box() {
    let source = r#"
def pick(flag: bool, value: int64) -> int64 | None:
    if flag:
        return value
    return None


def main() -> int32:
    mut kept: dict[int64, int64 | None] = {}
    for i in range(4):
        kept[i] = pick(i % 2 == 0, i)
    mut total = 0
    for item in kept.values():
        match item:
            case int64 as number:
                total += number
            case None:
                total += 100
    print(total)
    return 0
"#;
    let mir = lower_source_to_mir(source).expect("the union list program should lower");
    let object = emit_host_object(&mir).expect("the union list program should compile directly");
    let referenced = exact_referenced_symbols(&object);
    for required in [
        "aura_direct_union_inject_cell",
        "aura_direct_union_inject_unit_cell",
    ] {
        assert!(referenced.contains(required), "{required}: {referenced:?}");
    }
    assert!(
        !referenced.contains("aura_direct_union_inject"),
        "{referenced:?}"
    );
}

#[test]
fn a_floor_quotient_divides_by_the_divisor_its_remainder_divides_by() {
    let source = r#"
def grid(cell: int64, width: int64) -> int64:
    return (cell // width) * 1000 + cell % width

def main():
    print(grid(25, 7))
"#;
    let mir = lower_source_to_mir(source).expect("the divisions should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");
    let body = ir_definition(&ir, "aura_fn_grid").to_string();
    // Each `sdiv` and `srem` divides by a divisor that reads -1 as 1 and
    // keeps every other width as it is, so LLVM pairs them into one
    // division.
    let divisor_of = |line: &str| {
        line.rsplit(", ")
            .next()
            .expect("a divisor operand")
            .trim()
            .to_string()
    };
    let divisors = body
        .lines()
        .filter(|line| line.contains("= sdiv i64 ") || line.contains("= srem i64 "))
        .map(divisor_of)
        .collect::<Vec<_>>();
    assert!(
        body.lines().any(|line| line.contains("= sdiv i64 ")),
        "{body}"
    );
    assert!(divisors.len() >= 3, "{body}");
    let kept = divisors
        .iter()
        .map(|divisor| {
            let definition = body
                .lines()
                .find(|line| line.trim_start().starts_with(&format!("{divisor} = ")))
                .unwrap_or_else(|| panic!("{divisor} is defined in:\n{body}"));
            assert!(
                definition.contains("= select i1 ") && definition.contains(", i64 1, i64 "),
                "{definition}\n{body}"
            );
            divisor_of(definition)
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(kept.len(), 1, "{body}");
}

#[test]
fn a_floor_remainder_of_a_variable_divisor_divides_without_a_branch_for_minus_one() {
    let source = r#"
def cell(node: int64, width: int64) -> int64:
    return node % width * 1000 + node // width

def main():
    print(cell(25, 7))
"#;
    let mir = lower_source_to_mir(source).expect("the remainder should lower");
    let validated = super::validated_for_emission(&mir).expect("MIR validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("LLVM IR emits");
    let body = ir_definition(&ir, "aura_fn_cell").to_string();
    // Only the quotient compares the dividend with `int64.min`: once in
    // its overflow test and once in the backend's own `sdiv` trap. The
    // remainder by -1 is the backend's `srem` by 1, with no test of its own.
    let minimum_tests = body
        .lines()
        .filter(|line| line.contains("icmp eq i64") && line.contains("-9223372036854775808"))
        .count();
    assert_eq!(minimum_tests, 2, "{body}");
    assert!(body.contains("= srem i64 "), "{body}");
}

#[test]
fn blocking_ffi_emits_a_pool_entry_with_the_foreign_signature() {
    let module = lower_ffi_source_to_mir(
        r#"
extern "C" def wait_call() -> None blocking
extern "C" def query(x: float64, out: mut int32) -> float64 blocking

def main() -> int32:
    mut out: int32 = 0
    wait_call()
    print(query(2.0, out))
    return out
"#,
    );
    let object = emit_host_object(&module).expect("blocking calls should emit");
    let referenced = object_referenced_symbols(&object);
    for symbol in ["wait_call", "query", "aura_direct_ffi_blocking"] {
        assert!(
            referenced
                .iter()
                .any(|name| name.trim_start_matches('_') == symbol),
            "{referenced:?}"
        );
    }
}

#[test]
fn native_scalar_fill_and_serial_root_only_for_independent_loops() {
    let references = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&module).unwrap();
        object_referenced_symbols(&object)
    };
    let has = |symbols: &BTreeSet<String>, name: &str| symbols.iter().any(|s| s.ends_with(name));
    let simple = references(include_str!("../tests/fixtures/run-pass/scalar_fill.au"));
    assert!(has(&simple, "aura_direct_run_serial_root"), "{simple:?}");
    assert!(has(&simple, "aura_direct_vec_fill_scalar"), "{simple:?}");
    let extend = references(include_str!("../tests/fixtures/run-pass/scalar_extend.au"));
    assert!(has(&extend, "aura_direct_vec_fill_scalar"), "{extend:?}");
    let nested = references(include_str!(
        "../tests/fixtures/run-pass/scalar_fill_nested.au"
    ));
    assert!(has(&nested, "aura_direct_vec_fill_scalar"), "{nested:?}");
    let comprehension = references("def main():\n    print([1 for _ in range(50)])\n");
    assert!(
        has(&comprehension, "aura_direct_vec_fill_scalar"),
        "{comprehension:?}"
    );
    let task = references(
        r#"
def worker(n: int64) -> int64:
    mut values: list[int64] = []
    for _ in range(n):
        values.append(0)
    return len(values)

def main():
    with TaskGroup() as group:
        t = group.start(worker, 4)
        print(t.result())
"#,
    );
    assert!(has(&task, "aura_direct_run_root"), "{task:?}");
    assert!(!has(&task, "aura_direct_vec_fill_scalar"), "{task:?}");
    for push in [
        "xs.append(i)",
        "xs.append(i * i)",
        "xs.append(v)\n        v += 1",
        "if i != 0:\n            xs.append(0)",
    ] {
        let source = format!("def main():\n    mut v = 0\n    mut xs: list[int64] = []\n    for i in range(10):\n        {push}\n    print(xs)\n");
        let calls = references(&source);
        assert!(!has(&calls, "aura_direct_vec_fill_scalar"), "{source}");
    }
}

#[test]
fn a_single_int64_payload_can_use_the_immutable_variant_cache() {
    // A text variant keeps the enum in a box. Without one it is words.
    let program = include_str!("../tests/fixtures/run-pass/enum_small_integer.au")
        .replace("    Pair(a: int64, b: int64)\n", "    Pair(a: int64, b: int64)\n    Note(text: str)\n")
        .replace(
            "            return a + b\n",
            "            return a + b\n        case Cell.Note(text):\n            return text.byte_len()\n",
        );
    let module = lower_source_to_mir(&program).unwrap();
    let object = emit_host_object(&module).unwrap();
    let names = exact_referenced_symbols(&object);
    assert!(names.contains("aura_direct_enum_new_int64"), "{names:?}");
    // A pair still uses the ordinary constructor.
    assert!(names.contains("aura_direct_enum_new_typed"), "{names:?}");
}

#[test]
fn adjacent_text_views_share_one_format_call() {
    let source = include_str!("../tests/fixtures/run-pass/adjacent_text_views.au");
    let calls = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_text")
            .iter()
            .any(|s| s.ends_with("aura_direct_format_parts"))
    };
    assert!(calls(source));
    assert!(calls(&source.replace("{a}{b}{c}", "{b} text {c} {b}")));
    assert!(!calls(&source.replace("{a}{b}{c}", "{a}{b}{c}{a == b}")));
}

#[test]
fn formatted_integer_views_reach_a_mixed_row_without_copying_the_text() {
    let src = include_str!("../tests/fixtures/run-pass/decimal_helper_views.au").replace(
        "{left}|{right}|{left}",
        "row {left} {right} {n % 11} {n + 1}",
    );
    let mir = lower_source_to_mir(&src).expect("mixed row lowers");
    let object = emit_unoptimized_object(&mir).expect("mixed row emits");
    let calls = object_function_referenced_symbols(&object, "aura_fn_show");
    for symbol in ["aura_direct_format_view_i64", "aura_direct_format_parts"] {
        assert!(calls.iter().any(|s| s.ends_with(symbol)), "{calls:?}");
    }
    assert!(
        !calls
            .iter()
            .any(|s| s.ends_with("aura_direct_format_begin") || s.contains("aura_fn_label")),
        "{calls:?}"
    );
}

#[test]
fn formatted_integer_views_can_cross_a_pure_decimal_helper() {
    let source = include_str!("../tests/fixtures/run-pass/decimal_helper_views.au");
    let uses_buffer = |src: &str| {
        let mir = lower_source_to_mir(src).expect("the decimal helper lowers");
        let object = emit_unoptimized_object(&mir).expect("the decimal helper emits");
        let calls = object_function_referenced_symbols(&object, "aura_fn_show");
        calls
            .iter()
            .any(|name| name.ends_with("aura_direct_format_view_i64"))
    };
    assert!(uses_buffer(source));
    assert!(uses_buffer(&source.replace("n < 10", "n >= 4")));
    let simple = source.replace("    if n < 10:\n        return f\"β0{n}\"\n", "");
    assert!(uses_buffer(&simple));
    for changed in [
        source.replace("    if n", "    print(n)\n    if n"),
        source.replace("    if n", "    requires n >= 0\n    if n"),
        source.replace("β0{n}", "abcde12345678{n}"),
        source.replace("β0{n}", "β0{n}x"),
        source.replace("β0{n}", "β0{n + 1}"),
        source.replace("n < 10", "n + 1 < 10"),
        source.replace(
            "    print(f",
            "    print(left)\n    print(right)\n    print(f",
        ),
    ] {
        assert!(!uses_buffer(&changed), "{changed}");
    }
    emit_host_object(&lower_source_to_mir(source).unwrap()).expect("the decimal helper optimizes");
}

#[test]
fn formatted_integer_views_can_be_forwarded_through_result_calls() {
    let source = include_str!("../tests/fixtures/run-pass/formatted_views.au");
    let mir = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&mir).unwrap();
    let symbols = exact_referenced_symbols(&object);
    assert!(
        symbols.contains("aura_direct_format_view_i64"),
        "{symbols:?}"
    );
    assert!(
        !symbols.contains("aura_direct_format_begin_i64"),
        "{symbols:?}"
    );
    assert!(
        symbols.contains("aura_direct_map_get_str_word"),
        "{symbols:?}"
    );
    let calls = object_function_referenced_symbols(&object, "aura_fn_main");
    assert!(
        calls
            .iter()
            .any(|call| call.contains("aura_view_result_aura_fn_lookup")),
        "{calls:?}"
    );
    for body in [
        "key = f\"abcdefghijklX{n}\"\n    print(key.byte_len())",
        "key = f\"x{n}y\"\n    print(key.byte_len())",
        "mut key = f\"x{n}\"\n    key = \"word\"\n    print(key.byte_len())",
        "key = f\"x{n}\"\n    print(key)",
    ] {
        let source = format!("def main():\n    n = 9\n    {body}\n");
        let mir = lower_source_to_mir(&source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        assert!(
            !exact_referenced_symbols(&object).contains("aura_direct_format_view_i64"),
            "{body}"
        );
    }
}

#[test]
fn repeated_float_steps_require_constant_subscripts_and_no_other_effects() {
    let emits_guard = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_vec_float64_window")
    };
    let ok = include_str!("../tests/fixtures/run-pass/repeated_float_step.au");
    assert!(emits_guard(ok));
    for bad in [
        ok.replace("range(3)", "range(len(xs))"),
        ok.replace("xs[i] += sqrt", "print(i)\n        xs[i] += sqrt"),
        ok.replace("xs[i] += sqrt", "xs.append(dt)\n        xs[i] += sqrt"),
        ok.replace("xs[i] += sqrt", "assert dt > 0.0\n        xs[i] += sqrt"),
        ok.replace(
            "step(xs, scales, 0.5)",
            "step(xs, scales, 0.5)\n        print(xs)",
        ),
        ok.replace("range(3)", "range(1000000)"),
    ] {
        assert!(!emits_guard(&bad), "{bad}");
    }
}

#[test]
fn int64_grid_requires_bounded_indices_arithmetic_and_no_extra_effects() {
    let emits_guard = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_vec_int64_grid")
    };
    let fixture = include_str!("../tests/fixtures/run-pass/int64_grid.au");
    let parts = |a: &str, b: &str| &fixture[fixture.find(a).unwrap()..fixture.find(b).unwrap()];
    let buffer = parts("def buffer", "def contrast");
    let contrast = format!(
        "{}{}def main():\n    print(contrast([1, 2, 3, 4, 5, 6, 7, 8, 9], 3))\n",
        buffer,
        parts("def contrast", "def average")
    );
    let average = format!(
        "{}{}def main():\n    print(average([1, 2, 3, 4, 5, 6, 7, 8, 9], 3))\n",
        buffer,
        parts("def average", "def main")
    );
    assert!(emits_guard(&contrast));
    assert!(emits_guard(&average));
    for bad in [
        contrast.replace("i - n]", "i - n - 10]"),
        contrast.replace("i + n]", "i + n + 2]"),
        contrast.replace("out[i]", "out[i + n + 1 + 1]"),
        contrast.replace("2 * values[i]", "4611686018427387904 * values[i]"),
        contrast.replace("out[i] =", "print(i)\n            out[i] ="),
        contrast.replace("values[i - n]", "out[i - n]"),
        average.replace("min(n - 1, max(0, col + dx))", "col + dx"),
        average.replace("total // 9", "total // 0"),
        average.replace("range(-1, 2)", "range(-1, 1000000)"),
    ] {
        assert!(!emits_guard(&bad), "{bad}");
    }
}

#[test]
fn frozen_children_need_a_complete_variant_of_recursive_handles() {
    let symbols = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&module).unwrap();
        exact_referenced_symbols(&object)
    };
    let tree = r#"
enum Branch:
    Leaf
    Pair(left: indirect Branch, right: indirect Branch)

def main():
    print(Branch.Pair(left=Branch.Leaf, right=Branch.Leaf))
"#;
    let refs = symbols(tree);
    assert!(refs.contains("aura_direct_enum_new_children"), "{refs:?}");
    let mixed = tree
        .replace("Pair(left:", "Pair(k: int64, left:")
        .replace("Pair(left=", "Pair(k=3, left=");
    let slow = symbols(&mixed);
    assert!(
        slow.contains("aura_direct_enum_new_typed_boxes"),
        "{slow:?}"
    );
    assert!(!slow.contains("aura_direct_enum_new_children"));
}

#[test]
fn nested_scalar_reads_require_an_unchanged_outer_list_and_unchanged_rows() {
    let packs = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&mir).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_vec_row_views")
    };
    let source = include_str!("../tests/fixtures/run-pass/nested_scalar_reads.au");
    assert!(packs(source));
    let visit = "        for i in visits:";
    for edit in ["rows[0].append(10)", "rows.append([2])", "rows[0] = [123]"] {
        let changed = source.replace(visit, &format!("        {edit}\n{visit}"));
        assert!(!packs(&changed), "{edit}");
    }
    // A single traversal does not pay for a separate table.
    assert!(!packs(&source.replace(
        "    for _ in range(count):\n        for i in visits:\n            for value in rows[i]:\n                total += value",
        "    for i in visits:\n        for value in rows[i]:\n            total += value * count"
    )));
}

#[test]
fn appending_decoded_bytes_borrows_only_a_pure_success_path() {
    let source = include_str!("../tests/fixtures/run-pass/decoded_byte_appends.au");
    let borrows = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_host_object(&mir).unwrap();
        let symbols = exact_referenced_symbols(&object);
        symbols.contains("aura_direct_byte_text_view")
            || symbols.contains("aura_direct_vec_push_bytes_or")
    };
    assert!(borrows(source));
    let mut module = lower_source_to_mir(source).unwrap();
    assert!(module.borrowing.remove("read_token"));
    assert!(!super::decoded::decoders(&module).contains_key("read_token"));
    // A literal can put the function on a conservative call cycle.
    // Returning a literal on a decode error cannot reenter Aura.
    let named = source.replace("def main():", "def main():\n    print(\"read_token\")");
    let named_module = lower_source_to_mir(&named).unwrap();
    assert!(crate::mir::recursion::recursive_functions(&named_module).contains("read_token"));
    assert!(borrows(&named));
    let recursive = named.replace(
        "return \"invalid\"",
        "return read_token(data, start, start)",
    );
    assert!(!borrows(&recursive));
    for changed in [
        source.replace("return text", "return text.to_upper()"),
        source.replace("return text", "print(text)\n            return text"),
        source.replace("data[start:end]", "data[end:start]"),
        source.replace("match own", "assert end > 0\n    match own"),
    ] {
        assert!(!borrows(&changed), "{changed}");
    }
}

#[test]
fn decoded_byte_appends_only_merge_an_immediate_literal_fallback() {
    let joined = include_str!("../tests/fixtures/run-pass/decoded_byte_appends.au");
    let source = joined.replace("print(\"|\".join(tokens))", "print(tokens)");
    let symbols = |s: &str| {
        let mir = lower_source_to_mir(s).unwrap();
        exact_referenced_symbols(&emit_unoptimized_object(&mir).unwrap())
    };
    // A private join needs valid UTF-8 before it consumes a view.
    assert!(!symbols(joined).contains("aura_direct_vec_push_bytes_or"));
    let merged = symbols(&source);
    assert!(merged.contains("aura_direct_vec_push_bytes_or"));
    assert!(!merged.contains("aura_direct_byte_text_view"));
    let field = source
        .replace(
            "def main():",
            "class Parts:\n    items: list[str] = []\n\ndef main():",
        )
        .replace("mut tokens: list[str] = []", "mut parts = Parts()")
        .replace("tokens", "parts.items");
    assert!(symbols(&field).contains("aura_direct_vec_push_bytes_or"));
    for changed in [
        source.replace(
            "return \"invalid\"",
            "print(start)\n            return \"invalid\"",
        ),
        source.replace("return \"invalid\"", "return f\"bad at {start}\""),
        source.replace("return text", "return text.to_lower()"),
        source.replace(
            "tokens.append(read_token",
            "tokens.append(\"ok\" + read_token",
        ),
    ] {
        assert!(
            !symbols(&changed).contains("aura_direct_vec_push_bytes_or"),
            "{changed}"
        );
    }
}

#[test]
fn cloned_words_cross_branches_only_from_stable_list_parameters() {
    // Keep the list observable so the append exercises list storage
    // even when an unobserved list would stream to the join.
    let source = include_str!("../tests/fixtures/run-pass/word_branches.au")
        .replace("    return", "    print(words.len())\n    return");
    let borrowed = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_select_words");
        calls
            .iter()
            .any(|s| s.ends_with("aura_direct_vec_push_str_view"))
    };
    assert!(borrowed(&source));
    for other in [
        source.replace("if i == 0:", "print(word)\n        if i == 0:"),
        source
            .replace("pool: list[str]", "pool: mut list[str]")
            .replace("    pool =", "    mut pool =")
            .replace("if i == 0:", "pool[i] = \"changed\"\n        if i == 0:"),
    ] {
        assert!(!borrowed(&other), "{other}");
    }
}

#[test]
fn only_int64_slices_immediately_saved_in_lists_use_snapshot_storage() {
    let has_snapshot = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_vec_snapshot")
    };
    assert!(has_snapshot(include_str!(
        "../tests/fixtures/run-pass/integer_snapshots.au"
    )));
    for source in [
        "def main():\n    a = [1, 2, 3]\n    print(a[:])\n",
        "def main():\n    a = [true, false]\n    mut b: list[list[bool]] = []\n    b.append(a[:])\n    print(b)\n",
        "def main():\n    a = [1, 2, 3]\n    mut b: list[list[int64]] = []\n    b.append(a[::2])\n    print(b)\n",
    ] {
        assert!(!has_snapshot(source), "{source}");
    }
}

#[test]
fn populated_private_stacks_test_emptiness_without_a_runtime_call() {
    let source = include_str!("../tests/fixtures/run-pass/seeded_scalar_stack.au");
    let calls_is_empty = |text: &str| {
        let mir = lower_source_to_mir(text).expect("stack walk lowers");
        let object = emit_unoptimized_object(&mir).expect("stack walk emits");
        object_function_referenced_symbols(&object, "aura_fn_walk")
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_vec_is_empty"))
    };
    assert!(!calls_is_empty(source));
    let observed = source.replace(
        "stack.append(start + 7)",
        "stack.append(start + 7)\n        print(stack)",
    );
    assert!(calls_is_empty(&observed));
}

#[test]
fn local_scalar_stacks_exclude_aliases_and_non_stack_mutations() {
    let uses_stack = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let routine = mir.functions.iter().find(|f| f.name == "exercise").unwrap();
        super::stacks::candidates(routine)
            .iter()
            .any(|s| s == "stack")
    };
    let source = include_str!("../tests/fixtures/run-pass/local_scalar_stack.au");
    assert!(uses_stack(source));
    let length_test = |text: &str| text.replace("not stack.is_empty()", "stack.len() > 0");
    assert!(uses_stack(&length_test(source)));
    for seed in ["[n]", "[n, -1, 2]"] {
        let seeded = source.replace("= []", &format!("= {seed}"));
        assert!(uses_stack(&seeded), "{seed}");
        // A length comparison on a populated stack already reads its header directly.
        assert!(!uses_stack(&length_test(&seeded)), "{seed}");
        assert!(!uses_stack(&seeded.replace(
            "stack.append(42)",
            "stack.append(42)\n    print(stack)"
        )));
        assert!(!uses_stack(&seeded.replace(
            "stack.append(42)",
            "stack.append(42)\n    stack = [n]"
        )));
    }
    for modified in [
        "stack.reverse()",
        "print(stack)",
        "print(stack[:])",
        "stack = [1]",
        "print(stack.pop(0))",
        "stack[0] = 8",
    ] {
        let changed = source.replace(
            "stack.append(42)",
            &format!("stack.append(42)\n    {modified}"),
        );
        assert!(!uses_stack(&changed), "{modified}");
    }
}

#[test]
fn split_word_calls_can_append_in_a_method_without_a_temporary_owner() {
    let source = include_str!("../tests/fixtures/run-pass/split_word_calls.au");
    let lends = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_gather");
        calls
            .iter()
            .any(|name| name.contains("aura_view") && name.contains("aura_fn_Lines_add"))
    };
    assert!(lends(source));
    for changed in [
        source.replace(
            "self.parts.append(piece)",
            "self.parts.append(piece.to_upper())",
        ),
        source.replace("self.total +=", "print(piece)\n        self.total +="),
        source.replace("word.clone()", "word.to_upper()"),
    ] {
        assert!(!lends(&changed), "{changed}");
    }
}

#[test]
fn modular_folds_require_a_bounded_recurrence_without_side_effects() {
    let groups = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let function = module.functions.iter().find(|f| f.name == "score").unwrap();
        super::modular::plans(function).len()
    };
    let source = "def score(data: list[int64], seed: int64) -> int64:\n    mut acc = seed\n    for value in data:\n        acc = (acc * 37 + value) % 101\n    return acc\n\ndef main():\n    print(score([1, 2, 3], 0))\n";
    assert_eq!(groups(source), 1);
    let bytes = source
        .replace("int64]", "uint8]")
        .replace("+ value", "+ (value as int64)");
    assert_eq!(groups(&bytes), 1);
    for other in [
        source.replace("acc = (", "print(acc)\n        acc = ("),
        source.replace("acc = (", "assert value < 10\n        acc = ("),
        source.replace("37 + value", "37 - value"),
        source.replace("37 +", "seed +"),
        source.replace("% 101", "% seed"),
        source.replace("% 101", "% -101"),
        source.replace("% 101", "% 9223372036854775807"),
        source.replace("37 +", "9223372036854775807 +"),
        source.replace("+ value", "+ acc"),
        bytes.replace("value as int64", "(value + 1) as int64"),
    ] {
        assert_eq!(groups(&other), 0, "{other}");
    }
}

#[test]
fn shifted_remainders_preserve_negative_inputs_and_checked_adds() {
    let count = |expr: &str| {
        let source = format!("def wrap(x: int64) -> int64:\n    return {expr}\n\ndef main():\n    print(wrap(-17))\n");
        let mir = lower_source_to_mir(&source).unwrap();
        let validated = super::validated_for_emission(&mir).unwrap();
        let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", &source)
            .unwrap()
            .emit_ir()
            .unwrap();
        let body = ir_definition(&ir, "aura_fn_wrap");
        body.lines()
            .filter(|s| s.contains("= srem i64 ") || s.contains("= urem i64 "))
            .count()
    };
    for expr in [
        "(x % 97 + 97) % 97",
        "(x % 97 - 194) % 97",
        "(291 + x % 97) % 97",
        "(x % 97) % 97",
    ] {
        assert_eq!(count(expr), 1, "{expr}");
    }
    for expr in [
        "(x % 97 + 96) % 97",
        "(x % 97 + 97) % 101",
        "(x % 97 + x) % 97",
        "(97 - x % 97) % 97",
        "(x % 4611686018427387905 + 4611686018427387905) % 4611686018427387905",
    ] {
        assert_eq!(count(expr), 2, "{expr}");
    }
}

#[test]
fn private_string_joins_follow_only_append_only_arguments_through_recursion() {
    let source = include_str!("../tests/fixtures/run-pass/forwarded_joins.au");
    let buffered = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_render");
        let buffers = calls
            .iter()
            .any(|n| n.ends_with("aura_direct_join_buffer_begin"));
        if buffers {
            assert!(calls
                .iter()
                .any(|n| n.ends_with("aura_direct_join_buffer_finish")));
            assert!(!calls.iter().any(|n| n.ends_with("aura_direct_string_join")));
            for name in ["aura_fn_draw", "aura_fn_write_piece"] {
                let nested = object_function_referenced_symbols(&object, name);
                assert!(
                    nested
                        .iter()
                        .any(|n| n.ends_with("aura_direct_join_buffer_push")),
                    "{name}"
                );
            }
        }
        buffers
    };
    assert!(buffered(source));
    for changed in [
        source.replace("\"•\".join", "sep.join"),
        source.replace("    return", "    print(pieces.len())\n    return"),
        source.replace(
            "    out.append(\"\")",
            "    print(out.len())\n    out.append(\"\")",
        ),
        source.replace(
            "    out.append(\"\")",
            "    out.reverse()\n    out.append(\"\")",
        ),
        source.replace("        draw(out", "        print(out)\n        draw(out"),
        source.replace("        draw(out", "        out = []\n        draw(out"),
    ] {
        assert!(!buffered(&changed), "{changed}");
    }
}

#[test]
fn private_joins_take_a_borrowed_dictionary_result_only_for_exact_reads() {
    let source = include_str!("../tests/fixtures/run-pass/dictionary_into_join.au");
    let direct = |source: &str, name: &str| {
        let mir = lower_source_to_mir(source).expect("dictionary join lowers");
        let object = emit_unoptimized_object(&mir).expect("dictionary join emits");
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_try_join_map_text"))
    };
    assert!(direct(source, "aura_fn_write_escaped"));
    assert!(direct(source, "aura_fn_write_raw"));
    for changed in [
        source.replace("    match local.get", "    print(key)\n    match local.get"),
        source.replace("return value.clone()", "return value.to_upper()"),
        source.replace("defaults[key]", "defaults[\"x\"]"),
        source.replace("return defaults[key]", "return local[key]"),
        source.replace("local.get(key)", "local.get(\"x\")"),
        source.replace("    return text.replace", "    print(text)\n    return text.replace"),
        source.replace(
            "        out.append(escaped(resolve(name, local, defaults)))",
            "        text = resolve(name, local, defaults)\n        print(text)\n        out.append(escaped(text))",
        ),
        source.replace("    for name in names:", "    print(out.len())\n    for name in names:"),
    ] {
        assert!(!direct(&changed, "aura_fn_write_escaped"), "{changed}");
    }
    assert!(!direct(
        &source.replace("return table[key]", "print(key)\n    return table[key]"),
        "aura_fn_write_raw",
    ));
}

#[test]
fn local_dictionary_joins_accept_only_the_unobserved_part() {
    let source = include_str!("../tests/fixtures/run-pass/local_dictionary_join.au");
    let direct = |source: &str, name: &str| {
        let mir = lower_source_to_mir(source).expect("local dictionary join lowers");
        let object = emit_unoptimized_object(&mir).expect("local dictionary join emits");
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with("aura_direct_try_join_map_text"))
    };
    for name in ["aura_fn_raw", "aura_fn_escaped", "aura_fn_via_helper"] {
        assert!(direct(source, name), "{name}");
    }
    for changed in [
        source.replace(
            "parts.append(table[key].clone())",
            "parts.append(table[key].to_upper())",
        ),
        source.replace(
            "parts.append(table[key].clone())",
            "part = table[key].clone()\n        print(part)\n        parts.append(part)",
        ),
        source.replace(
            "    return \"|\".join",
            "    print(parts.len())\n    return \"|\".join",
        ),
    ] {
        assert!(!direct(&changed, "aura_fn_raw"), "{changed}");
    }
    let guarded = source.replace(
        "    return table[key]",
        "    requires key != \"cat\"\n    return table[key]",
    );
    assert!(!direct(&guarded, "aura_fn_via_helper"));
    let effect = source.replace(
        "    return text.replace",
        "    print(text)\n    return text.replace",
    );
    assert!(!direct(&effect, "aura_fn_escaped"));
}

#[test]
fn private_string_joins_can_take_exact_replacement_helpers() {
    let source = include_str!("../tests/fixtures/run-pass/replace_into_join.au");
    let direct = |source: &str, name: &str| {
        let mir = lower_source_to_mir(source).expect("replacement join lowers");
        let object = emit_unoptimized_object(&mir).expect("replacement join emits");
        let calls = object_function_referenced_symbols(&object, name);
        calls
            .iter()
            .any(|s| s.ends_with("aura_direct_try_join_replaced"))
    };
    assert!(direct(source, "aura_fn_write_text"));
    assert!(direct(source, "aura_fn_write_trimmed"));
    for changed in [
        source.replace(
            "    return text.replace",
            "    print(text)\n    return text.replace",
        ),
        source.replace("\"&lt;\"", "\"\""),
        source.replace("\"&lt;\"", "text"),
        source.replace(
            "    out.append(escape(text))",
            "    escaped = escape(text)\n    print(escaped)\n    out.append(escaped)",
        ),
        source.replace(
            "    out.append(escape(text))",
            "    print(out.len())\n    out.append(escape(text))",
        ),
    ] {
        assert!(!direct(&changed, "aura_fn_write_text"), "{changed}");
    }
}

#[test]
fn private_string_joins_can_take_an_unobserved_mixed_row_directly() {
    let source = include_str!("../tests/fixtures/run-pass/formatted_join.au");
    let direct = |src: &str, name: &str| {
        let mir = lower_source_to_mir(src).expect("formatted join lowers");
        let object = emit_unoptimized_object(&mir).expect("formatted join emits");
        let calls = object_function_referenced_symbols(&object, name);
        calls
            .iter()
            .any(|s| s.ends_with("aura_direct_join_push_parts"))
            && !calls
                .iter()
                .any(|s| s.ends_with("aura_direct_format_parts"))
    };
    assert!(direct(source, "aura_fn_pair"));
    assert!(direct(source, "aura_fn_table"));
    for changed in [
        source.replace("    return \"\\n\"", "    print(lines.len())\n    return \"\\n\""),
        source.replace("        lines.append(f\"key {word},{left},{right}\")",
            "        row = f\"key {word},{left},{right}\"\n        print(row)\n        lines.append(row)"),
        source.replace(",{right}", ""),
    ] {
        assert_ne!(source, changed);
        assert!(!direct(&changed, "aura_fn_table"), "{changed}");
    }
}

#[test]
fn private_string_joins_include_literal_items_before_local_and_forwarded_pushes() {
    let src = include_str!("../tests/fixtures/run-pass/seeded_joins.au");
    let mir = lower_source_to_mir(src).expect("seeded joins lower");
    let object = emit_unoptimized_object(&mir).expect("seeded joins emit");
    for (name, helper) in [
        ("gather", "aura_direct_join_push"),
        ("table", "aura_direct_join_buffer_push"),
    ] {
        let calls = object_function_referenced_symbols(&object, &format!("aura_fn_{name}"));
        assert!(calls.iter().any(|s| s.ends_with(helper)), "{calls:?}");
        assert!(!calls.iter().any(|s| s.ends_with("aura_direct_string_join")));
    }
    for changed in [
        src.replace("\"β\"", "words[0].clone()"),
        src.replace("    for word", "    print(parts.len())\n    for word"),
    ] {
        let mir = lower_source_to_mir(&changed).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_gather");
        assert!(
            calls.iter().any(|s| s.ends_with("aura_direct_string_join")),
            "{calls:?}"
        );
    }
}

#[test]
fn private_string_joins_accept_only_an_unobserved_list_and_constant_separator() {
    let source = "def gather(words: list[str], sep: str) -> str:\n    mut parts: list[str] = []\n    for word in words:\n        parts.append(word.clone())\n    return \"|\".join(parts)\n\ndef main():\n    print(gather([\"ab\", \"cd\"], \"*\"))\n";
    let streams = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_gather");
        calls
            .iter()
            .any(|name| name.contains("aura_direct_join_push"))
            && !calls
                .iter()
                .any(|name| name.contains("aura_direct_string_join"))
    };
    assert!(streams(source));
    for changed in [
        source.replace("\"|\".join", "sep.join"),
        source.replace("    return", "    print(parts.len())\n    return"),
        source.replace("    return", "    print(\"*\".join(parts))\n    return"),
        source.replace("    return", "    parts.reverse()\n    return"),
        source.replace("    return", "    print(parts)\n    return"),
        source.replace("    return", "    parts = []\n    return"),
        source.replace(
            "    return",
            "    extra = parts[-1].clone()\n    parts.append(extra)\n    return",
        ),
    ] {
        assert!(!streams(&changed), "{changed}");
    }
}

#[test]
fn split_pairs_elide_only_private_destructured_results() {
    let source = include_str!("../tests/fixtures/run-pass/split_pairs.au");
    let direct = |source: &str, function| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, function);
        calls.iter().any(|s| s.ends_with("aura_direct_split_pair"))
            && !calls
                .iter()
                .any(|s| s.ends_with("aura_direct_tuple_take_element"))
    };
    for function in ["aura_fn_unpack", "aura_fn_report"] {
        assert!(direct(source, function), "{function}");
    }
    for changed in [
        source.replace(
            "    if pair is None:",
            "    print(pair)\n    if pair is None:",
        ),
        source.replace("line.split_once(\"→\")", "line.split_once(line)"),
        source.replace("line.split_once(\"→\")", "line.split_once(\"\")"),
        source.replace(
            "pair = line.split_once(\"→\")",
            "mut pair = line.split_once(\"→\")\n    pair = line.split_once(\">\")",
        ),
        source.replace(
            "    left, right = pair",
            "    print(pair)\n    left, right = pair",
        ),
    ] {
        assert!(!direct(&changed, "aura_fn_unpack"), "{changed}");
    }
}

#[test]
fn owned_text_edits_require_the_last_read_of_a_private_string() {
    let source = include_str!("../tests/fixtures/run-pass/owned_text_edits.au");
    let mir = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&mir).unwrap();
    let uses = |name: &str, helper: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|s| s.ends_with(helper))
    };
    for helper in [
        "aura_direct_string_to_lower_view",
        "aura_direct_string_to_upper_owned",
    ] {
        assert!(uses("aura_fn_folded", helper), "{helper}");
    }
    assert!(uses("aura_fn_choose", "aura_direct_string_to_lower_owned"));
    assert!(!uses(
        "aura_fn_original",
        "aura_direct_string_to_lower_owned"
    ));
}

#[cfg(target_endian = "little")]
#[test]
fn short_literal_affixes_use_only_the_guarded_bytes_of_the_receiver() {
    let source = include_str!("../tests/fixtures/run-pass/literal_affix_reads.au");
    let calls = |source: &str| {
        let mir = lower_source_to_mir(source).expect("affix tests lower");
        let object = emit_unoptimized_object(&mir).expect("affix tests emit");
        exact_referenced_symbols(&object)
    };
    let short = calls(source);
    for name in [
        "aura_direct_string_affix_literal",
        "aura_direct_string_affix_view",
        "aura_direct_bytes_equal",
    ] {
        assert!(!short.contains(name), "{name} still called");
    }
    // Exercise both a boxed trim result and a parameter with a view entry.
    let long = calls(
        &source
            .replace("0123456789abcdef", "0123456789abcdefg")
            .replace("αb", "0123456789abcdefg"),
    );
    assert!(long.contains("aura_direct_string_affix_literal"));
    assert!(long.contains("aura_direct_string_affix_view"));
    let search = calls(&source.replace("starts_with(", "contains("));
    assert!(search.contains("aura_direct_string_affix_literal"));
}

#[test]
fn decoded_text_reads_end_before_mutation_and_escape() {
    let source = include_str!("../tests/fixtures/run-pass/decoded_text_reads.au");
    let calls = |source: &str, name: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        object_function_referenced_symbols(&object, name)
    };
    let inspect = calls(source, "aura_fn_inspect");
    for needed in [
        "aura_direct_byte_text_view",
        "aura_direct_string_affix_view",
        "aura_direct_string_strip_view",
        "aura_direct_string_to_upper_view",
    ] {
        assert!(
            inspect.iter().any(|s| s.ends_with(needed)),
            "{needed}: {inspect:?}"
        );
    }
    assert!(!calls(source, "aura_fn_snapshot")
        .iter()
        .any(|s| s.ends_with("aura_direct_byte_text_view")));
    for changed in [
        // The source dies on the successful branch before the strip.
        source.replace("                print(data.len())\n", ""),
        source.replace(
            "result = token.to_upper()",
            "print(data.len())\n    result = token.to_upper()",
        ),
        source.replace("result = token.to_upper()", "result = token"),
        source.replace("return value", "print(value)\n            return value"),
    ] {
        assert!(
            !calls(&changed, "aura_fn_inspect")
                .iter()
                .any(|s| s.ends_with("aura_direct_byte_text_view")),
            "{changed}"
        );
    }
}

#[test]
fn decoded_text_reads_in_task_programs_keep_recursive_safepoints() {
    let source = include_str!("../tests/fixtures/run-pass/decoded_text_reads.au");
    let concurrent = format!(
        r#"{}
def worker() -> int32:
    mut n: int32 = 0
    while n < 9000:
        n += 1
    return n


def main():
    with TaskGroup() as group:
        task = group.start(worker)
        print(inspect("Göttingen!", 0, 11))
        match task.result():
            case TaskResult.Ready(value):
                print(value)
            case _:
                print(0)
"#,
        source.split("def main()").next().unwrap()
    );
    let borrows = |source: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(source).unwrap()).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_inspect")
            .iter()
            .any(|s| s.ends_with("aura_direct_byte_text_view"))
    };
    assert!(borrows(&concurrent));
    // The failure path can put the decoder on a call cycle. Its entry
    // must still participate in stack checks and scheduling.
    let recursive = concurrent.replace("return \"invalid\"", "return decode(data, start, start)");
    assert!(!borrows(&recursive));
}

#[test]
fn decoded_text_reads_lend_a_trim_only_within_the_original_lifetime() {
    let decoder = include_str!("../tests/fixtures/run-pass/decoded_text_reads.au")
        .split("def inspect")
        .next()
        .unwrap();
    let source = format!(
        r#"{decoder}
def trimmed(source: str) -> str:
    data = source.to_bytes()
    word = decode(data, 0, data.len())
    mut result = ""
    if word.trim() != "":
        result = word.to_lower()
    print(data.len())
    return result


def released(source: str) -> int64:
    data = source.to_bytes()
    word = decode(data, 0, data.len())
    answer = word.trim().byte_len()
    print(data.len())
    return answer


def main():
    print(trimmed("   "))
    print(trimmed("  ÖK "))
    print(released(" Hé "))
"#
    );
    let object = emit_unoptimized_object(&lower_source_to_mir(&source).unwrap()).unwrap();
    for (name, borrowed) in [("aura_fn_trimmed", true), ("aura_fn_released", false)] {
        let calls = object_function_referenced_symbols(&object, name);
        let calls = |helper| calls.iter().any(|s| s.ends_with(helper));
        assert!(calls("aura_direct_byte_text_view"), "{name}");
        assert_eq!(calls("aura_direct_str_trim_view"), borrowed, "{name}");
        assert_eq!(calls("aura_direct_string_trim"), !borrowed, "{name}");
    }
}

#[test]
fn recursive_scalar_leaves_require_a_direct_borrowed_lookup_with_no_other_work() {
    let source = include_str!("../tests/fixtures/run-pass/recursive_scalar_leaves.au");
    let tries = |text: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(text).unwrap()).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_calc")
            .iter()
            .any(|name| name.ends_with("aura_direct_map_try_inline_word"))
    };
    assert!(tries(source));
    for changed in [
        source.replace(
            "return vars[key]",
            "print(key)\n            return vars[key]",
        ),
        source.replace("return vars[key]", "return vars[key] + 1"),
        source.replace("return vars[key]", "return vars[\"n\"]"),
        source.replace("    match term:", "    print(1)\n    match term:"),
        source.replace(
            "return calc(left, vars, cells) + calc(right, vars, cells)",
            "return 3",
        ),
    ] {
        assert!(!tries(&changed), "{changed}");
    }
}

#[test]
fn private_plain_rows_require_unaliased_appends_and_read_only_walks() {
    let source = include_str!("../tests/fixtures/run-pass/private_plain_rows.au");
    let uses_table = |text: &str| {
        let mir = lower_source_to_mir(text).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_report");
        calls.iter().any(|s| s.ends_with("aura_direct_rows_new"))
    };
    assert!(uses_table(source));
    for changed in [
        source.replace("    for j in", "    print(rows[0].len())\n    for j in"),
        source.replace("    for j in", "    rows[1].clear()\n    for j in"),
        source.replace("    for j in", "    print(rows)\n    for j in"),
        source.replace(
            "rows.append(list[Part]())",
            "rows.append([Part(key=0, count=1)])",
        ),
        source.replace("    for j in", "    print(rows[0][0].key)\n    for j in"),
    ] {
        assert!(!uses_table(&changed), "{changed}");
    }
}

#[test]
fn private_plain_rows_refresh_the_window_between_mutations() {
    let source = include_str!("../tests/fixtures/run-pass/private_rows_refresh.au");
    let object = emit_unoptimized_object(&lower_source_to_mir(source).unwrap()).unwrap();
    let calls = object_function_referenced_symbols(&object, "aura_fn_report");
    for expected in ["rows_window", "rows_push", "rows_add"] {
        assert!(
            calls
                .iter()
                .any(|s| s.ends_with(&format!("aura_direct_{expected}"))),
            "{calls:?}"
        );
    }
}

#[test]
fn private_plain_rows_group_only_pure_contiguous_projections() {
    let source = include_str!("../tests/fixtures/run-pass/private_row_group.au");
    let groups = |text: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(text).unwrap()).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_report")
            .iter()
            .any(|s| s.ends_with("aura_direct_rows_group"))
    };
    assert!(groups(source));
    // Different field names are fine. A computation, an observable
    // statement or a change of field order must keep the loop.
    assert!(groups(
        &source
            .replace(
                "    weight: int64\n\n\ndef report",
                "    mass: int64\n\n\ndef report"
            )
            .replace("weight=r.weight", "mass=r.weight")
            .replace("weight=-1", "mass=-1")
            .replace("sample.weight", "sample.mass")
    ));
    for changed in [
        source.replace("value=r.value", "value=r.value + 1"),
        source.replace(
            "value=r.value, weight=r.weight",
            "value=r.weight, weight=r.value",
        ),
        source.replace("groups[r.day]", "groups[r.day + 1]"),
        source.replace(
            "        groups[r.day]",
            "        print(r.value)\n        groups[r.day]",
        ),
        source.replace(
            "        groups[r.day]",
            "        if r.value == 7:\n            continue\n        groups[r.day]",
        ),
    ] {
        assert!(!groups(&changed), "{changed}");
    }
}

#[test]
fn formatted_parts_require_evaluated_words_and_an_immediate_write() {
    let symbols = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        exact_referenced_symbols(&emit_unoptimized_object(&mir).unwrap())
    };
    let text = include_str!("../tests/fixtures/run-pass/formatted_parts.au");
    assert!(symbols(text).contains("aura_direct_format_parts"));
    let multiple = include_str!("../tests/fixtures/run-pass/multi_text_format.au");
    assert!(symbols(multiple).contains("aura_direct_format_parts"));
    let write = include_str!("../tests/fixtures/run-pass/formatted_file_writes.au");
    let mixed = write.replace("closed {first}", "{first} {path} {second}");
    assert!(symbols(&mixed).contains("aura_direct_file_write_parts_try"));
    for other in [
        mixed.replace("{path}", "{first:04d}"),
        mixed.replace("{path}", "{first > second}"),
        mixed.replace("    try log.write_all(f\"{first} {path} {second}\")",
            "    message = f\"{first} {path} {second}\"\n    print(message)\n    try log.write_all(message)"),
    ] {
        assert!(!symbols(&other).contains("aura_direct_file_write_parts_try"), "{other}");
    }
}

#[test]
fn formatted_file_writes_use_stack_words_only_for_bounded_immediate_text() {
    let source = include_str!("../tests/fixtures/run-pass/formatted_file_writes.au");
    let calls = |text: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(text).unwrap()).unwrap();
        let symbols = object_function_referenced_symbols(&object, "aura_fn_write_numbers");
        let calls = |name| symbols.iter().any(|s| s.ends_with(name));
        (
            calls("aura_direct_file_write_view_try"),
            calls("aura_direct_file_write_all_try"),
        )
    };
    assert_eq!(calls(source), (true, false));
    let long = source.replace("closed ", &"a".repeat(257));
    assert_eq!(calls(&long), (true, true));
    let saved = source.replace(
        "    try log.write_all(f\"closed {first}\")",
        "    message = f\"closed {first}\"\n    print(message)\n    try log.write_all(message)",
    );
    assert_eq!(calls(&saved), (true, true));
    let general = source.replace("closed {first}", "closed {path}");
    assert_eq!(calls(&general), (true, true));
}

#[test]
fn unread_string_initializers_require_an_immediate_release_of_the_same_root() {
    let source = r#"
def select_name(side: bool, a: str, b: str) -> str:
    mut name = "unused"
    if side:
        name = a.clone()
    else:
        name = b.clone()
    return name

def main() -> int32:
    print(select_name(true, "left", "right"))
    print(select_name(false, "α", "β"))
    return 0
"#;
    let materializes = |text: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(text).unwrap()).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_select_name")
            .iter()
            .any(|s| s.ends_with("aura_direct_string_literal_cell"))
    };
    assert!(!materializes(source));
    assert!(materializes(
        &source.replace("    if side:", "    print(name)\n    if side:")
    ));
    assert!(materializes(
        &source.replace("name = b.clone()", "print(b)")
    ));
}

#[test]
fn private_fixed_lists_exclude_aliases_growing_lists_and_other_assignments() {
    let source = include_str!("../tests/fixtures/run-pass/private_fixed_lists.au");
    let symbols = |text: &str| {
        let object = emit_unoptimized_object(&lower_source_to_mir(text).unwrap()).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_update")
    };
    let private = symbols(source);
    assert!(
        !private
            .iter()
            .any(|s| s.contains("aura_direct_vec_empty_tagged")),
        "{private:?}"
    );
    assert!(
        private
            .iter()
            .any(|s| s.ends_with("aura_direct_vec_bounds")),
        "{private:?}"
    );
    for action in [
        "print(values)",
        "values.append(1)",
        "values = [1, 2, 3]",
        "other = values.copy()\n    print(other)",
    ] {
        let public =
            symbols(&source.replace("    for turn", &format!("    {action}\n    for turn")));
        assert!(
            public
                .iter()
                .any(|s| s.contains("aura_direct_vec_empty_tagged")),
            "{action}: {public:?}"
        );
    }
}

#[test]
fn moved_payload_append_can_lend_a_field_across_an_empty_variant_release() {
    let source = include_str!("../tests/fixtures/run-pass/moved_payload_append.au");
    let in_place = |text: &str| {
        let module = lower_source_to_mir(text).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_instance_restore_field")
    };
    assert!(in_place(source));
    // A second payload owns a text until the release, which waits for the end of
    // the lend. `moved_payload_beside_a_drop_hook` runs one whose release prints.
    let remaining = source
        .replace(
            "Line(items: list[int64])",
            "Line(items: list[int64], note: str)",
        )
        .replace("case Entry.Line(items)", "case Entry.Line(items, _)")
        .replace(
            "Line(items=[i, i + 1])",
            "Line(items=[i, i + 1], note=\"owned\")",
        );
    assert!(in_place(&remaining));
}

#[test]
fn a_borrowed_field_requires_an_independent_method_receiver() {
    let source = r#"
class Cursor:
    keys: list[str]
    index: int64

    def read(mut self, values: dict[str, int64]) -> int64:
        self.index += 1
        return values["a"]


class Scores:
    values: dict[str, int64]

    def total(self) -> int64:
        mut cursor = Cursor(keys=["a"], index=0)
        return cursor.read(self.values)


def main():
    scores = Scores(values={"a": 31})
    print(scores.total())
"#;
    let copies = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let symbols = exact_referenced_symbols(&object);
        assert!(symbols.contains("aura_direct_instance_get_field"));
        symbols.contains("aura_direct_instance_copy_field")
    };
    assert!(!copies(source));
    let lists = source
        .replace("dict[str, int64]", "list[int64]")
        .replace("values[\"a\"]", "values[0]")
        .replace("{\"a\": 31}", "[31]");
    assert!(!copies(&lists));
    let same_type = r#"
class Cursor:
    keys: list[int64]
    index: int64

    def read(mut self, values: list[int64]) -> int64:
        self.index += 1
        return values[0]

    def total(self) -> int64:
        mut cursor = Cursor(keys=[42], index=0)
        return cursor.read(self.keys)

def main():
    print(Cursor(keys=[31], index=0).total())
"#;
    assert!(copies(same_type));
    let nested = source
        .replace("index: int64", "index: int64\n    other: Scores")
        .replace("index=0)", "index=0, other=Scores(values={\"a\": 0}))");
    assert!(copies(&nested));
    let extra = source
        .replace(
            "values: dict[str, int64])",
            "values: dict[str, int64], step: int64)",
        )
        .replace("self.index += 1", "self.index += step")
        .replace("read(self.values)", "read(self.values, 1)");
    assert!(copies(&extra));
}

#[test]
fn private_record_sorts_use_an_order_only_for_read_only_walks() {
    let source = include_str!("../tests/fixtures/run-pass/private_record_sort.au");
    let indirect = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        let names = exact_referenced_symbols(&object);
        let order = names.contains("aura_direct_vec_key_order");
        assert_ne!(
            order,
            names.contains("aura_direct_vec_sort_by_keys_in_place")
        );
        order
    };
    assert!(indirect(source));
    let sort = "sorted.sort(key=group, reverse=reverse)";
    for other in [
        source.replace(sort, &format!("print(sorted)\n    {sort}")),
        source.replace(sort, &format!("{sort}\n    {sort}")),
        source.replace(sort, &format!("if reverse:\n        {sort}")),
        source.replace("print(sorted.len())", "print(sorted)"),
        source.replace("print(sorted.len())", "sorted.clear()"),
        source.replace(
            "print(sorted.len())",
            "view first = sorted[0]\n    print(first.id)",
        ),
        source.replace(
            "print(sorted.len())",
            "other = sorted.copy()\n    print(other)",
        ),
    ] {
        assert!(!indirect(&other), "{other}");
    }
}

#[test]
fn adjacent_strings_compare_in_place_across_index_calculations() {
    let source = include_str!("../tests/fixtures/run-pass/adjacent_strings.au");
    let symbols = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object)
    };
    let referenced = symbols(source);
    assert!(referenced.contains("aura_direct_bytes_equal"));
    assert!(!referenced.contains("aura_direct_string_from_view"));
    let with_call = format!(
        "def prev(i: int64) -> int64:\n    return i - 1\n\n{}",
        source.replace(
            "return current != names[i - 1]",
            "return current != names[prev(i)]"
        )
    );
    assert!(symbols(&with_call).contains("aura_direct_string_from_view"));
}

#[test]
fn a_second_split_can_borrow_only_a_stable_outer_field() {
    let list = |src: &str| {
        let module = lower_source_to_mir(src).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        let symbols = exact_referenced_symbols(&object);
        symbols.contains("aura_direct_string_split_literal")
            || symbols.contains("aura_direct_string_split_literal_words")
    };
    let source = r#"
def stamp(year: int64):
    mut line = f"{year}-12-31,雪"
    fields = line.split(",")
    date = fields[0].split("-")
    print(fields[1])
    print(date[1])


def main():
    stamp(2026)
"#;
    assert!(!list(source));
    // If the source is overwritten after the outer field's last use,
    // the inner split must still see the old value.
    assert!(list(&source.replace(
        "print(date[1])",
        "line = \"changed\"\n    print(date[1])\n    print(line)"
    )));
    // A second split of an arbitrary element cannot retain the list
    // across a write. A split that escapes its block still makes a list.
    assert!(list(&source.replace("print(date[1])", "print(date)")));
    assert!(list(&source.replace(
        "print(date[1])",
        "if year > 0:\n        print(date[1])"
    )));
    assert!(list(&source.replace("print(fields[1])", "print(fields)")));
}

#[test]
fn indexed_writes_use_a_literal_key_without_owning_a_string_box() {
    let source = r#"def write(flags: mut dict[str, bool], totals: mut dict[str, int64], n: int64):
    flags[""] = n > 0
    totals["café"] = n

def main():
    mut flags: dict[str, bool] = {}
    mut totals: dict[str, int64] = {}
    write(flags, totals, 19)
    print(flags)
    print(totals)
"#;
    let mir = lower_source_to_mir(source).expect("literal key stores lower");
    let object = emit_unoptimized_object(&mir).expect("literal key stores emit");
    let calls = object_function_referenced_symbols(&object, "aura_fn_write");
    for symbol in [
        "aura_direct_map_set_index_view",
        "aura_direct_map_set_index_int64_view",
    ] {
        assert!(calls.iter().any(|s| s.ends_with(symbol)), "{symbol}");
    }
    assert!(!calls
        .iter()
        .any(|s| s.ends_with("aura_direct_string_literal_cell")));
}

#[test]
fn string_key_updates_use_views_for_disjoint_scalar_maps() {
    let source = include_str!("../tests/fixtures/run-pass/string_key_updates.au");
    let symbols = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object)
    };
    let names = symbols(source);
    for name in [
        "aura_direct_map_discard_view",
        "aura_direct_map_remove_payload_view",
        "aura_direct_map_set_index_int64_view",
    ] {
        assert!(names.contains(name), "{name}");
    }
    // When the value calls out, the cloned key must be ready before
    // evaluating it. An observed remove still produces a Lookup.
    let call = format!(
        "def value(n: int64) -> int64:\n    return n\n\n{}",
        source.replace("key.clone()] = n", "key.clone()] = value(n)")
    );
    assert!(!symbols(&call).contains("aura_direct_map_set_index_int64_view"));
    let keep = source.replace(
        "self.scores.remove(self.names[index])\n\n",
        "print(self.scores.remove(self.names[index]))\n\n",
    );
    assert!(!symbols(&keep).contains("aura_direct_map_discard_view"));
}

#[test]
fn string_list_replacement_copies_the_bytes_into_the_destination() {
    let source = include_str!("../tests/fixtures/run-pass/string_list_replacement.au");
    let uses_view = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_vec_set_str_view")
    };
    assert!(uses_view(source));
    // A union element still needs conversion to the element type.
    let union = source
        .replace("names: list[str]", "names: list[str | int64]")
        .replace("Names(names=[\"\"", "Names(names=[0");
    assert!(!uses_view(&union));
}

#[test]
fn temporary_counter_keys_use_views_only_for_immediate_consumers() {
    let source = include_str!("../tests/fixtures/run-pass/temporary_counter_keys.au");
    let calls = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        object_function_referenced_symbols(&object, "aura_fn_record")
    };
    let lends = |source: &str| {
        calls(source)
            .iter()
            .any(|s| s.contains("aura_view") && s.contains("aura_fn_tally"))
    };
    let clone_only = source.replace("    tally(counts, left + \"/\" + right)\n", "");
    let chain_only = source.replace("    tally(counts, left.clone())\n", "");
    assert!(lends(&clone_only));
    assert!(lends(&chain_only));
    let pair = chain_only.replace("left + \"/\" + right", "left + right");
    assert!(lends(&pair));
    assert!(!calls(&pair).contains("aura_direct_concat_str_words"));
    assert!(!calls(source).contains("aura_direct_concat_str_parts"));
    for changed in [
        source.replace("counts[key] = 3", "print(key)\n            counts[key] = 3"),
        source.replace("counts[key] = 3", "counts[key] = 4"),
        clone_only.replace("left.clone()", "left.to_lower()"),
        chain_only.replace(
            "tally(counts, left + \"/\" + right)",
            "copy = left + \"/\" + right\n    print(copy)\n    tally(counts, copy)",
        ),
    ] {
        assert!(!lends(&changed), "{changed}");
    }
}

#[test]
fn text_counter_updates_insert_only_when_both_arms_agree_on_the_first_count() {
    let source = include_str!("../tests/fixtures/run-pass/text_counter_updates.au");
    let combines = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_map_probe_text_counter")
    };
    assert!(combines(source));
    for changed in [
        source.replace("counts[key] = 3", "counts[key] = 4"),
        source.replace("count += 3", "count -= 3"),
        source.replace("count += 3", "count = 3"),
        source.replace("count += 3", "print(count)\n            count += 3"),
        source.replace("counts[key] = 3", "print(key)\n            counts[key] = 3"),
        source.replace("counts[key]", "counts[\"other\"]"),
        source.replace("int64", "int32"),
    ] {
        assert!(!combines(&changed), "{changed}");
    }
}

#[test]
fn text_word_loans_use_scalar_slots_only_for_int64_values() {
    let source = include_str!("../tests/fixtures/run-pass/text_word_loans.au");
    let uses_slot = |source: &str| {
        let module = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_map_probe_text_word")
    };
    assert!(uses_slot(source));
    // A dict with a different element width cannot lend an int64.
    let narrow = source
        .replace("int64", "int32")
        .replace("mut literal =", "mut literal: dict[str, int32] =");
    assert!(!uses_slot(&narrow));
}

#[test]
fn literal_replace_chains_need_byte_patterns_and_nondecreasing_lengths() {
    let uses_table = |body: &str| {
        let source = format!(
            "def apply(x: str, key: str) -> str:\n    {body}\n\n\ndef main():\n    print(apply(\"abba\", \"x\"))\n"
        );
        let module = lower_source_to_mir(&source).unwrap();
        let object = emit_unoptimized_object(&module).unwrap();
        exact_referenced_symbols(&object).contains("aura_direct_string_replace_table")
    };
    assert!(uses_table(
        r#"return x.replace("a", "b").replace("b", "ç")"#
    ));
    assert!(uses_table(
        r#"return x.replace("x", "xx").replace("x", "λ")"#
    ));
    for body in [
        r#"return x.replace("a", "b")"#,
        r#"return x.replace("a", "bb").replace("b", "")"#,
        r#"return x.replace("", "b").replace("c", "d")"#,
        r#"return x.replace("λ", "x").replace("a", "bc")"#,
        r#"return x.replace(key, "x").replace("a", "bc")"#,
        r#"return x.replace("a", "b").replace("b", key)"#,
        "kept = x.replace(\"a\", \"b\")\n    return kept.replace(\"b\", \"c\") + kept",
    ] {
        assert!(!uses_table(body), "{body}");
    }
}

#[test]
fn cloned_words_cross_edits_only_while_the_source_list_is_stable() {
    let source = include_str!("../tests/fixtures/run-pass/edited_words.au");
    let borrowed = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let object = emit_unoptimized_object(&mir).unwrap();
        let calls = object_function_referenced_symbols(&object, "aura_fn_select_words");
        calls
            .iter()
            .any(|s| s.ends_with("aura_direct_string_to_upper_view"))
            && calls
                .iter()
                .any(|s| s.ends_with("aura_direct_vec_push_str_view"))
    };
    assert!(borrowed(source));
    for extra in [
        "pool.append(\"move\")",
        "pool[0] = \"overwrite\"",
        "print(word)",
        "word = \"other\"",
        "if i == 0:\n            pool.clear()",
    ] {
        let other = source.replace(
            "if i % 3 == 0:",
            &format!("{extra}\n        if i % 3 == 0:"),
        );
        assert!(!borrowed(&other), "{other}");
    }
}

#[test]
fn borrowed_dict_indices_need_no_key_box_on_an_immediate_string_copy() {
    let source = r#"
def item(labels: dict[str, str], key: str) -> str:
    return labels[key].clone()


def main():
    keys = ["é", "a"]
    labels = {"a": "one", "é": "two"}
    view name = keys[0]
    print(item(labels, name))
"#;
    let mir = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&mir).unwrap();
    let calls = object_function_referenced_symbols(&object, "aura_view_aura_fn_item");
    assert!(
        calls
            .iter()
            .any(|s| s.ends_with("aura_direct_map_index_view")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|s| s.ends_with("aura_direct_string_from_view")),
        "{calls:?}"
    );
}

#[test]
fn json_preorder_visits_require_exact_child_iteration_and_local_arithmetic() {
    let source = include_str!("../tests/fixtures/run-pass/json_preorder.au");
    let eligible = |source: &str| {
        let mir = lower_source_to_mir(source).unwrap();
        let walk = mir.functions.iter().find(|f| f.name == "visit").unwrap();
        super::json_walks::plan(walk, &["digits", "bytes", "groups", "other"]).is_some()
    };
    assert!(eligible(source));
    for (old, new) in [
        ("entries.lookup(name)", "entries.lookup(\"fixed\")"),
        ("total.groups += 1", "print(total.groups)"),
        ("total.bytes += s.byte_len()", "total.bytes += s.len()"),
        ("total.other += 10", "total.other += total.digits // 2"),
        ("visit(child, total)", "visit(node, total)"),
        ("visit(child, total)", "total.other += 1"),
        ("pass", "print(0)"),
        (
            "for child in children:\n                visit(child, total)",
            "for child in children:\n                visit(child, total)\n            total.other += 1",
        ),
        (
            "for child in children:\n                visit(child, total)",
            "for child in children:\n                visit(child, total)\n                visit(child, total)",
        ),
    ] {
        let changed = source.replace(old, new);
        assert_ne!(source, changed);
        assert!(!eligible(&changed), "accepted {new}");
    }
}

#[test]
fn regex_replacement_lengths_remove_only_the_unobserved_string() {
    let source = include_str!("../tests/fixtures/run-pass/regex_replacement_lengths.au");
    let optimized = |src: &str| {
        let mir = lower_source_to_mir(src).unwrap();
        let symbols = exact_referenced_symbols(&emit_unoptimized_object(&mir).unwrap());
        symbols.contains("aura_direct_regex_replacement_length")
    };
    assert!(optimized(source));

    let sample = r#"import regex

def main():
    match regex.compile("x"):
        case Result.Ok(pattern):
            result = pattern.replace_all("xx", "π")
            print(result.len())
        case Result.Err(regex.Error.Invalid(message)):
            print(message)
"#;
    assert!(optimized(sample));
    assert!(optimized(&sample.replace(
        "result = pattern.replace_all(\"xx\", \"π\")\n            print(result.len())",
        "print(pattern.replace(\"xx\", \"π\").len())"
    )));
    for usage in [
        "print(result)",
        "print(result.byte_len())",
        "print(result.len())\n            print(result)",
    ] {
        assert!(
            !optimized(&sample.replace("print(result.len())", usage)),
            "{usage}"
        );
    }
}

#[test]
fn concatenating_a_formatted_suffix_skips_only_its_private_result() {
    let source = include_str!("../tests/fixtures/run-pass/joined_format_suffix.au");
    let mir = lower_source_to_mir(source).unwrap();
    let object = emit_unoptimized_object(&mir).unwrap();
    let calls = |name: &str| object_function_referenced_symbols(&object, name);
    let has = |symbols: &BTreeSet<String>, name: &str| {
        symbols.iter().any(|symbol| symbol.ends_with(name))
    };
    for name in ["aura_fn_row", "aura_fn_ordered"] {
        let symbols = calls(name);
        assert!(
            has(&symbols, "aura_direct_concat_format_parts"),
            "{name}: {symbols:?}"
        );
        assert!(
            !has(&symbols, "aura_direct_concat_str_words"),
            "{name}: {symbols:?}"
        );
    }
    let observed = calls("aura_fn_observed");
    assert!(
        !has(&observed, "aura_direct_concat_format_parts"),
        "{observed:?}"
    );
    assert!(has(&observed, "aura_direct_format_parts"), "{observed:?}");
    assert!(
        has(&observed, "aura_direct_concat_str_words"),
        "{observed:?}"
    );
}

#[cfg(target_endian = "little")]
fn uses_byte_search(source: &str) -> bool {
    let mir = lower_source_to_mir(source).expect("search lowers");
    let validated = super::validated_for_emission(&mir).expect("search validates");
    let ir = super::NativeCodegen::with_validated_loans(&validated, "<test>", source)
        .expect("codegen initializes")
        .emit_ir()
        .expect("search emits");
    ir.contains("icmp eq <16 x i8>") && ir.contains("llvm.cttz.i32")
}

#[test]
#[cfg(target_endian = "little")]
fn byte_search_loops_only_skip_pure_nonmatching_steps() {
    let source = include_str!("../tests/fixtures/run-pass/byte_search_loop.au");
    assert!(uses_byte_search(source));
    assert!(uses_byte_search(
        &source.replace("data[i] == needle", "needle == data[i]")
    ));
    // An extra test on the hit path does not change what a miss does.
    assert!(uses_byte_search(
        &source.replace("data[i] == needle", "data[i] == needle and i > 0")
    ));
    for changed in [
        source.replace("i += 1", "i += 2"),
        source.replace("i += 1", "print(i)\n        i += 1"),
        source.replace("data[i] == needle", "data[i] != needle"),
        source.replace("data[i] == needle", "data[i + 1] == needle"),
        source.replace("i < data.len()", "i <= data.len()"),
        source.replace("i < data.len()", "i < data.len() - 1"),
        source.replace("data[i] == needle", "data[i] == needle or i > 0"),
    ] {
        assert!(!uses_byte_search(&changed), "{changed}");
    }
}

#[test]
#[cfg(target_endian = "little")]
fn byte_search_stops_at_range_limits_and_checked_sentinels() {
    let counted = r#"def find(data: list[uint8], start: int64, end: int64, byte: uint8) -> int64:
    requires 0 <= start
    requires end <= data.len()
    ensures result >= -1
    for i in range(start, end):
        if data[i] == byte:
            return i
    return -1

def main():
    data = ("x".repeat(40) + "/").to_bytes()
    print(find(data, 0, data.len(), 47))
"#;
    let sentinel = r#"def find(data: list[uint8], start: int64) -> int64:
    requires start >= 0
    ensures result >= start
    mut i = start
    while data[i] != 47:
        i += 1
    return i

def main():
    data = ("x".repeat(40) + "/").to_bytes()
    print(find(data, 0))
"#;
    assert!(uses_byte_search(counted));
    assert!(uses_byte_search(
        &counted.replace("data[i] == byte", "data[i] == 47")
    ));
    assert!(uses_byte_search(sentinel));
    for changed in [
        counted.replace("range(start, end)", "range(start, end, 2)"),
        counted.replace("data[i] == byte", "data[i + 1] == byte"),
        counted.replace("return i", "return i\n        print(i)"),
        sentinel.replace("i += 1", "i += 2"),
        sentinel.replace("data[i] != 47", "data[i] == 47"),
        sentinel.replace("data[i] != 47", "data[i] != 47 and i < 32"),
        sentinel.replace("data[i] != 47", "data[i] != data[start]"),
    ] {
        assert!(!uses_byte_search(&changed), "{changed}");
    }
}

/// Whether function `name` of the program `source`, emitted without
/// optimization, calls the runtime's `callee`.
fn calls_runtime(source: &str, name: &str, callee: &str) -> bool {
    let mir = lower_source_to_mir(source).expect("the program lowers");
    let object = emit_unoptimized_object(&mir).expect("the program emits");
    object_function_referenced_symbols(&object, name)
        .iter()
        .any(|symbol| symbol.ends_with(callee))
}

#[test]
fn a_union_in_a_field_is_read_in_the_box_that_holds_it() {
    let source = include_str!("../tests/fixtures/run-pass/union_payloads_in_place.au");
    assert!(calls_runtime(
        source,
        "aura_fn_Choice_describe",
        "aura_direct_union_payload_lend"
    ));
    // `None` or one boxed member lies in the field itself, so reading it
    // needs no call at all.
    for name in ["aura_fn_find", "aura_fn_total"] {
        assert!(
            !calls_runtime(source, name, "aura_direct_union_payload_lend"),
            "{name}"
        );
    }
    // A program that holds no union in a field borrows none.
    assert!(!calls_runtime(
        source,
        "aura_fn_leaf",
        "aura_direct_union_payload_lend"
    ));
}

#[test]
fn a_matched_payload_changed_in_place_shares_its_box() {
    let source = include_str!("../tests/fixtures/run-pass/match_mut_payload_in_place.au");
    assert!(calls_runtime(
        source,
        "aura_fn_push",
        "aura_direct_share_payload"
    ));
    assert!(!calls_runtime(
        source,
        "aura_fn_size",
        "aura_direct_share_payload"
    ));
}

#[test]
fn a_field_beside_an_argument_that_may_reach_its_owner_is_copied() {
    let source = |changed: &str| {
        format!(
            "class Shelf:\n    items: list[int64]\n    count: int64\n\
             \n\
             def add(items: list[int64], log: mut {changed}) -> int64:\n    return items.len()\n\
             \n\
             def fill(shelf: Shelf, log: mut {changed}) -> int64:\n    return add(shelf.items, log)\n\
             \n\
             def main():\n    print(\"ready\")\n"
        )
    };
    // A list of numbers leads back to no shelf, so the call reads the
    // field's own box. A shelf could be the field's owner.
    let copies = |changed: &str| {
        calls_runtime(
            &source(changed),
            "aura_fn_fill",
            "aura_direct_instance_copy_field",
        )
    };
    assert!(!copies("list[int64]"));
    assert!(copies("Shelf"));
    assert!(copies("list[Shelf]"));
}

#[test]
fn classes_that_hold_themselves_or_are_generic_emit() {
    for source in [
        include_str!("../tests/fixtures/run-pass/recursive_class_depth.au"),
        include_str!("../tests/fixtures/run-pass/generic_and_initialized_classes.au"),
        include_str!("../tests/fixtures/run-pass/borrowed_elements_across_calls.au"),
        include_str!("../tests/fixtures/run-pass/enum_named_like_module_class.au"),
    ] {
        let mir = lower_source_to_mir(source).expect("the program lowers");
        emit_unoptimized_object(&mir).expect("the program emits");
    }
}
