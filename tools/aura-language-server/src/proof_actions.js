"use strict";

const { uriToPath } = require("./uri");

const statuses = new Set(["proved", "runtime-checked", "trusted", "failed"]);
const checkStatuses = new Set(["proved", "failed", "unsupported", "unknown", "todo", "disputed"]);

function functions(report) {
  if (report?.schema_version !== 2 || !Array.isArray(report.function_statuses)) return [];
  return report.function_statuses.filter(f => statuses.has(f.status) && !f.name.endsWith(" (example)"));
}

function at(line) {
  const start = { line, character: 0 };
  return { start, end: start };
}

function proofLenses(report) {
  return functions(report).map(f => ({
    range: at(f.line - 1),
    command: {
      command: "",
      title: f.status,
      tooltip: f.reason || f.proved + " of " + f.checks + " checks proved"
    }
  }));
}

function provedShare(report) {
  const all = functions(report);
  if (!all.length) return null;
  const proved = all.filter(f => f.status === "proved").length;
  return proved + "/" + all.length + " proved (" + Math.floor(100 * proved / all.length) + "%)";
}

// Reproduce the human --explain view from the same snapshot as the diagnostic.
function explanation(check, lines, uri) {
  const text = n => (lines[n - 1] || "").trim();
  const result = [
    check.id + ": " + check.kind + " in `" + check.function + "` at " +
      uriToPath(uri) + ":" + check.line + ":" + check.column,
    "  " + text(check.line),
    "  " + check.message
  ];
  let status = check.status;
  if (status === "unknown") status = "undecided: the solver gave up within the limit";
  if (["unsupported", "todo", "disputed"].includes(status)) status = "not modeled: " + check.detail;
  result.push("status: " + status);
  if (Array.isArray(check.detail) && check.detail.length) {
    result.push("counterexample:", ...check.detail.map(input => "  " + input.name + " = " + input.text));
  }
  if (check.path?.length) {
    result.push("path to the failure:");
    for (const step of check.path) {
      result.push("  line " + step.line + ": " + (step.taken ? "true " : "false") + "  " + text(step.line));
    }
  }
  if (check.fix) result.push("fix (" + check.fix.category + "): " + check.fix.hint);
  return result.join("\n") + "\n";
}

// Avoid narrowing the contract based on a local, a field, or a rounded
// JavaScript number. Exclude the tuple, not each parameter independently.
function condition(parameters, detail) {
  if (!Array.isArray(detail) || !detail.length) return "condition";
  const names = new Set(Array.from(parameters.matchAll(/(?:^|,)\s*(?:(?:own|mut)\s+)?(\w+)\s*:/g), m => m[1]));
  const parts = [];
  for (const { name, type, text } of detail) {
    if (!names.has(name)) return "condition";
    const literal = (type === "int" && /^-?\d+$/.test(text)) ||
      (type === "bool" && /^(true|false)$/.test(text)) ||
      (type === "float" && /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?$/.test(text));
    if (!literal) return "condition";
    parts.push(name + " != " + text);
  }
  return parts.join(" or ");
}

function insertion(title, uri, line, prefix, value, suffix, select) {
  const edit = { range: at(line), newText: prefix + value + suffix };
  const action = { title, kind: "quickfix", edit: { changes: { [uri]: [edit] } } };
  if (select) {
    action.command = {
      title: "Edit " + value,
      command: "aura.selectProofText",
      arguments: [uri, line, prefix.length, value]
    };
  }
  return action;
}

function precondition(lines, line, check, uri, eol) {
  let header = lines[line];
  while (!/:\s*(?:#.*)?$/.test(header) && line + 1 < lines.length) {
    header += "\n" + lines[++line];
  }
  const params = header.match(/\(([\s\S]*)\)/);
  if (!params) return null;
  let body = line + 1;
  while (/^\s*(?:#|$)/.test(lines[body])) body++;
  if (body >= lines.length) return null;
  const indent = lines[body].match(/^\s*/)[0];
  // A docstring must remain the first statement.
  if (lines[body].trimStart().startsWith('"""')) {
    const start = body;
    while (body < lines.length && !lines[body].slice(body === start ? indent.length + 3 : 0).includes('"""')) body++;
    if (body + 1 >= lines.length) return null;
    body++;
  }
  const value = condition(params[1], check.detail);
  return insertion("Add requires for " + check.id, uri, body, indent + "requires ", value, eol, value === "condition");
}

function proofActions(report, uri, source, range) {
  if (report?.schema_version !== 2) return [];
  const lines = source.split(/\r?\n/);
  const eol = source.includes("\r\n") ? "\r\n" : "\n";
  const byName = new Map(functions(report).map(f => [f.name, f]));
  const actions = [];
  const offered = new Set();
  for (const check of report.obligations) {
    const line = check.line - 1;
    if (line < range.start.line || line > range.end.line || !checkStatuses.has(check.status)) continue;
    const f = byName.get(check.function);
    const header = f && lines[f.line - 1];
    if (header && /\bdef\s/.test(header) && check.status !== "proved") {
      if (check.status === "failed" && check.kind !== "satisfiable contract") {
        const edit = precondition(lines, f.line - 1, check, uri, eol);
        if (edit) actions.push(edit);
      }
      if (!f.marker && !/\b(lemma|spec)\s+def\b/.test(header) && !offered.has(f)) {
        offered.add(f);
        actions.push(insertion("Mark " + f.name + " as trusted", uri, f.line - 1,
          header.match(/^\s*/)[0] + '@trusted("', "reason", '")' + eol, true));
      }
    }
    const title = "Explain " + check.kind + " check " + check.id;
    actions.push({ title, kind: "quickfix", command: {
      title, command: "aura.explainCheck", arguments: [explanation(check, lines, uri)]
    } });
  }
  return actions;
}

module.exports = { proofActions, proofLenses, provedShare };
