//! Up to four element handles fit inside a row's existing value. Pack
//! only an unshared row on transfer into a larger collection. Every
//! operation that changes its length first moves the handles back to
//! an ordinary vector. No handle is copied on either transition.

use super::{ElementBox, SharedVec, TryReserveError};
use std::ops::{Deref, DerefMut};

#[derive(Clone)]
pub enum BoxList {
    Heap(SharedVec<ElementBox>),
    One([ElementBox; 1]),
    Two([ElementBox; 2]),
    Three([ElementBox; 3]),
    Four([ElementBox; 4]),
}

impl BoxList {
    pub(super) fn pack(&mut self) -> bool {
        let Self::Heap(boxes) = self else {
            return false;
        };
        if !(1..=4).contains(&boxes.len()) || boxes.is_shared() {
            return false;
        }
        let values = std::mem::take(boxes).into_vec();
        *self = match values.len() {
            1 => Self::One(values.try_into().expect("checked length")),
            2 => Self::Two(values.try_into().expect("checked length")),
            3 => Self::Three(values.try_into().expect("checked length")),
            4 => Self::Four(values.try_into().expect("checked length")),
            _ => unreachable!(),
        };
        true
    }

    pub(super) fn capacity(&self) -> usize {
        match self {
            Self::Heap(boxes) => boxes.capacity(),
            _ => self.len(),
        }
    }

    pub(super) fn is_shared(&self) -> bool {
        matches!(self, Self::Heap(boxes) if boxes.is_shared())
    }

    pub(super) fn holds_nothing(&self) -> bool {
        matches!(self, Self::Heap(boxes) if boxes.holds_nothing())
    }

    fn append_to(self, values: &mut Vec<ElementBox>) {
        match self {
            Self::Heap(boxes) => values.extend(boxes),
            Self::One(v) => values.extend(v),
            Self::Two(v) => values.extend(v),
            Self::Three(v) => values.extend(v),
            Self::Four(v) => values.extend(v),
        }
    }

    fn spill(&mut self, values: Vec<ElementBox>) {
        let mut heap = SharedVec::from(values);
        std::mem::replace(self, Self::Heap(SharedVec::new())).append_to(&mut heap);
        *self = Self::Heap(heap);
    }

    pub(super) fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        if let Self::Heap(boxes) = self {
            return boxes.try_reserve(additional);
        }
        if additional > 0 {
            let mut values = Vec::new();
            values.try_reserve(self.len().saturating_add(additional))?;
            self.spill(values);
        }
        Ok(())
    }

    #[inline]
    pub(super) fn growable(&mut self) -> &mut Vec<ElementBox> {
        if !matches!(self, Self::Heap(_)) {
            self.spill(Vec::with_capacity(8));
        }
        let Self::Heap(boxes) = self else {
            unreachable!()
        };
        boxes
    }

    pub(super) fn truncate(&mut self, len: usize) {
        if len < self.len() {
            self.growable().truncate(len);
        }
    }

    pub(super) fn retain(&mut self, keep: impl FnMut(&ElementBox) -> bool) {
        self.growable().retain(keep)
    }
}

impl Deref for BoxList {
    type Target = [ElementBox];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Heap(v) => v,
            Self::One(v) => v,
            Self::Two(v) => v,
            Self::Three(v) => v,
            Self::Four(v) => v,
        }
    }
}

impl DerefMut for BoxList {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Heap(v) => v,
            Self::One(v) => v,
            Self::Two(v) => v,
            Self::Three(v) => v,
            Self::Four(v) => v,
        }
    }
}

impl FromIterator<ElementBox> for BoxList {
    fn from_iter<I: IntoIterator<Item = ElementBox>>(values: I) -> Self {
        Self::Heap(values.into_iter().collect())
    }
}

impl IntoIterator for BoxList {
    type Item = ElementBox;
    type IntoIter = std::vec::IntoIter<ElementBox>;
    fn into_iter(self) -> Self::IntoIter {
        if let Self::Heap(boxes) = self {
            return boxes.into_iter();
        }
        let mut values = Vec::with_capacity(self.len());
        self.append_to(&mut values);
        values.into_iter()
    }
}
