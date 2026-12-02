def lru_touch(entries: list[int], key: int, capacity: int) -> list[int]:
    retained = [item for item in entries if item != key]
    return ([key] + retained)[:capacity]
