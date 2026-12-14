//! Shared Zstandard framing for buffers, file streams and tar archives.

use std::io::{self, BufReader, Read, Write};

/// The largest permitted window is 2^27 bytes, independent of output size.
const WINDOW_LOG_MAX: u32 = 27;

pub(crate) struct Decoder<R: Read> {
    inner: zstd::Decoder<'static, BufReader<R>>,
    remaining: u64,
    limit: u64,
    exceeded: bool,
}

impl<R: Read> Decoder<R> {
    pub(crate) fn new(input: R, limit: u64) -> io::Result<Self> {
        let mut inner = zstd::Decoder::new(input)?;
        inner.window_log_max(WINDOW_LOG_MAX)?;
        Ok(Self {
            inner,
            remaining: limit,
            limit,
            exceeded: false,
        })
    }

    fn decode(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf).map_err(|err| {
            // The small library build omits C error strings. Keep actual
            // file errors distinct from malformed or unsupported frames.
            if err.get_ref().is_some_and(|cause| cause.is::<zstd::Error>()) {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid or unsupported Zstandard frame",
                )
            } else {
                err
            }
        })
    }
}

impl<R: Read> Read for Decoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            // At an exact fit, still validate the trailer and check for another
            // frame. Never expose a probe byte or resume after an overrun.
            if !self.exceeded && self.decode(&mut [0])? == 0 {
                return Ok(0);
            }
            self.exceeded = true;
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("Zstandard output exceeds {} bytes", self.limit),
            ));
        }
        let cap = self.remaining.min(buf.len() as u64) as usize;
        let count = self.decode(&mut buf[..cap])?;
        self.remaining -= count as u64;
        Ok(count)
    }
}

pub(crate) fn encoder<W: Write>(output: W, level: i32) -> io::Result<zstd::Encoder<'static, W>> {
    let mut encoder = zstd::Encoder::new(output, level)?;
    encoder.include_checksum(true)?;
    Ok(encoder)
}
