//! Numbers the different values of columns, so that rows are grouped, joined
//! and made distinct by one number a row.

use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use crate::value::Column;

/// Each row's group. Groups are numbered in the order of their first rows.
pub struct Groups {
    pub group_of: Vec<usize>,
    pub first_rows: Vec<usize>,
}

impl Groups {
    /// One group with every row. It is there without rows too.
    fn single(rows: usize) -> Groups {
        Groups {
            group_of: vec![0; rows],
            first_rows: vec![0],
        }
    }

    fn of_keys<K: Hash + Eq>(keys: impl Iterator<Item = K>) -> Groups {
        let mut numbers = HashMap::new();
        let mut groups = Groups {
            group_of: Vec::new(),
            first_rows: Vec::new(),
        };
        for (row, key) in keys.enumerate() {
            let number = *numbers.entry(key).or_insert_with(|| {
                groups.first_rows.push(row);
                groups.first_rows.len() - 1
            });
            groups.group_of.push(number);
        }
        groups
    }

    /// Groups the rows by the value of one column. A null is a value.
    pub fn of_column(column: &Column) -> Groups {
        match column {
            Column::Int(v) => Groups::of_keys(v.iter()),
            Column::Bool(v) => Groups::of_keys(v.iter()),
            Column::Str(v) => Groups::of_keys(v.iter()),
            // 0.0 and -0.0 are equal, so they must have the same bits.
            Column::Float(v) => Groups::of_keys(v.iter().map(|v| v.map(|v| (v + 0.0).to_bits()))),
            Column::Unread => unreachable!("the plan reads every column that a stage uses"),
        }
    }

    /// Groups the rows that are together in both.
    pub fn combined(&self, other: &Groups) -> Groups {
        let width = other.first_rows.len();
        let pairs = self.group_of.iter().zip(&other.group_of);
        Groups::of_keys(pairs.map(|(a, b)| a * width + b))
    }

    /// Groups the rows by the columns `keys`. Without keys all are together.
    pub fn of_rows(columns: &[Rc<Column>], keys: &[usize], rows: usize) -> Groups {
        keys.iter()
            .map(|&key| Groups::of_column(&columns[key]))
            .reduce(|groups, more| groups.combined(&more))
            .unwrap_or_else(|| Groups::single(rows))
    }
}
