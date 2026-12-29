//! Generators in the typed MIR (spec/types.md, Generators). A
//! module-level function whose body yields becomes two functions:
//!
//! - its body, `__genbody_<name>`: the same parameters, no result, and
//!   an error channel (a `throw(e)` raises `e` at a `yield`, `close()`
//!   raises the runtime's `GeneratorExit` there, whatever the function
//!   declares); each `yield v` is a call `__yield(v)` typed `fn(T) ->
//!   none`, T the item type;
//! - the function itself, which makes the generator and runs nothing:
//!   `return __gen_new(__genbody_<name>, <its parameters>)`.
//!
//! The generator runs its body on a stack of its own (stackful, like the
//! runtime's futures): `__yield` suspends it, `next()` resumes it. A
//! function value of a generator, or a dynamic call of one, is a call of
//! the function itself: it returns the generator.
//!
//! A `for` over an `Iterator[T]` (src/mir_lib.rs) resumes the generator
//! with `__gen_resume(it)` (false at its end, its error raised there)
//! and takes the item with `__gen_value(it)`: no Option is built.

use crate::check::Type;
use crate::hir::YIELD_FN;
use std::collections::{HashMap, HashSet};
use crate::mir::{MirBlock, MirFunc, MirModule, MirStmt, MirStmtKind};
use crate::mir_expr::{MirExpr, MirExprKind};

/// `__gen_new(body, args...) -> Iterator[T]`: the generator of a call.
pub const GEN_NEW: &str = "__gen_new";
/// `__gen_resume(it) -> bool`: run to the next `yield` (false at the end).
pub const GEN_RESUME: &str = "__gen_resume";
/// `__gen_value(it) -> T`: the item the last `yield` gave (owned).
pub const GEN_VALUE: &str = "__gen_value";
/// `__gen_list(it) -> list[T]`: `list(it)`, its error raised there.
pub const GEN_LIST: &str = "__gen_list";
/// The body of generator `f` is `__genbody_f`.
pub const BODY_PREFIX: &str = "__genbody_";

/// Does a block yield (its own statements, not a nested function's)?
pub fn block_yields(b: &MirBlock) -> bool {
    b.stmts.iter().any(stmt_yields)
}

fn stmt_yields(s: &MirStmt) -> bool {
    use MirStmtKind as K;
    match &s.kind {
        K::Expr { expr } => is_yield(expr).is_some(),
        K::If { body, elifs, orelse, .. } => block_yields(body) || elifs.iter().any(|(_, b)| block_yields(b)) || orelse.as_ref().is_some_and(block_yields),
        K::While { body, .. } | K::For { body, .. } | K::Unsafe { body } => block_yields(body),
        K::Block { block } => block_yields(block),
        K::Try { body, handlers, orelse, finally } => {
            block_yields(body) || handlers.iter().any(|h| block_yields(&h.body)) || orelse.as_ref().is_some_and(block_yields) || finally.as_ref().is_some_and(block_yields)
        }
        _ => false,
    }
}

/// The value of a `yield` (a call of `__yield`).
pub fn is_yield(e: &MirExpr) -> Option<&MirExpr> {
    match &e.kind {
        MirExprKind::Call { func, args, .. } if args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == YIELD_FN) => args.first(),
        _ => None,
    }
}

/// Every `yield` of a block typed `fn(item) -> none`.
fn type_yields(b: &mut MirBlock, item: &Type) {
    use MirStmtKind as K;
    for s in &mut b.stmts {
        match &mut s.kind {
            K::Expr { expr } => {
                if is_yield(expr).is_some() {
                    if let MirExprKind::Call { func, .. } = &mut expr.kind {
                        func.ty = Some(Type::Function(vec![item.clone()], Box::new(Type::None)));
                    }
                    expr.ty = Some(Type::None);
                }
            }
            K::If { body, elifs, orelse, .. } => {
                type_yields(body, item);
                for (_, b) in elifs {
                    type_yields(b, item);
                }
                if let Some(b) = orelse {
                    type_yields(b, item);
                }
            }
            K::While { body, .. } | K::For { body, .. } | K::Unsafe { body } => type_yields(body, item),
            K::Block { block } => type_yields(block, item),
            K::Try { body, handlers, orelse, finally } => {
                type_yields(body, item);
                for h in handlers {
                    type_yields(&mut h.body, item);
                }
                if let Some(b) = orelse {
                    type_yields(b, item);
                }
                if let Some(b) = finally {
                    type_yields(b, item);
                }
            }
            _ => {}
        }
    }
}

/// The item type of a generator's declared result (`Iterator[T]`).
pub fn item_of(t: &Type) -> Option<Type> {
    match crate::codegen::strip_qual(t) {
        Type::Class(n, args) if n == "Iterator" => args.first().cloned(),
        _ => None,
    }
}

/// Split every generator of the module into its body and the function
/// that makes it.
pub fn split(m: &mut MirModule) {
    inline_loops(m);
    let mut out = Vec::with_capacity(m.stmts.len());
    for s in std::mem::take(&mut m.stmts) {
        match &s.kind {
            MirStmtKind::FuncDef(f) if block_yields(&f.body) => {
                let (body, maker) = split_fn(f);
                out.push(MirStmt { kind: MirStmtKind::FuncDef(body), span: s.span });
                out.push(MirStmt { kind: MirStmtKind::FuncDef(maker), span: s.span });
            }
            _ => out.push(s),
        }
    }
    m.stmts = out;
}

fn split_fn(f: &MirFunc) -> (MirFunc, MirFunc) {
    let span = f.body.stmts.first().map(|s| s.span).unwrap_or_default();
    let (ps, ret) = match &f.sig {
        Some(Type::Function(ps, ret)) => (ps.clone(), (**ret).clone()),
        _ => (vec![], Type::Class("Iterator".to_string(), vec![Type::Any])),
    };
    let item = item_of(&ret).unwrap_or(Type::Any);
    let body_name = format!("{}{}", BODY_PREFIX, f.name);
    let mut body_block = f.body.clone();
    type_yields(&mut body_block, &item);
    // the body raises what the generator raises, and what is thrown in
    let throws = if f.throws.is_empty() { vec![crate::ast::TypeExpr::Name("any".to_string())] } else { f.throws.clone() };
    let body_sig = Type::Function(ps.clone(), Box::new(Type::None));
    let body = MirFunc {
        name: body_name.clone(),
        type_params: vec![],
        params: f.params.clone(),
        ret: None,
        throws,
        doc: None,
        body: body_block,
        is_async: false,
        is_export: false,
        decorators: vec![],
        sig: Some(body_sig.clone()),
    };
    let typed = |kind: MirExprKind, ty: Type| MirExpr { kind, ty: Some(ty), span };
    let names: Vec<String> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            crate::ast::ParamKind::Normal { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut args = vec![typed(MirExprKind::Name(body_name), body_sig.clone())];
    for (i, n) in names.iter().enumerate() {
        args.push(typed(MirExprKind::Name(n.clone()), ps.get(i).cloned().unwrap_or(Type::Any)));
    }
    let mut arg_ts = vec![body_sig];
    arg_ts.extend(ps.iter().cloned());
    let call = typed(
        MirExprKind::Call { func: Box::new(typed(MirExprKind::Name(GEN_NEW.to_string()), Type::Function(arg_ts, Box::new(ret.clone())))), args, keywords: vec![] },
        ret,
    );
    // the parameters it owns, it drops (the generator holds its own
    // references)
    let drops = f.body.drops.iter().filter(|d| names.contains(d)).cloned().collect();
    let maker = MirFunc {
        body: MirBlock { stmts: vec![MirStmt { kind: MirStmtKind::Return { value: Some(call) }, span }], drops },
        throws: vec![],
        ..f.clone()
    };
    (body, maker)
}

// ----- `for` over a generator's call, inlined -----
//
// `for x in g(args): <body>`, g a generator whose body holds no `try`,
// no function or lambda, no `with`, `del` or `move`, and whose
// parameters are borrowed: g's body runs in place of the loop, each of
// its `yield v` binding `x = v` and running the loop's body there. No
// generator is made, nothing switches stacks: the loop is as fast as a
// hand-written one. The order of what runs is a generator's (g up to its
// yield, the body, g after it), and what can tell them apart cannot be
// in such a g: an error of the loop's body leaves g without passing a
// handler or a `finally` of g's (it has none). g's names are renamed
// apart (`__gN_<name>`); a `break` of the loop's body, and g's `return`,
// set a flag and leave g's loops one by one; a `continue` of the body
// ends a one-pass loop around it.

/// A generator that can be inlined: its parameters' names, its body, and
/// the names its body uses but does not bind (functions, globals: a
/// consumer that binds one of them keeps its loop).
struct Inlinable {
    params: Vec<String>,
    body: MirBlock,
    free: HashSet<String>,
}

/// Every name a block binds, whatever the statement (a consumer's).
fn all_bound(b: &MirBlock, out: &mut HashSet<String>) {
    use MirStmtKind as K;
    out.extend(b.drops.iter().cloned());
    for s in &b.stmts {
        match &s.kind {
            K::Let { name, .. } | K::LetUnwrap { name, .. } => {
                out.insert(name.clone());
            }
            K::BorrowRef { to, .. } | K::Move { to, .. } => {
                out.insert(to.clone());
            }
            K::For { targets, body, .. } => {
                out.extend(targets.iter().cloned());
                all_bound(body, out);
            }
            K::If { body, elifs, orelse, .. } => {
                all_bound(body, out);
                for (_, b) in elifs {
                    all_bound(b, out);
                }
                if let Some(b) = orelse {
                    all_bound(b, out);
                }
            }
            K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => all_bound(body, out),
            K::Try { body, handlers, orelse, finally } => {
                all_bound(body, out);
                for h in handlers {
                    out.extend(h.name.iter().cloned());
                    all_bound(&h.body, out);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    all_bound(b, out);
                }
            }
            _ => {}
        }
    }
}

/// The names a block's expressions use.
fn used_names(b: &MirBlock) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut b = b.clone();
    for s in &mut b.stmts {
        stmt_exprs_mut(s, &mut |e| {
            if let MirExprKind::Name(n) | MirExprKind::Move { name: n } = &e.kind {
                out.insert(n.clone());
            }
        });
    }
    out
}

/// Does a block hold only what inlining keeps the meaning of?
fn plain_block(b: &MirBlock) -> bool {
    b.stmts.iter().all(plain_stmt)
}

fn plain_stmt(s: &MirStmt) -> bool {
    use MirStmtKind as K;
    let plain_expr = |e: &MirExpr| {
        let mut ok = true;
        e.walk(&mut |x| {
            if matches!(x.kind, MirExprKind::Lambda { .. } | MirExprKind::ClosureNew { .. } | MirExprKind::TryExpr { .. } | MirExprKind::Await { .. } | MirExprKind::Spawn { .. } | MirExprKind::Unlowered) {
                ok = false;
            }
        });
        ok
    };
    match &s.kind {
        K::Let { value, .. } => plain_expr(value),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => plain_expr(target) && plain_expr(value),
        K::Assert { test, msg } => plain_expr(test) && msg.as_ref().is_none_or(plain_expr),
        K::Return { value } => value.is_none(),
        K::Raise { value } | K::Expr { expr: value } => plain_expr(value),
        K::Panic { msg } => msg.as_ref().is_none_or(plain_expr),
        K::BorrowRef { .. } | K::Break | K::Continue | K::Pass => true,
        K::If { cond, body, elifs, orelse } => {
            plain_expr(cond) && plain_block(body) && elifs.iter().all(|(c, b)| plain_expr(c) && plain_block(b)) && orelse.as_ref().is_none_or(plain_block)
        }
        K::While { cond: c, body } | K::For { iter: c, body, .. } => plain_expr(c) && plain_block(body),
        K::Block { block } | K::Unsafe { body: block } => plain_block(block),
        _ => false,
    }
}

/// Each expression of a statement and of the statements in it, to
/// change (the kinds `plain_stmt` keeps).
fn stmt_exprs_mut(s: &mut MirStmt, f: &mut dyn FnMut(&mut MirExpr)) {
    use MirStmtKind as K;
    fn expr(e: &mut MirExpr, f: &mut dyn FnMut(&mut MirExpr)) {
        f(e);
        for c in e.children_mut() {
            expr(c, f);
        }
    }
    fn block(b: &mut MirBlock, f: &mut dyn FnMut(&mut MirExpr)) {
        for s in &mut b.stmts {
            stmt_exprs_mut(s, f);
        }
    }
    match &mut s.kind {
        K::Let { value, .. } | K::Raise { value } | K::Expr { expr: value } => expr(value, f),
        K::Assign { target, value } | K::AugAssign { target, value, .. } => {
            expr(target, f);
            expr(value, f);
        }
        K::Assert { test, msg } => {
            expr(test, f);
            if let Some(m) = msg {
                expr(m, f);
            }
        }
        K::Return { value } | K::Panic { msg: value } => {
            if let Some(v) = value {
                expr(v, f);
            }
        }
        K::If { cond, body, elifs, orelse } => {
            expr(cond, f);
            block(body, f);
            for (c, b) in elifs {
                expr(c, f);
                block(b, f);
            }
            if let Some(b) = orelse {
                block(b, f);
            }
        }
        K::While { cond: c, body } | K::For { iter: c, body, .. } => {
            expr(c, f);
            block(body, f);
        }
        K::Block { block: b } | K::Unsafe { body: b } => block(b, f),
        _ => {}
    }
}

/// The names a block binds (its statements' and theirs).
fn bound_names(b: &MirBlock, out: &mut HashSet<String>) {
    use MirStmtKind as K;
    for s in &b.stmts {
        match &s.kind {
            K::Let { name, .. } => {
                out.insert(name.clone());
            }
            K::BorrowRef { to, .. } => {
                out.insert(to.clone());
            }
            K::For { targets, body, .. } => {
                out.extend(targets.iter().cloned());
                bound_names(body, out);
            }
            K::If { body, elifs, orelse, .. } => {
                bound_names(body, out);
                for (_, b) in elifs {
                    bound_names(b, out);
                }
                if let Some(b) = orelse {
                    bound_names(b, out);
                }
            }
            K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => bound_names(body, out),
            _ => {}
        }
    }
    out.extend(b.drops.iter().cloned());
}

/// Rename the names of `names` in a block (bindings, uses, drop lists).
fn rename_block(b: &mut MirBlock, names: &HashSet<String>, prefix: &str) {
    use MirStmtKind as K;
    let new = |n: &str| format!("{}{}", prefix, n);
    for d in &mut b.drops {
        if names.contains(d.as_str()) {
            *d = new(d);
        }
    }
    for s in &mut b.stmts {
        stmt_exprs_mut(s, &mut |e| {
            // (a local the body hands over is moved by its new name)
            if let MirExprKind::Name(n) | MirExprKind::Move { name: n } = &mut e.kind {
                if names.contains(n.as_str()) {
                    *n = new(n);
                }
            }
        });
        match &mut s.kind {
            K::Let { name, .. } if names.contains(name.as_str()) => *name = new(name),
            K::BorrowRef { from, to, .. } => {
                if names.contains(from.as_str()) {
                    *from = new(from);
                }
                if names.contains(to.as_str()) {
                    *to = new(to);
                }
            }
            K::For { targets, body, .. } => {
                for t in targets.iter_mut() {
                    if names.contains(t.as_str()) {
                        *t = new(t);
                    }
                }
                rename_block(body, names, prefix);
            }
            K::If { body, elifs, orelse, .. } => {
                rename_block(body, names, prefix);
                for (_, b) in elifs {
                    rename_block(b, names, prefix);
                }
                if let Some(b) = orelse {
                    rename_block(b, names, prefix);
                }
            }
            K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => rename_block(body, names, prefix),
            _ => {}
        }
    }
}

struct Site<'a> {
    targets: &'a [String],
    mutable: bool,
    body: &'a MirBlock,
    stop: String,
    k: usize,
    span: crate::lexer::Span,
}

impl Site<'_> {
    fn typed(&self, kind: MirExprKind, ty: Type) -> MirExpr {
        MirExpr { kind, ty: Some(ty), span: self.span }
    }

    fn stmt(&self, kind: MirStmtKind) -> MirStmt {
        MirStmt { kind, span: self.span }
    }

    /// `stop = true; break`
    fn stop_and_break(&self) -> Vec<MirStmt> {
        let target = self.typed(MirExprKind::Name(self.stop.clone()), Type::Bool);
        vec![self.stmt(MirStmtKind::Assign { target, value: self.typed(MirExprKind::Bool(true), Type::Bool) }), self.stmt(MirStmtKind::Break)]
    }

    /// `if stop: break`
    fn break_if_stopped(&self) -> MirStmt {
        let cond = self.typed(MirExprKind::Name(self.stop.clone()), Type::Bool);
        self.stmt(MirStmtKind::If { cond, body: MirBlock { stmts: vec![self.stmt(MirStmtKind::Break)], drops: vec![] }, elifs: vec![], orelse: None })
    }

    /// `for <name> in range(1): <stmts>` — a loop of one pass
    fn once(&self, name: String, stmts: Vec<MirStmt>, drops: Vec<String>) -> MirStmt {
        let range_t = Type::Class("range".to_string(), vec![]);
        let range = self.typed(
            MirExprKind::Call {
                func: Box::new(self.typed(MirExprKind::Name("range".to_string()), Type::Function(vec![Type::Int], Box::new(range_t.clone())))),
                args: vec![self.typed(MirExprKind::Int(1), Type::Int)],
                keywords: vec![],
            },
            range_t,
        );
        self.stmt(MirStmtKind::For { targets: vec![name], mutable: false, iter: range, body: MirBlock { stmts, drops } })
    }

    /// The loop's body where g yields `v`.
    fn at_yield(&self, v: MirExpr, item: &Type) -> MirStmt {
        use MirStmtKind as K;
        let mut stmts = Vec::new();
        let mut drops = Vec::new();
        match self.targets {
            [t] => {
                stmts.push(self.stmt(K::Let { mutable: self.mutable, name: t.clone(), value: v }));
                drops.push(t.clone());
            }
            _ => {
                let ts = match crate::codegen::strip_qual(item) {
                    Type::Tuple(ts) => ts.clone(),
                    _ => vec![Type::Any; self.targets.len()],
                };
                let tuple_name = format!("__g{}_item", self.k);
                let tuple = self.typed(MirExprKind::Name(tuple_name.clone()), item.clone());
                stmts.push(self.stmt(K::Let { mutable: false, name: tuple_name.clone(), value: v }));
                drops.push(tuple_name);
                for (j, t) in self.targets.iter().enumerate() {
                    let part = self.typed(
                        MirExprKind::Index { value: Box::new(tuple.clone()), index: Box::new(self.typed(MirExprKind::Int(j as i128), Type::Int)) },
                        ts.get(j).cloned().unwrap_or(Type::Any),
                    );
                    stmts.push(self.stmt(K::Let { mutable: self.mutable, name: t.clone(), value: part }));
                    drops.push(t.clone());
                }
            }
        }
        // the loop's body: its `break` stops g, its `continue` ends this
        // pass (a loop of one around it)
        let mut body = self.body.clone();
        self.body_exits(&mut body);
        stmts.push(self.once(format!("__g{}_pass", self.k), body.stmts, body.drops));
        stmts.push(self.break_if_stopped());
        self.stmt(K::Block { block: MirBlock { stmts, drops } })
    }

    /// The loop body's own `break`s (not those of its loops): stop g.
    fn body_exits(&self, b: &mut MirBlock) {
        use MirStmtKind as K;
        let old = std::mem::take(&mut b.stmts);
        for mut s in old {
            match &mut s.kind {
                K::Break => {
                    b.stmts.extend(self.stop_and_break());
                    continue;
                }
                K::If { body, elifs, orelse, .. } => {
                    self.body_exits(body);
                    for (_, x) in elifs {
                        self.body_exits(x);
                    }
                    if let Some(x) = orelse {
                        self.body_exits(x);
                    }
                }
                K::Block { block } | K::Unsafe { body: block } => self.body_exits(block),
                K::Try { body, handlers, orelse, finally } => {
                    self.body_exits(body);
                    for h in handlers {
                        self.body_exits(&mut h.body);
                    }
                    for x in [orelse, finally].into_iter().flatten() {
                        self.body_exits(x);
                    }
                }
                _ => {}
            }
            b.stmts.push(s);
        }
    }

    /// g's body at this site: its `return` stops it, each of its loops
    /// is left when it stopped, each `yield` runs the loop's body.
    fn generator_block(&self, b: &mut MirBlock, item: &Type) {
        use MirStmtKind as K;
        let old = std::mem::take(&mut b.stmts);
        for mut s in old {
            if let K::Expr { expr } = &s.kind {
                if let Some(v) = is_yield(expr) {
                    b.stmts.push(self.at_yield(v.clone(), item));
                    continue;
                }
            }
            let is_loop = matches!(s.kind, K::While { .. } | K::For { .. });
            match &mut s.kind {
                K::Return { .. } => {
                    b.stmts.extend(self.stop_and_break());
                    continue;
                }
                K::If { body, elifs, orelse, .. } => {
                    self.generator_block(body, item);
                    for (_, x) in elifs {
                        self.generator_block(x, item);
                    }
                    if let Some(x) = orelse {
                        self.generator_block(x, item);
                    }
                }
                K::While { body, .. } | K::For { body, .. } | K::Block { block: body } | K::Unsafe { body } => self.generator_block(body, item),
                _ => {}
            }
            b.stmts.push(s);
            if is_loop {
                b.stmts.push(self.break_if_stopped());
            }
        }
    }
}

/// The call of an inlinable generator a `for` iterates over: its name.
fn inlinable_call<'a>(iter: &'a MirExpr, gens: &HashMap<String, Inlinable>) -> Option<(&'a str, &'a [MirExpr])> {
    match &iter.kind {
        MirExprKind::Call { func, args, keywords } if keywords.is_empty() => match &func.kind {
            MirExprKind::Name(n) if gens.get(n).is_some_and(|g| g.params.len() == args.len()) => Some((n.as_str(), args.as_slice())),
            _ => None,
        },
        _ => None,
    }
}

struct Inliner<'a> {
    gens: &'a HashMap<String, Inlinable>,
    /// the function whose body this is (not inlined into itself)
    current: String,
    /// the names it binds (its parameters, its locals)
    bound: HashSet<String>,
    counter: usize,
    changed: bool,
}

impl Inliner<'_> {
    fn block(&mut self, b: &mut MirBlock) {
        use MirStmtKind as K;
        for s in &mut b.stmts {
            match &mut s.kind {
                K::For { targets, mutable, iter, body } => {
                    self.block(body);
                    let Some((g, args)) = inlinable_call(iter, self.gens) else { continue };
                    if g == self.current || self.gens[g].free.iter().any(|n| self.bound.contains(n)) {
                        continue;
                    }
                    let item = iter.ty.as_ref().and_then(item_of).unwrap_or(Type::Any);
                    self.counter += 1;
                    let k = self.counter;
                    let prefix = format!("__g{}_", k);
                    let gen = &self.gens[g];
                    let site = Site { targets, mutable: *mutable, body, stop: format!("__g{}_stop", k), k, span: s.span };
                    // g's parameters bound to the arguments, its names apart
                    let mut stmts = Vec::new();
                    let mut drops = Vec::new();
                    for (p, a) in gen.params.iter().zip(args.iter()) {
                        stmts.push(site.stmt(K::Let { mutable: false, name: format!("{}{}", prefix, p), value: a.clone() }));
                        drops.push(format!("{}{}", prefix, p));
                    }
                    stmts.push(site.stmt(K::Let { mutable: true, name: site.stop.clone(), value: site.typed(MirExprKind::Bool(false), Type::Bool) }));
                    let mut names: HashSet<String> = gen.params.iter().cloned().collect();
                    bound_names(&gen.body, &mut names);
                    let mut body = gen.body.clone();
                    rename_block(&mut body, &names, &prefix);
                    site.generator_block(&mut body, &item);
                    stmts.push(site.once(format!("__g{}_run", k), body.stmts, body.drops));
                    s.kind = K::Block { block: MirBlock { stmts, drops } };
                    self.changed = true;
                }
                K::If { body, elifs, orelse, .. } => {
                    self.block(body);
                    for (_, x) in elifs {
                        self.block(x);
                    }
                    if let Some(x) = orelse {
                        self.block(x);
                    }
                }
                K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => self.block(body),
                K::Try { body, handlers, orelse, finally } => {
                    self.block(body);
                    for h in handlers {
                        self.block(&mut h.body);
                    }
                    for x in [orelse, finally].into_iter().flatten() {
                        self.block(x);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The inlinable generators of a module, by name.
fn inlinable(m: &MirModule) -> HashMap<String, Inlinable> {
    let mut out = HashMap::new();
    for s in &m.stmts {
        let MirStmtKind::FuncDef(f) = &s.kind else { continue };
        if !f.type_params.is_empty() || !block_yields(&f.body) || !plain_block(&f.body) {
            continue;
        }
        let mut params = Vec::new();
        let mut ok = true;
        for p in &f.params {
            match &p.kind {
                crate::ast::ParamKind::Normal { name, ty, .. } if !matches!(ty, Some(crate::ast::TypeExpr::MutRef(_) | crate::ast::TypeExpr::Own(_))) => params.push(name.clone()),
                _ => ok = false,
            }
        }
        if ok {
            let mut bound: HashSet<String> = params.iter().cloned().collect();
            bound_names(&f.body, &mut bound);
            let free = used_names(&f.body).into_iter().filter(|n| !bound.contains(n)).collect();
            out.insert(f.name.clone(), Inlinable { params, body: f.body.clone(), free });
        }
    }
    out
}

/// Inline the loops over the inlinable generators' calls, in every
/// function and method (a generator's own loops first: a generator
/// inlined elsewhere carries the generators inlined into it).
fn inline_loops(m: &mut MirModule) {
    let mut gens = inlinable(m);
    if gens.is_empty() {
        return;
    }
    let mut counter = 0;
    // a few rounds: a generator over a generator over ... (a recursive
    // one stays a loop over its call)
    for _ in 0..3 {
        let mut changed = false;
        for s in &mut m.stmts {
            let fs: Vec<&mut MirFunc> = match &mut s.kind {
                MirStmtKind::FuncDef(f) => vec![f],
                MirStmtKind::ClassDef(c) => c.methods.iter_mut().filter_map(|m| if let MirStmtKind::FuncDef(f) = &mut m.kind { Some(f) } else { None }).collect(),
                MirStmtKind::EnumDef(e) => e.methods.iter_mut().filter_map(|m| if let MirStmtKind::FuncDef(f) = &mut m.kind { Some(f) } else { None }).collect(),
                _ => vec![],
            };
            for f in fs {
                let mut bound = HashSet::new();
                for p in &f.params {
                    if let crate::ast::ParamKind::Normal { name, .. } = &p.kind {
                        bound.insert(name.clone());
                    }
                }
                all_bound(&f.body, &mut bound);
                let mut inl = Inliner { gens: &gens, current: f.name.clone(), bound, counter, changed: false };
                inl.block(&mut f.body);
                counter = inl.counter;
                changed |= inl.changed;
            }
        }
        if !changed {
            break;
        }
        // the generators' bodies as they are now
        let now = inlinable(m);
        gens.retain(|n, _| now.contains_key(n));
        for (n, g) in now {
            if gens.contains_key(&n) {
                gens.insert(n, g);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which statement kinds the inliner keeps (`plain_stmt`), and which
    /// of those bind a name or hold a block (`bound_names` and
    /// `rename_block` must walk them). The match has no wildcard: a new
    /// statement kind is placed here, and in the three walks, before
    /// the crate builds.
    fn kind_of(k: &MirStmtKind) -> (&'static str, bool) {
        use MirStmtKind as K;
        match k {
            K::Let { .. } | K::BorrowRef { .. } => ("binds", true),
            K::For { .. } => ("binds and nests", true),
            K::If { .. } | K::While { .. } | K::Block { .. } | K::Unsafe { .. } => ("nests", true),
            K::Assign { .. } | K::AugAssign { .. } | K::Assert { .. } | K::Return { .. } | K::Raise { .. } | K::Expr { .. } | K::Panic { .. } | K::Break | K::Continue | K::Pass => ("leaf", true),
            K::LetUnwrap { .. } | K::CloseAtEnd { .. } | K::Move { .. } | K::Del { .. } | K::Import { .. } | K::ImportFrom { .. } | K::FuncDef(_) | K::ClassDef(_) | K::EnumDef(_) | K::TraitDef(_) | K::OperatorDef { .. } | K::Try { .. } | K::Extern { .. } => ("kept out", false),
        }
    }

    fn name(n: &str) -> MirExpr {
        MirExpr { kind: MirExprKind::Name(n.to_string()), ty: Some(Type::Int), span: Default::default() }
    }

    fn st(kind: MirStmtKind) -> MirStmt {
        MirStmt { kind, span: Default::default() }
    }

    /// A block binding `inner` and using it.
    fn inner(n: &str) -> MirBlock {
        MirBlock { stmts: vec![st(MirStmtKind::Let { mutable: true, name: n.to_string(), value: name("v") }), st(MirStmtKind::Expr { expr: name(n) })], drops: vec![n.to_string()] }
    }

    /// Every kind `plain_stmt` keeps: what it binds, at any depth, is what
    /// `bound_names` finds and what `rename_block` renames, uses and
    /// drops included.
    #[test]
    fn inliner_walks_agree() {
        use MirStmtKind as K;
        let samples = vec![
            K::Let { mutable: false, name: "a".into(), value: name("v") },
            K::BorrowRef { mutable: false, from: "v".into(), to: "b".into() },
            K::For { targets: vec!["t".into()], mutable: false, iter: name("v"), body: inner("f") },
            K::If { cond: name("v"), body: inner("i1"), elifs: vec![(name("v"), inner("i2"))], orelse: Some(inner("i3")) },
            K::While { cond: name("v"), body: inner("w") },
            K::Block { block: inner("k") },
            K::Unsafe { body: inner("u") },
            K::Assign { target: name("v"), value: name("v") },
            K::Expr { expr: name("v") },
            K::Break,
            K::Pass,
        ];
        let want: HashSet<String> = ["a", "b", "t", "f", "i1", "i2", "i3", "w", "k", "u"].iter().map(|s| s.to_string()).collect();
        let mut b = MirBlock { stmts: samples.into_iter().map(st).collect(), drops: vec![] };
        for s in &b.stmts {
            let (what, kept) = kind_of(&s.kind);
            assert!(kept && plain_stmt(s), "{} kind not kept: {:?}", what, s.kind);
        }
        let mut found = HashSet::new();
        bound_names(&b, &mut found);
        assert_eq!(found, want);
        rename_block(&mut b, &want, "z_");
        let mut renamed = HashSet::new();
        bound_names(&b, &mut renamed);
        assert_eq!(renamed, want.iter().map(|n| format!("z_{}", n)).collect::<HashSet<_>>());
        // every use of a bound name is renamed too
        let mut left = Vec::new();
        for s in b.stmts.iter_mut() {
            stmt_exprs_mut(s, &mut |e: &mut MirExpr| {
                if let MirExprKind::Name(n) = &e.kind {
                    if want.contains(n) {
                        left.push(n.clone());
                    }
                }
            });
        }
        assert!(left.is_empty(), "uses left unrenamed: {:?}", left);
    }
}
