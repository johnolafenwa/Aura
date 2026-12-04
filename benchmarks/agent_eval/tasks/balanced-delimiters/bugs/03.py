def balanced_delimiters(text):
    closer = {'(': ')', '[': ']', '{': '}'}
    stack = []
    for char in text:
        if char in closer:
            stack.append(closer[char])
        elif char in ')]}' and (not stack or stack.pop() != char):
            return False
    return True
