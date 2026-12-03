def balanced_delimiters(text):
    depth = 0
    for char in text:
        if char in '([{':
            depth += 1
        if char in ')]}':
            depth -= 1
            if depth < 0:
                return False
    return depth == 0
