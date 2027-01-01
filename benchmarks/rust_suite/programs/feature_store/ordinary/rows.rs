//! The rows of a view as ranges of events. The events are sorted by entity and time,
//! so those in a window are next to each other.

use crate::events::Events;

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
    /// The first event of the row's entity.
    pub entities: Vec<usize>,
    pub times: Vec<i64>,
    /// The events of a row end before this one.
    pub ends: Vec<usize>,
    pub windows: Vec<i64>,
    /// For each window the first event in it.
    pub starts: Vec<Vec<usize>>,
}

impl Rows {
    /// The number of different entities.
    pub fn entity_count(&self) -> usize {
        self.entities.chunk_by(|a, b| a == b).count()
    }
}

/// Goes over the events of one entity from boundary to boundary.
struct Walker<'a> {
    times: &'a [i64],
    every: i64,
    windows: &'a [i64],
    /// The first event that no window has yet.
    next: usize,
    end: usize,
    /// For each window the first event in it.
    firsts: Vec<usize>,
}

impl Walker<'_> {
    /// The first boundary after an event.
    fn boundary_after(&self, event: usize) -> i64 {
        (self.times[event].div_euclid(self.every) + 1) * self.every
    }

    /// The next boundary at which an event enters a window or leaves one.
    fn upcoming(&self) -> Option<i64> {
        let enters = (self.next < self.end).then(|| self.boundary_after(self.next));
        let windows = self.windows.iter().zip(&self.firsts);
        let leave = windows
            .filter(|(_, &first)| first < self.next)
            .map(|(window, &first)| self.boundary_after(first) + window);
        enters.into_iter().chain(leave).min()
    }

    /// Takes in the events before a boundary, and lets go of those that are too old
    /// for a window.
    fn advance(&mut self, boundary: i64) {
        while self.next < self.end && self.times[self.next] < boundary {
            self.next += 1;
        }
        for (window, first) in self.windows.iter().zip(&mut self.firsts) {
            while *first < self.next && self.times[*first] < boundary - window {
                *first += 1;
            }
        }
    }
}

impl Rows {
    fn push(&mut self, entity: usize, boundary: i64, walker: &Walker) {
        self.entities.push(entity);
        self.times.push(boundary);
        self.ends.push(walker.next);
        for (starts, &first) in self.starts.iter_mut().zip(&walker.firsts) {
            starts.push(first);
        }
    }
}

/// Finds the rows of all entities. No event is too old to count in the first row that
/// may come.
pub fn find_rows(events: &Events, every: i64, windows: Vec<i64>, reach: &Reach) -> Rows {
    let mut rows = Rows {
        entities: Vec::new(),
        times: Vec::new(),
        ends: Vec::new(),
        starts: vec![Vec::new(); windows.len()],
        windows: Vec::new(),
    };
    for range in events.starts.windows(2) {
        let (start, end) = (range[0], range[1]);
        let mut walker = Walker {
            times: &events.times,
            every,
            windows: &windows,
            next: start,
            end,
            firsts: vec![start; windows.len()],
        };
        walker.advance(reach.after);
        if let Some(first) = reach.first {
            if walker.next > start {
                rows.push(start, first, &walker);
            }
        }
        while let Some(boundary) = walker.upcoming().filter(|&boundary| boundary <= reach.to) {
            walker.advance(boundary);
            rows.push(start, boundary, &walker);
        }
    }
    rows.windows = windows;
    rows
}
