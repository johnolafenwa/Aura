use super::*;
use bytes::Bytes;
use std::sync::Barrier;

#[test]
fn h2c_streams_large_upload_and_download_concurrently_on_one_socket() {
    pool_test_lock::share();
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let stream = listener.accept().unwrap().0;
        stream.set_nonblocking(true).unwrap();
        http2::runtime().block_on(async {
            let stream = tokio::net::TcpStream::from_std(stream).unwrap();
            let mut connection = h2::server::handshake(stream).await.unwrap();
            let barrier = Arc::new(tokio::sync::Barrier::new(2));
            let mut tasks = Vec::new();
            // Neither stream can respond before the other is open.
            for _ in 0..2 {
                let (request, mut respond) = connection.accept().await.unwrap().unwrap();
                let gate = barrier.clone();
                tasks.push(tokio::spawn(async move {
                    assert_eq!(request.uri().path_and_query().unwrap(), "/echo?q=1");
                    assert!(!request.headers().contains_key("transfer-encoding"));
                    assert!(!request.headers().contains_key("connection"));
                    let mut body = request.into_body();
                    let mut count = 0;
                    while let Some(data) = body.data().await {
                        let data = data.unwrap();
                        count += data.len();
                        assert!(data.iter().all(|b| *b == 42));
                        body.flow_control().release_capacity(data.len()).unwrap();
                    }
                    assert_eq!(count, 512 * 1024);
                    gate.wait().await;
                    let head = http::Response::builder()
                        .header("set-cookie", "a=1")
                        .header("set-cookie", "a=2")
                        .body(())
                        .unwrap();
                    let mut stream = respond.send_response(head, false).unwrap();
                    http2::send_data(&mut stream, Bytes::from(vec![42; count]), true)
                        .await
                        .unwrap();
                }));
            }
            tokio::spawn(async move { while connection.accept().await.is_some() {} });
            for task in tasks {
                task.await.unwrap();
            }
        });
    });
    let gate = Arc::new(Barrier::new(2));
    let clients: Vec<_> = (0..2)
        .map(|_| {
            let gate = gate.clone();
            thread::spawn(move || {
                gate.wait();
                let mut chunks = (0..32).map(|_| vec![42; 16384]);
                let mut response = send_request(
                    "POST",
                    &format!("http://{address}/echo?q=1#fragment"),
                    Vec::new(),
                    RequestBody::Stream(&mut || Ok(chunks.next())),
                    &options(),
                    &RequestExtras {
                        protocol: Protocol::H2c,
                        ..Default::default()
                    },
                    None,
                )
                .unwrap();
                assert_eq!(
                    response.headers(),
                    &[
                        ("set-cookie".into(), "a=1".into()),
                        ("set-cookie".into(), "a=2".into())
                    ]
                );
                assert_eq!(
                    response.read_chunk(100, None).unwrap().unwrap(),
                    vec![42; 100]
                );
                assert_eq!(
                    response.read_all(1 << 20, None).unwrap(),
                    vec![42; 512 * 1024 - 100]
                );
            })
        })
        .collect();
    for client in clients {
        client.join().unwrap();
    }
    server.join().unwrap();
}

#[test]
fn alpn_with_custom_ca_redirects_decodes_and_enforces_body_limit() {
    pool_test_lock::share();
    ensure_rustls_crypto_provider();
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let path = std::env::temp_dir().join(format!(
        "aura-h2-{}-{}.pem",
        std::process::id(),
        address.port()
    ));
    std::fs::write(&path, cert.cert.pem()).unwrap();
    let mut config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
        )
        .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let server = thread::spawn(move || {
        http2::runtime().block_on(async {
            let accept = tokio_rustls::TlsAcceptor::from(Arc::new(config));
            let tcp = listener.accept().unwrap().0;
            tcp.set_nonblocking(true).unwrap();
            let tls = accept
                .accept(tokio::net::TcpStream::from_std(tcp).unwrap())
                .await
                .unwrap();
            assert_eq!(tls.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
            let mut connection = h2::server::handshake(tls).await.unwrap();
            for expected in ["/start", "/end", "/end"] {
                let (request, mut respond) = connection.accept().await.unwrap().unwrap();
                assert_eq!(request.uri().path(), expected);
                if expected == "/start" {
                    respond
                        .send_response(
                            http::Response::builder()
                                .status(302)
                                .header("location", "/end")
                                .body(())
                                .unwrap(),
                            true,
                        )
                        .unwrap();
                } else {
                    let mut stream = respond
                        .send_response(
                            http::Response::builder()
                                .header("content-encoding", "gzip")
                                .body(())
                                .unwrap(),
                            false,
                        )
                        .unwrap();
                    stream.send_data(Bytes::from(gzip(b"data")), true).unwrap();
                }
            }
            tokio::spawn(async move { while connection.accept().await.is_some() {} });
            let tcp = listener.accept().unwrap().0;
            tcp.set_nonblocking(true).unwrap();
            let mut tls = accept
                .accept(tokio::net::TcpStream::from_std(tcp).unwrap())
                .await
                .unwrap();
            assert_ne!(tls.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0; 1024];
            let count = tls.read(&mut buf).await.unwrap();
            assert!(buf[..count].starts_with(b"GET /end HTTP/1.1"));
            tls.write_all(&ok("http1")).await.unwrap();
            tls.flush().await.unwrap();
        });
    });
    let settings = HttpRequestOptions {
        ca_pem_path: path.to_string_lossy().into_owned(),
        ..options()
    };
    let url = format!("https://{address}");
    let mut response =
        http_send("GET", &format!("{url}/start"), vec![], &[], &settings, None).unwrap();
    assert_eq!(text(&mut response), "data");
    let mut response =
        http_send("GET", &format!("{url}/end"), vec![], &[], &settings, None).unwrap();
    assert_eq!(
        response.read_all(3, None).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    let mut response = send_request(
        "GET",
        &format!("{url}/end"),
        vec![],
        RequestBody::Buffered(&[]),
        &settings,
        &RequestExtras {
            protocol: Protocol::Http1,
            ..Default::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(text(&mut response), "http1");
    // A forced HTTP/1.1 connection must not take precedence over
    // the multiplexed session for a subsequent automatic request.
    let (_, mut automatic) = parse_request_url(&url).unwrap();
    automatic.ca_pem_path.clone_from(&settings.ca_pem_path);
    assert!(!lock_mutex(&POOL)
        .iter()
        .any(|idle| idle.connection.key == automatic));
    pool_discard(address.port());
    server.join().unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_waiting_stream_obeys_the_deadline_and_read_timeout_releases_its_place() {
    pool_test_lock::share();
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let tcp = listener.accept().unwrap().0;
        tcp.set_nonblocking(true).unwrap();
        http2::runtime().block_on(async {
            let tcp = tokio::net::TcpStream::from_std(tcp).unwrap();
            let mut connection = h2::server::handshake(tcp).await.unwrap();
            let mut open = Vec::new();
            for _ in 0..http2::MAX_STREAMS {
                let (_, mut respond) = connection.accept().await.unwrap().unwrap();
                open.push(
                    respond
                        .send_response(http::Response::new(()), false)
                        .unwrap(),
                );
            }
            let (request, mut respond) = connection.accept().await.unwrap().unwrap();
            assert_eq!(request.uri().path(), "/after");
            respond
                .send_response(http::Response::new(()), true)
                .unwrap();
            tokio::spawn(async move { while connection.accept().await.is_some() {} });
        });
    });
    let quick = Some(StdDuration::from_millis(30));
    let send = |path, timeout| {
        send_request(
            "GET",
            &format!("http://{address}/{path}"),
            Vec::new(),
            RequestBody::Buffered(&[]),
            &HttpRequestOptions {
                timeout,
                read_timeout: quick,
                ..options()
            },
            &RequestExtras {
                protocol: Protocol::H2c,
                ..Default::default()
            },
            None,
        )
    };
    let mut active: Vec<_> = (0..http2::MAX_STREAMS)
        .map(|_| send("hold", options().timeout).unwrap())
        .collect();
    assert_eq!(
        send("blocked", quick).err().unwrap().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        active[0].read_chunk(1, None).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(send("after", options().timeout).unwrap().status(), 200);
    server.join().unwrap();
}

#[test]
fn excessive_interim_responses_and_header_lists_are_invalid_data() {
    pool_test_lock::share();
    for oversized in [false, true] {
        let listener = StdListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let tcp = listener.accept().unwrap().0;
            tcp.set_nonblocking(true).unwrap();
            http2::runtime().block_on(async {
                let tcp = tokio::net::TcpStream::from_std(tcp).unwrap();
                let mut connection = h2::server::handshake(tcp).await.unwrap();
                let (_, mut respond) = connection.accept().await.unwrap().unwrap();
                let mut head = http::Response::builder();
                if oversized {
                    head = head.header("x-large", "x".repeat(http2::MAX_HEADERS as usize));
                } else {
                    for _ in 0..=MAX_INTERIM_RESPONSES {
                        respond
                            .send_informational(
                                http::Response::builder().status(103).body(()).unwrap(),
                            )
                            .unwrap();
                    }
                }
                respond.send_response(head.body(()).unwrap(), true).unwrap();
                tokio::spawn(async move { while connection.accept().await.is_some() {} });
            });
        });
        let result = send_request(
            "GET",
            &format!("http://{address}/"),
            Vec::new(),
            RequestBody::Buffered(&[]),
            &options(),
            &RequestExtras {
                protocol: Protocol::H2c,
                ..Default::default()
            },
            None,
        );
        server.join().unwrap();
        assert_eq!(
            result.err().expect("invalid response").kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn invalid_authority_and_invalid_fields_are_input_errors() {
    let url = Url::parse("https://example.test/").unwrap();
    for name in ["host", "x-test"] {
        let headers = vec![(name.to_owned(), "bad\nvalue".to_owned())];
        let error =
            super::super::multiplex::request("GET", &url, headers, &RequestBody::Buffered(&[]))
                .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}

#[test]
fn h2c_file_upload_checks_the_declared_length() {
    pool_test_lock::share();
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let path = std::env::temp_dir().join(format!(
        "aura-upload-{}-{}.bin",
        std::process::id(),
        address.port()
    ));
    std::fs::write(&path, b"file").unwrap();
    let server = thread::spawn(move || {
        let tcp = listener.accept().unwrap().0;
        tcp.set_nonblocking(true).unwrap();
        http2::runtime().block_on(async {
            let tcp = tokio::net::TcpStream::from_std(tcp).unwrap();
            let mut connection = h2::server::handshake(tcp).await.unwrap();
            for expected in [b"file", b"body"] {
                let (request, mut respond) = connection.accept().await.unwrap().unwrap();
                assert_eq!(request.headers()["content-length"], "4");
                let mut stream = request.into_body();
                // The connection must keep polling while the handler reads DATA.
                tokio::spawn(async move {
                    let mut received = Vec::new();
                    while let Some(data) = stream.data().await {
                        received.extend_from_slice(&data.unwrap());
                    }
                    assert_eq!(received, expected);
                    respond
                        .send_response(http::Response::new(()), true)
                        .unwrap();
                });
            }
            tokio::spawn(async move { while connection.accept().await.is_some() {} });
        });
    });
    let send = |body| {
        send_request(
            "POST",
            &format!("http://{address}/"),
            Vec::new(),
            body,
            &options(),
            &RequestExtras {
                protocol: Protocol::H2c,
                ..Default::default()
            },
            None,
        )
    };
    let file = FileValue::open(path.to_str().unwrap()).unwrap();
    assert_eq!(send(RequestBody::File(&file, 4)).unwrap().status(), 200);
    assert_eq!(send(RequestBody::Buffered(b"body")).unwrap().status(), 200);
    assert_eq!(
        send(RequestBody::File(&file, 1)).err().unwrap().kind(),
        io::ErrorKind::UnexpectedEof
    );
    drop(file);
    std::fs::remove_file(path).unwrap();
    server.join().unwrap();
}
