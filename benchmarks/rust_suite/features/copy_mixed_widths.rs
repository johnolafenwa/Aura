//! Reads records whose fields have different sizes.
#[derive(Clone, Copy)]
struct Reading {
    sensor: u8,
    flag: bool,
    count: i32,
    level: f32,
    time: i64,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 47;
    let mut readings = Vec::new();
    for i in 0..n {
        seed = step(seed);
        readings.push(Reading {
            sensor: (seed % 200) as u8,
            flag: seed % 3 == 0,
            count: (seed % 5000) as i32,
            level: (seed % 64) as f32 / 4.0,
            time: i,
        });
    }
    let mut counts = 0;
    let mut levels = 0.0;
    let mut times = 0;
    for _ in 0..3 {
        for reading in &readings {
            if reading.flag {
                counts += reading.count as i64 + reading.sensor as i64;
                levels += reading.level as f64;
            } else {
                times += reading.time % 13;
            }
        }
    }
    println!("copy_mixed_widths n={n} counts={counts} levels={levels:.2} times={times}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
