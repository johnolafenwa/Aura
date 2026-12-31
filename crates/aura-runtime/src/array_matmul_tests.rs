use super::*;

/// Deterministic values over many magnitudes, so another order of steps, or
/// one more rounding, gives other bits.
fn values(len: usize, seed: u64) -> Vec<f32> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let unit = (state >> 11) as f64 / (1_u64 << 53) as f64;
            let exponent = ((state >> 3) % 24) as i32 - 12;
            ((unit - 0.5) * 2.0_f64.powi(exponent)) as f32
        })
        .collect()
}

/// The product as ADR-0370 states it.
fn reference(left: &[f32], right: &[f32], [rows, inner, columns]: [usize; 3]) -> Vec<f32> {
    let mut output = vec![0.0; rows * columns];
    for i in 0..rows {
        for j in 0..columns {
            let mut sum = 0.0_f32;
            for k in 0..inner {
                sum = left[i * inner + k].mul_add(right[k * columns + j], sum);
            }
            output[i * columns + j] = sum;
        }
    }
    output
}

fn bits(values: &[f32]) -> Vec<u32> {
    values
        .iter()
        .map(|v| if v.is_nan() { f32::NAN } else { *v }.to_bits())
        .collect()
}

#[test]
fn every_kernel_gives_the_stated_bits_for_every_shape_and_thread_count() {
    let shapes = [
        // Empty.
        [0, 3, 2],
        [2, 0, 3],
        [3, 2, 0],
        // Strips: each mix of whole and partial rows, inner steps and
        // registers, and one block of columns after another.
        [1, 1, 1],
        [1, 40, 1],
        [1, 7, 33],
        [1, 9, 700],
        [4, 8, 16],
        [5, 19, 70],
        [11, 17, 5],
        // Packed: whole tiles, edges both ways, and two inner blocks.
        [12, 3, 3],
        [28, 16, 64],
        [24, 5, 16],
        [30, 259, 50],
        [131, 20, 37],
        // One matrix and a vector.
        [2, 3, 1],
        [32, 9, 1],
        [70, 300, 1],
    ];
    for shape in shapes {
        let [rows, inner, columns] = shape;
        let left = values(rows * inner, 3 + rows as u64);
        let right = values(inner * columns, 5 + columns as u64);
        let expected = bits(&reference(&left, &right, shape));
        for kernels in available() {
            for threads in [1, 3, 16] {
                let mut output = vec![0.0; rows * columns];
                matmul_with(kernels, threads, &left, &right, &mut output, shape);
                assert_eq!(
                    bits(&output),
                    expected,
                    "{shape:?} with {} on {threads} threads",
                    kernels.name
                );
            }
        }
        let mut output = vec![0.0; rows * columns];
        float32_matmul(&left, &right, &mut output, rows, inner, columns);
        assert_eq!(bits(&output), expected);
    }
}

#[test]
fn a_product_wider_than_one_column_block_keeps_its_bits() {
    let shape = [12, 2, COLUMN_BLOCK + 40];
    let left = values(shape[0] * shape[1], 7);
    let right = values(shape[1] * shape[2], 9);
    let expected = bits(&reference(&left, &right, shape));
    for kernels in available() {
        let mut output = vec![0.0; expected.len()];
        matmul_with(kernels, 4, &left, &right, &mut output, shape);
        assert_eq!(bits(&output), expected, "{}", kernels.name);
    }
}

#[test]
fn infinities_and_nan_stay_in_their_own_elements() {
    // The tiles over the edge multiply by the zeros that fill the panels.
    let shape = [13, 3, 5];
    let mut left = values(shape[0] * shape[1], 11);
    let mut right = values(shape[1] * shape[2], 13);
    left[4] = f32::INFINITY;
    left[38] = f32::NAN;
    right[2] = f32::NEG_INFINITY;
    right[7] = -0.0;
    let expected = bits(&reference(&left, &right, shape));
    for kernels in available() {
        let mut output = vec![0.0; expected.len()];
        matmul_with(kernels, 1, &left, &right, &mut output, shape);
        assert_eq!(bits(&output), expected, "{}", kernels.name);
    }
}

#[test]
fn the_portable_step_is_the_fused_one() {
    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        1.0 + f32::EPSILON,
        1.0 - f32::EPSILON / 2.0,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
        f32::from_bits(1),
        -f32::from_bits(1),
        f32::from_bits(0x007f_ffff),
        2.0_f32.powi(-75),
        2.0_f32.powi(24),
        2.0_f32.powi(24) + 2.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    let check = |sum: f32, a: f32, b: f32| {
        let expected = a.mul_add(b, sum);
        let found = fused_step(sum, a, b);
        assert_eq!(bits(&[found]), bits(&[expected]), "{sum:e} + {a:e} * {b:e}");
        // One step of the whole kernel: an inner size of two, whose first
        // product is the sum.
        for kernels in available() {
            let mut output = [0.0; 1];
            matmul_with(kernels, 1, &[sum, a], &[1.0, b], &mut output, [1, 2, 1]);
            // The product starts at zero, so it never ends at a sum of -0.
            let expected = a.mul_add(b, sum + 0.0);
            assert_eq!(
                bits(&output),
                bits(&[expected]),
                "{sum:e} + {a:e} * {b:e} with {}",
                kernels.name
            );
        }
    };
    for sum in special {
        for a in special {
            for b in special {
                check(sum, a, b);
            }
        }
    }
    // Any bit pattern, and sums that nearly cancel or nearly tie.
    let mut state = 17_u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 32) as u32
    };
    for _ in 0..100_000 {
        let (a, b) = (f32::from_bits(next()), f32::from_bits(next()));
        check(f32::from_bits(next()), a, b);
        check(-(a * b), a, b);
        let near = 2.0_f32.powi((next() % 60) as i32 - 30);
        check(a * b * near, a, b);
    }
}

#[test]
fn the_kernel_setting_and_the_level_pick_the_kernels() {
    let fastest = available().next().unwrap().name;
    assert_eq!(select(KernelLevel::Avx2, false).name, fastest);
    if cfg!(target_arch = "x86_64") {
        assert_eq!(select(KernelLevel::Baseline, false).name, "sse2");
        assert_ne!(select(KernelLevel::Avx2, true).name, "avx512");
    } else {
        assert_eq!(select(KernelLevel::Baseline, true).name, fastest);
    }
}

#[test]
fn threads_follow_the_work_and_the_limit() {
    assert_eq!(threads_for(64, 64, 64, 8), 1);
    assert_eq!(threads_for(128, 128, 128, 16), 8);
    assert_eq!(threads_for(128, 128, 128, 4), 4);
    assert_eq!(threads_for(1, 4096, 4096, 4), 4);
    assert_eq!(threads_for(0, 5, 5, 8), 1);
    assert_eq!(threads_for(usize::MAX, usize::MAX, 2, 8), 8);
}
