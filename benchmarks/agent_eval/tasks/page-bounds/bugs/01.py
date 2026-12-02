# Treats the page number as one-based.
def page_bounds(total, page, page_size):
    start = min(total, max(0, page - 1) * page_size)
    return [start, min(total, start + page_size)]
