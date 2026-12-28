//! Where a body can reach its end: the paths of a function with a result
//! that leave its statements without a `return`.
//!
//! A path ends at a `return`, a `raise`, a `panic(...)`, a `while true`
//! loop no `break` leaves, an `if` with an `else` whose every branch
//! ends, a `match` whose every arm ends (the checker holds every `match`
//! exhaustive), a `try` whose body (with its `else`) and handlers all
//! end or whose `finally` ends, a `with` (or `unsafe`) block whose body
//! ends, or a call of a function that does not return (`-> Never`). A
//! `break` or a `continue` leaves its loop, which is the loop's question.

use super::ExprTypes;
use crate::hir::*;
use crate::lexer::Span;

/// A path that reaches the end: the statement at which it does, and how
/// (the words that follow "can reach its end without a `return`: ").
pub(crate) struct OpenPath {
    pub span: Span,
    pub how: String,
}

/// The path along which control can leave `stmts` at their end, or None
/// when every path ends inside them. `at` is the position of the block
/// (its statement, or its function), for an empty one.
pub(crate) fn open_path(types: &ExprTypes, stmts: &[HirStmt], at: Span) -> Option<OpenPath> {
    let mut last = None;
    for st in stmts {
        match stmt_open(types, st) {
            None => return None,
            Some(p) => last = Some(p),
        }
    }
    Some(last.unwrap_or(OpenPath { span: at, how: "its body has no statement besides its docstring".to_string() }))
}

/// How control can leave the statement after it, or None when it cannot.
fn stmt_open(types: &ExprTypes, st: &HirStmt) -> Option<OpenPath> {
    let line = st.span.line;
    match &st.kind {
        HirStmtKind::Return { .. } | HirStmtKind::Raise { .. } | HirStmtKind::Panic { .. } => None,
        HirStmtKind::Expr { expr } if types.is_never(expr) => None,
        // they leave their loop (the loop's question, at the loop)
        HirStmtKind::Break | HirStmtKind::Continue => None,
        HirStmtKind::If { body, elifs, orelse, .. } => {
            let Some(orelse) = orelse else {
                let when = if elifs.is_empty() { "its condition is false" } else { "none of its conditions holds" };
                return Some(OpenPath {
                    span: st.span,
                    how: format!("the `if` at line {} has no `else` (when {}, the path goes on to the end)", line, when),
                });
            };
            open_path(types, body, st.span)
                .or_else(|| elifs.iter().find_map(|(c, b)| open_path(types, b, c.span)))
                .or_else(|| open_path(types, orelse, st.span))
        }
        HirStmtKind::While { cond, body } => {
            if matches!(cond.kind, HirExprKind::Bool(true)) {
                breaks(body).map(|b| OpenPath {
                    span: b,
                    how: format!("the `break` at line {} leaves the `while true` loop of line {}", b.line, line),
                })
            } else {
                Some(OpenPath { span: st.span, how: format!("the `while` loop at line {} ends when its condition is false", line) })
            }
        }
        HirStmtKind::For { .. } => {
            Some(OpenPath { span: st.span, how: format!("the `for` loop at line {} ends when its items run out", line) })
        }
        HirStmtKind::Match { cases, .. } => cases.iter().find_map(|c| open_path(types, &c.body, st.span)),
        HirStmtKind::Try { body, handlers, orelse, finally } => {
            // a `finally` that ends ends every path through the `try`
            if let Some(f) = finally {
                open_path(types, f, st.span)?;
            }
            let after_body = match orelse {
                Some(o) => open_path(types, body, st.span).and_then(|_| open_path(types, o, st.span)),
                None => open_path(types, body, st.span),
            };
            after_body.or_else(|| handlers.iter().find_map(|h| open_path(types, &h.body, st.span)))
        }
        HirStmtKind::Block { stmts, .. } => open_path(types, stmts, st.span),
        HirStmtKind::Unsafe { body } => open_path(types, body, st.span),
        _ => Some(OpenPath { span: st.span, how: format!("nothing returns after the statement at line {}", line) }),
    }
}

/// The first `break` among these statements that leaves their loop (one
/// of a nested loop leaves that loop).
fn breaks(stmts: &[HirStmt]) -> Option<Span> {
    stmts.iter().find_map(|st| match &st.kind {
        HirStmtKind::Break => Some(st.span),
        HirStmtKind::If { body, elifs, orelse, .. } => {
            breaks(body).or_else(|| elifs.iter().find_map(|(_, b)| breaks(b))).or_else(|| orelse.as_deref().and_then(breaks))
        }
        HirStmtKind::Match { cases, .. } => cases.iter().find_map(|c| breaks(&c.body)),
        HirStmtKind::Try { body, handlers, orelse, finally } => breaks(body)
            .or_else(|| handlers.iter().find_map(|h| breaks(&h.body)))
            .or_else(|| orelse.as_deref().and_then(breaks))
            .or_else(|| finally.as_deref().and_then(breaks)),
        HirStmtKind::Block { stmts, .. } => breaks(stmts),
        HirStmtKind::Unsafe { body } => breaks(body),
        _ => None,
    })
}
