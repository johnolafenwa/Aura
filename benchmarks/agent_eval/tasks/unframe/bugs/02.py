def unframe(text):
    pairs = {"(": ")", "[": "]", "{": "}"}
    while len(text) >= 2 and pairs.get(text[0]) == text[-1]:
        text = text[1:-1]
    return text
