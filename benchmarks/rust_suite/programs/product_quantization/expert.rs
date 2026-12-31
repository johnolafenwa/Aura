//! Stores vectors in a few bytes each and searches them in that form, as large vector
//! stores do: every vector is cut into parts, and each part becomes the number of the
//! closest entry in a code book.
//!
//! A question looks up its distance to every code once. The best hundred vectors are
//! then compared in full. Numbers have 8 bits, and a part is compared with all
//! entries of its code book at once.
const TOP: usize = 10;
const SHORTLIST: usize = 100;
const ROUNDS: usize = 5;
const TOPICS: usize = 200;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A whole number between -limit and limit.
    fn step(&mut self, limit: i64) -> i64 {
        self.next() % (2 * limit + 1) - limit
    }
}

const ENTRIES: usize = 256;

/// The squared distances to all entries of a code book.
type Table = [i32; ENTRIES];

/// The entries of one part, turned so that the first numbers of all entries come first.
/// Entries that are not used hold a far away number.
struct Book {
    columns: Vec<[i16; ENTRIES]>,
}

const UNUSED: i16 = 5000;

/// The totals that the program prints.
#[derive(Default)]
struct Totals {
    short_found: usize,
    found: usize,
    sum: i64,
    checksum: u64,
}

impl Book {
    #[inline(always)]
    fn distances(&self, part: &[i8]) -> Table {
        let mut table = [0; ENTRIES];
        for (column, value) in self.columns.iter().zip(part) {
            let value = *value as i16;
            for (far, entry) in table.iter_mut().zip(column) {
                let gap = (*entry - value) as i32;
                *far += gap * gap;
            }
        }
        table
    }

    #[inline(always)]
    fn closest(&self, part: &[i8]) -> usize {
        let table = self.distances(part);
        let least = table.iter().fold(i32::MAX, |least, far| least.min(*far));
        table.iter().position(|far| *far == least).unwrap()
    }
}

#[inline(always)]
fn train(vectors: &[i8], dim: usize, start: usize, width: usize, entries: usize) -> Book {
    let count = vectors.len() / dim;
    let sample = count.min(entries * 20);
    let part = |row: usize| &vectors[row * dim + start..][..width];
    let mut book = Book {
        columns: vec![[UNUSED; ENTRIES]; width],
    };
    for entry in 0..entries {
        for (column, value) in book.columns.iter_mut().zip(part(entry * count / entries)) {
            column[entry] = *value as i16;
        }
    }
    for _ in 0..ROUNDS {
        let mut sums = vec![[0i32; ENTRIES]; width];
        let mut sizes = [0i32; ENTRIES];
        for i in 0..sample {
            let part = part(i * count / sample);
            let entry = book.closest(part);
            sizes[entry] += 1;
            for (sums, value) in sums.iter_mut().zip(part) {
                sums[entry] += *value as i32;
            }
        }
        for (column, sums) in book.columns.iter_mut().zip(&sums) {
            for ((value, sum), size) in column.iter_mut().zip(sums).zip(sizes) {
                if size > 0 {
                    *value = ((*sum as f32 / size as f32) as f64 + 0.5).floor() as i16;
                }
            }
        }
    }
    book
}

/// Finds the smallest sums of table entries. Vectors have PARTS codes.
#[inline(always)]
fn scan<const PARTS: usize>(codes: &[u8], tables: &[Table], best: &mut Vec<(i32, u32)>) {
    let tables: &[Table; PARTS] = tables.try_into().unwrap();
    let mut worst = i32::MAX;
    for (id, codes) in codes.as_chunks::<PARTS>().0.iter().enumerate() {
        let mut far = 0;
        for part in 0..PARTS {
            far += tables[part][codes[part] as usize];
        }
        // An equal distance loses, because its number is higher.
        if far < worst {
            offer(best, SHORTLIST, (far, id as u32));
            if best.len() == SHORTLIST {
                worst = best[SHORTLIST - 1].0;
            }
        }
    }
}

fn scan_any(codes: &[u8], tables: &[Table], best: &mut Vec<(i32, u32)>) {
    for (id, codes) in codes.chunks_exact(tables.len()).enumerate() {
        let parts = codes.iter().zip(tables);
        let far = parts.map(|(code, table)| table[*code as usize]).sum();
        offer(best, SHORTLIST, (far, id as u32));
    }
}

/// Keeps the smallest pairs of distance and id in order.
fn offer(best: &mut Vec<(i32, u32)>, limit: usize, pair: (i32, u32)) {
    if best.len() == limit && pair >= best[limit - 1] {
        return;
    }
    if best.len() == limit {
        best.pop();
    }
    let place = best.partition_point(|other| *other <= pair);
    best.insert(place, pair);
}

/// The squared distance between two vectors.
fn distance(a: &[i8], b: &[i8]) -> i32 {
    let gaps = a.iter().zip(b).map(|(a, b)| *a as i32 - *b as i32);
    gaps.map(|gap| gap * gap).sum()
}

#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2")]
fn distance_avx2(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::x86_64::*;
    let mut sums = _mm256_setzero_si256();
    let (a, a_rest) = a.as_chunks::<16>();
    let (b, b_rest) = b.as_chunks::<16>();
    for (a, b) in a.iter().zip(b) {
        // SAFETY: Both arrays hold sixteen bytes.
        let (a, b) = unsafe {
            (
                _mm_loadu_si128(a.as_ptr().cast()),
                _mm_loadu_si128(b.as_ptr().cast()),
            )
        };
        let gaps = _mm256_sub_epi16(_mm256_cvtepi8_epi16(a), _mm256_cvtepi8_epi16(b));
        sums = _mm256_add_epi32(sums, _mm256_madd_epi16(gaps, gaps));
    }
    let four = _mm_add_epi32(
        _mm256_castsi256_si128(sums),
        _mm256_extracti128_si256::<1>(sums),
    );
    let two = _mm_add_epi32(four, _mm_unpackhi_epi64(four, four));
    let one = _mm_add_epi32(two, _mm_shuffle_epi32::<1>(two));
    _mm_cvtsi128_si32(one) + distance(a_rest, b_rest)
}

#[inline(always)]
fn compare(
    vectors: &[i8],
    ids: impl Iterator<Item = u32>,
    question: &[i8],
    best: &mut Vec<(i32, u32)>,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) {
    best.clear();
    for id in ids {
        let vector = &vectors[id as usize * question.len()..][..question.len()];
        offer(best, TOP, (distance(vector, question), id));
    }
}

#[inline(always)]
fn search_with(
    vectors: &[i8],
    questions: &[i8],
    dim: usize,
    parts: usize,
    entries: usize,
    distance: impl Fn(&[i8], &[i8]) -> i32,
) -> Totals {
    let width = dim / parts;
    let books: Vec<Book> = (0..parts)
        .map(|part| train(vectors, dim, part * width, width, entries))
        .collect();
    let mut codes = Vec::with_capacity(vectors.len() / width);
    for vector in vectors.chunks_exact(dim) {
        for (book, part) in books.iter().zip(vector.chunks_exact(width)) {
            codes.push(book.closest(part) as u8);
        }
    }
    let mut totals = Totals::default();
    let mut tables = vec![[0; ENTRIES]; parts];
    let mut shortlist = Vec::with_capacity(SHORTLIST);
    let mut best = Vec::with_capacity(TOP);
    let mut exact = Vec::with_capacity(TOP);
    for (row, question) in questions.chunks_exact(dim).enumerate() {
        let question_parts = question.chunks_exact(width);
        for ((table, book), part) in tables.iter_mut().zip(&books).zip(question_parts) {
            *table = book.distances(part);
        }
        shortlist.clear();
        match parts {
            8 => scan::<8>(&codes, &tables, &mut shortlist),
            16 => scan::<16>(&codes, &tables, &mut shortlist),
            _ => scan_any(&codes, &tables, &mut shortlist),
        }
        let ids = shortlist.iter().map(|(_, id)| *id);
        compare(vectors, ids, question, &mut best, &distance);
        for (far, id) in &best {
            totals.sum += *far as i64;
            totals.checksum = (totals.checksum * 31 + *id as u64) % 1000000007;
        }
        if row.is_multiple_of(10) {
            let all = 0..(vectors.len() / dim) as u32;
            compare(vectors, all, question, &mut exact, &distance);
            for pair in &exact {
                let is_short = shortlist[..TOP].iter().any(|(_, id)| *id == pair.1);
                totals.short_found += usize::from(is_short);
                totals.found += usize::from(best.contains(pair));
            }
        }
    }
    for code in codes {
        totals.checksum = (totals.checksum * 31 + code as u64) % 1000000007;
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn search_avx2(
    vectors: &[i8],
    questions: &[i8],
    dim: usize,
    parts: usize,
    entries: usize,
) -> Totals {
    search_with(vectors, questions, dim, parts, entries, |a, b| {
        distance_avx2(a, b)
    })
}

fn search(vectors: &[i8], questions: &[i8], dim: usize, parts: usize, entries: usize) -> Totals {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        // SAFETY: The processor has AVX2, as checked above.
        return unsafe { search_avx2(vectors, questions, dim, parts, entries) };
    }
    search_with(vectors, questions, dim, parts, entries, distance)
}

/// Vectors that lie around some topics.
fn make_vectors(count: usize, dim: usize, topics: &[i64], rng: &mut Rng) -> Vec<i8> {
    let mut values = Vec::with_capacity(count * dim);
    for _ in 0..count {
        let topic = rng.next() as usize % TOPICS;
        let center = &topics[topic * dim..][..dim];
        values.extend(center.iter().map(|value| (value + rng.step(45)) as i8));
    }
    values
}

fn main() {
    let mut args = std::env::args().skip(1).map(|arg| arg.parse().unwrap());
    let count: usize = args.next().unwrap();
    let dim: usize = args.next().unwrap();
    let parts: usize = args.next().unwrap();
    let entries: usize = args.next().unwrap();
    let question_count: usize = args.next().unwrap();
    let mut rng = Rng { state: 8401 };
    let topics: Vec<i64> = (0..TOPICS * dim).map(|_| rng.step(60)).collect();
    let vectors = make_vectors(count, dim, &topics, &mut rng);
    let questions = make_vectors(question_count, dim, &topics, &mut rng);
    let Totals {
        short_found,
        found,
        sum,
        checksum,
    } = search(&vectors, &questions, dim, parts, entries);
    let wanted = (question_count.div_ceil(10) * TOP) as f64;
    println!(
        "product_quantization vectors={count} bytes={} questions={question_count} recall={:.4} reranked={:.4} sum={sum} checksum={checksum}",
        count * parts,
        short_found as f64 / wanted,
        found as f64 / wanted
    );
}
