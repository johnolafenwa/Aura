//! Recover byte ranges from the public AST's start positions.

use aura_compiler::{
    ast::{Expr, ExprKind, Stmt, TypeRef},
    Span,
};
use std::ops::Range;

struct Token {
    range: Range<usize>,
    closing: Option<usize>,
}

pub(crate) struct Source<'a> {
    text: &'a str,
    lines: Vec<usize>,
    tokens: Vec<Token>,
}

impl<'a> Source<'a> {
    pub(crate) fn new(text: &'a str, inactive_lines: &[Range<usize>]) -> Self {
        let bom = text.len() - text.strip_prefix('\u{feff}').unwrap_or(text).len();
        let lines: Vec<_> = std::iter::once(bom)
            .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        let mut tokens: Vec<Token> = Vec::new();
        let mut delimiters = Vec::new();
        let mut inactive = inactive_lines.iter().peekable();
        let mut cursor = bom;
        while cursor < text.len() {
            if let Some(lines_range) = inactive.peek() {
                if lines
                    .get(lines_range.start)
                    .is_some_and(|start| cursor >= *start)
                {
                    cursor = cursor.max(lines.get(lines_range.end).copied().unwrap_or(text.len()));
                    inactive.next();
                    continue;
                }
            }
            let tail = &text[cursor..];
            let next = tail.chars().next().unwrap();
            if next.is_whitespace() {
                cursor += next.len_utf8();
                continue;
            }
            if next == '#' {
                cursor += tail.find('\n').unwrap_or(tail.len());
                continue;
            }

            let end = cursor + token_length(tail);
            match next {
                '(' | '[' | '{' => delimiters.push(tokens.len()),
                ')' | ']' | '}' => {
                    if let Some(open) = delimiters.pop() {
                        tokens[open].closing = Some(end);
                    }
                }
                _ => {}
            }
            tokens.push(Token {
                range: cursor..end,
                closing: None,
            });
            cursor = end;
        }

        Self {
            text,
            lines,
            tokens,
        }
    }

    pub(crate) fn text(&self) -> &'a str {
        self.text
    }

    pub(crate) fn position(&self, offset: usize) -> (usize, usize) {
        let line = self.lines.partition_point(|start| *start <= offset);
        (line, offset - self.lines[line - 1] + 1)
    }

    fn token_at(&self, span: Span) -> Option<&Token> {
        let line = *self.lines.get(span.line.checked_sub(1)?)?;
        let offset = line.checked_add(span.column.checked_sub(1)?)?;
        (self.position(offset) == (span.line, span.column))
            .then(|| self.next_token(offset))
            .flatten()
            .filter(|token| token.range.start == offset)
    }

    fn next_token(&self, offset: usize) -> Option<&Token> {
        let index = self
            .tokens
            .partition_point(|token| token.range.start < offset);
        self.tokens.get(index)
    }

    pub(crate) fn token(&self, span: Span) -> Option<Range<usize>> {
        Some(self.token_at(span)?.range.clone())
    }

    pub(crate) fn binary_operator(
        &self,
        left: &Expr,
        right: &Expr,
        spelling: &str,
    ) -> Option<Range<usize>> {
        let left = self.expression(left)?;
        let right = self.expression(right)?;
        let token = self.next_token(left.end)?;
        (token.range.end <= right.start && self.text[token.range.clone()] == *spelling)
            .then(|| token.range.clone())
    }

    fn delimited(&self, start: usize, delimiter: u8) -> Option<Range<usize>> {
        let token = self.next_token(start)?;
        (self.text.as_bytes()[token.range.start] == delimiter)
            .then_some(token.range.start..token.closing?)
    }

    fn cast_type_end(&self, ty: &TypeRef) -> Option<usize> {
        let ty = ty.as_trait_object().unwrap_or(ty);
        let (name, arguments) = ty.named_parts()?;
        let mut parts = name.split('.');
        let mut token = self.token_at(ty.span)?;
        if self.text[token.range.clone()] != *parts.next()? {
            return None;
        }
        for part in parts {
            let dot = self.next_token(token.range.end)?;
            if self.text[dot.range.clone()] != *"." {
                return None;
            }
            token = self.next_token(dot.range.end)?;
            if self.text[token.range.clone()] != *part {
                return None;
            }
        }
        if arguments.is_empty() {
            Some(token.range.end)
        } else {
            Some(self.delimited(token.range.end, b'[')?.end)
        }
    }

    pub(crate) fn expression(&self, expr: &Expr) -> Option<Range<usize>> {
        let at = self.token(expr.span)?;
        let written = &self.text[at.clone()];
        let byte_string = written.starts_with("b\"") || written.starts_with("b'");
        match &expr.kind {
            ExprKind::Name(name) => (written == name).then_some(at),
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::DurationNanos(_) => {
                written.as_bytes()[0].is_ascii_digit().then_some(at)
            }
            ExprKind::Bool(value) => {
                (written == if *value { "true" } else { "false" }).then_some(at)
            }
            ExprKind::String(_) | ExprKind::FString(_) => written
                .as_bytes()
                .contains(&b'\'')
                .then_some(at.clone())
                .or_else(|| written.as_bytes().contains(&b'"').then_some(at)),
            ExprKind::Group(_) => self.delimited(at.start, b'('),
            ExprKind::Tuple(values) => self.delimited(at.start, b'(').or_else(|| {
                let first = self.expression(values.first()?)?;
                let last = self.expression(values.last()?)?;
                let next = self.next_token(last.end);
                let end = match next {
                    Some(token) if self.text[token.range.clone()] == *"," => token.range.end,
                    _ => last.end,
                };
                Some(first.start..end)
            }),
            ExprKind::List(_) if byte_string => Some(at),
            ExprKind::List(_) => self.delimited(at.start, b'['),
            ExprKind::Set(_) | ExprKind::Map(_) => self.delimited(at.start, b'{'),
            ExprKind::Comprehension { .. } => self
                .delimited(at.start, b'[')
                .or_else(|| self.delimited(at.start, b'{')),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Membership {
                value: left,
                container: right,
                ..
            }
            | ExprKind::Conditional {
                then_expr: left,
                else_expr: right,
                ..
            } => Some(self.expression(left)?.start..self.expression(right)?.end),
            ExprKind::CompareChain { first, links } => {
                Some(self.expression(first)?.start..self.expression(&links.last()?.operand)?.end)
            }
            ExprKind::IsNone {
                value,
                operator_span,
                ..
            } => {
                let mut token = self.next_token(self.token(*operator_span)?.end)?;
                if self.text[token.range.clone()] == *"not" {
                    token = self.next_token(token.range.end)?;
                }
                (self.text[token.range.clone()] == *"None")
                    .then_some(self.expression(value)?.start..token.range.end)
            }
            ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => {
                Some(at.start..self.expression(expr)?.end)
            }
            ExprKind::Cast { expr, ty } => {
                let head = self.expression(expr)?;
                let operator = self.next_token(head.end)?;
                if self.text[operator.range.clone()] != *"as" {
                    return None;
                }
                Some(head.start..self.cast_type_end(ty)?)
            }
            ExprKind::Member { object, field } => {
                (written == field).then_some(self.expression(object)?.start..at.end)
            }
            ExprKind::Call { .. } if byte_string => Some(at),
            ExprKind::Call { callee, .. } => {
                let head = self.expression(callee)?;
                Some(head.start..self.delimited(head.end, b'(')?.end)
            }
            ExprKind::Specialize { expr, .. }
            | ExprKind::Index { object: expr, .. }
            | ExprKind::Slice { object: expr, .. } => {
                let head = self.expression(expr)?;
                Some(head.start..self.delimited(head.end, b'[')?.end)
            }
            ExprKind::Lambda {
                body: aura_compiler::ast::ClosureBody::Expression(value),
                ..
            } => (written == "lambda").then_some(at.start..self.expression(value)?.end),
            ExprKind::Match { arms, .. } => {
                Some(at.start..self.expression(&arms.last()?.value)?.end)
            }
            ExprKind::Lambda { .. } | ExprKind::BuiltinOmitted => None,
        }
    }

    pub(crate) fn statement(&self, stmt: &Stmt) -> Option<Range<usize>> {
        let (span, value) = match stmt {
            Stmt::Assign(assign) => (assign.span, Some(&assign.value)),
            Stmt::Destructure(assign) => (assign.span, Some(&assign.value)),
            Stmt::Expr(statement) => (statement.span, Some(&statement.expr)),
            Stmt::Break(statement) => (statement.span, None),
            Stmt::Continue(statement) => (statement.span, None),
            _ => return None,
        };
        let at = self.token(span)?;
        match value {
            Some(value) => {
                Some(at.start.min(self.expression(value)?.start)..self.expression(value)?.end)
            }
            None => Some(at),
        }
    }
}

fn token_length(tail: &str) -> usize {
    let bytes = tail.as_bytes();
    let prefix = usize::from(matches!(bytes, [b'b' | b'f' | b'r', b'\'' | b'"', ..]));
    if matches!(bytes[prefix], b'\'' | b'"') {
        return quoted_length(bytes, prefix);
    }
    if bytes[0].is_ascii_digit() {
        return number_length(bytes);
    }
    if bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' {
        return bytes
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
            .count();
    }
    [
        "**=", "//=", "<<=", ">>=", "==", "!=", "<=", ">=", "<<", ">>", "->", "**", "//", "+=",
        "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    ]
    .into_iter()
    .find(|operator| tail.starts_with(operator))
    .map_or_else(|| tail.chars().next().unwrap().len_utf8(), str::len)
}

fn number_length(bytes: &[u8]) -> usize {
    let digits = |start: usize| {
        start
            + bytes[start..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit() || **byte == b'_')
                .count()
    };
    if matches!(bytes, [b'0', b'x' | b'X' | b'o' | b'O' | b'b' | b'B', ..]) {
        return 2 + bytes[2..]
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit() || **byte == b'_')
            .count();
    }
    let mut end = digits(0);
    if matches!(bytes.get(end..), Some([b'.', b'0'..=b'9', ..])) {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let start = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        return digits(start);
    }
    match bytes.get(end..) {
        Some([b'm', b's', ..]) => end + 2,
        Some([b'm' | b's', ..]) => end + 1,
        _ => end,
    }
}

fn quoted_length(bytes: &[u8], prefix: usize) -> usize {
    let quote = bytes[prefix];
    let quotes = if bytes.get(prefix..prefix + 3) == Some(&[quote; 3]) {
        3
    } else {
        1
    };
    let delimiter = &[quote; 3][..quotes];
    let formatted = prefix == 1 && bytes[0] == b'f';
    let mut cursor = prefix + quotes;
    while cursor < bytes.len() {
        if bytes[cursor..].starts_with(delimiter) {
            return cursor + quotes;
        }
        match bytes[cursor..] {
            [b'\\', _, ..] => cursor += 2,
            [b'{', b'{', ..] if formatted => cursor += 2,
            [b'{', ..] if formatted => cursor += interpolation_length(&bytes[cursor..]),
            _ => cursor += 1,
        }
    }
    cursor
}

fn interpolation_length(bytes: &[u8]) -> usize {
    let mut cursor = 1;
    let mut depth = 1;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'\'' | b'"' => {
                cursor += quoted_length(&bytes[cursor..], 0);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return cursor + 1;
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    cursor
}
