"use strict";

function registerProofStatus(vscode, context) {
  const summaries = new Map();
  const bar = vscode.window.createStatusBarItem();
  bar.tooltip = "Share of Aura functions proved in this file";
  function refresh() {
    const doc = vscode.window.activeTextEditor?.document;
    const summary = doc && summaries.get(doc.uri.toString());
    if (!summary?.share || summary.version !== doc.version) {
      bar.hide();
      return;
    }
    bar.text = "Aura " + summary.share;
    bar.show();
  }
  context.subscriptions.push(
    bar,
    vscode.window.onDidChangeActiveTextEditor(refresh),
    vscode.workspace.onDidChangeTextDocument(refresh),
    vscode.workspace.onDidCloseTextDocument(doc => {
      summaries.delete(doc.uri.toString());
      refresh();
    }),
    vscode.commands.registerCommand("aura.selectProofText", (uri, line, start, text) => {
      const editor = vscode.window.activeTextEditor;
      if (editor?.document.uri.toString() !== uri || line >= editor.document.lineCount) return;
      if (editor.document.lineAt(line).text.slice(start, start + text.length) !== text) return;
      editor.selection = new vscode.Selection(line, start, line, start + text.length);
      editor.revealRange(editor.selection);
    }),
    vscode.commands.registerCommand("aura.explainCheck", async content => {
      const doc = await vscode.workspace.openTextDocument({ content, language: "plaintext" });
      await vscode.window.showTextDocument(doc);
    })
  );
  return client => {
    summaries.clear();
    refresh();
    client.onNotification("aura/proofStatus", summary => {
      summaries.set(summary.uri, summary);
      refresh();
    });
  };
}

module.exports = { registerProofStatus };
