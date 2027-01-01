//! Learns to guess the stars people would give to films from the stars they gave before,
//! then recommends each person the films they have not seen and would like most.
use std::collections::HashSet;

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

struct Rating {
    person: usize,
    film: usize,
    stars: f32,
}

/// The numbers learned for people or for films, with one row of factors for each.
struct Table {
    factors: Vec<f32>,
    bias: Vec<f32>,
}

impl Table {
    fn new(count: usize, rng: &mut Rng) -> Table {
        Table {
            factors: (0..count * FACTORS)
                .map(|_| ((rng.unit() - 0.5) * 0.2) as f32)
                .collect(),
            bias: vec![0.0; count],
        }
    }

    fn row(&self, number: usize) -> &[f32] {
        &self.factors[number * FACTORS..(number + 1) * FACTORS]
    }

    fn row_mut(&mut self, number: usize) -> &mut [f32] {
        &mut self.factors[number * FACTORS..(number + 1) * FACTORS]
    }
}

struct Recommender {
    average: f32,
    people: Table,
    films: Table,
}

impl Recommender {
    fn guess(&self, person: usize, film: usize) -> f32 {
        let pairs = self.people.row(person).iter().zip(self.films.row(film));
        let fit: f32 = pairs.map(|(mine, other)| mine * other).sum();
        self.average + self.people.bias[person] + self.films.bias[film] + fit
    }

    /// Moves the numbers of one person and one film a little towards the rating.
    fn learn(&mut self, rating: &Rating) {
        let error = rating.stars - self.guess(rating.person, rating.film);
        let person_bias = &mut self.people.bias[rating.person];
        *person_bias += SPEED * (error - SHRINK * *person_bias);
        let film_bias = &mut self.films.bias[rating.film];
        *film_bias += SPEED * (error - SHRINK * *film_bias);
        let person = self.people.row_mut(rating.person);
        let film = self.films.row_mut(rating.film);
        for (mine, other) in person.iter_mut().zip(film) {
            let before = *mine;
            *mine += SPEED * (error * *other - SHRINK * before);
            *other += SPEED * (error * before - SHRINK * *other);
        }
    }

    /// The usual distance between the guesses and the real stars.
    fn distance(&self, ratings: &[Rating]) -> f64 {
        let mut total = 0.0;
        for rating in ratings {
            let miss = self.guess(rating.person, rating.film).clamp(1.0, 5.0) - rating.stars;
            total += (miss * miss) as f64;
        }
        (total / ratings.len() as f64).sqrt()
    }

    /// The five films with the highest guesses that this person has not rated.
    fn recommend(&self, person: usize, rated: &[usize]) -> Vec<(f32, usize)> {
        let seen: HashSet<usize> = rated.iter().copied().collect();
        let mut guesses: Vec<(f32, usize)> = (0..self.films.bias.len())
            .filter(|film| !seen.contains(film))
            .map(|film| (self.guess(person, film), film))
            .collect();
        guesses.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        guesses.truncate(5);
        guesses
    }
}

/// People and films have hidden tastes of 4 numbers. Films with low numbers are seen more.
fn make_ratings(people: usize, films: usize, count: usize, rng: &mut Rng) -> Vec<Rating> {
    let mut hidden =
        |count| -> Vec<f64> { (0..4 * count).map(|_| rng.unit() * 2.0 - 1.0).collect() };
    let tastes = hidden(people);
    let styles = hidden(films);
    let mut seen = HashSet::new();
    let mut ratings = Vec::new();
    for _ in 0..count {
        let person = rng.next() as usize % people;
        let limit = 1 + rng.next() as usize % films;
        let film = rng.next() as usize % limit;
        let mut liking = 3.2 + rng.unit() - 0.5;
        for i in 0..4 {
            liking += 1.2 * tastes[4 * person + i] * styles[4 * film + i];
        }
        if seen.insert((person, film)) {
            ratings.push(Rating {
                person,
                film,
                stars: (liking + 0.5).floor().clamp(1.0, 5.0) as f32,
            });
        }
    }
    ratings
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
    let ratings = make_ratings(people, films, count, &mut rng);
    let found = ratings.len();
    // One rating in ten is kept back to test the guesses.
    let mut training = Vec::new();
    let mut tests = Vec::new();
    let mut rated = vec![Vec::new(); people];
    let mut total = 0.0;
    for (place, rating) in ratings.into_iter().enumerate() {
        rated[rating.person].push(rating.film);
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
    let before = model.distance(&tests);
    let mut order: Vec<usize> = (0..training.len()).collect();
    for _ in 0..epochs {
        shuffle(&mut order, &mut rng);
        for &place in &order {
            model.learn(&training[place]);
        }
    }
    let asked = people.min(200);
    let mut stars = 0.0;
    let mut films_given = HashSet::new();
    for (person, rated) in rated[..asked].iter().enumerate() {
        for (guess, film) in model.recommend(person, rated) {
            stars += guess as f64;
            films_given.insert(film);
        }
    }
    println!(
        "matrix_factorization people={people} films={films} ratings={found} epochs={epochs} before={before:.4} fit={:.4} after={:.4} stars={:.4} given={}",
        model.distance(&training),
        model.distance(&tests),
        stars / (5 * asked) as f64,
        films_given.len()
    );
}
