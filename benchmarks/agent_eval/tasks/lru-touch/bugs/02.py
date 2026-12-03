def lru_touch(entries, key, capacity):
    retained = [item for item in entries if item != key]
    if len(retained) == capacity and retained:
        retained.pop(0)
    return ([key] + retained)[:capacity]
