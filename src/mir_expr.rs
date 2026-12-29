//! MIR expressions: a HIR expression's structure, blocks lowered away,
//! with each node's type (docs/design/typed-mir.md, milestone 1). The
//! backends choose representation from `ty`; the interpreter ignores
//! it. The MIR's conversion (src/mir_typer.rs) types every node, those
//! the MIR built itself included (a test checks it over the examples);
//! `ty` is None only on a node a backend builds for its own lowering.

use crate::ast::{BinOp, BoolOp, CompOp, TypeExpr, UnOp};
use crate::check::{ExprTypes, Type};
use crate::hir::{HirExpr, HirExprKind};
use crate::lexer::Span;

#[derive(Debug, Clone)]
pub struct MirExpr {
    pub kind: MirExprKind,
    pub ty: Option<Type>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum MirExprKind {
    Int(i128),
    Float(f64),
    NumLit(crate::num::Num, i64),
    Str(String),
    Char(char),
    Bool(bool),
    None,
    Name(String),
    List(Vec<MirExpr>),
    Tuple(Vec<MirExpr>),
    Dict(Vec<(MirExpr, MirExpr)>),
    Set(Vec<MirExpr>),
    BinOp { op: BinOp, l: Box<MirExpr>, r: Box<MirExpr> },
    UnaryOp { op: UnOp, e: Box<MirExpr> },
    BoolOp { op: BoolOp, values: Vec<MirExpr> },
    Not(Box<MirExpr>),
    Compare { ops: Vec<CompOp>, operands: Vec<MirExpr> },
    Cond { test: Box<MirExpr>, body: Box<MirExpr>, orelse: Box<MirExpr> },
    TryExpr { body: Box<MirExpr>, error: Option<TypeExpr>, fallback: Box<MirExpr> },
    Lambda { params: Vec<String>, var_params: Vec<String>, body: Box<MirExpr>, move_: bool },
    Call { func: Box<MirExpr>, args: Vec<MirExpr>, keywords: Vec<(String, MirExpr)> },
    Attr { value: Box<MirExpr>, name: String },
    Index { value: Box<MirExpr>, index: Box<MirExpr> },
    Slice { value: Box<MirExpr>, lower: Option<Box<MirExpr>>, upper: Option<Box<MirExpr>> },
    Move { name: String },
    Await { expr: Box<MirExpr> },
    Spawn { expr: Box<MirExpr> },
    Propagate { expr: Box<MirExpr> },
    Display { expr: Box<MirExpr> },
    EnumCheck { value: Box<MirExpr>, variant: String },
    EnumPayload { value: Box<MirExpr>, index: usize, variant: String },
    ErrorIs { value: Box<MirExpr>, type_name: String },
    ClosureNew { func: String, captures: Vec<String>, move_: bool },
    /// a block expression the lowering did not hoist (a parameter
    /// default the interpreter evaluates): an error when evaluated
    Unlowered,
}

impl MirExpr {
    /// An untyped node (built by a backend, or for the interpreter).
    pub fn new(kind: MirExprKind, span: Span) -> MirExpr {
        MirExpr { kind, ty: None, span }
    }

    /// The HIR kind tag of this node (`hir::expr_kind_tag`): the
    /// checker's type map keys on it with the span.
    pub fn kind_tag(&self) -> u8 {
        use MirExprKind as K;
        match &self.kind {
            K::Int(_) => 0,
            K::Float(_) => 1,
            K::Str(_) => 2,
            K::Char(_) => 3,
            K::Bool(_) => 4,
            K::None => 5,
            K::Name(_) => 6,
            K::List(_) => 7,
            K::Tuple(_) => 8,
            K::Dict(_) => 9,
            K::Set(_) => 10,
            K::BinOp { .. } => 11,
            K::UnaryOp { .. } => 12,
            K::BoolOp { .. } => 13,
            K::Not(_) => 14,
            K::Compare { .. } => 15,
            K::Cond { .. } => 16,
            K::Lambda { .. } => 17,
            K::Call { .. } => 18,
            K::Attr { .. } => 19,
            K::Index { .. } => 20,
            K::Slice { .. } => 21,
            K::Move { .. } => 22,
            K::Await { .. } => 23,
            K::Spawn { .. } => 24,
            K::Propagate { .. } => 25,
            K::Display { .. } => 26,
            K::Unlowered => 27,
            K::EnumCheck { .. } => 28,
            K::EnumPayload { .. } => 29,
            K::ErrorIs { .. } => 30,
            K::ClosureNew { .. } => 31,
            K::TryExpr { .. } => 32,
            K::NumLit(..) => 33,
        }
    }

    /// Every node, this one first (pre-order).
    pub fn walk(&self, f: &mut dyn FnMut(&MirExpr)) {
        f(self);
        for c in self.children() {
            c.walk(f);
        }
    }

    /// The direct subexpressions.
    pub fn children(&self) -> Vec<&MirExpr> {
        use MirExprKind as K;
        match &self.kind {
            K::Int(_) | K::Float(_) | K::NumLit(..) | K::Str(_) | K::Char(_) | K::Bool(_) | K::None | K::Name(_)
            | K::Move { .. } | K::ClosureNew { .. } | K::Unlowered => vec![],
            K::List(xs) | K::Tuple(xs) | K::Set(xs) => xs.iter().collect(),
            K::Dict(entries) => entries.iter().flat_map(|(k, v)| [k, v]).collect(),
            K::BinOp { l, r, .. } => vec![l, r],
            K::UnaryOp { e, .. } | K::Not(e) => vec![e],
            K::BoolOp { values, .. } => values.iter().collect(),
            K::Compare { operands, .. } => operands.iter().collect(),
            K::Cond { test, body, orelse } => vec![test, body, orelse],
            K::TryExpr { body, fallback, .. } => vec![body, fallback],
            K::Lambda { body, .. } => vec![body],
            K::Call { func, args, keywords } => {
                let mut out: Vec<&MirExpr> = vec![func];
                out.extend(args.iter());
                out.extend(keywords.iter().map(|(_, x)| x));
                out
            }
            K::Attr { value, .. } => vec![value],
            K::Index { value, index } => vec![value, index],
            K::Slice { value, lower, upper } => {
                let mut out: Vec<&MirExpr> = vec![value];
                out.extend(lower.iter().map(|x| &**x));
                out.extend(upper.iter().map(|x| &**x));
                out
            }
            K::Await { expr } | K::Spawn { expr } | K::Propagate { expr } | K::Display { expr } => vec![expr],
            K::EnumCheck { value, .. } | K::EnumPayload { value, .. } | K::ErrorIs { value, .. } => vec![value],
        }
    }

    /// The direct subexpressions, to change them.
    pub fn children_mut(&mut self) -> Vec<&mut MirExpr> {
        use MirExprKind as K;
        match &mut self.kind {
            K::Int(_) | K::Float(_) | K::NumLit(..) | K::Str(_) | K::Char(_) | K::Bool(_) | K::None | K::Name(_)
            | K::Move { .. } | K::ClosureNew { .. } | K::Unlowered => vec![],
            K::List(xs) | K::Tuple(xs) | K::Set(xs) => xs.iter_mut().collect(),
            K::Dict(entries) => entries.iter_mut().flat_map(|(k, v)| [k, v]).collect(),
            K::BinOp { l, r, .. } => vec![l, r],
            K::UnaryOp { e, .. } | K::Not(e) => vec![e],
            K::BoolOp { values, .. } => values.iter_mut().collect(),
            K::Compare { operands, .. } => operands.iter_mut().collect(),
            K::Cond { test, body, orelse } => vec![test, body, orelse],
            K::TryExpr { body, fallback, .. } => vec![body, fallback],
            K::Lambda { body, .. } => vec![body],
            K::Call { func, args, keywords } => {
                let mut out: Vec<&mut MirExpr> = vec![func];
                out.extend(args.iter_mut());
                out.extend(keywords.iter_mut().map(|(_, x)| x));
                out
            }
            K::Attr { value, .. } => vec![value],
            K::Index { value, index } => vec![value, index],
            K::Slice { value, lower, upper } => {
                let mut out: Vec<&mut MirExpr> = vec![value];
                out.extend(lower.iter_mut().map(|x| &mut **x));
                out.extend(upper.iter_mut().map(|x| &mut **x));
                out
            }
            K::Await { expr } | K::Spawn { expr } | K::Propagate { expr } | K::Display { expr } => vec![expr],
            K::EnumCheck { value, .. } | K::EnumPayload { value, .. } | K::ErrorIs { value, .. } => vec![value],
        }
    }

    /// From a HIR expression: each node typed from the checker's table
    /// alone (None where it has no entry; the MIR's conversion,
    /// src/mir_typer.rs, also types the nodes the checker did not see).
    pub fn from_hir(e: &HirExpr, types: Option<&ExprTypes>) -> MirExpr {
        let mut out = MirExpr::from_hir_shallow(e, &mut |c| MirExpr::from_hir(c, types));
        out.ty = types.and_then(|t| t.get(e)).cloned();
        out
    }

    /// This node of a HIR expression, its children converted by `sub`,
    /// untyped.
    pub fn from_hir_shallow(e: &HirExpr, sub: &mut dyn FnMut(&HirExpr) -> MirExpr) -> MirExpr {
        use HirExprKind as H;
        use MirExprKind as K;
        let kind = match &e.kind {
            H::Int(i) => K::Int(*i),
            H::Float(f) => K::Float(*f),
            H::NumLit(k, bits) => K::NumLit(*k, *bits),
            H::Str(s) => K::Str(s.clone()),
            H::Char(c) => K::Char(*c),
            H::Bool(x) => K::Bool(*x),
            H::None => K::None,
            H::Name(n) => K::Name(n.clone()),
            H::List(xs) => K::List(xs.iter().map(|x| sub(x)).collect()),
            H::Tuple(xs) => K::Tuple(xs.iter().map(|x| sub(x)).collect()),
            H::Dict(entries) => K::Dict(entries.iter().map(|(k, x)| (sub(k), sub(x))).collect()),
            H::Set(xs) => K::Set(xs.iter().map(|x| sub(x)).collect()),
            H::BinOp { op, l, r } => K::BinOp { op: *op, l: Box::new(sub(l)), r: Box::new(sub(r)) },
            H::UnaryOp { op, e } => K::UnaryOp { op: *op, e: Box::new(sub(e)) },
            H::BoolOp { op, values } => K::BoolOp { op: *op, values: values.iter().map(|x| sub(x)).collect() },
            H::Not(x) => K::Not(Box::new(sub(x))),
            H::Compare { ops, operands } => K::Compare { ops: ops.clone(), operands: operands.iter().map(|x| sub(x)).collect() },
            H::Cond { test, body, orelse } => {
                K::Cond { test: Box::new(sub(test)), body: Box::new(sub(body)), orelse: Box::new(sub(orelse)) }
            }
            H::TryExpr { body, error, fallback } => {
                K::TryExpr { body: Box::new(sub(body)), error: error.clone(), fallback: Box::new(sub(fallback)) }
            }
            H::Lambda { params, var_params, body, move_ } => K::Lambda { params: params.clone(), var_params: var_params.clone(), body: Box::new(sub(body)), move_: *move_ },
            H::Call { func, args, keywords } => K::Call {
                func: Box::new(sub(func)),
                args: args.iter().map(|x| sub(x)).collect(),
                keywords: keywords.iter().map(|(n, x)| (n.clone(), sub(x))).collect(),
            },
            H::Attr { value, name } => K::Attr { value: Box::new(sub(value)), name: name.clone() },
            H::Index { value, index } => K::Index { value: Box::new(sub(value)), index: Box::new(sub(index)) },
            H::Slice { value, lower, upper } => K::Slice {
                value: Box::new(sub(value)),
                lower: lower.as_ref().map(|x| Box::new(sub(x))),
                upper: upper.as_ref().map(|x| Box::new(sub(x))),
            },
            H::Move { name } => K::Move { name: name.clone() },
            H::Await { expr } => K::Await { expr: Box::new(sub(expr)) },
            H::Spawn { expr } => K::Spawn { expr: Box::new(sub(expr)) },
            H::Propagate { expr } => K::Propagate { expr: Box::new(sub(expr)) },
            H::Display { expr } => K::Display { expr: Box::new(sub(expr)) },
            H::Block { .. } => K::Unlowered,
            H::EnumCheck { value, variant } => K::EnumCheck { value: Box::new(sub(value)), variant: variant.clone() },
            H::EnumPayload { value, index, variant } => {
                K::EnumPayload { value: Box::new(sub(value)), index: *index, variant: variant.clone() }
            }
            H::ErrorIs { value, type_name } => K::ErrorIs { value: Box::new(sub(value)), type_name: type_name.clone() },
            H::ClosureNew { func, captures, move_ } => K::ClosureNew { func: func.clone(), captures: captures.clone(), move_: *move_ },
        };
        MirExpr { kind, ty: None, span: e.span }
    }
}

/// The untyped nodes of a module's expressions, by kind name
/// (PAT_CENSUS_DETAIL=1: by the node itself).
pub fn untyped_census(m: &crate::mir::MirModule) -> std::collections::BTreeMap<String, usize> {
    census(m, &mut |x| x.ty.is_none(), false)
}

/// Every expression a statement of the module holds, whole: its parts are
/// `children_mut`'s.
pub fn each_expr_mut(m: &mut crate::mir::MirModule, f: &mut dyn FnMut(&mut MirExpr)) {
    for s in m.stmts.iter_mut() {
        stmt_mut(s, f);
    }
}

fn block_mut(b: &mut crate::mir::MirBlock, f: &mut dyn FnMut(&mut MirExpr)) {
    for s in b.stmts.iter_mut() {
        stmt_mut(s, f);
    }
}

fn stmt_mut(s: &mut crate::mir::MirStmt, f: &mut dyn FnMut(&mut MirExpr)) {
    use crate::mir::MirStmtKind as K;
    match &mut s.kind {
        K::Let { value, .. } | K::LetUnwrap { value, .. } | K::CloseAtEnd { end: value, .. } | K::Raise { value } | K::Expr { expr: value } => f(value),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => {
            f(target);
            f(value);
        }
        K::Assert { test, msg } => {
            f(test);
            if let Some(m) = msg {
                f(m);
            }
        }
        K::Return { value } | K::Panic { msg: value } => {
            if let Some(v) = value {
                f(v);
            }
        }
        K::If { cond, body, elifs, orelse } => {
            f(cond);
            block_mut(body, f);
            for (c, b) in elifs.iter_mut() {
                f(c);
                block_mut(b, f);
            }
            if let Some(b) = orelse {
                block_mut(b, f);
            }
        }
        K::While { cond, body } | K::For { iter: cond, body, .. } => {
            f(cond);
            block_mut(body, f);
        }
        K::Try { body, handlers, orelse, finally } => {
            block_mut(body, f);
            for h in handlers.iter_mut() {
                block_mut(&mut h.body, f);
            }
            if let Some(b) = orelse {
                block_mut(b, f);
            }
            if let Some(b) = finally {
                block_mut(b, f);
            }
        }
        K::Block { block: b } | K::Unsafe { body: b } => block_mut(b, f),
        K::FuncDef(d) => block_mut(&mut d.body, f),
        K::OperatorDef { body, .. } => block_mut(body, f),
        K::ClassDef(c) => {
            for s in c.methods.iter_mut() {
                stmt_mut(s, f);
            }
        }
        K::EnumDef(e) => {
            for s in e.methods.iter_mut() {
                stmt_mut(s, f);
            }
        }
        _ => {}
    }
}

/// Every expression of a module (nested ones included), the generic
/// definitions as written left out.
pub fn each_expr(m: &crate::mir::MirModule, f: &mut dyn FnMut(&MirExpr)) {
    census(
        m,
        &mut |x| {
            f(x);
            false
        },
        true,
    );
}

/// The nodes typed with a type parameter outside the generic functions
/// and classes as written (an instance's are its arguments), by kind
/// name.
pub fn generic_census(m: &crate::mir::MirModule) -> std::collections::BTreeMap<String, usize> {
    fn mentions(t: &crate::check::Type) -> bool {
        use crate::check::Type as T;
        match t {
            T::TypeParam(_) => true,
            T::List(x) | T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => mentions(x),
            T::Dict(a, b) | T::Result(a, b) | T::Simd(a, b) | T::Array(a, b) | T::Variadic(a, b) => mentions(a) || mentions(b),
            T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => ts.iter().any(mentions),
            T::Function(ps, r) => ps.iter().any(mentions) || mentions(r),
            _ => false,
        }
    }
    census(m, &mut |x| x.ty.as_ref().is_some_and(mentions), true)
}

/// Visit every expression node of a statement and of the statements,
/// functions, classes and enums nested in it (pre-order).
pub fn each_stmt_expr(s: &crate::mir::MirStmt, f: &mut dyn FnMut(&MirExpr)) {
    use crate::mir::MirStmtKind as K;
    let mut block = |b: &crate::mir::MirBlock, f: &mut dyn FnMut(&MirExpr)| b.stmts.iter().for_each(|s| each_stmt_expr(s, f));
    match &s.kind {
        K::Let { value, .. } | K::LetUnwrap { value, .. } | K::CloseAtEnd { end: value, .. } | K::Raise { value } | K::Expr { expr: value } => value.walk(f),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => {
            target.walk(f);
            value.walk(f);
        }
        K::Assert { test, msg } => {
            test.walk(f);
            if let Some(m) = msg {
                m.walk(f);
            }
        }
        K::Return { value } | K::Panic { msg: value } => {
            if let Some(v) = value {
                v.walk(f);
            }
        }
        K::FuncDef(func) => block(&func.body, f),
        K::ClassDef(c) => c.methods.iter().for_each(|s| each_stmt_expr(s, f)),
        K::EnumDef(e) => e.methods.iter().for_each(|s| each_stmt_expr(s, f)),
        K::OperatorDef { body, .. } => block(body, f),
        K::If { cond, body, elifs, orelse } => {
            cond.walk(f);
            block(body, f);
            for (c, b) in elifs {
                c.walk(f);
                block(b, f);
            }
            if let Some(b) = orelse {
                block(b, f);
            }
        }
        K::While { cond: c, body: b } | K::For { iter: c, body: b, .. } => {
            c.walk(f);
            block(b, f);
        }
        K::Try { body, handlers, orelse, finally } => {
            block(body, f);
            for h in handlers {
                block(&h.body, f);
            }
            for b in [orelse, finally].into_iter().flatten() {
                block(b, f);
            }
        }
        K::Block { block: b } | K::Unsafe { body: b } => block(b, f),
        _ => {}
    }
}

/// Visit a statement and every statement nested in it: its blocks', and
/// the bodies of the functions, classes and enums it defines (pre-order).
pub fn each_stmt(s: &crate::mir::MirStmt, f: &mut dyn FnMut(&crate::mir::MirStmt)) {
    use crate::mir::MirStmtKind as K;
    f(s);
    let block = |b: &crate::mir::MirBlock, f: &mut dyn FnMut(&crate::mir::MirStmt)| b.stmts.iter().for_each(|s| each_stmt(s, f));
    match &s.kind {
        K::FuncDef(func) => block(&func.body, f),
        K::ClassDef(c) => c.methods.iter().for_each(|s| each_stmt(s, f)),
        K::EnumDef(e) => e.methods.iter().for_each(|s| each_stmt(s, f)),
        K::OperatorDef { body, .. } => block(body, f),
        K::If { body, elifs, orelse, .. } => {
            block(body, f);
            for (_, b) in elifs {
                block(b, f);
            }
            if let Some(b) = orelse {
                block(b, f);
            }
        }
        K::While { body: b, .. } | K::For { body: b, .. } | K::Block { block: b } | K::Unsafe { body: b } => block(b, f),
        K::Try { body, handlers, orelse, finally } => {
            block(body, f);
            for h in handlers {
                block(&h.body, f);
            }
            for b in [orelse, finally].into_iter().flatten() {
                block(b, f);
            }
        }
        _ => {}
    }
}

/// The nodes `pick` selects, by kind name; `skip_generic` leaves out the
/// generic functions and classes as written.
fn census(m: &crate::mir::MirModule, pick: &mut dyn FnMut(&MirExpr) -> bool, skip_generic: bool) -> std::collections::BTreeMap<String, usize> {
    use crate::mir::{MirBlock, MirStmt, MirStmtKind as K};
    struct C<'p> {
        pick: &'p mut dyn FnMut(&MirExpr) -> bool,
        skip_generic: bool,
        out: std::collections::BTreeMap<String, usize>,
    }
    fn stmts(ss: &[MirStmt], out: &mut C) {
        for s in ss {
            stmt(s, out);
        }
    }
    fn block(b: &MirBlock, out: &mut C) {
        stmts(&b.stmts, out);
    }
    fn expr(e: &MirExpr, c: &mut C) {
        let (pick, out) = (&mut c.pick, &mut c.out);
        e.walk(&mut |x| {
            if pick(x) {
                let name = format!("{:?}", x.kind);
                let name = if std::env::var("PAT_CENSUS_DETAIL").is_ok() { name.chars().take(400).collect::<String>() } else { name.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_string() };
                *out.entry(name).or_insert(0) += 1;
            }
        });
    }
    fn stmt(s: &MirStmt, out: &mut C) {
        match &s.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::CloseAtEnd { end: value, .. } | K::Raise { value } | K::Expr { expr: value } => expr(value, out),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                expr(target, out);
                expr(value, out);
            }
            K::Assert { test, msg } => {
                expr(test, out);
                if let Some(m) = msg {
                    expr(m, out);
                }
            }
            K::Return { value } | K::Panic { msg: value } => {
                if let Some(v) = value {
                    expr(v, out);
                }
            }
            K::FuncDef(f) if out.skip_generic && !f.type_params.is_empty() => {}
            K::ClassDef(c) if out.skip_generic && !c.def.type_params.is_empty() => {}
            K::EnumDef(e) if out.skip_generic && !e.def.type_params.is_empty() => {}
            K::FuncDef(f) => block(&f.body, out),
            K::ClassDef(c) => stmts(&c.methods, out),
            K::EnumDef(e) => stmts(&e.methods, out),
            K::OperatorDef { body, .. } => block(body, out),
            K::If { cond, body, elifs, orelse } => {
                expr(cond, out);
                block(body, out);
                for (c, b) in elifs {
                    expr(c, out);
                    block(b, out);
                }
                if let Some(b) = orelse {
                    block(b, out);
                }
            }
            K::While { cond, body } => {
                expr(cond, out);
                block(body, out);
            }
            K::For { iter, body, .. } => {
                expr(iter, out);
                block(body, out);
            }
            K::Try { body, handlers, orelse, finally } => {
                block(body, out);
                for h in handlers {
                    block(&h.body, out);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    block(b, out);
                }
            }
            K::Block { block: b } | K::Unsafe { body: b } => block(b, out),
            _ => {}
        }
    }
    let mut c = C { pick, skip_generic, out: std::collections::BTreeMap::new() };
    stmts(&m.stmts, &mut c);
    c.out
}

#[cfg(test)]
mod tests {
    /// Every node of every example's MIR is typed (687 were not at the
    /// end of typed MIR's milestone 1).
    #[test]
    fn every_mir_node_is_typed() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut total = std::collections::BTreeMap::new();
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "pat")).collect();
        files.sort();
        for f in files {
            let program = crate::modules::load_program_auto(&f, &|_| None).unwrap();
            let hir = crate::modules::link(&program).unwrap();
            let hir = crate::codegen::with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
            let types = crate::check::check_typed(&hir).unwrap();
            let mir = crate::mir::lower_typed(&hir, Some(&types)).unwrap();
            let mut prog = mir.clone();
            prog.stmts.retain(|s| s.span.file == 0); // the example's own statements, not the appended library's
            for (k, n) in super::untyped_census(&prog) {
                *total.entry(k).or_insert(0usize) += n;
            }
        }
        let n: usize = total.values().sum();
        assert!(n == 0, "untyped MIR nodes: {}, by kind: {:?}", n, total);
    }

    /// Generic code is compiled per instance: outside the generic
    /// functions and classes as written (kept for other modules, the
    /// REPL and first-class uses), no node's type names a type parameter.
    #[test]
    fn generic_code_is_typed_at_its_instances() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let mut total = std::collections::BTreeMap::new();
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "pat")).collect();
        files.sort();
        for f in files {
            let program = crate::modules::load_program_auto(&f, &|_| None).unwrap();
            let hir = crate::modules::link(&program).unwrap();
            let hir = crate::codegen::with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
            let types = crate::check::check_typed(&hir).unwrap();
            let mir = crate::mir::lower_typed(&hir, Some(&types)).unwrap();
            let mut prog = mir.clone();
            prog.stmts.retain(|s| s.span.file == 0);
            for (k, n) in super::generic_census(&prog) {
                *total.entry(format!("{}: {}", f.file_name().unwrap().to_string_lossy(), k)).or_insert(0usize) += n;
            }
        }
        let n: usize = total.values().sum();
        assert!(n == 0, "MIR nodes typed with a type parameter: {}, by example and kind: {:?}", n, total);
    }

    /// A parameter default that is not a literal runs through a lifted
    /// `__default_f_p` function; the calls to it are typed (its type is
    /// the parameter's), and a parenthesized literal is inlined.
    #[test]
    fn non_literal_defaults_are_typed() {
        let src = "\"\"\"D.\"\"\"\n\ndef base() -> float:\n    \"\"\"B.\n\n    returns: 1.\n    \"\"\"\n    return 1.0\n\ndef f(a: int = (-1), b: float = 2.0 * 3.0, c: float = base(), d: str = \"ab\" + \"c\") -> float:\n    \"\"\"F.\n\n    a: an int.\n    b, c: floats.\n    d: a text.\n    returns: the sum.\n    \"\"\"\n    return float(a) + b + c + float(d.len())\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(), f(a = 2))\n";
        let tokens = crate::lexer::lex(src).unwrap();
        let hir = crate::hir::lower(&crate::parser::parse(tokens).unwrap()).unwrap();
        let types = crate::check::check_typed(&hir).unwrap();
        let mir = crate::mir::lower_typed(&hir, Some(&types)).unwrap();
        let census = super::untyped_census(&mir);
        let calls = census.get("Call").copied().unwrap_or(0) + census.get("Name").copied().unwrap_or(0);
        assert!(calls == 0, "untyped calls or names: {:?}", census);
    }
}
