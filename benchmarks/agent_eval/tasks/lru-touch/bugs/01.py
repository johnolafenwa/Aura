def lru_touch(entries, key, capacity):
    if key in entries:
        return entries
    return ([key] + entries)[:capacity]
