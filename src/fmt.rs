//! `patfmt`: the canonical formatter (spec/style.md). The source is
//! parsed and printed back from the AST in one fixed layout; comments
//! are re-attached by line (own-line comments before the next statement
//! at the block's indentation, trailing comments after the statement),
//! int/float literals keep their spelling, strings go in double quotes and
//! chars in single quotes, their escapes as written, docstrings normalized to
//! triple quotes and completed against the signature (the docstring
//! template, `docstr`). Semantics are untouched: a formatted file runs
//! byte-identical to its source.

use crate::ast::*;
use crate::docstr::{self, DocShape, NameKind};
use crate::lexer::Comment;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Format a source text. Errors are lex/parse errors (`line:col: msg`).
pub fn format_source(src: &str) -> Result<String, String> {
    format_with(src, true)
}

/// How a file is written around its text, which the formatter keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Form {
    /// The file starts with a byte order mark.
    mark: bool,
    /// Its lines end with `\r\n`.
    crlf: bool,
}

/// A file's text to format, without its byte order mark and, when
/// `line_ends`, with `\n` alone at its lines' ends; and the form the file
/// had (`with_form`). A file keeps its line ends on Windows, where git and
/// the editors write `\r\n` (as its first line has them).
pub fn read_form(src: &str, line_ends: bool) -> (String, Form) {
    let text = crate::without_mark(src);
    let crlf = line_ends && text.split_inclusive('\n').next().is_some_and(|l| l.ends_with("\r\n"));
    let form = Form { mark: text.len() < src.len(), crlf };
    (if crlf { text.replace("\r\n", "\n") } else { text.to_string() }, form)
}

/// A formatted text in the form `read_form` found.
pub fn with_form(text: String, form: Form) -> String {
    let text = if form.crlf { text.replace('\n', "\r\n") } else { text };
    if form.mark { format!("{}{}", crate::MARK, text) } else { text }
}

/// Format a snippet (a ` ```pat ` block of a Markdown file): the same
/// layout, with docstrings normalized where written and never added —
/// a snippet is an excerpt, not a module.
pub fn format_snippet(src: &str) -> Result<String, String> {
    format_with(src, false)
}

/// Format the ` ```pat ` (or `~~~pat`) blocks of a Markdown text as
/// snippets; every other byte is kept. A block that does not parse is
/// kept as written and reported as `line:col: msg`, the line counted in
/// the Markdown file.
pub fn format_markdown(src: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = src.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        out.push(line.to_string());
        i += 1;
        let Some((indent, fence)) = pat_fence(line) else { continue };
        let Some(end) = (i..lines.len()).find(|&j| closes(lines[j], fence)) else {
            // an unclosed fence runs to the end of the file: kept as is
            errors.push(format!("{}:1: unclosed ```pat block", i));
            continue;
        };
        let body: Vec<&str> = lines[i..end].iter().map(|l| strip_indent(l, indent)).collect();
        let text = body.join("\n") + "\n";
        match format_snippet(&text) {
            Ok(f) if !body.iter().all(|l| l.trim().is_empty()) => {
                let pad = " ".repeat(indent);
                for l in f.trim_end_matches('\n').split('\n') {
                    out.push(if l.is_empty() { String::new() } else { format!("{}{}", pad, l) });
                }
            }
            Ok(_) => out.extend(lines[i..end].iter().map(|l| l.to_string())),
            Err(e) => {
                // `line:col: msg` in the block → in the Markdown file
                let (l, rest) = e.split_once(':').unwrap_or(("1", &e));
                let l = l.parse::<usize>().unwrap_or(1);
                errors.push(format!("{}:{}", i + l, rest));
                out.extend(lines[i..end].iter().map(|l| l.to_string()));
            }
        }
        out.push(lines[end].to_string());
        i = end + 1;
    }
    (out.join("\n"), errors)
}

/// A fence opening a pat block: up to 3 spaces of indentation, three or
/// more backticks or tildes, and the info string's first word `pat`.
/// Returns the indentation and the fence (`` ``` ``, `~~~~`, ...).
fn pat_fence(line: &str) -> Option<(usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let ch = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.len() - rest.trim_start_matches(ch).len();
    if n < 3 {
        return None;
    }
    let info = rest[n..].trim();
    (info.split_whitespace().next() == Some("pat")).then(|| (indent, &rest[..n]))
}

/// Does `line` close a block opened by `fence` (the same character, at
/// least as many, nothing but spaces after)?
fn closes(line: &str, fence: &str) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return false;
    }
    let ch = fence.chars().next().unwrap();
    let n = t.len() - t.trim_start_matches(ch).len();
    n >= fence.len() && t[n..].trim().is_empty()
}

/// Remove up to `indent` leading spaces (a block's content is indented
/// like its fence).
fn strip_indent(line: &str, indent: usize) -> &str {
    let n = (line.len() - line.trim_start_matches(' ').len()).min(indent);
    &line[n..]
}

fn format_with(src: &str, complete_docs: bool) -> Result<String, String> {
    let (tokens, comments) = crate::lexer::lex_with_comments(src)
        .map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
    let module = crate::parser::parse_with_comments(tokens, comments)
        .map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
    let mut p = Printer {
        out: String::new(),
        comments: module.comments.clone(),
        next_comment: 0,
        literals: module.literals.clone(),
        docs: module.docs.clone(),
        src: src.to_string(),
        last_src_line: 0,
        after_doc: false,
        complete_docs,
        blank: src.lines().map(|l| l.trim().is_empty()).collect(),
        own_line: src.lines().map(|l| l.trim_start().starts_with('#')).collect(),
    };
    p.print_module(&module);
    Ok(p.out)
}

struct Printer {
    out: String,
    comments: Vec<Comment>,
    next_comment: usize,
    literals: HashMap<usize, String>,
    /// the docstrings' source extents by their text
    docs: HashMap<String, (usize, usize)>,
    /// the source
    src: String,
    /// the last source line emitted (statement or comment): blank lines
    /// in the source are preserved (collapsed to one) by comparing the
    /// next statement's line to it
    last_src_line: usize,
    /// a docstring was just printed: its source lines are unknown, so
    /// the gap to the next statement is not a blank line
    after_doc: bool,
    /// complete docstrings against the signatures (a module), or keep
    /// them as written (a snippet)
    complete_docs: bool,
    /// per source line (0-based): blank?
    blank: Vec<bool>,
    /// per source line (0-based): a comment alone?
    own_line: Vec<bool>,
}

const INDENT: &str = "    ";

/// The line width: a longer statement (or compound statement header)
/// whose value is bracketed is written one element per line; one whose
/// value is an operator chain, one operand per line inside parentheses.
const MAX_WIDTH: usize = 100;

/// A bracketed value laid out one element per line: `head` ends with
/// the opening bracket, each item is (text, source line), `close`
/// starts with the closing bracket. `commas`: the items end with a
/// comma (elements), or not (an operator chain's operands, each after
/// its operator).
struct Exploded {
    head: String,
    items: Vec<(String, usize)>,
    close: String,
    commas: bool,
    /// Each item's own layout one level down (a call or literal among
    /// the elements), used when its line alone is too long; empty when
    /// the items have none.
    subs: Vec<Option<Exploded>>,
}

/// Expression precedence (higher binds tighter), spec/grammar.md.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Prec {
    Lambda = 1,
    Cond = 2,
    Or = 3,
    And = 4,
    Not = 5,
    Compare = 6,
    Range = 7,
    BitOr = 8,
    BitXor = 9,
    BitAnd = 10,
    Shift = 11,
    Arith = 12,
    Term = 13,
    Unary = 14,
    Pow = 15,
    Await = 16,
    Postfix = 17,
    Primary = 18,
}

fn prec_of(e: &Expr) -> Prec {
    match &e.kind {
        ExprKind::Lambda { .. } => Prec::Lambda,
        ExprKind::Cond { .. } | ExprKind::TryExpr { .. } => Prec::Cond,
        // its own lines: never inside parentheses
        ExprKind::Match { .. } => Prec::Primary,
        ExprKind::BoolOp { op: BoolOp::Or, .. } => Prec::Or,
        ExprKind::BoolOp { op: BoolOp::And, .. } => Prec::And,
        ExprKind::Not(_) => Prec::Not,
        ExprKind::Compare { .. } => Prec::Compare,
        ExprKind::Range { .. } => Prec::Range,
        ExprKind::BinOp { op, .. } => match op {
            BinOp::BitOr => Prec::BitOr,
            BinOp::BitXor => Prec::BitXor,
            BinOp::BitAnd => Prec::BitAnd,
            BinOp::Shl | BinOp::Shr => Prec::Shift,
            BinOp::Add | BinOp::Sub => Prec::Arith,
            BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod => Prec::Term,
            BinOp::Pow => Prec::Pow,
        },
        ExprKind::UnaryOp { .. } => Prec::Unary,
        ExprKind::Await { .. } | ExprKind::Spawn { .. } => Prec::Await,
        ExprKind::Call { .. } | ExprKind::Attr { .. } | ExprKind::Index { .. } | ExprKind::Slice { .. } | ExprKind::Propagate(_) => {
            Prec::Postfix
        }
        _ => Prec::Primary,
    }
}

fn binop_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::BitXor => "^",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
    }
}

fn compop_symbol(op: CompOp) -> &'static str {
    match op {
        CompOp::Eq => "==",
        CompOp::NotEq => "!=",
        CompOp::Lt => "<",
        CompOp::Gt => ">",
        CompOp::LtEq => "<=",
        CompOp::GtEq => ">=",
        CompOp::In => "in",
        CompOp::NotIn => "not in",
    }
}

/// Escape a string body for a double-quoted (or triple double-quoted)
/// literal.
pub(crate) fn escape_str(s: &str, triple: bool) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' if !triple => out.push_str("\\\""),
            '\n' if !triple => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\x0b' => out.push_str("\\v"),
            '\x0c' => out.push_str("\\f"),
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            // `\0` then an octal digit would read as one octal escape
            '\0' if matches!(chars.peek(), Some('0'..='7')) => out.push_str("\\x00"),
            '\0' => out.push_str("\\0"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// A string or char literal as the source writes it.
struct Literal<'a> {
    /// the whole of it, from its prefix through its closing quote
    text: &'a str,
    /// between the quotes
    body: &'a str,
    quote: char,
    triple: bool,
}

/// The literal whose text is `text`, if it is one.
fn literal_of(text: &str, raw: bool, fstring: bool) -> Option<Literal<'_>> {
    let at = text.find(['"', '\''])?;
    let prefix = &text[..at];
    if prefix.contains(|c| !matches!(c, 'r' | 'R' | 'f' | 'F')) || prefix.contains(['r', 'R']) != raw || prefix.contains(['f', 'F']) != fstring {
        return None;
    }
    let lit = &text[at..];
    let quote = lit.chars().next()?;
    let triple = lit.len() >= 6 && lit.chars().take(3).all(|c| c == quote);
    let n = if triple { 3 } else { 1 };
    (lit.len() >= 2 * n && lit.ends_with(quote)).then(|| Literal { text, body: &lit[n..lit.len() - n], quote, triple })
}

/// The text of a literal written between `quote`s, for a double-quoted one
/// on one line: each escape as written (`\'` is a plain quote there), a line
/// break as `\n`, a line continued with a backslash joined.
fn respell(text: &str, quote: char) -> String {
    let mut out = String::new();
    // an octal escape of fewer than three digits, and where it starts
    let mut octal: Option<usize> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek().copied()) {
            ('\\', Some('\n')) => {
                chars.next();
                // the digits after the join are no part of the escape
                if let (Some(at), Some('0'..='7')) = (octal, chars.peek()) {
                    octal = None;
                    let digits = out.split_off(at + 1);
                    let _ = write!(out, "{:0>3}", digits);
                }
                continue;
            }
            ('\\', Some('\'')) if quote == '\'' => {
                out.push('\'');
                chars.next();
            }
            ('\\', Some(e)) => {
                let at = out.len();
                out.push(c);
                out.push(e);
                chars.next();
                if e.is_digit(8) {
                    while out.len() < at + 4 && chars.peek().is_some_and(|d| d.is_digit(8)) {
                        out.extend(chars.next());
                    }
                    octal = Some(at).filter(|_| out.len() < at + 4);
                    continue;
                }
            }
            ('"', _) => out.push_str("\\\""),
            ('\n', _) => out.push_str("\\n"),
            _ => out.push(c),
        }
        octal = None;
    }
    out
}

/// An f-string: its text respelled, its replacement fields as written
/// (they are code: their strings may use any quote), on one line.
fn fstring_source(lit: &Literal) -> String {
    let value = lit.body;
    let outer = Some((lit.quote, lit.triple));
    let mut pieces: Vec<(bool, &str)> = Vec::new();
    let mut i = 0;
    let mut lit_start = 0;
    while i < value.len() {
        let rest = &value[i..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            i += 2;
        } else if rest.starts_with('\\') && !rest[1..].starts_with('{') {
            i += 1 + rest[1..].chars().next().map_or(0, |c| c.len_utf8());
        } else if rest.starts_with('{') {
            match crate::lexer::scan_fstring_field(rest, outer) {
                Ok(field) => {
                    pieces.push((false, &value[lit_start..i]));
                    pieces.push((true, &rest[..field.len]));
                    i += field.len;
                    lit_start = i;
                }
                Err(_) => i += 1,
            }
        } else {
            i += rest.chars().next().unwrap().len_utf8();
        }
    }
    pieces.push((false, &value[lit_start..]));
    // a format spec is literal text up to the field's `}`: a quote or a
    // line break in one cannot be escaped, so the literal is then
    // triple-quoted and its fields kept as written
    let triple = pieces.iter().any(|&(code, text)| {
        code && matches!(crate::lexer::scan_fstring_field(text, None), Ok(f) if f.colon.map_or(false, |c| text[c..].contains(['"', '\n'])))
    });
    let quote = if triple { "\"\"\"" } else { "\"" };
    let mut out = format!("f{}", quote);
    for (code, text) in pieces {
        if !code {
            out.push_str(&respell(text, lit.quote));
        } else if triple {
            out.push_str(text);
        } else {
            out.push_str(&join_field_lines(text));
        }
    }
    out.push_str(quote);
    out
}

/// A raw string: double-quoted, or as written where its text has a double
/// quote or a line break, which no escape can spell.
fn raw_source(lit: &Literal, prefix: &str) -> String {
    if lit.body.contains(['"', '\n']) {
        return lit.text.to_string();
    }
    format!("{}\"{}\"", prefix, lit.body)
}

/// A replacement field spanning lines, on one line: each line break and
/// the blanks around it become one space (none after an opening bracket
/// or before a closing one; kept after the field's `{` when a `{`
/// follows, which would read as `{{`). String literals stay as written.
fn join_field_lines(field: &str) -> String {
    if !field.contains('\n') {
        return field.to_string();
    }
    let b = field.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'\'' || c == b'"' {
            let word: String = out.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            let prefix = word.chars().all(|c| matches!(c, 'r' | 'R' | 'f' | 'F'));
            let raw = prefix && word.contains(['r', 'R']);
            let fstr = prefix && word.contains(['f', 'F']);
            let len = crate::lexer::skip_string_literal(&field[i..], raw, fstr).unwrap_or(b.len() - i);
            out.push_str(&field[i..i + len]);
            i += len;
        } else if c == b'\n' {
            while out.ends_with([' ', '\t']) {
                out.pop();
            }
            while i < b.len() && matches!(b[i], b'\n' | b' ' | b'\t' | b'\r') {
                i += 1;
            }
            let prev = out.chars().last();
            let next = b.get(i).copied();
            let after_open = matches!(prev, Some('(') | Some('['))
                || (prev == Some('{') && (out.len() > 1 || next != Some(b'{')));
            let before_close = matches!(next, Some(b')') | Some(b']') | Some(b'}'));
            if !after_open && !before_close {
                out.push(' ');
            }
        } else {
            let ch = field[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

pub(crate) fn escape_char(c: char) -> String {
    match c {
        '\\' => "\\\\".to_string(),
        '\'' => "\\'".to_string(),
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        '\r' => "\\r".to_string(),
        '\x0b' => "\\v".to_string(),
        '\x0c' => "\\f".to_string(),
        '\x07' => "\\a".to_string(),
        '\x08' => "\\b".to_string(),
        '\0' => "\\0".to_string(),
        c if (c as u32) < 0x20 => format!("\\x{:02x}", c as u32),
        c => c.to_string(),
    }
}

/// A type as source text (`list[int]`, `fn(int) -> str`).
pub(crate) fn type_source(t: &TypeExpr) -> String {
    fmt_type(t)
}

/// A constraint's JSON value as pat's literal (`None` for null, a space
/// after each `,` and `:`).
fn json_as_pat(v: &str) -> String {
    let mut out = String::new();
    let mut in_str = false;
    let mut escaped = false;
    let mut rest = v;
    while let Some(c) = rest.chars().next() {
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if rest.starts_with("null")
            && !rest[4..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
            && !out.ends_with(|c: char| c.is_alphanumeric() || c == '_')
        {
            out.push_str("None");
            rest = &rest[4..];
            continue;
        } else {
            out.push(c);
            match c {
                '"' => in_str = true,
                ',' | ':' => out.push(' '),
                _ => {}
            }
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn fmt_type(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Constrained { base, constraints } => {
            format!("{}[{}]", fmt_type(base), constraints.iter().map(|(k, v)| format!("{}={}", k, json_as_pat(v))).collect::<Vec<_>>().join(", "))
        }
        TypeExpr::Name(n) => n.clone(),
        TypeExpr::Const(v) => v.to_string(),
        TypeExpr::Expr(e) => crate::ast::const_text(e),
        TypeExpr::Generic { name, args } => {
            format!("{}[{}]", name, args.iter().map(fmt_type).collect::<Vec<_>>().join(", "))
        }
        TypeExpr::Ref(inner) => format!("ref {}", fmt_type(inner)),
        TypeExpr::MutRef(inner) => format!("var {}", fmt_type(inner)),
        TypeExpr::Own(inner) => format!("own {}", fmt_type(inner)),
        TypeExpr::Tuple(elems) => format!("({})", elems.iter().map(fmt_type).collect::<Vec<_>>().join(", ")),
        TypeExpr::Function { params, throws, ret } => {
            let mut t = format!("fn({})", params.iter().map(fmt_type).collect::<Vec<_>>().join(", "));
            if !throws.is_empty() {
                t.push_str(&format!(" throws {}", throws.iter().map(fmt_type).collect::<Vec<_>>().join(", ")));
            }
            if let Some(r) = ret {
                t.push_str(&format!(" -> {}", fmt_type(r)));
            }
            t
        }
    }
}

fn fmt_type_params(tps: &[TypeParam]) -> String {
    if tps.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = tps
        .iter()
        .map(|p| {
            let head = if p.bounds.is_empty() {
                p.name.clone()
            } else {
                format!("{}: {}", p.name, p.bounds.iter().map(fmt_type).collect::<Vec<_>>().join(" + "))
            };
            match &p.default {
                Some(d) => format!("{} = {}", head, fmt_type(d)),
                None => head,
            }
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

/// A tuple written without parentheses (the parser gives a bare tuple its
/// first element's position; a parenthesized one starts at its `(`).
fn bare_tuple(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Tuple(items) if items.first().map_or(false, |f| f.span.start == e.span.start))
}

fn is_item(s: &Stmt) -> bool {
    matches!(
        s.kind,
        StmtKind::FuncDef(_)
            | StmtKind::ClassDef(_)
            | StmtKind::EnumDef(_)
            | StmtKind::TraitDef(_)
            | StmtKind::OperatorDef { .. }
            | StmtKind::Extern { .. }
    )
}

impl Printer {
    // ----- output helpers -----

    /// A line at an indentation (a match expression's case lines, after
    /// its first, at the same indentation as it plus their own).
    fn line(&mut self, indent: usize, text: &str) {
        for part in text.split('\n') {
            for _ in 0..indent {
                self.out.push_str(INDENT);
            }
            self.out.push_str(part);
            self.out.push('\n');
        }
    }

    fn blank(&mut self) {
        if !self.out.ends_with("\n\n") && !self.out.is_empty() {
            self.out.push('\n');
        }
    }

    /// The blank line before an item on source line `line`, placed
    /// above the comments directly over it (no blank line between):
    /// those describe the item and stay attached; earlier ones stay
    /// with what precedes.
    fn separate_item(&mut self, line: usize, min_col: usize, indent: usize) {
        let mut attached = line;
        for c in self.comments[self.next_comment..].iter().rev() {
            if c.line < line && c.col >= min_col && c.line + 1 == attached {
                attached = c.line;
            } else if c.line < attached {
                break;
            }
        }
        self.flush_comments(attached, min_col, indent);
        self.blank();
        self.flush_comments(line, min_col, indent);
    }

    /// Emit the pending own-line comments that come before source line
    /// `before` and sit at least at column `min_col` (comments less
    /// indented than the current block belong to an enclosing block).
    fn flush_comments(&mut self, before: usize, min_col: usize, indent: usize) {
        while self.next_comment < self.comments.len() {
            let c = &self.comments[self.next_comment];
            if c.line >= before || c.col < min_col {
                break;
            }
            let c = c.clone();
            if self.after_doc {
                self.after_doc = false;
            } else if self.last_src_line > 0 && c.line > self.last_src_line + 1 {
                self.blank();
            }
            let text = if c.text.is_empty() { "#".to_string() } else { format!("#{}", c.text) };
            self.line(indent, &text);
            self.last_src_line = c.line;
            self.next_comment += 1;
        }
    }

    /// The trailing comment on source line `line`, if any (consumed).
    fn trailing_comment(&mut self, line: usize) -> Option<String> {
        if self.next_comment < self.comments.len() && self.comments[self.next_comment].line == line {
            let c = self.comments[self.next_comment].clone();
            self.next_comment += 1;
            return Some(if c.text.is_empty() { "#".to_string() } else { format!("#{}", c.text) });
        }
        None
    }

    /// The bracketed value of a statement, as an exploded layout:
    /// `prefix` + a call, a list, a dict, a set or a tuple (behind
    /// `await` or before `?`) + `suffix`.
    /// A side of `=`: a tuple written without parentheses (`a, b = b, a`)
    /// stays so.
    fn assign_side(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Tuple(items) if bare_tuple(e) => {
                let parts: Vec<String> = items.iter().map(|x| self.expr(x, Prec::Lambda)).collect();
                if parts.len() == 1 {
                    format!("{},", parts[0])
                } else {
                    parts.join(", ")
                }
            }
            _ => self.expr(e, Prec::Lambda),
        }
    }

    fn explode(&mut self, prefix: &str, e: &Expr, suffix: &str) -> Option<Exploded> {
        match &e.kind {
            ExprKind::Call { func, args, keywords } => {
                let mut items: Vec<(String, usize)> = args.iter().map(|a| (self.expr(a, Prec::Lambda), a.span.line)).collect();
                let mut subs: Vec<Option<Exploded>> = args.iter().map(|a| self.explode("", a, "")).collect();
                for (k, v) in keywords {
                    items.push((format!("{} = {}", k, self.expr(v, Prec::Lambda)), v.span.line));
                    subs.push(self.explode(&format!("{} = ", k), v, ""));
                }
                let head = format!("{}{}(", prefix, self.expr(func, Prec::Postfix));
                return (!items.is_empty()).then(|| Exploded { head, items, close: format!("){}", suffix), commas: true, subs });
            }
            ExprKind::List(xs) | ExprKind::Set(xs) | ExprKind::Tuple(xs) => {
                let (o, c) = match &e.kind {
                    ExprKind::List(_) => ("[", "]"),
                    ExprKind::Set(_) => ("{", "}"),
                    _ => ("(", ")"),
                };
                if xs.is_empty() {
                    return None;
                }
                let items = xs.iter().map(|x| (self.expr(x, Prec::Lambda), x.span.line)).collect();
                let subs = xs.iter().map(|x| self.explode("", x, "")).collect();
                return Some(Exploded { head: format!("{}{}", prefix, o), items, close: format!("{}{}", c, suffix), commas: true, subs });
            }
            ExprKind::Dict(entries) if !entries.is_empty() => {
                let mut items = Vec::new();
                let mut subs = Vec::new();
                for (k, v) in entries {
                    let key = self.expr(k, Prec::Lambda);
                    items.push((format!("{}: {}", key, self.expr(v, Prec::Lambda)), k.span.line));
                    subs.push(self.explode(&format!("{}: ", key), v, ""));
                }
                return Some(Exploded { head: format!("{}{{", prefix), items, close: format!("}}{}", suffix), commas: true, subs });
            }
            ExprKind::Await { expr } => return self.explode(&format!("{}await ", prefix), expr, suffix),
            ExprKind::Propagate(inner) => return self.explode(prefix, inner, &format!("?{}", suffix)),
            _ => None,
        }
    }

    /// An exploded value written at `indent` without comments (an element
    /// of an outer one): one item a line, an item too long for its line
    /// exploded in turn; `trailing` after the closing bracket.
    fn print_nested(&mut self, indent: usize, ex: &Exploded, trailing: &str) {
        self.line(indent, &ex.head);
        let comma = if ex.commas { "," } else { "" };
        for (i, (item, _)) in ex.items.iter().enumerate() {
            match ex.subs.get(i).and_then(|s| s.as_ref()) {
                Some(sub) if (indent + 1) * 4 + item.chars().count() + comma.len() > MAX_WIDTH => {
                    self.print_nested(indent + 1, sub, comma)
                }
                _ => self.line(indent + 1, &format!("{}{}", item, comma)),
            }
        }
        self.line(indent, &format!("{}{}", ex.close, trailing));
    }

    /// `prefix` + an operator chain (`a and b or c`'s top level, `x + y -
    /// z`) + `suffix`, laid out in parentheses one operand per line, each
    /// after its operator (black's layout); else as `explode`.
    fn explode_or_split(&mut self, prefix: &str, e: &Expr, suffix: &str) -> Option<Exploded> {
        if let Some(ex) = self.explode(prefix, e, suffix) {
            return Some(ex);
        }
        // a chain already in parentheses (a wrapped one read back): the
        // layout's own parentheses replace them
        let e = match &e.kind {
            ExprKind::Paren(inner) if matches!(inner.kind, ExprKind::BoolOp { .. } | ExprKind::BinOp { .. } | ExprKind::Compare { .. }) => {
                &**inner
            }
            _ => e,
        };
        let p = prec_of(e);
        let mut items: Vec<(String, usize)> = Vec::new();
        match &e.kind {
            ExprKind::BoolOp { op, values } => {
                let sym = match op {
                    BoolOp::And => "and",
                    BoolOp::Or => "or",
                };
                for (i, v) in values.iter().enumerate() {
                    let t = self.expr(v, p);
                    items.push((if i == 0 { t } else { format!("{} {}", sym, t) }, v.span.line));
                }
            }
            ExprKind::Compare { ops, operands } => {
                items.push((self.expr(&operands[0], Prec::Range), operands[0].span.line));
                for (op, rhs) in ops.iter().zip(operands[1..].iter()) {
                    items.push((format!("{} {}", compop_symbol(*op), self.expr(rhs, Prec::Range)), rhs.span.line));
                }
            }
            ExprKind::BinOp { op, .. } if *op != BinOp::Pow => {
                // the left spine at this precedence: a + b - c is (a + b) - c
                let mut rights: Vec<(BinOp, &Expr)> = Vec::new();
                let mut cur = e;
                while let ExprKind::BinOp { op, left, right } = &cur.kind {
                    if *op == BinOp::Pow || prec_of(cur) != p {
                        break;
                    }
                    rights.push((*op, &**right));
                    cur = &**left;
                }
                items.push((self.expr(cur, p), cur.span.line));
                for (op, r) in rights.into_iter().rev() {
                    items.push((format!("{} {}", binop_symbol(op), self.expr_tight(r, p)), r.span.line));
                }
            }
            _ => return None,
        }
        if items.len() < 2 {
            return None;
        }
        Some(Exploded { head: format!("{}(", prefix), items, close: format!("){}", suffix), commas: false, subs: Vec::new() })
    }

    /// Does a comment sit inside the statement on `src_line`: after it,
    /// before `next_line`, indented deeper than the statement?
    fn has_interior_comment(&self, indent: usize, src_line: usize, next_line: usize) -> bool {
        self.comments[self.next_comment..]
            .iter()
            .any(|c| c.line > src_line && c.line < next_line && c.col > indent * 4 + 1)
    }

    /// The last source line of the simple statement starting on
    /// `src_line`: the line before `next_line`, back over blank lines and
    /// comment-only lines (a statement may continue over several lines).
    fn stmt_end(&self, src_line: usize, next_line: usize) -> usize {
        // the last statement of a block has no next line: the file's end
        let mut end = next_line.saturating_sub(1).min(self.blank.len()).max(src_line);
        let comment_only = |l: usize| self.own_line.get(l - 1).copied().unwrap_or(false);
        while end > src_line && (self.blank.get(end - 1).copied().unwrap_or(true) || comment_only(end)) {
            end -= 1;
        }
        end
    }

    /// A statement whose value can be exploded: one line when it fits
    /// and holds no comment, else one element per line (with its
    /// comments in place).
    fn wrapped_stmt(&mut self, indent: usize, src_line: usize, next_line: usize, text: &str, ex: Option<Exploded>) {
        let interior = self.has_interior_comment(indent, src_line, next_line);
        let end = self.stmt_end(src_line, next_line);
        let ex = match ex {
            Some(ex) if interior || indent * 4 + text.chars().count() > MAX_WIDTH => ex,
            _ => {
                self.stmt_line(indent, src_line, text);
                self.last_src_line = end;
                return;
            }
        };
        self.stmt_line(indent, src_line, &ex.head);
        let mut last = src_line;
        for (idx, (item, line)) in ex.items.iter().enumerate() {
            // the comments before this element, on their own lines
            while self.next_comment < self.comments.len()
                && self.comments[self.next_comment].line < *line
                && self.comments[self.next_comment].line < next_line
                && self.comments[self.next_comment].line > last
            {
                let c = self.comments[self.next_comment].clone();
                self.next_comment += 1;
                self.line(indent + 1, &if c.text.is_empty() { "#".to_string() } else { format!("#{}", c.text) });
            }
            let comma = if ex.commas { "," } else { "" };
            // a comment on the statement's first line stays there: only
            // an item's own line takes its comment
            let own = if *line > src_line { self.trailing_comment(*line) } else { None };
            let text = match own {
                Some(c) => format!("{}{}  {}", item, comma, c),
                None => format!("{}{}", item, comma),
            };
            match ex.subs.get(idx).and_then(|s| s.as_ref()) {
                // an element too long for its line, without a comment: its
                // own elements one a line
                Some(sub) if text == format!("{}{}", item, comma) && (indent + 1) * 4 + text.chars().count() > MAX_WIDTH => {
                    self.print_nested(indent + 1, sub, comma)
                }
                _ => self.line(indent + 1, &text),
            }
            last = last.max(*line);
        }
        // the comments after the last element, before the closing bracket
        while self.next_comment < self.comments.len()
            && self.comments[self.next_comment].line < next_line
            && self.comments[self.next_comment].col > indent * 4 + 1
            && self.comments[self.next_comment].line > last
        {
            let c = self.comments[self.next_comment].clone();
            self.next_comment += 1;
            self.line(indent + 1, &if c.text.is_empty() { "#".to_string() } else { format!("#{}", c.text) });
            last = c.line;
        }
        self.line(indent, &ex.close);
        self.last_src_line = last.max(end);
    }

    /// A statement line: blank-line preservation, own-line comments
    /// before it, the text, its trailing comment.
    fn stmt_line(&mut self, indent: usize, src_line: usize, text: &str) {
        self.flush_comments(src_line, indent * 4 + 1, indent);
        if self.after_doc {
            self.after_doc = false;
        } else if self.last_src_line > 0 && src_line > self.last_src_line + 1 {
            self.blank();
        }
        let text = match self.trailing_comment(src_line) {
            Some(c) => format!("{}  {}", text, c),
            None => text.to_string(),
        };
        self.line(indent, &text);
        // a statement of several lines (a match expression's cases, one
        // a line): its last
        self.last_src_line = src_line + text.matches('\n').count();
    }

    /// A docstring's lines (a line may hold several, a continuation
    /// indented under its first); `escape` for text not taken from the
    /// source as written.
    fn docstring(&mut self, indent: usize, lines: &[String], escape: bool) {
        let text = |l: &str| if escape { escape_str(l, true) } else { l.to_string() };
        // a summary alone, on one line or several, closes on its last
        let alone = lines.len() == 1;
        let lines: Vec<String> = lines.iter().flat_map(|l| l.split('\n').map(String::from).collect::<Vec<_>>()).collect();
        if alone {
            let body = lines.iter().map(|l| text(l)).collect::<Vec<_>>().join("\n");
            self.line(indent, &format!("\"\"\"{}\"\"\"", body));
            return;
        }
        self.line(indent, &format!("\"\"\"{}", text(&lines[0])));
        for l in &lines[1..] {
            if l.is_empty() {
                self.out.push('\n');
            } else {
                self.line(indent, &text(l));
            }
        }
        self.line(indent, "\"\"\"");
    }

    /// A docstring's text as the source spells it, between its quotes
    /// (`\r\n` stays two escapes, not a line break).
    fn doc_source(&self, doc: &str) -> Option<String> {
        let &(start, end) = self.docs.get(doc)?;
        let lit = self.src.get(start..end)?;
        let open = lit.find(|c| c == '"' || c == '\'')?;
        let q = &lit[open..open + 1];
        let fence = if lit[open..].starts_with(&q.repeat(3)) { 3 } else { 1 };
        lit.get(open + fence..lit.len().checked_sub(fence)?).map(String::from)
    }

    fn doc_for(&mut self, indent: usize, doc: &Option<String>, shape: &DocShape, kind: NameKind) {
        if !self.complete_docs && doc.is_none() {
            return;
        }
        let source = doc.as_deref().and_then(|d| self.doc_source(d));
        let text = source.as_deref().or(doc.as_deref()).unwrap_or("");
        let parsed = docstr::parse_doc(text, shape);
        let done = if self.complete_docs { docstr::complete(&parsed, shape, kind) } else { parsed };
        let lines = docstr::render_lines(&done);
        self.docstring(indent, &lines, source.is_none());
        self.after_doc = true;
    }

    // ----- module -----

    fn print_module(&mut self, m: &Module) {
        // a file's header comments (the runtime's `# names:` lines) stay
        // above the module docstring, as the source has them
        let doc_line = m
            .doc
            .as_deref()
            .and_then(|d| self.docs.get(d))
            .map(|(start, _)| self.src[..*start].matches('\n').count() + 1);
        if let Some(line) = doc_line {
            self.flush_comments(line, 1, 0);
            if self.last_src_line > 0 && line > self.last_src_line + 1 {
                self.blank();
            }
        }
        let shape = DocShape::default();
        self.doc_for(0, &m.doc, &shape, NameKind::Param);
        self.after_doc = false;
        self.last_src_line = 1;
        let mut prev_item = false;
        for (i, s) in m.stmts.iter().enumerate() {
            let next_line = m.stmts.get(i + 1).map(|n| n.span.line).unwrap_or(usize::MAX);
            if i == 0 || is_item(s) || prev_item {
                self.separate_item(s.span.line, 1, 0);
            }
            self.print_stmt(s, 0, next_line);
            prev_item = is_item(s);
        }
        self.flush_comments(usize::MAX, 1, 0);
    }

    // ----- blocks -----

    /// Print a suite at `indent`; `end_line` is the line of the next
    /// statement after the block in the enclosing list (comments before
    /// it that are indented into this block are flushed here).
    fn print_block(&mut self, stmts: &[Stmt], indent: usize, end_line: usize) {
        if stmts.is_empty() {
            self.line(indent, "pass");
        }
        for (i, s) in stmts.iter().enumerate() {
            let next_line = stmts.get(i + 1).map(|n| n.span.line).unwrap_or(end_line);
            if is_item(s) && i > 0 {
                self.separate_item(s.span.line, indent * 4 + 1, indent);
            }
            self.print_stmt(s, indent, next_line);
        }
        self.flush_comments(end_line, indent * 4 + 1, indent);
    }

    fn header_then_block(&mut self, indent: usize, src_line: usize, header: &str, body: &[Stmt], end_line: usize) {
        self.stmt_line(indent, src_line, header);
        self.print_block(body, indent + 1, end_line);
    }

    /// A compound statement's header whose value (`if c:`'s condition,
    /// `for x in it:`'s iterable) may be wrapped as a simple statement's
    /// is, then its block.
    fn wrapped_header_then_block(
        &mut self,
        indent: usize,
        src_line: usize,
        header: &str,
        ex: Option<Exploded>,
        body: &[Stmt],
        end_line: usize,
    ) {
        if indent * 4 + header.chars().count() > MAX_WIDTH && ex.is_some() {
            self.wrapped_stmt(indent, src_line, src_line + 1, header, ex);
            // the block follows the header with no blank line, whatever
            // lines the header spanned in the source
            if let Some(first) = body.first() {
                self.last_src_line = self.last_src_line.max(first.span.line.saturating_sub(1));
            }
        } else {
            self.stmt_line(indent, src_line, header);
        }
        self.print_block(body, indent + 1, end_line);
    }

    /// A continuation clause (`elif`/`else`/`except`/`finally`/`case`):
    /// the header line, then its body; the gap between the header and
    /// the body's first statement is never a blank line.
    fn clause(&mut self, indent: usize, header: &str, body: &[Stmt], end_line: usize) {
        self.wrapped_clause(indent, header, None, body, end_line)
    }

    /// A clause whose header's value may be wrapped (`elif`'s condition),
    /// as `if`'s is.
    fn wrapped_clause(&mut self, indent: usize, header: &str, ex: Option<Exploded>, body: &[Stmt], end_line: usize) {
        let first = body.first().map(|s| s.span.line).unwrap_or(self.last_src_line + 1);
        let keyword = header.split(|c: char| c == ' ' || c == ':').next().unwrap_or(header);
        let hl = self.clause_line(keyword, body).unwrap_or(first);
        // the comments above the header are the enclosing block's
        self.flush_comments(hl, indent * 4 + 1, indent);
        // a comment on the header's line stays there; those between it
        // and the body's first statement open the body
        let comment = self.trailing_comment(hl).filter(|_| hl < first);
        match ex.filter(|_| indent * 4 + header.chars().count() > MAX_WIDTH) {
            Some(ex) => {
                let head = match comment {
                    Some(c) => format!("{}  {}", ex.head, c),
                    None => ex.head.clone(),
                };
                self.line(indent, &head);
                let comma = if ex.commas { "," } else { "" };
                for (i, (item, _)) in ex.items.iter().enumerate() {
                    match ex.subs.get(i).and_then(|s| s.as_ref()) {
                        Some(sub) if (indent + 1) * 4 + item.chars().count() + comma.len() > MAX_WIDTH => {
                            self.print_nested(indent + 1, sub, comma)
                        }
                        _ => self.line(indent + 1, &format!("{}{}", item, comma)),
                    }
                }
                self.line(indent, &ex.close);
            }
            None => {
                let text = match comment {
                    Some(c) => format!("{}  {}", header, c),
                    None => header.to_string(),
                };
                self.line(indent, &text);
            }
        }
        self.last_src_line = hl.max(first.saturating_sub(1)).max(self.last_src_line);
        self.after_doc = false;
        self.print_block(body, indent + 1, end_line);
    }

    /// Where a clause starts: its header's line (the end of the block
    /// before it).
    fn clause_start(&self, keyword: &str, body: &[Stmt]) -> Option<usize> {
        self.clause_line(keyword, body).or_else(|| body.first().map(|s| s.span.line))
    }

    /// The source line of the clause header (`else:`, `elif c:`,
    /// `except E:`, `finally:`, `case p:`) that opens `body`: back from
    /// the body's first statement over blank and comment-only lines (the
    /// statement's own line when the header holds it).
    fn clause_line(&self, keyword: &str, body: &[Stmt]) -> Option<usize> {
        let first = body.first()?.span.line;
        let text = |l: usize| self.src.lines().nth(l.checked_sub(1)?).map(str::trim_start);
        let opens = |t: &str| t.strip_prefix(keyword).is_some_and(|r| r.starts_with(' ') || r.starts_with(':'));
        let mut l = first;
        // inside a header written over several lines (`elif (` ... `):`)
        let mut wrapped = false;
        while l > 0 {
            let t = text(l)?;
            if opens(t) {
                return Some(l);
            }
            if l < first && !wrapped && (t.starts_with(')') || t.starts_with(']') || t.starts_with('}')) && t.ends_with(':') {
                wrapped = true;
            } else if l < first && !wrapped && !t.is_empty() && !t.starts_with('#') {
                return None;
            }
            l -= 1;
        }
        None
    }

    // ----- statements -----

    fn print_stmt(&mut self, s: &Stmt, indent: usize, end_line: usize) {
        let line = s.span.line;
        match &s.kind {
            StmtKind::Binding { mutable, private, ty, target, value } => {
                let mut t = String::new();
                if *private {
                    t.push_str("private ");
                }
                if *mutable {
                    t.push_str("var ");
                }
                t.push_str(&self.assign_side(target));
                if let Some(ty) = ty {
                    let _ = write!(t, ": {}", fmt_type(ty));
                }
                let prefix = format!("{} = ", t);
                let _ = write!(t, " = {}", self.assign_side(value));
                let ex = if bare_tuple(value) { None } else { self.explode_or_split(&prefix, value, "") };
                self.wrapped_stmt(indent, line, end_line, &t, ex);
            }
            StmtKind::AugAssign { target, op, value } => {
                let t = format!(
                    "{} {}= {}",
                    self.expr(target, Prec::Lambda),
                    binop_symbol(*op),
                    self.expr(value, Prec::Lambda)
                );
                self.stmt_line(indent, line, &t);
            }
            StmtKind::Del { name } => self.stmt_line(indent, line, &format!("del {}", name)),
            StmtKind::Assert { test, msg } => {
                let mut t = format!("assert {}", self.expr(test, Prec::Lambda));
                let mut suffix = String::new();
                if let Some(m) = msg {
                    suffix = format!(", {}", self.expr(m, Prec::Lambda));
                    t.push_str(&suffix);
                }
                let ex = self.explode_or_split("assert ", test, &suffix);
                self.wrapped_stmt(indent, line, end_line, &t, ex);
            }
            StmtKind::Return { value } => {
                let t = match value {
                    Some(v) => format!("return {}", self.expr(v, Prec::Lambda)),
                    None => "return".to_string(),
                };
                let ex = value.as_ref().and_then(|v| self.explode_or_split("return ", v, ""));
                self.wrapped_stmt(indent, line, end_line, &t, ex);
            }
            StmtKind::Raise { value } => {
                let t = format!("raise {}", self.expr(value, Prec::Lambda));
                let ex = self.explode_or_split("raise ", value, "");
                self.wrapped_stmt(indent, line, end_line, &t, ex);
            }
            StmtKind::Yield { value } => {
                let t = format!("yield {}", self.expr(value, Prec::Lambda));
                self.stmt_line(indent, line, &t);
            }
            StmtKind::Panic { msg } => {
                let t = match msg {
                    Some(m) => format!("panic({})", self.expr(m, Prec::Lambda)),
                    None => "panic()".to_string(),
                };
                self.stmt_line(indent, line, &t);
            }
            StmtKind::Break => self.stmt_line(indent, line, "break"),
            StmtKind::Continue => self.stmt_line(indent, line, "continue"),
            StmtKind::Pass => self.stmt_line(indent, line, "pass"),
            StmtKind::TypeAlias { name, ty } => {
                let text = format!("type {} = {}", name, fmt_type(ty));
                self.stmt_line(indent, line, &text)
            }
            StmtKind::Import { path, alias } => {
                let mut t = format!("import {}", path.join("."));
                if let Some(a) = alias {
                    let _ = write!(t, " as {}", a);
                }
                self.stmt_line(indent, line, &t);
            }
            StmtKind::ImportFrom { path, names } => {
                let ns: Vec<String> = names
                    .iter()
                    .map(|n| match &n.alias {
                        Some(a) => format!("{} as {}", n.name, a),
                        None => n.name.clone(),
                    })
                    .collect();
                // longer than the width (or with comments among the
                // names): the names in parentheses, one a line
                let t = format!("from {} import {}", path.join("."), ns.join(", "));
                let ex = Exploded {
                    head: format!("from {} import (", path.join(".")),
                    items: ns.into_iter().zip(names.iter().map(|n| n.line)).collect(),
                    close: ")".to_string(),
                    commas: true,
                    subs: Vec::new(),
                };
                self.wrapped_stmt(indent, line, end_line, &t, Some(ex));
            }
            StmtKind::Expr { expr } => {
                let t = self.expr(expr, Prec::Lambda);
                let ex = self.explode_or_split("", expr, "");
                self.wrapped_stmt(indent, line, end_line, &t, ex);
            }
            StmtKind::FuncDef(f) => self.print_func(f, indent, line, end_line),
            StmtKind::ClassDef(c) => self.print_class(c, indent, line, end_line),
            StmtKind::EnumDef(e) => self.print_enum(e, indent, line, end_line),
            StmtKind::TraitDef(t) => self.print_trait(t, indent, line, end_line),
            StmtKind::OperatorDef { op, type_params, params, ret, throws, doc, body, decorators } => {
                for d in decorators {
                    self.stmt_line(indent, line, &self.decorator(d));
                }
                let header = format!(
                    "operator {}{}({}){}:",
                    op.symbol(),
                    fmt_type_params(type_params),
                    self.params(params),
                    self.ret_throws(ret, throws)
                );
                self.stmt_line(indent, line, &header);
                let shape = DocShape::of_params(params, ret, throws);
                self.doc_for(indent + 1, doc, &shape, NameKind::Param);
                self.print_block(body, indent + 1, end_line);
            }
            StmtKind::If { cond, body, elifs, orelse } => {
                let header = format!("if {}:", self.expr(cond, Prec::Lambda));
                let ex = self.explode_or_split("if ", cond, ":");
                let first_end = elifs
                    .first()
                    .and_then(|(_, b)| self.clause_start("elif", b))
                    .or_else(|| orelse.as_ref().and_then(|b| self.clause_start("else", b)))
                    .unwrap_or(end_line);
                self.wrapped_header_then_block(indent, line, &header, ex, body, first_end);
                for (i, (c, b)) in elifs.iter().enumerate() {
                    let next_end = elifs
                        .get(i + 1)
                        .and_then(|(_, nb)| self.clause_start("elif", nb))
                        .or_else(|| orelse.as_ref().and_then(|ob| self.clause_start("else", ob)))
                        .unwrap_or(end_line);
                    let header = format!("elif {}:", self.expr(c, Prec::Lambda));
                    let ex = self.explode_or_split("elif ", c, ":");
                    self.wrapped_clause(indent, &header, ex, b, next_end);
                }
                if let Some(b) = orelse {
                    self.clause(indent, "else:", b, end_line);
                }
            }
            StmtKind::While { cond, body } => {
                let header = format!("while {}:", self.expr(cond, Prec::Lambda));
                let ex = self.explode_or_split("while ", cond, ":");
                self.wrapped_header_then_block(indent, line, &header, ex, body, end_line);
            }
            StmtKind::For { targets, mutable, iter, body } => {
                let prefix = format!("for {}{} in ", if *mutable { "var " } else { "" }, targets.join(", "));
                let header = format!("{}{}:", prefix, self.expr(iter, Prec::Lambda));
                let ex = self.explode_or_split(&prefix, iter, ":");
                self.wrapped_header_then_block(indent, line, &header, ex, body, end_line);
            }
            StmtKind::With { items, body } => {
                let its: Vec<String> = items
                    .iter()
                    .map(|it| {
                        format!("{}{} = {}", if it.mutable { "var " } else { "" }, it.name, self.expr(&it.expr, Prec::Lambda))
                    })
                    .collect();
                let header = format!("with {}:", its.join(", "));
                // one item: its value wraps as an `if` condition does
                let ex = match items.as_slice() {
                    [it] => self.explode_or_split(&format!("with {}{} = ", if it.mutable { "var " } else { "" }, it.name), &it.expr, ":"),
                    _ => None,
                };
                self.wrapped_header_then_block(indent, line, &header, ex, body, end_line);
            }
            StmtKind::Try { body, handlers, orelse, finally } => {
                let after_body = handlers
                    .first()
                    .and_then(|h| self.clause_start("except", &h.body))
                    .or_else(|| orelse.as_ref().and_then(|b| self.clause_start("else", b)))
                    .or_else(|| finally.as_ref().and_then(|b| self.clause_start("finally", b)))
                    .unwrap_or(end_line);
                self.header_then_block(indent, line, "try:", body, after_body);
                for (i, h) in handlers.iter().enumerate() {
                    let next_end = handlers
                        .get(i + 1)
                        .and_then(|n| self.clause_start("except", &n.body))
                        .or_else(|| orelse.as_ref().and_then(|b| self.clause_start("else", b)))
                        .or_else(|| finally.as_ref().and_then(|b| self.clause_start("finally", b)))
                        .unwrap_or(end_line);
                    let mut header = "except".to_string();
                    if let Some(t) = &h.ty {
                        let _ = write!(header, " {}", fmt_type(t));
                    }
                    if let Some(n) = &h.name {
                        let _ = write!(header, " as {}", n);
                    }
                    header.push(':');
                    self.clause(indent, &header, &h.body, next_end);
                }
                if let Some(b) = orelse {
                    let next_end = finally
                        .as_ref()
                        .and_then(|fb| self.clause_start("finally", fb))
                        .unwrap_or(end_line);
                    self.clause(indent, "else:", b, next_end);
                }
                if let Some(b) = finally {
                    self.clause(indent, "finally:", b, end_line);
                }
            }
            StmtKind::Match { expr, cases } => {
                let header = format!("match {}:", self.expr(expr, Prec::Lambda));
                self.stmt_line(indent, line, &header);
                for (i, c) in cases.iter().enumerate() {
                    let next_end = cases
                        .get(i + 1)
                        .and_then(|n| self.clause_start("case", &n.body))
                        .unwrap_or(end_line);
                    let mut header = format!("case {}", self.pattern(&c.pattern));
                    if let Some(g) = &c.guard {
                        let _ = write!(header, " if {}", self.expr(g, Prec::Lambda));
                    }
                    header.push(':');
                    self.clause(indent + 1, &header, &c.body, next_end);
                }
            }
            StmtKind::Extern { abi, fns } => {
                let header = format!("extern \"{}\":", escape_str(abi, false));
                self.stmt_line(indent, line, &header);
                for (i, f) in fns.iter().enumerate() {
                    let mut t = format!("fn {}({})", f.name, self.params(&f.params));
                    if let Some(r) = &f.ret {
                        let _ = write!(t, " -> {}", fmt_type(r));
                    }
                    let next = fns.get(i + 1).map_or(end_line, |n| n.span.line);
                    self.member_line(indent + 1, f.span.line, next, &t);
                }
                self.flush_comments(end_line, (indent + 1) * 4 + 1, indent + 1);
            }
            StmtKind::Unsafe { body } => {
                self.header_then_block(indent, line, "unsafe:", body, end_line);
            }
        }
    }

    fn decorator(&self, d: &Decorator) -> String {
        if d.name == crate::c_layout::DECORATOR {
            let packed = d.meta.iter().map(|(k, v)| format!("{} = {}", k, v));
            let options: Vec<String> = packed.chain(d.arg.iter().map(|a| format!("align = {}", fmt_type(a)))).collect();
            return if options.is_empty() { "@c_layout".to_string() } else { format!("@c_layout({})", options.join(", ")) };
        }
        if let (crate::check::decorators::PANICS, [(_, text)]) = (d.name.as_str(), d.meta.as_slice()) {
            let written = self.src.get(d.span.start..d.span.end).and_then(|s| Some(s.split_once('(')?.1.trim_start()));
            let text = written.and_then(|w| match literal_of(w, false, false) {
                Some(lit) => Some(format!("\"{}\"", respell(lit.body, lit.quote))),
                None => literal_of(w, true, false).map(|lit| raw_source(&lit, "r")),
            }).unwrap_or_else(|| format!("\"{}\"", escape_str(text, false)));
            return format!("@{}({})", d.name, text);
        }
        if !d.meta.is_empty() {
            return format!("@{}({})", d.name, d.meta.iter().map(|(k, v)| format!("{}={}", k, json_as_pat(v))).collect::<Vec<_>>().join(", "));
        }
        match &d.arg {
            Some(t) => format!("@{}({})", d.name, fmt_type(t)),
            None => format!("@{}", d.name),
        }
    }

    fn params(&mut self, params: &[Param]) -> String {
        let parts: Vec<String> = params
            .iter()
            .map(|p| match &p.kind {
                ParamKind::SelfRef => "self".to_string(),
                ParamKind::SelfMut => "var self".to_string(),
                ParamKind::SelfOwn => "own self".to_string(),
                ParamKind::Normal { name, ty, default } => {
                    let mut t = name.clone();
                    if let Some(ty) = ty {
                        let _ = write!(t, ": {}", fmt_type(ty));
                    }
                    if let Some(d) = default {
                        let _ = write!(t, " = {}", self.expr(d, Prec::Lambda));
                    }
                    t
                }
            })
            .collect();
        parts.join(", ")
    }

    fn ret_throws(&self, ret: &Option<TypeExpr>, throws: &[TypeExpr]) -> String {
        let mut t = String::new();
        if let Some(r) = ret {
            let _ = write!(t, " -> {}", fmt_type(r));
        }
        if !throws.is_empty() {
            let _ = write!(t, " throws {}", throws.iter().map(fmt_type).collect::<Vec<_>>().join(", "));
        }
        t
    }

    fn print_func(&mut self, f: &FuncDef, indent: usize, line: usize, end_line: usize) {
        for d in &f.decorators {
            self.stmt_line(indent, line, &self.decorator(d));
        }
        let head = format!(
            "{}{}def {}{}(",
            if f.is_export { "export " } else { "" },
            if f.is_async { "async " } else { "" },
            f.name,
            fmt_type_params(&f.type_params),
        );
        let close = format!("){}:", self.ret_throws(&f.ret, &f.throws));
        let header = format!("{}{}{}", head, self.params(&f.params), close);
        if indent * 4 + header.chars().count() > MAX_WIDTH && !f.params.is_empty() {
            // one parameter per line
            let items = f.params.iter().map(|p| (self.params(std::slice::from_ref(p)), line)).collect();
            self.wrapped_stmt(indent, line, line + 1, &header, Some(Exploded { head, items, close, commas: true, subs: Vec::new() }));
        } else {
            self.stmt_line(indent, line, &header);
        }
        let shape = DocShape::of_params(&f.params, &f.ret, &f.throws);
        self.doc_for(indent + 1, &f.doc, &shape, NameKind::Param);
        self.print_block(&f.body, indent + 1, end_line);
    }

    fn print_class(&mut self, c: &ClassDef, indent: usize, line: usize, end_line: usize) {
        let line = self.decorators(&c.decorators, indent, line, "class");
        let header = format!("class {}{}:", c.name, fmt_type_params(&c.type_params));
        self.stmt_line(indent, line, &header);
        let shape = DocShape::of_names(c.fields.iter().map(|f| f.name.clone()).collect());
        self.doc_for(indent + 1, &c.doc, &shape, NameKind::Field);
        let after = c.methods.first().map_or(end_line, |m| m.span.line);
        for (i, f) in c.fields.iter().enumerate() {
            let mut s = String::new();
            if f.private {
                s.push_str("private ");
            }
            s.push_str(&f.name);
            s.push_str(": ");
            s.push_str(&fmt_type(&f.ty));
            if let Some(d) = &f.default {
                s.push_str(" = ");
                s.push_str(&self.expr(d, Prec::Lambda));
            }
            let next = c.fields.get(i + 1).map_or(after, |n| n.span.line);
            self.member_line(indent + 1, f.span.line, next, &s);
        }
        self.print_members(&c.methods, indent + 1, end_line);
    }

    fn print_enum(&mut self, e: &EnumDef, indent: usize, line: usize, end_line: usize) {
        let line = self.decorators(&e.decorators, indent, line, "enum");
        let header = format!("enum {}{}:", e.name, fmt_type_params(&e.type_params));
        self.stmt_line(indent, line, &header);
        let shape = DocShape::of_names(e.variants.iter().map(|v| v.name.clone()).collect());
        self.doc_for(indent + 1, &e.doc, &shape, NameKind::Variant);
        let after = e.methods.first().map_or(end_line, |m| m.span.line);
        for (i, v) in e.variants.iter().enumerate() {
            let t = if v.payload.is_empty() {
                v.name.clone()
            } else {
                format!("{}({})", v.name, v.payload.iter().map(fmt_type).collect::<Vec<_>>().join(", "))
            };
            let next = e.variants.get(i + 1).map_or(after, |n| n.span.line);
            self.member_line(indent + 1, v.span.line, next, &t);
        }
        self.print_members(&e.methods, indent + 1, end_line);
    }

    /// A class's or enum's decorators; the line of its header, which
    /// starts with `keyword`.
    fn decorators(&mut self, decorators: &[Decorator], indent: usize, line: usize, keyword: &str) -> usize {
        for d in decorators {
            self.stmt_line(indent, d.span.line, &self.decorator(d));
        }
        let Some(last) = decorators.last() else { return line };
        let header = |l: &str| l.trim_start().strip_prefix(keyword).is_some_and(|r| r.starts_with([' ', '\t']));
        self.src.lines().skip(last.span.line).position(header).map_or(line, |i| last.span.line + i + 1)
    }

    /// A member of a class, enum, trait or extern block written on one
    /// line: a field, a variant, a signature. Its comments stay at it, the
    /// one after its last source line too.
    fn member_line(&mut self, indent: usize, line: usize, next_line: usize, text: &str) {
        let end = self.stmt_end(line, next_line);
        let shown = |c: &Comment| if c.text.is_empty() { "#".to_string() } else { format!("#{}", c.text) };
        let at = |l: usize| self.comments[self.next_comment..].iter().find(|c| c.line == l);
        let last = if end > line && at(line).is_none() { at(end).map(shown) } else { None };
        match &last {
            Some(c) => self.stmt_line(indent, line, &format!("{}  {}", text, c)),
            None => self.stmt_line(indent, line, text),
        }
        // the comments inside a joined signature follow it
        while let Some(c) = self.comments.get(self.next_comment).filter(|c| c.line <= end).cloned() {
            self.next_comment += 1;
            if c.line < end || last.is_none() {
                self.line(indent, &shown(&c));
            }
        }
        self.last_src_line = end;
    }

    /// Methods of a class/enum body: one blank line before each.
    fn print_members(&mut self, methods: &[Stmt], indent: usize, end_line: usize) {
        for (i, m) in methods.iter().enumerate() {
            let next_line = methods.get(i + 1).map(|n| n.span.line).unwrap_or(end_line);
            self.separate_item(m.span.line, indent * 4 + 1, indent);
            self.print_stmt(m, indent, next_line);
        }
        self.flush_comments(end_line, indent * 4 + 1, indent);
    }

    fn print_trait(&mut self, t: &TraitDef, indent: usize, line: usize, end_line: usize) {
        let header = format!("trait {}{}:", t.name, fmt_type_params(&t.type_params));
        self.stmt_line(indent, line, &header);
        let shape = DocShape::default();
        self.doc_for(indent + 1, &t.doc, &shape, NameKind::Param);
        for (i, item) in t.items.iter().enumerate() {
            let text = match item {
                TraitItem::FuncSig { name, params, ret, throws, .. } => {
                    format!("def {}({}){}", name, self.params(params), self.ret_throws(ret, throws))
                }
                TraitItem::OperatorSig { op, params, ret, throws, .. } => {
                    format!("operator {}({}){}", op.symbol(), self.params(params), self.ret_throws(ret, throws))
                }
            };
            let next = t.items.get(i + 1).map_or(end_line, |n| n.span().line);
            self.member_line(indent + 1, item.span().line, next, &text);
        }
        self.flush_comments(end_line, (indent + 1) * 4 + 1, indent + 1);
    }

    fn pattern(&mut self, p: &Pattern) -> String {
        match p {
            Pattern::Literal(e) => self.expr(e, Prec::Lambda),
            Pattern::Wildcard => "_".to_string(),
            Pattern::Binding(n) => n.clone(),
            Pattern::Variant { name, sub } => {
                if sub.is_empty() {
                    name.clone()
                } else {
                    let subs: Vec<String> = sub.iter().map(|s| self.pattern(s)).collect();
                    format!("{}({})", name, subs.join(", "))
                }
            }
            Pattern::Tuple(ps) => {
                let subs: Vec<String> = ps.iter().map(|s| self.pattern(s)).collect();
                format!("({})", subs.join(", "))
            }
        }
    }

    // ----- expressions -----

    /// Print `e` as an operand of precedence `min`: parenthesized when it
    /// binds looser.
    fn expr(&mut self, e: &Expr, min: Prec) -> String {
        let s = self.expr_raw(e);
        if prec_of(e) < min {
            format!("({})", s)
        } else {
            s
        }
    }

    /// Print `e` as an operand that needs a strictly tighter precedence
    /// (the right operand of a left-associative operator, the left operand
    /// of `**`).
    fn expr_tight(&mut self, e: &Expr, parent: Prec) -> String {
        let s = self.expr_raw(e);
        if prec_of(e) <= parent {
            format!("({})", s)
        } else {
            s
        }
    }

    /// The string or char literal `e` in the source.
    fn literal(&self, e: &Expr, raw: bool, fstring: bool) -> Option<Literal<'_>> {
        literal_of(self.src.get(e.span.start..e.span.end)?, raw, fstring)
    }

    fn expr_raw(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(i) => self.literals.get(&e.span.start).cloned().unwrap_or_else(|| i.to_string()),
            ExprKind::Float(f) => self.literals.get(&e.span.start).cloned().unwrap_or_else(|| {
                let s = format!("{}", f);
                if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") {
                    s
                } else {
                    format!("{}.0", s)
                }
            }),
            ExprKind::Str { value, fstring, raw } => {
                let prefix = format!("{}{}", if *raw { "r" } else { "" }, if *fstring { "f" } else { "" });
                match self.literal(e, *raw, *fstring) {
                    Some(lit) if *raw => raw_source(&lit, &prefix),
                    Some(lit) if *fstring => fstring_source(&lit),
                    Some(lit) => format!("\"{}\"", respell(lit.body, lit.quote)),
                    None => format!("{}\"{}\"", prefix, if *raw { value.clone() } else { escape_str(value, false) }),
                }
            }
            ExprKind::Char(c) => match self.literal(e, false, false) {
                Some(lit) if !lit.body.contains('\n') => format!("'{}'", lit.body),
                _ => format!("'{}'", escape_char(*c)),
            },
            ExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            ExprKind::None => "none".to_string(),
            ExprKind::Name(n) => n.clone(),
            ExprKind::List(items) => {
                let parts: Vec<String> = items.iter().map(|x| self.expr(x, Prec::Lambda)).collect();
                format!("[{}]", parts.join(", "))
            }
            ExprKind::Tuple(items) => {
                let parts: Vec<String> = items.iter().map(|x| self.expr(x, Prec::Lambda)).collect();
                if parts.len() == 1 {
                    format!("({},)", parts[0])
                } else {
                    format!("({})", parts.join(", "))
                }
            }
            ExprKind::Dict(entries) => {
                let parts: Vec<String> = entries
                    .iter()
                    .map(|(k, v)| format!("{}: {}", self.expr(k, Prec::Lambda), self.expr(v, Prec::Lambda)))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
            ExprKind::Set(items) => {
                let parts: Vec<String> = items.iter().map(|x| self.expr(x, Prec::Lambda)).collect();
                format!("{{{}}}", parts.join(", "))
            }
            ExprKind::ListComp { elt, targets, iter, cond } => {
                let mut t = format!("[{} for {} in {}", self.expr(elt, Prec::Lambda), targets.join(", "), self.expr(iter, Prec::Or));
                if let Some(c) = cond {
                    let _ = write!(t, " if {}", self.expr(c, Prec::Or));
                }
                t.push(']');
                t
            }
            ExprKind::DictComp { key, value, targets, iter, cond } => {
                let mut t = format!(
                    "{{{}: {} for {} in {}",
                    self.expr(key, Prec::Lambda),
                    self.expr(value, Prec::Lambda),
                    targets.join(", "),
                    self.expr(iter, Prec::Or)
                );
                if let Some(c) = cond {
                    let _ = write!(t, " if {}", self.expr(c, Prec::Or));
                }
                t.push('}');
                t
            }
            ExprKind::BinOp { op, left, right } => {
                let p = prec_of(e);
                if *op == BinOp::Pow {
                    // right-associative; the left operand must bind tighter
                    // (`-2 ** 2` is `-(2 ** 2)`: a unary left operand needs
                    // parens)
                    let l = self.expr_tight(left, Prec::Pow);
                    let r = self.expr(right, Prec::Unary);
                    format!("{} ** {}", l, r)
                } else {
                    let l = self.expr(left, p);
                    let r = self.expr_tight(right, p);
                    format!("{} {} {}", l, binop_symbol(*op), r)
                }
            }
            ExprKind::UnaryOp { op, operand } => {
                let sym = match op {
                    UnOp::Neg => "-",
                    UnOp::Pos => "+",
                    UnOp::BitNot => "~",
                };
                format!("{}{}", sym, self.expr(operand, Prec::Unary))
            }
            ExprKind::BoolOp { op, values } => {
                let p = prec_of(e);
                let sym = match op {
                    BoolOp::And => " and ",
                    BoolOp::Or => " or ",
                };
                let parts: Vec<String> = values.iter().map(|v| self.expr(v, p)).collect();
                parts.join(sym)
            }
            ExprKind::Not(inner) => format!("not {}", self.expr(inner, Prec::Not)),
            ExprKind::Compare { ops, operands } => {
                let mut t = self.expr(&operands[0], Prec::Range);
                for (op, rhs) in ops.iter().zip(operands[1..].iter()) {
                    let _ = write!(t, " {} {}", compop_symbol(*op), self.expr(rhs, Prec::Range));
                }
                t
            }
            // operands one level tighter: `..` does not chain
            ExprKind::Range { lo, hi } => format!("{}..{}", self.expr(lo, Prec::BitOr), self.expr(hi, Prec::BitOr)),
            ExprKind::Match { subject, arms } => {
                let mut out = format!("match {}:", self.expr(subject, Prec::Lambda));
                for a in arms {
                    let _ = write!(out, "\n{}case {}", INDENT, self.pattern(&a.pattern));
                    if let Some(g) = &a.guard {
                        let _ = write!(out, " if {}", self.expr(g, Prec::Lambda));
                    }
                    let _ = write!(out, ": {}", self.expr(&a.value, Prec::Lambda));
                }
                out
            }
            ExprKind::TryExpr { body, error, fallback } => match error {
                Some(t) => format!("try {} except {} then {}", self.expr(body, Prec::Or), fmt_type(t), self.expr(fallback, Prec::Cond)),
                None => format!("try {} except {}", self.expr(body, Prec::Or), self.expr(fallback, Prec::Cond)),
            },
            ExprKind::Cond { test, body, orelse } => format!(
                "{} if {} else {}",
                self.expr(body, Prec::Or),
                self.expr(test, Prec::Or),
                self.expr(orelse, Prec::Cond)
            ),
            ExprKind::Lambda { params, var_params, body, move_ } => {
                let kw = if *move_ { "move lambda" } else { "lambda" };
                if params.is_empty() {
                    format!("{}: {}", kw, self.expr(body, Prec::Lambda))
                } else {
                    let shown: Vec<String> =
                        params.iter().map(|p| if var_params.contains(p) { format!("var {}", p) } else { p.clone() }).collect();
                    format!("{} {}: {}", kw, shown.join(", "), self.expr(body, Prec::Lambda))
                }
            }
            ExprKind::Call { func, args, keywords } => {
                let f = self.expr(func, Prec::Postfix);
                let mut parts: Vec<String> = args.iter().map(|a| self.expr(a, Prec::Lambda)).collect();
                for (k, v) in keywords {
                    parts.push(format!("{} = {}", k, self.expr(v, Prec::Lambda)));
                }
                format!("{}({})", f, parts.join(", "))
            }
            ExprKind::Attr { value, name } => format!("{}.{}", self.expr(value, Prec::Postfix), name),
            ExprKind::Index { value, index } => {
                // a tuple index without its parentheses: `f[8, 2]`
                let idx = match &index.kind {
                    ExprKind::Tuple(xs) if xs.len() > 1 => xs.iter().map(|x| self.expr(x, Prec::Lambda)).collect::<Vec<_>>().join(", "),
                    _ => self.expr(index, Prec::Lambda),
                };
                format!("{}[{}]", self.expr(value, Prec::Postfix), idx)
            }
            ExprKind::SliceItem { lower, upper } => {
                let lo = lower.as_ref().map(|x| self.expr(x, Prec::Lambda)).unwrap_or_default();
                let hi = upper.as_ref().map(|x| self.expr(x, Prec::Lambda)).unwrap_or_default();
                format!("{}:{}", lo, hi)
            }
            ExprKind::Slice { value, lower, upper } => {
                let v = self.expr(value, Prec::Postfix);
                let lo = lower.as_ref().map(|x| self.expr(x, Prec::Lambda)).unwrap_or_default();
                let hi = upper.as_ref().map(|x| self.expr(x, Prec::Lambda)).unwrap_or_default();
                format!("{}[{}:{}]", v, lo, hi)
            }
            ExprKind::Move { name } => format!("move {}", name),
            ExprKind::Await { expr } => format!("await {}", self.expr(expr, Prec::Await)),
            ExprKind::Spawn { expr } => format!("spawn {}", self.expr(expr, Prec::Postfix)),
            ExprKind::Propagate(inner) => format!("{}?", self.expr(inner, Prec::Postfix)),
            // the programmer's parentheses are kept (gofmt attitude): a
            // Paren node binds like a primary
            ExprKind::Paren(inner) => format!("({})", self.expr(inner, Prec::Lambda)),
        }
    }
}

#[cfg(test)]
mod tests {
    /// A constraint's `null` becomes `None` as a whole token only.
    #[test]
    fn json_null_whole_token() {
        assert_eq!(super::json_as_pat("[null,1]"), "[None, 1]");
        assert_eq!(super::json_as_pat("nullx"), "nullx");
        assert_eq!(super::json_as_pat("anull"), "anull");
        assert_eq!(super::json_as_pat("\"null\""), "\"null\"");
    }

    use super::*;

    /// A file with `\r\n` line ends formats as the same file with `\n`,
    /// and keeps its line ends when asked to; its byte order mark always.
    #[test]
    fn a_file_keeps_its_form() {
        let src = "\"\"\"M.\n\nMore.\n\"\"\"\n\ndef  f( ):\n    \"\"\"F.\"\"\"\n    var s = \"\"\"a\nb\"\"\"\n    print(s)  # é\n";
        let formatted = format_source(src).unwrap();
        assert_ne!(formatted, src);
        let (text, form) = read_form(&src.replace('\n', "\r\n"), true);
        assert!(form.crlf && !form.mark && text == src);
        assert_eq!(with_form(format_source(&text).unwrap(), form), formatted.replace('\n', "\r\n"));
        for line_ends in [false, true] {
            let (text, form) = read_form(&format!("\u{feff}{}", src), line_ends);
            assert!(form.mark && !form.crlf && text == src);
            assert_eq!(with_form(format_source(&text).unwrap(), form), format!("\u{feff}{}", formatted));
        }
        let (text, form) = read_form("\u{feff}a\r\nb\r\n", true);
        assert_eq!((text.as_str(), form), ("a\nb\n", Form { mark: true, crlf: true }));
        assert_eq!(with_form(text, form), "\u{feff}a\r\nb\r\n");
        for (given, keep) in [("a\nb\r\n", true), ("a", true), ("", true), ("a\r\n", false)] {
            assert_eq!(read_form(given, keep), (given.to_string(), Form::default()));
        }
        let md = "# T\n\n```pat\nx  = 1\n```\n";
        let (text, form) = read_form(&md.replace('\n', "\r\n"), true);
        assert_eq!(with_form(format_markdown(&text).0, form), "# T\r\n\r\n```pat\r\nx = 1\r\n```\r\n");
    }

    /// Every example is as the formatter writes it (and so formatting
    /// it again changes nothing).
    #[test]
    fn the_examples_are_formatted() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "pat"))
            .collect();
        files.sort();
        assert!(!files.is_empty());
        let mut unformatted = Vec::new();
        for path in &files {
            let src = std::fs::read_to_string(path).unwrap();
            let out = format_source(&src).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
            if out != src {
                unformatted.push(path.file_name().unwrap().to_string_lossy().to_string());
            }
        }
        assert!(unformatted.is_empty(), "not formatted (run patfmt -w): {}", unformatted.join(", "));
    }

    /// A summary wrapped onto a line starting with a parameter's name is
    /// left as written (fixed bug: the line was taken for the entry and
    /// the real entry tagged "[not a parameter]").
    /// Formatting is idempotent where the fuzzer (fuzz/, target `fmt`)
    /// found it was not: a marker added to a docstring line is not added
    /// again, a `throws` line naming a qualified type is one, and an
    /// f-string whose format spec holds a quote stays an f-string that
    /// lexes.
    #[test]
    fn formatting_twice_changes_nothing() {
        for src in [
            "\"\"\"P\n\nthrows V:\"\"\"\n",
            "\"\"\"M.\"\"\"\n\ndef f():\n    \"\"\"F.\n\n    returns: x.\n    \"\"\"\n    pass\n",
            "def a()throws r.r:s\n",
            "r\nf\"\"\"{:\"}\"\"\"\n",
            "x = f\"\"\"a{y:\n}b\"\"\"\n",
            "class T:\n ansi:l\n ansi:l\n",
        ] {
            let once = format_source(src).unwrap();
            crate::parser::parse(crate::lexer::lex(&once).unwrap()).unwrap();
            assert_eq!(format_source(&once).unwrap(), once, "from {:?}", src);
        }
        assert_eq!(format_source("r\nf\"\"\"{:\"}\"\"\"\n").unwrap(), "\"\"\"TODO\"\"\"\n\nr\nf\"\"\"{:\"}\"\"\"\n");
        assert!(format_source("\"\"\"P\n\nthrows V:\"\"\"\n").unwrap().contains("throws V: [not declared]\n"));
    }

    /// The escapes of the control characters stay, an unknown one too.
    #[test]
    fn escapes_round_trip() {
        let src = "\"\"\"D.\"\"\"\n\ndef f():\n    \"\"\"F.\"\"\"\n    var s = \"\\a\\b\\v\\f\\x001\\0\\q\"\n    var c = '\\v'\n    var t = f\"\\b{s}\\x007\"\n";
        let want = "\"\"\"D.\"\"\"\n\ndef f():\n    \"\"\"F.\"\"\"\n    var s = \"\\a\\b\\v\\f\\x001\\0\\q\"\n    var c = '\\v'\n    var t = f\"\\b{s}\\x007\"\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        let strs = |src: &str| -> Vec<crate::lexer::TokenKind> {
            crate::lexer::lex(src).unwrap().into_iter().map(|t| t.kind).filter(|k| matches!(k, crate::lexer::TokenKind::StrLit { .. } | crate::lexer::TokenKind::CharLit(_))).collect()
        };
        assert_eq!(strs(src), strs(&out));
    }

    fn literals(src: &str) -> Vec<crate::lexer::TokenKind> {
        use crate::lexer::TokenKind as T;
        crate::lexer::lex(src).unwrap().into_iter().map(|t| t.kind).filter(|k| matches!(k, T::StrLit { .. } | T::CharLit(_))).collect()
    }

    /// Each escape is kept as written, and so is a character written as
    /// itself, whatever the quotes were: formatting never puts an invisible
    /// character where the source spells it.
    #[test]
    fn escapes_are_kept_as_written() {
        let one = |lit: &str| {
            let out = format_source(&format!("\"\"\"D.\"\"\"\n\nX = {}\n", lit)).unwrap();
            out.strip_prefix("\"\"\"D.\"\"\"\n\nX = ").unwrap().trim_end_matches('\n').to_string()
        };
        let codes = r"\u202e \u200b \u0080 \ue000 \x7f \u00a0 \ufeff \u2028 \U0001F600 \x41 \101 \t \q";
        let kept = [
            format!("\"{}\"", codes),
            format!("f\"{} {{x}} {{{{}}}}\"", codes),
            r"'\u202e'".to_string(),
            r"'\x41'".to_string(),
            "'\u{200b}'".to_string(),
            "\"\u{202e} a\tb \u{e9}\"".to_string(),
            // a raw string that holds a double quote keeps its own
            r#"r'a"b\'"#.to_string(),
        ];
        for lit in &kept {
            assert_eq!(&one(lit), lit);
        }
        assert_eq!(one(&format!("'''{}'''", codes)), format!("\"{}\"", codes));
        assert_eq!(one("\"\"\"a\nb \\u200b \"c\" \\\"\"\"\""), r#""a\nb \u200b \"c\" \"""#);
        assert_eq!(one(r#"f'{d["k"]} \u200b \' "'"#), r#"f"{d["k"]} \u200b ' \"""#);
        assert_eq!(one("\"\\1\\\n2\""), r#""\0012""#);
        assert_eq!(one(r"r'a\'"), "r\"a\\\"");
    }

    /// Literals of random pieces, in every kind of quotes: the formatted
    /// source reads as the same tokens, and formats to itself.
    #[test]
    fn random_literals_keep_their_text() {
        let pieces = [
            "a", " ", "1", "7", "\"", "'", r"\n", r"\u202e", r"\x07", r"\0", r"\12", r"\\", r"\'", "\\\"", r"\q", "\\\n", "\n", "\t", "\u{200b}", "\u{e9}", "{{", "}}", "{x}",
            "{d[\"k\"]:>4}",
        ];
        let mut seed = 7u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(11634580027462260723);
            (seed >> 33) as usize % n
        };
        let mut read = 0;
        for _ in 0..20000 {
            let prefix = ["", "", "f", "r", "rf"][next(5)];
            let quote = ["\"", "'", "\"\"\"", "'''"][next(4)];
            let body: String = (0..next(7)).map(|_| pieces[next(pieces.len())]).collect();
            let src = format!("\"\"\"D.\"\"\"\n\nX = {}{}{}{}\n", prefix, quote, body, quote);
            let Ok(once) = format_source(&src) else { continue };
            read += 1;
            assert_eq!(literals(&src), literals(&once), "{:?} -> {:?}", src, once);
            assert_eq!(format_source(&once).unwrap(), once, "from {:?}", src);
        }
        assert!(read > 5000, "{}", read);
    }

    #[test]
    fn keeps_a_wrapped_summary_line_starting_with_a_parameter_name() {
        let src = "\"\"\"Doc.\"\"\"\n\ndef f(visits: int) -> int:\n    \"\"\"Count, as `g` counts its\n    visits: one a call.\n\n    visits: the visits so far.\n    returns: one more.\n    \"\"\"\n    return visits + 1\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    #[test]
    fn keeps_comments_and_literal_spellings() {
        let src = "\"\"\"Doc.\"\"\"\n\n# a leading comment\n\ndef f():\n    \"\"\"F.\"\"\"\n    var x = 0xFF  # hex\n    # own line in the body\n    var y = 1e-9\n    return x\n\n# trailing comment\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn normalizes_layout() {
        let src = "'''Doc.'''\ndef f(a:int,b:int)->int:\n    '''Add.\n\n    a, b: the terms.\n    returns: the sum.\n    '''\n    return a+b*2\nclass P:\n    x:int\n    def get(self)->int:\n        \"\"\"Get.\n\n        returns: x.\n        \"\"\"\n        return self.x\n";
        let out = format_source(src).unwrap();
        let want = "\"\"\"Doc.\"\"\"\n\ndef f(a: int, b: int) -> int:\n    \"\"\"Add.\n\n    a, b: the terms.\n    returns: the sum.\n    \"\"\"\n    return a + b * 2\n\nclass P:\n    \"\"\"TODO\n\n    x: TODO\n    \"\"\"\n    x: int\n\n    def get(self) -> int:\n        \"\"\"Get.\n\n        returns: x.\n        \"\"\"\n        return self.x\n";
        assert_eq!(out, want);
    }

    #[test]
    fn parenthesizes_by_precedence() {
        let src = "\"\"\"D.\"\"\"\n\ndef f():\n    \"\"\"F.\"\"\"\n    var a = (1 + 2) * 3 - (4 - 5)\n    var b = -(2 ** 2) + (-2) ** 2\n    var c = not (x and y) or z\n    var d = (a if b else c) + 1\n    var e = spawn (xs.len() + k)\n    var g = (lambda x: x)(1)\n    var h = 2 ** 3 ** 2\n";
        let out = format_source(src).unwrap();
        assert!(out.contains("(1 + 2) * 3 - (4 - 5)"), "{}", out);
        assert!(out.contains("-(2 ** 2) + (-2) ** 2"), "{}", out);
        assert!(out.contains("not (x and y) or z"), "{}", out);
        assert!(out.contains("(a if b else c) + 1"), "{}", out);
        assert!(out.contains("spawn (xs.len() + k)"), "{}", out);
        assert!(out.contains("(lambda x: x)(1)"), "{}", out);
        assert!(out.contains("2 ** 3 ** 2"), "{}", out);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// Three cases a FASTQ toolkit met: a comment opening a
    /// clause's body stays in it, and one on the clause's line stays
    /// there; a docstring keeps its escapes as written; a summary of
    /// several lines, a continued parameter line and a module's
    /// `usage:` line are kept as written. All stable.
    #[test]
    fn clause_comments_docstring_escapes_and_paragraphs() {
        let src = "\"\"\"M.\n\nusage: pat run m.pat <file>\n\"\"\"\n\ndef sign(x: int) -> int:\n    \"\"\"The sign of a number, as an integer: one when positive,\n    zero or minus one otherwise.\n\n    x: the number, any integer the caller\n        has at hand.\n    returns: 1, 0 or -1.\n    \"\"\"\n    if x > 0:\n        return 1\n    elif x == 0:  # zero\n        # the zero case\n        return 0\n    else:\n        # the other case\n        return -1\n\ndef crlf(s: str) -> str:\n    \"\"\"Ends `s` with `\\r\\n`, after a tab `\\t`.\n\n    s: the line.\n    returns: the line and `\\r\\n`.\n    \"\"\"\n    try:\n        return s + \"\\r\\n\"\n    except ValueError:\n        # never\n        return s\n\ndef f():\n    \"\"\"A summary that runs\n    over two lines.\"\"\"\n    match 1:\n        case 1:\n            # one\n            pass\n        case _:\n            # any\n            pass\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// A comment directly above an item stays attached to it; one
    /// separated by a blank line stays with what precedes.
    #[test]
    fn leading_comments_stay_attached() {
        let src = "\"\"\"M.\"\"\"\n\n# about x\nx = 1\n\n# about f\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n";
        assert_eq!(format_source(src).unwrap(), src);
        let src = "\"\"\"M.\"\"\"\n\nfrom std.task import par_map\n# a note\n\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// A comment in a class, enum, trait or extern block stays at its
    /// field, variant or signature, a second formatting changes nothing.
    #[test]
    fn comments_stay_at_the_members_of_a_block() {
        // the module docstring is its own, whatever another's text
        let head = "# a file's header\n\n\"\"\"M.\"\"\"\n\n";
        let method = "    def m(self) -> int:  # on m\n        \"\"\"M.\n\n        returns: one.\n        \"\"\"\n        return 1\n        # the end of m\n";
        let block = |open: &str, doc: &str, a: &str, b: &str, tail: &str| {
            format!(
                "{head}# above\n{open}  # on the block\n{doc}    # the first's\n    # and more\n    {a}  # on a\n\n    # a group's\n\n    # before b\n    {b}\n    # after b\n{tail}    # the end\n\n# above x\nx = 1\n"
            )
        };
        let methods = format!("\n    # above m\n{}", method);
        for src in [
            block("trait T:", "    \"\"\"T.\"\"\"\n", "def f(self) -> int throws ValueError", "operator +(self, o: int) -> Self", ""),
            block("extern \"C\":", "", "fn abs(x: int32) -> int32", "fn labs(x: int) -> int", ""),
            block("class C:", "    \"\"\"C.\n\n    a: the first.\n    b: the second.\n    \"\"\"\n", "a: int", "private b: int = 2", &methods),
            block("@clone\nclass C:", "    \"\"\"C.\n\n    a: the first.\n    b: the second.\n    \"\"\"\n", "a: int", "b: int", ""),
            block("enum E:", "    \"\"\"E.\n\n    A: the first.\n    B: the second.\n    \"\"\"\n", "A", "B(int)", &methods),
        ] {
            assert_eq!(format_source(&src).unwrap(), src);
        }
        // a signature written on several lines is joined, the comments
        // inside it after it
        let src = "\"\"\"M.\"\"\"\n\ntrait T:\n    \"\"\"T.\"\"\"\n    def f(\n        self,\n        a: int,  # inside\n    ) -> int\n    # before g\n    def g(\n        # its self\n        self,\n    )  # on g\n";
        let want = "\"\"\"M.\"\"\"\n\ntrait T:\n    \"\"\"T.\"\"\"\n    def f(self, a: int) -> int\n    # inside\n    # before g\n    def g(self)  # on g\n    # its self\n";
        assert_eq!(format_source(src).unwrap(), want);
        assert_eq!(format_source(want).unwrap(), want);
    }

    /// The ```pat blocks of a Markdown file are formatted as snippets
    /// (no docstring added); every other byte is kept; a block that
    /// does not parse is kept and reported at its Markdown line.
    #[test]
    fn markdown_formats_only_pat_blocks() {
        let md = "# Titre\n\nTexte `x=1`.\n\n```pat\n# un commentaire\nvar x=2\nl = [0,1]\n```\n\n```python\nx=1\n```\n\n  ~~~~ pat extra\n  def f(x: int) -> int:\n      return x*2\n  ~~~~\n\n```pat\nvar = 3\n```\n";
        let (out, errors) = format_markdown(md);
        let want = "# Titre\n\nTexte `x=1`.\n\n```pat\n# un commentaire\nvar x = 2\nl = [0, 1]\n```\n\n```python\nx=1\n```\n\n  ~~~~ pat extra\n  def f(x: int) -> int:\n      return x * 2\n  ~~~~\n\n```pat\nvar = 3\n```\n";
        assert_eq!(out, want);
        assert_eq!(errors.len(), 1, "{:?}", errors);
        assert!(errors[0].starts_with("21:"), "{:?}", errors);
        assert_eq!(format_markdown(&out).0, out);
        let (out, errors) = format_markdown("text\n```pat\nx=1\n");
        assert_eq!(out, "text\n```pat\nx=1\n");
        assert!(errors[0].contains("unclosed"), "{:?}", errors);
    }

    /// A statement longer than the width, or holding comments, is written
    /// one element per line (a call's arguments, a literal's elements, a
    /// signature's parameters), with its comments in place; a short one
    /// is joined. The result is stable.
    #[test]
    fn long_statements_wrap_and_keep_their_comments() {
        let src = "\"\"\"Wrapping.\"\"\"\n\ndef configure(name: str, verbose: bool, depth: int, retries: int, timeout: float, label: str) -> str:\n    \"\"\"Configure.\n\n    name: n.\n    verbose: v.\n    depth: d.\n    retries: r.\n    timeout: t.\n    label: l.\n    returns: s.\n    \"\"\"\n    return name\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var settings = configure(\"a-rather-long-service-name\", true, 3, retries = 5, timeout = 2.5, label = \"primary\")\n    var names = [\"alpha\", \"beta\", \"gamma\", \"delta\", \"epsilon\", \"zeta\", \"eta\", \"theta\", \"iota\", \"kappa\", \"lambda-x\"]\n    var short = configure(\n        \"s\", false, 1, 2, 1.0, \"x\"\n    )\n    var commented = configure(\n        \"c\",  # the name\n        # verbosity follows\n        false,\n        1,\n        2,\n        1.0,\n        \"x\",  # last\n    )\n    print(settings, names, short, commented)\n";
        let want = "\"\"\"Wrapping.\"\"\"\n\ndef configure(\n    name: str,\n    verbose: bool,\n    depth: int,\n    retries: int,\n    timeout: float,\n    label: str,\n) -> str:\n    \"\"\"Configure.\n\n    name: n.\n    verbose: v.\n    depth: d.\n    retries: r.\n    timeout: t.\n    label: l.\n    returns: s.\n    \"\"\"\n    return name\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var settings = configure(\n        \"a-rather-long-service-name\",\n        true,\n        3,\n        retries = 5,\n        timeout = 2.5,\n        label = \"primary\",\n    )\n    var names = [\n        \"alpha\",\n        \"beta\",\n        \"gamma\",\n        \"delta\",\n        \"epsilon\",\n        \"zeta\",\n        \"eta\",\n        \"theta\",\n        \"iota\",\n        \"kappa\",\n        \"lambda-x\",\n    ]\n    var short = configure(\"s\", false, 1, 2, 1.0, \"x\")\n    var commented = configure(\n        \"c\",  # the name\n        # verbosity follows\n        false,\n        1,\n        2,\n        1.0,\n        \"x\",  # last\n    )\n    print(settings, names, short, commented)\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// An import list longer than the width, or with comments among its
    /// names, is written in parentheses, one name a line with a trailing
    /// comma; a shorter one without comments is joined on one line. The
    /// result is stable.
    #[test]
    fn long_import_lists_wrap_in_parentheses() {
        let src = "\"\"\"Imports.\"\"\"\n\nfrom std.math import (\n    floor,\n    sqrt as root,\n)\nfrom std.math import (\n    ceil,  # up\n    # the next\n    trunc\n)\nfrom std.math import cos, sin, tan, atan, atan2, asin, acos, exp, log, log2, log10, sinh, cosh, tanh, hypot\n";
        let want = "\"\"\"Imports.\"\"\"\n\nfrom std.math import floor, sqrt as root\nfrom std.math import (\n    ceil,  # up\n    # the next\n    trunc,\n)\nfrom std.math import (\n    cos,\n    sin,\n    tan,\n    atan,\n    atan2,\n    asin,\n    acos,\n    exp,\n    log,\n    log2,\n    log10,\n    sinh,\n    cosh,\n    tanh,\n    hypot,\n)\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// A long compound header wraps its bracketed value as a statement
    /// does, a long condition or operator chain goes one operand per line
    /// in parentheses, each after its operator; read back, the same.
    #[test]
    fn long_headers_and_operator_chains_wrap() {
        let src = "\"\"\"Chains.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var first_value = 1\n    if compute_something(first_value, first_value + 1, first_value + 2, first_value + 3) > 5 and first_value < 10:\n        print(1)\n    for item in [compute_something(first_value, 2, 3, 4), compute_something(5, 6, 7, first_value), 9]:\n        print(item)\n    var total = first_value * 1000 + first_value * 100 + first_value * 10 + first_value + first_value * 7 - 3\n    return (alpha_value_long or beta_value_long) and gamma_value_long and delta_value_long and epsilon_value\n";
        let want = "\"\"\"Chains.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var first_value = 1\n    if (\n        compute_something(first_value, first_value + 1, first_value + 2, first_value + 3) > 5\n        and first_value < 10\n    ):\n        print(1)\n    for item in [\n        compute_something(first_value, 2, 3, 4),\n        compute_something(5, 6, 7, first_value),\n        9,\n    ]:\n        print(item)\n    var total = (\n        first_value * 1000\n        + first_value * 100\n        + first_value * 10\n        + first_value\n        + first_value * 7\n        - 3\n    )\n    return (\n        (alpha_value_long or beta_value_long)\n        and gamma_value_long\n        and delta_value_long\n        and epsilon_value\n    )\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// An `elif` wraps as `if` does, its header comment kept on the
    /// first line; a long comparison goes one operand per line.
    #[test]
    fn long_elif_and_comparisons_wrap() {
        let src = "\"\"\"Elif.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    if x > 3:\n        print(0)\n    elif compute_something(first_value, first_value + 1, first_value + 2, first_value + 3) > 5 and first_value < 10:  # why\n        print(1)\n    else:\n        print(3)\n    ok = compute_something(first_value, first_value + 1, first_value + 2) == compute_other(first_value, 77)\n";
        let want = "\"\"\"Elif.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    if x > 3:\n        print(0)\n    elif (  # why\n        compute_something(first_value, first_value + 1, first_value + 2, first_value + 3) > 5\n        and first_value < 10\n    ):\n        print(1)\n    else:\n        print(3)\n    ok = (\n        compute_something(first_value, first_value + 1, first_value + 2)\n        == compute_other(first_value, 77)\n    )\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// An element too long for its line is exploded in turn; `assert`,
    /// `raise` and a one-item `with` header wrap as other statements do.
    #[test]
    fn nested_elements_assert_raise_and_with_wrap() {
        let src = "\"\"\"Nested.\"\"\"\n\ndef main():\n    \"\"\"Check.\"\"\"\n    var table = build_table(load_rows(\"a-rather-long-file-name.csv\", delimiter = \",\", header = true, skip = 2), columns = [\"sample\", \"reads\", \"mapped\"], sort_by = \"reads\")\n    assert compute_something(first_value, first_value + 1, first_value + 2) == compute_other(first_value, 77), \"the totals differ\"\n    raise ValueError(f\"the configuration file {path} has an invalid entry at line {line_number}: {entry_text}\")\n    with var handle = open_resource(\"a-rather-long-resource-name-for-testing\", mode = \"read-write\", retries = 3):\n        print(handle)\n    var cfg = {\"alpha\": compute_something_long(first_value, second_value, third_value, fourth_value, fifth), \"b\": 2}\n";
        let want = "\"\"\"Nested.\"\"\"\n\ndef main():\n    \"\"\"Check.\"\"\"\n    var table = build_table(\n        load_rows(\"a-rather-long-file-name.csv\", delimiter = \",\", header = true, skip = 2),\n        columns = [\"sample\", \"reads\", \"mapped\"],\n        sort_by = \"reads\",\n    )\n    assert (\n        compute_something(first_value, first_value + 1, first_value + 2)\n        == compute_other(first_value, 77)\n    ), \"the totals differ\"\n    raise ValueError(\n        f\"the configuration file {path} has an invalid entry at line {line_number}: {entry_text}\",\n    )\n    with var handle = open_resource(\n        \"a-rather-long-resource-name-for-testing\",\n        mode = \"read-write\",\n        retries = 3,\n    ):\n        print(handle)\n    var cfg = {\n        \"alpha\": compute_something_long(\n            first_value,\n            second_value,\n            third_value,\n            fourth_value,\n            fifth,\n        ),\n        \"b\": 2,\n    }\n";
        let out = format_source(src).unwrap();
        assert_eq!(out, want);
        assert_eq!(format_source(&out).unwrap(), out);
    }

    /// A lambda's `var` parameters print back as written.
    #[test]
    fn lambda_var_parameters_round_trip() {
        let src = "\"\"\"L.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var f = lambda var g: g.get(x)\n    var h = move lambda var g, n: g.put(n)\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// A function type's parameter modes print back as written.
    #[test]
    fn function_type_modes_round_trip() {
        let src = "\"\"\"L.\"\"\"\n\ndef apply(f: fn(var Ctr, int) -> int, g: fn(own list[int]) -> none) -> fn(var str) -> none:\n    \"\"\"Apply.\n\n    f: f.\n    g: g.\n    returns: h.\n    \"\"\"\n    var h: fn(var str) -> none = lambda var s: s.append(\"x\")\n    return h\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// A static method and a `Default` impl print back as written.
    #[test]
    fn static_methods_round_trip() {
        let src = "\"\"\"S.\"\"\"\n\nclass C:\n    \"\"\"C.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    @staticmethod\n    def make(n: int) -> C:\n        \"\"\"Make.\n\n        n: n.\n        returns: it.\n        \"\"\"\n        return C(n)\n\n    @trait(Default)\n    @staticmethod\n    def default() -> C:\n        \"\"\"Zero.\n\n        returns: it.\n        \"\"\"\n        return C.make(0)\n\ndef zero[V: Default]() -> V:\n    \"\"\"Zero.\n\n    returns: it.\n    \"\"\"\n    return V.default()\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// Type parameter defaults print back as written.
    #[test]
    fn type_parameter_defaults_round_trip() {
        let src = "\"\"\"D.\"\"\"\n\nclass Graph[V: Clone + Eq = CellVal]:\n    \"\"\"G.\n\n    v: v.\n    \"\"\"\n    v: V\n\nclass Pair[A, B = A]:\n    \"\"\"P.\n\n    a: a.\n    b: b.\n    \"\"\"\n    a: A\n    b: B\n\ndef empty[T = str]() -> list[T]:\n    \"\"\"E.\n\n    returns: it.\n    \"\"\"\n    return []\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// Explicit type arguments of a constructor and a generic function
    /// print back as written.
    #[test]
    fn explicit_type_arguments_round_trip() {
        let src = "\"\"\"D.\"\"\"\n\ndef main():\n    \"\"\"M.\"\"\"\n    var g = Graph[CellVal]({}, {}, 0, [])\n    var p = Pair[str, list[int]](\"a\", [])\n    var e = empty[dict[str, int]]()\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// `@panics` prints back its text as written, in double quotes.
    #[test]
    fn panics_prints_back() {
        let src = |text: &str| format!("\"\"\"D.\"\"\"\n\n@panics({})\ndef test_a():\n    \"\"\"A.\"\"\"\n    panic(\"a\")\n", text);
        for (text, want) in [("\"a \\\"b\\\" \\u200b)\"", "\"a \\\"b\\\" \\u200b)\""), ("'it'", "\"it\""), ("r\"\\d\"", "r\"\\d\"")] {
            assert_eq!(format_source(&src(text)).unwrap(), src(want));
        }
    }

    /// `@no_alloc` and `@no_panic` print back above an exported function, a
    /// method and an operator.
    #[test]
    fn no_alloc_and_no_panic_print_back() {
        let src = "\"\"\"D.\"\"\"\n\nclass P:\n    \"\"\"P.\n\n    n: n.\n    \"\"\"\n    n: int\n\n    @no_alloc\n    @no_panic\n    @trait(Eq)\n    operator ==(self, o: P) -> bool:\n        \"\"\"Same.\n\n        o: o.\n        returns: it.\n        \"\"\"\n        return self.n == o.n\n\n@no_alloc\n@no_panic\nexport def f() -> none:\n    \"\"\"F.\"\"\"\n    pass\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// A `@c_layout` class prints back with its options, and its arrays with
    /// their length as an expression.
    #[test]
    fn layout_classes_round_trip() {
        let src = "\"\"\"D.\"\"\"\n\nN = 4\n\n@c_layout(packed = true, align = 1 << N)\nclass Frame:\n    \"\"\"F.\n\n    x: x.\n    m: m.\n    \"\"\"\n    x: array[uint64, N * 2 + 1]\n    m: array[array[int32, 3], size_of(Point)]\n\n@c_layout\nclass Point:\n    \"\"\"P.\n\n    a: a.\n    \"\"\"\n    a: int16\n";
        assert_eq!(format_source(src).unwrap(), src);
    }

    /// The runtime's own files are as patfmt writes them (a file's
    /// header comments above its docstring, the loader reads them there).
    #[test]
    fn runtime_files_are_formatted() {
        for (path, src) in crate::codegen::RUNTIME_LIBRARY {
            let out = format_source(src).unwrap_or_else(|e| panic!("{}: {}", path, e));
            assert!(out == *src, "{} is not as patfmt writes it", path);
        }
    }
}
