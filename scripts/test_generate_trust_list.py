#!/usr/bin/env python3
"""Tests for the generated list of trusted standard library functions."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate_trust_list as trust

MODULE = '''import tensor


@trusted("the host reads the file")
@allow("missing-contract")
public def load(path: str) -> str:
    return path


public class Box[T]:
    value: T

    # @trusted("a comment is not a marker")
    def plain(self) -> T:
        return self.value

    @property
    @trusted("a `|` and <angle> \\"quote\\"")
    public def size(self) -> int64:
        return 1


impl Add[Box, Box] for Box:
    @trusted("small values")
    def add(self, rhs: Box) -> Box:
        return rhs


@trusted("runs after the class")
def last() -> int64:
    return 1
'''


class GenerateTrustListTests(unittest.TestCase):
    def test_names_each_trusted_function_with_its_owner_and_reason(self) -> None:
        self.assertEqual(
            trust.trusted_functions(MODULE),
            [
                ("load", "the host reads the file"),
                ("Box.size", 'a `|` and <angle> "quote"'),
                ("Box.add", "small values"),
                ("last", "runs after the class"),
            ],
        )

    def test_a_marker_it_cannot_read_is_an_error(self) -> None:
        for text in ('@trusted(\n    "split"\n)\ndef f():\n    pass\n', '@trusted("no function")\n'):
            with self.assertRaises(ValueError):
                trust.trusted_functions(text)

    def test_cells_are_safe_in_a_markdown_table(self) -> None:
        self.assertEqual(trust.cell("a | b <c> {{ d }} `<e> | f`"),
                         r"a \| b &lt;c&gt; &#123;&#123; d &#125;&#125; `<e> \| f`")

    def test_check_detects_a_stale_page(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            std = root / trust.STD
            (std / "contracts").mkdir(parents=True)
            (std / "box.au").write_text(MODULE, encoding="utf-8")
            (std / "contracts/box.au").write_text(
                '@trusted("the runtime counts")\ndef count() -> int64:\n    ensures result >= 0\n',
                encoding="utf-8",
            )
            page = root / trust.PAGE
            page.parent.mkdir(parents=True)
            page.write_text(f"# Trust\n\n{trust.BEGIN}\nold\n{trust.END}\n\nAfter.\n", encoding="utf-8")
            self.assertEqual(trust.main(["--check", "--root", str(root)]), 1)
            self.assertEqual(trust.main(["--root", str(root)]), 0)
            self.assertEqual(trust.main(["--check", "--root", str(root)]), 0)
            text = page.read_text(encoding="utf-8")
            self.assertIn("| `Box.size` |", text)
            self.assertIn("1 host function in 1 module", text)
            self.assertIn("4 library functions in 1 module", text)
            self.assertTrue(text.startswith("# Trust\n") and text.endswith("\nAfter.\n"))

    def test_the_list_covers_every_marker_in_the_library(self) -> None:
        root = Path(__file__).resolve().parent.parent
        markers = sum(
            line.strip().startswith("@trusted(")
            for path in (root / trust.STD).rglob("*.au")
            for line in path.read_text(encoding="utf-8").splitlines()
        )
        listed = sum(len(rows) for group in trust.read_library(root) for _, rows in group)
        self.assertGreater(markers, 0)
        self.assertEqual(listed, markers)


if __name__ == "__main__":
    unittest.main()
