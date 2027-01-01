//! The benchmark: a project with many runs, and everything that one does with it.

use crate::error::{Fault, Result};
use crate::number::{units_text, UNIT};
use crate::points::{Points, NAN};
use crate::random::Random;
use crate::session::{point_count, Session};
use crate::simd::fast;
use crate::tracker::Run;
use crate::value::Literal;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

const START: u64 = 1_700_000_000;
const TEAMS: [&str; 4] = ["red", "blue", "green", "gold"];
/// How many steps are logged at a time.
const BATCH: u64 = 50;

/// A session that hashes what its statements print.
struct Recorder {
    session: Session,
    checksum: u64,
}

impl Recorder {
    fn run(&mut self, script: &str) -> String {
        let out = self.session.run(script.as_bytes());
        for byte in out.bytes() {
            self.checksum = (self.checksum ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
        out
    }

    /// Runs a statement that starts a run, and gives its number.
    fn start(&mut self, script: &str) -> Result<u64> {
        let out = self.run(script);
        let number = out.trim_start_matches("run=").split_whitespace().next();
        number
            .and_then(|number| number.parse().ok())
            .ok_or(Fault::State)
    }
}

fn param(run: &Run, name: &str) -> Result<i64> {
    match run.params.get(name) {
        Some(Literal::Number(units)) => Ok(*units),
        _ => Err(Fault::Type),
    }
}

/// Runs the benchmark and gives its result line.
pub fn run(runs: u64, directory: &Path) -> Result<String> {
    match fs::remove_dir_all(directory.join("store")) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let mut recorder = Recorder {
        session: Session::open(directory)?,
        checksum: 14_695_981_039_346_656_037,
    };
    let mut random = Random::new(2718);
    train(&mut recorder, &mut random, runs)?;
    for i in (0..runs).step_by(4) {
        let model = format!("model {}\n", i % 24).repeat(2000 + i as usize % 24);
        fs::write(directory.join("model.txt"), model)?;
        let run = recorder.session.store()?.tracker.sweeps[0].trials[i as usize].run;
        let run = run.ok_or(Fault::State)?;
        recorder.run(&format!(
            "artefact {run} \"model\" from \"model.txt\"; artefact {run} \"notes\" text \"seen {i}\";"
        ));
    }
    recorder.run("checkpoint; reopen;");
    let middle = (7 * runs / 10).max(1);
    ask(&mut recorder, middle);
    halve(&mut recorder, &mut random)?;
    recorder.run(&format!(
        "export vision to \"vision.json\" where id <= {}; import \"vision.json\" into language; \
         export language to \"language.csv\"; import \"language.csv\" into language; \
         delete {middle}; delete 1; tear 5; reopen; compact; gc; checkpoint; status;",
        runs / 10 + 5
    ));
    let store = recorder.session.store()?;
    let (run_count, points, stored) =
        (store.tracker.runs.len(), point_count(store), store.stored());
    recorder.run(
        "report vision to \"report.html\" title \"Vision\" by metric.loss.min; \
         runs language group state select state, count() as runs, mean(metric.accuracy.mean) as accuracy, \
         sum(metric.epoch.count) as epochs order state;",
    );

    let mut files = crc32fast::Hasher::new();
    for name in [
        "loss.svg",
        "accuracy.svg",
        "vision.json",
        "language.csv",
        "report.html",
    ] {
        files.update(&fs::read(directory.join(name))?);
    }
    for path in recorder.session.store()?.segment_paths() {
        files.update(&fs::read(path)?);
    }
    Ok(format!(
        "experiment_tracker runs={run_count} points={points} stored={stored} files={} checksum={}",
        files.finalize(),
        recorder.checksum
    ))
}

/// Runs the trials of a sweep and logs their points.
fn train(recorder: &mut Recorder, random: &mut Random, runs: u64) -> Result<()> {
    recorder.run(&format!(
        "project vision; project language; \
         sweep tune on vision random {runs} seed 4242 over lr from 1e-5 to 1e-1 log, \
         layers from 2 to 12 whole, dropout from 0 to 0.5, optimizer in (\"adam\", \"sgd\", \"lion\"), \
         warmup in (true, false);"
    ));
    for i in 0..runs {
        let r = random.draw();
        let time = START + 100 * i;
        let run = recorder.start(&format!("trial tune at {time};"))?;
        let (team, host) = (TEAMS[r as usize % 4], r / 4 % 16);
        recorder.run(&format!(
            "set {run} tag team = \"{team}\", host = \"node {host}\";"
        ));
        if i % 10 == 9 {
            let child = recorder.start(&format!("start vision \"eval {i}\" in {run};"))?;
            let split = if r.is_multiple_of(3) { "test" } else { "dev" };
            let accuracy = r / 64 % 900 + 100;
            recorder.run(&format!(
                "set {child} param split = \"{split}\"; log {child} step 0 accuracy = 0.{accuracy}; \
                 finish {child};"
            ));
        }
        let failed = log_points(recorder, random, run, 400 + r / 64 % 1200)?;
        let state = if failed { "failed " } else { "" };
        recorder.run(&format!("finish {run} {state}at {};", time + 60));
        if i == runs / 2 {
            recorder.run("checkpoint;");
        }
    }
    Ok(())
}

/// Logs the points of a training run, and says whether its loss had a `nan`.
fn log_points(recorder: &mut Recorder, random: &mut Random, id: u64, steps: u64) -> Result<bool> {
    let store = recorder.session.store()?;
    let run = store.tracker.run(id)?;
    let rate = param(run, "lr")?;
    let layers = param(run, "layers")? / UNIT;
    let speed = 1 + rate / 1_000_000 + 2 * layers;
    let floor = 800 + 40 * (12 - layers) + param(run, "dropout")? / 1_000_000;
    let nan_from = if rate > 30_000_000 {
        steps.saturating_sub(19)
    } else {
        steps
    };
    let logged = Logged {
        speed,
        floor,
        nan_from,
    };
    let [mut accuracy, mut epoch, mut grad_norm, mut learning_rate, mut loss] =
        std::array::from_fn(|_| Points::with_capacity(BATCH as usize));
    let mut noise = Vec::with_capacity(BATCH as usize);
    for start in (0..steps).step_by(BATCH as usize) {
        let end = steps.min(start + BATCH);
        noise.clear();
        noise.extend((start..end).map(|_| random.draw() as u32));
        for points in [&mut accuracy, &mut grad_norm, &mut loss] {
            points.clear();
            points.steps.extend(start..end);
            points.values.resize(noise.len(), 0);
        }
        let columns = [
            &mut loss.values,
            &mut accuracy.values,
            &mut grad_norm.values,
        ];
        fill(&logged, start, &noise, columns.map(Vec::as_mut_slice));
        epoch.clear();
        learning_rate.clear();
        for step in (start..end).filter(|step| step % 5 == 0) {
            let k = step as i64;
            epoch.push(step, k / 100 * UNIT);
            let now = if step < 100 {
                rate * (k + 1) / 100
            } else if step < steps / 2 {
                rate
            } else {
                rate / 2
            };
            learning_rate.push(step, now);
        }
        let metrics = [
            ("accuracy", &accuracy),
            ("epoch", &epoch),
            ("grad_norm", &grad_norm),
            ("learning_rate", &learning_rate),
            ("loss", &loss),
        ];
        // The last batch may have no step that is logged for all metrics.
        if epoch.is_empty() {
            store.log_points(id, &[metrics[0], metrics[2], metrics[4]])?;
        } else {
            store.log_points(id, &metrics)?;
        }
    }
    Ok(nan_from < steps)
}

/// What the points of a run depend on.
struct Logged {
    speed: i64,
    floor: i64,
    /// The first step without a loss.
    nan_from: u64,
}

fast! {
    /// Makes the losses, accuracies and gradient norms of the steps from `start` on.
    fn fill(run: &Logged, start: u64, noise: &[u32], columns: [&mut [i64]; 3]) {
        let [loss, accuracy, grad_norm] = columns;
        let (floor, speed) = (run.floor as i32, run.speed as i32);
        let columns = loss.iter_mut().zip(accuracy).zip(grad_norm);
        for (i, (s, ((loss, accuracy), grad_norm))) in noise.iter().zip(columns).enumerate() {
            // All of these are small, so a real holds them and their quotient is right.
            let base = (4_000_000.0 / f64::from(200 + (start as i32 + i as i32) * speed)) as i32;
            *loss = i64::from(floor + base + (s % 201) as i32) * 100_000;
            let lost = (floor + base) * 9000 / 26000;
            *accuracy = i64::from(9900 - lost - (s / 201 % 91) as i32) * 100_000;
            *grad_norm = i64::from((s / 1000 % 100_000) as i32 + base) * 1000;
        }
        let end = start + noise.len() as u64;
        let first = run.nan_from.clamp(start, end) - start;
        loss[first as usize..].fill(NAN);
    }
}

/// Queries, comparisons and charts.
fn ask(recorder: &mut Recorder, middle: u64) {
    recorder.run(
        "runs vision where metric.loss.min < 0.2 and tag.team != \"gold\" select id, name, param.lr, metric.loss.min, metric.loss.std, metric.loss.tail(50) order metric.loss.tail(50), id limit 20;
         runs vision where depth == 0 group param.optimizer, param.warmup select param.optimizer, param.warmup, count() as runs, mean(metric.accuracy.max) as top, median(metric.loss.median) as middle, std(metric.loss.last) as spread order top desc;
         runs vision where name ~ \"tune-*7\" and not (state == \"failed\" or param.dropout > 0.4) select id, name, metric.grad_norm.p95 as heavy, metric.loss.slope * 1000 as slope, metric.accuracy.area / metric.accuracy.last_step as level order heavy desc limit 15;
         runs vision group tag.host select tag.host as host, count(metric.loss) as runs, min(metric.loss.min) as best, max(metric.accuracy.at(300)) as early order best, host;
         runs vision where parent is not missing group param.split select param.split, count() as runs, mean(metric.accuracy) as score order param.split;
         count vision where state == \"failed\" and log10(param.lr) > -1.6;
         importance vision of metric.loss.min;
         importance vision of metric.accuracy.tail(20) where depth == 0 and state == \"finished\";",
    );
    recorder.run(&format!(
        "compare 1, 2, 3, {middle};
         series 1 loss smooth ema 0.95 points 60;
         series 2 grad_norm smooth median 9 points 40;
         series {middle} accuracy smooth mean 25 points 50;
         chart vision metric loss to \"loss.svg\" where tag.host == \"node 5\" smooth ema 0.9 points 150 log;
         chart vision metric accuracy to \"accuracy.svg\" band param.optimizer smooth mean 20 size 900 500 title \"Accuracy by optimizer\";"
    ));
}

/// Runs a sweep that keeps the best third of its trials twice.
fn halve(recorder: &mut Recorder, random: &mut Random) -> Result<()> {
    recorder.run(
        "sweep halve on language halving 27 seed 99 rounds 3 keep 3 by metric.score.max highest \
         over width in (64, 128, 256), scale from 0.1 to 2;",
    );
    for rung in 0..3 {
        let trials = &recorder.session.store()?.tracker.sweeps[1].trials;
        let count = trials.iter().filter(|trial| trial.rung == rung).count();
        for _ in 0..count {
            let id = recorder.start("trial halve;")?;
            let run = recorder.session.store()?.tracker.run(id)?;
            let (width, budget) = (param(run, "width")? / UNIT, param(run, "budget")? / UNIT);
            for k in 0..9 * budget {
                let noise = random.draw() as i64 % 50_000;
                let score = (width * 1000 + noise) * (k + 1) / (k + 3) * 1000;
                recorder.run(&format!("log {id} step {k} score = {};", units_text(score)));
            }
            recorder.run(&format!("finish {id};"));
        }
        recorder.run("advance halve;");
    }
    recorder.run("trials halve;");
    Ok(())
}
