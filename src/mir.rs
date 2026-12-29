//! MIR — the lowered IR with explicit ownership operations.
//!
//! Lowering the HIR to MIR makes the ownership story structural (the
//! "drops explicit" pillar of ROADMAP.md Phase 2):
//!
//! - **bindings** become explicit ownership ops: `Let` (bind an owned
//!   value), `BorrowRef` (`x = y` — a shared borrow, not owned, never
//!   dropped), `Move` (`move y` — transfer ownership, `y` is
//!   invalidated), `LetUnwrap` (a `with` binding: bind the `Ok` value of
//!   a `Result`, an `Err` raises at the `with`);
//! - **drops** are computed statically: every scope is a `MirBlock`
//!   carrying the list of its owned bindings in reverse declaration
//!   order; the interpreter runs them at scope end on every exit path
//!   (normal, return, break/continue, exception) — no dynamic borrow
//!   flags, no GC;
//! - **comprehension blocks** (expression-level scopes) are hoisted:
//!   their statements are spliced into the enclosing statement (sound
//!   because the expression is evaluated exactly once there); in
//!   positions that are conditional or repeated (`while` conditions,
//!   `cond` branches, `and`/`or` operands, `assert` messages) they
//!   become an argument-free lambda called on the spot;
//! - **calls to top-level functions** with keyword arguments or
//!   omitted parameters are normalized to positional calls (defaults
//!   filled in);
//! - every construct lowers: `Unsupported` is a malformed program
//!   (an unknown keyword argument, say), reported as an error.
//!
//! Expressions are reused from the HIR directly (only comprehension
//! blocks need statement-level lowering, handled by hoisting).

use std::collections::HashSet;

use crate::ast::*;
use crate::hir::*;
use crate::lexer::Span;
pub use crate::mir_expr::{MirExpr, MirExprKind};

/// A program the MIR lowering cannot express (reported as an error).
#[derive(Debug)]
pub struct Unsupported {
    pub message: String,
    /// where in the program, for an error the program itself has (a
    /// compile-time assert that fails): reported like a checker error
    pub at: Option<Span>,
}

fn unsupported(message: &str) -> Unsupported {
    Unsupported { message: message.to_string(), at: None }
}

impl Unsupported {
    /// The error as reported for a program file: `file:line:col: error:
    /// message` for an error in the program, else as a lowering failure.
    pub fn report(&self, path: &str) -> String {
        match self.at {
            Some(s) => format!("{}:{}:{}: error: {}", path, s.line, s.col, self.message),
            None => format!("{}: error: MIR lowering: {}", path, self.message),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MirModule<E = MirExpr> {
    pub doc: Option<String>,
    /// Module-level statements. Globals are not dropped (they live for
    /// the whole program).
    pub stmts: Vec<MirStmt<E>>,
    /// The `@kernel` functions' WGSL source, by name (src/mir_wgsl.rs).
    pub kernels: std::collections::HashMap<String, String>,
    /// The memory of the constant tables whose address `ptr_of` takes, by
    /// their names (codegen::table_addresses).
    pub tables: std::collections::HashMap<String, Vec<u8>>,
}

/// A scope: statements plus the statically computed drop list (owned
/// bindings in reverse declaration order).
#[derive(Debug, Clone)]
pub struct MirBlock<E = MirExpr> {
    pub stmts: Vec<MirStmt<E>>,
    pub drops: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MirStmt<E = MirExpr> {
    pub kind: MirStmtKind<E>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum MirStmtKind<E = MirExpr> {
    /// Bind an owned value (`var x = <owned expr>`).
    Let { mutable: bool, name: String, value: E },
    /// A `with` binding: bind the `Ok` value of a `Result`; an `Err`
    /// raises at the `with`.
    LetUnwrap { mutable: bool, name: String, value: E },
    /// After a `with` binding of a file: the block closes it where it ends,
    /// a `return`, a `break` or a `continue` out of it included (an error
    /// or a panic leaves by the drops alone). `end` names the runtime
    /// library's function that closes it and raises.
    CloseAtEnd { name: String, end: E },
    /// `to` is a shared borrow of `from` (not owned, never dropped).
    BorrowRef { mutable: bool, from: String, to: String },
    /// Transfer ownership: `to` owns the value, `from` is invalidated.
    Move { mutable: bool, from: String, to: String },
    /// Place assignment (`a.x = v`, `l[i] = v`, or a rebind of a name).
    Assign { target: E, value: E },
    AugAssign { target: E, op: BinOp, value: E },
    /// `del x`: drop the value early.
    Del { name: String },
    Assert { test: E, msg: Option<E> },
    Return { value: Option<E> },
    Raise { value: E },
    /// `panic("msg")` — the panic channel: undeclared, uncatchable.
    Panic { msg: Option<E> },
    Break,
    Continue,
    Pass,
    Import { path: Vec<String>, alias: Option<String> },
    ImportFrom { path: Vec<String>, names: Vec<ImportName> },
    Expr { expr: E },
    FuncDef(MirFunc<E>),
    ClassDef(MirClass<E>),
    EnumDef(MirEnum<E>),
    TraitDef(HirTrait),
    OperatorDef { op: OpSig, params: Vec<Param>, ret: Option<TypeExpr>, throws: Vec<TypeExpr>, doc: Option<String>, body: MirBlock<E>, decorators: Vec<Decorator> },
    If { cond: E, body: MirBlock<E>, elifs: Vec<(E, MirBlock<E>)>, orelse: Option<MirBlock<E>> },
    While { cond: E, body: MirBlock<E> },
    For { targets: Vec<String>, mutable: bool, iter: E, body: MirBlock<E> },
    /// `try`/`except` — catches the declared error channel (`Raise`)
    /// only; panics propagate. Each handler runs in a child scope.
    Try { body: MirBlock<E>, handlers: Vec<MirHandler<E>>, orelse: Option<MirBlock<E>>, finally: Option<MirBlock<E>> },
    /// An explicit scope (`with`); runs in a child environment.
    Block { block: MirBlock<E> },
    Extern { abi: String, fns: Vec<ExternFn> },
    Unsafe { body: MirBlock<E> },
}

#[derive(Debug, Clone)]
pub struct MirHandler<E = MirExpr> {
    pub ty: Option<TypeExpr>,
    pub name: Option<String>,
    pub body: MirBlock<E>,
}

/// The panic after a `match`'s cases.
const NO_CASE: &str = "RuntimeError: non-exhaustive match";

/// The panic after a call that does not return (`-> Never`): the end of the
/// path, which only an `extern "C"` function that breaks its declaration
/// runs (src/lir/lower.rs end_never).
pub(crate) const RETURNED: &str = "RuntimeError: a function declared `-> Never` returned";

/// A branch's call that does not return, as a value of the other branch's
/// type.
pub(crate) const NEVER_FN: &str = "__never";

/// Whether an `if` is the one after a `match`'s cases: the checker has seen
/// that they cover every value, so its body does not run.
pub(crate) fn is_no_case(cond: &MirExpr, body: &MirBlock) -> bool {
    let flag = matches!(&cond.kind, MirExprKind::Not(f) if matches!(&f.kind, MirExprKind::Name(n) if n.starts_with("__matched")));
    flag && matches!(body.stmts.as_slice(), [MirStmt { kind: MirStmtKind::Panic { msg: Some(m) }, .. }] if matches!(&m.kind, MirExprKind::Str(t) if t == NO_CASE))
}

#[derive(Debug, Clone)]
pub struct MirFunc<E = MirExpr> {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    /// The declared error channel (for the backends' unwinding decisions).
    pub throws: Vec<TypeExpr>,
    pub doc: Option<String>,
    pub body: MirBlock<E>,
    pub is_async: bool,
    pub is_export: bool,
    pub decorators: Vec<Decorator>,
    /// The resolved signature (typed MIR): `Type::Function(the normal
    /// parameters' types, the result's)`, when the checker knows it.
    pub sig: Option<crate::check::Type>,
}

/// A class with its methods lowered to MIR. `def` is a shell `ClassDef`
/// (fields, no methods): method resolution goes through the
/// interpreter's MIR method tables, keyed by type name.
#[derive(Debug, Clone)]
pub struct MirClass<E = MirExpr> {
    pub def: ClassDef,
    pub methods: Vec<MirStmt<E>>,
}

/// An enum with its methods lowered to MIR (same shell idea).
#[derive(Debug, Clone)]
pub struct MirEnum<E = MirExpr> {
    pub def: EnumDef,
    pub methods: Vec<MirStmt<E>>,
}

impl<E> Default for MirModule<E> {
    fn default() -> Self {
        MirModule { doc: None, stmts: Vec::new(), kernels: Default::default(), tables: Default::default() }
    }
}

impl<E> Default for MirBlock<E> {
    fn default() -> Self {
        MirBlock { stmts: Vec::new(), drops: Vec::new() }
    }
}

pub fn lower(module: &HirModule) -> Result<MirModule, Unsupported> {
    // the receiver types locate the method of a call with keyword
    // arguments or omitted parameters; a module the checker rejects
    // lowers without them (its method calls stay as written)
    let types = crate::check::check_typed(module).ok();
    lower_typed(module, types.as_ref())
}

/// Lower with the checker's expression types (the backends already
/// hold them: no second checking pass).
pub fn lower_typed(module: &HirModule, types: Option<&crate::check::ExprTypes>) -> Result<MirModule, Unsupported> {
    lower_typed_from(module, types, 0)
}

/// `lower_typed`, the names it makes up (temporaries, lifted functions)
/// numbered from `first`: a REPL snippet's own range, so a top-level
/// temporary (a global, by name) never takes the name of an earlier
/// snippet's.
pub fn lower_typed_from(module: &HirModule, types: Option<&crate::check::ExprTypes>, first: usize) -> Result<MirModule, Unsupported> {
    lower_typed_with_globals(module, types, first, &[])
}

/// `lower_typed_from` for a REPL snippet: `globals` are the earlier
/// snippets' bindings, in the module's scope (not owned: a snippet never
/// drops them), so `n = 7` assigns an earlier `var n` as in a file.
pub fn lower_typed_with_globals(module: &HirModule, types: Option<&crate::check::ExprTypes>, first: usize, globals: &[String]) -> Result<MirModule, Unsupported> {
    // the `-> ref T` functions and methods (elided lifetimes): a binding
    // of their result is a borrow, not an owned value — it is never in a
    // drop list (methods are matched by name: the MIR is untyped)
    let t0 = std::time::Instant::now();
    let mut ref_funcs = HashSet::new();
    let mut ref_methods = HashSet::new();
    for s in &module.stmts {
        match &s.kind {
            HirStmtKind::FuncDef(f) if matches!(f.ret, Some(TypeExpr::Ref(_))) => {
                ref_funcs.insert(f.name.clone());
            }
            HirStmtKind::ClassDef(c) => collect_ref_methods(&c.methods, &mut ref_methods),
            HirStmtKind::EnumDef(e) => collect_ref_methods(&e.methods, &mut ref_methods),
            _ => {}
        }
    }
    // every top-level function's parameters (name, default), and every
    // class constructor's fields: a call with keyword arguments or
    // omitted parameters is normalized to a positional call (see
    // `normalize_call`)
    let mut func_params = std::collections::HashMap::new();
    let mut class_fields = std::collections::HashMap::new();
    let mut param_types = std::collections::HashMap::new();
    // and every method's, keyed "Type.method"
    for s in &module.stmts {
        match &s.kind {
            HirStmtKind::FuncDef(f) => {
                func_params.insert(f.name.clone(), normal_params(f));
                param_types.insert(f.name.clone(), normal_param_types(f));
            }
            HirStmtKind::ClassDef(HirClass { name, methods, .. }) | HirStmtKind::EnumDef(HirEnum { name, methods, .. }) => {
                // a class's constructor takes its fields, in order (and a
                // class pattern binds them in that order)
                if let HirStmtKind::ClassDef(c) = &s.kind {
                    func_params.insert(name.clone(), c.fields.iter().map(|f| (f.name.clone(), f.default.clone())).collect());
                    param_types.insert(name.clone(), c.fields.iter().map(|f| Some(f.ty.clone())).collect());
                    class_fields.insert(name.clone(), c.fields.iter().map(|f| f.name.clone()).collect());
                }
                for m in methods {
                    if let HirStmtKind::FuncDef(f) = &m.kind {
                        func_params.insert(format!("{}.{}", name, f.name), normal_params(f));
                        param_types.insert(format!("{}.{}", name, f.name), normal_param_types(f));
                    }
                }
            }
            _ => {}
        }
    }
    let copy_classes: HashSet<String> = module
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            HirStmtKind::ClassDef(c) if c.decorators.iter().any(|d| d.name == "copy") => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    let mut l = Lowerer {
        copy_classes,
        scopes: vec![Scope::default()],
        function: false,
        counter: first,
        lifted: Vec::new(),
        lambda_counter: 0,
        nested_counter: 0,
        ref_funcs,
        ref_methods,
        func_params,
        class_fields,
        param_types,
        lifted_defaults: HashSet::new(),
        types,
        value_fns: std::collections::HashMap::new(),
        pending: Vec::new(),
        instances: HashSet::new(),
        value_env: std::collections::HashMap::new(),
        value_classes: std::collections::HashMap::new(),
        pending_classes: Vec::new(),
        generic_fns: std::collections::HashMap::new(),
        iterable_fns: std::collections::HashMap::new(),
        generic_classes: std::collections::HashMap::new(),
        generic_methods: std::collections::HashMap::new(),
        pending_methods: Vec::new(),
        orphan_methods: Vec::new(),
        type_env: TypeEnv::new(),
        temp_types: std::collections::HashMap::new(),
        method_lambdas: std::collections::HashMap::new(),
        pending_types: Vec::new(),
        pending_type_classes: Vec::new(),
        type_instances: TypeInstances::default(),
        growing: None,
        unit_variants: module
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::EnumDef(e) => Some(e.variants.iter().filter(|v| v.payload.is_empty()).map(|v| v.name.clone())),
                _ => None,
            })
            .flatten()
            .chain(std::iter::once("None".to_string()))
            .collect(),
    };
    for g in globals {
        l.declare(g, false);
    }
    for s in &module.stmts {
        if let HirStmtKind::FuncDef(f) = &s.kind {
            let vps: Vec<(String, String)> =
                f.type_params.iter().filter_map(|tp| value_param_type(tp).map(|t| (tp.name.clone(), t))).collect();
            if !vps.is_empty() {
                l.value_fns.insert(f.name.clone(), (f.clone(), vps));
            } else if !f.type_params.is_empty() {
                l.generic_fns.insert(f.name.clone(), f.clone());
            } else if iterable_params(types, &f.name).is_some() {
                l.iterable_fns.insert(f.name.clone(), f.clone());
            }
        }
        if let HirStmtKind::ClassDef(c) = &s.kind {
            let vps: Vec<(usize, String, String)> = c
                .type_params
                .iter()
                .enumerate()
                .filter_map(|(i, tp)| value_param_type(tp).map(|t| (i, tp.name.clone(), t)))
                .collect();
            if !vps.is_empty() {
                l.value_classes.insert(c.name.clone(), (c.clone(), vps));
            } else {
                if !c.type_params.is_empty() {
                    l.generic_classes.insert(c.name.clone(), c.clone());
                }
                for m in &c.methods {
                    if let HirStmtKind::FuncDef(f) = &m.kind {
                        if !f.type_params.is_empty() && f.type_params.iter().all(|tp| value_param_type(tp).is_none()) {
                            l.generic_methods.insert((c.name.clone(), f.name.clone()), f.clone());
                        }
                    }
                }
            }
        }
    }
    let mut stmts = Vec::new();
    for s in &module.stmts {
        // a function or class with value parameters is lowered per instance
        // the runtime library's generic functions: only their instances
        if matches!(&s.kind, HirStmtKind::FuncDef(f) if f.name.starts_with("__") && l.generic_fns.contains_key(&f.name)) {
            continue;
        }
        if matches!(&s.kind, HirStmtKind::FuncDef(f) if l.value_fns.contains_key(&f.name))
            || matches!(&s.kind, HirStmtKind::ClassDef(c) if l.value_classes.contains_key(&c.name))
        {
            continue;
        }
        l.lower_stmt(&mut stmts, s, false)?;
    }
    // the instances asked for (lowering one may ask for more)
    l.drain_instances(&mut stmts)?;
    // the lifted lambda functions (their bodies were lowered in the
    // context of their definition site)
    for f in std::mem::take(&mut l.lifted) {
        stmts.push(MirStmt { kind: MirStmtKind::FuncDef(f), span: Span::default() });
    }
    crate::phase_time("mir: statements", t0);
    let t0 = std::time::Instant::now();
    let mut out = typed(MirModule { doc: module.doc.clone(), stmts, kernels: Default::default(), tables: Default::default() }, types, &l.type_instances, &l.temp_types);
    crate::phase_time("mir: types", t0);
    if let Some(types) = types {
        crate::codegen::set_c_layouts(&types.c_layouts);
        crate::c_layout::lower(&mut out, types).map_err(|(message, at)| Unsupported { message, at: Some(at) })?;
    }
    volatile_elements(&out)?;
    crate::codegen::static_regions(&mut out).map_err(|(message, at)| Unsupported { message, at: Some(at) })?;
    let t0 = std::time::Instant::now();
    // each generator: its body, and the function that makes it
    crate::mir_gen::split(&mut out);
    // a `@copy` class value stored from a place: a copy (spec/ownership.md)
    crate::mir_copy::copy_on_store(&mut out);
    // an Arc or a guard seen through: its value read (runtime/std/sync.pat)
    if l.generic_fns.contains_key("__sync_get") {
        crate::mir_lib::deref_sync(&mut out);
    }
    // the runtime library's operations (runtime/core/list.pat), at every
    // element type the typed program uses: the backends call them
    loop {
        let wanted = l.library_instances_wanted(&out);
        if wanted.is_empty() {
            break;
        }
        for (f, args) in wanted {
            l.type_fn_instance_of(&f, args);
        }
        let mut more = Vec::new();
        l.drain_instances(&mut more)?;
        for f in std::mem::take(&mut l.lifted) {
            more.push(MirStmt { kind: MirStmtKind::FuncDef(f), span: Span::default() });
        }
        out.stmts.extend(typed(MirModule { doc: None, stmts: more, kernels: Default::default(), tables: Default::default() }, types, &l.type_instances, &l.temp_types).stmts);
    }
    crate::phase_time("mir: library instances", t0);
    let t0 = std::time::Instant::now();
    if l.generic_fns.contains_key(LIST_OPS[0]) || l.generic_fns.contains_key(DICT_OPS[0]) {
        // the library's instances, and its plain functions (runtime/core/str.pat)
        let plain: HashSet<String> = module
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::FuncDef(f) if f.name.starts_with("__") && f.type_params.is_empty() => Some(f.name.clone()),
                _ => None,
            })
            .collect();
        // the program's own top-level functions and externs (not the
        // library's: its spans are in its own files)
        let defined: HashSet<String> = module
            .stmts
            .iter()
            .filter(|s| !crate::lexer::is_internal_file(s.span.file))
            .flat_map(|s| match &s.kind {
                HirStmtKind::FuncDef(f) => vec![f.name.clone()],
                HirStmtKind::Extern { fns, .. } => fns.iter().map(|f| f.name.clone()).collect(),
                HirStmtKind::Binding { name, .. } => vec![name.clone()],
                _ => vec![],
            })
            .collect();
        crate::mir_lib::rewrite(&mut out, &|n| l.instances.contains(n) || plain.contains(n), &defined, first);
    }
    // `type_desc(x)`: the text of x's type, now that it is concrete
    if let Some(t) = types {
        crate::type_desc::rewrite(&mut out, t);
    }
    crate::codegen::table_addresses(&mut out, types).map_err(|(message, at)| Unsupported { message, at: Some(at) })?;
    // the @kernel functions become WGSL (their FuncDefs leave the module)
    crate::mir_wgsl::emit(&mut out)?;
    crate::phase_time("mir: library rewrite", t0);
    Ok(out)
}

/// The equality of a container type (runtime/core/value.pat) and its type
/// arguments (None: a scalar's, a string's, or the runtime's).
pub fn eq_instance(t: &crate::check::Type) -> Option<(String, Vec<crate::check::Type>)> {
    use crate::check::Type;
    let (f, args) = match t {
        Type::List(e) => ("__list_eq", vec![(**e).clone()]),
        Type::Set(e) => ("__set_eq", vec![(**e).clone()]),
        Type::Dict(k, v) => ("__dict_eq", vec![(**k).clone(), (**v).clone()]),
        Type::Option(e) => ("__option_eq", vec![(**e).clone()]),
        Type::Result(a, b) => ("__result_eq", vec![(**a).clone(), (**b).clone()]),
        Type::Array(e, _) => ("__array_eq", vec![(**e).clone()]),
        Type::Tuple(ts) if ts.len() == 2 => ("__tuple2_eq", ts.clone()),
        Type::Tuple(ts) if ts.len() == 3 => ("__tuple3_eq", ts.clone()),
        _ => return None,
    };
    let args = match t {
        Type::Dict(k, v) => dict_library_elems(k, v),
        _ => args.iter().map(library_elem).collect(),
    };
    Some((f.to_string(), args))
}

/// The deep copy of a container type (runtime/core/value.pat, a list's
/// runtime/core/list.pat) and its type arguments (None: a scalar's, a
/// string's, or the runtime's).
pub fn clone_instance(t: &crate::check::Type) -> Option<(String, Vec<crate::check::Type>)> {
    use crate::check::Type;
    let (f, args) = match t {
        Type::List(e) => ("__list_clone", vec![(**e).clone()]),
        Type::Set(e) => ("__set_clone", vec![(**e).clone()]),
        Type::Dict(k, v) => ("__dict_clone", vec![(**k).clone(), (**v).clone()]),
        Type::Option(e) => ("__option_clone", vec![(**e).clone()]),
        Type::Result(a, b) => ("__result_clone", vec![(**a).clone(), (**b).clone()]),
        Type::Array(e, _) => ("__array_clone", vec![(**e).clone()]),
        // runtime/core/value.pat's up to 8 fields, then those
        // codegen::type_formatters writes for the program's tuples
        Type::Tuple(ts) if ts.len() >= 2 => return Some((tuple_clone_name(ts.len()), ts.iter().map(library_elem).collect())),
        // an Arc or an Rc: the same box, shared
        Type::Class(n, _) if (n == "Arc" || n == "Rc") && sync_of(t).is_some() => return Some(("__sync_share".to_string(), vec![t.clone()])),
        // a Channel or an Atomic: the same one, shared
        Type::Class(..) if shared_of(t).is_some() => return Some(("__sync_share".to_string(), vec![t.clone()])),
        // a class or enum of the program: its generated deep copy
        Type::Class(n, args) | Type::Enum(n, args) if !n.contains('.') => {
            return args.iter().all(is_concrete).then(|| (crate::codegen::type_clone_name(n), args.clone()));
        }
        _ => return None,
    };
    let args = match t {
        Type::Dict(k, v) => dict_library_elems(k, v),
        _ => args.iter().map(library_elem).collect(),
    };
    Some((f.to_string(), args))
}

/// The deep copy of a tuple of `n` fields.
pub fn tuple_clone_name(n: usize) -> String {
    format!("__tuple{}_clone", n)
}

/// std.sync's types (runtime/std/sync.pat): a concrete one's name and its
/// value's type.
pub fn sync_of(t: &crate::check::Type) -> Option<(&str, &crate::check::Type)> {
    use crate::check::Type;
    match t {
        Type::Class(n, args)
            if args.len() == 1 && is_concrete(t) && matches!(n.as_str(), "Arc" | "Rc" | "Mutex" | "RwLock" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard") =>
        {
            Some((n.as_str(), &args[0]))
        }
        _ => None,
    }
}

/// std.sync's Channel and Atomic (runtime/std/sync.pat): a concrete
/// one's name and, for a Channel, its item type.
pub fn shared_of(t: &crate::check::Type) -> Option<(&str, Option<&crate::check::Type>)> {
    use crate::check::Type;
    match t {
        Type::Class(n, args) if n == "Channel" && args.len() == 1 && is_concrete(t) => Some(("Channel", Some(&args[0]))),
        Type::Class(n, args) if n == "Atomic" && args.is_empty() => Some(("Atomic", None)),
        _ => None,
    }
}

/// runtime/std/sync.pat's operations on a Channel, by method: (method,
/// arity, the library function; `recv` and `try_recv` share one).
pub const CHAN_OPS: &[(&str, usize, &str)] = &[
    ("send", 1, "__chan_send"),
    ("recv", 0, "__chan_recv"),
    ("try_recv", 0, "__chan_recv"),
    ("close", 0, "__chan_close"),
    ("len", 0, "__chan_len"),
];

/// runtime/std/sync.pat's operations on an Atomic: (method, arity, the
/// library function).
pub const ATOMIC_OPS: &[(&str, usize, &str)] = &[
    ("load", 0, "__atomic_load"),
    ("store", 1, "__atomic_store"),
    ("add", 1, "__atomic_add"),
    ("compare_exchange", 2, "__atomic_compare_exchange"),
];

/// The value seen through an Arc, an Rc or a guard (`g[i]`, `r.hits`,
/// `for x in g`): runtime/std/sync.pat's read of it, and the read's type.
pub fn sync_deref_call(t: &crate::check::Type) -> Option<(String, crate::check::Type)> {
    let (n, inner) = sync_of(t)?;
    let f = match n {
        "Arc" | "Rc" => "__sync_get",
        "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" => "__guard_get",
        _ => return None,
    };
    Some((instance_name(f, &[t.clone(), library_elem(inner)]), inner.clone()))
}

/// The guard type a Mutex's `lock()` or an RwLock's `read()` /
/// `write()` returns, and its kind (runtime/std/sync.pat's `__lock_guard`).
pub fn sync_guard(t: &crate::check::Type, method: &str) -> Option<(crate::check::Type, i64)> {
    use crate::check::Type;
    let (n, inner) = sync_of(t)?;
    let (g, kind) = match (n, method) {
        ("Mutex", "lock") => ("MutexGuard", 0),
        ("RwLock", "read") => ("RwLockReadGuard", 1),
        ("RwLock", "write") => ("RwLockWriteGuard", 2),
        _ => return None,
    };
    Some((Type::Class(g.to_string(), vec![inner.clone()]), kind))
}

/// runtime/std/sync.pat's instances a value of a std.sync type may call
/// (those of the value behind it too: an `Arc[Mutex[T]]` locks).
pub fn sync_instances(t: &crate::check::Type, out: &mut Vec<(String, Vec<crate::check::Type>)>) {
    match shared_of(t) {
        Some((_, Some(item))) => {
            let v = library_elem(item);
            for f in ["__chan_new", "__chan_send", "__chan_recv", "__chan_close", "__chan_len", "__fmt_chan"] {
                out.push((f.to_string(), vec![v.clone()]));
            }
            out.push(("__sync_share".to_string(), vec![t.clone()]));
            return sync_instances(item, out);
        }
        Some((_, None)) => return out.push(("__sync_share".to_string(), vec![t.clone()])),
        None => {}
    }
    let Some((n, inner)) = sync_of(t) else { return };
    let v = library_elem(inner);
    match n {
        "Arc" | "Rc" => {
            out.push((if n == "Arc" { "__arc_new" } else { "__rc_new" }.to_string(), vec![v.clone()]));
            out.push(("__sync_get".to_string(), vec![t.clone(), v]));
            out.push(("__sync_share".to_string(), vec![t.clone()]));
        }
        "Mutex" | "RwLock" => {
            out.push((if n == "Mutex" { "__mutex_new" } else { "__rwlock_new" }.to_string(), vec![v.clone()]));
            out.push(("__fmt_lock".to_string(), vec![t.clone(), v]));
            for m in ["lock", "read", "write"] {
                if let Some((g, _)) = sync_guard(t, m) {
                    out.push(("__lock_guard".to_string(), vec![t.clone(), g.clone()]));
                    sync_instances(&g, out);
                }
            }
        }
        _ => {
            out.push(("__guard_get".to_string(), vec![t.clone(), v.clone()]));
            out.push(("__guard_set".to_string(), vec![t.clone(), v]));
        }
    }
    sync_instances(inner, out);
}

/// A value printed element by element where its print stands as a
/// statement (a tuple of four or more, a simd's lanes): its opening, its
/// elements' types (read `x[i]`) and its closing.
pub fn fmt_parts(t: &crate::check::Type) -> Option<(&'static str, Vec<crate::check::Type>, &'static str)> {
    use crate::check::Type;
    match t {
        Type::Tuple(ts) if ts.len() >= 4 => Some(("(", ts.clone(), ")")),
        Type::Simd(lane, n) => match **n {
            Type::Const(n) if n > 0 => Some(("simd[", vec![(**lane).clone(); n as usize], "]")),
            _ => None,
        },
        _ => None,
    }
}

/// The formatter instances printing a value of a type asks for: its
/// type's, or its elements' (`fmt_parts`).
pub fn fmt_demand(t: &crate::check::Type, out: &mut Vec<(String, Vec<crate::check::Type>)>) {
    if let Some(f) = fmt_instance(t) {
        out.push(f);
    } else if let Some((_, elems, _)) = fmt_parts(t) {
        let mut seen: Vec<&crate::check::Type> = Vec::new();
        for e in &elems {
            if !seen.contains(&e) {
                seen.push(e);
                fmt_demand(e, out);
            }
        }
    }
}

/// The formatter of a container type (runtime/std/fmt.pat) and its type
/// arguments: the instance `__fmt_value` of a value of the type calls
/// (None: a scalar's formatter, a class's `Display`, or a box's).
pub fn fmt_instance(t: &crate::check::Type) -> Option<(String, Vec<crate::check::Type>)> {
    use crate::check::Type;
    let (f, args) = match t {
        Type::List(e) => ("__fmt_list", vec![(**e).clone()]),
        Type::Set(e) => ("__fmt_set", vec![(**e).clone()]),
        Type::Dict(k, v) => ("__fmt_dict", vec![(**k).clone(), (**v).clone()]),
        Type::Option(e) => ("__fmt_option", vec![(**e).clone()]),
        Type::Result(a, b) => ("__fmt_result", vec![(**a).clone(), (**b).clone()]),
        Type::Array(e, _) => ("__fmt_array", vec![(**e).clone()]),
        Type::Tuple(ts) if ts.len() == 2 => ("__fmt_tuple2", ts.clone()),
        Type::Tuple(ts) if ts.len() == 3 => ("__fmt_tuple3", ts.clone()),
        // a builtin error: its type's name and message (runtime/std/fmt.pat)
        Type::Error(_) => return Some(("__fmt_error".to_string(), vec![t.clone()])),
        // a generic class or enum of the program: its formatter's instance
        Type::Class(n, args) | Type::Enum(n, args) if !args.is_empty() => {
            return args.iter().all(is_concrete).then(|| (crate::codegen::type_formatter_name(n), args.clone()));
        }
        _ => return None,
    };
    let args = match t {
        Type::Dict(k, v) => dict_library_elems(k, v),
        _ => args.iter().map(library_elem).collect(),
    };
    Some((f.to_string(), args))
}

/// A list's methods as the runtime library's operations
/// (runtime/core/list.pat): (method, arguments, operation, mutating,
/// checker signature). The signature is a `fn(...) -> R` type text with
/// the element type as `T`; the checker resolves it (sigs.rs), the MIR
/// rewrite (mir_lib.rs) calls the operation, and its instance is
/// requested at the list's element type wherever the method is called.
pub const LIST_METHODS: &[(&str, usize, &str, bool, &str)] = &[
    ("append", 1, "__list_append", true, "fn(T) -> none"),
    ("extend", 1, "__list_extend", true, "fn(list[T]) -> none"),
    ("pop", 0, "__list_pop", true, "fn() -> Option[T]"),
    ("pop", 1, "__list_pop_at", true, "fn(int) -> Option[T]"),
    ("insert", 2, "__list_insert", true, "fn(int, T) -> none"),
    ("reserve", 1, "__list_reserve", true, "fn(int) -> none"),
    ("clear", 0, "__list_clear", true, "fn() -> none"),
    ("get", 1, "__list_get_opt", false, "fn(int) -> Option[T]"),
    ("clone", 0, "__list_clone", false, "fn() -> list[T]"),
    ("contains", 1, "__list_has", false, "fn(T) -> bool"),
    ("swap", 2, "__list_swap", true, "fn(int, int) -> none"),
    ("sort", 0, "__list_sort", true, "fn() -> none"),
    // the library's own (runtime/std/builtins.pat's `sorted`): a program
    // does not call them
    ("__sort_desc", 0, "__list_sort_desc", true, "fn() -> none"),
    ("__order", 1, "__list_order", false, "fn(bool) -> list[int]"),
    ("__permute", 1, "__list_permute", true, "fn(list[int]) -> none"),
];

/// The list operation of a method call `xs.name(args)`.
pub fn list_method_op(name: &str, args: usize) -> Option<&'static str> {
    LIST_METHODS.iter().find(|(n, a, ..)| *n == name && *a == args).map(|(_, _, op, ..)| *op)
}

/// A dict's methods as the runtime library's operations
/// (runtime/core/dict.pat), as LIST_METHODS: instanced at the dict's key
/// and value types (K, V in the signatures).
pub const DICT_METHODS: &[(&str, usize, &str, bool, &str)] = &[
    ("get", 1, "__dict_get", false, "fn(K) -> Option[V]"),
    ("contains", 1, "__dict_has", false, "fn(K) -> bool"),
    ("set", 2, "__dict_put", true, "fn(K, V) -> none"),
    ("keys", 0, "__dict_keys", false, "fn() -> list[K]"),
    ("values", 0, "__dict_values", false, "fn() -> list[V]"),
    ("items", 0, "__dict_items", false, "fn() -> list[(K, V)]"),
    ("remove", 1, "__dict_remove", true, "fn(K) -> Option[V]"),
    ("clear", 0, "__dict_clear", true, "fn() -> none"),
];

/// A set's methods as the runtime library's operations
/// (runtime/core/set.pat), instanced at the set's element type.
pub const SET_METHODS: &[(&str, usize, &str, bool, &str)] = &[
    ("add", 1, "__set_add", true, "fn(T) -> none"),
    ("contains", 1, "__set_has", false, "fn(T) -> bool"),
    ("remove", 1, "__set_remove", true, "fn(T) -> bool"),
    ("clear", 0, "__set_clear", true, "fn() -> none"),
];

/// A string's methods as the runtime library's operations
/// (runtime/core/str.pat).
pub const STR_METHODS: &[(&str, usize, &str, bool, &str)] = &[
    ("split", 1, "__str_split", false, "fn(str) -> list[str]"),
    ("starts_with", 1, "__str_starts_with", false, "fn(str) -> bool"),
    ("contains", 1, "__str_contains", false, "fn(str) -> bool"),
    ("ends_with", 1, "__str_ends_with", false, "fn(str) -> bool"),
    ("trim", 0, "__str_trim", false, "fn() -> str"),
    ("trim_start", 0, "__str_trim_start", false, "fn() -> str"),
    ("trim_end", 0, "__str_trim_end", false, "fn() -> str"),
    ("parse_float", 0, "__str_parse_float", false, "fn() -> Option[float]"),
    ("parse_int", 0, "__str_parse_int", false, "fn() -> Option[int]"),
    ("reversed", 0, "__str_reversed", false, "fn() -> str"),
    ("join", 1, "__str_join", false, "fn(list[str]) -> str"),
    ("slice", 2, "__str_slice", false, "fn(int, int) -> str"),
    ("byte_len", 0, "__str_bytes", false, "fn() -> int"),
    ("byte", 1, "__str_byte", false, "fn(int) -> uint8"),
    ("find", 1, "__str_find", false, "fn(str) -> int"),
    ("find_from", 2, "__str_find_from", false, "fn(str, int) -> int"),
    ("byte_slice", 2, "__str_byte_slice", false, "fn(int, int) -> str"),
    ("text_ptr", 0, "__str_text", false, "fn() -> ptr[uint8]"),
    ("lower", 0, "__str_lower", false, "fn() -> str"),
    ("upper", 0, "__str_upper", false, "fn() -> str"),
    ("replace", 2, "__str_replace", false, "fn(str, str) -> str"),
    ("isdigit", 0, "__str_isdigit", false, "fn() -> bool"),
    ("isdecimal", 0, "__str_isdigit", false, "fn() -> bool"),
    ("isnumeric", 0, "__str_isdigit", false, "fn() -> bool"),
    ("isalpha", 0, "__str_isalpha", false, "fn() -> bool"),
    ("isalnum", 0, "__str_isalnum", false, "fn() -> bool"),
    ("isspace", 0, "__str_isspace", false, "fn() -> bool"),
    ("isupper", 0, "__str_isupper", false, "fn() -> bool"),
    ("islower", 0, "__str_islower", false, "fn() -> bool"),
];

/// A char's methods as the runtime library's operations
/// (runtime/core/str.pat): the classifications of `str`'s, of one
/// character.
pub const CHAR_METHODS: &[(&str, usize, &str, bool, &str)] = &[
    ("isdigit", 0, "__char_isdigit", false, "fn() -> bool"),
    ("isdecimal", 0, "__char_isdigit", false, "fn() -> bool"),
    ("isnumeric", 0, "__char_isdigit", false, "fn() -> bool"),
    ("isalpha", 0, "__char_isalpha", false, "fn() -> bool"),
    ("isalnum", 0, "__char_isalnum", false, "fn() -> bool"),
    ("isspace", 0, "__char_isspace", false, "fn() -> bool"),
    ("isupper", 0, "__char_isupper", false, "fn() -> bool"),
    ("islower", 0, "__char_islower", false, "fn() -> bool"),
];

/// The operation of a method call `x.name(args)` in a method table.
pub fn method_op(table: &[(&str, usize, &'static str, bool, &'static str)], name: &str, args: usize) -> Option<&'static str> {
    table.iter().find(|(n, a, ..)| *n == name && *a == args).map(|(_, _, op, ..)| *op)
}

/// The runtime library's list operations (runtime/core/list.pat): the
/// backends call their instances at each list's element type.
pub const LIST_OPS: &[&str] = &["__list_new", "__list_append", "__list_get", "__list_set", "__list_get_opt", "__list_pop", "__list_clone", "__list_len", "__list_swap", "__list_slice", "__list_rawk", "__list_items", "__list_uget", "__list_uset", "__list_cget", "__list_cset"];

/// The runtime library's ndarray operations (runtime/std/array.pat),
/// instanced at each array's element type (`__array_neg` only where an
/// array is negated: an unsigned element has no `-`).
pub const ARRAY_OPS: &[&str] = &[
    "__array_get1", "__array_uget1", "__array_uset1", "__array_unit1", "__array_wunit1", "__array_get2", "__array_get3", "__array_getn", "__array_set1", "__array_set2", "__array_set3", "__array_setn",
    "__array_view", "__array_assign", "__array_binop", "__array_binop_s", "__array_s_binop", "__array_eq", "__array_clone",
    "__array_len", "__array_size", "__array_shape", "__array_to_list", "__array_sum", "__array_mean", "__array_min",
    "__array_max", "__array_argmin", "__array_argmax", "__array_reshape", "__array_broadcast_to", "__array_full",
    "__array_of_list", "__array_matmul", "__array_inv", "__array_eigh", "__array_pow", "__array_transpose", "__array_into_shape",
];

/// The runtime library's set operations (runtime/core/set.pat), instanced at
/// each set's element type.
pub const SET_OPS: &[&str] = &["__set_new", "__set_push", "__set_add", "__set_has", "__set_len", "__set_get", "__set_remove", "__set_clear"];

/// The runtime library's dict operations (runtime/core/dict.pat), instanced
/// at each dict's key and value types.
pub const DICT_OPS: &[&str] =
    &["__dict_new", "__dict_put", "__dict_fetch", "__dict_get", "__dict_has", "__dict_keys", "__dict_values", "__dict_items", "__dict_len", "__dict_key_at", "__dict_value_at", "__dict_remove", "__dict_clear", "__dict_pos", "__dict_get_at", "__dict_fetch_at", "__dict_put_at"];

/// Every volatile access is of an element that has one: the checker says so
/// where it knows the type, this where a generic's instance gives it.
fn volatile_elements(m: &MirModule) -> Result<(), Unsupported> {
    let mut bad = None;
    crate::mir_expr::each_expr(m, &mut |e| {
        let crate::mir::MirExprKind::Attr { value, name } = &e.kind else { return };
        if !matches!(name.as_str(), "read_volatile" | "write_volatile") {
            return;
        }
        if let Some(crate::check::Type::Ptr(t)) = value.ty.as_ref().map(crate::codegen::strip_qual) {
            if let (None, Some(message)) = (&bad, crate::check::volatile_refusal(name, t)) {
                bad = Some(Unsupported { message, at: Some(e.span) });
            }
        }
    });
    bad.map_or(Ok(()), Err)
}

/// The MIR with its expressions typed (typed MIR): each HIR expression
/// becomes a `MirExpr` with its type (src/mir_typer.rs).
fn typed(m: MirModule<HirExpr>, types: Option<&crate::check::ExprTypes>, insts: &TypeInstances, temps: &std::collections::HashMap<String, crate::check::Type>) -> MirModule {
    crate::mir_typer::Typer::new(types, insts).with_temps(temps).module(m)
}

/// What capture analysis needs of an expression, for the HIR
/// expressions the lowering builds and the MIR expressions the backends
/// read.
pub enum View<'a, E> {
    Name(&'a str),
    Move(&'a str),
    Lambda(&'a [String], &'a E),
    Closure(&'a [String]),
    /// any other node: its subexpressions
    Children(Vec<&'a E>),
}

pub trait ExprView: Sized {
    fn view(&self) -> View<'_, Self>;
}

impl ExprView for HirExpr {
    fn view(&self) -> View<'_, Self> {
        use HirExprKind as K;
        match &self.kind {
            K::Name(n) => View::Name(n),
            K::Move { name } => View::Move(name),
            K::Lambda { params, body, .. } => View::Lambda(params, body),
            K::ClosureNew { captures, .. } => View::Closure(captures),
            _ => {
                let mut xs = Vec::new();
                crate::hir::walk_children(self, &mut |c| xs.push(c));
                View::Children(xs)
            }
        }
    }
}

impl ExprView for MirExpr {
    fn view(&self) -> View<'_, Self> {
        use MirExprKind as K;
        match &self.kind {
            K::Name(n) => View::Name(n),
            K::Move { name } => View::Move(name),
            K::Lambda { params, body, .. } => View::Lambda(params, body),
            K::ClosureNew { captures, .. } => View::Closure(captures),
            _ => View::Children(self.children()),
        }
    }
}

/// Capture analysis for a lifted body (a try body or a lambda body):
/// which enclosing variables (per `enclosing`) does the body read
/// (Name) or rebind (Assign/AugAssign target)? Body-locals (declared in
/// the body) are not captured. Returns (reads, rebinds).
pub fn capture_analysis<E: ExprView>(
    block: &MirBlock<E>,
    enclosing: &dyn Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    struct W<'a> {
        /// scope stack of body-local names (a `var` declared in a nested
        /// block shadows an enclosing name only within that block)
        scopes: Vec<std::collections::HashSet<String>>,
        reads: Vec<String>,
        rebinds: Vec<String>,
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
                && !self.reads.iter().any(|n| n == name)
            {
                self.reads.push(name.to_string());
            }
        }
        fn note_rebind(&mut self, name: &str) {
            if !self.is_local(name)
                && (self.enclosing)(name)
                && !self.rebinds.iter().any(|n| n == name)
            {
                self.rebinds.push(name.to_string());
            }
        }
        fn walk_stmts<E: ExprView>(&mut self, stmts: &[MirStmt<E>]) {
            for s in stmts {
                self.walk_stmt(s);
            }
        }
        fn walk_block<E: ExprView>(&mut self, block: &MirBlock<E>) {
            self.scopes.push(std::collections::HashSet::new());
            self.walk_stmts(&block.stmts);
            self.scopes.pop();
        }
        fn walk_stmt<E: ExprView>(&mut self, s: &MirStmt<E>) {
            match &s.kind {
                MirStmtKind::Let { name, value, .. } => {
                    self.walk_expr(value);
                    self.declare(name);
                }
                // `z = y`: `y` is read (an enclosing binding is
                // captured)
                MirStmtKind::BorrowRef { from, to, .. } => {
                    self.note_read(from);
                    self.declare(to);
                }
                // `z = move y`, `del y`: `y` is read (an enclosing
                // binding is captured)
                MirStmtKind::Move { from, to, .. } => {
                    self.note_read(from);
                    self.declare(to);
                }
                MirStmtKind::Del { name } => self.note_read(name),
                MirStmtKind::Assign { target, value } | MirStmtKind::AugAssign { target, value, .. } => {
                    if let View::Name(n) = target.view() {
                        self.note_rebind(n);
                    }
                    self.walk_expr(target);
                    self.walk_expr(value);
                }
                MirStmtKind::Expr { expr } => self.walk_expr(expr),
                MirStmtKind::If { cond, body, elifs, orelse } => {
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
                MirStmtKind::While { cond, body } => {
                    self.walk_expr(cond);
                    self.walk_block(body);
                }
                MirStmtKind::For { targets, iter, body, .. } => {
                    self.walk_expr(iter);
                    self.scopes.push(std::collections::HashSet::new());
                    for t in targets {
                        self.declare(t);
                    }
                    self.walk_stmts(&body.stmts);
                    self.scopes.pop();
                }
                MirStmtKind::Block { block } | MirStmtKind::Unsafe { body: block } => {
                    self.walk_block(block);
                }
                MirStmtKind::Try { body, handlers, orelse, finally } => {
                    self.walk_block(body);
                    for h in handlers {
                        self.scopes.push(std::collections::HashSet::new());
                        if let Some(n) = &h.name {
                            self.declare(n);
                        }
                        self.walk_stmts(&h.body.stmts);
                        self.scopes.pop();
                    }
                    if let Some(b) = orelse {
                        self.walk_block(b);
                    }
                    if let Some(b) = finally {
                        self.walk_block(b);
                    }
                }
                MirStmtKind::Return { value } => {
                    if let Some(e) = value {
                        self.walk_expr(e);
                    }
                }
                MirStmtKind::Raise { value } => self.walk_expr(value),
                MirStmtKind::Assert { test, msg } => {
                    self.walk_expr(test);
                    if let Some(m) = msg {
                        self.walk_expr(m);
                    }
                }
                MirStmtKind::Panic { msg } => {
                    if let Some(m) = msg {
                        self.walk_expr(m);
                    }
                }
                MirStmtKind::LetUnwrap { name, value, .. } => {
                    self.walk_expr(value);
                    self.declare(name);
                }
                _ => {}
            }
        }
        fn walk_expr<E: ExprView>(&mut self, e: &E) {
            match e.view() {
                View::Name(n) | View::Move(n) => self.note_read(n),
                View::Lambda(params, body) => {
                    // a nested lambda: its params are locals; its reads of
                    // enclosing scopes are reads of this body too
                    self.scopes.push(std::collections::HashSet::new());
                    for p in params {
                        self.declare(p);
                    }
                    self.walk_expr(body);
                    self.scopes.pop();
                }
                View::Closure(captures) => {
                    for c in captures {
                        self.note_read(c);
                    }
                }
                View::Children(xs) => {
                    for x in xs {
                        self.walk_expr(x);
                    }
                }
            }
        }
    }
    let mut w = W {
        scopes: vec![std::collections::HashSet::new()],
        reads: Vec::new(),
        rebinds: Vec::new(),
        enclosing,
    };
    w.walk_stmts(&block.stmts);
    (w.reads, w.rebinds)
}

/// Per-scope binding bookkeeping for the static drop list.
#[derive(Default)]
struct Scope {
    /// Bindings in declaration order (deduped).
    order: Vec<String>,
    /// Owned bindings (dropped at scope end).
    owned: HashSet<String>,
}

impl Scope {
    fn declare(&mut self, name: &str, owned: bool) {
        if !self.order.iter().any(|n| n == name) {
            self.order.push(name.to_string());
        }
        if owned {
            self.owned.insert(name.to_string());
        }
    }

    fn set_owned(&mut self, name: &str, owned: bool) {
        if owned {
            self.owned.insert(name.to_string());
        } else {
            self.owned.remove(name);
        }
    }

    /// The drop list: owned bindings in reverse declaration order.
    fn drops(&self) -> Vec<String> {
        self.order
            .iter()
            .rev()
            .filter(|n| self.owned.contains(*n))
            .cloned()
            .collect()
    }
}

/// `source.field`, read by a class pattern.
fn field_of(source: &HirExpr, field: &str, span: Span) -> HirExpr {
    HirExpr { kind: HirExprKind::Attr { value: Box::new(source.clone()), name: field.to_string() }, span }
}

/// Is `e` a field of a name path (`a.f`, `self.a.f`)?
fn is_field_path(e: &HirExpr) -> bool {
    fn path(e: &HirExpr) -> bool {
        match &e.kind {
            HirExprKind::Name(_) => true,
            HirExprKind::Attr { value, .. } => path(value),
            _ => false,
        }
    }
    matches!(&e.kind, HirExprKind::Attr { value, .. } if path(value))
}

/// A function's parameters other than `self` (`self`, `var self`,
/// `own self`, or the typed `self: T`): (name, default).
fn normal_params(f: &HirFunc) -> Vec<(String, Option<crate::ast::Expr>)> {
    f.params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, default, .. } if name != "self" => Some((name.clone(), default.clone())),
            _ => None,
        })
        .collect()
}

/// The declared types of `normal_params`, in the same order.
fn normal_param_types(f: &HirFunc) -> Vec<Option<TypeExpr>> {
    f.params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, ty, .. } if name != "self" => Some(ty.clone()),
            _ => None,
        })
        .collect()
}

fn collect_ref_methods(methods: &[HirStmt], out: &mut HashSet<String>) {
    for m in methods {
        if let HirStmtKind::FuncDef(f) = &m.kind {
            if matches!(f.ret, Some(TypeExpr::Ref(_))) {
                out.insert(f.name.clone());
            }
        }
    }
}

struct Lowerer<'t> {
    /// The scope stack: each block's bindings. The top is the current
    /// block (its drop list); the rest are enclosing scopes — rebind
    /// detection (`x = ...`) looks through all of them, matching the
    /// interpreter's environment chain.
    scopes: Vec<Scope>,
    /// in a function's body (a lambda's too)
    function: bool,
    /// Fresh-name counter (match subject temps, pattern payload temps).
    counter: usize,
    /// Lambdas lifted to top-level functions (`__lambda_N`), appended
    /// to the module after lowering.
    lifted: Vec<MirFunc<HirExpr>>,
    /// Fresh-name counter for lifted lambda functions.
    lambda_counter: usize,
    /// top-level functions returning `ref T` (their call results are borrows)
    ref_funcs: HashSet<String>,
    /// top-level function, or "Type.method" → its parameters other
    /// than `self` (name, default)
    func_params: std::collections::HashMap<String, Vec<(String, Option<crate::ast::Expr>)>>,
    /// the declared types of the parameters in `func_params` (a lifted
    /// default returns its parameter's type)
    param_types: std::collections::HashMap<String, Vec<Option<TypeExpr>>>,
    /// the default functions already lifted (`__default_f_y`)
    lifted_defaults: HashSet<String>,
    /// every class's field names, in declaration order (class patterns)
    class_fields: std::collections::HashMap<String, Vec<String>>,
    /// the checker's expression types (the receiver of a method call)
    types: Option<&'t crate::check::ExprTypes>,
    /// the `@copy` classes: a binding of one's variable is a copy, not a
    /// borrow (src/mir_copy.rs makes it)
    copy_classes: HashSet<String>,
    /// method names returning `ref T` on some class/enum
    ref_methods: HashSet<String>,
    /// Fresh-name counter for lifted nested functions (`__nested_N`).
    nested_counter: usize,
    /// the payload-less enum variants (`None`, a user enum's): a binding
    /// of one is a value built, not a borrow of a variable
    unit_variants: HashSet<String>,
    /// the functions with compile-time value parameters (`def f[K:
    /// int]`): lowered once per distinct value tuple, on demand
    value_fns: std::collections::HashMap<String, (HirFunc, Vec<(String, String)>)>,
    /// the instances asked for and not yet lowered (name, function,
    /// values), and every instance name asked for
    /// (and the type arguments of an instance its body needs at concrete
    /// types: `type_args_needed`)
    pending: Vec<(String, HirFunc, Vec<(String, String, ConstVal)>, TypeEnv)>,
    instances: HashSet<String>,
    /// the value parameters of the instance being lowered (each name
    /// lowers to its literal)
    value_env: std::collections::HashMap<String, (String, ConstVal)>,
    /// the classes with value parameters (`class Matrix[R: int, C:
    /// int]`): each value parameter's (position, name, type); an
    /// instance is the class `Matrix[2, 3]`, lowered on demand
    value_classes: std::collections::HashMap<String, (HirClass, Vec<(usize, String, String)>)>,
    pending_classes: Vec<(String, HirClass, Vec<(String, String, ConstVal)>)>,
    /// the generic functions and classes (type parameters, no value
    /// parameter): each is lowered as written (the boxed original other
    /// modules, the REPL and first-class uses call) and once per
    /// distinct type arguments a call or a constructor gives
    generic_fns: std::collections::HashMap<String, HirFunc>,
    /// the program's functions with an `Iterable[T]` parameter: lowered
    /// once per argument type at their calls, as well as as written
    iterable_fns: std::collections::HashMap<String, HirFunc>,
    generic_classes: std::collections::HashMap<String, HirClass>,
    /// the methods with type parameters of the classes, by class and
    /// method: lowered per instance at their calls' type arguments (a
    /// generic class's, into the class instance; the original stays, for
    /// a dynamic call)
    generic_methods: std::collections::HashMap<(String, String), HirFunc>,
    /// method instances asked for: the class, the instance's name, the
    /// method and its type arguments
    pending_methods: Vec<(String, String, HirFunc, TypeEnv)>,
    /// method instances lowered before their class instance
    orphan_methods: Vec<(String, Vec<MirStmt<HirExpr>>)>,
    /// the type arguments of the instance being lowered
    type_env: TypeEnv,
    /// the temporaries the lowering binds before their value (a
    /// try-expression's): their checked types, for the typing
    temp_types: std::collections::HashMap<String, crate::check::Type>,
    /// the lambdas the lowering builds for a bound method value (`b.shape`
    /// passed as a function), by span: the method's type without its
    /// receiver
    method_lambdas: std::collections::HashMap<Span, crate::check::Type>,
    /// the type instances asked for and not yet lowered
    pending_types: Vec<(String, HirFunc, TypeEnv)>,
    pending_type_classes: Vec<(String, HirClass, TypeEnv)>,
    /// every type instance lowered, for the typing (src/mir_typer.rs)
    type_instances: TypeInstances,
    /// the first instance asked for at a type past `MAX_INSTANCE_TYPE`
    /// (a generic that uses itself at a larger type argument): the
    /// lowering's error
    growing: Option<Unsupported>,
}

/// The deepest type argument an instance may have, and the most nodes
/// its type arguments may hold together. A generic function that calls
/// itself at a larger type argument (`def f[T](x: own T): f([move
/// x])`) asks for instances at ever deeper types, without end; finitely
/// many type constructors make every endless chain pass these bounds. A
/// type the program writes nests at most `parser::MAX_NESTING` deep,
/// and a few generic layers over it stay well within four times that.
const MAX_INSTANCE_DEPTH: usize = 4 * crate::parser::MAX_NESTING;
const MAX_INSTANCE_NODES: usize = 100_000;

/// Whether type arguments pass `MAX_INSTANCE_DEPTH` or
/// `MAX_INSTANCE_NODES`.
pub(crate) fn instance_types_too_large(args: &[crate::check::Type]) -> bool {
    fn walk(t: &crate::check::Type, depth: usize, nodes: &mut usize) -> bool {
        use crate::check::Type as T;
        *nodes += 1;
        if depth > MAX_INSTANCE_DEPTH || *nodes > MAX_INSTANCE_NODES {
            return true;
        }
        let d = depth + 1;
        match t {
            T::Simd(a, b) | T::Array(a, b) | T::Dict(a, b) | T::Result(a, b) | T::Variadic(a, b) => walk(a, d, nodes) || walk(b, d, nodes),
            T::List(a) | T::Set(a) | T::Option(a) | T::Task(a) | T::Future(a) | T::Ptr(a) | T::Ref(a) | T::MutRef(a) | T::Own(a) => walk(a, d, nodes),
            T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => ts.iter().any(|x| walk(x, d, nodes)),
            T::Function(ps, r) => ps.iter().any(|x| walk(x, d, nodes)) || walk(r, d, nodes),
            _ => false,
        }
    }
    let mut nodes = 0;
    args.iter().any(|t| walk(t, 1, &mut nodes))
}

/// The type arguments of an instance, by type parameter.
pub type TypeEnv = std::collections::HashMap<String, crate::check::Type>;

/// The type instances of a module's generic functions and classes: what
/// the typing substitutes in their bodies.
#[derive(Default)]
pub struct TypeInstances {
    /// a function instance (or a function lifted from one) → the generic
    /// function it instantiates (its checker signature) and its arguments
    pub fns: std::collections::HashMap<String, (String, TypeEnv)>,
    /// a class instance (`Pair[int, float]`) → its class, its type
    /// arguments in order, and them by parameter
    pub classes: std::collections::HashMap<String, (String, Vec<crate::check::Type>, TypeEnv)>,
}

/// The name of a generic function's instance at type arguments
/// (`biggest__int`): the backends call the runtime library's by it.
pub fn instance_name(fname: &str, args: &[crate::check::Type]) -> String {
    let shown: Vec<String> = args.iter().map(|t| crate::codegen::symbol(&crate::check::fmt_type(t))).collect();
    format!("{}__{}", fname, shown.join("_"))
}

/// The element type the runtime library's list operations are
/// instanced at: the list's, or `any` (boxes) when it is not known.
pub fn library_elem(t: &crate::check::Type) -> crate::check::Type {
    if is_concrete(t) && !half_float(t) {
        t.clone()
    } else {
        crate::check::Type::Any
    }
}

/// The type arguments the runtime library's dict operations are instanced
/// at for a dict of keys `k` and values `v`: each side's `library_elem`,
/// or boxes (`any`) on both sides when either is a half-precision float.
/// A literal, `dict()` and every typed reader (formatter, equality, copy)
/// take these, so they agree on the storage kinds a dict is built with.
pub fn dict_library_elems(k: &crate::check::Type, v: &crate::check::Type) -> Vec<crate::check::Type> {
    if half_float(k) || half_float(v) {
        vec![crate::check::Type::Any, crate::check::Type::Any]
    } else {
        vec![library_elem(k), library_elem(v)]
    }
}

/// A half-precision float: its lists stay the runtime's (no `ptr[T]`
/// of one in the compiled modes yet).
pub(crate) fn half_float(t: &crate::check::Type) -> bool {
    matches!(t, crate::check::Type::Num(crate::num::Num::F16 | crate::num::Num::BF16))
}

/// The element types of the ndarrays in a type, as the runtime library
/// instances them (a half-precision float's: boxes).
fn array_elems_of(t: &crate::check::Type, out: &mut Vec<crate::check::Type>) {
    use crate::check::Type as T;
    match t {
        T::Array(x, _) => {
            let e = library_elem(x);
            if is_concrete(x) && !out.contains(&e) {
                out.push(e);
            }
        }
        T::List(x) | T::Set(x) | T::Option(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => array_elems_of(x, out),
        T::Dict(a, b) | T::Result(a, b) => {
            array_elems_of(a, out);
            array_elems_of(b, out);
        }
        T::Tuple(ts) => ts.iter().for_each(|x| array_elems_of(x, out)),
        T::Function(ps, r) => {
            ps.iter().for_each(|x| array_elems_of(x, out));
            array_elems_of(r, out);
        }
        _ => {}
    }
}

/// The element types of the sets in a type the runtime library instances
/// its sets at (known, not a half-precision float).
fn set_elems_of(t: &crate::check::Type, out: &mut Vec<crate::check::Type>) {
    use crate::check::Type as T;
    let mut subs: Vec<&T> = Vec::new();
    match t {
        T::Set(x) => {
            if is_concrete(x) && !half_float(x) && !out.contains(x) {
                out.push((**x).clone());
            }
            subs.push(x);
        }
        T::List(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => subs.push(x),
        T::Dict(a, b) | T::Result(a, b) => subs.extend([&**a, &**b]),
        T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => subs.extend(ts.iter()),
        T::Function(ps, r) => {
            subs.extend(ps.iter());
            subs.push(r);
        }
        _ => {}
    }
    for x in subs {
        set_elems_of(x, out);
    }
}

/// The (key, value) types of the dicts in a type the runtime library
/// instances its dicts at (both known, neither a half-precision float).
fn dict_pairs(t: &crate::check::Type, out: &mut Vec<Vec<crate::check::Type>>) {
    use crate::check::Type as T;
    let mut subs: Vec<&T> = Vec::new();
    match t {
        T::Dict(k, v) => {
            if is_concrete(k) && is_concrete(v) && !half_float(k) && !half_float(v) {
                let kv = vec![(**k).clone(), (**v).clone()];
                if !out.contains(&kv) {
                    out.push(kv);
                }
            }
            subs.extend([&**k, &**v]);
        }
        T::List(x) | T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => subs.push(x),
        T::Result(a, b) => subs.extend([&**a, &**b]),
        T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => subs.extend(ts.iter()),
        T::Function(ps, r) => {
            subs.extend(ps.iter());
            subs.push(r);
        }
        _ => {}
    }
    for x in subs {
        dict_pairs(x, out);
    }
}

/// The element types of the lists in a type (a list of lists: both).
/// A higher-order method call's library instance (`xs.map(f)` on a
/// `list[int]` giving `list[str]`: `__list_map` at `[int, str]`): the
/// generic function and its type arguments, when every type is known.
pub(crate) fn higher_order_instance(e: &MirExpr) -> Option<(&'static str, Vec<crate::check::Type>)> {
    use crate::check::Type as T;
    let MirExprKind::Call { func, args, keywords } = &e.kind else { return None };
    let MirExprKind::Attr { value, name } = &func.kind else { return None };
    if !keywords.is_empty() {
        return None;
    }
    let recv = crate::codegen::strip_qual(value.ty.as_ref()?);
    let out = crate::codegen::strip_qual(e.ty.as_ref()?);
    let (f, ts): (&'static str, Vec<T>) = match (recv, name.as_str(), args.len(), out) {
        (T::List(t), "map", 1, T::List(u)) => ("__list_map", vec![(**t).clone(), (**u).clone()]),
        (T::List(t), "filter", 1, _) => ("__list_filter", vec![(**t).clone()]),
        (T::List(t), "fold", 2, a) => ("__list_fold", vec![(**t).clone(), a.clone()]),
        (T::Option(t), "map", 1, T::Option(u)) => ("__option_map", vec![(**t).clone(), (**u).clone()]),
        (T::Option(t), "and_then", 1, T::Option(u)) => ("__option_and_then", vec![(**t).clone(), (**u).clone()]),
        (T::Option(t), "or_else", 1, _) => ("__option_or_else", vec![(**t).clone()]),
        (T::Result(t, er), "map", 1, T::Result(u, _)) => ("__result_map", vec![(**t).clone(), (**er).clone(), (**u).clone()]),
        (T::Result(t, er), "map_err", 1, T::Result(_, f2)) => ("__result_map_err", vec![(**t).clone(), (**er).clone(), (**f2).clone()]),
        (T::Result(t, er), "and_then", 1, T::Result(u, _)) => ("__result_and_then", vec![(**t).clone(), (**er).clone(), (**u).clone()]),
        _ => return None,
    };
    (ts.iter().all(|t| is_concrete(t) && !half_float(t))).then_some((f, ts))
}

/// The scalar field types of the tuples in a type: a tuple box's field
/// is read at its type by the library's `__tuple_field` instance.
fn tuple_scalars(t: &crate::check::Type, out: &mut Vec<crate::check::Type>) {
    use crate::check::Type as T;
    match t {
        T::Tuple(ts) => {
            for x in ts {
                let x = crate::codegen::strip_qual(x);
                let r = crate::codegen::value_repr_of_type(x);
                if (r.is_basic() || matches!(r, crate::codegen::Repr::Fix(_))) && !half_float(x) && !out.contains(x) {
                    out.push(x.clone());
                }
                tuple_scalars(x, out);
            }
        }
        T::List(x) | T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => tuple_scalars(x, out),
        T::Dict(a, b) | T::Result(a, b) | T::Simd(a, b) | T::Array(a, b) => {
            tuple_scalars(a, out);
            tuple_scalars(b, out);
        }
        T::Class(_, ts) | T::Enum(_, ts) => ts.iter().for_each(|x| tuple_scalars(x, out)),
        T::Function(ps, r) => {
            ps.iter().for_each(|x| tuple_scalars(x, out));
            tuple_scalars(r, out);
        }
        _ => {}
    }
}

fn list_elems(t: &crate::check::Type, out: &mut Vec<crate::check::Type>) {
    use crate::check::Type as T;
    match t {
        T::List(x) => {
            if is_concrete(x) && !half_float(x) && !out.contains(x) {
                out.push((**x).clone());
            }
            list_elems(x, out);
        }
        T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => list_elems(x, out),
        T::Dict(a, b) | T::Result(a, b) | T::Simd(a, b) | T::Array(a, b) => {
            list_elems(a, out);
            list_elems(b, out);
        }
        T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => ts.iter().for_each(|x| list_elems(x, out)),
        T::Function(ps, r) => {
            ps.iter().for_each(|x| list_elems(x, out));
            list_elems(r, out);
        }
        _ => {}
    }
}

/// Is a type free of type parameters and inference variables (an
/// instance can be compiled at it)?
pub(crate) fn is_concrete(t: &crate::check::Type) -> bool {
    use crate::check::Type as T;
    match t {
        T::TypeParam(_) | T::Var(_) | T::Any | T::Never | T::Error(_) | T::Type | T::Variadic(..) => false,
        T::List(x) | T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ptr(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => is_concrete(x),
        T::Dict(a, b) | T::Result(a, b) | T::Simd(a, b) | T::Array(a, b) => is_concrete(a) && is_concrete(b),
        T::Tuple(ts) | T::Class(_, ts) | T::Enum(_, ts) => ts.iter().all(is_concrete),
        T::Function(ps, r) => ps.iter().all(is_concrete) && is_concrete(r),
        _ => true,
    }
}

/// The annotation that names a (concrete) type.
pub(crate) fn type_expr_of(t: &crate::check::Type) -> TypeExpr {
    use crate::check::Type as T;
    let name = |n: &str| TypeExpr::Name(n.to_string());
    let generic = |n: &str, args: Vec<TypeExpr>| {
        if args.is_empty() {
            TypeExpr::Name(n.to_string())
        } else {
            TypeExpr::Generic { name: n.to_string(), args }
        }
    };
    let one = |x: &T| type_expr_of(x);
    match t {
        T::Int => name("int"),
        T::Float => name("float"),
        T::Num(k) => name(k.name()),
        T::Bool => name("bool"),
        T::Str => name("str"),
        T::Char => name("char"),
        T::None => name("none"),
        T::Const(v) => TypeExpr::Const(*v),
        T::List(x) => generic("list", vec![one(x)]),
        T::Set(x) => generic("set", vec![one(x)]),
        T::Option(x) => generic("Option", vec![one(x)]),
        T::Task(x) => generic("Task", vec![one(x)]),
        T::Future(x) => generic("Future", vec![one(x)]),
        T::Ptr(x) => generic("ptr", vec![one(x)]),
        T::Dict(a, b) => generic("dict", vec![one(a), one(b)]),
        T::Result(a, b) => generic("Result", vec![one(a), one(b)]),
        T::Simd(a, b) => generic("simd", vec![one(a), one(b)]),
        T::Array(a, b) => generic("ndarray", vec![one(a), one(b)]),
        T::Tuple(ts) => TypeExpr::Tuple(ts.iter().map(type_expr_of).collect()),
        T::Class(n, ts) | T::Enum(n, ts) => generic(n, ts.iter().map(type_expr_of).collect()),
        T::Function(ps, r) => TypeExpr::Function {
            params: ps.iter().map(type_expr_of).collect(),
            throws: vec![],
            ret: if matches!(**r, T::None) { None } else { Some(Box::new(one(r))) },
        },
        T::Ref(x) => TypeExpr::Ref(Box::new(one(x))),
        T::MutRef(x) => TypeExpr::MutRef(Box::new(one(x))),
        T::Own(x) => TypeExpr::Own(Box::new(one(x))),
        T::TypeParam(n) => name(n),
        _ => name("any"),
    }
}

/// An annotation with an instance's type parameters replaced by its
/// arguments.
fn subst_type_expr(te: &TypeExpr, env: &TypeEnv) -> TypeExpr {
    let r = |x: &TypeExpr| Box::new(subst_type_expr(x, env));
    match te {
        TypeExpr::Name(n) => env.get(n).map(type_expr_of).unwrap_or_else(|| te.clone()),
        TypeExpr::Generic { name, args } => TypeExpr::Generic { name: name.clone(), args: args.iter().map(|a| subst_type_expr(a, env)).collect() },
        TypeExpr::Ref(x) => TypeExpr::Ref(r(x)),
        TypeExpr::MutRef(x) => TypeExpr::MutRef(r(x)),
        TypeExpr::Own(x) => TypeExpr::Own(r(x)),
        TypeExpr::Tuple(xs) => TypeExpr::Tuple(xs.iter().map(|x| subst_type_expr(x, env)).collect()),
        TypeExpr::Function { params, throws, ret } => TypeExpr::Function {
            params: params.iter().map(|x| subst_type_expr(x, env)).collect(),
            throws: throws.iter().map(|x| subst_type_expr(x, env)).collect(),
            ret: ret.as_ref().map(|x| r(x)),
        },
        TypeExpr::Const(_) | TypeExpr::Expr(_) => te.clone(),
        TypeExpr::Constrained { base, constraints } => TypeExpr::Constrained { base: r(base), constraints: constraints.clone() },
    }
}

/// A function's instance: its signature's type parameters replaced (its
/// body is typed through the instance's table entry).
/// Does a type mention the type parameter `p`?
pub(crate) fn type_has_param(t: &crate::check::Type, p: &str) -> bool {
    use crate::check::Type;
    match t {
        Type::TypeParam(n) => n == p,
        Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) | Type::Ptr(x) | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => {
            type_has_param(x, p)
        }
        Type::Dict(a, b) | Type::Result(a, b) | Type::Simd(a, b) | Type::Array(a, b) => type_has_param(a, p) || type_has_param(b, p),
        Type::Tuple(ts) | Type::Class(_, ts) | Type::Enum(_, ts) => ts.iter().any(|x| type_has_param(x, p)),
        Type::Function(ps, r) => ps.iter().any(|x| type_has_param(x, p)) || type_has_param(r, p),
        _ => false,
    }
}

/// Note the type parameters among `tps` a type holds as the lanes of a
/// simd behind a pointer (`ptr[simd[T, N]]`).
fn ptr_simd_params(t: &crate::check::Type, tps: &HashSet<String>, out: &mut HashSet<String>) {
    use crate::check::Type;
    match t {
        Type::Ptr(x) => {
            if let Type::Simd(lane, _) = &**x {
                if let Type::TypeParam(n) = &**lane {
                    if tps.contains(n) {
                        out.insert(n.clone());
                    }
                }
            }
            ptr_simd_params(x, tps, out)
        }
        Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => {
            ptr_simd_params(x, tps, out)
        }
        Type::Dict(a, b) | Type::Result(a, b) | Type::Simd(a, b) | Type::Array(a, b) => {
            ptr_simd_params(a, tps, out);
            ptr_simd_params(b, tps, out)
        }
        Type::Tuple(ts) | Type::Class(_, ts) | Type::Enum(_, ts) => ts.iter().for_each(|x| ptr_simd_params(x, tps, out)),
        Type::Function(ps, r) => {
            ps.iter().for_each(|x| ptr_simd_params(x, tps, out));
            ptr_simd_params(r, tps, out)
        }
        _ => {}
    }
}

/// Bind the type parameters among `want` that a parameter's type `p`
/// holds to what the argument's type `a` holds at their place.
fn bind_type_params(p: &crate::check::Type, a: &crate::check::Type, want: &HashSet<String>, env: &mut TypeEnv) {
    use crate::check::Type;
    let (p, a) = (crate::codegen::strip_qual(p), crate::codegen::strip_qual(a));
    match (p, a) {
        (Type::TypeParam(n), a) if want.contains(n) => {
            env.entry(n.clone()).or_insert_with(|| a.clone());
        }
        (Type::List(x), Type::List(y))
        | (Type::Set(x), Type::Set(y))
        | (Type::Option(x), Type::Option(y))
        | (Type::Ptr(x), Type::Ptr(y))
        | (Type::Task(x), Type::Task(y))
        | (Type::Future(x), Type::Future(y)) => bind_type_params(x, y, want, env),
        (Type::Dict(a1, b1), Type::Dict(a2, b2))
        | (Type::Result(a1, b1), Type::Result(a2, b2))
        | (Type::Simd(a1, b1), Type::Simd(a2, b2))
        | (Type::Array(a1, b1), Type::Array(a2, b2)) => {
            bind_type_params(a1, a2, want, env);
            bind_type_params(b1, b2, want, env)
        }
        (Type::Tuple(xs), Type::Tuple(ys)) => xs.iter().zip(ys).for_each(|(x, y)| bind_type_params(x, y, want, env)),
        (Type::Class(c, xs), Type::Class(d, ys)) | (Type::Enum(c, xs), Type::Enum(d, ys)) if c == d => {
            xs.iter().zip(ys).for_each(|(x, y)| bind_type_params(x, y, want, env))
        }
        (Type::Function(ps, r), Type::Function(qs, s)) => {
            ps.iter().zip(qs).for_each(|(x, y)| bind_type_params(x, y, want, env));
            bind_type_params(r, s, want, env)
        }
        _ => {}
    }
}

fn instance_func(f: &HirFunc, name: String, env: &TypeEnv) -> HirFunc {
    let params = f
        .params
        .iter()
        .map(|p| match &p.kind {
            ParamKind::Normal { name, ty, default } => Param {
                kind: ParamKind::Normal { name: name.clone(), ty: ty.as_ref().map(|t| subst_type_expr(t, env)), default: default.clone() },
            },
            _ => p.clone(),
        })
        .collect();
    HirFunc {
        name,
        type_params: f.type_params.iter().filter(|tp| !env.contains_key(&tp.name)).cloned().collect(),
        params,
        ret: f.ret.as_ref().map(|t| subst_type_expr(t, env)),
        throws: f.throws.iter().map(|t| subst_type_expr(t, env)).collect(),
        ..f.clone()
    }
}

/// A compile-time value (a value argument, a constant condition).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConstVal {
    Int(i128),
    Bool(bool),
}

/// A value argument as a type argument (`Matrix[2, 3]`'s `2`).
fn const_type(v: ConstVal) -> crate::check::Type {
    match v {
        ConstVal::Int(i) => crate::check::Type::Const(i),
        ConstVal::Bool(b) => crate::check::Type::Const(b as i128),
    }
}

/// The scalar type names a value parameter may have (`K: int`).
fn value_param_type(tp: &TypeParam) -> Option<String> {
    match tp.bounds.as_slice() {
        [TypeExpr::Name(n)]
            if matches!(n.as_str(), "int" | "int64" | "bool" | "char") || crate::num::Num::from_name(n).is_some_and(|k| k.is_int()) =>
        {
            Some(n.clone())
        }
        _ => None,
    }
}

/// A value parameter's literal at its declared type.
fn const_literal(ty: &str, v: ConstVal) -> HirExprKind {
    match (ty, v) {
        (_, ConstVal::Bool(b)) => HirExprKind::Bool(b),
        ("char", ConstVal::Int(c)) => HirExprKind::Char(char::from_u32(c as u32).unwrap_or('\0')),
        (t, ConstVal::Int(i)) => match crate::num::Num::from_name(t) {
            Some(k) => HirExprKind::NumLit(k, k.fit(i).unwrap_or(i as i64)),
            None => HirExprKind::Int(i),
        },
    }
}

fn mir_stmt(kind: MirStmtKind<HirExpr>, span: Span) -> MirStmt<HirExpr> {
    MirStmt { kind, span }
}

fn name_expr(name: &str, span: Span) -> HirExpr {
    HirExpr { kind: HirExprKind::Name(name.to_string()), span }
}

/// An expression that computes a fresh value (a call, an operation, a
/// collection literal): bound to a temporary, it moves nothing.
fn computed_value(e: &HirExpr) -> bool {
    matches!(
        e.kind,
        HirExprKind::Call { .. }
            | HirExprKind::BinOp { .. }
            | HirExprKind::UnaryOp { .. }
            | HirExprKind::Cond { .. }
            | HirExprKind::List(_)
            | HirExprKind::Tuple(_)
            | HirExprKind::Set(_)
            | HirExprKind::Dict(_)
            | HirExprKind::Await { .. }
            | HirExprKind::Propagate { .. }
    )
}

/// An expression whose evaluation runs no code: a name or a constant.
fn read_only(e: &HirExpr) -> bool {
    matches!(
        e.kind,
        HirExprKind::Name(_) | HirExprKind::Int(_) | HirExprKind::Float(_) | HirExprKind::NumLit(..) | HirExprKind::Str(_) | HirExprKind::Char(_) | HirExprKind::Bool(_) | HirExprKind::None
    )
}

/// Does a parameter own its value (dropped at scope end)? Mirrors the
/// interpreter's `param_owned` (the borrow checker is the authority).
fn param_owned(ty: &Option<TypeExpr>) -> bool {
    match ty {
        Some(TypeExpr::Own(_)) => true,
        Some(TypeExpr::Ref(_)) | Some(TypeExpr::MutRef(_)) => false,
        Some(TypeExpr::Name(n)) => matches!(n.as_str(), "int" | "float" | "str" | "bool" | "char"),
        _ => false,
    }
}

impl Lowerer<'_> {
    /// Does the expression not end (a call of a `-> Never` function)?
    fn is_never(&self, e: &HirExpr) -> bool {
        self.types.is_some_and(|t| t.is_never(e))
    }

    /// The declared result a function has here: none for `-> Never`.
    fn result_type(&self, ret: &Option<TypeExpr>) -> Option<TypeExpr> {
        match ret {
            Some(t) if self.types.is_some_and(|x| x.is_never_type(t)) => Some(TypeExpr::Name("none".to_string())),
            t => t.clone(),
        }
    }

    /// A branch of a conditional expression: one that does not end stands
    /// for a value of the other's type.
    fn lower_branch(&mut self, out: &mut Vec<MirStmt<HirExpr>>, e: &HirExpr) -> Result<HirExpr, Unsupported> {
        let x = self.lower_expr(out, e, false)?;
        if !self.is_never(e) {
            return Ok(x);
        }
        let func = Box::new(name_expr(NEVER_FN, e.span));
        Ok(HirExpr { kind: HirExprKind::Call { func, args: vec![x], keywords: vec![] }, span: e.span })
    }

    fn lower_block(&mut self, stmts: &[HirStmt]) -> Result<MirBlock<HirExpr>, Unsupported> {
        self.lower_block_in(stmts, Scope::default(), false)
    }

    fn lower_block_in(&mut self, stmts: &[HirStmt], scope: Scope, unwrap: bool) -> Result<MirBlock<HirExpr>, Unsupported> {
        self.scopes.push(scope);
        let mut out = Vec::new();
        for s in stmts {
            self.lower_stmt(&mut out, s, unwrap)?;
        }
        let scope = self.scopes.pop().unwrap();
        let drops = scope.drops();
        Ok(MirBlock { stmts: out, drops })
    }

    /// Is `name` bound in the current block's scope?
    fn in_current_scope(&self, name: &str) -> bool {
        self.scopes.last().map(|s| s.order.iter().any(|n| n == name)).unwrap_or(false)
    }

    /// Is `name` a local of the function being lowered, or of one around
    /// it (of a block, at the top level)? The module's own bindings are
    /// not: a closure reads them when it runs.
    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().skip(1).any(|s| s.order.iter().any(|n| n == name))
    }

    /// Is `name` bound in any scope on the stack (current or enclosing)?
    fn in_any_scope(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.order.iter().any(|n| n == name))
    }

    /// Declare a new binding in the current block's scope.
    fn declare(&mut self, name: &str, owned: bool) {
        if let Some(s) = self.scopes.last_mut() {
            s.declare(name, owned);
        }
    }

    /// Set whether the binding `name` (declared in the nearest scope on
    /// the stack that has it) owns its value.
    fn set_owned(&mut self, name: &str, owned: bool) {
        for s in self.scopes.iter_mut().rev() {
            if s.order.iter().any(|n| n == name) {
                s.set_owned(name, owned);
                return;
            }
        }
    }

    fn lower_stmt(&mut self, out: &mut Vec<MirStmt<HirExpr>>, stmt: &HirStmt, unwrap: bool) -> Result<(), Unsupported> {
        let span = stmt.span;
        let kind = match &stmt.kind {
            HirStmtKind::Binding { mutable, name, value, .. } => {
                let end = self.types.and_then(|t| t.closed_at_end(value));
                let value = self.lower_expr(out, value, true)?;
                if unwrap {
                    // a `with` scope: every binding binds the Ok value of
                    // a Result (an Err raises at the `with`)
                    self.declare(name, true);
                    let bind = MirStmtKind::LetUnwrap { mutable: *mutable, name: name.clone(), value };
                    match end {
                        Some(end) => {
                            out.push(mir_stmt(bind, span));
                            MirStmtKind::CloseAtEnd { name: name.clone(), end: name_expr(end, span) }
                        }
                        None => bind,
                    }
                } else if !*mutable && (if self.function { self.is_local(name) } else { self.in_any_scope(name) }) {
                    // `x = ...` assigns to the nearest enclosing binding;
                    // in a function one to the module's is an `Assign`
                    // already (src/module_vars.rs)
                    self.set_owned(name, !matches!(&value.kind, HirExprKind::Name(_)));
                    MirStmtKind::Assign { target: name_expr(name, span), value }
                } else if *mutable && self.in_current_scope(name) {
                    // `var x = ...` redeclares in the current scope (overwrite)
                    self.set_owned(name, !matches!(&value.kind, HirExprKind::Name(_)));
                    MirStmtKind::Let { mutable: true, name: name.clone(), value }
                } else {
                    // a new binding in the current scope (shadows any
                    // enclosing one)
                    match &value.kind {
                        HirExprKind::Name(from)
                            if (!self.unit_variants.contains(from) || self.in_any_scope(from))
                                && !self.copy_class_value(&value)
                                && !self.types.is_some_and(|t| t.is_widened(&value)) =>
                        {
                            // `x = y`: a shared borrow (Copy types have
                            // no drop/mutation, so borrowing them is
                            // indistinguishable from copying)
                            self.declare(name, false);
                            MirStmtKind::BorrowRef { mutable: *mutable, from: from.clone(), to: name.clone() }
                        }
                        HirExprKind::Move { name: from } => {
                            self.declare(name, true);
                            MirStmtKind::Move { mutable: *mutable, from: from.clone(), to: name.clone() }
                        }
                        _ => {
                            // a `-> ref T` call result is a borrow of the
                            // arguments, a place (`xs[0]`, `p.field`) a
                            // borrow of its owner: bound, but not owned
                            // (not dropped)
                            let owned = !self.is_ref_call(&value) && !is_place(&value);
                            self.declare(name, owned);
                            MirStmtKind::Let { mutable: *mutable, name: name.clone(), value: value.clone() }
                        }
                    }
                }
            }
            // a match expression's arm, a try expression's branch
            HirStmtKind::Assign { value, .. } if self.is_never(value) => {
                return self.lower_stmt(out, &HirStmt { kind: HirStmtKind::Expr { expr: value.clone() }, span: stmt.span }, false);
            }
            HirStmtKind::Assign { target, value } => {
                let target = self.lower_expr(out, target, true)?;
                let value = self.lower_expr(out, value, true)?;
                MirStmtKind::Assign { target, value }
            }
            HirStmtKind::AugAssign { target, op, value } if is_field_path(target) => {
                // `a.f += v` is `a.f = a.f + v`: the receiver is a name
                // path, so reading it twice has no effect of its own
                let sum = HirExpr {
                    kind: HirExprKind::BinOp { op: *op, l: Box::new(target.clone()), r: Box::new(value.clone()) },
                    span: value.span,
                };
                let target = self.lower_expr(out, target, true)?;
                let value = self.lower_expr(out, &sum, true)?;
                MirStmtKind::Assign { target, value }
            }
            HirStmtKind::AugAssign { target, op, value }
                if matches!(&target.kind, HirExprKind::Attr { value, .. } if !self.types.is_some_and(|t| t.get(value).is_some_and(|r| t.c_layouts.is(crate::codegen::strip_qual(r))))) =>
            {
                // `xs[i].f += v` is `xs[i].f = xs[i].f + v` with the
                // receiver evaluated once: bound to a temporary (a place
                // borrowed, a call's result owned), then a name path
                let HirExprKind::Attr { value: recv, name } = &target.kind else { unreachable!() };
                let recv = self.lower_expr(out, recv, true)?;
                self.counter += 1;
                let tmp = format!("{}{}", crate::mir_copy::PLACE_TEMP, self.counter);
                let owned = !self.is_ref_call(&recv) && !is_place(&recv);
                self.declare(&tmp, owned);
                out.push(mir_stmt(MirStmtKind::Let { mutable: true, name: tmp.clone(), value: recv }, target.span));
                let place = HirExpr {
                    kind: HirExprKind::Attr {
                        value: Box::new(HirExpr { kind: HirExprKind::Name(tmp), span: target.span }),
                        name: name.clone(),
                    },
                    span: target.span,
                };
                let sum = HirExpr {
                    kind: HirExprKind::BinOp { op: *op, l: Box::new(place.clone()), r: Box::new(value.clone()) },
                    span: value.span,
                };
                let target = self.lower_expr(out, &place, true)?;
                let value = self.lower_expr(out, &sum, true)?;
                MirStmtKind::Assign { target, value }
            }
            HirStmtKind::AugAssign { target, op, value } => {
                let target = self.lower_expr(out, target, true)?;
                let value = self.lower_expr(out, value, true)?;
                MirStmtKind::AugAssign { target, op: *op, value }
            }
            HirStmtKind::Del { name } => MirStmtKind::Del { name: name.clone() },
            // in an instance, an assert on the value parameters alone is
            // decided now: a failure is a compile error
            HirStmtKind::Assert { test, .. } if !self.value_env.is_empty() && self.const_eval(test).is_some() => {
                if self.const_eval(test) != Some(ConstVal::Bool(true)) {
                    let mut vals: Vec<String> = self
                        .value_env
                        .iter()
                        .map(|(n, (_, v))| format!("{} = {}", n, match v { ConstVal::Int(i) => i.to_string(), ConstVal::Bool(b) => b.to_string() }))
                        .collect();
                    vals.sort();
                    return Err(Unsupported {
                        message: format!("assert failed at compile time (with {})", vals.join(", ")),
                        at: Some(stmt.span),
                    });
                }
                return Ok(());
            }
            HirStmtKind::Assert { test, msg } => {
                let test = self.lower_expr(out, test, true)?;
                // the message is only evaluated on failure: no hoisting
                let msg = match msg {
                    Some(m) => Some(self.lower_expr(out, m, false)?),
                    None => None,
                };
                MirStmtKind::Assert { test, msg }
            }
            // `return exit(1)`
            HirStmtKind::Return { value: Some(e) } if self.is_never(e) => {
                return self.lower_stmt(out, &HirStmt { kind: HirStmtKind::Expr { expr: e.clone() }, span: stmt.span }, false);
            }
            HirStmtKind::Return { value } => {
                let value = match value {
                    Some(e) => Some(self.lower_expr(out, e, true)?),
                    None => None,
                };
                MirStmtKind::Return { value }
            }
            HirStmtKind::Raise { value } => {
                let value = self.lower_expr(out, value, true)?;
                MirStmtKind::Raise { value }
            }
            HirStmtKind::Panic { msg } => {
                let msg = match msg {
                    Some(m) => Some(self.lower_expr(out, m, true)?),
                    None => None,
                };
                MirStmtKind::Panic { msg }
            }
            HirStmtKind::Break => MirStmtKind::Break,
            HirStmtKind::Continue => MirStmtKind::Continue,
            HirStmtKind::Pass => MirStmtKind::Pass,
            HirStmtKind::Import { path, alias } => {
                MirStmtKind::Import { path: path.clone(), alias: alias.clone() }
            }
            HirStmtKind::ImportFrom { path, names } => {
                MirStmtKind::ImportFrom { path: path.clone(), names: names.clone() }
            }
            HirStmtKind::Expr { expr } if self.is_never(expr) => {
                let expr = self.lower_expr(out, expr, true)?;
                out.push(mir_stmt(MirStmtKind::Expr { expr }, stmt.span));
                let msg = HirExpr { kind: HirExprKind::Str(RETURNED.to_string()), span: stmt.span };
                MirStmtKind::Panic { msg: Some(msg) }
            }
            HirStmtKind::Expr { expr } => {
                let expr = self.lower_expr(out, expr, true)?;
                MirStmtKind::Expr { expr }
            }
            HirStmtKind::FuncDef(f) => {
                // A top-level function (or a method): lower it in place.
                // A nested function (inside a function body): lift it to
                // a top-level `__nested_N` function (params = captured
                // enclosing variables + the function's params) and bind
                // the name to a closure (ClosureNew). A recursive nested
                // function (the name is captured) is passed through —
                // the interpreter handles it via environment capture;
                // the compiled backends reject it.
                if self.scopes.len() <= 1 {
                    MirStmtKind::FuncDef(self.lower_func(f)?)
                } else {
                self.nested_counter += 1;
                let nested_name = format!("__nested{}", self.nested_counter);
                // lower the body with the function's params as locals
                let body = self.lower_body_with_params(&f.body, &f.params, &f.name, matches!(f.ret, Some(TypeExpr::Ref(_))))?;
                // capture analysis over the lowered body: names read
                // that are bound in an enclosing scope (the function's
                // own params are excluded; the function's own name is
                // captured iff the body references it — recursion)
                let param_names: Vec<String> = f
                    .params
                    .iter()
                    .filter_map(|p| match &p.kind {
                        ParamKind::Normal { name, .. } => Some(name.clone()),
                        _ => None,
                    })
                    .collect();
                let fname = f.name.clone();
                let (reads, _rebinds) = capture_analysis(&body, &|n| {
                    n == fname
                        || (!param_names.iter().any(|p| p == n) && self.is_local(n))
                });
                if reads.iter().any(|n| n == &f.name) {
                    // recursive: pass through (the interpreter handles it
                    // via environment capture)
                    MirStmtKind::FuncDef(MirFunc {
                        name: f.name.clone(),
                        type_params: f.type_params.clone(),
                        params: f.params.clone(),
                        ret: self.result_type(&f.ret),
                        throws: f.throws.clone(),
                        doc: f.doc.clone(),
                        body,
                        is_async: f.is_async,
                        is_export: f.is_export,
                        decorators: f.decorators.clone(),
                        sig: None,
                    })
                } else {
                // the lifted function: params = captures + the function's
                // params (captures are shared borrows — by value)
                let mut fparams = Vec::new();
                for c in &reads {
                    fparams.push(Param {
                        kind: ParamKind::Normal {
                            name: c.clone(),
                            ty: Some(TypeExpr::Ref(Box::new(TypeExpr::Name("any".to_string())))),
                            default: None,
                        },
                    });
                }
                fparams.extend(f.params.clone());
                self.lifted.push(MirFunc {
                    name: nested_name.clone(),
                    type_params: vec![],
                    params: fparams,
                    ret: self.result_type(&f.ret),
                    throws: f.throws.clone(),
                    doc: None,
                    body,
                    is_async: false,
                    is_export: false,
                    decorators: vec![],
                    sig: None,
                });
                // bind the name to a closure
                MirStmtKind::Let {
                    mutable: false,
                    name: f.name.clone(),
                    value: HirExpr {
                        kind: HirExprKind::ClosureNew {
                            func: nested_name,
                            captures: reads,
                            move_: false,
                        },
                        span: stmt.span,
                    },
                }
                }
                }
            }
            HirStmtKind::ClassDef(c) => {
                let mut methods = Vec::new();
                for m in &c.methods {
                    self.lower_stmt(&mut methods, m, false)?;
                }
                let def = ClassDef {
                    name: c.name.clone(),
                    type_params: c.type_params.clone(),
                    doc: c.doc.clone(),
                    fields: c.fields.clone(),
                    decorators: c.decorators.clone(),
                    methods: vec![],
                };
                MirStmtKind::ClassDef(MirClass { def, methods })
            }
            HirStmtKind::EnumDef(e) => {
                let mut methods = Vec::new();
                for m in &e.methods {
                    self.lower_stmt(&mut methods, m, false)?;
                }
                let def = EnumDef {
                    name: e.name.clone(),
                    type_params: e.type_params.clone(),
                    doc: e.doc.clone(),
                    variants: e.variants.clone(),
                    methods: vec![],
                    decorators: e.decorators.clone(),
                };
                MirStmtKind::EnumDef(MirEnum { def, methods })
            }
            HirStmtKind::TraitDef(t) => MirStmtKind::TraitDef(t.clone()),
            HirStmtKind::OperatorDef { op, params, ret, throws, doc, body, decorators } => {
                let body = self.lower_body_with_params(body, params, "operator", matches!(ret, Some(TypeExpr::Ref(_))))?;
                MirStmtKind::OperatorDef {
                    op: *op,
                    params: params.clone(),
                    ret: ret.clone(),
                    throws: throws.clone(),
                    doc: doc.clone(),
                    body,
                    decorators: decorators.clone(),
                }
            }
            HirStmtKind::If { cond, body, elifs, orelse } => {
                let cond = self.lower_expr(out, cond, true)?;
                let body = self.lower_block(body)?;
                let mut out_elifs = Vec::new();
                for (c, b) in elifs {
                    out_elifs.push((self.lower_expr(out, c, true)?, self.lower_block(b)?));
                }
                let orelse = match orelse {
                    Some(b) => Some(self.lower_block(b)?),
                    None => None,
                };
                MirStmtKind::If { cond, body, elifs: out_elifs, orelse }
            }
            HirStmtKind::While { cond, body } => {
                // the condition is re-evaluated: no hoisting inside it
                let cond = self.lower_expr(out, cond, false)?;
                let body = self.lower_block(body)?;
                MirStmtKind::While { cond, body }
            }
            HirStmtKind::For { targets, mutable, iter, body } => {
                let iter = self.lower_expr(out, iter, true)?;
                // loop targets are owned bindings of the body scope
                let mut bscope = Scope::default();
                for t in targets {
                    bscope.declare(t, true);
                }
                let body = self.lower_block_in(body, bscope, false)?;
                MirStmtKind::For { targets: targets.clone(), mutable: *mutable, iter, body }
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                // passed through; the compiled backends lift the body into
                // a Result-returning inner function (the interpreter uses
                // signals)
                let body = self.lower_block(body)?;
                let mut out_handlers = Vec::new();
                for h in handlers {
                    out_handlers.push(MirHandler {
                        ty: h.ty.clone(),
                        name: h.name.clone(),
                        body: self.lower_block(&h.body)?,
                    });
                }
                let orelse = match orelse {
                    Some(b) => Some(self.lower_block(b)?),
                    None => None,
                };
                let finally = match finally {
                    Some(b) => Some(self.lower_block(b)?),
                    None => None,
                };
                MirStmtKind::Try { body, handlers: out_handlers, orelse, finally }
            }
            HirStmtKind::Match { expr, cases, .. } => {
                // desugar to a "matched" flag + one If per case:
                //   var __matched = false
                //   let __m = <subject>
                //   if !__matched && <pattern1>: <bind1> if <guard1>: <body1> __matched = true
                //   if !__matched && <pattern2>: <bind2> <body2> __matched = true
                //   ...
                //   if !__matched: panic("non-exhaustive match")
                // The flag makes overlapping patterns run only the first
                // matching case (like the interpreter's case loop); the
                // bindings live in the case body (child scope) so the
                // guard sees them and they don't leak.
                self.counter += 1;
                let tmp = format!("__match{}", self.counter);
                let flag = format!("__matched{}", self.counter);
                let tmp_span = expr.span;
                // the flag: a mutable bool in the enclosing scope
                self.declare(&flag, true);
                out.push(mir_stmt(
                    MirStmtKind::Let {
                        mutable: true,
                        name: flag.clone(),
                        value: HirExpr { kind: HirExprKind::Bool(false), span: tmp_span },
                    },
                    tmp_span,
                ));
                // bind the subject once (shared if it is a name, owned
                // otherwise — mirroring `x = ...` binding semantics)
                let subject = self.lower_expr(out, expr, true)?;
                match &subject.kind {
                    HirExprKind::Name(from) => {
                        self.declare(&tmp, false);
                        out.push(mir_stmt(
                            MirStmtKind::BorrowRef { mutable: false, from: from.clone(), to: tmp.clone() },
                            tmp_span,
                        ));
                    }
                    HirExprKind::Move { name: from } => {
                        self.declare(&tmp, true);
                        out.push(mir_stmt(
                            MirStmtKind::Move { mutable: false, from: from.clone(), to: tmp.clone() },
                            tmp_span,
                        ));
                    }
                    _ => {
                        self.declare(&tmp, true);
                        out.push(mir_stmt(
                            MirStmtKind::Let { mutable: false, name: tmp.clone(), value: subject },
                            tmp_span,
                        ));
                    }
                }
                let subject_ref = || name_expr(&tmp, tmp_span);
                let not_matched = || HirExpr {
                    kind: HirExprKind::Not(Box::new(name_expr(&flag, tmp_span))),
                    span: tmp_span,
                };
                for case in cases {
                    let pat_cond = self.match_cond(&case.pattern, subject_ref(), tmp_span)?;
                    let cond = HirExpr {
                        kind: HirExprKind::BoolOp {
                            op: crate::ast::BoolOp::And,
                            values: vec![not_matched(), pat_cond],
                        },
                        span: tmp_span,
                    };
                    // the case body: pattern bindings first (shared,
                    // non-owned — like the interpreter's `define`), then
                    // the case's own statements, then the flag set
                    let mut scope = Scope::default();
                    let mut bind_stmts = Vec::new();
                    self.match_bindings(&case.pattern, subject_ref(), &mut scope, &mut bind_stmts, tmp_span)?;
                    let body = self.lower_block_in(&case.body, scope, false)?;
                    // the "matched" block: the case's statements + flag
                    // set (runs only when the pattern — and guard — match)
                    let mut matched_stmts = body.stmts.clone();
                    matched_stmts.push(mir_stmt(
                        MirStmtKind::Assign {
                            target: name_expr(&flag, tmp_span),
                            value: HirExpr { kind: HirExprKind::Bool(true), span: tmp_span },
                        },
                        tmp_span,
                    ));
                    // the outer block: the bindings, then either the
                    // matched block directly or a guard If wrapping it
                    // (the guard sees the bindings)
                    let mut outer_stmts = bind_stmts;
                    let outer_drops;
                    match &case.guard {
                        Some(g) => {
                            let g = self.lower_expr(out, g, true)?;
                            outer_stmts.push(mir_stmt(
                                MirStmtKind::If {
                                    cond: g,
                                    body: MirBlock { stmts: matched_stmts, drops: body.drops.clone() },
                                    elifs: vec![],
                                    orelse: None,
                                },
                                tmp_span,
                            ));
                            outer_drops = vec![];
                        }
                        None => {
                            outer_stmts.extend(matched_stmts);
                            outer_drops = body.drops.clone();
                        }
                    }
                    out.push(mir_stmt(
                        MirStmtKind::If {
                            cond,
                            body: MirBlock { stmts: outer_stmts, drops: outer_drops },
                            elifs: vec![],
                            orelse: None,
                        },
                        tmp_span,
                    ));
                }
                // no case matched: panic (RuntimeError: non-exhaustive match)
                out.push(mir_stmt(
                    MirStmtKind::If {
                        cond: not_matched(),
                        body: MirBlock {
                            stmts: vec![mir_stmt(
                                MirStmtKind::Panic {
                                    msg: Some(HirExpr {
                                        kind: HirExprKind::Str(NO_CASE.to_string()),
                                        span: tmp_span,
                                    }),
                                },
                                tmp_span,
                            )],
                            drops: vec![],
                        },
                        elifs: vec![],
                        orelse: None,
                    },
                    tmp_span,
                ));
                // the desugared statements were pushed to `out` directly;
                // produce a no-op kind (pushed as a Pass)
                MirStmtKind::Pass
            }
            HirStmtKind::Extern { abi, fns } => {
                MirStmtKind::Extern { abi: abi.clone(), fns: fns.clone() }
            }
            HirStmtKind::Unsafe { body } => {
                let body = self.lower_block(body)?;
                MirStmtKind::Unsafe { body }
            }
            HirStmtKind::Block { stmts, unwrap_results, .. } => {
                let block = self.lower_block_in(stmts, Scope::default(), *unwrap_results)?;
                MirStmtKind::Block { block }
            }
        };
        out.push(mir_stmt(kind, span));
        Ok(())
    }

    /// Whether an instance of `name` at these type arguments is past
    /// `MAX_INSTANCE_DEPTH` or `MAX_INSTANCE_NODES`; the first such is
    /// kept as the lowering's error (`growing`).
    fn too_large(&mut self, name: &str, args: &[crate::check::Type]) -> bool {
        if !instance_types_too_large(args) {
            return false;
        }
        if self.growing.is_none() {
            let mut shown = crate::check::fmt_type(&crate::check::Type::Class(name.to_string(), args.to_vec()));
            if shown.chars().count() > 120 {
                shown = format!("{}...", shown.chars().take(120).collect::<String>());
            }
            self.growing = Some(unsupported(&format!(
                "`{}` is asked for at ever larger type arguments (`{}`): a generic function or method that calls itself at a larger type argument (`f([x])` in `def f[T](x: own T)`) has no finite set of instances (one is made per type argument)",
                name, shown
            )));
        }
        true
    }

    /// Lower the instances asked for (lowering one may ask for more).
    fn drain_instances(&mut self, stmts: &mut Vec<MirStmt<HirExpr>>) -> Result<(), Unsupported> {
        loop {
            if let Some(e) = self.growing.take() {
                return Err(e);
            }
            if let Some((class, name, f, env)) = self.pending_methods.pop() {
                let saved = std::mem::replace(&mut self.type_env, env.clone());
                let lifted = self.lifted.len();
                let inst = instance_func(&f, name, &env);
                let mut lowered = Vec::new();
                let r = self.lower_stmt(&mut lowered, &HirStmt { kind: HirStmtKind::FuncDef(inst), span: Span::default() }, false);
                self.note_lifted(lifted);
                self.type_env = saved;
                r?;
                // into its class, beside the method it instantiates
                let owner = stmts.iter_mut().find_map(|s| match &mut s.kind {
                    MirStmtKind::ClassDef(c) if c.def.name == class => Some(c),
                    _ => None,
                });
                match owner {
                    Some(c) => c.methods.extend(lowered),
                    // its class instance is lowered later in the drain
                    None => self.orphan_methods.push((class, lowered)),
                }
                continue;
            }
            if let Some((name, c, env)) = self.pending_type_classes.pop() {
                let saved = std::mem::replace(&mut self.type_env, env.clone());
                let lifted = self.lifted.len();
                let methods = c
                    .methods
                    .iter()
                    .map(|m| match &m.kind {
                        HirStmtKind::FuncDef(f) => HirStmt { kind: HirStmtKind::FuncDef(instance_func(f, f.name.clone(), &env)), span: m.span },
                        _ => m.clone(),
                    })
                    .collect();
                let inst = HirClass {
                    name,
                    type_params: vec![],
                    fields: c.fields.iter().map(|f| Field { name: f.name.clone(), ty: subst_type_expr(&f.ty, &env), private: f.private, default: f.default.clone(), span: f.span }).collect(),
                    methods,
                    ..c
                };
                let r = self.lower_stmt(stmts, &HirStmt { kind: HirStmtKind::ClassDef(inst), span: Span::default() }, false);
                self.note_lifted(lifted);
                self.type_env = saved;
                r?;
                continue;
            }
            if let Some((name, f, env)) = self.pending_types.pop() {
                let saved = std::mem::replace(&mut self.type_env, env.clone());
                let lifted = self.lifted.len();
                let inst = instance_func(&f, name, &env);
                let r = self.lower_stmt(stmts, &HirStmt { kind: HirStmtKind::FuncDef(inst), span: Span::default() }, false);
                self.note_lifted(lifted);
                self.type_env = saved;
                r?;
                continue;
            }
            if let Some((name, c, values)) = self.pending_classes.pop() {
                let saved = std::mem::take(&mut self.value_env);
                self.value_env = values.iter().map(|(n, t, v)| (n.clone(), (t.clone(), *v))).collect();
                let inst = HirClass {
                    name,
                    type_params: c.type_params.iter().filter(|tp| value_param_type(tp).is_none()).cloned().collect(),
                    ..c
                };
                let r = self.lower_stmt(stmts, &HirStmt { kind: HirStmtKind::ClassDef(inst), span: Span::default() }, false);
                self.value_env = saved;
                r?;
                continue;
            }
            let Some((name, f, values, types)) = self.pending.pop() else {
                if let Some(e) = self.growing.take() {
                    return Err(e);
                }
                break;
            };
            let saved = std::mem::take(&mut self.value_env);
            self.value_env = values.iter().map(|(n, t, v)| (n.clone(), (t.clone(), *v))).collect();
            // an instance at type arguments too: its types substituted
            let saved_types = std::mem::replace(&mut self.type_env, types.clone());
            let lifted = self.lifted.len();
            let f = if types.is_empty() { f } else { instance_func(&f, name.clone(), &types) };
            let inst = HirFunc {
                name,
                type_params: f.type_params.iter().filter(|tp| value_param_type(tp).is_none()).cloned().collect(),
                ..f
            };
            let r = self.lower_stmt(stmts, &HirStmt { kind: HirStmtKind::FuncDef(inst), span: Span::default() }, false);
            self.note_lifted(lifted);
            self.type_env = saved_types;
            self.value_env = saved;
            r?;
        }
        for (class, lowered) in std::mem::take(&mut self.orphan_methods) {
            let owner = stmts.iter_mut().find_map(|s| match &mut s.kind {
                MirStmtKind::ClassDef(c) if c.def.name == class => Some(c),
                _ => None,
            });
            match owner {
                Some(c) => c.methods.extend(lowered),
                None => return Err(Unsupported { message: format!("no class `{}` for a method instance", class), at: None }),
            }
        }
        Ok(())
    }

    /// The runtime library's list operations not yet instanced at an
    /// element type of a list the typed module uses.
    fn library_instances_wanted(&self, m: &MirModule) -> Vec<(String, Vec<crate::check::Type>)> {
        if !self.generic_fns.contains_key(LIST_OPS[0]) {
            return vec![];
        }
        use crate::check::Type;
        let mut elems: Vec<Type> = Vec::new();
        let mut pairs: Vec<Vec<Type>> = Vec::new();
        let mut set_elems: Vec<Type> = Vec::new();
        let mut array_elems: Vec<Type> = Vec::new();
        // the scalar fields of the tuples (read from a tuple box)
        let mut tuple_fields: Vec<Type> = Vec::new();
        // `set(it)`: (the iterable's type, the element type)
        let mut set_froms: Vec<Vec<Type>> = Vec::new();
        // `list(it)`: (the iterable's type, the element type)
        let mut froms: Vec<Vec<Type>> = Vec::new();
        // runtime/std/fmt.pat's formatters and `__str_of`, by instance
        let mut fmts: Vec<(String, Vec<Type>)> = Vec::new();
        let has_fmt = self.generic_fns.contains_key("__fmt_list");
        let mut fmt_of = |t: Option<&Type>, str_of: bool, fmts: &mut Vec<(String, Vec<Type>)>| {
            let Some(t) = t else { return };
            let t = crate::codegen::strip_qual(t);
            if str_of {
                fmts.push(("__str_of".to_string(), vec![library_elem(t)]));
            }
            fmt_demand(t, fmts);
        };
        // `xs *= n` of a list: `__list_repeat` (src/mir_lib.rs)
        for s in &m.stmts {
            crate::mir_expr::each_stmt(s, &mut |s| {
                if let MirStmtKind::AugAssign { op: crate::ast::BinOp::Mul, target, .. } = &s.kind {
                    if let Some(Type::List(t)) = target.ty.as_ref().map(crate::codegen::strip_qual).filter(|t| is_concrete(t)) {
                        fmts.push(("__list_repeat".to_string(), vec![library_elem(t)]));
                    }
                }
            });
        }
        let has_sync = self.generic_fns.contains_key("__sync_get");
        crate::mir_expr::each_expr(m, &mut |e| {
            // runtime/std/sync.pat's, at every std.sync type a value has
            if has_sync {
                if let Some(t) = e.ty.as_ref() {
                    sync_instances(crate::codegen::strip_qual(t), &mut fmts);
                }
            }
            // runtime/core/value.pat's comparisons and copies, by instance
            match &e.kind {
                MirExprKind::Compare { ops, operands } if ops.len() == 1 && operands.len() == 2 => {
                    let t = operands[0].ty.as_ref().map(crate::codegen::strip_qual);
                    match ops[0] {
                        crate::ast::CompOp::Eq | crate::ast::CompOp::NotEq => {
                            if let Some(f) = t.and_then(eq_instance) {
                                fmts.push(f);
                            }
                        }
                        crate::ast::CompOp::In | crate::ast::CompOp::NotIn => {
                            match operands[1].ty.as_ref().map(crate::codegen::strip_qual) {
                                Some(Type::List(x)) => fmts.push(("__list_has".to_string(), vec![library_elem(x)])),
                                // an iterator (a class or an enum with `next`)
                                Some(s @ (Type::Class(..) | Type::Enum(..))) if is_concrete(s) => {
                                    if let Some(x) = operands[0].ty.as_ref().map(crate::codegen::strip_qual).filter(|x| is_concrete(x)) {
                                        fmts.push(("__iter_has".to_string(), vec![s.clone(), x.clone()]));
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                MirExprKind::Call { .. } if higher_order_instance(e).is_some() => {
                    if let Some((f, ts)) = higher_order_instance(e) {
                        if self.generic_fns.contains_key(f) {
                            fmts.push((f.to_string(), ts));
                        }
                    }
                }
                MirExprKind::Call { func, args, .. } => match (&func.kind, args.as_slice()) {
                    (MirExprKind::Name(n), [a, _]) if n == "__eq_value" || n == "__equal" => {
                        if let Some(f) = a.ty.as_ref().map(crate::codegen::strip_qual).and_then(eq_instance) {
                            fmts.push(f);
                        }
                    }
                    (MirExprKind::Name(n), [x]) if n == "__clone" => {
                        if let Some(f) = x.ty.as_ref().map(crate::codegen::strip_qual).and_then(clone_instance) {
                            fmts.push(f);
                        }
                    }
                    // `x.clone()` of a program's class or enum, of a
                    // dict, a set, an Option, a Result or a tuple
                    (MirExprKind::Attr { value, name }, []) if name == "clone" => {
                        if let Some(f @ (_, _)) = value
                            .ty
                            .as_ref()
                            .map(crate::codegen::strip_qual)
                            .filter(|t| matches!(t, Type::Class(..) | Type::Enum(..) | Type::Dict(..) | Type::Set(..) | Type::Option(..) | Type::Result(..) | Type::Tuple(..)))
                            .and_then(clone_instance)
                        {
                            fmts.push(f);
                        }
                    }
                    // `e.message()` of a builtin error
                    (MirExprKind::Attr { value, name }, []) if name == "message" => {
                        if let Some(t @ Type::Error(_)) = value.ty.as_ref().map(crate::codegen::strip_qual) {
                            fmts.push(("__error_message".to_string(), vec![t.clone()]));
                        }
                    }
                    // a list's method: its operation at the element type
                    (MirExprKind::Attr { value, name }, args) if let Some(op) = list_method_op(name, args.len()) => {
                        if let Some(Type::List(x)) = value.ty.as_ref().map(crate::codegen::strip_qual) {
                            fmts.push((op.to_string(), vec![library_elem(x)]));
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            if has_fmt {
                match &e.kind {
                    MirExprKind::Display { expr } => fmt_of(expr.ty.as_ref(), true, &mut fmts),
                    MirExprKind::Call { func, args, .. } => match (&func.kind, args.as_slice()) {
                        (MirExprKind::Name(n), [_, x]) if n == "__fmt_value" => fmt_of(x.ty.as_ref(), false, &mut fmts),
                        (MirExprKind::Name(n), [x]) if n == "str" => fmt_of(x.ty.as_ref(), true, &mut fmts),
                        (MirExprKind::Name(n), xs) if n == "print" || n == "eprint" => {
                            for x in xs {
                                fmt_of(x.ty.as_ref(), false, &mut fmts);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            // `xs * n`, `n * xs` of a list (runtime/core/list.pat)
            if let MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l, r } = &e.kind {
                for x in [l, r] {
                    if let Some(Type::List(t)) = x.ty.as_ref().map(crate::codegen::strip_qual) {
                        fmts.push(("__list_repeat".to_string(), vec![library_elem(t)]));
                    }
                }
            }
            if let MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e: x } = &e.kind {
                if let Some(Type::Array(t, _)) = x.ty.as_ref().map(crate::codegen::strip_qual) {
                    fmts.push(("__array_neg".to_string(), vec![library_elem(t)]));
                }
            }
            if let Some(t) = &e.ty {
                array_elems_of(t, &mut array_elems);
                tuple_scalars(t, &mut tuple_fields);
                list_elems(t, &mut elems);
                dict_pairs(t, &mut pairs);
                set_elems_of(t, &mut set_elems);
            }
            if let (MirExprKind::Call { func, args, .. }, Some(Type::Set(elem))) = (&e.kind, &e.ty) {
                if let (MirExprKind::Name(n), [it]) = (&func.kind, args.as_slice()) {
                    if let Some(s) = it.ty.as_ref().map(|t| library_elem(crate::codegen::strip_qual(t))) {
                        let pair = vec![s, library_elem(elem)];
                        if n == "set" && !set_froms.contains(&pair) {
                            set_froms.push(pair);
                        }
                    }
                }
            }
            if let (MirExprKind::Call { func, args, .. }, Some(Type::List(elem))) = (&e.kind, &e.ty) {
                if let (MirExprKind::Name(n), [it]) = (&func.kind, args.as_slice()) {
                    if let Some(s) = it.ty.as_ref().map(|t| library_elem(crate::codegen::strip_qual(t))) {
                        let pair = vec![s, library_elem(elem)];
                        if n == "list" && !froms.contains(&pair) {
                            froms.push(pair);
                        }
                    }
                }
            }
        });
        let mut out = Vec::new();
        let mut want = |f: &str, args: Vec<Type>, out: &mut Vec<(String, Vec<Type>)>| {
            if !self.instances.contains(&instance_name(f, &args)) {
                out.push((f.to_string(), args));
            }
        };
        for t in elems {
            for f in LIST_OPS {
                want(f, vec![t.clone()], &mut out);
            }
        }
        if self.generic_fns.contains_key(ARRAY_OPS[0]) {
            for t in array_elems {
                for f in ARRAY_OPS {
                    want(f, vec![t.clone()], &mut out);
                }
            }
        }
        for kv in pairs {
            for f in DICT_OPS {
                want(f, kv.clone(), &mut out);
            }
        }
        if self.generic_fns.contains_key(SET_OPS[0]) {
            for t in set_elems {
                for f in SET_OPS {
                    want(f, vec![t.clone()], &mut out);
                }
            }
            for pair in set_froms {
                want("__set_from", pair, &mut out);
            }
            want("__set_new", vec![Type::Any], &mut out);
            want("__set_push", vec![Type::Any], &mut out);
            want("__set_add", vec![Type::Any], &mut out);
        }
        // a list or dict of elements not known statically: boxes
        want("__list_new", vec![Type::Any], &mut out);
        want("__list_append", vec![Type::Any], &mut out);
        if self.generic_fns.contains_key(DICT_OPS[0]) {
            want("__dict_new", vec![Type::Any, Type::Any], &mut out);
            want("__dict_put", vec![Type::Any, Type::Any], &mut out);
        }
        for pair in froms {
            want("__list_from", pair, &mut out);
        }
        if self.generic_fns.contains_key("__tuple_field") {
            for t in tuple_fields {
                want("__tuple_field", vec![t], &mut out);
            }
        }
        for (f, args) in fmts {
            // a type's formatter is instanced only when the program has
            // it (a runtime type, `Mutex[int]`, has none)
            if (f.starts_with("__fmt_type__") || f.starts_with("__clone_type__") || f.starts_with("__tuple")) && !self.generic_fns.contains_key(&f) {
                continue;
            }
            want(&f, args, &mut out);
        }
        out.dedup();
        out
    }

    /// The functions lifted while lowering a type instance (from the
    /// `lifted` length before it) are typed with its arguments.
    fn note_lifted(&mut self, from: usize) {
        if self.type_env.is_empty() {
            return;
        }
        for f in &self.lifted[from..] {
            self.type_instances.fns.insert(f.name.clone(), (f.name.clone(), self.type_env.clone()));
        }
    }

    /// The type arguments a generic call or constructor gives, in the
    /// instance being lowered, when they are all known.
    fn concrete(&self, ts: &[crate::check::Type]) -> Option<Vec<crate::check::Type>> {
        let ts: Vec<crate::check::Type> = ts.iter().map(|t| crate::mir_typer::subst(t, &self.type_env)).collect();
        ts.iter().all(is_concrete).then_some(ts)
    }

    /// The instance of a generic function a call names (asked for once:
    /// lowered after the module); None when its type arguments are not
    /// all known here (the call is the original's).
    fn type_fn_instance(&mut self, fname: &str, call: &HirExpr) -> Option<String> {
        let values = self.types?.values(call)?;
        // the runtime library has only instances: an argument not known
        // here is `any` (boxes)
        let args = if fname.starts_with("__") {
            values.iter().map(|t| library_elem(&crate::mir_typer::subst(t, &self.type_env))).collect()
        } else {
            self.concrete(values)?
        };
        self.type_fn_instance_of(fname, args)
    }

    /// The instance of a function with `Iterable[T]` parameters for the
    /// types of a call's arguments (`total__list_int_`), asked for once;
    /// None when one is not known here, or two of one `Iterable[T]`
    /// differ (the call is the original's). Its environment maps each
    /// `Iterable[T]` to its argument's type (mir_typer::subst).
    fn iterable_instance(&mut self, fname: &str, args: &[HirExpr]) -> Option<String> {
        let f = self.iterable_fns.get(fname)?.clone();
        let positions = iterable_params(self.types, fname)?;
        let mut env = TypeEnv::new();
        let mut shown = Vec::new();
        for (i, it) in positions {
            let a = args.get(i)?;
            let t = crate::mir_typer::subst(self.types?.get(a)?, &self.type_env);
            let t = crate::codegen::strip_qual(&t).clone();
            if !is_concrete(&t) || matches!(&t, crate::check::Type::Class(n, _) if n == "Iterable") {
                return None;
            }
            let key = iterable_key(&crate::mir_typer::subst(&it, &self.type_env));
            if env.get(&key).is_some_and(|u| u != &t) {
                return None;
            }
            env.insert(key, t.clone());
            shown.push(t);
        }
        if self.too_large(fname, &shown) {
            return None;
        }
        let inst = instance_name(fname, &shown);
        if self.instances.insert(inst.clone()) {
            if let Some(p) = self.func_params.get(fname).cloned() {
                self.func_params.insert(inst.clone(), p);
            }
            if let Some(p) = self.param_types.get(fname).cloned() {
                self.param_types.insert(inst.clone(), p);
            }
            if self.ref_funcs.contains(fname) {
                self.ref_funcs.insert(inst.clone());
            }
            self.type_instances.fns.insert(inst.clone(), (fname.to_string(), env.clone()));
            self.pending_types.push((inst.clone(), f, env));
        }
        Some(inst)
    }

    /// The instance of a class's method with type parameters a call
    /// names, asked for once (lowered after the module, into its class);
    /// None when the receiver is not such a class or the type arguments
    /// are not all known here.
    fn method_instance(&mut self, value: &HirExpr, name: &str, call: &HirExpr) -> Option<String> {
        if self.generic_methods.is_empty() {
            return None;
        }
        let vt = crate::mir_typer::subst(self.types?.get(value)?, &self.type_env);
        let (base_class, class_args) = match crate::codegen::strip_qual(&vt) {
            crate::check::Type::Class(n, a) => (n.clone(), a.clone()),
            _ => return None,
        };
        let f = self.generic_methods.get(&(base_class.clone(), name.to_string()))?.clone();
        let args = self.concrete(self.types?.values(call)?)?;
        if args.len() != f.type_params.len() || self.too_large(&format!("{}.{}", base_class, name), &args) {
            return None;
        }
        // a generic class's: into its instance, under its type arguments
        let mut env = TypeEnv::new();
        let class = if class_args.is_empty() {
            base_class.clone()
        } else {
            let class_args = self.concrete(&class_args)?;
            let c = self.generic_classes.get(&base_class)?;
            env.extend(c.type_params.iter().map(|tp| tp.name.clone()).zip(class_args.iter().cloned()));
            self.type_class_instance_of(&base_class, class_args)?
        };
        let inst = instance_name(name, &args);
        let key = format!("{}.{}", class, inst);
        if self.instances.insert(key.clone()) {
            env.extend(f.type_params.iter().map(|tp| tp.name.clone()).zip(args));
            let base = format!("{}.{}", base_class, name);
            if let Some(p) = self.func_params.get(&base).cloned() {
                self.func_params.insert(key.clone(), p);
            }
            if let Some(p) = self.param_types.get(&base).cloned() {
                self.param_types.insert(key.clone(), p);
            }
            if self.ref_methods.contains(name) {
                self.ref_methods.insert(inst.clone());
            }
            self.type_instances.fns.insert(key, (base, env.clone()));
            self.pending_methods.push((class, inst.clone(), f, env));
        }
        Some(inst)
    }

    /// The instances of the generic classes' `default` a builtin's
    /// default holds (a tuple's elements: `(C[int], int)`), asked for.
    fn default_instances(&mut self, t: &crate::check::Type) {
        match t {
            crate::check::Type::Tuple(ts) => ts.iter().for_each(|t| self.default_instances(t)),
            crate::check::Type::Class(n, args) | crate::check::Type::Enum(n, args) if !args.is_empty() => {
                self.type_fn_instance_of(&format!("{}.default", n), args.clone());
            }
            _ => {}
        }
    }

    /// The instance of a generic function at these (concrete) type
    /// arguments, asked for once.
    fn type_fn_instance_of(&mut self, fname: &str, args: Vec<crate::check::Type>) -> Option<String> {
        let f = self.generic_fns.get(fname)?.clone();
        if args.len() != f.type_params.len() || self.too_large(fname, &args) {
            return None;
        }
        let inst = instance_name(fname, &args);
        if self.instances.insert(inst.clone()) {
            let env: TypeEnv = f.type_params.iter().map(|tp| tp.name.clone()).zip(args).collect();
            if let Some(p) = self.func_params.get(fname).cloned() {
                self.func_params.insert(inst.clone(), p);
            }
            if let Some(p) = self.param_types.get(fname).cloned() {
                self.param_types.insert(inst.clone(), p);
            }
            if self.ref_funcs.contains(fname) {
                self.ref_funcs.insert(inst.clone());
            }
            self.type_instances.fns.insert(inst.clone(), (fname.to_string(), env.clone()));
            self.pending_types.push((inst.clone(), f, env));
        }
        Some(inst)
    }

    /// The instance of a generic class a constructor call builds (its
    /// type, `Pair[int, float]`, names it); None when its type arguments
    /// are not all known here.
    fn type_class_instance(&mut self, cname: &str, call: &HirExpr) -> Option<String> {
        let args = match self.types?.get(call)? {
            crate::check::Type::Class(_, args) => self.concrete(args)?,
            _ => return None,
        };
        self.type_class_instance_of(cname, args)
    }

    /// The instance of a generic class at these (concrete) type
    /// arguments, asked for once.
    fn type_class_instance_of(&mut self, cname: &str, args: Vec<crate::check::Type>) -> Option<String> {
        let c = self.generic_classes.get(cname)?.clone();
        if args.len() != c.type_params.len() || self.too_large(cname, &args) {
            return None;
        }
        let inst = crate::check::fmt_type(&crate::check::Type::Class(cname.to_string(), args.clone()));
        if self.instances.insert(inst.clone()) {
            let env: TypeEnv = c.type_params.iter().map(|tp| tp.name.clone()).zip(args.iter().cloned()).collect();
            let keys: Vec<(String, Vec<(String, Option<crate::ast::Expr>)>)> = self
                .func_params
                .iter()
                .filter(|(k, _)| *k == cname || k.starts_with(&format!("{}.", cname)))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (k, p) in keys {
                self.func_params.insert(format!("{}{}", inst, &k[cname.len()..]), p);
            }
            if let Some(f) = self.class_fields.get(cname).cloned() {
                self.class_fields.insert(inst.clone(), f);
            }
            self.type_instances.classes.insert(inst.clone(), (cname.to_string(), args, env.clone()));
            self.pending_type_classes.push((inst.clone(), c, env));
        }
        Some(inst)
    }

    /// The type arguments a function with value parameters is instanced
    /// at, besides its values: those of its type parameters its body
    /// needs concrete (a `ptr[simd[T, N]]`'s T: its lanes' width), as the
    /// call's arguments give them. Empty for any other function, and
    /// where an argument does not give them all (the instance stays
    /// generic over its types).
    fn type_args_needed(&self, fname: &str, f: &HirFunc, args: &[HirExpr]) -> TypeEnv {
        let Some(types) = self.types else { return TypeEnv::new() };
        let needed = self.types_needed(fname, f, &mut HashSet::new());
        if needed.is_empty() {
            return TypeEnv::new();
        }
        let sig = types.generic_sig(fname).or_else(|| types.name_type(fname));
        let Some(crate::check::Type::Function(ps, _)) = sig else { return TypeEnv::new() };
        let mut env = TypeEnv::new();
        for (p, a) in ps.iter().zip(args) {
            if let Some(t) = types.get(a) {
                bind_type_params(p, &crate::mir_typer::subst(t, &self.type_env), &needed, &mut env);
            }
        }
        if needed.iter().all(|n| env.get(n).is_some_and(is_concrete)) {
            env.retain(|n, _| needed.contains(n));
            env
        } else {
            TypeEnv::new()
        }
    }

    /// The type parameters of a function with value parameters its body
    /// needs concrete: a `ptr[simd[T, N]]`'s T in its signature or the
    /// type of an expression of its body, and those its arguments to
    /// another such function hold (`visiting`: the functions on the way,
    /// a recursion's).
    fn types_needed(&self, fname: &str, f: &HirFunc, visiting: &mut HashSet<String>) -> HashSet<String> {
        let mut needed = HashSet::new();
        let Some(types) = self.types else { return needed };
        let tps: HashSet<String> = f.type_params.iter().filter(|tp| value_param_type(tp).is_none()).map(|tp| tp.name.clone()).collect();
        if tps.is_empty() || !visiting.insert(fname.to_string()) {
            return needed;
        }
        if let Some(crate::check::Type::Function(ps, r)) = types.generic_sig(fname).or_else(|| types.name_type(fname)) {
            ps.iter().for_each(|t| ptr_simd_params(t, &tps, &mut needed));
            ptr_simd_params(r, &tps, &mut needed);
        }
        crate::hir::stmts_expr_where(&f.body, &mut |e| {
            if let Some(t) = types.get(e) {
                ptr_simd_params(t, &tps, &mut needed);
            }
            if let HirExprKind::Call { func, args, .. } = &e.kind {
                let callee = match &func.kind {
                    HirExprKind::Name(g) => Some(g),
                    HirExprKind::Index { value, .. } => match &value.kind {
                        HirExprKind::Name(g) => Some(g),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some((g, (gf, _))) = callee.and_then(|g| self.value_fns.get(g).map(|v| (g, v))) {
                    if !self.types_needed(g, gf, visiting).is_empty() {
                        for a in args {
                            if let Some(t) = types.get(a) {
                                needed.extend(tps.iter().filter(|p| type_has_param(t, p)).cloned());
                            }
                        }
                    }
                }
            }
            false
        });
        visiting.remove(fname);
        needed
    }

    /// The instance of a function with value parameters for these values
    /// (asked for once: lowered after the module).
    fn fn_instance(&mut self, fname: &str, f: HirFunc, values: Vec<(String, String, ConstVal)>, types: TypeEnv) -> String {
        let mut suffix: Vec<String> = values
            .iter()
            .map(|(_, _, v)| match v {
                ConstVal::Int(i) if *i < 0 => format!("n{}", -i),
                ConstVal::Int(i) => i.to_string(),
                ConstVal::Bool(b) => (*b as u8).to_string(),
            })
            .collect();
        // the type arguments, in type-parameter order
        for tp in &f.type_params {
            if let Some(t) = types.get(&tp.name) {
                suffix.push(crate::codegen::symbol(&crate::check::fmt_type(t)));
            }
        }
        let inst = format!("{}__{}", fname, suffix.join("_"));
        if self.instances.insert(inst.clone()) {
            if let Some(p) = self.func_params.get(fname).cloned() {
                self.func_params.insert(inst.clone(), p);
            }
            if let Some(p) = self.param_types.get(fname).cloned() {
                self.param_types.insert(inst.clone(), p);
            }
            let mut env: TypeEnv = values.iter().map(|(n, _, v)| (n.clone(), const_type(*v))).collect();
            env.extend(types.iter().map(|(n, t)| (n.clone(), t.clone())));
            self.type_instances.fns.insert(inst.clone(), (fname.to_string(), env));
            self.pending.push((inst.clone(), f, values, types));
        }
        inst
    }

    /// The instance of a class with value parameters a constructor call
    /// builds: its type's values (in an instance, a value parameter of
    /// the enclosing one stands for its value), the class named by them.
    fn class_instance(
        &mut self,
        cname: &str,
        c: &HirClass,
        vps: &[(usize, String, String)],
        call: &HirExpr,
    ) -> Result<String, Unsupported> {
        use crate::check::Type;
        let unknown = || Unsupported {
            message: format!(
                "the value parameters of `{}` are not known here: annotate the binding (`var m: {}[...] = {}(...)`)",
                cname, cname, cname
            ),
            at: Some(call.span),
        };
        let args = match self.types.and_then(|t| t.get(call)) {
            Some(Type::Class(_, args)) => args.clone(),
            _ => return Err(unknown()),
        };
        let mut values = Vec::new();
        for (pos, pname, pty) in vps {
            let v = match args.get(*pos) {
                Some(Type::Const(v)) => ConstVal::Int(*v),
                Some(Type::TypeParam(p)) => self.value_env.get(p).map(|(_, v)| *v).ok_or_else(unknown)?,
                _ => return Err(unknown()),
            };
            values.push((pname.clone(), pty.clone(), v));
        }
        let shown: Vec<String> = values
            .iter()
            .map(|(_, _, v)| match v {
                ConstVal::Int(i) => i.to_string(),
                ConstVal::Bool(b) => b.to_string(),
            })
            .collect();
        let inst = format!("{}[{}]", cname, shown.join(", "));
        if self.instances.insert(inst.clone()) {
            for key in [cname.to_string()] {
                if let Some(p) = self.func_params.get(&key).cloned() {
                    self.func_params.insert(inst.clone(), p);
                }
            }
            if let Some(f) = self.class_fields.get(cname).cloned() {
                self.class_fields.insert(inst.clone(), f);
            }
            let env: TypeEnv = values.iter().map(|(n, _, v)| (n.clone(), const_type(*v))).collect();
            let args = c.type_params.iter().map(|tp| env.get(&tp.name).cloned().unwrap_or_else(|| Type::TypeParam(tp.name.clone()))).collect();
            self.type_instances.classes.insert(inst.clone(), (cname.to_string(), args, env));
            let methods: Vec<(String, Vec<(String, Option<crate::ast::Expr>)>)> = self
                .func_params
                .iter()
                .filter(|(k, _)| k.starts_with(&format!("{}.", cname)))
                .map(|(k, v)| (k[cname.len() + 1..].to_string(), v.clone()))
                .collect();
            for (m, p) in methods {
                self.func_params.insert(format!("{}.{}", inst, m), p);
            }
            self.pending_classes.push((inst.clone(), c.clone(), values));
        }
        Ok(inst)
    }

    /// The value of a constant expression (literals, the instance's value
    /// parameters, arithmetic, comparisons, boolean operators), if it is
    /// one.
    fn const_eval(&self, e: &HirExpr) -> Option<ConstVal> {
        use ConstVal::*;
        Some(match &e.kind {
            HirExprKind::Int(i) => Int(*i),
            HirExprKind::Bool(b) => Bool(*b),
            HirExprKind::Char(c) => Int(*c as i128),
            HirExprKind::NumLit(k, b) if k.is_int() => Int(k.value(*b)),
            HirExprKind::Name(n) => self.value_env.get(n)?.1,
            HirExprKind::UnaryOp { op, e } => match (op, self.const_eval(e)?) {
                (UnOp::Neg, Int(i)) => Int(-i),
                (UnOp::Pos, Int(i)) => Int(i),
                (UnOp::BitNot, Int(i)) => Int(!i),
                _ => return None,
            },
            HirExprKind::Not(e) => match self.const_eval(e)? {
                Bool(b) => Bool(!b),
                _ => return None,
            },
            HirExprKind::BinOp { op, l, r } => match (self.const_eval(l)?, self.const_eval(r)?) {
                (Int(a), Int(b)) => Int(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div if b != 0 => a / b,
                    BinOp::FloorDiv if b != 0 => crate::num::floor_div(a, b),
                    BinOp::Mod if b != 0 => crate::num::floor_mod(a, b),
                    BinOp::Pow if (0..128).contains(&b) => a.checked_pow(b as u32)?,
                    BinOp::BitAnd => a & b,
                    BinOp::BitOr => a | b,
                    BinOp::BitXor => a ^ b,
                    BinOp::Shl if (0..64).contains(&b) => a << b,
                    BinOp::Shr if (0..64).contains(&b) => a >> b,
                    _ => return None,
                }),
                _ => return None,
            },
            HirExprKind::BoolOp { op, values } => {
                let mut acc = matches!(op, BoolOp::And);
                for v in values {
                    let Bool(b) = self.const_eval(v)? else { return None };
                    acc = if matches!(op, BoolOp::And) { acc && b } else { acc || b };
                }
                Bool(acc)
            }
            HirExprKind::Compare { ops, operands } => {
                let vals: Vec<ConstVal> = operands.iter().map(|o| self.const_eval(o)).collect::<Option<_>>()?;
                let mut all = true;
                for (i, op) in ops.iter().enumerate() {
                    let (a, b) = (vals[i], vals[i + 1]);
                    let r = match (a, b) {
                        (Int(a), Int(b)) => match op {
                            CompOp::Eq => a == b,
                            CompOp::NotEq => a != b,
                            CompOp::Lt => a < b,
                            CompOp::LtEq => a <= b,
                            CompOp::Gt => a > b,
                            CompOp::GtEq => a >= b,
                            _ => return None,
                        },
                        (Bool(a), Bool(b)) => match op {
                            CompOp::Eq => a == b,
                            CompOp::NotEq => a != b,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    all = all && r;
                }
                Bool(all)
            }
            _ => return None,
        })
    }

    /// The fixed-width type the checker gave a literal, if any.
    fn literal_num(&self, e: &HirExpr) -> Option<crate::num::Num> {
        match self.types?.get(e)? {
            crate::check::Type::Num(k) => Some(*k),
            _ => None,
        }
    }

    /// A method of a class or an enum taken without its call (`b.shape`
    /// passed as a function): its receiver, its name and its parameter
    /// types. None for a field (one holding a function is a value) and for
    /// any other attribute.
    fn method_value(&self, expr: &HirExpr) -> Option<(HirExpr, String, Vec<crate::check::Type>)> {
        let HirExprKind::Attr { value, name } = &expr.kind else { return None };
        let types = self.types?;
        let crate::check::Type::Function(ps, _) = types.get(expr)? else { return None };
        let is_method = |key: &str| matches!(types.generic_sig(key).or_else(|| types.name_type(key)), Some(crate::check::Type::Function(..)));
        if !self.method_key(value, name, is_method).is_some_and(|k| is_method(&k)) {
            return None;
        }
        Some(((**value).clone(), name.clone(), ps.clone()))
    }

    /// `recv.m` as a function value: the receiver evaluated once, here,
    /// and a lambda `lambda a0, ..: recv.m(a0, ..)` capturing it.
    fn lower_method_value(
        &mut self,
        out: &mut Vec<MirStmt<HirExpr>>,
        expr: &HirExpr,
        recv: &HirExpr,
        method: &str,
        ps: &[crate::check::Type],
        hoist: bool,
    ) -> Result<HirExpr, Unsupported> {
        let span = expr.span;
        // a receiver other than a name: a temporary holds its value
        let (held, bind) = match &recv.kind {
            HirExprKind::Name(_) if !self.types.is_some_and(|t| t.is_moved(recv)) => (recv.clone(), None),
            _ => {
                self.counter += 1;
                let tmp = format!("__mrecv{}", self.counter);
                if let Some(t) = self.types.and_then(|t| t.get(recv)).map(|t| crate::mir_typer::subst(t, &self.type_env)).filter(is_concrete) {
                    self.temp_types.insert(tmp.clone(), t);
                }
                let b = HirStmt { kind: HirStmtKind::Binding { mutable: false, name: tmp.clone(), ty: None, value: recv.clone() }, span: recv.span };
                (name_expr(&tmp, recv.span), Some(b))
            }
        };
        let params: Vec<String> = (0..ps.len()).map(|i| format!("__marg{}", i)).collect();
        let call = HirExpr {
            kind: HirExprKind::Call {
                func: Box::new(HirExpr { kind: HirExprKind::Attr { value: Box::new(held), name: method.to_string() }, span }),
                args: params.iter().map(|p| name_expr(p, span)).collect(),
                keywords: vec![],
            },
            span,
        };
        let lambda = HirExpr { kind: HirExprKind::Lambda { params, var_params: vec![], body: Box::new(call), move_: false }, span };
        if let Some(t) = self.types.and_then(|t| t.get(expr)) {
            self.method_lambdas.insert(span, t.clone());
        }
        match bind {
            Some(b) => {
                let block = HirExpr { kind: HirExprKind::Block { stmts: vec![b], value: Box::new(lambda) }, span };
                self.lower_expr(out, &block, hoist)
            }
            None => self.lower_expr(out, &lambda, hoist),
        }
    }

    /// The parameter-table key of a call's callee: a top-level
    /// function (not shadowed by a local), or a method of a receiver
    /// whose class or enum the checker knows ("Type.method").
    fn callee_key(&self, func: &HirExpr) -> Option<String> {
        match &func.kind {
            HirExprKind::Name(n) if !self.in_any_scope(n) => Some(n.clone()),
            HirExprKind::Attr { value, name } => self.method_key(value, name, |k| self.func_params.contains_key(k)),
            _ => None,
        }
    }

    /// The "Type.method" key of method `name` called on `value`: the
    /// receiver's class or enum, seen through references and, until
    /// `known` accepts the key, through an Arc/Rc or a lock guard (the
    /// checker's std.sync deref: the method is the inner value's). In a
    /// generic function's instance, a receiver of a type parameter's type
    /// is the argument's. The last key tried when none is known.
    fn method_key(&self, value: &HirExpr, name: &str, known: impl Fn(&str) -> bool) -> Option<String> {
        let mut t = crate::mir_typer::subst(self.types?.get(value)?, &self.type_env);
        loop {
            while let crate::check::Type::Ref(i) | crate::check::Type::MutRef(i) | crate::check::Type::Own(i) = t {
                t = *i;
            }
            let key = match &t {
                crate::check::Type::Class(c, _) | crate::check::Type::Enum(c, _) => Some(format!("{}.{}", c, name)),
                _ => None,
            };
            // the wrapper's own methods (`clone`, a guard's `get`/`set`)
            // come first, as in the checker
            if key.as_deref().is_some_and(&known) || crate::check::sigs::builtin_method(&t, name).is_some() {
                return key;
            }
            match crate::check::sigs::sync_deref(&t) {
                Some((inner, _)) => t = inner,
                None => return key,
            }
        }
    }

    /// Is this a call of a value whose class has a `Call` impl (the
    /// `__call` method)?
    fn calls_instance(&self, func: &HirExpr) -> bool {
        let Some(mut t) = self.types.and_then(|ty| ty.get(func)) else { return false };
        while let crate::check::Type::Ref(i) | crate::check::Type::MutRef(i) | crate::check::Type::Own(i) = t {
            t = i;
        }
        match t {
            crate::check::Type::Class(c, _) | crate::check::Type::Enum(c, _) => {
                self.func_params.contains_key(&format!("{}.__call", c))
            }
            _ => false,
        }
    }

    /// Does this call pass keyword arguments or omit parameters of a
    /// function or method with a known parameter list?
    fn needs_normalizing(&self, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)]) -> bool {
        let Some(key) = self.callee_key(func) else { return false };
        match self.func_params.get(&key) {
            Some(ps) => !keywords.is_empty() || args.len() < ps.len(),
            None => false,
        }
    }

    /// A call with keyword arguments or omitted parameters, as a
    /// positional call: each keyword argument in its parameter's
    /// position, each omitted parameter given its default (the
    /// default's expression, evaluated at the call). Keyword arguments
    /// are therefore evaluated in parameter order. The compiled
    /// backends pass exactly the declared parameters; this is how every
    /// mode supports defaults and keywords alike, on functions and
    /// methods.
    fn normalize_call(&mut self, func: &HirExpr, args: &[HirExpr], keywords: &[(String, HirExpr)], span: Span) -> Result<HirExpr, Unsupported> {
        let n = self.callee_key(func).expect("normalized calls have a callee key");
        let ps = self.func_params[&n].clone();
        let mut slots: Vec<Option<HirExpr>> = vec![None; ps.len()];
        for (i, a) in args.iter().enumerate() {
            if i >= slots.len() {
                return Err(unsupported(&format!("too many arguments to `{}`", n)));
            }
            slots[i] = Some(a.clone());
        }
        for (k, v) in keywords {
            let Some(i) = ps.iter().position(|(pn, _)| pn == k) else {
                return Err(unsupported(&format!("`{}` has no parameter `{}`", n, k)));
            };
            if slots[i].is_some() {
                return Err(unsupported(&format!("`{}` is given twice in a call of `{}`", k, n)));
            }
            slots[i] = Some(v.clone());
        }
        let mut full = Vec::new();
        for (i, (slot, (pn, default))) in slots.into_iter().zip(ps.iter()).enumerate() {
            match (slot, default) {
                (Some(e), _) => full.push(e),
                (None, Some(d)) => {
                    // a literal default is inlined (typed by inference);
                    // any other expression runs through the lifted
                    // `__default_f_p` function, once per call site's need
                    if Self::literal_default(d) {
                        let e = crate::hir::lower_standalone_expr(d)
                            .map_err(|e| unsupported(&format!("default of `{}`: {}", pn, e.message)))?;
                        full.push(e);
                    } else {
                        let fname = self.lift_default(&n, i, pn, d)?;
                        full.push(HirExpr {
                            kind: HirExprKind::Call { func: Box::new(name_expr(&fname, span)), args: vec![], keywords: vec![] },
                            span,
                        });
                    }
                }
                (None, None) => return Err(unsupported(&format!("missing argument `{}` to `{}`", pn, n))),
            }
        }
        Ok(HirExpr {
            kind: HirExprKind::Call { func: Box::new(func.clone()), args: full, keywords: vec![] },
            span,
        })
    }

    /// Is a parameter's default a literal (inlined at each call site)?
    /// Containers of literals count, so `xs: list[int] = []` is inlined.
    fn literal_default(d: &crate::ast::Expr) -> bool {
        use crate::ast::ExprKind as K;
        match &d.kind {
            K::Int(_) | K::Float(_) | K::Str { .. } | K::Bool(_) | K::Char(_) => true,
            K::Paren(inner) => Self::literal_default(inner),
            K::UnaryOp { op: crate::ast::UnOp::Neg, operand } => matches!(&operand.kind, K::Int(_) | K::Float(_)),
            K::List(vs) | K::Set(vs) => vs.iter().all(Self::literal_default),
            K::Tuple(vs) => vs.iter().all(Self::literal_default),
            K::Dict(kvs) => kvs.iter().all(|(k, v)| Self::literal_default(k) && Self::literal_default(v)),
            _ => false,
        }
    }

    /// The function computing parameter `pn`'s default (`__default_f_y`),
    /// lifted to the top level once: its body sees the module's names,
    /// not the caller's, and it runs at every call that omits the
    /// parameter (a fresh value each time).
    fn lift_default(&mut self, key: &str, i: usize, pn: &str, d: &crate::ast::Expr) -> Result<String, Unsupported> {
        let fname = format!("__default_{}_{}", key.replace('.', "_"), pn);
        if !self.lifted_defaults.insert(fname.clone()) {
            return Ok(fname);
        }
        let e = crate::hir::lower_standalone_expr(d).map_err(|e| unsupported(&format!("default of `{}`: {}", pn, e.message)))?;
        let ret = self.param_types.get(key).and_then(|ts| ts.get(i).cloned().flatten()).map(|t| match t {
            TypeExpr::Own(inner) | TypeExpr::MutRef(inner) | TypeExpr::Ref(inner) => *inner,
            t => t,
        });
        // lowered outside every enclosing scope: the caller's locals are
        // not visible
        let saved = std::mem::replace(&mut self.scopes, vec![Scope::default()]);
        let mut stmts = Vec::new();
        let value = self.lower_expr(&mut stmts, &e, true);
        let scope = std::mem::replace(&mut self.scopes, saved).pop().unwrap();
        stmts.push(mir_stmt(MirStmtKind::Return { value: Some(value?) }, d.span));
        // its type: `() -> P`, P the parameter's checked type (the typed
        // MIR types the calls to it from this)
        let sig = self
            .types
            .and_then(|t| t.generic_sig(key).or_else(|| t.name_type(key)))
            .and_then(|t| match t {
                crate::check::Type::Function(ps, _) => ps.get(i).cloned(),
                _ => None,
            })
            .map(|p| crate::check::Type::Function(vec![], Box::new(crate::codegen::strip_qual(&p).clone())));
        self.lifted.push(MirFunc {
            name: fname.clone(),
            type_params: vec![],
            params: vec![],
            ret,
            throws: vec![],
            doc: None,
            body: MirBlock { stmts, drops: scope.drops() },
            is_async: false,
            is_export: false,
            decorators: vec![],
            sig,
        });
        Ok(fname)
    }

    /// Is `value` a call to a `-> ref T` function or method?
    /// Is this a `@copy` class value (its binding a copy)?
    fn copy_class_value(&self, e: &HirExpr) -> bool {
        match self.types.and_then(|t| t.get(e)).map(crate::codegen::strip_qual) {
            Some(crate::check::Type::Class(n, _)) => self.copy_classes.contains(n),
            _ => false,
        }
    }

    /// `place.take()`: the place's value bound to an owned temporary,
    /// None assigned to the place, the temporary moved out. The place is
    /// evaluated once: an index not a name or a literal, and a receiver
    /// not a place, are bound to temporaries first.
    fn lower_take(&mut self, out: &mut Vec<MirStmt<HirExpr>>, place: &HirExpr, span: Span, hoist: bool) -> Result<HirExpr, Unsupported> {
        if !hoist {
            return Err(Unsupported {
                message: "`take()` here is evaluated conditionally or repeatedly: bind its result to a name in a statement of its own".to_string(),
                at: Some(span),
            });
        }
        let place = self.stable_place(out, place)?;
        self.counter += 1;
        let tmp = format!("__take{}", self.counter);
        let stmt = |kind| HirStmt { kind, span };
        self.lower_stmt(out, &stmt(HirStmtKind::Binding { mutable: true, name: tmp.clone(), ty: None, value: place.clone() }), false)?;
        // the temporary holds the value now: it owns it
        self.set_owned(&tmp, true);
        self.lower_stmt(out, &stmt(HirStmtKind::Assign { target: place, value: name_expr("None", span) }), false)?;
        self.lower_expr(out, &HirExpr { kind: HirExprKind::Move { name: tmp }, span }, hoist)
    }

    /// A place that names the same slot each time it is evaluated: its
    /// computed index and its non-place receiver bound to temporaries.
    fn stable_place(&mut self, out: &mut Vec<MirStmt<HirExpr>>, e: &HirExpr) -> Result<HirExpr, Unsupported> {
        let span = e.span;
        let kind = match &e.kind {
            HirExprKind::Name(_) => return Ok(e.clone()),
            HirExprKind::Attr { value, name } => HirExprKind::Attr { value: Box::new(self.stable_base(out, value)?), name: name.clone() },
            HirExprKind::Index { value, index } => {
                let value = self.stable_base(out, value)?;
                let index = match index.kind {
                    HirExprKind::Name(_) | HirExprKind::Int(_) => (**index).clone(),
                    _ => {
                        let v = self.lower_expr(out, index, true)?;
                        self.counter += 1;
                        let tmp = format!("__takei{}", self.counter);
                        self.declare(&tmp, true);
                        out.push(mir_stmt(MirStmtKind::Let { mutable: false, name: tmp.clone(), value: v }, span));
                        name_expr(&tmp, span)
                    }
                };
                HirExprKind::Index { value: Box::new(value), index: Box::new(index) }
            }
            _ => return Err(Unsupported { message: "`take()` of a value that is not a place: bind it to a `var` first".to_string(), at: Some(span) }),
        };
        Ok(HirExpr { kind, span })
    }

    /// The receiver of a stable place: a place made stable, anything else
    /// (a call's result) bound once, as `t.f op= v` binds it.
    fn stable_base(&mut self, out: &mut Vec<MirStmt<HirExpr>>, e: &HirExpr) -> Result<HirExpr, Unsupported> {
        if matches!(e.kind, HirExprKind::Name(_)) || is_place(e) {
            return self.stable_place(out, e);
        }
        let v = self.lower_expr(out, e, true)?;
        self.counter += 1;
        let tmp = format!("{}{}", crate::mir_copy::PLACE_TEMP, self.counter);
        let owned = !self.is_ref_call(&v) && !is_place(&v);
        self.declare(&tmp, owned);
        out.push(mir_stmt(MirStmtKind::Let { mutable: true, name: tmp.clone(), value: v }, e.span));
        Ok(name_expr(&tmp, e.span))
    }

    fn is_ref_call(&self, value: &HirExpr) -> bool {
        if let HirExprKind::Call { func, .. } = &value.kind {
            return match &func.kind {
                HirExprKind::Name(n) => self.ref_funcs.contains(n),
                HirExprKind::Attr { name, .. } => self.ref_methods.contains(name),
                _ => false,
            };
        }
        false
    }

    fn lower_func(&mut self, f: &HirFunc) -> Result<MirFunc<HirExpr>, Unsupported> {
        // an `async def` lowers like a normal function (its body's
        // `await` exprs lower to Await); the codegen compiles it
        // Result-returning and its call sites return Futures
        let body = self.lower_body_with_params(&f.body, &f.params, &f.name, matches!(f.ret, Some(TypeExpr::Ref(_))))?;
        Ok(MirFunc {
            name: f.name.clone(),
            type_params: f.type_params.clone(),
            params: f.params.clone(),
            ret: self.result_type(&f.ret),
            throws: f.throws.clone(),
            doc: f.doc.clone(),
            body,
            is_async: f.is_async,
            is_export: f.is_export,
            decorators: f.decorators.clone(),
            sig: None,
        })
    }

    /// Lower a function body, pre-registering the parameters in the
    /// scope (owned params are dropped at scope end). The destructor,
    /// `drop(own self)`, consumes its receiver: `self` is not dropped again (that would
    /// recurse into `drop` forever). In a function returning `ref T`,
    /// every parameter but `own` is a borrow (the result may be one).
    fn lower_body_with_params(&mut self, body: &[HirStmt], params: &[Param], func_name: &str, returns_ref: bool) -> Result<MirBlock<HirExpr>, Unsupported> {
        let mut scope = Scope::default();
        for p in params {
            match &p.kind {
                ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                    let owned = matches!(p.kind, ParamKind::SelfOwn) && !crate::ast::is_destructor(func_name, params);
                    scope.declare("self", owned);
                }
                ParamKind::Normal { name, ty, .. } => {
                    scope.declare(name, param_owned(ty) && (!returns_ref || matches!(ty, Some(TypeExpr::Own(_)))));
                }
            }
        }
        let outer = std::mem::replace(&mut self.function, true);
        let block = self.lower_block_in(body, scope, false);
        self.function = outer;
        block
    }

    /// Lower an expression. `hoist` says whether a comprehension block
    /// may be hoisted here (the expression is evaluated exactly once,
    /// unconditionally, per execution of the enclosing statement).
    /// Hoisted block statements are spliced into `out`.
    fn lower_expr(
        &mut self,
        out: &mut Vec<MirStmt<HirExpr>>,
        expr: &HirExpr,
        hoist: bool,
    ) -> Result<HirExpr, Unsupported> {
        // `f[8](x)`: the call of f's instance for those values
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Index { value, index } = &func.kind {
                if let HirExprKind::Name(fname) = &value.kind {
                    if let Some((f, vps)) = self.value_fns.get(fname).cloned() {
                        let given: Vec<&HirExpr> = match &index.kind {
                            HirExprKind::Tuple(xs) => xs.iter().collect(),
                            _ => vec![index],
                        };
                        let mut values = Vec::new();
                        for (g, (pname, pty)) in given.iter().zip(&vps) {
                            let v = self.const_eval(g).ok_or_else(|| {
                                unsupported(&format!("the value parameter `{}` of `{}` is not a constant here", pname, fname))
                            })?;
                            values.push((pname.clone(), pty.clone(), v));
                        }
                        let types = self.type_args_needed(fname, &f, args);
                        let inst = self.fn_instance(fname, f, values, types);
                        let call = HirExpr {
                            kind: HirExprKind::Call {
                                func: Box::new(HirExpr { kind: HirExprKind::Name(inst), span: value.span }),
                                args: args.clone(),
                                keywords: keywords.clone(),
                            },
                            span: expr.span,
                        };
                        return self.lower_expr(out, &call, hoist);
                    }
                }
            }
        }
        // `f[int](x)`, `Box[T](xs)` of a generic function or class: the checker fixed its type
        // arguments, the call is `f(x)`'s
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Index { value, .. } = &func.kind {
                if let HirExprKind::Name(fname) = &value.kind {
                    // (a builtin's, `alloc[T](n)`: the checker typed the
                    // name as the function it calls)
                    let builtin = || matches!(self.types.and_then(|t| t.get(value)), Some(crate::check::Type::Function(..)));
                    if (self.generic_fns.contains_key(fname) || self.generic_classes.contains_key(fname) || builtin()) && !self.value_fns.contains_key(fname) && !self.value_classes.contains_key(fname) && !self.in_any_scope(fname) {
                        let call = HirExpr {
                            kind: HirExprKind::Call { func: value.clone(), args: args.clone(), keywords: keywords.clone() },
                            span: expr.span,
                        };
                        return self.lower_expr(out, &call, hoist);
                    }
                }
            }
        }
        // `uint8.wrapping(x)`: the library's function of the type
        if let HirExprKind::Call { func, args, .. } = &expr.kind {
            if let (HirExprKind::Attr { value, name }, [_]) = (&func.kind, &args[..]) {
                if let HirExprKind::Name(k) = &value.kind {
                    let is_type = !matches!(self.types.and_then(|t| t.get(value)), Some(t) if *t != crate::check::Type::Type) && !self.in_any_scope(k);
                    let f = format!("{}{}", crate::num::WRAPPING, k);
                    if name == "wrapping" && is_type && crate::num::wrapping_target(&f).is_some() {
                        let call = HirExpr {
                            kind: HirExprKind::Call { func: Box::new(HirExpr { kind: HirExprKind::Name(f), span: func.span }), args: args.clone(), keywords: vec![] },
                            span: expr.span,
                        };
                        return self.lower_expr(out, &call, hoist);
                    }
                }
            }
        }
        // `mul(a, b)` of a function with value parameters the checker
        // inferred from the arguments' types: the call of that instance
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Name(fname) = &func.kind {
                if let Some((f, vps)) = self.value_fns.get(fname).cloned() {
                    use crate::check::Type;
                    let unknown = || Unsupported {
                        message: format!("the value parameters of `{}` are not known here: give them, `{}[...](...)`", fname, fname),
                        at: Some(expr.span),
                    };
                    let inferred = self.types.and_then(|t| t.values(expr)).cloned().ok_or_else(unknown)?;
                    let mut values = Vec::new();
                    for ((pname, pty), t) in vps.iter().zip(&inferred) {
                        let v = match t {
                            Type::Const(v) => ConstVal::Int(*v),
                            Type::TypeParam(p) => self.value_env.get(p).map(|(_, v)| *v).ok_or_else(unknown)?,
                            _ => return Err(unknown()),
                        };
                        values.push((pname.clone(), pty.clone(), v));
                    }
                    let types = self.type_args_needed(fname, &f, args);
                    let inst = self.fn_instance(fname, f, values, types);
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr { kind: HirExprKind::Name(inst), span: func.span }),
                            args: args.clone(),
                            keywords: keywords.clone(),
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
            }
        }
        // `ndarray(xs)` / `ndarray(shape, fill)` and `load_npy(path)`: the
        // element kind and the rank come from the type (`__ndarray1(xs,
        // kind, rank)`, `__ndarray2(shape, fill, kind, rank)`,
        // `__load_npy(path, kind, rank)`)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            let callee = match &func.kind {
                HirExprKind::Name(n) if keywords.is_empty() && !self.func_params.contains_key(n) && !self.in_any_scope(n) => n.as_str(),
                _ => "",
            };
            let target = match (callee, args.len()) {
                ("ndarray", 1) => Some("__ndarray1"),
                ("ndarray", 2) => Some("__ndarray2"),
                ("load_npy", 1) => Some("__load_npy"),
                ("map_npy", 1) => Some("__map_npy"),
                ("py_eval_array", 1) => Some("__py_eval_array"),
                _ => None,
            };
            if let Some(target) = target {
                use crate::check::Type;
                let unknown = || Unsupported {
                    message: "the element type or the rank of this ndarray is not known here: annotate it (`var a: ndarray[float32, 2] = ...`)".to_string(),
                    at: Some(expr.span),
                };
                let ty = match self.types.and_then(|t| t.get(expr)) {
                    Some(Type::Result(ok, _)) if callee.ends_with("_npy") || callee == "py_eval_array" => (**ok).clone(),
                    Some(t) => t.clone(),
                    None => return Err(unknown()),
                };
                let Type::Array(elem, n) = ty else { return Err(unknown()) };
                let kind = match *elem {
                    Type::Int => 'i',
                    Type::Float => 'f',
                    Type::Num(k) => k.storage(),
                    _ => return Err(unknown()),
                };
                let rank = match *n {
                    Type::Const(v) => v,
                    Type::TypeParam(p) => match self.value_env.get(&p) {
                        Some((_, ConstVal::Int(v))) => *v,
                        _ => return Err(unknown()),
                    },
                    _ => return Err(unknown()),
                };
                let mut call_args = args.clone();
                call_args.push(HirExpr { kind: HirExprKind::Int(kind as i128), span: expr.span });
                call_args.push(HirExpr { kind: HirExprKind::Int(rank), span: expr.span });
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Name(target.to_string()), span: func.span }),
                        args: call_args,
                        keywords: vec![],
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &call, hoist);
            }
        }
        // `sum(xs)` of floats (`__sum(xs, start)` from the HIR): Python's
        // compensated sum, `__sum_float` (runtime/std/builtins.pat); the
        // other types add left to right
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if matches!(&func.kind, HirExprKind::Name(n) if n == "__sum")
                && args.len() == 2
                && keywords.is_empty()
                && matches!(self.types.and_then(|t| t.get(expr)).map(crate::codegen::strip_qual), Some(crate::check::Type::Float))
            {
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Name("__sum_float".to_string()), span: func.span }),
                        args: args.clone(),
                        keywords: vec![],
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &call, hoist);
            }
        }
        // `simd(x)`: the lane count comes from the type (`__simd(x, N)`)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if matches!(&func.kind, HirExprKind::Name(n) if n == "simd") && args.len() == 1 && keywords.is_empty() {
                use crate::check::Type;
                let unknown = || Unsupported {
                    message: "the lane count of this simd is not known here: annotate it (`var v: simd[float32, 4] = simd(...)`)".to_string(),
                    at: Some(expr.span),
                };
                let n = match self.types.and_then(|t| t.get(expr)) {
                    Some(Type::Simd(_, n)) => match &**n {
                        Type::Const(v) => *v,
                        Type::TypeParam(p) => match self.value_env.get(p) {
                            Some((_, ConstVal::Int(v))) => *v,
                            _ => return Err(unknown()),
                        },
                        _ => return Err(unknown()),
                    },
                    _ => return Err(unknown()),
                };
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Name("__simd".to_string()), span: func.span }),
                        args: vec![args[0].clone(), HirExpr { kind: HirExprKind::Int(n), span: expr.span }],
                        keywords: vec![],
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &call, hoist);
            }
        }
        // `V.default()`, a static function of a type parameter's bound:
        // in an instance, the type argument's (`C.default`, its instance
        // for a generic C); a builtin's default is its value, built at
        // its type by the typed MIR (`__default_of`, src/mir_typer.rs)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let (HirExprKind::Attr { name, .. }, Some(tp)) = (&func.kind, self.types.and_then(|t| t.bound_static(func))) {
                let t = self.type_env.get(tp).cloned().filter(is_concrete);
                let callee = match &t {
                    Some(crate::check::Type::Class(n, targs) | crate::check::Type::Enum(n, targs)) => {
                        let fname = format!("{}.{}", n, name);
                        if targs.is_empty() {
                            fname
                        } else {
                            self.type_fn_instance_of(&fname, targs.clone()).unwrap_or(fname)
                        }
                    }
                    Some(t) => {
                        self.default_instances(t);
                        "__default_of".to_string()
                    }
                    None => "__default_of".to_string(),
                };
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Name(callee), span: func.span }),
                        args: args.clone(),
                        keywords: keywords.clone(),
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &call, hoist);
            }
        }
        // `r.add(f)` of a method with type parameters: the call of its
        // instance for the type arguments the checker inferred
        // (`add__fn_int__bool`), a method of the same class
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Attr { value, name } = &func.kind {
                if let Some(inst) = self.method_instance(value, name, expr) {
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr { kind: HirExprKind::Attr { value: value.clone(), name: inst }, span: func.span }),
                            args: args.clone(),
                            keywords: keywords.clone(),
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
            }
        }
        // `identity(x)` of a generic function, `Pair(1, "one")` of a
        // generic class: the call of the instance for the type arguments
        // the checker inferred (`identity__int`, `Pair[int, str]`)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Name(fname) = &func.kind {
                let inst = if self.in_any_scope(fname) {
                    None
                } else if self.generic_fns.contains_key(fname) {
                    self.type_fn_instance(fname, expr)
                } else if self.generic_classes.contains_key(fname) {
                    self.type_class_instance(fname, expr)
                } else if self.iterable_fns.contains_key(fname) && keywords.is_empty() {
                    self.iterable_instance(fname, args)
                } else {
                    None
                };
                if let Some(inst) = inst {
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr { kind: HirExprKind::Name(inst), span: func.span }),
                            args: args.clone(),
                            keywords: keywords.clone(),
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
            }
        }
        // `Matrix(cells)` of a class with value parameters: the call of
        // the instance its type names (`Matrix[2, 3]`)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Name(cname) = &func.kind {
                if let Some((c, vps)) = self.value_classes.get(cname).cloned() {
                    let inst = self.class_instance(cname, &c, &vps, expr)?;
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr { kind: HirExprKind::Name(inst), span: func.span }),
                            args: args.clone(),
                            keywords: keywords.clone(),
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
            }
        }
        // `o.take()` of an Option: its value moved out of the place, None
        // left there (spec/stdlib.md, std.option)
        if let HirExprKind::Call { func, args, keywords } = &expr.kind {
            if let HirExprKind::Attr { value: recv, name } = &func.kind {
                let option = self.types.and_then(|t| t.get(recv)).is_some_and(|t| matches!(crate::codegen::strip_qual(t), crate::check::Type::Option(_)));
                if name == "take" && args.is_empty() && keywords.is_empty() && option {
                    return self.lower_take(out, recv, expr.span, hoist);
                }
            }
        }
        // a bound method value (`b.shape` where a function is expected):
        // a lambda calling the method on the receiver, which it captures
        if let Some((recv, method, ps)) = self.method_value(expr) {
            return self.lower_method_value(out, expr, &recv, &method, &ps, hoist);
        }
        let kind = match &expr.kind {
            // `try body except [T then] fallback`: a temporary assigned by
            // a `try` statement (an argument-free lambda called on the
            // spot when evaluated conditionally, like a comprehension)
            HirExprKind::TryExpr { body, error, fallback } => {
                if !hoist {
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr {
                                kind: HirExprKind::Lambda { params: vec![], var_params: vec![], body: Box::new(expr.clone()), move_: false },
                                span: expr.span,
                            }),
                            args: vec![],
                            keywords: vec![],
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
                self.counter += 1;
                let tmp = format!("__try{}", self.counter);
                let span = expr.span;
                let stmt = |kind| HirStmt { kind, span };
                // the temporary holds the expression's value: at its
                // checked type, `__zero()` until the try assigns it (a
                // `none` would type it none, read as such)
                let checked = self.types.and_then(|t| t.get(expr)).map(|t| crate::mir_typer::subst(t, &self.type_env)).filter(is_concrete);
                let init = match checked {
                    Some(t) => {
                        self.temp_types.insert(tmp.clone(), t);
                        HirExpr {
                            kind: HirExprKind::Call { func: Box::new(name_expr("__zero", span)), args: vec![], keywords: vec![] },
                            span,
                        }
                    }
                    None => HirExpr { kind: HirExprKind::None, span },
                };
                let assign = |value: &HirExpr| {
                    stmt(HirStmtKind::Assign { target: name_expr(&tmp, span), value: value.clone() })
                };
                self.lower_stmt(
                    out,
                    &stmt(HirStmtKind::Binding {
                        mutable: true,
                        name: tmp.clone(),
                        ty: None,
                        value: init,
                    }),
                    false,
                )?;
                let try_stmt = stmt(HirStmtKind::Try {
                    body: vec![assign(body)],
                    handlers: vec![crate::hir::HirHandler { ty: error.clone(), name: None, body: vec![assign(fallback)] }],
                    orelse: None,
                    finally: None,
                });
                self.lower_stmt(out, &try_stmt, false)?;
                // an int a float context widens: the temporary's value
                // converted (the widening is the expression's, which the
                // temporary replaces)
                if self.types.is_some_and(|t| t.is_widened(expr)) {
                    return Ok(HirExpr {
                        kind: HirExprKind::Call { func: Box::new(name_expr("float", span)), args: vec![name_expr(&tmp, span)], keywords: vec![] },
                        span,
                    });
                }
                return Ok(name_expr(&tmp, span));
            }
            HirExprKind::Block { stmts, value } => {
                if !hoist {
                    // a comprehension evaluated conditionally or repeatedly
                    // (a `while` condition, a branch, an `and`/`or`
                    // operand, an `assert` message): an argument-free
                    // lambda called on the spot — its body is lowered in
                    // a hoisting position, it reads the surroundings
                    // through captures and keeps its own locals
                    let call = HirExpr {
                        kind: HirExprKind::Call {
                            func: Box::new(HirExpr {
                                kind: HirExprKind::Lambda { params: vec![], var_params: vec![], body: Box::new(expr.clone()), move_: false },
                                span: expr.span,
                            }),
                            args: vec![],
                            keywords: vec![],
                        },
                        span: expr.span,
                    };
                    return self.lower_expr(out, &call, hoist);
                }
                for s in stmts {
                    self.lower_stmt(out, s, false)?;
                }
                return self.lower_expr(out, value, hoist);
            }
            HirExprKind::Lambda { params, var_params, body, move_ } => {
                // Lift the lambda into a top-level function `__lambda_N`:
                // params = captured enclosing variables (by value — a
                // shared-borrow snapshot taken at creation) + the lambda's
                // params; the body becomes a single `return`. The expr
                // becomes ClosureNew. The lifted function is
                // Result-returning (throws = [any]): a raise in the body
                // propagates as Err through the closure call (the checker
                // rolls the lambda's raises up to the enclosing function).
                self.lambda_counter += 1;
                let fname = format!("__lambda{}", self.lambda_counter);
                // lower the body with the lambda params as locals (the
                // enclosing scopes stay on the stack for capture analysis)
                let mut fstmts = Vec::new();
                let mut scope = Scope::default();
                for p in params {
                    scope.declare(p, true);
                }
                self.scopes.push(scope);
                let outer = std::mem::replace(&mut self.function, true);
                let value = self.lower_expr(&mut fstmts, body, true)?;
                self.function = outer;
                let scope = self.scopes.pop().unwrap();
                fstmts.push(mir_stmt(MirStmtKind::Return { value: Some(value) }, expr.span));
                let block = MirBlock { stmts: fstmts, drops: scope.drops() };
                // capture analysis over the lowered body: names read that
                // are bound in an enclosing scope (body-locals are Let
                // stmts — not captured)
                let (reads, _rebinds) = capture_analysis(&block, &|n| self.is_local(n));
                let mut fparams = Vec::new();
                for c in &reads {
                    fparams.push(Param {
                        kind: ParamKind::Normal {
                            name: c.clone(),
                            ty: Some(TypeExpr::Ref(Box::new(TypeExpr::Name("any".to_string())))),
                            default: None,
                        },
                    });
                }
                // the lambda's checked type (in an instance, at its type
                // arguments): its parameters and result at their types,
                // the captures boxed
                let checked = self.types.and_then(|t| t.get(expr)).or_else(|| self.method_lambdas.get(&expr.span));
                let typed = match checked.map(|t| crate::mir_typer::subst(t, &self.type_env)) {
                    Some(crate::check::Type::Function(ps, r)) if ps.len() == params.len() && ps.iter().all(is_concrete) && is_concrete(&r) => Some((ps, *r)),
                    _ => None,
                };
                for (i, p) in params.iter().enumerate() {
                    let t = match &typed {
                        Some((ps, _)) => type_expr_of(&ps[i]),
                        None => TypeExpr::Name("any".to_string()),
                    };
                    // a `var` parameter is the caller's place, as a def's is
                    let ty = if var_params.contains(p) { TypeExpr::MutRef(Box::new(t)) } else { TypeExpr::Own(Box::new(t)) };
                    fparams.push(Param {
                        kind: ParamKind::Normal {
                            name: p.clone(),
                            ty: Some(ty),
                            default: None,
                        },
                    });
                }
                let sig = typed.as_ref().map(|(ps, r)| {
                    let mut all = vec![crate::check::Type::Any; reads.len()];
                    all.extend(ps.iter().cloned());
                    crate::check::Type::Function(all, Box::new(r.clone()))
                });
                self.lifted.push(MirFunc {
                    name: fname.clone(),
                    type_params: vec![],
                    params: fparams,
                    ret: typed.as_ref().map(|(_, r)| type_expr_of(r)),
                    throws: vec![TypeExpr::Name("any".to_string())],
                    doc: None,
                    body: block,
                    is_async: false,
                    is_export: false,
                    decorators: vec![],
                    sig,
                });
                HirExprKind::ClosureNew { func: fname, captures: reads, move_: *move_ }
            }
            HirExprKind::Await { expr } => HirExprKind::Await {
                expr: Box::new(self.lower_expr(out, expr, hoist)?),
            },
            HirExprKind::Spawn { expr } if hoist && matches!(expr.kind, HirExprKind::Call { .. }) => {
                // `spawn f(a, b.xs)`: the arguments are evaluated at the
                // spawn, as the interpreter does, and the task holds their
                // values (it reads no place the spawner may reassign)
                let HirExprKind::Call { func, args, keywords } = &expr.kind else { unreachable!() };
                let mut held = |me: &mut Self, a: &HirExpr| -> Result<HirExpr, Unsupported> {
                    // (a name the call moves is held as `move x` is: a
                    // temporary takes it)
                    let moved = me.types.is_some_and(|t| t.is_moved(a));
                    if matches!(a.kind, HirExprKind::Name(_) | HirExprKind::Int(_) | HirExprKind::Float(_) | HirExprKind::Str { .. } | HirExprKind::Bool(_) | HirExprKind::None) && !moved {
                        return Ok(a.clone());
                    }
                    let v = me.lower_expr(out, a, true)?;
                    me.counter += 1;
                    let tmp = format!("__spawnarg{}", me.counter);
                    let owned = !me.is_ref_call(&v) && !is_place(&v);
                    me.declare(&tmp, owned);
                    out.push(mir_stmt(MirStmtKind::Let { mutable: false, name: tmp.clone(), value: v }, a.span));
                    // an owned value (a temporary, a moved name) goes to
                    // the task, whose call takes it (an `own` parameter
                    // drops it at the call's end), not left to the
                    // spawner's scope
                    if owned {
                        return Ok(HirExpr { kind: HirExprKind::Move { name: tmp }, span: a.span });
                    }
                    Ok(name_expr(&tmp, a.span))
                };
                let mut new_args = Vec::new();
                for a in args {
                    new_args.push(held(self, a)?);
                }
                let mut new_kws = Vec::new();
                for (k, v) in keywords {
                    new_kws.push((k.clone(), held(self, v)?));
                }
                let call = HirExpr { kind: HirExprKind::Call { func: func.clone(), args: new_args, keywords: new_kws }, span: expr.span };
                HirExprKind::Spawn { expr: Box::new(self.lower_expr(out, &call, hoist)?) }
            }
            HirExprKind::Spawn { expr } => HirExprKind::Spawn {
                expr: Box::new(self.lower_expr(out, expr, hoist)?),
            },
            // a literal the checker gave a fixed-width type carries its
            // value at that type
            HirExprKind::Int(i) => match self.literal_num(expr) {
                Some(k) if k.is_float() => HirExprKind::NumLit(k, k.round_int(*i).to_bits() as i64),
                Some(k) => HirExprKind::NumLit(k, k.fit(*i).unwrap_or(*i as i64)),
                // an integer literal the context made a `float`
                None if matches!(self.types.and_then(|t| t.get(expr)), Some(crate::check::Type::Float)) => {
                    HirExprKind::Float(*i as f64)
                }
                None => HirExprKind::Int(*i),
            },
            HirExprKind::Float(f) => match self.literal_num(expr) {
                Some(k) => HirExprKind::NumLit(k, k.round(*f).to_bits() as i64),
                None => HirExprKind::Float(*f),
            },
            HirExprKind::NumLit(k, b) => HirExprKind::NumLit(*k, *b),
            HirExprKind::Str(s) => HirExprKind::Str(s.clone()),
            HirExprKind::Char(c) => HirExprKind::Char(*c),
            HirExprKind::Bool(b) => HirExprKind::Bool(*b),
            HirExprKind::None => HirExprKind::None,
            // a value parameter of the instance being lowered: its literal
            HirExprKind::Name(n) if self.value_env.contains_key(n) => {
                let (t, v) = &self.value_env[n];
                const_literal(t, *v)
            }
            // a named local a store or an `own` parameter takes: handed
            // over as `move` hands it (the checker marked it moved there)
            HirExprKind::Name(n) if self.types.is_some_and(|t| t.is_moved(expr)) => HirExprKind::Move { name: n.clone() },
            HirExprKind::Name(n) => HirExprKind::Name(n.clone()),
            HirExprKind::List(elems) => HirExprKind::List(self.lower_exprs(out, elems, hoist)?),
            HirExprKind::Tuple(elems) => HirExprKind::Tuple(self.lower_exprs(out, elems, hoist)?),
            HirExprKind::Dict(entries) => {
                let mut out_entries = Vec::new();
                for (k, v) in entries {
                    out_entries.push((
                        self.lower_expr(out, k, hoist)?,
                        self.lower_expr(out, v, hoist)?,
                    ));
                }
                HirExprKind::Dict(out_entries)
            }
            HirExprKind::Set(elems) => HirExprKind::Set(self.lower_exprs(out, elems, hoist)?),
            HirExprKind::BinOp { op, l, r } => HirExprKind::BinOp {
                op: *op,
                l: Box::new(self.lower_expr(out, l, hoist)?),
                r: Box::new(self.lower_expr(out, r, hoist)?),
            },
            HirExprKind::UnaryOp { op, e } => HirExprKind::UnaryOp {
                op: *op,
                e: Box::new(self.lower_expr(out, e, hoist)?),
            },
            HirExprKind::BoolOp { op, values } => {
                // short-circuit: operands may not be evaluated
                HirExprKind::BoolOp { op: *op, values: self.lower_exprs(out, values, false)? }
            }
            HirExprKind::Not(e) => HirExprKind::Not(Box::new(self.lower_expr(out, e, hoist)?)),
            // `x in c`: `x` evaluated first, as Python's. The searches
            // (`c.contains(x)`, the library's `__list_has(c, x)`, ...)
            // take the container first, so a computed item is bound to a
            // temporary before the container is evaluated
            HirExprKind::Compare { ops, operands }
                if ops.len() == 1
                    && operands.len() == 2
                    && matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn)
                    && computed_value(&operands[0])
                    && !read_only(&operands[1]) =>
            {
                self.counter += 1;
                let tmp = format!("__in_item{}", self.counter);
                let span = operands[0].span;
                let block = HirExpr {
                    kind: HirExprKind::Block {
                        stmts: vec![HirStmt { kind: HirStmtKind::Binding { mutable: false, name: tmp.clone(), ty: None, value: operands[0].clone() }, span }],
                        value: Box::new(HirExpr { kind: HirExprKind::Compare { ops: ops.clone(), operands: vec![name_expr(&tmp, span), operands[1].clone()] }, span: expr.span }),
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &block, hoist);
            }
            // a comparison of an instance with a `Compare` impl: its method
            HirExprKind::Compare { ops, operands } if ops.len() == 1 && operands.len() == 2 && let Some(method) = self.types.and_then(|t| t.compare_method(expr.span)) => {
                let name = method.to_string();
                // `x in c`: `c.contains(x)` (`not in`: its negation)
                let contains = matches!(ops[0], crate::ast::CompOp::In | crate::ast::CompOp::NotIn);
                let (recv, arg) = if contains { (&operands[1], &operands[0]) } else { (&operands[0], &operands[1]) };
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr { kind: HirExprKind::Attr { value: Box::new(recv.clone()), name: name.into() }, span: recv.span }),
                        args: vec![arg.clone()],
                        keywords: vec![],
                    },
                    span: crate::ast::compare_call_span(expr.span),
                };
                if ops[0] == crate::ast::CompOp::NotIn {
                    let not = HirExpr { kind: HirExprKind::Not(Box::new(call)), span: expr.span };
                    return self.lower_expr(out, &not, hoist);
                }
                return self.lower_expr(out, &call, hoist);
            }
            HirExprKind::Compare { ops, operands } => {
                // a chain stops at its first false comparison: the
                // operands after the second may not be evaluated
                let mut lowered = self.lower_exprs(out, &operands[..2], hoist)?;
                lowered.extend(self.lower_exprs(out, &operands[2..], false)?);
                HirExprKind::Compare { ops: ops.clone(), operands: lowered }
            }
            HirExprKind::Cond { test, body, orelse } => HirExprKind::Cond {
                test: Box::new(self.lower_expr(out, test, hoist)?),
                // branches are conditional: no hoisting
                body: Box::new(self.lower_branch(out, body)?),
                orelse: Box::new(self.lower_branch(out, orelse)?),
            },
            // calling an instance with a `Call` impl: its `__call` method
            HirExprKind::Call { func, args, keywords } if self.calls_instance(func) => {
                let call = HirExpr {
                    kind: HirExprKind::Call {
                        func: Box::new(HirExpr {
                            kind: HirExprKind::Attr { value: func.clone(), name: "__call".into() },
                            span: func.span,
                        }),
                        args: args.clone(),
                        keywords: keywords.clone(),
                    },
                    span: expr.span,
                };
                return self.lower_expr(out, &call, hoist);
            }
            HirExprKind::Call { func, args, keywords } if self.needs_normalizing(func, args, keywords) => {
                let call = self.normalize_call(func, args, keywords, expr.span)?;
                return self.lower_expr(out, &call, hoist);
            }
            HirExprKind::Call { func, args, keywords } => HirExprKind::Call {
                func: Box::new(match &func.kind {
                    // a method called: the receiver lowered, the method named
                    HirExprKind::Attr { value, name } => HirExpr {
                        kind: HirExprKind::Attr { value: Box::new(self.lower_expr(out, value, hoist)?), name: name.clone() },
                        span: func.span,
                    },
                    _ => self.lower_expr(out, func, hoist)?,
                }),
                args: self.lower_exprs(out, args, hoist)?,
                keywords: {
                    let mut kws = Vec::new();
                    for (n, v) in keywords {
                        kws.push((n.clone(), self.lower_expr(out, v, hoist)?));
                    }
                    kws
                },
            },
            HirExprKind::Attr { value, name } => HirExprKind::Attr {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                name: name.clone(),
            },
            HirExprKind::Index { value, index } => HirExprKind::Index {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                index: Box::new(self.lower_expr(out, index, hoist)?),
            },
            HirExprKind::Slice { value, lower: lo_expr, upper: hi_expr } => HirExprKind::Slice {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                lower: match lo_expr {
                    Some(e) => Some(Box::new(self.lower_expr(out, e, hoist)?)),
                    None => None,
                },
                upper: match hi_expr {
                    Some(e) => Some(Box::new(self.lower_expr(out, e, hoist)?)),
                    None => None,
                },
            },
            HirExprKind::Move { name } => HirExprKind::Move { name: name.clone() },
            HirExprKind::Propagate { expr } => HirExprKind::Propagate {
                expr: Box::new(self.lower_expr(out, expr, hoist)?),
            },
            HirExprKind::Display { expr } => HirExprKind::Display {
                expr: Box::new(self.lower_expr(out, expr, hoist)?),
            },
            // produced by match desugaring (already lowered)
            HirExprKind::EnumCheck { value, variant } => HirExprKind::EnumCheck {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                variant: variant.clone(),
            },
            HirExprKind::EnumPayload { value, index, variant } => HirExprKind::EnumPayload {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                index: *index,
                variant: variant.clone(),
            },
            HirExprKind::ErrorIs { value, type_name } => HirExprKind::ErrorIs {
                value: Box::new(self.lower_expr(out, value, hoist)?),
                type_name: type_name.clone(),
            },
            // produced by lambda lifting (already lowered)
            HirExprKind::ClosureNew { func, captures, move_ } => HirExprKind::ClosureNew {
                func: func.clone(),
                captures: captures.clone(),
                move_: *move_,
            },
        };
        Ok(HirExpr { kind, span: expr.span })
    }

    fn lower_exprs(
        &mut self,
        out: &mut Vec<MirStmt<HirExpr>>,
        exprs: &[HirExpr],
        hoist: bool,
    ) -> Result<Vec<HirExpr>, Unsupported> {
        let mut out_exprs = Vec::new();
        for e in exprs {
            out_exprs.push(self.lower_expr(out, e, hoist)?);
        }
        Ok(out_exprs)
    }

    /// The boolean condition for a match pattern against `source`
    /// (a HirExpr). Bindings are not emitted here — see match_bindings.
    fn match_cond(
        &mut self,
        pat: &crate::hir::HirPattern,
        source: HirExpr,
        span: Span,
    ) -> Result<HirExpr, Unsupported> {
        use crate::hir::HirPattern;
        let kind = match pat {
            HirPattern::Wildcard | HirPattern::Binding(_) => HirExprKind::Bool(true),
            HirPattern::Literal(e) => {
                let lit = self.lower_expr(&mut Vec::new(), e, true)?;
                HirExprKind::Compare {
                    ops: vec![crate::ast::CompOp::Eq],
                    operands: vec![source, lit],
                }
            }
            // a class pattern always matches (the checker matched the
            // type): its fields against the sub-patterns
            HirPattern::Variant { name, sub } if self.class_fields.contains_key(name) => {
                let fields = self.class_fields[name].clone();
                let mut conds = Vec::new();
                for (f, sub_pat) in fields.iter().zip(sub.iter()) {
                    conds.push(self.match_cond(sub_pat, field_of(&source, f, span), span)?);
                }
                match conds.len() {
                    0 => HirExprKind::Bool(true),
                    1 => return Ok(conds.pop().unwrap()),
                    _ => HirExprKind::BoolOp { op: crate::ast::BoolOp::And, values: conds },
                }
            }
            HirPattern::Variant { name, sub } => {
                let base = HirExprKind::EnumCheck {
                    value: Box::new(source.clone()),
                    variant: name.clone(),
                };
                let mut conds = vec![HirExpr { kind: base, span }];
                for (i, sub_pat) in sub.iter().enumerate() {
                    let payload = HirExpr {
                        kind: HirExprKind::EnumPayload {
                            value: Box::new(source.clone()),
                            index: i,
                            variant: name.clone(),
                        },
                        span,
                    };
                    conds.push(self.match_cond(sub_pat, payload, span)?);
                }
                if conds.len() == 1 {
                    return Ok(conds.pop().unwrap());
                }
                HirExprKind::BoolOp { op: crate::ast::BoolOp::And, values: conds }
            }
            HirPattern::Tuple(subs) => {
                // each element against its sub-pattern (the checker has
                // matched the subject's tuple type and arity)
                let mut conds = Vec::new();
                for (i, sub_pat) in subs.iter().enumerate() {
                    conds.push(self.match_cond(sub_pat, tuple_item(&source, i, span), span)?);
                }
                match conds.len() {
                    0 => HirExprKind::Bool(true),
                    1 => return Ok(conds.pop().unwrap()),
                    _ => HirExprKind::BoolOp { op: crate::ast::BoolOp::And, values: conds },
                }
            }
        };
        Ok(HirExpr { kind, span })
    }

    /// Emit the binding statements for a match pattern against `source`,
    /// declaring them (shared, non-owned) in `scope`.
    fn match_bindings(
        &mut self,
        pat: &crate::hir::HirPattern,
        source: HirExpr,
        scope: &mut Scope,
        stmts: &mut Vec<MirStmt<HirExpr>>,
        span: Span,
    ) -> Result<(), Unsupported> {
        use crate::hir::HirPattern;
        match pat {
            HirPattern::Wildcard | HirPattern::Literal(_) => {}
            HirPattern::Binding(name) => {
                scope.declare(name, false);
                // a local copy (spec/ownership.md): mutable, as the
                // checker has it (`case Ok(p): p.wait()`, `var self`)
                stmts.push(mir_stmt(
                    MirStmtKind::Let {
                        mutable: true,
                        name: name.clone(),
                        value: source,
                    },
                    span,
                ));
            }
            HirPattern::Variant { name, sub } if self.class_fields.contains_key(name) => {
                let fields = self.class_fields[name].clone();
                for (f, sub_pat) in fields.iter().zip(sub.iter()) {
                    self.match_bindings(sub_pat, field_of(&source, f, span), scope, stmts, span)?;
                }
            }
            HirPattern::Variant { name, sub } => {
                for (i, sub_pat) in sub.iter().enumerate() {
                    let payload = HirExpr {
                        kind: HirExprKind::EnumPayload {
                            value: Box::new(source.clone()),
                            index: i,
                            variant: name.clone(),
                        },
                        span,
                    };
                    self.match_bindings(sub_pat, payload, scope, stmts, span)?;
                }
            }
            HirPattern::Tuple(subs) => {
                for (i, sub_pat) in subs.iter().enumerate() {
                    self.match_bindings(sub_pat, tuple_item(&source, i, span), scope, stmts, span)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer, parser};

    fn lower_src(src: &str) -> Result<MirModule, Unsupported> {
        let tokens = lexer::lex(src).unwrap();
        let module = parser::parse(tokens).unwrap();
        let hir = crate::hir::lower(&module).unwrap();
        lower(&hir)
    }

    fn lower_ok(src: &str) -> MirModule {
        lower_src(src).unwrap()
    }

    fn only_stmt(module: &MirModule) -> &MirStmt {
        assert_eq!(module.stmts.len(), 1);
        &module.stmts[0]
    }

    fn only_func(module: &MirModule) -> &MirFunc {
        match &only_stmt(module).kind {
            MirStmtKind::FuncDef(f) => f,
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn binding_shapes() {
        let m = lower_ok("var x = [1, 2]\ny = x\nvar z = move x\n");
        assert_eq!(m.stmts.len(), 3);
        assert!(matches!(&m.stmts[0].kind, MirStmtKind::Let { name, .. } if name == "x"));
        assert!(matches!(&m.stmts[1].kind, MirStmtKind::BorrowRef { from, to, .. } if from == "x" && to == "y"));
        assert!(matches!(&m.stmts[2].kind, MirStmtKind::Move { from, to, .. } if from == "x" && to == "z"));
    }

    #[test]
    fn drop_list_is_reverse_order_owned_only() {
        let m = lower_ok("def f():\n    var a = [1]\n    b = a\n    var c = [2]\n    pass\n");
        let f = only_func(&m);
        // `b` is a borrow: not dropped; drops run in reverse order
        assert_eq!(f.body.drops, vec!["c".to_string(), "a".to_string()]);
    }

    #[test]
    fn rebind_is_assign_or_let() {
        let m = lower_ok("def f():\n    var x = [1]\n    x = [2]\n    var x = [3]\n");
        let f = only_func(&m);
        assert!(matches!(&f.body.stmts[0].kind, MirStmtKind::Let { .. }));
        assert!(matches!(&f.body.stmts[1].kind, MirStmtKind::Assign { target, .. }
            if matches!(&target.kind, MirExprKind::Name(n) if n == "x")));
        assert!(matches!(&f.body.stmts[2].kind, MirStmtKind::Let { .. }));
    }

    #[test]
    fn with_lowers_to_block_with_let_unwrap() {
        let m = lower_ok("def f():\n    with var f = open(\"x\", \"w\"):\n        pass\n");
        let f = only_func(&m);
        match &f.body.stmts[0].kind {
            MirStmtKind::Block { block } => {
                assert!(matches!(&block.stmts[0].kind, MirStmtKind::LetUnwrap { name, .. } if name == "f"));
                assert_eq!(block.drops, vec!["f".to_string()]);
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn comprehension_hoists_block_stmts() {
        let m = lower_ok("def f(xs: list[int]):\n    var ys = [x * 2 for x in xs]\n");
        let f = only_func(&m);
        // Let __outN, For, Let ys
        assert_eq!(f.body.stmts.len(), 3);
        let out_name = match &f.body.stmts[0].kind {
            MirStmtKind::Let { name, .. } => name.clone(),
            other => panic!("{:?}", other),
        };
        assert!(out_name.starts_with("__out"));
        assert!(matches!(&f.body.stmts[1].kind, MirStmtKind::For { .. }));
        // the block's value is `Name(__outN)`: `ys` is a shared borrow of
        // the hoisted accumulator (which owns the list and is dropped)
        assert!(matches!(&f.body.stmts[2].kind, MirStmtKind::BorrowRef { from, to, .. } if from == &out_name && to == "ys"));
        assert_eq!(f.body.drops, vec![out_name]);
    }

    #[test]
    fn every_construct_lowers() {
        // the last two constructs the MIR used to reject: a comprehension
        // in a repeated position (lowered as an immediately called
        // lambda) and a tuple pattern (matched element by element)
        for src in [
            "def f():\n    while [x for x in xs]:\n        pass\n",
            "def f():\n    match (1, 2):\n        case (a, b):\n            pass\n",
        ] {
            assert!(lower_src(src).is_ok(), "expected to lower: {:?}", src);
        }
    }

    #[test]
    fn lambdas_are_lifted() {
        // a lambda is lifted to a top-level `__lambda_N` function
        // (captures + params) and the expr becomes ClosureNew
        let mir = lower_src("def f():\n    var n = 1\n    var g = lambda x: n\n    return g\n").unwrap();
        let mut lifted = 0;
        let mut closure_new = 0;
        for stmt in &mir.stmts {
            if let MirStmtKind::FuncDef(f) = &stmt.kind {
                if f.name.starts_with("__lambda") {
                    lifted += 1;
                    // params: the capture `n` + the lambda param `x`
                    assert_eq!(f.params.len(), 2);
                    // Result-returning (a raise in the body propagates as Err)
                    assert!(!f.throws.is_empty());
                }
            }
            if let MirStmtKind::FuncDef(f) = &stmt.kind {
                if f.name == "f" {
                    let src = format!("{:?}", f.body);
                    assert!(src.contains("ClosureNew"), "{}", src);
                    closure_new += 1;
                }
            }
        }
        assert_eq!(lifted, 1);
        assert_eq!(closure_new, 1);
    }

    #[test]
    fn try_except_and_panic_are_lowered() {
        // `try`/`except` and `panic` lower to MIR (no fallback)
        let m = lower_ok("def f():\n    try:\n        raise ValueError(\"x\")\n    except ValueError as e:\n        print(e)\n    finally:\n        print(\"done\")\n");
        let f = only_func(&m);
        assert!(matches!(&f.body.stmts[0].kind, MirStmtKind::Try { .. }));
        let m = lower_ok("def f():\n    panic(\"boom\")\n");
        let f = only_func(&m);
        assert!(matches!(&f.body.stmts[0].kind, MirStmtKind::Panic { .. }));
    }

    #[test]
    fn func_params_are_in_the_drop_list() {
        let m = lower_ok("def f(a: own int, b: list[int], c: int):\n    pass\n");
        let f = only_func(&m);
        // a owns (`own int`), b is a borrow, c owns (Copy int)
        assert_eq!(f.body.drops, vec!["c".to_string(), "a".to_string()]);
    }

    #[test]
    fn drop_method_does_not_drop_self_again() {
        let m = lower_ok("class R:\n    def drop(own self):\n        pass\n");
        match &only_stmt(&m).kind {
            MirStmtKind::ClassDef(c) => match &c.methods[0].kind {
                MirStmtKind::FuncDef(f) => {
                    assert_eq!(f.name, "drop");
                    assert!(f.body.drops.is_empty());
                }
                other => panic!("{:?}", other),
            },
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn for_targets_are_dropped_per_iteration() {
        let m = lower_ok("def f(xs: list[int]):\n    for x in xs:\n        pass\n");
        let f = only_func(&m);
        match &f.body.stmts[0].kind {
            MirStmtKind::For { body, .. } => {
                assert_eq!(body.drops, vec!["x".to_string()]);
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn rebind_of_outer_variable_lowers_to_assign() {
        // `x = ...` inside a nested block assigns the OUTER binding (the
        // lowering's rebind detection sees enclosing scopes — regression
        // test: it used to lower to a shadowing `Let`)
        let m = lower_ok("def f():\n    var x = [1]\n    for i in [0]:\n        x = [2]\n");
        let f = only_func(&m);
        match &f.body.stmts[1].kind {
            MirStmtKind::For { body, .. } => {
                assert!(matches!(&body.stmts[0].kind, MirStmtKind::Assign { target, .. }
                    if matches!(&target.kind, MirExprKind::Name(n) if n == "x")));
            }
            other => panic!("{:?}", other),
        }
        // `var x = ...` in a nested block shadows (a new binding)
        let m = lower_ok("def f():\n    var x = [1]\n    for i in [0]:\n        var x = [2]\n");
        let f = only_func(&m);
        match &f.body.stmts[1].kind {
            MirStmtKind::For { body, .. } => {
                assert!(matches!(&body.stmts[0].kind, MirStmtKind::Let { name, .. } if name == "x"));
            }
            other => panic!("{:?}", other),
        }
    }

    #[test]
    fn move_in_expression_stays_an_expression() {
        let m = lower_ok("def f():\n    var x = [1]\n    return move x\n");
        let f = only_func(&m);
        match &f.body.stmts[1].kind {
            MirStmtKind::Return { value: Some(v) } => {
                assert!(matches!(&v.kind, MirExprKind::Move { name } if name == "x"));
            }
            other => panic!("{:?}", other),
        }
        // x stays in the drop list; the interpreter skips it (moved)
        assert_eq!(f.body.drops, vec!["x".to_string()]);
    }
}

/// `source[i]` — a tuple pattern's element.
fn tuple_item(source: &HirExpr, i: usize, span: Span) -> HirExpr {
    HirExpr {
        kind: HirExprKind::Index {
            value: Box::new(source.clone()),
            index: Box::new(HirExpr { kind: HirExprKind::Int(i as i128), span }),
        },
        span,
    }
}

/// Is `e` a place inside another value (`xs[0]`, `p.field`, `m[k].x`)?
/// Binding one is a borrow of the owner, like `x = y`.
fn is_place(e: &HirExpr) -> bool {
    matches!(e.kind, HirExprKind::Index { .. } | HirExprKind::Attr { .. })
}

/// The `Iterable[T]` parameters of a function, by position, from its
/// checked signature; None when it has none.
fn iterable_params(types: Option<&crate::check::ExprTypes>, fname: &str) -> Option<Vec<(usize, crate::check::Type)>> {
    let crate::check::Type::Function(ps, _) = types?.name_type(fname)? else { return None };
    let out: Vec<(usize, crate::check::Type)> =
        ps.iter().enumerate().filter(|(_, t)| matches!(t, crate::check::Type::Class(n, _) if n == "Iterable")).map(|(i, t)| (i, t.clone())).collect();
    (!out.is_empty()).then_some(out)
}

/// The key an `Iterable[T]` is substituted by in an instance's
/// environment (not a name a program can write).
pub(crate) fn iterable_key(t: &crate::check::Type) -> String {
    format!("\u{a7}{}", crate::check::fmt_type(t))
}
