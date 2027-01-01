//! The parameters of a model: their names, shapes and places in one long array, and their
//! first values.

use std::f64::consts::PI;
use std::ops::Range;

use crate::config::{Activation, Config};
use crate::network::Turned;
use crate::random::Rng;
use crate::simd::{level, Level};

/// What a parameter starts as.
#[derive(Debug, Clone, Copy)]
enum Start {
    Zeros,
    Ones,
    /// Normal numbers with this deviation.
    Normal(f64),
}

/// The name and the shape of a parameter, and where its numbers are.
#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub shape: Vec<usize>,
    pub place: Range<usize>,
    start: Start,
}

/// The parameters of a configuration, in their order.
pub fn parameters(config: &Config, vocabulary: usize) -> Vec<Parameter> {
    let (width, hidden, scale) = (config.width, config.hidden, config.scale);
    let small = scale / (2.0 * config.layers as f64).sqrt();
    let mut found = Vec::new();
    let mut end = 0;
    let mut add = |name: String, shape: &[usize], start| {
        let place = end..end + shape.iter().product::<usize>();
        end = place.end;
        found.push(Parameter {
            name,
            shape: shape.to_vec(),
            place,
            start,
        });
    };
    add(
        "embed.tokens.weight".into(),
        &[vocabulary, width],
        Start::Normal(scale),
    );
    add(
        "embed.positions.weight".into(),
        &[config.context, width],
        Start::Normal(scale),
    );
    for i in 0..config.layers {
        for (norm, layer, [(inputs, middle), (inner, outputs)]) in [
            ("norm1", "attention", [(width, 3 * width), (width, width)]),
            ("norm2", "feed", [(width, hidden), (hidden, width)]),
        ] {
            add(format!("blocks.{i}.{norm}.weight"), &[width], Start::Ones);
            add(format!("blocks.{i}.{norm}.bias"), &[width], Start::Zeros);
            add(
                format!("blocks.{i}.{layer}.input.weight"),
                &[inputs, middle],
                Start::Normal(scale),
            );
            add(
                format!("blocks.{i}.{layer}.input.bias"),
                &[middle],
                Start::Zeros,
            );
            add(
                format!("blocks.{i}.{layer}.output.weight"),
                &[inner, outputs],
                Start::Normal(small),
            );
            add(
                format!("blocks.{i}.{layer}.output.bias"),
                &[outputs],
                Start::Zeros,
            );
        }
    }
    add("norm.weight".into(), &[width], Start::Ones);
    add("norm.bias".into(), &[width], Start::Zeros);
    if !config.tied {
        add(
            "head.weight".into(),
            &[vocabulary, width],
            Start::Normal(scale),
        );
    }
    found
}

/// The sizes that the arithmetic needs.
#[derive(Debug, Clone, Copy)]
pub struct Sizes {
    pub vocabulary: usize,
    pub width: usize,
    pub heads: usize,
    pub layers: usize,
    pub context: usize,
    pub hidden: usize,
    pub tied: bool,
    pub activation: Activation,
    pub dropout: f64,
}

pub struct Model {
    pub level: Level,
    pub sizes: Sizes,
    pub parameters: Vec<Parameter>,
    pub values: Vec<f32>,
    /// The transposes of some weights, which must be made again when `values` change.
    pub turned: Turned,
    /// The generator that drops numbers while the model trains.
    pub dropping: Rng,
}

impl Model {
    /// A model whose numbers are still 0.
    pub fn empty(config: &Config, vocabulary: usize) -> Model {
        let parameters = parameters(config, vocabulary);
        let count = parameters.last().map_or(0, |last| last.place.end);
        Model {
            level: level(),
            sizes: Sizes {
                vocabulary,
                width: config.width,
                heads: config.heads,
                layers: config.layers,
                context: config.context,
                hidden: config.hidden,
                tied: config.tied,
                activation: config.activation,
                dropout: config.dropout,
            },
            parameters,
            values: vec![0.0; count],
            turned: Turned::default(),
            dropping: Rng::stream(config.model_seed, 4, 0),
        }
    }

    /// A model with its first values.
    pub fn new(config: &Config, vocabulary: usize) -> Model {
        let mut model = Model::empty(config, vocabulary);
        model.start(config.model_seed);
        model
    }

    /// Gives the parameters their first values.
    pub fn start(&mut self, seed: u64) {
        let mut rng = Rng::stream(seed, 3, 0);
        for parameter in &self.parameters {
            let values = &mut self.values[parameter.place.clone()];
            match parameter.start {
                Start::Zeros => values.fill(0.0),
                Start::Ones => values.fill(1.0),
                Start::Normal(scale) => values.fill_with(|| (normal(&mut rng) * scale) as f32),
            }
        }
        self.turned.renew(self.level, &self.sizes, &self.values);
    }
}

fn normal(rng: &mut Rng) -> f64 {
    let a = rng.unit();
    let b = rng.unit();
    (-2.0 * a.ln()).sqrt() * (2.0 * PI * b).cos()
}
