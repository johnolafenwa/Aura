//! Books rooms without overlaps, cancels some, and answers questions about the calendar.
use std::collections::BTreeMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Booking {
    end: i64,
    guest: String,
}

struct Room {
    /// Bookings by the minute they start.
    bookings: BTreeMap<i64, Booking>,
}

impl Room {
    fn is_free(&self, start: i64, end: i64) -> bool {
        match self.bookings.range(..=end - 1).next_back() {
            Some((_, booking)) => booking.end <= start,
            None => true,
        }
    }

    fn book(&mut self, start: i64, end: i64, guest: String) -> bool {
        if !self.is_free(start, end) {
            return false;
        }
        self.bookings.insert(start, Booking { end, guest });
        true
    }

    /// The first gap of at least `length` minutes from `time` on.
    fn next_gap(&self, time: i64, length: i64) -> i64 {
        let mut start = time;
        if let Some((_, booking)) = self.bookings.range(..=time).next_back() {
            start = start.max(booking.end);
        }
        loop {
            match self.bookings.range(start..).next() {
                Some((next, _)) if next - start >= length => return start,
                Some((_, booking)) => start = booking.end,
                None => return start,
            }
        }
    }
}

fn main() {
    let requests: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let minutes = requests * 8;
    let mut rng = Rng { state: 181 };
    let mut room = Room {
        bookings: BTreeMap::new(),
    };
    let mut booked = 0;
    let mut cancelled = 0;
    let mut gaps = 0;
    let mut busy = 0;
    let mut letters = 0;
    for request in 0..requests {
        let time = rng.next() % minutes;
        let action = rng.next() % 10;
        if action < 6 {
            if room.book(
                time,
                time + 10 + rng.next() % 50,
                format!("guest {request}"),
            ) {
                booked += 1;
            }
        } else if action == 6 {
            let found = room
                .bookings
                .range(..=time)
                .next_back()
                .map(|(start, _)| *start);
            if let Some(booking) = found.and_then(|start| room.bookings.remove(&start)) {
                letters += booking.guest.chars().count();
                cancelled += 1;
            }
        } else if action < 9 {
            gaps += room.next_gap(time, 30) - time;
        } else {
            for (start, booking) in room.bookings.range(time..time + 600) {
                busy += booking.end - start;
            }
        }
    }
    println!(
        "room_bookings requests={requests} booked={booked} cancelled={cancelled} left={} gaps={gaps} busy={busy} letters={letters}",
        room.bookings.len()
    );
}
