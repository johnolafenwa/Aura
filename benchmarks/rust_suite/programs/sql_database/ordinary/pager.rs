//! All pages in memory, the free list, and transactions over them.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::page::{Page, PageKind, PAGE_SIZE};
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
    pages: Vec<Box<Page>>,
    /// The committed contents of each page the transaction changed, or `None`
    /// for a page it added.
    originals: BTreeMap<u32, Option<Box<Page>>>,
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
            pages,
            originals: BTreeMap::new(),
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
        self.pages = vec![Box::new(header), Box::new(Page::new(PageKind::TableLeaf))];
        self.originals = BTreeMap::from([(0, None), (1, None)]);
        self.commit()
    }

    /// Checks what the rest of the program relies on when it reads pages.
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

    pub fn page(&self, number: u32) -> &Page {
        &self.pages[number as usize]
    }

    /// A page to change. Its committed contents are kept for a rollback.
    pub fn page_mut(&mut self, number: u32) -> &mut Page {
        let page = &mut self.pages[number as usize];
        self.originals
            .entry(number)
            .or_insert_with(|| Some(page.clone()));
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

    pub fn allocate(&mut self, kind: PageKind) -> u32 {
        let number = self.first_free();
        if number != 0 {
            let next = self.page(number).link();
            let header = self.page_mut(0);
            header.set_u32(FIRST_FREE, next);
            let free = header.u32_at(FREE_COUNT) - 1;
            header.set_u32(FREE_COUNT, free);
            *self.page_mut(number) = Page::new(kind);
            return number;
        }
        let number = self.page_count();
        self.pages.push(Box::new(Page::new(kind)));
        self.originals.entry(number).or_insert(None);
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
        *page = Page::zeroed();
        page.0[0] = PageKind::Free as u8;
        page.set_link(next);
    }

    pub fn commit(&mut self) -> Result<()> {
        if self.originals.is_empty() {
            return Ok(());
        }
        let changed = self
            .originals
            .keys()
            .map(|&number| (number, &*self.pages[number as usize]));
        self.wal.commit(changed, self.pages.len() as u32)?;
        self.originals.clear();
        self.committed_pages = self.pages.len();
        Ok(())
    }

    pub fn rollback(&mut self) {
        for (number, original) in std::mem::take(&mut self.originals) {
            if let Some(original) = original {
                self.pages[number as usize] = original;
            }
        }
        self.pages.truncate(self.committed_pages);
    }

    pub fn checkpoint(&mut self) -> Result<()> {
        let temporary = self.directory.join("data.tmp");
        let mut writer = BufWriter::with_capacity(64 * PAGE_SIZE, File::create(&temporary)?);
        for page in &self.pages {
            writer.write_all(&page.0)?;
        }
        writer.into_inner().map_err(|_| Error::Io)?.sync_all()?;
        fs::rename(&temporary, self.directory.join("data.db"))?;
        self.wal.restart()
    }
}

fn read_data_file(path: &Path) -> Result<Vec<Box<Page>>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let (pages, partial) = bytes.as_chunks::<PAGE_SIZE>();
    if !partial.is_empty() || !bytes.starts_with(MAGIC) {
        return Err(Error::Corrupt);
    }
    Ok(pages.iter().map(|page| Box::new(Page(*page))).collect())
}
