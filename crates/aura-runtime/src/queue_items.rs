//! The items a queue holds.
//!
//! A queue of a plain class, whose fields own no handle, keeps each item as
//! the bytes of its typed layout, one after another, the way a list does
//! (see [`PlainLayout`]). Generated code sends and receives such an item as
//! its words, so neither side makes an object for it. Any other queue holds
//! values.

use std::collections::VecDeque;

use crate::native_runtime::PlainLayout;
use crate::runtime_value::Value;

pub(crate) enum QueueItems {
    Values(VecDeque<Value>),
    Plain {
        layout: &'static PlainLayout,
        /// Whole items only, each of the layout's stride.
        words: VecDeque<u64>,
    },
}

/// What [`QueueItems::pop_plain`] took.
pub(crate) enum PoppedPlain {
    /// The queue held nothing.
    Empty,
    /// An item, whose words are written.
    Written,
    /// An item that the queue held as a value, which is the caller's to
    /// write.
    Value(Value),
}

impl QueueItems {
    pub(crate) fn new() -> Self {
        Self::Values(VecDeque::new())
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Values(values) => values.len(),
            Self::Plain { layout, words } => words.len() / layout.stride(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Values(values) => values.is_empty(),
            Self::Plain { words, .. } => words.is_empty(),
        }
    }

    pub(crate) fn push_back(&mut self, value: Value) {
        if let Self::Plain { layout, words } = self {
            if layout.fits(&value) {
                let mut item = vec![0; layout.stride_words()];
                // SAFETY: the value fits, and `item` holds one stride.
                unsafe { layout.encode(&value, item.as_mut_ptr()) };
                words.extend(item);
                return;
            }
        }
        self.values().push_back(value);
    }

    pub(crate) fn pop_front(&mut self) -> Option<Value> {
        match self {
            Self::Values(values) => values.pop_front(),
            Self::Plain { layout, words } => take_item(layout, words),
        }
    }

    /// Adds the item whose words are at `src`.
    ///
    /// # Safety
    ///
    /// `src` is aligned for `u64` and holds `layout.stride_words()`
    /// initialized words that encode a value of `layout`.
    pub(crate) unsafe fn push_plain(&mut self, layout: &'static PlainLayout, src: *const u64) {
        if self.is_empty() && !self.keeps(layout) {
            *self = Self::Plain {
                layout,
                words: VecDeque::new(),
            };
        }
        match self {
            Self::Plain {
                layout: held,
                words,
            } if std::ptr::eq(*held, layout) => {
                // SAFETY: the caller's contract.
                words.extend(unsafe { std::slice::from_raw_parts(src, layout.stride_words()) });
            }
            // SAFETY: the caller's contract.
            _ => self.push_back(unsafe { layout.decode(src) }),
        }
    }

    /// Takes the next item, and writes its words at `dst` when the queue
    /// keeps items of `layout` in place.
    ///
    /// # Safety
    ///
    /// `dst` is valid for writes of `layout.stride_words()` words.
    pub(crate) unsafe fn pop_plain(
        &mut self,
        layout: &'static PlainLayout,
        dst: *mut u64,
    ) -> PoppedPlain {
        if self.keeps(layout) {
            if let Self::Plain { words, .. } = self {
                if words.is_empty() {
                    return PoppedPlain::Empty;
                }
                for (at, word) in words.drain(..layout.stride_words()).enumerate() {
                    // SAFETY: the caller's contract.
                    unsafe { dst.add(at).write(word) };
                }
                return PoppedPlain::Written;
            }
        }
        match self.pop_front() {
            Some(value) => PoppedPlain::Value(value),
            None => PoppedPlain::Empty,
        }
    }

    /// Whether the items are kept in place in `layout`.
    fn keeps(&self, layout: &'static PlainLayout) -> bool {
        matches!(self, Self::Plain { layout: held, .. } if std::ptr::eq(*held, layout))
    }

    /// The items as values, which the queue holds from now on.
    fn values(&mut self) -> &mut VecDeque<Value> {
        if let Self::Plain { layout, words } = self {
            let values = std::iter::from_fn(|| take_item(layout, words)).collect();
            *self = Self::Values(values);
        }
        match self {
            Self::Values(values) => values,
            Self::Plain { .. } => unreachable!("the items were just made values"),
        }
    }
}

/// The first item of `words`, taken out as a value.
fn take_item(layout: &'static PlainLayout, words: &mut VecDeque<u64>) -> Option<Value> {
    if words.is_empty() {
        return None;
    }
    let item = words.drain(..layout.stride_words()).collect::<Vec<_>>();
    // SAFETY: the words are one item, which a push encoded.
    Some(unsafe { layout.decode(item.as_ptr()) })
}

#[cfg(test)]
#[path = "queue_items_tests.rs"]
mod tests;
