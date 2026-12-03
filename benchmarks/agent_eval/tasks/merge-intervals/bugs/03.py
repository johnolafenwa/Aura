# Merges adjacent integers as if they shared an endpoint.
def merge_intervals(first_start, first_end, second_start, second_end):
    left, right = sorted(((first_start, first_end), (second_start, second_end)))
    if left[1] + 1 < right[0]:
        return [*left, *right]
    return [left[0], max(left[1], right[1])]
