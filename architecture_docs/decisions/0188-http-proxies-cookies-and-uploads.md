# ADR-0188: Proxy Routing, Cookies, And Streamed Uploads

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0082

## Decision

A proxy is a client setting. An explicit proxy takes precedence over the
process environment. Environment selection uses the current request URL,
including after redirects. Connection reuse includes the proxy identity
in its key. An HTTPS origin keeps its own certificate validation when
reached through a CONNECT tunnel. The proxy and origin can each use TLS
and are validated independently.

A client keeps cookies only when configured with a `CookieJar`. Passing
the same jar to multiple clients shares its state. Cookie storage is
in memory. Origin matching also prevents forwarding a caller-supplied
cookie to another origin during a redirect.

The response exposes repeated header values in wire order. `Set-Cookie`
is never combined into a single field because its date can include
commas and each field describes a separate cookie.

Uploads use HTTP/1.1 chunks. Files are read from their current positions.
The generator API yields byte lists. The client cannot replay these
sources and only follows redirects that discard the upload.
