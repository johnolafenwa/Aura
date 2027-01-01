//! Which pages of the cache are used, which can be found again, and which are free.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use crate::model::PAGE;

/// The hash before the first page.
pub const FIRST_HASH: u64 = 14_695_981_039_346_656_037;

/// The hash of all tokens up to the end of a page, from the one before the page.
pub fn next_hash(before: u64, tokens: &[u32]) -> u64 {
    tokens.iter().fold(before, |hash, &token| {
        (hash ^ u64::from(token)).wrapping_mul(1_099_511_628_211)
    })
}

#[derive(Default)]
struct Page {
    holders: usize,
    /// The hash by which the page can be found, and its own tokens.
    entered: Option<(u64, Vec<u32>)>,
    /// When it became cached.
    since: u64,
}

/// The pages that a request starts with.
pub struct Start {
    pub pages: Vec<usize>,
    /// How many of them were found in the cache.
    pub found: usize,
    /// The hash of the tokens in those.
    pub hash: u64,
}

pub struct Pool {
    pages: Vec<Page>,
    free: Vec<usize>,
    /// The pages that no request holds but can be found, by age.
    cached: BTreeMap<u64, usize>,
    found: HashMap<u64, usize>,
    clock: u64,
}

impl Pool {
    pub fn new(pages: usize) -> Self {
        Self {
            pages: (0..pages).map(|_| Page::default()).collect(),
            free: (0..pages).rev().collect(),
            cached: BTreeMap::new(),
            found: HashMap::new(),
            clock: 0,
        }
    }

    pub fn free(&self) -> usize {
        self.free.len()
    }

    pub fn cached(&self) -> usize {
        self.cached.len()
    }

    pub fn used(&self) -> usize {
        self.pages.len() - self.available()
    }

    pub fn available(&self) -> usize {
        self.free.len() + self.cached.len()
    }

    /// Takes all pages for a request with these tokens, or none if there are too few.
    pub fn admit(&mut self, tokens: &[u32]) -> Option<Start> {
        let mut pages = Vec::new();
        let mut hash = FIRST_HASH;
        // The page of the last token always has something left to do.
        for part in tokens[..tokens.len() - 1].chunks_exact(PAGE) {
            let next = next_hash(hash, part);
            let Some(page) = self.find(next, part) else {
                break;
            };
            pages.push(page);
            hash = next;
        }
        let found = pages.len();
        let missing = tokens.len().div_ceil(PAGE) - found;
        let resting = pages
            .iter()
            .filter(|&&page| self.pages[page].holders == 0)
            .count();
        if missing > self.available() - resting {
            return None;
        }
        for &page in &pages {
            self.hold(page);
        }
        pages.extend((0..missing).filter_map(|_| self.take()));
        Some(Start { pages, found, hash })
    }

    fn find(&self, hash: u64, tokens: &[u32]) -> Option<usize> {
        let page = *self.found.get(&hash)?;
        let entered = self.pages[page].entered.as_ref();
        entered
            .is_some_and(|(_, own)| own == tokens)
            .then_some(page)
    }

    fn hold(&mut self, page: usize) {
        let entry = &mut self.pages[page];
        if entry.holders == 0 {
            self.cached.remove(&entry.since);
        }
        entry.holders += 1;
    }

    /// Takes a page for new content: a free one, or else the oldest cached one.
    pub fn take(&mut self) -> Option<usize> {
        let page = match self.free.pop() {
            Some(page) => page,
            None => {
                let (_, page) = self.cached.pop_first()?;
                if let Some((hash, _)) = self.pages[page].entered.take() {
                    self.found.remove(&hash);
                }
                page
            }
        };
        self.pages[page].holders = 1;
        Some(page)
    }

    /// Lets a filled page be found, unless one for the same tokens can be already.
    pub fn enter(&mut self, page: usize, hash: u64, tokens: &[u32]) {
        if let Entry::Vacant(entry) = self.found.entry(hash) {
            entry.insert(page);
            self.pages[page].entered = Some((hash, tokens.to_vec()));
        }
    }

    /// Lets go of the pages of a request, the last one first.
    pub fn release(&mut self, pages: &[usize]) {
        for &page in pages.iter().rev() {
            let entry = &mut self.pages[page];
            entry.holders -= 1;
            if entry.holders > 0 {
                continue;
            }
            if entry.entered.is_some() {
                self.clock += 1;
                entry.since = self.clock;
                self.cached.insert(self.clock, page);
            } else {
                self.free.push(page);
            }
        }
    }
}
