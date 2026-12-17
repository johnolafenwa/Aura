# HTTP Module

The `http` module is the HTTP client. A request returns an `http.Response`
as soon as the status and headers have arrived. The body stays on the
connection and the program reads it whole, in chunks, by line, or as
server-sent events. The client follows redirects, keeps connections for
reuse, and decodes gzip and deflate bodies. It can send a streamed body,
route through a proxy, and keep cookies in a jar.

```aura
import http
import io

def fetch(url: str) -> Result[str, io.Error]:
    mut response = try http.get(url)
    if not response.ok():
        return Result.Err(io.Error.Other(f"status {response.status}"))
    return response.text()
```

The HTTP server is in the [`net` module](/manual/network).

## Public API

| API | Signature | Result |
| --- | --- | --- |
| `http.get` | `get(url: str) -> Result[http.Response, io.Error]` | Sends a GET request. |
| `http.post` | `post(url: str, body: str, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a POST request with a text body. |
| `http.request` | `request(method: str, url: str, body: str, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a request with a text body. |
| `http.request_bytes` | `request_bytes(method: str, url: str, body: list[uint8], headers: dict[str, str]) -> Result[http.Response, io.Error]` | Sends a request with a byte body. |
| `http.idle_connections` | `idle_connections() -> int64` | The finished connections kept for reuse. |
| `http.close_idle_connections` | `close_idle_connections() -> None` | Closes every kept connection. |
| `http.Client` | `Client(timeout=None, read_timeout=None, max_redirects=10, decompress=true, keep_alive=true, ca_file="", proxy="", trust_env=true, cookies=None)` | The settings of a request. Its methods include all four request functions above. |
| `http.CookieJar` | `CookieJar()` | Creates an empty jar. Pass it to `Client(cookies=...)` to store and send cookies. |
| `Client.request_file` | `request_file(method: str, url: str, file: own fs.File, headers: dict[str, str]) -> Result[http.Response, io.Error]` | Streams the remaining bytes of an open file. |
| `Client.request_stream` | `request_stream(method: str, url: str, chunks: own Generator[list[uint8]], headers: dict[str, str]) -> Result[http.Response, io.Error]` | Streams the generator's byte lists. |

The module functions use the default settings. They are the same as the
methods of `http.Client()`.

`http.Response`:

| API | Signature | Result |
| --- | --- | --- |
| `status` | `status: int64` | The status code. |
| `reason` | `reason: str` | The reason phrase. When the server sends none, the standard phrase of the status. |
| `url` | `url: str` | The URL the response came from, after any redirects. |
| `ok` | `ok(self) -> bool` | Whether the status is from 200 to 299. |
| `header` | `header(self, name: str) -> str \| None` | The value of a header. The name is compared without regard to case. A repeated field is joined with `", "`. `Set-Cookie` returns the first field. |
| `header_values` | `header_values(self, name: str) -> list[str]` | Every value of a header, in the order sent. |
| `get_all` | `get_all(self, name: str) -> list[str]` | Every value of a header, in the order sent. |
| `headers` | `headers(self) -> dict[str, str]` | Header names in lower case and their joined values. `Set-Cookie` keeps the first field. |
| `text` | `text(mut self) -> Result[str, io.Error]` | The rest of the body as UTF-8 text. |
| `bytes` | `bytes(mut self) -> Result[list[uint8], io.Error]` | The rest of the body. |
| `text_up_to` | `text_up_to(mut self, max_bytes: int64) -> Result[str, io.Error]` | The rest of the body as text, when it is at most `max_bytes` long. |
| `bytes_up_to` | `bytes_up_to(mut self, max_bytes: int64) -> Result[list[uint8], io.Error]` | The rest of the body, when it is at most `max_bytes` long. |
| `read_chunk` | `read_chunk(mut self, max_bytes: int64) -> Result[list[uint8] \| None, io.Error]` | The next bytes of the body, or `None` at its end. |
| `read_line` | `read_line(mut self) -> Result[str \| None, io.Error]` | The next line without its line ending, or `None` at the end. |
| `read_lines` | `read_lines(mut self, max_lines: int64) -> Result[list[str], io.Error]` | The next lines, at most `max_lines`. An empty list is the end. |
| `read_event` | `read_event(mut self) -> Result[http.Event \| None, io.Error]` | The next server-sent event, or `None` at the end. |
| `close` | `close(mut self) -> None` | Releases the connection. |

`http.Event` has the fields `event: str`, `data: str`, `id: str`, and
`retry: Duration | None`.

## Requests

A URL starts with `http://` or `https://`. HTTPS checks the server
certificate against the built-in roots, or against the PEM file named by
`ca_file` when it is not empty.

On HTTP/1.1 the client adds `Host`, `User-Agent`, `Accept`, `Accept-Encoding`,
`Connection`, and the [upload framing](#streaming-an-upload). A header the caller gives replaces
the one the client would add. A method that is not an HTTP token, a header
with a line break, and a URL the client cannot parse all fail with
`io.Error.InvalidInput` before anything is sent.

A status such as 404 or 500 is a response, not an error. `Result.Err` means
that no response arrived.

## Settings

| Field | Default | Meaning |
| --- | --- | --- |
| `timeout` | `None` | The limit from the start of a request to the arrival of the response head, redirects included. `None` waits without limit. |
| `read_timeout` | `None` | The limit of each read of the response body. |
| `max_redirects` | `10` | The redirects followed before the request fails. `0` returns each redirect response to the caller. |
| `decompress` | `true` | Ask for gzip and deflate bodies and decode them. |
| `keep_alive` | `true` | Keep finished connections and use them for later requests. |
| `ca_file` | `""` | A PEM file of certificate authorities to trust instead of the built-in roots. |
| `proxy` | `""` | An explicit `http://` or `https://` proxy URL. |
| `trust_env` | `true` | Consult proxy environment variables when no explicit proxy is set. |
| `cookies` | `None` | An in-memory `http.CookieJar` to use for this client. |
| `chunked` | `None` | Choose framing automatically. Use `true` to omit the length or `false` to require a known size. |
| `protocol` | `"auto"` | Negotiate HTTPS. Use `"http1"` for HTTP/1.1 only or `"h2c"` for direct cleartext HTTP/2. |

```aura
import http
import io

def fetch_status(url: str) -> Result[int64, io.Error]:
    client = http.Client(timeout=2s, max_redirects=0)
    response = try client.get(url)
    return Result.Ok(response.status)
```

A request that passes its limit fails with `io.Error.TimedOut`. A request
in a cancelled task fails with `io.Error.Cancelled`.

## HTTP/2

Direct HTTPS offers HTTP/2 through TLS application-layer protocol
negotiation (ALPN). If the server selects HTTP/1.1 or omits ALPN, the
client uses HTTP/1.1 on the same connection. Certificate checks apply
to both protocols.

For cleartext HTTP/2, choose `"h2c"` only when the server expects HTTP/2
from the first byte. There is no cleartext fallback. HTTPS still uses
ALPN with this setting.

```aura
import http
import io

def health(url: str) -> Result[bool, io.Error]:
    client = http.Client(protocol="h2c", trust_env=false, timeout=2s)
    with response = try client.get(url):
        return Result.Ok(response.ok())
```

The default for cleartext and all proxy routes is HTTP/1.1.
`protocol="http1"` forces HTTP/1.1 even for direct HTTPS. Other
protocol names give `io.Error.InvalidInput`.

## Proxies

Set `proxy` to route requests through one proxy. With no explicit proxy,
`trust_env=true` reads `HTTP_PROXY` for HTTP and `HTTPS_PROXY` for HTTPS.
The lowercase forms take precedence when both are set.

| `NO_PROXY` Entry | Bypasses The Environment Proxy For |
| --- | --- |
| `*` | Every host. |
| `example.com` or `.example.com` | `example.com` and its subdomains. |
| `example.com:8080` | That domain and its subdomains on port 8080. |
| `127.0.0.1`, `[::1]:8080`, or `192.0.2.0/24` | A literal IP address, an IP and port, or an IP subnet. |

Separate entries with commas. An explicit proxy takes precedence over
`NO_PROXY`. Set `trust_env=false` and leave `proxy` empty to connect
directly. HTTP requests carry the full URL to the proxy. HTTPS requests
use `CONNECT` and validate the origin certificate inside the tunnel. An
`https://` proxy also uses certificate validation for the proxy itself.
The same `ca_file` applies to each TLS connection.

A malformed proxy setting fails with `io.Error.InvalidInput`. A proxy
that refuses `CONNECT` returns `io.Error.Other` with its status code.

## Cookies And Repeated Headers

Create a jar with `http.CookieJar()` and pass it to `http.Client`. The
client reads `Set-Cookie` fields on every response, including redirects.
It sends unexpired cookies with a matching domain and path on later
requests. Secure cookies require HTTPS. An explicit `Cookie` request
header takes precedence for its origin. Two clients can share a jar by
receiving copies of the same handle.

Use `response.get_all("set-cookie")` for the original field values in wire
order. Header names are case-insensitive. The scalar `header` and
`headers` accessors keep the first `Set-Cookie` field because each field
sets a separate cookie.

The jar accepts cookie fields of at most 4 KiB, keeps up to 256 cookies,
and sends up to 16 KiB of cookie values in a request. Cookies above those
limits are ignored or evicted. The jar lives in memory.

## Streaming An Upload

Use `request_file` to send an open file from its current position or
`request_stream` to send byte lists from a generator. The client consumes
the source. For a seekable file it sends `Content-Length` for the remaining
bytes, including zero at end of file. Keep the file unchanged during the
upload. Text and byte lists also use their byte length. Generators and
files without a known size use HTTP/1.1 chunked transfer coding.
HTTP/2 carries all uploads in DATA frames. It omits the length for
unknown sizes and for `chunked=true`.

For a server that requires a length, use `http.Client(chunked=false)`.
An unknown size then gives `io.Error.InvalidInput` before connecting.
Use `http.Client(chunked=true)` to send chunks even for a known size.
Leave both `Content-Length` and `Transfer-Encoding` out of the headers
for streamed or forced chunked uploads. The client rejects either one.

A streamed upload can follow a redirect that changes it to a bodyless
`GET`. It returns redirects that keep the original body to the caller.

<<< ../../examples/io/http_streamed_upload.au{aura}

## Reading The Body

`text` and `bytes` read the rest of the body. They fail with
`io.Error.InvalidData` when the body is larger than 64 MiB. `text_up_to`
and `bytes_up_to` take another limit, up to 256 MiB. An uncompressed HTTP/1.1 response
that declares a longer body fails before any of it is read. HTTP/2
checks the limit as DATA frames arrive.

`read_chunk` returns the bytes that have arrived, at most `max_bytes`, and
waits only when none have. `read_line` accepts `\n` and `\r\n` line
endings. `read_lines` waits for one line and returns it with the lines that
have already arrived, so one call hands over many lines when the body
arrives quickly and still returns each line promptly when it arrives
slowly.

```aura
import http
import io

def count_lines(url: str) -> Result[int64, io.Error]:
    mut total = 0
    with response = try http.get(url):
        while true:
            lines = try response.read_lines(1024)
            if lines.len() == 0:
                break
            total += lines.len()
    return Result.Ok(total)
```

The reading methods can be mixed. Each one continues where the last one
stopped.

## Server-Sent Events

`read_event` reads a `text/event-stream` body one event at a time. It
joins the `data` lines of an event with newlines, names an event without an
`event` field `"message"`, keeps the last `id` the stream sent, and skips
comment lines. An event without `data` is not returned. Lines must end with
`\n` or `\r\n`.

```aura
import http
import io

def print_events(url: str) -> Result[None, io.Error]:
    with stream = try http.get(url):
        while true:
            event = try stream.read_event()
            if event is None:
                break
            print(f"{event.event}: {event.data}")
    return Result.Ok(None)
```

The
[reference streaming agent](https://github.com/johnolafenwa/Aura/tree/main/examples/agents/streaming_agent)
reads a model's reply this way. It prints the text as it arrives, runs the
tool the model calls, and sends the result back.

## Connections

HTTP/2 tasks can send concurrent requests over one connection to the
same scheme, host, port and `ca_file`. Each response owns a stream.
Read, close or drop it to free its place. Closing one stream leaves other
requests running. The process caches senders for up to 64 origins and
expires them on lookup after 90 seconds without a request.

On HTTP/1.1 a response owns its connection until the body ends.
The connection then goes back to the client for the next request to the
same scheme, host, port, proxy, and `ca_file`. Closing or dropping a response
before the end of its body closes the connection, because the unread part
cannot be skipped safely. `with` closes the response at the end of its
block.

The kept HTTP/1.1 connections belong to the process and are shared by every task.
At most 8 are kept for one host and 64 in all, and one that has been idle
for 90 seconds is closed. When a kept connection turns out to be closed by
the server, the client opens a new one and sends the request again. It
does this only when no part of a response arrived, and only for a request
that failed while being written or whose method is safe to repeat (`GET`,
`HEAD`, `PUT`, `DELETE`, `OPTIONS`, `TRACE`).

`keep_alive=false` uses a private connection and sends `Connection: close`
on HTTP/1.1. `idle_connections()` counts idle HTTP/1.1 connections.
`close_idle_connections()` also clears cached HTTP/2 senders.

## Redirects

The client follows statuses 301, 302, 303, 307, and 308 that carry a
`Location` header. After 303, and after 301 or 302 in answer to a `POST`,
the next request is a `GET` without a body. After 307 and 308 the method
and body are kept. When the redirect leads to another scheme, host, or
port, the client drops the `Authorization`, `Cookie`, and
`Proxy-Authorization` headers. A redirect from `https://` to `http://`
fails with `io.Error.InvalidData`, so nothing of a secure request is sent
in clear text. A request that meets more than `max_redirects` redirects
fails with `io.Error.Other`.

## Compression

The client sends `Accept-Encoding: gzip, deflate` and decodes a body with
either `Content-Encoding`. The reading methods return decoded bytes, and
the size limits count decoded bytes. With `decompress=false`, or when the
caller sets `Accept-Encoding`, the body is returned as sent.

## Limits

- An HTTP/2 connection admits up to 32 concurrent requests. Others wait
  within their request timeout. Incoming frames are limited to 16 KiB
  and header lists to 64 KiB. The client disables server push.
- Proxy authentication, persistent cookies, and browser SameSite rules
  are outside the HTTP client's scope.
- A buffered request with length framing may have one `Host` and one `Content-Length`. The
  length must match the body. The caller cannot set `Transfer-Encoding`.
- A response may send at most 32 interim (1xx) responses and 64 KiB of
  chunked trailer fields, and a server-sent event at most 64 MiB of data.
- An HTTP/1.1 response head is limited to 256 KiB and 64 headers, and one line of a
  body to 64 MiB.
- Server-sent event lines that end with a lone `\r` are not supported.

[Design record](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0283-http2-client.md)
