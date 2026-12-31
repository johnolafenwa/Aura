//! Tests of the paged cache and its attention.

use super::*;
use tensor_paged::Table;

/// A step's table for `tokens`, each a row and a position, over rows of
/// `pages`. `spans` is the most pages one span covers.
fn table(
    tokens: &[(i64, i64)],
    pages: &[&[i32]],
    page_tokens: i64,
    most: i64,
) -> (Table, Value, [i64; 4]) {
    let (mut entries, mut spans) = (Vec::new(), Vec::new());
    for (token, &(row, position)) in tokens.iter().enumerate() {
        let first = spans.len() / 3;
        if row >= 0 {
            let used = position / page_tokens + 1;
            for start in (0..used).step_by(most as usize) {
                spans.extend([token as i32, start as i32, most.min(used - start) as i32]);
            }
        }
        entries.extend([
            row as i32,
            position as i32,
            first as i32,
            (spans.len() / 3 - first) as i32,
        ]);
    }
    // Spans that hold nothing fill the table to its fixed size.
    spans.extend([0; 6]);
    let sizes = Table {
        tokens: tokens.len(),
        spans: spans.len() / 3,
        rows: pages.len(),
        pages_per_row: pages[0].len(),
    };
    entries.extend(spans);
    entries.extend(pages.iter().flat_map(|row| row.iter().copied()));
    let node = tensor(int32(&entries, &[entries.len()]), TensorDevice::Cpu);
    let list = [sizes.tokens, sizes.spans, sizes.rows, sizes.pages_per_row].map(|size| size as i64);
    (sizes, node, list)
}

fn paged(operands: &[&Value], code: i64, sizes: [i64; 4]) -> Result<Value> {
    let (last, first) = operands.split_last().unwrap();
    for operand in first {
        node_op(operand, 16, &[])?;
    }
    node_op(last, 17 + code, &sizes)
}

/// The steps a small test takes: two requests whose tokens come in
/// chunks, with a filler, over pages in no order.
struct Case {
    heads: usize,
    groups: usize,
    width: usize,
    page_tokens: usize,
}

const PAGES: [&[i32]; 2] = [&[4, 1, 6], &[0, 5, -1]];

impl Case {
    fn step(
        &self,
        device: TensorDevice,
        narrow: Option<Narrow>,
        tokens: &[(i64, i64)],
        seed: usize,
        cache: &mut [Value; 2],
        most: i64,
    ) -> Value {
        let make = |heads: usize, seed: usize| {
            let count = tokens.len() * heads * self.width;
            let values: Vec<f32> = (0..count)
                .map(|at| (((at + seed * 13) * 37 % 101) as f32 - 50.0) / 40.0)
                .collect();
            let made = tensor(float32(&values, &[tokens.len(), heads, self.width]), device);
            narrow.map_or(made.clone(), |narrow| narrowed(&made, narrow))
        };
        let (_, table, sizes) = table(tokens, &PAGES, self.page_tokens as i64, most);
        let table = host_tensor_to_device(vec![table, int(device as i64)], None).unwrap();
        for (place, held) in cache.iter_mut().enumerate() {
            // The entries are an expression, which the write computes.
            let made = make(self.groups, seed + place);
            let entries = binary(&made, &made, 0).unwrap();
            *held = paged(&[&*held, &entries, &table], 0, sizes).unwrap();
        }
        let query = make(self.heads, seed + 5);
        let query = binary(&query, &query, 0).unwrap();
        paged(&[&query, &cache[0], &cache[1], &table], 1, sizes).unwrap()
    }

    fn empty(&self, device: TensorDevice, narrow: Option<Narrow>) -> [Value; 2] {
        let shape = [7, self.groups, self.page_tokens, self.width];
        let made = tensor(float32(&vec![0.0; shape.iter().product()], &shape), device);
        let made = narrow.map_or(made.clone(), |narrow| narrowed(&made, narrow));
        [made.clone(), made]
    }

    /// The attention of each step.
    fn run(&self, device: TensorDevice, narrow: Option<Narrow>) -> Vec<Value> {
        let mut cache = self.empty(device, narrow);
        // A prompt of five tokens and one of two, then the rest of both,
        // more than a page at once, then one token each.
        [
            vec![
                (0, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (0, 4),
                (1, 0),
                (1, 1),
                (-1, 0),
            ],
            vec![
                (0, 5),
                (0, 6),
                (0, 7),
                (0, 8),
                (0, 9),
                (1, 2),
                (1, 3),
                (1, 4),
            ],
            vec![(1, 5), (0, 10)],
        ]
        .iter()
        .enumerate()
        .map(|(seed, tokens)| {
            self.step(
                device,
                narrow,
                tokens,
                seed * 7,
                &mut cache,
                1 + seed as i64,
            )
        })
        .collect()
    }
}

const CASES: [Case; 3] = [
    // Four query heads share a cached one, and a thread holds two
    // elements.
    Case {
        heads: 8,
        groups: 2,
        width: 64,
        page_tokens: 4,
    },
    // The lanes do not divide the width.
    Case {
        heads: 3,
        groups: 3,
        width: 6,
        page_tokens: 4,
    },
    Case {
        heads: 2,
        groups: 1,
        width: 128,
        page_tokens: 4,
    },
];

#[test]
fn paged_attention_is_attention_over_a_requests_own_tokens() {
    // One request alone, its tokens in one step, against the attention
    // of the same rows written with products.
    let (heads, width, tokens) = (2, 4, 6);
    let cpu = TensorDevice::Cpu;
    let rows = |seed: usize| {
        wave(
            (tokens + seed) * heads * width,
            &[tokens + seed, heads, width],
            cpu,
        )
    };
    let cut = |value: &Value, seed: i64| slice(value, 0, seed, seed + tokens as i64, 1).unwrap();
    let (query, key, value) = (cut(&rows(0), 0), cut(&rows(1), 1), cut(&rows(2), 2));
    let places: Vec<(i64, i64)> = (0..tokens as i64).map(|at| (0, at)).collect();
    let (_, table, sizes) = table(&places, &[&[2, 0]], 4, 1);
    let empty = tensor(float32(&[0.0; 3 * 2 * 4 * 4], &[3, 2, 4, 4]), cpu);
    let keys = paged(&[&empty, &key, &table], 0, sizes).unwrap();
    let values = paged(&[&empty, &value, &table], 0, sizes).unwrap();
    // The cache it was given is not changed.
    assert!(elements(&empty).iter().all(|&element| element == 0.0));
    let got = elements(&paged(&[&query, &keys, &values, &table], 1, sizes).unwrap());
    let (q, k, v) = (elements(&query), elements(&key), elements(&value));
    for token in 0..tokens {
        for head in 0..heads {
            let row = |of: &[f32], at: usize| of[(at * heads + head) * width..][..width].to_vec();
            let scores: Vec<f32> = (0..=token)
                .map(|at| {
                    row(&q, token)
                        .iter()
                        .zip(row(&k, at))
                        .map(|(a, b)| a * b)
                        .sum::<f32>()
                        / 2.0
                })
                .collect();
            let total: f32 = scores.iter().map(|score| score.exp()).sum();
            for at in 0..width {
                let want: f32 = scores
                    .iter()
                    .enumerate()
                    .map(|(place, score)| score.exp() / total * row(&v, place)[at])
                    .sum();
                let got = got[(token * heads + head) * width + at];
                assert!(
                    (want - got).abs() < 1e-4,
                    "{token} {head} {at}: {want} {got}"
                );
            }
        }
    }
}

#[test]
fn a_filler_token_writes_nothing_and_attends_to_nothing() {
    let results = CASES[0].run(TensorDevice::Cpu, None);
    let first = elements(&results[0]);
    let each = 8 * 64;
    assert!(first[7 * each..].iter().all(|&element| element == 0.0));
    assert!(first[6 * each..7 * each]
        .iter()
        .any(|&element| element != 0.0));
}

#[test]
fn the_generated_paged_kernels_agree_with_the_cpu_device() {
    for (at, case) in CASES.iter().enumerate() {
        for (kind, narrow) in [None, Some(Narrow::Brain), Some(Narrow::Half)]
            .into_iter()
            .enumerate()
        {
            let eager = case.run(TensorDevice::Cpu, narrow);
            deferred(|| {
                for (step, waiting) in case.run(TensorDevice::Cpu, narrow).iter().enumerate() {
                    assert!(!node(waiting).is_ready());
                    let (plan, storage) = Plan::collect(node(waiting));
                    let tag = 9000 + at * 100 + kind * 10 + step;
                    let Some(generated) = generated_kernels::run(&plan, &storage, tag) else {
                        eprintln!("SKIPPED: this machine has no C++ compiler");
                        return;
                    };
                    let name = format!("case {at} {narrow:?} step {step}");
                    close_narrow(
                        &name,
                        &generated,
                        &array(&eager[step]),
                        narrow.unwrap_or(Narrow::Half),
                    );
                }
            });
        }
    }
}

#[test]
fn a_cache_is_written_in_place_when_nothing_else_holds_it() {
    use tensor_codegen::Action;
    let case = &CASES[0];
    let taken = |plan: &Plan| -> Vec<bool> {
        tensor_codegen::generate(plan)
            .unwrap()
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Kernel {
                    onto: Some(onto), ..
                } => Some(onto.taken),
                _ => None,
            })
            .collect()
    };
    deferred(|| {
        let entries = |seed: usize| cut_wave(seed);
        let (_, table, sizes) = table(&[(0, 0), (1, 0)], &PAGES, 4, 1);
        let [cache, _] = case.empty(TensorDevice::Cpu, None);
        let written = paged(&[&cache, &entries(0), &table], 0, sizes).unwrap();
        // The program holds the cache it wrote to, so its memory is not
        // spent, and the plan alone would allow the write in place.
        let (plan, _, _, spent) = Plan::collect_with_spent(&[node(&written)]);
        assert_eq!(taken(&plan), [true]);
        assert!(!spent[0]);
        drop(cache);
        let (_, _, _, spent) = Plan::collect_with_spent(&[node(&written)]);
        assert!(spent[0]);
        // A second write takes the memory of the first, unless the plan
        // reads that one too.
        let twice = paged(&[&written, &entries(1), &table], 0, sizes).unwrap();
        assert_eq!(taken(&Plan::collect_all(&[node(&twice)]).0), [true, true]);
        assert_eq!(
            taken(&Plan::collect_all(&[node(&twice), node(&written)]).0),
            [true, false]
        );
    });
}

#[test]
fn a_paged_operation_rejects_operands_that_do_not_fit() {
    let case = &CASES[0];
    let cpu = TensorDevice::Cpu;
    let [cache, _] = case.empty(cpu, None);
    let (_, table, sizes) = table(&[(0, 0), (0, 1)], &PAGES, 4, 1);
    let zeros = |shape: &[usize]| tensor(float32(&vec![0.0; shape.iter().product()], shape), cpu);
    let good = zeros(&[2, 2, 64]);
    for (operands, code, what) in [
        (vec![&cache, &zeros(&[2, 2, 32]), &table], 0, "one width"),
        (
            vec![&cache, &zeros(&[2, 4, 64]), &table],
            0,
            "number of heads",
        ),
        (vec![&cache, &zeros(&[3, 2, 64]), &table], 0, "made for"),
        (vec![&cache, &zeros(&[4, 64]), &table], 0, "three axes"),
        (vec![&cache, &good], 0, "wrong operands"),
        (
            vec![&zeros(&[2, 3, 64]), &cache, &cache, &table],
            1,
            "multiple",
        ),
        (
            vec![&good, &cache, &zeros(&[6, 2, 4, 64]), &table],
            1,
            "one shape",
        ),
        (vec![&cache, &good, &good], 0, "wrong operands"),
    ] {
        let message = paged(&operands, code, sizes).unwrap_err().message;
        assert!(message.contains(what), "{what}: {message}");
    }
    assert!(paged(&[&cache, &good, &table], 0, [2, -1, 2, 3]).is_err());
    // Rows of 16-bit floats and `float32` ones do not mix.
    assert!(paged(&[&cache, &half(&good), &table], 0, sizes).is_err());
    let whole = tensor(int32(&[0; 7 * 2 * 4 * 64], &[7, 2, 4, 64]), cpu);
    let counts = tensor(int32(&[0; 256], &[2, 2, 64]), cpu);
    assert!(paged(&[&whole, &counts, &table], 0, sizes).is_err());
    assert!(paged(&[&counts, &whole, &whole, &table], 1, sizes).is_err());
    // A token past its row's pages.
    let (_, outside, sizes) = self::table(&[(1, 8), (0, 1)], &PAGES, 4, 1);
    assert!(paged(&[&cache, &good, &outside], 0, sizes).is_err());
    // No gradient passes through a cache.
    let watched = node_op(&good, 4, &[]).unwrap();
    let (_, table, sizes) = self::table(&[(0, 0), (0, 1)], &PAGES, 4, 1);
    let written = paged(&[&cache, &watched, &table], 0, sizes).unwrap();
    let total = reduce(&written, 0, None).unwrap();
    assert!(node_op(&total, 10, &[])
        .unwrap_err()
        .message
        .contains("gradient"));
}

#[test]
fn a_gpu_device_agrees_on_a_paged_cache() {
    for device in gpus() {
        for (at, case) in CASES.iter().enumerate() {
            for narrow in [None, Some(Narrow::Brain), Some(Narrow::Half)] {
                let host = case.run(TensorDevice::Cpu, narrow);
                let gpu = case.run(device, narrow);
                // The last step first: its run covers the others.
                for step in (0..host.len()).rev() {
                    let name = format!("case {at} {narrow:?} step {step}");
                    close_narrow(
                        &name,
                        &array(&gpu[step]),
                        &array(&host[step]),
                        narrow.unwrap_or(Narrow::Half),
                    );
                }
            }
        }
        println!("RAN: paged caches on the {} device", device.name());
    }
}

/// Two entries of two heads, which `seed` makes different.
fn cut_wave(seed: usize) -> Value {
    let whole = wave(3 * 2 * 64, &[3, 2, 64], TensorDevice::Cpu);
    slice(&whole, 0, seed as i64, seed as i64 + 2, 1).unwrap()
}
