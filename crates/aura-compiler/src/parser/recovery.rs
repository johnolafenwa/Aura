use super::*;
use std::path::Path;

pub(super) struct Recovery {
    errors: Vec<Diagnostic>,
    limit: usize,
}

/// Return a partial module for further diagnostics only. Any error forbids
/// execution, verification and lowering, even if the module is present.
pub fn parse_recovering(source: &str, max_errors: usize) -> (Option<Module>, Vec<Diagnostic>) {
    super::parse_for_path_recovering(source, None, false, max_errors)
}

pub(crate) fn parse_for_path_recovering(
    source: &str,
    mut context: Option<(&mut crate::ModuleLoader, &Path)>,
    declaration_module: bool,
    max_errors: usize,
) -> (Option<Module>, Vec<Diagnostic>) {
    // Run the normal parser first. This includes the guarded entry-point
    // retry, which can turn a provisional syntax error into a valid module.
    let resolver = conditional::Resolver::new(
        context
            .as_mut()
            .map(|(loader, path)| (&mut **loader, *path)),
    );
    let first = match parse_configured(source, declaration_module, Some(resolver)) {
        Ok(module) => return (Some(module), Vec::new()),
        Err(error) => error,
    };
    let limit = max_errors.max(1);
    let (tokens, mut errors) = crate::lexer::lex_recovering(source, limit);
    let mut parser = Parser::new(tokens);
    parser.module_storage = declaration_module || parser.has_explicit_entry();
    parser.source_lines = source.lines().map(str::to_owned).collect();
    parser.recovery = Some(Recovery {
        errors: Vec::new(),
        limit,
    });
    let result = parser.parse_module();
    errors.extend(parser.recovery.take().unwrap().errors);
    let module = match result {
        Ok(_) if errors.is_empty() => return (None, vec![first]),
        Ok(mut module) => {
            refinements::apply_alias_refinements(&mut module);
            let mut resolver = conditional::Resolver::new(context);
            // An invalid condition may prevent projection. Do not check
            // mutually exclusive declarations together in this case.
            if parser
                .select_conditionals(&mut module, &mut resolver, declaration_module)
                .is_ok()
            {
                record_decorator_text(&mut module, source);
                Some(module)
            } else {
                None
            }
        }
        Err(error) => {
            errors.push(error);
            None
        }
    };
    errors.sort_by_key(|error| error.span.map(|s| (s.line, s.column)));
    errors.truncate(limit);
    (module, errors)
}

impl Parser {
    /// Rescan from the beginning of the failed statement. Parsing may have
    /// advanced past a newline or into a suite before discovering the error.
    pub(super) fn synchronize(&mut self, start: usize, error: Diagnostic) -> Result<()> {
        let Some(recovery) = &mut self.recovery else {
            return Err(error);
        };
        if recovery.errors.len() + 1 >= recovery.limit {
            return Err(error);
        }
        recovery.errors.push(error);
        self.index = start;
        let conditional = self.at_simple(&TokenKind::KwIf);
        let mut depth = 0;
        while !self.at_eof() {
            match self.current_kind() {
                TokenKind::Indent => depth += 1,
                TokenKind::Dedent if depth == 0 => break,
                TokenKind::Dedent => depth -= 1,
                TokenKind::Newline => {}
                _ => {
                    self.index += 1;
                    continue;
                }
            }
            self.index += 1;
            if depth == 0
                && !self.at_simple(&TokenKind::Indent)
                && !(conditional
                    && matches!(self.current_kind(), TokenKind::KwElif | TokenKind::KwElse))
            {
                break;
            }
        }
        Ok(())
    }
}

/// Names declared by invalid simple bindings, used to suppress dependent
/// unknown-name errors when checking the retained statements.
pub fn failed_bindings(source: &str, errors: &[Diagnostic]) -> Vec<(Span, String)> {
    let lines = source.lines().collect::<Vec<_>>();
    errors
        .iter()
        .filter_map(|error| {
            let span = error
                .secondary_spans
                .first()
                .map(|s| s.span)
                .or(error.span)?;
            let line = *lines.get(span.line.checked_sub(1)?)?;
            let (target, rhs) = line.split_once('=')?;
            if rhs.starts_with('=') {
                return None;
            }
            let target = target.trim_start();
            let target = target.strip_prefix("mut ").unwrap_or(target).trim_start();
            let name = target.split(':').next()?.trim_end();
            let tokens = lex(name).ok()?;
            if !matches!(
                tokens.as_slice(),
                [
                    Token {
                        kind: TokenKind::Identifier(_),
                        ..
                    },
                    _,
                    _
                ]
            ) {
                return None;
            }
            Some((
                Span::new(span.line, line.len() - target.len() - rhs.len()),
                name.to_owned(),
            ))
        })
        .collect()
}
