"""jsonschema checking the requests that the other versions check."""
import json
import sys
import time

from jsonschema import Draft202012Validator

SCHEMA = """{
  "type": "object",
  "required": ["id", "model", "messages"],
  "additionalProperties": false,
  "properties": {
    "id": {"type": "string", "pattern": "^[a-z]+-[0-9]{3}$"},
    "model": {"enum": ["small", "medium", "large"]},
    "temperature": {"type": "number", "minimum": 0, "maximum": 2},
    "max_tokens": {"type": ["integer", "null"], "minimum": 1},
    "stop": {
      "type": "array",
      "items": {"type": "string", "minLength": 1},
      "maxItems": 4,
      "uniqueItems": true
    },
    "messages": {"type": "array", "minItems": 1, "items": {"$ref": "#/$defs/message"}}
  },
  "$defs": {
    "message": {
      "type": "object",
      "required": ["role", "content"],
      "properties": {
        "role": {"enum": ["system", "user", "assistant", "tool"]},
        "content": {
          "anyOf": [
            {"type": "string", "maxLength": 80},
            {"type": "array", "items": {"$ref": "#/$defs/part"}}
          ]
        },
        "name": {"type": "string", "maxLength": 12}
      }
    },
    "part": {
      "type": "object",
      "required": ["type"],
      "properties": {
        "type": {"enum": ["text", "image"]},
        "text": {"type": "string"},
        "size": {"type": "integer", "minimum": 0}
      }
    }
  }
}"""
WORDS = 'please write a short note about the café and its menu for every day of spring'.split()


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_text(count, rng):
    return '"' + ' '.join(WORDS[next(rng) % 16] for _ in range(count)) + '"'


def make_content(rng):
    if next(rng) % 40 == 0:
        return 'null'
    if next(rng) % 4 != 0:
        return make_text(2 + next(rng) % 14, rng)
    parts = []
    for _ in range(next(rng) % 4):
        kind = 'video' if next(rng) % 30 == 0 else 'image' if next(rng) % 3 == 0 else 'text'
        text = make_text(1 + next(rng) % 8, rng)
        parts.append(f'{{"type": "{kind}", "text": {text}, "size": {next(rng) % 1000 - 20}}}')
    return '[' + ', '.join(parts) + ']'


def make_request(rng):
    fields = []
    if next(rng) % 30 != 0:
        word = WORDS[next(rng) % 7]
        number = 100 + next(rng) % 900
        id = f'"{word}_{number}"' if next(rng) % 20 == 0 else f'"{word}-{number}"'
        fields.append(f'"id": {number if next(rng) % 30 == 0 else id}')
    if next(rng) % 30 != 0:
        model = ['small', 'medium', 'large', 'huge'][next(rng) % 4 if next(rng) % 8 == 0 else 1]
        fields.append(f'"model": "{model}"')
    if next(rng) % 2 == 0:
        fields.append(f'"temperature": {next(rng) % 2 + next(rng) % 9 // 8}.5')
    if next(rng) % 2 == 0:
        limit = next(rng) % 2000
        fields.append(f'"max_tokens": {"null" if limit % 9 == 0 else limit // 9}')
    if next(rng) % 3 == 0:
        stops = [make_text(next(rng) % 9 // 4, rng) for _ in range(next(rng) % 6)]
        fields.append('"stop": [' + ', '.join(stops) + ']')
    if next(rng) % 40 == 0:
        fields.append('"user": 7')
    messages = []
    for _ in range(0 if next(rng) % 40 == 0 else 1 + next(rng) % 8):
        message = '{'
        if next(rng) % 50 != 0:
            role = ['user', 'assistant', 'tool', 'system',
                    'robot'][next(rng) % 5 if next(rng) % 9 == 0 else 0]
            message += f'"role": "{role}", '
        if next(rng) % 6 == 0:
            message += f'"name": {make_text(1 + next(rng) % 2, rng)}, '
        messages.append(message + f'"content": {make_content(rng)}}}')
    fields.append('"messages": [' + ', '.join(messages) + ']')
    return '{' + ', '.join(fields) + '}'


def main():
    count = int(sys.argv[1])
    rng = numbers(379)
    requests = [make_request(rng) for _ in range(count)]
    started = time.perf_counter()
    validator = Draft202012Validator(json.loads(SCHEMA))
    results = []
    for request in requests:
        results.append(sorted(
            ''.join(f'/{step}' for step in error.absolute_path) + ' ' + error.validator
            for error in validator.iter_errors(json.loads(request))))
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum = 0
    for result in results:
        for error in result:
            for byte in error.encode():
                checksum = (checksum * 31 + byte) % 1000000007
        checksum = (checksum * 31 + len(result)) % 1000000007
    print(f'schema_validator requests={count} '
          f'bytes={sum(len(request.encode()) for request in requests)} '
          f'valid={sum(not result for result in results)} '
          f'errors={sum(map(len, results))} checksum={checksum}')


main()
