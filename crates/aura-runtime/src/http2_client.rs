//! Direct HTTP/2 connections. A session shares a sender, while each
//! response owns one receive stream and a permit until it ends.
use super::*;
use bytes::Bytes;
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};

#[derive(Clone)]
pub(super) struct Session {
    sender: h2::client::SendRequest<Bytes>,
    permits: Arc<Semaphore>,
}

pub(super) enum Acquired {
    H2(Session),
    Fallback(Box<Connection>),
}

struct Origin {
    key: PoolKey,
    used: Instant,
    session: Arc<AsyncMutex<Option<Session>>>,
}

static ORIGINS: Mutex<Vec<Origin>> = Mutex::new(Vec::new());

pub(super) fn clear() {
    lock_mutex(&ORIGINS).clear();
}

// Wait for the first handshake for this origin. No global lock crosses
// the DNS, TCP or TLS wait. Eviction only drops the pool's sender.
fn origin(key: &PoolKey) -> Arc<AsyncMutex<Option<Session>>> {
    let mut pool = lock_mutex(&ORIGINS);
    pool.retain(|entry| entry.used.elapsed() < IDLE_TIMEOUT);
    let session = if let Some(index) = pool.iter().position(|entry| entry.key == *key) {
        pool.remove(index).session
    } else {
        if pool.len() == MAX_IDLE_TOTAL {
            pool.remove(0);
        }
        Arc::default()
    };
    pool.push(Origin {
        key: key.clone(),
        used: Instant::now(),
        session: session.clone(),
    });
    session
}

pub(super) fn acquire(
    key: &PoolKey,
    keep: bool,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Acquired> {
    let mut slot = if keep {
        let origin = origin(key);
        Some(http2::wait(
            async move { Ok(origin.lock_owned().await) },
            deadline,
            cancellation,
        )?)
    } else {
        None
    };
    if let Some(session) = slot.as_deref().and_then(Option::as_ref) {
        if session.accepts_requests() {
            return Ok(Acquired::H2(session.clone()));
        }
    }
    let tls = if key.tls {
        let (mut config, name) =
            proxy::client_parameters(&key.host, &key.ca_pem_path, deadline, cancellation)?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Some((tokio_rustls::TlsConnector::from(Arc::new(config)), name))
    } else {
        None
    };
    let address = proxy::authority(&key.host, key.port);
    let stream = TcpStreamValue::connect_before(&address, deadline, cancellation)?;
    let socket = lock_mutex(&stream.inner.stream)
        .take()
        .ok_or_else(closed_resource_error)?;
    let limit = if key.tls {
        tls_handshake_deadline(deadline)?
    } else {
        deadline
    };
    let origin = key.clone();
    let acquired = http2::wait(
        async move {
            // Flow control sends small frames both ways. Nagle's algorithm
            // would hold each until the peer's delayed acknowledgement.
            socket.set_nodelay(true)?;
            let stream = tokio::net::TcpStream::from_std(socket)?;
            let Some((connector, name)) = tls else {
                return handshake(stream).await;
            };
            let tls = connector.connect(name, stream).await?;
            if tls.get_ref().1.alpn_protocol() == Some(b"h2") {
                return handshake(tls).await;
            }
            // Reuse the negotiated socket, including any buffered TLS bytes.
            let (socket, session) = tls.into_inner();
            let stream = rustls::StreamOwned::new(session, socket.into_std()?);
            Ok(Acquired::Fallback(Box::new(connection(
                origin,
                Transport::Tls(Some(Box::new(stream))),
            ))))
        },
        limit,
        cancellation,
    )?;
    if let (Some(slot), Acquired::H2(session)) = (slot.as_deref_mut(), &acquired) {
        *slot = Some(session.clone());
    }
    Ok(acquired)
}

fn connection(key: PoolKey, transport: Transport) -> Connection {
    Connection {
        key,
        transport,
        buffer: Vec::new(),
        start: 0,
        reused: false,
    }
}

async fn handshake<T>(stream: T) -> io::Result<Acquired>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (sender, driver) = h2::client::Builder::new()
        .enable_push(false)
        .initial_max_send_streams(http2::MAX_STREAMS as usize)
        .max_concurrent_streams(http2::MAX_STREAMS)
        .max_frame_size(http2::MAX_FRAME)
        .max_header_list_size(http2::MAX_HEADERS)
        .max_send_buffer_size(READ_BLOCK)
        .handshake(stream)
        .await
        .map_err(http2::error)?;
    let permits = Arc::new(Semaphore::new(http2::MAX_STREAMS as usize));
    let on_close = permits.clone();
    tokio::spawn(async move {
        let _ = driver.await;
        on_close.close();
    });
    Ok(Acquired::H2(Session { sender, permits }))
}

pub(super) fn request(
    method: &str,
    url: &Url,
    headers: Vec<(String, String)>,
    body: &RequestBody<'_>,
) -> io::Result<http::Request<()>> {
    let authority = header_value(&headers, "host")
        .unwrap_or(&url[url::Position::BeforeHost..url::Position::AfterPort]);
    let uri = http::Uri::builder()
        .scheme(url.scheme())
        .authority(authority)
        .path_and_query(&url[url::Position::BeforePath..url::Position::AfterQuery])
        .build()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut builder = http::Request::builder()
        .version(http::Version::HTTP_2)
        .method(method)
        .uri(uri);
    for (name, value) in headers {
        match name.to_ascii_lowercase().as_str() {
            "host" | "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding"
            | "upgrade" | "content-length" => continue,
            "te" if !value.eq_ignore_ascii_case("trailers") => continue,
            _ => builder = builder.header(name, value),
        }
    }
    builder = match body {
        RequestBody::Buffered(bytes) => builder.header("content-length", bytes.len()),
        RequestBody::File(_, remaining) => builder.header("content-length", *remaining),
        _ => builder,
    };
    builder
        .body(())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}

/// Whether the pool holds a connection to this port that takes requests.
#[cfg(test)]
pub(super) fn has_open_session(port: u16) -> bool {
    lock_mutex(&ORIGINS)
        .iter()
        .filter(|entry| entry.key.port == port)
        .filter_map(|entry| entry.session.try_lock().ok())
        .any(|slot| slot.as_ref().is_some_and(Session::accepts_requests))
}

impl Session {
    /// Whether the connection can open another stream. A peer that sent
    /// GOAWAY refuses new streams while the open ones finish, so the
    /// driver alone does not show it. A clone has no pending stream, so
    /// the poll never waits.
    fn accepts_requests(&self) -> bool {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        !self.permits.is_closed()
            && matches!(
                self.sender.clone().poll_ready(&mut context),
                std::task::Poll::Ready(Ok(()))
            )
    }

    pub(super) fn exchange(
        self,
        request: http::Request<()>,
        body: &mut RequestBody<'_>,
        key: &PoolKey,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<(Connection, ResponseHead)> {
        let empty = matches!(
            body,
            RequestBody::Buffered([]) | RequestBody::Chunked([]) | RequestBody::File(_, 0)
        );
        let (mut response, mut stream, permit) = http2::wait(
            async move {
                let permit = self
                    .permits
                    .acquire_owned()
                    .await
                    .map_err(|_| closed_resource_error())?;
                let mut sender = self.sender.ready().await.map_err(http2::error)?;
                let (response, stream) =
                    sender.send_request(request, empty).map_err(http2::error)?;
                Ok((response, Some(stream), permit))
            },
            deadline,
            cancellation,
        )?;
        // A server may answer before it has read the whole upload and then
        // reset the stream. That response still stands, so a failed write
        // is reported only when none arrives.
        let mut write_error = None;
        if !empty {
            let mut send = |bytes: Bytes, end: bool| {
                let mut current = stream.take().ok_or_else(closed_resource_error)?;
                let sent = http2::wait(
                    async move {
                        let sent = http2::send_data(&mut current, bytes, end).await;
                        Ok(sent.map(|()| current))
                    },
                    deadline,
                    cancellation,
                )?;
                match sent {
                    Ok(current) => stream = Some(current),
                    Err(error) => write_error = Some(error),
                }
                Ok::<_, io::Error>(write_error.is_none())
            };
            let complete = match body {
                RequestBody::Buffered(bytes) | RequestBody::Chunked(bytes) => {
                    let mut open = true;
                    for block in bytes.chunks(READ_BLOCK) {
                        open = send(Bytes::copy_from_slice(block), false)?;
                        if !open {
                            break;
                        }
                    }
                    open
                }
                RequestBody::File(file, remaining) => {
                    let mut open = true;
                    while open && *remaining != 0 {
                        check_deadline_and_cancellation(deadline, cancellation)?;
                        let size = (*remaining).min(READ_BLOCK as u64);
                        let data = file.read_chunk(size as i64)?.ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "HTTP upload file shortened",
                            )
                        })?;
                        *remaining -= data.len() as u64;
                        open = send(Bytes::from(data), false)?;
                    }
                    open
                }
                RequestBody::Stream(next) => loop {
                    check_deadline_and_cancellation(deadline, cancellation)?;
                    let Some(bytes) = next()? else { break true };
                    if !bytes.is_empty() && !send(Bytes::from(bytes), false)? {
                        break false;
                    }
                },
            };
            if complete {
                send(Bytes::new(), true)?;
            }
        }
        let response = http2::wait(
            async move {
                // Poll interim responses explicitly. Awaiting the final
                // response alone would silently discard any number of them.
                let mut count = 0;
                while let Some(interim) =
                    std::future::poll_fn(|cx| response.poll_informational(cx)).await
                {
                    interim.map_err(http2::error)?;
                    count += 1;
                    if count > MAX_INTERIM_RESPONSES {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "too many interim HTTP/2 responses",
                        ));
                    }
                }
                response.await.map_err(http2::error)
            },
            deadline,
            cancellation,
        )
        .map_err(|error| write_error.unwrap_or(error))?;
        let status = i32::from(response.status().as_u16());
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_owned(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        let head = ResponseHead {
            length: 0,
            status,
            reason: http_reason_phrase(status).into(),
            headers,
            persistent_by_default: true,
        };
        let response = Response {
            body: response.into_body(),
            _permit: permit,
        };
        Ok((
            connection(key.clone(), Transport::H2(Some(Box::new(response)))),
            head,
        ))
    }
}

pub(super) struct Response {
    body: h2::RecvStream,
    _permit: OwnedSemaphorePermit,
}

pub(super) fn read(
    slot: &mut Option<Box<Response>>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<Vec<u8>>> {
    let mut response = slot.take().ok_or_else(closed_resource_error)?;
    let (response, data) = http2::wait(
        async move {
            while let Some(data) = response.body.data().await {
                let data = data.map_err(http2::error)?;
                if !data.is_empty() {
                    response
                        .body
                        .flow_control()
                        .release_capacity(data.len())
                        .map_err(http2::error)?;
                    return Ok((response, Some(data.to_vec())));
                }
            }
            Ok((response, None))
        },
        deadline,
        cancellation,
    )?;
    *slot = Some(response);
    Ok(data)
}
