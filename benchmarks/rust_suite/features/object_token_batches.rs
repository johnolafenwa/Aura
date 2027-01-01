//! Pads token lists of different lengths into batches with masks.
struct Batch {
    tokens: Vec<Vec<i64>>,
    mask: Vec<Vec<bool>>,
    width: usize,
}

fn pad(group: Vec<Vec<i64>>) -> Batch {
    let width = group.iter().map(|tokens| tokens.len()).max().unwrap();
    let mut batch = Batch {
        tokens: Vec::new(),
        mask: Vec::new(),
        width,
    };
    for tokens in group {
        let used = tokens.len();
        let mut row = tokens;
        row.extend(vec![0; width - used]);
        batch.tokens.push(row);
        batch.mask.push((0..width).map(|k| k < used).collect());
    }
    batch
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut padding = 0;
    for start in (0..n).step_by(8) {
        let batch = pad((start..start + 8)
            .map(|i| {
                (0..20 + i * 13 % 60)
                    .map(|k| (i * 31 + k) % 997 + 1)
                    .collect()
            })
            .collect());
        for (row, mask) in batch.tokens.iter().zip(&batch.mask) {
            for k in 0..batch.width {
                if mask[k] {
                    total += row[k];
                } else {
                    padding += 1;
                }
            }
        }
    }
    println!("object_token_batches n={n} total={total} padding={padding}");
}
