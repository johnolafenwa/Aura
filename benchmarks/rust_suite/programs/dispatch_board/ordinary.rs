//! Each depot assigns appointments by deadline, then service duration.
use std::thread;
const DEPOTS: usize = 32;

fn depot(index: usize, days: usize) -> (u64, u64, u64) {
    let (mut late, mut delay, mut span) = (0, 0, 0);
    for day in (index..days).step_by(DEPOTS) {
        let mut state = day as u64 + 17;
        let mut jobs = Vec::new();
        for _ in 0..192 {
            state = (state * 48271 + 11) % 2147483647;
            let due = state % 480 + 15;
            state = (state * 48271 + 11) % 2147483647;
            jobs.push((due, state % 25 + 1));
        }
        jobs.sort();
        let mut free = [0; 5];
        for (due, duration) in jobs {
            let start = free.iter_mut().min().unwrap();
            *start += duration;
            if *start > due {
                late += 1;
                delay += *start - due;
            }
        }
        span += free.into_iter().max().unwrap();
    }
    (late, delay, span)
}

fn main() {
    let days = std::env::args().nth(1).unwrap().parse().unwrap();
    let handles: Vec<_> = (0..DEPOTS)
        .map(|i| thread::spawn(move || depot(i, days)))
        .collect();
    let (mut late, mut delay, mut span) = (0, 0, 0);
    for task in handles {
        let (missed, minutes, end) = task.join().unwrap();
        late += missed;
        delay += minutes;
        span += end;
    }
    println!("dispatch_board days={days} late={late} delay={delay} span={span}");
}
