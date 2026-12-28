//! Task handles end explicitly (spec/stdlib.md, std.task): a `Task[T]`
//! the checker sees — a binding, an `own` parameter, a field this body
//! assigned, a handle an expression statement discards — must be joined
//! (`join()`, `await`, `block_on`), detached (`detach()`) or handed on
//! (moved, stored, passed, returned) on every normal path before it is
//! dropped. A `spawn_local` handle (a `Future[T]` the checker sees made
//! by `spawn_local(...)`) the same, ended by `await` or `detach()`.
//!
//! The analysis runs per body after the borrow checker, over the paths
//! a normal exit takes: the state is the set of handles that may still
//! be unended (a union where paths join). A handle is dropped at the
//! end of the block that declared it, at a `return` (every block), at a
//! `break`/`continue` (the blocks inside the loop), when its binding or
//! field is assigned again, and at `del`. A raise or a panic leaving a
//! block detaches the handles it drops (no error on those paths). Any
//! other use of the handle's name — a method call besides `join` and
//! `detach`, an argument, a store, a capture, a `return` of it — hands
//! it on: from there the run-time check sees it (the release of a handle
//! neither joined nor detached panics, naming its spawn).

use super::borrow::collect_uses_stmts;
use super::*;
use crate::hir::*;
use std::collections::{BTreeMap, HashMap};

/// What a handle is: a pool task, or a `spawn_local` future.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Task,
    Local,
}

#[derive(Clone)]
struct Handle {
    /// the binding (or field path) holding it
    name: String,
    kind: Kind,
    /// where it was made (`spawn` / `spawn_local`): the line, when the
    /// checker saw it made; else where the binding took it
    spawned: Option<usize>,
    bound: usize,
    /// an `own` parameter
    param: bool,
    /// a field path (`b.t`): never dropped by a block's end
    place: bool,
    /// the depth of the block that declared it
    depth: usize,
}

/// The handles a path may still hold unended, each with the note on how
/// (a path's choice), or None when no path reaches here.
type State = Option<BTreeMap<usize, Option<String>>>;

fn union(a: State, b: &State) -> State {
    match (a, b) {
        (None, b) => b.clone(),
        (a, None) => a,
        (Some(mut a), Some(b)) => {
            for (k, v) in b {
                let e = a.entry(*k).or_insert(None);
                if e.is_none() {
                    *e = v.clone();
                }
            }
            Some(a)
        }
    }
}

/// The handles live in `branch` but ended in another branch that reaches
/// the join: they take `note` (unless they have one).
fn note_diverging(branch: &mut State, others: &[&State], note: &str) {
    let Some(b) = branch else { return };
    for (id, n) in b.iter_mut() {
        if n.is_none() && others.iter().any(|o| matches!(o, Some(o) if !o.contains_key(id))) {
            *n = Some(note.to_string());
        }
    }
}

struct LoopCtx {
    depth: usize,
    breaks: State,
    conts: State,
}

struct Ck<'a> {
    c: &'a Checker,
    handles: Vec<Handle>,
    /// a handle's id by where it was declared (stable across a loop's
    /// passes): the binding's span and name
    ids: HashMap<(usize, usize, String), usize>,
    /// the names each open block declares: a handle's id, or None
    scopes: Vec<Vec<(String, Option<usize>)>>,
    /// the field paths this body assigned a handle to
    places: HashMap<String, usize>,
    state: State,
    loops: Vec<LoopCtx>,
    /// open `try` bodies: their depth, and the states a raise inside can
    /// leave with (the handles declared outside the body)
    tries: Vec<(usize, State)>,
    /// checking module-level statements: the outermost block's bindings
    /// are globals, never dropped
    top: bool,
}

fn err(message: String, span: Span) -> TypeError {
    TypeError { message: crate::discard::shown(message), span }
}

/// A field path rooted at a name (`b.t`, `self.a.t`).
fn field_path(e: &HirExpr) -> Option<(String, String)> {
    match &e.kind {
        HirExprKind::Name(n) => Some((n.clone(), n.clone())),
        HirExprKind::Attr { value, name } => field_path(value).map(|(root, p)| (root, format!("{}.{}", p, name))),
        _ => None,
    }
}

/// Check one body: its parameters (`own` tasks are its handles), then
/// its statements.
pub(crate) fn check_body(c: &Checker, body: &[HirStmt], params: &[Param], top: bool) -> CResult<()> {
    let mut ck = Ck {
        c,
        handles: Vec::new(),
        ids: HashMap::new(),
        scopes: vec![Vec::new()],
        places: HashMap::new(),
        state: Some(BTreeMap::new()),
        loops: Vec::new(),
        tries: Vec::new(),
        top,
    };
    for p in params {
        if let ParamKind::Normal { name, ty: Some(TypeExpr::Own(inner)), .. } = &p.kind {
            let is_task = matches!(&**inner, TypeExpr::Generic { name: g, .. } if g == "Task");
            let line = body.first().map(|s| s.span.line).unwrap_or(0);
            let id = if is_task {
                Some(ck.new_handle(Handle { name: name.clone(), kind: Kind::Task, spawned: None, bound: line, param: true, place: false, depth: 0 }, (0, 0, name.clone())))
            } else {
                None
            };
            ck.scopes[0].push((name.clone(), id));
            if let (Some(id), Some(s)) = (id, ck.state.as_mut()) {
                s.insert(id, None);
            }
        } else if let ParamKind::Normal { name, .. } = &p.kind {
            ck.scopes[0].push((name.clone(), None));
        }
    }
    let at = body.last().map(|s| s.span).unwrap_or_default();
    ck.stmts_in(body, at, false)
}

impl<'a> Ck<'a> {
    fn new_handle(&mut self, h: Handle, key: (usize, usize, String)) -> usize {
        if let Some(&id) = self.ids.get(&key) {
            self.handles[id] = h;
            return id;
        }
        self.handles.push(h);
        let id = self.handles.len() - 1;
        self.ids.insert(key, id);
        id
    }

    fn depth(&self) -> usize {
        self.scopes.len() - 1
    }

    /// The handle a name holds, if it is one: the innermost binding of
    /// the name.
    fn lookup(&self, name: &str) -> Option<(usize, Option<usize>)> {
        for (d, scope) in self.scopes.iter().enumerate().rev() {
            if let Some((_, id)) = scope.iter().rev().find(|(n, _)| n == name) {
                return Some((d, *id));
            }
        }
        None
    }

    fn live(&self, id: usize) -> bool {
        matches!(&self.state, Some(s) if s.contains_key(&id))
    }

    fn end(&mut self, id: usize) {
        if let Some(s) = self.state.as_mut() {
            s.remove(&id);
        }
    }

    /// How a handle reads in an error: ``the task `t` (spawned at line 4)``.
    fn describe(&self, id: usize) -> String {
        let h = &self.handles[id];
        let what = match h.kind {
            Kind::Task => "task",
            Kind::Local => "spawn_local future",
        };
        let from = if h.param {
            format!("the parameter `own {}`", h.name)
        } else {
            match (h.spawned, h.kind) {
                (Some(l), Kind::Task) => format!("spawned at line {}", l),
                (Some(l), Kind::Local) => format!("started at line {}", l),
                (None, _) => format!("bound at line {}", h.bound),
            }
        };
        format!("the {} `{}` ({})", what, h.name, from)
    }

    /// What ends a handle, and the two ways to end this one.
    fn ending(&self, id: usize) -> (&'static str, String) {
        let h = &self.handles[id];
        match h.kind {
            Kind::Task => ("`join()` or `detach()`", format!("`{0}.join()` (wait for its result) or `{0}.detach()` (let it run on)", h.name)),
            Kind::Local => ("`await` or `detach()`", format!("`await {0}` (wait for its result) or `{0}.detach()` (let it run on)", h.name)),
        }
    }

    /// The error of a handle dropped unended at `span`; `how` says where
    /// (``at the end of its block``, ``by this `return` ``).
    fn dropped(&self, id: usize, how: &str, span: Span) -> TypeError {
        let note = self.state.as_ref().and_then(|s| s.get(&id).cloned().flatten());
        let note = note.map(|n| format!(" {}", n)).unwrap_or_default();
        let (ends, help) = self.ending(id);
        err(format!("{} is dropped {} without {}{}\n  help: end it with {}", self.describe(id), how, ends, note, help), span)
    }

    /// The first handle among `ids` still live: dropped at `span`.
    fn check_dropped(&self, ids: impl Iterator<Item = usize>, how: &str, span: Span) -> CResult<()> {
        for id in ids {
            if self.live(id) && !self.handles[id].place {
                return Err(self.dropped(id, how, span));
            }
        }
        Ok(())
    }

    /// The handles of the blocks at `depth` and deeper.
    fn ids_from(&self, depth: usize) -> Vec<usize> {
        let floor = if self.top { depth.max(1) } else { depth };
        self.scopes.iter().skip(floor).flat_map(|s| s.iter().filter_map(|(_, id)| *id)).collect()
    }

    /// The statements of a block: a scope of their own (`own_scope`), or
    /// the body's outermost (already open). `at` is where the block ends.
    fn stmts_in(&mut self, stmts: &[HirStmt], at: Span, own_scope: bool) -> CResult<()> {
        if own_scope {
            self.scopes.push(Vec::new());
        }
        for st in stmts {
            if self.state.is_none() {
                break;
            }
            self.stmt(st)?;
            // a raise inside an open `try` body can leave from here
            self.feed_tries();
        }
        let end = stmts.last().map(|s| s.span).unwrap_or(at);
        let depth = self.depth();
        let mine: Vec<usize> = if self.top && depth == 0 {
            Vec::new()
        } else {
            self.scopes[depth].iter().filter_map(|(_, id)| *id).collect()
        };
        if self.state.is_some() {
            self.check_dropped(mine.iter().copied(), "at the end of its block", end)?;
        }
        for id in mine {
            self.end(id);
        }
        if own_scope {
            self.scopes.pop();
        }
        Ok(())
    }

    /// Is this expression a handle the binding taking it owns (a place
    /// it would borrow is not)? Its kind and its making line.
    fn owned_handle(&self, e: &HirExpr) -> Option<(Kind, Option<usize>)> {
        match &e.kind {
            HirExprKind::Name(_) | HirExprKind::Attr { .. } | HirExprKind::Index { .. } | HirExprKind::Slice { .. } => return None,
            HirExprKind::Move { name } => {
                if let Some((_, Some(id))) = self.lookup(name) {
                    let h = &self.handles[id];
                    return Some((h.kind, h.spawned));
                }
            }
            HirExprKind::Call { func, .. } => {
                if let HirExprKind::Name(f) = &func.kind {
                    if f == "spawn_local" {
                        return Some((Kind::Local, Some(e.span.line)));
                    }
                    if f == "spawn_blocking" {
                        return Some((Kind::Task, Some(e.span.line)));
                    }
                }
            }
            HirExprKind::Spawn { .. } => return Some((Kind::Task, Some(e.span.line))),
            _ => {}
        }
        let t = self.c.expr_types.get(e).map(|t| unwrap_qualifier(&self.c.resolve_deep(t)))?;
        matches!(t, Type::Task(_)).then_some((Kind::Task, None))
    }

    /// A use of a name hands its handle on (or ends it): from here the
    /// checker no longer follows it. The fields this body assigned
    /// under it go with it.
    fn mention(&mut self, name: &str) {
        if let Some((_, Some(id))) = self.lookup(name) {
            self.end(id);
        }
        let prefix = format!("{}.", name);
        let gone: Vec<usize> = self.places.iter().filter(|(p, _)| p.starts_with(&prefix)).map(|(_, id)| *id).collect();
        for id in gone {
            self.end(id);
        }
    }

    fn expr(&mut self, e: &HirExpr) -> CResult<()> {
        match &e.kind {
            HirExprKind::Name(n) | HirExprKind::Move { name: n } => self.mention(n),
            HirExprKind::Block { stmts, value } => {
                self.scopes.push(Vec::new());
                let saved = self.state.clone();
                for st in stmts {
                    self.stmt(st)?;
                }
                self.expr(value)?;
                self.scopes.pop();
                // a comprehension's own handles are its business: keep
                // what it ended of the enclosing ones
                if self.state.is_none() {
                    self.state = saved;
                }
            }
            HirExprKind::Lambda { body, .. } => {
                let mut uses = HashMap::new();
                super::borrow::collect_uses_expr(body, &mut uses);
                for n in uses.keys() {
                    self.mention(n);
                }
            }
            _ => {
                for x in children(e) {
                    self.expr(x)?;
                }
            }
        }
        Ok(())
    }

    /// Bind `name` (a new binding, or an existing one rebound) to the
    /// value of `value`.
    fn bind(&mut self, name: &str, value: &HirExpr, new: bool, span: Span) -> CResult<()> {
        let existing = self.lookup(name);
        let made = self.owned_handle(value);
        // the binding's block: its own (a new binding), else the one
        // that declared it
        let depth = match (new, existing) {
            (false, Some((d, _))) => d,
            _ => self.depth(),
        };
        if let Some((d, Some(id))) = existing {
            if (!new || d == self.depth()) && self.live(id) {
                let (ends, help) = self.ending(id);
                return Err(err(format!("assigning `{}` drops {} without {}\n  help: end it first with {}", name, self.describe(id), ends, help), span));
            }
        }
        let id = made.map(|(kind, spawned)| {
            self.new_handle(
                Handle { name: name.to_string(), kind, spawned, bound: span.line, param: false, place: false, depth },
                (span.start, span.file, name.to_string()),
            )
        });
        match (new, existing) {
            (false, Some((d, _))) => {
                if let Some(slot) = self.scopes[d].iter_mut().rev().find(|(n, _)| n == name) {
                    slot.1 = id;
                }
            }
            _ => self.scopes[depth].push((name.to_string(), id)),
        }
        if let (Some(id), Some(s)) = (id, self.state.as_mut()) {
            s.insert(id, None);
        }
        Ok(())
    }

    fn stmt(&mut self, st: &HirStmt) -> CResult<()> {
        let line = st.span.line;
        match &st.kind {
            HirStmtKind::Binding { mutable, name, value, .. } => {
                self.expr(value)?;
                let new = *mutable || self.lookup(name).is_none();
                self.bind(name, value, new, st.span)?;
            }
            HirStmtKind::Assign { target, value } => {
                self.expr(value)?;
                match &target.kind {
                    HirExprKind::Name(n) => {
                        let new = self.lookup(n).is_none();
                        self.bind(n, value, new, st.span)?;
                    }
                    HirExprKind::Attr { value: obj, .. } => {
                        // the object's own reads (an index in `a[i].t`)
                        if field_path(obj).is_none() {
                            self.expr(obj)?;
                        }
                        if let Some((_, path)) = field_path(target) {
                            if let Some(&id) = self.places.get(&path) {
                                if self.live(id) {
                                    let (ends, help) = self.ending(id);
                                    return Err(err(format!("assigning `{}` drops {} without {}\n  help: end it first with {}", path, self.describe(id), ends, help), st.span));
                                }
                            }
                            if let Some((kind, spawned)) = self.owned_handle(value) {
                                let id = self.new_handle(
                                    Handle { name: path.clone(), kind, spawned, bound: line, param: false, place: true, depth: self.depth() },
                                    (st.span.start, st.span.file, path.clone()),
                                );
                                self.places.insert(path, id);
                                if let Some(s) = self.state.as_mut() {
                                    s.insert(id, None);
                                }
                            }
                        }
                    }
                    _ => self.expr(target)?,
                }
            }
            HirStmtKind::AugAssign { target, value, .. } => {
                self.expr(value)?;
                self.expr(target)?;
            }
            HirStmtKind::Del { name } => {
                if let Some((_, Some(id))) = self.lookup(name) {
                    if self.live(id) {
                        let (ends, help) = self.ending(id);
                        return Err(err(format!("`del {}` drops {} without {}\n  help: end it with {} instead", name, self.describe(id), ends, help), st.span));
                    }
                }
                self.mention(name);
            }
            HirStmtKind::Assert { test, msg } => {
                self.expr(test)?;
                if let Some(m) = msg {
                    self.expr(m)?;
                }
            }
            HirStmtKind::Return { value } => {
                if let Some(v) = value {
                    self.expr(v)?;
                }
                // its value's raise leaves for an open `try`'s handlers
                self.feed_tries();
                let ids = self.ids_from(0);
                self.check_dropped(ids.into_iter(), "by this `return`", st.span)?;
                self.state = None;
            }
            HirStmtKind::Raise { value } => {
                self.expr(value)?;
                self.feed_tries();
                self.state = None;
            }
            HirStmtKind::Panic { msg } => {
                if let Some(m) = msg {
                    self.expr(m)?;
                }
                self.state = None;
            }
            HirStmtKind::Break | HirStmtKind::Continue => {
                let brk = matches!(st.kind, HirStmtKind::Break);
                if let Some(depth) = self.loops.last().map(|l| l.depth) {
                    let ids = self.ids_from(depth);
                    let how = if brk { "by this `break`" } else { "by this `continue`" };
                    self.check_dropped(ids.iter().copied(), how, st.span)?;
                    // the loop's own handles end with its pass
                    let mut out = self.state.take();
                    if let Some(s) = out.as_mut() {
                        for id in ids {
                            s.remove(&id);
                        }
                    }
                    let l = self.loops.last_mut().unwrap();
                    if brk {
                        l.breaks = union(l.breaks.take(), &out);
                    } else {
                        l.conts = union(l.conts.take(), &out);
                    }
                }
                self.state = None;
            }
            HirStmtKind::Expr { expr } if self.c.expr_types.is_never(expr) => {
                self.expr(expr)?;
                self.feed_tries();
                self.state = None;
            }
            HirStmtKind::Expr { expr } => {
                self.expr(expr)?;
                if let Some((kind, _)) = self.owned_handle(expr) {
                    let (what, help) = match (kind, &expr.kind) {
                        (Kind::Task, HirExprKind::Spawn { .. }) => (
                            "the task spawned here",
                            "`(spawn f(...)).detach()` lets it run on; or bind it (`t = spawn f(...)`) and `t.join()` it".to_string(),
                        ),
                        (Kind::Task, _) => ("the task this expression gives", "end it: `(...).join()` or `(...).detach()`".to_string()),
                        (Kind::Local, _) => (
                            "the future spawn_local starts here",
                            "`spawn_local(...).detach()` lets it run on; or bind it and `await` it".to_string(),
                        ),
                    };
                    let ends = if kind == Kind::Task { "`join()` or `detach()`" } else { "`await` or `detach()`" };
                    return Err(err(format!("{} is dropped at once, without {}: its handle is discarded\n  help: {}", what, ends, help), expr.span));
                }
            }
            HirStmtKind::If { cond, body, elifs, orelse } => {
                self.expr(cond)?;
                let before = self.state.clone();
                let mut outs: Vec<State> = Vec::new();
                self.stmts_in(body, st.span, true)?;
                outs.push(self.state.take());
                self.state = before;
                for (c, b) in elifs {
                    self.expr(c)?;
                    let at = self.state.clone();
                    self.stmts_in(b, c.span, true)?;
                    outs.push(self.state.take());
                    self.state = at;
                }
                match orelse {
                    Some(o) => {
                        self.stmts_in(o, st.span, true)?;
                        outs.push(self.state.take());
                    }
                    None => {
                        let mut skip = self.state.take();
                        let others: Vec<State> = outs.clone();
                        let refs: Vec<&State> = others.iter().collect();
                        note_diverging(&mut skip, &refs, &format!("(on the path where the `if` at line {} takes no branch)", line));
                        outs.push(skip);
                    }
                }
                self.join(outs, &format!("(on a path through the `if` at line {})", line));
            }
            HirStmtKind::While { cond, body } => {
                self.expr(cond)?;
                let forever = matches!(cond.kind, HirExprKind::Bool(true));
                self.run_loop(body, st.span, forever, &format!("(when the `while` loop at line {} ends)", line))?;
            }
            HirStmtKind::For { targets, iter, body, .. } => {
                self.expr(iter)?;
                self.run_loop_with(body, st.span, false, &format!("(when the `for` loop at line {} runs no pass)", line), targets)?;
            }
            HirStmtKind::Match { expr, cases, .. } => {
                self.expr(expr)?;
                let before = self.state.clone();
                let mut outs = Vec::new();
                for case in cases {
                    self.state = before.clone();
                    self.scopes.push(pattern_names(&case.pattern).into_iter().map(|n| (n, None)).collect());
                    if let Some(g) = &case.guard {
                        self.expr(g)?;
                    }
                    self.stmts_in(&case.body, st.span, false)?;
                    self.scopes.pop();
                    outs.push(self.state.take());
                }
                // a guard may fail every case of a statement match
                if cases.iter().all(|c| c.guard.is_some()) || cases.is_empty() {
                    outs.push(before);
                }
                self.join(outs, &format!("(on a path through the `match` at line {})", line));
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                let before = self.state.clone();
                // the states a raise in the body leaves with: each
                // statement's, once done (a handle it ends is ended:
                // `join` re-raising its task's error has joined it)
                self.tries.push((self.depth() + 1, None));
                let r = self.stmts_in(body, st.span, true);
                let (_, raised) = self.tries.pop().unwrap_or_default();
                r?;
                if let Some(o) = orelse {
                    self.stmts_in(o, st.span, true)?;
                }
                let mut outs = vec![self.state.take()];
                for h in handlers {
                    self.state = raised.clone();
                    let names: Vec<(String, Option<usize>)> = h.name.iter().map(|n| (n.clone(), None)).collect();
                    self.scopes.push(names);
                    self.stmts_in(&h.body, st.span, false)?;
                    self.scopes.pop();
                    outs.push(self.state.take());
                }
                self.join(outs, &format!("(on a path through the `try` at line {})", line));
                if let Some(f) = finally {
                    if self.state.is_none() {
                        // every path leaves: the `finally` still runs (its
                        // own handles are checked on the way)
                        self.state = raised.or(before);
                        self.stmts_in(f, st.span, true)?;
                        self.state = None;
                    } else {
                        self.stmts_in(f, st.span, true)?;
                    }
                }
            }
            HirStmtKind::Block { stmts, .. } | HirStmtKind::Unsafe { body: stmts } => {
                self.stmts_in(stmts, st.span, true)?;
            }
            HirStmtKind::FuncDef(f) => {
                // a nested function's reads of this body's handles hand
                // them on (it may run them later)
                let mut uses = HashMap::new();
                collect_uses_stmts(&f.body, &mut uses);
                for n in uses.keys() {
                    self.mention(n);
                }
                let d = self.depth();
                self.scopes[d].push((f.name.clone(), None));
            }
            HirStmtKind::ClassDef(_)
            | HirStmtKind::EnumDef(_)
            | HirStmtKind::TraitDef(_)
            | HirStmtKind::OperatorDef { .. }
            | HirStmtKind::Extern { .. }
            | HirStmtKind::Import { .. }
            | HirStmtKind::ImportFrom { .. }
            | HirStmtKind::Pass => {}
        }
        Ok(())
    }

    /// A raise leaves from here: the open `try` bodies' handlers see the
    /// handles declared outside each.
    fn feed_tries(&mut self) {
        for i in 0..self.tries.len() {
            let d = self.tries[i].0;
            let kept: State = self.state.as_ref().map(|s| {
                s.iter().filter(|(id, _)| self.handles[**id].depth < d).map(|(k, v)| (*k, v.clone())).collect()
            });
            let prev = std::mem::take(&mut self.tries[i].1);
            self.tries[i].1 = union(prev, &kept);
        }
    }

    /// The paths of a branching statement join: each handle live on one
    /// and ended on another takes `note`.
    fn join(&mut self, mut outs: Vec<State>, note: &str) {
        let copy = outs.clone();
        for (i, o) in outs.iter_mut().enumerate() {
            let others: Vec<&State> = copy.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, s)| s).collect();
            note_diverging(o, &others, note);
        }
        let mut st: State = None;
        for o in &outs {
            st = union(st, o);
        }
        self.state = st;
    }

    fn run_loop(&mut self, body: &[HirStmt], at: Span, forever: bool, note: &str) -> CResult<()> {
        self.run_loop_with(body, at, forever, note, &[])
    }

    /// A loop: its body from the states that reach its head (before it,
    /// at its end, at a `continue`) until they no longer grow; it leaves
    /// from its head (unless `while true`) and at each `break`.
    fn run_loop_with(&mut self, body: &[HirStmt], at: Span, forever: bool, note: &str, targets: &[String]) -> CResult<()> {
        let entry = self.state.clone();
        let mut head = entry.clone();
        let mut breaks: State;
        let mut first_out: Option<State> = None;
        loop {
            self.state = head.clone();
            self.loops.push(LoopCtx { depth: self.depth() + 1, breaks: None, conts: None });
            self.scopes.push(targets.iter().map(|t| (t.clone(), None)).collect());
            let r = self.stmts_in(body, at, false);
            self.scopes.pop();
            let l = self.loops.pop().unwrap();
            r?;
            breaks = l.breaks;
            if first_out.is_none() {
                first_out = Some(union(self.state.clone(), &l.conts));
            }
            let mut next = union(head.clone(), &self.state.take());
            next = union(next, &l.conts);
            let same = match (&next, &head) {
                (Some(a), Some(b)) => a.keys().eq(b.keys()),
                (None, None) => true,
                _ => false,
            };
            head = next;
            if same {
                break;
            }
        }
        let mut leave = if forever { None } else { head };
        let others = [&breaks];
        note_diverging(&mut leave, &others, note);
        if let (Some(l), Some(e), Some(Some(out))) = (leave.as_mut(), entry.as_ref(), first_out.as_ref()) {
            // a handle a pass ends, live when the loop runs none
            for (id, n) in l.iter_mut() {
                if n.is_none() && e.contains_key(id) && !out.contains_key(id) {
                    *n = Some(note.to_string());
                }
            }
        }
        self.state = union(leave, &breaks);
        Ok(())
    }
}

/// The names a `case` pattern binds.
fn pattern_names(p: &HirPattern) -> Vec<String> {
    match p {
        HirPattern::Binding(n) => vec![n.clone()],
        HirPattern::Variant { sub, .. } | HirPattern::Tuple(sub) => sub.iter().flat_map(pattern_names).collect(),
        _ => Vec::new(),
    }
}

/// An expression's direct subexpressions (a lambda's body and a block
/// are the caller's).
fn children(e: &HirExpr) -> Vec<&HirExpr> {
    match &e.kind {
        HirExprKind::List(xs) | HirExprKind::Tuple(xs) | HirExprKind::Set(xs) => xs.iter().collect(),
        HirExprKind::Dict(kv) => kv.iter().flat_map(|(k, v)| [k, v]).collect(),
        HirExprKind::BinOp { l, r, .. } => vec![l, r],
        HirExprKind::UnaryOp { e, .. } | HirExprKind::Not(e) => vec![e],
        HirExprKind::BoolOp { values, .. } => values.iter().collect(),
        HirExprKind::Compare { operands, .. } => operands.iter().collect(),
        HirExprKind::Cond { test, body, orelse } => vec![test, body, orelse],
        HirExprKind::TryExpr { body, fallback, .. } => vec![body, fallback],
        HirExprKind::Call { func, args, keywords } => {
            let mut v: Vec<&HirExpr> = vec![func];
            v.extend(args.iter());
            v.extend(keywords.iter().map(|(_, x)| x));
            v
        }
        HirExprKind::Attr { value, .. } => vec![value],
        HirExprKind::Index { value, index } => vec![value, index],
        HirExprKind::Slice { value, lower, upper } => {
            let mut v: Vec<&HirExpr> = vec![value];
            v.extend(lower.iter().map(|b| &**b));
            v.extend(upper.iter().map(|b| &**b));
            v
        }
        HirExprKind::Await { expr }
        | HirExprKind::Spawn { expr }
        | HirExprKind::Propagate { expr }
        | HirExprKind::Display { expr } => vec![expr],
        HirExprKind::EnumCheck { value, .. } | HirExprKind::EnumPayload { value, .. } | HirExprKind::ErrorIs { value, .. } => vec![value],
        _ => Vec::new(),
    }
}
