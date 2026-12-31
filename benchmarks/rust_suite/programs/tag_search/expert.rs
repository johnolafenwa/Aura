//! Finds pictures by their tags with one bit for each picture and tag.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

const PRIME: usize = 1000003;

fn main() {
    let pictures: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let searches: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 191 };
    // Two pictures share an id only when there are more of them than ids.
    let words = pictures.min(PRIME).div_ceil(64);
    let mut index = vec![vec![0u64; words]; 10];
    for picture in 0..pictures {
        for _ in 0..1 + rng.next() % 4 {
            let place = picture % PRIME;
            index[(rng.next() % 10) as usize][place / 64] |= 1 << (place % 64);
        }
    }
    let mut found = 0;
    let mut ids = 0;
    let mut subsets = 0;
    for search in 0..searches {
        let mut tag = || (rng.next() % 10) as usize;
        let (first, second, third) = (tag(), tag(), tag());
        let (a, b, c) = (
            &index[first][..words],
            &index[second][..words],
            &index[third][..words],
        );
        let mut outside = 0;
        for word in 0..words {
            let mut hits = match search % 3 {
                0 => a[word] & b[word] & !c[word],
                1 => (a[word] | b[word]) & c[word],
                _ => a[word] ^ b[word],
            };
            outside |= hits & !a[word];
            found += hits.count_ones();
            while hits != 0 {
                let place = word * 64 + hits.trailing_zeros() as usize;
                ids += place * 7 % PRIME;
                hits &= hits - 1;
            }
        }
        ids %= 1000000007;
        subsets += (outside == 0) as usize;
        let changed = rng.next() as usize % pictures % PRIME;
        index[third][changed / 64] |= 1 << (changed % 64);
        index[second][changed / 64] &= !(1 << (changed % 64));
    }
    println!("tag_search pictures={pictures} searches={searches} found={found} ids={ids} subsets={subsets}");
}
