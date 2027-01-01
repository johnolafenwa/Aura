use std::collections::BTreeMap;

use aura_core::types::Type;

use super::*;
use crate::runtime_value::TupleValue;

fn limits(fields: Vec<(&str, Value)>) -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from("sandbox.Limits"),
        fields: InstanceFields::Map(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect::<BTreeMap<_, _>>(),
        ),
    })
}

fn texts(items: &[&str]) -> Value {
    Value::Vec(crate::runtime_value::VecValue::new(
        Type::named("str"),
        items
            .iter()
            .map(|item| Value::string(*item))
            .collect::<Vec<_>>()
            .into(),
    ))
}

#[test]
fn limits_are_read_from_their_class() {
    let read = read_limits(&limits(vec![
        ("memory", Value::string("2MB")),
        ("cpu", Value::Duration(5)),
        ("wall", Value::Unit),
        ("read", texts(&["/"])),
        ("net", texts(&["*:80"])),
        ("env", texts(&["HOME"])),
        ("allow_partial", Value::Bool(true)),
    ]))
    .unwrap();
    assert_eq!(
        (read.memory, read.cpu, read.wall),
        (Some(2_000_000), Some(5), None)
    );
    // The root has a longer name on Windows.
    let root = std::fs::canonicalize("/").unwrap();
    assert_eq!(read.read, [root.to_str().unwrap()]);
    assert!(read.write.is_empty());
    let address = super::super::limits::Address::parse("a:80").unwrap();
    assert!(read.net[0].allows(&address) && read.allow_partial);
    assert_eq!(read.env, ["HOME"]);

    for (name, value) in [
        ("memory", Value::string("much")),
        ("cpu", Value::Duration(0)),
        ("wall", Value::Duration(-1)),
        ("write", texts(&["/no/such/file"])),
        ("net", texts(&["host"])),
    ] {
        let found = read_limits(&limits(vec![(name, value)]));
        assert!(matches!(found, Err(Failure::Invalid(_))), "{name}");
    }
    assert_eq!(read_limits(&Value::Unit), Ok(Limits::default()));
}

#[test]
fn each_failure_becomes_the_error_that_names_its_limit() {
    let trap = Trap {
        code: "AU4003".to_string(),
        frames: vec!["f at 1:1".to_string()],
        ..Trap::default()
    };
    let value = limits(vec![
        ("memory", Value::string("2MB")),
        ("cpu", Value::Duration(1_000_000_000)),
        ("wall", Value::Duration(2_000_000_000)),
    ]);
    for (failure, expected) in [
        (Failure::Trapped(trap), "Trapped(control.Trap("),
        (Failure::OutOfMemory, "OutOfMemory(2MB)"),
        (Failure::OutOfCpu, "OutOfCpu(1000ms)"),
        (Failure::TimedOut, "TimedOut(2000ms)"),
        (Failure::Exited(3), "Exited(3)"),
        (Failure::Crashed(11), "Crashed(11)"),
        (
            Failure::unsupported("memory", "no"),
            "Unsupported(memory, no)",
        ),
        (Failure::Invalid("bad".to_string()), "Invalid(bad)"),
        (Failure::Failed("lost".to_string()), "Failed(lost)"),
        (Failure::Cancelled, "Failed(the call was cancelled)"),
    ] {
        let shown = failure_value(failure, LimitTexts::of(&value)).render();
        assert!(shown.contains(expected), "{shown}");
    }
    let shown = failure_value(Failure::OutOfMemory, LimitTexts::of(&Value::Unit)).render();
    assert!(shown.contains("OutOfMemory()"), "{shown}");
}

#[test]
fn a_call_with_the_wrong_values_is_a_trap() {
    for args in [vec![], vec![Value::Unit; 4]] {
        let error = host_sandbox_call(args, None).unwrap_err();
        assert_eq!(error.code, "AU4001");
        assert!(error.message.contains("sandbox.run"), "{}", error.message);
    }
}

#[test]
fn a_call_with_bad_types_is_a_trap() {
    let function = std::sync::Arc::new(FunctionValue {
        name: "one".to_string(),
        signature: Type::Unit,
        source_path: None,
        entry_span: crate::diag::Span::new(1, 1),
        direct_thunk: None,
        direct_default_binder: None,
        closure_environment: None,
        direct_callable: None,
    });
    let args = vec![
        Value::Unit,
        Value::Function(function),
        Value::Tuple(TupleValue {
            element_types: Vec::new(),
            elements: Vec::new(),
        }),
        Value::string("not types"),
    ];
    assert_eq!(host_sandbox_call(args, None).unwrap_err().code, "AU4001");
}

#[test]
fn arguments_that_end_early_are_refused() {
    let types = CallTypes {
        params: vec![Type::named("bool")],
        result: Type::Unit,
        classes: BTreeMap::new(),
        enums: BTreeMap::new(),
    };
    let whole = [&1u64.to_le_bytes()[..], &[1]].concat();
    assert_eq!(
        decode_arguments(&types, &whole),
        Ok(vec![Value::Bool(true)])
    );
    for short in [&whole[..0], &whole[..8]] {
        assert_eq!(
            decode_arguments(&types, short),
            Err("the arguments end early".to_string())
        );
    }
}
