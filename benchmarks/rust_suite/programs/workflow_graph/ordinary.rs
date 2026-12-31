//! Runs agent workflows: steps that wait for each other, fail and are tried again, on a budget.
//!
//! Time is simulated. Four workers take the ready step with the longest path of work
//! behind it. A step that keeps failing blocks everything that needs it, and steps
//! that no longer fit in the budget are skipped. Each workflow runs several times with
//! different luck.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};

const WORKERS: usize = 4;
const MOST_TRIES: u32 = 3;
const ACTIONS: [&str; 8] = [
    "search", "read", "plan", "write", "test", "review", "merge", "notify",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

struct Step {
    name: String,
    needs: Vec<String>,
    minutes: i64,
    cost: i64,
    /// How often a try fails, in percent.
    flaky: u64,
}

struct Workflow {
    budget: i64,
    steps: Vec<Step>,
}

fn step_name(number: usize) -> String {
    format!("{}-{}", ACTIONS[number % 8], number)
}

/// A few workflows wait on themselves in a circle by mistake.
fn make_workflow(rng: &mut Rng) -> Workflow {
    let count = 50 + rng.next() % 200;
    let mut steps = Vec::with_capacity(count);
    let mut total = 0;
    for number in 0..count {
        let mut needs = Vec::new();
        if number > 4 {
            for _ in 0..rng.next() % 4 {
                // Mostly recent steps.
                let name = step_name(number - 1 - rng.next() % number.min(12));
                if !needs.contains(&name) {
                    needs.push(name);
                }
            }
        }
        let cost = 1 + (rng.next() % 50) as i64;
        total += cost;
        steps.push(Step {
            name: step_name(number),
            needs,
            minutes: 1 + (rng.next() % 30) as i64,
            cost,
            flaky: [0, 0, 5, 20][rng.next() % 4],
        });
    }
    if rng.next().is_multiple_of(16) {
        steps[1].needs.push(step_name(count - 1));
        steps[count - 1].needs.push(step_name(1));
    }
    // The file lists the steps in no useful order.
    for i in (1..count).rev() {
        steps.swap(i, rng.next() % (i + 1));
    }
    Workflow {
        budget: total * (80 + (rng.next() % 60) as i64) / 100,
        steps,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Status {
    Waiting,
    Done,
    Failed,
    Blocked,
    Skipped,
}

struct Run {
    /// Decides which tries fail.
    seed: u64,
    needs: Vec<Vec<usize>>,
    /// The steps that need each step.
    followers: Vec<Vec<usize>>,
    /// Minutes from the start of each step to the end of the workflow.
    work: Vec<i64>,
    status: Vec<Status>,
    /// How many needs are still open.
    open: Vec<usize>,
    tries: Vec<u32>,
    /// Whether the step's next event is the end of its pause and not of a try.
    paused: Vec<bool>,
    results: Vec<u64>,
    /// The step with the most work behind it comes first, then the one listed first.
    ready: BinaryHeap<(i64, Reverse<usize>)>,
    minutes: i64,
    spent: i64,
}

impl Run {
    /// Everything that needs this step, directly or not, can't run any more.
    fn block_followers(&mut self, step: usize) {
        let mut stack = vec![step];
        while let Some(at) = stack.pop() {
            for &follower in &self.followers[at] {
                if self.status[follower] == Status::Waiting {
                    self.status[follower] = Status::Blocked;
                    stack.push(follower);
                }
            }
        }
    }

    fn finish(&mut self, step: usize, name: &str) {
        self.status[step] = Status::Done;
        let mut result = name.len() as u64;
        for &need in &self.needs[step] {
            result = (result * 31 + self.results[need]) % 1000003;
        }
        self.results[step] = (result * 31 + u64::from(self.tries[step])) % 1000003;
        for &follower in &self.followers[step] {
            self.open[follower] -= 1;
            if self.open[follower] == 0 && self.status[follower] == Status::Waiting {
                self.ready.push((self.work[follower], Reverse(follower)));
            }
        }
    }
}

/// Links the steps by name and finds the work behind each. Returns None if they form a circle.
fn plan(workflow: &Workflow, seed: u64) -> Option<Run> {
    let count = workflow.steps.len();
    let places: HashMap<&str, usize> = workflow
        .steps
        .iter()
        .enumerate()
        .map(|(i, step)| (step.name.as_str(), i))
        .collect();
    let mut followers = vec![Vec::new(); count];
    let mut needs = Vec::with_capacity(count);
    for (i, step) in workflow.steps.iter().enumerate() {
        let own: Vec<usize> = step.needs.iter().map(|n| places[n.as_str()]).collect();
        for &place in &own {
            followers[place].push(i);
        }
        needs.push(own);
    }
    let mut open: Vec<usize> = needs.iter().map(Vec::len).collect();
    let mut queue: VecDeque<usize> = (0..count).filter(|&i| open[i] == 0).collect();
    let mut order = Vec::with_capacity(count);
    while let Some(step) = queue.pop_front() {
        order.push(step);
        for &follower in &followers[step] {
            open[follower] -= 1;
            if open[follower] == 0 {
                queue.push_back(follower);
            }
        }
    }
    if order.len() < count {
        return None;
    }
    let mut work = vec![0; count];
    for &step in order.iter().rev() {
        let longest = followers[step].iter().map(|&f| work[f]).max().unwrap_or(0);
        work[step] = longest + workflow.steps[step].minutes;
    }
    let ready = (0..count)
        .filter(|&i| needs[i].is_empty())
        .map(|i| (work[i], Reverse(i)))
        .collect();
    Some(Run {
        seed,
        open: needs.iter().map(Vec::len).collect(),
        needs,
        followers,
        work,
        status: vec![Status::Waiting; count],
        tries: vec![0; count],
        paused: vec![false; count],
        results: vec![0; count],
        ready,
        minutes: 0,
        spent: 0,
    })
}

fn fails(seed: u64, step: usize, tries: u32, flaky: u64) -> bool {
    let mut value = seed + step as u64 * 7919;
    for _ in 0..=tries {
        value = value * 48271 % 2147483647;
    }
    value % 100 < flaky
}

fn execute(workflow: &Workflow, run: &mut Run) {
    let mut events = BinaryHeap::new();
    let mut free = WORKERS;
    loop {
        while free > 0 {
            let Some((_, Reverse(step))) = run.ready.pop() else {
                break;
            };
            let task = &workflow.steps[step];
            if run.spent + task.cost > workflow.budget {
                run.status[step] = Status::Skipped;
                run.block_followers(step);
                continue;
            }
            run.spent += task.cost;
            run.tries[step] += 1;
            free -= 1;
            events.push(Reverse((run.minutes + task.minutes, step)));
        }
        let Some(Reverse((time, step))) = events.pop() else {
            return;
        };
        run.minutes = time;
        if run.paused[step] {
            run.paused[step] = false;
            run.ready.push((run.work[step], Reverse(step)));
            continue;
        }
        free += 1;
        let tries = run.tries[step];
        if !fails(run.seed, step, tries, workflow.steps[step].flaky) {
            run.finish(step, &workflow.steps[step].name);
        } else if tries < MOST_TRIES {
            // Wait longer after each failure.
            run.paused[step] = true;
            events.push(Reverse((time + i64::from(5 * tries * tries), step)));
        } else {
            run.status[step] = Status::Failed;
            run.block_followers(step);
        }
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (count, runs) = (args[0], args[1]);
    let mut rng = Rng(383);
    let workflows: Vec<Workflow> = (0..count).map(|_| make_workflow(&mut rng)).collect();
    let (mut circles, mut done, mut failed, mut blocked, mut skipped) = (0, 0, 0, 0, 0);
    let (mut tries, mut minutes, mut spent, mut checksum) = (0, 0, 0, 0u64);
    for workflow in &workflows {
        for _ in 0..runs {
            let Some(mut run) = plan(workflow, rng.next() as u64) else {
                circles += 1;
                continue;
            };
            execute(workflow, &mut run);
            minutes += run.minutes;
            spent += run.spent;
            tries += run.tries.iter().sum::<u32>();
            for (status, result) in run.status.iter().zip(&run.results) {
                match status {
                    Status::Done => done += 1,
                    Status::Failed => failed += 1,
                    Status::Blocked => blocked += 1,
                    _ => skipped += 1,
                }
                checksum = (checksum * 31 + result) % 1000000007;
            }
            checksum = (checksum * 31 + run.minutes as u64) % 1000000007;
        }
    }
    println!(
        "workflow_graph workflows={count} runs={runs} circles={circles} done={done} failed={failed} blocked={blocked} skipped={skipped} tries={tries} minutes={minutes} spent={spent} checksum={checksum}"
    );
}
