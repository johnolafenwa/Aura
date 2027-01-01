//! Changes copy objects in place in a list that is a field.
#[derive(Clone, Copy)]
struct Pixel {
    red: u8,
    green: u8,
    blue: u8,
}

struct Picture {
    pixels: Vec<Pixel>,
}

impl Picture {
    fn invert(&mut self) {
        for pixel in &mut self.pixels {
            *pixel = Pixel {
                red: 255 - pixel.red,
                green: 255 - pixel.green,
                blue: 255 - pixel.blue,
            };
        }
    }

    fn darken(&mut self) {
        for pixel in &mut self.pixels {
            pixel.red /= 2;
            pixel.blue /= 2;
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 53;
    let mut picture = Picture { pixels: Vec::new() };
    for _ in 0..n {
        seed = step(seed);
        picture.pixels.push(Pixel {
            red: (seed % 256) as u8,
            green: (seed / 256 % 256) as u8,
            blue: (seed / 65536 % 256) as u8,
        });
    }
    for _ in 0..4 {
        picture.invert();
        picture.darken();
    }
    let mut red = 0;
    let mut green = 0;
    let mut blue = 0;
    for pixel in &picture.pixels {
        red += pixel.red as i64;
        green += pixel.green as i64;
        blue += pixel.blue as i64;
    }
    println!("copy_in_mut_loop n={n} red={red} green={green} blue={blue}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
