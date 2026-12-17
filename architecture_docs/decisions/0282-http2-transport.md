# 0282. Drive HTTP/2 Outside Aura Task Stacks

## Decision

Use h2 for HTTP/2 framing, header compression and flow control. Run socket
futures on two Tokio workers created on first use. Keep generators and
Aura values on the calling task. A private completion channel wakes that
task through the scheduler. A timeout or cancellation aborts its pending
operation. Other streams can continue on the same connection.

Limit each connection to 32 streams. Advertise a 64 KiB header list limit
and a 16 KiB maximum frame. Request capacity for at most one frame at a
time and send only the bytes granted by the peer.

## Consequences

The blocking I/O pool remains available for file operations and name
resolution. An HTTP/2 connection can outlive a task. HTTP entry points
own references to the transport so unused code can be discarded by the
native linker. Programs that use HTTP pay for an additional I/O runtime
and protocol stack.
