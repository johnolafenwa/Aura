//! The XML reader adapter for an owned Aura file resource.

use std::io::{self, BufReader, Read};

use crate::runtime_value::FileValue;
use crate::xml_codec::XmlReader;

pub struct FileAdapter(FileValue);

impl Read for FileAdapter {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        let requested = output.len().min(16_384) as i64;
        let Some(chunk) = self.0.read_chunk(requested)? else {
            return Ok(0);
        };
        output[..chunk.len()].copy_from_slice(&chunk);
        Ok(chunk.len())
    }
}

/// Takes ownership of an Aura file and reads XML at its current position.
pub fn read_file(file: FileValue) -> XmlReader<BufReader<FileAdapter>> {
    XmlReader::new(BufReader::new(FileAdapter(file)))
}

#[cfg(test)]
#[path = "xml_file_tests.rs"]
mod tests;
