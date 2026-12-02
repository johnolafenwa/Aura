def rate_limit_step(start: int, used: int, now: int, limit: int, period: int) -> list[int]:
    if not (0 <= start <= now and limit > 0 and period > 0 and 0 <= used <= limit):
        return [0, start, used]
    if now - start >= period:
        return [1, now, 1]
    if used < limit:
        return [1, start, used + 1]
    return [0, start, used]
