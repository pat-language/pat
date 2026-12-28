//! The docstring lint (spec/style.md): every module, function, method,
//! operator, class, enum and trait must have a docstring (an error), and
//! the docstring must describe the signature per the template — a
//! `TODO` placeholder, an undescribed parameter / result / error, or a
//! line describing something that is not in the signature is a warning
//! (`patfmt` inserts the missing lines; the warnings point at what is
//! left to write). A parameter or local with the name of a definition
//! of its own module is a warning too (spec/modules.md). Run by `patc`,
//! `patc --check` and `pat run` on whole files, never on REPL snippets
//! or the library API.

use crate::ast::*;
use crate::docstr::{self, DocShape, NameKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub level: Level,
    pub line: usize,
    pub col: usize,
    pub message: String,
}

pub fn check_module(m: &Module) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    match &m.doc {
        None => out.push(Diagnostic {
            level: Level::Error,
            line: 1,
            col: 1,
            message: "the module has no docstring (a string literal as the first statement; `patfmt` inserts a placeholder)".to_string(),
        }),
        Some(d) => report(&mut out, d, &DocShape::default(), NameKind::Param, "the module", 1, 1),
    }
    for s in &m.stmts {
        check_stmt(s, &mut out);
    }
    check_shadowing(m, &mut out);
    out
}

/// A module's top-level definitions by name: what each is (`function`,
/// `class`, `constant`...) and its line.
type Defs = std::collections::HashMap<String, (&'static str, usize)>;

/// A parameter or local of a function that has the name of a top-level
/// definition of its module (a constant, global, function, class, enum,
/// trait or type) is a warning: inside the function, the name is the
/// local. A built-in, a std function or an imported name is the
/// program's to reuse (std grows without breaking programs): no warning.
fn check_shadowing(m: &Module, out: &mut Vec<Diagnostic>) {
    let mut defs = Defs::new();
    for s in &m.stmts {
        let line = s.span.line;
        match &s.kind {
            StmtKind::FuncDef(f) => {
                defs.entry(f.name.clone()).or_insert(("function", line));
            }
            StmtKind::ClassDef(c) => {
                defs.entry(c.name.clone()).or_insert(("class", line));
            }
            StmtKind::EnumDef(e) => {
                defs.entry(e.name.clone()).or_insert(("enum", line));
            }
            StmtKind::TraitDef(t) => {
                defs.entry(t.name.clone()).or_insert(("trait", line));
            }
            StmtKind::TypeAlias { name, .. } => {
                defs.entry(name.clone()).or_insert(("type", line));
            }
            StmtKind::Extern { fns, .. } => {
                for f in fns {
                    defs.entry(f.name.clone()).or_insert(("function", line));
                }
            }
            StmtKind::Binding { mutable, target, .. } => {
                for n in target_names(target) {
                    defs.entry(n).or_insert((if *mutable { "global" } else { "constant" }, line));
                }
            }
            _ => {}
        }
    }
    if defs.is_empty() {
        return;
    }
    for s in &m.stmts {
        match &s.kind {
            StmtKind::FuncDef(f) => shadow_fn(&defs, &f.params, &f.body, s.span.line, s.span.col, out),
            StmtKind::OperatorDef { params, body, .. } => shadow_fn(&defs, params, body, s.span.line, s.span.col, out),
            StmtKind::ClassDef(ClassDef { methods, .. }) | StmtKind::EnumDef(EnumDef { methods, .. }) => {
                for m in methods {
                    match &m.kind {
                        StmtKind::FuncDef(f) => shadow_fn(&defs, &f.params, &f.body, m.span.line, m.span.col, out),
                        StmtKind::OperatorDef { params, body, .. } => shadow_fn(&defs, params, body, m.span.line, m.span.col, out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// The shadowing walk of one function: its parameters, then its body.
fn shadow_fn(defs: &Defs, params: &[Param], body: &[Stmt], line: usize, col: usize, out: &mut Vec<Diagnostic>) {
    let mut w = ShadowWalk { defs, seen: Default::default(), out };
    for p in params {
        if let ParamKind::Normal { name, default, .. } = &p.kind {
            w.local("parameter", name, line, col);
            if let Some(d) = default {
                w.expr(d);
            }
        }
    }
    w.stmts(body);
}

struct ShadowWalk<'a> {
    defs: &'a Defs,
    /// the names already reported in this function (one warning a name)
    seen: std::collections::HashSet<String>,
    out: &'a mut Vec<Diagnostic>,
}

impl ShadowWalk<'_> {
    fn local(&mut self, what: &str, name: &str, line: usize, col: usize) {
        // (`_` is a discard, each a binding of its own)
        if name == "_" {
            return;
        }
        let Some((kind, at)) = self.defs.get(name) else { return };
        if !self.seen.insert(name.to_string()) {
            return;
        }
        self.out.push(Diagnostic {
            level: Level::Warning,
            line,
            col,
            message: format!(
                "{} `{}` has the name of the module's {} `{}` (line {}): in this function the name is the {}; give one of them another name",
                what, name, kind, name, at, what
            ),
        });
    }

    fn pattern(&mut self, p: &Pattern, line: usize, col: usize) {
        match p {
            Pattern::Binding(n) => self.local("pattern binding", n, line, col),
            Pattern::Variant { sub, .. } | Pattern::Tuple(sub) => {
                for q in sub {
                    self.pattern(q, line, col);
                }
            }
            Pattern::Literal(_) | Pattern::Wildcard => {}
        }
    }

    fn stmts(&mut self, body: &[Stmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        let (line, col) = (s.span.line, s.span.col);
        match &s.kind {
            StmtKind::Binding { mutable, target, value, ty, .. } => {
                self.expr(value);
                for n in target_names(target) {
                    // `x = v` of a module-level binding assigns it; `var
                    // x = v`, `x: T = v` (or `x = v` of another name)
                    // declares a local
                    let module_binding = matches!(self.defs.get(&n), Some(("constant" | "global", _)));
                    if *mutable || ty.is_some() || !module_binding {
                        self.local("local", &n, line, col);
                    }
                }
                if !matches!(target.kind, ExprKind::Name(_) | ExprKind::Tuple(_)) {
                    self.expr(target);
                }
            }
            StmtKind::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            StmtKind::Return { value: Some(e) } | StmtKind::Yield { value: e } | StmtKind::Raise { value: e } | StmtKind::Expr { expr: e } | StmtKind::Panic { msg: Some(e) } => {
                self.expr(e)
            }
            StmtKind::FuncDef(f) => {
                self.local("local function", &f.name, line, col);
                shadow_fn(self.defs, &f.params, &f.body, line, col, self.out);
            }
            StmtKind::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.stmts(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.stmts(b);
                }
                if let Some(b) = orelse {
                    self.stmts(b);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.stmts(body);
            }
            StmtKind::For { targets, iter, body, .. } => {
                self.expr(iter);
                for t in targets {
                    self.local("loop variable", t, line, col);
                }
                self.stmts(body);
            }
            StmtKind::With { items, body } => {
                for it in items {
                    self.expr(&it.expr);
                    self.local("local", &it.name, line, col);
                }
                self.stmts(body);
            }
            StmtKind::Try { body, handlers, orelse, finally } => {
                self.stmts(body);
                for h in handlers {
                    if let Some(n) = &h.name {
                        self.local("handler binding", n, line, col);
                    }
                    self.stmts(&h.body);
                }
                for b in orelse.iter().chain(finally.iter()) {
                    self.stmts(b);
                }
            }
            StmtKind::Match { expr, cases } => {
                self.expr(expr);
                for c in cases {
                    self.pattern(&c.pattern, line, col);
                    if let Some(g) = &c.guard {
                        self.expr(g);
                    }
                    self.stmts(&c.body);
                }
            }
            StmtKind::Unsafe { body } => self.stmts(body),
            _ => {}
        }
    }

    fn expr(&mut self, e: &Expr) {
        let (line, col) = (e.span.line, e.span.col);
        match &e.kind {
            ExprKind::List(xs) | ExprKind::Tuple(xs) | ExprKind::Set(xs) | ExprKind::BoolOp { values: xs, .. } => {
                for x in xs {
                    self.expr(x);
                }
            }
            ExprKind::Compare { operands, .. } => {
                for x in operands {
                    self.expr(x);
                }
            }
            ExprKind::Dict(kvs) => {
                for (k, v) in kvs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::ListComp { elt, targets, iter, cond } => {
                self.expr(iter);
                for t in targets {
                    self.local("comprehension variable", t, line, col);
                }
                self.expr(elt);
                if let Some(c) = cond {
                    self.expr(c);
                }
            }
            ExprKind::DictComp { key, value, targets, iter, cond } => {
                self.expr(iter);
                for t in targets {
                    self.local("comprehension variable", t, line, col);
                }
                self.expr(key);
                self.expr(value);
                if let Some(c) = cond {
                    self.expr(c);
                }
            }
            ExprKind::BinOp { left, right, .. } | ExprKind::Range { lo: left, hi: right } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::UnaryOp { operand: x, .. }
            | ExprKind::Not(x)
            | ExprKind::Attr { value: x, .. }
            | ExprKind::Await { expr: x }
            | ExprKind::Spawn { expr: x }
            | ExprKind::Propagate(x)
            | ExprKind::Paren(x) => self.expr(x),
            ExprKind::TryExpr { body, fallback, .. } => {
                self.expr(body);
                self.expr(fallback);
            }
            ExprKind::Match { subject, arms } => {
                self.expr(subject);
                for a in arms {
                    self.pattern(&a.pattern, a.value.span.line, a.value.span.col);
                    if let Some(g) = &a.guard {
                        self.expr(g);
                    }
                    self.expr(&a.value);
                }
            }
            ExprKind::Cond { test, body, orelse } => {
                self.expr(test);
                self.expr(body);
                self.expr(orelse);
            }
            ExprKind::Lambda { params, body, .. } => {
                for p in params {
                    self.local("lambda parameter", p, line, col);
                }
                self.expr(body);
            }
            ExprKind::Call { func, args, keywords } => {
                self.expr(func);
                for a in args {
                    self.expr(a);
                }
                for (_, a) in keywords {
                    self.expr(a);
                }
            }
            ExprKind::Index { value, index } => {
                self.expr(value);
                self.expr(index);
            }
            ExprKind::Slice { value, lower, upper } => {
                self.expr(value);
                for x in lower.iter().chain(upper.iter()) {
                    self.expr(x);
                }
            }
            ExprKind::SliceItem { lower, upper } => {
                for x in lower.iter().chain(upper.iter()) {
                    self.expr(x);
                }
            }
            _ => {}
        }
    }
}

fn report(out: &mut Vec<Diagnostic>, text: &str, shape: &DocShape, kind: NameKind, what: &str, line: usize, col: usize) {
    for p in docstr::problems(text, shape, kind) {
        out.push(Diagnostic { level: Level::Warning, line, col, message: format!("{}: {}", what, p) });
    }
}

fn missing(out: &mut Vec<Diagnostic>, what: &str, line: usize, col: usize) {
    out.push(Diagnostic {
        level: Level::Error,
        line,
        col,
        message: format!("{} has no docstring (`patfmt` inserts a placeholder)", what),
    });
}

fn check_stmt(s: &Stmt, out: &mut Vec<Diagnostic>) {
    let (line, col) = (s.span.line, s.span.col);
    match &s.kind {
        StmtKind::FuncDef(f) => {
            let what = format!("function `{}`", f.name);
            let shape = DocShape::of_params(&f.params, &f.ret, &f.throws);
            match &f.doc {
                None => missing(out, &what, line, col),
                Some(d) => report(out, d, &shape, NameKind::Param, &what, line, col),
            }
            for b in &f.body {
                check_stmt(b, out);
            }
        }
        StmtKind::OperatorDef { op, params, ret, throws, doc, body, .. } => {
            let what = format!("operator `{}`", op.symbol());
            let shape = DocShape::of_params(params, ret, throws);
            match doc {
                None => missing(out, &what, line, col),
                Some(d) => report(out, d, &shape, NameKind::Param, &what, line, col),
            }
            for b in body {
                check_stmt(b, out);
            }
        }
        StmtKind::ClassDef(c) => {
            let what = format!("class `{}`", c.name);
            let shape = DocShape::of_names(c.fields.iter().map(|f| f.name.clone()).collect());
            match &c.doc {
                None => missing(out, &what, line, col),
                Some(d) => report(out, d, &shape, NameKind::Field, &what, line, col),
            }
            for m in &c.methods {
                check_stmt(m, out);
            }
        }
        StmtKind::EnumDef(e) => {
            let what = format!("enum `{}`", e.name);
            let shape = DocShape::of_names(e.variants.iter().map(|v| v.name.clone()).collect());
            match &e.doc {
                None => missing(out, &what, line, col),
                Some(d) => report(out, d, &shape, NameKind::Variant, &what, line, col),
            }
            for m in &e.methods {
                check_stmt(m, out);
            }
        }
        StmtKind::TraitDef(t) => {
            let what = format!("trait `{}`", t.name);
            match &t.doc {
                None => missing(out, &what, line, col),
                Some(d) => report(out, d, &DocShape::default(), NameKind::Param, &what, line, col),
            }
        }
        StmtKind::If { body, elifs, orelse, .. } => {
            for b in body {
                check_stmt(b, out);
            }
            for (_, b) in elifs {
                for s in b {
                    check_stmt(s, out);
                }
            }
            if let Some(b) = orelse {
                for s in b {
                    check_stmt(s, out);
                }
            }
        }
        StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } | StmtKind::Unsafe { body } => {
            for b in body {
                check_stmt(b, out);
            }
        }
        StmtKind::Try { body, handlers, orelse, finally } => {
            for b in body {
                check_stmt(b, out);
            }
            for h in handlers {
                for b in &h.body {
                    check_stmt(b, out);
                }
            }
            for b in orelse.iter().flatten().chain(finally.iter().flatten()) {
                check_stmt(b, out);
            }
        }
        StmtKind::Match { cases, .. } => {
            for c in cases {
                for b in &c.body {
                    check_stmt(b, out);
                }
            }
        }
        _ => {}
    }
}

/// Print the diagnostics (`path:line:col: error|warning: message`);
/// true when any is an error.
pub fn report_all(path: &str, diags: &[Diagnostic]) -> bool {
    let mut any_error = false;
    for d in diags {
        let level = match d.level {
            Level::Error => {
                any_error = true;
                "error"
            }
            Level::Warning => "warning",
        };
        eprintln!("{}:{}:{}: {}: {}", path, d.line, d.col, level, d.message);
    }
    any_error
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lint(src: &str) -> Vec<Diagnostic> {
        let tokens = crate::lexer::lex(src).unwrap();
        let module = crate::parser::parse(tokens).unwrap();
        check_module(&module)
    }

    #[test]
    fn missing_docstrings_are_errors_and_gaps_are_warnings() {
        let d = lint("def f(n: int) -> int:\n    return n\n");
        assert!(d.iter().any(|x| x.level == Level::Error && x.message.contains("module has no docstring")), "{:?}", d);
        assert!(d.iter().any(|x| x.level == Level::Error && x.message.contains("function `f` has no docstring")), "{:?}", d);
        let d = lint("\"\"\"M.\"\"\"\n\ndef f(n: int) -> int:\n    \"\"\"F.\n\n    n: TODO\n    \"\"\"\n    return n\n");
        assert!(d.iter().all(|x| x.level == Level::Warning), "{:?}", d);
        assert!(d.iter().any(|x| x.message.contains("TODO")), "{:?}", d);
        assert!(d.iter().any(|x| x.message.contains("result is not described")), "{:?}", d);
        // complete: clean
        let d = lint("\"\"\"M.\"\"\"\n\ndef f(n: int) -> int:\n    \"\"\"F.\n\n    n: the input.\n    returns: it.\n    \"\"\"\n    return n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(1))\n");
        assert!(d.is_empty(), "{:?}", d);
    }

    /// A parameter or local with the name of a definition of its own
    /// module is a warning naming the definition's line, once a name a
    /// function; a built-in's or an imported name is no warning, nor is
    /// `x = v` of a module-level binding (an assignment of it).
    #[test]
    fn a_local_with_a_module_definitions_name_is_a_warning() {
        let src = "from std.math import sqrt\n\nLIMIT = 3\nvar COUNT = 0\n\ndef helper() -> int:\n    return 1\n\nclass Box:\n    n: int\n\n    def get(self, helper: int) -> int:\n        return helper\n\ndef f(LIMIT: int) -> int:\n    var Box = 2\n    for helper in range(2):\n        print(helper)\n    g = lambda COUNT: COUNT + 1\n    var len = [k for k in range(Box)]\n    sqrt = 1.0\n    var helper = 9\n    return LIMIT + g(1) + len(len) + helper\n\ndef h():\n    COUNT = 4\n    match Some(1):\n        case Some(LIMIT):\n            print(LIMIT)\n        case None:\n            pass\n";
        let tokens = crate::lexer::lex(src).unwrap();
        let module = crate::parser::parse(tokens).unwrap();
        let mut d = Vec::new();
        check_shadowing(&module, &mut d);
        let got: Vec<String> = d.iter().map(|x| format!("{}:{} {}", x.line, x.col, x.message)).collect();
        let want = [
            "12:5 parameter `helper` has the name of the module's function `helper` (line 6)",
            "15:1 parameter `LIMIT` has the name of the module's constant `LIMIT` (line 3)",
            "16:5 local `Box` has the name of the module's class `Box` (line 9)",
            "17:5 loop variable `helper` has the name of the module's function `helper` (line 6)",
            "19:9 lambda parameter `COUNT` has the name of the module's global `COUNT` (line 4)",
            "27:5 pattern binding `LIMIT` has the name of the module's constant `LIMIT` (line 3)",
        ];
        assert_eq!(got.len(), want.len(), "{:#?}", got);
        for (g, w) in got.iter().zip(want) {
            assert!(g.starts_with(w), "{} / {}", g, w);
        }
        assert!(d.iter().all(|x| x.level == Level::Warning), "{:?}", d);
    }
}
