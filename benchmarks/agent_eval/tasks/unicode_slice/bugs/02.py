def unicode_slice(text, start, end):
    encoded = text.encode("utf-8")
    if not 0 <= start <= end <= len(encoded):
        return ""
    return encoded[start:end].decode("utf-8", errors="ignore")
