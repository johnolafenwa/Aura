//! Replays dumped verifier queries through the engine and compares with
//! what the external solver said: how many of the solver's proofs the
//! engine finds, how long it takes, and, above all, any check the engine
//! proves that the solver refuted.
//!
//! Make the dumps with the engine off, so every check reaches the solver:
//!
//! ```text
//! AURA_VERIFY_DUMP=/tmp/dump aura verify --engine off --no-cache file.au
//! cargo run --release -p aura-proof --example replay -- /tmp/dump [--show N]
//! ```
//!
//! Each file holds `; status: proved|failed|unknown`, the declarations and
//! facts, a `; query` line, and the query. `--show N` lists up to `N`
//! checks the solver proved and the engine did not, with the reason.

use std::time::Instant;

use aura_proof::{Answer, Budget, Engine};

fn top_level(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    let mut in_str = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'"' {
                in_str = false;
            }
        } else if b == b';' && depth == 0 {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'(' {
            if depth == 0 {
                start = Some(i);
            }
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                out.push(&text[start.unwrap()..=i]);
            }
        }
        i += 1;
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = &args[1];
    let show: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    let (mut total, mut z3_proved, mut both, mut engine_only, mut wrong) = (0, 0, 0, 0, 0);
    let mut shown = 0;
    let mut hist = [0usize; 4];
    let mut slowest = (0u128, String::new());
    let started = Instant::now();
    for path in entries {
        let text = std::fs::read_to_string(&path).unwrap();
        let status = text
            .lines()
            .next()
            .unwrap_or("")
            .trim_start_matches("; status: ")
            .to_string();
        let Some((prefix, query)) = text.split_once("; query\n") else {
            continue;
        };
        let mut engine = Engine::new();
        let mut facts = 0;
        for command in top_level(prefix) {
            if let Some(body) = command.strip_prefix("(assert ") {
                engine.assume(Some(&body[..body.len() - 1]));
                facts += 1;
            } else {
                engine.declare(command);
            }
        }
        let t = Instant::now();
        let answer = engine.prove(facts, query, Budget::default());
        let micros = t.elapsed().as_micros();
        let bucket = match micros {
            0..=999 => 0,
            1000..=9999 => 1,
            10000..=99999 => 2,
            _ => 3,
        };
        hist[bucket] += 1;
        if micros > 100_000 {
            println!("SLOW {micros} {} {:?}", path.display(), answer);
        }
        if micros > slowest.0 {
            slowest = (micros, path.display().to_string());
        }
        total += 1;
        if status == "proved" {
            z3_proved += 1;
        }
        match (answer, status.as_str()) {
            (Answer::Proved, "proved") => both += 1,
            (Answer::Proved, "failed") => {
                wrong += 1;
                println!("DISAGREE {}", path.display());
            }
            (Answer::Proved, _) => engine_only += 1,
            (Answer::Unknown, "proved") if shown < show => {
                shown += 1;
                println!("MISSED {} {}", path.display(), engine.last_reason());
            }
            _ => {}
        }
    }
    println!(
        "time <1ms {} <10ms {} <100ms {} >=100ms {}",
        hist[0], hist[1], hist[2], hist[3]
    );
    println!(
        "queries {total}; z3 proved {z3_proved}; engine proved {} ({:.1}% of all, {:.1}% of z3-proved); engine proved z3-unknown {engine_only}; DISAGREEMENTS {wrong}; {:.1}s; slowest {}us {}",
        both + engine_only,
        100.0 * (both + engine_only) as f64 / total.max(1) as f64,
        100.0 * both as f64 / z3_proved.max(1) as f64,
        started.elapsed().as_secs_f64(),
        slowest.0,
        slowest.1
    );
}
