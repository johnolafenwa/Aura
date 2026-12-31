//! The commands `check` and `seal`.

use crate::error::{self, Result};
use crate::model::{path_in, read_text, Input, Model};
use std::fmt::Write;
use std::path::Path;

/// What a line of a `.sums` file says about a file.
#[derive(Debug, PartialEq, Eq)]
struct Sum {
    /// Eight small hex digits.
    checksum: String,
    bytes: u64,
    name: String,
}

impl Sum {
    fn of(file: &Input) -> Sum {
        Sum {
            checksum: format!("{:08x}", crc32fast::hash(&file.data)),
            bytes: file.data.len() as u64,
            name: file.name.clone(),
        }
    }

    fn parse(line: &str) -> Option<Sum> {
        let mut fields = line.splitn(3, ' ');
        let (checksum, bytes, name) = (fields.next()?, fields.next()?, fields.next()?);
        Some(Sum {
            checksum: checksum.to_owned(),
            bytes: bytes.parse().ok()?,
            name: name.to_owned(),
        })
    }
}

fn sums_name(file: &str) -> String {
    format!("{file}.sums")
}

pub fn seal(folder: &Path, file: &str) -> Result<String> {
    let model = Model::open(folder, file)?;
    let mut text = String::new();
    for sum in model.files.iter().map(Sum::of) {
        writeln!(text, "{} {} {}", sum.checksum, sum.bytes, sum.name).expect("a String takes all");
    }
    let sums = sums_name(file);
    std::fs::write(path_in(folder, &sums), text).map_err(|_| error::io(&sums))?;
    Ok(format!("sealed files={}\n", model.files.len()))
}

pub fn check(folder: &Path, file: &str) -> Result<String> {
    let model = Model::open(folder, file)?;
    for tensor in &model.tensors {
        model.check_scales(tensor)?;
    }
    let found: Vec<Sum> = model.files.iter().map(Sum::of).collect();
    let sums = sums_name(file);
    let is_sealed = path_in(folder, &sums).exists();
    if is_sealed {
        let recorded = read_text(folder, &sums)?
            .split('\n')
            .filter(|line| !line.is_empty())
            .map(Sum::parse)
            .collect::<Option<Vec<Sum>>>()
            .ok_or_else(|| error::corrupt(&sums, "bad line"))?;
        for (place, sum) in found.iter().enumerate() {
            if recorded.get(place) != Some(sum) {
                return Err(error::checksum(&sum.name));
            }
        }
        if let Some(extra) = recorded.get(found.len()) {
            return Err(error::checksum(&extra.name));
        }
    }
    let mut out = String::new();
    for sum in &found {
        writeln!(
            out,
            "{} bytes={} crc32={}",
            sum.name, sum.bytes, sum.checksum
        )
        .expect("a String takes all");
    }
    let sealed = if is_sealed { "yes" } else { "no" };
    writeln!(
        out,
        "ok tensors={} files={} sealed={sealed}",
        model.tensors.len(),
        found.len()
    )
    .expect("a String takes all");
    Ok(out)
}
