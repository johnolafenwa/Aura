//! Runs query plans. Rows and tables live in the statement's arena.

use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;
use hashbrown::hash_table::Entry;
use hashbrown::HashTable;

use crate::ast::{AggregateFunction, Expr};
use crate::btree::{self, Place};
use crate::error::{Error, Result};
use crate::eval::Scope;
use crate::pager::Pager;
use crate::plan::{
    Access, Aggregate, BoundPlan, Grouping, Input, QueryPlan, RangePlan, SelectPlan, SourcePlan,
};
use crate::record::{self, RowReader, Used};
use crate::schema::Table;
use crate::value::{divide_rounded, hash_row, Arithmetic, Type, Value};

pub type Row<'a> = &'a [Value<'a>];
pub type Rows<'a> = BumpVec<'a, Row<'a>>;
pub type Slots<'a> = &'a [Cell<Value<'a>>];

/// The rows of a query. Each may have sort keys after its output columns.
pub fn run_query<'a>(
    arena: &'a Bump,
    pager: &'a Pager,
    plan: &'a QueryPlan<'a>,
) -> Result<Rows<'a>> {
    let constant = |expr: &'a Expr<'a>| match Scope::new(arena, pager, &[]).eval(expr)? {
        Value::Integer(n) => Ok(n),
        _ => Err(Error::Type),
    };
    let limit = plan.limit.map(constant).transpose()?;
    let offset = plan.offset.map(constant).transpose()?;
    let mut rows = BumpVec::new_in(arena);
    for (position, select) in plan.selects.iter().enumerate() {
        run_select(arena, pager, select, &mut rows)?;
        if position > 0 && !select.union_all {
            let mut seen = RowSet::new(arena);
            rows.retain(|row| seen.insert(row));
        }
    }
    match plan.sort {
        [] => {}
        [key] => rows.sort_by(|a, b| order_by(a, b, key.column, key.descending)),
        keys => rows.sort_by(|a, b| {
            keys.iter()
                .map(|key| order_by(a, b, key.column, key.descending))
                .find(|order| *order != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        }),
    }
    if let Some(offset) = offset.and_then(|n| usize::try_from(n).ok()) {
        rows.drain(..offset.min(rows.len()));
    }
    if let Some(limit) = limit.and_then(|n| usize::try_from(n).ok()) {
        rows.truncate(limit);
    }
    Ok(rows)
}

#[inline]
fn order_by(a: Row, b: Row, column: usize, descending: bool) -> Ordering {
    let order = a[column].cmp(&b[column]);
    if descending {
        order.reverse()
    } else {
        order
    }
}

/// A set of rows with a hash of each.
struct RowSet<'a> {
    rows: HashTable<(u64, Row<'a>), &'a Bump>,
}

impl<'a> RowSet<'a> {
    fn new(arena: &'a Bump) -> Self {
        RowSet {
            rows: HashTable::new_in(arena),
        }
    }

    /// Returns false for a row that is already there.
    fn insert(&mut self, row: Row<'a>) -> bool {
        let hash = hash_row(row);
        match self
            .rows
            .entry(hash, |(h, r)| *h == hash && **r == *row, |(h, _)| *h)
        {
            Entry::Occupied(_) => false,
            Entry::Vacant(entry) => {
                entry.insert((hash, row));
                true
            }
        }
    }
}

/// What a join does with each row.
trait Sink<'a> {
    fn accept(&mut self, scope: Scope<'a>) -> Result<()>;
}

/// Evaluates the output columns.
struct Project<'a, 'r> {
    items: &'a [&'a Expr<'a>],
    seen: Option<RowSet<'a>>,
    rows: &'r mut Rows<'a>,
}

impl<'a> Sink<'a> for Project<'a, '_> {
    fn accept(&mut self, scope: Scope<'a>) -> Result<()> {
        let row = scope
            .arena
            .alloc_slice_fill_copy(self.items.len(), Value::Null);
        for (slot, item) in row.iter_mut().zip(self.items) {
            *slot = scope.eval(item)?;
        }
        if self.seen.as_mut().is_none_or(|seen| seen.insert(row)) {
            self.rows.push(row);
        }
        Ok(())
    }
}

fn run_select<'a>(
    arena: &'a Bump,
    pager: &'a Pager,
    select: &'a SelectPlan<'a>,
    rows: &mut Rows<'a>,
) -> Result<()> {
    let seen = select.distinct.then(|| RowSet::new(arena));
    let mut project = Project {
        items: select.items,
        seen,
        rows,
    };
    let row = empty_slots(arena, select.width);
    let scope = Scope::new(arena, pager, row);
    let Some(grouping) = &select.grouping else {
        return run_join(scope, select, &mut project);
    };
    let mut groups = Groups::new(arena, grouping);
    run_join(scope, select, &mut groups)?;
    let empty_row = empty_slots(arena, select.width);
    for group in groups.list {
        let results = arena.alloc_slice_fill_copy(group.accumulators.len(), Value::Null);
        for (result, accumulator) in results.iter_mut().zip(group.accumulators.iter()) {
            *result = accumulator.finish()?;
        }
        let row = group.first_row.unwrap_or(empty_row);
        let scope = Scope {
            arena,
            pager,
            row,
            aggregates: results,
        };
        if let Some(having) = grouping.having {
            if scope.truth(having)? != Some(true) {
                continue;
            }
        }
        project.accept(scope)?;
    }
    Ok(())
}

// Joins.

fn run_join<'a, S: Sink<'a>>(
    scope: Scope<'a>,
    select: &'a SelectPlan<'a>,
    sink: &mut S,
) -> Result<()> {
    if select.sources.is_empty() {
        if scope.all_true(select.constant_filters)? {
            sink.accept(scope)?;
        }
        return Ok(());
    }
    let mut derived = BumpVec::with_capacity_in(select.sources.len(), scope.arena);
    for source in select.sources {
        derived.push(match source.input {
            Input::Derived(plan) => run_query(scope.arena, scope.pager, plan)?,
            Input::Table(_) => BumpVec::new_in(scope.arena),
        });
    }
    let hashes = scope
        .arena
        .alloc_slice_fill_with(select.sources.len(), |_| OnceCell::<Hash>::new());
    let join = Join {
        scope,
        sources: select.sources,
        derived: &derived,
        hashes,
    };
    join.join_from(0, sink)
}

struct Join<'a, 'd> {
    scope: Scope<'a>,
    sources: &'a [SourcePlan<'a>],
    /// The rows of each derived table; empty for the others.
    derived: &'d [Rows<'a>],
    /// The hash table of each hash join, built when it is first needed.
    hashes: &'a [OnceCell<Hash<'a>>],
}

impl<'a> Join<'a, '_> {
    /// Extends the row with the matches of source `level` and of those after.
    fn join_from<S: Sink<'a>>(&self, level: usize, sink: &mut S) -> Result<()> {
        let source = &self.sources[level];
        let is_last = level + 1 == self.sources.len();
        let slots = &self.scope.row[source.offset..source.offset + source.used.flags.len()];
        let mut matched = false;
        let proceed = |sink: &mut S| {
            if !self.scope.all_true(source.filters)? {
                Ok(())
            } else if is_last {
                sink.accept(self.scope)
            } else {
                self.join_from(level + 1, sink)
            }
        };
        // Runs for each row of the source once it is in its slots.
        let mut visit = || {
            if source.left_join {
                if !self.scope.all_true(source.on)? {
                    return Ok(());
                }
                matched = true;
            }
            proceed(sink)
        };
        match (&source.access, source.input) {
            (Access::Hash(keys), input) => {
                let hash = match self.hashes[level].get() {
                    Some(hash) => hash,
                    None => {
                        let hash = self.build_hash(level, source, keys)?;
                        self.hashes[level].get_or_init(|| hash)
                    }
                };
                let mut key = [Value::Null; 4];
                let mut long_key = BumpVec::new_in(self.scope.arena);
                let key = if keys.len() <= key.len() {
                    &mut key[..keys.len()]
                } else {
                    long_key.resize(keys.len(), Value::Null);
                    &mut long_key[..]
                };
                for (slot, (_, expr)) in key.iter_mut().zip(keys.iter()) {
                    *slot = self.scope.eval(expr)?;
                }
                let mut next = hash.find(key);
                while let Some(position) = next {
                    let entry = &hash.entries[position as usize];
                    match (input, entry.source) {
                        (Input::Table(table), HashedRow::Bytes(rowid, bytes)) => {
                            decode(table, source.used, rowid, bytes, slots)?;
                        }
                        (_, HashedRow::Values(row)) => fill(slots, row),
                        _ => unreachable!("a hash table has the rows of its source"),
                    }
                    visit()?;
                    next = (entry.next != END).then_some(entry.next);
                }
            }
            (_, Input::Derived(_)) => {
                for row in self.derived[level].iter() {
                    fill(slots, row);
                    visit()?;
                }
            }
            (_, Input::Table(table)) => {
                visit_table(self.scope, table, source, |_, rowid, bytes| {
                    decode(table, source.used, rowid, bytes, slots)?;
                    visit()
                })?;
            }
        }
        if source.left_join && !matched {
            slots.iter().for_each(|slot| slot.set(Value::Null));
            proceed(sink)?;
        }
        Ok(())
    }

    fn build_hash(
        &self,
        level: usize,
        source: &SourcePlan<'a>,
        keys: &'a [(usize, &'a Expr<'a>)],
    ) -> Result<Hash<'a>> {
        let arena = self.scope.arena;
        let mut hash = Hash {
            keys,
            table: HashTable::new_in(arena),
            entries: BumpVec::new_in(arena),
            key_values: BumpVec::new_in(arena),
        };
        // Conditions that need only this source and cannot fail can drop rows
        // here instead of at each match.
        let conditions = if source.left_join {
            source.on
        } else {
            source.filters
        };
        let own = source.offset..source.offset + source.used.flags.len();
        let is_simple = |condition: &&&Expr| match condition {
            Expr::Compare(_, a, b) => [a, b].iter().all(|side| match side {
                Expr::Literal(_) | Expr::Column(_) => true,
                _ => false,
            }),
            _ => false,
        };
        let is_own = |condition: &&&Expr| {
            let mut own_only = true;
            condition.walk(&mut |part| {
                if let Expr::Column(column) = part {
                    own_only &= own.contains(&(*column as usize));
                }
            });
            own_only
        };
        let early = conditions
            .iter()
            .take_while(is_simple)
            .filter(is_own)
            .copied();
        let early = BumpVec::from_iter_in(early, arena).into_bump_slice();

        // The build needs a row of its own: the join's row is in use.
        let row = empty_slots(arena, self.scope.row.len());
        let scope = Scope { row, ..self.scope };
        let slots = &row[own.clone()];
        let mut add = |entry: HashedRow<'a>| -> Result<()> {
            if scope.all_true(early)? {
                hash.add(slots, entry);
            }
            Ok(())
        };
        match source.input {
            Input::Table(table) => {
                let mut place = btree::first(scope.pager, table.root);
                while let Some((page, index)) = place.settle(scope.pager) {
                    let (rowid, bytes) = (page.rowid(index), page.row(index));
                    decode(table, source.used, rowid, bytes, slots)?;
                    add(HashedRow::Bytes(rowid, bytes))?;
                    place.advance();
                }
            }
            Input::Derived(_) => {
                for &row in self.derived[level].iter() {
                    fill(slots, row);
                    add(HashedRow::Values(row))?;
                }
            }
        }
        Ok(hash)
    }
}

/// Puts the columns of a source into the joined row.
#[inline]
fn fill<'a>(slots: Slots<'a>, row: Row<'a>) {
    for (slot, value) in slots.iter().zip(row) {
        slot.set(*value);
    }
}

/// Decodes the used columns of a row.
#[inline]
pub fn decode<'a>(
    table: &Table,
    used: Used,
    rowid: i64,
    bytes: &'a [u8],
    slots: Slots<'a>,
) -> Result<()> {
    let mut reader = RowReader::new(bytes);
    let columns = used.flags[..used.end]
        .iter()
        .zip(table.columns())
        .zip(slots);
    for ((used, column), slot) in columns {
        if used.get() {
            slot.set(reader.value(column.ty)?);
        } else {
            reader.skip()?;
        }
    }
    if let Some(column) = table.rowid_column {
        slots[column].set(Value::Integer(rowid));
    }
    Ok(())
}

/// Marks some columns of a table as used and makes slots for its rows.
pub fn slots_for<'a>(
    arena: &'a Bump,
    table: &Table,
    columns: impl Iterator<Item = usize>,
) -> (Used<'a>, Slots<'a>) {
    let flags = arena.alloc_slice_fill_with(table.columns().len(), |_| Cell::new(false));
    columns.for_each(|column| flags[column].set(true));
    (Used::new(flags), empty_slots(arena, table.columns().len()))
}

pub fn empty_slots(arena: &Bump, width: usize) -> Slots<'_> {
    arena.alloc_slice_fill_with(width, |_| Cell::new(Value::Null))
}

const END: u32 = u32::MAX;

/// The rows of the right side of a hash join. Rows with the same key are a
/// chain in scan order.
struct Hash<'a> {
    keys: &'a [(usize, &'a Expr<'a>)],
    table: HashTable<Chain, &'a Bump>,
    entries: BumpVec<'a, HashEntry<'a>>,
    /// The key of the first row of each chain.
    key_values: BumpVec<'a, Value<'a>>,
}

struct Chain {
    hash: u64,
    /// Where the key is in `key_values`.
    key: u32,
    first: u32,
    last: u32,
}

struct HashEntry<'a> {
    source: HashedRow<'a>,
    next: u32,
}

#[derive(Clone, Copy)]
enum HashedRow<'a> {
    Bytes(i64, &'a [u8]),
    Values(Row<'a>),
}

impl<'a> Hash<'a> {
    fn add(&mut self, slots: Slots<'a>, source: HashedRow<'a>) {
        let start = self.key_values.len();
        self.key_values
            .extend(self.keys.iter().map(|(column, _)| slots[*column].get()));
        let (known, key) = self.key_values.split_at(start);
        // A NULL key matches nothing.
        if key.iter().any(Value::is_null) {
            self.key_values.truncate(start);
            return;
        }
        let position = self.entries.len() as u32;
        self.entries.push(HashEntry { source, next: END });
        let hash = hash_row(key);
        let is_same = |chain: &Chain| {
            let other = chain.key as usize;
            chain.hash == hash && known[other..other + key.len()] == *key
        };
        match self.table.entry(hash, is_same, |chain| chain.hash) {
            Entry::Occupied(mut entry) => {
                let chain = entry.get_mut();
                self.entries[chain.last as usize].next = position;
                chain.last = position;
                self.key_values.truncate(start);
            }
            Entry::Vacant(entry) => {
                let (first, last) = (position, position);
                entry.insert(Chain {
                    hash,
                    key: start as u32,
                    first,
                    last,
                });
            }
        }
    }

    /// The first row with a key.
    fn find(&self, key: &[Value]) -> Option<u32> {
        if key.iter().any(Value::is_null) {
            return None;
        }
        let hash = hash_row(key);
        let is_same = |chain: &Chain| {
            let other = chain.key as usize;
            chain.hash == hash && self.key_values[other..other + key.len()] == *key
        };
        self.table.find(hash, is_same).map(|chain| chain.first)
    }
}

// Table access.

/// Calls `visit` with the place, the rowid and the bytes of each row that a
/// table's access path finds.
#[inline]
pub fn visit_table<'a>(
    scope: Scope<'a>,
    table: &'a Table,
    source: &SourcePlan<'a>,
    mut visit: impl FnMut(Place, i64, &'a [u8]) -> Result<()>,
) -> Result<()> {
    let pager = scope.pager;
    match &source.access {
        Access::Scan | Access::Hash(_) => {
            let mut place = btree::first(pager, table.root);
            while let Some((page, index)) = place.settle(pager) {
                visit(place, page.rowid(index), page.row(index))?;
                place.advance();
            }
            Ok(())
        }
        Access::RowidEqual(expr) => {
            if let Some(Value::Integer(rowid)) = exact(scope.eval(expr)?, Type::Integer) {
                if let Some(place) = btree::find_row(pager, table.root, rowid) {
                    visit(
                        place,
                        rowid,
                        pager.page(place.page).row(place.index as usize),
                    )?;
                }
            }
            Ok(())
        }
        Access::RowidRange(range) => {
            let Some(range) = Range::evaluate(range, Type::Integer, scope)? else {
                return Ok(());
            };
            let mut place = match range.lower {
                Some((Value::Integer(first), _)) => btree::seek_row(pager, table.root, first),
                _ => btree::first(pager, table.root),
            };
            while let Some((page, index)) = place.settle(pager) {
                let rowid = page.rowid(index);
                if range.is_past(rowid) {
                    break;
                }
                if !range.is_before(rowid) {
                    visit(place, rowid, page.row(index))?;
                }
                place.advance();
            }
            Ok(())
        }
        Access::Index {
            index,
            equal,
            range,
        } => {
            let index = &table.indexes[*index];
            let columns = table.columns();
            let mut prefix = Vec::with_capacity(64);
            for (expr, &column) in equal.iter().zip(&index.columns) {
                match exact(scope.eval(expr)?, columns[column].ty) {
                    Some(value) => record::encode_key_part(&mut prefix, &value),
                    None => return Ok(()),
                }
            }
            let bounds = match index.columns.get(equal.len()) {
                Some(&column) if !range.is_empty() => {
                    match Range::evaluate(range, columns[column].ty, scope)? {
                        Some(range) => KeyRange::new(prefix, &range),
                        None => return Ok(()),
                    }
                }
                _ => KeyRange::new(prefix, &Range::default()),
            };
            let mut place = btree::seek_key(pager, index.root, &bounds.start);
            // Rows of neighbouring entries are often neighbours too.
            let mut hint = Place {
                page: table.root,
                index: 0,
            };
            while let Some((page, at)) = place.settle(pager) {
                let key = page.key(at);
                if bounds.is_past(key) {
                    break;
                }
                place.advance();
                if bounds.is_excluded(key) {
                    continue;
                }
                let rowid = record::key_rowid(key)?;
                let found =
                    btree::find_row_near(pager, table.root, rowid, hint).ok_or(Error::Corrupt)?;
                visit(
                    found,
                    rowid,
                    pager.page(found.page).row(found.index as usize),
                )?;
                hint = Place {
                    index: found.index + 1,
                    ..found
                };
            }
            Ok(())
        }
    }
}

/// A looked up value in the column's type, or `None` when no stored value can
/// equal it.
#[inline]
fn exact(value: Value, ty: Type) -> Option<Value> {
    if value.is_null() {
        None
    } else {
        value.store_as(ty).ok()
    }
}

/// Bounds in a column's type, each with whether it is inclusive.
#[derive(Default)]
struct Range<'a> {
    lower: Option<(Value<'a>, bool)>,
    upper: Option<(Value<'a>, bool)>,
}

impl<'a> Range<'a> {
    /// Returns `None` when the range is empty.
    fn evaluate(plan: &RangePlan<'a>, ty: Type, scope: Scope<'a>) -> Result<Option<Range<'a>>> {
        let mut range = Range::default();
        for (bound, slot, is_lower) in [
            (plan.lower, &mut range.lower, true),
            (plan.upper, &mut range.upper, false),
        ] {
            let Some(BoundPlan { expr, inclusive }) = bound else {
                continue;
            };
            *slot = match (scope.eval(expr)?, ty) {
                (Value::Null, _) => return Ok(None),
                (value @ Value::Text(_), Type::Text)
                | (value @ Value::Integer(_), Type::Integer)
                | (value @ Value::Decimal(_), Type::Decimal) => Some((value, inclusive)),
                (Value::Text(_), _) | (_, Type::Text) => None,
                (Value::Decimal(n), Type::Integer) => {
                    if n % 100 == 0 {
                        Some((Value::Integer(n / 100), inclusive))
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
                    Some(hundredths) => Some((Value::Decimal(hundredths), inclusive)),
                    // Beyond every decimal: all rows are on one side of it.
                    None if is_lower == (n > 0) => return Ok(None),
                    None => None,
                },
            };
        }
        Ok(Some(range))
    }

    fn is_before(&self, rowid: i64) -> bool {
        matches!(self.lower, Some((Value::Integer(bound), inclusive))
            if rowid < bound || (!inclusive && rowid == bound))
    }

    fn is_past(&self, rowid: i64) -> bool {
        matches!(self.upper, Some((Value::Integer(bound), inclusive))
            if rowid > bound || (!inclusive && rowid == bound))
    }
}

/// The part of an index to read, as encoded keys.
struct KeyRange {
    start: Vec<u8>,
    /// Whether the keys that start with `start` are skipped.
    start_excluded: bool,
    /// The last keys are those that start with this.
    last: Vec<u8>,
    /// Whether the keys that start with `last` belong to the range.
    last_included: bool,
}

impl KeyRange {
    /// The keys with a prefix whose next column is in a range.
    fn new(prefix: Vec<u8>, range: &Range) -> KeyRange {
        let mut last = prefix.clone();
        let mut last_included = true;
        if let Some((value, inclusive)) = &range.upper {
            record::encode_key_part(&mut last, value);
            last_included = *inclusive;
        }
        let mut start = prefix;
        let mut start_excluded = false;
        if let Some((value, inclusive)) = &range.lower {
            record::encode_key_part(&mut start, value);
            start_excluded = !inclusive;
        } else if range.upper.is_some() {
            // Rows with NULL in the column come first and never match.
            start.push(1);
        }
        KeyRange {
            start,
            start_excluded,
            last,
            last_included,
        }
    }

    #[inline]
    fn is_excluded(&self, key: &[u8]) -> bool {
        self.start_excluded && key.starts_with(&self.start)
    }

    #[inline]
    fn is_past(&self, key: &[u8]) -> bool {
        let head = &key[..key.len().min(self.last.len())];
        match crate::page::compare_keys(head, &self.last) {
            Ordering::Less => false,
            Ordering::Equal => !self.last_included,
            Ordering::Greater => true,
        }
    }
}

// Groups.

struct Groups<'a> {
    grouping: &'a Grouping<'a>,
    /// The hash and position of each group.
    positions: HashTable<(u64, u32), &'a Bump>,
    /// In the order of their first rows.
    list: BumpVec<'a, Group<'a>>,
    /// The key of the row at hand.
    key: Slots<'a>,
}

struct Group<'a> {
    key: &'a [Value<'a>],
    /// `None` for the group of a select that had no rows.
    first_row: Option<Slots<'a>>,
    accumulators: &'a mut [Accumulator<'a>],
}

impl<'a> Group<'a> {
    fn new(arena: &'a Bump, key: &'a [Value<'a>], aggregates: &[Aggregate]) -> Self {
        let accumulators = aggregates
            .iter()
            .map(|a| Accumulator::new(arena, a.function));
        let accumulators = arena.alloc_slice_fill_iter(accumulators);
        Group {
            key,
            first_row: None,
            accumulators,
        }
    }
}

impl<'a> Groups<'a> {
    fn new(arena: &'a Bump, grouping: &'a Grouping<'a>) -> Self {
        let mut list = BumpVec::new_in(arena);
        if grouping.keys.is_empty() {
            list.push(Group::new(arena, &[], grouping.aggregates));
        }
        let key = empty_slots(arena, grouping.keys.len());
        Groups {
            grouping,
            positions: HashTable::new_in(arena),
            list,
            key,
        }
    }

    /// The position of the group that the row at hand belongs to.
    fn find(&mut self, scope: &Scope<'a>) -> Result<usize> {
        let mut hash = 0;
        for (slot, expr) in self.key.iter().zip(self.grouping.keys) {
            let value = scope.eval(expr)?;
            hash = value.hash() ^ u64::rotate_left(hash, 23);
            slot.set(value);
        }
        let list = &mut self.list;
        let key = self.key;
        let is_same = |(other_hash, position): &(u64, u32)| {
            let other = list[*position as usize].key;
            *other_hash == hash && other.iter().zip(key).all(|(a, b)| *a == b.get())
        };
        Ok(
            match self.positions.entry(hash, is_same, |(hash, _)| *hash) {
                Entry::Occupied(entry) => entry.get().1 as usize,
                Entry::Vacant(entry) => {
                    let position = list.len();
                    entry.insert((hash, position as u32));
                    let key = scope.arena.alloc_slice_fill_iter(key.iter().map(Cell::get));
                    list.push(Group::new(scope.arena, key, self.grouping.aggregates));
                    position
                }
            },
        )
    }
}

impl<'a> Sink<'a> for Groups<'a> {
    fn accept(&mut self, scope: Scope<'a>) -> Result<()> {
        let position = if self.key.is_empty() {
            0
        } else {
            self.find(&scope)?
        };
        let group = &mut self.list[position];
        if group.first_row.is_none() {
            let copy = scope.row.iter().map(|slot| Cell::new(slot.get()));
            group.first_row = Some(scope.arena.alloc_slice_fill_iter(copy));
        }
        for (accumulator, aggregate) in group.accumulators.iter_mut().zip(self.grouping.aggregates)
        {
            match aggregate.argument {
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

enum Accumulator<'a> {
    Count(i64),
    CountDistinct(HashTable<Value<'a>, &'a Bump>),
    /// `NULL` until the first value.
    Sum(Value<'a>),
    Average {
        sum: Value<'a>,
        count: i64,
    },
    /// Keeps the value that compares as given with the ones after it.
    Extreme {
        best: Value<'a>,
        wanted: Ordering,
    },
}

impl<'a> Accumulator<'a> {
    fn new(arena: &'a Bump, function: AggregateFunction) -> Self {
        match function {
            AggregateFunction::CountRows | AggregateFunction::Count => Accumulator::Count(0),
            AggregateFunction::CountDistinct => {
                Accumulator::CountDistinct(HashTable::new_in(arena))
            }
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

    #[inline]
    fn add(&mut self, value: Value<'a>) -> Result<()> {
        match self {
            Accumulator::Count(count) => *count += 1,
            Accumulator::CountDistinct(values) => {
                let entry = values.entry(value.hash(), |v| *v == value, |v| v.hash());
                if let Entry::Vacant(entry) = entry {
                    entry.insert(value);
                }
            }
            Accumulator::Sum(sum) => *sum = plus(*sum, value)?,
            Accumulator::Average { sum, count } => {
                *sum = plus(*sum, value)?;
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

    fn finish(&self) -> Result<Value<'a>> {
        Ok(match self {
            Accumulator::Count(count) => Value::Integer(*count),
            Accumulator::CountDistinct(values) => Value::Integer(values.len() as i64),
            Accumulator::Average { count: 0, .. } => Value::Null,
            Accumulator::Average { sum, count } => {
                Value::Decimal(divide_rounded(sum.hundredths()?, *count))
            }
            Accumulator::Sum(value) | Accumulator::Extreme { best: value, .. } => *value,
        })
    }
}

/// Adds a number to a sum that is `NULL` before its first value.
#[inline]
fn plus<'a>(sum: Value<'a>, value: Value<'a>) -> Result<Value<'a>> {
    match (sum, value) {
        (_, Value::Text(_)) => Err(Error::Type),
        (Value::Null, _) => Ok(value),
        _ => Value::arithmetic(Arithmetic::Add, sum, value),
    }
}
