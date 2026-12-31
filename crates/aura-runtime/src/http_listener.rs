//! Per-listener HTTP/2 connections and streaming responses.
use super::*;
use bytes::Bytes;
use h2::server::SendResponse;
use tokio::sync::Semaphore;

const CONNECTIONS: usize = 32;
const BODY_BUDGET: usize = 64 * 1024 * 1024;
type Headers = Vec<(String, String)>;

// Peek so the selected protocol consumes its own complete preface. A partial
// prefix leaves the descriptor readable, so park briefly between peeks.
pub(super) fn prior_knowledge(
    socket: &StdTcpStream,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<bool> {
    const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
    let mut bytes = [0; PREFACE.len()];
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        match socket.peek(&mut bytes) {
            Ok(0) => return Ok(false),
            Ok(n) if !PREFACE.starts_with(&bytes[..n]) => return Ok(false),
            Ok(n) if n == PREFACE.len() => return Ok(true),
            Ok(_) => {
                sleep_with_runtime_scheduler(StdDuration::from_millis(1), cancellation)?;
            }
            Err(e) if is_retryable_network_error(&e) => {
                wait_for_fd_event(socket.as_raw_fd(), host_io::POLLIN, deadline, cancellation)?
            }
            Err(e) => return Err(e),
        }
    }
}

#[derive(Default)]
struct Pending {
    requests: VecDeque<HttpExchangeValue>,
    wake: Option<ChannelValue>,
}

type Queue = Mutex<Option<Pending>>;

// Keep the Tokio state out of the generic Value destructor.
pub(super) trait Incoming: Send + Sync {
    fn next(&self) -> Option<HttpExchangeValue>;
    fn close(&self);
    fn start(&self, socket: StdTcpStream);
    fn wait(
        &self,
        fd: RawIo,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()>;
}

pub(super) fn incoming() -> Box<dyn Incoming> {
    Box::<Connections>::default()
}

struct Connections {
    ready: Arc<Queue>,
    connections: Arc<Semaphore>,
    streams: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            ready: Arc::new(Mutex::new(Some(Pending::default()))),
            connections: Arc::new(Semaphore::new(CONNECTIONS)),
            streams: Arc::new(Semaphore::new(http2::MAX_STREAMS as usize)),
            bytes: Arc::new(Semaphore::new(BODY_BUDGET)),
        }
    }
}

impl Incoming for Connections {
    fn next(&self) -> Option<HttpExchangeValue> {
        lock_mutex(&self.ready).as_mut()?.requests.pop_front()
    }

    fn close(&self) {
        let pending = lock_mutex(&self.ready).take();
        if let Some(signal) = pending.and_then(|p| p.wake) {
            signal.close();
        }
    }

    fn wait(
        &self,
        fd: RawIo,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        // A new TCP client and a request on an existing stream are
        // independent wake sources. Register both on the Aura reactor.
        let signal = {
            let mut guard = lock_mutex(&self.ready);
            let queue = guard.as_mut().ok_or_else(closed_resource_error)?;
            if !queue.requests.is_empty() {
                return Ok(());
            }
            queue
                .wake
                .get_or_insert_with(ChannelValue::host_completion)
                .clone()
        };
        if let Some(reason) = yield_current_lightweight_wait(TaskWaitRegistration {
            recv_channels: vec![signal],
            ignore_closed_recv_channels: false,
            send_channels: Vec::new(),
            task_waits: Vec::new(),
            deadline,
            cancellation: cancellation.cloned(),
            fd_wait: Some(FdWaitRegistration {
                fd,
                events: host_io::POLLIN,
            }),
        }) {
            return match reason {
                RuntimeSchedulerWakeReason::Ready => Ok(()),
                RuntimeSchedulerWakeReason::TimedOut => Err(timeout_resource_error()),
                RuntimeSchedulerWakeReason::Cancelled => Err(cancelled_resource_error()),
            };
        }
        // An ordinary host thread has only a descriptor wait.
        let until = if self.connections.available_permits() < CONNECTIONS
            || self.streams.available_permits() < http2::MAX_STREAMS as usize
        {
            deadline_capped(deadline, StdDuration::from_millis(2))
        } else {
            deadline
        };
        match wait_for_fd_event(fd, host_io::POLLIN, until, cancellation) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                check_deadline_and_cancellation(deadline, cancellation)
            }
            result => result,
        }
    }

    fn start(&self, socket: StdTcpStream) {
        let Ok(slot) = self.connections.clone().try_acquire_owned() else {
            return;
        };
        let ready = Arc::downgrade(&self.ready);
        let streams = self.streams.clone();
        let bytes = self.bytes.clone();
        http2::runtime().spawn(async move {
            let _slot = slot;
            let Ok(socket) = tokio::net::TcpStream::from_std(socket) else {
                return;
            };
            // As on the client, window updates and small frames must not
            // wait for an acknowledgement.
            let _ = socket.set_nodelay(true);
            let handshake = h2::server::Builder::new()
                .max_concurrent_streams(http2::MAX_STREAMS)
                .max_frame_size(http2::MAX_FRAME)
                .max_header_list_size(http2::MAX_HEADERS)
                .max_send_buffer_size(http2::MAX_FRAME as usize)
                .handshake(socket);
            let Ok(Ok(mut connection)) =
                tokio::time::timeout(HTTP_SERVER_CLIENT_TIMEOUT, handshake).await
            else {
                return;
            };
            let active = Arc::new(());
            loop {
                let (request, mut reply) =
                    match tokio::time::timeout(HTTP_SERVER_CLIENT_TIMEOUT, connection.accept())
                        .await
                    {
                        Ok(Some(Ok(pair))) => pair,
                        Err(_) if Arc::strong_count(&active) > 1 => continue,
                        _ => break,
                    };
                if ready
                    .upgrade()
                    .is_none_or(|queue| lock_mutex(&queue).is_none())
                {
                    reply.send_reset(h2::Reason::REFUSED_STREAM);
                    connection.graceful_shutdown();
                    continue;
                }
                let Ok(permit) = streams.clone().try_acquire_owned() else {
                    reply.send_reset(h2::Reason::REFUSED_STREAM);
                    continue;
                };
                let ready = ready.clone();
                let bytes = bytes.clone();
                let active = active.clone();
                tokio::spawn(async move {
                    let read = receive(request, bytes);
                    match tokio::time::timeout(HTTP_SERVER_CLIENT_TIMEOUT, read).await {
                        Ok(Ok((parts, budget))) => {
                            let Some(queue) = ready.upgrade() else { return };
                            let mut guard = lock_mutex(&queue);
                            let Some(queue) = guard.as_mut() else { return };
                            let (method, path, headers, body) = parts;
                            queue.requests.push_back(HttpExchangeValue {
                                inner: Arc::new(HttpExchangeState {
                                    method,
                                    path,
                                    headers,
                                    body,
                                    response: Mutex::new(Some(Response::H2(Box::new(H2Reply {
                                        reply,
                                        active,
                                    })))),
                                    _budget: Some(Box::new((permit, budget))),
                                }),
                            });
                            let wake = queue.wake.take();
                            drop(guard);
                            if let Some(signal) = wake {
                                signal.close();
                            }
                        }
                        Ok(Err(status)) => {
                            let response =
                                http::Response::builder().status(status).body(()).unwrap();
                            let _ = reply.send_response(response, true);
                        }
                        Err(_) => reply.send_reset(h2::Reason::CANCEL),
                    }
                });
            }
        });
    }
}

async fn receive(
    request: http::Request<h2::RecvStream>,
    bytes: Arc<Semaphore>,
) -> std::result::Result<(HttpRequestParts, tokio::sync::OwnedSemaphorePermit), u16> {
    let (parts, mut stream) = request.into_parts();
    if parts.headers.len() > MAX_HTTP_HEADERS {
        return Err(431);
    }
    if parts
        .headers
        .get(http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n > MAX_HTTP_MESSAGE_BYTES as u64)
    {
        return Err(413);
    }
    let mut headers = Vec::new();
    for (name, value) in &parts.headers {
        let value = std::str::from_utf8(value.as_bytes()).map_err(|_| 400u16)?;
        headers.push((name.to_string(), value.to_string()));
    }
    let mut budget = bytes
        .clone()
        .try_acquire_many_owned(0)
        .map_err(|_| 503u16)?;
    let mut body = Vec::new();
    while let Some(chunk) = stream.data().await {
        let data = chunk.map_err(|_| 400u16)?;
        if data.len() > MAX_HTTP_MESSAGE_BYTES - body.len() {
            return Err(413);
        }
        budget.merge(
            bytes
                .clone()
                .try_acquire_many_owned(data.len() as u32)
                .map_err(|_| 503u16)?,
        );
        body.extend_from_slice(&data);
        stream
            .flow_control()
            .release_capacity(data.len())
            .map_err(|_| 400u16)?;
    }
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_owned();
    Ok(((parts.method.to_string(), path, headers, body), budget))
}

// Erase protocol-specific destructors from the generic Value drop path.
pub(super) enum Response {
    Ready(TcpStreamValue),
    H2(Box<dyn Reply>),
    Streaming(Box<dyn Writer>),
}

pub(super) trait Reply: Send {
    fn start(self: Box<Self>, status: i32, headers: Headers) -> io::Result<Box<dyn Writer>>;
}

pub(super) trait Writer: Send {
    fn write(&mut self, data: &[u8], end: bool) -> io::Result<()>;
}

struct H2Reply {
    reply: SendResponse<Bytes>,
    active: Arc<()>,
}
struct H2Writer {
    stream: Option<h2::SendStream<Bytes>>,
    _active: Arc<()>,
}

impl Reply for H2Reply {
    fn start(mut self: Box<Self>, status: i32, headers: Headers) -> io::Result<Box<dyn Writer>> {
        validate_http_status_code(status)?;
        validate_http_headers(&headers)?;
        let mut builder = http::Response::builder().status(status as u16);
        for (name, value) in headers {
            if !hop_header(&name) {
                builder = builder.header(name, value);
            }
        }
        let response = builder
            .body(())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let stream = self
            .reply
            .send_response(response, false)
            .map_err(http2::error)?;
        Ok(Box::new(H2Writer {
            stream: Some(stream),
            _active: self.active,
        }))
    }
}

impl Writer for H2Writer {
    fn write(&mut self, data: &[u8], end: bool) -> io::Result<()> {
        let mut stream = self.stream.take().ok_or_else(closed_resource_error)?;
        let data = Bytes::copy_from_slice(data);
        let stream = http2::wait(
            async move {
                http2::send_data(&mut stream, data, end).await?;
                Ok(stream)
            },
            deadline_capped(None, HTTP_SERVER_CLIENT_TIMEOUT),
            current_lightweight_task_cancellation().as_ref(),
        )?;
        self.stream = Some(stream);
        Ok(())
    }
}

struct Chunked(StdTcpStream);

impl Writer for Chunked {
    fn write(&mut self, data: &[u8], end: bool) -> io::Result<()> {
        let deadline = deadline_capped(None, HTTP_SERVER_CLIENT_TIMEOUT);
        let cancellation = current_lightweight_task_cancellation();
        let mut write = |bytes: &[u8]| {
            write_all_with_deadline(&mut self.0, bytes, deadline, cancellation.as_ref())
        };
        if !data.is_empty() {
            write(format!("{:x}\r\n", data.len()).as_bytes())?;
            write(data)?;
            write(b"\r\n")?;
        }
        if end {
            write(b"0\r\n\r\n")?;
        }
        Ok(())
    }
}

fn hop_header(name: &str) -> bool {
    [
        "connection",
        "transfer-encoding",
        "keep-alive",
        "upgrade",
        "proxy-connection",
        "te",
    ]
    .iter()
    .any(|h| name.eq_ignore_ascii_case(h))
}

impl HttpExchangeValue {
    // The compatibility dictionary represents the first value for
    // each spelling. Keep all fields in the exchange itself.
    pub fn header_map(&self) -> Headers {
        let mut seen = HashSet::new();
        self.inner
            .headers
            .iter()
            .filter(|(name, _)| seen.insert(name))
            .cloned()
            .collect()
    }

    pub fn header_items_value(&self) -> Value {
        let types = vec![Type::named("str"), Type::named("str")];
        Value::Vec(VecValue {
            element_type: Type::Tuple(types.clone()).into(),
            elements: self
                .headers()
                .into_iter()
                .map(|(k, v)| {
                    Value::Tuple(TupleValue {
                        element_types: types.clone().into(),
                        elements: vec![Value::string(k), Value::string(v)],
                    })
                })
                .collect(),
            str_view: Default::default(),
        })
    }

    pub fn start_response_value(&self, status: i32, headers: &Value) -> io::Result<()> {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a list of HTTP header pairs",
            )
        };
        let Value::Vec(items) = headers else {
            return Err(invalid());
        };
        let mut fields = Vec::new();
        for item in items.elements.iter() {
            let Value::Tuple(pair) = item.as_ref() else {
                return Err(invalid());
            };
            let [Value::String(name), Value::String(value)] = pair.elements.as_slice() else {
                return Err(invalid());
            };
            fields.push((name.to_string(), value.to_string()));
        }
        self.start_response(status, fields)
    }

    pub fn start_response(&self, status: i32, headers: Headers) -> io::Result<()> {
        validate_http_status_code(status)?;
        validate_http_headers(&headers)?;
        if status < 200
            || matches!(status, 204 | 205 | 304)
            || self.inner.method == "HEAD"
            || headers
                .iter()
                .any(|(name, _)| hop_header(name) || name.eq_ignore_ascii_case("content-length"))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "streaming requires a body and transport-managed framing",
            ));
        }
        self.begin_response(status, headers, None)
    }

    pub(super) fn begin_response(
        &self,
        status: i32,
        headers: Headers,
        mut body: Option<&[u8]>,
    ) -> io::Result<()> {
        let mut response = lock_mutex(&self.inner.response);
        if matches!(response.as_ref(), Some(Response::Streaming(_))) {
            return Err(closed_resource_error());
        }
        let initial = response.take().ok_or_else(closed_resource_error)?;
        drop(response);
        let mut writer: Box<dyn Writer> = match initial {
            Response::Ready(stream) => {
                let mut socket = lock_mutex(&stream.inner.stream)
                    .take()
                    .ok_or_else(closed_resource_error)?;
                let deadline = deadline_capped(None, HTTP_SERVER_CLIENT_TIMEOUT);
                let cancellation = current_lightweight_task_cancellation();
                if let Some(body) = body {
                    return write_http_response_to_stream(
                        &mut socket,
                        status,
                        headers,
                        body,
                        deadline,
                        cancellation.as_ref(),
                    );
                }
                let mut head = format!("HTTP/1.1 {} {}\r\n", status, http_reason_phrase(status));
                for (name, value) in headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                head.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
                write_all_with_deadline(
                    &mut socket,
                    head.as_bytes(),
                    deadline,
                    cancellation.as_ref(),
                )?;
                Box::new(Chunked(socket))
            }
            Response::H2(reply) => {
                // These responses have no content, and DATA on their stream
                // is a protocol error. HTTP/1.1 closes the socket instead.
                if self.inner.method == "HEAD" || matches!(status, 204 | 304) {
                    body = body.map(|_| &[][..]);
                }
                reply.start(status, headers)?
            }
            Response::Streaming(_) => unreachable!(),
        };
        if let Some(body) = body {
            return writer.write(body, true);
        }
        *lock_mutex(&self.inner.response) = Some(Response::Streaming(writer));
        Ok(())
    }

    pub fn write_chunk(&self, bytes: &[u8]) -> io::Result<()> {
        self.send_chunk(bytes, false)
    }

    pub fn finish_response(&self) -> io::Result<()> {
        self.send_chunk(&[], true)
    }

    fn send_chunk(&self, data: &[u8], end: bool) -> io::Result<()> {
        let mut state = lock_mutex(&self.inner.response);
        if !matches!(state.as_ref(), Some(Response::Streaming(_))) {
            return Err(if state.is_none() {
                closed_resource_error()
            } else {
                io::Error::from(io::ErrorKind::NotConnected)
            });
        }
        let Some(Response::Streaming(mut writer)) = state.take() else {
            unreachable!()
        };
        drop(state);
        writer.write(data, end)?;
        if !end {
            *lock_mutex(&self.inner.response) = Some(Response::Streaming(writer));
        }
        Ok(())
    }
}
