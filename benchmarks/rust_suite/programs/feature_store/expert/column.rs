//! Tables in memory. All columns hold numbers, those of texts the numbers of `texts`.

use crate::texts;
use crate::value::{Type, Value};
use multiversion::multiversion;

/// Stands for no row in a list of rows.
pub const NO_ROW: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub struct Column {
    pub kind: Type,
    /// A null has 0 here.
    pub numbers: Vec<i64>,
    /// Which rows are not null, or `None` when no row is null.
    pub valid: Option<Vec<bool>>,
}

/// The name and type of each column of a table.
pub type Schema = Vec<(String, Type)>;

/// The number that stands for a value in a column.
pub fn number_of(value: &Value) -> i64 {
    match value {
        Value::Number(number) => *number,
        Value::Text(text) => texts::number(text),
    }
}

/// Adds the numbers of some rows.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx512cd+avx2+bmi1+bmi2+lzcnt",
    "x86_64+avx2+bmi1+bmi2+lzcnt"
))]
pub fn gather(numbers: &[i64], rows: &[u32], out: &mut Vec<i64>) {
    let largest = rows.iter().copied().fold(0, u32::max);
    assert!(rows.is_empty() || (largest as usize) < numbers.len());
    // SAFETY: no row is behind the largest one.
    out.extend(
        rows.iter()
            .map(|&row| unsafe { *numbers.get_unchecked(row as usize) }),
    );
}

/// The numbers of some rows.
pub fn take(numbers: &[i64], rows: &[u32]) -> Vec<i64> {
    let mut taken = Vec::new();
    gather(numbers, rows, &mut taken);
    taken
}

impl Column {
    pub fn new(kind: Type) -> Self {
        Self::from_numbers(kind, Vec::new())
    }

    pub fn from_numbers(kind: Type, numbers: Vec<i64>) -> Self {
        Column {
            kind,
            numbers,
            valid: None,
        }
    }

    /// A column with flags that may all be true.
    pub fn with_flags(kind: Type, numbers: Vec<i64>, valid: Vec<bool>) -> Self {
        let valid = valid.contains(&false).then_some(valid);
        Column {
            kind,
            numbers,
            valid,
        }
    }

    #[inline(always)]
    pub fn from_options(kind: Type, values: impl Iterator<Item = Option<i64>>) -> Self {
        let (numbers, valid) = values
            .map(|value| (value.unwrap_or(0), value.is_some()))
            .unzip();
        Self::with_flags(kind, numbers, valid)
    }

    pub fn repeat(kind: Type, value: Option<i64>, rows: usize) -> Self {
        Column {
            kind,
            numbers: vec![value.unwrap_or(0); rows],
            valid: value.is_none().then(|| vec![false; rows]),
        }
    }

    pub fn len(&self) -> usize {
        self.numbers.len()
    }

    #[inline]
    pub fn is_valid(&self, row: usize) -> bool {
        self.valid.as_ref().is_none_or(|valid| valid[row])
    }

    pub fn push(&mut self, value: Option<i64>) {
        match (&mut self.valid, value) {
            (None, None) => self.valid = Some(vec![true; self.numbers.len()]),
            (Some(valid), Some(_)) => valid.push(true),
            _ => {}
        }
        if let (Some(valid), None) = (&mut self.valid, value) {
            valid.push(false);
        }
        self.numbers.push(value.unwrap_or(0));
    }

    /// The rows from a place on.
    pub fn slice_from(&self, start: usize) -> Column {
        Column {
            kind: self.kind,
            numbers: self.numbers[start..].to_vec(),
            valid: self.valid.as_ref().map(|valid| valid[start..].to_vec()),
        }
    }

    pub fn take(&self, rows: &[u32]) -> Column {
        let valid = self.valid.as_ref();
        Column {
            kind: self.kind,
            numbers: take(&self.numbers, rows),
            valid: valid.map(|valid| rows.iter().map(|&row| valid[row as usize]).collect()),
        }
    }

    pub fn append(&mut self, other: &Column) {
        if self.valid.is_some() || other.valid.is_some() {
            let start = self.len();
            let valid = self.valid.get_or_insert_with(|| vec![true; start]);
            match &other.valid {
                Some(more) => valid.extend(more),
                None => valid.resize(start + other.len(), true),
            }
        }
        self.numbers.extend_from_slice(&other.numbers);
    }

    /// Takes the value of each row, and the default where there is no row or a null.
    pub fn take_or(&self, rows: &[u32], default: Option<i64>) -> Column {
        let other = default.unwrap_or(0);
        let found = |row: u32| row != NO_ROW && self.is_valid(row as usize);
        let numbers = match &self.valid {
            // A row that is not there is behind the end of the column.
            None => {
                let numbers = rows.iter().map(|&row| self.numbers.get(row as usize));
                numbers.map(|number| *number.unwrap_or(&other)).collect()
            }
            Some(_) => {
                let numbers = rows.iter().map(|&row| match found(row) {
                    true => self.numbers[row as usize],
                    false => other,
                });
                numbers.collect()
            }
        };
        match default {
            Some(_) => Column::from_numbers(self.kind, numbers),
            None => {
                let valid = rows.iter().map(|&row| found(row)).collect();
                Column::with_flags(self.kind, numbers, valid)
            }
        }
    }

    /// Puts the default in the place of each null.
    pub fn fill_nulls(&mut self, default: Option<i64>) {
        let Some(default) = default else { return };
        if let Some(valid) = self.valid.take() {
            for (number, valid) in self.numbers.iter_mut().zip(valid) {
                if !valid {
                    *number = default;
                }
            }
        }
    }
}
