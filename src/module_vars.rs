//! `x = ...` in a function, where `x` is a module-level binding and no
//! binding of the function's own hides it, assigns the module's `x`
//! (spec/modules.md, Namespaces), wherever the module binds it: above the
//! function or below it, from a method, a nested function or a lambda too.
//!
//! The HIR writes `x = ...` as a `Binding`, whatever `x` is. This pass,
//! run on each module with the names it can assign, makes of those that
//! reach the module an `Assign` to the name. A `Binding` left in a function
//! is then a local's, whatever the other modules of the program define:
//! the checker, the borrow checker and the MIR read it so.

use crate::ast::ParamKind;
use crate::hir::{HirClass, HirEnum, HirExpr, HirExprKind, HirFunc, HirPattern, HirStmt, HirStmtKind};
use std::collections::HashSet;

/// Resolve the assignments of the module's functions. `module`: the
/// module-level bindings the module can assign, as it names them.
pub fn resolve(stmts: &mut [HirStmt], module: &HashSet<String>) {
    if !module.is_empty() {
        Resolver { module, scopes: Vec::new(), function: false, free: None }.stmts(stmts);
    }
}

/// The names a function reads or assigns that it does not bind: those of
/// its own nested functions and lambdas included.
pub fn free_names(f: &HirFunc) -> HashSet<String> {
    let mut r = Resolver { module: &HashSet::new(), scopes: Vec::new(), function: true, free: Some(HashSet::new()) };
    r.def(&f.params, &mut f.body.clone());
    r.free.unwrap_or_default()
}

struct Resolver<'a> {
    module: &'a HashSet<String>,
    /// the names bound by the blocks in reach, the module's top level left
    /// out
    scopes: Vec<HashSet<String>>,
    /// in a function's body (a method's, a lambda's)
    function: bool,
    /// the names no scope in reach binds, where they are asked for
    free: Option<HashSet<String>>,
}

impl Resolver<'_> {
    fn bind(&mut self, name: &str) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name.to_string());
        }
    }

    fn name(&mut self, name: &str) {
        if self.free.is_some() && !self.scopes.iter().any(|s| s.contains(name)) {
            self.free.as_mut().map(|f| f.insert(name.to_string()));
        }
    }

    /// Does `name` reach the module's binding here?
    fn reaches(&self, name: &str) -> bool {
        self.module.contains(name) && !self.scopes.iter().any(|s| s.contains(name))
    }

    fn within(&mut self, names: impl IntoIterator<Item = String>, f: impl FnOnce(&mut Self)) {
        self.scopes.push(names.into_iter().collect());
        f(self);
        self.scopes.pop();
    }

    fn function(&mut self, names: impl IntoIterator<Item = String>, f: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.function, true);
        self.within(names, f);
        self.function = outer;
    }

    fn def(&mut self, params: &[crate::ast::Param], body: &mut [HirStmt]) {
        let names: Vec<String> = params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Normal { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        self.function(names, |r| r.stmts(body));
    }

    fn block(&mut self, body: &mut [HirStmt]) {
        self.within([], |r| r.stmts(body));
    }

    fn stmts(&mut self, body: &mut [HirStmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn pattern(&mut self, p: &HirPattern) {
        match p {
            HirPattern::Binding(n) => self.bind(n),
            HirPattern::Variant { sub: ps, .. } | HirPattern::Tuple(ps) => ps.iter().for_each(|q| self.pattern(q)),
            HirPattern::Literal(_) | HirPattern::Wildcard => {}
        }
    }

    fn stmt(&mut self, s: &mut HirStmt) {
        let at = s.span;
        match &mut s.kind {
            HirStmtKind::Binding { mutable, name, ty, value } => {
                self.expr(value);
                // a loop variable of `for i, x in enumerate(xs)` is written
                // as a binding to its counter
                let counter = matches!(&value.kind, HirExprKind::Name(c) if c.starts_with("__enum"));
                if *mutable || ty.is_some() || counter || !self.reaches(name) {
                    self.bind(name);
                } else if self.function {
                    let target = HirExpr { kind: HirExprKind::Name(std::mem::take(name)), span: at };
                    let value = std::mem::replace(value, HirExpr { kind: HirExprKind::None, span: at });
                    s.kind = HirStmtKind::Assign { target, value };
                }
            }
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            HirStmtKind::Assert { test, msg } => {
                self.expr(test);
                msg.iter_mut().for_each(|m| self.expr(m));
            }
            HirStmtKind::Return { value } | HirStmtKind::Panic { msg: value } => value.iter_mut().for_each(|v| self.expr(v)),
            HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => self.expr(value),
            HirStmtKind::FuncDef(HirFunc { name, params, body, .. }) => {
                self.bind(name);
                self.def(params, body);
            }
            HirStmtKind::OperatorDef { params, body, .. } => self.def(params, body),
            HirStmtKind::ClassDef(HirClass { methods, .. }) | HirStmtKind::EnumDef(HirEnum { methods, .. }) => {
                // (a method's name is no binding)
                for m in methods {
                    match &mut m.kind {
                        HirStmtKind::FuncDef(f) => self.def(&f.params, &mut f.body),
                        _ => self.stmt(m),
                    }
                }
            }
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
            HirStmtKind::For { targets, iter, body, .. } => {
                self.expr(iter);
                self.within(targets.clone(), |r| r.stmts(body));
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers {
                    self.within(h.name.clone(), |r| r.stmts(&mut h.body));
                }
                orelse.iter_mut().chain(finally).for_each(|b| self.block(b));
            }
            HirStmtKind::Match { expr, cases, .. } => {
                self.expr(expr);
                for c in cases {
                    self.within([], |r| {
                        r.pattern(&c.pattern);
                        c.guard.iter_mut().for_each(|g| r.expr(g));
                        r.stmts(&mut c.body);
                    });
                }
            }
            // `with e as x`: each item is a binding of the statement's own
            HirStmtKind::Block { stmts, unwrap_results: true, .. } => self.within([], |r| {
                for s in stmts {
                    match &mut s.kind {
                        HirStmtKind::Binding { name, value, .. } => {
                            r.expr(value);
                            r.bind(name);
                        }
                        _ => r.stmt(s),
                    }
                }
            }),
            HirStmtKind::Unsafe { body } | HirStmtKind::Block { stmts: body, .. } => self.block(body),
            HirStmtKind::Del { name } => self.name(name),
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
            HirExprKind::Lambda { params, body, .. } => self.function(params.clone(), |r| r.expr(body)),
            HirExprKind::Block { stmts, value } => self.within([], |r| {
                r.stmts(stmts);
                r.expr(value);
            }),
            _ => crate::hir::walk_children_mut(e, &mut |x| self.expr(x)),
        }
    }
}
