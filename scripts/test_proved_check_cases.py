"""Coverage and reproducibility of generated differential programs."""

import re
import unittest

from scripts.proved_check_cases import cases


class GeneratedPrograms(unittest.TestCase):
    def test_unique_stable_files(self):
        corpus = list(cases())
        self.assertEqual(corpus, list(cases()))
        self.assertEqual(len(corpus), len(dict(corpus)))
        for name, source in corpus:
            self.assertRegex(name, r"^[a-z][a-z0-9_]+$")
            self.assertIn("def main():", source)
            self.assertNotIn("@trusted", source)

    def test_boundary_values(self):
        programs = dict(cases())
        for width in [8, 16, 32, 64, 128, "size"]:
            bits = 64 if width == "size" else width
            for prefix, low, high in [
                ("int", -(2 ** (bits - 1)), 2 ** (bits - 1) - 1),
                ("uint", 0, 2**bits - 1),
            ]:
                name = f"{prefix}{width}"
                program = programs[f"edge_{name}"]
                self.assertIn(f"list[{name}]", program)
                for value in (low, low + 1, 0, 1, high - 1, high):
                    self.assertIn(str(value), re.findall(r"-?\d+", program))

    def test_contract_and_trap_shapes(self):
        corpus = "\n".join(source for _, source in cases())
        for construct in ("requires ", "ensures ", " where ", "invariant ", "[:", "//", "%"):
            self.assertIn(construct, corpus)
        self.assertIn("trap_overflow", dict(cases()))
        self.assertIn("trap_zero", dict(cases()))
