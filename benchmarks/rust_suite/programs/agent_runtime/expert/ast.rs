//! What a script says, as the parser gives it and the binder checks it.

use crate::functions::Function;
use crate::paths::Pattern;
use crate::schema::Schema;
use crate::toolbox::ToolKind;
use crate::value::Value;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Compare {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Literal(Value),
    Template(Vec<Expr>),
    /// A name and the place of its value in the scope, set by the binder.
    Name(String, usize),
    /// The function is set by the binder.
    Call(String, Option<Function>, Vec<Expr>),
    Not(Box<Expr>),
    Negate(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(Compare, Box<Expr>, Box<Expr>),
    Arithmetic(Arithmetic, Box<Expr>, Box<Expr>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    List(Vec<Expr>),
    Object(Vec<(Rc<str>, Expr)>),
}

/// A number with the word before it, which has to be in a range.
#[derive(Clone, Debug)]
pub struct Range {
    pub word: String,
    pub value: i64,
    pub least: i64,
}

#[derive(Clone, Debug)]
pub struct Model {
    /// The number of models before it, set by the binder.
    pub id: usize,
    pub name: String,
    pub latency: i64,
    pub rate: i64,
    pub chunk: i64,
    pub seed: i64,
    pub overload: i64,
    pub rules: Vec<(Expr, Expr)>,
    pub otherwise: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct Tool {
    /// The number of tools before it, set by the binder.
    pub id: usize,
    pub name: String,
    pub schema: Expr,
    pub latency: i64,
    pub fail: i64,
    pub error: String,
    pub result: Expr,
    /// The schema's value and what it means, set by the binder.
    pub shown: Value,
    pub checked: Schema,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Demand {
    Read,
    Write,
    Table,
}

impl Demand {
    pub fn word(self) -> &'static str {
        match self {
            Demand::Read => "read",
            Demand::Write => "write",
            Demand::Table => "table",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub allow: bool,
    pub kind: Demand,
    pub pattern: Pattern,
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub name: String,
    pub model: Option<String>,
    pub system: Rc<str>,
    pub tools: Vec<String>,
    pub plans: Vec<String>,
    pub approve: Vec<String>,
    /// What the names of the model and the tools stand for, set by the binder.
    pub talks_to: Option<Rc<Model>>,
    pub can_use: Vec<Usable>,
    pub rules: Vec<Rule>,
    pub memory: i64,
    pub keep: i64,
    pub summary: i64,
    pub clip: i64,
    pub turns: i64,
}

/// A tool of an agent.
#[derive(Clone, Debug)]
pub struct Usable {
    pub name: Rc<str>,
    pub kind: ToolKind,
    pub needs_approval: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Type {
    Int,
    Float,
    Str,
    Bool,
    List,
    Object,
    Any,
}

impl Type {
    pub fn fits(self, value: &Value) -> bool {
        match self {
            Type::Int => matches!(value, Value::Int(_)),
            Type::Float => matches!(value, Value::Int(_) | Value::Float(_)),
            Type::Str => matches!(value, Value::Text(_)),
            Type::Bool => matches!(value, Value::Bool(_)),
            Type::List => matches!(value, Value::List(_)),
            Type::Object => matches!(value, Value::Object(_)),
            Type::Any => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: Rc<str>,
    pub kind: Type,
    pub default: Option<Expr>,
    /// The default's value, set by the binder.
    pub value: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub steps: Option<i64>,
    pub tokens: Option<i64>,
    pub time: Option<i64>,
}

#[derive(Clone, Debug)]
pub enum Action {
    Set(Expr),
    Call(String, Expr),
    Ask(Expr, Option<String>),
    Run(String, Expr),
}

#[derive(Clone, Debug)]
pub struct Each {
    pub item: String,
    pub list: Expr,
    pub lanes: i64,
}

/// The options that are checked in source order.
#[derive(Clone, Debug)]
pub enum Reference {
    After,
    When,
    Error,
    Agent,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub name: String,
    pub each: Option<Each>,
    pub action: Action,
    pub order: Vec<Reference>,
    pub after: Vec<String>,
    pub when: Option<Expr>,
    pub error: Option<Expr>,
    pub agent: Option<String>,
    pub retry: i64,
    pub backoff: i64,
    pub factor: i64,
    pub most: i64,
    pub timeout: Option<i64>,
    /// The agent that does the step, set by the binder.
    pub done_by: Option<Rc<Agent>>,
    /// The step that is continued and those this one waits for, set by the binder.
    pub continues: Option<usize>,
    pub waits_for: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub agent: String,
    pub parallel: i64,
    pub limits: Limits,
    pub steps: Vec<Step>,
    pub result: Expr,
}

impl Plan {
    pub fn step(&self, name: &str) -> Option<usize> {
        self.steps.iter().position(|step| step.name == name)
    }
}

/// An answer that `run` gives beforehand to approvals of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub tool: String,
    pub yes: bool,
    pub after: i64,
}

#[derive(Debug)]
pub enum Statement {
    Model(Model, Vec<Range>),
    Tool(Tool, Vec<Range>),
    Agent(Agent, Vec<Range>),
    Plan(Plan, Vec<Range>),
    File(String, String),
    Remove(String),
    Eval(Expr),
    Run {
        plan: String,
        args: Expr,
        name: String,
        seed: i64,
        stop: Option<i64>,
        answers: Vec<Answer>,
        ranges: Vec<Range>,
    },
    Resume {
        name: String,
        stop: Option<i64>,
        answers: Vec<(i64, bool)>,
        ranges: Vec<Range>,
    },
    Replay(String),
    Tear(String, i64),
    Alter {
        name: String,
        record: i64,
        old: String,
        new: String,
    },
    ShowLog(String, Option<String>),
    ShowTable(String),
    ShowMessages(String, String, i64),
    ShowState(String),
    ShowFile(String),
    ShowTool(String),
    Forget(String),
    Totals,
}

/// Everything that a script has defined.
#[derive(Default)]
pub struct Definitions {
    pub models: BTreeMap<String, Rc<Model>>,
    pub tools: BTreeMap<String, Rc<Tool>>,
    pub agents: BTreeMap<String, Rc<Agent>>,
    pub plans: BTreeMap<String, Rc<Plan>>,
}
