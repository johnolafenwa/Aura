//! Learns to guess the stars people would give to films from the stars they gave before,
//! then recommends each person the films they have not seen and would like most.
//!
//! The ratings themselves are shuffled, so that they are read in order. The numbers of a
//! person or a film lie together in one cache line and are handled in lanes, and a bit
//! for each person and film tells what was rated.
use multiversion::multiversion;

const FACTORS: usize = 16;
const SPEED: f32 = 0.03;
const SHRINK: f32 = 0.03;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

#[derive(Clone, Copy)]
struct Rating {
    person: u32,
    film: u32,
    stars: f32,
}

/// The numbers learned for one person or one film.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Row {
    factors: [f32; FACTORS],
}

struct Table {
    rows: Vec<Row>,
    bias: Vec<f32>,
}

impl Table {
    fn new(count: usize, rng: &mut Rng) -> Table {
        let mut factors = || [(); FACTORS].map(|_| ((rng.unit() - 0.5) * 0.2) as f32);
        Table {
            rows: (0..count).map(|_| Row { factors: factors() }).collect(),
            bias: vec![0.0; count],
        }
    }
}

struct Recommender {
    average: f32,
    people: Table,
    films: Table,
}

/// A bit for each person and film, set if the person rated the film.
struct Seen {
    films: usize,
    bits: Vec<u64>,
}

impl Seen {
    /// Returns true if the bit was not set before.
    fn insert(&mut self, person: usize, film: usize) -> bool {
        let place = person * self.films + film;
        let bits = &mut self.bits[place / 64];
        let new = *bits >> (place % 64) & 1 == 0;
        *bits |= 1 << (place % 64);
        new
    }

    fn contains(&self, person: usize, film: usize) -> bool {
        let place = person * self.films + film;
        self.bits[place / 64] >> (place % 64) & 1 == 1
    }
}

/// Adds the lanes in pairs, which is quick in vector code.
#[inline(always)]
fn dot(left: &Row, right: &Row) -> f32 {
    let mut sums: [f32; FACTORS] = std::array::from_fn(|i| left.factors[i] * right.factors[i]);
    for half in [8, 4, 2, 1] {
        for i in 0..half {
            sums[i] += sums[i + half];
        }
    }
    sums[0]
}

impl Recommender {
    #[inline(always)]
    fn guess(&self, person: usize, film: usize) -> f32 {
        let fit = dot(&self.people.rows[person], &self.films.rows[film]);
        self.average + self.people.bias[person] + self.films.bias[film] + fit
    }
}

/// Goes once through the ratings, and moves the numbers a little towards each.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn learn(model: &mut Recommender, ratings: &[Rating]) {
    for rating in ratings {
        let (person, film) = (rating.person as usize, rating.film as usize);
        let error = rating.stars - model.guess(person, film);
        let person_bias = &mut model.people.bias[person];
        *person_bias += SPEED * (error - SHRINK * *person_bias);
        let film_bias = &mut model.films.bias[film];
        *film_bias += SPEED * (error - SHRINK * *film_bias);
        let person = &mut model.people.rows[person].factors;
        let film = &mut model.films.rows[film].factors;
        for (mine, other) in person.iter_mut().zip(film) {
            let before = *mine;
            *mine += SPEED * (error * *other - SHRINK * before);
            *other += SPEED * (error * before - SHRINK * *other);
        }
    }
}

/// The usual distance between the guesses and the real stars.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn distance(model: &Recommender, ratings: &[Rating]) -> f64 {
    let mut total = 0.0;
    for rating in ratings {
        let guess = model.guess(rating.person as usize, rating.film as usize);
        let miss = guess.clamp(1.0, 5.0) - rating.stars;
        total += (miss * miss) as f64;
    }
    (total / ratings.len() as f64).sqrt()
}

/// Puts the guess for every film in `guesses`.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn guess_all(model: &Recommender, person: usize, guesses: &mut [f32]) {
    for (film, guess) in guesses.iter_mut().enumerate() {
        *guess = model.guess(person, film);
    }
}

/// The five highest guesses for films that this person has not rated.
fn best_five(guesses: &[f32], person: usize, seen: &Seen) -> [(f32, usize); 5] {
    let mut best = [(f32::MIN, 0); 5];
    for (film, &guess) in guesses.iter().enumerate() {
        if guess > best[4].0 && !seen.contains(person, film) {
            let place = best.iter().position(|&(other, _)| guess > other).unwrap();
            best[place..].rotate_right(1);
            best[place] = (guess, film);
        }
    }
    best
}

/// People and films have hidden tastes of 4 numbers. Films with low numbers are seen more.
fn make_ratings(people: usize, films: usize, count: usize, rng: &mut Rng) -> (Vec<Rating>, Seen) {
    let mut hidden =
        |count| -> Vec<f64> { (0..4 * count).map(|_| rng.unit() * 2.0 - 1.0).collect() };
    let tastes = hidden(people);
    let styles = hidden(films);
    let mut seen = Seen {
        films,
        bits: vec![0; (people * films).div_ceil(64)],
    };
    let mut ratings = Vec::new();
    for _ in 0..count {
        let person = rng.next() as usize % people;
        let limit = 1 + rng.next() as usize % films;
        let film = rng.next() as usize % limit;
        let mut liking = 3.2 + rng.unit() - 0.5;
        for i in 0..4 {
            liking += 1.2 * tastes[4 * person + i] * styles[4 * film + i];
        }
        if seen.insert(person, film) {
            ratings.push(Rating {
                person: person as u32,
                film: film as u32,
                stars: (liking + 0.5).floor().clamp(1.0, 5.0) as f32,
            });
        }
    }
    (ratings, seen)
}

fn shuffle<T>(order: &mut [T], rng: &mut Rng) {
    for i in (1..order.len()).rev() {
        order.swap(i, rng.next() as usize % (i + 1));
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (people, films, count, epochs) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 25013 };
    let (ratings, seen) = make_ratings(people, films, count, &mut rng);
    let found = ratings.len();
    // One rating in ten is kept back to test the guesses.
    let mut training = Vec::new();
    let mut tests = Vec::new();
    let mut total = 0.0;
    for (place, rating) in ratings.into_iter().enumerate() {
        if place % 10 == 0 {
            tests.push(rating);
        } else {
            total += rating.stars as f64;
            training.push(rating);
        }
    }
    let mut model = Recommender {
        average: (total / training.len() as f64) as f32,
        people: Table::new(people, &mut rng),
        films: Table::new(films, &mut rng),
    };
    let before = distance(&model, &tests);
    for _ in 0..epochs {
        shuffle(&mut training, &mut rng);
        learn(&mut model, &training);
    }
    let asked = people.min(200);
    let mut stars = 0.0;
    let mut given = vec![false; films];
    let mut guesses = vec![0.0; films];
    for person in 0..asked {
        guess_all(&model, person, &mut guesses);
        for (guess, film) in best_five(&guesses, person, &seen) {
            stars += guess as f64;
            given[film] = true;
        }
    }
    println!(
        "matrix_factorization people={people} films={films} ratings={found} epochs={epochs} before={before:.4} fit={:.4} after={:.4} stars={:.4} given={}",
        distance(&model, &training),
        distance(&model, &tests),
        stars / (5 * asked) as f64,
        given.iter().filter(|&&given| given).count()
    );
}
