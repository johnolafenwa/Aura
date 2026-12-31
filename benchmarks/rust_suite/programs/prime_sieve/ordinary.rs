//! Counts primes, twin primes and the widest gap up to a limit, one block at a time.
const BLOCK: usize = 65536;

fn small_primes(limit: usize) -> Vec<usize> {
    let mut composite = vec![false; limit + 1];
    let mut primes = Vec::new();
    for n in 2..=limit {
        if !composite[n] {
            primes.push(n);
            for multiple in (n * n..=limit).step_by(n) {
                composite[multiple] = true;
            }
        }
    }
    primes
}

fn main() {
    let limit: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let primes = small_primes(limit.isqrt());
    // Where each prime's next multiple lies.
    let mut marks: Vec<usize> = primes.iter().map(|prime| prime * prime).collect();
    let mut count = 0;
    let mut twins = 0;
    let mut widest = 0;
    let mut last = 2;
    let mut checksum = 0;
    for low in (0..=limit).step_by(BLOCK) {
        let high = (low + BLOCK).min(limit + 1);
        let mut composite = vec![false; high - low];
        for (prime, mark) in primes.iter().zip(&mut marks) {
            if *mark >= high {
                continue;
            }
            let mut multiple = *mark;
            while multiple < high {
                composite[multiple - low] = true;
                multiple += prime;
            }
            *mark = multiple;
        }
        for (offset, composite) in composite.iter().enumerate() {
            let n = low + offset;
            if *composite || n < 2 {
                continue;
            }
            count += 1;
            let gap = n - last;
            if gap == 2 {
                twins += 1;
            }
            widest = widest.max(gap);
            checksum = (checksum * 31 + n) % 1000000007;
            last = n;
        }
    }
    println!("prime_sieve limit={limit} count={count} twins={twins} widest={widest} last={last} checksum={checksum}");
}
