#[test]
fn upload_apis_accept_files_and_byte_generators() {
    let source = r#"from iter import Generator
import fs
import http
import io

def from_file(client: http.Client, file: own fs.File) -> Result[http.Response, io.Error]:
    return client.request_file("POST", "http://localhost/", file, {})

def chunks() -> Generator[list[uint8]]:
    bytes: list[uint8] = [1, 2]
    yield bytes

def from_generator() -> Result[http.Response, io.Error]:
    client = http.Client(proxy="http://localhost:8888", trust_env=false, cookies=http.CookieJar())
    return client.request_stream("POST", "http://localhost/", chunks(), {})
"#;
    crate::check_source(source).expect("the streamed HTTP request API");
}

#[test]
fn set_cookie_fields_are_never_combined_in_scalar_accessors() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback server");
    let address = listener.local_addr().expect("a loopback address");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().expect("a client connects");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            client.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        client.write_all(b"HTTP/1.1 200 OK\r\nSet-Cookie: a=1; Expires=Wed, 09 Jun 2099 10:18:14 GMT\r\nset-cookie: b=2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    let source = format!(
        r#"import http
import io

def check_headers() -> Result[None, io.Error]:
    with response = try http.Client(timeout=5s, trust_env=false).get("http://{address}/"):
        print(response.get_all("SeT-CoOkIe").len())
        print(response.header("SET-COOKIE"))
        print(response.headers()["set-cookie"])
    return Result.Ok(None)

def main() -> int32:
    match check_headers():
        case Result.Ok(_):
            return 0
        case Result.Err(error):
            print(error)
            return 1
"#,
    );
    let output = crate::run_source(&source).expect("the loopback HTTP program");
    assert_eq!(
        output.stdout,
        "2\na=1; Expires=Wed, 09 Jun 2099 10:18:14 GMT\na=1; Expires=Wed, 09 Jun 2099 10:18:14 GMT\n",
    );
    server.join().unwrap();
}

#[test]
fn an_unknown_protocol_is_invalid_before_the_client_connects() {
    let source = r#"import http
import io

def main():
    client = http.Client(protocol="unknown", trust_env=false)
    match own client.get("http://127.0.0.1:0/"):
        case Result.Err(io.Error.InvalidInput):
            print("invalid protocol")
        case _:
            print("unexpected result")
"#;
    let output = crate::run_source(source).expect("check the client setting");
    assert_eq!(output.stdout, "invalid protocol\n");
}
