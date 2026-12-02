def unicode_slice(text, start, end):
    if not 0 <= start <= end < len(text):
        return ""
    return text[start:end]
