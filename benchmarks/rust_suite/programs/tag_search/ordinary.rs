//! Finds pictures by their tags with sets: all of these, any of those, none of the others.
use std::collections::{HashMap, HashSet};

const TAGS: [&str; 10] = [
    "sea", "city", "snow", "people", "night", "forest", "animal", "food", "sport", "sky",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn tag(&mut self) -> &'static str {
        TAGS[(self.next() % 10) as usize]
    }
}

fn make_index(pictures: i64, rng: &mut Rng) -> HashMap<String, HashSet<i64>> {
    let mut index: HashMap<String, HashSet<i64>> = HashMap::new();
    for tag in TAGS {
        index.insert(tag.to_string(), HashSet::new());
    }
    for picture in 0..pictures {
        for _ in 0..1 + rng.next() % 4 {
            index
                .get_mut(rng.tag())
                .unwrap()
                .insert(picture * 7 % 1000003);
        }
    }
    index
}

fn main() {
    let pictures: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let searches: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 191 };
    let mut index = make_index(pictures, &mut rng);
    let mut found = 0;
    let mut ids = 0;
    let mut subsets = 0;
    for search in 0..searches {
        let (first, second, third) = (rng.tag(), rng.tag(), rng.tag());
        let hits: HashSet<i64> = match search % 3 {
            0 => &(&index[first] & &index[second]) - &index[third],
            1 => &(&index[first] | &index[second]) & &index[third],
            _ => &index[first] ^ &index[second],
        };
        found += hits.len();
        for id in &hits {
            ids = (ids + id) % 1000000007;
        }
        if hits.is_subset(&index[first]) {
            subsets += 1;
        }
        // The picture that matched is given another tag, and loses one.
        let changed = rng.next() % pictures * 7 % 1000003;
        index.get_mut(third).unwrap().insert(changed);
        index.get_mut(second).unwrap().remove(&changed);
    }
    println!("tag_search pictures={pictures} searches={searches} found={found} ids={ids} subsets={subsets}");
}
