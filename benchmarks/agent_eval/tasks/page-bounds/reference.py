def page_bounds(total: int, page: int, page_size: int) -> list[int]:
    offset = page * page_size
    return [min(total, offset), min(total, offset + page_size)]
