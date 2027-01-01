//! The settings of a model, which its weight file holds as text.

use std::collections::BTreeMap;

use crate::fault::{Fault, Result};
use crate::json;

const LARGEST: usize = 1_000_000;

#[derive(Clone, Debug)]
pub struct Config {
    pub name: String,
    pub vocab: usize,
    pub dim: usize,
    pub layers: usize,
    pub heads: usize,
    pub kv_heads: usize,
    pub hidden: usize,
    pub context: usize,
    pub rope_base: f64,
    pub norm_eps: f64,
}

impl Config {
    pub fn from_metadata(metadata: &BTreeMap<String, String>) -> Result<Self> {
        let text = |name: &str| metadata.get(name).map(String::as_str).ok_or(Fault::Config);
        let size = |name: &str| {
            let text = text(name)?;
            let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            text.parse().ok().filter(|_| digits).ok_or(Fault::Config)
        };
        let real = |name: &str| {
            json::parse_number(text(name)?)
                .map(|number| number.float)
                .ok_or(Fault::Config)
        };
        let config = Self {
            name: text("name")?.to_owned(),
            vocab: size("vocab")?,
            dim: size("dim")?,
            layers: size("layers")?,
            heads: size("heads")?,
            kv_heads: size("kv_heads")?,
            hidden: size("hidden")?,
            context: size("context")?,
            rope_base: real("rope_base")?,
            norm_eps: real("norm_eps")?,
        };
        config.check()?;
        Ok(config)
    }

    pub fn check(&self) -> Result<()> {
        let sizes = self.sizes().map(|(_, size)| size);
        let good = !self.name.is_empty()
            && sizes.iter().all(|size| (1..=LARGEST).contains(size))
            && self.dim.is_multiple_of(self.heads)
            && self.heads.is_multiple_of(self.kv_heads)
            && self.head_size().is_multiple_of(2)
            && self.rope_base > 0.0
            && self.norm_eps > 0.0;
        if good {
            Ok(())
        } else {
            Err(Fault::Config)
        }
    }

    pub fn sizes(&self) -> [(&'static str, usize); 7] {
        [
            ("vocab", self.vocab),
            ("dim", self.dim),
            ("layers", self.layers),
            ("heads", self.heads),
            ("kv_heads", self.kv_heads),
            ("hidden", self.hidden),
            ("context", self.context),
        ]
    }

    pub fn head_size(&self) -> usize {
        self.dim / self.heads
    }

    /// The width of the keys, and of the values, of one position.
    pub fn kv_dim(&self) -> usize {
        self.kv_heads * self.head_size()
    }
}

/// How the numbers of a tensor are made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Norm,
    /// Numbers that are divided by two this many times.
    Shifted(i32),
    Head,
}

pub struct TensorPlan {
    pub name: String,
    pub shape: Vec<usize>,
    pub kind: Kind,
}

/// The tensors that a model has, in the order in which they are made.
pub fn tensor_plans(config: &Config) -> Vec<TensorPlan> {
    let (dim, hidden, kv) = (config.dim, config.hidden, config.kv_dim());
    let mut plans = Vec::new();
    let mut add = |name: String, shape: &[usize], kind| {
        plans.push(TensorPlan {
            name,
            shape: shape.to_vec(),
            kind,
        });
    };
    let by_dim = Kind::Shifted(shift(dim));
    add(
        "model.embed_tokens.weight".into(),
        &[config.vocab, dim],
        Kind::Shifted(0),
    );
    for layer in 0..config.layers {
        let name = |rest: &str| format!("model.layers.{layer}.{rest}.weight");
        add(name("input_layernorm"), &[dim], Kind::Norm);
        add(name("self_attn.q_proj"), &[dim, dim], by_dim);
        add(name("self_attn.k_proj"), &[kv, dim], by_dim);
        add(name("self_attn.v_proj"), &[kv, dim], by_dim);
        add(name("self_attn.o_proj"), &[dim, dim], by_dim);
        add(name("post_attention_layernorm"), &[dim], Kind::Norm);
        add(name("mlp.gate_proj"), &[hidden, dim], by_dim);
        add(name("mlp.up_proj"), &[hidden, dim], by_dim);
        add(
            name("mlp.down_proj"),
            &[dim, hidden],
            Kind::Shifted(shift(hidden)),
        );
    }
    add("model.norm.weight".into(), &[dim], Kind::Norm);
    add("lm_head.weight".into(), &[config.vocab, dim], Kind::Head);
    plans
}

/// The smallest `s` with `4^s * 4 >= n`.
pub fn shift(n: usize) -> i32 {
    (0..)
        .find(|&s| 4usize.pow(s as u32 + 1) >= n)
        .expect("n is small")
}
