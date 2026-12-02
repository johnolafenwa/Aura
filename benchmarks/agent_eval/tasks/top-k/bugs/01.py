def top_k(values, k):
    return sorted(set(values), reverse=True)[:max(0, k)]
