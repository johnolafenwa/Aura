//! Runs statements and transactions.

use std::path::Path as FilePath;

use bumpalo::collections::Vec as BumpVec;
use bumpalo::Bump;

use crate::ast::{Boxed, CreateIndex, InsertSource, Name, Query, Statement};
use crate::btree::{self, Path, Place};
use crate::error::{Error, Result};
use crate::eval::{own, Scope};
use crate::exec::{self, empty_slots, Row, Slots};
use crate::page;
use crate::pager::Pager;
use crate::parser;
use crate::plan;
use crate::record::{self, RowReader, Used};
use crate::schema::{self, Index, Schema, Table};
use crate::value::{print_integer, Value};

pub struct Database {
    pager: Pager,
    schema: Schema,
    in_transaction: bool,
    /// Whether the transaction created or dropped anything.
    schema_changed: bool,
    /// Holds everything a statement makes. It is reset after each one.
    arena: Bump,
    scratch: Scratch,
}

/// Memory that changes to rows use again and again.
struct Scratch {
    /// The new cell of the table.
    cell: Vec<u8>,
    path: Path,
    indexes: Vec<IndexChange>,
}

/// What happens to one index when a row changes.
struct IndexChange {
    /// The position in the table's indexes.
    index: usize,
    old: Vec<u8>,
    new: Vec<u8>,
    /// Where the new cell goes.
    path: Path,
    /// Where the last deleted entry was.
    hint: Place,
}

impl Scratch {
    fn change(&mut self, position: usize) -> &mut IndexChange {
        while self.indexes.len() <= position {
            self.indexes.push(IndexChange {
                index: 0,
                old: Vec::new(),
                new: Vec::new(),
                path: Path::new(),
                hint: Place { page: 0, index: 0 },
            });
        }
        &mut self.indexes[position]
    }
}

/// How many rows a statement returned or changed, and which of the two.
enum Outcome {
    Rows(u64),
    Changed(usize),
    Done,
}

/// Lengthens a borrow past a change of what it borrows from.
///
/// # Safety
///
/// Nothing that came from the result may be used after `value` changes, except
/// through a new borrow. For the pager this means that the rows and places of
/// pages are read before a change. Plans, subquery results and the values of
/// an `INSERT` don't borrow from pages.
unsafe fn unbound<'a, T>(value: &T) -> &'a T {
    unsafe { &*std::ptr::from_ref(value) }
}

impl Database {
    pub fn open(directory: &FilePath) -> Result<Database> {
        let pager = Pager::open(directory)?;
        let schema = Schema::load(&pager)?;
        Ok(Database {
            pager,
            schema,
            in_transaction: false,
            schema_changed: false,
            arena: Bump::with_capacity(1 << 16),
            scratch: Scratch {
                cell: Vec::new(),
                path: Path::new(),
                indexes: Vec::new(),
            },
        })
    }

    pub fn pager(&self) -> &Pager {
        &self.pager
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Runs a statement and appends what it prints to `out`. Returns the
    /// number of rows of a query.
    pub fn execute(&mut self, sql: &[u8], out: &mut Vec<u8>) -> Result<u64> {
        let mut arena = std::mem::take(&mut self.arena);
        let result = self.run(sql, &arena, out).and_then(|outcome| {
            if !self.in_transaction {
                self.commit()?;
            }
            Ok(outcome)
        });
        arena.reset();
        self.arena = arena;
        match result {
            Ok(Outcome::Rows(rows)) => Ok(rows),
            Ok(Outcome::Changed(count)) => {
                out.extend_from_slice(b"ok ");
                print_integer(count as i64, out);
                out.push(b'\n');
                Ok(0)
            }
            Ok(Outcome::Done) => {
                out.extend_from_slice(b"ok\n");
                Ok(0)
            }
            Err(error) => {
                let keeps_transaction = matches!(error, Error::Syntax | Error::Transaction);
                let result = if self.in_transaction && keeps_transaction {
                    Ok(())
                } else {
                    self.rollback()
                };
                let error = result.err().unwrap_or(error);
                out.extend_from_slice(format!("error: {error}\n").as_bytes());
                Err(error)
            }
        }
    }

    fn commit(&mut self) -> Result<()> {
        self.pager.commit()?;
        self.in_transaction = false;
        self.schema_changed = false;
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.pager.rollback();
        self.in_transaction = false;
        if std::mem::take(&mut self.schema_changed) {
            self.schema = Schema::load(&self.pager)?;
        }
        Ok(())
    }

    fn run(&mut self, sql: &[u8], arena: &Bump, out: &mut Vec<u8>) -> Result<Outcome> {
        match parser::parse(sql, arena)? {
            Statement::Query(query) => return self.query(arena, query, out),
            Statement::Insert {
                table,
                columns,
                source,
            } => {
                return self
                    .insert(arena, table, columns, source)
                    .map(Outcome::Changed);
            }
            Statement::Update {
                table,
                assignments,
                filter,
            } => {
                return self
                    .update(arena, table, assignments, filter)
                    .map(Outcome::Changed);
            }
            Statement::Delete { table, filter } => {
                return self.delete(arena, table, filter).map(Outcome::Changed);
            }
            Statement::Begin => {
                self.require_transaction(false)?;
                self.in_transaction = true;
            }
            Statement::Commit => {
                self.require_transaction(true)?;
                self.commit()?;
            }
            Statement::Rollback => {
                self.require_transaction(true)?;
                self.rollback()?;
            }
            Statement::Checkpoint => {
                self.require_transaction(false)?;
                self.pager.checkpoint()?;
            }
            Statement::Explain(query) => {
                let plan = plan::plan_query(arena, &self.schema, query)?;
                let mut lines = Vec::new();
                plan::explain(plan, &mut lines);
                for line in &lines {
                    out.extend_from_slice(line);
                    out.push(b'\n');
                }
                return Ok(Outcome::Rows(lines.len() as u64));
            }
            Statement::CreateTable {
                name, definition, ..
            } => {
                self.create_table(name, definition)?;
            }
            Statement::CreateIndex { index, definition } => {
                self.create_index(arena, index, definition)?;
            }
            Statement::DropTable(name) => self.drop_table(name)?,
            Statement::DropIndex(name) => self.drop_index(name)?,
        }
        Ok(Outcome::Done)
    }

    fn require_transaction(&self, wanted: bool) -> Result<()> {
        if self.in_transaction == wanted {
            Ok(())
        } else {
            Err(Error::Transaction)
        }
    }

    fn query<'a>(
        &'a self,
        arena: &'a Bump,
        query: &'a mut Query<'a>,
        out: &mut Vec<u8>,
    ) -> Result<Outcome> {
        let plan = plan::plan_query(arena, &self.schema, query)?;
        let rows = exec::run_query(arena, &self.pager, plan)?;
        for row in &rows {
            for (position, value) in row[..plan.names.len()].iter().enumerate() {
                if position > 0 {
                    out.push(b'|');
                }
                value.print(out);
            }
            out.push(b'\n');
        }
        Ok(Outcome::Rows(rows.len() as u64))
    }

    // Tables and indexes.

    fn create_table(&mut self, name: Name, definition: &[u8]) -> Result<()> {
        self.schema.check_unused(name)?;
        let (mut table, unique) = Table::from_definition(definition)?;
        let index_names: Vec<_> = unique
            .iter()
            .map(|&c| table.implicit_index_name(c))
            .collect();
        for name in &index_names {
            self.schema.check_unused(name)?;
        }
        self.schema_changed = true;
        table.root = self.pager.allocate(page::TABLE_LEAF);
        table.catalog_rowid = schema::store_table(&mut self.pager, name, table.root, definition)?;
        self.schema.add_table(table);
        for (index_name, column) in index_names.into_iter().zip(unique) {
            self.add_index(name, &index_name, Box::from([column]), true, b"")?;
        }
        Ok(())
    }

    /// Allocates an empty index and enters it in the catalog.
    fn add_index(
        &mut self,
        table: &[u8],
        name: &[u8],
        columns: Box<[usize]>,
        unique: bool,
        definition: &[u8],
    ) -> Result<Index> {
        let root = self.pager.allocate(page::INDEX_LEAF);
        let catalog_rowid = schema::store_index(&mut self.pager, name, table, root, definition)?;
        let index = Index {
            name: name.into(),
            columns,
            unique,
            root,
            catalog_rowid,
        };
        self.schema.add_index(table, index.clone());
        Ok(index)
    }

    fn create_index<'a>(
        &mut self,
        arena: &'a Bump,
        create: CreateIndex,
        definition: &[u8],
    ) -> Result<()> {
        let table = self.schema.table(create.table)?;
        self.schema.check_unused(create.name)?;
        let columns = table.column_positions(create.columns)?;
        self.schema_changed = true;
        let index = self.add_index(
            create.table,
            create.name,
            columns,
            create.unique,
            definition,
        )?;
        let table = self.schema.table(create.table)?;
        let (used, slots) = exec::slots_for(arena, table, index.columns.iter().copied());
        let (cell, path) = (&mut self.scratch.cell, &mut self.scratch.path);
        let mut place = btree::first(&self.pager, table.root);
        loop {
            // SAFETY: the row and its values are not used after the insert.
            let pager: &'a Pager = unsafe { unbound(&self.pager) };
            let Some((page, at)) = place.settle(pager) else {
                return Ok(());
            };
            let rowid = page.rowid(at);
            exec::decode(table, used, rowid, page.row(at), slots)?;
            record::encode_index_cell(cell, &index.columns, rowid, |c| slots[c].get())?;
            path.seek_key(pager, index.root, &cell[2..]);
            if index.unique && is_taken(pager, &index, path, cell, slots, None)? {
                return Err(Error::Unique);
            }
            btree::insert(&mut self.pager, path, cell);
            place.advance();
        }
    }

    fn drop_table(&mut self, name: &[u8]) -> Result<()> {
        let table = self.schema.table(name)?;
        self.schema_changed = true;
        btree::free_tree(&mut self.pager, table.root);
        for index in &table.indexes {
            btree::free_tree(&mut self.pager, index.root);
        }
        schema::remove_entry(&mut self.pager, table.catalog_rowid);
        for index in &table.indexes {
            schema::remove_entry(&mut self.pager, index.catalog_rowid);
        }
        self.schema.remove_table(name);
        Ok(())
    }

    fn drop_index(&mut self, name: &[u8]) -> Result<()> {
        let table = self.schema.table_of_index(name)?;
        self.schema_changed = true;
        for index in table.indexes.iter().filter(|index| *index.name == *name) {
            btree::free_tree(&mut self.pager, index.root);
            schema::remove_entry(&mut self.pager, index.catalog_rowid);
        }
        self.schema.remove_index(name);
        Ok(())
    }

    // Changes to rows.

    fn insert<'a>(
        &'a mut self,
        arena: &'a Bump,
        table: Name,
        columns: Option<&[Name]>,
        source: InsertSource<'a>,
    ) -> Result<usize> {
        let Database {
            pager,
            schema,
            scratch,
            ..
        } = self;
        let schema: &'a Schema = schema;
        let table = schema.table(table)?;
        let positions = match columns {
            Some(names) => Some(table.column_positions(names)?),
            None => None,
        };
        let width = positions
            .as_ref()
            .map_or(table.columns().len(), |p| p.len());
        // SAFETY: rows that borrow from pages are copied before the first
        // change, and those of `VALUES` don't.
        let shared: &'a Pager = unsafe { unbound(pager) };
        let mut rows: BumpVec<Row> = match source {
            InsertSource::Query(query) => {
                let plan = plan::plan_query(arena, schema, query)?;
                if plan.names.len() != width {
                    return Err(Error::Columns);
                }
                exec::run_query(arena, shared, plan)?
            }
            InsertSource::Values(rows) => {
                if rows.iter().any(|row| row.len() != width) {
                    return Err(Error::Columns);
                }
                for row in rows.iter_mut() {
                    plan::bind_constants(arena, schema, row)?;
                }
                let scope = Scope::new(arena, shared, &[]);
                let mut values = BumpVec::with_capacity_in(rows.len(), arena);
                for exprs in rows.iter() {
                    let exprs: &'a [Boxed<'a>] = exprs;
                    let row = arena.alloc_slice_fill_copy(width, Value::Null);
                    for (slot, expr) in row.iter_mut().zip(exprs) {
                        *slot = scope.eval(expr)?;
                    }
                    values.push(&*row);
                }
                values
            }
        };
        for row in rows.iter_mut() {
            if row.iter().any(|value| matches!(value, Value::Text(_))) {
                *row = arena.alloc_slice_fill_iter(row.iter().map(|value| own(arena, *value)));
            }
        }
        let slots = empty_slots(arena, table.columns().len());
        for row in &rows {
            match &positions {
                None => slots
                    .iter()
                    .zip(*row)
                    .for_each(|(slot, value)| slot.set(*value)),
                Some(positions) => {
                    for (slot, column) in slots.iter().zip(table.columns()) {
                        slot.set(column.default);
                    }
                    for (&position, value) in positions.iter().zip(*row) {
                        slots[position].set(*value);
                    }
                }
            }
            insert_row(arena, pager, table, slots, scratch)?;
        }
        Ok(rows.len())
    }

    fn update<'a>(
        &'a mut self,
        arena: &'a Bump,
        table: Name,
        assignments: &'a mut [(Name<'a>, Boxed<'a>)],
        filter: Option<Boxed<'a>>,
    ) -> Result<usize> {
        let Database {
            pager,
            schema,
            scratch,
            ..
        } = self;
        let schema: &'a Schema = schema;
        let table = schema.table(table)?;
        let columns = table.columns();
        let read = plan::bind_assignments(arena, schema, table, assignments)?;
        let assignments: &'a [(Name<'a>, Boxed<'a>)] = assignments;
        let mut targets = BumpVec::with_capacity_in(assignments.len(), arena);
        for (name, expr) in assignments {
            targets.push((table.column_position(name)?, expr));
        }
        let matching = matching_rows(arena, pager, schema, table, filter)?;
        if matching.is_empty() {
            return Ok(0);
        }
        for (_, expr) in assignments {
            Scope::new(arena, unsafe { unbound(pager) }, &[]).run_subqueries(expr)?;
        }

        // Only the indexes and checks of assigned columns can be affected.
        let is_assigned = arena.alloc_slice_fill_copy(columns.len(), false);
        targets
            .iter()
            .for_each(|(column, _)| is_assigned[*column] = true);
        let is_assigned = &*is_assigned;
        let assigned = (0..columns.len()).filter(|&column| is_assigned[column]);
        let new_rowid_column = table.rowid_column.filter(|&column| is_assigned[column]);
        let mut changes = 0;
        for (position, index) in table.indexes.iter().enumerate() {
            if new_rowid_column.is_some() || index.columns.iter().any(|&c| is_assigned[c]) {
                let change = scratch.change(changes);
                change.index = position;
                change.hint = Place {
                    page: index.root,
                    index: 0,
                };
                changes += 1;
                index.columns.iter().for_each(|&c| read[c].set(true));
            }
        }
        let mut checks = BumpVec::new_in(arena);
        if table.has_checks {
            for check in columns.iter().filter_map(|column| column.check.as_ref()) {
                if check.columns.iter().any(|&c| is_assigned[c]) {
                    checks.push(check.expr);
                    check.columns.iter().for_each(|&c| read[c].set(true));
                }
            }
        }
        let used = Used::new(read);

        let old = empty_slots(arena, table.columns().len());
        let new = empty_slots(arena, table.columns().len());
        for &(rowid, hint) in &matching {
            // SAFETY: the old row and all values are encoded before the first
            // change. The loop reads the pages anew.
            let shared: &'a Pager = unsafe { unbound(pager) };
            let place =
                btree::find_row_near(shared, table.root, rowid, hint).ok_or(Error::Corrupt)?;
            let bytes = shared.page(place.page).row(place.index as usize);
            exec::decode(table, used, rowid, bytes, old)?;
            new.iter()
                .zip(old)
                .for_each(|(new, old)| new.set(old.get()));
            let old_scope = Scope::new(arena, shared, old);
            for (column, expr) in &targets {
                new[*column].set(old_scope.eval(expr)?);
            }
            for column in assigned.clone() {
                new[column].set(new[column].get().store_as(columns[column].ty)?);
            }
            let new_rowid = match new_rowid_column.map(|column| new[column].get()) {
                None => rowid,
                Some(Value::Integer(new_rowid)) => new_rowid,
                Some(_) => return Err(Error::NotNull),
            };
            if assigned
                .clone()
                .any(|c| columns[c].not_null && new[c].get().is_null())
            {
                return Err(Error::NotNull);
            }
            let new_scope = Scope {
                row: new,
                ..old_scope
            };
            for check in &checks {
                if new_scope.truth(check)? == Some(false) {
                    return Err(Error::Check);
                }
            }
            if new_rowid != rowid && btree::find_row(shared, table.root, new_rowid).is_some() {
                return Err(Error::Unique);
            }
            for change in &mut scratch.indexes[..changes] {
                let index = &table.indexes[change.index];
                change.new.clear();
                let unchanged = new_rowid == rowid
                    && index.columns.iter().all(|&c| new[c].get() == old[c].get());
                if unchanged {
                    continue;
                }
                let IndexChange {
                    new: new_cell,
                    old: old_cell,
                    path,
                    ..
                } = change;
                record::encode_index_cell(new_cell, &index.columns, new_rowid, |c| new[c].get())?;
                if index.unique {
                    path.seek_key(shared, index.root, &new_cell[2..]);
                    if is_taken(shared, index, path, new_cell, new, Some(rowid))? {
                        return Err(Error::Unique);
                    }
                }
                record::encode_index_cell(old_cell, &index.columns, rowid, |c| old[c].get())?;
            }
            splice_row(
                &mut scratch.cell,
                new_rowid,
                bytes,
                new,
                is_assigned,
                table.rowid_column,
            )?;

            if new_rowid == rowid {
                btree::update_row(pager, table.root, place, rowid, &scratch.cell);
            } else {
                btree::delete_at(pager, place);
                scratch.path.seek_row(pager, table.root, new_rowid);
                btree::insert(pager, &scratch.path, &scratch.cell);
            }
            for change in &mut scratch.indexes[..changes] {
                if !change.new.is_empty() {
                    let root = table.indexes[change.index].root;
                    btree::delete_key(pager, root, &change.old[2..], &mut change.hint);
                    change.path.seek_key(pager, root, &change.new[2..]);
                    btree::insert(pager, &change.path, &change.new);
                }
            }
        }
        Ok(matching.len())
    }

    fn delete<'a>(
        &'a mut self,
        arena: &'a Bump,
        table: Name,
        filter: Option<Boxed<'a>>,
    ) -> Result<usize> {
        let Database {
            pager,
            schema,
            scratch,
            ..
        } = self;
        let schema: &'a Schema = schema;
        let table = schema.table(table)?;
        let matching = matching_rows(arena, pager, schema, table, filter)?;
        let indexed = table
            .indexes
            .iter()
            .flat_map(|index| index.columns.iter().copied());
        let (used, slots) = exec::slots_for(arena, table, indexed);
        for (position, index) in table.indexes.iter().enumerate() {
            scratch.change(position).hint = Place {
                page: index.root,
                index: 0,
            };
        }
        // The next row to delete is often the one that took this one's place.
        let mut hint = Place {
            page: table.root,
            index: 0,
        };
        for &(rowid, _) in &matching {
            // SAFETY: the keys are encoded before the row is removed.
            let shared: &'a Pager = unsafe { unbound(pager) };
            let place =
                btree::find_row_near(shared, table.root, rowid, hint).ok_or(Error::Corrupt)?;
            hint = place;
            let bytes = shared.page(place.page).row(place.index as usize);
            exec::decode(table, used, rowid, bytes, slots)?;
            for (index, change) in table.indexes.iter().zip(&mut scratch.indexes) {
                record::encode_index_cell(&mut change.old, &index.columns, rowid, |c| {
                    slots[c].get()
                })?;
            }
            btree::delete_at(pager, place);
            for (index, change) in table.indexes.iter().zip(&mut scratch.indexes) {
                btree::delete_key(pager, index.root, &change.old[2..], &mut change.hint);
            }
        }
        Ok(matching.len())
    }
}

/// The rowid and place of each row that a `WHERE` matches, in plan order.
fn matching_rows<'a>(
    arena: &'a Bump,
    pager: &Pager,
    schema: &'a Schema,
    table: &'a Table,
    filter: Option<Boxed<'a>>,
) -> Result<BumpVec<'a, (i64, Place)>> {
    let source = plan::plan_table(arena, schema, table, filter)?;
    let slots = empty_slots(arena, table.columns().len());
    // SAFETY: only rowids and places leave this function.
    let scope = Scope::new(arena, unsafe { unbound(pager) }, slots);
    let mut matching = BumpVec::new_in(arena);
    exec::visit_table(scope, table, source, |place, rowid, bytes| {
        if !source.filters.is_empty() {
            exec::decode(table, source.used, rowid, bytes, slots)?;
            if !scope.all_true(source.filters)? {
                return Ok(());
            }
        }
        matching.push((rowid, place));
        Ok(())
    })?;
    Ok(matching)
}

fn insert_row<'a>(
    arena: &'a Bump,
    pager: &mut Pager,
    table: &'a Table,
    row: Slots<'a>,
    scratch: &mut Scratch,
) -> Result<()> {
    let columns = table.columns();
    for (column, slot) in columns.iter().zip(row) {
        slot.set(slot.get().store_as(column.ty)?);
    }
    let given = table.rowid_column.map(|column| row[column].get());
    let rowid = match given {
        Some(Value::Integer(rowid)) => rowid,
        _ => {
            let last = scratch.path.seek_end(pager, table.root);
            let rowid = match last {
                Some(last) => last.checked_add(1).ok_or(Error::Overflow)?,
                None => 1,
            };
            if scratch.path.leaf().index == 0 {
                // The last leaf is empty, and the row may belong before it.
                scratch.path.seek_row(pager, table.root, rowid);
            }
            if let Some(column) = table.rowid_column {
                row[column].set(Value::Integer(rowid));
            }
            rowid
        }
    };
    if columns
        .iter()
        .zip(row)
        .any(|(column, slot)| column.not_null && slot.get().is_null())
    {
        return Err(Error::NotNull);
    }
    if table.has_checks {
        // SAFETY: a check has no subqueries, so nothing borrows from the pages.
        let scope = Scope::new(arena, unsafe { unbound(pager) }, row);
        for check in columns.iter().filter_map(|column| column.check.as_ref()) {
            if scope.truth(check.expr)? == Some(false) {
                return Err(Error::Check);
            }
        }
    }
    if matches!(given, Some(Value::Integer(_))) && scratch.path.seek_row(pager, table.root, rowid) {
        return Err(Error::Unique);
    }
    for (position, index) in table.indexes.iter().enumerate() {
        let IndexChange { new, path, .. } = scratch.change(position);
        record::encode_index_cell(new, &index.columns, rowid, |c| row[c].get())?;
        path.seek_key(pager, index.root, &new[2..]);
        if index.unique && is_taken(pager, index, path, new, row, None)? {
            return Err(Error::Unique);
        }
    }
    let cell = &mut scratch.cell;
    record::begin_cell(cell, rowid);
    for (position, slot) in row.iter().enumerate() {
        let value = if table.rowid_column == Some(position) {
            Value::Null
        } else {
            slot.get()
        };
        record::encode_column(cell, &value);
    }
    record::finish_cell(cell)?;
    // Each tree is as it was when its path was made.
    btree::insert(pager, &scratch.path, cell);
    for change in &scratch.indexes[..table.indexes.len()] {
        btree::insert(pager, &change.path, &change.new);
    }
    Ok(())
}

/// Whether another row than `own` has the values of `cell` in a unique index.
/// A `NULL` equals nothing here. `path` leads to where the cell would go, so
/// such an entry is next to it, and there is at most one.
fn is_taken(
    pager: &Pager,
    index: &Index,
    path: &Path,
    cell: &[u8],
    row: Slots,
    own: Option<i64>,
) -> Result<bool> {
    if index
        .columns
        .iter()
        .any(|&column| row[column].get().is_null())
    {
        return Ok(false);
    }
    let values = &cell[2..cell.len() - 8];
    let is_other = |key: &[u8]| -> Result<bool> {
        Ok(key.starts_with(values) && Some(record::key_rowid(key)?) != own)
    };
    let mut place = path.leaf();
    if place.index > 0 {
        if is_other(pager.page(place.page).key(place.index as usize - 1))? {
            return Ok(true);
        }
    } else {
        // The entry before is in another leaf.
        place = btree::seek_key(pager, index.root, values);
    }
    match place.settle(pager) {
        Some((page, at)) => is_other(page.key(at)),
        None => Ok(false),
    }
}

/// Makes `cell` a table cell with the assigned columns from `new` and the
/// bytes of the others as they are in `old`.
fn splice_row(
    cell: &mut Vec<u8>,
    rowid: i64,
    old: &[u8],
    new: Slots,
    is_assigned: &[bool],
    rowid_column: Option<usize>,
) -> Result<()> {
    record::begin_cell(cell, rowid);
    let mut reader = RowReader::new(old);
    let mut copied = 0;
    for (column, (slot, &is_assigned)) in new.iter().zip(is_assigned).enumerate() {
        let start = reader.position();
        reader.skip()?;
        if is_assigned && rowid_column != Some(column) {
            cell.extend_from_slice(&old[copied..start]);
            record::encode_column(cell, &slot.get());
            copied = reader.position();
        }
    }
    cell.extend_from_slice(&old[copied..]);
    record::finish_cell(cell)
}
