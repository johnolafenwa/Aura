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
) -> (Table, Value, [i64; 6]) {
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
    let page_count = pages.iter().flat_map(|row| row.iter()).max().unwrap() + 1;
    let list = [
        sizes.tokens as i64,
        sizes.spans as i64,
        sizes.rows as i64,
        sizes.pages_per_row as i64,
        page_count.into(),
        page_tokens,
    ];
    (sizes, node, list)
}

fn paged(operands: &[&Value], code: i64, sizes: [i64; 6]) -> Result<Value> {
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
    assert!(paged(&[&cache, &good, &table], 0, [2, -1, 2, 3, 7, 4]).is_err());
    let small = zeros(&[6, 2, 4, 64]);
    assert!(
        paged(&[&small, &good, &table], 0, sizes).is_err(),
        "too few pages"
    );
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

/// Where a tensor's memory is on the Metal device.
#[cfg(target_os = "macos")]
fn place(value: &Value) -> Option<usize> {
    match node(value).storage().unwrap() {
        Storage::Metal(buffer) => Some(buffer.place()),
        _ => None,
    }
}
#[cfg(not(target_os = "macos"))]
fn place(_: &Value) -> Option<usize> {
    None
}

#[test]
fn a_step_that_runs_again_writes_its_cache_in_place() {
    let narrow = Some(Narrow::Brain);
    let steps = |device: TensorDevice| {
        let recorder = node_op(&tensor(int64(&[0], &[1]), TensorDevice::Cpu), 22, &[]).unwrap();
        let give = |value: Value| drop(node_op(&value, 23, &[]).unwrap());
        let take = |dtype: i64| node_op(&recorder, 26, &[dtype]).unwrap();
        let [mut cache, _] = CASES[0].empty(device, narrow);
        node(&cache).storage().unwrap();
        let (mut places, mut known) = (vec![place(&cache)], Vec::new());
        for at in 0..6 {
            let entries: Vec<f32> = (0..2 * 64)
                .map(|index| (at * 128 + index) as f32 / 16.0)
                .collect();
            let entries = narrowed(
                &tensor(float32(&entries, &[1, 2, 64]), device),
                Narrow::Brain,
            );
            node(&entries).storage().unwrap();
            let (_, table, sizes) = table(&[(0, at)], &PAGES, 4, 4);
            let table = host_tensor_to_device(vec![table, int(device as i64)], None).unwrap();
            // The recorder is the only one that holds the cache.
            give(std::mem::replace(&mut cache, table.clone()));
            give(entries);
            give(table);
            let ran = node_op(&recorder, 24, &[0]).unwrap();
            let ran = host_tensor_item(vec![ran], None).unwrap() == Value::Bool(true);
            known.push(ran);
            if !ran {
                let (held, entries) = (take(BRAIN_DTYPE), take(BRAIN_DTYPE));
                let table = take(ArrayDType::Int32 as i64);
                // A number that each step makes anew.
                let one = narrowed(&tensor(float32(&[1.0], &[1]), device), Narrow::Brain);
                let entries = binary(&entries, &one, 2).unwrap();
                let written = paged(&[&held, &entries, &table], 0, sizes).unwrap();
                drop(held);
                give(written);
                node_op(&recorder, 25, &[0, 0]).unwrap();
            }
            cache = take(BRAIN_DTYPE);
            places.push(place(&cache));
        }
        (array(&cache), places, known)
    };
    let (host, _, _) = steps(TensorDevice::Cpu);
    for device in gpus() {
        let (found, places, known) = steps(device);
        close_narrow("cache", &found, &host, Narrow::Brain);
        assert_eq!(known[known.len() - 2..], [true, true], "{known:?}");
        assert!(
            places.iter().skip(2).all(|place| *place == places[1]),
            "{places:?}"
        );
        println!("RAN: a cache written again on the {} device", device.name());
    }
}

#[test]
fn started_work_is_read_as_if_the_program_had_waited() {
    let devices: Vec<TensorDevice> = std::iter::once(TensorDevice::Cpu).chain(gpus()).collect();
    for device in devices {
        // Steps that each read the one before, several under way at once.
        let mut steps = vec![tensor(float32(&[1.0, 2.0, 3.0], &[3]), device)];
        for _ in 0..6 {
            let last = steps.last().unwrap();
            let next = binary(last, last, 0).unwrap();
            let other = binary(&next, last, 0).unwrap();
            node_op(&other, 8, &[]).unwrap();
            node_op(&next, 19, &[]).unwrap();
            assert!(node(&next).is_ready() && node(&other).is_ready());
            steps.push(next);
        }
        for (at, step) in steps.iter().enumerate() {
            let scale = (1 << at) as f32;
            assert_eq!(elements(step), [scale, 2.0 * scale, 3.0 * scale]);
            // A second read gives the same.
            assert_eq!(elements(step)[0], scale);
        }
    }
}

/// The tokens picked for rows of `scores`, each with its temperature,
/// top-p, top-k, seed and place.
fn picked(scores: &Value, rows: &[(f32, f32, i64, i64, i64)], device: TensorDevice) -> Value {
    let floats: Vec<f32> = rows.iter().flat_map(|row| [row.0, row.1]).collect();
    let integers: Vec<i64> = rows.iter().flat_map(|row| [row.2, row.3, row.4]).collect();
    let floats = tensor(float32(&floats, &[rows.len(), 2]), device);
    let integers = tensor(int64(&integers, &[rows.len(), 3]), device);
    node_op(scores, 16, &[]).unwrap();
    node_op(&floats, 16, &[]).unwrap();
    node_op(&integers, 20, &[]).unwrap()
}

fn integers_of(value: &Value) -> Vec<i64> {
    let elements = array(value);
    let elements = elements.elements().unwrap();
    let ArrayStorage::Int64(values) = &*elements else {
        panic!("tokens are int64")
    };
    values.to_vec()
}

/// Rows of scores with ties, a not-a-number, and one far ahead.
fn many_scores(rows: usize, width: usize, device: TensorDevice) -> Value {
    let values: Vec<f32> = (0..rows * width)
        .map(|at| match at {
            17 => f32::NAN,
            at if at / width == 1 && at % width == 41 => 90.0,
            at => ((at * 7919 % 1009) as f32 - 500.0) / 60.0,
        })
        .collect();
    tensor(float32(&values, &[rows, width]), device)
}

const LIMITS: [(f32, f32, i64, i64, i64); 8] = [
    (0.0, 1.0, 0, 1, 0),
    (1.0, 1.0, 0, 2, 3),
    (0.7, 0.9, 0, 3, 5),
    (1.3, 1.0, 5, 4, 7),
    (0.9, 0.5, 40, -5, 9),
    (1.0, 0.0, 0, 6, 11),
    (1.0, 0.99, 1, 7, 13),
    (0.01, 0.95, 20, 8, 15),
];

#[test]
fn a_pick_follows_the_odds_inside_its_limits() {
    let cpu = TensorDevice::Cpu;
    // The best four tokens have odds 8, 4, 2 and 1, and two are far off.
    let step = 2.0_f32.ln();
    let row = [0.0, 3.0 * step, -40.0, step, 2.0 * step, -50.0];
    let scores = tensor(float32(&row, &[1, 6]), cpu);
    let counts = |temperature: f32, top_p: f32, top_k: i64| {
        let mut counts = [0; 6];
        for place in 0..4000 {
            let token = picked(&scores, &[(temperature, top_p, top_k, 11, place)], cpu);
            counts[integers_of(&token)[0] as usize] += 1;
        }
        counts
    };
    let shares = |counts: [i32; 6], wanted: [f64; 6]| {
        let whole: f64 = wanted.iter().sum();
        for (count, wanted) in counts.iter().zip(wanted) {
            let share = f64::from(*count) / 4000.0;
            assert!((share - wanted / whole).abs() < 0.03, "{counts:?}");
        }
    };
    shares(counts(1.0, 1.0, 0), [1.0, 8.0, 0.0, 2.0, 4.0, 0.0]);
    // Half the temperature squares the odds.
    shares(counts(0.5, 1.0, 0), [1.0, 64.0, 0.0, 4.0, 16.0, 0.0]);
    shares(counts(1.0, 1.0, 2), [0.0, 8.0, 0.0, 0.0, 4.0, 0.0]);
    // 8 of 15 is 0.53, and 12 of 15 is 0.8.
    shares(counts(1.0, 0.5, 0), [0.0, 8.0, 0.0, 0.0, 0.0, 0.0]);
    shares(counts(1.0, 0.7, 0), [0.0, 8.0, 0.0, 0.0, 4.0, 0.0]);
    // Of the two that top-k keeps, the first has 0.67 of the odds.
    shares(counts(1.0, 0.6, 2), [0.0, 8.0, 0.0, 0.0, 0.0, 0.0]);
    // A pick is the same every time, and another seed gives others.
    let line = |seed: i64| -> Vec<i64> {
        (0..40)
            .map(|place| integers_of(&picked(&scores, &[(1.0, 1.0, 0, seed, place)], cpu))[0])
            .collect()
    };
    assert_eq!(line(3), line(3));
    assert_ne!(line(3), line(4));
    // The first of two equal best scores, and a row of no numbers.
    let ties = tensor(
        float32(&[1.0, 5.0, 5.0, f32::NAN, f32::NAN, f32::NAN], &[2, 3]),
        cpu,
    );
    let greedy = (0.0, 1.0, 0, 0, 0);
    assert_eq!(
        integers_of(&picked(&ties, &[greedy, (1.0, 0.9, 2, 1, 1)], cpu)),
        [1, 0]
    );
}

#[test]
fn a_pick_does_not_depend_on_its_batch() {
    let cpu = TensorDevice::Cpu;
    let scores = many_scores(8, 3000, cpu);
    let together = integers_of(&picked(&scores, &LIMITS, cpu));
    for (row, limits) in LIMITS.iter().enumerate() {
        let alone = slice(&scores, 0, row as i64, row as i64 + 1, 1).unwrap();
        assert_eq!(
            integers_of(&picked(&alone, &[*limits], cpu)),
            [together[row]]
        );
    }
}

#[test]
fn the_generated_sampling_kernel_picks_what_the_cpu_device_picks() {
    for (at, width) in [5, 256, 3000].into_iter().enumerate() {
        for (kind, narrow) in [None, Some(Narrow::Brain)].into_iter().enumerate() {
            let scores = |device| {
                let made = many_scores(8, width, device);
                narrow.map_or(made.clone(), |narrow| narrowed(&made, narrow))
            };
            let cpu = TensorDevice::Cpu;
            let eager = integers_of(&picked(&scores(cpu), &LIMITS, cpu));
            deferred(|| {
                let waiting = picked(&scores(cpu), &LIMITS, cpu);
                let (plan, storage) = Plan::collect(node(&waiting));
                if let Some(generated) =
                    generated_kernels::run(&plan, &storage, 9500 + at * 10 + kind)
                {
                    let made = Value::Tensor(TensorValue::host(cpu, generated));
                    assert_eq!(integers_of(&made), eager, "width {width} {narrow:?}");
                }
            });
            for device in gpus() {
                assert_eq!(
                    integers_of(&picked(&scores(device), &LIMITS, device)),
                    eager
                );
            }
        }
    }
}

#[test]
fn a_pick_rejects_operands_that_do_not_fit() {
    let cpu = TensorDevice::Cpu;
    let scores = many_scores(2, 5, cpu);
    let line = tensor(float32(&[1.0, 2.0], &[2]), cpu);
    let floats = tensor(float32(&[1.0; 4], &[2, 2]), cpu);
    let integers = tensor(int64(&[0; 6], &[2, 3]), cpu);
    for operands in [
        vec![&scores, &integers],
        vec![&line, &floats, &integers],
        vec![&scores, &integers, &integers],
        vec![&scores, &floats, &floats],
        vec![&integers, &floats, &integers],
    ] {
        let (last, first) = operands.split_last().unwrap();
        for operand in first {
            node_op(operand, 16, &[]).unwrap();
        }
        assert!(node_op(last, 20, &[]).is_err());
    }
}
