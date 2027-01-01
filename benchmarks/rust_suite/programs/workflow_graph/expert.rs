//! Runs agent workflows: steps that wait for each other, fail and are tried again, on a budget.
//!
//! Links between steps are two flat lists of small numbers. All working memory is kept
//! from one workflow to the next.
use hashbrown::HashMap;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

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

const WAITING: u8 = 0;
const DONE: u8 = 1;
const FAILED: u8 = 2;
const BLOCKED: u8 = 3;
const SKIPPED: u8 = 4;

#[derive(Clone, Copy, Default)]
struct State {
    work: u32,
    result: u32,
    open: u16,
    status: u8,
    tries: u8,
    paused: bool,
}

/// The step with the most work behind it is the greatest, then the one listed first.
fn rank(work: u32, step: usize) -> u64 {
    u64::from(work) << 32 | u64::from(u32::MAX - step as u32)
}

#[derive(Default)]
struct Run {
    /// The needs of step i are needs[needs_at[i]..needs_at[i + 1]], in listed order.
    needs: Vec<u32>,
    needs_at: Vec<u32>,
    followers: Vec<u32>,
    followers_at: Vec<u32>,
    states: Vec<State>,
    order: Vec<u32>,
    stack: Vec<u32>,
    ready: BinaryHeap<u64>,
    /// Ends of tries and pauses, as time and step in one number.
    events: BinaryHeap<Reverse<u64>>,
    minutes: i64,
    spent: i64,
}

impl Run {
    /// Links the steps and finds the work behind each. Returns false if they form a circle.
    fn plan<'a>(&mut self, workflow: &'a Workflow, places: &mut HashMap<&'a str, u32>) -> bool {
        let count = workflow.steps.len();
        places.clear();
        for (i, step) in workflow.steps.iter().enumerate() {
            places.insert(&step.name, i as u32);
        }
        self.needs.clear();
        self.needs_at.clear();
        self.needs_at.push(0);
        self.followers_at.clear();
        self.followers_at.resize(count + 2, 0);
        self.states.clear();
        self.order.clear();
        for (i, step) in workflow.steps.iter().enumerate() {
            for name in &step.needs {
                let place = places[name.as_str()];
                self.needs.push(place);
                self.followers_at[place as usize + 2] += 1;
            }
            self.needs_at.push(self.needs.len() as u32);
            if step.needs.is_empty() {
                self.order.push(i as u32);
            }
            self.states.push(State {
                open: step.needs.len() as u16,
                ..State::default()
            });
        }
        for i in 2..count + 2 {
            self.followers_at[i] += self.followers_at[i - 1];
        }
        self.followers.clear();
        self.followers.resize(self.needs.len(), 0);
        for i in 0..count {
            for &need in &self.needs[self.needs_at[i] as usize..self.needs_at[i + 1] as usize] {
                let at = &mut self.followers_at[need as usize + 1];
                self.followers[*at as usize] = i as u32;
                *at += 1;
            }
        }
        // The open counts go down to 0 here and are set again below.
        let mut at = 0;
        while at < self.order.len() {
            let step = self.order[at] as usize;
            at += 1;
            for f in self.followers_at[step]..self.followers_at[step + 1] {
                let follower = self.followers[f as usize];
                let open = &mut self.states[follower as usize].open;
                *open -= 1;
                if *open == 0 {
                    self.order.push(follower);
                }
            }
        }
        if self.order.len() < count {
            return false;
        }
        for &step in self.order.iter().rev() {
            let step = step as usize;
            let range = self.followers_at[step] as usize..self.followers_at[step + 1] as usize;
            let mut longest = 0;
            for &follower in &self.followers[range] {
                longest = longest.max(self.states[follower as usize].work);
            }
            let state = &mut self.states[step];
            state.work = longest + workflow.steps[step].minutes as u32;
            state.open = (self.needs_at[step + 1] - self.needs_at[step]) as u16;
        }
        true
    }

    fn restart(&mut self, first: &[State]) {
        self.states.clear();
        self.states.extend_from_slice(first);
        self.ready.clear();
        for (step, state) in first.iter().enumerate() {
            if state.open == 0 {
                self.ready.push(rank(state.work, step));
            }
        }
        self.events.clear();
        self.minutes = 0;
        self.spent = 0;
    }

    /// Everything that needs this step, directly or not, can't run any more.
    fn block_followers(&mut self, step: usize) {
        self.stack.push(step as u32);
        while let Some(at) = self.stack.pop() {
            let at = at as usize;
            let range = self.followers_at[at] as usize..self.followers_at[at + 1] as usize;
            for &follower in &self.followers[range] {
                let state = &mut self.states[follower as usize];
                if state.status == WAITING {
                    state.status = BLOCKED;
                    self.stack.push(follower);
                }
            }
        }
    }

    fn finish(&mut self, step: usize, name: &str) {
        let mut result = name.len() as u32;
        for &need in &self.needs[self.needs_at[step] as usize..self.needs_at[step + 1] as usize] {
            result = (result * 31 + self.states[need as usize].result) % 1000003;
        }
        let state = &mut self.states[step];
        state.status = DONE;
        state.result = (result * 31 + u32::from(state.tries)) % 1000003;
        let range = self.followers_at[step] as usize..self.followers_at[step + 1] as usize;
        for &follower in &self.followers[range] {
            let state = &mut self.states[follower as usize];
            state.open -= 1;
            if state.open == 0 && state.status == WAITING {
                self.ready.push(rank(state.work, follower as usize));
            }
        }
    }

    fn add_event(&mut self, time: i64, step: usize) {
        self.events.push(Reverse((time as u64) << 16 | step as u64));
    }

    fn execute(&mut self, workflow: &Workflow, seed: u64) {
        let mut free = WORKERS;
        loop {
            while free > 0 {
                let Some(first) = self.ready.pop() else {
                    break;
                };
                let step = (u32::MAX - first as u32) as usize;
                let task = &workflow.steps[step];
                if self.spent + task.cost > workflow.budget {
                    self.states[step].status = SKIPPED;
                    self.block_followers(step);
                    continue;
                }
                self.spent += task.cost;
                self.states[step].tries += 1;
                free -= 1;
                self.add_event(self.minutes + task.minutes, step);
            }
            let Some(Reverse(event)) = self.events.pop() else {
                return;
            };
            let step = (event & 0xffff) as usize;
            self.minutes = (event >> 16) as i64;
            let state = &mut self.states[step];
            if state.paused {
                state.paused = false;
                self.ready.push(rank(state.work, step));
                continue;
            }
            free += 1;
            let tries = u32::from(state.tries);
            let flaky = workflow.steps[step].flaky;
            if flaky == 0 || !fails(seed, step, tries, flaky) {
                self.finish(step, &workflow.steps[step].name);
            } else if tries < MOST_TRIES {
                // Wait longer after each failure.
                state.paused = true;
                self.add_event(self.minutes + i64::from(5 * tries * tries), step);
            } else {
                state.status = FAILED;
                self.block_followers(step);
            }
        }
    }
}

fn fails(seed: u64, step: usize, tries: u32, flaky: u64) -> bool {
    let mut value = seed + step as u64 * 7919;
    for _ in 0..=tries {
        value = value * 48271 % 2147483647;
    }
    value % 100 < flaky
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (count, runs) = (args[0], args[1]);
    let mut rng = Rng(383);
    let workflows: Vec<Workflow> = (0..count).map(|_| make_workflow(&mut rng)).collect();
    let mut run = Run::default();
    let mut places = HashMap::new();
    let mut statuses = [0u64; 5];
    let mut circles = 0;
    let (mut tries, mut minutes, mut spent, mut checksum) = (0, 0, 0, 0u64);
    for workflow in &workflows {
        // The links are the same in every run.
        let possible = run.plan(workflow, &mut places);
        let first = run.states.clone();
        for _ in 0..runs {
            let seed = rng.next() as u64;
            if !possible {
                circles += 1;
                continue;
            }
            run.restart(&first);
            run.execute(workflow, seed);
            minutes += run.minutes;
            spent += run.spent;
            for state in &run.states {
                statuses[state.status as usize] += 1;
                tries += u64::from(state.tries);
                checksum = (checksum * 31 + u64::from(state.result)) % 1000000007;
            }
            checksum = (checksum * 31 + run.minutes as u64) % 1000000007;
        }
    }
    let [_, done, failed, blocked, skipped] = statuses;
    let skipped = skipped + statuses[WAITING as usize];
    println!(
        "workflow_graph workflows={count} runs={runs} circles={circles} done={done} failed={failed} blocked={blocked} skipped={skipped} tries={tries} minutes={minutes} spent={spent} checksum={checksum}"
    );
}
