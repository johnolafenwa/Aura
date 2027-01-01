//! Two levels of bits index occupied deadlines and service times. A small
//! multiplicity table distinguishes identical appointments. All state is
//! reused. Each set bit gets drained before processing the next deadline.
use std::thread;

fn bit_positions(mut set: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if set == 0 {
            return None;
        }
        let at = set.trailing_zeros();
        set &= set - 1;
        Some(at as usize)
    })
}

fn schedule(start: usize, end: usize) -> (u64, u64, u64) {
    let mut slots = [0u64; 8];
    let mut minutes = [0u64; 480];
    let mut copies = [[0u8; 25]; 480];
    let (mut late, mut delay, mut span) = (0, 0, 0);
    for day in start..end {
        let mut x = day as u64 + 17;
        for _ in 0..192 {
            x = (x * 48271 + 11) % 2147483647;
            let d = x as usize % 480;
            x = (x * 48271 + 11) % 2147483647;
            let m = x as usize % 25;
            slots[d / 64] |= 1 << (d % 64);
            minutes[d] |= 1 << m;
            copies[d][m] += 1;
        }
        let mut free = [0u16; 5];
        for (block, set) in slots.iter_mut().enumerate() {
            for bit in bit_positions(std::mem::take(set)) {
                let d = block * 64 + bit;
                for m in bit_positions(std::mem::take(&mut minutes[d])) {
                    let count = std::mem::take(&mut copies[d][m]);
                    for _ in 0..count {
                        let mut crew = 0;
                        for i in 1..5 {
                            if free[i] < free[crew] {
                                crew = i
                            }
                        }
                        free[crew] += m as u16 + 1;
                        let extra = free[crew].saturating_sub(d as u16 + 15);
                        late += u64::from(extra > 0);
                        delay += u64::from(extra);
                    }
                }
            }
        }
        span += u64::from(free.into_iter().max().unwrap());
    }
    (late, delay, span)
}

fn main() {
    let days: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let workers: Vec<_> = (0..4)
        .map(|i| thread::spawn(move || schedule(days * i / 4, days * (i + 1) / 4)))
        .collect();
    let (mut late, mut delay, mut span) = (0, 0, 0);
    for task in workers {
        let (missed, minutes, end) = task.join().unwrap();
        late += missed;
        delay += minutes;
        span += end;
    }
    println!("dispatch_board days={days} late={late} delay={delay} span={span}");
}
