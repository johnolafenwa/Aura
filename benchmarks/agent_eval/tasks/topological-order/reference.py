from heapq import heapify, heappop, heappush


def topological_order(edges: list[int], n: int) -> list[int]:
    incoming = [sum(edges[v::n]) for v in range(n)]
    ready = [v for v in range(n) if incoming[v] == 0]
    heapify(ready)
    order = []
    while ready:
        source = heappop(ready)
        order.append(source)
        for target in range(n):
            if edges[source * n + target]:
                incoming[target] -= 1
                if incoming[target] == 0:
                    heappush(ready, target)
    return order if len(order) == n else []
