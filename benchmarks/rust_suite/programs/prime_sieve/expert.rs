//! Counts primes, twin primes and the widest gap with the primal crate's packed sieve.
fn main() {
    let limit: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let sieve = primal::Sieve::new(limit);
    let mut count = 0;
    let mut twins = 0;
    let mut widest = 0;
    let mut last = 2;
    let mut checksum = 0;
    for n in sieve.primes_from(2).take_while(|&n| n <= limit) {
        count += 1;
        let gap = n - last;
        twins += (gap == 2) as usize;
        widest = widest.max(gap);
        checksum = (checksum * 31 + n) % 1000000007;
        last = n;
    }
    println!("prime_sieve limit={limit} count={count} twins={twins} widest={widest} last={last} checksum={checksum}");
}
