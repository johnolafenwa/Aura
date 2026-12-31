//! Writes files, and hashes them one after the other, in the background.

use crate::error::{Error, Result};
use crate::hash::Fnv;
use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::{spawn, JoinHandle};

/// A piece of a file, which several threads read.
pub type Piece = Arc<Vec<u8>>;

/// The files of a directory, in the order in which they are opened.
pub struct Files {
    dir: PathBuf,
    /// The pieces of each file, for the thread that hashes them.
    order: Sender<Receiver<Piece>>,
    hasher: JoinHandle<u64>,
    writers: Vec<JoinHandle<io::Result<()>>>,
}

/// A file that is being made. It ends when this is dropped.
pub struct Output {
    pieces: [Sender<Piece>; 2],
}

impl Output {
    pub fn push(&self, piece: Vec<u8>) -> Piece {
        let piece = Arc::new(piece);
        for thread in &self.pieces {
            // A writer that failed is gone, and `finish` finds out why.
            let _ = thread.send(Arc::clone(&piece));
        }
        piece
    }
}

fn write_pieces(path: PathBuf, pieces: Receiver<Piece>) -> io::Result<()> {
    let mut file = File::create(path)?;
    pieces.iter().try_for_each(|piece| file.write_all(&piece))
}

impl Files {
    pub fn new(dir: &str) -> Self {
        let (order, files) = channel::<Receiver<Piece>>();
        let hasher = spawn(move || {
            let mut hash = Fnv::new();
            for piece in files.iter().flatten() {
                hash.update(&piece);
            }
            hash.value()
        });
        Files {
            dir: PathBuf::from(dir),
            order,
            hasher,
            writers: Vec::new(),
        }
    }

    pub fn open(&mut self, name: &str) -> Output {
        let (hashed, to_hash) = channel();
        let (written, to_write) = channel();
        self.order
            .send(to_hash)
            .expect("the hasher runs until `finish`");
        let path = self.dir.join(name);
        self.writers
            .push(spawn(move || write_pieces(path, to_write)));
        Output {
            pieces: [hashed, written],
        }
    }

    /// Waits for all files and gives the hash of their bytes.
    pub fn finish(self) -> Result<u64> {
        drop(self.order);
        for writer in self.writers {
            writer.join().map_err(|_| Error::Task)??;
        }
        self.hasher.join().map_err(|_| Error::Task)
    }
}
