# Apply a Fixed-Window Rate Limit

Implement `rate_limit_step` with this signature.

```text
def rate_limit_step(start: int64, used: int64, now: int64, limit: int64, period: int64) -> list[int64]
```

Process one request in a fixed window. Start is the start time of the last
window, and used is the number of requests already accepted in it. All
quantities are signed 64-bit integers. Require 0 <= start <= now, a
positive period, a positive limit, and 0 <= used <= limit. Reject invalid
inputs without changing the state.

When now minus start reaches period, start a new window at now and accept
the request as its first use. Within an active window, accept the request
if used is less than limit and increment used. Otherwise reject it.
Return [1, window start, uses] for acceptance and [0, start, used] for
rejection.
