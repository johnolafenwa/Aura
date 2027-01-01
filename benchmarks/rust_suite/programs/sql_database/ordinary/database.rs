//! Runs statements and transactions.

use std::path::Path;
use std::rc::Rc;

use crate::ast::{CreateIndex, Expr as AstExpr, InsertSource, Query, Statement};
use crate::btree;
use crate::error::{Error, Result};
use crate::eval::Scope;
use crate::exec;
use crate::page::{Key, PageKind};
use crate::pager::Pager;
use crate::parser;
use crate::plan;
use crate::record;
use crate::schema::{self, Index, Schema, Table};
use crate::value::{Row, Value};

pub struct Database {
    pager: Pager,
    schema: Schema,
    in_transaction: bool,
    /// Whether the transaction created or dropped anything.
    schema_changed: bool,
}

/// What a statement prints.
#[derive(Debug)]
pub enum Outcome {
    Rows(Vec<Row>),
    Changed(usize),
    Done,
}

impl Database {
    pub fn open(directory: &Path) -> Result<Database> {
        let pager = Pager::open(directory)?;
        let schema = Schema::load(&pager)?;
        Ok(Database {
            pager,
            schema,
            in_transaction: false,
            schema_changed: false,
        })
    }

    pub fn pager(&self) -> &Pager {
        &self.pager
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn execute(&mut self, sql: &str) -> Result<Outcome> {
        let result = parser::parse(sql).and_then(|statement| self.run(statement));
        match result {
            Ok(outcome) => {
                if !self.in_transaction {
                    self.commit()?;
                }
                Ok(outcome)
            }
            Err(error @ (Error::Syntax | Error::Transaction)) if self.in_transaction => Err(error),
            Err(error) => {
                self.rollback()?;
                Err(error)
            }
        }
    }

    fn commit(&mut self) -> Result<()> {
        if let Err(error) = self.pager.commit() {
            self.rollback()?;
            return Err(error);
        }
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

    fn run(&mut self, statement: Statement) -> Result<Outcome> {
        match statement {
            Statement::Query(query) => {
                let plan = plan::plan_query(&self.schema, &query)?;
                return exec::run_query(&self.pager, &plan).map(Outcome::Rows);
            }
            Statement::Explain(query) => return self.explain(&query),
            Statement::Insert {
                table,
                columns,
                source,
            } => return self.insert(&table, columns, source).map(Outcome::Changed),
            Statement::Update {
                table,
                assignments,
                filter,
            } => {
                return self
                    .update(&table, &assignments, &filter)
                    .map(Outcome::Changed)
            }
            Statement::Delete { table, filter } => {
                return self.delete(&table, &filter).map(Outcome::Changed)
            }
            Statement::CreateTable {
                name,
                columns,
                definition,
            } => {
                self.schema.check_unused(&name)?;
                let (table, unique) = Table::from_definition(&name, columns)?;
                self.create_table(table, &unique, &definition)?;
            }
            Statement::CreateIndex { index, definition } => {
                self.create_index(index, &definition)?
            }
            Statement::DropTable(name) => self.drop_table(&name)?,
            Statement::DropIndex(name) => self.drop_index(&name)?,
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

    fn explain(&self, query: &Query) -> Result<Outcome> {
        let plan = plan::plan_query(&self.schema, query)?;
        let mut lines = Vec::new();
        plan::explain(&plan, &mut lines);
        Ok(Outcome::Rows(
            lines
                .into_iter()
                .map(|line| vec![Value::Text(line.into())])
                .collect(),
        ))
    }

    // Tables and indexes.

    fn create_table(&mut self, mut table: Table, unique: &[usize], definition: &str) -> Result<()> {
        let index_names: Vec<_> = unique
            .iter()
            .map(|&c| table.implicit_index_name(c))
            .collect();
        for name in &index_names {
            self.schema.check_unused(name)?;
        }
        self.schema_changed = true;
        table.root = self.pager.allocate(PageKind::TableLeaf);
        table.catalog_rowid =
            schema::store_table(&mut self.pager, &table.name, table.root, definition)?;
        let table_name = table.name.clone();
        self.schema.add_table(table);
        for (name, &column) in index_names.into_iter().zip(unique) {
            self.add_index(&table_name, name, vec![column], true, "")?;
        }
        Ok(())
    }

    /// Allocates an empty index and enters it in the catalog.
    fn add_index(
        &mut self,
        table: &str,
        name: String,
        columns: Vec<usize>,
        unique: bool,
        definition: &str,
    ) -> Result<Index> {
        let root = self.pager.allocate(PageKind::IndexLeaf);
        let catalog_rowid = schema::store_index(&mut self.pager, &name, table, root, definition)?;
        let index = Index {
            name,
            columns,
            unique,
            root,
            catalog_rowid,
        };
        self.schema.add_index(table, index.clone());
        Ok(index)
    }

    fn create_index(&mut self, create: CreateIndex, definition: &str) -> Result<()> {
        let table = self.schema.table(&create.table)?;
        self.schema.check_unused(&create.name)?;
        let columns = table.column_positions(&create.columns)?;
        self.schema_changed = true;
        let index = self.add_index(&table.name, create.name, columns, create.unique, definition)?;
        let mut row = vec![Value::Null; table.columns.len()];
        let mut cursor = btree::first(&self.pager, table.root);
        while let Some((rowid, bytes)) = cursor.next_row(&self.pager) {
            table.decode(rowid, bytes, &mut row)?;
            let key = record::encode_key(&row, &index.columns, rowid)?;
            if index.unique {
                self.check_unique(&index, &row, &key, None)?;
            }
            btree::insert_key(&mut self.pager, index.root, &key);
        }
        Ok(())
    }

    fn drop_table(&mut self, name: &str) -> Result<()> {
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

    fn drop_index(&mut self, name: &str) -> Result<()> {
        let table = self.schema.table_of_index(name)?;
        self.schema_changed = true;
        for index in table.indexes.iter().filter(|index| index.name == name) {
            btree::free_tree(&mut self.pager, index.root);
            schema::remove_entry(&mut self.pager, index.catalog_rowid);
        }
        self.schema.remove_index(name);
        Ok(())
    }

    // Changes to rows.

    fn insert(
        &mut self,
        table: &str,
        columns: Option<Vec<String>>,
        source: InsertSource,
    ) -> Result<usize> {
        let table = self.schema.table(table)?;
        let positions = match columns {
            Some(names) => table.column_positions(&names)?,
            None => (0..table.columns.len()).collect(),
        };
        let rows = match source {
            InsertSource::Query(query) => {
                let plan = plan::plan_query(&self.schema, &query)?;
                if plan.names.len() != positions.len() {
                    return Err(Error::Columns);
                }
                exec::run_query(&self.pager, &plan)?
            }
            InsertSource::Values(rows) => self.evaluate_values(&rows, positions.len())?,
        };
        let count = rows.len();
        for values in rows {
            let mut row: Row = table.columns.iter().map(|c| c.default.clone()).collect();
            for (&position, value) in positions.iter().zip(values) {
                row[position] = value;
            }
            self.insert_row(&table, row)?;
        }
        Ok(count)
    }

    fn evaluate_values(&self, rows: &[Vec<AstExpr>], width: usize) -> Result<Vec<Row>> {
        if rows.iter().any(|row| row.len() != width) {
            return Err(Error::Columns);
        }
        let bound = rows
            .iter()
            .flatten()
            .map(|expr| plan::bind_constant(&self.schema, expr))
            .collect::<Result<Vec<_>>>()?;
        let scope = Scope::of_row(&self.pager, &[]);
        bound
            .chunks(width)
            .map(|row| row.iter().map(|expr| scope.eval(expr)).collect())
            .collect()
    }

    fn insert_row(&mut self, table: &Table, mut row: Row) -> Result<()> {
        convert_types(table, &mut row)?;
        let given = table.rowid_column.and_then(|column| match row[column] {
            Value::Integer(rowid) => Some(rowid),
            _ => None,
        });
        let rowid = match given {
            Some(rowid) => rowid,
            None => match btree::last_rowid(&self.pager, table.root) {
                Some(last) => last.checked_add(1).ok_or(Error::Overflow)?,
                None => 1,
            },
        };
        if let Some(column) = table.rowid_column {
            row[column] = Value::Integer(rowid);
        }
        self.check_row(table, &row)?;
        if given.is_some() && btree::find_row(&self.pager, table.root, rowid).is_some() {
            return Err(Error::Unique);
        }
        let mut keys = Vec::with_capacity(table.indexes.len());
        for index in &table.indexes {
            let key = record::encode_key(&row, &index.columns, rowid)?;
            if index.unique {
                self.check_unique(index, &row, &key, None)?;
            }
            keys.push(key);
        }
        let bytes = record::encode_row(&row, table.rowid_column)?;
        btree::insert_row(&mut self.pager, table.root, rowid, &bytes);
        for (index, key) in table.indexes.iter().zip(&keys) {
            btree::insert_key(&mut self.pager, index.root, key);
        }
        Ok(())
    }

    /// `NOT NULL` and `CHECK`.
    fn check_row(&self, table: &Table, row: &[Value]) -> Result<()> {
        if table
            .columns
            .iter()
            .zip(row)
            .any(|(column, value)| column.not_null && value.is_null())
        {
            return Err(Error::NotNull);
        }
        let scope = Scope::of_row(&self.pager, row);
        for check in table
            .columns
            .iter()
            .filter_map(|column| column.check.as_ref())
        {
            if scope.truth(check)? == Some(false) {
                return Err(Error::Check);
            }
        }
        Ok(())
    }

    /// Fails when another row than `own` has the same values in a unique
    /// index. A `NULL` equals nothing here.
    fn check_unique(
        &self,
        index: &Index,
        row: &[Value],
        key: &[u8],
        own: Option<i64>,
    ) -> Result<()> {
        if index.columns.iter().any(|&column| row[column].is_null()) {
            return Ok(());
        }
        let values = &key[..key.len() - 8];
        let mut cursor = btree::seek(&self.pager, index.root, Key::Bytes(values));
        while let Some(found) = cursor.next_key(&self.pager) {
            if !found.starts_with(values) {
                break;
            }
            if Some(record::key_rowid(found)?) != own {
                return Err(Error::Unique);
            }
        }
        Ok(())
    }

    /// The rowids that a `WHERE` matches, in plan order.
    fn matching_rowids(&self, table: &Rc<Table>, filter: &Option<AstExpr>) -> Result<Vec<i64>> {
        let source = plan::plan_table(&self.schema, table, filter)?;
        let mut rowids = Vec::new();
        let mut row = vec![Value::Null; source.width];
        exec::visit_table(&self.pager, table, &source, &mut row, &mut |rowid, row| {
            if Scope::of_row(&self.pager, row).all_true(&source.filters)? {
                rowids.push(rowid);
            }
            Ok(())
        })?;
        Ok(rowids)
    }

    fn update(
        &mut self,
        table: &str,
        assignments: &[(String, AstExpr)],
        filter: &Option<AstExpr>,
    ) -> Result<usize> {
        let table = self.schema.table(table)?;
        let assignments = assignments
            .iter()
            .map(|(name, expr)| {
                Ok((
                    table.column_position(name)?,
                    plan::bind_in_table(&self.schema, &table, expr)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let rowids = self.matching_rowids(&table, filter)?;
        if !rowids.is_empty() {
            for (_, expr) in &assignments {
                Scope::of_row(&self.pager, &[]).run_subqueries(expr)?;
            }
        }
        let mut old_row = vec![Value::Null; table.columns.len()];
        for &rowid in &rowids {
            let bytes = btree::find_row(&self.pager, table.root, rowid).ok_or(Error::Corrupt)?;
            table.decode(rowid, bytes, &mut old_row)?;
            let mut new_row = old_row.clone();
            let scope = Scope::of_row(&self.pager, &old_row);
            for (column, expr) in &assignments {
                new_row[*column] = scope.eval(expr)?;
            }
            self.update_row(&table, rowid, &old_row, new_row)?;
        }
        Ok(rowids.len())
    }

    fn update_row(
        &mut self,
        table: &Table,
        old_rowid: i64,
        old_row: &[Value],
        mut row: Row,
    ) -> Result<()> {
        convert_types(table, &mut row)?;
        let rowid = match table.rowid_column.map(|column| &row[column]) {
            None => old_rowid,
            Some(Value::Integer(rowid)) => *rowid,
            Some(_) => return Err(Error::NotNull),
        };
        self.check_row(table, &row)?;
        if rowid != old_rowid && btree::find_row(&self.pager, table.root, rowid).is_some() {
            return Err(Error::Unique);
        }
        // The old and new keys of the entries that change.
        let mut changes = Vec::new();
        for index in &table.indexes {
            let unchanged = rowid == old_rowid
                && index
                    .columns
                    .iter()
                    .all(|&column| row[column] == old_row[column]);
            if unchanged {
                continue;
            }
            let key = record::encode_key(&row, &index.columns, rowid)?;
            if index.unique {
                self.check_unique(index, &row, &key, Some(old_rowid))?;
            }
            changes.push((
                index.root,
                record::encode_key(old_row, &index.columns, old_rowid)?,
                key,
            ));
        }
        let bytes = record::encode_row(&row, table.rowid_column)?;
        if rowid == old_rowid {
            btree::update_row(&mut self.pager, table.root, rowid, &bytes);
        } else {
            btree::delete(&mut self.pager, table.root, Key::Rowid(old_rowid));
            btree::insert_row(&mut self.pager, table.root, rowid, &bytes);
        }
        for (root, old_key, key) in changes {
            btree::delete(&mut self.pager, root, Key::Bytes(&old_key));
            btree::insert_key(&mut self.pager, root, &key);
        }
        Ok(())
    }

    fn delete(&mut self, table: &str, filter: &Option<AstExpr>) -> Result<usize> {
        let table = self.schema.table(table)?;
        let rowids = self.matching_rowids(&table, filter)?;
        let mut row = vec![Value::Null; table.columns.len()];
        for &rowid in &rowids {
            let bytes = btree::find_row(&self.pager, table.root, rowid).ok_or(Error::Corrupt)?;
            table.decode(rowid, bytes, &mut row)?;
            btree::delete(&mut self.pager, table.root, Key::Rowid(rowid));
            for index in &table.indexes {
                let key = record::encode_key(&row, &index.columns, rowid)?;
                btree::delete(&mut self.pager, index.root, Key::Bytes(&key));
            }
        }
        Ok(rowids.len())
    }
}

fn convert_types(table: &Table, row: &mut [Value]) -> Result<()> {
    for (value, column) in row.iter_mut().zip(&table.columns) {
        *value = std::mem::replace(value, Value::Null).store_as(column.ty)?;
    }
    Ok(())
}
