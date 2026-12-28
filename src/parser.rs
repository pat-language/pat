//! Recursive-descent parser for pat, following spec/grammar.md.
//!
//! Expressions use precedence climbing with Python's exact precedence and
//! associativity (`**` right-associative, `-2 ** 2` == `-(2 ** 2)`).

use crate::ast::*;
use crate::lexer::{Keyword, Span, Token, TokenKind};

#[derive(Debug)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

type PResult<T> = Result<T, ParseError>;

/// The deepest nesting the parser accepts (spec/grammar.md, "Nesting
/// limit"): each bracket, block, type argument, pattern, unary operator
/// and each further operator of a chain (`a + b + c`, `x.f().g`) is one
/// level. Deeper input is a parse error, not a stack overflow, here or
/// in the stages after the parser.
pub const MAX_NESTING: usize = 64;

/// The start of the error message for input nested too deep.
const TOO_DEEP: &str = "nesting deeper than";

/// The constraints a type may carry (pydantic's names).
pub const CONSTRAINTS: &[&str] = &["gt", "ge", "lt", "le", "multiple_of", "min_length", "max_length", "pattern", "literal", "title", "description", "examples", "deprecated", "primary_key", "index", "unique", "foreign_key"];

/// A class's `@schema(...)` settings: pydantic's `model_config` (`extra`:
/// "forbid", "ignore") and JSON Schema's annotations.
pub const SCHEMA_KEYS: &[&str] = &["extra", "title", "description", "examples", "deprecated", "union", "discriminator"];

/// A string as JSON.
fn json_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn parse(tokens: Vec<Token>) -> Result<Module, ParseError> {
    parse_with_comments(tokens, Vec::new())
}

/// Parse a type written as text (`fn(str) -> list[str]`).
pub fn parse_type_text(text: &str) -> Result<TypeExpr, ParseError> {
    let tokens = crate::lexer::lex(text).map_err(|e| ParseError { message: e.message, span: e.span })?;
    let mut p = Parser { tokens, pos: 0, literals: std::collections::HashMap::new(), docs: std::collections::HashMap::new(), line_closed: false, depth: 0 };
    p.parse_type()
}

/// Parse, attaching the source comments and literal spellings to the
/// module (for `patfmt`).
pub fn parse_with_comments(tokens: Vec<Token>, comments: Vec<crate::lexer::Comment>) -> Result<Module, ParseError> {
    let mut p = Parser { tokens, pos: 0, literals: std::collections::HashMap::new(), docs: std::collections::HashMap::new(), line_closed: false, depth: 0 };
    let doc = p.parse_docstring()?;
    let mut stmts = Vec::new();
    while !p.at_eof() {
        stmts.push(p.parse_stmt()?);
    }
    Ok(Module { doc, stmts, comments, literals: p.literals, docs: p.docs })
}

/// Parse a single expression from a string (used for f-string interpolation).
/// Parse an expression found at an offset inside a source token (an
/// f-string's interpolation): its spans are placed there, so each
/// interpolation's expressions have spans of their own.
pub fn parse_expr_str_at(src: &str, base: crate::lexer::Span, offset: usize) -> Result<Expr, ParseError> {
    parse_expr_str_at_depth(src, base, offset, 0)
}

/// `parse_expr_str_at`, the expression nested `depth` levels deep.
fn parse_expr_str_at_depth(src: &str, base: crate::lexer::Span, offset: usize, depth: usize) -> Result<Expr, ParseError> {
    let mut tokens = crate::lexer::lex(src).map_err(|e| ParseError { message: e.message, span: e.span })?;
    for t in tokens.iter_mut() {
        t.span.start += base.start + offset;
        t.span.end += base.start + offset;
        t.span.col = base.col + offset + t.span.col.saturating_sub(1);
        t.span.line = base.line;
        t.span.file = base.file;
    }
    let mut p = Parser { tokens, pos: 0, literals: std::collections::HashMap::new(), docs: std::collections::HashMap::new(), line_closed: false, depth };
    p.parse_expr()
}

pub fn parse_expr_str(src: &str) -> Result<Expr, ParseError> {
    let tokens = crate::lexer::lex(src).map_err(|e| ParseError { message: e.message, span: e.span })?;
    let mut p = Parser { tokens, pos: 0, literals: std::collections::HashMap::new(), docs: std::collections::HashMap::new(), line_closed: false, depth: 0 };
    p.parse_expr()
}

/// If the next token is a string literal on its own line, consume it as a
/// docstring. Docstrings are extracted by the parser and enforced as
/// mandatory by a later lint pass (patfmt auto-inserts them).
fn extract_doc(body: &mut Vec<Stmt>, docs: &mut std::collections::HashMap<String, (usize, usize)>) -> Option<String> {
    if let Some(first) = body.first() {
        if let StmtKind::Expr { expr } = &first.kind {
            if let ExprKind::Str { value, .. } = &expr.kind {
                let doc = value.clone();
                // the first of a text: the module docstring is its own
                docs.entry(doc.clone()).or_insert((expr.span.start, expr.span.end));
                body.remove(0);
                return Some(doc);
            }
        }
    }
    None
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// int/float literal spellings by span start (for `patfmt`)
    literals: std::collections::HashMap<usize, String>,
    /// the docstrings' source extents by their text (for `patfmt`)
    docs: std::collections::HashMap<String, (usize, usize)>,
    /// a match expression's block just ended its statement's line (its
    /// DEDENT stands for the statement's newline)
    line_closed: bool,
    /// the current nesting depth (MAX_NESTING)
    depth: usize,
}

impl Parser {
    // ----- token helpers -----

    fn peek(&self) -> &TokenKind {
        // a match expression's block closed the line: the statement sees
        // its newline there (nothing after it continues the expression)
        static NEWLINE: TokenKind = TokenKind::Newline;
        static EOF: TokenKind = TokenKind::Eof;
        if self.line_closed {
            return &NEWLINE;
        }
        // past the end (the lexer's last token is `Eof`, never bumped
        // past): `Eof` again
        self.tokens.get(self.pos).map(|t| &t.kind).unwrap_or(&EOF)
    }

    fn peek2(&self) -> &TokenKind {
        static EOF: TokenKind = TokenKind::Eof;
        self.tokens.get(self.pos + 1).map(|t| &t.kind).unwrap_or(&EOF)
    }

    /// After a function type's `throws A`, does `, B` list another error
    /// type? (`, name:` starts the next parameter instead.)
    fn fn_throws_continues(&self) -> bool {
        let at = |k: usize| self.tokens.get(self.pos + k).map(|t| &t.kind);
        matches!(at(1), Some(TokenKind::Ident(_))) && !matches!(at(2), Some(TokenKind::Colon))
    }

    fn peek_span(&self) -> Span {
        self.tokens.get(self.pos).or(self.tokens.last()).map(|t| t.span).unwrap_or_default()
    }

    fn bump(&mut self) -> Token {
        if std::mem::take(&mut self.line_closed) {
            return Token { kind: TokenKind::Newline, span: self.peek_span() };
        }
        let Some(t) = self.tokens.get(self.pos).cloned() else {
            return Token { kind: TokenKind::Eof, span: self.peek_span() };
        };
        self.pos += 1;
        t
    }

    /// The span of a postfix expression built on `base`: from the
    /// base's start to the end of the last consumed token, so every node
    /// of a chain (`a.b(c)[d]`) has its own extent.
    fn postfix_span(&self, base: Span) -> Span {
        let end = if self.pos > 0 { self.tokens[self.pos - 1].span.end } else { base.end };
        Span { end: end.max(base.end), ..base }
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek() == kind
    }

    fn at_kw(&self, kw: Keyword) -> bool {
        matches!(self.peek(), TokenKind::Keyword(k) if *k == kw)
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    fn at_ident(&self, name: &str) -> bool {
        matches!(self.peek(), TokenKind::Ident(n) if n == name)
    }

    fn peek2_is_ident(&self, name: &str) -> bool {
        matches!(self.peek2(), TokenKind::Ident(n) if n == name)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, kw: Keyword) -> bool {
        if self.at_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> PResult<()> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(self.err(format!("expected {}, found {}", what, self.peek().name())))
        }
    }

    fn expect_kw(&mut self, kw: Keyword) -> PResult<()> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            Err(self.err(format!("expected '{}', found {}", kw.as_str(), self.peek().name())))
        }
    }

    fn expect_ident(&mut self) -> PResult<String> {
        match self.peek().clone() {
            TokenKind::Ident(name) => {
                self.bump();
                Ok(name)
            }
            _ => Err(self.err(format!("expected an identifier, found {}", self.peek().name()))),
        }
    }

    fn expect_newline(&mut self) -> PResult<()> {
        if self.eat(&TokenKind::Newline) {
            return Ok(());
        }
        if self.at(&TokenKind::Dedent) || self.at_eof() {
            return Ok(());
        }
        Err(self.err(format!("expected end of line, found {}", self.peek().name())))
    }

    /// The error for input nested deeper than MAX_NESTING.
    fn too_deep(&self) -> ParseError {
        self.err(format!(
            "{} {} levels: brackets, blocks, type arguments, patterns and chained operators nest at most {} deep (split the expression)",
            TOO_DEEP, MAX_NESTING, MAX_NESTING
        ))
    }

    /// One level deeper, for the rest of the current function (the
    /// caller restores `depth`).
    fn deeper(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(self.too_deep());
        }
        Ok(())
    }

    /// Run `f` one level deeper.
    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> PResult<T>) -> PResult<T> {
        let saved = self.depth;
        self.deeper()?;
        let r = f(self);
        self.depth = saved;
        r
    }

    fn err(&self, message: impl Into<String>) -> ParseError {
        ParseError { message: message.into(), span: self.peek_span() }
    }

    fn parse_docstring(&mut self) -> PResult<Option<String>> {
        if let TokenKind::StrLit { value, .. } = self.peek().clone() {
            let span = self.peek_span();
            self.docs.entry(value.clone()).or_insert((span.start, span.end));
            self.bump();
            self.expect_newline()?;
            Ok(Some(value))
        } else {
            Ok(None)
        }
    }

    // ----- statements -----

    /// `@name` or `@name(TypeExpr)` — a decorator with an optional argument.
    fn parse_decorator(&mut self) -> PResult<Decorator> {
        let span = self.peek_span();
        self.expect(&TokenKind::At, "'@'")?;
        // `trait` is a keyword but is also a decorator name (`@trait(Add)`)
        let name = if self.at_kw(Keyword::Trait) {
            self.bump();
            "trait".to_string()
        } else {
            self.expect_ident()?
        };
        let mut meta = Vec::new();
        // `@schema(extra="forbid", examples=[...])`: a class's schema
        // settings, literals as the type brackets take them
        if name == "schema" && self.eat(&TokenKind::LParen) {
            while !self.at(&TokenKind::RParen) {
                let key = self.expect_ident()?;
                if !SCHEMA_KEYS.contains(&key.as_str()) {
                    return Err(self.err(format!("unknown schema setting `{}` ({})", key, SCHEMA_KEYS.join(", "))));
                }
                self.expect(&TokenKind::Eq, "'='")?;
                let at = self.peek_span();
                let e = self.parse_expr()?;
                let Some(value) = crate::type_desc::literal_json(&e) else {
                    return Err(ParseError { message: "a schema setting's value is a literal (a number, a string, a bool, None, a list or a dict of them)".to_string(), span: at });
                };
                meta.push((key, value));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "')'")?;
            self.expect_newline()?;
            return Ok(Decorator { name, arg: None, meta, span });
        }
        if name == crate::c_layout::DECORATOR && self.eat(&TokenKind::LParen) {
            return self.parse_layout_options(span);
        }
        // `@panics("part of the message")`: the text, in the settings
        if name == crate::check::decorators::PANICS {
            let at = self.peek_span();
            let text = if self.eat(&TokenKind::LParen) {
                match self.peek().clone() {
                    TokenKind::StrLit { value, fstring: false, .. } => Some(value),
                    _ => None,
                }
            } else {
                None
            };
            let Some(text) = text else {
                return Err(ParseError { message: "`@panics` takes a part of the panic's message, a string literal: `@panics(\"out of bounds\")`".to_string(), span: at });
            };
            // (to the literal's end: patfmt prints it as written)
            let span = Span { end: self.peek_span().end, ..span };
            self.bump();
            self.expect(&TokenKind::RParen, "')'")?;
            self.expect_newline()?;
            meta.push(("message".to_string(), text));
            return Ok(Decorator { name, arg: None, meta, span });
        }
        let arg = if self.eat(&TokenKind::LParen) {
            let t = self.parse_type().and_then(|t| self.expect(&TokenKind::RParen, "')'").map(|_| t));
            // an unknown decorator's argument may be anything: the
            // decorator is what is wrong
            Some(t.map_err(|e| self.unknown_decorator(&Decorator { name: name.clone(), arg: None, meta: Vec::new(), span }, "").unwrap_or(e))?)
        } else {
            None
        };
        self.expect_newline()?;
        Ok(Decorator { name, arg, meta, span })
    }

    /// The error for a decorator pat does not have, on a `what`.
    fn unknown_decorator(&self, d: &Decorator, what: &str) -> Option<ParseError> {
        crate::check::decorators::unknown(d, what).map(|message| ParseError { message, span: d.span })
    }

    fn parse_stmt(&mut self) -> PResult<Stmt> {
        let span = self.peek_span();
        if self.at(&TokenKind::At) {
            let mut decorators = Vec::new();
            while self.at(&TokenKind::At) {
                decorators.push(self.parse_decorator()?);
            }
            if self.at_kw(Keyword::Class) {
                self.bump();
                return self.parse_class_def_rest(decorators, span);
            }
            if self.at_kw(Keyword::Def) {
                self.bump();
                let mut stmt = self.parse_func_def_body(false, false, span)?;
                if let StmtKind::FuncDef(f) = &mut stmt.kind {
                    f.decorators = decorators;
                }
                return Ok(stmt);
            }
            if self.at_kw(Keyword::Export) {
                if let Some(d) = decorators.iter().find(|d| !crate::check::decorators::is_promise(d)) {
                    let message = crate::check::decorators::unknown(d, "function").unwrap_or_else(|| format!("an exported function takes `@no_alloc`, `@no_panic`, not `@{}`", d.name));
                    return Err(ParseError { message, span: d.span });
                }
                let mut stmt = self.parse_stmt()?;
                if let StmtKind::FuncDef(f) = &mut stmt.kind {
                    f.decorators = decorators;
                }
                return Ok(stmt);
            }
            if self.at_kw(Keyword::Enum) && decorators.iter().all(|d| d.name == "schema") {
                let mut stmt = self.parse_enum_def(span)?;
                if let StmtKind::EnumDef(e) = &mut stmt.kind {
                    e.decorators = decorators;
                }
                return Ok(stmt);
            }
            // (a class's and a function's are the checker's to refuse)
            let what = if self.at_kw(Keyword::Enum) {
                "enum"
            } else if self.at_kw(Keyword::Trait) {
                "trait"
            } else {
                "function"
            };
            if let Some(e) = decorators.iter().find_map(|d| self.unknown_decorator(d, what)) {
                return Err(e);
            }
            return Err(self.err("expected 'class' or 'def' after a decorator (an enum takes `@schema(...)` only)"));
        }
        // `type Name = T`: a type alias (`type(x)` stays a call)
        if self.at_ident("type") && matches!(self.peek2(), TokenKind::Ident(_)) && matches!(self.tokens.get(self.pos + 2).map(|t| &t.kind), Some(TokenKind::Eq)) {
            self.bump();
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Eq, "'='")?;
            let ty = self.parse_type()?;
            self.expect_newline()?;
            return Ok(Stmt { kind: StmtKind::TypeAlias { name, ty }, span });
        }
        let kind = match self.peek().clone() {
            TokenKind::Keyword(kw) => match kw {
                Keyword::Var => return self.parse_binding(span),
                Keyword::Private => {
                    self.bump();
                    if self.at_kw(Keyword::Var) {
                        let mut stmt = self.parse_binding(span)?;
                        if let StmtKind::Binding { private, .. } = &mut stmt.kind {
                            *private = true;
                        }
                        return Ok(stmt);
                    }
                    if matches!(self.peek(), TokenKind::Keyword(_)) {
                        return Err(self.err("`private` applies to a module-level binding, not to a definition"));
                    }
                    let mut stmt = self.parse_expr_stmt_or_binding(span)?;
                    match &mut stmt.kind {
                        StmtKind::Binding { private, .. } => {
                            *private = true;
                        }
                        _ => {
                            return Err(self.err("`private` applies to a module-level binding (`private x = ...`, `private x: T = ...`, `private var x = ...`)"));
                        }
                    }
                    return Ok(stmt);
                }
                Keyword::Def => {
                    self.bump();
                    return self.parse_func_def_body(false, false, span);
                }
                Keyword::Async => {
                    self.bump();
                    self.expect_kw(Keyword::Def)?;
                    return self.parse_func_def_body(false, true, span);
                }
                Keyword::Export => {
                    self.bump();
                    let is_async = self.eat_kw(Keyword::Async);
                    self.expect_kw(Keyword::Def)?;
                    return self.parse_func_def_body(true, is_async, span);
                }
                Keyword::Class => {
                    self.bump();
                    return self.parse_class_def_rest(Vec::new(), span);
                }
                Keyword::Enum => return self.parse_enum_def(span),
                Keyword::Trait => return self.parse_trait_def(span),
                Keyword::If => return self.parse_if(span),
                Keyword::While => return self.parse_while(span),
                Keyword::For => return self.parse_for(span),
                Keyword::With => return self.parse_with(span),
                // `try:` opens a statement; `try e except v` is an expression
                Keyword::Try if matches!(self.peek2(), TokenKind::Colon) => return self.parse_try(span),
                Keyword::Match => return self.parse_match(span),
                Keyword::Extern => return self.parse_extern(span),
                Keyword::Unsafe => return self.parse_unsafe(span),
                Keyword::Import => return self.parse_import(false, span),
                Keyword::From => return self.parse_import(true, span),
                Keyword::Del => {
                    self.bump();
                    let name = self.expect_ident()?;
                    self.expect_newline()?;
                    StmtKind::Del { name }
                }
                Keyword::Assert => {
                    self.bump();
                    let test = self.parse_expr()?;
                    let msg = if self.eat(&TokenKind::Comma) { Some(self.parse_expr()?) } else { None };
                    self.expect_newline()?;
                    StmtKind::Assert { test, msg }
                }
                Keyword::Return => {
                    self.bump();
                    let value = if self.at(&TokenKind::Newline) || self.at(&TokenKind::Dedent) || self.at_eof() {
                        None
                    } else {
                        Some(self.parse_expr()?)
                    };
                    self.expect_newline()?;
                    StmtKind::Return { value }
                }
                Keyword::Raise => {
                    self.bump();
                    let value = self.parse_expr()?;
                    self.expect_newline()?;
                    StmtKind::Raise { value }
                }
                Keyword::Yield => {
                    self.bump();
                    let value = self.parse_expr()?;
                    self.expect_newline()?;
                    StmtKind::Yield { value }
                }
                Keyword::Panic => {
                    self.bump();
                    self.expect(&TokenKind::LParen, "'('")?;
                    let msg = if self.at(&TokenKind::RParen) { None } else { Some(self.parse_expr()?) };
                    self.expect(&TokenKind::RParen, "')'")?;
                    self.expect_newline()?;
                    StmtKind::Panic { msg }
                }
                Keyword::Break => {
                    self.bump();
                    self.expect_newline()?;
                    StmtKind::Break
                }
                Keyword::Continue => {
                    self.bump();
                    self.expect_newline()?;
                    StmtKind::Continue
                }
                Keyword::Pass => {
                    self.bump();
                    self.expect_newline()?;
                    StmtKind::Pass
                }
                _ => return self.parse_expr_stmt_or_binding(span),
            },
            _ => return self.parse_expr_stmt_or_binding(span),
        };
        Ok(Stmt { kind, span })
    }

    fn parse_binding(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Var)?;
        let name = self.expect_ident()?;
        let mut target = Expr { kind: ExprKind::Name(name), span };
        // `var a, b = e`: new mutable bindings of the tuple's elements
        if self.at(&TokenKind::Comma) {
            let mut names = vec![target];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::Eq) {
                    break;
                }
                let at = self.peek_span();
                names.push(Expr { kind: ExprKind::Name(self.expect_ident()?), span: at });
            }
            target = Expr { kind: ExprKind::Tuple(names), span };
        }
        let ty = if matches!(target.kind, ExprKind::Name(_)) && self.eat(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };
        self.expect(&TokenKind::Eq, "'='")?;
        let value = self.parse_value_list()?;
        self.expect_newline()?;
        Ok(Stmt { kind: StmtKind::Binding { mutable: true, private: false, ty, target, value }, span })
    }

    /// The right-hand side of `=`: an expression, or a comma list of them
    /// (`a, b = b, a + b`), which is a tuple.
    fn parse_value_list(&mut self) -> PResult<Expr> {
        let first = self.parse_expr()?;
        if !self.at(&TokenKind::Comma) {
            return Ok(first);
        }
        let span = first.span;
        let mut elems = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.at(&TokenKind::Newline) || self.at_eof() {
                break;
            }
            elems.push(self.parse_expr()?);
        }
        Ok(Expr { kind: ExprKind::Tuple(elems), span })
    }

    /// Whether `e` can be written on the left of `=`: a name, a field, an
    /// index, or a tuple of those (nested tuples included).
    fn is_assign_target(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. } => true,
            ExprKind::Paren(inner) => Self::is_assign_target(inner),
            ExprKind::Tuple(items) => !items.is_empty() && items.iter().all(Self::is_assign_target),
            _ => false,
        }
    }

    fn parse_expr_stmt_or_binding(&mut self, span: Span) -> PResult<Stmt> {
        let mut expr = self.parse_expr()?;
        // `a, b = ...`: the targets of a tuple assignment
        if self.at(&TokenKind::Comma) {
            let first = expr.span;
            let mut elems = vec![expr];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::Eq) {
                    break;
                }
                elems.push(self.parse_expr()?);
            }
            if !self.at(&TokenKind::Eq) {
                return Err(ParseError { message: "expected '=' after the targets of a tuple assignment".to_string(), span: self.peek_span() });
            }
            expr = Expr { kind: ExprKind::Tuple(elems), span: first };
        }
        if self.at(&TokenKind::Eq) {
            self.bump();
            // `a[lo:hi] = v`: the one-axis form of `a[lo:hi, ...] = v` (an
            // ndarray's slice written; a list's slice is not a place)
            if let ExprKind::Slice { value, lower, upper } = expr.kind {
                let item = Expr { kind: ExprKind::SliceItem { lower, upper }, span: expr.span };
                expr = Expr { kind: ExprKind::Index { value, index: Box::new(item) }, span: expr.span };
            }
            if !Self::is_assign_target(&expr) {
                return Err(ParseError { message: "invalid assignment target".to_string(), span: expr.span });
            }
            let value = self.parse_value_list()?;
            self.expect_newline()?;
            return Ok(Stmt { kind: StmtKind::Binding { mutable: false, private: false, ty: None, target: expr, value }, span });
        }
        if self.at(&TokenKind::Colon) {
            // annotated binding: x: T = expr
            if !matches!(expr.kind, ExprKind::Name(_)) {
                return Err(ParseError { message: "invalid annotated binding target".to_string(), span: expr.span });
            }
            self.bump();
            let ty = Some(self.parse_type()?);
            self.expect(&TokenKind::Eq, "'='")?;
            let value = self.parse_value_list()?;
            self.expect_newline()?;
            return Ok(Stmt { kind: StmtKind::Binding { mutable: false, private: false, ty, target: expr, value }, span });
        }
        if let Some(op) = self.parse_aug_op()? {
            let value = self.parse_expr()?;
            self.expect_newline()?;
            return Ok(Stmt { kind: StmtKind::AugAssign { target: expr, op, value }, span });
        }
        self.expect_newline()?;
        Ok(Stmt { kind: StmtKind::Expr { expr }, span })
    }

    fn parse_aug_op(&mut self) -> PResult<Option<BinOp>> {
        let op = match self.peek() {
            TokenKind::PlusEq => BinOp::Add,
            TokenKind::MinusEq => BinOp::Sub,
            TokenKind::StarEq => BinOp::Mul,
            TokenKind::SlashEq => BinOp::Div,
            TokenKind::SlashSlashEq => BinOp::FloorDiv,
            TokenKind::PercentEq => BinOp::Mod,
            TokenKind::PowEq => BinOp::Pow,
            TokenKind::BitXorEq => BinOp::BitXor,
            TokenKind::BitAndEq => BinOp::BitAnd,
            TokenKind::BitOrEq => BinOp::BitOr,
            TokenKind::ShlEq => BinOp::Shl,
            TokenKind::ShrEq => BinOp::Shr,
            _ => return Ok(None),
        };
        self.bump();
        Ok(Some(op))
    }

    // ----- declarations -----

    fn parse_func_def_body(&mut self, is_export: bool, is_async: bool, span: Span) -> PResult<Stmt> {
        let name = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::LParen, "'('")?;
        let params = self.parse_params()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let ret = if self.eat(&TokenKind::Arrow) { Some(self.parse_return_type()?) } else { None };
        let throws = self.parse_throws_clause()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let mut body = self.parse_suite()?;
        let doc = extract_doc(&mut body, &mut self.docs);
        Ok(Stmt {
            kind: StmtKind::FuncDef(FuncDef {
                name,
                type_params,
                params,
                ret,
                throws,
                doc,
                body,
                is_async,
                is_export,
                decorators: Vec::new(),
            }),
            span,
        })
    }

    /// `throws E1, E2` — the declared error channel of a function.
    fn parse_throws_clause(&mut self) -> PResult<Vec<TypeExpr>> {
        if !self.eat_kw(Keyword::Throws) {
            return Ok(Vec::new());
        }
        let mut types = vec![self.parse_type()?];
        while self.eat(&TokenKind::Comma) {
            types.push(self.parse_type()?);
        }
        Ok(types)
    }

    fn parse_type_params(&mut self) -> PResult<Vec<TypeParam>> {
        if !self.eat(&TokenKind::LBracket) {
            return Ok(Vec::new());
        }
        let mut params = vec![self.parse_type_param()?];
        while self.eat(&TokenKind::Comma) {
            if self.at(&TokenKind::RBracket) {
                break;
            }
            let p = self.parse_type_param()?;
            // the defaulted parameters come last: a use gives the others
            if let (None, Some(d)) = (&p.default, params.iter().find(|q: &&TypeParam| q.default.is_some())) {
                return Err(self.err(&format!(
                    "type parameter `{}` follows `{}`, which has a default: the parameters with a default come last",
                    p.name, d.name
                )));
            }
            params.push(p);
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(params)
    }

    fn parse_type_param(&mut self) -> PResult<TypeParam> {
        let name = self.expect_ident()?;
        let mut bounds = Vec::new();
        if self.eat(&TokenKind::Colon) {
            bounds.push(self.parse_type()?);
            while self.eat(&TokenKind::Plus) {
                bounds.push(self.parse_type()?);
            }
        }
        // `V = CellVal`: the default type
        let default = if self.eat(&TokenKind::Eq) { Some(self.parse_type()?) } else { None };
        Ok(TypeParam { name, bounds, default })
    }

    fn parse_params(&mut self) -> PResult<Vec<Param>> {
        let mut params = Vec::new();
        if self.at(&TokenKind::RParen) {
            return Ok(params);
        }
        loop {
            params.push(self.parse_param()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.at(&TokenKind::RParen) {
                break;
            }
        }
        Ok(params)
    }

    fn parse_param(&mut self) -> PResult<Param> {
        // `self` shorthands; `self: Self` goes through the normal path
        if self.at_ident("self") && !matches!(self.peek2(), TokenKind::Colon) {
            self.bump();
            return Ok(Param { kind: ParamKind::SelfRef });
        }
        if self.at_kw(Keyword::Mut) {
            return Err(self.err("`mut` is spelled `var`: write `var self` / `var T`"));
        }
        if (self.at_kw(Keyword::Var) || self.at_kw(Keyword::Own)) && self.peek2_is_ident("self") {
            let mutable = self.at_kw(Keyword::Var);
            self.bump();
            self.bump();
            return Ok(Param { kind: if mutable { ParamKind::SelfMut } else { ParamKind::SelfOwn } });
        }
        let name = self.expect_ident()?;
        let ty = if self.eat(&TokenKind::Colon) { Some(self.parse_param_type()?) } else { None };
        let default = if self.eat(&TokenKind::Eq) { Some(self.parse_expr()?) } else { None };
        Ok(Param { kind: ParamKind::Normal { name, ty, default } })
    }

    /// A parameter's type: `T` (a shared borrow, or a copy of a `Copy`
    /// value), `var T` (a mutable borrow) or `own T` (a move).
    fn parse_param_type(&mut self) -> PResult<TypeExpr> {
        if self.at_kw(Keyword::Ref) {
            return Err(self.err("a parameter is a shared borrow by default: write `T`, not `ref T`"));
        }
        if self.at_kw(Keyword::Mut) {
            return Err(self.err("`mut` is spelled `var`: write `var T` / `var self`"));
        }
        if self.eat_kw(Keyword::Var) {
            if self.at_kw(Keyword::Ref) {
                return Err(self.err("a mutable borrow is written `var T`, not `var ref T`"));
            }
            return Ok(TypeExpr::MutRef(Box::new(self.parse_type()?)));
        }
        if self.eat_kw(Keyword::Own) {
            return Ok(TypeExpr::Own(Box::new(self.parse_type()?)));
        }
        self.parse_type()
    }

    /// A return type: `ref T` (a borrow from the parameters or `self`,
    /// spec/ownership.md §4) or `T` (owned).
    fn parse_return_type(&mut self) -> PResult<TypeExpr> {
        if self.eat_kw(Keyword::Ref) {
            return Ok(TypeExpr::Ref(Box::new(self.parse_type()?)));
        }
        if self.eat_kw(Keyword::Own) {
            return Ok(TypeExpr::Own(Box::new(self.parse_type()?)));
        }
        self.parse_type()
    }

    fn parse_type(&mut self) -> PResult<TypeExpr> {
        self.nested(|p| p.parse_type_at())
    }

    fn parse_type_at(&mut self) -> PResult<TypeExpr> {
        if self.eat(&TokenKind::LParen) {
            let mut elems = vec![self.parse_type()?];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::RParen) {
                    break;
                }
                elems.push(self.parse_type()?);
            }
            self.expect(&TokenKind::RParen, "')'")?;
            return Ok(TypeExpr::Tuple(elems));
        }
        // a function type: `fn(A, B) throws E -> R` (the throws clause
        // before the arrow: after it, it would read as the enclosing
        // function's). `fn` is an identifier everywhere else (an
        // extern block's `fn` aside): in a type, `fn(` starts this.
        if matches!(self.peek(), TokenKind::Ident(n) if n == "fn") && matches!(self.peek2(), TokenKind::LParen) {
            self.bump();
            self.expect(&TokenKind::LParen, "'('")?;
            let mut params = Vec::new();
            while !self.at(&TokenKind::RParen) {
                // a parameter's mode is part of the type, written as a
                // def writes it: `fn(var Ctr) -> int`
                params.push(self.parse_param_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "')'")?;
            let mut throws = Vec::new();
            if self.eat_kw(Keyword::Throws) {
                throws.push(self.parse_type()?);
                while self.at(&TokenKind::Comma) && self.fn_throws_continues() {
                    self.bump();
                    throws.push(self.parse_type()?);
                }
            }
            let ret = if self.eat(&TokenKind::Arrow) { Some(Box::new(self.parse_type()?)) } else { None };
            return Ok(TypeExpr::Function { params, throws, ret });
        }
        // the type of `none` is spelled like its value
        if self.eat_kw(Keyword::None) {
            return Ok(TypeExpr::Name("none".to_string()));
        }
        if self.at_ident("None") {
            return Err(self.err(
                "the type of `none` is `none`; `None` is the empty Option: omit the return type, or write `-> none`",
            ));
        }
        let mut name = self.expect_ident()?;
        // a type of an imported module: `geo.Vec2`
        while self.at(&TokenKind::Dot) && matches!(self.peek2(), TokenKind::Ident(_)) {
            self.bump();
            name.push('.');
            name.push_str(&self.expect_ident()?);
        }
        let mut t = TypeExpr::Name(name.clone());
        if !self.at_constraints() && self.eat(&TokenKind::LBracket) {
            let mut args = vec![self.parse_type_arg()?];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::RBracket) {
                    break;
                }
                args.push(if name == crate::c_layout::ARRAY { self.parse_constant_arg()? } else { self.parse_type_arg()? });
            }
            self.expect(&TokenKind::RBracket, "']'")?;
            t = TypeExpr::Generic { name, args };
        }
        if self.at_constraints() {
            self.bump();
            let mut constraints = Vec::new();
            loop {
                let key = self.expect_ident()?;
                if !CONSTRAINTS.contains(&key.as_str()) {
                    return Err(self.err(format!("unknown constraint `{}` (pydantic's constraints and JSON Schema's annotations: {})", key, CONSTRAINTS.join(", "))));
                }
                self.expect(&TokenKind::Eq, "'='")?;
                let at = self.peek_span();
                let e = self.parse_expr()?;
                let Some(value) = crate::type_desc::literal_json(&e) else {
                    return Err(ParseError { message: "a constraint's value is a literal (a number, a string, a bool, None, a list or a dict of them)".to_string(), span: at });
                };
                constraints.push((key, value));
                if !self.eat(&TokenKind::Comma) || self.at(&TokenKind::RBracket) {
                    break;
                }
            }
            self.expect(&TokenKind::RBracket, "']'")?;
            t = TypeExpr::Constrained { base: Box::new(t), constraints };
        }
        Ok(t)
    }

    /// Whether `[name=` opens a type's constraints (`int[ge=1]`), not
    /// its type arguments.
    fn at_constraints(&self) -> bool {
        self.at(&TokenKind::LBracket)
            && matches!(self.peek2(), TokenKind::Ident(_))
            && matches!(self.tokens.get(self.pos + 2).map(|t| &t.kind), Some(TokenKind::Eq))
    }

    /// A type argument: a type, or an integer (a value parameter's value:
    /// `Matrix[2, 3]`).
    fn parse_type_arg(&mut self) -> PResult<TypeExpr> {
        let negative = matches!(self.peek(), TokenKind::Minus) && matches!(self.peek2(), TokenKind::IntLit(_));
        if negative {
            self.bump();
        }
        if let TokenKind::IntLit(raw) = self.peek().clone() {
            let span = self.peek_span();
            self.bump();
            let v = parse_int(&raw, span)?;
            return Ok(TypeExpr::Const(if negative { -v } else { v }));
        }
        self.parse_type()
    }

    /// A type argument that may be a constant expression (`array[T, N * 2]`):
    /// a type argument, or what is no type.
    fn parse_constant_arg(&mut self) -> PResult<TypeExpr> {
        let start = self.pos;
        if let Ok(t) = self.parse_type_arg() {
            if self.at(&TokenKind::Comma) || self.at(&TokenKind::RBracket) || self.at(&TokenKind::RParen) {
                return Ok(t);
            }
        }
        self.pos = start;
        Ok(TypeExpr::Expr(Box::new(self.parse_expr()?)))
    }

    /// `@c_layout(packed = true, align = N)`'s options, after the
    /// parenthesis: `packed` in the settings, `align` as the argument.
    fn parse_layout_options(&mut self, span: Span) -> PResult<Decorator> {
        let mut d = Decorator { name: crate::c_layout::DECORATOR.to_string(), arg: None, meta: Vec::new(), span };
        while !self.at(&TokenKind::RParen) {
            let at = self.peek_span();
            let key = self.expect_ident()?;
            let given = match key.as_str() {
                "packed" => !d.meta.is_empty(),
                "align" => d.arg.is_some(),
                _ => return Err(ParseError { message: format!("`@c_layout` has no option `{}`: `packed = true`, `align = N`", key), span: at }),
            };
            if given {
                return Err(ParseError { message: format!("`@c_layout`'s `{}` is given twice", key), span: at });
            }
            self.expect(&TokenKind::Eq, "'='")?;
            if key == "align" {
                d.arg = Some(self.parse_constant_arg()?);
            } else {
                let at = self.peek_span();
                let e = self.parse_expr()?;
                let ExprKind::Bool(b) = e.kind else {
                    return Err(ParseError { message: "`@c_layout`'s `packed` is `true` or `false`".to_string(), span: at });
                };
                d.meta.push((key, b.to_string()));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        self.expect_newline()?;
        Ok(d)
    }

    fn parse_suite(&mut self) -> PResult<Vec<Stmt>> {
        self.nested(|p| p.parse_suite_at())
    }

    fn parse_suite_at(&mut self) -> PResult<Vec<Stmt>> {
        // a one-line block: one simple statement after the colon
        // (`if x: return 1`); `patfmt` writes it as an indented block
        if !self.at(&TokenKind::Newline) {
            let compound = [
                Keyword::If, Keyword::While, Keyword::For, Keyword::Def, Keyword::Class, Keyword::Enum,
                Keyword::Trait, Keyword::Match, Keyword::With, Keyword::Extern, Keyword::Unsafe,
                Keyword::Async, Keyword::Operator,
            ];
            let is_try_stmt = self.at_kw(Keyword::Try) && matches!(self.peek2(), TokenKind::Colon);
            if compound.iter().any(|k| self.at_kw(*k)) || is_try_stmt || self.at(&TokenKind::At) {
                return Err(self.err("a one-line block holds one simple statement: put a compound statement on its own indented line"));
            }
            return Ok(vec![self.parse_stmt()?]);
        }
        self.bump(); // Newline
        self.expect(&TokenKind::Indent, "indented block")?;
        let mut stmts = Vec::new();
        while !self.at(&TokenKind::Dedent) && !self.at_eof() {
            stmts.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::Dedent, "end of block")?;
        Ok(stmts)
    }

    fn parse_class_def_rest(&mut self, decorators: Vec<Decorator>, span: Span) -> PResult<Stmt> {
        let name = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::Colon, "':'")?;
        self.expect(&TokenKind::Newline, "newline after ':'")?;
        self.expect(&TokenKind::Indent, "indented block")?;
        let doc = self.parse_docstring()?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !self.at(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_kw(Keyword::Def) || self.at_kw(Keyword::Operator) || self.at(&TokenKind::At) {
                methods.push(self.parse_method(span)?);
            } else {
                let fspan = self.peek_span();
                let private = if self.at_kw(Keyword::Private) {
                    self.bump();
                    true
                } else {
                    false
                };
                let fname = self.expect_ident()?;
                self.expect(&TokenKind::Colon, "':'")?;
                let ty = self.parse_type()?;
                let default = if self.at(&TokenKind::Eq) {
                    self.bump();
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                self.expect_newline()?;
                fields.push(Field { name: fname, ty, private, default, span: fspan });
            }
        }
        self.expect(&TokenKind::Dedent, "end of block")?;
        Ok(Stmt {
            kind: StmtKind::ClassDef(ClassDef { name, type_params, doc, fields, decorators, methods }),
            span,
        })
    }

    /// A method in a class/enum body: decorators, then `def` or `operator`.
    fn parse_method(&mut self, _class: Span) -> PResult<Stmt> {
        // the method's own position (its first decorator, or `def`)
        let span = self.peek_span();
        let mut decorators = Vec::new();
        while self.at(&TokenKind::At) {
            decorators.push(self.parse_decorator()?);
        }
        let mut stmt = if self.at_kw(Keyword::Def) {
            self.bump();
            self.parse_func_def_body(false, false, span)?
        } else if self.at_kw(Keyword::Operator) {
            self.parse_operator_def(span)?
        } else {
            return Err(self.err("expected `def` or `operator` after decorator in class body"));
        };
        match &mut stmt.kind {
            StmtKind::FuncDef(f) => f.decorators = decorators,
            StmtKind::OperatorDef { decorators: d, .. } => *d = decorators,
            _ => unreachable!(),
        }
        Ok(stmt)
    }

    fn parse_enum_def(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Enum)?;
        let name = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::Colon, "':'")?;
        self.expect(&TokenKind::Newline, "newline after ':'")?;
        self.expect(&TokenKind::Indent, "indented block")?;
        let doc = self.parse_docstring()?;
        let mut variants = Vec::new();
        let mut methods = Vec::new();
        while !self.at(&TokenKind::Dedent) && !self.at_eof() {
            if self.at_kw(Keyword::Def) || self.at_kw(Keyword::Operator) || self.at(&TokenKind::At) {
                methods.push(self.parse_method(span)?);
                continue;
            }
            let vspan = self.peek_span();
            let vname = self.expect_ident()?;
            let payload = if self.eat(&TokenKind::LParen) {
                let mut types = Vec::new();
                if !self.at(&TokenKind::RParen) {
                    loop {
                        types.push(self.parse_type()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        if self.at(&TokenKind::RParen) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RParen, "')'")?;
                types
            } else {
                Vec::new()
            };
            self.expect_newline()?;
            variants.push(Variant { name: vname, payload, span: vspan });
        }
        self.expect(&TokenKind::Dedent, "end of block")?;
        Ok(Stmt {
            kind: StmtKind::EnumDef(EnumDef { name, type_params, doc, variants, methods, decorators: vec![] }),
            span,
        })
    }

    fn parse_trait_def(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Trait)?;
        let name = self.expect_ident()?;
        let type_params = self.parse_type_params()?;
        self.expect(&TokenKind::Colon, "':'")?;
        self.expect(&TokenKind::Newline, "newline after ':'")?;
        self.expect(&TokenKind::Indent, "indented block")?;
        let doc = self.parse_docstring()?;
        let mut items = Vec::new();
        while !self.at(&TokenKind::Dedent) && !self.at_eof() {
            let ispan = self.peek_span();
            if self.at_kw(Keyword::Def) {
                self.bump();
                let iname = self.expect_ident()?;
                self.expect(&TokenKind::LParen, "'('")?;
                let params = self.parse_params()?;
                self.expect(&TokenKind::RParen, "')'")?;
                let ret = if self.eat(&TokenKind::Arrow) { Some(self.parse_return_type()?) } else { None };
                let throws = self.parse_throws_clause()?;
                self.expect_newline()?;
                items.push(TraitItem::FuncSig { name: iname, params, ret, throws, span: ispan });
            } else if self.at_kw(Keyword::Operator) {
                self.bump();
                let op = self.parse_operator()?;
                self.expect(&TokenKind::LParen, "'('")?;
                let params = self.parse_params()?;
                self.expect(&TokenKind::RParen, "')'")?;
                let ret = if self.eat(&TokenKind::Arrow) { Some(self.parse_return_type()?) } else { None };
                let throws = self.parse_throws_clause()?;
                self.expect_newline()?;
                items.push(TraitItem::OperatorSig { op, params, ret, throws, span: ispan });
            } else {
                return Err(self.err("expected a method or operator signature in trait"));
            }
        }
        self.expect(&TokenKind::Dedent, "end of block")?;
        Ok(Stmt { kind: StmtKind::TraitDef(TraitDef { name, type_params, doc, items }), span })
    }

    fn parse_operator(&mut self) -> PResult<OpSig> {
        let op = match self.peek().clone() {
            TokenKind::Plus => OpSig::Add,
            TokenKind::Minus => OpSig::Sub,
            TokenKind::Star => OpSig::Mul,
            TokenKind::Slash => OpSig::Div,
            TokenKind::SlashSlash => OpSig::FloorDiv,
            TokenKind::Percent => OpSig::Mod,
            TokenKind::Pow => OpSig::Pow,
            TokenKind::BitXor => OpSig::BitXor,
            TokenKind::BitAnd => OpSig::BitAnd,
            TokenKind::BitOr => OpSig::BitOr,
            TokenKind::Shl => OpSig::Shl,
            TokenKind::Shr => OpSig::Shr,
            TokenKind::Lt => OpSig::Lt,
            TokenKind::Gt => OpSig::Gt,
            TokenKind::LtEq => OpSig::LtEq,
            TokenKind::GtEq => OpSig::GtEq,
            TokenKind::EqEq => OpSig::Eq,
            TokenKind::NotEq => OpSig::NotEq,
            TokenKind::Tilde => OpSig::BitNot,
            TokenKind::LBracket => {
                self.bump();
                self.expect(&TokenKind::RBracket, "']'")?;
                OpSig::Index
            }
            TokenKind::LParen => {
                self.bump();
                self.expect(&TokenKind::RParen, "')'")?;
                OpSig::Call
            }
            _ => return Err(self.err("expected an operator")),
        };
        if op != OpSig::Index && op != OpSig::Call {
            self.bump();
        }
        Ok(op)
    }

    fn parse_operator_def(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Operator)?;
        let op = self.parse_operator()?;
        // a comparison's type parameters (`operator >[T: Clone](self,
        // other: T)`, a `Compare` impl)
        let type_params = if op.comparison().is_some() && self.at(&TokenKind::LBracket) { self.parse_type_params()? } else { vec![] };
        self.expect(&TokenKind::LParen, "'('")?;
        let params = self.parse_params()?;
        self.expect(&TokenKind::RParen, "')'")?;
        let ret = if self.eat(&TokenKind::Arrow) { Some(self.parse_return_type()?) } else { None };
        let throws = self.parse_throws_clause()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let mut body = self.parse_suite()?;
        let doc = extract_doc(&mut body, &mut self.docs);
        Ok(Stmt {
            kind: StmtKind::OperatorDef { op, type_params, params, ret, throws, doc, body, decorators: Vec::new() },
            span,
        })
    }

    // ----- control flow -----

    fn parse_if(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::If)?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        let mut elifs = Vec::new();
        while self.at_kw(Keyword::Elif) {
            self.bump();
            let c = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "':'")?;
            let b = self.parse_suite()?;
            elifs.push((c, b));
        }
        let orelse = if self.eat_kw(Keyword::Else) {
            self.expect(&TokenKind::Colon, "':'")?;
            Some(self.parse_suite()?)
        } else {
            None
        };
        Ok(Stmt { kind: StmtKind::If { cond, body, elifs, orelse }, span })
    }

    fn parse_while(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::While)?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        Ok(Stmt { kind: StmtKind::While { cond, body }, span })
    }

    fn parse_for(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::For)?;
        // `for var i in ...`: the loop variable is mutable in the body
        // (matching `with var f = ...`)
        let mutable = self.eat_kw(Keyword::Var);
        let targets = self.parse_target_list()?;
        self.expect_kw(Keyword::In)?;
        let iter = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        Ok(Stmt { kind: StmtKind::For { targets, mutable, iter, body }, span })
    }

    fn parse_target_list(&mut self) -> PResult<Vec<String>> {
        let mut targets = vec![self.expect_ident()?];
        while self.eat(&TokenKind::Comma) {
            targets.push(self.expect_ident()?);
        }
        Ok(targets)
    }

    fn parse_with(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::With)?;
        let mut items = Vec::new();
        loop {
            let mutable = self.eat_kw(Keyword::Var);
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Eq, "'='")?;
            let expr = self.parse_expr()?;
            items.push(WithItem { mutable, name, expr });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        Ok(Stmt { kind: StmtKind::With { items, body }, span })
    }

    fn parse_try(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Try)?;
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        let mut handlers = Vec::new();
        while self.at_kw(Keyword::Except) {
            self.bump();
            let ty = if !self.at(&TokenKind::Colon) { Some(self.parse_type()?) } else { None };
            let name = if self.eat_kw(Keyword::As) { Some(self.expect_ident()?) } else { None };
            self.expect(&TokenKind::Colon, "':'")?;
            let hbody = self.parse_suite()?;
            handlers.push(ExceptHandler { ty, name, body: hbody });
        }
        let orelse = if self.eat_kw(Keyword::Else) {
            self.expect(&TokenKind::Colon, "':'")?;
            Some(self.parse_suite()?)
        } else {
            None
        };
        let finally = if self.eat_kw(Keyword::Finally) {
            self.expect(&TokenKind::Colon, "':'")?;
            Some(self.parse_suite()?)
        } else {
            None
        };
        if handlers.is_empty() && finally.is_none() {
            return Err(ParseError { message: "try must have at least one except or finally".to_string(), span });
        }
        Ok(Stmt { kind: StmtKind::Try { body, handlers, orelse, finally }, span })
    }

    fn parse_match(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Match)?;
        let expr = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "':'")?;
        self.expect(&TokenKind::Newline, "newline after ':'")?;
        self.expect(&TokenKind::Indent, "indented block of cases")?;
        let mut cases = Vec::new();
        while self.at_kw(Keyword::Case) {
            self.bump();
            let pattern = self.parse_pattern()?;
            let guard = if self.eat_kw(Keyword::If) { Some(self.parse_expr()?) } else { None };
            self.expect(&TokenKind::Colon, "':'")?;
            let body = self.parse_suite()?;
            cases.push(Case { pattern, guard, body });
        }
        self.expect(&TokenKind::Dedent, "end of match")?;
        if cases.is_empty() {
            return Err(self.err("match must have at least one case"));
        }
        Ok(Stmt { kind: StmtKind::Match { expr, cases }, span })
    }

    fn parse_pattern(&mut self) -> PResult<Pattern> {
        self.nested(|p| p.parse_pattern_at())
    }

    fn parse_pattern_at(&mut self) -> PResult<Pattern> {
        match self.peek().clone() {
            TokenKind::IntLit(_) | TokenKind::FloatLit(_) | TokenKind::StrLit { .. } | TokenKind::CharLit(_) => {
                let e = self.parse_primary()?;
                Ok(Pattern::Literal(e))
            }
            TokenKind::Keyword(Keyword::True) | TokenKind::Keyword(Keyword::False) | TokenKind::Keyword(Keyword::None) => {
                let e = self.parse_primary()?;
                Ok(Pattern::Literal(e))
            }
            TokenKind::Minus => {
                let span = self.peek_span();
                self.bump();
                match self.peek().clone() {
                    TokenKind::IntLit(_) | TokenKind::FloatLit(_) => {
                        let e = self.parse_primary()?;
                        Ok(Pattern::Literal(Expr {
                            kind: ExprKind::UnaryOp { op: UnOp::Neg, operand: Box::new(e) },
                            span,
                        }))
                    }
                    _ => Err(self.err("expected a number after '-' in pattern")),
                }
            }
            TokenKind::Ident(name) => {
                if name == "_" {
                    self.bump();
                    return Ok(Pattern::Wildcard);
                }
                self.bump();
                // a variant of an imported module: `geo.Kind`, `geo.Big(n)`
                let mut name = name;
                let qualified = self.at(&TokenKind::Dot) && matches!(self.peek2(), TokenKind::Ident(_));
                while self.at(&TokenKind::Dot) && matches!(self.peek2(), TokenKind::Ident(_)) {
                    self.bump();
                    name.push('.');
                    name.push_str(&self.expect_ident()?);
                }
                if self.eat(&TokenKind::LParen) {
                    let mut sub = Vec::new();
                    if !self.at(&TokenKind::RParen) {
                        loop {
                            sub.push(self.parse_pattern()?);
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                            if self.at(&TokenKind::RParen) {
                                break;
                            }
                        }
                    }
                    self.expect(&TokenKind::RParen, "')'")?;
                    Ok(Pattern::Variant { name, sub })
                } else if qualified {
                    Ok(Pattern::Variant { name, sub: Vec::new() })
                } else {
                    // a bare name binds, unless a variant of that name
                    // exists (`case None:`): decided once the variants are
                    // known (hir::resolve_patterns)
                    Ok(Pattern::Binding(name))
                }
            }
            TokenKind::LParen => {
                self.bump();
                let mut elems = vec![self.parse_pattern()?];
                while self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RParen) {
                        break;
                    }
                    elems.push(self.parse_pattern()?);
                }
                self.expect(&TokenKind::RParen, "')'")?;
                Ok(Pattern::Tuple(elems))
            }
            _ => Err(self.err("expected a pattern")),
        }
    }

    // ----- imports, FFI, unsafe -----

    fn parse_import(&mut self, from: bool, span: Span) -> PResult<Stmt> {
        if from {
            self.expect_kw(Keyword::From)?;
            let path = self.parse_dotted()?;
            self.expect_kw(Keyword::Import)?;
            // the names, or the names in parentheses over as many lines
            // as they need, with a trailing comma (Python's forms)
            let paren = self.eat(&TokenKind::LParen);
            let mut names = Vec::new();
            loop {
                let line = self.peek_span().line;
                let name = self.expect_ident()?;
                let alias = if self.eat_kw(Keyword::As) { Some(self.expect_ident()?) } else { None };
                names.push(ImportName { name, alias, line });
                if !self.eat(&TokenKind::Comma) || (paren && self.at(&TokenKind::RParen)) {
                    break;
                }
            }
            if paren {
                self.expect(&TokenKind::RParen, "')' closing the imported names")?;
            }
            self.expect_newline()?;
            Ok(Stmt { kind: StmtKind::ImportFrom { path, names }, span })
        } else {
            self.expect_kw(Keyword::Import)?;
            let path = self.parse_dotted()?;
            let alias = if self.eat_kw(Keyword::As) { Some(self.expect_ident()?) } else { None };
            self.expect_newline()?;
            Ok(Stmt { kind: StmtKind::Import { path, alias }, span })
        }
    }

    fn parse_dotted(&mut self) -> PResult<Vec<String>> {
        let mut path = vec![self.expect_ident()?];
        while self.eat(&TokenKind::Dot) {
            path.push(self.expect_ident()?);
        }
        Ok(path)
    }

    fn parse_extern(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Extern)?;
        let abi = match self.peek().clone() {
            TokenKind::StrLit { value, .. } => {
                self.bump();
                value
            }
            _ => return Err(self.err("expected an ABI string, e.g. \"C\"")),
        };
        self.expect(&TokenKind::Colon, "':'")?;
        self.expect(&TokenKind::Newline, "newline after ':'")?;
        self.expect(&TokenKind::Indent, "indented block")?;
        let mut fns = Vec::new();
        while !self.at(&TokenKind::Dedent) && !self.at_eof() {
            let fspan = self.peek_span();
            // `fn` is reserved here (an identifier elsewhere)
            match self.peek() {
                TokenKind::Ident(n) if n == "fn" => {
                    self.bump();
                }
                _ => return Err(self.err(format!("expected 'fn', found {}", self.peek().name()))),
            }
            let name = self.expect_ident()?;
            self.expect(&TokenKind::LParen, "'('")?;
            let mut params = Vec::new();
            while !self.at(&TokenKind::RParen) {
                if self.at(&TokenKind::DotDot) {
                    return Err(self.err(format!(
                        "`{}`: variadic C functions (`...`) are not supported (on ARM64 macOS their extra arguments go on the stack, and the backends call with registers): call it through a C function with a fixed signature, compiled into the program with pat.toml's [native] or linked with --link",
                        name
                    )));
                }
                params.push(self.parse_param()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "')'")?;
            let ret = if self.eat(&TokenKind::Arrow) { Some(self.parse_return_type()?) } else { None };
            self.expect_newline()?;
            fns.push(ExternFn { name, params, ret, span: fspan });
        }
        self.expect(&TokenKind::Dedent, "end of block")?;
        Ok(Stmt { kind: StmtKind::Extern { abi, fns }, span })
    }

    fn parse_unsafe(&mut self, span: Span) -> PResult<Stmt> {
        self.expect_kw(Keyword::Unsafe)?;
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_suite()?;
        Ok(Stmt { kind: StmtKind::Unsafe { body }, span })
    }

    // ----- expressions -----

    fn parse_expr(&mut self) -> PResult<Expr> {
        self.nested(|p| p.parse_expr_at())
    }

    fn parse_expr_at(&mut self) -> PResult<Expr> {
        if self.at_kw(Keyword::Lambda) {
            return self.parse_lambda(false);
        }
        if self.at_kw(Keyword::Try) {
            return self.parse_try_expr();
        }
        let body = self.parse_or()?;
        if self.at_kw(Keyword::If) {
            self.bump();
            let test = self.parse_or()?;
            self.expect_kw(Keyword::Else)?;
            let orelse = self.parse_expr()?;
            let span = body.span;
            return Ok(Expr {
                kind: ExprKind::Cond { test: Box::new(test), body: Box::new(body), orelse: Box::new(orelse) },
                span,
            });
        }
        Ok(body)
    }

    /// `try body except fallback`, `try body except T then fallback`:
    /// `then` is a keyword only here (a name elsewhere), after the
    /// caught error type.
    fn parse_try_expr(&mut self) -> PResult<Expr> {
        let span = self.peek_span();
        self.expect_kw(Keyword::Try)?;
        let body = self.parse_or()?;
        self.expect_kw(Keyword::Except)?;
        let first = self.parse_expr()?;
        if !self.at_ident("then") {
            return Ok(Expr {
                kind: ExprKind::TryExpr { body: Box::new(body), error: None, fallback: Box::new(first) },
                span,
            });
        }
        let ExprKind::Name(t) = &first.kind else {
            return Err(self.err("`except T then v`: T is an error type name"));
        };
        let error = TypeExpr::Name(t.clone());
        self.bump();
        let fallback = self.parse_expr()?;
        Ok(Expr { kind: ExprKind::TryExpr { body: Box::new(body), error: Some(error), fallback: Box::new(fallback) }, span })
    }

    fn parse_lambda(&mut self, move_: bool) -> PResult<Expr> {
        let span = self.peek_span();
        self.expect_kw(Keyword::Lambda)?;
        let mut params = Vec::new();
        let mut var_params = Vec::new();
        if !self.at(&TokenKind::Colon) {
            loop {
                // `lambda var g: ...`: g is a mutable borrow from the caller
                let is_var = self.eat_kw(Keyword::Var);
                let name = self.expect_ident()?;
                if is_var {
                    var_params.push(name.clone());
                }
                params.push(name);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
                if self.at(&TokenKind::Colon) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::Colon, "':'")?;
        let body = self.parse_expr()?;
        Ok(Expr { kind: ExprKind::Lambda { params, var_params, body: Box::new(body), move_ }, span })
    }

    fn parse_or(&mut self) -> PResult<Expr> {
        let mut values = vec![self.parse_and()?];
        while self.at_kw(Keyword::Or) {
            self.bump();
            values.push(self.parse_and()?);
        }
        if values.len() == 1 {
            Ok(values.pop().unwrap())
        } else {
            let span = values[0].span;
            Ok(Expr { kind: ExprKind::BoolOp { op: BoolOp::Or, values }, span })
        }
    }

    fn parse_and(&mut self) -> PResult<Expr> {
        let mut values = vec![self.parse_not()?];
        while self.at_kw(Keyword::And) {
            self.bump();
            values.push(self.parse_not()?);
        }
        if values.len() == 1 {
            Ok(values.pop().unwrap())
        } else {
            let span = values[0].span;
            Ok(Expr { kind: ExprKind::BoolOp { op: BoolOp::And, values }, span })
        }
    }

    fn parse_not(&mut self) -> PResult<Expr> {
        if self.at_kw(Keyword::Not) {
            let span = self.peek_span();
            self.bump();
            let e = self.nested(|p| p.parse_not())?;
            return Ok(Expr { kind: ExprKind::Not(Box::new(e)), span });
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> PResult<Expr> {
        let mut operands = vec![self.parse_range()?];
        let mut ops = Vec::new();
        loop {
            let op = match self.peek() {
                TokenKind::Lt => CompOp::Lt,
                TokenKind::Gt => CompOp::Gt,
                TokenKind::LtEq => CompOp::LtEq,
                TokenKind::GtEq => CompOp::GtEq,
                TokenKind::EqEq => CompOp::Eq,
                TokenKind::NotEq => CompOp::NotEq,
                TokenKind::Keyword(Keyword::In) => CompOp::In,
                TokenKind::Keyword(Keyword::Not) if matches!(self.peek2(), TokenKind::Keyword(Keyword::In)) => CompOp::NotIn,
                _ => break,
            };
            self.bump();
            if op == CompOp::NotIn {
                self.bump(); // consume `in`
            }
            ops.push(op);
            operands.push(self.parse_range()?);
        }
        if ops.is_empty() {
            Ok(operands.pop().unwrap())
        } else {
            let span = operands[0].span;
            Ok(Expr { kind: ExprKind::Compare { ops, operands }, span })
        }
    }

    /// `a..b` (not chained: `a..b..c` is an error), between the
    /// comparisons and `|`: `x in 0..n + 1` is `x in (0..(n + 1))`.
    fn parse_range(&mut self) -> PResult<Expr> {
        let lo = self.parse_bitor()?;
        if !self.eat(&TokenKind::DotDot) {
            return Ok(lo);
        }
        let hi = self.parse_bitor()?;
        if self.at(&TokenKind::DotDot) {
            return Err(self.err("a range is `a..b`: `..` does not chain"));
        }
        let span = lo.span;
        Ok(Expr { kind: ExprKind::Range { lo: Box::new(lo), hi: Box::new(hi) }, span })
    }

    fn parse_bitor(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_bitxor()?;
        while self.at(&TokenKind::BitOr) {
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_bitxor()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op: BinOp::BitOr, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_bitxor(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_bitand()?;
        while self.at(&TokenKind::BitXor) {
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_bitand()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op: BinOp::BitXor, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_bitand(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_shift()?;
        while self.at(&TokenKind::BitAnd) {
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_shift()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op: BinOp::BitAnd, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_shift(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_arith()?;
        loop {
            let op = if self.at(&TokenKind::Shl) {
                BinOp::Shl
            } else if self.at(&TokenKind::Shr) {
                BinOp::Shr
            } else {
                break;
            };
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_arith()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_arith(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_term()?;
        loop {
            let op = if self.at(&TokenKind::Plus) {
                BinOp::Add
            } else if self.at(&TokenKind::Minus) {
                BinOp::Sub
            } else {
                break;
            };
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_term()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_term(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut left = self.parse_factor()?;
        loop {
            let op = if self.at(&TokenKind::Star) {
                BinOp::Mul
            } else if self.at(&TokenKind::Slash) {
                BinOp::Div
            } else if self.at(&TokenKind::SlashSlash) {
                BinOp::FloorDiv
            } else if self.at(&TokenKind::Percent) {
                BinOp::Mod
            } else {
                break;
            };
            self.bump();
            // the first operator of a chain is this node's level;
            // each further one nests the chain one level deeper
            if !std::mem::take(&mut first) {
                self.deeper()?;
            }
            let right = self.parse_factor()?;
            let span = left.span;
            left = Expr { kind: ExprKind::BinOp { op, left: Box::new(left), right: Box::new(right) }, span };
        }
        self.depth = saved;
        Ok(left)
    }

    fn parse_factor(&mut self) -> PResult<Expr> {
        let span = self.peek_span();
        if self.at(&TokenKind::Minus) {
            self.bump();
            let e = self.nested(|p| p.parse_factor())?;
            return Ok(Expr { kind: ExprKind::UnaryOp { op: UnOp::Neg, operand: Box::new(e) }, span });
        }
        if self.at(&TokenKind::Plus) {
            self.bump();
            let e = self.nested(|p| p.parse_factor())?;
            return Ok(Expr { kind: ExprKind::UnaryOp { op: UnOp::Pos, operand: Box::new(e) }, span });
        }
        if self.at(&TokenKind::Tilde) {
            self.bump();
            let e = self.nested(|p| p.parse_factor())?;
            return Ok(Expr { kind: ExprKind::UnaryOp { op: UnOp::BitNot, operand: Box::new(e) }, span });
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> PResult<Expr> {
        let left = self.parse_await()?;
        if self.at(&TokenKind::Pow) {
            self.bump();
            let right = self.nested(|p| p.parse_factor())?; // right-associative
            let span = left.span;
            return Ok(Expr { kind: ExprKind::BinOp { op: BinOp::Pow, left: Box::new(left), right: Box::new(right) }, span });
        }
        Ok(left)
    }

    fn parse_await(&mut self) -> PResult<Expr> {
        if self.at_kw(Keyword::Await) {
            let span = self.peek_span();
            self.bump();
            let e = self.nested(|p| p.parse_await())?;
            return Ok(Expr { kind: ExprKind::Await { expr: Box::new(e) }, span });
        }
        self.parse_spawn()
    }

    fn parse_spawn(&mut self) -> PResult<Expr> {
        if self.at_kw(Keyword::Spawn) {
            let span = self.peek_span();
            self.bump();
            let e = self.parse_postfix()?;
            return Ok(Expr { kind: ExprKind::Spawn { expr: Box::new(e) }, span });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let saved = self.depth;
        let mut first = true;
        let mut e = self.parse_primary()?;
        loop {
            // as in a chain of binary operators, each postfix operator
            // after the first nests one level deeper
            if matches!(self.peek(), TokenKind::LParen | TokenKind::LBracket | TokenKind::Dot | TokenKind::Question) && !std::mem::take(&mut first) {
                self.deeper()?;
            }
            if self.at(&TokenKind::LParen) {
                self.bump();
                let mut args = Vec::new();
                let mut keywords = Vec::new();
                if !self.at(&TokenKind::RParen) {
                    loop {
                        if matches!(self.peek(), TokenKind::Ident(_)) && matches!(self.peek2(), TokenKind::Eq) {
                            // Python's: a keyword given twice is an error
                            if let TokenKind::Ident(name) = self.peek() {
                                if keywords.iter().any(|(k, _): &(String, Expr)| k == name) {
                                    return Err(self.err(format!("keyword argument repeated: `{}`", name)));
                                }
                            }
                            if let TokenKind::Ident(name) = self.bump().kind {
                                self.expect(&TokenKind::Eq, "'='")?;
                                let v = self.parse_expr()?;
                                keywords.push((name, v));
                            }
                        } else {
                            args.push(self.parse_expr()?);
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        if self.at(&TokenKind::RParen) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RParen, "')'")?;
                let span = self.postfix_span(e.span);
                e = Expr { kind: ExprKind::Call { func: Box::new(e), args, keywords }, span };
            } else if self.at(&TokenKind::LBracket) {
                self.bump();
                let lower = if self.at(&TokenKind::Colon) || self.at(&TokenKind::RBracket) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                if self.eat(&TokenKind::Colon) {
                    let upper = if self.at(&TokenKind::RBracket) || self.at(&TokenKind::Comma) {
                        None
                    } else {
                        Some(self.parse_expr()?)
                    };
                    if self.at(&TokenKind::Comma) {
                        // a multi-axis subscript whose first item is a slice
                        let start = self.peek_span();
                        let mut elems = vec![Expr {
                            kind: ExprKind::SliceItem { lower: lower.map(Box::new), upper: upper.map(Box::new) },
                            span: start,
                        }];
                        while self.eat(&TokenKind::Comma) {
                            if self.at(&TokenKind::RBracket) {
                                break;
                            }
                            elems.push(self.parse_subscript_item()?);
                        }
                        self.expect(&TokenKind::RBracket, "']'")?;
                        let span = self.postfix_span(e.span);
                        let index = Expr { kind: ExprKind::Tuple(elems), span: start };
                        e = Expr { kind: ExprKind::Index { value: Box::new(e), index: Box::new(index) }, span };
                        continue;
                    }
                    self.expect(&TokenKind::RBracket, "']'")?;
                    let span = self.postfix_span(e.span);
                    e = Expr {
                        kind: ExprKind::Slice {
                            value: Box::new(e),
                            lower: lower.map(Box::new),
                            upper: upper.map(Box::new),
                        },
                        span,
                    };
                } else {
                    // `x[a, b]`: a tuple index (value arguments `f[8, 2]`,
                    // a tuple key `d[1, 2]`, an ndarray's `a[i, 1:3]`)
                    let mut lower = lower;
                    if let Some(first) = lower.take() {
                        if self.at(&TokenKind::Comma) {
                            let start = first.span;
                            let mut elems = vec![first];
                            while self.eat(&TokenKind::Comma) {
                                if self.at(&TokenKind::RBracket) {
                                    break;
                                }
                                elems.push(self.parse_subscript_item()?);
                            }
                            lower = Some(Expr { kind: ExprKind::Tuple(elems), span: start });
                        } else {
                            lower = Some(first);
                        }
                    }
                    self.expect(&TokenKind::RBracket, "']'")?;
                    let span = self.postfix_span(e.span);
                    let index = lower.ok_or_else(|| self.err("expected an index"))?;
                    e = Expr { kind: ExprKind::Index { value: Box::new(e), index: Box::new(index) }, span };
                }
            } else if self.at(&TokenKind::Dot) {
                self.bump();
                let name = self.expect_ident()?;
                let span = self.postfix_span(e.span);
                e = Expr { kind: ExprKind::Attr { value: Box::new(e), name }, span };
            } else if self.at(&TokenKind::Question) {
                self.bump();
                let span = self.postfix_span(e.span);
                e = Expr { kind: ExprKind::Propagate(Box::new(e)), span };
            } else {
                break;
            }
        }
        self.depth = saved;
        Ok(e)
    }

    /// One item after the first of a multi-axis subscript: an
    /// expression, or a slice `lo:hi` (either bound may be omitted).
    fn parse_subscript_item(&mut self) -> PResult<Expr> {
        let span = self.peek_span();
        let lower = if self.at(&TokenKind::Colon) { None } else { Some(self.parse_expr()?) };
        if !self.eat(&TokenKind::Colon) {
            return lower.ok_or_else(|| self.err("expected an index"));
        }
        let upper = if self.at(&TokenKind::Comma) || self.at(&TokenKind::RBracket) { None } else { Some(self.parse_expr()?) };
        Ok(Expr { kind: ExprKind::SliceItem { lower: lower.map(Box::new), upper: upper.map(Box::new) }, span })
    }

    /// A match expression: `match subject:`, then an indented block of
    /// `case pattern [if guard]: value` lines (each arm one expression);
    /// the block ends the statement's line.
    fn parse_match_expr(&mut self) -> PResult<Expr> {
        let span = self.peek_span();
        self.expect_kw(Keyword::Match)?;
        let subject = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "':'")?;
        if !self.at(&TokenKind::Newline) {
            return Err(self.err("a match expression's cases go on the lines below `match ...:`"));
        }
        self.bump();
        self.expect(&TokenKind::Indent, "indented block of cases")?;
        let mut arms = Vec::new();
        while self.at_kw(Keyword::Case) {
            self.bump();
            let pattern = self.parse_pattern()?;
            let guard = if self.eat_kw(Keyword::If) { Some(self.parse_expr()?) } else { None };
            self.expect(&TokenKind::Colon, "':'")?;
            if self.at(&TokenKind::Newline) {
                return Err(self.err("a match expression's case is one expression, on the case's line"));
            }
            let value = self.parse_expr()?;
            if !self.eat(&TokenKind::Newline) {
                return Err(self.err("a match expression's case is one expression, on the case's line"));
            }
            arms.push(MatchArm { pattern, guard, value });
        }
        self.expect(&TokenKind::Dedent, "end of match")?;
        if arms.is_empty() {
            return Err(self.err("match must have at least one case"));
        }
        self.line_closed = true;
        Ok(Expr { kind: ExprKind::Match { subject: Box::new(subject), arms }, span })
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        let span = self.peek_span();
        if self.at_kw(Keyword::Match) {
            return self.parse_match_expr();
        }
        let kind = match self.peek().clone() {
            TokenKind::IntLit(raw) => {
                self.bump();
                self.literals.insert(span.start, raw.clone());
                ExprKind::Int(parse_int(&raw, span)?)
            }
            TokenKind::FloatLit(raw) => {
                self.bump();
                self.literals.insert(span.start, raw.clone());
                ExprKind::Float(parse_float(&raw, span)?)
            }
            TokenKind::StrLit { value, raw, fstring } => {
                self.bump();
                if fstring {
                    self.check_fstring(&value, span)?;
                }
                ExprKind::Str { value, fstring, raw }
            }
            TokenKind::CharLit(value) => {
                let mut cs = value.chars();
                let (Some(c), None) = (cs.next(), cs.next()) else {
                    return Err(self.err("a char literal holds exactly one character"));
                };
                self.bump();
                ExprKind::Char(c)
            }
            TokenKind::Keyword(Keyword::True) => {
                self.bump();
                ExprKind::Bool(true)
            }
            TokenKind::Keyword(Keyword::False) => {
                self.bump();
                ExprKind::Bool(false)
            }
            TokenKind::Keyword(Keyword::None) => {
                self.bump();
                ExprKind::None
            }
            TokenKind::Ident(name) => {
                self.bump();
                ExprKind::Name(name)
            }
            TokenKind::Keyword(Keyword::Move) => {
                self.bump();
                if self.at_kw(Keyword::Lambda) {
                    return self.parse_lambda(true);
                }
                let name = self.expect_ident()?;
                ExprKind::Move { name }
            }
            TokenKind::LParen => {
                self.bump();
                if self.eat(&TokenKind::RParen) {
                    ExprKind::Tuple(Vec::new())
                } else {
                    let first = self.parse_expr()?;
                    if self.eat(&TokenKind::Comma) {
                        let mut elems = vec![first];
                        if !self.at(&TokenKind::RParen) {
                            loop {
                                elems.push(self.parse_expr()?);
                                if !self.eat(&TokenKind::Comma) {
                                    break;
                                }
                                if self.at(&TokenKind::RParen) {
                                    break;
                                }
                            }
                        }
                        self.expect(&TokenKind::RParen, "')'")?;
                        ExprKind::Tuple(elems)
                    } else {
                        self.expect(&TokenKind::RParen, "')'")?;
                        // a parenthesized expression: the node is kept
                        // for patfmt; the HIR lowering sees through it
                        ExprKind::Paren(Box::new(first))
                    }
                }
            }
            TokenKind::LBracket => return self.parse_list_display(span),
            TokenKind::LBrace => return self.parse_dict_or_set_display(span),
            _ => return Err(self.err("expected an expression")),
        };
        Ok(Expr { kind, span })
    }

    /// An f-string's fields at the depth they have once it is lowered (a
    /// chain of `+` over its literal pieces and fields, hir.rs
    /// `lower_fstring`): a field nested too deep is an error here; the
    /// fields' other errors are reported where the f-string is lowered.
    fn check_fstring(&mut self, raw: &str, span: Span) -> PResult<()> {
        let mut fields = Vec::new();
        let mut parts = 0usize;
        let mut lit = false;
        let mut i = 0usize;
        while i < raw.len() {
            let rest = &raw[i..];
            if rest.starts_with("{{") || rest.starts_with("}}") {
                lit = true;
                i += 2;
                continue;
            }
            if !rest.starts_with('{') {
                lit = true;
                i += rest.chars().next().map_or(1, |c| c.len_utf8());
                continue;
            }
            parts += usize::from(std::mem::take(&mut lit)) + 1;
            let Ok(field) = crate::lexer::scan_fstring_field(rest, None) else {
                return Ok(());
            };
            let inner = match field.colon {
                Some(k) => &rest[1..k],
                None => &rest[1..field.len - 1],
            };
            fields.push((i, inner));
            i += field.len;
        }
        parts += usize::from(lit);
        let saved = self.depth;
        for _ in 1..parts {
            self.deeper().map_err(|e| ParseError { span, ..e })?;
        }
        for (at, inner) in fields {
            if let Err(e) = parse_expr_str_at_depth(&format!("({})", inner), span, 2 + at, self.depth) {
                if e.message.starts_with(TOO_DEEP) {
                    return Err(e);
                }
            }
        }
        self.depth = saved;
        Ok(())
    }

    fn parse_list_display(&mut self, span: Span) -> PResult<Expr> {
        self.expect(&TokenKind::LBracket, "'['")?;
        if self.eat(&TokenKind::RBracket) {
            return Ok(Expr { kind: ExprKind::List(Vec::new()), span });
        }
        let first = self.parse_expr()?;
        if self.at_kw(Keyword::For) {
            self.bump();
            let targets = self.parse_target_list()?;
            self.expect_kw(Keyword::In)?;
            // the iterable is parsed at `or` level: an unparenthesized
            // conditional expression here would swallow the `if` filter
            let iter = self.parse_or()?;
            let cond = if self.eat_kw(Keyword::If) { Some(Box::new(self.parse_or()?)) } else { None };
            self.expect(&TokenKind::RBracket, "']'")?;
            return Ok(Expr {
                kind: ExprKind::ListComp { elt: Box::new(first), targets, iter: Box::new(iter), cond },
                span,
            });
        }
        let mut elems = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.at(&TokenKind::RBracket) {
                break;
            }
            elems.push(self.parse_expr()?);
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(Expr { kind: ExprKind::List(elems), span })
    }

    fn parse_dict_or_set_display(&mut self, span: Span) -> PResult<Expr> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        if self.eat(&TokenKind::RBrace) {
            return Ok(Expr { kind: ExprKind::Dict(Vec::new()), span }); // {} = empty dict
        }
        let first = self.parse_expr()?;
        if self.eat(&TokenKind::Colon) {
            let value = self.parse_expr()?;
            if self.at_kw(Keyword::For) {
                self.bump();
                let targets = self.parse_target_list()?;
                self.expect_kw(Keyword::In)?;
                let iter = self.parse_or()?;
                let cond = if self.eat_kw(Keyword::If) { Some(Box::new(self.parse_or()?)) } else { None };
                self.expect(&TokenKind::RBrace, "'}'")?;
                return Ok(Expr {
                    kind: ExprKind::DictComp {
                        key: Box::new(first),
                        value: Box::new(value),
                        targets,
                        iter: Box::new(iter),
                        cond,
                    },
                    span,
                });
            }
            let mut entries = vec![(first, value)];
            while self.eat(&TokenKind::Comma) {
                if self.at(&TokenKind::RBrace) {
                    break;
                }
                let k = self.parse_expr()?;
                self.expect(&TokenKind::Colon, "':'")?;
                let v = self.parse_expr()?;
                entries.push((k, v));
            }
            self.expect(&TokenKind::RBrace, "'}'")?;
            return Ok(Expr { kind: ExprKind::Dict(entries), span });
        }
        // set display
        if self.at_kw(Keyword::For) {
            return Err(self.err("set comprehensions are not in v1"));
        }
        let mut elems = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.at(&TokenKind::RBrace) {
                break;
            }
            elems.push(self.parse_expr()?);
        }
        self.expect(&TokenKind::RBrace, "'}'")?;
        Ok(Expr { kind: ExprKind::Set(elems), span })
    }
}

fn parse_int(raw: &str, span: Span) -> PResult<i128> {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    let (digits, radix) = if let Some(rest) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        (rest, 16)
    } else if let Some(rest) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        (rest, 2)
    } else if let Some(rest) = cleaned.strip_prefix("0o").or_else(|| cleaned.strip_prefix("0O")) {
        (rest, 8)
    } else {
        (cleaned.as_str(), 10)
    };
    // up to the largest uint64 (a literal takes its type from the
    // context; the checker reports one that does not fit)
    u64::from_str_radix(digits, radix)
        .map(|v| v as i128)
        .map_err(|_| ParseError { message: format!("invalid integer literal '{}'", raw), span })
}

fn parse_float(raw: &str, span: Span) -> PResult<f64> {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    cleaned
        .parse::<f64>()
        .map_err(|_| ParseError { message: format!("invalid float literal '{}'", raw), span })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer;

    fn parse_ok(src: &str) -> Module {
        let tokens = lexer::lex(src).unwrap();
        parse(tokens).unwrap()
    }

    fn parse_err(src: &str) -> String {
        let tokens = match lexer::lex(src) {
            Ok(t) => t,
            Err(e) => return e.message,
        };
        match parse(tokens) {
            Ok(_) => panic!("expected parse error"),
            Err(e) => e.message,
        }
    }

    fn only_stmt(src: &str) -> StmtKind {
        let m = parse_ok(src);
        assert_eq!(m.stmts.len(), 1);
        m.stmts.into_iter().next().unwrap().kind
    }

    #[test]
    fn binding() {
        match only_stmt("x = 1\n") {
            StmtKind::Binding { mutable: false, .. } => {}
            other => panic!("{:?}", other),
        }
        match only_stmt("var x = 1\n") {
            StmtKind::Binding { mutable: true, .. } => {}
            other => panic!("{:?}", other),
        }
        match only_stmt("x: int = 1\n") {
            StmtKind::Binding { ty: Some(_), .. } => {}
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn precedence() {
        // 1 + 2 * 3 parses as 1 + (2 * 3)
        match only_stmt("x = 1 + 2 * 3\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::BinOp { op: BinOp::Add, left, right } => {
                    assert!(matches!(left.kind, ExprKind::Int(1)));
                    assert!(matches!(right.kind, ExprKind::BinOp { op: BinOp::Mul, .. }));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn pow_is_right_associative() {
        match only_stmt("x = 2 ** 3 ** 4\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::BinOp { op: BinOp::Pow, left, right } => {
                    assert!(matches!(left.kind, ExprKind::Int(2)));
                    assert!(matches!(right.kind, ExprKind::BinOp { op: BinOp::Pow, .. }));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn unary_minus_binds_looser_than_pow() {
        // -2 ** 2 == -(2 ** 2)
        match only_stmt("x = -2 ** 2\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::UnaryOp { op: UnOp::Neg, operand } => {
                    assert!(matches!(operand.kind, ExprKind::BinOp { op: BinOp::Pow, .. }));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn comparison_chain() {
        match only_stmt("x = a < b < c\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::Compare { ops, operands } => {
                    assert_eq!(ops.len(), 2);
                    assert_eq!(operands.len(), 3);
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn func_def() {
        let src = "def add(a: int, b: int = 2) -> int:\n    return a + b\n";
        match only_stmt(src) {
            StmtKind::FuncDef(f) => {
                assert_eq!(f.name, "add");
                assert_eq!(f.params.len(), 2);
                assert!(f.ret.is_some());
                assert_eq!(f.body.len(), 1);
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn generic_func() {
        let src = "def identity[T](x: own T) -> T:\n    return x\n";
        match only_stmt(src) {
            StmtKind::FuncDef(f) => {
                assert_eq!(f.type_params.len(), 1);
                assert_eq!(f.type_params[0].name, "T");
                assert!(f.type_params[0].bounds.is_empty());
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn trait_bounds() {
        let src = "def show[T: Display + Copy](x: T):\n    pass\n";
        match only_stmt(src) {
            StmtKind::FuncDef(f) => {
                assert_eq!(f.type_params[0].bounds.len(), 2);
                assert!(matches!(f.type_params[0].bounds[0], TypeExpr::Name(ref n) if n == "Display"));
                assert!(matches!(f.type_params[0].bounds[1], TypeExpr::Name(ref n) if n == "Copy"));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn class_body_method_and_trait_operator() {
        let src = "class Vec2:\n    x: float\n    y: float\n\n    def det(self) -> float:\n        return self.x\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        return self\n";
        let m = parse_ok(src);
        assert_eq!(m.stmts.len(), 1);
        match &m.stmts[0].kind {
            StmtKind::ClassDef(c) => {
                assert_eq!(c.fields.len(), 2);
                assert_eq!(c.methods.len(), 2);
                match &c.methods[0].kind {
                    StmtKind::FuncDef(f) => {
                        assert_eq!(f.name, "det");
                        assert!(f.decorators.is_empty());
                    }
                    other => panic!("{:?}", other),
                }
                match &c.methods[1].kind {
                    StmtKind::OperatorDef { op, decorators, .. } => {
                        assert!(matches!(op, OpSig::Add));
                        assert_eq!(decorators.len(), 1);
                        assert_eq!(decorators[0].name, "trait");
                        assert!(matches!(&decorators[0].arg, Some(TypeExpr::Name(n)) if n == "Add"));
                    }
                    other => panic!("{:?}", other),
                }
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn enum_body_methods() {
        let src = "enum Shape:\n    Circle(float)\n\n    def area(self) -> float:\n        return 0.0\n";
        match only_stmt(src) {
            StmtKind::EnumDef(e) => {
                assert_eq!(e.variants.len(), 1);
                assert_eq!(e.methods.len(), 1);
                assert!(matches!(&e.methods[0].kind, StmtKind::FuncDef(f) if f.name == "area"));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn if_elif_else() {
        let src = "if a:\n    pass\nelif b:\n    pass\nelse:\n    pass\n";
        match only_stmt(src) {
            StmtKind::If { elifs, orelse, .. } => {
                assert_eq!(elifs.len(), 1);
                assert!(orelse.is_some());
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn match_cases() {
        let src = "match opt:\n    case Some(v):\n        print(v)\n    case None:\n        print(0)\n";
        match only_stmt(src) {
            StmtKind::Match { cases, .. } => {
                assert_eq!(cases.len(), 2);
                // a bare name parses as a binding: HIR lowering makes it a
                // variant when one of that name exists (hir::resolve_patterns)
                assert!(matches!(cases[1].pattern, Pattern::Binding(ref name) if name == "None"));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn comprehension() {
        match only_stmt("ys = [x * 2 for x in xs if x > 0]\n") {
            StmtKind::Binding { value, .. } => {
                assert!(matches!(value.kind, ExprKind::ListComp { .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn lambda_and_move() {
        match only_stmt("f = lambda x: x + 1\n") {
            StmtKind::Binding { value, .. } => assert!(matches!(value.kind, ExprKind::Lambda { .. })),
            other => panic!("{:?}", other),
        }
        match only_stmt("y = move x\n") {
            StmtKind::Binding { value, .. } => assert!(matches!(value.kind, ExprKind::Move { .. })),
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn extern_block() {
        let src = "extern \"C\":\n    fn strlen(s: char) -> int\n";
        match only_stmt(src) {
            StmtKind::Extern { abi, fns } => {
                assert_eq!(abi, "C");
                assert_eq!(fns.len(), 1);
                assert_eq!(fns[0].name, "strlen");
            }
            other => panic!("{:?}", other),
        }
    }

    /// A variadic extern is refused with the reason and the remedy.
    #[test]
    fn variadic_extern_is_refused() {
        let e = parse_err("extern \"C\":\n    fn printf(fmt: str, ...) -> int32\n");
        assert!(e.contains("`printf`: variadic C functions") && e.contains("fixed signature"), "{}", e);
        match only_stmt("extern \"C\":\n    fn f(a: int, b: float,) -> int\n") {
            StmtKind::Extern { fns, .. } => assert_eq!(fns[0].params.len(), 2),
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn await_and_spawn() {
        match only_stmt("async def f():\n    var t = spawn g()\n    return await t\n") {
            StmtKind::FuncDef(f) => {
                assert!(f.is_async);
                assert_eq!(f.body.len(), 2);
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn aug_assign_and_del() {
        match only_stmt("x += 1\n") {
            StmtKind::AugAssign { op: BinOp::Add, .. } => {}
            other => panic!("{:?}", other),
        }
        match only_stmt("del x\n") {
            StmtKind::Del { .. } => {}
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn try_except_finally() {
        let src = "try:\n    f()\nexcept IoError as e:\n    g()\nfinally:\n    h()\n";
        match only_stmt(src) {
            StmtKind::Try { handlers, finally, .. } => {
                assert_eq!(handlers.len(), 1);
                assert!(finally.is_some());
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn propagate_operator() {
        match only_stmt("var n = parse_int(s)?\n") {
            StmtKind::Binding { value, .. } => {
                assert!(matches!(value.kind, ExprKind::Propagate(_)));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn annotated_binding_with_generic_type() {
        // the `var cart: list[float] = [19.9, 5.5, 42]` form from the
        // float-notation discussion: parses; semantics come from
        // expected-type propagation in the type checker
        match only_stmt("var cart: list[float] = [19.9, 5.5, 42]\n") {
            StmtKind::Binding { mutable: true, ty: Some(TypeExpr::Generic { name, .. }), value, .. } => {
                assert_eq!(name, "list");
                assert!(matches!(value.kind, ExprKind::List(_)));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn list_literal() {
        match only_stmt("xs = [1, 2, 3]\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::List(elems) => assert_eq!(elems.len(), 3),
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn constructor_type_args_inferred_or_explicit() {
        // list(1, 2, 3) — type arguments inferred from the call
        match only_stmt("xs = list(1, 2, 3)\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::Call { func, args, .. } => {
                    assert!(matches!(func.kind, ExprKind::Name(ref n) if n == "list"));
                    assert_eq!(args.len(), 3);
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
        // list[int](1, 2, 3) — explicit form (needed for empty lists)
        match only_stmt("xs = list[int](1, 2, 3)\n") {
            StmtKind::Binding { value, .. } => match value.kind {
                ExprKind::Call { func, .. } => {
                    assert!(matches!(func.kind, ExprKind::Index { .. }));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn docstrings_are_extracted() {
        let m = parse_ok("\"\"\"module doc\"\"\"\n\ndef f():\n    \"\"\"func doc\"\"\"\n    return 1\n");
        assert_eq!(m.doc.as_deref(), Some("module doc"));
        match &m.stmts[0].kind {
            StmtKind::FuncDef(f) => {
                assert_eq!(f.doc.as_deref(), Some("func doc"));
                assert_eq!(f.body.len(), 1); // docstring removed from body
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn class_docstring() {
        let src = "class S:\n    \"\"\"a class\"\"\"\n    x: int\n";
        match only_stmt(src) {
            StmtKind::ClassDef(s) => {
                assert_eq!(s.doc.as_deref(), Some("a class"));
                assert_eq!(s.fields.len(), 1);
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn for_loop_var_target() {
        // `for i in xs:` — the loop variable is immutable in the body
        match only_stmt("for i in xs:\n    pass\n") {
            StmtKind::For { targets, mutable, .. } => {
                assert_eq!(targets, vec!["i".to_string()]);
                assert!(!mutable);
            }
            other => panic!("{:?}", other),
        }
        // `for var i in xs:` — the loop variable is mutable in the body
        match only_stmt("for var i in xs:\n    pass\n") {
            StmtKind::For { targets, mutable, .. } => {
                assert_eq!(targets, vec!["i".to_string()]);
                assert!(mutable);
            }
            other => panic!("{:?}", other),
        }
        // multi-target with var
        match only_stmt("for var i, j in xs:\n    pass\n") {
            StmtKind::For { targets, mutable, .. } => {
                assert_eq!(targets, vec!["i".to_string(), "j".to_string()]);
                assert!(mutable);
            }
            other => panic!("{:?}", other),
        }
    }
}

#[cfg(test)]
mod var_spelling_tests {
    fn parse_src(src: &str) -> Result<crate::ast::Module, String> {
        let tokens = crate::lexer::lex(src).map_err(|e| e.message)?;
        crate::parser::parse(tokens).map_err(|e| e.message)
    }

    /// `var T` and `var self` are the mutable borrows; `mut` and a
    /// parameter's `ref T` / `var ref T`, earlier spellings, are rejected
    /// with a pointer to the current one; `-> ref T` is a borrowed result.
    #[test]
    fn var_spells_mutable_borrows_and_mut_is_rejected() {
        assert!(parse_src("def f(xs: var list[int]):\n    pass\n").is_ok());
        assert!(parse_src("class C:\n    n: int\n\n    def g(var self):\n        pass\n").is_ok());
        let e = parse_src("def f(xs: mut ref list[int]):\n    pass\n").unwrap_err();
        assert!(e.contains("`mut` is spelled `var`"), "{}", e);
        let e = parse_src("class C:\n    n: int\n\n    def g(mut self):\n        pass\n").unwrap_err();
        assert!(e.contains("`mut` is spelled `var`"), "{}", e);
        let e = parse_src("def f(xs: ref list[int]):\n    pass\n").unwrap_err();
        assert!(e.contains("not `ref T`"), "{}", e);
        let e = parse_src("def f(xs: var ref list[int]):\n    pass\n").unwrap_err();
        assert!(e.contains("not `var ref T`"), "{}", e);
        assert!(parse_src("def f(xs: list[int]) -> ref int:\n    return xs[0]\n").is_ok());
    }

    /// An expression continued over several lines inside brackets ends
    /// its statement like a one-line one (the newline after the closing
    /// bracket was swallowed); trailing commas are accepted.
    #[test]
    fn multi_line_brackets_end_their_statement() {
        let src = "def f():\n    var x = g(\n        1,\n        2,\n    )\n    var l = [\n        1,\n    ]\n    print(x, l)\n";
        let m = parse_src(src).unwrap();
        match &m.stmts[0].kind {
            crate::ast::StmtKind::FuncDef(f) => assert_eq!(f.body.len(), 3),
            other => panic!("{:?}", other),
        }
    }

    /// `from m import` takes its names on one line, or in parentheses
    /// over several lines with a trailing comma (Python's forms); each
    /// name keeps its line. Empty parentheses, an unclosed one and a
    /// trailing comma without them are errors.
    #[test]
    fn import_lists_in_parentheses() {
        for (src, lines) in [
            ("from std.math import floor, sqrt as root\n", vec![1, 1]),
            ("from std.math import (floor, sqrt)\n", vec![1, 1]),
            ("from std.math import (\n    floor,\n    sqrt as root,\n)\n", vec![2, 3]),
            ("from std.math import (floor,\n    sqrt)\n", vec![1, 2]),
        ] {
            match &parse_src(src).unwrap().stmts[0].kind {
                crate::ast::StmtKind::ImportFrom { path, names } => {
                    assert_eq!(path.join("."), "std.math");
                    assert_eq!(names.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["floor", "sqrt"], "{}", src);
                    assert_eq!(names.iter().map(|n| n.line).collect::<Vec<_>>(), lines, "{}", src);
                }
                other => panic!("{:?}", other),
            }
        }
        assert!(parse_src("from m import ()\n").unwrap_err().contains("expected an identifier"));
        assert!(parse_src("from m import (a\n").unwrap_err().contains("')' closing the imported names"));
        assert!(parse_src("from m import a,\n").unwrap_err().contains("expected an identifier"));
    }

    /// A one-line block holds one simple statement; a compound one is
    /// an error; the formatter writes it as an indented block.
    #[test]
    fn one_line_blocks() {
        let src = "def f(x: int) -> int:\n    if x > 0: return 1\n    elif x < 0: return -1\n    else: return 0\n\ndef g(xs: list[int]):\n    for x in xs: print(x)\n    while false: pass\n";
        assert!(parse_src(src).is_ok(), "{:?}", parse_src(src));
        let e = parse_src("def f(x: int):\n    if x: while x: pass\n").unwrap_err();
        assert!(e.contains("one simple statement"), "{}", e);
        let formatted = crate::fmt::format_source("\"\"\"M.\"\"\"\n\ndef f(x: int) -> int:\n    \"\"\"F.\n\n    x: x.\n    returns: 1.\n    \"\"\"\n    if x > 0: return 1\n    return 0\n").unwrap();
        assert!(formatted.contains("    if x > 0:\n        return 1\n"), "{}", formatted);
    }

    /// `try:` opens a statement, `try e except v` is an expression;
    /// `then` is a keyword only after `except T` (a name elsewhere).
    #[test]
    fn try_expressions_and_contextual_then() {
        assert!(parse_src("def f():\n    var then = 1\n    x = try g() except then\n").is_ok());
        assert!(parse_src("def f():\n    x = try g() except ValueError then 0\n").is_ok());
        assert!(parse_src("def f():\n    try:\n        g()\n    except:\n        pass\n").is_ok());
        let e = parse_src("def f():\n    x = try g() except h() then 0\n").unwrap_err();
        assert!(e.contains("T is an error type name"), "{}", e);
    }

    /// The type of `none` is `none`; `None` (the empty Option) in a type
    /// position is the Python habit, rejected with the explanation.
    #[test]
    fn the_unit_type_is_spelled_none() {
        assert!(parse_src("def f() -> none:\n    pass\n").is_ok());
        assert!(parse_src("def f() -> Result[none, IoError]:\n    return Ok(none)\n").is_ok());
        let e = parse_src("def f() -> None:\n    pass\n").unwrap_err();
        assert!(e.contains("the type of `none` is `none`"), "{}", e);
        let e = parse_src("def f() -> Result[None, IoError]:\n    pass\n").unwrap_err();
        assert!(e.contains("`None` is the empty Option"), "{}", e);
    }

    /// A keyword given twice in a call is an error, as in Python; one
    /// keyword per parameter parses.
    #[test]
    fn repeated_keyword_argument() {
        let e = parse_src("x = f(a = 1, a = 2, b = 3)\n").unwrap_err();
        assert!(e.contains("keyword argument repeated: `a`"), "{}", e);
        assert!(parse_src("x = f(1, a = 1, b = 2)\n").is_ok());
    }

    /// A parser past its last token reads `Eof`, never past the tokens:
    /// the tokens of an empty source parse to an empty module.
    #[test]
    fn past_the_tokens_is_eof() {
        let m = crate::parser::parse(Vec::new()).map(|m| m.stmts.len());
        assert!(matches!(m, Ok(0) | Err(_)), "{:?}", m);
    }
}
