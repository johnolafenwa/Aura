//! Books rooms without overlaps with one slot for every minute, and three levels of bits
//! that find the next or the last booking in a few steps.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// A set of numbers below 64 * 64 * 64 * 64, with a bit for each and a bit for each word.
struct Bits {
    levels: [Vec<u64>; 4],
}

impl Bits {
    fn new(size: usize) -> Self {
        let mut length = size;
        Self {
            levels: std::array::from_fn(|_| {
                length = length / 64 + 1;
                vec![0; length]
            }),
        }
    }

    fn add(&mut self, mut value: usize) {
        for level in &mut self.levels {
            level[value / 64] |= 1 << (value % 64);
            value /= 64;
        }
    }

    fn remove(&mut self, mut value: usize) {
        for level in &mut self.levels {
            level[value / 64] &= !(1 << (value % 64));
            if level[value / 64] != 0 {
                return;
            }
            value /= 64;
        }
    }

    fn at_least(&self, value: usize) -> Option<usize> {
        let mut at = value;
        for height in 0..4 {
            let word = *self.levels[height].get(at / 64)? & (!0 << (at % 64));
            if word != 0 {
                let mut found = at / 64 * 64 + word.trailing_zeros() as usize;
                for lower in (0..height).rev() {
                    let word = self.levels[lower][found];
                    found = found * 64 + word.trailing_zeros() as usize;
                }
                return Some(found);
            }
            at = at / 64 + 1;
        }
        None
    }

    fn at_most(&self, value: usize) -> Option<usize> {
        let mut at = value;
        for height in 0..4 {
            let word = self.levels[height][at / 64] & (!0 >> (63 - at % 64));
            if word != 0 {
                let mut found = at / 64 * 64 + 63 - word.leading_zeros() as usize;
                for lower in (0..height).rev() {
                    let word = self.levels[lower][found];
                    found = found * 64 + 63 - word.leading_zeros() as usize;
                }
                return Some(found);
            }
            if at < 64 {
                return None;
            }
            at = at / 64 - 1;
        }
        None
    }
}

fn main() {
    let requests: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let minutes = requests * 8;
    let mut rng = Rng { state: 181 };
    // A guest is known by the request's number, and the name is made when it is needed.
    let mut starts = Bits::new(minutes + 1000);
    let mut bookings = vec![(0u32, 0u32); minutes];
    let mut booked = 0;
    let mut cancelled = 0;
    let mut gaps = 0;
    let mut busy = 0;
    let mut letters = 0;
    for request in 0..requests {
        let time = (rng.next() % minutes as i64) as usize;
        let action = rng.next() % 10;
        if action < 6 {
            let end = time + 10 + (rng.next() % 50) as usize;
            if starts
                .at_most(end - 1)
                .is_none_or(|start| bookings[start].0 as usize <= time)
            {
                starts.add(time);
                bookings[time] = (end as u32, request as u32);
                booked += 1;
            }
        } else if action == 6 {
            if let Some(start) = starts.at_most(time) {
                starts.remove(start);
                letters += 7 + bookings[start].1.checked_ilog10().unwrap_or(0);
                cancelled += 1;
            }
        } else if action < 9 {
            let mut start = time;
            if let Some(last) = starts.at_most(time) {
                start = start.max(bookings[last].0 as usize);
            }
            while let Some(next) = starts.at_least(start) {
                if next - start >= 30 {
                    break;
                }
                start = bookings[next].0 as usize;
            }
            gaps += start - time;
        } else {
            let mut start = time;
            while let Some(next) = starts.at_least(start).filter(|&next| next < time + 600) {
                busy += bookings[next].0 as usize - next;
                start = next + 1;
            }
        }
    }
    println!(
        "room_bookings requests={requests} booked={booked} cancelled={cancelled} left={} gaps={gaps} busy={busy} letters={letters}",
        booked - cancelled
    );
}
