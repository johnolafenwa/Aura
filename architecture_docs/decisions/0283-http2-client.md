# 0283. HTTP/2 Client Selection

## Decision

Append `protocol: str = "auto"` to `http.Client` so existing constructors
keep their arguments. For direct HTTPS, offer `h2` then `http/1.1` through
TLS application-layer protocol negotiation. Keep the established TLS
session when the server chooses HTTP/1.1 or omits negotiation. Use
`"http1"` for HTTP/1.1 only. Use `"h2c"` for prior knowledge on direct
cleartext connections. HTTPS still negotiates. Other strings return
`io.Error.InvalidInput`. Proxy connections keep their HTTP/1.1 transport.

## Rationale

Sending the HTTP/2 preface to a cleartext HTTP/1.1 service can break its
request parser. Requiring a choice there avoids probing and replay.
A failed TLS handshake never retries without certificate validation.

## Consequences

Keep one shared HTTP/2 sender for each recently used origin and CA path.
Serialize connection creation per key. A semaphore bounds live streams
even when a peer advertises a higher limit. Keep the permit with the
response until completion, failure or close. Dropping a stream leaves
other streams alone. The idle HTTP/1.1 connection count keeps its existing
contract. Clearing the pool also releases shared HTTP/2 senders.

Use the existing redirect and decompression rules. HTTP/2 carries streams
in DATA frames. A forced chunked upload omits the length on HTTP/2.
A generator can run Aura code, so the calling task pulls its next chunk
only after the previous chunk passes the flow-control wait.
