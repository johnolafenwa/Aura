"""Tests for scripts/generated_programs.py, with a stand-in for the compiler."""

import contextlib
import importlib.util
import io
import stat
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("generated_programs.py")
SPEC = importlib.util.spec_from_file_location("generated_programs", SCRIPT)
assert SPEC and SPEC.loader
generated_programs = importlib.util.module_from_spec(SPEC)
sys.modules["generated_programs"] = generated_programs
SPEC.loader.exec_module(generated_programs)

# A compiler that refuses, fails to build, or miscompiles the functions it is
# made for, and otherwise prints the name of each function.
COMPILER = """#!{python}
import pathlib, re, sys
command, path = sys.argv[1], next(a for a in sys.argv if a.endswith(".au"))
text = pathlib.Path(path).read_text()
lines = text.split("\\n")
def has(number):
    return f"def f{{number}}(" in text
printed = "".join(f"f{{n}}\\n1\\n" for n in re.findall(r"^    run(\\d+)\\(\\)$", text, re.M))
if command == "check":
    for number in {refuse}:
        if has(number):
            line = next(i for i, l in enumerate(lines, 1) if l.startswith(f"def f{{number}}("))
            print(f"error[AU3002]: refused\\n --> {{path}}:{{line}}:1", file=sys.stderr)
            raise SystemExit(1)
elif command == "build":
    if any(has(number) for number in {unbuildable}):
        print("error[AU2999]: invalid MIR", file=sys.stderr)
        raise SystemExit(1)
    output = pathlib.Path(sys.argv[sys.argv.index("-o") + 1])
    wrong = printed
    for number in {wrong}:
        wrong = wrong.replace(f"f{{number}}\\n1", f"f{{number}}\\n2")
    output.write_text(f"#!{python}\\nprint({{wrong!r}}, end='')\\nraise SystemExit({code})\\n")
    output.chmod(0o755)
else:
    print(printed, end="")
"""


class GeneratedPrograms(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def run_script(self, refuse=(), unbuildable=(), wrong=(), code=0) -> tuple[int, str, Path]:
        compiler = self.root / "aura"
        compiler.write_text(
            COMPILER.format(
                python=sys.executable,
                refuse=tuple(refuse),
                unbuildable=tuple(unbuildable),
                wrong=tuple(wrong),
                code=code,
            )
        )
        compiler.chmod(compiler.stat().st_mode | stat.S_IXUSR)
        out = self.root / "out"
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            result = generated_programs.main(
                ["7", "--aura", str(compiler), "--functions", "5", "--out", str(out)]
            )
        return result, output.getvalue(), out

    def test_a_seed_names_one_program(self) -> None:
        def text(seed: int) -> str:
            return generated_programs.Program(generated_programs.generate(seed, 6)).text

        self.assertEqual(text(3), text(3))
        self.assertNotEqual(text(3), text(4))

    def test_passes_when_every_accepted_function_builds(self) -> None:
        result, output, _ = self.run_script(refuse=[1, 3])
        self.assertEqual(result, 0, output)
        self.assertIn("3 of 5 functions pass", output)

    def test_names_the_function_a_build_refuses(self) -> None:
        result, output, out = self.run_script(unbuildable=[2])
        self.assertEqual(result, 1)
        self.assertIn("`aura build` refused it: error[AU2999]: invalid MIR", output)
        alone = (out / "seed_7_f2.au").read_text()
        self.assertIn("def f2(", alone)
        self.assertNotIn("def f1(", alone)

    def test_names_the_function_that_prints_other_lines(self) -> None:
        result, output, out = self.run_script(wrong=[4])
        self.assertEqual(result, 1)
        self.assertIn("print different lines", output)
        self.assertTrue((out / "seed_7_f4.au").exists())

    def test_a_binary_that_ends_with_an_error_fails(self) -> None:
        result, output, _ = self.run_script(code=3)
        self.assertEqual(result, 1)
        self.assertIn("the binary ended with code 3", output)


if __name__ == "__main__":
    unittest.main()
