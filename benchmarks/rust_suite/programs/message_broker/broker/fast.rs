//! Copying the bounded queue state only at a checkpoint avoids retaining
//! every command and reply. Event payloads stay shared across snapshots.
use super::*;

#[derive(Default)]
pub(super) struct Checkpoints {
    saved: HashMap<String, State>,
    transaction: Option<State>,
}
impl Checkpoints {
    pub fn execute(&mut self, state: &mut State, words: &[&str]) -> Answer {
        match words {
            ["BEGIN"] => {
                check(self.transaction.is_none(), "transaction")?;
                self.transaction = Some(state.clone());
            }
            ["ABORT"] => *state = self.transaction.take().ok_or("transaction")?,
            ["COMMIT"] => {
                self.transaction.take().ok_or("transaction")?;
            }
            ["SNAPS" | "RESTORE" | "SNAP" | "UNSNAP", ..] if self.transaction.is_some() => {
                return Err("transaction")
            }
            ["SNAPS"] => return Ok(format!("SNAPS {}", names(self.saved.keys()))),
            ["SNAP", s] => {
                check(!self.saved.contains_key(name(s)?), "exists")?;
                self.saved.insert((*s).into(), state.clone());
            }
            ["UNSNAP", s] => {
                self.saved.remove(name(s)?).ok_or("missing")?;
            }
            ["RESTORE", s] => *state = self.saved.get(name(s)?).ok_or("missing")?.clone(),
            _ => return state.execute(words),
        }
        Ok("OK".into())
    }
}

// Most protocol lines fit entirely into the local token array. Long
// filter definitions still get the full general expression parser.
pub(super) fn parse<T>(line: &str, consume: impl FnOnce(&[&str]) -> T) -> T {
    let mut words = [""; 16];
    let mut n = 0;
    for word in line.split_whitespace() {
        if n == words.len() {
            return consume(&line.split_whitespace().collect::<Vec<_>>());
        }
        words[n] = word;
        n += 1;
    }
    consume(&words[..n])
}

pub(super) fn match_path(pattern: &str, path: &str) -> bool {
    if pattern == "#" {
        return true;
    }
    if !pattern.contains(['*', '#']) {
        return path == pattern;
    }
    // Consume literal and single-segment prefixes directly. Keep the
    // general wildcard matcher for interior or repeated hashes.
    let mut parts = path.split('.');
    let mut terms = pattern.split('.').peekable();
    while let Some(term) = terms.next() {
        if term == "#" {
            if terms.peek().is_none() {
                return true;
            }
            let mut p = [""; 16];
            let mut t = [""; 16];
            let mut pn = 0;
            let mut tn = 0;
            p[0] = "#";
            pn += 1;
            for term in terms {
                p[pn] = term;
                pn += 1
            }
            for part in parts {
                t[tn] = part;
                tn += 1
            }
            return filters::wildcard(&p[..pn], &t[..tn], "*", "#");
        }
        let Some(part) = parts.next() else {
            return false;
        };
        if term != "*" && term != part {
            return false;
        }
    }
    parts.next().is_none()
}

pub(super) fn fetch(
    entries: &mut [Entry],
    now: i64,
    worker: &str,
    count: usize,
    duration: i64,
    counters: &mut Counters,
) -> String {
    use std::fmt::Write;
    let mut ready: Vec<_> = entries
        .iter_mut()
        .filter(|e| !e.dead && e.lease.is_none() && e.due <= now)
        .collect();
    if ready.is_empty() {
        return "DATA -".into();
    }
    let rank = |e: &&mut Entry| (-e.priority, e.event.id);
    if ready.len() > count {
        ready.select_nth_unstable_by_key(count, rank);
        ready.truncate(count);
    }
    ready.sort_unstable_by_key(rank);
    let mut result = String::with_capacity(8 + ready.len() * 48);
    result.push_str("DATA ");
    for (idx, entry) in ready.into_iter().enumerate() {
        if idx > 0 {
            result.push(',')
        }
        entry.attempts += 1;
        counters.delivered += 1;
        let receipt = counters.delivered;
        entry.lease = Some(Lease {
            receipt,
            deadline: now + duration,
            owner: worker.into(),
        });
        let event = &entry.event;
        write!(
            result,
            "{receipt}:{}:{}:{}:{}:{}",
            event.id, entry.attempts, event.topic, event.key, event.body
        )
        .unwrap();
    }
    result
}
