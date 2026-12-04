def merge_intervals(first_start: int, first_end: int, second_start: int, second_end: int) -> list[int]:
    if first_end < second_start:
        return [first_start, first_end, second_start, second_end]
    if second_end < first_start:
        return [second_start, second_end, first_start, first_end]
    return [min(first_start, second_start), max(first_end, second_end)]
