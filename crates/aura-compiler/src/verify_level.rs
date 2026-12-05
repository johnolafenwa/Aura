//! Verification as part of `aura build`, `aura run` and `aura test`
//! (ADR-0224): the level a package asks for in `Aura.toml`, and which
//! verified functions stop a build at that level.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{FunctionReport, FunctionStatus, Report, SpecLints};
use crate::diag::{Diagnostic, Result, Span};

/// How much a build proves before it runs or writes a program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Never verify. Must be written in `Aura.toml`, and every build says
    /// so.
    Off,
    /// A written contract clause (`requires`, `ensures`, `invariant`,
    /// `decreases`, `assert`, a class invariant) that is not proved stops
    /// the build. The default.
    #[default]
    Contracts,
    /// Every check must be proved, including overflow, division, index and
    /// key checks.
    Strict,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Contracts => "contracts",
            Self::Strict => "strict",
        }
    }

    /// Whether a build at this level asks only about written checks. The
    /// others cannot stop it, so they are not solved.
    pub fn written_only(self) -> bool {
        self == Self::Contracts
    }

    /// How the spec lints (ADR-0231) report in a build at this level. At
    /// `contracts` they are left to `aura verify`, so a run does not print
    /// warnings on every start; at `strict` each one stops the build.
    pub fn spec_lints(self) -> SpecLints {
        match self {
            Self::Off | Self::Contracts => SpecLints::Off,
            Self::Strict => SpecLints::Error,
        }
    }

    /// Whether `report` stops a build at this level: a function fails it,
    /// or a spec lint is an error.
    pub fn stops_report(self, report: &Report) -> bool {
        !self.stopping(report).is_empty() || report.lint_errors() > 0
    }

    /// Whether `function` stops a build at this level.
    pub fn stops(self, function: &FunctionReport) -> bool {
        match self {
            Self::Off => false,
            Self::Contracts => function.status == FunctionStatus::Failed,
            Self::Strict => matches!(
                function.status,
                FunctionStatus::Failed | FunctionStatus::RuntimeChecked
            ),
        }
    }

    /// The functions of `report` that stop a build at this level.
    pub fn stopping(self, report: &Report) -> Vec<&FunctionReport> {
        report
            .function_reports
            .iter()
            .filter(|function| self.stops(function))
            .collect()
    }
}

/// The `[verify]` section of `Aura.toml`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Section {
    level: Level,
}

/// Where a build's level came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub level: Level,
    /// The manifest that set it; `None` for the default.
    pub manifest: Option<PathBuf>,
}

impl Setting {
    /// The level of the package that holds `path`: the `[verify]` section of
    /// the nearest `Aura.toml` above it, else the default.
    pub fn for_path(path: &Path) -> Result<Self> {
        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        let directory = if directory.as_os_str().is_empty() {
            Path::new(".")
        } else {
            directory
        };
        let directory = std::path::absolute(directory)
            .map_err(|error| level_error(directory, &error.to_string()))?;
        for ancestor in directory.ancestors() {
            let manifest = ancestor.join("Aura.toml");
            let source = match fs::read_to_string(&manifest) {
                Ok(source) => source,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(level_error(
                        &manifest,
                        &format!("could not read the manifest: {error}"),
                    ))
                }
            };
            return Self::from_manifest(&manifest, &source);
        }
        Ok(Self {
            level: Level::default(),
            manifest: None,
        })
    }

    /// The level `source`, the text of the manifest at `manifest`, sets.
    pub fn from_manifest(manifest: &Path, source: &str) -> Result<Self> {
        let mut table: toml::Table =
            toml::from_str(source.strip_prefix('\u{feff}').unwrap_or(source))
                .map_err(|error| level_error(manifest, error.message()))?;
        let section = match table.remove("verify") {
            Some(section) => section
                .try_into::<Section>()
                .map_err(|error| level_error(manifest, error.message()))?,
            None => Section::default(),
        };
        Ok(Self {
            level: section.level,
            manifest: Some(manifest.to_path_buf()),
        })
    }
}

fn level_error(path: &Path, message: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU2151",
        format!(
            "invalid `[verify]` section in `{}`: {message}",
            path.display()
        ),
    )
    .with_note("`[verify]` takes `level = \"contracts\"`, `\"strict\"` or `\"off\"`")
}

/// The diagnostic that stops a build: each function that fails `level`,
/// with the checks that are not proved. `report` holds each check's own
/// diagnostic.
pub fn stopped(level: Level, functions: &[&FunctionReport], lints: usize) -> Diagnostic {
    if functions.is_empty() {
        let noun = if lints == 1 { "lint" } else { "lints" };
        return Diagnostic::coded(
            "AU5151",
            format!(
                "verification stopped the build: {lints} spec {noun} at level `{}`",
                level.name()
            ),
        )
        .with_note("each lint has its own diagnostic; fix the contract, or allow the lint with `@allow(\"...\")`");
    }
    let span = functions
        .first()
        .map_or(Span::new(1, 1), |function| function.span);
    let names: Vec<String> = functions
        .iter()
        .map(|function| format!("`{}` ({})", function.name, function.status.name()))
        .collect();
    let what = match level {
        Level::Strict => "a check that is not proved",
        _ => "a written contract or `assert` that is not proved",
    };
    let (noun, verb) = if functions.len() == 1 {
        ("function", "has")
    } else {
        ("functions", "have")
    };
    Diagnostic::coded_at(
        "AU5151",
        span,
        format!(
            "verification stopped the build: {} {noun} {verb} {what} at level `{}`",
            functions.len(),
            level.name()
        ),
    )
    .with_note(format!("{noun}: {}", names.join(", ")))
    .with_note(
        "`aura verify --report` lists each open check; prove it, mark the function `@trusted(\"reason\")`, or pass `--no-verify` for one command",
    )
}

#[cfg(test)]
#[path = "verify_level_tests.rs"]
mod tests;
