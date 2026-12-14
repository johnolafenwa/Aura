"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { registerProofStatus } = require("../src/proof_status");

test("the active version owns the status, selection and explanation", async () => {
  const handlers = {};
  const bar = { hide() { this.visible = false; }, show() { this.visible = true; } };
  const document = { uri: "file:///a.au", version: 3, lineAt: () => ({ text: '@trusted("reason")' }) };
  const editor = { document, revealRange() {} };
  const vscode = {
    Selection: class { constructor(...args) { this.args = args; } },
    window: {
      activeTextEditor: editor, createStatusBarItem: () => bar,
      onDidChangeActiveTextEditor(fn) { handlers.active = fn; },
      showTextDocument(doc) { handlers.shown = doc; }
    },
    workspace: {
      onDidChangeTextDocument(fn) { handlers.change = fn; },
      onDidCloseTextDocument(fn) { handlers.close = fn; },
      openTextDocument(options) { return options; }
    },
    commands: { registerCommand(name, fn) { handlers[name] = fn; } }
  };
  const subscribe = registerProofStatus(vscode, { subscriptions: [] });
  subscribe({ onNotification(name, fn) { handlers[name] = fn; } });
  const status = { uri: document.uri, version: 3, share: "1/4 proved (25%)" };
  handlers["aura/proofStatus"](status);
  assert.equal(bar.visible, true);
  assert.match(bar.text, /1\/4 proved/);
  handlers["aura.selectProofText"](document.uri, 0, 10, "reason");
  assert.deepEqual(editor.selection.args, [0, 10, 0, 16]);
  await handlers["aura.explainCheck"]("AV123: overflow");
  assert.equal(handlers.shown.content, "AV123: overflow");
  document.version++;
  handlers.change({ document });
  assert.equal(bar.visible, false);
  handlers["aura/proofStatus"](status);
  assert.equal(bar.visible, false);
  handlers.close(document);
  vscode.window.activeTextEditor = undefined;
  handlers.active();
  assert.equal(bar.visible, false);
});
