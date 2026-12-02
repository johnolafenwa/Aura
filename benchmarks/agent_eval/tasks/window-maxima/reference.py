from collections import deque


def window_maxima(values: list[int], width: int) -> list[int]:
    if not 1 <= width <= len(values):
        return []
    pending = deque()
    result = []
    for i, value in enumerate(values):
        if pending and pending[0] <= i - width:
            pending.popleft()
        while pending and values[pending[-1]] <= value:
            pending.pop()
        pending.append(i)
        if i + 1 >= width:
            result.append(values[pending[0]])
    return result
