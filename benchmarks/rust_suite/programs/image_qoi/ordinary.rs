//! Encodes an image in the QOI format and decodes it again, from the
//! specification.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Flat areas, gradients and noise, with a soft edge in the alpha channel.
fn generate(width: i64, height: i64) -> Vec<u8> {
    let mut rng = Rng { state: 113 };
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let tile = x / 64 + y / 64 * 7;
            let (mut red, mut green, mut blue) = (tile * 37, tile * 91, tile * 53);
            match tile % 4 {
                1 => (red, green) = (x + y, x / 2),
                2 => {
                    let noise = rng.next();
                    (red, green, blue) = (noise, noise / 256, noise / 65536);
                }
                3 => green = x * 3 + rng.next() % 5,
                _ => {}
            }
            let alpha = if x > 16 { 255 } else { x * 15 };
            pixels.extend([red as u8, green as u8, blue as u8, alpha as u8]);
        }
    }
    pixels
}

#[derive(Clone, Copy, PartialEq)]
struct Pixel {
    red: u8,
    green: u8,
    blue: u8,
    alpha: u8,
}

const EMPTY: Pixel = Pixel {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};
const BLACK: Pixel = Pixel {
    alpha: 255,
    ..EMPTY
};

fn slot(pixel: Pixel) -> usize {
    (usize::from(pixel.red) * 3
        + usize::from(pixel.green) * 5
        + usize::from(pixel.blue) * 7
        + usize::from(pixel.alpha) * 11)
        % 64
}

/// A byte's change as a signed number: 255 to 0 is a change of 1.
fn change(from: u8, to: u8) -> i32 {
    i32::from(to.wrapping_sub(from) as i8)
}

fn encode(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = b"qoif".to_vec();
    out.extend((width as u32).to_be_bytes());
    out.extend((height as u32).to_be_bytes());
    out.extend([4, 0]);
    let mut seen = [EMPTY; 64];
    let mut last = BLACK;
    let mut run = 0;
    let count = width * height;
    for (index, bytes) in pixels.chunks_exact(4).enumerate() {
        let pixel = Pixel {
            red: bytes[0],
            green: bytes[1],
            blue: bytes[2],
            alpha: bytes[3],
        };
        if pixel == last {
            run += 1;
            if run == 62 || index == count - 1 {
                out.push(192 + run - 1);
                run = 0;
            }
            continue;
        }
        if run > 0 {
            out.push(192 + run - 1);
            run = 0;
        }
        let position = slot(pixel);
        if seen[position] == pixel {
            out.push(position as u8);
        } else {
            seen[position] = pixel;
            if pixel.alpha != last.alpha {
                out.extend([255, pixel.red, pixel.green, pixel.blue, pixel.alpha]);
            } else {
                let red = change(last.red, pixel.red);
                let green = change(last.green, pixel.green);
                let blue = change(last.blue, pixel.blue);
                let small = -2..=1;
                let near = -8..=7;
                if small.contains(&red) && small.contains(&green) && small.contains(&blue) {
                    out.push((64 + (red + 2) * 16 + (green + 2) * 4 + blue + 2) as u8);
                } else if (-32..=31).contains(&green)
                    && near.contains(&(red - green))
                    && near.contains(&(blue - green))
                {
                    out.push((128 + green + 32) as u8);
                    out.push(((red - green + 8) * 16 + blue - green + 8) as u8);
                } else {
                    out.extend([254, pixel.red, pixel.green, pixel.blue]);
                }
            }
        }
        last = pixel;
    }
    out.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    out
}

fn moved(value: u8, by: i32) -> u8 {
    value.wrapping_add(by as u8)
}

fn decode(data: &[u8]) -> Vec<u8> {
    let width = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
    let height = u32::from_be_bytes(data[8..12].try_into().unwrap()) as usize;
    let mut pixels = Vec::with_capacity(width * height * 4);
    let mut seen = [EMPTY; 64];
    let mut pixel = BLACK;
    let mut at = 14;
    while pixels.len() < width * height * 4 {
        let tag = data[at];
        let bits = i32::from(tag);
        let mut repeat = 1;
        at += 1;
        match tag {
            254 | 255 => {
                pixel.red = data[at];
                pixel.green = data[at + 1];
                pixel.blue = data[at + 2];
                at += 3;
                if tag == 255 {
                    pixel.alpha = data[at];
                    at += 1;
                }
            }
            0..=63 => pixel = seen[usize::from(tag)],
            64..=127 => {
                pixel.red = moved(pixel.red, bits / 16 % 4 - 2);
                pixel.green = moved(pixel.green, bits / 4 % 4 - 2);
                pixel.blue = moved(pixel.blue, bits % 4 - 2);
            }
            128..=191 => {
                let green = bits % 64 - 32;
                let rest = i32::from(data[at]);
                at += 1;
                pixel.red = moved(pixel.red, green - 8 + rest / 16);
                pixel.green = moved(pixel.green, green);
                pixel.blue = moved(pixel.blue, green - 8 + rest % 16);
            }
            _ => repeat = tag % 64 + 1,
        }
        seen[slot(pixel)] = pixel;
        for _ in 0..repeat {
            pixels.extend([pixel.red, pixel.green, pixel.blue, pixel.alpha]);
        }
    }
    pixels
}

fn main() {
    let turns: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let (width, height) = (800, 600);
    let pixels = generate(width, height);
    let mut encoded = Vec::new();
    let mut same = 0;
    for _ in 0..turns {
        encoded = encode(&pixels, width as usize, height as usize);
        same += usize::from(decode(&encoded) == pixels);
    }
    println!(
        "image_qoi turns={turns} same={same} encoded={}",
        encoded.len()
    );
}
