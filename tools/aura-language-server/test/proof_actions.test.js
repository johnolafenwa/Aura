"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
// Recorded with aura verify --format json. Keep the fields the editor consumes.
const report = require("./proof_report.json");
const { proofLenses, provedShare, proofActions } = require("../src/proof_actions");

const uri = "file:///step.au";
const source = [
  "def step(x: int64) -> int64:", "    ensures result >= 0", "    if x > 10:",
  "        return 10", "    return x", "def add(x: int64) -> int64:", "    return x + 1",
  '@trusted("host clock")', "def now() -> int64:", "    return 0", "", "def main():", "    pass"
].join("\r\n");
function actions(line, data = report, text = source) {
  return proofActions(data, uri, text, { start: { line }, end: { line } });
}

test("lenses use function statuses, not obligation outcomes", () => {
  const lenses = proofLenses(report);
  assert.deepEqual(lenses.map(l => l.command.title), ["failed", "runtime-checked", "trusted", "proved"]);
  assert.equal(lenses[1].range.start.line, 5);
  assert.equal(lenses[2].command.tooltip, "host clock");
  assert.equal(provedShare(report), "1/4 proved (25%)");
  assert.equal(provedShare(null), null);
  assert.deepEqual(proofLenses({ schema_version: 1 }), []);
  assert.deepEqual(proofLenses({ ...report, function_statuses: [
    { status: "future" }, { status: "proved", name: "step (example)" }
  ] }), []);
});

test("a failed check suggests a precondition, trust with reason selected, and CLI explanation", () => {
  const [requirement, trust, explain] = actions(1);
  assert.equal(requirement.edit.changes[uri][0].newText, "    requires x != -1\r\n");
  assert.equal(trust.edit.changes[uri][0].newText, '@trusted("reason")\r\n');
  assert.deepEqual(trust.command.arguments, [uri, 0, 10, "reason"]);
  assert.equal(explain.command.command, "aura.explainCheck");
  assert.match(explain.command.arguments[0], /AV47822d74045b: ensures in `step` at .*step.au:2:13/);
  assert.match(explain.command.arguments[0], /counterexample:\n  x = -1\npath to the failure:\n  line 3: false  if x > 10:\nfix \(strengthen-requires\)/);
  assert.equal(actions(6)[0].edit.changes[uri][0].newText, "    requires x != 9223372036854775807\r\n");
  assert.deepEqual(actions(5, null), []);
});

function sample(check, fn = {}) {
  return {
    ...report,
    function_statuses: [{ ...report.function_statuses[0], ...fn }],
    obligations: [{ ...report.obligations[0], ...check }]
  };
}

test("reject unknown statuses, markers that conflict with trust and unsatisfiable clauses", () => {
  assert.deepEqual(actions(1, sample({ status: "future" })), []);
  assert.deepEqual(proofLenses({ schema_version: 2 }), []);
  assert.equal(actions(1, sample({ kind: "satisfiable contract" }, { marker: "verified" })).length, 1);
  assert.equal(actions(1, sample({ status: "proved", detail: null })).length, 1);
  assert.equal(actions(1, sample({ function: "<module>" })).length, 1);
  assert.equal(actions(1, report, source.replace("def", "lemma def")).length, 2);
  assert.equal(actions(1, report, source.replace("def", "spec def")).length, 2);
  assert.equal(actions(1, report, source.replace("(x: int64)", "")).length, 2);
  assert.equal(actions(1, report, source.replace("def", "class")).length, 1);
  for (const [status, phrase] of [["unsupported", "not modeled"], ["unknown", "undecided"]]) {
    const result = actions(1, sample({ status, detail: "limit", fix: null, path: [{ line: 3, taken: true }] }));
    assert.match(result.at(-1).command.arguments[0], new RegExp(phrase));
  }
  const duplicate = { ...report, obligations: [report.obligations[0], report.obligations[0]] };
  assert.equal(actions(1, duplicate).length, 5);
});

test("suggest a selected placeholder for locals, unsafe literals, missing or unsupported inputs", () => {
  for (const detail of [[], null, [{ name: "total" }], [{ name: "x", type: "other" }],
    [{ name: "x", type: "float", text: "NaN" }]]) {
    const [edit] = actions(1, sample({ detail }));
    assert.equal(edit.edit.changes[uri][0].newText, "    requires condition\r\n");
    assert.deepEqual(edit.command.arguments, [uri, 1, 13, "condition"]);
  }
});

test("preserve indentation and docstrings and exclude only the failing combination", () => {
  const text = [
    "    public def step(self,", "        flag: bool, x: float64):", "        # comment",
    '        """Line one', '        Line two"""', "        assert flag"
  ].join("\n");
  const detail = [{ name: "flag", type: "bool", text: "true" }, { name: "x", type: "float", text: "2.5" }];
  const [edit, trust] = actions(5, sample({ line: 6, detail }), text);
  const change = edit.edit.changes[uri][0];
  assert.equal(change.range.start.line, 5);
  assert.equal(change.newText, "        requires flag != true or x != 2.5\n");
  assert.equal(trust.edit.changes[uri][0].newText, '    @trusted("reason")\n');
});

test("skip edits without a body or after a docstring at EOF", () => {
  for (const text of ["def step(x: int64):", 'def step(x: int64):\n    """Doc"""',
    'def step(x: int64):\n    """Doc']) {
    assert.equal(actions(1, report, text).length, 2);
  }
});
