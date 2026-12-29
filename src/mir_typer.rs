//! The conversion of the lowered MIR to typed MIR (docs/design/
//! typed-mir.md): each HIR expression becomes a `MirExpr` with its
//! type. The checker's table types what the program wrote; a node the
//! MIR built itself (a temporary, a payload read, a rebuilt call) is
//! typed here, from its structure and from the bindings in scope.

use crate::check::{ExprTypes, Type};
use crate::hir::{HirExpr, HirExprKind};
use crate::mir::{MirBlock, MirClass, MirEnum, MirFunc, MirHandler, MirModule, MirStmt, MirStmtKind, TypeEnv, TypeInstances};
use crate::mir_expr::{MirExpr, MirExprKind};
use std::collections::HashMap;

pub struct Typer<'a> {
    types: Option<&'a ExprTypes>,
    /// the bindings in scope, innermost last; the module's at the bottom
    /// the names bound in each scope, innermost last, with their types
    /// (None: a binding of a type not known here, which still shadows an
    /// outer name of the same spelling)
    scopes: Vec<HashMap<String, Option<Type>>>,
    /// the functions the MIR lifted (`__lambda<n>`: a lambda, or a
    /// comprehension evaluated on the spot): their types, from their
    /// bodies' returns
    lifted: HashMap<String, Type>,
    /// the class (or enum) whose methods are being converted
    owner: Option<String>,
    /// the types the checker gave each name somewhere in the function
    /// being converted: a temporary bound to a value the checker could
    /// not type (its table key shared with another node) takes its uses'
    hints: HashMap<String, Type>,
    /// the module's type instances, and the type arguments of the one
    /// being converted (the checker typed its generic body once)
    insts: &'a TypeInstances,
    env: TypeEnv,
    /// the temporaries the MIR bound before their value, at their
    /// checked types (src/mir.rs, a try-expression's)
    temps: Option<&'a HashMap<String, Type>>,
}

/// The element a `for` over a value of this type binds.
pub fn elem_type(t: &Type) -> Option<Type> {
    Some(match t {
        Type::List(x) | Type::Set(x) | Type::Simd(x, _) => (**x).clone(),
        Type::Dict(k, _) => (**k).clone(),
        Type::Str => Type::Char,
        Type::Class(n, _) if n == "range" => Type::Int,
        Type::Class(n, args) if n == "Iterable" => args.first()?.clone(),
        Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => return elem_type(x),
        _ => return None,
    })
}

impl<'a> Typer<'a> {
    pub fn new(types: Option<&'a ExprTypes>, insts: &'a TypeInstances) -> Typer<'a> {
        Typer { types, scopes: vec![HashMap::new()], lifted: HashMap::new(), owner: None, hints: HashMap::new(), insts, env: TypeEnv::new(), temps: None }
    }

    /// The temporaries' types (`temps`).
    pub fn with_temps(mut self, temps: &'a HashMap<String, Type>) -> Typer<'a> {
        self.temps = Some(temps);
        self
    }

    /// A type the checker gave the generic body, in the instance.
    fn sub(&self, t: Type) -> Type {
        if self.env.is_empty() {
            t
        } else {
            subst(&t, &self.env)
        }
    }

    fn bind(&mut self, name: &str, t: Option<Type>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), t);
        }
    }

    /// A name's type: the innermost binding's (an unknown one is
    /// unknown, not an outer name's), else a lifted function's, else the
    /// module-level name's.
    fn lookup(&self, name: &str) -> Option<Type> {
        if let Some(t) = self.scopes.iter().rev().find_map(|s| s.get(name)) {
            return t.clone();
        }
        self.lifted.get(name).or_else(|| self.types.and_then(|t| t.name_type(name))).cloned()
    }

    pub fn module(&mut self, m: MirModule<HirExpr>) -> MirModule {
        // the module's bindings are visible in every function
        for s in &m.stmts {
            if let MirStmtKind::Let { name, value, .. } = &s.kind {
                let widened = self.types.is_some_and(|t| t.is_widened(value));
                let t = if widened { Some(Type::Float) } else { self.types.and_then(|t| t.get(value)).cloned() };
                // (one not known here: the checker's type of the name)
                if t.is_some() {
                    self.bind(name, t);
                }
            }
        }
        self.hints = self.name_hints(&m.stmts);
        // the lifted functions first: their uses (closures, calls) come
        // before them in the module
        let mut out: Vec<Option<MirStmt>> = m.stmts.iter().map(|_| None).collect();
        // a lifted parameter default carries its type: `() -> P`
        for s in &m.stmts {
            if let MirStmtKind::FuncDef(f) = &s.kind {
                if f.name.starts_with("__default_") {
                    if let Some(t) = &f.sig {
                        self.lifted.insert(f.name.clone(), t.clone());
                    }
                }
            }
        }
        for (i, s) in m.stmts.iter().enumerate() {
            if let MirStmtKind::FuncDef(f) = &s.kind {
                if f.name.starts_with("__lambda") {
                    let typed = self.stmt(s);
                    if let MirStmtKind::FuncDef(tf) = &typed.kind {
                        if let Some(t) = lifted_type(tf) {
                            self.lifted.insert(f.name.clone(), t);
                        }
                    }
                    out[i] = Some(typed);
                }
            }
        }
        let stmts = m.stmts.iter().zip(out).map(|(s, done)| done.unwrap_or_else(|| self.stmt(s))).collect();
        MirModule { doc: m.doc.clone(), stmts, kernels: Default::default(), tables: Default::default() }
    }

    fn block(&mut self, b: &MirBlock<HirExpr>) -> MirBlock {
        self.scopes.push(HashMap::new());
        let stmts = b.stmts.iter().map(|s| self.stmt(s)).collect();
        self.scopes.pop();
        MirBlock { stmts, drops: b.drops.clone() }
    }

    fn func(&mut self, f: &MirFunc<HirExpr>) -> MirFunc {
        // the parameters' types: the checker's signature (a method's
        // after its receiver, which is the owner's type); an instance's
        // is its generic function's, at its type arguments
        let class_inst = self.owner.as_ref().and_then(|o| self.insts.classes.get(o));
        let mut env = class_inst.map(|(_, _, e)| e.clone()).unwrap_or_default();
        let key = match (&self.owner, class_inst) {
            // a generic class instance's method instance (`Box[int].m__str`)
            (Some(o), Some(_)) if self.insts.fns.contains_key(&format!("{}.{}", o, f.name)) => {
                let (generic, e) = self.insts.fns[&format!("{}.{}", o, f.name)].clone();
                env.extend(e);
                generic
            }
            (Some(_), Some((base, _, _))) => format!("{}.{}", base, f.name),
            // a method's instance at its type arguments (`Reg.add__int`):
            // the method's signature, under them
            (Some(o), None) if self.insts.fns.contains_key(&format!("{}.{}", o, f.name)) => {
                let (generic, e) = self.insts.fns[&format!("{}.{}", o, f.name)].clone();
                env.extend(e);
                generic
            }
            (Some(o), None) => format!("{}.{}", o, f.name),
            (None, _) => match self.insts.fns.get(&f.name) {
                Some((generic, e)) => {
                    env.extend(e.clone());
                    generic.clone()
                }
                None => f.name.clone(),
            },
        };
        let saved_env = std::mem::replace(&mut self.env, env);
        // (a lifted lambda carries its own, from its checked type)
        let sig = self.types.and_then(|t| t.generic_sig(&key).or_else(|| t.name_type(&key))).cloned().map(|t| self.sub(t)).or_else(|| f.sig.clone());
        let hints = self.name_hints(&f.body.stmts);
        let saved_hints = std::mem::replace(&mut self.hints, hints);
        self.scopes.push(HashMap::new());
        let mut normal = 0;
        for p in &f.params {
            match &p.kind {
                crate::ast::ParamKind::Normal { name, .. } => {
                    let t = match &sig {
                        Some(Type::Function(ps, _)) => ps.get(normal).cloned(),
                        _ => None,
                    };
                    self.bind(name, t);
                    normal += 1;
                }
                _ => {
                    let t = match class_inst {
                        Some((base, args, _)) => Some(Type::Class(base.clone(), args.clone())),
                        None => self.owner.as_ref().map(|o| self.lookup(o).filter(|t| !matches!(t, Type::Type)).unwrap_or(Type::Class(o.clone(), vec![]))),
                    };
                    self.bind("self", t);
                }
            }
        }
        let out = MirFunc {
            name: f.name.clone(),
            type_params: f.type_params.clone(),
            params: f.params.clone(),
            ret: f.ret.clone(),
            throws: f.throws.clone(),
            doc: f.doc.clone(),
            body: self.block(&f.body),
            is_async: f.is_async,
            is_export: f.is_export,
            decorators: f.decorators.clone(),
            sig: sig.clone().or_else(|| self.lifted.get(&f.name).cloned()),
        };
        self.scopes.pop();
        self.hints = saved_hints;
        self.env = saved_env;
        out
    }

    /// The checker's types of the names a body uses.
    fn name_hints(&self, stmts: &[MirStmt<HirExpr>]) -> HashMap<String, Type> {
        let mut out = HashMap::new();
        let Some(types) = self.types else { return out };
        let mut note = |e: &HirExpr| {
            crate::hir::walk_expr(e, &mut |x| {
                if let HirExprKind::Name(n) = &x.kind {
                    if let Some(t) = types.get(x) {
                        out.entry(n.clone()).or_insert_with(|| self.sub(t.clone()));
                    }
                }
            })
        };
        visit_exprs(stmts, &mut note);
        out
    }

    fn stmt(&mut self, s: &MirStmt<HirExpr>) -> MirStmt {
        use MirStmtKind as K;
        let kind = match &s.kind {
            K::Let { mutable, name, value } => {
                let mut value = self.expr(value);
                if let Some(t) = self.temps.and_then(|m| m.get(name)) {
                    value.ty = Some(t.clone());
                }
                if value.ty.is_none() {
                    value.ty = self.hints.get(name).cloned();
                }
                // a match expression's `__zero()` (src/hir.rs): its callee at
                // the call's type, not the intrinsic's own parameter
                if let (crate::mir_expr::MirExprKind::Call { func, .. }, Some(t)) = (&mut value.kind, value.ty.clone()) {
                    if matches!(&func.kind, crate::mir_expr::MirExprKind::Name(n) if n == "__zero") {
                        func.ty = Some(Type::Function(vec![], Box::new(t)));
                    }
                }
                self.bind(name, value.ty.clone());
                K::Let { mutable: *mutable, name: name.clone(), value }
            }
            K::LetUnwrap { mutable, name, value } => {
                let value = self.expr(value);
                let t = match &value.ty {
                    Some(Type::Result(ok, _)) => Some((**ok).clone()),
                    _ => None,
                };
                self.bind(name, t);
                K::LetUnwrap { mutable: *mutable, name: name.clone(), value }
            }
            K::CloseAtEnd { name, end } => {
                let mut end = self.expr(end);
                let file = self.lookup(name).unwrap_or(Type::Any);
                end.ty = Some(Type::Function(vec![file], Box::new(Type::None)));
                K::CloseAtEnd { name: name.clone(), end }
            }
            K::BorrowRef { mutable, from, to } => {
                let t = self.lookup(from);
                self.bind(to, t);
                K::BorrowRef { mutable: *mutable, from: from.clone(), to: to.clone() }
            }
            K::Move { mutable, from, to } => {
                let t = self.lookup(from);
                self.bind(to, t);
                K::Move { mutable: *mutable, from: from.clone(), to: to.clone() }
            }
            K::Assign { target, value } => K::Assign { target: self.expr(target), value: self.expr(value) },
            K::AugAssign { target, op, value } => K::AugAssign { target: self.expr(target), op: *op, value: self.expr(value) },
            K::Del { name } => K::Del { name: name.clone() },
            K::Assert { test, msg } => K::Assert { test: self.expr(test), msg: msg.as_ref().map(|m| self.expr(m)) },
            K::Return { value } => K::Return { value: value.as_ref().map(|v| self.expr(v)) },
            K::Raise { value } => K::Raise { value: self.expr(value) },
            K::Panic { msg } => K::Panic { msg: msg.as_ref().map(|m| self.expr(m)) },
            K::Break => K::Break,
            K::Continue => K::Continue,
            K::Pass => K::Pass,
            K::Import { path, alias } => K::Import { path: path.clone(), alias: alias.clone() },
            K::ImportFrom { path, names } => K::ImportFrom { path: path.clone(), names: names.clone() },
            K::Expr { expr } => K::Expr { expr: self.expr(expr) },
            K::FuncDef(f) => K::FuncDef(self.func(f)),
            K::ClassDef(c) => {
                let saved = self.owner.replace(c.def.name.clone());
                let methods = c.methods.iter().map(|m| self.stmt(m)).collect();
                self.owner = saved;
                K::ClassDef(MirClass { def: c.def.clone(), methods })
            }
            K::EnumDef(e) => {
                let saved = self.owner.replace(e.def.name.clone());
                let methods = e.methods.iter().map(|m| self.stmt(m)).collect();
                self.owner = saved;
                K::EnumDef(MirEnum { def: e.def.clone(), methods })
            }
            K::TraitDef(t) => K::TraitDef(t.clone()),
            K::OperatorDef { op, params, ret, throws, doc, body, decorators } => K::OperatorDef {
                op: op.clone(),
                params: params.clone(),
                ret: ret.clone(),
                throws: throws.clone(),
                doc: doc.clone(),
                body: self.block(body),
                decorators: decorators.clone(),
            },
            K::If { cond, body, elifs, orelse } => K::If {
                cond: self.expr(cond),
                body: self.block(body),
                elifs: elifs.iter().map(|(c, b)| (self.expr(c), self.block(b))).collect(),
                orelse: orelse.as_ref().map(|b| self.block(b)),
            },
            K::While { cond, body } => K::While { cond: self.expr(cond), body: self.block(body) },
            K::For { targets, mutable, iter, body } => {
                let iter = self.expr(iter);
                let elem = iter.ty.as_ref().and_then(elem_type);
                self.scopes.push(HashMap::new());
                match (targets.as_slice(), &elem) {
                    ([t], _) => self.bind(t, elem.clone()),
                    (ts, Some(Type::Tuple(parts))) if ts.len() == parts.len() => {
                        for (t, p) in ts.iter().zip(parts.iter()) {
                            self.bind(t, Some(p.clone()));
                        }
                    }
                    _ => {}
                }
                let body = self.block(body);
                self.scopes.pop();
                K::For { targets: targets.clone(), mutable: *mutable, iter, body }
            }
            K::Try { body, handlers, orelse, finally } => K::Try {
                body: self.block(body),
                handlers: handlers
                    .iter()
                    .map(|h| MirHandler { ty: h.ty.clone(), name: h.name.clone(), body: self.block(&h.body) })
                    .collect(),
                orelse: orelse.as_ref().map(|b| self.block(b)),
                finally: finally.as_ref().map(|b| self.block(b)),
            },
            K::Block { block } => K::Block { block: self.block(block) },
            K::Extern { abi, fns } => K::Extern { abi: abi.clone(), fns: fns.clone() },
            K::Unsafe { body } => K::Unsafe { body: self.block(body) },
        };
        MirStmt { kind, span: s.span }
    }

    /// A typed expression: the checker's type where the program wrote
    /// it, else from the node's structure and the bindings in scope.
    pub fn expr(&mut self, e: &HirExpr) -> MirExpr {
        // `V.default()` of a builtin type argument (src/mir.rs): its value
        if let HirExprKind::Call { func, args, .. } = &e.kind {
            if args.is_empty() && matches!(&func.kind, HirExprKind::Name(n) if n == "__default_of") {
                let t = self.types.and_then(|t| t.get(e)).cloned().map(|t| self.sub(t)).unwrap_or(Type::Any);
                return default_value(&t, e.span);
            }
        }
        let mut out = MirExpr::from_hir_shallow(e, &mut |c| self.expr(c));
        out.ty = self.types.and_then(|t| t.get(e)).cloned().or_else(|| self.infer(&out)).map(|t| self.sub(t));
        // a branch that does not end: of the expression's type
        if let MirExprKind::Cond { body, orelse, .. } = &mut out.kind {
            for b in [body, orelse] {
                if let MirExprKind::Call { func, args, .. } = &mut b.kind {
                    if matches!(&func.kind, MirExprKind::Name(n) if n == crate::mir::NEVER_FN) {
                        let t = out.ty.clone().unwrap_or(Type::Any);
                        func.ty = Some(Type::Function(args.iter().map(|_| Type::None).collect(), Box::new(t.clone())));
                        b.ty = Some(t);
                    }
                }
            }
        }
        // a callee naming a constructor (`list()` of a comprehension's
        // desugaring) is the type, whatever entry its span key shares
        if let MirExprKind::Call { func, .. } = &mut out.kind {
            if let MirExprKind::Name(n) = &func.kind {
                let local = self.scopes.iter().skip(1).any(|s| s.contains_key(n));
                if !local && matches!(self.types.and_then(|t| t.name_type(n)), Some(Type::Type)) {
                    func.ty = Some(Type::Type);
                }
            }
        }
        // a callee the checker did not type (a rewritten call's
        // `__ndarray1`, a value-parameter instance `count__3`) has the
        // function type of this call
        if let (MirExprKind::Call { func, args, .. }, Some(ret)) = (&mut out.kind, &out.ty) {
            if func.ty.is_none() {
                let ps = args.iter().map(|a| a.ty.clone().unwrap_or(Type::Any)).collect();
                func.ty = Some(Type::Function(ps, Box::new(ret.clone())));
            }
        }
        // an int a float context widens (`var f: float = n`): `float(n)`
        if self.types.is_some_and(|t| t.is_widened(e)) {
            let func = MirExpr { kind: MirExprKind::Name("float".to_string()), ty: Some(Type::Type), span: e.span };
            out = MirExpr {
                kind: MirExprKind::Call { func: Box::new(func), args: vec![out], keywords: vec![] },
                ty: Some(Type::Float),
                span: e.span,
            };
        }
        out
    }

    /// The type of a node the checker did not see.
    fn infer(&self, e: &MirExpr) -> Option<Type> {
        use MirExprKind as K;
        Some(match &e.kind {
            K::Int(_) => Type::Int,
            K::Float(_) => Type::Float,
            K::NumLit(k, _) => Type::Num(*k),
            K::Str(_) => Type::Str,
            K::Char(_) => Type::Char,
            K::Bool(_) => Type::Bool,
            K::None => Type::None,
            K::Name(n) | K::Move { name: n } => return self.lookup(n),
            K::Not(_) | K::Compare { .. } | K::EnumCheck { .. } | K::ErrorIs { .. } => Type::Bool,
            K::BoolOp { values, .. } => {
                let first = values.first()?.ty.clone()?;
                if values.iter().all(|v| v.ty.as_ref() == Some(&first)) {
                    first
                } else {
                    Type::Bool
                }
            }
            K::Cond { body, orelse, .. } => return body.ty.clone().or_else(|| orelse.ty.clone()),
            // arithmetic: its operands' type (an int with a float: float)
            K::BinOp { l, r, .. } => match (l.ty.as_ref()?, r.ty.as_ref()?) {
                (a, b) if a == b => a.clone(),
                (Type::Int, Type::Float) | (Type::Float, Type::Int) => Type::Float,
                _ => return None,
            },
            K::Index { value, index } => match value.ty.as_ref()? {
                Type::List(t) | Type::Simd(t, _) | Type::Ptr(t) => (**t).clone(),
                Type::Dict(_, v) => (**v).clone(),
                Type::Str => Type::Char,
                Type::Tuple(ts) => match index.kind {
                    K::Int(i) => ts.get(i as usize)?.clone(),
                    _ => return None,
                },
                _ => return None,
            },
            K::Call { func, .. } => match func.ty.as_ref()? {
                Type::Function(_, ret) => (**ret).clone(),
                _ => return None,
            },
            // a container literal: its first element's type (Any when empty)
            K::List(vs) => return Some(Type::List(Box::new(vs.first().and_then(|v| v.ty.clone()).unwrap_or(Type::Any)))),
            K::Set(vs) => return Some(Type::Set(Box::new(vs.first().and_then(|v| v.ty.clone()).unwrap_or(Type::Any)))),
            K::Tuple(vs) => return Some(Type::Tuple(vs.iter().map(|v| v.ty.clone().unwrap_or(Type::Any)).collect())),
            K::Dict(kvs) => {
                let (k, v) = kvs.first().map(|(k, v)| (k.ty.clone(), v.ty.clone())).unwrap_or((None, None));
                return Some(Type::Dict(Box::new(k.unwrap_or(Type::Any)), Box::new(v.unwrap_or(Type::Any))));
            }
            // the closure of a lifted lambda: the checker's type of the lambda
            // (a nested function's closure: the checker's type of the def)
            K::EnumPayload { value, index, variant } => match (value.ty.as_ref()?, variant.as_str()) {
                (Type::Option(t), "Some") | (Type::Result(t, _), "Ok") | (Type::Result(_, t), "Err") if *index == 0 => (**t).clone(),
                (Type::Enum(_, args), v) | (Type::Class(_, args), v) => {
                    let (tps, ts) = self.types?.variant_payload(v)?;
                    let t = ts.get(*index)?;
                    let mapping: HashMap<String, Type> = tps.iter().cloned().zip(args.iter().cloned()).collect();
                    subst(t, &mapping)
                }
                _ => return None,
            },
            K::ClosureNew { func, .. } => {
                return self
                    .types
                    .and_then(|t| t.get_key(e.span, 17, 0).or_else(|| t.def_type(e.span)))
                    .or_else(|| self.lifted.get(func))
                    .cloned()
            }
            _ => return None,
        })
    }
}

/// The `Default` value of a type, typed: a builtin's zero or empty
/// value, a tuple's of its elements, a class's or an enum's
/// `C.default()` (its instance for a generic C, src/mir.rs). A type
/// not known here (a generic body the instances replace) takes
/// `__zero()`.
pub fn default_value(t: &Type, span: crate::lexer::Span) -> MirExpr {
    let lit = |kind: MirExprKind| MirExpr { kind, ty: Some(t.clone()), span };
    let call = |name: String| {
        let func = MirExpr { kind: MirExprKind::Name(name), ty: Some(Type::Function(vec![], Box::new(t.clone()))), span };
        MirExpr { kind: MirExprKind::Call { func: Box::new(func), args: vec![], keywords: vec![] }, ty: Some(t.clone()), span }
    };
    match t {
        Type::Int => lit(MirExprKind::Int(0)),
        Type::Float => lit(MirExprKind::Float(0.0)),
        Type::Num(k) => lit(MirExprKind::NumLit(*k, 0)),
        Type::Bool => lit(MirExprKind::Bool(false)),
        Type::Str => lit(MirExprKind::Str(String::new())),
        Type::Char => lit(MirExprKind::Char('\0')),
        Type::List(_) => lit(MirExprKind::List(vec![])),
        Type::Set(_) => lit(MirExprKind::Set(vec![])),
        Type::Dict(..) => lit(MirExprKind::Dict(vec![])),
        Type::Option(_) => lit(MirExprKind::Name("None".to_string())),
        Type::Tuple(ts) => lit(MirExprKind::Tuple(ts.iter().map(|x| default_value(x, span)).collect())),
        Type::Class(n, args) | Type::Enum(n, args) if args.is_empty() => call(format!("{}.default", n)),
        Type::Class(n, args) | Type::Enum(n, args) => call(crate::mir::instance_name(&format!("{}.default", n), args)),
        _ => call("__zero".to_string()),
    }
}

/// A lifted function's type: its parameters (any where not written) and
/// the type of the value its first typed `return` gives.
fn lifted_type(f: &MirFunc) -> Option<Type> {
    fn ret(stmts: &[MirStmt]) -> Option<Type> {
        for s in stmts {
            let found = match &s.kind {
                MirStmtKind::Return { value: Some(v) } => v.ty.clone(),
                MirStmtKind::If { body, elifs, orelse, .. } => ret(&body.stmts)
                    .or_else(|| elifs.iter().find_map(|(_, b)| ret(&b.stmts)))
                    .or_else(|| orelse.as_ref().and_then(|b| ret(&b.stmts))),
                MirStmtKind::While { body, .. } | MirStmtKind::For { body, .. } => ret(&body.stmts),
                MirStmtKind::Block { block } | MirStmtKind::Unsafe { body: block } => ret(&block.stmts),
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }
    let r = ret(&f.body.stmts)?;
    Some(Type::Function(vec![Type::Any; f.params.len()], Box::new(r)))
}

/// Every expression of the statements, nested blocks included.
fn visit_exprs(stmts: &[MirStmt<HirExpr>], f: &mut dyn FnMut(&HirExpr)) {
    use MirStmtKind as K;
    for s in stmts {
        match &s.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } | K::Expr { expr: value } => f(value),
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
            K::Return { value: Some(v) } | K::Panic { msg: Some(v) } => f(v),
            K::If { cond, body, elifs, orelse } => {
                f(cond);
                visit_exprs(&body.stmts, f);
                for (c, b) in elifs {
                    f(c);
                    visit_exprs(&b.stmts, f);
                }
                if let Some(b) = orelse {
                    visit_exprs(&b.stmts, f);
                }
            }
            K::While { cond, body } => {
                f(cond);
                visit_exprs(&body.stmts, f);
            }
            K::For { iter, body, .. } => {
                f(iter);
                visit_exprs(&body.stmts, f);
            }
            K::Try { body, handlers, orelse, finally } => {
                visit_exprs(&body.stmts, f);
                for h in handlers {
                    visit_exprs(&h.body.stmts, f);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    visit_exprs(&b.stmts, f);
                }
            }
            K::Block { block } | K::Unsafe { body: block } => visit_exprs(&block.stmts, f),
            _ => {}
        }
    }
}

/// A type with its type parameters replaced.
pub fn subst(t: &Type, m: &HashMap<String, Type>) -> Type {
    let r = |x: &Type| Box::new(subst(x, m));
    match t {
        Type::TypeParam(p) => m.get(p).cloned().unwrap_or_else(|| t.clone()),
        Type::List(x) => Type::List(r(x)),
        Type::Set(x) => Type::Set(r(x)),
        Type::Option(x) => Type::Option(r(x)),
        Type::Task(x) => Type::Task(r(x)),
        Type::Future(x) => Type::Future(r(x)),
        Type::Ptr(x) => Type::Ptr(r(x)),
        Type::Simd(x, n) => Type::Simd(r(x), r(n)),
        Type::Array(x, n) => Type::Array(r(x), r(n)),
        Type::Variadic(x, ret) => Type::Variadic(r(x), r(ret)),
        Type::Dict(k, v) => Type::Dict(r(k), r(v)),
        Type::Result(a, b) => Type::Result(r(a), r(b)),
        Type::Tuple(ts) => Type::Tuple(ts.iter().map(|x| subst(x, m)).collect()),
        Type::Class(n, args) => {
            let t = Type::Class(n.clone(), args.iter().map(|x| subst(x, m)).collect());
            // an `Iterable[T]` parameter in its function's instance: the
            // argument's type
            if n == "Iterable" {
                if let Some(u) = m.get(&crate::mir::iterable_key(&t)) {
                    return u.clone();
                }
            }
            t
        }
        Type::Enum(n, args) => Type::Enum(n.clone(), args.iter().map(|x| subst(x, m)).collect()),
        Type::Function(ps, ret) => Type::Function(ps.iter().map(|x| subst(x, m)).collect(), r(ret)),
        Type::Ref(x) => Type::Ref(r(x)),
        Type::MutRef(x) => Type::MutRef(r(x)),
        Type::Own(x) => Type::Own(r(x)),
        _ => t.clone(),
    }
}
