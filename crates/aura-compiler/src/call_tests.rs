use crate::ast::{Argument, Expr, ExprKind, Param, ParamMode, ReceiverKind, TypeRef};
use crate::diag::Span;

use super::{
    bind_call_arguments, callable_params_from_decl, format_argument_count,
    BuiltinAssociatedFunction, BuiltinClassConstructor, BuiltinFunction, BuiltinMember,
    CallConvention, CallableParam, ALL_BUILTIN_ASSOCIATED_FUNCTIONS, ALL_BUILTIN_FUNCTIONS,
};

fn dummy_arg(name: Option<&str>) -> Argument {
    Argument {
        name: name.map(|value| value.to_string()),
        value: Expr {
            kind: ExprKind::Int(1),
            span: Span::new(1, 1),
        },
        span: Span::new(1, 1),
    }
}

fn dummy_type(name: &str) -> TypeRef {
    TypeRef::named(name, vec![], false, Span::new(1, 1))
}

#[test]
fn positional_or_named_binding_orders_arguments() {
    let params = [
        CallableParam::required("left"),
        CallableParam::required("right"),
    ];
    let args = [dummy_arg(None), dummy_arg(Some("right"))];
    let ordered = bind_call_arguments(
        "function `add`",
        &params,
        &args,
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .expect("binding should succeed");

    assert!(ordered[0].is_some());
    assert!(ordered[1].is_some());
    assert_eq!(ordered[1].unwrap().name.as_deref(), Some("right"));
}

#[test]
fn keyword_only_binding_rejects_positional_arguments() {
    let params = [CallableParam::required("value")];
    let error = bind_call_arguments(
        "class constructor `Box`",
        &params,
        &[dummy_arg(None)],
        Span::new(1, 1),
        CallConvention::KeywordOnly,
    )
    .expect_err("binding should fail");

    assert!(error.message.contains("must be named"));
}

#[test]
fn callable_params_follow_default_presence() {
    let params = vec![
        Param {
            keyword_only: false,
            name: "required".to_string(),
            mode: ParamMode::Default,
            ty: dummy_type("int32"),
            default: None,
            span: Span::new(1, 1),
        },
        Param {
            keyword_only: false,
            name: "optional".to_string(),
            mode: ParamMode::Default,
            ty: dummy_type("int32"),
            default: Some(Expr {
                kind: ExprKind::Int(1),
                span: Span::new(1, 1),
            }),
            span: Span::new(1, 1),
        },
    ];

    let callable = callable_params_from_decl(&params);
    assert_eq!(callable[0], CallableParam::required("required"));
    assert_eq!(callable[1], CallableParam::optional("optional"));
}

#[test]
fn bind_call_arguments_reports_named_binding_errors() {
    let params = [
        CallableParam::required("left"),
        CallableParam::optional("right"),
    ];

    let duplicate = bind_call_arguments(
        "function `pair`",
        &params,
        &[dummy_arg(Some("left")), dummy_arg(Some("left"))],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert_eq!(duplicate.code, "AU2004");
    assert!(duplicate.message.contains("provided more than once"));

    let unknown = bind_call_arguments(
        "function `pair`",
        &params,
        &[dummy_arg(Some("missing"))],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert_eq!(unknown.code, "AU2004");
    assert!(unknown.message.contains("has no parameter named"));

    let missing = bind_call_arguments(
        "function `pair`",
        &params,
        &[],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert!(missing.message.contains("missing required argument"));

    let positional_after_named = bind_call_arguments(
        "function `pair`",
        &params,
        &[dummy_arg(Some("right")), dummy_arg(None)],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert!(positional_after_named
        .message
        .contains("positional arguments must come before named arguments"));

    let positional_only_named = bind_call_arguments(
        "builtin `channel`",
        &[CallableParam::required("value")],
        &[dummy_arg(Some("value"))],
        Span::new(1, 1),
        CallConvention::PositionalOnly,
    )
    .unwrap_err();
    assert!(positional_only_named
        .message
        .contains("does not take keyword arguments"));

    let too_many = bind_call_arguments(
        "function `pair`",
        &params,
        &[dummy_arg(None), dummy_arg(None), dummy_arg(None)],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert!(too_many.message.contains("expects 2 arguments, found 3"));

    let overlap = bind_call_arguments(
        "function `pair`",
        &params,
        &[dummy_arg(None), dummy_arg(Some("left"))],
        Span::new(1, 1),
        CallConvention::PositionalOrNamed,
    )
    .unwrap_err();
    assert_eq!(overlap.code, "AU2004");
    assert!(overlap.message.contains("provided more than once"));
}

#[test]
fn builtin_function_metadata_and_binding_surface_are_stable() {
    for builtin in ALL_BUILTIN_FUNCTIONS {
        assert_eq!(BuiltinFunction::from_name(builtin.name()), Some(*builtin));
        assert!(!builtin.detail().is_empty());
        assert!(!builtin.docs().is_empty());
    }
    assert_eq!(BuiltinFunction::from_name("missing_builtin"), None);

    let range_two_args_input = [dummy_arg(Some("start")), dummy_arg(Some("stop"))];
    let range_two_args = BuiltinFunction::Range
        .bind_args(&range_two_args_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(range_two_args.len(), 2);

    let range_one_arg_input = [dummy_arg(None)];
    let range_one_arg = BuiltinFunction::Range
        .bind_args(&range_one_arg_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(range_one_arg.len(), 1);

    let range_error = BuiltinFunction::Range
        .bind_args(
            &[
                dummy_arg(None),
                dummy_arg(None),
                dummy_arg(None),
                dummy_arg(None),
            ],
            Span::new(1, 1),
        )
        .unwrap_err();
    assert!(range_error.message.contains("expects 1 to 3 arguments"));

    let wait_one_arg_input = [dummy_arg(None)];
    let wait_any_one_arg = BuiltinFunction::WaitAny
        .bind_args(&wait_one_arg_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(wait_any_one_arg.len(), 2);

    let wait_two_arg_input = [dummy_arg(None), dummy_arg(Some("timeout"))];
    let wait_all_two_arg = BuiltinFunction::WaitAll
        .bind_args(&wait_two_arg_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(wait_all_two_arg.len(), 2);

    let wait_error = BuiltinFunction::WaitAny
        .bind_args(
            &[dummy_arg(None), dummy_arg(None), dummy_arg(None)],
            Span::new(1, 1),
        )
        .unwrap_err();
    assert!(wait_error
        .message
        .contains("`wait_any` expects 2 arguments"));

    let select_sources = [dummy_arg(None), dummy_arg(None), dummy_arg(None)];
    let selected = BuiltinFunction::Select
        .bind_args(&select_sources, Span::new(1, 1))
        .expect("select should accept one or more positional sources");
    assert_eq!(selected.len(), 3);
    assert_eq!(
        BuiltinFunction::Select.argument_passing(2),
        Some(ReceiverKind::Borrow)
    );
    let select_empty = BuiltinFunction::Select
        .bind_args(&[], Span::new(1, 1))
        .expect_err("select should require at least one source");
    assert_eq!(select_empty.code, "AU2004");
    let select_named = BuiltinFunction::Select
        .bind_args(&[dummy_arg(Some("source"))], Span::new(1, 1))
        .expect_err("select should reject named sources");
    assert_eq!(select_named.code, "AU2004");

    assert!(BuiltinFunction::YieldNow
        .bind_args(&[], Span::new(1, 1))
        .expect("yield_now should accept no arguments")
        .is_empty());
    let yield_arg = [dummy_arg(None)];
    let yield_error = BuiltinFunction::YieldNow
        .bind_args(&yield_arg, Span::new(1, 1))
        .expect_err("yield_now should reject arguments");
    assert_eq!(yield_error.code, "AU2004");
    assert!(yield_error
        .message
        .contains("`yield_now` expects 0 arguments, found 1"));
}

#[test]
fn builtin_function_bind_args_cover_remaining_variants() {
    for builtin in [
        BuiltinFunction::Print,
        BuiltinFunction::Sleep,
        BuiltinFunction::Abs,
        BuiltinFunction::Sqrt,
        BuiltinFunction::Round,
        BuiltinFunction::ParseInt32,
        BuiltinFunction::ParseInt64,
        BuiltinFunction::ParseFloat64,
        BuiltinFunction::Ord,
        BuiltinFunction::Chr,
    ] {
        let args = [dummy_arg(None)];
        let bound = builtin
            .bind_args(&args, Span::new(1, 1))
            .expect("builtin should bind");
        assert_eq!(bound.len(), 1);
    }

    for builtin in [
        BuiltinFunction::Min,
        BuiltinFunction::Max,
        BuiltinFunction::Divmod,
    ] {
        let args = [dummy_arg(None), dummy_arg(None)];
        let bound = builtin
            .bind_args(&args, Span::new(1, 1))
            .expect("builtin should bind");
        assert_eq!(bound.len(), 2);
    }

    let bound = BuiltinFunction::Cancelled
        .bind_args(&[], Span::new(1, 1))
        .expect("builtin should bind");
    assert!(bound.is_empty());

    for builtin in [BuiltinFunction::WaitAny, BuiltinFunction::WaitAll] {
        let args = [dummy_arg(None), dummy_arg(Some("timeout"))];
        let bound = builtin
            .bind_args(&args, Span::new(1, 1))
            .expect("builtin should bind");
        assert_eq!(bound.len(), 2);
    }
}

#[test]
fn call_binding_helpers_cover_argument_count_and_decl_metadata_paths() {
    let params = vec![Param {
        keyword_only: false,
        name: "value".to_string(),
        mode: ParamMode::Default,
        ty: dummy_type("str"),
        default: None,
        span: Span::new(2, 4),
    }];
    let callable = callable_params_from_decl(&params);
    assert_eq!(callable, vec![CallableParam::required("value")]);

    let single_error = bind_call_arguments(
        "builtin `print`",
        &[CallableParam::required("value")],
        &[dummy_arg(None), dummy_arg(None)],
        Span::new(1, 1),
        CallConvention::PositionalOnly,
    )
    .expect_err("too many arguments should fail");
    assert!(single_error.message.contains("expects 1 argument, found 2"));

    let zero_error = BuiltinFunction::Cancelled
        .bind_args(&[dummy_arg(None)], Span::new(1, 1))
        .expect_err("zero-arg builtin should reject positional args");
    assert!(zero_error.message.contains("expects 0 arguments, found 1"));
}

#[test]
fn call_metadata_helpers_cover_argument_count_and_doc_surface() {
    assert_eq!(format_argument_count(1), "1 argument");
    assert_eq!(format_argument_count(2), "2 arguments");

    assert_eq!(
        BuiltinFunction::ParseFloat64.detail(),
        "parse_float64(text: str) -> Result[float64, str]"
    );
    assert!(BuiltinFunction::WaitAny
        .docs()
        .contains("first task to complete"));

    assert_eq!(
        BuiltinMember::StringContains.detail(),
        "contains(text: str) -> bool"
    );
    assert_eq!(
        BuiltinMember::StringToBytes.detail(),
        "to_bytes() -> list[uint8]"
    );
    assert_eq!(
        BuiltinMember::StringToBytes.receiver_passing(),
        ReceiverKind::Borrow
    );
    assert_eq!(
        BuiltinMember::QueueTryPut.detail(),
        "try_put(value: own T) -> Result[None, SendError[T]] [T must be Transfer]"
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartSoon.detail(),
        "start_soon(function, own ...) -> None"
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.detail(),
        "start_with_stack(bytes: int64, function, own ...) -> Task[T]"
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartSoonWithStack.detail(),
        "start_soon_with_stack(bytes: int64, function, own ...) -> None"
    );
    assert!(BuiltinMember::TaskPoll.docs().contains("Poll.Unavailable"));
}

#[test]
fn associated_call_metadata_covers_duration_constructors_and_string_byte_decoding() {
    assert_eq!(
        ALL_BUILTIN_ASSOCIATED_FUNCTIONS,
        &[
            BuiltinAssociatedFunction::DurationMilliseconds,
            BuiltinAssociatedFunction::DurationSeconds,
            BuiltinAssociatedFunction::DurationMinutes,
            BuiltinAssociatedFunction::StringFromBytes,
            BuiltinAssociatedFunction::ArrayZeros,
            BuiltinAssociatedFunction::ArrayFull,
            BuiltinAssociatedFunction::ArrayFromVec,
            BuiltinAssociatedFunction::ListWithCapacity,
            BuiltinAssociatedFunction::DictWithCapacity,
            BuiltinAssociatedFunction::SetWithCapacity,
        ]
    );
    for (name, constructor) in [
        ("ms", BuiltinAssociatedFunction::DurationMilliseconds),
        ("seconds", BuiltinAssociatedFunction::DurationSeconds),
        ("minutes", BuiltinAssociatedFunction::DurationMinutes),
    ] {
        assert_eq!(
            BuiltinAssociatedFunction::resolve("Duration", name),
            Some(constructor)
        );
        assert_eq!(constructor.name(), name);
        assert!(constructor.detail().contains("value: int64"));
        assert!(constructor.detail().ends_with("-> Duration"));
        assert!(constructor.docs().contains("Duration"));

        let positional = [dummy_arg(None)];
        let bound = constructor
            .bind_args(&positional, Span::new(1, 1))
            .expect("Duration constructors accept one positional argument");
        assert_eq!(bound.len(), 1);
        assert!(bound[0].is_some());

        let named = [dummy_arg(Some("value"))];
        constructor
            .bind_args(&named, Span::new(1, 1))
            .expect("Duration constructors accept value=...");
        assert_eq!(
            constructor.argument_passing(0),
            Some(ReceiverKind::Borrow),
            "a bare Duration constructor value is a logical shared borrow"
        );
        assert_eq!(constructor.argument_name(0), Some("value"));

        let missing = constructor.bind_args(&[], Span::new(2, 3)).unwrap_err();
        assert!(missing
            .message
            .contains("missing required argument `value`"));
    }

    assert_eq!(
        BuiltinAssociatedFunction::resolve("Duration", "milliseconds"),
        None
    );
    let from_bytes = BuiltinAssociatedFunction::resolve("str", "from_bytes")
        .expect("str.from_bytes should have associated-function metadata");
    assert_eq!(from_bytes, BuiltinAssociatedFunction::StringFromBytes);
    assert_eq!(
        from_bytes.detail(),
        "from_bytes(bytes: list[uint8]) -> Result[str, bytes.Error]"
    );
    assert_eq!(from_bytes.argument_passing(0), Some(ReceiverKind::Borrow));
    assert_eq!(from_bytes.argument_passing(1), None);
    assert_eq!(from_bytes.argument_name(0), Some("bytes"));
    assert_eq!(from_bytes.argument_name(1), None);
    let named_bytes = [dummy_arg(Some("bytes"))];
    from_bytes
        .bind_args(&named_bytes, Span::new(1, 1))
        .expect("str.from_bytes accepts bytes=...");
    assert!(from_bytes
        .bind_args(&[dummy_arg(Some("encoding"))], Span::new(1, 1))
        .unwrap_err()
        .message
        .contains("has no parameter named `encoding`"));
    assert_eq!(
        BuiltinMember::resolve("Duration", "to_ms"),
        Some(BuiltinMember::DurationToMilliseconds)
    );
    assert_eq!(
        BuiltinMember::resolve("Duration", "to_seconds"),
        Some(BuiltinMember::DurationToSeconds)
    );
    assert_eq!(
        BuiltinMember::DurationToMilliseconds.detail(),
        "to_ms() -> float64"
    );
    assert_eq!(
        BuiltinMember::DurationToSeconds.detail(),
        "to_seconds() -> float64"
    );
    assert!(BuiltinMember::DurationToMilliseconds
        .docs()
        .contains("nearest representable"));
    assert!(BuiltinMember::DurationToSeconds
        .docs()
        .contains("nearest representable"));
}

#[test]
fn s1_frontend_canonical_collection_associated_metadata_is_exact_and_bindable() {
    for (owner, function, detail) in [
        (
            "list",
            BuiltinAssociatedFunction::ListWithCapacity,
            "with_capacity(minimum: int64) -> list[T]",
        ),
        (
            "dict",
            BuiltinAssociatedFunction::DictWithCapacity,
            "with_capacity(minimum: int64) -> dict[K, V]",
        ),
        (
            "set",
            BuiltinAssociatedFunction::SetWithCapacity,
            "with_capacity(minimum: int64) -> set[T]",
        ),
    ] {
        assert_eq!(
            BuiltinAssociatedFunction::resolve(owner, "with_capacity"),
            Some(function)
        );
        assert_eq!(function.owner_name(), owner);
        assert_eq!(function.detail(), detail);
        assert_eq!(
            function.docs(),
            "Creates an empty collection with at least the requested capacity."
        );
        let args = [dummy_arg(Some("minimum"))];
        let bound = function
            .bind_args(&args, Span::new(4, 7))
            .expect("minimum should bind by name");
        assert_eq!(
            bound[0].and_then(|arg| arg.name.as_deref()),
            Some("minimum")
        );
    }
}

#[test]
fn s1_frontend_canonical_membership_metadata_names_dict_and_set_behavior_plainly() {
    assert_eq!(
        BuiltinMember::MapSet.docs(),
        "Inserts or replaces `key`, returning the previous value as `Lookup[V]`."
    );
    assert_eq!(
        BuiltinMember::MapContainsKey.detail(),
        "contains(key: K) -> bool"
    );
    assert_eq!(
        BuiltinMember::MapContainsKey.docs(),
        "Returns true when the dict contains `key`."
    );
    assert_eq!(
        BuiltinMember::SetContains.detail(),
        "contains(value: T) -> bool"
    );
    assert_eq!(
        BuiltinMember::SetContains.docs(),
        "Returns true when the set contains `value`."
    );
}

#[test]
fn array_call_metadata_pins_constructors_members_and_integer_modes() {
    for (function, name, detail, argument_names) in [
        (
            BuiltinAssociatedFunction::ArrayZeros,
            "zeros",
            "zeros(shape: list[int64]) -> Array[T]",
            &["shape"][..],
        ),
        (
            BuiltinAssociatedFunction::ArrayFull,
            "full",
            "full(shape: list[int64], value: T) -> Array[T]",
            &["shape", "value"][..],
        ),
        (
            BuiltinAssociatedFunction::ArrayFromVec,
            "from_list",
            "from_list(values: list[T], shape: list[int64]) -> Array[T]",
            &["values", "shape"][..],
        ),
    ] {
        assert_eq!(
            BuiltinAssociatedFunction::resolve("Array", name),
            Some(function)
        );
        assert_eq!(function.owner_name(), "Array");
        assert_eq!(function.name(), name);
        assert_eq!(function.detail(), detail);
        let arguments = argument_names
            .iter()
            .map(|name| dummy_arg(Some(name)))
            .collect::<Vec<_>>();
        let bound = function
            .bind_args(&arguments, Span::new(1, 1))
            .expect("Array associated call should bind named arguments");
        assert_eq!(bound.len(), argument_names.len());
        for (index, name) in argument_names.iter().enumerate() {
            assert_eq!(function.argument_name(index), Some(*name));
            assert_eq!(function.argument_passing(index), Some(ReceiverKind::Borrow));
        }
    }
    for (member, receiver, name, detail) in [
        (
            BuiltinMember::ArrayShape,
            "Array",
            "shape",
            "shape() -> list[int64]",
        ),
        (
            BuiltinMember::ArrayGet,
            "Array",
            "get",
            "get(index: list[int64]) -> T | None",
        ),
        (
            BuiltinMember::ArraySet,
            "Array",
            "set",
            "set(index: list[int64], value: T) -> T | None",
        ),
        (
            BuiltinMember::ArrayMean,
            "Array",
            "mean",
            "mean(axis: int64 = whole Array) -> float64 | Array[float64]",
        ),
        (
            BuiltinMember::IntegerWrappingAdd,
            "int32",
            "wrapping_add",
            "wrapping_add(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingMul,
            "int64",
            "saturating_mul",
            "saturating_mul(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingShl,
            "int8",
            "wrapping_shl",
            "wrapping_shl(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingShr,
            "uint16",
            "wrapping_shr",
            "wrapping_shr(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingShl,
            "int128",
            "saturating_shl",
            "saturating_shl(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingShr,
            "uintsize",
            "saturating_shr",
            "saturating_shr(count: Self) -> Self",
        ),
    ] {
        assert_eq!(BuiltinMember::resolve(receiver, name), Some(member));
        assert_eq!(member.name(), name);
        assert_eq!(member.detail(), detail);
    }

    assert_eq!(
        BuiltinMember::ArraySet.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::ArrayFill.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::ArrayWrappingAdd.detail(),
        "wrapping_add(rhs: Array[T] | T) -> Array[T]"
    );
    assert_eq!(
        BuiltinMember::ArrayMap.detail(),
        "map[U](f: def(T) -> U) -> Array[U]"
    );
    assert_eq!(
        BuiltinMember::ArraySaturatingMul.detail(),
        "saturating_mul(rhs: Array[T] | T) -> Array[T]"
    );
}

#[test]
fn integer_and_array_arithmetic_hover_contracts_name_each_operation() {
    for (member, detail) in [
        (
            BuiltinMember::IntegerWrappingAdd,
            "wrapping_add(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingSub,
            "wrapping_sub(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingMul,
            "wrapping_mul(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingAdd,
            "saturating_add(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingSub,
            "saturating_sub(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingMul,
            "saturating_mul(rhs: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingShl,
            "wrapping_shl(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerWrappingShr,
            "wrapping_shr(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingShl,
            "saturating_shl(count: Self) -> Self",
        ),
        (
            BuiltinMember::IntegerSaturatingShr,
            "saturating_shr(count: Self) -> Self",
        ),
    ] {
        assert_eq!(member.detail(), detail);
        assert!(
            member.docs().contains("fixed-width integer arithmetic"),
            "{} should expose its overflow contract to hover",
            member.name()
        );
    }
    assert_eq!(
        BuiltinMember::IntegerWrappingShl.argument_name(0),
        Some("count")
    );
    assert_eq!(
        BuiltinMember::IntegerSaturatingShr.argument_passing(0),
        Some(ReceiverKind::Borrow)
    );

    for (member, expected) in [
        (BuiltinMember::ArrayLen, "total number"),
        (BuiltinMember::ArrayClone, "independent copy"),
        (BuiltinMember::ArrayGet, "`None` when out of bounds"),
        (BuiltinMember::ArrayFill, "every scalar"),
        (BuiltinMember::ArrayMin, "minimum"),
        (BuiltinMember::ArrayMax, "maximum"),
    ] {
        assert!(
            member.docs().contains(expected),
            "{} hover should describe its observable behavior",
            member.name()
        );
    }
}

#[test]
fn builtin_function_call_shapes_expose_bare_shared_argument_metadata() {
    for (builtin, positions) in [
        (BuiltinFunction::Range, &[0, 1][..]),
        (BuiltinFunction::Min, &[0, 1][..]),
        (BuiltinFunction::Max, &[0, 1][..]),
        (BuiltinFunction::Divmod, &[0, 1][..]),
        (BuiltinFunction::Round, &[0][..]),
    ] {
        for &position in positions {
            assert_eq!(
                builtin.argument_passing(position),
                Some(ReceiverKind::Borrow),
                "{} argument {position} must retain bare shared metadata",
                builtin.name()
            );
        }
    }
    assert_eq!(BuiltinFunction::Range.argument_name(0), Some("start"));
    assert_eq!(BuiltinFunction::Range.argument_name(1), Some("stop"));
    assert_eq!(BuiltinFunction::Min.argument_name(0), Some("left"));
    assert_eq!(BuiltinFunction::Max.argument_name(1), Some("right"));
    assert_eq!(BuiltinFunction::Divmod.argument_name(0), Some("left"));
    assert_eq!(BuiltinFunction::Divmod.argument_name(1), Some("right"));
    assert_eq!(BuiltinFunction::Round.argument_name(0), Some("value"));
}

#[test]
fn random_call_metadata_covers_opaque_construction_and_mutating_members() {
    let constructor = BuiltinClassConstructor::resolve("random", "Rng")
        .expect("random.Rng should have host constructor metadata");
    assert_eq!(constructor, BuiltinClassConstructor::RandomRng);
    assert_eq!(constructor.name(), "Rng");
    assert_eq!(constructor.detail(), "Rng(seed: int64) -> random.Rng");
    assert!(constructor.docs().contains("deterministic"));
    assert_eq!(
        constructor.argument_passing(0),
        Some(ReceiverKind::Borrow),
        "the bare copy seed must retain shared source semantics"
    );
    assert_eq!(constructor.argument_name(0), Some("seed"));
    assert_eq!(constructor.argument_passing(1), None);
    assert_eq!(BuiltinClassConstructor::resolve("random", "Missing"), None);

    let named_seed = [dummy_arg(Some("seed"))];
    let bound = constructor
        .bind_args(&named_seed, Span::new(1, 1))
        .expect("seed should bind by name");
    assert_eq!(bound.len(), 1);
    assert!(bound[0].is_some());
    assert!(constructor
        .bind_args(&[], Span::new(1, 1))
        .unwrap_err()
        .message
        .contains("missing required argument `seed`"));

    for (name, expected) in [
        ("next_int", BuiltinMember::RngNextInt),
        ("next_float", BuiltinMember::RngNextFloat),
        ("shuffle", BuiltinMember::RngShuffle),
    ] {
        assert_eq!(BuiltinMember::resolve("random.Rng", name), Some(expected));
        assert_eq!(
            BuiltinMember::resolve("Rng", name),
            None,
            "an unrelated user class named Rng must not acquire random.Rng metadata"
        );
    }
    assert_eq!(
        BuiltinMember::RngNextInt.detail(),
        "next_int(lo: int64, hi: int64) -> int64"
    );
    assert_eq!(
        BuiltinMember::RngNextFloat.detail(),
        "next_float() -> float64"
    );
    assert!(BuiltinMember::RngNextFloat
        .docs()
        .contains("half-open interval `[0, 1)`"));
    assert_eq!(
        BuiltinMember::RngShuffle.detail(),
        "shuffle(values: mut list[T]) -> None"
    );
    assert_eq!(
        BuiltinMember::RngNextInt.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::RngNextFloat.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::RngShuffle.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::RngShuffle.argument_passing(0),
        Some(ReceiverKind::BorrowMut)
    );

    let next_args = [dummy_arg(Some("hi")), dummy_arg(Some("lo"))];
    let ordered = BuiltinMember::RngNextInt
        .bind_args(&next_args, Span::new(1, 1))
        .expect("named bounds should bind in declaration order");
    assert_eq!(ordered[0].and_then(|arg| arg.name.as_deref()), Some("lo"));
    assert_eq!(ordered[1].and_then(|arg| arg.name.as_deref()), Some("hi"));

    let shuffle_args = [dummy_arg(Some("values"))];
    BuiltinMember::RngShuffle
        .bind_args(&shuffle_args, Span::new(1, 1))
        .expect("shuffle values should bind by name");
}

#[test]
fn builtin_member_call_shapes_declare_receiver_argument_and_variadic_passing() {
    assert_eq!(BuiltinFunction::Print.argument_passing(1), None);
    assert_eq!(BuiltinFunction::Print.argument_name(1), None);
    assert_eq!(BuiltinClassConstructor::RandomRng.argument_name(1), None);

    let owned = [
        (BuiltinMember::VecPush, 0),
        (BuiltinMember::VecSet, 1),
        (BuiltinMember::VecInsert, 1),
        (BuiltinMember::VecExtend, 0),
        (BuiltinMember::MapSet, 0),
        (BuiltinMember::MapSet, 1),
        (BuiltinMember::MapExtend, 0),
        (BuiltinMember::SetInsert, 0),
        (BuiltinMember::SetUpdate, 0),
        (BuiltinMember::QueuePut, 0),
        (BuiltinMember::QueueTryPut, 0),
        (BuiltinMember::QueueGetOr, 0),
        (BuiltinMember::TaskResultOr, 0),
        (BuiltinMember::ProcessSupervisorStart, 0),
        (BuiltinMember::ProcessSupervisorStart, 1),
        (BuiltinMember::ProcessSupervisorStart, 2),
        (BuiltinMember::ProcessSupervisorStart, 3),
        (BuiltinMember::ProcessSupervisorStart, 4),
        (BuiltinMember::ProcessSupervisorStart, 5),
        (BuiltinMember::ProcessSupervisorStart, 6),
        (BuiltinMember::ProcessSupervisorStart, 7),
        (BuiltinMember::ProcessSupervisorStart, 8),
        (BuiltinMember::ProcessSupervisorStart, 9),
        (BuiltinMember::ProcessSupervisorStart, 10),
        (BuiltinMember::HttpExchangeRespondText, 1),
        (BuiltinMember::HttpExchangeRespondText, 2),
        (BuiltinMember::HttpExchangeRespondBytes, 1),
        (BuiltinMember::HttpExchangeRespondBytes, 2),
    ];
    for (member, index) in owned {
        assert_eq!(
            member.argument_passing(index),
            Some(ReceiverKind::Value),
            "{} argument {index} must retain owned metadata",
            member.name()
        );
    }

    for (member, index) in [
        (BuiltinMember::VecContains, 0),
        (BuiltinMember::MapGet, 0),
        (BuiltinMember::MapRemove, 0),
        (BuiltinMember::SetContains, 0),
        (BuiltinMember::SetRemove, 0),
        (BuiltinMember::FileWriteAll, 0),
        (BuiltinMember::ProcessPipeWriteAll, 0),
    ] {
        assert_eq!(
            member.argument_passing(index),
            Some(ReceiverKind::Borrow),
            "{} argument {index} must remain a one-shot shared input",
            member.name()
        );
    }

    assert_eq!(
        BuiltinMember::TaskGroupStart.argument_passing(0),
        Some(ReceiverKind::Borrow)
    );
    assert_eq!(
        BuiltinMember::TaskGroupStart.variadic_argument_passing(),
        Some(ReceiverKind::Value)
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.argument_passing(0),
        Some(ReceiverKind::Borrow)
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.argument_passing(1),
        Some(ReceiverKind::Borrow)
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.variadic_argument_passing(),
        Some(ReceiverKind::Value)
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.argument_name(0),
        Some("bytes")
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.argument_name(1),
        Some("function")
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartWithStack.argument_name(2),
        Some("variadic argument")
    );
    assert_eq!(BuiltinMember::VecLen.argument_name(0), None);
    assert_eq!(
        BuiltinMember::VecPush.receiver_passing(),
        ReceiverKind::BorrowMut
    );
    assert_eq!(
        BuiltinMember::VecLen.receiver_passing(),
        ReceiverKind::Borrow
    );
    assert_eq!(
        BuiltinMember::VecSort.receiver_passing(),
        ReceiverKind::BorrowMut,
        "sort must mutate its list receiver"
    );
    for member in [BuiltinMember::VecMap, BuiltinMember::VecFilter] {
        assert_eq!(
            member.receiver_passing(),
            ReceiverKind::Borrow,
            "{} must retain its list receiver",
            member.name()
        );
        assert_eq!(
            member.argument_passing(0),
            Some(ReceiverKind::Borrow),
            "{} receives a shared function value",
            member.name()
        );
    }
    assert_eq!(
        BuiltinMember::VecSort.argument_passing(0),
        Some(ReceiverKind::Borrow)
    );
    assert_eq!(BuiltinMember::VecSort.argument_name(0), Some("key"));
    assert_eq!(BuiltinMember::VecMap.argument_name(0), Some("f"));
    assert_eq!(BuiltinMember::VecFilter.argument_name(0), Some("f"));
    assert_eq!(
        BuiltinMember::VecGet.argument_passing(0),
        Some(ReceiverKind::Borrow),
        "copy-only slots must preserve the non-consuming diagnostic path"
    );
    assert_eq!(BuiltinMember::VecPush.argument_passing(1), None);
    assert!(BuiltinMember::VecPush.detail().contains("own T"));
    assert!(BuiltinMember::MapSet.detail().contains("own K"));
    assert!(BuiltinMember::QueuePut.detail().contains("own T"));
}

#[test]
fn variadic_task_group_binding_preserves_order_and_rejects_keyword_arguments() {
    let positional = [dummy_arg(None), dummy_arg(None), dummy_arg(None)];
    let bound = BuiltinMember::TaskGroupStartSoon
        .bind_args(&positional, Span::new(1, 1))
        .expect("task-group variadic arguments should bind positionally");
    assert_eq!(bound.len(), positional.len());
    assert!(bound.iter().all(Option::is_some));

    let missing_function = BuiltinMember::TaskGroupStartSoon
        .bind_args(&[], Span::new(4, 9))
        .unwrap_err();
    assert_eq!(
        missing_function.message,
        "`start_soon` is missing required argument `function`"
    );

    let keyword = [dummy_arg(None), dummy_arg(Some("value"))];
    let keyword_error = BuiltinMember::TaskGroupStartSoon
        .bind_args(&keyword, Span::new(1, 1))
        .unwrap_err();
    assert_eq!(
        keyword_error.message,
        "`start_soon` does not take keyword arguments"
    );
    assert_eq!(keyword_error.span, Some(Span::new(1, 1)));
}

#[test]
fn builtin_member_metadata_resolution_and_binding_surface_are_stable() {
    let cases = [
        ("float64", "sqrt", BuiltinMember::FloatSqrt),
        ("int32", "to_string", BuiltinMember::ScalarToString),
        ("int8", "to_string", BuiltinMember::ScalarToString),
        ("int16", "to_string", BuiltinMember::ScalarToString),
        ("int64", "to_string", BuiltinMember::ScalarToString),
        ("int128", "to_string", BuiltinMember::ScalarToString),
        ("intsize", "to_string", BuiltinMember::ScalarToString),
        ("uint8", "to_string", BuiltinMember::ScalarToString),
        ("uint16", "to_string", BuiltinMember::ScalarToString),
        ("uint32", "to_string", BuiltinMember::ScalarToString),
        ("uint64", "to_string", BuiltinMember::ScalarToString),
        ("uint128", "to_string", BuiltinMember::ScalarToString),
        ("uintsize", "to_string", BuiltinMember::ScalarToString),
        ("float32", "to_string", BuiltinMember::ScalarToString),
        ("float64", "to_string", BuiltinMember::ScalarToString),
        ("bool", "to_string", BuiltinMember::ScalarToString),
        ("str", "len", BuiltinMember::StringLen),
        ("str", "byte_len", BuiltinMember::StringByteLen),
        ("str", "contains", BuiltinMember::StringContains),
        ("str", "starts_with", BuiltinMember::StringStartsWith),
        ("str", "ends_with", BuiltinMember::StringEndsWith),
        ("str", "split", BuiltinMember::StringSplit),
        ("str", "replace", BuiltinMember::StringReplace),
        ("str", "to_lower", BuiltinMember::StringToLower),
        ("str", "to_upper", BuiltinMember::StringToUpper),
        ("str", "strip_prefix", BuiltinMember::StringStripPrefix),
        ("str", "strip_suffix", BuiltinMember::StringStripSuffix),
        ("str", "trim", BuiltinMember::StringTrim),
        ("str", "join", BuiltinMember::StringJoin),
        ("str", "clone", BuiltinMember::StringClone),
        ("list", "len", BuiltinMember::VecLen),
        ("list", "is_empty", BuiltinMember::VecIsEmpty),
        ("list", "copy", BuiltinMember::VecClone),
        ("list", "append", BuiltinMember::VecPush),
        ("list", "pop", BuiltinMember::VecPop),
        ("list", "get", BuiltinMember::VecGet),
        ("list", "set", BuiltinMember::VecSet),
        ("list", "remove", BuiltinMember::VecRemove),
        ("list", "index", BuiltinMember::VecIndex),
        ("list", "count", BuiltinMember::VecCount),
        ("list", "swap", BuiltinMember::VecSwap),
        ("list", "contains", BuiltinMember::VecContains),
        ("list", "extend", BuiltinMember::VecExtend),
        ("list", "insert", BuiltinMember::VecInsert),
        ("list", "clear", BuiltinMember::VecClear),
        ("list", "reverse", BuiltinMember::VecReverse),
        ("list", "sort", BuiltinMember::VecSort),
        ("list", "map", BuiltinMember::VecMap),
        ("list", "filter", BuiltinMember::VecFilter),
        ("list", "reserve", BuiltinMember::VecReserve),
        ("dict", "len", BuiltinMember::MapLen),
        ("dict", "is_empty", BuiltinMember::MapIsEmpty),
        ("dict", "copy", BuiltinMember::MapClone),
        ("dict", "get", BuiltinMember::MapGet),
        ("dict", "remove", BuiltinMember::MapRemove),
        ("dict", "keys", BuiltinMember::MapKeys),
        ("dict", "values", BuiltinMember::MapValues),
        ("dict", "items", BuiltinMember::MapItems),
        ("dict", "clear", BuiltinMember::MapClear),
        ("dict", "update", BuiltinMember::MapExtend),
        ("dict", "reserve", BuiltinMember::MapReserve),
        ("set", "len", BuiltinMember::SetLen),
        ("set", "is_empty", BuiltinMember::SetIsEmpty),
        ("set", "copy", BuiltinMember::SetClone),
        ("set", "add", BuiltinMember::SetInsert),
        ("set", "remove", BuiltinMember::SetRemove),
        ("set", "discard", BuiltinMember::SetDiscard),
        ("set", "union", BuiltinMember::SetUnion),
        ("set", "intersection", BuiltinMember::SetIntersection),
        ("set", "difference", BuiltinMember::SetDifference),
        (
            "set",
            "symmetric_difference",
            BuiltinMember::SetSymmetricDifference,
        ),
        ("set", "is_subset", BuiltinMember::SetIsSubset),
        ("set", "is_superset", BuiltinMember::SetIsSuperset),
        ("set", "is_disjoint", BuiltinMember::SetIsDisjoint),
        ("set", "update", BuiltinMember::SetUpdate),
        ("set", "clear", BuiltinMember::SetClear),
        ("set", "reserve", BuiltinMember::SetReserve),
        ("Queue", "put", BuiltinMember::QueuePut),
        ("Queue", "try_put", BuiltinMember::QueueTryPut),
        ("Queue", "get", BuiltinMember::QueueGet),
        ("Queue", "close", BuiltinMember::QueueClose),
        ("Task", "result", BuiltinMember::TaskResult),
        ("TaskGroup", "start", BuiltinMember::TaskGroupStart),
        ("TaskGroup", "start_soon", BuiltinMember::TaskGroupStartSoon),
        (
            "TaskGroup",
            "start_with_stack",
            BuiltinMember::TaskGroupStartWithStack,
        ),
        (
            "TaskGroup",
            "start_soon_with_stack",
            BuiltinMember::TaskGroupStartSoonWithStack,
        ),
        ("TaskGroup", "cancel", BuiltinMember::TaskGroupCancel),
    ];

    for (receiver, name, member) in cases {
        assert_eq!(BuiltinMember::resolve(receiver, name), Some(member));
        assert_eq!(member.name(), name);
        assert!(!member.detail().is_empty());
        assert!(!member.docs().is_empty());
    }
    assert_eq!(BuiltinMember::resolve("list", "missing"), None);
    assert_eq!(BuiltinMember::resolve("dict", "contains"), None);
    assert_eq!(BuiltinMember::resolve("set", "contains"), None);
    assert_eq!(
        BuiltinMember::resolve_runtime("dict", "contains_key"),
        Some(BuiltinMember::MapContainsKey)
    );
    assert_eq!(
        BuiltinMember::resolve_runtime("set", "contains"),
        Some(BuiltinMember::SetContains)
    );
    assert_eq!(BuiltinMember::StringLen.detail(), "len() -> int64");
    assert!(BuiltinMember::StringLen.docs().contains("Unicode scalar"));
    assert!(BuiltinMember::StringLen.docs().contains("O(n)"));
    assert_eq!(BuiltinMember::StringByteLen.detail(), "byte_len() -> int64");
    assert!(BuiltinMember::StringByteLen.docs().contains("UTF-8 bytes"));
    assert!(BuiltinMember::StringByteLen.docs().contains("O(1)"));
    assert_eq!(BuiltinMember::VecLen.detail(), "len() -> int64");
    assert_eq!(
        BuiltinMember::VecSort.detail(),
        "sort(key: def(T) -> K = ..., reverse: bool = false, *, compare: def(T, T) -> int64 = ...) -> None"
    );
    assert_eq!(
        BuiltinMember::VecMap.detail(),
        "map(f: def(T) -> U) -> list[U]"
    );
    assert_eq!(
        BuiltinMember::VecFilter.detail(),
        "filter(f: def(T) -> bool) -> list[T]"
    );
    assert_eq!(BuiltinMember::MapLen.detail(), "len() -> int64");
    assert_eq!(BuiltinMember::SetLen.detail(), "len() -> int64");

    let positional_only_error = BuiltinMember::VecReverse
        .bind_args(&[dummy_arg(None)], Span::new(1, 1))
        .unwrap_err();
    assert!(positional_only_error
        .message
        .contains("expects 0 arguments, found 1"));

    let byte_len_error = BuiltinMember::StringByteLen
        .bind_args(&[dummy_arg(None)], Span::new(1, 1))
        .unwrap_err();
    assert!(byte_len_error
        .message
        .contains("expects 0 arguments, found 1"));

    let contains_args_input = [dummy_arg(Some("value"))];
    let contains_args = BuiltinMember::VecContains
        .bind_args(&contains_args_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(contains_args.len(), 1);

    let replace_args_input = [dummy_arg(Some("from")), dummy_arg(Some("to"))];
    let replace_args = BuiltinMember::StringReplace
        .bind_args(&replace_args_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(replace_args.len(), 2);

    let set_error = BuiltinMember::MapSet
        .bind_args(&[dummy_arg(Some("key"))], Span::new(1, 1))
        .unwrap_err();
    assert!(set_error
        .message
        .contains("missing required argument `value`"));

    let send_args_input = [dummy_arg(Some("value"))];
    let send_args = BuiltinMember::QueuePut
        .bind_args(&send_args_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(send_args.len(), 2);
    let try_send_args = BuiltinMember::QueueTryPut
        .bind_args(&send_args_input, Span::new(1, 1))
        .unwrap();
    assert_eq!(try_send_args.len(), 1);

    for member in [
        BuiltinMember::FloatSqrt,
        BuiltinMember::StringLen,
        BuiltinMember::StringByteLen,
        BuiltinMember::StringToLower,
        BuiltinMember::StringToUpper,
        BuiltinMember::StringTrim,
        BuiltinMember::VecLen,
        BuiltinMember::VecIsEmpty,
        BuiltinMember::VecClone,
        BuiltinMember::VecClear,
        BuiltinMember::MapLen,
        BuiltinMember::MapIsEmpty,
        BuiltinMember::MapClone,
        BuiltinMember::MapKeys,
        BuiltinMember::MapValues,
        BuiltinMember::MapItems,
        BuiltinMember::MapClear,
        BuiltinMember::SetLen,
        BuiltinMember::SetIsEmpty,
        BuiltinMember::SetClone,
        BuiltinMember::StringClone,
        BuiltinMember::QueueClose,
        BuiltinMember::TaskGroupCancel,
    ] {
        let bound = member
            .bind_args(&[], Span::new(1, 1))
            .expect("member should bind");
        assert!(bound.is_empty());
    }

    let pop_args = BuiltinMember::VecPop
        .bind_args(&[], Span::new(1, 1))
        .expect("list.pop should bind with an optional index slot");
    assert_eq!(pop_args.len(), 1);
    assert!(pop_args[0].is_none());

    let task_result_args = BuiltinMember::TaskResult
        .bind_args(&[], Span::new(1, 1))
        .expect("task.result should bind with an optional timeout slot");
    assert_eq!(task_result_args.len(), 1);

    for member in [
        BuiltinMember::StringContains,
        BuiltinMember::StringStartsWith,
        BuiltinMember::StringEndsWith,
        BuiltinMember::StringSplit,
        BuiltinMember::StringStripPrefix,
        BuiltinMember::StringStripSuffix,
        BuiltinMember::StringJoin,
        BuiltinMember::VecPush,
        BuiltinMember::VecGet,
        BuiltinMember::VecRemove,
        BuiltinMember::VecContains,
        BuiltinMember::VecExtend,
        BuiltinMember::MapGet,
        BuiltinMember::MapRemove,
        BuiltinMember::MapContainsKey,
        BuiltinMember::MapExtend,
        BuiltinMember::SetContains,
        BuiltinMember::SetInsert,
        BuiltinMember::SetRemove,
        BuiltinMember::SetUnion,
        BuiltinMember::SetIntersection,
        BuiltinMember::SetDifference,
        BuiltinMember::SetSymmetricDifference,
        BuiltinMember::SetIsSubset,
        BuiltinMember::SetIsSuperset,
        BuiltinMember::SetIsDisjoint,
        BuiltinMember::SetUpdate,
        BuiltinMember::StringCharAt,
        BuiltinMember::TaskGroupStartSoon,
    ] {
        let args = [dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("member should bind");
        assert_eq!(bound.len(), 1);
    }

    for member in [
        BuiltinMember::StringReplace,
        BuiltinMember::VecSet,
        BuiltinMember::VecSwap,
        BuiltinMember::VecInsert,
        BuiltinMember::MapSet,
    ] {
        let args = [dummy_arg(None), dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("member should bind");
        assert_eq!(bound.len(), 2);
    }
}

#[test]
fn list_indexed_mutation_hover_docs_match_runtime_behavior() {
    let swap_docs = BuiltinMember::VecSwap.docs();
    assert!(swap_docs.contains("runtime error"));
    assert!(!swap_docs.contains("returning `false`"));

    let insert_docs = BuiltinMember::VecInsert.docs();
    assert!(insert_docs.contains("Python-clamped"));
    assert!(!insert_docs.contains("runtime error"));
}

#[test]
fn builtin_member_io_network_and_process_metadata_is_stable() {
    let cases = [
        ("fs.File", "read_all", BuiltinMember::FileReadAll),
        ("fs.File", "read_bytes", BuiltinMember::FileReadBytes),
        ("fs.File", "read_line", BuiltinMember::FileReadLine),
        ("fs.File", "read_lines", BuiltinMember::FileReadLines),
        ("fs.File", "read_chunk", BuiltinMember::FileReadChunk),
        ("fs.File", "write_all", BuiltinMember::FileWriteAll),
        ("fs.File", "write_bytes", BuiltinMember::FileWriteBytes),
        ("fs.File", "flush", BuiltinMember::FileFlush),
        ("fs.File", "sync", BuiltinMember::FileSync),
        ("fs.File", "seek", BuiltinMember::FileSeek),
        ("fs.File", "seek_relative", BuiltinMember::FileSeekRelative),
        ("fs.File", "seek_from_end", BuiltinMember::FileSeekFromEnd),
        ("fs.File", "tell", BuiltinMember::FileTell),
        ("fs.File", "truncate", BuiltinMember::FileTruncate),
        ("fs.File", "close", BuiltinMember::FileClose),
        (
            "net.TcpListener",
            "accept",
            BuiltinMember::TcpListenerAccept,
        ),
        (
            "net.TcpListener",
            "local_addr",
            BuiltinMember::TcpListenerLocalAddr,
        ),
        ("net.TcpListener", "close", BuiltinMember::TcpListenerClose),
        ("net.TcpStream", "read_all", BuiltinMember::TcpStreamReadAll),
        (
            "net.TcpStream",
            "read_line",
            BuiltinMember::TcpStreamReadLine,
        ),
        (
            "net.TcpStream",
            "read_bytes",
            BuiltinMember::TcpStreamReadBytes,
        ),
        (
            "net.TcpStream",
            "read_exact",
            BuiltinMember::TcpStreamReadExact,
        ),
        (
            "net.TcpStream",
            "write_all",
            BuiltinMember::TcpStreamWriteAll,
        ),
        (
            "net.TcpStream",
            "write_bytes",
            BuiltinMember::TcpStreamWriteBytes,
        ),
        ("net.TcpStream", "flush", BuiltinMember::TcpStreamFlush),
        (
            "net.TcpStream",
            "local_addr",
            BuiltinMember::TcpStreamLocalAddr,
        ),
        (
            "net.TcpStream",
            "peer_addr",
            BuiltinMember::TcpStreamPeerAddr,
        ),
        (
            "net.TcpStream",
            "shutdown_read",
            BuiltinMember::TcpStreamShutdownRead,
        ),
        (
            "net.TcpStream",
            "shutdown_write",
            BuiltinMember::TcpStreamShutdownWrite,
        ),
        (
            "net.TcpStream",
            "shutdown_both",
            BuiltinMember::TcpStreamShutdownBoth,
        ),
        (
            "net.TcpStream",
            "set_nodelay",
            BuiltinMember::TcpStreamSetNodelay,
        ),
        ("net.TcpStream", "close", BuiltinMember::TcpStreamClose),
        (
            "net.UdpSocket",
            "send_text",
            BuiltinMember::UdpSocketSendText,
        ),
        (
            "net.UdpSocket",
            "send_bytes",
            BuiltinMember::UdpSocketSendBytes,
        ),
        ("net.UdpSocket", "recv", BuiltinMember::UdpSocketRecv),
        (
            "net.UdpSocket",
            "recv_from",
            BuiltinMember::UdpSocketRecvFrom,
        ),
        (
            "net.UdpSocket",
            "local_addr",
            BuiltinMember::UdpSocketLocalAddr,
        ),
        (
            "net.UdpSocket",
            "peer_addr",
            BuiltinMember::UdpSocketPeerAddr,
        ),
        ("net.UdpSocket", "close", BuiltinMember::UdpSocketClose),
        (
            "net.UdpDatagram",
            "address",
            BuiltinMember::UdpDatagramAddress,
        ),
        ("net.UdpDatagram", "bytes", BuiltinMember::UdpDatagramBytes),
        ("net.UdpDatagram", "text", BuiltinMember::UdpDatagramText),
        (
            "net.HttpListener",
            "accept",
            BuiltinMember::HttpListenerAccept,
        ),
        (
            "net.HttpListener",
            "local_addr",
            BuiltinMember::HttpListenerLocalAddr,
        ),
        (
            "net.HttpListener",
            "close",
            BuiltinMember::HttpListenerClose,
        ),
        (
            "net.HttpExchange",
            "method",
            BuiltinMember::HttpExchangeMethod,
        ),
        ("net.HttpExchange", "path", BuiltinMember::HttpExchangePath),
        (
            "net.HttpExchange",
            "headers",
            BuiltinMember::HttpExchangeHeaders,
        ),
        (
            "net.HttpExchange",
            "body_text",
            BuiltinMember::HttpExchangeBodyText,
        ),
        (
            "net.HttpExchange",
            "body_bytes",
            BuiltinMember::HttpExchangeBodyBytes,
        ),
        (
            "net.HttpExchange",
            "respond_text",
            BuiltinMember::HttpExchangeRespondText,
        ),
        (
            "net.HttpExchange",
            "respond_bytes",
            BuiltinMember::HttpExchangeRespondBytes,
        ),
        (
            "net.WebSocketListener",
            "accept",
            BuiltinMember::WebSocketListenerAccept,
        ),
        (
            "net.WebSocketListener",
            "local_addr",
            BuiltinMember::WebSocketListenerLocalAddr,
        ),
        (
            "net.WebSocket",
            "send_text",
            BuiltinMember::WebSocketSendText,
        ),
        (
            "net.WebSocket",
            "send_bytes",
            BuiltinMember::WebSocketSendBytes,
        ),
        (
            "net.WebSocket",
            "recv_text",
            BuiltinMember::WebSocketRecvText,
        ),
        (
            "net.WebSocket",
            "recv_bytes",
            BuiltinMember::WebSocketRecvBytes,
        ),
        ("net.WebSocket", "close", BuiltinMember::WebSocketClose),
        (
            "net.UnixListener",
            "accept",
            BuiltinMember::UnixListenerAccept,
        ),
        (
            "net.UnixListener",
            "close",
            BuiltinMember::UnixListenerClose,
        ),
        (
            "net.UnixStream",
            "read_line",
            BuiltinMember::UnixStreamReadLine,
        ),
        (
            "net.UnixStream",
            "read_exact",
            BuiltinMember::UnixStreamReadExact,
        ),
        (
            "net.UnixStream",
            "write_all",
            BuiltinMember::UnixStreamWriteAll,
        ),
        ("net.UnixStream", "close", BuiltinMember::UnixStreamClose),
        (
            "net.TlsListener",
            "accept",
            BuiltinMember::TlsListenerAccept,
        ),
        (
            "net.TlsListener",
            "local_addr",
            BuiltinMember::TlsListenerLocalAddr,
        ),
        ("net.TlsListener", "close", BuiltinMember::TlsListenerClose),
        (
            "net.TlsStream",
            "read_line",
            BuiltinMember::TlsStreamReadLine,
        ),
        (
            "net.TlsStream",
            "read_exact",
            BuiltinMember::TlsStreamReadExact,
        ),
        (
            "net.TlsStream",
            "write_all",
            BuiltinMember::TlsStreamWriteAll,
        ),
        ("net.TlsStream", "close", BuiltinMember::TlsStreamClose),
        ("process.Child", "stdin", BuiltinMember::ProcessChildStdin),
        ("process.Child", "stdout", BuiltinMember::ProcessChildStdout),
        ("process.Child", "stderr", BuiltinMember::ProcessChildStderr),
        ("process.Child", "wait", BuiltinMember::ProcessChildWait),
        (
            "process.Child",
            "wait_or_none",
            BuiltinMember::ProcessChildWaitOrNone,
        ),
        (
            "process.Child",
            "wait_ok",
            BuiltinMember::ProcessChildWaitOk,
        ),
        ("process.Child", "kill", BuiltinMember::ProcessChildKill),
        (
            "process.Child",
            "terminate",
            BuiltinMember::ProcessChildTerminate,
        ),
        ("process.Child", "close", BuiltinMember::ProcessChildClose),
        (
            "process.Pipe",
            "read_all",
            BuiltinMember::ProcessPipeReadAll,
        ),
        (
            "process.Pipe",
            "read_line",
            BuiltinMember::ProcessPipeReadLine,
        ),
        (
            "process.Pipe",
            "read_bytes",
            BuiltinMember::ProcessPipeReadBytes,
        ),
        (
            "process.Pipe",
            "write_all",
            BuiltinMember::ProcessPipeWriteAll,
        ),
        (
            "process.Pipe",
            "write_bytes",
            BuiltinMember::ProcessPipeWriteBytes,
        ),
        ("process.Pipe", "flush", BuiltinMember::ProcessPipeFlush),
        ("process.Pipe", "close", BuiltinMember::ProcessPipeClose),
        (
            "process.Completed",
            "status",
            BuiltinMember::ProcessCompletedStatus,
        ),
        (
            "process.Completed",
            "success",
            BuiltinMember::ProcessCompletedSuccess,
        ),
        (
            "process.Completed",
            "stdout",
            BuiltinMember::ProcessCompletedStdout,
        ),
        (
            "process.Completed",
            "stdout_bytes",
            BuiltinMember::ProcessCompletedStdoutBytes,
        ),
        (
            "process.Completed",
            "stderr",
            BuiltinMember::ProcessCompletedStderr,
        ),
        (
            "process.Completed",
            "stderr_bytes",
            BuiltinMember::ProcessCompletedStderrBytes,
        ),
        (
            "process.Completed",
            "check",
            BuiltinMember::ProcessCompletedCheck,
        ),
        (
            "process.Supervisor",
            "start",
            BuiltinMember::ProcessSupervisorStart,
        ),
        (
            "process.Supervisor",
            "wait",
            BuiltinMember::ProcessSupervisorWait,
        ),
        (
            "process.Supervisor",
            "wait_or_none",
            BuiltinMember::ProcessSupervisorWaitOrNone,
        ),
        (
            "process.Supervisor",
            "stop",
            BuiltinMember::ProcessSupervisorStop,
        ),
        (
            "process.Supervisor",
            "is_empty",
            BuiltinMember::ProcessSupervisorIsEmpty,
        ),
        (
            "process.Supervisor",
            "close",
            BuiltinMember::ProcessSupervisorClose,
        ),
    ];

    for (receiver, name, member) in cases {
        assert_eq!(BuiltinMember::resolve(receiver, name), Some(member));
        assert_eq!(member.name(), name);
        assert!(!member.detail().is_empty());
        assert!(!member.docs().is_empty());
    }
}

#[test]
fn builtin_member_io_network_and_process_bindings_cover_argument_shapes() {
    for member in [
        BuiltinMember::FileReadAll,
        BuiltinMember::FileReadBytes,
        BuiltinMember::FileReadLine,
        BuiltinMember::FileFlush,
        BuiltinMember::FileClose,
        BuiltinMember::TcpListenerLocalAddr,
        BuiltinMember::TcpListenerClose,
        BuiltinMember::TcpStreamFlush,
        BuiltinMember::TcpStreamLocalAddr,
        BuiltinMember::TcpStreamPeerAddr,
        BuiltinMember::TcpStreamShutdownRead,
        BuiltinMember::TcpStreamShutdownWrite,
        BuiltinMember::TcpStreamShutdownBoth,
        BuiltinMember::TcpStreamClose,
        BuiltinMember::UdpSocketLocalAddr,
        BuiltinMember::UdpSocketPeerAddr,
        BuiltinMember::UdpSocketClose,
        BuiltinMember::UdpDatagramAddress,
        BuiltinMember::UdpDatagramBytes,
        BuiltinMember::UdpDatagramText,
        BuiltinMember::HttpListenerLocalAddr,
        BuiltinMember::HttpListenerClose,
        BuiltinMember::HttpExchangeMethod,
        BuiltinMember::HttpExchangePath,
        BuiltinMember::HttpExchangeHeaders,
        BuiltinMember::HttpExchangeBodyText,
        BuiltinMember::HttpExchangeBodyBytes,
        BuiltinMember::WebSocketListenerLocalAddr,
        BuiltinMember::WebSocketClose,
        BuiltinMember::UnixListenerClose,
        BuiltinMember::UnixStreamClose,
        BuiltinMember::TlsListenerLocalAddr,
        BuiltinMember::TlsListenerClose,
        BuiltinMember::TlsStreamClose,
        BuiltinMember::ProcessChildStdin,
        BuiltinMember::ProcessChildStdout,
        BuiltinMember::ProcessChildStderr,
        BuiltinMember::ProcessChildKill,
        BuiltinMember::ProcessChildTerminate,
        BuiltinMember::ProcessChildClose,
        BuiltinMember::ProcessPipeReadAll,
        BuiltinMember::ProcessPipeFlush,
        BuiltinMember::ProcessPipeClose,
        BuiltinMember::ProcessCompletedStatus,
        BuiltinMember::ProcessCompletedSuccess,
        BuiltinMember::ProcessCompletedStdout,
        BuiltinMember::ProcessCompletedStdoutBytes,
        BuiltinMember::ProcessCompletedStderr,
        BuiltinMember::ProcessCompletedStderrBytes,
        BuiltinMember::ProcessCompletedCheck,
        BuiltinMember::ProcessSupervisorStop,
        BuiltinMember::ProcessSupervisorIsEmpty,
        BuiltinMember::ProcessSupervisorClose,
    ] {
        let bound = member
            .bind_args(&[], Span::new(1, 1))
            .expect("zero-argument member should bind");
        assert!(bound.is_empty());
    }

    for member in [
        BuiltinMember::TcpListenerAccept,
        BuiltinMember::TcpStreamReadAll,
        BuiltinMember::TcpStreamReadLine,
        BuiltinMember::WebSocketRecvText,
        BuiltinMember::WebSocketRecvBytes,
        BuiltinMember::WebSocketListenerAccept,
        BuiltinMember::HttpListenerAccept,
        BuiltinMember::UnixListenerAccept,
        BuiltinMember::UnixStreamReadLine,
        BuiltinMember::TlsListenerAccept,
        BuiltinMember::TlsStreamReadLine,
        BuiltinMember::ProcessChildWait,
        BuiltinMember::ProcessChildWaitOrNone,
        BuiltinMember::ProcessChildWaitOk,
        BuiltinMember::ProcessPipeReadLine,
        BuiltinMember::ProcessSupervisorWait,
        BuiltinMember::ProcessSupervisorWaitOrNone,
    ] {
        let bound = member
            .bind_args(&[], Span::new(1, 1))
            .expect("timeout-only member should bind with omitted timeout");
        assert_eq!(bound.len(), 1);
    }

    for member in [
        BuiltinMember::FileWriteAll,
        BuiltinMember::FileWriteBytes,
        BuiltinMember::FileReadLines,
        BuiltinMember::FileReadChunk,
    ] {
        let args = [dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("single-argument file member should bind");
        assert_eq!(bound.len(), 1);
    }

    for member in [
        BuiltinMember::TcpStreamWriteAll,
        BuiltinMember::UnixStreamWriteAll,
        BuiltinMember::TlsStreamWriteAll,
        BuiltinMember::ProcessPipeWriteAll,
        BuiltinMember::WebSocketSendText,
        BuiltinMember::TcpStreamWriteBytes,
        BuiltinMember::WebSocketSendBytes,
        BuiltinMember::ProcessPipeWriteBytes,
        BuiltinMember::TcpStreamReadBytes,
        BuiltinMember::UdpSocketRecv,
        BuiltinMember::UdpSocketRecvFrom,
        BuiltinMember::ProcessPipeReadBytes,
        BuiltinMember::TcpStreamReadExact,
        BuiltinMember::UnixStreamReadExact,
        BuiltinMember::TlsStreamReadExact,
    ] {
        let args = [dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("single-required-plus-timeout member should bind");
        assert_eq!(bound.len(), 2);
    }

    for member in [
        BuiltinMember::UdpSocketSendText,
        BuiltinMember::UdpSocketSendBytes,
    ] {
        let args = [dummy_arg(None), dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("address/value UDP member should bind");
        assert_eq!(bound.len(), 3);
    }

    for member in [
        BuiltinMember::HttpExchangeRespondText,
        BuiltinMember::HttpExchangeRespondBytes,
    ] {
        let args = [dummy_arg(None), dummy_arg(None), dummy_arg(None)];
        let bound = member
            .bind_args(&args, Span::new(1, 1))
            .expect("HTTP response member should bind");
        assert_eq!(bound.len(), 3);
    }

    let supervisor_args = [dummy_arg(None), dummy_arg(None)];
    let supervisor_start = BuiltinMember::ProcessSupervisorStart
        .bind_args(&supervisor_args, Span::new(1, 1))
        .expect("supervisor start should bind with optional process settings omitted");
    assert_eq!(supervisor_start.len(), 11);
}

#[test]
fn concurrency_builtin_surface_uses_structured_wait_helpers_only() {
    assert_eq!(BuiltinFunction::from_name("queue"), None);
    assert_eq!(BuiltinFunction::from_name("tasks"), None);
    assert_eq!(BuiltinFunction::from_name("after"), None);
    assert_eq!(
        BuiltinFunction::from_name("wait_any"),
        Some(BuiltinFunction::WaitAny)
    );
    assert_eq!(
        BuiltinFunction::from_name("wait_all"),
        Some(BuiltinFunction::WaitAll)
    );
    assert_eq!(
        BuiltinFunction::from_name("yield_now"),
        Some(BuiltinFunction::YieldNow)
    );

    assert_eq!(
        BuiltinMember::resolve("Queue", "try_put"),
        Some(BuiltinMember::QueueTryPut)
    );
    assert_eq!(
        BuiltinMember::resolve("TaskGroup", "start_soon"),
        Some(BuiltinMember::TaskGroupStartSoon)
    );
    assert_eq!(
        BuiltinMember::QueueGet.detail(),
        "get(timeout: Duration = ...) -> QueueReceive[T] [T must be Transfer]"
    );
    assert_eq!(
        BuiltinMember::TaskResult.detail(),
        "result(timeout: Duration = ...) -> TaskResult[T] [consumes Task[T] when T is non-repeatable]"
    );
    assert_eq!(
        BuiltinMember::TaskGroupStartSoon.detail(),
        "start_soon(function, own ...) -> None"
    );
    assert!(BuiltinFunction::WaitAny
        .docs()
        .contains("first task to complete"));
    assert!(BuiltinFunction::WaitAll.docs().contains("every task"));
}

#[test]
fn concurrency_builtin_docs_teach_transfer_and_single_consumer_contracts() {
    for member in [
        BuiltinMember::TaskResult,
        BuiltinMember::TaskPoll,
        BuiltinMember::TaskResultOr,
    ] {
        assert!(
            member
                .detail()
                .contains("consumes Task[T] when T is non-repeatable"),
            "{member:?} completion detail must expose conditional consumption: {}",
            member.detail()
        );
        let docs = member.docs();
        assert!(
            docs.contains("non-repeatable `T` consumes the unique `Task[T]` observation right"),
            "{member:?} must teach conditional task-result consumption: {docs}"
        );
        assert!(
            docs.contains("Copy data, `Queue` handles, and recursively repeatable `Task` handles"),
            "{member:?} must teach which task results remain repeatable: {docs}"
        );
        assert!(
            docs.contains("`Task[T]` is copyable only when `T` is repeatable"),
            "{member:?} must teach conditional Task copyability: {docs}"
        );
    }

    for builtin in [BuiltinFunction::WaitAny, BuiltinFunction::WaitAll] {
        assert!(
            builtin
                .detail()
                .contains("consumes tasks when T is non-repeatable"),
            "{builtin:?} completion detail must expose conditional consumption: {}",
            builtin.detail()
        );
        let docs = builtin.docs();
        assert!(
            docs.contains(
                "non-repeatable `T` consumes the whole `list[Task[T]]` observation right"
            ),
            "{builtin:?} must teach whole-list consumption: {docs}"
        );
        assert!(
            docs.contains("repeatable `T` leaves the list reusable"),
            "{builtin:?} must distinguish repeatable task results: {docs}"
        );
    }

    for member in [
        BuiltinMember::QueuePut,
        BuiltinMember::QueueTryPut,
        BuiltinMember::QueueGet,
        BuiltinMember::QueuePoll,
        BuiltinMember::QueueGetOr,
    ] {
        assert!(
            member.detail().contains("T must be Transfer"),
            "{member:?} completion detail must expose the Queue boundary: {}",
            member.detail()
        );
        let docs = member.docs();
        assert!(
            docs.contains("Queue payload type `T` must be Transfer"),
            "{member:?} must teach the Queue transfer boundary: {docs}"
        );
        assert!(
            !docs.contains("multiple workers"),
            "{member:?} must not claim the multicore stage is implemented: {docs}"
        );
    }
}
