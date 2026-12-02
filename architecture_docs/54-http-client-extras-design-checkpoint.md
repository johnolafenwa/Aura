# HTTP Client Extras

## API

`http.Client` adds `proxy`, `trust_env`, and `cookies` settings. A proxy URL
selects the next hop. Without an explicit proxy, the client reads
`HTTP_PROXY`, `HTTPS_PROXY`, and `NO_PROXY` when `trust_env` is on. HTTP
requests use absolute-form targets. HTTPS requests use `CONNECT` and then
validate the origin certificate inside the tunnel. TLS also validates an
HTTPS proxy when the proxy URL uses `https://`.

Pass `http.CookieJar()` to `cookies` to keep cookies on a client. The
client stores each `Set-Cookie` field before it follows a redirect and
selects cookies again at each destination. Selection uses the request
host, path, transport, and current time. A caller's explicit `Cookie`
field takes precedence on its origin.

`Response.get_all(name)` returns every field value in wire order. For
`Set-Cookie`, the single-value accessors expose the first field. They
never combine cookies.

`Client.request_file(method, url, file, headers)` reads an open `fs.File`
from its current position. `Client.request_stream(method, url, chunks,
headers)` pulls a generator of byte lists on demand. The request uses
HTTP/1.1 chunked transfer coding and keeps at most one source chunk in
memory. A transferred source is consumed even if the request fails.

## Errors And Limits

An invalid proxy URL or caller-supplied upload framing returns
`io.Error.InvalidInput`. A failed `CONNECT`, file read, socket write, or
TLS handshake returns the associated `io.Error`. A body-preserving
redirect is returned to the caller for a streamed upload because a
stream cannot be replayed. A redirect that changes the request to GET
can still be followed. Streamed uploads are never retried on a stale
connection.

Cookie parsing ignores invalid fields. The jar is in memory and bounded.
HTTP/2, proxy authentication, persistent cookie storage, and browser
SameSite policy are outside this checkpoint.

The implementation uses the existing native HTTP entry point. Changes
requiring a new native entry point or runtime value type need a separate
change by the owner of those files.
