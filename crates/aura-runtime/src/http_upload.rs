use super::*;

pub(super) enum RequestBody<'a> {
    Buffered(&'a [u8]),
    Chunked(&'a [u8]),
    File(&'a FileValue, u64),
    Stream(&'a mut dyn FnMut() -> io::Result<Option<Vec<u8>>>),
}

impl RequestBody<'_> {
    pub(super) fn streamed(&self) -> bool {
        matches!(self, Self::Stream(_) | Self::File(..))
    }

    pub(super) fn render(
        &self,
        method: &str,
        url: &Url,
        headers: Vec<(String, String)>,
        forward: bool,
    ) -> io::Result<Vec<u8>> {
        let mut request = match self {
            Self::Buffered(body) => build_http_request_bytes(method, url, body, headers)?,
            Self::Stream(_) | Self::File(..) | Self::Chunked(_) => {
                if headers.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("content-length")
                        || name.eq_ignore_ascii_case("transfer-encoding")
                }) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "a streamed HTTP request supplies its own transfer framing",
                    ));
                }
                let mut head = build_http_request_bytes(method, url, b"", headers)?;
                let content_length = b"\r\nContent-Length: 0\r\n";
                let start = memchr::memmem::find(&head, content_length)
                    .expect("the buffered request builder adds Content-Length");
                let framing = match self {
                    Self::File(_, length) => format!("\r\nContent-Length: {length}\r\n"),
                    _ => "\r\nTransfer-Encoding: chunked\r\n".to_owned(),
                };
                head.splice(start..start + content_length.len(), framing.bytes());
                if let Self::Chunked(body) = self {
                    for block in body.chunks(READ_BLOCK) {
                        head.extend(format!("{:x}\r\n", block.len()).bytes());
                        head.extend_from_slice(block);
                        head.extend_from_slice(b"\r\n");
                    }
                    head.extend_from_slice(b"0\r\n\r\n");
                }
                head
            }
        };
        if forward {
            // The request builder already includes the path and query. Put
            // the origin in front, without URL credentials or a fragment.
            let target_start = method.len() + 1;
            request.splice(
                target_start..target_start,
                url.origin().ascii_serialization().bytes(),
            );
        }
        Ok(request)
    }

    pub(super) fn write_chunks(
        &mut self,
        transport: &mut Transport,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        if let Self::File(file, length) = self {
            // Never send bytes beyond the announced length, even if the
            // file grows while it is being uploaded.
            let mut left = *length;
            while left > 0 {
                check_deadline_and_cancellation(deadline, cancellation)?;
                let size = left.min(READ_BLOCK as u64);
                let bytes = file.read_chunk(size as i64)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::UnexpectedEof, "HTTP upload file shortened")
                })?;
                transport.write_all(&bytes, deadline, cancellation)?;
                left -= bytes.len() as u64;
            }
            return Ok(());
        }
        let Self::Stream(next) = self else {
            return Ok(());
        };
        loop {
            check_deadline_and_cancellation(deadline, cancellation)?;
            let Some(bytes) = next()? else {
                return transport.write_all(b"0\r\n\r\n", deadline, cancellation);
            };
            if bytes.is_empty() {
                continue;
            }
            let size = format!("{:x}\r\n", bytes.len());
            transport.write_all(size.as_bytes(), deadline, cancellation)?;
            for block in bytes.chunks(READ_BLOCK) {
                transport.write_all(block, deadline, cancellation)?;
            }
            transport.write_all(b"\r\n", deadline, cancellation)?;
        }
    }
}

pub(super) fn remaining_length(file: &FileValue) -> io::Result<Option<u64>> {
    // tell() accounts for bytes read ahead. A pipe has no position.
    let Ok(start) = file.tell() else {
        return Ok(None);
    };
    let Ok(end) = file.seek(io::SeekFrom::End(0)) else {
        return Ok(None);
    };
    file.seek(io::SeekFrom::Start(start))?;
    Ok(Some(end.saturating_sub(start)))
}

pub(super) fn unknown_length() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "HTTP upload requires a known byte length",
    )
}
