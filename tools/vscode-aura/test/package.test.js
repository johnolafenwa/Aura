"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { computeAuraNewlineIndent } = require("../src/indentation");

async function tokenizeAura(source) {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammar = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json"), "utf8")
  );
  const { createHighlighter } = await import("shiki");
  const highlighter = await createHighlighter({
    themes: ["github-dark"],
    langs: [grammar]
  });

  try {
    const result = highlighter.codeToTokens(source, {
      lang: grammar.name,
      theme: "github-dark",
      includeExplanation: true
    });
    const sourceLines = source.split("\n");
    const lines = result.tokens.map((tokens) => {
      let column = 0;
      return tokens.flatMap((token) =>
        token.explanation.map((explanation) => {
          const start = column;
          column += explanation.content.length;
          return {
            start,
            end: column,
            scopes: explanation.scopes.map((scope) => scope.scopeName)
          };
        })
      );
    });
    return { sourceLines, lines };
  } finally {
    highlighter.dispose();
  }
}

function scopesAt(tokenized, lineIndex, text, occurrence = 0) {
  const sourceLine = tokenized.sourceLines[lineIndex];
  let start = -1;
  let fromIndex = 0;
  for (let index = 0; index <= occurrence; index += 1) {
    start = sourceLine.indexOf(text, fromIndex);
    assert.notEqual(start, -1, `${JSON.stringify(text)} should occur on line ${lineIndex + 1}`);
    fromIndex = start + text.length;
  }
  const end = start + text.length;
  const fragment = tokenized.lines[lineIndex].find(
    (candidate) => candidate.start <= start && candidate.end >= end
  );
  assert.ok(fragment, `${JSON.stringify(text)} should be covered by one TextMate token`);
  return fragment.scopes;
}

test("extension bundle contains built extension and language server files", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const distFiles = ["extension.js", "server.js"];

  for (const filename of distFiles) {
    const fullPath = path.join(extensionRoot, "dist", filename);
    assert.equal(fs.existsSync(fullPath), true, `${filename} should exist in extension/dist`);
  }
});

test("extension manifest and listing are ready for both public marketplaces", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const manifest = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "package.json"), "utf8")
  );

  assert.equal(manifest.name, "vscode-aura-lang");
  assert.equal(manifest.publisher, "JohnOlafenwa");
  assert.equal(manifest.displayName, "Aura Programming Language");
  assert.equal(manifest.version, "0.18.0");
  assert.equal(manifest.preview, true);
  assert.equal(manifest.private, undefined);
  assert.equal(manifest.icon, "images/aura.png");
  assert.deepEqual(manifest.categories, ["Programming Languages", "Debuggers"]);
  assert.deepEqual(manifest.keywords, [
    "aura",
    "compiled language",
    "python-like",
    "structured concurrency",
    "lsp"
  ]);
  assert.match(manifest.description, /compiled, statically typed programming language/);
  assert.doesNotMatch(manifest.description, /systems programming language/);
  assert.deepEqual(manifest.repository, {
    type: "git",
    url: "https://github.com/johnolafenwa/Aura.git",
    directory: "tools/vscode-aura"
  });
  assert.deepEqual(manifest.bugs, {
    url: "https://github.com/johnolafenwa/Aura/issues"
  });
  assert.equal(manifest.homepage, "https://github.com/johnolafenwa/Aura#readme");
  assert.ok(manifest.files.includes("LICENSE"));
  assert.ok(manifest.files.includes("images/aura.png"));
  assert.equal(fs.existsSync(path.join(extensionRoot, "LICENSE")), true);
  assert.equal(fs.existsSync(path.join(extensionRoot, manifest.icon)), true);
  const auraLanguage = manifest.contributes.languages.find(
    (language) => language.id === "aura"
  );
  assert.deepEqual(auraLanguage?.icon, {
    light: "./images/aura.png",
    dark: "./images/aura.png"
  });
  for (const iconPath of Object.values(auraLanguage.icon)) {
    assert.equal(
      fs.existsSync(path.resolve(extensionRoot, iconPath)),
      true,
      `${iconPath} should exist for Aura files in the Explorer`
    );
  }
  assert.doesNotMatch(manifest.scripts["package:vsix"], /allow-missing-repository|skip-license/);
});

test("extension stays off in untrusted and virtual workspaces", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const manifest = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "package.json"), "utf8")
  );
  // The extension starts a compiler process that reads workspace files, so
  // it waits for the user to trust the folder.
  assert.equal(manifest.capabilities.untrustedWorkspaces.supported, false);
  assert.match(manifest.capabilities.untrustedWorkspaces.description, /\S/);
  assert.equal(manifest.capabilities.virtualWorkspaces, false);
});

test("extension package includes the assertion-aware Aura grammar", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const manifest = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "package.json"), "utf8")
  );
  const grammarContribution = manifest.contributes.grammars.find(
    (grammar) => grammar.language === "aura"
  );

  assert.ok(manifest.files.includes("syntaxes/**"));
  assert.equal(grammarContribution?.path, "./syntaxes/aura.tmLanguage.json");
  const packagedGrammar = fs.readFileSync(
    path.join(extensionRoot, grammarContribution.path),
    "utf8"
  );
  assert.match(packagedGrammar, /assert/);
});

test("f-string interpolations are code, so editor suggestions fire inside braces", async () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const manifest = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "package.json"), "utf8")
  );
  const grammarContribution = manifest.contributes.grammars.find(
    (grammar) => grammar.language === "aura"
  );
  // VS Code turns quick suggestions off inside string tokens; the embedded
  // expression must override the enclosing f-string's token type.
  assert.deepEqual(grammarContribution.tokenTypes, {
    "meta.embedded.expression.aura": "other"
  });

  const tokenized = await tokenizeAura('print(f"Limit: {limits}, name: {na}")\n');
  for (const [name, occurrence] of [["limits", 0], ["na", 1]]) {
    const scopes = scopesAt(tokenized, 0, name, occurrence);
    assert.ok(scopes.includes("string.interpolated.double.aura"), name);
    assert.ok(scopes.includes("meta.embedded.expression.aura"), name);
  }
});

test("extension grammar scopes byte strings and leaves the name b alone", async () => {
  const tokenized = await tokenizeAura(
    'data = b"GET\\r\\n\\xff" + b\'x\'\nb = 1\nrb = b\nname = "b"\n'
  );
  const first = scopesAt(tokenized, 0, "GET", 0);
  assert.ok(first.includes("string.quoted.binary.double.aura"));
  assert.ok(
    scopesAt(tokenized, 0, "\\xff", 0).includes("constant.character.escape.aura")
  );
  assert.ok(scopesAt(tokenized, 0, "x", 1).includes("string.quoted.binary.single.aura"));
  for (const line of [1, 2]) {
    const scopes = scopesAt(tokenized, line, "b", 0);
    assert.ok(!scopes.some((scope) => scope.startsWith("string.")), `line ${line}`);
  }
  assert.ok(scopesAt(tokenized, 3, "b", 0).includes("string.quoted.double.aura"));
});

test("extension grammar and snippets cover Aura string forms", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammar = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json"), "utf8")
  );
  const names = grammar.repository.strings.patterns.map((pattern) => pattern.name);
  assert.ok(names.includes("string.quoted.triple.double.aura"));
  assert.ok(names.includes("string.quoted.triple.single.aura"));
  assert.ok(names.includes("string.quoted.raw.double.aura"));
  assert.ok(names.includes("string.quoted.raw.single.aura"));
  assert.ok(names.includes("string.quoted.binary.double.aura"));
  assert.ok(names.includes("string.quoted.binary.single.aura"));
  const fstring = grammar.repository.strings.patterns.find(
    (pattern) => pattern.name === "string.interpolated.double.aura"
  );
  assert.match(JSON.stringify(fstring), /meta\.format-spec\.aura/);

  const snippets = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "snippets", "aura.json"), "utf8")
  );
  assert.ok(snippets["Multiline string"]);
  assert.ok(snippets["Formatted string"]);
});

test("language configuration indents block headers on enter without blank-line dedent", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const configurationPath = path.join(extensionRoot, "language-configuration.json");
  const configuration = JSON.parse(fs.readFileSync(configurationPath, "utf8"));

  assert.match(
    configuration.indentationRules.increaseIndentPattern,
    /class\|enum\|trait\|def\|if\|elif\|else\|while\|for\|match\|case\|with\|impl/
  );
  assert.equal(
    Object.prototype.hasOwnProperty.call(configuration.indentationRules, "decreaseIndentPattern"),
    false,
    "blank lines should not be treated as a dedent signal"
  );
  assert.ok(Array.isArray(configuration.onEnterRules), "onEnterRules should be configured");
  assert.ok(configuration.onEnterRules.length > 0, "at least one onEnterRules entry is required");
  assert.equal(configuration.onEnterRules[0].action.indent, "indent");
});

test("syntax grammar treats boolean operators as Aura keywords", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammarPath = path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json");
  const grammar = JSON.parse(fs.readFileSync(grammarPath, "utf8"));
  const keywordRule = grammar.repository.keywords.patterns.find(
    (pattern) => pattern.name === "keyword.control.aura"
  );

  assert.ok(keywordRule);
  assert.match(keywordRule.match, /and\|or\|not/);
  assert.match(keywordRule.match, /pass/);
  assert.match(keywordRule.match, /assert/);
  assert.match(keywordRule.match, /lambda/);
});

test("extension packages an expression-lambda snippet", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const snippets = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "snippets", "aura.json"), "utf8")
  );

  assert.deepEqual(snippets.Lambda.body, ["lambda ${1:value}: ${2:expression}"]);
  assert.match(snippets.Lambda.description, /expression/i);
});

test("extension snippets cover ADR-0038 views and loan captures", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const snippets = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "snippets", "aura.json"), "utf8")
  );
  assert.deepEqual(snippets["Shared view"].body, ["view ${1:name} = ${2:place}"]);
  assert.deepEqual(snippets["Mutable view"].body, [
    "view mut ${1:name} = ${2:place}"
  ]);
  assert.match(snippets["Loan capture lambda"].body[0], /lambda \[.*mut.*own/);
  assert.match(snippets["Returned view function"].body[0], /-> view.*from/);
});

test("TextMate tokenization preserves ADR-0038 view and contextual import scopes", async () => {
  const source = [
    "def borrow(item: Box) -> view mut int64 from item:",
    "    view mut alias = item.value",
    "    return view mut alias",
    "trait Borrower:",
    "    def borrow(self) -> view int64 from self",
    "from math import abs",
    "view = 1",
    "from = 2",
    "return view",
    "def value() -> view:",
    "def shared(box: Box) -> view list[",
    "    int64",
    "] from box:",
    "    return view (box.values)",
    "def mutable(box: Box) -> view mut list[",
    "    int64",
    "] from box:",
    "    return view mut (box.values)",
    "    return view and other"
  ].join("\n");
  const tokenized = await tokenizeAura(source);

  assert.ok(scopesAt(tokenized, 0, "->").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 0, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 0, "mut").includes("storage.modifier.aura"));
  assert.ok(scopesAt(tokenized, 0, "int64").includes("support.type.primitive.aura"));
  assert.ok(scopesAt(tokenized, 0, "from").includes("keyword.declaration.view.aura"));

  assert.ok(scopesAt(tokenized, 1, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 1, "mut").includes("storage.modifier.aura"));
  assert.ok(scopesAt(tokenized, 1, "=").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 1, ".").includes("keyword.operator.aura"));

  assert.ok(scopesAt(tokenized, 2, "return").includes("keyword.control.aura"));
  assert.ok(scopesAt(tokenized, 2, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 2, "mut").includes("storage.modifier.aura"));

  assert.ok(scopesAt(tokenized, 4, "->").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 4, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 4, "int64").includes("support.type.primitive.aura"));
  assert.ok(scopesAt(tokenized, 4, "from").includes("keyword.declaration.view.aura"));

  assert.ok(scopesAt(tokenized, 5, "from").includes("keyword.control.aura"));
  assert.ok(scopesAt(tokenized, 5, "import").includes("keyword.control.aura"));

  assert.equal(scopesAt(tokenized, 6, "view").includes("keyword.declaration.view.aura"), false);
  assert.equal(scopesAt(tokenized, 7, "from").includes("keyword.control.aura"), false);
  assert.equal(scopesAt(tokenized, 8, "view").includes("keyword.declaration.view.aura"), false);
  assert.equal(scopesAt(tokenized, 9, "view").includes("keyword.declaration.view.aura"), false);

  assert.ok(scopesAt(tokenized, 10, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 12, "from").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 13, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 14, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 14, "mut", 1).includes("storage.modifier.aura"));
  assert.ok(scopesAt(tokenized, 16, "from").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 17, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 17, "mut").includes("storage.modifier.aura"));
  assert.equal(
    scopesAt(tokenized, 18, "view").includes("keyword.declaration.view.aura"),
    false
  );
});

test("TextMate tokenization distinguishes returned-view contracts from calls named view", async () => {
  const source = [
    "def expose(pair: (int64, int64)) -> view (int64, int64) from pair:",
    "    return view (pair)",
    "def ordinary(view: def(int64) -> int64, item: int64) -> int64:",
    "    return view (item)",
    "def grouped(box: Box) -> view int64 from box:",
    "    return view (box.value)",
    "def multiline(box: Box) -> view list[",
    "    int64",
    "] from box:",
    "    return view box.values",
    "def logical(box: Box) -> view bool from box:",
    "    return view and other",
    "type Picker = Callable[def(pair: Pair) -> view str from pair]",
    "chooser: def(pair: Pair) -> view str from pair = pick_left"
  ].join("\n");
  const tokenized = await tokenizeAura(source);

  assert.ok(scopesAt(tokenized, 0, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 0, "from").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 1, "view").includes("keyword.declaration.view.aura"));

  assert.equal(
    scopesAt(tokenized, 2, "view").includes("keyword.declaration.view.aura"),
    false
  );
  assert.equal(
    scopesAt(tokenized, 3, "view").includes("keyword.declaration.view.aura"),
    false
  );

  assert.ok(scopesAt(tokenized, 5, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 6, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 8, "from").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 9, "view").includes("keyword.declaration.view.aura"));
  assert.equal(
    scopesAt(tokenized, 11, "view").includes("keyword.declaration.view.aura"),
    false
  );
  // Stored view contracts (C9) spell the same result inside a type
  // position: an alias body and an annotated local.
  assert.ok(scopesAt(tokenized, 12, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 12, "from").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 13, "view").includes("keyword.declaration.view.aura"));
  assert.ok(scopesAt(tokenized, 13, "from").includes("keyword.declaration.view.aura"));
});

test("extension highlights an exported C function", () => {
  const grammar = JSON.parse(
    fs.readFileSync(
      path.resolve(__dirname, "..", "syntaxes", "aura.tmLanguage.json"),
      "utf8"
    )
  );
  const rule = grammar.repository.declarations.patterns.find(
    (pattern) => pattern.name === "meta.definition.export.function.aura"
  );

  assert.ok(rule);
  assert.deepEqual(
    new RegExp(rule.match)
      .exec('public export "C" def kernel_main(code: int64) -> int64:')
      ?.slice(1),
    ["export", '"C"', "def", "kernel_main"]
  );
  assert.equal(rule.captures["1"].name, "keyword.declaration.export.aura");
  // `export` is an ordinary name anywhere else.
  assert.equal(new RegExp(rule.match).test("export = 1"), false);
});

test("extension highlights and snippets the maintained extern C surface", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammar = JSON.parse(
    fs.readFileSync(
      path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json"),
      "utf8"
    )
  );
  const keywordRule = grammar.repository.keywords.patterns.find(
    (pattern) => pattern.name === "keyword.declaration.ffi.aura"
  );
  const declarationRules = grammar.repository.declarations.patterns;
  const snippets = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "snippets", "aura.json"), "utf8")
  );

  assert.ok(keywordRule);
  assert.equal(new RegExp(keywordRule.match).test("extern"), true);
  assert.equal(new RegExp(keywordRule.match).test("opaque"), true);
  const functionRule = declarationRules.find(
    (pattern) => pattern.name === "meta.definition.ffi.function.aura"
  );
  const opaqueRule = declarationRules.find(
    (pattern) => pattern.name === "meta.definition.ffi.opaque.aura"
  );
  assert.ok(functionRule);
  assert.ok(opaqueRule);

  const functionMatch = new RegExp(functionRule.match).exec(
    'extern "C" def getpid'
  );
  assert.deepEqual(functionMatch?.slice(1), ["extern", '"C"', "def", "getpid"]);
  assert.equal(functionRule.captures["1"].name, "keyword.declaration.ffi.aura");
  assert.equal(functionRule.captures["2"].name, "string.quoted.double.aura");
  assert.equal(functionRule.captures["3"].name, "keyword.declaration.function.aura");
  assert.equal(functionRule.captures["4"].name, "entity.name.function.aura");

  const opaqueMatch = new RegExp(opaqueRule.match).exec(
    'extern "C" opaque class native_handle'
  );
  assert.deepEqual(opaqueMatch?.slice(1), [
    "extern",
    '"C"',
    "opaque",
    "class",
    "native_handle"
  ]);
  assert.equal(opaqueRule.captures["1"].name, "keyword.declaration.ffi.aura");
  assert.equal(opaqueRule.captures["2"].name, "string.quoted.double.aura");
  assert.equal(opaqueRule.captures["3"].name, "keyword.declaration.ffi.aura");
  assert.equal(opaqueRule.captures["4"].name, "keyword.declaration.aura");
  assert.equal(opaqueRule.captures["5"].name, "entity.name.type.aura");
  assert.deepEqual(
    new RegExp(opaqueRule.match)
      .exec('extern "C" opaque class Database drop sqlite3_close')
      ?.slice(1),
    ["extern", '"C"', "opaque", "class", "Database"]
  );

  const classRule = declarationRules.find(
    (pattern) => pattern.name === "meta.definition.ffi.class.aura"
  );
  assert.ok(classRule);
  assert.deepEqual(
    new RegExp(classRule.match).exec('extern "C" class Point:')?.slice(1),
    ["extern", '"C"', "class", "Point"]
  );
  assert.equal(classRule.captures["4"].name, "entity.name.type.aura");
  const unionRule = declarationRules.find(
    (pattern) => pattern.name === "meta.definition.ffi.union.aura"
  );
  assert.ok(unionRule);
  assert.deepEqual(
    new RegExp(unionRule.match).exec('public extern "C" union Event:')?.slice(1),
    ["extern", '"C"', "union", "Event"]
  );
  assert.equal(unionRule.captures["3"].name, "keyword.declaration.ffi.aura");
  // `union` is a name anywhere else.
  assert.equal(new RegExp(unionRule.match).test("union = merge(a, b)"), false);
  const typeRule = grammar.repository.types.patterns.find(
    (pattern) => pattern.name === "support.type.primitive.aura"
  );
  for (const ffiType of ["cstr", "ptr"]) {
    assert.equal(new RegExp(typeRule.match).test(ffiType), true);
  }
  // `array` is a type only as the type of a field: `name: array[T, N]`.
  const arrayRule = grammar.repository.types.patterns.find((pattern) =>
    pattern.match.includes("array(?=")
  );
  assert.ok(arrayRule);
  const arrayField = new RegExp(arrayRule.match, "g");
  assert.equal("    params: array[float32, 4]".match(arrayField)?.length, 1);
  assert.equal("    grid: array[array[int16, 3], 2]".match(arrayField)?.length, 2);
  assert.equal("    total = array[0] + array[1]".match(arrayField), null);
  assert.deepEqual(snippets["Extern C function"].body, [
    'public extern "C" def ${1:name}(${2}) -> ${3:int32}'
  ]);
  assert.deepEqual(snippets["Extern C opaque handle"].body, [
    'public extern "C" opaque class ${1:Handle}'
  ]);
});

test("syntax grammar highlights the current storage modifiers", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammarPath = path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json");
  const grammar = JSON.parse(fs.readFileSync(grammarPath, "utf8"));
  const modifierRule = grammar.repository.keywords.patterns.find(
    (pattern) => pattern.name === "storage.modifier.aura"
  );

  assert.ok(modifierRule);
  const modifierPattern = new RegExp(modifierRule.match);
  assert.equal(modifierPattern.test("mut"), true);
  assert.equal(modifierPattern.test("own"), true);
});

test("syntax grammar distinguishes ordinary quotes and nests strings in f-string interpolation", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammarPath = path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json");
  const grammar = JSON.parse(fs.readFileSync(grammarPath, "utf8"));
  const stringRules = grammar.repository.strings.patterns;
  const fStringRule = stringRules.find(
    (pattern) => pattern.name === "string.interpolated.double.aura"
  );
  const doubleRule = stringRules.find(
    (pattern) => pattern.name === "string.quoted.double.aura"
  );
  const singleRule = stringRules.find(
    (pattern) => pattern.name === "string.quoted.single.aura"
  );

  assert.ok(fStringRule);
  assert.equal(fStringRule.begin, 'f"');
  assert.ok(doubleRule);
  assert.equal(doubleRule.begin, '"');
  assert.ok(singleRule);
  assert.equal(singleRule.begin, "'");

  const interpolation = fStringRule.patterns.find(
    (pattern) => pattern.name === "meta.interpolation.aura"
  );
  assert.ok(interpolation);
  assert.equal(interpolation.contentName, "meta.embedded.expression.aura");
  assert.match(
    interpolation.beginCaptures["0"].name,
    /constant\.character\.format\.placeholder\.other\.aura/
  );
  assert.match(
    interpolation.endCaptures["0"].name,
    /constant\.character\.format\.placeholder\.other\.aura/
  );
  assert.ok(
    interpolation.patterns.some((pattern) => pattern.include === "#strings"),
    "f-string interpolations should recognize nested ordinary strings"
  );
  assert.ok(
    interpolation.patterns.some(
      (pattern) => pattern.name === "variable.other.readwrite.aura"
    ),
    "f-string interpolation identifiers should receive expression scopes"
  );
  assert.ok(
    fStringRule.patterns.some(
      (pattern) => pattern.name === "constant.character.escape.aura"
        && pattern.match === "\\{\\{|\\}\\}"
    ),
    "doubled braces should remain literal f-string text"
  );

  const configurationPath = path.join(extensionRoot, "language-configuration.json");
  const configuration = JSON.parse(fs.readFileSync(configurationPath, "utf8"));
  assert.ok(configuration.autoClosingPairs.some(([open, close]) => open === "'" && close === "'"));
  assert.ok(configuration.autoClosingPairs.some(([open, close]) => open === '"' && close === '"'));
  assert.ok(configuration.surroundingPairs.some(([open, close]) => open === "'" && close === "'"));
  assert.ok(configuration.surroundingPairs.some(([open, close]) => open === '"' && close === '"'));
});

test("syntax grammar treats floor-division operators as single tokens", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammarPath = path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json");
  const grammar = JSON.parse(fs.readFileSync(grammarPath, "utf8"));
  const operatorRule = grammar.repository.operators.patterns.find(
    (pattern) => pattern.name === "keyword.operator.aura"
  );

  assert.ok(operatorRule);
  const operatorPattern = new RegExp(operatorRule.match);
  assert.equal("//=".match(operatorPattern)?.[0], "//=", "//= should be one operator token");
  assert.equal("//".match(operatorPattern)?.[0], "//", "// should be one operator token");
  assert.equal("%=".match(operatorPattern)?.[0], "%=", "%= should be one operator token");
});

test("syntax grammar tracks maintained builtin types", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammarPath = path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json");
  const grammar = JSON.parse(fs.readFileSync(grammarPath, "utf8"));
  const typeRule = grammar.repository.types.patterns.find(
    (pattern) => pattern.name === "support.type.primitive.aura"
  );

  assert.ok(typeRule);
  const typePattern = new RegExp(typeRule.match);
  for (const typeName of [
    "int",
    "int32",
    "int64",
    "Queue",
    "QueueReceive",
    "TaskResult",
    "SelectOutcome",
    "WaitAny",
    "WaitAll",
    "list",
    "dict",
    "set",
    "str",
    "Array",
    "process.Child",
    "fs.File",
    "net.TcpStream"
  ]) {
    assert.equal(typePattern.test(typeName), true, `${typeName} should be highlighted as a type`);
  }
  assert.doesNotMatch(typeRule.match, /Channel/);
});

test("syntax grammar highlights maintained builtin function calls", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const grammar = JSON.parse(
    fs.readFileSync(path.join(extensionRoot, "syntaxes", "aura.tmLanguage.json"), "utf8")
  );
  const builtinRule = grammar.repository.builtins.patterns.find(
    (pattern) => pattern.name === "support.function.builtin.aura"
  );

  assert.ok(builtinRule);
  const builtinPattern = new RegExp(builtinRule.match);
  for (const name of [
    "print",
    "range",
    "len",
    "str",
    "select",
    "wait_any",
    "wait_all",
    "parse_int64"
  ]) {
    assert.equal(builtinPattern.test(`${name}(`), true, `${name} should be highlighted`);
  }
  assert.equal(builtinPattern.test("user_function("), false);
});

test("extension activation disposes whichever language client is current", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const source = fs.readFileSync(path.join(extensionRoot, "src", "extension.js"), "utf8");

  assert.match(source, /async function activate\(context\)/);
  assert.match(source, /await client\.start\(\)/);
  assert.match(source, /\{ dispose: \(\) => client && client\.stop\(\) \}/);
  assert.doesNotMatch(source, /subscriptions\.push\(client\.start\(\)\)/);
});

test("extension exposes the compiler path setting, a restart command, and untitled files", () => {
  const extensionRoot = path.resolve(__dirname, "..");
  const manifest = JSON.parse(fs.readFileSync(path.join(extensionRoot, "package.json"), "utf8"));
  const setting = manifest.contributes.configuration.properties["aura.compilerPath"];
  assert.equal(setting.type, "string");
  assert.equal(setting.default, "");
  assert.equal(setting.scope, "machine", "a workspace must not choose which binary runs");
  assert.ok(
    manifest.contributes.commands.some((command) => command.command === "aura.restartLanguageServer")
  );

  const source = fs.readFileSync(path.join(extensionRoot, "src", "extension.js"), "utf8");
  assert.match(source, /registerCommand\("aura\.restartLanguageServer"/);
  assert.match(source, /affectsConfiguration\("aura\.compilerPath"\)/);
  assert.match(source, /scheme: "untitled"/);
  assert.match(source, /env\.AURA_LSP_AURA_PATH = configuredPath/);
  const verify = manifest.contributes.configuration.properties["aura.verifyOnSave"];
  assert.equal(verify.type, "boolean");
  assert.equal(verify.default, true);
  assert.equal(verify.scope, "machine", "a workspace must not override automatic verification");
});

test("Aura newline indentation inherits the current block indent", () => {
  assert.equal(computeAuraNewlineIndent("def main():", "def main():".length, "    "), "    ");
  assert.equal(computeAuraNewlineIndent("    total = 1", "    total = 1".length, "    "), "    ");
  assert.equal(computeAuraNewlineIndent("        ", 8, "    "), "        ");
  assert.equal(computeAuraNewlineIndent("    if score < 10:", "    if score < 10:".length, "    "), "        ");
  assert.equal(computeAuraNewlineIndent("print(1)", "print(1)".length, "    "), "");
});

test("Aura newline indentation handles source delimiters", () => {
  for (const line of [
    "    total = add(",
    "    values = [",
    "    mapping = {"
  ]) {
    assert.equal(computeAuraNewlineIndent(line, line.length, "    "), "        ", line);
  }

  const nested = "    value = ([{";
  assert.equal(
    computeAuraNewlineIndent(nested, nested.length, "    "),
    "        ",
    "nested delimiters add one continuation level, not one level per delimiter"
  );

  for (const line of [
    "    total = add(value)",
    "    values = [1, 2]",
    "    mapping = {1: 2}",
    "    value = ([{}])"
  ]) {
    assert.equal(computeAuraNewlineIndent(line, line.length, "    "), "    ", line);
  }

  const textAfterCursor = "    value = (later)";
  assert.equal(
    computeAuraNewlineIndent(textAfterCursor, "    value = (".length, "    "),
    "        ",
    "only text before the cursor determines the inserted newline indentation"
  );
});

test("Aura newline indentation ignores delimiters in strings, f-strings, and comments", () => {
  for (const line of [
    '    text = "("',
    "    text = ']'",
    '    text = "escaped \\"(\\""',
    '    text = f"("',
    '    text = f"{value[0]}"',
    '    text = f"{echo("(")}"',
    "    value = call() # ([{",
    '    text = "# (" # ['
  ]) {
    assert.equal(computeAuraNewlineIndent(line, line.length, "    "), "    ", line);
  }

  const blockWithStringDelimiter = '    if label == "(":';
  assert.equal(
    computeAuraNewlineIndent(
      blockWithStringDelimiter,
      blockWithStringDelimiter.length,
      "    "
    ),
    "        ",
    "block headers retain their single indentation level"
  );
});

test("Aura newline indentation recognizes multiline block headers", () => {
  assert.equal(
    computeAuraNewlineIndent(
      "    ) -> int64:",
      "    ) -> int64:".length,
      "    ",
      ["def total(", "    left: int64,", "    right: int64"]
    ),
    "    "
  );
  assert.equal(
    computeAuraNewlineIndent(
      "    ):",
      "    ):".length,
      "    ",
      ["    if (", "        ready"]
    ),
    "        "
  );
  assert.equal(
    computeAuraNewlineIndent(
      "            )",
      "            )".length,
      "    ",
      ["    value = call(", "        1"]
    ),
    "    ",
    "closing a continued expression returns to the logical line's base indent"
  );
});

// Batch 1 review finding 12: the grammar tokenizes contextual `type` alias
// declarations, union `|`, contextual `is [not] None`, and owned callable
// storage without treating the contextual words as keywords elsewhere.
test("TextMate tokenization covers alias declarations, unions, contextual is, and callable storage", async () => {
  const source = [
    "public type Scalar[T: Eq] = int64 | str | None",
    "type Doubler = Callable[mut def(value: int64) -> int64]",
    "type = 1",
    "def is(type: int64) -> int64:",
    "    return type",
    "def main(value: int64 | None) -> bool:",
    "    return value is not None",
    "    flags |= 1",
    "    worker: TaskCallable[def() -> int64] = Doubler(is)"
  ].join("\n");
  const tokenized = await tokenizeAura(source);

  assert.ok(scopesAt(tokenized, 0, "public").includes("storage.modifier.aura"));
  assert.ok(scopesAt(tokenized, 0, "type").includes("keyword.declaration.aura"));
  assert.ok(scopesAt(tokenized, 0, "Scalar").includes("entity.name.type.aura"));
  assert.ok(scopesAt(tokenized, 0, "int64").includes("support.type.primitive.aura"));
  assert.ok(scopesAt(tokenized, 0, "|").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 0, "|", 1).includes("keyword.operator.aura"));

  assert.ok(scopesAt(tokenized, 1, "type").includes("keyword.declaration.aura"));
  assert.ok(scopesAt(tokenized, 1, "Doubler").includes("entity.name.type.aura"));
  assert.ok(scopesAt(tokenized, 1, "Callable").includes("support.type.primitive.aura"));
  assert.ok(scopesAt(tokenized, 1, "mut").includes("storage.modifier.aura"));
  assert.ok(scopesAt(tokenized, 1, "->").includes("keyword.operator.aura"));

  assert.equal(scopesAt(tokenized, 2, "type").includes("keyword.declaration.aura"), false);
  assert.equal(scopesAt(tokenized, 3, "is").includes("keyword.control.aura"), false);
  assert.equal(scopesAt(tokenized, 3, "type").includes("keyword.declaration.aura"), false);
  assert.equal(scopesAt(tokenized, 4, "type").includes("keyword.declaration.aura"), false);

  assert.ok(scopesAt(tokenized, 5, "|").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 5, "None").includes("constant.language.aura"));
  assert.ok(scopesAt(tokenized, 6, "is").includes("keyword.control.aura"));
  assert.ok(scopesAt(tokenized, 6, "not").includes("keyword.control.aura"));
  assert.ok(scopesAt(tokenized, 6, "None").includes("constant.language.aura"));
  assert.ok(scopesAt(tokenized, 7, "|=").includes("keyword.operator.aura"));
  assert.ok(scopesAt(tokenized, 8, "TaskCallable").includes("support.type.primitive.aura"));
  assert.equal(scopesAt(tokenized, 8, "is").includes("keyword.control.aura"), false);
});

test("statement-position triple strings get a distinct docstring scope", async () => {
  const tokenized = await tokenizeAura(
    [
      "def area(side: float64) -> float64:",
      "    \"\"\"Return the area.\\n\"\"\"",
      "    '''Single quotes.'''",
      "    text = \"\"\"ordinary\"\"\"",
      "    return side * side"
    ].join("\n")
  );
  assert.ok(scopesAt(tokenized, 1, "Return the area.").includes("string.quoted.docstring.triple.double.aura"));
  assert.ok(scopesAt(tokenized, 1, "\\n").includes("constant.character.escape.aura"));
  assert.ok(scopesAt(tokenized, 2, "Single quotes.").includes("string.quoted.docstring.triple.single.aura"));
  const ordinary = scopesAt(tokenized, 3, "ordinary");
  assert.ok(ordinary.includes("string.quoted.triple.double.aura"));
  assert.ok(!ordinary.some((scope) => scope.includes("docstring")));
});

test("grammar marks dyn before a trait name and leaves a variable named dyn alone", async () => {
  const source = [
    "def run(tools: list[dyn Tool], one: dyn Reader[int64]) -> dyn Tool:",
    "    first = Echo() as dyn Tool",
    "    dyn = 3",
    "    print(dyn)"
  ].join("\n");
  const tokenized = await tokenizeAura(source);

  assert.ok(scopesAt(tokenized, 0, "dyn").includes("storage.modifier.dyn.aura"));
  assert.ok(scopesAt(tokenized, 0, "dyn", 1).includes("storage.modifier.dyn.aura"));
  assert.ok(scopesAt(tokenized, 0, "dyn", 2).includes("storage.modifier.dyn.aura"));
  assert.ok(scopesAt(tokenized, 1, "dyn").includes("storage.modifier.dyn.aura"));
  assert.ok(scopesAt(tokenized, 1, "as").includes("keyword.control.aura"));
  assert.equal(scopesAt(tokenized, 2, "dyn").includes("storage.modifier.dyn.aura"), false);
  assert.equal(scopesAt(tokenized, 3, "dyn").includes("storage.modifier.dyn.aura"), false);
});

test("local function capture lists have a declaration scope", () => {
  const grammar = JSON.parse(fs.readFileSync(path.join(__dirname, "..", "syntaxes", "aura.tmLanguage.json"), "utf8"));
  const rule = grammar.repository.declarations.patterns.find(
    (pattern) => pattern.name === "meta.definition.function.captures.aura"
  );
  assert.ok(rule);
  assert.deepEqual(new RegExp(rule.begin).exec("    def add[mut total](amount: int64)")?.slice(1),
    ["def", "add"]);
  assert.equal(rule.beginCaptures["2"].name, "entity.name.function.aura");
});

test("syntax grammar identifies the const marker on module bindings", async () => {
  const tokens = await tokenizeAura("public const width: int64 = 64\nconstant = 1");
  assert.ok(scopesAt(tokens, 0, "const").includes("storage.modifier.const.aura"));
  assert.ok(!scopesAt(tokens, 1, "constant").includes("storage.modifier.const.aura"));
});

test("machine attributes and assembly clauses have contextual scopes", async () => {
  const tokenized = await tokenizeAura([
    '@machine.section(".irq")',
    'export "C" def copy_word(word: uint64) -> None:',
    '    asm("""',
    '        input("reg", word)',
    '        ret',
    '    """, output("reg", word), input("reg", input(word)), clobber("memory"), options("pure"))',
    'module_asm("ret")',
    'def input(value: uint64) -> uint64:',
    '    return value'
  ].join("\n"));

  assert.ok(scopesAt(tokenized, 0, "@machine.section").includes("storage.modifier.machine.aura"));
  assert.ok(scopesAt(tokenized, 2, "asm").includes("keyword.control.assembly.aura"));
  assert.ok(scopesAt(tokenized, 6, "module_asm").includes("keyword.control.assembly.aura"));
  for (const clause of ["output", "input", "clobber", "options"]) {
    assert.ok(scopesAt(tokenized, 5, clause).includes("keyword.other.assembly-clause.aura"), clause);
  }
  assert.ok(scopesAt(tokenized, 3, "input").some(scope => scope.startsWith("string.")));
  assert.ok(!scopesAt(tokenized, 5, "input", 1).includes("keyword.other.assembly-clause.aura"));
  assert.ok(!scopesAt(tokenized, 7, "input").includes("keyword.other.assembly-clause.aura"));
});

test("workspace can choose a freestanding target for the compiler language service", () => {
  const target = require("../package.json").contributes.configuration.properties["aura.freestandingTarget"];
  assert.equal(target.default, "");
  assert.deepEqual(target.enum, ["", "x86_64-unknown-none", "aarch64-unknown-none", "riscv64gc-unknown-none-elf"]);
});

test("systems data uses layout modifiers only in declarations", async () => {
  const source = [
    'public extern "C" packed align(8) class Header:',
    '    flags: uint16 bits(3)',
    '    samples: fixed[uint8, 3]',
    'mut slots: fixed[ptr[Header], 2] = [0 as ptr[Header]] * 2',
    'def bits(align: int64) -> int64:',
    '    packed = bits(align)',
    '    fixed = packed',
    'extern "C" align(16) class Wide:',
    '    x: int64',
    'extern "C" packed class Short:',
    '    tag: uint8'
  ].join("\n");
  const tokens = await tokenizeAura(source);
  for (const [line, word] of [[0, "packed"], [0, "align"], [1, "bits"], [7, "align"], [9, "packed"]]) {
    assert.ok(scopesAt(tokens, line, word).includes("storage.modifier.layout.aura"), word);
  }
  for (const [line, word] of [[0, "Header"], [7, "Wide"], [9, "Short"]]) {
    assert.ok(scopesAt(tokens, line, word).includes("entity.name.type.aura"), word);
  }
  for (const [line, word] of [[2, "fixed"], [3, "fixed"], [3, "ptr"]]) {
    assert.ok(scopesAt(tokens, line, word).includes("support.type.primitive.aura"), word);
  }
  for (const [line, word] of [[4, "bits"], [4, "align"], [5, "packed"], [5, "bits"]]) {
    assert.ok(!scopesAt(tokens, line, word).includes("storage.modifier.layout.aura"), word);
  }
  assert.ok(!scopesAt(tokens, 6, "fixed").includes("support.type.primitive.aura"));
});

test("alignment and bit-field widths retain Aura integer literal spellings", async () => {
  const tokens = await tokenizeAura([
    'extern "C" align(0x10) packed class Header:',
    '    lower: uint64 bits(0b1_000)',
  ].join("\n"));
  for (const name of ["align", "packed"]) {
    assert.ok(scopesAt(tokens, 0, name).includes("storage.modifier.layout.aura"));
  }
  assert.ok(scopesAt(tokens, 0, "0x10").includes("constant.numeric.aura"));
  assert.ok(scopesAt(tokens, 1, "0b1_000").includes("constant.numeric.aura"));
  assert.ok(scopesAt(tokens, 0, "Header").includes("entity.name.type.aura"));
});

test("grammar highlights class-item syntax in its declaration context", async () => {
  const tokens = await tokenizeAura([
    "impl[T: Named] Named for Car[T] by engine: # override",
    "by = 5",
    "class Car:",
    "    @count.setter",
    "    def count(mut self, value: int64):",
    "        pass",
    "    @tools.traced",
    "    def __drop__(mut self):",
    "        pass",
  ].join("\n"));
  assert.ok(scopesAt(tokens, 0, "by").includes("keyword.control.delegation.aura"));
  assert.ok(!scopesAt(tokens, 1, "by").includes("keyword.control.delegation.aura"));
  assert.ok(scopesAt(tokens, 3, "setter").includes("storage.modifier.attribute.aura"));
  assert.ok(scopesAt(tokens, 6, "traced").includes("storage.modifier.attribute.aura"));
  assert.ok(scopesAt(tokens, 7, "__drop__").includes("entity.name.function.aura"));
});

test("TextMate tokenization scopes proof steps only where they are keywords", async () => {
  const source = [
    "    calc:",
    "        <= 499500 + n by tri_bounded(n - 1)",
    "    assert big(x) by:",
    "    reveal big",
    "    calc = 1",
    "    reveal = by"
  ].join("\n");
  const tokenized = await tokenizeAura(source);

  assert.ok(scopesAt(tokenized, 0, "calc").includes("keyword.control.proof.aura"));
  assert.ok(scopesAt(tokenized, 1, "by").includes("keyword.control.proof.by.aura"));
  assert.ok(scopesAt(tokenized, 2, "by").includes("keyword.control.proof.by.aura"));
  assert.ok(scopesAt(tokenized, 3, "reveal").includes("keyword.control.proof.aura"));
  assert.equal(scopesAt(tokenized, 4, "calc").includes("keyword.control.proof.aura"), false);
  assert.equal(scopesAt(tokenized, 5, "reveal").includes("keyword.control.proof.aura"), false);
  assert.equal(scopesAt(tokenized, 5, "by").includes("keyword.control.proof.by.aura"), false);
});
