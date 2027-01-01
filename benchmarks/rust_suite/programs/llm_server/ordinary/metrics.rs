//! What the server counts, and the page that shows it.

use std::collections::BTreeMap;
use std::fmt::{Display, Write};

const STEP_BOUNDS: [u64; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
/// The bounds of the time to the first token, as text and in milliseconds.
const TIME_BOUNDS: [(&str, u64); 9] = [
    ("0.005", 5),
    ("0.01", 10),
    ("0.025", 25),
    ("0.05", 50),
    ("0.1", 100),
    ("0.25", 250),
    ("0.5", 500),
    ("1", 1000),
    ("2.5", 2500),
];

/// Values by bound. The bounds are inclusive.
struct Histogram {
    bounds: Vec<u64>,
    counts: Vec<u64>,
    sum: u64,
    count: u64,
}

impl Histogram {
    fn new(bounds: impl IntoIterator<Item = u64>) -> Self {
        let bounds: Vec<u64> = bounds.into_iter().collect();
        Self {
            counts: vec![0; bounds.len()],
            bounds,
            sum: 0,
            count: 0,
        }
    }

    fn add(&mut self, value: u64) {
        if let Some(place) = self.bounds.iter().position(|&bound| value <= bound) {
            self.counts[place] += 1;
        }
        self.sum += value;
        self.count += 1;
    }
}

pub struct Metrics {
    statuses: BTreeMap<u16, u64>,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub generated_tokens: u64,
    pub preemptions: u64,
    step_tokens: Histogram,
    first_token: Histogram,
}

/// What the page shows of the state of the engine.
pub struct Gauges<'a> {
    pub user_tokens: Vec<(&'a str, u64)>,
    pub running: usize,
    pub waiting: usize,
    pub used: usize,
    pub cached: usize,
    pub free: usize,
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            statuses: BTreeMap::new(),
            prompt_tokens: 0,
            cached_tokens: 0,
            generated_tokens: 0,
            preemptions: 0,
            step_tokens: Histogram::new(STEP_BOUNDS),
            first_token: Histogram::new(TIME_BOUNDS.map(|(_, bound)| bound)),
        }
    }

    pub fn answered(&mut self, status: u16) {
        *self.statuses.entry(status).or_default() += 1;
    }

    pub fn step(&mut self, tokens: usize) {
        self.step_tokens.add(tokens as u64);
    }

    pub fn first_token(&mut self, milliseconds: u64) {
        self.first_token.add(milliseconds);
    }

    pub fn page(&self, gauges: &Gauges) -> String {
        let mut page = Page(String::new());
        page.family(
            "llm_requests_total",
            "counter",
            "Answered requests by status code.",
        );
        for (status, count) in &self.statuses {
            page.labelled("llm_requests_total", "code", &status.to_string(), count);
        }
        page.family("llm_tokens_total", "counter", "Tokens by kind.");
        page.labelled("llm_tokens_total", "kind", "prompt", self.prompt_tokens);
        page.labelled("llm_tokens_total", "kind", "cached", self.cached_tokens);
        page.labelled(
            "llm_tokens_total",
            "kind",
            "generated",
            self.generated_tokens,
        );
        page.family(
            "llm_user_tokens_total",
            "counter",
            "Prompt and generated tokens by user.",
        );
        for (user, count) in &gauges.user_tokens {
            page.labelled("llm_user_tokens_total", "user", user, count);
        }
        page.family(
            "llm_preemptions_total",
            "counter",
            "Requests stopped to make room.",
        );
        page.plain("llm_preemptions_total", self.preemptions);
        page.family("llm_requests_running", "gauge", "Requests in the batch.");
        page.plain("llm_requests_running", gauges.running);
        page.family("llm_requests_waiting", "gauge", "Requests that wait.");
        page.plain("llm_requests_waiting", gauges.waiting);
        page.family(
            "llm_cache_pages",
            "gauge",
            "Pages of the key/value cache by state.",
        );
        page.labelled("llm_cache_pages", "state", "used", gauges.used);
        page.labelled("llm_cache_pages", "state", "cached", gauges.cached);
        page.labelled("llm_cache_pages", "state", "free", gauges.free);

        let bounds = STEP_BOUNDS.map(|bound| bound.to_string());
        let sum = self.step_tokens.sum.to_string();
        page.family("llm_step_tokens", "histogram", "Tokens in a step.");
        page.histogram(
            "llm_step_tokens",
            &self.step_tokens,
            bounds.iter().map(String::as_str),
            &sum,
        );
        let bounds = TIME_BOUNDS.iter().map(|&(text, _)| text);
        let sum = self.first_token.sum;
        let sum = format!("{}.{:03}", sum / 1000, sum % 1000);
        page.family(
            "llm_first_token_seconds",
            "histogram",
            "Time to the first token.",
        );
        page.histogram("llm_first_token_seconds", &self.first_token, bounds, &sum);
        page.0
    }
}

struct Page(String);

impl Page {
    fn family(&mut self, name: &str, kind: &str, text: &str) {
        let _ = write!(self.0, "# HELP {name} {text}\n# TYPE {name} {kind}\n");
    }

    fn plain(&mut self, name: &str, value: impl Display) {
        let _ = writeln!(self.0, "{name} {value}");
    }

    fn labelled(&mut self, name: &str, label: &str, text: &str, value: impl Display) {
        let text = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        let _ = writeln!(self.0, "{name}{{{label}=\"{text}\"}} {value}");
    }

    fn histogram<'a>(
        &mut self,
        name: &str,
        histogram: &Histogram,
        bounds: impl Iterator<Item = &'a str>,
        sum: &str,
    ) {
        let bucket = format!("{name}_bucket");
        let mut total = 0;
        for (bound, count) in bounds.zip(&histogram.counts) {
            total += count;
            self.labelled(&bucket, "le", bound, total);
        }
        self.labelled(&bucket, "le", "+Inf", histogram.count);
        self.plain(&format!("{name}_sum"), sum);
        self.plain(&format!("{name}_count"), histogram.count);
    }
}
