def topological_order(edges, n):
    remaining = set(range(n))
    order = []
    while remaining:
        ready = [v for v in remaining if not any(edges[u*n+v] for u in remaining)]
        if not ready:
            return []
        chosen = max(ready)
        remaining.remove(chosen)
        order.append(chosen)
    return order
