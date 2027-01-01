//! The `.check` directive: tests that the whole database is sound.

use bumpalo::Bump;

use crate::btree::{self, Place};
use crate::database::Database;
use crate::error::{Error, Result};
use crate::exec;
use crate::page::{self, compare_keys, Page};
use crate::pager::Pager;
use crate::record;

pub fn check(database: &Database) -> Result<()> {
    let pager = database.pager();
    let mut checker = Checker {
        pager,
        used: vec![false; pager.page_count() as usize],
    };
    checker.used[0] = true;
    checker.check_tree(pager.catalog_root(), page::TABLE_LEAF)?;
    let arena = Bump::new();
    let mut cell = Vec::new();
    for table in database.schema().tables() {
        let rows = checker.check_tree(table.root, page::TABLE_LEAF)?;
        for index in &table.indexes {
            // The entries ascend, so they are the right ones if there are as
            // many as rows and each row's entry is there.
            ensure(checker.check_tree(index.root, page::INDEX_LEAF)? == rows)?;
            let (used, slots) = exec::slots_for(&arena, table, index.columns.iter().copied());
            let mut near = Place {
                page: index.root,
                index: 0,
            };
            let mut place = btree::first(pager, table.root);
            while let Some((page, at)) = place.settle(pager) {
                let rowid = page.rowid(at);
                exec::decode(table, used, rowid, page.row(at), slots)?;
                record::encode_index_cell(&mut cell, &index.columns, rowid, |c| slots[c].get())?;
                near = btree::find_key_near(pager, index.root, &cell[2..], near)
                    .ok_or(Error::Corrupt)?;
                near.advance();
                place.advance();
            }
        }
    }
    checker.check_free_list()?;
    ensure(checker.used.iter().all(|used| *used))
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
    used: Vec<bool>,
}

/// What must hold for the leaves of a tree, from left to right.
#[derive(Default)]
struct Leaves {
    depth: Option<usize>,
    /// The next link of the leaf before.
    next: Option<u32>,
    entries: usize,
}

/// The page and cell of a separator.
type Bound<'a> = Option<(&'a Page, usize)>;

/// Whether the key of one cell is less than that of another.
fn is_less((a, i): (&Page, usize), (b, j): (&Page, usize)) -> bool {
    if a.is_table() {
        a.rowid(i) < b.rowid(j)
    } else {
        compare_keys(a.key(i), b.key(j)).is_lt()
    }
}

impl<'a> Checker<'a> {
    /// Returns the number of entries.
    fn check_tree(&mut self, root: u32, leaf_kind: u8) -> Result<usize> {
        let mut leaves = Leaves::default();
        self.check_page(root, leaf_kind, 0, (None, None), &mut leaves)?;
        ensure(leaves.next == Some(0))?;
        Ok(leaves.entries)
    }

    fn claim(&mut self, number: u32) -> Result<()> {
        ensure(!std::mem::replace(&mut self.used[number as usize], true))
    }

    /// Checks a page whose keys are above the first and at most the second of
    /// the bounds.
    fn check_page(
        &mut self,
        number: u32,
        leaf_kind: u8,
        depth: usize,
        (lower, upper): (Bound<'a>, Bound<'a>),
        leaves: &mut Leaves,
    ) -> Result<()> {
        self.claim(number)?;
        let page = self.pager.page(number);
        // The interior kind is one below that of the leaves.
        ensure(page.kind() == leaf_kind || page.kind() == leaf_kind - 1)?;
        let count = page.cell_count();
        if count > 0 {
            ensure(lower.is_none_or(|lower| is_less(lower, (page, 0))))?;
            ensure(upper.is_none_or(|upper| !is_less(upper, (page, count - 1))))?;
        }
        ensure((1..count).all(|index| is_less((page, index - 1), (page, index))))?;
        if page.is_leaf() {
            ensure(leaves.next.is_none_or(|next| next == number))?;
            ensure(*leaves.depth.get_or_insert(depth) == depth)?;
            leaves.next = Some(page.link());
            leaves.entries += count;
            return Ok(());
        }
        for index in 0..=count {
            let lower = if index == 0 {
                lower
            } else {
                Some((page, index - 1))
            };
            let upper = if index == count {
                upper
            } else {
                Some((page, index))
            };
            self.check_page(
                page.child(index),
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
            self.claim(number)?;
            let page = self.pager.page(number);
            ensure(page.kind() == page::FREE)?;
            count += 1;
            number = page.link();
        }
        ensure(count == self.pager.free_count())
    }
}
