# 0284. Stream HTTP Responses On An Exchange

## Decision

Use the existing cleartext listener for HTTP/1.1 and prior-knowledge
HTTP/2. Detect the connection preface before parsing an HTTP/1.1 head.
An HTTP/2 connection driver keeps accepting streams while tasks process
earlier requests. Each exchange receives a complete, size-limited request
and owns the right to send one response.

Keep the dictionary API for compatibility. Add `header_items()` and
accept a list of name and value pairs in `start_response`. Preserve
repeated values for a name. HTTP/2 groups fields by name.

A mutable exchange accepts `start_response`, zero or more `write_chunk`
calls and one `finish_response`. Empty writes do nothing. The transport
controls framing. It rejects caller framing fields before writing.
Use the existing I/O error type for failed writes and closed exchanges.

## Consequences

A producer can wait between writes without buffering the response.
An unfinished exchange closes its HTTP/1.1 socket or releases its
HTTP/2 stream. The request and response bodies need no new resource type.
The listener has no TLS configuration. Provide TLS termination separately.
