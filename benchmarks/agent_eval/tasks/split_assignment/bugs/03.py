def split_assignment(text):
    fields = [field.strip() for field in text.split("=", 1)]
    return fields if len(fields) == 2 and fields[0] and fields[1] else []
