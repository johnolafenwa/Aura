use super::*;

#[test]
fn http_listener_streams_repeated_headers_and_http1_chunks() {
    let listener = HttpListenerValue::bind("127.0.0.1:0").unwrap();
    let mut socket = StdTcpStream::connect(listener.local_addr().unwrap()).unwrap();
    socket.set_read_timeout(Some(StdDuration::from_secs(5))).unwrap();
    socket.write_all(b"GET / HTTP/1.1\r\nX-A: one\r\nX-A: two\r\n\r\n").unwrap();
    let exchange = listener.accept(Some(StdDuration::from_secs(5)), None).unwrap();
    assert_eq!(exchange.headers().len(), 2);
    assert_eq!(exchange.write_chunk(b"x").unwrap_err().kind(), io::ErrorKind::NotConnected);
    exchange.start_response(200, vec![("Set-Cookie".into(),"a=1".into()),("Set-Cookie".into(),"a=2".into())]).unwrap();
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
