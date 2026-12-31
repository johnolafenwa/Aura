//! B+trees over the pager. A tree is named by its root page, which never
//! changes.

use crate::error::Result;
use crate::page::{cell_key, index_leaf_cell, interior_cell, table_leaf_cell, Key, Page, PageKind};
use crate::pager::Pager;

/// A place in a leaf. It may be past the last cell of its page.
#[derive(Clone, Copy, Debug)]
pub struct Cursor {
    page: u32,
    index: usize,
}

impl Cursor {
    /// The leaf and cell under the cursor, after moving over exhausted leaves.
    fn settle<'a>(&mut self, pager: &'a Pager) -> Option<(&'a Page, usize)> {
        loop {
            let page = pager.page(self.page);
            if self.index < page.cell_count() {
                return Some((page, self.index));
            }
            if page.link() == 0 {
                return None;
            }
            *self = Cursor {
                page: page.link(),
                index: 0,
            };
        }
    }

    /// The next row of a table and its rowid.
    pub fn next_row<'a>(&mut self, pager: &'a Pager) -> Option<(i64, &'a [u8])> {
        let (page, index) = self.settle(pager)?;
        self.index += 1;
        match page.key(index) {
            Key::Rowid(rowid) => Some((rowid, page.row(index))),
            Key::Bytes(_) => unreachable!("a table cursor stands in a table leaf"),
        }
    }

    /// The next key of an index.
    pub fn next_key<'a>(&mut self, pager: &'a Pager) -> Option<&'a [u8]> {
        let (page, index) = self.settle(pager)?;
        self.index += 1;
        match page.key(index) {
            Key::Bytes(key) => Some(key),
            Key::Rowid(_) => unreachable!("an index cursor stands in an index leaf"),
        }
    }
}

/// The first entry of the tree whose key is at least `key`.
pub fn seek(pager: &Pager, root: u32, key: Key) -> Cursor {
    let mut number = root;
    loop {
        let page = pager.page(number);
        let index = page.lower_bound(key);
        if page.is_leaf() {
            return Cursor {
                page: number,
                index,
            };
        }
        number = page.child(index);
    }
}

pub fn first(pager: &Pager, root: u32) -> Cursor {
    let mut number = root;
    loop {
        let page = pager.page(number);
        if page.is_leaf() {
            return Cursor {
                page: number,
                index: 0,
            };
        }
        number = page.child(0);
    }
}

/// The row stored under a rowid.
pub fn find_row(pager: &Pager, root: u32, rowid: i64) -> Option<&[u8]> {
    let (number, index) = find_exact(pager, root, Key::Rowid(rowid))?;
    Some(pager.page(number).row(index))
}

fn find_exact(pager: &Pager, root: u32, key: Key) -> Option<(u32, usize)> {
    let Cursor { page, index } = seek(pager, root, key);
    let leaf = pager.page(page);
    (index < leaf.cell_count() && leaf.key(index) == key).then_some((page, index))
}

/// The largest rowid of a table. Leaves that deletes have emptied are skipped.
pub fn last_rowid(pager: &Pager, root: u32) -> Option<i64> {
    let page = pager.page(root);
    let count = page.cell_count();
    if !page.is_leaf() {
        return (0..=count)
            .rev()
            .find_map(|index| last_rowid(pager, page.child(index)));
    }
    match page.key(count.checked_sub(1)?) {
        Key::Rowid(rowid) => Some(rowid),
        Key::Bytes(_) => unreachable!("a table leaf has rowids"),
    }
}

pub fn insert_row(pager: &mut Pager, root: u32, rowid: i64, row: &[u8]) {
    insert(pager, root, Key::Rowid(rowid), table_leaf_cell(rowid, row));
}

pub fn insert_key(pager: &mut Pager, root: u32, key: &[u8]) {
    insert(pager, root, Key::Bytes(key), index_leaf_cell(key));
}

/// Replaces the row of an existing rowid.
pub fn update_row(pager: &mut Pager, root: u32, rowid: i64, row: &[u8]) {
    if let Some((number, index)) = find_exact(pager, root, Key::Rowid(rowid)) {
        if pager.page(number).row(index).len() == row.len() {
            pager.page_mut(number).row_mut(index).copy_from_slice(row);
            return;
        }
        pager.page_mut(number).remove_cell(index);
    }
    insert_row(pager, root, rowid, row);
}

/// Removes a key and tells whether it was there.
pub fn delete(pager: &mut Pager, root: u32, key: Key) -> bool {
    let Some((number, index)) = find_exact(pager, root, key) else {
        return false;
    };
    pager.page_mut(number).remove_cell(index);
    true
}

/// One step of the way from the root to a leaf.
struct Step {
    page: u32,
    index: usize,
    /// Whether the page is the last one at its level.
    last: bool,
}

fn insert(pager: &mut Pager, root: u32, key: Key, mut cell: Vec<u8>) {
    let mut path = Vec::new();
    let mut step = Step {
        page: root,
        index: 0,
        last: true,
    };
    loop {
        let page = pager.page(step.page);
        step.index = page.lower_bound(key);
        if page.is_leaf() {
            break;
        }
        let last = step.last && step.index == page.cell_count();
        let child = page.child(step.index);
        path.push(std::mem::replace(
            &mut step,
            Step {
                page: child,
                index: 0,
                last,
            },
        ));
    }
    // Each round puts `cell` at `step`. A split leaves a cell for the parent.
    while !pager.page_mut(step.page).insert_cell(step.index, &cell) {
        let right = pager.allocate(pager.page(step.page).tree_kind());
        let (left_page, separator, right_page) = split(pager.page(step.page), &step, &cell, right);
        let kind = left_page.tree_kind();
        *pager.page_mut(right) = right_page;
        let Some(parent) = path.pop() else {
            let left = pager.allocate(kind);
            *pager.page_mut(left) = left_page;
            let root_kind = match kind {
                PageKind::TableLeaf | PageKind::TableInterior => PageKind::TableInterior,
                _ => PageKind::IndexInterior,
            };
            let root_cell = interior_cell(cell_key(kind, &separator), left);
            *pager.page_mut(root) = Page::with_cells(root_kind, right, [root_cell.as_slice()]);
            return;
        };
        *pager.page_mut(step.page) = left_page;
        cell = interior_cell(cell_key(kind, &separator), step.page);
        pager.page_mut(parent.page).set_child(parent.index, right);
        step = parent;
    }
}

/// Splits a page with one more cell at `step.index` into a left page, a cell
/// that holds the separator, and a right page that will be page `right`.
fn split(page: &Page, step: &Step, cell: &[u8], right: u32) -> (Page, Vec<u8>, Page) {
    let kind = page.tree_kind();
    let mut cells: Vec<&[u8]> = page.cells().collect();
    let appended = step.last && step.index == cells.len();
    cells.insert(step.index, cell);
    let mut left_count = if appended {
        cells.len() - 1
    } else {
        half(&cells)
    };
    if kind.is_leaf() {
        let (left, rest) = cells.split_at(left_count);
        return (
            Page::with_cells(kind, right, left.iter().copied()),
            left[left_count - 1].to_vec(),
            Page::with_cells(kind, page.link(), rest.iter().copied()),
        );
    }
    // The left part gives its last cell away and must keep one.
    left_count = left_count.max(2);
    let (left, rest) = cells.split_at(left_count);
    let (&separator, left) = left.split_last().expect("the left part has cells");
    let left_link = Page::with_cells(kind, 0, [separator]).child(0);
    (
        Page::with_cells(kind, left_link, left.iter().copied()),
        separator.to_vec(),
        Page::with_cells(kind, page.link(), rest.iter().copied()),
    )
}

/// The length of the shortest prefix with at least half of the bytes, which
/// leaves at least one cell.
fn half(cells: &[&[u8]]) -> usize {
    let size = |cell: &&[u8]| cell.len() + 2;
    let total: usize = cells.iter().map(size).sum();
    let mut prefix = 0;
    let shortest = cells
        .iter()
        .position(|cell| {
            prefix += size(cell);
            2 * prefix >= total
        })
        .map_or(cells.len(), |index| index + 1);
    shortest.min(cells.len() - 1)
}

/// Frees every page of a tree, children first.
pub fn free_tree(pager: &mut Pager, root: u32) {
    let page = pager.page(root);
    if !page.is_leaf() {
        let children: Vec<u32> = (0..=page.cell_count())
            .map(|index| page.child(index))
            .collect();
        for child in children {
            free_tree(pager, child);
        }
    }
    pager.free(root);
}

/// Calls `visit` for each row of a table in rowid order.
pub fn for_each_row(
    pager: &Pager,
    root: u32,
    mut visit: impl FnMut(i64, &[u8]) -> Result<()>,
) -> Result<()> {
    let mut cursor = first(pager, root);
    while let Some((rowid, row)) = cursor.next_row(pager) {
        visit(rowid, row)?;
    }
    Ok(())
}
