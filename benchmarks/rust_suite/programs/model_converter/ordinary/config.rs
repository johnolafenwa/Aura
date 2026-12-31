//! The config of a model, and the GGUF keys that are made of it.

use crate::error::{self, Result};
use crate::json::Json;
use crate::model::{read_text, Metadata, Value};
use std::path::Path;

pub struct Config {
    json: Json,
}

/// The options that replace values of a config.
#[derive(Debug, Clone, Copy, Default)]
pub struct Overrides<'a> {
    pub architecture: Option<&'a str>,
    pub name: Option<&'a str>,
}

impl Config {
    pub fn read(folder: &Path, file: &str) -> Result<Config> {
        let json = Json::parse(&read_text(folder, file)?)
            .filter(|json| json.as_object().is_some())
            .ok_or_else(|| error::corrupt(file, "bad json"))?;
        Ok(Config { json })
    }

    /// The value of a key. One that is `null` counts as missing.
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.json.get(key).filter(|value| **value != Json::Null)
    }

    /// An integer that is not negative.
    pub fn count(&self, key: &str) -> Option<u64> {
        self.get(key)?.as_integer()?.try_into().ok()
    }

    /// A key that may be missing, but not have another type.
    fn optional_count(&self, key: &str) -> Result<Option<u64>> {
        match self.get(key) {
            None => Ok(None),
            Some(_) => self.needed_count(key).map(Some),
        }
    }

    fn needed_count(&self, key: &str) -> Result<u64> {
        self.count(key).ok_or_else(|| error::config(key))
    }

    fn optional_real(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(_) => self.needed_real(key).map(Some),
        }
    }

    fn needed_real(&self, key: &str) -> Result<f64> {
        self.get(key)
            .and_then(Json::as_real)
            .ok_or_else(|| error::config(key))
    }

    fn optional_text(&self, key: &str) -> Result<Option<&str>> {
        match self.get(key) {
            None => Ok(None),
            Some(value) => value.as_text().map(Some).ok_or_else(|| error::config(key)),
        }
    }

    /// The keys that describe the model.
    pub fn metadata(&self, overrides: Overrides) -> Result<Metadata> {
        let model_type = self
            .get("model_type")
            .and_then(Json::as_text)
            .ok_or_else(|| error::config("model_type"))?;
        let family = match model_type {
            "llama" | "mistral" | "mixtral" => "llama",
            "qwen2" | "gpt2" => model_type,
            other => return Err(error::unsupported(format!("model type {other}"))),
        };
        let own_name = self.optional_text("_name_or_path")?;
        let architecture = overrides.architecture.unwrap_or(family);

        let mut keys = Keys {
            architecture,
            metadata: Metadata::default(),
        };
        keys.metadata
            .set("general.architecture", Value::text(architecture));
        keys.metadata.set("general.type", Value::text("model"));
        if let Some(name) = overrides.name.or(own_name).filter(|name| !name.is_empty()) {
            keys.metadata.set("general.name", Value::text(name));
        }
        if family == "gpt2" {
            self.gpt2_keys(&mut keys)?;
        } else {
            self.llama_keys(&mut keys, family == "llama")?;
        }
        Ok(keys.metadata)
    }

    fn llama_keys(&self, keys: &mut Keys, is_llama: bool) -> Result<()> {
        keys.count("block_count", self.needed_count("num_hidden_layers")?)?;
        let context = self.needed_count("max_position_embeddings")?;
        keys.count("context_length", context)?;
        let width = self.needed_count("hidden_size")?;
        keys.count("embedding_length", width)?;
        let inner = self.needed_count("intermediate_size")?;
        keys.count("feed_forward_length", inner)?;
        let heads = self.needed_count("num_attention_heads")?;
        keys.count("attention.head_count", heads)?;
        let kv_heads = self.optional_count("num_key_value_heads")?;
        keys.count("attention.head_count_kv", kv_heads.unwrap_or(heads))?;
        if let Some(base) = self.optional_real("rope_theta")? {
            keys.real("rope.freq_base", base);
        }
        let epsilon = self.needed_real("rms_norm_eps")?;
        keys.real("attention.layer_norm_rms_epsilon", epsilon);
        if let Some(experts) = self.optional_count("num_local_experts")? {
            keys.count("expert_count", experts)?;
        }
        if let Some(used) = self.optional_count("num_experts_per_tok")? {
            keys.count("expert_used_count", used)?;
        }
        keys.count("vocab_size", self.needed_count("vocab_size")?)?;
        if is_llama {
            let dimensions = match self.optional_count("head_dim")? {
                Some(dimensions) => dimensions,
                None => width
                    .checked_div(heads)
                    .ok_or_else(|| error::config("num_attention_heads"))?,
            };
            keys.count("rope.dimension_count", dimensions)?;
        }
        if let Some(scaling) = self.get("rope_scaling") {
            let kind = scaling
                .get("rope_type")
                .or_else(|| scaling.get("type"))
                .and_then(Json::as_text);
            let factor = scaling.get("factor").and_then(Json::as_real);
            let (Some(kind), Some(factor)) = (kind, factor) else {
                return Err(error::config("rope_scaling"));
            };
            if kind != "linear" {
                return Err(error::unsupported(format!("rope scaling {kind}")));
            }
            keys.set("rope.scaling.type", Value::text(kind));
            keys.real("rope.scaling.factor", factor);
        }
        Ok(())
    }

    fn gpt2_keys(&self, keys: &mut Keys) -> Result<()> {
        keys.count("block_count", self.needed_count("n_layer")?)?;
        keys.count("context_length", self.needed_count("n_positions")?)?;
        let width = self.needed_count("n_embd")?;
        keys.count("embedding_length", width)?;
        let inner = self.optional_count("n_inner")?;
        keys.count("feed_forward_length", inner.unwrap_or(4 * width))?;
        keys.count("attention.head_count", self.needed_count("n_head")?)?;
        let epsilon = self.needed_real("layer_norm_epsilon")?;
        keys.real("attention.layer_norm_epsilon", epsilon);
        Ok(())
    }
}

/// The keys that start with the architecture.
struct Keys<'a> {
    architecture: &'a str,
    metadata: Metadata,
}

impl Keys<'_> {
    fn set(&mut self, key: &str, value: Value) {
        self.metadata
            .set(&format!("{}.{key}", self.architecture), value);
    }

    fn count(&mut self, key: &str, count: u64) -> Result<()> {
        let count = u32::try_from(count).map_err(|_| error::config(key))?;
        self.set(key, Value::u32(count));
        Ok(())
    }

    fn real(&mut self, key: &str, real: f64) {
        self.set(key, Value::f32(real));
    }
}
