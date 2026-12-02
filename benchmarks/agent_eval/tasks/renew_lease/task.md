# Renew an Active Lease

Implement `renew_lease` with this signature.

```text
def renew_lease(expires: int64, now: int64, duration: int64) -> int64
```

Return the new expiration time when renewing an active lease. Timestamps
are nonnegative signed 64-bit integers. The lease is active only before
its expiration time. A successful renewal extends the lease from its
present expiration time by the given positive duration. Return -1 if a
timestamp is negative, the lease is inactive, the duration is zero or
negative, or the new timestamp exceeds the maximum signed 64-bit integer.
