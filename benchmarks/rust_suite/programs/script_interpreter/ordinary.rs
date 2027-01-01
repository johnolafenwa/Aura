//! DeskScript tree interpreter with dictionary-backed lexical environments.
use std::{collections::HashMap, rc::Rc};
const EXPERT: bool = false;
mod desk;
fn main() -> std::io::Result<()> {
    desk::run()
}

type Slot = (usize, Rc<str>);
struct Scope<T> {
    parent: Option<usize>,
    names: HashMap<Rc<str>, T>,
}
struct Frames<T>(Vec<Scope<T>>);
impl<T> Frames<T> {
    fn new() -> Self {
        Self(vec![Scope {
            parent: None,
            names: HashMap::new(),
        }])
    }
    fn child(&mut self, parent: usize) -> usize {
        let id = self.0.len();
        self.0.push(Scope {
            parent: Some(parent),
            names: HashMap::new(),
        });
        id
    }
    fn insert(&mut self, env: usize, name: Rc<str>, value: T) -> bool {
        use std::collections::hash_map::Entry;
        match self.0[env].names.entry(name) {
            Entry::Occupied(_) => false,
            Entry::Vacant(slot) => {
                slot.insert(value);
                true
            }
        }
    }
    fn resolve(&self, mut env: usize, key: &str) -> Option<(Slot, &T)> {
        loop {
            let scope = &self.0[env];
            if let Some((name, value)) = scope.names.get_key_value(key) {
                return Some(((env, name.clone()), value));
            }
            env = scope.parent?;
        }
    }
    fn get_mut(&mut self, (id, key): Slot) -> &mut T {
        self.0[id].names.get_mut(&key).unwrap()
    }
    fn get(&self, (id, key): &Slot) -> &T {
        &self.0[*id].names[key]
    }
    // Ordinary scopes live as long as the evaluation.
    fn release(&mut self, _scope: usize) {}
}
