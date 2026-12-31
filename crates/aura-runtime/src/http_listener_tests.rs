use super::*;

#[test]
fn http1_connections_send_small_writes_at_once() {
    let listener = HttpListenerValue::bind("127.0.0.1:0").unwrap();
    let mut socket = StdTcpStream::connect(listener.local_addr().unwrap()).unwrap();
    socket.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let exchange = listener
        .accept(Some(StdDuration::from_secs(5)), None)
        .unwrap();
    let response = lock_mutex(&exchange.inner.response);
    let Some(http_listener::Response::Ready(stream)) = response.as_ref() else {
        panic!("an HTTP/1.1 exchange holds its socket");
    };
    let raw = lock_mutex(&stream.inner.stream);
    assert!(raw.as_ref().unwrap().nodelay().unwrap());
}

#[test]
fn http_listener_streams_repeated_headers_and_http1_chunks() {
    let listener = HttpListenerValue::bind("127.0.0.1:0").unwrap();
    let mut socket = StdTcpStream::connect(listener.local_addr().unwrap()).unwrap();
    socket
        .set_read_timeout(Some(StdDuration::from_secs(5)))
        .unwrap();
    socket
        .write_all(b"GET / HTTP/1.1\r\nX-A: one\r\nX-A: two\r\n\r\n")
        .unwrap();
    let exchange = listener
        .accept(Some(StdDuration::from_secs(5)), None)
        .unwrap();
    assert_eq!(exchange.headers().len(), 2);
    assert_eq!(
        exchange.header_map(),
        [("X-A".to_owned(), "one".to_owned())]
    );
    assert_eq!(
        exchange
            .start_response(200, vec![("Content-Length".into(), "3".into())])
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        exchange.write_chunk(b"x").unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
    exchange
        .start_response(
            200,
            vec![
                ("Set-Cookie".into(), "a=1".into()),
                ("Set-Cookie".into(), "a=2".into()),
            ],
        )
        .unwrap();
    exchange.write_chunk(b"one").unwrap();
    exchange.write_chunk(b"").unwrap();
    exchange.write_chunk(b"two").unwrap();
    exchange.finish_response().unwrap();
    assert!(exchange.finish_response().is_err());
    let mut text = String::new();
    socket.read_to_string(&mut text).unwrap();
    assert!(text.contains("Set-Cookie: a=1\r\nSet-Cookie: a=2\r\n"));
    assert!(text.contains("Transfer-Encoding: chunked\r\n"));
    assert!(text.ends_with("\r\n\r\n3\r\none\r\n3\r\ntwo\r\n0\r\n\r\n"));
}

#[test]
fn http_listener_h2c_multiplexes_and_limits_streams() {
    let listener = HttpListenerValue::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let accept = || {
            listener
                .accept(Some(StdDuration::from_secs(10)), None)
                .unwrap()
        };
        let first = accept();
        assert_eq!(first.path(), "/one?q=1");
        assert_eq!(
            first.headers(),
            [("x-a".into(), "a".into()), ("x-a".into(), "b".into())]
        );
        first
            .start_response(
                200,
                vec![
                    ("Set-Cookie".into(), "a=1".into()),
                    ("Set-Cookie".into(), "b=2".into()),
                ],
            )
            .unwrap();
        first.write_chunk(b"first").unwrap();
        let second = accept();
        assert_eq!(second.body_bytes(), vec![5; 300_000]);
        second
            .respond_bytes(201, &vec![9; 400_000], vec![])
            .unwrap();
        first.write_chunk(b"second").unwrap();
        first.finish_response().unwrap();
    });
    http2::runtime().block_on(async move {
        tokio::time::timeout(StdDuration::from_secs(15), async move {
            let socket = tokio::net::TcpStream::connect(address).await.unwrap();
            let (mut client, connection) = h2::client::handshake(socket).await.unwrap();
            tokio::spawn(connection);
            let request = http::Request::builder()
                .uri("http://localhost/rejected")
                .header("content-length", "16777217")
                .body(())
                .unwrap();
            let (response, _sender) = client.send_request(request, false).unwrap();
            assert_eq!(response.await.unwrap().status(), 413);
            let mut request = http::Request::builder().uri("http://localhost/too-many-fields");
            for _ in 0..=MAX_HTTP_HEADERS {
                request = request.header("x-a", "a");
            }
            let (response, _) = client
                .send_request(request.body(()).unwrap(), true)
                .unwrap();
            assert_eq!(response.await.unwrap().status(), 431);
            let request = http::Request::builder()
                .uri("http://localhost/one?q=1")
                .header("x-a", "a")
                .header("x-a", "b")
                .body(())
                .unwrap();
            let (response, _) = client.send_request(request, true).unwrap();
            let response = response.await.unwrap();
            let cookies = response
                .headers()
                .get_all("set-cookie")
                .iter()
                .map(|value| value.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(cookies, ["a=1", "b=2"]);
            let mut body = response.into_body();
            assert_eq!(body.data().await.unwrap().unwrap(), "first");
            let request = http::Request::builder()
                .method("POST")
                .uri("http://localhost/two")
                .body(())
                .unwrap();
            let (response, mut tx) = client.send_request(request, false).unwrap();
            http2::send_data(&mut tx, vec![5; 300_000].into(), true)
                .await
                .unwrap();
            let response = response.await.unwrap();
            assert_eq!(response.status(), 201);
            let mut second = response.into_body();
            let mut total = 0;
            while let Some(data) = second.data().await {
                let chunk = data.unwrap();
                total += chunk.len();
                second.flow_control().release_capacity(chunk.len()).unwrap();
            }
            assert_eq!(total, 400_000);
            assert_eq!(body.data().await.unwrap().unwrap(), "second");
            // Keep the receiver alive until finish_response sends END_STREAM.
            while let Some(data) = body.data().await {
                assert!(data.unwrap().is_empty());
            }
        })
        .await
        .unwrap()
    });
    server.join().unwrap();
}

#[test]
fn native_exchange_streams_chunks_and_checks_response_state() {
    use crate::native_runtime::*;

    fn check(result: *mut OpaqueValue, tag: &str) {
        let name = "Result";
        let matches =
            aura_direct_variant_matches(result, name.as_ptr(), name.len(), tag.as_ptr(), tag.len());
        assert_eq!(matches, 1, "expected Result.{tag}");
    }

    fn payload(result: *mut OpaqueValue) -> *mut OpaqueValue {
        check(result, "Ok");
        let value = aura_direct_variant_payload(result, 0);
        // SAFETY: the payload has its own box.
        unsafe { aura_direct_release_value(result) };
        value
    }

    let bind = "127.0.0.1:0";
    let addr = aura_direct_string_literal(bind.as_ptr(), bind.len());
    let listener = payload(aura_direct_net_http_listen(addr));
    let local = payload(aura_direct_http_listener_local_addr(listener));
    // SAFETY: local owns this byte slice until the final release below.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            aura_direct_string_bytes(local),
            aura_direct_string_byte_len(local) as usize,
        )
    };
    let mut socket = StdTcpStream::connect(std::str::from_utf8(bytes).unwrap()).unwrap();
    socket
        .set_read_timeout(Some(StdDuration::from_secs(5)))
        .unwrap();
    socket
        .write_all(b"GET / HTTP/1.1\r\nX-A: one\r\nX-A: two\r\n\r\n")
        .unwrap();
    let timeout = aura_direct_duration_literal(5_000_000_000, 0);
    let exchange = payload(aura_direct_http_listener_accept(listener, timeout));
    let items = aura_direct_http_exchange_header_items(exchange);
    assert_eq!(aura_direct_vec_len(items), 2);
    let status = aura_direct_box_i32(200);
    let fields = aura_direct_vec_empty();
    let chunk = aura_direct_vec_empty();
    let byte = aura_direct_box_integer(65, DirectScalarKind::Uint8 as i64);
    aura_direct_vec_push_in_place(chunk, byte);
    let early = aura_direct_http_exchange_write_chunk(exchange, chunk);
    check(early, "Err");
    let invalid = aura_direct_http_exchange_start_response(exchange, status, chunk);
    check(invalid, "Err");
    let start = aura_direct_http_exchange_start_response(exchange, status, fields);
    check(start, "Ok");
    let write = aura_direct_http_exchange_write_chunk(exchange, chunk);
    check(write, "Ok");
    let end = aura_direct_http_exchange_finish_response(exchange);
    check(end, "Ok");
    let again = aura_direct_http_exchange_finish_response(exchange);
    check(again, "Err");
    let close = aura_direct_http_listener_close(listener);
    let mut text = String::new();
    socket.read_to_string(&mut text).unwrap();
    assert!(text.ends_with("1\r\nA\r\n0\r\n\r\n"));
    for value in [
        addr, listener, local, timeout, exchange, items, status, fields, chunk, early, invalid,
        start, write, end, again, close,
    ] {
        // SAFETY: each box is owned by this call and released once.
        unsafe { aura_direct_release_value(value) };
    }
}
