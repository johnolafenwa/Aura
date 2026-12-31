"""Compares the tokenizer with the reference, Hugging Face's `tokenizers`.

    pip install tokenizers==0.23.3 transformers jinja2
    aura build src/text/tool.au -o /tmp/tool
    python3 scripts/compare.py /tmp/tool folder [--cases 20000] [--seed 1] [--text file ...]

`folder` holds the `tokenizer.json` and `tokenizer_config.json` of a model.
The cases are texts of many scripts, random mixtures of characters that are
hard to cut into words, and the paragraphs of the files given with `--text`.
"""

import argparse
import json
import pathlib
import random
import subprocess
import sys
import tempfile

from tokenizers import Tokenizer

FIXED = [
    "", " ", "  ", "\n", "\r\n", " \n ", "a", "Hello, world!", "it's I'LL we'Ve 'sab ''s a'd", "'\u017f 'S",
    "1234567890 12 1 \u0663\u0664\u0665\u0666", "\u4f60\u597d\uff0c\u4e16\u754c\u3002", "\u0928\u092e\u0938\u094d\u0924\u0947 \u0926\u0941\u0928\u093f\u092f\u093e",
    "\U0001f468\u200d\U0001f469\u200d\U0001f467\u200d\U0001f466 \U0001f1f3\U0001f1ec \U0001f44d\U0001f3fd", "e\u0301 \u1100\u1161\u11a8 \u212b \u1e9b\u0323 q\u0307\u0323 \u0344",
    "\u0301lead", "def f(x):\n    return x + 1\n\n\n    # done\t\t\n", "a\u00a0b\u3000c\u2028d", "<|im_start|>user\nhi<|im_end|>",
    "<|begin_of_text|><|eot_id|><think>x</think><|im_end", "a" * 5000, " " * 3000 + "x", "ab" * 3000, "\u0301" * 500, "=" * 2000 + "\n",
    "https://example.com/a?b=c&d=%20e#f", "\x00\x01\x7f\u0085\ufeff\ufffd",
]
SCRIPTS = [
    (0x20, 0x7F), (0x20, 0x7F), (0x20, 0x7F), (0xA0, 0x250), (0x300, 0x370), (0x370, 0x600), (0x600, 0x780), (0x900, 0xE00),
    (0xE00, 0x1000), (0x1100, 0x1200), (0x1E00, 0x2100), (0x2000, 0x2070), (0x3000, 0x3100), (0x4E00, 0x9FFF),
    (0xAC00, 0xD7A4), (0xF900, 0xFB50), (0x1D100, 0x1D800), (0x1F300, 0x1FA00), (0x100, 0x30000),
]
PIECES = ["'s", "'LL", " ", "  ", "\n", "\r\n", "\t", "1", "23", "4567", "the", " and", "ing", "...", "!?", "_", "\u00e9", "e\u0301", "<|", "|>", "<think>"]


def random_text(rng):
    parts = []
    for _ in range(rng.randrange(1, 30)):
        if rng.random() < 0.4:
            parts.append(rng.choice(PIECES))
            continue
        low, high = rng.choice(SCRIPTS)
        for _ in range(rng.randrange(1, 6)):
            code = rng.randrange(low, high)
            if not 0xD800 <= code < 0xE000:
                parts.append(chr(code))
    return "".join(parts)


def run(tool, folder, mode, cases):
    with tempfile.TemporaryDirectory() as scratch:
        path = pathlib.Path(scratch) / "cases.jsonl"
        path.write_text("".join(json.dumps(case) + "\n" for case in cases), encoding="utf-8")
        output = subprocess.run([tool, folder / "tokenizer.json", mode, path], check=True, capture_output=True, text=True)
    lines = output.stdout.split("\n")[:-1]
    if len(lines) != len(cases):
        sys.exit(f"{mode}: {len(lines)} answers to {len(cases)} cases: {output.stdout[:300]}")
    return lines


def report(mode, cases, found, expected):
    wrong = [i for i in range(len(cases)) if found[i] != expected[i]]
    print(f"{mode}: {len(cases) - len(wrong)} of {len(cases)} cases agree")
    for i in wrong[:5]:
        print(f"  {str(cases[i])[:200]!r}\n    found    {found[i][:300]}\n    expected {expected[i][:300]}")
    return not wrong


def talks(rng, texts):
    """Conversations of every order of roles, without names of special tokens."""
    found = []
    for _ in range(400):
        roles = ["system"] if rng.random() < 0.5 else []
        roles += rng.choices(["user", "assistant", "user", "assistant", "system"], k=rng.randrange(1, 6))
        messages = [{"role": role, "content": rng.choice(texts).replace("<|", "< |")} for role in roles]
        for message in messages:
            if message["role"] == "assistant" and rng.random() < 0.5:
                message["content"] = f"<think>\n{rng.choice(texts).replace('<|', '< |')}\n</think>\n\n" + message["content"]
            elif rng.random() < 0.1:
                message["content"] = f"<tool_response>{message['content']}</tool_response>"
        found.append({"messages": messages, "think": rng.random() < 0.5})
    return found


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("tool")
    parser.add_argument("folder", type=pathlib.Path)
    parser.add_argument("--cases", type=int, default=20000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--text", action="append", default=[], type=pathlib.Path)
    options = parser.parse_args()
    rng = random.Random(options.seed)
    reference = Tokenizer.from_file(str(options.folder / "tokenizer.json"))

    cases = FIXED + [random_text(rng) for _ in range(options.cases)]
    for path in options.text:
        text = path.read_text(encoding="utf-8")
        cases += [text, *text.split("\n\n")]
    ids = [found.ids for found in reference.encode_batch(cases)]
    good = report("encode", cases, run(options.tool, options.folder, "encode", cases), list(map(str, ids)))

    size = reference.get_vocab_size()
    lists = ids + [[rng.randrange(size + 50) for _ in range(rng.randrange(40))] for _ in range(options.cases)]
    texts = [reference.decode(one, skip_special_tokens=False) for one in lists]
    found = run(options.tool, options.folder, "decode", [{"ids": one} for one in lists])
    texts = [json.dumps(text) for text in texts]
    good &= report("decode", lists, [json.dumps(json.loads(line)) if line[:1] == '"' else line for line in found], texts)

    from transformers import AutoTokenizer

    chat = AutoTokenizer.from_pretrained(options.folder)
    cases = talks(rng, [case for case in cases if len(case) < 400 and case == case.strip("\x1c\x1d\x1e\x1f")])
    expected = []
    for case in cases:
        text = chat.apply_chat_template(
            case["messages"], tokenize=False, add_generation_prompt=True, enable_thinking=case["think"], date_string="26 Jul 2024"
        )
        expected.append(str(reference.encode(text, add_special_tokens=False).ids))
    good &= report("chat", cases, run(options.tool, options.folder, "chat", cases), expected)
    sys.exit(0 if good else 1)


if __name__ == "__main__":
    main()
