//! Mixes 64-bit numbers with wrapping multiplies and rotations.
fn mix(value: u64) -> u64 {
    let mut x = value ^ (value >> 33);
    x = x.wrapping_mul(0xFF51AFD7ED558CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CEB9FE1A85EC53);
    x ^ (x >> 33)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut state: u64 = 7;
    let mut ones = 0;
    for i in 0..n {
        state = mix(state.wrapping_add(i as u64)).rotate_left(5);
        ones += state.count_ones() as i64;
    }
    println!("integer_hash_mix n={n} state={state} ones={ones}");
}
