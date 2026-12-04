import re


def first_token(text: str) -> str:
    token = re.match(r"[ \t]*([^ \t]+)", text)
    return token.group(1) if token else ""
