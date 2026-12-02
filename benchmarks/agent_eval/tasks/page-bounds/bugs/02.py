# Returns an inclusive end position.
def page_bounds(total, page, page_size):
    start = min(total, page * page_size)
    return [start, min(total, start + page_size) - 1]
