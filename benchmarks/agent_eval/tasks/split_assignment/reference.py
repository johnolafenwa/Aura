def split_assignment(text: str) -> list[str]:
    left, separator, right = text.partition("=")
    return [left, right] if separator and left else []
