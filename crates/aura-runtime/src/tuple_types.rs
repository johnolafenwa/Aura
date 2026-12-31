//! The element types a tuple value carries.
//!
//! A type owns its name, so a tuple with types of its own makes one
//! allocation for the list and one for each name. The types of tuples of
//! numbers, which generated code makes one by one as dict keys and
//! values, are made once per process instead.

use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock};

use aura_core::types::Type;

/// The types of a tuple's elements, in order.
#[derive(Clone)]
pub struct TupleTypes(Types);

#[derive(Clone)]
enum Types {
    /// Types that live as long as the process. A copy counts nothing, so
    /// tasks that make such tuples share no counter.
    Static(&'static [Type]),
    Shared(Arc<[Type]>),
}

impl TupleTypes {
    pub const fn new() -> Self {
        Self(Types::Static(&[]))
    }

    /// The types `make` gives for `key`, made once per process. A program
    /// has few distinct keys, since each comes from a type it names.
    pub fn interned(key: (usize, i64), make: impl FnOnce() -> Vec<Type>) -> Self {
        type Key = (usize, i64);
        type Interned = HashMap<Key, &'static [Type]>;
        type Last = std::cell::Cell<Option<(Key, &'static [Type])>>;
        static TYPES: OnceLock<Mutex<Interned>> = OnceLock::new();
        thread_local! {
            static LAST: Last = const { std::cell::Cell::new(None) };
        }
        if let Some((held, types)) = LAST.get() {
            if held == key {
                return Self(Types::Static(types));
            }
        }
        let types = *TYPES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(key)
            .or_insert_with(|| Vec::leak(make()));
        LAST.set(Some((key, types)));
        Self(Types::Static(types))
    }
}

impl Default for TupleTypes {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for TupleTypes {
    type Target = [Type];

    fn deref(&self) -> &[Type] {
        match &self.0 {
            Types::Static(types) => types,
            Types::Shared(types) => types,
        }
    }
}

impl fmt::Debug for TupleTypes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(formatter)
    }
}

impl PartialEq for TupleTypes {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(&**self, &**other) || **self == **other
    }
}

impl PartialEq<Vec<Type>> for TupleTypes {
    fn eq(&self, other: &Vec<Type>) -> bool {
        **self == **other
    }
}

impl From<Vec<Type>> for TupleTypes {
    fn from(types: Vec<Type>) -> Self {
        Self(Types::Shared(types.into()))
    }
}

impl From<&[Type]> for TupleTypes {
    fn from(types: &[Type]) -> Self {
        Self(Types::Shared(types.into()))
    }
}

impl FromIterator<Type> for TupleTypes {
    fn from_iter<I: IntoIterator<Item = Type>>(types: I) -> Self {
        Self(Types::Shared(types.into_iter().collect()))
    }
}
