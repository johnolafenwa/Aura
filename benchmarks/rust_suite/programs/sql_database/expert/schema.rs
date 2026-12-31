//! Tables and indexes, and the catalog that stores them.

use bumpalo::Bump;
use hashbrown::HashMap;

use crate::ast::{ColumnDef, Expr, Name, Statement};
use crate::btree::{self, Path};
use crate::error::{Error, Result};
use crate::pager::Pager;
use crate::parser;
use crate::plan;
use crate::record::{self, RowReader};
use crate::value::{Type, Value};

const KIND_TABLE: i64 = 1;
const KIND_INDEX: i64 = 2;

pub struct Column<'t> {
    pub name: Name<'t>,
    pub ty: Type,
    pub not_null: bool,
    pub default: Value<'t>,
    pub check: Option<Check<'t>>,
}

pub struct Check<'t> {
    pub expr: &'t Expr<'t>,
    /// The columns the expression reads.
    pub columns: &'t [usize],
}

#[derive(Clone)]
pub struct Index {
    pub name: Box<[u8]>,
    /// Positions in the table's columns.
    pub columns: Box<[usize]>,
    pub unique: bool,
    pub root: u32,
    pub catalog_rowid: i64,
}

pub struct Table {
    /// These borrow from `_arena`. Only `name` and `columns` hand them out,
    /// for as long as the table is borrowed.
    name: Name<'static>,
    columns: &'static [Column<'static>],
    /// The `INTEGER PRIMARY KEY` column.
    pub rowid_column: Option<usize>,
    pub has_checks: bool,
    pub root: u32,
    pub catalog_rowid: i64,
    /// In creation order.
    pub indexes: Vec<Index>,
    /// Holds the parsed definition.
    _arena: Bump,
}

impl Table {
    /// Parses the text of a `CREATE TABLE`. Also returns the columns that need
    /// an index of their own.
    pub fn from_definition(definition: &[u8]) -> Result<(Table, Vec<usize>)> {
        let arena = Bump::new();
        // SAFETY: the arena's memory lives until the table is dropped and does
        // not move with it, and nothing in it needs a destructor.
        let borrowed: &'static Bump = unsafe { &*std::ptr::from_ref(&arena) };
        let definition = borrowed.alloc_slice_copy(definition);
        let Statement::CreateTable { name, columns, .. } = parser::parse(definition, borrowed)?
        else {
            return Err(Error::Corrupt);
        };
        if columns
            .iter()
            .enumerate()
            .any(|(i, c)| columns[..i].iter().any(|d| d.name == c.name))
        {
            return Err(Error::Columns);
        }
        let mut rowid_column = None;
        let mut unique_columns = Vec::new();
        for (position, column) in columns.iter().enumerate() {
            let is_rowid = column.primary_key && column.ty == Type::Integer;
            if is_rowid {
                rowid_column = Some(position);
            }
            if column.unique || (column.primary_key && !is_rowid) {
                unique_columns.push(position);
            }
        }
        let names = &*borrowed.alloc_slice_fill_iter(columns.iter().map(|c| c.name));
        let mut checked = Vec::with_capacity(columns.len());
        for (position, column) in columns.iter_mut().enumerate() {
            let ColumnDef {
                name: column_name,
                ty,
                primary_key,
                not_null,
                default,
                ..
            } = *column;
            let check = match column.check.take() {
                Some(check) => {
                    let (expr, columns) = plan::bind_check(borrowed, name, names, check)?;
                    Some(Check { expr, columns })
                }
                None => None,
            };
            checked.push(Column {
                name: column_name,
                ty,
                not_null: not_null || (primary_key && rowid_column != Some(position)),
                default: default.unwrap_or(Value::Null),
                check,
            });
        }
        let table = Table {
            name,
            has_checks: checked.iter().any(|c| c.check.is_some()),
            columns: borrowed.alloc_slice_fill_iter(checked),
            rowid_column,
            root: 0,
            catalog_rowid: 0,
            indexes: Vec::new(),
            _arena: arena,
        };
        Ok((table, unique_columns))
    }

    pub fn name(&self) -> Name<'_> {
        self.name
    }

    #[inline]
    pub fn columns(&self) -> &[Column<'_>] {
        // SAFETY: only shortens the lifetime. The expressions are not changed
        // after they are resolved, so their invariance doesn't matter.
        unsafe { std::mem::transmute::<&[Column<'static>], &[Column<'_>]>(self.columns) }
    }

    pub fn column_position(&self, name: &[u8]) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c.name == name)
            .ok_or(Error::NoSuchColumn)
    }

    pub fn column_positions(&self, names: &[Name]) -> Result<Box<[usize]>> {
        let positions = names
            .iter()
            .map(|n| self.column_position(n))
            .collect::<Result<Box<[usize]>>>()?;
        let repeated = positions
            .iter()
            .enumerate()
            .any(|(i, p)| positions[..i].contains(p));
        if repeated {
            Err(Error::Columns)
        } else {
            Ok(positions)
        }
    }

    /// The name of the index that `UNIQUE` makes on a column.
    pub fn implicit_index_name(&self, column: usize) -> Box<[u8]> {
        [self.name, self.columns[column].name].join(&b'_').into()
    }
}

/// Every table, and which table each index belongs to.
#[derive(Default)]
pub struct Schema {
    tables: HashMap<Box<[u8]>, Box<Table>>,
    index_tables: HashMap<Box<[u8]>, Box<[u8]>>,
}

impl Schema {
    /// Reads the catalog.
    pub fn load(pager: &Pager) -> Result<Schema> {
        let mut schema = Schema::default();
        let mut place = btree::first(pager, pager.catalog_root());
        while let Some((page, index)) = place.settle(pager) {
            schema.load_entry(pager, page.rowid(index), page.row(index))?;
            place.advance();
        }
        Ok(schema)
    }

    fn load_entry(&mut self, pager: &Pager, rowid: i64, row: &[u8]) -> Result<()> {
        let mut reader = RowReader::new(row);
        let mut next = |ty| reader.value(ty);
        let entry = (
            next(Type::Integer)?,
            next(Type::Text)?,
            next(Type::Text)?,
            next(Type::Integer)?,
            next(Type::Text)?,
        );
        let (
            Value::Integer(kind),
            Value::Text(name),
            Value::Text(table_name),
            Value::Integer(root),
            Value::Text(definition),
        ) = entry
        else {
            return Err(Error::Corrupt);
        };
        let root = u32::try_from(root).map_err(|_| Error::Corrupt)?;
        if root == 0 || root >= pager.page_count() {
            return Err(Error::Corrupt);
        }
        if kind == KIND_TABLE {
            let (mut table, _) = Table::from_definition(definition).map_err(|_| Error::Corrupt)?;
            if table.name != name {
                return Err(Error::Corrupt);
            }
            table.root = root;
            table.catalog_rowid = rowid;
            self.add_table(table);
            return Ok(());
        }
        let table = self.table(table_name).map_err(|_| Error::Corrupt)?;
        let (columns, unique) = if definition.is_empty() {
            let column = (0..table.columns.len())
                .find(|&column| *table.implicit_index_name(column) == *name)
                .ok_or(Error::Corrupt)?;
            (Box::from([column]), true)
        } else {
            let arena = Bump::new();
            let Ok(Statement::CreateIndex { index, .. }) = parser::parse(definition, &arena) else {
                return Err(Error::Corrupt);
            };
            let columns = table
                .column_positions(index.columns)
                .map_err(|_| Error::Corrupt)?;
            (columns, index.unique)
        };
        let index = Index {
            name: name.into(),
            columns,
            unique,
            root,
            catalog_rowid: rowid,
        };
        self.add_index(table_name, index);
        Ok(())
    }

    #[inline]
    pub fn table(&self, name: &[u8]) -> Result<&Table> {
        self.tables
            .get(name)
            .map(|table| &**table)
            .ok_or(Error::NoSuchTable)
    }

    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.tables.values().map(|table| &**table)
    }

    pub fn table_of_index(&self, index: &[u8]) -> Result<&Table> {
        self.table(self.index_tables.get(index).ok_or(Error::NoSuchIndex)?)
    }

    /// Tables and indexes share their names.
    pub fn check_unused(&self, name: &[u8]) -> Result<()> {
        if self.tables.contains_key(name) || self.index_tables.contains_key(name) {
            Err(Error::AlreadyExists)
        } else {
            Ok(())
        }
    }

    pub fn add_table(&mut self, table: Table) {
        self.tables.insert(table.name.into(), Box::new(table));
    }

    pub fn add_index(&mut self, table: &[u8], index: Index) {
        self.index_tables.insert(index.name.clone(), table.into());
        if let Some(table) = self.tables.get_mut(table) {
            table.indexes.push(index);
        }
    }

    pub fn remove_table(&mut self, name: &[u8]) {
        self.tables.remove(name);
        self.index_tables.retain(|_, table| **table != *name);
    }

    pub fn remove_index(&mut self, name: &[u8]) {
        if let Some(table) = self.index_tables.remove(name) {
            if let Some(table) = self.tables.get_mut(&table) {
                table.indexes.retain(|index| *index.name != *name);
            }
        }
    }
}

/// Adds a catalog entry for a table and returns its rowid.
pub fn store_table(pager: &mut Pager, name: &[u8], root: u32, definition: &[u8]) -> Result<i64> {
    store(pager, KIND_TABLE, name, name, root, definition)
}

/// Adds a catalog entry for an index and returns its rowid.
pub fn store_index(
    pager: &mut Pager,
    name: &[u8],
    table: &[u8],
    root: u32,
    definition: &[u8],
) -> Result<i64> {
    store(pager, KIND_INDEX, name, table, root, definition)
}

fn store(
    pager: &mut Pager,
    kind: i64,
    name: &[u8],
    table: &[u8],
    root: u32,
    definition: &[u8],
) -> Result<i64> {
    let rowid = pager.next_catalog_rowid();
    let mut cell = Vec::new();
    record::begin_cell(&mut cell, rowid);
    for value in [
        Value::Integer(kind),
        Value::Text(name),
        Value::Text(table),
        Value::Integer(root as i64),
        Value::Text(definition),
    ] {
        record::encode_column(&mut cell, &value);
    }
    record::finish_cell(&mut cell)?;
    let mut path = Path::new();
    path.seek_row(pager, pager.catalog_root(), rowid);
    btree::insert(pager, &path, &cell);
    Ok(rowid)
}

pub fn remove_entry(pager: &mut Pager, rowid: i64) {
    if let Some(place) = btree::find_row(pager, pager.catalog_root(), rowid) {
        btree::delete_at(pager, place);
    }
}
