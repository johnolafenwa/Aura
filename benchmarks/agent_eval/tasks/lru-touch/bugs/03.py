def lru_touch(entries, key, capacity):
    return [key] + [item for item in entries if item != key][:capacity]
