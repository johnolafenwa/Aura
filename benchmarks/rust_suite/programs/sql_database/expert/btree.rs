//! B+trees over the pager. A tree is named by its root page, which never
//! changes.

use crate::page::{interior_cell, Page, INDEX_INTERIOR, INDEX_LEAF, TABLE_INTERIOR, TABLE_LEAF};
use crate::pager::Pager;

/// A place in a leaf. It may be past the last cell of its page.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub page: u32,
    pub index: u32,
}

impl Place {
    /// The leaf and cell at this place, after moving over exhausted leaves.
    #[inline]
    pub fn settle<'p>(&mut self, pager: &'p Pager) -> Option<(&'p Page, usize)> {
        loop {
            let page = pager.page(self.page);
            if (self.index as usize) < page.cell_count() {
                return Some((page, self.index as usize));
            }
            if page.link() == 0 {
                return None;
            }
            *self = Place {
                page: page.link(),
                index: 0,
            };
        }
    }

    pub fn advance(&mut self) {
        self.index += 1;
    }
}

/// The deepest tree has far fewer levels: an interior page has at least two
/// children and there are at most 2^32 pages.
const MAX_DEPTH: usize = 40;

/// The way from a root to a leaf, for an insert that may split. It holds until
/// its tree changes.
pub struct Path {
    steps: [Place; MAX_DEPTH],
    depth: usize,
}

impl Path {
    pub fn new() -> Path {
        Path {
            steps: [Place { page: 0, index: 0 }; MAX_DEPTH],
            depth: 0,
        }
    }

    /// The place in the leaf.
    #[inline]
    pub fn leaf(&self) -> Place {
        self.steps[self.depth - 1]
    }

    #[inline]
    fn descend(&mut self, pager: &Pager, root: u32, find: impl Fn(&Page) -> usize) {
        let mut number = root;
        self.depth = 0;
        loop {
            let page = pager.page(number);
            let index = find(page);
            self.steps[self.depth] = Place {
                page: number,
                index: index as u32,
            };
            self.depth += 1;
            if page.is_leaf() {
                return;
            }
            number = page.child(index);
        }
    }

    /// Goes to the first row whose rowid is at least `rowid`, and tells whether
    /// it is equal.
    #[inline]
    pub fn seek_row(&mut self, pager: &Pager, root: u32, rowid: i64) -> bool {
        self.descend(pager, root, |page| page.find_rowid(rowid));
        let Place { page, index } = self.leaf();
        let leaf = pager.page(page);
        (index as usize) < leaf.cell_count() && leaf.rowid(index as usize) == rowid
    }

    /// Goes past the last row and returns its rowid.
    pub fn seek_end(&mut self, pager: &Pager, root: u32) -> Option<i64> {
        self.descend(pager, root, Page::cell_count);
        let Place { page, index } = self.leaf();
        match index {
            // Deletes can leave the last leaf empty.
            0 => last_rowid(pager, root),
            _ => Some(pager.page(page).rowid(index as usize - 1)),
        }
    }

    /// Goes to the first entry whose key is at least `key`.
    #[inline]
    pub fn seek_key(&mut self, pager: &Pager, root: u32, key: &[u8]) {
        self.descend(pager, root, |page| page.find_key(key));
    }
}

#[inline]
fn seek(pager: &Pager, root: u32, find: impl Fn(&Page) -> usize) -> Place {
    let mut number = root;
    loop {
        let page = pager.page(number);
        let index = find(page);
        if page.is_leaf() {
            return Place {
                page: number,
                index: index as u32,
            };
        }
        number = page.child(index);
    }
}

pub fn first(pager: &Pager, root: u32) -> Place {
    seek(pager, root, |_| 0)
}

/// The first row whose rowid is at least `rowid`.
#[inline]
pub fn seek_row(pager: &Pager, root: u32, rowid: i64) -> Place {
    seek(pager, root, |page| page.find_rowid(rowid))
}

/// The first entry whose key is at least `key`.
#[inline]
pub fn seek_key(pager: &Pager, root: u32, key: &[u8]) -> Place {
    seek(pager, root, |page| page.find_key(key))
}

#[inline]
pub fn find_row(pager: &Pager, root: u32, rowid: i64) -> Option<Place> {
    let place = seek_row(pager, root, rowid);
    is_row(pager, place, rowid).then_some(place)
}

/// Like `find_row`, but first tries a place near which the row may be. `hint`
/// must have been in a leaf of the same tree, which it then still is.
#[inline]
pub fn find_row_near(pager: &Pager, root: u32, rowid: i64, hint: Place) -> Option<Place> {
    if is_row(pager, hint, rowid) {
        Some(hint)
    } else {
        find_row(pager, root, rowid)
    }
}

/// Whether a place holds a row. A root that was a leaf may have split.
#[inline]
fn is_row(pager: &Pager, place: Place, rowid: i64) -> bool {
    let page = pager.page(place.page);
    page.kind() == TABLE_LEAF
        && (place.index as usize) < page.cell_count()
        && page.rowid(place.index as usize) == rowid
}

/// The largest rowid of a table whose last leaf may be empty.
#[cold]
fn last_rowid(pager: &Pager, root: u32) -> Option<i64> {
    let page = pager.page(root);
    let count = page.cell_count();
    if page.is_leaf() {
        return Some(page.rowid(count.checked_sub(1)?));
    }
    (0..=count)
        .rev()
        .find_map(|index| last_rowid(pager, page.child(index)))
}

/// Replaces the row at `place`. `cell` is its whole new cell.
#[inline]
pub fn update_row(pager: &mut Pager, root: u32, place: Place, rowid: i64, cell: &[u8]) {
    let page = pager.page_mut(place.page);
    let index = place.index as usize;
    if page.row(index).len() == cell.len() - 10 {
        page.replace_row(index, &cell[10..]);
        return;
    }
    page.remove_cell(index);
    // The row belongs where it was.
    if !page.insert_cell(index, cell) {
        let mut path = Path::new();
        path.seek_row(pager, root, rowid);
        insert(pager, &path, cell);
    }
}

pub fn delete_at(pager: &mut Pager, place: Place) {
    pager.page_mut(place.page).remove_cell(place.index as usize);
}

/// Whether an index leaf holds a key at a place.
#[inline]
fn is_key(pager: &Pager, place: Place, key: &[u8]) -> bool {
    let page = pager.page(place.page);
    page.kind() == INDEX_LEAF
        && (place.index as usize) < page.cell_count()
        && page.key(place.index as usize) == key
}

/// Finds a key, first at `hint`, a place in the same tree.
pub fn find_key_near(pager: &Pager, root: u32, key: &[u8], hint: Place) -> Option<Place> {
    if is_key(pager, hint, key) {
        return Some(hint);
    }
    let place = seek_key(pager, root, key);
    is_key(pager, place, key).then_some(place)
}

/// Deletes a key that `find_key_near` finds, and leaves its place in `hint`.
pub fn delete_key(pager: &mut Pager, root: u32, key: &[u8], hint: &mut Place) {
    if let Some(place) = find_key_near(pager, root, key, *hint) {
        delete_at(pager, place);
        *hint = place;
    }
}

/// Puts a cell where `path` leads.
#[inline]
pub fn insert(pager: &mut Pager, path: &Path, cell: &[u8]) {
    let Place { page, index } = path.leaf();
    if !pager.page_mut(page).insert_cell(index as usize, cell) {
        split_and_insert(pager, path, cell);
    }
}

#[cold]
fn split_and_insert(pager: &mut Pager, path: &Path, cell: &[u8]) {
    let mut cell = cell.to_vec();
    let mut depth = path.depth - 1;
    loop {
        let Place {
            page: number,
            index,
        } = path.steps[depth];
        let index = index as usize;
        if depth < path.depth - 1 && pager.page_mut(number).insert_cell(index, &cell) {
            return;
        }
        // The levels above still have the cells the path was made with.
        let is_last = path.steps[..depth]
            .iter()
            .all(|step| step.index as usize == pager.page(step.page).cell_count());
        let old = pager.page(number).clone();
        let kind = old.kind();
        let right = pager.allocate(kind);
        let (left_link, left_count, separator) = divide(&old, index, &cell, is_last, right);
        // The cells with the new one in its place.
        let cell_at = |at: usize| match at.cmp(&index) {
            std::cmp::Ordering::Less => old.cell(at),
            std::cmp::Ordering::Equal => cell.as_slice(),
            std::cmp::Ordering::Greater => old.cell(at - 1),
        };
        pager
            .page_mut(right)
            .rewrite(old.link(), (separator + 1..=old.cell_count()).map(cell_at));
        // The left part of a root moves, so that the root keeps its number.
        let left = if depth == 0 {
            pager.allocate(kind)
        } else {
            number
        };
        pager
            .page_mut(left)
            .rewrite(left_link, (0..left_count).map(cell_at));
        let parent_cell = interior_cell(kind, cell_at(separator), left);
        if depth == 0 {
            let root = pager.page_mut(number);
            root.reset(if kind <= TABLE_LEAF {
                TABLE_INTERIOR
            } else {
                INDEX_INTERIOR
            });
            root.rewrite(right, std::iter::once(parent_cell.as_slice()));
            return;
        }
        depth -= 1;
        let parent = path.steps[depth];
        pager
            .page_mut(parent.page)
            .set_child(parent.index as usize, right);
        cell = parent_cell;
    }
}

/// Decides a split of `page` with `cell` at `index`. Returns the left page's
/// link and number of cells, and the position of the separator's cell. The
/// right page takes the cells after that one.
fn divide(
    page: &Page,
    index: usize,
    cell: &[u8],
    is_last: bool,
    right: u32,
) -> (u32, usize, usize) {
    let count = page.cell_count() + 1;
    let size = |at: usize| match at.cmp(&index) {
        std::cmp::Ordering::Less => page.cell(at).len() + 2,
        std::cmp::Ordering::Equal => cell.len() + 2,
        std::cmp::Ordering::Greater => page.cell(at - 1).len() + 2,
    };
    let left_part = if is_last && index == count - 1 {
        count - 1
    } else {
        // The shortest prefix with at least half of the bytes.
        let total: usize = (0..count).map(size).sum();
        let (mut prefix, mut length) = (0, 0);
        while 2 * prefix < total {
            prefix += size(length);
            length += 1;
        }
        length.min(count - 1)
    };
    if page.is_leaf() {
        return (right, left_part, left_part - 1);
    }
    // The left part gives its last cell away and must keep one.
    let separator = left_part.max(2) - 1;
    let child_offset = if page.kind() == TABLE_INTERIOR { 8 } else { 0 };
    let link = match separator.cmp(&index) {
        std::cmp::Ordering::Less => page.child(separator),
        std::cmp::Ordering::Greater => page.child(separator - 1),
        std::cmp::Ordering::Equal => {
            let bytes = cell[child_offset..child_offset + 4].try_into();
            u32::from_le_bytes(bytes.expect("four bytes"))
        }
    };
    (link, separator, separator)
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
