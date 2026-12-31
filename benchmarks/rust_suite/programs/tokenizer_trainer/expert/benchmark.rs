//! Runs every step once on a corpus made from a seed and sums up the results.
//!
//! The first documents are cleaned while the last ones are made, and files are
//! written and hashed in the background while the next step reads their bytes.

use crate::cleaner::{CleanBlock, CleanOptions, Cleaned, Cleaner, Room};
use crate::corpus;
use crate::encoder::{decode_all, encode_all};
use crate::error::{Error, Result};
use crate::files::{Files, Output, Piece};
use crate::generator;
use crate::hash::Fnv;
use crate::idfile;
use crate::parallel::workers;
use crate::quality;
use crate::texts::list;
use crate::tokfile;
use crate::tokload;
use crate::trainer::{train, TrainOptions};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::thread;

/// Makes the corpus and cleans its blocks as they come.
fn make_clean_corpus(documents: usize, output: Output, options: CleanOptions) -> Cleaned {
    let cleaner = Cleaner::new(options);
    let (sender, receiver) = channel::<(usize, Piece)>();
    let receiver: Mutex<Receiver<_>> = Mutex::new(receiver);
    let clean_blocks = || {
        let mut room = Room::default();
        let mut done: Vec<(usize, CleanBlock)> = Vec::new();
        loop {
            let next = receiver.lock().expect("no worker panicked").recv();
            let Ok((index, block)) = next else {
                return done;
            };
            done.push((index, cleaner.clean_block(&block, &mut room)));
        }
    };
    let mut done = thread::scope(|scope| {
        let others: Vec<_> = (1..workers()).map(|_| scope.spawn(clean_blocks)).collect();
        let mut count = 0;
        generator::corpus(documents, |block| {
            let block = output.push(block);
            sender
                .send((count, Piece::clone(&block)))
                .expect("the receiver is alive");
            count += 1;
            block
        });
        drop((sender, output));
        let mut done = clean_blocks();
        for other in others {
            done.extend(other.join().expect("no worker panicked"));
        }
        done
    });
    done.sort_unstable_by_key(|(index, _)| *index);
    cleaner.finish(done.into_iter().map(|(_, block)| block).collect())
}

pub fn run(documents: usize, vocab: usize, dir: &str) -> Result<String> {
    let mut files = Files::new(dir);
    let options = CleanOptions {
        min_chars: 20,
        min_letters: 500,
        ..CleanOptions::default()
    };
    let cleaned = make_clean_corpus(documents, files.open("corpus.jsonl"), options);
    let kept = cleaned.texts();
    let is_held_out = |place: usize| place % 10 == 9;
    let choose = |wanted: bool| -> Vec<&str> {
        let places = kept.iter().enumerate();
        let chosen = places.filter(|(place, _)| is_held_out(*place) == wanted);
        chosen.map(|(_, text)| *text).collect()
    };
    let (training, held_out) = (choose(false), choose(true));

    let options = TrainOptions {
        vocab,
        special: vec!["<|endoftext|>".to_string(), "<|pad|>".to_string()],
        ..TrainOptions::default()
    };
    let outputs = [
        (files.open("clean.jsonl"), &kept),
        (files.open("train.jsonl"), &training),
        (files.open("heldout.jsonl"), &held_out),
    ];
    let trained = thread::scope(|scope| {
        for (output, texts) in outputs {
            scope.spawn(move || {
                for piece in corpus::write_slowly(texts) {
                    output.push(piece);
                }
            });
        }
        train(&training, &options)
    });
    let file = files
        .open("tokenizer.json")
        .push(tokfile::write(&trained).into_bytes());
    let vocabulary = tokload::load(&file)?;

    let encoded = encode_all(&vocabulary, &training);
    let tokens = encoded.tokens;
    let file = files
        .open("train.ids")
        .push(idfile::write(&encoded, vocabulary.len()));
    let stored = idfile::read(&file, vocabulary.len())?;
    let decoded = decode_all(&vocabulary, &stored).ok_or(Error::Id)?;
    let decoded = list(&decoded);
    let output = files.open("decoded.jsonl");
    for piece in corpus::write(&decoded) {
        output.push(piece);
    }
    drop(output);
    let same = |(left, right): &(&&str, &&str)| left == right;
    let roundtrips = decoded.iter().zip(&training).filter(same).count();

    let quality = quality::measure(&vocabulary, &held_out, 0);
    let mut checksum = Fnv::new();
    for number in quality.encoded.blocks.iter().flatten() {
        checksum.update(&number.to_le_bytes());
    }
    Ok(format!(
        "tokenizer_trainer documents={documents} kept={} vocab={} merges={} tokens={tokens} \
         heldout={} compression={} coverage={} entropy={} roundtrips={roundtrips} files={:016x} \
         checksum={:016x}",
        cleaned.report.kept,
        trained.tokens.len(),
        trained.merges.len(),
        quality.documents,
        quality.compression,
        quality.coverage,
        quality.entropy,
        files.finish()?,
        checksum.value(),
    ))
}
