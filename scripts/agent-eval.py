#!/usr/bin/env python3
"""Run and report the Aura agent evaluation with the Python standard library."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from fnmatch import fnmatchcase
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time


CORPUS = Path(__file__).resolve().parents[1] / "benchmarks" / "agent_eval"
MODES = ("aura-proof", "aura-plain", "python")
BUILTINS = ("reference", "seeded-bug")


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


@dataclass
class ProcessResult:
    status: int
    stdout: str
    stderr: str
    timed_out: bool = False


def run_process(command, *, cwd, timeout, env=None, stdin=None):
    options = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if os.name == "nt" else {
        "start_new_session": True,
    }
    # Files keep pipe handles in descendants from extending the wall limit.
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        with subprocess.Popen(
            command, cwd=cwd, env=env,
            stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
            stdout=output, stderr=errors, encoding="utf-8", errors="replace", **options,
        ) as child:
            timed_out = False
            try:
                child.communicate(stdin, timeout=timeout)
            except subprocess.TimeoutExpired:
                timed_out = True
                if os.name == "nt":
                    subprocess.run(
                        ["taskkill", "/PID", str(child.pid), "/T", "/F"],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
                    )
                    child.kill()
                else:
                    try:
                        os.killpg(child.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                child.wait()
        output.seek(0)
        errors.seek(0)
        return ProcessResult(
            child.returncode, output.read().decode("utf-8", errors="replace"),
            errors.read().decode("utf-8", errors="replace"), timed_out,
        )


def proved_share(stdout):
    report = json.loads(stdout)
    if report.get("schema_version") not in (1, 2):
        raise ValueError("unsupported verification schema version")
    statuses = [entry["status"] for entry in report["obligations"]]
    return statuses.count("proved") / len(statuses) if statuses else 1.0


def type_parts(type_name):
    """Split a type argument list at its outer commas."""
    arguments = []
    depth, start = 0, 0
    for index, character in enumerate(type_name):
        if character == "[":
            depth += 1
        elif character == "]":
            depth -= 1
        elif character == "," and depth == 0:
            arguments.append(type_name[start:index].strip())
            start = index + 1
    return arguments + [type_name[start:].strip()]


def aura_literal(value, type_name):
    if type_name == "int64" and type(value) is int and -(1 << 63) <= value < 1 << 63:
        return str(value)
    if type_name == "bool" and type(value) is bool:
        return str(value).lower()
    if type_name == "str" and isinstance(value, str):
        escapes = {"\\": "\\\\", '"': '\\"', "\n": "\\n", "\r": "\\r", "\t": "\\t"}
        return '"' + "".join(
            escapes.get(character, f"\\u{{{ord(character):x}}}" if not character.isprintable() else character)
            for character in value
        ) + '"'
    if isinstance(value, list) and type_name.startswith("list[") and type_name.endswith("]"):
        return "[" + ", ".join(aura_literal(item, type_name[5:-1]) for item in value) + "]"
    if isinstance(value, list) and type_name.startswith("tuple[") and type_name.endswith("]"):
        items = [aura_literal(item, part) for item, part in zip(value, type_parts(type_name[6:-1]), strict=True)]
        return "(" + ", ".join(items) + ("," if len(items) == 1 else "") + ")"
    raise ValueError(f"invalid vector value {value!r} for {type_name}")


def aura_program(solution, task, vectors):
    # Recovery keeps a trap in one vector from preventing the other calls.
    lines = ["import control as _agent_eval_control", "", solution, "", "def main():"]
    params, result_type = task["parameters"], task["result"]
    for index, vector in enumerate(vectors):
        names = []
        for position, (arg, type_name) in enumerate(zip(vector["input"], params, strict=True)):
            name = f"_arg_{index}_{position}"
            lines.append(f"    {name}: {type_name} = {aura_literal(arg, type_name)}")
            names.append(name)
        args = "".join(f", {name}" for name in names)
        call = f"_agent_eval_control.recover({task['function']}{args})"
        lines.append(f"    match own {call}:")
        if vector.get("error") is True:
            lines += ["        case Ok(_):", "            pass", "        case Err(_):",
                      f'            print("AURA_AGENT_EVAL_PASS:{index}")']
        else:
            expected = aura_literal(vector["expected"], result_type)
            lines += ["        case Ok(actual):", f"            expected: {result_type} = {expected}",
                      "            if actual == expected:", f'                print("AURA_AGENT_EVAL_PASS:{index}")',
                      "        case Err(_):", "            pass"]
    return "\n".join(lines) + "\n"


def pass_markers(stdout, total):
    indices = {int(value) for value in re.findall(r"^AURA_AGENT_EVAL_PASS:(\d+)$", stdout, re.MULTILINE)}
    return {index for index in indices if 0 <= index < total}


# The Python process keeps agent imports and side effects out of the harness.
PYTHON_DRIVER = """
import importlib.util
import json
from pathlib import Path
import sys

def json_shape(value):
    if isinstance(value, (list, tuple)):
        return [json_shape(item) for item in value]
    return value

def same_value(actual, expected):
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(
            same_value(a, b) for a, b in zip(actual, expected)
        )
    return actual == expected

work_dir, function = sys.argv[1:]
sys.path.insert(0, work_dir)
spec = importlib.util.spec_from_file_location("solution", Path(work_dir) / "solution.py")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)
solve = getattr(module, function)
for i, vector in enumerate(json.load(sys.stdin)):
    expects_error = vector.get("error") is True
    try:
        actual = json_shape(solve(*vector["input"]))
    except Exception:
        matches = expects_error
    else:
        matches = not expects_error and same_value(actual, vector["expected"])
    if matches:
        print(f"AURA_AGENT_EVAL_PASS:{i}", flush=True)
"""


def score_python(work, private, function, vectors, timeout):
    driver = private / "score.py"
    driver.write_text(PYTHON_DRIVER, encoding="utf-8")
    result = run_process(
        [sys.executable, "-B", str(driver), str(work), function],
        cwd=work, stdin=json.dumps(vectors), timeout=timeout,
    )
    return pass_markers(result.stdout, len(vectors)), result.status == 0 and not result.timed_out


def score_aura(work, private, aura, task, vectors, timeout):
    solution = (work / "solution.au").read_text(encoding="utf-8")
    driver = work / "_agent_eval_score.au"
    driver.write_text(aura_program(solution, task, vectors), encoding="utf-8")
    # The vectors include inputs outside the solution's `requires` on
    # purpose, to check that it traps, so the driver skips the build's
    # verify step. `aura verify` scores the solution's proof separately.
    command = [aura, "run", "--no-verify", "--backend", "mir", "--offline", str(driver)]
    result = run_process(command, cwd=work, timeout=timeout)
    if result.status:
        (private / "aura-error.txt").write_text(result.stderr, encoding="utf-8")
    return pass_markers(result.stdout, len(vectors)), result.status == 0 and not result.timed_out


def read_metric(data, path):
    value = data
    for field in path.split("."):
        if not isinstance(value, dict):
            return None
        value = value.get(field)
    return value if type(value) is int and value >= 0 else None


def adapter_metrics(adapter, stdout):
    config = adapter.get("metrics", {})
    try:
        if config.get("format") == "json":
            data = json.loads(stdout)
        elif config.get("format") == "codex-jsonl":
            events = [json.loads(line) for line in stdout.splitlines() if line.strip()]
            turns = [event for event in events if event.get("type") == "turn.completed"]
            usage = [turn.get("usage", {}) for turn in turns]
            return (len(turns) if turns else None,
                    sum(item.get("input_tokens", 0) + item.get("output_tokens", 0) for item in usage) if usage else None)
        else:
            return None, None
        required_tokens = [read_metric(data, path) for path in config.get("tokens", [])]
        tokens = sum(required_tokens) if required_tokens and None not in required_tokens else None
        return read_metric(data, config.get("turns", "")), tokens
    except (ValueError, AttributeError, TypeError):
        return None, None


def wrapper_env(private, aura):
    env = os.environ.copy()
    if aura is None:
        return env
    wrappers = private / "bin"
    wrappers.mkdir()
    wrapper = wrappers / "record-aura.py"
    log = private / "invocations"
    wrapper.write_text(
        "from pathlib import Path\nimport subprocess\nimport sys\n"
        f"log = Path({str(log)!r})\n"
        'if len(sys.argv) > 1 and sys.argv[1] in ("verify", "test"):\n'
        '    with log.open("a", encoding="utf-8") as stream:\n'
        '        stream.write(sys.argv[1] + "\\n")\n'
        f"sys.exit(subprocess.call([{aura!r}, *sys.argv[1:]]))\n",
        encoding="utf-8",
    )
    if os.name == "nt":
        (wrappers / "aura.cmd").write_text(f'@"{sys.executable}" "{wrapper}" %*\n', encoding="utf-8")
    else:
        launcher = wrappers / "aura"
        # env resolves the same interpreter from the existing PATH.
        launcher.write_text("#!/usr/bin/env python3\n" + wrapper.read_text(encoding="utf-8"), encoding="utf-8")
        launcher.chmod(0o755)
    env["PATH"] = str(wrappers) + os.pathsep + env.get("PATH", "")
    return env


def run_adapter(name, mode, task, seed, work, private, solution, timeout, aura):
    if name in BUILTINS:
        filename = {"python": "reference.py", "aura-proof": "reference_proof.au", "aura-plain": "reference_plain.au"}[mode]
        shutil.copyfile(seed if name == "seeded-bug" else task / filename, solution)
        return ProcessResult(0, "", ""), None, None

    path = CORPUS / "adapters" / f"{name}.json"
    adapter = read_json(path)
    if not isinstance(adapter.get("command"), list) or not adapter["command"]:
        raise ValueError(f"{path}: command must be a non-empty array")
    prompt = work / "prompt.md"
    substitutions = {
        "workdir": str(work), "prompt_file": str(prompt), "solution": str(solution),
    }
    command = [arg.format_map(substitutions) for arg in adapter["command"]]
    prompt_stdin = prompt.read_text(encoding="utf-8") if adapter.get("prompt_stdin") else None
    result = run_process(command, cwd=work, timeout=timeout, env=wrapper_env(private, aura), stdin=prompt_stdin)
    turns, tokens = adapter_metrics(adapter, result.stdout)
    if turns is None:
        log = private / "invocations"
        turns = len(log.read_text(encoding="utf-8").splitlines()) if log.exists() else 0
    return result, turns, tokens


def load_vectors(task_path, task):
    vectors = read_json(task_path / "vectors.json")
    if not isinstance(vectors, list) or not vectors:
        raise ValueError(f"{task_path}: vectors must be a non-empty array")
    for vector in vectors:
        for value, label in zip(vector["input"], task["parameters"], strict=True):
            aura_literal(value, label)
        if "expected" in vector and "error" not in vector:
            aura_literal(vector["expected"], task["result"])
        elif vector.get("error") is not True or "expected" in vector:
            raise ValueError(f"{task_path}: each vector needs expected or error=true")
    return vectors


def attempt(task_path, mode, name, seed, repeat, timeout, aura):
    task = read_json(task_path / "task.json")
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", task["function"]):
        raise ValueError(f"{task_path}: invalid function name")
    vectors = load_vectors(task_path, task)
    with tempfile.TemporaryDirectory(prefix="aura-agent-eval-") as directory:
        private = Path(directory)
        work = private / "work"
        work.mkdir()
        extension = "py" if mode == "python" else "au"
        solution = work / f"solution.{extension}"
        signature = f"signature.{extension}"
        shutil.copyfile(task_path / signature, work / signature)
        prompt = (
            (task_path / "task.md").read_text(encoding="utf-8").rstrip()
            + "\n\n"
            + (CORPUS / "modes" / f"{mode}.md").read_text(encoding="utf-8")
        )
        (work / "prompt.md").write_text(prompt, encoding="utf-8")
        started = time.monotonic()
        adapter, turns, tokens = run_adapter(name, mode, task_path, seed, work, private, solution, timeout, aura)
        elapsed = time.monotonic() - started
        passed, share, verifies = set(), None, None
        error = None
        declared_done = adapter.status == 0 and not adapter.timed_out
        if adapter.timed_out:
            error = "adapter timed out"
        elif not declared_done:
            error = f"adapter exited {adapter.status}: {adapter.stderr[-500:]}"
        elif not solution.is_file():
            error = f"adapter did not write {solution.name}"
        else:
            if mode == "python":
                passed, scored = score_python(work, private, task["function"], vectors, timeout)
            else:
                passed, scored = score_aura(work, private, aura, task, vectors, timeout)
            if not scored:
                detail = private / "aura-error.txt"
                excerpt = detail.read_text(encoding="utf-8")[-1000:] if detail.exists() else ""
                error = ("test execution failed " + excerpt).strip()
            if mode == "aura-proof":
                proof = run_process(
                    [aura, "verify", "--offline", "--no-cache", "--format", "json", str(solution)],
                    cwd=work, timeout=timeout,
                )
                verifies = False
                if not proof.timed_out:
                    try:
                        share = proved_share(proof.stdout)
                        verifies = proof.status == 0 and share == 1.0
                    except (ValueError, TypeError, KeyError):
                        error = error or "verification produced no supported report"
        failed = sorted(set(range(len(vectors))) - passed)
        return {
            "task": task_path.name, "mode": mode, "agent": name,
            "seeded_bug": seed.stem if seed else None, "repeat": repeat,
            "passed": len(passed), "vectors": len(vectors), "failed_vectors": failed,
            "bugs_reaching_tests": len(failed) if declared_done else None,
            "proved_share": share, "verifies": verifies, "iterations": turns,
            "wall_seconds": elapsed, "tokens": tokens, "error": error,
        }


def run(args):
    tasks = sorted(path for path in (CORPUS / "tasks").iterdir() if path.is_dir() and fnmatchcase(path.name, args.tasks))
    if not tasks:
        raise ValueError(f"no tasks match {args.tasks!r}")
    if not re.fullmatch(r"[a-zA-Z0-9_-]+", args.agent):
        raise ValueError("agent must name an adapter")
    found = shutil.which(args.aura)
    aura = str(Path(found).resolve()) if found else None
    if args.mode != "python" and aura is None:
        raise ValueError(f"cannot find Aura executable {args.aura!r}")
    if args.agent == "seeded-bug" and args.mode != "python":
        raise ValueError("seeded-bug runs the Python implementations")
    pending = []
    for task in tasks:
        if args.agent == "seeded-bug":
            seeds = sorted((task / "bugs").glob("*.py"))
            if len(seeds) < 3:
                raise ValueError(f"{task}: expected at least three seeded bugs")
        else:
            seeds = [None]
        pending.extend((task, args.mode, args.agent, seed, repeat, args.timeout, aura)
                       for seed in seeds for repeat in range(args.repeats))
    args.out.mkdir(parents=True, exist_ok=True)
    # The output directory may collect several modes. Append only complete rows.
    ok = True
    with ThreadPoolExecutor(max_workers=args.jobs) as pool, (args.out / "results.jsonl").open("a", encoding="utf-8") as stream:
        for result in pool.map(lambda values: attempt(*values), pending):
            stream.write(json.dumps(result, ensure_ascii=False) + "\n")
            stream.flush()
            print(f"{result['mode']} {result['task']} {result['seeded_bug'] or ''} "
                  f"{result['passed']}/{result['vectors']}", flush=True)
            if args.agent == "reference":
                ok &= not result["error"] and result["passed"] == result["vectors"]
                ok &= args.mode != "aura-proof" or result["verifies"] is True
            elif args.agent == "seeded-bug":
                ok &= not result["error"] and result["passed"] < result["vectors"]
            if result["error"]:
                print(f"{result['task']}: {result['error']}", file=sys.stderr)
    return 0 if ok else 1


# Two-sided 95% Student t critical values for 1–30 degrees of freedom.
T_95 = (12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228,
        2.201, 2.179, 2.160, 2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086,
        2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042)


def mean_interval(values):
    if not values:
        return None
    mean = statistics.mean(values)
    count = len(values)
    if count == 1:
        return mean, None, None
    degrees = count - 1
    if degrees <= len(T_95):
        critical = T_95[degrees - 1]
    else:
        z = 1.959963984540054
        critical = z + (z**3 + z) / (4 * degrees) + (5 * z**5 + 16 * z**3 + 3 * z) / (96 * degrees**2)
    margin = critical * statistics.stdev(values) / math.sqrt(count)
    return mean, mean - margin, mean + margin


def interval_cell(values):
    summary = mean_interval([value for value in values if value is not None])
    if summary is None:
        return "—"
    mean, low, high = summary
    if low is None:
        return f"{mean:.3f}"
    return f"{mean:.3f} [{low:.3f}, {high:.3f}]"


def report(args):
    rows = [json.loads(line) for line in (args.out / "results.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    lines = [
        "# Agent Evaluation",
        "",
        "Cells show the mean and a 95% Student t confidence interval when at least two attempts report a value.",
        "",
        "| Agent | Mode | Attempts | Vector pass share | Failing vectors after completion | Proved share | Iterations | Agent seconds | Tokens |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for agent in sorted({row["agent"] for row in rows}):
        for mode in MODES:
            group = [row for row in rows if row["mode"] == mode and row["agent"] == agent]
            if not group:
                continue
            cells = [agent, mode, str(len(group)), interval_cell(row["passed"] / row["vectors"] for row in group)]
            for key in ("bugs_reaching_tests", "proved_share", "iterations", "wall_seconds", "tokens"):
                cells.append(interval_cell(row[key] for row in group))
            lines.append("| " + " | ".join(cells) + " |")
    markdown = "\n".join(lines) + "\n"
    (args.out / "report.md").write_text(markdown, encoding="utf-8")
    print(markdown, end="")
    return 0


def positive_int(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be positive")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    execute = commands.add_parser("run", help="generate and score attempts")
    execute.add_argument("--agent", required=True)
    execute.add_argument("--mode", choices=MODES, required=True)
    execute.add_argument("--tasks", default="*")
    execute.add_argument("--repeats", type=positive_int, default=1)
    execute.add_argument("--jobs", type=positive_int, default=1)
    execute.add_argument("--timeout", type=positive_int, default=120)
    execute.add_argument("--aura", default=os.environ.get("AURA_BIN", "aura"))
    execute.add_argument("--out", type=Path, required=True)
    summary = commands.add_parser("report", help="summarize recorded results")
    summary.add_argument("out", type=Path)
    args = parser.parse_args()
    try:
        return run(args) if args.command == "run" else report(args)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"agent-eval: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
