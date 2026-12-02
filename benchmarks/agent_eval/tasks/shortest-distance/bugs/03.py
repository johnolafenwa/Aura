from heapq import heappop, heappush


def shortest_distance(weights, n, start, end):
    work = [(0, start)]
    seen = set()
    while work:
        distance, node = heappop(work)
        if node in seen:
            continue
        seen.add(node)
        if node == end:
            return distance
        for other in range(n):
            weight = weights[other * n + node]
            if weight >= 0:
                heappush(work, (distance + weight, other))
    return -1
