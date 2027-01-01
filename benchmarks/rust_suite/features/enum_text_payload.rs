//! Moves texts out of enum values into lists.
enum Command {
    Say(String),
    Move(i64),
    Stop,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut commands = Vec::new();
    let mut seed = 13;
    for _ in 0..n {
        seed = step(seed);
        commands.push(match seed / 32 % 3 {
            0 => Command::Say(format!("line {}", seed % 1000)),
            1 => Command::Move(seed % 100),
            _ => Command::Stop,
        });
    }
    let mut said = Vec::new();
    let mut steps = 0;
    let mut stops = 0;
    for command in commands {
        match command {
            Command::Say(text) => said.push(text),
            Command::Move(count) => steps += count,
            Command::Stop => stops += 1,
        }
    }
    let letters: usize = said.iter().map(|text| text.len()).sum();
    println!(
        "enum_text_payload n={n} said={} letters={letters} steps={steps} stops={stops}",
        said.len()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
