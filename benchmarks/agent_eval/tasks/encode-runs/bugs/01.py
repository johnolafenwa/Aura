# Only flushes when a new run starts.
def encode_runs(values):
    result = []
    for i, value in enumerate(values):
        if i == 0 or value != values[i - 1]:
            if i > 0:
                result.append([values[start], i - start])
            start = i
    return result
