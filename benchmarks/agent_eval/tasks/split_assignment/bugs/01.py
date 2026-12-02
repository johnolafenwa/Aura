def split_assignment(text):
    fields = text.split("=")
    return fields if len(fields) == 2 and fields[0] else []
