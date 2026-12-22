# HTTP/2 Transport

Use the maintained Rust h2 crate for frames, stream state, flow control and
HPACK header compression. A shared Tokio I/O runtime drives connections.
Aura tasks keep their current synchronous interface. They park through the
scheduler while waiting for I/O and check cancellation and deadlines.
Keep generator evaluation on the calling task. Hand off only owned data.
Keep protocol entry points behind the HTTP host calls so the native linker
can discard them in programs without HTTP. Compare stripped binaries with
and without HTTP on the same toolchain.

## Client

Offer h2 and http/1.1 through application-layer protocol negotiation
(ALPN) on validated direct TLS connections. Keep HTTP/1.1 for a peer
without ALPN, proxies and forced HTTP/1.1. Allow explicit prior knowledge
on cleartext connections. Share a bounded pool of send handles keyed by
origin and trust settings. Keep redirects, cookies, decoding and read
budgets above the transport. Never replay a consumed generator.

## Listener

Accept cleartext HTTP/2 by prior knowledge. The HTTP listener has no TLS
configuration. Keep the existing dictionary methods and expose repeated
values separately. Write streamed responses as HTTP/1.1 chunks or HTTP/2
DATA. Keep complete request bodies for the existing exchange API.

## Bounds And Errors

Start with 32 concurrent streams per connection, 64 KiB header lists,
16 KiB frames and 16 MiB incoming request bodies. Bound queued exchanges
and active connections as well. Reserve send capacity before writing.
Return receive capacity as data is consumed. Map invalid options to
InvalidInput, invalid peer data to InvalidData, and preserve typed timeout,
cancellation and closed-stream failures. Reject oversized requests per
stream where possible. Test with loopback peers including stalled readers.

## Exclusions

Prior knowledge avoids the deprecated HTTP/1.1 Upgrade handshake.
Server push, HTTP/3, proxy protocol upgrades and a new certificate
configuration API are separate features.

## Native Size

Build the same two examples with the direct backend and standalone
release runtime on Linux x86-64. Compare with f931c6fd. These measurements
use Rust 1.95.0 and LLVM 22.1.2. Sizes depend on the linker and platform.

| Example | Base bytes | With HTTP/2, original strip flags | Final bytes |
| --- | ---: | ---: | ---: |
| `examples/basics/hello_world.au` | 1,228,312 | 1,236,688 | 1,153,080 |
| `examples/io/http_streamed_upload.au` | 5,657,072 | 6,875,080 | 6,561,448 |

With the same strip flags, the HTTP example adds 1,218,008 bytes.
The symbol check finds no HTTP/2 or Tokio code outside HTTP programs,
excluding merged drop glue. Link-time optimization retains some shared
constants and file names even after section removal. To keep the small
program within its original size, Linux drops the static symbol table
when the same conditions that allow macOS symbol pruning hold. Keep
the existing policy for foreign calls, inline assembly, explicit symbol
retention, debug builds and cross-target builds.
