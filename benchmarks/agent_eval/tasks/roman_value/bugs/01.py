def roman_value(text):
    symbols = {"I": 1, "V": 5, "X": 10}
    if any(char not in symbols for char in text):
        return 0
    values = [symbols[char] for char in text]
    number = sum(-value if i + 1 < len(values) and value < values[i + 1] else value
                 for i, value in enumerate(values))
    return number if 1 <= number <= 39 else 0
