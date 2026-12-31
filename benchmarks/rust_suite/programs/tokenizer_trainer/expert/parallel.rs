//! Spreads work over every processor. The work is cut into more parts than
//! there are threads, each thread takes the next free part, and the results
//! come back in the order of the parts, so nothing depends on the threads.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

pub fn workers() -> usize {
    thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(32)
}

/// Cuts `total` things into ranges of about `size`.
pub fn ranges(total: usize, size: usize) -> Vec<Range<usize>> {
    let parts = total.div_ceil(size);
    (0..parts)
        .map(|part| part * total / parts..(part + 1) * total / parts)
        .collect()
}

/// Runs `work` on each part with a state of its own for each thread. Gives the
/// results in the order of the parts, and the states in no fixed order.
pub fn map_with<P: Sync, S: Send, R: Send>(
    parts: &[P],
    init: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, &P) -> R + Sync,
) -> (Vec<R>, Vec<S>) {
    let threads = workers().min(parts.len());
    if threads <= 1 {
        let mut state = init();
        let results = parts.iter().map(|part| work(&mut state, part)).collect();
        return (results, vec![state]);
    }
    let next = AtomicUsize::new(0);
    let run = || {
        let mut state = init();
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(part) = parts.get(index) else {
                return (done, state);
            };
            done.push((index, work(&mut state, part)));
        }
    };
    let mut results: Vec<Option<R>> = parts.iter().map(|_| None).collect();
    let mut states = Vec::with_capacity(threads);
    thread::scope(|scope| {
        let others: Vec<_> = (1..threads).map(|_| scope.spawn(run)).collect();
        let mine = run();
        let theirs = others
            .into_iter()
            .map(|thread| thread.join().expect("a worker panicked"));
        for (done, state) in std::iter::once(mine).chain(theirs) {
            states.push(state);
            for (index, result) in done {
                results[index] = Some(result);
            }
        }
    });
    let results = results
        .into_iter()
        .map(|result| result.expect("every part is done"))
        .collect();
    (results, states)
}

pub fn map<P: Sync, R: Send>(parts: &[P], work: impl Fn(&P) -> R + Sync) -> Vec<R> {
    map_with(parts, || (), |(), part| work(part)).0
}
