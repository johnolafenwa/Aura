//! Keys of entities and events: they are found by hashing, and rows are put in
//! order by key and time.

use crate::column::{Column, Data};
use crate::value::{Type, Value};
use std::collections::HashMap;

/// Gives each different key a number, from 0 in the order in which they come.
pub enum KeyIndex {
    Numbers(HashMap<i64, usize>),
    Texts(HashMap<String, usize>),
}

impl KeyIndex {
    pub fn new(kind: Type) -> Self {
        match kind {
            Type::Str => KeyIndex::Texts(HashMap::new()),
            _ => KeyIndex::Numbers(HashMap::new()),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            KeyIndex::Numbers(numbers) => numbers.len(),
            KeyIndex::Texts(texts) => texts.len(),
        }
    }

    fn add_number(&mut self, key: i64) -> usize {
        let next = self.len();
        match self {
            KeyIndex::Numbers(numbers) => *numbers.entry(key).or_insert(next),
            KeyIndex::Texts(_) => panic!("a number among texts"),
        }
    }

    fn add_text(&mut self, key: &str) -> usize {
        let next = self.len();
        match self {
            KeyIndex::Texts(texts) => match texts.get(key) {
                Some(&number) => number,
                None => {
                    texts.insert(key.to_string(), next);
                    next
                }
            },
            KeyIndex::Numbers(_) => panic!("a text among numbers"),
        }
    }

    /// Adds a key, and tells if it is a new one.
    pub fn insert(&mut self, key: &Value) -> bool {
        let before = self.len();
        match key {
            Value::Number(key) => self.add_number(*key),
            Value::Text(key) => self.add_text(key),
        };
        self.len() > before
    }

    /// Adds the keys of a column, and gives the number of each.
    pub fn add_column(&mut self, column: &Column) -> Vec<usize> {
        match &column.data {
            Data::Numbers(keys) => keys.iter().map(|&key| self.add_number(key)).collect(),
            Data::Texts(keys) => keys.iter().map(|key| self.add_text(key)).collect(),
        }
    }

    /// The number of the key in one row of a column, when it is known.
    pub fn find(&self, column: &Column, row: usize) -> Option<usize> {
        match (self, &column.data) {
            (KeyIndex::Numbers(numbers), Data::Numbers(keys)) => numbers.get(&keys[row]).copied(),
            (KeyIndex::Texts(texts), Data::Texts(keys)) => texts.get(&keys[row]).copied(),
            _ => None,
        }
    }
}

/// The rows of a table by key and then by time.
pub struct Ordered {
    pub rows: Vec<usize>,
    /// The rows of key `k`, in ascending order of the keys, are those from `starts[k]`
    /// up to `starts[k + 1]`.
    pub starts: Vec<usize>,
}

/// The rows of a column in the order of its values.
fn sorted_rows(keys: &Column) -> Vec<usize> {
    let mut rows: Vec<usize> = (0..keys.len()).collect();
    match &keys.data {
        Data::Numbers(numbers) => rows.sort_by_key(|&row| numbers[row]),
        Data::Texts(texts) => rows.sort_by(|&a, &b| texts[a].cmp(&texts[b])),
    }
    rows
}

/// Orders rows by key and time. Rows with the same of both stay in their order.
pub fn order_by_key(keys: &Column, times: &[i64]) -> Ordered {
    let mut index = KeyIndex::new(keys.kind);
    let numbers = index.add_column(keys);
    // The row in which each key came first stands for the key.
    let mut firsts = Vec::with_capacity(index.len());
    for (row, &number) in numbers.iter().enumerate() {
        if number == firsts.len() {
            firsts.push(row);
        }
    }
    let mut ranks = vec![0; firsts.len()];
    for (rank, number) in sorted_rows(&keys.take(&firsts)).into_iter().enumerate() {
        ranks[number] = rank;
    }

    // First by time, and then a counting sort by key, which keeps that order.
    let mut by_time: Vec<usize> = (0..times.len()).collect();
    by_time.sort_by_key(|&row| times[row]);
    let mut starts = vec![0; firsts.len() + 1];
    for &number in &numbers {
        starts[ranks[number] + 1] += 1;
    }
    for rank in 0..firsts.len() {
        starts[rank + 1] += starts[rank];
    }
    let mut next = starts.clone();
    let mut rows = vec![0; times.len()];
    for row in by_time {
        let place = &mut next[ranks[numbers[row]]];
        rows[*place] = row;
        *place += 1;
    }
    Ordered { rows, starts }
}
