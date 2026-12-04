def top_k(values, k):
    ordered = sorted(values)
    return ordered[-max(0, k):][::-1]
