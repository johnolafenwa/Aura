def unframe(text):
    if text and text[0] in "([{<" and text[-1] in ")]}>":
        return text[1:-1]
    return text
