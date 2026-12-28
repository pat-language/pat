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
    ("function", &[("constructor", "@constructor(C)"), ("kernel", "@kernel")]),
    ("method", &[("staticmethod", "@staticmethod"), ("trait", "@trait(T)")]),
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

/// The first unknown decorator of the statements, of what they define and
/// of the definitions inside those.
pub(crate) fn first_unknown(stmts: &[HirStmt]) -> Option<(String, Span)> {
    in_stmts(stmts, false)
}

fn in_stmts(stmts: &[HirStmt], methods: bool) -> Option<(String, Span)> {
    stmts.iter().find_map(|s| in_stmt(s, methods))
}

fn of(ds: &[Decorator], what: &str) -> Option<(String, Span)> {
    ds.iter().find_map(|d| unknown(d, what).map(|m| (m, d.span)))
}

fn in_stmt(s: &HirStmt, method: bool) -> Option<(String, Span)> {
    use HirStmtKind as K;
    let block = |b: &Vec<HirStmt>| in_stmts(b, false);
    let maybe = |b: &Option<Vec<HirStmt>>| b.as_ref().and_then(block);
    match &s.kind {
        K::FuncDef(f) => {
            // (a static method is lifted out of its type: src/hir.rs)
            let method = method || crate::hir::is_static_method(f);
            // `@classmethod` on a method without `self` has its own message
            let ds: Vec<Decorator> = f.decorators.iter().filter(|d| !(method && d.name == "classmethod" && !has_self(f))).cloned().collect();
            of(&ds, if method { "method" } else { "function" }).or_else(|| block(&f.body))
        }
        K::OperatorDef { decorators, body, .. } => of(decorators, "method").or_else(|| block(body)),
        K::ClassDef(c) => of(&c.decorators, "class").or_else(|| in_stmts(&c.methods, true)),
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
