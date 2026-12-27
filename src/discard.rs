//! `_`, the discard (spec/ownership.md §2): bound any number of times,
//! each time a binding of its own, with its type and its drop at the end
//! of its block. Each `_ = v` in reach of an earlier `_` gets a name of
//! its own here, before the names are resolved, so the checker and the
//! back ends see bindings like any others; a read of `_` reads the latest
//! one in reach. An assignment to a `var _` stays one.

use crate::ast::{ParamKind, TypeExpr};
use crate::hir::{HirExpr, HirExprKind, HirFunc, HirStmt, HirStmtKind};

/// The names given to the bindings of `_` after the first.
pub const DISCARD: &str = "__discard_";

/// `_` in an error's text, under the name it was given.
pub fn shown(message: String) -> String {
    if !message.contains(DISCARD) {
        return message;
    }
    let mut parts = message.split(DISCARD);
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        out.push('_');
        // the module's key and the number, up to `__`
        out.push_str(p.split_once("__").map_or(p, |(_, rest)| rest));
    }
    out
}

/// Name the module's discards. `elsewhere`: another module of the program
/// (or an earlier input of the REPL) binds a `_` at its top level.
pub fn name_discards(stmts: &mut [HirStmt], module_key: &str, elsewhere: bool) {
    let own = stmts.iter().find_map(|s| match &s.kind {
        HirStmtKind::Binding { mutable, name, .. } if name == "_" => Some(*mutable),
        _ => None,
    });
    let module = own.or(elsewhere.then_some(false)).map(|mutable| Discard { name: "_".to_string(), mutable });
    let mut d = Discards { scopes: vec![Scope::default()], module, key: module_key.replace('.', "_"), count: 0 };
    d.stmts(stmts);
}

#[derive(Clone)]
struct Discard {
    name: String,
    mutable: bool,
}

#[derive(Default)]
struct Scope {
    /// the latest `_` of the block
    last: Option<Discard>,
    /// a definition's: the module's top level is out of its statements
    def: bool,
}

struct Discards {
    /// the blocks in reach, the module's top level first
    scopes: Vec<Scope>,
    /// the module's `_` as a definition's body sees it
    module: Option<Discard>,
    key: String,
    count: usize,
}

impl Discards {
    fn seen(&self) -> Option<&Discard> {
        for (i, s) in self.scopes.iter().enumerate().rev() {
            // the top level's from a definition's body: the first one,
            // wherever the definition is
            if i == 0 && self.scopes.iter().any(|s| s.def) {
                return self.module.as_ref();
            }
            if s.last.is_some() {
                return s.last.as_ref();
            }
        }
        None
    }

    fn fresh(&mut self) -> String {
        self.count += 1;
        format!("{}{}{}__", DISCARD, self.key, self.count)
    }

    fn within(&mut self, last: Option<Discard>, def: bool, f: impl FnOnce(&mut Self)) {
        self.scopes.push(Scope { last, def });
        f(self);
        self.scopes.pop();
    }

    /// The scope of names of which one may be `_`.
    fn named<'a>(names: impl IntoIterator<Item = &'a String>, mutable: bool) -> Option<Discard> {
        names.into_iter().any(|n| n == "_").then(|| Discard { name: "_".to_string(), mutable })
    }

    fn def(&mut self, params: &[crate::ast::Param], body: &mut [HirStmt]) {
        let last = params.iter().find_map(|p| match &p.kind {
            ParamKind::Normal { name, ty, .. } if name == "_" => {
                Some(Discard { name: name.clone(), mutable: matches!(ty, Some(TypeExpr::MutRef(_) | TypeExpr::Own(_))) })
            }
            _ => None,
        });
        self.within(last, true, |d| d.stmts(body));
    }

    fn block(&mut self, body: &mut [HirStmt]) {
        self.within(None, false, |d| d.stmts(body));
    }

    fn stmts(&mut self, body: &mut [HirStmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn name(&self, n: &mut String) {
        if n == "_" {
            if let Some(d) = self.seen() {
                *n = d.name.clone();
            }
        }
    }

    fn stmt(&mut self, s: &mut HirStmt) {
        match &mut s.kind {
            HirStmtKind::Binding { mutable, name, value, .. } => {
                self.expr(value);
                if name != "_" {
                    return;
                }
                if !*mutable {
                    match self.seen() {
                        // an assignment
                        Some(d) if d.mutable => {
                            *name = d.name.clone();
                            return;
                        }
                        Some(_) => *name = self.fresh(),
                        None => {}
                    }
                } else if self.scopes.last().is_some_and(|s| s.last.is_some()) {
                    *name = self.fresh();
                }
                let d = Discard { name: name.clone(), mutable: *mutable };
                if let Some(s) = self.scopes.last_mut() {
                    s.last = Some(d);
                }
            }
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            HirStmtKind::Del { name } => self.name(name),
            HirStmtKind::Assert { test, msg } => {
                self.expr(test);
                msg.iter_mut().for_each(|m| self.expr(m));
            }
            HirStmtKind::Return { value } | HirStmtKind::Panic { msg: value } => value.iter_mut().for_each(|v| self.expr(v)),
            HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => self.expr(value),
            HirStmtKind::FuncDef(HirFunc { params, body, .. }) | HirStmtKind::OperatorDef { params, body, .. } => self.def(params, body),
            HirStmtKind::ClassDef(crate::hir::HirClass { methods, .. }) | HirStmtKind::EnumDef(crate::hir::HirEnum { methods, .. }) => self.stmts(methods),
            HirStmtKind::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.block(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.block(b);
                }
                orelse.iter_mut().for_each(|b| self.block(b));
            }
            HirStmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            HirStmtKind::For { targets, mutable, iter, body } => {
                self.expr(iter);
                self.within(Self::named(targets.iter(), *mutable), false, |d| d.stmts(body));
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers {
                    self.within(Self::named(&h.name, false), false, |d| d.stmts(&mut h.body));
                }
                orelse.iter_mut().chain(finally).for_each(|b| self.block(b));
            }
            // (a pattern's `_` binds nothing)
            HirStmtKind::Match { expr, cases, .. } => {
                self.expr(expr);
                for c in cases {
                    self.within(None, false, |d| {
                        c.guard.iter_mut().for_each(|g| d.expr(g));
                        d.stmts(&mut c.body);
                    });
                }
            }
            HirStmtKind::Unsafe { body } | HirStmtKind::Block { stmts: body, .. } => self.block(body),
            HirStmtKind::Break
            | HirStmtKind::Continue
            | HirStmtKind::Pass
            | HirStmtKind::Import { .. }
            | HirStmtKind::ImportFrom { .. }
            | HirStmtKind::TraitDef(_)
            | HirStmtKind::Extern { .. } => {}
        }
    }

    fn expr(&mut self, e: &mut HirExpr) {
        match &mut e.kind {
            HirExprKind::Name(n) | HirExprKind::Move { name: n } => self.name(n),
            HirExprKind::Lambda { params, body, .. } => self.within(Self::named(params.iter(), false), false, |d| d.expr(body)),
            HirExprKind::Block { stmts, value } => self.within(None, false, |d| {
                d.stmts(stmts);
                d.expr(value);
            }),
            _ => crate::hir::walk_children_mut(e, &mut |x| self.expr(x)),
        }
    }
}
