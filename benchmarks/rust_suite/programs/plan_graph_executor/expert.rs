// Runs an agent's plans: named steps with dependencies, retries and 4 workers.
// A step's need is the number of the step it names, all lists are reused from
// plan to plan, and queue entries are packed into one integer.
use std::fmt::Write;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Waiting,
    Finished,
    Failed,
    Skipped,
}

#[derive(Default)]
struct Report {
    finished: i64,
    failed: i64,
    skipped: i64,
    retries: i64,
    elapsed: i64,
}

#[derive(Clone, Copy)]
struct Step {
    duration: u32,
    /// The end of its name in the shared text, and of its needs in the shared list.
    name_end: u32,
    needs_end: u32,
}

#[derive(Default)]
struct Plan {
    names: String,
    steps: Vec<Step>,
    needs: Vec<u32>,
}

impl Plan {
    fn fill(&mut self, rng: &mut Rng, steps: usize) {
        let tools = [
            "search",
            "read_file",
            "run_tests",
            "edit",
            "fetch",
            "summarise",
        ];
        self.names.clear();
        self.steps.clear();
        self.needs.clear();
        for i in 0..steps {
            let tool = tools[rng.next() as usize % tools.len()];
            let duration = (5 + rng.next() % 95) as u32;
            let first = self.needs.len();
            if i > 0 {
                for _ in 0..rng.next() % 4 {
                    let need = (rng.next() as usize % i) as u32;
                    // Names are unique, so equal numbers mean equal names.
                    if !self.needs[first..].contains(&need) {
                        self.needs.push(need);
                    }
                }
            }
            write!(self.names, "{tool}_{i}").unwrap();
            self.steps.push(Step {
                duration,
                name_end: self.names.len() as u32,
                needs_end: self.needs.len() as u32,
            });
        }
    }
}

/// A binary heap, smallest first.
#[derive(Default)]
struct Queue(std::collections::BinaryHeap<std::cmp::Reverse<u64>>);

impl Queue {
    fn push(&mut self, order: u32, step: usize) {
        self.0
            .push(std::cmp::Reverse((order as u64) << 32 | step as u64));
    }

    fn pop(&mut self) -> Option<(u32, usize)> {
        self.0
            .pop()
            .map(|entry| ((entry.0 >> 32) as u32, entry.0 as u32 as usize))
    }
}

#[derive(Default)]
struct Executor {
    /// The children of step `i` are `children[first[i]..first[i + 1]]`.
    first: Vec<u32>,
    children: Vec<u32>,
    missing: Vec<u32>,
    longest: Vec<u32>,
    status: Vec<Status>,
    attempts: Vec<u32>,
    ready: Queue,
    running: Queue,
    stack: Vec<u32>,
}

fn reset<T: Clone>(list: &mut Vec<T>, count: usize, value: T) {
    list.clear();
    list.resize(count, value);
}

impl Executor {
    fn children(&self, step: usize) -> std::ops::Range<usize> {
        self.first[step] as usize..self.first[step + 1] as usize
    }

    fn skip_dependents(&mut self, start: usize) -> i64 {
        let mut skipped = 0;
        self.stack.push(start as u32);
        while let Some(step) = self.stack.pop() {
            for at in self.children(step as usize) {
                let child = self.children[at];
                if self.status[child as usize] == Status::Waiting {
                    self.status[child as usize] = Status::Skipped;
                    skipped += 1;
                    self.stack.push(child);
                }
            }
        }
        skipped
    }

    fn run(&mut self, plan: &Plan, rng: &mut Rng, report: &mut Report) {
        let count = plan.steps.len();
        reset(&mut self.first, count + 2, 0);
        for &need in &plan.needs {
            self.first[need as usize + 2] += 1;
        }
        for i in 2..count + 2 {
            self.first[i] += self.first[i - 1];
        }
        reset(&mut self.children, plan.needs.len(), 0);
        self.missing.clear();
        let mut start = 0;
        for (i, step) in plan.steps.iter().enumerate() {
            for &need in &plan.needs[start as usize..step.needs_end as usize] {
                let at = &mut self.first[need as usize + 1];
                self.children[*at as usize] = i as u32;
                *at += 1;
            }
            self.missing.push(step.needs_end - start);
            start = step.needs_end;
        }

        reset(&mut self.longest, count, 0);
        for i in (0..count).rev() {
            let children = &self.children[self.children(i)];
            let rest = children
                .iter()
                .map(|&child| self.longest[child as usize])
                .max()
                .unwrap_or(0);
            self.longest[i] = plan.steps[i].duration + rest;
        }

        reset(&mut self.status, count, Status::Waiting);
        reset(&mut self.attempts, count, 0);
        for i in 0..count {
            if self.missing[i] == 0 {
                self.ready.push(u32::MAX - self.longest[i], i);
            }
        }
        let mut clock = 0;
        let mut free = 4;
        loop {
            while free > 0 {
                let Some((_, step)) = self.ready.pop() else {
                    break;
                };
                self.running.push(clock + plan.steps[step].duration, step);
                free -= 1;
            }
            let Some((finish, step)) = self.running.pop() else {
                break;
            };
            clock = finish;
            if rng.next() % 8 == 0 {
                self.attempts[step] += 1;
                if self.attempts[step] <= 2 {
                    report.retries += 1;
                    let wait = 10 * self.attempts[step];
                    self.running
                        .push(clock + wait + plan.steps[step].duration, step);
                    continue;
                }
                self.status[step] = Status::Failed;
                report.failed += 1;
                report.skipped += self.skip_dependents(step);
            } else {
                self.status[step] = Status::Finished;
                report.finished += 1;
                for at in self.children(step) {
                    let child = self.children[at] as usize;
                    self.missing[child] -= 1;
                    if self.missing[child] == 0 && self.status[child] == Status::Waiting {
                        self.ready.push(u32::MAX - self.longest[child], child);
                    }
                }
            }
            free += 1;
        }
        report.elapsed += clock as i64;
    }
}

fn main() {
    let plans: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 17 };
    let mut report = Report::default();
    let mut plan = Plan::default();
    let mut executor = Executor::default();
    for _ in 0..plans {
        plan.fill(&mut rng, 40);
        assert_eq!(
            plan.steps.last().map(|step| step.name_end as usize),
            Some(plan.names.len())
        );
        executor.run(&plan, &mut rng, &mut report);
    }
    println!(
        "plan_graph_executor plans={plans} finished={} failed={} skipped={} retries={} elapsed={}",
        report.finished, report.failed, report.skipped, report.retries, report.elapsed
    );
}
