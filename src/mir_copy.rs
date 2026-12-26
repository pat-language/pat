//! A `Copy` class value is a copy wherever it is stored
//! (spec/ownership.md: `x = y` where `y: Copy` gives `x` a copy). A
//! `@copy` class lives in a box like any class: storing the box a place
//! holds — a variable, a field, an element — would share it, and a
//! later field assignment through one holder would show through the
//! other. The typed MIR stores a clone instead: in a binding, an
//! assignment, a `return`, a collection literal, a constructor's
//! argument (a class's, an enum variant's, `Some`, `Ok`, `Err`) and
//! an argument to a builtin type's method (a list's, a dict's, a set's,
//! an Option's, a Result's, a Channel's or a lock's: each is taken as
//! storing what it is given). A value built in place (a constructor, a
//! call's result) is already its own and is stored as is; an argument
//! to a program's function or method is not stored by the call (its
//! body's own stores copy; a `var` parameter is the caller's place by
//! design). A class whose fields the program never assigns is not
//! copied: a shared box of it reads as a copy would.

use crate::check::Type;
use crate::mir::{MirBlock, MirModule, MirStmt, MirStmtKind};
use crate::mir_expr::{MirExpr, MirExprKind};
use std::collections::HashSet;

/// The module's `@copy` classes.
pub fn copy_classes(m: &MirModule) -> HashSet<String> {
    m.stmts
        .iter()
        .filter_map(|s| match &s.kind {
            MirStmtKind::ClassDef(c) if c.def.decorators.iter().any(|d| d.name == "copy") => Some(c.def.name.clone()),
            _ => None,
        })
        .collect()
}

/// Clone every `@copy` class value a place gives where it is stored.
pub fn copy_on_store(m: &mut MirModule) {
    let classes = copy_classes(m);
    if classes.is_empty() {
        return;
    }
    let variants: HashSet<String> = m
        .stmts
        .iter()
        .flat_map(|s| match &s.kind {
            MirStmtKind::EnumDef(e) => e.def.variants.iter().map(|v| v.name.clone()).collect(),
            _ => vec![],
        })
        .chain(["Some", "Ok", "Err"].map(String::from))
        .collect();
    let mut scan = Pass { classes: &classes, variants: &variants, assigned: Some(HashSet::new()) };
    scan.stmts(&mut m.stmts);
    let written = scan.assigned.unwrap_or_default();
    let assigned: HashSet<String> = classes.intersection(&written).cloned().collect();
    let mut pass = Pass { classes: &assigned, variants: &variants, assigned: None };
    pass.stmts(&mut m.stmts);
}

struct Pass<'a> {
    classes: &'a HashSet<String>,
    /// the enum variants' names (the program's, `Some`, `Ok`, `Err`):
    /// constructors that store their arguments
    variants: &'a HashSet<String>,
    /// Scanning: the classes whose fields an assignment writes (no
    /// copies made).
    assigned: Option<HashSet<String>>,
}

/// The prefix of the temporary an augmented field assignment binds its
/// receiver to (`xs[i].f += v`): the element itself, never a copy.
pub const PLACE_TEMP: &str = "__place";

/// Whether a method of a receiver of this type is a builtin type's
/// (a list's, a dict's, a set's, an Option's, a Result's, a Channel's,
/// an Atomic's, a lock's): one that may store what it is given.
fn builtin_receiver(t: Option<&Type>) -> bool {
    match t.map(crate::codegen::strip_qual) {
        Some(Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Option(_) | Type::Result(..)) => true,
        Some(t @ Type::Class(..)) => crate::mir::shared_of(t).is_some() || crate::mir::sync_of(t).is_some(),
        _ => false,
    }
}

impl Pass<'_> {
    fn is_copy_class(&self, t: Option<&Type>) -> bool {
        match t.map(crate::codegen::strip_qual) {
            Some(Type::Class(n, _)) => self.classes.contains(n),
            _ => false,
        }
    }

    /// A place: a variable, a field, a container's or a pointer's element
    /// (not a pointer's in the runtime library, whose containers hand out
    /// the very value they hold: `xs[i].f = v` writes it).
    fn is_place(e: &MirExpr) -> bool {
        match &e.kind {
            MirExprKind::Name(_) | MirExprKind::Attr { .. } => true,
            MirExprKind::Index { value, .. } => crate::codegen::ptr_elem_of(value).is_none() || crate::codegen::library_index_of_file(value.span.file).is_none(),
            _ => false,
        }
    }

    /// Record the class of a field an assignment writes.
    fn assigns(&mut self, target: &MirExpr) {
        if let (Some(out), MirExprKind::Attr { value, .. }) = (&mut self.assigned, &target.kind) {
            if let Some(Type::Class(n, _)) = value.ty.as_ref().map(crate::codegen::strip_qual) {
                out.insert(n.clone());
            }
        }
    }

    /// `e.clone()` when `e` is a `@copy` class value from a place.
    fn copied(&self, e: &mut MirExpr) {
        if self.assigned.is_some() || !Self::is_place(e) || !self.is_copy_class(e.ty.as_ref()) {
            return;
        }
        let Some(t) = e.ty.clone() else { return };
        let span = e.span;
        let value = std::mem::replace(e, MirExpr { kind: MirExprKind::None, ty: None, span });
        let func = MirExpr { kind: MirExprKind::Attr { value: Box::new(value), name: "clone".to_string() }, ty: Some(Type::Function(vec![], Box::new(t.clone()))), span };
        *e = MirExpr { kind: MirExprKind::Call { func: Box::new(func), args: vec![], keywords: vec![] }, ty: Some(t), span };
    }

    fn stmts(&mut self, ss: &mut [MirStmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn block(&mut self, b: &mut MirBlock) {
        self.stmts(&mut b.stmts);
    }

    fn stmt(&mut self, s: &mut MirStmt) {
        match &mut s.kind {
            MirStmtKind::Let { name, value, .. } if name.starts_with(PLACE_TEMP) => self.expr(value),
            MirStmtKind::Let { value, .. } | MirStmtKind::LetUnwrap { value, .. } => {
                self.expr(value);
                self.copied(value);
            }
            MirStmtKind::Assign { target, value } => {
                self.assigns(target);
                self.expr(target);
                self.expr(value);
                self.copied(value);
            }
            MirStmtKind::Return { value: Some(v) } => {
                self.expr(v);
                self.copied(v);
            }
            MirStmtKind::AugAssign { target, value, .. } => {
                self.assigns(target);
                self.expr(target);
                self.expr(value);
            }
            MirStmtKind::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            MirStmtKind::Raise { value } | MirStmtKind::Expr { expr: value } => self.expr(value),
            MirStmtKind::Panic { msg: Some(m) } => self.expr(m),
            MirStmtKind::FuncDef(f) => self.block(&mut f.body),
            MirStmtKind::ClassDef(c) => self.stmts(&mut c.methods),
            MirStmtKind::EnumDef(e) => self.stmts(&mut e.methods),
            MirStmtKind::OperatorDef { body, .. } => self.block(body),
            MirStmtKind::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.block(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.block(b);
                }
                if let Some(b) = orelse {
                    self.block(b);
                }
            }
            MirStmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            MirStmtKind::For { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            MirStmtKind::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers {
                    self.block(&mut h.body);
                }
                if let Some(b) = orelse {
                    self.block(b);
                }
                if let Some(b) = finally {
                    self.block(b);
                }
            }
            MirStmtKind::Block { block } | MirStmtKind::Unsafe { body: block } => self.block(block),
            _ => {}
        }
    }

    fn expr(&mut self, e: &mut MirExpr) {
        for c in e.children_mut() {
            self.expr(c);
        }
        match &mut e.kind {
            MirExprKind::List(xs) | MirExprKind::Set(xs) | MirExprKind::Tuple(xs) => {
                for x in xs {
                    self.copied(x);
                }
            }
            MirExprKind::Dict(entries) => {
                for (k, v) in entries {
                    self.copied(k);
                    self.copied(v);
                }
            }
            MirExprKind::Call { func, args, .. } => {
                let stores = match &func.kind {
                    // a class's constructor stores its arguments as
                    // fields, a variant's as its payload
                    MirExprKind::Name(n) => self.variants.contains(n) || matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Class(c, _)) if c == n),
                    MirExprKind::Attr { value, .. } => builtin_receiver(value.ty.as_ref()),
                    _ => false,
                };
                if stores {
                    for a in args {
                        self.copied(a);
                    }
                }
            }
            _ => {}
        }
    }
}
