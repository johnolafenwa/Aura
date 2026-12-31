// A model server's answer cache that is searched by meaning. See ../../SPEC.md.
use std::collections::HashMap;

const WIDTH: usize = 32;
const TOPICS: i64 = 200;
const POPULAR_TOPICS: i64 = 20;
const TENANTS: i64 = 8;
const ENTRIES_PER_TENANT: usize = 64;
const LIFETIME: i64 = 4000;
const WORDS: [&str; 10] = [
    "model", "weights", "answer", "context", "token", "layer", "sample", "batch", "prompt", "memory",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    fn component(&mut self) -> f32 {
        (self.next() % 2001 - 1000) as f32 / 1000.0
    }
}

struct Entry {
    vector: Vec<f32>,
    answer: String,
    expires: i64,
    last_used: i64,
}

struct Request {
    tenant: String,
    topic: i64,
    vector: Vec<f32>,
}

struct SemanticCache {
    threshold: f32,
    tenants: HashMap<String, Vec<Entry>>,
    hits: i64,
    misses: i64,
    expired: i64,
    evicted: i64,
}

impl SemanticCache {
    fn lookup(&mut self, tenant: &str, vector: &[f32], now: i64) -> Option<(usize, f32)> {
        let mut best = None;
        let mut best_score = self.threshold;
        if let Some(entries) = self.tenants.get_mut(tenant) {
            let mut i = 0;
            while i < entries.len() {
                if entries[i].expires <= now {
                    entries.swap_remove(i);
                    self.expired += 1;
                    continue;
                }
                let score = dot(&entries[i].vector, vector);
                if score > best_score {
                    best = Some(i);
                    best_score = score;
                }
                i += 1;
            }
            if let Some(best) = best {
                entries[best].last_used = now;
            }
        }
        match best {
            Some(best) => {
                self.hits += 1;
                Some((best, best_score))
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    fn store(&mut self, tenant: &str, entry: Entry) {
        match self.tenants.get_mut(tenant) {
            Some(entries) => {
                if entries.len() == ENTRIES_PER_TENANT {
                    let mut oldest = 0;
                    for i in 1..entries.len() {
                        if entries[i].last_used < entries[oldest].last_used {
                            oldest = i;
                        }
                    }
                    entries[oldest] = entry;
                    self.evicted += 1;
                } else {
                    entries.push(entry);
                }
            }
            None => {
                self.tenants.insert(tenant.to_string(), vec![entry]);
            }
        }
    }
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    let mut total = 0.0;
    for (a, b) in left.iter().zip(right) {
        total += a * b;
    }
    total
}

fn normalise(vector: &mut [f32]) {
    let length = (dot(vector, vector) as f64).sqrt() as f32;
    for value in vector {
        *value /= length;
    }
}

fn make_centres(rng: &mut Rng) -> Vec<Vec<f32>> {
    let mut centres = Vec::new();
    for _ in 0..TOPICS {
        let mut centre: Vec<f32> = (0..WIDTH).map(|_| rng.component()).collect();
        normalise(&mut centre);
        centres.push(centre);
    }
    centres
}

fn make_request(rng: &mut Rng, centres: &[Vec<f32>]) -> Request {
    let tenant = format!("tenant-{}", rng.next() % TENANTS);
    let mut topic = rng.next() % TOPICS;
    if rng.next() % 2 == 0 {
        topic %= POPULAR_TOPICS;
    }
    let mut vector: Vec<f32> = centres[topic as usize].iter().map(|value| value + rng.component() * 0.1).collect();
    normalise(&mut vector);
    Request { tenant, topic, vector }
}

fn write_answer(rng: &mut Rng, number: i64, topic: i64) -> String {
    let mut words = Vec::new();
    for _ in 0..6 + rng.next() % 10 {
        words.push(WORDS[rng.next() as usize % WORDS.len()]);
    }
    format!("Answer {number} on topic {topic}: {}", words.join(" "))
}

fn main() {
    let requests: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: semantic_response_cache <requests>");
    let mut rng = Rng { state: 1201 };
    let centres = make_centres(&mut rng);
    let mut cache = SemanticCache { threshold: 0.8, tenants: HashMap::new(), hits: 0, misses: 0, expired: 0, evicted: 0 };
    let mut answer_bytes = 0;
    let mut similarity = 0.0f64;
    for now in 0..requests {
        let request = make_request(&mut rng, &centres);
        if let Some((position, score)) = cache.lookup(&request.tenant, &request.vector, now) {
            answer_bytes += cache.tenants[&request.tenant][position].answer.len();
            similarity += score as f64;
        } else {
            let answer = write_answer(&mut rng, now, request.topic);
            answer_bytes += answer.len();
            let entry = Entry { vector: request.vector, answer, expires: now + LIFETIME, last_used: now };
            cache.store(&request.tenant, entry);
        }
    }
    println!(
        "semantic_response_cache requests={requests} hits={} misses={} expired={} evicted={} answer_bytes={answer_bytes} similarity={similarity:.3}",
        cache.hits, cache.misses, cache.expired, cache.evicted
    );
}
