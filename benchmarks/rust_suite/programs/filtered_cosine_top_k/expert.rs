// Finds the most similar documents to a query, among those that match a filter.
// Documents are grouped by language and scored eight at a time. Each lane adds
// in the same order as a plain loop, so the scores are identical.
const WIDTH: usize = 64;
const KEEP: usize = 10;
const LANES: usize = 8;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Runs `$body` compiled for AVX2 where the CPU has it. The arithmetic is the
/// same either way, so the result is too.
macro_rules! widest {
    ($name:ident, $body:ident, ($($arg:ident: $kind:ty),*) $(-> $out:ty)?) => {
        fn $name($($arg: $kind),*) $(-> $out)? {
            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                #[target_feature(enable = "avx2")]
                unsafe fn wide($($arg: $kind),*) $(-> $out)? {
                    $body($($arg),*)
                }
                // SAFETY: the CPU has just been found to support AVX2.
                return unsafe { wide($($arg),*) };
            }
            $body($($arg),*)
        }
    };
}

#[derive(Clone, Copy)]
struct Hit {
    score: f32,
    id: u32,
}

struct Block {
    vectors: [[f32; LANES]; WIDTH],
    norms: [f32; LANES],
    years: [i32; LANES],
    ids: [u32; LANES],
}

const EMPTY: Block = Block {
    vectors: [[0.0; LANES]; WIDTH],
    norms: [1.0; LANES],
    years: [i32::MIN; LANES],
    ids: [0; LANES],
};

fn make_vector(rng: &mut Rng) -> [f32; WIDTH] {
    std::array::from_fn(|_| (rng.next() % 2001 - 1000) as f32 / 1000.0)
}

fn norm(a: &[f32; WIDTH]) -> f32 {
    a.iter().map(|x| x * x).sum::<f32>().sqrt()
}

fn better(a: &Hit, b: &Hit) -> bool {
    a.score > b.score || (a.score == b.score && a.id < b.id)
}

/// Keeps `best` in order, best first.
fn offer(best: &mut Vec<Hit>, hit: Hit) {
    if best.len() == KEEP {
        if !better(&hit, &best[KEEP - 1]) {
            return;
        }
        best.pop();
    }
    let at = best
        .iter()
        .position(|other| better(&hit, other))
        .unwrap_or(best.len());
    best.insert(at, hit);
}

#[inline(always)]
fn search_body(blocks: &[Block], query: &[f32; WIDTH], since: i32, best: &mut Vec<Hit>) {
    let length = norm(query);
    for block in blocks {
        let mut keep = [false; LANES];
        let mut any = false;
        for lane in 0..LANES {
            keep[lane] = block.years[lane] >= since;
            any |= keep[lane];
        }
        if !any {
            continue;
        }
        let mut scores = [0.0f32; LANES];
        for (x, ys) in query.iter().zip(&block.vectors) {
            for lane in 0..LANES {
                scores[lane] += x * ys[lane];
            }
        }
        let floor = if best.len() == KEEP {
            best[KEEP - 1].score
        } else {
            f32::NEG_INFINITY
        };
        let mut wanted = false;
        for lane in 0..LANES {
            scores[lane] /= length * block.norms[lane];
            wanted |= scores[lane] >= floor;
        }
        if wanted {
            for lane in 0..LANES {
                if keep[lane] {
                    offer(
                        best,
                        Hit {
                            score: scores[lane],
                            id: block.ids[lane],
                        },
                    );
                }
            }
        }
    }
}

widest!(search, search_body, (blocks: &[Block], query: &[f32; WIDTH], since: i32, best: &mut Vec<Hit>));

fn main() {
    let count: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    // The language is a number: en, fr, de, yo, ja.
    let mut rng = Rng { state: 23 };
    let mut languages: [Vec<Block>; 5] = Default::default();
    let mut sizes = [0usize; 5];
    for id in 0..count {
        let language = rng.next() as usize % 5;
        let year = 2000 + (rng.next() % 25) as i32;
        let vector = make_vector(&mut rng);
        let lane = sizes[language] % LANES;
        sizes[language] += 1;
        if lane == 0 {
            languages[language].push(EMPTY);
        }
        let block = languages[language].last_mut().unwrap();
        for (row, x) in block.vectors.iter_mut().zip(&vector) {
            row[lane] = *x;
        }
        block.norms[lane] = norm(&vector);
        block.years[lane] = year;
        block.ids[lane] = id;
    }
    let mut check = 0;
    let mut total = 0.0;
    let mut found = 0;
    let mut best = Vec::with_capacity(KEEP + 1);
    for q in 0..50 {
        let query = make_vector(&mut rng);
        let since = 2000 + (rng.next() % 15) as i32;
        best.clear();
        search(&languages[q % 5], &query, since, &mut best);
        for hit in &best {
            check = (check * 31 + hit.id as i64) % 1000000007;
            total += hit.score as f64;
            found += 1;
        }
    }
    println!(
        "filtered_cosine_top_k documents={count} found={found} check={check} score={total:.3}"
    );
}
