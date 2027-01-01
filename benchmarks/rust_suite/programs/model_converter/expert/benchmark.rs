//! The benchmark: a script that makes a model and converts, checks and compares it.

use crate::model::path_in;
use crate::session::Session;
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;

const TO_GGUF: &str = r#"# Hugging Face to GGUF.
rename "model.embed_tokens.weight" to "token_embd.weight"
rename "model.norm.weight" to "output_norm.weight"
rename "lm_head.weight" to "output.weight"
rotary "model.layers.{n:d}.self_attn.q_proj.weight" heads config "num_attention_heads"
rotary "model.layers.{n:d}.self_attn.k_proj.weight" heads config "num_key_value_heads"
rename "model.layers.{n:d}.self_attn.{part}_proj.weight" to "blk.{n}.attn_{part}.weight"
rename "blk.{n:d}.attn_o.weight" to "blk.{n}.attn_output.weight"
rename "model.layers.{n:d}.mlp.{part}_proj.weight" to "blk.{n}.ffn_{part}.weight"
rename "model.layers.{n:d}.input_layernorm.weight" to "blk.{n}.attn_norm.weight"
rename "model.layers.{n:d}.post_attention_layernorm.weight" to "blk.{n}.ffn_norm.weight"
maybe drop "*.rotary_emb.inv_freq"
set "general.author" str "model_converter"
"#;

const TO_HF: &str = r#"# GGUF to Hugging Face.
rotary "blk.{n:d}.attn_q.weight" heads config "num_attention_heads" undo
rotary "blk.{n:d}.attn_k.weight" heads config "num_key_value_heads" undo
rename "blk.{n:d}.attn_norm.weight" to "model.layers.{n}.input_layernorm.weight"
rename "blk.{n:d}.ffn_norm.weight" to "model.layers.{n}.post_attention_layernorm.weight"
rename "blk.{n:d}.attn_output.weight" to "blk.{n}.attn_o.weight"
rename "blk.{n:d}.attn_{part}.weight" to "model.layers.{n}.self_attn.{part}_proj.weight"
rename "blk.{n:d}.ffn_{part}.weight" to "model.layers.{n}.mlp.{part}_proj.weight"
rename "token_embd.weight" to "model.embed_tokens.weight"
rename "output_norm.weight" to "model.norm.weight"
rename "output.weight" to "lm_head.weight"
type "*" f32
"#;

const FUSE: &str = r#"# Fused weights.
join "model.layers.{n:d}.self_attn.q_proj.weight", "model.layers.{n}.self_attn.k_proj.weight", "model.layers.{n}.self_attn.v_proj.weight" axis 0 into "h.{n}.attn.weight"
transpose "h.{n:d}.attn.weight"
stack "model.layers.{n:d}.input_layernorm.weight" by n into "norms.input"
transpose "model.layers.{n:d}.mlp.down_proj.weight" order 1, 0
split "model.embed_tokens.weight" axis 1 into "embed.left", "embed.right"
"#;

const SEPARATE: &str = r#"# Separate weights.
transpose "h.{n:d}.attn.weight"
split "h.{n:d}.attn.weight" axis 0 into "model.layers.{n}.self_attn.q_proj.weight" size config "hidden_size", "model.layers.{n}.self_attn.k_proj.weight" size config "kv_size", "model.layers.{n}.self_attn.v_proj.weight" size config "kv_size"
unstack "norms.input" into "model.layers.{index}.input_layernorm.weight"
transpose "model.layers.{n:d}.mlp.down_proj.weight"
join "embed.left", "embed.right" axis 1 into "model.embed_tokens.weight"
"#;

/// The files that the script seals, in this order.
const SEALED: [&str; 8] = [
    "hf/model.safetensors.index.json",
    "half.gguf",
    "q8.gguf",
    "q4.gguf",
    "brain.safetensors.index.json",
    "back.safetensors",
    "fused.safetensors",
    "separate.safetensors",
];

fn script(layers: u64, width: u64) -> String {
    let shard = (12 * layers + 8) * width * width * 4 / 3;
    let half = shard / 2;
    format!(
        r#"make "hf/model.safetensors" layers {layers} width {width} seed 77 shard {shard}
plan "hf/model.safetensors.index.json" to "half.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type f16
convert "hf/model.safetensors.index.json" to "half.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type f16
keys "half.gguf"
convert "half.gguf" to "q8.gguf" type q8_0
convert "hf/model.safetensors.index.json" to "q4.gguf" rules "to_gguf.rules" config "hf/config.json" tokenizer "hf/tokenizer.json" pre "llama-bpe" type q4_0 align 64
convert "half.gguf" to "brain.safetensors" type bf16 shard {half}
convert "q8.gguf" to "back.safetensors" rules "to_hf.rules" config "hf/config.json"
convert "hf/model.safetensors.index.json" to "fused.safetensors" rules "fuse.rules"
convert "fused.safetensors" to "separate.safetensors" rules "separate.rules" config "hf/config.json"
seal "hf/model.safetensors.index.json"
seal "half.gguf"
seal "q8.gguf"
seal "q4.gguf"
seal "brain.safetensors.index.json"
seal "back.safetensors"
seal "fused.safetensors"
seal "separate.safetensors"
list "q4.gguf"
stats "hf/model.safetensors.index.json"
stats "q8.gguf" against "half.gguf"
stats "q4.gguf" like "blk.*" against "half.gguf"
diff "brain.safetensors.index.json" "half.gguf" within 0.0005
diff "back.safetensors" "hf/model.safetensors.index.json" within 0.004
diff "separate.safetensors" "hf/model.safetensors.index.json"
check "q8.gguf"
"#
    )
}

/// A 64-bit FNV-1a hash of everything that is written to it.
struct Fnv(u64);

impl Write for Fnv {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Runs the benchmark in a folder and gives back its line.
pub fn run(layers: u64, width: u64, folder: &Path) -> Result<String, Box<dyn Error>> {
    for (name, text) in [
        ("to_gguf.rules", TO_GGUF),
        ("to_hf.rules", TO_HF),
        ("fuse.rules", FUSE),
        ("separate.rules", SEPARATE),
    ] {
        std::fs::write(path_in(folder, name), text)?;
    }
    let mut session = Session::new(folder);
    let mut hash = Fnv(14_695_981_039_346_656_037);
    session.run(&script(layers, width), &mut hash)?;

    let mut files = crc32fast::Hasher::new();
    for name in SEALED {
        files.update(&std::fs::read(path_in(folder, &format!("{name}.sums")))?);
    }
    Ok(format!(
        "model_converter layers={layers} width={width} tensors={} bytes={} files={:08x} checksum={:016x}",
        9 * layers + 3,
        session.written,
        files.finalize(),
        hash.0
    ))
}
