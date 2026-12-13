# ADR-0251: Use The Remaining Upload Length

Status: Accepted.

## Context

Some servers reject chunked requests. Reading a large file into memory to
measure it would defeat streaming.

## Decision

Send a length for text, bytes and seekable files. A file starts at the
logical cursor, which accounts for read-ahead. Seek to the end and return
to that cursor before connecting. Send only that many bytes and fail on
early end of file. Generators and non-seekable handles use chunks.

Set `http.Client(chunked=true)` for chunked framing or `chunked=false`
to require a known size. Reject an unknown size in the latter mode before
connecting. Keep framing under client control to prevent conflicting
headers. File and generator requests remain single use.
