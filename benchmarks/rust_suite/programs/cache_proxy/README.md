# Price Cache Proxy

A client sends `GET item tick` for one of 48 prices through a TCP
proxy. The proxy keeps a second TCP connection to a price service.
The tick is the zero-based request number. An entry retrieved at tick
`t` remains valid until just before `t + 96`.

The service quotes `((item + 3) * 7919 + tick * 31) % 1000003 + 1`.
The proxy returns a positive price for a hit and a negative price for
a miss. Only misses reach the service. The result counts hits.
The independent model stores only the last miss tick per item and
recomputes each expected price from that tick.

## Check

Each binary takes a positive request count. A local generator starts at
97 and advances with `r = r * 48271 % 2147483647` before each request.
One response arrives before the next request. The total sums absolute
responses. Starting at zero, the checksum multiplies by 131, adds the
signed response and takes the residue modulo 1000000007.

Run `python3 run_tests.py <binary> ...` to compare results against
known answers and check the latency report. Add `--all` before the
binary names to include the medium and large inputs.
