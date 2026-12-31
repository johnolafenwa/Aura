//! Encodes and decodes documents in groups, each group on a thread of its own.

use crate::encoder::Encoder;
use crate::error::{Error, Result};
use crate::vocabulary::{Id, Vocabulary};
use std::thread;

/// Cuts `items` into `tasks` groups in order and gives the results in order.
fn map_groups<T: Sync, R: Send>(
    items: &[T],
    tasks: usize,
    work: impl Fn(&[T]) -> R + Sync,
) -> Result<Vec<R>> {
    let work = &work;
    thread::scope(|scope| {
        let handles: Vec<_> = (0..tasks)
            .map(|task| {
                let group = &items[task * items.len() / tasks..(task + 1) * items.len() / tasks];
                scope.spawn(move || work(group))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().map_err(|_| Error::Task))
            .collect()
    })
}

/// The ids of each document, with counts of the pre-tokens.
#[derive(Default)]
pub struct Encoded {
    pub documents: Vec<Vec<Id>>,
    pub words: u64,
    /// The pre-tokens that became one token.
    pub single: u64,
}

pub fn encode_all(vocabulary: &Vocabulary, texts: &[String], tasks: usize) -> Result<Encoded> {
    let groups = map_groups(texts, tasks, |group| {
        let mut encoder = Encoder::new(vocabulary);
        let documents = group.iter().map(|text| encoder.encode(text)).collect();
        Encoded {
            documents,
            words: encoder.words,
            single: encoder.single,
        }
    })?;
    let mut all = Encoded::default();
    for group in groups {
        all.documents.extend(group.documents);
        all.words += group.words;
        all.single += group.single;
    }
    Ok(all)
}

pub fn decode_all(
    vocabulary: &Vocabulary,
    documents: &[Vec<Id>],
    tasks: usize,
) -> Result<Vec<String>> {
    let groups = map_groups(documents, tasks, |group| {
        group
            .iter()
            .map(|ids| vocabulary.decode(ids, false))
            .collect::<Vec<_>>()
    })?;
    Ok(groups.into_iter().flatten().collect())
}
