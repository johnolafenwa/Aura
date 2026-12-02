def topological_order(edges, n):
    remaining = set(range(n))
    order = []
    while remaining:
        ready = [v for v in remaining if not any(edges[v*n+u] for u in remaining)]
        if not ready:
            return []
        chosen = min(ready)
        remaining.remove(chosen)
        order.append(chosen)
    return order
