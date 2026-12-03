import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("agent-eval.py")
SPEC = importlib.util.spec_from_file_location("agent_eval", SCRIPT)
eval_suite = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = eval_suite
SPEC.loader.exec_module(eval_suite)


class AgentEvalTests(unittest.TestCase):
    def test_verifier_schemas_and_unknown_status(self):
        for version in (1, 2):
            report = {
                "schema_version": version,
                "obligations": [{"status": "proved"}, {"status": "new-status"}],
                "extra": {},
            }
            self.assertEqual(eval_suite.proved_share(json.dumps(report)), 0.5)
        with self.assertRaises(ValueError):
            eval_suite.proved_share('{"schema_version": 9, "obligations": []}')

    def test_aura_literals(self):
        self.assertEqual(
            eval_suite.aura_literal([["a\u0001\n"], []], "list[list[str]]"),
            '[["a\\u{1}\\n"], []]',
        )
        self.assertEqual(eval_suite.aura_literal([1], "tuple[int64]"), "(1,)")

    def test_vectors_distinguish_errors_and_strict_value_types(self):
        vectors = [
            {"input": [0], "expected": 1},
            {"input": [1], "expected": 1},
            {"input": [2], "error": True},
            {"input": [3], "expected": 4},
        ]
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            attempt = tmp / "attempt"
            attempt.mkdir()
            (attempt / "solution.py").write_text(
                "def solve(n):\n"
                "    if n == 2:\n"
                "        raise ValueError()\n"
                "    return {0: True, 1: 1, 3: (4,)}[n]\n",
                encoding="utf-8",
            )
            passed, completed = eval_suite.score_python(attempt, tmp, "solve", vectors, 5)
            self.assertEqual(passed, {1, 2})
            self.assertTrue(completed)

    def test_reference_and_seeded_attempt_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            task = Path(tmp) / "double"
            (task / "bugs").mkdir(parents=True)
            files = {
                "task.md": "Implement double(n: int) -> int.",
                "task.json": '{"function":"double","parameters":["int64"],"result":"int64"}',
                "vectors.json": '[{"input":[2],"expected":4}]',
                "signature.py": "def double(n):\n    ...\n",
                "reference.py": "def double(n):\n    return n * 2\n",
                "bugs/01.py": "def double(n):\n    return n\n",
            }
            for name, content in files.items():
                (task / name).write_text(content, encoding="utf-8")
            with patch.object(eval_suite, "CORPUS", SCRIPT.parents[1] / "benchmarks" / "agent_eval"):
                reference = eval_suite.attempt(task, "python", "reference", None, 0, 5, None)
                seeded = eval_suite.attempt(task, "python", "seeded-bug", task / "bugs/01.py", 0, 5, None)
            self.assertEqual(reference["passed"], 1)
            self.assertEqual(seeded["bugs_reaching_tests"], 1)
            self.assertFalse(seeded["error"])

    def test_confidence_interval(self):
        self.assertEqual(eval_suite.mean_interval([]), None)
        self.assertEqual(eval_suite.mean_interval([2]), (2, None, None))
        self.assertEqual(eval_suite.mean_interval([2, 2]), (2, 2, 2))
        mean, low, high = eval_suite.mean_interval([1, 3])
        self.assertEqual(mean, 2)
        self.assertAlmostEqual(low, -10.706, places=3)
        self.assertAlmostEqual(high, 14.706, places=3)

    def test_process_reports_timeout(self):
        result = eval_suite.run_process(
            [sys.executable, "-c", "import time; time.sleep(10)"],
            cwd=SCRIPT.parent,
            timeout=0.1,
        )
        self.assertTrue(result.timed_out)


if __name__ == "__main__":
    unittest.main()
