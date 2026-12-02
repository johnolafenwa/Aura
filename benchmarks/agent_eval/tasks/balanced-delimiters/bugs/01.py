def balanced_delimiters(text):
    return all(text.count(left) == text.count(right)
               for left, right in ('()', '[]', '{}'))
