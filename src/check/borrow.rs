//! Borrow checker — ownership, mutability, and borrowing rules over the
//! HIR (spec/ownership.md).
//!
//! Runs after type checking, per function/method/lambda body. The
//! analysis is flow-sensitive: it tracks each binding's state (mutable,
//! borrow kind, moved) through the statement flow and merges
//! conservatively at joins (a binding is moved if moved on any path).
//!
//! Borrows are tracked between bindings: a stored borrow (`x = y` where
//! `y` is not `Copy`) is held by `x` and lives until `x`'s last use
//! (non-lexical lifetimes, approximated by a last-use span pre-pass);
//! call-scoped borrows (shared and `var T` params, method receivers) live
//! only during the call. The checks: a second mutable borrow while one
//! is live, mutating or moving a value while it is borrowed, and using
//! a value while it is mutably borrowed.

use super::sigs::{builtin_method, sync_deref};
use super::*;
use crate::hir::*;
use std::collections::{HashMap, HashSet};

/// How a binding holds its value (spec/ownership.md).
#[derive(Debug, Clone, Copy, PartialEq)]
enum BorrowKind {
    /// The binding owns its value.
    Owned,
    /// The binding is a shared borrow of another value.
    Shared,
    /// The binding is a mutable borrow of another value.
    Mut,
}

#[derive(Debug, Clone)]
struct Binding {
    mutable: bool,
    borrow: BorrowKind,
    moved: bool,
    /// Where the binding was introduced (for the fix an immutability
    /// error suggests).
    origin: Origin,
}

/// How a binding was introduced: an immutability error names the
/// declaration and the fix that is valid pat there.
#[derive(Debug, Clone)]
enum Origin {
    /// `x = e` (or `with x = e`) at this line
    Let(usize),
    /// a `for` loop variable at this line; for one that borrows its
    /// element, the loop's targets (`i, x`) and the container whose
    /// elements the loop reads in place (`xs` in `for x in xs`; None for
    /// a call's result, the loop's own: `d.items()`). None in a
    /// comprehension, which has no `var` form
    For(usize, Option<(String, Option<String>)>),
    /// a function parameter, with its declared type
    Param(Option<TypeExpr>),
    /// a method's `self`
    SelfParam,
    /// a `case` pattern's binding
    Pattern,
    /// an `except ... as e` name
    Handler,
    /// a lambda parameter
    Lambda,
    /// a module-level binding without `var`, seen from a function body:
    /// read freely, never changed, moved or handed over there
    Global(GlobalDecl),
}

/// The ` (bound at line N)` note and the `help:` line of an error on
/// immutable binding `name`. The copy is a local of another name (a
/// function binds a name once): `var name2 = name` when that gives an
/// owned value (it is owned or `Copy`), else `var name2 = name.clone()`.
fn immutable_fix(name: &str, b: &Binding, owned_copy: bool, here: usize) -> (String, String) {
    let copy = if owned_copy { name.to_string() } else { format!("{}.clone()", name) };
    let copy = format!("var {}2 = {}", name, copy);
    match &b.origin {
        Origin::Global(g) => global_fix(name, g, here),
        Origin::Let(line) => (
            format!(" (bound at line {})", line),
            format!("declare it with `var {} = ...` (line {})", name, line),
        ),
        Origin::For(line, _) => (
            format!(" (bound at line {})", line),
            format!("declare the loop variable with `for var {} in ...` (line {})", name, line),
        ),
        Origin::Param(ty) => {
            let ty = match ty {
                Some(TypeExpr::Own(t) | TypeExpr::Ref(t) | TypeExpr::MutRef(t)) => crate::fmt::type_source(t),
                Some(t) => crate::fmt::type_source(t),
                None => "T".to_string(),
            };
            (
                " (a parameter)".to_string(),
                format!(
                    "copy it into a local of another name (`{}`), or declare the parameter `{}: var {}` to change the caller's value",
                    copy, name, ty
                ),
            )
        }
        Origin::SelfParam => (String::new(), "take the receiver as `var self` in the method's signature".to_string()),
        Origin::Pattern => (
            " (bound by a `case` pattern)".to_string(),
            format!("copy it into a local of another name: `{}`", copy),
        ),
        Origin::Handler => (
            " (bound by `except ... as`)".to_string(),
            format!("copy it into a local of another name: `{}`", copy),
        ),
        Origin::Lambda => (
            " (a lambda parameter)".to_string(),
            format!("declare the parameter `lambda var {}: ...` to change the caller's value", name),
        ),
    }
}

/// The note and the `help:` line of an error on immutable module-level
/// binding `name`, from a use in file `here`: the fix is `var` where it
/// was bound.
fn global_fix(name: &str, g: &GlobalDecl, here: usize) -> (String, String) {
    if g.earlier {
        (" (bound in an earlier input)".to_string(), format!("declare it with `var {} = ...`", name))
    } else if g.file != here {
        (
            format!(" (bound at line {} of its module)", g.line),
            format!("declare it with `var {} = ...` in its module (line {})", name, g.line),
        )
    } else {
        (format!(" (bound at line {})", g.line), format!("declare it with `var {} = ...` (line {})", name, g.line))
    }
}

/// A live borrow of a binding's value.
#[derive(Debug, Clone)]
struct Borrow {
    /// The binding holding the borrow.
    borrower: String,
    kind: BorrowKind,
}

fn err(message: String, span: Span) -> TypeError {
    TypeError { message: crate::discard::shown(message), span }
}

/// How a function value takes its arguments, from its type's modes
/// (`fn(var Ctr) -> int`); None when every parameter is plain.
fn fn_value_quals(c: &Checker, func: &HirExpr) -> Option<Vec<ParamQual>> {
    let Type::Function(ps, _) = c.resolve(c.expr_types.get(func)?) else { return None };
    let quals: Vec<ParamQual> = ps.iter().map(|p| param_mode(&c.resolve_raw(p))).collect();
    quals.iter().any(|q| *q != ParamQual::Shared).then_some(quals)
}

/// The root binding name of a place expression (`self.items[0]` →
/// `self`), or None for temporaries.
fn root_name(expr: &HirExpr) -> Option<&str> {
    match &expr.kind {
        HirExprKind::Name(n) => Some(n),
        HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } => root_name(value),
        _ => None,
    }
}

/// The root binding of a path of fields and the fields down to the place
/// (`s.a.b` → `s`, [a, b]); None for a temporary, a name alone, or a
/// path through an index (its element is not told from the others).
fn field_path(expr: &HirExpr) -> Option<(&str, Vec<String>)> {
    let mut fields = Vec::new();
    let mut cur = expr;
    loop {
        match &cur.kind {
            HirExprKind::Attr { value, name } => {
                fields.push(name.clone());
                cur = value;
            }
            HirExprKind::Name(n) if !fields.is_empty() => {
                fields.reverse();
                return Some((n, fields));
            }
            _ => return None,
        }
    }
}

/// The order a call's arguments are checked in: a plain variable passed
/// to a `var` parameter last (it evaluates nothing, and the callee gets
/// its address: its borrow begins with the call, after the other
/// arguments have run, so `f(g, g.flatten(b))` borrows `g` once the
/// flatten is done); every other argument in order (a value read whole
/// is read where it stands: `print(u, u.remove(7))` stays refused).
fn arg_order(args: &[HirExpr], quals: Option<&[ParamQual]>) -> Vec<usize> {
    let late = |i: usize| {
        matches!(args[i].kind, HirExprKind::Name(_)) && matches!(quals.and_then(|q| q.get(i)), Some(ParamQual::MutRef))
    };
    let mut order: Vec<usize> = (0..args.len()).filter(|&i| !late(i)).collect();
    order.extend((0..args.len()).filter(|&i| late(i)));
    order
}

/// The place a call argument borrows: a field path; through an index,
/// the indexed container's (`self.m[i].data` borrows `self.m`: two
/// fields are disjoint places, two elements of one list are not told
/// apart); the root binding as a whole for a name.
fn call_place(expr: &HirExpr) -> Option<(&str, Vec<String>)> {
    if let Some(p) = field_path(expr) {
        return Some(p);
    }
    let mut fields: Vec<String> = Vec::new();
    let mut cur = expr;
    loop {
        match &cur.kind {
            HirExprKind::Attr { value, name } => {
                fields.push(name.clone());
                cur = value;
            }
            // the fields below an index are the element's
            HirExprKind::Index { value, .. } => {
                fields.clear();
                cur = value;
            }
            HirExprKind::Name(n) => {
                fields.reverse();
                return Some((n, fields));
            }
            _ => return root_name(expr).map(|r| (r, vec![])),
        }
    }
}

/// A loop's targets as written, and the container whose elements are
/// read in place (Origin::For); None for a comprehension's loop. hir writes
/// `for i, x in enumerate(xs)` as a loop over xs whose body starts by
/// binding `i` from a counter, and a comprehension's as one whose body
/// appends to a hidden list.
fn loop_head(targets: &[String], iter: &HirExpr, body: &[HirStmt]) -> Option<(String, Option<String>)> {
    let place = match &iter.kind {
        HirExprKind::Name(_) | HirExprKind::Attr { .. } | HirExprKind::Index { .. } => place_text(iter),
        _ => None,
    };
    let mut names = targets.join(", ");
    match body {
        [_, HirStmt { kind: HirStmtKind::Binding { name, value, .. }, .. }, ..] if matches!(&value.kind, HirExprKind::Name(c) if c.starts_with("__enum")) => {
            names = format!("{}, {}", name, names);
        }
        [HirStmt { kind: HirStmtKind::If { body, .. }, .. }] => {
            let out = match &body[..] {
                [HirStmt { kind: HirStmtKind::Expr { expr: HirExpr { kind: HirExprKind::Call { func, .. }, .. } }, .. }] => root_name(func),
                [HirStmt { kind: HirStmtKind::Assign { target, .. }, .. }] => root_name(target),
                _ => None,
            };
            if out.is_some_and(|r| r.starts_with("__out")) {
                return None;
            }
        }
        _ => {}
    }
    Some((names, place))
}

/// The source text of a place argument (`self.nodes[i]`, `p.name`), for
/// an error's suggestion; None for anything else.
pub(super) fn place_text(e: &HirExpr) -> Option<String> {
    match &e.kind {
        HirExprKind::Name(n) => Some(n.clone()),
        HirExprKind::Attr { value, name } => Some(format!("{}.{}", place_text(value)?, name)),
        HirExprKind::Index { value, index } => {
            let i = match &index.kind {
                HirExprKind::Int(n) => n.to_string(),
                _ => place_text(index)?,
            };
            Some(format!("{}[{}]", place_text(value)?, i))
        }
        // a method call without arguments (`self.first()`)
        HirExprKind::Call { func, args, keywords } if args.is_empty() && keywords.is_empty() => {
            Some(format!("{}()", place_text(func)?))
        }
        _ => None,
    }
}

/// A place as the program writes it: `s`, `s.a.b`.
fn place_name(root: &str, path: &[String]) -> String {
    let mut s = root.to_string();
    for f in path {
        s.push('.');
        s.push_str(f);
    }
    s
}

/// The borrow kind of a parameter, from its type annotation. A `Copy`
/// parameter is passed by copy, so the binding owns its value
/// (spec/ownership.md §4) — except in a function returning `ref T`,
/// whose result may borrow any parameter but `own`.
/// An `own` parameter is the callee's value, as `own self` is: its
/// mutating methods and assignments are allowed.
fn own_param(ty: &Option<TypeExpr>) -> bool {
    matches!(ty, Some(TypeExpr::Own(_)))
}

fn param_borrow(c: &Checker, p: &Param, returns_ref: bool) -> BorrowKind {
    match &p.kind {
        ParamKind::Normal { ty, .. } => match ty {
            Some(TypeExpr::Own(_)) => BorrowKind::Owned,
            Some(TypeExpr::MutRef(_)) => BorrowKind::Mut,
            Some(_) if returns_ref => BorrowKind::Shared,
            Some(t) => {
                let resolved = c.resolve_type(t, &[]);
                if c.type_satisfies_bound(&resolved, "Copy") {
                    BorrowKind::Owned
                } else {
                    BorrowKind::Shared
                }
            }
            None => BorrowKind::Shared,
        },
        _ => BorrowKind::Shared,
    }
}

// ----- last-use liveness pre-pass -----
//
// A stored borrow (`x = y` where `y` is not `Copy`) is held by `x` and
// lives until `x`'s last use (non-lexical lifetimes). We approximate
// last-use with the maximum span of any reference to the binding.

pub(crate) fn collect_uses_stmts(stmts: &[HirStmt], last_use: &mut HashMap<String, Span>) {
    for s in stmts {
        collect_uses_stmt(s, last_use);
    }
}

fn collect_uses_stmt(stmt: &HirStmt, last_use: &mut HashMap<String, Span>) {
    match &stmt.kind {
        HirStmtKind::Binding { value, .. } => collect_uses_expr(value, last_use),
        HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
            collect_uses_expr(target, last_use);
            collect_uses_expr(value, last_use);
        }
        HirStmtKind::Del { name } => {
            record_use(name, stmt.span, last_use);
        }
        HirStmtKind::Expr { expr } | HirStmtKind::Raise { value: expr } => {
            collect_uses_expr(expr, last_use)
        }
        HirStmtKind::Assert { test, msg } => {
            collect_uses_expr(test, last_use);
            if let Some(m) = msg {
                collect_uses_expr(m, last_use);
            }
        }
        HirStmtKind::Return { value } => {
            if let Some(e) = value {
                collect_uses_expr(e, last_use);
            }
        }
        HirStmtKind::If { cond, body, elifs, orelse } => {
            collect_uses_expr(cond, last_use);
            collect_uses_stmts(body, last_use);
            for (c, b) in elifs {
                collect_uses_expr(c, last_use);
                collect_uses_stmts(b, last_use);
            }
            if let Some(b) = orelse {
                collect_uses_stmts(b, last_use);
            }
        }
        HirStmtKind::While { cond, body } => {
            collect_uses_expr(cond, last_use);
            collect_uses_stmts(body, last_use);
        }
        HirStmtKind::For { iter, body, .. } => {
            collect_uses_expr(iter, last_use);
            collect_uses_stmts(body, last_use);
        }
        HirStmtKind::Try { body, handlers, orelse, finally } => {
            collect_uses_stmts(body, last_use);
            for h in handlers {
                collect_uses_stmts(&h.body, last_use);
            }
            if let Some(b) = orelse {
                collect_uses_stmts(b, last_use);
            }
            if let Some(b) = finally {
                collect_uses_stmts(b, last_use);
            }
        }
        HirStmtKind::Match { expr, cases, .. } => {
            collect_uses_expr(expr, last_use);
            for c in cases {
                if let Some(g) = &c.guard {
                    collect_uses_expr(g, last_use);
                }
                collect_uses_stmts(&c.body, last_use);
            }
        }
        HirStmtKind::Block { stmts, .. } => collect_uses_stmts(stmts, last_use),
        HirStmtKind::Unsafe { body } => collect_uses_stmts(body, last_use),
        _ => {}
    }
}

pub(crate) fn collect_uses_expr(expr: &HirExpr, last_use: &mut HashMap<String, Span>) {
    match &expr.kind {
        HirExprKind::Name(n) => record_use(n, expr.span, last_use),
        HirExprKind::Move { name } => record_use(name, expr.span, last_use),
        HirExprKind::BinOp { l, r, .. } => {
            collect_uses_expr(l, last_use);
            collect_uses_expr(r, last_use);
        }
        HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => collect_uses_expr(e, last_use),
        HirExprKind::BoolOp { values, .. } => {
            for v in values {
                collect_uses_expr(v, last_use);
            }
        }
        HirExprKind::Compare { operands, .. } => {
            for o in operands {
                collect_uses_expr(o, last_use);
            }
        }
        HirExprKind::Cond { test, body, orelse } => {
            collect_uses_expr(test, last_use);
            collect_uses_expr(body, last_use);
            collect_uses_expr(orelse, last_use);
        }
        HirExprKind::TryExpr { body, fallback, .. } => {
            collect_uses_expr(body, last_use);
            collect_uses_expr(fallback, last_use);
        }
        HirExprKind::Lambda { body, .. } => collect_uses_expr(body, last_use),
        HirExprKind::Call { func, args, keywords } => {
            collect_uses_expr(func, last_use);
            for a in args {
                collect_uses_expr(a, last_use);
            }
            for (_, v) in keywords {
                collect_uses_expr(v, last_use);
            }
        }
        HirExprKind::Attr { value, .. } => collect_uses_expr(value, last_use),
        HirExprKind::Index { value, index } => {
            collect_uses_expr(value, last_use);
            collect_uses_expr(index, last_use);
        }
        HirExprKind::Slice { value, lower, upper } => {
            collect_uses_expr(value, last_use);
            if let Some(l) = lower {
                collect_uses_expr(l, last_use);
            }
            if let Some(u) = upper {
                collect_uses_expr(u, last_use);
            }
        }
        HirExprKind::List(elems) | HirExprKind::Set(elems) => {
            for e in elems {
                collect_uses_expr(e, last_use);
            }
        }
        HirExprKind::Tuple(elems) => {
            for e in elems {
                collect_uses_expr(e, last_use);
            }
        }
        HirExprKind::Dict(entries) => {
            for (k, v) in entries {
                collect_uses_expr(k, last_use);
                collect_uses_expr(v, last_use);
            }
        }
        HirExprKind::Await { expr }
        | HirExprKind::Spawn { expr }
        | HirExprKind::Propagate { expr }
        | HirExprKind::Display { expr } => collect_uses_expr(expr, last_use),
        HirExprKind::Block { stmts, value } => {
            collect_uses_stmts(stmts, last_use);
            collect_uses_expr(value, last_use);
        }
        _ => {}
    }
}

fn record_use(name: &str, span: Span, last_use: &mut HashMap<String, Span>) {
    last_use
        .entry(name.to_string())
        .and_modify(|s| {
            if span.start > s.start {
                *s = span;
            }
        })
        .or_insert(span);
}

/// Call `f` for every lambda in the expression (with its params and
/// body), including nested lambdas.
fn for_each_lambda(expr: &HirExpr, f: &mut dyn FnMut(&[String], &HirExpr, bool)) {
    match &expr.kind {
        HirExprKind::Lambda { params, body, move_, .. } => {
            f(params, body, *move_);
            for_each_lambda(body, f);
        }
        HirExprKind::BinOp { l, r, .. } => {
            for_each_lambda(l, f);
            for_each_lambda(r, f);
        }
        HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => for_each_lambda(e, f),
        HirExprKind::BoolOp { values, .. } => {
            for v in values {
                for_each_lambda(v, f);
            }
        }
        HirExprKind::Compare { operands, .. } => {
            for o in operands {
                for_each_lambda(o, f);
            }
        }
        HirExprKind::Cond { test, body, orelse } => {
            for_each_lambda(test, f);
            for_each_lambda(body, f);
            for_each_lambda(orelse, f);
        }
        HirExprKind::TryExpr { body, fallback, .. } => {
            for_each_lambda(body, f);
            for_each_lambda(fallback, f);
        }
        HirExprKind::Call { func, args, keywords } => {
            for_each_lambda(func, f);
            for a in args {
                for_each_lambda(a, f);
            }
            for (_, v) in keywords {
                for_each_lambda(v, f);
            }
        }
        HirExprKind::Attr { value, .. } => for_each_lambda(value, f),
        HirExprKind::Index { value, index } => {
            for_each_lambda(value, f);
            for_each_lambda(index, f);
        }
        HirExprKind::Slice { value, lower, upper } => {
            for_each_lambda(value, f);
            if let Some(l) = lower {
                for_each_lambda(l, f);
            }
            if let Some(u) = upper {
                for_each_lambda(u, f);
            }
        }
        HirExprKind::List(elems) | HirExprKind::Set(elems) => {
            for e in elems {
                for_each_lambda(e, f);
            }
        }
        HirExprKind::Tuple(elems) => {
            for e in elems {
                for_each_lambda(e, f);
            }
        }
        HirExprKind::Dict(entries) => {
            for (k, v) in entries {
                for_each_lambda(k, f);
                for_each_lambda(v, f);
            }
        }
        HirExprKind::Await { expr }
        | HirExprKind::Spawn { expr }
        | HirExprKind::Propagate { expr }
        | HirExprKind::Display { expr } => for_each_lambda(expr, f),
        HirExprKind::Block { stmts, value } => {
            for s in stmts {
                for_each_lambda_stmt(s, f);
            }
            for_each_lambda(value, f);
        }
        _ => {}
    }
}

fn for_each_lambda_stmt(stmt: &HirStmt, f: &mut dyn FnMut(&[String], &HirExpr, bool)) {
    match &stmt.kind {
        HirStmtKind::Binding { value, .. } => for_each_lambda(value, f),
        HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
            for_each_lambda(target, f);
            for_each_lambda(value, f);
        }
        HirStmtKind::Expr { expr } | HirStmtKind::Raise { value: expr } => for_each_lambda(expr, f),
        HirStmtKind::Return { value } => {
            if let Some(e) = value {
                for_each_lambda(e, f);
            }
        }
        HirStmtKind::Assert { test, msg } => {
            for_each_lambda(test, f);
            if let Some(m) = msg {
                for_each_lambda(m, f);
            }
        }
        HirStmtKind::Panic { msg } => {
            if let Some(m) = msg {
                for_each_lambda(m, f);
            }
        }
        HirStmtKind::If { cond, body, elifs, orelse } => {
            for_each_lambda(cond, f);
            for s in body {
                for_each_lambda_stmt(s, f);
            }
            for (c, b) in elifs {
                for_each_lambda(c, f);
                for s in b {
                    for_each_lambda_stmt(s, f);
                }
            }
            if let Some(b) = orelse {
                for s in b {
                    for_each_lambda_stmt(s, f);
                }
            }
        }
        HirStmtKind::While { cond, body } => {
            for_each_lambda(cond, f);
            for s in body {
                for_each_lambda_stmt(s, f);
            }
        }
        HirStmtKind::For { iter, body, .. } => {
            for_each_lambda(iter, f);
            for s in body {
                for_each_lambda_stmt(s, f);
            }
        }
        HirStmtKind::Try { body, handlers, orelse, finally } => {
            for s in body {
                for_each_lambda_stmt(s, f);
            }
            for h in handlers {
                for s in &h.body {
                    for_each_lambda_stmt(s, f);
                }
            }
            if let Some(b) = orelse {
                for s in b {
                    for_each_lambda_stmt(s, f);
                }
            }
            if let Some(b) = finally {
                for s in b {
                    for_each_lambda_stmt(s, f);
                }
            }
        }
        _ => {}
    }
}

/// Capture analysis for a lambda body: which enclosing bindings does
/// the body read? (params and body-locals are not captures). Used to
/// record the closure's shared borrows (spec/ownership.md §7).
pub(crate) fn lambda_captures(
    body: &HirExpr,
    params: &[String],
    enclosing: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    struct W<'a> {
        /// scope stack of body-local names (params + Block bindings)
        scopes: Vec<std::collections::HashSet<String>>,
        captures: Vec<String>,
        enclosing: &'a dyn Fn(&str) -> bool,
    }
    impl<'a> W<'a> {
        fn is_local(&self, name: &str) -> bool {
            self.scopes.iter().any(|s| s.contains(name))
        }
        fn declare(&mut self, name: &str) {
            if let Some(s) = self.scopes.last_mut() {
                s.insert(name.to_string());
            }
        }
        fn note_read(&mut self, name: &str) {
            if !self.is_local(name)
                && (self.enclosing)(name)
                && !self.captures.iter().any(|n| n == name)
            {
                self.captures.push(name.to_string());
            }
        }
        fn walk_expr(&mut self, e: &HirExpr) {
            match &e.kind {
                HirExprKind::Name(n) => self.note_read(n),
                HirExprKind::Move { name } => self.note_read(name),
                HirExprKind::BinOp { l, r, .. } => {
                    self.walk_expr(l);
                    self.walk_expr(r);
                }
                HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => self.walk_expr(e),
                HirExprKind::BoolOp { values, .. } => {
                    for v in values {
                        self.walk_expr(v);
                    }
                }
                HirExprKind::Compare { operands, .. } => {
                    for o in operands {
                        self.walk_expr(o);
                    }
                }
                HirExprKind::Cond { test, body, orelse } => {
                    self.walk_expr(test);
                    self.walk_expr(body);
                    self.walk_expr(orelse);
                }
                HirExprKind::TryExpr { body, fallback, .. } => {
                    self.walk_expr(body);
                    self.walk_expr(fallback);
                }
                HirExprKind::Lambda { params, body, .. } => {
                    // a nested lambda: its params are locals; its reads of
                    // enclosing scopes are reads of this body too
                    self.scopes.push(std::collections::HashSet::new());
                    for p in params {
                        self.declare(p);
                    }
                    self.walk_expr(body);
                    self.scopes.pop();
                }
                HirExprKind::Call { func, args, keywords } => {
                    self.walk_expr(func);
                    for a in args {
                        self.walk_expr(a);
                    }
                    for (_, v) in keywords {
                        self.walk_expr(v);
                    }
                }
                HirExprKind::Attr { value, .. } => self.walk_expr(value),
                HirExprKind::Index { value, index } => {
                    self.walk_expr(value);
                    self.walk_expr(index);
                }
                HirExprKind::Slice { value, lower, upper } => {
                    self.walk_expr(value);
                    if let Some(l) = lower {
                        self.walk_expr(l);
                    }
                    if let Some(u) = upper {
                        self.walk_expr(u);
                    }
                }
                HirExprKind::List(elems) | HirExprKind::Set(elems) => {
                    for e in elems {
                        self.walk_expr(e);
                    }
                }
                HirExprKind::Tuple(elems) => {
                    for e in elems {
                        self.walk_expr(e);
                    }
                }
                HirExprKind::Dict(entries) => {
                    for (k, v) in entries {
                        self.walk_expr(k);
                        self.walk_expr(v);
                    }
                }
                HirExprKind::Await { expr }
                | HirExprKind::Spawn { expr }
                | HirExprKind::Propagate { expr }
                | HirExprKind::Display { expr } => self.walk_expr(expr),
                HirExprKind::Block { stmts, value } => {
                    self.scopes.push(std::collections::HashSet::new());
                    for s in stmts {
                        self.walk_stmt(s);
                    }
                    self.walk_expr(value);
                    self.scopes.pop();
                }
                HirExprKind::ClosureNew { captures, .. } => {
                    for c in captures {
                        self.note_read(c);
                    }
                }
                _ => {}
            }
        }
        fn walk_stmt(&mut self, s: &HirStmt) {
            match &s.kind {
                HirStmtKind::Binding { name, value, .. } => {
                    self.walk_expr(value);
                    self.declare(name);
                }
                HirStmtKind::Assign { target, value }
                | HirStmtKind::AugAssign { target, value, .. } => {
                    self.walk_expr(target);
                    self.walk_expr(value);
                }
                HirStmtKind::Expr { expr } | HirStmtKind::Raise { value: expr } => {
                    self.walk_expr(expr)
                }
                HirStmtKind::Return { value } => {
                    if let Some(e) = value {
                        self.walk_expr(e);
                    }
                }
                HirStmtKind::Del { .. } => {}
                HirStmtKind::Assert { test, msg } => {
                    self.walk_expr(test);
                    if let Some(m) = msg {
                        self.walk_expr(m);
                    }
                }
                HirStmtKind::Panic { msg } => {
                    if let Some(m) = msg {
                        self.walk_expr(m);
                    }
                }
                HirStmtKind::If { cond, body, elifs, orelse } => {
                    self.walk_expr(cond);
                    self.walk_block(body);
                    for (c, b) in elifs {
                        self.walk_expr(c);
                        self.walk_block(b);
                    }
                    if let Some(b) = orelse {
                        self.walk_block(b);
                    }
                }
                HirStmtKind::While { cond, body } => {
                    self.walk_expr(cond);
                    self.walk_block(body);
                }
                HirStmtKind::For { targets, iter, body, .. } => {
                    self.walk_expr(iter);
                    self.scopes.push(std::collections::HashSet::new());
                    for t in targets {
                        self.declare(t);
                    }
                    for s in body {
                        self.walk_stmt(s);
                    }
                    self.scopes.pop();
                }
                HirStmtKind::Try { body, handlers, orelse, finally } => {
                    self.walk_block(body);
                    for h in handlers {
                        self.scopes.push(std::collections::HashSet::new());
                        if let Some(n) = &h.name {
                            self.declare(n);
                        }
                        for s in &h.body {
                            self.walk_stmt(s);
                        }
                        self.scopes.pop();
                    }
                    if let Some(b) = orelse {
                        self.walk_block(b);
                    }
                    if let Some(b) = finally {
                        self.walk_block(b);
                    }
                }
                _ => {}
            }
        }
        fn walk_block(&mut self, stmts: &[HirStmt]) {
            self.scopes.push(std::collections::HashSet::new());
            for s in stmts {
                self.walk_stmt(s);
            }
            self.scopes.pop();
        }
    }
    let mut w = W {
        scopes: vec![params.iter().cloned().collect()],
        captures: Vec::new(),
        enclosing,
    };
    w.walk_expr(body);
    w.captures
}

/// The immutable module-level bindings a function body names (reads,
/// changes or binds again), but those a local of an enclosing function
/// hides: bindings of the body's checker, so that changing one is the
/// error changing an immutable local is (spec/ownership.md §2).
fn global_bindings(c: &Checker, body: &[HirStmt], last_use: &HashMap<String, Span>) -> Vec<(String, Binding)> {
    if c.imm_globals.is_empty() {
        return Vec::new();
    }
    let mut named: HashSet<String> = HashSet::new();
    super::bound_in(body, &mut named);
    named.extend(last_use.keys().cloned());
    // the scopes of the functions enclosing a nested `def`: the global
    // scope is the first, the body's own the last
    let enclosing = c.scopes.get(1..c.scopes.len().saturating_sub(1)).unwrap_or(&[]);
    // a body of the runtime library sees the library's module-level
    // bindings only: a std function's local `y` is no program's global
    // `y`
    let in_library = |file: usize| crate::codegen::library_file_name(file).is_some();
    let library_body = body.first().is_some_and(|s| in_library(s.span.file));
    named
        .into_iter()
        .filter_map(|n| {
            let g = *c.imm_globals.get(&n)?;
            if enclosing.iter().any(|sc| sc.contains_key(&n)) {
                return None;
            }
            if library_body && !in_library(g.file) {
                return None;
            }
            Some((n, Binding { mutable: false, borrow: BorrowKind::Owned, moved: false, origin: Origin::Global(g) }))
        })
        .collect()
}

/// Check the module's top-level statements, as one sequence: its
/// bindings are its own locals there.
pub fn check_top(c: &Checker, top: &[HirStmt]) -> CResult<()> {
    let mut last_use = HashMap::new();
    collect_uses_stmts(top, &mut last_use);
    let mut bc = BorrowChecker {
        c,
        in_kernel: false,
        bindings: HashMap::new(),
        scopes: vec![HashSet::new()],
        borrows: HashMap::new(),
        call_borrows: Vec::new(),
        last_use,
        returns_ref: false,
        ref_params: HashSet::new(),
        top: true,
        decl_at: HashMap::new(),
        jumps: Vec::new(),
        hidden: HashMap::new(),
    };
    bc.check_stmts(top)?;
    super::handles::check_body(c, top, &[], true)
}

/// Check a function body. `params` are the function's parameters.
pub fn check_body(c: &Checker, body: &[HirStmt], params: &[Param], returns_ref: bool, is_kernel: bool) -> CResult<()> {
    let initial: Vec<(String, Binding)> = params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, ty, .. } => Some((
                name.clone(),
                Binding { mutable: own_param(ty), borrow: param_borrow(c, p, returns_ref), moved: false, origin: Origin::Param(ty.clone()) },
            )),
            _ => None,
        })
        .collect();
    let mut last_use = HashMap::new();
    collect_uses_stmts(body, &mut last_use);
    let ref_params: HashSet<String> = initial
        .iter()
        .filter(|(_, b)| b.borrow != BorrowKind::Owned)
        .map(|(n, _)| n.clone())
        .collect();
    let mut bc = BorrowChecker {
        c,
        in_kernel: is_kernel,
        bindings: global_bindings(c, body, &last_use).into_iter().chain(initial).collect(),
        scopes: vec![HashSet::new()],
        borrows: HashMap::new(),
        call_borrows: Vec::new(),
        last_use,
        returns_ref,
        ref_params,
        top: false,
        decl_at: HashMap::new(),
        jumps: Vec::new(),
        hidden: HashMap::new(),
    };
    bc.check_stmts(body)?;
    super::handles::check_body(c, body, params, false)
}

/// Check a method/operator body. `params` include `self` first.
pub fn check_method_body(c: &Checker, body: &[HirStmt], params: &[Param], returns_ref: bool) -> CResult<()> {
    let mut initial: Vec<(String, Binding)> = Vec::new();
    for p in params {
        let b = match &p.kind {
            ParamKind::SelfRef => Binding { mutable: false, borrow: BorrowKind::Shared, moved: false, origin: Origin::SelfParam },
            ParamKind::SelfMut => Binding { mutable: true, borrow: BorrowKind::Mut, moved: false, origin: Origin::SelfParam },
            ParamKind::SelfOwn => Binding { mutable: true, borrow: BorrowKind::Owned, moved: false, origin: Origin::SelfParam },
            ParamKind::Normal { name, ty, .. } => {
                initial.push((name.clone(), Binding { mutable: own_param(ty), borrow: param_borrow(c, p, returns_ref), moved: false, origin: Origin::Param(ty.clone()) }));
                continue;
            }
        };
        initial.push(("self".to_string(), b));
    }
    let mut last_use = HashMap::new();
    collect_uses_stmts(body, &mut last_use);
    let ref_params: HashSet<String> = initial
        .iter()
        .filter(|(_, b)| b.borrow != BorrowKind::Owned)
        .map(|(n, _)| n.clone())
        .collect();
    let mut bc = BorrowChecker {
        c,
        in_kernel: false,
        bindings: global_bindings(c, body, &last_use).into_iter().chain(initial).collect(),
        scopes: vec![HashSet::new()],
        borrows: HashMap::new(),
        call_borrows: Vec::new(),
        last_use,
        returns_ref,
        ref_params,
        top: false,
        decl_at: HashMap::new(),
        jumps: Vec::new(),
        hidden: HashMap::new(),
    };
    bc.check_stmts(body)?;
    super::handles::check_body(c, body, params, false)
}

/// Check a lambda body. `params` are the lambda's parameter names,
/// `var_params` those written `var` (mutable borrows from the caller).
pub fn check_lambda_body(c: &Checker, body: &HirExpr, params: &[String], var_params: &[String]) -> CResult<()> {
    let initial: Vec<(String, Binding)> = params
        .iter()
        .map(|p| {
            let borrow = if var_params.contains(p) { BorrowKind::Mut } else { BorrowKind::Owned };
            (p.clone(), Binding { mutable: false, borrow, moved: false, origin: Origin::Lambda })
        })
        .collect();
    let mut last_use = HashMap::new();
    collect_uses_expr(body, &mut last_use);
    let mut bc = BorrowChecker {
        c,
        in_kernel: false,
        bindings: initial.into_iter().collect(),
        scopes: vec![HashSet::new()],
        borrows: HashMap::new(),
        call_borrows: Vec::new(),
        last_use,
        returns_ref: false,
        ref_params: HashSet::new(),
        top: false,
        decl_at: HashMap::new(),
        jumps: Vec::new(),
        hidden: HashMap::new(),
    };
    bc.check_expr(body)
}

impl<'a> BorrowChecker<'a> {
    fn is_gpu_buffer(&self, e: &HirExpr) -> bool {
        let t = self.c.expr_types.get(e).map(|t| unwrap_qualifier(&self.c.resolve_deep(t)));
        matches!(t, Some(crate::check::Type::Class(n, _)) if n == "GpuBuffer" || n == "Workgroup")
    }

    /// A `@kernel`'s write into the buffer `buf` (`buf[i] = v`,
    /// `buf[i] += v`, `coop_store(buf, ...)`), at `at`: a `GpuBuffer`
    /// parameter the kernel writes is declared `var` (the emitter binds it
    /// read_write, every other one read). A `Workgroup` array is the
    /// workgroup's own memory, written freely; a local bound to a buffer
    /// is the emitter's error (a kernel indexes its buffers by their
    /// names).
    fn check_kernel_buffer_write(&self, buf: &HirExpr, at: Span) -> CResult<()> {
        if !self.in_kernel {
            return Ok(());
        }
        let HirExprKind::Name(n) = &buf.kind else { return Ok(()) };
        let t = self.c.expr_types.get(buf).map(|t| unwrap_qualifier(&self.c.resolve_deep(t)));
        if !matches!(&t, Some(crate::check::Type::Class(c, _)) if c == "GpuBuffer") {
            return Ok(());
        }
        let Some(Binding { borrow, origin: Origin::Param(ty), .. }) = self.bindings.get(n.as_str()) else { return Ok(()) };
        if *borrow == BorrowKind::Mut {
            return Ok(());
        }
        let ty = match ty {
            Some(TypeExpr::Own(t) | TypeExpr::Ref(t) | TypeExpr::MutRef(t)) => crate::fmt::type_source(t),
            Some(t) => crate::fmt::type_source(t),
            None => "GpuBuffer[T]".to_string(),
        };
        Err(err(
            format!(
                "cannot write to the buffer `{0}`: a @kernel's buffer declared without `var` is read-only\n  help: declare it `{0}: var {1}` (the kernel then binds it read_write)",
                n, ty
            ),
            at,
        ))
    }
}

struct BorrowChecker<'a> {
    c: &'a Checker,
    /// checking a @kernel body (buffer params are writable there)
    in_kernel: bool,
    /// All live bindings, flattened across scopes.
    bindings: HashMap<String, Binding>,
    /// Names declared in each block (for scoping).
    scopes: Vec<HashSet<String>>,
    /// Live stored borrows, keyed by the owner binding.
    borrows: HashMap<String, Vec<Borrow>>,
    /// Call-scoped borrows (live only during a call expression): the
    /// owner, the field path borrowed (empty: the whole value), the kind.
    call_borrows: Vec<(String, Vec<String>, BorrowKind)>,
    /// Last-use span of each binding (for NLL-style borrow liveness).
    last_use: HashMap<String, Span>,
    /// the body returns `ref T`: a returned value must borrow from a
    /// parameter / `self` (elided lifetimes, spec/ownership.md §4)
    returns_ref: bool,
    /// the parameters bound as borrows (non-Copy/`var T`, `self`)
    ref_params: HashSet<String>,
    /// checking the module's top-level statements: the bindings of its
    /// outermost scope are the module-level ones
    top: bool,
    /// where each local of the function was declared (its line:col in
    /// a redeclaration error)
    decl_at: HashMap<String, Span>,
    /// per enclosing loop, innermost last: the states at its `break`s
    /// (they reach the code after the loop) and at its `continue`s (they
    /// reach the next pass)
    jumps: Vec<LoopJumps>,
    /// the module's bindings whose names the locals in reach hide
    hidden: HashMap<String, Binding>,
}

/// The binding states a loop's `break`s and `continue`s leave with.
#[derive(Default)]
struct LoopJumps {
    breaks: Vec<HashMap<String, Binding>>,
    continues: Vec<HashMap<String, Binding>>,
}

/// Do the statements never go on past their end: every path ends in a
/// `return`, `raise`, `panic`, `break` or `continue` (spec/ownership.md
/// §3: a branch that does not go on moves nothing for the code after
/// it)? A `break` or `continue` leaves its state to its loop.
fn never_go_on(c: &Checker, stmts: &[HirStmt]) -> bool {
    super::flow::open_path(&c.expr_types, stmts, Span::default()).is_none()
}

/// A borrower as an error names it: a tuple assignment's hidden
/// temporary is the element it holds.
fn borrower_text(name: &str) -> String {
    if name.starts_with(crate::hir::UNPACK_TEMP) {
        "an element of this tuple assignment's value".to_string()
    } else {
        format!("`{}`", name)
    }
}

impl<'a> BorrowChecker<'a> {
    fn push_scope(&mut self) {
        self.scopes.push(HashSet::new());
    }

    fn pop_scope(&mut self) {
        if let Some(names) = self.scopes.pop() {
            for n in &names {
                self.bindings.remove(n);
                // the module's binding of the name is in reach again
                if let Some(g) = self.hidden.remove(n) {
                    self.bindings.insert(n.clone(), g);
                }
            }
            // borrows held by popped bindings end
            for bs in self.borrows.values_mut() {
                bs.retain(|b| !names.contains(&b.borrower));
            }
        }
    }

    /// Declare `name` as a new binding of the function at `at`: a name
    /// already bound in the function (a parameter, the receiver, or a
    /// local of this block or an enclosing one) is an error — one name,
    /// one binding per function. A module-level binding seen from the
    /// body is a different one: a local may take its name. `_` is a
    /// discard, bound as often as the function likes.
    fn declare_new(&mut self, name: &str, b: Binding, at: Span) -> CResult<()> {
        if !self.top && name != "_" && !name.starts_with("__") {
            if let Some(prev) = self.bindings.get(name) {
                let earlier = match &prev.origin {
                    Origin::Global(_) => None,
                    Origin::Param(_) => Some(format!("the parameter `{}`", name)),
                    Origin::SelfParam => Some("the receiver `self`".to_string()),
                    Origin::Lambda if !self.decl_at.contains_key(name) => Some(format!("the lambda parameter `{}`", name)),
                    _ => Some(match self.decl_at.get(name) {
                        Some(sp) => format!("bound at line {}:{}", sp.line, sp.col),
                        None => "bound earlier".to_string(),
                    }),
                };
                if let Some(earlier) = earlier {
                    let msg = format!(
                        "`{}` is already bound in this function ({})\n  help: give this binding another name (`{}2`)",
                        name, earlier, name
                    );
                    return Err(err(msg, at));
                }
            }
        }
        self.decl_at.insert(name.to_string(), at);
        self.declare(name, b);
        Ok(())
    }

    fn declare(&mut self, name: &str, b: Binding) {
        if let Some(g) = self.bindings.insert(name.to_string(), b).filter(|g| matches!(g.origin, Origin::Global(_))) {
            self.hidden.insert(name.to_string(), g);
        }
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string());
        }
    }

    // ----- borrow tracking -----

    /// The live borrows of a binding's value (stored + call-scoped).
    fn live_borrows_of(&self, owner: &str) -> Vec<BorrowKind> {
        self.live_borrows_at(owner, &[])
    }

    /// The live borrows of a place of a binding's value: its stored
    /// borrows (of the whole value) and the call-scoped borrows of a
    /// place that overlaps `path` (one a prefix of the other: `s.a` and
    /// `s.a.x`, `s` and anything; `s.a` and `s.b` are apart).
    fn live_borrows_at(&self, owner: &str, path: &[String]) -> Vec<BorrowKind> {
        let mut out: Vec<BorrowKind> = self
            .borrows
            .get(owner)
            .map(|bs| bs.iter().map(|b| b.kind).collect())
            .unwrap_or_default();
        for (o, p, kind) in &self.call_borrows {
            if o == owner && p.iter().zip(path.iter()).all(|(x, y)| x == y) {
                out.push(*kind);
            }
        }
        out
    }

    /// Creating a shared borrow: no live mutable borrow of the owner.
    fn check_borrow_shared(&self, owner: &str, span: Span) -> CResult<()> {
        self.check_borrow_shared_at(owner, &[], span)
    }

    fn check_borrow_shared_at(&self, owner: &str, path: &[String], span: Span) -> CResult<()> {
        if self.live_borrows_at(owner, path).contains(&BorrowKind::Mut) {
            return Err(err(
                format!("cannot borrow `{}`: it is mutably borrowed", place_name(owner, path)),
                span,
            ));
        }
        Ok(())
    }

    /// Creating a mutable borrow: no live borrows at all (at most one
    /// mutable borrow; no shared borrows while it is live).
    fn check_borrow_mut(&self, owner: &str, span: Span) -> CResult<()> {
        self.check_borrow_mut_at(owner, &[], span)
    }

    fn check_borrow_mut_at(&self, owner: &str, path: &[String], span: Span) -> CResult<()> {
        if !self.live_borrows_at(owner, path).is_empty() {
            let mut by: Vec<String> = self
                .borrows
                .get(owner)
                .map(|bs| bs.iter().map(|b| borrower_text(&b.borrower)).collect())
                .unwrap_or_default();
            by.sort();
            by.dedup();
            let by = if by.is_empty() { "a call".to_string() } else { by.join(", ") };
            return Err(err(
                format!("cannot mutably borrow `{}`: it is already borrowed by {}", place_name(owner, path), by),
                span,
            ));
        }
        Ok(())
    }

    /// Mutating or moving: no live borrows of the owner.
    fn check_no_borrows(&self, owner: &str, span: Span, what: &str) -> CResult<()> {
        if !self.live_borrows_of(owner).is_empty() {
            // name the stored borrowers (a call-scoped borrow has none)
            let mut by: Vec<String> = self
                .borrows
                .get(owner)
                .map(|bs| bs.iter().map(|b| borrower_text(&b.borrower)).collect())
                .unwrap_or_default();
            by.sort();
            by.dedup();
            let by = if by.is_empty() { "a call".to_string() } else { by.join(", ") };
            return Err(err(
                format!(
                    "cannot {} `{}`: it is borrowed by {}\n  help: use the borrower before this point, or give it a clone",
                    what, owner, by
                ),
                span,
            ));
        }
        Ok(())
    }

    // ----- elided lifetimes: `-> ref T` -----

    /// The place roots a call result borrows from when the callee returns
    /// `ref T`: the receiver of a method call and every argument passed
    /// to a parameter but `own` (rule: the result may borrow from all of
    /// them). None when the callee returns an owned value.
    fn ref_call_owners(&self, value: &HirExpr) -> Option<Vec<String>> {
        match &value.kind {
            HirExprKind::Call { func, args, .. } => match &func.kind {
                HirExprKind::Name(fname) => {
                    let sig = self.c.functions.get(fname)?;
                    if !sig.returns_ref {
                        return None;
                    }
                    let mut owners = Vec::new();
                    for (arg, qual) in args.iter().zip(sig.param_quals.iter()) {
                        if !matches!(qual, ParamQual::Own) {
                            if let Some(r) = root_name(arg) {
                                owners.push(r.to_string());
                            }
                        }
                    }
                    Some(owners)
                }
                HirExprKind::Attr { value: recv, name } => {
                    let root = root_name(recv)?;
                    let t = self.c.lookup_type(root)?;
                    let sig = self.resolve_method_sig(&t, name)?;
                    if !sig.returns_ref {
                        return None;
                    }
                    let mut owners = vec![root.to_string()];
                    for (arg, qual) in args.iter().zip(sig.param_quals.iter()) {
                        if !matches!(qual, ParamQual::Own) {
                            if let Some(r) = root_name(arg) {
                                owners.push(r.to_string());
                            }
                        }
                    }
                    Some(owners)
                }
                _ => None,
            },
            // `a[i]` through a user `operator []` returning `ref T`
            HirExprKind::Index { value: recv, .. } => {
                let root = root_name(recv)?;
                let t = self.c.resolve(&self.c.lookup_type(root)?);
                if let Type::Class(cname, _) = t {
                    let sig = self
                        .c
                        .trait_impls
                        .get(&("Index".to_string(), cname))
                        .and_then(|ms| ms.get("[]"))?;
                    if sig.returns_ref {
                        return Some(vec![root.to_string()]);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Does `name` (transitively) borrow from a parameter / self?
    fn borrows_from_ref_param(&self, name: &str, depth: usize) -> bool {
        if self.ref_params.contains(name) {
            return true;
        }
        if depth > 16 {
            return false;
        }
        self.borrows.iter().any(|(owner, bs)| {
            bs.iter().any(|b| b.borrower == name) && self.borrows_from_ref_param(owner, depth + 1)
        })
    }

    /// In a `-> ref T` body: the returned expression must be a borrow
    /// of a parameter (or `self`): the parameter itself, a place
    /// inside it (`xs[0]`, `self.items[0]`), a binding that borrows one,
    /// a `ref`-returning call on them, or a conditional of such.
    fn check_ref_return(&self, e: &HirExpr) -> Result<(), String> {
        match &e.kind {
            HirExprKind::Name(x) | HirExprKind::Move { name: x } => {
                // a module-level binding outlives every call
                if self.borrows_from_ref_param(x, 0) || matches!(self.bindings.get(x), Some(Binding { origin: Origin::Global(_), .. })) {
                    Ok(())
                } else if self.bindings.contains_key(x) {
                    Err(format!(
                        "cannot return a borrow of `{}`: it does not outlive the call (a `ref` result must borrow from a parameter or `self`)",
                        x
                    ))
                } else {
                    Ok(())
                }
            }
            HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } => match root_name(value) {
                Some(root) if self.borrows_from_ref_param(root, 0) => Ok(()),
                Some(root) => Err(format!(
                    "cannot return a borrow into `{}`: it does not outlive the call (a `ref` result must borrow from a parameter or `self`)",
                    root
                )),
                None => self.check_ref_return(value),
            },
            HirExprKind::Cond { body, orelse, .. } => {
                self.check_ref_return(body)?;
                self.check_ref_return(orelse)
            }
            HirExprKind::Call { .. } => match self.ref_call_owners(e) {
                Some(owners) => {
                    for o in owners {
                        if !self.borrows_from_ref_param(&o, 0) {
                            return Err(format!(
                                "cannot return a borrow of `{}`: it does not outlive the call (a `ref` result must borrow from a parameter or `self`)",
                                o
                            ));
                        }
                    }
                    Ok(())
                }
                None => Err(
                    "the function returns `ref`, but this value is owned (a temporary) — return an owned type, or a borrow of a parameter"
                        .to_string(),
                ),
            },
            _ => Err(
                "the function returns `ref`, but this value is owned (a temporary) — return an owned type, or a borrow of a parameter"
                    .to_string(),
            ),
        }
    }

    /// End stored borrows whose borrower is gone or past its last use
    /// (the borrower's last use is before `pos`).
    fn end_dead_borrows(&mut self, pos: usize) {
        for bs in self.borrows.values_mut() {
            bs.retain(|b| {
                self.bindings.contains_key(&b.borrower)
                    && self
                        .last_use
                        .get(&b.borrower)
                        .map_or(false, |s| s.start >= pos)
            });
        }
    }

    /// Record a stored shared borrow: `borrower` borrows `owner`.
    fn add_borrow(&mut self, owner: &str, borrower: &str, kind: BorrowKind) {
        self.borrows
            .entry(owner.to_string())
            .or_default()
            .push(Borrow { borrower: borrower.to_string(), kind });
    }

    /// A borrower's old borrows end when it is rebound.
    fn clear_borrows_of(&mut self, borrower: &str) {
        for bs in self.borrows.values_mut() {
            bs.retain(|b| b.borrower != borrower);
        }
    }

    /// Merge the state after a branch/loop body into the pre-branch
    /// snapshot: a binding is moved if moved on any path; a shared borrow
    /// on any path makes it shared (conservative).
    fn merge_snapshot(&mut self, snapshot: HashMap<String, Binding>) {
        let mut merged = snapshot;
        for (name, after) in &self.bindings {
            if let Some(before) = merged.get_mut(name) {
                if after.moved {
                    before.moved = true;
                }
                if after.borrow == BorrowKind::Shared {
                    before.borrow = BorrowKind::Shared;
                }
            }
        }
        self.bindings = merged;
    }

    /// Check one arm of an `if` from the state before it: the state it
    /// ends in, or None when it does not go on past the `if`.
    fn check_arm(&mut self, stmts: &[HirStmt], before: &HashMap<String, Binding>) -> CResult<Option<HashMap<String, Binding>>> {
        self.bindings = before.clone();
        self.push_scope();
        let result = self.check_stmts(stmts);
        self.pop_scope();
        result?;
        Ok(if never_go_on(self.c, stmts) { None } else { Some(self.bindings.clone()) })
    }

    /// Check a branch/loop body (its own scope; outer state merged after).
    fn check_branch(&mut self, stmts: &[HirStmt]) -> CResult<()> {
        let snapshot = self.bindings.clone();
        self.push_scope();
        let result = self.check_stmts(stmts);
        self.pop_scope();
        self.merge_snapshot(snapshot);
        result
    }

    fn use_binding(&self, name: &str, span: Span) -> CResult<()> {
        self.use_place(name, &[], span)
    }

    /// Reading a place of a binding's value (`s.a`; the whole value for
    /// an empty path).
    fn use_place(&self, name: &str, path: &[String], span: Span) -> CResult<()> {
        if let Some(b) = self.bindings.get(name) {
            if b.moved {
                return Err(err(
                    format!(
                        "use of moved value `{}`\n  help: clone it if you need it again (`{}.clone()`)",
                        name, name
                    ),
                    span,
                ));
            }
            // reading while mutably borrowed is an error
            if self.live_borrows_at(name, path).contains(&BorrowKind::Mut) {
                return Err(err(
                    format!("cannot use `{}`: it is mutably borrowed", place_name(name, path)),
                    span,
                ));
            }
        }
        Ok(())
    }

    fn move_binding(&mut self, name: &str, span: Span) -> CResult<()> {
        let Some(b) = self.bindings.get(name) else { return Ok(()) };
        // the module owns its binding for the whole run: a function
        // cannot take it (the next call would find it gone)
        if let Origin::Global(g) = &b.origin {
            let (at, _) = global_fix(name, g, span.file);
            return Err(err(
                format!("cannot move module-level binding `{0}`{1}: it belongs to the module\n  help: use `{0}.clone()` for a copy", name, at),
                span,
            ));
        }
        if b.moved {
            return Err(err(
                format!(
                    "use of moved value `{}`\n  help: clone it if you need it again (`{}.clone()`)",
                    name, name
                ),
                span,
            ));
        }
        if b.borrow != BorrowKind::Owned {
            let kind = match b.borrow {
                BorrowKind::Shared => "shared",
                BorrowKind::Mut => "mutable",
                BorrowKind::Owned => unreachable!(),
            };
            return Err(err(
                format!("cannot move `{}`: it is a {} borrow", name, kind),
                span,
            ));
        }
        // moving a value while it is borrowed is an error
        self.check_no_borrows(name, span, "move")?;
        let mut b = b.clone();
        b.moved = true;
        self.bindings.insert(name.to_string(), b);
        Ok(())
    }

    /// `move_binding` for a name its use moves without `move` (a store,
    /// an `own` parameter or receiver): a local's use is recorded, and
    /// the MIR hands the value over there as `move x` does. (A
    /// module-level binding at the top level is not recorded: what a
    /// move of one does there is not settled, and the compiled modes do
    /// not lower `move` of a global.)
    ///
    /// The runtime's core library (runtime/core/*.pat: the containers'
    /// primitives, inlined at their call sites) keeps its own lowering:
    /// it holds its references by a convention of its own, and what it
    /// stores goes before the call returns either way.
    fn move_named(&mut self, name: &str, e: &HirExpr, span: Span) -> CResult<()> {
        let core = crate::codegen::library_index_of_file(span.file).is_some_and(|i| crate::codegen::RUNTIME_LIBRARY[i].0.starts_with("runtime/core/"));
        let local = self.bindings.contains_key(name) && !self.top && !core;
        self.move_binding(name, span)?;
        if local {
            self.c.expr_types.note_move(e);
        }
        Ok(())
    }

    /// Check that a binding can be mutated in place (`x.append(...)`,
    /// `x.field = ...`): it must own its value and be a `var` binding,
    /// or be a mutable borrow (`var self` / `var T` param).
    /// Whether `var name = name` makes an owned copy (the binding owns
    /// its value or the value is `Copy`).
    fn owned_copy(&self, name: &str, b: &Binding) -> bool {
        b.borrow == BorrowKind::Owned || self.c.lookup_type(name).is_some_and(|t| self.c.type_satisfies_bound(&t, "Copy"))
    }

    /// `e` names an immutable module-level binding of a non-`Copy` type:
    /// its name.
    fn global_name<'e>(&self, e: &'e HirExpr) -> Option<&'e str> {
        match &e.kind {
            HirExprKind::Name(x) if matches!(self.bindings.get(x), Some(Binding { origin: Origin::Global(_), .. })) && !self.is_copy(e) => Some(x),
            _ => None,
        }
    }

    /// A lambda's result that is a module-level binding it captures (an
    /// immutable one seen from a function, or any read at the top
    /// level; not one of its `params`), of a non-`Copy` type, or a
    /// branch of a conditional that is one: its name.
    fn returned_module_binding<'e>(&self, e: &'e HirExpr, params: &[String]) -> Option<&'e str> {
        match &e.kind {
            HirExprKind::Cond { body, orelse, .. } => self.returned_module_binding(body, params).or_else(|| self.returned_module_binding(orelse, params)),
            HirExprKind::Block { value, .. } => self.returned_module_binding(value, params),
            HirExprKind::Name(x) if !params.contains(x) && !self.is_copy(e) => {
                let module_level = match self.bindings.get(x) {
                    Some(Binding { origin: Origin::Global(_), .. }) => true,
                    Some(_) => self.top && self.scopes.first().is_some_and(|sc| sc.contains(x)),
                    None => false,
                };
                module_level.then_some(x.as_str())
            }
            _ => None,
        }
    }

    /// A returned value that is an immutable module-level binding of a
    /// non-`Copy` type, or a branch of a conditional that is one: its
    /// name.
    fn returned_global<'e>(&self, e: &'e HirExpr) -> Option<&'e str> {
        match &e.kind {
            HirExprKind::Cond { body, orelse, .. } => self.returned_global(body).or_else(|| self.returned_global(orelse)),
            HirExprKind::Block { value, .. } => self.returned_global(value),
            _ => self.global_name(e),
        }
    }

    fn check_mutate(&self, name: &str, span: Span, what_imm: &str, what_shared: &str) -> CResult<()> {
        let Some(b) = self.bindings.get(name) else { return Ok(()) };
        if b.moved {
            return Err(err(
                format!(
                    "use of moved value `{}`\n  help: clone it if you need it again (`{}.clone()`)",
                    name, name
                ),
                span,
            ));
        }
        let can = (b.borrow == BorrowKind::Owned && b.mutable) || b.borrow == BorrowKind::Mut;
        if !can {
            let (at, mut help) = immutable_fix(name, b, self.owned_copy(name, b), span.file);
            // what changes in place is not `Copy`: a pattern's binding
            // that owns its value hands it over
            if matches!(b.origin, Origin::Pattern) && b.borrow == BorrowKind::Owned {
                help = format!("take it into a local of another name: `var {}2 = move {}`", name, name);
            }
            if b.borrow == BorrowKind::Shared {
                // a parameter, `self` or a pattern's binding: the fix is
                // the signature or a local copy
                if !matches!(b.origin, Origin::Let(_) | Origin::For(..)) {
                    return Err(err(format!("cannot {} `{}`{}\n  help: {}", what_shared, name, at, help), span));
                }
                // a loop variable's field, element or value: changed where
                // the container holds it (`for var` lets the variable's
                // own methods change it: check_mutate_place)
                if let Origin::For(_, Some((_, Some(place)))) = &b.origin {
                    help = format!("change the element where it is: `{}[i]` in a loop `for i in range(len({}))`", place, place);
                    return Err(err(format!("cannot {} `{}`{}\n  help: {}", what_shared, name, at, help), span));
                }
                return Err(err(
                    format!(
                        "cannot {} `{}`{}\n  help: clone it (`{}.clone()`) or bind an owned value with `var`",
                        what_shared, name, at, name
                    ),
                    span,
                ));
            }
            return Err(err(format!("cannot {} `{}`{}\n  help: {}", what_imm, name, at, help), span));
        }
        Ok(())
    }

    /// The borrow kind of a binding's new value, from the assigned expr
    /// (spec/ownership.md §2: `x = y` copies if `y: Copy`, else borrows).
    /// Field/index access yields an owned value (the element/field is
    /// copied out, as the interpreter does).
    fn borrow_kind_of_value(&self, value: &HirExpr) -> BorrowKind {
        match &value.kind {
            HirExprKind::Move { .. } => BorrowKind::Owned,
            // the name's type where it is read (a block's local is out of
            // the checker's scopes by now), else its binding's
            // a unit enum variant (`None`, `Empty`): a constructed value,
            // owned
            HirExprKind::Name(y) if !self.bindings.contains_key(y) && (y == "None" || self.c.enums.values().any(|e| e.variants.iter().any(|v| &v.name == y))) => BorrowKind::Owned,
            HirExprKind::Name(y) => match self.c.expr_types.get(value).map(|t| self.c.resolve_deep(t)).or_else(|| self.c.lookup_type(y)) {
                Some(t) if self.c.type_satisfies_bound(&t, "Copy") => BorrowKind::Owned,
                _ => BorrowKind::Shared,
            },
            // a call to a `-> ref T` function/method (or `a[i]` through a
            // `ref`-returning `operator []`): a shared borrow of the
            // receiver and the arguments but `own`
            _ if self.ref_call_owners(value).is_some() => BorrowKind::Shared,
            // a field or element of a non-Copy type stays its owner's: a
            // shared borrow of the root (`var x = p.items`)
            HirExprKind::Attr { .. } | HirExprKind::Index { .. } if self.place_of(value).is_some() => {
                BorrowKind::Shared
            }
            // literals, calls, constructors, comprehensions, a Copy field
            // or element (copied out): owned
            _ => BorrowKind::Owned,
        }
    }

    /// Do the elements an iterable yields copy out (`Copy`, or unknown)?
    fn yields_copy(&self, iter: &HirExpr) -> bool {
        let Some(t) = self.c.expr_types.get(iter) else { return true };
        let t = unwrap_qualifier(&self.c.resolve_deep(t));
        let elem = match &t {
            Type::List(e) | Type::Set(e) => (**e).clone(),
            Type::Dict(k, _) => (**k).clone(),
            Type::Class(n, args) if n == "Iterable" => args.first().cloned().unwrap_or(Type::Any),
            _ => return true,
        };
        matches!(elem, Type::Any | Type::Var(_)) || self.c.type_satisfies_bound(&elem, "Copy")
    }

    /// Close a loop's pass (its scope and its jumps are the innermost):
    /// what a `continue` leaves reaches the next pass, as the end of the
    /// body does, and is checked with it; what a `break` leaves reaches
    /// the code after the loop, as the loop's normal end does.
    fn end_loop_pass(&mut self, snapshot: &HashMap<String, Binding>, span: Span, result: CResult<()>) -> CResult<()> {
        let jumps = self.jumps.pop().unwrap_or_default();
        for c in &jumps.continues {
            self.merge_moves(c);
        }
        let moves = self.check_loop_moves(snapshot, span);
        self.pop_scope();
        self.merge_snapshot(snapshot.clone());
        for b in &jumps.breaks {
            self.merge_moves(b);
        }
        result.and(moves)
    }

    /// A binding moved in `state` (a jump's) is moved here too.
    fn merge_moves(&mut self, state: &HashMap<String, Binding>) {
        for (name, b) in self.bindings.iter_mut() {
            if state.get(name).is_some_and(|s| s.moved) {
                b.moved = true;
            }
        }
    }

    /// A loop body that leaves a binding of the enclosing scope moved
    /// would use it again on the next iteration.
    fn check_loop_moves(&self, before: &HashMap<String, Binding>, span: Span) -> CResult<()> {
        // a binding the pass declares is a new one each pass, whatever
        // binding of the same name (a module-level one) it hides
        let own = self.scopes.last();
        for (name, b) in &self.bindings {
            if own.is_some_and(|sc| sc.contains(name)) {
                continue;
            }
            if b.moved && before.get(name).map_or(false, |o| !o.moved) {
                return Err(err(
                    format!(
                        "`{0}` is moved inside a loop: the next iteration would use it again\n  help: `{0}.clone()` for a copy, or bind a new value to `{0}` before the iteration ends",
                        name
                    ),
                    span,
                ));
            }
        }
        Ok(())
    }

    /// Is `e` a `ptr[T]`?
    fn is_ptr(&self, e: &HirExpr) -> bool {
        self.c.expr_types.get(e).is_some_and(|t| matches!(unwrap_qualifier(&self.c.resolve_deep(t)), Type::Ptr(_)))
    }

    /// Is the place `e` reached through a pointer: an element of a `ptr`
    /// (`p[i]`), or a field or element of one (`q[i].field`,
    /// `q[i].xs[j]`)?
    fn through_ptr(&self, e: &HirExpr) -> bool {
        match &e.kind {
            HirExprKind::Index { value, .. } => self.is_ptr(value) || self.through_ptr(value),
            HirExprKind::Attr { value, .. } => self.through_ptr(value),
            _ => false,
        }
    }

    /// Is `e`'s static type `Copy` (or unknown: no claim is made)?
    fn is_copy(&self, e: &HirExpr) -> bool {
        match self.c.expr_types.get(e) {
            Some(t) => {
                let t = self.c.resolve_deep(t);
                matches!(t, Type::Any | Type::Var(_)) || self.c.type_satisfies_bound(&t, "Copy")
            }
            None => true,
        }
    }

    /// Is `e` a number, a `bool` or a `char`: a value every backend
    /// passes in a register, copied out of its place when it is read?
    fn is_scalar(&self, e: &HirExpr) -> bool {
        self.c.expr_types.get(e).is_some_and(|t| {
            matches!(
                unwrap_qualifier(&self.c.resolve_deep(t)),
                Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Char
            )
        })
    }

    /// The root binding of a field or element path of a non-Copy value
    /// (`p.items`, `rows[0]`, `self.a.b`): the value belongs to it.
    fn place_of(&self, e: &HirExpr) -> Option<String> {
        if self.is_copy(e) || self.ref_call_owners(e).is_some() {
            return None;
        }
        let mut cur = e;
        loop {
            match &cur.kind {
                // a pointer's element is read as a new reference (std.ptr)
                HirExprKind::Index { value, .. } if self.is_ptr(value) => return None,
                HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } => cur = value,
                HirExprKind::Name(n) if !std::ptr::eq(cur, e) => return Some(n.clone()),
                _ => return None,
            }
        }
    }

    /// A binding a tuple assignment lowers to (`hir::lower_tuple_assign`),
    /// when its ownership differs from the single-name rule: the
    /// temporary of an element that the statement assigns again
    /// (`x, y = y, x`, `self.a, self.b = self.b, self.a`) takes the value
    /// over from its place; a target takes over the owned temporary of
    /// its element, or its element of the owned temporary of the value.
    fn unpack_take(&mut self, name: &str, value: &HirExpr) -> CResult<Option<BorrowKind>> {
        use crate::hir::{UNPACK_HANDOVER, UNPACK_TEMP};
        if self.is_copy(value) {
            return Ok(None);
        }
        let owned_temp = |s: &Self, t: &str| t.starts_with(UNPACK_TEMP) && s.bindings.get(t).map_or(false, |b| b.borrow == BorrowKind::Owned);
        if name.starts_with(UNPACK_HANDOVER) {
            return Ok(match &value.kind {
                HirExprKind::Name(y) if self.bindings.get(y).map_or(false, |b| b.borrow == BorrowKind::Owned) => Some(BorrowKind::Owned),
                HirExprKind::Attr { .. } | HirExprKind::Index { .. } if self.place_of(value).is_some() => Some(BorrowKind::Owned),
                _ => None,
            });
        }
        Ok(match &value.kind {
            HirExprKind::Name(t) if owned_temp(self, t) => {
                self.move_binding(t, value.span)?;
                Some(BorrowKind::Owned)
            }
            HirExprKind::Index { value: v, .. } if matches!(&v.kind, HirExprKind::Name(t) if owned_temp(self, t)) => Some(BorrowKind::Owned),
            _ => None,
        })
    }

    /// A value about to be stored in an owned slot (a constructor or
    /// variant argument, a container element, `append`/`add`/`set`,
    /// `l[i] = v`, `a.f = v`, a returned value) must be owned: fresh (a
    /// call, a literal, an operator), `Copy`, or an owned local, which
    /// the store moves. A borrowed name, a field or element, or a
    /// borrowed result would be shared by two owners.
    fn check_store(&mut self, e: &HirExpr, slot: &str) -> CResult<()> {
        match &e.kind {
            HirExprKind::Cond { body, orelse, .. } => {
                self.check_store(body, slot)?;
                return self.check_store(orelse, slot);
            }
            HirExprKind::Block { value, .. } => return self.check_store(value, slot),
            _ => {}
        }
        if self.is_copy(e) {
            return Ok(());
        }
        if let Some(x) = self.global_name(e) {
            return Err(err(
                format!("storing module-level binding `{0}` in {1} would share it\n  help: write `{0}.clone()` for a copy", x, slot),
                e.span,
            ));
        }
        match &e.kind {
            // an owned local is handed over: the store moves it (a later
            // use is a use of a moved value)
            HirExprKind::Name(x)
                if self.bindings.get(x).map_or(false, |b| b.borrow == BorrowKind::Owned) =>
            {
                self.move_named(x, e, e.span)
            }
            // a tuple assignment's element that is a borrow (its
            // temporary's span is the element's)
            HirExprKind::Name(x) if x.starts_with(crate::hir::UNPACK_TEMP) => Err(err(
                format!("storing this element in {} would share it\n  help: write `move x` to hand a local over, or `.clone()` for a copy", slot),
                e.span,
            )),
            HirExprKind::Name(x) if self.bindings.contains_key(x) => Err(err(
                format!(
                    "storing `{0}` in {1} would share it\n  help: write `move {0}` to hand it over, or `{0}.clone()` for a copy",
                    x, slot
                ),
                e.span,
            )),
            // an element of a tuple assignment's owned value: taken out
            HirExprKind::Index { value: v, .. }
                if matches!(&v.kind, HirExprKind::Name(t) if t.starts_with(crate::hir::UNPACK_TEMP)
                    && self.bindings.get(t).map_or(false, |b| b.borrow == BorrowKind::Owned)) =>
            {
                Ok(())
            }
            HirExprKind::Attr { .. } | HirExprKind::Index { .. } => match self.place_of(e) {
                Some(root) if root.starts_with(crate::hir::UNPACK_TEMP) => Err(err(
                    format!("storing a part of this tuple assignment's value in {} would share it\n  help: write `.clone()` for a copy", slot),
                    e.span,
                )),
                Some(root) => Err(err(
                    format!(
                        "storing a part of `{0}` in {1} would share it\n  help: write `.clone()` for a copy",
                        root, slot
                    ),
                    e.span,
                )),
                None => Ok(()),
            },
            _ => match self.ref_call_owners(e) {
                Some(_) => Err(err(
                    format!("storing a borrowed result in {} would share it\n  help: write `.clone()` for a copy", slot),
                    e.span,
                )),
                None => Ok(()),
            },
        }
    }

    fn check_stmts(&mut self, stmts: &[HirStmt]) -> CResult<()> {
        for (i, s) in stmts.iter().enumerate() {
            self.check_stmt(s)?;
            // A stored borrow ends at the borrower's last use: after this
            // statement, the current position is the next statement's
            // start (a statement's own span only covers its first token).
            let pos = stmts.get(i + 1).map(|n| n.span.start).unwrap_or(usize::MAX);
            self.end_dead_borrows(pos);
        }
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &HirStmt) -> CResult<()> {
        match &stmt.kind {
            HirStmtKind::Binding { mutable, name, value, .. } => {
                self.check_expr(value)?;
                let unpacked = self.unpack_take(name, value)?;
                let borrow = match &unpacked {
                    Some(b) => *b,
                    None => self.borrow_kind_of_value(value),
                };
                // a stored shared borrow: `x = y` where `y` is not `Copy`,
                // or `x = f(y, z)` where `f` returns `ref T` (x borrows
                // every argument but `own` and the receiver)
                let stored_borrow_owners: Vec<String> = match (&value.kind, borrow) {
                    _ if unpacked.is_some() => vec![],
                    (HirExprKind::Name(y), BorrowKind::Shared) => vec![y.clone()],
                    (HirExprKind::Attr { .. } | HirExprKind::Index { .. }, BorrowKind::Shared)
                        if self.place_of(value).is_some() =>
                    {
                        self.place_of(value).into_iter().collect()
                    }
                    (_, BorrowKind::Shared) => self.ref_call_owners(value).unwrap_or_default(),
                    _ => vec![],
                };
                if *mutable {
                    // `var x = ...` declares a new mutable binding
                    self.clear_borrows_of(name);
                    self.declare_new(name, Binding { mutable: true, borrow, moved: false, origin: Origin::Let(stmt.span.line) }, stmt.span)?;
                } else if let Some(b) = self.bindings.get(name).filter(|b| !matches!(b.origin, Origin::Global(_))).cloned() {
                    // `x = ...` rebinds an existing binding; a `var`
                    // parameter's assignment writes the caller's place
                    // (spec/ownership.md §4); a parameter without `var` is
                    // immutable, as a plain binding is (§2)
                    if !b.mutable && b.borrow != BorrowKind::Mut {
                        let (at, help) = immutable_fix(name, &b, self.owned_copy(name, &b), stmt.span.file);
                        return Err(err(
                            format!("cannot assign to immutable binding `{}`{}\n  help: {}", name, at, help),
                            stmt.span,
                        ));
                    }
                    // the caller's place takes the value: a store
                    if b.borrow == BorrowKind::Mut {
                        self.check_store(value, &format!("the caller's `{}`", name))?;
                    }
                    self.clear_borrows_of(name);
                    let mut b = b;
                    if b.borrow != BorrowKind::Mut {
                        b.borrow = borrow;
                    }
                    b.moved = false;
                    self.bindings.insert(name.clone(), b);
                } else {
                    // `for i, x in enumerate(xs)` binds `i` from its counter
                    // (hir's desugaring): a loop variable
                    let origin = match &value.kind {
                        HirExprKind::Name(c) if c.starts_with("__enum") => Origin::For(stmt.span.line, None),
                        _ => Origin::Let(stmt.span.line),
                    };
                    self.declare_new(name, Binding { mutable: false, borrow, moved: false, origin }, stmt.span)?;
                }
                for owner in &stored_borrow_owners {
                    if owner == name {
                        continue;
                    }
                    self.check_borrow_shared(owner, value.span)?;
                    self.add_borrow(owner, name, BorrowKind::Shared);
                }
                // a lambda captures shared borrows of the enclosing
                // bindings it reads (spec/ownership.md §7): record them
                // with the new binding as the borrower, so moving or
                // mutating a captured name while the closure is live is
                // rejected. A `move lambda` takes them by move instead:
                // its captured bindings were moved at the lambda
                // expression itself (the Lambda case of check_expr)
                let mut captures: Vec<String> = Vec::new();
                for_each_lambda(value, &mut |params, body, move_| {
                    if move_ {
                        return;
                    }
                    captures.extend(lambda_captures(body, params, &|n| {
                        self.bindings.contains_key(n)
                    }));
                });
                for cap in captures {
                    self.check_borrow_shared(&cap, value.span)?;
                    self.add_borrow(&cap, name, BorrowKind::Shared);
                }
                // a task shares the non-Copy values its work reads until
                // it is joined: `t = spawn f(xs)` (or a container of
                // tasks) borrows xs while t lives
                for owner in self.spawn_shared_owners(value, name) {
                    self.check_borrow_shared(&owner, value.span)?;
                    self.add_borrow(&owner, name, BorrowKind::Shared);
                }
                Ok(())
            }
            HirStmtKind::Assign { target, value } => {
                self.check_expr(value)?;
                // (an ndarray's element or block written copies the
                // elements: nothing is stored, a view of another array
                // included)
                let into_array = matches!(&target.kind, HirExprKind::Index { value: arr, .. }
                    if matches!(self.c.expr_types.get(arr).map(|t| unwrap_qualifier(&self.c.resolve_deep(t))), Some(Type::Array(..))));
                if matches!(target.kind, HirExprKind::Attr { .. } | HirExprKind::Index { .. }) && !into_array {
                    self.check_store(value, "a field or element")?;
                }
                // a store through a pointer changes memory, not the binding
                // (`p[i] = v`, `q[i].field = v`)
                let through_ptr = self.through_ptr(target);
                if let Some(root) = root_name(target).filter(|_| !through_ptr) {
                    // a task stored in a field or element: its owner holds
                    // the task's borrows
                    for owner in self.spawn_shared_owners(value, root) {
                        self.check_borrow_shared(&owner, value.span)?;
                        self.add_borrow(&owner, root, BorrowKind::Shared);
                    }
                    // a @kernel writes the GpuBuffer parameters it
                    // declares `var` through indexing (their storage binding
                    // is read_write), its Workgroup arrays freely
                    let gpu_buf = self.in_kernel
                        && matches!(&target.kind, HirExprKind::Index { value, .. } if self.is_gpu_buffer(value));
                    if let (true, HirExprKind::Index { value: buf, .. }) = (gpu_buf, &target.kind) {
                        self.check_kernel_buffer_write(buf, target.span)?;
                    } else {
                        match &target.kind {
                            HirExprKind::Name(_) => self.check_mutate(root, target.span, "assign to immutable binding", "assign to")?,
                            HirExprKind::Attr { .. } => self.check_mutate(
                                root,
                                target.span,
                                "assign to field of immutable binding",
                                "assign to field of a shared borrow of",
                            )?,
                            _ => self.check_mutate(
                                root,
                                target.span,
                                "index-assign to immutable binding",
                                "index-assign to a shared borrow of",
                            )?,
                        }
                    }
                    self.check_no_borrows(root, target.span, "mutate")?;
                }
                self.check_expr(target)
            }
            HirStmtKind::AugAssign { target, value, .. } => {
                self.check_expr(value)?;
                // a store through a pointer changes memory, not the
                // binding (`p[i] += v` as `p[i] = v`, `q[i].field += v`)
                let through_ptr = self.through_ptr(target);
                if let Some(root) = root_name(target).filter(|_| !through_ptr) {
                    // a @kernel writes the GpuBuffer parameters it
                    // declares `var` through indexing, `buf[i] += x` as
                    // `buf[i] = x` (their storage binding is read_write),
                    // its Workgroup arrays freely
                    let gpu_buf = self.in_kernel
                        && matches!(&target.kind, HirExprKind::Index { value, .. } if self.is_gpu_buffer(value));
                    if let (true, HirExprKind::Index { value: buf, .. }) = (gpu_buf, &target.kind) {
                        self.check_kernel_buffer_write(buf, target.span)?;
                    } else {
                        self.check_mutate(
                            root,
                            target.span,
                            "mutate immutable binding",
                            "mutate through a shared borrow of",
                        )?;
                    }
                    self.check_no_borrows(root, target.span, "mutate")?;
                }
                self.check_expr(target)
            }
            HirStmtKind::Del { name } => {
                if let Some(Binding { origin: Origin::Global(g), .. }) = self.bindings.get(name) {
                    let (at, _) = global_fix(name, g, stmt.span.file);
                    return Err(err(format!("cannot delete module-level binding `{}`{}: it belongs to the module", name, at), stmt.span));
                }
                // `del x` drops the value early; the binding becomes unusable
                self.move_binding(name, stmt.span)
            }
            HirStmtKind::Expr { expr } => {
                // a generator's item is its consumer's, as a result is
                if let Some(x) = crate::hir::yield_value(stmt).and_then(|v| self.returned_global(v)) {
                    return Err(err(
                        format!("cannot yield module-level binding `{0}`: it belongs to the module\n  help: yield `{0}.clone()`", x),
                        stmt.span,
                    ));
                }
                self.check_expr(expr)
            }
            HirStmtKind::Assert { test, msg } => {
                self.check_expr(test)?;
                if let Some(m) = msg {
                    self.check_expr(m)?;
                }
                Ok(())
            }
            HirStmtKind::Return { value } => {
                if let Some(e) = value {
                    if self.returns_ref {
                        // `-> ref T`: the result borrows from the `ref`
                        // parameters / self — the value must be one of
                        // them or a borrow of one (elided lifetimes)
                        if let Err(msg) = self.check_ref_return(e) {
                            return Err(err(msg, stmt.span));
                        }
                    } else if let Some(x) = self.returned_global(e) {
                        // the module keeps its binding: the caller would
                        // own it too
                        return Err(err(
                            format!(
                                "cannot return module-level binding `{0}`: it belongs to the module\n  help: return `{0}.clone()`, or declare the function `-> ref T`",
                                x
                            ),
                            e.span,
                        ));
                    } else if let HirExprKind::Attr { .. } | HirExprKind::Index { .. } = &e.kind {
                        // an owned return of a part of a value: a copy
                        self.check_store(e, "the result")?;
                    } else if let HirExprKind::Name(x) = &e.kind {
                        // an owned return: returning a shared borrow is an
                        // error (spec/ownership.md §4)
                        if let Some(b) = self.bindings.get(x) {
                            if b.borrow == BorrowKind::Shared && !self.is_copy(e) {
                                return Err(err(
                                    format!(
                                        "cannot return `{}`: it is a shared borrow\n  help: return `move {0}` or `{0}.clone()`, or declare the function `-> ref T`",
                                        x
                                    ),
                                    stmt.span,
                                ));
                            }
                        }
                    }
                    self.check_expr(e)?;
                }
                Ok(())
            }
            HirStmtKind::Raise { value } => self.check_expr(value),
            HirStmtKind::If { cond, body, elifs, orelse } => {
                // each branch starts from the state before the `if`; after
                // it, a binding is moved if a branch that goes on (one
                // not ending in a return, raise, panic, break or
                // continue) moved it
                self.check_expr(cond)?;
                let before = self.bindings.clone();
                let mut ends = Vec::new();
                ends.push(self.check_arm(body, &before)?);
                for (c, b) in elifs {
                    self.bindings = before.clone();
                    self.check_expr(c)?;
                    ends.push(self.check_arm(b, &before)?);
                }
                match orelse {
                    Some(b) => ends.push(self.check_arm(b, &before)?),
                    None => ends.push(Some(before.clone())),
                }
                self.bindings = before;
                for end in ends.into_iter().flatten() {
                    let snapshot = std::mem::replace(&mut self.bindings, end);
                    self.merge_snapshot(snapshot);
                }
                Ok(())
            }
            HirStmtKind::While { cond, body } => {
                self.check_expr(cond)?;
                let snapshot = self.bindings.clone();
                self.push_scope();
                self.jumps.push(LoopJumps::default());
                let result = self.check_stmts(body);
                self.end_loop_pass(&snapshot, stmt.span, result)
            }
            HirStmtKind::For { targets, mutable, iter, body } => {
                self.check_expr(iter)?;
                // an iterator held by a name: each pass advances it
                // (`next(var self)`)
                if let HirExprKind::Name(x) = &iter.kind {
                    let advances = self.c.lookup_type(x).and_then(|t| self.resolve_method_sig(&t, "next")).is_some_and(|sig| matches!(sig.receiver, ReceiverKind::Mut));
                    if advances {
                        self.check_mutate(x, iter.span, "iterate (each pass advances it) immutable binding", "iterate (each pass advances it) a shared borrow of")?;
                    }
                }
                let snapshot = self.bindings.clone();
                self.push_scope();
                // the loop variable holds a copy of a `Copy` element; over
                // `move xs` it owns each element (the loop took the list);
                // else it borrows the element (it stays in the iterable)
                let owned = self.yields_copy(iter) || matches!(iter.kind, HirExprKind::Move { .. });
                let borrow = if owned { BorrowKind::Owned } else { BorrowKind::Shared };
                let head = loop_head(targets, iter, body);
                for t in targets {
                    // `for var i in ...`: the loop variable is mutable in
                    // the body; otherwise it is an immutable binding
                    self.declare_new(t, Binding { mutable: *mutable, borrow, moved: false, origin: Origin::For(stmt.span.line, head.clone()) }, stmt.span)?;
                }
                self.jumps.push(LoopJumps::default());
                let result = self.check_stmts(body);
                self.end_loop_pass(&snapshot, stmt.span, result)
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                self.check_branch(body)?;
                for h in handlers {
                    let snapshot = self.bindings.clone();
                    self.push_scope();
                    if let Some(n) = &h.name {
                        self.declare_new(n, Binding { mutable: false, borrow: BorrowKind::Owned, moved: false, origin: Origin::Handler }, stmt.span)?;
                    }
                    let result = self.check_stmts(&h.body);
                    self.pop_scope();
                    self.merge_snapshot(snapshot);
                    result?;
                }
                if let Some(b) = orelse {
                    self.check_branch(b)?;
                }
                if let Some(b) = finally {
                    self.check_branch(b)?;
                }
                Ok(())
            }
            HirStmtKind::Match { expr, cases, .. } => {
                // the bindings own what they bind when the subject is
                // owned by the match (`match move p`, a call's result),
                // else they borrow it
                let is_place = |s: &Self, e: &HirExpr| {
                    matches!(e.kind, HirExprKind::Name(_) | HirExprKind::Attr { .. } | HirExprKind::Index { .. })
                        || s.ref_call_owners(e).is_some()
                };
                let owned = match &expr.kind {
                    // a tuple written as the subject is the match's own: it
                    // is matched, never stored, so its elements are read
                    // where they are (`match (a, b):` on two parameters)
                    HirExprKind::Tuple(elems) => {
                        for e in elems {
                            self.check_expr(e)?;
                        }
                        !elems.iter().any(|e| is_place(self, e))
                    }
                    _ => {
                        self.check_expr(expr)?;
                        !is_place(self, expr)
                    }
                };
                let borrow = if owned { BorrowKind::Owned } else { BorrowKind::Shared };
                // each arm starts from the state before the `match` (with
                // what the guards before it moved: a guard that fails
                // passes on to the next arm); after it, a binding is moved
                // if an arm that goes on moved it, as after an `if`
                let mut start = self.bindings.clone();
                let mut ends = Vec::new();
                for case in cases {
                    self.bindings = start.clone();
                    self.push_scope();
                    self.declare_pattern_bindings(&case.pattern, borrow, stmt.span)?;
                    let after_guard = match &case.guard {
                        Some(g) => {
                            self.check_expr(g)?;
                            Some(self.bindings.clone())
                        }
                        None => None,
                    };
                    let result = self.check_stmts(&case.body);
                    self.pop_scope();
                    result?;
                    if !never_go_on(self.c, &case.body) {
                        ends.push(self.bindings.clone());
                    }
                    if let Some(g) = after_guard {
                        self.bindings = g;
                        self.merge_snapshot(start);
                        start = self.bindings.clone();
                    }
                }
                self.bindings = start;
                for end in ends {
                    let snapshot = std::mem::replace(&mut self.bindings, end);
                    self.merge_snapshot(snapshot);
                }
                Ok(())
            }
            HirStmtKind::Block { stmts, .. } => self.check_branch(stmts),
            // a block of its own, as the type checker scopes it
            HirStmtKind::Unsafe { body } => self.check_branch(body),
            HirStmtKind::Break => {
                if let Some(j) = self.jumps.last_mut() {
                    j.breaks.push(self.bindings.clone());
                }
                Ok(())
            }
            HirStmtKind::Continue => {
                if let Some(j) = self.jumps.last_mut() {
                    j.continues.push(self.bindings.clone());
                }
                Ok(())
            }
            HirStmtKind::Pass
            | HirStmtKind::Panic { .. }
            | HirStmtKind::Import { .. }
            | HirStmtKind::ImportFrom { .. } => Ok(()),
            HirStmtKind::FuncDef(_)
            | HirStmtKind::ClassDef(_)
            | HirStmtKind::EnumDef(_)
            | HirStmtKind::TraitDef(_)
            | HirStmtKind::Extern { .. }
            | HirStmtKind::OperatorDef { .. } => Ok(()),
        }
    }

    fn declare_pattern_bindings(&mut self, pat: &HirPattern, borrow: BorrowKind, at: Span) -> CResult<()> {
        match pat {
            HirPattern::Binding(name) => {
                self.declare_new(name, Binding { mutable: false, borrow, moved: false, origin: Origin::Pattern }, at)?;
            }
            HirPattern::Variant { sub, .. } => {
                for p in sub {
                    self.declare_pattern_bindings(p, borrow, at)?;
                }
            }
            HirPattern::Tuple(subs) => {
                for p in subs {
                    self.declare_pattern_bindings(p, borrow, at)?;
                }
            }
            HirPattern::Literal(_) | HirPattern::Wildcard => {}
        }
        Ok(())
    }

    fn check_expr(&mut self, expr: &HirExpr) -> CResult<()> {
        match &expr.kind {
            HirExprKind::Name(name) => self.use_binding(name, expr.span),
            HirExprKind::Move { name } => self.move_binding(name, expr.span),
            HirExprKind::Call { .. } => self.check_call(expr),
            // a field path reads its own place: a call borrowing another
            // field of the binding is no conflict
            HirExprKind::Attr { value, .. } => match field_path(expr) {
                Some((root, path)) => self.use_place(root, &path, expr.span),
                None => self.check_expr(value),
            },
            HirExprKind::Index { value, index } => {
                self.check_expr(value)?;
                self.check_expr(index)
            }
            HirExprKind::Slice { value, lower, upper } => {
                self.check_expr(value)?;
                if let Some(l) = lower {
                    self.check_expr(l)?;
                }
                if let Some(u) = upper {
                    self.check_expr(u)?;
                }
                Ok(())
            }
            HirExprKind::Lambda { params, var_params, body, move_ } => {
                let snapshot = self.bindings.clone();
                self.push_scope();
                for p in params {
                    // a `var` parameter is the caller's place, as a
                    // `def`'s `var` parameter is
                    let borrow = if var_params.contains(p) { BorrowKind::Mut } else { BorrowKind::Owned };
                    self.declare_new(p, Binding { mutable: false, borrow, moved: false, origin: Origin::Lambda }, expr.span)?;
                }
                let mut result = self.check_expr(body);
                // the lambda's result is its caller's: a module-level
                // binding it returned would be shared with the module
                if let (Ok(()), Some(x)) = (&result, self.returned_module_binding(body, params)) {
                    result = Err(err(
                        format!("a lambda cannot return module-level binding `{0}`: it belongs to the module\n  help: return `{0}.clone()`", x),
                        body.span,
                    ));
                }
                // a `move lambda` captures by move: the enclosing bindings
                // its body reads are moved into the closure (a later use
                // is a use of a moved value)
                if *move_ {
                    for c in lambda_captures(body, params, &|n| snapshot.contains_key(n)) {
                        self.move_binding(&c, expr.span)?;
                    }
                }
                self.pop_scope();
                self.merge_snapshot(snapshot);
                result
            }
            HirExprKind::Cond { test, body, orelse } => {
                self.check_expr(test)?;
                self.check_expr(body)?;
                self.check_expr(orelse)
            }
            HirExprKind::TryExpr { body, fallback, .. } => {
                self.check_expr(body)?;
                self.check_expr(fallback)
            }
            HirExprKind::BinOp { l, r, .. } => {
                self.check_expr(l)?;
                self.check_expr(r)
            }
            HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => self.check_expr(e),
            HirExprKind::BoolOp { values, .. } => {
                for v in values {
                    self.check_expr(v)?;
                }
                Ok(())
            }
            HirExprKind::Compare { operands, .. } => {
                for o in operands {
                    self.check_expr(o)?;
                }
                Ok(())
            }
            HirExprKind::List(elems) | HirExprKind::Set(elems) | HirExprKind::Tuple(elems) => {
                for e in elems {
                    self.check_expr(e)?;
                    self.check_store(e, "a container")?;
                }
                Ok(())
            }
            HirExprKind::Dict(entries) => {
                for (k, v) in entries {
                    self.check_expr(k)?;
                    self.check_expr(v)?;
                    self.check_store(k, "a container")?;
                    self.check_store(v, "a container")?;
                }
                Ok(())
            }
            HirExprKind::Await { expr } | HirExprKind::Spawn { expr } => self.check_expr(expr),
            HirExprKind::Propagate { expr } | HirExprKind::Display { expr } => self.check_expr(expr),
            // produced by match desugaring (post-checker)
            HirExprKind::EnumCheck { value, .. } | HirExprKind::EnumPayload { value, .. } => {
                self.check_expr(value)
            }
            HirExprKind::ErrorIs { value, .. } => self.check_expr(value),
            // produced by MIR lambda lifting (post-checker): the captures
            // are reads of enclosing bindings
            HirExprKind::ClosureNew { captures, .. } => {
                for c in captures {
                    self.use_binding(c, expr.span)?;
                }
                Ok(())
            }
            HirExprKind::Block { stmts, value } => {
                self.check_branch(stmts)?;
                self.check_expr(value)
            }
            HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::NumLit(..)
            | HirExprKind::Str(_)
            | HirExprKind::Char(_)
            | HirExprKind::Bool(_)
            | HirExprKind::None => Ok(()),
        }
    }

    /// Check a call: apply the callee's parameter qualifiers (moves,
    /// borrows) and the receiver kind for method calls. Borrows created
    /// here are call-scoped: live during the call, removed after.
    fn check_call(&mut self, expr: &HirExpr) -> CResult<()> {
        let HirExprKind::Call { func, args, keywords } = &expr.kind else { unreachable!() };
        // `coop_store(buf, offset, stride, m)` in a @kernel writes buf
        if let (true, HirExprKind::Name(f), Some(buf)) = (self.in_kernel, &func.kind, args.first()) {
            if f == "coop_store" && !self.bindings.contains_key(f.as_str()) {
                self.check_kernel_buffer_write(buf, expr.span)?;
            }
        }
        let mark = self.call_borrows.len();
        let result = self.check_call_inner(func, args, keywords);
        self.call_borrows.truncate(mark);
        result
    }

    fn check_call_inner(
        &mut self,
        func: &HirExpr,
        args: &[HirExpr],
        keywords: &[(String, HirExpr)],
    ) -> CResult<()> {
        // calling an instance with a `Call` impl: the method `__call`
        // (its receiver kind applies: `var self` needs a `var` binding)
        if let HirExprKind::Name(x) = &func.kind {
            let callable = self.c.lookup_type(x).map_or(false, |t| match self.c.resolve(&unwrap_qualifier(&t)) {
                Type::Class(n, _) | Type::Enum(n, _) => self.c.inherent.get(&n).map_or(false, |ms| ms.contains_key("__call")),
                _ => false,
            });
            if callable {
                let method = HirExpr {
                    kind: HirExprKind::Attr { value: Box::new(func.clone()), name: "__call".into() },
                    span: func.span,
                };
                return self.check_call_inner(&method, args, keywords);
            }
        }
        // method call on a plain name receiver: `x.foo(args)`
        if let HirExprKind::Attr { value, name } = &func.kind {
            if let HirExprKind::Name(x) = &value.kind {
                let sig = self
                    .c
                    .lookup_type(x)
                    .and_then(|t| self.resolve_method_sig(&t, name));
                if let Some(sig) = sig {
                    // a builtin container's mutator (a channel's `send`)
                    // stores its arguments
                    let recv_t = self.c.lookup_type(x).map(|t| self.c.resolve(&unwrap_qualifier(&t)));
                    let stores = stores_arguments(recv_t.as_ref(), name);
                    // the arguments are evaluated before the call begins:
                    // checked first, a borrow of the receiver they take
                    // ends with them (`g.relu(g.linear(x))`) unless the
                    // call holds it (a `var` or shared parameter)
                    // (a mutator storing them too: `xs.append(xs[i])`,
                    // `d.set(k, d.get(k).unwrap() + 1)`, as Rust's
                    // two-phase borrows; what it stores is checked after)
                    if stores {
                        for a in args {
                            self.check_expr(a)?;
                        }
                    } else if !matches!(sig.receiver, ReceiverKind::Own) {
                        for i in arg_order(args, Some(&sig.param_quals)) {
                            match sig.param_quals.get(i) {
                                Some(q) => self.check_arg(&args[i], *q)?,
                                None => {
                                    self.check_expr(&args[i])?;
                                }
                            }
                        }
                        for (_, v) in keywords {
                            self.check_expr(v)?;
                        }
                    }
                    match sig.receiver {
                        ReceiverKind::Shared => {
                            self.use_binding(x, func.span)?;
                            self.check_borrow_shared(x, func.span)?;
                            self.call_borrows.push((x.clone(), vec![], BorrowKind::Shared));
                        }
                        ReceiverKind::Mut => {
                            // the call operator reads as `()`, not its method
                            let shown = if name == "__call" { "()" } else { name.as_str() };
                            self.check_mutate(
                                x,
                                func.span,
                                &format!("call mutating method `{}` on immutable binding", shown),
                                &format!("call mutating method `{}` on a shared borrow of", shown),
                            )?;
                            self.borrow_receiver_mut(x, &[], args, func.span)?;
                        }
                        ReceiverKind::Own => self.move_named(x, value, func.span)?,
                    }
                    if stores {
                        let x = x.clone();
                        for a in args {
                            self.check_store(a, &format!("`{}.{}(...)`", x, name))?;
                            self.container_takes(a, &x)?;
                        }
                        return Ok(());
                    }
                    if !matches!(sig.receiver, ReceiverKind::Own) {
                        return Ok(());
                    }
                    for (arg, qual) in args.iter().zip(sig.param_quals.iter()) {
                        self.check_arg(arg, *qual)?;
                    }
                    for arg in args.iter().skip(sig.param_quals.len()) {
                        self.check_expr(arg)?;
                    }
                    for (_, v) in keywords {
                        self.check_expr(v)?;
                    }
                    return Ok(());
                }
            }
        }
        // a builtin container's mutator on any receiver (`a[k].append(x)`,
        // `self.items.append(x)`, `self.jobs.send(x)`) stores its arguments
        if let HirExprKind::Attr { value, name } = &func.kind {
            let recv_t = self.c.expr_types.get(value).map(|t| unwrap_qualifier(&self.c.resolve_deep(t)));
            if stores_arguments(recv_t.as_ref(), name) {
                self.check_expr(func)?;
                let mutates = recv_t.as_ref().and_then(|t| self.resolve_method_sig(t, name)).is_some_and(|sig| matches!(sig.receiver, ReceiverKind::Mut));
                if mutates {
                    self.check_mutate_place(value, name, func.span)?;
                }
                let root = root_name(value).map(str::to_string);
                for a in args {
                    self.check_expr(a)?;
                    self.check_store(a, &format!("`.{}(...)`", name))?;
                    if let Some(root) = &root {
                        self.container_takes(a, root)?;
                    }
                }
                return Ok(());
            }
        }
        // plain call: `f(args)`
        self.check_expr(func)?;
        // a constructor stores its arguments
        if let HirExprKind::Name(f) = &func.kind {
            if !self.bindings.contains_key(f) {
                use super::ConstructorKind as K;
                if let Some(K::Class | K::Variant | K::Some | K::Ok | K::Err | K::Arc | K::Rc | K::Mutex | K::RwLock) =
                    self.c.constructors.get(f)
                {
                    for a in args.iter().chain(keywords.iter().map(|(_, v)| v)) {
                        self.check_expr(a)?;
                        self.check_store(a, &format!("`{}(...)`", f))?;
                    }
                    return Ok(());
                }
            }
        }
        // a method of a receiver that is not a plain name
        // (`self.l1.forward(g, x)`): its parameters' kinds by the
        // receiver's type
        let method_sig = match &func.kind {
            HirExprKind::Attr { value, name } => self
                .c
                .expr_types
                .get(value)
                .map(|t| unwrap_qualifier(&self.c.resolve_deep(t)))
                .and_then(|t| self.resolve_method_sig(&t, name)),
            _ => None,
        };
        // a function value (a local, a field, an element): its type's
        // modes, as a direct call to its `def` is checked
        let quals = match &func.kind {
            HirExprKind::Name(f) if !self.bindings.contains_key(f) => self.c.functions.get(f).map(|s| s.param_quals.clone()),
            HirExprKind::Name(_) => None,
            _ => method_sig.as_ref().map(|s| s.param_quals.clone()),
        }
        .or_else(|| fn_value_quals(self.c, func));
        for i in arg_order(args, quals.as_deref()) {
            match quals.as_ref().and_then(|q| q.get(i)) {
                Some(q) => self.check_arg(&args[i], *q)?,
                None => self.check_read_arg(&args[i])?,
            }
        }
        for (_, v) in keywords {
            self.check_read_arg(v)?;
        }
        // a `var self` method of a place (`self.inner.put(v)`) borrows
        // the place mutably once its arguments are evaluated
        if let (Some(sig), HirExprKind::Attr { value, name }) = (&method_sig, &func.kind) {
            if matches!(sig.receiver, ReceiverKind::Mut) {
                self.check_mutate_place(value, name, func.span)?;
                if let Some((root, path)) = call_place(value) {
                    if self.bindings.contains_key(root) {
                        let root = root.to_string();
                        self.borrow_receiver_mut(&root, &path, args, func.span)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// A mutating method called on a place of a binding's value (a field,
    /// an element: `self.items.append(x)`, `rows[0].append(x)`,
    /// `b.inner.put(v)`) changes the binding's value, as one called on
    /// the binding does: the binding must be one that may change. A
    /// place reached through a pointer (memory, not the binding), a
    /// call's result or a `@kernel`'s buffer is not the binding's.
    fn check_mutate_place(&self, recv: &HirExpr, method: &str, span: Span) -> CResult<()> {
        let mut cur = recv;
        let roots: Vec<String> = loop {
            match &cur.kind {
                HirExprKind::Index { value, .. } if self.is_ptr(value) || (self.in_kernel && self.is_gpu_buffer(value)) => return Ok(()),
                HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } => cur = value,
                // a name alone: a loop variable or a block's local, whose
                // type is out of the checker's scopes by now (another
                // name has its own check). `for var x in xs` changes the
                // elements in place
                HirExprKind::Name(n) => {
                    if std::ptr::eq(cur, recv) && self.bindings.get(n).is_some_and(|b| b.mutable && !b.moved && matches!(b.origin, Origin::For(..))) {
                        return Ok(());
                    }
                    if let (true, Some(Binding { borrow: BorrowKind::Shared, moved: false, origin: Origin::For(line, Some((targets, place))), .. })) =
                        (std::ptr::eq(cur, recv), self.bindings.get(n))
                    {
                        let what = if place.is_some() { "it changes the elements" } else { "it changes the loop's own copy of them" };
                        return Err(err(
                            format!(
                                "cannot call mutating method `{}` on a shared borrow of `{}` (bound at line {})\n  help: declare the loop variable with `for var {} in ...` (line {}): {}",
                                if method == "__call" { "()" } else { method },
                                n,
                                line,
                                targets,
                                line,
                                what
                            ),
                            span,
                        ));
                    }
                    break vec![n.clone()];
                }
                // a `-> ref T` result is a part of what the call borrowed
                // (`first(rows).append(x)` changes `rows`)
                HirExprKind::Call { .. } => match self.ref_call_owners(cur) {
                    Some(owners) => break owners,
                    None => return Ok(()),
                },
                _ => return Ok(()),
            }
        };
        let shown = if method == "__call" { "()" } else { method };
        for root in &roots {
            self.check_mutate(
                root,
                span,
                &format!("call mutating method `{}` on immutable binding", shown),
                &format!("call mutating method `{}` on a shared borrow of", shown),
            )?;
        }
        Ok(())
    }

    /// The mutable borrow of a `var self` method's receiver place
    /// (`x`, `self.inner`), taken once the arguments have been evaluated
    /// (two-phase borrows). An argument still borrowing a part of the
    /// receiver for the call (a non-scalar `self.nodes[i]`, a `-> ref T`
    /// result of the receiver) conflicts; the error names the argument
    /// and the fix: a clone.
    fn borrow_receiver_mut(&mut self, root: &str, path: &[String], args: &[HirExpr], span: Span) -> CResult<()> {
        if let Err(mut e) = self.check_borrow_mut_at(root, path, span) {
            let overlaps = |p: &[String]| p.iter().zip(path.iter()).all(|(a, b)| a == b);
            let culprit = args.iter().find(|a| {
                !self.is_scalar(a)
                    && (call_place(a).is_some_and(|(r, p)| r == root && overlaps(&p))
                        || self.ref_call_owners(a).is_some_and(|os| os.iter().any(|o| o == root)))
            });
            if let Some(a) = culprit {
                let recv = place_name(root, path);
                // a class without `.clone()` gets it from `@clone`
                let unclonable = self.c.expr_types.get(a).and_then(|t| {
                    let t = unwrap_qualifier(&self.c.resolve_deep(t));
                    match &t {
                        Type::Class(n, _) if !self.c.type_satisfies_bound(&t, "Clone") => Some(n.clone()),
                        _ => None,
                    }
                });
                match place_text(a) {
                    Some(t) => {
                        e.message = format!(
                            "{}\n  note: the argument `{}` borrows a part of `{}` during the call, which mutates `{}`\n  help: pass a copy: `{}.clone()`, or bind one first: `var v = {}.clone()`",
                            e.message, t, recv, recv, t, t
                        )
                    }
                    None => {
                        e.message = format!(
                            "{}\n  note: an argument borrows a part of `{}` during the call, which mutates `{}`\n  help: pass a copy of it (`.clone()`), or bind one to a local first",
                            e.message, recv, recv
                        )
                    }
                }
                if let Some(n) = unclonable {
                    e.message.push_str(&format!(" (decorate class `{}` with `@clone` to give it `.clone()`)", n));
                }
            }
            return Err(e);
        }
        self.call_borrows.push((root.to_string(), path.to_vec(), BorrowKind::Mut));
        Ok(())
    }

    /// An argument the callee reads (a builtin's such as `print`'s, a
    /// keyword): a non-`Copy` place it names stays shared for the call,
    /// so a later argument mutating it (`print(u, u.remove(7))`) is the
    /// usual borrow error, as for a parameter of a known function.
    fn check_read_arg(&mut self, arg: &HirExpr) -> CResult<()> {
        self.check_expr(arg)?;
        if self.is_copy(arg) {
            return Ok(());
        }
        if let Some((x, path)) = call_place(arg) {
            self.check_borrow_shared_at(x, &path, arg.span)?;
            self.call_borrows.push((x.to_string(), path, BorrowKind::Shared));
        }
        Ok(())
    }

    /// The bindings the tasks spawned inside `e` share (spec/ownership.md
    /// §10): for every `spawn f(args)` in `e` — the value itself, an
    /// element of a literal, a constructor's argument, a branch of a
    /// conditional — the non-`Copy` bindings its call reads, `exclude`
    /// (the binding receiving the value) apart.
    fn spawn_shared_owners(&self, e: &HirExpr, exclude: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut stack = vec![e];
        while let Some(x) = stack.pop() {
            match &x.kind {
                HirExprKind::Spawn { expr } => {
                    for n in lambda_captures(expr, &[], &|n| self.bindings.contains_key(n)) {
                        let copy = self
                            .c
                            .lookup_type(&n)
                            .is_some_and(|t| self.c.type_satisfies_bound(&self.c.resolve_deep(&t), "Copy"));
                        if n != exclude && !copy && !out.contains(&n) {
                            out.push(n);
                        }
                    }
                }
                HirExprKind::List(xs) | HirExprKind::Set(xs) | HirExprKind::Tuple(xs) => stack.extend(xs.iter()),
                HirExprKind::Call { func, args, keywords }
                    if matches!(&func.kind, HirExprKind::Name(f) if !self.bindings.contains_key(f) && self.c.constructors.contains_key(f)) =>
                {
                    stack.extend(args.iter());
                    stack.extend(keywords.iter().map(|(_, v)| v));
                }
                HirExprKind::Cond { body, orelse, .. } => {
                    stack.push(body);
                    stack.push(orelse);
                }
                _ => {}
            }
        }
        out
    }

    /// A value stored into the container rooted at `root` (`ts.append(v)`,
    /// `self.ts.append(v)`): the tasks spawned in it, and the borrows a
    /// moved task binding held, are held by the container from here on.
    fn container_takes(&mut self, value: &HirExpr, root: &str) -> CResult<()> {
        for owner in self.spawn_shared_owners(value, root) {
            self.check_borrow_shared(&owner, value.span)?;
            self.add_borrow(&owner, root, BorrowKind::Shared);
        }
        if let HirExprKind::Name(t) | HirExprKind::Move { name: t } = &value.kind {
            if t != root {
                let held: Vec<(String, BorrowKind)> = self
                    .borrows
                    .iter()
                    .flat_map(|(o, bs)| bs.iter().filter(|b| &b.borrower == t).map(move |b| (o.clone(), b.kind)))
                    .collect();
                for (owner, kind) in held {
                    self.add_borrow(&owner, root, kind);
                }
            }
        }
        Ok(())
    }

    /// Check a call argument against its parameter's qualifier.
    fn check_arg(&mut self, arg: &HirExpr, qual: ParamQual) -> CResult<()> {
        self.check_arg_place(arg, qual)?;
        // a `ref T` result passed on borrows what the call that made it
        // borrowed, for the whole call (`o.put(o.first())`)
        if !matches!(qual, ParamQual::Own) {
            for owner in self.ref_call_owners(arg).unwrap_or_default() {
                self.call_borrows.push((owner, vec![], BorrowKind::Shared));
            }
        }
        Ok(())
    }

    fn check_arg_place(&mut self, arg: &HirExpr, qual: ParamQual) -> CResult<()> {
        match qual {
            ParamQual::Own => match &arg.kind {
                // a `Copy` value is copied in (an `own T` instantiated at `int`)
                HirExprKind::Name(_) if self.is_copy(arg) => self.check_expr(arg),
                HirExprKind::Name(x) => self.move_named(x, arg, arg.span),
                HirExprKind::Move { name } => self.move_binding(name, arg.span),
                _ => self.check_expr(arg),
            },
            ParamQual::MutRef => {
                self.check_expr(arg)?;
                match call_place(arg) {
                    Some((x, path)) => {
                        self.check_mutate(
                            x,
                            arg.span,
                            "mutably borrow immutable binding",
                            "mutably borrow through a shared borrow of",
                        )?;
                        self.check_borrow_mut_at(x, &path, arg.span)?;
                        self.call_borrows.push((x.to_string(), path, BorrowKind::Mut));
                    }
                    None => {
                        return Err(err(
                            "cannot mutably borrow a temporary\n  help: bind it with `var` first".to_string(),
                            arg.span,
                        ))
                    }
                }
                Ok(())
            }
            ParamQual::Shared => {
                self.check_expr(arg)?;
                // a scalar is copied in where it stands: the call holds
                // no borrow of its place (two-phase borrows:
                // `self.fail(self.pos, msg)` reads `self.pos` before the
                // receiver's mutable borrow begins). A `str` or a boxed
                // `@copy` value is passed by its address and keeps it.
                if self.is_scalar(arg) {
                    return Ok(());
                }
                if let Some((x, path)) = call_place(arg) {
                    self.check_borrow_shared_at(x, &path, arg.span)?;
                    self.call_borrows.push((x.to_string(), path, BorrowKind::Shared));
                }
                Ok(())
            }
        }
    }

    /// Resolve a method signature for a receiver type (builtin, inherent,
    /// or trait impl).
    fn resolve_method_sig(&self, vt: &Type, name: &str) -> Option<MethodSig> {
        let vt = self.c.resolve(vt);
        if let Some(sig) = builtin_method(&vt, name) {
            return Some(sig);
        }
        // std.sync deref: a method through an Arc/Rc or a guard is a
        // method of the inner value; through a Mutex/write guard a
        // mutating method mutates the guard binding (it must be `var`),
        // through an Arc/read guard the type checker already rejected it
        if let Some((inner, mutable)) = sync_deref(&vt) {
            let mut sig = self.resolve_method_sig(&inner, name)?;
            if !mutable && matches!(sig.receiver, ReceiverKind::Mut) {
                sig.receiver = ReceiverKind::Shared;
            }
            return Some(sig);
        }
        if let Type::Class(n, _) | Type::Enum(n, _) = &vt {
            let n = n.clone();
            if let Some(sig) = self.c.inherent.get(&n).and_then(|ms| ms.get(name)) {
                return Some(sig.clone());
            }
            for ((_, t), ms) in &self.c.trait_impls {
                if *t == n {
                    if let Some(sig) = ms.get(name) {
                        return Some(sig.clone());
                    }
                }
            }
        }
        None
    }
}

/// Does `recv.name(...)` store its arguments in the receiver: a builtin
/// container's mutator, a channel's `send`?
fn stores_arguments(recv: Option<&Type>, name: &str) -> bool {
    match recv {
        Some(Type::List(_) | Type::Set(_) | Type::Dict(..)) => matches!(name, "append" | "extend" | "add" | "set" | "insert"),
        Some(Type::Class(n, _)) if n == "Channel" => name == "send",
        _ => false,
    }
}

/// What a notebook cell does to the names it reaches: the names it
/// uses, the ones it binds at its top level (a binding, an assignment,
/// a definition), and the ones whose value it changes in place or
/// consumes (`x.append(...)`, `x.f = ...`, `x[i] = ...`, a `var self`
/// or `own self` method, a `var` or `own` argument, `move x`; in a
/// function body, an assignment to a name). Names are not resolved
/// against locals: a local named like a global counts for the global
/// (more is rerun, never less).
#[derive(Debug, Default, Clone)]
pub struct CellEffects {
    pub uses: std::collections::BTreeSet<String>,
    pub bound: std::collections::BTreeSet<String>,
    pub mutated: std::collections::BTreeSet<String>,
}

/// The effects of a cell's statements, as the checker that checked them
/// knows the types of its globals (`resolve_method_sig`, the functions'
/// parameter qualifiers).
pub fn cell_effects(c: &Checker, stmts: &[HirStmt]) -> CellEffects {
    let bc = BorrowChecker {
        c,
        in_kernel: false,
        bindings: HashMap::new(),
        scopes: vec![],
        borrows: HashMap::new(),
        call_borrows: vec![],
        last_use: HashMap::new(),
        returns_ref: false,
        ref_params: HashSet::new(),
        top: false,
        decl_at: HashMap::new(),
        jumps: Vec::new(),
        hidden: HashMap::new(),
    };
    let mut uses = HashMap::new();
    collect_uses_stmts(stmts, &mut uses);
    let mut fx = CellEffects { uses: uses.into_keys().collect(), ..Default::default() };
    let mut w = EffectWalker { bc: &bc, fx: &mut fx };
    for s in stmts {
        w.stmt(s, true);
    }
    fx
}

struct EffectWalker<'a, 'b> {
    bc: &'a BorrowChecker<'b>,
    fx: &'a mut CellEffects,
}

/// The name a place expression is rooted at (`x` of `x.f[i].g`).
fn place_root(e: &HirExpr) -> Option<&str> {
    match &e.kind {
        HirExprKind::Name(n) => Some(n),
        HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } | HirExprKind::Slice { value, .. } => place_root(value),
        _ => None,
    }
}

impl EffectWalker<'_, '_> {
    fn mutate(&mut self, e: &HirExpr) {
        if let Some(r) = place_root(e) {
            self.fx.mutated.insert(r.to_string());
        }
    }

    fn stmts(&mut self, ss: &[HirStmt]) {
        for s in ss {
            self.stmt(s, false);
        }
    }

    fn stmt(&mut self, s: &HirStmt, top: bool) {
        match &s.kind {
            HirStmtKind::Binding { name, value, .. } => {
                if top {
                    self.fx.bound.insert(name.clone());
                }
                self.expr(value);
            }
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                match &target.kind {
                    HirExprKind::Name(n) if top => {
                        self.fx.bound.insert(n.clone());
                    }
                    _ => self.mutate(target),
                }
                self.expr(target);
                self.expr(value);
            }
            HirStmtKind::Del { name } => {
                self.fx.uses.insert(name.clone());
                self.fx.mutated.insert(name.clone());
            }
            HirStmtKind::FuncDef(f) => {
                if top {
                    self.fx.bound.insert(f.name.clone());
                }
                self.stmts(&f.body);
            }
            HirStmtKind::ClassDef(c) => {
                if top {
                    self.fx.bound.insert(c.name.clone());
                }
                self.stmts(&c.methods);
            }
            HirStmtKind::EnumDef(e) => {
                if top {
                    self.fx.bound.insert(e.name.clone());
                    for v in &e.variants {
                        self.fx.bound.insert(v.name.clone());
                    }
                }
                self.stmts(&e.methods);
            }
            HirStmtKind::TraitDef(t) => {
                if top {
                    self.fx.bound.insert(t.name.clone());
                }
            }
            HirStmtKind::OperatorDef { body, .. } => self.stmts(body),
            HirStmtKind::Import { path, alias } => {
                if top {
                    self.fx.bound.insert(alias.clone().unwrap_or_else(|| path.last().cloned().unwrap_or_default()));
                }
            }
            HirStmtKind::ImportFrom { names, .. } => {
                if top {
                    for n in names {
                        self.fx.bound.insert(n.alias.clone().unwrap_or_else(|| n.name.clone()));
                    }
                }
            }
            HirStmtKind::Extern { fns, .. } => {
                if top {
                    for f in fns {
                        self.fx.bound.insert(f.name.clone());
                    }
                }
            }
            HirStmtKind::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            HirStmtKind::Return { value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => self.expr(value),
            HirStmtKind::Panic { msg } => {
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            HirStmtKind::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.stmts(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.stmts(b);
                }
                if let Some(o) = orelse {
                    self.stmts(o);
                }
            }
            HirStmtKind::While { cond, body } => {
                self.expr(cond);
                self.stmts(body);
            }
            HirStmtKind::For { iter, body, .. } => {
                // iterating an iterator advances it
                if let HirExprKind::Name(n) = &iter.kind {
                    let t = self.bc.c.lookup_type(n).map(|t| self.bc.c.resolve(&unwrap_qualifier(&t)));
                    if matches!(t, Some(Type::Class(..))) {
                        self.fx.mutated.insert(n.clone());
                    }
                }
                self.expr(iter);
                self.stmts(body);
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                self.stmts(body);
                for h in handlers {
                    self.stmts(&h.body);
                }
                if let Some(o) = orelse {
                    self.stmts(o);
                }
                if let Some(f) = finally {
                    self.stmts(f);
                }
            }
            HirStmtKind::Match { expr, cases, .. } => {
                self.expr(expr);
                for case in cases {
                    if let Some(g) = &case.guard {
                        self.expr(g);
                    }
                    self.stmts(&case.body);
                }
            }
            HirStmtKind::Unsafe { body } | HirStmtKind::Block { stmts: body, .. } => {
                // a `with` scope's statements are still the cell's top level
                for s in body {
                    self.stmt(s, top);
                }
            }
            HirStmtKind::Break | HirStmtKind::Continue | HirStmtKind::Pass => {}
        }
    }

    fn exprs(&mut self, es: &[HirExpr]) {
        for e in es {
            self.expr(e);
        }
    }

    fn args_by(&mut self, args: &[HirExpr], quals: Option<&[ParamQual]>) {
        for (i, a) in args.iter().enumerate() {
            if matches!(quals.and_then(|q| q.get(i)), Some(ParamQual::MutRef | ParamQual::Own)) {
                self.mutate(a);
            }
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Name(n) => {
                self.fx.uses.insert(n.clone());
            }
            HirExprKind::ClosureNew { func, captures, .. } => {
                self.fx.uses.insert(func.clone());
                self.fx.uses.extend(captures.iter().cloned());
            }
            HirExprKind::Move { name } => {
                self.fx.uses.insert(name.clone());
                self.fx.mutated.insert(name.clone());
            }
            HirExprKind::Call { func, args, keywords } => {
                match &func.kind {
                    HirExprKind::Attr { value, name } => {
                        // a method: its receiver changed by a `var self` or
                        // `own self` one (unknown: assumed changed)
                        let sig = match &value.kind {
                            HirExprKind::Name(x) => self.bc.c.lookup_type(x).and_then(|t| self.bc.resolve_method_sig(&t, name)),
                            _ => None,
                        };
                        match &sig {
                            Some(s) if matches!(s.receiver, ReceiverKind::Shared) => {}
                            _ => self.mutate(value),
                        }
                        self.args_by(args, sig.as_ref().map(|s| s.param_quals.as_slice()));
                    }
                    HirExprKind::Name(f) => {
                        let quals = self.bc.c.functions.get(f).map(|s| s.param_quals.clone()).or_else(|| fn_value_quals(self.bc.c, func));
                        self.args_by(args, quals.as_deref());
                    }
                    _ => {
                        let quals = fn_value_quals(self.bc.c, func);
                        self.args_by(args, quals.as_deref());
                    }
                }
                self.expr(func);
                self.exprs(args);
                for (_, v) in keywords {
                    self.expr(v);
                }
            }
            HirExprKind::List(xs) | HirExprKind::Tuple(xs) | HirExprKind::Set(xs) => self.exprs(xs),
            HirExprKind::Dict(kvs) => {
                for (k, v) in kvs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            HirExprKind::BinOp { l, r, .. } => {
                self.expr(l);
                self.expr(r);
            }
            HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => self.expr(e),
            HirExprKind::BoolOp { values, .. } => self.exprs(values),
            HirExprKind::Compare { operands, .. } => self.exprs(operands),
            HirExprKind::Cond { test, body, orelse } => {
                self.expr(test);
                self.expr(body);
                self.expr(orelse);
            }
            HirExprKind::TryExpr { body, fallback, .. } => {
                self.expr(body);
                self.expr(fallback);
            }
            HirExprKind::Lambda { body, .. } => self.expr(body),
            HirExprKind::Attr { value, .. } => self.expr(value),
            HirExprKind::Index { value, index } => {
                self.expr(value);
                self.expr(index);
            }
            HirExprKind::Slice { value, lower, upper } => {
                self.expr(value);
                if let Some(l) = lower {
                    self.expr(l);
                }
                if let Some(u) = upper {
                    self.expr(u);
                }
            }
            HirExprKind::Await { expr } | HirExprKind::Spawn { expr } | HirExprKind::Propagate { expr } | HirExprKind::Display { expr } => self.expr(expr),
            HirExprKind::Block { stmts, value } => {
                self.stmts(stmts);
                self.expr(value);
            }
            HirExprKind::EnumCheck { value, .. } | HirExprKind::EnumPayload { value, .. } | HirExprKind::ErrorIs { value, .. } => self.expr(value),
            _ => {}
        }
    }
}
