def renew_lease(expires, now, duration):
    if not (0 <= now < expires and duration > 0):
        return -1
    return expires + duration
