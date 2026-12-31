# Lease Server

Four clients share a TCP connection to manage eight resources. Each
request contains a verb, resource, client and logical tick. One tick
passes per request. An acquisition at tick `t` expires at tick `t + 24`.
Only an unoccupied resource accepts `ACQUIRE`. Each successful
acquisition issues the next positive fencing token.

Only the current owner can `RENEW` for 24 ticks or `RELEASE`.
Both operations return the active token on success. A conflict returns
minus the owner's ID plus one in magnitude. Acting on a missing lease
returns -5. The result counts all successful operations. The independent
model removes expired entries before processing the next request.

## Check

Each binary takes a positive request count. A local generator starts at
97 and advances with `r = r * 48271 % 2147483647` before each request.
One response arrives before the next request. The total sums absolute
responses. Starting at zero, the checksum multiplies by 131, adds the
signed response and takes the residue modulo 1000000007.

Run `python3 run_tests.py <binary> ...` to compare results against
known answers and check the latency report. Add `--all` before the
binary names to include the medium and large inputs.
