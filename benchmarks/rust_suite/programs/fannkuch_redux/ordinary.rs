//! Counts pancake flips over every permutation of n numbers (Benchmarks Game).
//!
//! The permutations split into n blocks by the first rotation, run by rayon.
use rayon::prelude::*;

fn count_flips(start: &[usize], work: &mut [usize]) -> i64 {
    work.copy_from_slice(start);
    let mut flips = 0;
    while work[0] != 0 {
        let first = work[0];
        work[..=first].reverse();
        flips += 1;
    }
    flips
}

fn block(n: usize, first: usize) -> (i64, i64) {
    let mut current: Vec<usize> = (0..n).collect();
    let mut work = current.clone();
    let mut count = vec![0; n];
    current.rotate_left(first);
    let mut checksum = 0;
    let mut most = 0;
    let mut even = true;
    loop {
        let flips = count_flips(&current, &mut work);
        most = most.max(flips);
        checksum += if even { flips } else { -flips };
        even = !even;
        let mut layer = 1;
        loop {
            if layer == n - 1 {
                return (checksum, most);
            }
            current[..=layer].rotate_left(1);
            count[layer] += 1;
            if count[layer] <= layer {
                break;
            }
            count[layer] = 0;
            layer += 1;
        }
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    assert!(n >= 3);
    let (checksum, most) = (0..n)
        .into_par_iter()
        .map(|first| block(n, first))
        .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1.max(b.1)));
    println!("fannkuch_redux n={n} checksum={checksum} max_flips={most}");
}
