//! Creates many short-lived objects that use default field values.
struct Options {
    width: i64,
    height: i64,
    title: String,
    scale: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            width: 80,
            height: 24,
            title: "untitled".to_string(),
            scale: 1.0,
        }
    }
}

fn area(options: &Options) -> f64 {
    (options.width * options.height) as f64 * options.scale
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0.0;
    let mut letters = 0;
    for i in 0..n {
        let plain = Options::default();
        let wide = Options {
            width: 100 + i % 50,
            scale: 0.5,
            ..Default::default()
        };
        total += area(&plain) + area(&wide);
        letters += plain.title.len() + wide.title.len();
    }
    println!("object_default_fields n={n} total={total:.1} letters={letters}");
}
