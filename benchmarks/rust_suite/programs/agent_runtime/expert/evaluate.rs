//! Evaluates expressions. Values that have a place are read there and not copied.

use crate::ast::{Arithmetic, Compare, Expr};
use crate::functions::{self, Function};
use crate::json;
use crate::text;
use crate::value::{into_text, number, Key, Object, Value};
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    Type,
    Overflow,
    Divide,
}

impl Error {
    pub fn word(self) -> &'static str {
        match self {
            Error::Type => "type",
            Error::Overflow => "overflow",
            Error::Divide => "divide",
        }
    }
}

/// The values of names. The binder has given each name its place: first come the shared values,
/// then the local ones.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub shared: &'a [Value],
    pub locals: &'a [Value],
    pub parsed: &'a Parsed,
}

/// The text that was parsed last and its value. Replies often parse the same one many times.
#[derive(Default)]
pub struct Parsed(RefCell<Option<(Rc<str>, Value)>>);

impl Parsed {
    pub fn parse(&self, text: &Rc<str>) -> Value {
        let mut last = self.0.borrow_mut();
        match &*last {
            Some((earlier, value)) if Rc::ptr_eq(earlier, text) => value.clone(),
            _ => {
                let value = json::parse(text).unwrap_or(Value::Null);
                *last = Some((Rc::clone(text), value.clone()));
                value
            }
        }
    }
}

type Found<'a> = Cow<'a, Value>;

pub fn evaluate(expr: &Expr, scope: Scope) -> Result<Value, Error> {
    find(expr, scope).map(Cow::into_owned)
}

/// Evaluates what has to be a bool.
pub fn evaluate_bool(expr: &Expr, scope: Scope) -> Result<bool, Error> {
    find(expr, scope)?.as_bool().ok_or(Error::Type)
}

/// Adds the text of a value to `out`.
pub fn write_display(expr: &Expr, scope: Scope, out: &mut Vec<u8>) -> Result<(), Error> {
    match expr {
        Expr::Template(parts) => {
            for part in parts {
                write_display(part, scope, out)?;
            }
        }
        Expr::Call(_, Some(Function::Json), args) => find(&args[0], scope)?.write_canonical(out),
        Expr::Call(_, Some(Function::Str), args) => write_display(&args[0], scope, out)?,
        Expr::Call(_, Some(Function::Clip), args) => {
            let (all, limit) = (find(&args[0], scope)?, find(&args[1], scope)?);
            let all = all.as_text().ok_or(Error::Type)?;
            let limit = limit.as_int().ok_or(Error::Type)?;
            text::write_clipped(all, limit.max(0) as usize, out);
        }
        Expr::Call(_, Some(Function::Join), args) => {
            let (list, separator) = (find(&args[0], scope)?, find(&args[1], scope)?);
            functions::write_joined(&list, &separator, out)?;
        }
        _ => find(expr, scope)?.write_display(out),
    }
    Ok(())
}

/// The value of an expression, where it is if it has a place.
fn find<'a>(expr: &'a Expr, scope: Scope<'a>) -> Result<Found<'a>, Error> {
    Ok(Cow::Owned(match expr {
        Expr::Literal(value) => return Ok(Cow::Borrowed(value)),
        Expr::Name(_, place) => {
            return Ok(Cow::Borrowed(match scope.shared.get(*place) {
                Some(value) => value,
                None => &scope.locals[*place - scope.shared.len()],
            }));
        }
        Expr::Template(_) => {
            let mut out = Vec::with_capacity(256);
            write_display(expr, scope, &mut out)?;
            Value::Text(Rc::from(into_text(out)))
        }
        Expr::Call(_, Some(function), args) => return call(*function, args, scope),
        Expr::Call(name, None, _) => unreachable!("{name} was bound"),
        Expr::Not(inner) => Value::Bool(!evaluate_bool(inner, scope)?),
        Expr::Negate(inner) => match &*find(inner, scope)? {
            Value::Int(int) => int.checked_neg().map(Value::Int).ok_or(Error::Overflow)?,
            Value::Float(float) => float_value(-float)?,
            _ => return Err(Error::Type),
        },
        Expr::And(left, right) => {
            Value::Bool(evaluate_bool(left, scope)? && evaluate_bool(right, scope)?)
        }
        Expr::Or(left, right) => {
            Value::Bool(evaluate_bool(left, scope)? || evaluate_bool(right, scope)?)
        }
        Expr::Compare(operator, left, right) => {
            let (left, right) = (find(left, scope)?, find(right, scope)?);
            Value::Bool(compare(*operator, &left, &right)?)
        }
        Expr::Arithmetic(operator, left, right) => {
            let (left, right) = (find(left, scope)?, find(right, scope)?);
            match operator {
                Arithmetic::Add => add(&left, &right)?,
                Arithmetic::Subtract => calculate(&left, &right, i64::checked_sub, |a, b| a - b)?,
                Arithmetic::Multiply => calculate(&left, &right, i64::checked_mul, |a, b| a * b)?,
                Arithmetic::Divide => divide(&left, &right)?,
                Arithmetic::Modulo => match (&*left, &*right) {
                    (Value::Int(_), Value::Int(0)) => return Err(Error::Divide),
                    (Value::Int(a), Value::Int(b)) => Value::Int(floor_modulo(*a, *b)),
                    _ => return Err(Error::Type),
                },
            }
        }
        Expr::Field(base, key) => {
            let base = find(base, scope)?;
            if matches!(&*base, Value::Null) {
                return Ok(Cow::Owned(Value::Null));
            }
            return pick(base, |base| match base {
                Value::Object(object) => Ok(object.get(key)),
                _ => Err(Error::Type),
            });
        }
        Expr::Index(base, index) => {
            let base = find(base, scope)?;
            let index = find(index, scope)?;
            return pick(base, |base| match (base, &*index) {
                (Value::Null, _) => Ok(None),
                (Value::Object(object), Value::Text(key)) => Ok(object.get(key)),
                (Value::List(list), Value::Int(at)) => {
                    Ok(usize::try_from(*at).ok().and_then(|at| list.items.get(at)))
                }
                _ => Err(Error::Type),
            });
        }
        Expr::List(items) => {
            let items: Result<Vec<Value>, Error> =
                items.iter().map(|item| evaluate(item, scope)).collect();
            Value::list(items?)
        }
        Expr::Object(entries) => {
            let mut found: Vec<(Key, Value)> = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let value = evaluate(value, scope)?;
                // Few entries, and mostly in order.
                let mut place = found.len();
                while place > 0 && *found[place - 1].0 > **key {
                    place -= 1;
                }
                found.insert(place, (Key::Shared(Rc::clone(key)), value));
            }
            Value::Object(Rc::new(Object::new(found)))
        }
    }))
}

/// A part of a value: in place when that is in place.
fn pick<'a>(
    base: Found<'a>,
    part: impl Fn(&Value) -> Result<Option<&Value>, Error>,
) -> Result<Found<'a>, Error> {
    let found = match &base {
        Cow::Borrowed(base) => part(base)?.map(Cow::Borrowed),
        Cow::Owned(base) => part(base)?.cloned().map(Cow::Owned),
    };
    Ok(found.unwrap_or(Cow::Owned(Value::Null)))
}

fn call<'a>(function: Function, args: &'a [Expr], scope: Scope<'a>) -> Result<Found<'a>, Error> {
    if function == Function::If {
        let chosen = if evaluate_bool(&args[0], scope)? {
            1
        } else {
            2
        };
        return find(&args[chosen], scope);
    }
    // The words of a text are often only counted, or only the last one is used.
    if let (Function::Len | Function::Last, [Expr::Call(_, Some(Function::Words), inner)]) =
        (function, args)
    {
        let all = find(&inner[0], scope)?;
        let all = all.as_text().ok_or(Error::Type)?;
        let mut words = text::words(all);
        return Ok(Cow::Owned(if function == Function::Len {
            Value::size(words.count())
        } else {
            words.by_ref().last().map_or(Value::Null, Value::text)
        }));
    }
    let first = find(&args[0], scope)?;
    let value = match args {
        [_] if function == Function::Parse => {
            scope.parsed.parse(first.as_text().ok_or(Error::Type)?)
        }
        [_] => functions::call(function, &[&first])?,
        [_, second] => functions::call(function, &[&first, &*find(second, scope)?])?,
        [_, second, third] => {
            let (second, third) = (find(second, scope)?, find(third, scope)?);
            functions::call(function, &[&first, &second, &third])?
        }
        _ => unreachable!("no function takes so many"),
    };
    Ok(Cow::Owned(value))
}

fn float_value(x: f64) -> Result<Value, Error> {
    number(x).map(Value::Float).ok_or(Error::Overflow)
}

fn as_float(value: &Value) -> Result<f64, Error> {
    match value {
        Value::Int(int) => Ok(*int as f64),
        Value::Float(float) => Ok(*float),
        _ => Err(Error::Type),
    }
}

/// Two ints by the one way and other numbers as floats by the other.
fn calculate(
    left: &Value,
    right: &Value,
    ints: fn(i64, i64) -> Option<i64>,
    floats: fn(f64, f64) -> f64,
) -> Result<Value, Error> {
    if let (Value::Int(a), Value::Int(b)) = (left, right) {
        return ints(*a, *b).map(Value::Int).ok_or(Error::Overflow);
    }
    float_value(floats(as_float(left)?, as_float(right)?))
}

pub fn add(left: &Value, right: &Value) -> Result<Value, Error> {
    match (left, right) {
        (Value::Text(a), Value::Text(b)) => Ok(Value::Text(Rc::from([&**a, &**b].concat()))),
        (Value::List(a), Value::List(b)) => {
            Ok(Value::list([a.items.as_slice(), &b.items].concat()))
        }
        _ => calculate(left, right, i64::checked_add, |a, b| a + b),
    }
}

fn divide(left: &Value, right: &Value) -> Result<Value, Error> {
    if as_float(right)? == 0.0 && as_float(left).is_ok() {
        return Err(Error::Divide);
    }
    calculate(left, right, floor_divide, |a, b| a / b)
}

/// The floor of the quotient. The divisor is not zero.
fn floor_divide(a: i64, b: i64) -> Option<i64> {
    let quotient = a.checked_div(b)?;
    let rounded_up = a % b != 0 && (a < 0) != (b < 0);
    Some(quotient - i64::from(rounded_up))
}

/// The remainder with the sign of the divisor, which is not zero.
fn floor_modulo(a: i64, b: i64) -> i64 {
    let rest = a.wrapping_rem(b);
    if rest != 0 && (rest < 0) != (b < 0) {
        rest + b
    } else {
        rest
    }
}

fn compare(operator: Compare, left: &Value, right: &Value) -> Result<bool, Error> {
    match operator {
        Compare::Equal => return Ok(left == right),
        Compare::NotEqual => return Ok(left != right),
        _ => {}
    }
    let order = left.compare(right).ok_or(Error::Type)?;
    Ok(match operator {
        Compare::Less => order == Ordering::Less,
        Compare::LessEqual => order != Ordering::Greater,
        Compare::Greater => order == Ordering::Greater,
        _ => order != Ordering::Less,
    })
}
