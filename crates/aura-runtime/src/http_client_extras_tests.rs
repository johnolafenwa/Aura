use super::*;

#[test]
fn an_explicit_proxy_receives_absolute_form_for_http_and_connect_for_https() {
    let (proxy_url, port, server) = serve(2, |request| {
        if request.line().starts_with("CONNECT") {
            Reply::SendAndClose(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".to_vec())
        } else {
            Reply::SendAndClose(ok("through proxy"))
        }
    });
    let extras = RequestExtras {
        proxy: &proxy_url,
        ..Default::default()
    };
    let mut response = send_request(
        "GET",
        "http://localhost:8888/path?q=1#fragment",
        Vec::new(),
        RequestBody::Buffered(b""),
        &options(),
        &extras,
        None,
    )
    .expect("forwarded response");
    assert_eq!(text(&mut response), "through proxy");
    let error = send_request(
        "GET",
        "https://localhost:8889/secure",
        Vec::new(),
        RequestBody::Buffered(b""),
        &options(),
        &extras,
        None,
    )
    .err()
    .expect("a failed CONNECT");
    assert!(error.to_string().contains("403"));
    let requests = server.join().expect("proxy requests");
    assert_eq!(
        requests[0].line(),
        "GET http://localhost:8888/path?q=1 HTTP/1.1"
    );
    assert_eq!(requests[0].header("Host"), Some("localhost:8888"));
    assert_eq!(requests[1].line(), "CONNECT localhost:8889 HTTP/1.1");
    assert_eq!(requests[1].header("Host"), Some("localhost:8889"));
    pool_discard(port);
}

#[test]
fn cookie_fields_stay_ordered_and_redirects_apply_the_jar() {
    let (base, port, server) = serve(1, |request| {
        match request.line() {
        "GET /begin HTTP/1.1" => Reply::Send(
            b"HTTP/1.1 302 Redirect\r\nLocation: /account/detail\r\nContent-Length: 0\r\nSet-Cookie: id=narrow; Path=/account\r\nSet-Cookie: id=wide; Path=/\r\nSet-Cookie: expired=no; Max-Age=0\r\nSet-Cookie: secure=no; Secure\r\nSet-Cookie: alien=no; Domain=invalid.local\r\n\r\n".to_vec(),
        ),
        "GET /account/detail HTTP/1.1" => {
            assert_eq!(request.header("Cookie"), Some("id=narrow; id=wide"));
            Reply::Send(
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nSet-Cookie: id=; Path=/account; Max-Age=0\r\nSet-Cookie: session=yes; Expires=Wed, 09 Jun 2099 10:18:14 GMT; Path=/\r\n\r\n".to_vec(),
            )
        }
        "GET /account HTTP/1.1" => {
            assert_eq!(request.header("Cookie"), Some("id=wide; session=yes"));
            Reply::SendAndClose(ok("kept"))
        }
        other => panic!("unexpected request {other}"),
    }
    });
    let jar = SyncValue::cell(Value::string(""));
    let extras = RequestExtras {
        cookies: Some(jar),
        ..Default::default()
    };
    let send = |path| {
        send_request(
            "GET",
            &format!("{base}{path}"),
            Vec::new(),
            RequestBody::Buffered(b""),
            &options(),
            &extras,
            None,
        )
    };
    let response = send("/begin").expect("redirected response");
    assert_eq!(
        response.headers(),
        [
            ("content-length".into(), "0".into()),
            ("set-cookie".into(), "id=; Path=/account; Max-Age=0".into()),
            (
                "set-cookie".into(),
                "session=yes; Expires=Wed, 09 Jun 2099 10:18:14 GMT; Path=/".into()
            ),
        ]
    );
    assert_eq!(text(&mut send("/account").expect("later request")), "kept");
    pool_discard(port);
    assert_eq!(server.join().expect("server requests").len(), 3);
}

#[test]
fn the_upload_sends_each_chunk_before_polling_for_the_next() {
    let listener = StdListener::bind("127.0.0.1:0").expect("server binds");
    let address = listener.local_addr().unwrap();
    let (first_sent, first_received) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(StdDuration::from_secs(5)))
            .unwrap();
        let request = read_request(&mut stream, 0).unwrap();
        assert_eq!(request.header("Transfer-Encoding"), Some("chunked"));
        assert_eq!(request.header("Content-Length"), None);
        let mut first = [0; 8];
        stream.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"3\r\nabc\r\n");
        first_sent.send(()).unwrap();
        let mut rest = [0; 13];
        stream.read_exact(&mut rest).unwrap();
        assert_eq!(&rest, b"3\r\ndef\r\n0\r\n\r\n");
        stream.write_all(&ok("uploaded")).unwrap();
    });
    let mut step = 0;
    let mut next = || {
        step += 1;
        Ok(match step {
            1 => Some(b"abc".to_vec()),
            2 => {
                first_received
                    .recv_timeout(StdDuration::from_secs(5))
                    .unwrap();
                Some(Vec::new())
            }
            3 => Some(b"def".to_vec()),
            _ => None,
        })
    };
    let mut response = send_request(
        "POST",
        &format!("http://{address}/"),
        Vec::new(),
        RequestBody::Stream(&mut next),
        &options(),
        &RequestExtras::default(),
        None,
    )
    .expect("streamed response");
    assert_eq!(text(&mut response), "uploaded");
    pool_discard(address.port());
    server.join().unwrap();
}

#[test]
fn no_proxy_matches_ports_and_subdomains_and_ip_networks() {
    let proxy = "http://127.0.0.1:9888";
    let environment = |name: &str| match name {
        "HTTP_PROXY" | "https_proxy" => Some(proxy.to_owned()),
        "NO_PROXY" => Some(".example.com:8080, 192.0.2.0/24, [::1]:9090, 2001:db8::/32".into()),
        _ => None,
    };
    let select = |url: &str| {
        let (_, key) = parse_request_url(url).unwrap();
        Proxy::select("", true, &key, environment).unwrap()
    };
    for direct in [
        "http://example.com:8080/",
        "http://sub.example.com:8080/",
        "http://192.0.2.8/",
        "http://[::1]:9090/",
        "http://[2001:db8::1]/",
    ] {
        assert!(select(direct).is_none(), "{direct}");
    }
    for proxied in [
        "http://example.com/",
        "http://otherexample.com:8080/",
        "https://localhost/",
        "http://[::1]:9091/",
    ] {
        assert_eq!(select(proxied).unwrap().port, 9888, "{proxied}");
    }
    let (_, key) = parse_request_url("http://example.com:8080/").unwrap();
    assert_eq!(
        Proxy::select(proxy, true, &key, environment)
            .unwrap()
            .unwrap()
            .port,
        9888
    );
    assert!(Proxy::select("", false, &key, environment)
        .unwrap()
        .is_none());
    assert_eq!(
        Proxy::select("ftp://localhost", true, &key, environment)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput,
    );
}

fn read_head_from(stream: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        bytes.push(byte[0]);
    }
    String::from_utf8(bytes).unwrap()
}

fn tls_server(certificate: &rcgen::CertifiedKey) -> Arc<ServerConfig> {
    ensure_rustls_crypto_provider();
    Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.cert.der().clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(certificate.key_pair.serialize_der())
                    .into(),
            )
            .unwrap(),
    )
}

fn serve_tls_tunnel(mut proxy_transport: impl Read + Write, origin: Arc<ServerConfig>) {
    let head = read_head_from(&mut proxy_transport);
    assert!(
        head.starts_with("CONNECT localhost:443 HTTP/1.1\r\n"),
        "{head}"
    );
    proxy_transport
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .unwrap();
    proxy_transport.flush().unwrap();
    let mut origin =
        rustls::StreamOwned::new(ServerConnection::new(origin).unwrap(), proxy_transport);
    let head = read_head_from(&mut origin);
    assert!(head.starts_with("GET /origin HTTP/1.1\r\n"), "{head}");
    origin.write_all(&ok("inside tunnel")).unwrap();
    origin.flush().unwrap();
}

#[test]
fn connect_validates_the_origin_through_cleartext_and_tls_proxies() {
    let origin = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let proxy = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let temp = std::env::temp_dir().join(format!("aura-http-tunnel-{}.pem", std::process::id()));
    std::fs::write(&temp, origin.cert.pem() + &proxy.cert.pem()).unwrap();
    for scheme in ["http", "https"] {
        let listener = StdListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let proxy_url = format!("{scheme}://{address}");
        let origin = tls_server(&origin);
        let proxy = tls_server(&proxy);
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(StdDuration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(StdDuration::from_secs(5)))
                .unwrap();
            if scheme == "https" {
                let stream =
                    rustls::StreamOwned::new(ServerConnection::new(proxy).unwrap(), stream);
                serve_tls_tunnel(stream, origin);
            } else {
                serve_tls_tunnel(stream, origin);
            }
        });
        let mut response = send_request(
            "GET",
            "https://localhost/origin",
            Vec::new(),
            RequestBody::Buffered(b""),
            &HttpRequestOptions {
                ca_pem_path: temp.to_str().unwrap().to_owned(),
                keep_alive: false,
                ..options()
            },
            &RequestExtras {
                proxy: &proxy_url,
                ..Default::default()
            },
            None,
        )
        .expect("HTTPS response inside a proxy tunnel");
        assert_eq!(text(&mut response), "inside tunnel");
        server.join().unwrap();
    }
    std::fs::remove_file(temp).unwrap();
}

#[test]
fn a_file_upload_starts_at_the_current_position_and_does_not_follow_307() {
    let temp = std::env::temp_dir().join(format!("aura-http-upload-file-{}", std::process::id()));
    std::fs::write(&temp, b"skipkeep").unwrap();
    for flags in [4, 4 | 16, 4 | 32] {
        let file = FileValue::open(temp.to_str().unwrap()).unwrap();
        assert_eq!(file.read_chunk(4).unwrap().unwrap(), b"skip");

        let listener = StdListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(StdDuration::from_secs(5)))
                .unwrap();
            let head = read_head_from(&mut stream);
            let expected = if flags & 16 != 0 {
                assert!(head.contains("Transfer-Encoding: chunked\r\n"), "{head}");
                assert!(!head.to_ascii_lowercase().contains("content-length:"));
                &b"4\r\nkeep\r\n0\r\n\r\n"[..]
            } else {
                assert!(head.contains("Content-Length: 4\r\n"), "{head}");
                assert!(!head.to_ascii_lowercase().contains("transfer-encoding:"));
                &b"keep"[..]
            };
            let mut chunk = vec![0; expected.len()];
            stream.read_exact(&mut chunk).unwrap();
            assert_eq!(chunk, expected);
            stream.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let mut args = send_args("POST", &format!("http://{address}/file"), "", b"", flags);
        args[4] = Value::File(file);
        let sent = tuple(ok_payload(host_http_send(args, None).unwrap()));
        assert_eq!(sent[1], int_value(307));
        server.join().unwrap();
    }
    std::fs::remove_file(temp).unwrap();
}

#[test]
fn cookies_only_reach_matching_domains_paths_and_transports() {
    let jar = SyncValue::cell(Value::string(""));
    let (origin, origin_key) = parse_request_url("https://www.example.org/account/start").unwrap();
    let fields = [
        ("set-cookie".into(), "hostonly=x".into()),
        ("set-cookie".into(), "shared=x; Domain=.Example.Org".into()),
        (
            "set-cookie".into(),
            "secure=x; Domain=example.org; Secure".into(),
        ),
        ("set-cookie".into(), "public=x; Domain=org".into()),
        (
            "set-cookie".into(),
            "past=x; Expires=Wed, 09 Jun 1999 10:18:14 GMT".into(),
        ),
        (
            "set-cookie".into(),
            "override=x; Max-Age=0; Expires=Wed, 09 Jun 2099 10:18:14 GMT".into(),
        ),
    ];
    cookies::store_response(&jar, &origin_key, &origin, &fields).unwrap();
    let cookie = |url| {
        let (url, key) = parse_request_url(url).unwrap();
        cookies::cookie_header(&jar, &key, &url).unwrap()
    };
    assert_eq!(
        cookie("https://www.example.org/account/").as_deref(),
        Some("hostonly=x; shared=x; secure=x")
    );
    assert_eq!(
        cookie("http://shop.example.org/account/").as_deref(),
        Some("shared=x")
    );
    assert_eq!(
        cookie("https://shop.example.org/account/").as_deref(),
        Some("shared=x; secure=x")
    );
    assert_eq!(cookie("https://shop.example.org/accounts"), None);
    assert_eq!(cookie("https://wrongexample.org/account/"), None);
}

#[test]
fn stream_framing_is_owned_by_the_client() {
    let url = Url::parse("http://localhost/upload").unwrap();
    let mut next = || panic!("validation must not poll the source");
    let body = RequestBody::Stream(&mut next);
    for name in ["Content-Length", "transfer-encoding"] {
        let error = body
            .render("POST", &url, vec![(name.into(), "0".into())], false)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}

#[test]
fn a_streamed_post_can_follow_303_as_a_bodyless_get() {
    pool_test_lock::share();
    let listener = StdListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(StdDuration::from_secs(5)))
            .unwrap();
        let original = read_head_from(&mut stream);
        assert!(original.starts_with("POST /upload HTTP/1.1\r\n"));
        let mut bytes = [0; 11];
        stream.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"1\r\na\r\n0\r\n\r\n");
        stream
            .write_all(b"HTTP/1.1 303 See Other\r\nLocation: /result\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        let redirected = read_request(&mut stream, 0).unwrap();
        assert_eq!(redirected.line(), "GET /result HTTP/1.1");
        assert_eq!(redirected.header("Content-Length"), Some("0"));
        assert_eq!(redirected.header("Transfer-Encoding"), None);
        assert_eq!(redirected.header("Content-Type"), None);
        stream.write_all(&ok("finished")).unwrap();
    });
    let mut bytes = Some(vec![b'a']);
    let mut response = send_request(
        "POST",
        &format!("http://{address}/upload"),
        vec![("Content-Type".into(), "text/plain".into())],
        RequestBody::Stream(&mut || Ok(bytes.take())),
        &options(),
        &RequestExtras::default(),
        None,
    )
    .unwrap();
    assert_eq!(text(&mut response), "finished");
    pool_discard(address.port());
    server.join().unwrap();
}

#[test]
fn the_cookie_jar_adapter_accepts_the_native_handle_and_interpreter_wrapper() {
    let cell = SyncValue::cell(Value::string(""));
    let native = Value::Sync(cell.clone());
    let interpreted = Value::Instance(InstanceValue {
        class_name: "sync.Mutex".into(),
        fields: InstanceFields::Map(BTreeMap::from([("cell".into(), native.clone())])),
    });
    for value in [native, interpreted] {
        let selected = cookies::jar_from_value(&value, "http::__aura_send").unwrap();
        assert!(selected.is_some_and(|selected| selected == cell));
    }
    assert!(cookies::jar_from_value(&Value::Unit, "http::__aura_send")
        .unwrap()
        .is_none());
    assert!(
        cookies::jar_from_value(&Value::Sync(SyncValue::atom(0)), "http::__aura_send").is_err()
    );
}

#[test]
fn upload_framing_uses_byte_lengths_and_honors_client_overrides() {
    for (text, bytes, flags, expected) in [
        ("é", &b""[..], 0, &b"\xc3\xa9"[..]),
        ("", b"raw", 32, b"raw"),
        ("", b"raw", 16, b"3\r\nraw\r\n0\r\n\r\n"),
        ("", b"", 16, b"0\r\n\r\n"),
    ] {
        let listener = StdListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(StdDuration::from_secs(5)))
                .unwrap();
            let head = read_head_from(&mut stream).to_ascii_lowercase();
            if flags == 16 {
                assert!(head.contains("transfer-encoding: chunked\r\n"));
                assert!(!head.contains("content-length:"));
            } else {
                assert!(head.contains(&format!("content-length: {}\r\n", expected.len())));
                assert!(!head.contains("transfer-encoding:"));
            }
            let mut body = vec![0; expected.len()];
            stream.read_exact(&mut body).unwrap();
            assert_eq!(body, expected);
            stream.write_all(&ok("sent")).unwrap();
        });
        let args = send_args("POST", &format!("http://{address}/"), text, bytes, flags);
        ok_payload(host_http_send(args, None).unwrap());
        server.join().unwrap();
    }
}
