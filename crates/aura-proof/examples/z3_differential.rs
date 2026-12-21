//! Differential fuzzing of the engine against Z3: random queries in the
//! fragment the engine reads; any query the engine proves (unsat) that
//! Z3 finds satisfiable is printed.
//!
//! cargo run --release -p aura-proof --example z3_differential -- <count> <seed>

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use aura_proof::{Answer, Budget, Engine};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const CONSTS: &[&str] = &[
    "0",
    "1",
    "2",
    "3",
    "5",
    "7",
    "10",
    "(- 1)",
    "(- 2)",
    "(- 3)",
    "(- 7)",
    "4611686018427387904",
    "9223372036854775807",
    "(- 9223372036854775808)",
    "18446744073709551616",
    "1267650600228229401496703205376",
    "(- 85070591730234615865843651857942052864)",
];
const DIVS: &[&str] = &[
    "1",
    "2",
    "3",
    "7",
    "(- 1)",
    "(- 2)",
    "(- 3)",
    "9223372036854775807",
];

struct Gen {
    rng: Rng,
}

impl Gen {
    fn int(&mut self, depth: u32) -> String {
        let leaf = depth == 0 || self.rng.below(3) == 0;
        if leaf {
            return match self.rng.below(6) {
                0..=2 => format!("x{}", self.rng.below(4)),
                3 => format!("y{}", self.rng.below(2)),
                _ => CONSTS[self.rng.below(CONSTS.len() as u64) as usize].to_string(),
            };
        }
        let d = depth - 1;
        match self.rng.below(14) {
            0 => format!("(+ {} {})", self.int(d), self.int(d)),
            1 => format!("(+ {} {} {})", self.int(d), self.int(d), self.int(d)),
            2 => format!("(- {} {})", self.int(d), self.int(d)),
            3 => format!("(- {})", self.int(d)),
            4 => format!(
                "(* {} {})",
                CONSTS[self.rng.below(CONSTS.len() as u64) as usize],
                self.int(d)
            ),
            5 => format!(
                "(div {} {})",
                self.int(d),
                DIVS[self.rng.below(DIVS.len() as u64) as usize]
            ),
            6 => format!(
                "(mod {} {})",
                self.int(d),
                DIVS[self.rng.below(DIVS.len() as u64) as usize]
            ),
            7 => format!("(abs {})", self.int(d)),
            8 => format!("(ite {} {} {})", self.boolean(d), self.int(d), self.int(d)),
            9 => format!("(f {})", self.int(d)),
            10 => format!("(g {} {})", self.int(d), self.int(d)),
            11 => format!("(select {} {})", self.array(d), self.int(d)),
            12 => format!("(* {} {})", self.int(d), self.int(d)),
            _ => format!("(div {} {})", self.int(d), self.int(d)),
        }
    }

    fn array(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.below(2) == 0 {
            return format!("a{}", self.rng.below(2));
        }
        let d = depth - 1;
        match self.rng.below(3) {
            0 | 1 => format!("(store {} {} {})", self.array(d), self.int(d), self.int(d)),
            _ => format!("((as const (Array Int Int)) {})", self.int(d)),
        }
    }

    fn boolean(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.below(4) == 0 {
            return match self.rng.below(3) {
                0 => format!("b{}", self.rng.below(2)),
                1 => format!("(p {})", self.int(0)),
                _ => format!("(<= {} {})", self.int(0), self.int(0)),
            };
        }
        let d = depth - 1;
        match self.rng.below(17) {
            0 => format!("(< {} {})", self.int(d), self.int(d)),
            1 => format!("(<= {} {} {})", self.int(d), self.int(d), self.int(d)),
            2 => format!("(> {} {})", self.int(d), self.int(d)),
            3 => format!("(>= {} {})", self.int(d), self.int(d)),
            4 => format!("(= {} {})", self.int(d), self.int(d)),
            5 => format!("(= {} {} {})", self.int(d), self.int(d), self.int(d)),
            6 => format!("(distinct {} {} {})", self.int(d), self.int(d), self.int(d)),
            7 => format!("(not {})", self.boolean(d)),
            8 => format!("(and {} {})", self.boolean(d), self.boolean(d)),
            9 => format!("(or {} {})", self.boolean(d), self.boolean(d)),
            10 => format!("(=> {} {})", self.boolean(d), self.boolean(d)),
            11 => format!("(xor {} {})", self.boolean(d), self.boolean(d)),
            12 => format!("(= {} {})", self.boolean(d), self.boolean(d)),
            13 => format!(
                "(ite {} {} {})",
                self.boolean(d),
                self.boolean(d),
                self.boolean(d)
            ),
            14 => format!("(= {} {})", self.array(d), self.array(d)),
            15 => format!(
                "(=> {} {} {})",
                self.boolean(d),
                self.boolean(d),
                self.boolean(d)
            ),
            _ => format!("(p {})", self.int(d)),
        }
    }
}

const DECLS: &str =
    "(declare-const x0 Int)(declare-const x1 Int)(declare-const x2 Int)(declare-const x3 Int)\
(declare-const y0 Int)(declare-const y1 Int)(declare-const b0 Bool)(declare-const b1 Bool)\
(declare-fun f (Int) Int)(declare-fun g (Int Int) Int)(declare-fun p (Int) Bool)\
(declare-const a0 (Array Int Int))(declare-const a1 (Array Int Int))";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let count: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10000);
    let seed: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut gen = Gen {
        rng: Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1),
    };
    let mut z3 = Command::new("z3")
        .args(["-in", "-smt2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("z3 on PATH");
    let mut zin = z3.stdin.take().unwrap();
    let mut zout = BufReader::new(z3.stdout.take().unwrap());
    writeln!(zin, "(set-option :timeout 2000)\n{DECLS}").unwrap();
    let (mut proved, mut bad, mut unknownz) = (0, 0, 0);
    for i in 0..count {
        let n = 1 + gen.rng.below(4);
        let depth = 1 + gen.rng.below(4) as u32;
        let asserts: Vec<String> = (0..n).map(|_| gen.boolean(depth)).collect();
        let query: String = asserts.iter().map(|a| format!("(assert {a})\n")).collect();
        let mut engine = Engine::new();
        engine.declare(DECLS);
        let q = query.clone();
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine.prove(0, &q, Budget::default())
        }));
        let Ok(answer) = answer else {
            println!("=== PANIC #{i}\n{DECLS}\n{query}");
            continue;
        };
        if answer != Answer::Proved {
            continue;
        }
        proved += 1;
        writeln!(zin, "(push 1)\n{query}(check-sat)\n(pop 1)").unwrap();
        zin.flush().unwrap();
        let mut line = String::new();
        zout.read_line(&mut line).unwrap();
        match line.trim() {
            "unsat" => {}
            "sat" => {
                bad += 1;
                println!("=== MISMATCH #{i} (engine proved, z3 sat)\n{DECLS}\n{query}");
            }
            other => {
                unknownz += 1;
                if other != "unknown" && other != "timeout" {
                    eprintln!("z3 said {other}");
                }
            }
        }
    }
    drop(zin);
    let _ = z3.wait();
    eprintln!("queries {count} engine-proved {proved} mismatches {bad} z3-unknown {unknownz}");
}
