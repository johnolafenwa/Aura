//! Module namespaces that importers share, and walks over the import graph.

use super::ModuleNamespace;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

/// A module namespace shared by every module that imports it.
///
/// A namespace holds the namespaces its module imports. Sharing them keeps
/// the size of the import graph equal to the number of modules. A copy for
/// each import would grow with the number of import paths. A change through
/// `DerefMut` copies the one namespace that changes and shares its children.
#[derive(Clone, Debug)]
pub struct SharedNamespace(Arc<ModuleNamespace>);

impl SharedNamespace {
    /// The namespace itself, copied if another module still shares it.
    pub(crate) fn into_inner(self) -> ModuleNamespace {
        Arc::unwrap_or_clone(self.0)
    }

    #[cfg(test)]
    pub(crate) fn shares_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl From<ModuleNamespace> for SharedNamespace {
    fn from(namespace: ModuleNamespace) -> Self {
        Self(Arc::new(namespace))
    }
}

impl Deref for SharedNamespace {
    type Target = ModuleNamespace;

    fn deref(&self) -> &ModuleNamespace {
        &self.0
    }
}

impl DerefMut for SharedNamespace {
    fn deref_mut(&mut self) -> &mut ModuleNamespace {
        Arc::make_mut(&mut self.0)
    }
}

/// Visits each namespace reachable from the given roots once: a namespace,
/// then its nested modules, then the modules it imports. The order is that
/// of the first visit in a walk along every import path.
pub(crate) struct ReachableNamespaces<'a> {
    pending: Vec<&'a ModuleNamespace>,
    seen: HashSet<*const ModuleNamespace>,
}

pub(crate) fn reachable_namespaces<'a>(
    roots: impl IntoIterator<Item = &'a SharedNamespace>,
) -> ReachableNamespaces<'a> {
    let mut pending = roots.into_iter().map(Deref::deref).collect::<Vec<_>>();
    pending.reverse();
    ReachableNamespaces {
        pending,
        seen: HashSet::new(),
    }
}

/// The namespaces reachable from `root`, which comes first.
pub(crate) fn reachable_from(root: &ModuleNamespace) -> ReachableNamespaces<'_> {
    ReachableNamespaces {
        pending: vec![root],
        seen: HashSet::new(),
    }
}

impl<'a> Iterator for ReachableNamespaces<'a> {
    type Item = &'a ModuleNamespace;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let namespace = self.pending.pop()?;
            if !self.seen.insert(std::ptr::from_ref(namespace)) {
                continue;
            }
            let children = namespace
                .modules
                .values()
                .chain(namespace.imported_modules.values());
            self.pending.extend(children.rev().map(Deref::deref));
            return Some(namespace);
        }
    }
}
