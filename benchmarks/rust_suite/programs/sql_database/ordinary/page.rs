//! The layout of one 4,096-byte page.

use std::ops::Range;

pub const PAGE_SIZE: usize = 4096;
const CELL_OFFSETS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    TableInterior = 1,
    TableLeaf = 2,
    IndexInterior = 3,
    IndexLeaf = 4,
    Free = 5,
}

impl PageKind {
    pub fn is_leaf(self) -> bool {
        matches!(self, PageKind::TableLeaf | PageKind::IndexLeaf)
    }
}

/// A tree key. A tree holds one variant only, so the derived order between
/// variants is never used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key<'a> {
    Rowid(i64),
    Bytes(&'a [u8]),
}

#[derive(Clone)]
pub struct Page(pub [u8; PAGE_SIZE]);

impl Page {
    pub fn zeroed() -> Page {
        Page([0; PAGE_SIZE])
    }

    pub fn new(kind: PageKind) -> Page {
        let mut page = Page::zeroed();
        page.0[0] = kind as u8;
        page.set_cell_start(PAGE_SIZE);
        page
    }

    /// A page of `kind` that holds `cells` in order, the first one highest.
    pub fn with_cells<'a>(
        kind: PageKind,
        link: u32,
        cells: impl IntoIterator<Item = &'a [u8]>,
    ) -> Page {
        let mut page = Page::new(kind);
        page.set_link(link);
        for (index, cell) in cells.into_iter().enumerate() {
            page.place_cell(index, cell);
        }
        page
    }

    pub fn u16_at(&self, offset: usize) -> usize {
        u16::from_le_bytes([self.0[offset], self.0[offset + 1]]) as usize
    }

    pub fn set_u16(&mut self, offset: usize, value: usize) {
        self.0[offset..offset + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }

    pub fn u32_at(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.0[offset..offset + 4].try_into().unwrap())
    }

    pub fn set_u32(&mut self, offset: usize, value: u32) {
        self.0[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub fn kind(&self) -> Option<PageKind> {
        match self.0[0] {
            1 => Some(PageKind::TableInterior),
            2 => Some(PageKind::TableLeaf),
            3 => Some(PageKind::IndexInterior),
            4 => Some(PageKind::IndexLeaf),
            5 => Some(PageKind::Free),
            _ => None,
        }
    }

    /// The kind of a page that was checked when the database was opened.
    pub fn tree_kind(&self) -> PageKind {
        self.kind().expect("a page in a tree has a valid kind")
    }

    pub fn is_leaf(&self) -> bool {
        self.tree_kind().is_leaf()
    }

    pub fn cell_count(&self) -> usize {
        self.u16_at(2)
    }

    fn cell_start(&self) -> usize {
        self.u16_at(4)
    }

    fn set_cell_start(&mut self, start: usize) {
        self.set_u16(4, start);
    }

    fn dead_bytes(&self) -> usize {
        self.u16_at(6)
    }

    /// The next leaf, the rightmost child, or the next free page.
    pub fn link(&self) -> u32 {
        self.u32_at(8)
    }

    pub fn set_link(&mut self, page: u32) {
        self.set_u32(8, page);
    }

    fn cell_offset(&self, index: usize) -> usize {
        self.u16_at(CELL_OFFSETS + 2 * index)
    }

    fn cell_range(&self, index: usize) -> Range<usize> {
        let start = self.cell_offset(index);
        let length = match self.tree_kind() {
            PageKind::TableInterior => 12,
            PageKind::TableLeaf => 10 + self.u16_at(start + 8),
            PageKind::IndexInterior => 6 + self.u16_at(start + 4),
            PageKind::IndexLeaf => 2 + self.u16_at(start),
            PageKind::Free => unreachable!("a free page has no cells"),
        };
        start..start + length
    }

    pub fn cell(&self, index: usize) -> &[u8] {
        &self.0[self.cell_range(index)]
    }

    pub fn cells(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.cell_count()).map(|index| self.cell(index))
    }

    pub fn key(&self, index: usize) -> Key<'_> {
        cell_key(self.tree_kind(), self.cell(index))
    }

    /// The row of a table leaf cell.
    pub fn row(&self, index: usize) -> &[u8] {
        &self.cell(index)[10..]
    }

    pub fn row_mut(&mut self, index: usize) -> &mut [u8] {
        let range = self.cell_range(index);
        &mut self.0[range.start + 10..range.end]
    }

    /// The child an interior page's pointer `index` leads to. The one after
    /// the last cell is the rightmost child.
    pub fn child(&self, index: usize) -> u32 {
        if index == self.cell_count() {
            self.link()
        } else {
            self.u32_at(self.child_offset(index))
        }
    }

    pub fn set_child(&mut self, index: usize, child: u32) {
        if index == self.cell_count() {
            self.set_link(child);
        } else {
            self.set_u32(self.child_offset(index), child);
        }
    }

    fn child_offset(&self, index: usize) -> usize {
        let in_cell = if self.tree_kind() == PageKind::TableInterior {
            8
        } else {
            0
        };
        self.cell_offset(index) + in_cell
    }

    /// The first cell whose key is at least `key`, or the number of cells.
    pub fn lower_bound(&self, key: Key) -> usize {
        let (mut low, mut high) = (0, self.cell_count());
        while low < high {
            let middle = (low + high) / 2;
            if self.key(middle) < key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// Puts a cell at `index` if there is room, compacting when that helps.
    pub fn insert_cell(&mut self, index: usize, cell: &[u8]) -> bool {
        let needed = CELL_OFFSETS + 2 * (self.cell_count() + 1) + cell.len();
        if needed > self.cell_start() {
            if needed > self.cell_start() + self.dead_bytes() {
                return false;
            }
            *self = Page::with_cells(self.tree_kind(), self.link(), self.cells());
        }
        self.place_cell(index, cell);
        true
    }

    fn place_cell(&mut self, index: usize, cell: &[u8]) {
        let count = self.cell_count();
        let start = self.cell_start() - cell.len();
        self.0[start..start + cell.len()].copy_from_slice(cell);
        let slot = CELL_OFFSETS + 2 * index;
        self.0.copy_within(slot..CELL_OFFSETS + 2 * count, slot + 2);
        self.set_u16(slot, start);
        self.set_u16(2, count + 1);
        self.set_cell_start(start);
    }

    pub fn remove_cell(&mut self, index: usize) {
        let count = self.cell_count();
        let size = self.cell_range(index).len();
        let slot = CELL_OFFSETS + 2 * index;
        self.0.copy_within(slot + 2..CELL_OFFSETS + 2 * count, slot);
        self.set_u16(2, count - 1);
        if count == 1 {
            self.set_cell_start(PAGE_SIZE);
            self.set_u16(6, 0);
        } else {
            let dead = self.dead_bytes() + size;
            self.set_u16(6, dead);
        }
    }

    /// Whether every cell and link lies where it can be read. `pages` is the
    /// size of the database.
    pub fn is_well_formed(&self, pages: u32) -> bool {
        let Some(kind) = self.kind() else {
            return false;
        };
        if self.link() >= pages {
            return false;
        }
        if kind == PageKind::Free {
            return true;
        }
        let header = match kind {
            PageKind::TableInterior => 12,
            PageKind::TableLeaf => 10,
            PageKind::IndexInterior => 6,
            _ => 2,
        };
        let count = self.cell_count();
        let offsets_end = CELL_OFFSETS + 2 * count;
        offsets_end <= self.cell_start()
            && self.cell_start() <= PAGE_SIZE
            && (0..count).all(|index| {
                let start = self.cell_offset(index);
                start >= self.cell_start()
                    && start + header <= PAGE_SIZE
                    && self.cell_range(index).end <= PAGE_SIZE
                    && (kind.is_leaf() || self.child(index) < pages)
            })
    }
}

pub fn cell_key(kind: PageKind, cell: &[u8]) -> Key<'_> {
    match kind {
        PageKind::TableInterior | PageKind::TableLeaf => {
            Key::Rowid(i64::from_le_bytes(cell[..8].try_into().unwrap()))
        }
        PageKind::IndexInterior => Key::Bytes(&cell[6..]),
        PageKind::IndexLeaf => Key::Bytes(&cell[2..]),
        PageKind::Free => unreachable!("a free page has no cells"),
    }
}

pub fn table_leaf_cell(rowid: i64, row: &[u8]) -> Vec<u8> {
    let mut cell = Vec::with_capacity(10 + row.len());
    cell.extend_from_slice(&rowid.to_le_bytes());
    cell.extend_from_slice(&(row.len() as u16).to_le_bytes());
    cell.extend_from_slice(row);
    cell
}

pub fn index_leaf_cell(key: &[u8]) -> Vec<u8> {
    let mut cell = Vec::with_capacity(2 + key.len());
    cell.extend_from_slice(&(key.len() as u16).to_le_bytes());
    cell.extend_from_slice(key);
    cell
}

pub fn interior_cell(key: Key, child: u32) -> Vec<u8> {
    let mut cell = Vec::new();
    match key {
        Key::Rowid(rowid) => {
            cell.extend_from_slice(&rowid.to_le_bytes());
            cell.extend_from_slice(&child.to_le_bytes());
        }
        Key::Bytes(bytes) => {
            cell.extend_from_slice(&child.to_le_bytes());
            cell.extend_from_slice(&index_leaf_cell(bytes));
        }
    }
    cell
}
