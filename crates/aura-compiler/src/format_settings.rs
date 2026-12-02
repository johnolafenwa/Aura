use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use super::{INDENT_WIDTH, LINE_WIDTH};
use crate::diag::{Diagnostic, Result};

/// Settings shared by the source formatter and the editor protocol.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormatSettings {
    #[serde(deserialize_with = "bounded_width::<20, 240, _>")]
    pub(super) line_width: usize,
    #[serde(deserialize_with = "bounded_width::<1, 16, _>")]
    pub(super) indent_width: usize,
    pub(super) quote_style: QuoteStyle,
    pub(super) trailing_commas: TrailingCommas,
    pub(super) sort_imports: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum QuoteStyle {
    #[default]
    Preserve,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TrailingCommas {
    #[default]
    Multiline,
    Preserve,
    Never,
}

impl Default for FormatSettings {
    fn default() -> Self {
        Self {
            line_width: LINE_WIDTH,
            indent_width: INDENT_WIDTH,
            quote_style: QuoteStyle::Preserve,
            trailing_commas: TrailingCommas::Multiline,
            sort_imports: false,
        }
    }
}

impl FormatSettings {
    /// Reads settings from the package containing the given source path.
    pub fn for_path(path: &Path) -> Result<Self> {
        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        Self::for_directory(directory)
    }

    /// Reads settings from the nearest package containing this directory.
    pub fn for_directory(directory: &Path) -> Result<Self> {
        let directory = absolute_directory(directory).map_err(|error| {
            settings_error(
                directory,
                &format!("could not resolve the directory: {error}"),
            )
        })?;
        for ancestor in directory.ancestors() {
            let path = ancestor.join("Aura.toml");
            let source = match fs::read_to_string(&path) {
                Ok(source) => source,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(settings_error(
                        &path,
                        &format!("could not read the manifest: {error}"),
                    ));
                }
            };
            let mut manifest: toml::Table =
                toml::from_str(source.strip_prefix('\u{feff}').unwrap_or(&source))
                    .map_err(|error| settings_error(&path, &error.to_string()))?;
            if !manifest.contains_key("package") {
                continue;
            }
            let Some(section) = manifest.remove("fmt") else {
                return Ok(Self::default());
            };
            return section
                .try_into()
                .map_err(|error: toml::de::Error| settings_error(&path, &error.to_string()));
        }
        Ok(Self::default())
    }
}

fn bounded_width<'de, const MIN: usize, const MAX: usize, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<usize, D::Error> {
    let width = usize::deserialize(deserializer)?;
    if (MIN..=MAX).contains(&width) {
        Ok(width)
    } else {
        Err(serde::de::Error::custom(format!(
            "expected a width between {MIN} and {MAX}"
        )))
    }
}

fn absolute_directory(directory: &Path) -> std::io::Result<PathBuf> {
    let directory = if directory.as_os_str().is_empty() {
        Path::new(".")
    } else {
        directory
    };
    let absolute = std::path::absolute(directory)?;
    match absolute.canonicalize() {
        Ok(directory) => Ok(directory),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(absolute),
        Err(error) => Err(error),
    }
}

fn settings_error(path: &Path, message: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU2116",
        format!(
            "could not load formatter settings from `{}`: {message}",
            path.display()
        ),
    )
}

pub(super) fn change_string_quotes(text: &mut String, preference: QuoteStyle) {
    let quote = match preference {
        QuoteStyle::Preserve => return,
        QuoteStyle::Single => '\'',
        QuoteStyle::Double => '"',
    };
    let Some(original) = text.chars().next() else {
        return;
    };
    if !matches!(original, '\'' | '"')
        || original == quote
        || text.as_bytes().starts_with(&[original as u8; 3])
    {
        return;
    }
    let mut converted = String::with_capacity(text.len());
    converted.push(quote);
    let mut body = text[1..text.len() - 1].chars();
    while let Some(ch) = body.next() {
        match ch {
            '\\' => {
                let escaped = body.next().expect("the lexer validated the string escape");
                if escaped != original {
                    converted.push('\\');
                }
                converted.push(escaped);
            }
            ch if ch == quote => {
                converted.push('\\');
                converted.push(ch);
            }
            ch => converted.push(ch),
        }
    }
    converted.push(quote);
    *text = converted;
}
