//! `@kernel` functions lowered to WGSL (Phase 10, level 2).
//!
//! A `@kernel def` is checked like any function (its restrictions are
//! the checker's: GpuBuffer[T] and Workgroup parameters, invocation ids,
//! scalars, result `none`, no `throws`, no allocation, no closures),
//! then lowered here from its typed MIR to WGSL text. A buffer the body
//! writes (declared `var`: the checker refuses a write to another) is
//! `var<storage, read_write>`, any other `var<storage, read>`: `var`
//! itself changes nothing in the WGSL. The kernel's
//! `FuncDef` is removed from the module (it has no CPU meaning) and a
//! companion `<name>__wgsl() -> str` is added, returning the WGSL
//! source: `kernel(dev, add__wgsl(), "add")` compiles it. Its scalars
//! are one storage binding of u32 words after the buffers, built by the
//! companion `<name>__params(...)` (a function of the module, made in
//! the HIR by `params_companion`). A `@kernel def` with a result is a
//! kernel function: a WGSL function in each kernel's source that reaches
//! it, with no CPU code and no companion; one that takes its caller's
//! memory (a buffer, an AtomicBuffer, a Workgroup array) is written once
//! for each list of bindings it is called with (see `Template`).
//!
//! Semantics pinned for kernels (spec/stdlib.md §std.gpu): integer
//! arithmetic wraps (WGSL has no i64; pat `int` is i32 in a kernel, like
//! simd lanes), `float` is f32 (no f64 in WGSL), and a division where the
//! CPU stops gives WGSL's value (an integer `/` by zero the dividend, `%`
//! by zero 0). Every other construct is emitted with the CPU's
//! meaning or refused here, at its line and column: a construct WGSL
//! computes otherwise than the CPU, or not at all, is a compile error.

use crate::check::Type;
use crate::lexer::Span;
use crate::mir::{MirBlock, MirExpr, MirExprKind, MirModule, MirStmt, MirStmtKind, Unsupported};
use crate::num::Num;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

type KResult<T> = Result<T, Unsupported>;

/// An error of a kernel, at its construct (a span the program has).
fn kerr(message: impl Into<String>, at: Span) -> Unsupported {
    Unsupported { message: message.into(), at: (at.line > 0).then_some(at) }
}

/// A module-level name, as a kernel reads it.
enum Global<'a> {
    /// `NAME = value` (`var NAME = value` when mutable, or assigned again)
    Value { mutable: bool, value: &'a MirExpr, span: Span },
    /// `NAME = OTHER`
    Alias { mutable: bool, from: &'a str, span: Span },
    /// a function, a class, an enum
    Other(&'static str),
}

/// The module-level names of the linked program (a name an imported
/// module defines may be qualified, `mod.NAME`).
fn module_globals(stmts: &[MirStmt]) -> HashMap<&str, Global<'_>> {
    let mut g: HashMap<&str, Global<'_>> = HashMap::new();
    for st in stmts {
        match &st.kind {
            MirStmtKind::Let { mutable, name, value } => {
                g.insert(name.as_str(), Global::Value { mutable: *mutable, value, span: st.span });
            }
            MirStmtKind::BorrowRef { mutable, from, to } | MirStmtKind::Move { mutable, from, to } => {
                g.insert(to.as_str(), Global::Alias { mutable: *mutable, from: from.as_str(), span: st.span });
            }
            // a module-level name assigned again changes at run time
            MirStmtKind::Assign { target, .. } | MirStmtKind::AugAssign { target, .. } => {
                if let MirExprKind::Name(n) = &target.kind {
                    match g.get_mut(n.as_str()) {
                        Some(Global::Value { mutable, .. }) | Some(Global::Alias { mutable, .. }) => *mutable = true,
                        _ => {}
                    }
                }
            }
            MirStmtKind::FuncDef(f) => {
                g.insert(f.name.as_str(), Global::Other("function"));
            }
            MirStmtKind::ClassDef(c) => {
                g.insert(c.def.name.as_str(), Global::Other("class"));
            }
            MirStmtKind::EnumDef(e) => {
                g.insert(e.def.name.as_str(), Global::Other("enum"));
            }
            _ => {}
        }
    }
    g
}

fn is_kernel_def(st: &MirStmt) -> bool {
    matches!(&st.kind, MirStmtKind::FuncDef(f) if f.decorators.iter().any(|d| d.name == "kernel"))
}

/// Is a `@kernel def` with this result an entry point (its result is
/// `none`), rather than a kernel function (it returns a value)?
pub fn kernel_entry(ret: &Option<crate::ast::TypeExpr>) -> bool {
    match ret {
        None => true,
        Some(crate::ast::TypeExpr::Name(n)) => n == "none",
        _ => false,
    }
}

/// The type of an entry point's scalar parameter, as it is written
/// (`int`, `float`, `bool`, `int32`, `uint32`, `float32`, `uint64`, each
/// also as `var T`): the parameter travels as one 32-bit word, a `uint64`
/// as two (its low word first).
pub fn scalar_word(t: &crate::ast::TypeExpr) -> Option<&'static str> {
    let t = match t {
        crate::ast::TypeExpr::MutRef(inner) => &**inner,
        t => t,
    };
    match t {
        crate::ast::TypeExpr::Name(n) => ["int", "float", "bool", "int32", "uint32", "float32", "uint64"].into_iter().find(|s| s == n),
        _ => None,
    }
}

/// The companion of a `@kernel` entry point: `<name>__params(<its scalar
/// parameters, with their names, types and defaults, in their order>) ->
/// list[uint32]`, the parameter words `GpuBatch.run` and `dispatch` bind
/// after the buffers. An `int` or an `int32` gives its two's-complement
/// word (an `int` outside int32's range is a panic naming the kernel and
/// the parameter), a `float` or a `float32` its float32 bits (`f32_bits`
/// rounds a float), a `bool` 0 or 1, a `uint64` its low word then its
/// high word. Its spans are the kernel's line and
/// column, at offsets of their own (the checker keys types by span).
pub fn params_companion(f: &crate::ast::FuncDef, at: Span) -> Option<crate::ast::Stmt> {
    use crate::ast::{Param, ParamKind, StmtKind, TypeExpr};
    if !f.decorators.iter().any(|d| d.name == "kernel") || !kernel_entry(&f.ret) {
        return None;
    }
    let scalars: Vec<(&str, &'static str, &Param)> = f
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            ParamKind::Normal { name, ty: Some(t), .. } => scalar_word(t).map(|k| (name.as_str(), k, p)),
            _ => None,
        })
        .collect();
    let mut src = format!("def {}__params() -> list[uint32]:\n", f.name);
    src.push_str(&format!(
        "    \"\"\"The parameter words of the @kernel `{}`: one 32-bit word a scalar\n    parameter, in their order.\n\n",
        f.name
    ));
    for (n, _, _) in &scalars {
        src.push_str(&format!("    {}: the kernel's `{}`.\n", n, n));
    }
    src.push_str("    returns: the words.\n    \"\"\"\n");
    let mut words = Vec::new();
    for (n, k, _) in &scalars {
        // std.gpu's converters (a parameter named like a function the body
        // would call, `str` or `f32_bits`, hides none of them)
        words.push(match *k {
            "int" => format!("__gpu_word_int({}, \"{}\", \"{}\")", n, f.name, n),
            "int32" => format!("__gpu_word_int32({})", n),
            "uint32" => n.to_string(),
            "float" => format!("__gpu_word_float({})", n),
            "float32" => format!("__gpu_word_float32({})", n),
            "uint64" => format!("__gpu_word_uint64_low({}), __gpu_word_uint64_high({})", n, n),
            _ => format!("__gpu_word_bool({})", n),
        });
    }
    src.push_str(&format!("    return [{}]\n", words.join(", ")));
    let mut tokens = crate::lexer::lex_file(&src, at.file).ok()?;
    // the kernel's position, at offsets no source text has
    let base = (1usize << 48) + at.start * (1 << 16);
    for t in tokens.iter_mut() {
        t.span = Span { start: base + t.span.start, end: base + t.span.end, line: at.line, col: at.col, file: at.file };
    }
    let mut m = crate::parser::parse(tokens).ok()?;
    let mut st = m.stmts.pop()?;
    st.span = at;
    if let StmtKind::FuncDef(c) = &mut st.kind {
        // the kernel's own parameters: a value each (a `var` one is the
        // kernel's local, the host gives a value)
        c.params = scalars
            .iter()
            .map(|(_, _, p)| match &p.kind {
                ParamKind::Normal { name, ty, default } => Param {
                    kind: ParamKind::Normal {
                        name: name.clone(),
                        ty: ty.as_ref().map(|t| match t {
                            TypeExpr::MutRef(inner) => (**inner).clone(),
                            t => t.clone(),
                        }),
                        default: default.clone(),
                    },
                },
                _ => (*p).clone(),
            })
            .collect();
    }
    Some(st)
}

/// Lower every `@kernel` FuncDef in the module to WGSL: fill
/// `module.kernels` (name → WGSL source), remove the FuncDefs, add the
/// `<name>__wgsl` companions.
pub fn emit(module: &mut MirModule) -> Result<(), Unsupported> {
    if !module.stmts.iter().any(is_kernel_def) {
        return Ok(());
    }
    // each kernel entry's WGSL, by its name
    let mut sources: HashMap<String, String> = HashMap::new();
    {
        let globals = module_globals(&module.stmts);
        // the kernel functions: each lowered once (its errors are the
        // program's whether a kernel reaches it or not), then written into
        // each kernel's WGSL that reaches it
        let mut names: Vec<&str> = Vec::new();
        for st in module.stmts.iter().filter(|s| is_kernel_def(s)) {
            if let MirStmtKind::FuncDef(f) = &st.kind {
                if !kernel_entry(&f.ret) {
                    names.push(f.name.as_str());
                }
            }
        }
        names.sort();
        let mut wnames: HashMap<String, String> = HashMap::new();
        let mut taken: HashSet<String> = HashSet::new();
        for n in &names {
            let base = format!("pat_fn_{}", n.replace('.', "_"));
            let mut w = format!("{}__", base);
            let mut k = 1;
            while taken.contains(&w) {
                k += 1;
                w = format!("{}_{}__", base, k);
            }
            taken.insert(w.clone());
            wnames.insert(n.to_string(), w);
        }
        // the kernel functions that take their caller's memory
        let mut tmpls: HashMap<String, Template<'_>> = HashMap::new();
        for st in module.stmts.iter().filter(|s| is_kernel_def(s)) {
            if let MirStmtKind::FuncDef(f) = &st.kind {
                if !kernel_entry(&f.ret) {
                    let bufs: Vec<Option<(Bound, bool)>> = f
                        .params
                        .iter()
                        .filter_map(|p| match &p.kind {
                            crate::ast::ParamKind::Normal { name, .. } => Some(match param_type(f, name) {
                                Some(Type::Class(cn, _)) if cn == "GpuBuffer" => Some((Bound::Storage, declared_var(p))),
                                Some(Type::Class(cn, _)) if cn == "AtomicBuffer" => Some((Bound::Atomic, true)),
                                Some(Type::Class(cn, _)) if cn == "Workgroup" => Some((Bound::Workgroup, true)),
                                _ => None,
                            }),
                            _ => None,
                        })
                        .collect();
                    if bufs.iter().any(|b| b.is_some()) {
                        tmpls.insert(f.name.clone(), Template { f, at: st.span, bufs });
                    }
                }
            }
        }
        // each lowered once on its own parameters' names (its errors are
        // the program's; the text of a function that takes its caller's
        // memory is its instances')
        let mut fns: BTreeMap<String, KernelFn> = BTreeMap::new();
        for st in module.stmts.iter().filter(|s| is_kernel_def(s)) {
            if let MirStmtKind::FuncDef(f) = &st.kind {
                if !kernel_entry(&f.ret) {
                    let insts = RefCell::new(Instances::default());
                    fns.insert(f.name.clone(), emit_kernel_fn(f, &globals, &wnames, &tmpls, &insts, st.span, None)?);
                }
            }
        }
        no_recursion(&fns)?;
        for st in module.stmts.iter().filter(|s| is_kernel_def(s)) {
            if let MirStmtKind::FuncDef(f) = &st.kind {
                if kernel_entry(&f.ret) {
                    sources.insert(f.name.clone(), emit_kernel(f, &globals, &wnames, &tmpls, &fns, st.span)?);
                }
            }
        }
    }
    let mut out = Vec::new();
    for stmt in std::mem::take(&mut module.stmts) {
        match &stmt.kind {
            // a kernel function is WGSL only: no CPU code, no companion
            MirStmtKind::FuncDef(f) if f.decorators.iter().any(|d| d.name == "kernel") && !kernel_entry(&f.ret) => {}
            MirStmtKind::FuncDef(f) if f.decorators.iter().any(|d| d.name == "kernel") => {
                // (the same statements and test as the loop above)
                let wgsl = sources.remove(&f.name).expect("every kernel entry's WGSL is emitted before the module is rewritten");
                module.kernels.insert(f.name.clone(), wgsl.clone());
                // the companion: `<name>__wgsl() -> str` returning the source
                let companion = crate::mir::MirFunc {
                    name: format!("{}__wgsl", f.name),
                    type_params: vec![],
                    params: vec![],
                    ret: Some(crate::ast::TypeExpr::Name("str".to_string())),
                    throws: vec![],
                    doc: Some(format!("The WGSL source of the @kernel `{}`.", f.name)),
                    body: MirBlock {
                        stmts: vec![MirStmt {
                            kind: MirStmtKind::Return {
                                value: Some(MirExpr {
                                    kind: MirExprKind::Str(wgsl),
                                    ty: Some(Type::Str),
                                    span: stmt.span,
                                }),
                            },
                            span: stmt.span,
                        }],
                        drops: vec![],
                    },
                    is_async: false,
                    is_export: false,
                    decorators: vec![],
                    sig: Some(Type::Function(vec![], Box::new(Type::Str))),
                };
                out.push(MirStmt { kind: MirStmtKind::FuncDef(companion), span: stmt.span });
            }
            _ => out.push(stmt),
        }
    }
    module.stmts = out;
    Ok(())
}

/// The WGSL type of a pat type in a kernel: `int` is i32, `float` f32,
/// `uint64` u64; the integers narrower than 32 bits have no WGSL type a
/// kernel computes them in (their arithmetic would wrap at 32 bits).
fn wgsl_type(t: &Type) -> Result<String, String> {
    Ok(match t {
        Type::Int => "i32".to_string(),
        Type::Float => "f32".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Char => "u32".to_string(),
        Type::Num(k) => match k {
            Num::I32 => "i32".to_string(),
            Num::U32 => "u32".to_string(),
            Num::F32 => "f32".to_string(),
            Num::F16 => "f16".to_string(), // with `enable f16;` (emitted when a kernel uses f16)
            Num::I8 | Num::I16 => return Err(format!("{} is not a kernel type: a kernel computes in 32-bit words, use int32", k.name())),
            Num::U8 | Num::U16 => return Err(format!("{} is not a kernel type: a kernel computes in 32-bit words, use uint32", k.name())),
            // WGSL's u64 (the device's SHADER_INT64)
            Num::U64 => "u64".to_string(),
            Num::BF16 => return Err("bfloat16 is not in WGSL".to_string()),
        },
        Type::Simd(lane, _) if matches!(&**lane, Type::Num(Num::U64)) => {
            return Err("a kernel's simd vectors hold 32-bit numbers or float16 (simd[uint64, 4] is not in pat's kernels)".to_string())
        }
        Type::Simd(lane, n) if matches!(&**n, Type::Const(4)) => format!("vec4<{}>", wgsl_type(lane)?),
        Type::Simd(_, _) => return Err("a kernel's simd vectors have 4 lanes".to_string()),
        other => return Err(format!("type `{:?}` has no WGSL form in a kernel", other)),
    })
}

/// A type no kernel expression may have (an integer narrower than 32
/// bits, bfloat16, a simd of those, of uint64 or of another lane count):
/// the reason, else None.
fn bad_kernel_type(t: &Type) -> Option<String> {
    match t {
        Type::Num(_) | Type::Simd(_, _) => wgsl_type(t).err(),
        _ => None,
    }
}

/// The WGSL type of a `CoopMat[M, N, T, Role]`: naga spells these
/// `coop_mat8x8<elem, R>` / `coop_mat16x16<elem, R>` with R in A, B, C.
fn wgsl_coopmat(args: &[Type]) -> Result<String, String> {
    let bad = || "a CoopMat is CoopMat[8, 8, T, R] or CoopMat[16, 16, T, R]".to_string();
    if args.len() != 4 {
        return Err(bad());
    }
    let (Type::Const(m), Type::Const(n)) = (&args[0], &args[1]) else {
        return Err(bad());
    };
    if m != n || (*m != 8 && *m != 16) {
        return Err(bad());
    }
    let elem = match &args[2] {
        Type::Num(k) => wgsl_type(&Type::Num(*k))?,
        other => return Err(format!("a CoopMat's elements are float16 or float32, not `{:?}`", other)),
    };
    let role = match &args[3] {
        Type::Const(0) => "A",
        Type::Const(1) => "B",
        Type::Const(2) => "C",
        _ => return Err("a CoopMat's Role is A, B or C".to_string()),
    };
    Ok(format!("coop_mat{}x{}<{}, {}>", m, m, elem, role))
}

/// Does this type mention a CoopMat (and is it f16)? Used to emit the
/// `enable` directives and pick the workgroup size.
fn scan_ty(t: &Option<Type>, coopmat: &mut bool, f16: &mut bool, coop_m: &mut i128) {
    let Some(t) = t else { return };
    match t {
        Type::Class(n, args) if n == "CoopMat" && args.len() == 4 => {
            *coopmat = true;
            if let Type::Const(m) = &args[0] {
                if *m > *coop_m {
                    *coop_m = *m;
                }
            }
            if matches!(args.get(2), Some(Type::Num(Num::F16))) {
                *f16 = true;
            }
        }
        Type::Class(n, args) if n == "GpuBuffer" => {
            if matches!(args.get(0), Some(Type::Num(Num::F16))) {
                *f16 = true;
            }
        }
        Type::Num(Num::F16) => *f16 = true,
        _ => {}
    }
}

/// What a kernel parameter is bound as.
#[derive(Clone, Copy, PartialEq)]
enum Bound {
    Storage,
    Workgroup,
    Id,
    /// an AtomicBuffer: `array<atomic<T>>`, read and written by its
    /// methods
    Atomic,
}

/// A kernel function, lowered once: its WGSL definition and what it needs.
struct KernelFn {
    /// `fn <its WGSL name>(...) -> T { ... }`
    text: String,
    /// the helper functions its body calls
    helpers: BTreeMap<String, String>,
    /// the kernel functions it calls, at their first call
    calls: BTreeMap<String, Span>,
    /// does it compute in float16 (`enable f16;`)
    f16: bool,
}

/// A kernel function that takes its caller's memory (a GpuBuffer, an
/// AtomicBuffer, a Workgroup array). WGSL has no such parameter: a
/// pointer to storage as a function's parameter needs the language
/// feature `unrestricted_pointer_parameters`, which naga 29 does not
/// implement. The function is written once for each set of bindings a
/// kernel calls it with (an instance), its body reading and writing the
/// bindings themselves.
struct Template<'m> {
    f: &'m crate::mir::MirFunc,
    at: Span,
    /// each normal parameter: how its memory is bound and whether the
    /// function may write it (a `var` GpuBuffer, an AtomicBuffer, a
    /// Workgroup array), None for a value
    bufs: Vec<Option<(Bound, bool)>>,
}

/// The instances one kernel's source asks for.
#[derive(Default)]
struct Instances {
    /// (the function, its bindings' WGSL names) -> the instance's WGSL name
    names: HashMap<(String, Vec<String>), String>,
    /// the instances asked for, not yet written
    pending: Vec<(String, Vec<String>, String)>,
    /// the WGSL names given
    taken: HashSet<String>,
}

impl Instances {
    /// The WGSL name of the instance of `f` (WGSL name `base`) on the
    /// bindings `globals`, asked for when it is new.
    fn instance(&mut self, f: &str, globals: &[String], base: &str, kfns: &HashMap<String, String>) -> String {
        let key = (f.to_string(), globals.to_vec());
        if let Some(w) = self.names.get(&key) {
            return w.clone();
        }
        let stem = base.trim_end_matches('_');
        let mut k = self.names.keys().filter(|(g, _)| g == f).count() + 1;
        let mut w = format!("{}__on{}__", stem, k);
        while self.taken.contains(&w) || kfns.values().any(|v| *v == w) {
            k += 1;
            w = format!("{}__on{}__", stem, k);
        }
        self.taken.insert(w.clone());
        self.names.insert(key, w.clone());
        self.pending.push((f.to_string(), globals.to_vec(), w.clone()));
        w
    }
}

/// The memory the statements' calls of kernel functions may write: the
/// names passed to a `var` GpuBuffer, an AtomicBuffer or a Workgroup
/// parameter, each with the place of its first such call.
fn written_through_calls(stmts: &[MirStmt], tmpls: &HashMap<String, Template<'_>>, out: &mut HashMap<String, Span>) {
    stmt_exprs(stmts, &mut |e| {
        let MirExprKind::Call { func, args, .. } = &e.kind else { return };
        let MirExprKind::Name(n) = &func.kind else { return };
        let Some(t) = tmpls.get(n) else { return };
        for (a, b) in args.iter().zip(t.bufs.iter()) {
            if let (MirExprKind::Name(x) | MirExprKind::Move { name: x }, Some((_, true))) = (&a.kind, b) {
                out.entry(x.clone()).or_insert(a.span);
            }
        }
    });
}

/// The kernel's scalar type of a parameter (`var T` is a T), when it is
/// one.
fn scalar_type(t: &Type) -> Option<&Type> {
    match t {
        Type::MutRef(inner) => scalar_type(inner),
        Type::Int | Type::Float | Type::Bool | Type::Num(Num::I32 | Num::U32 | Num::F32 | Num::U64) => Some(t),
        _ => None,
    }
}

/// The names a body gives a new value in the scope of its parameters:
/// assigned at any depth (`n = v`, `n += v`), or declared again at its
/// top level (`var n = v`). Such a parameter is a `var` copy in WGSL.
fn rebound_names(stmts: &[MirStmt]) -> HashSet<String> {
    let mut out = HashSet::new();
    assigned_names(stmts, &mut out);
    for st in stmts {
        match &st.kind {
            MirStmtKind::Let { name, .. } => {
                out.insert(name.clone());
            }
            MirStmtKind::BorrowRef { to, .. } | MirStmtKind::Move { to, .. } => {
                out.insert(to.clone());
            }
            _ => {}
        }
    }
    out
}

/// Does the block end in a `return` on every path, as WGSL reads it (a
/// last `return`, or an `if` with an `else` whose branches each do)?
fn ends_in_return(stmts: &[MirStmt]) -> bool {
    match stmts.last().map(|s| &s.kind) {
        Some(MirStmtKind::Return { .. }) => true,
        Some(MirStmtKind::If { body, elifs, orelse: Some(o), .. }) => {
            ends_in_return(&body.stmts) && elifs.iter().all(|(_, b)| ends_in_return(&b.stmts)) && ends_in_return(&o.stmts)
        }
        _ => false,
    }
}

/// Can control leave the statements at their end (a path without a
/// `return`)? A `while true` without a `break` of its own does not.
fn falls_through(stmts: &[MirStmt]) -> bool {
    fn breaks(stmts: &[MirStmt]) -> bool {
        stmts.iter().any(|st| match &st.kind {
            MirStmtKind::Break => true,
            MirStmtKind::If { body, elifs, orelse, .. } => {
                breaks(&body.stmts) || elifs.iter().any(|(_, b)| breaks(&b.stmts)) || orelse.as_ref().is_some_and(|o| breaks(&o.stmts))
            }
            MirStmtKind::Block { block } => breaks(&block.stmts),
            _ => false,
        })
    }
    stmts.iter().all(|st| match &st.kind {
        MirStmtKind::Return { .. } | MirStmtKind::Break | MirStmtKind::Continue => false,
        MirStmtKind::If { body, elifs, orelse: Some(o), .. } => {
            falls_through(&body.stmts) || elifs.iter().any(|(_, b)| falls_through(&b.stmts)) || falls_through(&o.stmts)
        }
        MirStmtKind::While { cond, body } if matches!(cond.kind, MirExprKind::Bool(true)) => breaks(&body.stmts),
        _ => true,
    })
}

/// A kernel function (`@kernel def f(x: float32) -> float32`) as a WGSL
/// function: its parameters are values (one the body assigns or declares
/// again is a `var` copy), its own names in its own scope (the buffers
/// of the kernels that call it are not its names). A parameter that is
/// its caller's memory (a Template's) is no WGSL parameter: `inst` gives
/// the instance's WGSL name and the WGSL names of the bindings, one each
/// such parameter in their order; without it each reads as its own name
/// (the function lowered once for its errors).
fn emit_kernel_fn<'a>(
    f: &crate::mir::MirFunc,
    globals: &'a HashMap<&'a str, Global<'a>>,
    wnames: &'a HashMap<String, String>,
    tmpls: &'a HashMap<String, Template<'a>>,
    insts: &'a RefCell<Instances>,
    at: Span,
    inst: Option<(&str, &[String])>,
) -> KResult<KernelFn> {
    let Some(Type::Function(ps, ret)) = &f.sig else {
        return Err(kerr(format!("the kernel function `{}`: its signature is not known", f.name), at));
    };
    let ret: Type = (**ret).clone();
    let wret = wgsl_type(&ret).map_err(|m| kerr(format!("the kernel function `{}` returns {}", f.name, m), at))?;
    // its value on every path (the CPU's value past the end is none)
    if falls_through(&f.body.stmts) {
        return Err(kerr(
            format!("the kernel function `{}` can reach its end without a `return`: every path of a kernel function returns its value", f.name),
            at,
        ));
    }
    let mut f16 = false;
    let (mut coopmat, mut coop_m) = (false, 0i128);
    scan_ty(&Some(ret.clone()), &mut coopmat, &mut f16, &mut coop_m);
    for p in ps {
        scan_ty(&Some(p.clone()), &mut coopmat, &mut f16, &mut coop_m);
    }
    for st in &f.body.stmts {
        crate::mir_expr::each_stmt_expr(st, &mut |e| scan_ty(&e.ty, &mut coopmat, &mut f16, &mut coop_m));
    }
    let mut e = Emitter {
        indent: 1,
        globals,
        scopes: vec![HashMap::new()],
        bound: HashMap::new(),
        helpers: BTreeMap::new(),
        uniq: 0,
        at,
        kfns: wnames,
        calls: BTreeMap::new(),
        ret: Some(ret.clone()),
        sg_size: false,
        sg_inv: false,
        hoist: None,
        tmpls,
        insts,
        alias: HashMap::new(),
        shadowed: inst.map(|(_, gs)| gs.iter().cloned().collect()).unwrap_or_default(),
    };
    let rebound = rebound_names(&f.body.stmts);
    // the memory it writes: a GpuBuffer among it is declared `var`
    let mut written: HashMap<String, Span> = HashMap::new();
    written_buffers(&f.body.stmts, &mut written);
    written_through_calls(&f.body.stmts, tmpls, &mut written);
    let bufs = tmpls.get(&f.name).map(|t| t.bufs.as_slice()).unwrap_or(&[]);
    let mut params = Vec::new();
    let mut prelude = String::new();
    let mut i = 0;
    let mut nbind = 0;
    for p in &f.params {
        let crate::ast::ParamKind::Normal { name, .. } = &p.kind else { continue };
        let Some(t) = ps.get(i) else { break };
        // its caller's memory: the binding itself
        if let Some(Some((b, may_write))) = bufs.get(i) {
            if let (Bound::Storage, false, Some(w)) = (b, may_write, written.get(name)) {
                return Err(kerr(
                    format!("cannot write to the buffer `{0}`: a kernel function's buffer declared without `var` is read-only (declare it `{0}: var GpuBuffer[...]`)", name),
                    *w,
                ));
            }
            if rebound.contains(name) {
                return Err(kerr(format!("the kernel function `{}`: its parameter `{}` is its caller's memory: it is read and written by element, not given a new value", f.name, name), at));
            }
            let g = match inst {
                Some((_, gs)) => gs.get(nbind).cloned().unwrap_or_else(|| ident(name)),
                None => ident(name),
            };
            nbind += 1;
            e.bound.insert(name.clone(), *b);
            e.alias.insert(name.clone(), g);
            e.declare(name, String::new());
            i += 1;
            continue;
        }
        let w = wgsl_type(t).map_err(|m| kerr(format!("the kernel function `{}`: parameter `{}`: {}", f.name, name, m), at))?;
        // a WGSL parameter is a value: one the body changes is copied
        if rebound.contains(name) {
            params.push(format!("pat_in{}__: {}", i, w));
            let _ = writeln!(prelude, "    var {} = pat_in{}__;", e.local(name), i);
        } else {
            params.push(format!("{}: {}", e.local(name), w));
        }
        e.declare(name, w);
        i += 1;
    }
    let mut body = String::new();
    e.scopes.push(HashMap::new());
    e.block(&f.body, &mut body)?;
    // every path returns (the checker's rule); WGSL reads a loop as one
    // that may end: a last `return` no pass reaches
    if !ends_in_return(&f.body.stmts) {
        let _ = writeln!(body, "    return {}();", wret);
    }
    let mut text = String::new();
    let wname = inst.map(|(w, _)| w.to_string()).unwrap_or_else(|| wnames[&f.name].clone());
    let _ = writeln!(text, "fn {}({}) -> {} {{", wname, params.join(", "), wret);
    text.push_str(&prelude);
    text.push_str(&body);
    let _ = writeln!(text, "}}");
    Ok(KernelFn { text, helpers: e.helpers, calls: e.calls, f16 })
}

/// WGSL has no recursion: a kernel function that reaches itself, directly
/// or through others, is an error naming the cycle, at the call that
/// closes it.
fn no_recursion(fns: &BTreeMap<String, KernelFn>) -> KResult<()> {
    fn visit<'a>(n: &'a str, fns: &'a BTreeMap<String, KernelFn>, stack: &mut Vec<&'a str>, done: &mut HashSet<&'a str>) -> KResult<()> {
        if done.contains(n) {
            return Ok(());
        }
        stack.push(n);
        if let Some(k) = fns.get(n) {
            for (c, at) in &k.calls {
                if let Some(pos) = stack.iter().position(|s| *s == c.as_str()) {
                    let mut cycle: Vec<String> = stack[pos..].iter().map(|s| format!("`{}`", s)).collect();
                    cycle.push(format!("`{}`", c));
                    return Err(kerr(format!("a kernel function cannot reach itself (WGSL has no recursion): {}", cycle.join(" -> ")), *at));
                }
                visit(c, fns, stack, done)?;
            }
        }
        stack.pop();
        done.insert(n);
        Ok(())
    }
    let mut done = HashSet::new();
    for n in fns.keys() {
        visit(n, fns, &mut Vec::new(), &mut done)?;
    }
    Ok(())
}

/// The kernel functions a kernel reaches from its own calls, each once,
/// the ones a function calls before it.
fn reached<'a>(calls: &'a BTreeMap<String, Span>, fns: &'a BTreeMap<String, KernelFn>) -> Vec<&'a str> {
    fn visit<'a>(n: &'a str, fns: &'a BTreeMap<String, KernelFn>, out: &mut Vec<&'a str>) {
        if out.contains(&n) {
            return;
        }
        if let Some(k) = fns.get(n) {
            // (no cycle: no_recursion ran first)
            for c in k.calls.keys() {
                visit(c, fns, out);
            }
        }
        out.push(n);
    }
    let mut out = Vec::new();
    for c in calls.keys() {
        visit(c, fns, &mut out);
    }
    out
}

fn emit_kernel(
    f: &crate::mir::MirFunc,
    globals: &HashMap<&str, Global<'_>>,
    wnames: &HashMap<String, String>,
    tmpls: &HashMap<String, Template<'_>>,
    fns: &BTreeMap<String, KernelFn>,
    at: Span,
) -> KResult<String> {
    let mut s = String::new();
    let mut bindings = String::new();
    let mut params = String::new();
    let mut prelude = String::new();
    let mut nbuf = 0usize;
    // the Workgroup arrays: (name, WGSL element type, length)
    let mut workgroup_vars: Vec<(String, String, i128)> = Vec::new();
    // scan for CoopMat / f16 to emit the `enable` directives and pick the
    // workgroup size (a coopmat MxM wants an MxM workgroup)
    let mut coopmat = false;
    let mut f16 = false;
    let mut coop_m: i128 = 0;
    for p in &f.params {
        if let crate::ast::ParamKind::Normal { name, .. } = &p.kind {
            scan_ty(&param_type(f, name), &mut coopmat, &mut f16, &mut coop_m);
        }
    }
    for st in &f.body.stmts {
        crate::mir_expr::each_stmt_expr(st, &mut |e| scan_ty(&e.ty, &mut coopmat, &mut f16, &mut coop_m));
    }
    // the buffers the body writes: each is declared `var` (the checker
    // refuses a write to another, at the write)
    let mut written: HashMap<String, Span> = HashMap::new();
    written_buffers(&f.body.stmts, &mut written);
    written_through_calls(&f.body.stmts, tmpls, &mut written);
    let entry = f.name.rsplit('.').next().unwrap_or(&f.name);
    let insts = RefCell::new(Instances::default());
    if wgsl_reserved(entry) {
        return Err(kerr(format!("a @kernel cannot be named `{}`: the word is WGSL's", entry), at));
    }
    let mut e = Emitter {
        indent: 1,
        globals,
        scopes: vec![HashMap::new()],
        bound: HashMap::new(),
        helpers: BTreeMap::new(),
        uniq: 0,
        at,
        kfns: wnames,
        calls: BTreeMap::new(),
        ret: None,
        sg_size: false,
        sg_inv: false,
        hoist: None,
        tmpls,
        insts: &insts,
        alias: HashMap::new(),
        shadowed: HashSet::new(),
    };
    // the scalars: one word each of the parameter words, bound after the
    // buffers and read once; one the body changes is a `var`
    let rebound = rebound_names(&f.body.stmts);
    let mut nscalar = 0usize;
    for p in &f.params {
        let crate::ast::ParamKind::Normal { name, .. } = &p.kind else { continue };
        let pt = param_type(f, name);
        let declared_var = declared_var(p);
        let id = ident(name);
        let bad = |m: String| kerr(format!("@kernel `{}`: parameter `{}`: {}", f.name, name, m), at);
        if let Some(t) = pt.as_ref().and_then(scalar_type) {
            let w = wgsl_type(t).map_err(bad)?;
            let word = format!("pat_params__[{}u]", nscalar);
            let value = match w.as_str() {
                "u32" => word,
                "bool" => format!("({} != 0u)", word),
                // two words, the low one first
                "u64" => format!("(u64(pat_params__[{}u]) << 32u) | u64({})", nscalar + 1, word),
                _ => format!("bitcast<{}>({})", w, word),
            };
            let kw = if rebound.contains(name) { "var" } else { "let" };
            let _ = writeln!(prelude, "{} {}: {} = {};", kw, id, w, value);
            nscalar += if w == "u64" { 2 } else { 1 };
            e.declare(name, w);
            continue;
        }
        let wt = pt.as_ref().and_then(|t| wgsl_type(t).ok()).unwrap_or_default();
        match pt {
            Some(Type::Class(cn, args)) if cn == "Workgroup" && args.len() == 2 => {
                let elem = wgsl_type(&args[0]).map_err(bad)?;
                let Type::Const(len) = &args[1] else {
                    return Err(kerr(format!("@kernel `{}`: Workgroup `{}` needs a constant length", f.name, name), at));
                };
                let _ = writeln!(bindings, "var<workgroup> {}: array<{}, {}>;", id, elem, len);
                workgroup_vars.push((id.clone(), elem, *len));
                e.bound.insert(name.clone(), Bound::Workgroup);
            }
            // a buffer the body writes read_write, another read (the
            // driver may then cache its reads); `var` is the checker's
            // rule and changes nothing here
            Some(Type::Class(cn, args)) if cn == "GpuBuffer" => {
                let elem = wgsl_type(&args[0]).map_err(bad)?;
                if let (false, Some(at)) = (declared_var, written.get(name)) {
                    return Err(kerr(
                        format!("cannot write to the buffer `{0}`: a @kernel's buffer declared without `var` is read-only (declare it `{0}: var GpuBuffer[...]`)", name),
                        *at,
                    ));
                }
                let access = if written.contains_key(name) { "read_write" } else { "read" };
                let _ = writeln!(bindings, "@group(0) @binding({}) var<storage, {}> {}: array<{}>;", nbuf, access, id, elem);
                nbuf += 1;
                e.bound.insert(name.clone(), Bound::Storage);
            }
            // atomic words: always read-write (a method call writes them,
            // no assignment does)
            Some(Type::Class(cn, args)) if cn == "AtomicBuffer" && args.len() == 1 => {
                let elem = wgsl_type(&args[0]).map_err(bad)?;
                if elem != "u32" && elem != "i32" {
                    return Err(bad(format!("an AtomicBuffer holds uint32 or int32, not {}", elem)));
                }
                let _ = writeln!(bindings, "@group(0) @binding({}) var<storage, read_write> {}: array<atomic<{}>>;", nbuf, id, elem);
                nbuf += 1;
                e.bound.insert(name.clone(), Bound::Atomic);
            }
            Some(Type::Simd(lane, _)) => {
                let lane_t: &Type = lane.as_ref();
                let builtin = match name.as_str() {
                    "local_id" => "local_invocation_id",
                    "group_id" => "workgroup_id",
                    _ => "global_invocation_id",
                };
                let _ = writeln!(params, "@builtin({}) {}__v: vec3<u32>, ", builtin, id);
                match lane_t {
                    // u32 -> i32 needs a per-component conversion in WGSL
                    Type::Int => {
                        let _ = writeln!(prelude, "var {} = vec4<i32>(i32({}__v.x), i32({}__v.y), i32({}__v.z), 0i);", id, id, id, id);
                    }
                    _ => {
                        let _ = writeln!(prelude, "var {} = vec4<u32>({}__v, 0u);", id, id);
                    }
                }
                e.bound.insert(name.clone(), Bound::Id);
            }
            _ => return Err(kerr(format!("@kernel `{}`: parameter `{}` is not a GpuBuffer, a Workgroup, the id or a scalar", f.name, name), at)),
        }
        e.declare(name, wt);
    }
    if nscalar > 0 {
        let _ = writeln!(bindings, "@group(0) @binding({}) var<storage, read> pat_params__: array<u32>;", nbuf);
    }
    let mut body = String::new();
    e.scopes.push(HashMap::new());
    e.block(&f.body, &mut body)?;
    // the kernel functions it reaches, and the helpers they call
    let reach = reached(&e.calls, fns);
    let mut helpers = std::mem::take(&mut e.helpers);
    // the instances of the functions that take its memory, each on the
    // bindings it is called with (an instance may ask for others)
    let mut made: Vec<KernelFn> = Vec::new();
    loop {
        let next = insts.borrow_mut().pending.pop();
        let Some((n, gs, w)) = next else { break };
        let t = &tmpls[&n];
        made.push(emit_kernel_fn(t.f, globals, wnames, tmpls, &insts, t.at, Some((&w, &gs)))?);
    }
    for k in reach.iter().map(|n| &fns[*n]).chain(made.iter()) {
        f16 |= k.f16;
        for (hn, h) in &k.helpers {
            helpers.entry(hn.clone()).or_insert_with(|| h.clone());
        }
    }
    if f16 {
        let _ = writeln!(s, "enable f16;");
    }
    if coopmat {
        let _ = writeln!(s, "enable wgpu_cooperative_matrix;");
    }
    let _ = writeln!(s, "{}", bindings);
    // the helper functions the body calls (`//`, `**`), then the kernel
    // functions, before the entry
    for h in helpers.values() {
        let _ = writeln!(s, "{}", h);
    }
    for n in reach.iter().filter(|n| !tmpls.contains_key(**n)) {
        let _ = writeln!(s, "{}", fns[*n].text);
    }
    for k in made.iter().rev() {
        let _ = writeln!(s, "{}", k.text);
    }
    // the workgroup size: @kernel(WorkgroupSize[X, Y, Z]), else a coopmat's, else 64
    let size_arg = f.decorators.iter().find(|d| d.name == "kernel").and_then(|d| match &d.arg {
        Some(crate::ast::TypeExpr::Generic { name, args }) if name == "WorkgroupSize" => {
            let dims: Vec<i128> = args
                .iter()
                .filter_map(|a| match a {
                    crate::ast::TypeExpr::Const(c) => Some(*c),
                    _ => None,
                })
                .collect();
            if dims.len() == 3 && dims.iter().all(|d| *d > 0) {
                Some(dims)
            } else {
                None
            }
        }
        _ => None,
    });
    let (wgs, threads) = if let Some(d) = size_arg {
        (format!("@compute @workgroup_size({}, {}, {})", d[0], d[1], d[2]), d[0] * d[1] * d[2])
    } else if coopmat && coop_m > 0 {
        (format!("@compute @workgroup_size({}, {})", coop_m, coop_m), coop_m * coop_m)
    } else {
        ("@compute @workgroup_size(64)".to_string(), 64)
    };
    // Workgroup arrays start at zero: every invocation clears a strided
    // share, then a barrier (the pipeline is created without wgpu's own
    // zeroing, which one invocation does alone)
    if !workgroup_vars.is_empty() {
        let _ = writeln!(params, "@builtin(local_invocation_index) pat_lidx__: u32, ");
        for (name, elem, len) in &workgroup_vars {
            let _ = writeln!(
                prelude,
                "for (var pat_i__ = pat_lidx__; pat_i__ < {}u; pat_i__ = pat_i__ + {}u) {{ {}[pat_i__] = {}(); }}",
                len, threads, name, elem
            );
        }
        let _ = writeln!(prelude, "workgroupBarrier();");
    }
    // the subgroup builtins the body reads (WGSL gives them to the entry
    // point only), each declared once
    if e.sg_size {
        let _ = writeln!(params, "@builtin(subgroup_size) pat_sgsize__: u32, ");
    }
    if e.sg_inv {
        let _ = writeln!(params, "@builtin(subgroup_invocation_id) pat_sginv__: u32, ");
    }
    let _ = writeln!(s, "{}", wgs);
    // the entry point is named as the program wrote it: a kernel that
    // links under a qualified name (`__entry__.inv`) keeps its own name
    let _ = writeln!(s, "fn {}({}) {{", entry, params.trim_end_matches(", "));
    let _ = writeln!(s, "{}", prelude);
    s.push_str(&body);
    let _ = writeln!(s, "}}");
    Ok(s)
}

/// Is a parameter declared `var` (a `var GpuBuffer[T]` is a buffer the
/// kernel writes, a `var` scalar one the kernel assigns)?
fn declared_var(p: &crate::ast::Param) -> bool {
    matches!(&p.kind, crate::ast::ParamKind::Normal { ty: Some(crate::ast::TypeExpr::MutRef(_)), .. })
}

/// A normal parameter's resolved type, from the function's signature
/// (the bare type: its `var` is the parameter's annotation's).
fn param_type(f: &crate::mir::MirFunc, name: &str) -> Option<Type> {
    let Type::Function(ps, _) = f.sig.as_ref()? else { return None };
    let mut i = 0;
    for p in &f.params {
        if let crate::ast::ParamKind::Normal { name: n, .. } = &p.kind {
            if n == name {
                return ps.get(i).cloned();
            }
            i += 1;
        }
    }
    None
}

/// WGSL's keywords, its reserved words, and the predeclared names the
/// emitted text calls: a pat name among them is renamed in the WGSL.
const WGSL_WORDS: &[&str] = &[
    // keywords
    "alias", "break", "case", "const", "const_assert", "continue", "continuing", "default", "diagnostic", "discard", "else",
    "enable", "false", "fn", "for", "if", "let", "loop", "override", "requires", "return", "struct", "switch", "true", "var",
    "while",
    // reserved words
    "NULL", "Self", "abstract", "active", "alignas", "alignof", "as", "asm", "asm_fragment", "async", "attribute", "auto",
    "await", "become", "binding_array", "cast", "catch", "class", "co_await", "co_return", "co_yield", "coherent",
    "column_major", "common", "compile", "compile_fragment", "concept", "const_cast", "consteval", "constexpr", "constinit",
    "crate", "debugger", "decltype", "delete", "demote", "demote_to_helper", "do", "dynamic_cast", "enum", "explicit",
    "export", "extends", "extern", "external", "fallthrough", "filter", "final", "finally", "friend", "from", "fxgroup", "get",
    "goto", "groupshared", "highp", "impl", "implements", "import", "inline", "instanceof", "interface", "layout", "lowp",
    "macro", "macro_rules", "match", "mediump", "meta", "mod", "module", "move", "mut", "mutable", "namespace", "new", "nil",
    "noexcept", "noinline", "nointerpolation", "noperspective", "null", "nullptr", "of", "operator", "package", "packoffset",
    "partition", "pass", "patch", "pixelfragment", "precise", "precision", "premerge", "priv", "protected", "pub", "public",
    "readonly", "ref", "regardless", "register", "reinterpret_cast", "require", "resource", "restrict", "self", "set",
    "shared", "sizeof", "smooth", "snorm", "static", "static_assert", "static_cast", "std", "subroutine", "super", "target",
    "template", "this", "thread_local", "throw", "trait", "try", "type", "typedef", "typeid", "typename", "typeof", "union",
    "unless", "unorm", "unsafe", "unsized", "use", "using", "varying", "virtual", "volatile", "wgsl", "where", "with",
    "writeonly", "yield",
    // predeclared names the emitter writes
    "i32", "u32", "f32", "f16", "bool", "vec2", "vec3", "vec4", "array", "atomic", "ptr", "select", "abs", "min", "max",
    "dot", "pow", "arrayLength", "bitcast", "workgroupBarrier", "coopLoad", "coopLoadT", "coopStore", "coopMultiplyAdd",
    "u64", "i64", "atomicLoad", "atomicStore", "atomicAdd", "atomicSub", "atomicMax", "atomicMin", "atomicAnd", "atomicOr",
    "atomicXor", "atomicExchange", "atomicCompareExchangeWeak", "subgroupAdd", "subgroupMul", "subgroupMin", "subgroupMax",
    "subgroupAnd", "subgroupOr", "subgroupXor", "subgroupAll", "subgroupAny", "subgroupExclusiveAdd", "subgroupInclusiveAdd",
    "subgroupExclusiveMul", "subgroupInclusiveMul", "subgroupBallot", "subgroupBroadcastFirst", "subgroupBroadcast",
    "subgroupShuffle", "subgroupShuffleXor", "subgroupShuffleUp", "subgroupShuffleDown", "subgroupBarrier",
];

fn wgsl_reserved(n: &str) -> bool {
    n == "_" || n.starts_with("__") || WGSL_WORDS.contains(&n)
}

/// A pat name as a WGSL identifier: itself, or `pat_<name>__` where the
/// name is WGSL's (a keyword, a reserved word, `_`, a leading `__`) or
/// qualified by the linker (`mod.name`: WGSL's names have no dots).
fn ident(n: &str) -> String {
    if n.contains('.') {
        format!("pat_{}__", n.replace('.', "_"))
    } else if wgsl_reserved(n) {
        format!("pat_{}__", n)
    } else {
        n.to_string()
    }
}

/// The value of an integer literal (`3`, `-3`, a fixed-width one).
fn int_literal(e: &MirExpr) -> Option<i128> {
    match &e.kind {
        MirExprKind::Int(v) => Some(*v),
        MirExprKind::NumLit(k, b) if k.is_int() => Some(k.value(*b)),
        MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e } => int_literal(e).map(|v| -v),
        MirExprKind::UnaryOp { op: crate::ast::UnOp::Pos, e } => int_literal(e),
        _ => None,
    }
}

/// A shift's literal count: an integer literal, or an integer type's
/// conversion of one (`uint64(3)`: naga's constant evaluation has no
/// conversion of a `u64` literal to `u32`, so the count is written as a
/// `u32` literal).
fn count_literal(e: &MirExpr) -> Option<i128> {
    if let Some(v) = int_literal(e) {
        return Some(v);
    }
    let MirExprKind::Call { func, args, .. } = &e.kind else { return None };
    let MirExprKind::Name(n) = &func.kind else { return None };
    let int_type = n == "int" || Num::from_name(n).is_some_and(|k| k.is_int());
    if !int_type || args.len() != 1 || matches!(args[0].ty, Some(Type::Num(k)) if k.is_float()) || matches!(args[0].ty, Some(Type::Float)) {
        return None;
    }
    int_literal(&args[0])
}

/// The text of an integer of a kernel type (`5i`, `5u`), or why it has
/// none (beyond 32 bits).
fn int_text(v: i128, t: &Type) -> Result<String, String> {
    let (k, suffix) = match t {
        Type::Int | Type::Num(Num::I32) => (Num::I32, "i"),
        Type::Num(Num::U32) | Type::Char => (Num::U32, "u"),
        Type::Num(Num::U64) => (Num::U64, "lu"),
        other => return Err(format!("an integer of type `{:?}` has no WGSL form in a kernel", other)),
    };
    let (lo, hi) = k.range();
    if v < lo || v > hi {
        let name = if matches!(t, Type::Int) { "int (int32 in a kernel)".to_string() } else { k.name().to_string() };
        return Err(format!("{} does not fit a kernel's {}: {} to {}", v, name, lo, hi));
    }
    // WGSL has no negative literal: -2147483648i is the negation of an
    // i32 out of range, the abstract integer converted is the value
    if v == i32::MIN as i128 {
        return Ok("i32(-2147483648)".to_string());
    }
    Ok(format!("{}{}", v, suffix))
}

/// The text of a float of a kernel type: `text` (the literal as it has
/// been printed) with the type's suffix when it reads back as the value
/// the CPU rounds the double to, else the rounded value's own digits.
fn float_text(v: f64, text: Option<String>, t: &Type) -> Result<String, String> {
    if !v.is_finite() {
        return Err(format!("{} has no WGSL form: a kernel's floats are finite numbers", v));
    }
    match t {
        Type::Float | Type::Num(Num::F32) => {
            let f = v as f32;
            if !f.is_finite() {
                return Err(format!("{} is beyond float32's range (a kernel's float is float32)", v));
            }
            match text {
                Some(t) if t.parse::<f32>().map(|p| p.to_bits()) == Ok(f.to_bits()) => Ok(format!("{}f", t)),
                _ => Ok(format!("{:?}f", f)),
            }
        }
        Type::Num(Num::F16) => {
            if !Num::F16.round(v).is_finite() {
                return Err(format!("{} is beyond float16's range", v));
            }
            Ok(format!("{:?}h", Num::F16.round(v)))
        }
        other => Err(format!("a float of type `{:?}` has no WGSL form in a kernel", other)),
    }
}

/// A module-level constant's value.
#[derive(Clone, Copy)]
enum Konst {
    Int(i128),
    Float(f64),
    Bool(bool),
}

struct Emitter<'a> {
    indent: usize,
    globals: &'a HashMap<&'a str, Global<'a>>,
    /// the kernel's names in scope (its parameters, then its locals by
    /// block), with their WGSL types ("" where it has none)
    scopes: Vec<HashMap<String, String>>,
    /// the parameters, by how they are bound
    bound: HashMap<String, Bound>,
    /// the helper functions the body calls, by name
    helpers: BTreeMap<String, String>,
    /// a counter for the names the emitter makes (`pat_n1__`)
    uniq: usize,
    /// the statement being emitted (the position of an error in an
    /// expression the program did not write)
    at: Span,
    /// the program's kernel functions: their WGSL names
    kfns: &'a HashMap<String, String>,
    /// the kernel functions the body calls, at their first call
    calls: BTreeMap<String, Span>,
    /// a kernel function's result (None for an entry point)
    ret: Option<Type>,
    /// does the body read subgroup_size() / subgroup_invocation() (the
    /// entry point's builtin parameters)
    sg_size: bool,
    sg_inv: bool,
    /// the `let` lines binding the operands of an atomic method or a
    /// subgroup function that is its statement's value, written before
    /// the statement (Some while that call's operands are emitted)
    hoist: Option<String>,
    /// the kernel functions that take their caller's memory
    tmpls: &'a HashMap<String, Template<'a>>,
    /// the instances of those the kernel's source asks for
    insts: &'a RefCell<Instances>,
    /// a kernel function's parameters that are its caller's memory: the
    /// WGSL name of the binding each reads
    alias: HashMap<String, String>,
    /// the bindings an instance reads: no local is named as one
    shadowed: HashSet<String>,
}

impl Emitter<'_> {
    fn pad(&self, s: &mut String) {
        for _ in 0..self.indent {
            s.push_str("    ");
        }
    }

    /// The position of an expression's error: its own, else its
    /// statement's.
    fn pos(&self, e: &MirExpr) -> Span {
        if e.span.line > 0 {
            e.span
        } else {
            self.at
        }
    }

    fn err(&self, message: impl Into<String>, e: &MirExpr) -> Unsupported {
        kerr(message, self.pos(e))
    }

    fn declare(&mut self, n: &str, wgsl_ty: String) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(n.to_string(), wgsl_ty);
        }
    }

    fn is_local(&self, n: &str) -> bool {
        self.scopes.iter().any(|s| s.contains_key(n))
    }

    /// A parameter's binding, when `n` names one (and no local shadows it).
    fn bound_as(&self, n: &str) -> Option<Bound> {
        if self.scopes.iter().skip(1).any(|s| s.contains_key(n)) {
            return None;
        }
        self.bound.get(n).copied()
    }

    /// The WGSL type of `n` when the WGSL scope being written declares it
    /// (a block's, or the function's: its parameters and the body's top
    /// level; a buffer is the module's).
    fn in_this_scope(&self, n: &str) -> Option<&String> {
        let top = self.scopes.len() - 1;
        if let Some(t) = self.scopes[top].get(n) {
            return Some(t);
        }
        if top == 1 && !matches!(self.bound.get(n), Some(Bound::Storage | Bound::Workgroup)) {
            return self.scopes[0].get(n);
        }
        None
    }

    /// The WGSL name of a name in scope: a kernel function's parameter
    /// that is its caller's memory reads the caller's binding.
    fn binding(&self, n: &str) -> String {
        match (self.bound_as(n), self.alias.get(n)) {
            (Some(_), Some(a)) => a.clone(),
            _ => self.local(n),
        }
    }

    /// The WGSL name of a local or a value parameter: its identifier, or,
    /// in a kernel function's instance where that identifier is one of
    /// the bindings the instance reads, a name of its own.
    fn local(&self, n: &str) -> String {
        let i = ident(n);
        if self.shadowed.contains(&i) {
            format!("pat_l_{}__", n.replace('.', "_"))
        } else {
            i
        }
    }

    /// The WGSL type of the name in scope.
    fn type_of(&self, n: &str) -> Option<&String> {
        self.scopes.iter().rev().find_map(|s| s.get(n))
    }

    /// `var name = value;`: a new local, or, where the scope declares the
    /// name already (`var i = 0` again: the CPU's new binding of it), the
    /// value assigned to it when its type is the same.
    fn declare_var(&mut self, name: &str, wgsl_ty: String, value: String, at: Span, s: &mut String) -> KResult<()> {
        if let Some(prev) = self.in_this_scope(name) {
            if prev.is_empty() || *prev != wgsl_ty {
                return Err(kerr(
                    format!("`{}` is declared again in its block with another type ({}, then {}): in a kernel a name keeps its type in a block: give the new value another name", name, if prev.is_empty() { "?" } else { prev }, if wgsl_ty.is_empty() { "?" } else { &wgsl_ty }),
                    at,
                ));
            }
            self.pad(s);
            let _ = writeln!(s, "{} = {};", self.local(name), value);
            return Ok(());
        }
        self.pad(s);
        let _ = writeln!(s, "var {} = {};", self.local(name), value);
        self.declare(name, wgsl_ty);
        Ok(())
    }

    /// Is `e` a call of an AtomicBuffer parameter's method?
    fn atomic_call(&self, e: &MirExpr) -> bool {
        let MirExprKind::Call { func, .. } = &e.kind else { return false };
        let MirExprKind::Attr { value, .. } = &func.kind else { return false };
        matches!(&value.kind, MirExprKind::Name(b) if self.bound_as(b) == Some(Bound::Atomic))
    }

    /// Is `e` a call of a std.gpu subgroup function?
    fn subgroup_call(&self, e: &MirExpr) -> bool {
        let MirExprKind::Call { func, .. } = &e.kind else { return false };
        matches!(&func.kind, MirExprKind::Name(n) if subgroup_fn(n).is_some() && !self.is_local(n) && !self.kfns.contains_key(n))
    }

    /// Does a body index a fixed-size array of the kernel's (a local
    /// `[x] * N`) declared before it?
    fn indexes_array(&self, stmts: &[MirStmt]) -> bool {
        let mut found = false;
        stmt_exprs(stmts, &mut |x| {
            // `s[i]`, or the list library's `__list_get(s, i)` and
            // `__list_set(s, i, v)` (its rewrite of them)
            let arr = match &x.kind {
                MirExprKind::Index { value, .. } => Some(&**value),
                MirExprKind::Call { func, args, .. } if matches!(&func.kind, MirExprKind::Name(f) if f.starts_with("__list_get") || f.starts_with("__list_set")) => args.first(),
                _ => None,
            };
            if let Some(MirExprKind::Name(n)) = arr.map(|a| &a.kind) {
                found |= self.type_of(n).is_some_and(|t| t.starts_with("array<"));
            }
        });
        found
    }

    /// Does `e` call an atomic's method anywhere (an effect)?
    fn has_atomic(&self, e: &MirExpr) -> bool {
        let mut found = false;
        e.walk(&mut |x| found |= self.atomic_call(x));
        found
    }

    /// What in `e` a conditional expression's branch cannot hold: an
    /// atomic's method or a subgroup function.
    fn effect_in(&self, e: &MirExpr) -> Option<&'static str> {
        let (mut atomic, mut subgroup) = (false, false);
        e.walk(&mut |x| {
            atomic |= self.atomic_call(x);
            subgroup |= self.subgroup_call(x);
        });
        if atomic {
            Some("an atomic's method")
        } else if subgroup {
            Some("a subgroup function")
        } else {
            None
        }
    }

    /// A statement's value: an atomic's method or a subgroup function
    /// whose operands are not literals or names has them bound to `let`s
    /// first, written before the statement (the form whose meaning does
    /// not depend on how a SPIR-V or a Metal writer places them).
    fn value(&mut self, e: &MirExpr, s: &mut String) -> KResult<String> {
        if !self.atomic_call(e) && !self.subgroup_call(e) {
            return self.expr(e);
        }
        self.hoist = Some(String::new());
        let r = self.expr(e);
        let lines = self.hoist.take().unwrap_or_default();
        let v = r?;
        for l in lines.lines() {
            self.pad(s);
            let _ = writeln!(s, "{}", l);
        }
        Ok(v)
    }

    /// An operand of an atomic's method or a subgroup function: its text,
    /// or, while the call is its statement's value (`hoist`), the name of
    /// a `let` holding it when it is not a literal or a name.
    fn operand(&mut self, a: &MirExpr, hoist: &mut Option<String>) -> KResult<String> {
        let t = self.expr(a)?;
        let Some(h) = hoist.as_mut() else { return Ok(t) };
        if simple_operand(a) {
            return Ok(t);
        }
        self.uniq += 1;
        let n = format!("pat_a{}__", self.uniq);
        let _ = writeln!(h, "let {} = {};", n, t);
        Ok(n)
    }

    /// `buf.m(args)` of an AtomicBuffer parameter: WGSL's atomic builtin
    /// on `&buf[i]`.
    fn atomic(&mut self, e: &MirExpr, b: &str, m: &str, args: &[MirExpr]) -> KResult<String> {
        let mut hoist = self.hoist.take();
        let mut ops = Vec::new();
        for a in args {
            ops.push(self.operand(a, &mut hoist)?);
        }
        self.hoist = hoist;
        let buf = self.binding(b);
        let f = match m {
            "add" => "atomicAdd",
            "sub" => "atomicSub",
            "max" => "atomicMax",
            "min" => "atomicMin",
            "bit_and" => "atomicAnd",
            "bit_or" => "atomicOr",
            "bit_xor" => "atomicXor",
            "exchange" => "atomicExchange",
            _ => "",
        };
        Ok(match (m, ops.len()) {
            ("len", 0) => format!("i32(arrayLength(&{}))", buf),
            ("load", 1) => format!("atomicLoad(&{}[{}])", buf, ops[0]),
            ("store", 2) => format!("atomicStore(&{}[{}], {})", buf, ops[0], ops[1]),
            (_, 2) if !f.is_empty() => format!("{}(&{}[{}], {})", f, buf, ops[0], ops[1]),
            // WGSL's weak form: it may fail although the word was `expected`
            ("compare_exchange", 3) => format!("atomicCompareExchangeWeak(&{}[{}], {}, {}).exchanged", buf, ops[0], ops[1], ops[2]),
            _ => {
                return Err(self.err(
                    format!("an AtomicBuffer has no `{}` of {} arguments in a kernel: load, store, add, sub, max, min, bit_and, bit_or, bit_xor, exchange, compare_exchange, len", m, args.len()),
                    e,
                ))
            }
        })
    }

    /// A std.gpu subgroup function `p` (WGSL's `w`).
    fn subgroup(&mut self, e: &MirExpr, p: &str, w: &str, args: &[MirExpr]) -> KResult<String> {
        match p {
            "subgroup_size" | "subgroup_invocation" => {
                if self.ret.is_some() {
                    return Err(self.err(
                        format!("{}() is a kernel entry point's (WGSL gives it to the entry point only): pass its value to the kernel function as an argument", p),
                        e,
                    ));
                }
                return Ok(if p == "subgroup_size" {
                    self.sg_size = true;
                    "i32(pat_sgsize__)".to_string()
                } else {
                    self.sg_inv = true;
                    "i32(pat_sginv__)".to_string()
                });
            }
            "subgroup_barrier" => return Ok("subgroupBarrier()".to_string()),
            _ => {}
        }
        let Some(x) = args.first() else {
            return Err(self.err(format!("{} takes a value", p), e));
        };
        let t = x.ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
        let (ok, kinds): (&[&str], &str) = match p {
            "subgroup_all" | "subgroup_any" | "subgroup_ballot" => (&["bool"], "a bool"),
            "subgroup_and" | "subgroup_or" | "subgroup_xor" => (SUBGROUP_INTS, SUBGROUP_INTS_TEXT),
            _ => (SUBGROUP_NUMS, SUBGROUP_NUMS_TEXT),
        };
        if !ok.contains(&t.as_str()) {
            let what = x.ty.as_ref().map(crate::check::fmt_type).unwrap_or_else(|| "?".to_string());
            // Metal has no subgroup operation on 64-bit integers (measured:
            // simd_sum, simd_shuffle, ... of a ulong do not compile)
            let why = if t == "u64" { " (Metal has no subgroup operation on 64-bit integers)" } else { "" };
            return Err(self.err(format!("{} takes {}, not {}{}", p, kinds, what, why), x));
        }
        let mut hoist = self.hoist.take();
        let xs = self.operand(x, &mut hoist);
        self.hoist = hoist.take();
        let xs = xs?;
        match p {
            // a place: a literal (WGSL's const-expression), 0 to 127
            "subgroup_broadcast" => {
                let k = args.get(1).and_then(int_literal).filter(|k| (0..128).contains(k)).ok_or_else(|| {
                    self.err("subgroup_broadcast's place is a literal from 0 to 127 (WGSL's): for a place read at run time, subgroup_shuffle", args.get(1).unwrap_or(e))
                })?;
                Ok(format!("{}({}, {}u)", w, xs, k))
            }
            "subgroup_shuffle" | "subgroup_shuffle_xor" | "subgroup_shuffle_up" | "subgroup_shuffle_down" => {
                let Some(k) = args.get(1) else {
                    return Err(self.err(format!("{} takes a value and a place", p), e));
                };
                let ks = match int_literal(k) {
                    Some(v) if v < 0 => return Err(self.err(format!("{}'s second operand is a u32 in WGSL: {} is negative", p, v), k)),
                    Some(v) if v > u32::MAX as i128 => return Err(self.err(format!("{}'s second operand is a u32 in WGSL: {} is beyond it", p, v), k)),
                    Some(v) => format!("{}u", v),
                    None => {
                        let kt = k.ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
                        let mut hoist = self.hoist.take();
                        let ks = self.operand(k, &mut hoist);
                        self.hoist = hoist;
                        let ks = ks?;
                        if kt == "u32" {
                            ks
                        } else {
                            format!("u32({})", ks)
                        }
                    }
                };
                Ok(format!("{}({}, {})", w, xs, ks))
            }
            _ => Ok(format!("{}({})", w, xs)),
        }
    }

    fn block(&mut self, b: &MirBlock, s: &mut String) -> KResult<()> {
        for st in &b.stmts {
            self.stmt(st, s)?;
        }
        Ok(())
    }

    /// A nested block, in a scope of its own.
    fn scoped(&mut self, b: &MirBlock, s: &mut String) -> KResult<()> {
        self.scopes.push(HashMap::new());
        self.indent += 1;
        let r = self.block(b, s);
        self.indent -= 1;
        self.scopes.pop();
        r
    }

    /// A buffer is read and written by element: a whole one is no value.
    fn not_whole_buffer(&self, e: &MirExpr) -> KResult<()> {
        if let MirExprKind::Name(n) | MirExprKind::Move { name: n } = &e.kind {
            if self.bound_as(n).is_some_and(|b| b != Bound::Id) {
                return Err(self.err(format!("a @kernel reads and writes its buffer `{}` by element", n), e));
            }
        }
        Ok(())
    }

    /// `var s = [x] * N` (any list of items, N a literal or a module-level
    /// constant): a function-scope `var s: array<T, len * N>`, WGSL's
    /// zero value, then the items stored in a loop unless every one is a
    /// literal zero. A second `s = [x] * N` of the same type fills it
    /// again.
    fn local_array(&mut self, name: &str, value: &MirExpr, s: &mut String) -> KResult<()> {
        let (items, count) = list_repeat(value).unwrap();
        let shape = "a kernel's fixed-size array is a list repeated a constant number of times: `var s = [uint32(0)] * 16`";
        let elem = match value.ty.as_ref() {
            Some(Type::List(t)) => (**t).clone(),
            _ => return Err(self.err(shape, value)),
        };
        let et = wgsl_type(&elem).map_err(|m| self.err(m, value))?;
        let n = match &count.kind {
            MirExprKind::Name(c) if self.is_local(c) => return Err(self.err(format!("{}: `{}` is read at run time", shape, c), count)),
            _ => match self.eval(count, count, 0) {
                Ok(Konst::Int(n)) => n,
                _ => return Err(self.err(format!("{}: its count is a literal or a module-level constant", shape), count)),
            },
        };
        let len = n * items.len() as i128;
        if !(1..=65536).contains(&len) {
            return Err(self.err(format!("a kernel's fixed-size array holds 1 to 65536 elements ({} here)", len), value));
        }
        let ty = format!("array<{}, {}>", et, len);
        let mut texts = Vec::new();
        for it in items {
            if let Some(m) = it.ty.as_ref().and_then(bad_kernel_type) {
                return Err(self.err(m, it));
            }
            let zero = zero_literal(it);
            let t = self.expr(it)?;
            texts.push((t, zero));
        }
        if let Some(prev) = self.in_this_scope(name) {
            if *prev != ty {
                return Err(self.err(format!("`{}` is declared again in its block with another type ({}, then {}): give the new value another name", name, prev, ty), value));
            }
            self.pad(s);
            let _ = writeln!(s, "{} = {}();", self.local(name), ty);
        } else if self.is_local(name) || self.bound.contains_key(name) {
            return Err(self.err(format!("`{}` names another value of the kernel: give the array another name", name), value));
        } else {
            self.pad(s);
            let _ = writeln!(s, "var {}: {};", self.local(name), ty);
            self.declare(name, ty);
        }
        if texts.iter().all(|(_, z)| *z) {
            return Ok(());
        }
        // the items read once, before the stores
        self.uniq += 1;
        let u = self.uniq;
        let mut names = Vec::new();
        for (j, (t, _)) in texts.iter().enumerate() {
            self.pad(s);
            let _ = writeln!(s, "let pat_r{}_{}__ = {};", u, j, t);
            names.push(format!("pat_r{}_{}__", u, j));
        }
        self.pad(s);
        let _ = writeln!(s, "for (var pat_k{}__ = 0i; pat_k{}__ < {}i; pat_k{}__ = pat_k{}__ + 1i) {{", u, u, n, u, u);
        for (j, nm) in names.iter().enumerate() {
            self.pad(s);
            let _ = writeln!(s, "    {}[pat_k{}__ * {}i + {}i] = {};", self.local(name), u, items.len(), j, nm);
        }
        self.pad(s);
        let _ = writeln!(s, "}}");
        Ok(())
    }

    /// The fixed-size array a name is, as an operand of an index or of
    /// `len`: its WGSL name and length.
    fn array_local(&self, e: &MirExpr) -> Option<(String, i128)> {
        let MirExprKind::Name(n) = &e.kind else { return None };
        let t = self.type_of(n)?;
        let len = t.strip_prefix("array<")?.rsplit_once(", ")?.1.strip_suffix('>')?.parse().ok()?;
        Some((self.local(n), len))
    }

    /// `var to = from;` where `from` is a name: a copy of a scalar.
    fn bind_name(&mut self, from: &str, to: &str, st: &MirStmt, s: &mut String) -> KResult<()> {
        if self.bound_as(from).is_some_and(|b| b != Bound::Id) {
            return Err(kerr(format!("a @kernel cannot bind its buffer `{}` to another name: index `{}` itself", from, from), st.span));
        }
        let name = MirExpr { kind: MirExprKind::Name(from.to_string()), ty: None, span: st.span };
        let v = self.name(from, &name)?;
        let t = self.type_of(from).cloned().unwrap_or_default();
        self.declare_var(to, t, v, st.span, s)
    }

    fn stmt(&mut self, st: &MirStmt, s: &mut String) -> KResult<()> {
        self.at = st.span;
        match &st.kind {
            MirStmtKind::Let { name, value, .. } if list_repeat(value).is_some() => self.local_array(name, value, s)?,
            MirStmtKind::Assign { target, value } if list_repeat(value).is_some() && matches!(&target.kind, MirExprKind::Name(_)) => {
                let MirExprKind::Name(name) = &target.kind else { unreachable!() };
                if !self.type_of(name).is_some_and(|t| t.starts_with("array<")) {
                    return Err(self.err(format!("`{}` is not a fixed-size array of the kernel", name), target));
                }
                self.local_array(name, value, s)?
            }
            MirStmtKind::Let { name, value, .. } => {
                self.not_whole_buffer(value)?;
                let v = self.value(value, s)?;
                let t = value.ty.as_ref().and_then(|t| wgsl_type(t).ok()).unwrap_or_default();
                self.declare_var(name, t, v, st.span, s)?;
            }
            // `var v = d` of a kernel's scalar: a copy (a kernel's values
            // are scalars and vectors)
            MirStmtKind::BorrowRef { from, to, .. } | MirStmtKind::Move { from, to, .. } => self.bind_name(from, to, st, s)?,
            MirStmtKind::Assign { target, value } => {
                self.not_whole_buffer(target)?;
                self.not_whole_buffer(value)?;
                let t = self.expr(target)?;
                let v = self.value(value, s)?;
                self.pad(s);
                let _ = writeln!(s, "{} = {};", t, v);
            }
            MirStmtKind::AugAssign { target, op, value } => {
                let t = self.expr(target)?;
                let v = self.binop(*op, target, value, target.ty.as_ref(), st.span)?;
                self.pad(s);
                let _ = writeln!(s, "{} = {};", t, v);
            }
            MirStmtKind::If { cond, body, elifs, orelse } => {
                let c = self.expr(cond)?;
                self.pad(s);
                let _ = writeln!(s, "if ({}) {{", c);
                self.scoped(body, s)?;
                for (ec, eb) in elifs {
                    self.at = st.span;
                    let ec = self.expr(ec)?;
                    self.pad(s);
                    let _ = writeln!(s, "}} else if ({}) {{", ec);
                    self.scoped(eb, s)?;
                }
                if let Some(eb) = orelse {
                    self.pad(s);
                    let _ = writeln!(s, "}} else {{");
                    self.scoped(eb, s)?;
                }
                self.pad(s);
                let _ = writeln!(s, "}}");
            }
            MirStmtKind::For { targets, mutable, iter, body } => self.for_range(targets, *mutable, iter, body, st.span, s)?,
            MirStmtKind::While { cond, body } => {
                let c = self.expr(cond)?;
                self.pad(s);
                let _ = writeln!(s, "while ({}) {{", c);
                self.scoped(body, s)?;
                self.pad(s);
                let _ = writeln!(s, "}}");
            }
            MirStmtKind::Break => {
                self.pad(s);
                let _ = writeln!(s, "break;");
            }
            MirStmtKind::Continue => {
                self.pad(s);
                let _ = writeln!(s, "continue;");
            }
            MirStmtKind::Return { value } => {
                // a kernel function returns its value
                if self.ret.is_some() {
                    let Some(v) = value.as_ref().filter(|v| !matches!(v.kind, MirExprKind::None)) else {
                        return Err(kerr("a kernel function returns a value", st.span));
                    };
                    self.not_whole_buffer(v)?;
                    let x = self.expr(v)?;
                    self.pad(s);
                    let _ = writeln!(s, "return {};", x);
                    return Ok(());
                }
                if let Some(v) = value {
                    if !matches!(v.kind, MirExprKind::None) {
                        return Err(self.err("a @kernel returns no value", v));
                    }
                }
                self.pad(s);
                let _ = writeln!(s, "return;");
            }
            MirStmtKind::Expr { expr } => {
                // coop_store(buf, offset, stride, m): an offset, a stride or
                // a matrix that is not a literal or a name is bound first.
                // naga 29's SPIR-V writer reads a store's index and stride
                // where it writes the store, and finds only constants and
                // values already bound there: an expression stops it
                // ("Expression [n] is not cached", Vulkan; Metal's writer
                // takes it)
                if let MirExprKind::Call { func, args, .. } = &expr.kind {
                    if matches!(&func.kind, MirExprKind::Name(n) if n == "coop_store") && args.len() == 4 {
                        let buf = self.expr(&args[0])?;
                        let mut off = self.expr(&args[1])?;
                        let mut stride = format!("u32({})", self.expr(&args[2])?);
                        let mut m = self.expr(&args[3])?;
                        let bind = [int_literal(&args[1]).is_none(), int_literal(&args[2]).is_none(), !matches!(&args[3].kind, MirExprKind::Name(_))];
                        if bind.iter().any(|b| *b) {
                            self.uniq += 1;
                            let n = self.uniq;
                            for (i, (text, tag)) in [(&mut off, "co"), (&mut stride, "cs"), (&mut m, "cm")].into_iter().enumerate() {
                                if bind[i] {
                                    self.pad(s);
                                    let _ = writeln!(s, "let pat_{}{}__ = {};", tag, n, text);
                                    *text = format!("pat_{}{}__", tag, n);
                                }
                            }
                        }
                        self.pad(s);
                        let _ = writeln!(s, "coopStore({}, &{}[{}], {});", m, buf, off, stride);
                        return Ok(());
                    }
                }
                // `s[i] = v` of a fixed-size array (the list library's set)
                if let MirExprKind::Call { func, args, .. } = &expr.kind {
                    if let (MirExprKind::Name(n), 3) = (&func.kind, args.len()) {
                        if n == "__list_set" || n.starts_with("__list_set__") {
                            if let Some((a, len)) = self.array_local(&args[0]) {
                                if let Some(k) = int_literal(&args[1]) {
                                    if k < 0 || k >= len {
                                        return Err(self.err(format!("the index {} is outside the value (a kernel's index is 0 to its length - 1)", k), &args[1]));
                                    }
                                }
                                let i = self.expr(&args[1])?;
                                let v = self.value(&args[2], s)?;
                                self.pad(s);
                                let _ = writeln!(s, "{}[{}] = {};", a, i, v);
                                return Ok(());
                            }
                        }
                    }
                }
                let v = self.value(expr, s)?;
                // a call of a builtin that returns nothing is a statement;
                // any other value is discarded by WGSL's phony assignment
                let void = matches!(&expr.kind, MirExprKind::Call { func, .. }
                    if matches!(&func.kind, MirExprKind::Name(n) if n == "workgroup_barrier" || n == "coop_store" || n == "subgroup_barrier"))
                    || (self.atomic_call(expr) && matches!(&expr.kind, MirExprKind::Call { func, .. } if matches!(&func.kind, MirExprKind::Attr { name, .. } if name == "store")));
                self.pad(s);
                if void {
                    let _ = writeln!(s, "{};", v);
                } else {
                    let _ = writeln!(s, "_ = {};", v);
                }
            }
            MirStmtKind::Pass => {}
            other => {
                let what = match other {
                    MirStmtKind::Assert { .. } => "an `assert` (a kernel has no error channel)",
                    MirStmtKind::Raise { .. } => "a `raise` (a kernel has no error channel)",
                    MirStmtKind::Panic { .. } => "a `panic` (a kernel has no error channel)",
                    MirStmtKind::Del { .. } => "a `del`",
                    MirStmtKind::LetUnwrap { .. } | MirStmtKind::Block { .. } => "a `with`",
                    MirStmtKind::Try { .. } => "a `try`",
                    MirStmtKind::Import { .. } | MirStmtKind::ImportFrom { .. } => "an import",
                    MirStmtKind::FuncDef(_) => "a nested function",
                    MirStmtKind::ClassDef(_) | MirStmtKind::EnumDef(_) | MirStmtKind::TraitDef(_) | MirStmtKind::OperatorDef { .. } => "a type definition",
                    MirStmtKind::Extern { .. } => "an `extern` block",
                    MirStmtKind::Unsafe { .. } => "an `unsafe` block",
                    _ => "this statement",
                };
                return Err(kerr(format!("a @kernel body cannot contain {}", what), st.span));
            }
        }
        Ok(())
    }

    /// `for v in range(...)`: the counted loop of `range(n)`,
    /// `range(lo, hi)`, `range(lo, hi, step)`, with the CPU's values of v
    /// (the bounds and the step read once, before the first pass).
    fn for_range(&mut self, targets: &[String], mutable: bool, iter: &MirExpr, body: &MirBlock, at: Span, s: &mut String) -> KResult<()> {
        let form = "a @kernel loop is `for i in range(n)`, `range(lo, hi)` or `range(lo, hi, step)`";
        let args = match &iter.kind {
            MirExprKind::Call { func, args, .. } if matches!(&func.kind, MirExprKind::Name(n) if n == "range") && (1..=3).contains(&args.len()) => args,
            _ => return Err(self.err(form, iter)),
        };
        if targets.len() != 1 {
            return Err(kerr(form, at));
        }
        let v = &targets[0];
        // the step's value when it is written (1 when it is left out)
        let step_lit = if args.len() < 3 { Some(1) } else { int_literal(&args[2]) };
        if step_lit == Some(0) {
            return Err(self.err("range()'s step is zero: the CPU stops there (`range() arg 3 must not be zero`)", &args[2]));
        }
        let (lo, hi) = if args.len() == 1 {
            ("0i".to_string(), self.expr(&args[0])?)
        } else {
            (self.expr(&args[0])?, self.expr(&args[1])?)
        };
        // a step of 1, a bound the body cannot change (nor the loop
        // variable, which WGSL's condition would read in its place) and a
        // loop variable the body cannot assign: WGSL's own loop has the
        // CPU's values
        let unit = step_lit == Some(1);
        let hi_expr = &args[args.len().min(2) - 1];
        let mut reads_v = false;
        hi_expr.walk(&mut |x| reads_v |= matches!(&x.kind, MirExprKind::Name(n) if n == v));
        // (an atomic in the bound is read once, as the CPU reads it: other
        // invocations change the word)
        if unit && !mutable && !reads_v && !changed_by(hi_expr, &body.stmts, self.tmpls) && !self.has_atomic(hi_expr) {
            // a literal range of at most UNROLL passes whose body indexes a
            // fixed-size array: a block a pass, the loop variable a `let`
            // of its value, so every index of the array is a constant and
            // the device keeps the array in registers (a dynamic index
            // keeps it in memory: 1.5 times slower on std.gpu's sort)
            let lo_lit = if args.len() == 1 { Some(0) } else { int_literal(&args[0]) };
            let hi_lit = int_literal(hi_expr);
            if let (Some(a), Some(b)) = (lo_lit, hi_lit) {
                if b - a >= 1 && b - a <= UNROLL && !loop_exits(&body.stmts) && self.indexes_array(&body.stmts) {
                    let vi = self.local(v);
                    for k in a..b {
                        self.pad(s);
                        let _ = writeln!(s, "{{");
                        self.indent += 1;
                        self.pad(s);
                        let _ = writeln!(s, "let {} = {}i;", vi, k);
                        self.scopes.push(HashMap::from([(v.clone(), "i32".to_string())]));
                        let r = self.block(body, s);
                        self.scopes.pop();
                        self.indent -= 1;
                        r?;
                        self.pad(s);
                        let _ = writeln!(s, "}}");
                    }
                    return Ok(());
                }
            }
            self.pad(s);
            let vi = self.local(v);
            let _ = writeln!(s, "for (var {} = {}; {} < {}; {} = {} + 1) {{", vi, lo, vi, hi, vi, vi);
            self.scopes.push(HashMap::from([(v.clone(), "i32".to_string())]));
            self.indent += 1;
            let r = self.block(body, s);
            self.indent -= 1;
            self.scopes.pop();
            r?;
            self.pad(s);
            let _ = writeln!(s, "}}");
            return Ok(());
        }
        // any other: the number of passes, counted in u32 (exact for every
        // i32 bound and step: hi - lo and the step's magnitude fit a u32),
        // zero when the step points away from hi or is zero
        self.uniq += 1;
        let n = self.uniq;
        let (lo_v, hi_v, cnt, j) = (format!("pat_lo{}__", n), format!("pat_hi{}__", n), format!("pat_n{}__", n), format!("pat_j{}__", n));
        self.pad(s);
        let _ = writeln!(s, "let {} = {};", lo_v, lo);
        self.pad(s);
        let _ = writeln!(s, "let {} = {};", hi_v, hi);
        let st = match step_lit {
            Some(k) => {
                let t = int_text(k, &Type::Int).map_err(|m| self.err(format!("range()'s step: {}", m), &args[2]))?;
                format!("({})", t)
            }
            None => {
                let sv = format!("pat_st{}__", n);
                let e = self.expr(&args[2])?;
                self.pad(s);
                let _ = writeln!(s, "let {} = {};", sv, e);
                sv
            }
        };
        self.pad(s);
        let _ = writeln!(s, "var {} = 0u;", cnt);
        if step_lit.map_or(true, |k| k > 0) {
            let positive = if step_lit.is_some() { String::new() } else { format!("{} > 0i && ", st) };
            self.pad(s);
            let _ = writeln!(s, "if ({}{} > {}) {{ {} = (u32({}) - u32({}) - 1u) / u32({}) + 1u; }}", positive, hi_v, lo_v, cnt, hi_v, lo_v, st);
        }
        if step_lit.map_or(true, |k| k < 0) {
            let negative = if step_lit.is_some() { String::new() } else { format!("{} < 0i && ", st) };
            self.pad(s);
            let _ = writeln!(s, "if ({}{} < {}) {{ {} = (u32({}) - u32({}) - 1u) / (0u - u32({})) + 1u; }}", negative, hi_v, lo_v, cnt, lo_v, hi_v, st);
        }
        self.pad(s);
        let _ = writeln!(s, "for (var {} = {}; {} > 0u; {} = {} + {}) {{", j, lo_v, cnt, j, j, st);
        self.indent += 1;
        self.pad(s);
        let _ = writeln!(s, "{} = {} - 1u;", cnt, cnt);
        self.pad(s);
        let _ = writeln!(s, "var {} = {};", self.local(v), j);
        self.scopes.push(HashMap::from([(v.clone(), "i32".to_string())]));
        let r = self.block(body, s);
        self.scopes.pop();
        self.indent -= 1;
        r?;
        self.pad(s);
        let _ = writeln!(s, "}}");
        Ok(())
    }

    /// A name's value: a local's or a parameter's identifier, a
    /// module-level constant's value, std.math's pi, e, tau.
    fn name(&mut self, n: &str, e: &MirExpr) -> KResult<String> {
        if self.type_of(n).is_some_and(|t| t.starts_with("array<")) {
            return Err(self.err(
                format!("a kernel's fixed-size array is read and written by element (`{}[i]`) and measured by `len({})`: it is not a value to copy or pass", n, n),
                e,
            ));
        }
        if self.is_local(n) {
            return Ok(self.binding(n));
        }
        let ty = e.ty.clone();
        if self.globals.contains_key(n) {
            let (k, def_ty) = self.konst(n, e, 0)?;
            let t = ty.or(def_ty).unwrap_or(Type::Int);
            return self.konst_text(k, &t, n, e);
        }
        if let Some((c, v)) = crate::num::MATH_CONST.iter().find(|(c, _)| *c == n) {
            if !v.is_finite() {
                return Err(self.err(format!("`{}` has no WGSL form: a kernel's floats are finite numbers", c), e));
            }
            let t = ty.unwrap_or(Type::Float);
            return float_text(*v, Some(format!("{}", v)), &t).map_err(|m| self.err(m, e));
        }
        Err(self.err(
            format!("a @kernel reads its parameters, its locals and module-level constants: `{}` is none of them", n),
            e,
        ))
    }

    /// The text of a constant's value at the type it is read at.
    fn konst_text(&self, k: Konst, t: &Type, n: &str, e: &MirExpr) -> KResult<String> {
        let r = match (k, t) {
            (Konst::Bool(b), Type::Bool) => Ok(format!("{}", b)),
            (Konst::Int(v), Type::Int | Type::Num(Num::I32 | Num::U32 | Num::U64) | Type::Char) => int_text(v, t),
            (Konst::Float(v), Type::Float | Type::Num(Num::F32 | Num::F16)) => float_text(v, Some(format!("{}", v)), t),
            (Konst::Int(v), Type::Float | Type::Num(Num::F32 | Num::F16)) => float_text(v as f64, Some(format!("{}", v)), t),
            _ => Err(match bad_kernel_type(t) {
                Some(m) => m,
                None => "a kernel reads constants of int, float, the 32-bit types, uint64, float16 and bool".to_string(),
            }),
        };
        r.map_err(|m| self.err(format!("the constant `{}`: {}", n, m), e))
    }

    /// A module-level constant's value and type, computed as the CPU
    /// computes it when the module starts.
    fn konst(&self, n: &str, at: &MirExpr, depth: usize) -> KResult<(Konst, Option<Type>)> {
        if depth > 64 {
            return Err(self.err(format!("the constant `{}` is defined in terms of itself", n), at));
        }
        match self.globals.get(n) {
            Some(Global::Value { mutable: true, span, .. }) | Some(Global::Alias { mutable: true, span, .. }) => Err(self.err(
                format!(
                    "`{}` (line {}) changes at run time and a kernel's WGSL is made at compile time: a kernel reads module-level constants, bound without `var` and never assigned",
                    n, span.line
                ),
                at,
            )),
            Some(Global::Value { value, span, .. }) => {
                let k = self.eval(value, at, depth).map_err(|m| {
                    self.err(
                        format!(
                            "the module-level `{}` (line {}) is not a constant a kernel can read: {}",
                            n, span.line, m
                        ),
                        at,
                    )
                })?;
                Ok((k, value.ty.clone()))
            }
            Some(Global::Alias { from, .. }) => self.konst(from, at, depth + 1),
            Some(Global::Other(what)) => Err(self.err(format!("a @kernel cannot read the {} `{}`", what, n), at)),
            None => match crate::num::MATH_CONST.iter().find(|(c, _)| *c == n) {
                Some((_, v)) if v.is_finite() => Ok((Konst::Float(*v), Some(Type::Float))),
                _ => Err(self.err(format!("`{}` is not a constant a kernel can read", n), at)),
            },
        }
    }

    /// A constant expression's value: literals, constants, arithmetic,
    /// conversions (the CPU's operations on the CPU's types).
    fn eval(&self, e: &MirExpr, at: &MirExpr, depth: usize) -> Result<Konst, String> {
        use crate::ast::BinOp;
        let not_const = || "its value is built from literals, other constants, arithmetic and conversions".to_string();
        let overflow = || "its value overflows".to_string();
        Ok(match &e.kind {
            MirExprKind::Int(v) => Konst::Int(*v),
            MirExprKind::Float(v) => Konst::Float(*v),
            MirExprKind::Bool(b) => Konst::Bool(*b),
            MirExprKind::Char(c) => Konst::Int(*c as i128),
            MirExprKind::NumLit(k, b) if k.is_int() => Konst::Int(k.value(*b)),
            MirExprKind::NumLit(_, b) => Konst::Float(f64::from_bits(*b as u64)),
            MirExprKind::Name(n) => self.konst(n, at, depth + 1).map_err(|u| u.message)?.0,
            MirExprKind::UnaryOp { op, e: x } => match (op, self.eval(x, at, depth)?) {
                (crate::ast::UnOp::Pos, k) => k,
                (crate::ast::UnOp::Neg, Konst::Float(v)) => Konst::Float(-v),
                (crate::ast::UnOp::Neg, Konst::Int(v)) => Konst::Int(fit(-v, e.ty.as_ref()).ok_or_else(overflow)?),
                (crate::ast::UnOp::BitNot, Konst::Int(v)) => Konst::Int(fit(!v, e.ty.as_ref()).ok_or_else(overflow)?),
                _ => return Err(not_const()),
            },
            MirExprKind::Not(x) => match self.eval(x, at, depth)? {
                Konst::Bool(b) => Konst::Bool(!b),
                _ => return Err(not_const()),
            },
            MirExprKind::BinOp { op, l, r } => match (self.eval(l, at, depth)?, self.eval(r, at, depth)?, e.ty.as_ref()) {
                (Konst::Int(a), Konst::Int(b), Some(Type::Int)) => {
                    let (a, b) = (a as i64, b as i64);
                    Konst::Int(match op {
                        BinOp::Add => a.checked_add(b),
                        BinOp::Sub => a.checked_sub(b),
                        BinOp::Mul => a.checked_mul(b),
                        BinOp::Div => a.checked_div(b),
                        BinOp::FloorDiv if b != 0 => i64::try_from(crate::num::floor_div(a as i128, b as i128)).ok(),
                        BinOp::Mod if b != 0 => i64::try_from(crate::num::floor_mod(a as i128, b as i128)).ok(),
                        BinOp::Pow if (0..=u32::MAX as i64).contains(&b) => a.checked_pow(b as u32),
                        BinOp::BitAnd => Some(a & b),
                        BinOp::BitOr => Some(a | b),
                        BinOp::BitXor => Some(a ^ b),
                        BinOp::Shl if (0..64).contains(&b) => Some(a << b),
                        BinOp::Shr if (0..64).contains(&b) => Some(a >> b),
                        _ => None,
                    }
                    .ok_or_else(overflow)? as i128)
                }
                (Konst::Int(a), Konst::Int(b), Some(Type::Num(k))) if k.is_int() => {
                    let (x, y) = (k.fit(a).ok_or_else(overflow)?, k.fit(b).ok_or_else(overflow)?);
                    Konst::Int(k.value(crate::num::int_op(*k, *op, x, y).map_err(|_| overflow())?))
                }
                (Konst::Float(a), Konst::Float(b), Some(Type::Float)) => Konst::Float(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    BinOp::FloorDiv => crate::num::float_floor_div(a, b),
                    BinOp::Mod => crate::num::float_mod(a, b),
                    BinOp::Pow => crate::num::float_pow(a, b),
                    _ => return Err(not_const()),
                }),
                (Konst::Float(a), Konst::Float(b), Some(Type::Num(k))) if k.is_float() => {
                    Konst::Float(crate::num::float_op(*k, *op, a, b).ok_or_else(not_const)?)
                }
                _ => return Err(not_const()),
            },
            MirExprKind::Call { func, args, .. } if args.len() == 1 => {
                let MirExprKind::Name(c) = &func.kind else { return Err(not_const()) };
                let x = self.eval(&args[0], at, depth)?;
                match (c.as_str(), x) {
                    ("int", Konst::Int(v)) => Konst::Int(v),
                    ("int", Konst::Float(v)) => {
                        let t = v.trunc();
                        if !t.is_finite() || t < i64::MIN as f64 || t >= i64::MAX as f64 {
                            return Err(overflow());
                        }
                        Konst::Int(t as i128)
                    }
                    ("float", Konst::Int(v)) => Konst::Float(v as i64 as f64),
                    ("float", Konst::Float(v)) => Konst::Float(v),
                    (name, x) => {
                        let k = Num::from_name(name).ok_or_else(not_const)?;
                        let bits = match x {
                            Konst::Int(v) => crate::num::from_int(k, v),
                            Konst::Float(v) => crate::num::from_float(k, v),
                            Konst::Bool(_) => return Err(not_const()),
                        }
                        .map_err(|_| overflow())?;
                        if k.is_float() {
                            Konst::Float(f64::from_bits(bits as u64))
                        } else {
                            Konst::Int(k.value(bits))
                        }
                    }
                }
            }
            _ => return Err(not_const()),
        })
    }

    fn expr(&mut self, e: &MirExpr) -> KResult<String> {
        if let Some(m) = e.ty.as_ref().and_then(bad_kernel_type) {
            return Err(self.err(m, e));
        }
        Ok(match &e.kind {
            MirExprKind::Int(v) => int_text(*v, &Type::Int).map_err(|m| self.err(format!("the literal {}", m), e))?,
            MirExprKind::Float(v) => float_text(*v, Some(format!("{}", v)), &Type::Float).map_err(|m| self.err(format!("the literal {}", m), e))?,
            MirExprKind::NumLit(k, v) => {
                if k.is_float() {
                    // a float kind's literal holds the double's bits
                    let d = f64::from_bits(*v as u64);
                    if d.is_infinite() {
                        // the checker rounded it to the kind: beyond its range
                        return Err(self.err(format!("the literal is beyond {}'s range", k.name()), e));
                    }
                    float_text(d, Some(format!("{:?}", d)), &Type::Num(*k)).map_err(|m| self.err(format!("the literal {}", m), e))?
                } else {
                    int_text(k.value(*v), &Type::Num(*k)).map_err(|m| self.err(format!("the literal {}", m), e))?
                }
            }
            MirExprKind::Bool(b) => format!("{}", b),
            MirExprKind::Char(c) => format!("{}u", *c as u32),
            MirExprKind::Name(n) | MirExprKind::Move { name: n } => self.name(n, e)?,
            MirExprKind::BinOp { op, l, r } => self.binop(*op, l, r, e.ty.as_ref(), self.pos(e))?,
            MirExprKind::UnaryOp { op, e: x } => {
                // the negation of 2147483648 is int32's least value
                if let (crate::ast::UnOp::Neg, Some(v)) = (op, int_literal(x)) {
                    if -v == i32::MIN as i128 && matches!(e.ty, Some(Type::Int) | Some(Type::Num(Num::I32))) {
                        return Ok("i32(-2147483648)".to_string());
                    }
                }
                let v = self.expr(x)?;
                match op {
                    crate::ast::UnOp::Neg => format!("(-{})", v),
                    // WGSL has no unary `+`
                    crate::ast::UnOp::Pos => format!("({})", v),
                    crate::ast::UnOp::BitNot => format!("(~{})", v),
                }
            }
            MirExprKind::Not(x) => {
                let v = self.expr(x)?;
                // `not n` of a number is `n == 0` (its truth is not zero)
                match x.ty.as_ref() {
                    None | Some(Type::Bool) => format!("(!{})", v),
                    Some(t) => match wgsl_type(t).as_deref() {
                        Ok("i32") => format!("({} == 0i)", v),
                        Ok("u32") => format!("({} == 0u)", v),
                        Ok("u64") => format!("({} == 0lu)", v),
                        Ok("f32") => format!("({} == 0.0f)", v),
                        Ok("f16") => format!("({} == 0.0h)", v),
                        _ => return Err(self.err("a @kernel's `not` takes a bool or a number", e)),
                    },
                }
            }
            MirExprKind::BoolOp { op, values } => {
                if !matches!(e.ty, None | Some(Type::Bool)) {
                    return Err(self.err("a @kernel's `and` and `or` take bools (a number's value is not one): compare it, `n != 0`", e));
                }
                let mut parts = Vec::new();
                for v in values {
                    parts.push(self.expr(v)?);
                }
                let sep = match op {
                    crate::ast::BoolOp::And => " && ",
                    crate::ast::BoolOp::Or => " || ",
                };
                format!("({})", parts.join(sep))
            }
            MirExprKind::Compare { ops, operands } => {
                // a chain's middle operand is written twice
                if ops.len() > 1 {
                    for m in &operands[1..operands.len() - 1] {
                        if self.has_atomic(m) {
                            return Err(self.err("an atomic's method in the middle of a comparison chain (WGSL reads that operand twice): bind its value to a name first", m));
                        }
                    }
                }
                let mut out = String::new();
                for (i, op) in ops.iter().enumerate() {
                    let sym = match op {
                        crate::ast::CompOp::Eq => "==",
                        crate::ast::CompOp::NotEq => "!=",
                        crate::ast::CompOp::Lt => "<",
                        crate::ast::CompOp::LtEq => "<=",
                        crate::ast::CompOp::Gt => ">",
                        crate::ast::CompOp::GtEq => ">=",
                        crate::ast::CompOp::In | crate::ast::CompOp::NotIn => {
                            return Err(self.err("a @kernel has no `in`: compare the elements in a loop", e))
                        }
                    };
                    let l = self.expr(&operands[i])?;
                    let r = self.expr(&operands[i + 1])?;
                    if i > 0 {
                        out.push_str(" && ");
                    }
                    // simd `==` compares every lane (a bool: WGSL's `all`),
                    // `!=` is its negation (`any` lane differs); a scalar
                    // operand is splatted
                    let simd_of = |x: &MirExpr| match x.ty.as_ref() {
                        Some(t @ Type::Simd(_, _)) => wgsl_type(t).ok(),
                        _ => None,
                    };
                    if let Some(vt) = simd_of(&operands[i]).or_else(|| simd_of(&operands[i + 1])) {
                        let l = if simd_of(&operands[i]).is_some() { l } else { format!("{}({})", vt, l) };
                        let r = if simd_of(&operands[i + 1]).is_some() { r } else { format!("{}({})", vt, r) };
                        match sym {
                            "==" => {
                                let _ = write!(out, "all({} == {})", l, r);
                            }
                            "!=" => {
                                let _ = write!(out, "any({} != {})", l, r);
                            }
                            _ => return Err(self.err("a simd vector has no ordering: compare its lanes", e)),
                        }
                        continue;
                    }
                    let _ = write!(out, "({} {} {})", l, sym, r);
                }
                // a chain is one operand of what holds it (`!`, `||`)
                if ops.len() > 1 {
                    format!("({})", out)
                } else {
                    out
                }
            }
            MirExprKind::Cond { test, body, orelse } => {
                // both sides are computed (a kernel's expressions have no
                // effects), the test picks one: an atomic's method (an
                // effect) and a subgroup function (over the invocations
                // that reach it) are an `if` statement's
                for side in [body, orelse] {
                    if let Some(what) = self.effect_in(side) {
                        return Err(self.err(
                            format!("{} in a branch of a conditional expression: WGSL's select computes both branches; write an `if` statement", what),
                            side,
                        ));
                    }
                }
                let c = self.expr(test)?;
                let b = self.expr(body)?;
                let o = self.expr(orelse)?;
                format!("select({}, {}, {})", o, b, c)
            }
            MirExprKind::Index { value, index } => {
                // an index is an i32 or a u32 in WGSL
                if matches!(index.ty, Some(Type::Num(Num::U64))) {
                    return Err(self.err("a kernel's index is an int, an int32 or a uint32: convert the uint64 (`buf[int(k)]`)", index));
                }
                if let Some(k) = int_literal(index) {
                    let len = match &value.ty {
                        Some(Type::Simd(_, n)) => match &**n {
                            Type::Const(n) => Some(*n),
                            _ => None,
                        },
                        Some(Type::Class(c, a)) if c == "Workgroup" => match a.get(1) {
                            Some(Type::Const(n)) => Some(*n),
                            _ => None,
                        },
                        _ => self.array_local(value).map(|(_, n)| n),
                    };
                    if k < 0 || len.is_some_and(|n| k >= n) {
                        return Err(self.err(format!("the index {} is outside the value (a kernel's index is 0 to its length - 1)", k), index));
                    }
                }
                let v = match self.array_local(value) {
                    Some((a, _)) => a,
                    None => self.expr(value)?,
                };
                let i = self.expr(index)?;
                format!("{}[{}]", v, i)
            }
            MirExprKind::Call { func, args, .. } => return self.call(e, func, args),
            MirExprKind::Attr { name, .. } => return Err(self.err(format!("a @kernel body cannot read fields (`.{}`)", name), e)),
            other => {
                let what = match other {
                    MirExprKind::Str(_) => "a string",
                    MirExprKind::None => "`None`",
                    MirExprKind::List(_) => "a list",
                    MirExprKind::Tuple(_) => "a tuple",
                    MirExprKind::Dict(_) => "a dict",
                    MirExprKind::Set(_) => "a set",
                    MirExprKind::Lambda { .. } | MirExprKind::ClosureNew { .. } => "a closure",
                    MirExprKind::Slice { .. } => "a slice",
                    MirExprKind::Await { .. } | MirExprKind::Spawn { .. } => "async code",
                    MirExprKind::TryExpr { .. } | MirExprKind::Propagate { .. } | MirExprKind::ErrorIs { .. } => "error handling",
                    MirExprKind::Display { .. } => "string formatting",
                    MirExprKind::EnumCheck { .. } | MirExprKind::EnumPayload { .. } => "an enum",
                    _ => "this expression",
                };
                return Err(self.err(format!("a @kernel body cannot contain {}", what), e));
            }
        })
    }

    fn call(&mut self, e: &MirExpr, func: &MirExpr, args: &[MirExpr]) -> KResult<String> {
        // a kernel function (a local of the name is no function: a
        // kernel's values are scalars and vectors)
        if let MirExprKind::Name(n) = &func.kind {
            if let (Some(w), false) = (self.kfns.get(n), self.is_local(n)) {
                let mut w = w.clone();
                let at = self.pos(e);
                self.calls.entry(n.clone()).or_insert(at);
                let bufs: Vec<Option<(Bound, bool)>> = self.tmpls.get(n).map(|t| t.bufs.clone()).unwrap_or_default();
                let mut parts = Vec::new();
                let mut gs = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    // the caller's memory: its binding, by name
                    if let Some(Some((b, _))) = bufs.get(i) {
                        let x = match &a.kind {
                            MirExprKind::Name(x) | MirExprKind::Move { name: x } if self.bound_as(x) == Some(*b) => x,
                            _ => {
                                let what = match b {
                                    Bound::Atomic => "AtomicBuffer",
                                    Bound::Workgroup => "Workgroup array",
                                    _ => "buffer",
                                };
                                return Err(self.err(format!("the kernel function `{}` takes a {} of its caller's: pass the kernel's own (its parameter's name)", n, what), a));
                            }
                        };
                        gs.push(self.binding(x));
                        continue;
                    }
                    self.not_whole_buffer(a)?;
                    parts.push(self.expr(a)?);
                }
                if !gs.is_empty() {
                    w = self.insts.borrow_mut().instance(n, &gs, &w, self.kfns);
                }
                return Ok(format!("{}({})", w, parts.join(", ")));
            }
        }
        // a fixed-size array's element and length (`s[i]` and `len(s)`,
        // lowered to the list library's calls)
        if let MirExprKind::Name(n) = &func.kind {
            let base = n.split("__").filter(|p| !p.is_empty()).next().map(|p| format!("__{}", p)).unwrap_or_default();
            if let (true, Some((a, len))) = (n.starts_with("__list_"), args.first().and_then(|x| self.array_local(x))) {
                match (base.as_str(), args.len()) {
                    ("__list_get", 2) => {
                        if let Some(k) = int_literal(&args[1]) {
                            if k < 0 || k >= len {
                                return Err(self.err(format!("the index {} is outside the value (a kernel's index is 0 to its length - 1)", k), &args[1]));
                            }
                        }
                        let i = self.expr(&args[1])?;
                        return Ok(format!("{}[{}]", a, i));
                    }
                    ("__list_len", 1) => return Ok(format!("{}i", len)),
                    _ => return Err(self.err(format!("a kernel's fixed-size array is read and written by element (`{}[i]`) and measured by `len`", a), e)),
                }
            }
        }
        // an AtomicBuffer parameter's method: WGSL's atomic builtins
        if let MirExprKind::Attr { value, name } = &func.kind {
            if let MirExprKind::Name(b) = &value.kind {
                if self.bound_as(b) == Some(Bound::Atomic) {
                    return self.atomic(e, b, name, args);
                }
            }
        }
        // std.gpu's subgroup functions
        if let MirExprKind::Name(n) = &func.kind {
            if let (Some((p, w)), false) = (subgroup_fn(n), self.is_local(n)) {
                return self.subgroup(e, p, w, args);
            }
        }
        if let MirExprKind::Name(n) = &func.kind {
            // int(x) / float(x) in a kernel: i32 / f32 (pat's int is i32
            // there, float f32); a fixed-width conversion: float32(x) ->
            // f32(x), ...
            let target = match n.as_str() {
                "int" if args.len() == 1 => Some(Type::Int),
                "float" if args.len() == 1 => Some(Type::Float),
                _ => Num::from_name(n).filter(|_| args.len() == 1).map(Type::Num),
            };
            if let Some(t) = target {
                let w = wgsl_type(&t).map_err(|m| self.err(m, e))?;
                // uint64(k) of an integer literal: the literal (the CPU's
                // value, beyond 2^63 included; a negative one is refused,
                // where the CPU stops); of a signed value, its two's
                // complement at 64 bits through i64 (naga's SPIR-V writer
                // zero-extends an i32 converted to u64, Metal sign-extends)
                if t == Type::Num(Num::U64) {
                    if let Some(v) = int_literal(&args[0]).filter(|_| !matches!(args[0].ty, Some(Type::Num(k)) if k.is_float())) {
                        return int_text(v, &t).map_err(|m| self.err(format!("{}({}): {}", n, v, m), e));
                    }
                    let a = self.expr(&args[0])?;
                    let at = args[0].ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
                    return Ok(if at == "i32" { format!("u64(i64({}))", a) } else { format!("u64({})", a) });
                }
                // an int literal beyond int32 converted: the abstract
                // integer, when the target holds it
                if let MirExprKind::Int(v) = &args[0].kind {
                    if int_text(*v, &Type::Int).is_err() {
                        let fits = match &t {
                            Type::Int | Type::Num(Num::I32 | Num::U32) => int_text(*v, &t).is_ok(),
                            _ => float_text(*v as f64, None, &t).is_ok(),
                        };
                        if !fits {
                            return Err(self.err(format!("{}({}) does not fit the type", n, v), e));
                        }
                        return Ok(format!("{}({})", w, v));
                    }
                }
                let a = self.expr(&args[0])?;
                return Ok(format!("{}({})", w, a));
            }
            // std.math, Python's abs/min/max (lowered to std.builtins'
            // __abs/__min2/__max2) and f32_from_bits: WGSL's builtins; a
            // generic builtin's instance (`__max2__float32`) is the builtin
            let b = ["__abs", "__min2", "__max2"]
                .iter()
                .find(|b| n == *b || n.starts_with(&format!("{}__", b)))
                .map(|b| b.to_string())
                .unwrap_or_else(|| n.clone());
            let wgsl = match (b.as_str(), args.len()) {
                ("__abs", 2) | ("fabs", 1) => Some("abs"),
                ("__min2", 2) => Some("min"),
                ("__max2", 2) => Some("max"),
                ("f32_from_bits" | "float32_from_bits", 1) => Some("bitcast<f32>"),
                ("f32_bits", 1) => Some("bitcast<u32>"),
                ("isnan" | "isinf" | "isfinite" | "log10" | "cbrt" | "hypot" | "expm1" | "log1p" | "erf" | "erfc" | "erfinv" | "erfcinv" | "ndtr" | "ndtri", _) => None,
                (m, _) if crate::num::is_math_fn(m) => Some(m),
                _ => None,
            };
            if let Some(w) = wgsl {
                // __abs(x, zero): x alone
                let used = if b == "__abs" { &args[..1] } else { args };
                let mut parts = Vec::new();
                for a in used {
                    parts.push(self.expr(a)?);
                }
                return Ok(format!("{}({})", w, parts.join(", ")));
            }
            match n.as_str() {
                // workgroup_barrier() is WGSL's workgroupBarrier()
                "workgroup_barrier" if args.is_empty() => return Ok("workgroupBarrier()".to_string()),
                // `len(buf)` in a kernel is WGSL's arrayLength; a Workgroup's
                // and a simd's length is their type's
                "len" if args.len() == 1 => {
                    let fixed = match &args[0].ty {
                        Some(Type::Class(c, a)) if c == "Workgroup" => match a.get(1) {
                            Some(Type::Const(n)) => Some(*n),
                            _ => None,
                        },
                        Some(Type::Simd(_, n)) => match &**n {
                            Type::Const(n) => Some(*n),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(len) = fixed.or_else(|| self.array_local(&args[0]).map(|(_, n)| n)) {
                        return Ok(format!("{}i", len));
                    }
                    let a = self.expr(&args[0])?;
                    return Ok(format!("i32(arrayLength(&{}))", a));
                }
                // the simd constructor: simd([a, b, c, d]) -> vec4<T>(a, b, c, d)
                "simd" | "__simd" if (n == "simd" && args.len() == 1) || (n == "__simd" && args.len() == 2) => {
                    let ty = match &e.ty {
                        Some(t @ Type::Simd(_, _)) => wgsl_type(t).map_err(|m| self.err(m, e))?,
                        _ => "vec4<f32>".to_string(),
                    };
                    let inner = match &args[0].kind {
                        MirExprKind::List(items) => {
                            let mut parts = Vec::new();
                            for it in items {
                                parts.push(self.expr(it)?);
                            }
                            parts.join(", ")
                        }
                        _ => self.expr(&args[0])?,
                    };
                    return Ok(format!("{}({})", ty, inner));
                }
                // the cooperative-matrix operations (naga's WGSL spelling)
                // coop_mat(): the zero matrix, its type from the annotation
                "coop_mat" if args.is_empty() => {
                    if let Some(Type::Class(cn, cargs)) = &e.ty {
                        if cn == "CoopMat" {
                            return Ok(format!("{}()", wgsl_coopmat(cargs).map_err(|m| self.err(m, e))?));
                        }
                    }
                    return Err(self.err("coop_mat()'s CoopMat type is not known here: annotate it (`var m: CoopMat[16, 16, float16, C] = coop_mat()`)", e));
                }
                // coop_load(buf, offset, stride) -> coopLoad<T>(&buf[offset], stride);
                // coop_load_t, the transpose -> coopLoadT
                "coop_load" | "coop_load_t" if args.len() == 3 => {
                    let ty = match &e.ty {
                        Some(Type::Class(cn, cargs)) if cn == "CoopMat" => wgsl_coopmat(cargs).map_err(|m| self.err(m, e))?,
                        _ => return Err(self.err("coop_load's CoopMat type is not known here: annotate it", e)),
                    };
                    let buf = self.expr(&args[0])?;
                    let off = self.expr(&args[1])?;
                    let stride = self.expr(&args[2])?;
                    let f = if n == "coop_load_t" { "coopLoadT" } else { "coopLoad" };
                    return Ok(format!("{}<{}>(&{}[{}], u32({}))", f, ty, buf, off, stride));
                }
                // coop_mul_add(a, b, c) -> coopMultiplyAdd(a, b, c)
                "coop_mul_add" if args.len() == 3 => {
                    let a = self.expr(&args[0])?;
                    let b = self.expr(&args[1])?;
                    let c = self.expr(&args[2])?;
                    return Ok(format!("coopMultiplyAdd({}, {}, {})", a, b, c));
                }
                // coop_store(buf, offset, stride, m) -> coopStore(m, &buf[offset], stride)
                "coop_store" if args.len() == 4 => {
                    let buf = self.expr(&args[0])?;
                    let off = self.expr(&args[1])?;
                    let stride = self.expr(&args[2])?;
                    let m = self.expr(&args[3])?;
                    return Ok(format!("coopStore({}, &{}[{}], u32({}))", m, buf, off, stride));
                }
                _ => {}
            }
        }
        // a simd reduction: v.sum() -> dot(v, vec4<T>(1))
        if let MirExprKind::Attr { value, name } = &func.kind {
            if name == "sum" && args.is_empty() {
                let v = self.expr(value)?;
                let (lane, one) = match value.ty.as_ref().map(wgsl_type) {
                    Some(Ok(t)) if t == "vec4<i32>" => ("i32", "1i"),
                    Some(Ok(t)) if t == "vec4<u32>" => ("u32", "1u"),
                    Some(Ok(t)) if t == "vec4<f16>" => ("f16", "1.0h"),
                    _ => ("f32", "1.0"),
                };
                return Ok(format!("dot({}, vec4<{}>({}))", v, lane, one));
            }
        }
        let callee = match &func.kind {
            MirExprKind::Name(n) => format!("`{}`", n),
            MirExprKind::Attr { name, .. } => format!("`.{}`", name),
            _ => "a function".to_string(),
        };
        Err(self.err(format!("a @kernel body cannot call {} (it may use operators, indexing, len(buf), v.sum(), std.math, abs/min/max, f32_bits/f32_from_bits, an AtomicBuffer's methods, the subgroup functions, coop_mat/coop_load/coop_load_t/coop_store/coop_mul_add, and call kernel functions)", callee), e))
    }

    /// `l op r` in WGSL, `ty` the result's type.
    fn binop(&mut self, op: crate::ast::BinOp, l: &MirExpr, r: &MirExpr, ty: Option<&Type>, at: Span) -> KResult<String> {
        use crate::ast::BinOp::*;
        let lt = l.ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
        if op == Pow {
            return self.pow(l, r, ty, at);
        }
        let ls = self.expr(l)?;
        // a simd operand with a scalar one: WGSL mixes a vector and a
        // scalar in `+ - * / %` only, so the scalar is splatted to the
        // vector (`vec4<u32>(x)`) for every operator; a shift's count is
        // a vector of u32 (`vec4<u32>(n & 31u)`)
        let rt = r.ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
        if lt.starts_with("vec") || rt.starts_with("vec") {
            let vt = if lt.starts_with("vec") { lt.clone() } else { rt.clone() };
            let ls = if lt.starts_with("vec") { ls } else { format!("{}({})", vt, ls) };
            if matches!(op, Shl | Shr) {
                let sym = if op == Shl { "<<" } else { ">>" };
                if let Some(k) = count_literal(r) {
                    if !(0..32).contains(&k) {
                        return Err(self.err(format!("a shift by {}: a kernel's integers have 32 bits (the CPU stops on a count outside its width)", k), r));
                    }
                    return Ok(format!("({} {} vec4<u32>({}u))", ls, sym, k));
                }
                let rs = self.expr(r)?;
                let count = if rt.starts_with("vec") {
                    if rt == "vec4<u32>" {
                        format!("({} & vec4<u32>(31u))", rs)
                    } else {
                        format!("(vec4<u32>({}) & vec4<u32>(31u))", rs)
                    }
                } else if rt == "u32" {
                    format!("vec4<u32>({} & 31u)", rs)
                } else {
                    format!("vec4<u32>(u32({}) & 31u)", rs)
                };
                return Ok(format!("({} {} {})", ls, sym, count));
            }
            let rs = self.expr(r)?;
            let rs = if rt.starts_with("vec") { rs } else { format!("{}({})", vt, rs) };
            let sym = match op {
                Add => "+",
                Sub => "-",
                Mul => "*",
                Div => "/",
                BitAnd => "&",
                BitOr => "|",
                BitXor => "^",
                _ => return Err(kerr("a kernel's simd vectors take `+ - * /` and, on integer lanes, `& | ^ << >>`", at)),
            };
            return Ok(format!("({} {} {})", ls, sym, rs));
        }
        // a shift's count is a u32 in WGSL; a literal one is within the
        // width (the CPU stops on another)
        if matches!(op, Shl | Shr) {
            if let Some(k) = count_literal(r) {
                if lt == "u64" && !(0..64).contains(&k) {
                    return Err(self.err(format!("a shift by {}: a uint64 has 64 bits (the CPU stops on a count outside its width)", k), r));
                }
                if lt != "u64" && !(0..32).contains(&k) {
                    return Err(self.err(format!("a shift by {}: a kernel's integers have 32 bits (the CPU stops on a count outside its width)", k), r));
                }
                if rt != "u32" {
                    return Ok(format!("({} {} {}u)", ls, if op == Shl { "<<" } else { ">>" }, k));
                }
            }
            let rs = self.expr(r)?;
            let rs = if rt == "u32" { rs } else { format!("u32({})", rs) };
            // a uint64's count read at run time is taken mod 64, WGSL's
            // rule, written out: naga's SPIR-V writer emits the shift
            // alone, whose value Vulkan leaves undefined from 64 on (Metal
            // takes the count mod 64)
            if lt == "u64" {
                return Ok(format!("({} {} ({} & 63u))", ls, if op == Shl { "<<" } else { ">>" }, rs));
            }
            // a 32-bit count read at run time, mod 32 the same way (what
            // Metal and an RTX 3060 both give without it, measured)
            return Ok(format!("({} {} ({} & 31u))", ls, if op == Shl { "<<" } else { ">>" }, rs));
        }
        let rs = self.expr(r)?;
        if op == Div && lt == "u64" {
            return Ok(self.u64_division("div", &ls, &rs));
        }
        let sym = match op {
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            // pat's `%` is floored (the divisor's sign) where WGSL's
            // truncates: a remainder of the other sign than the divisor is
            // moved by the divisor (never beyond int32: the two have
            // opposite signs); an unsigned remainder is already floored.
            // The truncated remainder is taken from the quotient, a - (a /
            // b) * b, and never from WGSL's signed `%`: with a negative
            // operand an RTX 3060's driver (595.99, Vulkan) answers it as
            // the unsigned remainder of the same bits (-7 % 3 is 0, -11 %
            // 1000 is 285), where Metal gives -1 and -11; `/` truncates on
            // both. A zero divisor gives 0, WGSL's value for `%`
            Mod => {
                return match lt.as_str() {
                    "u32" => Ok(format!("({} % {})", ls, rs)),
                    "u64" => Ok(self.u64_division("mod", &ls, &rs)),
                    "i32" => {
                        self.helpers.entry("pat_mod_i32__".to_string()).or_insert_with(|| {
                            "fn pat_mod_i32__(a: i32, b: i32) -> i32 {\n    if (b == 0i) {\n        return 0i;\n    }\n    let m = a - (a / b) * b;\n    if ((m != 0i) && ((m < 0i) != (b < 0i))) {\n        return m + b;\n    }\n    return m;\n}\n".to_string()
                        });
                        Ok(format!("pat_mod_i32__({}, {})", ls, rs))
                    }
                    // WGSL's float `%` is x - y * trunc(x / y), not the
                    // exact remainder the CPU's starts from
                    _ => Err(kerr(
                        "a @kernel computes `%` on integers: for floats write a - b * floor(a / b), which differs from the CPU's `%` where a / b is large or inexact (1e10 % 0.1 is 0.0884 on the CPU, 55.79 by WGSL's `%`)",
                        at,
                    )),
                };
            }
            FloorDiv => {
                return match lt.as_str() {
                    // an unsigned quotient is already floored
                    "u32" => Ok(format!("({} / {})", ls, rs)),
                    "u64" => Ok(self.u64_division("div", &ls, &rs)),
                    "i32" => {
                        self.helpers.entry("pat_floordiv_i32__".to_string()).or_insert_with(|| {
                            "fn pat_floordiv_i32__(a: i32, b: i32) -> i32 {\n    let q = a / b;\n    if (b == 0i) {\n        return q;\n    }\n    let m = a - q * b;\n    if ((m != 0i) && ((m < 0i) != (b < 0i))) {\n        return q - 1i;\n    }\n    return q;\n}\n".to_string()
                        });
                        Ok(format!("pat_floordiv_i32__({}, {})", ls, rs))
                    }
                    _ => Err(kerr(
                        "a @kernel computes `//` on integers: for floats write floor(a / b), which differs from `//` where a / b rounds to an integer (1.0 // 0.1 is 9.0, floor(1.0 / 0.1) is 10.0)",
                        at,
                    )),
                };
            }
            BitAnd => "&",
            BitOr => "|",
            BitXor => "^",
            Pow | Shl | Shr => unreachable!(),
        };
        Ok(format!("({} {} {})", ls, sym, rs))
    }

    /// A uint64 quotient (`div`: `/`, `//`) or remainder (`mod`) with
    /// WGSL's values (by zero, the dividend and 0), through a helper that
    /// divides without WGSL's `/` and `%` on u64: naga 29's Metal writer
    /// wraps them in a `select(rhs, 1u, ...)` Metal refuses ("call to
    /// 'select' is ambiguous"), a literal divisor included. Both operands
    /// below 2^32 divide in u32; any other by binary long division.
    fn u64_division(&mut self, which: &str, a: &str, b: &str) -> String {
        let name = format!("pat_{}_u64__", which);
        let (zero, fast, result) = if which == "div" { ("a", "/", "q") } else { ("0lu", "%", "r") };
        self.helpers.entry(name.clone()).or_insert_with(|| {
            format!(
                "fn {}(a: u64, b: u64) -> u64 {{\n    if (b == 0lu) {{\n        return {};\n    }}\n    if (((a >> 32u) == 0lu) && ((b >> 32u) == 0lu)) {{\n        return u64(u32(a) {} u32(b));\n    }}\n    var q = 0lu;\n    var r = 0lu;\n    var k = 64u;\n    while (k > 0u) {{\n        k = k - 1u;\n        let top = r >> 63u;\n        r = (r << 1u) | ((a >> k) & 1lu);\n        if ((top != 0lu) || (r >= b)) {{\n            r = r - b;\n            q = q | (1lu << k);\n        }}\n    }}\n    return {};\n}}\n",
                name, zero, fast, result
            )
        });
        format!("{}({}, {})", name, a, b)
    }

    /// `x ** y`. An integer base: a literal exponent from 0 to 16, as
    /// multiplications (the products wrap as the kernel's arithmetic
    /// does). A float base, any exponent, in three forms: a literal
    /// integer one by repeated squaring (`float_power_chain`), an integer
    /// one read at run time by the same squarings in a loop (the same
    /// bits), any other by WGSL's `pow` behind a helper that gives the
    /// CPU's answers where the devices' `pow` differs from it.
    fn pow(&mut self, l: &MirExpr, r: &MirExpr, ty: Option<&Type>, at: Span) -> KResult<String> {
        let (Some(bt), Some(rt)) = (l.ty.as_ref(), ty) else {
            return Err(kerr("`**` in a @kernel: the base's type is not known here", at));
        };
        let w = wgsl_type(bt).map_err(|m| self.err(m, l))?;
        if wgsl_type(rt).ok().as_deref() != Some(w.as_str()) || !matches!(w.as_str(), "i32" | "u32" | "u64" | "f32" | "f16") {
            return Err(kerr("a @kernel's `**` gives the base's type: an int or a float base of the result's type", at));
        }
        let float = w == "f32" || w == "f16";
        let one = match w.as_str() {
            "i32" => "1i",
            "u32" => "1u",
            "u64" => "1lu",
            "f16" => "1.0h",
            _ => "1.0f",
        };
        if !float {
            let k = int_literal(r).filter(|k| (0..=16).contains(k)).ok_or_else(|| {
                kerr(
                    "a @kernel computes an integer's `x ** k` for a literal k from 0 to 16, as multiplications: another exponent may be negative, where the CPU stops (`negative exponent`)",
                    at,
                )
            })?;
            let x = self.expr(l)?;
            return Ok(match k {
                0 => one.to_string(),
                1 => format!("({})", x),
                _ => {
                    let name = format!("pat_pow{}_{}__", k, w);
                    let product = vec!["x"; k as usize].join(" * ");
                    self.helpers.entry(name.clone()).or_insert_with(|| format!("fn {}(x: {}) -> {} {{\n    return {};\n}}\n", name, w, w, product));
                    format!("{}({})", name, x)
                }
            });
        }
        // 1. a literal integer exponent (`3`, `3.0`, `-2`): the squarings
        if let Some(k) = power_literal(r) {
            let x = self.expr(l)?;
            let p = match k.unsigned_abs() {
                0 => return Ok(one.to_string()),
                1 => format!("({})", x),
                m => {
                    let name = format!("pat_pow{}_{}__", m, w);
                    self.helpers.entry(name.clone()).or_insert_with(|| float_power_chain(&name, &w, m));
                    format!("{}({})", name, x)
                }
            };
            return Ok(if k < 0 { format!("({} / {})", one, p) } else { p });
        }
        let et = r.ty.as_ref().map(wgsl_type).and_then(|t| t.ok()).unwrap_or_default();
        let x = self.expr(l)?;
        let y = self.expr(r)?;
        match et.as_str() {
            // 2. an integer exponent read at run time: the same squarings
            "i32" | "u32" => {
                let name = format!("pat_powi_{}_{}__", w, et);
                self.helpers.entry(name.clone()).or_insert_with(|| float_power_loop(&name, &w, &et));
                Ok(format!("{}({}, {})", name, x, y))
            }
            // 3. any other: WGSL's pow, with the CPU's answers where the
            // devices differ (float16 through float32)
            "f32" | "f16" => {
                self.helpers.entry("pat_powf_f32__".to_string()).or_insert_with(|| FLOAT_POW.to_string());
                Ok(if w == "f16" || et == "f16" {
                    format!("{}(pat_powf_f32__(f32({}), f32({})))", w, x, y)
                } else {
                    format!("pat_powf_f32__({}, {})", x, y)
                })
            }
            _ => Err(kerr("a @kernel's float `**` takes an int or a float exponent", at)),
        }
    }
}

/// std.gpu's subgroup functions and WGSL's builtin of each (naga 29's
/// list: `subgroupElect` is not in it).
const SUBGROUP_FNS: &[(&str, &str)] = &[
    ("subgroup_size", "subgroup_size"),
    ("subgroup_invocation", "subgroup_invocation_id"),
    ("subgroup_add", "subgroupAdd"),
    ("subgroup_mul", "subgroupMul"),
    ("subgroup_min", "subgroupMin"),
    ("subgroup_max", "subgroupMax"),
    ("subgroup_and", "subgroupAnd"),
    ("subgroup_or", "subgroupOr"),
    ("subgroup_xor", "subgroupXor"),
    ("subgroup_all", "subgroupAll"),
    ("subgroup_any", "subgroupAny"),
    ("subgroup_exclusive_add", "subgroupExclusiveAdd"),
    ("subgroup_inclusive_add", "subgroupInclusiveAdd"),
    ("subgroup_exclusive_mul", "subgroupExclusiveMul"),
    ("subgroup_inclusive_mul", "subgroupInclusiveMul"),
    ("subgroup_ballot", "subgroupBallot"),
    ("subgroup_broadcast_first", "subgroupBroadcastFirst"),
    ("subgroup_broadcast", "subgroupBroadcast"),
    ("subgroup_shuffle", "subgroupShuffle"),
    ("subgroup_shuffle_xor", "subgroupShuffleXor"),
    ("subgroup_shuffle_up", "subgroupShuffleUp"),
    ("subgroup_shuffle_down", "subgroupShuffleDown"),
    ("subgroup_barrier", "subgroupBarrier"),
];

/// The WGSL types a subgroup function takes: a number, an integer.
const SUBGROUP_NUMS: &[&str] = &["i32", "u32", "f32", "f16"];
const SUBGROUP_NUMS_TEXT: &str = "a number (int, int32, uint32, float, float32 or float16)";
const SUBGROUP_INTS: &[&str] = &["i32", "u32"];
const SUBGROUP_INTS_TEXT: &str = "an integer (int, int32 or uint32)";

/// The subgroup function a call's name names (a generic one's instance,
/// `subgroup_add__float32`, is the function), with its WGSL builtin.
/// Is `e` a literal zero (`0`, `0.0`, `false`, `uint32(0)`): WGSL's zero
/// value of its type?
fn zero_literal(e: &MirExpr) -> bool {
    match &e.kind {
        MirExprKind::Int(0) | MirExprKind::Bool(false) => true,
        MirExprKind::Float(z) => *z == 0.0 && z.is_sign_positive(),
        MirExprKind::NumLit(k, b) => *b == 0 || (!k.is_float() && k.value(*b) == 0),
        MirExprKind::Call { func, args, .. } if args.len() == 1 => {
            matches!(&func.kind, MirExprKind::Name(n) if n == "int" || n == "float" || Num::from_name(n).is_some()) && zero_literal(&args[0])
        }
        _ => false,
    }
}

/// `[items] * count` (a list repeated: `__list_repeat`): the items and the
/// count.
fn list_repeat(e: &MirExpr) -> Option<(&[MirExpr], &MirExpr)> {
    // before the list library's rewrite (the interpreter's MIR): the
    // operator itself
    if let MirExprKind::BinOp { op: crate::ast::BinOp::Mul, l, r } = &e.kind {
        return match (&l.kind, &r.kind) {
            (MirExprKind::List(items), _) if !items.is_empty() => Some((items, r)),
            (_, MirExprKind::List(items)) if !items.is_empty() => Some((items, l)),
            _ => None,
        };
    }
    let MirExprKind::Call { func, args, .. } = &e.kind else { return None };
    let MirExprKind::Name(n) = &func.kind else { return None };
    if !(n == "__list_repeat" || n.starts_with("__list_repeat__")) || args.len() != 2 {
        return None;
    }
    match &args[0].kind {
        MirExprKind::List(items) if !items.is_empty() => Some((items, &args[1])),
        _ => None,
    }
}

fn subgroup_fn(n: &str) -> Option<(&'static str, &'static str)> {
    SUBGROUP_FNS.iter().copied().find(|(p, _)| n == *p || (n.starts_with(p) && n[p.len()..].starts_with("__")))
}

/// An operand written in place: a literal, a name, a conversion of one.
fn simple_operand(e: &MirExpr) -> bool {
    match &e.kind {
        MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::Bool(_) | MirExprKind::NumLit(..) | MirExprKind::Name(_) => true,
        MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e } => int_literal(e).is_some() || matches!(e.kind, MirExprKind::Float(_)),
        MirExprKind::Call { func, args, .. } if args.len() == 1 => {
            matches!(&func.kind, MirExprKind::Name(n) if n == "int" || n == "float" || Num::from_name(n).is_some()) && simple_operand(&args[0])
        }
        _ => false,
    }
}

/// The value of a literal exponent that is an integer, written as an int
/// (`3`, `-2`) or a float (`3.0`); a float beyond 4e18 is left to `pow`.
fn power_literal(e: &MirExpr) -> Option<i128> {
    match &e.kind {
        MirExprKind::Int(_) => int_literal(e),
        MirExprKind::NumLit(k, _) if k.is_int() => int_literal(e),
        MirExprKind::Float(v) => float_whole(*v),
        MirExprKind::NumLit(_, b) => float_whole(f64::from_bits(*b as u64)),
        MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e } => power_literal(e).map(|v| -v),
        MirExprKind::UnaryOp { op: crate::ast::UnOp::Pos, e } => power_literal(e),
        _ => None,
    }
}

fn float_whole(v: f64) -> Option<i128> {
    (v.fract() == 0.0 && v.abs() < 4.0e18).then_some(v as i128)
}

/// `x ** m` (m >= 2) of a float by repeated squaring, from the exponent's
/// low bit: the product of the squares whose bit is set, in the order the
/// bits come (`r = r * b`, the first one `r = b`), the next square
/// `b = b * b` made while bits remain. The loop of `float_power_loop`
/// makes the same products in the same order.
fn float_power_chain(name: &str, w: &str, m: u128) -> String {
    let mut s = format!("fn {}(x: {}) -> {} {{\n", name, w, w);
    let (mut b, mut r): (String, Option<String>) = ("x".to_string(), None);
    let (mut n, mut bit) = (m, 1u128);
    loop {
        if n & 1 == 1 {
            r = Some(match r {
                None => b.clone(),
                Some(r0) => {
                    let v = format!("r{}", bit);
                    let _ = writeln!(s, "    let {} = {} * {};", v, r0, b);
                    v
                }
            });
        }
        n >>= 1;
        if n == 0 {
            break;
        }
        bit <<= 1;
        let v = format!("p{}", bit);
        let _ = writeln!(s, "    let {} = {} * {};", v, b, b);
        b = v;
    }
    let _ = writeln!(s, "    return {};\n}}", r.unwrap_or_else(|| "x".to_string()));
    s
}

/// `x ** n` of a float, n an integer read at run time: the squarings of
/// `float_power_chain` in a loop (its first product `1 * b` is `b`); a
/// negative n gives the reciprocal.
fn float_power_loop(name: &str, w: &str, et: &str) -> String {
    let one = if w == "f16" { "1.0h" } else { "1.0f" };
    let (magnitude, reciprocal) = if et == "i32" {
        ("select(u32(n), 0u - u32(n), n < 0i)", format!("    if (n < 0i) {{\n        return {} / r;\n    }}\n", one))
    } else {
        ("n", String::new())
    };
    format!(
        "fn {}(x: {}, n: {}) -> {} {{\n    var m = {};\n    var b = x;\n    var r = {};\n    loop {{\n        if ((m & 1u) != 0u) {{\n            r = r * b;\n        }}\n        m = m >> 1u;\n        if (m == 0u) {{\n            break;\n        }}\n        b = b * b;\n    }}\n{}    return r;\n}}\n",
        name, w, et, w, magnitude, one, reciprocal
    )
}

/// `x ** y` of float32s by WGSL's `pow`, with the CPU's (C's `pow`)
/// answers where the devices answer otherwise: 1 for a zero exponent and
/// for a base of 1; for a zero base of either sign, 0 for a positive
/// exponent and an infinity for a negative one, negative when the base
/// is -0.0 and the exponent an odd integer; for a negative base, NaN
/// unless the exponent is an integer, else the power of the magnitude,
/// negative for an odd exponent. The NaN and the infinities are made from
/// bits held in a `var` (a constant expression may not be one).
const FLOAT_POW: &str = "fn pat_powf_f32__(x: f32, y: f32) -> f32 {
    if ((y == 0.0f) || (x == 1.0f)) {
        return 1.0f;
    }
    var bits = 0x7fc00000u;
    let whole = floor(y) == y;
    let odd = whole && (floor(y * 0.5f) != y * 0.5f);
    if (x == 0.0f) {
        bits = select(0u, 0x7f800000u, y < 0.0f);
        if (odd && ((bitcast<u32>(x) & 0x80000000u) != 0u)) {
            bits = bits | 0x80000000u;
        }
        return bitcast<f32>(bits);
    }
    if (x < 0.0f) {
        if (!whole) {
            return bitcast<f32>(bits);
        }
        let m = pow(-x, y);
        return select(m, -m, odd);
    }
    return pow(x, y);
}
";

/// The value of `fit`: v at a type the CPU checks (an integer kind's
/// range, int's 64 bits).
fn fit(v: i128, t: Option<&Type>) -> Option<i128> {
    match t {
        Some(Type::Num(k)) if k.is_int() => k.fit(v).map(|b| k.value(b)),
        _ => i64::try_from(v).ok().map(|v| v as i128),
    }
}

/// The most passes of a literal `range` a kernel unrolls (for_range).
const UNROLL: i128 = 16;

/// Does a loop body leave its loop early: a `break` or a `continue` at
/// its own level (inside an `if` or a block, not a nested loop's)?
fn loop_exits(stmts: &[MirStmt]) -> bool {
    use crate::mir::MirStmtKind as K;
    stmts.iter().any(|st| match &st.kind {
        K::Break | K::Continue => true,
        K::If { body, elifs, orelse, .. } => {
            loop_exits(&body.stmts) || elifs.iter().any(|(_, b)| loop_exits(&b.stmts)) || orelse.as_ref().is_some_and(|b| loop_exits(&b.stmts))
        }
        K::Block { block } | K::Unsafe { body: block } => loop_exits(&block.stmts),
        _ => false,
    })
}

/// Every expression of the statements, at any depth.
fn stmt_exprs(stmts: &[MirStmt], f: &mut dyn FnMut(&MirExpr)) {
    use crate::mir::MirStmtKind as K;
    for st in stmts {
        match &st.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Expr { expr: value } => value.walk(&mut |x| f(x)),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                target.walk(&mut |x| f(x));
                value.walk(&mut |x| f(x));
            }
            K::Return { value: Some(v) } => v.walk(&mut |x| f(x)),
            K::If { cond, body, elifs, orelse } => {
                cond.walk(&mut |x| f(x));
                stmt_exprs(&body.stmts, f);
                for (c, b) in elifs {
                    c.walk(&mut |x| f(x));
                    stmt_exprs(&b.stmts, f);
                }
                if let Some(b) = orelse {
                    stmt_exprs(&b.stmts, f);
                }
            }
            K::While { cond, body } => {
                cond.walk(&mut |x| f(x));
                stmt_exprs(&body.stmts, f);
            }
            K::For { iter, body, .. } => {
                iter.walk(&mut |x| f(x));
                stmt_exprs(&body.stmts, f);
            }
            K::Block { block } | K::Unsafe { body: block } => stmt_exprs(&block.stmts, f),
            _ => {}
        }
    }
}

/// Can the statements change the value of `e`: assign a name it reads,
/// or an element of a buffer it reads (themselves or by a kernel
/// function's call)?
fn changed_by(e: &MirExpr, stmts: &[MirStmt], tmpls: &HashMap<String, Template<'_>>) -> bool {
    let mut names = HashSet::new();
    assigned_names(stmts, &mut names);
    let mut bufs = HashMap::new();
    written_buffers(stmts, &mut bufs);
    written_through_calls(stmts, tmpls, &mut bufs);
    let mut changed = false;
    e.walk(&mut |x| match &x.kind {
        MirExprKind::Name(n) if names.contains(n) || bufs.contains_key(n) => changed = true,
        _ => {}
    });
    changed
}

/// The names the statements assign (`x = v`, `x += v`), at any depth.
fn assigned_names(stmts: &[MirStmt], out: &mut HashSet<String>) {
    use crate::mir::MirStmtKind as K;
    for st in stmts {
        match &st.kind {
            K::Assign { target, .. } | K::AugAssign { target, .. } => {
                if let MirExprKind::Name(n) = &target.kind {
                    out.insert(n.clone());
                }
            }
            K::If { body, elifs, orelse, .. } => {
                assigned_names(&body.stmts, out);
                for (_, b) in elifs {
                    assigned_names(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    assigned_names(&b.stmts, out);
                }
            }
            K::While { body, .. } | K::For { body, .. } => assigned_names(&body.stmts, out),
            K::Block { block } | K::Unsafe { body: block } => assigned_names(&block.stmts, out),
            _ => {}
        }
    }
}

/// The names of the buffers a kernel body assigns an element of
/// (`buf[i] = x`, `buf[i] += x`, `coop_store(buf, ...)`), at any depth,
/// each with the place of its first write.
fn written_buffers(stmts: &[crate::mir::MirStmt], out: &mut HashMap<String, Span>) {
    use crate::mir::MirStmtKind as K;
    for st in stmts {
        crate::mir_expr::each_stmt_expr(st, &mut |e| {
            if let MirExprKind::Call { func, args, .. } = &e.kind {
                if let (MirExprKind::Name(n), Some(MirExprKind::Name(b))) = (&func.kind, args.first().map(|a| &a.kind)) {
                    if n == "coop_store" {
                        out.entry(b.clone()).or_insert(e.span);
                    }
                }
            }
        });
        match &st.kind {
            K::Assign { target, .. } | K::AugAssign { target, .. } => {
                if let MirExprKind::Index { value, .. } = &target.kind {
                    if let MirExprKind::Name(n) = &value.kind {
                        out.entry(n.clone()).or_insert(target.span);
                    }
                }
            }
            K::If { body, elifs, orelse, .. } => {
                written_buffers(&body.stmts, out);
                for (_, b) in elifs {
                    written_buffers(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    written_buffers(&b.stmts, out);
                }
            }
            K::While { body, .. } | K::For { body, .. } => written_buffers(&body.stmts, out),
            K::Block { block } | K::Unsafe { body: block } => written_buffers(&block.stmts, out),
            _ => {}
        }
    }
}
