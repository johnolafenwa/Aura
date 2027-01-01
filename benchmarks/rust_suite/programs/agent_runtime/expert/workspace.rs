//! The files that the tools work on. Only this program changes them, so their texts are also kept
//! in memory: reading needs no file, and each change is written at once.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::ops::Bound;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

/// How many files stay open for the next change.
const MOST_OPEN: usize = 100;

/// An error of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: Cow<'static, str>,
    pub detail: String,
}

impl Failure {
    pub fn new(kind: &'static str, detail: impl Into<String>) -> Failure {
        Failure {
            kind: Cow::Borrowed(kind),
            detail: detail.into(),
        }
    }
}

/// Why something could not be done: an error that the script sees, or one that ends the program.
#[derive(Debug)]
pub enum Fault {
    Failed(Failure),
    Io(io::Error),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Fault {
        Fault::Io(error)
    }
}

impl From<Failure> for Fault {
    fn from(failure: Failure) -> Fault {
        Fault::Failed(failure)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Replace,
    Append,
    Create,
}

/// A text with what was found out about it.
#[derive(Default)]
pub struct Page {
    text: String,
    file: Option<File>,
    starts: OnceCell<Vec<usize>>,
    lowered: OnceCell<String>,
}

impl Page {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text with its ASCII letters in lower case.
    pub fn lowered(&self) -> &str {
        self.lowered.get_or_init(|| self.text.to_ascii_lowercase())
    }

    /// The offsets of all lines, then that after the last one's end.
    fn starts(&self) -> &[usize] {
        self.starts.get_or_init(|| line_starts(&self.text))
    }

    pub fn lines(&self) -> usize {
        self.starts().len() - 1
    }

    /// The lines from one to before another, with their ends. Both numbers may be too large.
    pub fn span(&self, from: usize, to: usize) -> &str {
        let starts = self.starts();
        let last = starts.len() - 1;
        let end = starts[to.min(last)].min(self.text.len());
        &self.text[starts[from.min(last)].min(end)..end]
    }

    /// A line without its end.
    pub fn line(&self, number: usize) -> &str {
        let starts = self.starts();
        &self.text[starts[number]..starts[number + 1] - 1]
    }
}

/// A last line without an end counts as if it had one, so the last offset can be after the text.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::with_capacity(text.len() / 32 + 2);
    starts.push(0);
    starts.extend(memchr::memchr_iter(b'\n', text.as_bytes()).map(|at| at + 1));
    if !text.is_empty() && !text.ends_with('\n') {
        starts.push(text.len() + 1);
    }
    starts
}

pub struct Workspace {
    root: PathBuf,
    pages: BTreeMap<String, Page>,
    /// The folders below the root.
    folders: HashSet<String>,
    open: usize,
}

impl Workspace {
    /// The workspace in an empty folder.
    pub fn new(root: PathBuf) -> Workspace {
        Workspace {
            root,
            pages: BTreeMap::new(),
            folders: HashSet::new(),
            open: 0,
        }
    }

    pub fn page(&self, path: &str) -> Result<&Page, Failure> {
        let page = self.pages.get(path);
        page.ok_or_else(|| Failure::new("not_found", path))
    }

    fn is_folder(&self, path: &str) -> bool {
        path == "." || self.folders.contains(path)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.pages.contains_key(path) || self.is_folder(path)
    }

    /// Whether a file can be made at the path: no folder has it and no file is in its way.
    pub fn has_room(&self, path: &str) -> bool {
        if self.is_folder(path) {
            return false;
        }
        for (end, _) in path.rmatch_indices('/') {
            if self.folders.contains(&path[..end]) {
                return true;
            }
            if self.pages.contains_key(&path[..end]) {
                return false;
            }
        }
        true
    }

    pub fn write(&mut self, path: &str, text: &str, mode: Mode) -> Result<(), Fault> {
        if !self.pages.contains_key(path) {
            if mode == Mode::Create && self.is_folder(path) {
                return Err(Failure::new("exists", path).into());
            }
            if !self.has_room(path) {
                return Err(Failure::new("not_a_file", path).into());
            }
            self.make_folders(path)?;
            File::create(self.root.join(path))?;
            self.pages.insert(path.to_string(), Page::default());
        } else if mode == Mode::Create {
            return Err(Failure::new("exists", path).into());
        }
        let page = self.pages.get_mut(path).expect("it was there or made");
        let file = match page.file.take() {
            Some(file) => file,
            None => {
                self.open += 1;
                let mut options = fs::OpenOptions::new();
                options.write(true).open(self.root.join(path))?
            }
        };
        let old = page.text.len();
        if mode == Mode::Append {
            file.write_all_at(text.as_bytes(), old as u64)?;
            page.text.push_str(text);
        } else {
            // What is equal at the start stays.
            let same = same_start(page.text.as_bytes(), text.as_bytes());
            file.write_all_at(&text.as_bytes()[same..], same as u64)?;
            if text.len() < old {
                file.set_len(text.len() as u64)?;
            }
            page.text.clear();
            page.text.push_str(text);
        }
        page.starts.take();
        page.lowered.take();
        if self.open <= MOST_OPEN {
            page.file = Some(file);
        } else {
            self.open -= 1;
        }
        Ok(())
    }

    fn make_folders(&mut self, path: &str) -> io::Result<()> {
        let Some((folder, _)) = path.rsplit_once('/') else {
            return Ok(());
        };
        if !self.folders.contains(folder) {
            fs::create_dir_all(self.root.join(folder))?;
            for (end, _) in path.match_indices('/') {
                self.folders.insert(path[..end].to_string());
            }
        }
        Ok(())
    }

    pub fn remove(&mut self, path: &str) -> Result<(), Fault> {
        self.page(path)?;
        fs::remove_file(self.root.join(path))?;
        if self
            .pages
            .remove(path)
            .is_some_and(|page| page.file.is_some())
        {
            self.open -= 1;
        }
        Ok(())
    }

    /// The paths of all files at or below a path with their texts, in order.
    pub fn pages(&self, path: &str) -> Result<impl Iterator<Item = (&str, &Page)>, Failure> {
        let start = match path {
            "." => String::new(),
            _ if self.pages.contains_key(path) => path.to_string(),
            _ if self.folders.contains(path) => format!("{path}/"),
            _ => return Err(Failure::new("not_found", path)),
        };
        let is_file = !start.is_empty() && !start.ends_with('/');
        let from = self
            .pages
            .range::<str, _>((Bound::Included(start.as_str()), Bound::Unbounded));
        Ok(from
            .take_while(move |(own, _)| own.starts_with(&start))
            .take(if is_file { 1 } else { usize::MAX })
            .map(|(own, page)| (own.as_str(), page)))
    }
}

/// How many bytes at the start of two texts are equal.
fn same_start(a: &[u8], b: &[u8]) -> usize {
    let blocks = a.as_chunks::<64>().0.iter().zip(b.as_chunks::<64>().0);
    let same = 64 * blocks.take_while(|(a, b)| a == b).count();
    let rest = a[same..].iter().zip(&b[same..]);
    same + rest.take_while(|(a, b)| a == b).count()
}
