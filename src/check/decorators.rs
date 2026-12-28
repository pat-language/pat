//! The decorators pat has, by what they decorate (spec/grammar.md): any
//! other name is an error where it is written.

use crate::ast::Decorator;
use crate::hir::{HirStmt, HirStmtKind};
use crate::lexer::Span;

/// What takes decorators: its name in a message, and the ones it takes
/// (an enum's and a trait's are the parser's to refuse).
const TAKEN: [(&str, &[(&str, &str)]); 5] = [
    ("class", &[("c_layout", "@c_layout"), ("clone", "@clone"), ("copy", "@copy"), ("schema", "@schema(...)"), ("send", "@send")]),
    ("enum", &[("schema", "@schema(...)")]),
    ("trait", &[]),
    ("function", &[("constructor", "@constructor(C)"), ("kernel", "@kernel"), ("no_alloc", "@no_alloc"), ("no_panic", "@no_panic"), (PANICS, "@panics(\"...\")")]),
    ("method", &[("no_alloc", "@no_alloc"), ("no_panic", "@no_panic"), ("staticmethod", "@staticmethod"), ("trait", "@trait(T)")]),
];

/// The error for an unknown decorator on a `what` (one of `TAKEN`'s, or
/// "" where the parser cannot tell), naming the ones known there; None
/// when some place takes it.
pub(crate) fn unknown(d: &Decorator, what: &str) -> Option<String> {
    if d.name == crate::c_layout::DECORATOR && !matches!(what, "" | "class") {
        return Some(format!("`@c_layout` is a class's decorator, not a{} {}'s", if what.starts_with('e') { "n" } else { "" }, what));
    }
    if d.name == crate::lir::lower::COMPILED || TAKEN.iter().any(|(_, ds)| ds.iter().any(|(n, _)| *n == d.name)) {
        return None;
    }
    let takes = |(w, ds): &(&str, &[(&str, &str)])| {
        let names: Vec<String> = ds.iter().map(|(_, text)| format!("`{}`", text)).collect();
        let article = if w.starts_with('e') { "an" } else { "a" };
        format!("{} {} takes {}", article, w, if names.is_empty() { "no decorator".to_string() } else { names.join(", ") })
    };
    let here: Vec<String> = TAKEN.iter().filter(|(w, _)| what.is_empty() || *w == what).map(takes).collect();
    Some(format!("unknown decorator `@{}` ({})", d.name, here.join("; ")))
}

/// `@panics("part of the message")`: a test that passes by panicking.
pub const PANICS: &str = "panics";

/// The text of a function's `@panics("text")`.
pub fn expected_panic(ds: &[Decorator]) -> Option<&str> {
    let d = ds.iter().find(|d| d.name == PANICS)?;
    d.meta.first().map(|(_, text)| text.as_str())
}

/// `@panics` on what `pat test` does not run: a function inside another, a
/// method, a class, one of another name or with parameters.
fn misplaced_panics(ds: &[Decorator], f: Option<&crate::hir::HirFunc>) -> Option<(String, Span)> {
    let mut all = ds.iter().filter(|d| d.name == PANICS);
    let d = all.next()?;
    if let Some(d) = all.next() {
        return Some(("`@panics` is given twice: a test ends by one panic".to_string(), d.span));
    }
    let test = f.is_some_and(|f| crate::interp::shown_name(&f.name).starts_with("test_") && f.params.is_empty() && f.type_params.is_empty());
    (!test).then(|| ("`@panics` goes on a test, a module's function that `pat test` runs: its name starts with `test_`, and it takes no parameters".to_string(), d.span))
}

/// `@no_alloc` or `@no_panic` (src/lir/effects.rs).
pub(crate) fn is_promise(d: &Decorator) -> bool {
    d.name == crate::lir::effects::NO_ALLOC || d.name == crate::lir::effects::NO_PANIC
}

/// What a `@no_alloc` or `@no_panic` cannot be written with.
fn misplaced_promise(ds: &[Decorator]) -> Option<(String, Span)> {
    let d = ds.iter().find(|d| is_promise(d))?;
    if let Some(d) = ds.iter().find(|d| is_promise(d) && d.arg.is_some()) {
        return Some((format!("`@{}` takes no argument", d.name), d.span));
    }
    ds.iter().any(|d| d.name == "kernel").then(|| (format!("`@{}` is of the functions the processor runs, not of a `@kernel`'s", d.name), d.span))
}

/// Whether a function or a method of the program is marked `@no_alloc` or
/// `@no_panic`.
pub(crate) fn has_promise(stmts: &[HirStmt]) -> bool {
    stmts.iter().any(|s| match &s.kind {
        HirStmtKind::FuncDef(f) => f.decorators.iter().any(is_promise),
        HirStmtKind::OperatorDef { decorators, .. } => decorators.iter().any(is_promise),
        HirStmtKind::ClassDef(c) => has_promise(&c.methods),
        HirStmtKind::EnumDef(e) => has_promise(&e.methods),
        _ => false,
    })
}

/// One of the two where it does not go.
fn marked(ds: &[Decorator]) -> Option<(String, Span)> {
    let d = ds.iter().find(|d| is_promise(d))?;
    Some((format!("`@{}` goes on a function of a module or on a method", d.name), d.span))
}

/// A definition inside a function or a statement that has one of the two: it
/// is a value of the function, not one of the program's functions.
fn inner_promise(stmts: &[HirStmt]) -> Option<(String, Span)> {
    stmts.iter().find_map(|s| match &s.kind {
        HirStmtKind::FuncDef(f) => marked(&f.decorators),
        HirStmtKind::OperatorDef { decorators, .. } => marked(decorators),
        HirStmtKind::ClassDef(c) => inner_promise(&c.methods),
        HirStmtKind::EnumDef(e) => inner_promise(&e.methods),
        _ => None,
    })
}

/// The first unknown decorator of the statements, of what they define and
/// of the definitions inside those.
pub(crate) fn first_unknown(stmts: &[HirStmt]) -> Option<(String, Span)> {
    let top = |s: &HirStmt| matches!(&s.kind, HirStmtKind::FuncDef(f) if !crate::hir::is_static_method(f));
    stmts.iter().find_map(|s| match &s.kind {
        HirStmtKind::FuncDef(f) if top(s) => misplaced_panics(&f.decorators, Some(f)).or_else(|| in_stmt(s, false)),
        _ => in_stmt(s, false).or_else(|| inner_panics(std::slice::from_ref(s))),
    })
}

/// A `@panics` on a definition that is no function of the module's.
fn inner_panics(stmts: &[HirStmt]) -> Option<(String, Span)> {
    stmts.iter().find_map(|s| match &s.kind {
        HirStmtKind::FuncDef(f) => misplaced_panics(&f.decorators, None),
        HirStmtKind::OperatorDef { decorators, .. } => misplaced_panics(decorators, None),
        HirStmtKind::ClassDef(c) => misplaced_panics(&c.decorators, None).or_else(|| inner_panics(&c.methods)),
        HirStmtKind::EnumDef(e) => inner_panics(&e.methods),
        _ => None,
    })
}

fn in_stmts(stmts: &[HirStmt], methods: bool) -> Option<(String, Span)> {
    stmts.iter().find_map(|s| in_stmt(s, methods))
}

fn of(ds: &[Decorator], what: &str) -> Option<(String, Span)> {
    ds.iter().find_map(|d| unknown(d, what).map(|m| (m, d.span)))
}

fn in_stmt(s: &HirStmt, method: bool) -> Option<(String, Span)> {
    use HirStmtKind as K;
    let block = |b: &Vec<HirStmt>| in_stmts(b, false).or_else(|| inner_promise(b)).or_else(|| inner_panics(b));
    let maybe = |b: &Option<Vec<HirStmt>>| b.as_ref().and_then(block);
    match &s.kind {
        K::FuncDef(f) => {
            // (a static method is lifted out of its type: src/hir.rs)
            let method = method || crate::hir::is_static_method(f);
            // `@classmethod` on a method without `self` has its own message
            let ds: Vec<Decorator> = f.decorators.iter().filter(|d| !(method && d.name == "classmethod" && !has_self(f))).cloned().collect();
            of(&ds, if method { "method" } else { "function" }).or_else(|| misplaced_promise(&f.decorators)).or_else(|| block(&f.body))
        }
        K::OperatorDef { decorators, body, .. } => of(decorators, "method").or_else(|| misplaced_promise(decorators)).or_else(|| block(body)),
        K::ClassDef(c) => of(&c.decorators, "class").or_else(|| marked(&c.decorators)).or_else(|| in_stmts(&c.methods, true)),
        K::EnumDef(e) => of(&e.decorators, "enum").or_else(|| in_stmts(&e.methods, true)),
        K::If { body, elifs, orelse, .. } => block(body).or_else(|| elifs.iter().find_map(|(_, b)| block(b))).or_else(|| maybe(orelse)),
        K::While { body, .. } | K::For { body, .. } | K::Unsafe { body } => block(body),
        K::Try { body, handlers, orelse, finally } => {
            block(body).or_else(|| handlers.iter().find_map(|h| block(&h.body))).or_else(|| maybe(orelse)).or_else(|| maybe(finally))
        }
        K::Match { cases, .. } => cases.iter().find_map(|c| block(&c.body)),
        K::Block { stmts, .. } => block(stmts),
        _ => None,
    }
}

fn has_self(f: &crate::hir::HirFunc) -> bool {
    use crate::ast::ParamKind;
    match f.params.first().map(|p| &p.kind) {
        Some(ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn) => true,
        Some(ParamKind::Normal { name, .. }) => name == "self",
        _ => false,
    }
}
