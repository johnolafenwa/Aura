// Split models into pipeline stages for a row of devices. See ../../SPEC.md.

const LAYERS: usize = 48;
const STAGES: usize = 8;
const NO_COST: i64 = 1000000000000000;
const MOD: i64 = 1000000007;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Layer {
    name: String,
    compute: i64,
    parameters: i64,
    activations: i64,
}

struct Stage {
    label: String,
    last: usize,
    cost: i64,
    parameters: i64,
    received: i64,
}

struct Partition {
    stages: Vec<Stage>,
    slowest: i64,
}

struct Planner {
    layers: Vec<Layer>,
    compute_before: Vec<i64>,
    parameters_before: Vec<i64>,
}

impl Planner {
    fn received(&self, first: usize) -> i64 {
        if first == 0 {
            return 0;
        }
        self.layers[first - 1].activations
    }

    fn stage_cost(&self, first: usize, end: usize) -> i64 {
        self.compute_before[end] - self.compute_before[first] + self.received(first) / 64
    }

    fn stage_parameters(&self, first: usize, end: usize) -> i64 {
        self.parameters_before[end] - self.parameters_before[first]
    }

    fn split(&self, memory: i64) -> Option<Partition> {
        let count = self.layers.len();
        let mut best = vec![vec![NO_COST; count + 1]; STAGES + 1];
        let mut cut = vec![vec![0usize; count + 1]; STAGES + 1];
        best[0][0] = 0;
        for stage in 1..=STAGES {
            for end in stage..=count {
                for first in stage - 1..end {
                    if best[stage - 1][first] == NO_COST || self.stage_parameters(first, end) > memory {
                        continue;
                    }
                    let slowest = best[stage - 1][first].max(self.stage_cost(first, end));
                    if slowest < best[stage][end] {
                        best[stage][end] = slowest;
                        cut[stage][end] = first;
                    }
                }
            }
        }
        if best[STAGES][count] == NO_COST {
            return None;
        }
        let mut stages = Vec::new();
        let mut end = count;
        for stage in (1..=STAGES).rev() {
            let first = cut[stage][end];
            stages.push(Stage {
                label: format!("{}..{}", self.layers[first].name, self.layers[end - 1].name),
                last: end - 1,
                cost: self.stage_cost(first, end),
                parameters: self.stage_parameters(first, end),
                received: self.received(first),
            });
            end = first;
        }
        stages.reverse();
        Some(Partition { stages, slowest: best[STAGES][count] })
    }
}

fn make_planner(rng: &mut Rng) -> Planner {
    let kinds = ["attention", "mlp", "norm"];
    let mut layers = Vec::new();
    for i in 0..LAYERS {
        let kind = i % 3;
        let scale = if kind == 2 { 3 } else { 40 };
        layers.push(Layer {
            name: format!("block.{}.{}", i / 3, kinds[kind]),
            compute: scale * (50 + rng.next() % 100),
            parameters: scale * (1000 + rng.next() % 9000),
            activations: 1000 + rng.next() % 200000,
        });
    }
    let mut compute_before = vec![0];
    let mut parameters_before = vec![0];
    for (i, layer) in layers.iter().enumerate() {
        compute_before.push(compute_before[i] + layer.compute);
        parameters_before.push(parameters_before[i] + layer.parameters);
    }
    Planner { layers, compute_before, parameters_before }
}

fn main() {
    let models: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: pipeline_stage_partition <models>");
    let mut rng = Rng { state: 7703 };
    let mut slowest = 0;
    let mut retries = 0;
    let mut transferred = 0;
    let mut label_bytes = 0;
    let mut checksum = 0;
    for _ in 0..models {
        let planner = make_planner(&mut rng);
        let mut memory = planner.parameters_before[LAYERS] * 21 / (STAGES as i64 * 20);
        let partition = loop {
            if let Some(partition) = planner.split(memory) {
                break partition;
            }
            retries += 1;
            memory += memory / 4;
        };
        slowest += partition.slowest;
        for stage in &partition.stages {
            transferred += stage.received;
            label_bytes += stage.label.len();
            checksum = (checksum * 31 + stage.last as i64 * 7 + stage.cost + stage.parameters) % MOD;
        }
    }
    println!(
        "pipeline_stage_partition models={models} slowest={slowest} retries={retries} transferred={transferred} label_bytes={label_bytes} checksum={checksum}"
    );
}
