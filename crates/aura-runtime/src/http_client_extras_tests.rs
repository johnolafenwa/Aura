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
    assert_eq!(requests[0].line(), "GET http://localhost:8888/path?q=1 HTTP/1.1");
    assert_eq!(requests[0].header("Host"), Some("localhost:8888"));
    assert_eq!(requests[1].line(), "CONNECT localhost:8889 HTTP/1.1");
    assert_eq!(requests[1].header("Host"), Some("localhost:8889"));
    pool_discard(port);
}

#[test]
fn cookie_fields_stay_ordered_and_redirects_apply_the_jar() {
    let (base, port, server) = serve(1, |request| match request.line() {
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
    });
    let jar = SyncValue::cell(str_list_value([]));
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
            ("set-cookie".into(), "session=yes; Expires=Wed, 09 Jun 2099 10:18:14 GMT; Path=/".into()),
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
        stream.set_read_timeout(Some(StdDuration::from_secs(5))).unwrap();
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
                first_received.recv_timeout(StdDuration::from_secs(5)).unwrap();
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
