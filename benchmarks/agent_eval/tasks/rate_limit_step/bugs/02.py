def rate_limit_step(start, used, now, limit, period):
    if not (0 <= start <= now and period > 0 and limit > 0 and 0 <= used <= limit):
        return [0, start, used]
    if used == limit:
        return [0, start, used]
    if now - start >= period:
        return [1, now, 1]
    return [1, start, used + 1]
