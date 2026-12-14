"use strict";

const fs = require("node:fs");
const {
  createConnection,
  DiagnosticSeverity,
  Location,
  MarkupKind,
  ProposedFeatures,
  TextDocuments,
  CompletionItemKind,
  SymbolKind,
  TextDocumentSyncKind
} = require("vscode-languageserver/node");
const { TextDocument } = require("vscode-languageserver-textdocument");
const {
  completionsForDocument,
  definitionForPosition,
  diagnosticsForDocument,
  documentSymbols,
  hoverForPosition
} = require("./recovery");
const {
  analyzeWithCompiler,
  completeWithCompiler,
  editorRequestWithCompiler,
  compilerCompletionToLsp,
  compilerDefinitionAtPosition,
  compilerDependencyUris,
  compilerDiagnosticsToLsp,
  compilerHoverAtPosition,
  compilerSymbolsToLsp,
  isRunnableCompilerCommand,
  openDocumentOverlays,
  resolveCompilerCommand,
  setCompilerSchemaMismatchHandler,
  setCompilerUnavailableHandler,
  expandHome,
  setSourceOverlayProvider,
  setWorkspaceRoots
} = require("./compiler_bridge");
const { createDocumentStateCache } = require("./document_state");
const {
  createVerificationState,
  runVerifier,
  verificationDiagnostics,
  verificationHints,
  verifyOnSave
} = require("./verification");
const { canonicalFileUri, uriToPath } = require("./uri");

const { machineCompletions, machineHover } = require("./machine_syntax");
const { registerEditorHandlers, editorCapabilities } = require("./editor_handlers");
const {
  SEMANTIC_TOKEN_MODIFIERS,
  SEMANTIC_TOKEN_TYPES,
  codeActions,
  documentHighlights,
  implementations,
  inlayHints,
  semanticTokens,
  wordAt,
  workspaceSources,
  workspaceSymbols
} = require("./editor_features");

const connection = createConnection(ProposedFeatures.all);
const documents = new TextDocuments(TextDocument);
const documentStateCache = createDocumentStateCache(
  (document) => analyzeWithCompiler(document.uri, document.getText()),
  compilerDependencyUris
);
const validationTimers = new Map();
// Proof results from `aura verify`, which runs when a document opens or is
// saved and shows only while the text is the text it verified.
const verificationState = createVerificationState();
const { proofLenses, proofActions, provedShare } = require("./proof_actions");
let refreshLenses = false;

// The compiler checks each document against the unsaved text of the others.
setSourceOverlayProvider((uri) => openDocumentOverlays(uri, documents.all()));

// Without the compiler the server can only offer keywords and an outline, so
// say why once instead of leaving completion and hover quietly empty.
const shownNotices = new Set();
function showNoticeOnce(key, message) {
  if (shownNotices.has(key)) {
    return;
  }
  shownNotices.add(key);
  void connection.window.showWarningMessage(message);
}

setCompilerSchemaMismatchHandler(({ actual, expected }) => {
  documentStateCache.invalidateAll();
  showNoticeOnce(
    "schema",
    `Aura: the installed compiler speaks editor interface ${actual}, but this extension needs ${expected}. ` +
      "Update both to the same release (rerun the Aura installer and update the extension); until then completion and hover are limited."
  );
});

setCompilerUnavailableHandler(({ command }) => {
  showNoticeOnce(
    "unavailable",
    `Aura: could not start the compiler (\`${command.cmd}\`), so completion, hover, and diagnostics are limited. ` +
      "Install Aura, or set \"aura.compilerPath\" to the full path of the aura executable, then run \"Aura: Restart Language Server\"."
  );
});

let workspaceRoots = [];

connection.onInitialize((params) => {
  refreshLenses = params.capabilities.workspace?.codeLens?.refreshSupport;
  workspaceRoots = extractWorkspaceRoots(params);
  setWorkspaceRoots(workspaceRoots);
  return {
    serverInfo: {
      name: "aura-language-server",
      version: "0.18.0"
    },
    capabilities: {
      textDocumentSync: {
        openClose: true,
        change: TextDocumentSyncKind.Incremental,
        save: { includeText: false }
      },
      completionProvider: {
        triggerCharacters: ["."]
      },
      documentSymbolProvider: true,
      documentHighlightProvider: true,
      semanticTokensProvider: {
        legend: { tokenTypes: SEMANTIC_TOKEN_TYPES, tokenModifiers: SEMANTIC_TOKEN_MODIFIERS },
        full: true
      },
      inlayHintProvider: true,
      codeLensProvider: {},
      codeActionProvider: { codeActionKinds: ["quickfix"] },
      workspaceSymbolProvider: true,
      implementationProvider: true,
      hoverProvider: true,
      definitionProvider: true,
      ...editorCapabilities
    }
  };
});

connection.onInitialized(() => {
  const configuredPath = process.env.AURA_LSP_AURA_PATH;
  if (configuredPath && !fs.existsSync(expandHome(configuredPath))) {
    showNoticeOnce(
      "configured-path",
      `Aura: the configured compiler path \`${configuredPath}\` does not exist; looking for \`aura\` on PATH instead.`
    );
  }
});

registerEditorHandlers(connection, documents, editorRequestWithCompiler);

connection.onCompletion(async (params, cancellationToken) => {
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return [];
  }

  const syntax = machineCompletions(document.getText(), params.position.line, params.position.character);
  if (syntax) return syntax.map(item => compilerCompletionToLsp(item, completionKind(item.kind)));
  const compilerItems = await completeWithCompiler(
    params.textDocument.uri,
    document.getText(),
    params.position.line,
    params.position.character,
    params.context ? params.context.triggerCharacter || null : null,
    cancellationToken
  );
  if (compilerItems) {
    return compilerItems.map((item) => compilerCompletionToLsp(item, completionKind(item.kind)));
  }

  const items = completionsForDocument(
    document.getText(),
    params.position.line,
    params.position.character,
    params.context ? params.context.triggerCharacter || null : null
  );

  return items.map((item) => ({
    label: item.name,
    kind: completionKind(item.kind),
    detail: item.detail || ""
  }));
});

async function analysisFor(uri) {
  const document = documents.get(uri);
  if (!document) {
    return null;
  }
  const state = await getDocumentState(document);
  return { document, analysis: state.compilerAnalysis };
}

function openSources() {
  return documents.all().map((document) => ({ uri: document.uri, text: document.getText() }));
}

connection.onDocumentHighlight(async (params) => {
  const found = await analysisFor(params.textDocument.uri);
  return found && found.analysis
    ? documentHighlights(
        found.analysis,
        found.document.getText(),
        params.position.line,
        params.position.character
      )
    : [];
});

connection.languages.semanticTokens.on(async (params) => {
  const found = await analysisFor(params.textDocument.uri);
  return found && found.analysis
    ? semanticTokens(found.analysis, found.document.getText())
    : { data: [] };
});

connection.languages.inlayHint.on(async (params) => {
  const found = await analysisFor(params.textDocument.uri);
  const hints =
    found && found.analysis
      ? inlayHints(found.analysis, found.document.getText(), params.range)
      : [];
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return hints;
  }
  const report = verificationState.report(document.uri, document.version);
  return hints.concat(verificationHints(report, document.getText(), params.range));
});

connection.onCodeLens(({ textDocument }) => {
  const document = documents.get(textDocument.uri);
  return document ? proofLenses(verificationState.report(document.uri, document.version)) : [];
});

connection.onCodeAction((params) => {
  const document = documents.get(params.textDocument.uri);
  return document
    ? codeActions(params.textDocument.uri, document.getText(), params.context.diagnostics).concat(
        proofActions(verificationState.report(document.uri, document.version),
          document.uri, document.getText(), params.range)
      )
    : [];
});

connection.onWorkspaceSymbol((params) =>
  workspaceSymbols(params.query, workspaceSources(workspaceRoots, openSources()))
);

connection.onImplementation((params) => {
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return [];
  }
  const name = wordAt(document.getText(), params.position.line, params.position.character);
  return implementations(name, workspaceSources(workspaceRoots, openSources()));
});

connection.onDocumentSymbol(async (params) => {
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return [];
  }

  const state = await getDocumentState(document);
  if (state.compilerAnalysis) {
    return compilerSymbolsToLsp(state.compilerAnalysis);
  }

  return documentSymbols(document.getText()).map((symbol) =>
    toDocumentSymbol(document, symbol)
  );
});

function inactiveSuiteAtLine(analysis, line) {
  return analysis?.inactive_lines?.find(({ start, end }) => start <= line && line < end);
}

connection.onHover(async (params) => {
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return null;
  }

  const syntax = machineHover(document.getText(), params.position.line, params.position.character);
  if (syntax) return { contents: { kind: MarkupKind.Markdown, value: syntax.value }, range: syntax.range };
  const state = await getDocumentState(document);
  const inactiveSuite = inactiveSuiteAtLine(state.compilerAnalysis, params.position.line);
  if (state.compilerAnalysis && !inactiveSuite) {
    const compilerHover = compilerHoverAtPosition(
      state.compilerAnalysis,
      params.position.line,
      params.position.character
    );
    if (!compilerHover) {
      return null;
    }
    return {
      contents: {
        kind: MarkupKind.Markdown,
        value: compilerHover.value
      },
      range: compilerHover.range
    };
  }

  const hover = hoverForPosition(
    document.getText(),
    params.position.line,
    params.position.character,
    inactiveSuite
  );
  if (!hover) {
    return null;
  }

  return {
    contents: {
      kind: MarkupKind.Markdown,
      value: hover.value
    },
    range: hover.range
  };
});

connection.onDefinition(async (params) => {
  const document = documents.get(params.textDocument.uri);
  if (!document) {
    return null;
  }

  const state = await getDocumentState(document);
  const inactiveSuite = inactiveSuiteAtLine(state.compilerAnalysis, params.position.line);
  if (state.compilerAnalysis && !inactiveSuite) {
    const location = compilerDefinitionAtPosition(
      params.textDocument.uri,
      state.compilerAnalysis,
      params.position.line,
      params.position.character
    );
    if (!location) {
      return null;
    }
    return Location.create(location.uri, location.range);
  }

  const definition = definitionForPosition(
    document.getText(),
    params.position.line,
    params.position.character,
    inactiveSuite
  );
  if (!definition) {
    return null;
  }

  return Location.create(params.textDocument.uri, {
    start: {
      line: definition.line,
      character: definition.startCharacter
    },
    end: {
      line: definition.line,
      character: definition.endCharacter
    }
  });
});

documents.onDidOpen((event) => {
  scheduleValidation(invalidateDocument(event.document.uri));
  verifyDocument(event.document);
});

documents.onDidSave((event) => {
  verifyDocument(event.document);
});

documents.onDidChangeContent((event) => {
  scheduleValidation(invalidateDocument(event.document.uri));
});

documents.onDidClose((event) => {
  const affected = invalidateDocument(event.document.uri);
  affected.delete(event.document.uri);
  documentStateCache.deleteDocument(event.document.uri);
  verificationState.delete(event.document.uri);
  clearValidationTimer(event.document.uri);
  connection.sendDiagnostics({ uri: event.document.uri, diagnostics: [] });
  scheduleValidation(affected);
});

// Saved, created, and deleted files reach the server as watched-file events.
// A document whose analysis failed or is in flight may not know every file it
// imports yet, so it is checked again too.
connection.onDidChangeWatchedFiles((params) => {
  const changes = params.changes || [];
  // A new or removed manifest can change which package owns an open file.
  const manifestChanged = changes.some(({ uri }) => uri.endsWith("/Aura.toml"));
  const affected = manifestChanged
    ? documentStateCache.invalidateAll()
    : documentStateCache.invalidateWhere(
        (state) =>
          !state || !state.compilerAnalysis || (state.compilerAnalysis.diagnostics || []).length > 0
      );
  for (const change of changes) {
    for (const uri of invalidateDocument(change.uri)) {
      affected.add(uri);
    }
  }
  scheduleValidation(affected);
});

documents.listen(connection);
connection.listen();

// Dependencies are recorded by canonical file URI, which can differ from the
// editor's URI for the same file.
function invalidateDocument(uri) {
  const affected = documentStateCache.invalidate(uri);
  const canonical = canonicalFileUri(uri);
  if (canonical !== uri) {
    for (const affectedUri of documentStateCache.invalidate(canonical)) {
      affected.add(affectedUri);
    }
  }
  return affected;
}

function completionKind(kind) {
  switch (kind) {
    case "class":
      return CompletionItemKind.Class;
    case "module":
      return CompletionItemKind.Module;
    case "function":
      return CompletionItemKind.Function;
    case "method":
      return CompletionItemKind.Method;
    case "property":
      return CompletionItemKind.Property;
    case "field":
      return CompletionItemKind.Field;
    case "enum":
      return CompletionItemKind.Enum;
    case "variant":
      return CompletionItemKind.EnumMember;
    case "constant":
      return CompletionItemKind.Constant;
    case "keyword":
      return CompletionItemKind.Keyword;
    case "variable":
    case "parameter":
      return CompletionItemKind.Variable;
    default:
      return CompletionItemKind.Text;
  }
}

function toDocumentSymbol(document, rootSymbol) {
  const makeNode = (symbol) => {
    const line = Math.max(0, Math.min(symbol.line, document.lineCount - 1));
    const range = {
      start: { line, character: symbol.startCharacter || 0 },
      end: { line, character: symbol.endCharacter || symbol.startCharacter || 0 }
    };
    return {
      name: symbol.name,
      detail: symbol.detail || "",
      kind: symbolKind(symbol.kind),
      range,
      selectionRange: range,
      children: []
    };
  };
  const rootNode = makeNode(rootSymbol);
  const stack = [{ source: rootSymbol, target: rootNode }];
  while (stack.length > 0) {
    const { source, target } = stack.pop();
    const children = source.children || [];
    for (const child of children) {
      const childNode = makeNode(child);
      target.children.push(childNode);
      stack.push({ source: child, target: childNode });
    }
  }
  return rootNode;
}

function validateDocument(document) {
  const requestedVersion = document.version;
  return getDocumentState(document).then((state) => {
    const current = documents.get(document.uri);
    if (!current || current.version !== requestedVersion || state.version !== requestedVersion) {
      return;
    }
    const diagnostics = state.compilerAnalysis
      ? compilerDiagnosticsToLsp(state.compilerAnalysis, document.uri, document.getText())
      : diagnosticsForDocument(document.getText()).map((diagnostic) => ({
          severity: mapSeverity(diagnostic.severity),
          range: {
            start: { line: diagnostic.line, character: diagnostic.startCharacter },
            end: { line: diagnostic.line, character: diagnostic.endCharacter }
          },
          message: diagnostic.message,
          source: "aura-lsp"
        }));

    const report = verificationState.report(document.uri, requestedVersion);
    connection.sendDiagnostics({
      uri: document.uri,
      diagnostics: diagnostics.concat(verificationDiagnostics(report, current.getText()))
    });
  });
}

// Runs `aura verify` on the document as it is now, then shows the results
// if the text has not changed since.
function verifyDocument(document) {
  const filePath = uriToPath(document.uri);
  if (!verifyOnSave() || !filePath) {
    return;
  }
  const command = resolveCompilerCommand();
  if (!isRunnableCompilerCommand(command)) {
    return;
  }
  const run = verificationState.start(document.uri);
  const signal = verificationState.signal(document.uri);
  const version = document.version;
  void runVerifier(command, filePath, document.getText(), undefined, undefined, { signal }).then(
    (report) => {
      const current = documents.get(document.uri);
      if (current !== document || current.version !== version || !verificationState.finish(document.uri, run, version, report)) {
        return;
      }
      void validateDocument(current);
      void connection.sendNotification("aura/proofStatus", {
        uri: document.uri, version, share: provedShare(report)
      });
      if (refreshLenses) void connection.sendRequest("workspace/codeLens/refresh").catch(() => {});
      // A client without inlay hint refresh asks again when it scrolls.
      try {
        void connection.languages.inlayHint.refresh().catch(() => {});
      } catch {
        // Nothing to refresh.
      }
    }
  );
}

async function getDocumentState(document) {
  return documentStateCache.get(document);
}

function clearValidationTimer(uri) {
  const timer = validationTimers.get(uri);
  if (timer) {
    clearTimeout(timer);
    validationTimers.delete(uri);
  }
}

function scheduleValidation(uris) {
  for (const uri of uris) {
    clearValidationTimer(uri);
    const timer = setTimeout(() => {
      validationTimers.delete(uri);
      const document = documents.get(uri);
      if (document) {
        void validateDocument(document);
      }
    }, 150);
    validationTimers.set(uri, timer);
  }
}

function extractWorkspaceRoots(params) {
  if (Array.isArray(params.workspaceFolders) && params.workspaceFolders.length > 0) {
    return params.workspaceFolders
      .map((folder) => uriToPath(folder.uri))
      .filter(Boolean);
  }
  if (params.rootUri) {
    const root = uriToPath(params.rootUri);
    return root ? [root] : [];
  }
  return [];
}

function mapSeverity(severity) {
  switch (severity) {
    case 1:
      return DiagnosticSeverity.Error;
    case 2:
      return DiagnosticSeverity.Warning;
    case 3:
      return DiagnosticSeverity.Information;
    default:
      return DiagnosticSeverity.Hint;
  }
}

function symbolKind(kind) {
  switch (kind) {
    case "class":
      return SymbolKind.Class;
    case "function":
      return SymbolKind.Function;
    case "method":
      return SymbolKind.Method;
    case "property":
      return SymbolKind.Property;
    case "field":
      return SymbolKind.Field;
    case "trait":
      return SymbolKind.Interface;
    case "constant":
      return SymbolKind.Constant;
    default:
      return SymbolKind.Variable;
  }
}

