// Finds the most similar documents to a query, among those that match a filter.
const WIDTH: usize = 64;
const KEEP: usize = 10;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Document {
    id: i64,
    language: String,
    year: i64,
    vector: Vec<f32>,
    norm: f32,
}

#[derive(Clone, Copy)]
struct Hit {
    score: f32,
    id: i64,
}

fn make_vector(rng: &mut Rng) -> Vec<f32> {
    (0..WIDTH)
        .map(|_| (rng.next() % 2001 - 1000) as f32 / 1000.0)
        .collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn norm(a: &[f32]) -> f32 {
    dot(a, a).sqrt()
}

fn worse(a: Hit, b: Hit) -> bool {
    if a.score != b.score {
        return a.score < b.score;
    }
    a.id > b.id
}

fn offer(heap: &mut Vec<Hit>, hit: Hit) {
    if heap.len() < KEEP {
        heap.push(hit);
        let mut i = heap.len() - 1;
        while i > 0 {
            let parent = (i - 1) / 2;
            if !worse(heap[i], heap[parent]) {
                break;
            }
            heap.swap(i, parent);
            i = parent;
        }
        return;
    }
    if !worse(heap[0], hit) {
        return;
    }
    heap[0] = hit;
    let mut i = 0;
    loop {
        let mut child = 2 * i + 1;
        if child >= heap.len() {
            break;
        }
        if child + 1 < heap.len() && worse(heap[child + 1], heap[child]) {
            child += 1;
        }
        if !worse(heap[child], heap[i]) {
            break;
        }
        heap.swap(i, child);
        i = child;
    }
}

fn search(documents: &[Document], query: &[f32], language: &str, since: i64) -> Vec<Hit> {
    let length = norm(query);
    let mut heap = Vec::new();
    for document in documents {
        if document.year >= since && document.language == language {
            let score = dot(query, &document.vector) / (length * document.norm);
            offer(
                &mut heap,
                Hit {
                    score,
                    id: document.id,
                },
            );
        }
    }
    heap.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
    heap
}

fn main() {
    let count: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let languages = ["en", "fr", "de", "yo", "ja"];
    let mut rng = Rng { state: 23 };
    let mut documents = Vec::new();
    for id in 0..count {
        let language = languages[rng.next() as usize % 5].to_string();
        let year = 2000 + rng.next() % 25;
        let vector = make_vector(&mut rng);
        let norm = norm(&vector);
        documents.push(Document {
            id,
            language,
            year,
            vector,
            norm,
        });
    }
    let mut check = 0;
    let mut total = 0.0;
    let mut found = 0;
    for q in 0..50 {
        let query = make_vector(&mut rng);
        let since = 2000 + rng.next() % 15;
        for hit in search(&documents, &query, languages[q % 5], since) {
            check = (check * 31 + hit.id) % 1000000007;
            total += hit.score as f64;
            found += 1;
        }
    }
    println!(
        "filtered_cosine_top_k documents={count} found={found} check={check} score={total:.3}"
    );
}
