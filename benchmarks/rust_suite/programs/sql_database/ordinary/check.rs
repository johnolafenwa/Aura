//! The `.check` directive: tests that the whole database is sound.

use std::collections::HashSet;

use crate::btree;
use crate::database::Database;
use crate::error::{Error, Result};
use crate::page::{Key, PageKind};
use crate::pager::Pager;
use crate::record;
use crate::value::Value;

pub fn check(database: &Database) -> Result<()> {
    let pager = database.pager();
    let mut checker = Checker {
        pager,
        used: HashSet::from([0]),
    };
    checker.check_tree(pager.catalog_root(), PageKind::TableLeaf)?;
    for table in database.schema().tables() {
        checker.check_tree(table.root, PageKind::TableLeaf)?;
        let mut expected = vec![Vec::new(); table.indexes.len()];
        let mut row = vec![Value::Null; table.columns.len()];
        btree::for_each_row(pager, table.root, |rowid, bytes| {
            table.decode(rowid, bytes, &mut row)?;
            for (index, keys) in table.indexes.iter().zip(&mut expected) {
                keys.push(record::encode_key(&row, &index.columns, rowid)?);
            }
            Ok(())
        })?;
        for (index, mut keys) in table.indexes.iter().zip(expected) {
            checker.check_tree(index.root, PageKind::IndexLeaf)?;
            keys.sort_unstable();
            let mut cursor = btree::first(pager, index.root);
            let matches = keys
                .iter()
                .all(|key| cursor.next_key(pager) == Some(&key[..]));
            ensure(matches && cursor.next_key(pager).is_none())?;
        }
    }
    checker.check_free_list()?;
    ensure(checker.used.len() == pager.page_count() as usize)
}

fn ensure(sound: bool) -> Result<()> {
    if sound {
        Ok(())
    } else {
        Err(Error::Corrupt)
    }
}

struct Checker<'a> {
    pager: &'a Pager,
    /// The pages found so far. None may be found twice.
    used: HashSet<u32>,
}

/// What must hold for the leaves of a tree, from left to right.
#[derive(Default)]
struct Leaves {
    depth: Option<usize>,
    /// The next link of the leaf before.
    next: Option<u32>,
}

impl<'a> Checker<'a> {
    fn check_tree(&mut self, root: u32, leaf_kind: PageKind) -> Result<()> {
        let mut leaves = Leaves::default();
        self.check_page(root, leaf_kind, 0, (None, None), &mut leaves)?;
        ensure(leaves.next == Some(0))
    }

    /// Checks a page whose keys are above the first and at most the second of
    /// `bounds`.
    fn check_page(
        &mut self,
        number: u32,
        leaf_kind: PageKind,
        depth: usize,
        bounds: (Option<Key<'a>>, Option<Key<'a>>),
        leaves: &mut Leaves,
    ) -> Result<()> {
        ensure(self.used.insert(number))?;
        let page = self.pager.page(number);
        let interior_kind = match leaf_kind {
            PageKind::TableLeaf => PageKind::TableInterior,
            _ => PageKind::IndexInterior,
        };
        ensure(page.kind() == Some(leaf_kind) || page.kind() == Some(interior_kind))?;
        let (mut lower, upper) = bounds;
        let count = page.cell_count();
        if page.is_leaf() {
            ensure(leaves.next.is_none_or(|next| next == number))?;
            ensure(*leaves.depth.get_or_insert(depth) == depth)?;
            leaves.next = Some(page.link());
        }
        for index in 0..count {
            let key = page.key(index);
            ensure(lower.is_none_or(|lower| lower < key))?;
            ensure(upper.is_none_or(|upper| key <= upper))?;
            if !page.is_leaf() {
                self.check_page(
                    page.child(index),
                    leaf_kind,
                    depth + 1,
                    (lower, Some(key)),
                    leaves,
                )?;
            }
            lower = Some(key);
        }
        if !page.is_leaf() {
            self.check_page(
                page.child(count),
                leaf_kind,
                depth + 1,
                (lower, upper),
                leaves,
            )?;
        }
        Ok(())
    }

    fn check_free_list(&mut self) -> Result<()> {
        let mut number = self.pager.first_free();
        let mut count = 0;
        while number != 0 {
            ensure(self.used.insert(number))?;
            let page = self.pager.page(number);
            ensure(page.kind() == Some(PageKind::Free))?;
            count += 1;
            number = page.link();
        }
        ensure(count == self.pager.free_count())
    }
}
