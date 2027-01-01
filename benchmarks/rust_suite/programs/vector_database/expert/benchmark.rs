//! The benchmark: three collections that are filled, searched, changed,
//! recovered and compared with exact search. Most statements are made without
//! their text.

use std::fs;
use std::path::Path;

use crate::collection::NewPoints;
use crate::error::{Fault, Result};
use crate::math::Fixed;
use crate::session::Session;
use crate::store::{remove_if_there, LOG, SNAPSHOT, SNAPSHOT_DRAFT};
use crate::syntax::{Comparison, Filter, Method, Search, Select, Statement, Target};
use crate::value::Value;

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
    fn add(&mut self, text: &[u8]) {
        for byte in text {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(1_099_511_628_211);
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
    fn step(&mut self, size: i32) -> i32 {
        self.next() as i32 % (2 * size + 1) - size
    }
}

/// How many of the points of the exact answers an approximate search found.
#[derive(Default)]
struct Recall {
    found: usize,
    wanted: usize,
}

impl Recall {
    fn add(&mut self, approximate: &[u8], exact: &[u8]) {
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
fn found_ids(output: &[u8]) -> Vec<&[u8]> {
    output
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            line.iter()
                .position(|byte| *byte == b' ')
                .map(|end| &line[..end])
        })
        .filter(|id| id[0].is_ascii_digit())
        .collect()
}

struct Benchmark {
    random: Random,
    topics: Vec<Vec<i32>>,
    session: Session,
    checksum: Checksum,
}

impl Benchmark {
    fn run(&mut self, script: &str) {
        let output = self.session.run(script.as_bytes());
        self.checksum.add(&output);
    }

    /// Appends the components of a vector, in thousandths.
    fn vector(&mut self, out: &mut Vec<i32>) {
        let topic = &self.topics[self.random.next() % TOPICS];
        out.extend(topic.iter().map(|x| x + self.random.step(450)));
    }

    fn point(&mut self, id: usize, out: &mut NewPoints) {
        out.ids.push(id as i64);
        self.vector(&mut out.components);
        let r = self.random.next();
        let price = Value::Int((r / 12 % 10_000) as i64);
        let mut tags = vec![TAGS[r / 1000 % 8].to_string()];
        if !r.is_multiple_of(2) {
            tags.push(TAGS[r / 8000 % 8].to_string());
            tags.sort_unstable();
            tags.dedup();
        }
        out.values.extend([
            Value::Text(CATEGORIES[r % 12].to_string()),
            if r.is_multiple_of(17) {
                Value::Null
            } else {
                price
            },
            Value::Bool(!(r / 7).is_multiple_of(3)),
            Value::Tags(tags),
        ]);
    }

    fn points(&mut self, name: &str, replace: bool, first: usize, count: usize) {
        for start in (first..first + count).step_by(BATCH) {
            let end = (start + BATCH).min(first + count);
            let mut points = NewPoints::default();
            (start..end).for_each(|id| self.point(id, &mut points));
            let output = self.session.put(name, points, replace);
            self.checksum.add(&output);
        }
    }

    fn filter(&mut self, j: usize) -> Option<Filter> {
        let r = self.random.next();
        let category = |number: usize| Value::Text(CATEGORIES[number % 12].to_string());
        let compare = |name: &str, comparison, value| {
            Box::new(Filter::Compare {
                name: name.to_string(),
                comparison,
                value,
            })
        };
        Some(match j % 5 {
            0 => return None,
            1 => *compare("category", Comparison::Equal, category(r)),
            2 => Filter::And(
                compare(
                    "price",
                    Comparison::Less,
                    Value::Int((r % 3000 + 200) as i64),
                ),
                compare("stock", Comparison::Equal, Value::Bool(true)),
            ),
            3 => Filter::Or(
                Box::new(Filter::Has {
                    name: "tags".to_string(),
                    tag: TAGS[r % 8].to_string(),
                }),
                Box::new(Filter::In {
                    name: "category".to_string(),
                    values: vec![category(r), category(r / 12)],
                }),
            ),
            _ => Filter::And(
                Box::new(Filter::Between {
                    name: "price".to_string(),
                    low: Value::Int((r % 9000) as i64),
                    high: Value::Int((r % 9000 + 60) as i64),
                }),
                Box::new(Filter::Not(compare(
                    "stock",
                    Comparison::Equal,
                    Value::Bool(false),
                ))),
            ),
        })
    }

    /// `options` are `ef`, `probe` and `oversample`.
    fn searches(&mut self, name: &str, count: usize, options: [i64; 3]) {
        for (j, start) in (0..count).step_by(TARGETS).enumerate() {
            let targets = (start..count.min(start + TARGETS))
                .map(|_| self.target())
                .collect();
            let filter = self.filter(j);
            let select = ["category", "price"].map(str::to_string).to_vec();
            self.search(name, targets, filter, None, options, select);
        }
    }

    fn target(&mut self) -> Target {
        let mut vector = Vec::with_capacity(self.topics[0].len());
        self.vector(&mut vector);
        Target::Vector(vector)
    }

    fn search(
        &mut self,
        name: &str,
        targets: Vec<Target>,
        filter: Option<Filter>,
        using: Option<Method>,
        [ef, probe, oversample]: [i64; 3],
        select: Vec<String>,
    ) -> Vec<u8> {
        let output = self.session.answer(Statement::Search(Search {
            name: name.to_string(),
            targets,
            limit: 10,
            filter,
            using,
            ef,
            probe,
            oversample,
            select: Select::Fields(select),
        }));
        self.checksum.add(&output);
        output
    }

    fn compare(&mut self, name: &str, vector: &[i32], method: Method, recall: &mut Recall) {
        let mut search = |method| {
            let targets = vec![Target::Vector(vector.to_vec())];
            self.search(name, targets, None, Some(method), [100, 6, 4], Vec::new())
        };
        recall.add(&search(method), &search(Method::Exact));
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
        self.points("items", false, 0, n / 2);
        self.run("create index on items using hnsw (m = 12, ef = 60, seed = 77);");
        self.points("items", false, n / 2, n - n / 2);
        self.points("docs", false, 0, n);
        self.run(&format!(
            "create index on docs using ivf (lists = {}, rounds = 5);
             create index on docs using quantized;
             create index on docs (tags);",
            (n / 100).max(4)
        ));
        self.points("ads", false, 0, n / 4);
        self.run("create index on ads using quantized;");

        self.searches("items", q, [64, 4, 4]);
        self.searches("docs", q, [64, 6, 4]);
        self.searches("ads", q / 4, [64, 4, 4]);
        self.run("checkpoint;");

        self.points("items", true, n - n / 20, n / 10);
        self.run(
            r#"delete from items where price between 1000 and 1500;
               update items set price = 77, tags = ["moved"]
                   where category == "vase" and stock == true;
               delete from docs where tags has "rare" and not price > 5000;
               update docs set category = "none" where price is null;"#,
        );
        self.points("docs", false, n, n / 20);
        self.run("drop index on items (category); tear 3; reopen;");

        self.searches("items", q, [100, 4, 4]);
        self.searches("docs", q, [64, 6, 6]);
        self.run(&format!(
            r#"compact docs; checkpoint; reopen;
               stats items; stats docs; stats ads;
               explain search items near id 1 limit 10 where price < 50 and stock == true;
               explain search docs near id {n} limit 10 where price < 50;
               count items where category == "vase" and tags has "moved";"#
        ));

        let (mut hnsw, mut ivf) = (Recall::default(), Recall::default());
        let mut vector = Vec::with_capacity(d);
        for _ in 0..(q / 8).max(1) {
            vector.clear();
            self.vector(&mut vector);
            self.compare("items", &vector, Method::Hnsw, &mut hnsw);
            self.compare("docs", &vector, Method::Ivf, &mut ivf);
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
    let share = |recall: &Recall| {
        let mut text = Vec::new();
        recall.share().write(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    };
    Ok(format!(
        "vector_database points={points} hnsw_recall={} ivf_recall={} stored={} files={} checksum={}",
        share(&hnsw),
        share(&ivf),
        snapshot.len(),
        crc.finalize(),
        benchmark.checksum.0
    ))
}
