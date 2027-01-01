#!/usr/bin/env python3
"""Checks a version against Hugging Face `tokenizers`: the tokenizer.json it
writes loads there, encodes every document to the same ids, and decodes them
to the same text; and a file that `tokenizers` saves loads in the version and
encodes the same way.

    python hf_check.py <binary> [<documents> <vocab>]

Run it with a Python that has `tokenizers`.
"""
import json
import pathlib
import struct
import subprocess
import sys
import tempfile

from tokenizers import Tokenizer

TRICKY = [
    "", " ", "  ", "\n", " \n\n ", "a  b", "x \n\n y", "it's we'll they're I'M 'S ''s x'sy '",
    "<|endoftext|>", "a<|endoftext|><|pad|>b", "<|endoftext", "<<|pad|>>", "<|pad|>  <|endoftext|>\n",
    "東京 naïve 😀 привет, Ελλάδα!", "tab\there\r\nwindows", "123456 12 3.14 -7", "!!! ??? ... ,,,",
    "\u00a0nbsp\u00a0", "'re're'll", "2024 2025 20242025 x2024", " !x ?", "end  \n", "\n\n\n", "a1b2 ... ,, !?", "\u2028line\u2029para", "\x00\x01\x7f", "Hello   wörld's 123x  \n\n  ok!!  ",
]


def read_ids(path):
    data = pathlib.Path(path).read_bytes()
    count = struct.unpack_from('<I', data, 12)[0]
    at, documents = 16, []
    for _ in range(count):
        size = struct.unpack_from('<I', data, at)[0]
        documents.append(list(struct.unpack_from(f'<{size}I', data, at + 4)))
        at += 4 + 4 * size
    return documents


def texts_of(path):
    return [json.loads(line)['text'] for line in pathlib.Path(path).read_text().splitlines() if line]


def run(binary, *arguments):
    result = subprocess.run([binary, *arguments], capture_output=True, timeout=600, text=True)
    if result.returncode != 0:
        sys.exit(f'{binary} {arguments} failed: {result.stdout}{result.stderr}')
    return result.stdout


def compare(compiled, texts, documents, label):
    wrong = 0
    for text, ids in zip(texts, documents):
        theirs = compiled.encode(text, add_special_tokens=False).ids
        if theirs != ids:
            wrong += 1
            if wrong <= 3:
                print(f'{label}: {text!r}\n  ours   {ids}\n  theirs {theirs}')
        elif compiled.decode(ids, skip_special_tokens=False) != text:
            wrong += 1
            print(f'{label}: decoding differs for {text!r}')
    print(f'{"pass" if wrong == 0 and len(texts) == len(documents) else "FAIL"} {label}: '
          f'{len(texts)} documents, {wrong} differ')
    return wrong == 0 and len(texts) == len(documents)


def main():
    binary = sys.argv[1]
    documents, vocab = (sys.argv[2], sys.argv[3]) if len(sys.argv) > 3 else ('2000', '1500')
    ok = True
    with tempfile.TemporaryDirectory() as work:
        print(run(binary, documents, vocab, work).strip())
        compiled = Tokenizer.from_file(f'{work}/tokenizer.json').compile()
        ok &= compare(compiled, texts_of(f'{work}/train.jsonl'), read_ids(f'{work}/train.ids'), 'benchmark corpus')
        with open(f'{work}/tricky.jsonl', 'w') as out:
            for text in TRICKY:
                out.write(json.dumps({'text': text}) + '\n')
        Tokenizer.from_file(f'{work}/tokenizer.json').save(f'{work}/saved.json')
        script = pathlib.Path(work) / 'check.script'
        script.write_text('load tokenizer.json\nencode_file tricky.jsonl tricky.ids tasks=3\n'
                          'load saved.json\nencode_file tricky.jsonl saved.ids tasks=2\n')
        print(run(binary, 'script', str(script), work).strip())
        ok &= compare(compiled, TRICKY, read_ids(f'{work}/tricky.ids'), 'tricky texts')
        ok &= compare(compiled, TRICKY, read_ids(f'{work}/saved.ids'), 'file saved by tokenizers')
    sys.exit(0 if ok else 1)


main()
