//! Full-text search with tantivy. It indexes made-up documents in memory and answers
//! one-word, "or" and "and" queries with the ten best documents. The index keeps no
//! word positions, words are cut at spaces only, and queries are built directly
//! instead of being parsed.
use std::fmt::Write;
use tantivy::collector::{Count, TopDocs};
use tantivy::query::{BooleanQuery, Query, TermQuery};
use tantivy::schema::{IndexRecordOption, Schema, TextFieldIndexing, TextOptions};
use tantivy::tokenizer::WhitespaceTokenizer;
use tantivy::{Index, IndexWriter, TantivyDocument, Term};

const WORDS: i64 = 5000;
const BEST: usize = 10;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// Low numbers come up much more often than high ones, as in real text.
    fn word(&mut self) -> i64 {
        self.next() % WORDS * (self.next() % WORDS) / WORDS
    }
}

fn main() -> tantivy::Result<()> {
    let documents: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let queries: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let indexing = TextFieldIndexing::default()
        .set_tokenizer("spaces")
        .set_index_option(IndexRecordOption::WithFreqs);
    let options = TextOptions::default().set_indexing_options(indexing);
    let mut schema = Schema::builder();
    let body = schema.add_text_field("body", options);
    let index = Index::create_in_ram(schema.build());
    index
        .tokenizers()
        .register("spaces", WhitespaceTokenizer::default());
    // One thread numbers the documents in order, as the other versions do.
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 1_000_000_000)?;
    let mut rng = Rng { state: 113 };
    for _ in 0..documents {
        let length = 5 + rng.next() % 36;
        let mut text = String::with_capacity(6 * length as usize);
        for i in 0..length {
            let space = if i == 0 { "" } else { " " };
            write!(text, "{space}w{}", rng.word()).unwrap();
        }
        let mut document = TantivyDocument::new();
        document.add_text(body, text);
        writer.add_document(document)?;
    }
    writer.commit()?;
    let searcher = index.reader()?.searcher();
    assert_eq!(searcher.segment_readers().len(), 1);
    let mut matches = 0;
    let mut checksum = 0;
    let query = |word: i64| -> Box<dyn Query> {
        let term = Term::from_field_text(body, &format!("w{word}"));
        Box::new(TermQuery::new(term, IndexRecordOption::WithFreqs))
    };
    let best = TopDocs::with_limit(BEST).order_by_score();
    let best_and_count = (TopDocs::with_limit(BEST).order_by_score(), Count);
    for _ in 0..queries {
        let first = rng.word();
        let second = WORDS / 2 + rng.next() % (WORDS / 2);
        let third = rng.next() % 100;
        let one = searcher.search(&*query(first), &best)?;
        let either = BooleanQuery::union(vec![query(first), query(second)]);
        let either = searcher.search(&either, &best)?;
        let both = BooleanQuery::intersection(vec![query(first), query(third)]);
        let (both, found) = searcher.search(&both, &best_and_count)?;
        matches += found;
        for (_, address) in one.iter().chain(&either).chain(&both) {
            checksum = (checksum * 31 + address.doc_id as u64) % 1000000007;
        }
    }
    println!(
        "tantivy_search documents={documents} queries={} matches={matches} checksum={checksum}",
        queries * 3
    );
    Ok(())
}
