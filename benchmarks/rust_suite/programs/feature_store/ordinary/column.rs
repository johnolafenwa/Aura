//! Tables in memory: columns as vectors, each with a vector of flags for the nulls.

use crate::value::{Type, Value};

#[derive(Clone, Debug)]
pub enum Data {
    Numbers(Vec<i64>),
    Texts(Vec<String>),
}

/// Where a value is null its flag is false, and the data holds 0 or an empty text.
#[derive(Clone, Debug)]
pub struct Column {
    pub kind: Type,
    pub valid: Vec<bool>,
    pub data: Data,
}

impl Column {
    pub fn new(kind: Type) -> Self {
        Self::with_capacity(kind, 0)
    }

    pub fn with_capacity(kind: Type, rows: usize) -> Self {
        let data = match kind {
            Type::Str => Data::Texts(Vec::with_capacity(rows)),
            _ => Data::Numbers(Vec::with_capacity(rows)),
        };
        Column {
            kind,
            valid: Vec::with_capacity(rows),
            data,
        }
    }

    pub fn from_numbers(kind: Type, numbers: Vec<i64>) -> Self {
        Column {
            kind,
            valid: vec![true; numbers.len()],
            data: Data::Numbers(numbers),
        }
    }

    pub fn from_options(kind: Type, numbers: impl Iterator<Item = Option<i64>>) -> Self {
        let (valid, numbers) = numbers
            .map(|number| (number.is_some(), number.unwrap_or(0)))
            .unzip();
        Column {
            kind,
            valid,
            data: Data::Numbers(numbers),
        }
    }

    pub fn repeat(kind: Type, value: Option<&Value>, rows: usize) -> Self {
        let data = match (kind, value) {
            (Type::Str, Some(Value::Text(text))) => Data::Texts(vec![text.clone(); rows]),
            (Type::Str, _) => Data::Texts(vec![String::new(); rows]),
            (_, Some(Value::Number(number))) => Data::Numbers(vec![*number; rows]),
            _ => Data::Numbers(vec![0; rows]),
        };
        Column {
            kind,
            valid: vec![value.is_some(); rows],
            data,
        }
    }

    pub fn len(&self) -> usize {
        self.valid.len()
    }

    /// The numbers of a column of any type but `str`.
    pub fn numbers(&self) -> &[i64] {
        match &self.data {
            Data::Numbers(numbers) => numbers,
            Data::Texts(_) => panic!("a text column has no numbers"),
        }
    }

    pub fn texts(&self) -> &[String] {
        match &self.data {
            Data::Texts(texts) => texts,
            Data::Numbers(_) => panic!("a number column has no texts"),
        }
    }

    pub fn number(&self, row: usize) -> Option<i64> {
        self.valid[row].then(|| self.numbers()[row])
    }

    pub fn value(&self, row: usize) -> Option<Value> {
        self.valid[row].then(|| match &self.data {
            Data::Numbers(numbers) => Value::Number(numbers[row]),
            Data::Texts(texts) => Value::Text(texts[row].clone()),
        })
    }

    pub fn push(&mut self, value: Option<Value>) {
        self.valid.push(value.is_some());
        match (&mut self.data, value) {
            (Data::Numbers(numbers), Some(Value::Number(number))) => numbers.push(number),
            (Data::Numbers(numbers), _) => numbers.push(0),
            (Data::Texts(texts), Some(Value::Text(text))) => texts.push(text),
            (Data::Texts(texts), _) => texts.push(String::new()),
        }
    }

    /// Adds the given rows of another column of the same type.
    pub fn extend_from_rows(&mut self, other: &Column, rows: &[usize]) {
        self.valid.extend(rows.iter().map(|&row| other.valid[row]));
        match (&mut self.data, &other.data) {
            (Data::Numbers(numbers), Data::Numbers(from)) => {
                numbers.extend(rows.iter().map(|&row| from[row]));
            }
            (Data::Texts(texts), Data::Texts(from)) => {
                texts.extend(rows.iter().map(|&row| from[row].clone()));
            }
            _ => panic!("columns of different types"),
        }
    }

    pub fn append(&mut self, mut other: Column) {
        self.valid.append(&mut other.valid);
        match (&mut self.data, &mut other.data) {
            (Data::Numbers(numbers), Data::Numbers(from)) => numbers.append(from),
            (Data::Texts(texts), Data::Texts(from)) => texts.append(from),
            _ => panic!("columns of different types"),
        }
    }

    pub fn take(&self, rows: &[usize]) -> Column {
        let mut taken = Column::with_capacity(self.kind, rows.len());
        taken.extend_from_rows(self, rows);
        taken
    }

    /// Takes a value from each given row, and a null where there is no row.
    pub fn take_found(&self, rows: &[Option<usize>]) -> Column {
        let valid = rows
            .iter()
            .map(|row| row.is_some_and(|row| self.valid[row]));
        let data = match &self.data {
            Data::Numbers(numbers) => {
                let found = rows.iter().map(|row| row.map_or(0, |row| numbers[row]));
                Data::Numbers(found.collect())
            }
            Data::Texts(texts) => {
                let found = rows
                    .iter()
                    .map(|row| row.map_or_else(String::new, |row| texts[row].clone()));
                Data::Texts(found.collect())
            }
        };
        Column {
            kind: self.kind,
            valid: valid.collect(),
            data,
        }
    }

    /// Puts the default in the place of each null.
    pub fn fill_nulls(&mut self, default: Option<&Value>) {
        let Some(default) = default else { return };
        match (&mut self.data, default) {
            (Data::Numbers(numbers), Value::Number(default)) => {
                for (number, valid) in numbers.iter_mut().zip(&mut self.valid) {
                    if !*valid {
                        *number = *default;
                        *valid = true;
                    }
                }
            }
            (Data::Texts(texts), Value::Text(default)) => {
                for (text, valid) in texts.iter_mut().zip(&mut self.valid) {
                    if !*valid {
                        text.clone_from(default);
                        *valid = true;
                    }
                }
            }
            _ => panic!("a default of another type"),
        }
    }
}

/// The name and type of each column of a table.
pub type Schema = Vec<(String, Type)>;

#[derive(Clone, Debug)]
pub struct Table {
    pub names: Vec<String>,
    pub columns: Vec<Column>,
}

impl Table {
    pub fn new(schema: &[(String, Type)]) -> Self {
        Table {
            names: schema.iter().map(|(name, _)| name.clone()).collect(),
            columns: schema.iter().map(|&(_, kind)| Column::new(kind)).collect(),
        }
    }

    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, Column::len)
    }

    pub fn take(&self, rows: &[usize]) -> Table {
        Table {
            names: self.names.clone(),
            columns: self
                .columns
                .iter()
                .map(|column| column.take(rows))
                .collect(),
        }
    }

    pub fn append(&mut self, other: Table) {
        for (column, more) in self.columns.iter_mut().zip(other.columns) {
            column.append(more);
        }
    }
}
