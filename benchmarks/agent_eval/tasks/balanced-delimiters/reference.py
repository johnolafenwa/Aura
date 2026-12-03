def balanced_delimiters(text: str) -> bool:
    closing = {')': '(', ']': '[', '}': '{'}
    stack: list[str] = []
    for character in text:
        if character in '([{':
            stack.append(character)
        elif character in closing:
            if not stack or stack.pop() != closing[character]:
                return False
    return not stack
