//! Maintain secondary indexes during writes and replay. Short forms fit
//! on the stack and need no allocation or hashing.
mod desk;
const INDEXED: bool = true;

struct Fields<'a> {
    pairs: [(&'a str, &'a str); 7],
    used: usize,
}

impl<'a> Fields<'a> {
    fn new() -> Self {
        Self {
            pairs: [("", ""); 7],
            used: 0,
        }
    }
    fn len(&self) -> usize {
        self.used
    }
    fn get(&self, key: &str) -> Option<&'a str> {
        self.pairs[..self.used]
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    }
    fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    // Reject any extra field, including duplicates. The widest valid
    // request is a report with seven parameters.
    fn insert(&mut self, key: &'a str, value: &'a str) -> Option<&'a str> {
        if self.used == self.pairs.len() {
            return Some(value);
        }
        if let Some(old) = self.get(key) {
            return Some(old);
        }
        self.pairs[self.used] = (key, value);
        self.used += 1;
        None
    }
}
impl<'a> std::ops::Index<&str> for Fields<'a> {
    type Output = &'a str;
    fn index(&self, key: &str) -> &Self::Output {
        &self.pairs[..self.used]
            .iter()
            .find(|(k, _)| *k == key)
            .expect("validated form")
            .1
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    desk::run().await
}
