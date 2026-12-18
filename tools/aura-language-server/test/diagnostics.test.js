"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { pathToFileURL } = require("node:url");

const {
  compilerDependencyUris,
  compilerDiagnosticsByUri,
  compilerDiagnosticsToLsp,
  hasCompilerErrors
} = require("../src/compiler_bridge");
const { createDiagnosticPublisher, createDocumentStateCache } = require("../src/document_state");
const { codeActions } = require("../src/editor_features");

const file = (name) => pathToFileURL(path.join(os.tmpdir(), name)).toString();
const main = file("main.au");
const other = file("other.au");
const error = {
  code: "AU2001", severity: 1, message: "unknown name",
  line: 0, start_character: 4, end_character: 7
};
const warning = {
  code: "AU5001", severity: 2, message: "unused binding",
  line: 1, start_character: 0, end_character: 6,
  edits: [{
    line: 1, start_character: 0, end_character: 6,
    replacement: "_", applicability: "machine-applicable"
  }]
};

test("each diagnostic has one quick fix using the compiler's byte ranges", () => {
  const text = "😀bad\r\nunused = 2\r\n";
  const diagnostics = compilerDiagnosticsToLsp({
    diagnostics: [
      { ...error, edits: [{
        line: 0, start_character: 4, end_line: 1, end_character: 0,
        replacement: "good\r\n", applicability: "machine-applicable"
      }] },
      warning
    ]
  }, main, text);
  assert.deepEqual(diagnostics.map((item) => item.severity), [1, 2]);
  const actions = codeActions(main, text, diagnostics);
  assert.equal(actions.length, 2);
  for (const [index, action] of actions.entries()) {
    assert.equal(action.kind, "quickfix");
    assert.equal(action.isPreferred, true);
    assert.deepEqual(action.diagnostics, [diagnostics[index]]);
  }
  assert.deepEqual(actions.map((action) => action.edit.changes[main][0]), [{
    range: { start: { line: 0, character: 2 }, end: { line: 1, character: 0 } },
    newText: "good\r\n"
  }, {
    range: { start: { line: 1, character: 0 }, end: { line: 1, character: 6 } },
    newText: "_"
  }]);
});

test("an imported error uses the imported source, URI and related locations", (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "aura-lsp-import-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const imported = path.join(root, "with space.au");
  fs.writeFileSync(imported, "😀bad\r\n");
  const uri = pathToFileURL(imported).toString();
  const groups = compilerDiagnosticsByUri({
    diagnostics: [
      { ...error, file_path: imported, secondary_spans: [{ ...error, label: "here" }] },
      warning, { ...error, file_path: imported, code: "AU2002" },
      { ...error, file_path: path.join(os.tmpdir(), "main.au") }
    ]
  }, main, "1234bad\nunused = 2\n");
  assert.deepEqual(groups.get(main).map((item) => item.code), ["AU5001", "AU2001"]);
  assert.deepEqual(groups.get(uri).map((item) => item.code), ["AU2001", "AU2002"]);
  const range = { start: { line: 0, character: 2 }, end: { line: 0, character: 5 } };
  assert.deepEqual(groups.get(uri)[0].range, range);
  assert.deepEqual(groups.get(uri)[0].relatedInformation[0].location, { uri, range });
  assert.deepEqual(compilerDiagnosticsByUri({}, main, "").get(main), []);
});

test("publication clears stale files, keeps shared imports and respects open buffers", () => {
  const latest = new Map();
  const publish = createDiagnosticPublisher(({ uri, diagnostics }) => latest.set(uri, diagnostics));
  const dep = file("dep.au");
  publish(main, new Map([[main, [error]], [dep, [warning]]]));
  assert.deepEqual(latest.get(main), [error]);
  assert.deepEqual(latest.get(dep), [warning]);
  publish(other, new Map([[other, []], [dep, [warning]]]));
  assert.deepEqual(latest.get(dep), [warning]);
  publish(main, new Map([[main, []]]));
  assert.deepEqual(latest.get(main), []);
  assert.deepEqual(latest.get(dep), [warning]);
  publish(dep, new Map([[dep, []]]));
  assert.deepEqual(latest.get(dep), []);
  publish(other, new Map([[other, []], [dep, [error]]]));
  assert.deepEqual(latest.get(dep), []);
  publish(dep, null);
  assert.deepEqual(latest.get(dep), []);
  publish(other, new Map([[other, []], [dep, [warning]]]));
  assert.deepEqual(latest.get(dep), [warning]);
  publish(other, null);
  assert.deepEqual(latest.get(dep), []);
  assert.deepEqual(latest.get(other), []);
});

test("warnings alone do not retain dependencies from an earlier analysis", () => {
  const analysis = { diagnostics: [warning], dependencies: [] };
  assert.deepEqual([...compilerDependencyUris(analysis, new Set([other]))], []);
  assert.equal(hasCompilerErrors(analysis), false);
  assert.equal(hasCompilerErrors({ diagnostics: [warning, error] }), true);
  assert.equal(hasCompilerErrors(null), true);
});

test("a dependency change can invalidate a report without changing the root version", async () => {
  const cache = createDocumentStateCache(async () => ({ diagnostics: [error] }));
  const document = { uri: main, version: 1 };
  const old = cache.get(document);
  cache.invalidate(main);
  const fresh = await cache.get(document);
  assert.equal(cache.isCurrent(main, await old), false);
  assert.equal(cache.isCurrent(main, fresh), true);
  cache.deleteDocument(main);
  assert.equal(cache.isCurrent(main, fresh), false);
});
