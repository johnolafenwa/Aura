//! The benchmark: a run from its corpus to its samples, and a second one that goes on from a
//! checkpoint of the first and must end with the same files.

use std::fs;
use std::path::Path;

use crate::checkpoint;
use crate::config::Config;
use crate::corpus;
use crate::dataset;
use crate::error::{copy_directory, read, remove, write, Error, Result};
use crate::inspect::compare;
use crate::json::quote;
use crate::random::{hex, Fnv};
use crate::run::Run;
use crate::sampler::{sample, Settings};

const VALIDATION: usize = 10;

fn configuration(steps: usize, width: usize) -> String {
    format!(
        "[model]\nwidth = {width}\nheads = 4\nlayers = 2\ncontext = 64\ndropout = 0.1\nseed = 11\n\
         [data]\npath = \"data\"\nbatch = 8\naccumulate = 2\nseed = 12\n\
         [optimizer]\nrate = 0.003\ndecay = 0.05\n\
         [schedule]\nsteps = {steps}\nwarmup = {}\n\
         [evaluation]\nevery = {}\nbatches = 4\n\
         [checkpoints]\nevery = {}\nkeep = 3\n\
         [log]\nevery = {}\n",
        steps / 10,
        (steps / 4).max(1),
        steps / 2,
        (steps / 10).max(1)
    )
}

pub fn run(steps: usize, width: usize, root: &Path) -> Result<String> {
    for name in ["whole", "parts"] {
        if root.join(name).exists() {
            remove(&root.join(name))?;
        }
    }
    let corpus_path = root.join("corpus.jsonl");
    write(&corpus_path, corpus::make(100 + 4 * steps, 4021).as_bytes())?;
    let documents = corpus::read_documents(&corpus_path)?;
    dataset::prepare(&documents, &root.join("data"), 8192, VALIDATION)?;
    let text = configuration(steps, width);
    write(&root.join("config.toml"), text.as_bytes())?;
    let config = Config::parse(text.as_bytes())?;

    let mut whole = Run::open(root, config.clone(), root.join("whole"))?;
    let mut losses = Vec::new();
    while !whole.is_finished() {
        whole.step()?;
        losses.push(whole.loss);
    }
    copy_half(root, steps / 2)?;
    let mut run = Run::open(root, config, root.join("parts"))?;
    while !run.is_finished() {
        run.step()?;
    }
    let answer = compare(root, "whole", "parts")?;
    if !answer.starts_with("same") {
        return Err(Error::new("compare", answer));
    }

    let state = run.state();
    let mut hash = Fnv::new();
    hash.update(&read(&corpus_path)?);
    for line in run.dataset.lines() {
        hash.update(format!("{line}\n").as_bytes());
    }
    let place = format!(
        "epoch={} position={} dropout={}\n",
        state.epoch, state.position, state.dropout
    );
    hash.update(place.as_bytes());
    let mut written = 0;
    let prompts = documents.iter().skip(VALIDATION - 1).step_by(VALIDATION);
    for (i, (document, (temperature, top_k, top_p))) in prompts
        .zip([(0.0, 0, 1.0), (0.8, 0, 1.0), (1.0, 10, 1.0), (1.0, 0, 0.9)])
        .enumerate()
    {
        let prompt = document.split(' ').next().unwrap_or_default();
        let settings = Settings {
            tokens: 48,
            temperature,
            top_k,
            top_p,
            seed: 100 + i as u64,
        };
        let found = sample(
            &run.model,
            &run.dataset.vocabulary,
            run.config.context,
            prompt,
            &settings,
        )?;
        written += found.tokens;
        hash.update(format!("{}\n", quote(&found.text)).as_bytes());
    }
    Ok(format!(
        "training_run steps={steps} width={width} parameters={} tokens={} epoch={} clipped={} first={:.2} \
         last={:.2} best={:.2} best_step={} written={written} checksum={}",
        run.model.values.len(),
        state.tokens,
        state.epoch,
        state.clipped,
        losses[0],
        losses[losses.len() - 1],
        state.best_loss.unwrap_or_default(),
        state.best_step,
        hex(hash.value())
    ))
}

/// Makes the run `parts` from `whole` as it was after a step.
fn copy_half(root: &Path, step: usize) -> Result<()> {
    let (whole, parts) = (root.join("whole"), root.join("parts"));
    fs::create_dir_all(&parts).map_err(|_| Error::io(&parts))?;
    for name in ["config.toml", "log.jsonl"] {
        fs::copy(whole.join(name), parts.join(name)).map_err(|_| Error::io(&whole.join(name)))?;
    }
    let from = checkpoint::directory(&whole, step);
    copy_directory(&from, &checkpoint::directory(&parts, step)).map_err(|_| Error::io(&from))
}
