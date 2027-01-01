//! Resolves names and chooses access paths. Plans live in the statement's
//! arena.

use std::cell::Cell;

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;
use hashbrown::HashTable;

use crate::ast::{
    AggregateFunction, Boxed, Comparison, Expr, Function, Item, Name, OrderTerm, Query, Select,
    Source, SourceKind, Subquery, SubqueryUse,
};
use crate::error::{Error, Result};
use crate::record::Used;
use crate::schema::{Schema, Table};
use crate::value::Value;

pub enum SubqueryResult<'a> {
    Value(Value<'a>),
    Set {
        values: HashTable<Value<'a>, &'a Bump>,
        has_null: bool,
    },
}

#[derive(Clone, Copy)]
pub struct Aggregate<'a> {
    pub function: AggregateFunction,
    /// `None` only for `COUNT(*)`.
    pub argument: Option<&'a Expr<'a>>,
}

pub struct QueryPlan<'a> {
    pub selects: &'a [SelectPlan<'a>],
    /// The alias or column name of each output column.
    pub names: &'a [Option<Name<'a>>],
    pub sort: &'a [SortKey],
    pub limit: Option<&'a Expr<'a>>,
    pub offset: Option<&'a Expr<'a>>,
}

#[derive(Clone, Copy)]
pub struct SortKey {
    pub column: usize,
    pub descending: bool,
}

pub struct SelectPlan<'a> {
    pub union_all: bool,
    pub sources: &'a [SourcePlan<'a>],
    /// The number of columns in the joined row.
    pub width: usize,
    /// The condition of a select without sources.
    pub constant_filters: &'a [&'a Expr<'a>],
    pub grouping: Option<Grouping<'a>>,
    /// The output columns, then the sort keys that are not among them.
    pub items: &'a [&'a Expr<'a>],
    pub distinct: bool,
}

pub struct Grouping<'a> {
    pub keys: &'a [&'a Expr<'a>],
    pub aggregates: &'a [Aggregate<'a>],
    pub having: Option<&'a Expr<'a>>,
}

pub struct SourcePlan<'a> {
    pub name: Name<'a>,
    pub input: Input<'a>,
    /// The position of the source's first column in the joined row.
    pub offset: usize,
    pub used: Used<'a>,
    pub left_join: bool,
    pub access: Access<'a>,
    /// The conjuncts of a `LEFT JOIN`.
    pub on: &'a [&'a Expr<'a>],
    /// The shared conjuncts tested once this source is joined.
    pub filters: &'a [&'a Expr<'a>],
}

#[derive(Clone, Copy)]
pub enum Input<'a> {
    Table(&'a Table),
    Derived(&'a QueryPlan<'a>),
}

pub enum Access<'a> {
    RowidEqual(&'a Expr<'a>),
    RowidRange(RangePlan<'a>),
    Index {
        /// The position in the table's indexes.
        index: usize,
        equal: &'a [&'a Expr<'a>],
        range: RangePlan<'a>,
    },
    /// Pairs of a column of the source and the expression it equals.
    Hash(&'a [(usize, &'a Expr<'a>)]),
    Scan,
}

#[derive(Clone, Copy, Default)]
pub struct RangePlan<'a> {
    pub lower: Option<BoundPlan<'a>>,
    pub upper: Option<BoundPlan<'a>>,
}

impl RangePlan<'_> {
    pub fn is_empty(&self) -> bool {
        self.lower.is_none() && self.upper.is_none()
    }
}

#[derive(Clone, Copy)]
pub struct BoundPlan<'a> {
    pub expr: &'a Expr<'a>,
    pub inclusive: bool,
}

// Names.

#[derive(Clone, Copy)]
enum Columns<'a> {
    Table(&'a Table),
    Named(&'a [Name<'a>]),
}

impl<'a> Columns<'a> {
    fn len(self) -> usize {
        match self {
            Columns::Table(table) => table.columns().len(),
            Columns::Named(names) => names.len(),
        }
    }

    #[inline]
    fn name(self, position: usize) -> Name<'a> {
        match self {
            Columns::Table(table) => table.columns()[position].name,
            Columns::Named(names) => names[position],
        }
    }
}

/// The columns that names can refer to.
#[derive(Clone, Copy)]
struct ScopeSource<'a> {
    name: Name<'a>,
    columns: Columns<'a>,
    offset: usize,
    /// Set for each column that an expression reads.
    used: &'a [Cell<bool>],
}

impl<'a> ScopeSource<'a> {
    fn new(arena: &'a Bump, name: Name<'a>, columns: Columns<'a>, offset: usize) -> Self {
        let used = arena.alloc_slice_fill_with(columns.len(), |_| Cell::new(false));
        ScopeSource {
            name,
            columns,
            offset,
            used,
        }
    }
}

fn resolve(sources: &[ScopeSource], source: Option<Name>, name: Name) -> Result<usize> {
    let mut found = None;
    for candidate in sources {
        if source.is_some_and(|wanted| wanted != candidate.name) {
            continue;
        }
        for position in 0..candidate.columns.len() {
            if candidate.columns.name(position) == name {
                if found.is_some() {
                    return Err(Error::AmbiguousColumn);
                }
                found = Some((candidate, position));
            }
        }
    }
    let (candidate, position) = found.ok_or(Error::NoSuchColumn)?;
    candidate.used[position].set(true);
    Ok(candidate.offset + position)
}

struct Binder<'a, 's> {
    arena: &'a Bump,
    /// `None` where subqueries are not allowed.
    schema: Option<&'a Schema>,
    sources: &'s [ScopeSource<'a>],
    /// Where aggregates go, or `None` where they are not allowed.
    aggregates: Option<BumpVec<'a, Aggregate<'a>>>,
}

impl<'a, 's> Binder<'a, 's> {
    fn new(arena: &'a Bump, schema: &'a Schema, sources: &'s [ScopeSource<'a>]) -> Self {
        Binder {
            arena,
            schema: Some(schema),
            sources,
            aggregates: None,
        }
    }

    fn aggregate_count(&self) -> usize {
        self.aggregates.as_ref().map_or(0, |a| a.len())
    }

    /// Resolves an expression that will not change again.
    fn bind(&mut self, expr: &'a mut Expr<'a>) -> Result<&'a Expr<'a>> {
        self.resolve(expr)?;
        Ok(expr)
    }

    fn all(&mut self, exprs: &mut [Boxed<'a>]) -> Result<()> {
        exprs.iter_mut().try_for_each(|expr| self.resolve(expr))
    }

    fn resolve(&mut self, expr: &mut Expr<'a>) -> Result<()> {
        match expr {
            Expr::Literal(_) | Expr::Column(_) | Expr::Aggregate(_) => Ok(()),
            Expr::UnresolvedColumn { source, name } => {
                *expr = Expr::Column(resolve(self.sources, *source, name)? as u32);
                Ok(())
            }
            Expr::Negate(a) | Expr::Not(a) | Expr::IsNull(a) | Expr::Cast(a, _) => self.resolve(a),
            Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::Arithmetic(_, a, b)
            | Expr::Concat(a, b)
            | Expr::Compare(_, a, b)
            | Expr::Like(a, b) => {
                self.resolve(a)?;
                self.resolve(b)
            }
            Expr::Between(parts) => self.all(&mut parts[..]),
            Expr::InList(a, list) => {
                self.resolve(a)?;
                self.all(list)
            }
            Expr::InQuery(a, query) => {
                self.resolve(a)?;
                self.subquery(query)
            }
            Expr::Subquery(query) => self.subquery(query),
            Expr::Case(case) => {
                if let Some(operand) = &mut case.operand {
                    self.resolve(operand)?;
                }
                for (when, then) in case.arms.iter_mut() {
                    self.resolve(when)?;
                    self.resolve(then)?;
                }
                match &mut case.otherwise {
                    Some(otherwise) => self.resolve(otherwise),
                    None => Ok(()),
                }
            }
            Expr::Call(_, arguments) => self.all(arguments),
            Expr::UnresolvedCall { name, arguments } => {
                let name = *name;
                let arguments = std::mem::take(arguments);
                *expr = match AggregateFunction::find(name) {
                    Some(function) => match arguments {
                        [argument] => self.aggregate(function, Some(&mut **argument))?,
                        _ => return Err(Error::NoSuchFunction),
                    },
                    None => {
                        let function = Function::find(name, arguments.len())?;
                        self.all(arguments)?;
                        Expr::Call(function, arguments)
                    }
                };
                Ok(())
            }
            Expr::UnresolvedAggregate(function, argument) => {
                *expr = self.aggregate(*function, argument.take())?;
                Ok(())
            }
        }
    }

    fn subquery(&mut self, subquery: &Subquery<'a>) -> Result<()> {
        let schema = self.schema.ok_or(Error::Syntax)?;
        let query = subquery.query.take().expect("a subquery is resolved once");
        let plan = plan_query(self.arena, schema, query)?;
        if subquery.usage != SubqueryUse::Exists && plan.names.len() != 1 {
            return Err(Error::Columns);
        }
        subquery.plan.set(Some(plan));
        Ok(())
    }

    fn aggregate(
        &mut self,
        function: AggregateFunction,
        argument: Option<&'a mut Expr<'a>>,
    ) -> Result<Expr<'a>> {
        // Without the list, an aggregate in the argument is refused.
        let mut aggregates = self.aggregates.take().ok_or(Error::Aggregate)?;
        let argument = match argument {
            Some(argument) => Some(self.bind(argument)?),
            None => None,
        };
        aggregates.push(Aggregate { function, argument });
        let position = aggregates.len() - 1;
        self.aggregates = Some(aggregates);
        Ok(Expr::Aggregate(position as u32))
    }
}

/// Resolves the `CHECK` of a column. Also returns the columns that it reads.
pub fn bind_check<'a>(
    arena: &'a Bump,
    table: Name<'a>,
    names: &'a [Name<'a>],
    check: &'a mut Expr<'a>,
) -> Result<(&'a Expr<'a>, &'a [usize])> {
    let source = ScopeSource::new(arena, table, Columns::Named(names), 0);
    let mut binder = Binder {
        arena,
        schema: None,
        sources: &[source],
        aggregates: None,
    };
    let expr = binder.bind(check)?;
    let used = (0..names.len()).filter(|&column| source.used[column].get());
    Ok((expr, BumpVec::from_iter_in(used, arena).into_bump_slice()))
}

/// Resolves expressions that have no columns.
pub fn bind_constants<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    exprs: &mut [Boxed<'a>],
) -> Result<()> {
    Binder::new(arena, schema, &[]).all(exprs)
}

/// Resolves the new values of an `UPDATE`. Returns the columns that they read.
pub fn bind_assignments<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    table: &'a Table,
    exprs: &mut [(Name<'a>, Boxed<'a>)],
) -> Result<&'a [Cell<bool>]> {
    let source = ScopeSource::new(arena, table.name(), Columns::Table(table), 0);
    let sources = [source];
    let mut binder = Binder::new(arena, schema, &sources);
    for (name, expr) in exprs {
        table.column_position(name)?;
        binder.resolve(expr)?;
    }
    Ok(source.used)
}

// Queries.

pub fn plan_query<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    query: &'a mut Query<'a>,
) -> Result<&'a QueryPlan<'a>> {
    let is_union = query.selects.len() > 1;
    let mut selects = BumpVec::with_capacity_in(query.selects.len(), arena);
    let mut names: &[Option<Name>] = &[];
    let mut sort: &[SortKey] = &[];
    for (position, select) in query.selects.iter_mut().enumerate() {
        let inner_order = if is_union {
            &mut []
        } else {
            std::mem::take(&mut query.order_by)
        };
        let (plan, select_names, select_sort) = plan_select(arena, schema, select, inner_order)?;
        selects.push(plan);
        if position == 0 {
            (names, sort) = (select_names, select_sort);
        } else if select_names.len() != names.len() {
            return Err(Error::Columns);
        }
    }
    if is_union {
        let mut keys = BumpVec::with_capacity_in(query.order_by.len(), arena);
        for term in query.order_by.iter() {
            let column = output_position(term.expr, names)?.ok_or(Error::NoSuchColumn)?;
            keys.push(SortKey {
                column,
                descending: term.descending,
            });
        }
        sort = keys.into_bump_slice();
    }
    let mut constants = Binder::new(arena, schema, &[]);
    let limit = query.limit.take().map(|e| constants.bind(e)).transpose()?;
    let offset = query.offset.take().map(|e| constants.bind(e)).transpose()?;
    Ok(arena.alloc(QueryPlan {
        selects: selects.into_bump_slice(),
        names,
        sort,
        limit,
        offset,
    }))
}

/// The output column that a `GROUP BY` or `ORDER BY` term names by its
/// position, if it is an integer.
fn literal_position(expr: &Expr, count: usize) -> Result<Option<usize>> {
    match expr {
        Expr::Literal(Value::Integer(n)) => match usize::try_from(*n) {
            Ok(n) if (1..=count).contains(&n) => Ok(Some(n - 1)),
            _ => Err(Error::NoSuchColumn),
        },
        _ => Ok(None),
    }
}

/// The output column that a term names by position or by name.
fn output_position(expr: &Expr, names: &[Option<Name>]) -> Result<Option<usize>> {
    if let Expr::UnresolvedColumn { source: None, name } = expr {
        return Ok(names.iter().position(|n| *n == Some(name)));
    }
    literal_position(expr, names.len())
}

type Planned<'a> = (SelectPlan<'a>, &'a [Option<Name<'a>>], &'a [SortKey]);

fn plan_select<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    select: &'a mut Select<'a>,
    order_by: &'a mut [OrderTerm<'a>],
) -> Result<Planned<'a>> {
    let (scope, inputs, width) = open_sources(arena, schema, select.sources)?;

    // Conjuncts.
    let mut shared = BumpVec::new_in(arena);
    if let Some(filter) = select.filter.take() {
        split(
            Binder::new(arena, schema, &scope).bind(filter)?,
            &mut shared,
        );
    }
    let mut own = BumpVec::with_capacity_in(scope.len(), arena);
    for (k, source) in select.sources.iter_mut().enumerate() {
        let mut left = None;
        if let Some(on) = source.on.take() {
            let on = Binder::new(arena, schema, &scope[..=k]).bind(on)?;
            if source.left {
                split(on, left.insert(BumpVec::new_in(arena)));
            } else {
                split(on, &mut shared);
            }
        }
        own.push(left);
    }

    // Outputs.
    let mut binder = Binder::new(arena, schema, &scope);
    binder.aggregates = Some(BumpVec::new_in(arena));
    let mut items = BumpVec::with_capacity_in(select.items.len() + order_by.len(), arena);
    let mut names = BumpVec::with_capacity_in(select.items.len(), arena);
    let mut aggregated = BumpVec::with_capacity_in(select.items.len(), arena);
    for item in select.items.iter_mut() {
        let aggregates_before = binder.aggregate_count();
        match std::mem::replace(item, Item::All) {
            Item::Expr { expr, alias } => {
                names.push(alias.or(match expr {
                    Expr::UnresolvedColumn { name, .. } => Some(*name),
                    _ => None,
                }));
                items.push(binder.bind(expr)?);
            }
            Item::All => {
                scope
                    .iter()
                    .for_each(|source| expand(arena, source, &mut items, &mut names));
            }
            Item::AllOf(name) => {
                let mut matching = scope.iter().filter(|s| s.name == name).peekable();
                if matching.peek().is_none() {
                    return Err(Error::NoSuchTable);
                }
                matching.for_each(|source| expand(arena, source, &mut items, &mut names));
            }
        }
        aggregated.resize(items.len(), binder.aggregate_count() > aggregates_before);
    }
    if items.is_empty() {
        return Err(Error::Columns);
    }

    let mut keys = BumpVec::with_capacity_in(select.group_by.len(), arena);
    let mut key_binder = Binder::new(arena, schema, &scope);
    for term in select.group_by.iter_mut() {
        let mut position = literal_position(term, names.len())?;
        if let Expr::UnresolvedColumn { source: None, name } = term {
            if matches!(resolve(&scope, None, name), Err(Error::NoSuchColumn)) {
                position = output_position(term, &names)?;
            }
        }
        keys.push(match position {
            Some(position) if aggregated[position] => return Err(Error::Aggregate),
            Some(position) => items[position],
            None => key_binder.bind(term)?,
        });
    }
    let having = select
        .having
        .take()
        .map(|having| binder.bind(having))
        .transpose()?;
    let mut sort = BumpVec::with_capacity_in(order_by.len(), arena);
    for OrderTerm { expr, descending } in order_by {
        let column = match output_position(expr, &names)? {
            Some(position) => position,
            None if select.distinct => return Err(Error::NoSuchColumn),
            None => {
                items.push(binder.bind(expr)?);
                items.len() - 1
            }
        };
        sort.push(SortKey {
            column,
            descending: *descending,
        });
    }

    let aggregates = binder
        .aggregates
        .map_or(&[][..], |list| list.into_bump_slice());
    let grouped = !keys.is_empty() || having.is_some() || !aggregates.is_empty();
    let grouping = grouped.then(|| Grouping {
        keys: keys.into_bump_slice(),
        aggregates,
        having,
    });
    let shared = shared.into_bump_slice();
    let plan = SelectPlan {
        union_all: select.union_all,
        sources: plan_sources(arena, &scope, &inputs, shared, &own),
        width,
        constant_filters: if scope.is_empty() { shared } else { &[] },
        grouping,
        items: items.into_bump_slice(),
        distinct: select.distinct,
    };
    Ok((plan, names.into_bump_slice(), sort.into_bump_slice()))
}

/// Splits an expression at its top-level `AND`s.
fn split<'a>(expr: &'a Expr<'a>, out: &mut BumpVec<'a, &'a Expr<'a>>) {
    if let Expr::And(left, right) = expr {
        split(left, out);
        split(right, out);
    } else {
        out.push(expr);
    }
}

/// Adds every column of a source to the outputs.
fn expand<'a>(
    arena: &'a Bump,
    source: &ScopeSource<'a>,
    items: &mut BumpVec<'a, &'a Expr<'a>>,
    names: &mut BumpVec<'a, Option<Name<'a>>>,
) {
    for (position, used) in source.used.iter().enumerate() {
        used.set(true);
        items.push(arena.alloc(Expr::Column((source.offset + position) as u32)));
        names.push(Some(source.columns.name(position)));
    }
}

type Opened<'a> = (BumpVec<'a, ScopeSource<'a>>, BumpVec<'a, Input<'a>>, usize);

/// Finds the tables and plans the derived tables of a `FROM`.
fn open_sources<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    sources: &mut [Source<'a>],
) -> Result<Opened<'a>> {
    let mut scope = BumpVec::with_capacity_in(sources.len(), arena);
    let mut inputs = BumpVec::with_capacity_in(sources.len(), arena);
    let mut offset = 0;
    for source in sources {
        let kind = std::mem::replace(&mut source.kind, SourceKind::Table(&[]));
        let (input, columns) = match kind {
            SourceKind::Table(name) => {
                let table = schema.table(name)?;
                (Input::Table(table), Columns::Table(table))
            }
            SourceKind::Derived(query) => {
                let plan = plan_query(arena, schema, query)?;
                let names = plan.names.iter().enumerate().map(|(k, name)| {
                    name.unwrap_or_else(|| {
                        arena.alloc_slice_copy(format!("column{}", k + 1).as_bytes())
                    })
                });
                let names = BumpVec::from_iter_in(names, arena).into_bump_slice();
                (Input::Derived(plan), Columns::Named(names))
            }
        };
        scope.push(ScopeSource::new(arena, source.name, columns, offset));
        inputs.push(input);
        offset += columns.len();
    }
    Ok((scope, inputs, offset))
}

/// Plans the `WHERE` of an `UPDATE` or `DELETE`.
pub fn plan_table<'a>(
    arena: &'a Bump,
    schema: &'a Schema,
    table: &'a Table,
    filter: Option<&'a mut Expr<'a>>,
) -> Result<&'a SourcePlan<'a>> {
    let scope = [ScopeSource::new(
        arena,
        table.name(),
        Columns::Table(table),
        0,
    )];
    let mut shared = BumpVec::new_in(arena);
    if let Some(filter) = filter {
        split(
            Binder::new(arena, schema, &scope).bind(filter)?,
            &mut shared,
        );
    }
    let shared = shared.into_bump_slice();
    Ok(&plan_sources(arena, &scope, &[Input::Table(table)], shared, &[None])[0])
}

// Access paths.

/// The last source an expression refers to.
fn last_source(expr: &Expr, scope: &[ScopeSource]) -> Option<usize> {
    match expr {
        Expr::Literal(_) => None,
        Expr::Column(column) => Some(source_of(*column, scope)),
        _ => {
            let mut last = None;
            expr.walk(&mut |part| {
                if let Expr::Column(column) = part {
                    last = last.max(Some(source_of(*column, scope)));
                }
            });
            last
        }
    }
}

fn source_of(column: u32, scope: &[ScopeSource]) -> usize {
    scope
        .iter()
        .rposition(|source| source.offset <= column as usize)
        .unwrap_or(0)
}

fn plan_sources<'a>(
    arena: &'a Bump,
    scope: &[ScopeSource<'a>],
    inputs: &[Input<'a>],
    shared: &'a [&'a Expr<'a>],
    own: &[Option<BumpVec<'a, &'a Expr<'a>>>],
) -> &'a [SourcePlan<'a>] {
    let mut last = BumpVec::with_capacity_in(shared.len(), arena);
    last.extend(
        shared
            .iter()
            .map(|conjunct| last_source(conjunct, scope).unwrap_or(0)),
    );
    let mut plans = BumpVec::with_capacity_in(scope.len(), arena);
    for (k, ((source, input), own)) in scope.iter().zip(inputs).zip(own).enumerate() {
        let on: Option<&[&Expr]> = own.as_ref().map(|own| &*arena.alloc_slice_copy(own));
        let candidates = find_candidates(arena, on.unwrap_or(shared), k, scope);
        let filters = if scope.len() == 1 {
            shared
        } else {
            let filters = shared.iter().zip(&last).filter(|(_, last)| **last == k);
            BumpVec::from_iter_in(filters.map(|(conjunct, _)| *conjunct), arena).into_bump_slice()
        };
        plans.push(SourcePlan {
            name: source.name,
            access: choose_access(arena, input, &candidates),
            input: *input,
            offset: source.offset,
            used: Used::new(source.used),
            left_join: on.is_some(),
            on: on.unwrap_or(&[]),
            filters,
        });
    }
    plans.into_bump_slice()
}

/// A conjunct `column op expr`, where `expr` uses only earlier sources.
#[derive(Clone, Copy)]
struct Candidate<'a> {
    /// The position in the source's columns.
    column: usize,
    op: Comparison,
    expr: &'a Expr<'a>,
    /// Whether `expr` refers to any source.
    joins: bool,
}

fn find_candidates<'a>(
    arena: &'a Bump,
    conjuncts: &[&'a Expr<'a>],
    k: usize,
    scope: &[ScopeSource],
) -> BumpVec<'a, Candidate<'a>> {
    let usable = |op, left: &Expr, right: &'a Expr<'a>| match left {
        Expr::Column(column) if source_of(*column, scope) == k => {
            let last = last_source(right, scope);
            last.is_none_or(|last| last < k).then(|| Candidate {
                column: *column as usize - scope[k].offset,
                op,
                expr: right,
                joins: last.is_some(),
            })
        }
        _ => None,
    };
    let either = |op, left: &'a Expr<'a>, right: &'a Expr<'a>| {
        usable(op, left, right).or_else(|| usable(flip(op), right, left))
    };
    let mut candidates = BumpVec::with_capacity_in(conjuncts.len(), arena);
    for conjunct in conjuncts {
        match conjunct {
            Expr::Compare(Comparison::NotEqual, ..) => {}
            Expr::Compare(op, left, right) => candidates.extend(either(*op, left, right)),
            Expr::Between([value, low, high]) => {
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

fn equality<'a>(candidates: &[Candidate<'a>], column: usize) -> Option<&'a Expr<'a>> {
    candidates
        .iter()
        .find(|c| c.column == column && c.op == Comparison::Equal)
        .map(|c| c.expr)
}

/// The first lower and the first upper bound of a column.
fn range<'a>(candidates: &[Candidate<'a>], column: usize) -> RangePlan<'a> {
    let bound = |inclusive_op, exclusive_op| {
        candidates
            .iter()
            .find(|c| c.column == column && (c.op == inclusive_op || c.op == exclusive_op))
            .map(|c| BoundPlan {
                expr: c.expr,
                inclusive: c.op == inclusive_op,
            })
    };
    RangePlan {
        lower: bound(Comparison::GreaterEqual, Comparison::Greater),
        upper: bound(Comparison::LessEqual, Comparison::Less),
    }
}

fn choose_access<'a>(
    arena: &'a Bump,
    input: &Input<'a>,
    candidates: &[Candidate<'a>],
) -> Access<'a> {
    if candidates.is_empty() {
        return Access::Scan;
    }
    if let Input::Table(table) = input {
        if let Some(access) = choose_tree_access(arena, table, candidates) {
            return access;
        }
    }
    let keys = candidates
        .iter()
        .filter(|c| c.op == Comparison::Equal && c.joins)
        .map(|c| (c.column, c.expr));
    let keys = BumpVec::from_iter_in(keys, arena).into_bump_slice();
    if keys.is_empty() {
        Access::Scan
    } else {
        Access::Hash(keys)
    }
}

fn choose_tree_access<'a>(
    arena: &'a Bump,
    table: &Table,
    candidates: &[Candidate<'a>],
) -> Option<Access<'a>> {
    if let Some(expr) = table
        .rowid_column
        .and_then(|column| equality(candidates, column))
    {
        return Some(Access::RowidEqual(expr));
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
        if equal == 0 {
            continue;
        }
        let rank = (
            equal,
            index.unique,
            !next_range(&index.columns, equal).is_empty(),
        );
        if best.is_none_or(|(best_rank, _)| rank > best_rank) {
            best = Some((rank, position));
        }
    }
    if let Some(((equal, ..), position)) = best {
        let columns = &table.indexes[position].columns;
        let exprs = columns[..equal]
            .iter()
            .filter_map(|&column| equality(candidates, column));
        return Some(Access::Index {
            index: position,
            equal: BumpVec::from_iter_in(exprs, arena).into_bump_slice(),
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
            (!range.is_empty()).then_some(Access::Index {
                index: position,
                equal: &[],
                range,
            })
        })
}

// EXPLAIN.

/// Appends one line for each step of a plan.
pub fn explain(plan: &QueryPlan, lines: &mut Vec<Vec<u8>>) {
    for select in plan.selects {
        if select.sources.is_empty() {
            lines.push(b"row".to_vec());
        }
        for source in select.sources {
            if let Input::Derived(query) = source.input {
                explain(query, lines);
            }
            lines.push(explain_source(source));
        }
        if select.grouping.is_some() {
            lines.push(b"group".to_vec());
        }
        if select.distinct {
            lines.push(b"distinct".to_vec());
        }
    }
    if plan.selects.len() > 1 {
        lines.push(b"union".to_vec());
    }
    if !plan.sort.is_empty() {
        lines.push(b"sort".to_vec());
    }
    if plan.limit.is_some() {
        lines.push(b"limit".to_vec());
    }
}

fn explain_source(source: &SourcePlan) -> Vec<u8> {
    let name = source.name;
    let count = |n: usize| n.to_string().into_bytes();
    let mut line = match (&source.access, source.input) {
        (Access::RowidEqual(_), _) => [&b"rowid "[..], name, b" eq"].concat(),
        (Access::RowidRange(_), _) => [&b"rowid "[..], name, b" range"].concat(),
        (
            Access::Index {
                index,
                equal,
                range,
            },
            Input::Table(table),
        ) => [
            &b"index "[..],
            name,
            b" ",
            &table.indexes[*index].name,
            b" eq=",
            &count(equal.len()),
            if range.is_empty() {
                b" range=0"
            } else {
                b" range=1"
            },
        ]
        .concat(),
        (Access::Hash(keys), _) => [&b"hash "[..], name, b" keys=", &count(keys.len())].concat(),
        (Access::Scan | Access::Index { .. }, _) => [&b"scan "[..], name].concat(),
    };
    if source.left_join {
        line.extend_from_slice(b" left");
    }
    line
}
