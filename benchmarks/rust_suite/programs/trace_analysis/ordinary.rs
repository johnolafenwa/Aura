//! Finds where the time goes in the traces of agent runs.
//!
//! The calls of all runs arrive mixed, as lines of JSON. Some arrive twice and some never.
//! They are put together into one tree for each run. The report says how long each
//! kind of call took by itself, how much of the longest chain it holds, and which calls
//! took far longer than usual.
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::HashMap;

const NAMES: [&str; 8] = [
    "agent.run",
    "llm.plan",
    "tool.search",
    "tool.read",
    "tool.code",
    "http.get",
    "db.query",
    "llm.summarise",
];
/// The kinds of calls that each kind makes, and its own time in milliseconds.
const INSIDE: [&[usize]; 8] = [&[1, 2, 3, 4], &[], &[5, 6], &[5, 7], &[6, 7], &[], &[], &[]];
const LENGTHS: [i64; 8] = [40, 800, 50, 30, 100, 120, 20, 900];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }

    fn below(&mut self, limit: i64) -> i64 {
        self.next() as i64 % limit
    }
}

/// Writes a call and all calls inside it, and returns when it ended.
fn make_call(
    trace: &str,
    parent: &str,
    kind: usize,
    start: i64,
    lines: &mut Vec<String>,
    rng: &mut Rng,
) -> i64 {
    let id = format!("{:08x}", rng.next());
    let calls = if kind == 0 {
        6 + rng.next() % 20
    } else {
        rng.next() % 4
    };
    let mut now = start;
    let mut latest = start;
    let inside = INSIDE[kind];
    if !inside.is_empty() {
        for _ in 0..calls {
            // Half of the calls wait for the ones before them.
            if rng.next().is_multiple_of(2) {
                now = latest;
            }
            let child = inside[rng.next() % inside.len()];
            let begin = now + rng.below(5);
            let end = make_call(trace, &format!("\"{id}\""), child, begin, lines, rng);
            latest = latest.max(end);
        }
    }
    let mut alone = LENGTHS[kind] / 2 + rng.below(LENGTHS[kind]);
    if rng.next().is_multiple_of(40) {
        alone *= 10;
    }
    let end = latest + alone;
    let tokens = if kind == 1 || kind == 7 {
        rng.next() % 2000
    } else {
        0
    };
    let ok = !rng.next().is_multiple_of(25);
    let name = NAMES[kind];
    let line = format!(
        r#"{{"trace":"{trace}","id":"{id}","parent":{parent},"name":"{name}","start":{start},"end":{end},"ok":{ok},"tokens":{tokens}}}"#
    );
    let luck = rng.next() % 60;
    if luck == 1 {
        lines.push(line.clone());
    }
    if luck != 0 {
        lines.push(line);
    }
    end
}

fn make_lines(traces: usize, rng: &mut Rng) -> Vec<String> {
    let mut lines = Vec::new();
    for _ in 0..traces {
        let trace = format!("{:08x}{:08x}", rng.next(), rng.next());
        let start = 1700000000000 + rng.below(1000000);
        make_call(&trace, "null", 0, start, &mut lines, rng);
    }
    for i in (1..lines.len()).rev() {
        lines.swap(i, i - rng.next() % (i + 1).min(500));
    }
    lines
}

#[derive(Deserialize)]
struct Call {
    trace: String,
    id: String,
    parent: Option<String>,
    name: String,
    start: i64,
    end: i64,
    ok: bool,
    tokens: i64,
}

#[derive(Default)]
struct Trace {
    spans: Vec<Call>,
    /// The place of each span by its id.
    places: HashMap<String, usize>,
    root: Option<usize>,
    children: Vec<Vec<usize>>,
}

impl Trace {
    /// Finds the children of each span. Calls whose parent never arrived go under the root.
    fn link(&mut self, root: usize) -> usize {
        let mut lost = 0;
        self.children = vec![Vec::new(); self.spans.len()];
        for (place, span) in self.spans.iter().enumerate() {
            if place == root {
                continue;
            }
            let parent = span.parent.as_ref().map(|id| self.places.get(id));
            if parent == Some(None) {
                lost += 1;
            }
            self.children[*parent.flatten().unwrap_or(&root)].push(place);
        }
        lost
    }

    /// The time in which none of the calls inside a span ran.
    fn time_alone(&self, place: usize) -> i64 {
        let mut order = self.children[place].clone();
        order.sort_by_key(|&child| self.spans[child].start);
        let span = &self.spans[place];
        let mut covered = 0;
        let mut reached = span.start;
        for child in order {
            let start = reached.max(self.spans[child].start);
            let end = self.spans[child].end;
            if end > start {
                covered += end - start;
                reached = end;
            }
        }
        span.end - span.start - covered
    }

    /// Walks back from the end of a span through the calls that it waited for last, and
    /// adds the time in between to the span itself.
    fn follow(&self, place: usize, waited: &mut [i64]) {
        let mut time = self.spans[place].end;
        let mut order = self.children[place].clone();
        order.sort_by_key(|&child| Reverse(self.spans[child].end));
        for child in order {
            if self.spans[child].end > time {
                continue;
            }
            waited[place] += time - self.spans[child].end;
            self.follow(child, waited);
            time = self.spans[child].start;
        }
        waited[place] += time - self.spans[place].start;
    }
}

#[derive(Default)]
struct Kind {
    errors: usize,
    tokens: i64,
    alone: i64,
    /// Time on the longest chain of its run.
    waited: i64,
    lengths: Vec<i64>,
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng(419);
    let lines = make_lines(count, &mut rng);
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut traces: Vec<Trace> = Vec::new();
    let (mut twice, mut bad) = (0, 0);
    for line in &lines {
        let Ok(span) = serde_json::from_str::<Call>(line) else {
            bad += 1;
            continue;
        };
        let number = match numbers.get(&span.trace) {
            Some(&number) => number,
            None => {
                traces.push(Trace::default());
                numbers.insert(span.trace.clone(), traces.len() - 1);
                traces.len() - 1
            }
        };
        let trace = &mut traces[number];
        if trace.places.contains_key(&span.id) {
            twice += 1;
            continue;
        }
        let place = trace.spans.len();
        trace.places.insert(span.id.clone(), place);
        if span.parent.is_none() {
            trace.root = Some(place);
        }
        trace.spans.push(span);
    }
    let mut kinds: HashMap<String, Kind> = HashMap::new();
    let (mut spans, mut lost, mut rootless, mut checksum) = (0, 0, 0, 0u64);
    for trace in &mut traces {
        spans += trace.spans.len();
        let Some(root) = trace.root else {
            rootless += 1;
            continue;
        };
        lost += trace.link(root);
        let mut waited = vec![0; trace.spans.len()];
        trace.follow(root, &mut waited);
        for (place, span) in trace.spans.iter().enumerate() {
            let alone = trace.time_alone(place);
            if !kinds.contains_key(&span.name) {
                kinds.insert(span.name.clone(), Kind::default());
            }
            let kind = kinds.get_mut(&span.name).unwrap();
            kind.errors += usize::from(!span.ok);
            kind.tokens += span.tokens;
            kind.alone += alone;
            kind.waited += waited[place];
            kind.lengths.push(span.end - span.start);
            checksum = (checksum * 31 + (alone * 7 + waited[place]) as u64) % 1000000007;
        }
    }
    let mut usual: HashMap<&str, i64> = HashMap::new();
    let mut report = Vec::new();
    let mut order: Vec<(&String, &Kind)> = kinds.iter().collect();
    order.sort_by_key(|(_, kind)| Reverse(kind.waited));
    for (name, kind) in order {
        let mut lengths = kind.lengths.clone();
        lengths.sort();
        let half = lengths[lengths.len() / 2];
        usual.insert(name, half);
        let late = lengths[lengths.len() * 95 / 100];
        report.push(format!(
            "{name}: {} calls, {} failed, {} tokens, {} ms alone, {} ms waited for, half under {half} ms, 95% under {late} ms",
            lengths.len(), kind.errors, kind.tokens, kind.alone, kind.waited
        ));
    }
    let mut slow = Vec::new();
    for span in traces.iter().flat_map(|trace| &trace.spans) {
        let length = span.end - span.start;
        if usual
            .get(span.name.as_str())
            .is_some_and(|&half| length > 4 * half)
        {
            slow.push((-length, format!("{} {}", span.name, span.id)));
        }
    }
    slow.sort();
    for (length, name) in slow.iter().take(10) {
        report.push(format!("slow: {name} took {} ms", -length));
    }
    let text = report.join("\n");
    for byte in text.bytes() {
        checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
    }
    println!(
        "trace_analysis traces={count} lines={} spans={spans} twice={twice} bad={bad} lost={lost} rootless={rootless} slow={} report={} checksum={checksum}",
        lines.len(), slow.len(), text.len()
    );
}
