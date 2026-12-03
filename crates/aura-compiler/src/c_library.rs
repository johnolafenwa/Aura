//! What `aura build --lib` checks and the C header it writes (ADR-0205).
use crate::diag::Diagnostic;
use crate::mir::{MirFunction, MirModule, MirReceiverKind};
use crate::sema::Type;

/// The diagnostic code of a program that cannot be built as a library.
pub const LIBRARY_ERROR: &str = "AU2098";

/// The library name a build names its service functions after when the
/// command line gives none: the output file's name without its extension
/// and without a leading `lib`, with every other character than a letter,
/// a digit or `_` made `_`.
pub fn default_library_name(output: &std::path::Path) -> String {
    let stem = output
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = match stem.strip_prefix("lib") {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => stem,
    };
    let mut name: String = stem
        .chars()
        .map(|c| match c.is_ascii_alphanumeric() || c == '_' {
            true => c,
            false => '_',
        })
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name.insert(0, '_');
    }
    name
}

/// Whether `name` is a C identifier.
fn is_c_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The problems that keep `module` from being built as the library `name`.
pub fn check_library(module: &MirModule, name: &str) -> Vec<Diagnostic> {
    let mut problems = Vec::new();
    if !is_c_identifier(name) {
        problems.push(
            Diagnostic::coded(
                LIBRARY_ERROR,
                format!("library name `{name}` is not a C identifier"),
            )
            .with_help("pass `--name` with letters, digits and `_`, starting with a letter or `_`"),
        );
    }
    if module.foreign_link.exports.is_empty() {
        problems.push(
            Diagnostic::coded(
                LIBRARY_ERROR,
                "a library needs at least one `export \"C\" def` function",
            )
            .with_help(
                "C code calls a library's exported functions; mark each with `export \"C\"`",
            ),
        );
    }
    if let Some(script) = &module.top_level {
        problems.push(
            Diagnostic::coded_at(
                LIBRARY_ERROR,
                script.span,
                "a library cannot run top-level statements",
            )
            .with_help("a library has no program to run them in; move them into a function, or into `main`, which a library build leaves out of its exports"),
        );
    }
    let service = crate::native_codegen::library_service_symbols(name);
    let mut seen = std::collections::HashSet::new();
    for export in &module.foreign_link.exports {
        if !seen.insert(export.symbol.as_str()) {
            problems.push(Diagnostic::coded(
                LIBRARY_ERROR,
                format!(
                    "two functions are exported as `{}`; a library defines a C symbol once",
                    export.symbol
                ),
            ));
        }
        if service.contains(&export.symbol) {
            problems.push(
                Diagnostic::coded(
                    LIBRARY_ERROR,
                    format!(
                        "exported function `{}` has the name of the library's own `{}`",
                        export.symbol, export.symbol
                    ),
                )
                .with_help("rename the function, or name the library otherwise with `--name`"),
            );
        }
        if export.symbol.starts_with("aura_") {
            problems.push(Diagnostic::coded(
                LIBRARY_ERROR,
                format!(
                    "exported function `{}` begins with `aura_`, which the runtime's own symbols use",
                    export.symbol
                ),
            ));
        }
    }
    problems
}

/// The C type of `ty` passed as `passing`, or `None` when it has none.
fn c_type(ty: &Type, passing: MirReceiverKind, result: bool) -> Option<String> {
    if ty.as_raw_pointer().is_some() {
        return Some(match passing {
            MirReceiverKind::BorrowMut => "void **".to_string(),
            _ => "void *".to_string(),
        });
    }
    let base = match ty {
        Type::Unit => "void",
        Type::Named(name, args) if args.is_empty() => match name.as_str() {
            "bool" => "bool",
            "int8" => "int8_t",
            "int16" => "int16_t",
            "int32" => "int32_t",
            "int64" | "int" => "int64_t",
            "uint8" => "uint8_t",
            "uint16" => "uint16_t",
            "uint32" => "uint32_t",
            "uint64" => "uint64_t",
            "float32" => "float",
            "float64" => "double",
            "str" if result => "char *",
            "str" => "const char *",
            _ => return None,
        },
        _ => return None,
    };
    Some(match passing {
        MirReceiverKind::BorrowMut => format!("{base} *"),
        _ => base.to_string(),
    })
}

/// Words C and C++ reserve, which a parameter name in the header avoids.
const C_KEYWORDS: &[&str] = &[
    "auto",
    "bool",
    "break",
    "case",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "namespace",
    "new",
    "operator",
    "private",
    "protected",
    "public",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "typedef",
    "union",
    "unsigned",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// The declaration of `function` exported as `symbol`.
fn declaration(function: &MirFunction, symbol: &str) -> String {
    let result = c_type(&function.return_type, MirReceiverKind::Value, true)
        .unwrap_or_else(|| "void".to_string());
    let params = function
        .params
        .iter()
        .map(|param| {
            let ty = c_type(&param.ty, param.passing, false).unwrap_or_else(|| "void *".into());
            let name = match C_KEYWORDS.contains(&param.name.as_str()) {
                true => format!("{}_", param.name),
                false => param.name.clone(),
            };
            match ty.ends_with('*') {
                true => format!("{ty}{name}"),
                false => format!("{ty} {name}"),
            }
        })
        .collect::<Vec<_>>();
    let params = match params.is_empty() {
        true => "void".to_string(),
        false => params.join(", "),
    };
    match result.ends_with('*') {
        true => format!("{result}{symbol}({params});"),
        false => format!("{result} {symbol}({params});"),
    }
}

/// The C header of the library `name` built from `module`, from the
/// source file `source_name`. `link_hint` is the line that says how to
/// link it, if any.
pub fn library_header(
    module: &MirModule,
    name: &str,
    source_name: &str,
    link_hint: Option<&str>,
) -> String {
    let guard = format!("{}_H", name.to_ascii_uppercase());
    let mut header = String::new();
    header.push_str(&format!(
        "/* {name}: a C library built by `aura build --lib` from {source_name}.\n"
    ));
    header.push_str(" * Generated; do not edit.\n *\n");
    header.push_str(" * Any thread may call these functions. A call that fails returns a zero\n");
    header.push_str(&format!(
        " * result (NULL for text), and {name}_last_error() then returns why.\n"
    ));
    header.push_str(&format!(
        " * Text a function returns belongs to the caller: free it with {name}_free().\n"
    ));
    if let Some(hint) = link_hint {
        header.push_str(&format!(" *\n * {hint}\n"));
    }
    header.push_str(" */\n");
    header.push_str(&format!("#ifndef {guard}\n#define {guard}\n\n"));
    header.push_str("#include <stdbool.h>\n#include <stdint.h>\n\n");
    header.push_str("#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    header.push_str(&format!(
        "/* Starts the library's runtime ahead of the first call, which otherwise\n * starts it. Returns 0, or 1 when it cannot start; {name}_last_error() says why. */\n"
    ));
    header.push_str(&format!("int {name}_init(void);\n\n"));
    header.push_str(
        "/* Stops the runtime. Later calls fail. Call it before unloading the\n * library, and never while a call runs. */\n",
    );
    header.push_str(&format!("void {name}_shutdown(void);\n\n"));
    header.push_str(
        "/* Why this thread's last call failed, or NULL when it succeeded. The\n * text stays valid until the thread's next call. */\n",
    );
    header.push_str(&format!("const char *{name}_last_error(void);\n\n"));
    header.push_str("/* Frees text a function of this library returned. NULL is ignored. */\n");
    header.push_str(&format!("void {name}_free(char *text);\n\n"));
    for export in &module.foreign_link.exports {
        if let Some(function) = module
            .functions
            .iter()
            .find(|function| function.name == export.function)
        {
            header.push_str(&declaration(function, &export.symbol));
            header.push('\n');
        }
    }
    header.push_str("\n#ifdef __cplusplus\n}\n#endif\n\n");
    header.push_str(&format!("#endif /* {guard} */\n"));
    header
}

#[cfg(test)]
#[path = "c_library_tests.rs"]
mod tests;
