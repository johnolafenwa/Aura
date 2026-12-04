# Leaves the starting offset beyond the collection for empty pages.
def page_bounds(total, page, page_size):
    start = page * page_size
    return [start, min(total, start + page_size)]
