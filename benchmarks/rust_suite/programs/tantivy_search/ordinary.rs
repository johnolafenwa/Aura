//! Full-text search with tantivy, used as its basic example shows. It indexes made-up
//! documents in memory and answers one-word, "or" and "and" queries with the ten
//! best documents.
use tantivy::collector::{Count, TopDocs};
use tantivy::query::QueryParser;
use tantivy::schema::{Schema, TEXT};
use tantivy::{doc, Index, IndexWriter};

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
    let mut schema = Schema::builder();
    let body = schema.add_text_field("body", TEXT);
    let index = Index::create_in_ram(schema.build());
    // One thread numbers the documents in order, as the other versions do.
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 1_000_000_000)?;
    let mut rng = Rng { state: 113 };
    for _ in 0..documents {
        let length = 5 + rng.next() % 36;
        let words: Vec<String> = (0..length).map(|_| format!("w{}", rng.word())).collect();
        writer.add_document(doc!(body => words.join(" ")))?;
    }
    writer.commit()?;
    let searcher = index.reader()?.searcher();
    assert_eq!(searcher.segment_readers().len(), 1);
    let mut matches = 0;
    let mut checksum = 0;
    let parser = QueryParser::for_index(&index, vec![body]);
    for _ in 0..queries {
        let first = format!("w{}", rng.word());
        let second = format!("w{}", WORDS / 2 + rng.next() % (WORDS / 2));
        let third = format!("w{}", rng.next() % 100);
        let one = parser.parse_query(&first)?;
        let either = parser.parse_query(&format!("{first} OR {second}"))?;
        let both = parser.parse_query(&format!("{first} AND {third}"))?;
        let best = || TopDocs::with_limit(BEST).order_by_score();
        let one = searcher.search(&one, &best())?;
        let either = searcher.search(&either, &best())?;
        let (both, found) = searcher.search(&both, &(best(), Count))?;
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
