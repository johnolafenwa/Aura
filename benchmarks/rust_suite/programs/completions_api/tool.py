"""Pydantic reading and writing the messages that the other versions handle."""
import sys
import time
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field, ValidationError

WORDS = ['the', 'server', 'returns', 'tokens', 'model', r'\"fast\"', r'na\u00efve', 'batch',
         'cache', r'C:\\tmp', 'café', 'prompt', 'answer', 'stop', 'long', 'short']
ROLES = ['system', 'user', 'assistant', 'tool']
MODELS = ['small-1', 'small-2', 'large-1']
CODES = {'missing': 'missing', 'extra_forbidden': 'unknown_field',
         'literal_error': 'unknown_value', 'greater_than_equal': 'out_of_range',
         'less_than_equal': 'out_of_range', 'json_invalid': 'invalid_json'}


class Strict(BaseModel):
    model_config = ConfigDict(strict=True, extra='forbid')


class Part(Strict):
    type: str
    text: str


class Message(Strict):
    role: Literal['system', 'user', 'assistant', 'tool']
    content: str | list[Part]

    def text(self):
        if isinstance(self.content, str):
            return self.content
        return ' '.join(part.text for part in self.content)


class Request(Strict):
    model: str
    messages: list[Message]
    temperature: Annotated[float, Field(ge=0, le=2)] | None = None
    max_tokens: Annotated[int, Field(ge=1)] | None = None
    stream: bool = False
    stop: list[str] | None = None


class Delta(BaseModel):
    content: str | None


class ChunkChoice(BaseModel):
    delta: Delta
    finish_reason: str | None
    index: int


class Chunk(BaseModel):
    choices: list[ChunkChoice]
    created: int
    id: str
    model: str
    object: str


class Answer(BaseModel):
    content: str
    role: str


class Choice(BaseModel):
    finish_reason: str
    index: int
    message: Answer


class Usage(BaseModel):
    completion_tokens: int
    prompt_tokens: int
    total_tokens: int


class Completion(BaseModel):
    choices: list[Choice]
    created: int
    id: str
    model: str
    object: str
    usage: Usage


class Problem(BaseModel):
    code: str
    param: str


class ErrorBody(BaseModel):
    error: Problem


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_words(least, rng):
    return ' '.join([WORDS[next(rng) % 16] for _ in range(least + next(rng) % 25)])


def make_message(fault, rng):
    role = 'robot' if fault == 3 else ROLES[next(rng) % 4]
    if fault == 4:
        return f'{{"role": "{role}"}}'
    text = make_words(3, rng)
    if next(rng) % 4 == 0:
        more = make_words(1, rng)
        return (f'{{"role": "{role}", "content": [{{"type": "text", "text": "{text}"}}, '
                f'{{"type": "text", "text": "{more}"}}]}}')
    return f'{{"role": "{role}", "content": "{text}"}}'


def make_request(rng):
    fault = next(rng) % 48
    parts = []
    if fault != 0:
        parts.append(f'"model": "{MODELS[next(rng) % 3]}"')
    if fault != 5:
        count = 1 + next(rng) % 6
        bad = next(rng) % count
        messages = [make_message(fault if at == bad else -1, rng) for at in range(count)]
        parts.append(f'"messages": [{", ".join(messages)}]')
    if fault == 1:
        parts.append('"temperature": "hot"')
    elif fault == 2:
        parts.append('"temperature": 2.5')
    elif next(rng) % 3 > 0:
        parts.append(f'"temperature": 0.{next(rng) % 10}')
    if fault == 6:
        parts.append('"max_tokens": 0')
    elif next(rng) % 3 == 0:
        parts.append(f'"max_tokens": {1 + next(rng) % 30}')
    if fault == 7:
        parts.append('"colour": true')
    if next(rng) % 4 > 0:
        parts.append('"stream": true')
    if next(rng) % 5 == 0:
        parts.append('"stop": ["stop", "halt"]')
    return '{' + ', '.join(parts) + ('' if fault == 8 else '}')


def explain(error):
    first = error.errors(include_url=False, include_input=False)[0]
    places = [place for place in first['loc'] if place not in ('float', 'int', 'str')]
    param = ''.join(f'[{place}]' if isinstance(place, int) else f'.{place}'
                    for place in places)
    return Problem(code=CODES.get(first['type'], 'wrong_type'), param=param.removeprefix('.'))


def generate(request):
    limit = request.max_tokens or 64
    stops = request.stop or []
    pieces = []
    for word in request.messages[-1].text().split():
        if word in stops:
            break
        if len(pieces) == limit:
            return pieces, 'length'
        pieces.append(' ' + word if pieces else word)
    return pieces, 'stop'


def event(number, model, content, reason):
    chunk = Chunk(
        choices=[ChunkChoice(delta=Delta(content=content), finish_reason=reason, index=0)],
        created=1700000000 + number, id=f'chatcmpl-{number:08}', model=model,
        object='chat.completion.chunk')
    return f'data: {chunk.model_dump_json()}\n\n'


def handle(number, line, totals, out):
    try:
        request = Request.model_validate_json(line)
    except ValidationError as error:
        out.append(ErrorBody(error=explain(error)).model_dump_json())
        return
    totals['valid'] += 1
    totals['temperature'] += request.temperature or 0.0
    pieces, reason = generate(request)
    if request.stream:
        totals['streamed'] += 1
        out.extend(event(number, request.model, piece, None) for piece in pieces)
        out.append(event(number, request.model, None, reason))
        out.append('data: [DONE]\n\n')
        return
    read = sum(len(message.text().split()) for message in request.messages)
    wrote = len(pieces)
    out.append(Completion(
        choices=[Choice(finish_reason=reason, index=0,
                        message=Answer(content=''.join(pieces), role='assistant'))],
        created=1700000000 + number, id=f'chatcmpl-{number:08}', model=request.model,
        object='chat.completion',
        usage=Usage(completion_tokens=wrote, prompt_tokens=read,
                    total_tokens=read + wrote)).model_dump_json())


def main():
    count = int(sys.argv[1])
    rng = numbers(6801)
    lines = [make_request(rng) for _ in range(count)]
    totals = {'valid': 0, 'streamed': 0, 'temperature': 0.0}
    out = []
    started = time.perf_counter()
    for number, line in enumerate(lines):
        handle(number, line, totals, out)
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    checksum, size = 0, 0
    for part in out:
        data = part.encode()
        size += len(data)
        checksum = (checksum * 31 + sum(data)) % 1000000007
    print(f"completions_api requests={count} valid={totals['valid']} "
          f"streamed={totals['streamed']} parts={len(out)} bytes={size} "
          f"temperature={totals['temperature']:.1f} checksum={checksum}")


main()
