//! An ordered key-value store in one file, with redb. It loads random keys in twenty
//! commits, updates and deletes some, opens the file again, and then reads single
//! keys and ranges. Each commit applies its changes in key order, and values are
//! written straight into the page.
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};

const TABLE: TableDefinition<i64, &[u8]> = TableDefinition::new("items");
const COMMITS: usize = 20;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn value_length(seed: i64) -> usize {
    20 * (1 + seed as usize % 7)
}

/// Writes the seed in 20 digits, then repeats them to the end.
fn fill_value(mut seed: i64, value: &mut [u8]) {
    for digit in value[..20].iter_mut().rev() {
        *digit = b'0' + (seed % 10) as u8;
        seed /= 10;
    }
    let (digits, rest) = value.split_at_mut(20);
    for copy in rest.chunks_exact_mut(20) {
        copy.copy_from_slice(digits);
    }
}

/// Applies changes in key order. For equal keys the last change counts; no seed
/// means the key is removed.
fn apply(store: &Database, changes: &mut Vec<(i64, Option<i64>)>) -> Result<(), redb::Error> {
    changes.sort_by_key(|change| change.0);
    let write = store.begin_write()?;
    {
        let mut table = write.open_table(TABLE)?;
        for (i, &(key, seed)) in changes.iter().enumerate() {
            if changes.get(i + 1).is_some_and(|next| next.0 == key) {
                continue;
            }
            match seed {
                Some(seed) => {
                    let mut value = table.insert_reserve(key, value_length(seed))?;
                    fill_value(seed, value.as_mut());
                }
                None => {
                    table.remove(key)?;
                }
            }
        }
    }
    write.commit()?;
    changes.clear();
    Ok(())
}

fn write_store(path: &str, n: usize) -> Result<(), redb::Error> {
    let store = Database::create(path)?;
    let mut changes = Vec::with_capacity(n / 2 + 1);
    let mut rng = Rng { state: 101 };
    for commit in 0..COMMITS {
        for _ in n * commit / COMMITS..n * (commit + 1) / COMMITS {
            let key = rng.next();
            changes.push((key, Some(rng.next())));
        }
        apply(&store, &mut changes)?;
    }
    let mut again = Rng { state: 101 };
    for i in 0..n {
        let key = again.next();
        let seed = again.next();
        if i % 4 == 0 {
            changes.push((key, None));
        } else if i % 4 == 1 {
            changes.push((key, Some(seed / 2)));
        }
    }
    apply(&store, &mut changes)
}

fn read_store(path: &str, n: usize) -> Result<String, redb::Error> {
    let store = Database::open(path)?;
    let mut rng = Rng { state: 101 };
    let (mut found, mut bytes, mut sum) = (0, 0, 0);
    let read = store.begin_read()?;
    let table = read.open_table(TABLE)?;
    for _ in 0..n {
        let key = rng.next();
        rng.next();
        if let Some(entry) = table.get(key)? {
            let value = entry.value();
            found += 1;
            bytes += value.len();
            sum += value[value.len() - 1] as i64;
        }
    }
    let (mut scanned, mut scan_sum) = (0, 0);
    for _ in 0..n / 100 {
        for entry in table.range(rng.next()..)?.take(100) {
            let (key, value) = entry?;
            scanned += 1;
            scan_sum += key.value() % 1000 + value.value().len() as i64;
        }
    }
    Ok(format!(
        "keys={} found={found} bytes={bytes} sum={sum} scanned={scanned} scan_sum={scan_sum}",
        table.len()?
    ))
}

fn main() -> Result<(), redb::Error> {
    let path = std::env::args().nth(1).unwrap() + "/store.db";
    let n: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    write_store(&path, n)?;
    println!("redb_store inserts={n} {}", read_store(&path, n)?);
    Ok(())
}
