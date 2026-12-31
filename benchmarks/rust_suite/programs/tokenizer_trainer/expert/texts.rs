//! Many texts kept in a few buffers, so that reading or decoding a corpus
//! does not make a string for each document.

/// Texts one after the other in one buffer.
#[derive(Default)]
pub struct Block {
    pub text: String,
    /// Where each text ends.
    pub ends: Vec<usize>,
}

impl Block {
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let text = &self.text[start..end];
            start = end;
            text
        })
    }
}

/// All texts of the blocks, in order.
pub fn list(blocks: &[Block]) -> Vec<&str> {
    let mut all = Vec::with_capacity(blocks.iter().map(|block| block.ends.len()).sum());
    for block in blocks {
        all.extend(block.iter());
    }
    all
}
