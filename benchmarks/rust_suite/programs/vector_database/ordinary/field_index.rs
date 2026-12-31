//! An index from the values of a field to the live slots that hold them.

use std::collections::BTreeMap;
use std::ops::Bound;

use crate::value::Value;

#[derive(Default)]
pub struct FieldIndex {
    /// Ascending slots for each value. A set of tags is under each of its
    /// tags, as a text.
    slots: BTreeMap<Value, Vec<u32>>,
}

impl FieldIndex {
    pub fn insert(&mut self, value: &Value, slot: u32) {
        for_each_key(value, |key| {
            let slots = self.slots.entry(key).or_default();
            if let Err(at) = slots.binary_search(&slot) {
                slots.insert(at, slot);
            }
        });
    }

    pub fn remove(&mut self, value: &Value, slot: u32) {
        for_each_key(value, |key| {
            if let Some(slots) = self.slots.get_mut(&key) {
                if let Ok(at) = slots.binary_search(&slot) {
                    slots.remove(at);
                }
                if slots.is_empty() {
                    self.slots.remove(&key);
                }
            }
        });
    }

    /// The number of different values.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// The lists of slots of the values within the bounds, none when the low
    /// one is above the high one.
    pub fn range(&self, low: Bound<&Value>, high: Bound<&Value>) -> Vec<&[u32]> {
        if let (Bound::Included(low), Bound::Included(high)) = (low, high) {
            if low > high {
                return Vec::new();
            }
        }
        self.slots
            .range((low, high))
            .map(|(_, slots)| slots.as_slice())
            .collect()
    }
}

fn for_each_key(value: &Value, mut action: impl FnMut(Value)) {
    match value {
        Value::Null => {}
        Value::Tags(tags) => tags.iter().for_each(|tag| action(Value::Text(tag.clone()))),
        _ => action(value.clone()),
    }
}
