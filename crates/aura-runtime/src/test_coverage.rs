//! Process-local test coverage counters. Only instrumented MIR calls `hit`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::runtime_value::Value;
use aura_core::diag::{Diagnostic, Result};

pub const HIT_NAME: &str = "__aura_test_coverage::%hit";

type Counters = Arc<Mutex<Vec<u64>>>;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(0);
static SESSIONS: OnceLock<Mutex<BTreeMap<u64, Counters>>> = OnceLock::new();

/// An independent counter table shared by a test run and its worker threads.
pub struct CounterSession {
    id: u64,
    counters: Counters,
}

impl Default for CounterSession {
    fn default() -> Self {
        let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let counters = Counters::default();
        SESSIONS
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, counters.clone());
        Self { id, counters }
    }
}

impl CounterSession {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn add_counter(&self) -> usize {
        let mut counters = self
            .counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = counters.len();
        counters.push(0);
        index
    }

    pub fn snapshot(&self) -> Vec<u64> {
        self.counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Drop for CounterSession {
    fn drop(&mut self) {
        SESSIONS
            .get()
            .expect("creating a counter session initializes its registry")
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}

pub fn hit(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    fn unsigned_integer(value: &Value) -> Option<u64> {
        match value {
            Value::Int(value) => u64::try_from(value.as_i128()?).ok(),
            _ => None,
        }
    }

    let invalid = || Diagnostic::coded("AU4040", "invalid test coverage counter");
    let [session, counter] = args.as_slice() else {
        return Err(invalid());
    };
    let session = unsigned_integer(session).ok_or_else(invalid)?;
    let index = unsigned_integer(counter)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(invalid)?;
    let counters = SESSIONS.get().and_then(|sessions| {
        sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session)
            .cloned()
    });
    // A timed-out worker can outlive its session. It has no remaining collector.
    if let Some(counters) = counters {
        let mut counters = counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counter = counters.get_mut(index).ok_or_else(invalid)?;
        *counter = counter.saturating_add(1);
    }
    Ok(Value::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_core::integer::IntegerValue;

    fn args(session: u64, counter: usize) -> Vec<Value> {
        [i128::from(session), counter as i128]
            .into_iter()
            .map(|number| Value::Int(IntegerValue::from_signed(number)))
            .collect()
    }

    #[test]
    fn sessions_track_hits_across_threads_and_ignore_expired_collectors() {
        let coverage = CounterSession::default();
        let other = CounterSession::default();
        let index = coverage.add_counter();
        other.add_counter();
        let id = coverage.id();
        std::thread::spawn(move || hit(args(id, index), None).unwrap())
            .join()
            .unwrap();
        hit(args(id, index), None).unwrap();
        assert_eq!(coverage.snapshot(), [2]);
        assert_eq!(other.snapshot(), [0]);
        assert!(hit(args(id, index + 1), None).is_err());
        assert!(hit(vec![Value::Unit, Value::Unit], None).is_err());
        assert!(hit(Vec::new(), None).is_err());
        drop(coverage);
        hit(args(id, index), None).unwrap();
    }
}
