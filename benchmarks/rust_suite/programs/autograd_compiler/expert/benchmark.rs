//! The benchmark: compiles, optimizes and trains generated programs and three models.

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::Path;

use crate::check::compile;
use crate::gradient::differentiate;
use crate::graph::{Graph, NodeId};
use crate::lower::lower;
use crate::machine::Machine;
use crate::numbers::{fill, fixed, Random};
use crate::passes::optimize;
use crate::text::Text;
use crate::typed::Program;

const VALID: &str = "the programs of the benchmark are valid";

const LINES: [&str; 8] = [
    "h = tanh(h @ w) @ u + b;",
    "h = h * 1.0 + 0.0 * x;",
    "h = permute(permute(h, width, batch) * 2.0, batch, width) / 2.0;",
    "for i in 0..steps { h = h + s[steps = i] * 0.1; }",
    "h = h + relu(h + b) * 0.5 - relu(b + h) * 0.25;",
    "let p<j> = softmax(h, width); h = h + p<j> * mean(h, width);",
    "h = tanh(exp(log(abs(h) + 1.0)) * (3.0 - 2.0) - (1.0 + 1.0));",
    "h = reshape(reshape(h, [width, batch]), [batch, width]) - max(h, -h) * 0.125;",
];

struct Model {
    name: &'static str,
    source: &'static str,
    /// The inputs start between `-limit` and `limit`.
    limit: f64,
    rate: f32,
    /// Fills the first two inputs.
    fill_batch: fn(&mut Random, &mut [f32], &mut [f32]),
}

const MODELS: [Model; 3] = [
    Model {
        name: "mlp",
        source: include_str!("models/mlp.txt"),
        limit: 0.3,
        rate: 0.1,
        fill_batch: fill_mlp,
    },
    Model {
        name: "transformer",
        source: include_str!("models/transformer.txt"),
        limit: 0.2,
        rate: 0.1,
        fill_batch: fill_transformer,
    },
    Model {
        name: "convnet",
        source: include_str!("models/convnet.txt"),
        limit: 0.3,
        rate: 0.05,
        fill_batch: fill_convnet,
    },
];

fn fill_mlp(random: &mut Random, x: &mut [f32], labels: &mut [f32]) {
    const CLASSES: usize = 4;
    let columns = x.len() / labels.len();
    for (row, label) in x.chunks_exact_mut(columns).zip(labels) {
        for x in row.iter_mut() {
            *x = ((random.pick(2001) - 1000) as f64 / 1000.0) as f32;
        }
        let mut largest = 0;
        for class in 1..CLASSES {
            if row[class] > row[largest] {
                largest = class;
            }
        }
        *label = largest as f32;
    }
}

fn fill_transformer(random: &mut Random, tokens: &mut [f32], targets: &mut [f32]) {
    const SEQ: usize = 32;
    const VOCAB: i64 = 48;
    let (tokens, _) = tokens.as_chunks_mut::<SEQ>();
    let (targets, _) = targets.as_chunks_mut::<SEQ>();
    for (tokens, targets) in tokens.iter_mut().zip(targets) {
        let mut t = random.pick(VOCAB);
        for (token, target) in tokens.iter_mut().zip(targets) {
            *token = t as f32;
            t = (t * 3 + 7) % VOCAB;
            *target = t as f32;
        }
    }
}

fn fill_convnet(random: &mut Random, images: &mut [f32], labels: &mut [f32]) {
    const SIDE: usize = 16;
    let (images, _) = images.as_chunks_mut::<{ SIDE * SIDE }>();
    for (image, label) in images.iter_mut().zip(labels) {
        let quarter = random.pick(4) as usize;
        *label = quarter as f32;
        for (i, pixel) in image.iter_mut().enumerate() {
            let (row, column) = (i / SIDE, i % SIDE);
            let here = row / (SIDE / 2) * 2 + column / (SIDE / 2);
            let light = random.pick(1001) as f64 / 2000.0;
            *pixel = if here == quarter { light + 0.5 } else { light } as f32;
        }
    }
}

fn generate(random: &mut Random) -> String {
    let batch = 2 + random.pick(4);
    let width = 4 * (1 + random.pick(4));
    let other = 4 + random.pick(8);
    let steps = 2 + random.pick(3);
    let mut source = format!(
        "dim batch = {batch}, width = {width}, other = {other}, steps = {steps};\n\
         fn loss(x: [batch, width], y: [batch, width], w: [width, other], u: [other, width], \
         s: [steps, width], b: [width]) -> [] {{\n    var h = x;\n"
    );
    for j in 0..4 + random.pick(5) {
        let line = LINES[random.pick(8) as usize].replace("<j>", &j.to_string());
        source += &format!("    {line}\n");
    }
    source + "    return mean(square(h - y));\n}\n"
}

/// The sums that the benchmark reports, and the text of its stages.
#[derive(Default)]
struct Totals {
    nodes: usize,
    optimized: usize,
    arena: usize,
    unshared: usize,
    agree: usize,
    bad: usize,
    text: Text,
}

/// Writes a source, reads it back, and compiles it up to the graph.
fn prepare(path: &Path, source: &str) -> io::Result<(Program, Graph)> {
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(source.as_bytes())?;
    file.rewind()?;
    let mut source = String::with_capacity(source.len() + 1);
    file.read_to_string(&mut source)?;
    let program = compile(&source).expect(VALID);
    let function = program.function("loss").expect(VALID);
    let graph = lower(&program, function).expect(VALID);
    Ok((program, graph))
}

impl Totals {
    /// Differentiates for all inputs but the first `data` and optimizes.
    fn optimize(&mut self, graph: &mut Graph, data: NodeId) {
        let targets: Vec<NodeId> = (data..graph.parameters.len() as NodeId).collect();
        differentiate(graph, &targets);
        self.nodes += graph.nodes.len();
        optimize(graph);
    }

    /// Counts and reports an optimized graph.
    fn report(&mut self, graph: &Graph, machine: &Machine) {
        self.optimized += graph.nodes.len();
        self.arena += machine.plan.arena;
        self.unshared += machine.plan.unshared;
        graph.write(&mut self.text);
        machine.plan.write(&mut self.text);
    }

    /// Compiles, checks and trains one generated program. Gives its last loss.
    fn generated(&mut self, random: &mut Random, k: usize, dir: &Path) -> io::Result<f64> {
        let source = generate(random);
        let path = dir.join(format!("program{k}.txt"));
        let (program, mut graph) = prepare(&path, &source)?;
        let function = program.function("loss").expect(VALID);
        self.text
            .word(&program.functions[function].tree.to_string());

        let mut lowered = Machine::new(&graph);
        for (id, name) in (0..).zip(&graph.parameters) {
            let limit = if name == "x" || name == "y" { 1.0 } else { 0.5 };
            fill(lowered.input_mut(id), random.next(), -limit, limit);
        }
        lowered.run().expect(VALID);
        let before = f64::from(lowered.value());

        self.optimize(&mut graph, 0);
        let mut machine = lowered.with_graph(&graph);
        self.report(&graph, &machine);
        machine.run().expect(VALID);
        let after = f64::from(machine.value());
        self.agree += usize::from((before - after).abs() <= 0.001 * before.abs().max(1.0));

        if k.is_multiple_of(8) {
            let input = graph.parameters.iter().position(|name| name == "b");
            let input = input.expect(VALID) as NodeId;
            let pairs = &machine.gradients;
            let pair = *pairs.iter().find(|pair| pair.0 == input).expect(VALID);
            self.bad += machine.check_gradient(&graph, input, pair.1).expect(VALID);
        }
        let mut loss = 0.0;
        for _ in 0..3 {
            loss = machine.train_step(0.05).expect(VALID);
        }
        Ok(loss.into())
    }

    /// Compiles and trains a model. Gives its last loss.
    fn model(
        &mut self,
        random: &mut Random,
        model: &Model,
        steps: usize,
        dir: &Path,
    ) -> io::Result<f64> {
        let path = dir.join(format!("{}.txt", model.name));
        let (_, mut graph) = prepare(&path, model.source)?;
        self.optimize(&mut graph, 2);
        let mut machine = Machine::new(&graph);
        self.report(&graph, &machine);
        for id in 2..graph.parameters.len() as NodeId {
            let seed = random.next();
            fill(machine.input_mut(id), seed, -model.limit, model.limit);
        }
        let mut first = machine.tensor(0).to_vec();
        let mut second = machine.tensor(1).to_vec();
        let mut loss = 0.0;
        for _ in 0..steps {
            (model.fill_batch)(random, &mut first, &mut second);
            machine.input_mut(0).copy_from_slice(&first);
            machine.input_mut(1).copy_from_slice(&second);
            loss = machine.train_step(model.rate).expect(VALID);
        }
        Ok(loss.into())
    }
}

/// The 64-bit FNV-1a hash.
fn checksum(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(14_695_981_039_346_656_037, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        })
}

/// Runs the benchmark and gives its result line.
pub fn run(programs: usize, steps: usize, dir: &Path) -> io::Result<String> {
    let mut random = Random::new(9001);
    let mut totals = Totals::default();
    let mut generated = 0.0;
    for k in 0..programs {
        generated += totals.generated(&mut random, k, dir)?;
    }
    let mut losses = String::new();
    for model in &MODELS {
        let loss = totals.model(&mut random, model, steps, dir)?;
        losses += &format!(" {}={}", model.name, fixed(loss, 3));
    }
    let path = dir.join("stages.txt");
    std::fs::write(&path, &totals.text.bytes)?;
    let stages = std::fs::read(&path)?;
    Ok(format!(
        "autograd_compiler programs={programs} steps={steps} nodes={} optimized={} arena={} \
         unshared={} agree={} bad={} generated={}{losses} stages={} checksum={}",
        totals.nodes,
        totals.optimized,
        totals.arena,
        totals.unshared,
        totals.agree,
        totals.bad,
        fixed(generated, 2),
        stages.len(),
        checksum(&stages)
    ))
}
