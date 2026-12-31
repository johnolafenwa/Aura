// Runs an agent's plans: named steps with dependencies, retries and 4 workers.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Step {
    name: String,
    #[allow(dead_code)]
    tool: String,
    duration: i64,
    needs: Vec<String>,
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

fn make_plan(rng: &mut Rng, steps: usize) -> Vec<Step> {
    let tools = [
        "search",
        "read_file",
        "run_tests",
        "edit",
        "fetch",
        "summarise",
    ];
    let mut plan: Vec<Step> = Vec::new();
    for i in 0..steps {
        let tool = tools[rng.next() as usize % tools.len()].to_string();
        let duration = 5 + rng.next() % 95;
        let mut needs: Vec<String> = Vec::new();
        if i > 0 {
            for _ in 0..rng.next() % 4 {
                let name = &plan[rng.next() as usize % i].name;
                if !needs.contains(name) {
                    needs.push(name.clone());
                }
            }
        }
        plan.push(Step {
            name: format!("{tool}_{i}"),
            tool,
            duration,
            needs,
        });
    }
    plan
}

fn skip_dependents(start: usize, children: &[Vec<usize>], status: &mut [Status]) -> i64 {
    let mut skipped = 0;
    let mut stack = vec![start];
    while let Some(step) = stack.pop() {
        for &child in &children[step] {
            if status[child] == Status::Waiting {
                status[child] = Status::Skipped;
                skipped += 1;
                stack.push(child);
            }
        }
    }
    skipped
}

fn execute(plan: &[Step], rng: &mut Rng, report: &mut Report) {
    let count = plan.len();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for (i, step) in plan.iter().enumerate() {
        numbers.insert(step.name.clone(), i);
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut missing = vec![0; count];
    for (i, step) in plan.iter().enumerate() {
        for need in &step.needs {
            children[numbers[need]].push(i);
            missing[i] += 1;
        }
    }

    let mut longest = vec![0i64; count];
    for i in (0..count).rev() {
        let rest = children[i]
            .iter()
            .map(|&child| longest[child])
            .max()
            .unwrap_or(0);
        longest[i] = plan[i].duration + rest;
    }

    let mut status = vec![Status::Waiting; count];
    let mut attempts = vec![0; count];
    let mut ready = BinaryHeap::new();
    let mut running = BinaryHeap::new();
    for i in 0..count {
        if missing[i] == 0 {
            ready.push(Reverse((-longest[i], i)));
        }
    }
    let mut clock = 0;
    let mut free = 4;
    while !ready.is_empty() || !running.is_empty() {
        while free > 0 {
            let Some(Reverse((_, step))) = ready.pop() else {
                break;
            };
            running.push(Reverse((clock + plan[step].duration, step)));
            free -= 1;
        }
        let Reverse((finish, step)) = running.pop().unwrap();
        clock = finish;
        if rng.next() % 8 == 0 {
            attempts[step] += 1;
            if attempts[step] <= 2 {
                report.retries += 1;
                let wait = 10 * attempts[step];
                running.push(Reverse((clock + wait + plan[step].duration, step)));
                continue;
            }
            status[step] = Status::Failed;
            report.failed += 1;
            report.skipped += skip_dependents(step, &children, &mut status);
        } else {
            status[step] = Status::Finished;
            report.finished += 1;
            for &child in &children[step] {
                missing[child] -= 1;
                if missing[child] == 0 && status[child] == Status::Waiting {
                    ready.push(Reverse((-longest[child], child)));
                }
            }
        }
        free += 1;
    }
    report.elapsed += clock;
}

fn main() {
    let plans: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 17 };
    let mut report = Report::default();
    for _ in 0..plans {
        let plan = make_plan(&mut rng, 40);
        execute(&plan, &mut rng, &mut report);
    }
    println!(
        "plan_graph_executor plans={plans} finished={} failed={} skipped={} retries={} elapsed={}",
        report.finished, report.failed, report.skipped, report.retries, report.elapsed
    );
}
