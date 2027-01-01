//! The benchmark: files, a script made from random numbers, and one line about the result.

use crate::session::Session;
use crate::text::{fnv, Generator};
use crate::workspace::Fault;
use std::fmt::Write;
use std::io;
use std::path::Path;

const DEFINITIONS: &str = include_str!("definitions.agent");

const WORDS: [&str; 34] = [
    "amber", "basin", "cedar", "delta", "ember", "fjord", "grove", "harbor", "island", "jungle",
    "kernel", "lagoon", "meadow", "nectar", "orchid", "pepper", "quartz", "river", "saddle",
    "timber", "umbra", "valley", "willow", "yarrow", "zephyr", "anchor", "beacon", "copper",
    "dune", "engine", "falcon", "garnet", "hollow", "indigo",
];

fn pick(numbers: &mut Generator) -> &'static str {
    WORDS[numbers.below(WORDS.len() as i64) as usize]
}

/// The files of the workspace, as paths and texts.
fn files(numbers: &mut Generator) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for note in 0..24 {
        let mut text = String::new();
        for _ in 0..20 + numbers.below(30) {
            let count = 5 + numbers.below(8);
            let words: Vec<&str> = (0..count).map(|_| pick(numbers)).collect();
            text += &words.join(" ");
            if numbers.state % 2 == 0 {
                text += ".\n";
            } else {
                text += &format!(" total {}\n", numbers.below(1000));
            }
        }
        files.push((format!("docs/note-{note:02}.md"), text));
    }
    files.push((
        "docs/private.md".to_string(),
        "nobody reads the amber file\n".to_string(),
    ));
    let mut plan = String::new();
    for number in 1..=12 {
        let (first, second) = (pick(numbers), pick(numbers));
        plan += &format!("{number}. visit the {first} {second}\n");
    }
    files.push(("docs/plan.md".to_string(), plan));
    for part in 0..12 {
        let mut text = String::new();
        for line in 1..=60 {
            let word = pick(numbers);
            text += &format!("let {word}_{line} = {}\n", numbers.below(10000));
        }
        files.push((format!("src/part-{part}.txt"), text));
    }
    files
}

/// Adds the statements of a job.
fn write_job(job: usize, numbers: &mut Generator, script: &mut String) -> std::fmt::Result {
    let kind = numbers.next() % 8;
    let mut answer = String::new();
    match kind {
        0 | 1 => write!(script, "run find {{topic: \"{}\"}}", pick(numbers))?,
        2 | 3 => {
            let topics = [(); 4]
                .map(|()| format!("\"{}\"", pick(numbers)))
                .join(", ");
            let limit = 2 + numbers.below(4);
            write!(script, "run survey {{topics: [{topics}], limit: {limit}}}")?;
        }
        4..=6 => {
            let part = numbers.below(12);
            let line = 1 + numbers.below(57);
            let slip = numbers.below(3);
            write!(
                script,
                "run edit {{file: \"part-{part}.txt\", line: {line}, slip: {slip}}}"
            )?;
        }
        _ => {
            let topics = [(); 3]
                .map(|()| format!("\"{}\"", pick(numbers)))
                .join(", ");
            let part = numbers.below(12);
            write!(
                script,
                "run team {{topics: [{topics}], file: \"part-{part}.txt\"}}"
            )?;
        }
    }
    write!(script, " as j{job} seed {}", numbers.below(1000))?;
    if matches!(kind, 4 | 5) {
        let yes = if numbers.below(5) == 0 { "no" } else { "yes" };
        answer = format!(" answer {yes} to apply_patch after 700");
    }
    if job % 5 == 2 {
        write!(script, " stop {}", 4 + numbers.below(24))?;
    }
    writeln!(script, "{answer};")?;
    if job % 5 == 2 {
        writeln!(script, "resume j{job};")?;
    }
    if kind == 6 {
        writeln!(script, "resume j{job} answer 1 yes;")?;
    }
    if job % 4 == 1 {
        writeln!(script, "replay j{job};")?;
    }
    writeln!(script, "show log j{job} end;\nforget j{job};")
}

/// Runs the benchmark and gives its result line.
pub fn run(jobs: usize, folder: &Path) -> io::Result<String> {
    let mut session = Session::new(folder)?;
    let mut numbers = Generator::new(29);
    for (path, text) in files(&mut numbers) {
        session
            .write_file(&path, &text)
            .map_err(|fault| match fault {
                Fault::Io(error) => error,
                Fault::Failed(failure) => io::Error::other(failure.kind),
            })?;
    }
    let mut script = DEFINITIONS.to_string();
    for job in 1..=jobs {
        write_job(job, &mut numbers, &mut script).expect("writing to a string");
    }
    script += "show file \"out/survey.md\";\nshow file \"out/edits.log\";\ntotals;\n";
    session.run_script(&script)?;

    let mut logs = crc32fast::Hasher::new();
    for job in 1..=jobs {
        logs.update(&std::fs::read(session.log_path(&format!("j{job}")))?);
    }
    let totals = &session.totals;
    Ok(format!(
        "agent_runtime jobs={jobs} records={} tools={} models={} tokens={} logs={:08x} checksum={:016x}",
        totals.records,
        totals.counts.tools,
        totals.counts.models,
        totals.tokens,
        logs.finalize(),
        fnv(session.out.as_bytes())
    ))
}
