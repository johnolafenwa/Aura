//! Reads scripts and runs their commands.

use crate::cleaner::{CleanOptions, Dedup};
use crate::error::{Error, Result};
use crate::options::{decimal, Options};
use crate::session::Session;
use crate::specials::{is_special_name, MAX_SPECIALS};
use crate::trainer::{TrainOptions, MAX_VOCAB};

enum Word {
    Quoted(Vec<u8>),
    Bare(Vec<u8>),
    Option(String, String),
}

/// Runs the commands of a script on the files of `dir` and gives their output.
pub fn run(script: &[u8], dir: &str) -> String {
    let mut session = Session::new(dir);
    let mut out = String::new();
    for line in script.split(|&byte| byte == b'\n') {
        match line.iter().find(|&&byte| byte != b' ') {
            None | Some(b'#') => continue,
            Some(_) => {}
        }
        match run_command(&mut session, line) {
            Ok(output) => out.push_str(&output),
            Err(error) => out.push_str(&format!("error {}\n", error.code())),
        }
    }
    out
}

fn split_words(line: &[u8]) -> Result<Vec<Word>> {
    let mut words = Vec::new();
    let mut rest = skip_spaces(line);
    while !rest.is_empty() {
        if let Some(quoted) = rest.strip_prefix(b"\"") {
            let (text, tail) = quoted_word(quoted)?;
            if !matches!(tail.first(), None | Some(b' ')) {
                return Err(Error::Syntax);
            }
            words.push(Word::Quoted(text));
            rest = tail;
        } else {
            let end = rest
                .iter()
                .position(|&byte| byte == b' ')
                .unwrap_or(rest.len());
            let (word, tail) = rest.split_at(end);
            if word.contains(&b'"') {
                return Err(Error::Syntax);
            }
            words.push(match word[1..].iter().position(|&byte| byte == b'=') {
                Some(at) => Word::Option(utf8(&word[..at + 1])?, utf8(&word[at + 2..])?),
                None => Word::Bare(word.to_vec()),
            });
            rest = tail;
        }
        rest = skip_spaces(rest);
    }
    Ok(words)
}

fn utf8(bytes: &[u8]) -> Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| Error::Syntax)
}

fn skip_spaces(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&byte| byte != b' ')
        .unwrap_or(bytes.len());
    &bytes[start..]
}

/// Reads the inside of a quoted word, and gives what follows its end.
fn quoted_word(mut rest: &[u8]) -> Result<(Vec<u8>, &[u8])> {
    let mut text = Vec::new();
    loop {
        match rest {
            [b'"', tail @ ..] => return Ok((text, tail)),
            [b'\\', b'x', high, low, tail @ ..] => {
                let digits = [*high, *low];
                text.push(hex(&digits)? as u8);
                rest = tail;
            }
            [b'\\', b'u', b'{', tail @ ..] => {
                let end = tail
                    .iter()
                    .position(|&byte| byte == b'}')
                    .ok_or(Error::Syntax)?;
                let c = char::from_u32(hex(&tail[..end])?).ok_or(Error::Syntax)?;
                text.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                rest = &tail[end + 1..];
            }
            [b'\\', escape, tail @ ..] => {
                text.push(match escape {
                    b'\\' => b'\\',
                    b'"' => b'"',
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    _ => return Err(Error::Syntax),
                });
                rest = tail;
            }
            [b'\\'] | [] => return Err(Error::Syntax),
            [byte, tail @ ..] => {
                text.push(*byte);
                rest = tail;
            }
        }
    }
}

/// The value of 1 to 6 hex digits.
fn hex(digits: &[u8]) -> Result<u32> {
    if !(1..=6).contains(&digits.len()) {
        return Err(Error::Syntax);
    }
    digits.iter().try_fold(0, |value, &digit| {
        let digit = char::from(digit).to_digit(16).ok_or(Error::Syntax)?;
        Ok(value * 16 + digit)
    })
}

/// Runs a command and gives what it prints.
fn run_command(session: &mut Session, line: &[u8]) -> Result<String> {
    let mut words = split_words(line)?.into_iter();
    let Some(Word::Bare(name)) = words.next() else {
        return Err(Error::Syntax);
    };
    let mut arguments = Vec::new();
    let mut given = Vec::new();
    for word in words {
        match word {
            Word::Quoted(text) | Word::Bare(text) => arguments.push(text),
            Word::Option(key, value) => given.push((key, value)),
        }
    }
    // The text of `write` and `encode` may be any bytes.
    let text = match name.as_slice() {
        b"write" | b"encode" => arguments.pop().ok_or(Error::Syntax)?,
        _ => Vec::new(),
    };
    let arguments: Vec<String> = arguments
        .iter()
        .map(|word| utf8(word))
        .collect::<Result<_>>()?;
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let output = match (name.as_slice(), arguments.as_slice()) {
        (b"write", [file]) => {
            Options::new(given, &[])?;
            session.write(file, &text)?;
            format!("wrote {file} bytes={}", text.len())
        }
        (b"show", [file]) => {
            Options::new(given, &[])?;
            return session.show(file);
        }
        (b"hash", [file]) => {
            Options::new(given, &[])?;
            session.hash(file)?
        }
        (b"clean", [input, output]) => session
            .clean(input, output, clean_options(given)?)?
            .to_string(),
        (b"train", [input, output]) => session
            .train(input, output, &train_options(given)?)?
            .to_string(),
        (b"load", [file]) => {
            Options::new(given, &[])?;
            session.load(file)?
        }
        (b"encode", []) => {
            Options::new(given, &[])?;
            session.encode(&text)?
        }
        (b"decode", ids) => {
            let ids: Vec<u64> = ids
                .iter()
                .map(|id| decimal(id))
                .collect::<Option<_>>()
                .ok_or(Error::Syntax)?;
            let options = Options::new(given, &["skip_special"])?;
            session.decode(&ids, options.flag("skip_special")?)?
        }
        (b"encode_file", [input, output]) => {
            check_tasks(given)?;
            session.encode_file(input, output)?.to_string()
        }
        (b"decode_file", [input, output]) => {
            check_tasks(given)?;
            session.decode_file(input, output)?.to_string()
        }
        (b"quality", [input]) => {
            check_tasks(given)?;
            session.quality(input)?.to_string()
        }
        _ => return Err(Error::Syntax),
    };
    Ok(output + "\n")
}

/// Checks the number of tasks. Nothing that is printed or written depends on
/// it, so the work is always spread over all processors.
fn check_tasks(given: Vec<(String, String)>) -> Result<()> {
    Options::new(given, &["tasks"])?.number("tasks", 4, 1..=64)?;
    Ok(())
}

fn clean_options(given: Vec<(String, String)>) -> Result<CleanOptions> {
    let known = [
        "lowercase",
        "min_chars",
        "max_chars",
        "min_letters",
        "dedup",
        "threshold",
    ];
    let options = Options::new(given, &known)?;
    let default = CleanOptions::default();
    Ok(CleanOptions {
        lowercase: options.flag("lowercase")?,
        min_chars: options.number("min_chars", default.min_chars, 1..=u64::MAX)?,
        max_chars: options.number("max_chars", default.max_chars, 1..=u64::MAX)?,
        min_letters: options.number("min_letters", default.min_letters, 0..=1000)?,
        dedup: match options.text("dedup") {
            None => default.dedup,
            Some("none") => Dedup::None,
            Some("exact") => Dedup::Exact,
            Some("near") => Dedup::Near,
            Some(_) => return Err(Error::Option),
        },
        threshold: options.number("threshold", default.threshold, 1..=100)?,
    })
}

fn train_options(given: Vec<(String, String)>) -> Result<TrainOptions> {
    let options = Options::new(given, &["vocab", "min_frequency", "special"])?;
    let default = TrainOptions::default();
    let special: Vec<String> = match options.text("special") {
        None => default.special,
        Some("") => Vec::new(),
        Some(list) => list.split(',').map(str::to_string).collect(),
    };
    let is_repeated = |at: usize| special[..at].contains(&special[at]);
    let valid = special.len() <= MAX_SPECIALS
        && special.iter().all(|name| is_special_name(name))
        && !(0..special.len()).any(is_repeated);
    if !valid {
        return Err(Error::Option);
    }
    let least = special.len() as u64 + 256;
    Ok(TrainOptions {
        vocab: options.number("vocab", default.vocab as u64, least..=MAX_VOCAB as u64)? as usize,
        min_frequency: options.number("min_frequency", default.min_frequency, 1..=u64::MAX)?,
        special,
    })
}
