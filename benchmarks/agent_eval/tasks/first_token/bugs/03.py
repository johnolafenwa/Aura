import re

def first_token(text):
    match = re.match(r"[ \t]*([a-zA-Z0-9_]+)", text)
    return match.group(1) if match else ""
