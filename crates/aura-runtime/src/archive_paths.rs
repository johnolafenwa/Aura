//! Resolve each entry against the directories and links present at extraction time.

use super::{
    ensure_leaf_not_symlink, has_windows_drive_prefix, validate_extract_path, ArchiveError,
};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf, MAIN_SEPARATOR_STR};

const MAX_LINKS: usize = 40;

pub(super) struct ExtractionRoot {
    root: PathBuf,
    links: HashMap<PathBuf, String>,
}

impl ExtractionRoot {
    pub(super) fn prepare(target: &str) -> Result<Self, ArchiveError> {
        if target.is_empty() || target.contains('\0') {
            return Err(ArchiveError::UnsafePath(target.to_owned()));
        }
        fs::create_dir_all(target)?;
        Ok(Self {
            root: fs::canonicalize(target)?,
            links: HashMap::new(),
        })
    }

    // Expand links before processing the next component, especially "..".
    // Keep the remaining components on a stack so cycles cannot recurse.
    fn resolve<'a>(
        &'a self,
        mut path: PathBuf,
        mut remaining: Vec<&'a str>,
        entry: &str,
    ) -> Result<PathBuf, ArchiveError> {
        let unsafe_path = || ArchiveError::UnsafePath(entry.to_owned());
        let mut followed = 0;
        while let Some(part) = remaining.pop() {
            match part {
                "" | "." => continue,
                ".." => {
                    if path == self.root || !path.is_dir() {
                        return Err(unsafe_path());
                    }
                    path.pop();
                    continue;
                }
                _ if has_windows_drive_prefix(part) => return Err(unsafe_path()),
                _ => path.push(part),
            }
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(ArchiveError::Io(format!("{entry}: {err}"))),
            };
            if metadata.is_symlink() {
                let target = self.links.get(&path).ok_or_else(unsafe_path)?;
                followed += 1;
                if followed > MAX_LINKS || fs::read_link(&path)? != Path::new(target) {
                    return Err(unsafe_path());
                }
                path.pop();
                remaining.extend(target.split(['/', '\\']).rev());
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                // Reject junctions and other reparse points.
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                if !metadata.is_symlink()
                    && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                {
                    return Err(unsafe_path());
                }
            }
        }
        Ok(path)
    }

    fn entry_path(&self, parts: &[String], entry: &str) -> Result<PathBuf, ArchiveError> {
        self.resolve(
            self.root.clone(),
            parts.iter().rev().map(String::as_str).collect(),
            entry,
        )
    }

    pub(super) fn output(&self, parts: &[String], entry: &str) -> Result<PathBuf, ArchiveError> {
        let path = self.entry_path(parts, entry)?;
        if path == self.root {
            return Err(ArchiveError::UnsafePath(entry.to_owned()));
        }
        fs::create_dir_all(path.parent().unwrap())?;
        Ok(path)
    }

    pub(super) fn directory(&self, parts: &[String], entry: &str) -> Result<(), ArchiveError> {
        fs::create_dir_all(self.entry_path(parts, entry)?)?;
        Ok(())
    }

    fn link_path(&self, parts: &[String], entry: &str) -> Result<PathBuf, ArchiveError> {
        let (leaf, parents) = parts.split_last().unwrap();
        let parent = self.entry_path(parents, entry)?;
        fs::create_dir_all(&parent)?;
        let dest = parent.join(leaf);
        ensure_leaf_not_symlink(&dest, entry)?;
        Ok(dest)
    }

    pub(super) fn symlink(
        &mut self,
        parts: &[String],
        entry: &str,
        target: &str,
    ) -> Result<(), ArchiveError> {
        let unsafe_link = || ArchiveError::UnsafeLink {
            path: entry.to_owned(),
            target: target.to_owned(),
        };
        if target.is_empty() || target.contains('\0') || target.starts_with(['/', '\\']) {
            return Err(unsafe_link());
        }
        let dest = self.link_path(parts, entry)?;
        let resolved = self
            .resolve(
                dest.parent().unwrap().to_owned(),
                target.split(['/', '\\']).rev().collect(),
                entry,
            )
            .map_err(|_| unsafe_link())?;
        if resolved.starts_with(&dest) {
            return Err(unsafe_link());
        }
        let target = target.replace(['/', '\\'], MAIN_SEPARATOR_STR);
        if dest.exists() {
            fs::remove_file(&dest)?;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &dest)?;
        #[cfg(windows)]
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(&target, &dest)?;
        } else {
            std::os::windows::fs::symlink_file(&target, &dest)?;
        }
        self.links.insert(dest, target);
        Ok(())
    }

    pub(super) fn hard_link(
        &self,
        parts: &[String],
        entry: &str,
        target: &str,
    ) -> Result<(), ArchiveError> {
        let unsafe_link = || ArchiveError::UnsafeLink {
            path: entry.to_owned(),
            target: target.to_owned(),
        };
        let source_parts = validate_extract_path(target, false)
            .ok()
            .flatten()
            .ok_or_else(unsafe_link)?;
        let source = self
            .entry_path(&source_parts, entry)
            .map_err(|_| unsafe_link())?;
        let dest = self.link_path(parts, entry)?;
        if source == dest || !source.is_file() {
            return Err(unsafe_link());
        }
        if dest.exists() {
            fs::remove_file(&dest)?;
        }
        fs::hard_link(source, dest)?;
        Ok(())
    }
}
