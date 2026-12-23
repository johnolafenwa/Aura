import importlib.util
import json
from io import StringIO
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "diff", Path(__file__).with_name("proved-check-diff.py"))
diff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(diff)


def result(out=b"ok\n", status=0, err=b""):
    return subprocess.CompletedProcess([], status, out, err)


def verified(proved=2, status="runtime-checked"):
    return result(json.dumps({"schema_version": 2, "proved": proved,
                              "function_statuses": [{"status": status}],
                              "extra": 42}).encode(), 1)


class DifferentialTests(unittest.TestCase):
    def test_compare_every_observable(self):
        sample = diff.observe(result(b"hi\r\n", 1, b"error[AU4004]: zero divisor"))
        self.assertEqual(sample, {"stdout": b"hi\r\n", "exit": 1, "trap": "AU4004"})
        for field, change in [("stdout", b"bye"), ("exit", 0), ("trap", "AU4009")]:
            with self.subTest(field=field):
                delta = diff.compare(sample, dict(sample, **{field: change}))
                self.assertEqual(list(delta), [field])
                self.assertIn(str(change), delta[field])

    def test_line_ending_change_fails_comparison(self):
        with patch.object(diff, "run", side_effect=[
                verified(), result(), result(), result(b"ok\r\n"), result(), result(b"ok\r\n")]):
            row = diff.check("aura", "fixture", Path("lines.au"))
        self.assertEqual(row["status"], "failed")
        self.assertEqual(list(row["diff"]), ["removed"])
        self.assertIn("byte 2", row["diff"]["removed"]["stdout"])

    def test_stdout_difference_is_bounded_and_located(self):
        shared = b"x" * 4096
        delta = diff.compare({"stdout": shared + b"a"}, {"stdout": shared + b"b"})
        self.assertIn("4096", delta["stdout"])
        self.assertLess(len(str(delta)), 256)

    def test_verified_fixture_runs_both_builds_and_mir(self):
        with patch.object(diff, "run", side_effect=[
                verified(status="future"), result(), result(err=b"aura: 1 checks proved and removed"),
                result(), result(b"diff"), result()]) as run:
            row = diff.check("aura", "fixture", Path("ok.au"))
        calls = [args.args for args in run.call_args_list]
        self.assertEqual(calls[0][1:4], ("verify", "--format", "json"))
        self.assertIn("--keep-proved-checks", calls[1])
        self.assertNotIn("--remove-proved-checks", calls[1])
        self.assertNotIn("--keep-proved-checks", calls[2])
        self.assertIn("--remove-proved-checks", calls[2])
        self.assertNotEqual(calls[3], calls[4])
        self.assertEqual(calls[5][1:4], ("run", "--backend", "mir"))
        self.assertEqual(row["removed"], 1)
        self.assertEqual(list(row["diff"]), ["removed"])
        self.assertEqual(row["status"], "failed")

    def test_mir_trap_is_compared(self):
        trap = result(b"ok\n", 1, b"error[AU4009]: postcondition")
        with patch.object(diff, "run", side_effect=[
                verified(), result(), result(), result(), result(), trap]):
            row = diff.check("aura", "example", Path("example.au"))
        self.assertEqual(set(row["diff"]["mir"]), {"exit", "trap"})

    def test_report_gaps_are_explicit(self):
        for report in (verified(0), verified(status="failed")):
            with patch.object(diff, "run", return_value=report) as run:
                self.assertEqual(diff.check("aura", "fixture", Path("f.au"))["status"], "skipped")
                run.assert_called_once()
                self.assertEqual(diff.check("aura", "generated", Path("g.au"))["status"], "failed")

    def test_build_and_solver_failures_are_not_skips(self):
        for responses in ([result(b"garbage", 2)], [verified(), result(b"", 1, b"no linker")]):
            with patch.object(diff, "run", side_effect=responses):
                row = diff.check("aura", "fixture", Path("f.au"))
            self.assertEqual(row["status"], "failed")
            self.assertIn("error", row)

    def test_corpus_includes_fixtures_and_examples(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = list(diff.corpus(Path(tmp), False))
            for kind, root, glob in [("fixture", diff.FIXTURES, "*.au"),
                                      ("example", diff.ROOT / "examples", "**/*.au")]:
                base = Path(tmp) / "examples" if kind == "example" else root
                self.assertEqual({p.relative_to(base) for k, p in files if k == kind},
                                 {p.relative_to(root) for p in root.glob(glob)})
            self.assertTrue(any(k == "generated" for k, _ in files))

    def test_non_entry_example_is_reported_as_a_module(self):
        no_entry = result(b"", 1, b"requires a `main` function or top-level script")
        with patch.object(diff, "run", side_effect=[verified(0), no_entry]):
            row = diff.check("aura", "example", Path("math.au"))
        self.assertEqual(row["status"], "skipped")
        self.assertEqual(row["reason"], "support module")

    def test_offline_example_environment(self):
        with patch.dict("os.environ", {"ANTHROPIC_API_KEY": "example",
                                       "RAYLIB_DEMO_SHOT": "screen.png"}), \
                patch.object(subprocess, "run") as command:
            diff.run("aura", "run")
        env = command.call_args.kwargs["env"]
        self.assertNotIn("ANTHROPIC_API_KEY", env)
        self.assertNotIn("RAYLIB_DEMO_SHOT", env)
        self.assertEqual(env["RAYLIB_DEMO_FRAMES"], "2")

    def test_expected_traps_are_observed_even_when_all_agree(self):
        with patch.object(diff, "run", side_effect=[
                verified(), result(), result(), result(), result(), result()]):
            row = diff.check("aura", "generated", Path("trap_zero.au"))
        self.assertEqual(row["status"], "failed")
        self.assertIn("AU4004", row["error"])

    def test_intended_trap_is_valid(self):
        trap = result(b"", 1, b"error[AU4002]: overflow")
        with patch.object(diff, "run", side_effect=[
                verified(), result(), result(), trap, trap, trap]):
            row = diff.check("aura", "generated", Path("trap_overflow.au"))
        self.assertEqual(row["status"], "passed")

    def test_sample_exercises_verifier_boundaries(self):
        with tempfile.TemporaryDirectory() as tmp:
            sample = {path.name for kind, path in diff.corpus(Path(tmp), True)
                      if kind == "fixture"}
        for name in ("verified_shared_state", "verified_float_ranges", "verified_tensor_metadata",
                     "shared_contract_recovery"):
            with self.subTest(name=name):
                self.assertIn(f"{name}.au", sample)

    def test_sample_runs_contract_examples(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "examples"
            examples = {path.relative_to(root).as_posix()
                        for kind, path in diff.corpus(Path(tmp), True) if kind == "example"}
        for name in ("concurrency/shared_contracts.au", "numbers/tensor_metadata.au",
                     "numbers/float_ranges.au"):
            with self.subTest(name=name):
                self.assertIn(name, examples)

    def test_fixed_sample_is_present_and_includes_generated_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = list(diff.corpus(Path(tmp), True))
            self.assertTrue(all(path.is_file() for _, path in files))
            self.assertEqual({kind for kind, _ in files}, {"fixture", "example", "generated"})

    def test_reject_wrong_schema_and_solver_diagnostics(self):
        for payload in (b'{"schema_version": 1}', b'{"schema_version": 2, "error":"solver"}'):
            with patch.object(diff, "run", return_value=result(payload, 1)):
                row = diff.check("aura", "fixture", Path("example.au"))
            self.assertEqual(row["status"], "failed")

    def test_timeout_has_a_stage(self):
        with patch.object(diff, "run", side_effect=[
                verified(), result(), subprocess.TimeoutExpired("build", 10)]):
            row = diff.check("aura", "fixture", Path("example.au"))
        self.assertEqual(row["status"], "failed")
        self.assertIn("build removed", row["error"])

    def test_sample_does_not_silently_shrink(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            binary = directory / "aura"
            binary.touch()
            report = directory / "report.jsonl"
            args = ["driver", "--sample", "--aura", str(binary), "--report", str(report)]
            with patch("sys.argv", args), patch.object(diff, "corpus", return_value=[
                    ("example", Path("a.au")), ("fixture", Path("b.au"))]), \
                    patch.object(diff, "check", side_effect=[
                        {"program": "a", "status": "passed", "removed": 2},
                        {"program": "b", "status": "skipped", "reason": "no proved checks"}]), \
                    patch("sys.stdout", StringIO()), patch("sys.stderr", StringIO()):
                self.assertEqual(diff.main(), 1)
            self.assertEqual(len(report.read_text().splitlines()), 2)

    def test_large_verification_has_more_time_than_program_execution(self):
        with patch.object(subprocess, "run") as command:
            diff.run("aura", "verify", "scene.au")
            verify_timeout = command.call_args.kwargs["timeout"]
            diff.run("aura", "build", "scene.au")
            build_timeout = command.call_args.kwargs["timeout"]
            diff.run("binary")
            execution_timeout = command.call_args.kwargs["timeout"]
        self.assertGreaterEqual(verify_timeout, 1200)
        self.assertGreaterEqual(build_timeout, verify_timeout)
        self.assertLess(execution_timeout, verify_timeout)

    def test_example_verification_cannot_rewrite_repository_locks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths = [path for kind, path in diff.corpus(root, False) if kind == "example"]
            app = root / "examples/packages/workspace/app/src/main.au"
            self.assertIn(app, paths)
            self.assertTrue((root / "examples/packages/workspace/Aura.lock").is_file())
            self.assertTrue((root / "examples/packages/workspace/util/src/math.au").is_file())

    def test_an_expected_build_error_only_matches_its_removed_build(self):
        path = diff.FIXTURES / "class_pattern_generic_union.au"
        detail = (b"error[AU2999]: invalid MIR union payload take from `%t0` in "
                  b"`owned_label` has no active matching tag proof")
        program = "crates/aura-compiler/tests/fixtures/run-pass/class_pattern_generic_union.au"
        known = patch.dict(diff.EXPECTED_REMOVAL_ERRORS,
                           {program: ("missing-union-tag-proof", detail)})
        known.start()
        self.addCleanup(known.stop)
        error = result(b"", 1, detail)
        with patch.object(diff, "run", side_effect=[verified(), result(), error]):
            row = diff.check("aura", "fixture", path)
        self.assertEqual(row["status"], "expected failure")
        self.assertEqual(row["finding"], "missing-union-tag-proof")
        for source, responses in [
                (path, [verified(), error]),
                (path, [verified(0)]),
                (path, [verified(), result(), result(b"", 2, detail)]),
                (path, [verified(), result(), result(b"", 1, detail + b"\nerror[AU2999]: extra")]),
                (path, [verified(), result(), result(b"", 1, b"error[AU2999]: unrelated")]),
                (path, [verified(), result(), result(), result(), result(), result()]),
                (path.with_name("other.au"), [verified(), result(), error])]:
            with patch.object(diff, "run", side_effect=responses):
                self.assertEqual(diff.check("aura", "fixture", source)["status"], "failed")

    def test_an_expected_output_only_matches_one_complete_output(self):
        path = diff.FIXTURES / "dict_remove_keeps_order_with_gaps.au"
        program = "crates/aura-compiler/tests/fixtures/run-pass/dict_remove_keeps_order_with_gaps.au"
        known = patch.dict(diff.EXPECTED_STDOUT, {
            program: ("wrong-key-after-bounds-removal", b"\nk15\n", b"\nk0\n")})
        known.start()
        self.addCleanup(known.stop)
        expected = path.with_suffix(".stdout").read_bytes().replace(b"\r\n", b"\n")
        wrong = expected.replace(b"\nk15\n", b"\nk0\n")
        self.assertNotEqual(expected, wrong)
        for checked, removed, mir, status in [
                (result(expected), result(wrong), result(expected), "expected failure"),
                (result(expected), result(wrong + b"!"), result(expected), "failed"),
                (result(expected), result(wrong, 1), result(expected), "failed"),
                (result(expected), result(wrong), result(wrong), "failed"),
                (result(expected), result(expected), result(expected), "failed")]:
            with patch.object(diff, "run", side_effect=[
                    verified(), result(), result(), checked, removed, mir]):
                row = diff.check("aura", "fixture", path)
            self.assertEqual(row["status"], status)
            if status == "expected failure":
                self.assertEqual(row["finding"], "wrong-key-after-bounds-removal")

    def test_each_expected_build_error_needs_its_own_diagnostic(self):
        path = diff.FIXTURES / "union_match_owned_tuple_type_arms.au"
        detail = (b"error[AU2999]: invalid MIR union payload take from `%t51` in "
                  b"`main` has no active matching tag proof")
        program = "crates/aura-compiler/tests/fixtures/run-pass/union_match_owned_tuple_type_arms.au"
        known = patch.dict(diff.EXPECTED_REMOVAL_ERRORS,
                           {program: ("missing-tuple-union-tag-proof", detail)})
        known.start()
        self.addCleanup(known.stop)
        with patch.object(diff, "run", side_effect=[verified(), result(), result(b"", 1, detail)]):
            row = diff.check("aura", "fixture", path)
        self.assertEqual(row["status"], "expected failure")
        self.assertEqual(row["finding"], "missing-tuple-union-tag-proof")
        other = (b"error[AU2999]: invalid MIR union payload take from `%t0` in "
                 b"`owned_label` has no active matching tag proof")
        with patch.object(diff, "run", side_effect=[verified(), result(), result(b"", 1, other)]):
            self.assertEqual(diff.check("aura", "fixture", path)["status"], "failed")

    def test_yield_example_uses_one_worker_only_for_its_three_executions(self):
        responses = [verified(), result(), result(), result(), result(), result()]
        with patch.dict("os.environ", {"AURA_WORKERS": "4"}), \
                patch.object(subprocess, "run", side_effect=responses) as command:
            path = diff.ROOT / "examples/concurrency/yield_now.au"
            self.assertEqual(diff.check("aura", "example", path)["status"], "passed")
        self.assertEqual([call.kwargs["env"]["AURA_WORKERS"] for call in command.call_args_list],
                         ["4", "4", "4", "1", "1", "1"])
