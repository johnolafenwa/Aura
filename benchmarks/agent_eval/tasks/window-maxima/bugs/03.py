def window_maxima(values, width):
    if not 1 <= width <= len(values):
        return []
    return [max(values[i:i + width]) for i in range(0, len(values) - width + 1, width)]
