//! A register keeps people, each with a name and a list of visits.
struct Person {
    name: String,
    visits: Vec<i64>,
}

struct Register {
    people: Vec<Person>,
}

impl Register {
    fn join(&mut self, name: String) {
        self.people.push(Person {
            name,
            visits: Vec::new(),
        });
    }

    fn visit(&mut self, who: usize, day: i64) {
        self.people[who].visits.push(day);
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut register = Register { people: Vec::new() };
    let mut seed = 13;
    for i in 0..n {
        if i % 4 == 0 {
            register.join(format!("person{i}"));
        }
        seed = step(seed);
        register.visit((seed % register.people.len() as i64) as usize, i);
    }
    let mut busiest = 0;
    let mut letters = 0;
    let mut last_days = 0;
    for person in &register.people {
        busiest = busiest.max(person.visits.len());
        letters += person.name.len();
        if let Some(day) = person.visits.last() {
            last_days += day % 7;
        }
    }
    println!("object_with_text_list n={n} people={} busiest={busiest} letters={letters} days={last_days}", register.people.len());
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
