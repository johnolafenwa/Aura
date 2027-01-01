//! Tables and indexes, and the catalog that stores them.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{ColumnDef, Statement};
use crate::btree;
use crate::error::{Error, Result};
use crate::page::Key;
use crate::pager::Pager;
use crate::parser;
use crate::plan::{self, Expr};
use crate::record;
use crate::value::{Type, Value};

const KIND_TABLE: i64 = 1;
const KIND_INDEX: i64 = 2;

/// `kind`, `name`, `table`, `root` and `definition`.
const CATALOG_TYPES: [Type; 5] = [
    Type::Integer,
    Type::Text,
    Type::Text,
    Type::Integer,
    Type::Text,
];

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub ty: Type,
    pub not_null: bool,
    pub default: Value,
    pub check: Option<Rc<Expr>>,
}

#[derive(Clone, Debug)]
pub struct Index {
    pub name: String,
    /// Positions in the table's columns.
    pub columns: Vec<usize>,
    pub unique: bool,
    pub root: u32,
    pub catalog_rowid: i64,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    /// The `INTEGER PRIMARY KEY` column.
    pub rowid_column: Option<usize>,
    pub root: u32,
    pub catalog_rowid: i64,
    /// In creation order.
    pub indexes: Vec<Index>,
}

impl Table {
    /// The table a `CREATE TABLE` describes, and the columns that need an
    /// index of their own.
    pub fn from_definition(name: &str, columns: Vec<ColumnDef>) -> Result<(Table, Vec<usize>)> {
        let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
        if has_duplicates(&names) {
            return Err(Error::Columns);
        }
        let checks = plan::bind_checks(name, &names, &columns)?;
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
        let columns = columns
            .into_iter()
            .zip(checks)
            .enumerate()
            .map(|(position, (column, check))| Column {
                name: column.name,
                ty: column.ty,
                not_null: column.not_null || (column.primary_key && rowid_column != Some(position)),
                default: column.default.unwrap_or(Value::Null),
                check: check.map(Rc::new),
            })
            .collect();
        let table = Table {
            name: name.to_string(),
            columns,
            rowid_column,
            root: 0,
            catalog_rowid: 0,
            indexes: Vec::new(),
        };
        Ok((table, unique_columns))
    }

    pub fn column_position(&self, name: &str) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c.name == name)
            .ok_or(Error::NoSuchColumn)
    }

    pub fn column_positions(&self, names: &[String]) -> Result<Vec<usize>> {
        let positions = names
            .iter()
            .map(|n| self.column_position(n))
            .collect::<Result<Vec<_>>>()?;
        if has_duplicates(&positions) {
            Err(Error::Columns)
        } else {
            Ok(positions)
        }
    }

    /// The name of the index that `UNIQUE` makes on a column.
    pub fn implicit_index_name(&self, column: usize) -> String {
        format!("{}_{}", self.name, self.columns[column].name)
    }

    pub fn decode(&self, rowid: i64, row: &[u8], out: &mut [Value]) -> Result<()> {
        record::decode_row(row, self.columns.iter().map(|c| c.ty), out)?;
        if let Some(column) = self.rowid_column {
            out[column] = Value::Integer(rowid);
        }
        Ok(())
    }
}

fn has_duplicates<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .any(|(i, item)| items[..i].contains(item))
}

/// Every table, and which table each index belongs to.
#[derive(Default)]
pub struct Schema {
    tables: HashMap<String, Rc<Table>>,
    index_tables: HashMap<String, String>,
}

impl Schema {
    /// Reads the catalog.
    pub fn load(pager: &Pager) -> Result<Schema> {
        let mut schema = Schema::default();
        let mut values = vec![Value::Null; CATALOG_TYPES.len()];
        btree::for_each_row(pager, pager.catalog_root(), |rowid, row| {
            record::decode_row(row, CATALOG_TYPES.into_iter(), &mut values)?;
            schema.load_entry(pager, rowid, &values)
        })?;
        Ok(schema)
    }

    fn load_entry(&mut self, pager: &Pager, rowid: i64, values: &[Value]) -> Result<()> {
        let [Value::Integer(kind), Value::Text(name), Value::Text(table_name), Value::Integer(root), Value::Text(definition)] =
            values
        else {
            return Err(Error::Corrupt);
        };
        let root = u32::try_from(*root).map_err(|_| Error::Corrupt)?;
        if root == 0 || root >= pager.page_count() {
            return Err(Error::Corrupt);
        }
        if *kind == KIND_TABLE {
            let Ok(Statement::CreateTable { columns, .. }) = parser::parse(definition) else {
                return Err(Error::Corrupt);
            };
            let (table, _) = Table::from_definition(name, columns).map_err(|_| Error::Corrupt)?;
            self.add_table(Table {
                root,
                catalog_rowid: rowid,
                ..table
            });
            return Ok(());
        }
        let table = self.table(table_name).map_err(|_| Error::Corrupt)?;
        let (columns, unique) = if definition.is_empty() {
            let column = (0..table.columns.len())
                .find(|&column| table.implicit_index_name(column) == **name)
                .ok_or(Error::Corrupt)?;
            (vec![column], true)
        } else {
            let Ok(Statement::CreateIndex { index, .. }) = parser::parse(definition) else {
                return Err(Error::Corrupt);
            };
            let columns = table
                .column_positions(&index.columns)
                .map_err(|_| Error::Corrupt)?;
            (columns, index.unique)
        };
        let index = Index {
            name: name.to_string(),
            columns,
            unique,
            root,
            catalog_rowid: rowid,
        };
        self.add_index(table_name, index);
        Ok(())
    }

    pub fn table(&self, name: &str) -> Result<Rc<Table>> {
        self.tables.get(name).cloned().ok_or(Error::NoSuchTable)
    }

    pub fn tables(&self) -> impl Iterator<Item = &Rc<Table>> {
        self.tables.values()
    }

    pub fn table_of_index(&self, index: &str) -> Result<Rc<Table>> {
        self.index_tables
            .get(index)
            .map(|t| self.tables[t].clone())
            .ok_or(Error::NoSuchIndex)
    }

    /// Tables and indexes share their names.
    pub fn check_unused(&self, name: &str) -> Result<()> {
        if self.tables.contains_key(name) || self.index_tables.contains_key(name) {
            Err(Error::AlreadyExists)
        } else {
            Ok(())
        }
    }

    pub fn add_table(&mut self, table: Table) {
        self.tables.insert(table.name.clone(), Rc::new(table));
    }

    pub fn add_index(&mut self, table: &str, index: Index) {
        self.index_tables
            .insert(index.name.clone(), table.to_string());
        if let Some(table) = self.tables.get_mut(table) {
            Rc::make_mut(table).indexes.push(index);
        }
    }

    pub fn remove_table(&mut self, name: &str) {
        self.tables.remove(name);
        self.index_tables.retain(|_, table| table != name);
    }

    pub fn remove_index(&mut self, name: &str) {
        if let Some(table) = self.index_tables.remove(name) {
            if let Some(table) = self.tables.get_mut(&table) {
                Rc::make_mut(table)
                    .indexes
                    .retain(|index| index.name != name);
            }
        }
    }
}

/// Adds a catalog entry for a table and returns its rowid.
pub fn store_table(pager: &mut Pager, name: &str, root: u32, definition: &str) -> Result<i64> {
    store(pager, KIND_TABLE, name, name, root, definition)
}

/// Adds a catalog entry for an index and returns its rowid.
pub fn store_index(
    pager: &mut Pager,
    name: &str,
    table: &str,
    root: u32,
    definition: &str,
) -> Result<i64> {
    store(pager, KIND_INDEX, name, table, root, definition)
}

fn store(
    pager: &mut Pager,
    kind: i64,
    name: &str,
    table: &str,
    root: u32,
    definition: &str,
) -> Result<i64> {
    let row = record::encode_row(
        &[
            Value::Integer(kind),
            Value::text(name),
            Value::text(table),
            Value::Integer(root as i64),
            Value::text(definition),
        ],
        None,
    )?;
    let rowid = pager.next_catalog_rowid();
    let root = pager.catalog_root();
    btree::insert_row(pager, root, rowid, &row);
    Ok(rowid)
}

pub fn remove_entry(pager: &mut Pager, rowid: i64) {
    let root = pager.catalog_root();
    btree::delete(pager, root, Key::Rowid(rowid));
}
