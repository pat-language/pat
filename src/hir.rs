//! HIR — the intermediate representation the type checker and borrow
//! checker run on.
//!
//! Lowering the AST to HIR desugars the surface forms that would otherwise
//! need special handling in every later phase:
//!
//! - **comprehensions** become an immediately-evaluated scope
//!   (`HirExprKind::Block`) containing a `for` loop that appends to a fresh
//!   `list`;
//! - **f-strings** become `+` chains over string literals and
//!   `HirExprKind::Display` nodes (mapped to the `Display` trait later);
//! - **`with`** becomes an explicit scope (`HirStmtKind::Block`) whose
//!   `drops` list runs on every exit path (normal, return, break/continue,
//!   exception) — RAII made structural;
//! - assignments to fields/indices become `HirStmtKind::Assign` (bindings
//!   are always plain names).
//!
//! Everything else maps directly. Every node carries its source `Span` for
//! error reporting. Scopes are explicit: `HirStmtKind::Block` carries a
//! `drops` list (filled by the borrow checker; `with` pre-fills its items).

use crate::ast::*;
use crate::lexer::Span;
use crate::parser;

#[derive(Debug)]
pub struct HirError {
    pub message: String,
    /// where: the statement being lowered (an import error points at
    /// its `import` line)
    pub span: Option<Span>,
}

#[derive(Debug, Clone, Default)]
pub struct HirModule {
    pub doc: Option<String>,
    pub stmts: Vec<HirStmt>,
}

#[derive(Debug, Clone)]
pub struct HirStmt {
    pub kind: HirStmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum HirStmtKind {
    Binding { mutable: bool, name: String, ty: Option<TypeExpr>, value: HirExpr },
    Assign { target: HirExpr, value: HirExpr },
    AugAssign { target: HirExpr, op: BinOp, value: HirExpr },
    Del { name: String },
    Assert { test: HirExpr, msg: Option<HirExpr> },
    Return { value: Option<HirExpr> },
    Raise { value: HirExpr },
    /// `panic("msg")` — the panic channel: undeclared, uncatchable.
    Panic { msg: Option<HirExpr> },
    Break,
    Continue,
    Pass,
    Import { path: Vec<String>, alias: Option<String> },
    ImportFrom { path: Vec<String>, names: Vec<ImportName> },
    Expr { expr: HirExpr },
    FuncDef(HirFunc),
    ClassDef(HirClass),
    EnumDef(HirEnum),
    TraitDef(HirTrait),
    OperatorDef { op: OpSig, params: Vec<Param>, ret: Option<TypeExpr>, throws: Vec<TypeExpr>, doc: Option<String>, body: Vec<HirStmt>, decorators: Vec<Decorator> },
    If { cond: HirExpr, body: Vec<HirStmt>, elifs: Vec<(HirExpr, Vec<HirStmt>)>, orelse: Option<Vec<HirStmt>> },
    While { cond: HirExpr, body: Vec<HirStmt> },
    For { targets: Vec<String>, mutable: bool, iter: HirExpr, body: Vec<HirStmt> },
    Try { body: Vec<HirStmt>, handlers: Vec<HirHandler>, orelse: Option<Vec<HirStmt>>, finally: Option<Vec<HirStmt>> },
    /// `exhaustive`: a match expression's (it must cover every value of
    /// its subject: it gives one)
    Match { expr: HirExpr, cases: Vec<HirCase>, exhaustive: bool },
    Extern { abi: String, fns: Vec<ExternFn> },
    Unsafe { body: Vec<HirStmt> },
    /// An explicit scope. `drops` lists bindings dropped at scope end on
    /// every exit path (normal, return, break/continue, exception).
    /// `unwrap_results` marks a `with` scope: bindings whose value is a
    /// `Result` bind the `Ok` value (an `Err` raises at the `with`).
    Block { stmts: Vec<HirStmt>, drops: Vec<String>, unwrap_results: bool },
}

#[derive(Debug, Clone)]
pub struct HirHandler {
    pub ty: Option<TypeExpr>,
    pub name: Option<String>,
    pub body: Vec<HirStmt>,
}

#[derive(Debug, Clone)]
pub struct HirCase {
    pub pattern: HirPattern,
    pub guard: Option<HirExpr>,
    pub body: Vec<HirStmt>,
}

#[derive(Debug, Clone)]
pub enum HirPattern {
    Literal(HirExpr),
    Wildcard,
    Binding(String),
    Variant { name: String, sub: Vec<HirPattern> },
    Tuple(Vec<HirPattern>),
}

#[derive(Debug, Clone)]
pub struct HirFunc {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// The declared error channel: the types that can escape via
    /// `raise`/`?`. Absent/empty means no declared raises.
    pub throws: Vec<TypeExpr>,
    pub doc: Option<String>,
    pub body: Vec<HirStmt>,
    pub is_async: bool,
    pub is_export: bool,
    pub decorators: Vec<Decorator>,
}

#[derive(Debug, Clone)]
pub struct HirClass {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub fields: Vec<Field>,
    pub decorators: Vec<Decorator>,
    /// Methods (`def`) and trait operators (`operator` with `@trait`),
    /// declared in the class body.
    pub methods: Vec<HirStmt>,
}

#[derive(Debug, Clone)]
pub struct HirEnum {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub variants: Vec<Variant>,
    /// Methods (`def`) and trait operators (`operator` with `@trait`),
    /// declared in the enum body.
    pub methods: Vec<HirStmt>,
    /// `@schema(...)`
    pub decorators: Vec<crate::ast::Decorator>,
}

#[derive(Debug, Clone)]
pub struct HirTrait {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub doc: Option<String>,
    pub items: Vec<TraitItem>,
}

#[derive(Debug, Clone)]
pub struct HirExpr {
    pub kind: HirExprKind,
    pub span: Span,
}

/// The function a `yield` statement lowers to (`__yield(v)`).
pub const YIELD_FN: &str = "__yield";

/// The `yield` of a statement, if it is one: its value.
pub fn yield_value(s: &HirStmt) -> Option<&HirExpr> {
    match &s.kind {
        HirStmtKind::Expr { expr: HirExpr { kind: HirExprKind::Call { func, args, .. }, .. } } if args.len() == 1 && matches!(&func.kind, HirExprKind::Name(n) if n == YIELD_FN) => args.first(),
        _ => None,
    }
}

/// Does a function body yield (a generator's)? Its nested functions'
/// and classes' bodies are theirs.
pub fn body_yields(stmts: &[HirStmt]) -> bool {
    stmts.iter().any(|s| {
        yield_value(s).is_some()
            || match &s.kind {
                HirStmtKind::If { body, elifs, orelse, .. } => body_yields(body) || elifs.iter().any(|(_, b)| body_yields(b)) || orelse.as_deref().is_some_and(body_yields),
                HirStmtKind::While { body, .. } | HirStmtKind::For { body, .. } | HirStmtKind::Unsafe { body } => body_yields(body),
                HirStmtKind::Try { body, handlers, orelse, finally } => {
                    body_yields(body) || handlers.iter().any(|h| body_yields(&h.body)) || orelse.as_deref().is_some_and(body_yields) || finally.as_deref().is_some_and(body_yields)
                }
                HirStmtKind::Match { cases, .. } => cases.iter().any(|c| body_yields(&c.body)),
                HirStmtKind::Block { stmts, .. } => body_yields(stmts),
                _ => false,
            }
    })
}

#[derive(Debug, Clone)]
pub enum HirExprKind {
    Int(i128),
    Float(f64),
    /// A numeric literal of a fixed-width type (the typed MIR lowering
    /// makes one of an `Int` / `Float` the checker gave such a type):
    /// the carried bits — an integer kind's value, a float kind's
    /// rounded double's bits (src/num.rs).
    NumLit(crate::num::Num, i64),
    Str(String),
    /// A single-quoted literal of exactly one character.
    Char(char),
    Bool(bool),
    None,
    Name(String),
    List(Vec<HirExpr>),
    Tuple(Vec<HirExpr>),
    Dict(Vec<(HirExpr, HirExpr)>),
    Set(Vec<HirExpr>),
    BinOp { op: BinOp, l: Box<HirExpr>, r: Box<HirExpr> },
    UnaryOp { op: UnOp, e: Box<HirExpr> },
    BoolOp { op: BoolOp, values: Vec<HirExpr> },
    Not(Box<HirExpr>),
    Compare { ops: Vec<CompOp>, operands: Vec<HirExpr> },
    Cond { test: Box<HirExpr>, body: Box<HirExpr>, orelse: Box<HirExpr> },
    /// `try body except [T then] fallback` (the MIR lowers it to a `try`
    /// statement assigning a temporary)
    TryExpr { body: Box<HirExpr>, error: Option<TypeExpr>, fallback: Box<HirExpr> },
    Lambda { params: Vec<String>, var_params: Vec<String>, body: Box<HirExpr>, move_: bool },
    Call { func: Box<HirExpr>, args: Vec<HirExpr>, keywords: Vec<(String, HirExpr)> },
    Attr { value: Box<HirExpr>, name: String },
    Index { value: Box<HirExpr>, index: Box<HirExpr> },
    Slice { value: Box<HirExpr>, lower: Option<Box<HirExpr>>, upper: Option<Box<HirExpr>> },
    Move { name: String },
    Await { expr: Box<HirExpr> },
    Spawn { expr: Box<HirExpr> },
    Propagate { expr: Box<HirExpr> },
    /// `__display(e)` — produced by f-string desugaring; the type checker
    /// maps it to the `Display` trait.
    Display { expr: Box<HirExpr> },
    /// An immediately-evaluated scope (produced by comprehension desugaring).
    Block { stmts: Vec<HirStmt>, value: Box<HirExpr> },
    /// `__enum_is(e, variant)` — produced by match desugaring: is `e` an
    /// enum value of this variant? (post-checker, so not type-checked)
    EnumCheck { value: Box<HirExpr>, variant: String },
    /// `__enum_payload(e, i)` — produced by match desugaring: the i-th
    /// payload element of an enum value (post-checker)
    /// (`variant` names the enum variant whose payload this reads)
    EnumPayload { value: Box<HirExpr>, index: usize, variant: String },
    /// `__error_is(e, type_name)` — produced by try/except desugaring:
    /// is the raised error of this type? (post-checker)
    ErrorIs { value: Box<HirExpr>, type_name: String },
    /// `__closure_new(func, captures...)` — produced by MIR lambda
    /// lifting: create a closure over the lifted function `func` with
    /// the captured values (a shared-borrow snapshot, taken at creation)
    /// (post-checker)
    ClosureNew { func: String, captures: Vec<String>, move_: bool },
}

/// A small tag for an expression's kind (the checker's per-expression
/// type map keys on it together with the span).
pub fn expr_kind_tag(e: &HirExpr) -> u8 {
    match &e.kind {
        HirExprKind::Int(_) => 0,
        HirExprKind::Float(_) => 1,
        HirExprKind::Str(_) => 2,
        HirExprKind::Char(_) => 3,
        HirExprKind::Bool(_) => 4,
        HirExprKind::None => 5,
        HirExprKind::Name(_) => 6,
        HirExprKind::List(_) => 7,
        HirExprKind::Tuple(_) => 8,
        HirExprKind::Dict(_) => 9,
        HirExprKind::Set(_) => 10,
        HirExprKind::BinOp { .. } => 11,
        HirExprKind::UnaryOp { .. } => 12,
        HirExprKind::BoolOp { .. } => 13,
        HirExprKind::Not(_) => 14,
        HirExprKind::Compare { .. } => 15,
        HirExprKind::Cond { .. } => 16,
        HirExprKind::Lambda { .. } => 17,
        HirExprKind::Call { .. } => 18,
        HirExprKind::Attr { .. } => 19,
        HirExprKind::Index { .. } => 20,
        HirExprKind::Slice { .. } => 21,
        HirExprKind::Move { .. } => 22,
        HirExprKind::Await { .. } => 23,
        HirExprKind::Spawn { .. } => 24,
        HirExprKind::Propagate { .. } => 25,
        HirExprKind::Display { .. } => 26,
        HirExprKind::Block { .. } => 27,
        HirExprKind::EnumCheck { .. } => 28,
        HirExprKind::EnumPayload { .. } => 29,
        HirExprKind::ErrorIs { .. } => 30,
        HirExprKind::ClosureNew { .. } => 31,
        HirExprKind::TryExpr { .. } => 32,
        HirExprKind::NumLit(..) => 33,
    }
}

/// Visit an expression and every expression nested in it (pre-order;
/// statements of a `Block` expression are not entered).
/// The direct subexpressions of an expression (a block's statements
/// excepted: only its value).
pub fn walk_children<'a>(e: &'a HirExpr, f: &mut dyn FnMut(&'a HirExpr)) {
    use HirExprKind as K;
    match &e.kind {
        K::Int(_) | K::Float(_) | K::NumLit(..) | K::Str(_) | K::Char(_) | K::Bool(_) | K::None | K::Name(_)
        | K::Move { .. } | K::ClosureNew { .. } => {}
        K::List(xs) | K::Tuple(xs) | K::Set(xs) => xs.iter().for_each(|x| f(x)),
        K::Dict(entries) => {
            for (k, v) in entries {
                f(k);
                f(v);
            }
        }
        K::BinOp { l, r, .. } => {
            f(l);
            f(r);
        }
        K::UnaryOp { e, .. } | K::Not(e) => f(e),
        K::BoolOp { values, .. } => values.iter().for_each(|x| f(x)),
        K::Compare { operands, .. } => operands.iter().for_each(|x| f(x)),
        K::Cond { test, body, orelse } => {
            f(test);
            f(body);
            f(orelse);
        }
        K::TryExpr { body, fallback, .. } => {
            f(body);
            f(fallback);
        }
        K::Lambda { body, .. } => f(body),
        K::Call { func, args, keywords } => {
            f(func);
            args.iter().for_each(|x| f(x));
            keywords.iter().for_each(|(_, x)| f(x));
        }
        K::Attr { value, .. } => f(value),
        K::Index { value, index } => {
            f(value);
            f(index);
        }
        K::Slice { value, lower, upper } => {
            f(value);
            if let Some(l) = lower {
                f(l);
            }
            if let Some(u) = upper {
                f(u);
            }
        }
        K::Await { expr } | K::Spawn { expr } | K::Propagate { expr } | K::Display { expr } => f(expr),
        K::Block { .. } => {}
        K::EnumCheck { value, .. } | K::EnumPayload { value, .. } | K::ErrorIs { value, .. } => f(value),
    }
}

/// `walk_children` for a mutable expression: the direct subexpressions
/// (a block's statements excepted: only its value).
pub fn walk_children_mut(e: &mut HirExpr, f: &mut dyn FnMut(&mut HirExpr)) {
    use HirExprKind as K;
    match &mut e.kind {
        K::Int(_) | K::Float(_) | K::NumLit(..) | K::Str(_) | K::Char(_) | K::Bool(_) | K::None | K::Name(_)
        | K::Move { .. } | K::ClosureNew { .. } => {}
        K::List(xs) | K::Tuple(xs) | K::Set(xs) => xs.iter_mut().for_each(|x| f(x)),
        K::Dict(entries) => {
            for (k, v) in entries {
                f(k);
                f(v);
            }
        }
        K::BinOp { l, r, .. } => {
            f(l);
            f(r);
        }
        K::UnaryOp { e, .. } | K::Not(e) => f(e),
        K::BoolOp { values, .. } => values.iter_mut().for_each(|x| f(x)),
        K::Compare { operands, .. } => operands.iter_mut().for_each(|x| f(x)),
        K::Cond { test, body, orelse } => {
            f(test);
            f(body);
            f(orelse);
        }
        K::TryExpr { body, fallback, .. } => {
            f(body);
            f(fallback);
        }
        K::Lambda { body, .. } => f(body),
        K::Call { func, args, keywords } => {
            f(func);
            args.iter_mut().for_each(|x| f(x));
            keywords.iter_mut().for_each(|(_, x)| f(x));
        }
        K::Attr { value, .. } => f(value),
        K::Index { value, index } => {
            f(value);
            f(index);
        }
        K::Slice { value, lower, upper } => {
            f(value);
            if let Some(l) = lower {
                f(l);
            }
            if let Some(u) = upper {
                f(u);
            }
        }
        K::Await { expr } | K::Spawn { expr } | K::Propagate { expr } | K::Display { expr } => f(expr),
        K::Block { value, .. } => f(value),
        K::EnumCheck { value, .. } | K::EnumPayload { value, .. } | K::ErrorIs { value, .. } => f(value),
    }
}

pub fn walk_expr(e: &HirExpr, f: &mut dyn FnMut(&HirExpr)) {
    f(e);
    match &e.kind {
        HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::NumLit(..)
        | HirExprKind::Str(_)
        | HirExprKind::Char(_)
        | HirExprKind::Bool(_)
        | HirExprKind::None
        | HirExprKind::Name(_)
        | HirExprKind::Move { .. }
        | HirExprKind::ClosureNew { .. } => {}
        HirExprKind::List(xs) | HirExprKind::Tuple(xs) | HirExprKind::Set(xs) => {
            for x in xs {
                walk_expr(x, f);
            }
        }
        HirExprKind::Dict(entries) => {
            for (k, v) in entries {
                walk_expr(k, f);
                walk_expr(v, f);
            }
        }
        HirExprKind::BinOp { l, r, .. } => {
            walk_expr(l, f);
            walk_expr(r, f);
        }
        HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => walk_expr(e, f),
        HirExprKind::BoolOp { values, .. } => {
            for v in values {
                walk_expr(v, f);
            }
        }
        HirExprKind::Compare { operands, .. } => {
            for v in operands {
                walk_expr(v, f);
            }
        }
        HirExprKind::Cond { test, body, orelse } => {
            walk_expr(test, f);
            walk_expr(body, f);
            walk_expr(orelse, f);
        }
        HirExprKind::TryExpr { body, fallback, .. } => {
            walk_expr(body, f);
            walk_expr(fallback, f);
        }
        HirExprKind::Lambda { body, .. } => walk_expr(body, f),
        HirExprKind::Call { func, args, keywords } => {
            walk_expr(func, f);
            for a in args {
                walk_expr(a, f);
            }
            for (_, v) in keywords {
                walk_expr(v, f);
            }
        }
        HirExprKind::Attr { value, .. } => walk_expr(value, f),
        HirExprKind::Index { value, index } => {
            walk_expr(value, f);
            walk_expr(index, f);
        }
        HirExprKind::Slice { value, lower, upper } => {
            walk_expr(value, f);
            if let Some(l) = lower {
                walk_expr(l, f);
            }
            if let Some(u) = upper {
                walk_expr(u, f);
            }
        }
        HirExprKind::Await { expr }
        | HirExprKind::Spawn { expr }
        | HirExprKind::Propagate { expr }
        | HirExprKind::Display { expr } => walk_expr(expr, f),
        HirExprKind::Block { value, .. } => walk_expr(value, f),
        HirExprKind::EnumCheck { value, .. }
        | HirExprKind::EnumPayload { value, .. }
        | HirExprKind::ErrorIs { value, .. } => walk_expr(value, f),
    }
}

/// Does any expression of these statements name one of `names` (a
/// `Name` or a `move` of it), in nested statements, blocks, lambdas and
/// definitions too?
pub fn stmts_name_any(stmts: &[HirStmt], names: &std::collections::HashSet<String>) -> bool {
    stmts_name_where(stmts, &|n| names.contains(n))
}

/// Does any expression of these statements name a name `pick` selects
/// (as `stmts_name_any`)?
pub fn stmts_name_where(stmts: &[HirStmt], pick: &dyn Fn(&str) -> bool) -> bool {
    let expr = expr_name_where;
    let any = |ss: &[HirStmt]| stmts_name_where(ss, pick);
    stmts.iter().any(|s| match &s.kind {
        HirStmtKind::Binding { value, .. } => expr(value, pick),
        HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => expr(target, pick) || expr(value, pick),
        HirStmtKind::Assert { test, msg } => expr(test, pick) || msg.as_ref().is_some_and(|m| expr(m, pick)),
        HirStmtKind::Return { value } => value.as_ref().is_some_and(|v| expr(v, pick)),
        HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => expr(value, pick),
        HirStmtKind::Panic { msg } => msg.as_ref().is_some_and(|m| expr(m, pick)),
        HirStmtKind::FuncDef(f) => any(&f.body),
        HirStmtKind::ClassDef(HirClass { methods, .. }) | HirStmtKind::EnumDef(HirEnum { methods, .. }) => any(methods),
        HirStmtKind::OperatorDef { body, .. } => any(body),
        HirStmtKind::If { cond, body, elifs, orelse } => {
            expr(cond, pick) || any(body) || elifs.iter().any(|(c, b)| expr(c, pick) || any(b)) || orelse.as_deref().is_some_and(any)
        }
        HirStmtKind::While { cond, body } => expr(cond, pick) || any(body),
        HirStmtKind::For { iter, body, .. } => expr(iter, pick) || any(body),
        HirStmtKind::Try { body, handlers, orelse, finally } => {
            any(body) || handlers.iter().any(|h| any(&h.body)) || orelse.as_deref().is_some_and(any) || finally.as_deref().is_some_and(any)
        }
        HirStmtKind::Match { expr: e, cases, .. } => {
            expr(e, pick) || cases.iter().any(|c| c.guard.as_ref().is_some_and(|g| expr(g, pick)) || any(&c.body))
        }
        HirStmtKind::Unsafe { body } | HirStmtKind::Block { stmts: body, .. } => any(body),
        HirStmtKind::Del { .. }
        | HirStmtKind::Break
        | HirStmtKind::Continue
        | HirStmtKind::Pass
        | HirStmtKind::Import { .. }
        | HirStmtKind::ImportFrom { .. }
        | HirStmtKind::TraitDef(_)
        | HirStmtKind::Extern { .. } => false,
    })
}

/// Does `pick` select an expression of these statements (every one,
/// those of their blocks and lambdas too; `pick` sees each)?
pub fn stmts_expr_where(stmts: &[HirStmt], pick: &mut dyn FnMut(&HirExpr) -> bool) -> bool {
    let mut found = false;
    let expr = |e: &HirExpr, pick: &mut dyn FnMut(&HirExpr) -> bool| {
        let mut f = false;
        walk_expr(e, &mut |x| {
            f |= pick(x);
            if let HirExprKind::Block { stmts, .. } = &x.kind {
                f |= stmts_expr_where(stmts, pick);
            }
        });
        f
    };
    for s in stmts {
        found |= match &s.kind {
            HirStmtKind::Binding { value, .. } => expr(value, pick),
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => expr(target, pick) | expr(value, pick),
            HirStmtKind::Assert { test, msg } => expr(test, pick) | msg.as_ref().is_some_and(|m| expr(m, pick)),
            HirStmtKind::Return { value } => value.as_ref().is_some_and(|v| expr(v, pick)),
            HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => expr(value, pick),
            HirStmtKind::Panic { msg } => msg.as_ref().is_some_and(|m| expr(m, pick)),
            HirStmtKind::FuncDef(f) => stmts_expr_where(&f.body, pick),
            HirStmtKind::ClassDef(HirClass { methods, .. }) | HirStmtKind::EnumDef(HirEnum { methods, .. }) => stmts_expr_where(methods, pick),
            HirStmtKind::OperatorDef { body, .. } => stmts_expr_where(body, pick),
            HirStmtKind::If { cond, body, elifs, orelse } => {
                let mut f = expr(cond, pick) | stmts_expr_where(body, pick);
                for (c, b) in elifs {
                    f |= expr(c, pick) | stmts_expr_where(b, pick);
                }
                f | orelse.as_deref().is_some_and(|b| stmts_expr_where(b, pick))
            }
            HirStmtKind::While { cond, body } => expr(cond, pick) | stmts_expr_where(body, pick),
            HirStmtKind::For { iter, body, .. } => expr(iter, pick) | stmts_expr_where(body, pick),
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                let mut f = stmts_expr_where(body, pick);
                for h in handlers {
                    f |= stmts_expr_where(&h.body, pick);
                }
                f | orelse.as_deref().is_some_and(|b| stmts_expr_where(b, pick)) | finally.as_deref().is_some_and(|b| stmts_expr_where(b, pick))
            }
            HirStmtKind::Match { expr: e, cases, .. } => {
                let mut f = expr(e, pick);
                for c in cases {
                    f |= c.guard.as_ref().is_some_and(|g| expr(g, pick)) | stmts_expr_where(&c.body, pick);
                }
                f
            }
            HirStmtKind::Unsafe { body } | HirStmtKind::Block { stmts: body, .. } => stmts_expr_where(body, pick),
            HirStmtKind::Del { .. }
            | HirStmtKind::Break
            | HirStmtKind::Continue
            | HirStmtKind::Pass
            | HirStmtKind::Import { .. }
            | HirStmtKind::ImportFrom { .. }
            | HirStmtKind::TraitDef(_)
            | HirStmtKind::Extern { .. } => false,
        };
    }
    found
}

/// Does an expression name one of `names` (a `Name` or a `move` of it),
/// in the statements of its blocks and in its lambdas too?
pub fn expr_names_any(e: &HirExpr, names: &std::collections::HashSet<String>) -> bool {
    expr_name_where(e, &|n| names.contains(n))
}

/// Does an expression name a name `pick` selects (as `expr_names_any`)?
pub fn expr_name_where(e: &HirExpr, pick: &dyn Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk_expr(e, &mut |x| match &x.kind {
        HirExprKind::Name(n) | HirExprKind::Move { name: n } => found |= pick(n),
        HirExprKind::Block { stmts, .. } => found |= stmts_name_where(stmts, pick),
        _ => {}
    });
    found
}

/// Lower one AST expression outside any module (a parameter's default
/// value, evaluated at call time).
pub fn lower_standalone_expr(e: &crate::ast::Expr) -> Result<HirExpr, HirError> {
    let mut l = Lowerer {
        counter: 0,
        module_aliases: std::collections::HashMap::new(),
        exports: std::collections::HashMap::new(),
        public_exports: std::collections::HashMap::new(),
        private_names: std::collections::HashMap::new(),
        linked: std::collections::HashMap::new(),
        names: std::collections::HashMap::new(),
        dotted: std::collections::HashMap::new(),
        own: std::collections::HashSet::new(),
        imports: std::collections::HashMap::new(),
        top: false,
        shadow: std::collections::HashSet::new(),
        module_key: String::new(),
        alias_names: std::collections::HashMap::new(),
    };
    l.lower_expr(e)
}

pub fn lower(module: &Module) -> Result<HirModule, HirError> {
    lower_alone(module, &std::collections::HashSet::new())
}

/// An input of the REPL: its `_` is the REPL's last value, which each
/// `_ = v` declares again; a function's is its own. `earlier`: the
/// earlier inputs' bindings, which its functions assign as their own
/// module's.
pub fn lower_snippet(module: &Module, earlier: &std::collections::HashSet<String>) -> Result<HirModule, HirError> {
    let mut m = lower_alone(module, &["_".to_string()].into_iter().collect())?;
    crate::module_vars::resolve(&mut m.stmts, earlier);
    for s in &mut m.stmts {
        if let HirStmtKind::Binding { mutable, name, .. } = &mut s.kind {
            *mutable |= name == "_" || name.starts_with(crate::discard::DISCARD);
        }
    }
    Ok(m)
}

fn lower_alone(module: &Module, globals: &std::collections::HashSet<String>) -> Result<HirModule, HirError> {
    let exports = std::collections::HashMap::new();
    let privates = std::collections::HashMap::new();
    let linked = std::collections::HashMap::new();
    let none = std::collections::HashSet::new();
    lower_with_imports(
        module,
        &ImportContext {
            exports: &exports,
            public_exports: &exports,
            private_names: &privates,
            module_key: String::new(),
            imports: &std::collections::HashMap::new(),
            linked: &linked,
            globals,
            variants: &none,
            aliases: &std::collections::HashMap::new(),
        },
    )
}

/// What a module may import (spec/modules.md): the module-level names of
/// every loaded module, by dotted key, and the names they link under.
pub struct ImportContext<'a> {
    pub exports: &'a std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the exports minus the `private` bindings: what `from m import x`
    /// and `m.x` may name
    pub public_exports: &'a std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the `private` module-level bindings, by module key (for the error)
    pub private_names: &'a std::collections::HashMap<String, std::collections::HashSet<String>>,
    pub module_key: String,
    /// this module's user imports as written (`index`) → the key of the
    /// module each loads (`mylib.index`)
    pub imports: &'a std::collections::HashMap<String, String>,
    /// a module-level name defined in more than one module links under
    /// its qualified name (`shapes.Vec2`): by module key, then name; a
    /// name absent here links under itself
    pub linked: &'a std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// the linked names of the program's module-level bindings (a
    /// binding to one inside a function assigns it)
    pub globals: &'a std::collections::HashSet<String>,
    /// the linked names of the program's enum variants
    pub variants: &'a std::collections::HashSet<String>,
    /// each module's type aliases, by module key then name: their types
    /// with every name the defining module resolves pinned to the name
    /// it links under (TYPE_PIN)
    pub aliases: &'a std::collections::HashMap<String, std::collections::HashMap<String, TypeExpr>>,
}

/// Lower with user imports resolved: `import a.b [as m]` binds a module
/// alias and `from a.b import x [as y]` a name; `m.x` and `y` lower to
/// the name `x` links under (itself, or `a.b.x` when another module
/// defines an `x` too), and so do this module's own definitions and the
/// uses that reach them. An import of a module that is not loaded, of a
/// name the module does not define, or of a name this module defines
/// itself, is an error.
pub fn lower_with_imports(module: &Module, ctx: &ImportContext) -> Result<HirModule, HirError> {
    let mut m = lower_with_imports_shadowed(module, ctx)?.0;
    lift_static_methods(&mut m);
    Ok(m)
}

/// `lower_with_imports`, and the linked names that an `m.x` of this
/// module reaches where a local binding of the same name is in scope:
/// each must link under a name of its own (`link` qualifies it).
pub fn lower_with_imports_shadowed(
    module: &Module,
    ctx: &ImportContext,
) -> Result<(HirModule, std::collections::HashSet<String>), HirError> {
    // the aliases this module imports: `from m import A [as B]` binds
    // B, `import m [as n]` binds `n.A`
    let mut imported_aliases = std::collections::HashMap::new();
    for s in &module.stmts {
        match &s.kind {
            StmtKind::Import { path, alias } if path.first().map(|p| p.as_str()) != Some("std") => {
                let written = path.join(".");
                let key = ctx.imports.get(&written).cloned().unwrap_or(written);
                let bound = alias.clone().unwrap_or_else(|| path.last().cloned().unwrap_or_default());
                for (a, t) in ctx.aliases.get(&key).into_iter().flatten() {
                    imported_aliases.insert(format!("{}.{}", bound, a), t.clone());
                }
            }
            StmtKind::ImportFrom { path, names } if path.first().map(|p| p.as_str()) != Some("std") => {
                let written = path.join(".");
                let key = ctx.imports.get(&written).cloned().unwrap_or(written);
                for n in names {
                    if let Some(t) = ctx.aliases.get(&key).and_then(|m| m.get(&n.name)) {
                        imported_aliases.insert(n.alias.clone().unwrap_or_else(|| n.name.clone()), t.clone());
                    }
                }
            }
            _ => {}
        }
    }
    let expanded = crate::ast::expand_aliases_with(module, &imported_aliases);
    let module = expanded.as_ref().unwrap_or(module);
    let mut l = Lowerer {
        counter: 0,
        module_aliases: std::collections::HashMap::new(),
        exports: ctx.exports.clone(),
        public_exports: ctx.public_exports.clone(),
        private_names: ctx.private_names.clone(),
        linked: ctx.linked.clone(),
        names: ctx.linked.get(&ctx.module_key).cloned().unwrap_or_default(),
        dotted: std::collections::HashMap::new(),
        own: ctx.exports.get(&ctx.module_key).cloned().unwrap_or_default(),
        imports: ctx.imports.clone(),
        top: true,
        shadow: shadowing_names(module),
        module_key: ctx.module_key.clone(),
        alias_names: ctx.aliases.iter().map(|(k, m)| (k.clone(), m.keys().cloned().collect())).collect(),
    };
    let mut stmts = Vec::new();
    for stmt in &module.stmts {
        l.lower_stmt_into(&mut stmts, stmt)?;
        // a @kernel entry point's `<name>__params`, a function of the module
        if let StmtKind::FuncDef(f) = &stmt.kind {
            if let Some(c) = crate::mir_wgsl::params_companion(f, stmt.span) {
                l.lower_stmt_into(&mut stmts, &c)?;
            }
        }
    }
    crate::discard::name_discards(&mut stmts, &ctx.module_key, ctx.globals.contains("_"));
    crate::module_vars::resolve(&mut stmts, &assignable_names(module, ctx));
    let hidden = hidden_names(module, ctx);
    let mut shadowed = std::collections::HashSet::new();
    if !l.names.is_empty() || !l.dotted.is_empty() || !l.module_aliases.is_empty() || !imported_aliases.is_empty() || !hidden.is_empty() {
        let mut r = Renamer {
            names: &l.names,
            dotted: &l.dotted,
            globals: ctx.globals,
            variants: ctx.variants,
            scopes: Vec::new(),
            shadowed: std::cell::RefCell::new(std::collections::HashSet::new()),
            hidden: &hidden,
            unseen: None,
            function: false,
        };
        r.stmts(&mut stmts);
        if let Some((n, k, span)) = r.unseen {
            let from = if k.is_empty() { "the program's entry module".to_string() } else { format!("`{}`", k) };
            let help = if k.is_empty() { String::new() } else { format!(" (`from {} import {}`)", k, n) };
            return Err(HirError {
                message: format!("`{}` is not defined in this module: it is defined in {}, which this module must import itself{}", n, from, help),
                span: Some(span),
            });
        }
        shadowed = r.shadowed.into_inner();
    }
    let mut out = HirModule { doc: module.doc.clone(), stmts };
    let known = variant_names(&out);
    resolve_patterns(&mut out, &known);
    Ok((out, shadowed))
}

/// The module-level bindings a function of the module assigns with
/// `x = ...`, as the module names them: its own, and those `from m import
/// x` brings.
fn assignable_names(module: &Module, ctx: &ImportContext) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for s in &module.stmts {
        match &s.kind {
            StmtKind::Binding { target, .. } => out.extend(crate::ast::target_names(target)),
            StmtKind::ImportFrom { path, names } if path.first().map(|p| p.as_str()) != Some("std") => {
                let written = path.join(".");
                let key = ctx.imports.get(&written).unwrap_or(&written);
                for n in names {
                    let linked = ctx.linked.get(key).and_then(|m| m.get(&n.name)).unwrap_or(&n.name);
                    if ctx.globals.contains(linked) {
                        out.insert(n.alias.clone().unwrap_or_else(|| n.name.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The module-level names of the program's other modules that a module
/// cannot see, each with its module's key: a module sees its own
/// definitions, the prelude, std and what it imports itself (a name
/// another module imports is not passed on). A builtin's or std's name,
/// an enum variant and a generated name (`k__wgsl`) are left out.
fn hidden_names(module: &Module, ctx: &ImportContext) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if ctx.exports.len() < 2 {
        return out;
    }
    let mut seen = crate::modules::exports_of(module);
    for s in &module.stmts {
        if let StmtKind::ImportFrom { names, .. } = &s.kind {
            seen.extend(names.iter().map(|n| n.alias.clone().unwrap_or_else(|| n.name.clone())));
        }
    }
    let mut builtin = crate::check::Checker::prelude_names();
    builtin.extend(crate::codegen::std_module_names());
    for (key, names) in ctx.exports {
        if key == &ctx.module_key {
            continue;
        }
        for n in names {
            let linked = ctx.linked.get(key).and_then(|m| m.get(n)).map_or(n.as_str(), |t| t.as_str());
            if seen.contains(n)
                || n == "main"
                || n.contains("__")
                || builtin.contains(n)
                || BUILTINS.contains(&n.as_str())
                || ctx.variants.contains(linked)
            {
                continue;
            }
            out.insert(n.clone(), key.clone());
        }
    }
    out
}

/// The mark of a std module's name reached through its alias (`m.f`
/// after `import std.x as m`) in a module that defines `f` itself: the
/// Renamer drops it and leaves the name to the std definition.
const STD_PIN: &str = "\u{1}std:";

/// The mark of a type name an imported type alias brings: already the
/// name it links under, which the Renamer only unmarks.
pub const TYPE_PIN: &str = "\u{1}type:";

/// The mark of a user module's name reached through its alias (`m.f`):
/// the Renamer drops it, and reports the name when a local binding of
/// the same name would capture it (`link` then links it qualified).
const MOD_PIN: &str = "\u{1}mod:";

/// The names Python's builtins lower from (std.builtins).
pub(crate) const BUILTINS: &[&str] = &["abs", "min", "max", "sum", "round", "sorted", "any", "all", "enumerate", "zip"];

/// A module's names that hide a builtin of the same name: its
/// module-level definitions and its imported names.
fn shadowing_names(module: &Module) -> std::collections::HashSet<String> {
    let mut out = crate::modules::exports_of(module);
    for s in &module.stmts {
        if let StmtKind::ImportFrom { names, .. } = &s.kind {
            for n in names {
                out.insert(n.alias.clone().unwrap_or_else(|| n.name.clone()));
            }
        }
    }
    out.retain(|n| BUILTINS.contains(&n.as_str()) || EMBEDS.contains(&n.as_str()));
    out
}

/// The calls replaced by a file's contents as the program is lowered
/// (a definition of the name in the module keeps its own).
const EMBEDS: &[&str] = &["embed_str", "embed_bytes"];

/// `embed_str("path")` / `embed_bytes("path")`: the file, its path
/// relative to the directory of the source file calling (the current
/// directory for a program without a path), read now: a string literal
/// of its text, or `__embed_bytes` of its bytes in hexadecimal.
fn embed_call(name: &str, args: &[Expr], keywords: &[(String, Expr)], span: Span) -> Result<HirExprKind, HirError> {
    let at = |message: String| HirError { message, span: Some(span) };
    let rel = match (args, keywords) {
        ([Expr { kind: ExprKind::Str { value, fstring: false, .. }, .. }], []) => value.clone(),
        _ => return Err(at(format!("`{}` takes one string literal, the file's path: the file is read when the program is compiled", name))),
    };
    let mut path = std::path::PathBuf::from(&rel);
    let caller_dir = crate::modules::file_name(span.file).and_then(|f| std::path::Path::new(&f).parent().map(|d| d.to_path_buf()));
    if path.is_relative() {
        if let Some(dir) = &caller_dir {
            path = dir.join(&rel);
        }
    }
    let real = crate::paths::canonical(&path).map_err(|e| at(format!("`{}`: cannot read {}: {}", name, path.display(), e)))?;
    let root = embed_root(caller_dir.as_deref());
    if !root.as_ref().is_some_and(|r| real.starts_with(r)) {
        let shown = root.map(|r| r.display().to_string()).unwrap_or_else(|| "the program's directory".to_string());
        return Err(at(format!(
            "`{}`: {} is outside {} (a program embeds the files of its project, the directory of its pat.toml, or without one of its own directory)",
            name,
            path.display(),
            shown
        )));
    }
    let data = std::fs::read(&real).map_err(|e| at(format!("`{}`: cannot read {}: {}", name, path.display(), e)))?;
    if name == "embed_str" {
        let text = String::from_utf8(data).map_err(|_| at(format!("`embed_str`: {} is not UTF-8 text (`embed_bytes` takes any bytes)", path.display())))?;
        return Ok(HirExprKind::Str(text));
    }
    let mut hex = String::with_capacity(data.len() * 2);
    for b in &data {
        hex.push_str(&format!("{:02x}", b));
    }
    Ok(HirExprKind::Call {
        func: Box::new(node(HirExprKind::Name("__embed_bytes".to_string()), span)),
        args: vec![node(HirExprKind::Str(hex), span)],
        keywords: vec![],
    })
}

/// The directory an `embed_str`/`embed_bytes` of a source file in
/// `caller_dir` reads within, its real path: the nearest directory up
/// from it that holds a `pat.toml` (its project, or a dependency's);
/// without one, the program's entry's directory when the caller is
/// within it, else the caller's own directory (the working directory
/// for a source without a file).
fn embed_root(caller_dir: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let dir = match caller_dir {
        Some(d) if !d.as_os_str().is_empty() => crate::paths::canonical(d).ok()?,
        _ => crate::paths::canonical(&std::env::current_dir().ok()?).ok()?,
    };
    if let Some(p) = dir.ancestors().find(|a| a.join("pat.toml").is_file()) {
        return Some(p.to_path_buf());
    }
    let entry_dir = crate::modules::entry_file_name()
        .and_then(|f| std::path::Path::new(&f).parent().map(|d| if d.as_os_str().is_empty() { std::path::PathBuf::from(".") } else { d.to_path_buf() }))
        .and_then(|d| crate::paths::canonical(&d).ok());
    match entry_dir {
        Some(e) if dir.starts_with(&e) => Some(e),
        _ => Some(dir),
    }
}

struct Lowerer {
    counter: usize,
    /// `import a.b as m` → m ↦ "a.b"
    module_aliases: std::collections::HashMap<String, String>,
    /// the loaded modules' module-level names, by dotted key
    exports: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the exports minus the `private` bindings (importable names)
    public_exports: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the `private` bindings, by dotted key
    private_names: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the qualified names of names defined in more than one module
    linked: std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// a name of this module → the name it links under, when they differ:
    /// its own qualified definitions, `from a.b import x [as y]`
    names: std::collections::HashMap<String, String>,
    /// `m.x` in a type, for each module alias `m` → the name `x` links under
    dotted: std::collections::HashMap<String, String>,
    /// this module's own module-level names
    own: std::collections::HashSet<String>,
    /// lowering the module's top-level statements (`private` bindings are
    /// only allowed there)
    top: bool,
    /// a user import as written → the key of the module it loads
    imports: std::collections::HashMap<String, String>,
    /// this module's module-level names and imported names: a builtin
    /// (`min`, `sum`, ...) it defines or imports is its own, not lowered
    /// to std.builtins
    shadow: std::collections::HashSet<String>,
    /// the type aliases of the loaded modules, by module key (importable
    /// names that are no definitions)
    alias_names: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// the dotted key of the module being lowered (its module-level hidden
    /// temporaries are named after it, so modules' temporaries differ)
    module_key: String,
}

impl Lowerer {
    /// The name `name` of module `key` links under.
    fn linked_name(&self, key: &str, name: &str) -> String {
        self.linked.get(key).and_then(|m| m.get(name)).cloned().unwrap_or_else(|| name.to_string())
    }

    /// The key of the module this module imports as `path`.
    fn import_key(&self, path: &[String]) -> String {
        let written = path.join(".");
        self.imports.get(&written).cloned().unwrap_or(written)
    }

    /// `std.X` names one of the std modules: those spec/stdlib.md
    /// documents and those runtime/std/ writes in pat.
    fn check_std_module(&self, path: &[String]) -> LResult<()> {
        const STD_MODULES: &[&str] = &[
            "args", "array", "bgzf", "char", "collections", "crypto", "csv", "dataframe", "datetime", "fs",
            "future", "gpu", "gz", "gzip", "hash", "http", "io", "json", "math", "net", "option", "parquet",
            "plot", "process", "ptr", "pty", "python", "random", "re", "result", "stats", "str", "sync",
            "table", "task", "time", "toml", "yaml", "zip",
        ];
        match path {
            [_, m] if STD_MODULES.contains(&m.as_str()) => Ok(()),
            _ => Err(self.err(format!("no std module `{}`", path.join(".")))),
        }
    }
}

type LResult<T> = Result<T, HirError>;

impl Lowerer {
    /// Is `iter` a call of the builtin `enumerate` (one or two arguments,
    /// or `start =`)?
    fn is_enumerate(&self, iter: &Expr) -> bool {
        let ExprKind::Call { func, args, keywords } = &strip_parens_expr(iter).kind else { return false };
        matches!(&func.kind, ExprKind::Name(n) if n == "enumerate" && !self.shadow.contains(n))
            && (args.len() == 2 && keywords.is_empty() || args.len() == 1 && keywords.iter().all(|(k, _)| k == "start"))
    }

    /// `for i, x in enumerate(xs, start)`: a counter beside a loop over xs
    /// (no list of pairs is built):
    /// `{ var c = start - 1; for x in xs: c += 1; i = c; body }`.
    fn lower_for_enumerate(&mut self, targets: &[String], mutable: bool, iter: &Expr, body: &[Stmt], span: Span) -> LResult<HirStmtKind> {
        let ExprKind::Call { func, args, keywords } = &strip_parens_expr(iter).kind else { unreachable!() };
        let at = func.span;
        let start = match (args.get(1), keywords.first()) {
            (Some(s), _) => self.lower_expr(s)?,
            (None, Some((_, s))) => self.lower_expr(s)?,
            (None, None) => node(HirExprKind::Int(0), at),
        };
        let c = self.fresh("__enum");
        let cname = |c: &str| node(HirExprKind::Name(c.to_string()), at);
        let one = || node(HirExprKind::Int(1), at);
        let init = node(HirExprKind::BinOp { op: crate::ast::BinOp::Sub, l: Box::new(start), r: Box::new(one()) }, at);
        let mut inner = vec![
            stmt_node(HirStmtKind::AugAssign { target: cname(&c), op: crate::ast::BinOp::Add, value: one() }, span),
            stmt_node(HirStmtKind::Binding { mutable, name: targets[0].clone(), ty: None, value: cname(&c) }, span),
        ];
        inner.extend(self.lower_stmts(body)?);
        let stmts = vec![
            stmt_node(HirStmtKind::Binding { mutable: true, name: c, ty: None, value: init }, span),
            stmt_node(
                HirStmtKind::For { targets: vec![targets[1].clone()], mutable, iter: self.lower_expr(&args[0])?, body: inner },
                span,
            ),
        ];
        Ok(HirStmtKind::Block { stmts, drops: Vec::new(), unwrap_results: true })
    }

    /// Whether a loop's iterable is `move f(...)`: the parser reads it as
    /// a call of `move f`.
    fn is_move_call(iter: &Expr) -> bool {
        matches!(&strip_parens_expr(iter).kind, ExprKind::Call { func, .. } if matches!(func.kind, ExprKind::Move { .. }))
    }

    /// `for x in move f(...)`: the call's result held by a hidden local
    /// the loop moves from, as `for x in move xs` (each element owned):
    /// `{ var r = f(...); for x in move r: body }`.
    fn lower_for_move_call(&mut self, targets: &[String], mutable: bool, iter: &Expr, body: &[Stmt], span: Span) -> LResult<HirStmtKind> {
        let at = strip_parens_expr(iter).span;
        let mut call = self.lower_expr(strip_parens_expr(iter))?;
        if let HirExprKind::Call { func, .. } = &mut call.kind {
            if let HirExprKind::Move { name } = &func.kind {
                func.kind = HirExprKind::Name(name.clone());
            }
        }
        let r = self.fresh("__moved");
        let stmts = vec![
            stmt_node(HirStmtKind::Binding { mutable: true, name: r.clone(), ty: None, value: call }, span),
            stmt_node(
                HirStmtKind::For {
                    targets: targets.to_vec(),
                    mutable,
                    iter: node(HirExprKind::Move { name: r }, at),
                    body: self.lower_stmts(body)?,
                },
                span,
            ),
        ];
        Ok(HirStmtKind::Block { stmts, drops: Vec::new(), unwrap_results: true })
    }

    /// A call of one of Python's builtins (BUILTINS), lowered to the
    /// std.builtins function of its form: by the number of arguments and
    /// the keywords given.
    fn builtin_call(&mut self, name: &str, args: &[Expr], keywords: &[(String, Expr)], span: Span, at: Span) -> LResult<HirExprKind> {
        let call = |f: &str, args: Vec<HirExpr>| HirExprKind::Call {
            func: Box::new(node(HirExprKind::Name(f.to_string()), at)),
            args,
            keywords: vec![],
        };
        // T's zero, at the call's type (an expression of its own span:
        // the checker keys types by span and kind)
        let end = Span { start: span.end, end: span.end, ..span };
        let zero = || node(
            HirExprKind::Call { func: Box::new(node(HirExprKind::Name("__zero".to_string()), end)), args: vec![], keywords: vec![] },
            end,
        );
        let kw: Vec<&str> = keywords.iter().map(|(k, _)| k.as_str()).collect();
        let kwarg = |l: &mut Self, k: &str| -> LResult<Option<HirExpr>> {
            match keywords.iter().find(|(n, _)| n == k) {
                Some((_, v)) => Ok(Some(l.lower_expr(v)?)),
                None => Ok(None),
            }
        };
        let bad = |l: &Self, what: &str| Err(l.err(format!("`{}()` takes {}", name, what)));
        let allowed = |ks: &[&str]| kw.iter().all(|k| ks.contains(k));
        Ok(match name {
            "abs" | "any" | "all" if args.len() == 1 && kw.is_empty() => {
                let x = self.lower_expr(&args[0])?;
                match name {
                    "abs" => call("__abs", vec![x, zero()]),
                    "any" => call("__any", vec![x]),
                    _ => call("__all", vec![x]),
                }
            }
            "abs" | "any" | "all" => return bad(self, "one argument"),
            "min" | "max" => {
                if !allowed(&["key", "default"]) || kw.len() > 1 || args.is_empty() || (args.len() > 1 && kw.contains(&"default")) {
                    return bad(self, "an iterable (with `key =` or `default =`), or two or more values (with `key =`)");
                }
                let key = kwarg(self, "key")?;
                let default = kwarg(self, "default")?;
                let mut xs = self.lower_exprs(args)?;
                if xs.len() == 1 {
                    let xs0 = xs.pop().unwrap();
                    match (key, default) {
                        (Some(k), _) => call(&format!("__{}_key", name), vec![xs0, k]),
                        (_, Some(d)) => call(&format!("__{}_or", name), vec![xs0, d]),
                        _ => call(&format!("__{}_of", name), vec![xs0]),
                    }
                } else if let Some(k) = key {
                    let list = node(HirExprKind::List(xs), span);
                    call(&format!("__{}_key", name), vec![list, k])
                } else {
                    // min(a, b, c) = min(min(a, b), c)
                    let f = format!("__{}2", name);
                    let mut it = xs.into_iter();
                    let first = it.next().unwrap();
                    let mut acc = first;
                    let rest: Vec<HirExpr> = it.collect();
                    let last = rest.len() - 1;
                    for (i, x) in rest.into_iter().enumerate() {
                        // an inner call's nodes take a span of their own
                        // (zero-width, at its last argument): the checker
                        // keys types by span and kind
                        let own = Span { start: x.span.start, end: x.span.start, ..x.span };
                        if i == last {
                            return Ok(call(&f, vec![acc, x]));
                        }
                        acc = node(
                            HirExprKind::Call { func: Box::new(node(HirExprKind::Name(f.clone()), own)), args: vec![acc, x], keywords: vec![] },
                            own,
                        );
                    }
                    return Err(self.err(format!("internal: `{}`'s fold over its arguments ended without a call", name)));
                }
            }
            "sum" => match (args.len(), kw.as_slice()) {
                (1, []) => call("__sum", vec![self.lower_expr(&args[0])?, zero()]),
                (2, []) => call("__sum", self.lower_exprs(args)?),
                (1, ["start"]) => call("__sum", vec![self.lower_expr(&args[0])?, kwarg(self, "start")?.unwrap()]),
                _ => return bad(self, "an iterable and an optional start"),
            },
            "round" => match (args.len(), kw.as_slice()) {
                (1, []) => call("__round", vec![self.lower_expr(&args[0])?]),
                (2, []) => call("__round_to", self.lower_exprs(args)?),
                (1, ["ndigits"]) => call("__round_to", vec![self.lower_expr(&args[0])?, kwarg(self, "ndigits")?.unwrap()]),
                _ => return bad(self, "a float and an optional number of digits"),
            },
            "sorted" => {
                if args.len() != 1 || !allowed(&["key", "reverse"]) {
                    return bad(self, "an iterable, `key =` and `reverse =`");
                }
                let xs = self.lower_expr(&args[0])?;
                let reverse = kwarg(self, "reverse")?.unwrap_or_else(|| node(HirExprKind::Bool(false), at));
                match kwarg(self, "key")? {
                    Some(k) => call("__sorted_key", vec![xs, k, reverse]),
                    None => call("__sorted", vec![xs, reverse]),
                }
            }
            "enumerate" => match (args.len(), kw.as_slice()) {
                (1, []) => call("__enumerate", vec![self.lower_expr(&args[0])?, node(HirExprKind::Int(0), at)]),
                (2, []) => call("__enumerate", self.lower_exprs(args)?),
                (1, ["start"]) => call("__enumerate", vec![self.lower_expr(&args[0])?, kwarg(self, "start")?.unwrap()]),
                _ => return bad(self, "an iterable and an optional start"),
            },
            "zip" => match (args.len(), kw.is_empty()) {
                (2, true) => call("__zip", self.lower_exprs(args)?),
                (3, true) => call("__zip3", self.lower_exprs(args)?),
                _ => return bad(self, "two or three iterables"),
            },
            // BUILTINS lists a name this match does not lower
            _ => return Err(self.err(format!("internal: no lowering of the builtin `{}`", name))),
        })
    }
}

/// The value a tuple assignment unpacks: the written right-hand side, or
/// (for a nested target) the already lowered element of the outer value.
enum TupleSource<'a> {
    Expr(&'a Expr),
    Hir(HirExpr),
}

/// The prefix of a tuple assignment's hidden temporaries (an element of
/// the value, or the whole value): a target takes its element over.
pub const UNPACK_TEMP: &str = "__unpack";
/// The prefix of the temporary of an element that is also one of the
/// statement's targets (`x, y = y, x`): it takes the value from the place
/// the statement assigns again.
pub const UNPACK_HANDOVER: &str = "__unpackmv";
/// The prefix of the temporary of a tuple value (`a, b = t`), followed by
/// the number of targets: the checker requires a tuple of that length.
pub const UNPACK_VALUE: &str = "__unpackv";

/// The number of targets a tuple value's temporary is unpacked into.
pub fn unpack_value_arity(name: &str) -> Option<usize> {
    let rest = name.strip_prefix(UNPACK_VALUE)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The names, fields and indexes a tuple assignment's target assigns.
fn target_places<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match &e.kind {
        ExprKind::Paren(inner) => target_places(inner, out),
        ExprKind::Tuple(items) => items.iter().for_each(|t| target_places(t, out)),
        _ => out.push(e),
    }
}

/// Whether two expressions name the same place: the same name, or the
/// same field or literal index of the same place (`self.x`, `xs[i]`).
fn same_place(a: &Expr, b: &Expr) -> bool {
    match (strip_parens(a), strip_parens(b)) {
        (ExprKind::Name(x), ExprKind::Name(y)) => x == y,
        (ExprKind::Attr { value: v, name: n }, ExprKind::Attr { value: w, name: m }) => n == m && same_place(v, w),
        (ExprKind::Index { value: v, index: i }, ExprKind::Index { value: w, index: j }) => {
            same_place(v, w)
                && match (strip_parens(i), strip_parens(j)) {
                    (ExprKind::Int(x), ExprKind::Int(y)) => x == y,
                    (ExprKind::Str { value: x, fstring: false, .. }, ExprKind::Str { value: y, fstring: false, .. }) => x == y,
                    _ => same_place(i, j),
                }
        }
        _ => false,
    }
}

fn node(kind: HirExprKind, span: Span) -> HirExpr {
    HirExpr { kind, span }
}

fn stmt_node(kind: HirStmtKind, span: Span) -> HirStmt {
    HirStmt { kind, span }
}

impl Lowerer {
    fn fresh(&mut self, base: &str) -> String {
        let n = self.counter;
        self.counter += 1;
        format!("{}{}", base, n)
    }

    fn err(&self, message: impl Into<String>) -> HirError {
        HirError { message: message.into(), span: None }
    }

    fn lower_stmts(&mut self, stmts: &[Stmt]) -> LResult<Vec<HirStmt>> {
        let saved_top = self.top;
        self.top = false;
        let mut out = Vec::new();
        for s in stmts {
            self.lower_stmt_into(&mut out, s)?;
        }
        self.top = saved_top;
        Ok(out)
    }

    /// Lower one statement into `out`: a tuple assignment becomes several
    /// statements in the enclosing scope (its new names are bound there).
    fn lower_stmt_into(&mut self, out: &mut Vec<HirStmt>, stmt: &Stmt) -> LResult<()> {
        if let StmtKind::Binding { mutable, ty: None, target, value, private } = &stmt.kind {
            if let ExprKind::Tuple(targets) = strip_parens(target) {
                if *private {
                    return Err(HirError { message: "`private` takes one name, not a tuple of targets".to_string(), span: Some(stmt.span) });
                }
                return self.lower_tuple_assign(out, targets, TupleSource::Expr(value), *mutable, stmt.span).map_err(|mut e| {
                    if e.span.is_none() {
                        e.span = Some(stmt.span);
                    }
                    e
                });
            }
        }
        out.push(self.lower_stmt(stmt)?);
        Ok(())
    }

    /// `a, (b, c), self.x, xs[i] = value`: the value's elements into hidden
    /// temporaries first (every element of a written tuple is evaluated
    /// before any target is assigned), then each target in turn, left to
    /// right, as the single-target statement `target = element`: a name
    /// binds a new name or assigns an existing `var` (`var a, b = ...`
    /// binds new mutable names), a field or an index is assigned. An
    /// element that is itself one of the targets (`x, y = y, x`) is handed
    /// over to its new target (its temporary is an UNPACK_HANDOVER one:
    /// the checker lets it take the value, which the statement replaces).
    fn lower_tuple_assign(&mut self, out: &mut Vec<HirStmt>, targets: &[Expr], value: TupleSource, mutable: bool, span: Span) -> LResult<()> {
        let prefix = |kind: &str, l: &Self| if l.top && !l.module_key.is_empty() { format!("{}_{}_", kind, l.module_key) } else { kind.to_string() };
        let sources: Vec<HirExpr> = match value {
            TupleSource::Expr(e) if matches!(strip_parens(e), ExprKind::Tuple(_)) => {
                let ExprKind::Tuple(values) = strip_parens(e) else { unreachable!() };
                if values.len() != targets.len() {
                    return Err(HirError {
                        message: format!("cannot assign {} values to {} targets", values.len(), targets.len()),
                        span: Some(e.span),
                    });
                }
                let mut places = Vec::new();
                for t in targets {
                    target_places(t, &mut places);
                }
                let mut names = Vec::new();
                for v in values {
                    let handed = places.iter().any(|p| same_place(p, v));
                    let t = self.fresh(&prefix(if handed { UNPACK_HANDOVER } else { UNPACK_TEMP }, self));
                    let lowered = self.lower_expr(v)?;
                    out.push(stmt_node(HirStmtKind::Binding { mutable: false, name: t.clone(), ty: None, value: lowered }, v.span));
                    names.push(node(HirExprKind::Name(t), v.span));
                }
                names
            }
            other => {
                let lowered = match other {
                    TupleSource::Expr(e) => self.lower_expr(e)?,
                    TupleSource::Hir(h) => h,
                };
                let at = lowered.span;
                let t = self.fresh(&prefix(&format!("{}{}_", UNPACK_VALUE, targets.len()), self));
                out.push(stmt_node(HirStmtKind::Binding { mutable: false, name: t.clone(), ty: None, value: lowered }, at));
                // each element read has a span of its own (the checker
                // records a type per span and kind): the value's position,
                // a distinct end
                let mut reads = Vec::new();
                for i in 0..targets.len() {
                    self.counter += 1;
                    let own = Span { end: usize::MAX - self.counter, ..at };
                    let tuple = node(HirExprKind::Name(t.clone()), own);
                    reads.push(node(HirExprKind::Index { value: Box::new(tuple), index: Box::new(node(HirExprKind::Int(i as i128), own)) }, own));
                }
                reads
            }
        };
        for (target, src) in targets.iter().zip(sources) {
            match strip_parens(target) {
                ExprKind::Name(name) => {
                    out.push(stmt_node(HirStmtKind::Binding { mutable, name: name.clone(), ty: None, value: src }, target.span));
                }
                ExprKind::Tuple(inner) => self.lower_tuple_assign(out, inner, TupleSource::Hir(src), mutable, target.span)?,
                _ => {
                    let place = self.lower_expr(strip_parens_expr(target))?;
                    out.push(stmt_node(HirStmtKind::Assign { target: place, value: src }, target.span));
                }
            }
        }
        Ok(())
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> LResult<HirStmt> {
        // `with` desugars to a whole scope node (fresh nodes need spans)
        if let StmtKind::With { items, body } = &stmt.kind {
            return self.lower_with(items, body, stmt.span);
        }
        // an error raised while lowering a statement is placed at it
        let kind = self.lower_stmt_kind(stmt).map_err(|mut e| {
            if e.span.is_none() {
                e.span = Some(stmt.span);
            }
            e
        })?;
        Ok(HirStmt { kind, span: stmt.span })
    }

    fn lower_stmt_kind(&mut self, stmt: &Stmt) -> LResult<HirStmtKind> {
        Ok(match &stmt.kind {
            StmtKind::Binding { mutable, ty, target, value, private } => {
                if *private && !self.top {
                    return Err(self.err("`private` is only for module-level bindings"));
                }
                let value = self.lower_expr(value)?;
                match &target.kind {
                    ExprKind::Name(name) => HirStmtKind::Binding {
                        mutable: *mutable,
                        name: name.clone(),
                        ty: ty.clone(),
                        value,
                    },
                    _ => HirStmtKind::Assign { target: self.lower_expr(target)?, value },
                }
            }
            StmtKind::AugAssign { target, op, value } => HirStmtKind::AugAssign {
                target: self.lower_expr(target)?,
                op: *op,
                value: self.lower_expr(value)?,
            },
            StmtKind::Del { name } => HirStmtKind::Del { name: name.clone() },
            StmtKind::Assert { test, msg } => HirStmtKind::Assert {
                test: self.lower_expr(test)?,
                msg: match msg {
                    Some(m) => Some(self.lower_expr(m)?),
                    None => None,
                },
            },
            StmtKind::Return { value } => HirStmtKind::Return {
                value: match value {
                    Some(e) => Some(self.lower_expr(e)?),
                    None => None,
                },
            },
            StmtKind::Raise { value } => HirStmtKind::Raise { value: self.lower_expr(value)? },
            // `yield v`: a call of the generator runtime's `__yield` (the
            // checker types it against the generator's item type; the
            // backends suspend there)
            StmtKind::Yield { value } => {
                let value = self.lower_expr(value)?;
                let func = HirExpr { kind: HirExprKind::Name(YIELD_FN.to_string()), span: stmt.span };
                HirStmtKind::Expr { expr: HirExpr { kind: HirExprKind::Call { func: Box::new(func), args: vec![value], keywords: vec![] }, span: stmt.span } }
            }
            StmtKind::Panic { msg } => HirStmtKind::Panic {
                msg: match msg {
                    Some(m) => Some(self.lower_expr(m)?),
                    None => None,
                },
            },
            StmtKind::Break => HirStmtKind::Break,
            StmtKind::Continue => HirStmtKind::Continue,
            StmtKind::Pass => HirStmtKind::Pass,
            // expanded where its name is written (ast::expand_aliases)
            StmtKind::TypeAlias { .. } => HirStmtKind::Pass,
            StmtKind::Import { path, alias } => {
                if path.first().map(|p| p.as_str()) != Some("std") {
                    let key = self.import_key(path);
                    if !self.exports.contains_key(&key) {
                        return Err(self.err(format!("cannot import `{}`: module not loaded", key)));
                    }
                    let bound = alias.clone().unwrap_or_else(|| path.last().cloned().unwrap_or_default());
                    for x in self.public_exports.get(&key).cloned().unwrap_or_default() {
                        let target = self.linked_name(&key, &x);
                        self.dotted.insert(format!("{}.{}", bound, x), target);
                    }
                    self.module_aliases.insert(bound, key);
                } else {
                    self.check_std_module(path)?;
                    // `m.x` of a std module is its builtin `x`
                    let bound = alias.clone().unwrap_or_else(|| path.last().cloned().unwrap_or_default());
                    self.module_aliases.insert(bound, path.join("."));
                }
                HirStmtKind::Import { path: path.clone(), alias: alias.clone() }
            }
            StmtKind::ImportFrom { path, names } => {
                if path.first().map(|p| p.as_str()) != Some("std") {
                    let key = self.import_key(path);
                    let Some(exported) = self.exports.get(&key).cloned() else {
                        return Err(self.err(format!("cannot import `{}`: module not loaded", key)));
                    };
                    let public = self.public_exports.get(&key).cloned().unwrap_or_default();
                    let privates = self.private_names.get(&key).cloned().unwrap_or_default();
                    for n in names {
                        // a type alias: expanded where it is written
                        if self.alias_names.get(&key).is_some_and(|a| a.contains(&n.name)) {
                            continue;
                        }
                        if !exported.contains(&n.name) {
                            return Err(self.err(format!("`{}` has no name `{}`", key, n.name)));
                        }
                        if !public.contains(&n.name) {
                            return Err(self.err(format!("name `{}` of module `{}` is private", n.name, key)));
                        }
                        let bound = n.alias.clone().unwrap_or_else(|| n.name.clone());
                        if self.own.contains(&bound) {
                            return Err(self.err(format!(
                                "`{}` is imported from `{}` and defined in this module (import it under another name: `{} as ...`)",
                                bound, key, n.name
                            )));
                        }
                        let target = self.linked_name(&key, &n.name);
                        if bound != target {
                            self.names.insert(bound, target);
                        }
                    }
                } else {
                    self.check_std_module(path)?;
                    // a std name under another name is the builtin
                    for n in names {
                        if let Some(a) = &n.alias {
                            self.names.insert(a.clone(), n.name.clone());
                        }
                    }
                }
                HirStmtKind::ImportFrom { path: path.clone(), names: names.clone() }
            }
            StmtKind::Expr { expr } => HirStmtKind::Expr { expr: self.lower_expr(expr)? },
            StmtKind::FuncDef(f) => HirStmtKind::FuncDef(HirFunc {
                name: f.name.clone(),
                type_params: f.type_params.clone(),
                params: f.params.clone(),
                ret: f.ret.clone(),
                throws: f.throws.clone(),
                doc: f.doc.clone(),
                body: self.lower_stmts(&f.body)?,
                is_async: f.is_async,
                is_export: f.is_export,
                decorators: f.decorators.clone(),
            }),
            StmtKind::ClassDef(s) => HirStmtKind::ClassDef(HirClass {
                name: s.name.clone(),
                type_params: s.type_params.clone(),
                doc: s.doc.clone(),
                fields: s.fields.clone(),
                decorators: s.decorators.clone(),
                methods: self.lower_stmts(&s.methods)?,
            }),
            StmtKind::EnumDef(e) => HirStmtKind::EnumDef(HirEnum {
                name: e.name.clone(),
                type_params: e.type_params.clone(),
                doc: e.doc.clone(),
                variants: e.variants.clone(),
                methods: self.lower_stmts(&e.methods)?,
                decorators: e.decorators.clone(),
            }),
            StmtKind::TraitDef(t) => HirStmtKind::TraitDef(HirTrait {
                name: t.name.clone(),
                type_params: t.type_params.clone(),
                doc: t.doc.clone(),
                items: t.items.clone(),
            }),
            // `@trait(Call) operator ()(self, ...)`: the method `__call`;
            // a call of an instance is a call of it (checker, MIR)
            StmtKind::OperatorDef { op: OpSig::Call, params, ret, throws, doc, body, decorators, .. } => {
                HirStmtKind::FuncDef(HirFunc {
                    name: "__call".to_string(),
                    type_params: vec![],
                    params: params.clone(),
                    ret: ret.clone(),
                    throws: throws.clone(),
                    doc: doc.clone(),
                    body: self.lower_stmts(body)?,
                    is_async: false,
                    is_export: false,
                    decorators: decorators
                        .iter()
                        .filter(|d| !(d.name == "trait" && d.arg.as_ref().map(crate::ast::type_expr_name).as_deref() == Some("Call")))
                        .cloned()
                        .collect(),
                })
            }
            // `@trait(Compare) operator >(self, other) -> R`: the method
            // `__gt__` (Python's names); a comparison of an instance is a
            // call of it (checker, MIR)
            StmtKind::OperatorDef { op, type_params, params, ret, throws, doc, body, decorators }
                if op.comparison().is_some()
                    && decorators.iter().any(|d| d.name == "trait" && d.arg.as_ref().map(crate::ast::type_expr_name).as_deref() == Some("Compare")) =>
            {
                HirStmtKind::FuncDef(HirFunc {
                    name: crate::ast::compare_method(op.comparison().unwrap()).unwrap().to_string(),
                    type_params: type_params.clone(),
                    params: params.clone(),
                    ret: ret.clone(),
                    throws: throws.clone(),
                    doc: doc.clone(),
                    body: self.lower_stmts(body)?,
                    is_async: false,
                    is_export: false,
                    decorators: decorators
                        .iter()
                        .filter(|d| !(d.name == "trait" && d.arg.as_ref().map(crate::ast::type_expr_name).as_deref() == Some("Compare")))
                        .cloned()
                        .collect(),
                })
            }
            StmtKind::OperatorDef { type_params, .. } if !type_params.is_empty() => {
                return Err(self.err("only a `Compare` impl's comparison takes type parameters (`@trait(Compare) operator >[T](self, other: T)`)"));
            }
            StmtKind::OperatorDef { op, params, ret, throws, doc, body, decorators, .. } => HirStmtKind::OperatorDef {
                op: *op,
                params: params.clone(),
                ret: ret.clone(),
                throws: throws.clone(),
                doc: doc.clone(),
                body: self.lower_stmts(body)?,
                decorators: decorators.clone(),
            },
            StmtKind::If { cond, body, elifs, orelse } => HirStmtKind::If {
                cond: self.lower_expr(cond)?,
                body: self.lower_stmts(body)?,
                elifs: {
                    let mut out = Vec::new();
                    for (c, b) in elifs {
                        out.push((self.lower_expr(c)?, self.lower_stmts(b)?));
                    }
                    out
                },
                orelse: match orelse {
                    Some(b) => Some(self.lower_stmts(b)?),
                    None => None,
                },
            },
            StmtKind::While { cond, body } => HirStmtKind::While {
                cond: self.lower_expr(cond)?,
                body: self.lower_stmts(body)?,
            },
            StmtKind::For { targets, mutable, iter, body } if targets.len() == 2 && self.is_enumerate(iter) => {
                self.lower_for_enumerate(targets, *mutable, iter, body, stmt.span)?
            }
            StmtKind::For { targets, mutable, iter, body } if Self::is_move_call(iter) => {
                self.lower_for_move_call(targets, *mutable, iter, body, stmt.span)?
            }
            StmtKind::For { targets, mutable, iter, body } => HirStmtKind::For {
                targets: targets.clone(),
                mutable: *mutable,
                iter: self.lower_expr(iter)?,
                body: self.lower_stmts(body)?,
            },
            StmtKind::Try { body, handlers, orelse, finally } => HirStmtKind::Try {
                body: self.lower_stmts(body)?,
                handlers: {
                    let mut out = Vec::new();
                    for h in handlers {
                        out.push(HirHandler {
                            ty: h.ty.clone(),
                            name: h.name.clone(),
                            body: self.lower_stmts(&h.body)?,
                        });
                    }
                    out
                },
                orelse: match orelse {
                    Some(b) => Some(self.lower_stmts(b)?),
                    None => None,
                },
                finally: match finally {
                    Some(b) => Some(self.lower_stmts(b)?),
                    None => None,
                },
            },
            StmtKind::Match { expr, cases } => HirStmtKind::Match {
                exhaustive: false,
                expr: self.lower_expr(expr)?,
                cases: {
                    let mut out = Vec::new();
                    for c in cases {
                        out.push(HirCase {
                            pattern: self.lower_pattern(&c.pattern)?,
                            guard: match &c.guard {
                                Some(g) => Some(self.lower_expr(g)?),
                                None => None,
                            },
                            body: self.lower_stmts(&c.body)?,
                        });
                    }
                    out
                },
            },
            StmtKind::Extern { abi, fns } => HirStmtKind::Extern { abi: abi.clone(), fns: fns.clone() },
            StmtKind::Unsafe { body } => HirStmtKind::Unsafe { body: self.lower_stmts(body)? },
            // intercepted in lower_stmt (desugared to a scope node)
            StmtKind::With { .. } => return Err(self.err("internal: a `with` statement reached lower_stmt_kind (lower_stmt desugars it)")),
        })
    }

    /// `with x = e, y = f: body` → `Block { [x = e, y = f, ...body], drops: [y, x] }`
    fn lower_with(&mut self, items: &[WithItem], body: &[Stmt], span: Span) -> LResult<HirStmt> {
        let mut stmts = Vec::new();
        let mut drops = Vec::new();
        for item in items {
            stmts.push(stmt_node(
                HirStmtKind::Binding {
                    mutable: item.mutable,
                    name: item.name.clone(),
                    ty: None,
                    value: self.lower_expr(&item.expr)?,
                },
                span,
            ));
            drops.push(item.name.clone());
        }
        // the body is a scope of its own, without the unwrapping: a
        // binding there is an ordinary one (`x = e` assigns an enclosing
        // `var x`), only the items bind a Result's Ok value
        let body = self.lower_stmts(body)?;
        stmts.push(stmt_node(HirStmtKind::Block { stmts: body, drops: Vec::new(), unwrap_results: false }, span));
        drops.reverse(); // drop in reverse declaration order
        Ok(stmt_node(HirStmtKind::Block { stmts, drops, unwrap_results: true }, span))
    }

    fn lower_expr(&mut self, expr: &Expr) -> LResult<HirExpr> {
        // desugared forms produce whole nodes (fresh nodes need spans)
        match &expr.kind {
            ExprKind::Paren(inner) => return self.lower_expr(inner),
            ExprKind::Str { value, fstring: true, .. } => return self.lower_fstring(value, expr.span),
            ExprKind::ListComp { elt, targets, iter, cond } => {
                return self.lower_list_comp(elt, targets, iter, cond, expr.span);
            }
            ExprKind::DictComp { key, value, targets, iter, cond } => {
                return self.lower_dict_comp(key, value, targets, iter, cond, expr.span);
            }
            _ => {}
        }
        let kind = self.lower_expr_kind(expr)?;
        Ok(HirExpr { kind, span: expr.span })
    }

    fn lower_expr_kind(&mut self, expr: &Expr) -> LResult<HirExprKind> {
        Ok(match &expr.kind {
            ExprKind::Paren(inner) => return self.lower_expr_kind(inner),
            ExprKind::Int(i) => HirExprKind::Int(*i),
            ExprKind::Float(f) => HirExprKind::Float(*f),
            ExprKind::Str { value, .. } => HirExprKind::Str(value.clone()),
            ExprKind::Char(c) => HirExprKind::Char(*c),
            ExprKind::Bool(b) => HirExprKind::Bool(*b),
            ExprKind::None => HirExprKind::None,
            // `from m import x as y`: y is x
            // resolved after lowering (Renamer), with the local scopes known
            ExprKind::Name(name) => HirExprKind::Name(name.clone()),
            ExprKind::List(elems) => HirExprKind::List(self.lower_exprs(elems)?),
            ExprKind::Tuple(elems) => HirExprKind::Tuple(self.lower_exprs(elems)?),
            ExprKind::Dict(entries) => {
                let mut out = Vec::new();
                for (k, v) in entries {
                    out.push((self.lower_expr(k)?, self.lower_expr(v)?));
                }
                HirExprKind::Dict(out)
            }
            ExprKind::Set(elems) => HirExprKind::Set(self.lower_exprs(elems)?),
            ExprKind::BinOp { op, left, right } => HirExprKind::BinOp {
                op: *op,
                l: Box::new(self.lower_expr(left)?),
                r: Box::new(self.lower_expr(right)?),
            },
            // `-128` is one literal (it fits an `int8`; `-1` does not fit
            // a `uint8`)
            ExprKind::UnaryOp { op: UnOp::Neg, operand } if matches!(strip_parens(operand), ExprKind::Int(_)) => {
                let ExprKind::Int(i) = strip_parens(operand) else { unreachable!() };
                HirExprKind::Int(-*i)
            }
            ExprKind::UnaryOp { op, operand } => HirExprKind::UnaryOp {
                op: *op,
                e: Box::new(self.lower_expr(operand)?),
            },
            ExprKind::BoolOp { op, values } => HirExprKind::BoolOp {
                op: *op,
                values: self.lower_exprs(values)?,
            },
            ExprKind::Not(e) => HirExprKind::Not(Box::new(self.lower_expr(e)?)),
            // a match expression: a block binding its value, set by the
            // arm that matches (`__zero()` stands for the value until then:
            // the arms' type is inferred from the assignments)
            ExprKind::Match { subject, arms } => {
                let span = expr.span;
                let tmp = self.fresh("__matchv");
                let name = |s: &str| HirExpr { kind: HirExprKind::Name(s.to_string()), span };
                let mut cases = Vec::new();
                for a in arms {
                    let value = self.lower_expr(&a.value)?;
                    cases.push(HirCase {
                        pattern: self.lower_pattern(&a.pattern)?,
                        guard: match &a.guard {
                            Some(g) => Some(self.lower_expr(g)?),
                            None => None,
                        },
                        body: vec![HirStmt { kind: HirStmtKind::Assign { target: name(&tmp), value }, span: a.value.span }],
                    });
                }
                let zero = HirExpr {
                    kind: HirExprKind::Call { func: Box::new(name("__zero")), args: vec![], keywords: vec![] },
                    span,
                };
                HirExprKind::Block {
                    stmts: vec![
                        HirStmt { kind: HirStmtKind::Binding { mutable: true, name: tmp.clone(), ty: None, value: zero }, span },
                        HirStmt { kind: HirStmtKind::Match { expr: self.lower_expr(subject)?, cases, exhaustive: true }, span },
                    ],
                    value: Box::new(name(&tmp)),
                }
            }
            ExprKind::Range { lo, hi } => HirExprKind::Call {
                func: Box::new(HirExpr { kind: HirExprKind::Name("range".to_string()), span: expr.span }),
                args: vec![self.lower_expr(lo)?, self.lower_expr(hi)?],
                keywords: vec![],
            },
            ExprKind::Compare { ops, operands } => {
                let mut operands = self.lower_exprs(operands)?;
                // `x in (a, b)`: the tuple literal's elements as a list's
                // (one element type, searched in order)
                for (i, op) in ops.iter().enumerate() {
                    if matches!(op, CompOp::In | CompOp::NotIn) {
                        if let Some(c) = operands.get_mut(i + 1) {
                            if let HirExprKind::Tuple(xs) = &mut c.kind {
                                if !xs.is_empty() {
                                    c.kind = HirExprKind::List(std::mem::take(xs));
                                }
                            }
                        }
                    }
                }
                HirExprKind::Compare { ops: ops.clone(), operands }
            }
            ExprKind::TryExpr { body, error, fallback } => HirExprKind::TryExpr {
                body: Box::new(self.lower_expr(body)?),
                error: error.clone(),
                fallback: Box::new(self.lower_expr(fallback)?),
            },
            ExprKind::Cond { test, body, orelse } => HirExprKind::Cond {
                test: Box::new(self.lower_expr(test)?),
                body: Box::new(self.lower_expr(body)?),
                orelse: Box::new(self.lower_expr(orelse)?),
            },
            ExprKind::Lambda { params, var_params, body, move_ } => HirExprKind::Lambda {
                params: params.clone(),
                var_params: var_params.clone(),
                body: Box::new(self.lower_expr(body)?),
                move_: *move_,
            },
            // `int()`, `float()`, `bool()`, `str()`: Python's empty value,
            // the conversion of it (`int(0)`), so every mode has its type
            ExprKind::Call { func, args, keywords }
                if args.is_empty()
                    && keywords.is_empty()
                    && matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "int" | "float" | "bool" | "str") && !self.shadow.contains(n)) =>
            {
                let ExprKind::Name(n) = &func.kind else { unreachable!() };
                let empty = match n.as_str() {
                    "int" => HirExprKind::Int(0),
                    "float" => HirExprKind::Float(0.0),
                    "bool" => HirExprKind::Bool(false),
                    _ => HirExprKind::Str(String::new()),
                };
                let end = Span { start: expr.span.end, end: expr.span.end, ..expr.span };
                HirExprKind::Call {
                    func: Box::new(HirExpr { kind: HirExprKind::Name(n.clone()), span: func.span }),
                    args: vec![HirExpr { kind: empty, span: end }],
                    keywords: vec![],
                }
            }
            ExprKind::Call { func, args, keywords }
                if matches!(&func.kind, ExprKind::Name(n) if EMBEDS.contains(&n.as_str()) && !self.shadow.contains(n)) =>
            {
                let ExprKind::Name(n) = &func.kind else { unreachable!() };
                embed_call(n, args, keywords, expr.span)?
            }
            ExprKind::Call { func, args, keywords }
                if matches!(&func.kind, ExprKind::Name(n) if BUILTINS.contains(&n.as_str()) && !self.shadow.contains(n)) =>
            {
                let ExprKind::Name(n) = &func.kind else { unreachable!() };
                self.builtin_call(n, args, keywords, expr.span, func.span)?
            }
            ExprKind::Call { func, args, keywords } => HirExprKind::Call {
                func: Box::new(self.lower_expr(func)?),
                args: self.lower_exprs(args)?,
                keywords: {
                    let mut out = Vec::new();
                    for (n, v) in keywords {
                        out.push((n.clone(), self.lower_expr(v)?));
                    }
                    out
                },
            },
            ExprKind::Attr { value, name } => {
                // `m.f` on a module alias is the module-level name `f`
                if let ExprKind::Name(alias) = &value.kind {
                    if let Some(key) = self.module_aliases.get(alias) {
                        if key.starts_with("std.") {
                            // the module's own definition of the name links
                            // under its qualified name (the Renamer rewrites
                            // the plain name to it): the std one is pinned
                            if self.names.contains_key(name) {
                                return Ok(HirExprKind::Name(format!("{}{}", STD_PIN, name)));
                            }
                            return Ok(HirExprKind::Name(name.clone()));
                        }
                        let exported = self.exports.get(key).map(|e| e.contains(name)).unwrap_or(false);
                        if !exported {
                            return Err(self.err(format!("`{}` has no name `{}`", alias, name)));
                        }
                        let public = self.public_exports.get(key).map(|e| e.contains(name)).unwrap_or(false);
                        if !public {
                            return Err(self.err(format!("name `{}` of module `{}` is private", name, alias)));
                        }
                        return Ok(HirExprKind::Name(format!("{}{}", MOD_PIN, self.linked_name(key, name))));
                    }
                }
                HirExprKind::Attr {
                    value: Box::new(self.lower_expr(value)?),
                    name: name.clone(),
                }
            }
            ExprKind::Index { value, index } => HirExprKind::Index {
                value: Box::new(self.lower_expr(value)?),
                index: Box::new(self.lower_expr(index)?),
            },
            // `lo:hi` in a multi-axis subscript: `__slice(lo, hi)` (an
            // omitted bound is 0 / the end)
            ExprKind::SliceItem { lower, upper } => {
                let bound = |b: &Option<Box<Expr>>, l: &mut Self, default: i128| -> LResult<HirExpr> {
                    Ok(match b {
                        Some(e) => l.lower_expr(e)?,
                        None => node(HirExprKind::Int(default), expr.span),
                    })
                };
                let lo = bound(lower, self, 0)?;
                let hi = bound(upper, self, i64::MAX as i128)?;
                HirExprKind::Call {
                    func: Box::new(node(HirExprKind::Name("__slice".to_string()), expr.span)),
                    args: vec![lo, hi],
                    keywords: vec![],
                }
            }
            ExprKind::Slice { value, lower, upper } => HirExprKind::Slice {
                value: Box::new(self.lower_expr(value)?),
                lower: match lower {
                    Some(e) => Some(Box::new(self.lower_expr(e)?)),
                    None => None,
                },
                upper: match upper {
                    Some(e) => Some(Box::new(self.lower_expr(e)?)),
                    None => None,
                },
            },
            ExprKind::Move { name } => HirExprKind::Move { name: name.clone() },
            ExprKind::Await { expr } => HirExprKind::Await { expr: Box::new(self.lower_expr(expr)?) },
            ExprKind::Spawn { expr } => HirExprKind::Spawn { expr: Box::new(self.lower_expr(expr)?) },
            ExprKind::Propagate(e) => HirExprKind::Propagate { expr: Box::new(self.lower_expr(e)?) },
            // intercepted in lower_expr (desugared to scope nodes)
            ExprKind::ListComp { .. } | ExprKind::DictComp { .. } => {
                return Err(self.err("internal: a comprehension reached lower_expr_kind (lower_expr desugars it)"));
            }
            // f-strings are intercepted in lower_expr
            ExprKind::Str { fstring: true, .. } => return Err(self.err("internal: an f-string reached lower_expr_kind (lower_expr desugars it)")),
        })
    }

    fn lower_exprs(&mut self, exprs: &[Expr]) -> LResult<Vec<HirExpr>> {
        let mut out = Vec::new();
        for e in exprs {
            out.push(self.lower_expr(e)?);
        }
        Ok(out)
    }

    fn lower_pattern(&mut self, pat: &Pattern) -> LResult<HirPattern> {
        Ok(match pat {
            Pattern::Literal(e) => HirPattern::Literal(self.lower_expr(e)?),
            Pattern::Wildcard => HirPattern::Wildcard,
            Pattern::Binding(name) => HirPattern::Binding(name.clone()),
            Pattern::Variant { name, sub } => HirPattern::Variant {
                name: name.clone(),
                sub: {
                    let mut out = Vec::new();
                    for p in sub {
                        out.push(self.lower_pattern(p)?);
                    }
                    out
                },
            },
            Pattern::Tuple(subs) => HirPattern::Tuple({
                let mut out = Vec::new();
                for p in subs {
                    out.push(self.lower_pattern(p)?);
                }
                out
            }),
        })
    }

    /// `[elt for x in xs if cond]` → an immediately-evaluated scope:
    /// `{ var __out0 = list(); for x in xs { if cond { __out0.append(elt) } }; __out0 }`
    fn lower_list_comp(
        &mut self,
        elt: &Expr,
        targets: &[String],
        iter: &Expr,
        cond: &Option<Box<Expr>>,
        span: Span,
    ) -> LResult<HirExpr> {
        let out = self.fresh("__out");
        let append = node(
            HirExprKind::Call {
                func: Box::new(node(
                    HirExprKind::Attr {
                        value: Box::new(node(HirExprKind::Name(out.clone()), span)),
                        name: "append".to_string(),
                    },
                    span,
                )),
                args: vec![self.lower_expr(elt)?],
                keywords: vec![],
            },
            span,
        );
        let if_stmt = stmt_node(
            HirStmtKind::If {
                cond: match cond {
                    Some(c) => self.lower_expr(c)?,
                    None => node(HirExprKind::Bool(true), span),
                },
                body: vec![stmt_node(HirStmtKind::Expr { expr: append }, span)],
                elifs: vec![],
                orelse: None,
            },
            span,
        );
        // over a range, the list's length known first: one allocation
        let reserve = match cond {
            None => self.range_len(iter)?,
            Some(_) => None,
        }
        .map(|(n, at)| {
            let method = node(HirExprKind::Attr { value: Box::new(node(HirExprKind::Name(out.clone()), span)), name: "reserve".to_string() }, at);
            stmt_node(HirStmtKind::Expr { expr: node(HirExprKind::Call { func: Box::new(method), args: vec![n], keywords: vec![] }, at) }, at)
        });
        let mut stmts = vec![
                    stmt_node(
                        HirStmtKind::Binding {
                            mutable: true,
                            name: out.clone(),
                            ty: None,
                            value: node(
                                HirExprKind::Call {
                                    func: Box::new(node(HirExprKind::Name("list".to_string()), span)),
                                    args: vec![],
                                    keywords: vec![],
                                },
                                span,
                            ),
                        },
                        span,
                    ),
                    stmt_node(
                        HirStmtKind::For {
                            targets: targets.to_vec(),
                            mutable: false,
                            iter: self.lower_expr(iter)?,
                            body: vec![if_stmt],
                        },
                        span,
                    ),
        ];
        if let Some(r) = reserve {
            stmts.insert(1, r);
        }
        Ok(node(
            HirExprKind::Block {
                stmts,
                value: Box::new(node(HirExprKind::Name(out), span)),
            },
            span,
        ))
    }

    /// The length of `range(n)` or `range(a, b)` when its arguments are
    /// plain (names, literals, fields, `len(name)`: nothing evaluated
    /// twice runs anything), lowered, and the span of `range`; None
    /// otherwise.
    fn range_len(&mut self, iter: &Expr) -> LResult<Option<(HirExpr, Span)>> {
        fn plain(e: &Expr) -> bool {
            match &e.kind {
                ExprKind::Name(_) | ExprKind::Int(_) => true,
                ExprKind::Attr { value, .. } => plain(value),
                ExprKind::Paren(inner) => plain(inner),
                ExprKind::Call { func, args, keywords } => matches!(&func.kind, ExprKind::Name(n) if n == "len") && args.len() == 1 && keywords.is_empty() && plain(&args[0]),
                _ => false,
            }
        }
        let ExprKind::Call { func, args, keywords } = &iter.kind else { return Ok(None) };
        if !matches!(&func.kind, ExprKind::Name(n) if n == "range") || !keywords.is_empty() || !args.iter().all(plain) {
            return Ok(None);
        }
        // (range's bounds are ints; the nodes made take spans no other
        // node of their kind has: the checker keys types by span and kind)
        Ok(match args.as_slice() {
            [n] => Some((self.lower_expr(n)?, func.span)),
            [a, b] => {
                let (b, a) = (self.lower_expr(b)?, self.lower_expr(a)?);
                Some((node(HirExprKind::BinOp { op: crate::ast::BinOp::Sub, l: Box::new(b), r: Box::new(a) }, iter.span), func.span))
            }
            _ => None,
        })
    }

    /// `{k: v for x in xs if cond}` → same shape, with index assignment.
    fn lower_dict_comp(
        &mut self,
        key: &Expr,
        value: &Expr,
        targets: &[String],
        iter: &Expr,
        cond: &Option<Box<Expr>>,
        span: Span,
    ) -> LResult<HirExpr> {
        let out = self.fresh("__out");
        let set = stmt_node(
            HirStmtKind::Assign {
                target: node(
                    HirExprKind::Index {
                        value: Box::new(node(HirExprKind::Name(out.clone()), span)),
                        index: Box::new(self.lower_expr(key)?),
                    },
                    span,
                ),
                value: self.lower_expr(value)?,
            },
            span,
        );
        let if_stmt = stmt_node(
            HirStmtKind::If {
                cond: match cond {
                    Some(c) => self.lower_expr(c)?,
                    None => node(HirExprKind::Bool(true), span),
                },
                body: vec![set],
                elifs: vec![],
                orelse: None,
            },
            span,
        );
        Ok(node(
            HirExprKind::Block {
                stmts: vec![
                    stmt_node(
                        HirStmtKind::Binding {
                            mutable: true,
                            name: out.clone(),
                            ty: None,
                            value: node(
                                HirExprKind::Call {
                                    func: Box::new(node(HirExprKind::Name("dict".to_string()), span)),
                                    args: vec![],
                                    keywords: vec![],
                                },
                                span,
                            ),
                        },
                        span,
                    ),
                    stmt_node(
                        HirStmtKind::For {
                            targets: targets.to_vec(),
                            mutable: false,
                            iter: self.lower_expr(iter)?,
                            body: vec![if_stmt],
                        },
                        span,
                    ),
                ],
                value: Box::new(node(HirExprKind::Name(out), span)),
            },
            span,
        ))
    }

    /// `f"a{x}b"` → `"a" + __display(x) + "b"` (`{{`/`}}` are literal
    /// braces). A field's expression is ordinary code (Python 3.12): the
    /// lexer kept it as written, and it parses inside parentheses, so it
    /// may span lines and `{1, 2}` is a tuple as in Python.
    fn lower_fstring(&mut self, raw: &str, span: Span) -> LResult<HirExpr> {
        let mut parts: Vec<HirExpr> = Vec::new();
        let mut lit = String::new();
        let mut i = 0usize;
        while i < raw.len() {
            let rest = &raw[i..];
            let c = rest.chars().next().unwrap();
            if rest.starts_with("{{") || rest.starts_with("}}") {
                lit.push(c);
                i += 2;
                continue;
            }
            if c != '{' {
                lit.push(c);
                i += c.len_utf8();
                continue;
            }
            if !lit.is_empty() {
                parts.push(node(HirExprKind::Str(std::mem::take(&mut lit)), span));
            }
            let field = crate::lexer::scan_fstring_field(rest, None)
                .map_err(|_| self.err("unterminated `{` in an f-string: expected `}`".to_string()))?;
            // the byte offset in the literal (past its `f"`) of the
            // expression's first character
            let start = 2 + i + 1;
            let (inner, spec) = match field.colon {
                Some(k) => (&rest[1..k], Some(&rest[k + 1..field.len - 1])),
                None => (&rest[1..field.len - 1], None),
            };
            i += field.len;
            let expr = parser::parse_expr_str_at(&format!("({})", inner), span, start - 1)
                .map_err(|e| self.err(format!("bad f-string interpolation: {}", e.message)))?;
            let value = self.lower_expr(&expr)?;
            match spec {
                Some(spec) => {
                    crate::fmtspec::parse(spec).map_err(|e| self.err(format!("bad format spec `{}` in an f-string: {}", spec, e)))?;
                    parts.push(node(
                        HirExprKind::Call {
                            func: Box::new(node(HirExprKind::Name("__format".to_string()), span)),
                            args: vec![value, node(HirExprKind::Str(spec.to_string()), span)],
                            keywords: vec![],
                        },
                        span,
                    ));
                }
                None => parts.push(node(HirExprKind::Display { expr: Box::new(value) }, span)),
            }
        }
        if !lit.is_empty() {
            parts.push(node(HirExprKind::Str(lit), span));
        }
        let mut iter = parts.into_iter();
        let first = iter.next().unwrap_or_else(|| node(HirExprKind::Str(String::new()), span));
        Ok(iter.fold(first, |acc, p| {
            node(
                HirExprKind::BinOp {
                    op: BinOp::Add,
                    l: Box::new(acc),
                    r: Box::new(p),
                },
                span,
            )
        }))
    }
}

/// Rewrites a module's names to the names they link under: its own
/// definitions that another module also defines, the names it imports,
/// and `m.x` in types. A use is rewritten unless a local binding shadows
/// it (the scopes are tracked as the checker does: a parameter, a loop
/// or `except` variable, a pattern binding, or a binding to a name that
/// is not a module-level binding, is local from where it appears to the
/// end of its block). Method names are attributes and stay as written.
struct Renamer<'a> {
    names: &'a std::collections::HashMap<String, String>,
    dotted: &'a std::collections::HashMap<String, String>,
    globals: &'a std::collections::HashSet<String>,
    variants: &'a std::collections::HashSet<String>,
    scopes: Vec<std::collections::HashSet<String>>,
    /// the `m.x` targets a local of the same name captures
    shadowed: std::cell::RefCell<std::collections::HashSet<String>>,
    /// the module-level names of the other modules this module neither
    /// defines nor imports, each with its module's key
    hidden: &'a std::collections::HashMap<String, String>,
    /// the first use of a hidden name: the name, its module, the place
    unseen: Option<(String, String, Span)>,
    /// in a function's body: a binding there is a local's
    /// (src/module_vars.rs)
    function: bool,
}

impl Renamer<'_> {
    fn local(&self, n: &str) -> bool {
        self.scopes.iter().any(|s| s.contains(n))
    }

    fn bind(&mut self, n: &str) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(n.to_string());
        }
    }

    /// A value name: rewritten unless a local shadows it; a std
    /// module's name reached through its alias (`sj.json_loads`) is the
    /// std one, whatever the module defines.
    fn value(&self, n: &mut String) {
        if let Some(plain) = n.strip_prefix(STD_PIN) {
            *n = plain.to_string();
            return;
        }
        if let Some(target) = n.strip_prefix(MOD_PIN) {
            if self.local(target) {
                self.shadowed.borrow_mut().insert(target.to_string());
            }
            *n = target.to_string();
            return;
        }
        if !self.local(n) {
            if let Some(t) = self.names.get(n.as_str()) {
                *n = t.clone();
            }
        }
    }

    /// A module-level definition's name.
    fn def(&self, n: &mut String) {
        if let Some(t) = self.names.get(n.as_str()) {
            *n = t.clone();
        }
    }

    /// A type's name (types are not shadowed by values).
    fn type_name(&self, n: &mut String) {
        if let Some(plain) = n.strip_prefix(TYPE_PIN) {
            *n = plain.to_string();
            return;
        }
        let t = if n.contains('.') { self.dotted.get(n.as_str()) } else { self.names.get(n.as_str()) };
        if let Some(t) = t {
            *n = t.clone();
        }
    }

    fn ty(&self, t: &mut TypeExpr) {
        match t {
            TypeExpr::Name(n) => self.type_name(n),
            TypeExpr::Generic { name, args } => {
                self.type_name(name);
                for a in args {
                    self.ty(a);
                }
            }
            TypeExpr::Ref(t) | TypeExpr::MutRef(t) | TypeExpr::Own(t) => self.ty(t),
            TypeExpr::Tuple(ts) => {
                for t in ts {
                    self.ty(t);
                }
            }
            TypeExpr::Function { params, throws, ret } => {
                for t in params.iter_mut().chain(throws.iter_mut()) {
                    self.ty(t);
                }
                if let Some(r) = ret {
                    self.ty(r);
                }
            }
            TypeExpr::Const(_) => {}
            TypeExpr::Expr(e) => crate::ast::map_const_names(e, &mut |n| self.type_name(n)),
            TypeExpr::Constrained { base, .. } => self.ty(base),
        }
    }

    fn tys(&self, ts: &mut [TypeExpr]) {
        for t in ts {
            self.ty(t);
        }
    }

    fn type_params(&self, tps: &mut [TypeParam]) {
        for tp in tps {
            self.tys(&mut tp.bounds);
            if let Some(d) = &mut tp.default {
                self.ty(d);
            }
        }
    }

    fn decorators(&self, ds: &mut [Decorator]) {
        for d in ds {
            if let Some(a) = &mut d.arg {
                self.ty(a);
            }
        }
    }

    /// A signature's types; its parameters are bound in a new scope.
    fn signature(&mut self, params: &mut [Param], ret: &mut Option<TypeExpr>, throws: &mut [TypeExpr]) {
        let mut scope = std::collections::HashSet::new();
        for p in params {
            if let ParamKind::Normal { name, ty, .. } = &mut p.kind {
                if let Some(t) = ty {
                    self.ty(t);
                }
                scope.insert(name.clone());
            }
        }
        if let Some(r) = ret {
            self.ty(r);
        }
        self.tys(throws);
        self.scopes.push(scope);
    }

    fn func(&mut self, f: &mut HirFunc) {
        self.type_params(&mut f.type_params);
        self.decorators(&mut f.decorators);
        self.signature(&mut f.params, &mut f.ret, &mut f.throws);
        self.body(&mut f.body);
    }

    /// The body of a function whose parameters are the innermost scope.
    fn body(&mut self, body: &mut [HirStmt]) {
        let outer = std::mem::replace(&mut self.function, true);
        self.stmts(body);
        self.function = outer;
        self.scopes.pop();
    }

    /// The methods of a class or an enum (their names stay).
    fn methods(&mut self, methods: &mut [HirStmt]) {
        for m in methods {
            match &mut m.kind {
                HirStmtKind::FuncDef(f) => self.func(f),
                HirStmtKind::OperatorDef { params, ret, throws, body, decorators, .. } => {
                    self.decorators(decorators);
                    self.signature(params, ret, throws);
                    self.body(body);
                }
                _ => self.stmt(m),
            }
        }
    }

    fn block(&mut self, body: &mut [HirStmt]) {
        self.scopes.push(std::collections::HashSet::new());
        self.stmts(body);
        self.scopes.pop();
    }

    fn stmts(&mut self, body: &mut [HirStmt]) {
        for s in body {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &mut HirStmt) {
        let top = self.scopes.is_empty();
        match &mut s.kind {
            HirStmtKind::Binding { name, ty, value, .. } => {
                self.expr(value);
                if let Some(t) = ty {
                    self.ty(t);
                }
                if top {
                    self.def(name);
                } else if !self.function && !self.local(name) && self.names.get(name.as_str()).map(|t| self.globals.contains(t)).unwrap_or(false) {
                    self.value(name);
                } else {
                    self.bind(name);
                }
            }
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            HirStmtKind::Del { name } => self.value(name),
            HirStmtKind::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            HirStmtKind::Return { value } | HirStmtKind::Panic { msg: value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            HirStmtKind::Raise { value } | HirStmtKind::Expr { expr: value } => self.expr(value),
            HirStmtKind::Break | HirStmtKind::Continue | HirStmtKind::Pass | HirStmtKind::Import { .. } | HirStmtKind::ImportFrom { .. } => {}
            HirStmtKind::FuncDef(f) => {
                if top {
                    self.def(&mut f.name);
                } else {
                    self.bind(&f.name);
                }
                self.func(f);
            }
            HirStmtKind::ClassDef(c) => {
                self.def(&mut c.name);
                self.type_params(&mut c.type_params);
                self.decorators(&mut c.decorators);
                for f in &mut c.fields {
                    self.ty(&mut f.ty);
                }
                self.methods(&mut c.methods);
            }
            HirStmtKind::EnumDef(e) => {
                self.def(&mut e.name);
                self.type_params(&mut e.type_params);
                for v in &mut e.variants {
                    self.def(&mut v.name);
                    self.tys(&mut v.payload);
                }
                self.methods(&mut e.methods);
            }
            HirStmtKind::TraitDef(t) => {
                self.def(&mut t.name);
                self.type_params(&mut t.type_params);
                for item in &mut t.items {
                    let (TraitItem::FuncSig { params, ret, throws, .. } | TraitItem::OperatorSig { params, ret, throws, .. }) = item;
                    self.signature(params, ret, throws);
                    self.scopes.pop();
                }
            }
            HirStmtKind::OperatorDef { params, ret, throws, body, decorators, .. } => {
                self.decorators(decorators);
                self.signature(params, ret, throws);
                self.body(body);
            }
            HirStmtKind::If { cond, body, elifs, orelse } => {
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
            HirStmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            HirStmtKind::For { targets, iter, body, .. } => {
                self.expr(iter);
                self.scopes.push(targets.iter().cloned().collect());
                self.stmts(body);
                self.scopes.pop();
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers {
                    if let Some(t) = &mut h.ty {
                        self.ty(t);
                    }
                    self.scopes.push(h.name.iter().cloned().collect());
                    self.stmts(&mut h.body);
                    self.scopes.pop();
                }
                if let Some(b) = orelse {
                    self.block(b);
                }
                if let Some(b) = finally {
                    self.block(b);
                }
            }
            HirStmtKind::Match { expr, cases, .. } => {
                self.expr(expr);
                for c in cases {
                    self.scopes.push(std::collections::HashSet::new());
                    self.pattern(&mut c.pattern);
                    if let Some(g) = &mut c.guard {
                        self.expr(g);
                    }
                    self.stmts(&mut c.body);
                    self.scopes.pop();
                }
            }
            HirStmtKind::Extern { fns, .. } => {
                for f in fns {
                    self.def(&mut f.name);
                    let mut throws = Vec::new();
                    self.signature(&mut f.params, &mut f.ret, &mut throws);
                    self.scopes.pop();
                }
            }
            HirStmtKind::Unsafe { body } => self.block(body),
            HirStmtKind::Block { stmts, .. } => self.block(stmts),
        }
    }

    fn pattern(&mut self, p: &mut HirPattern) {
        match p {
            HirPattern::Literal(e) => self.expr(e),
            HirPattern::Wildcard => {}
            // a bare name is a variant when one of that name is in reach
            HirPattern::Binding(n) => match self.names.get(n.as_str()) {
                Some(t) if self.variants.contains(t) => *n = t.clone(),
                _ => self.bind(n),
            },
            HirPattern::Variant { name, sub } => {
                self.type_name(name);
                for q in sub {
                    self.pattern(q);
                }
            }
            HirPattern::Tuple(ps) => {
                for q in ps {
                    self.pattern(q);
                }
            }
        }
    }

    fn exprs(&mut self, es: &mut [HirExpr]) {
        for e in es {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &mut HirExpr) {
        match &mut e.kind {
            HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::NumLit(..)
            | HirExprKind::Str(_)
            | HirExprKind::Char(_)
            | HirExprKind::Bool(_)
            | HirExprKind::None
            | HirExprKind::ClosureNew { .. } => {}
            HirExprKind::Name(n) | HirExprKind::Move { name: n } => {
                if self.unseen.is_none() && !self.local(n) {
                    if let Some(k) = self.hidden.get(n.as_str()) {
                        self.unseen = Some((n.clone(), k.clone(), e.span));
                    }
                }
                self.value(n)
            }
            HirExprKind::List(xs) | HirExprKind::Tuple(xs) | HirExprKind::Set(xs) => self.exprs(xs),
            HirExprKind::Dict(entries) => {
                for (k, v) in entries {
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
            HirExprKind::TryExpr { body, error, fallback } => {
                self.expr(body);
                if let Some(t) = error {
                    self.ty(t);
                }
                self.expr(fallback);
            }
            HirExprKind::Lambda { params, body, .. } => {
                let outer = std::mem::replace(&mut self.function, true);
                self.scopes.push(params.iter().cloned().collect());
                self.expr(body);
                self.scopes.pop();
                self.function = outer;
            }
            HirExprKind::Call { func, args, keywords } => {
                self.expr(func);
                self.exprs(args);
                for (_, v) in keywords {
                    self.expr(v);
                }
            }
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
            HirExprKind::Await { expr } | HirExprKind::Spawn { expr } | HirExprKind::Propagate { expr } | HirExprKind::Display { expr } => {
                self.expr(expr)
            }
            HirExprKind::Block { stmts, value } => {
                self.scopes.push(std::collections::HashSet::new());
                self.stmts(stmts);
                self.expr(value);
                self.scopes.pop();
            }
            HirExprKind::EnumCheck { value, variant } => {
                self.expr(value);
                self.type_name(variant);
            }
            HirExprKind::EnumPayload { value, .. } => self.expr(value),
            HirExprKind::ErrorIs { value, type_name } => {
                self.expr(value);
                self.type_name(type_name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer;

    fn lower_src(src: &str) -> HirModule {
        let tokens = lexer::lex(src).unwrap();
        let module = parser::parse(tokens).unwrap();
        lower(&module).unwrap()
    }

    /// A bare name in a pattern is a variant when one of that name
    /// exists (the prelude's, the module's enums'), else a binding —
    /// whatever its case.
    #[test]
    fn bare_pattern_names_are_variants_only_if_defined() {
        let m = lower_src("enum Color:\n    Red\n    Green\n\ndef f(c: Color, t: (int, int)):\n    match c:\n        case Red:\n            pass\n        case None:\n            pass\n        case Other:\n            pass\n    match t:\n        case (IntLoc1, x):\n            pass\n");
        let HirStmtKind::FuncDef(f) = &m.stmts[1].kind else { panic!() };
        let HirStmtKind::Match { cases, .. } = &f.body[0].kind else { panic!() };
        assert!(matches!(&cases[0].pattern, HirPattern::Variant { name, .. } if name == "Red"));
        assert!(matches!(&cases[1].pattern, HirPattern::Variant { name, .. } if name == "None"));
        assert!(matches!(&cases[2].pattern, HirPattern::Binding(name) if name == "Other"));
        let HirStmtKind::Match { cases, .. } = &f.body[1].kind else { panic!() };
        assert!(matches!(&cases[0].pattern, HirPattern::Tuple(ps) if matches!(&ps[0], HirPattern::Binding(n) if n == "IntLoc1")));
    }

    fn only_stmt(src: &str) -> HirStmt {
        let m = lower_src(src);
        assert_eq!(m.stmts.len(), 1);
        m.stmts.into_iter().next().unwrap()
    }

    #[test]
    fn nodes_carry_spans() {
        let stmt = only_stmt("x = 1 + 2\n");
        assert_eq!(stmt.span.line, 1);
        match &stmt.kind {
            HirStmtKind::Binding { value, .. } => {
                assert_eq!(value.span.line, 1);
                match &value.kind {
                    HirExprKind::BinOp { l, r, .. } => {
                        assert_eq!(l.span.line, 1);
                        assert_eq!(r.span.line, 1);
                    }
                    other => panic!("{:?}", other),
                }
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn comprehension_desugars_to_block_with_loop() {
        let stmt = only_stmt("ys = [x * 2 for x in xs if x > 0]\n");
        match &stmt.kind {
            HirStmtKind::Binding { value, .. } => match &value.kind {
                HirExprKind::Block { stmts, value } => {
                    // var __out0 = list(); for x in xs { if x > 0 { __out0.append(x * 2) } }
                    assert_eq!(stmts.len(), 2);
                    assert!(matches!(&stmts[0].kind, HirStmtKind::Binding { .. }));
                    match &stmts[1].kind {
                        HirStmtKind::For { targets, body, .. } => {
                            assert_eq!(targets, &vec!["x".to_string()]);
                            assert_eq!(body.len(), 1);
                            assert!(matches!(&body[0].kind, HirStmtKind::If { .. }));
                        }
                        other => panic!("{:?}", other),
                    }
                    assert!(matches!(&value.kind, HirExprKind::Name(_)));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn with_desugars_to_block_with_drops_in_reverse() {
        let stmt = only_stmt("with a = open(\"x\"), var b = open(\"y\"):\n    pass\n");
        match &stmt.kind {
            HirStmtKind::Block { stmts, drops, .. } => {
                assert_eq!(drops, &vec!["b".to_string(), "a".to_string()]);
                // two bindings + the body's scope
                assert_eq!(stmts.len(), 3);
                assert!(matches!(&stmts[0].kind, HirStmtKind::Binding { .. }));
                assert!(matches!(&stmts[1].kind, HirStmtKind::Binding { .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn fstring_desugars_to_add_chain_with_display() {
        let stmt = only_stmt("s = f\"a{x}b\"\n");
        match &stmt.kind {
            HirStmtKind::Binding { value, .. } => match &value.kind {
                HirExprKind::BinOp { op: BinOp::Add, l, r } => {
                    assert!(matches!(&l.kind, HirExprKind::BinOp { op: BinOp::Add, .. }));
                    assert!(matches!(&r.kind, HirExprKind::Str(_)));
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
        // the Display node wraps the interpolation
        let stmt = only_stmt("s = f\"{x}\"\n");
        match &stmt.kind {
            HirStmtKind::Binding { value, .. } => {
                assert!(matches!(&value.kind, HirExprKind::Display { .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn field_assignment_becomes_assign() {
        let stmt = only_stmt("a.x = 1\n");
        match &stmt.kind {
            HirStmtKind::Assign { target, .. } => {
                assert!(matches!(&target.kind, HirExprKind::Attr { .. }));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn passthrough_shapes() {
        let stmt = only_stmt("x = 1 + 2\n");
        match &stmt.kind {
            HirStmtKind::Binding { name, value, .. } => {
                assert_eq!(name, "x");
                assert!(matches!(&value.kind, HirExprKind::BinOp { op: BinOp::Add, .. }));
            }
            other => panic!("{:?}", other),
        }
        let stmt = only_stmt("return move x\n");
        match &stmt.kind {
            HirStmtKind::Return { value: Some(v) } => match &v.kind {
                HirExprKind::Move { name } => assert_eq!(name, "x"),
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }
}

/// An expression under its parentheses.
fn strip_parens_expr(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Paren(inner) => strip_parens_expr(inner),
        _ => e,
    }
}

/// An expression's kind under its parentheses.
fn strip_parens(e: &Expr) -> &ExprKind {
    match &e.kind {
        ExprKind::Paren(inner) => strip_parens(inner),
        k => k,
    }
}

/// The variant names a module's enums define, and the prelude's.
pub fn variant_names(module: &HirModule) -> std::collections::HashSet<String> {
    let mut out: std::collections::HashSet<String> = ["None", "Some", "Ok", "Err"].iter().map(|s| s.to_string()).collect();
    for s in &module.stmts {
        if let HirStmtKind::EnumDef(e) = &s.kind {
            out.extend(e.variants.iter().map(|v| v.name.clone()));
        }
    }
    out
}

/// A bare name in a pattern binds, unless a variant of that name exists
/// (`case None:`, `case Red:`): make those patterns variants. Run again
/// with more names known (the linked program's, a REPL session's), it
/// only turns more of them into variants.
/// The REPL's rewrite of a lone expression statement `expr` (whose type is
/// not none): `var _ = expr` then `print(_)` — the value is bound to `_`
/// (Python's last-value variable, a mutable global) and echoed.
pub fn repl_underscore_stmts(expr: &HirExpr, span: Span) -> Vec<HirStmt> {
    // Synthesized nodes get spans beyond any source offset (usize::MAX
    // downwards): expression types are keyed by (span, kind tag), and
    // reusing the original span would collide with the source's own nodes
    // (a Name at the same span as the rewritten one) and poison their
    // recorded types — e.g. `_` inheriting the container's type, which
    // made print's desugaring read a raw scalar as a box (segfault).
    // The bound value keeps the original span, so its type stays precise.
    let synth = |k: usize| Span { start: usize::MAX - k, end: usize::MAX - k, line: span.line, col: span.col, file: span.file };
    let name = |n: &str, k: usize| HirExpr { kind: HirExprKind::Name(n.into()), span: synth(k) };
    vec![
        HirStmt {
            kind: HirStmtKind::Binding { mutable: true, name: "_".into(), ty: None, value: expr.clone() },
            span: synth(0),
        },
        HirStmt {
            kind: HirStmtKind::Expr {
                expr: HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(name("print", 1)),
                        args: vec![name("_", 2)],
                        keywords: vec![],
                    },
                    span: synth(3),
                },
            },
            span: synth(4),
        },
    ]
}

/// Turn a bare name in a pattern into a unit variant when a variant of
/// that name is known, in every match: a match statement's cases and a
/// match expression's arms (a block expression holding a match
/// statement), wherever the expression sits.
/// Call `f` on every expression of the statements (each node, its
/// children first), in the statements of blocks, functions and methods.
pub fn stmts_exprs_mut(ss: &mut [HirStmt], f: &mut dyn FnMut(&mut HirExpr)) {
    fn expr(e: &mut HirExpr, f: &mut dyn FnMut(&mut HirExpr)) {
        if let HirExprKind::Block { stmts: body, .. } = &mut e.kind {
            stmts_exprs_mut(body, f);
        }
        walk_children_mut(e, &mut |c| expr(c, f));
        f(e);
    }
    for s in ss {
        match &mut s.kind {
            HirStmtKind::Binding { value, .. } | HirStmtKind::Raise { value } => expr(value, f),
            HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                expr(target, f);
                expr(value, f);
            }
            HirStmtKind::Assert { test, msg } => {
                expr(test, f);
                if let Some(m) = msg {
                    expr(m, f);
                }
            }
            HirStmtKind::Return { value: v } | HirStmtKind::Panic { msg: v } => {
                if let Some(v) = v {
                    expr(v, f);
                }
            }
            HirStmtKind::Expr { expr: e } => expr(e, f),
            HirStmtKind::Match { expr: e, cases, .. } => {
                expr(e, f);
                for c in cases {
                    if let Some(g) = &mut c.guard {
                        expr(g, f);
                    }
                    stmts_exprs_mut(&mut c.body, f);
                }
            }
            HirStmtKind::FuncDef(func) => stmts_exprs_mut(&mut func.body, f),
            HirStmtKind::ClassDef(c) => stmts_exprs_mut(&mut c.methods, f),
            HirStmtKind::EnumDef(e) => stmts_exprs_mut(&mut e.methods, f),
            HirStmtKind::OperatorDef { body, .. } | HirStmtKind::Unsafe { body } => stmts_exprs_mut(body, f),
            HirStmtKind::While { cond, body } => {
                expr(cond, f);
                stmts_exprs_mut(body, f);
            }
            HirStmtKind::For { iter, body, .. } => {
                expr(iter, f);
                stmts_exprs_mut(body, f);
            }
            HirStmtKind::Block { stmts: body, .. } => stmts_exprs_mut(body, f),
            HirStmtKind::If { cond, body, elifs, orelse } => {
                expr(cond, f);
                stmts_exprs_mut(body, f);
                for (c, b) in elifs {
                    expr(c, f);
                    stmts_exprs_mut(b, f);
                }
                if let Some(b) = orelse {
                    stmts_exprs_mut(b, f);
                }
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                stmts_exprs_mut(body, f);
                for h in handlers {
                    stmts_exprs_mut(&mut h.body, f);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    stmts_exprs_mut(b, f);
                }
            }
            HirStmtKind::Del { .. }
            | HirStmtKind::Break
            | HirStmtKind::Continue
            | HirStmtKind::Pass
            | HirStmtKind::Import { .. }
            | HirStmtKind::ImportFrom { .. }
            | HirStmtKind::TraitDef(_)
            | HirStmtKind::Extern { .. } => {}
        }
    }
}

/// Is a method a static one: `@staticmethod`, without `self`?
pub fn is_static_method(f: &HirFunc) -> bool {
    f.decorators.iter().any(|d| d.name == "staticmethod")
        && !matches!(
            f.params.first().map(|p| &p.kind),
            Some(crate::ast::ParamKind::SelfRef | crate::ast::ParamKind::SelfMut | crate::ast::ParamKind::SelfOwn)
        )
        && !matches!(f.params.first().map(|p| &p.kind), Some(crate::ast::ParamKind::Normal { name, .. }) if name == "self")
}

/// The static methods of classes and enums (spec/types.md, *Static
/// methods*) become module-level functions named `C.make`, after their
/// type: generic over the type's parameters, then their own. A call on
/// the type (`C.make(1)`, `C.make` as a value) names that function.
/// Runs on a whole program (a module, or the linked modules), after
/// names are linked: `C` is the name its type links under.
pub fn lift_static_methods(module: &mut HirModule) {
    let mut statics: std::collections::HashMap<String, std::collections::HashSet<String>> = std::collections::HashMap::new();
    let mut out = Vec::with_capacity(module.stmts.len());
    for mut s in std::mem::take(&mut module.stmts) {
        let (name, tps, methods) = match &mut s.kind {
            HirStmtKind::ClassDef(c) => (c.name.clone(), c.type_params.clone(), &mut c.methods),
            HirStmtKind::EnumDef(e) => (e.name.clone(), e.type_params.clone(), &mut e.methods),
            _ => {
                out.push(s);
                continue;
            }
        };
        let mut lifted = Vec::new();
        methods.retain(|m| match &m.kind {
            HirStmtKind::FuncDef(f) if is_static_method(f) => {
                let mut f = f.clone();
                statics.entry(name.clone()).or_default().insert(f.name.clone());
                f.name = format!("{}.{}", name, f.name);
                let mut all = tps.clone();
                all.extend(f.type_params);
                f.type_params = all;
                lifted.push(HirStmt { kind: HirStmtKind::FuncDef(f), span: m.span });
                false
            }
            _ => true,
        });
        out.push(s);
        out.extend(lifted);
    }
    module.stmts = out;
    if statics.is_empty() {
        return;
    }
    rewrite_static_calls(module, &|c, m| statics.get(c).is_some_and(|ms| ms.contains(m)));
}

/// `C.make` → the name `C.make` wherever `is_static(C, make)`: a REPL
/// snippet's use of an earlier snippet's static method.
pub fn rewrite_static_calls(module: &mut HirModule, is_static: &dyn Fn(&str, &str) -> bool) {
    stmts_exprs_mut(&mut module.stmts, &mut |e| {
        if let HirExprKind::Attr { value, name } = &e.kind {
            if let HirExprKind::Name(c) = &value.kind {
                if is_static(c, name) {
                    e.kind = HirExprKind::Name(format!("{}.{}", c, name));
                }
            }
        }
    });
}

pub fn resolve_patterns(module: &mut HirModule, known: &std::collections::HashSet<String>) {
    fn pattern(p: &mut HirPattern, known: &std::collections::HashSet<String>) {
        match p {
            HirPattern::Binding(name) if known.contains(name.as_str()) => {
                *p = HirPattern::Variant { name: std::mem::take(name), sub: Vec::new() };
            }
            HirPattern::Variant { sub, .. } | HirPattern::Tuple(sub) => {
                for s in sub {
                    pattern(s, known);
                }
            }
            HirPattern::Literal(e) => expr(e, known),
            HirPattern::Wildcard | HirPattern::Binding(_) => {}
        }
    }
    fn expr(e: &mut HirExpr, known: &std::collections::HashSet<String>) {
        if let HirExprKind::Block { stmts: body, .. } = &mut e.kind {
            stmts(body, known);
        }
        walk_children_mut(e, &mut |c| expr(c, known));
    }
    fn stmts(ss: &mut [HirStmt], known: &std::collections::HashSet<String>) {
        for s in ss {
            match &mut s.kind {
                HirStmtKind::Binding { value, .. } | HirStmtKind::Raise { value } => expr(value, known),
                HirStmtKind::Assign { target, value } | HirStmtKind::AugAssign { target, value, .. } => {
                    expr(target, known);
                    expr(value, known);
                }
                HirStmtKind::Assert { test, msg } => {
                    expr(test, known);
                    if let Some(m) = msg {
                        expr(m, known);
                    }
                }
                HirStmtKind::Return { value: v } | HirStmtKind::Panic { msg: v } => {
                    if let Some(v) = v {
                        expr(v, known);
                    }
                }
                HirStmtKind::Expr { expr: e } => expr(e, known),
                HirStmtKind::Match { expr: e, cases, .. } => {
                    expr(e, known);
                    for c in cases {
                        pattern(&mut c.pattern, known);
                        if let Some(g) = &mut c.guard {
                            expr(g, known);
                        }
                        stmts(&mut c.body, known);
                    }
                }
                HirStmtKind::FuncDef(f) => stmts(&mut f.body, known),
                HirStmtKind::ClassDef(c) => stmts(&mut c.methods, known),
                HirStmtKind::EnumDef(e) => stmts(&mut e.methods, known),
                HirStmtKind::OperatorDef { body, .. } | HirStmtKind::Unsafe { body } => stmts(body, known),
                HirStmtKind::While { cond, body } => {
                    expr(cond, known);
                    stmts(body, known);
                }
                HirStmtKind::For { iter, body, .. } => {
                    expr(iter, known);
                    stmts(body, known);
                }
                HirStmtKind::Block { stmts: body, .. } => stmts(body, known),
                HirStmtKind::If { cond, body, elifs, orelse } => {
                    expr(cond, known);
                    stmts(body, known);
                    for (c, b) in elifs {
                        expr(c, known);
                        stmts(b, known);
                    }
                    if let Some(b) = orelse {
                        stmts(b, known);
                    }
                }
                HirStmtKind::Try { body, handlers, orelse, finally } => {
                    stmts(body, known);
                    for h in handlers {
                        stmts(&mut h.body, known);
                    }
                    for b in [orelse, finally].into_iter().flatten() {
                        stmts(b, known);
                    }
                }
                HirStmtKind::Del { .. }
                | HirStmtKind::Break
                | HirStmtKind::Continue
                | HirStmtKind::Pass
                | HirStmtKind::Import { .. }
                | HirStmtKind::ImportFrom { .. }
                | HirStmtKind::TraitDef(_)
                | HirStmtKind::Extern { .. } => {}
            }
        }
    }
    stmts(&mut module.stmts, known);
}
