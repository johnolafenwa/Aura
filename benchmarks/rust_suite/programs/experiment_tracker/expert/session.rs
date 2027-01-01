//! Runs the statements of scripts on a store.

use crate::ast::{Contents, Expr, State, Statement};
use crate::changes::{NewPoints, Op};
use crate::chart;
use crate::chunk::CHUNK_POINTS;
use crate::compare::{compare, importance};
use crate::error::{Fault, Result};
use crate::export;
use crate::expr::{bind_filter, Evaluator};
use crate::import::{self, NewRun, MAX_RUN_NAME};
use crate::lexer::Statements;
use crate::number::real_text;
use crate::parser::parse;
use crate::points::Points;
use crate::query::query;
use crate::report::report;
use crate::series::{smooth, thin};
use crate::store::{hex, sha256, Store};
use crate::sweep;
use crate::table::Table;
use crate::tracker::{Run, Version};
use crate::value::{quoted, Literal};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

const OK: &str = "ok\n";

pub struct Session {
    directory: PathBuf,
    /// Nothing after a `reopen` that failed.
    store: Option<Store>,
}

impl Session {
    pub fn open(directory: &Path) -> Result<Session> {
        Ok(Session {
            directory: directory.to_path_buf(),
            store: Some(Store::open(&directory.join("store"))?),
        })
    }

    /// Runs a script and gives what it prints.
    pub fn run(&mut self, script: &[u8]) -> String {
        let mut out = String::new();
        for tokens in Statements::new(script) {
            let result = tokens
                .and_then(|tokens| parse(&tokens))
                .and_then(|s| self.execute(s));
            match result {
                Ok(text) => out += &text,
                Err(fault) => out += &format!("error: {fault}\n"),
            }
        }
        out
    }

    pub fn store(&mut self) -> Result<&mut Store> {
        self.store.as_mut().ok_or(Fault::Closed)
    }

    fn execute(&mut self, statement: Statement) -> Result<String> {
        if let Some(store) = &mut self.store {
            store.flush()?;
        }
        match statement {
            Statement::Reopen => return self.reopen(),
            Statement::Tear(size) => return self.tear(size),
            Statement::Damage(file, position) => return self.damage(&file, position),
            _ => {}
        }
        let directory = self.directory.clone();
        let store = self.store()?;
        match statement {
            Statement::Project(name) => {
                if store.tracker.project(&name).is_ok() {
                    return Err(Fault::Duplicate);
                }
                store.commit(vec![Op::Project(name)])?;
                Ok(OK.to_string())
            }
            Statement::Start {
                project,
                name,
                parent,
                time,
            } => start(store, &project, name, parent, time),
            Statement::SetParams(run, params) => set_params(store, run, params),
            Statement::SetTags(run, tags) => {
                check_running(store, run)?;
                let op = Op::Tags(run, distinct(tags)?);
                store.commit(vec![op])?;
                Ok(OK.to_string())
            }
            Statement::Log { run, step, values } => log(store, run, step, values),
            Statement::Finish { run, state, time } => finish(store, run, state, time),
            Statement::Delete(run) => delete(store, run),
            Statement::Artefact(run, name, contents) => {
                store.tracker.run(run)?;
                if name.is_empty() || name.len() > MAX_RUN_NAME {
                    return Err(Fault::Range);
                }
                let contents = match contents {
                    Contents::File(file) => fs::read(directory.join(file))?,
                    Contents::Text(text) => text.into_bytes(),
                };
                add_artefact(store, run, name, &contents)
            }
            Statement::Fetch {
                run,
                name,
                version,
                file,
            } => {
                let versions = store.tracker.run(run)?.artefacts.get(&name);
                let versions = versions.ok_or(Fault::NoArtefact)?;
                let position = version.map_or(versions.len(), |version| version as usize) - 1;
                let version = versions.get(position).ok_or(Fault::NoArtefact)?;
                let contents = store.read_object(&version.hash)?;
                fs::write(directory.join(file), &contents)?;
                Ok(format!("size={}\n", contents.len()))
            }
            Statement::Artefacts(run) => Ok(artefacts(store.tracker.run(run)?).csv()),
            Statement::Show(run) => Ok(show(store, store.tracker.run(run)?)),
            Statement::Tree(project) => tree(store, &project),
            Statement::Status => Ok(status(store)),
            Statement::Runs(statement) => Ok(query(store, &statement)?.csv()),
            Statement::Count(project, filter) => Ok(format!(
                "runs={}\n",
                filtered(store, &project, &filter)?.len()
            )),
            Statement::Compare(runs, metrics) => Ok(compare(store, &runs, &metrics)?.csv()),
            Statement::Importance(project, metric, filter) => {
                let runs = filtered(store, &project, &filter)?;
                Ok(importance(store, &runs, &metric)?.csv())
            }
            Statement::Series {
                run,
                metric,
                smooth: how,
                points: limit,
            } => {
                let series = store.tracker.run(run)?.metrics.get(&metric);
                let points = store.good_points(series.ok_or(Fault::NoMetric)?)?;
                let xs: Vec<f64> = points.steps.iter().map(|step| *step as f64).collect();
                let ys = smooth(&points.values, how);
                let mut table = Table::new(["step", "value"]);
                for k in thin(&xs, &ys, limit.unwrap_or(usize::MAX)) {
                    table.rows.push(vec![
                        Some(points.steps[k].to_string()),
                        Some(real_text(ys[k])),
                    ]);
                }
                Ok(table.csv())
            }
            Statement::Chart {
                project,
                file,
                filter,
                chart,
            } => {
                let project = store.tracker.project(&project)?;
                let mut runs = store.tracker.project_runs(project);
                if !runs.any(|run| run.metrics.contains_key(&chart.metric)) {
                    return Err(Fault::NoMetric);
                }
                let filter = bind_filter(&filter)?;
                bind_filter(&chart.band)?;
                let evaluator = Evaluator { store };
                let runs = evaluator.filter(project, &filter)?;
                let drawing = chart::draw(evaluator, &runs, &chart)?;
                fs::write(directory.join(file), &drawing.svg)?;
                Ok(format!(
                    "lines={} points={} bytes={}\n",
                    drawing.lines,
                    drawing.points,
                    drawing.svg.len()
                ))
            }
            Statement::Report {
                project,
                file,
                title,
                by,
            } => {
                let title = title.as_ref().unwrap_or(&project);
                let html = report(store, &project, title, by.as_ref())?;
                fs::write(directory.join(file), &html)?;
                Ok(format!("bytes={}\n", html.len()))
            }
            Statement::Export {
                project,
                file,
                filter,
            } => {
                let position = store.tracker.project(&project)?;
                let filter = bind_filter(&filter)?;
                let format = Format::of(&file)?;
                let runs = Evaluator { store }.filter(position, &filter)?;
                let text = match format {
                    Format::Csv => export::runs_table(&runs, usize::MAX).csv(),
                    Format::Json => export::json(store, &project, &runs)?,
                };
                fs::write(directory.join(file), &text)?;
                Ok(format!("runs={} bytes={}\n", runs.len(), text.len()))
            }
            Statement::Import { file, project } => {
                let project = store.tracker.project(&project)?;
                let read = match Format::of(&file)? {
                    Format::Csv => import::from_csv,
                    Format::Json => import::from_json,
                };
                let runs = read(&fs::read(directory.join(file))?, store.tracker.clock)?;
                add_runs(store, project, runs)
            }
            Statement::Sweep {
                name,
                project,
                method,
                axes,
            } => {
                let sweep = sweep::plan(store, &name, &project, &method, &axes)?;
                let count = sweep.trials.len();
                store.commit(vec![Op::Sweep(sweep)])?;
                Ok(format!("trials={count}\n"))
            }
            Statement::Trial(name, time) => start_trial(store, &name, time),
            Statement::Advance(name) => {
                let position = store.tracker.sweep(&name)?;
                let (rung, kept) = sweep::next_rung(store, &store.tracker.sweeps[position])?;
                let (count, best) = (kept.len(), kept[0] + 1);
                store.commit(vec![Op::Rung(position, kept)])?;
                Ok(format!("rung={rung} kept={count} best={best}\n"))
            }
            Statement::Trials(name) => {
                let position = store.tracker.sweep(&name)?;
                Ok(sweep::trials_table(store, &store.tracker.sweeps[position]).csv())
            }
            Statement::Checkpoint => {
                let (points, bytes) = store.checkpoint()?;
                Ok(format!(
                    "epoch={} points={points} bytes={bytes}\n",
                    store.epoch
                ))
            }
            Statement::Compact => {
                let (points, bytes) = store.compact()?;
                Ok(format!(
                    "epoch={} points={points} bytes={bytes}\n",
                    store.epoch
                ))
            }
            Statement::Gc => {
                let garbage = store.collect_garbage()?;
                Ok(format!(
                    "objects={} segments={} bytes={}\n",
                    garbage.objects, garbage.segments, garbage.bytes
                ))
            }
            Statement::Reopen | Statement::Tear(_) | Statement::Damage(..) => {
                unreachable!("these are done above")
            }
        }
    }

    fn reopen(&mut self) -> Result<String> {
        self.store = None;
        let store = self
            .store
            .insert(Store::open(&self.directory.join("store"))?);
        Ok(format!(
            "records={} dropped={}\n",
            store.records, store.dropped
        ))
    }

    /// Cuts bytes from the end of the log.
    fn tear(&self, size: u64) -> Result<String> {
        let path = self.directory.join("store/log.bin");
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(file.metadata()?.len().saturating_sub(size))?;
        Ok(OK.to_string())
    }

    /// Turns over the bits of a byte of a file.
    fn damage(&self, file: &str, position: u64) -> Result<String> {
        let path = self.directory.join(file);
        let mut data = fs::read(&path)?;
        let byte = usize::try_from(position)
            .ok()
            .and_then(|position| data.get_mut(position));
        *byte.ok_or(Fault::Io)? ^= 0xff;
        fs::write(path, data)?;
        Ok(OK.to_string())
    }
}

enum Format {
    Csv,
    Json,
}

impl Format {
    fn of(file: &str) -> Result<Format> {
        if file.ends_with(".csv") {
            Ok(Format::Csv)
        } else if file.ends_with(".json") {
            Ok(Format::Json)
        } else {
            Err(Fault::Type)
        }
    }
}

/// The runs of a project that a filter keeps.
fn filtered<'a>(store: &'a Store, project: &str, filter: &Option<Expr>) -> Result<Vec<&'a Run>> {
    let project = store.tracker.project(project)?;
    let filter = bind_filter(filter)?;
    Evaluator { store }.filter(project, &filter)
}

fn check_running(store: &Store, run: u64) -> Result<&Run> {
    let run = store.tracker.run(run)?;
    match run.state {
        State::Running => Ok(run),
        _ => Err(Fault::State),
    }
}

/// Pairs as a map, where no two names may be equal.
fn distinct<T>(pairs: Vec<(String, T)>) -> Result<BTreeMap<String, T>> {
    let count = pairs.len();
    let map: BTreeMap<String, T> = pairs.into_iter().collect();
    if map.len() < count {
        return Err(Fault::Duplicate);
    }
    Ok(map)
}

/// The time of a statement: the one given, or one after the clock.
fn later(store: &Store, time: Option<u64>) -> Result<u64> {
    match time {
        Some(time) if time < store.tracker.clock => Err(Fault::Order),
        Some(time) => Ok(time),
        None => Ok(store.tracker.clock + 1),
    }
}

fn start(
    store: &mut Store,
    project: &str,
    name: String,
    parent: Option<u64>,
    time: Option<u64>,
) -> Result<String> {
    let project = store.tracker.project(project)?;
    let above = parent.map(|id| store.tracker.run(id)).transpose()?;
    if name.len() > MAX_RUN_NAME {
        return Err(Fault::Range);
    }
    if let Some(above) = above {
        if above.project != project {
            return Err(Fault::Conflict);
        }
        if above.state != State::Running {
            return Err(Fault::State);
        }
    }
    let run = store.tracker.next_run;
    let time = later(store, time)?;
    store.commit(vec![Op::Start {
        run,
        project,
        parent,
        time,
        name,
    }])?;
    Ok(format!("run={run}\n"))
}

fn set_params(store: &mut Store, id: u64, params: Vec<(String, Literal)>) -> Result<String> {
    let run = check_running(store, id)?;
    let mut params = distinct(params)?;
    for (name, value) in &params {
        if run.params.get(name).is_some_and(|known| known != value) {
            return Err(Fault::Conflict);
        }
    }
    params.retain(|name, _| !run.params.contains_key(name));
    if !params.is_empty() {
        store.commit(vec![Op::Params(id, params)])?;
    }
    Ok(OK.to_string())
}

fn log(
    store: &mut Store,
    id: u64,
    step: u64,
    values: Vec<(String, Option<i64>)>,
) -> Result<String> {
    let run = check_running(store, id)?;
    let values = distinct(values)?;
    let is_late = |name| {
        run.metrics
            .get(name)
            .is_some_and(|series| series.summary.last_step >= step)
    };
    if values.keys().any(is_late) {
        return Err(Fault::Order);
    }
    let points: Vec<Points> = values
        .values()
        .map(|value| Points::one(step, *value))
        .collect();
    let metrics: Vec<(&str, &Points)> = values.keys().map(String::as_str).zip(&points).collect();
    store.log_points(id, &metrics)?;
    store.flush()?;
    Ok(OK.to_string())
}

fn finish(store: &mut Store, id: u64, state: State, time: Option<u64>) -> Result<String> {
    let run = check_running(store, id)?;
    if run
        .children
        .iter()
        .any(|child| store.tracker.runs[child].state == State::Running)
    {
        return Err(Fault::State);
    }
    let time = later(store, time)?;
    store.commit(vec![Op::End(id, state, time)])?;
    Ok(OK.to_string())
}

fn delete(store: &mut Store, id: u64) -> Result<String> {
    store.tracker.run(id)?;
    let family = store.tracker.family(id);
    if family
        .iter()
        .any(|id| store.tracker.runs[id].state == State::Running)
    {
        return Err(Fault::State);
    }
    store.commit(vec![Op::Delete(id)])?;
    Ok(format!("runs={}\n", family.len()))
}

fn add_artefact(store: &mut Store, run: u64, name: String, contents: &[u8]) -> Result<String> {
    let hash = sha256(contents);
    let size = contents.len() as u64;
    let versions = store.tracker.run(run)?.artefacts.get(&name);
    let mut count = versions.map_or(0, Vec::len);
    if versions
        .and_then(|versions| versions.last())
        .is_none_or(|last| last.hash != hash)
    {
        store.write_object(&hash, contents)?;
        store.commit(vec![Op::Artefact(run, name, Version { hash, size })])?;
        count += 1;
    }
    Ok(format!(
        "version={count} size={size} hash={}\n",
        &hex(&hash)[..12]
    ))
}

fn artefacts(run: &Run) -> Table {
    let mut table = Table::new(["name", "version", "size", "hash"]);
    for (name, versions) in &run.artefacts {
        for (i, version) in versions.iter().enumerate() {
            table.rows.push(vec![
                Some(name.clone()),
                Some((i + 1).to_string()),
                Some(version.size.to_string()),
                Some(hex(&version.hash)),
            ]);
        }
    }
    table
}

fn show(store: &Store, run: &Run) -> String {
    let mut lines = vec![
        format!("run {}", run.id),
        format!("project {}", store.tracker.projects[run.project]),
        format!("name {}", quoted(&run.name)),
        format!("state {}", run.state.name()),
    ];
    lines.extend(run.parent.map(|parent| format!("parent {parent}")));
    lines.push(format!("created {}", run.created));
    lines.extend(run.ended.map(|time| format!("ended {time}")));
    let params = run.params.iter();
    lines.extend(params.map(|(name, value)| format!("param {name} {}", value.quoted_text())));
    lines.extend(
        run.tags
            .iter()
            .map(|(name, text)| format!("tag {name} {}", quoted(text))),
    );
    lines.extend(run.metrics.iter().map(|(name, series)| {
        let known = &series.summary;
        format!(
            "metric {name} points={} nans={} last={}",
            known.points, known.nans, known.last_step
        )
    }));
    lines.extend(
        run.artefacts.iter().map(|(name, versions)| {
            format!("artefact {} versions={}", quoted(name), versions.len())
        }),
    );
    lines.join("\n") + "\n"
}

fn tree(store: &Store, project: &str) -> Result<String> {
    let project = store.tracker.project(project)?;
    let roots = store
        .tracker
        .project_runs(project)
        .filter(|run| run.parent.is_none());
    // The runs to print, the next one last.
    let mut waiting: Vec<(usize, &Run)> = roots.map(|run| (0, run)).collect();
    waiting.reverse();
    let mut out = String::new();
    while let Some((depth, run)) = waiting.pop() {
        let space = "  ".repeat(depth);
        out += &format!(
            "{space}{} {} {}\n",
            run.id,
            quoted(&run.name),
            run.state.name()
        );
        let children = run.children.iter().rev();
        waiting.extend(children.map(|child| (depth + 1, &store.tracker.runs[child])));
    }
    Ok(out)
}

/// How many points all runs have.
pub fn point_count(store: &Store) -> u64 {
    let series = store
        .tracker
        .runs
        .values()
        .flat_map(|run| run.metrics.values());
    series.map(|series| series.summary.points).sum()
}

fn status(store: &Store) -> String {
    format!(
        "projects={} runs={} sweeps={} points={} segments={} stored={} logged={}\n",
        store.tracker.projects.len(),
        store.tracker.runs.len(),
        store.tracker.sweeps.len(),
        point_count(store),
        store.segment_count(),
        store.stored(),
        store.logged()
    )
}

/// Adds the runs of a file as one change.
fn add_runs(store: &mut Store, project: usize, runs: Vec<NewRun>) -> Result<String> {
    let first = store.tracker.next_run;
    let count = runs.len();
    let mut points = 0;
    let mut ops = Vec::new();
    for (id, run) in (first..).zip(runs) {
        ops.push(Op::Start {
            run: id,
            project,
            parent: run.parent.map(|position| first + position as u64),
            time: run.created,
            name: run.name,
        });
        if !run.params.is_empty() {
            ops.push(Op::Params(id, run.params));
        }
        if !run.tags.is_empty() {
            ops.push(Op::Tags(id, run.tags));
        }
        for (name, series) in run.metrics {
            points += series.len();
            let mut add = |points| {
                let body = Vec::new();
                ops.push(Op::Points(id, name.clone(), NewPoints { points, body }));
            };
            if series.len() <= CHUNK_POINTS {
                add(series);
                continue;
            }
            let values = series.values.chunks(CHUNK_POINTS);
            for (steps, values) in series.steps.chunks(CHUNK_POINTS).zip(values) {
                add(Points {
                    steps: steps.to_vec(),
                    values: values.to_vec(),
                });
            }
        }
        if run.state != State::Running {
            ops.push(Op::End(id, run.state, run.ended));
        }
    }
    store.commit(ops)?;
    Ok(format!("runs={count} points={points}\n"))
}

fn start_trial(store: &mut Store, name: &str, time: Option<u64>) -> Result<String> {
    let position = store.tracker.sweep(name)?;
    let sweep = &store.tracker.sweeps[position];
    let (trial, params) = sweep::next_trial(sweep)?;
    let project = sweep.project;
    let time = later(store, time)?;
    let run = store.tracker.next_run;
    let mut out = format!("run={run} trial={}", trial + 1);
    for (name, value) in &params {
        out += &format!(" {name}={}", value.quoted_text());
    }
    out.push('\n');
    store.commit(vec![
        Op::Start {
            run,
            project,
            parent: None,
            time,
            name: format!("{name}-{}", trial + 1),
        },
        Op::Params(run, params),
        Op::Tags(
            run,
            BTreeMap::from([("sweep".to_string(), name.to_string())]),
        ),
        Op::Trial {
            sweep: position,
            trial,
            run,
        },
    ])?;
    Ok(out)
}
