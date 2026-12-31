//! The command `make`: a small Llama in the layout of Hugging Face.

use crate::convert::PIECE;
use crate::error::{self, Result};
use crate::files::{NewFiles, NewTensor, Target};
use crate::floats;
use crate::kinds::{Kind, BLOCK};
use crate::model::{path_in, Format, Metadata, Value};
use std::fmt::Write;
use std::path::Path;

pub const MOST_LAYERS: u64 = 1000;
pub const MOST_WIDTH: u64 = 16384;
pub const LARGEST_SEED: u64 = 2_147_483_647;

/// Whether a model can have these sizes.
pub fn is_size(layers: u64, width: u64) -> bool {
    (1..=MOST_LAYERS).contains(&layers)
        && (32..=MOST_WIDTH).contains(&width)
        && width.is_multiple_of(32)
}

#[derive(Debug, Clone)]
pub struct Recipe {
    pub file: String,
    pub layers: u64,
    pub width: u64,
    pub seed: u64,
    pub kind: Kind,
    pub shard: Option<u64>,
}

/// The generator MINSTD, and the numbers of a tensor that come from it.
struct Numbers {
    state: u64,
}

impl Numbers {
    fn new(seed: u64, stream: u64) -> Numbers {
        Numbers {
            state: (seed * 7919 + stream * 104_729) % 2_147_483_646 + 1,
        }
    }

    fn draw(&mut self) -> i64 {
        self.state = self.state * 48271 % 2_147_483_647;
        self.state as i64
    }

    /// Fills whole runs of numbers, each with a spread of its own.
    fn fill(&mut self, numbers: &mut [f32]) {
        for run in numbers.chunks_mut(BLOCK) {
            let spread = 1 + self.draw() % 40;
            for number in run {
                let r = self.draw();
                let noise = r % 1024 + r / 1024 % 1024 + r / 1_048_576 % 1024 - 1534;
                *number = (noise * spread) as f32 / 262_144.0;
            }
        }
    }
}

impl Recipe {
    fn tensors(&self) -> Vec<NewTensor> {
        let width = self.width;
        let mut tensors = Vec::new();
        let mut add = |name: String, shape: &[u64]| {
            tensors.push(NewTensor {
                name,
                kind: self.kind,
                shape: shape.to_vec(),
                bytes: self.kind.bytes(shape.iter().product()),
            });
        };
        add("model.embed_tokens.weight".to_owned(), &[4 * width, width]);
        for layer in 0..self.layers {
            for (part, shape) in [
                ("self_attn.q_proj", &[width, width][..]),
                ("self_attn.k_proj", &[width / 2, width]),
                ("self_attn.v_proj", &[width / 2, width]),
                ("self_attn.o_proj", &[width, width]),
                ("mlp.gate_proj", &[3 * width, width]),
                ("mlp.up_proj", &[3 * width, width]),
                ("mlp.down_proj", &[width, 3 * width]),
                ("input_layernorm", &[width]),
                ("post_attention_layernorm", &[width]),
            ] {
                add(format!("model.layers.{layer}.{part}.weight"), shape);
            }
        }
        add("model.norm.weight".to_owned(), &[width]);
        add("lm_head.weight".to_owned(), &[4 * width, width]);
        tensors
    }

    /// Writes the model and the files beside it. Gives back the line that `make` prints
    /// and the size of the weight files.
    pub fn make(&self, folder: &Path) -> Result<(String, u64)> {
        if !matches!(Format::of(&self.file), Ok((Format::Safetensors, _))) {
            let file = &self.file;
            return Err(error::unsupported(format!("{file}: unknown format")));
        }
        let parent = &self.file[..self.file.rfind('/').map_or(0, |at| at + 1)];
        std::fs::create_dir_all(path_in(folder, parent)).map_err(|_| error::io(parent))?;

        let tensors = self.tensors();
        let mut metadata = Metadata::default();
        metadata.set("format", Value::text("pt"));
        let files = NewFiles::plan(Target {
            name: &self.file,
            tensors: &tensors,
            metadata,
            alignment: 1,
            shard: self.shard,
        })?;
        let mut numbers = vec![0.0; PIECE];
        let mut bytes = Vec::with_capacity(4 * PIECE);
        files.write(folder, |place, output| {
            let mut source = Numbers::new(self.seed, place as u64);
            let count: u64 = tensors[place].shape.iter().product();
            for start in (0..count).step_by(PIECE) {
                let numbers = &mut numbers[..PIECE.min((count - start) as usize)];
                source.fill(numbers);
                bytes.clear();
                floats::encode(self.kind, numbers, &mut bytes)
                    .map_err(|reason| error::range(&tensors[place].name, reason.reason()))?;
                output.write(&bytes)?;
            }
            Ok(())
        })?;
        for (name, text) in [
            ("config.json", self.config()),
            ("tokenizer.json", self.tokenizer()),
            ("tokenizer_config.json", SETTINGS.to_owned()),
        ] {
            let name = format!("{parent}{name}");
            std::fs::write(path_in(folder, &name), text).map_err(|_| error::io(&name))?;
        }
        let bytes = files.bytes();
        let (tensors, files) = (tensors.len(), files.files.len());
        Ok((
            format!("tensors={tensors} files={files} bytes={bytes}\n"),
            bytes,
        ))
    }

    fn config(&self) -> String {
        let Recipe { layers, width, .. } = self;
        format!(
            r#"{{
  "architectures": [
    "LlamaForCausalLM"
  ],
  "model_type": "llama",
  "hidden_size": {width},
  "intermediate_size": {},
  "kv_size": {},
  "max_position_embeddings": 2048,
  "num_attention_heads": 4,
  "num_hidden_layers": {layers},
  "num_key_value_heads": 2,
  "vocab_size": {},
  "bos_token_id": 1,
  "eos_token_id": 2,
  "rms_norm_eps": 1e-05,
  "rope_theta": 10000.0
}}
"#,
            3 * width,
            width / 2,
            4 * width
        )
    }

    fn tokenizer(&self) -> String {
        let mut tokens: Vec<String> = SPECIAL.map(str::to_owned).to_vec();
        let words = 4 * self.width - 8 - SPECIAL.len() as u64;
        tokens.extend((0..words).map(word));

        let mut text = String::from("{\n  \"added_tokens\": [\n");
        for (id, token) in SPECIAL.iter().enumerate() {
            let comma = if id + 1 < SPECIAL.len() { "," } else { "" };
            writeln!(
                text,
                "    {{\"id\": {id}, \"content\": \"{token}\", \"special\": true}}{comma}"
            )
            .expect("a String takes all");
        }
        text.push_str("  ],\n  \"model\": {\n    \"type\": \"BPE\",\n    \"vocab\": {\n");
        for (id, token) in tokens.iter().enumerate() {
            let comma = if id + 1 < tokens.len() { "," } else { "" };
            writeln!(text, "      \"{token}\": {id}{comma}").expect("a String takes all");
        }
        text.push_str("    },\n    \"merges\": [\n");
        let merges: Vec<String> = tokens
            .windows(2)
            .skip(3)
            .step_by(4)
            .map(|pair| format!("      \"{} {}\"", pair[0], pair[1]))
            .collect();
        text.push_str(&merges.join(",\n"));
        text.push_str("\n    ]\n  }\n}\n");
        text
    }
}

const SPECIAL: [&str; 3] = ["<unk>", "<s>", "</s>"];

const SETTINGS: &str = r#"{
  "add_bos_token": true,
  "add_eos_token": false,
  "bos_token": "<s>",
  "eos_token": {"content": "</s>", "special": true},
  "unk_token": "<unk>",
  "chat_template": "{% for message in messages %}{{ message['content'] }}{% endfor %}"
}
"#;

/// The digits of a number in base 26 as letters, the lowest first.
fn word(number: u64) -> String {
    let mut word = String::new();
    if number.is_multiple_of(3) {
        word.push('Ġ');
    }
    let mut rest = number;
    loop {
        word.push(char::from(b'a' + (rest % 26) as u8));
        rest /= 26;
        if rest == 0 {
            return word;
        }
    }
}
