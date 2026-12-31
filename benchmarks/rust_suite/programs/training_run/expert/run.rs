//! A training run: its directory, its steps, its log, and going on from its checkpoints.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::checkpoint::{self, State};
use crate::config::Config;
use crate::dataset::Dataset;
use crate::error::{read, remove, write, Error, Result};
use crate::json::{numbers, quote};
use crate::kernels::squares;
use crate::loader::Loader;
use crate::model::Model;
use crate::network::Workspace;
use crate::optimizer::Optimizer;
use crate::random::Rng;

/// How an evaluation went.
pub struct Evaluation {
    pub loss: f64,
    pub accuracy: f64,
    pub tokens: usize,
}

/// How a run was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    New,
    /// From a step, after this number of newer checkpoints that were not good.
    From {
        step: usize,
        skipped: usize,
    },
}

pub struct Run {
    pub config: Config,
    pub dataset: Dataset,
    pub model: Model,
    pub opened: Opened,
    path: PathBuf,
    loader: Loader,
    optimizer: Optimizer,
    work: Workspace,
    /// The gradients of the step.
    slopes: Vec<f32>,
    /// The generator, the loader and the log keep their own parts of it while the run goes on.
    state: State,
    /// The loss of the last step.
    pub loss: f64,
    /// Lines of the log that nobody has taken yet.
    lines: Vec<String>,
}

impl Run {
    /// Opens the run of a directory, whose configuration names data below `root`.
    pub fn open(root: &Path, config: Config, path: PathBuf) -> Result<Run> {
        let dataset = Dataset::open(&root.join(&config.data_path))?;
        let loader = Loader::new(&dataset, &config)?;
        let model = Model::empty(&config, dataset.vocabulary.size());
        let mut run = Run {
            optimizer: Optimizer::new(&model),
            work: Workspace::new(&model.sizes, config.context),
            slopes: vec![0.0; model.values.len()],
            config,
            dataset,
            model,
            opened: Opened::New,
            path,
            loader,
            state: State::default(),
            loss: 0.0,
            lines: Vec::new(),
        };
        if run.path.join("config.toml").exists() {
            run.go_on()?;
        } else {
            run.create()?;
        }
        Ok(run)
    }

    fn create(&mut self) -> Result<()> {
        self.model.start(self.config.model_seed);
        let checkpoints = self.path.join("checkpoints");
        if checkpoints.exists() {
            remove(&checkpoints)?;
        }
        fs::create_dir_all(&checkpoints).map_err(|_| Error::io(&checkpoints))?;
        self.begin_log()?;
        // The configuration makes the directory a run, so it comes last.
        write(&self.path.join("config.toml"), self.config.text.as_bytes())
    }

    fn log_path(&self) -> PathBuf {
        self.path.join("log.jsonl")
    }

    fn begin_log(&mut self) -> Result<()> {
        write(&self.log_path(), b"")?;
        self.state.log_bytes = 0;
        let line = format!(
            "{{\"event\":\"start\",\"parameters\":{},\"steps\":{},\"train_windows\":{},\"validation_windows\":{}}}",
            self.model.values.len(),
            self.config.steps,
            self.loader.train_windows(),
            self.loader.validation_windows()
        );
        self.log(line)?;
        self.lines.clear();
        Ok(())
    }

    fn go_on(&mut self) -> Result<()> {
        if read(&self.path.join("config.toml"))? != self.config.text.as_bytes() {
            return Err(Error::plain("changed"));
        }
        checkpoint::remove_unfinished(&self.path)?;
        let mut skipped = 0;
        for step in checkpoint::steps(&self.path)?.into_iter().rev() {
            let found = checkpoint::read_checkpoint(&self.path, step, &self.model.parameters).ok();
            let Some(found) =
                found.filter(|found| self.loader.move_to(found.state.epoch, found.state.position))
            else {
                remove(&checkpoint::directory(&self.path, step))?;
                skipped += 1;
                continue;
            };
            self.model.values = found.values;
            self.model
                .turned
                .renew(self.model.level, &self.model.sizes, &self.model.values);
            self.model.dropping = Rng::from_state(found.state.dropout);
            self.optimizer = Optimizer {
                first: found.first,
                second: found.second,
            };
            self.state = found.state;
            self.opened = Opened::From { step, skipped };
            return self.cut_log();
        }
        self.opened = Opened::From { step: 0, skipped };
        self.model.start(self.config.model_seed);
        self.begin_log()
    }

    fn cut_log(&self) -> Result<()> {
        let short = |_| Error::new("log", "short");
        let file = OpenOptions::new()
            .write(true)
            .open(self.log_path())
            .map_err(short)?;
        if file.metadata().map_err(short)?.len() < self.state.log_bytes {
            return Err(Error::new("log", "short"));
        }
        file.set_len(self.state.log_bytes)
            .map_err(|_| Error::io(&self.log_path()))
    }

    fn log(&mut self, line: String) -> Result<()> {
        let path = self.log_path();
        let file = OpenOptions::new().append(true).create(true).open(&path);
        file.and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()))
            .map_err(|_| Error::io(&path))?;
        self.state.log_bytes += line.len() as u64 + 1;
        self.lines.push(line);
        Ok(())
    }

    /// The lines of the log since the last call.
    pub fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    pub fn is_finished(&self) -> bool {
        self.state.finished
    }

    /// The state with the parts that others keep.
    pub fn state(&self) -> State {
        State {
            dropout: self.model.dropping.state(),
            epoch: self.loader.epoch(),
            position: self.loader.position(),
            ..self.state.clone()
        }
    }

    fn diverge(&mut self, step: usize) -> Error {
        let logged = self.log(format!("{{\"event\":\"diverged\",\"step\":{step}}}"));
        logged.err().unwrap_or(Error::Diverged(Some(step)))
    }

    /// Does one step, with all that follows it.
    pub fn step(&mut self) -> Result<()> {
        // A last step that ended in an error is not followed by another one.
        if self.state.finished || self.state.step >= self.config.steps {
            return Err(Error::plain("finished"));
        }
        let step = self.state.step + 1;
        let Some(norm) = self.update(step) else {
            return Err(self.diverge(step));
        };
        self.state.step = step;
        let is_last = step == self.config.steps;
        let is_due = |every: usize| every > 0 && step.is_multiple_of(every);
        let (log_due, evaluation_due, checkpoint_due) = (
            step == 1 || is_last || is_due(self.config.log_every),
            self.config.evaluate_every > 0 && (is_last || is_due(self.config.evaluate_every)),
            is_due(self.config.checkpoint_every),
        );
        if log_due {
            self.log(format!(
                "{{\"epoch\":{},\"event\":\"step\",\"loss\":{:.3},\"norm\":{norm:.2},\"rate\":{:.8},\
                 \"step\":{step},\"tokens\":{}}}",
                self.loader.epoch(),
                self.loss,
                self.config.rate_at(step),
                self.state.tokens
            ))?;
        }
        if evaluation_due {
            self.evaluate_step(step)?;
        }
        let is_late = self.config.patience > 0 && self.state.bad >= self.config.patience;
        if is_last || is_late {
            self.state.finished = true;
            let reason = quote(if is_last { "steps" } else { "patience" });
            self.log(format!(
                "{{\"event\":\"stop\",\"reason\":{reason},\"step\":{step}}}"
            ))?;
        }
        if self.state.finished || checkpoint_due {
            self.save()?;
        }
        Ok(())
    }

    /// Changes the parameters, and gives the norm of the gradients if all numbers are finite.
    fn update(&mut self, step: usize) -> Option<f64> {
        let accumulate = self.config.accumulate;
        self.slopes.fill(0.0);
        self.loss = 0.0;
        for _ in 0..accumulate {
            let batch = self.loader.next_batch();
            self.state.tokens += batch.inputs.len();
            let share = 1.0 / accumulate as f64;
            self.loss +=
                self.model
                    .gradients(&batch, true, share, &mut self.work, &mut self.slopes)
                    * share;
        }
        let norm = squares(self.model.level, &self.slopes).sqrt();
        if !self.loss.is_finite() || !norm.is_finite() {
            return None;
        }
        let is_clipped = self.config.clip > 0.0 && norm > self.config.clip;
        self.state.clipped += usize::from(is_clipped);
        let clip = if is_clipped {
            self.config.clip / norm
        } else {
            1.0
        };
        self.optimizer
            .step(&mut self.model, &self.slopes, clip, &self.config, step)
            .then_some(norm)
    }

    /// The mean loss and accuracy over the validation batches. Nothing changes.
    pub fn evaluate(&mut self) -> Evaluation {
        let (mut loss, mut right, mut tokens) = (0.0, 0, 0);
        for batch in self.loader.validation_batches() {
            let (batch_loss, batch_right) = self.model.evaluate(&batch, &mut self.work);
            loss += batch_loss;
            right += batch_right;
            tokens += batch.targets.len();
        }
        let count = tokens.max(1) as f64;
        Evaluation {
            loss: loss / count,
            accuracy: right as f64 / count,
            tokens,
        }
    }

    fn evaluate_step(&mut self, step: usize) -> Result<()> {
        let Evaluation { loss, accuracy, .. } = self.evaluate();
        if !loss.is_finite() {
            return Err(self.diverge(step));
        }
        let improved = self
            .state
            .best_loss
            .is_none_or(|best| loss < best - self.config.margin);
        self.state.evaluations += 1;
        if improved {
            self.state.best_loss = Some(loss);
            self.state.best_step = step;
            self.state.bad = 0;
        } else {
            self.state.bad += 1;
        }
        let perplexity = loss.min(20.0).exp();
        self.log(format!(
            "{{\"accuracy\":{accuracy:.2},\"event\":\"evaluation\",\"improved\":{improved},\"loss\":{loss:.3},\
             \"perplexity\":{perplexity:.1},\"step\":{step}}}"
        ))
    }

    /// Makes a checkpoint, and removes the old ones that need not stay.
    pub fn save(&mut self) -> Result<()> {
        let step = self.state.step;
        if self.state.evaluations > 0 && self.state.best_step == step {
            self.state.best_checkpoint = step;
        }
        let mut steps = checkpoint::steps(&self.path)?;
        if let Err(place) = steps.binary_search(&step) {
            steps.insert(place, step);
        }
        let first_new = steps.len().saturating_sub(self.config.keep);
        let new = steps.split_off(first_new);
        let (mut kept, old): (Vec<_>, Vec<_>) = steps
            .into_iter()
            .partition(|&s| s == self.state.best_checkpoint);
        kept.extend(new);
        self.log(format!(
            "{{\"event\":\"checkpoint\",\"kept\":{},\"step\":{step}}}",
            numbers(&kept)
        ))?;
        checkpoint::write(&self.path, &self.state(), &self.model, &self.optimizer)?;
        for step in old {
            remove(&checkpoint::directory(&self.path, step))?;
        }
        Ok(())
    }
}
