//! Hashes a buffer with BLAKE3, written from the specification in scalar code.
const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const PARENT: u32 = 4;
const ROOT: u32 = 8;
const CHUNK_BYTES: usize = 1024;
const INITIAL: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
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

fn mix(v: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, x: u32, y: u32) {
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(12);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
    v[d] = (v[d] ^ v[a]).rotate_right(8);
    v[c] = v[c].wrapping_add(v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(7);
}

fn permute(m: &[u32; 16]) -> [u32; 16] {
    [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8].map(|from| m[from])
}

fn compress(
    chaining: &[u32; 8],
    block: &[u32; 16],
    counter: u64,
    length: u32,
    flags: u32,
) -> [u32; 8] {
    let mut v = [0; 16];
    v[..8].copy_from_slice(chaining);
    v[8..12].copy_from_slice(&INITIAL[..4]);
    v[12..].copy_from_slice(&[counter as u32, (counter >> 32) as u32, length, flags]);
    let mut m = *block;
    for _ in 0..7 {
        mix(&mut v, 0, 4, 8, 12, m[0], m[1]);
        mix(&mut v, 1, 5, 9, 13, m[2], m[3]);
        mix(&mut v, 2, 6, 10, 14, m[4], m[5]);
        mix(&mut v, 3, 7, 11, 15, m[6], m[7]);
        mix(&mut v, 0, 5, 10, 15, m[8], m[9]);
        mix(&mut v, 1, 6, 11, 12, m[10], m[11]);
        mix(&mut v, 2, 7, 8, 13, m[12], m[13]);
        mix(&mut v, 3, 4, 9, 14, m[14], m[15]);
        m = permute(&m);
    }
    std::array::from_fn(|i| v[i] ^ v[i + 8])
}

fn read_block(data: &[u8]) -> [u32; 16] {
    let mut bytes = [0; 64];
    bytes[..data.len()].copy_from_slice(data);
    std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()))
}

fn hash_chunk(chunk: &[u8], number: u64, root: u32) -> [u32; 8] {
    let mut chaining = INITIAL;
    let mut rest = chunk;
    let mut flags = CHUNK_START;
    while rest.len() > 64 {
        chaining = compress(&chaining, &read_block(&rest[..64]), number, 64, flags);
        flags = 0;
        rest = &rest[64..];
    }
    let flags = flags | CHUNK_END | root;
    compress(
        &chaining,
        &read_block(rest),
        number,
        rest.len() as u32,
        flags,
    )
}

fn hash_parent(left: &[u32; 8], right: &[u32; 8], root: u32) -> [u32; 8] {
    let mut block = [0; 16];
    block[..8].copy_from_slice(left);
    block[8..].copy_from_slice(right);
    compress(&INITIAL, &block, 0, 64, PARENT | root)
}

fn hash(data: &[u8]) -> [u32; 8] {
    if data.len() <= CHUNK_BYTES {
        return hash_chunk(data, 0, ROOT);
    }
    let last = data.len().div_ceil(CHUNK_BYTES) - 1;
    // One finished subtree per set bit in the number of chunks hashed so far.
    let mut stack: Vec<[u32; 8]> = Vec::new();
    for number in 0..last {
        let start = number * CHUNK_BYTES;
        let mut node = hash_chunk(&data[start..start + CHUNK_BYTES], number as u64, 0);
        let mut total = number + 1;
        while total % 2 == 0 {
            node = hash_parent(&stack.pop().unwrap(), &node, 0);
            total /= 2;
        }
        stack.push(node);
    }
    let mut node = hash_chunk(&data[last * CHUNK_BYTES..], last as u64, 0);
    while stack.len() > 1 {
        node = hash_parent(&stack.pop().unwrap(), &node, 0);
    }
    hash_parent(&stack.pop().unwrap(), &node, ROOT)
}

fn to_hex(digest: &[u32; 8]) -> String {
    digest
        .iter()
        .map(|word| format!("{:08x}", word.swap_bytes()))
        .collect()
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 19 };
    let block: Vec<u8> = (0..100000).map(|_| (rng.next() % 256) as u8).collect();
    let data = block.repeat(size);
    let long = to_hex(&hash(&data));
    let mut folded = 0;
    for turn in 0..size * 6000 {
        let start = turn % 90000;
        folded ^= hash(&data[start..start + turn % 200])[0];
    }
    println!(
        "blake3_hash bytes={} digest={long} short={folded}",
        data.len()
    );
}
