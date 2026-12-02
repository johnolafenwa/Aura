def renew_lease(expires: int, now: int, duration: int) -> int:
    extended = expires + duration
    if 0 <= now < expires and duration > 0 and extended < 2**63:
        return extended
    return -1
