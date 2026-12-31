//! Plans conversions and carries them out.

use crate::config::{Config, Overrides};
use crate::drafts::{apply_rules, drafts_of, Draft};
use crate::error::{self, Result};
use crate::files::{NewFiles, NewTensor, Output, Target, MOST_SPACE};
use crate::floats;
use crate::gguf::{DEFAULT_ALIGNMENT, LONGEST_NAME, MOST_DIMENSIONS};
use crate::kinds::{count_numbers, shape_text, Kind};
use crate::model::{Format, Metadata, Model, Value, ValueType};
use crate::rules::{Action, RuleFile};
use crate::safetensors;
use crate::tokenizer::Tokenizer;
use std::fmt::Write;
use std::path::Path;

/// Numbers are converted in pieces of this many.
pub const PIECE: usize = 8192;

/// The options of `plan` and `convert`.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub rules: Option<String>,
    pub config: Option<String>,
    pub tokenizer: Option<String>,
    pub splitting: Option<String>,
    pub architecture: Option<String>,
    pub name: Option<String>,
    pub kind: Option<Kind>,
    pub shard: Option<u64>,
    pub alignment: Option<u64>,
}

impl Options {
    /// The first option that is there and that only GGUF files can use.
    fn only_for_gguf(&self) -> Option<&'static str> {
        [
            ("tokenizer", self.tokenizer.is_some()),
            ("pre", self.splitting.is_some()),
            ("arch", self.architecture.is_some()),
            ("name", self.name.is_some()),
            ("align", self.alignment.is_some()),
        ]
        .into_iter()
        .find(|(_, is_there)| *is_there)
        .map(|(word, _)| word)
    }
}

/// A conversion that is ready to be written.
pub struct Conversion {
    model: Model,
    drafts: Vec<Draft>,
    tensors: Vec<NewTensor>,
    files: NewFiles,
    /// How many tensors have `f16` because a block type does not fit.
    fallback: usize,
}

impl Conversion {
    pub fn plan(folder: &Path, input: &str, target: &str, options: &Options) -> Result<Self> {
        let (format, _) = Format::of(target)?;
        if format == Format::Safetensors {
            if let Some(word) = options.only_for_gguf() {
                return Err(error::plan(target, format!("{word} needs gguf")));
            }
        }
        let model = Model::open(folder, input)?;
        let config = options
            .config
            .as_ref()
            .map(|file| Config::read(folder, file))
            .transpose()?;
        let mut drafts = drafts_of(&model);
        let rules = options
            .rules
            .as_ref()
            .map(|file| RuleFile::read(folder, file))
            .transpose()?;
        if let Some(rules) = &rules {
            drafts = apply_rules(rules, drafts, config.as_ref())?;
        }

        let mut fallback = 0;
        let mut tensors = Vec::with_capacity(drafts.len());
        for draft in &drafts {
            let (kind, fell_back) = choose_kind(draft, format, options.kind)?;
            fallback += usize::from(fell_back);
            let count = count_numbers(&draft.shape)
                .ok_or_else(|| error::plan(&draft.name, "has too many numbers"))?;
            tensors.push(NewTensor {
                name: draft.name.clone(),
                kind,
                shape: draft.shape.clone(),
                bytes: kind.bytes(count),
            });
        }

        let mut metadata = match format {
            Format::Safetensors => safetensors_metadata(&model, rules.as_ref())?,
            Format::Gguf => gguf_metadata(folder, &model, config.as_ref(), options, &tensors)?,
        };
        if let Some(rules) = &rules {
            change_metadata(&mut metadata, rules)?;
        }
        let files = NewFiles::plan(Target {
            name: target,
            tensors: &tensors,
            metadata,
            alignment: options.alignment.unwrap_or(DEFAULT_ALIGNMENT),
            shard: options.shard,
        })?;
        Ok(Conversion {
            model,
            drafts,
            tensors,
            files,
            fallback,
        })
    }

    /// What `plan` prints.
    pub fn report(&self) -> String {
        let mut out = String::new();
        for file in &self.files.files {
            writeln!(out, "file {} {}", file.name, file.bytes).expect("a String takes all");
            for (tensor, draft) in self.tensors[file.tensors.clone()]
                .iter()
                .zip(&self.drafts[file.tensors.clone()])
            {
                let kind = tensor.kind.name();
                let shape = shape_text(&tensor.shape);
                writeln!(out, "  {} {kind} {shape} <- {}", tensor.name, draft.origin)
                    .expect("a String takes all");
            }
        }
        writeln!(
            out,
            "tensors={} files={} bytes={} fallback={}",
            self.tensors.len(),
            self.files.files.len(),
            self.files.bytes(),
            self.fallback
        )
        .expect("a String takes all");
        out
    }

    /// Writes the files. Gives back what `convert` prints and the size of the files.
    pub fn run(&self, folder: &Path) -> Result<(String, u64)> {
        let mut buffer = vec![0.0; MOST_SPACE / 4];
        let mut clipped = 0;
        self.files.write(folder, |place, output| {
            clipped += self.write_tensor(place, output, &mut buffer)?;
            Ok(())
        })?;
        let bytes = self.files.bytes();
        let line = format!(
            "tensors={} files={} bytes={bytes} clipped={clipped} fallback={}\n",
            self.tensors.len(),
            self.files.files.len(),
            self.fallback
        );
        Ok((line, bytes))
    }

    /// Writes the data of a tensor and gives back how many numbers were clipped.
    fn write_tensor(&self, place: usize, output: &mut Output, buffer: &mut [f32]) -> Result<u64> {
        let draft = &self.drafts[place];
        let new = &self.tensors[place];
        let source = &self.model.tensors[draft.source];
        match &draft.layout {
            Some(layout) => {
                for source in layout.sources() {
                    self.model.check_scales(&self.model.tensors[source])?;
                }
            }
            None => self.model.check_scales(source)?,
        }
        if draft.layout.is_none() && new.kind == source.kind {
            output.write(self.model.data(source))?;
            return Ok(0);
        }

        let count = count_numbers(&new.shape).expect("the plan checked the shape");
        let mut clipped = 0;
        let piece = match &draft.layout {
            Some(_) => piece_of_rows(&new.shape),
            None => PIECE,
        };
        for start in (0..count).step_by(piece) {
            let numbers = &mut buffer[..piece.min((count - start) as usize)];
            match &draft.layout {
                Some(layout) => layout.read(&self.model, &new.shape, start, numbers),
                None => self.model.read(source, start, numbers),
            }
            let bytes = output.space(new.kind.bytes(numbers.len() as u64) as usize)?;
            clipped += floats::encode(new.kind, numbers, bytes)
                .map_err(|reason| error::range(&new.name, reason.reason()))?;
        }
        Ok(clipped)
    }
}

/// How many numbers of a rearranged tensor are read at a time: whole rows if they are not
/// too long, and enough of them for columns to be read in whole cache lines.
fn piece_of_rows(shape: &[u64]) -> usize {
    const ROWS: usize = 32;
    let width = shape.last().map_or(1, |&width| (width as usize).max(1));
    if width * ROWS > MOST_SPACE / 4 {
        PIECE
    } else {
        (PIECE / width).max(ROWS) * width
    }
}

/// The type of a tensor in the new model, and whether it is a fallback.
fn choose_kind(draft: &Draft, format: Format, wanted: Option<Kind>) -> Result<(Kind, bool)> {
    let wrong = |reason: String| Err(error::plan(&draft.name, reason));
    match format {
        Format::Safetensors if draft.name == safetensors::METADATA => {
            return wrong("name is reserved".to_owned());
        }
        Format::Gguf if draft.name.len() > LONGEST_NAME => {
            return wrong("name is too long".to_owned());
        }
        Format::Gguf if draft.shape.len() > MOST_DIMENSIONS => {
            return wrong("has too many dimensions".to_owned());
        }
        _ => {}
    }
    let mut fell_back = false;
    let kind = match (draft.asked, wanted) {
        (Some(asked), _) => asked,
        (None, Some(_)) if draft.shape.len() < 2 => Kind::F32,
        (None, Some(wanted)) if !wanted.fits(&draft.shape) => {
            fell_back = true;
            Kind::F16
        }
        (None, Some(wanted)) => wanted,
        (None, None) if format == Format::Safetensors && draft.kind.is_block() => Kind::F32,
        (None, None) => draft.kind,
    };
    if format == Format::Safetensors && kind.is_block() {
        return wrong(format!("safetensors cannot hold {}", kind.name()));
    }
    if !kind.fits(&draft.shape) {
        let shape = shape_text(&draft.shape);
        return wrong(format!("shape {shape} does not fit {}", kind.name()));
    }
    Ok((kind, fell_back))
}

fn safetensors_metadata(model: &Model, rules: Option<&RuleFile>) -> Result<Metadata> {
    let mut metadata = match model.format {
        Format::Safetensors => model.metadata.clone(),
        Format::Gguf => Metadata::default(),
    };
    if metadata.get("format").is_none() {
        metadata.set("format", Value::text("pt"));
    }
    for rule in rules.iter().flat_map(|file| &file.rules) {
        if let Action::Set { key, value } = &rule.action {
            if value.item_type != ValueType::Str {
                return Err(error::plan(key, "safetensors holds only text"));
            }
        }
    }
    Ok(metadata)
}

fn gguf_metadata(
    folder: &Path,
    model: &Model,
    config: Option<&Config>,
    options: &Options,
    tensors: &[NewTensor],
) -> Result<Metadata> {
    let architecture = options.architecture.as_deref();
    let name = options.name.as_deref();
    let mut metadata = if let Some(config) = config {
        config.metadata(Overrides { architecture, name })?
    } else if model.format == Format::Gguf {
        let mut metadata = model.metadata.clone();
        for key in [
            "general.alignment",
            "general.file_type",
            "general.quantization_version",
            "split.no",
            "split.count",
            "split.tensors.count",
        ] {
            metadata.remove(key);
        }
        if let Some(architecture) = architecture {
            metadata.set("general.architecture", Value::text(architecture));
        }
        if let Some(name) = name {
            metadata.set("general.name", Value::text(name));
        }
        metadata
    } else {
        let mut metadata = Metadata::default();
        let architecture = architecture.unwrap_or("custom");
        metadata.set("general.architecture", Value::text(architecture));
        metadata.set("general.type", Value::text("model"));
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            metadata.set("general.name", Value::text(name));
        }
        metadata
    };
    if let Some(file) = &options.tokenizer {
        let tokenizer = Tokenizer::read(folder, file)?;
        tokenizer.add_keys(&mut metadata, config, options.splitting.as_deref())?;
    }
    if let Some(file_type) = most_common_kind(tensors).and_then(Kind::file_type) {
        metadata.set("general.file_type", Value::u32(file_type));
    }
    if tensors.iter().any(|tensor| tensor.kind.is_block()) {
        metadata.set("general.quantization_version", Value::u32(2));
    }
    if let Some(alignment) = options.alignment {
        metadata.set("general.alignment", Value::u32(alignment as u32));
    }
    Ok(metadata)
}

/// The type that most numbers have, if there are any.
fn most_common_kind(tensors: &[NewTensor]) -> Option<Kind> {
    let mut best = None;
    let mut most = 0;
    for kind in Kind::ALL {
        let (numbers, bytes) = kind.unit();
        let own = tensors.iter().filter(|tensor| tensor.kind == kind);
        let count: u64 = own.map(|t| t.bytes / bytes as u64 * numbers as u64).sum();
        if count > most {
            most = count;
            best = Some(kind);
        }
    }
    best
}

/// Applies the rules `set` and `unset`.
fn change_metadata(metadata: &mut Metadata, rules: &RuleFile) -> Result<()> {
    let check = |key: &str| {
        if key == "general.alignment" || key.starts_with("split.") {
            Err(error::plan(key, "key is reserved"))
        } else {
            Ok(())
        }
    };
    for rule in &rules.rules {
        match &rule.action {
            Action::Set { key, value } => {
                check(key)?;
                metadata.set(key, value.clone());
            }
            Action::Unset(key) => {
                check(key)?;
                metadata.remove(key);
            }
            _ => {}
        }
    }
    Ok(())
}
