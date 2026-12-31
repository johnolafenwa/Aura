//! The commands: each reads its files, does its work and reports what it did.

use crate::cleaner::{self, CleanOptions, CleanReport};
use crate::corpus;
use crate::display::{show_bytes, show_text};
use crate::encoder::{decode_all, documents, encode_all};
use crate::error::{Error, Result};
use crate::hash::fnv;
use crate::idfile;
use crate::quality::{self, QualityReport};
use crate::texts::{list, Block};
use crate::tokfile;
use crate::tokload;
use crate::trainer::{self, TrainOptions};
use crate::vocabulary::{Id, Vocabulary};
use std::fmt;
use std::fs;

pub struct Session {
    dir: String,
    vocabulary: Option<Vocabulary>,
}

pub struct TrainReport {
    pub documents: usize,
    pub bad: usize,
    pub words: u64,
    pub distinct: usize,
    pub merges: usize,
    pub vocab: usize,
    pub longest: usize,
}

impl fmt::Display for TrainReport {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "train documents={} bad={} words={} distinct={} merges={} vocab={} longest={}",
            self.documents,
            self.bad,
            self.words,
            self.distinct,
            self.merges,
            self.vocab,
            self.longest
        )
    }
}

pub struct EncodeReport {
    pub documents: usize,
    pub bad: usize,
    pub tokens: usize,
    pub bytes: usize,
    pub fnv: u64,
}

impl fmt::Display for EncodeReport {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "encode_file documents={} bad={} tokens={} bytes={} fnv={:016x}",
            self.documents, self.bad, self.tokens, self.bytes, self.fnv
        )
    }
}

pub struct DecodeReport {
    pub documents: usize,
    pub tokens: usize,
    pub bytes: usize,
    pub fnv: u64,
}

impl fmt::Display for DecodeReport {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "decode_file documents={} tokens={} bytes={} fnv={:016x}",
            self.documents, self.tokens, self.bytes, self.fnv
        )
    }
}

impl Session {
    pub fn new(dir: &str) -> Self {
        Session {
            dir: dir.to_string(),
            vocabulary: None,
        }
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.dir)
    }

    fn read(&self, name: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.path(name))?)
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        Ok(fs::write(self.path(name), bytes)?)
    }

    fn vocabulary(&self) -> Result<&Vocabulary> {
        self.vocabulary.as_ref().ok_or(Error::State)
    }

    pub fn hash(&self, name: &str) -> Result<String> {
        let bytes = self.read(name)?;
        Ok(format!(
            "hash {name} bytes={} fnv={:016x}",
            bytes.len(),
            fnv(&bytes)
        ))
    }

    /// The lines of a file, each after a bar and with its line end.
    pub fn show(&self, name: &str) -> Result<String> {
        let text = String::from_utf8(self.read(name)?).map_err(|_| Error::Format)?;
        Ok(text
            .split_terminator('\n')
            .map(|line| format!("| {line}\n"))
            .collect())
    }

    pub fn clean(&self, input: &str, output: &str, options: CleanOptions) -> Result<CleanReport> {
        let cleaned = cleaner::clean(&self.read(input)?, options);
        self.write(output, &corpus::write(&cleaned.texts()).concat())?;
        Ok(cleaned.report)
    }

    pub fn train(&self, input: &str, output: &str, options: &TrainOptions) -> Result<TrainReport> {
        let corpus = corpus::read(&self.read(input)?);
        let texts = list(&corpus.blocks);
        let trained = trainer::train(&texts, options);
        self.write(output, tokfile::write(&trained).as_bytes())?;
        Ok(TrainReport {
            documents: texts.len(),
            bad: corpus.bad,
            words: trained.words,
            distinct: trained.distinct,
            merges: trained.merges.len(),
            vocab: trained.tokens.len(),
            longest: trained.longest(),
        })
    }

    pub fn load(&mut self, name: &str) -> Result<String> {
        let vocabulary = tokload::load(&self.read(name)?)?;
        let report = format!(
            "load vocab={} merges={} special={}",
            vocabulary.len(),
            vocabulary.merges.len(),
            vocabulary.specials.len()
        );
        self.vocabulary = Some(vocabulary);
        Ok(report)
    }

    pub fn encode(&self, text: &[u8]) -> Result<String> {
        let vocabulary = self.vocabulary()?;
        let text = std::str::from_utf8(text).map_err(|_| Error::Format)?;
        let encoded = encode_all(vocabulary, &[text]);
        let mut numbers = String::new();
        let mut pieces = String::new();
        for &id in encoded
            .blocks
            .iter()
            .flat_map(|block| documents(block))
            .flatten()
        {
            let token = vocabulary.token(id).ok_or(Error::Id)?;
            numbers.push_str(&format!(" {id}"));
            pieces.push_str(&format!(" {}", show_bytes(token)));
        }
        Ok(format!("ids{numbers}\npieces{pieces}"))
    }

    pub fn decode(&self, ids: &[u64], skip_special: bool) -> Result<String> {
        let vocabulary = self.vocabulary()?;
        if ids.iter().any(|&id| id >= vocabulary.len() as u64) {
            return Err(Error::Id);
        }
        let ids = ids.iter().map(|&id| id as Id);
        let shown = ids.filter(|&id| !(skip_special && vocabulary.is_special(id)));
        let mut block = Block::default();
        vocabulary
            .decode_into(shown, &mut block, &mut Vec::new())
            .ok_or(Error::Id)?;
        Ok(format!("text {}", show_text(&block.text)))
    }

    pub fn encode_file(&self, input: &str, output: &str) -> Result<EncodeReport> {
        let vocabulary = self.vocabulary()?;
        let corpus = corpus::read(&self.read(input)?);
        let texts = list(&corpus.blocks);
        let encoded = encode_all(vocabulary, &texts);
        let file = idfile::write(&encoded, vocabulary.len());
        self.write(output, &file)?;
        Ok(EncodeReport {
            documents: texts.len(),
            bad: corpus.bad,
            tokens: encoded.tokens,
            bytes: texts.iter().map(|text| text.len()).sum(),
            fnv: fnv(&file),
        })
    }

    pub fn decode_file(&self, input: &str, output: &str) -> Result<DecodeReport> {
        let vocabulary = self.vocabulary()?;
        let bytes = self.read(input)?;
        let documents = idfile::read(&bytes, vocabulary.len())?;
        let decoded = decode_all(vocabulary, &documents).ok_or(Error::Id)?;
        let file = corpus::write(&list(&decoded)).concat();
        self.write(output, &file)?;
        Ok(DecodeReport {
            documents: documents.len(),
            tokens: documents.iter().map(|ids| ids.len() / 4).sum(),
            bytes: file.len(),
            fnv: fnv(&file),
        })
    }

    pub fn quality(&self, input: &str) -> Result<QualityReport> {
        let vocabulary = self.vocabulary()?;
        let corpus = corpus::read(&self.read(input)?);
        Ok(quality::measure(
            vocabulary,
            &list(&corpus.blocks),
            corpus.bad,
        ))
    }
}
