//! Runs the statements of a script.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::ast::{FieldDef, Pipeline, Statement};
use crate::csv::{read_csv, write_csv};
use crate::csv_batch::PADDING;
use crate::error::{Error, Result};
use crate::exec::{compact, run, Counters};
use crate::lexer::Lexer;
use crate::parser::parse_statement;
use crate::plan::{find_table, has_field, plan, TableRef, Tables};
use crate::storage::{write_file, write_table, StoredTable};
use crate::value::{Field, Schema, Table, Type};

const DEFAULT_GROUP_ROWS: i64 = 65_536;

pub struct Session {
    dir: PathBuf,
    tables: Tables,
    counters: Counters,
    /// The records that the last `read` rejected.
    pub last_rejected: usize,
}

impl Session {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Session {
            dir: dir.into(),
            tables: Tables::new(),
            counters: Counters::default(),
            last_rejected: 0,
        }
    }

    /// Runs a script and gives all that it prints.
    pub fn run_script(&mut self, script: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut lexer = Lexer::new(script);
        while let Some(tokens) = lexer.next_statement() {
            let result = tokens
                .and_then(parse_statement)
                .and_then(|s| self.run_statement(s));
            match result {
                Ok(output) => out.extend_from_slice(&output),
                Err(error) => out.extend_from_slice(format!("error: {error}\n").as_bytes()),
            }
        }
        out
    }

    fn run_statement(&mut self, statement: Statement) -> Result<Vec<u8>> {
        match statement {
            Statement::Read {
                file,
                fields,
                table,
            } => {
                let schema = read_schema(&fields)?;
                let required: Vec<bool> = fields.iter().map(|field| field.required).collect();
                let bytes = read_file(&self.dir.join(file), PADDING)?;
                let (data, rejected) = read_csv(bytes, schema, &required)?;
                let output = format!("rows={} rejected={rejected}\n", data.rows);
                self.last_rejected = rejected;
                self.tables.insert(table, TableRef::Memory(Rc::new(data)));
                Ok(output.into_bytes())
            }
            Statement::Write { table, file, group } => {
                let table = find_table(&self.tables, &table)?;
                let group_rows = usize::try_from(group.unwrap_or(DEFAULT_GROUP_ROWS))
                    .ok()
                    .filter(|&rows| rows > 0)
                    .ok_or(Error::Type)?;
                if table.schema().iter().any(|field| field.ty == Type::Float) {
                    return Err(Error::Type);
                }
                let path = self.dir.join(file);
                let written = match table {
                    TableRef::Memory(table) => write_table(table, &path, group_rows)?,
                    TableRef::Stored(stored) => {
                        let columns = stored.read_all()?;
                        let schema = stored.schema.clone();
                        let table = Table {
                            schema,
                            columns,
                            rows: stored.rows(),
                        };
                        write_table(&table, &path, group_rows)?
                    }
                };
                Ok(format!("bytes={} groups={}\n", written.bytes, written.groups).into_bytes())
            }
            Statement::Open { file, table } => {
                let stored = StoredTable::open(self.dir.join(file))?;
                let output = rows_line(stored.rows());
                self.tables.insert(table, TableRef::Stored(Rc::new(stored)));
                Ok(output)
            }
            Statement::Let { table, pipeline } => {
                let result = compact(self.run_pipeline(&pipeline)?);
                let output = rows_line(result.rows);
                self.tables.insert(table, TableRef::Memory(Rc::new(result)));
                Ok(output)
            }
            Statement::Show(pipeline) => {
                let mut output = Vec::new();
                write_csv(&self.run_pipeline(&pipeline)?, &mut output);
                Ok(output)
            }
            Statement::Save { pipeline, file } => {
                let result = self.run_pipeline(&pipeline)?;
                let mut text = Vec::new();
                write_csv(&result, &mut text);
                write_file(&self.dir.join(file), &text)?;
                Ok(rows_line(result.rows))
            }
            Statement::Stats(table) => Ok(stats(find_table(&self.tables, &table)?).into_bytes()),
            Statement::Counters => {
                let Counters {
                    groups_read,
                    groups_skipped,
                    chunks_read,
                } = self.counters;
                Ok(format!(
                    "groups_read={groups_read} groups_skipped={groups_skipped} \
                     chunks_read={chunks_read}\n"
                )
                .into_bytes())
            }
        }
    }

    fn run_pipeline(&mut self, pipeline: &Pipeline) -> Result<Table> {
        run(plan(pipeline, &self.tables)?, &mut self.counters)
    }
}

/// Reads a file to a buffer that has room for some more bytes.
fn read_file(path: &Path, room: usize) -> Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::with_capacity(file.metadata()?.len() as usize + room);
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn rows_line(rows: usize) -> Vec<u8> {
    format!("rows={rows}\n").into_bytes()
}

fn read_schema(fields: &[FieldDef]) -> Result<Schema> {
    let mut schema = Schema::with_capacity(fields.len());
    for FieldDef {
        name, type_name, ..
    } in fields
    {
        let ty = match type_name.as_str() {
            "int" => Type::Int,
            "dec" => Type::Dec,
            "date" => Type::Date,
            "bool" => Type::Bool,
            "str" => Type::Str,
            _ => return Err(Error::Type),
        };
        if has_field(&schema, name) {
            return Err(Error::Duplicate);
        }
        schema.push(Field {
            name: name.clone(),
            ty,
        });
    }
    Ok(schema)
}

fn stats(table: &TableRef) -> String {
    let mut lines = String::new();
    match table {
        TableRef::Memory(table) => {
            for (field, column) in table.schema.iter().zip(&table.columns) {
                let nulls = column.null_count(table.rows);
                lines += &format!("{} {} nulls={nulls}\n", field.name, field.ty.name());
            }
        }
        TableRef::Stored(table) => {
            for (index, field) in table.schema.iter().enumerate() {
                let chunks = || table.groups.iter().map(|group| &group.chunks[index]);
                let nulls: u64 = chunks().map(|chunk| u64::from(chunk.nulls)).sum();
                let stored: u64 = chunks().map(|chunk| u64::from(chunk.stored_len)).sum();
                let raw: u64 = chunks().map(|chunk| u64::from(chunk.body_len)).sum();
                let mut codes: Vec<u8> = chunks().map(|chunk| chunk.encoding).collect();
                codes.sort_unstable();
                codes.dedup();
                let codes: Vec<String> = codes.iter().map(u8::to_string).collect();
                let encodings = if codes.is_empty() {
                    "-".to_string()
                } else {
                    codes.join(",")
                };
                lines += &format!(
                    "{} {} nulls={nulls} stored={stored} raw={raw} encodings={encodings}\n",
                    field.name,
                    field.ty.name()
                );
            }
        }
    }
    lines
}
