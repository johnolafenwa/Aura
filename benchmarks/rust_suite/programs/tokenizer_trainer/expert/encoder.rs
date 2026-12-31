//! Turns text into token ids, and ids back into text.

use crate::parallel::{map_with, ranges};
use crate::pretokenize::{for_each_pretoken, Starts};
use crate::specials::{split, Part};
use crate::texts::Block;
use crate::vocabulary::{Id, Vocabulary};
use crate::words::WordTable;

/// How many documents one thread encodes or decodes at a time.
const GROUP: usize = 256;

/// The ids of a word: one id, or `count` ids from `first` in the encoder.
#[derive(Clone, Copy, Default)]
struct Span {
    first: u32,
    count: u32,
}

/// Encodes texts and remembers the ids of the words it has met.
struct Encoder<'v, 't> {
    vocabulary: &'v Vocabulary,
    names: Vec<&'v str>,
    starts: Starts,
    known: WordTable<'t, Span>,
    ids: Vec<Id>,
    /// The rank and the token of each symbol's pair with the next one.
    merges: Vec<(u32, Id)>,
    /// Pre-tokens met so far, and those of them that became one token.
    words: u64,
    single: u64,
}

const NO_MERGE: (u32, Id) = (u32::MAX, 0);

impl<'v, 't> Encoder<'v, 't> {
    fn new(vocabulary: &'v Vocabulary) -> Self {
        Encoder {
            vocabulary,
            names: vocabulary
                .specials
                .iter()
                .map(|(name, _)| name.as_str())
                .collect(),
            starts: Starts::default(),
            known: WordTable::new(),
            ids: Vec::new(),
            merges: Vec::new(),
            words: 0,
            single: 0,
        }
    }

    /// Appends the ids of `text` to `out`.
    fn encode(&mut self, text: &'t str, out: &mut Vec<Id>) {
        let Encoder {
            vocabulary,
            names,
            starts,
            known,
            ids,
            merges,
            words,
            single,
        } = self;
        for part in split(text, names) {
            match part {
                Part::Special(index) => out.push(vocabulary.specials[index].1),
                Part::Text(part) => for_each_pretoken(part.as_bytes(), starts, |rest, length| {
                    let span = *known.get_or_insert(rest, length, || {
                        merge_word(vocabulary, &rest[..length], ids, merges)
                    });
                    *words += 1;
                    if span.count == 1 {
                        *single += 1;
                        out.push(span.first);
                    } else {
                        out.extend_from_slice(&ids[span.first as usize..][..span.count as usize]);
                    }
                }),
            }
        }
    }
}

/// Joins the pair with the lowest rank, the leftmost first, until none is
/// left. The ids are put at the end of `ids`.
fn merge_word(
    vocabulary: &Vocabulary,
    word: &[u8],
    ids: &mut Vec<Id>,
    merges: &mut Vec<(u32, Id)>,
) -> Span {
    let merge_of = |left: Id, right: Id| {
        let merge = vocabulary.merges.get(left, right);
        merge.map_or(NO_MERGE, |merge| (merge.rank, merge.token))
    };
    let first = ids.len();
    ids.extend(
        word.iter()
            .map(|&byte| vocabulary.byte_ids[usize::from(byte)]),
    );
    let symbols = &mut ids[first..];
    let mut count = symbols.len();
    merges.clear();
    merges.extend(symbols.windows(2).map(|pair| merge_of(pair[0], pair[1])));
    while let Some((at, &(rank, token))) =
        merges.iter().enumerate().min_by_key(|(_, (rank, _))| *rank)
    {
        if rank == NO_MERGE.0 {
            break;
        }
        symbols[at] = token;
        symbols.copy_within(at + 2..count, at + 1);
        count -= 1;
        merges.remove(at);
        if at > 0 {
            merges[at - 1] = merge_of(symbols[at - 1], token);
        }
        if at + 1 < count {
            merges[at] = merge_of(token, symbols[at + 1]);
        }
    }
    if count == 1 {
        let only = symbols[0];
        ids.truncate(first);
        return Span {
            first: only,
            count: 1,
        };
    }
    ids.truncate(first + count);
    Span {
        first: first as u32,
        count: count as u32,
    }
}

/// The ids of many documents, with counts of the pre-tokens.
pub struct Encoded {
    /// For each document its number of ids and then the ids, as an id file
    /// holds them.
    pub blocks: Vec<Vec<u32>>,
    pub documents: usize,
    pub tokens: usize,
    pub words: u64,
    /// The pre-tokens that became one token.
    pub single: u64,
}

/// The ids of each document of a block.
pub fn documents(block: &[u32]) -> impl Iterator<Item = &[Id]> {
    let mut rest = block;
    std::iter::from_fn(move || {
        let (&count, tail) = rest.split_first()?;
        let (ids, tail) = tail.split_at(count as usize);
        rest = tail;
        Some(ids)
    })
}

/// Encodes the texts on all processors.
pub fn encode_all(vocabulary: &Vocabulary, texts: &[&str]) -> Encoded {
    let parts = ranges(texts.len(), GROUP);
    let (blocks, encoders) = map_with(
        &parts,
        || Encoder::new(vocabulary),
        |encoder, range| {
            let mut block = Vec::new();
            for text in &texts[range.clone()] {
                let start = block.len();
                block.push(0);
                encoder.encode(text, &mut block);
                block[start] = (block.len() - start - 1) as u32;
            }
            block
        },
    );
    Encoded {
        documents: texts.len(),
        tokens: blocks.iter().map(Vec::len).sum::<usize>() - texts.len(),
        blocks,
        words: encoders.iter().map(|encoder| encoder.words).sum(),
        single: encoders.iter().map(|encoder| encoder.single).sum(),
    }
}

/// Decodes the ids of each document on all processors, or gives `None` when
/// an id is not a token. An id is four bytes.
pub fn decode_all(vocabulary: &Vocabulary, documents: &[&[u8]]) -> Option<Vec<Block>> {
    let parts = ranges(documents.len(), GROUP);
    let (blocks, _) = map_with(&parts, Vec::new, |room, range| {
        let mut block = Block::default();
        for ids in &documents[range.clone()] {
            let ids = ids
                .chunks_exact(4)
                .map(|id| Id::from_le_bytes(id.try_into().expect("chunks of four")));
            vocabulary.decode_into(ids, &mut block, room)?;
        }
        Some(block)
    });
    blocks.into_iter().collect()
}
