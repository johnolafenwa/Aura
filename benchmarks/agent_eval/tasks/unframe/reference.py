def unframe(text: str) -> str:
    pairs = {"(": ")", "[": "]", "{": "}"}
    if len(text) >= 2 and pairs.get(text[0]) == text[-1]:
        return text[1:-1]
    return text
