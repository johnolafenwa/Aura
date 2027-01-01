# Parcel Routing

A client sends `QUOTE postal_code mass` over TCP. The service tries
the first four digits of the five-digit postal code, dropping digits
from the right until a route matches.

| Digits | Route exists when |
| --- | --- |
| 4 | Prefix modulo 17 equals 9 |
| 3 | Prefix modulo 11 equals 4 |
| 2 | Prefix modulo 7 equals 3 |
| 1 | Always |

The carrier is the prefix modulo 23. Shipping costs
`100 + digits * 13 + mass * (carrier + 1)` cents. The service adds
`10000 * carrier` to the amount and negates a one-digit default route.
The result counts non-default routes. The independent model tests
string prefixes directly.

## Check

Each binary takes a positive request count. A local generator starts at
97 and advances with `r = r * 48271 % 2147483647` before each request.
One response arrives before the next request. The total sums absolute
responses. Starting at zero, the checksum multiplies by 131, adds the
signed response and takes the residue modulo 1000000007.

Run `python3 run_tests.py <binary> ...` to compare results against
known answers and check the latency report. Add `--all` before the
binary names to include the medium and large inputs.
