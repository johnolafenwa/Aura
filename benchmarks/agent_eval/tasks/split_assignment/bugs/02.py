def split_assignment(text):
    fields = text.split("=", 1)
    return fields if len(fields) == 2 else []
