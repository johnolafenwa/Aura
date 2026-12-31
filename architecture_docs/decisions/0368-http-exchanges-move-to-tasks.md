# ADR-0368: An HTTP exchange can move to another task

Status: Accepted.

## Context

`net.HttpListener.accept` gives a `net.HttpExchange`, a request and the means
to answer it. It was a host resource like a file, so a task could not take
one. A server then answered one request at a time, or wrote every answer from
the task that also waits for new requests. One slow answer stopped all others.

`http.Stream`, the client's side of an answer, passed the checker's `Transfer`
rule and then failed the check of the generated MIR. Each kept its own list.

## Decision

- `net.HttpExchange` is `Transfer`. A task or a queue takes it with `own`, so
  one task holds it at a time. Its state is behind one lock, as the client's
  stream is.
- The checker and the MIR validator ask one function, `is_transfer_resource`,
  which host types may move.
- `net.TcpStream`, `net.TlsStream`, `net.UnixStream` and `net.WebSocket` stay
  as they are. The same argument holds for them, and no program has needed it.
- A task started inside an imported module runs that module's function. Before,
  a function of the same name in the entry file was taken instead.

## Consequences

- A server starts one task for each request, as
  `examples/io/http_tasks.au` shows.
- `accept` still reads the whole request, so a client that sends slowly holds
  up the ones behind it for at most 30 seconds.
