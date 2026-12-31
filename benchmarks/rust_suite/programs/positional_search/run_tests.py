#!/usr/bin/env python3
"""Compare full traces and snapshots against fixed answers and a scan model."""

from collections import Counter, defaultdict
from pathlib import Path
import subprocess
import sys
import tempfile


def checksum(text):
    result = 17
    for byte in text.encode("ascii"):
        result = (result * 131 + byte) % 1000000007
    return result


def rows(values):
    return ";".join(values) or "-"


def csv(values):
    return ",".join(map(str, values)) or "-"


def benchmark(n):
    # A forward scan over term counts is independent of the inverted
    # index, query parser, revision storage and ranked operators.
    seed = 73

    def draw(limit):
        nonlocal seed
        seed = seed * 48271 % 2147483647
        return seed % limit

    history = {}
    replies = []
    for i in range(1, n + 1):
        year, category = 2000 + draw(25), f"c{draw(5)}"
        words = [f"w{draw(128)}" for _ in range(24)]
        title, body = ["Field", "notes"] + words[:4], ["Old", "road"] + words[4:]
        history[i] = [(1, year, category, title, body)]
        replies.append(f"ok {i}:1")
    for i in range(11, n + 1, 11):
        history[i].append((0, *history[i][0][1:]))
        replies.append(f"ok {i}:2")
    for i in range(13, n + 1, 13):
        if i % 11:
            w = f"w{i % 128}"
            history[i].append((1, 2024, "c1", ["Field", "update", w],
                               ["New", "road", "old", "road", w]))
            replies.append(f"ok {i}:2")

    lines = ["ARCHIVE 1 1"]
    articles = {}
    counts = {}
    postings = defaultdict(list)
    token_count = 0
    for i, versions in history.items():
        for rev, (live, year, category, title, body) in enumerate(versions, 1):
            text = " ".join(title) + "|" + " ".join(body)
            lines.append(f"D {i} {rev} {live} {year} {category} {text}")
        if not live:
            continue
        articles[i] = year, category
        title, body = [w.lower() for w in title], [w.lower() for w in body]
        counts[i] = Counter(title), Counter(body)
        token_count += len(title) + len(body)
        for word in set(title + body):
            left = csv(j for j, w in enumerate(title) if w == word)
            right = csv(j for j, w in enumerate(body) if w == word)
            postings[word].append(f"P {word} {i} {left} {right}")
    versions = len(lines) - 1
    lines += ["S recent year:2020..2024 AND category:c1", 'S roads "old road"']
    for word in sorted(postings):
        lines.extend(postings[word])
    payload = "".join(line + "\n" for line in lines)
    num_rows = sum(map(len, postings.values()))
    snapshot = payload + f"END {versions} 2 {num_rows} {checksum(payload)}\n"
    total = len(articles)
    replies += ["ok", "ok", "ok 1", "ok 1", "ok",
                f"generation=1 ids={n} live={total} versions={versions} "
                f"words={len(postings)} tokens={token_count}"]

    def score(word, field=None):
        raw = {}
        for i, (left, right) in counts.items():
            freq = 3 * left[word] if field != "body" else 0
            if field != "title":
                freq += right[word]
            if freq:
                raw[i] = freq
        return {i: v * (1 + total // len(raw)) for i, v in raw.items()}

    def hits(values, order, limit):
        replies.append(rows(f"{i}:{values[i]}" for i in sorted(values, key=order)[:limit]))

    matched = 0
    for _ in range(n // 16 + 1):
        a, b = f"w{draw(128)}", f"w{draw(128)}"
        left, right = score(a), score(b)
        both = {i: left[i] + right[i] for i in left.keys() & right.keys()}
        hits(both, lambda i: (-both[i], i), 5)
        x, y = score(a, "title"), score(b, "body")
        either = {i: x.get(i, 0) + y.get(i, 0) for i in x.keys() | y.keys()}
        hits(either, lambda i: (-articles[i][0], -either[i], i), 3)
        # Each live article has exactly one body occurrence of "old road".
        matched += len(left)
        replies.append(f"hits={len(left)} score={sum(left.values()) + 4 * len(left)}")
        groups = defaultdict(list)
        for i, value in right.items():
            groups[articles[i][1]].append(value)
        order = sorted(groups, key=lambda k: (-len(groups[k]), -sum(groups[k]), k))
        replies.append(rows(f"{k}:{len(groups[k])}:{sum(groups[k])}" for k in order[:3]))
        hits({i: v for i, v in left.items() if articles[i][1] != "c2"}, int, 4)
    result = checksum("".join(line + "\n" for line in replies))
    return (f"positional_search documents={n} requests={len(replies)} matches={matched} "
            f"checksum={result}\n", snapshot)


def invoke(binary, *args):
    command = [binary, *args]
    run = subprocess.run(command, capture_output=True, text=True, timeout=180)
    assert run.returncode == 0, (command, run.stderr)
    return run.stdout


def suite(binary):
    fixtures = Path(__file__).parent / "tests"
    for case in sorted(fixtures.glob("*.txt")):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "trace"
            for group in case.read_text().strip().split("\n\n"):
                trace = [line.split(" -> ", 1) for line in group.splitlines()]
                path.write_text("".join(command + "\n" for command, _ in trace))
                output = invoke(binary, "script", path, tmp).splitlines()
                assert len(output) == len(trace), (case, output)
                for (command, expected), actual in zip(trace, output):
                    assert actual == expected, (binary, case, command, expected, actual)
        print("pass", binary, case.name)
    with tempfile.TemporaryDirectory() as tmp:
        index = Path(tmp) / "index.txt"
        for n in (1, 17, 64, 148):
            expected, snapshot = benchmark(n)
            actual = invoke(binary, str(n), tmp)
            assert actual == expected, (binary, n, expected, actual)
            assert index.read_bytes() == snapshot.encode(), (binary, n, "snapshot")
        script = Path(tmp) / "cmd"
        script.write_text("CHECK\n")
        assert invoke(binary, "script", script, tmp) == "ok\n"
        # A plausible but false position must fail even with a valid hash.
        body, trailer = snapshot.rsplit("END ", 1)
        altered = body.replace("P field 1 0 -", "P field 1 1 -")
        assert altered != body
        valid_hash = "END " + trailer.rsplit(" ", 1)[0] + f" {checksum(altered)}\n"
        def repack(payload):
            return payload + "END " + trailer.rsplit(" ", 1)[0] + f" {checksum(payload)}\n"

        invalid_files = [
            snapshot[:-5], altered + valid_hash, snapshot + "junk\n",
            snapshot.rstrip("\n"), snapshot.replace("\n", "\r\n"),
            repack(body.replace("S roads ", "S roads AND ")),
            repack(body.replace("D 1 1 ", "D 1 2 ", 1)),
            repack(body.replace("P field 1 0 -", "P field 1 0,0 -")),
            repack(body.replace("ARCHIVE 1 1", "ARCHIVE 1 0")),
            repack(body.replace("D 1 1 1", "D 1 1 0", 1)),
        ]
        for invalid in invalid_files:
            index.write_text(invalid)
            attempt = subprocess.run([binary, "script", script, tmp], capture_output=True,
                                     timeout=180)
            assert attempt.returncode != 0, "accepted corrupt index"
        # A tombstone may only be followed by a copy of an earlier
        # revision. A fabricated edit could otherwise match every posting.
        history = ("ARCHIVE 1 1\n"
                   "D 1 1 1 2023 news old|road\n"
                   "D 1 2 0 2023 news old|road\n"
                   "D 1 3 1 2023 news new|road\n"
                   "P new 1 0 -\n"
                   "P road 1 - 0\n")
        index.write_text(history + f"END 3 0 2 {checksum(history)}\n")
        attempt = subprocess.run([binary, "script", script, tmp], capture_output=True,
                                 timeout=180)
        assert attempt.returncode != 0, "accepted edit of tombstone"
    print("pass", binary, "seeded queries, snapshots and corrupt indexes")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py BINARY ...")
    for exe in sys.argv[1:]:
        suite(exe)
