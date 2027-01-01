# Token Gateway

A client sends `TAKE user tick cost` requests to a TCP gateway for
12 users. Every user starts with 36 tokens. A logical tick passes
after four requests. Each tick restores two tokens up to the limit.
The client varies the cost from one to 17 tokens.

A successful request spends the cost and returns the balance plus
one. A refusal leaves the balance untouched and returns minus the
number of ticks until the user can afford the request. The result
counts accepted requests. The independent model refills all accounts
on tick boundaries. The implementations refill only the account in use.

## Check

Each binary takes a positive request count. A local generator starts at
97 and advances with `r = r * 48271 % 2147483647` before each request.
One response arrives before the next request. The total sums absolute
responses. Starting at zero, the checksum multiplies by 131, adds the
signed response and takes the residue modulo 1000000007.

Run `python3 run_tests.py <binary> ...` to compare results against
known answers and check the latency report. Add `--all` before the
binary names to include the medium and large inputs.
