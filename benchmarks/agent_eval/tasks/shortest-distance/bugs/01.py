from collections import deque


def shortest_distance(weights, n, start, end):
    work = deque([(start, 0)])
    seen = {start}
    while work:
        node, distance = work.popleft()
        if node == end:
            return distance
        for other in range(n):
            weight = weights[node * n + other]
            if weight >= 0 and other not in seen:
                seen.add(other)
                work.append((other, distance + weight))
    return -1
