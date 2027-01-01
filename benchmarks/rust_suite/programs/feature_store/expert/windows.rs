//! The functions over the events in a window.

use crate::column::{number_of, Column, NO_ROW};
use crate::evaluate;
use crate::events::Events;
use crate::keys::{Ordered, Ranks};
use crate::registry::{Aggregate, Body, Feature, View};
use crate::rows::Rows;
use crate::sorting;
use crate::value::{self, Type};
use std::collections::VecDeque;

/// The events of each row in one window.
struct Window<'a> {
    starts: &'a [u32],
    ends: &'a [u32],
}

impl Window<'_> {
    fn ranges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let ranges = self.starts.iter().zip(self.ends);
        ranges.map(|(&start, &end)| (start as usize, end as usize))
    }

    /// Moves the window over the events from row to row. Neither end of it ever moves
    /// back, so an event enters at most once.
    #[inline(always)]
    fn slide<S>(
        &self,
        state: &mut S,
        mut add: impl FnMut(&mut S, usize),
        mut drop: impl FnMut(&mut S, usize),
        mut row: impl FnMut(&mut S, usize),
    ) {
        let (mut head, mut tail) = (0, 0);
        for (start, end) in self.ranges() {
            if head < start {
                // The events between are in no window.
                while tail < head {
                    drop(state, tail);
                    tail += 1;
                }
                (head, tail) = (start, start);
            }
            while head < end {
                add(state, head);
                head += 1;
            }
            while tail < start {
                drop(state, tail);
                tail += 1;
            }
            row(state, start);
        }
    }
}

/// The sums of a field over all events before each.
struct Sums {
    sums: Vec<i64>,
    /// The number of values before each event, or nothing when none is null.
    counts: Option<Vec<u32>>,
}

impl Sums {
    fn new(column: &Column) -> Self {
        // The sum of all events may go around, but the one of a window is right: a
        // source has at most 4 million events of at most 10^12.
        let mut sum = 0i64;
        let mut sums = Vec::with_capacity(column.len() + 1);
        sums.push(0);
        sums.extend(column.numbers.iter().map(|&number| {
            sum = sum.wrapping_add(number);
            sum
        }));
        Sums {
            sums,
            counts: column.valid.as_deref().map(count_valid),
        }
    }

    fn count(&self, start: usize, end: usize) -> i64 {
        match &self.counts {
            Some(counts) => i64::from(counts[end] - counts[start]),
            None => (end - start) as i64,
        }
    }
}

fn count_valid(valid: &[bool]) -> Vec<u32> {
    let mut count = 0;
    let mut counts = Vec::with_capacity(valid.len() + 1);
    counts.push(0);
    counts.extend(valid.iter().map(|&valid| {
        count += u32::from(valid);
        count
    }));
    counts
}

fn count(column: Option<&Column>, window: &Window) -> Vec<i64> {
    match column.and_then(|column| column.valid.as_deref()) {
        Some(valid) => {
            let counts = count_valid(valid);
            let ranges = window.ranges();
            ranges
                .map(|(start, end)| i64::from(counts[end] - counts[start]))
                .collect()
        }
        None => {
            let ranges = window.starts.iter().zip(window.ends);
            ranges
                .map(|(&start, &end)| i64::from(end - start))
                .collect()
        }
    }
}

fn distinct(column: &Column, window: &Window) -> Vec<i64> {
    // Small numbers, and so those of most texts, stand for themselves.
    let small = (column.numbers.len() as i64 * 4).max(1 << 16);
    let codes: Vec<u32> = if column
        .numbers
        .iter()
        .all(|number| (0..small).contains(number))
    {
        column.numbers.iter().map(|&number| number as u32).collect()
    } else {
        let ranks = Ranks::new(&column.numbers, Type::Int);
        let numbers = column.numbers.iter();
        numbers.map(|&number| ranks.rank(number)).collect()
    };
    let codes_end = codes.iter().max().map_or(0, |&code| code as usize + 1);
    let mut results = Vec::with_capacity(window.ends.len());
    let mut state = (vec![0u32; codes_end], 0i64);
    window.slide(
        &mut state,
        |(uses, different), event| {
            let uses = &mut uses[codes[event] as usize];
            let counts = column.is_valid(event);
            *different += i64::from(counts & (*uses == 0));
            *uses += u32::from(counts);
        },
        |(uses, different), event| {
            let uses = &mut uses[codes[event] as usize];
            let counts = column.is_valid(event);
            *uses -= u32::from(counts);
            *different -= i64::from(counts & (*uses == 0));
        },
        |(_, different), _| results.push(*different),
    );
    results
}

fn sum(sums: &Sums, window: &Window, kind: Type) -> Column {
    let sums = window.ranges().map(|(start, end)| {
        let sum = sums.sums[end].wrapping_sub(sums.sums[start]);
        let has_values = sums.count(start, end) > 0;
        value::within_limit(sum).filter(|_| has_values)
    });
    Column::from_options(kind, sums)
}

fn mean(sums: &Sums, window: &Window, unit: i64) -> Column {
    let means = window.ranges().map(|(start, end)| {
        let sum = sums.sums[end].wrapping_sub(sums.sums[start]);
        // Without values this is no number, and so a null.
        let count = sums.count(start, end);
        value::real_of(sum as f64 / (count * unit) as f64)
    });
    Column::from_options(Type::Real, means)
}

/// The least number, or with `LARGEST` the largest. The candidates are the events that
/// are better than all after them.
fn extreme<const LARGEST: bool>(column: &Column, window: &Window) -> Column {
    let mut values = Vec::with_capacity(window.ends.len());
    let mut candidates: VecDeque<(usize, i64)> = VecDeque::new();
    window.slide(
        &mut candidates,
        |candidates, event| {
            if !column.is_valid(event) {
                return;
            }
            let number = column.numbers[event];
            while let Some(&(_, last)) = candidates.back() {
                if if LARGEST {
                    last > number
                } else {
                    last < number
                } {
                    break;
                }
                candidates.pop_back();
            }
            candidates.push_back((event, number));
        },
        |candidates, event| {
            if candidates.front().is_some_and(|&(first, _)| first == event) {
                candidates.pop_front();
            }
        },
        |candidates, _| values.push(candidates.front().map(|&(_, number)| number)),
    );
    Column::from_options(column.kind, values.into_iter())
}

/// The values of a field by entity and then in ascending order.
struct Sorted {
    values: Vec<i64>,
    /// The place of each event's value, or `NO_ROW` for a null.
    places: Vec<u32>,
}

impl Sorted {
    fn new(column: &Column, order: &Ordered) -> Self {
        // First by value over all entities, and then by entity, which keeps that order.
        let valid = evaluate::choose_rows(column.len(), |event| column.is_valid(event));
        let mut entities = vec![0u32; column.len()];
        for (entity, range) in order.starts.windows(2).enumerate() {
            entities[range[0] as usize..range[1] as usize].fill(entity as u32);
        }
        let mut next = order.starts.clone();
        let mut sorted = Sorted {
            values: vec![0; column.len()],
            places: vec![NO_ROW; column.len()],
        };
        for event in sorting::by_number(&column.numbers, valid) {
            let place = &mut next[entities[event as usize] as usize];
            sorted.values[*place as usize] = column.numbers[event as usize];
            sorted.places[event as usize] = *place;
            *place += 1;
        }
        sorted
    }
}

/// So many words of `Members` have a count of their own.
const SUMMED: usize = 32;

/// The places that the window holds now, as bits.
struct Members {
    words: Vec<u64>,
    /// The number of bits in each `SUMMED` words.
    counts: Vec<u32>,
    count: usize,
}

impl Members {
    fn new(size: usize) -> Self {
        Members {
            words: vec![0; size / 64 + 1],
            counts: vec![0; size / 64 / SUMMED + 1],
            count: 0,
        }
    }

    #[inline(always)]
    fn flip(&mut self, place: u32, change: i32) {
        if place != NO_ROW {
            let word = place as usize / 64;
            self.words[word] ^= 1 << (place % 64);
            let count = &mut self.counts[word / SUMMED];
            *count = count.wrapping_add_signed(change);
            self.count = self.count.wrapping_add_signed(change as isize);
        }
    }

    /// The place of the member with this number, counted from 0. All members are at
    /// `from` or behind it, and there are more than `number`.
    #[inline(always)]
    fn find(&self, from: usize, mut number: u32, select: impl Fn(u64, u32) -> u32) -> usize {
        let mut word = from / 64;
        loop {
            if word.is_multiple_of(SUMMED) {
                let count = self.counts[word / SUMMED];
                if count <= number {
                    number -= count;
                    word += SUMMED;
                    continue;
                }
            }
            let count = self.words[word].count_ones();
            if count > number {
                return word * 64 + select(self.words[word], number) as usize;
            }
            number -= count;
            word += 1;
        }
    }
}

/// The place of the set bit with this number, counted from 0.
fn select_bit(word: u64, number: u32) -> u32 {
    let (mut place, mut left) = (0, number);
    for half in [32, 16, 8, 4, 2, 1] {
        let low = (word >> place & ((1 << half) - 1)).count_ones();
        if low <= left {
            left -= low;
            place += half;
        }
    }
    place
}

/// Gives all functions that only need a place in the order of the window's values.
#[inline(always)]
fn by_place_with(
    sorted: &Sorted,
    starts: &[u32],
    window: &Window,
    aggregates: &[Aggregate],
    select: impl Fn(u64, u32) -> u32,
) -> Vec<Vec<Option<i64>>> {
    let rows = window.ends.len();
    let mut results: Vec<Vec<Option<i64>>> = vec![Vec::with_capacity(rows); aggregates.len()];
    let mut members = Members::new(sorted.places.len());
    let mut entity = 0;
    window.slide(
        &mut members,
        |members, event| members.flip(sorted.places[event], 1),
        |members, event| members.flip(sorted.places[event], -1),
        |members, start| {
            if members.count == 0 {
                for values in &mut results {
                    values.push(None);
                }
                return;
            }
            while starts[entity + 1] as usize <= start {
                entity += 1;
            }
            let from = starts[entity] as usize;
            for (aggregate, values) in aggregates.iter().zip(&mut results) {
                let number = match aggregate {
                    Aggregate::Min => 0,
                    Aggregate::Max => members.count - 1,
                    Aggregate::Percentile(percent) => {
                        (*percent as usize * members.count).div_ceil(100) - 1
                    }
                    _ => unreachable!("needs more than a place"),
                };
                let place = members.find(from, number as u32, &select);
                values.push(Some(sorted.values[place]));
            }
        },
    );
    results
}

/// `by_place_with` for processors that find a bit in one step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi1,bmi2,popcnt")]
fn by_place_bmi2(
    sorted: &Sorted,
    starts: &[u32],
    window: &Window,
    aggregates: &[Aggregate],
) -> Vec<Vec<Option<i64>>> {
    use std::arch::x86_64::_pdep_u64;
    by_place_with(sorted, starts, window, aggregates, |word, number| {
        _pdep_u64(1 << number, word).trailing_zeros()
    })
}

fn by_place(
    sorted: &Sorted,
    order: &Ordered,
    window: &Window,
    aggregates: &[Aggregate],
    kind: Type,
) -> Vec<Column> {
    let starts = &order.starts;
    #[cfg(target_arch = "x86_64")]
    let results = if is_x86_feature_detected!("bmi2") && is_x86_feature_detected!("popcnt") {
        // SAFETY: it was checked. All processors with `bmi2` have `bmi1`.
        unsafe { by_place_bmi2(sorted, starts, window, aggregates) }
    } else {
        by_place_with(sorted, starts, window, aggregates, select_bit)
    };
    #[cfg(not(target_arch = "x86_64"))]
    let results = by_place_with(sorted, starts, window, aggregates, select_bit);
    let results = results.into_iter();
    results
        .map(|values| Column::from_options(kind, values.into_iter()))
        .collect()
}

fn last(column: &Column, window: &Window) -> Column {
    // For each event the place behind the last value up to it.
    let newest: Option<Vec<u32>> = column.valid.as_ref().map(|valid| {
        let mut newest = 0;
        let places = valid.iter().enumerate();
        let places = places.map(|(event, &valid)| {
            newest = if valid { event as u32 + 1 } else { newest };
            newest
        });
        std::iter::once(0).chain(places).collect()
    });
    let values = window.ranges().map(|(start, end)| {
        let place = newest.as_ref().map_or(end, |newest| newest[end] as usize);
        (place > start).then(|| column.numbers[place - 1])
    });
    Column::from_options(column.kind, values)
}

fn needs_place(aggregate: Aggregate) -> bool {
    use Aggregate::*;
    matches!(aggregate, Min | Max | Percentile(_))
}

/// The features of a view that need the same numbers in order, and are not known yet.
fn with_same_order(view: &View, known: &[Option<Column>], feature: &Feature) -> Vec<usize> {
    let mut same = Vec::new();
    let mut has_percentile = false;
    for (place, output) in view.outputs.iter().enumerate() {
        if let Body::Feature(other) = &output.body {
            let is_same = other.window == feature.window && other.field == feature.field;
            if is_same && needs_place(other.aggregate) && known[place].is_none() {
                same.push(place);
                has_percentile |= matches!(other.aggregate, Aggregate::Percentile(_));
            }
        }
    }
    if !has_percentile {
        same.clear();
    }
    same
}

/// Computes the outputs of a view for its rows.
pub fn compute_columns(events: &Events, rows: &Rows, view: &View) -> Vec<Column> {
    let count_rows = rows.times.len();
    let mut made: Vec<Option<Column>> = view.outputs.iter().map(|_| None).collect();
    let mut sums: Vec<Option<Sums>> = events.fields.iter().map(|_| None).collect();
    let mut sorted: Vec<Option<Sorted>> = events.fields.iter().map(|_| None).collect();
    let mut columns: Vec<Column> = Vec::with_capacity(view.outputs.len());
    for (place, output) in view.outputs.iter().enumerate() {
        let mut column = match &output.body {
            Body::Derived(expr) => {
                let inputs: Vec<&Column> = columns.iter().collect();
                evaluate::evaluate(expr, &inputs, count_rows)
            }
            Body::Feature(feature) => {
                let same = with_same_order(view, &made, feature);
                let window = rows.windows.iter().position(|&w| w == feature.window);
                let window = Window {
                    starts: &rows.starts[window.expect("the rows have all windows")],
                    ends: &rows.ends,
                };
                let field = feature.field.map(|field| (field, &events.fields[field]));
                match (made[place].take(), feature.aggregate, field) {
                    (Some(column), _, _) => column,
                    (_, Aggregate::Count, field) => {
                        let counts = count(field.map(|(_, column)| column), &window);
                        Column::from_numbers(Type::Int, counts)
                    }
                    (_, aggregate, Some((field, column))) => match aggregate {
                        _ if needs_place(aggregate) && !same.is_empty() => {
                            let aggregates: Vec<Aggregate> = same
                                .iter()
                                .filter_map(|&place| match &view.outputs[place].body {
                                    Body::Feature(feature) => Some(feature.aggregate),
                                    Body::Derived(_) => None,
                                })
                                .collect();
                            let sorted = sorted[field]
                                .get_or_insert_with(|| Sorted::new(column, &events.order));
                            let (order, kind) = (&events.order, column.kind);
                            let results = by_place(sorted, order, &window, &aggregates, kind);
                            for (&other, result) in same.iter().zip(results) {
                                made[other] = Some(result);
                            }
                            made[place].take().expect("it was made now")
                        }
                        Aggregate::Distinct => {
                            Column::from_numbers(Type::Int, distinct(column, &window))
                        }
                        Aggregate::Sum => {
                            let sums = sums[field].get_or_insert_with(|| Sums::new(column));
                            sum(sums, &window, column.kind)
                        }
                        Aggregate::Mean => {
                            let sums = sums[field].get_or_insert_with(|| Sums::new(column));
                            let unit = if column.kind == Type::Dec { 10_000 } else { 1 };
                            mean(sums, &window, unit)
                        }
                        Aggregate::Min => extreme::<false>(column, &window),
                        Aggregate::Last => last(column, &window),
                        _ => extreme::<true>(column, &window),
                    },
                    (_, _, None) => unreachable!("only `count` has no field"),
                }
            }
        };
        column.fill_nulls(output.default.as_ref().map(number_of));
        columns.push(column);
    }
    columns
}
