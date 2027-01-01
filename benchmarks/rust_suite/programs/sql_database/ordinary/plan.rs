//! Resolves names and chooses access paths.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::rc::Rc;

use crate::ast::{self, Comparison};
use crate::error::{Error, Result};
use crate::schema::{Schema, Table};
use crate::value::{Arithmetic, Type, Value};

/// An expression whose names are resolved. `Column` is a position in the
/// joined row, `Aggregate` one in the group's results.
#[derive(Clone, Debug)]
pub enum Expr {
    Literal(Value),
    Column(usize),
    Aggregate(usize),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Arithmetic(Arithmetic, Box<Expr>, Box<Expr>),
    Concat(Box<Expr>, Box<Expr>),
    Compare(Comparison, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>),
    Between {
        value: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
    },
    InList(Box<Expr>, Vec<Expr>),
    InQuery(Box<Expr>, Rc<Subquery>),
    Like(Box<Expr>, Box<Expr>),
    /// A scalar query or `EXISTS`.
    Subquery(Rc<Subquery>),
    Case {
        operand: Option<Box<Expr>>,
        arms: Vec<(Expr, Expr)>,
        otherwise: Option<Box<Expr>>,
    },
    Cast(Box<Expr>, Type),
    Call(Function, Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Abs,
    Length,
    Lower,
    Upper,
    Substr,
    Replace,
    Instr,
    Trim,
    Coalesce,
    NullIf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubqueryUse {
    Scalar,
    Exists,
    In,
}

/// A query inside an expression. It runs once, when it is first needed.
#[derive(Debug)]
pub struct Subquery {
    pub usage: SubqueryUse,
    pub plan: QueryPlan,
    pub result: OnceCell<SubqueryResult>,
}

#[derive(Debug)]
pub enum SubqueryResult {
    Value(Value),
    Set {
        values: HashSet<Value>,
        has_null: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AggregateFunction {
    CountRows,
    Count,
    CountDistinct,
    Sum,
    Average,
    Min,
    Max,
}

#[derive(Debug)]
pub struct Aggregate {
    pub function: AggregateFunction,
    /// `None` only for `COUNT(*)`.
    pub argument: Option<Expr>,
}

#[derive(Debug)]
pub struct QueryPlan {
    pub selects: Vec<SelectPlan>,
    /// The alias or column name of each output column.
    pub names: Vec<Option<String>>,
    pub sort: Vec<SortKey>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}

#[derive(Debug)]
pub struct SortKey {
    pub column: usize,
    pub descending: bool,
}

#[derive(Debug)]
pub struct SelectPlan {
    /// Whether this select joins the ones before it with `UNION ALL`.
    pub union_all: bool,
    pub sources: Vec<SourcePlan>,
    /// The number of columns in the joined row.
    pub width: usize,
    /// The condition of a select without sources.
    pub constant_filters: Vec<Expr>,
    pub grouping: Option<Grouping>,
    /// The output columns, then the sort keys that are not among them.
    pub items: Vec<Expr>,
    pub distinct: bool,
}

#[derive(Debug)]
pub struct Grouping {
    pub keys: Vec<Expr>,
    pub aggregates: Vec<Aggregate>,
    pub having: Option<Expr>,
}

#[derive(Debug)]
pub struct SourcePlan {
    pub name: String,
    pub input: Input,
    /// The position of the source's first column in the joined row.
    pub offset: usize,
    pub width: usize,
    pub left_join: bool,
    pub access: Access,
    /// The conjuncts of a `LEFT JOIN`.
    pub on: Vec<Expr>,
    /// The shared conjuncts tested once this source is joined.
    pub filters: Vec<Expr>,
}

#[derive(Debug)]
pub enum Input {
    Table(Rc<Table>),
    Derived(Box<QueryPlan>),
}

#[derive(Debug)]
pub enum Access {
    RowidEqual(Expr),
    RowidRange(RangePlan),
    Index {
        /// The position in the table's indexes.
        index: usize,
        equal: Vec<Expr>,
        range: RangePlan,
    },
    /// Pairs of a column of the source and the expression it equals.
    Hash(Vec<(usize, Expr)>),
    Scan,
}

#[derive(Debug, Default)]
pub struct RangePlan {
    pub lower: Option<BoundPlan>,
    pub upper: Option<BoundPlan>,
}

impl RangePlan {
    pub fn is_empty(&self) -> bool {
        self.lower.is_none() && self.upper.is_none()
    }
}

#[derive(Debug)]
pub struct BoundPlan {
    pub expr: Expr,
    pub inclusive: bool,
}

impl Expr {
    /// Calls `visit` with this expression and every one inside it. The insides
    /// of subqueries and aggregate arguments are not included.
    pub fn walk(&self, visit: &mut dyn FnMut(&Expr)) {
        visit(self);
        match self {
            Expr::Literal(_) | Expr::Column(_) | Expr::Aggregate(_) | Expr::Subquery(_) => {}
            Expr::Negate(a)
            | Expr::Not(a)
            | Expr::IsNull(a)
            | Expr::Cast(a, _)
            | Expr::InQuery(a, _) => a.walk(visit),
            Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::Arithmetic(_, a, b)
            | Expr::Concat(a, b)
            | Expr::Compare(_, a, b)
            | Expr::Like(a, b) => {
                a.walk(visit);
                b.walk(visit);
            }
            Expr::Between { value, low, high } => {
                for part in [value, low, high] {
                    part.walk(visit);
                }
            }
            Expr::InList(a, list) => {
                a.walk(visit);
                list.iter().for_each(|e| e.walk(visit));
            }
            Expr::Call(_, list) => list.iter().for_each(|e| e.walk(visit)),
            Expr::Case {
                operand,
                arms,
                otherwise,
            } => {
                for part in operand.iter().chain(otherwise) {
                    part.walk(visit);
                }
                for (when, then) in arms {
                    when.walk(visit);
                    then.walk(visit);
                }
            }
        }
    }

    /// Splits an expression at its top-level `AND`s.
    fn into_conjuncts(self, out: &mut Vec<Expr>) {
        match self {
            Expr::And(left, right) => {
                left.into_conjuncts(out);
                right.into_conjuncts(out);
            }
            other => out.push(other),
        }
    }
}

// Names.

/// The columns that names can refer to.
struct ScopeSource<'a> {
    name: &'a str,
    columns: Vec<String>,
    offset: usize,
}

fn resolve(sources: &[ScopeSource], source: Option<&str>, name: &str) -> Result<usize> {
    let mut found = None;
    for candidate in sources
        .iter()
        .filter(|s| source.is_none_or(|wanted| wanted == s.name))
    {
        for (position, column) in candidate.columns.iter().enumerate() {
            if column == name && found.replace(candidate.offset + position).is_some() {
                return Err(Error::AmbiguousColumn);
            }
        }
    }
    found.ok_or(Error::NoSuchColumn)
}

struct Binder<'a> {
    /// `None` where subqueries are not allowed.
    schema: Option<&'a Schema>,
    sources: &'a [ScopeSource<'a>],
    /// Where aggregates go, or `None` where they are not allowed.
    aggregates: Option<Vec<Aggregate>>,
}

impl<'a> Binder<'a> {
    fn new(schema: &'a Schema, sources: &'a [ScopeSource<'a>]) -> Self {
        Binder {
            schema: Some(schema),
            sources,
            aggregates: None,
        }
    }

    fn aggregate_count(&self) -> usize {
        self.aggregates.as_ref().map_or(0, Vec::len)
    }

    fn boxed(&mut self, expr: &ast::Expr) -> Result<Box<Expr>> {
        self.bind(expr).map(Box::new)
    }

    fn list(&mut self, exprs: &[ast::Expr]) -> Result<Vec<Expr>> {
        exprs.iter().map(|e| self.bind(e)).collect()
    }

    fn optional(&mut self, expr: &Option<ast::Expr>) -> Result<Option<Expr>> {
        expr.as_ref().map(|e| self.bind(e)).transpose()
    }

    fn bind(&mut self, expr: &ast::Expr) -> Result<Expr> {
        use ast::Expr as Ast;
        Ok(match expr {
            Ast::Literal(value) => Expr::Literal(value.clone()),
            Ast::Column { source, name } => {
                Expr::Column(resolve(self.sources, source.as_deref(), name)?)
            }
            Ast::Negate(a) => Expr::Negate(self.boxed(a)?),
            Ast::Not(a) => Expr::Not(self.boxed(a)?),
            Ast::And(a, b) => Expr::And(self.boxed(a)?, self.boxed(b)?),
            Ast::Or(a, b) => Expr::Or(self.boxed(a)?, self.boxed(b)?),
            Ast::Arithmetic(op, a, b) => Expr::Arithmetic(*op, self.boxed(a)?, self.boxed(b)?),
            Ast::Concat(a, b) => Expr::Concat(self.boxed(a)?, self.boxed(b)?),
            Ast::Compare(op, a, b) => Expr::Compare(*op, self.boxed(a)?, self.boxed(b)?),
            Ast::IsNull(a) => Expr::IsNull(self.boxed(a)?),
            Ast::Between { value, low, high } => Expr::Between {
                value: self.boxed(value)?,
                low: self.boxed(low)?,
                high: self.boxed(high)?,
            },
            Ast::InList(a, list) => Expr::InList(self.boxed(a)?, self.list(list)?),
            Ast::InQuery(a, query) => {
                Expr::InQuery(self.boxed(a)?, self.subquery(query, SubqueryUse::In)?)
            }
            Ast::Like(a, b) => Expr::Like(self.boxed(a)?, self.boxed(b)?),
            Ast::Scalar(query) => Expr::Subquery(self.subquery(query, SubqueryUse::Scalar)?),
            Ast::Exists(query) => Expr::Subquery(self.subquery(query, SubqueryUse::Exists)?),
            Ast::Case {
                operand,
                arms,
                otherwise,
            } => Expr::Case {
                operand: operand.as_ref().map(|e| self.boxed(e)).transpose()?,
                arms: arms
                    .iter()
                    .map(|(when, then)| Ok((self.bind(when)?, self.bind(then)?)))
                    .collect::<Result<_>>()?,
                otherwise: otherwise.as_ref().map(|e| self.boxed(e)).transpose()?,
            },
            Ast::Cast(a, ty) => Expr::Cast(self.boxed(a)?, *ty),
            Ast::CountRows => self.aggregate(AggregateFunction::CountRows, None)?,
            Ast::CountDistinct(a) => self.aggregate(AggregateFunction::CountDistinct, Some(a))?,
            Ast::Call { name, arguments } => self.call(name, arguments)?,
        })
    }

    fn subquery(&mut self, query: &ast::Query, usage: SubqueryUse) -> Result<Rc<Subquery>> {
        let plan = plan_query(self.schema.ok_or(Error::Syntax)?, query)?;
        if usage != SubqueryUse::Exists && plan.names.len() != 1 {
            return Err(Error::Columns);
        }
        Ok(Rc::new(Subquery {
            usage,
            plan,
            result: OnceCell::new(),
        }))
    }

    fn call(&mut self, name: &str, arguments: &[ast::Expr]) -> Result<Expr> {
        let aggregate = match name {
            "count" => Some(AggregateFunction::Count),
            "sum" => Some(AggregateFunction::Sum),
            "avg" => Some(AggregateFunction::Average),
            "min" => Some(AggregateFunction::Min),
            "max" => Some(AggregateFunction::Max),
            _ => None,
        };
        if let Some(function) = aggregate {
            let [argument] = arguments else {
                return Err(Error::NoSuchFunction);
            };
            return self.aggregate(function, Some(argument));
        }
        let (function, count) = match name {
            "abs" => (Function::Abs, 1),
            "length" => (Function::Length, 1),
            "lower" => (Function::Lower, 1),
            "upper" => (Function::Upper, 1),
            "substr" => (Function::Substr, 3),
            "replace" => (Function::Replace, 3),
            "instr" => (Function::Instr, 2),
            "trim" => (Function::Trim, 1),
            "coalesce" => (Function::Coalesce, arguments.len().max(1)),
            "nullif" => (Function::NullIf, 2),
            _ => return Err(Error::NoSuchFunction),
        };
        if arguments.len() != count {
            return Err(Error::NoSuchFunction);
        }
        Ok(Expr::Call(function, self.list(arguments)?))
    }

    fn aggregate(
        &mut self,
        function: AggregateFunction,
        argument: Option<&ast::Expr>,
    ) -> Result<Expr> {
        // Without the list, an aggregate in the argument is refused.
        let mut aggregates = self.aggregates.take().ok_or(Error::Aggregate)?;
        let argument = argument.map(|a| self.bind(a)).transpose()?;
        aggregates.push(Aggregate { function, argument });
        let position = aggregates.len() - 1;
        self.aggregates = Some(aggregates);
        Ok(Expr::Aggregate(position))
    }
}

/// Resolves the `CHECK` of each column of a new table.
pub fn bind_checks(
    table: &str,
    names: &[&str],
    columns: &[ast::ColumnDef],
) -> Result<Vec<Option<Expr>>> {
    let columns_in_scope = names.iter().map(|n| n.to_string()).collect();
    let sources = [ScopeSource {
        name: table,
        columns: columns_in_scope,
        offset: 0,
    }];
    let mut binder = Binder {
        schema: None,
        sources: &sources,
        aggregates: None,
    };
    columns
        .iter()
        .map(|column| binder.optional(&column.check))
        .collect()
}

/// Resolves an expression that has no columns.
pub fn bind_constant(schema: &Schema, expr: &ast::Expr) -> Result<Expr> {
    Binder::new(schema, &[]).bind(expr)
}

// Queries.

pub fn plan_query(schema: &Schema, query: &ast::Query) -> Result<QueryPlan> {
    let union = !query.rest.is_empty();
    let inner_order: &[ast::OrderTerm] = if union { &[] } else { &query.order_by };
    let (first, names, mut sort) = plan_select(schema, &query.first, inner_order)?;
    let mut selects = vec![first];
    for union in &query.rest {
        let (mut select, other_names, _) = plan_select(schema, &union.select, &[])?;
        if other_names.len() != names.len() {
            return Err(Error::Columns);
        }
        select.union_all = union.all;
        selects.push(select);
    }
    if union {
        sort = query
            .order_by
            .iter()
            .map(|term| {
                let column = output_position(&term.expr, &names)?.ok_or(Error::NoSuchColumn)?;
                Ok(SortKey {
                    column,
                    descending: term.descending,
                })
            })
            .collect::<Result<_>>()?;
    }
    let mut constants = Binder::new(schema, &[]);
    let limit = constants.optional(&query.limit)?;
    let offset = constants.optional(&query.offset)?;
    Ok(QueryPlan {
        selects,
        names,
        sort,
        limit,
        offset,
    })
}

/// The output column that a `GROUP BY` or `ORDER BY` term names by its
/// position, if it is an integer.
fn literal_position(expr: &ast::Expr, count: usize) -> Result<Option<usize>> {
    match expr {
        ast::Expr::Literal(Value::Integer(n)) => match usize::try_from(*n) {
            Ok(n) if (1..=count).contains(&n) => Ok(Some(n - 1)),
            _ => Err(Error::NoSuchColumn),
        },
        _ => Ok(None),
    }
}

/// The output column that a term names by position or by name.
fn output_position(expr: &ast::Expr, names: &[Option<String>]) -> Result<Option<usize>> {
    if let ast::Expr::Column { source: None, name } = expr {
        return Ok(names.iter().position(|n| n.as_ref() == Some(name)));
    }
    literal_position(expr, names.len())
}

fn plan_select(
    schema: &Schema,
    select: &ast::Select,
    order_by: &[ast::OrderTerm],
) -> Result<(SelectPlan, Vec<Option<String>>, Vec<SortKey>)> {
    let (scope, inputs, width) = open_sources(schema, &select.sources)?;

    // Conjuncts.
    let mut shared = Vec::new();
    if let Some(filter) = &select.filter {
        Binder::new(schema, &scope)
            .bind(filter)?
            .into_conjuncts(&mut shared);
    }
    let mut own = Vec::new();
    for (k, source) in select.sources.iter().enumerate() {
        let mut left = None;
        if let Some(join) = &source.join {
            let on = Binder::new(schema, &scope[..=k]).bind(&join.on)?;
            if join.left {
                on.into_conjuncts(left.insert(Vec::new()));
            } else {
                on.into_conjuncts(&mut shared);
            }
        }
        own.push(left);
    }

    // Outputs.
    let mut binder = Binder::new(schema, &scope);
    binder.aggregates = Some(Vec::new());
    let mut items = Vec::new();
    let mut names = Vec::new();
    let mut aggregated = Vec::new();
    for item in &select.items {
        let aggregates_before = binder.aggregate_count();
        match item {
            ast::Item::Expr { expr, alias } => {
                items.push(binder.bind(expr)?);
                names.push(alias.clone().or_else(|| match expr {
                    ast::Expr::Column { name, .. } => Some(name.clone()),
                    _ => None,
                }));
            }
            ast::Item::All => expand(&scope, &mut items, &mut names),
            ast::Item::AllOf(name) => {
                let matching = scope.iter().filter(|s| s.name == name);
                if matching.clone().next().is_none() {
                    return Err(Error::NoSuchTable);
                }
                expand(matching, &mut items, &mut names);
            }
        }
        aggregated.resize(items.len(), binder.aggregate_count() > aggregates_before);
    }
    if items.is_empty() {
        return Err(Error::Columns);
    }

    let mut key_binder = Binder::new(schema, &scope);
    let keys = select
        .group_by
        .iter()
        .map(|term| bind_group_key(&mut key_binder, term, &names, &items, &aggregated))
        .collect::<Result<Vec<_>>>()?;
    let having = binder.optional(&select.having)?;
    let mut sort = Vec::new();
    for term in order_by {
        let column = match output_position(&term.expr, &names)? {
            Some(position) => position,
            None if select.distinct => return Err(Error::NoSuchColumn),
            None => {
                items.push(binder.bind(&term.expr)?);
                items.len() - 1
            }
        };
        sort.push(SortKey {
            column,
            descending: term.descending,
        });
    }

    let aggregates = binder.aggregates.unwrap_or_default();
    let grouped = !keys.is_empty() || having.is_some() || !aggregates.is_empty();
    let grouping = grouped.then_some(Grouping {
        keys,
        aggregates,
        having,
    });
    let (sources, constant_filters) = plan_sources(&scope, inputs, shared, own);
    let plan = SelectPlan {
        union_all: false,
        sources,
        width,
        constant_filters,
        grouping,
        items,
        distinct: select.distinct,
    };
    Ok((plan, names, sort))
}

/// Adds every column of `sources` to the outputs.
fn expand<'a>(
    sources: impl IntoIterator<Item = &'a ScopeSource<'a>>,
    items: &mut Vec<Expr>,
    names: &mut Vec<Option<String>>,
) {
    for source in sources {
        for (position, column) in source.columns.iter().enumerate() {
            items.push(Expr::Column(source.offset + position));
            names.push(Some(column.clone()));
        }
    }
}

/// A `GROUP BY` term is an output position, a source column, an output alias
/// or an expression. `aggregated` tells which outputs hold an aggregate.
fn bind_group_key(
    binder: &mut Binder,
    term: &ast::Expr,
    names: &[Option<String>],
    items: &[Expr],
    aggregated: &[bool],
) -> Result<Expr> {
    let mut position = literal_position(term, names.len())?;
    if let ast::Expr::Column { source: None, name } = term {
        if resolve(binder.sources, None, name) == Err(Error::NoSuchColumn) {
            position = output_position(term, names)?;
        }
    }
    match position {
        Some(position) if aggregated[position] => Err(Error::Aggregate),
        Some(position) => Ok(items[position].clone()),
        None => binder.bind(term),
    }
}

/// Finds the tables and plans the derived tables of a `FROM`.
fn open_sources<'a>(
    schema: &Schema,
    sources: &'a [ast::Source],
) -> Result<(Vec<ScopeSource<'a>>, Vec<Input>, usize)> {
    let mut scope = Vec::new();
    let mut inputs = Vec::new();
    let mut offset = 0;
    for source in sources {
        let (input, columns): (Input, Vec<String>) = match &source.kind {
            ast::SourceKind::Table(name) => {
                let table = schema.table(name)?;
                let columns = table.columns.iter().map(|c| c.name.clone()).collect();
                (Input::Table(table), columns)
            }
            ast::SourceKind::Derived(query) => {
                let plan = plan_query(schema, query)?;
                let columns = plan
                    .names
                    .iter()
                    .enumerate()
                    .map(|(k, name)| name.clone().unwrap_or_else(|| format!("column{}", k + 1)))
                    .collect();
                (Input::Derived(Box::new(plan)), columns)
            }
        };
        let width = columns.len();
        scope.push(ScopeSource {
            name: &source.name,
            columns,
            offset,
        });
        inputs.push(input);
        offset += width;
    }
    Ok((scope, inputs, offset))
}

/// Plans the `WHERE` of an `UPDATE` or `DELETE`.
pub fn plan_table(
    schema: &Schema,
    table: &Rc<Table>,
    filter: &Option<ast::Expr>,
) -> Result<SourcePlan> {
    let scope = [table_scope(table)];
    let mut shared = Vec::new();
    if let Some(filter) = filter {
        Binder::new(schema, &scope)
            .bind(filter)?
            .into_conjuncts(&mut shared);
    }
    let (mut sources, _) = plan_sources(
        &scope,
        vec![Input::Table(table.clone())],
        shared,
        vec![None],
    );
    Ok(sources.remove(0))
}

/// Resolves an expression over the columns of one table.
pub fn bind_in_table(schema: &Schema, table: &Table, expr: &ast::Expr) -> Result<Expr> {
    Binder::new(schema, &[table_scope(table)]).bind(expr)
}

fn table_scope(table: &Table) -> ScopeSource<'_> {
    let columns = table.columns.iter().map(|c| c.name.clone()).collect();
    ScopeSource {
        name: &table.name,
        columns,
        offset: 0,
    }
}

// Access paths.

/// The last source an expression refers to.
fn last_source(expr: &Expr, scope: &[ScopeSource]) -> Option<usize> {
    let mut last = None;
    expr.walk(&mut |part| {
        if let Expr::Column(column) = part {
            last = last.max(Some(source_of(*column, scope)));
        }
    });
    last
}

fn source_of(column: usize, scope: &[ScopeSource]) -> usize {
    scope.partition_point(|source| source.offset <= column) - 1
}

/// Returns the sources and, when there are none, the conjuncts to test.
fn plan_sources(
    scope: &[ScopeSource],
    inputs: Vec<Input>,
    shared: Vec<Expr>,
    own: Vec<Option<Vec<Expr>>>,
) -> (Vec<SourcePlan>, Vec<Expr>) {
    let mut plans = Vec::new();
    for (k, (input, own)) in inputs.into_iter().zip(own).enumerate() {
        let candidates = find_candidates(own.as_ref().unwrap_or(&shared), k, scope);
        plans.push(SourcePlan {
            name: scope[k].name.to_string(),
            access: choose_access(&input, &candidates),
            input,
            offset: scope[k].offset,
            width: scope[k].columns.len(),
            left_join: own.is_some(),
            on: own.unwrap_or_default(),
            filters: Vec::new(),
        });
    }
    if plans.is_empty() {
        return (plans, shared);
    }
    for conjunct in shared {
        let last = last_source(&conjunct, scope).unwrap_or(0);
        plans[last].filters.push(conjunct);
    }
    (plans, Vec::new())
}

/// A conjunct `column op expr`, where `expr` uses only earlier sources.
struct Candidate<'a> {
    /// The position in the source's columns.
    column: usize,
    op: Comparison,
    expr: &'a Expr,
    /// Whether `expr` refers to any source.
    joins: bool,
}

fn find_candidates<'a>(
    conjuncts: &'a [Expr],
    k: usize,
    scope: &[ScopeSource],
) -> Vec<Candidate<'a>> {
    let usable = |op, left: &Expr, right: &'a Expr| match left {
        Expr::Column(column) if source_of(*column, scope) == k => {
            let last = last_source(right, scope);
            last.is_none_or(|last| last < k).then(|| Candidate {
                column: column - scope[k].offset,
                op,
                expr: right,
                joins: last.is_some(),
            })
        }
        _ => None,
    };
    let either = |op, left: &'a Expr, right: &'a Expr| {
        usable(op, left, right).or_else(|| usable(flip(op), right, left))
    };
    let mut candidates = Vec::new();
    for conjunct in conjuncts {
        match conjunct {
            Expr::Compare(Comparison::NotEqual, ..) => {}
            Expr::Compare(op, left, right) => candidates.extend(either(*op, left, right)),
            Expr::Between { value, low, high } => {
                candidates.extend(either(Comparison::GreaterEqual, value, low));
                candidates.extend(either(Comparison::LessEqual, value, high));
            }
            _ => {}
        }
    }
    candidates
}

/// The comparison with its sides exchanged.
fn flip(op: Comparison) -> Comparison {
    match op {
        Comparison::Less => Comparison::Greater,
        Comparison::LessEqual => Comparison::GreaterEqual,
        Comparison::Greater => Comparison::Less,
        Comparison::GreaterEqual => Comparison::LessEqual,
        same => same,
    }
}

fn equality<'a>(candidates: &[Candidate<'a>], column: usize) -> Option<&'a Expr> {
    candidates
        .iter()
        .find(|c| c.column == column && c.op == Comparison::Equal)
        .map(|c| c.expr)
}

/// The first lower and the first upper bound of a column.
fn range(candidates: &[Candidate], column: usize) -> RangePlan {
    let bound = |inclusive_op, exclusive_op| {
        candidates
            .iter()
            .find(|c| c.column == column && (c.op == inclusive_op || c.op == exclusive_op))
            .map(|c| BoundPlan {
                expr: c.expr.clone(),
                inclusive: c.op == inclusive_op,
            })
    };
    RangePlan {
        lower: bound(Comparison::GreaterEqual, Comparison::Greater),
        upper: bound(Comparison::LessEqual, Comparison::Less),
    }
}

fn choose_access(input: &Input, candidates: &[Candidate]) -> Access {
    if let Input::Table(table) = input {
        if let Some(access) = choose_tree_access(table, candidates) {
            return access;
        }
    }
    let keys: Vec<_> = candidates
        .iter()
        .filter(|c| c.op == Comparison::Equal && c.joins)
        .map(|c| (c.column, c.expr.clone()))
        .collect();
    if keys.is_empty() {
        Access::Scan
    } else {
        Access::Hash(keys)
    }
}

fn choose_tree_access(table: &Table, candidates: &[Candidate]) -> Option<Access> {
    if let Some(expr) = table
        .rowid_column
        .and_then(|column| equality(candidates, column))
    {
        return Some(Access::RowidEqual(expr.clone()));
    }
    let next_range = |columns: &[usize], equal: usize| {
        columns
            .get(equal)
            .map(|&column| range(candidates, column))
            .unwrap_or_default()
    };
    let mut best = None;
    for (position, index) in table.indexes.iter().enumerate() {
        let equal = index
            .columns
            .iter()
            .take_while(|&&c| equality(candidates, c).is_some())
            .count();
        let has_range = !next_range(&index.columns, equal).is_empty();
        let rank = (equal, index.unique, has_range);
        if equal > 0 && best.is_none_or(|(best_rank, _)| rank > best_rank) {
            best = Some((rank, position));
        }
    }
    if let Some(((equal, ..), position)) = best {
        let columns = &table.indexes[position].columns;
        let expr = |&column: &usize| equality(candidates, column).cloned();
        return Some(Access::Index {
            index: position,
            equal: columns[..equal].iter().filter_map(expr).collect(),
            range: next_range(columns, equal),
        });
    }
    if let Some(column) = table.rowid_column {
        let range = range(candidates, column);
        if !range.is_empty() {
            return Some(Access::RowidRange(range));
        }
    }
    table
        .indexes
        .iter()
        .enumerate()
        .find_map(|(position, index)| {
            let range = next_range(&index.columns, 0);
            (!range.is_empty()).then(|| Access::Index {
                index: position,
                equal: Vec::new(),
                range,
            })
        })
}

// EXPLAIN.

/// One line for each step of a plan.
pub fn explain(plan: &QueryPlan, lines: &mut Vec<String>) {
    for select in &plan.selects {
        if select.sources.is_empty() {
            lines.push("row".to_string());
        }
        for source in &select.sources {
            if let Input::Derived(query) = &source.input {
                explain(query, lines);
            }
            lines.push(explain_source(source));
        }
        if select.grouping.is_some() {
            lines.push("group".to_string());
        }
        if select.distinct {
            lines.push("distinct".to_string());
        }
    }
    if plan.selects.len() > 1 {
        lines.push("union".to_string());
    }
    if !plan.sort.is_empty() {
        lines.push("sort".to_string());
    }
    if plan.limit.is_some() {
        lines.push("limit".to_string());
    }
}

fn explain_source(source: &SourcePlan) -> String {
    let name = &source.name;
    let mut line = match (&source.access, &source.input) {
        (Access::RowidEqual(_), _) => format!("rowid {name} eq"),
        (Access::RowidRange(_), _) => format!("rowid {name} range"),
        (
            Access::Index {
                index,
                equal,
                range,
            },
            Input::Table(table),
        ) => format!(
            "index {name} {} eq={} range={}",
            table.indexes[*index].name,
            equal.len(),
            !range.is_empty() as u8,
        ),
        (Access::Hash(keys), _) => format!("hash {name} keys={}", keys.len()),
        (Access::Scan | Access::Index { .. }, _) => format!("scan {name}"),
    };
    if source.left_join {
        line.push_str(" left");
    }
    line
}
