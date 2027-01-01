//! Statements and expressions as they are written.

use crate::number::Number;
use crate::statistics::Statistic;
use crate::value::Literal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    Different,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// A metric's name with a statistic, and how that was written if it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    pub name: String,
    pub statistic: Statistic,
    pub written: Option<String>,
}

impl Metric {
    pub fn column(&self) -> String {
        match &self.written {
            Some(written) => format!("metric.{}.{written}", self.name),
            None => format!("metric.{}", self.name),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Expr {
    Number(Number),
    Text(String),
    Bool(bool),
    /// A field of a run, or a column in `order`.
    Plain(String),
    Param(String),
    Tag(String),
    Metric(Metric),
    Call(String, Vec<Expr>),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(Comparison, Box<Expr>, Box<Expr>),
    Calculate(Arithmetic, Box<Expr>, Box<Expr>),
    Matches(Box<Expr>, String),
    In(Box<Expr>, Vec<Literal>),
    IsMissing(Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub expr: Expr,
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Sort {
    pub expr: Expr,
    pub descending: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Smooth {
    None,
    Ema(f64),
    Mean(usize),
    Median(usize),
}

pub struct Query {
    pub project: String,
    pub filter: Option<Expr>,
    pub group: Vec<Item>,
    pub select: Vec<Item>,
    pub order: Vec<Sort>,
    pub limit: Option<usize>,
    pub offset: usize,
}

pub struct Chart {
    pub metric: String,
    pub band: Option<Expr>,
    pub smooth: Smooth,
    pub points: usize,
    pub log: bool,
    pub size: (u32, u32),
    pub title: Option<String>,
}

pub enum Contents {
    File(String),
    Text(String),
}

pub struct Halving {
    pub rounds: u64,
    pub keep: u64,
    pub metric: Metric,
    pub highest: bool,
}

pub enum Method {
    Grid,
    Random {
        trials: u64,
        seed: u64,
        halving: Option<Halving>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Linear,
    Log,
    Whole,
}

pub enum Domain {
    Choice(Vec<Literal>),
    Between(i64, i64, Scale),
}

pub struct Axis {
    pub name: String,
    pub domain: Domain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Finished,
    Failed,
    Killed,
}

impl State {
    pub const ALL: [State; 4] = [
        State::Running,
        State::Finished,
        State::Failed,
        State::Killed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Finished => "finished",
            State::Failed => "failed",
            State::Killed => "killed",
        }
    }

    pub fn from_name(name: &str) -> Option<State> {
        State::ALL.into_iter().find(|state| state.name() == name)
    }
}

pub enum Statement {
    Project(String),
    Start {
        project: String,
        name: String,
        parent: Option<u64>,
        time: Option<u64>,
    },
    SetParams(u64, Vec<(String, Literal)>),
    SetTags(u64, Vec<(String, String)>),
    Log {
        run: u64,
        step: u64,
        /// In units, nothing for `nan`.
        values: Vec<(String, Option<i64>)>,
    },
    Finish {
        run: u64,
        state: State,
        time: Option<u64>,
    },
    Delete(u64),
    Artefact(u64, String, Contents),
    Fetch {
        run: u64,
        name: String,
        version: Option<u64>,
        file: String,
    },
    Artefacts(u64),
    Show(u64),
    Tree(String),
    Status,
    Runs(Query),
    Count(String, Option<Expr>),
    Compare(Vec<u64>, Option<Vec<String>>),
    Importance(String, Metric, Option<Expr>),
    Series {
        run: u64,
        metric: String,
        smooth: Smooth,
        points: Option<usize>,
    },
    Chart {
        project: String,
        file: String,
        filter: Option<Expr>,
        chart: Chart,
    },
    Report {
        project: String,
        file: String,
        title: Option<String>,
        by: Option<Metric>,
    },
    Export {
        project: String,
        file: String,
        filter: Option<Expr>,
    },
    Import {
        file: String,
        project: String,
    },
    Sweep {
        name: String,
        project: String,
        method: Method,
        axes: Vec<Axis>,
    },
    Trial(String, Option<u64>),
    Advance(String),
    Trials(String),
    Checkpoint,
    Compact,
    Gc,
    Reopen,
    Tear(u64),
    Damage(String, u64),
}
