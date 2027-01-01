//! Statements as they are written, before their names and types are checked.

use crate::hnsw::HnswOptions;
use crate::ivf::IvfOptions;
use crate::value::Value;

#[derive(Debug)]
pub enum Statement {
    CreateCollection {
        name: String,
        dim: i64,
        metric: String,
        fields: Vec<(String, String)>,
    },
    DropCollection {
        name: String,
    },
    CreateIndex {
        name: String,
        index: NewIndex,
    },
    DropIndex {
        name: String,
        index: OldIndex,
    },
    Put {
        name: String,
        points: Vec<NewPoint>,
        replace: bool,
    },
    Update {
        name: String,
        values: Vec<(String, Value)>,
        filter: Option<Filter>,
    },
    Delete {
        name: String,
        filter: Option<Filter>,
    },
    Get {
        name: String,
        id: i64,
    },
    Count {
        name: String,
        filter: Option<Filter>,
    },
    Search(Search),
    Explain(Search),
    Stats {
        name: String,
    },
    Collections,
    Compact {
        name: String,
    },
    Checkpoint,
    Reopen,
    Tear {
        bytes: i64,
    },
    Damage {
        file: String,
        byte: i64,
    },
}

#[derive(Debug)]
pub enum NewIndex {
    Field(String),
    Hnsw(HnswOptions),
    Ivf(IvfOptions),
    Quantized,
}

#[derive(Debug)]
pub enum OldIndex {
    Field(String),
    Hnsw,
    Ivf,
    Quantized,
}

#[derive(Debug)]
pub struct NewPoint {
    pub id: i64,
    /// Components in thousandths.
    pub vector: Vec<i32>,
    pub values: Vec<(String, Value)>,
}

#[derive(Debug)]
pub struct Search {
    pub name: String,
    pub targets: Vec<Target>,
    pub limit: i64,
    pub filter: Option<Filter>,
    pub using: Option<Method>,
    pub ef: i64,
    pub probe: i64,
    pub oversample: i64,
    pub select: Select,
}

#[derive(Debug)]
pub enum Target {
    Vector(Vec<i32>),
    Id(i64),
}

#[derive(Debug)]
pub enum Select {
    All,
    Fields(Vec<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Exact,
    Quantized,
    Ivf,
    Hnsw,
    Filter,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Exact => "exact",
            Method::Quantized => "quantized",
            Method::Ivf => "ivf",
            Method::Hnsw => "hnsw",
            Method::Filter => "filter",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Debug)]
pub enum Filter {
    Or(Box<Filter>, Box<Filter>),
    And(Box<Filter>, Box<Filter>),
    Not(Box<Filter>),
    Compare {
        name: String,
        comparison: Comparison,
        value: Value,
    },
    In {
        name: String,
        values: Vec<Value>,
    },
    Between {
        name: String,
        low: Value,
        high: Value,
    },
    Has {
        name: String,
        tag: String,
    },
    IsNull {
        name: String,
    },
}
