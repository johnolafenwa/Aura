use super::*;

pub(super) enum RequestBody<'a> {
    Buffered(&'a [u8]),
    Stream(&'a mut dyn FnMut() -> io::Result<Option<Vec<u8>>>),
}

impl RequestBody<'_> {
    pub(super) fn streamed(&self) -> bool {
        matches!(self, Self::Stream(_))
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
            Self::Stream(_) => {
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
                head.splice(
                    start..start + content_length.len(),
                    b"\r\nTransfer-Encoding: chunked\r\n".iter().copied(),
                );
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
