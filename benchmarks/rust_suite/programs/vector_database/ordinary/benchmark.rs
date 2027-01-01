//! The benchmark: three collections that are filled, searched, changed,
//! recovered and compared with exact search.

use std::fmt::Write;
use std::fs;
use std::path::Path;

use crate::error::{Fault, Result};
use crate::math::Fixed;
use crate::session::Session;
use crate::store::{remove_if_there, LOG, SNAPSHOT, SNAPSHOT_DRAFT};

const CATEGORIES: [&str; 12] = [
    "lamp", "desk", "chair", "shelf", "clock", "mirror", "carpet", "stool", "vase", "frame", "rug",
    "bench",
];
const TAGS: [&str; 8] = [
    "new", "sale", "gift", "bulk", "rare", "heavy", "green", "local",
];
const TOPICS: usize = 64;
const BATCH: usize = 50;
const TARGETS: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    points: usize,
    dims: usize,
    queries: usize,
}

impl Sizes {
    pub fn parse(points: &str, dims: &str, queries: &str) -> std::result::Result<Sizes, String> {
        let number = |name: &str, text: &str, low: usize, high: usize| {
            text.parse()
                .ok()
                .filter(|n| (low..=high).contains(n))
                .ok_or_else(|| format!("<{name}> is a number from {low} to {high}"))
        };
        Ok(Sizes {
            points: number("points", points, 1, 10_000_000)?,
            dims: number("dims", dims, 2, 2048)?,
            queries: number("queries", queries, 1, 1_000_000)?,
        })
    }
}

struct Checksum(u64);

impl Checksum {
    fn add(&mut self, text: &str) {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48_271 % 2_147_483_647;
        self.0 as usize
    }

    /// From `-size` to `size`.
    fn step(&mut self, size: i64) -> i64 {
        self.next() as i64 % (2 * size + 1) - size
    }
}

/// How many of the points of the exact answers an approximate search found.
#[derive(Default)]
struct Recall {
    found: usize,
    wanted: usize,
}

impl Recall {
    fn add(&mut self, approximate: &str, exact: &str) {
        let approximate = found_ids(approximate);
        for id in found_ids(exact) {
            self.wanted += 1;
            self.found += usize::from(approximate.contains(&id));
        }
    }

    fn share(&self) -> Fixed {
        let value = (self.found * 10_000).checked_div(self.wanted).unwrap_or(0);
        Fixed {
            value: value as i64,
            places: 4,
        }
    }
}

/// The ids in what a search printed.
fn found_ids(output: &str) -> Vec<&str> {
    output
        .lines()
        .filter_map(|line| line.split_once(" score=").map(|(id, _)| id))
        .collect()
}

struct Benchmark {
    random: Random,
    topics: Vec<Vec<i64>>,
    session: Session,
    checksum: Checksum,
}

impl Benchmark {
    fn run(&mut self, script: &str) -> String {
        let output = self.session.run(script.as_bytes());
        self.checksum.add(&output);
        output
    }

    fn vector(&mut self) -> String {
        let topic = &self.topics[self.random.next() % TOPICS];
        let components: Vec<String> = topic
            .iter()
            .map(|x| {
                Fixed {
                    value: x + self.random.step(450),
                    places: 3,
                }
                .to_string()
            })
            .collect();
        format!("[{}]", components.join(", "))
    }

    fn point(&mut self, id: usize) -> String {
        let vector = self.vector();
        let r = self.random.next();
        let category = CATEGORIES[r % 12];
        let price = if r.is_multiple_of(17) {
            "null".to_string()
        } else {
            (r / 12 % 10_000).to_string()
        };
        let stock = !(r / 7).is_multiple_of(3);
        let mut tags = format!("\"{}\"", TAGS[r / 1000 % 8]);
        if !r.is_multiple_of(2) {
            let _ = write!(tags, ", \"{}\"", TAGS[r / 8000 % 8]);
        }
        format!(
            "{id} {vector} {{category: \"{category}\", price: {price}, stock: {stock}, tags: [{tags}]}}"
        )
    }

    fn points(&mut self, name: &str, verb: &str, first: usize, count: usize) {
        for start in (first..first + count).step_by(BATCH) {
            let end = (start + BATCH).min(first + count);
            let points: Vec<String> = (start..end).map(|id| self.point(id)).collect();
            self.run(&format!("{verb} into {name} {};", points.join(", ")));
        }
    }

    fn filter(&mut self, j: usize) -> String {
        let r = self.random.next();
        let category = CATEGORIES[r % 12];
        match j % 5 {
            0 => String::new(),
            1 => format!(" where category == \"{category}\""),
            2 => format!(" where price < {} and stock == true", r % 3000 + 200),
            3 => format!(
                " where tags has \"{}\" or category in (\"{category}\", \"{}\")",
                TAGS[r % 8],
                CATEGORIES[r / 12 % 12]
            ),
            _ => format!(
                " where price between {} and {} and not stock == false",
                r % 9000,
                r % 9000 + 60
            ),
        }
    }

    fn searches(&mut self, name: &str, count: usize, options: &str) {
        for (j, start) in (0..count).step_by(TARGETS).enumerate() {
            let vectors: Vec<String> = (start..count.min(start + TARGETS))
                .map(|_| self.vector())
                .collect();
            let filter = self.filter(j);
            self.run(&format!(
                "search {name} near {} limit 10{filter}{options} select category, price;",
                vectors.join(", ")
            ));
        }
    }

    fn compare(&mut self, name: &str, vector: &str, method: &str, recall: &mut Recall) {
        let search = format!("search {name} near {vector} limit 10 using");
        let approximate = self.run(&format!("{search} {method};"));
        let exact = self.run(&format!("{search} exact;"));
        recall.add(&approximate, &exact);
    }

    fn all_steps(
        &mut self,
        Sizes {
            points: n,
            dims: d,
            queries: q,
        }: Sizes,
    ) -> (Recall, Recall) {
        for (name, metric) in [("items", "cosine"), ("docs", "l2"), ("ads", "dot")] {
            self.run(&format!(
                "create collection {name} dim {d} metric {metric} \
                 fields (category text, price int, stock bool, tags tags);"
            ));
        }
        self.run("create index on items (category); create index on items (price);");
        self.points("items", "insert", 0, n / 2);
        self.run("create index on items using hnsw (m = 12, ef = 60, seed = 77);");
        self.points("items", "insert", n / 2, n - n / 2);
        self.points("docs", "insert", 0, n);
        self.run(&format!(
            "create index on docs using ivf (lists = {}, rounds = 5);
             create index on docs using quantized;
             create index on docs (tags);",
            (n / 100).max(4)
        ));
        self.points("ads", "insert", 0, n / 4);
        self.run("create index on ads using quantized;");

        self.searches("items", q, "");
        self.searches("docs", q, " probe 6");
        self.searches("ads", q / 4, "");
        self.run("checkpoint;");

        self.points("items", "upsert", n - n / 20, n / 10);
        self.run(
            r#"delete from items where price between 1000 and 1500;
               update items set price = 77, tags = ["moved"]
                   where category == "vase" and stock == true;
               delete from docs where tags has "rare" and not price > 5000;
               update docs set category = "none" where price is null;"#,
        );
        self.points("docs", "insert", n, n / 20);
        self.run("drop index on items (category); tear 3; reopen;");

        self.searches("items", q, " ef 100");
        self.searches("docs", q, " probe 6 oversample 6");
        self.run(&format!(
            r#"compact docs; checkpoint; reopen;
               stats items; stats docs; stats ads;
               explain search items near id 1 limit 10 where price < 50 and stock == true;
               explain search docs near id {n} limit 10 where price < 50;
               count items where category == "vase" and tags has "moved";"#
        ));

        let (mut hnsw, mut ivf) = (Recall::default(), Recall::default());
        for _ in 0..(q / 8).max(1) {
            let vector = self.vector();
            self.compare("items", &vector, "hnsw ef 100", &mut hnsw);
            self.compare("docs", &vector, "ivf probe 6", &mut ivf);
        }
        (hnsw, ivf)
    }
}

/// Runs the benchmark in a directory and gives its result line.
pub fn run(sizes: Sizes, dir: &Path) -> Result<String> {
    for file in [SNAPSHOT, SNAPSHOT_DRAFT, LOG] {
        remove_if_there(&dir.join(file))?;
    }
    let mut random = Random(4099);
    let topics = (0..TOPICS)
        .map(|_| (0..sizes.dims).map(|_| random.step(600)).collect())
        .collect();
    let mut benchmark = Benchmark {
        random,
        topics,
        session: Session::open(dir)?,
        checksum: Checksum(14_695_981_039_346_656_037),
    };
    let (hnsw, ivf) = benchmark.all_steps(sizes);

    let store = benchmark.session.store().ok_or(Fault::Closed)?;
    let points: usize = store
        .collections
        .values()
        .map(|collection| collection.len())
        .sum();
    let snapshot = fs::read(dir.join(SNAPSHOT))?;
    let mut crc = crc32fast::Hasher::new();
    crc.update(&snapshot);
    crc.update(&fs::read(dir.join(LOG))?);
    Ok(format!(
        "vector_database points={points} hnsw_recall={} ivf_recall={} stored={} files={} checksum={}",
        hnsw.share(),
        ivf.share(),
        snapshot.len(),
        crc.finalize(),
        benchmark.checksum.0
    ))
}
