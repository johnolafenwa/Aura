use std::error::Error;
use std::fmt;
use std::ops::{Deref, DerefMut};

use crate::json_text;
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub column: usize,
}

/// Code the compiler generates from written code (a fast iteration form)
/// gives each copied expression a span of its own: the written column plus
/// a multiple of this stride. Rendering shows the written column.
pub const GENERATED_COLUMN_STRIDE: usize = 1 << 12;

impl Span {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }

    /// The position as written, for a span of generated code.
    pub fn written(self) -> Self {
        Self {
            line: self.line,
            column: self.column % GENERATED_COLUMN_STRIDE,
        }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let written = self.written();
        write!(f, "{}:{}", written.line, written.column)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub code: String,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub span: Option<Span>,
    details: Box<DiagnosticDetails>,
}

/// Supplemental diagnostic data kept behind one pointer so `Diagnostic`
/// remains a compact error value when returned through `Result`.
///
/// The fields stay public because existing compiler and tooling consumers
/// access them directly through `Diagnostic`'s `Deref` implementation.
#[doc(hidden)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticDetails {
    pub secondary_spans: Vec<LabeledSpan>,
    pub notes: Vec<String>,
    pub assertion_operands: Vec<AssertionOperand>,
    pub help: Vec<String>,
    pub edits: Vec<DiagnosticEdit>,
    pub pending_fix: Option<PendingFix>,
    pub call_frames: Vec<RuntimeCallFrame>,
    /// The calls left out of the middle of a deep call chain: how many of
    /// `call_frames` come before the gap, and how many calls the gap holds.
    pub omitted_call_frames: Option<(usize, usize)>,
    pub task_ancestry: Vec<RuntimeTaskFrame>,
    pub render_path: Option<String>,
    pub render_source: Option<String>,
    pub partial_stdout: Option<String>,
    runtime_frames_captured: bool,
    compile_time_capacity: bool,
}

/// Checker facts that need the original source before they can become edits.
/// Only completed edits appear in the wire format.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingFix {
    Name(String, Option<String>),
    Rebind(String),
    ReturnType(String),
    MatchArms(Vec<String>),
    ExtraArgument(Span),
}

impl Deref for Diagnostic {
    type Target = DiagnosticDetails;

    fn deref(&self) -> &Self::Target {
        &self.details
    }
}

impl DerefMut for Diagnostic {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.details
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticCodeInfo {
    pub code: &'static str,
    pub band: &'static str,
    pub title: &'static str,
}

/// Public, append-only diagnostic-code registry. Never reuse or renumber an
/// entry; obsolete diagnostics keep their reserved code.
pub const DIAGNOSTIC_CODE_REGISTRY: &[DiagnosticCodeInfo] = &[
    DiagnosticCodeInfo {
        code: "AU1001",
        band: "lexical",
        title: "invalid lexical input",
    },
    DiagnosticCodeInfo {
        code: "AU1002",
        band: "lexical",
        title: "invalid f-string delimiter",
    },
    DiagnosticCodeInfo {
        code: "AU1101",
        band: "parse",
        title: "invalid syntax",
    },
    DiagnosticCodeInfo {
        code: "AU1230",
        band: "lint",
        title: "invalid lint settings",
    },
    DiagnosticCodeInfo {
        code: "AU1231",
        band: "parse",
        title: "invalid REPL input",
    },
    DiagnosticCodeInfo {
        code: "AU2001",
        band: "names/types",
        title: "name resolution",
    },
    DiagnosticCodeInfo {
        code: "AU2002",
        band: "names/types",
        title: "type mismatch",
    },
    DiagnosticCodeInfo {
        code: "AU2003",
        band: "names/types",
        title: "unsupported operator",
    },
    DiagnosticCodeInfo {
        code: "AU2004",
        band: "names/types",
        title: "argument binding",
    },
    DiagnosticCodeInfo {
        code: "AU2005",
        band: "names/types",
        title: "migration guidance",
    },
    DiagnosticCodeInfo {
        code: "AU2006",
        band: "names/types",
        title: "builtin handle method collision",
    },
    DiagnosticCodeInfo {
        code: "AU2007",
        band: "names/types",
        title: "builtin function redefinition",
    },
    DiagnosticCodeInfo {
        code: "AU2008",
        band: "names/types",
        title: "equality unavailable",
    },
    DiagnosticCodeInfo {
        code: "AU2010",
        band: "names/types",
        title: "union member or context",
    },
    DiagnosticCodeInfo {
        code: "AU2011",
        band: "names/types",
        title: "ambiguous union injection",
    },
    DiagnosticCodeInfo {
        code: "AU2012",
        band: "names/types",
        title: "cyclic type alias",
    },
    DiagnosticCodeInfo {
        code: "AU2013",
        band: "names/types",
        title: "union pattern coverage",
    },
    DiagnosticCodeInfo {
        code: "AU2014",
        band: "names/types",
        title: "invalidated narrowing",
    },
    DiagnosticCodeInfo {
        code: "AU2015",
        band: "names/types",
        title: "callable contract mismatch",
    },
    DiagnosticCodeInfo {
        code: "AU2016",
        band: "names/types",
        title: "initializer declaration",
    },
    DiagnosticCodeInfo {
        code: "AU2017",
        band: "names/types",
        title: "context manager protocol",
    },
    DiagnosticCodeInfo {
        code: "AU2018",
        band: "names/types",
        title: "unused result",
    },
    DiagnosticCodeInfo {
        code: "AU2019",
        band: "names/types",
        title: "task group outside `with`",
    },
    DiagnosticCodeInfo {
        code: "AU2040",
        band: "names/types",
        title: "invalid class pattern",
    },
    DiagnosticCodeInfo {
        code: "AU2041",
        band: "names/types",
        title: "invalid rest pattern or target",
    },
    DiagnosticCodeInfo {
        code: "AU2042",
        band: "names/types",
        title: "invalid docstring or documentation limit",
    },
    DiagnosticCodeInfo {
        code: "AU2043",
        band: "names/types",
        title: "invalid Display implementation",
    },
    DiagnosticCodeInfo {
        code: "AU2044",
        band: "names/types",
        title: "invalid property declaration",
    },
    DiagnosticCodeInfo {
        code: "AU2045",
        band: "names/types",
        title: "invalid property use",
    },
    DiagnosticCodeInfo {
        code: "AU2046",
        band: "names/types",
        title: "invalid derived implementation",
    },
    DiagnosticCodeInfo {
        code: "AU2047",
        band: "names/types",
        title: "invalid decorator",
    },
    DiagnosticCodeInfo {
        code: "AU2048",
        band: "names/types",
        title: "invalid contract clause",
    },
    DiagnosticCodeInfo {
        code: "AU2049",
        band: "names/types",
        title: "invalid generator",
    },
    DiagnosticCodeInfo {
        code: "AU2050",
        band: "names/types",
        title: "invalid trait object type",
    },
    DiagnosticCodeInfo {
        code: "AU2051",
        band: "names/types",
        title: "invalid trait object use",
    },
    DiagnosticCodeInfo {
        code: "AU2052",
        band: "names/types",
        title: "not available in a freestanding build",
    },
    DiagnosticCodeInfo {
        code: "AU2060",
        band: "names/types",
        title: "unknown delegation field",
    },
    DiagnosticCodeInfo {
        code: "AU2061",
        band: "names/types",
        title: "unsatisfied delegation trait",
    },
    DiagnosticCodeInfo {
        code: "AU2062",
        band: "names/types",
        title: "duplicate trait delegation",
    },
    DiagnosticCodeInfo {
        code: "AU2063",
        band: "names/types",
        title: "delegation to a view field",
    },
    DiagnosticCodeInfo {
        code: "AU2064",
        band: "names/types",
        title: "invalid property setter",
    },
    DiagnosticCodeInfo {
        code: "AU2065",
        band: "names/types",
        title: "invalid drop hook declaration",
    },
    DiagnosticCodeInfo {
        code: "AU2066",
        band: "names/types",
        title: "explicit drop hook reference",
    },
    DiagnosticCodeInfo {
        code: "AU2070",
        band: "names/types",
        title: "invalid build configuration",
    },
    DiagnosticCodeInfo {
        code: "AU2071",
        band: "names/types",
        title: "invalid compile-time condition",
    },
    DiagnosticCodeInfo {
        code: "AU2080",
        band: "names/types",
        title: "invalid static storage initializer",
    },
    DiagnosticCodeInfo {
        code: "AU2081",
        band: "names/types",
        title: "invalid fixed array type",
    },
    DiagnosticCodeInfo {
        code: "AU2082",
        band: "names/types",
        title: "invalid fixed array initializer",
    },
    DiagnosticCodeInfo {
        code: "AU2083",
        band: "names/types",
        title: "invalid raw pointer operation",
    },
    DiagnosticCodeInfo {
        code: "AU2084",
        band: "names/types",
        title: "raw pointer requires FFI permission",
    },
    DiagnosticCodeInfo {
        code: "AU2085",
        band: "names/types",
        title: "invalid C layout declaration",
    },
    DiagnosticCodeInfo {
        code: "AU2086",
        band: "names/types",
        title: "invalid C layout query",
    },
    DiagnosticCodeInfo {
        code: "AU2087",
        band: "names/types",
        title: "invalid atomic ordering",
    },
    DiagnosticCodeInfo {
        code: "AU2088",
        band: "names/types",
        title: "invalid rotation count type",
    },
    DiagnosticCodeInfo {
        code: "AU2090",
        band: "names/types",
        title: "assembly requires a freestanding target",
    },
    DiagnosticCodeInfo {
        code: "AU2091",
        band: "names/types",
        title: "invalid assembly operand type",
    },
    DiagnosticCodeInfo {
        code: "AU2092",
        band: "names/types",
        title: "invalid assembly register or clobber",
    },
    DiagnosticCodeInfo {
        code: "AU2093",
        band: "names/types",
        title: "invalid assembly syntax or option",
    },
    DiagnosticCodeInfo {
        code: "AU2094",
        band: "names/types",
        title: "machine attributes in a hosted build",
    },
    DiagnosticCodeInfo {
        code: "AU2095",
        band: "names/types",
        title: "invalid machine attribute or declaration",
    },
    DiagnosticCodeInfo {
        code: "AU2096",
        band: "names/types",
        title: "invalid interrupt target or call",
    },
    DiagnosticCodeInfo {
        code: "AU2097",
        band: "names/types",
        title: "hardware operation unavailable on this target",
    },
    DiagnosticCodeInfo {
        code: "AU2098",
        band: "names/types",
        title: "program cannot be built as a C library",
    },
    DiagnosticCodeInfo {
        code: "AU2110",
        band: "names/types",
        title: "invalid benchmark function signature",
    },
    DiagnosticCodeInfo {
        code: "AU2111",
        band: "names/types",
        title: "benchmark source has an application entry",
    },
    DiagnosticCodeInfo {
        code: "AU2112",
        band: "names/types",
        title: "invalid test coverage option",
    },
    DiagnosticCodeInfo {
        code: "AU2116",
        band: "names/types",
        title: "invalid package formatter settings",
    },
    DiagnosticCodeInfo {
        code: "AU2150",
        band: "names/types",
        title: "invalid proof status marker",
    },
    DiagnosticCodeInfo {
        code: "AU2151",
        band: "names/types",
        title: "invalid verify section in Aura.toml",
    },
    DiagnosticCodeInfo {
        code: "AU2152",
        band: "names/types",
        title: "invalid sandbox limits",
    },
    DiagnosticCodeInfo {
        code: "AU2160",
        band: "names/types",
        title: "refinement not allowed here",
    },
    DiagnosticCodeInfo {
        code: "AU2161",
        band: "names/types",
        title: "tensor shape type not allowed here",
    },
    DiagnosticCodeInfo {
        code: "AU2162",
        band: "names/types",
        title: "bad axis in a tensor shape type",
    },
    DiagnosticCodeInfo {
        code: "AU2156",
        band: "names/types",
        title: "invalid `@allow` line",
    },
    DiagnosticCodeInfo {
        code: "AU2157",
        band: "names/types",
        title: "misplaced `example` clause",
    },
    DiagnosticCodeInfo {
        code: "AU2200",
        band: "lint",
        title: "unused import",
    },
    DiagnosticCodeInfo {
        code: "AU2201",
        band: "lint",
        title: "unreachable statement",
    },
    DiagnosticCodeInfo {
        code: "AU2230",
        band: "names/types",
        title: "compare function result",
    },
    DiagnosticCodeInfo {
        code: "AU2231",
        band: "names/types",
        title: "sort key and compare together",
    },
    DiagnosticCodeInfo {
        code: "AU2232",
        band: "names/types",
        title: "generator expression form",
    },
    DiagnosticCodeInfo {
        code: "AU2233",
        band: "names/types",
        title: "run-time format specification value",
    },
    DiagnosticCodeInfo {
        code: "AU2271",
        band: "lint",
        title: "unused private function",
    },
    DiagnosticCodeInfo {
        code: "AU2272",
        band: "lint",
        title: "unused parameter",
    },
    DiagnosticCodeInfo {
        code: "AU2274",
        band: "lint",
        title: "comparison with a bool literal",
    },
    DiagnosticCodeInfo {
        code: "AU2275",
        band: "lint",
        title: "constant condition",
    },
    DiagnosticCodeInfo {
        code: "AU2276",
        band: "lint",
        title: "self-assignment",
    },
    DiagnosticCodeInfo {
        code: "AU2277",
        band: "lint",
        title: "f-string with nothing to interpolate",
    },
    DiagnosticCodeInfo {
        code: "AU2278",
        band: "lint",
        title: "redundant pass",
    },
    DiagnosticCodeInfo {
        code: "AU2279",
        band: "lint",
        title: "name breaks the naming style",
    },
    DiagnosticCodeInfo {
        code: "AU2280",
        band: "lint",
        title: "todo stub left in the code",
    },
    DiagnosticCodeInfo {
        code: "AU2250",
        band: "names/types",
        title: "`Eq` implementation replaces `eq`",
    },
    DiagnosticCodeInfo {
        code: "AU2999",
        band: "names/types",
        title: "general compile-time rejection",
    },
    DiagnosticCodeInfo {
        code: "AU3001",
        band: "ownership",
        title: "moved value",
    },
    DiagnosticCodeInfo {
        code: "AU3002",
        band: "ownership",
        title: "borrow violation",
    },
    DiagnosticCodeInfo {
        code: "AU3003",
        band: "ownership",
        title: "mutability violation",
    },
    DiagnosticCodeInfo {
        code: "AU3004",
        band: "ownership",
        title: "ownership mode",
    },
    DiagnosticCodeInfo {
        code: "AU3005",
        band: "ownership",
        title: "non-copy indexed read",
    },
    DiagnosticCodeInfo {
        code: "AU3006",
        band: "ownership",
        title: "non-copy indexed compound assignment",
    },
    DiagnosticCodeInfo {
        code: "AU3007",
        band: "ownership",
        title: "non-cloneable state duplication",
    },
    DiagnosticCodeInfo {
        code: "AU3008",
        band: "ownership",
        title: "non-Transfer task or queue boundary",
    },
    DiagnosticCodeInfo {
        code: "AU3009",
        band: "ownership",
        title: "single-consumer task-result duplication",
    },
    DiagnosticCodeInfo {
        code: "AU3010",
        band: "ownership",
        title: "view escape or returned-origin violation",
    },
    DiagnosticCodeInfo {
        code: "AU3011",
        band: "ownership",
        title: "collection mutation under a live element view",
    },
    DiagnosticCodeInfo {
        code: "AU3012",
        band: "ownership",
        title: "definite initialization",
    },
    DiagnosticCodeInfo {
        code: "AU3020",
        band: "ownership",
        title: "partial move from a class with a drop hook",
    },
    DiagnosticCodeInfo {
        code: "AU3025",
        band: "ownership",
        title: "required compile-time evaluation",
    },
    DiagnosticCodeInfo {
        code: "AU3026",
        band: "ownership",
        title: "compile-time evaluation trap",
    },
    DiagnosticCodeInfo {
        code: "AU3027",
        band: "ownership",
        title: "compile-time evaluation step limit",
    },
    DiagnosticCodeInfo {
        code: "AU3028",
        band: "ownership",
        title: "compile-time evaluation memory limit",
    },
    DiagnosticCodeInfo {
        code: "AU3030",
        band: "ownership",
        title: "module state access",
    },
    DiagnosticCodeInfo {
        code: "AU3031",
        band: "ownership",
        title: "fixed array would duplicate a non-copy element",
    },
    DiagnosticCodeInfo {
        code: "AU3032",
        band: "ownership",
        title: "place has no writable stable address",
    },
    DiagnosticCodeInfo {
        code: "AU3033",
        band: "ownership",
        title: "borrow of a C bit-field",
    },
    DiagnosticCodeInfo {
        code: "AU3035",
        band: "ownership",
        title: "invalid assembly output destination",
    },
    DiagnosticCodeInfo {
        code: "AU3100",
        band: "ownership",
        title: "unsupported WebAssembly operation or module",
    },
    DiagnosticCodeInfo {
        code: "AU3101",
        band: "ownership",
        title: "invalid WebAssembly entry point or build mode",
    },
    DiagnosticCodeInfo {
        code: "AU4001",
        band: "runtime",
        title: "runtime trap",
    },
    DiagnosticCodeInfo {
        code: "AU4002",
        band: "runtime",
        title: "arithmetic overflow or underflow",
    },
    DiagnosticCodeInfo {
        code: "AU4003",
        band: "runtime",
        title: "bounds or lookup violation",
    },
    DiagnosticCodeInfo {
        code: "AU4004",
        band: "runtime",
        title: "zero divisor",
    },
    DiagnosticCodeInfo {
        code: "AU4005",
        band: "runtime",
        title: "resource or I/O failure",
    },
    DiagnosticCodeInfo {
        code: "AU4006",
        band: "runtime",
        title: "invalid runtime configuration",
    },
    DiagnosticCodeInfo {
        code: "AU4007",
        band: "runtime",
        title: "array shape or reduction violation",
    },
    DiagnosticCodeInfo {
        code: "AU4008",
        band: "runtime",
        title: "collection value not found",
    },
    DiagnosticCodeInfo {
        code: "AU4009",
        band: "runtime",
        title: "contract violated",
    },
    DiagnosticCodeInfo {
        code: "AU4010",
        band: "runtime",
        title: "generator misuse",
    },
    DiagnosticCodeInfo {
        code: "AU4011",
        band: "runtime",
        title: "stopped by a sandbox",
    },
    DiagnosticCodeInfo {
        code: "AU4012",
        band: "runtime",
        title: "time budget used up",
    },
    DiagnosticCodeInfo {
        code: "AU4030",
        band: "runtime",
        title: "module state outside freestanding execution",
    },
    DiagnosticCodeInfo {
        code: "AU4031",
        band: "runtime",
        title: "fixed array index out of bounds",
    },
    DiagnosticCodeInfo {
        code: "AU4032",
        band: "runtime",
        title: "invalid raw pointer value",
    },
    DiagnosticCodeInfo {
        code: "AU4033",
        band: "runtime",
        title: "value exceeds C bit-field width",
    },
    DiagnosticCodeInfo {
        code: "AU4034",
        band: "runtime",
        title: "invalid integer operation argument",
    },
    DiagnosticCodeInfo {
        code: "AU4035",
        band: "verify",
        title: "assembly is outside the verified subset",
    },
    DiagnosticCodeInfo {
        code: "AU4040",
        band: "runtime",
        title: "invalid test coverage counter",
    },
    DiagnosticCodeInfo {
        code: "AU4041",
        band: "runtime",
        title: "test coverage report write failed",
    },
    DiagnosticCodeInfo {
        code: "AU4042",
        band: "runtime",
        title: "test coverage source read failed",
    },
    DiagnosticCodeInfo {
        code: "AU4100",
        band: "names/types",
        title: "invalid blocking foreign declaration",
    },
    DiagnosticCodeInfo {
        code: "AU4110",
        band: "runtime",
        title: "WebAssembly toolchain or linker failure",
    },
    DiagnosticCodeInfo {
        code: "AU5001",
        band: "lint",
        title: "unused local binding",
    },
    DiagnosticCodeInfo {
        code: "AU5101",
        band: "verify",
        title: "check not proved",
    },
    DiagnosticCodeInfo {
        code: "AU5102",
        band: "verify",
        title: "solver could not decide",
    },
    DiagnosticCodeInfo {
        code: "AU5103",
        band: "verify",
        title: "solver unavailable",
    },
    DiagnosticCodeInfo {
        code: "AU5104",
        band: "verify",
        title: "check outside the verified subset",
    },
    DiagnosticCodeInfo {
        code: "AU5120",
        band: "verify",
        title: "contract can never hold",
    },
    DiagnosticCodeInfo {
        code: "AU5122",
        band: "verify",
        title: "function marked @verified has unproved checks",
    },
    DiagnosticCodeInfo {
        code: "AU5123",
        band: "verify",
        title: "solvers disagree",
    },
    DiagnosticCodeInfo {
        code: "AU5150",
        band: "verify",
        title: "todo stub",
    },
    DiagnosticCodeInfo {
        code: "AU5151",
        band: "verify",
        title: "verification stopped the build",
    },
    DiagnosticCodeInfo {
        code: "AU5152",
        band: "verify",
        title: "no solver: built-in engine only",
    },
    DiagnosticCodeInfo {
        code: "AU5153",
        band: "verify",
        title: "verification skipped",
    },
    DiagnosticCodeInfo {
        code: "AU5154",
        band: "verify",
        title: "program not verified",
    },
    DiagnosticCodeInfo {
        code: "AU5165",
        band: "verify",
        title: "proof depends on solver luck",
    },
    DiagnosticCodeInfo {
        code: "AU5170",
        band: "verify",
        title: "public function without a contract",
    },
    DiagnosticCodeInfo {
        code: "AU5171",
        band: "verify",
        title: "ensures says nothing about the result",
    },
    DiagnosticCodeInfo {
        code: "AU5172",
        band: "verify",
        title: "ensures holds with the body erased",
    },
    DiagnosticCodeInfo {
        code: "AU5173",
        band: "verify",
        title: "requires that no check needs",
    },
    DiagnosticCodeInfo {
        code: "AU5174",
        band: "verify",
        title: "example contradicts the contract",
    },
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LabeledSpan {
    pub span: Span,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticEdit {
    pub start: Span,
    pub end: Span,
    pub replacement: String,
    pub applicability: String,
}

const MAX_ASSERTION_OPERAND_BYTES: usize = 4_096;
const ASSERTION_OPERAND_TRUNCATION_SUFFIX: &str = "... (truncated)";

/// One value captured while evaluating an introspected assertion condition.
///
/// `value` is the value's ordinary Aura `str()` rendering, bounded for both
/// human and structured diagnostics. The raw identifier serializes as the
/// public JSON field `type`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AssertionOperand {
    pub label: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub value: String,
    pub truncated: bool,
}

impl AssertionOperand {
    /// Builds an assertion operand whose rendered value occupies at most
    /// 4,096 UTF-8 bytes. Truncated values always end with the fixed
    /// `... (truncated)` suffix, and the retained prefix ends on a character
    /// boundary.
    pub fn bounded(
        label: impl Into<String>,
        type_name: impl Into<String>,
        rendered_value: impl Into<String>,
    ) -> Self {
        let mut value = rendered_value.into();
        let truncated = value.len() > MAX_ASSERTION_OPERAND_BYTES;
        if truncated {
            let mut prefix_bytes =
                MAX_ASSERTION_OPERAND_BYTES - ASSERTION_OPERAND_TRUNCATION_SUFFIX.len();
            while !value.is_char_boundary(prefix_bytes) {
                prefix_bytes -= 1;
            }
            value.truncate(prefix_bytes);
            value.push_str(ASSERTION_OPERAND_TRUNCATION_SUFFIX);
        }
        Self {
            label: label.into(),
            r#type: type_name.into(),
            value,
            truncated,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeSourceSpan {
    /// Absent only for internal source-only execution. Public structured
    /// diagnostics replace it with their caller-provided fallback path.
    pub path: Option<String>,
    pub start: Span,
    pub end: Span,
}

impl RuntimeSourceSpan {
    pub fn point(path: Option<String>, start: Span) -> Self {
        Self {
            path,
            start,
            end: Span::new(start.line, start.column.saturating_add(1)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeCallFrame {
    pub function: String,
    pub span: RuntimeSourceSpan,
}

/// The calls a rendered call chain shows from each end of a chain that was
/// too deep to keep whole.
const RENDERED_CALLS_PER_END: usize = 8;

/// Joins `frames`, innermost first, into one line. With a `gap` of
/// `(before, omitted)`, the line shows a few calls from each end and counts
/// the rest, the `omitted` calls the trap did not keep among them.
fn render_call_chain(frames: &[RuntimeCallFrame], gap: Option<(usize, usize)>) -> String {
    let render = |frames: &[RuntimeCallFrame]| {
        frames
            .iter()
            .map(|frame| format!("{} at {}", frame.function, frame.span.start))
            .collect::<Vec<_>>()
            .join(" -> ")
    };
    let Some((before, omitted)) = gap else {
        return render(frames);
    };
    let before = before.min(frames.len());
    let (inner, outer) = frames.split_at(before);
    let inner_shown = inner.len().min(RENDERED_CALLS_PER_END);
    let outer_shown = outer.len().min(RENDERED_CALLS_PER_END);
    let hidden = omitted + (inner.len() - inner_shown) + (outer.len() - outer_shown);
    let mut parts = Vec::new();
    if inner_shown > 0 {
        parts.push(render(&inner[..inner_shown]));
    }
    parts.push(format!("... {hidden} more calls ..."));
    if outer_shown > 0 {
        parts.push(render(&outer[outer.len() - outer_shown..]));
    }
    parts.join(" -> ")
}

/// The name prefix of the function that holds a generator's body.
pub const GENERATOR_BODY_PREFIX: &str = "__aura_generator_body_";

/// The call frames a diagnostic shows. A generator body's frame is shown
/// under the generator function's own name, and the frames that only carry
/// the body (its packing closure and `Generator.next` or `close`) are left
/// out, so the chain reads `generator -> caller`.
pub fn visible_call_frames(frames: &[RuntimeCallFrame]) -> Vec<RuntimeCallFrame> {
    let mut visible = Vec::with_capacity(frames.len());
    let mut after_body = false;
    for frame in frames {
        let (module, name) = match frame.function.rsplit_once("::") {
            Some((module, name)) => (Some(module), name),
            None => (None, frame.function.as_str()),
        };
        if let Some(generator) = name.strip_prefix(GENERATOR_BODY_PREFIX) {
            let generator = generator_copy_original(generator).unwrap_or(generator);
            let function = match module {
                Some(module) => format!("{module}::{generator}"),
                None => generator.to_string(),
            };
            visible.push(RuntimeCallFrame {
                function,
                span: frame.span.clone(),
            });
            after_body = true;
            continue;
        }
        // A simple generator's frame advances under the generator's name,
        // and a fast iterator's advance method as its `next`.
        if let Some(advance) = name.strip_suffix(".__aura_advance") {
            let shown = match advance.strip_prefix("__aura_frame_") {
                Some(generator) => generator_copy_original(generator)
                    .unwrap_or(generator)
                    .to_string(),
                None => format!("Iterator for {advance}.next"),
            };
            visible.push(RuntimeCallFrame {
                function: match module {
                    Some(module) => format!("{module}::{shown}"),
                    None => shown,
                },
                span: frame.span.clone(),
            });
            after_body = false;
            continue;
        }
        if after_body
            && (name.starts_with("__lambda_")
                || frame.function.starts_with("Iterator for iter.Generator.")
                || frame.function.starts_with("iter::Generator."))
        {
            continue;
        }
        after_body = false;
        // The constant that holds what a decorated function's decorators
        // returned shows under the function's name (ADR-0223).
        if let Some(decorated) = name.strip_prefix("__aura_decorated_slot_") {
            visible.push(RuntimeCallFrame {
                function: match module {
                    Some(module) => format!("{module}::{decorated}"),
                    None => decorated.to_string(),
                },
                span: frame.span.clone(),
            });
            continue;
        }
        visible.push(frame.clone());
    }
    for frame in &mut visible {
        let (module, name) = match frame.function.rsplit_once("::") {
            Some((module, name)) => (Some(module), name),
            None => (None, frame.function.as_str()),
        };
        if let Some(original) = generator_copy_original(name) {
            frame.function = match module {
                Some(module) => format!("{module}::{original}"),
                None => original.to_string(),
            };
        }
    }
    visible
}

/// The name prefix of a copy of a function that takes a generator's
/// arguments in place of the generator.
pub const GENERATOR_COPY_PREFIX: &str = "__aura_with_";

/// The function a generator copy was made from: `__aura_with_total__0_upto`
/// is a copy of `total` whose parameter 0 calls `upto`. The copy's name
/// ends in one `__<position>_<generator>` part per replaced parameter.
pub fn generator_copy_original(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(GENERATOR_COPY_PREFIX)?;
    let bytes = rest.as_bytes();
    (1..rest.len()).find_map(|at| {
        let digits = bytes[at..]
            .strip_prefix(b"__")?
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        (digits > 0 && bytes.get(at + 2 + digits) == Some(&b'_')).then(|| &rest[..at])
    })
}

/// A loop can run a generator's body in place, so a trap there has no frame
/// of the generator's own. Such code has generated spans; when the trap's
/// line belongs to a module-level `def` other than the innermost frame's
/// function, the chain shows that function first, as if it had a frame.
pub fn name_inlined_generator(frames: &mut Vec<RuntimeCallFrame>, trap: Span, source: &str) {
    if trap.column < GENERATED_COLUMN_STRIDE {
        return;
    }
    let Some(innermost) = frames.first() else {
        return;
    };
    let lines = source.lines().take(trap.line).collect::<Vec<_>>();
    let Some((index, name)) = lines.iter().enumerate().rev().find_map(|(index, line)| {
        let rest = line.strip_prefix("def ")?;
        let end = rest.find(['(', '['])?;
        Some((index, rest[..end].trim().to_string()))
    }) else {
        return;
    };
    let (module, shown) = match innermost.function.rsplit_once("::") {
        Some((module, shown)) => (Some(module), shown),
        None => (None, innermost.function.as_str()),
    };
    let declared = Span::new(index + 1, 1);
    if shown == name || innermost.span.start.line == declared.line {
        return;
    }
    let function = match module {
        Some(module) => format!("{module}::{name}"),
        None => name,
    };
    let path = innermost.span.path.clone();
    frames.insert(
        0,
        RuntimeCallFrame {
            function,
            span: RuntimeSourceSpan::point(path, declared),
        },
    );
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeTaskFrame {
    pub task_function: String,
    pub task_entry_span: RuntimeSourceSpan,
    pub parent_function: String,
    pub spawn_span: RuntimeSourceSpan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredSpan {
    pub path: String,
    pub start: Span,
    pub end: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredEdit {
    pub path: String,
    pub start: Span,
    pub end: Span,
    pub replacement: String,
    pub applicability: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredRuntimeCallFrame {
    pub function: String,
    pub span: StructuredRuntimeSourceSpan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredRuntimeTaskFrame {
    pub task_function: String,
    pub task_entry_span: StructuredRuntimeSourceSpan,
    pub parent_function: String,
    pub spawn_span: StructuredRuntimeSourceSpan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredRuntimeSourceSpan {
    pub path: String,
    pub start: Span,
    pub end: Span,
}

impl RuntimeSourceSpan {
    fn structured(&self, fallback_path: &str) -> StructuredRuntimeSourceSpan {
        StructuredRuntimeSourceSpan {
            path: self
                .path
                .clone()
                .unwrap_or_else(|| fallback_path.to_string()),
            start: self.start,
            end: self.end,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StructuredDiagnostic {
    pub code: String,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub primary_span: Option<StructuredSpan>,
    pub secondary_spans: Vec<StructuredSpan>,
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assertion_operands: Vec<AssertionOperand>,
    pub help: Vec<String>,
    pub edits: Vec<StructuredEdit>,
    #[serde(default)]
    pub call_frames: Vec<StructuredRuntimeCallFrame>,
    /// The calls left out between the innermost and the outermost calls of
    /// `call_frames`. Present only for a call chain too deep to list.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub call_frames_omitted: usize,
    #[serde(default)]
    pub task_ancestry: Vec<StructuredRuntimeTaskFrame>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl Span {
    fn push_json(&self, out: &mut String) {
        let mut object = json_text::ObjectWriter::new(out);
        json_text::push_number(object.field("line"), self.line);
        json_text::push_number(object.field("column"), self.column);
        object.finish();
    }
}

impl DiagnosticSeverity {
    /// The word a rendered diagnostic starts with: `error`, `warning`, ...
    pub fn json_name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Information => "information",
            Self::Hint => "hint",
        }
    }
}

impl StructuredSpan {
    fn push_json(&self, out: &mut String) {
        let mut object = json_text::ObjectWriter::new(out);
        json_text::push_string(object.field("path"), &self.path);
        self.start.push_json(object.field("start"));
        self.end.push_json(object.field("end"));
        if let Some(label) = &self.label {
            json_text::push_string(object.field("label"), label);
        }
        object.finish();
    }
}

impl StructuredRuntimeSourceSpan {
    fn push_json(&self, out: &mut String) {
        let mut object = json_text::ObjectWriter::new(out);
        json_text::push_string(object.field("path"), &self.path);
        self.start.push_json(object.field("start"));
        self.end.push_json(object.field("end"));
        object.finish();
    }
}

impl StructuredDiagnostic {
    /// The compact JSON form of this record, identical to `serde_json`'s.
    ///
    /// The native runtime sends this record to `aura run` without linking
    /// `serde_json`.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut object = json_text::ObjectWriter::new(&mut out);
        json_text::push_string(object.field("code"), &self.code);
        json_text::push_string(object.field("severity"), self.severity.json_name());
        json_text::push_string(object.field("message"), &self.message);
        match &self.primary_span {
            Some(span) => span.push_json(object.field("primary_span")),
            None => object.field("primary_span").push_str("null"),
        }
        json_text::push_array(
            object.field("secondary_spans"),
            &self.secondary_spans,
            |out, span| span.push_json(out),
        );
        json_text::push_array(object.field("notes"), &self.notes, |out, note| {
            json_text::push_string(out, note)
        });
        if !self.assertion_operands.is_empty() {
            json_text::push_array(
                object.field("assertion_operands"),
                &self.assertion_operands,
                |out, operand| {
                    let mut item = json_text::ObjectWriter::new(out);
                    json_text::push_string(item.field("label"), &operand.label);
                    json_text::push_string(item.field("type"), &operand.r#type);
                    json_text::push_string(item.field("value"), &operand.value);
                    json_text::push_bool(item.field("truncated"), operand.truncated);
                    item.finish();
                },
            );
        }
        json_text::push_array(object.field("help"), &self.help, |out, help| {
            json_text::push_string(out, help)
        });
        json_text::push_array(object.field("edits"), &self.edits, |out, edit| {
            let mut item = json_text::ObjectWriter::new(out);
            json_text::push_string(item.field("path"), &edit.path);
            edit.start.push_json(item.field("start"));
            edit.end.push_json(item.field("end"));
            json_text::push_string(item.field("replacement"), &edit.replacement);
            json_text::push_string(item.field("applicability"), &edit.applicability);
            item.finish();
        });
        json_text::push_array(
            object.field("call_frames"),
            &self.call_frames,
            |out, frame| {
                let mut item = json_text::ObjectWriter::new(out);
                json_text::push_string(item.field("function"), &frame.function);
                frame.span.push_json(item.field("span"));
                item.finish();
            },
        );
        if self.call_frames_omitted > 0 {
            object
                .field("call_frames_omitted")
                .push_str(&self.call_frames_omitted.to_string());
        }
        json_text::push_array(
            object.field("task_ancestry"),
            &self.task_ancestry,
            |out, frame| {
                let mut item = json_text::ObjectWriter::new(out);
                json_text::push_string(item.field("task_function"), &frame.task_function);
                frame
                    .task_entry_span
                    .push_json(item.field("task_entry_span"));
                json_text::push_string(item.field("parent_function"), &frame.parent_function);
                frame.spawn_span.push_json(item.field("spawn_span"));
                item.finish();
            },
        );
        object.finish();
        out
    }
}

impl Diagnostic {
    pub fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        let code = stable_code_for_message(&message).to_string();
        Self {
            code,
            severity: DiagnosticSeverity::Error,
            message,
            span: None,
            details: Box::new(DiagnosticDetails {
                secondary_spans: Vec::new(),
                notes: Vec::new(),
                assertion_operands: Vec::new(),
                help: Vec::new(),
                edits: Vec::new(),
                pending_fix: None,
                call_frames: Vec::new(),
                omitted_call_frames: None,
                task_ancestry: Vec::new(),
                render_path: None,
                render_source: None,
                partial_stdout: None,
                runtime_frames_captured: false,
                compile_time_capacity: false,
            }),
        }
    }

    pub fn at(span: Span, message: impl Into<String>) -> Self {
        let mut diagnostic = Self::new(message);
        diagnostic.span = Some(span);
        diagnostic
    }

    pub fn coded(code: impl Into<String>, message: impl Into<String>) -> Self {
        let mut diagnostic = Self::new(message);
        diagnostic.code = code.into();
        debug_assert!(
            DIAGNOSTIC_CODE_REGISTRY
                .iter()
                .any(|entry| entry.code == diagnostic.code),
            "diagnostic code `{}` is not in the append-only registry",
            diagnostic.code
        );
        diagnostic
    }

    pub fn coded_at(code: impl Into<String>, span: Span, message: impl Into<String>) -> Self {
        let mut diagnostic = Self::coded(code, message);
        diagnostic.span = Some(span);
        diagnostic
    }

    /// Internal control flow for speculative checking. AU2999 also covers
    /// legacy unsupported typing cases, so its public code alone cannot say
    /// whether another candidate may safely be tried.
    pub fn capacity_at(span: Span, message: impl Into<String>) -> Self {
        let mut diagnostic = Self::coded_at("AU2999", span, message);
        diagnostic.details.compile_time_capacity = true;
        diagnostic
    }

    pub fn is_compile_time_capacity(&self) -> bool {
        self.details.compile_time_capacity
    }

    /// Normalize a diagnostic at the runtime boundary. Legacy runtime helpers
    /// still use message-classified constructors in places; once execution has
    /// begun, no lexical, parse, type, or ownership code may leak through that
    /// compatibility path. Precise explicit AU40xx codes are preserved.
    pub fn into_runtime_trap(mut self) -> Self {
        if !self.code.starts_with("AU4") {
            self.code = "AU4001".to_string();
        }
        self
    }

    pub fn with_secondary(mut self, span: Span, label: impl Into<String>) -> Self {
        self.secondary_spans.push(LabeledSpan {
            span,
            label: label.into(),
        });
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_assertion_operand(
        mut self,
        label: impl Into<String>,
        type_name: impl Into<String>,
        rendered_value: impl Into<String>,
    ) -> Self {
        self.assertion_operands
            .push(AssertionOperand::bounded(label, type_name, rendered_value));
        self
    }

    pub fn with_severity(mut self, severity: DiagnosticSeverity) -> Self {
        self.severity = severity;
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help.push(help.into());
        self
    }

    pub fn with_pending_fix(mut self, fix: PendingFix) -> Self {
        self.pending_fix = Some(fix);
        self
    }

    pub fn with_edit(mut self, start: Span, end: Span, replacement: impl Into<String>) -> Self {
        self.edits.push(DiagnosticEdit {
            start,
            end,
            replacement: replacement.into(),
            applicability: "machine-applicable".to_string(),
        });
        self
    }

    /// Snapshots Aura runtime frames exactly once. Empty vectors are a valid
    /// completed snapshot, so callers must use the private marker rather than
    /// emptiness to decide whether propagation has already captured state.
    pub fn capture_runtime_frames_once(
        &mut self,
        call_frames: Vec<RuntimeCallFrame>,
        task_ancestry: Vec<RuntimeTaskFrame>,
    ) -> bool {
        if self.details.runtime_frames_captured {
            return false;
        }
        self.call_frames = call_frames;
        self.task_ancestry = task_ancestry;
        self.details.runtime_frames_captured = true;
        true
    }

    /// Records that `omitted` calls were left out of `call_frames` after
    /// its first `before` entries, because the call chain was too deep to
    /// keep whole.
    pub fn set_omitted_call_frames(&mut self, before: usize, omitted: usize) {
        self.details.omitted_call_frames = (omitted > 0).then_some((before, omitted));
    }

    pub fn structured(&self, path: &str) -> StructuredDiagnostic {
        let path = match self.trap_module_path(path) {
            Some(frame_path) => display_source_path(frame_path),
            None => self.render_path.as_deref().unwrap_or(path).to_string(),
        };
        StructuredDiagnostic {
            code: self.code.clone(),
            severity: self.severity,
            message: self.message.clone(),
            primary_span: self.span.map(Span::written).map(|span| StructuredSpan {
                path: path.clone(),
                start: span,
                end: Span::new(span.line, span.column.saturating_add(1)),
                label: None,
            }),
            secondary_spans: self
                .secondary_spans
                .iter()
                .map(|secondary| StructuredSpan {
                    path: path.clone(),
                    start: secondary.span,
                    end: Span::new(secondary.span.line, secondary.span.column.saturating_add(1)),
                    label: Some(secondary.label.clone()),
                })
                .collect(),
            notes: self.notes.clone(),
            assertion_operands: self.assertion_operands.clone(),
            help: self.help.clone(),
            edits: self
                .edits
                .iter()
                .map(|edit| StructuredEdit {
                    path: path.clone(),
                    start: edit.start,
                    end: edit.end,
                    replacement: edit.replacement.clone(),
                    applicability: edit.applicability.clone(),
                })
                .collect(),
            call_frames_omitted: self.omitted_call_frames.map_or(0, |(_, omitted)| omitted),
            call_frames: visible_call_frames(&self.call_frames)
                .into_iter()
                .map(|frame| StructuredRuntimeCallFrame {
                    function: frame.function.clone(),
                    span: frame.span.structured(&path),
                })
                .collect(),
            task_ancestry: self
                .task_ancestry
                .iter()
                .map(|frame| StructuredRuntimeTaskFrame {
                    task_function: frame.task_function.clone(),
                    task_entry_span: frame.task_entry_span.structured(&path),
                    parent_function: frame.parent_function.clone(),
                    spawn_span: frame.spawn_span.structured(&path),
                })
                .collect(),
        }
    }

    pub fn with_render_context(
        mut self,
        path: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        self.render_path = Some(path.into());
        self.render_source = Some(source.into());
        self
    }

    pub fn with_partial_stdout(mut self, stdout: impl Into<String>) -> Self {
        self.partial_stdout = Some(stdout.into());
        self
    }

    pub fn partial_stdout(&self) -> Option<&str> {
        self.partial_stdout.as_deref()
    }

    /// The gap of a shortened call chain, counted in the frames a
    /// diagnostic shows.
    fn shown_call_chain_gap(&self) -> Option<(usize, usize)> {
        let (before, omitted) = self.omitted_call_frames?;
        let before = before.min(self.call_frames.len());
        Some((
            visible_call_frames(&self.call_frames[..before]).len(),
            omitted,
        ))
    }

    /// A runtime trap inside a function from another module carries that
    /// module's file on its innermost Aura frame. Returns that file when it
    /// is not the file the caller is rendering against.
    fn trap_module_path(&self, path: &str) -> Option<&str> {
        if self.render_path.is_some() || self.span.is_none() {
            return None;
        }
        let frame_path = self.call_frames.first()?.span.path.as_deref()?;
        if same_source_file(frame_path, path) {
            return None;
        }
        Some(frame_path)
    }

    pub fn render_with_source(&self, path: &str, source: &str) -> String {
        let trap_module = self.trap_module_path(path).map(|frame_path| {
            (
                display_source_path(frame_path),
                std::fs::read_to_string(frame_path).unwrap_or_default(),
            )
        });
        let (path, source) = match (&self.render_path, &self.render_source, &trap_module) {
            (Some(render_path), Some(render_source), _) => {
                (render_path.as_str(), render_source.as_str())
            }
            (_, _, Some((module_path, module_source))) => {
                (module_path.as_str(), module_source.as_str())
            }
            _ => (path, source),
        };
        let kind = self.severity.json_name();
        let mut rendered = match self.span {
            Some(span) => render_annotated(path, source, span, kind, &self.code, &self.message),
            None => format!("{kind}[{}]: {}\n --> {}", self.code, self.message, path),
        };
        for secondary in &self.secondary_spans {
            rendered.push_str(&format!(
                "\n  = related {}:{}:{}: {}",
                path,
                secondary.span.line,
                secondary.span.written().column,
                secondary.label
            ));
        }
        for note in &self.notes {
            rendered.push_str(&format!("\n  = note: {}", note));
        }
        for operand in &self.assertion_operands {
            rendered.push_str(&format!(
                "\n  = note: {} = {}",
                operand.label, operand.value
            ));
        }
        if !self.call_frames.is_empty() {
            let mut frames = visible_call_frames(&self.call_frames);
            if let Some(span) = self.span {
                name_inlined_generator(&mut frames, span, source);
            }
            let frames = render_call_chain(&frames, self.shown_call_chain_gap());
            rendered.push_str(&format!(
                "\n  = note: Aura call chain (innermost first): {frames}"
            ));
        }
        if let Some(task) = self.task_ancestry.first() {
            rendered.push_str(&format!(
                "\n  = note: Aura task entry: {} at {}",
                task.task_function, task.task_entry_span.start
            ));
            let ancestry = self
                .task_ancestry
                .iter()
                .map(|frame| {
                    format!(
                        "{} spawned from {} at {}",
                        frame.task_function, frame.parent_function, frame.spawn_span.start
                    )
                })
                .collect::<Vec<_>>()
                .join(" -> ");
            rendered.push_str(&format!(
                "\n  = note: Aura task ancestry (youngest first): {ancestry}"
            ));
        }
        for help in &self.help {
            rendered.push_str(&format!("\n  = help: {}", help));
        }
        for edit in &self.edits {
            rendered.push_str(&format!(
                "\n  = fix: replace {}:{}:{}-{}:{} with `{}`",
                path,
                edit.start.line,
                edit.start.column,
                edit.end.line,
                edit.end.column,
                edit.replacement
            ));
        }
        rendered
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(span) = self.span {
            write!(f, "{}: {}", span, self.message)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl Error for Diagnostic {}

pub type Result<T> = std::result::Result<T, Diagnostic>;

/// Stable public diagnostic categories. Existing codes are append-only: new
/// categories receive a new number and existing numbers are never reused.
fn stable_code_for_message(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains("tab character") || lower.contains("invalid escape") {
        "AU1001"
    } else if lower.contains("f-strings must be double-quoted") {
        "AU1002"
    } else if lower.contains("unexpected character") || lower.contains("unterminated string") {
        "AU1001"
    } else if lower.starts_with("expected ")
        || lower.starts_with("unexpected ")
        || lower.contains("parse")
        || lower.contains("syntax")
    {
        "AU1101"
    } else if lower.contains("use of moved") || lower.contains("partially moved") {
        "AU3001"
    } else if lower.contains("borrow") {
        "AU3002"
    } else if lower.contains("immutable") || lower.contains("must be mutable") {
        "AU3003"
    } else if lower.contains("ownership") || lower.contains("declare it as `own") {
        "AU3004"
    } else if (lower.starts_with("integer value `")
        && (lower.contains("does not fit") || lower.contains("cannot be represented exactly")))
        || lower.contains("overflow")
        || lower.contains("underflow")
    {
        "AU4002"
    } else if lower.contains("out of bounds") || lower.contains("outside") {
        "AU4003"
    } else if lower.contains("division by zero") || lower.contains("modulo by zero") {
        "AU4004"
    } else if lower.starts_with("call stack exhausted") {
        "AU4005"
    } else if lower.starts_with("runtime ") || lower.contains("runtime trap") {
        "AU4001"
    } else if lower.starts_with("unknown ") || lower.contains("not found") {
        "AU2001"
    } else if lower.contains("integer `/`") || lower.contains("unsupported operator") {
        "AU2003"
    } else if lower.contains("did you mean")
        || lower.contains("not available yet")
        || lower.contains("arrives in a later aura release")
        || lower.contains("python-style")
    {
        "AU2005"
    } else if lower.contains("type") || lower.contains("expected `") {
        "AU2002"
    } else if lower.contains("argument") || lower.contains("arity") {
        "AU2004"
    } else {
        "AU2999"
    }
}

fn same_source_file(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    // One side may be the caller's relative spelling of the other.
    let (left_path, right_path) = (std::path::Path::new(left), std::path::Path::new(right));
    if (left_path.is_absolute() && right_path.is_relative() && left_path.ends_with(right_path))
        || (right_path.is_absolute() && left_path.is_relative() && right_path.ends_with(left_path))
    {
        return true;
    }
    match (
        crate::host_path::canonicalize(left),
        crate::host_path::canonicalize(right),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Shows a frame's absolute path relative to the working directory when it
/// lies under it, the way users name the files they pass to `aura`.
fn display_source_path(path: &str) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|current| {
            std::path::Path::new(path)
                .strip_prefix(&current)
                .ok()
                .map(|relative| relative.display().to_string())
        })
        .unwrap_or_else(|| path.to_string())
}

fn render_annotated(
    path: &str,
    source: &str,
    span: Span,
    kind: &str,
    code: &str,
    message: &str,
) -> String {
    let span = span.written();
    let location = format!("{}:{}:{}", path, span.line, span.column);
    let Some(line_text) = source.lines().nth(span.line.saturating_sub(1)) else {
        return format!("{kind}[{}]: {}\n --> {}", code, message, location);
    };

    let line_number = span.line.to_string();
    let gutter_width = line_number.len();
    let safe_column = span.column.max(1);
    let caret_padding = " ".repeat(safe_column.saturating_sub(1));

    format!(
        "{kind}[{code}]: {message}\n --> {location}\n{blank:>width$} |\n{line_number:>width$} | {line_text}\n{blank:>width$} | {caret_padding}^",
        blank = "",
        width = gutter_width,
    )
}

#[cfg(test)]
#[path = "diag_tests.rs"]
mod tests;
