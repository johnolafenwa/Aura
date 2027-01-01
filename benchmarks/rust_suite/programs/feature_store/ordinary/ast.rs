//! Definitions as they are written. `Display` gives the canonical text.

use crate::calendar::{self, DAY, HOUR, MINUTE};
use crate::value::{self, Type, Value};
use std::fmt::{self, Display, Formatter};

#[derive(Clone, Debug)]
pub enum Definition {
    Entity(Entity),
    Source(Source),
    View(View),
    Service(Service),
}

#[derive(Clone, Debug)]
pub struct Entity {
    pub name: String,
    pub kind: Type,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub entities: Vec<EntityColumn>,
    pub time: String,
    pub key: Option<(String, Type)>,
    pub late: i64,
    pub fields: Vec<Field>,
}

/// The key of an entity stands in a column of a source.
#[derive(Clone, Debug)]
pub struct EntityColumn {
    pub entity: String,
    pub column: String,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub kind: Type,
    pub required: bool,
}

#[derive(Clone, Debug)]
pub struct View {
    pub name: String,
    pub version: i64,
    pub source: String,
    pub entity: String,
    pub every: i64,
    pub ttl: i64,
    pub delay: i64,
    pub partition: i64,
    pub filter: Option<Expr>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Feature(Feature),
    Derive(Derive),
}

#[derive(Clone, Debug)]
pub struct Feature {
    pub name: String,
    pub function: String,
    pub field: Option<String>,
    pub percent: Option<i64>,
    pub window: i64,
    pub default: Option<Literal>,
}

#[derive(Clone, Debug)]
pub struct Derive {
    pub name: String,
    pub expr: Expr,
    pub default: Option<Literal>,
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub uses: Vec<Use>,
    pub derives: Vec<Derive>,
}

#[derive(Clone, Debug)]
pub struct Use {
    pub view: String,
    pub version: Option<i64>,
    /// Empty for all outputs of the view.
    pub names: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Literal {
    pub kind: Type,
    pub value: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Operator {
    pub fn symbol(self) -> &'static str {
        match self {
            Operator::Or => "or",
            Operator::And => "and",
            Operator::Equal => "==",
            Operator::NotEqual => "!=",
            Operator::Less => "<",
            Operator::LessEqual => "<=",
            Operator::Greater => ">",
            Operator::GreaterEqual => ">=",
            Operator::Add => "+",
            Operator::Subtract => "-",
            Operator::Multiply => "*",
            Operator::Divide => "/",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Expr {
    Literal(Literal),
    Name(String),
    /// `view.feature`
    Member(String, String),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    IsNull(Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// A length of time in the largest unit that divides it.
struct Duration(i64);

impl Display for Duration {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let seconds = self.0;
        match seconds {
            0 => write!(f, "0s"),
            _ if seconds % DAY == 0 => write!(f, "{}d", seconds / DAY),
            _ if seconds % HOUR == 0 => write!(f, "{}h", seconds / HOUR),
            _ if seconds % MINUTE == 0 => write!(f, "{}m", seconds / MINUTE),
            _ => write!(f, "{seconds}s"),
        }
    }
}

impl Display for Literal {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match &self.value {
            Value::Number(time) if self.kind == Type::Time => {
                write!(f, "@{}", calendar::time_text(*time))
            }
            Value::Number(number) => f.write_str(&value::number_text(*number, self.kind)),
            Value::Text(text) => {
                let escaped = text
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\t', "\\t");
                write!(f, "\"{escaped}\"")
            }
        }
    }
}

impl Display for Expr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Expr::Literal(literal) => literal.fmt(f),
            Expr::Name(name) => f.write_str(name),
            Expr::Member(view, name) => write!(f, "{view}.{name}"),
            Expr::Negate(operand) => write!(f, "(-{operand})"),
            Expr::Not(operand) => write!(f, "(not {operand})"),
            Expr::IsNull(operand) => write!(f, "({operand} is null)"),
            Expr::Binary(operator, left, right) => {
                write!(f, "({left} {} {right})", operator.symbol())
            }
            Expr::Call(function, arguments) => {
                write!(f, "{function}(")?;
                for (place, argument) in arguments.iter().enumerate() {
                    let comma = if place > 0 { ", " } else { "" };
                    write!(f, "{comma}{argument}")?;
                }
                f.write_str(")")
            }
        }
    }
}

fn write_default(f: &mut Formatter, default: Option<&Literal>) -> fmt::Result {
    match default {
        Some(default) => write!(f, " default {default}; "),
        None => f.write_str("; "),
    }
}

impl Display for Entity {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "entity {}: {};", self.name, self.kind.name())
    }
}

impl Display for Source {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "source {} {{ ", self.name)?;
        for EntityColumn { entity, column } in &self.entities {
            write!(f, "entity {entity} = {column}; ")?;
        }
        write!(f, "time {}; ", self.time)?;
        if let Some((name, kind)) = &self.key {
            write!(f, "key {name}: {}; ", kind.name())?;
        }
        write!(f, "late {}; ", Duration(self.late))?;
        for field in &self.fields {
            let required = if field.required { " required" } else { "" };
            write!(f, "field {}: {}{required}; ", field.name, field.kind.name())?;
        }
        f.write_str("}")
    }
}

impl Display for Feature {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "feature {} = {}(", self.name, self.function)?;
        if let Some(field) = &self.field {
            f.write_str(field)?;
        }
        if let Some(percent) = self.percent {
            write!(f, ", {percent}")?;
        }
        write!(f, ") over {}", Duration(self.window))?;
        write_default(f, self.default.as_ref())
    }
}

impl Display for Derive {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "derive {} = {}", self.name, self.expr)?;
        write_default(f, self.default.as_ref())
    }
}

impl Display for View {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(
            f,
            "view {} version {} {{ from {}; by {}; every {}; ttl {}; delay {}; partition {}; ",
            self.name,
            self.version,
            self.source,
            self.entity,
            Duration(self.every),
            Duration(self.ttl),
            Duration(self.delay),
            Duration(self.partition)
        )?;
        if let Some(filter) = &self.filter {
            write!(f, "where {filter}; ")?;
        }
        for item in &self.items {
            match item {
                Item::Feature(feature) => feature.fmt(f)?,
                Item::Derive(derive) => derive.fmt(f)?,
            }
        }
        f.write_str("}")
    }
}

impl Display for Use {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "use {}", self.view)?;
        if let Some(version) = self.version {
            write!(f, "@{version}")?;
        }
        if !self.names.is_empty() {
            write!(f, " ({})", self.names.join(", "))?;
        }
        f.write_str("; ")
    }
}

impl Display for Service {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "service {} {{ ", self.name)?;
        for used in &self.uses {
            used.fmt(f)?;
        }
        for derive in &self.derives {
            derive.fmt(f)?;
        }
        f.write_str("}")
    }
}
