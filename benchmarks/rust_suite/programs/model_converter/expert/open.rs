//! Opens models, also those that are divided over several files.

use crate::error::{self, Result};
use crate::gguf;
use crate::json::Json;
use crate::model::{read_text, Format, Input, Metadata, Model};
use crate::safetensors;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

pub const INDEX_ENDING: &str = ".safetensors.index.json";

impl Model {
    pub fn open(folder: &Path, name: &str) -> Result<Model> {
        if name.ends_with(INDEX_ENDING) {
            return open_index(folder, name);
        }
        let (format, _) = Format::of(name)?;
        let mut model = Model::empty(format);
        model.metadata = model.add_file(folder, name)?;
        if format == Format::Gguf {
            open_rest(folder, name, &mut model)?;
        }
        Ok(model)
    }

    fn empty(format: Format) -> Model {
        Model {
            format,
            files: Vec::new(),
            tensors: Vec::new(),
            metadata: Metadata::default(),
        }
    }

    /// Opens and checks a file, adds its tensors and gives back its metadata.
    fn add_file(&mut self, folder: &Path, name: &str) -> Result<Metadata> {
        let input = Input::open(folder, name)?;
        let place = self.files.len();
        let (tensors, metadata) = match self.format {
            Format::Safetensors => safetensors::read(&input, place)?,
            Format::Gguf => gguf::read(&input, place)?,
        };
        self.files.push(input);
        self.tensors.extend(tensors);
        Ok(metadata)
    }
}

/// The tensors of an index with their files, in order.
fn read_index(text: &str) -> Option<Vec<(String, String)>> {
    let index = Json::parse(text)?;
    index
        .get("weight_map")?
        .as_object()?
        .iter()
        .map(|(tensor, file)| {
            let file = file.as_text().filter(|file| !file.contains('/'))?;
            Some((tensor.clone(), file.to_owned()))
        })
        .collect()
}

fn open_index(folder: &Path, name: &str) -> Result<Model> {
    let text = read_text(folder, name)?;
    let listed = read_index(&text).ok_or_else(|| error::corrupt(name, "bad index"))?;
    let files: BTreeSet<&str> = listed.iter().map(|(_, file)| file.as_str()).collect();
    let places: HashMap<&str, &str> = listed
        .iter()
        .map(|(tensor, file)| (tensor.as_str(), file.as_str()))
        .collect();
    let parent = &name[..name.rfind('/').map_or(0, |at| at + 1)];

    let mut model = Model::empty(Format::Safetensors);
    let mut found = HashSet::new();
    for file in files {
        let known = model.tensors.len();
        let metadata = model.add_file(folder, &format!("{parent}{file}"))?;
        if model.files.len() == 1 {
            model.metadata = metadata;
        }
        for tensor in &model.tensors[known..] {
            if places.get(tensor.name.as_str()) != Some(&file) {
                let reason = format!("tensor {} is not listed in {file}", tensor.name);
                return Err(error::corrupt(name, reason));
            }
            found.insert(tensor.name.clone());
        }
    }
    match listed.iter().find(|(tensor, _)| !found.contains(tensor)) {
        Some((tensor, _)) => Err(error::corrupt(name, format!("no tensor {tensor}"))),
        None => Ok(model),
    }
}

/// The name of one of several files, whose number starts at 1.
pub fn part_name(stem: &str, number: usize, count: usize, format: Format) -> String {
    format!("{stem}-{number:05}-of-{count:05}.{}", format.name())
}

/// Opens the files after the first of a GGUF model.
fn open_rest(folder: &Path, name: &str, model: &mut Model) -> Result<()> {
    let number = |metadata: &Metadata, key: &str| metadata.get(key)?.as_count();
    let bad_split = |file: &str| error::corrupt(file, "bad split");
    let count = match number(&model.metadata, "split.count") {
        None | Some(1) => return Ok(()),
        Some(0) => return Err(bad_split(name)),
        Some(count) => count,
    };
    let stem = name
        .strip_suffix(&format!("-00001-of-{count:05}.gguf"))
        .filter(|_| number(&model.metadata, "split.no") == Some(0))
        .ok_or_else(|| bad_split(name))?;

    let mut names: HashSet<String> = model.tensors.iter().map(|t| t.name.clone()).collect();
    for place in 1..count {
        let file = part_name(stem, place as usize + 1, count as usize, Format::Gguf);
        let known = model.tensors.len();
        let metadata = model.add_file(folder, &file)?;
        if number(&metadata, "split.no") != Some(place)
            || number(&metadata, "split.count") != Some(count)
        {
            return Err(bad_split(&file));
        }
        for tensor in &model.tensors[known..] {
            if !names.insert(tensor.name.clone()) {
                let reason = format!("repeated tensor {}", tensor.name);
                return Err(error::corrupt(&file, reason));
            }
        }
    }
    if number(&model.metadata, "split.tensors.count") != Some(model.tensors.len() as u64) {
        return Err(bad_split(name));
    }
    Ok(())
}
