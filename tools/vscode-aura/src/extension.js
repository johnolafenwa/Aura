"use strict";

const vscode = require("vscode");
const path = require("node:path");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");
const { computeAuraNewlineIndent } = require("./indentation");
const { registerRunCommands } = require("./commands");
const { registerDebugger } = require("./debug");

const { registerProofStatus } = require("./proof_status");

let client;
let subscribeProofStatus;

// `aura.compilerPath` reaches the server as `AURA_LSP_AURA_PATH`, which wins
// over `aura` on PATH, and `aura.verifyOnSave` as `AURA_LSP_VERIFY`.
function serverEnvironment(configuredPath, verifyOnSave = true, freestandingTarget = "", freestanding = false) {
  const env = { ...process.env };
  if (configuredPath) {
    env.AURA_LSP_AURA_PATH = configuredPath;
  }
  env.AURA_LSP_FREESTANDING_TARGET = freestandingTarget;
  env.AURA_LSP_VERIFY = verifyOnSave ? "1" : "0";
  env.AURA_LSP_FREESTANDING = freestanding || freestandingTarget ? "1" : "0";
  return env;
}

function createClient(context) {
  const serverModule = context.asAbsolutePath(path.join("dist", "server.js"));
  const configuredPath = vscode.workspace.getConfiguration("aura").get("compilerPath", "").trim();
  const verifyOnSave = vscode.workspace.getConfiguration("aura").get("verifyOnSave", true);
  const freestandingTarget = vscode.workspace.getConfiguration("aura").get("freestandingTarget", "");
  const freestanding = vscode.workspace.getConfiguration("aura").get("freestanding", false);
  const env = serverEnvironment(configuredPath, verifyOnSave, freestandingTarget, freestanding);
  const serverOptions = {
    run: { module: serverModule, transport: TransportKind.ipc, options: { env } },
    debug: {
      module: serverModule,
      transport: TransportKind.ipc,
      options: { env, execArgv: ["--nolazy", "--inspect=6010"] }
    }
  };

  const clientOptions = {
    documentSelector: [
      { language: "aura", scheme: "file" },
      { language: "aura", scheme: "untitled" }
    ],
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher("**/{*.au,Aura.toml}")
    }
  };

  return new LanguageClient("auraLanguageServer", "Aura Language Server", serverOptions, clientOptions);
}

async function restartClient(context) {
  if (client) {
    const previous = client;
    client = null;
    await previous.stop().catch(() => {});
  }
  client = createClient(context);
  subscribeProofStatus(client);
  await client.start();
}

async function activate(context) {
  subscribeProofStatus = registerProofStatus(vscode, context);
  client = createClient(context);
  subscribeProofStatus(client);
  registerRunCommands(vscode, context);
  registerDebugger(vscode, context);

  context.subscriptions.push(
    vscode.commands.registerCommand("aura.restartLanguageServer", () => restartClient(context)),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (
        event.affectsConfiguration("aura.compilerPath") ||
        event.affectsConfiguration("aura.freestandingTarget") ||
        event.affectsConfiguration("aura.verifyOnSave") ||
        event.affectsConfiguration("aura.freestanding")
      ) {
        void restartClient(context);
      }
    }),
    { dispose: () => client && client.stop() }
  );

  context.subscriptions.push(
    vscode.commands.registerCommand("type", async (args) => {
      const activeEditor = vscode.window.activeTextEditor;
      if (!activeEditor || activeEditor.document.languageId !== "aura") {
        await vscode.commands.executeCommand("default:type", args);
        return;
      }

      if (args.text !== "\n" && args.text !== "\r\n") {
        await vscode.commands.executeCommand("default:type", args);
        return;
      }

      if (activeEditor.selections.some((selection) => !selection.isEmpty)) {
        await vscode.commands.executeCommand("default:type", args);
        return;
      }

      const document = activeEditor.document;
      const eol = document.eol === vscode.EndOfLine.CRLF ? "\r\n" : "\n";
      const indentUnit = getIndentUnit(activeEditor);
      const newSelections = activeEditor.selections.map((selection) => {
        const lineText = document.lineAt(selection.active.line).text;
        const precedingLines = [];
        for (let line = 0; line < selection.active.line; line += 1) {
          precedingLines.push(document.lineAt(line).text);
        }
        const indent = computeAuraNewlineIndent(
          lineText,
          selection.active.character,
          indentUnit,
          precedingLines
        );
        return {
          selection,
          indent,
          text: `${eol}${indent}`
        };
      });

      // Every inserted line break moves each later cursor down one more line.
      const documentOrder = [...newSelections].sort(
        (left, right) =>
          left.selection.active.line - right.selection.active.line ||
          left.selection.active.character - right.selection.active.character
      );
      documentOrder.forEach((entry, earlierBreaks) => {
        const newPosition = new vscode.Position(
          entry.selection.active.line + 1 + earlierBreaks,
          entry.indent.length
        );
        entry.cursor = new vscode.Selection(newPosition, newPosition);
      });

      await activeEditor.edit(
        (editBuilder) => {
          for (const entry of newSelections) {
            editBuilder.replace(entry.selection, entry.text);
          }
        },
        { undoStopBefore: true, undoStopAfter: true }
      );

      activeEditor.selections = newSelections.map((entry) => entry.cursor);
    })
  );

  await client.start();
}

function getIndentUnit(editor) {
  const tabSize = Number(editor.options.tabSize) || 4;
  if (editor.options.insertSpaces === false) {
    return "\t";
  }
  return " ".repeat(tabSize);
}

async function deactivate() {
  if (client) {
    const currentClient = client;
    client = null;
    await currentClient.stop();
  }
}

module.exports = {
  activate,
  deactivate,
  serverEnvironment
};
