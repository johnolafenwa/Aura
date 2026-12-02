def renew_lease(expires, now, duration):
    if not (0 <= now <= expires and duration > 0) or expires + duration > 2**63 - 1:
        return -1
    return expires + duration
