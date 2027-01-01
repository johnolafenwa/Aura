use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    fs, io,
};
mod compose;
mod editor;
mod output;
mod reader;
mod source;
mod validate;
pub use compose::*;
use source::*;

type Result<T> = std::result::Result<T, &'static str>;
fn require(cond: bool, failure: &'static str) -> Result<()> {
    if cond {
        Ok(())
    } else {
        Err(failure)
    }
}
fn number(token: &str, low: usize, high: usize) -> Result<usize> {
    require(
        !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()),
        "syntax",
    )?;
    let n = token.parse().map_err(|_| "range")?;
    require((low..=high).contains(&n), "range")?;
    Ok(n)
}
fn generate(count: usize) -> String {
    let mut source=String::from("PAGE 184 124 6 2 8\nSTYLE title body face=bold before=3 after=2 keep=1\nSTYLE prose body align=justify indent=5 minimum=2 after=2\nSTYLE data body face=mono align=right\n");
    let terms = [
        "market", "daily", "pears", "apples", "crates", "offer", "local", "ripe", "green", "store",
        "fresh", "sales", "stock", "price", "north", "supply",
    ];
    let mut state = 97u64;
    let mut draw = |out: &mut String, n| {
        for _ in 0..n {
            state = state * 48271 % 2147483647;
            out.push(' ');
            if state % 11 == 0 {
                out.push('*')
            } else if state % 13 == 0 {
                out.push('=')
            }
            out.push_str(terms[state as usize % 16]);
        }
    };
    for i in 0..count {
        writeln!(source, "H 1 item{i} title Weekly market note {i}").unwrap();
        source.push_str("P prose");
        draw(&mut source, 24);
        write!(source, " Details@item{i}\nITEM prose -").unwrap();
        draw(&mut source, 12);
        writeln!(
            source,
            "\nTABLE data 3,2,2\nROW Stock | Units | Price\nROW Batch{i} | {} | {}\nEND\nRULE 1",
            1 + i % 95,
            3 + i % 79
        )
        .unwrap();
    }
    source
}
fn execute(input: &str, mode: &str, args: &[String], other: &str) -> Result<String> {
    let doc = source::parse(input)?;
    let pages = compose::layout(&doc)?;
    pages.validate(&doc)?;
    match mode {
        "check" => Ok(pages.summary()),
        "render" => Ok(pages.render()),
        "html" => Ok(doc.html()),
        "ps" => Ok(pages.postscript()),
        "compare" => {
            let doc2 = source::parse(other)?;
            let second = compose::layout(&doc2)?;
            second.validate(&doc2)?;
            Ok(pages.compare(&second))
        }
        _ => pages.query(mode, args),
    }
}
pub fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "document_layout N | MODE FILE [args]",
        )
    };
    let result = match args.as_slice() {
        [count] => execute(
            &generate(number(count, 1, 10000).map_err(|_| usage())?),
            "check",
            &[],
            "",
        ),
        [mode, path, rest @ ..] => {
            let required = match mode.as_str() {
                "render" | "check" | "text" | "outline" | "links" | "preflight" | "html" | "ps" => {
                    0
                }
                "inspect" | "compare" | "contents" | "impose" | "svg" => 1,
                "select" | "coverage" | "expand" => 2,
                "hit" | "caret" => 3,
                "find" if !rest.is_empty() => rest.len(),
                "navigate" if rest.len() > 1 => rest.len(),
                _ => return Err(usage()),
            };
            if rest.len() != required {
                return Err(usage());
            }
            let other = if mode == "compare" {
                fs::read_to_string(&rest[0])?
            } else {
                String::new()
            };
            execute(&fs::read_to_string(path)?, mode, rest, &other)
        }
        _ => return Err(usage()),
    };
    match result {
        Ok(output) => print!("{output}"),
        Err(e) => println!("error {e}"),
    };
    Ok(())
}
