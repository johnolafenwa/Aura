//! The rows of a view as ranges of events. The events are sorted by entity and time,
//! so those in a window are next to each other.

use crate::keys::Ordered;

/// The boundaries for which rows are made.
pub struct Reach {
    /// An entity has a row here when one of its events is before it.
    pub first: Option<i64>,
    /// The boundaries after this one, and up to `to`, at which an event enters a
    /// window or leaves one.
    pub after: i64,
    pub to: i64,
}

/// The new rows, by entity and time.
pub struct Rows {
    /// The key of the entity.
    pub entities: Vec<i64>,
    pub times: Vec<i64>,
    /// The events of a row end before this one.
    pub ends: Vec<u32>,
    pub windows: Vec<i64>,
    /// For each window the first event in it.
    pub starts: Vec<Vec<u32>>,
    /// The number of different entities.
    pub entity_count: usize,
}

/// The number of whole steps of `every` before each time.
fn steps_of(times: &[i64], every: i64) -> Vec<i64> {
    let fits = |number: i64| u32::try_from(number).is_ok();
    if fits(every) && times.iter().all(|&time| fits(time)) {
        let every = every as u32;
        let steps = times.iter().map(|&time| i64::from(time as u32 / every));
        return steps.collect();
    }
    times.iter().map(|time| time.div_euclid(every)).collect()
}

/// Finds the rows of all entities. No event is too old to count in the first row that
/// may come.
pub fn find_rows(events: &Ordered, every: i64, windows: Vec<i64>, reach: &Reach) -> Rows {
    let mut rows = Rows {
        entities: Vec::new(),
        times: Vec::new(),
        ends: Vec::new(),
        starts: vec![Vec::new(); windows.len()],
        windows: Vec::new(),
        entity_count: 0,
    };
    // All times are counted in steps of `every` here. Windows are whole steps.
    let steps = steps_of(&events.times, every);
    let widths: Vec<i64> = windows.iter().map(|window| window / every).collect();
    let after = reach.after.div_euclid(every);
    let to = reach.to.div_euclid(every);
    let mut firsts = vec![0; widths.len()];
    for (range, &entity) in events.starts.windows(2).zip(&events.ranks.keys) {
        let (start, end) = (range[0] as usize, range[1] as usize);
        let mut next = start;
        while next < end && steps[next] < after {
            next += 1;
        }
        for (first, width) in firsts.iter_mut().zip(&widths) {
            *first = start;
            while *first < next && steps[*first] < after - width {
                *first += 1;
            }
        }
        let before = rows.times.len();
        let mut boundary = after;
        let mut is_row = reach.first.is_some() && next > start;
        loop {
            if is_row {
                rows.entities.push(entity);
                rows.times.push(boundary * every);
                rows.ends.push(next as u32);
                for (starts, &first) in rows.starts.iter_mut().zip(&firsts) {
                    starts.push(first as u32);
                }
            }
            // The next boundary is the first at which an event enters or leaves.
            boundary = if next < end { steps[next] } else { i64::MAX };
            for (&first, width) in firsts.iter().zip(&widths) {
                if first < next {
                    boundary = boundary.min(steps[first] + width);
                }
            }
            if boundary >= to {
                break;
            }
            boundary += 1;
            is_row = true;
            while next < end && steps[next] < boundary {
                next += 1;
            }
            for (first, width) in firsts.iter_mut().zip(&widths) {
                while *first < next && steps[*first] < boundary - width {
                    *first += 1;
                }
            }
        }
        rows.entity_count += usize::from(rows.times.len() > before);
    }
    rows.windows = windows;
    rows
}
