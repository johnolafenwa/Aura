# LRU Cache Access

Update the recency order of a least-recently-used cache after accessing
`key`. The list `entries` holds distinct cache keys from most recent to
least recent. Move an existing key to the front. Insert a missing key
at the front, evicting the least recent key if the cache is full. Keep
the relative order of all retained keys. A zero-capacity cache stays
empty. Capacity is between 0 and 64 inclusive. The input holds at most
`capacity` keys.

Aura: `def lru_touch(entries: list[int64], key: int64, capacity: int64) -> list[int64]`

Python: `def lru_touch(entries: list[int], key: int, capacity: int) -> list[int]`
