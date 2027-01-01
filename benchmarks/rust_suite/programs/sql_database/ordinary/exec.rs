//! Runs query plans.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::btree;
use crate::error::{Error, Result};
use crate::eval::Scope;
use crate::page::Key;
use crate::pager::Pager;
use crate::plan::{
    Access, Aggregate, AggregateFunction, BoundPlan, Expr, Grouping, Input, QueryPlan, RangePlan,
    SelectPlan, SourcePlan,
};
use crate::record;
use crate::schema::Table;
use crate::value::{divide_rounded, Arithmetic, Row, Type, Value};

pub fn run_query(pager: &Pager, plan: &QueryPlan) -> Result<Vec<Row>> {
    let limit = plan
        .limit
        .as_ref()
        .map(|e| constant_integer(pager, e))
        .transpose()?;
    let offset = plan
        .offset
        .as_ref()
        .map(|e| constant_integer(pager, e))
        .transpose()?;
    let mut rows = Vec::new();
    for (position, select) in plan.selects.iter().enumerate() {
        run_select(pager, select, &mut rows)?;
        if position > 0 && !select.union_all {
            let mut seen = HashSet::with_capacity(rows.len());
            rows.retain(|row| seen.insert(row.clone()));
        }
    }
    if !plan.sort.is_empty() {
        rows.sort_by(|a, b| {
            plan.sort.iter().fold(Ordering::Equal, |order, key| {
                order.then_with(|| {
                    let order = a[key.column].cmp(&b[key.column]);
                    if key.descending {
                        order.reverse()
                    } else {
                        order
                    }
                })
            })
        });
    }
    if let Some(offset) = offset.and_then(|n| usize::try_from(n).ok()) {
        rows.drain(..offset.min(rows.len()));
    }
    if let Some(limit) = limit.and_then(|n| usize::try_from(n).ok()) {
        rows.truncate(limit);
    }
    // Drop the sort keys that are not output columns.
    for row in &mut rows {
        row.truncate(plan.names.len());
    }
    Ok(rows)
}

fn constant_integer(pager: &Pager, expr: &Expr) -> Result<i64> {
    match Scope::of_row(pager, &[]).eval(expr)? {
        Value::Integer(n) => Ok(n),
        _ => Err(Error::Type),
    }
}

fn run_select(pager: &Pager, select: &SelectPlan, out: &mut Vec<Row>) -> Result<()> {
    let mut seen = HashSet::new();
    let mut emit = |scope: Scope| -> Result<()> {
        let row = select
            .items
            .iter()
            .map(|e| scope.eval(e))
            .collect::<Result<Row>>()?;
        if !select.distinct || seen.insert(row.clone()) {
            out.push(row);
        }
        Ok(())
    };
    let join = Join::new(pager, select)?;
    let Some(grouping) = &select.grouping else {
        return join.run(&mut |row| emit(Scope::of_row(pager, row)));
    };
    let mut groups = Groups::new(grouping);
    join.run(&mut |row| groups.add(Scope::of_row(pager, row)))?;
    let empty_row = vec![Value::Null; select.width];
    for group in groups.list {
        let results = group
            .accumulators
            .into_iter()
            .map(Accumulator::finish)
            .collect::<Result<Vec<_>>>()?;
        let row = group.first_row.as_ref().unwrap_or(&empty_row);
        let scope = Scope {
            pager,
            row,
            aggregates: &results,
        };
        if let Some(having) = &grouping.having {
            if scope.truth(having)? != Some(true) {
                continue;
            }
        }
        emit(scope)?;
    }
    Ok(())
}

// Joins.

type Visit<'v> = &'v mut dyn FnMut(&mut [Value]) -> Result<()>;

struct Join<'a> {
    pager: &'a Pager,
    select: &'a SelectPlan,
    /// The rows of each derived table; empty for the others.
    derived: Vec<Vec<Row>>,
    /// The hash table of each hash join, built when it is first needed.
    hashes: Vec<OnceCell<HashTable>>,
}

struct HashTable {
    /// The rows of a table. A derived table keeps its own.
    rows: Vec<Row>,
    /// The positions of the rows with each key, in scan order.
    matches: HashMap<Vec<Value>, Vec<usize>>,
}

impl<'a> Join<'a> {
    fn new(pager: &'a Pager, select: &'a SelectPlan) -> Result<Self> {
        let derived = select
            .sources
            .iter()
            .map(|source| match &source.input {
                Input::Derived(plan) => run_query(pager, plan),
                Input::Table(_) => Ok(Vec::new()),
            })
            .collect::<Result<_>>()?;
        let hashes = select.sources.iter().map(|_| OnceCell::new()).collect();
        Ok(Join {
            pager,
            select,
            derived,
            hashes,
        })
    }

    /// Calls `emit` with each joined row.
    fn run(&self, emit: &mut dyn FnMut(&[Value]) -> Result<()>) -> Result<()> {
        let mut row = vec![Value::Null; self.select.width];
        if self.select.sources.is_empty() {
            if Scope::of_row(self.pager, &row).all_true(&self.select.constant_filters)? {
                emit(&row)?;
            }
            return Ok(());
        }
        self.join_from(0, &mut row, emit)
    }

    /// Extends the row with the matches of source `level` and of those after.
    fn join_from(
        &self,
        level: usize,
        row: &mut [Value],
        emit: &mut dyn FnMut(&[Value]) -> Result<()>,
    ) -> Result<()> {
        let Some(source) = self.select.sources.get(level) else {
            return emit(row);
        };
        let mut matched = false;
        self.visit_matches(level, source, row, &mut |row| {
            let scope = Scope::of_row(self.pager, row);
            if !scope.all_true(&source.on)? {
                return Ok(());
            }
            matched = true;
            if !scope.all_true(&source.filters)? {
                return Ok(());
            }
            self.join_from(level + 1, row, emit)
        })?;
        if source.left_join && !matched {
            row[source.offset..source.offset + source.width].fill(Value::Null);
            if Scope::of_row(self.pager, row).all_true(&source.filters)? {
                self.join_from(level + 1, row, emit)?;
            }
        }
        Ok(())
    }

    /// Puts each row that the access path finds into the joined row.
    fn visit_matches(
        &self,
        level: usize,
        source: &SourcePlan,
        row: &mut [Value],
        visit: Visit,
    ) -> Result<()> {
        let columns = source.offset..source.offset + source.width;
        if let Access::Hash(keys) = &source.access {
            let table = match self.hashes[level].get() {
                Some(table) => table,
                None => {
                    let table = self.build_hash(level, source, keys)?;
                    self.hashes[level].get_or_init(|| table)
                }
            };
            let scope = Scope::of_row(self.pager, row);
            let key = keys
                .iter()
                .map(|(_, expr)| scope.eval(expr))
                .collect::<Result<Vec<_>>>()?;
            let rows = match &source.input {
                Input::Table(_) => &table.rows,
                Input::Derived(_) => &self.derived[level],
            };
            for &position in table.matches.get(&key).into_iter().flatten() {
                row[columns.clone()].clone_from_slice(&rows[position]);
                visit(row)?;
            }
            return Ok(());
        }
        match &source.input {
            Input::Table(table) => {
                visit_table(self.pager, table, source, row, &mut |_, row| visit(row))
            }
            Input::Derived(_) => {
                for derived_row in &self.derived[level] {
                    row[columns.clone()].clone_from_slice(derived_row);
                    visit(row)?;
                }
                Ok(())
            }
        }
    }

    fn build_hash(
        &self,
        level: usize,
        source: &SourcePlan,
        keys: &[(usize, Expr)],
    ) -> Result<HashTable> {
        let mut table_rows = Vec::new();
        if let Input::Table(table) = &source.input {
            btree::for_each_row(self.pager, table.root, |rowid, bytes| {
                let mut row = vec![Value::Null; source.width];
                table.decode(rowid, bytes, &mut row)?;
                table_rows.push(row);
                Ok(())
            })?;
        }
        let rows = match &source.input {
            Input::Table(_) => &table_rows,
            Input::Derived(_) => &self.derived[level],
        };
        let mut matches: HashMap<Vec<Value>, Vec<usize>> = HashMap::new();
        for (position, row) in rows.iter().enumerate() {
            let key: Vec<Value> = keys
                .iter()
                .map(|(column, _)| row[*column].clone())
                .collect();
            // A NULL key matches nothing.
            if !key.iter().any(Value::is_null) {
                matches.entry(key).or_default().push(position);
            }
        }
        Ok(HashTable {
            rows: table_rows,
            matches,
        })
    }
}

// Table access.

/// Decodes each row that a table's access path finds into `row`, and calls
/// `visit` with its rowid.
pub fn visit_table(
    pager: &Pager,
    table: &Table,
    source: &SourcePlan,
    row: &mut [Value],
    visit: &mut dyn FnMut(i64, &mut [Value]) -> Result<()>,
) -> Result<()> {
    let columns = source.offset..source.offset + source.width;
    let mut found = |rowid, bytes: &[u8], row: &mut [Value]| {
        table.decode(rowid, bytes, &mut row[columns.clone()])?;
        visit(rowid, row)
    };
    match &source.access {
        Access::Scan | Access::Hash(_) => {
            btree::for_each_row(pager, table.root, |rowid, bytes| found(rowid, bytes, row))
        }
        Access::RowidEqual(expr) => {
            let value = Scope::of_row(pager, row).eval(expr)?;
            if let Some(Value::Integer(rowid)) = exact(value, Type::Integer) {
                if let Some(bytes) = btree::find_row(pager, table.root, rowid) {
                    found(rowid, bytes, row)?;
                }
            }
            Ok(())
        }
        Access::RowidRange(range) => {
            let Some(range) = Range::evaluate(range, Type::Integer, Scope::of_row(pager, row))?
            else {
                return Ok(());
            };
            let mut cursor = match range.lower {
                Some((Value::Integer(first), _)) => {
                    btree::seek(pager, table.root, Key::Rowid(first))
                }
                _ => btree::first(pager, table.root),
            };
            while let Some((rowid, bytes)) = cursor.next_row(pager) {
                let value = Value::Integer(rowid);
                if range.is_past(&value) {
                    break;
                }
                if !range.is_before(&value) {
                    found(rowid, bytes, row)?;
                }
            }
            Ok(())
        }
        Access::Index {
            index,
            equal,
            range,
        } => {
            let index = &table.indexes[*index];
            let scope = Scope::of_row(pager, row);
            let mut prefix = Vec::new();
            for (expr, &column) in equal.iter().zip(&index.columns) {
                match exact(scope.eval(expr)?, table.columns[column].ty) {
                    Some(value) => record::encode_key_part(&mut prefix, &value),
                    None => return Ok(()),
                }
            }
            let mut bounds = KeyRange::with_prefix(&prefix);
            if let Some(&column) = index.columns.get(equal.len()) {
                let Some(range) = Range::evaluate(range, table.columns[column].ty, scope)? else {
                    return Ok(());
                };
                bounds.narrow(&prefix, &range);
            }
            let mut cursor = btree::seek(pager, index.root, Key::Bytes(&bounds.start));
            while let Some(key) = cursor.next_key(pager) {
                if bounds.is_past(key) {
                    break;
                }
                if bounds.is_excluded(key) {
                    continue;
                }
                let rowid = record::key_rowid(key)?;
                let bytes = btree::find_row(pager, table.root, rowid).ok_or(Error::Corrupt)?;
                found(rowid, bytes, row)?;
            }
            Ok(())
        }
    }
}

/// A looked up value in the column's type, or `None` when no stored value can
/// equal it.
fn exact(value: Value, ty: Type) -> Option<Value> {
    if value.is_null() {
        None
    } else {
        value.store_as(ty).ok()
    }
}

/// Bounds in a column's type, each with whether it is inclusive.
#[derive(Default)]
struct Range {
    lower: Option<(Value, bool)>,
    upper: Option<(Value, bool)>,
}

impl Range {
    /// Returns `None` when the range is empty.
    fn evaluate(plan: &RangePlan, ty: Type, scope: Scope) -> Result<Option<Range>> {
        let mut range = Range::default();
        for (bound, slot, is_lower) in [
            (&plan.lower, &mut range.lower, true),
            (&plan.upper, &mut range.upper, false),
        ] {
            let Some(BoundPlan { expr, inclusive }) = bound else {
                continue;
            };
            *slot = match (scope.eval(expr)?, ty) {
                (Value::Null, _) => return Ok(None),
                (value @ Value::Text(_), Type::Text)
                | (value @ Value::Integer(_), Type::Integer)
                | (value @ Value::Decimal(_), Type::Decimal) => Some((value, *inclusive)),
                (Value::Text(_), _) | (_, Type::Text) => None,
                (Value::Decimal(n), Type::Integer) => {
                    if n % 100 == 0 {
                        Some((Value::Integer(n / 100), *inclusive))
                    } else {
                        // Between two integers, the inner one is the bound.
                        let below = n.div_euclid(100);
                        Some((
                            Value::Integer(if is_lower { below + 1 } else { below }),
                            true,
                        ))
                    }
                }
                (Value::Integer(n), Type::Decimal) => match n.checked_mul(100) {
                    Some(hundredths) => Some((Value::Decimal(hundredths), *inclusive)),
                    // Beyond every decimal: all rows are on one side of it.
                    None if is_lower == (n > 0) => return Ok(None),
                    None => None,
                },
            };
        }
        Ok(Some(range))
    }

    fn is_before(&self, value: &Value) -> bool {
        self.lower
            .as_ref()
            .is_some_and(|(bound, inclusive)| value < bound || (!inclusive && value == bound))
    }

    fn is_past(&self, value: &Value) -> bool {
        self.upper
            .as_ref()
            .is_some_and(|(bound, inclusive)| value > bound || (!inclusive && value == bound))
    }
}

/// The part of an index to read, as encoded keys.
struct KeyRange {
    start: Vec<u8>,
    /// Keys that start with this are skipped at the beginning.
    excluded: Option<Vec<u8>>,
    /// The last keys are those that start with this.
    last: Vec<u8>,
    /// Whether the keys that start with `last` belong to the range.
    last_included: bool,
}

impl KeyRange {
    fn with_prefix(prefix: &[u8]) -> KeyRange {
        KeyRange {
            start: prefix.to_vec(),
            excluded: None,
            last: prefix.to_vec(),
            last_included: true,
        }
    }

    /// Limits the column after the prefix.
    fn narrow(&mut self, prefix: &[u8], range: &Range) {
        let extend = |value: &Value| {
            let mut key = prefix.to_vec();
            record::encode_key_part(&mut key, value);
            key
        };
        if let Some((value, inclusive)) = &range.lower {
            self.start = extend(value);
            if !inclusive {
                self.excluded = Some(self.start.clone());
            }
        } else if range.upper.is_some() {
            // Rows with NULL in the column come first and never match.
            self.start.push(1);
        }
        if let Some((value, inclusive)) = &range.upper {
            self.last = extend(value);
            self.last_included = *inclusive;
        }
    }

    fn is_excluded(&self, key: &[u8]) -> bool {
        self.excluded
            .as_ref()
            .is_some_and(|excluded| key.starts_with(excluded))
    }

    fn is_past(&self, key: &[u8]) -> bool {
        if key.starts_with(&self.last) {
            !self.last_included
        } else {
            key > &self.last[..]
        }
    }
}

// Groups.

struct Groups<'a> {
    grouping: &'a Grouping,
    positions: HashMap<Vec<Value>, usize>,
    /// In the order of their first rows.
    list: Vec<Group>,
}

struct Group {
    /// `None` for the group of a select that had no rows.
    first_row: Option<Row>,
    accumulators: Vec<Accumulator>,
}

impl Group {
    fn new(aggregates: &[Aggregate]) -> Group {
        let accumulators = aggregates
            .iter()
            .map(|a| Accumulator::new(a.function))
            .collect();
        Group {
            first_row: None,
            accumulators,
        }
    }
}

impl<'a> Groups<'a> {
    fn new(grouping: &'a Grouping) -> Self {
        let mut groups = Groups {
            grouping,
            positions: HashMap::new(),
            list: Vec::new(),
        };
        if grouping.keys.is_empty() {
            groups.positions.insert(Vec::new(), 0);
            groups.list.push(Group::new(&grouping.aggregates));
        }
        groups
    }

    fn add(&mut self, scope: Scope) -> Result<()> {
        let key = self
            .grouping
            .keys
            .iter()
            .map(|e| scope.eval(e))
            .collect::<Result<Vec<_>>>()?;
        let position = *self.positions.entry(key).or_insert_with(|| {
            self.list.push(Group::new(&self.grouping.aggregates));
            self.list.len() - 1
        });
        let group = &mut self.list[position];
        if group.first_row.is_none() {
            group.first_row = Some(scope.row.to_vec());
        }
        for (accumulator, aggregate) in group.accumulators.iter_mut().zip(&self.grouping.aggregates)
        {
            match &aggregate.argument {
                None => accumulator.add(Value::Null)?,
                Some(argument) => {
                    let value = scope.eval(argument)?;
                    if !value.is_null() {
                        accumulator.add(value)?;
                    }
                }
            }
        }
        Ok(())
    }
}

enum Accumulator {
    Count(i64),
    CountDistinct(HashSet<Value>),
    /// `NULL` until the first value.
    Sum(Value),
    Average {
        sum: Value,
        count: i64,
    },
    /// Keeps the value that compares as given with the ones after it.
    Extreme {
        best: Value,
        wanted: Ordering,
    },
}

impl Accumulator {
    fn new(function: AggregateFunction) -> Accumulator {
        match function {
            AggregateFunction::CountRows | AggregateFunction::Count => Accumulator::Count(0),
            AggregateFunction::CountDistinct => Accumulator::CountDistinct(HashSet::new()),
            AggregateFunction::Sum => Accumulator::Sum(Value::Null),
            AggregateFunction::Average => Accumulator::Average {
                sum: Value::Null,
                count: 0,
            },
            AggregateFunction::Min => Accumulator::Extreme {
                best: Value::Null,
                wanted: Ordering::Less,
            },
            AggregateFunction::Max => Accumulator::Extreme {
                best: Value::Null,
                wanted: Ordering::Greater,
            },
        }
    }

    fn add(&mut self, value: Value) -> Result<()> {
        match self {
            Accumulator::Count(count) => *count += 1,
            Accumulator::CountDistinct(values) => {
                values.insert(value);
            }
            Accumulator::Sum(sum) => *sum = plus(sum, value)?,
            Accumulator::Average { sum, count } => {
                *sum = plus(sum, value)?;
                *count += 1;
            }
            Accumulator::Extreme { best, wanted } => {
                if best.is_null() || value.cmp(best) == *wanted {
                    *best = value;
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Value> {
        Ok(match self {
            Accumulator::Count(count) => Value::Integer(count),
            Accumulator::CountDistinct(values) => Value::Integer(values.len() as i64),
            Accumulator::Average { count: 0, .. } => Value::Null,
            Accumulator::Average { sum, count } => {
                Value::Decimal(divide_rounded(sum.hundredths()?, count))
            }
            Accumulator::Sum(value) | Accumulator::Extreme { best: value, .. } => value,
        })
    }
}

/// Adds a number to a sum that is `NULL` before its first value.
fn plus(sum: &Value, value: Value) -> Result<Value> {
    match (sum, &value) {
        (_, Value::Text(_)) => Err(Error::Type),
        (Value::Null, _) => Ok(value),
        _ => Value::arithmetic(Arithmetic::Add, sum, &value),
    }
}
