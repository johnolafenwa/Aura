//! Use contiguous arenas for scopes and bindings. Reclaim the suffix
//! of the arenas when a call returns without creating any closures.
use std::rc::Rc;
const EXPERT: bool = true;
mod desk;
fn main() -> std::io::Result<()> {
    desk::run()
}

type Slot = usize;
struct Scope {
    parent: Option<usize>,
    first: usize,
    head: Option<Slot>,
}
struct Local<T> {
    name: Rc<str>,
    value: T,
    previous: Option<Slot>,
}
struct Frames<T> {
    scopes: Vec<Scope>,
    locals: Vec<Local<T>>,
}
impl<T> Frames<T> {
    fn new() -> Self {
        let mut scopes = Vec::with_capacity(64);
        scopes.push(Scope {
            parent: None,
            first: 0,
            head: None,
        });
        Self {
            scopes,
            locals: Vec::with_capacity(128),
        }
    }
    fn child(&mut self, parent: usize) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            first: self.locals.len(),
            head: None,
        });
        id
    }
    // Each lexical frame links only its own names. Assignments store a
    // resolved slot across RHS evaluation, even if the arenas reallocate.
    fn find(&self, mut cursor: Option<Slot>, key: &str) -> Option<Slot> {
        while let Some(i) = cursor {
            let local = &self.locals[i];
            if local.name.as_ref() == key {
                return Some(i);
            }
            cursor = local.previous;
        }
        None
    }
    fn insert(&mut self, env: usize, name: Rc<str>, value: T) -> bool {
        let previous = self.scopes[env].head;
        if self.find(previous, &name).is_some() {
            return false;
        }
        self.scopes[env].head = Some(self.locals.len());
        self.locals.push(Local {
            name,
            value,
            previous,
        });
        true
    }
    fn resolve(&self, mut env: usize, key: &str) -> Option<(Slot, &T)> {
        loop {
            let scope = &self.scopes[env];
            if let Some(i) = self.find(scope.head, key) {
                return Some((i, &self.locals[i].value));
            }
            env = scope.parent?;
        }
    }
    fn get_mut(&mut self, slot: Slot) -> &mut T {
        &mut self.locals[slot].value
    }
    fn get(&self, slot: &Slot) -> &T {
        &self.locals[*slot].value
    }
    fn release(&mut self, scope: usize) {
        self.locals.truncate(self.scopes[scope].first);
        self.scopes.truncate(scope)
    }
}
