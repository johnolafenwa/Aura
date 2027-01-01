//! The functions over the events in a window.

use crate::column::Column;
use crate::evaluate;
use crate::events::Events;
use crate::keys::KeyIndex;
use crate::registry::{Aggregate, Body, Feature, View};
use crate::rows::Rows;
use crate::value::{self, Type, Value};
use std::collections::VecDeque;

/// An aggregate over a window that moves. Events enter and leave it in their order.
trait Running {
    fn add(&mut self, event: usize);
    fn drop(&mut self, event: usize);
    fn result(&self) -> Option<Value>;
}

/// Moves a window over the events from row to row. Neither end of it ever moves back,
/// so every event enters once and leaves once.
fn run(rows: &Rows, window: i64, kind: Type, mut running: impl Running) -> Column {
    let place = rows.windows.iter().position(|&other| other == window);
    let starts = &rows.starts[place.expect("the rows have all windows")];
    let mut column = Column::with_capacity(kind, rows.times.len());
    let (mut head, mut tail) = (0, 0);
    for (&start, &end) in starts.iter().zip(&rows.ends) {
        while head < end {
            running.add(head);
            head += 1;
        }
        while tail < start {
            running.drop(tail);
            tail += 1;
        }
        column.push(running.result());
    }
    column
}

struct Count<'a> {
    valid: Option<&'a [bool]>,
    count: i64,
}

impl Count<'_> {
    fn counts(&self, event: usize) -> bool {
        self.valid.is_none_or(|valid| valid[event])
    }
}

impl Running for Count<'_> {
    fn add(&mut self, event: usize) {
        self.count += i64::from(self.counts(event));
    }

    fn drop(&mut self, event: usize) {
        self.count -= i64::from(self.counts(event));
    }

    fn result(&self) -> Option<Value> {
        Some(Value::Number(self.count))
    }
}

struct Distinct<'a> {
    valid: &'a [bool],
    /// The number of each event's value.
    numbers: Vec<usize>,
    /// How often each value is in the window.
    uses: Vec<usize>,
    different: i64,
}

impl Running for Distinct<'_> {
    fn add(&mut self, event: usize) {
        if self.valid[event] {
            let uses = &mut self.uses[self.numbers[event]];
            self.different += i64::from(*uses == 0);
            *uses += 1;
        }
    }

    fn drop(&mut self, event: usize) {
        if self.valid[event] {
            let uses = &mut self.uses[self.numbers[event]];
            *uses -= 1;
            self.different -= i64::from(*uses == 0);
        }
    }

    fn result(&self) -> Option<Value> {
        Some(Value::Number(self.different))
    }
}

/// The sum of a window, or with `mean` its mean.
struct Sum<'a> {
    column: &'a Column,
    mean: bool,
    sum: i64,
    count: i64,
}

impl Running for Sum<'_> {
    fn add(&mut self, event: usize) {
        if let Some(number) = self.column.number(event) {
            self.sum += number;
            self.count += 1;
        }
    }

    fn drop(&mut self, event: usize) {
        if let Some(number) = self.column.number(event) {
            self.sum -= number;
            self.count -= 1;
        }
    }

    fn result(&self) -> Option<Value> {
        if self.count == 0 {
            return None;
        }
        let result = if self.mean {
            let unit = if self.column.kind == Type::Dec {
                10_000
            } else {
                1
            };
            value::real_of(self.sum as f64 / (self.count * unit) as f64)
        } else {
            value::within_limit(self.sum)
        };
        result.map(Value::Number)
    }
}

/// The least or largest number. The candidates are the events that are better than
/// all after them.
struct Extreme<'a> {
    column: &'a Column,
    largest: bool,
    candidates: VecDeque<(usize, i64)>,
}

impl Running for Extreme<'_> {
    fn add(&mut self, event: usize) {
        let Some(number) = self.column.number(event) else {
            return;
        };
        while let Some(&(_, last)) = self.candidates.back() {
            let better = if self.largest {
                last > number
            } else {
                last < number
            };
            if better {
                break;
            }
            self.candidates.pop_back();
        }
        self.candidates.push_back((event, number));
    }

    fn drop(&mut self, event: usize) {
        if self
            .candidates
            .front()
            .is_some_and(|&(first, _)| first == event)
        {
            self.candidates.pop_front();
        }
    }

    fn result(&self) -> Option<Value> {
        self.candidates
            .front()
            .map(|&(_, number)| Value::Number(number))
    }
}

/// The numbers of the window in ascending order.
struct Percentile<'a> {
    column: &'a Column,
    percent: usize,
    sorted: Vec<i64>,
}

impl Running for Percentile<'_> {
    fn add(&mut self, event: usize) {
        if let Some(number) = self.column.number(event) {
            let place = self.sorted.partition_point(|&other| other < number);
            self.sorted.insert(place, number);
        }
    }

    fn drop(&mut self, event: usize) {
        if let Some(number) = self.column.number(event) {
            let place = self.sorted.partition_point(|&other| other < number);
            self.sorted.remove(place);
        }
    }

    fn result(&self) -> Option<Value> {
        let place = (self.percent * self.sorted.len()).div_ceil(100);
        let number = self.sorted.get(place.checked_sub(1)?)?;
        Some(Value::Number(*number))
    }
}

struct Last<'a> {
    column: &'a Column,
    newest: Option<usize>,
}

impl Running for Last<'_> {
    fn add(&mut self, event: usize) {
        if self.column.valid[event] {
            self.newest = Some(event);
        }
    }

    fn drop(&mut self, event: usize) {
        if self.newest == Some(event) {
            self.newest = None;
        }
    }

    fn result(&self) -> Option<Value> {
        self.newest.and_then(|event| self.column.value(event))
    }
}

fn compute_feature(events: &Events, rows: &Rows, feature: &Feature, kind: Type) -> Column {
    let window = feature.window;
    let Some(field) = feature.field else {
        let count = Count {
            valid: None,
            count: 0,
        };
        return run(rows, window, kind, count);
    };
    let column = &events.columns[field];
    match feature.aggregate {
        Aggregate::Count => {
            let count = Count {
                valid: Some(&column.valid),
                count: 0,
            };
            run(rows, window, kind, count)
        }
        Aggregate::Distinct => {
            let mut index = KeyIndex::new(column.kind);
            let numbers = index.add_column(column);
            let distinct = Distinct {
                valid: &column.valid,
                numbers,
                uses: vec![0; index.len()],
                different: 0,
            };
            run(rows, window, kind, distinct)
        }
        Aggregate::Sum | Aggregate::Mean => {
            let sum = Sum {
                column,
                mean: feature.aggregate == Aggregate::Mean,
                sum: 0,
                count: 0,
            };
            run(rows, window, kind, sum)
        }
        Aggregate::Min | Aggregate::Max => {
            let extreme = Extreme {
                column,
                largest: feature.aggregate == Aggregate::Max,
                candidates: VecDeque::new(),
            };
            run(rows, window, kind, extreme)
        }
        Aggregate::Percentile(percent) => {
            let percentile = Percentile {
                column,
                percent: percent as usize,
                sorted: Vec::new(),
            };
            run(rows, window, kind, percentile)
        }
        Aggregate::Last => {
            let last = Last {
                column,
                newest: None,
            };
            run(rows, window, kind, last)
        }
    }
}

/// Computes the columns of the new rows: the entity, the time and the outputs.
pub fn compute_columns(events: &Events, rows: &Rows, view: &View) -> Vec<Column> {
    let mut columns = vec![
        events.columns[events.entity_column].take(&rows.entities),
        Column::from_numbers(Type::Time, rows.times.clone()),
    ];
    for output in &view.outputs {
        let mut column = match &output.body {
            Body::Feature(feature) => compute_feature(events, rows, feature, output.kind),
            Body::Derived(expr) => {
                let inputs: Vec<&Column> = columns[2..].iter().collect();
                evaluate::evaluate(expr, &inputs, rows.times.len()).into_owned()
            }
        };
        column.fill_nulls(output.default.as_ref());
        columns.push(column);
    }
    columns
}
