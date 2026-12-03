def unicode_slice(text: str, start: int, end: int) -> str:
    if 0 <= start <= end <= len(text):
        return text[start:end]
    return ""
