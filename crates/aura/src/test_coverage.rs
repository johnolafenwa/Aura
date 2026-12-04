//! Command options and report writers for `aura test --coverage`.

use std::fmt::Write;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use aura_compiler::mir_coverage::FileReport;
use serde_json::{json, Value};

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) enabled: bool,
    html: Option<PathBuf>,
    lcov: Option<PathBuf>,
}

impl Options {
    pub(crate) fn consume(
        &mut self,
        argument: &str,
        args: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        let output = match argument {
            "--coverage" => {
                if std::mem::replace(&mut self.enabled, true) {
                    return Err("--coverage may appear only once".to_string());
                }
                return Ok(true);
            }
            "--coverage-html" => &mut self.html,
            "--coverage-lcov" => &mut self.lcov,
            _ => return Ok(false),
        };
        if output.is_some() {
            return Err(format!("{argument} may appear only once"));
        }
        *output = Some(
            args.next()
                .filter(|value| !value.is_empty() && !value.starts_with('-'))
                .map(PathBuf::from)
                .ok_or_else(|| format!("{argument} requires an output path"))?,
        );
        Ok(true)
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if !self.enabled && (self.html.is_some() || self.lcov.is_some()) {
            return Err("--coverage-html and --coverage-lcov require --coverage");
        }
        Ok(())
    }

    pub(crate) fn write_reports(&self, files: &[FileReport]) -> io::Result<()> {
        let html_path = self
            .html
            .clone()
            .unwrap_or_else(|| PathBuf::from("target").join("aura-coverage"))
            .join("index.html");
        write_report(&html_path, &html_report(files))?;
        if let Some(path) = &self.lcov {
            if same_file(path, &html_path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "LCOV and HTML coverage reports require distinct output files",
                ));
            }
            write_report(path, &lcov_report(files)?)?;
        }
        Ok(())
    }
}

fn same_file(left: &Path, right: &Path) -> bool {
    left == right
        || aura_compiler::host_path::canonicalize(left)
            .ok()
            .zip(aura_compiler::host_path::canonicalize(right).ok())
            .is_some_and(|(left, right)| left == right)
}

fn write_report(path: &Path, content: &str) -> io::Result<()> {
    let result = (|| {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, content)
    })();
    result.map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
}

struct Totals {
    line_hits: usize,
    lines: usize,
    branch_hits: usize,
    branches: usize,
}

impl Totals {
    fn for_file(file: &FileReport) -> Self {
        Self {
            line_hits: file.lines.values().filter(|&&hits| hits > 0).count(),
            lines: file.lines.len(),
            branch_hits: file
                .branches
                .iter()
                .filter(|branch| branch.hits > 0)
                .count(),
            branches: file.branches.len(),
        }
    }

    fn summary(&self) -> String {
        format!(
            "lines {}/{}; branches {}/{}",
            self.line_hits, self.lines, self.branch_hits, self.branches
        )
    }
}

pub(crate) fn human_summary(files: &[FileReport]) -> String {
    let mut report = String::from("Coverage\n");
    for file in files {
        let path = super::normalized_test_display_path(&file.path);
        let totals = Totals::for_file(file);
        writeln!(report, "{path}: {}", totals.summary()).unwrap();
    }
    report
}

pub(crate) fn json_summary(files: &[FileReport]) -> Value {
    json!({
        "files": files.iter().map(|file| {
            let totals = Totals::for_file(file);
            json!({
                "file": super::normalized_test_display_path(&file.path),
                "lines": {"hit": totals.line_hits, "total": totals.lines},
                "branches": {"hit": totals.branch_hits, "total": totals.branches},
            })
        }).collect::<Vec<_>>(),
    })
}

fn lcov_report(files: &[FileReport]) -> io::Result<String> {
    let mut report = String::new();
    for file in files {
        let path = file.path.to_string_lossy();
        if path.contains(['\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "LCOV cannot represent source paths containing a line break",
            ));
        }
        let totals = Totals::for_file(file);
        writeln!(report, "TN:\nSF:{path}").unwrap();
        for (line, hits) in &file.lines {
            writeln!(report, "DA:{line},{hits}").unwrap();
        }
        writeln!(report, "LF:{}\nLH:{}", totals.lines, totals.line_hits).unwrap();
        for branch in &file.branches {
            let taken = if branch.reached {
                branch.hits.to_string()
            } else {
                "-".to_string()
            };
            writeln!(
                report,
                "BRDA:{},{},{},{taken}",
                branch.line, branch.block, branch.outcome
            )
            .unwrap();
        }
        writeln!(
            report,
            "BRF:{}\nBRH:{}\nend_of_record",
            totals.branches, totals.branch_hits
        )
        .unwrap();
    }
    Ok(report)
}

fn html_report(files: &[FileReport]) -> String {
    let mut report = String::from(concat!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">",
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
        "<title>Aura test coverage</title><style>",
        "body{font-family:system-ui,sans-serif;margin:2rem;line-height:1.5}",
        "details{margin:1rem 0}summary{cursor:pointer}table{border-collapse:collapse;width:100%}",
        "td,th{padding:.15rem .6rem;text-align:left;vertical-align:top}",
        "td:last-child{width:100%}code{white-space:pre-wrap;overflow-wrap:anywhere}",
        ".hit{background:#e1f5e7}.miss{background:#fde6e3}",
        "</style></head><body><main><h1>Aura Test Coverage</h1>"
    ));
    if files.is_empty() {
        report.push_str("<p>No executable lines were loaded.</p>");
    }
    for file in files {
        let path = html_text(&super::normalized_test_display_path(&file.path));
        let totals = Totals::for_file(file);
        writeln!(
            report,
            "<details><summary><code>{path}</code> · {}</summary>",
            totals.summary()
        )
        .unwrap();
        report.push_str("<table><thead><tr><th>Line</th><th>Hits</th><th>Branches</th><th>Source</th></tr></thead><tbody>");
        let mut branches = file.branches.iter().peekable();
        for (index, source) in file.source.lines().enumerate() {
            let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
            let (style, hits) = match file.lines.get(&line) {
                Some(&hits) => (if hits > 0 { "hit" } else { "miss" }, hits.to_string()),
                None => ("", String::new()),
            };
            let mut found = 0;
            let mut total = 0;
            while let Some(branch) = branches.next_if(|branch| branch.line <= line) {
                if branch.line == line {
                    found += usize::from(branch.hits > 0);
                    total += 1;
                }
            }
            let branches = if total > 0 {
                format!("{found}/{total}")
            } else {
                String::new()
            };
            let source = html_text(source);
            writeln!(report, "<tr class=\"{style}\"><td>{line}</td><td>{hits}</td><td>{branches}</td><td><code>{source}</code></td></tr>").unwrap();
        }
        report.push_str("</tbody></table></details>");
    }
    report.push_str("</main></body></html>\n");
    report
}

fn html_text(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(character),
        }
    }
    escaped
}
