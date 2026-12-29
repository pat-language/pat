//! MIR interpreter — executes the lowered MIR (explicit ownership ops).
//!
//! This is the production execution path for `pat run`: the program has
//! been type-checked and borrow-checked, lowered to MIR (explicit
//! `Let`/`BorrowRef`/`Move`/`LetUnwrap` bindings and statically computed
//! drop lists), and executed here. Ownership is structural: the
//! interpreter runs the static drop list at scope end on every exit
//! path and never consults dynamic borrow flags (the borrow checker
//! already validated the program). The runtime mutability and
//! homogeneous-collection checks stay as a safety net.
//!
//! Programs using constructs the MIR lowering does not cover yet
//! (`try`/`except`, `match`, `await`, `spawn`, lambdas, `async def`)
//! never reach this interpreter: `pat run` falls back to the AST
//! interpreter for the whole program.

use super::*;
use crate::hir::*;
use crate::mir::*;

/// The binding a change of a place changes (`self.items[0]` → `self`),
/// or None for temporaries (`get_list().append(...)`) and for a place
/// reached through a pointer's element: a store through a pointer
/// changes memory, not the binding (spec/ownership.md).
fn hir_root_name(expr: &MirExpr) -> Option<&str> {
    match &expr.kind {
        MirExprKind::Name(n) => Some(n),
        MirExprKind::Index { value, .. } if is_ptr(value) => None,
        MirExprKind::Attr { value, .. } | MirExprKind::Index { value, .. } => hir_root_name(value),
        _ => None,
    }
}

/// The parts of a call's places evaluated before it (`hold_parts`), bound
/// in a scope of their own.
#[derive(Default)]
struct HeldParts {
    env: Option<Rc<Env>>,
    n: usize,
}

impl HeldParts {
    /// Bind the value of the part `e`: the name standing for it.
    fn bind(&mut self, env: &Rc<Env>, e: &MirExpr, v: Value) -> MirExpr {
        let name = format!("__held{}", self.n);
        self.n += 1;
        self.env.get_or_insert_with(|| env.child()).define(&name, v, true);
        MirExpr { kind: MirExprKind::Name(name), ty: e.ty.clone(), span: e.span }
    }
}

impl Interp {
    /// Run a lowered MIR module: execute the module statements in the
    /// global environment, then call `main()` if defined. Globals are
    /// not dropped (they live for the whole program).
    pub fn run_mir(&mut self, module: &MirModule) -> InterpResult<()> {
        self.tables = module.tables.clone();
        let globals = self.globals.clone();
        // the declarations first: the lifted lambdas, and (for a program
        // with a pure-pat std module appended, e.g. std.dataframe) the
        // library's functions/classes/enums, which the program's imports
        // bind before its statements run
        let decl = |s: &MirStmt| matches!(&s.kind, MirStmtKind::FuncDef(_) | MirStmtKind::ClassDef(_) | MirStmtKind::EnumDef(_));
        for stmt in module.stmts.iter().filter(|s| decl(s)) {
            self.exec_mir_stmt(&globals, stmt)?;
        }
        let rest: Vec<MirStmt> = module.stmts.iter().filter(|s| !decl(s)).cloned().collect();
        self.exec_mir_stmts(&globals, &rest)?;
        if let Ok(Value::MirFunction(f)) = self.globals.get("main") {
            // an `int` result is the program's exit status
            if let Value::Int(code) = self.call_mir_function(&f, Vec::new())? {
                self.exit_code = Some(code);
            }
        }
        // the tasks left run to completion
        self.finish_tasks()
    }

    /// `spawn <expr>`: a call's callee and arguments are evaluated here
    /// and the call is queued as a task (src/interp/sched.rs); any other
    /// expression is evaluated here and the task drives the future it
    /// gives. `spawn_blocking(<expr>)` runs the work here. Either way a
    /// declared error or a panic of the work is captured in the task —
    /// join/await re-raise it on the same channel, not the spawn site.
    fn spawn_capture(&mut self, env: &Rc<Env>, expr: &MirExpr, blocking: bool) -> InterpResult<Value> {
        let site = Some(expr.span);
        let work = if blocking {
            None
        } else if let MirExprKind::Call { func, args, keywords } = &expr.kind {
            let evaluated = (|| -> InterpResult<super::sched::Work> {
                let f = self.eval_mir_expr(env, func)?;
                let mut argv = Vec::new();
                for a in args {
                    argv.push(self.eval_mir_expr(env, a)?);
                }
                let mut kwargs = Vec::new();
                for (n, v) in keywords {
                    kwargs.push((n.clone(), self.eval_mir_expr(env, v)?));
                }
                Ok(super::sched::Work::Call(f, argv, kwargs))
            })();
            Some(evaluated)
        } else {
            Some(self.eval_mir_expr(env, expr).map(super::sched::Work::Value))
        };
        match work {
            Some(Ok(w)) => return Ok(self.spawn_task(w, site)),
            Some(Err(e @ (Signal::Raise(_) | Signal::Panic(_)))) => return Ok(self.new_task(Err(e), site)),
            Some(Err(other)) => return Err(other),
            None => {}
        }
        let v = match self.eval_mir_expr(env, expr) {
            Ok(v) => v,
            Err(e @ (Signal::Raise(_) | Signal::Panic(_))) => return Ok(self.new_task(Err(e), site)),
            Err(other) => return Err(other),
        };
        // a future is driven to completion here
        let v = match v {
            Value::MirFuture(f) => match self.drive_mir_future(f) {
                Ok(v) => v,
                Err(e @ (Signal::Raise(_) | Signal::Panic(_))) => return Ok(self.new_task(Err(e), site)),
                Err(other) => return Err(other),
            },
            other => other,
        };
        Ok(self.new_task(Ok(v), site))
    }

    /// Run a REPL snippet (a lowered MIR module) in the global environment.
    /// Returns the value to echo when the snippet is a single expression
    /// statement. Globals are not dropped: snippet bindings persist for
    /// the whole session.
    pub fn run_mir_snippet(&mut self, module: &MirModule) -> InterpResult<Option<Value>> {
        for (n, bytes) in &module.tables {
            self.tables.insert(n.clone(), bytes.clone());
            self.ptr_tables.remove(n);
        }
        let globals = self.globals.clone();
        // define the snippet's functions first: a lifted lambda function
        // is appended after the snippet's statements but referenced by
        // them (the ClosureNew expr)
        for stmt in &module.stmts {
            if matches!(stmt.kind, MirStmtKind::FuncDef(_)) {
                self.exec_mir_stmt(&globals, stmt)?;
            }
        }
        let rest: Vec<&MirStmt> = module
            .stmts
            .iter()
            .filter(|s| !matches!(s.kind, MirStmtKind::FuncDef(_)))
            .collect();
        if rest.len() == 1 {
            if let MirStmtKind::Expr { expr } = &rest[0].kind {
                let v = self.eval_mir_expr(&globals, expr)?;
                // the snippet's end is main's: the tasks left run
                self.finish_tasks()?;
                return Ok(Some(v));
            }
        }
        for stmt in rest {
            self.exec_mir_stmt(&globals, stmt)?;
        }
        self.finish_tasks()?;
        Ok(None)
    }

    // ----- blocks and drops -----

    /// Execute a scope: run its statements, then run the static drop
    /// list — on every exit path (normal, return, break/continue,
    /// exception unwinding).
    fn exec_mir_block(&mut self, env: &Rc<Env>, block: &MirBlock) -> InterpResult<()> {
        let mut result = self.exec_mir_stmts(env, &block.stmts);
        if matches!(block.stmts.first(), Some(MirStmt { kind: MirStmtKind::LetUnwrap { .. }, .. })) {
            result = self.close_with_files(env, block, result);
        }
        // a panic poisons the locks still held, before any guard drops
        if matches!(result, Err(Signal::Panic(_))) {
            self.poison_held_locks();
        }
        // a raise or a panic unwinding: a task handle let go is detached
        let unwinding = matches!(result, Err(Signal::Raise(_) | Signal::Panic(_)));
        if unwinding {
            super::unwinding(true);
        }
        self.drop_mir_names(env, &block.drops, matches!(result, Err(Signal::Panic(_))));
        if unwinding {
            super::unwinding(false);
        }
        if !super::drop_pending() {
            return result;
        }
        match super::take_drop_panic() {
            Some(p) if !unwinding => Err(p),
            _ => result,
        }
    }

    /// The end of a `with` block, unless an error or a panic leaves it: its
    /// files still held are closed, the last first. An error of a close
    /// takes the place of the block's outcome; the files left are then
    /// closed by their drops.
    fn close_with_files(&mut self, env: &Rc<Env>, block: &MirBlock, result: InterpResult<()>) -> InterpResult<()> {
        if matches!(result, Err(Signal::Raise(_) | Signal::Panic(_))) {
            return result;
        }
        for s in block.stmts.iter().rev() {
            let MirStmtKind::CloseAtEnd { name, .. } = &s.kind else { continue };
            let Some(Err(why)) = env.own_value(name).map(|f| super::builtins::close_at_end(&f)) else { continue };
            if let Err(Signal::Return(v)) = result {
                self.drop_held(vec![v]);
            }
            return Err(Signal::Raise(exception("IoError", &why)));
        }
        result
    }

    fn exec_mir_stmts(&mut self, env: &Rc<Env>, stmts: &[MirStmt]) -> InterpResult<()> {
        for stmt in stmts {
            let r = self.exec_mir_stmt(env, stmt);
            // a task handle the statement let go unended (an expression's
            // value, an overwrite, `del`): the panic, once it is done
            if super::drop_pending() {
                if let Some(p) = super::take_drop_panic() {
                    if !matches!(r, Err(Signal::Raise(_) | Signal::Panic(_))) {
                        return Err(p);
                    }
                }
            }
            r?;
        }
        Ok(())
    }

    /// Run the static drop list: owned bindings in reverse declaration
    /// order. Bindings already moved out or `del`et are skipped (their
    /// slot is empty — no double drop).
    fn drop_mir_names(&mut self, env: &Rc<Env>, drops: &[String], panicking: bool) {
        // the owned bindings are taken out first, then every other
        // binding of the ending scope (its borrows) lets go: a value
        // whose only remaining holder is this scope is dropped, one a
        // container or an outer scope still holds is not (`run_drop`).
        // A borrow can be the last holder of a value its owner gave
        // away (`x = y`, then `take(y)`): the value goes with it, as
        // the compiled modes release the borrow's reference (an `own
        // ptr` is freed by its owner only)
        let mut owned: Vec<Value> = drops.iter().filter_map(|name| env.take_if_present(name)).collect();
        // a panic unwinds the function's own values first, then what its
        // caller holds for it (a temporary argument it borrows): the
        // compiled modes walk their frames innermost first
        if panicking {
            for v in std::mem::take(&mut owned) {
                self.run_drop(v);
            }
        }
        for v in env.take_values() {
            if !matches!(v, Value::Ptr(_)) {
                self.run_drop(v);
            }
        }
        // each value is let go before the next is looked at: a holder
        // of another (a guard of its lock, a closure of its capture, a
        // handle of a shared box) bound later is gone when the earlier
        // one is dropped, as the compiled modes release them in turn
        for v in owned {
            self.run_drop(v);
        }
    }

    // ----- statements -----

    fn exec_mir_stmt(&mut self, env: &Rc<Env>, stmt: &MirStmt) -> InterpResult<()> {
        match &stmt.kind {
            MirStmtKind::Let { mutable, name, value } => {
                let v = self.eval_mir_expr(env, value)?;
                env.define(name, v, *mutable);
                Ok(())
            }
            MirStmtKind::LetUnwrap { mutable, name, value } => {
                // a `with` binding: bind the Ok value; an Err raises
                let v = self.eval_mir_expr(env, value)?;
                let v = match v {
                    Value::Enum(e) if e.enum_name == "Result" && e.variant == "Ok" => {
                        e.payload.first().cloned().unwrap_or(Value::None)
                    }
                    Value::Enum(e) if e.enum_name == "Result" && e.variant == "Err" => {
                        return Err(Signal::Raise(e.payload.first().cloned().unwrap_or(Value::None)));
                    }
                    other => other,
                };
                env.define_with(name, v, *mutable, true);
                Ok(())
            }
            // (read at the end of the block: close_with_files)
            MirStmtKind::CloseAtEnd { .. } => Ok(()),
            MirStmtKind::BorrowRef { mutable, from, to } => {
                let v = env.get(from)?;
                env.define_with(to, v, *mutable, false);
                Ok(())
            }
            MirStmtKind::Move { mutable, from, to } => {
                let v = env.take(from)?;
                env.define(to, v, *mutable);
                Ok(())
            }
            MirStmtKind::Assign { target, value } => {
                let v = self.eval_mir_expr(env, value)?;
                if matches!(target.kind, MirExprKind::Name(_)) {
                    return self.assign_mir_place(env, target, v);
                }
                // a place that fails (an index out of bounds, one whose
                // evaluation raises) lets the value go
                let held = v.clone();
                let r = self.assign_mir_place(env, target, v);
                if r.is_err() {
                    self.drop_held(vec![held]);
                } else {
                    // (a store whose old value's drop emptied the place's
                    // holder: the statement was the last to hold it)
                    self.done_with(held, None);
                }
                r
            }
            MirStmtKind::AugAssign { target, op, value } => {
                // `c[f()] += v` evaluates the index once (Python's rule,
                // the compiled modes'): it is bound to a hidden name in a
                // child scope, and the read and the write index by it
                if let MirExprKind::Index { value: container, index } = &target.kind {
                    // (a `@c_layout` class's field: its address is found once)
                    if crate::c_layout::is_field(container) {
                        if let (Value::Ptr(p), Value::Int(i)) = (self.eval_mir_expr(env, container)?, self.eval_mir_expr(env, index)?) {
                            let cur = self.ptr_read(&p, i, false)?;
                            let v = self.eval_mir_expr(env, value)?;
                            let result = self.eval_binop(*op, cur, v)?;
                            return self.ptr_write(&p, i, result);
                        }
                    }
                    if !matches!(index.kind, MirExprKind::Name(_) | MirExprKind::Int(_)) {
                        let iv = self.eval_mir_expr(env, index)?;
                        let scope = env.child();
                        scope.define("__aug_index", iv, false);
                        let mut name = (**index).clone();
                        name.kind = MirExprKind::Name("__aug_index".to_string());
                        let mut t = target.clone();
                        t.kind = MirExprKind::Index { value: container.clone(), index: Box::new(name) };
                        let cur = self.eval_mir_expr(&scope, &t)?;
                        let v = self.eval_mir_expr(&scope, value)?;
                        let result = self.eval_binop(*op, cur, v)?;
                        return self.assign_mir_place(&scope, &t, result);
                    }
                }
                let cur = self.eval_mir_expr(env, target)?;
                let v = self.eval_mir_expr(env, value)?;
                let result = self.eval_binop(*op, cur, v)?;
                self.assign_mir_place(env, target, result)
            }
            MirStmtKind::Del { name } => {
                // `del x` drops the value early (its `drop` runs)
                let v = env.take(name)?;
                self.run_drop(v);
                Ok(())
            }
            MirStmtKind::Assert { test, msg } => {
                if !truthy(&self.eval_mir_expr(env, test)?) {
                    let m = match msg {
                        Some(m) => to_display(&self.eval_mir_expr(env, m)?),
                        None => "assertion failed".to_string(),
                    };
                    return Err(Signal::Panic(exception("Panic", &m)));
                }
                Ok(())
            }
            MirStmtKind::Return { value } => {
                let v = match value {
                    Some(e) => self.eval_mir_expr(env, e)?,
                    None => Value::None,
                };
                Err(Signal::Return(v))
            }
            MirStmtKind::Raise { value } => {
                let v = self.eval_mir_expr(env, value)?;
                Err(Signal::Raise(v))
            }
            MirStmtKind::Panic { msg } => {
                let m = match msg {
                    Some(m) => to_display(&self.eval_mir_expr(env, m)?),
                    None => String::new(),
                };
                Err(Signal::Panic(exception("Panic", &m)))
            }
            MirStmtKind::Try { body, handlers, orelse, finally } => {
                // catches the declared error channel (Signal::Raise) only;
                // panics (Signal::Panic) propagate uncatchably
                let body_result = self.exec_mir_block(&env.child(), body);
                let mut outcome: InterpResult<()> = match &body_result {
                    Err(Signal::Raise(v)) => {
                        let tn = type_name(v);
                        let mut res: Option<InterpResult<()>> = None;
                        for h in handlers {
                            let matches = match &h.ty {
                                Some(t) => type_expr_name(t) == tn,
                                None => true,
                            };
                            if matches {
                                let env2 = env.child();
                                if let Some(n) = &h.name {
                                    env2.define(n, v.clone(), false);
                                }
                                res = Some(self.exec_mir_block(&env2, &h.body));
                                break;
                            }
                        }
                        match res {
                            Some(r) => r,
                            None => body_result.clone(),
                        }
                    }
                    Ok(()) => match orelse {
                        Some(eb) => self.exec_mir_block(&env.child(), eb),
                        None => Ok(()),
                    },
                    Err(other) => Err(other.clone()),
                };
                // a panic runs the drops alone (spec/types.md)
                let runs = !matches!(outcome, Err(Signal::Panic(_)));
                if let Some(fb) = finally.as_ref().filter(|_| runs) {
                    // a finally that ends otherwise than normally (a
                    // raise, a panic, a return) replaces the outcome, as
                    // Python's
                    let f = self.exec_mir_block(&env.child(), fb);
                    if outcome.is_ok() || f.is_err() {
                        outcome = f;
                    }
                }
                outcome
            }
            MirStmtKind::Break => Err(Signal::Break),
            MirStmtKind::Continue => Err(Signal::Continue),
            MirStmtKind::Pass => Ok(()),
            MirStmtKind::Import { path, alias } => {
                let key = path.join(".");
                // a std module written in pat (std.json): `m.f` on its
                // alias was lowered to `f`, already in the globals
                if !self.modules.contains_key(&key) && path.len() == 2 && path[0] == "std" && crate::codegen::PAT_STD_MODULES.contains(&path[1].as_str()) {
                    return Ok(());
                }
                let module = self
                    .modules
                    .get(&key)
                    .cloned()
                    .ok_or_else(|| Signal::Panic(exception("ImportError", &format!("cannot import `{}` (the interpreter prototype supports std.* only)", key))))?;
                let name = alias.clone().unwrap_or_else(|| path.last().unwrap().clone());
                env.define(&name, Value::Module(module), false);
                Ok(())
            }
            MirStmtKind::ImportFrom { path, names } => {
                let key = path.join(".");
                let module = match self.modules.get(&key).cloned() {
                    Some(m) => m,
                    // a std module written in pat (std.dataframe): its
                    // definitions are top-level statements of the program,
                    // already in the globals — the import binds them
                    None => {
                        // a name without a value here: a builtin of the
                        // prelude the module names (std.gpu's `GpuError`,
                        // reached under its own name), or a class of a
                        // module the interpreter has the declarations of
                        // that the lowering makes per instance (std.gpu's
                        // `Workgroup[T, N: int]`)
                        let declared = path.len() == 2 && path[0] == "std" && crate::codegen::INTERP_ABSENT_STD_MODULES.contains(&path[1].as_str());
                        let prelude = crate::check::Checker::prelude_names();
                        for n in names {
                            if n.alias.is_none() && env.get(&n.name).is_err() && (declared || prelude.contains(&n.name)) {
                                continue;
                            }
                            let v = env.get(&n.name).map_err(|_| {
                                Signal::Panic(exception("ImportError", &format!("cannot import `{}` (the interpreter prototype supports std.* only)", key)))
                            })?;
                            let name = n.alias.clone().unwrap_or_else(|| n.name.clone());
                            env.define(&name, v, false);
                        }
                        return Ok(());
                    }
                };
                for n in names {
                    // a name the native module lacks may be one of its
                    // definitions written in pat (std.csv's csv_reader,
                    // runtime/std/csvreader.pat): already in the globals
                    let v = match module.get(&n.name).cloned() {
                        Some(v) => v,
                        None => env
                            .get(&n.name)
                            .ok()
                            .filter(|_| pat_std_names().contains(&n.name))
                            .ok_or_else(|| Signal::Panic(exception("ImportError", &format!("`{}` has no name `{}`", key, n.name))))?,
                    };
                    let name = n.alias.clone().unwrap_or_else(|| n.name.clone());
                    env.define(&name, v, false);
                }
                Ok(())
            }
            MirStmtKind::Expr { expr } => {
                let v = self.eval_mir_expr(env, expr)?;
                // a value no binding takes is dropped, as the compiled
                // modes release it (`xs.pop()`, `d.remove(k)`, a list
                // of tasks); a value something else still holds is not
                // (`run_drop`)
                if !matches!(v, Value::Ptr(_)) {
                    self.run_drop(v);
                }
                Ok(())
            }
            MirStmtKind::FuncDef(f) => {
                let fv = Rc::new(MirFuncVal { def: Rc::new(f.clone()), env: env.clone() });
                env.define(&f.name, Value::MirFunction(fv), false);
                Ok(())
            }
            MirStmtKind::ClassDef(c) => {
                let def = Rc::new(c.def.clone());
                self.classes.insert(c.def.name.clone(), def.clone());
                env.define(&c.def.name, Value::Type(Rc::new(TypeVal { kind: TypeKind::Class(def) })), false);
                self.register_mir_methods(&env, &c.def.name, &c.methods);
                Ok(())
            }
            MirStmtKind::EnumDef(e) => {
                let def = Rc::new(e.def.clone());
                self.enums.insert(e.def.name.clone(), def.clone());
                env.define(&e.def.name, Value::Type(Rc::new(TypeVal { kind: TypeKind::Enum(def) })), false);
                for variant in &e.def.variants {
                    if variant.payload.is_empty() {
                        // unit variant: the name IS the value (like Rust's None)
                        env.define(&variant.name, enum_val(&e.def.name, &variant.name, vec![]), false);
                    } else {
                        let v = Value::Type(Rc::new(TypeVal {
                            kind: TypeKind::Variant {
                                enum_name: e.def.name.clone(),
                                variant: variant.name.clone(),
                                arity: variant.payload.len(),
                            },
                        }));
                        env.define(&variant.name, v, false);
                    }
                }
                self.register_mir_methods(&env, &e.def.name, &e.methods);
                Ok(())
            }
            MirStmtKind::TraitDef(t) => {
                self.traits.push(t.name.clone());
                Ok(())
            }
            MirStmtKind::OperatorDef { .. } => {
                Err(type_error("operator definition outside a class/enum body".to_string()))
            }
            MirStmtKind::If { cond, body, elifs, orelse } => {
                if truthy(&self.eval_mir_expr(env, cond)?) {
                    return self.exec_mir_block(&env.child(), body);
                }
                for (c, b) in elifs {
                    if truthy(&self.eval_mir_expr(env, c)?) {
                        return self.exec_mir_block(&env.child(), b);
                    }
                }
                match orelse {
                    Some(b) => self.exec_mir_block(&env.child(), b),
                    None => Ok(()),
                }
            }
            MirStmtKind::While { cond, body } => {
                loop {
                    if !truthy(&self.eval_mir_expr(env, cond)?) {
                        break;
                    }
                    match self.exec_mir_block(&env.child(), body) {
                        Ok(()) => {}
                        Err(Signal::Break) => break,
                        Err(Signal::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            MirStmtKind::For { targets, mutable, iter, body } => {
                let it = self.eval_mir_expr(env, iter)?;
                // a generator made for the loop: let go (closed, if it
                // waits at a `yield`) when the loop ends
                if let Value::Native(n) = &it {
                    if let NativeVal::Gen(_) = n.as_ref() {
                        let r = self.run_for(env, targets, *mutable, it.clone(), body);
                        self.run_drop(it);
                        return r;
                    }
                }
                self.run_for(env, targets, *mutable, it, body)
            }
            MirStmtKind::Block { block } => self.exec_mir_block(&env.child(), block),
            MirStmtKind::Extern { fns, .. } => {
                for f in fns {
                    let v = ffi::resolve(f)?;
                    env.define(&f.name, v, false);
                }
                Ok(())
            }
            MirStmtKind::Unsafe { body } => self.exec_mir_block(&env.child(), body),
        }
    }

    /// Register a class/enum body's MIR methods: inherent methods and
    /// trait impls (via `@trait(Name)` decorators).
    fn register_mir_methods(&mut self, env: &Rc<Env>, type_name: &str, methods: &[MirStmt]) {
        for method in methods {
            match &method.kind {
                MirStmtKind::FuncDef(f) => {
                    let fv = Rc::new(MirFuncVal { def: Rc::new(f.clone()), env: env.clone() });
                    match method_trait(&f.decorators) {
                        Some(t) => {
                            self.mir_trait_impls
                                .entry((t, type_name.to_string()))
                                .or_default()
                                .insert(f.name.clone(), fv);
                        }
                        None => {
                            self.mir_inherent
                                .entry(type_name.to_string())
                                .or_default()
                                .insert(f.name.clone(), fv);
                        }
                    }
                }
                MirStmtKind::OperatorDef { op, params, ret, throws, body, decorators, .. } => {
                    if let Some(t) = method_trait(decorators) {
                        let fv = Rc::new(MirFuncVal {
                            def: Rc::new(MirFunc {
                                name: op_symbol(*op).to_string(),
                                type_params: vec![],
                                params: params.clone(),
                                ret: ret.clone(),
                                throws: throws.clone(),
                                doc: None,
                                body: body.clone(),
                                is_async: false,
                                is_export: false,
                                decorators: vec![],
                                sig: None,
                            }),
                            env: env.clone(),
                        });
                        self.mir_trait_impls
                            .entry((t, type_name.to_string()))
                            .or_default()
                            .insert(op_symbol(*op).to_string(), fv);
                    }
                }
                _ => {}
            }
        }
    }

    // ----- calls -----

    pub(crate) fn call_mir_function(&mut self, func: &Rc<MirFuncVal>, args: Vec<Value>) -> InterpResult<Value> {
        let env = func.env.child();
        self.bind_params(&env, &func.def.params, args, Vec::new())?;
        // the static drop list of a `drop` method excludes `self` (the
        // lowering did that): the receiver is consumed by the drop
        let result = match self.exec_mir_block(&env, &func.def.body) {
            Ok(()) => Ok(Value::None),
            Err(Signal::Return(v)) => Ok(v),
            Err(e) => Err(e),
        };
        // a `var T` param given a new value: the call writes it back to
        // its argument's place (a mutable reborrow, spec/ownership.md §4)
        let mut out = Vec::new();
        for (i, p) in func.def.params.iter().enumerate() {
            let name = match &p.kind {
                ParamKind::Normal { name, .. } => name.as_str(),
                ParamKind::SelfMut => "self",
                _ => continue,
            };
            if let Some(v) = env.vars.borrow().get(name).and_then(|s| s.rebound.clone()) {
                out.push((i, v));
            }
        }
        self.var_out = if out.is_empty() { None } else { Some((func.clone(), out)) };
        result
    }

    /// After a call of `f` with `args`: the `var` params its function
    /// rebound, written back to the argument places (a name, a field, an
    /// element).
    /// A panic abandons what was not written back yet: a field or an
    /// element keeps its value, and the new one goes.
    fn write_back_var_params(&mut self, env: &Rc<Env>, f: Value, callee: &MirExpr, args: &[MirExpr], panicking: bool) -> InterpResult<()> {
        let Some((func, out)) = self.var_out.take() else { return Ok(()) };
        // the function called, and how many leading params are not the
        // call's arguments (a closure's captures)
        let lead = match &f {
            Value::MirFunction(g) if Rc::ptr_eq(g, &func) => 0,
            Value::MirClosure(c) if Rc::ptr_eq(&c.func, &func) => c.captures.len(),
            Value::BoundMethod(bm) if matches!(&bm.kind, BoundKind::MirFunc(g) if Rc::ptr_eq(g, &func)) => 1,
            _ => return Ok(()),
        };
        // the function value (a bound method holds its receiver) let go
        // first: the value a place loses is dropped there
        let bound = matches!(f, Value::BoundMethod(_));
        drop(f);
        for (i, v) in out {
            // a bound method's receiver: the place the call names it by
            let receiver = match (&callee.kind, lead, i) {
                (MirExprKind::Attr { value, .. }, 1, 0) if bound => Some(&**value),
                _ => None,
            };
            let Some(a) = receiver.or_else(|| i.checked_sub(lead).and_then(|j| args.get(j))) else { continue };
            if panicking && !matches!(a.kind, MirExprKind::Name(_)) {
                self.drop_held(vec![v]);
            } else if let MirExprKind::Index { value: p, index } = &a.kind {
                let at = if is_ptr(p) {
                    (self.eval_mir_expr(env, p)?, self.eval_mir_expr(env, index)?)
                } else {
                    (Value::None, Value::None)
                };
                match at {
                    // a pointer's element: the value it held goes (`p[i] = v`
                    // leaves it to the program, which cannot reach it here)
                    (Value::Ptr(p), Value::Int(i)) => {
                        let old = self.ptr_read(&p, i, true)?;
                        self.ptr_write(&p, i, v)?;
                        self.run_drop(old);
                    }
                    _ => self.assign_mir_place(env, a, v)?,
                }
            } else if matches!(a.kind, MirExprKind::Name(_) | MirExprKind::Attr { .. }) {
                self.assign_mir_place(env, a, v)?;
            }
        }
        Ok(())
    }

    /// A place a call may give a new value, its parts evaluated once: an
    /// element's container and index (`names`: an argument's, which the
    /// callee may give a new value; a receiver's, when evaluating the index
    /// calls something), and the call's result a field or an element is
    /// read from. Each part is bound in `held`, and the place naming them
    /// returned; None when the place is read as it is.
    fn hold_parts(&mut self, env: &Rc<Env>, held: &mut HeldParts, e: &MirExpr, names: bool) -> InterpResult<Option<MirExpr>> {
        let r = self.hold_parts_of(env, held, e, names);
        if r.is_err() {
            self.parts_done(std::mem::take(held));
        }
        r
    }

    fn hold_parts_of(&mut self, env: &Rc<Env>, held: &mut HeldParts, e: &MirExpr, names: bool) -> InterpResult<Option<MirExpr>> {
        fn calls(e: &MirExpr) -> bool {
            let mut found = false;
            e.walk(&mut |x| found |= matches!(x.kind, MirExprKind::Call { .. }));
            found
        }
        let kind = match &e.kind {
            MirExprKind::Attr { value, name } => match self.hold_base(env, held, value, names)? {
                Some(v) => MirExprKind::Attr { value: Box::new(v), name: name.clone() },
                None => return Ok(None),
            },
            MirExprKind::Index { value, index } if names || calls(index) => {
                let v = self.eval_mir_expr(env, value)?;
                let v = held.bind(env, value, v);
                let i = self.eval_mir_expr(env, index)?;
                MirExprKind::Index { value: Box::new(v), index: Box::new(held.bind(env, index, i)) }
            }
            MirExprKind::Index { value, index } => match self.hold_base(env, held, value, names)? {
                Some(v) => MirExprKind::Index { value: Box::new(v), index: index.clone() },
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok(Some(MirExpr { kind, ty: e.ty.clone(), span: e.span }))
    }

    /// `hold_parts` of what a field or an element is read from.
    fn hold_base(&mut self, env: &Rc<Env>, held: &mut HeldParts, e: &MirExpr, names: bool) -> InterpResult<Option<MirExpr>> {
        if matches!(e.kind, MirExprKind::Call { .. }) {
            let v = self.eval_mir_expr(env, e)?;
            return Ok(Some(held.bind(env, e, v)));
        }
        self.hold_parts_of(env, held, e, names)
    }

    /// Let the parts of a call's places go, the last evaluated first.
    fn parts_done(&mut self, held: HeldParts) {
        let Some(env) = held.env else { return };
        let mut parts = env.bindings_in_order();
        env.vars.borrow_mut().clear();
        while let Some((_, v)) = parts.pop() {
            self.done_with(v, None);
        }
    }

    /// Evaluate one of several values a call or a literal holds until it
    /// is complete (`held`, those evaluated before it): when it raises,
    /// the unwinding lets the held ones go first — a name moved into
    /// them is theirs alone, and goes then.
    fn eval_held(&mut self, env: &Rc<Env>, e: &MirExpr, held: &mut Vec<Value>) -> InterpResult<Value> {
        match self.eval_mir_expr(env, e) {
            Ok(v) => Ok(v),
            Err(s) => {
                self.drop_held(std::mem::take(held));
                Err(s)
            }
        }
    }

    /// Let the values of an unfinished call or literal go, the last
    /// evaluated first (each dropped if this was its last holder).
    fn drop_held(&mut self, held: Vec<Value>) {
        let mut held = held;
        // an error unwinding: a task handle let go is detached
        super::unwinding(true);
        while let Some(v) = held.pop() {
            if !matches!(v, Value::Ptr(_)) {
                self.run_drop(v);
            }
        }
        super::unwinding(false);
    }

    /// A runtime function returned (or failed): the receiver and the
    /// arguments it was lent, each dropped if nothing holds it any more
    /// (first to last, as the compiled modes release them after the
    /// call; last to first on a panic, as they unwind).
    fn args_done(&mut self, recv: Value, lent: Vec<Value>, r: &InterpResult<Value>) {
        let out = r.as_ref().ok();
        if r.is_err() {
            super::unwinding(true);
            for v in lent.into_iter().rev() {
                self.done_with(v, out);
            }
            self.done_with(recv, out);
            super::unwinding(false);
        } else {
            for v in lent {
                self.done_with(v, out);
            }
            self.done_with(recv, out);
        }
    }

    /// A temporary its consumer is done with: dropped when nothing else
    /// holds it (a place's value has its place; `out`, the consumer's
    /// result, may be a part of it). A pointer read out of it is not
    /// counted: the value then stays.
    fn done_with(&mut self, v: Value, out: Option<&Value>) {
        if !matches!(v, Value::Ptr(_)) && !matches!(out, Some(Value::Ptr(_))) {
            self.run_drop(v);
        }
    }

    // ----- expressions -----

    pub(crate) fn eval_mir_expr(&mut self, env: &Rc<Env>, expr: &MirExpr) -> InterpResult<Value> {
        match &expr.kind {
            MirExprKind::Int(i) => Ok(Value::Int(*i as i64)),
            MirExprKind::NumLit(k, bits) => Ok(if k.is_float() {
                Value::FloatN(*k, f64::from_bits(*bits as u64))
            } else {
                Value::IntN(*k, *bits)
            }),
            MirExprKind::Float(f) => Ok(Value::Float(*f)),
            MirExprKind::Bool(b) => Ok(Value::Bool(*b)),
            MirExprKind::None => Ok(Value::None),
            MirExprKind::Str(s) => Ok(Value::Str(Rc::new(s.clone()))),
            MirExprKind::Char(c) => Ok(Value::Char(*c)),
            MirExprKind::Name(name) => env.get(name),
            MirExprKind::List(elems) => {
                let mut out = Vec::new();
                for e in elems {
                    let v = self.eval_held(env, e, &mut out)?;
                    // homogeneous lists: all elements share one type
                    check_elem("list", out.first(), &v)?;
                    out.push(v);
                }
                Ok(Value::List(Rc::new(RefCell::new(out))))
            }
            MirExprKind::Tuple(elems) => {
                let mut out = Vec::new();
                for e in elems {
                    let v = self.eval_held(env, e, &mut out)?;
                    out.push(v);
                }
                Ok(Value::Tuple(Rc::new(out)))
            }
            MirExprKind::Dict(entries) => {
                let mut out = Vec::new();
                for (k, v) in entries {
                    let kv = self.eval_mir_expr(env, k);
                    let vv = kv.and_then(|kv| self.eval_mir_expr(env, v).map(|vv| (kv, vv)));
                    let (kv, vv) = match vv {
                        Ok(kv) => kv,
                        Err(e) => {
                            let held: Vec<Value> = std::mem::take(&mut out).into_iter().flat_map(|(k, v)| [k, v]).collect();
                            self.drop_held(held);
                            return Err(e);
                        }
                    };
                    // homogeneous dicts: key and value types are fixed
                    check_elem("dict", out.first().map(|(k, _)| k), &kv)?;
                    check_elem("dict", out.first().map(|(_, v)| v), &vv)?;
                    // a repeated key keeps its first place and takes the
                    // last value (Python's `{"a": 1, "a": 2}` is
                    // `{"a": 2}`); the repeat's key and the replaced
                    // value are dropped
                    match out.iter().position(|(k, _)| value_eq(k, &kv)) {
                        Some(i) => {
                            let old = std::mem::replace(&mut out[i].1, vv);
                            self.run_drop(kv);
                            self.run_drop(old);
                        }
                        None => out.push((kv, vv)),
                    }
                }
                Ok(Value::Dict(Rc::new(RefCell::new(out))))
            }
            MirExprKind::Set(elems) => {
                // the first of equal elements kept, the others dropped
                // where they stand (as `add` drops its argument)
                let mut out: Vec<Value> = Vec::new();
                for e in elems {
                    let v = self.eval_mir_expr(env, e)?;
                    // homogeneous sets: all elements share one type
                    check_elem("set", out.first(), &v)?;
                    if out.iter().any(|y| value_eq(y, &v)) {
                        self.run_drop(v);
                    } else {
                        out.push(v);
                    }
                }
                Ok(Value::Set(Rc::new(RefCell::new(out))))
            }
            MirExprKind::BinOp { op, l, r } => {
                let l = self.eval_mir_expr(env, l)?;
                let r = self.eval_mir_expr(env, r)?;
                self.eval_binop(*op, l, r)
            }
            MirExprKind::UnaryOp { op, e } => {
                let v = self.eval_mir_expr(env, e)?;
                match (op, &v) {
                    (UnOp::Neg, Value::Int(i)) => i
                        .checked_neg()
                        .map(Value::Int)
                        .ok_or_else(|| Signal::Panic(super::exception("RuntimeError", "integer overflow"))),
                    (UnOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
                    (UnOp::Neg, Value::IntN(k, b)) => k
                        .fit(-k.value(*b))
                        .map(|v| Value::IntN(*k, v))
                        .ok_or_else(|| Signal::Panic(super::exception("RuntimeError", "integer overflow"))),
                    (UnOp::Neg, Value::FloatN(k, f)) => Ok(Value::FloatN(*k, -f)),
                    (UnOp::Pos, Value::IntN(..) | Value::FloatN(..) | Value::Simd(_) | Value::Array(_)) => Ok(v.clone()),
                    (UnOp::Neg, Value::Array(a)) => super::array::neg(a),
                    // a simd negates lane by lane (integer lanes wrap)
                    (UnOp::Neg, Value::Simd(l)) => {
                        let l = l.clone();
                        let mut out = Vec::with_capacity(l.len());
                        for x in l.iter() {
                            let zero = match x {
                                Value::IntN(k, _) => Value::IntN(*k, 0),
                                Value::FloatN(k, _) => Value::FloatN(*k, 0.0),
                                Value::Float(_) => Value::Float(0.0),
                                _ => Value::Int(0),
                            };
                            out.push(if matches!(x, Value::Float(_) | Value::FloatN(..)) {
                                match x {
                                    Value::FloatN(k, f) => Value::FloatN(*k, -f),
                                    Value::Float(f) => Value::Float(-f),
                                    _ => unreachable!(),
                                }
                            } else {
                                self.simd_lane_op(BinOp::Sub, zero, x.clone())?
                            });
                        }
                        Ok(Value::Simd(std::rc::Rc::new(out)))
                    }
                    (UnOp::BitNot, Value::IntN(k, b)) => Ok(Value::IntN(*k, k.wrap(!k.value(*b)))),
                    (UnOp::Pos, Value::Int(i)) => Ok(Value::Int(*i)),
                    (UnOp::Pos, Value::Float(f)) => Ok(Value::Float(*f)),
                    (UnOp::BitNot, Value::Int(i)) => Ok(Value::Int(!i)),
                    // a user type's `Neg` / `BitNot` impl
                    (UnOp::Neg | UnOp::BitNot, Value::Class(_) | Value::Enum(_)) => {
                        let (trait_name, symbol) = if *op == UnOp::Neg { ("Neg", "-") } else { ("BitNot", "~") };
                        let key = (trait_name.to_string(), type_name(&v));
                        match self.mir_trait_impls.get(&key).and_then(|ms| ms.get(symbol)).cloned() {
                            Some(f) => self.call_mir_function(&f, vec![v]),
                            None => Err(type_error(format!("no operator `{}` for {}", symbol, type_name(&v)))),
                        }
                    }
                    _ => Err(type_error(format!("bad operand for unary operator: {}", type_name(&v)))),
                }
            }
            MirExprKind::BoolOp { op, values } => {
                let mut last = Value::Bool(*op == BoolOp::Or);
                for v in values {
                    let val = self.eval_mir_expr(env, v)?;
                    match op {
                        BoolOp::And => {
                            if !truthy(&val) {
                                return Ok(val);
                            }
                            last = val;
                        }
                        BoolOp::Or => {
                            if truthy(&val) {
                                return Ok(val);
                            }
                            last = val;
                        }
                    }
                }
                Ok(last)
            }
            MirExprKind::Not(e) => {
                let v = self.eval_mir_expr(env, e)?;
                Ok(Value::Bool(!truthy(&v)))
            }
            MirExprKind::Compare { ops, operands } => {
                // Python's chain: each operand evaluated once, left to
                // right, after the comparison before it held; the first
                // false comparison ends the chain, the operands to its
                // right unevaluated. An operand is let go after the last
                // comparison that uses it, or when an operand to its right
                // raises (as the compiled modes release them).
                let mut held = vec![self.eval_mir_expr(env, &operands[0])?];
                for (i, op) in ops.iter().enumerate() {
                    let right = self.eval_held(env, &operands[i + 1], &mut held)?;
                    let left = held.pop().expect("the left operand");
                    let r = self.eval_compare(*op, left.clone(), right.clone());
                    self.drop_held(vec![left]);
                    let r = match r {
                        Ok(r) => r,
                        Err(s) => {
                            self.drop_held(vec![right]);
                            return Err(s);
                        }
                    };
                    if !truthy(&r) {
                        self.drop_held(vec![right]);
                        return Ok(Value::Bool(false));
                    }
                    held.push(right);
                }
                self.drop_held(held);
                Ok(Value::Bool(true))
            }
            MirExprKind::TryExpr { .. } => unreachable!("the MIR lowers a try-expression to a try statement"),
            MirExprKind::Cond { test, body, orelse } => {
                if truthy(&self.eval_mir_expr(env, test)?) {
                    self.eval_mir_expr(env, body)
                } else {
                    self.eval_mir_expr(env, orelse)
                }
            }
            MirExprKind::Call { func, args, keywords } => {
                // `K.wrapping(x)`
                if let (MirExprKind::Name(n), [x]) = (&func.kind, args.as_slice()) {
                    if let Some(to) = crate::num::wrapping_target(n) {
                        let x = self.eval_mir_expr(env, x)?;
                        return super::builtins::wrapping_of(to, &x);
                    }
                }
                // the receiver's place, its parts evaluated once
                let mut held = HeldParts::default();
                let callee = match &func.kind {
                    MirExprKind::Attr { value, name } => self.hold_parts(env, &mut held, value, false)?.map(|v| MirExpr {
                        kind: MirExprKind::Attr { value: Box::new(v), name: name.clone() },
                        ty: func.ty.clone(),
                        span: func.span,
                    }),
                    _ => None,
                };
                let func = callee.as_ref().unwrap_or(func);
                let f = match self.eval_mir_expr(held.env.as_ref().unwrap_or(env), func) {
                    Ok(f) => f,
                    Err(e) => {
                        self.parts_done(held);
                        return Err(e);
                    }
                };
                let params = match &f {
                    Value::MirFunction(g) => Some(&g.def.params),
                    Value::MirClosure(c) => Some(&c.func.def.params),
                    Value::BoundMethod(bm) => match &bm.kind {
                        BoundKind::MirFunc(g) => Some(&g.def.params),
                        _ => None,
                    },
                    _ => None,
                };
                let gives_back = params.is_some_and(|ps| {
                    ps.iter().any(|p| matches!(&p.kind, ParamKind::SelfMut | ParamKind::Normal { ty: Some(crate::ast::TypeExpr::MutRef(_)), .. }))
                });
                if !gives_back {
                    self.parts_done(std::mem::take(&mut held));
                }
                // spawn_blocking(<expr>): the work's errors are captured
                // in the task (like `spawn`), not raised at the call site
                if let Value::Builtin(name, _) = &f {
                    if name == "spawn_blocking" && args.len() == 1 && keywords.is_empty() {
                        return self.spawn_capture(env, &args[0], true);
                    }
                    // spawn_local(fut): the handle knows the call's place
                    if name == "spawn_local" && args.len() == 1 && keywords.is_empty() {
                        let fut = self.eval_mir_expr(env, &args[0])?;
                        return self.aio_spawn_local(fut, Some(expr.span));
                    }
                    // `__zero()` at a known type: that type's zero (the
                    // compiled modes'); none where it is a type parameter
                    if name == "__zero" && args.is_empty() {
                        return Ok(zero_of(expr.ty.as_ref()));
                    }
                    // `null()` of the call's type (one nothing names has no
                    // elements to read)
                    if name == "null" && args.is_empty() && keywords.is_empty() {
                        return Ok(Value::Ptr(super::PtrVal::new(0, false, expr.ty.as_ref().and_then(super::ptr::PtrElem::of))));
                    }
                    // a `static_alloc` (codegen::static_regions)
                    if let Some((bytes, align, _)) = crate::codegen::static_region(expr) {
                        return self.ptr_static(expr.ty.as_ref(), bytes as usize, align as usize);
                    }
                    // `ptr_of(NAME)` (codegen::table_addresses)
                    if let (crate::codegen::TABLE_PTR, [crate::mir::MirExpr { kind: MirExprKind::Str(t), .. }]) = (name.as_str(), args.as_slice()) {
                        return self.ptr_table(expr.ty.as_ref(), t);
                    }
                    // a `@c_layout` class's field, a copy of one (src/c_layout.rs)
                    if let (crate::c_layout::PTR_FIELD | crate::c_layout::PTR_FIELD_PACKED | crate::c_layout::PTR_COPY, [p, i, n]) = (name.as_str(), args.as_slice()) {
                        let (p, i, n) = (self.eval_mir_expr(env, p)?, self.eval_mir_expr(env, i)?, self.eval_mir_expr(env, n)?);
                        return match (&p, &i, &n) {
                            (Value::Ptr(p), Value::Int(i), Value::Int(offset)) => self.ptr_field(expr.ty.as_ref(), p, *i, *offset),
                            (Value::Ptr(to), Value::Ptr(from), Value::Int(n)) => {
                                self.ptr_copy(to, from, *n as usize);
                                Ok(Value::None)
                            }
                            _ => Err(type_error("a field's access through a value that is no pointer".to_string())),
                        };
                    }
                    // std.ptr: the pointer's elements are the call's type's
                    if (name == "alloc" || name == "ptr_at") && args.len() == 1 {
                        let n = self.eval_mir_expr(env, &args[0])?;
                        return match (name.as_str(), &n) {
                            ("alloc", _) => self.ptr_alloc(expr.ty.as_ref(), &n),
                            (_, Value::Int(a) | Value::IntN(_, a)) => self.ptr_new(expr.ty.as_ref(), *a as usize),
                            _ => Err(type_error("ptr_at: expected an int address".to_string())),
                        };
                    }
                }
                // `print` takes its arguments one by one: each evaluated,
                // its text made, let go
                let printed = matches!(&f, Value::Builtin(n, _) if n == "print" || n == "eprint");
                let mut argv = Vec::new();
                let mut places: Vec<Option<MirExpr>> = Vec::new();
                for a in args {
                    let place = if gives_back {
                        match self.hold_parts(env, &mut held, a, true) {
                            Ok(p) => p,
                            Err(s) => {
                                self.drop_held(std::mem::take(&mut argv));
                                self.drop_held(vec![f]);
                                self.parts_done(held);
                                return Err(s);
                            }
                        }
                    } else {
                        None
                    };
                    let v = match &place {
                        Some(p) => self.eval_held(held.env.as_ref().unwrap_or(env), p, &mut argv),
                        None => self.eval_held(env, a, &mut argv),
                    };
                    places.push(place);
                    let mut v = match v {
                        Ok(v) => v,
                        Err(s) => {
                            // the function value goes last: a temporary
                            // receiver, held by the bound method made for
                            // the call
                            self.drop_held(vec![f]);
                            self.parts_done(held);
                            return Err(s);
                        }
                    };
                    if printed {
                        let text = self.display_value(&v);
                        self.done_with(v, None);
                        v = Value::Str(Rc::new(text?));
                    }
                    argv.push(v);
                }
                // the keywords' values held with the arguments while the
                // later ones evaluate: a raise lets them all go
                let n_pos = argv.len();
                for (_, v) in keywords {
                    let v = self.eval_held(env, v, &mut argv)?;
                    argv.push(v);
                }
                let kwargs: Vec<(String, Value)> = keywords.iter().map(|(n, _)| n.clone()).zip(argv.split_off(n_pos)).collect();
                self.var_out = None;
                // the bound method made for the call lets its receiver go:
                // the method holds alone one moved into it (`own self`) or
                // a temporary, and its scope's end drops it
                let mut f = f;
                let moved_recv = matches!(&func.kind, MirExprKind::Attr { value, .. } if matches!(value.kind, MirExprKind::Move { .. }));
                let alone = match &f {
                    Value::BoundMethod(bm) => (moved_recv || kwargs.is_empty()) && Rc::strong_count(bm) == 1 && Rc::weak_count(bm) == 0,
                    _ => false,
                };
                let r = match &mut f {
                    Value::BoundMethod(bm) if alone => {
                        let bm = Rc::get_mut(bm).unwrap();
                        let recv = std::mem::replace(&mut bm.receiver, Value::None);
                        match &bm.kind {
                            BoundKind::MirFunc(g) => {
                                let g = g.clone();
                                let mut all = vec![recv];
                                all.extend(argv);
                                self.call_mir_function(&g, all)
                            }
                            BoundKind::Native(m) => {
                                let m = *m;
                                if moved_recv {
                                    m(self, recv, argv)
                                } else {
                                    // the runtime's method borrows its
                                    // receiver and its arguments: what it
                                    // did not keep goes after it
                                    let lent = argv.clone();
                                    let r = m(self, recv.clone(), argv);
                                    self.args_done(recv, lent, &r);
                                    r
                                }
                            }
                        }
                    }
                    // (what a constructor took is held by its value)
                    Value::MirFunction(_) | Value::MirClosure(_) | Value::BoundMethod(_) => self.call_value(f.clone(), argv, kwargs),
                    _ => {
                        let lent = argv.clone();
                        let r = self.call_value(f.clone(), argv, kwargs);
                        self.args_done(Value::None, lent, &r);
                        r
                    }
                };
                // a raise leaves the callee's writes made so far, as a
                // place written in place does
                let panicking = matches!(r, Err(Signal::Panic(_)));
                let wb = match held.env.clone() {
                    Some(env) => {
                        let args: Vec<MirExpr> = places.into_iter().zip(args).map(|(p, a)| p.unwrap_or_else(|| a.clone())).collect();
                        self.write_back_var_params(&env, f, func, &args, panicking)
                    }
                    None => self.write_back_var_params(env, f, func, args, panicking),
                };
                self.parts_done(held);
                match r {
                    Ok(v) => {
                        // a task handle the call let go unended (in a
                        // temporary argument): the panic, as the compiled
                        // modes' release after the call
                        if super::drop_pending() {
                            if let Some(p) = super::take_drop_panic() {
                                return Err(p);
                            }
                        }
                        wb.map(|_| v)
                    }
                    Err(e) => Err(e),
                }
            }
            MirExprKind::Attr { value, name } => {
                let v = self.eval_mir_expr(env, value)?;
                let attr = self.eval_attr(v.clone(), name)?;
                self.done_with(v, Some(&attr));
                // a `var self` method requires a mutable (`var`) receiver
                // binding (spec/ownership.md)
                if let (Some(n), Value::BoundMethod(bm)) = (hir_root_name(value), &attr) {
                    let mutating = match &bm.kind {
                        // a channel and an atomic synchronize themselves:
                        // their methods take a shared receiver
                        // a File's and a GzFile's take the receivers the
                        // compiled modes' classes give them (runtime/std/fs.pat,
                        // gz.pat): only the iteration steps mutate
                        BoundKind::Native(_) => match &bm.receiver {
                            Value::Native(n) => match n.as_ref() {
                                NativeVal::Chan(_) | NativeVal::Atomic(_) => false,
                                NativeVal::File(_) => name == "next",
                                NativeVal::Gz(_) => name == "next" || name == "skip_line",
                                // a socket's: runtime/std/net.pat (`close`
                                // is a shared call to the checker)
                                NativeVal::Socket(..) => name == "set_timeout",
                                _ => is_mutating_method(name),
                            },
                            _ => is_mutating_method(name),
                        },
                        BoundKind::MirFunc(f) => crate::ast::receiver_kind(&f.def.params) == crate::ast::ReceiverKind::Mut,
                    };
                    if mutating && env.can_mutate_through(n) == Some(false) {
                        return Err(Signal::Panic(exception(
                            "TypeError",
                            &format!(
                                "cannot call mutating method `{}` on immutable binding `{}`",
                                name, n
                            ),
                        )));
                    }
                }
                Ok(attr)
            }
            MirExprKind::Index { value, index } => {
                let v = self.eval_mir_expr(env, value)?;
                let i = self.eval_mir_expr(env, index)?;
                if let (Value::Ptr(p), Value::Int(i)) = (&v, &i) {
                    return self.ptr_read(p, *i, false);
                }
                let r = self.index_get(v.clone(), i);
                self.args_done(v, Vec::new(), &r);
                r
            }
            MirExprKind::Slice { value, lower: lo_expr, upper: hi_expr } => {
                let v = self.eval_mir_expr(env, value)?;
                let lo = match lo_expr {
                    Some(e) => Some(self.eval_mir_expr(env, e)?),
                    None => None,
                };
                let hi = match hi_expr {
                    Some(e) => Some(self.eval_mir_expr(env, e)?),
                    None => None,
                };
                self.slice_get(v, lo, hi)
            }
            MirExprKind::Move { name } => env.take(name),
            MirExprKind::Propagate { expr: e } => {
                let v = self.eval_mir_expr(env, e)?;
                match v {
                    Value::Enum(e) if e.enum_name == "Result" && e.variant == "Ok" => {
                        Ok(e.payload.first().cloned().unwrap_or(Value::None))
                    }
                    Value::Enum(e) if e.enum_name == "Result" && e.variant == "Err" => {
                        Err(Signal::Raise(e.payload.first().cloned().unwrap_or(Value::None)))
                    }
                    other => Err(type_error(format!("`?` on non-Result value of type {}", type_name(&other)))),
                }
            }
            // match desugaring: enum variant check / payload element
            MirExprKind::EnumCheck { value, variant } => {
                let v = self.eval_mir_expr(env, value)?;
                match v {
                    Value::Enum(e) => Ok(Value::Bool(e.variant == *variant)),
                    _ => Ok(Value::Bool(false)),
                }
            }
            MirExprKind::EnumPayload { value, index, .. } => {
                let v = self.eval_mir_expr(env, value)?;
                match v {
                    Value::Enum(e) => Ok(e.payload.get(*index).cloned().unwrap_or(Value::None)),
                    _ => Ok(Value::None),
                }
            }
            // try/except desugaring: is the raised error of this type?
            MirExprKind::ErrorIs { value, type_name: tn } => {
                let v = self.eval_mir_expr(env, value)?;
                Ok(Value::Bool(type_name(&v) == *tn))
            }
            MirExprKind::Display { expr } => {
                let v = self.eval_mir_expr(env, expr)?;
                let text = self.display_value(&v);
                self.done_with(v, None);
                Ok(Value::Str(Rc::new(text?)))
            }
            // lambda lifting: create a closure over the lifted function
            // with the captured values (a shared-borrow snapshot taken
            // at creation)
            MirExprKind::ClosureNew { func, captures, move_ } => {
                let fv = match env.get(func) {
                    Ok(Value::MirFunction(f)) => f,
                    Ok(other) => {
                        return Err(type_error(format!(
                            "`{}` is not a function ({})",
                            func,
                            type_name(&other)
                        )))
                    }
                    Err(sig) => return Err(sig),
                };
                let mut caps = Vec::new();
                for c in captures {
                    // a `move lambda` takes the captured values out of
                    // their bindings (a later use is a use of a moved
                    // value, rejected by the checker)
                    caps.push(if *move_ { env.take(c)? } else { env.get(c)? });
                }
                Ok(Value::MirClosure(Rc::new(MirClosureVal { func: fv, captures: caps })))
            }
            // rejected by the MIR lowering; defensive errors
            MirExprKind::Unlowered => Err(type_error("MIR: unlowered block expression".to_string())),
            MirExprKind::Lambda { .. } => Err(type_error("MIR: lambda is not supported".to_string())),
            MirExprKind::Await { expr } => {
                let v = self.eval_mir_expr(env, expr)?;
                self.await_value(v)
            }
            MirExprKind::Spawn { expr } => self.spawn_capture(env, expr, false),
        }
    }

    fn assign_mir_place(&mut self, env: &Rc<Env>, target: &MirExpr, value: Value) -> InterpResult<()> {
        match &target.kind {
            // the value replaced is dropped, as the compiled modes do
            MirExprKind::Name(name) => {
                if let Some(old) = env.assign_replacing(name, value)? {
                    self.run_drop(old);
                }
                Ok(())
            }
            MirExprKind::Attr { value: recv, name } => {
                // `x.field = ...` mutates x: the receiver must be a
                // mutable (`var`) binding (spec/ownership.md)
                if let Some(n) = hir_root_name(recv) {
                    if env.can_mutate_through(n) == Some(false) {
                        return Err(Signal::Panic(exception(
                            "TypeError",
                            &format!("cannot assign to field of immutable binding `{}`", n),
                        )));
                    }
                }
                let r = self.eval_mir_expr(env, recv)?;
                let r = sync_deref(&r).unwrap_or(r);
                match r {
                    Value::Class(s) => {
                        let held = value.clone();
                        let old = s.fields.borrow_mut().insert(name.clone(), value);
                        if let Some(old) = old {
                            self.run_drop(old);
                        }
                        // the receiver and the new value are held here for the
                        // store, as the compiled modes hold them: when the old
                        // value's drop emptied what held the receiver, this was
                        // its last holder (it goes first, then the value)
                        self.run_drop(Value::Class(s));
                        self.run_drop(held);
                        Ok(())
                    }
                    other => Err(type_error(format!("cannot set field on {}", type_name(&other)))),
                }
            }
            MirExprKind::Index { value: container, index } => {
                // `l[i] = ...` / `d[k] = ...` mutate the container
                if let Some(n) = hir_root_name(target) {
                    if env.can_mutate_through(n) == Some(false) {
                        return Err(Signal::Panic(exception(
                            "TypeError",
                            &format!("cannot index-assign to immutable binding `{}`", n),
                        )));
                    }
                }
                let c = self.eval_mir_expr(env, container)?;
                let c = sync_deref(&c).unwrap_or(c);
                let i = self.eval_mir_expr(env, index)?;
                match (c, i) {
                    (Value::Ptr(p), Value::Int(i)) => self.ptr_write(&p, i, value),
                    (Value::Array(a), key) => super::array::index_set(&a, &key, value),
                    (Value::List(l), Value::Int(n)) => {
                        let held = value.clone();
                        let old = {
                            let mut l = l.borrow_mut();
                            let idx = if n < 0 { l.len() as i64 + n } else { n };
                            if idx < 0 || idx >= l.len() as i64 {
                                return Err(Signal::Panic(exception("IndexError", "list index out of bounds")));
                            }
                            // homogeneous lists: the value must match the element type
                            check_elem("list", l.first(), &value)?;
                            std::mem::replace(&mut l[idx as usize], value)
                        };
                        // the value replaced is dropped, as the compiled modes do
                        self.run_drop(old);
                        // the list and the new value, held here for the store, go
                        // with their last holder (see the field store above)
                        self.run_drop(Value::List(l));
                        self.run_drop(held);
                        Ok(())
                    }
                    (Value::Dict(d), key) => {
                        let held = value.clone();
                        let old = {
                            let mut d = d.borrow_mut();
                            // homogeneous dicts: key and value types are fixed
                            check_elem("dict", d.first().map(|(k, _)| k), &key)?;
                            check_elem("dict", d.first().map(|(_, v)| v), &value)?;
                            if let Some(entry) = d.iter_mut().find(|(k, _)| value_eq(k, &key)) {
                                Some(std::mem::replace(&mut entry.1, value))
                            } else {
                                d.push((key, value));
                                None
                            }
                        };
                        if let Some(old) = old {
                            self.run_drop(old);
                        }
                        self.run_drop(Value::Dict(d));
                        self.run_drop(held);
                        Ok(())
                    }
                    (other, _) => Err(type_error(format!("cannot index-assign {}", type_name(&other)))),
                }
            }
            _ => Err(type_error("invalid assignment target".to_string())),
        }
    }
}

/// Is this expression a raw pointer (`ptr[T]`, `own ptr[T]`)?
fn is_ptr(e: &MirExpr) -> bool {
    matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::Ptr(_)))
}

/// The zero of a type: 0 of a number, false, "", an empty container;
/// none for a type not known here.
fn zero_of(t: Option<&crate::check::Type>) -> Value {
    use crate::check::Type;
    match t.map(crate::codegen::strip_qual) {
        Some(Type::Int) => Value::Int(0),
        Some(Type::Float) => Value::Float(0.0),
        Some(Type::Bool) => Value::Bool(false),
        Some(Type::Str) => Value::Str(Rc::new(String::new())),
        Some(Type::Num(n)) if n.is_float() => Value::FloatN(*n, 0.0),
        Some(Type::Num(n)) => Value::IntN(*n, 0),
        _ => Value::None,
    }
}

/// The names the pure-pat std modules declare, read once.
fn pat_std_names() -> &'static std::collections::HashSet<String> {
    static NAMES: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| crate::codegen::std_module_names().into_iter().collect())
}

impl Interp {
    /// `for <targets> in it: <body>`: an iterator's `next()` each pass
    /// until None, any other iterable's items.
    fn run_for(&mut self, env: &Rc<Env>, targets: &[String], mutable: bool, it: Value, body: &crate::mir::MirBlock) -> InterpResult<()> {
        // an iterator (a value with `next()`: a class's, a file's):
        // one `next()` a pass, until None
        if let Some(next) = self.iterator_next(&it) {
            loop {
                let item = match self.call_value(next.clone(), vec![], vec![])? {
                    Value::Enum(e) if e.variant == "Some" => e.payload.first().cloned().unwrap_or(Value::None),
                    _ => break,
                };
                let env2 = env.child();
                self.bind_targets(&env2, targets, item, mutable)?;
                match self.exec_mir_block(&env2, body) {
                    Ok(()) => {}
                    Err(Signal::Break) => break,
                    Err(Signal::Continue) => continue,
                    Err(e) => return Err(e),
                }
            }
            return Ok(());
        }
        // a range: its values one by one, never all at once (`for x in
        // range(10**18): break` allocates nothing)
        if let Value::Range(a, b, c) = it {
            let mut i: i128 = 0;
            let n = super::range_count(a, b, c);
            while i < n {
                let env2 = env.child();
                self.bind_targets(&env2, targets, Value::Int(super::range_value(a, c, i)), mutable)?;
                i += 1;
                match self.exec_mir_block(&env2, body) {
                    Ok(()) => {}
                    Err(Signal::Break) => break,
                    Err(Signal::Continue) => continue,
                    Err(e) => return Err(e),
                }
            }
            return Ok(());
        }
        let items = self.iterate(it)?;
        for item in items {
            let env2 = env.child();
            self.bind_targets(&env2, targets, item, mutable)?;
            match self.exec_mir_block(&env2, body) {
                Ok(()) => {}
                Err(Signal::Break) => break,
                Err(Signal::Continue) => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
