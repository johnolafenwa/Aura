//! All pages in memory, the free list, and transactions over them.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::page::{self, Page, PAGE_SIZE};
use crate::wal::Wal;

const MAGIC: &[u8; 8] = b"AURASQL1";

/// Offsets of the fields of page 0.
const PAGE_COUNT: usize = 8;
const FIRST_FREE: usize = 12;
const FREE_COUNT: usize = 16;
const CATALOG_ROOT: usize = 20;
const CATALOG_SEQUENCE: usize = 24;

pub struct Pager {
    directory: PathBuf,
    pages: Vec<Page>,
    /// Whether the transaction changed each page.
    is_changed: Vec<bool>,
    changed: Vec<u32>,
    /// The committed contents of each page in `original_numbers`. These are
    /// the changed pages that were there before.
    originals: Vec<Page>,
    original_numbers: Vec<u32>,
    committed_pages: usize,
    wal: Wal,
}

impl Pager {
    pub fn open(directory: &Path) -> Result<Pager> {
        let mut pages = read_data_file(&directory.join("data.db"))?;
        let wal = Wal::open(&directory.join("data.wal"), &mut pages)?;
        let committed_pages = pages.len();
        let mut pager = Pager {
            directory: directory.to_path_buf(),
            is_changed: vec![false; pages.len()],
            pages,
            changed: Vec::new(),
            originals: Vec::new(),
            original_numbers: Vec::new(),
            committed_pages,
            wal,
        };
        if pager.pages.is_empty() {
            pager.create()?;
        }
        pager.validate()?;
        Ok(pager)
    }

    /// Makes a new database and commits it.
    fn create(&mut self) -> Result<()> {
        let mut header = Page::zeroed();
        header.0[..8].copy_from_slice(MAGIC);
        header.set_u32(PAGE_COUNT, 2);
        header.set_u32(CATALOG_ROOT, 1);
        self.pages = vec![header, Page::new(page::TABLE_LEAF)];
        self.is_changed = vec![true; 2];
        self.changed = vec![0, 1];
        self.commit()
    }

    /// Checks what the unchecked page accessors rely on.
    fn validate(&self) -> Result<()> {
        let header = &self.pages[0];
        let count = self.pages.len() as u32;
        let sound = header.0.starts_with(MAGIC)
            && header.u32_at(PAGE_COUNT) == count
            && header.u32_at(FIRST_FREE) < count
            && (1..count).contains(&header.u32_at(CATALOG_ROOT))
            && self.pages[1..]
                .iter()
                .all(|page| page.is_well_formed(count));
        if sound {
            Ok(())
        } else {
            Err(Error::Corrupt)
        }
    }

    #[inline]
    pub fn page(&self, number: u32) -> &Page {
        debug_assert!((number as usize) < self.pages.len());
        // SAFETY: links and roots are checked when the database is opened, and
        // later ones come from `allocate`.
        unsafe { self.pages.get_unchecked(number as usize) }
    }

    /// A page to change. Its committed contents are kept for a rollback.
    #[inline]
    pub fn page_mut(&mut self, number: u32) -> &mut Page {
        let page = &mut self.pages[number as usize];
        if !self.is_changed[number as usize] {
            self.is_changed[number as usize] = true;
            self.changed.push(number);
            self.original_numbers.push(number);
            self.originals.extend_from_slice(std::slice::from_ref(page));
        }
        page
    }

    pub fn page_count(&self) -> u32 {
        self.pages.len() as u32
    }

    pub fn first_free(&self) -> u32 {
        self.pages[0].u32_at(FIRST_FREE)
    }

    pub fn free_count(&self) -> u32 {
        self.pages[0].u32_at(FREE_COUNT)
    }

    pub fn frame_count(&self) -> u64 {
        self.wal.frames()
    }

    pub fn catalog_root(&self) -> u32 {
        self.pages[0].u32_at(CATALOG_ROOT)
    }

    /// The rowid for the next catalog entry.
    pub fn next_catalog_rowid(&mut self) -> i64 {
        let header = self.page_mut(0);
        let rowid = header.u32_at(CATALOG_SEQUENCE) + 1;
        header.set_u32(CATALOG_SEQUENCE, rowid);
        rowid as i64
    }

    /// Returns an empty page of `kind`. References to pages end here, because
    /// the pages may move.
    pub fn allocate(&mut self, kind: u8) -> u32 {
        let number = self.first_free();
        if number != 0 {
            let next = self.page(number).link();
            let header = self.page_mut(0);
            header.set_u32(FIRST_FREE, next);
            let free = header.u32_at(FREE_COUNT) - 1;
            header.set_u32(FREE_COUNT, free);
            self.page_mut(number).reset(kind);
            return number;
        }
        let number = self.page_count();
        self.pages.push(Page::new(kind));
        self.is_changed.push(true);
        self.changed.push(number);
        self.page_mut(0).set_u32(PAGE_COUNT, number + 1);
        number
    }

    pub fn free(&mut self, number: u32) {
        let header = self.page_mut(0);
        let next = header.u32_at(FIRST_FREE);
        header.set_u32(FIRST_FREE, number);
        let free = header.u32_at(FREE_COUNT) + 1;
        header.set_u32(FREE_COUNT, free);
        let page = self.page_mut(number);
        page.0.fill(0);
        page.0[0] = page::FREE;
        page.set_link(next);
    }

    pub fn commit(&mut self) -> Result<()> {
        if self.changed.is_empty() {
            return Ok(());
        }
        self.changed.sort_unstable();
        self.wal.commit(&self.pages, &self.changed)?;
        self.committed_pages = self.pages.len();
        self.forget_changes();
        Ok(())
    }

    pub fn rollback(&mut self) {
        for (&number, original) in self.original_numbers.iter().zip(&self.originals) {
            self.pages[number as usize].clone_from(original);
        }
        self.pages.truncate(self.committed_pages);
        self.forget_changes();
    }

    fn forget_changes(&mut self) {
        self.originals.clear();
        self.original_numbers.clear();
        for number in self.changed.drain(..) {
            self.is_changed[number as usize] = false;
        }
        self.is_changed.truncate(self.pages.len());
    }

    pub fn checkpoint(&mut self) -> Result<()> {
        let temporary = self.directory.join("data.tmp");
        let mut file = File::create(&temporary)?;
        file.write_all(as_bytes(&self.pages))?;
        file.sync_all()?;
        fs::rename(&temporary, self.directory.join("data.db"))?;
        self.wal.restart()
    }
}

fn as_bytes(pages: &[Page]) -> &[u8] {
    // SAFETY: a `Page` is `PAGE_SIZE` plain bytes without padding.
    unsafe { std::slice::from_raw_parts(pages.as_ptr().cast(), pages.len() * PAGE_SIZE) }
}

fn as_bytes_mut(pages: &mut [Page]) -> &mut [u8] {
    // SAFETY: as in `as_bytes`, and every byte is valid.
    unsafe { std::slice::from_raw_parts_mut(pages.as_mut_ptr().cast(), pages.len() * PAGE_SIZE) }
}

fn read_data_file(path: &Path) -> Result<Vec<Page>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let length = file.metadata()?.len() as usize;
    if length == 0 || !length.is_multiple_of(PAGE_SIZE) {
        return Err(Error::Corrupt);
    }
    let mut pages = vec![Page::zeroed(); length / PAGE_SIZE];
    file.read_exact(as_bytes_mut(&mut pages))?;
    if pages[0].0.starts_with(MAGIC) {
        Ok(pages)
    } else {
        Err(Error::Corrupt)
    }
}
