//! Types, single values, columns and tables.

use std::cmp::Ordering;
use std::fmt::{self, Write};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::date;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    Dec,
    Date,
    Bool,
    Str,
    Float,
}

impl Type {
    pub fn name(self) -> &'static str {
        match self {
            Type::Int => "int",
            Type::Dec => "dec",
            Type::Date => "date",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Float => "float",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Type::Int | Type::Dec | Type::Float)
    }
}

/// One value. `Int` holds the integer of an `int`, the hundredths of a `dec`
/// and the day number of a `date`; the type is known from the column or
/// expression the value belongs to.
#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Int(i64),
    Bool(bool),
    Str(Rc<str>),
    Float(f64),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

/// Nulls come first. Two values of one column always have the same variant.
impl Ord for Value {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => a.cmp(b),
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (Value::Str(a), Value::Str(b)) => a.cmp(b),
            // Results are always finite, so floats have an order.
            (Value::Float(a), Value::Float(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            _ => other.is_null().cmp(&self.is_null()),
        }
    }
}

impl PartialOrd for Value {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Str(a), Value::Str(b)) => a == b,
            _ => self.cmp(other) == Ordering::Equal,
        }
    }
}

impl Eq for Value {}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Value::Null => state.write_u8(0),
            Value::Int(v) => state.write_i64(*v),
            Value::Bool(v) => state.write_u8(1 + u8::from(*v)),
            Value::Str(v) => v.hash(state),
            // 0.0 and -0.0 are equal, so they must hash alike.
            Value::Float(v) => state.write_u64((*v + 0.0).to_bits()),
        }
    }
}

/// Shows a value in the text form of its type. A null shows as nothing.
pub struct Text<'a>(pub Type, pub &'a Value);

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.0, self.1) {
            (_, Value::Null) => Ok(()),
            (Type::Dec, Value::Int(v)) => {
                if *v < 0 {
                    f.write_char('-')?;
                }
                let count = v.unsigned_abs();
                write!(f, "{}.{:02}", count / 100, count % 100)
            }
            (Type::Date, Value::Int(v)) => {
                let (year, month, day) = date::to_civil(*v);
                write!(f, "{year:04}-{month:02}-{day:02}")
            }
            (_, Value::Int(v)) => write!(f, "{v}"),
            (_, Value::Bool(v)) => write!(f, "{v}"),
            (_, Value::Str(v)) => f.write_str(v),
            (_, Value::Float(v)) => write!(f, "{v:.6}"),
        }
    }
}

/// The values of one column, held as in `Value`.
#[derive(Debug, Clone)]
pub enum Column {
    Int(Vec<Option<i64>>),
    Bool(Vec<Option<bool>>),
    Str(Vec<Option<Rc<str>>>),
    Float(Vec<Option<f64>>),
    /// A column of a stored table that no stage needs, so it was not read.
    Unread,
}

impl Column {
    pub fn new(ty: Type) -> Self {
        Self::with_capacity(ty, 0)
    }

    pub fn with_capacity(ty: Type, rows: usize) -> Self {
        match ty {
            Type::Int | Type::Dec | Type::Date => Column::Int(Vec::with_capacity(rows)),
            Type::Bool => Column::Bool(Vec::with_capacity(rows)),
            Type::Str => Column::Str(Vec::with_capacity(rows)),
            Type::Float => Column::Float(Vec::with_capacity(rows)),
        }
    }

    pub fn get(&self, row: usize) -> Value {
        match self {
            Column::Int(v) => v[row].map_or(Value::Null, Value::Int),
            Column::Bool(v) => v[row].map_or(Value::Null, Value::Bool),
            Column::Str(v) => v[row].clone().map_or(Value::Null, Value::Str),
            Column::Float(v) => v[row].map_or(Value::Null, Value::Float),
            Column::Unread => unreachable!("the plan reads every column that a stage uses"),
        }
    }

    /// Adds a value of the column's own type, or a null.
    pub fn push(&mut self, value: Value) {
        match (self, value) {
            (Column::Int(v), Value::Int(x)) => v.push(Some(x)),
            (Column::Bool(v), Value::Bool(x)) => v.push(Some(x)),
            (Column::Str(v), Value::Str(x)) => v.push(Some(x)),
            (Column::Float(v), Value::Float(x)) => v.push(Some(x)),
            (Column::Int(v), Value::Null) => v.push(None),
            (Column::Bool(v), Value::Null) => v.push(None),
            (Column::Str(v), Value::Null) => v.push(None),
            (Column::Float(v), Value::Null) => v.push(None),
            _ => unreachable!("a value has the type of its column"),
        }
    }

    /// One value in every row.
    pub fn repeated(ty: Type, value: &Value, rows: usize) -> Self {
        let mut column = Column::with_capacity(ty, rows);
        for _ in 0..rows {
            column.push(value.clone());
        }
        column
    }

    pub fn len(&self) -> usize {
        match self {
            Column::Int(v) => v.len(),
            Column::Bool(v) => v.len(),
            Column::Str(v) => v.len(),
            Column::Float(v) => v.len(),
            Column::Unread => 0,
        }
    }

    /// Whether each row has a value.
    pub fn present(&self) -> Box<dyn Iterator<Item = bool> + '_> {
        match self {
            Column::Int(v) => Box::new(v.iter().map(Option::is_some)),
            Column::Bool(v) => Box::new(v.iter().map(Option::is_some)),
            Column::Str(v) => Box::new(v.iter().map(Option::is_some)),
            Column::Float(v) => Box::new(v.iter().map(Option::is_some)),
            Column::Unread => Box::new(std::iter::empty()),
        }
    }

    /// The values of a `bool` column.
    pub fn bools(&self) -> &[Option<bool>] {
        match self {
            Column::Bool(v) => v,
            _ => unreachable!("conditions are checked to be bool before any row is read"),
        }
    }

    pub fn null_count(&self) -> usize {
        fn count<T>(values: &[Option<T>]) -> usize {
            values.iter().filter(|v| v.is_none()).count()
        }
        match self {
            Column::Int(v) => count(v),
            Column::Bool(v) => count(v),
            Column::Str(v) => count(v),
            Column::Float(v) => count(v),
            Column::Unread => 0,
        }
    }

    /// The values at `rows`, in that order.
    pub fn take(&self, rows: &[usize]) -> Column {
        fn pick<T: Clone>(values: &[Option<T>], rows: &[usize]) -> Vec<Option<T>> {
            rows.iter().map(|&row| values[row].clone()).collect()
        }
        match self {
            Column::Int(v) => Column::Int(pick(v, rows)),
            Column::Bool(v) => Column::Bool(pick(v, rows)),
            Column::Str(v) => Column::Str(pick(v, rows)),
            Column::Float(v) => Column::Float(pick(v, rows)),
            Column::Unread => Column::Unread,
        }
    }

    /// Like `take`, with a null where there is no row.
    pub fn take_or_null(&self, rows: &[Option<usize>]) -> Column {
        fn pick<T: Clone>(values: &[Option<T>], rows: &[Option<usize>]) -> Vec<Option<T>> {
            rows.iter()
                .map(|row| row.and_then(|row| values[row].clone()))
                .collect()
        }
        match self {
            Column::Int(v) => Column::Int(pick(v, rows)),
            Column::Bool(v) => Column::Bool(pick(v, rows)),
            Column::Str(v) => Column::Str(pick(v, rows)),
            Column::Float(v) => Column::Float(pick(v, rows)),
            Column::Unread => Column::Unread,
        }
    }

    /// Adds the rows of a column of the same type.
    pub fn extend(&mut self, other: &Column) {
        match (self, other) {
            (Column::Int(a), Column::Int(b)) => a.extend_from_slice(b),
            (Column::Bool(a), Column::Bool(b)) => a.extend_from_slice(b),
            (Column::Str(a), Column::Str(b)) => a.extend_from_slice(b),
            (Column::Float(a), Column::Float(b)) => a.extend_from_slice(b),
            _ => unreachable!("the plan checks the types of a union"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
}

pub type Schema = Vec<Field>;

/// A table in memory. Tables share columns that a stage leaves as they are.
#[derive(Debug, Clone)]
pub struct Table {
    pub schema: Schema,
    pub columns: Vec<Rc<Column>>,
    pub rows: usize,
}
