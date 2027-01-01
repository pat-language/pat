//! Lexer for pat: source text → token stream.
//!
//! Handles significant indentation (INDENT/DEDENT, Python-style), implicit
//! line joining inside brackets, explicit `\` continuations, comments, and
//! all literal forms from spec/grammar.md.

use std::fmt;

/// Whether a span's file id is the runtime library's or the compiler's
/// own (the library's files count down from `usize::MAX - 1`,
/// codegen::library_file_id; a program's modules count up from 0): the
/// one test of "library or generated code" every pass shares.
pub fn is_internal_file(file: usize) -> bool {
    file >= usize::MAX / 2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: usize, // byte offset
    pub end: usize,
    pub line: usize, // 1-based
    pub col: usize,  // 1-based
    /// the source file (an index into the program's modules; 0 for a
    /// single source) — a linked program spans several files
    pub file: usize,
}

impl Span {
    fn new(start: usize, end: usize, line: usize, col: usize) -> Span {
        Span { start, end, line, col, file: 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    And, As, Assert, Async, Await, Break, Case, Continue, Def, Del, Elif, Else,
    Enum, Except, Export, Extern, False, Finally, For, From, If,
    Import, In, Lambda, Match, Move, Mut, None, Not, Operator, Or, Own, Panic,
    Pass, Raise, Ref, Return, Spawn, Class, Throws, Trait, True, Try, Unsafe,
    Var, While, With, Yield, Private,
}

impl Keyword {
    pub fn from_str(s: &str) -> Option<Keyword> {
        Some(match s {
            "and" => Keyword::And,
            "as" => Keyword::As,
            "assert" => Keyword::Assert,
            "async" => Keyword::Async,
            "await" => Keyword::Await,
            "break" => Keyword::Break,
            "case" => Keyword::Case,
            "continue" => Keyword::Continue,
            "def" => Keyword::Def,
            "del" => Keyword::Del,
            "elif" => Keyword::Elif,
            "else" => Keyword::Else,
            "enum" => Keyword::Enum,
            "except" => Keyword::Except,
            "export" => Keyword::Export,
            "extern" => Keyword::Extern,
            "false" => Keyword::False,
            "finally" => Keyword::Finally,
            "for" => Keyword::For,
            "from" => Keyword::From,
            "if" => Keyword::If,
            "import" => Keyword::Import,
            "in" => Keyword::In,
            "lambda" => Keyword::Lambda,
            "match" => Keyword::Match,
            "move" => Keyword::Move,
            "mut" => Keyword::Mut,
            "none" => Keyword::None,
            "not" => Keyword::Not,
            "operator" => Keyword::Operator,
            "or" => Keyword::Or,
            "own" => Keyword::Own,
            "panic" => Keyword::Panic,
            "pass" => Keyword::Pass,
            "private" => Keyword::Private,
            "raise" => Keyword::Raise,
            "ref" => Keyword::Ref,
            "return" => Keyword::Return,
            "spawn" => Keyword::Spawn,
            "class" => Keyword::Class,
            "throws" => Keyword::Throws,
            "trait" => Keyword::Trait,
            "true" => Keyword::True,
            "try" => Keyword::Try,
            "unsafe" => Keyword::Unsafe,
            "var" => Keyword::Var,
            "while" => Keyword::While,
            "with" => Keyword::With,
            "yield" => Keyword::Yield,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Keyword::And => "and",
            Keyword::As => "as",
            Keyword::Assert => "assert",
            Keyword::Async => "async",
            Keyword::Await => "await",
            Keyword::Break => "break",
            Keyword::Case => "case",
            Keyword::Continue => "continue",
            Keyword::Def => "def",
            Keyword::Del => "del",
            Keyword::Elif => "elif",
            Keyword::Else => "else",
            Keyword::Enum => "enum",
            Keyword::Except => "except",
            Keyword::Export => "export",
            Keyword::Extern => "extern",
            Keyword::False => "false",
            Keyword::Finally => "finally",
            Keyword::For => "for",
            Keyword::From => "from",
            Keyword::If => "if",
            Keyword::Import => "import",
            Keyword::In => "in",
            Keyword::Lambda => "lambda",
            Keyword::Match => "match",
            Keyword::Move => "move",
            Keyword::Mut => "mut",
            Keyword::None => "none",
            Keyword::Not => "not",
            Keyword::Operator => "operator",
            Keyword::Or => "or",
            Keyword::Own => "own",
            Keyword::Panic => "panic",
            Keyword::Pass => "pass",
            Keyword::Private => "private",
            Keyword::Raise => "raise",
            Keyword::Ref => "ref",
            Keyword::Return => "return",
            Keyword::Spawn => "spawn",
            Keyword::Class => "class",
            Keyword::Throws => "throws",
            Keyword::Trait => "trait",
            Keyword::True => "true",
            Keyword::Try => "try",
            Keyword::Unsafe => "unsafe",
            Keyword::Var => "var",
            Keyword::While => "while",
            Keyword::With => "with",
            Keyword::Yield => "yield",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Keyword(Keyword),
    IntLit(String),
    FloatLit(String),
    StrLit { value: String, raw: bool, fstring: bool },
    /// A single-quoted literal of exactly one character: a `char`.
    CharLit(String),
    Newline,
    Indent,
    Dedent,
    Eof,
    // operators
    Plus, Minus, Star, Slash, SlashSlash, Percent, Pow,
    BitXor, BitAnd, BitOr, Shl, Shr,
    Lt, Gt, LtEq, GtEq, EqEq, NotEq, Eq,
    // punctuation
    LParen, RParen, LBracket, RBracket, LBrace, RBrace,
    Comma, Colon, Dot, DotDot, At, Arrow, Question, Tilde,
    // augmented assignment
    PlusEq, MinusEq, StarEq, SlashEq, SlashSlashEq, PercentEq, PowEq,
    BitXorEq, BitAndEq, BitOrEq, ShlEq, ShrEq,
}

impl TokenKind {
    pub fn name(&self) -> String {
        match self {
            TokenKind::Ident(s) => format!("identifier '{}'", s),
            TokenKind::Keyword(k) => format!("keyword '{}'", k.as_str()),
            TokenKind::IntLit(s) => format!("integer '{}'", s),
            TokenKind::FloatLit(s) => format!("float '{}'", s),
            TokenKind::StrLit { .. } => "string literal".to_string(),
            TokenKind::CharLit(_) => "char literal".to_string(),
            TokenKind::Newline => "end of line".to_string(),
            TokenKind::Indent => "INDENT".to_string(),
            TokenKind::Dedent => "DEDENT".to_string(),
            TokenKind::Eof => "end of file".to_string(),
            other => format!("'{}'", {
                let s = format!("{:?}", other);
                // render operator tokens readably: Plus -> "+", LParen -> "(", ...
                s
            }),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug)]
pub struct LexError {
    pub message: String,
    pub span: Span,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.span.line, self.span.col, self.message)
    }
}

/// A `#` comment (not a token: the parser never sees it). Kept for
/// `patfmt`, which re-attaches comments by line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub line: usize,
    pub col: usize,
    /// the text after `#`, trailing whitespace trimmed
    pub text: String,
}

pub fn lex(src: &str) -> Result<Vec<Token>, LexError> {
    lex_with_comments(src).map(|(t, _)| t)
}

/// Lex a file of a multi-file program: every span carries `file`.
pub fn lex_file(src: &str, file: usize) -> Result<Vec<Token>, LexError> {
    lex_with_comments_file(src, file).map(|(t, _)| t)
}

/// Lex, also returning the comments in source order (for `patfmt`).
pub fn lex_with_comments(src: &str) -> Result<(Vec<Token>, Vec<Comment>), LexError> {
    lex_with_comments_file(src, 0)
}

pub fn lex_with_comments_file(src: &str, file: usize) -> Result<(Vec<Token>, Vec<Comment>), LexError> {
    let mut lx = Lexer {
        file,
        src,
        // the columns and the offsets stay those of the file
        pos: src.len() - crate::without_mark(src).len(),
        line: 1,
        col: 1,
        tokens: Vec::new(),
        indents: vec![0],
        bracket_depth: 0,
        line_start: true,
        comments: Vec::new(),
    };
    lx.run()?;
    Ok((lx.tokens, lx.comments))
}

enum LineStart {
    Again, // blank or comment-only line was skipped
    Ready, // indentation processed, lex the first token of the line
    Eof,
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    line: usize,
    col: usize,
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    file: usize,
    indents: Vec<usize>,
    bracket_depth: usize,
    line_start: bool,
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(offset)
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn span(&self, start: usize, start_line: usize, start_col: usize) -> Span {
        let mut sp = Span::new(start, self.pos, start_line, start_col);
        sp.file = self.file;
        sp
    }

    fn push(&mut self, kind: TokenKind, span: Span) {
        self.tokens.push(Token { kind, span });
    }

    fn error(&self, message: impl Into<String>, start: usize, line: usize, col: usize) -> LexError {
        LexError {
            message: message.into(),
            span: Span::new(start, (self.pos).max(start + 1), line, col),
        }
    }

    fn run(&mut self) -> Result<(), LexError> {
        while self.pos < self.src.len() {
            if self.line_start && self.bracket_depth == 0 {
                match self.handle_line_start()? {
                    LineStart::Again => continue,
                    LineStart::Ready => {}
                    LineStart::Eof => break,
                }
            }
            let Some(c) = self.peek() else { break };
            match c {
                ' ' | '\t' => {
                    self.advance();
                }
                '\r' => {
                    self.advance();
                }
                '\n' => {
                    let (s, sl, sc) = (self.pos, self.line, self.col);
                    self.advance();
                    if self.bracket_depth == 0 {
                        self.push(TokenKind::Newline, self.span(s, sl, sc));
                    }
                    // inside brackets a newline only continues the line:
                    // no indentation to read, and the newline that ends
                    // the statement after the closing bracket is kept
                    self.line_start = self.bracket_depth == 0;
                }
                '\\' if self.peek_at(1) == Some('\n') => {
                    self.advance();
                    self.advance();
                    self.line_start = false;
                }
                '#' => {
                    let (line, col) = (self.line, self.col);
                    let start = self.pos;
                    while self.pos < self.src.len() && self.peek() != Some('\n') {
                        self.advance();
                    }
                    self.record_comment(line, col, start);
                }
                _ => self.lex_token()?,
            }
        }
        // End of input: terminate the last logical line, close open blocks.
        match self.tokens.last().map(|t| &t.kind) {
            Some(TokenKind::Newline) | Some(TokenKind::Indent) | Some(TokenKind::Dedent) | None => {}
            _ => {
                let (s, sl, sc) = (self.pos, self.line, self.col);
                self.push(TokenKind::Newline, self.span(s, sl, sc));
            }
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            let (s, sl, sc) = (self.pos, self.line, self.col);
            self.push(TokenKind::Dedent, self.span(s, sl, sc));
        }
        let (s, sl, sc) = (self.pos, self.line, self.col);
        self.push(TokenKind::Eof, self.span(s, sl, sc));
        Ok(())
    }

    fn handle_line_start(&mut self) -> Result<LineStart, LexError> {
        let mut p = self.pos;
        let mut indent = 0usize;
        loop {
            match self.src[p..].chars().next() {
                Some(' ') => {
                    indent += 1;
                    p += 1;
                }
                Some('\t') => {
                    return Err(self.error(
                        "tab used for indentation (use spaces)",
                        p,
                        self.line,
                        self.col + (p - self.pos),
                    ));
                }
                _ => break,
            }
        }
        match self.src[p..].chars().next() {
            None => return Ok(LineStart::Eof),
            Some('\n') | Some('\r') | Some('#') => {
                // Blank or comment-only line: skip it entirely (a
                // comment-only line is recorded for patfmt)
                let is_comment = self.src[p..].starts_with('#');
                let (line, col) = (self.line, self.col + (p - self.pos));
                while self.pos < self.src.len() && self.peek() != Some('\n') {
                    self.advance();
                }
                if is_comment {
                    self.record_comment(line, col, p);
                }
                if self.pos < self.src.len() {
                    self.advance(); // consume '\n'
                }
                return Ok(LineStart::Again);
            }
            _ => {}
        }
        // Consume the indentation.
        while self.pos < p {
            self.advance();
        }
        self.line_start = false;
        let top = *self.indents.last().unwrap();
        if indent > top {
            self.indents.push(indent);
            let (s, sl, sc) = (self.pos, self.line, self.col);
            self.push(TokenKind::Indent, self.span(s, sl, sc));
        } else if indent < top {
            while *self.indents.last().unwrap() > indent {
                self.indents.pop();
                let (s, sl, sc) = (self.pos, self.line, self.col);
                self.push(TokenKind::Dedent, self.span(s, sl, sc));
            }
            if *self.indents.last().unwrap() != indent {
                return Err(self.error("inconsistent indentation", self.pos, self.line, self.col));
            }
        }
        Ok(LineStart::Ready)
    }

    /// Record a comment running from `start` (the `#`) to the current
    /// position (end of line).
    fn record_comment(&mut self, line: usize, col: usize, start: usize) {
        let text = self.src[start + 1..self.pos].trim_end().to_string();
        self.comments.push(Comment { line, col, text });
    }

    fn lex_token(&mut self) -> Result<(), LexError> {
        let (s, sl, sc) = (self.pos, self.line, self.col);
        let c = self.peek().unwrap();
        if c.is_ascii_digit() || (c == '.' && self.peek_at(1).map_or(false, |c| c.is_ascii_digit())) {
            return self.lex_number();
        }
        if c == '\'' || c == '"' {
            return self.lex_string(s, sl, sc, false, false);
        }
        if c.is_ascii_alphabetic() || c == '_' {
            // String prefixes: r"...", f"...", rf"...", etc.
            let mut p = self.pos;
            while matches!(self.src[p..].chars().next(), Some('r') | Some('R') | Some('f') | Some('F')) {
                p += 1;
            }
            if p > self.pos && matches!(self.src[p..].chars().next(), Some('\'') | Some('"')) {
                let mut raw = false;
                let mut fstring = false;
                for ch in self.src[self.pos..p].chars() {
                    match ch {
                        'r' | 'R' => raw = true,
                        'f' | 'F' => fstring = true,
                        _ => {}
                    }
                }
                return self.lex_string(s, sl, sc, raw, fstring);
            }
            return self.lex_ident(s, sl, sc);
        }
        self.lex_operator(s, sl, sc)
    }

    fn lex_ident(&mut self, s: usize, sl: usize, sc: usize) -> Result<(), LexError> {
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                self.advance();
            } else {
                break;
            }
        }
        let text = &self.src[s..self.pos];
        let kind = match Keyword::from_str(text) {
            Some(kw) => TokenKind::Keyword(kw),
            None => TokenKind::Ident(text.to_string()),
        };
        self.push(kind, self.span(s, sl, sc));
        Ok(())
    }

    fn lex_number(&mut self) -> Result<(), LexError> {
        let (s, sl, sc) = (self.pos, self.line, self.col);
        let mut is_float = false;
        if self.peek() == Some('0') {
            let radix = match self.peek_at(1) {
                Some('x') | Some('X') => Some(16),
                Some('b') | Some('B') => Some(2),
                Some('o') | Some('O') => Some(8),
                _ => None,
            };
            if let Some(radix) = radix {
                self.advance();
                self.advance();
                self.consume_digits(radix);
                return self.finish_number(s, sl, sc, false);
            }
        }
        self.consume_digits(10);
        if self.peek() == Some('.') && self.peek_at(1).map_or(false, |c| c.is_ascii_digit()) {
            is_float = true;
            self.advance();
            self.consume_digits(10);
        }
        if matches!(self.peek(), Some('e') | Some('E')) {
            let (save_pos, save_col) = (self.pos, self.col);
            self.advance();
            if matches!(self.peek(), Some('+') | Some('-')) {
                self.advance();
            }
            if self.peek().map_or(false, |c| c.is_ascii_digit()) {
                is_float = true;
                self.consume_digits(10);
            } else {
                self.pos = save_pos;
                self.col = save_col;
            }
        }
        self.finish_number(s, sl, sc, is_float)
    }

    fn consume_digits(&mut self, radix: u32) {
        while let Some(c) = self.peek() {
            if c.to_digit(radix).is_some() || c == '_' {
                self.advance();
            } else {
                break;
            }
        }
    }

    fn finish_number(&mut self, s: usize, sl: usize, sc: usize, is_float: bool) -> Result<(), LexError> {
        if let Some(c) = self.peek() {
            if c.is_ascii_alphabetic() || c == '_' {
                return Err(self.error("invalid number literal", s, sl, sc));
            }
        }
        let text = &self.src[s..self.pos];
        let kind = if is_float {
            TokenKind::FloatLit(text.to_string())
        } else {
            TokenKind::IntLit(text.to_string())
        };
        self.push(kind, self.span(s, sl, sc));
        Ok(())
    }

    fn lex_string(&mut self, s: usize, sl: usize, sc: usize, raw: bool, fstring: bool) -> Result<(), LexError> {
        // consume any prefix letters (r/f); lex_token verified a quote follows
        while matches!(self.peek(), Some('r') | Some('R') | Some('f') | Some('F')) {
            self.advance();
        }
        let quote = self.advance().unwrap(); // ' or "
        let triple = if self.peek() == Some(quote) && self.peek_at(1) == Some(quote) {
            self.advance();
            self.advance();
            true
        } else {
            false
        };
        let mut value = String::new();
        loop {
            let Some(c) = self.peek() else {
                return Err(self.error("unterminated string literal", s, sl, sc));
            };
            if fstring && c == '{' {
                if self.peek_at(1) == Some('{') {
                    value.push_str("{{");
                    self.advance();
                    self.advance();
                    continue;
                }
                // a replacement field: ordinary code up to its closing
                // `}`, kept as written for the f-string's lowering
                let (fs, fl, fc) = (self.pos, self.line, self.col);
                match scan_fstring_field(&self.src[self.pos..], Some((quote, triple))) {
                    Ok(field) => {
                        let end = self.pos + field.len;
                        value.push_str(&self.src[self.pos..end]);
                        while self.pos < end {
                            self.advance();
                        }
                    }
                    Err(ScanError::TooDeep(_)) => {
                        return Err(LexError {
                            message: format!(
                                "nesting deeper than {} levels: f-string fields and the strings in them nest at most {} deep",
                                crate::parser::MAX_NESTING,
                                crate::parser::MAX_NESTING
                            ),
                            span: Span::new(fs, fs + 1, fl, fc),
                        });
                    }
                    Err(ScanError::Unterminated(_)) => {
                        return Err(LexError {
                            message: "unterminated `{` in an f-string: expected `}`".to_string(),
                            span: Span::new(fs, fs + 1, fl, fc),
                        });
                    }
                }
                continue;
            }
            if c == '\\' && !raw {
                self.advance();
                let Some(e) = self.peek() else {
                    return Err(self.error("unterminated string literal", s, sl, sc));
                };
                match e {
                    'n' => { value.push('\n'); self.advance(); }
                    't' => { value.push('\t'); self.advance(); }
                    'r' => { value.push('\r'); self.advance(); }
                    'v' => { value.push('\x0b'); self.advance(); }
                    'f' => { value.push('\x0c'); self.advance(); }
                    'a' => { value.push('\x07'); self.advance(); }
                    'b' => { value.push('\x08'); self.advance(); }
                    '0'..='7' => {
                        // octal: one to three digits, as in Python
                        let mut code = 0u32;
                        let mut n = 0;
                        while n < 3 {
                            match self.peek() {
                                Some(d @ '0'..='7') => {
                                    code = code * 8 + d.to_digit(8).unwrap();
                                    self.advance();
                                    n += 1;
                                }
                                _ => break,
                            }
                        }
                        value.push(char::from_u32(code).unwrap());
                    }
                    '\\' => { value.push('\\'); self.advance(); }
                    '\'' => { value.push('\''); self.advance(); }
                    '"' => { value.push('"'); self.advance(); }
                    'x' => {
                        self.advance();
                        let h = self.read_hex(2, s, sl, sc)?;
                        value.push(h);
                    }
                    'u' => {
                        self.advance();
                        let h = self.read_hex(4, s, sl, sc)?;
                        value.push(h);
                    }
                    'U' => {
                        self.advance();
                        let h = self.read_hex(8, s, sl, sc)?;
                        value.push(h);
                    }
                    '\n' => {
                        // escaped newline: line continuation inside the string
                        self.advance();
                        self.line_start = false;
                    }
                    other => {
                        // unknown escape (`\q`, `\8`, `\N{...}`): the
                        // backslash stays, as Python keeps it
                        value.push('\\');
                        value.push(other);
                        self.advance();
                    }
                }
                continue;
            }
            if c == quote {
                if triple {
                    if self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                        self.advance();
                        self.advance();
                        self.advance();
                        break;
                    }
                    value.push(quote);
                    self.advance();
                    continue;
                }
                self.advance();
                break;
            }
            value.push(c);
            self.advance();
        }
        // A single-quoted, non-triple, non-raw, non-fstring literal of
        // exactly one character is a char literal. patfmt's canonical
        // style: single quotes for chars, double quotes for strings.
        if quote == '\'' && !triple && !raw && !fstring && value.chars().count() == 1 {
            self.push(TokenKind::CharLit(value), self.span(s, sl, sc));
            return Ok(());
        }
        self.push(TokenKind::StrLit { value, raw, fstring }, self.span(s, sl, sc));
        Ok(())
    }

    fn read_hex(&mut self, n: usize, s: usize, sl: usize, sc: usize) -> Result<char, LexError> {
        let mut code = 0u32;
        for _ in 0..n {
            let Some(c) = self.peek() else {
                return Err(self.error("unterminated string literal", s, sl, sc));
            };
            let Some(d) = c.to_digit(16) else {
                return Err(self.error("invalid hex escape", s, sl, sc));
            };
            code = code * 16 + d;
            self.advance();
        }
        char::from_u32(code).ok_or_else(|| self.error("invalid unicode escape", s, sl, sc))
    }

    fn lex_operator(&mut self, s: usize, sl: usize, sc: usize) -> Result<(), LexError> {
        let c = self.advance().unwrap();
        let kind = match c {
            '+' => if self.eat('=') { TokenKind::PlusEq } else { TokenKind::Plus },
            '-' => {
                if self.eat('=') { TokenKind::MinusEq }
                else if self.eat('>') { TokenKind::Arrow }
                else { TokenKind::Minus }
            }
            '*' => {
                if self.eat('=') { TokenKind::StarEq }
                else if self.eat('*') {
                    if self.eat('=') { TokenKind::PowEq } else { TokenKind::Pow }
                } else { TokenKind::Star }
            }
            '/' => {
                if self.eat('=') { TokenKind::SlashEq }
                else if self.eat('/') {
                    if self.eat('=') { TokenKind::SlashSlashEq } else { TokenKind::SlashSlash }
                } else { TokenKind::Slash }
            }
            '%' => if self.eat('=') { TokenKind::PercentEq } else { TokenKind::Percent },
            '^' => if self.eat('=') { TokenKind::BitXorEq } else { TokenKind::BitXor },
            '&' => if self.eat('=') { TokenKind::BitAndEq } else { TokenKind::BitAnd },
            '|' => if self.eat('=') { TokenKind::BitOrEq } else { TokenKind::BitOr },
            '<' => {
                if self.eat('=') { TokenKind::LtEq }
                else if self.eat('<') {
                    if self.eat('=') { TokenKind::ShlEq } else { TokenKind::Shl }
                } else { TokenKind::Lt }
            }
            '>' => {
                if self.eat('=') { TokenKind::GtEq }
                else if self.eat('>') {
                    if self.eat('=') { TokenKind::ShrEq } else { TokenKind::Shr }
                } else { TokenKind::Gt }
            }
            '=' => if self.eat('=') { TokenKind::EqEq } else { TokenKind::Eq },
            '!' => {
                if self.eat('=') { TokenKind::NotEq } else {
                    return Err(self.error("unexpected character '!' (did you mean '!='?)", s, sl, sc));
                }
            }
            '(' => { self.bracket_depth += 1; TokenKind::LParen }
            ')' => { self.bracket_depth = self.bracket_depth.saturating_sub(1); TokenKind::RParen }
            '[' => { self.bracket_depth += 1; TokenKind::LBracket }
            ']' => { self.bracket_depth = self.bracket_depth.saturating_sub(1); TokenKind::RBracket }
            '{' => { self.bracket_depth += 1; TokenKind::LBrace }
            '}' => { self.bracket_depth = self.bracket_depth.saturating_sub(1); TokenKind::RBrace }
            ',' => TokenKind::Comma,
            ':' => TokenKind::Colon,
            '.' => if self.eat('.') { TokenKind::DotDot } else { TokenKind::Dot },
            '@' => TokenKind::At,
            '~' => TokenKind::Tilde,
            '?' => TokenKind::Question,
            other => {
                return Err(self.error(format!("unexpected character '{}'", other), s, sl, sc));
            }
        };
        self.push(kind, self.span(s, sl, sc));
        Ok(())
    }
}

/// Why an f-string field or a string literal could not be scanned, and
/// the byte offset where it was found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScanError {
    /// It ends unterminated there.
    Unterminated(usize),
    /// Fields and strings nest deeper than `parser::MAX_NESTING` there.
    TooDeep(usize),
}

impl ScanError {
    fn after(self, i: usize) -> ScanError {
        match self {
            ScanError::Unterminated(e) => ScanError::Unterminated(i + e),
            ScanError::TooDeep(e) => ScanError::TooDeep(i + e),
        }
    }
}

/// An f-string replacement field as `scan_fstring_field` finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FStringField {
    /// Its length in bytes, from the `{` through the closing `}`.
    pub len: usize,
    /// The byte offset (from the `{`) of the `:` that starts its format
    /// spec, if any.
    pub colon: Option<usize>,
}

/// Scans the f-string replacement field starting at `s`'s `{` (Python
/// 3.12, PEP 701): its expression is ordinary code, so brackets nest and
/// string literals (with any quote, the f-string's own included, and
/// nested f-strings) are skipped whole; the format spec starts at the
/// first `:` outside them and is literal text up to the closing `}`
/// (its own `{...}` nest). `outer` is the enclosing literal's quote and
/// whether it is triple-quoted: a single-quoted f-string's field spans
/// lines only inside brackets. Fields and the strings in them nest at
/// most `parser::MAX_NESTING` deep.
pub fn scan_fstring_field(s: &str, outer: Option<(char, bool)>) -> Result<FStringField, ScanError> {
    scan_field(s, outer, 0)
}

fn scan_field(s: &str, outer: Option<(char, bool)>, nest: usize) -> Result<FStringField, ScanError> {
    if nest >= crate::parser::MAX_NESTING {
        return Err(ScanError::TooDeep(0));
    }
    let single_line = matches!(outer, Some((_, false)));
    let b = s.as_bytes();
    let mut i = 1;
    let mut depth = 0usize;
    let mut colon = None;
    while i < b.len() {
        let c = b[i];
        if colon.is_some() {
            // the format spec: literal text, nested fields, the closing `}`
            match c {
                b'{' => i += scan_field(&s[i..], outer, nest + 1).map_err(|e| e.after(i))?.len,
                b'}' => return Ok(FStringField { len: i + 1, colon }),
                b'\n' if single_line => return Err(ScanError::Unterminated(i)),
                _ if single_line && Some(c as char) == outer.map(|o| o.0) => return Err(ScanError::Unterminated(i)),
                _ => i += 1,
            }
            continue;
        }
        match c {
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'}' if depth == 0 => return Ok(FStringField { len: i + 1, colon }),
            b'}' => {
                depth -= 1;
                i += 1;
            }
            b':' if depth == 0 => {
                colon = Some(i);
                i += 1;
            }
            b'\n' if depth == 0 && single_line => return Err(ScanError::Unterminated(i)),
            b'\'' | b'"' => i += skip_string(&s[i..], false, false, nest + 1).map_err(|e| e.after(i))?,
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let word = &s[start..i];
                if i < b.len() && (b[i] == b'\'' || b[i] == b'"') && word.chars().all(|c| matches!(c, 'r' | 'R' | 'f' | 'F')) {
                    let raw = word.contains(['r', 'R']);
                    let fstring = word.contains(['f', 'F']);
                    i += skip_string(&s[i..], raw, fstring, nest + 1).map_err(|e| e.after(i))?;
                }
            }
            _ => i += 1,
        }
    }
    Err(ScanError::Unterminated(b.len()))
}

/// The byte length of the string literal starting at `s`'s quote (its
/// prefix already read): a nested f-string's fields are scanned, so
/// their strings may reuse its quote.
pub fn skip_string_literal(s: &str, raw: bool, fstring: bool) -> Result<usize, ScanError> {
    skip_string(s, raw, fstring, 0)
}

fn skip_string(s: &str, raw: bool, fstring: bool, nest: usize) -> Result<usize, ScanError> {
    let b = s.as_bytes();
    let q = b[0];
    let triple = b.len() >= 3 && b[1] == q && b[2] == q;
    let mut i = if triple { 3 } else { 1 };
    while i < b.len() {
        let c = b[i];
        if c == b'\\' && !raw {
            i += 2;
            continue;
        }
        if c == q {
            if !triple {
                return Ok(i + 1);
            }
            if b.len() >= i + 3 && b[i + 1] == q && b[i + 2] == q {
                return Ok(i + 3);
            }
        }
        if c == b'\n' && !triple {
            return Err(ScanError::Unterminated(i));
        }
        if fstring && c == b'{' {
            if b.get(i + 1) == Some(&b'{') {
                i += 2;
                continue;
            }
            i += scan_field(&s[i..], Some((q as char, triple)), nest + 1).map_err(|e| e.after(i))?.len;
            continue;
        }
        i += 1;
    }
    Err(ScanError::Unterminated(b.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn indentation() {
        let toks = kinds("def f():\n    return 1\n");
        assert!(toks.contains(&TokenKind::Indent));
        assert!(toks.contains(&TokenKind::Dedent));
    }

    #[test]
    fn nested_indent_dedent() {
        let toks = kinds("def f():\n    if x:\n        return 1\n    return 2\n");
        assert_eq!(toks.iter().filter(|t| **t == TokenKind::Indent).count(), 2);
        assert_eq!(toks.iter().filter(|t| **t == TokenKind::Dedent).count(), 2);
    }

    #[test]
    fn blank_lines_and_comments_do_not_affect_indentation() {
        let src = "def f():\n    x = 1\n\n    # comment\n    return x\n";
        let toks = kinds(src);
        assert_eq!(toks.iter().filter(|t| **t == TokenKind::Indent).count(), 1);
        assert_eq!(toks.iter().filter(|t| **t == TokenKind::Dedent).count(), 1);
    }

    #[test]
    fn implicit_line_joining() {
        let toks = kinds("x = (1 +\n        2)\n");
        let newlines = toks.iter().filter(|t| matches!(t, TokenKind::Newline)).count();
        assert_eq!(newlines, 1); // only the final one
    }

    #[test]
    fn explicit_continuation() {
        let toks = kinds("x = 1 + \\\n    2\n");
        let newlines = toks.iter().filter(|t| matches!(t, TokenKind::Newline)).count();
        assert_eq!(newlines, 1);
    }

    #[test]
    fn tab_indentation_is_an_error() {
        assert!(lex("def f():\n\treturn 1\n").is_err());
    }

    #[test]
    fn inconsistent_dedent_is_an_error() {
        let src = "def f():\n    if x:\n        return 1\n  return 2\n";
        assert!(lex(src).is_err());
    }

    #[test]
    fn numbers() {
        let toks = kinds("a = 0xFF + 0b101 + 0o17 + 1_000 + 3.14 + 1e-9 + .5\n");
        let ints = toks.iter().filter(|t| matches!(t, TokenKind::IntLit(_))).count();
        let floats = toks.iter().filter(|t| matches!(t, TokenKind::FloatLit(_))).count();
        assert_eq!(ints, 4);
        assert_eq!(floats, 3);
    }

    #[test]
    fn strings() {
        let toks = kinds("a = 'x\\n' + \"y\" + r\"raw\" + f\"hi {x}\" + '''tri\nple'''\n");
        let strs = toks.iter().filter(|t| matches!(t, TokenKind::StrLit { .. })).count();
        assert_eq!(strs, 5);
    }

    #[test]
    fn escapes() {
        let str_of = |src: &str| match &kinds(src)[2] {
            TokenKind::StrLit { value, .. } => value.clone(),
            TokenKind::CharLit(v) => v.clone(),
            other => panic!("{:?}", other),
        };
        assert_eq!(str_of("s = \"\\a\\b\\t\\n\\v\\f\\r\"\n"), "\x07\x08\t\n\x0b\x0c\r");
        // octal: one to three digits
        assert_eq!(str_of("s = \"\\0\\7\\12\\101\\1234\\08\"\n"), "\0\x07\nAS4\08");
        assert_eq!(str_of("s = \"\\x41\\u00e9\\U0001F600\"\n"), "A\u{e9}\u{1F600}");
        assert_eq!(str_of("c = '\\v'\n"), "\x0b");
        // unknown: the backslash kept; raw: every backslash kept
        assert_eq!(str_of("s = \"\\q\\8\"\n"), "\\q\\8");
        assert_eq!(str_of("s = r\"\\v\\0\"\n"), "\\v\\0");
    }

    #[test]
    fn char_literals() {
        // a single-quoted literal of exactly one character is a char
        let toks = kinds("c = 'a'\n");
        assert!(matches!(&toks[2], TokenKind::CharLit(v) if v == "a"));
        // ...including escapes
        let toks = kinds("c = '\\n'\n");
        assert!(matches!(&toks[2], TokenKind::CharLit(v) if v == "\n"));
        // double-quoted, multi-char single-quoted, and empty are strings
        for src in ["s = \"a\"\n", "s = 'ab'\n", "s = ''\n", "s = \"\"\n"] {
            let toks = kinds(src);
            assert!(matches!(&toks[2], TokenKind::StrLit { .. }), "{}", src);
        }
        // raw / f-string / triple are always strings
        for src in ["s = r'a'\n", "s = f'a'\n", "s = '''a'''\n"] {
            let toks = kinds(src);
            assert!(matches!(&toks[2], TokenKind::StrLit { .. }), "{}", src);
        }
    }

    #[test]
    fn fstring_flag() {
        let toks = kinds("s = f\"hi {x}\"\n");
        match &toks[2] {
            TokenKind::StrLit { fstring, .. } => assert!(*fstring),
            other => panic!("expected string, got {:?}", other),
        }
    }

    #[test]
    fn fstring_fields_are_code() {
        // the f-string's own quote inside a field opens a string there
        let toks = kinds("s = f\"{d[\"k\"]:>4} {f\"{\"x\"}\"} {{\"\n");
        match &toks[2] {
            TokenKind::StrLit { value, .. } => assert_eq!(value, "{d[\"k\"]:>4} {f\"{\"x\"}\"} {{"),
            other => panic!("expected string, got {:?}", other),
        }
        assert_eq!(scan_fstring_field("{d[\":\"]:x}", None), Ok(FStringField { len: 10, colon: Some(7) }));
        assert_eq!(scan_fstring_field("{(lambda: 1)()}", None), Ok(FStringField { len: 15, colon: None }));
        // a single-quoted f-string's field ends at the line's end
        assert!(lex("s = f\"{x\"\n").unwrap_err().message.contains("unterminated `{`"));
        assert!(lex("s = f\"{x:>4\"\n").unwrap_err().message.contains("unterminated `{`"));
    }

    #[test]
    fn operators() {
        let toks = kinds("a **= 2 <<= 3 >>= 4 <= 5 >= 6 == 7 != 8 -> 9\n");
        for expected in [
            TokenKind::PowEq, TokenKind::ShlEq, TokenKind::ShrEq, TokenKind::LtEq,
            TokenKind::GtEq, TokenKind::EqEq, TokenKind::NotEq, TokenKind::Arrow,
        ] {
            assert!(toks.contains(&expected), "missing {:?}", expected);
        }
    }

    #[test]
    fn keywords_vs_idents() {
        let toks = kinds("defx = def\n");
        assert!(matches!(toks[0], TokenKind::Ident(_)));
        assert!(matches!(toks[2], TokenKind::Keyword(Keyword::Def)));
    }

    #[test]
    fn question_mark() {
        let toks = kinds("x = f()?\n");
        assert!(toks.contains(&TokenKind::Question));
    }
}
