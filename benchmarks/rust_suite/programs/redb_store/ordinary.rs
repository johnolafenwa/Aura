//! An ordered key-value store in one file, with redb as its documentation shows it.
//! It loads random keys in twenty commits, updates and deletes some, opens the file
//! again, and then reads single keys and ranges.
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

fn value_for(seed: i64) -> Vec<u8> {
    format!("{seed:020}").repeat(1 + seed as usize % 7).into_bytes()
}

fn write_store(path: &str, n: usize) -> Result<(), redb::Error> {
    let store = Database::create(path)?;
    let mut rng = Rng { state: 101 };
    for commit in 0..COMMITS {
        let write = store.begin_write()?;
        {
            let mut table = write.open_table(TABLE)?;
            for _ in n * commit / COMMITS..n * (commit + 1) / COMMITS {
                let key = rng.next();
                table.insert(key, value_for(rng.next()).as_slice())?;
            }
        }
        write.commit()?;
    }
    let mut again = Rng { state: 101 };
    let write = store.begin_write()?;
    {
        let mut table = write.open_table(TABLE)?;
        for i in 0..n {
            let key = again.next();
            let seed = again.next();
            if i % 4 == 0 {
                table.remove(key)?;
            } else if i % 4 == 1 {
                table.insert(key, value_for(seed / 2).as_slice())?;
            }
        }
    }
    write.commit()?;
    Ok(())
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
