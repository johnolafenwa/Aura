# ADR-0253: Data Format Contracts

Status: Accepted

## Decision

Expose the CSV record limit as `csv.max_record_bytes()`. A caller can
check a buffer size against the same limit the reader and writer use.
The result is 67,108,864 bytes. A change to that limit changes the
contract.

Specify `http.Response.ok()` in terms of the status on the response.
A true result proves the status is from 200 to 299. A false result
excludes those values. The contract makes no assumption about how the
response was built.

## Consequences

A caller can use these facts in another contract. The runtime checks
each promise on return. The CSV writer reads the limit outside the
field loop, so wide rows do not pay one check per field.
