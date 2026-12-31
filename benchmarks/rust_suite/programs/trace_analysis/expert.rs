//! Finds where the time goes in the traces of agent runs.
//!
//! Lines are read by a small parser that borrows all text, and the calls are then put in
//! order by run. Working memory is kept from one run to the next.
use hashbrown::HashMap;
use serde::Deserialize;
use std::cmp::Reverse;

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

#[derive(Clone, Copy, Default, Deserialize)]
struct Call<'a> {
    trace: &'a str,
    id: &'a str,
    parent: Option<&'a str>,
    name: &'a str,
    start: i64,
    end: i64,
    ok: bool,
    tokens: i64,
}

/// Reads a flat object without spaces or escapes. Returns None for anything else.
fn read_plain(line: &str) -> Option<Call<'_>> {
    let mut call = Call::default();
    let mut rest = line.strip_prefix('{')?.strip_suffix('}')?;
    let mut seen = 0;
    loop {
        let (key, after) = read_text(rest)?;
        rest = after.strip_prefix(':')?;
        let bit = match key {
            "trace" => {
                (call.trace, rest) = read_text(rest)?;
                1
            }
            "id" => {
                (call.id, rest) = read_text(rest)?;
                2
            }
            "parent" => {
                if let Some(after) = rest.strip_prefix("null") {
                    rest = after;
                } else {
                    let (parent, after) = read_text(rest)?;
                    call.parent = Some(parent);
                    rest = after;
                }
                0
            }
            "name" => {
                (call.name, rest) = read_text(rest)?;
                4
            }
            "start" => {
                (call.start, rest) = read_number(rest)?;
                8
            }
            "end" => {
                (call.end, rest) = read_number(rest)?;
                16
            }
            "ok" => {
                call.ok = rest.starts_with("true");
                rest = rest.strip_prefix(if call.ok { "true" } else { "false" })?;
                32
            }
            "tokens" => {
                (call.tokens, rest) = read_number(rest)?;
                64
            }
            _ => return None,
        };
        seen |= bit;
        if rest.is_empty() {
            return (seen == 127).then_some(call);
        }
        rest = rest.strip_prefix(',')?;
    }
}

fn read_text(text: &str) -> Option<(&str, &str)> {
    let inside = text.strip_prefix('"')?;
    let end = inside
        .bytes()
        .position(|byte| byte == b'"' || byte == b'\\' || byte < 32)?;
    let after = inside[end..].strip_prefix('"')?;
    Some((&inside[..end], after))
}

fn read_number(text: &str) -> Option<(i64, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 18 || (digits > 1 && text.starts_with('0')) {
        return None;
    }
    let value = text[..digits]
        .bytes()
        .fold(0, |value, byte| value * 10 + i64::from(byte - b'0'));
    Some((value, &text[digits..]))
}

/// The tree of one run.
#[derive(Default)]
struct Tree<'a> {
    places: HashMap<&'a str, u32>,
    parents: Vec<u32>,
    /// The children of span i are children[first[i]..first[i + 1]].
    first: Vec<u32>,
    children: Vec<u32>,
    waited: Vec<i64>,
    alone: Vec<i64>,
}

impl<'a> Tree<'a> {
    /// Finds the children of each span. Calls whose parent never arrived go under the root.
    fn link(&mut self, spans: &[Call<'a>], root: usize) -> usize {
        let mut lost = 0;
        self.parents.clear();
        self.first.clear();
        self.first.resize(spans.len() + 2, 0);
        for (place, span) in spans.iter().enumerate() {
            let parent = match span.parent {
                Some(id) => self.places.get(id).copied().unwrap_or_else(|| {
                    lost += usize::from(place != root);
                    root as u32
                }),
                None => root as u32,
            };
            self.parents.push(parent);
            if place != root {
                self.first[parent as usize + 2] += 1;
            }
        }
        for i in 2..self.first.len() {
            self.first[i] += self.first[i - 1];
        }
        self.children.clear();
        self.children.resize(spans.len(), 0);
        for (place, &parent) in self.parents.iter().enumerate() {
            if place != root {
                let at = &mut self.first[parent as usize + 1];
                self.children[*at as usize] = place as u32;
                *at += 1;
            }
        }
        lost
    }

    fn range(&self, place: usize) -> std::ops::Range<usize> {
        self.first[place] as usize..self.first[place + 1] as usize
    }

    /// The time in which none of the calls inside each span ran. Leaves the children with
    /// the last to end in front.
    fn times_alone(&mut self, spans: &[Call<'a>]) {
        self.alone.clear();
        for (place, span) in spans.iter().enumerate() {
            let range = self.range(place);
            let order = &mut self.children[range];
            order.sort_unstable_by_key(|&child| spans[child as usize].start);
            let mut covered = 0;
            let mut reached = span.start;
            for &child in order.iter() {
                let child = &spans[child as usize];
                covered += (child.end - reached.max(child.start)).max(0);
                reached = reached.max(child.end);
            }
            self.alone.push(span.end - span.start - covered);
            order.sort_unstable_by_key(|&child| (Reverse(spans[child as usize].end), child));
        }
    }

    /// Walks back from the end of a span through the calls that it waited for last, and
    /// adds the time in between to the span itself.
    fn follow(&mut self, spans: &[Call<'a>], place: usize) {
        let mut time = spans[place].end;
        let mut sum = 0;
        for at in self.range(place) {
            let child = self.children[at] as usize;
            if spans[child].end > time {
                continue;
            }
            sum += time - spans[child].end;
            self.follow(spans, child);
            time = spans[child].start;
        }
        self.waited[place] = sum + time - spans[place].start;
    }
}

struct Kind<'a> {
    name: &'a str,
    errors: usize,
    tokens: i64,
    alone: i64,
    /// Time on the longest chain of its run.
    waited: i64,
    lengths: Vec<i64>,
    half: i64,
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng(419);
    let lines = make_lines(count, &mut rng);
    let mut numbers: HashMap<&str, u32> = HashMap::with_capacity(count);
    let mut calls: Vec<(u32, Call)> = Vec::with_capacity(lines.len());
    // Where the calls of each run start, once they are in order.
    let mut first = vec![0; 2];
    let mut bad = 0;
    for line in &lines {
        let Some(call) = read_plain(line).or_else(|| serde_json::from_str(line).ok()) else {
            bad += 1;
            continue;
        };
        let next = numbers.len() as u32;
        let number = *numbers.entry(call.trace).or_insert(next);
        if number == next {
            first.push(0);
        }
        first[number as usize + 2] += 1;
        calls.push((number, call));
    }
    for i in 2..first.len() {
        first[i] += first[i - 1];
    }
    let mut ordered = vec![Call::default(); calls.len()];
    for (number, call) in &calls {
        let at = &mut first[*number as usize + 1];
        ordered[*at] = *call;
        *at += 1;
    }
    drop(calls);

    let mut tree = Tree::default();
    let mut kinds: Vec<Kind> = Vec::new();
    // The calls in order of their runs, each once.
    let mut kept: Vec<Call> = Vec::with_capacity(ordered.len());
    let (mut spans, mut lost, mut rootless, mut checksum) = (0, 0, 0, 0u64);
    for number in 0..numbers.len() {
        let begin = kept.len();
        let mut root = None;
        tree.places.clear();
        for call in &ordered[first[number]..first[number + 1]] {
            let place = kept.len() - begin;
            if tree.places.try_insert(call.id, place as u32).is_ok() {
                if call.parent.is_none() {
                    root = Some(place);
                }
                kept.push(*call);
            }
        }
        let run = &kept[begin..];
        spans += run.len();
        let Some(root) = root else {
            rootless += 1;
            continue;
        };
        lost += tree.link(run, root);
        tree.times_alone(run);
        tree.waited.clear();
        tree.waited.resize(run.len(), 0);
        tree.follow(run, root);
        for (place, span) in run.iter().enumerate() {
            let at = match kinds.iter().position(|kind| kind.name == span.name) {
                Some(at) => at,
                None => {
                    kinds.push(Kind {
                        name: span.name,
                        errors: 0,
                        tokens: 0,
                        alone: 0,
                        waited: 0,
                        lengths: Vec::new(),
                        half: 0,
                    });
                    kinds.len() - 1
                }
            };
            let kind = &mut kinds[at];
            let (alone, waited) = (tree.alone[place], tree.waited[place]);
            kind.errors += usize::from(!span.ok);
            kind.tokens += span.tokens;
            kind.alone += alone;
            kind.waited += waited;
            kind.lengths.push(span.end - span.start);
            checksum = (checksum * 31 + (alone * 7 + waited) as u64) % 1000000007;
        }
    }
    let twice = ordered.len() - spans;
    let mut report = Vec::new();
    kinds.sort_by_key(|kind| Reverse(kind.waited));
    for kind in &mut kinds {
        let calls = kind.lengths.len();
        let late = *kind.lengths.select_nth_unstable(calls * 95 / 100).1;
        kind.half = *kind.lengths.select_nth_unstable(calls / 2).1;
        report.push(format!(
            "{}: {calls} calls, {} failed, {} tokens, {} ms alone, {} ms waited for, half under {} ms, 95% under {late} ms",
            kind.name, kind.errors, kind.tokens, kind.alone, kind.waited, kind.half
        ));
    }
    let mut slow = Vec::new();
    for span in &kept {
        let length = span.end - span.start;
        let kind = kinds.iter().find(|kind| kind.name == span.name);
        if kind.is_some_and(|kind| length > 4 * kind.half) {
            slow.push((-length, span.name, span.id));
        }
    }
    slow.sort_unstable();
    for (length, name, id) in slow.iter().take(10) {
        report.push(format!("slow: {name} {id} took {} ms", -length));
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
