"""Jinja2 rendering the conversations that the other versions render, set up as transformers does."""
import json
import sys
import time

from jinja2.ext import loopcontrols
from jinja2.sandbox import ImmutableSandboxedEnvironment

TEMPLATE = r"""
{%- if messages[0].role == 'system' %}
    {%- set system = messages[0].content|trim %}
    {%- set first = 1 %}
{%- else %}
    {%- set system = 'You are a helpful assistant.' %}
    {%- set first = 0 %}
{%- endif %}
{{- '<|im_start|>system\n' + system }}
{%- if tools %}
    {{- '\n\n# Tools\n\nYou may call one or more functions.\n<tools>' }}
    {%- for tool in tools %}
        {{- '\n' }}
        {{- tool|tojson }}
    {%- endfor %}
    {{- '\n</tools>\nPut each call between <tool_call></tool_call> tags.' }}
{%- endif %}
{{- '<|im_end|>\n' }}
{%- set ns = namespace(last_question=0) %}
{%- for message in messages %}
    {%- if message.role == 'user' %}
        {%- set ns.last_question = loop.index0 %}
    {%- endif %}
{%- endfor %}
{%- for message in messages %}
    {%- if loop.index0 < first %}
        {%- continue %}
    {%- endif %}
    {%- if message.role == 'tool' %}
        {%- if loop.previtem.role != 'tool' %}
            {{- '<|im_start|>user' }}
        {%- endif %}
        {{- '\n<tool_response>\n' + message.content + '\n</tool_response>' }}
        {%- if loop.last or loop.nextitem.role != 'tool' %}
            {{- '<|im_end|>\n' }}
        {%- endif %}
    {%- elif message.role == 'assistant' %}
        {{- '<|im_start|>assistant' }}
        {%- if message.content %}
            {%- set content = message.content %}
            {%- if loop.index0 < ns.last_question and '</think>' in content %}
                {%- set content = content.split('</think>')[-1].lstrip() %}
            {%- endif %}
            {{- '\n' + content }}
        {%- endif %}
        {%- for call in message.tool_calls %}
            {{- '\n<tool_call>\n{"name": ' }}
            {{- call.name|tojson }}
            {{- ', "arguments": ' }}
            {{- call.arguments|tojson }}
            {{- '}\n</tool_call>' }}
        {%- endfor %}
        {{- '<|im_end|>\n' }}
    {%- else %}
        {{- '<|im_start|>' + message.role + '\n' + message.content|trim + '<|im_end|>\n' }}
    {%- endif %}
{%- endfor %}
{%- if messages[-1].role != 'assistant' %}
    {{- '<|im_start|>assistant\n' }}
{%- endif %}
"""
WORDS = 'model data tensor please check the weather in a file for every batch loss and tokens'.split()


def numbers(state):
    while True:
        state = state * 48271 % 2147483647
        yield state


def make_text(count, rng):
    parts = []
    for _ in range(count):
        word = WORDS[next(rng) % 16]
        style = next(rng) % 24
        if style == 0:
            word += '.\n'
        elif style == 1:
            word = f'"{word}"'
        elif style == 2:
            word = 'café'
        elif style == 3:
            word = 'C:\\' + word
        elif style == 4:
            word = f'<b>{word}</b>'
        elif style == 5:
            word = str(next(rng) % 10000)
        parts.append(word)
    return ' '.join(parts)


def make_tool(name, description, parameters):
    return {'type': 'function', 'function': {
        'name': name, 'description': description, 'parameters': {
            'type': 'object',
            'properties': {name: {'type': kind, 'description': text}
                           for name, kind, text, _ in parameters},
            'required': [name for name, _, _, required in parameters if required]}}}


TOOLS = [
    make_tool('get_weather', 'Current weather for a city, as "degrees, sky".', [
        ('city', 'string', 'The city to use.', True),
        ('days', 'integer', 'Days ahead.', False)]),
    make_tool('search_files', 'Finds files by content.', [
        ('query', 'string', 'The query to use.', True),
        ('folders', 'array', 'Where to look.\nAll folders if empty.', True),
        ('hidden', 'boolean', 'Hidden files too.', False)]),
    make_tool('run_code', 'Runs a script and returns what it prints.', [
        ('source', 'string', 'The source to use.', True)]),
]


def make_call(tool, rng):
    arguments = {}
    for name, parameter in tool['function']['parameters']['properties'].items():
        value = next(rng) % 2 == 0
        if parameter['type'] == 'string':
            value = make_text(1 + next(rng) % 12, rng)
        elif parameter['type'] == 'integer':
            value = next(rng) % 14
        elif parameter['type'] == 'array':
            value = [make_text(1, rng) for _ in range(next(rng) % 4)]
        arguments[name] = value
    return {'name': tool['function']['name'], 'arguments': arguments}


def make_conversation(rng):
    messages = []

    def add(role, content, **extra):
        messages.append({'role': role, 'content': content, **extra})

    if next(rng) % 4 != 0:
        add('system', make_text(20, rng))
    offered = next(rng) % 4
    for _ in range(1 + next(rng) % 8):
        add('user', make_text(5 + next(rng) % 40, rng) + '\n')
        if offered > 0 and next(rng) % 2 == 0:
            calls = [make_call(TOOLS[next(rng) % offered], rng) for _ in range(1 + next(rng) % 2)]
            opening = make_text(4, rng) if next(rng) % 2 == 0 else ''
            add('assistant', opening, tool_calls=calls)
            for _ in calls:
                add('tool', make_text(next(rng) % 60, rng))
        answer = make_text(10 + next(rng) % 80, rng)
        if next(rng) % 3 == 0:
            answer = f'<think>\n{make_text(30, rng)}\n</think>\n\n{answer}'
        add('assistant', answer)
    if next(rng) % 8 != 0:
        messages.pop()
    return messages, TOOLS[:offered]


def main():
    count = int(sys.argv[1])
    rng = numbers(331)
    conversations = [make_conversation(rng) for _ in range(count)]
    environment = ImmutableSandboxedEnvironment(trim_blocks=True, lstrip_blocks=True,
                                                extensions=[loopcontrols])
    environment.filters['tojson'] = lambda value: json.dumps(value, ensure_ascii=False)
    template = environment.from_string(TEMPLATE)
    started = time.perf_counter()
    prompts = [template.render(messages=messages, tools=tools)
               for messages, tools in conversations]
    print(f'work_s {time.perf_counter() - started:.6f}', file=sys.stderr)
    size = checksum = 0
    for prompt in prompts:
        data = prompt.encode()
        size += len(data)
        for byte in data:
            checksum = (checksum * 31 + byte) % 1000000007
    print(f'chat_template conversations={count} '
          f'messages={sum(len(messages) for messages, _ in conversations)} '
          f'bytes={size} checksum={checksum}')


main()
