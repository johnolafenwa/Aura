//! The operation behind `sandbox.run`, which generated code and the
//! interpreter both call.

use super::codec::CallTypes;
use super::limits::{
    check_time, check_variable, parse_memory, resolve_path, Failure, Limits, NetRule, Trap,
};
use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::runtime_value::{
    result_err, result_ok, EnumVariantValue, FunctionValue, InstanceFields, InstanceValue,
    RuntimeName, Value, RECOVERED_TRAP_CLASS,
};

/// The name of the operation in MIR.
pub const NAME: &str = "sandbox::__aura_call";

const ERROR: &str = "sandbox.Error";

/// Runs a built program's function in a sandbox. The arguments are the
/// limits, the function, a tuple of its arguments, and the types of the call
/// as text.
pub fn host_sandbox_call(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    call(args, None)
}

/// Runs the call. `program` gives the bytes of the program an interpreter
/// runs. Without it the function is native code of this program.
pub fn call(args: Vec<Value>, program: Option<&dyn Fn() -> Vec<u8>>) -> Result<Value> {
    let malformed = || {
        Diagnostic::coded(
            "AU4001",
            "a `sandbox.run` call has an argument of the wrong kind",
        )
    };
    let [limits, function, arguments, types] =
        <[Value; 4]>::try_from(args).map_err(|_| malformed())?;
    let (Value::Function(function), Value::Tuple(arguments), Value::String(types)) =
        (function, arguments, types)
    else {
        return Err(malformed());
    };
    let types: CallTypes = serde_json::from_str(types.as_str()).map_err(|_| malformed())?;
    let texts = LimitTexts::of(&limits);
    let outcome = read_limits(&limits)
        .and_then(|limits| run_function(limits, &function, arguments.elements, types, program));
    Ok(match outcome {
        Ok(value) => result_ok(value),
        Err(Failure::Cancelled) => {
            crate::runtime_value::propagate_retry_task_cancellation();
            result_err(error(
                "Failed",
                vec![Value::string("the call was cancelled")],
            ))
        }
        Err(failure) => result_err(failure_value(failure, texts)),
    })
}

fn error(variant: &'static str, payloads: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static(ERROR),
        variant_name: RuntimeName::from_static(variant),
        payloads: payloads.into(),
    })
}

/// The limits an error repeats, as the program wrote them.
struct LimitTexts {
    memory: Value,
    cpu: Value,
    wall: Value,
}

impl LimitTexts {
    fn of(limits: &Value) -> Self {
        let duration = |name| match field(limits, name) {
            Some(Value::Duration(time)) => Value::Duration(time),
            _ => Value::Duration(0),
        };
        Self {
            memory: match field(limits, "memory") {
                Some(Value::String(text)) => Value::String(text),
                _ => Value::string(""),
            },
            cpu: duration("cpu"),
            wall: duration("wall"),
        }
    }
}

fn failure_value(failure: Failure, limits: LimitTexts) -> Value {
    let int = |value| Value::Int(IntegerValue::from_i64(value));
    match failure {
        Failure::Trapped(trap) => error("Trapped", vec![trap_value(trap)]),
        Failure::OutOfMemory => error("OutOfMemory", vec![limits.memory]),
        Failure::OutOfCpu => error("OutOfCpu", vec![limits.cpu]),
        Failure::TimedOut => error("TimedOut", vec![limits.wall]),
        Failure::Exited(status) => error("Exited", vec![int(status)]),
        Failure::Crashed(signal) => error("Crashed", vec![int(signal)]),
        Failure::Unsupported { limit, reason } => error(
            "Unsupported",
            vec![Value::string(limit), Value::string(reason)],
        ),
        Failure::Invalid(message) => error("Invalid", vec![Value::string(message)]),
        Failure::Failed(message) => error("Failed", vec![Value::string(message)]),
        Failure::Cancelled => error("Failed", vec![Value::string("the call was cancelled")]),
    }
}

/// The `control.Trap` of a trap that ended the function.
fn trap_value(trap: Trap) -> Value {
    let int = |value| Value::Int(IntegerValue::from_i64(value));
    let frames = trap
        .frames
        .into_iter()
        .map(Value::string)
        .collect::<Vec<_>>();
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from_static(RECOVERED_TRAP_CLASS),
        fields: InstanceFields::Map(
            [
                ("code", Value::string(trap.code)),
                ("message", Value::string(trap.message)),
                ("path", Value::string(trap.path)),
                ("line", int(trap.line)),
                ("column", int(trap.column)),
                (
                    "frames",
                    Value::Vec(crate::runtime_value::VecValue::new(
                        aura_core::types::Type::named("str"),
                        frames.into(),
                    )),
                ),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
        ),
    })
}

/// A field of the `sandbox.Limits` value, without its union. None when it is
/// `None`.
fn field(limits: &Value, name: &str) -> Option<Value> {
    let Value::Instance(instance) = limits else {
        return None;
    };
    match instance.fields.get(name)?.into_owned() {
        Value::Union(union) => Some(union.payload.into_value()),
        value => Some(value),
    }
    .filter(|value| !matches!(value, Value::Unit))
}

/// Checks a `sandbox.Limits` value.
fn read_limits(value: &Value) -> std::result::Result<Limits, Failure> {
    let texts = |name: &str| match field(value, name) {
        Some(Value::Vec(list)) => list
            .elements
            .iter()
            .filter_map(|item| match &*item {
                Value::String(text) => Some(text.as_str().to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let time = |name: &str| match field(value, name) {
        Some(Value::Duration(time)) => check_time(name, time).map(Some),
        _ => Ok(None),
    };
    let paths = |name: &str| {
        texts(name)
            .iter()
            .map(|path| resolve_path(name, path))
            .collect::<std::result::Result<Vec<_>, _>>()
    };
    Ok(Limits {
        memory: match field(value, "memory") {
            Some(Value::String(text)) => Some(parse_memory(text.as_str())?),
            _ => None,
        },
        cpu: time("cpu")?,
        wall: time("wall")?,
        read: paths("read")?,
        write: paths("write")?,
        net: texts("net")
            .iter()
            .map(|entry| NetRule::parse(entry))
            .collect::<std::result::Result<_, _>>()?,
        env: texts("env")
            .iter()
            .map(|name| check_variable(name))
            .collect::<std::result::Result<_, _>>()?,
        allow_partial: matches!(field(value, "allow_partial"), Some(Value::Bool(true))),
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn run_function(
    _limits: Limits,
    _function: &FunctionValue,
    _arguments: Vec<Value>,
    _types: CallTypes,
    _program: Option<&dyn Fn() -> Vec<u8>>,
) -> std::result::Result<Value, Failure> {
    Err(Failure::unsupported(
        "sandbox",
        "this system has no sandbox yet; Linux and macOS do",
    ))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run_function(
    limits: Limits,
    function: &FunctionValue,
    arguments: Vec<Value>,
    types: CallTypes,
    program: Option<&dyn Fn() -> Vec<u8>>,
) -> std::result::Result<Value, Failure> {
    use std::sync::Arc;

    use super::supervisor::{run, Launch, Reply, Stop};
    use super::wire::{Start, Target};

    if !super::child::is_host() {
        return Err(Failure::unsupported(
            "sandbox",
            "this process cannot start itself again; only a program with an Aura `main`, or \
             `aura`, can",
        ));
    }
    if super::child::current().is_some() {
        return Err(Failure::unsupported(
            "sandbox",
            "a sandboxed function cannot start a process, so it cannot start a sandbox",
        ));
    }
    let native = match (function.direct_thunk, program) {
        (_, Some(_)) => None,
        (Some(thunk), None) => Some(super::child::native_entry(thunk)),
        (None, None) => return Err(Failure::Failed("the function has no code".to_string())),
    };
    let name = function.name.to_string();
    let program = program.map_or_else(Vec::new, |program| program());
    // What the function prints follows what the caller has printed.
    crate::runtime_value::flush_buffered_files();
    let _ = std::io::Write::flush(&mut std::io::stdout());

    // Wherever this call stops waiting, the process ends first, so that it
    // changes nothing after the call.
    struct Cancel(Arc<Stop>);
    impl Drop for Cancel {
        fn drop(&mut self) {
            self.0.ask();
            self.0.wait();
        }
    }
    struct Finish(Arc<Stop>);
    impl Drop for Finish {
        fn drop(&mut self) {
            self.0.finish();
        }
    }
    let stop = super::limits::attempt("be reached", Stop::new())?;
    let cancel = Cancel(Arc::new(stop));
    let finish = Finish(cancel.0.clone());

    let work = move || {
        let mut encoded = Vec::new();
        for (argument, ty) in arguments.iter().zip(&types.params) {
            let bytes = types.encode(argument, ty).map_err(Failure::Failed)?;
            encoded.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            encoded.extend_from_slice(&bytes);
        }
        let target = match native {
            Some((offset, code)) => Target::Native {
                offset,
                code,
                types: types.clone(),
            },
            None => Target::Interpreted {
                function: name,
                types: types.clone(),
                arguments_len: encoded.len(),
            },
        };
        let start = Start { target, limits };
        match run(&start, &[&encoded, &program], &Launch::default(), &finish.0)? {
            Reply::Value(bytes) => types.decode(&bytes, &types.result).map_err(|reason| {
                Failure::Failed(format!("the sandbox process sent a bad result: {reason}"))
            }),
            Reply::Status(_) => Err(Failure::Failed(
                "the sandbox process sent a bad message".to_string(),
            )),
        }
    };
    // Values are walked recursively, so the walk gets a stack of its own. The
    // thread also stays as long as the process it starts: Linux ends the
    // process with the thread.
    let outcome = crate::runtime_value::run_blocking_io(
        move || {
            std::thread::Builder::new()
                .name("aura-sandbox".to_string())
                .stack_size(WALK_STACK)
                .spawn(work)?
                .join()
                .map_err(|_| std::io::Error::other("the sandbox's caller panicked"))
        },
        crate::runtime_value::current_lightweight_task_cancellation().as_ref(),
    );
    match outcome {
        Ok(outcome) => outcome,
        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => Err(Failure::Cancelled),
        Err(error) => Err(Failure::Failed(error.to_string())),
    }
}

/// The stack for walking values as deep as `codec` lets them be.
pub const WALK_STACK: usize = 64 << 20;

/// The arguments the caller encoded, in the sandbox.
pub fn decode_arguments(
    types: &CallTypes,
    mut bytes: &[u8],
) -> std::result::Result<Vec<Value>, String> {
    types
        .params
        .iter()
        .map(|ty| {
            let bad = || "the arguments end early".to_string();
            let (len, rest) = bytes.split_first_chunk::<8>().ok_or_else(bad)?;
            let (argument, rest) = rest
                .split_at_checked(u64::from_le_bytes(*len) as usize)
                .ok_or_else(bad)?;
            bytes = rest;
            types.decode(argument, ty)
        })
        .collect()
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
