//! The layout of one 4,096-byte page.
//!
//! The accessors don't check bounds in release builds. That is sound because
//! `is_well_formed` holds for every page when a database is opened, and every
//! change here keeps it.

use std::cmp::Ordering;

pub const PAGE_SIZE: usize = 4096;
const CELL_OFFSETS: usize = 12;

pub const TABLE_INTERIOR: u8 = 1;
pub const TABLE_LEAF: u8 = 2;
pub const INDEX_INTERIOR: u8 = 3;
pub const INDEX_LEAF: u8 = 4;
pub const FREE: u8 = 5;

#[derive(Clone)]
#[repr(C, align(4096))]
pub struct Page(pub [u8; PAGE_SIZE]);

impl Page {
    pub fn zeroed() -> Page {
        Page([0; PAGE_SIZE])
    }

    pub fn new(kind: u8) -> Page {
        let mut page = Page::zeroed();
        page.reset(kind);
        page
    }

    /// Makes this an empty page of `kind`.
    pub fn reset(&mut self, kind: u8) {
        self.0.fill(0);
        self.0[0] = kind;
        self.set_u16(4, PAGE_SIZE);
    }

    #[inline]
    fn read<const N: usize>(&self, offset: usize) -> [u8; N] {
        debug_assert!(offset + N <= PAGE_SIZE);
        // SAFETY: offsets come from a well-formed page.
        unsafe { self.0.as_ptr().add(offset).cast::<[u8; N]>().read() }
    }

    #[inline]
    fn write<const N: usize>(&mut self, offset: usize, bytes: [u8; N]) {
        debug_assert!(offset + N <= PAGE_SIZE);
        // SAFETY: as in `read`.
        unsafe {
            self.0
                .as_mut_ptr()
                .add(offset)
                .cast::<[u8; N]>()
                .write(bytes)
        }
    }

    #[inline]
    fn slice(&self, offset: usize, length: usize) -> &[u8] {
        debug_assert!(offset + length <= PAGE_SIZE);
        // SAFETY: as in `read`.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().add(offset), length) }
    }

    #[inline]
    pub fn u16_at(&self, offset: usize) -> usize {
        u16::from_le_bytes(self.read(offset)) as usize
    }

    #[inline]
    pub fn set_u16(&mut self, offset: usize, value: usize) {
        self.write(offset, (value as u16).to_le_bytes());
    }

    #[inline]
    pub fn u32_at(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.read(offset))
    }

    #[inline]
    pub fn set_u32(&mut self, offset: usize, value: u32) {
        self.write(offset, value.to_le_bytes());
    }

    #[inline]
    pub fn kind(&self) -> u8 {
        self.0[0]
    }

    /// Whether a tree page is a leaf. Leaf kinds are even.
    #[inline]
    pub fn is_leaf(&self) -> bool {
        self.0[0] & 1 == 0
    }

    pub fn is_table(&self) -> bool {
        self.0[0] <= TABLE_LEAF
    }

    #[inline]
    pub fn cell_count(&self) -> usize {
        self.u16_at(2)
    }

    #[inline]
    fn cell_start(&self) -> usize {
        self.u16_at(4)
    }

    #[inline]
    fn dead_bytes(&self) -> usize {
        self.u16_at(6)
    }

    /// The next leaf, the rightmost child, or the next free page.
    #[inline]
    pub fn link(&self) -> u32 {
        self.u32_at(8)
    }

    #[inline]
    pub fn set_link(&mut self, page: u32) {
        self.set_u32(8, page);
    }

    #[inline]
    fn cell_offset(&self, index: usize) -> usize {
        self.u16_at(CELL_OFFSETS + 2 * index)
    }

    fn cell_length(&self, start: usize) -> usize {
        match self.kind() {
            TABLE_INTERIOR => 12,
            TABLE_LEAF => 10 + self.u16_at(start + 8),
            INDEX_INTERIOR => 6 + self.u16_at(start + 4),
            _ => 2 + self.u16_at(start),
        }
    }

    pub fn cell(&self, index: usize) -> &[u8] {
        let start = self.cell_offset(index);
        self.slice(start, self.cell_length(start))
    }

    /// The rowid of a table page's cell.
    #[inline]
    pub fn rowid(&self, index: usize) -> i64 {
        i64::from_le_bytes(self.read(self.cell_offset(index)))
    }

    /// The key of an index page's cell.
    #[inline]
    pub fn key(&self, index: usize) -> &[u8] {
        let start = self.cell_offset(index) + if self.is_leaf() { 0 } else { 4 };
        self.slice(start + 2, self.u16_at(start))
    }

    /// The row of a table leaf's cell.
    #[inline]
    pub fn row(&self, index: usize) -> &[u8] {
        let start = self.cell_offset(index);
        self.slice(start + 10, self.u16_at(start + 8))
    }

    /// Writes over a row with one of the same length.
    #[inline]
    pub fn replace_row(&mut self, index: usize, row: &[u8]) {
        let start = self.cell_offset(index) + 10;
        self.0[start..start + row.len()].copy_from_slice(row);
    }

    /// The child an interior page's pointer `index` leads to. The one after
    /// the last cell is the rightmost child.
    #[inline]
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

    #[inline]
    fn child_offset(&self, index: usize) -> usize {
        self.cell_offset(index) + if self.kind() == TABLE_INTERIOR { 8 } else { 0 }
    }

    /// The first cell of a table page whose rowid is at least `rowid`.
    #[inline]
    pub fn find_rowid(&self, rowid: i64) -> usize {
        let count = self.cell_count();
        if count == 0 || rowid <= self.rowid(0) {
            return 0;
        }
        // Rowids are often consecutive in a leaf.
        let guess = rowid.wrapping_sub(self.rowid(0)) as u64 as usize;
        if guess < count && self.rowid(guess) == rowid {
            return guess;
        }
        // The first cell is less than `rowid`; keep `base` on such a cell.
        let (mut base, mut size) = (0, count);
        while size > 1 {
            let half = size / 2;
            if self.rowid(base + half) < rowid {
                base += half;
            }
            size -= half;
        }
        base + 1
    }

    /// The first cell of an index page whose key is at least `key`.
    #[inline]
    pub fn find_key(&self, key: &[u8]) -> usize {
        let (mut base, mut size) = (0, self.cell_count());
        let shift = if self.is_leaf() { 0 } else { 4 };
        while size > 0 {
            let half = size / 2;
            let start = self.cell_offset(base + half) + shift;
            let cell_key = self.slice(start + 2, self.u16_at(start));
            if compare_keys(cell_key, key) == Ordering::Less {
                base += half + 1;
                size -= half + 1;
            } else {
                size = half;
            }
        }
        base
    }

    /// Puts a cell at `index` if there is room, compacting when that helps.
    #[inline]
    pub fn insert_cell(&mut self, index: usize, cell: &[u8]) -> bool {
        let needed = CELL_OFFSETS + 2 * (self.cell_count() + 1) + cell.len();
        if needed > self.cell_start() {
            if needed > self.cell_start() + self.dead_bytes() {
                return false;
            }
            self.compact();
        }
        self.place_cell(index, cell);
        true
    }

    #[cold]
    fn compact(&mut self) {
        let old = self.clone();
        self.rewrite(
            old.link(),
            (0..old.cell_count()).map(|index| old.cell(index)),
        );
    }

    /// Makes the page hold `cells` in order, the first one highest.
    pub fn rewrite<'c>(&mut self, link: u32, cells: impl Iterator<Item = &'c [u8]>) {
        self.reset(self.kind());
        self.set_link(link);
        for (index, cell) in cells.enumerate() {
            self.place_cell(index, cell);
        }
    }

    #[inline]
    fn place_cell(&mut self, index: usize, cell: &[u8]) {
        let count = self.cell_count();
        let start = self.cell_start() - cell.len();
        let slot = CELL_OFFSETS + 2 * index;
        debug_assert!(index <= count && start >= CELL_OFFSETS + 2 * (count + 1));
        // SAFETY: the caller found room for the cell and one more offset.
        unsafe {
            let base = self.0.as_mut_ptr();
            std::ptr::copy_nonoverlapping(cell.as_ptr(), base.add(start), cell.len());
            std::ptr::copy(base.add(slot), base.add(slot + 2), 2 * (count - index));
        }
        self.set_u16(slot, start);
        self.set_u16(2, count + 1);
        self.set_u16(4, start);
    }

    pub fn remove_cell(&mut self, index: usize) {
        let count = self.cell_count();
        let size = self.cell_length(self.cell_offset(index));
        let slot = CELL_OFFSETS + 2 * index;
        self.0.copy_within(slot + 2..CELL_OFFSETS + 2 * count, slot);
        self.set_u16(2, count - 1);
        if count == 1 {
            self.set_u16(4, PAGE_SIZE);
            self.set_u16(6, 0);
        } else {
            self.set_u16(6, self.dead_bytes() + size);
        }
    }

    /// Whether every cell and link lies where it can be read. `pages` is the
    /// size of the database.
    pub fn is_well_formed(&self, pages: u32) -> bool {
        let header = match self.kind() {
            TABLE_INTERIOR => 12,
            TABLE_LEAF => 10,
            INDEX_INTERIOR => 6,
            INDEX_LEAF => 2,
            FREE => return self.link() < pages,
            _ => return false,
        };
        let count = self.cell_count();
        let first_cell = self.cell_start();
        self.link() < pages
            && CELL_OFFSETS + 2 * count <= first_cell
            && first_cell <= PAGE_SIZE
            && (0..count).all(|index| {
                let start = self.cell_offset(index);
                start >= first_cell
                    && start + header <= PAGE_SIZE
                    && start + self.cell_length(start) <= PAGE_SIZE
                    && (self.is_leaf() || self.child(index) < pages)
            })
    }
}

/// Compares two keys as bytes, eight at a time.
#[inline]
pub fn compare_keys(a: &[u8], b: &[u8]) -> Ordering {
    let common = a.len().min(b.len());
    let mut at = 0;
    while at + 8 <= common {
        // SAFETY: `at + 8` is within both slices.
        let (x, y) = unsafe {
            (
                a.as_ptr().add(at).cast::<u64>().read_unaligned(),
                b.as_ptr().add(at).cast::<u64>().read_unaligned(),
            )
        };
        if x != y {
            return u64::from_be(x).cmp(&u64::from_be(y));
        }
        at += 8;
    }
    a[at..].cmp(&b[at..])
}

/// The interior cell with the key of `cell`, which is from a page of `kind`.
pub fn interior_cell(kind: u8, cell: &[u8], child: u32) -> Vec<u8> {
    let child = child.to_le_bytes();
    match kind {
        TABLE_INTERIOR | TABLE_LEAF => [&cell[..8], &child[..]].concat(),
        INDEX_INTERIOR => [&child[..], &cell[4..]].concat(),
        _ => [&child[..], cell].concat(),
    }
}
