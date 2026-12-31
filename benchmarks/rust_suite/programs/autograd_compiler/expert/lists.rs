//! Keeps each list of numbers once, so that nodes hold and compare ids.

use hashbrown::HashTable;

/// The number of a list. Equal lists have equal ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListId(u32);

#[derive(Clone, Copy)]
struct Span {
    start: u32,
    length: u32,
    product: u32,
}

#[derive(Default)]
pub struct Lists {
    items: Vec<u32>,
    spans: Vec<Span>,
    table: HashTable<u32>,
}

/// Mixes a number into a hash.
pub fn mix(hash: u64, value: u64) -> u64 {
    (hash ^ value)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .rotate_left(29)
}

fn hash_of(list: &[u32]) -> u64 {
    list.iter()
        .fold(list.len() as u64, |hash, &x| mix(hash, x.into()))
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

impl ListId {
    pub fn number(self) -> u32 {
        self.0
    }
}

impl Lists {
    pub fn id(&mut self, list: &[u32]) -> ListId {
        let Lists {
            items,
            spans,
            table,
        } = self;
        let of = |id: u32| {
            let span = spans[id as usize];
            &items[span.start as usize..][..span.length as usize]
        };
        let hash = hash_of(list);
        if let Some(&id) = table.find(hash, |&id| of(id) == list) {
            return ListId(id);
        }
        let id = spans.len() as u32;
        table.insert_unique(hash, id, |&id| hash_of(of(id)));
        spans.push(Span {
            start: items.len() as u32,
            length: list.len() as u32,
            product: list.iter().fold(1, |n: u32, &x| n.wrapping_mul(x)),
        });
        items.extend_from_slice(list);
        ListId(id)
    }

    pub fn get(&self, id: ListId) -> &[u32] {
        let span = self.spans[id.0 as usize];
        &self.items[span.start as usize..][..span.length as usize]
    }

    /// The number of elements of a tensor with this shape.
    pub fn size(&self, shape: ListId) -> usize {
        self.spans[shape.0 as usize].product as usize
    }
}
