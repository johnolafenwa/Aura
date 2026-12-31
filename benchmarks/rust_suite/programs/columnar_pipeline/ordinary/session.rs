//! Runs the statements of a script.

use std::fmt::Write;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use crate::ast::{FieldDef, Pipeline, Statement};
use crate::csv::{read_csv, write_csv};
use crate::error::{Error, Result};
use crate::exec::{run, stored_batch, Counters};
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
    pub fn run_script(&mut self, script: &str) -> String {
        let mut out = String::new();
        let mut lexer = Lexer::new(script);
        while let Some(tokens) = lexer.next_statement() {
            let result = tokens
                .and_then(parse_statement)
                .and_then(|s| self.run_statement(s));
            match result {
                Ok(output) => out.push_str(&output),
                Err(error) => writeln!(out, "error: {error}").expect("a String takes any text"),
            }
        }
        out
    }

    fn run_statement(&mut self, statement: Statement) -> Result<String> {
        match statement {
            Statement::Read {
                file,
                fields,
                table,
            } => {
                let schema = read_schema(&fields)?;
                let required: Vec<bool> = fields.iter().map(|field| field.required).collect();
                let text = fs::read_to_string(self.dir.join(file))?;
                let (data, rejected) = read_csv(&text, schema, &required);
                let output = format!("rows={} rejected={rejected}\n", data.rows);
                self.last_rejected = rejected;
                self.tables.insert(table, TableRef::Memory(Rc::new(data)));
                Ok(output)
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
                        let batch = stored_batch(stored)?;
                        let schema = stored.schema.clone();
                        let table = Table {
                            schema,
                            columns: batch.columns,
                            rows: batch.rows,
                        };
                        write_table(&table, &path, group_rows)?
                    }
                };
                Ok(format!(
                    "bytes={} groups={}\n",
                    written.bytes, written.groups
                ))
            }
            Statement::Open { file, table } => {
                let stored = StoredTable::open(self.dir.join(file))?;
                let output = rows_line(stored.rows());
                self.tables.insert(table, TableRef::Stored(Rc::new(stored)));
                Ok(output)
            }
            Statement::Let { table, pipeline } => {
                let result = self.run_pipeline(&pipeline)?;
                let output = rows_line(result.rows);
                self.tables.insert(table, TableRef::Memory(Rc::new(result)));
                Ok(output)
            }
            Statement::Show(pipeline) => {
                let mut output = String::new();
                write_csv(&self.run_pipeline(&pipeline)?, &mut output);
                Ok(output)
            }
            Statement::Save { pipeline, file } => {
                let result = self.run_pipeline(&pipeline)?;
                let mut text = String::new();
                write_csv(&result, &mut text);
                write_file(&self.dir.join(file), text.as_bytes())?;
                Ok(rows_line(result.rows))
            }
            Statement::Stats(table) => Ok(stats(find_table(&self.tables, &table)?)),
            Statement::Counters => {
                let Counters {
                    groups_read,
                    groups_skipped,
                    chunks_read,
                } = self.counters;
                Ok(format!(
                    "groups_read={groups_read} groups_skipped={groups_skipped} \
                     chunks_read={chunks_read}\n"
                ))
            }
        }
    }

    fn run_pipeline(&mut self, pipeline: &Pipeline) -> Result<Table> {
        run(plan(pipeline, &self.tables)?, &mut self.counters)
    }
}

fn rows_line(rows: usize) -> String {
    format!("rows={rows}\n")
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
                let nulls = column.null_count();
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
