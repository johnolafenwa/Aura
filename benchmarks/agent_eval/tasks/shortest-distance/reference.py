def shortest_distance(weights: list[int], n: int, start: int, end: int) -> int:
    distances: list[int | None] = [None] * n
    distances[start] = 0
    pending = set(range(n))
    while pending:
        reached = [node for node in pending if distances[node] is not None]
        if not reached:
            return -1
        nearest = min(reached, key=distances.__getitem__)
        distance = distances[nearest]
        if nearest == end:
            return distance
        pending.remove(nearest)
        for node in pending:
            weight = weights[nearest * n + node]
            if weight >= 0:
                alternative = distance + weight
                if distances[node] is None or alternative < distances[node]:
                    distances[node] = alternative
    return -1
