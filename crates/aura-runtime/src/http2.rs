//! Scheduler boundary shared by HTTP/2 clients and listeners.
use super::{
    cancelled_resource_error, check_deadline_and_cancellation, timeout_resource_error,
    CancellationContext, ChannelValue, RecvValueResult,
};
use bytes::Bytes;
use std::{
    future::{poll_fn, Future},
    io,
    sync::OnceLock,
    time::Instant,
};
use tokio::runtime::Runtime;

pub const MAX_STREAMS: u32 = 32;
pub const MAX_HEADERS: u32 = 64 * 1024;
pub const MAX_FRAME: u32 = 16 * 1024;

pub fn runtime() -> &'static Runtime {
    static IO: OnceLock<Runtime> = OnceLock::new();
    IO.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("aura-http2")
            .enable_io()
            .enable_time()
            .build()
            .expect("start HTTP/2 workers")
    })
}

// A panic or an aborted operation must also release the scheduler wait.
struct Signal(ChannelValue);

impl Drop for Signal {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Park the Aura task without occupying a blocking I/O worker.
pub fn wait<T: Send + 'static>(
    future: impl Future<Output = io::Result<T>> + Send + 'static,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T> {
    check_deadline_and_cancellation(deadline, cancellation)?;
    let completion = ChannelValue::host_completion();
    let signal = Signal(completion.clone());
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let task = runtime().spawn(async move {
        let _signal = signal;
        let _ = tx.send(future.await);
    });
    match completion.recv_result_with_deadline(deadline, cancellation) {
        RecvValueResult::Closed | RecvValueResult::Value(_) => rx
            .try_recv()
            .map_err(|_| io::Error::other("HTTP/2 worker stopped"))?,
        RecvValueResult::Cancelled => {
            task.abort();
            Err(cancelled_resource_error())
        }
        RecvValueResult::TimedOut => {
            task.abort();
            Err(timeout_resource_error())
        }
    }
}

pub fn error(err: h2::Error) -> io::Error {
    let kind = err
        .get_io()
        .map_or(io::ErrorKind::InvalidData, io::Error::kind);
    io::Error::new(kind, err)
}

/// Reserve one frame at a time. The peer can grant less than requested.
pub async fn send_data(
    stream: &mut h2::SendStream<Bytes>,
    mut data: Bytes,
    end: bool,
) -> io::Result<()> {
    if data.is_empty() && end {
        return stream.send_data(data, true).map_err(error);
    }
    while !data.is_empty() {
        let count = data.len().min(MAX_FRAME as usize);
        stream.reserve_capacity(count);
        while stream.capacity() == 0 {
            poll_fn(|cx| stream.poll_capacity(cx))
                .await
                .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?
                .map_err(error)?;
        }
        let part = data.split_to(count.min(stream.capacity()));
        stream
            .send_data(part, end && data.is_empty())
            .map_err(error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn transport_wakes_waiter_and_aborts_expired_io() {
        assert_eq!(wait(async { Ok(42) }, None, None).unwrap(), 42);
        let deadline = Instant::now() + Duration::from_millis(30);
        let result = wait::<()>(std::future::pending(), Some(deadline), None);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn protocol_errors_are_invalid_data() {
        assert_eq!(
            error(h2::Reason::PROTOCOL_ERROR.into()).kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn data_waits_for_window_updates_and_stops_at_end_stream() {
        runtime().block_on(async {
            let (client, server) = tokio::io::duplex(4096);
            let peer = tokio::spawn(async {
                let mut connection = h2::server::Builder::new()
                    .initial_window_size(1024)
                    .handshake::<_, Bytes>(server)
                    .await
                    .unwrap();
                let (request, mut reply) = connection.accept().await.unwrap().unwrap();
                tokio::spawn(async move { while connection.accept().await.is_some() {} });
                let mut body = request.into_body();
                let mut total = 0;
                while let Some(data) = body.data().await {
                    let data = data.unwrap();
                    total += data.len();
                    body.flow_control().release_capacity(data.len()).unwrap();
                }
                assert_eq!(total, 128 * 1024);
                reply.send_response(http::Response::new(()), true).unwrap();
            });
            let (mut sender, connection) = h2::client::handshake(client).await.unwrap();
            tokio::spawn(connection);
            let request = http::Request::post("http://example.test/")
                .body(())
                .unwrap();
            let (response, mut stream) = sender.send_request(request, false).unwrap();
            send_data(&mut stream, Bytes::from(vec![42; 128 * 1024]), false)
                .await
                .unwrap();
            send_data(&mut stream, Bytes::new(), true).await.unwrap();
            assert_eq!(response.await.unwrap().status(), 200);
            peer.await.unwrap();
            let error = send_data(&mut stream, Bytes::from_static(b"late"), true)
                .await
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        });
    }

    #[test]
    fn aborted_worker_releases_the_waiter() {
        let result = wait::<()>(async { panic!("worker stopped") }, None, None);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Other);
    }
}
