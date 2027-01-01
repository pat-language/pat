//! Compiled backends: compile a pat program to a native binary.
//!
//! - `patc <file.pat> -o <out>` — Cranelift backend (dev builds): full
//!   pipeline (lex → parse → HIR → check → MIR), MIR → Cranelift IR,
//!   object file, linked with the C runtime (`runtime/c/core.c`) via `cc`.
//! - `patc <file.pat> -o <out> --release` — LLVM backend (release builds):
//!   MIR → LLVM IR text, compiled by `clang -O3`, linked with the same
//!   C runtime.

mod clif;
mod freestanding;
mod platform;
pub(crate) use freestanding::noreturn as freestanding_noreturn;
pub use freestanding::{freestanding_target, Freestanding, FREESTANDING};
use freestanding::TlsClient;
pub use platform::PLATFORM_FLAG;
pub use clif::JitProgram;
pub(crate) mod layout;
mod llvmir;
mod wasm;
include!("win_names.rs");

use std::path::{Path, PathBuf};
use std::process::Command;

/// Run the full pipeline (lex → parse → HIR → check → MIR) on one source
/// text (a single-module program: user imports are not resolved).
/// Compile a checked program into executable memory (the Cranelift
/// backend, for `pat run`): the entry points the runtime's
/// `pat_jit_run` takes. The runtime must be linked into the running
/// process with its symbols exported (the `pat` binary does).
pub fn compile_jit(hir: &crate::hir::HirModule) -> Result<clif::JitProgram, String> {
    compile_jit_with(hir, &BuildOptions::default())
}

/// `compile_jit` with build options (pat.toml `[build]`: the overflow-check
/// flag is read while the MIR is lowered).
pub fn compile_jit_with(hir: &crate::hir::HirModule, opts: &BuildOptions) -> Result<clif::JitProgram, String> {
    enter_build(opts);
    let lowered = hir_to_mir(hir)?;
    clif::compile_module_jit(&lowered.mir)
}

/// A lowered program's Cranelift object for the host, with Cranelift's
/// IR verifier on (it is off in a release build of the compiler, for
/// speed: clif.rs, `verifier_wanted`): the `mir` fuzz target's last step.
/// A verifier error's text contains `Verifier`.
pub fn clif_object_verified(mir: &crate::mir::MirModule) -> Result<Vec<u8>, String> {
    clif::compile_module_verified(mir)
}

/// `compile_jit_with` for a program that already has the runtime library
/// linked and is checked (`with_runtime_library`, `check_typed`: `pat
/// run` checks the whole program, library included, before compiling):
/// its types are lowered with it, the program is not checked again.
pub fn compile_jit_prepared(hir: &crate::hir::HirModule, types: &crate::check::ExprTypes, opts: &BuildOptions) -> Result<clif::JitProgram, String> {
    enter_build(opts);
    let lowered = hir_to_mir_checked(hir, types)?;
    clif::compile_module_jit(&lowered.mir)
}

/// A REPL session on the JIT: each snippet is checked against the
/// session's state, compiled with every definition entered so far (the
/// latest of each name) and its own statements, and run in this process;
/// the globals live in the runtime's table across snippets. A clone is
/// the session's state at that point (the notebook engine goes back to
/// one); the compiled code is shared.
#[derive(Clone)]
pub struct JitSession {
    checker: crate::check::Checker,
    /// the runtime library's definitions (shared by the clones; one the
    /// session redefines is left out)
    lib: std::rc::Rc<Vec<crate::hir::HirStmt>>,
    /// the library's definitions without their bodies, once compiled
    /// (see `declaration_only`): lent to each snippet's lowering
    lib_stripped: std::rc::Rc<std::cell::RefCell<Option<Vec<crate::hir::HirStmt>>>>,
    /// the session's own definitions (functions, classes, enums, traits,
    /// externs, imports), the latest of each name
    defs: Vec<crate::hir::HirStmt>,
    /// the expression types of every snippet (each lexed as its own file)
    types: crate::check::ExprTypes,
    /// the globals bound so far
    globals: Vec<String>,
    /// the snippets lexed so far (each its own file id), shared by the
    /// clones: a file id is never reused
    snippets: std::rc::Rc<std::cell::Cell<usize>>,
    /// the compiled snippets (their code stays callable: a global may hold
    /// one of their functions)
    programs: std::rc::Rc<std::cell::RefCell<Vec<clif::JitProgram>>>,
    /// the code of every function compiled so far, by symbol: a snippet
    /// imports it instead of compiling it again
    compiled: clif::CompiledTable,
    /// the by-address `var` parameters of the functions compiled so far
    by_ref: clif::ByRefTable,
    /// the definitions (`fn f`, `type C`) whose code is in `compiled`:
    /// a snippet lowers them without their bodies
    compiled_defs: std::collections::HashSet<String>,
    /// the runtime library's definitions
    library_defs: std::collections::HashSet<String>,
    /// the code a function compiled against: a redefinition (or going
    /// back to an earlier state) takes a new one, and the session's
    /// functions compiled under another are compiled again (their calls
    /// and layouts may be other ones)
    epoch: u64,
    /// the last epoch taken, shared by the clones
    epochs: std::rc::Rc<std::cell::Cell<u64>>,
    /// whether the runtime library's top-level statements ran (the first
    /// compiled snippet runs them)
    library_ran: bool,
    /// the scalar globals' cells ({bits, set}) and kinds: the compiled
    /// code holds their addresses, so a cell is never freed (the clones
    /// share them)
    cells: std::collections::HashMap<String, (i64, i64)>,
    /// the cells (or 0: unbound) a snippet's init has not bound yet in
    /// the runtime's table
    unbound: Vec<(String, i64, i64)>,
}

/// A definition's key: a later definition of the same key replaces it.
fn def_key(s: &crate::hir::HirStmt) -> Option<String> {
    use crate::hir::HirStmtKind;
    match &s.kind {
        HirStmtKind::FuncDef(f) => Some(format!("fn {}", f.name)),
        HirStmtKind::ClassDef(c) => Some(format!("type {}", c.name)),
        HirStmtKind::EnumDef(e) => Some(format!("type {}", e.name)),
        HirStmtKind::TraitDef(t) => Some(format!("trait {}", t.name)),
        _ => None,
    }
}

/// A compiled definition as a snippet lowers it: its functions' bodies
/// left out, each marked `@__compiled` (the backend imports its code).
fn declaration_only(s: &crate::hir::HirStmt) -> crate::hir::HirStmt {
    use crate::hir::HirStmtKind;
    fn strip(f: &crate::hir::HirFunc) -> crate::hir::HirFunc {
        let mut f = f.clone();
        f.body = Vec::new();
        f.decorators.push(crate::ast::Decorator { name: crate::lir::lower::COMPILED.to_string(), arg: None, meta: Vec::new(), span: Default::default() });
        f
    }
    fn strip_methods(ms: &[crate::hir::HirStmt]) -> Vec<crate::hir::HirStmt> {
        ms.iter()
            .map(|m| match &m.kind {
                HirStmtKind::FuncDef(f) if f.type_params.is_empty() => crate::hir::HirStmt { kind: HirStmtKind::FuncDef(strip(f)), ..m.clone() },
                _ => m.clone(),
            })
            .collect()
    }
    let kind = match &s.kind {
        // a generic definition keeps its body: its instances are lowered
        // from it (the ones compiled before are imported by fingerprint)
        HirStmtKind::FuncDef(f) if !f.type_params.is_empty() => s.kind.clone(),
        HirStmtKind::ClassDef(c) if !c.type_params.is_empty() => s.kind.clone(),
        HirStmtKind::EnumDef(e) if !e.type_params.is_empty() => s.kind.clone(),
        HirStmtKind::FuncDef(f) => HirStmtKind::FuncDef(strip(f)),
        HirStmtKind::ClassDef(c) => {
            let mut c = c.clone();
            c.methods = strip_methods(&c.methods);
            HirStmtKind::ClassDef(c)
        }
        HirStmtKind::EnumDef(e) => {
            let mut e = e.clone();
            e.methods = strip_methods(&e.methods);
            HirStmtKind::EnumDef(e)
        }
        k => k.clone(),
    };
    crate::hir::HirStmt { kind, ..s.clone() }
}

/// A snippet checked: its statements (a lone expression bound to `_`),
/// as written, and the type of `_` (a lone expression's).
struct Checked {
    stmts: Vec<crate::hir::HirStmt>,
    written: Vec<crate::hir::HirStmt>,
    underscore: Option<crate::check::Type>,
}

impl JitSession {
    pub fn new() -> JitSession {
        let mut s = JitSession {
            checker: crate::check::Checker::new(),
            lib: Default::default(),
            lib_stripped: Default::default(),
            defs: Vec::new(),
            types: crate::check::ExprTypes::default(),
            globals: Vec::new(),
            snippets: Default::default(),
            programs: Default::default(),
            compiled: Default::default(),
            by_ref: Default::default(),
            compiled_defs: Default::default(),
            library_defs: Default::default(),
            epoch: 0,
            epochs: Default::default(),
            library_ran: false,
            cells: Default::default(),
            unbound: Vec::new(),
        };
        // the runtime library: checked once, a definition of every snippet
        // (std.gpu excepted: the JIT/interpreter does not link the wgpu shim;
        // and the TLS client of a target that runs no session)
        let gpu = std_module("gpu");
        let files: Vec<usize> = (0..RUNTIME_LIBRARY.len()).filter(|&i| i != gpu && !RUNTIME_LIBRARY[i].0.starts_with(TLS13_FILES)).collect();
        let lib = runtime_library_files(&files).expect("runtime/core/list.pat");
        s.checker.check_snippet(&lib).expect("runtime/core/list.pat checks");
        s.types.merge(s.checker.take_types());
        s.library_defs = lib.stmts.iter().filter_map(def_key).collect();
        s.lib = std::rc::Rc::new(lib.stmts);
        s
    }

    /// The checker, as the last snippet left it (its globals' types).
    pub fn checker(&self) -> &crate::check::Checker {
        &self.checker
    }

    /// The globals bound so far.
    pub fn globals(&self) -> &[String] {
        &self.globals
    }

    /// The type of a global, as the checker knows it.
    pub fn global_type(&self, name: &str) -> Option<String> {
        self.checker.lookup_type(name).map(|t| crate::check::fmt_type(&self.checker.resolve_deep(&t)))
    }

    /// The session's definitions that are not the runtime library's
    /// (their names: functions, classes, enums, traits).
    pub fn user_definitions(&self) -> Vec<String> {
        self.defs.iter().filter_map(def_key).map(|k| k.split_once(' ').map(|(_, n)| n.to_string()).unwrap_or(k)).collect()
    }

    /// A new epoch: the session's code compiled before is not reused
    /// (after going back to an earlier state, the code compiled since was
    /// compiled against other definitions).
    pub fn new_epoch(&mut self) {
        self.epochs.set(self.epochs.get() + 1);
        self.epoch = self.epochs.get();
        let lib = &self.library_defs;
        self.compiled_defs.retain(|k| lib.contains(k));
    }

    /// Lex, parse and check a snippet against the session (the checker
    /// keeps its definitions and globals).
    fn check(&mut self, src: &str) -> Result<Checked, String> {
        use crate::hir::{HirStmt, HirStmtKind};
        self.snippets.set(self.snippets.get() + 1);
        let tokens = crate::lexer::lex_file(src, self.snippets.get()).map_err(|e| e.message)?;
        let ast = crate::parser::parse(tokens).map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
        let mut hir = crate::hir::lower_snippet(&ast, &self.checker.module_bindings()).map_err(|e| e.message)?;
        // a pattern may name a variant of an earlier snippet's enum
        crate::hir::resolve_patterns(&mut hir, &self.checker.known_variants());
        // `C.make` of an earlier snippet's static method
        crate::hir::rewrite_static_calls(&mut hir, &|c, m| self.checker.is_static_method(c, m));
        self.checker.check_snippet(&hir).map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
        let types = self.checker.take_types();
        let written = hir.stmts.clone();
        // a lone expression with a non-none value: bind it to `_` (the
        // REPL's last-value variable) and print it; the checker learns the
        // binding after the run (it checked the bare expression)
        let mut underscore: Option<crate::check::Type> = None;
        if let [HirStmt { kind: HirStmtKind::Expr { expr }, span }] = hir.stmts.as_slice() {
            let ty = types.get(expr).cloned();
            if !matches!(ty, Some(crate::check::Type::None)) {
                underscore = ty;
                hir.stmts = crate::hir::repl_underscore_stmts(expr, *span);
            }
        }
        self.types.merge(types);
        Ok(Checked { stmts: hir.stmts, written, underscore })
    }

    /// The definitions with a snippet's (a definition replaces the one of
    /// its name), its top-level statements, and the globals it binds.
    fn split_defs(&mut self, stmts: Vec<crate::hir::HirStmt>) -> (Vec<crate::hir::HirStmt>, Vec<crate::hir::HirStmt>, Vec<String>) {
        use crate::hir::HirStmtKind;
        let mut defs = self.defs.clone();
        let mut top = Vec::new();
        for s in stmts {
            let is_def = matches!(
                s.kind,
                HirStmtKind::FuncDef(_)
                    | HirStmtKind::ClassDef(_)
                    | HirStmtKind::EnumDef(_)
                    | HirStmtKind::TraitDef(_)
                    | HirStmtKind::Extern { .. }
                    | HirStmtKind::Import { .. }
                    | HirStmtKind::ImportFrom { .. }
            );
            if is_def {
                if let Some(n) = def_key(&s) {
                    let before = defs.len();
                    defs.retain(|d| def_key(d).as_deref() != Some(n.as_str()));
                    // a redefinition: the code compiled against the old
                    // one (calls, layouts) is compiled again
                    if defs.len() != before {
                        self.new_epoch();
                    } else if self.lib.iter().any(|d| def_key(d).as_deref() == Some(n.as_str())) {
                        // the library's: left out of it, all compiled again
                        std::rc::Rc::make_mut(&mut self.lib).retain(|d| def_key(d).as_deref() != Some(n.as_str()));
                        self.lib_stripped = Default::default();
                        self.new_epoch();
                        self.compiled_defs.clear();
                    }
                }
                defs.push(s);
            } else {
                top.push(s);
            }
        }
        let new_globals: Vec<String> = top
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::Binding { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        (defs, top, new_globals)
    }

    /// Lower and compile a snippet: the library's definitions and the
    /// session's (`defs`), then its top-level statements. `stripped`: the
    /// definitions compiled before without their bodies (their code
    /// imported).
    fn compile(&mut self, defs: &[crate::hir::HirStmt], top: &[crate::hir::HirStmt], stripped: bool) -> Result<(clif::JitProgram, std::time::Duration, std::time::Duration, usize), String> {
        use crate::hir::{HirStmt, HirStmtKind};
        // the library without its bodies, built once it is compiled
        let lib_compiled = self.lib.iter().filter_map(def_key).all(|k| self.compiled_defs.contains(&k));
        let cached = stripped && lib_compiled && self.library_ran;
        if cached && self.lib_stripped.borrow().is_none() {
            *self.lib_stripped.borrow_mut() = Some(self.lib.iter().map(|d| if def_key(d).is_some() { declaration_only(d) } else { d.clone() }).collect());
        }
        let mut stmts: Vec<HirStmt> = if cached {
            self.lib_stripped.borrow_mut().take().unwrap_or_default()
        } else {
            self.lib
                .iter()
                .map(|d| match def_key(d) {
                    Some(k) if stripped && self.compiled_defs.contains(&k) => declaration_only(d),
                    _ => d.clone(),
                })
                .collect()
        };
        let lib_len = stmts.len();
        stmts.extend(defs.iter().map(|d| match def_key(d) {
            Some(k) if stripped && self.compiled_defs.contains(&k) => declaration_only(d),
            _ => d.clone(),
        }));
        stmts.extend(top.iter().cloned());
        let module = crate::hir::HirModule { stmts, ..Default::default() };
        let t1 = std::time::Instant::now();
        // each snippet's made-up names in a range of their own (its file
        // id's: never reused, the clones included)
        let lowered = crate::mir::lower_typed_with_globals(&module, Some(&self.types), self.snippets.get() * 1_000_000, &self.globals);
        let t_mir = t1.elapsed();
        if cached {
            let mut stmts = module.stmts;
            stmts.truncate(lib_len);
            *self.lib_stripped.borrow_mut() = Some(stmts);
        }
        let mir = lowered.map_err(|e| format!("MIR lowering: {}", e.message))?;
        let t2 = std::time::Instant::now();
        let user_names: Vec<String> = defs
            .iter()
            .filter_map(|d| match &d.kind {
                HirStmtKind::FuncDef(f) => Some(f.name.clone()),
                HirStmtKind::ClassDef(c) => Some(crate::codegen::symbol(&c.name)),
                HirStmtKind::EnumDef(e) => Some(crate::codegen::symbol(&e.name)),
                _ => None,
            })
            .collect();
        let program = clif::compile_snippet_jit(&mir, &self.globals, &self.compiled, self.epoch, &user_names, &self.by_ref, &self.cell_table(), &self.unbound)?;
        Ok((program, t_mir, t2.elapsed(), mir.stmts.len()))
    }

    /// Give each global of a scalar type (`int`, `float`, `bool`,
    /// `char`; `_` excepted) a cell its snippets load and store, as a compiled
    /// program's module data, instead of the runtime's table by name. A
    /// global that gets a cell of another kind, or loses its cell, takes
    /// a new epoch (the code compiled before addressed the old one), as
    /// does an earlier global getting one (its code is compiled again,
    /// at the cell).
    fn prepare_cells(&mut self, new_globals: &[String]) {
        use crate::check::Type;
        let names: Vec<String> = self.globals.iter().chain(new_globals.iter()).cloned().collect();
        let mut stale = false;
        for name in names {
            // `_` takes its type after its snippet runs: in the table
            if name == "_" {
                continue;
            }
            let kind = match self.checker.lookup_type(&name).map(|t| self.checker.resolve_deep(&t)) {
                Some(Type::Int) => 'i',
                Some(Type::Float) => 'f',
                Some(Type::Bool) => 'o',
                Some(Type::Char) => 'c',
                _ => 'b',
            } as i64;
            let had = self.cells.get(&name).map(|(_, k)| *k);
            if had == Some(kind) || (had.is_none() && kind == 'b' as i64) {
                continue;
            }
            self.unbound.retain(|(n, _, _)| *n != name);
            if kind == 'b' as i64 {
                self.cells.remove(&name);
                self.unbound.push((name.clone(), 0, kind));
            } else {
                // the old cell stays alive: a function value compiled
                // against it may still be called
                let cell = Box::leak(Box::new([0i64; 2])).as_mut_ptr() as i64;
                self.unbound.push((name.clone(), cell, kind));
                self.cells.insert(name.clone(), (cell, kind));
            }
            stale |= had.is_some() || self.globals.contains(&name);
        }
        if stale {
            self.new_epoch();
        }
    }

    /// The cells as a snippet's code addresses them (name, address, kind).
    fn cell_table(&self) -> Vec<(String, i64, i64)> {
        self.cells.iter().map(|(n, (c, k))| (n.clone(), *c, *k)).collect()
    }

    fn add_globals(&mut self, names: Vec<String>) {
        for g in names {
            if !self.globals.contains(&g) {
                self.globals.push(g);
            }
        }
    }

    /// Check a snippet and record its definitions and globals without
    /// compiling or running it: the session as if it had run (the
    /// notebook engine replays the cells before an edited one, their
    /// values restored in the runtime's table).
    pub fn declare(&mut self, src: &str) -> Result<(), String> {
        let checked = self.check(src)?;
        let (defs, _, new_globals) = self.split_defs(checked.stmts);
        self.defs = defs;
        self.add_globals(new_globals);
        if let Some(ty) = checked.underscore {
            self.checker.bind_repl_global("_", ty);
            self.add_globals(vec!["_".to_string()]);
        }
        Ok(())
    }

    /// Check, compile and run one snippet; a lone expression's value is
    /// printed (unless it is none). `run` calls the runtime's snippet
    /// runner (`pat_jit_repl`, linked into `pat`) with the snippet's init
    /// and entry point. Err: the message to report (empty: a panic the
    /// runtime reported).
    pub fn eval(&mut self, src: &str, run: &dyn Fn(*const u8, *const u8) -> i32) -> Result<(), String> {
        self.eval_hooked(src, run, &mut |_, _| {})
    }

    /// `eval`, with `before_run` called once the snippet is checked and
    /// compiled, before it runs: the checker (the snippet's names known)
    /// and its statements as written.
    pub fn eval_hooked(
        &mut self,
        src: &str,
        run: &dyn Fn(*const u8, *const u8) -> i32,
        before_run: &mut dyn FnMut(&crate::check::Checker, &[crate::hir::HirStmt]),
    ) -> Result<(), String> {
        use crate::hir::{HirStmt, HirStmtKind};
        let t0 = std::time::Instant::now();
        let checked = self.check(src)?;
        let t_check = t0.elapsed();
        let ts = std::time::Instant::now();
        let (defs, top, new_globals) = self.split_defs(checked.stmts);
        self.prepare_cells(&new_globals);
        let t_split = ts.elapsed();
        let (program, t_mir, t_clif, nstmts) = match self.compile(&defs, &top, true) {
            Err(e) if e.starts_with(clif::STALE_IMPORT) => self.compile(&defs, &top, false)?,
            r => r?,
        };
        // every definition's code is compiled now
        self.compiled_defs = self.lib.iter().chain(defs.iter()).filter_map(def_key).collect();
        // the runtime library's top-level statements ran (its globals are
        // in the runtime's table): the next snippets read them there
        if !self.library_ran {
            self.library_ran = true;
            let mut lib_globals = Vec::new();
            std::rc::Rc::make_mut(&mut self.lib).retain(|d| {
                if def_key(d).is_some() || matches!(d.kind, HirStmtKind::Extern { .. } | HirStmtKind::Import { .. } | HirStmtKind::ImportFrom { .. }) {
                    return true;
                }
                if let HirStmtKind::Binding { name, .. } = &d.kind {
                    lib_globals.push(name.clone());
                }
                false
            });
            self.add_globals(lib_globals);
        }
        let th = std::time::Instant::now();
        before_run(&self.checker, &checked.written);
        if std::env::var("PAT_TIME").is_ok() {
            eprintln!("[time] definitions {:?} effects {:?} before the run {:?}", t_split, th.elapsed(), t0.elapsed());
        }
        let t3 = std::time::Instant::now();
        let status = run(program.init, program.main);
        // its init bound the new cells
        self.unbound.clear();
        if std::env::var("PAT_TIME").is_ok() {
            eprintln!("[time] check {:?} mir {:?} clif {:?} run {:?} ({} mir stmts)", t_check, t_mir, t_clif, t3.elapsed(), nstmts);
        }
        self.programs.borrow_mut().push(program);
        self.defs = defs;
        self.add_globals(new_globals);
        if status == 0 {
            // the run succeeded: `_` is bound in the checker too, so the
            // next snippets can read and rebind it
            if let Some(ty) = checked.underscore {
                self.checker.bind_repl_global("_", ty);
                self.add_globals(vec!["_".to_string()]);
            }
            Ok(())
        } else {
            // the panic was reported by the runtime
            Err(String::new())
        }
    }
}

impl Default for JitSession {
    fn default() -> Self {
        Self::new()
    }
}

/// A lowered program: its MIR, every expression typed (the backends keep
/// scalars unboxed where the type says so).
pub struct Lowered {
    pub mir: crate::mir::MirModule,
}

fn lower_to_mir(src: &str) -> Result<Lowered, String> {
    lower_to_mir_for(src, &BuildOptions::default())
}

fn lower_to_mir_for(src: &str, opts: &BuildOptions) -> Result<Lowered, String> {
    let tokens = crate::lexer::lex(src).map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
    let module = crate::parser::parse(tokens).map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
    let hir = crate::hir::lower(&module).map_err(|e| e.message)?;
    hir_to_mir_prepared(&with_runtime_library_for(&hir, opts)?)
}

/// The runtime library written in Pat (typed MIR, milestone 4), checked
/// and compiled with every compiled program (each file's spans in a file
/// id of its own): first runtime/core/, the operations of the types the
/// backends call by name (lists, dicts, sets, strings, equality and
/// copies), always there; then runtime/std/, the stdlib modules, each
/// brought in by the names it declares (see `module_decl`) and kept only
/// for the functions and classes a program reaches.
pub(crate) const RUNTIME_LIBRARY: &[(&str, &str)] = &[
    ("runtime/core/list.pat", include_str!("../../runtime/core/list.pat")),
    ("runtime/core/dict.pat", include_str!("../../runtime/core/dict.pat")),
    ("runtime/core/set.pat", include_str!("../../runtime/core/set.pat")),
    ("runtime/core/str.pat", include_str!("../../runtime/core/str.pat")),
    ("runtime/core/value.pat", include_str!("../../runtime/core/value.pat")),
    ("runtime/std/args.pat", include_str!("../../runtime/std/args.pat")),
    ("runtime/std/names.pat", include_str!("../../runtime/std/names.pat")),
    ("runtime/std/fs.pat", include_str!("../../runtime/std/fs.pat")),
    ("runtime/std/fspath.pat", include_str!("../../runtime/std/fspath.pat")),
    ("runtime/std/csv.pat", include_str!("../../runtime/std/csv.pat")),
    ("runtime/std/re.pat", include_str!("../../runtime/std/re.pat")),
    ("runtime/std/gz.pat", include_str!("../../runtime/std/gz.pat")),
    ("runtime/std/gzmem.pat", include_str!("../../runtime/std/gzmem.pat")),
    ("runtime/std/array.pat", include_str!("../../runtime/std/array.pat")),
    ("runtime/std/fmt.pat", include_str!("../../runtime/std/fmt.pat")),
    ("runtime/std/builtins.pat", include_str!("../../runtime/std/builtins.pat")),
    ("runtime/std/net.pat", include_str!("../../runtime/std/net.pat")),
    ("runtime/std/tls.pat", include_str!("../../runtime/std/tls.pat")),
    ("runtime/std/http.pat", include_str!("../../runtime/std/http.pat")),
    ("runtime/std/sync.pat", include_str!("../../runtime/std/sync.pat")),
    ("runtime/std/gpu.pat", include_str!("../../runtime/std/gpu.pat")),
    ("runtime/std/crypto.pat", include_str!("../../runtime/std/crypto.pat")),
    ("runtime/std/stats.pat", include_str!("../../runtime/std/stats.pat")),
    ("runtime/std/datetime.pat", include_str!("../../runtime/std/datetime.pat")),
    ("runtime/std/dataframe.pat", include_str!("../../runtime/std/dataframe.pat")),
    ("runtime/std/parquet.pat", include_str!("../../runtime/std/parquet.pat")),
    ("runtime/std/plot.pat", include_str!("../../runtime/std/plot.pat")),
    ("runtime/std/process.pat", include_str!("../../runtime/std/process.pat")),
    ("runtime/std/bgzf.pat", include_str!("../../runtime/std/bgzf.pat")),
    ("runtime/std/csvreader.pat", include_str!("../../runtime/std/csvreader.pat")),
    ("runtime/std/pty.pat", include_str!("../../runtime/std/pty.pat")),
    ("runtime/std/json.pat", include_str!("../../runtime/std/json.pat")),
    ("runtime/std/random.pat", include_str!("../../runtime/std/random.pat")),
    ("runtime/std/hash.pat", include_str!("../../runtime/std/hash.pat")),
    ("runtime/std/floatfmt.pat", include_str!("../../runtime/std/floatfmt.pat")),
    ("runtime/std/math.pat", include_str!("../../runtime/std/math.pat")),
    ("runtime/std/yaml.pat", include_str!("../../runtime/std/yaml.pat")),
    ("runtime/std/toml.pat", include_str!("../../runtime/std/toml.pat")),
    ("runtime/std/table.pat", include_str!("../../runtime/std/table.pat")),
    ("runtime/std/future.pat", include_str!("../../runtime/std/future.pat")),
    ("runtime/std/zip.pat", include_str!("../../runtime/std/zip.pat")),
    // the TLS client of aarch64-edios: TLS13_FILES
    ("runtime/std/tls13_der.pat", include_str!("../../runtime/std/tls13_der.pat")),
    ("runtime/std/tls13_numbers.pat", include_str!("../../runtime/std/tls13_numbers.pat")),
    ("runtime/std/tls13_signatures.pat", include_str!("../../runtime/std/tls13_signatures.pat")),
    ("runtime/std/tls13_certificates.pat", include_str!("../../runtime/std/tls13_certificates.pat")),
    ("runtime/std/tls13_chacha.pat", include_str!("../../runtime/std/tls13_chacha.pat")),
    ("runtime/std/tls13_aes.pat", include_str!("../../runtime/std/tls13_aes.pat")),
    ("runtime/std/tls13_x25519.pat", include_str!("../../runtime/std/tls13_x25519.pat")),
    ("runtime/std/tls13_schedule.pat", include_str!("../../runtime/std/tls13_schedule.pat")),
    ("runtime/std/tls13_client.pat", include_str!("../../runtime/std/tls13_client.pat")),
    ("runtime/std/tls13.pat", include_str!("../../runtime/std/tls13.pat")),
];

/// The TLS 1.3 client written in pat: in a program of a target that has it
/// (`Freestanding::tls_client`), and in none that does not name its functions.
const TLS13_FILES: &str = "runtime/std/tls13";

/// Does the lowered MIR include the std.gpu module (the program names
/// one of its names)?
fn mir_uses_gpu(mir: &crate::mir::MirModule) -> bool {
    let gpu_file = library_file_id(std_module("gpu"));
    mir.stmts.iter().any(|s| s.span.file == gpu_file)
}

/// Does the lowered MIR include std.net's TLS (runtime/std/tls.pat,
/// which std.http calls)?
fn mir_uses_tls(mir: &crate::mir::MirModule) -> bool {
    let tls_file = library_file_id(std_module("tls"));
    mir.stmts.iter().any(|s| s.span.file == tls_file)
}

/// mbedTLS's version (runtime/vendor/mbedtls/VENDORED.md).
pub const MBEDTLS_VERSION: &str = "4.1.2";

/// The directories of mbedTLS's sources under runtime/vendor/mbedtls
/// (each .c file of each is compiled; build.rs lists the same), and its
/// include directories.
pub const MBEDTLS_SRC_DIRS: &[&str] = &["library", "tf-psa-crypto/core", "tf-psa-crypto/drivers/builtin/src", "tf-psa-crypto/dispatch", "tf-psa-crypto/extras", "tf-psa-crypto/platform", "tf-psa-crypto/utilities"];
pub const MBEDTLS_INCLUDE_DIRS: &[&str] = &[
    "include",
    "library",
    "tf-psa-crypto/include",
    "tf-psa-crypto/drivers/builtin/include",
    "tf-psa-crypto/core",
    "tf-psa-crypto/drivers/builtin/src",
    "tf-psa-crypto/dispatch",
    "tf-psa-crypto/extras",
    "tf-psa-crypto/platform",
    "tf-psa-crypto/utilities",
];

/// The flags every mbedTLS source and runtime/c/tls.c compile with:
/// its include directories, runtime/c (pat's settings,
/// runtime/c/pat_tls_config.h) and the two configuration files that
/// read those settings.
pub fn mbedtls_flags(root: &Path) -> Vec<String> {
    let base = root.join("runtime/vendor/mbedtls");
    let mut v: Vec<String> = MBEDTLS_INCLUDE_DIRS.iter().map(|d| format!("-I{}", base.join(d).display())).collect();
    v.push(format!("-I{}", root.join("runtime/c").display()));
    v.push("-DMBEDTLS_USER_CONFIG_FILE=\"pat_tls_config.h\"".to_string());
    v.push("-DTF_PSA_CRYPTO_USER_CONFIG_FILE=\"pat_tls_config.h\"".to_string());
    v
}

/// std.net's TLS for a program that uses it (std.http included): an
/// archive of mbedTLS and runtime/c/tls.c, compiled once per mbedTLS
/// version, glue and settings, compiler and target into the cache
/// directory (written whole, then renamed: builds in parallel never read
/// a partial one). An archive: the linker takes only the objects the
/// program reaches. None for a program that does not use TLS.
fn compile_tls(mir: &crate::mir::MirModule, _out: &Path) -> Result<Option<PathBuf>, String> {
    if !mir_uses_tls(mir) {
        return Ok(None);
    }
    tls_archive().map(Some)
}

fn tls_archive() -> Result<PathBuf, String> {
    use std::hash::Hasher;
    let root = pat_home();
    let glue = root.join("runtime/c/tls.c");
    let mut srcs: Vec<PathBuf> = Vec::new();
    for d in MBEDTLS_SRC_DIRS {
        let mut v: Vec<PathBuf> = std::fs::read_dir(root.join("runtime/vendor/mbedtls").join(d))
            .map_err(|e| format!("cannot read runtime/vendor/mbedtls/{}: {}", d, e))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map_or(false, |x| x == "c"))
            .collect();
        v.sort();
        srcs.extend(v);
    }
    srcs.push(glue.clone());
    let cmd = cc_command();
    let compiler: Vec<String> = std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy().to_string()).collect();
    let mut flags: Vec<String> = vec!["-O2".to_string(), "-fPIC".to_string(), "-pthread".to_string()];
    flags.extend(mbedtls_flags(&root));
    if target_is_windows() {
        // (win.h reads zlib's header)
        flags.extend(["-D__USE_MINGW_ANSI_STDIO=1", "-ffunction-sections", "-fdata-sections"].map(String::from));
        flags.push(format!("-I{}", root.join("runtime/vendor/zlib").display()));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(MBEDTLS_VERSION.as_bytes());
    for p in ["tls.c", "pat_tls_config.h", "win.h"] {
        let p = root.join("runtime/c").join(p);
        h.write(&std::fs::read(&p).map_err(|e| format!("cannot read {}: {}", p.display(), e))?);
    }
    for a in compiler.iter().chain(flags.iter()) {
        h.write(a.as_bytes());
        h.write_u8(0);
    }
    h.write(compiler_version(&compiler).as_bytes());
    h.write(archiver().as_bytes());
    let dir = cache_dir();
    let lib = dir.join(format!("libpat_tls-{:016x}.a", h.finish()));
    if lib.exists() {
        return Ok(lib);
    }
    let work = dir.join(format!("tls-build-{:016x}.{}", h.finish(), crate::unique_tag()));
    std::fs::create_dir_all(&work).map_err(|e| format!("cannot create {}: {}", work.display(), e))?;
    let result = (|| {
        let mut objs = Vec::new();
        // as many at once as there are cores
        let cap = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut jobs = std::collections::VecDeque::new();
        let mut failed = None;
        let mut wait = |(src, child): (PathBuf, std::process::Child)| -> Result<(), String> {
            let o = child.wait_with_output().map_err(|e| format!("cc: {}", e))?;
            if !o.status.success() && failed.is_none() {
                failed = Some(format!("compiling {} (std.net's TLS) failed:\n{}", src.display(), String::from_utf8_lossy(&o.stderr)));
            }
            Ok(())
        };
        for (i, src) in srcs.iter().enumerate() {
            if jobs.len() >= cap {
                jobs.pop_front().map_or(Ok(()), &mut wait)?;
            }
            let obj = work.join(format!("{}-{}.o", i, src.file_stem().unwrap_or_default().to_string_lossy()));
            let child = cc_command()
                .args(&flags)
                .arg("-c")
                .arg(src)
                .arg("-o")
                .arg(&obj)
                .stderr(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| format!("cannot run the C compiler for mbedTLS: {}", e))?;
            jobs.push_back((src.clone(), child));
            objs.push(obj);
        }
        jobs.into_iter().try_for_each(&mut wait)?;
        if let Some(e) = failed {
            return Err(e);
        }
        let tmp = work.join("libpat_tls.a");
        let st = Command::new(archiver()).arg("rcs").arg(&tmp).args(&objs).status().map_err(|e| format!("cannot run ar: {}", e))?;
        if !st.success() {
            return Err("ar failed (std.net's TLS)".to_string());
        }
        if std::fs::rename(&tmp, &lib).is_err() && !lib.exists() {
            return Err(format!("cannot write {}", lib.display()));
        }
        Ok(lib.clone())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Does the runtime's object list include std.net's TLS archive?
fn has_tls(runtime_os: &[PathBuf]) -> bool {
    runtime_os.iter().any(|o| o.file_name().map_or(false, |n| n.to_string_lossy().starts_with("libpat_tls")))
}

/// Does the lowered MIR include the std.parquet module?
fn mir_uses_parquet(mir: &crate::mir::MirModule) -> bool {
    let pq_file = library_file_id(std_module("parquet"));
    mir.stmts.iter().any(|s| s.span.file == pq_file)
}

/// The std.parquet shim (runtime/parquet-shim): a Rust library over the
/// arrow-rs `arrow`/`parquet` crates exposing the `pat_parquet_*` C
/// interface (parquet read as an ArrowArrayStream). build.rs builds it
/// with pat; a missing or stale one is built here (shim_file).
fn parquet_shim_lib() -> Result<PathBuf, String> {
    shim_file("parquet", "libpat_parquet_shim.a")
}

/// The std.parquet shim as a shared library, for `pat run` (the JIT and
/// the interpreter): loaded into the process, its symbols resolve the
/// program's std.parquet externs.
pub fn parquet_shim_dylib() -> Result<PathBuf, String> {
    shim_file("parquet", if cfg!(target_os = "macos") { "libpat_parquet_shim.dylib" } else { "libpat_parquet_shim.so" })
}

/// Does the program (its HIR with the runtime library) include std.parquet?
pub fn hir_uses_parquet(hir: &crate::hir::HirModule) -> bool {
    let pq_file = library_file_id(std_module("parquet"));
    hir.stmts.iter().any(|s| s.span.file == pq_file)
}

/// Does the runtime's object list include the std.parquet shim?
fn has_parquet_shim(runtime_os: &[PathBuf]) -> bool {
    runtime_os.iter().any(|o| o.file_name().map_or(false, |n| n == "libpat_parquet_shim.a"))
}

/// The system libraries the shims' Rust code needs at the link, beyond
/// the C runtime's (rustc's `--print native-static-libs`): std.gpu's wgpu
/// (Metal), std.parquet's arrow (chrono's iana-time-zone reads the time
/// zone through CoreFoundation on macOS); on Linux libdl, librt and
/// libpthread (one with libc in glibc 2.34 and later).
fn shim_link_args(runtime_os: &[PathBuf], macos: bool) -> Vec<String> {
    let (gpu, pq) = (has_gpu_shim(runtime_os), has_parquet_shim(runtime_os));
    let mut args = Vec::new();
    // std.net's TLS reads macOS's trust store (runtime/c/tls.c)
    if macos && has_tls(runtime_os) {
        for f in ["Security", "CoreFoundation"] {
            args.push("-framework".to_string());
            args.push(f.to_string());
        }
    }
    if !gpu && !pq {
        return args;
    }
    if macos {
        let mut fws: Vec<&str> = Vec::new();
        if gpu {
            fws.extend(["Metal", "Foundation", "QuartzCore", "CoreGraphics"]);
        }
        if pq {
            fws.push("CoreFoundation");
        }
        for f in fws {
            args.push("-framework".to_string());
            args.push(f.to_string());
        }
        if gpu {
            args.push("-lobjc".to_string());
        }
        if pq {
            args.push("-liconv".to_string());
        }
    } else {
        args.extend(["-ldl", "-lrt", "-lpthread"].map(String::from));
    }
    args
}

/// The std.parquet shim archive for a program that uses std.parquet;
/// None for one that does not.
fn compile_parquet(mir: &crate::mir::MirModule, _out: &Path) -> Result<Option<PathBuf>, String> {
    if !mir_uses_parquet(mir) {
        return Ok(None);
    }
    Ok(Some(parquet_shim_lib()?))
}

/// The std.gpu shim (runtime/gpu-shim): a Rust library over the `wgpu`
/// crate exposing the same `pat_gpu_*` C interface the Pat shell calls.
/// Unlike wgpu-native's C API it enables wgpu's experimental features
/// (cooperative matrices / tensor cores). Built on demand with cargo and
/// cached in the cargo target directory (copied whole, then renamed:
/// builds in parallel never read a partial file): the static archive
/// compiled programs link.
fn gpu_shim_lib() -> Result<PathBuf, String> {
    shim_file("gpu", "libpat_gpu_shim.a")
}

/// The std.gpu shim as a shared library, for the JIT (`pat run`,
/// `pat test`): loaded into the process, its symbols resolve the
/// program's std.gpu externs.
pub fn gpu_shim_dylib() -> Result<PathBuf, String> {
    shim_file("gpu", if cfg!(target_os = "macos") { "libpat_gpu_shim.dylib" } else { "libpat_gpu_shim.so" })
}

/// The directory of pat's support files: the C runtime's sources
/// (`runtime/c`, `runtime/vendor`), the browser host of the wasm target
/// (`runtime/web`) and, in an installation, the prebuilt std.gpu and
/// std.parquet shims (`lib/`). `$PAT_HOME`, else `<exe>/../lib/pat` (an
/// installation from a release archive: `bin/patc` beside `lib/pat`,
/// symbolic links to the executable followed), else the source tree the
/// binary was built from (a `cargo build` in the repository; a release
/// archive's binaries, built with `PAT_DIST` set, name none).
pub fn pat_home() -> PathBuf {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        if let Ok(h) = std::env::var("PAT_HOME") {
            if !h.is_empty() {
                return PathBuf::from(h);
            }
        }
        let beside = std::env::current_exe()
            .ok()
            .and_then(|e| crate::paths::canonical(&e).ok())
            .and_then(|e| Some(e.parent()?.parent()?.join("lib/pat")))
            .unwrap_or_else(|| PathBuf::from("lib/pat"));
        let source = env!("PAT_SOURCE_DIR");
        if beside.join("runtime/c/core.c").is_file() || source.is_empty() {
            return beside;
        }
        PathBuf::from(source)
    })
    .clone()
}

/// Whether the support files are a source tree (the shims' sources, a
/// `target/` directory of its own) rather than an installation.
fn home_is_source_tree() -> bool {
    pat_home().join("Cargo.toml").is_file()
}

/// Where builds keep what they compile once (the runtime's objects,
/// mimalloc, zlib for wasm, a release build's modules): the source
/// tree's `target/`; for an installation `$XDG_CACHE_HOME/pat`, else
/// `~/.cache/pat` (the installation's own directory may be read-only).
pub(crate) fn cache_dir() -> PathBuf {
    if home_is_source_tree() {
        return pat_home().join("target");
    }
    crate::paths::user_cache_dir().join("pat")
}

/// One of a shim's build files (the archive or the shared library) of
/// runtime/<kind>-shim (std.gpu's, std.parquet's), built with cargo if a
/// shim source is newer than it, installed in target/ (copied whole, then
/// renamed: builds in parallel never read a partial file).
fn shim_file(kind: &str, name: &str) -> Result<PathBuf, String> {
    let home = pat_home();
    if !home_is_source_tree() {
        // an installation ships its shims prebuilt
        let lib = home.join("lib").join(name);
        if lib.is_file() {
            return Ok(lib);
        }
        return Err(format!("std.{} needs its shim, {}, which this installation of pat does not have", kind, lib.display()));
    }
    let root = home.as_path();
    let lib = root.join("target").join(name);
    let dir = format!("runtime/{}-shim", kind);
    // the cached file serves while no shim source is newer
    let newest_src = ["src/lib.rs", "Cargo.toml", "Cargo.lock"]
        .iter()
        .filter_map(|f| std::fs::metadata(root.join(&dir).join(f)).and_then(|m| m.modified()).ok())
        .max();
    let fresh = |p: &Path| match (std::fs::metadata(p).and_then(|m| m.modified()), newest_src) {
        (Ok(built), Some(src)) => built >= src,
        (Ok(_), None) => true,
        _ => false,
    };
    if fresh(&lib) {
        return Ok(lib);
    }
    let built = root.join(&dir).join("target/release").join(name);
    if !fresh(&built) {
        let status = Command::new("cargo")
            .arg("build")
            .arg("--release")
            .arg("--manifest-path")
            .arg(root.join(&dir).join("Cargo.toml"))
            .status()
            .map_err(|e| format!("cannot run cargo to build the std.{} shim: {}", kind, e))?;
        if !status.success() {
            return Err(format!("building {} (the std.{} shim) failed", dir, kind));
        }
    }
    if !built.exists() {
        return Err(format!("the std.{} shim build produced no {}", kind, name));
    }
    std::fs::create_dir_all(root.join("target")).map_err(|e| format!("cannot create the target dir: {}", e))?;
    let tmp = root.join("target").join(format!("{}.{}.tmp", name, crate::unique_tag()));
    copy_contents(&built, &tmp).map_err(|e| format!("cannot copy the std.{} shim: {}", kind, e))?;
    if std::fs::rename(&tmp, &lib).is_err() {
        let _ = std::fs::remove_file(&tmp);
        if lib.exists() {
            return Ok(lib); // a parallel build installed it first
        }
        return Err(format!("cannot install the std.{} shim into target/", kind));
    }
    Ok(lib)
}

/// Does the program (its HIR with the runtime library) include std.gpu?
pub fn hir_uses_gpu(hir: &crate::hir::HirModule) -> bool {
    let gpu_file = library_file_id(std_module("gpu"));
    hir.stmts.iter().any(|s| s.span.file == gpu_file)
}

/// The std.gpu shim archive for a program that uses std.gpu; None for
/// one that does not.
fn compile_gpu(mir: &crate::mir::MirModule, _out: &Path) -> Result<Option<PathBuf>, String> {
    if !mir_uses_gpu(mir) {
        return Ok(None);
    }
    Ok(Some(gpu_shim_lib()?))
}

/// Does the runtime's object list include the std.gpu shim?
fn has_gpu_shim(runtime_os: &[PathBuf]) -> bool {
    runtime_os.iter().any(|o| o.file_name().map_or(false, |n| n == "libpat_gpu_shim.a"))
}

/// The number of core files (they come first in RUNTIME_LIBRARY).
fn runtime_core() -> usize {
    RUNTIME_LIBRARY.iter().take_while(|(p, _)| p.starts_with("runtime/core/")).count()
}

/// A stdlib module's declaration, its file's leading comment lines:
/// `# names: a b c`, the names whose mention brings the module into a
/// program, and `# calls: fs fmt`, the modules it calls (by file stem).
fn module_decl(src: &str) -> (Vec<&str>, Vec<&str>) {
    let (mut names, mut calls) = (Vec::new(), Vec::new());
    for line in src.lines().take_while(|l| l.starts_with('#')) {
        if let Some(r) = line.strip_prefix("# names:") {
            names.extend(r.split_whitespace());
        } else if let Some(r) = line.strip_prefix("# calls:") {
            calls.extend(r.split_whitespace());
        }
    }
    (names, calls)
}

/// The modules of a runtime/std file whose stem is not its module's name
/// (std.csv is csv.pat and csvreader.pat; builtins.pat and fmt.pat are the
/// prelude's, names.pat and the files of TLS13_FILES the library's own, of no
/// module).
const FILE_MODULES: &[(&str, &[&str])] = &[
    ("csvreader", &["csv"]),
    ("fspath", &["fs"]),
    ("gz", &["gzip", "gz"]),
    ("gzmem", &["gzip", "gz"]),
    ("floatfmt", &["str"]),
    ("tls", &["net"]),
    ("builtins", &[]),
    ("names", &[]),
    ("fmt", &[]),
    ("tls13", &[]),
    ("tls13_der", &[]),
    ("tls13_numbers", &[]),
    ("tls13_signatures", &[]),
    ("tls13_certificates", &[]),
    ("tls13_chacha", &[]),
    ("tls13_aes", &[]),
    ("tls13_x25519", &[]),
    ("tls13_schedule", &[]),
    ("tls13_client", &[]),
];

/// The names each std module gives `from std.X import`, read from
/// where pat defines them: the module-level names of the runtime/std
/// files a module is made of (their `# names:` and every definition but
/// the `__` ones), the builtins the interpreter's std modules hold (the
/// functions and types implemented in Rust: std.math's, std.io's,
/// std.option's...), and the few names neither has (RESIDUE).
pub(crate) fn std_module_table() -> &'static std::collections::HashMap<String, std::collections::HashSet<String>> {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<String, std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        // the names no file and no interpreter module defines: the
        // compiled modes' intrinsics (std.gpu's cooperative matrices,
        // std.ptr's), the builtins only the compiled modes have
        // (`exit`, std.time's `sleep`), and the second modules spec/stdlib.md
        // gives a name (std.task's `Channel`, std.dataframe's Parquet
        // functions, std.plot's `newick`)
        const RESIDUE: &[(&str, &[&str])] = &[
            ("io", &["exit"]),
            ("time", &["sleep"]),
            ("future", &["spawn_blocking"]),
            ("task", &["Channel", "yield_now"]),
            ("gpu", &["coop_load", "coop_load_t", "coop_mat", "coop_mul_add", "coop_store", "CoopMat", "kernel"]),
            ("ptr", &["alloc", "offset_of", "ptr_at", "ptr_of", "size_of", "static_alloc"]),
            ("dataframe", &["read_parquet", "write_parquet"]),
            ("plot", &["newick"]),
            // `http_get` is std.http's, and std.net's as before
            ("net", &["http_get"]),
        ];
        let mut t: std::collections::HashMap<String, std::collections::HashSet<String>> = std::collections::HashMap::new();
        for (p, src) in RUNTIME_LIBRARY.iter().filter(|(p, _)| p.starts_with("runtime/std/")) {
            let stem = p.trim_start_matches("runtime/std/").trim_end_matches(".pat");
            let modules: Vec<&str> = FILE_MODULES.iter().find(|(f, _)| *f == stem).map_or(vec![stem], |(_, ms)| ms.to_vec());
            let mut names: std::collections::HashSet<String> = module_decl(src).0.into_iter().map(|n| n.to_string()).collect();
            let parsed = crate::lexer::lex_file(src, 0).ok().and_then(|tokens| crate::parser::parse(tokens).ok());
            if let Some(m) = parsed {
                names.extend(crate::modules::exports_of(&m).into_iter().filter(|n| !n.starts_with("__")));
            }
            for m in modules {
                t.entry(m.to_string()).or_default().extend(names.iter().cloned());
            }
        }
        for (m, names) in crate::interp::std_module_names() {
            t.entry(m).or_default().extend(names);
        }
        for (m, names) in RESIDUE {
            t.entry(m.to_string()).or_default().extend(names.iter().map(|n| n.to_string()));
        }
        t
    })
}

/// Whether `from std.<module> import <name>` names something: Ok when
/// the module gives it, else the std modules that do (none for a name
/// of no module).
pub fn std_module_gives(module: &str, name: &str) -> Result<(), Vec<String>> {
    let t = std_module_table();
    if t.get(module).is_some_and(|n| n.contains(name)) {
        return Ok(());
    }
    let mut owners: Vec<String> = t.iter().filter(|(_, n)| n.contains(name)).map(|(m, _)| format!("std.{}", m)).collect();
    owners.sort();
    Err(owners)
}

/// The names the pure-pat std modules declare (their `# names:`).
pub fn std_module_names() -> Vec<String> {
    RUNTIME_LIBRARY.iter().filter(|(p, _)| p.starts_with("runtime/std/")).flat_map(|(_, src)| module_decl(src).0.into_iter().map(|n| n.to_string())).collect()
}

/// The module-level functions and classes the runtime library defines
/// (`__list_append`, `__str_repeat`, ...): a program's definition of one
/// links under its qualified name, the library keeps its own.
pub fn runtime_library_names() -> Vec<String> {
    let mut out = Vec::new();
    for (_, src) in RUNTIME_LIBRARY {
        for line in src.lines() {
            let rest = match line.strip_prefix("def ").or_else(|| line.strip_prefix("class ")).or_else(|| line.strip_prefix("enum ")) {
                Some(r) => r,
                None => continue,
            };
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if !name.is_empty() {
                out.push(name);
            }
        }
    }
    out
}

/// The index in RUNTIME_LIBRARY of the stdlib module `stem`.
fn std_module(stem: &str) -> usize {
    let path = format!("runtime/std/{}.pat", stem);
    RUNTIME_LIBRARY.iter().position(|(p, _)| *p == path).unwrap_or_else(|| panic!("no stdlib module {}", path))
}

/// The words of a program's HIR: its names, attributes and strings (the
/// debug text's quoted strings) and its nodes' kinds (`Display`, an
/// operator's `Add`) — what a module's declared names are matched with.
fn hir_words(hir: &crate::hir::HirModule) -> std::collections::HashSet<String> {
    let text = format!("{:?}", hir.stmts);
    let mut words = std::collections::HashSet::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some((_, c)) = chars.next() {
                match c {
                    '\\' => {
                        if let Some((_, e)) = chars.next() {
                            s.push(e);
                        }
                    }
                    '"' => break,
                    c => s.push(c),
                }
            }
            words.insert(s);
        } else if c.is_alphabetic() || c == '_' {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if !(d.is_alphanumeric() || d == '_') {
                    break;
                }
                end = j + d.len_utf8();
                chars.next();
            }
            words.insert(text[i..end].to_string());
        }
    }
    words
}

/// The words of a program that name a stdlib module's declared names:
/// its words but the names it defines itself (a program's own `Batch`
/// class does not bring in std.gpu's).
fn named_words(hir: &crate::hir::HirModule) -> std::collections::HashSet<String> {
    let own = program_names(hir);
    let mut words = hir_words(hir);
    words.retain(|w| !own.contains(w));
    words
}

/// The runtime library's files a program needs: the core, and each
/// stdlib module whose declared names it mentions (a module named
/// needlessly costs only its checking), with the modules those call.
fn library_files_for(hir: &crate::hir::HirModule) -> Vec<usize> {
    library_files_with(hir, None)
}

/// The same, with a target's TLS client for a program that has std.net's TLS.
fn library_files_with(hir: &crate::hir::HirModule, tls_client: Option<&TlsClient>) -> Vec<usize> {
    let words = named_words(hir);
    let mut want: Vec<usize> = (0..runtime_core()).collect();
    let mut todo: Vec<usize> = (runtime_core()..RUNTIME_LIBRARY.len()).filter(|&i| module_decl(RUNTIME_LIBRARY[i].1).0.iter().any(|n| words.contains(*n))).collect();
    while let Some(i) = todo.pop() {
        if !want.contains(&i) {
            want.push(i);
            todo.extend(module_decl(RUNTIME_LIBRARY[i].1).1.iter().map(|m| std_module(m)));
            todo.extend(tls_client.filter(|_| i == std_module("tls")).map(|c| std_module(c.module)));
        }
    }
    want.sort();
    want
}

/// The file id of the runtime library's file `i` (its spans carry it).
pub(crate) fn library_file_id(i: usize) -> usize {
    let id = usize::MAX - 1 - i;
    debug_assert!(crate::lexer::is_internal_file(id));
    id
}

/// Whether a span is in one of the runtime library's domain modules
/// (plots, data frames, statistics, dates, JSON, Parquet, processes,
/// terminals, networking, the GPU): large functions, not the
/// operations every program's inner loops run (runtime/core, std.fs,
/// std.fmt, std.array...).
pub(crate) fn library_domain_file(file: usize) -> bool {
    const DOMAIN: &[&str] = &["plot", "dataframe", "stats", "datetime", "json", "parquet", "process", "pty", "net", "gpu"];
    let Some(i) = usize::MAX.checked_sub(1).and_then(|m| m.checked_sub(file)) else { return false };
    RUNTIME_LIBRARY.get(i).is_some_and(|(p, _)| DOMAIN.iter().any(|d| *p == format!("runtime/std/{}.pat", d)))
}

/// Whether a span is in the TLS client's files (runtime/std/tls13*.pat),
/// which are compiled as a program's are: LLVM chooses what is inlined. Its
/// ciphers, inlined into one another whole, take LLVM minutes.
pub(crate) fn tls13_file(file: usize) -> bool {
    library_index_of_file(file).is_some_and(|i| RUNTIME_LIBRARY[i].0.starts_with(TLS13_FILES))
}

/// Whether a span is in std.crypto, which a program that has the TLS client
/// compiles that way too: Ed25519's arithmetic, inlined whole, is half of the
/// time that LLVM takes for such a program, and a fifth of its code.
pub(crate) fn crypto_file(file: usize) -> bool {
    library_index_of_file(file).is_some_and(|i| RUNTIME_LIBRARY[i].0 == "runtime/std/crypto.pat")
}

/// The name an error shows for a runtime library file's span
/// (`runtime/core/dict.pat`, `<the type formatters>`), None for a
/// program's file.
pub fn library_file_name(file: usize) -> Option<String> {
    let i = usize::MAX.checked_sub(1)?.checked_sub(file)?;
    match i.cmp(&RUNTIME_LIBRARY.len()) {
        std::cmp::Ordering::Less => Some(format!("<pat {}>", RUNTIME_LIBRARY[i].0)),
        std::cmp::Ordering::Equal => Some("<pat's generated formatters>".to_string()),
        std::cmp::Ordering::Greater => None,
    }
}

/// The index in RUNTIME_LIBRARY of the library file whose spans carry
/// `file`, when it is one of them.
pub fn library_index_of_file(file: usize) -> Option<usize> {
    let i = usize::MAX.checked_sub(1)?.checked_sub(file)?;
    (i < RUNTIME_LIBRARY.len()).then_some(i)
}

/// The directory of the runtime library's sources on disk, when found:
/// `$PAT_RUNTIME` (the repo root, or the `runtime` dir itself), else an
/// ancestor of the running executable that has the library (a build in
/// the repo: `target/release/pat-lsp` → the repo root), else `pat_home`.
pub fn runtime_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        // `root` holds the library when `<root>/<RUNTIME_LIBRARY[0].0>`
        // (e.g. <root>/runtime/core/...) exists
        let has = |root: &Path| root.join(RUNTIME_LIBRARY[0].0).is_file();
        if let Ok(env) = std::env::var("PAT_RUNTIME") {
            let p = PathBuf::from(env);
            // $PAT_RUNTIME is the repo root, or the `runtime` dir itself
            if has(&p) {
                return Some(p);
            }
            if let Some(stripped) = RUNTIME_LIBRARY[0].0.strip_prefix("runtime/") {
                if p.join(stripped).is_file() {
                    return p.parent().map(|q| q.to_path_buf());
                }
            }
        }
        if let Some(a) = std::env::current_exe().ok().and_then(|e| e.ancestors().skip(1).find(|a| has(a)).map(|a| a.to_path_buf())) {
            return Some(a);
        }
        // an installation's copy (pat_home: `lib/pat/runtime/...`)
        Some(pat_home()).filter(|h| has(h))
    })
    .clone()
}

/// The on-disk path of the runtime library's file `i`, for the editor's
/// go-to-definition: under the runtime dir when its sources are found,
/// else materialized into the cache dir (`~/.cache/pat-lsp/...`) so the
/// definition still opens the source.
pub fn runtime_source_path(i: usize) -> PathBuf {
    let (rel, src) = RUNTIME_LIBRARY[i];
    if let Some(dir) = runtime_dir() {
        return dir.join(rel);
    }
    let out = crate::paths::user_cache_dir().join("pat-lsp").join(rel);
    if !out.is_file() {
        if let Some(parent) = out.parent() {
            let _ = std::fs::create_dir_all(parent);
            let _ = std::fs::write(&out, src);
        }
    }
    out
}

/// Drop the stdlib modules' functions and classes the program does not
/// reach (by name, or by a value of the class): what a program does not
/// use it does not link (a wasm program without gzip has no zlib).
fn prune_library_modules(m: &mut crate::mir::MirModule) {
    use std::collections::HashSet;
    use crate::mir::MirStmtKind as K;
    let module_file = |f: usize| (library_file_id(RUNTIME_LIBRARY.len() - 1)..=library_file_id(runtime_core())).contains(&f);
    let name_of = |s: &crate::mir::MirStmt| match &s.kind {
        K::FuncDef(f) => Some(f.name.clone()),
        K::ClassDef(c) => Some(c.def.name.clone()),
        K::EnumDef(e) => Some(e.def.name.clone()),
        _ => None,
    };
    fn mentions(t: &crate::check::Type, out: &mut HashSet<String>) {
        use crate::check::Type as T;
        match t {
            T::Class(n, ts) | T::Enum(n, ts) => {
                out.insert(n.clone());
                ts.iter().for_each(|t| mentions(t, out));
            }
            T::List(x) | T::Set(x) | T::Option(x) | T::Task(x) | T::Future(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) | T::Ptr(x) => mentions(x, out),
            T::Dict(a, b) | T::Result(a, b) | T::Simd(a, b) | T::Array(a, b) | T::Variadic(a, b) => {
                mentions(a, out);
                mentions(b, out);
            }
            T::Tuple(ts) => ts.iter().for_each(|t| mentions(t, out)),
            T::Function(ps, r) => {
                ps.iter().for_each(|t| mentions(t, out));
                mentions(r, out);
            }
            _ => {}
        }
    }
    let mut reached: HashSet<String> = HashSet::new();
    let mut visit = |s: &crate::mir::MirStmt, reached: &mut HashSet<String>| {
        crate::mir_expr::each_stmt_expr(s, &mut |e| {
            if let crate::mir::MirExprKind::Name(n) = &e.kind {
                reached.insert(n.clone());
            }
            if let Some(t) = &e.ty {
                mentions(t, reached);
            }
        })
    };
    let mut pending: Vec<usize> = Vec::new();
    for (i, s) in m.stmts.iter().enumerate() {
        if module_file(s.span.file) && name_of(s).is_some() {
            pending.push(i);
        } else {
            visit(s, &mut reached);
        }
    }
    let mut kept: HashSet<usize> = HashSet::new();
    loop {
        let before = kept.len();
        for &i in &pending {
            if !kept.contains(&i) && name_of(&m.stmts[i]).is_some_and(|n| reached.contains(&n)) {
                kept.insert(i);
                visit(&m.stmts[i], &mut reached);
            }
        }
        if kept.len() == before {
            break;
        }
    }
    let drop: HashSet<usize> = pending.into_iter().filter(|i| !kept.contains(i)).collect();
    let mut i = 0;
    m.stmts.retain(|_| {
        i += 1;
        !drop.contains(&(i - 1))
    });
}

/// The methods the runtime calls by name whether the program's code
/// names them or not: an iterator's `next` (a for loop over a box), a
/// class's `drop`, an error's `message`.
const RUNTIME_CALLED_METHODS: &[&str] = &["next", "drop", "message"];

/// Drop the methods of classes and enums that no attribute in the
/// program names: a method is called through an attribute (`x.mean()`,
/// statically or by name at run time) or bound as one (`x.mean`). A
/// trait impl (decorated: Display's `fmt`, `Eq`, `Ord`...), an
/// operator, a method the runtime calls by name and a name of the
/// compiler's own (`__...`) stay. A program that calls methods by a
/// name it computes (an extern `pat_call_method`, as patdyn declares)
/// keeps every method. The count of methods dropped.
fn prune_unreached_methods(m: &mut crate::mir::MirModule) -> usize {
    use crate::mir::MirStmtKind as K;
    use std::collections::HashSet;
    let dynamic = m.stmts.iter().any(|s| matches!(&s.kind, K::Extern { fns, .. } if fns.iter().any(|f| extern_symbol(&f.name) == "pat_call_method")));
    if dynamic {
        return 0;
    }
    let candidate = |s: &crate::mir::MirStmt| match &s.kind {
        K::FuncDef(f) if f.decorators.is_empty() && !f.name.starts_with("__") && !RUNTIME_CALLED_METHODS.contains(&f.name.as_str()) => Some(f.name.clone()),
        _ => None,
    };
    let mut attrs: HashSet<String> = HashSet::new();
    let visit = |s: &crate::mir::MirStmt, attrs: &mut HashSet<String>| {
        crate::mir_expr::each_stmt_expr(s, &mut |e| {
            if let crate::mir::MirExprKind::Attr { name, .. } = &e.kind {
                attrs.insert(name.clone());
            }
        })
    };
    // (statement, method) of each candidate; everything else visited
    let mut pending: Vec<(usize, usize)> = Vec::new();
    for (i, s) in m.stmts.iter().enumerate() {
        let methods = match &s.kind {
            K::ClassDef(c) => &c.methods,
            K::EnumDef(e) => &e.methods,
            _ => {
                visit(s, &mut attrs);
                continue;
            }
        };
        for (j, ms) in methods.iter().enumerate() {
            if candidate(ms).is_some() {
                pending.push((i, j));
            } else {
                visit(ms, &mut attrs);
            }
        }
    }
    fn method(m: &crate::mir::MirModule, (i, j): (usize, usize)) -> &crate::mir::MirStmt {
        match &m.stmts[i].kind {
            K::ClassDef(c) => &c.methods[j],
            K::EnumDef(e) => &e.methods[j],
            _ => unreachable!(),
        }
    }
    let mut kept: HashSet<(usize, usize)> = HashSet::new();
    loop {
        let before = kept.len();
        for &p in &pending {
            if kept.contains(&p) {
                continue;
            }
            let ms = method(m, p);
            if candidate(ms).is_some_and(|n| attrs.contains(&n)) {
                kept.insert(p);
                visit(ms, &mut attrs);
            }
        }
        if kept.len() == before {
            break;
        }
    }
    let drop: HashSet<(usize, usize)> = pending.into_iter().filter(|p| !kept.contains(p)).collect();
    for (i, s) in m.stmts.iter_mut().enumerate() {
        let methods = match &mut s.kind {
            K::ClassDef(c) => &mut c.methods,
            K::EnumDef(e) => &mut e.methods,
            _ => continue,
        };
        let mut j = 0;
        methods.retain(|_| {
            j += 1;
            !drop.contains(&(i, j - 1))
        });
    }
    drop.len()
}

/// The library functions the backends call by a name of their own (an
/// instance's base name): kept, with every instance, whether the
/// program's MIR names them or not.
const BACKEND_CALLED: &[&str] = &["__tuple_alloc", "__tuple_field"];

/// The library functions a backend calls in place of, or beside, a
/// function the program reaches: (the reached instance's base name, the
/// function kept with it, whether it is kept at the same instance). A
/// list's element read (`__list_get__T`) may be read borrowed
/// (`__list_box_at`, lir/lower.rs's lower_recv) and written back when a
/// `var` parameter gives it a new value (`__list_set__T`), as a dict's is
/// (`__dict_fetch__K__V`, `__dict_put__K__V`). The test
/// `backend_called_library_functions_are_kept` reads lower.rs for every
/// name it calls the library by: each is in BACKEND_CALLED or here.
const BACKEND_COMPANIONS: &[(&str, &str, bool)] = &[("__list_get", "__list_box_at", false), ("__list_get", "__list_set", true), ("__dict_fetch", "__dict_put", true)];

/// The library instances a list, set or dict literal is built with: the
/// constructor's and the one adding an element (an entry). Elements
/// not known statically are boxes (the `Any` instances).
pub(crate) fn literal_instances(expr: &crate::mir::MirExpr) -> Option<(String, String)> {
    use crate::check::Type;
    use crate::mir::{dict_library_elems, instance_name, library_elem, MirExprKind};
    let ty = expr.ty.as_ref().map(strip_qual);
    let (args, new, add) = match &expr.kind {
        MirExprKind::Dict(_) => match ty {
            Some(Type::Dict(k, v)) => (dict_library_elems(k, v), "__dict_new", "__dict_put"),
            _ => (vec![Type::Any, Type::Any], "__dict_new", "__dict_put"),
        },
        MirExprKind::List(_) | MirExprKind::Set(_) => match ty {
            Some(Type::Set(t)) => (vec![library_elem(t)], "__set_new", "__set_add"),
            Some(Type::List(t)) => (vec![library_elem(t)], "__list_new", "__list_append"),
            _ if matches!(expr.kind, MirExprKind::Set(_)) => (vec![Type::Any], "__set_new", "__set_add"),
            _ => (vec![Type::Any], "__list_new", "__list_append"),
        },
        _ => return None,
    };
    Some((instance_name(new, &args), instance_name(add, &args)))
}

/// Drop the runtime library's functions nothing reaches (from the
/// program, the library's classes and enums, or a backend's own calls),
/// and the program's generic functions as written that no call reaches
/// (its calls call their instances): the JIT compiles only what the
/// program can run.
///
/// The invariant: a function is dropped only when no `Name` in the
/// kept code names it and it is no backend's own (BACKEND_CALLED,
/// BACKEND_COMPANIONS of a reached function). A
/// function value — stored in a list, passed, returned — is a `Name`
/// where its address is taken, so it stays; a method called through the
/// runtime's table is prune_unreached_methods' to keep. A call a backend
/// makes by a name of its own must be in BACKEND_CALLED: a pruned one is
/// a build error ("the runtime library has no ..."), never a silent
/// change. Every example built and run by both backends (tools/sweep.sh)
/// checks it.
fn prune_unreached_library(m: &mut crate::mir::MirModule) {
    use crate::mir::MirStmtKind as K;
    use std::collections::HashSet;
    // the library's functions by name: its definitions and their
    // instances (`__list_get__int`; an instance's span is not the
    // library's)
    let defs: Vec<&str> = RUNTIME_LIBRARY
        .iter()
        .flat_map(|(_, src)| src.lines())
        .filter_map(|l| l.strip_prefix("def "))
        .map(|l| l.split(|c| c == '[' || c == '(').next().unwrap_or(""))
        .collect();
    let of = |name: &str, base: &str| name == base || name.strip_prefix(base).is_some_and(|r| r.starts_with("__"));
    let candidate = |s: &crate::mir::MirStmt| match &s.kind {
        K::FuncDef(f) if (defs.iter().any(|d| of(&f.name, d)) || f.name.starts_with("__fmt_type__") || f.name.starts_with("__clone_type__")) && !BACKEND_CALLED.iter().any(|b| of(&f.name, b)) => Some(f.name.clone()),
        // a generic function as written, or one with an `Iterable[T]`
        // parameter: its calls call its instances
        K::FuncDef(f) if (!f.type_params.is_empty() || takes_iterable(f)) && !f.is_export => Some(f.name.clone()),
        // a generic class as written: its uses use its instances
        K::ClassDef(c) if !c.def.type_params.is_empty() => Some(c.def.name.clone()),
        _ => None,
    };
    let mut reached: HashSet<String> = HashSet::new();
    let visit = |s: &crate::mir::MirStmt, reached: &mut HashSet<String>| {
        crate::mir_expr::each_stmt_expr(s, &mut |e| {
            if let crate::mir::MirExprKind::Name(n) = &e.kind {
                for (base, kept, same) in BACKEND_COMPANIONS {
                    // `__list_get__int`: `__list_box_at`, `__list_set__int`
                    if let Some(inst) = n.strip_prefix(base).filter(|r| r.starts_with("__")) {
                        reached.insert(if *same { format!("{}{}", kept, inst) } else { kept.to_string() });
                    }
                }
                reached.insert(n.clone());
            }
            if let Some((new, add)) = literal_instances(e) {
                reached.insert(new);
                reached.insert(add);
            }
        })
    };
    let mut pending: Vec<usize> = Vec::new();
    for (i, s) in m.stmts.iter().enumerate() {
        if candidate(s).is_some() {
            pending.push(i);
        } else {
            visit(s, &mut reached);
        }
    }
    let mut kept: HashSet<usize> = HashSet::new();
    loop {
        let before = kept.len();
        for &i in &pending {
            if !kept.contains(&i) && candidate(&m.stmts[i]).is_some_and(|n| reached.contains(&n)) {
                kept.insert(i);
                visit(&m.stmts[i], &mut reached);
            }
        }
        if kept.len() == before {
            break;
        }
    }
    let drop: HashSet<usize> = pending.into_iter().filter(|i| !kept.contains(i)).collect();
    let mut i = 0;
    m.stmts.retain(|_| {
        i += 1;
        !drop.contains(&(i - 1))
    });
}

/// Does a function take an `Iterable[T]` parameter (its checked
/// signature)?
fn takes_iterable(f: &crate::mir::MirFunc) -> bool {
    matches!(&f.sig, Some(crate::check::Type::Function(ps, _)) if ps.iter().any(|t| matches!(t, crate::check::Type::Class(n, _) if n == "Iterable")))
}

/// The C symbol of an `extern` function: its name without the module
/// an imported module's links under (`index.open`); the runtime library
/// declares C's functions as `__c_<name>` (a program's own names stay
/// free).
pub(crate) fn extern_symbol(name: &str) -> &str {
    let name = name.rsplit('.').next().unwrap_or(name);
    name.strip_prefix("__c_").unwrap_or(name)
}

/// The storage kind byte of a raw representation in a class field
/// (core.c, the kinds string: `i`, `f`, `o`, `c`).
pub(crate) fn kind_char(r: Repr) -> Option<u8> {
    match r {
        Repr::Int => Some(b'i'),
        Repr::Float => Some(b'f'),
        Repr::Bool => Some(b'o'),
        Repr::Char => Some(b'c'),
        Repr::Fix(k) if r.field_raw() => Some(k.storage() as u8),
        _ => None,
    }
}

/// The representation of a class field of storage kind `k` (core.c's
/// kinds): a raw scalar, else a box.
pub(crate) fn kind_repr(k: u8) -> Repr {
    match k {
        b'i' => Repr::Int,
        b'f' => Repr::Float,
        b'o' => Repr::Bool,
        b'c' => Repr::Char,
        k => match crate::num::ALL.iter().find(|n| n.storage() as u8 == k) {
            Some(&n) if Repr::Fix(n).field_raw() => Repr::Fix(n),
            _ => Repr::Boxed,
        },
    }
}

/// The runtime library's HIR (all of it: the REPL's session).
fn runtime_library() -> Result<crate::hir::HirModule, String> {
    runtime_library_files(&(0..RUNTIME_LIBRARY.len()).collect::<Vec<_>>())
}

/// The HIR of some of the runtime library's files.
fn runtime_library_files(files: &[usize]) -> Result<crate::hir::HirModule, String> {
    runtime_library_files_for(files, &std::collections::HashSet::new(), None)
}

/// The module-level names a program defines itself (functions, classes,
/// enums and their variants, traits, bindings, extern functions): a
/// stdlib module defining one of them links it under its qualified name.
fn program_names(hir: &crate::hir::HirModule) -> std::collections::HashSet<String> {
    use crate::hir::HirStmtKind as K;
    let mut out = std::collections::HashSet::new();
    for s in &hir.stmts {
        match &s.kind {
            K::FuncDef(f) => {
                out.insert(f.name.clone());
            }
            K::ClassDef(c) => {
                out.insert(c.name.clone());
            }
            K::EnumDef(e) => {
                out.insert(e.name.clone());
                for v in &e.variants {
                    out.insert(v.name.clone());
                }
            }
            K::TraitDef(t) => {
                out.insert(t.name.clone());
            }
            K::Binding { name, .. } => {
                out.insert(name.clone());
            }
            K::Extern { fns, .. } => {
                for f in fns {
                    out.insert(f.name.clone());
                }
            }
            _ => {}
        }
    }
    out
}

/// The runtime library's files, lowered. A stdlib module's module-level
/// name that the program also defines (`own`) links under its qualified
/// name, `std.<module>.<name>`, in every stdlib file: the library's
/// uses reach the library's definition, the program's reach its own
/// (the rule `modules::link` applies between user modules). `tls_client`: the
/// target's, whose functions tls.pat calls instead of its own.
fn runtime_library_files_for(files: &[usize], own: &std::collections::HashSet<String>, tls_client: Option<&TlsClient>) -> Result<crate::hir::HirModule, String> {
    use std::collections::{HashMap, HashSet};
    let core = runtime_core();
    let mut parsed = Vec::new();
    for &i in files {
        let (name, src) = RUNTIME_LIBRARY[i];
        let err = |what: &str, m: String| format!("{}: {}: {}", name, what, m);
        let tokens = crate::lexer::lex_file(src, library_file_id(i)).map_err(|e| err("lex", e.message))?;
        let mut module = crate::parser::parse(tokens).map_err(|e| err("parse", e.message))?;
        if let Some(c) = tls_client.filter(|_| i == std_module("tls")) {
            let replaced = |name: &str| c.functions.iter().any(|(theirs, _)| *theirs == name);
            module.stmts.retain_mut(|s| match &mut s.kind {
                crate::ast::StmtKind::FuncDef(f) => !replaced(&f.name),
                crate::ast::StmtKind::Extern { fns, .. } => {
                    fns.retain(|f| !replaced(&f.name));
                    true
                }
                _ => true,
            });
        }
        parsed.push((i, module));
    }
    // the colliding names, renamed across all the stdlib files
    let mut renames: HashMap<String, String> = HashMap::new();
    let mut exports: HashMap<String, HashSet<String>> = HashMap::new();
    for (i, module) in &parsed {
        if *i < core {
            continue;
        }
        let key = std_key(*i);
        let ex = crate::modules::exports_of(module);
        for n in &ex {
            if n != "main" && own.contains(n) {
                renames.insert(n.clone(), format!("{}.{}", key, n));
            }
        }
        exports.insert(key, ex);
    }
    let mut out = crate::hir::HirModule::default();
    for (i, module) in &parsed {
        let name = RUNTIME_LIBRARY[*i].0;
        let err = |what: &str, m: String| format!("{}: {}: {}", name, what, m);
        let tls_client = tls_client.filter(|_| *i == std_module("tls"));
        if *i < core || (renames.is_empty() && tls_client.is_none()) {
            out.stmts.extend(crate::hir::lower(module).map_err(|e| err("lower", e.message))?.stmts);
            continue;
        }
        let key = std_key(*i);
        let mut linked: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut names = renames.clone();
        names.extend(tls_client.iter().flat_map(|c| c.functions).map(|(theirs, its)| (theirs.to_string(), its.to_string())));
        linked.insert(key.clone(), names);
        let mut globals = HashSet::new();
        let mut variants = HashSet::new();
        for s in &module.stmts {
            match &s.kind {
                crate::ast::StmtKind::Binding { target, .. } => {
                    if let crate::ast::ExprKind::Name(n) = &target.kind {
                        globals.insert(renames.get(n).cloned().unwrap_or_else(|| n.clone()));
                    }
                }
                crate::ast::StmtKind::EnumDef(e) => {
                    for v in &e.variants {
                        variants.insert(renames.get(&v.name).cloned().unwrap_or_else(|| v.name.clone()));
                    }
                }
                _ => {}
            }
        }
        let empty: HashMap<String, HashSet<String>> = HashMap::new();
        let imports: HashMap<String, String> = HashMap::new();
        let ctx = crate::hir::ImportContext {
            exports: &exports,
            public_exports: &exports,
            private_names: &empty,
            module_key: key,
            imports: &imports,
            linked: &linked,
            globals: &globals,
            variants: &variants,
            aliases: &HashMap::new(),
        };
        out.stmts.extend(crate::hir::lower_with_imports(module, &ctx).map_err(|e| err("lower", e.message))?.stmts);
    }
    Ok(out)
}

/// A stdlib file's module key (`std.plot` for runtime/std/plot.pat).
pub(crate) fn std_key(i: usize) -> String {
    let path = RUNTIME_LIBRARY[i].0;
    let stem = path.rsplit('/').next().unwrap_or(path).trim_end_matches(".pat");
    format!("std.{}", stem)
}

/// A program with the runtime library prepended.
pub fn with_runtime_library(hir: &crate::hir::HirModule) -> Result<crate::hir::HirModule, String> {
    with_runtime_library_for(hir, &BuildOptions::default())
}

/// The same, for the target of `opts`.
fn with_runtime_library_for(hir: &crate::hir::HirModule, opts: &BuildOptions) -> Result<crate::hir::HirModule, String> {
    let tls_client = opts.freestanding.as_ref().and_then(Freestanding::tls_client);
    let files = library_files_with(hir, tls_client);
    // the library's statements precede the program's: a std module's
    // top-level bindings are bound before the program's top level runs
    // (spec/modules.md, Imports)
    let mut out = runtime_library_files_for(&files, &program_names(hir), tls_client)?;
    // the formatters call fmt.pat's: a program that formats nothing has
    // neither
    out.stmts.extend(type_formatters(hir, files.contains(&std_module("fmt")))?.stmts);
    out.stmts.extend(hir.stmts.iter().cloned());
    out.doc = hir.doc.clone();
    // a bare name in a pattern naming a std module's unit variant
    // (`case JsonNull:`) is that variant, not a binding
    let known = crate::hir::variant_names(&out);
    crate::hir::resolve_patterns(&mut out, &known);
    Ok(out)
}

/// The pure-pat std modules (written in pat without compiled-mode
/// intrinsics, e.g. std.dataframe): the interpreter, which has native
/// builtins for the intrinsic-based modules (std.csv, std.array, ...),
/// takes these from the library.
pub const PAT_STD_MODULES: &[&str] = &["builtins", "names", "crypto", "stats", "datetime", "dataframe", "plot", "json", "process", "bgzf", "csvreader", "random", "hash", "floatfmt", "math", "yaml", "toml", "table", "parquet", "future", "tls", "http", "fspath", "gzmem", "zip"];

/// A program with the std modules of `stems` it names prepended (see
/// PAT_STD_MODULES).
pub fn with_pat_std_modules(hir: &crate::hir::HirModule, stems: &[&str]) -> Result<crate::hir::HirModule, String> {
    let words = named_words(hir);
    let mut out = hir.clone();
    // the named modules, with the listed modules they call (in the
    // listed order: a module's constants precede its callers' uses)
    let mut want: Vec<usize> = Vec::new();
    let mut todo: Vec<usize> = stems.iter().map(|s| std_module(s)).filter(|&i| module_decl(RUNTIME_LIBRARY[i].1).0.iter().any(|n| words.contains(*n))).collect();
    while let Some(i) = todo.pop() {
        if !want.contains(&i) {
            want.push(i);
            for m in module_decl(RUNTIME_LIBRARY[i].1).1 {
                if stems.contains(&m) {
                    todo.push(std_module(m));
                }
            }
        }
    }
    let files: Vec<usize> = stems.iter().map(|s| std_module(s)).filter(|i| want.contains(i)).collect();
    // before the program's statements (with_runtime_library)
    let lib = runtime_library_files_for(&files, &program_names(hir), None)?.stmts;
    out.stmts.splice(0..0, lib);
    // a std module's unit variant in a pattern (`case JsonNull:`)
    let known = crate::hir::variant_names(&out);
    crate::hir::resolve_patterns(&mut out, &known);
    Ok(out)
}

/// The std modules the interpreter has no implementation of, by stem: a
/// program that names one gets its declarations, each function's and
/// method's body that reaches the compiled runtime (a `__` name: an
/// intrinsic, an `extern "C"` function) replaced by the interpreter's
/// error (with_interp_std_modules).
pub const INTERP_ABSENT_STD_MODULES: &[&str] = &["gpu"];

/// A program for the interpreter: the std modules it runs prepended
/// (PAT_STD_MODULES), and the declarations of those it has none of
/// (INTERP_ABSENT_STD_MODULES), so that a program naming std.gpu loads
/// and checks, and fails only where it calls such a function: one that
/// declares `throws GpuError` raises it, any other panics, both saying
/// that the interpreter has no std.gpu (spec/stdlib.md, std.gpu).
pub fn with_interp_std_modules(hir: &crate::hir::HirModule) -> Result<crate::hir::HirModule, String> {
    use crate::hir::{HirExpr, HirExprKind as E, HirStmt, HirStmtKind as K};
    let mut out = with_pat_std_modules(hir, PAT_STD_MODULES)?;
    let words = named_words(hir);
    let files: Vec<usize> = INTERP_ABSENT_STD_MODULES
        .iter()
        .map(|s| std_module(s))
        .filter(|&i| module_decl(RUNTIME_LIBRARY[i].1).0.iter().any(|n| words.contains(*n)))
        .collect();
    if files.is_empty() {
        return Ok(out);
    }
    let compiled_only = |n: &str| n.rsplit('.').next().is_some_and(|b| b.starts_with("__"));
    let stub = |name: &str, throws: &[crate::ast::TypeExpr], body: &mut Vec<HirStmt>, span: crate::lexer::Span| {
        if !crate::hir::stmts_name_where(body, &compiled_only) {
            return;
        }
        let span = body.first().map_or(span, |s| s.span);
        let text = HirExpr { kind: E::Str(format!("the interpreter has no std.gpu: `{}` runs compiled (`pat run`, `pat test`, `patc`)", name)), span };
        let kind = if throws.iter().any(|t| matches!(t, crate::ast::TypeExpr::Name(n) if n == "GpuError")) {
            let func = HirExpr { kind: E::Name("GpuError".to_string()), span };
            K::Raise { value: HirExpr { kind: E::Call { func: Box::new(func), args: vec![text], keywords: vec![] }, span } }
        } else {
            K::Panic { msg: Some(text) }
        };
        *body = vec![HirStmt { kind, span }];
    };
    let methods = |owner: &str, ms: &mut Vec<HirStmt>| {
        for m in ms {
            let span = m.span;
            match &mut m.kind {
                K::FuncDef(f) => stub(&format!("{}.{}", owner, f.name), &f.throws.clone(), &mut f.body, span),
                K::OperatorDef { op, throws, body, .. } => stub(&format!("{} {}", owner, op.symbol()), &throws.clone(), body, span),
                _ => {}
            }
        }
    };
    let mut absent = Vec::new();
    for mut s in runtime_library_files_for(&files, &program_names(hir), None)?.stmts {
        let span = s.span;
        match &mut s.kind {
            K::Extern { .. } => continue,
            // a kernel (and a kernel function) becomes WGSL: its body stays
            K::FuncDef(f) if f.decorators.iter().any(|d| d.name == "kernel") => {}
            K::FuncDef(f) => stub(&f.name.clone(), &f.throws.clone(), &mut f.body, span),
            K::ClassDef(c) => methods(&c.name.clone(), &mut c.methods),
            K::EnumDef(e) => methods(&e.name.clone(), &mut e.methods),
            _ => {}
        }
        absent.push(s);
    }
    // before the program's statements (with_runtime_library)
    out.stmts.splice(0..0, absent);
    let known = crate::hir::variant_names(&out);
    crate::hir::resolve_patterns(&mut out, &known);
    Ok(out)
}

/// The formatter of a program's class or enum without `Display` (the
/// name of its function, `__fmt_class__Vec2`).
pub(crate) fn type_formatter_name(name: &str) -> String {
    let kind = "__fmt_type__";
    format!("{}{}", kind, symbol(name))
}

/// The deep copy of a program's class or enum without a `clone` method
/// (the name of its function, `__clone_type__Vec2`).
pub(crate) fn type_clone_name(name: &str) -> String {
    let kind = "__clone_type__";
    format!("{}{}", kind, symbol(name))
}

/// The formatters of the program's classes and enums without `Display`,
/// as the runtime's display writes them (`Vec2(x = 1.0, y = 2.0)`,
/// `Circle(1.0)`, `Empty`; a generic class without its type arguments):
/// Pat functions compiled with the program, each field or payload
/// formatted at its type. A name linked with its module (`geo.Vec2`) is
/// left to the runtime's display. Without `formats` (fmt.pat is not
/// compiled with the program), only the deep copies.
fn type_formatters(hir: &crate::hir::HirModule, formats: bool) -> Result<crate::hir::HirModule, String> {
    use crate::hir::HirStmtKind as K;
    let has_display = |methods: &[crate::hir::HirStmt]| {
        methods.iter().any(|m| matches!(&m.kind, K::FuncDef(f) if f.name == "fmt" && crate::ast::decorator_trait(&f.decorators).as_deref() == Some("Display")))
    };
    let params = |tps: &[crate::ast::TypeParam]| {
        if tps.is_empty() {
            return (String::new(), String::new());
        }
        // a value parameter (`R: int`) is a type parameter here: the
        // functions are instanced at the class's arguments, values or types
        let value_param = |p: &crate::ast::TypeParam| p.bounds.iter().any(|b| matches!(crate::fmt::type_source(b).as_str(), "int" | "bool" | "char"));
        let decl = tps
            .iter()
            .map(|p| if p.bounds.is_empty() || value_param(p) { p.name.clone() } else { format!("{}: {}", p.name, p.bounds.iter().map(crate::fmt::type_source).collect::<Vec<_>>().join(" + ")) })
            .collect::<Vec<_>>()
            .join(", ");
        let args = tps.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ");
        (format!("[{}]", decl), format!("[{}]", args))
    };
    // an enum's variants are matched by their linked names (unqualified
    // unless two modules define one: then neither is generated)
    let plain_variants = |e: &crate::hir::HirEnum| !e.name.contains('.') && e.variants.iter().all(|v| !v.name.contains('.'));
    // a class linked under its module's name (`modules.geometry.Vec2`)
    // shows its own (`Vec2`)
    let shown = |n: &str| n.rsplit('.').next().unwrap_or(n).to_string();
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut src = String::from("\"\"\"The program's types, formatted and copied.\"\"\"\n");
    for stmt in hir.stmts.iter().filter(|_| formats) {
        let (name, tps, body) = match &stmt.kind {
            K::ClassDef(c) if !has_display(&c.methods) && !crate::check::is_c_layout(c) => {
                let mut lines = Vec::new();
                for (i, f) in c.fields.iter().enumerate() {
                    let sep = if i == 0 { "" } else { ", " };
                    lines.push(format!("        __fmt_str(b, {})", quoted(&format!("{}{} = ", sep, f.name))));
                    lines.push(format!("        __fmt_value(b, v.{})", f.name));
                }
                let mut body = vec![format!("        __fmt_str(b, {})", quoted(&format!("{}(", shown(&c.name))))];
                body.extend(lines);
                body.push("        __fmt_str(b, \")\")".to_string());
                (&c.name, &c.type_params, body)
            }
            K::EnumDef(e) if !has_display(&e.methods) && plain_variants(e) && !e.variants.is_empty() => {
                let mut body = vec!["        match v:".to_string()];
                for var in &e.variants {
                    if var.payload.is_empty() {
                        body.push(format!("            case {}:", var.name));
                        body.push(format!("                __fmt_str(b, {})", quoted(&var.name)));
                    } else {
                        let names: Vec<String> = (0..var.payload.len()).map(|i| format!("p{}", i)).collect();
                        body.push(format!("            case {}({}):", var.name, names.join(", ")));
                        body.push(format!("                __fmt_str(b, {})", quoted(&format!("{}(", var.name))));
                        for (i, n) in names.iter().enumerate() {
                            if i > 0 {
                                body.push("                __fmt_str(b, \", \")".to_string());
                            }
                            body.push(format!("                __fmt_value(b, {})", n));
                        }
                        body.push("                __fmt_str(b, \")\")".to_string());
                    }
                }
                (&e.name, &e.type_params, body)
            }
            _ => continue,
        };
        let (decl, args) = params(tps);
        src.push_str(&format!(
            "\ndef {}{}(b: ptr[int], v: {}{}):\n    \"\"\"A value, written.\n\n    b: the buffer.\n    v: the value.\n    \"\"\"\n    unsafe:\n{}\n",
            type_formatter_name(name),
            decl,
            name,
            args,
            body.join("\n")
        ));
    }
    // the deep copies: each field or payload copied at its type
    let has_clone = |methods: &[crate::hir::HirStmt]| methods.iter().any(|m| matches!(&m.kind, K::FuncDef(f) if f.name == "clone"));
    for stmt in &hir.stmts {
        let (name, tps, body) = match &stmt.kind {
            K::ClassDef(c) if !has_clone(&c.methods) && !crate::check::is_c_layout(c) && !c.name.contains('.') => {
                let fields: Vec<String> = c.fields.iter().map(|f| format!("__clone(v.{})", f.name)).collect();
                (&c.name, &c.type_params, vec![format!("    return {}({})", c.name, fields.join(", "))])
            }
            K::EnumDef(e) if !has_clone(&e.methods) && plain_variants(e) && !e.variants.is_empty() => {
                let mut body = vec!["    match v:".to_string()];
                for var in &e.variants {
                    if var.payload.is_empty() {
                        body.push(format!("        case {}:", var.name));
                        body.push(format!("            return {}", var.name));
                    } else {
                        let names: Vec<String> = (0..var.payload.len()).map(|i| format!("p{}", i)).collect();
                        let copies: Vec<String> = names.iter().map(|n| format!("__clone({})", n)).collect();
                        body.push(format!("        case {}({}):", var.name, names.join(", ")));
                        body.push(format!("            return {}({})", var.name, copies.join(", ")));
                    }
                }
                (&e.name, &e.type_params, body)
            }
            _ => continue,
        };
        let (decl, args) = params(tps);
        src.push_str(&format!(
            "\ndef {}{}(v: {}{}) -> {}{}:\n    \"\"\"A deep copy.\n\n    v: the value.\n    returns: the copy.\n    \"\"\"\n{}\n",
            type_clone_name(name),
            decl,
            name,
            args,
            name,
            args,
            body.join("\n")
        ));
    }
    // the deep copies of tuples wider than runtime/core/value.pat's: as
    // wide as the program's tuple expressions and `zip` calls
    let mut widest = 0;
    crate::hir::stmts_expr_where(&hir.stmts, &mut |e| {
        match &e.kind {
            crate::hir::HirExprKind::Tuple(xs) => widest = widest.max(xs.len()),
            crate::hir::HirExprKind::Call { func, args, .. } if matches!(&func.kind, crate::hir::HirExprKind::Name(n) if n == "zip") => widest = widest.max(args.len()),
            _ => {}
        }
        false
    });
    for n in 9..=widest {
        let tps: Vec<String> = (0..n).map(|i| format!("T{}", i)).collect();
        let copies: Vec<String> = (0..n).map(|i| format!("__clone(t[{}])", i)).collect();
        src.push_str(&format!(
            "\ndef {}[{}](t: ({})) -> ({}):\n    \"\"\"A deep copy.\n\n    t: the tuple.\n    returns: its fields' copies.\n    \"\"\"\n    return ({})\n",
            crate::mir::tuple_clone_name(n),
            tps.join(", "),
            tps.join(", "),
            tps.join(", "),
            copies.join(", ")
        ));
    }
    let tokens = crate::lexer::lex_file(&src, library_file_id(RUNTIME_LIBRARY.len())).map_err(|e| format!("type formatters: lex: {}", e.message))?;
    let module = crate::parser::parse(tokens).map_err(|e| format!("type formatters: parse: {}", e.message))?;
    let mut out = crate::hir::lower(&module).map_err(|e| format!("type formatters: lower: {}", e.message))?;
    // `case Empty:` names the program's variant
    crate::hir::resolve_patterns(&mut out, &crate::hir::variant_names(hir));
    Ok(out)
}

fn hir_to_mir(hir: &crate::hir::HirModule) -> Result<Lowered, String> {
    let hir = &with_runtime_library(hir)?;
    hir_to_mir_prepared(hir)
}

/// Check and lower a program that already has the runtime library.
pub fn hir_to_mir_prepared(hir: &crate::hir::HirModule) -> Result<Lowered, String> {
    let t0 = std::time::Instant::now();
    let types = crate::check::check_typed(hir).map_err(|e| match library_file_name(e.span.file) {
        Some(f) => format!("{}:{}:{}: {}", f, e.span.line, e.span.col, e.message),
        None => format!("{}:{}: {}", e.span.line, e.span.col, e.message),
    })?;
    crate::phase_time("check", t0);
    hir_to_mir_checked(hir, &types)
}

/// Lower a checked program (`types`: its `check_typed`) that has the
/// runtime library.
pub fn hir_to_mir_checked(hir: &crate::hir::HirModule, types: &crate::check::ExprTypes) -> Result<Lowered, String> {
    let t0 = std::time::Instant::now();
    let mir = crate::mir::lower_typed(hir, Some(types)).map_err(|e| match e.at {
        Some(s) => format!("{}:{}: {}", s.line, s.col, e.message),
        None => format!("MIR lowering unsupported: {}", e.message),
    })?;
    crate::phase_time("mir", t0);
    let t0 = std::time::Instant::now();
    let mut mir = mir;
    let lowered = mir.stmts.len();
    // a method pruned drops the names its body reached, which can
    // free functions and classes, whose bodies held attribute names
    loop {
        let before = mir.stmts.len();
        let methods = prune_unreached_methods(&mut mir);
        prune_library_modules(&mut mir);
        prune_unreached_library(&mut mir);
        if mir.stmts.len() == before && methods == 0 {
            break;
        }
    }
    crate::phase_time(&format!("prune ({} of {} statements kept)", mir.stmts.len(), lowered), t0);
    Ok(Lowered { mir })
}

/// The checks that need the lowered program: its `@no_alloc` and
/// `@no_panic` functions keep their promise (src/lir/effects.rs). `hir`:
/// the checked program with the whole runtime library, whatever runs it.
/// The builds make this check themselves.
pub fn check_promises(hir: &crate::hir::HirModule, types: Option<&crate::check::ExprTypes>) -> Result<(), crate::check::TypeError> {
    if !has_promises(hir) {
        return Ok(());
    }
    let error = |message| crate::check::TypeError { message, span: Default::default() };
    let own;
    let types = match types {
        Some(t) => t,
        None => {
            own = crate::check::check_typed(hir)?;
            &own
        }
    };
    let lowered = hir_to_mir_checked(hir, types).map_err(error)?;
    crate::lir::lower::check_promises(&lowered.mir).map_err(|r| crate::check::TypeError { message: r.message, span: r.span })
}

/// The LIR of a program with its library, as `check_promises` reads it, and
/// the C functions the program declares (for the tests).
pub fn judged_lir(hir: &crate::hir::HirModule) -> Result<(crate::lir::Module, std::collections::HashSet<String>), String> {
    let types = crate::check::check_typed(hir).map_err(|e| format!("{}:{}: {}", e.span.line, e.span.col, e.message))?;
    crate::lir::lower::judged(&hir_to_mir_checked(hir, &types)?.mir)
}

/// Whether a function of the program is marked `@no_alloc` or `@no_panic`.
pub fn has_promises(hir: &crate::hir::HirModule) -> bool {
    crate::check::decorators::has_promise(&hir.stmts)
}

/// Check a program that has the whole runtime library, as every command
/// does that does not build it.
pub fn check_program(hir: &crate::hir::HirModule) -> Result<(), crate::check::TypeError> {
    crate::check::check(hir)?;
    check_promises(hir, None)
}

/// The pipeline from an entry FILE: the module loader resolves the
/// program's `import`s (spec/modules.md) and links them into one HIR.
fn lower_path_to_mir(entry: &Path, opts: &BuildOptions) -> Result<Lowered, String> {
    let t0 = std::time::Instant::now();
    let mut program = crate::modules::load_program_auto(entry, &|_| None).map_err(|e| e.to_string())?;
    if opts.platform {
        match opts.freestanding {
            Some(t) if !t.sections.is_empty() => platform::name_functions(&mut program)?,
            _ => return Err(format!("{} is for a target whose system has a platform module: --target {}", PLATFORM_FLAG, FREESTANDING.iter().filter(|t| !t.sections.is_empty()).map(|t| t.name).collect::<Vec<_>>().join(", "))),
        }
    }
    crate::phase_time("load and parse", t0);
    #[cfg(windows)]
    if let Some(e) = crate::interp::win::refused_import(&program, false).filter(|_| opts.for_windows()) {
        return Err(e);
    }
    let t0 = std::time::Instant::now();
    let hir = crate::modules::link(&program).map_err(|e| e.to_string())?;
    let hir = &with_runtime_library_for(&hir, opts)?;
    crate::phase_time("link and library", t0);
    // an error of the entry at its line (the caller names the entry), of
    // another module or of the library at its file and line
    let t0 = std::time::Instant::now();
    let types = crate::check::check_typed(hir).map_err(|e| {
        let file = library_file_name(e.span.file).or_else(|| program.modules.get(e.span.file).filter(|m| !m.key.is_empty()).map(|m| m.path.to_string_lossy().to_string()));
        match file {
            Some(f) => format!("{}:{}:{}: {}", f, e.span.line, e.span.col, e.message),
            None => format!("{}:{}: {}", e.span.line, e.span.col, e.message),
        }
    })?;
    crate::phase_time("check", t0);
    hir_to_mir_checked(hir, &types)
}

/// Compile an entry file (with its imports) — Cranelift backend.
pub fn compile_path_with(entry: &Path, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    let mir = lower_path_to_mir(entry, opts)?;
    compile_mir_with(&mir, out, opts)
}

/// Compile an entry file (with its imports) — LLVM backend.
pub fn compile_release_path_with(entry: &Path, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    let mir = lower_path_to_mir(entry, opts)?;
    compile_release_mir_with(&mir, out, opts)
}

/// A build error of the program `entry` as the checker reports one,
/// `FILE:LINE:COL: error: message`: an error at a line of the entry
/// (`12:5: message`) or of another file (`FILE:12:5: message`) at its
/// file, line and column; one at no line as `ENTRY: error: message`; a
/// report already formed (a module that does not load) as it is.
pub fn build_error_report(entry: &str, e: &str) -> String {
    if e.contains(": error: ") {
        return e.to_string();
    }
    if let Some((pos, msg)) = e.split_once(": ") {
        let mut parts = pos.rsplitn(3, ':');
        let (col, line, file) = (parts.next(), parts.next(), parts.next());
        if let (Some(col), Some(line)) = (col, line) {
            if col.parse::<usize>().is_ok() && line.parse::<usize>().is_ok() {
                return format!("{}:{}:{}: error: {}", file.unwrap_or(entry), line, col, msg);
            }
        }
    }
    format!("{}: error: {}", entry, e)
}

/// The builtin type names usable as values (`type(x) == int`): the
/// interpreter's prelude type descriptors plus the builtin enums.
/// The unused second operand of a unary operator impl (`-`/`~` with
/// `self` alone): the runtime calls every operator impl with two.
/// An operator impl as a function: `Type__operator_<Trait>_<Op>`, its
/// parameters (a unary operator's padded with an unused operand: the
/// runtime calls every impl with two), and its trait.
pub(crate) fn operator_func(type_name: &str, s: &crate::mir::MirStmt) -> Option<(crate::mir::MirFunc, String, String)> {
    let crate::mir::MirStmtKind::OperatorDef { op, params, ret, throws, body, decorators, .. } = &s.kind else { return None };
    let trait_name = crate::ast::decorator_trait(decorators)?;
    let name = format!("{}__operator_{}_{:?}", type_name, trait_name, op);
    let mut params = params.clone();
    if params.len() == 1 {
        params.push(unused_operand());
    }
    let f = crate::mir::MirFunc {
        name,
        type_params: vec![],
        params,
        ret: ret.clone(),
        throws: throws.clone(),
        doc: None,
        body: body.clone(),
        is_async: false,
        is_export: false,
        decorators: decorators.iter().filter(|d| crate::check::decorators::is_promise(d)).cloned().collect(),
        sig: None,
    };
    Some((f, trait_name, op.symbol().to_string()))
}

/// The direct-call key of an operator impl: its symbol, a unary one's
/// marked (`-x` and `a - b` are two impls).
pub(crate) fn operator_key(f: &crate::mir::MirFunc, symbol: &str) -> String {
    let unary = matches!(f.params.last().map(|p| &p.kind), Some(crate::ast::ParamKind::Normal { name, .. }) if name == "__unused_operand");
    if unary {
        format!("unary {}", symbol)
    } else {
        symbol.to_string()
    }
}

pub(crate) fn unused_operand() -> crate::ast::Param {
    crate::ast::Param {
        kind: crate::ast::ParamKind::Normal {
            name: "__unused_operand".to_string(),
            ty: Some(crate::ast::TypeExpr::Name("any".to_string())),
            default: None,
        },
    }
}

pub(crate) fn is_builtin_type_name(name: &str) -> bool {
    matches!(
        name,
        "int" | "float" | "bool" | "str" | "char" | "list" | "dict" | "set" | "tuple"
            | "Option" | "Result" | "type" | "fn" | "task" | "future" | "Arc" | "Rc" | "Mutex"
            | "RwLock"
    )
}

/// Copy a file's bytes, the permissions left to the system: a Windows
/// folder seen from WSL2 refuses to have them set, as `std::fs::copy` does.
fn copy_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::write(to, std::fs::read(from)?)
}

/// Compile a file of the runtime. zlib's header is the one it needs beside
/// the C library's: when the system has none, the error says what to
/// install.
fn cc_runtime(args: &[String]) -> Result<(), String> {
    let mut c = cc_command();
    let name = c.get_program().to_string_lossy().to_string();
    let out = c.args(args).stdout(std::process::Stdio::inherit()).output().map_err(|e| cannot_run(&name, &e))?;
    let text = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() && header_not_found(&text, "zlib.h") {
        return Err(format!(
            "{} finds no `zlib.h`, the header of zlib, which a built program needs: install it (`apt install zlib1g-dev` on Debian and Ubuntu, `dnf install zlib-devel` on Fedora)",
            name
        ));
    }
    eprint!("{}", text);
    cc_status(out.status, &name, args)
}

/// Whether a C compiler's messages say that it did not find this header:
/// clang writes `'zlib.h' file not found`, gcc `fatal error: zlib.h: ` and
/// the system's words. A place in the header itself has its path before it.
fn header_not_found(messages: &str, header: &str) -> bool {
    messages.lines().any(|l| l.contains(&format!("'{}'", header)) || l.contains(&format!(" {}:", header)) || l.contains(&format!(" {} :", header)))
}

fn cc(args: &[&str]) -> Result<(), String> {
    let mut c = cc_command();
    let name = c.get_program().to_string_lossy().to_string();
    let _file = add_args(&mut c, args)?;
    let status = c.status().map_err(|e| cannot_run(&name, &e))?;
    cc_status(status, &name, args)
}

/// The error of a compiler that does not start; on Windows, where pat has
/// one of its own, with the place it was looked for.
fn cannot_run(name: &str, e: &std::io::Error) -> String {
    let own = if cfg!(windows) && name == "cc" {
        format!(" (pat's own C compiler is not in {}: install pat again from its archive, run tools/llvm_mingw.sh in the source tree, or set CC to the clang of an llvm-mingw)", windows_toolchain().display())
    } else {
        String::new()
    };
    format!("cannot run {}: {}{}", name, e, own)
}

/// The file of a command's arguments, removed with its directory once the
/// command has ended.
pub(crate) struct ArgsFile(Option<PathBuf>);

impl Drop for ArgsFile {
    fn drop(&mut self) {
        if let Some(dir) = &self.0 {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Give a compiler, linker or archiver its arguments: in a file (`@file`)
/// where they are longer than a command line of Windows, 32767 characters.
pub(crate) fn add_args<S: AsRef<str>>(c: &mut Command, args: &[S]) -> Result<ArgsFile, String> {
    let size: usize = args.iter().map(|a| a.as_ref().len() + 3).sum();
    if !cfg!(windows) || size < 30_000 {
        c.args(args.iter().map(|a| a.as_ref()));
        return Ok(ArgsFile(None));
    }
    let dir = crate::private_temp_dir("pat_args").ok_or("cannot make a temporary directory")?;
    let file = dir.join("args");
    let text: String = args.iter().map(|a| format!("\"{}\"\n", a.as_ref().replace('\\', "\\\\").replace('"', "\\\""))).collect();
    let kept = ArgsFile(Some(dir));
    std::fs::write(&file, text).map_err(|e| format!("cannot write {}: {}", file.display(), e))?;
    if Path::new(c.get_program()).file_stem().is_some_and(|n| n == "llvm-ar") {
        // (as clang reads the file: `\` before a character is an escape)
        c.arg("--rsp-quoting=posix");
    }
    c.arg(format!("@{}", file.display()));
    Ok(kept)
}

fn cc_status<S: AsRef<str>>(status: std::process::ExitStatus, name: &str, args: &[S]) -> Result<(), String> {
    if !status.success() {
        let how = match status.code() {
            Some(c) => format!("exit status {}", c),
            None => "killed by a signal".to_string(),
        };
        let args: Vec<&str> = args.iter().map(|a| a.as_ref()).collect();
        return Err(format!("{} failed ({}): {} {}", name, how, name, args.join(" ")));
    }
    Ok(())
}

/// Compile the C runtime to an object file.
/// How to build: an executable (the default) or a library (`--lib`: a
/// static `.a` when the output ends with `.a`, else a shared library),
/// and the extra libraries to link (`--link name` → `-lname`).
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub lib: bool,
    pub link: Vec<String>,
    /// `--pymodule`: a CPython extension module whose functions are the
    /// program's `export def`s (the output's stem is the module name)
    pub pymodule: bool,
    /// `--target wasm`: a wasm32-wasip1 module (LLVM backend)
    pub wasm: bool,
    /// `--web` (with `--target wasm`): link a browser-callable module —
    /// export the program's `export def`s plus `malloc`/`free`, and allow
    /// undefined symbols so `extern` functions become `env` imports
    pub web: bool,
    /// `--no-overflow-checks`: `int` arithmetic wraps at 64 bits in
    /// place of panicking on overflow (spec/types.md)
    pub no_overflow_checks: bool,
    /// extra C compiler/linker flags (pat.toml `[build] cflags = "..."`),
    /// applied like PAT_CFLAGS
    pub cflags: Vec<String>,
    /// linker arguments of the packages' native libraries (pat.toml
    /// `[native]`), after the program's own
    pub link_args: Vec<String>,
    /// `--target <triple>`: another system's executable (cross
    /// compilation); None builds for the host
    pub target: Option<CrossTarget>,
    /// `--target aarch64-none`: a static library or an object for a
    /// machine without an operating system, or for a program of edios
    /// (`aarch64-edios`; LLVM backend)
    pub freestanding: Option<Freestanding>,
    /// PLATFORM_FLAG: the file is the platform module of the target's
    /// system (platform.rs)
    pub platform: bool,
}

impl BuildOptions {
    /// The options of `--target name`: wasm, a target without an operating
    /// system (or edios), another system, or the host.
    pub fn set_target(&mut self, name: &str) -> Result<(), String> {
        self.wasm = matches!(name, "wasm" | "wasm32-wasip1");
        self.freestanding = freestanding_target(name);
        self.target = if self.wasm || self.freestanding.is_some() { None } else { resolve_target(name)? };
        Ok(())
    }

    /// Whether the build is a program or a library for Windows (which only
    /// Windows builds).
    pub fn for_windows(&self) -> bool {
        cfg!(windows) && self.target.is_none() && !self.llvm_only()
    }

    /// The file a build with the output `out` writes: on Windows a program
    /// whose name has no extension gets `.exe`, without which the system
    /// does not run it.
    pub fn output(&self, out: &Path) -> PathBuf {
        let program = self.for_windows() && !self.lib && !self.pymodule;
        if program && out.extension().is_none() { out.with_extension("exe") } else { out.to_path_buf() }
    }

    /// Whether the build goes through LLVM whatever `--release` says.
    pub fn llvm_only(&self) -> bool {
        self.wasm || self.freestanding.is_some()
    }

    /// What the build is for, as a message adds it to the output's name.
    pub fn target_note(&self, release: bool) -> String {
        match self.freestanding {
            Some(t) => format!(" ({})", t.name),
            None if self.wasm => " (wasm32-wasip1)".to_string(),
            None if release => " (release)".to_string(),
            None => String::new(),
        }
    }
}

/// The names `--target` takes, for messages.
pub fn target_names() -> String {
    let mut names = vec!["wasm"];
    names.extend(CROSS_TRIPLES.iter().map(|(s, _)| *s));
    names.extend(FREESTANDING.iter().map(|t| t.name));
    names.join(", ")
}

/// A cross-compilation target: the system the executable runs on, the
/// copy of its C library and headers it links against, the clang that
/// compiles for it (`-fuse-ld=lld` links).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossTarget {
    /// clang's triple (`x86_64-unknown-linux-gnu`)
    pub triple: String,
    /// the target's root: its `/usr/include`, `/usr/lib`, `/lib` and GCC
    /// runtime (tools/sysroot.sh copies them from a machine of that kind)
    pub sysroot: PathBuf,
    /// the clang driving the compiles and the link
    pub cc: PathBuf,
}

impl CrossTarget {
    /// Whether the target is Linux.
    pub fn is_linux(&self) -> bool {
        self.triple.contains("-linux")
    }

    /// Whether the target is FreeBSD.
    pub fn is_freebsd(&self) -> bool {
        self.triple.contains("-freebsd")
    }

    /// The Rust triple of the target (its packages' native crates).
    pub fn rust_triple(&self) -> String {
        self.triple.clone()
    }

    /// clang's triple for the target's C compiles, links and LLVM IR:
    /// for FreeBSD, the triple with the release of its sysroot
    /// (`x86_64-unknown-freebsd14.2`, read from `__FreeBSD_version` in
    /// its `sys/param.h`), which sets the ABI clang compiles for; the
    /// triple itself for the others.
    pub fn cc_triple(&self) -> String {
        if !self.is_freebsd() {
            return self.triple.clone();
        }
        let param = std::fs::read_to_string(self.sysroot.join("usr/include/sys/param.h")).unwrap_or_default();
        let version = param
            .lines()
            .filter_map(|l| l.trim().strip_prefix("#define"))
            .filter_map(|l| l.trim().strip_prefix("__FreeBSD_version"))
            .find_map(|v| v.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()));
        match version {
            // 1402000: 14.2
            Some(v) => format!("{}{}.{}", self.triple, v / 100000, v / 1000 % 100),
            None => self.triple.clone(),
        }
    }
}

/// The triples `--target` accepts, by their short names: Linux on x86-64
/// and on ARM64 (glibc), FreeBSD on x86-64.
const CROSS_TRIPLES: [(&str, &str); 3] = [
    ("x86_64-linux", "x86_64-unknown-linux-gnu"),
    ("aarch64-linux", "aarch64-unknown-linux-gnu"),
    ("x86_64-freebsd", "x86_64-unknown-freebsd"),
];

/// The target `--target name` names: None for the host itself (its own
/// triple, a plain build), else the target with its sysroot
/// (`$PAT_SYSROOT`, else `~/.pat/sysroots/<triple>`) and its clang
/// (`$PAT_CROSS_CC`, else Homebrew's LLVM clang, else `clang`).
pub fn resolve_target(name: &str) -> Result<Option<CrossTarget>, String> {
    let triple = CROSS_TRIPLES
        .iter()
        .find(|(short, full)| name == *short || name == *full || name == full.replace("-unknown", ""))
        .map(|(_, full)| full.to_string())
        .ok_or_else(|| {
            let names: Vec<String> = CROSS_TRIPLES.iter().map(|(s, f)| format!("{} ({})", s, f)).collect();
            let of = |bare: bool| FREESTANDING.iter().filter(|t| t.sections.is_empty() == bare).map(|t| t.name).collect::<Vec<_>>().join(", ");
            format!("unknown target '{}' (the targets: the host, by default, wasm, {}; without an operating system: {}; a program of edios: {})", name, names.join(", "), of(true), of(false))
        })?;
    let host = host_triple().unwrap_or_default();
    if host == triple || host.replace("-unknown", "") == triple.replace("-unknown", "") {
        return Ok(None);
    }
    let sysroot = match std::env::var("PAT_SYSROOT") {
        Ok(s) if !s.is_empty() => PathBuf::from(s),
        _ => {
            let home = std::env::var("HOME").unwrap_or_default();
            PathBuf::from(home).join(".pat/sysroots").join(&triple)
        }
    };
    if !sysroot.join("usr/include").is_dir() {
        let how = if triple.contains("-freebsd") {
            "extract one from a FreeBSD release with `tools/sysroot.sh --freebsd <release>`"
        } else {
            "copy one from a machine of that kind with `tools/sysroot.sh <ssh host>`"
        };
        return Err(format!("no sysroot for {} at {}: {} (or set PAT_SYSROOT)", triple, sysroot.display(), how));
    }
    let cc = match std::env::var("PAT_CROSS_CC") {
        Ok(c) if !c.is_empty() => PathBuf::from(c),
        _ => ["/opt/homebrew/opt/llvm/bin/clang", "/usr/local/opt/llvm/bin/clang"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("clang")),
    };
    Ok(Some(CrossTarget { triple, sysroot, cc }))
}

/// The settings of the build being compiled, which the backends read
/// wherever they need them: its target, its host C compiler, whether
/// `int` arithmetic is checked, its extra C flags.
///
/// They belong to the thread compiling the build (a thread-local set by
/// `enter_build` as each build starts), so two builds on two threads of
/// one process — the threaded test suite's, a language server's beside a
/// build — each read their own, never the other's. A build that hands
/// work to threads of its own gives each the settings (`build_ctx`, then
/// `install_build_ctx` in the thread).
#[derive(Clone, Debug)]
pub(crate) struct BuildCtx {
    /// BuildOptions::target (None: the host)
    target: Option<CrossTarget>,
    /// the host compiler when it is not `host_cc` (a release build's
    /// `ir_cc`)
    cc: Option<String>,
    /// not BuildOptions::no_overflow_checks
    overflow_checks: bool,
    /// BuildOptions::cflags (pat.toml `[build] cflags`)
    cflags: Vec<String>,
    /// a library is built (BuildOptions::lib, BuildOptions::pymodule):
    /// `pat_main` is the top-level statements alone, which the runtime
    /// runs at the first exported call
    pub(crate) library: bool,
    /// the target has no operating system (BuildOptions::freestanding):
    /// the boot code runs the initialization, whose last part is the
    /// top-level statements (`pat_top`); `pat_main` is `main` alone, and
    /// an exported function its body
    pub(crate) boot_code: bool,
    /// the largest size of a block of memory: half the addresses
    pub(crate) size_max: i64,
    /// the program's `@c_layout` classes, as its MIR was lowered
    layouts: Option<std::sync::Arc<crate::c_layout::CLayouts>>,
    /// the program has `@no_alloc` or `@no_panic` functions: a module's
    /// `ptr[T]` is a word of its data, as its scalars are, and a read of a
    /// variable that always has its value by then does not test it
    /// (`always_set`)
    pub(crate) promises: bool,
    /// the LIR is for the check of those (lir::effects), not for a backend
    judged: bool,
    /// the program is for Windows, which the host is
    windows: bool,
}

impl BuildCtx {
    /// A build for the host with the default options.
    const HOST: BuildCtx = BuildCtx { target: None, cc: None, overflow_checks: true, cflags: Vec::new(), library: false, boot_code: false, size_max: i64::MAX, layouts: None, promises: false, judged: false, windows: cfg!(windows) };

    /// The default build of the same program.
    pub(crate) fn default_build(&self) -> BuildCtx {
        BuildCtx { layouts: self.layouts.clone(), promises: true, judged: true, ..Self::HOST }
    }
}

thread_local! {
    static BUILD: std::cell::RefCell<BuildCtx> = const { std::cell::RefCell::new(BuildCtx::HOST) };
}

/// This thread's build settings.
pub(crate) fn build_ctx() -> BuildCtx {
    BUILD.with(|b| b.borrow().clone())
}

/// Give this thread a build's settings (a build's worker thread).
pub(crate) fn install_build_ctx(ctx: BuildCtx) {
    BUILD.with(|b| *b.borrow_mut() = ctx);
}

/// A build starts on this thread with `opts`' settings.
fn enter_build(opts: &BuildOptions) {
    install_build_ctx(BuildCtx { target: opts.target.clone(), cc: None, overflow_checks: !opts.no_overflow_checks, cflags: opts.cflags.clone(), library: opts.lib || opts.pymodule, boot_code: opts.freestanding.is_some(), size_max: if opts.wasm { i32::MAX as i64 } else { i64::MAX }, layouts: build_ctx().layouts, promises: false, judged: false, windows: opts.for_windows() });
}

/// Whether the program being lowered has `@no_alloc` or `@no_panic`
/// functions.
pub(crate) fn set_promises(on: bool) {
    BUILD.with(|b| b.borrow_mut().promises = on);
}

/// The `@c_layout` classes of the program this thread lowers.
pub(crate) fn set_c_layouts(layouts: &crate::c_layout::CLayouts) {
    let layouts = (!layouts.classes.is_empty()).then(|| std::sync::Arc::new(layouts.clone()));
    BUILD.with(|b| b.borrow_mut().layouts = layouts);
}

/// The size and the alignment of memory with C's layout (a `@c_layout`
/// class, an array field); None for any other type.
pub(crate) fn c_layout_size(t: &crate::check::Type) -> Option<(i64, i64)> {
    if !matches!(t, crate::check::Type::Class(..)) {
        return None;
    }
    BUILD.with(|b| b.borrow().layouts.as_ref().and_then(|l| l.size_align(t)))
}

/// The release build's host compiler (`ir_cc`'s choice).
fn set_build_cc(cc: String) {
    BUILD.with(|b| b.borrow_mut().cc = Some(cc));
}

pub(crate) fn cross_target() -> Option<CrossTarget> {
    BUILD.with(|b| b.borrow().target.clone())
}

/// Whether the build's target is Linux (the host's system without a
/// cross target).
fn target_is_linux() -> bool {
    match cross_target() {
        Some(t) => t.is_linux(),
        None => cfg!(target_os = "linux"),
    }
}

/// Whether the build's target is macOS.
fn target_is_macos() -> bool {
    match cross_target() {
        Some(t) => t.triple.contains("-apple-"),
        None => cfg!(target_os = "macos"),
    }
}

/// Whether the build's target is Windows.
fn target_is_windows() -> bool {
    BUILD.with(|b| b.borrow().windows)
}

/// The C functions a program calls, by the names they have on the build's
/// system (WINDOWS_NAMES, WINDOWS_LONG; the JIT finds the same by address).
pub(crate) fn name_for_system(m: &mut crate::lir::Module) {
    if target_is_windows() {
        m.rename_externs(|name| WINDOWS_NAMES.iter().chain(WINDOWS_LONG).find(|(n, _)| *n == name).map(|(_, at)| *at));
    }
}

/// The C compiler of the build: the host's (`host_cc`, or the compiler
/// of LLVM IR a release build chose, `ir_cc`), or the cross target's
/// clang with its triple and sysroot (lld links).
fn cc_command() -> Command {
    match cross_target() {
        Some(t) => {
            let mut c = Command::new(&t.cc);
            c.arg(format!("--target={}", t.cc_triple()));
            c.arg(format!("--sysroot={}", t.sysroot.display()));
            c.args(["-fuse-ld=lld", "-Wno-unused-command-line-argument"]);
            c
        }
        None => Command::new(BUILD.with(|b| b.borrow().cc.clone()).unwrap_or_else(host_cc)),
    }
}

/// The archiver of the build: the cross target's `llvm-ar` (beside its
/// clang, else on the PATH), `host_ar` otherwise. macOS's `ar`
/// leaves a target's ELF objects out of the archive it writes.
fn archiver() -> String {
    match cross_target() {
        Some(t) => {
            let beside = t.cc.with_file_name("llvm-ar");
            if beside.exists() {
                beside.to_string_lossy().to_string()
            } else {
                "llvm-ar".to_string()
            }
        }
        None => host_ar(),
    }
}

/// The host's C compiler: `$CC`, else on Windows the one in pat's own
/// folder (`windows_toolchain`), else `cc` (a project's C files are
/// compiled by the same, src/project.rs).
pub fn host_cc() -> String {
    let set = std::env::var("CC").ok().filter(|c| !c.trim().is_empty());
    set.or_else(|| own_tool("clang.exe")).unwrap_or_else(|| "cc".to_string())
}

/// The host's archiver: the one beside `host_cc`'s compiler on Windows,
/// else `ar`.
pub fn host_ar() -> String {
    let beside = PathBuf::from(host_cc()).with_file_name("llvm-ar.exe");
    if cfg!(windows) && beside.is_absolute() && beside.is_file() {
        return beside.to_string_lossy().to_string();
    }
    "ar".to_string()
}

/// The C compiler that pat has in its own folder on Windows
/// (tools/llvm_mingw.sh): `lib/llvm-mingw`, beside `lib/pat`; for a build
/// in the repository, `target/llvm-mingw`.
fn windows_toolchain() -> PathBuf {
    if home_is_source_tree() { cache_dir().join("llvm-mingw") } else { pat_home().with_file_name("llvm-mingw") }
}

/// A program of `windows_toolchain`, where there is one.
fn own_tool(name: &str) -> Option<String> {
    let path = cfg!(windows).then(|| windows_toolchain().join("bin").join(name))?;
    path.is_file().then(|| path.to_string_lossy().to_string())
}

/// The host compiler of a build that compiles LLVM IR (a native release
/// build, the wasm target): `host_cc` when it reads LLVM IR, else `clang`
/// on the PATH. gcc does not: it takes a `.ll` for a linker input and
/// writes no object. Neither reading it is an error saying clang is
/// needed.
pub(crate) fn ir_cc() -> Result<String, String> {
    let cc = host_cc();
    if reads_llvm_ir(&cc) {
        return Ok(cc);
    }
    if cc != "clang" && reads_llvm_ir("clang") {
        return Ok("clang".to_string());
    }
    Err(format!(
        "a release build compiles LLVM IR, which `{}` does not read{}: clang is needed (install it, or set CC to a clang)",
        cc,
        if cc == "clang" { "" } else { " and no `clang` on the PATH does" }
    ))
}

/// Whether the compiler `cc` compiles an LLVM IR file to an object
/// (probed once per compiler).
fn reads_llvm_ir(cc: &str) -> bool {
    static SEEN: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());
    if let Some((_, ok)) = SEEN.lock().unwrap().iter().find(|(c, _)| c == cc) {
        return *ok;
    }
    // probed in a directory of this process's own (a shared temp dir's
    // fixed name could be another user's link)
    let Some(dir) = crate::private_temp_dir("pat_ir_probe") else { return false };
    let (ll, o) = (dir.join("p.ll"), dir.join("p.o"));
    // gcc ends well and writes nothing: the object is the answer
    let ok = std::fs::write(&ll, "define i32 @pat_ir_probe() {\n  ret i32 0\n}\n").is_ok()
        && Command::new(cc).args(["-c", &ll.to_string_lossy(), "-o", &o.to_string_lossy()]).output().map(|r| r.status.success()).unwrap_or(false)
        && o.exists();
    let _ = std::fs::remove_dir_all(&dir);
    SEEN.lock().unwrap().push((cc.to_string(), ok));
    ok
}

/// Whether the build being compiled checks `int` arithmetic for
/// overflow (BuildOptions::no_overflow_checks).
pub(crate) fn overflow_checks() -> bool {
    BUILD.with(|b| b.borrow().overflow_checks)
}

/// What a build for Windows cannot make yet: a Python module, a program on
/// std.gpu or std.parquet (their imports are refused before:
/// `interp::win::refused_import`; std.dataframe reaches std.parquet without
/// one).
#[cfg_attr(not(windows), allow(unused_variables))]
fn check_windows(mir: &crate::mir::MirModule, opts: &BuildOptions) -> Result<(), String> {
    #[cfg(windows)]
    if opts.for_windows() {
        let what = match () {
            _ if opts.pymodule => "a Python module (`--pymodule`)",
            _ if mir_uses_gpu(mir) => "std.gpu",
            _ if mir_uses_parquet(mir) => "std.parquet",
            _ => return Ok(()),
        };
        return Err(crate::interp::win::unsupported_text(what));
    }
    Ok(())
}

/// What a cross build cannot make yet: a library, a Python module, a
/// program on std.gpu or std.parquet (their shims are built for the
/// host).
fn check_cross(mir: &crate::mir::MirModule, opts: &BuildOptions) -> Result<(), String> {
    let Some(t) = &opts.target else { return Ok(()) };
    if opts.lib || opts.pymodule {
        return Err(format!("the {} target builds a program: --lib and --pymodule do not apply", t.triple));
    }
    if mir_uses_gpu(mir) || mir_uses_parquet(mir) {
        return Err(format!("std.gpu and std.parquet do not cross-compile (to {}) yet: build on a machine of that kind", t.triple));
    }
    Ok(())
}

/// The C type, `PyArg_ParseTuple` format and converter of an FFI kind.
fn py_kind(k: crate::ast::FfiKind) -> (&'static str, &'static str, &'static str) {
    use crate::ast::FfiKind;
    match k {
        FfiKind::Int => ("long", "l", "PyLong_FromLong"),
        FfiKind::IntN { .. } => ("long", "l", "PyLong_FromLong"),
        FfiKind::Float => ("double", "d", "PyFloat_FromDouble"),
        FfiKind::Float32 => ("float", "f", "PyFloat_FromDouble"),
        FfiKind::Bool => ("int", "p", "PyBool_FromLong"),
        FfiKind::Str => ("const char *", "s", "PyUnicode_FromString"),
        FfiKind::Ptr { .. } => ("void *", "K", "PyLong_FromVoidPtr"),
        FfiKind::None => ("void", "", ""),
    }
}

/// Generate the CPython extension shim: one wrapper per `export def`
/// (arguments parsed by `PyArg_ParseTuple`, the C-ABI export called, the
/// result converted), a method table, and `PyInit_<module>`.
fn gen_pymodule_c(mir: &crate::mir::MirModule, module_name: &str) -> Result<String, String> {
    use crate::ast::{ffi_kind_of, FfiKind, ParamKind};
    use crate::mir::MirStmtKind;
    let mut out = String::new();
    out.push_str("#define PY_SSIZE_T_CLEAN\n#include <Python.h>\n#include <stdint.h>\n\n");
    out.push_str("void pat_ensure_init(void);\n\n");
    let mut table = String::new();
    let uses_arrays = mir.stmts.iter().any(|st| match &st.kind {
        MirStmtKind::FuncDef(f) if f.is_export => {
            crate::ast::export_array_of(&f.ret).is_some()
                || f.params.iter().any(|p| matches!(&p.kind, ParamKind::Normal { ty, .. } if crate::ast::export_array_of(ty).is_some()))
        }
        _ => false,
    });
    if uses_arrays {
        out.push_str(PYMODULE_NUMPY_C);
    }
    for stmt in &mir.stmts {
        let MirStmtKind::FuncDef(f) = &stmt.kind else { continue };
        if !f.is_export {
            continue;
        }
        let mut kinds = Vec::new();
        let mut nums = Vec::new();
        // an ndarray parameter: its storage kind, rank and type as written
        // (a `var` one is written: its buffer must be writable)
        let mut arrays: Vec<Option<(u8, i64, String, bool)>> = Vec::new();
        for p in &f.params {
            if let ParamKind::Normal { name, ty, .. } = &p.kind {
                if let Some((kind, rank)) = crate::ast::export_array_of(ty) {
                    kinds.push((name.clone(), FfiKind::Ptr { owned: false }));
                    nums.push(None);
                    let writes = matches!(ty, Some(crate::ast::TypeExpr::MutRef(_)));
                    arrays.push(Some((kind, rank, array_type_name(kind, rank), writes)));
                    continue;
                }
                let k = ffi_kind_of(ty).ok_or_else(|| format!("export `{}`: `{}` is not FFI-safe", f.name, name))?;
                kinds.push((name.clone(), k));
                nums.push(num_of_type_expr(ty).filter(|n| n.is_int()));
                arrays.push(None);
            }
        }
        let ret_array = crate::ast::export_array_of(&f.ret).is_some();
        let ret = if ret_array {
            FfiKind::Ptr { owned: true }
        } else {
            ffi_kind_of(&f.ret).ok_or_else(|| format!("export `{}`: the return type is not FFI-safe", f.name))?
        };
        let ret_num = num_of_type_expr(&f.ret).filter(|n| n.is_int());
        // the name as written (a name a builtin or std has links as
        // `__entry__.name`; its C symbol is the plain one)
        let cname = export_symbol(&f.name);
        // the C prototype of the export (a fixed-width integer at its C type)
        let c_type = |k: FfiKind, n: Option<crate::num::Num>| match n {
            Some(n) => format!("{}int{}_t", if n.is_signed() { "" } else { "u" }, n.bits()),
            None => py_kind(k).0.to_string(),
        };
        let cparams: Vec<String> = kinds.iter().zip(&nums).map(|((n, k), num)| format!("{} {}", c_type(*k, *num), n)).collect();
        out.push_str(&format!(
            "{} {}({});\n",
            c_type(ret, ret_num),
            cname,
            if cparams.is_empty() { "void".to_string() } else { cparams.join(", ") }
        ));
        // the wrapper
        out.push_str(&format!("static PyObject *w_{}(PyObject *self, PyObject *args) {{\n    (void)self;\n", cname));
        let mut fmt = String::new();
        let mut refs = Vec::new();
        for (((n, k), num), arr) in kinds.iter().zip(&nums).zip(&arrays) {
            let (cty, code, _) = py_kind(*k);
            if num.is_some() || arr.is_some() {
                // a fixed-width integer: the Python int, checked below
                out.push_str(&format!("    PyObject *{}_obj = NULL;\n", n));
                refs.push(format!("&{}_obj", n));
                fmt.push('O');
                continue;
            }
            if matches!(k, FfiKind::Ptr { .. }) {
                out.push_str(&format!("    unsigned long long {}_raw = 0;\n", n));
                refs.push(format!("&{}_raw", n));
            } else {
                out.push_str(&format!("    {} {} = 0;\n", cty, n));
                refs.push(format!("&{}", n));
            }
            fmt.push_str(code);
        }
        if kinds.is_empty() {
            out.push_str("    if (!PyArg_ParseTuple(args, \"\")) return NULL;\n");
        } else {
            out.push_str(&format!("    if (!PyArg_ParseTuple(args, \"{}\", {})) return NULL;\n", fmt, refs.join(", ")));
        }
        for (((n, k), num), arr) in kinds.iter().zip(&nums).zip(&arrays) {
            if arr.is_some() {
                // borrowed below, once every other argument is converted
                continue;
            }
            if matches!(k, FfiKind::Ptr { .. }) {
                out.push_str(&format!("    void *{} = (void *)(uintptr_t){}_raw;\n", n, n));
            }
            if let Some(num) = num {
                // a value outside the type raises OverflowError
                let cty = c_type(*k, Some(*num));
                if *num == crate::num::Num::U64 {
                    out.push_str(&format!(
                        "    unsigned long long {n}_v = PyLong_AsUnsignedLongLong({n}_obj);\n    if ({n}_v == (unsigned long long)-1 && PyErr_Occurred()) return NULL;\n"
                    ));
                } else {
                    let (lo, hi) = num.range();
                    out.push_str(&format!(
                        "    long long {n}_v = PyLong_AsLongLong({n}_obj);\n    if ({n}_v == -1 && PyErr_Occurred()) return NULL;\n    if ({n}_v < {lo}LL || {n}_v > {hi}LL) {{ PyErr_SetString(PyExc_OverflowError, \"{n}: the value does not fit {t}\"); return NULL; }}\n",
                        t = num.name()
                    ));
                }
                out.push_str(&format!("    {cty} {n} = ({cty}){n}_v;\n"));
            }
        }
        // the NumPy arrays' buffers, borrowed: each released when the
        // pat array over it is freed (after the call, or later if the
        // result is a view of it); a failure gives back those before it
        out.push_str("    pat_ensure_init();\n");
        let mut borrowed: Vec<&str> = Vec::new();
        for ((n, _), arr) in kinds.iter().zip(&arrays) {
            let Some((kind, rank, tyname, writes)) = arr else { continue };
            out.push_str(&format!(
                "    void *{n} = np_borrow({n}_obj, '{}', {rank}, {}, \"{n}\", \"{tyname}\");\n    if (!{n}) {{",
                *kind as char,
                *writes as u8
            ));
            for m in &borrowed {
                out.push_str(&format!(" pat_release({});", m));
            }
            out.push_str(" return NULL; }\n");
            borrowed.push(n);
        }
        let call_args: Vec<String> = kinds.iter().map(|(n, _)| n.clone()).collect();
        let call = format!("{}({})", cname, call_args.join(", "));
        let releases: String = kinds
            .iter()
            .zip(&arrays)
            .filter(|(_, a)| a.is_some())
            .map(|((n, _), _)| format!("    pat_release({});\n", n))
            .collect();
        if ret_array {
            out.push_str(&format!(
                "    void *r = {call};\n{releases}    PyObject *o = np_from(r);\n    pat_release(r);\n    return o;\n}}\n\n"
            ));
        } else if !releases.is_empty() {
            // the result first, then the borrowed arrays given back
            match ret {
                FfiKind::None => out.push_str(&format!("    {call};\n{releases}    Py_RETURN_NONE;\n")),
                FfiKind::Str => out.push_str(&format!(
                    "    const char *r = {call};\n    PyObject *o = PyUnicode_FromString(r ? r : \"\");\n{releases}    return o;\n"
                )),
                _ if ret_num.is_some_and(|n| !n.is_signed()) => out.push_str(&format!(
                    "    PyObject *o = PyLong_FromUnsignedLongLong((unsigned long long){call});\n{releases}    return o;\n"
                )),
                _ if ret_num.is_some() => {
                    out.push_str(&format!("    PyObject *o = PyLong_FromLongLong((long long){call});\n{releases}    return o;\n"))
                }
                k => out.push_str(&format!("    PyObject *o = {}({call});\n{releases}    return o;\n", py_kind(k).2)),
            }
            out.push_str("}\n\n");
        }
        if !ret_array && releases.is_empty() {
        match ret {
            FfiKind::None => out.push_str(&format!("    {};\n    Py_RETURN_NONE;\n", call)),
            FfiKind::Str => out.push_str(&format!(
                "    const char *r = {};\n    return PyUnicode_FromString(r ? r : \"\");\n",
                call
            )),
            _ if ret_num.is_some_and(|n| !n.is_signed()) => {
                out.push_str(&format!("    return PyLong_FromUnsignedLongLong((unsigned long long){});\n", call))
            }
            _ if ret_num.is_some() => out.push_str(&format!("    return PyLong_FromLongLong((long long){});\n", call)),
            k => out.push_str(&format!("    return {}({});\n", py_kind(k).2, call)),
        }
        out.push_str("}\n\n");
        }
        let doc = f
            .doc
            .clone()
            .unwrap_or_default()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        table.push_str(&format!("    {{\"{}\", w_{}, METH_VARARGS, \"{}\"}},\n", cname, cname, doc));
    }
    out.push_str(&format!(
        "static PyMethodDef pat_methods[] = {{\n{}    {{NULL, NULL, 0, NULL}}\n}};\n\n",
        table
    ));
    out.push_str(&format!(
        "static struct PyModuleDef pat_moddef = {{ PyModuleDef_HEAD_INIT, \"{}\", NULL, -1, pat_methods, NULL, NULL, NULL, NULL }};\n\n",
        module_name
    ));
    out.push_str(&format!(
        "PyMODINIT_FUNC PyInit_{}(void) {{ return PyModule_Create(&pat_moddef); }}\n",
        module_name
    ));
    Ok(out)
}

/// An exported function's C symbol: its name as written (a name a
/// builtin or a std module also has links as `module.name`, or
/// `__entry__.name` in the entry module).
pub(crate) fn export_symbol(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// An exported function's name in the LIR. For a target without an
/// operating system it is apart from the C function of the same name that
/// the runtime and the compiled program call (`malloc`, `memset`): the two
/// meet as one symbol in the object, and a call keeps the C signature it is
/// written with, whatever fitting types the program chose. LLVM writes a
/// name after \u{1} as it is. (The check of `@no_alloc` tells them apart
/// for every target.)
pub(crate) fn own_symbol(name: &str) -> String {
    let symbol = export_symbol(name);
    let ctx = build_ctx();
    if ctx.boot_code || ctx.judged { format!("\u{1}{}", symbol) } else { symbol.to_string() }
}

/// `ndarray[T, N]` as written, from an export's storage kind and rank.
fn array_type_name(kind: u8, rank: i64) -> String {
    let t = match kind {
        b'i' => "int",
        b'f' => "float",
        k => crate::num::ALL.iter().find(|n| n.storage() as u8 == k).map(|n| n.name()).unwrap_or("?"),
    };
    format!("ndarray[{}, {}]", t, rank)
}

/// The NumPy exchange of a Python module whose exports take or return
/// an ndarray: an argument is borrowed through the buffer protocol (a
/// C-contiguous buffer of the element type and rank, read-only when the
/// object's is), a result copied into a new `numpy.empty` array.
const PYMODULE_NUMPY_C: &str = r#"void *pat_array_extern(int64_t kind, int64_t rank, const int64_t *shape, void *data, int64_t readonly, void (*release)(void *), void *ctx);
int64_t pat_array_kind(void *a);
int64_t pat_array_rank(void *a);
const int64_t *pat_array_shape(void *a);
void pat_array_copy_out(void *a, void *dst);
void pat_release(void *v);

/* the NumPy dtype of a storage kind */
static const char *np_dtype(char kind) {
    switch (kind) {
        case 'i': return "int64";
        case 'f': return "float64";
        case '1': return "int8";
        case '2': return "int16";
        case '4': return "int32";
        case 'B': return "uint8";
        case 'H': return "uint16";
        case 'I': return "uint32";
        case 'Q': return "uint64";
        case 'e': return "float16";
        case 'F': return "float32";
    }
    return "?";
}

/* does a buffer's element format (the struct module's syntax, in the
 * host's byte order) hold the storage kind's numbers */
static int np_format_ok(const char *f, char kind, Py_ssize_t itemsize) {
    int cat, want;
    Py_ssize_t width;
    if (!f) f = "B";
    if (*f == '@' || *f == '=' || *f == '<') f++;
    if (f[0] == 0 || f[1] != 0) return 0;
    switch (f[0]) {
        case 'b': case 'h': case 'i': case 'l': case 'q': case 'n': cat = 0; break;
        case 'B': case 'H': case 'I': case 'L': case 'Q': case 'N': cat = 1; break;
        case 'e': case 'f': case 'd': cat = 2; break;
        default: return 0;
    }
    switch (kind) {
        case 'i': want = 0; width = 8; break;
        case '1': want = 0; width = 1; break;
        case '2': want = 0; width = 2; break;
        case '4': want = 0; width = 4; break;
        case 'B': want = 1; width = 1; break;
        case 'H': want = 1; width = 2; break;
        case 'I': want = 1; width = 4; break;
        case 'Q': want = 1; width = 8; break;
        case 'f': want = 2; width = 8; break;
        case 'F': want = 2; width = 4; break;
        case 'e': want = 2; width = 2; break;
        default: return 0;
    }
    return cat == want && itemsize == width;
}

/* a borrowed buffer given back (the GIL taken: the last reference to
 * the pat array may go on another thread) */
static void np_release(void *ctx) {
    PyGILState_STATE g = PyGILState_Ensure();
    PyBuffer_Release((Py_buffer *)ctx);
    PyGILState_Release(g);
    free(ctx);
}

/* a Python object's buffer as a pat array of the kind and rank, not
 * copied; NULL with a TypeError set when it is not one (a ValueError
 * when `writes` and the buffer is read-only) */
static void *np_borrow(PyObject *o, char kind, int64_t rank, int writes, const char *name, const char *tyname) {
    Py_buffer *b = (Py_buffer *)malloc(sizeof(Py_buffer));
    int readonly = 0;
    if (!b) return PyErr_NoMemory();
    if (PyObject_GetBuffer(o, b, PyBUF_C_CONTIGUOUS | PyBUF_FORMAT | PyBUF_WRITABLE) != 0) {
        PyErr_Clear();
        readonly = 1;
        if (writes && PyObject_GetBuffer(o, b, PyBUF_C_CONTIGUOUS | PyBUF_FORMAT) == 0) {
            PyBuffer_Release(b);
            free(b);
            PyErr_Format(PyExc_ValueError, "%s: the array is read-only (a var %s is written in place)", name, tyname);
            return NULL;
        }
        PyErr_Clear();
        if (PyObject_GetBuffer(o, b, PyBUF_C_CONTIGUOUS | PyBUF_FORMAT) != 0) {
            PyErr_Clear();
            free(b);
            PyErr_Format(PyExc_TypeError,
                         "%s: expected a C-contiguous array for %s (np.ascontiguousarray(x, dtype=np.%s) makes one), got %s",
                         name, tyname, np_dtype(kind), Py_TYPE(o)->tp_name);
            return NULL;
        }
    }
    if (!np_format_ok(b->format, kind, b->itemsize)) {
        PyErr_Format(PyExc_TypeError, "%s: expected elements of dtype %s for %s, got format '%s' of %zd bytes",
                     name, np_dtype(kind), tyname, b->format ? b->format : "B", b->itemsize);
        PyBuffer_Release(b);
        free(b);
        return NULL;
    }
    if (b->ndim != rank) {
        PyErr_Format(PyExc_TypeError, "%s: expected %lld dimensions for %s, got %d", name, (long long)rank, tyname, b->ndim);
        PyBuffer_Release(b);
        free(b);
        return NULL;
    }
    int64_t shape[32];
    for (int d = 0; d < b->ndim; d++) shape[d] = (int64_t)b->shape[d];
    return pat_array_extern(kind, rank, shape, b->buf, readonly, np_release, b);
}

/* a pat array copied into a new NumPy array of its dtype and shape */
static PyObject *np_from(void *a) {
    PyObject *np = PyImport_ImportModule("numpy");
    if (!np) return NULL;
    int64_t rank = pat_array_rank(a);
    const int64_t *sh = pat_array_shape(a);
    PyObject *shape = PyTuple_New((Py_ssize_t)rank);
    if (!shape) {
        Py_DECREF(np);
        return NULL;
    }
    for (int64_t d = 0; d < rank; d++) PyTuple_SET_ITEM(shape, d, PyLong_FromLongLong((long long)sh[d]));
    PyObject *r = PyObject_CallMethod(np, "empty", "Os", shape, np_dtype((char)pat_array_kind(a)));
    Py_DECREF(shape);
    Py_DECREF(np);
    if (!r) return NULL;
    Py_buffer b;
    if (PyObject_GetBuffer(r, &b, PyBUF_C_CONTIGUOUS | PyBUF_WRITABLE) != 0) {
        Py_DECREF(r);
        return NULL;
    }
    pat_array_copy_out(a, b.buf);
    PyBuffer_Release(&b);
    return r;
}

"#;

/// The output's module name: the file stem up to the first dot
/// (`demo.cpython-315-darwin.so` → `demo`).
fn pymodule_name(out: &Path) -> Result<String, String> {
    let stem = out.file_name().and_then(|s| s.to_str()).ok_or("bad output path")?;
    let name = stem.split('.').next().unwrap_or(stem);
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("`{}` is not a valid Python module name", name));
    }
    Ok(name.to_string())
}

/// `python3-config --includes` split into flags.
fn python_includes() -> Result<Vec<String>, String> {
    let out = Command::new("python3-config")
        .arg("--includes")
        .output()
        .map_err(|e| format!("cannot run python3-config (needed for --pymodule): {}", e))?;
    if !out.status.success() {
        return Err("python3-config --includes failed".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).split_whitespace().map(|s| s.to_string()).collect())
}

/// Build the CPython extension: the generated shim compiled with the
/// Python headers, linked as a shared library with the program and the
/// runtime (libpython's symbols are resolved at import time).
fn link_pymodule(mir: &crate::mir::MirModule, prog_o: &Path, runtime_os: &[PathBuf], out: &Path) -> Result<(), String> {
    let name = pymodule_name(out)?;
    let shim = gen_pymodule_c(mir, &name)?;
    let shim_c_str = format!("{}.pymod.c", out.display());
    std::fs::write(&shim_c_str, shim).map_err(|e| format!("cannot write {}: {}", shim_c_str, e))?;
    let shim_o_str = format!("{}.pymod.o", out.display());
    let mut args: Vec<String> = vec!["-c".to_string(), "-fPIC".to_string()];
    args.extend(python_includes()?);
    args.push(shim_c_str.clone());
    args.push("-o".to_string());
    args.push(shim_o_str.clone());
    cc(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>())?;
    let mut link_args: Vec<String> = vec!["-shared".to_string(), "-fPIC".to_string(), "-pthread".to_string()];
    if cfg!(target_os = "macos") {
        link_args.push("-undefined".to_string());
        link_args.push("dynamic_lookup".to_string());
    }
    link_args.push(prog_o.to_string_lossy().to_string());
    for rt in runtime_os {
        link_args.push(rt.to_string_lossy().to_string());
    }
    link_args.extend(shim_link_args(runtime_os, cfg!(target_os = "macos")));
    link_args.push(shim_o_str);
    link_args.push("-lz".to_string());
    if !cfg!(target_os = "macos") {
        // dlopen/dlsym (the runtime's BLAS lookup): in libdl before glibc 2.34
        link_args.push("-ldl".to_string());
    }
    link_args.push("-o".to_string());
    link_args.push(out.to_string_lossy().to_string());
    cc(&link_args.iter().map(|s| s.as_str()).collect::<Vec<_>>())
}

/// Extra C compiler and linker flags, applied to the runtime's
/// compilation and to the link: `PAT_CFLAGS` (whitespace separated), then
/// the build's own (BuildOptions::cflags, pat.toml `[build] cflags`).
/// `PAT_CFLAGS="-fsanitize=address -g"` instruments every allocation the
/// runtime makes.
fn extra_cflags() -> Vec<String> {
    let mut out: Vec<String> = std::env::var("PAT_CFLAGS")
        .map(|v| v.split_whitespace().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    BUILD.with(|b| out.extend(b.borrow().cflags.iter().cloned()));
    out
}

/// How the runtime is compiled for a build.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RtBuild {
    /// patc (Cranelift): optimized, with debug info
    Dev,
    /// patc --release (LLVM): optimized; with link-time optimization when
    /// the toolchain supports it (the program's module and the runtime
    /// optimized together: small helpers inline into the generated code)
    Release { lto: bool },
    /// patc --release split into modules (ThinLTO): the runtime is
    /// ThinLTO bitcode too, else the linker optimizes it apart from the
    /// program's modules and none of its helpers inline into them
    ReleaseThin,
}

impl RtBuild {
    /// The default C flags; PAT_CFLAGS comes after them (the last `-O`
    /// wins).
    fn flags(self) -> Vec<String> {
        let mut f = vec!["-O2".to_string()];
        match self {
            RtBuild::Dev => f.push("-g".to_string()),
            RtBuild::Release { lto: true } => f.push("-flto".to_string()),
            RtBuild::Release { lto: false } => {}
            RtBuild::ReleaseThin => f.push("-flto=thin".to_string()),
        }
        f
    }
}

/// Can the host's `cc` compile and link with `-flto`? (clang with a
/// linker that reads LLVM bitcode — ld64, lld; not gcc with a plain ld.)
/// Probed once.
fn host_lto() -> bool {
    lto_probe("-flto")
}

/// Whether the target's compiler and linker do ThinLTO (`-flto=thin`).
fn host_thin_lto() -> bool {
    lto_probe("-flto=thin")
}

/// Whether a program compiled and linked with an LTO flag builds.
fn lto_probe(flag: &str) -> bool {
    // probed once per compiler (the host's, a cross target's clang)
    static LTO: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());
    let key = format!("{:?} {}", cc_command(), flag);
    if let Some((_, ok)) = LTO.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return *ok;
    }
    // probed in a directory of this process's own (a shared temp dir's
    // fixed name could be another user's link)
    let Some(dir) = crate::private_temp_dir("pat_lto_probe") else { return false };
    let c = dir.join("p.c");
    let ok = std::fs::write(&c, "int main(void) { return 0; }\n").is_ok()
        && cc_command()
            .args(["-O2", flag, &c.to_string_lossy(), "-o", &dir.join("p").to_string_lossy()])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&dir);
    LTO.lock().unwrap().push((key, ok));
    ok
}

/// The system's name for no file.
const NO_FILE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// The target triple the clang `cc` compiles for, as its driver spells
/// it (the IR states it: a module without one draws -Woverride-module).
pub(crate) fn clang_triple(cc: &str, target_args: &[&str]) -> Option<String> {
    let out = Command::new(cc).args(target_args).args(["-###", "-c", "-x", "ir", NO_FILE, "-o", NO_FILE]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    let mut words = text.split_whitespace();
    while let Some(w) = words.next() {
        if w == "\"-triple\"" {
            return words.next().map(|t| t.trim_matches('"').to_string());
        }
    }
    None
}

/// The target attributes clang gives a C function compiled for the
/// build's target with the build's flags (`"target-cpu"`,
/// `"target-features"`, `"tune-cpu"`, as clang writes them), for the
/// program's functions to carry too. LLVM inlines a callee only into a
/// caller whose target features include the callee's, and a function
/// without attributes takes the link step's default CPU: on macOS arm64
/// that is not clang's apple-m1, and none of the C runtime (retain,
/// release, the box accessors) would inline into the program. Asked
/// once per compiler and flags; empty when the compiler writes no LLVM
/// IR (gcc).
fn clang_fn_attrs() -> String {
    let mut cmd = cc_command();
    cmd.args(extra_cflags());
    clang_fn_attrs_of(&mut cmd)
}

/// The same for a compiler and its flags.
fn clang_fn_attrs_of(cmd: &mut Command) -> String {
    static ATTRS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    let key = format!("{:?}", cmd);
    // held while clang runs: a build's threads ask once
    let mut seen = ATTRS.lock().unwrap();
    if let Some((_, a)) = seen.iter().find(|(k, _)| *k == key) {
        return a.clone();
    }
    cmd.args(["-O2", "-S", "-emit-llvm", "-x", "c", "-", "-o", "-"]);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let text = cmd
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().map(|mut i| i.write_all(b"void f(void) {}\n")).transpose()?;
            child.wait_with_output()
        })
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let mut attrs: Vec<&str> = Vec::new();
    if let Some(line) = text.lines().find(|l| l.starts_with("attributes #0 = {")) {
        for name in ["target-cpu", "target-features", "tune-cpu"] {
            let pat = format!("\"{}\"=\"", name);
            if let Some(at) = line.find(&pat) {
                if let Some(len) = line[at + pat.len()..].find('"') {
                    attrs.push(&line[at..at + pat.len() + len + 1]);
                }
            }
        }
    }
    let attrs = attrs.join(" ");
    seen.push((key, attrs.clone()));
    attrs
}

/// The host triple (queried once).
fn host_triple() -> Option<String> {
    static T: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    T.get_or_init(|| clang_triple(&ir_cc().ok()?, &[])).clone()
}

/// The C runtime's sources: the dynamic value model (core.c),
/// std.dataframe's kernels (dataframe.c), the platform layer
/// (platform.c), tasks and channels (pool.c), the async executor
/// (executor.c), green threads (green.c), contexts (context.c) and the generators on them
/// (generator.c), std.gzip in memory (gz_deflate.c, gz_inflate.c), sharing internal.h, std.math of a float32
/// (math.c), std.math's inverse error functions and normal distribution
/// (erfinv.c, on CORE-MATH's erfc.c), then std.math's correctly rounded
/// functions (core_math_sources). On Windows, its own part (win.c) too, with
/// the POSIX regex (TRE) and the zlib that the other systems have.
pub(crate) fn runtime_sources() -> Vec<PathBuf> {
    let dir = pat_home().join("runtime/c");
    let mut v = vec![dir.join("core.c"), dir.join("dataframe.c"), dir.join("platform.c"), dir.join("pool.c"), dir.join("executor.c"), dir.join("green.c"), dir.join("context.c"), dir.join("generator.c"), dir.join("gz_deflate.c"), dir.join("gz_inflate.c"), dir.join("math.c"), dir.join("erfinv.c")];
    v.extend(core_math_sources());
    if target_is_windows() {
        v.extend(["win.c", "win_net.c", "win_proc.c", "win_certs.c", "win_refused.c", "win_math.c", "tre/chars.c"].iter().map(|f| dir.join(f)));
        let vendor = pat_home().join("runtime/vendor");
        for d in ["tre/src", "zlib"] {
            v.extend(c_sources(&vendor.join(d)));
        }
    }
    v
}

/// The C flags of one of the runtime's sources beside the build's (build.rs
/// has the same for `pat`): on Windows printf as C99 has it, the headers of
/// TRE and zlib, what TRE takes from its C library, and each function apart
/// so that a program links those it reaches.
fn runtime_source_flags(src: &Path) -> Vec<String> {
    if !target_is_windows() {
        return Vec::new();
    }
    let runtime = pat_home().join("runtime");
    let mut flags: Vec<String> = ["-D__USE_MINGW_ANSI_STDIO=1", "-ffunction-sections", "-fdata-sections"].map(String::from).to_vec();
    flags.extend(["c/tre", "vendor/tre/include", "vendor/zlib"].iter().map(|d| format!("-I{}", runtime.join(d).display())));
    if src.starts_with(runtime.join("vendor/tre")) {
        flags.extend(["-include".to_string(), runtime.join("c/tre/prelude.h").display().to_string()]);
    }
    if src.ends_with("win_math.c") {
        // (what defines `fma` is no call of it)
        flags.extend(["-fno-builtin", "-fno-lto"].map(String::from));
    }
    flags
}

/// CORE-MATH's sources (runtime/vendor/core-math/src, VENDORED.md): each
/// .c file a translation unit of its own (their static helpers share
/// names), in path order. build.rs compiles the same files into pat.
pub(crate) fn core_math_sources() -> Vec<PathBuf> {
    c_sources(&pat_home().join("runtime/vendor/core-math/src"))
}

/// The .c files under a directory, in path order.
fn c_sources(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map_or(false, |x| x == "c") {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, &mut v);
    v.sort();
    v
}

/// A build's objects of the runtime's sources, beside its output
/// (`out.core.o`, `out.dataframe.o`, `out.platform.o`, `out.log.o`,
/// ...), in runtime_sources' order.
fn runtime_objects(out: &Path) -> Vec<PathBuf> {
    runtime_sources().iter().map(|s| PathBuf::from(format!("{}.{}.o", out.display(), s.file_stem().unwrap_or_default().to_string_lossy()))).collect()
}

/// Compile each runtime source to its object (`runtime_os[i]` for
/// `runtime_sources()[i]`), through the cache (`cached_c_object`): a
/// build compiles the runtime only when its sources, its flags or the
/// compiler changed. As many at once as there are cores.
fn compile_runtime(runtime_os: &[PathBuf], lib: bool, build: RtBuild) -> Result<(), String> {
    let cmd = cc_command();
    let compiler: Vec<String> = std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy().to_string()).collect();
    // (asked once, before the threads)
    compiler_version(&compiler);
    let compile = |src: &Path, obj: &Path| {
        let mut args: Vec<String> = vec!["-pthread".to_string()];
        args.extend(build.flags());
        args.extend(runtime_source_flags(src));
        args.extend(extra_cflags());
        if lib {
            // a library has no C main of its own, and is linked into a
            // shared object (a `.so`, a Python module): position
            // independent, its thread-locals reached through the dynamic
            // loader (x86-64 Linux refuses the executable's model)
            args.push("-DPAT_LIB".to_string());
            args.push("-fPIC".to_string());
        }
        args.push("-c".to_string());
        args.push(src.to_string_lossy().to_string());
        cached_c_object(src, &compiler, &args, obj, |out| {
            let mut a = args.clone();
            a.push("-o".to_string());
            a.push(out.to_string_lossy().to_string());
            cc_runtime(&a)
        })
    };
    let sources = runtime_sources();
    let jobs: Vec<(&PathBuf, &PathBuf)> = sources.iter().zip(runtime_os).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(jobs.len());
    // the workers compile with this build's compiler and flags
    let ctx = build_ctx();
    let mut failed: Vec<(usize, String)> = std::thread::scope(|sc| {
        let work = || {
            install_build_ctx(ctx.clone());
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let (src, obj) = jobs.get(i)?;
                if let Err(e) = compile(src, obj) {
                    // (the others stop)
                    next.store(jobs.len(), std::sync::atomic::Ordering::Relaxed);
                    return Some((i, e));
                }
            }
        };
        let threads: Vec<_> = (0..workers).map(|_| sc.spawn(work)).collect();
        threads.into_iter().filter_map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p))).collect()
    });
    failed.sort();
    failed.into_iter().next().map_or(Ok(()), |(_, e)| Err(e))
}

/// The compiler's `--version` text (once per command line: a compiler
/// upgraded makes new cache entries).
fn compiler_version(compiler: &[String]) -> String {
    static SEEN: std::sync::Mutex<Vec<(Vec<String>, String)>> = std::sync::Mutex::new(Vec::new());
    if let Some((_, v)) = SEEN.lock().unwrap().iter().find(|(c, _)| c == compiler) {
        return v.clone();
    }
    let v = Command::new(&compiler[0])
        .args(&compiler[1..])
        .arg("--version")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    SEEN.lock().unwrap().push((compiler.to_vec(), v.clone()));
    v
}

/// The files a C source includes by a quoted name (`#include "x.h"`,
/// beside it), and theirs, each once.
fn quoted_includes(src: &Path, out: &mut Vec<PathBuf>) {
    let Ok(text) = std::fs::read_to_string(src) else { return };
    for line in text.lines() {
        let l = line.trim_start();
        let Some(rest) = l.strip_prefix('#').map(str::trim_start).and_then(|r| r.strip_prefix("include")) else { continue };
        let Some(name) = rest.trim().strip_prefix('"').and_then(|r| r.split('"').next()) else { continue };
        let p = src.with_file_name(name);
        if p.exists() && !out.contains(&p) {
            out.push(p.clone());
            quoted_includes(&p, out);
        }
    }
}

/// A runtime C source's object, compiled once per (source and the
/// headers it includes beside it, compiler and its version, flags) into the cargo target
/// directory (target/rt-cache, written whole then renamed: builds in
/// parallel never read a partial object) and copied to `obj` (the
/// object next to the build's output, as before). `compile` writes the
/// object to the path it is given.
pub(crate) fn cached_c_object(src: &Path, compiler: &[String], args: &[String], obj: &Path, compile: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("cannot read {}: {}", p.display(), e));
    h.write(&read(src)?);
    let mut headers = Vec::new();
    quoted_includes(src, &mut headers);
    for before in args.iter().zip(args.iter().skip(1)).filter(|(a, _)| *a == "-include").map(|(_, p)| PathBuf::from(p)) {
        quoted_includes(&before, &mut headers);
        headers.push(before);
    }
    for p in &headers {
        h.write(&read(p)?);
    }
    for a in compiler.iter().chain(args.iter()) {
        h.write(a.as_bytes());
        h.write_u8(0);
    }
    h.write(compiler_version(compiler).as_bytes());
    h.write(env!("CARGO_PKG_VERSION").as_bytes());
    let dir = cache_dir().join("rt-cache");
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let cached = dir.join(format!("{}-{:016x}.o", stem, h.finish()));
    if !cached.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        let tmp = dir.join(format!("{}-{:016x}.{}.tmp.o", stem, h.finish(), crate::unique_tag()));
        if let Err(e) = compile(&tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        if std::fs::rename(&tmp, &cached).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    copy_contents(&cached, obj).map_err(|e| format!("cannot copy {} to {}: {}", cached.display(), obj.display(), e))?;
    Ok(())
}

/// mimalloc (runtime/vendor/mimalloc, vendored) as one object replacing the C
/// library's malloc, free, calloc and realloc, for a native executable
/// on Linux: glibc's allocator takes locks and atomics once the program
/// has threads, and the runtime allocates a great deal. Compiled once
/// per (mimalloc's sources and headers, compiler and its version, flags)
/// into the cache directory, as `cached_c_object` keys the runtime's
/// objects (written whole, then renamed: builds in parallel never read a
/// partial object). None elsewhere — another system, a sanitizer (it
/// intercepts malloc itself), a failed compile.
fn mimalloc_object() -> Option<std::path::PathBuf> {
    use std::hash::Hasher;
    if !target_is_linux() || extra_cflags().iter().any(|f| f.starts_with("-fsanitize")) {
        return None;
    }
    let (root, cache) = (pat_home(), cache_dir());
    let vendor = root.join("runtime/vendor/mimalloc");
    let include = vendor.join("include");
    let src = vendor.join("src/static.c");
    let cmd = cc_command();
    let compiler: Vec<String> = std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy().to_string()).collect();
    let args: Vec<String> = ["-O2", "-DNDEBUG", "-DMI_MALLOC_OVERRIDE", "-fPIC", "-c"].iter().map(|a| a.to_string()).chain([format!("-I{}", include.display())]).collect();
    // static.c includes the other sources: every file of src/ and
    // include/, in path order
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&vendor.join("src"), &mut files);
    walk(&include, &mut files);
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in &files {
        h.write(f.strip_prefix(&vendor).unwrap_or(f).to_string_lossy().as_bytes());
        h.write_u8(0);
        h.write(&std::fs::read(f).ok()?);
    }
    for a in compiler.iter().chain(args.iter()) {
        h.write(a.as_bytes());
        h.write_u8(0);
    }
    h.write(compiler_version(&compiler).as_bytes());
    h.write(env!("CARGO_PKG_VERSION").as_bytes());
    let key = h.finish();
    let obj = cache.join(format!("mimalloc-{:016x}.o", key));
    if obj.exists() {
        return Some(obj);
    }
    std::fs::create_dir_all(&cache).ok()?;
    let tmp = cache.join(format!("mimalloc-{:016x}.{}.tmp.o", key, crate::unique_tag()));
    let ok = cc_command().args(&args).arg(&src).arg("-o").arg(&tmp).status().map(|s| s.success()).unwrap_or(false);
    if !ok || std::fs::rename(&tmp, &obj).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(obj)
}

/// Link the program object + runtime into the executable (or archive /
/// link them into a library).
fn link(prog_o: &Path, runtime_os: &[PathBuf], out: &Path, opts: &BuildOptions, lto: bool) -> Result<(), String> {
    link_objects(&[prog_o.to_path_buf()], runtime_os, out, opts, lto.then_some("-flto"))
}

/// Link the program's objects with the runtime's (`lto`: the LTO flag
/// the objects were compiled with).
fn link_objects(progs: &[PathBuf], runtime_os: &[PathBuf], out: &Path, opts: &BuildOptions, lto: Option<&str>) -> Result<(), String> {
    let out_s = opts.output(out).to_string_lossy().to_string();
    if opts.lib && out_s.ends_with(".a") {
        let mut ar_args = vec!["rcs".to_string(), out_s.clone()];
        ar_args.extend(progs.iter().map(|o| o.to_string_lossy().to_string()));
        ar_args.extend(runtime_os.iter().map(|o| o.to_string_lossy().to_string()));
        let mut ar = Command::new(archiver());
        let _file = add_args(&mut ar, &ar_args)?;
        let status = ar.status().map_err(|e| format!("cannot run ar: {}", e))?;
        if !status.success() {
            return Err("ar failed".to_string());
        }
        return Ok(());
    }
    let mut args: Vec<String> = vec!["-pthread".to_string()];
    if let Some(flag) = lto {
        // the program's module and the runtime optimized together
        args.extend(["-O2".to_string(), flag.to_string()]);
    }
    let windows = target_is_windows();
    if windows {
        // the program runs alone on another machine: of the system's own
        // libraries it takes the DLLs, of the compiler's none. The main
        // thread's stack is macOS's and Linux's, 8 MB
        args.extend(["-static", "-Wl,--gc-sections", "-Wl,--stack,8388608"].map(String::from));
    }
    args.extend(extra_cflags());
    if opts.lib {
        args.push("-shared".to_string());
        args.push("-fPIC".to_string());
    } else if let Some(mi) = mimalloc_object() {
        // an executable's allocator (a library keeps its host's)
        args.push(mi.to_string_lossy().to_string());
    }
    args.extend(progs.iter().map(|o| o.to_string_lossy().to_string()));
    for rt in runtime_os {
        args.push(rt.to_string_lossy().to_string());
    }
    args.extend(shim_link_args(runtime_os, target_is_macos()));
    if windows && !(opts.link.is_empty() && opts.link_args.is_empty()) {
        // (a library of the program's own may be a DLL)
        args.push("-Wl,-Bdynamic".to_string());
    }
    for l in opts.link.iter().filter(|l| !windows || !WINDOWS_WITHIN.contains(&l.as_str())) {
        // a path links that library file; a name is looked up as
        // lib<name> in the current directory, then the system's path
        if l.contains('/') || l.ends_with(".dylib") || l.ends_with(".so") || l.ends_with(".a") || (windows && (l.contains('\\') || l.to_lowercase().ends_with(".dll"))) {
            args.push(l.clone());
            continue;
        }
        args.push("-L.".to_string());
        args.push(format!("-l{}", l));
    }
    args.extend(opts.link_args.iter().cloned());
    // libm (the runtime's math; part of libc on macOS), zlib (std.gzip);
    // Windows's random bytes, sockets and certificates
    if windows {
        args.extend(["-Wl,-Bstatic", "-lbcrypt", "-lws2_32", "-lcrypt32"].map(String::from));
    } else {
        args.extend(["-lm", "-lz"].map(String::from));
    }
    if target_is_linux() {
        // dlopen/dlsym (the runtime's BLAS lookup): in libdl before glibc 2.34
        args.push("-ldl".to_string());
    }
    args.push("-o".to_string());
    args.push(out_s);
    cc(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>())
}

/// Compile a pat source file to a native executable at `out`
/// (Cranelift backend — dev builds).
/// How a value is represented in the compiled code: a pointer to a
/// runtime box (every type), or a register for a scalar whose static
/// type the checker knows (`int` i64, `float` f64, `bool` i8, `char`
/// i64 code point). A scalar is boxed where it enters a dynamic
/// context — a container, a field, a generic parameter, a method
/// call, printing — and unboxed where it comes out of one and its
/// static type says it is a scalar. Unknown means boxed: always
/// correct, just slower. `Fix` is a fixed-width number in a register
/// (typed MIR): the carried bits of its box, an i64 (an integer kind's
/// value, `float32`'s rounded double); `float16` and `bfloat16` stay
/// boxed. Packed storage (collections, fields, globals) takes the
/// basic scalars only: a `Fix` value is boxed there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Repr {
    Boxed,
    Int,
    Float,
    Bool,
    Char,
    Fix(crate::num::Num),
    /// An enum by layout (codegen/layout.rs): the address of its
    /// aggregate — a tag and payload words in a stack slot, owned or
    /// borrowed like a box.
    Enum(u32),
    /// A `ptr[T]` (std.ptr): the address. An `own ptr[T]` is a box (its
    /// drop frees it).
    Ptr,
    /// A `var` parameter passed as the address of the caller's place,
    /// which holds a value of the representation `pointee` gives (a box
    /// or a scalar): an assignment of the parameter writes that place.
    Addr(u8),
}

impl Repr {
    /// A scalar in a register (not a box, not an enum's aggregate, not a
    /// place's address).
    pub(crate) fn is_raw(self) -> bool {
        !matches!(self, Repr::Boxed | Repr::Enum(_) | Repr::Addr(_))
    }

    /// The address of a place holding this representation (a box or a
    /// scalar; None for an aggregate, already passed by address).
    pub(crate) fn addr_of(self) -> Option<Repr> {
        Some(Repr::Addr(match self {
            Repr::Boxed => 0,
            Repr::Int => 1,
            Repr::Float => 2,
            Repr::Bool => 3,
            Repr::Char => 4,
            Repr::Ptr => 5,
            Repr::Fix(k) => 16 + crate::num::ALL.iter().position(|n| *n == k)? as u8,
            Repr::Enum(_) | Repr::Addr(_) => return None,
        }))
    }

    /// What a place's address points to.
    pub(crate) fn pointee(self) -> Option<Repr> {
        let Repr::Addr(c) = self else { return None };
        Some(match c {
            0 => Repr::Boxed,
            1 => Repr::Int,
            2 => Repr::Float,
            3 => Repr::Bool,
            4 => Repr::Char,
            5 => Repr::Ptr,
            c => Repr::Fix(crate::num::ALL[(c - 16) as usize]),
        })
    }

    /// `int`, `float`, `bool` or `char`: the scalars packed storage takes.
    pub(crate) fn is_basic(self) -> bool {
        matches!(self, Repr::Int | Repr::Float | Repr::Bool | Repr::Char)
    }

    /// Is a class field of this representation stored raw in its slot
    /// (a scalar's bits; float16 and bfloat16 are boxed)?
    pub(crate) fn field_raw(self) -> bool {
        match self {
            Repr::Fix(k) => !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16),
            r => r.is_basic(),
        }
    }

    pub(crate) fn is_numeric(self) -> bool {
        matches!(self, Repr::Int | Repr::Float)
    }
}

/// The runtime tag of a scalar representation's box (core.c's TAG_*).
pub(crate) fn repr_tag(r: Repr) -> i64 {
    match r {
        Repr::Int => 0,
        Repr::Float => 1,
        Repr::Bool => 2,
        Repr::Char => 8,
        Repr::Fix(k) => k.tag(),
        Repr::Ptr => 22,
        Repr::Boxed | Repr::Enum(_) | Repr::Addr(_) => -1,
    }
}

/// The representation of a checker type.
pub(crate) fn repr_of_type(t: &crate::check::Type) -> Repr {
    use crate::check::Type;
    match t {
        Type::Int => Repr::Int,
        Type::Float => Repr::Float,
        Type::Bool => Repr::Bool,
        Type::Char => Repr::Char,
        Type::Ptr(_) => Repr::Ptr,
        Type::Own(inner) if matches!(**inner, Type::Ptr(_)) => Repr::Boxed,
        Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => repr_of_type(inner),
        _ => Repr::Boxed,
    }
}

/// The representation of a value of a type (an expression, a local):
/// `repr_of_type`'s, and a fixed-width number in a register.
pub(crate) fn value_repr_of_type(t: &crate::check::Type) -> Repr {
    use crate::check::Type;
    match t {
        Type::Num(k) => Repr::Fix(*k),
        Type::Own(inner) if matches!(**inner, Type::Ptr(_)) => Repr::Boxed,
        Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => value_repr_of_type(inner),
        t => repr_of_type(t),
    }
}

/// The key of a function value's typed entry: a hash of its ABI (the
/// arguments' representations and the result's Result layout), which a
/// call site compares with the one its static type gives before calling
/// the entry directly. Never 0 (a closure without an entry).
pub(crate) fn abi_key(params: &[Repr], ret: Repr, layout: &dyn Fn(u32) -> String) -> i64 {
    let mut text = String::new();
    for r in params.iter().chain(std::iter::once(&ret)) {
        match r {
            Repr::Enum(id) => text.push_str(&format!("E{}", layout(*id))),
            r => text.push_str(&format!("{:?}", r)),
        }
        text.push(',');
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h | 1) as i64
}

/// The scalar type a representation holds (the library's instances are
/// named by type).
pub(crate) fn scalar_type_of(r: Repr) -> Option<crate::check::Type> {
    use crate::check::Type;
    Some(match r {
        Repr::Int => Type::Int,
        Repr::Float => Type::Float,
        Repr::Bool => Type::Bool,
        Repr::Char => Type::Char,
        Repr::Fix(k) => Type::Num(k),
        _ => return None,
    })
}

/// Whether a module's `ptr[T]` is a word of its data.
fn ptr_words() -> bool {
    let ctx = build_ctx();
    ctx.boot_code || ctx.promises
}

/// The globals of a scalar type (`int`, `float`, `bool`, `char`, a
/// fixed-width type but float16 and bfloat16): every top-level binding
/// of the name has that representation (a global the top level binds by
/// a move or a copy stays boxed). Such a global is its word in module
/// data and its set flag: a read loads the word. A program without an
/// operating system holds a `ptr[T]` the same way.
pub(crate) fn global_reprs(
    top: &[crate::mir::MirStmt],
    repr_of: impl Fn(&crate::mir::MirExpr) -> Repr,
) -> std::collections::HashMap<String, Repr> {
    use crate::mir::MirStmtKind;
    let mut seen: std::collections::HashMap<String, Option<Repr>> = std::collections::HashMap::new();
    for s in top {
        let (name, r) = match &s.kind {
            // a scalar's raw word, or a box (an enum's aggregate stays the
            // runtime's table: boxed there)
            MirStmtKind::Let { name, value, .. } => (name, Some(repr_of(value)).filter(|r| r.field_raw() || *r == Repr::Boxed || (*r == Repr::Ptr && ptr_words()))),
            // a global bound from another (a comprehension's `__outN`): a
            // box when that one is (without an operating system, what that
            // one is)
            MirStmtKind::BorrowRef { from, to, .. } | MirStmtKind::Move { from, to, .. } => (to, seen.get(from).cloned().flatten().filter(|r| *r == Repr::Boxed || ptr_words())),
            _ => continue,
        };
        let e = seen.entry(name.clone()).or_insert(r);
        if *e != r {
            *e = None;
        }
    }
    seen.into_iter().filter_map(|(n, r)| r.map(|r| (n, r))).collect()
}

/// The top-level bindings to a constant expression (`constants`): a read
/// of one is its literal, which the backends fold like any constant — no
/// global's set flag tested at each use. A function that an earlier
/// top-level statement may run reads the global instead (early_reads): its
/// read before the binding's statement is the NameError of every mode
/// (spec/modules.md). Without an operating system it has its value from
/// the start (static_globals).
pub(crate) fn global_consts(stmts: &[crate::mir::MirStmt], top: &[crate::mir::MirStmt]) -> std::collections::HashMap<String, crate::mir::MirExpr> {
    let known = constants(top);
    let mut consts: std::collections::HashMap<String, crate::mir::MirExpr> = known.iter().map(|(n, (_, e))| (n.clone(), e.clone())).collect();
    if consts.is_empty() || build_ctx().boot_code {
        return consts;
    }
    for name in bound_early(stmts, top, &known, false) {
        consts.remove(&name);
    }
    consts
}

/// The top-level names that code run before their binding may read. `known`:
/// the constants. `exports`: the exported functions are among that code,
/// which a C function may call.
fn bound_early(stmts: &[crate::mir::MirStmt], top: &[crate::mir::MirStmt], known: &std::collections::HashMap<String, (usize, crate::mir::MirExpr)>, exports: bool) -> std::collections::HashSet<String> {
    use crate::mir::{MirExprKind as K, MirStmtKind};
    use std::collections::{HashMap, HashSet};
    // the names the code run so far may read (early_reads): what the
    // top-level statements name, once one of them runs code (a call, an
    // operation a class may define), every method's and operator's,
    // followed through the functions named
    fn names(s: &crate::mir::MirStmt, out: &mut Vec<String>) {
        crate::mir_expr::each_stmt_expr(s, &mut |e| match &e.kind {
            K::Name(n) | K::Move { name: n } | K::ClosureNew { func: n, .. } => out.push(n.clone()),
            _ => {}
        });
    }
    let funcs: HashMap<&str, &crate::mir::MirStmt> = stmts
        .iter()
        .filter_map(|s| match &s.kind {
            MirStmtKind::FuncDef(f) => Some((f.name.as_str(), s)),
            _ => None,
        })
        .collect();
    let texts = TextFuncs::new(stmts);
    let mut early_reads: HashSet<String> = HashSet::new();
    let mut early: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = Vec::new();
    let mut runs = false;
    for (at, s) in top.iter().enumerate() {
        if let MirStmtKind::Let { name, .. } | MirStmtKind::BorrowRef { to: name, .. } | MirStmtKind::Move { to: name, .. } = &s.kind {
            if early_reads.contains(name) {
                early.insert(name.clone());
            }
            // a constant's statement runs no code
            if known.get(name).is_some_and(|(i, _)| *i == at) {
                continue;
            }
        }
        names(s, &mut pending);
        if !runs {
            crate::mir_expr::each_stmt_expr(s, &mut |e| runs |= !runs_no_code(e, &texts));
            if !runs {
                continue;
            }
            for m in stmts {
                if matches!(m.kind, MirStmtKind::ClassDef(_) | MirStmtKind::EnumDef(_) | MirStmtKind::OperatorDef { .. }) {
                    names(m, &mut pending);
                }
                if let MirStmtKind::FuncDef(f) = &m.kind {
                    if exports && f.is_export {
                        pending.push(f.name.clone());
                    }
                }
            }
        }
        while let Some(n) = pending.pop() {
            if early_reads.insert(n.clone()) {
                if let Some(f) = funcs.get(n.as_str()) {
                    names(f, &mut pending);
                }
            }
        }
    }
    early
}

/// The functions among `none` (top-level ones that return none) whose
/// result nothing uses: every mention of the name is a statement that calls
/// it, or the C wrapper of an exported one. `main`'s goes to the runtime.
pub(crate) fn statement_only(stmts: &[crate::mir::MirStmt], none: &std::collections::HashSet<String>) -> std::collections::HashSet<String> {
    use crate::mir::{MirExprKind as K, MirStmtKind as S};
    let mut mentions: std::collections::HashMap<&str, i64> = none.iter().map(|n| (n.as_str(), 0)).collect();
    mentions.remove("main");
    let mut count = |n: &str, by: i64| {
        if let Some(c) = mentions.get_mut(n) {
            *c += by;
        }
    };
    for s in stmts {
        crate::mir_expr::each_stmt_expr(s, &mut |e| match &e.kind {
            K::Name(n) | K::Move { name: n } | K::ClosureNew { func: n, .. } => count(n, 1),
            _ => {}
        });
        crate::mir_expr::each_stmt(s, &mut |s| match &s.kind {
            S::Expr { expr } => {
                if let K::Call { func, .. } = &expr.kind {
                    if let K::Name(n) = &func.kind {
                        count(n, -1);
                    }
                }
            }
            S::BorrowRef { from, .. } | S::Move { from, .. } => count(from, 1),
            _ => {}
        });
    }
    mentions.into_iter().filter(|(_, c)| *c == 0).map(|(n, _)| n.to_string()).collect()
}

/// The top-level bindings without `var` to a constant expression (`fold`),
/// each name bound once in the program's top level, its nested blocks
/// included: the place of the statement in `top` and the value's literal.
/// An expression may name the constants bound above it.
fn constants(top: &[crate::mir::MirStmt]) -> std::collections::HashMap<String, (usize, crate::mir::MirExpr)> {
    let mut bound: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for s in top {
        top_bindings(s, &mut |n| *bound.entry(n.to_string()).or_default() += 1);
    }
    let mut known: std::collections::HashMap<String, (usize, crate::mir::MirExpr)> = std::collections::HashMap::new();
    for (at, s) in top.iter().enumerate() {
        if let Some((name, false, e)) = constant_binding(s, &known) {
            if bound.get(name) == Some(&1) {
                known.insert(name.clone(), (at, e));
            }
        }
    }
    known
}

/// A statement that binds a name to a constant expression, or to a constant
/// by its name (`LAST = K`, a borrow in the MIR): the name, whether it is a
/// `var`, the value's literal.
fn constant_binding<'a>(s: &'a crate::mir::MirStmt, known: &std::collections::HashMap<String, (usize, crate::mir::MirExpr)>) -> Option<(&'a String, bool, crate::mir::MirExpr)> {
    use crate::mir::MirStmtKind;
    let of = |n: &str| known.get(n).map(|(_, e)| e);
    match &s.kind {
        MirStmtKind::Let { mutable, name, value } => Some((name, *mutable, fold(value, &of)?)),
        MirStmtKind::BorrowRef { mutable, from, to } | MirStmtKind::Move { mutable, from, to } => Some((to, *mutable, of(from)?.clone())),
        _ => None,
    }
}

/// The call `static_regions` makes of a `static_alloc`: the memory's bytes,
/// its alignment, its number in the program, all literals.
pub(crate) const STATIC_REGION: &str = "__static_region";

/// The largest alignment of a `static_alloc`: a 2 MB block of a page table.
pub(crate) const STATIC_ALIGN_MAX: i64 = 2 << 20;

/// The largest `static_alloc`, in bytes: the code reaches its data within
/// 2 GB on every target.
pub(crate) const STATIC_BYTES_MAX: i64 = 1 << 30;

/// The memory of a `static_alloc` as lowered (STATIC_REGION): its bytes,
/// its alignment, its number.
pub(crate) fn static_region(e: &crate::mir::MirExpr) -> Option<(i64, i64, i64)> {
    use crate::mir::MirExprKind as K;
    let K::Call { func, args, .. } = &e.kind else { return None };
    if !matches!(&func.kind, K::Name(f) if f == STATIC_REGION) {
        return None;
    }
    let int = |e: &crate::mir::MirExpr| if let K::Int(i) = e.kind { Some(i as i64) } else { None };
    let [bytes, align, at] = args.as_slice() else { return None };
    Some((int(bytes)?, int(align)?, int(at)?))
}

/// The width and the natural alignment of a `ptr[T]`'s values, when T is
/// one `static_alloc` takes: a type whose value memory holds itself, zeros
/// among them. A box type's memory holds references, and a zeroed one is
/// none of its values.
fn static_elem(t: &crate::check::Type) -> Result<(i64, i64), String> {
    use crate::check::{fmt_type, Type};
    use crate::num::Num;
    match t {
        Type::Int | Type::Float | Type::Bool | Type::Char | Type::Ptr(_) => Ok((8, 8)),
        Type::Num(k) if !matches!(k, Num::F16 | Num::BF16) => Ok((k.bytes() as i64, k.bytes() as i64)),
        Type::Simd(lane, _) if !matches!(**lane, Type::Num(Num::F16 | Num::BF16)) => match (static_elem(lane), ptr_elem(t)) {
            (Ok((_, align)), Ok((_, width))) => Ok((width, align)),
            _ => Err(format!("`static_alloc` of a `ptr[{}]`: its width is not known", fmt_type(t))),
        },
        t if c_layout_size(t).is_some() => Ok(c_layout_size(t).unwrap_or_default()),
        Type::Var(_) | Type::Any => Err("the element type of this `static_alloc` is not known: annotate the binding (`NAME: ptr[uint64] = static_alloc(512)`)".to_string()),
        Type::Num(_) | Type::Simd(..) => Err(format!("a `ptr[{}]` is not supported in the compiled modes yet", fmt_type(t))),
        t => Err(format!(
            "`static_alloc` starts as zeros, which are no `{}`: T is int, float, bool, char, float32, an integer of a fixed width, a ptr, a simd or a `@c_layout` class\n  help: `alloc(n)`, inside `unsafe`, makes memory for any type while the program runs",
            fmt_type(t)
        )),
    }
}

/// Every `static_alloc` (std.ptr) of the program made the call of
/// STATIC_REGION: its size and alignment folded, its element type one it
/// takes. The checker keeps them to the values of top-level bindings.
pub(crate) fn static_regions(m: &mut crate::mir::MirModule) -> Result<(), (String, crate::lexer::Span)> {
    use crate::check::Type;
    use crate::mir::{MirExpr, MirExprKind as K, MirStmtKind};
    let own = |s: &crate::mir::MirStmt| matches!(&s.kind, MirStmtKind::FuncDef(f) if f.name == "static_alloc");
    // (a name bound again is assigned)
    let call = |s: &crate::mir::MirStmt| {
        matches!(&s.kind, MirStmtKind::Let { value: MirExpr { kind: K::Call { func, .. }, .. }, .. } | MirStmtKind::Assign { value: MirExpr { kind: K::Call { func, .. }, .. }, .. }
            if matches!(&func.kind, K::Name(f) if f == "static_alloc"))
    };
    if !m.stmts.iter().any(call) || m.stmts.iter().any(own) {
        return Ok(());
    }
    let known = constants(&m.stmts);
    let mut number = 0;
    for at in 0..m.stmts.len() {
        if !call(&m.stmts[at]) {
            continue;
        }
        let (MirStmtKind::Let { value, .. } | MirStmtKind::Assign { value, .. }) = &mut m.stmts[at].kind else { unreachable!() };
        let K::Call { func, args, keywords } = &mut value.kind else { unreachable!() };
        let constant = |e: &MirExpr, what: &str| match fold(e, &|n| known.get(n).filter(|(i, _)| *i < at).map(|(_, e)| e)).map(|e| e.kind) {
            Some(K::Int(i)) => Ok(i as i64),
            _ => Err((format!("`static_alloc`'s {} is a constant expression: a literal, a module constant bound above, arithmetic on these", what), e.span)),
        };
        let elem = match value.ty.as_ref().map(strip_qual) {
            Some(Type::Ptr(t)) => static_elem(strip_qual(t)),
            _ => static_elem(&Type::Any),
        };
        let (width, natural) = elem.map_err(|e| (e, value.span))?;
        let n = constant(&args[0], "number of values")?;
        if n < 1 {
            return Err((format!("`static_alloc({})`: the number of values is at least 1", n), args[0].span));
        }
        let align = match args.get(1).or(keywords.first().map(|(_, a)| a)) {
            None => natural,
            Some(a) => {
                let align = constant(a, "alignment")?;
                let why = if align < 1 || align & (align - 1) != 0 {
                    "a power of two".to_string()
                } else if align < natural {
                    format!("at least {}, the width its values are aligned to", natural)
                } else if align > STATIC_ALIGN_MAX {
                    format!("at most {} (2 MB)", STATIC_ALIGN_MAX)
                } else {
                    String::new()
                };
                if !why.is_empty() {
                    return Err((format!("`static_alloc`'s alignment is {}, not {}", why, align), a.span));
                }
                align
            }
        };
        let bytes = n.checked_mul(width).filter(|b| *b <= STATIC_BYTES_MAX);
        let Some(bytes) = bytes else {
            return Err((format!("`static_alloc({})` of values of {} bytes: it holds at most {} bytes (1 GB)", n, width, STATIC_BYTES_MAX), args[0].span));
        };
        let span = value.span;
        let int = |i: i64| MirExpr { kind: K::Int(i as i128), ty: Some(Type::Int), span };
        func.kind = K::Name(STATIC_REGION.to_string());
        *args = vec![int(bytes), int(align), int(number)];
        keywords.clear();
        number += 1;
    }
    Ok(())
}

/// What a global that is initialised data holds (static_globals).
#[derive(Clone, Debug)]
pub(crate) enum StaticValue {
    /// a scalar's bits
    Bits(i64),
    /// the address of a `static_alloc`'s memory: its bytes, its alignment,
    /// its number
    Region(i64, i64, i64),
}

/// A program without an operating system: the scalar globals (and the
/// `ptr[T]` ones) that are initialised data, with the place in `top` of the
/// declaration and the value. The declaration is the name's first
/// binding, a top-level statement of its own, to a constant expression,
/// `null()` or a `static_alloc`. The data is its value: the statement
/// stores nothing, or it would undo what a function called before it has
/// stored (`malloc`, which the initialization calls ahead of the top-level
/// statements). A later binding of the name is an assignment.
pub(crate) fn static_globals(top: &[crate::mir::MirStmt]) -> std::collections::HashMap<String, (usize, StaticValue)> {
    if build_ctx().boot_code { constant_globals(top) } else { Default::default() }
}

/// With an operating system: the names among those whose binding has run
/// before any code that reads them, whatever that code is.
pub(crate) fn always_set(stmts: &[crate::mir::MirStmt], top: &[crate::mir::MirStmt]) -> std::collections::HashSet<String> {
    let early = bound_early(stmts, top, &constants(top), true);
    constant_globals(top).into_keys().filter(|n| !early.contains(n)).collect()
}

fn constant_globals(top: &[crate::mir::MirStmt]) -> std::collections::HashMap<String, (usize, StaticValue)> {
    use crate::check::Type;
    use crate::mir::{MirExprKind as K, MirStmtKind};
    let mut out = std::collections::HashMap::new();
    let known = constants(top);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (at, s) in top.iter().enumerate() {
        let null = |value: &crate::mir::MirExpr| matches!((&value.kind, value.ty.as_ref().map(strip_qual)), (K::Call { func, args, .. }, Some(Type::Ptr(_))) if args.is_empty() && matches!(&func.kind, K::Name(f) if f == "null"));
        let bound = match &s.kind {
            MirStmtKind::Let { name, value, .. } if null(value) => Some((name, StaticValue::Bits(0))),
            MirStmtKind::Let { name, value, .. } if static_region(value).is_some() => static_region(value).map(|(bytes, align, at)| (name, StaticValue::Region(bytes, align, at))),
            _ => constant_binding(s, &known).and_then(|(name, _, e)| Some((name, StaticValue::Bits(table_elem_bits(&e, e.ty.as_ref()?)?)))),
        };
        if let Some((name, value)) = bound.filter(|(n, _)| !seen.contains(*n)) {
            out.insert(name.clone(), (at, value));
        }
        top_bindings(s, &mut |n| {
            seen.insert(n.to_string());
        });
    }
    out
}

/// A constant expression's value, as the literal of its type: a literal of
/// a scalar type, a constant bound above (`known`), and on these the
/// arithmetic, bitwise and shift operators, the comparisons, `-`, `+`, `~`
/// and the numeric conversions `converted_literal` takes. The value is the
/// one the running program computes (src/num.rs, the operators of every
/// mode). None for the rest: a class's operator, and an operation that
/// panics (an overflow, a division by zero, a shift out of range), which
/// the program runs into at its place; and a NaN, whose sign is the
/// processor's.
fn fold<'a>(e: &crate::mir::MirExpr, known: &dyn Fn(&str) -> Option<&'a crate::mir::MirExpr>) -> Option<crate::mir::MirExpr> {
    use crate::ast::{BinOp, CompOp, UnOp};
    use crate::check::Type;
    use crate::mir::MirExprKind as K;
    use crate::num;
    let ty = strip_qual(e.ty.as_ref()?);
    let made = |kind: K| Some(crate::mir::MirExpr { kind, ty: e.ty.clone(), span: e.span });
    let float = |f: f64| if f.is_nan() { None } else { made(K::Float(f)) };
    let num_float = |k: num::Num, f: f64| if f.is_nan() { None } else { made(K::NumLit(k, f.to_bits() as i64)) };
    let int = |i: i64| made(K::Int(i as i128));
    // a literal, a negated one: at its type
    if let Some(bits) = table_elem_bits(e, ty) {
        return match ty {
            Type::Int => int(bits),
            Type::Float => float(f64::from_bits(bits as u64)),
            Type::Num(k) if k.is_float() => num_float(*k, f64::from_bits(bits as u64)),
            Type::Num(k) => made(K::NumLit(*k, bits)),
            _ => Some(e.clone()),
        };
    }
    // an integer constant's value, and one at the type `ty`
    let whole = |k: &K| match k {
        K::Int(i) => Some(*i),
        K::NumLit(k, b) if k.is_int() => Some(k.value(*b)),
        _ => None,
    };
    match &e.kind {
        K::Name(n) => known(n).filter(|v| v.ty.as_ref().map(strip_qual) == Some(ty)).and_then(|v| made(v.kind.clone())),
        K::Call { func, args, .. } if matches!((&func.kind, &args[..]), (K::Name(f), [_]) if num::wrapping_target(f).is_some()) => {
            let v = whole(&fold(&args[0], known)?.kind)?;
            match ty {
                Type::Num(k) if k.is_int() => made(K::NumLit(*k, k.wrap(v))),
                _ => int(num::Num::U64.wrap(v)),
            }
        }
        K::Call { func, args, .. } if matches!(&func.kind, K::Attr { name, .. } if name == "swap_bytes") && args.is_empty() => {
            let K::Attr { value, .. } = &func.kind else { unreachable!() };
            match fold(value, known)?.kind {
                K::Int(i) => int((i as i64).swap_bytes()),
                K::NumLit(k, b) if k.is_int() => made(K::NumLit(k, k.swap_bytes(b))),
                _ => None,
            }
        }
        K::UnaryOp { op, e: x } => match (op, &fold(x, known)?.kind, ty) {
            (UnOp::Pos, v, _) => made(v.clone()),
            (UnOp::Neg, K::Int(i), Type::Int) => int((*i as i64).checked_neg()?),
            (UnOp::Neg, K::Float(f), Type::Float) => float(-f),
            (UnOp::Neg, K::NumLit(k, b), Type::Num(_)) if k.is_float() => num_float(*k, -f64::from_bits(*b as u64)),
            (UnOp::Neg, K::NumLit(k, b), Type::Num(_)) => made(K::NumLit(*k, k.fit(-k.value(*b))?)),
            (UnOp::BitNot, K::Int(i), Type::Int) => int(!(*i as i64)),
            (UnOp::BitNot, K::NumLit(k, b), Type::Num(_)) if k.is_int() => made(K::NumLit(*k, k.wrap(!k.value(*b)))),
            _ => None,
        },
        K::BinOp { op, l, r } => {
            let shift = matches!(op, BinOp::Shl | BinOp::Shr);
            match (&fold(l, known)?.kind, &fold(r, known)?.kind, ty) {
                (K::Int(a), K::Int(b), Type::Int) => int(num::i64_op(*op, *a as i64, *b as i64).ok()?),
                (K::Int(a), K::NumLit(j, b), Type::Int) if shift && j.is_int() => int(num::i64_op(*op, *a as i64, i64::try_from(j.value(*b)).ok()?).ok()?),
                (K::NumLit(k, a), K::Int(n), Type::Num(t)) if shift && k == t && k.is_int() => made(K::NumLit(*k, num::shift(*k, *op == BinOp::Shl, *a, *n).ok()?)),
                (K::NumLit(k, a), K::NumLit(j, b), Type::Num(t)) if shift && k == t && k.is_int() && j.is_int() => made(K::NumLit(*k, num::shift(*k, *op == BinOp::Shl, *a, j.value(*b)).ok()?)),
                (K::NumLit(k, a), K::NumLit(j, b), Type::Num(t)) if k == j && k == t && k.is_int() => made(K::NumLit(*k, num::int_op(*k, *op, *a, *b).ok()?)),
                (K::NumLit(k, a), K::NumLit(j, b), Type::Num(t)) if k == j && k == t => num_float(*k, num::float_op(*k, *op, f64::from_bits(*a as u64), f64::from_bits(*b as u64))?),
                (K::Float(a), K::Float(b), Type::Float) => float(match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a * b,
                    BinOp::Div => a / b,
                    BinOp::FloorDiv => num::float_floor_div(*a, *b),
                    BinOp::Mod => num::float_mod(*a, *b),
                    BinOp::Pow => num::float_pow(*a, *b),
                    _ => return None,
                }),
                _ => None,
            }
        }
        K::Compare { ops, operands } if *ty == Type::Bool => {
            let xs = operands.iter().map(|x| fold(x, known)).collect::<Option<Vec<_>>>()?;
            let mut all = true;
            for (op, pair) in ops.iter().zip(xs.windows(2)) {
                let order = match (&pair[0].kind, &pair[1].kind) {
                    (K::Int(a), K::Int(b)) => a.cmp(b),
                    (K::Char(a), K::Char(b)) => a.cmp(b),
                    (K::Bool(a), K::Bool(b)) => a.cmp(b),
                    (K::Float(a), K::Float(b)) => a.partial_cmp(b)?,
                    (K::NumLit(k, a), K::NumLit(j, b)) if k == j && k.is_int() => k.value(*a).cmp(&k.value(*b)),
                    (K::NumLit(k, a), K::NumLit(j, b)) if k == j => f64::from_bits(*a as u64).partial_cmp(&f64::from_bits(*b as u64))?,
                    _ => return None,
                };
                all &= match op {
                    CompOp::Eq => order.is_eq(),
                    CompOp::NotEq => order.is_ne(),
                    CompOp::Lt => order.is_lt(),
                    CompOp::LtEq => order.is_le(),
                    CompOp::Gt => order.is_gt(),
                    CompOp::GtEq => order.is_ge(),
                    _ => return None,
                };
            }
            made(K::Bool(all))
        }
        K::Call { func, args, keywords } if args.len() == 1 && keywords.is_empty() => {
            let kind = K::Call { func: func.clone(), args: vec![fold(&args[0], known)?], keywords: Vec::new() };
            converted_literal(&crate::mir::MirExpr { kind, ty: e.ty.clone(), span: e.span })
        }
        _ => None,
    }
}

/// A builtin numeric conversion of a literal (`uint64(0x8000000000000000)`,
/// `int32(-1)`, `float32(1.5)`, `float(3)`), when its value is in the
/// type's range: the literal of the conversion's type, which runs no code
/// (runs_no_code) and folds as a constant (fold). An integer
/// to an integer type in its range, an integer or a float to a float
/// type (rounded to it, as the literal of that type is); a float to an
/// integer type, a value out of range and a program's own function of
/// the name stay calls.
pub(crate) fn converted_literal(e: &crate::mir::MirExpr) -> Option<crate::mir::MirExpr> {
    use crate::check::Type;
    use crate::mir::MirExprKind as K;
    let K::Call { func, args, keywords } = &e.kind else { return None };
    let K::Name(conv) = &func.kind else { return None };
    if args.len() != 1 || !keywords.is_empty() {
        return None;
    }
    // the call's type is the conversion's: a program's own `uint64`
    // returning another type is not folded
    let t = strip_qual(e.ty.as_ref()?);
    match (conv.as_str(), t) {
        ("int", Type::Int) | ("float", Type::Float) => {}
        (n, Type::Num(k)) if k.name() == n => {}
        _ => return None,
    }
    enum Lit {
        I(i128),
        F(f64),
    }
    let lit = |x: &crate::mir::MirExpr| match &x.kind {
        K::Int(i) => Some(Lit::I(*i)),
        K::Float(f) => Some(Lit::F(*f)),
        K::NumLit(k, b) if k.is_int() => Some(Lit::I(k.value(*b))),
        K::NumLit(_, b) => Some(Lit::F(f64::from_bits(*b as u64))),
        _ => None,
    };
    let a = &args[0];
    let v = match &a.kind {
        K::UnaryOp { op: crate::ast::UnOp::Neg, e: x } => match lit(x)? {
            Lit::I(i) => Lit::I(-i),
            Lit::F(f) => Lit::F(-f),
        },
        _ => lit(a)?,
    };
    let kind = match (t, v) {
        (Type::Int, Lit::I(i)) => K::Int(i64::try_from(i).ok()? as i128),
        // an int exactly a double
        (Type::Float, Lit::I(i)) if (i as f64) as i128 == i => K::Float(i as f64),
        (Type::Float, Lit::F(f)) => K::Float(f),
        (Type::Num(k), Lit::I(i)) if k.is_int() => K::NumLit(*k, k.fit(i)?),
        (Type::Num(k), Lit::I(i)) if (i as f64) as i128 == i => K::NumLit(*k, k.round(i as f64).to_bits() as i64),
        (Type::Num(k), Lit::F(f)) if k.is_float() => K::NumLit(*k, k.round(f).to_bits() as i64),
        _ => return None,
    };
    Some(crate::mir::MirExpr { kind, ty: e.ty.clone(), span: e.span })
}

/// A top-level table: a binding to a list literal of scalar constants, or
/// to a constant text's characters or bytes, that nothing changes (global_tables). `NAME[i]` is a load from its
/// elements as module data and `len(NAME)` its length; the list value
/// is still made by the binding's statement, for every other use.
#[derive(Clone, Debug)]
pub(crate) struct GlobalTable {
    /// the elements, each at its width (a `ptr[T]`'s memory: ptr_elem),
    /// little-endian
    pub bytes: Vec<u8>,
    pub width: i64,
    pub len: i64,
    /// an element's representation in a register
    pub repr: Repr,
    /// code may run before the binding's statement (a call in an
    /// earlier top-level statement): a read tests the global's set flag
    /// first, for the runtime's NameError
    pub early: bool,
}

/// The largest table taken, in bytes of data (64K ints): a larger one
/// stays a list only.
pub(crate) const TABLE_MAX_BYTES: usize = 1 << 19;

/// An element's bits at its type, when it is a literal of that type
/// (`literal_num` gave a fixed-width literal its type, an int a float
/// context its float): its payload as a register holds it.
fn table_elem_bits(e: &crate::mir::MirExpr, t: &crate::check::Type) -> Option<i64> {
    use crate::check::Type;
    use crate::mir::MirExprKind as K;
    let neg = match &e.kind {
        K::UnaryOp { op: crate::ast::UnOp::Neg, e } => Some(&e.kind),
        _ => None,
    };
    match (strip_qual(t), &e.kind) {
        (Type::Int, K::Int(i)) => i64::try_from(*i).ok(),
        // (-i64::MIN's literal overflows: not a constant)
        (Type::Int, _) => match neg {
            Some(K::Int(i)) if *i >= 0 && *i <= i64::MAX as i128 => Some(-(*i as i64)),
            _ => None,
        },
        (Type::Float, K::Float(f)) => Some(f.to_bits() as i64),
        (Type::Float, _) => match neg {
            Some(K::Float(f)) => Some((-*f).to_bits() as i64),
            _ => None,
        },
        (Type::Bool, K::Bool(b)) => Some(*b as i64),
        (Type::Char, K::Char(c)) => Some(*c as i64),
        (Type::Num(k), K::NumLit(k2, bits)) if k == k2 => Some(*bits),
        (Type::Num(k), _) => match neg {
            Some(K::NumLit(k2, bits)) if k == k2 && k.is_float() => Some((-f64::from_bits(*bits as u64)).to_bits() as i64),
            Some(K::NumLit(k2, bits)) if k == k2 && k.is_signed() => k.fit(-k.value(*bits)),
            _ => None,
        },
        _ => None,
    }
}

/// The top-level tables (GlobalTable): a binding without `var` to a
/// list literal of 1 to TABLE_MAX_BYTES / width constant expressions
/// (`fold`) of one scalar type (int, float, bool, char, a fixed-width type
/// but float16 and bfloat16), or to one repeated (`[7] * 64`), or to the
/// characters or bytes of a constant text (TextFuncs::table), bound once, whose name the whole program uses only to
/// read: as the list of an element read (`__list_get__T`, `__list_len__T`
/// and the reads a versioned loop hoists), or passed to a function's
/// shared parameter that its body uses the same way (followed through
/// the calls). The borrow checker refuses a change of a non-`var`
/// global in any function body, but the scan does not rest on it: a use
/// that could change the list (a mutating method, a `var` or `own`
/// argument, a store, a move, an alias, a capture), or that the checker
/// does not see through (`unsafe` code, a foreign function), keeps it a
/// list.
pub(crate) fn global_tables(stmts: &[crate::mir::MirStmt], top: &[crate::mir::MirStmt]) -> std::collections::HashMap<String, GlobalTable> {
    use crate::mir::MirStmtKind;
    use std::collections::{HashMap, HashSet};
    // the candidates: bound once, by a top-level statement of their own,
    // to such a literal (every name the top level binds counted, in its
    // nested blocks too)
    let mut bound: HashMap<String, usize> = HashMap::new();
    for s in top {
        top_bindings(s, &mut |n| *bound.entry(n.to_string()).or_default() += 1);
    }
    let known = constants(top);
    let texts = TextFuncs::new(stmts);
    let mut cands = table_candidates(top, &bound, &known, &texts, TABLE_MAX_BYTES).0;
    // (an empty list literal stays a list; an empty text's elements are a
    // table)
    cands.retain(|_, (at, t)| t.len > 0 || matches!(&top[*at].kind, MirStmtKind::Let { value, .. } if texts.of(value).is_some()));
    if cands.is_empty() {
        return HashMap::new();
    }
    // the program's functions by name (and whether the runtime library's),
    // to follow a table into a callee
    let mut funcs: HashMap<&str, (&crate::mir::MirFunc, bool)> = HashMap::new();
    for s in stmts {
        if let MirStmtKind::FuncDef(f) = &s.kind {
            // (an instance's statement is not in its source: its body is)
            let library = f.name.starts_with("__") && f.body.stmts.first().is_some_and(|b| library_index_of_file(b.span.file).is_some());
            funcs.insert(f.name.as_str(), (f, library));
        }
    }
    // every use of a name: the whole program's for the candidates (one
    // scan), then a callee's body for a parameter a table was passed to
    let names: HashSet<&str> = cands.keys().map(|n| n.as_str()).collect();
    let mut scan = TableScan { names: &names, funcs: &funcs, bad: HashSet::new(), passes: Vec::new() };
    for (at, s) in top.iter().enumerate() {
        // (the table's own binding)
        if matches!(&s.kind, MirStmtKind::Let { name, .. } if cands.get(name).is_some_and(|(a, _)| *a == at)) {
            continue;
        }
        scan.stmt(s);
    }
    for s in stmts {
        if matches!(s.kind, MirStmtKind::FuncDef(_) | MirStmtKind::ClassDef(_) | MirStmtKind::EnumDef(_) | MirStmtKind::OperatorDef { .. }) {
            scan.stmt(s);
        }
    }
    let mut bad: HashSet<String> = scan.bad;
    // the statements of the constants and the tables run no code
    let quiet: HashSet<usize> = known.values().map(|(i, _)| *i).chain(cands.values().map(|(i, _)| *i)).collect();
    // (function, parameter, the table), each followed once
    let mut work: Vec<(String, String, String)> = scan.passes.into_iter().map(|(n, f, p)| (f, p, n)).collect();
    let mut done: HashSet<(String, String, String)> = HashSet::new();
    while let Some((f, p, table)) = work.pop() {
        if bad.contains(&table) || !done.insert((f.clone(), p.clone(), table.clone())) {
            continue;
        }
        let Some((func, _)) = funcs.get(f.as_str()) else {
            bad.insert(table);
            continue;
        };
        let names: HashSet<&str> = [p.as_str()].into_iter().collect();
        let mut scan = TableScan { names: &names, funcs: &funcs, bad: HashSet::new(), passes: Vec::new() };
        for s in &func.body.stmts {
            scan.stmt(s);
        }
        if !scan.bad.is_empty() {
            bad.insert(table);
            continue;
        }
        work.extend(scan.passes.into_iter().map(|(_, g, q)| (g, q, table.clone())));
    }
    cands.retain(|n, _| !bad.contains(n));
    // code that may run before a table's binding: a call in a top-level
    // statement before it (a function reads the table there: the
    // interpreter's NameError, kept). Without one, no value with a drop
    // method exists yet either. Without an operating system the elements
    // are there from the start (static_globals).
    let mut out = HashMap::new();
    let early = build_ctx().promises.then(|| bound_early(stmts, top, &known, true));
    for (n, (at, mut t)) in cands {
        t.early = !build_ctx().boot_code && top[..at].iter().enumerate().any(|(i, s)| {
            if quiet.contains(&i) {
                return false;
            }
            let mut runs = false;
            crate::mir_expr::each_stmt_expr(s, &mut |e| runs |= !runs_no_code(e, &texts));
            runs
        });
        if let Some(early) = &early {
            t.early &= early.contains(&n);
        }
        out.insert(n, t);
    }
    out
}

/// The top level's bindings to a constant table (global_tables) of at most
/// `most` bytes, an empty one among them, each with its statement's place;
/// and its constant texts.
fn table_candidates<'a>(
    top: &'a [crate::mir::MirStmt],
    bound: &std::collections::HashMap<String, usize>,
    known: &std::collections::HashMap<String, (usize, crate::mir::MirExpr)>,
    texts: &TextFuncs,
    most: usize,
) -> (std::collections::HashMap<String, (usize, GlobalTable)>, std::collections::HashMap<&'a str, &'a str>) {
    use crate::mir::MirStmtKind;
    use std::collections::HashMap;
    let mut strs: HashMap<&str, &str> = HashMap::new();
    let mut cands: HashMap<String, (usize, GlobalTable)> = HashMap::new();
    for (at, s) in top.iter().enumerate() {
        match &s.kind {
            MirStmtKind::Let { mutable: false, name, value } if bound.get(name) == Some(&1) => {
                if let crate::mir::MirExprKind::Str(text) = &value.kind {
                    strs.insert(name, text);
                }
                let table = table_of(value, &|n| known.get(n).filter(|(i, _)| *i < at).map(|(_, e)| e), most);
                if let Some(t) = table.or_else(|| texts.table(value, &strs, most)) {
                    cands.insert(name.clone(), (at, t));
                }
            }
            // a text's constant by another name (`TITLE = NAME`)
            MirStmtKind::BorrowRef { mutable: false, from, to } | MirStmtKind::Move { mutable: false, from, to } if bound.get(to) == Some(&1) => {
                if let Some(text) = strs.get(from.as_str()).copied() {
                    strs.insert(to, text);
                }
            }
            _ => {}
        }
    }
    (cands, strs)
}

/// The call `table_addresses` makes of a `ptr_of(NAME)`: the name, a string.
pub(crate) const TABLE_PTR: &str = "__table_ptr";

/// Every `ptr_of(NAME)` (std.ptr) of the program made the call of
/// TABLE_PTR, and the memory of the table it names, whatever its size, noted
/// in the module. An empty one has room for a value, zeros, for an address
/// of its own. The checker keeps the argument to a binding without `var`
/// of the top level: here its value is a constant one.
pub(crate) fn table_addresses(m: &mut crate::mir::MirModule, types: Option<&crate::check::ExprTypes>) -> Result<(), (String, crate::lexer::Span)> {
    use crate::check::Type;
    use crate::mir::{MirExpr, MirExprKind as K};
    let Some(calls) = types.map(|t| &t.table_ptrs).filter(|c| !c.is_empty()) else { return Ok(()) };
    let named = |e: &MirExpr| match &e.kind {
        K::Call { func, args, .. } if calls.contains(&e.span) && matches!(&func.kind, K::Name(f) if f == "ptr_of") => match args.as_slice() {
            [MirExpr { kind: K::Name(n), .. }] => Some(n.clone()),
            _ => None,
        },
        _ => None,
    };
    let mut asked: Vec<(String, crate::lexer::Span)> = Vec::new();
    crate::mir_expr::each_expr(m, &mut |e| asked.extend(named(e).map(|n| (n, e.span))));
    let mut tables: std::collections::HashMap<String, Vec<u8>> = Default::default();
    {
        let mut bound = std::collections::HashMap::new();
        for s in &m.stmts {
            top_bindings(s, &mut |n| *bound.entry(n.to_string()).or_default() += 1);
        }
        let (lists, strs) = table_candidates(&m.stmts, &bound, &constants(&m.stmts), &TextFuncs::or_builtin(&m.stmts), STATIC_BYTES_MAX as usize);
        for (n, at) in asked {
            let (mut bytes, width) = match (lists.get(&n), strs.get(n.as_str())) {
                (Some((_, t)), _) => (t.bytes.clone(), t.width),
                (None, Some(text)) => (text.as_bytes().to_vec(), 1),
                (None, None) => {
                    let shown = crate::interp::shown_name(&n);
                    if !bound.contains_key(&n) {
                        return Err((format!("`ptr_of({0})`: `{0}` is of an earlier input: take a table's address in the input that binds it", shown), at));
                    }
                    return Err((
                        format!(
                            "`ptr_of({0})`: `{0}` is no constant table, its value is made while the program runs\n  help: a table is bound once, by a statement of the module's top level itself, to a list of constant numbers, bools or chars (or one repeated: `[0] * 64`), a string literal, `list(\"...\")`, `encode_utf8(\"...\")`, `embed_str(\"path\")` or `embed_bytes(\"path\")`",
                            shown
                        ),
                        at,
                    ));
                }
            };
            if bytes.is_empty() {
                bytes = vec![0; width as usize];
            }
            tables.insert(n, bytes);
        }
    }
    fn rewrite(e: &mut MirExpr, named: &dyn Fn(&MirExpr) -> Option<String>) {
        if let Some(n) = named(e) {
            let K::Call { func, args, .. } = &mut e.kind else { unreachable!() };
            func.kind = K::Name(TABLE_PTR.to_string());
            args[0].kind = K::Str(n);
            args[0].ty = Some(Type::Str);
            return;
        }
        e.children_mut().into_iter().for_each(|c| rewrite(c, named));
    }
    crate::mir_expr::each_expr_mut(m, &mut |e| rewrite(e, &named));
    m.tables = tables;
    Ok(())
}

/// Each name a top-level statement binds, in its nested blocks too.
fn top_bindings(s: &crate::mir::MirStmt, f: &mut dyn FnMut(&str)) {
    use crate::mir::{MirExprKind as E, MirStmtKind as K};
    let block = |b: &crate::mir::MirBlock, f: &mut dyn FnMut(&str)| b.stmts.iter().for_each(|s| top_bindings(s, f));
    match &s.kind {
        K::Let { name, .. } | K::LetUnwrap { name, .. } | K::Del { name } => f(name),
        K::BorrowRef { to, .. } | K::Move { to, .. } => f(to),
        K::Assign { target, .. } | K::AugAssign { target, .. } => {
            if let E::Name(n) = &target.kind {
                f(n);
            }
        }
        K::If { body, elifs, orelse, .. } => {
            block(body, f);
            elifs.iter().for_each(|(_, b)| block(b, f));
            if let Some(b) = orelse {
                block(b, f);
            }
        }
        K::For { targets, body, .. } => {
            targets.iter().for_each(|t| f(t));
            block(body, f);
        }
        K::While { body, .. } | K::Block { block: body } | K::Unsafe { body } => block(body, f),
        K::Try { body, handlers, orelse, finally } => {
            block(body, f);
            for h in handlers {
                if let Some(n) = &h.name {
                    f(n);
                }
                block(&h.body, f);
            }
            for b in [orelse, finally].into_iter().flatten() {
                block(b, f);
            }
        }
        _ => {}
    }
}

/// A list literal's table, or a repeated one's (`[7] * 64`), when its
/// elements are constant and take at most `most` bytes (global_tables).
fn table_of<'a>(value: &crate::mir::MirExpr, known: &dyn Fn(&str) -> Option<&'a crate::mir::MirExpr>, most: usize) -> Option<GlobalTable> {
    use crate::check::Type;
    use crate::mir::MirExprKind as K;
    let (elems, times) = match &value.kind {
        K::List(elems) => (elems, 1),
        K::Call { func, args, .. } if matches!(&func.kind, K::Name(f) if f.starts_with("__list_repeat__")) && args.len() == 2 => match (&args[0].kind, fold(&args[1], known)?.kind) {
            (K::List(elems), K::Int(n)) => (elems, usize::try_from(n).ok()?),
            _ => return None,
        },
        // (as the interpreter's MIR has it)
        K::BinOp { op: crate::ast::BinOp::Mul, l, r } => match (&l.kind, fold(r, known)?.kind) {
            (K::List(elems), K::Int(n)) => (elems, usize::try_from(n).ok()?),
            _ => return None,
        },
        _ => return None,
    };
    let Some(Type::List(t)) = value.ty.as_ref().map(strip_qual) else { return None };
    let t = strip_qual(t);
    if !matches!(t, Type::Int | Type::Float | Type::Bool | Type::Char | Type::Num(_)) {
        return None;
    }
    let (repr, width) = ptr_elem(t).ok()?;
    let len = elems.len().checked_mul(times)?;
    if len > most / width as usize {
        return None;
    }
    let mut bytes = Vec::with_capacity(len * width as usize);
    for e in elems {
        let bits = table_elem_bits(&fold(e, known)?, t)?;
        match t {
            // a float32's slot holds the float, its register the double
            Type::Num(crate::num::Num::F32) => bytes.extend_from_slice(&(f64::from_bits(bits as u64) as f32).to_bits().to_le_bytes()),
            _ => bytes.extend_from_slice(&bits.to_le_bytes()[..width as usize]),
        }
    }
    Some(GlobalTable { bytes: bytes.repeat(times), width, len: len as i64, repr, early: false })
}

/// The library's functions that give a text's elements as a list, among
/// those a program has: `list("…")` (`__list_from__str_char`),
/// `encode_utf8("…")` of std.crypto and `embed_bytes("path")` as lowered
/// (`__embed_bytes` of the bytes in hexadecimal). A program's own function
/// of such a name is not one.
struct TextFuncs(Vec<&'static str>);

impl TextFuncs {
    fn new(stmts: &[crate::mir::MirStmt]) -> TextFuncs {
        let mut own = vec!["__list_from__str_char", "encode_utf8", "__embed_bytes"];
        own.retain(|n| {
            stmts.iter().any(|s| matches!(&s.kind, crate::mir::MirStmtKind::FuncDef(f)
                if f.name == *n && f.body.stmts.first().is_some_and(|b| library_index_of_file(b.span.file).is_some())))
        });
        TextFuncs(own)
    }

    /// Those, and the interpreter's own functions of these names, where the
    /// program has no library: the ones nothing of the program's hides.
    fn or_builtin(stmts: &[crate::mir::MirStmt]) -> TextFuncs {
        use crate::mir::MirStmtKind as S;
        let mut own = vec!["__list_from__str_char", "list", "encode_utf8", "__embed_bytes"];
        own.retain(|n| {
            !stmts.iter().any(|s| match &s.kind {
                S::FuncDef(f) => f.name == *n && !f.body.stmts.first().is_some_and(|b| library_index_of_file(b.span.file).is_some()),
                S::Extern { fns, .. } => fns.iter().any(|f| f.name == *n),
                _ => false,
            })
        });
        TextFuncs(own)
    }

    /// The function a call names and its argument, when it is one of them.
    fn of<'a>(&self, e: &'a crate::mir::MirExpr) -> Option<(&'static str, &'a crate::mir::MirExpr)> {
        use crate::mir::MirExprKind as K;
        let K::Call { func, args, keywords } = &e.kind else { return None };
        let (K::Name(f), [text], []) = (&func.kind, args.as_slice(), keywords.as_slice()) else { return None };
        Some((self.0.iter().find(|n| *n == f)?, text))
    }

    /// The table of a text's elements (global_tables): the call's argument
    /// is a string literal, or a constant bound to one (`strs`).
    fn table(&self, value: &crate::mir::MirExpr, strs: &std::collections::HashMap<&str, &str>, most: usize) -> Option<GlobalTable> {
        use crate::check::Type;
        use crate::mir::MirExprKind as K;
        let (func, arg) = self.of(value)?;
        let text = match &arg.kind {
            K::Str(s) => s.as_str(),
            K::Name(n) => strs.get(n.as_str()).copied()?,
            _ => return None,
        };
        let (elem, bytes) = match func {
            "encode_utf8" => (Type::Num(crate::num::Num::U8), text.as_bytes().to_vec()),
            "__embed_bytes" => {
                let digit = |b: u8| (b as char).to_digit(16);
                let byte = |p: &[u8]| Some((digit(p[0])? * 16 + digit(p[1])?) as u8);
                (Type::Num(crate::num::Num::U8), text.as_bytes().chunks_exact(2).map(byte).collect::<Option<Vec<u8>>>()?)
            }
            _ => (Type::Char, text.chars().flat_map(|c| (c as i64).to_le_bytes()).collect()),
        };
        let (repr, width) = ptr_elem(&elem).ok()?;
        if bytes.len() > most {
            return None;
        }
        let len = bytes.len() as i64 / width;
        Some(GlobalTable { bytes, width, len, repr, early: false })
    }
}

/// The top level of a platform module and of what it imports is data alone:
/// nothing runs it, for the module works before the program's own starts.
/// An error for each statement that would run code.
pub(crate) fn static_top(m: &crate::mir::MirModule) -> Result<(), String> {
    use crate::mir::{MirExprKind as K, MirStmtKind as S};
    let texts = TextFuncs::new(&m.stmts);
    let mut errors = Vec::new();
    for s in m.stmts.iter().filter(|s| !crate::lexer::is_internal_file(s.span.file)) {
        let runs = match &s.kind {
            S::FuncDef(_) | S::ClassDef(_) | S::EnumDef(_) | S::TraitDef(_) | S::OperatorDef { .. } | S::Extern { .. } | S::Import { .. } | S::ImportFrom { .. } => false,
            S::Let { value, .. } => {
                let mut runs = false;
                crate::mir_expr::each_stmt_expr(s, &mut |e| runs |= !runs_no_code(e, &texts));
                runs && !matches!(&value.kind, K::Call { func, args, .. } if args.is_empty() && matches!(&func.kind, K::Name(f) if f == "null"))
            }
            S::BorrowRef { .. } | S::Move { .. } => false,
            _ => true,
        };
        if runs {
            errors.push(format!("{}:{}: error: a platform module's top level holds definitions and constant values alone: it works before the program starts, and nothing runs this statement", crate::modules::place_text(s.span), s.span.col));
        }
    }
    // (a statement written may be several here)
    errors.dedup();
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

/// Does evaluating an expression's node run none of the program's code
/// (a literal, a name, an operator on scalars or strings, a list or a
/// tuple, a text's elements as a list: TextFuncs)? A call, a method, a
/// class's operator may.
fn runs_no_code(e: &crate::mir::MirExpr, texts: &TextFuncs) -> bool {
    use crate::check::Type;
    use crate::mir::MirExprKind as K;
    let plain = |x: &crate::mir::MirExpr| matches!(x.ty.as_ref().map(strip_qual), Some(Type::Int | Type::Float | Type::Bool | Type::Char | Type::Str | Type::Num(_)));
    match &e.kind {
        K::Int(_) | K::Float(_) | K::NumLit(..) | K::Str(_) | K::Char(_) | K::Bool(_) | K::None | K::Name(_) | K::List(_) | K::Tuple(_) | K::Lambda { .. } | K::ClosureNew { .. } => true,
        K::BinOp { l, r, .. } => plain(l) && plain(r),
        K::UnaryOp { e, .. } | K::Not(e) => plain(e),
        K::Compare { operands, .. } => operands.iter().all(plain),
        K::BoolOp { values, .. } => values.iter().all(plain),
        K::Cond { .. } => true,
        K::Call { .. } => texts.of(e).is_some() || static_region(e).is_some() || converted_literal(e).is_some(),
        _ => false,
    }
}

/// The uses of some names in statements (global_tables): those that
/// only read are let through; the names used any other way are `bad`;
/// one passed to a shared parameter of the program's function is in
/// `passes` (name, function, parameter), for its body to be read the
/// same way. The runtime library's functions keep their shared
/// parameters as declared (`__list_eq`, `__fmt_list`, `__list_slice`,
/// `sum`'s: they read the list's memory unsafely, and only read it).
struct TableScan<'a> {
    names: &'a std::collections::HashSet<&'a str>,
    funcs: &'a std::collections::HashMap<&'a str, (&'a crate::mir::MirFunc, bool)>,
    bad: std::collections::HashSet<String>,
    passes: Vec<(String, String, String)>,
}

impl TableScan<'_> {
    fn name(&mut self, n: &str) {
        if self.names.contains(n) {
            self.bad.insert(n.to_string());
        }
    }

    fn block(&mut self, b: &crate::mir::MirBlock) {
        for s in &b.stmts {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &crate::mir::MirStmt) {
        use crate::mir::MirStmtKind as K;
        match &s.kind {
            K::Let { value, .. } | K::LetUnwrap { value, .. } | K::Raise { value } | K::Expr { expr: value } => self.expr(value),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            K::BorrowRef { from, .. } | K::Move { from, .. } => self.name(from),
            K::Del { name } => self.name(name),
            K::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            K::Return { value } | K::Panic { msg: value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            K::FuncDef(f) => self.block(&f.body),
            K::ClassDef(c) => c.methods.iter().for_each(|m| self.stmt(m)),
            K::EnumDef(e) => e.methods.iter().for_each(|m| self.stmt(m)),
            K::OperatorDef { body, .. } => self.block(body),
            K::If { cond, body, elifs, orelse } => {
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
            K::While { cond, body } | K::For { iter: cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            K::Try { body, handlers, orelse, finally } => {
                self.block(body);
                for h in handlers {
                    self.block(&h.body);
                }
                for b in [orelse, finally].into_iter().flatten() {
                    self.block(b);
                }
            }
            K::Block { block } | K::Unsafe { body: block } => self.block(block),
            K::CloseAtEnd { .. } | K::Break | K::Continue | K::Pass | K::Import { .. } | K::ImportFrom { .. } | K::TraitDef(_) | K::Extern { .. } => {}
        }
    }

    fn expr(&mut self, e: &crate::mir::MirExpr) {
        use crate::mir::MirExprKind as K;
        let tracked = |x: &crate::mir::MirExpr| matches!(&x.kind, K::Name(n) if self.names.contains(n.as_str()));
        match &e.kind {
            K::Name(n) => self.name(n),
            K::Move { name } => self.name(name),
            // a capture: the lifted function's body reads it by that name
            K::ClosureNew { func, captures, .. } => {
                for c in captures.iter().filter(|c| self.names.contains(c.as_str())) {
                    if self.funcs.contains_key(func.as_str()) {
                        self.passes.push((c.clone(), func.clone(), c.clone()));
                    } else {
                        self.name(c);
                    }
                }
            }
            // an element read, the length, a versioned loop's hoisted
            // reads of a list it does not store into (the loop's other
            // copy keeps any store, by name)
            K::Call { func, args, keywords }
                if keywords.is_empty()
                    && !args.is_empty()
                    && tracked(&args[0])
                    && matches!(&func.kind, K::Name(g) if TABLE_READS.iter().any(|r| g.starts_with(r))) =>
            {
                for a in &args[1..] {
                    self.expr(a);
                }
            }
            // a program function's call: a table passed to a shared
            // parameter is followed into its body
            K::Call { func, args, keywords } if matches!(&func.kind, K::Name(g) if self.funcs.contains_key(g.as_str())) => {
                let K::Name(g) = &func.kind else { unreachable!() };
                let (f, library) = self.funcs[g.as_str()];
                let params: Vec<(&str, bool)> = f
                    .params
                    .iter()
                    .filter_map(|p| match &p.kind {
                        crate::ast::ParamKind::Normal { name, ty, .. } => Some((name.as_str(), matches!(ty, Some(t) if !matches!(t, crate::ast::TypeExpr::Own(_) | crate::ast::TypeExpr::MutRef(_))))),
                        _ => None,
                    })
                    .collect();
                let pass = |s: &mut Self, a: &crate::mir::MirExpr, p: Option<&(&str, bool)>| match (&a.kind, p) {
                    (K::Name(_), Some((_, true))) if library => {}
                    (K::Name(n), Some((p, true))) if s.names.contains(n.as_str()) => s.passes.push((n.clone(), g.clone(), p.to_string())),
                    _ => s.expr(a),
                };
                for (i, a) in args.iter().enumerate() {
                    pass(self, a, params.get(i));
                }
                for (k, a) in keywords {
                    let p = params.iter().find(|(p, _)| p == k);
                    pass(self, a, p);
                }
            }
            _ => {
                for c in e.children() {
                    self.expr(c);
                }
            }
        }
    }
}

/// The library's list functions that only read their list (the first
/// argument): an element, the length, a versioned loop's checks and
/// hoisted items (`__list_rawk`, `__list_items`: the loop's slow copy
/// names the list in any store the fast one makes through them) and its
/// element reads at any index (`__list_cget`).
const TABLE_READS: &[&str] = &["__list_get__", "__list_len__", "__list_get_opt__", "__list_rawk__", "__list_items__", "__list_cget__"];

/// The storage kind char (core.c) of a collection's element, key or
/// value type: a fixed-width type's packed kind, a raw scalar's, or
/// boxed.
pub(crate) fn storage_kind(t: &crate::check::Type) -> i64 {
    use crate::check::Type;
    match t {
        Type::Num(k) => k.storage() as i64,
        Type::Int => 'i' as i64,
        Type::Float => 'f' as i64,
        Type::Bool => 'o' as i64,
        Type::Char => 'c' as i64,
        // a bare address; an `own ptr` is a box, which frees it
        Type::Ptr(_) => 'p' as i64,
        Type::Own(inner) if matches!(**inner, Type::Ptr(_)) => 'b' as i64,
        Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => storage_kind(inner),
        _ => 'b' as i64,
    }
}

/// The storage kinds of a collection type: (elements, or keys; values).
pub(crate) fn collection_kinds(t: Option<&crate::check::Type>) -> (i64, i64) {
    use crate::check::Type;
    let b = 'b' as i64;
    match t {
        Some(Type::Ref(inner)) | Some(Type::MutRef(inner)) | Some(Type::Own(inner)) => collection_kinds(Some(inner)),
        Some(Type::List(x)) | Some(Type::Set(x)) => (storage_kind(x), b),
        Some(Type::Dict(k, v)) => (storage_kind(k), storage_kind(v)),
        _ => (b, b),
    }
}

/// The instance a class type names: a generic class given its
/// arguments (`Matrix[2, 3]`, `Pair[int, str]`, the MIR's class of that
/// name). A backend falls back to the class itself when the MIR has no
/// such instance (a runtime class, an argument not known there).
pub(crate) fn class_instance_name(name: &str, args: &[crate::check::Type]) -> String {
    crate::check::fmt_type(&crate::check::Type::Class(name.to_string(), args.to_vec()))
}

/// A `ptr[T]`'s elements (std.ptr): T's representation in a register
/// and its width in memory — 1, 2 or 4 bytes for a fixed-width type of
/// that size, 8 otherwise (a box type's element is its reference).
pub(crate) fn ptr_elem(t: &crate::check::Type) -> Result<(Repr, i64), String> {
    use crate::check::Type;
    use crate::num::Num;
    match t {
        Type::Num(Num::F16 | Num::BF16) => Err("a ptr[float16] or ptr[bfloat16] is not supported in the compiled modes yet".to_string()),
        Type::Num(k) => Ok((Repr::Fix(*k), k.bytes() as i64)),
        // a simd's lanes packed (read and written by the runtime, or as a
        // vector by the LLVM backend: ptr_simd_of)
        Type::Simd(lane, n) => match (simd_lane(lane), &**n) {
            (Some((_, bytes)), Type::Const(n)) => Ok((Repr::Boxed, bytes * *n as i64)),
            _ => Err("a ptr[simd[T, N]] needs T a number type and N known".to_string()),
        },
        t => {
            // (a `@c_layout` class's: its fields are read, never itself)
            if let Some((size, _)) = c_layout_size(t) {
                return Ok((Repr::Boxed, size));
            }
            let r = value_repr_of_type(t);
            Ok((if r.is_raw() { r } else { Repr::Boxed }, 8))
        }
    }
}

/// Is a declared type `own ptr[T]` (a pointer that owns its memory)?
pub(crate) fn owns_ptr(t: &Option<crate::ast::TypeExpr>) -> bool {
    use crate::ast::TypeExpr;
    matches!(t, Some(TypeExpr::Own(inner)) if matches!(&**inner, TypeExpr::Generic { name, .. } if name == "ptr"))
}

/// A simd lane type's runtime tag and bytes in memory.
fn simd_lane(t: &crate::check::Type) -> Option<(i64, i64)> {
    use crate::check::Type;
    match t {
        Type::Int => Some((0, 8)),
        Type::Float => Some((1, 8)),
        Type::Num(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16) => Some((k.tag(), k.bytes() as i64)),
        _ => None,
    }
}

/// Is a span's file one of the runtime's core containers
/// (runtime/core/*.pat)? Their `ptr[T]` over a simd T addresses the boxes
/// a list, a dict or a set stores, not packed lanes.
fn core_container_file(file: usize) -> bool {
    library_index_of_file(file).is_some_and(|i| RUNTIME_LIBRARY[i].0.starts_with("runtime/core/"))
}

/// A `ptr[simd[T, N]]`-typed expression's element: its lane tag and N
/// (None in the core containers, whose simd elements are boxes).
pub(crate) fn ptr_simd_of(e: &crate::mir::MirExpr) -> Option<(i64, i64)> {
    use crate::check::Type;
    if core_container_file(e.span.file) {
        return None;
    }
    match strip_qual(e.ty.as_ref()?) {
        Type::Ptr(elem) => match &**elem {
            Type::Simd(lane, n) => match (simd_lane(lane), &**n) {
                (Some((tag, _)), Type::Const(n)) => Some((tag, *n as i64)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// The elements of a `ptr[T]`-typed expression, if it is one.
pub(crate) fn ptr_elem_of(e: &crate::mir::MirExpr) -> Option<Result<(Repr, i64), String>> {
    match strip_qual(e.ty.as_ref()?) {
        // a core container's simd element: the box it stores
        crate::check::Type::Ptr(elem) if matches!(&**elem, crate::check::Type::Simd(..)) && core_container_file(e.span.file) => Some(Ok((Repr::Boxed, 8))),
        crate::check::Type::Ptr(elem) => Some(ptr_elem(elem)),
        _ => None,
    }
}

/// A type without its qualifiers (`ref T`, `var T`, `own T` are T).
pub(crate) fn strip_qual(t: &crate::check::Type) -> &crate::check::Type {
    use crate::check::Type;
    match t {
        Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => strip_qual(x),
        t => t,
    }
}

/// A type's name as part of a symbol: a class instance of value
/// parameters (`Matrix[2, 3]`) has punctuation an LLVM name cannot.
pub(crate) fn symbol(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// The fixed-width type a declared type names (under a qualifier).
pub(crate) fn num_of_type_expr(t: &Option<crate::ast::TypeExpr>) -> Option<crate::num::Num> {
    use crate::ast::TypeExpr;
    match t {
        Some(TypeExpr::Name(n)) => crate::num::Num::from_name(n),
        Some(TypeExpr::Ref(inner)) | Some(TypeExpr::MutRef(inner)) | Some(TypeExpr::Own(inner)) => {
            num_of_type_expr(&Some((**inner).clone()))
        }
        _ => None,
    }
}

/// The representation of a declared type (a parameter, a return, a
/// field); none or a non-scalar is boxed.
pub(crate) fn repr_of_type_expr(t: &Option<crate::ast::TypeExpr>) -> Repr {
    use crate::ast::TypeExpr;
    match t {
        Some(TypeExpr::Name(n)) => match n.as_str() {
            "int" => Repr::Int,
            "float" => Repr::Float,
            "bool" => Repr::Bool,
            "char" => Repr::Char,
            // a fixed-width number: its bits (float16 and bfloat16 boxed)
            n => match crate::num::Num::from_name(n) {
                Some(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16) => Repr::Fix(k),
                _ => Repr::Boxed,
            },
        },
        Some(TypeExpr::Generic { name, .. }) if name == "ptr" => Repr::Ptr,
        Some(TypeExpr::Own(inner)) if matches!(&**inner, TypeExpr::Generic { name, .. } if name == "ptr") => Repr::Boxed,
        Some(TypeExpr::Ref(inner)) | Some(TypeExpr::MutRef(inner)) | Some(TypeExpr::Own(inner)) => {
            repr_of_type_expr(&Some((**inner).clone()))
        }
        _ => Repr::Boxed,
    }
}


/// How a builtin method's argument is passed to its runtime helper.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FastArg {
    Boxed,
    Int,
}

/// What a builtin method's runtime helper returns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FastRet {
    /// a counted reference
    Boxed,
    /// a raw i64
    Int,
    /// nothing (the method's value is `none`)
    Void,
    /// a boxed bool (the backends take its truth)
    BoolBoxed,
    /// a Result to unwrap-or-propagate (`join`)
    Result,
    /// an enum by layout (codegen/layout.rs): the tag returned, the
    /// payload word written through a trailing `int64_t *` (a box the
    /// caller owns); boxed by the method dispatch where no layout is
    /// expected
    Enum,
}

/// A builtin method on a receiver whose static type is known: the
/// runtime helper to call directly, skipping the dynamic dispatch and
/// its Result shell. The table mirrors `builtin_method_dispatch` in
/// core.c (same helpers, same semantics).
pub(crate) struct FastCall {
    pub sym: &'static str,
    pub args: &'static [FastArg],
    pub ret: FastRet,
}

const fn fc(sym: &'static str, args: &'static [FastArg], ret: FastRet) -> FastCall {
    FastCall { sym, args, ret }
}

pub(crate) fn fast_method(ty: &crate::check::Type, name: &str, nargs: usize) -> Option<FastCall> {
    use crate::check::Type;
    use FastArg::*;
    let ty = match ty {
        Type::Ref(t) | Type::MutRef(t) | Type::Own(t) => &**t,
        t => t,
    };
    let call = match (ty, name) {
        (Type::List(_), "contains") | (Type::Set(_), "contains") | (Type::Dict(..), "contains") | (Type::Str, "contains") => {
            fc("pat_contains", &[Boxed], FastRet::BoolBoxed)
        }
        (Type::List(_), "len") | (Type::Set(_), "len") | (Type::Dict(..), "len") | (Type::Str, "len") | (Type::Tuple(_), "len") => {
            fc("pat_len_raw", &[], FastRet::Int)
        }
        (Type::Option(_), "is_some") => fc("pat_is_some", &[], FastRet::BoolBoxed),
        (Type::Option(_), "is_none") => fc("pat_is_none", &[], FastRet::BoolBoxed),
        (Type::Option(_), "unwrap") | (Type::Result(..), "unwrap") => fc("pat_unwrap", &[], FastRet::Boxed),
        (Type::Option(_), "expect") | (Type::Result(..), "expect") => fc("pat_expect", &[Boxed], FastRet::Boxed),
        (Type::Option(_), "unwrap_or") | (Type::Result(..), "unwrap_or") => fc("pat_unwrap_or", &[Boxed], FastRet::Boxed),
        (Type::Result(..), "is_ok") => fc("pat_is_ok", &[], FastRet::BoolBoxed),
        (Type::Result(..), "is_err") => fc("pat_is_err", &[], FastRet::BoolBoxed),
        (Type::Task(_), "join") => fc("pat_task_join", &[], FastRet::Result),
        (Type::Task(_), "detach") => fc("pat_task_detach", &[], FastRet::Void),
        (Type::Future(_), "detach") => fc("pat_future_detach", &[], FastRet::Void),
        _ => return None,
    };
    if call.args.len() != nargs {
        return None;
    }
    Some(call)
}

/// The names a function body rebinds, moves or deletes (see the
/// backends' ownership discipline).
pub(crate) fn clif_rebound_names(block: &crate::mir::MirBlock, out: &mut std::collections::HashSet<String>) {
    crate::lir::lower::rebound_names(block, out)
}

pub fn compile(src: &str, out: &Path) -> Result<(), String> {
    compile_with(src, out, &BuildOptions::default())
}

/// Compile with build options (Cranelift backend).
pub fn compile_with(src: &str, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    let mir = lower_to_mir_for(src, opts)?;
    compile_mir_with(&mir, out, opts)
}

fn compile_mir_with(lowered: &Lowered, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    if opts.web {
        return Err("--web links a browser-callable wasm module: add --target wasm (or target = \"wasm\" under [build])".to_string());
    }
    enter_build(opts);
    let mir = &lowered.mir;
    if let Some(t) = &opts.freestanding {
        return freestanding::build(mir, out, t, opts);
    }
    check_cross(mir, opts)?;
    check_windows(mir, opts)?;
    let obj_bytes = clif::compile_module(mir)?;
    // write the object, compile the runtime, link
    let prog_o_str = format!("{}.prog.o", out.display());
    let prog_o = Path::new(&prog_o_str);
    std::fs::write(prog_o, &obj_bytes).map_err(|e| format!("cannot write {}: {}", prog_o.display(), e))?;
    let mut runtime_os = runtime_objects(out);
    let n_rt = runtime_os.len();
    if let Some(gpu_o) = compile_gpu(mir, out)? {
        runtime_os.push(gpu_o);
    }
    if let Some(pq_o) = compile_parquet(mir, out)? {
        runtime_os.push(pq_o);
    }
    if let Some(tls_a) = compile_tls(mir, out)? {
        runtime_os.push(tls_a);
    }
    if opts.pymodule {
        compile_runtime(&runtime_os[..n_rt], true, RtBuild::Dev)?;
        return link_pymodule(mir, prog_o, &runtime_os, out);
    }
    let t0 = std::time::Instant::now();
    compile_runtime(&runtime_os[..n_rt], opts.lib, RtBuild::Dev)?;
    link(prog_o, &runtime_os, out, opts, false)?;
    crate::phase_time("runtime and link", t0);
    Ok(())
}

/// Compile a pat source file to a native executable at `out`
/// (LLVM backend — release builds, `clang -O3`).
pub fn compile_release(src: &str, out: &Path) -> Result<(), String> {
    compile_release_with(src, out, &BuildOptions::default())
}

/// Compile with build options (LLVM backend).
pub fn compile_release_with(src: &str, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    let mir = lower_to_mir_for(src, opts)?;
    compile_release_mir_with(&mir, out, opts)
}

fn compile_release_mir_with(lowered: &Lowered, out: &Path, opts: &BuildOptions) -> Result<(), String> {
    if opts.web && !opts.wasm {
        return Err("--web links a browser-callable wasm module: add --target wasm (or target = \"wasm\" under [build])".to_string());
    }
    enter_build(opts);
    let mir = &lowered.mir;
    if let Some(t) = &opts.freestanding {
        return freestanding::build(mir, out, t, opts);
    }
    check_cross(mir, opts)?;
    check_windows(mir, opts)?;
    // the host's compiler reads the IR (`$CC` or `cc`, else clang)
    if opts.target.is_none() {
        set_build_cc(ir_cc()?);
    }
    let mut lm = llvmir::lower_module_ll(mir)?;
    name_for_system(&mut lm);
    let executable = !opts.lib && !opts.pymodule;
    // PAT_RELEASE_PARTS=k: a native executable compiled as k modules in
    // parallel, each module's object cached, linked by ThinLTO. A faster
    // build that runs slower: the modules' functions do not inline into
    // one another as one module's do (a genomics aligner 12% and a FASTQ
    // toolkit 17% slower split in 16), so a release build is one module unless asked
    let parts = std::env::var("PAT_RELEASE_PARTS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, MAX_PARTS);
    let split = executable && !opts.wasm && parts > 1 && host_lto() && host_thin_lto();
    if executable && !split {
        // one module: nothing outside calls its functions by name but
        // the entry points and the program's exports (a linked C library
        // may call those)
        let exports: Vec<&str> = mir
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                crate::mir::MirStmtKind::FuncDef(f) if f.is_export => Some(export_symbol(&f.name)),
                _ => None,
            })
            .collect();
        let mut keep = vec!["pat_main", "pat_init"];
        keep.extend(exports);
        lm.internalize(&keep);
    }
    // a native build's functions carry the target attributes of the C
    // runtime's, else none of the runtime inlines into them (wasm's
    // compiler is another: wasm.rs)
    let fn_attrs = if opts.wasm { String::new() } else { clang_fn_attrs() };
    let mut ir = crate::lir::to_llvm::module_text_for(&lm, &fn_attrs)?;
    if opts.wasm {
        if opts.lib || opts.pymodule || !opts.link.is_empty() {
            return Err("the wasm target builds a program: --lib, --pymodule and --link do not apply".to_string());
        }
        // the program's C functions (the runtime library's `__c_` ones
        // are in wasm.rs's table): their wasm32 C signatures
        let externs: Vec<&crate::ast::ExternFn> = mir
            .stmts
            .iter()
            .flat_map(|s| match &s.kind {
                crate::mir::MirStmtKind::Extern { fns, .. } => fns.iter().filter(|f| !f.name.starts_with("__c_")).collect(),
                _ => Vec::new(),
            })
            .collect();
        let exports: Vec<String> = mir
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                crate::mir::MirStmtKind::FuncDef(f) if f.is_export => Some(export_symbol(&f.name).to_string()),
                _ => None,
            })
            .collect();
        // the functions the program declares under `extern "env":`, the
        // host's (a browser-callable module imports them from `env`)
        let env_imports: Vec<String> = mir
            .stmts
            .iter()
            .flat_map(|s| match &s.kind {
                crate::mir::MirStmtKind::Extern { abi, fns } if abi == "env" => fns.iter().map(|f| extern_symbol(&f.name).to_string()).collect(),
                _ => Vec::new(),
            })
            .collect();
        return wasm::build(&ir, out, &externs, &exports, &env_imports, opts.web);
    }
    let triple = opts.target.as_ref().map(|t| t.cc_triple()).or_else(host_triple);
    if let Some(t) = &triple {
        ir = format!("target triple = \"{}\"\n{}", t, ir);
    }
    // link-time optimization for an executable (a library's objects go
    // to another linker: no bitcode there)
    let lto = executable && host_lto();
    // write the IR (the whole program's: what was compiled, to read)
    let ll_str = format!("{}.ll", out.display());
    let ll = Path::new(&ll_str);
    std::fs::write(ll, &ir).map_err(|e| format!("cannot write {}: {}", ll.display(), e))?;
    let mut runtime_os = runtime_objects(out);
    let n_rt = runtime_os.len();
    if let Some(gpu_o) = compile_gpu(mir, out)? {
        runtime_os.push(gpu_o);
    }
    if let Some(pq_o) = compile_parquet(mir, out)? {
        runtime_os.push(pq_o);
    }
    if let Some(tls_a) = compile_tls(mir, out)? {
        runtime_os.push(tls_a);
    }
    if split {
        let head = triple.map(|t| format!("target triple = \"{}\"\n", t)).unwrap_or_default();
        let texts = lm.split(parts).iter().map(|m| crate::lir::to_llvm::module_text_for(m, &fn_attrs).map(|t| format!("{}{}", head, t))).collect::<Result<Vec<_>, _>>()?;
        if std::env::var("PAT_TIME").is_ok() {
            eprintln!("modules (KB of IR): {:?}", texts.iter().map(|t| t.len() / 1024).collect::<Vec<_>>());
        }
        let objects = compile_parts(&texts)?;
        compile_runtime(&runtime_os[..n_rt], false, RtBuild::ReleaseThin)?;
        return link_objects(&objects, &runtime_os, out, opts, Some("-flto=thin"));
    }
    let prog_o_str = format!("{}.prog.o", out.display());
    let prog_o = Path::new(&prog_o_str);
    let mut prog_args = vec!["-O3"];
    if lto {
        prog_args.push("-flto");
    }
    let (ll_s, prog_s) = (ll.to_string_lossy().to_string(), prog_o.to_string_lossy().to_string());
    prog_args.extend(["-c", &ll_s, "-o", &prog_s]);
    cc(&prog_args)?;
    if opts.pymodule {
        compile_runtime(&runtime_os[..n_rt], true, RtBuild::Release { lto: false })?;
        return link_pymodule(mir, prog_o, &runtime_os, out);
    }
    compile_runtime(&runtime_os[..n_rt], opts.lib, RtBuild::Release { lto })?;
    link(prog_o, &runtime_os, out, opts, lto)?;
    Ok(())
}

/// The most modules a release executable is split into
/// (PAT_RELEASE_PARTS).
const MAX_PARTS: usize = 64;

/// Compile a split program's modules (LLVM IR texts) to ThinLTO bitcode
/// objects, on every core; each object is cached by its text, the
/// compiler and the flags (target/rt-cache), so a rebuild compiles only
/// the modules whose functions changed. The cached objects' paths.
fn compile_parts(texts: &[String]) -> Result<Vec<PathBuf>, String> {
    use std::hash::Hasher;
    let probe = cc_command();
    let mut compiler: Vec<String> = vec![probe.get_program().to_string_lossy().to_string()];
    compiler.extend(probe.get_args().map(|a| a.to_string_lossy().to_string()));
    let flags = ["-O3", "-flto=thin", "-Wno-override-module"];
    let version = compiler_version(&compiler);
    let dir = cache_dir().join("rt-cache");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let objects: Vec<PathBuf> = texts
        .iter()
        .map(|t| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            h.write(t.as_bytes());
            for a in compiler.iter().map(|s| s.as_str()).chain(flags) {
                h.write(a.as_bytes());
                h.write_u8(0);
            }
            h.write(version.as_bytes());
            h.write(env!("CARGO_PKG_VERSION").as_bytes());
            dir.join(format!("prog-{:016x}.o", h.finish()))
        })
        .collect();
    let todo: Vec<usize> = (0..texts.len()).filter(|&i| !objects[i].exists()).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let jobs = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(todo.len().max(1));
    let errors: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    // the workers compile with this build's compiler and flags
    let ctx = build_ctx();
    std::thread::scope(|sc| {
        for _ in 0..jobs {
            sc.spawn(|| {
                install_build_ctx(ctx.clone());
                loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&i) = todo.get(n) else { break };
                    // written beside, then renamed: parallel builds never see
                    // half an object
                    let tag = crate::unique_tag();
                    let tmp_ll = objects[i].with_extension(format!("{}.ll", tag));
                    let tmp_o = objects[i].with_extension(format!("{}.tmp.o", tag));
                    let r = std::fs::write(&tmp_ll, &texts[i]).map_err(|e| format!("cannot write {}: {}", tmp_ll.display(), e)).and_then(|_| {
                        let (l, o) = (tmp_ll.to_string_lossy().to_string(), tmp_o.to_string_lossy().to_string());
                        let mut args: Vec<&str> = flags.to_vec();
                        args.extend(["-c", &l, "-o", &o]);
                        cc(&args)
                    });
                    let _ = std::fs::remove_file(&tmp_ll);
                    match r {
                        Ok(()) => {
                            if std::fs::rename(&tmp_o, &objects[i]).is_err() {
                                let _ = std::fs::remove_file(&tmp_o);
                            }
                        }
                        Err(e) => {
                            let _ = std::fs::remove_file(&tmp_o);
                            // a worker that panicked holding the lock leaves
                            // its errors readable: this one is reported too
                            errors.lock().unwrap_or_else(|p| p.into_inner()).push(e);
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = errors.into_inner().unwrap_or_else(|p| p.into_inner()).into_iter().next() {
        return Err(e);
    }
    Ok(objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every runtime library file's id, and the type formatters' after
    /// them, is internal (`lexer::is_internal_file`), with room for a
    /// library many times larger; a program's module ids are not.
    #[test]
    fn library_file_ids_are_internal() {
        for i in 0..=RUNTIME_LIBRARY.len() + 10_000 {
            assert!(crate::lexer::is_internal_file(library_file_id(i)), "{}", i);
        }
        for f in 0..10_000 {
            assert!(!crate::lexer::is_internal_file(f));
        }
    }

    /// Two builds at once on two threads of one process, with different
    /// options, each build with its own: one checks `int` overflow, the
    /// other wraps (the build settings are the building thread's,
    /// `BuildCtx`).
    #[test]
    fn concurrent_builds_keep_their_own_options() {
        let src = "\"\"\"Overflow.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var x = 9223372036854775807\n    var n = len([1])\n    print(x + n)\n";
        let build = |wrap: bool| {
            let opts = BuildOptions { no_overflow_checks: wrap, ..Default::default() };
            (0..3)
                .map(|k| {
                    let out = std::env::temp_dir().join(format!("pat_codegen_test_{}_concurrent_{}_{}", std::process::id(), wrap, k));
                    compile_with(src, &out, &opts).expect("compile failed");
                    let o = std::process::Command::new(&out).output().expect("cannot run compiled binary");
                    for ext in ["", ".prog.o"] {
                        let _ = std::fs::remove_file(format!("{}{}", out.display(), ext));
                    }
                    for rt in runtime_objects(&out) {
                        let _ = std::fs::remove_file(rt);
                    }
                    (String::from_utf8_lossy(&o.stdout).to_string(), o.status.code())
                })
                .collect::<Vec<_>>()
        };
        let (checked, wrapped) = std::thread::scope(|sc| {
            let a = sc.spawn(|| build(false));
            let b = sc.spawn(|| build(true));
            (a.join().unwrap(), b.join().unwrap())
        });
        for (out, code) in checked {
            assert_ne!(code, Some(0), "an overflow-checked build wrapped: {}", out);
        }
        for (out, code) in wrapped {
            assert_eq!((out.as_str(), code), ("-9223372036854775808\n", Some(0)));
        }
    }

    /// Every runtime library function a backend calls by a name of its
    /// own (src/lir/lower.rs) is one prune_unreached_library keeps
    /// (BACKEND_CALLED): pruned, the call would not build.
    #[test]
    fn backend_called_library_functions_are_kept() {
        let src = include_str!("../lir/lower.rs");
        let mut named: Vec<String> = Vec::new();
        for pat in ["call_library(builder, \"", "instance_name(\"", "replacen(\"__list_get__\", \"", "replacen(\"__dict_fetch__\", \""] {
            for (at, _) in src.match_indices(pat) {
                let rest = &src[at + pat.len()..];
                let name = &rest[..rest.find('"').unwrap()];
                named.push(name.trim_end_matches('_').to_string());
            }
        }
        assert!(named.len() >= 4, "{:?}", named);
        let kept = |n: &str| BACKEND_CALLED.contains(&n) || BACKEND_COMPANIONS.iter().any(|(_, k, _)| *k == n);
        let missing: Vec<&String> = named.iter().filter(|n| !kept(n)).collect();
        assert!(missing.is_empty(), "called by the backend, not in BACKEND_CALLED: {:?}", missing);
    }

    /// A build error is written `FILE:LINE:COL: error: message` (fixed
    /// bug: `pat build` and `patc` wrote `FILE: error: LINE:COL: message`).
    #[test]
    fn a_build_error_is_written_at_file_line_and_column() {
        let r = |e: &str| build_error_report("src/main.pat", e);
        assert_eq!(r("14:11: missing argument `b` to `f`"), "src/main.pat:14:11: error: missing argument `b` to `f`");
        assert_eq!(r("/p/src/util.pat:9:12: no operator `+` for int and str"), "/p/src/util.pat:9:12: error: no operator `+` for int and str");
        assert_eq!(r("src/main.pat:3:1: error: cannot import `x`"), "src/main.pat:3:1: error: cannot import `x`");
        assert_eq!(r("MIR lowering unsupported: a thing"), "src/main.pat: error: MIR lowering unsupported: a thing");
        assert_eq!(r("clang is needed: x"), "src/main.pat: error: clang is needed: x");
    }

    #[test]
    fn list_methods_have_their_operations() {
        use crate::check::Type;
        let core: String = RUNTIME_LIBRARY[..runtime_core()].iter().map(|(_, src)| *src).collect();
        let int = || Box::new(Type::Int);
        let tables = [
            (Type::List(int()), crate::mir::LIST_METHODS, "["),
            (Type::Dict(int(), int()), crate::mir::DICT_METHODS, "["),
            (Type::Set(int()), crate::mir::SET_METHODS, "["),
            (Type::Str, crate::mir::STR_METHODS, "("),
            (Type::Char, crate::mir::CHAR_METHODS, "("),
        ];
        for (t, table, open) in tables {
            let head = match &t {
                Type::List(_) => "list",
                Type::Dict(_, _) => "dict",
                Type::Set(_) => "set",
                Type::Str => "str",
                Type::Char => "char",
                _ => unreachable!(),
            };
            let lsp = crate::check::sigs::method_names();
            let names = lsp.iter().find(|(h, _)| *h == head).map(|(_, n)| n.clone()).unwrap_or_default();
            for (name, args, op, ..) in table {
                assert!(core.contains(&format!("def {}{}", op, open)), "{} is not in runtime/core/", op);
                assert!(crate::check::sigs::builtin_method_n(&t, name, Some(*args)).is_some_and(|s| s.params.len() == *args), "the checker has no {}({} arguments)", name, args);
                // the library's own methods (`__order`) are not completed
                assert!(name.starts_with("__") || names.contains(name), "the language server's {} list has no {}", head, name);
            }
        }
    }

    #[test]
    fn library_modules_declare_their_names() {
        let core = runtime_core();
        assert!(RUNTIME_LIBRARY[core..].iter().all(|(p, _)| p.starts_with("runtime/std/")), "the core files come first");
        for (path, src) in &RUNTIME_LIBRARY[core..] {
            let (names, calls) = module_decl(src);
            assert!(!names.is_empty(), "{} declares no names", path);
            calls.iter().for_each(|m| {
                std_module(m);
            });
        }
        let hir = |src: &str| crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let files = |src: &str| library_files_for(&hir(src)).into_iter().map(|i| RUNTIME_LIBRARY[i].0).collect::<Vec<_>>();
        assert_eq!(files("x = 1\n").len(), core);
        assert!(files("print(1)\n").contains(&"runtime/std/fmt.pat"));
        let csv = files("r = csv_split(\"a,b\", ',')\n");
        assert!(["runtime/std/csv.pat", "runtime/std/fs.pat", "runtime/std/fmt.pat"].iter().all(|f| csv.contains(f)));
        // a std module that calls another's declared name declares that
        // it calls the module (`# calls:`), so a program naming only the
        // first links both
        for (path, src) in &RUNTIME_LIBRARY[core..] {
            let (own, calls) = module_decl(src);
            // the code, docstrings and comments left out
            let code: String = src.split("\"\"\"").step_by(2).collect::<Vec<_>>().join(" ");
            let code: String = code.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
            // and the strings' text
            let mut quote = None;
            let mut escaped = false;
            let code: String = code
                .chars()
                .filter(|&c| match quote {
                    Some(q) => {
                        let end = !escaped && c == q;
                        escaped = !escaped && c == '\\';
                        if end || c == '\n' {
                            quote = None;
                        }
                        false
                    }
                    None => {
                        if c == '"' || c == '\'' {
                            quote = Some(c);
                        }
                        true
                    }
                })
                .collect();
            // `name(` as a call: not a method, an attribute or a def
            let calls_name = |n: &str| {
                code.match_indices(&format!("{}(", n)).any(|(i, _)| {
                    let before = code[..i].chars().next_back();
                    !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') && !code[..i].ends_with("def ")
                })
            };
            // the modules it links, as library_files_for follows them
            let mut linked: Vec<usize> = Vec::new();
            let mut todo: Vec<usize> = calls.iter().map(|m| std_module(m)).collect();
            while let Some(i) = todo.pop() {
                if !linked.contains(&i) {
                    linked.push(i);
                    todo.extend(module_decl(RUNTIME_LIBRARY[i].1).1.iter().map(|m| std_module(m)));
                }
            }
            for (k, (other, osrc)) in RUNTIME_LIBRARY.iter().enumerate().skip(core) {
                let stem = other.trim_start_matches("runtime/std/").trim_end_matches(".pat");
                // fmt's names are builtins (`str`) and node kinds that
                // bring it in, not functions of its own
                if other == path || stem == "fmt" || linked.contains(&k) {
                    continue;
                }
                let used: Vec<&str> = module_decl(osrc).0.into_iter().filter(|n| !own.contains(n) && calls_name(n)).collect();
                assert!(used.is_empty(), "{} uses {:?} of {} without `# calls: {}`", path, used, other, stem);
            }
        }
    }

    /// A source whose files of `/tmp` are in the system's temporary directory.
    fn in_temp(src: &str) -> String {
        src.replace("/tmp/", &format!("{}/", std::env::temp_dir().display().to_string().replace('\\', "/")))
    }

    /// Compile `src` to a native binary and run it; returns (stdout,
    /// stderr, exit code).
    fn compile_and_run(name: &str, src: &str) -> (String, String, i32) {
        let dir = std::env::temp_dir();
        let out = dir.join(format!("pat_codegen_test_{}_{}", std::process::id(), name));
        compile(src, &out).expect("compile failed");
        let output = std::process::Command::new(&out)
            .output()
            .expect("cannot run compiled binary");
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let code = output.status.code().unwrap_or(-1);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(format!("{}.prog.o", out.display()));
        let _ = std::fs::remove_file(format!("{}.core.o", out.display()));
        (stdout, stderr, code)
    }

    /// A program's own module-level names win over a stdlib module's:
    /// std.plot's `colormap` and `Layer` link as `std.plot.colormap` /
    /// `std.plot.Layer` inside the library (its heatmap still finds its
    /// colormap), and the program's `colormap` / `Layer` stay its own, in
    /// the compiled path and the interpreter's.
    #[test]
    fn stdlib_names_yield_to_the_programs_own() {
        let svg = std::env::temp_dir().join(format!("pat_codegen_test_{}_collide.svg", std::process::id()));
        let src = format!(
            "\"\"\"Collide.\"\"\"\n\nfrom std.plot import Figure\n\nclass Layer:\n    \"\"\"Mine.\n\n    depth: how deep.\n    \"\"\"\n    depth: int\n\ndef colormap(name: str) -> int:\n    \"\"\"Mine: the length.\n\n    name: a name.\n    returns: its length.\n    \"\"\"\n    return name.len()\n\ndef main() throws IoError, ValueError:\n    \"\"\"Run.\n\n    throws IoError: write.\n    throws ValueError: plot.\n    \"\"\"\n    var fig = Figure(120, 90)\n    var ax = fig.add_axes()\n    ax.heat([[1.0, 2.0], [3.0, 4.0]], cmap = \"magma\")\n    fig.attach(ax)\n    fig.savefig(\"{}\")\n    print(colormap(\"viridis\"), Layer(3).depth)\n",
            svg.display().to_string().replace('\\', "/")
        );
        let (out, err, code) = compile_and_run("collide", &src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, "7 3\n");
        assert!(std::fs::read_to_string(&svg).map(|s| s.contains("<svg")).unwrap_or(false));
        let _ = std::fs::remove_file(&svg);
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(&src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("the interpreter's program checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), "7 3\n");
        let _ = std::fs::remove_file(&svg);
    }

    /// A loop whose array accesses are checked once before it (loop
    /// versioning, src/mir_lib.rs) keeps Python's semantics: in bounds it
    /// runs unchecked; out of bounds it runs as written, writing what it
    /// writes before panicking at the access, in the compiled modes as in
    /// the interpreter.
    #[test]
    fn versioned_loops_keep_their_semantics() {
        let src = "\"\"\"Loops.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: ndarray[int, 1] = ndarray(5, 0)\n    var b: ndarray[int, 1] = ndarray(range(10))\n    for i in range(4):\n        a[i + 1] = b[2 * i] + a[i]\n    print(a)\n    var n = 0\n    for i in range(1, 5):\n        a[i] = b[2 * i + 1]\n        n += 1\n        print(n, a[i])\n    print(a)\n";
        let (out, err, code) = compile_and_run("versioned", src);
        assert_eq!(code, 0, "{}", out);
        assert_eq!(out, "[0, 0, 2, 6, 12]\n1 3\n2 5\n3 7\n4 9\n[0, 3, 5, 7, 9]\n", "{}", err);
        let src2 = src.replace("range(1, 5)", "range(1, 6)");
        let (out, err, code) = compile_and_run("versioned_oob", &src2);
        assert_ne!(code, 0);
        assert!(out.ends_with("4 9\n"), "{}", out);
        assert!(err.contains("IndexError"), "{}", err);
        // an element's compound assignment in the versioned loop (it
        // named the loop's unchecked-index marker as a function)
        let src4 = "\"\"\"Compound.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: ndarray[int32, 1] = ndarray(4, int32(1))\n    for i in range(len(a)):\n        a[i] += 2\n    for i in range(2):\n        a[2 * i + 1] *= int32(i + 3)\n    print(a)\n";
        let (out, err, code) = compile_and_run("versioned_compound", src4);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, "[3, 9, 3, 12]\n", "{}", err);
        // a strided view (a column) takes the checked loop; a store into a
        // mapped (read-only) array still panics before its first element
        let npy = std::env::temp_dir().join(format!("pat_versioned_{}.npy", std::process::id()));
        let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
        let mut header = "{'descr': '<i8', 'fortran_order': False, 'shape': (4,), }".to_string();
        while (10 + header.len() + 1) % 64 != 0 {
            header.push(' ');
        }
        header.push('\n');
        bytes.extend((header.len() as u16).to_le_bytes());
        bytes.extend(header.as_bytes());
        for x in 0i64..4 {
            bytes.extend(x.to_le_bytes());
        }
        std::fs::write(&npy, bytes).unwrap();
        let src3 = format!("\"\"\"Strides.\"\"\"\n\ndef main() throws IoError:\n    \"\"\"Run.\n\n    throws IoError: no file.\n    \"\"\"\n    var m: ndarray[int, 2] = ndarray((4, 3), 0)\n    for r in range(4):\n        for k in range(3):\n            m[r, k] = 10 * r + k\n    var col = m[:, 1]\n    var s = 0\n    for i in range(4):\n        s += col[i]\n    print(s)\n    var f: ndarray[int, 1] = map_npy(\"{}\")?\n    print(f[2])\n    for i in range(4):\n        f[i] = f[i] + 1\n    print(f)\n", npy.display().to_string().replace('\\', "/"));
        let (out, err, code) = compile_and_run("versioned_strides", &src3);
        let _ = std::fs::remove_file(&npy);
        assert_ne!(code, 0);
        assert_eq!(out, "64\n2\n", "{}", err);
        assert!(err.contains("read-only"), "{}", err);
    }

    /// A @kernel's WGSL: a buffer declared without `var` is bound `read`,
    /// a `var` one `read_write`; std.math, Python's abs/min/max and
    /// f32_from_bits are WGSL's builtins, on float32 as on float.
    #[test]
    #[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
    fn kernel_wgsl_bindings_and_builtins() {
        let src = "\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer, f32_from_bits\n\n@kernel\ndef k(a: GpuBuffer[float32], p: GpuBuffer[uint32], out: var GpuBuffer[float32], id: simd[int, 4]):\n    \"\"\"Out of a.\n\n    a: the input.\n    p: a parameter.\n    out: the output.\n    id: the invocation.\n    \"\"\"\n    var x = a[id[0]]\n    out[id[0]] = max(exp(x), abs(x)) + min(sqrt(x), f32_from_bits(p[0]))\n\ndef main():\n    \"\"\"Print the WGSL.\"\"\"\n    print(k__wgsl())\n";
        let (out, err, code) = compile_and_run("kernel_wgsl", src);
        assert_eq!(code, 0, "{}", err);
        for want in [
            "var<storage, read> a: array<f32>",
            "var<storage, read> p: array<u32>",
            "var<storage, read_write> out: array<f32>",
            "max(exp(x), abs(x))",
            "min(sqrt(x), bitcast<f32>(p[0i]))",
        ] {
            assert!(out.contains(want), "missing {:?} in\n{}", want, out);
        }
    }

    /// A @kernel's Workgroup arrays start at zero, cleared by every
    /// invocation of the workgroup in turn (strided by the workgroup size)
    /// before a barrier; coop_load / coop_store read and write them as they
    /// do GpuBuffers.
    #[test]
    fn every_stdlib_name_is_documented() {
        // each name that brings a std module into a program (its `# names:`
        // line) is described in spec/stdlib.md or, for traits, spec/types.md
        let root = env!("CARGO_MANIFEST_DIR");
        let spec = std::fs::read_to_string(format!("{}/spec/stdlib.md", root)).unwrap()
            + &std::fs::read_to_string(format!("{}/spec/types.md", root)).unwrap();
        let words: std::collections::HashSet<&str> =
            spec.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
        let mut missing = Vec::new();
        for (path, src) in RUNTIME_LIBRARY.iter().filter(|(p, _)| p.starts_with("runtime/std/")) {
            for n in module_decl(src).0 {
                if !n.starts_with("__") && !words.contains(n) {
                    missing.push(format!("{}: {}", path, n));
                }
            }
        }
        assert!(missing.is_empty(), "undocumented in spec/stdlib.md: {:?}", missing);
    }

    #[test]
    #[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
    fn kernel_wgsl_workgroup_memory_and_coop_tiles() {
        let src = "\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup, WorkgroupSize, workgroup_barrier\n\n@kernel(WorkgroupSize[32, 2, 1])\ndef k(a: GpuBuffer[float32], c: var GpuBuffer[float32], t: Workgroup[float32, 100], local_id: simd[int, 4]):\n    \"\"\"Through workgroup memory.\n\n    a: the input.\n    c: the output.\n    t: the tile.\n    local_id: the invocation.\n    \"\"\"\n    t[local_id[0]] = a[local_id[0]]\n    workgroup_barrier()\n    var m: CoopMat[8, 8, float32, A] = coop_load(t, 0, 8)\n    var b: CoopMat[8, 8, float32, B] = coop_load(t, 0, 8)\n    var acc: CoopMat[8, 8, float32, C] = coop_mat()\n    acc = coop_mul_add(m, b, acc)\n    coop_store(t, 0, 8, acc)\n    coop_store(c, 0, 8, acc)\n\ndef main():\n    \"\"\"Print the WGSL.\"\"\"\n    print(k__wgsl())\n";
        let (out, err, code) = compile_and_run("kernel_workgroup", src);
        assert_eq!(code, 0, "{}", err);
        for want in [
            "var<workgroup> t: array<f32, 100>;",
            "@builtin(local_invocation_index) pat_lidx__: u32",
            "for (var pat_i__ = pat_lidx__; pat_i__ < 100u; pat_i__ = pat_i__ + 64u) { t[pat_i__] = f32(); }\nworkgroupBarrier();",
            "coopLoad<coop_mat8x8<f32, A>>(&t[0i], u32(8i))",
            "coopStore(acc, &t[0i], u32(8i))",
            "var<storage, read_write> c: array<f32>",
        ] {
            assert!(out.contains(want), "missing {:?} in\n{}", want, out);
        }
    }

    /// The WGSL of the @kernel `k` of a program: the module-level lines
    /// `top` (one line, or none), then `k` over `a: var GpuBuffer[int32]`,
    /// `u: var GpuBuffer[uint32]`, `f: var GpuBuffer[float32]` and the id `id`,
    /// whose body is `var i = id[0]` (line 16) and the lines `body` (from
    /// line 17); or the compile error, `line:col: message`.
    fn kernel_wgsl(top: &str, body: &str) -> Result<String, String> {
        let src = format!(
            "\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup\n\n{}\n\n@kernel\ndef k(a: var GpuBuffer[int32], u: var GpuBuffer[uint32], f: var GpuBuffer[float32], id: simd[int, 4]):\n    \"\"\"The case.\n\n    a: ints.\n    u: words.\n    f: floats.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n{}\n\ndef main():\n    \"\"\"Print it.\"\"\"\n    print(k__wgsl())\n",
            top, body
        );
        lower_to_mir(&src).map(|l| l.mir.kernels.get("k").cloned().unwrap_or_default())
    }

    fn assert_kernel_has(top: &str, body: &str, wants: &[&str]) {
        let w = kernel_wgsl(top, body).unwrap_or_else(|e| panic!("{}\n{}", body, e));
        for want in wants {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
    }

    fn assert_kernel_error(top: &str, body: &str, at_and_message: &str) {
        match kernel_wgsl(top, body) {
            Ok(w) => panic!("accepted:\n{}\n{}", body, w),
            Err(e) => assert!(e.contains(at_and_message), "{}: want {:?}, got {:?}", body, at_and_message, e),
        }
    }

    /// A @kernel's `range` loops: `range(n)` and a step of 1 are WGSL's own
    /// loop; a step (literal or read at run time), a bound the body changes
    /// and a loop variable it assigns count the passes first, in u32 (the
    /// CPU's values for every int32 bound and step; none for a zero step); a
    /// literal zero step is a compile error.
    #[test]
    fn kernel_wgsl_range_loops() {
        assert_kernel_has("", "    for j in range(4):\n        a[i] = int32(j)", &["for (var j = 0i; j < 4i; j = j + 1) {"]);
        assert_kernel_has("", "    for j in range(1, i):\n        a[i] = int32(j)", &["for (var j = 1i; j < i; j = j + 1) {"]);
        assert_kernel_has(
            "",
            "    for j in range(0, 8, 2):\n        a[i] = int32(j)",
            &[
                "let pat_lo1__ = 0i;",
                "let pat_hi1__ = 8i;",
                "var pat_n1__ = 0u;",
                "if (pat_hi1__ > pat_lo1__) { pat_n1__ = (u32(pat_hi1__) - u32(pat_lo1__) - 1u) / u32((2i)) + 1u; }",
                "for (var pat_j1__ = pat_lo1__; pat_n1__ > 0u; pat_j1__ = pat_j1__ + (2i)) {",
                "pat_n1__ = pat_n1__ - 1u;\n        var j = pat_j1__;\n        a[i] = i32(j);",
            ],
        );
        // a negative literal step: only its direction is counted
        let w = kernel_wgsl("", "    for j in range(8, 0, -3):\n        a[i] = int32(j)").unwrap();
        assert!(w.contains("if (pat_hi1__ < pat_lo1__) { pat_n1__ = (u32(pat_lo1__) - u32(pat_hi1__) - 1u) / (0u - u32((-3i))) + 1u; }"), "{}", w);
        assert!(!w.contains("pat_hi1__ > pat_lo1__"), "{}", w);
        // a step read at run time: both directions, none when it is zero
        assert_kernel_has(
            "",
            "    for j in range(0, i, int(a[1])):\n        a[i] = int32(j)",
            &[
                "let pat_st1__ = i32(a[1i]);",
                "if (pat_st1__ > 0i && pat_hi1__ > pat_lo1__) {",
                "if (pat_st1__ < 0i && pat_hi1__ < pat_lo1__) {",
                "pat_j1__ = pat_j1__ + pat_st1__",
            ],
        );
        // a bound the body changes is read once; so is a `for var` assigned
        assert_kernel_has("", "    var h = 5\n    for j in range(0, h):\n        h = 20", &["let pat_hi1__ = h;", "pat_n1__ > 0u"]);
        // a loop variable binds a name the kernel has not bound
        assert_kernel_error("", "    var j = 3\n    for j in range(0, j):\n        a[i] = int32(j)", "`j` is already bound in this function");
        assert_kernel_has("", "    for var j in range(0, 6):\n        j = j * 10\n        a[i] = int32(j)", &["var j = pat_j1__;\n        j = (j * 10i);"]);
        assert_kernel_error("", "    for j in range(0, 8, 0):\n        a[i] = int32(j)", "17:26: range()'s step is zero");
        assert_kernel_error("", "    for j in range(0, 8, 1, 2):\n        a[i] = int32(j)", "17:14: a @kernel loop is `for i in range(n)`");
    }

    /// A @kernel's `//` and `%` are the floored quotient and remainder of
    /// integers (helper functions for int32, WGSL's `/` and `%` for uint32)
    /// and compile errors for floats; an integer's `**` takes a literal
    /// exponent from 0 to 16, as multiplications, and is a compile error
    /// otherwise.
    #[test]
    fn kernel_wgsl_floor_division_and_powers() {
        assert_kernel_has(
            "",
            "    a[i] = a[i] // a[1]\n    u[i] = u[i] // u[1]\n    var q = i\n    q //= -2",
            &[
                "fn pat_floordiv_i32__(a: i32, b: i32) -> i32 {\n    let q = a / b;\n    if (b == 0i) {\n        return q;\n    }\n    let m = a - q * b;\n    if ((m != 0i) && ((m < 0i) != (b < 0i))) {\n        return q - 1i;\n    }\n    return q;\n}",
                "a[i] = pat_floordiv_i32__(a[i], a[1i]);",
                "u[i] = (u[i] / u[1i]);",
                "q = pat_floordiv_i32__(q, -2i);",
            ],
        );
        assert_kernel_error("", "    f[i] = f[i] // f[1]", "17:12: a @kernel computes `//` on integers: for floats write floor(a / b)");
        // `%`: int32's remainder moved into the divisor's sign by a helper
        // (no sum that overflows), uint32's WGSL's own, a float's refused
        assert_kernel_has(
            "",
            "    a[i] = a[i] % a[1]\n    u[i] = u[i] % u[1]\n    var q = i % -3",
            &[
                "fn pat_mod_i32__(a: i32, b: i32) -> i32 {\n    if (b == 0i) {\n        return 0i;\n    }\n    let m = a - (a / b) * b;\n    if ((m != 0i) && ((m < 0i) != (b < 0i))) {\n        return m + b;\n    }\n    return m;\n}",
                "a[i] = pat_mod_i32__(a[i], a[1i]);",
                "u[i] = (u[i] % u[1i]);",
                "var q = pat_mod_i32__(i, -3i);",
            ],
        );
        assert_kernel_error("", "    f[i] = f[i] % f[1]", "17:12: a @kernel computes `%` on integers: for floats write a - b * floor(a / b)");
        assert_kernel_has(
            "",
            "    a[i] = a[i] ** 3\n    u[i] = u[i] ** 16\n    u[i] = u[i] ** 0\n    a[i] = a[i] ** 1",
            &[
                "fn pat_pow3_i32__(x: i32) -> i32 {\n    return x * x * x;\n}",
                "fn pat_pow16_u32__(x: u32) -> u32 {\n    return x * x * x * x * x * x * x * x * x * x * x * x * x * x * x * x;\n}",
                "a[i] = pat_pow3_i32__(a[i]);",
                "u[i] = 1u;",
                "a[i] = (a[i]);",
            ],
        );
        assert_kernel_error("", "    a[i] = a[i] ** 17", "17:12: a @kernel computes an integer's `x ** k` for a literal k from 0 to 16");
        assert_kernel_error("", "    var x = i ** i", "17:13: a @kernel computes an integer's `x ** k` for a literal k from 0 to 16, as multiplications: another exponent may be negative");
    }

    /// A float's `**` in a @kernel, every exponent, in three forms: a
    /// literal integer one (`3`, `3.0`, `-2`) by repeated squaring from the
    /// exponent's low bit, a negative one the reciprocal; an int read at run
    /// time by the same squarings in a loop; any other by WGSL's `pow`
    /// behind the helper that gives the CPU's answers for a zero exponent,
    /// a base of 1, a zero base and a negative base.
    #[test]
    fn kernel_wgsl_float_powers() {
        assert_kernel_has(
            "",
            "    f[i] = f[i] ** 2\n    f[i] = f[i] ** 5.0\n    f[i] = f[i] ** -3\n    f[i] = f[i] ** 1\n    f[i] = f[i] ** 0\n    f[i] = f[i] ** -1",
            &[
                "fn pat_pow2_f32__(x: f32) -> f32 {\n    let p2 = x * x;\n    return p2;\n}",
                "fn pat_pow5_f32__(x: f32) -> f32 {\n    let p2 = x * x;\n    let p4 = p2 * p2;\n    let r4 = x * p4;\n    return r4;\n}",
                "fn pat_pow3_f32__(x: f32) -> f32 {\n    let p2 = x * x;\n    let r2 = x * p2;\n    return r2;\n}",
                "f[i] = pat_pow2_f32__(f[i]);\n    f[i] = pat_pow5_f32__(f[i]);\n    f[i] = (1.0f / pat_pow3_f32__(f[i]));\n    f[i] = (f[i]);\n    f[i] = 1.0f;\n    f[i] = (1.0f / (f[i]));",
            ],
        );
        // 300 = 256 + 32 + 8 + 4: the squares to p256, the product of the
        // set bits' in their order
        let w = kernel_wgsl("", "    f[i] = f[i] ** 300").unwrap();
        assert!(w.contains("    let p4 = p2 * p2;\n    let p8 = p4 * p4;\n    let r8 = p4 * p8;\n    let p16 = p8 * p8;\n    let p32 = p16 * p16;\n    let r32 = r8 * p32;\n    let p64 = p32 * p32;\n    let p128 = p64 * p64;\n    let p256 = p128 * p128;\n    let r256 = r32 * p256;\n    return r256;"), "{}", w);
        // an int read at run time: the same squarings in a loop
        assert_kernel_has(
            "",
            "    var y = float(f[i])\n    f[i] = float32(y ** i)",
            &[
                "fn pat_powi_f32_i32__(x: f32, n: i32) -> f32 {\n    var m = select(u32(n), 0u - u32(n), n < 0i);\n    var b = x;\n    var r = 1.0f;\n    loop {\n        if ((m & 1u) != 0u) {\n            r = r * b;\n        }\n        m = m >> 1u;\n        if (m == 0u) {\n            break;\n        }\n        b = b * b;\n    }\n    if (n < 0i) {\n        return 1.0f / r;\n    }\n    return r;\n}",
                "f[i] = f32(pat_powi_f32_i32__(y, i));",
            ],
        );
        // any other exponent: pow behind the helper
        assert_kernel_has(
            "",
            "    f[i] = f[i] ** f[1]\n    f[i] = f[i] ** 0.5",
            &[
                "fn pat_powf_f32__(x: f32, y: f32) -> f32 {\n    if ((y == 0.0f) || (x == 1.0f)) {\n        return 1.0f;\n    }",
                "    if (x < 0.0f) {\n        if (!whole) {\n            return bitcast<f32>(bits);\n        }\n        let m = pow(-x, y);\n        return select(m, -m, odd);\n    }\n    return pow(x, y);",
                "f[i] = pat_powf_f32__(f[i], f[1i]);\n    f[i] = pat_powf_f32__(f[i], 0.5f);",
            ],
        );
        // float16: the squarings in f16, pow through float32
        let src = "\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer\n\n@kernel\ndef k(h: var GpuBuffer[float16], id: simd[int, 4]):\n    \"\"\"Doc.\n\n    h: halves.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    h[i] = h[i] ** 3 + h[i] ** h[0] + h[i] ** -2\n\ndef main():\n    \"\"\"Print it.\"\"\"\n    print(k__wgsl())\n";
        let w = lower_to_mir(src).map(|l| l.mir.kernels["k"].clone()).unwrap();
        assert!(w.contains("h[i] = ((pat_pow3_f16__(h[i]) + f16(pat_powf_f32__(f32(h[i]), f32(h[0i])))) + (1.0h / pat_pow2_f16__(h[i])));"), "{}", w);
    }

    /// A module-level constant in a @kernel is its value (computed as the
    /// CPU computes it, at the type the kernel reads it at); a `var` one,
    /// a function, std.math's inf and nan are compile errors; a local
    /// shadows a constant.
    #[test]
    fn kernel_wgsl_module_constants() {
        let top = "N = 16\nM = N * 2 - 1\nEPS = 0.5\nK = float32(0.1)\nU = uint32(4000000000)\nNEG = -2147483648\nON = true";
        assert_kernel_has(
            top,
            "    if i < N and i < M and ON:\n        f[i] = f[i] * K + float32(EPS) + float32(pi)\n        u[i] = U\n        a[i] = int32(NEG)\n    var EPS = 2\n    a[i] = int32(EPS)",
            &[
                "if (((i < 16i) && (i < 31i) && true)) {",
                "f[i] = (((f[i] * 0.10000000149011612f) + f32(0.5f)) + f32(3.141592653589793f));",
                "u[i] = 4000000000u;",
                "a[i] = i32(i32(-2147483648));",
                "var EPS = 2i;",
                "a[i] = i32(EPS);",
            ],
        );
        assert_kernel_error("var V = 3", "    a[i] = int32(V)", "17:18: `V` (line 5) changes at run time and a kernel's WGSL is made at compile time");
        assert_kernel_error("BIG = 5000000000", "    a[i] = int32(BIG)", "17:18: the constant `BIG`: 5000000000 does not fit a kernel's int (int32 in a kernel)");
        assert_kernel_error("S = \"s\"", "    var s = S", "17:5: the module-level `S` (line 5) is not a constant a kernel can read");
        assert_kernel_error("", "    f[i] = float32(inf)", "17:20: `inf` has no WGSL form");
        assert_kernel_error("", "    f[i] = float32(nan)", "17:20: `nan` has no WGSL form");
        assert_kernel_error("def g() -> int:\n    \"\"\"G.\n\n    returns: 1.\n    \"\"\"\n    return 1", "    var h = g", "22:5: a @kernel cannot read the function `g`");
    }

    /// The literals, types and constructs a @kernel's WGSL would get wrong
    /// or the device would refuse: compile errors at their construct, or
    /// the form with the CPU's meaning.
    #[test]
    fn kernel_wgsl_literals_types_and_forms() {
        assert_kernel_error("", "    var big = 5000000000", "17:15: the literal 5000000000 does not fit a kernel's int");
        assert_kernel_error("", "    f[i] = 1e39", "17:12: the literal is beyond float32's range");
        assert_kernel_error("", "    var y: uint8 = 3", "17:20: uint8 is not a kernel type: a kernel computes in 32-bit words, use uint32");
        assert_kernel_error("", "    var y = int16(i)", "17:13: int16 is not a kernel type");
        assert_kernel_error("", "    a[i] = a[i] << 32", "17:20: a shift by 32");
        assert_kernel_error("", "    var x = id[4]", "17:16: the index 4 is outside the value");
        assert_kernel_error("", "    var t = (1, 2)", "17:13: a @kernel body cannot contain a tuple");
        assert_kernel_error("", "    assert i > 0", "17:5: a @kernel body cannot contain an `assert`");
        assert_kernel_error("", "    var b = a", "17:5: a @kernel cannot bind its buffer `a` to another name");
        assert_kernel_error("", "    var z = i or 3", "17:13: a @kernel's `and` and `or` take bools");
        assert_kernel_has(
            "",
            "    a[i] = a[i] << 2\n    a[i] = a[i] >> i\n    u[i] = u[i] >> uint32(3)\n    var x = int32(-2147483648)\n    u[i] = uint32(3000000000)\n    var c = not (0 < i < 10)\n    var d = not i\n    var p = +i\n    a[i] + 1\n    for _ in range(2):\n        var type = 1",
            &[
                "a[i] = (a[i] << 2u);",
                "a[i] = (a[i] >> (u32(i) & 31u));",
                "u[i] = (u[i] >> (u32(3u) & 31u));",
                "var x = i32(i32(-2147483648));",
                "var c = (!((0i < i) && (i < 10i)));",
                "var d = (i == 0i);",
                "var p = (i);",
                "_ = (a[i] + 1i);",
                "for (var pat____ = 0i; pat____ < 2i; pat____ = pat____ + 1) {",
                "var pat_type__ = 1i;",
            ],
        );
        // a Workgroup's length is its type's
        let src = "\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup\n\n@kernel\ndef k(a: var GpuBuffer[float32], t: Workgroup[float32, 8], local_id: simd[int, 4]):\n    \"\"\"Doc.\n\n    a: data.\n    t: tile.\n    local_id: the invocation.\n    \"\"\"\n    a[local_id[0]] = float32(len(t))\n\ndef main():\n    \"\"\"Print it.\"\"\"\n    print(k__wgsl())\n";
        let w = lower_to_mir(src).map(|l| l.mir.kernels["k"].clone()).unwrap();
        assert!(w.contains("a[local_id[0i]] = f32(8i);"), "{}", w);
    }

    /// A @kernel's buffers hold the 4-byte words it reads (2-byte float16):
    /// GpuBuffer[int] (8 bytes on the host), [bool], [char], the integers
    /// narrower or wider than 32 bits, and Workgroup arrays of those
    /// integers are compile errors naming the type to use; `in` too.
    #[test]
    fn kernel_element_types_and_in() {
        let sig = |p: &str| {
            format!("\"\"\"Kernel.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup, AtomicBuffer\n\n@kernel\ndef k({}, id: simd[int, 4]):\n    \"\"\"Doc.\n\n    b: data.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n\ndef main():\n    \"\"\"Print it.\"\"\"\n    print(k__wgsl())\n", p)
        };
        for (p, want) in [
            ("b: GpuBuffer[int]", "5:1: @kernel `k`: parameter `b`: a kernel reads GpuBuffer[int] as 32-bit words: the host holds 8-byte ints, use GpuBuffer[int32]"),
            ("b: GpuBuffer[bool]", "use GpuBuffer[uint32]"),
            ("b: GpuBuffer[char]", "use GpuBuffer[uint32]"),
            ("b: GpuBuffer[uint8]", "a kernel reads GpuBuffer[uint8] as 32-bit words: use uint32"),
            ("b: GpuBuffer[int16]", "use int32"),
            ("b: AtomicBuffer[float32]", "5:1: @kernel `k`: parameter `b`: an AtomicBuffer holds uint32 or int32, not float32"),
            ("b: AtomicBuffer[uint64]", "5:1: @kernel `k`: parameter `b`: AtomicBuffer[uint64]: atomics on 64-bit words are not in pat's kernels (Metal has only their max and min)"),
            ("b: AtomicBuffer[int]", "use AtomicBuffer[int32]"),
            ("b: Workgroup[AtomicBuffer[uint32], 8]", "5:1: @kernel `k`: parameter `b`: atomics in workgroup memory are not in pat's kernels"),
            ("b: Workgroup[uint16, 8]", "5:1: @kernel `k`: parameter `b`: Workgroup[uint16, N] would compute in 32-bit words: use uint32"),
        ] {
            let e = lower_to_mir(&sig(p)).err().unwrap_or_else(|| panic!("{}: accepted", p));
            assert!(e.contains(want), "{}: {}", p, e);
        }
        for p in ["b: GpuBuffer[int32]", "b: GpuBuffer[uint32]", "b: GpuBuffer[float16]", "b: GpuBuffer[uint64]", "b: AtomicBuffer[uint32]", "b: AtomicBuffer[int32]", "b: Workgroup[int, 8]", "b: Workgroup[bool, 8]"] {
            assert!(lower_to_mir(&sig(p)).is_ok(), "{}: refused", p);
        }
        assert_kernel_error("", "    if i in [1, 2]:\n        a[i] = 1", "17:8: a @kernel has no `in` or `not in`");
        assert_kernel_error("", "    if a[0] not in a:\n        a[i] = 1", "17:8: a @kernel has no `in` or `not in`");
    }

    /// A program of kernels and kernel functions (`defs`, from line 5),
    /// then a main printing `k__wgsl()`: the kernels' WGSL by name, or the
    /// compile error, `line:col: message`.
    fn kernels_of(defs: &str) -> Result<std::collections::HashMap<String, String>, String> {
        let src = format!("\"\"\"Kernels.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", defs);
        lower_to_mir(&src).map(|l| l.mir.kernels)
    }

    /// An augmented assignment to an element of a kernel's buffer or of
    /// its workgroup memory is the assignment of the operator's value
    /// (`buf[i] += x` was refused as a mutation through a shared borrow,
    /// where `buf[i] = buf[i] + x` was accepted).
    #[test]
    fn kernel_wgsl_augmented_assignment_to_a_buffer() {
        let k = kernels_of("@kernel\ndef k(a: var GpuBuffer[int32], f: var GpuBuffer[float32], r: GpuBuffer[float32], t: Workgroup[int32, 4], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    f: floats.\n    r: read.\n    t: shared.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    a[i] += int32(7)\n    a[i] //= int32(4)\n    f[i] *= r[i]\n    t[0] += int32(1)\n").expect("the kernel lowers");
        let w = &k["k"];
        for want in [
            "var<storage, read_write> a: array<i32>;",
            "var<storage, read_write> f: array<f32>;",
            "var<storage, read> r: array<f32>;",
            "a[i] = (a[i] + i32(7i));",
            "a[i] = pat_floordiv_i32__(a[i], i32(4i));",
            "f[i] = (f[i] * r[i]);",
            "t[0i] = (t[0i] + i32(1i));",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
    }

    /// A coop_store's offset, stride and matrix that are not a literal
    /// or a name are bound before the store: naga 29's SPIR-V writer
    /// reads them where it writes the store and stops on an expression
    /// there ("Expression [n] is not cached"; cooperative-matrix products
    /// on an NVIDIA card). Literals and a named matrix stay in place.
    #[test]
    fn kernel_wgsl_coop_store_binds_its_operands() {
        let k = kernels_of("@kernel\ndef k(a: GpuBuffer[float16], c: var GpuBuffer[float16], p: GpuBuffer[uint32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: in.\n    c: out.\n    p: words.\n    id: the invocation.\n    \"\"\"\n    var ld = int(p[0])\n    var m: CoopMat[16, 16, float16, A] = coop_load(a, ld + 1, ld)\n    coop_store(c, ld * 2, ld, m)\n    coop_store(c, 0, 16, m)\n").expect("the kernel lowers");
        let w = &k["k"];
        for want in [
            "let pat_co1__ = (ld * 2i);",
            "let pat_cs1__ = u32(ld);",
            "coopStore(m, &c[pat_co1__], pat_cs1__);",
            "coopStore(m, &c[0i], u32(16i));",
            "coopLoad<coop_mat16x16<f16, A>>(&a[(ld + 1i)], u32(ld))",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
    }

    /// A @kernel's scalar parameters: the parameter words are one more
    /// read-only storage binding after the buffers (a hand-made
    /// `p: GpuBuffer[uint32]` is a buffer among the others), each scalar
    /// read once at the entry's start (a `var` one as a `var`); an `int`
    /// scalar is a loop bound, a divisor, an index as a local is.
    #[test]
    fn kernel_wgsl_scalar_parameters() {
        let k = kernels_of("@kernel\ndef k(a: var GpuBuffer[int32], n: int, x: float, p: GpuBuffer[uint32], u: uint32, b: bool, m: int32, h: float32, c: var int, s: int, id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    n: n.\n    x: x.\n    p: words.\n    u: u.\n    b: b.\n    m: m.\n    h: h.\n    c: c.\n    s: s.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    c += 1\n    var s2 = s\n    s2 = s2 * 2\n    for j in range(n):\n        a[j] = int32(i // n + i % n) + m\n    a[n] = int32(c + s2) + int32(p[0] + u) * int32(1 if b else 0) + int32(x + float(h))").unwrap();
        let w = &k["k"];
        for want in [
            "@group(0) @binding(0) var<storage, read_write> a: array<i32>;\n@group(0) @binding(1) var<storage, read> p: array<u32>;\n@group(0) @binding(2) var<storage, read> pat_params__: array<u32>;\n",
            "let n: i32 = bitcast<i32>(pat_params__[0u]);\nlet x: f32 = bitcast<f32>(pat_params__[1u]);\nlet u: u32 = pat_params__[2u];\nlet b: bool = (pat_params__[3u] != 0u);\nlet m: i32 = bitcast<i32>(pat_params__[4u]);\nlet h: f32 = bitcast<f32>(pat_params__[5u]);\nvar c: i32 = bitcast<i32>(pat_params__[6u]);\nlet s: i32 = bitcast<i32>(pat_params__[7u]);\nvar id = ",
            "for (var j = 0i; j < n; j = j + 1) {",
            "pat_floordiv_i32__(i, n)",
            "pat_mod_i32__(i, n)",
            "a[n] = ",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
        // no scalar: no words' binding
        let k = kernels_of("@kernel\ndef k(a: var GpuBuffer[int32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = 1").unwrap();
        assert!(!k["k"].contains("pat_params__"), "{}", k["k"]);
        // a kernel binds a name once, as a CPU function does: a
        // parameter or a local declared again is the checker's error
        let e = kernels_of("@kernel\ndef k(a: var GpuBuffer[int32], n: int, id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    n: n.\n    id: the invocation.\n    \"\"\"\n    var n = n + 1\n    a[0] = int32(n)").unwrap_err();
        assert!(e.contains("`n` is already bound in this function (the parameter `n`)"), "{}", e);
        let e = kernels_of("@kernel\ndef k(a: var GpuBuffer[int32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    var i = 2.5\n    a[0] = int32(i)").unwrap_err();
        assert!(e.contains("13:5: `i` is already bound in this function (bound at line 12:5)"), "{}", e);
    }

    /// Kernel functions: each WGSL function once, under `pat_fn_<name>__`
    /// (a function named like WGSL's own, a parameter named like a WGSL
    /// word or like a buffer of its caller), into each kernel that reaches
    /// it and no other; a local copy of a parameter changes; a loop
    /// that only returns ends in a `return` no pass reaches; literals
    /// typed by the parameter; keywords and defaults; float16.
    #[test]
    fn kernel_wgsl_kernel_functions() {
        let defs = "@kernel\ndef mix(a: int, select: int, t: bool = false) -> int:\n    \"\"\"M.\n\n    a: a.\n    select: s.\n    t: t.\n    returns: r.\n    \"\"\"\n    return select if t else a\n\n@kernel\ndef up(x: int) -> int:\n    \"\"\"U.\n\n    x: x.\n    returns: r.\n    \"\"\"\n    var y = x\n    y += 1\n    while true:\n        if y > 10:\n            return y\n        y = mix(y, y * 2, t=true)\n\n@kernel\ndef half(v: float32) -> float32:\n    \"\"\"H.\n\n    v: v.\n    returns: r.\n    \"\"\"\n    return v * 0.5\n\n@kernel\ndef h16(v: float16) -> float16:\n    \"\"\"F.\n\n    v: v.\n    returns: r.\n    \"\"\"\n    return v + v\n\n@kernel\ndef v4(v: simd[float32, 4]) -> simd[float32, 4]:\n    \"\"\"V.\n\n    v: v.\n    returns: r.\n    \"\"\"\n    return v * 2.0\n\n@kernel\ndef k(a: var GpuBuffer[int32], f: var GpuBuffer[float32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    f: floats.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    a[i] = int32(up(mix(i, 3)) + up(1))\n    f[i] = half(1) + half(f[i]) + v4(simd([1.0, 2.0, 3.0, 4.0]))[0]\n\n@kernel\ndef k2(a: var GpuBuffer[int32], id: simd[int, 4]):\n    \"\"\"K2.\n\n    a: ints.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = int32(mix(1, 2)) + int32(wu(2))\n\n@kernel\ndef wu(x: uint32) -> uint32:\n    \"\"\"W.\n\n    x: x.\n    returns: r.\n    \"\"\"\n    return x\n\n@kernel\ndef k3(a: var GpuBuffer[float16], id: simd[int, 4]):\n    \"\"\"K3.\n\n    a: halves.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = h16(a[id[0]])\n";
        let k = kernels_of(defs).unwrap();
        let w = &k["k"];
        for want in [
            "fn pat_fn_mix__(a: i32, pat_select__: i32, t: bool) -> i32 {\n    return select(a, pat_select__, t);\n}\n",
            "fn pat_fn_up__(x: i32) -> i32 {\n    var y = x;\n    y = (y + 1i);\n    while (true) {\n        if ((y > 10i)) {\n            return y;\n        }\n        y = pat_fn_mix__(y, (y * 2i), true);\n    }\n    return i32();\n}\n",
            "fn pat_fn_half__(v: f32) -> f32 {\n    return (v * 0.5f);\n}\n",
            "fn pat_fn_v4__(v: vec4<f32>) -> vec4<f32> {",
            "a[i] = i32((pat_fn_up__(pat_fn_mix__(i, 3i, false)) + pat_fn_up__(1i)));",
            "(pat_fn_half__(1.0f) + pat_fn_half__(f[i]))",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
        assert_eq!(w.matches("fn pat_fn_mix__(").count(), 1, "{}", w);
        assert!(!w.contains("h16") && !w.contains("enable f16"), "{}", w);
        assert!(k["k2"].contains("fn pat_fn_mix__(") && !k["k2"].contains("pat_fn_up__"), "{}", k["k2"]);
        assert!(k["k2"].contains("i32(pat_fn_wu__(2u))"), "{}", k["k2"]);
        assert!(k["k3"].starts_with("enable f16;\n") && k["k3"].contains("fn pat_fn_h16__(v: f16) -> f16 {"), "{}", k["k3"]);
        // no CPU code, no companions
        let l = lower_to_mir(&format!("\"\"\"Kernels.\"\"\"\n\nfrom std.gpu import GpuBuffer, Workgroup\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", defs)).unwrap();
        let fns: Vec<&str> = l.mir.stmts.iter().filter_map(|s| match &s.kind {
            crate::mir::MirStmtKind::FuncDef(f) => Some(f.name.as_str()),
            _ => None,
        }).collect();
        for gone in ["mix", "up", "half", "h16", "v4", "mix__wgsl", "mix__params"] {
            assert!(!fns.contains(&gone), "{}: {:?}", gone, fns);
        }
        for kept in ["k__wgsl", "k__params", "k2__wgsl", "k3__params"] {
            assert!(fns.contains(&kept), "{}: {:?}", kept, fns);
        }
    }

    /// A kernel function taking its caller's memory: one WGSL function per
    /// set of bindings it is called with, reading them by their names; a
    /// local named as one of them renamed; a loop bound the body may write
    /// through a call is read as the CPU reads it (the counted loop).
    #[test]
    fn kernel_wgsl_buffer_functions() {
        let defs = [
            "@kernel\ndef pick(a: GpuBuffer[uint32], b: GpuBuffer[uint32], j: int) -> uint32:\n    \"\"\"P.\n\n    a: a.\n    b: b.\n    j: j.\n    returns: r.\n    \"\"\"\n    var o = a[j]\n    return o + b[j] + uint32(len(a))",
            "@kernel\ndef put(o: var GpuBuffer[uint32], w: Workgroup[uint32, 8], j: int) -> int:\n    \"\"\"Q.\n\n    o: o.\n    w: w.\n    j: j.\n    returns: r.\n    \"\"\"\n    o[j] = w[j] + pick(o, o, j)\n    return j",
            "@kernel\ndef k(x: GpuBuffer[uint32], y: GpuBuffer[uint32], o: var GpuBuffer[uint32], w: Workgroup[uint32, 8], id: simd[int, 4]):\n    \"\"\"K.\n\n    x: x.\n    y: y.\n    o: o.\n    w: w.\n    id: the invocation.\n    \"\"\"\n    var i = id[0]\n    o[i] = pick(x, y, i) + pick(y, x, i) + pick(x, y, 0)\n    for t in range(int(o[0])):\n        _ = put(o, w, t)",
        ]
        .join("\n\n");
        let k = kernels_of(&defs).unwrap();
        let w = &k["k"];
        for want in [
            "fn pat_fn_pick__on1__(j: i32) -> u32 {\n    var o = x[j];\n    return ((o + y[j]) + u32(i32(arrayLength(&x))));\n}\n",
            "fn pat_fn_pick__on2__(j: i32) -> u32 {\n    var o = y[j];\n",
            // `o` is the binding read: the local is renamed
            "fn pat_fn_pick__on3__(j: i32) -> u32 {\n    var pat_l_o__ = o[j];\n    return ((pat_l_o__ + o[j]) + u32(i32(arrayLength(&o))));\n}\n",
            "fn pat_fn_put__on1__(j: i32) -> i32 {\n    o[j] = (w[j] + pat_fn_pick__on3__(j));\n",
            "o[i] = ((pat_fn_pick__on1__(i) + pat_fn_pick__on2__(i)) + pat_fn_pick__on1__(0i));",
            "@group(0) @binding(2) var<storage, read_write> o: array<u32>;",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
        assert!(!w.contains("fn pat_fn_pick__("), "{}", w);
        assert!(!w.contains("for (var t = 0i; t < i32(o[0i]);"), "the bound is read once:\n{}", w);
        // a function given no memory, called alone, is written once
        assert_eq!(w.matches("fn pat_fn_pick__on").count(), 3, "{}", w);
    }

    /// The errors of kernel functions and scalar parameters, at their line
    /// and column.
    #[test]
    fn kernel_function_errors() {
        let f = |sig: &str, body: &str| format!("@kernel\ndef {}:\n    \"\"\"F.\"\"\"\n{}", sig, body);
        let user = "\n\n@kernel\ndef k(a: var GpuBuffer[int32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = int32(f(id[0]))";
        for (defs, want) in [
            // called from the CPU
            (
                "@kernel\ndef sq(x: float32) -> float32:\n    \"\"\"S.\"\"\"\n    return x * x\n\ndef cpu() -> float32:\n    \"\"\"C.\"\"\"\n    return sq(float32(2.0))".to_string(),
                "12:12: `sq` is a kernel function: it runs on the GPU only, called from a @kernel body",
            ),
            (
                "@kernel\ndef sq(x: float32) -> float32:\n    \"\"\"S.\"\"\"\n    return x * x\n\ndef cpu():\n    \"\"\"C.\"\"\"\n    var g = sq".to_string(),
                "12:13: `sq` is a kernel function",
            ),
            // a cycle, at the call that closes it
            (
                format!("{}\n\n{}{}", f("f(x: int) -> int", "    return g(x) + 1"), f("g(x: int) -> int", "    if x > 0:\n        return f(x - 1)\n    return 0"), user),
                "14:16: a kernel function cannot reach itself (WGSL has no recursion): `f` -> `g` -> `f`",
            ),
            (f("f(x: int) -> int", "    return f(x)"), "8:12: a kernel function cannot reach itself (WGSL has no recursion): `f` -> `f`"),
            // a buffer of a kernel function: written without `var`, given
            // by the caller as no `var`, as no name, with a default; a
            // buffer element type a kernel has no word of
            (
                format!("{}{}", f("f(a: GpuBuffer[int32], i: int) -> int", "    a[i] = int32(1)\n    return i"), user),
                "8:5: cannot write to the buffer `a`: a @kernel's buffer declared without `var` is read-only",
            ),
            (
                format!(
                    "{}\n\n@kernel\ndef k(a: GpuBuffer[int32], o: var GpuBuffer[int32], id: simd[int, 4]):\n    \"\"\"K.\n\n    a: ints.\n    o: out.\n    id: the invocation.\n    \"\"\"\n    o[0] = int32(f(a, 0))",
                    f("f(a: var GpuBuffer[int32], i: int) -> int", "    a[i] = int32(1)\n    return i")
                ),
                "19:20: cannot mutably borrow through a shared borrow of `a` (a parameter)",
            ),
            (f("f(a: GpuBuffer[int32] = 0, i: int = 0) -> int", "    return i"), "@kernel `f`: parameter `a`: a buffer takes no default"),
            (f("f(a: GpuBuffer[int], i: int) -> int", "    return i"), "5:1: @kernel `f`: parameter `a`: a kernel reads GpuBuffer[int] as 32-bit words"),
            (f("f(w: var Workgroup[uint32, 8], i: int) -> int", "    return i"), "5:1: @kernel `f`: parameter `w`: a Workgroup array takes no `var`"),
            (f("f(x: var int) -> int", "    return x"), "5:1: @kernel `f`: parameter `x`: a kernel function takes its scalars as values"),
            (f("f(x: str) -> int", "    return 0"), "5:1: @kernel `f` returns a value, so it is a kernel function, called from kernels: its parameter `x` has type `str`"),
            (f("f(x: int) -> str", "    return \"\""), "5:1: @kernel `f` returns `str`, where a kernel function returns int (int32 in a kernel)"),
            (f("f(x: int, y: int = int(2.5)) -> int", "    return x"), "6:24: @kernel `f`: parameter `y`: a kernel function's default is a literal"),
            ("@kernel(WorkgroupSize[8, 1, 1])\ndef f(x: int) -> int:\n    \"\"\"F.\"\"\"\n    return x".to_string(), "5:1: @kernel `f` returns a value, so it is a kernel function, called from kernels: it has no workgroup size"),
            (f("f(x: int) -> int", "    if x > 0:\n        return 1"), "8:5: `f` can reach its end without a `return`: the `if` at line 8 has no `else`"),
            // a body construct, reported whether a kernel calls it or not
            (f("f(x: int) -> int", "    var l = [x]\n    return x"), "8:13: a @kernel body cannot contain a list"),
            // its own scope: its caller's buffer is no name of it
            (format!("{}{}", f("f(i: int) -> int", "    return int(a[i])"), user), "8:16: undefined name `a`"),
            // a CPU function called from a kernel
            (
                format!("def g(x: int) -> int:\n    \"\"\"G.\"\"\"\n    return x\n\n{}{}", f("f(i: int) -> int", "    return g(i)"), user),
                "12:12: a @kernel body cannot call `g`",
            ),
            // the scalar types of an entry point
            (f("k(a: var GpuBuffer[float32], h: float16, id: simd[int, 4])", "    a[id[0]] = float32(h)"), "5:1: @kernel `k`: parameter `h` has type `float16`: a kernel's scalar parameter is one 32-bit word"),
            (f("k(a: var GpuBuffer[float32], h: int8, id: simd[int, 4])", "    a[id[0]] = float32(h)"), "5:1: @kernel `k`: parameter `h` has type `int8`"),
            (f("k(a: var GpuBuffer[float32], h: uint16, id: simd[int, 4])", "    a[id[0]] = float32(h)"), "5:1: @kernel `k`: parameter `h` has type `uint16`"),
        ] {
            match kernels_of(&defs) {
                Ok(_) => panic!("accepted:\n{}", defs),
                Err(e) => assert!(e.contains(want), "{}\nwant {:?}\ngot {:?}", defs, want, e),
            }
        }
    }

    /// `<name>__params(...)`: one word a scalar, in their order: an int
    /// and an int32 their two's-complement word, a float its float32 bits
    /// (rounded), a bool 0 or 1; an int outside int32's range a panic
    /// naming the kernel and the parameter. Plain host code.
    #[test]
    #[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
    fn kernel_params_companion_words() {
        let src = "\"\"\"Words.\"\"\"\n\nfrom std.gpu import GpuBuffer\n\n@kernel\ndef k(a: var GpuBuffer[float32], n: int, x: float, b: bool, m: int32, u: uint32, h: float32, off: bool, id: simd[int, 4]):\n    \"\"\"K.\n\n    a: a.\n    n: n.\n    x: x.\n    b: b.\n    m: m.\n    u: u.\n    h: h.\n    off: off.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = float32(x)\n\n@kernel\ndef bare(a: var GpuBuffer[float32], id: simd[int, 4]):\n    \"\"\"No scalar.\n\n    a: a.\n    id: the invocation.\n    \"\"\"\n    a[id[0]] = 0.0\n\ndef main():\n    \"\"\"Print the words.\"\"\"\n    print(k__params(-7, 0.1, true, int32(-2147483648), uint32(4000000000), float32(-2.5), false))\n    print(k__params(2147483647, 1e40, false, int32(5), uint32(0), float32(0.0), true))\n    print(bare__params())\n    print(k__params(-2147483648, 1.0, true, int32(0), uint32(0), float32(1.0), true))\n    print(k__params(2147483648, 1.0, true, int32(0), uint32(0), float32(1.0), true))\n";
        let (out, err, code) = compile_and_run("kernel_params", src);
        assert_eq!(
            out,
            "[4294967289, 1036831949, 1, 2147483648, 4000000000, 3223322624, 0]\n[2147483647, 2139095040, 0, 5, 0, 0, 1]\n[]\n[2147483648, 1065353216, 1, 0, 0, 1065353216, 1]\n",
            "{}",
            err
        );
        assert_ne!(code, 0);
        assert!(err.contains("k__params: the parameter `n` of the @kernel `k` is an int32 in the kernel: 2147483648 is outside -2147483648 to 2147483647"), "{}", err);
    }

    /// std.gpu's names the kernels of the tests below read.
    const GPU_NAMES: &str = "GpuBuffer, Workgroup, AtomicBuffer, f32_bits, f32_from_bits, subgroup_size, subgroup_invocation, subgroup_add, subgroup_mul, subgroup_min, subgroup_max, subgroup_and, subgroup_or, subgroup_xor, subgroup_all, subgroup_any, subgroup_exclusive_add, subgroup_inclusive_add, subgroup_exclusive_mul, subgroup_inclusive_mul, subgroup_ballot, subgroup_broadcast_first, subgroup_broadcast, subgroup_shuffle, subgroup_shuffle_xor, subgroup_shuffle_up, subgroup_shuffle_down, subgroup_barrier";

    /// A program of the module-level lines `defs` (from line 5) importing
    /// GPU_NAMES: its kernels' WGSL by name, or the compile error,
    /// `line:col: message`.
    fn gpu_kernels_of(defs: &str) -> Result<std::collections::HashMap<String, String>, String> {
        let src = format!("\"\"\"Kernels.\"\"\"\n\nfrom std.gpu import {}\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", GPU_NAMES, defs);
        lower_to_mir(&src).map(|l| l.mir.kernels)
    }

    /// The @kernel `k(<params>, id: simd[int, 4])` (line 5), its body `var
    /// i = id[0]` (line 8) then the lines `body` (from line 9), after the
    /// module-level lines `defs` when there are any (their lines first).
    fn gpu_kernel(params: &str, body: &str) -> String {
        format!("@kernel\ndef k({}, id: simd[int, 4]):\n    \"\"\"K.\"\"\"\n    var i = id[0]\n{}", params, body)
    }

    /// Atomics: an AtomicBuffer parameter is `array<atomic<T>>`, bound
    /// read-write whatever the body does; each method is WGSL's atomic
    /// builtin on `&buf[i]` (compare_exchange the weak form's
    /// `.exchanged`, store a statement); the operands of a method that is
    /// its statement's value are bound to `let`s first unless they are
    /// literals or names; a range bound reading an atomic is read once.
    #[test]
    fn kernel_wgsl_atomics() {
        let k = gpu_kernels_of(&gpu_kernel(
            "x: GpuBuffer[float32], cnt: AtomicBuffer[uint32], a: AtomicBuffer[int32], o: var GpuBuffer[int32], limit: float32",
            "    if i < len(x) and x[i] > limit:\n        cnt.add(0, uint32(1))\n    var old = a.add(i % 4, int32(i) * int32(2))\n    a.store(4, a.load(5))\n    o[i] = a.sub(1, int32(3)) + a.max(2, int32(i)) + a.min(3, int32(-i)) + a.exchange(6, old)\n    o[0] = int32(cnt.bit_and(0, uint32(7)) + cnt.bit_or(1, uint32(i)) + cnt.bit_xor(2, uint32(255)))\n    while not a.compare_exchange(7, int32(0), int32(i)):\n        pass\n    for j in range(int(a.load(8))):\n        o[j] = int32(len(a) + cnt.len())",
        ))
        .unwrap();
        let w = &k["k"];
        for want in [
            "@group(0) @binding(0) var<storage, read> x: array<f32>;\n@group(0) @binding(1) var<storage, read_write> cnt: array<atomic<u32>>;\n@group(0) @binding(2) var<storage, read_write> a: array<atomic<i32>>;",
            "        _ = atomicAdd(&cnt[0i], u32(1u));\n",
            "    let pat_a1__ = pat_mod_i32__(i, 4i);\n    let pat_a2__ = (i32(i) * i32(2i));\n    var old = atomicAdd(&a[pat_a1__], pat_a2__);\n",
            "    let pat_a3__ = atomicLoad(&a[5i]);\n    atomicStore(&a[4i], pat_a3__);\n",
            "atomicSub(&a[1i], i32(3i))",
            "atomicMax(&a[2i], i32(i))",
            "atomicMin(&a[3i], i32((-i)))",
            "atomicExchange(&a[6i], old)",
            "atomicAnd(&cnt[0i], u32(7u))",
            "atomicOr(&cnt[1i], u32(i))",
            "atomicXor(&cnt[2i], u32(255u))",
            "while ((!atomicCompareExchangeWeak(&a[7i], i32(0i), i32(i)).exchanged)) {",
            "let pat_hi4__ = i32(atomicLoad(&a[8i]));",
            "(i32(arrayLength(&a)) + i32(arrayLength(&cnt)))",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
    }

    /// The errors of atomics, at their line and column: plain indexing of
    /// an AtomicBuffer, an atomic of another element type or of workgroup
    /// memory, an atomic's method where WGSL would compute it otherwise
    /// than once in its place.
    #[test]
    fn kernel_atomic_errors() {
        let params = "a: AtomicBuffer[int32], o: var GpuBuffer[int32], t: Workgroup[uint32, 8]";
        for (body, want) in [
            ("    o[0] = a[0]", "9:12: an AtomicBuffer is read and written by its methods: `buf.load(i)`, `buf.store(i, v)`, `buf.add(i, v)`"),
            ("    a[0] = int32(1)", "9:5: an AtomicBuffer is read and written by its methods"),
            ("    a[0] += int32(1)", "9:5: an AtomicBuffer is read and written by its methods"),
            ("    t.add(0, uint32(1))", "9:5: a Workgroup has no `add`: a kernel's atomics are an AtomicBuffer parameter's (storage); atomics in workgroup memory are not in pat's kernels"),
            ("    o[0] = a.add(0, int32(1)) if i > 0 else int32(0)", "9:12: an atomic's method in a branch of a conditional expression: WGSL's select computes both branches; write an `if` statement"),
            ("    if 0 < a.load(0) < 5:\n        o[0] = int32(1)", "9:12: an atomic's method in the middle of a comparison chain (WGSL reads that operand twice)"),
            ("    var c = a\n    o[0] = int32(1)", "9:5: a @kernel cannot bind its buffer `a` to another name"),
        ] {
            match gpu_kernels_of(&gpu_kernel(params, body)) {
                Ok(_) => panic!("accepted:\n{}", body),
                Err(e) => assert!(e.contains(want), "{}\nwant {:?}\ngot {:?}", body, want, e),
            }
        }
        let e = gpu_kernels_of("@kernel\ndef f(a: var AtomicBuffer[int32]) -> int:\n    \"\"\"F.\"\"\"\n    return 0").unwrap_err();
        assert!(e.contains("5:1: @kernel `f`: parameter `a`: an AtomicBuffer takes no `var`"), "{}", e);
    }

    /// A buffer a @kernel writes is declared `var`: a write to one
    /// declared without it (an element's assignment, an augmented one,
    /// one under a condition or in a loop, a tuple's target, the
    /// assignment of a kernel function's result, `coop_store`) is a
    /// compile error at the write, naming the buffer, with the fix. `var`
    /// on an AtomicBuffer or a Workgroup array is a compile error at the
    /// kernel; a local bound to a buffer is refused, `var` or not.
    #[test]
    fn kernel_buffer_written_is_declared_var() {
        let params = "a: GpuBuffer[float32], b: var GpuBuffer[float32], h: GpuBuffer[float16], t: Workgroup[float32, 8]";
        let fix = |b: &str, t: &str| {
            format!("cannot write to the buffer `{0}`: a @kernel's buffer declared without `var` is read-only\n  help: declare it `{0}: var {1}` (the kernel then binds it read_write)", b, t)
        };
        let a = fix("a", "GpuBuffer[float32]");
        let kf = "@kernel\ndef kf(x: float32) -> float32:\n    \"\"\"F.\"\"\"\n    return x * 2.0\n\n";
        for (defs, want) in [
            (gpu_kernel(params, "    a[i] = 1.0"), format!("9:5: {}", a)),
            (gpu_kernel(params, "    a[i] += b[i]"), format!("9:5: {}", a)),
            (gpu_kernel(params, "    if i > 3:\n        b[i] = 0.0\n    else:\n        a[i] = b[i]"), format!("12:9: {}", a)),
            (gpu_kernel(params, "    for j in range(4):\n        while j < 2:\n            a[j] = t[j]"), format!("11:13: {}", a)),
            (gpu_kernel(params, "    b[i], a[i + 1] = a[i + 1], b[i]"), format!("9:11: {}", a)),
            (format!("{}{}", kf, gpu_kernel(params, "    b[i] = kf(a[i])\n    a[i] = kf(b[i])")), format!("15:5: {}", a)),
            (
                gpu_kernel(params, "    var m: CoopMat[8, 8, float16, C] = coop_mat()\n    coop_store(h, 0, 8, m)"),
                format!("10:5: {}", fix("h", "GpuBuffer[float16]")),
            ),
            (gpu_kernel(params, "    var row = b\n    row[i] = 1.0"), "9:5: a @kernel cannot bind its buffer `b` to another name: index `b` itself".to_string()),
            (gpu_kernel(params, "    var row = a\n    row[i] = 1.0"), "9:5: a @kernel cannot bind its buffer `a` to another name: index `a` itself".to_string()),
            (
                gpu_kernel("n: var AtomicBuffer[uint32]", "    n.add(0, uint32(1))"),
                "5:1: @kernel `k`: parameter `n`: an AtomicBuffer takes no `var`: its methods write it (`store`, `add`, ...) and it is always bound read_write\n  help: declare it `n: AtomicBuffer[uint32]`".to_string(),
            ),
            (
                gpu_kernel("t: var Workgroup[float32, 8]", "    t[0] = 1.0"),
                "5:1: @kernel `k`: parameter `t`: a Workgroup array takes no `var`: it is the workgroup's own memory, which the body writes as it writes a local\n  help: declare it `t: Workgroup[float32, 8]`".to_string(),
            ),
        ] {
            match gpu_kernels_of(&defs) {
                Ok(_) => panic!("accepted:\n{}", defs),
                Err(e) => assert!(e.contains(&want), "{}\nwant {:?}\ngot {:?}", defs, want, e),
            }
        }
    }

    /// A buffer's access is the body's: one it writes (declared `var`,
    /// the checker's rule) is `read_write`, any other `read`, a `var`
    /// buffer the body never writes too (accepted, as a CPU function's
    /// `var` parameter is): `var` changes nothing in the WGSL; an
    /// AtomicBuffer is `read_write` without `var`; a `var` float16 buffer
    /// enables f16; a Workgroup array is written without `var`.
    #[test]
    fn kernel_wgsl_access_from_the_writes() {
        let k = gpu_kernels_of(&gpu_kernel(
            "x: GpuBuffer[float32], y: var GpuBuffer[float32], z: var GpuBuffer[float32], h: var GpuBuffer[float16], n: AtomicBuffer[uint32], t: Workgroup[float32, 8]",
            "    t[0] = x[i]\n    y[i] = t[0] + x[i] + z[i]\n    h[i] = float16(1.0)\n    n.add(0, uint32(1))",
        ))
        .unwrap();
        let w = &k["k"];
        assert!(w.starts_with("enable f16;\n"), "{}", w);
        let want = "@group(0) @binding(0) var<storage, read> x: array<f32>;\n@group(0) @binding(1) var<storage, read_write> y: array<f32>;\n@group(0) @binding(2) var<storage, read> z: array<f32>;\n@group(0) @binding(3) var<storage, read_write> h: array<f16>;\n@group(0) @binding(4) var<storage, read_write> n: array<atomic<u32>>;\nvar<workgroup> t: array<f32, 8>;\n";
        assert!(w.contains(want), "missing {:?} in\n{}", want, w);
    }

    /// Subgroups: each function is WGSL's builtin (no `enable` line);
    /// subgroup_size() and subgroup_invocation() are the entry point's
    /// builtin parameters, declared once and converted to i32; the value
    /// of a statement is bound first; a shuffle's place is a u32, a
    /// broadcast's a literal; a kernel function calls the reductions.
    #[test]
    fn kernel_wgsl_subgroups() {
        let defs = format!(
            "@kernel\ndef g(v: int) -> int:\n    \"\"\"G.\"\"\"\n    return subgroup_add(v) + subgroup_max(v)\n\n{}",
            gpu_kernel(
                "x: var GpuBuffer[int32], f: var GpuBuffer[float32], b: var GpuBuffer[uint32]",
                "    var s = subgroup_add(int(x[i]) * 2)\n    var t = subgroup_size() + subgroup_size() + subgroup_invocation()\n    var bal = subgroup_ballot(x[i] > 0)\n    x[i] = int32(s + t + g(i)) + subgroup_exclusive_add(x[i]) + subgroup_inclusive_mul(x[i]) + subgroup_and(x[i]) + subgroup_broadcast(x[i], 3) + subgroup_shuffle(x[i], t) + subgroup_shuffle_xor(x[i], 1)\n    f[i] = subgroup_min(f[i]) + subgroup_broadcast_first(f[i]) + subgroup_shuffle_up(f[i], 2) + subgroup_shuffle_down(f[i], i)\n    b[i] = bal[0] + bal[3] + subgroup_or(b[i]) + subgroup_xor(b[i]) + subgroup_mul(b[i])\n    if subgroup_all(i > 0) or subgroup_any(i == 0):\n        b[0] = uint32(subgroup_exclusive_mul(i) + subgroup_inclusive_add(i))\n    subgroup_barrier()",
            )
        );
        let k = gpu_kernels_of(&defs).unwrap();
        let w = &k["k"];
        for want in [
            "fn pat_fn_g__(v: i32) -> i32 {\n    return (subgroupAdd(v) + subgroupMax(v));\n}",
            "@builtin(global_invocation_id) id__v: vec3<u32>, \n@builtin(subgroup_size) pat_sgsize__: u32, \n@builtin(subgroup_invocation_id) pat_sginv__: u32, \n) {",
            "    let pat_a1__ = (i32(x[i]) * 2i);\n    var s = subgroupAdd(pat_a1__);\n",
            "var t = ((i32(pat_sgsize__) + i32(pat_sgsize__)) + i32(pat_sginv__));",
            "    let pat_a2__ = (x[i] > 0i);\n    var bal = subgroupBallot(pat_a2__);\n",
            "subgroupExclusiveAdd(x[i])",
            "subgroupInclusiveMul(x[i])",
            "subgroupAnd(x[i])",
            "subgroupBroadcast(x[i], 3u)",
            "subgroupShuffle(x[i], u32(t))",
            "subgroupShuffleXor(x[i], 1u)",
            "subgroupMin(f[i])",
            "subgroupBroadcastFirst(f[i])",
            "subgroupShuffleUp(f[i], 2u)",
            "subgroupShuffleDown(f[i], u32(i))",
            "((bal[0i] + bal[3i]) + subgroupOr(b[i]))",
            "subgroupXor(b[i])",
            "subgroupMul(b[i])",
            "if ((subgroupAll((i > 0i)) || subgroupAny((i == 0i)))) {",
            "subgroupExclusiveMul(i)",
            "subgroupInclusiveAdd(i)",
            "    subgroupBarrier();\n",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
        assert_eq!(w.matches("@builtin(subgroup_size)").count(), 1, "{}", w);
        assert!(!w.contains("enable"), "{}", w);
        // a kernel that reads neither builtin declares neither
        let k = gpu_kernels_of(&gpu_kernel("x: var GpuBuffer[int32]", "    x[i] = subgroup_add(x[i])")).unwrap();
        assert!(!k["k"].contains("@builtin(subgroup"), "{}", k["k"]);
    }

    /// The errors of subgroup functions, at their line and column.
    #[test]
    fn kernel_subgroup_errors() {
        let params = "x: var GpuBuffer[int32], f: var GpuBuffer[float32], w: var GpuBuffer[uint64], c: GpuBuffer[uint32]";
        for (body, want) in [
            ("    w[0] = subgroup_add(w[i])", "9:25: subgroup_add takes a number (int, int32, uint32, float, float32 or float16), not uint64 (Metal has no subgroup operation on 64-bit integers)"),
            ("    w[0] = subgroup_shuffle(w[i], 1)", "9:29: subgroup_shuffle takes a number"),
            ("    f[0] = subgroup_and(f[i])", "9:25: subgroup_and takes an integer (int, int32 or uint32), not float32"),
            ("    x[0] = int32(subgroup_broadcast_first(i > 0))", "9:43: subgroup_broadcast_first takes a number"),
            ("    x[0] = subgroup_broadcast(x[i], i)", "9:37: subgroup_broadcast's place is a literal from 0 to 127 (WGSL's): for a place read at run time, subgroup_shuffle"),
            ("    x[0] = subgroup_shuffle_down(x[i], -1)", "9:40: subgroup_shuffle_down's second operand is a u32 in WGSL: -1 is negative"),
            ("    x[0] = subgroup_add(x[i]) if i > 0 else x[i]", "9:12: a subgroup function in a branch of a conditional expression"),
        ] {
            match gpu_kernels_of(&gpu_kernel(params, body)) {
                Ok(_) => panic!("accepted:\n{}", body),
                Err(e) => assert!(e.contains(want), "{}\nwant {:?}\ngot {:?}", body, want, e),
            }
        }
        let e = gpu_kernels_of("@kernel\ndef g(v: int) -> int:\n    \"\"\"G.\"\"\"\n    return v + subgroup_size()").unwrap_err();
        assert!(e.contains("8:16: subgroup_size() is a kernel entry point's (WGSL gives it to the entry point only): pass its value to the kernel function as an argument"), "{}", e);
        let e = gpu_kernels_of("@kernel\ndef g(v: int) -> int:\n    \"\"\"G.\"\"\"\n    return v * subgroup_invocation()").unwrap_err();
        assert!(e.contains("8:16: subgroup_invocation() is a kernel entry point's"), "{}", e);
    }

    /// f32_bits in a kernel: WGSL's bitcast<u32> of a float32 or of a
    /// kernel's float; another type is a compile error.
    #[test]
    fn kernel_wgsl_f32_bits() {
        assert_kernel_has("", "    u[i] = f32_bits(f[i]) + f32_bits(float(i) * 0.5)", &["u[i] = (bitcast<u32>(f[i]) + bitcast<u32>((f32(i) * 0.5f)));"]);
        let k = gpu_kernels_of(&gpu_kernel("u: var GpuBuffer[uint32], h: GpuBuffer[float16]", "    u[i] = f32_bits(f32_from_bits(u[i]))\n    u[0] = f32_bits(h[0])")).unwrap_err();
        assert!(k.contains("10:12: `f32_bits` in a @kernel takes a float32 or a float (float32 in a kernel), not float16"), "{}", k);
        let k = gpu_kernels_of(&gpu_kernel("u: var GpuBuffer[uint32]", "    u[0] = f32_bits(i)")).unwrap_err();
        assert!(k.contains("9:12: `f32_bits` in a @kernel takes a float32 or a float (float32 in a kernel), not int"), "{}", k);
    }

    /// uint64 in a kernel: a buffer's element (`array<u64>`), a scalar of
    /// two parameter words (low first), a kernel function's parameter and
    /// result, a constant beyond 2^63, literals `5lu`; `//`, `/` and `%`
    /// through helpers that do not use WGSL's u64 division (refused by
    /// Metal through naga 29), a shift count read at run time taken mod
    /// 64, uint64 of a signed value through i64.
    #[test]
    fn kernel_wgsl_uint64() {
        let defs = format!(
            "BIG = uint64(13835058055282163712)\n\n@kernel\ndef h(a: uint64) -> uint64:\n    \"\"\"H.\"\"\"\n    return a * uint64(3)\n\n{}",
            gpu_kernel(
                "w: var GpuBuffer[uint64], s: uint64, n: int, c: uint32",
                "    var x = w[i] + s + BIG\n    w[i] = x // w[0] + x % uint64(7) + x / w[1] + (x << 3) + (x >> n) + (x << c) + uint64(i) + uint64(c) + uint64(5) + h(x)\n    if not x:\n        w[0] = uint64(18446744073709551615) - x ** 2\n    w[1] = uint64(int(x)) + uint64(uint32(x)) + uint64(float32(x)) + min(x, s) + (x if x > s else s)\n    var u64 = x\n    w[2] = u64",
            )
        );
        let k = gpu_kernels_of(&defs).unwrap();
        let w = &k["k"];
        for want in [
            "@group(0) @binding(0) var<storage, read_write> w: array<u64>;\n@group(0) @binding(1) var<storage, read> pat_params__: array<u32>;",
            "let s: u64 = (u64(pat_params__[1u]) << 32u) | u64(pat_params__[0u]);\nlet n: i32 = bitcast<i32>(pat_params__[2u]);\nlet c: u32 = pat_params__[3u];",
            "fn pat_fn_h__(a: u64) -> u64 {\n    return (a * 3lu);\n}",
            "fn pat_div_u64__(a: u64, b: u64) -> u64 {\n    if (b == 0lu) {\n        return a;\n    }\n    if (((a >> 32u) == 0lu) && ((b >> 32u) == 0lu)) {\n        return u64(u32(a) / u32(b));\n    }",
            "fn pat_mod_u64__(a: u64, b: u64) -> u64 {\n    if (b == 0lu) {\n        return 0lu;\n    }",
            "var x = ((w[i] + s) + 13835058055282163712lu);",
            "pat_div_u64__(x, w[0i])",
            "pat_mod_u64__(x, 7lu)",
            "pat_div_u64__(x, w[1i])",
            "(x << 3u)",
            "(x >> (u32(n) & 63u))",
            "(x << (c & 63u))",
            "u64(i64(i))",
            "u64(c)",
            "5lu",
            "pat_fn_h__(x)",
            "if ((x == 0lu)) {",
            "(18446744073709551615lu - pat_pow2_u64__(x))",
            "u64(i64(i32(x)))",
            "u64(u32(x))",
            "u64(f32(x))",
            "min(x, s)",
            "select(s, x, (x > s))",
            "var pat_u64__ = x;\n    w[2i] = pat_u64__;",
        ] {
            assert!(w.contains(want), "missing {:?} in\n{}", want, w);
        }
    }

    /// The errors of uint64 in a kernel, at their line and column.
    #[test]
    fn kernel_uint64_errors() {
        let params = "w: var GpuBuffer[uint64], o: var GpuBuffer[int32]";
        for (body, want) in [
            ("    o[0] = o[w[0]]", "9:14: a kernel's index is an int, an int32 or a uint32: convert the uint64 (`buf[int(k)]`)"),
            ("    w[0] = uint64(-1)", "9:19: the literal -1 does not fit uint64"),
            ("    w[0] = w[1] << 64", "9:20: a shift by 64: a uint64 has 64 bits"),
            ("    var v: simd[uint64, 4] = simd([w[0], w[1], w[2], w[3]])\n    w[0] = v[0]", "9:30: a kernel's simd vectors hold 32-bit numbers or float16 (simd[uint64, 4] is not in pat's kernels)"),
        ] {
            match gpu_kernels_of(&gpu_kernel(params, body)) {
                Ok(_) => panic!("accepted:\n{}", body),
                Err(e) => assert!(e.contains(want), "{}\nwant {:?}\ngot {:?}", body, want, e),
            }
        }
    }

    /// A simd vector with a scalar operand: the scalar splatted (WGSL mixes
    /// a vector and a scalar in arithmetic only), a shift's count a vector
    /// of u32 taken mod 32; `==` and `!=` of vectors are `all` and `any`.
    #[test]
    fn kernel_wgsl_simd_with_scalars() {
        let top = "";
        let v = "    var r: simd[uint32, 4] = simd([u[0], u[1], u[2], u[3]])\n";
        assert_kernel_has(top, &format!("{}    var s = r << uint32(7)\n    u[0] = s[0]", v), &["(r << vec4<u32>(7u))"]);
        assert_kernel_has(top, &format!("{}    var s = r >> u[4]\n    u[0] = s[0]", v), &["(r >> vec4<u32>(u[4i] & 31u))"]);
        assert_kernel_has(top, &format!("{}    var s = r << r\n    u[0] = s[0]", v), &["(r << (r & vec4<u32>(31u)))"]);
        assert_kernel_has(top, &format!("{}    var s = u[5] << r\n    u[0] = s[0]", v), &["(vec4<u32>(u[5i]) << (r & vec4<u32>(31u)))"]);
        assert_kernel_has(top, &format!("{}    var s = (r & u[5]) ^ uint32(3)\n    u[0] = s[0]", v), &["((r & vec4<u32>(u[5i])) ^ vec4<u32>(u32(3u)))"]);
        assert_kernel_has(top, &format!("{}    u[0] = uint32(1) if r == r else uint32(0)", v), &["all(r == r)"]);
        assert_kernel_has(top, &format!("{}    u[0] = uint32(1) if r != r else uint32(0)", v), &["any(r != r)"]);
        assert_kernel_error(top, &format!("{}    var s = r << uint32(32)\n    u[0] = s[0]", v), "a shift by 32");
    }

    /// `[x] * N` with a constant N: a function-scope `array<T, N>`, WGSL's
    /// zero value, filled in a loop unless every item is a literal zero;
    /// indexed and measured; its count read at run time, or the array used
    /// as a value, is a compile error.
    #[test]
    fn kernel_wgsl_fixed_size_arrays() {
        let top = "SIZE = 8";
        assert_kernel_has(top, "    var s = [uint32(0)] * 16\n    s[3] = u[0]\n    s[1] += uint32(2)\n    u[1] = s[i] + uint32(len(s))", &["var s: array<u32, 16>;\n", "s[3i] = u[0i];", "s[1i] = (s[1i] + u32(2u));", "u[1i] = (s[i] + u32(16i));"]);
        assert_kernel_has(top, "    var g = [float32(1.5), float32(2.0)] * SIZE\n    g[0] = g[15]", &["var g: array<f32, 16>;", "g[pat_k1__ * 2i + 1i] = pat_r1_1__;"]);
        assert_kernel_error(top, "    var s = [uint32(0)] * i\n    u[0] = s[0]", "`i` is read at run time");
        assert_kernel_error(top, "    var s = [uint32(0)] * 4\n    var t = s\n    u[0] = t[0]", "it is not a value to copy or pass");
        assert_kernel_error(top, "    var s = [uint32(0)] * 4\n    u[0] = s[4]", "the index 4 is outside the value");
        // a literal range of at most 16 passes indexing an array: a block a
        // pass, the index a constant
        let fill = "    var s = [uint32(0)] * 4\n    for j in range(4):\n        s[j] = u[j]\n    for j in range(1, 3):\n        u[j] = s[j]";
        assert_kernel_has(top, fill, &["{\n        let j = 0i;\n        s[j] = u[j];", "let j = 3i;", "let j = 1i;", "let j = 2i;"]);
        let w = kernel_wgsl(top, fill).unwrap();
        assert!(!w.contains("for (var j") && !w.contains("let j = 4i;"), "{}", w);
        // a loop: 17 passes, a `break`, no array, a bound read at run time
        let w = kernel_wgsl(top, "    var s = [uint32(0)] * 17\n    for j in range(17):\n        s[j] = u[j]\n    u[0] = s[16]").unwrap();
        assert!(w.contains("for (var j = 0i; j < 17i; j = j + 1)"), "{}", w);
        let w = kernel_wgsl(top, "    var s = [uint32(0)] * 4\n    for j in range(4):\n        if u[j] == uint32(0):\n            break\n        s[j] = u[j]\n    u[0] = s[3]").unwrap();
        assert!(w.contains("for (var j = 0i; j < 4i; j = j + 1)"), "{}", w);
        assert_kernel_has(top, "    for j in range(4):\n        u[j] = uint32(j)", &["for (var j = 0i; j < 4i; j = j + 1)"]);
        assert_kernel_has(top, "    var s = [uint32(0)] * 4\n    for j in range(len(u)):\n        s[0] = u[j]\n    u[0] = s[0]", &["for (var j = 0i; j < i32(arrayLength(&u)); j = j + 1)"]);
    }

    /// `<name>__params(...)` of a uint64 scalar: two words, its low 32
    /// bits then its high ones. Plain host code.
    #[test]
    #[cfg_attr(windows, ignore = "std.gpu: not supported on Windows yet")]
    fn kernel_params_companion_uint64() {
        let src = "\"\"\"Words.\"\"\"\n\nfrom std.gpu import GpuBuffer\n\n@kernel\ndef k(a: var GpuBuffer[uint64], s: uint64, n: int, t: var uint64, id: simd[int, 4]):\n    \"\"\"K.\n\n    a: a.\n    s: s.\n    n: n.\n    t: t.\n    id: the invocation.\n    \"\"\"\n    t += s\n    a[id[0]] = t + uint64(n)\n\ndef main():\n    \"\"\"Print the words.\"\"\"\n    print(k__params(uint64(18446744073709551615), -3, uint64(4294967296)))\n    print(k__params(uint64(81985529216486895), 7, uint64(0)))\n";
        let (out, err, code) = compile_and_run("kernel_params_u64", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, "[4294967295, 4294967295, 4294967293, 0, 1]\n[2309737967, 19088743, 7, 0, 0]\n", "{}", err);
    }

    /// A program's own definition of a name a std module declares does not
    /// bring the module in (a `class Device` is not std.gpu's); a use of
    /// the module's name does.
    #[test]
    fn a_programs_own_name_does_not_include_a_std_module() {
        let lower = |src: &str| crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let own = lower("class Device:\n    n: int\n\ndef main():\n    print(Device(3).n)\n");
        assert!(!library_files_for(&own).contains(&std_module("gpu")));
        let uses = lower("def main():\n    var d = gpu()\n");
        assert!(library_files_for(&uses).contains(&std_module("gpu")));
    }

    /// Python's builtins lower to std.builtins (compiled and interpreted
    /// alike), and a program that defines `sum` or imports a `min` of its
    /// own calls its own.
    #[test]
    fn builtins_yield_to_the_programs_own() {
        let src = "\"\"\"Mine.\"\"\"\n\ndef sum(xs: list[int]) -> int:\n    \"\"\"Mine: the count.\n\n    xs: values.\n    returns: how many.\n    \"\"\"\n    return xs.len()\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(sum([5, 6, 7]), min(4, 2), max([1.5, 0.5]), sorted([3, 1]), round(2.5))\n";
        let want = "3 2 1.5 [1, 3] 2\n";
        let (out, err, code) = compile_and_run("builtins", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, want);
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("the interpreter's program checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), want);
    }

    /// A class's own `==` decides `==` and `!=` in the interpreter as in
    /// the compiled modes (not the structural comparison of its fields).
    const USER_EQ_SRC: &str = "\"\"\"Eq.\"\"\"\n\n@copy\nclass M:\n    \"\"\"Mod 10.\n\n    v: the value.\n    \"\"\"\n    v: int\n\n    @trait(Eq)\n    operator ==(self: M, other: M) -> bool:\n        \"\"\"Equal mod 10.\n\n        other: the other.\n        returns: whether they are.\n        \"\"\"\n        return self.v % 10 == other.v % 10\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(M(3) == M(13), M(3) != M(13), M(3) == M(4))\n";

    #[test]
    fn user_eq_decides_in_every_mode() {
        assert_eq!(interp_output(USER_EQ_SRC), "true false false\n");
        let (out, _, code) = compile_and_run("user_eq", USER_EQ_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, "true false false\n");
    }

    /// A `break` or a `continue` in a `try` body (the compiled modes lift
    /// the body into a function of its own) reaches the enclosing loop,
    /// the `finally` run first; a nested loop's own jumps stay its own.
    const TRY_JUMPS_SRC: &str = "\"\"\"Jumps.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var total = 0\n    for i in range(8):\n        try:\n            if i == 1:\n                continue\n            if i == 6:\n                break\n            for j in range(3):\n                if j == 1:\n                    break\n                total += 10\n            if i == 4:\n                return_early(total)\n            total += i\n        except ValueError:\n            pass\n        finally:\n            total += 100\n    print(total)\n\ndef return_early(t: int):\n    \"\"\"Print.\n\n    t: the total.\n    \"\"\"\n    print(\"at four\", t)\n";

    #[test]
    fn break_and_continue_in_a_try_body() {
        let want = "at four 445\n764\n";
        assert_eq!(interp_output(TRY_JUMPS_SRC), want);
        let (out, _, code) = compile_and_run("try_jumps", TRY_JUMPS_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("try_jumps", TRY_JUMPS_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A `var` method called through a MutexGuard (in a method, the guard
    /// a local) changes the value the guard holds, in every mode (the
    /// compiled modes' write-back took it for a list's element).
    const GUARD_VAR_METHOD_SRC: &str = "\"\"\"Guards.\"\"\"\n\nimport std.sync\nfrom std.sync import Arc, Mutex\n\nclass Conn:\n    \"\"\"A connection.\n\n    n: a count.\n    open: whether open.\n    \"\"\"\n    n: int\n    open: bool = false\n\n    def begin(var self):\n        \"\"\"Open it.\"\"\"\n        if not self.open:\n            self.n += 1\n            self.open = true\n\n    def end(var self):\n        \"\"\"Close it.\"\"\"\n        self.open = false\n\n@clone\nclass Sess:\n    \"\"\"A session.\n\n    c: the connection, shared.\n    \"\"\"\n    c: Arc[Mutex[Conn]]\n\n    def work(self) -> int:\n        \"\"\"Begin twice, end, begin.\n\n        returns: the count.\n        \"\"\"\n        var g = self.c.lock()\n        g.begin()\n        g.begin()\n        g.end()\n        g.begin()\n        return g.n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s = Sess(Arc(Mutex(Conn(0))))\n    var t = s.clone()\n    print(s.work(), t.work())\n";

    #[test]
    fn a_var_method_through_a_guard() {
        let want = "2 3\n";
        assert_eq!(interp_output(GUARD_VAR_METHOD_SRC), want);
        let (out, _, code) = compile_and_run("guard_var", GUARD_VAR_METHOD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("guard_var", GUARD_VAR_METHOD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// `@trait(Compare)`: a class's comparison operators build a value of
    /// any type (an SQL condition), each with its own operand type, in
    /// every mode; `&`, `|`, `~` combine the results; a comparison of
    /// numbers stays a bool.
    const COMPARE_SRC: &str = "\"\"\"Expression-building comparisons.\"\"\"\n\nenum Q:\n    \"\"\"A query condition.\n\n    Cmp: a comparison.\n    Both: both hold.\n    Either: one holds.\n    Neither: it does not hold.\n    \"\"\"\n    Cmp(str)\n    Both(str)\n    Either(str)\n    Neither(str)\n\n    @trait(BitAnd)\n    operator &(self, other: Q) -> Q:\n        \"\"\"Both.\n\n        other: the other.\n        returns: the conjunction.\n        \"\"\"\n        return Both(text(self) + \" AND \" + text(other))\n\n    @trait(BitOr)\n    operator |(self, other: Q) -> Q:\n        \"\"\"Either.\n\n        other: the other.\n        returns: the disjunction.\n        \"\"\"\n        return Either(\"(\" + text(self) + \" OR \" + text(other) + \")\")\n\n    @trait(BitNot)\n    operator ~(self) -> Q:\n        \"\"\"Not.\n\n        returns: the negation.\n        \"\"\"\n        return Neither(\"NOT \" + text(self))\n\ndef text(q: Q) -> str:\n    \"\"\"A condition's text.\n\n    q: the condition.\n    returns: it.\n    \"\"\"\n    match q:\n        case Cmp(s):\n            return s\n        case Both(s):\n            return s\n        case Either(s):\n            return s\n        case Neither(s):\n            return s\n\n@clone\nclass Col:\n    \"\"\"A column.\n\n    name: its name.\n    \"\"\"\n    name: str\n\n    @trait(Compare)\n    operator ==(self, other: int) -> Q:\n        \"\"\"Equal.\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" = \" + str(other))\n\n    @trait(Compare)\n    operator !=(self, other: int) -> Q:\n        \"\"\"Not equal.\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" != \" + str(other))\n\n    @trait(Compare)\n    operator <(self, other: int) -> Q:\n        \"\"\"Less.\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" < \" + str(other))\n\n    @trait(Compare)\n    operator <=(self, other: int) -> Q:\n        \"\"\"At most.\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" <= \" + str(other))\n\n    @trait(Compare)\n    operator >(self, other: int) -> Q:\n        \"\"\"Greater.\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" > \" + str(other))\n\n    @trait(Compare)\n    operator >=[T: Clone](self, other: T) -> Q:\n        \"\"\"At least (generic: any operand).\n\n        other: the value.\n        returns: the condition.\n        \"\"\"\n        return Cmp(self.name + \" >= \" + str(other))\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var age = Col(\"age\")\n    var name = Col(\"name\")\n    print(text(age == 3), text(age != 4), text(age < 5), text(age <= 6))\n    print(text((age > 18) & (name >= \"m\")), text(age >= 21))\n    print(text(~((age > 65) | (age < 18))))\n    var plain = 3 > 2\n    print(plain)\n    print(text(Col(\"z\") >= \"q\"), text(Col(\"w\") >= 2.5))\n";

    #[test]
    fn comparisons_that_build_values() {
        let want = "age = 3 age != 4 age < 5 age <= 6\nage > 18 AND name >= m age >= 21\nNOT (age > 65 OR age < 18)\ntrue\nz >= q w >= 2.5\n";
        assert_eq!(interp_output(COMPARE_SRC), want);
        let (out, err, code) = compile_and_run("compare_trait", COMPARE_SRC);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
        let (out, err, code) = compile_release_and_run("compare_trait", COMPARE_SRC);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
    }

    /// std.random draws what Rust's rand draws: examples/random.pat's
    /// sections (1,000 words of ChaCha8, ChaCha12, ChaCha20 and Pcg32 at
    /// four seeds, keys, streams and word positions, u32 and u64 reads
    /// mixed across the buffer's end, bytes, gen_range at 64 and 32 bits
    /// over spans from 1 to 2^64, Uniform, gen_bool, gen_ratio, floats,
    /// shuffle, choose, every algorithm of index::sample) against
    /// tests/data/random/expected.txt (made by tests/data/random/gen with
    /// rand 0.8.5, rand_chacha 0.3.1, rand_core 0.6.4, rand_pcg 0.3.1),
    /// line for line, in the interpreter, compiled (Cranelift) and
    /// released (LLVM).
    #[test]
    fn random_matches_rand() {
        let src = include_str!("../../examples/random.pat");
        let expected = include_str!("../../tests/data/random/expected.txt");
        assert!(expected.lines().count() > 2000);
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("examples/random.pat checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        let diff = |mode: &str, out: &str| {
            let bad: Vec<String> = out.lines().zip(expected.lines()).filter(|(o, e)| o != e).take(5).map(|(o, e)| format!("pat:  {}\nrust: {}", o, e)).collect();
            assert!(bad.is_empty() && out.lines().count() == expected.lines().count(), "{}: lines differ:\n{}", mode, bad.join("\n"));
        };
        diff("interp", &interp.output());
        let (out, err, code) = compile_and_run("random", src);
        assert_eq!(code, 0, "{}", err);
        diff("compiled", &out);
        let (out, err, code) = compile_release_and_run("random", src);
        assert_eq!(code, 0, "{}", err);
        diff("release", &out);
    }

    /// std.hash gives Rust's hashes: examples/hash.pat's lines (SipHash-1-3
    /// and SipHash-2-4 with zero and with the paper's keys, FNV-1a 64; the
    /// messages 0..n for n up to 64, 60 random messages and keys, a
    /// message written in pieces of 1 to 17 bytes, strs, the integer
    /// writes at every tail alignment, Rust's Hash of a Vec, a tuple, an
    /// Option, finish twice, a model's hash of its features) against
    /// tests/data/hash/expected.txt (made by tests/data/hash with std's
    /// DefaultHasher and SipHasher, siphasher 1.0.3 and fnv 1.0.7), line
    /// for line, in the interpreter, compiled (Cranelift) and released
    /// (LLVM).
    #[test]
    fn hash_matches_rust() {
        let src = include_str!("../../examples/hash.pat");
        let expected = include_str!("../../tests/data/hash/expected.txt");
        assert!(expected.lines().count() == 175);
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("examples/hash.pat checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), expected, "interpreter");
        let (out, err, code) = compile_and_run("hash", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected, "Cranelift");
        let (out, err, code) = compile_release_and_run("hash", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected, "LLVM");
    }

    /// A text as a pat string literal (escapes for the quote, the
    /// backslash and the control characters).
    fn pat_str_literal(s: &str) -> String {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// std.yaml reads what the references read, in the interpreter,
    /// compiled (Cranelift) and released (LLVM): tests/data/yaml/suite,
    /// the yaml-test-suite's cases a Json value holds (each document as
    /// its in.json, json_dumps's line for json.dumps's, keys sorted and
    /// integral floats as ints; an error case
    /// refused with the message in ID.error), and tests/data/yaml/files,
    /// configuration files of other projects and our own
    /// (NAME.json: YAML 1.2's core schema over PyYAML's parser;
    /// NAME.pyyaml.json: yaml.safe_load, read with pyyaml = true); see
    /// tests/data/yaml/gen.py. Every document read also reads back from
    /// its yaml_dumps as itself.
    #[test]
    fn yaml_matches_reference() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/yaml");
        let mut calls = String::new();
        let mut expected = String::new();
        let mut count = 0;
        for dir in ["suite", "files"] {
            let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(root.join(dir))
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("yaml") | Some("yml")))
                .collect();
            paths.sort();
            for p in paths {
                let text = std::fs::read_to_string(&p).unwrap();
                let stem = p.with_extension("");
                let name = format!("{}/{}", dir, p.file_name().unwrap().to_str().unwrap());
                for (pyyaml, ext) in [(false, "json"), (true, "pyyaml.json")] {
                    let want = match std::fs::read_to_string(stem.with_extension(ext)) {
                        Ok(w) => w,
                        Err(_) => match std::fs::read_to_string(stem.with_extension("error")) {
                            Ok(m) if !pyyaml => format!("ERROR: {}", m),
                            _ => continue,
                        },
                    };
                    let label = format!("{} {}", name, if pyyaml { "pyyaml" } else { "core" });
                    calls.push_str(&format!("    check({}, {}, {}, {})\n", pat_str_literal(&label), pat_str_literal(&text), pyyaml, dir == "suite"));
                    expected.push_str(&format!("== {}\n{}", label, want));
                    count += 1;
                }
            }
        }
        assert!(count >= 390, "{} cases", count);
        let src = format!(
            "\"\"\"std.yaml against tests/data/yaml.\"\"\"\n\nfrom std.yaml import yaml_dumps, yaml_loads, yaml_loads_all\nfrom std.json import Json, JsonArray, JsonFloat, JsonInt, JsonObject, json_dumps\n\n\
             def check(name: str, text: str, pyyaml: bool, sort: bool):\n    \"\"\"Print a case's documents as JSON lines, or its error.\n\n    name: the case.\n    text: its YAML.\n    pyyaml: read as PyYAML.\n    sort: write the keys sorted.\n    \"\"\"\n    print(f\"== {{name}}\")\n    try:\n        for d in yaml_loads_all(text, pyyaml):\n            var j = json_dumps(d, sort_keys = sort)\n            if sort:\n                print(json_dumps(ints(d), sort_keys = true))\n            else:\n                print(j)\n            if json_dumps(yaml_loads(yaml_dumps(d), pyyaml), sort_keys = sort) != j:\n                print(\"ROUND TRIP DIFFERS\")\n    except ValueError as e:\n        print(f\"ERROR: {{e.message()}}\")\n\n\
             def ints(v: Json) -> Json:\n    \"\"\"A value with its integral floats as ints (in.json writes 450.00 as 450).\n\n    v: the value.\n    returns: it.\n    \"\"\"\n    match v:\n        case JsonFloat(f):\n            if f == f and f > -9.2e18 and f < 9.2e18 and float(int(f)) == f:\n                return JsonInt(int(f))\n            return v.clone()\n        case JsonArray(xs):\n            var out: list[Json] = []\n            for x in xs:\n                out.append(ints(x))\n            return JsonArray(out)\n        case JsonObject(d):\n            var m: dict[str, Json] = {{}}\n            for kv in d.items():\n                m[kv[0].clone()] = ints(kv[1])\n            return JsonObject(m)\n        case _:\n            return v.clone()\n\n\
             def main():\n    \"\"\"Run every case.\"\"\"\n{}",
            calls
        );
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(&src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("the yaml cases check");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        // the first line that differs, at its first differing character, with the case it belongs to
        let diff = |mode: &str, out: &str| {
            let mut case = "";
            for (o, e) in out.lines().zip(expected.lines()) {
                if e.starts_with("== ") {
                    case = e;
                }
                if o != e {
                    let at = o.char_indices().zip(e.chars()).find(|((_, a), b)| a != b).map_or(o.len().min(e.len()), |((i, _), _)| i);
                    let from = at.saturating_sub(60);
                    let cut = |t: &str| t.get(from..(at + 60).min(t.len())).unwrap_or(t).to_string();
                    panic!("{}: {}\npat:  ...{}\nwant: ...{}", mode, case, cut(o), cut(e));
                }
            }
            assert_eq!(out.lines().count(), expected.lines().count(), "{}: line counts", mode);
        };
        diff("interp", &interp.output());
        let (out, err, code) = compile_and_run("yaml_cases", &src);
        assert_eq!(code, 0, "{}", err);
        diff("Cranelift", &out);
        let (out, err, code) = compile_release_and_run("yaml_cases", &src);
        assert_eq!(code, 0, "{}", err);
        diff("LLVM", &out);
    }

    /// A `var` parameter of a runtime library function (a `__` name: a
    /// class is a box there) given a small `@copy` class held by value:
    /// the callee's writes reach the caller's variable in every mode.
    const LIB_VAR_COPY_SRC: &str = "\"\"\"Var.\"\"\"\n\n@copy\nclass A:\n    \"\"\"Counter.\n\n    s: state.\n    \"\"\"\n    s: int\n\n    def twice(var self):\n        \"\"\"Bump twice, through the library.\"\"\"\n        __bump(self)\n        __bump(self)\n\ndef __bump(r: var A):\n    \"\"\"Bump.\n\n    r: the counter.\n    \"\"\"\n    r.s += 1\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = A(0)\n    __bump(a)\n    a.twice()\n    print(a.s)\n";

    #[test]
    fn library_var_param_writes_a_copy_class_back() {
        assert_eq!(interp_output(LIB_VAR_COPY_SRC), "3\n");
        let (out, err, code) = compile_and_run("lib_var_copy", LIB_VAR_COPY_SRC);
        assert_eq!((out.as_str(), code), ("3\n", 0), "{}", err);
        let (out, err, code) = compile_release_and_run("lib_var_copy", LIB_VAR_COPY_SRC);
        assert_eq!((out.as_str(), code), ("3\n", 0), "{}", err);
    }

    /// A class's own `clone` (a `Clone` impl copying the memory a `ptr`
    /// field owns) copies it inside a cloned list, at any depth, in the
    /// interpreter as in the compiled modes: no shared pointer, no
    /// double free.
    const OWN_CLONE_SRC: &str = "\"\"\"Clone.\"\"\"\n\n@send\nclass Buf:\n    \"\"\"A word.\n\n    p: the word's memory.\n    \"\"\"\n    p: ptr[int]\n\n    @trait(Clone)\n    def clone(self) -> Buf:\n        \"\"\"A copy with its own memory.\n\n        returns: the copy.\n        \"\"\"\n        unsafe:\n            var q: ptr[int] = alloc(1)\n            q[0] = self.p[0]\n            return Buf(q)\n\n    def drop(own self):\n        \"\"\"Free.\"\"\"\n        unsafe:\n            self.p.free()\n\ndef make(v: int) -> Buf:\n    \"\"\"A buffer.\n\n    v: its word.\n    returns: the buffer.\n    \"\"\"\n    unsafe:\n        var q: ptr[int] = alloc(1)\n        q[0] = v\n        return Buf(q)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs = [make(1), make(2)]\n    var ys = xs.clone()\n    var zs = [xs.clone()]\n    var ws = zs.clone()\n    unsafe:\n        ys[0].p[0] = 9\n        ws[0][1].p[0] = 8\n        print(xs[0].p[0], ys[0].p[0], zs[0][1].p[0], ws[0][1].p[0])\n";

    #[test]
    fn own_clone_copies_inside_containers_in_every_mode() {
        assert_eq!(interp_output(OWN_CLONE_SRC), "1 9 2 8\n");
        let (out, err, code) = compile_and_run("own_clone", OWN_CLONE_SRC);
        assert_eq!((out.as_str(), code), ("1 9 2 8\n", 0), "{}", err);
    }

    /// `.clone()` of a dict, a set, tuples of 2 to 8 elements, an Option,
    /// a Result, nested containers, a `@clone` class's and an enum's
    /// fields calls an element class's own `clone`: each copy
    /// has its own buffer, so a write to it leaves the original as it was
    /// and each buffer is freed once, in the interpreter, Cranelift and
    /// LLVM (the JIT and wasm by tools/sweep.sh: examples/own_clone.pat).
    #[test]
    fn own_clone_of_every_container_in_every_mode() {
        let src = include_str!("../../examples/own_clone.pat");
        let want = "dict 1 9\ntuple2 2 8\ntuple3 4 7\noption 5 6\nresult 10 11\ndict of list 12 13\nlist of dict 14 15\ndict of tuple 16 17\ntuple4 18 19\nclass of dict 20 21 22 23\nenum of dict 24\nset 2 3\ntuple8 28 29\ntuple9 30 31\ntuple10 32 33\n";
        assert_eq!(interp_output(src), want);
        let (out, err, code) = compile_and_run("own_clone_all", src);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
        let (out, err, code) = compile_release_and_run("own_clone_all", src);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
    }

    /// std.datetime writes what Python writes: examples/datetime.pat's
    /// cases (durations' text across signs, calendar arithmetic across
    /// month, year and leap boundaries, ISO 8601 parsing and its error
    /// messages, aware subtraction across offsets, timestamps) against
    /// tests/datetime_expected.txt (made by tools/datetime_refs.py with
    /// Python's datetime), line for line, in the interpreter, compiled
    /// (Cranelift) and released (LLVM).
    #[test]
    fn datetime_matches_python() {
        let src = include_str!("../../examples/datetime.pat");
        let expected = include_str!("../../tests/datetime_expected.txt");
        assert!(expected.lines().count() > 150);
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("examples/datetime.pat checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        let diff = |mode: &str, out: &str| {
            let bad: Vec<String> = out.lines().zip(expected.lines()).filter(|(o, e)| o != e).map(|(o, e)| format!("pat:    {}\npython: {}", o, e)).collect();
            assert!(bad.is_empty() && out.lines().count() == expected.lines().count(), "{}: {} lines differ:\n{}", mode, bad.len(), bad.join("\n"));
        };
        diff("interp", &interp.output());
        let (out, err, code) = compile_and_run("datetime", src);
        assert_eq!(code, 0, "{}", err);
        diff("compiled", &out);
        let (out, err, code) = compile_release_and_run("datetime", src);
        assert_eq!(code, 0, "{}", err);
        diff("release", &out);
    }

    /// std.crypto gives Python's bytes: examples/crypto.pat's lines equal
    /// tests/crypto_expected.txt (made by tools/crypto_refs.py from
    /// Python 3.15's hashlib, hmac, base64, binascii and argon2-cffi, and
    /// RFC 9106's Argon2 tags) in the interpreter, compiled by Cranelift
    /// and compiled by LLVM.
    #[test]
    fn crypto_matches_its_python_references() {
        let src = include_str!("../../examples/crypto.pat");
        let want = include_str!("../../tests/crypto_expected.txt");
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("examples/crypto.pat checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), want, "interpreter");
        let (out, err, code) = compile_and_run("crypto", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, want, "Cranelift");
        let (out, err, code) = compile_release_and_run("crypto", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, want, "LLVM");
    }

    /// argon2_verify accepts pwdlib's Argon2id hash of "secret" (m = 64
    /// MiB, t = 3, p = 4) and rejects another password, compiled by LLVM
    /// (0.1 s a verification on an Apple M2 Pro).
    #[test]
    fn crypto_verifies_a_pwdlib_hash() {
        let src = "\"\"\"Verify.\"\"\"\n\nfrom std.crypto import argon2_verify\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var h = \"$argon2id$v=19$m=65536,t=3,p=4$wagCPXjifgvUFBzq4hqe3w$CYaIb8sB+wtD+Vu/P4uod1+Qof8h+1g7bbDlBID48Rc\"\n    print(argon2_verify(\"secret\", h))\n    print(argon2_verify(\"Secret\", h))\n";
        let (out, err, code) = compile_release_and_run("argon2_verify", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, "true\nfalse\n");
    }

    /// std.stats computes what R computes: examples/stats.pat's cases
    /// against tests/stats_expected.txt (made by tools/stats_refs.R from
    /// R 4.6, vegan, GUniFrac), to 1e-9 relative; 1e-3 for Fisher's odds
    /// ratio and its interval (R's uniroot stops near 1e-4), 1e-12
    /// absolute near zero; the PERMANOVA p is a permutation count.
    #[test]
    fn stats_match_their_r_references() {
        let src = include_str!("../../examples/stats.pat");
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let hir = with_pat_std_modules(&hir, crate::codegen::PAT_STD_MODULES).unwrap();
        crate::check::check(&hir).expect("examples/stats.pat checks");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        let ours: std::collections::HashMap<String, String> =
            interp.output().lines().filter_map(|l| l.split_once(' ')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let num = |v: &str| -> f64 {
            match v {
                "Inf" => f64::INFINITY,
                "-Inf" => f64::NEG_INFINITY,
                _ => v.parse().unwrap_or(f64::NAN),
            }
        };
        let mut bad = Vec::new();
        let mut n = 0;
        for line in include_str!("../../tests/stats_expected.txt").lines() {
            let Some((k, v)) = line.split_once(' ') else { continue };
            if v == "NULL" {
                continue;
            }
            n += 1;
            let Some(o) = ours.get(k) else {
                bad.push(format!("{}: missing (R {})", k, v));
                continue;
            };
            let (a, b) = (num(o), num(v));
            let tol = if k.starts_with("fisher") && (k.ends_with(".estimate") || k.ends_with(".lo") || k.ends_with(".hi")) { 1e-3 } else { 1e-9 };
            let ok = a == b || (a - b).abs() <= tol * b.abs() || (b.abs() < 1e-12 && a.abs() < 1e-12);
            if !ok {
                bad.push(format!("{}: pat {} R {}", k, o, v));
            }
        }
        assert!(n > 250, "only {} reference values", n);
        assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), n, bad.join("\n"));
    }

    #[test]
    fn compiles_and_runs_hello_world() {
        let src = "\"\"\"Hello.\"\"\"\n\ndef main():\n    \"\"\"Say hello.\"\"\"\n    print(\"Hello world!\")\n";
        let (out, _, code) = compile_and_run("hello", src);
        assert_eq!(code, 0);
        assert_eq!(out, "Hello world!\n");
    }

    #[test]
    fn compiles_and_runs_fizzbuzz() {
        let src = include_str!("../../examples/fizzbuzz.pat");
        let (out, _, code) = compile_and_run("fizzbuzz", src);
        assert_eq!(code, 0);
        assert!(out.contains("FizzBuzz"), "{}", out);
        assert!(out.contains("Buzz"), "{}", out);
        // byte-identical to the interpreter's output
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(src) {
            Ok(()) => {}
            Err(sig) => panic!("interp failed: {}", interp.signal_message(&sig)),
        }
        assert_eq!(out, interp.output());
    }

    #[test]
    fn compiles_arithmetic_and_recursion() {
        let src = "\"\"\"Fib.\"\"\"\n\ndef fib(n: int) -> int:\n    \"\"\"Recursive fib.\"\"\"\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(fib(10))\n    print(10 / 4)\n    print(10 % 3)\n";
        let (out, _, code) = compile_and_run("fib", src);
        assert_eq!(code, 0);
        assert_eq!(out, "55\n2\n1\n");
    }

    /// A dynamic call (pat_call_closure) checks arity and argument kinds
    /// against the callee's declaration: a mismatch panics with a message
    /// in BOTH backends, instead of the callee reading a box as another
    /// layout (a segfault).
    const DYN_GUARD_SRC: &str = r#""""Dynamic-call guard."""

extern "C":
    fn pat_call_closure(closure: int, args: ptr[int], nargs: int) -> int

def show(name: str, count: int) -> int:
    """Show.

    name: the name.
    count: the count.
    returns: the count.
    """
    return count

def call_with(args: list[int]) -> int:
    """Call show dynamically.

    args: the boxed args.
    returns: the result box.
    """
    unsafe:
        var a: ptr[int] = alloc(len(args))
        for i in range(len(args)):
            a[i] = args[i]
        var r = pat_call_closure(__box(show), a, len(args))
        a.free()
        return r

def main():
    """Run."""
    unsafe:
        var r = call_with([__box("ada"), __box(3)])
        print(__unbox(r))
        call_with([__box("ada")])
"#;

    /// PAT_DEBUG_PTR=1: a null ptr[T] dereference panics in BOTH backends
    /// ("access through a null pointer", like the interpreter) instead of
    /// faulting; without the flag the check is compiled out's cost is one
    /// predictable branch.
    const NULL_PTR_SRC: &str = r#""""Null ptr."""

def main():
    """Run."""
    unsafe:
        var p: ptr[int] = null()
        print(p[0])
"#;

    /// `a ** n` on a matrix is the matrix power and `a ** -1` its inverse,
    /// and `inv(a)` — byte-identical in the interpreter, the JIT and both
    /// compiled backends.
    const MATRIX_POW_SRC: &str = r#""""Matrix power and inverse."""

from std.array import matmul, inv

def main():
    """Run."""
    var a: ndarray[float, 2] = ndarray([[2.0, 1.0, 1.0], [1.0, 3.0, 2.0], [1.0, 0.0, 0.0]])
    print(a ** 2)
    print(a ** 0)
    print(a ** -1)
    print(inv(a))
    print(matmul(a, a ** -1))
"#;

    #[test]
    fn matrix_pow_and_inv_in_every_mode() {
        let expected = interp_output(MATRIX_POW_SRC);
        assert!(expected.contains("[0.0, 0.0, 1.0]"), "{}", expected);
        for (name, out) in [
            ("jit", compile_and_run("matpow", MATRIX_POW_SRC).0),
            ("clif", {
                let dir = std::env::temp_dir();
                let out_path = dir.join(format!("pat_codegen_matpow_clif_{}", std::process::id()));
                compile(MATRIX_POW_SRC, &out_path).unwrap();
                let o = std::process::Command::new(&out_path).output().unwrap();
                let _ = std::fs::remove_file(&out_path);
                String::from_utf8_lossy(&o.stdout).to_string()
            }),
            ("llvm", compile_release_and_run("matpow_rel", MATRIX_POW_SRC).0),
        ] {
            assert_eq!(out, expected, "{}", name);
        }
    }

    #[test]
    fn pat_debug_ptr_panics_on_null_deref() {
        for (name, rel) in [("jit", 0), ("rel", 1)] {
            let src = NULL_PTR_SRC;
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_dbgptr_{}_{}", std::process::id(), name));
            if rel == 1 {
                compile_release(src, &out).expect("release compile failed");
            } else {
                compile(src, &out).expect("clif compile failed");
            }
            let output = std::process::Command::new(&out)
                .env("PAT_DEBUG_PTR", "1")
                .output()
                .expect("cannot run");
            assert_eq!(output.status.code(), Some(1), "{}", name);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("panic: RuntimeError: access through a null pointer"), "{}: {}", name, stderr);
            // without the flag the check is off: the dev build's deref
            // faults; in a release build the deref is undefined behaviour,
            // which LLVM may resolve either way (with the function internal,
            // it keeps the checked path alone: the same panic)
            let output = std::process::Command::new(&out).output().expect("cannot run");
            if rel == 0 {
                assert_ne!(output.status.code(), Some(1), "{}", name);
            }
            let _ = std::fs::remove_file(&out);
        }
    }

    #[test]
    fn dynamic_call_guard_panics_on_arity() {
        let (out, err, code) = compile_and_run("dyn_guard", DYN_GUARD_SRC);
        assert_eq!(code, 1);
        assert!(out.contains("Ok(3)"), "{}", out);
        assert!(err.contains("panic: TypeError: dynamic call to `show`: expected 2 argument(s), got 1"), "{}", err);
        let (out, err, code) = compile_release_and_run("dyn_guard_rel", DYN_GUARD_SRC);
        assert_eq!(code, 1);
        assert!(out.contains("Ok(3)"), "{}", out);
        assert!(err.contains("expected 2 argument(s), got 1"), "{}", err);
    }

    #[test]
    fn main_int_result_is_the_exit_code() {
        let src = "\"\"\"Exit code.\"\"\"\n\ndef main() -> int:\n    \"\"\"Three.\n\n    returns: 3.\n    \"\"\"\n    return 3\n";
        let (_, _, code) = compile_and_run("exitcode", src);
        assert_eq!(code, 3);
        let (_, _, code) = compile_release_and_run("exitcode_rel", src);
        assert_eq!(code, 3);
    }

    #[test]
    fn panic_exits_nonzero_with_message() {
        let src = "\"\"\"Panic.\"\"\"\n\ndef main():\n    \"\"\"Panic.\"\"\"\n    panic(\"boom\")\n";
        let (out, err, code) = compile_and_run("panic", src);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        assert!(err.contains("panic: boom"), "{}", err);
    }

    /// Compile with the LLVM backend (`--release`) and run.
    fn compile_release_and_run(name: &str, src: &str) -> (String, String, i32) {
        let dir = std::env::temp_dir();
        let out = dir.join(format!("pat_codegen_rel_test_{}_{}", std::process::id(), name));
        compile_release(src, &out).expect("release compile failed");
        let output = std::process::Command::new(&out)
            .output()
            .expect("cannot run compiled binary");
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let code = output.status.code().unwrap_or(-1);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(format!("{}.prog.o", out.display()));
        let _ = std::fs::remove_file(format!("{}.core.o", out.display()));
        let _ = std::fs::remove_file(format!("{}.ll", out.display()));
        (stdout, stderr, code)
    }

    #[test]
    fn release_compiles_and_runs_hello_world() {
        let src = "\"\"\"Hello.\"\"\"\n\ndef main():\n    \"\"\"Say hello.\"\"\"\n    print(\"Hello world!\")\n";
        let (out, _, code) = compile_release_and_run("hello", src);
        assert_eq!(code, 0);
        assert_eq!(out, "Hello world!\n");
    }

    #[test]
    fn release_fizzbuzz_matches_interpreter() {
        let src = include_str!("../../examples/fizzbuzz.pat");
        let (out, _, code) = compile_release_and_run("fizzbuzz", src);
        assert_eq!(code, 0);
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(src) {
            Ok(()) => {}
            Err(sig) => panic!("interp failed: {}", interp.signal_message(&sig)),
        }
        assert_eq!(out, interp.output());
    }

    #[test]
    fn release_arithmetic_and_recursion() {
        let src = "\"\"\"Fib.\"\"\"\n\ndef fib(n: int) -> int:\n    \"\"\"Recursive fib.\"\"\"\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(fib(10))\n    print(10 / 4)\n    print(10 % 3)\n";
        let (out, _, code) = compile_release_and_run("fib", src);
        assert_eq!(code, 0);
        assert_eq!(out, "55\n2\n1\n");
    }

    /// For loops + lists, compiled by both backends, byte-identical to
    /// the interpreter.
    const LISTS_SRC: &str = "\"\"\"Lists and for loops.\"\"\"\n\ndef total(xs: list[int]) -> int:\n    \"\"\"Sum a list.\"\"\"\n    var sum = 0\n    for x in xs:\n        sum += x\n    return sum\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs = [1, 2, 3, 4]\n    print(total(xs))\n    print(len(xs))\n    print(xs[2])\n    xs.append(5)\n    print(xs)\n    print(len(xs))\n";

    fn interp_output(src: &str) -> String {
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(src) {
            Ok(()) => {}
            Err(sig) => panic!("interp failed: {}", interp.signal_message(&sig)),
        }
        interp.output()
    }

    #[test]
    fn cranelift_for_loops_and_lists() {
        let (out, _, code) = compile_and_run("lists", LISTS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(LISTS_SRC));
        assert_eq!(out, "10\n4\n3\n[1, 2, 3, 4, 5]\n5\n");
    }

    #[test]
    fn release_for_loops_and_lists() {
        let (out, _, code) = compile_release_and_run("lists", LISTS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(LISTS_SRC));
        assert_eq!(out, "10\n4\n3\n[1, 2, 3, 4, 5]\n5\n");
    }

    /// cart.pat (the flagship example: lists, for loops, clone, move,
    /// borrow) compiles natively in both backends, byte-identical to the
    /// interpreter.
    #[test]
    fn cranelift_cart_example() {
        let src = include_str!("../../examples/cart.pat");
        let (out, _, code) = compile_and_run("cart", src);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(src));
    }

    #[test]
    fn release_cart_example() {
        let src = include_str!("../../examples/cart.pat");
        let (out, _, code) = compile_release_and_run("cart", src);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(src));
    }

    /// Classes: construction, field access/assignment, printing, equality.
    const CLASS_SRC: &str = "\"\"\"Classes.\"\"\"\n\nclass Vec2:\n    \"\"\"A 2D vector.\"\"\"\n    x: float\n    y: float\n\ndef main():\n    \"\"\"Construct, read, write.\"\"\"\n    var v = Vec2(1.0, 2.0)\n    print(v.x, v.y)\n    v.x = 10.0\n    print(v)\n    var w = Vec2(3.0, 4.0)\n    print(v == w)\n    print(v == v)\n";

    #[test]
    fn cranelift_classes() {
        let (out, _, code) = compile_and_run("cls", CLASS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CLASS_SRC));
        assert_eq!(out, "1.0 2.0\nVec2(x = 10.0, y = 2.0)\nfalse\ntrue\n");
    }

    #[test]
    fn release_classes() {
        let (out, _, code) = compile_release_and_run("cls", CLASS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CLASS_SRC));
        assert_eq!(out, "1.0 2.0\nVec2(x = 10.0, y = 2.0)\nfalse\ntrue\n");
    }

    /// break/continue in while and for loops.
    const BREAK_SRC: &str = "\"\"\"Break/continue.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var i = 0\n    var sum = 0\n    while true:\n        i += 1\n        if i > 10:\n            break\n        if i % 2 == 0:\n            continue\n        sum += i\n    print(sum)\n    for x in [1, 2, 3, 4, 5]:\n        if x == 3:\n            continue\n        if x == 5:\n            break\n        print(x)\n";

    #[test]
    fn cranelift_break_continue() {
        let (out, _, code) = compile_and_run("bc", BREAK_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(BREAK_SRC));
        assert_eq!(out, "25\n1\n2\n4\n");
    }

    #[test]
    fn release_break_continue() {
        let (out, _, code) = compile_release_and_run("bc", BREAK_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(BREAK_SRC));
        assert_eq!(out, "25\n1\n2\n4\n");
    }

    /// String methods: split, contains, starts_with, ends_with, trim, slice.
    const STR_SRC: &str = "\"\"\"String methods.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s = \"hello world\"\n    print(s.contains(\"world\"))\n    print(s.starts_with(\"hello\"))\n    print(s.ends_with(\"world\"))\n    print(s.trim())\n    print(s.slice(0, 5))\n    var parts = s.split(\" \")\n    print(parts)\n    print(len(parts))\n    for p in parts:\n        print(p)\n";

    #[test]
    fn cranelift_str_methods() {
        let (out, _, code) = compile_and_run("str", STR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(STR_SRC));
    }

    #[test]
    fn release_str_methods() {
        let (out, _, code) = compile_release_and_run("str", STR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(STR_SRC));
    }

    /// F-strings (Display), list comprehensions, and int/float/str
    /// conversions.
    const FSTR_SRC: &str = "\"\"\"F-strings and conversions.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs = [1, 2, 3]\n    var ys = [x * x for x in xs]\n    print(f\"ys = {ys}\")\n    print(f\"sum = {1 + 2}\")\n    print(int(\"42\"))\n    print(float(3))\n    print(str(42))\n    print(int(2.9))\n";

    #[test]
    fn cranelift_fstrings_and_conversions() {
        let (out, _, code) = compile_and_run("fstr", FSTR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FSTR_SRC));
        assert_eq!(out, "ys = [1, 4, 9]\nsum = 3\n42\n3.0\n42\n2\n");
    }

    #[test]
    fn release_fstrings_and_conversions() {
        let (out, _, code) = compile_release_and_run("fstr", FSTR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FSTR_SRC));
        assert_eq!(out, "ys = [1, 4, 9]\nsum = 3\n42\n3.0\n42\n2\n");
    }

    /// Dicts: literals, set/get/contains/len, keys/values, `in`/`not in`,
    /// iteration over keys, equality, truthiness, the dict() constructor,
    /// and index assignment (lists incl. negative indices).
    const DICT_SRC: &str = "\"\"\"Dicts.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var d = {\"one\": 1, \"two\": 2}\n    print(d)\n    d.set(\"three\", 3)\n    print(d)\n    print(d[\"one\"])\n    d[\"four\"] = 4\n    print(d[\"four\"])\n    print(len(d))\n    print(d.contains(\"two\"))\n    print(d.contains(\"five\"))\n    print(\"two\" in d)\n    print(\"five\" in d)\n    print(2 not in [1, 2, 3])\n    for k in d:\n        print(k)\n    var e = dict()\n    e.set(\"x\", 10)\n    print(e)\n    print(d.keys())\n    print(d.values())\n    print(d == {\"one\": 1, \"two\": 2, \"three\": 3, \"four\": 4})\n    print(bool(d))\n    f = dict()\n    print(bool(f))\n    print(d.len())\n    var l = [1, 2, 3]\n    l[0] = 10\n    l[-1] = 30\n    print(l)\n    print(l[-2])\n";

    #[test]
    fn cranelift_dicts() {
        let (out, _, code) = compile_and_run("dict", DICT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(DICT_SRC));
        assert_eq!(
            out,
            "{one: 1, two: 2}\n{one: 1, two: 2, three: 3}\n1\n4\n4\ntrue\nfalse\ntrue\nfalse\nfalse\none\ntwo\nthree\nfour\n{x: 10}\n[one, two, three, four]\n[1, 2, 3, 4]\ntrue\ntrue\nfalse\n4\n[10, 2, 30]\n2\n"
        );
    }

    #[test]
    fn release_dicts() {
        let (out, _, code) = compile_release_and_run("dict", DICT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(DICT_SRC));
        assert_eq!(
            out,
            "{one: 1, two: 2}\n{one: 1, two: 2, three: 3}\n1\n4\n4\ntrue\nfalse\ntrue\nfalse\nfalse\none\ntwo\nthree\nfour\n{x: 10}\n[one, two, three, four]\n[1, 2, 3, 4]\ntrue\ntrue\nfalse\n4\n[10, 2, 30]\n2\n"
        );
    }

    /// Chars: literals, equality/ordering, char+char/char+str concatenation,
    /// str()/char()/bool() conversions, string indexing (incl. negative and
    /// multi-byte), and string iteration (chars, like indexing).
    const CHAR_SRC: &str = "\"\"\"Chars.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    c = 'a'\n    print(c)\n    print('a' == 'a')\n    print('a' == 'b')\n    print('a' + 'b')\n    print('a' + \"x\")\n    print(\"x\" + 'a')\n    print('b' > 'a')\n    print('a' < 'b')\n    print(str('a'))\n    print(char(\"a\"))\n    print(char(97))\n    print(bool('a'))\n    s = \"hello\"\n    print(s[0])\n    print(s[-1])\n    print(s[1] == 'e')\n    for ch in \"ab\":\n        print(ch)\n    for ch in \"ab\":\n        print(ch == 'a')\n    print(len(\"héllo\"))\n    print(\"héllo\"[1])\n";

    #[test]
    fn cranelift_chars() {
        let (out, _, code) = compile_and_run("char", CHAR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CHAR_SRC));
        assert_eq!(
            out,
            "a\ntrue\nfalse\nab\nax\nxa\ntrue\ntrue\na\na\na\ntrue\nh\no\ntrue\na\nb\ntrue\nfalse\n5\né\n"
        );
    }

    #[test]
    fn release_chars() {
        let (out, _, code) = compile_release_and_run("char", CHAR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CHAR_SRC));
        assert_eq!(
            out,
            "a\ntrue\nfalse\nab\nax\nxa\ntrue\ntrue\na\na\na\ntrue\nh\no\ntrue\na\nb\ntrue\nfalse\n5\né\n"
        );
    }

    /// Sets: literals and add (the first of equal elements kept),
    /// contains, len, `in`/`not in`, iteration, equality, truthiness, and
    /// the set() constructor.
    const SET_SRC: &str = "\"\"\"Sets.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s = {1, 2, 2, 3}\n    print(s)\n    print(len(s))\n    s.add(4)\n    s.add(2)\n    print(s)\n    print(s.contains(2))\n    print(s.contains(9))\n    print(3 in s)\n    print(9 not in s)\n    for x in s:\n        print(x)\n    e = set()\n    print(e)\n    print(bool(e))\n    print(bool(s))\n    t = set([1, 2, 3])\n    print(t)\n    print(s == {1, 2, 2, 3, 4})\n    print(s == {1, 2, 3})\n    u = {\"a\", \"b\"}\n    print(u)\n    print(u.contains(\"a\"))\n    print(\"b\" in u)\n";

    #[test]
    fn cranelift_sets() {
        let (out, _, code) = compile_and_run("set", SET_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(SET_SRC));
        assert_eq!(
            out,
            "{1, 2, 3}\n3\n{1, 2, 3, 4}\ntrue\nfalse\ntrue\ntrue\n1\n2\n3\n4\n{}\nfalse\ntrue\n{1, 2, 3}\ntrue\nfalse\n{a, b}\ntrue\ntrue\n"
        );
    }

    #[test]
    fn release_sets() {
        let (out, _, code) = compile_release_and_run("set", SET_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(SET_SRC));
        assert_eq!(
            out,
            "{1, 2, 3}\n3\n{1, 2, 3, 4}\ntrue\nfalse\ntrue\ntrue\n1\n2\n3\n4\n{}\nfalse\ntrue\n{1, 2, 3}\ntrue\nfalse\n{a, b}\ntrue\ntrue\n"
        );
    }

    /// Inherent methods on classes: `self`/`var self` receivers, methods
    /// calling methods, same-named methods on different classes (runtime
    /// dispatch), and methods with extra args.
    const METHOD_SRC: &str = "\"\"\"Methods.\"\"\"\n\nclass Counter:\n    \"\"\"A counter.\"\"\"\n    n: int\n\n    def get(self: Counter) -> int:\n        \"\"\"Get the count.\"\"\"\n        return self.n\n\n    def bump(var self) -> int:\n        \"\"\"Increment and return.\"\"\"\n        self.n = self.n + 1\n        return self.n\n\n    def bump_twice(var self) -> int:\n        \"\"\"Bump via another method.\"\"\"\n        self.bump()\n        return self.bump()\n\n    def describe(self: Counter, prefix: str) -> str:\n        \"\"\"Describe with a prefix.\"\"\"\n        return prefix + str(self.n)\n\nclass Box:\n    \"\"\"A box.\"\"\"\n    v: int\n\n    def get(self: Box) -> int:\n        \"\"\"Get (same name as Counter.get).\"\"\"\n        return self.v * 10\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var c = Counter(5)\n    print(c.get())\n    print(c.bump_twice())\n    print(c.get())\n    print(c.describe(\"count=\"))\n    b = Box(7)\n    print(b.get())\n";

    #[test]
    fn cranelift_methods() {
        let (out, _, code) = compile_and_run("method", METHOD_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(METHOD_SRC));
        assert_eq!(out, "5\n7\n7\ncount=7\n70\n");
    }

    #[test]
    fn release_methods() {
        let (out, _, code) = compile_release_and_run("method", METHOD_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(METHOD_SRC));
        assert_eq!(out, "5\n7\n7\ncount=7\n70\n");
    }

    /// Trait operators on classes: `a + b` desugars to a trait lookup
    /// (Add/Sub/Mul/Ord), dispatched at runtime on the left operand's
    /// class. Eq/NotEq stay structural (field-wise).
    const OP_SRC: &str = "\"\"\"Operators.\"\"\"\n\nclass Vec2:\n    \"\"\"A 2D vector.\"\"\"\n    x: float\n    y: float\n\n    @trait(Add)\n    operator +(self: Vec2, other: Vec2) -> Vec2:\n        \"\"\"Add component-wise.\"\"\"\n        return Vec2(self.x + other.x, self.y + other.y)\n\n    @trait(Sub)\n    operator -(self: Vec2, other: Vec2) -> Vec2:\n        \"\"\"Subtract component-wise.\"\"\"\n        return Vec2(self.x - other.x, self.y - other.y)\n\n    @trait(Mul)\n    operator *(self: Vec2, k: float) -> Vec2:\n        \"\"\"Scale by a float.\"\"\"\n        return Vec2(self.x * k, self.y * k)\n\n    @trait(Ord)\n    operator <(self: Vec2, other: Vec2) -> bool:\n        \"\"\"Compare by squared length.\"\"\"\n        return self.x * self.x + self.y * self.y < other.x * other.x + other.y * other.y\n\nclass Point:\n    \"\"\"A point.\"\"\"\n    x: int\n\n    @trait(Add)\n    operator +(self: Point, other: Point) -> Point:\n        \"\"\"Add points.\"\"\"\n        return Point(self.x + other.x)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = Vec2(1.0, 2.0)\n    var b = Vec2(3.0, 4.0)\n    var c = a + b\n    print(c.x, c.y)\n    var d = a - b\n    print(d.x, d.y)\n    var e = a * 2.5\n    print(e.x, e.y)\n    print(a < b)\n    print(b < a)\n    var p = Point(1)\n    var q = Point(2)\n    var r = p + q\n    print(r.x)\n    print(a == Vec2(1.0, 2.0))\n    print(a == b)\n";

    #[test]
    fn cranelift_operators() {
        let (out, _, code) = compile_and_run("op", OP_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(OP_SRC));
        assert_eq!(out, "4.0 6.0\n-2.0 -2.0\n2.5 5.0\ntrue\nfalse\n3\ntrue\nfalse\n");
    }

    #[test]
    fn release_operators() {
        let (out, _, code) = compile_release_and_run("op", OP_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(OP_SRC));
        assert_eq!(out, "4.0 6.0\n-2.0 -2.0\n2.5 5.0\ntrue\nfalse\n3\ntrue\nfalse\n");
    }

    /// The remaining binary operators: `**` (int checked pow, float powf,
    /// mixed coerces), `^`/`&`/`|` (ints), `<<`/`>>` (int shifts) — plus
    /// shortest-round-trip float display (0.1, 1/3, 0.30000000000000004).
    const POW_SRC: &str = "\"\"\"Pow, bitwise, shift.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(2 ** 10)\n    print(2 ** 0)\n    print(0 ** 0)\n    print((-2) ** 3)\n    print(2.0 ** 0.5)\n    print(2 ** 0.5)\n    print(5 ^ 3)\n    print(5 & 3)\n    print(5 | 3)\n    print(1 << 4)\n    print(256 >> 4)\n    print(-8 >> 1)\n    print(1.0 / 3.0)\n    print(0.1)\n    print(0.30000000000000004)\n";

    #[test]
    fn cranelift_pow_bitwise_shift() {
        let (out, _, code) = compile_and_run("pow", POW_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(POW_SRC));
        assert_eq!(
            out,
            "1024\n1\n1\n-8\n1.4142135623730951\n1.4142135623730951\n6\n1\n7\n16\n16\n-4\n0.3333333333333333\n0.1\n0.30000000000000004\n"
        );
    }

    #[test]
    fn release_pow_bitwise_shift() {
        let (out, _, code) = compile_release_and_run("pow", POW_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(POW_SRC));
        assert_eq!(
            out,
            "1024\n1\n1\n-8\n1.4142135623730951\n1.4142135623730951\n6\n1\n7\n16\n16\n-4\n0.3333333333333333\n0.1\n0.30000000000000004\n"
        );
    }

    /// Enums: variant construction (bare names and with payloads), the
    /// prelude's Option/Result variants, display, structural equality,
    /// enum methods, and enum trait operators.
    const ENUM_SRC: &str = "\"\"\"Enums.\"\"\"\n\nenum Color:\n    \"\"\"A color.\"\"\"\n    Red\n    Green\n    Blue\n\nenum Shape:\n    \"\"\"A shape.\"\"\"\n    Circle(float)\n    Rect(float, float)\n    Empty\n\n    def name(self: Shape) -> str:\n        \"\"\"A method on an enum.\"\"\"\n        return \"shape\"\n\n    @trait(Add)\n    operator +(self: Shape, other: Shape) -> Shape:\n        \"\"\"Combine (dummy).\"\"\"\n        return Circle(1.0)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var c = Red\n    print(c)\n    var s = Circle(2.5)\n    print(s)\n    var r = Rect(1.0, 2.0)\n    print(r)\n    print(c == Red)\n    print(c == Green)\n    print(s == Circle(2.5))\n    print(s.name())\n    var combined = s + s\n    print(combined)\n    print(Empty)\n    var o = Some(42)\n    print(o)\n    var n = None\n    print(n)\n    var res = Ok(7)\n    print(res)\n    var e = Err(\"boom\")\n    print(e)\n";

    #[test]
    fn cranelift_enums() {
        let (out, _, code) = compile_and_run("enum", ENUM_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(ENUM_SRC));
        assert_eq!(
            out,
            "Red\nCircle(2.5)\nRect(1.0, 2.0)\ntrue\nfalse\ntrue\nshape\nCircle(1.0)\nEmpty\nSome(42)\nNone\nOk(7)\nErr(boom)\n"
        );
    }

    #[test]
    fn release_enums() {
        let (out, _, code) = compile_release_and_run("enum", ENUM_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(ENUM_SRC));
        assert_eq!(
            out,
            "Red\nCircle(2.5)\nRect(1.0, 2.0)\ntrue\nfalse\ntrue\nshape\nCircle(1.0)\nEmpty\nSome(42)\nNone\nOk(7)\nErr(boom)\n"
        );
    }

    /// `?` (Propagate), `with` (LetUnwrap), and the Option/Result methods
    /// that don't take function values (is_some/is_none/is_ok/is_err/
    /// unwrap/expect/unwrap_or).
    const Q_SRC: &str = "\"\"\"? and with and Option/Result.\"\"\"\n\nclass ParseError:\n    \"\"\"A parse error.\"\"\"\n    msg: str\n\n    @trait(Error)\n    def message(self) -> str:\n        \"\"\"The message.\"\"\"\n        return self.msg\n\ndef parse(s: str) -> Result[int, ParseError]:\n    \"\"\"Parse an int.\"\"\"\n    if s == \"\":\n        return Err(ParseError(\"empty\"))\n    return Ok(7)\n\ndef parse_or_raise(s: str) -> int throws ParseError:\n    \"\"\"Parse or raise.\"\"\"\n    var n = parse(s)?\n    return n\n\ndef none_val() -> Option[int]:\n    \"\"\"Return None.\"\"\"\n    return None\n\ndef main() throws ParseError:\n    \"\"\"Run.\"\"\"\n    print(parse_or_raise(\"x\"))\n    var r = parse(\"\")\n    print(r.is_err())\n    print(r.is_ok())\n    var o = Some(42)\n    print(o.is_some())\n    print(o.is_none())\n    print(o.unwrap())\n    print(o.unwrap_or(0))\n    var n = none_val()\n    print(n.is_none())\n    print(n.unwrap_or(99))\n    with res = parse(\"y\"):\n        print(res)\n";

    #[test]
    fn cranelift_propagate_and_with() {
        let (out, _, code) = compile_and_run("q", Q_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(Q_SRC));
        assert_eq!(out, "7\ntrue\nfalse\ntrue\nfalse\n42\n42\ntrue\n99\n7\n");
    }

    #[test]
    fn release_propagate_and_with() {
        let (out, _, code) = compile_release_and_run("q", Q_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(Q_SRC));
        assert_eq!(out, "7\ntrue\nfalse\ntrue\nfalse\n42\n42\ntrue\n99\n7\n");
    }

    /// Match: variant patterns with payload bindings, literal patterns,
    /// guards, wildcards, Option/Result matching — plus `and`/`or`/`not`
    /// (lowered for the desugared conditions).
    const MATCH_SRC: &str = "\"\"\"Match.\"\"\"\n\nenum Shape:\n    \"\"\"A shape.\"\"\"\n    Circle(float)\n    Rect(float, float)\n    Empty\n\ndef describe(s: Shape) -> str:\n    \"\"\"Describe a shape.\"\"\"\n    match s:\n        case Circle(r):\n            return f\"circle of radius {r}\"\n        case Rect(w, h):\n            return f\"rect {w} x {h}\"\n        case Empty:\n            return \"empty\"\n        case _:\n            return \"unknown\"\n\ndef classify(n: int) -> str:\n    \"\"\"Literal patterns and guards.\"\"\"\n    match n:\n        case 0:\n            return \"zero\"\n        case 1:\n            return \"one\"\n        case x if x < 0:\n            return \"negative\"\n        case _:\n            return \"many\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(describe(Circle(2.0)))\n    print(describe(Rect(3.0, 4.0)))\n    print(describe(Empty))\n    print(classify(0))\n    print(classify(1))\n    print(classify(-5))\n    print(classify(42))\n    var opt = Some(42)\n    match opt:\n        case Some(v):\n            print(v)\n        case None:\n            print(0)\n    var x = 5\n    if x > 0 and x < 10:\n        print(\"and works\")\n    print(not false)\n";

    #[test]
    fn cranelift_match() {
        let (out, _, code) = compile_and_run("match", MATCH_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(MATCH_SRC));
        assert_eq!(
            out,
            "circle of radius 2.0\nrect 3.0 x 4.0\nempty\nzero\none\nnegative\nmany\n42\nand works\ntrue\n"
        );
    }

    #[test]
    fn release_match() {
        let (out, _, code) = compile_release_and_run("match", MATCH_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(MATCH_SRC));
        assert_eq!(
            out,
            "circle of radius 2.0\nrect 3.0 x 4.0\nempty\nzero\none\nnegative\nmany\n42\nand works\ntrue\n"
        );
    }

    /// The Result-returning error channel: a `throws E` function's
    /// low-level return is Result[T, E] — `raise` → return Err, `?` →
    /// unwrap-or-return-Err, bare calls to throwing functions →
    /// unwrap-or-propagate, `with` on a Result unwraps. An Err escaping
    /// main is reported at the boundary.
    const RESULT_SRC: &str = "\"\"\"Result-returning error channel.\"\"\"\n\nclass ParseError:\n    \"\"\"A parse error.\"\"\"\n    msg: str\n\n    @trait(Error)\n    def message(self) -> str:\n        \"\"\"The message.\"\"\"\n        return self.msg\n\ndef parse(s: str) -> Result[int, ParseError]:\n    \"\"\"Parse an int.\"\"\"\n    if s == \"\":\n        return Err(ParseError(\"empty\"))\n    return Ok(7)\n\ndef risky(n: int) -> int throws ParseError:\n    \"\"\"Raise on negative.\"\"\"\n    if n < 0:\n        raise ParseError(\"negative\")\n    return n\n\ndef chain(n: int) -> int throws ParseError:\n    \"\"\"Call a throwing function (bare call, no ?).\"\"\"\n    var x = risky(n)\n    return x\n\ndef main() throws ParseError:\n    \"\"\"Run.\"\"\"\n    print(chain(5))\n    var n = parse(\"x\")?\n    print(n)\n    with res = parse(\"y\"):\n        print(res)\n";

    #[test]
    fn cranelift_result_error_channel() {
        let (out, _, code) = compile_and_run("result", RESULT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(RESULT_SRC));
        assert_eq!(out, "5\n7\n7\n");
    }

    #[test]
    fn release_result_error_channel() {
        let (out, _, code) = compile_release_and_run("result", RESULT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(RESULT_SRC));
        assert_eq!(out, "5\n7\n7\n");
    }

    /// Try/except catching: the try body is lifted into a Result-returning
    /// inner function; the try statement is a call + a match on Ok/Err
    /// dispatching to the handlers (typed + bare, name binding), with
    /// orelse and finally.
    const TRY_SRC: &str = "\"\"\"Try/except.\"\"\"\n\nclass ParseError:\n    \"\"\"A parse error.\"\"\"\n    msg: str\n\n    @trait(Error)\n    def message(self) -> str:\n        \"\"\"The message.\"\"\"\n        return self.msg\n\ndef risky(n: int) -> int throws ParseError:\n    \"\"\"Raise on negative.\"\"\"\n    if n < 0:\n        raise ParseError(\"negative\")\n    return n\n\ndef main() throws ParseError:\n    \"\"\"Run.\"\"\"\n    try:\n        print(risky(-1))\n    except ParseError as e:\n        print(e.message())\n    except:\n        print(\"unknown\")\n    finally:\n        print(\"done\")\n    try:\n        print(risky(5))\n    except ParseError as e:\n        print(e.message())\n    else:\n        print(\"no error\")\n    finally:\n        print(\"done2\")\n    var i = 0\n    while i < 3:\n        try:\n            if i == 1:\n                raise ParseError(\"mid\")\n            print(i)\n        except ParseError:\n            print(\"caught\")\n        i += 1\n";

    #[test]
    fn cranelift_try_except() {
        let (out, _, code) = compile_and_run("try", TRY_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRY_SRC));
        assert_eq!(out, "negative\ndone\n5\nno error\ndone2\n0\ncaught\n2\n");
    }

    #[test]
    fn release_try_except() {
        let (out, _, code) = compile_release_and_run("try", TRY_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRY_SRC));
        assert_eq!(out, "negative\ndone\n5\nno error\ndone2\n0\ncaught\n2\n");
    }

    /// Mutable capture in try bodies: a try body that rebinds an
    /// enclosing `var` is lifted with the variable passed by address
    /// (`var T` param); read-only captures stay by value. Covers
    /// rebind on the Ok path and in a handler, rebind+read, a nested
    /// try (rebind through two levels of lifting), a `var T` param
    /// passed by value (mutation-through), and a `return` after a try
    /// in a non-throwing function.
    const TRY_CAPTURE_SRC: &str = r#""""Mutable capture in try bodies."""

def risky(x: int) -> int throws ValueError:
    """Risky."""
    if x < 0:
        raise ValueError("neg")
    return x

def bump(xs: var list[int]):
    """Append through a var param (by value)."""
    xs.append(1)

def after_try(x: int) -> int:
    """Return after a try in a non-throwing function."""
    var y = 0
    try:
        y = risky(x)
    except:
        y = -1
    return y + 100

def main():
    """Run."""
    var y = 0
    try:
        y = risky(5)
    except:
        y = 0
    print(y)
    var z = 1
    try:
        z = risky(-3)
    except:
        z = 99
    print(z)
    var acc = 10
    try:
        acc = acc + risky(5)
    except:
        acc = acc + 1000
    print(acc)
    var m = [41]
    bump(m)
    print(m)
    print(after_try(7))
    print(after_try(-7))
    var a = 0
    var b = 0
    try:
        a = risky(5)
        try:
            b = risky(7)
        except:
            b = 1
        a = a + b
    except:
        a = 0
    print(a)
    print(b)
"#;

    #[test]
    fn cranelift_try_mutable_capture() {
        let (out, _, code) = compile_and_run("trycap", TRY_CAPTURE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRY_CAPTURE_SRC));
        assert_eq!(out, "5\n99\n15\n[41, 1]\n107\n99\n12\n7\n");
    }

    #[test]
    fn release_try_mutable_capture() {
        let (out, _, code) = compile_release_and_run("trycap", TRY_CAPTURE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRY_CAPTURE_SRC));
        assert_eq!(out, "5\n99\n15\n[41, 1]\n107\n99\n12\n7\n");
    }

    /// The `v[lo:hi]` slice syntax on lists and strings: open bounds
    /// default to 0 / len(v), out-of-range bounds clamp, lo > hi swaps,
    /// strings slice by code point.
    const SLICE_SRC: &str = r#""""Slice syntax."""

def main():
    """Run."""
    var xs = [10, 20, 30, 40, 50]
    print(xs[1:])
    print(xs[:2])
    print(xs[1:3])
    print(xs[:])
    print(xs[2:99])
    print(xs[-5:2])
    print(xs[3:1])
    print(xs[5:5])
    var s = "hello world"
    print(s[1:])
    print(s[:5])
    print(s[6:11])
    print(s[3:99])
    var u = "héllo wörld"
    print(u[1:4])
    print(u[:])
    print(len(xs[1:3]))
"#;

    #[test]
    fn cranelift_slice_syntax() {
        let (out, _, code) = compile_and_run("slice", SLICE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(SLICE_SRC));
        assert_eq!(
            out,
            "[20, 30, 40, 50]\n[10, 20]\n[20, 30]\n[10, 20, 30, 40, 50]\n[30, 40, 50]\n[10, 20]\n[]\n[]\nello world\nhello\nworld\nlo world\néll\nhéllo wörld\n2\n"
        );
    }

    #[test]
    fn release_slice_syntax() {
        let (out, _, code) = compile_release_and_run("slice", SLICE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(SLICE_SRC));
        assert_eq!(
            out,
            "[20, 30, 40, 50]\n[10, 20]\n[20, 30]\n[10, 20, 30, 40, 50]\n[30, 40, 50]\n[10, 20]\n[]\n[]\nello world\nhello\nworld\nlo world\néll\nhéllo wörld\n2\n"
        );
    }

    /// Trait declarations (compile-time only — skipped by the codegen),
    /// several operators of one trait on a class (the symbol name
    /// includes the operator variant), constructor calls with explicit
    /// type arguments (an annotated empty list), and generic functions
    /// with bounds.
    const TRAITS_SRC: &str = r#""""Traits, generics, type-args constructors."""

trait Area:
    """Types that have an area."""
    def area(self) -> float

@copy
@clone
class Vec2:
    """A 2D vector."""
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise."""
        return Vec2(self.x + other.x, self.y + other.y)

    @trait(Ord)
    operator <(self: Vec2, other: Vec2) -> bool:
        """Less-than, lexicographic."""
        return self.x < other.x or (self.x == other.x and self.y < other.y)

    @trait(Ord)
    operator >(self: Vec2, other: Vec2) -> bool:
        """Greater-than."""
        return other < self

    @trait(Ord)
    operator <=(self: Vec2, other: Vec2) -> bool:
        """Less-or-equal."""
        return self < other or self == other

    @trait(Ord)
    operator >=(self: Vec2, other: Vec2) -> bool:
        """Greater-or-equal."""
        return self > other or self == other

    @trait(Area)
    def area(self) -> float:
        """A stand-in area: x + y."""
        return self.x + self.y

def add_all[T: Add + Clone](xs: list[T]) -> T:
    """Sum a list of Add values (the operator resolves through the bound)."""
    var acc = xs[0].clone()
    for x in xs[1:]:
        acc = acc + x
    return acc

def describe[T: Area + Display](v: T) -> str:
    """Method through the Area bound; interpolation through Display."""
    return f"{v} has area {v.area()}"

def identity[T](x: own T) -> T:
    """Return the value unchanged."""
    return x

def main():
    """Run."""
    var vs = [Vec2(1.0, 2.0), Vec2(3.0, 4.0)]
    var sum = add_all(vs)
    print(sum.x, sum.y)
    print(describe(Vec2(5.0, 6.0)))
    var a = Vec2(1.0, 2.0)
    var b = Vec2(3.0, 4.0)
    print(a < b, a > b, a <= b, a >= b)
    var ys: list[int] = []
    print(len(ys))
    print(identity(42))
    print(identity("hello"))
"#;

    #[test]
    fn cranelift_traits_generics() {
        let (out, _, code) = compile_and_run("traits", TRAITS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRAITS_SRC));
        assert_eq!(out, "4.0 6.0\nVec2(x = 5.0, y = 6.0) has area 11.0\ntrue false true false\n0\n42\nhello\n");
    }

    #[test]
    fn release_traits_generics() {
        let (out, _, code) = compile_release_and_run("traits", TRAITS_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TRAITS_SRC));
        assert_eq!(out, "4.0 6.0\nVec2(x = 5.0, y = 6.0) has area 11.0\ntrue false true false\n0\n42\nhello\n");
    }

    /// Lambdas: lifted to top-level `__lambda_N` functions (captures +
    /// params), called through runtime closures. Covers identity /
    /// selection / thunks, captures (a shared-borrow snapshot taken at
    /// creation), per-iteration capture in a loop, closures stored in a
    /// list and called by index, closure display/truthiness/equality,
    /// and a raising lambda (the error channel through the closure,
    /// caught by an enclosing try).
    const LAMBDA_SRC: &str = r#""""Lambdas."""

def risky(x: int) -> int throws ValueError:
    """Risky."""
    if x < 0:
        raise ValueError("neg")
    return x

def main() throws ValueError:
    """Run."""
    id = lambda x: x
    print(id(1), id("x"))
    sel = lambda x, y: y
    print(sel(1, 2))
    var thunk = lambda: 42
    print(thunk())
    var n = 10
    var get_n = lambda: n
    print(get_n())
    var fs = []
    var i = 0
    while i < 3:
        var j = i
        fs.append(lambda: j)
        i += 1
    print(fs[0](), fs[1](), fs[2]())
    print(get_n)
    print(bool(get_n))
    print(get_n == get_n)
    var f = lambda x: risky(x)
    print(f(5))
    try:
        print(f(-1))
    except ValueError as e:
        print("caught")
    print(f(7))
"#;

    #[test]
    fn cranelift_lambdas() {
        let (out, _, code) = compile_and_run("lambda", LAMBDA_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(LAMBDA_SRC));
        assert_eq!(out, "1 x\n2\n42\n10\n0 1 2\n<lambda>\ntrue\nfalse\n5\ncaught\n7\n");
    }

    #[test]
    fn release_lambdas() {
        let (out, _, code) = compile_release_and_run("lambda", LAMBDA_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(LAMBDA_SRC));
        assert_eq!(out, "1 x\n2\n42\n10\n0 1 2\n<lambda>\ntrue\nfalse\n5\ncaught\n7\n");
    }

    /// An augmented assignment to a field of an element, of a dict value
    /// and along an attribute chain, in BOTH backends: the receiver is
    /// evaluated once (`pick` runs once), a `@copy` element is changed
    /// in place.
    const AUG_FIELD_SRC: &str = r#""""Aug."""

class C:
    """C.

    n: n
    x: x
    s: s
    """
    n: int
    x: float
    s: str

@copy
class K:
    """K.

    n: n
    """
    n: int

class Box:
    """B.

    c: c
    """
    c: C

var calls = 0

def pick(xs: list[C]) -> int:
    """P.

    xs: xs
    returns: 0
    """
    calls += 1
    return 0

def main():
    """Run."""
    var xs: list[C] = [C(0, 1.5, "a"), C(5, 0.0, "")]
    xs[0].n += 1
    xs[pick(xs)].n += 10
    xs[1].x -= 2.5
    xs[0].s += "bc"
    xs[1].n *= 3
    print(xs[0].n, xs[1].n, xs[1].x, xs[0].s, calls)
    var b = Box(C(1, 0.0, ""))
    b.c.n += 41
    var bs = [b]
    bs[0].c.n += 1
    print(bs[0].c.n)
    var ks: list[K] = [K(1)]
    ks[0].n += 1
    print(ks[0].n)
    var d: dict[str, C] = {"a": C(2, 0.0, "")}
    d["a"].n += 3
    print(d["a"].n)
"#;

    #[test]
    fn aug_assign_to_a_field_of_an_element() {
        let want = "11 15 -2.5 abc 1\n43\n2\n5\n";
        assert_eq!(interp_output(AUG_FIELD_SRC), want);
        let (out, _, code) = compile_and_run("augfield", AUG_FIELD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("augfield", AUG_FIELD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// `sort()` on a list of floats in BOTH backends and the
    /// interpreter: ascending, every NaN last, equal elements (`0.0`
    /// and `-0.0`) in their order.
    const FLOAT_SORT_SRC: &str = r#""""Float sort."""

def main():
    """Run."""
    var nan = 0.0 / 0.0
    var xs: list[float] = []
    for v in [3.5, nan, -1.0, 2.0, 1.0 / 0.0, -0.0, 0.0, -1.0 / 0.0, nan, 2.0]:
        xs.append(v)
    xs.sort()
    print(xs)
    var ys: list[float32] = [float32(2.0), float32(nan), float32(-0.5)]
    ys.sort()
    print(ys, nan < 0.0, nan > 0.0)
"#;

    #[test]
    fn float_lists_sort_with_nan_last() {
        let want = "[-inf, -1.0, -0.0, 0.0, 2.0, 2.0, 3.5, inf, nan, nan]\n[-0.5, 2.0, nan] false false\n";
        assert_eq!(interp_output(FLOAT_SORT_SRC), want);
        let (out, _, code) = compile_and_run("floatsort", FLOAT_SORT_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("floatsort", FLOAT_SORT_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A string's bytes in BOTH backends and the interpreter: `find`
    /// and `find_from` give byte offsets, `byte_slice` takes them,
    /// `text_ptr` reads them in place, and an offset inside a character
    /// panics.
    const STR_BYTES_SRC: &str = r#""""String bytes."""

def main():
    """Run."""
    var s = "nä>me\tx>y"
    print(s.byte_len(), len(s), s.find(">"), s.find_from(">", 4), s.find_from(">", 9), s.find_from("x>", 0))
    print(s.byte(1), s.byte(2), s.byte(-1), s.byte_slice(0, s.find(">")), s.byte_slice(s.find("\t") + 1, 100))
    unsafe:
        var t = s.text_ptr()
        print(t[0], t[2], t[s.byte_len() - 1])
    print(s.byte_slice(0, 2))
"#;

    #[test]
    fn str_bytes_and_find() {
        let want = "10 9 3 8 -1 7\n195 164 121 nä x>y\n110 164 121\n";
        let mut interp = crate::interp::Interp::new();
        let err = interp.run_source(STR_BYTES_SRC).expect_err("byte_slice inside a character");
        assert!(interp.signal_message(&err).contains("IndexError: byte offset inside a character"));
        assert_eq!(interp.output(), want);
        for (out, err, code) in [compile_and_run("strbytes", STR_BYTES_SRC), compile_release_and_run("strbytes", STR_BYTES_SRC)] {
            assert_eq!((out.as_str(), code), (want, 1));
            assert!(err.contains("IndexError: byte offset inside a character"), "{}", err);
        }
    }

    /// Type aliases and constrained types in BOTH backends and the
    /// interpreter: an alias is its type, a constrained type its base
    /// (the program runs as without them); `type_desc` writes a field's
    /// constraints after its type.
    const CONSTRAINED_SRC: &str = r#""""Constraints."""

type Limit = int[ge=1, le=100]
type Name = str[min_length=3, max_length=20, pattern="^[a-z]+$"]

@schema(extra="forbid", examples=[{"name": "ada"}])
class User:
    """A user.

    name: the name.
    age: the age.
    tags: the tags.
    """
    name: Name
    age: Option[int[ge=0, title="Age", examples=[36, None], deprecated=true]] = None
    tags: set[str] = set()

@schema(union=true)
enum Who:
    """A user or a name.

    U: a user.
    N: a name.
    """
    U(User)
    N(Name)

def page(limit: Limit, q: Option[str[max_length=50]], tags: list[str][max_length=5]) -> int:
    """A page.

    limit: how many.
    q: a query.
    tags: tags.
    returns: twice the limit.
    """
    return limit * 2

def main():
    """Run."""
    var u = User("ada", Some(36), set())
    var l: Limit = 7
    print(page(l, None, []), u.name, type(l) == int)
    print(type_desc(u).split("\n")[1])
    print(type_desc(User).split("\n")[0])
    print(type_desc(Who).split("\n")[1])
"#;

    #[test]
    fn aliases_and_constraints() {
        let want = "14 ada true\nclass User @{\"extra\":\"forbid\",\"examples\":[{\"name\":\"ada\"}]}: name: str @{\"min_length\":3,\"max_length\":20,\"pattern\":\"^[a-z]+$\"}, age: Option[int] @{\"ge\":0,\"title\":\"Age\",\"examples\":[36,null],\"deprecated\":true} = null, tags: set[str] = []\nUser\nenum Who @{\"union\":true}: U(User), N(str)\n";
        assert_eq!(interp_output(CONSTRAINED_SRC), want);
        let (out, _, code) = compile_and_run("constrained", CONSTRAINED_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("constrained", CONSTRAINED_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        // patfmt prints them back as written
        assert_eq!(crate::fmt::format_source(CONSTRAINED_SRC).unwrap(), CONSTRAINED_SRC);
        // an unknown constraint is a parse error naming pydantic's
        let bad = crate::parser::parse(crate::lexer::lex("x: int[minimum=1] = 2\n").unwrap()).unwrap_err();
        assert!(bad.message.contains("unknown constraint `minimum`"), "{}", bad.message);
        assert!(crate::parser::parse(crate::lexer::lex("x: Option[int[primary_key=true, index=true, unique=true, foreign_key=\"team.id\"]] = None\n").unwrap()).is_ok());
        let bad = crate::parser::parse(crate::lexer::lex("x: int[ge=f(1)] = 2\n").unwrap()).unwrap_err();
        assert!(bad.message.contains("a constraint's value is a literal"), "{}", bad.message);
        let bad = crate::parser::parse(crate::lexer::lex("@schema(extras=1)\nclass A:\n    x: int\n").unwrap()).unwrap_err();
        assert!(bad.message.contains("unknown schema setting `extras`"), "{}", bad.message);
    }

    /// Methods with type parameters in BOTH backends and the interpreter:
    /// each call's instance sees its type arguments (`type_desc` of the
    /// handler a registry's method takes), through another generic
    /// method and a generic function, in a generic class too (its
    /// arguments and the method's).
    const GENERIC_METHODS_SRC: &str = r#""""Generic methods, specialized."""

def describe[H](h: H) -> str:
    """A generic function.

    h: anything.
    returns: its type's first line.
    """
    return type_desc(h).split("\n")[0]

class Reg:
    """A registry.

    names: the types registered.
    """
    names: list[str]

    def add[H](var self, h: H) -> int:
        """Register h through another generic method.

        h: a value.
        returns: how many.
        """
        self.note(h)
        return len(self.names)

    def note[T](var self, x: T):
        """Note x's type through a generic function.

        x: a value.
        """
        self.names.append(describe(x))

class Box[T]:
    """A box.

    v: its value.
    """
    v: T

    def with_[U](self, u: U) -> str:
        """Both types.

        u: another value.
        returns: them.
        """
        return type_desc(self.v) + " / " + describe(u)

def f(a: int, b: str) -> bool:
    """F.

    a: a.
    b: b.
    returns: true.
    """
    return true

def main():
    """Run."""
    var r = Reg([])
    r.add(f)
    r.add(2.5)
    print(r.add(["x"]), r.names)
    print(Box(1).with_("s"), Box([1.5]).with_(Box(1)))
"#;

    #[test]
    fn generic_methods_are_specialized() {
        let want = "3 [fn(int, str) -> bool, float, list[str]]\nint / str list[float] / Box[int]\n";
        assert_eq!(interp_output(GENERIC_METHODS_SRC), want);
        let (out, _, code) = compile_and_run("genericmethods", GENERIC_METHODS_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("genericmethods", GENERIC_METHODS_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// `for x in move f()` in BOTH backends and the interpreter: the loop
    /// owns the call's result, each element moves into the loop variable
    /// (and on into a list) and is dropped once, by its last holder.
    const FOR_MOVE_CALL_SRC: &str = r#""""Moving out of a call's result."""

class Res:
    """A value that reports its drop.

    name: its name.
    """
    name: str

    def drop(own self):
        """Report."""
        print("drop", self.name)

def make() -> list[Res]:
    """Two values.

    returns: them.
    """
    return [Res("a"), Res("b")]

def keep(r: own Res, into: var list[Res]):
    """Keep r.

    r: the value.
    into: where.
    """
    into.append(r)

def main():
    """Run."""
    var kept: list[Res] = []
    for r in move make():
        print("got", r.name)
        keep(move r, kept)
    print("kept", len(kept))
    kept.clear()
    print("end")
"#;

    #[test]
    fn for_move_over_a_call_owns_each_element() {
        let want = "got a\ngot b\nkept 2\ndrop a\ndrop b\nend\n";
        assert_eq!(interp_output(FOR_MOVE_CALL_SRC), want);
        let (out, _, code) = compile_and_run("formovecall", FOR_MOVE_CALL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("formovecall", FOR_MOVE_CALL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// Generators (src/mir_gen.rs) in every mode: a `for` straight over
    /// a generator's call (inlined) and over a generator held in a name
    /// (resumed on its own stack) give the same items, in the same order
    /// with the generator's own effects, through its `return`, a loop's
    /// `break` and `continue`, an error it raises, and nested generators.
    const GEN_LOOPS_SRC: &str = r#""""Generator loops, inlined and not."""

def grid(n: int, stop_at: int) -> Iterator[(int, int)]:
    """Pairs, ending early.

    n: the side.
    stop_at: the sum that ends it.
    returns: the pairs.
    """
    var i = 0
    while i < n:
        for j in range(n):
            if i + j == stop_at:
                print("g: return", i, j)
                return
            if j == 1:
                continue
            yield (i, j)
        i += 1
    print("g: end")

def seq(x: int) -> Iterator[int]:
    """Three yields and a loop.

    x: a start.
    returns: x, x + 1, then x + 1 and x + 11.
    """
    var t = x
    print("s: start", t)
    yield t
    t += 1
    yield t
    for k in range(2):
        yield t + k * 10

def fails(n: int) -> Iterator[int] throws ValueError:
    """Fails at n.

    n: the failing value.
    returns: the values before it.
    throws ValueError: at n.
    """
    for i in range(10):
        if i == n:
            raise ValueError("at " + str(i))
        yield i

def doubled(n: int) -> Iterator[int]:
    """Over a generator.

    n: the start.
    returns: the doubles.
    """
    for t in seq(n):
        yield t * 2

def scale(x: int) -> int:
    """Times ten.

    x: a value.
    returns: x * 10.
    """
    return x * 10

def scaled(n: int) -> Iterator[int]:
    """Scaled numbers (a consumer's local of the name keeps its loop).

    n: the bound.
    returns: them.
    """
    for i in range(n):
        yield scale(i)

def first_over(limit: int) -> int:
    """A return from inside the loop.

    limit: the bound.
    returns: the first doubled value over it, or -1.
    """
    for v in doubled(5):
        if v > limit:
            return v
    return -1

def main() throws ValueError:
    """Run both forms.

    throws ValueError: fails'.
    """
    for n in [3, 4]:
        var a: list[int] = []
        for i, j in grid(n, 4):
            if j == 0:
                continue
            a.append(i * 10 + j)
        var b: list[int] = []
        var it = grid(n, 4)
        for i, j in it:
            if j == 0:
                continue
            b.append(i * 10 + j)
        print(a, b)
    var i = 7
    for t in seq(i):
        var h = t * 100
        if t > 8:
            break
        print("t", t, h)
    print("i", i)
    print(first_over(14), first_over(1000))
    try:
        for v in fails(2):
            print("f", v)
    except ValueError as e:
        print("error", e)
    var h = fails(1)
    try:
        for v in h:
            print("f", v)
    except ValueError as e:
        print("error", e)
    print(list(doubled(1)))
    var scale = 5
    for v in scaled(2):
        print(v, scale)
"#;

    #[test]
    fn generator_loops_inlined_and_resumed_agree() {
        let out = interp_output(GEN_LOOPS_SRC);
        assert!(out.contains("[2, 12] [2, 12]\n") && out.contains("[2, 3, 12] [2, 3, 12]\n"), "{}", out);
        assert!(out.contains("s: start 7\nt 7 700\nt 8 800\nt 8 800\ni 7\n"), "{}", out);
        assert!(out.contains("32 -1\n") && out.contains("f 0\nf 1\nerror ValueError(\"at 2\")\nf 0\nerror ValueError(\"at 1\")\n"), "{}", out);
        assert!(out.ends_with("s: start 1\n[2, 4, 4, 24]\n0 5\n10 5\n"), "{}", out);
        let (c, _, code) = compile_and_run("genloops", GEN_LOOPS_SRC);
        assert_eq!((c.as_str(), code), (out.as_str(), 0));
        let (l, _, code) = compile_release_and_run("genloops", GEN_LOOPS_SRC);
        assert_eq!((l.as_str(), code), (out.as_str(), 0));
    }

    /// A generator as a dependency (FastAPI's `yield`): `next()` sets it
    /// up, `throw(e)` raises e at its `yield` (its handler and `finally`
    /// run, its re-raise reaches the caller), `close()` and a drop before
    /// its end run its `finally`; a `finally` runs after a handler that
    /// raises.
    const GEN_DEPENDENCY_SRC: &str = r#""""A dependency with yield."""

class Db:
    """A connection.

    name: its name.
    """
    name: str

def get_db(name: str) -> Iterator[Db] throws ValueError:
    """A connection for one request.

    name: its name.
    returns: the connection.
    throws ValueError: the request's failure, after the cleanup.
    """
    var db = Db(name)
    print("open", name)
    try:
        yield db
    except ValueError as e:
        print("rollback", e)
        raise e
    finally:
        print("close", db.name)

def main():
    """Run."""
    var a = get_db("a")
    print(a.next().unwrap().name)
    try:
        a.throw(ValueError("bad"))
    except ValueError as e:
        print("caught", e)
    print(a.next())
    var b = get_db("b")
    print(b.next().unwrap().name)
    b.close()
    print(b.next())
    var c = get_db("c")
    print(c.next().unwrap().name)
    var fresh = get_db("d")
    fresh.close()
    print("end")
"#;

    #[test]
    fn generator_throw_close_and_drop_run_finally() {
        let want = "open a\na\nrollback ValueError(\"bad\")\nclose a\ncaught ValueError(\"bad\")\nNone\nopen b\nb\nclose b\nNone\nopen c\nc\nend\nclose c\n";
        assert_eq!(interp_output(GEN_DEPENDENCY_SRC), want);
        let (out, _, code) = compile_and_run("gendep", GEN_DEPENDENCY_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("gendep", GEN_DEPENDENCY_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A program's functions named like C library ones (`remove`, which
    /// std.fs's extern binds, and `send`, which the runtime calls) in
    /// BOTH backends and the interpreter: program symbols take `$pat`,
    /// so neither clashes nor replaces the C library's.
    const LIBC_NAMES_SRC: &str = r#""""Program functions named like C library ones."""

def remove(xs: list[int], v: int) -> int:
    """Count v.

    xs: xs.
    v: v.
    returns: n.
    """
    var n = 0
    for x in xs:
        if x == v:
            n += 1
    return n

def send(msg: str) -> str:
    """Echo.

    msg: m.
    returns: it.
    """
    return "sent " + msg

def main():
    """Run."""
    print(remove([1, 2, 1], 1), send("x"))
"#;

    #[test]
    fn program_functions_named_like_libc() {
        let want = "2 sent x\n";
        assert_eq!(interp_output(LIBC_NAMES_SRC), want);
        let (out, _, code) = compile_and_run("libcnames", LIBC_NAMES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("libcnames", LIBC_NAMES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// `lower`, `upper` and `replace` in BOTH backends and the
    /// interpreter: ASCII letters only change case; `replace` takes the
    /// leftmost occurrences without overlap, an empty `old` as Python.
    const STR_CASE_REPLACE_SRC: &str = r#""""Case and replace."""

def main():
    """Run."""
    var s = "Héllo, World É-42"
    print(s.lower(), s.upper(), len(s.lower()) == len(s))
    print(s.replace("l", "L"), "aaa".replace("aa", "b"), "ab".replace("", "-"))
    print("x".replace("x", ""), "".replace("", "!"), "née née".replace("é", "e"), "abc".replace("zz", "y"))
"#;

    #[test]
    fn str_lower_upper_replace() {
        let want = "héllo, world É-42 HéLLO, WORLD É-42 true\nHéLLo, WorLd É-42 ba -a-b-\n ! nee nee abc\n";
        assert_eq!(interp_output(STR_CASE_REPLACE_SRC), want);
        let (out, _, code) = compile_and_run("strcase", STR_CASE_REPLACE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("strcase", STR_CASE_REPLACE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A tuple's field read off a temporary (`out[i][0]` on a list of
    /// tuples) in BOTH backends and the interpreter: the field moves out
    /// and the tuple's other references are released, so each value is
    /// dropped once, when the list lets it go (the compiled modes kept
    /// them: a leak per read).
    const TUPLE_FIELD_TEMP_SRC: &str = r#""""A tuple's field read off a list's element: the others released."""

class Res:
    """A value that reports its drop.

    name: its name.
    """
    name: str

    def drop(own self):
        """Report."""
        print("drop", self.name)

def first_key(out: list[(str, Res)]) -> str:
    """The first key, read as `out[0][0]`.

    out: the pairs.
    returns: the key.
    """
    return out[0][0]

def main():
    """Run."""
    var out: list[(str, Res)] = [("a", Res("r1")), ("b", Res("r2"))]
    var n = 0
    for i in range(len(out)):
        if out[i][0] == "b":
            n += 1
    print(n, first_key(out), out[1][1].name)
    out.clear()
    print("end")
"#;

    #[test]
    fn tuple_field_of_a_temporary_releases_the_rest() {
        let want = "1 a r2\ndrop r1\ndrop r2\nend\n";
        assert_eq!(interp_output(TUPLE_FIELD_TEMP_SRC), want);
        let (out, _, code) = compile_and_run("tuplefieldtemp", TUPLE_FIELD_TEMP_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("tuplefieldtemp", TUPLE_FIELD_TEMP_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// Elements moved out of lists in BOTH backends and the interpreter:
    /// `for x in move xs` owns each element, `extend` takes a list's;
    /// each element is dropped once, by its last holder.
    const LIST_MOVES_SRC: &str = r#""""Moving out of lists."""

class C:
    """A value.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

def gather(xss: own list[list[C]]) -> list[C]:
    """All the parts, in one list.

    xss: the parts.
    returns: their elements.
    """
    var out: list[C] = []
    for xs in move xss:
        for x in move xs:
            out.append(x)
    return out

def main():
    """Run."""
    var xss: list[list[C]] = [[C(1), C(2)], [C(3)]]
    var all = gather(move xss)
    print(len(all), all[0].n, all[2].n)
    var a: list[C] = [C(10)]
    var b: list[C] = [C(11), C(12)]
    a.extend(move b)
    a.extend([C(13)])
    var c: list[C] = [C(14)]
    a.extend(c.clone())
    print(len(a), a[3].n, len(c))
    var ns = [1, 2]
    ns.extend([3])
    ns.extend(list(range(4, 6)))
    print(ns)
    for var y in move a:
        y.n += 100
        all.append(y)
    print(len(all), all[3].n, all[-1].n)
    print("end")
"#;

    #[test]
    fn elements_move_out_of_lists() {
        let want = "3 1 3\n5 13 1\n[1, 2, 3, 4, 5]\n8 110 114\nend\ndrop 14\ndrop 1\ndrop 2\ndrop 3\ndrop 110\ndrop 111\ndrop 112\ndrop 113\ndrop 114\n";
        assert_eq!(interp_output(LIST_MOVES_SRC), want);
        let (out, _, code) = compile_and_run("listmoves", LIST_MOVES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("listmoves", LIST_MOVES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A class with a `File` field in a program that formats nothing:
    /// its formatter is not generated (fmt.pat is not compiled with the
    /// program), in BOTH backends.
    const FILE_FIELD_SRC: &str = r#""""A writer."""

from std.fs import File, open

class W:
    """W.

    out: the stream.
    """

    out: File

def main():
    """Run."""
    var w = W(open("/tmp/pat_file_field.txt", "w").unwrap())
    w.out.write("hi\n").unwrap()
"#;

    #[test]
    fn a_file_field_without_formatting() {
        let file = std::env::temp_dir().join("pat_file_field.txt");
        for run in [compile_and_run, compile_release_and_run] {
            let _ = std::fs::remove_file(&file);
            let (_, err, code) = run("filefield", &in_temp(FILE_FIELD_SRC));
            assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), code), ("hi\n", 0), "{}", err);
        }
        let _ = std::fs::remove_file(&file);
    }

    /// The interpreter's output on the checked program (what `pat run
    /// --interp` runs: the MIR lowered with the checker's types).
    fn typed_interp_output(src: &str) -> String {
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
        let types = crate::check::check_typed(&hir).unwrap_or_else(|e| panic!("{}:{}: {}", e.span.line, e.span.col, e.message));
        let mir = crate::mir::lower_typed(&hir, Some(&types)).unwrap_or_else(|e| panic!("{}", e.message));
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("interp failed: {}", interp.signal_message(&sig));
        }
        interp.output()
    }

    /// `Option.take()` in BOTH backends and the interpreter: the value
    /// moved out of a local, a field's list element (an index computed
    /// once), None left there; each task dropped once.
    const OPTION_TAKE_SRC: &str = r#""""Option.take."""

class Task:
    """A task.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

class Ring:
    """A ring of slots.

    slots: the tasks in flight.
    """

    slots: list[Option[Task]]

    def take_at(var self, i: int) -> Option[Task]:
        """The task in a slot, taken.

        i: the slot.
        returns: the task, if any.
        """
        return self.slots[i % len(self.slots)].take()

def main():
    """Run."""
    var o: Option[Task] = Some(Task(1))
    var t = o.take()
    print(o.is_none(), t.is_some(), t.unwrap().n)
    var again = o.take()
    print(again.is_none())
    var r = Ring([None, None, None])
    r.slots[0] = Some(Task(2))
    r.slots[2] = Some(Task(3))
    var a = r.take_at(0)
    var b = r.take_at(1)
    print(a.unwrap().n, b.is_none(), r.slots[0].is_none(), r.slots[2].is_some())
    var xs: list[Option[int]] = [Some(5), Some(6)]
    var k = 0
    var v = xs[k + 1].take()
    print(v, xs)
    var ys = [Some("a"), None]
    var w = ys[0].take()
    print(w, ys)
    print("end")
"#;

    #[test]
    fn option_take_moves_the_value_out() {
        let want = "true true 1\ntrue\n2 true true true\nSome(6) [Some(5), None]\nSome(a) [None, None]\nend\ndrop 2\ndrop 3\ndrop 1\n";
        assert_eq!(typed_interp_output(OPTION_TAKE_SRC), want);
        let (out, _, code) = compile_and_run("optiontake", OPTION_TAKE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("optiontake", OPTION_TAKE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// GzFile's lines (a buffer filled by `gzread`, or by `read(2)` for
    /// a plain file; newlines found by `memchr`) in BOTH backends and the
    /// interpreter: gzip and plain input, a line longer than the buffer,
    /// a carriage return kept, no final newline, `read` after
    /// `read_line`, an empty file, files shorter than gzip's magic.
    const GZ_LINES_SRC: &str = r#""""GzFile edge cases."""

from std.fs import remove
from std.gzip import gz_open

def show(path: str) throws IoError:
    """Read a file every way.

    path: the file.
    throws IoError: it cannot be read.
    """
    var g = gz_open(path, "r")?
    var first = g.read_line()?
    var rest = g.read()?
    print(len(first), len(rest), rest.byte_len())
    g.close()
    var h = gz_open(path, "r")?
    var ls = h.lines()?
    print(len(ls), len(ls[0]), ls[len(ls) - 1])
    h.close()
    var k = gz_open(path, "r")?
    var n = 0
    for line in k:
        n += line.byte_len() + 1
    print(n)
    k.close()

def main() throws IoError:
    """Run.

    throws IoError: a file fails.
    """
    var long = "x"
    var parts: list[str] = []
    for i in range(300000):
        parts.append("y")
    long = "".join(parts)
    for mode in ["w", "plain"]:
        if mode == "w":
            var w = gz_open("gz_edge_test.gz", "w")?
            w.write(f"{long}\na\n\nlast")?
            w.close()
            show("gz_edge_test.gz")
        else:
            var f = open("gz_edge_test.txt", "w")?
            f.write(f"head\n{long}\r\nb\n\nend\n")?
            f.close()
            show("gz_edge_test.txt")
    var e = open("gz_edge_test_empty.txt", "w")?
    e.close()
    var z = gz_open("gz_edge_test_empty.txt", "r")?
    var zl = z.read_line()?
    var zs = z.lines()?
    print(zl.byte_len(), zs)
    z.close()
    # small plain files: one byte, gzip's first magic byte alone
    for text in ["x", "\x1f", "\x1fx\nz"]:
        var s = open("gz_edge_test_small.txt", "w")?
        s.write(text)?
        s.close()
        var g = gz_open("gz_edge_test_small.txt", "r")?
        var ls = g.lines()?
        print(len(ls), [l.byte_len() for l in ls])
        g.close()
    remove("gz_edge_test_small.txt")?
    remove("gz_edge_test.gz")?
    remove("gz_edge_test.txt")?
    remove("gz_edge_test_empty.txt")?
"#;

    #[test]
    fn gz_lines_from_a_buffer() {
        // (300013: the long line's \r\n ends it, \r included)
        let want = "300000 7 7\n4 300000 last\n300009\n4 300009 300009\n5 4 end\n300013\n0 []\n1 [1]\n1 [1]\n2 [2, 1]\n";
        assert_eq!(typed_interp_output(GZ_LINES_SRC), want);
        let (out, _, code) = compile_and_run("gzlines", GZ_LINES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("gzlines", GZ_LINES_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A task spawned on a field in BOTH backends and the interpreter
    /// (a case a metagenomic profiler met): the call's arguments are evaluated
    /// at the spawn, so reassigning the field leaves the task its list
    /// (the compiled task read the field when it ran: freed memory).
    const SPAWN_FIELD_SRC: &str = r#""""A task spawned on a field."""

from std.task import set_threads

class B:
    """B.

    xs: the batch.
    ts: the tasks.
    """

    xs: list[int]
    ts: list[Task[int]]

def total(xs: list[int]) -> int:
    """The sum.

    xs: the numbers.
    returns: their sum.
    """
    var t = 0
    for x in xs:
        t += x
    return t

def send(b: var B):
    """Spawn on the batch, then start a new one.

    b: the state.
    """
    b.ts.append(spawn total(b.xs))
    b.xs = []

def main():
    """Run."""
    set_threads(2)
    var b = B([], [])
    for i in range(100):
        b.xs.append(1)
        b.xs.append(2)
        b.xs.append(3)
        send(b)
    var s = 0
    while len(b.ts) > 0:
        s += b.ts.pop().unwrap().join()
    print(s)
"#;

    #[test]
    fn a_spawned_call_holds_its_arguments() {
        assert_eq!(typed_interp_output(SPAWN_FIELD_SRC), "600\n");
        let (out, _, code) = compile_and_run("spawnfield", SPAWN_FIELD_SRC);
        assert_eq!((out.as_str(), code), ("600\n", 0));
        let (out, _, code) = compile_release_and_run("spawnfield", SPAWN_FIELD_SRC);
        assert_eq!((out.as_str(), code), ("600\n", 0));
    }

    /// Deferred lambda bodies in BOTH backends: a `var`-bound lambda's
    /// body is checked at the end of the enclosing block (the checker
    /// defers it), when later uses have resolved the param types —
    /// `var dbl = lambda x: x * 2; xs.map(dbl)` checks and runs.
    const DEFERRED_LAMBDA_SRC: &str = r#""""Deferred lambda bodies."""

def risky(x: int) -> int throws ValueError:
    """Risky."""
    if x < 0:
        raise ValueError("neg")
    return x

def main() throws ValueError:
    """Run."""
    var dbl = lambda x: x * 2
    var xs = [1, 2, 3]
    print(xs.map(dbl))
    var add = lambda x, y: x + y
    print(add(1, 2))
    var f = lambda x: risky(x)
    print(f(5))
    try:
        print(f(-1))
    except ValueError as e:
        print("caught:", e.message())
    if true:
        var g = lambda x: x * 3
        print(xs.map(g))
    var thunk = lambda: 42
    print(thunk())
"#;

    #[test]
    fn cranelift_deferred_lambda_bodies() {
        let (out, _, code) = compile_and_run("deflambda", DEFERRED_LAMBDA_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(DEFERRED_LAMBDA_SRC));
        assert_eq!(out, "[2, 4, 6]\n3\n5\ncaught: neg\n[3, 6, 9]\n42\n");
    }

    #[test]
    fn release_deferred_lambda_bodies() {
        let (out, _, code) = compile_release_and_run("deflambda", DEFERRED_LAMBDA_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(DEFERRED_LAMBDA_SRC));
        assert_eq!(out, "[2, 4, 6]\n3\n5\ncaught: neg\n[3, 6, 9]\n42\n");
    }

    /// Counted for loops in BOTH backends: the `range` builtin
    /// (range(N) / range(lo, hi) / range(lo, hi, step) -> list[int],
    /// materialized) and `for var i in ...` (a mutable loop variable).
    const RANGE_SRC: &str = r#""""Counted for loops."""

def main():
    """Run."""
    print(list(range(4)))
    print(list(range(2, 6)))
    print(list(range(0, 10, 3)))
    print(list(range(10, 0, -3)))
    print(list(range(0)))
    print(list(range(5, 2)))
    print(len(range(100)))
    for i in range(3):
        print(i)
    for var i in range(2, 5):
        i = i * 10
        print(i)
"#;

    #[test]
    fn cranelift_range_and_for_var() {
        let (out, _, code) = compile_and_run("range", RANGE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(RANGE_SRC));
        assert_eq!(
            out,
            "[0, 1, 2, 3]\n[2, 3, 4, 5]\n[0, 3, 6, 9]\n[10, 7, 4, 1]\n[]\n[]\n100\n0\n1\n2\n20\n30\n40\n"
        );
    }

    #[test]
    fn release_range_and_for_var() {
        let (out, _, code) = compile_release_and_run("range", RANGE_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(RANGE_SRC));
        assert_eq!(
            out,
            "[0, 1, 2, 3]\n[2, 3, 4, 5]\n[0, 3, 6, 9]\n[10, 7, 4, 1]\n[]\n[]\n100\n0\n1\n2\n20\n30\n40\n"
        );
    }

    /// Function values: referencing a top-level function by name
    /// (`f = helper`) — a closure over the function's trampoline. Covers
    /// calling through the value, lists of function values, a throwing
    /// function as a value (the Result channel through the closure),
    /// and display (`<fn name>`).
    const FNVAL_SRC: &str = r#""""Function values."""

def risky(x: int) -> int throws ValueError:
    """Risky."""
    if x < 0:
        raise ValueError("neg")
    return x

def double(x: int) -> int:
    """Double."""
    return x * 2

def triple(x: int) -> int:
    """Triple."""
    return x * 3

def main() throws ValueError:
    """Run."""
    var f = double
    print(f(21))
    var fs = [double, triple]
    print(fs[0](10), fs[1](10))
    var g = risky
    print(g(5))
    try:
        print(g(-1))
    except ValueError:
        print("caught")
    print(f)
    print(g)
"#;

    #[test]
    fn cranelift_function_values() {
        let (out, _, code) = compile_and_run("fnval", FNVAL_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FNVAL_SRC));
        assert_eq!(out, "42\n20 30\n5\ncaught\n<fn double>\n<fn risky>\n");
    }

    #[test]
    fn release_function_values() {
        let (out, _, code) = compile_release_and_run("fnval", FNVAL_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FNVAL_SRC));
        assert_eq!(out, "42\n20 30\n5\ncaught\n<fn double>\n<fn risky>\n");
    }

    /// Top-level statements in BOTH backends: the entry point is a
    /// wrapper that registers methods/operators, runs the top-level
    /// statements, then calls the user's `main` (renamed
    /// `pat_user_main`). Top-level bindings are runtime-managed globals
    /// (visible to every function, like the interpreter's globals).
    const TOPLEVEL_SRC: &str = r#""""Top-level statements."""

class Counter:
    """A counter."""
    n: int

    def bump(var self):
        """Bump."""
        self.n = self.n + 1

def risky(x: int) -> int throws ValueError:
    """Risky."""
    if x < 0:
        raise ValueError("neg")
    return x

var c = Counter(10)
c.bump()
print(c.n)
try:
    print(risky(5))
except ValueError:
    print("caught0")
try:
    print(risky(-1))
except ValueError:
    print("caught")

def main():
    """Main."""
    print(c.n)
    c.bump()
    print(c.n)
"#;

    #[test]
    fn cranelift_top_level_statements() {
        let (out, _, code) = compile_and_run("top", TOPLEVEL_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TOPLEVEL_SRC));
        assert_eq!(out, "11\n5\ncaught\n11\n12\n");
    }

    #[test]
    fn release_top_level_statements() {
        let (out, _, code) = compile_release_and_run("top", TOPLEVEL_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(TOPLEVEL_SRC));
        assert_eq!(out, "11\n5\ncaught\n11\n12\n");
    }

    /// std.fs in BOTH backends: `write_file`/`read_file`/`open` (the
    /// Result-returning builtins) and the File methods (`write`,
    /// `read_line` — Result-returning per the spec, unwrapped with
    /// `?`) through `with` + runtime method dispatch. Imports
    /// are no-ops (the checker resolves std.* names to prelude
    /// builtins).
    const FS_SRC: &str = r#""""std.fs."""

from std.fs import open

def main() throws IoError:
    """Run."""
    var w = write_file("/tmp/pat_fs_test.txt", "hello fs")
    print(w.is_ok())
    var s = read_file("/tmp/pat_fs_test.txt")?
    print(s)
    with var f = open("/tmp/pat_fs_test2.txt", "w"):
        f.write("line1\n")?
        f.write("line2\n")?
    with var g = open("/tmp/pat_fs_test2.txt", "r"):
        print(g.read_line()?)
        print(g.read_line()?)
        print(g.read_line()?)
    var missing = read_file("/tmp/pat_fs_no_such_file.txt")
    print(missing.is_err())
"#;

    #[test]
    fn cranelift_std_fs() {
        let (out, _, code) = compile_and_run("fs", &in_temp(FS_SRC));
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(&in_temp(FS_SRC)));
        assert_eq!(out, "true\nhello fs\nline1\nline2\n\ntrue\n");
    }

    #[test]
    fn release_std_fs() {
        let (out, _, code) = compile_release_and_run("fs", &in_temp(FS_SRC));
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(&in_temp(FS_SRC)));
        assert_eq!(out, "true\nhello fs\nline1\nline2\n\ntrue\n");
    }

    /// Higher-order collection/Option/Result methods in BOTH backends
    /// (runtime-only: the method calls go through `pat_call_method`,
    /// which dispatches to helpers registered at startup). Covers
    /// list map/filter/fold, Option map/and_then/or_else, Result
    /// map/map_err/and_then — with inline lambdas whose param types are
    /// inferred from the calling context.
    const HIGHER_ORDER_SRC: &str = r#""""Higher-order methods."""

def main():
    """Run."""
    var xs = [1, 2, 3, 4]
    print(xs.map(lambda x: x * 2))
    print(xs.filter(lambda x: x % 2 == 0))
    print(xs.fold(0, lambda acc, x: acc + x))
    var some = Some(5)
    var no_val: Option[int] = None
    print(some.map(lambda x: x * 2))
    print(no_val.map(lambda x: x * 2))
    print(some.and_then(lambda x: Some(x + 1)))
    print(no_val.and_then(lambda x: Some(x + 1)))
    print(no_val.or_else(lambda: 99))
    print(some.or_else(lambda: 99))
    var ok = Ok(3)
    var err: Result[int, str] = Err("bad")
    print(ok.map(lambda x: x * 2))
    print(err.map(lambda x: x * 2))
    print(err.map_err(lambda e: "wrapped"))
    print(ok.and_then(lambda x: Ok(x + 1)))
    print(err.and_then(lambda x: Ok(x + 1)))
"#;

    #[test]
    fn cranelift_higher_order_methods() {
        let (out, _, code) = compile_and_run("ho", HIGHER_ORDER_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(HIGHER_ORDER_SRC));
        assert_eq!(
            out,
            "[2, 4, 6, 8]\n[2, 4]\n10\nSome(10)\nNone\nSome(6)\nNone\n99\n5\nOk(6)\nErr(bad)\nErr(wrapped)\nOk(4)\nErr(bad)\n"
        );
    }

    #[test]
    fn release_higher_order_methods() {
        let (out, _, code) = compile_release_and_run("ho", HIGHER_ORDER_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(HIGHER_ORDER_SRC));
        assert_eq!(
            out,
            "[2, 4, 6, 8]\n[2, 4]\n10\nSome(10)\nNone\nSome(6)\nNone\n99\n5\nOk(6)\nErr(bad)\nErr(wrapped)\nOk(4)\nErr(bad)\n"
        );
    }

    /// `std.args`: `argv()` in BOTH backends (the script arguments —
    /// the program path is excluded, matching `pat run <file> [args...]`).
    const ARGV_SRC: &str = r#""""std.args: argv."""

def main():
    """Run."""
    var args = argv()
    print(len(args))
    for a in args:
        print(a)
"#;

    #[test]
    fn cranelift_std_args() {
        let (out, _, code) = compile_and_run("argv", ARGV_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(ARGV_SRC));
        assert_eq!(out, "0\n");
    }

    #[test]
    fn release_std_args() {
        let (out, _, code) = compile_release_and_run("argv", ARGV_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(ARGV_SRC));
        assert_eq!(out, "0\n");
    }

    /// `std.args.getopt`: the same parse in the JIT, the release backend
    /// (runtime/std/args.pat) and the interpreter (its builtin).
    const GETOPT_SRC: &str = r#""""std.args: getopt."""

from std.args import getopt

def main() throws ValueError:
    """Run.

    throws ValueError: a valued option is last.
    """
    var r = getopt(["-2", "-s13", "--seed", "42", "-x", "db", "--verbose", "--", "-", "in.fq"], "sx")
    print(r[0])
    print(r[1]["s"] + "|" + r[1]["x"])
    print(r[2])
    var r2 = getopt(["--out=sam", "-p4", "r1.fq"], "pout")
    print(r2[1]["out"] + "," + r2[1]["p"] + " " + r2[2][0])
    try:
        getopt(["-s"], "s")
    except ValueError as e:
        print("caught " + e.message())
"#;

    #[test]
    fn cranelift_std_args_getopt() {
        let (out, _, code) = compile_and_run("getopt", GETOPT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(GETOPT_SRC));
        assert!(out.contains("caught option requires an argument -- 's'"), "{}", out);
    }

    #[test]
    fn release_std_args_getopt() {
        let (out, _, code) = compile_release_and_run("getopt", GETOPT_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(GETOPT_SRC));
        assert!(out.contains("caught option requires an argument -- 's'"), "{}", out);
    }

    /// `gz_open("/dev/stdin")` reads gzip and plain text from a file and
    /// from a pipe (zlib reads the descriptor from its start: a pipe's
    /// magic number cannot be read back, and /dev/stdin reopened shares
    /// the offset on macOS).
    #[cfg(unix)]
    const GZ_STDIN_SRC: &str = r#""""gz_open on a pipe."""

from std.gzip import gz_open

def main() throws IoError:
    """Count the lines of stdin.

    throws IoError: never.
    """
    var n = 0
    var last = ""
    with var f = gz_open("/dev/stdin", "r"):
        for line in f:
            n += 1
            last = line
    print(n, last)
"#;

    // (`/dev/stdin` is a file of POSIX systems)
    #[cfg(unix)]
    #[test]
    fn gz_open_reads_a_pipe() {
        let dir = std::env::temp_dir();
        let exe = dir.join(format!("pat_codegen_test_{}_gzpipe", std::process::id()));
        compile(GZ_STDIN_SRC, &exe).expect("compile failed");
        let text = "héllo\nsecond\nthird line\n";
        let plain = dir.join(format!("pat_gzpipe_{}.txt", std::process::id()));
        std::fs::write(&plain, text).unwrap();
        let gz = std::process::Command::new("gzip").arg("-c").arg(&plain).output().expect("gzip");
        // a file on stdin (seekable): gzip and plain
        let gzfile = dir.join(format!("pat_gzpipe_{}.txt.gz", std::process::id()));
        std::fs::write(&gzfile, &gz.stdout).unwrap();
        for f in [&gzfile, &plain] {
            let out = std::process::Command::new(&exe).stdin(std::fs::File::open(f).unwrap()).output().expect("run");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "3 third line\n", "{}", f.display());
        }
        let _ = std::fs::remove_file(&gzfile);
        // a pipe: gzip and plain
        for input in [gz.stdout.clone(), text.as_bytes().to_vec()] {
            use std::io::Write;
            let mut child = std::process::Command::new(&exe)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("run");
            child.stdin.take().unwrap().write_all(&input).unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "3 third line\n");
        }
        let _ = std::fs::remove_file(&exe);
        let _ = std::fs::remove_file(&plain);
    }

    /// An enum whose payloads are Clone is Clone: `.clone()` deep-copies
    /// a recursive enum alike in every mode; a class field's literal
    /// default is in `type_desc`; an unannotated function without a
    /// value-returning `return` returns none (its type has no variable
    /// left: a generic instance over it is made).
    const ENUM_CLONE_SRC: &str = r#""""Enum clone, field defaults, none results."""

enum Tree:
    """A tree.

    Leaf: a number.
    Node: children.
    """
    Leaf(int)
    Node(list[Tree])

class Opts:
    """Options.

    n: a count.
    name: a name.
    tags: tags.
    ratio: a ratio.
    pick: a tree.
    """
    n: int = -3
    name: str = "a\"b"
    tags: list[str] = []
    ratio: float = 0.5
    pick: Option[Tree] = None

def total(t: Tree) -> int:
    """The sum of the leaves.

    t: the tree.
    returns: the sum.
    """
    match t:
        case Leaf(v):
            return v
        case Node(cs):
            var s = 0
            for c in cs:
                s += total(c)
            return s

def noop(o: Opts):
    """Nothing to return.

    o: options.
    """
    print(o.n)

def desc[H](f: H) -> str:
    """A function's description.

    f: the function.
    returns: it.
    """
    return type_desc(f)

def main():
    """Run."""
    var t = Node([Leaf(1), Node([Leaf(2), Leaf(3)])])
    var u = t.clone()
    print(total(u), total(t))
    print(desc(noop))
"#;

    #[test]
    fn enum_clone_defaults_and_none_results() {
        let expected = "6 6\nfn(Opts) -> none\nclass Opts: n: int = -3, name: str = \"a\\\"b\", tags: list[str] = [], ratio: float = 0.5, pick: Option[Tree] = null\nenum Tree: Leaf(int), Node(list[Tree])\n";
        assert_eq!(mir_output(ENUM_CLONE_SRC), expected);
        let (out, err, code) = compile_and_run("enumclone", ENUM_CLONE_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// Nested functions in BOTH backends: the MIR lifting moves a
    /// nested `def` to a top-level `__nested_N` function (params =
    /// captured enclosing variables + the function's params) and binds
    /// the name to a closure (ClosureNew). Covers captures, multiple
    /// captures, returning a closure, and a nested function with
    /// `throws` caught by an enclosing try.
    const NESTED_SRC: &str = r#""""Nested functions."""

def make_adder(n: int):
    """Make an adder (returns a closure)."""
    def add(x: int) -> int:
        """Add."""
        return x + n
    return add

def outer(a: int, b: int) -> int:
    """Outer."""
    def combine(x: int) -> int:
        """Combine."""
        return x + a + b
    return combine(1)

def main() throws ValueError:
    """Run."""
    print(outer(10, 20))
    var add5 = make_adder(5)
    print(add5(10))
    print(add5(100))
    def risky(x: int) -> int throws ValueError:
        """Risky nested."""
        if x < 0:
            raise ValueError("neg")
        return x
    print(risky(5))
    try:
        print(risky(-1))
    except ValueError:
        print("caught")
"#;

    #[test]
    fn cranelift_nested_functions() {
        let (out, _, code) = compile_and_run("nested", NESTED_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(NESTED_SRC));
        assert_eq!(out, "31\n15\n105\n5\ncaught\n");
    }

    #[test]
    fn release_nested_functions() {
        let (out, _, code) = compile_release_and_run("nested", NESTED_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(NESTED_SRC));
        assert_eq!(out, "31\n15\n105\n5\ncaught\n");
    }

    /// The conditional expression `body if test else orelse` in BOTH
    /// backends (Cranelift carries the result as a block param, LLVM
    /// merges it with a phi node), plus File iteration (`for line in
    /// f` — the runtime reads the file's lines once, like the
    /// interpreter).
    const COND_SRC: &str = r#""""Conditional expressions + File iteration."""

def main() throws IoError:
    """Run."""
    var total = 6
    var maybe = 1 if total > 0 else 0
    print(maybe)
    var other = 1 if total < 0 else 0
    print(other)
    with var f = open("/tmp/pat_cond_data.txt", "w"):
        f.write("line one\nline two\n")
    with var g = open("/tmp/pat_cond_data.txt", "r"):
        for line in g:
            print(line)
"#;

    #[test]
    fn cranelift_cond_and_file_iteration() {
        let (out, _, code) = compile_and_run("cond", &in_temp(COND_SRC));
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(&in_temp(COND_SRC)));
        assert_eq!(out, "1\n0\nline one\nline two\n");
    }

    #[test]
    fn release_cond_and_file_iteration() {
        let (out, _, code) = compile_release_and_run("cond", &in_temp(COND_SRC));
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(&in_temp(COND_SRC)));
        assert_eq!(out, "1\n0\nline one\nline two\n");
    }

    /// Catchable method raises in BOTH backends: a throwing method is
    /// Result-returning (its `raise` becomes `return Err`); the
    /// trampoline uniformly returns a Result (non-throwing methods are
    /// wrapped in Ok, throwing ones forward their Result) and the call
    /// site unwraps-or-propagates — so a throwing method's raise is
    /// catchable by an enclosing try (matching the interpreter).
    const CATCHABLE_METHOD_SRC: &str = r#""""Catchable method raises."""

class Box:
    """A box."""
    n: int

    def get(self) -> int throws ValueError:
        """Get."""
        if self.n < 0:
            raise ValueError("neg")
        return self.n

    def plain(self) -> int:
        """Plain (non-throwing)."""
        return self.n * 2

def main() throws ValueError:
    """Run."""
    var b = Box(-5)
    try:
        print(b.get())
    except ValueError as e:
        print("caught:", e.message())
    var c = Box(5)
    print(c.get())
    print(c.plain())
"#;

    #[test]
    fn cranelift_catchable_method_raises() {
        let (out, _, code) = compile_and_run("catchm", CATCHABLE_METHOD_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CATCHABLE_METHOD_SRC));
        assert_eq!(out, "caught: neg\n5\n10\n");
    }

    #[test]
    fn release_catchable_method_raises() {
        let (out, _, code) = compile_release_and_run("catchm", CATCHABLE_METHOD_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(CATCHABLE_METHOD_SRC));
        assert_eq!(out, "caught: neg\n5\n10\n");
    }

    /// Fallible operators in BOTH backends: an operator impl may
    /// declare `throws` the trait signature lacks (the impl's throws set
    /// is checked at each operator call site). The impl is always
    /// Result-returning (its `raise` becomes `return Err`); the binop
    /// and comparison call sites unwrap-or-propagate uniformly — a
    /// builtin operand's raw result passes through (pat_unwrap_or_pass),
    /// a Result Ok yields its payload, an Err propagates through the
    /// declared channel (catchable by an enclosing try, matching the
    /// interpreter).
    const FALLIBLE_OPERATOR_SRC: &str = r#""""Fallible operators: throws on operator impls."""

class Vec:
    """A 2D vector."""
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec, other: Vec) -> Vec throws ValueError:
        """Add two vectors; raises on the zero vector."""
        if other.x == 0.0 and other.y == 0.0:
            raise ValueError("cannot add the zero vector")
        return Vec(self.x + other.x, self.y + other.y)

    @trait(Ord)
    operator <(self: Vec, other: Vec) -> bool throws ValueError:
        """Order by x; raises on the zero vector."""
        if other.x == 0.0 and other.y == 0.0:
            raise ValueError("cannot compare with the zero vector")
        return self.x < other.x

def main() throws ValueError:
    """Fallible operators in action."""
    var a = Vec(1.0, 2.0)
    var b = Vec(3.0, 4.0)
    print(a + b)
    a += b
    print(a)
    print(a < b)
    try:
        var z = Vec(0.0, 0.0)
        print(a + z)
    except ValueError as e:
        print("caught:", e.message())
    try:
        var z = Vec(0.0, 0.0)
        print(a < z)
    except ValueError as e:
        print("caught:", e.message())
"#;

    #[test]
    fn cranelift_fallible_operators() {
        let (out, _, code) = compile_and_run("falop", FALLIBLE_OPERATOR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FALLIBLE_OPERATOR_SRC));
        assert_eq!(
            out,
            "Vec(x = 4.0, y = 6.0)\nVec(x = 4.0, y = 6.0)\nfalse\ncaught: cannot add the zero vector\ncaught: cannot compare with the zero vector\n"
        );
    }

    #[test]
    fn release_fallible_operators() {
        let (out, _, code) = compile_release_and_run("falop", FALLIBLE_OPERATOR_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(FALLIBLE_OPERATOR_SRC));
        assert_eq!(
            out,
            "Vec(x = 4.0, y = 6.0)\nVec(x = 4.0, y = 6.0)\nfalse\ncaught: cannot add the zero vector\ncaught: cannot compare with the zero vector\n"
        );
    }

    /// An uncaught fallible-operator raise escapes to the boundary
    /// (`error: ValueError: ...`, exit 1) in BOTH backends, matching
    /// the interpreter.
    const FALLIBLE_OPERATOR_ESCAPE_SRC: &str = r#""""Uncaught fallible operator: the error escapes to the boundary."""

class Vec:
    """A 2D vector."""
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec, other: Vec) -> Vec throws ValueError:
        """Add; raises on the zero vector."""
        if other.x == 0.0 and other.y == 0.0:
            raise ValueError("cannot add the zero vector")
        return Vec(self.x + other.x, self.y + other.y)

def main() throws ValueError:
    """Let it escape."""
    var a = Vec(1.0, 2.0)
    var z = Vec(0.0, 0.0)
    print(a + z)
"#;

    #[test]
    fn cranelift_fallible_operator_escapes() {
        let (out, err, code) = compile_and_run("falope", FALLIBLE_OPERATOR_ESCAPE_SRC);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(FALLIBLE_OPERATOR_ESCAPE_SRC) {
            Ok(()) => panic!("interp should have failed"),
            Err(sig) => assert_eq!(err, format!("error: {}\n", interp.signal_message(&sig))),
        }
        assert_eq!(err, "error: ValueError: cannot add the zero vector\n");
    }

    #[test]
    fn release_fallible_operator_escapes() {
        let (out, err, code) = compile_release_and_run("falope", FALLIBLE_OPERATOR_ESCAPE_SRC);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(FALLIBLE_OPERATOR_ESCAPE_SRC) {
            Ok(()) => panic!("interp should have failed"),
            Err(sig) => assert_eq!(err, format!("error: {}\n", interp.signal_message(&sig))),
        }
        assert_eq!(err, "error: ValueError: cannot add the zero vector\n");
    }

    /// matrix.pat (the fallible-operator flagship, now printing its
    /// matrices as grids through Display) compiles in BOTH backends,
    /// byte-identical to the interpreter.
    #[test]
    fn cranelift_matrix_fallible_operators() {
        let src = include_str!("../../examples/matrix.pat");
        let (out, _, code) = compile_and_run("matrix", src);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(src));
        assert_eq!(
            out,
            "Sum of matrices:\n6.0 8.0\n10.0 12.0\nProduct of matrices:\n19.0 22.0\n43.0 50.0\nEqual: false\ncaught: Matrices must have the same dimensions to add.\n"
        );
    }

    #[test]
    fn release_matrix_fallible_operators() {
        let src = include_str!("../../examples/matrix.pat");
        let (out, _, code) = compile_release_and_run("matrix", src);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(src));
        assert_eq!(
            out,
            "Sum of matrices:\n6.0 8.0\n10.0 12.0\nProduct of matrices:\n19.0 22.0\n43.0 50.0\nEqual: false\ncaught: Matrices must have the same dimensions to add.\n"
        );
    }

    /// Method-name collisions in BOTH backends: ALL method calls go
    /// through the runtime table (pat_call_method), which dispatches on
    /// the receiver's type — user methods first (keyed by type name),
    /// then the builtin collection/str/Option/Result methods (keyed by
    /// tag). A user method whose name collides with a builtin method
    /// name (add, set, len, ...) is no longer misrouted to the builtin
    /// (the increment-10 first-slice limitation). Also covers the
    /// Option-returning builtins list.get/list.pop/dict.get (new
    /// runtime helpers, previously unsupported in the backends).
    const METHOD_COLLISION_SRC: &str = r#""""Method-name collisions."""

class Bag:
    """A bag whose methods collide with builtin method names."""
    items: list[int]

    def add(self: Bag, x: int) -> int:
        """A user `add` (not set.add)."""
        return x + 1

    def set(self: Bag, x: int) -> int:
        """A user `set` (not dict.set)."""
        return x + 2

    def len(self: Bag) -> int:
        """A user `len`."""
        return 99

    def contains(self: Bag, x: int) -> bool:
        """A user `contains`."""
        return x > 0

    def append(self: Bag, x: int) -> int:
        """A user `append`."""
        return x + 3

    def clone(self: Bag) -> int:
        """A user `clone`."""
        return 7

    def keys(self: Bag) -> int:
        """A user `keys`."""
        return 8

    def values(self: Bag) -> int:
        """A user `values`."""
        return 9

    def split(self: Bag, sep: str) -> int:
        """A user `split`."""
        return 10

    def trim(self: Bag) -> int:
        """A user `trim`."""
        return 11

    def unwrap(self: Bag) -> int:
        """A user `unwrap`."""
        return 12

    def is_some(self: Bag) -> int:
        """A user `is_some`."""
        return 13

    def get(self: Bag, i: int) -> int:
        """A user `get`."""
        return self.items[i]

def main():
    """Collisions dispatch to the user methods; builtins still work."""
    var bag = Bag([5, 6])
    print(bag.add(1))
    print(bag.set(1))
    print(bag.len())
    print(bag.contains(3))
    print(bag.append(1))
    print(bag.clone())
    print(bag.keys())
    print(bag.values())
    print(bag.split(","))
    print(bag.trim())
    print(bag.unwrap())
    print(bag.is_some())
    print(bag.get(1))
    var xs = [1, 2, 3]
    xs.append(4)
    print(xs)
    print(xs.len())
    print(xs.contains(2))
    print(xs.clone())
    print(xs.get(1))
    print(xs.get(9))
    print(xs.pop())
    print(xs)
    var d = {"one": 1}
    d.set("two", 2)
    print(d)
    print(d.keys())
    print(d.values())
    print(d.get("one"))
    print(d.get("nope"))
    print(d.len())
    var s = {1, 2}
    s.add(3)
    s.add(2)
    print(s)
    print(s.len())
    print(s.contains(3))
    var t = "  hi  "
    print(t.trim())
    print(t.split(" "))
    print(t.contains("hi"))
    print(t.starts_with("  "))
    print(t.ends_with("  "))
    print(t.slice(2, 5))
    print(t.len())
    var opt = Some(42)
    print(opt.is_some())
    print(opt.is_none())
    print(opt.unwrap())
    print(opt.unwrap_or(0))
    print(opt.expect("m"))
    var none_opt = None
    print(none_opt.is_none())
    print(none_opt.unwrap_or(7))
    var r = Ok(5)
    print(r.is_ok())
    print(r.is_err())
    print(r.unwrap())
"#;

    #[test]
    fn cranelift_method_name_collisions() {
        let (out, _, code) = compile_and_run("collide", METHOD_COLLISION_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(METHOD_COLLISION_SRC));
        assert_eq!(
            out,
            "2\n3\n99\ntrue\n4\n7\n8\n9\n10\n11\n12\n13\n6\n[1, 2, 3, 4]\n4\ntrue\n[1, 2, 3, 4]\nSome(2)\nNone\nSome(4)\n[1, 2, 3]\n{one: 1, two: 2}\n[one, two]\n[1, 2]\nSome(1)\nNone\n2\n{1, 2, 3}\n3\ntrue\nhi\n[, , hi, , ]\ntrue\ntrue\ntrue\nhi \n6\ntrue\nfalse\n42\n42\n42\ntrue\n7\ntrue\nfalse\n5\n"
        );
    }

    #[test]
    fn release_method_name_collisions() {
        let (out, _, code) = compile_release_and_run("collide", METHOD_COLLISION_SRC);
        assert_eq!(code, 0);
        assert_eq!(out, interp_output(METHOD_COLLISION_SRC));
        assert_eq!(
            out,
            "2\n3\n99\ntrue\n4\n7\n8\n9\n10\n11\n12\n13\n6\n[1, 2, 3, 4]\n4\ntrue\n[1, 2, 3, 4]\nSome(2)\nNone\nSome(4)\n[1, 2, 3]\n{one: 1, two: 2}\n[one, two]\n[1, 2]\nSome(1)\nNone\n2\n{1, 2, 3}\n3\ntrue\nhi\n[, , hi, , ]\ntrue\ntrue\ntrue\nhi \n6\ntrue\nfalse\n42\n42\n42\ntrue\n7\ntrue\nfalse\n5\n"
        );
    }

    /// An escaping user-class error formats as `TypeName: message` via
    /// the Error trait's `message` method (pat_raise_obj unwraps the
    /// trampoline's Result) — matching the interpreter, in BOTH
    /// backends.
    const RAISE_CLASS_MESSAGE_SRC: &str = r#""""Escaping user-class error."""

class MyErr:
    """My error."""
    msg: str

    @trait(Error)
    def message(self) -> str:
        """The message."""
        return self.msg

def f() -> int throws MyErr:
    """Raise."""
    raise MyErr("boom")

def main() throws MyErr:
    """Escape."""
    f()
"#;

    #[test]
    fn cranelift_raise_class_message() {
        let (out, err, code) = compile_and_run("raisecls", RAISE_CLASS_MESSAGE_SRC);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(RAISE_CLASS_MESSAGE_SRC) {
            Ok(()) => panic!("interp should have failed"),
            Err(sig) => assert_eq!(err, format!("error: {}\n", interp.signal_message(&sig))),
        }
        assert_eq!(err, "error: MyErr: boom\n");
    }

    #[test]
    fn release_raise_class_message() {
        let (out, err, code) = compile_release_and_run("raisecls", RAISE_CLASS_MESSAGE_SRC);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        let mut interp = crate::interp::Interp::new();
        match interp.run_source(RAISE_CLASS_MESSAGE_SRC) {
            Ok(()) => panic!("interp should have failed"),
            Err(sig) => assert_eq!(err, format!("error: {}\n", interp.signal_message(&sig))),
        }
        assert_eq!(err, "error: MyErr: boom\n");
    }

    /// The thread pool: spawn of any expression (a call, a lifted
    /// expression over captured variables, a closure call,
    /// spawn_blocking), join, and the detached-failure report at
    /// program end (a declared error, a panic, a spawn_blocking error).
    const SPAWN_POOL_SRC: &str = "\"\"\"Pool.\"\"\"

def boom(n: int) -> int throws ValueError:
    \"\"\"Raise when negative.\"\"\"
    if n < 0:
        raise ValueError(\"negative\")
    return n * 2

def div(a: int, b: int) -> int:
    \"\"\"Integer division (b == 0 panics).\"\"\"
    return a / b

def main():
    \"\"\"Spawn, join some, detach others.\"\"\"
    var ok = spawn boom(1)
    var bad = spawn boom(-1)
    var crash = spawn div(1, 0)
    var fine = spawn div(4, 2)
    var xs = [1, 2, 3]
    var k = 10
    var lifted = spawn (xs.len() + k)
    var lam = lambda x: x * k
    var viaclosure = spawn lam(3)
    var blocking = spawn_blocking(boom(-2))
    print(ok.join())
    print(lifted.join())
    print(viaclosure.join())
    print(fine.join())
    bad.detach()
    crash.detach()
    blocking.detach()
    print(par_map(xs, lambda x: x * x))
    print(\"done\")
";

    const SPAWN_POOL_OUT: &str = "2\n13\n30\n2\n[1, 4, 9]\ndone\n";
    const SPAWN_POOL_ERR: &str = "detached task failed: ValueError: negative\ndetached task failed: panic: RuntimeError: division by zero\ndetached task failed: ValueError: negative\n";

    #[test]
    fn cranelift_spawn_pool() {
        let (out, err, code) = compile_and_run("spawnpool", SPAWN_POOL_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, SPAWN_POOL_OUT);
        assert_eq!(err, SPAWN_POOL_ERR);
    }

    #[test]
    fn release_spawn_pool() {
        let (out, err, code) = compile_release_and_run("spawnpool", SPAWN_POOL_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, SPAWN_POOL_OUT);
        assert_eq!(err, SPAWN_POOL_ERR);
    }

    /// A panic in spawned work is captured in the task and re-raised at
    /// join, on the joining thread (reported at the boundary, exit 1).
    #[test]
    fn cranelift_spawn_panic_at_join() {
        let src = "\"\"\"Panic.\"\"\"\n\ndef div(a: int, b: int) -> int:\n    \"\"\"Div.\"\"\"\n    return a / b\n\ndef main():\n    \"\"\"Join a panicking task.\"\"\"\n    var t = spawn div(7, 0)\n    print(\"spawned\")\n    print(t.join())\n";
        let (out, err, code) = compile_and_run("spawnpanic", src);
        assert_eq!(code, 1);
        assert_eq!(out, "spawned\n");
        assert_eq!(err, "panic: RuntimeError: division by zero\n");
    }

    /// Scope-end drops in BOTH backends, on every exit path: block end,
    /// return from nested scopes, raise/propagation, break/continue, an
    /// owned param, `del`, `with`; a moved-out local is not dropped.
    const DROPS_SRC: &str = "\"\"\"Drop order on every exit path.\"\"\"\n\nclass Res:\n    name: str\n\n    def drop(own self):\n        \"\"\"Announce the drop.\"\"\"\n        print(\"drop\", self.name)\n\ndef make(n: str) -> Res:\n    \"\"\"Construct (the local moves out: not dropped here).\"\"\"\n    var r = Res(n)\n    return r\n\ndef early(flag: bool) -> int:\n    \"\"\"Return from inside nested scopes.\"\"\"\n    var a = Res(\"a\")\n    if flag:\n        var b = Res(\"b\")\n        return 1\n    var c = Res(\"c\")\n    return 2\n\ndef raiser(n: int) -> int throws ValueError:\n    \"\"\"A raise unwinds the scopes.\"\"\"\n    var x = Res(\"x\")\n    if n < 0:\n        var y = Res(\"y\")\n        raise ValueError(\"neg\")\n    return n\n\ndef loops():\n    \"\"\"break/continue drop the iteration's bindings.\"\"\"\n    for i in range(3):\n        var it = Res(\"it\" + str(i))\n        if i == 0:\n            continue\n        if i == 2:\n            break\n        print(\"body\", i)\n    var k = 0\n    while k < 2:\n        var w = Res(\"w\" + str(k))\n        k += 1\n\ndef takes(r: own Res):\n    \"\"\"An owned param is dropped at the end.\"\"\"\n    print(\"got\", r.name)\n\ndef main() throws ValueError, IoError:\n    \"\"\"Run every path.\"\"\"\n    var m = make(\"m\")\n    print(early(true), early(false))\n    try:\n        raiser(-1)\n    except ValueError as e:\n        print(\"caught\", e.message())\n    print(raiser(5))\n    loops()\n    takes(move m)\n    var d = Res(\"d\")\n    del d\n    var kept = Res(\"kept\")\n    with var f = open(\"drops_tmp.txt\", \"w\"):\n        f.write(\"x\")?\n        var inner = Res(\"inner\")\n    print(exists(\"drops_tmp.txt\"))\n    remove(\"drops_tmp.txt\")?\n    print(\"end\")\n";

    const DROPS_OUT: &str = "drop b\ndrop a\ndrop c\ndrop a\n1 2\ndrop y\ndrop x\ncaught neg\ndrop x\n5\ndrop it0\nbody 1\ndrop it1\ndrop it2\ndrop w0\ndrop w1\ngot m\ndrop m\ndrop d\ndrop inner\ntrue\nend\ndrop kept\n";

    #[test]
    fn cranelift_drops_every_exit_path() {
        // the MIR interpreter agrees (a returned local is moved out, not
        // dropped at the return)
        assert_eq!(mir_output(DROPS_SRC), DROPS_OUT);
        let (out, err, code) = compile_and_run("drops", DROPS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, DROPS_OUT);
    }

    #[test]
    fn release_drops_every_exit_path() {
        let (out, err, code) = compile_release_and_run("drops", DROPS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, DROPS_OUT);
    }

    /// std.sync in BOTH backends: examples/sync.pat — an Arc(Mutex(list))
    /// shared across pool tasks, guards that deref (len, iteration,
    /// indexing, display, fields), get/set on a plain value, RwLock
    /// read/write guards, Rc.
    const SYNC_OUT: &str = "64\n8 8\n140 1\n[0, 1, 4, 9, 16, 25, 36, 49]\n5\nMutex(5)\n0 page\n3 home 3\n3 3 [1, 2, 3]\n";

    #[test]
    fn cranelift_std_sync() {
        let src = include_str!("../../examples/sync.pat");
        let (out, err, code) = compile_and_run("sync", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, SYNC_OUT);
    }

    #[test]
    fn release_std_sync() {
        let src = include_str!("../../examples/sync.pat");
        let (out, err, code) = compile_release_and_run("sync", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, SYNC_OUT);
    }

    /// The C FFI in BOTH backends: examples/ffi.pat — extern "C" calls
    /// (libc, libm), raw pointers (malloc / free / null / is_null, an
    /// `own ptr` released by free), and exported functions called from
    /// pat itself.
    const FFI_OUT: &str = "5 7 1.5\nfalse true true\nfalse\n42 6.0\n";

    #[test]
    fn cranelift_ffi() {
        let src = include_str!("../../examples/ffi.pat");
        let (out, err, code) = compile_and_run("ffi", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, FFI_OUT);
    }

    #[test]
    fn release_ffi() {
        let src = include_str!("../../examples/ffi.pat");
        let (out, err, code) = compile_release_and_run("ffi", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, FFI_OUT);
    }

    /// The MIR interpreter's output for a program (the `pat run` path).
    fn mir_output(src: &str) -> String {
        let tokens = crate::lexer::lex(src).expect("lex");
        let module = crate::parser::parse(tokens).expect("parse");
        let hir = crate::hir::lower(&module).expect("hir");
        crate::check::check(&hir).expect("check");
        let mir = crate::mir::lower(&hir).expect("mir");
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("mir interp failed: {}", interp.signal_message(&sig));
        }
        interp.output()
    }

    /// Memory (spec/ownership.md §11): a value is dropped when its last
    /// holder lets go — a binding to a list element is a borrow (no
    /// drop at its scope end), a container drops its contents, a borrow
    /// `r = q` of the same scope does not delay `q`'s drop, a value
    /// moved into a container outlives its binding.
    const CONTAINER_DROPS_SRC: &str = "\"\"\"Drops with holders.\"\"\"\n\nclass P:\n    \"\"\"Announces its drop.\n\n    x: the label.\n    \"\"\"\n    x: int\n\n    def drop(own self):\n        \"\"\"Announce.\"\"\"\n        print(\"drop\", self.x)\n\ndef fill() -> list[P]:\n    \"\"\"A list whose elements outlive the building scope.\n\n    returns: the list.\n    \"\"\"\n    var out: list[P] = []\n    var p = P(7)\n    out.append(p)\n    print(\"filled\")\n    return out\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs: list[P] = [P(1), P(2)]\n    var e = xs[0]\n    print(e.x)\n    var f = e\n    print(f.x)\n    var q = P(9)\n    var r = q\n    print(r.x)\n    var ys = fill()\n    print(len(ys))\n    var d: dict[str, P] = {}\n    d[\"k\"] = P(3)\n    del d\n    print(\"end\")\n";
    const CONTAINER_DROPS_OUT: &str = "1\n1\n9\nfilled\n1\ndrop 3\nend\ndrop 7\ndrop 9\ndrop 1\ndrop 2\n";

    #[test]
    fn drops_follow_the_last_holder_in_every_mode() {
        assert_eq!(mir_output(CONTAINER_DROPS_SRC), CONTAINER_DROPS_OUT);
        let (out, err, code) = compile_and_run("holders", CONTAINER_DROPS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, CONTAINER_DROPS_OUT);
        let (out, err, code) = compile_release_and_run("holders", CONTAINER_DROPS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, CONTAINER_DROPS_OUT);
    }

    /// An allocation loop (lists, strings, a class, a dict, an Option)
    /// whose every value is reclaimed: the resident size at ten times
    /// the iterations is the same.
    const ALLOC_LOOP_SRC: &str = "\"\"\"Allocate and let go.\"\"\"\n\nfrom std.args import argv\n\nclass Node:\n    \"\"\"A small object.\n\n    name: the label.\n    items: the payload.\n    \"\"\"\n    name: str\n    items: list[int]\n\ndef work(i: int) -> int:\n    \"\"\"One iteration.\n\n    i: the iteration.\n    returns: a checksum.\n    \"\"\"\n    var xs: list[int] = []\n    for k in range(20):\n        xs.append(k * i)\n    var n = Node(\"node-\" + str(i), xs)\n    var d: dict[str, int] = {}\n    d[\"a\"] = i\n    d[\"b\"] = len(n.items)\n    var words = (\"alpha beta gamma \" + n.name).split(\" \")\n    var total = 0\n    for w in words:\n        total += len(w)\n    var third = n.items.get(3).unwrap_or(0)\n    return total + d[\"a\"] + d[\"b\"] + third\n\ndef main():\n    \"\"\"Run N iterations (the first argument).\"\"\"\n    var n = int(argv()[0])\n    var acc = 0\n    var i = 0\n    while i < n:\n        acc += work(i) % 7\n        i += 1\n    print(acc)\n";

    /// The maximum resident size of a run, in bytes (macOS `time -l` /
    /// GNU `time -v`); None when neither is available.
    fn max_rss(exe: &std::path::Path, arg: &str) -> Option<u64> {
        let output = std::process::Command::new("/usr/bin/time").args(["-l", &exe.to_string_lossy(), arg]).output().ok()?;
        let err = String::from_utf8_lossy(&output.stderr);
        for line in err.lines() {
            let l = line.trim();
            if l.ends_with("maximum resident set size") {
                return l.split_whitespace().next()?.parse().ok();
            }
            if l.starts_with("Maximum resident set size (kbytes):") {
                return l.rsplit(':').next()?.trim().parse::<u64>().ok().map(|k| k * 1024);
            }
        }
        None
    }

    #[test]
    fn allocation_loop_keeps_a_flat_resident_size() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_rss{}", std::process::id(), release as u8));
            if release {
                compile_release(ALLOC_LOOP_SRC, &out).expect("compile failed");
            } else {
                compile(ALLOC_LOOP_SRC, &out).expect("compile failed");
            }
            let small = max_rss(&out, "5000");
            let large = max_rss(&out, "50000");
            let _ = std::fs::remove_file(&out);
            let (Some(small), Some(large)) = (small, large) else {
                eprintln!("no resident-size measurement available: skipped");
                return;
            };
            assert!(
                large < small + small / 2 + 1_000_000,
                "resident size grows with the iterations (release={}): {} bytes at 5000, {} at 50000",
                release,
                small,
                large
            );
        }
    }

    /// Unboxed scalars: an integer loop allocates no int boxes (the one
    /// box is the printed result), and the naive fib(32) runs in well
    /// under a second in both backends (2.6 s when every int was a box).
    const INT_LOOP_SRC: &str = "\"\"\"Integers in registers.\"\"\"\n\ndef fib(n: int) -> int:\n    \"\"\"Naive Fibonacci.\n\n    n: the index.\n    returns: fib(n).\n    \"\"\"\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n\ndef main():\n    \"\"\"Loop, then recurse.\"\"\"\n    var total = 0\n    for i in range(2000000):\n        total += i * i % 7\n    var x = 2.5\n    var k = 0\n    while k < 1000000:\n        x = x * 1.0001 - 0.1\n        k += 1\n    print(total, x > 0.0, fib(32))\n";

    fn run_with_memstats(exe: &std::path::Path) -> (String, String, std::time::Duration) {
        let start = std::time::Instant::now();
        let output = std::process::Command::new(exe).env("PAT_MEMSTATS", "1").output().expect("cannot run compiled binary");
        let elapsed = start.elapsed();
        (String::from_utf8_lossy(&output.stdout).to_string(), String::from_utf8_lossy(&output.stderr).to_string(), elapsed)
    }

    #[test]
    fn scalars_stay_unboxed_in_both_backends() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_unboxed{}", std::process::id(), release as u8));
            if release {
                compile_release(INT_LOOP_SRC, &out).expect("compile failed");
            } else {
                compile(INT_LOOP_SRC, &out).expect("compile failed");
            }
            // a first run untimed: the system's check of a new executable
            // (0.3 s on macOS, more under load) is not the program's time
            let _ = std::process::Command::new(&out).output();
            let (stdout, stderr, elapsed) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, "3999997 false 2178309\n", "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let ints: i64 = allocated
                .split_whitespace()
                .find_map(|w| w.strip_prefix("int=").and_then(|n| n.parse().ok()))
                .unwrap_or(0);
            let floats: i64 = allocated
                .split_whitespace()
                .find_map(|w| w.strip_prefix("float=").and_then(|n| n.parse().ok()))
                .unwrap_or(0);
            assert!(ints <= 2, "release={}: int boxes allocated: {}", release, allocated);
            assert!(floats == 0, "release={}: float boxes allocated: {}", release, allocated);
            assert!(elapsed.as_secs_f64() < 2.0, "release={}: {:?} for the loops and fib(32)", release, elapsed);
        }
    }

    /// The method-call protocol and field access without allocation:
    /// a user method on a receiver of known class is a direct typed
    /// call (no Result shell), a builtin method on a known list a direct
    /// runtime call (no shell, no `none` box — `none` and the bools are
    /// singletons), a scalar field lives raw in the instance (no box per
    /// store, an inline load per read). The loop below allocates only
    /// the instance, the list and the printed ints.
    const CALLS_SRC: &str = "\"\"\"Method calls and field reads in a loop.\"\"\"\n\nclass Acc:\n    \"\"\"An accumulator.\n\n    total: the running sum.\n    step: the increment.\n    \"\"\"\n    total: int\n    step: int\n\n    def add(var self, k: int) -> int:\n        \"\"\"Add k times the step.\n\n        k: the multiplier.\n        returns: the new total.\n        \"\"\"\n        self.total = self.total + k * self.step\n        return self.total\n\n    def bump(var self):\n        \"\"\"Add one step.\"\"\"\n        self.total = self.total + self.step\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = Acc(0, 3)\n    var xs: list[int] = []\n    for i in range(100000):\n        a.add(i)\n        a.bump()\n        xs.append(i)\n    var s = 0\n    for i in range(200000):\n        s = s + a.step + a.total % 7\n    print(a.total, s, len(xs), xs.get(5).unwrap_or(0), a)\n";

    #[test]
    fn method_calls_and_fields_do_not_allocate() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_calls{}", std::process::id(), release as u8));
            if release {
                compile_release(CALLS_SRC, &out).expect("compile failed");
            } else {
                compile(CALLS_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, mir_output(CALLS_SRC), "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let count = |kind: &str| -> i64 {
                allocated.split_whitespace().find_map(|w| w.strip_prefix(&format!("{}=", kind)).and_then(|n| n.parse().ok())).unwrap_or(0)
            };
            assert_eq!(count("none"), 0, "release={}: {}", release, allocated);
            assert_eq!(count("bool"), 0, "release={}: {}", release, allocated);
            // one Option from `get`
            assert!(count("enum") <= 1, "release={}: {}", release, allocated);
            // the ints appended to the list, the printed ones, the display
            assert!(count("int") <= 100_000 + 8, "release={}: {}", release, allocated);
            assert_eq!(count("class"), 1, "release={}: {}", release, allocated);
        }
    }

    /// A module constant bound to a literal is read as the literal: no
    /// runtime lookup of the global, in either backend.
    const CONSTS_SRC: &str = "\"\"\"Constants.\"\"\"\n\nNEG = -255\nSTEP = 3\nHALF = 0.5\nvar count = 0\n\ndef floor_at(x: int) -> int:\n    \"\"\"x, at least NEG.\n\n    x: a score.\n    returns: the floored score.\n    \"\"\"\n    return x if x > NEG else NEG\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s = 0\n    for i in range(1000):\n        s += floor_at(-i * STEP)\n    count += 1\n    print(s, HALF * 3.0, count)\n";

    #[test]
    fn literal_constants_are_immediates() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_consts{}", std::process::id(), release as u8));
            if release {
                compile_release(CONSTS_SRC, &out).expect("compile failed");
                let ir = std::fs::read_to_string(format!("{}.ll", out.display())).unwrap_or_default();
                let body = ir.split("define").find(|f| f.contains("floor_at$pat(")).unwrap_or("");
                assert!(!body.is_empty() && !body.contains("pat_g_NEG") && !body.contains("pat_global_get"), "{}", body);
            } else {
                compile(CONSTS_SRC, &out).expect("compile failed");
            }
            let (stdout, _, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, mir_output(CONSTS_SRC), "release={}", release);
        }
    }

    /// A loop of simd operations over a `ptr[simd]` is vector
    /// instructions in a release build: no simd box, no runtime call.
    const SIMD_LOOP_SRC: &str = "\"\"\"A vector loop.\"\"\"\n\ndef run(m: ptr[simd[uint8, 16]], n: int, rounds: int) -> int:\n    \"\"\"Saturating steps over n vectors.\n\n    m: the vectors.\n    n: their count.\n    rounds: the passes.\n    returns: a checksum.\n    \"\"\"\n    var gap: simd[uint8, 16] = simd(3)\n    var acc: simd[uint8, 16] = simd(0)\n    unsafe:\n        for r in range(rounds):\n            var h: simd[uint8, 16] = simd(255)\n            for i in range(n):\n                var v = m[i]\n                h = h.saturating_sub(gap).maximum(v)\n                acc = acc.maximum(h.shift_lanes(1))\n                m[i] = h\n    return int(acc.max())\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        var m: ptr[simd[uint8, 16]] = alloc(50)\n        var b: ptr[uint8] = ptr_at(m.addr())\n        for i in range(800):\n            b[i] = uint8((i * 37) % 251)\n        print(run(m, 50, 4))\n        m.free()\n";

    #[test]
    fn simd_loops_are_vector_instructions() {
        let dir = std::env::temp_dir();
        let out = dir.join(format!("pat_codegen_test_{}_simd", std::process::id()));
        compile_release(SIMD_LOOP_SRC, &out).expect("compile failed");
        let ir = std::fs::read_to_string(format!("{}.ll", out.display())).unwrap_or_default();
        let body = ir.split("define").find(|f| f.contains("@run$pat(")).unwrap_or("");
        assert!(body.contains("@llvm.usub.sat.v16i8") && body.contains("@llvm.umax.v16i8") && body.contains("shufflevector"), "{}", body);
        assert!(!body.contains("pat_simd") && !body.contains("pat_call_method"), "{}", body);
        let (stdout, _, _) = run_with_memstats(&out);
        let _ = std::fs::remove_file(&out);
        assert_eq!(stdout, mir_output(SIMD_LOOP_SRC));
    }

    /// A fixed-width number passes to and from a function as its bits:
    /// calls in a loop allocate no box of its kind (both backends).
    const FIXED_ARGS_SRC: &str = "\"\"\"Fixed-width arguments.\"\"\"\n\ndef mix(w: uint64, k: uint8) -> uint64:\n    \"\"\"A word mixed with a byte.\n\n    w: the word.\n    k: the byte.\n    returns: the mixed word.\n    \"\"\"\n    return (w ^ uint64(k)) & uint64(0xffff)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var w: uint64 = 7\n    for i in range(100000):\n        w = mix(w + uint64(i), uint8(i % 200))\n    print(w)\n";

    #[test]
    fn fixed_width_arguments_are_unboxed() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_fixed{}", std::process::id(), release as u8));
            if release {
                compile_release(FIXED_ARGS_SRC, &out).expect("compile failed");
            } else {
                compile(FIXED_ARGS_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, mir_output(FIXED_ARGS_SRC), "release={}", release);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let count = |kind: &str| -> i64 {
                allocated.split_whitespace().find_map(|w| w.strip_prefix(&format!("{}=", kind)).and_then(|n| n.parse().ok())).unwrap_or(0)
            };
            assert!(count("uint64") <= 4 && count("uint8") <= 4, "release={}: {}", release, allocated);
        }
    }

    /// A class's fixed-width fields live raw in their slots: reading,
    /// writing and `+=` in a loop box nothing (both backends).
    const FIXED_FIELDS_SRC: &str = "\"\"\"Fixed-width fields.\"\"\"\n\n@copy\nclass Gen:\n    \"\"\"A generator.\n\n    last: its state.\n    off: a byte.\n    \"\"\"\n    last: uint32\n    off: uint8\n\n    def step(var self) -> uint32:\n        \"\"\"One step.\n\n        returns: the state.\n        \"\"\"\n        self.last = self.last.wrapping_mul(uint32(1664525)).wrapping_add(uint32(1013904223))\n        self.off += 1\n        return self.last\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var g = Gen(uint32(7), uint8(0))\n    var acc: uint32 = 0\n    for i in range(100000):\n        acc = acc ^ g.step()\n        if g.off == uint8(255):\n            g.off = 0\n    print(acc, g.last, g.off)\n";

    #[test]
    fn fixed_width_fields_are_unboxed() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_ffields{}", std::process::id(), release as u8));
            if release {
                compile_release(FIXED_FIELDS_SRC, &out).expect("compile failed");
            } else {
                compile(FIXED_FIELDS_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, mir_output(FIXED_FIELDS_SRC), "release={}", release);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let count = |kind: &str| -> i64 {
                allocated.split_whitespace().find_map(|w| w.strip_prefix(&format!("{}=", kind)).and_then(|n| n.parse().ok())).unwrap_or(0)
            };
            assert!(count("uint32") <= 4 && count("uint8") <= 4, "release={}: {}", release, allocated);
        }
    }

    /// A box field of a variable passed to a function is borrowed in
    /// place: no retain and release of the field's box per call.
    const BORROWED_FIELD_SRC: &str = "\"\"\"Borrowed fields.\"\"\"\n\nclass Table:\n    \"\"\"A table.\n\n    rows: its rows.\n    \"\"\"\n    rows: list[int]\n\nclass Ctx:\n    \"\"\"A context.\n\n    table: the table.\n    \"\"\"\n    table: Table\n\ndef first(t: Table) -> int:\n    \"\"\"The first row.\n\n    t: the table.\n    returns: its first row.\n    \"\"\"\n    return t.rows[0]\n\ndef total(ctx: Ctx, n: int) -> int:\n    \"\"\"The first row n times.\n\n    ctx: the context.\n    n: the count.\n    returns: the sum.\n    \"\"\"\n    var s = 0\n    for i in range(n):\n        s += first(ctx.table)\n    return s\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var c = Ctx(Table([3, 4]))\n    print(total(c, 1000))\n";

    #[test]
    fn box_fields_passed_are_borrowed() {
        let dir = std::env::temp_dir();
        let out = dir.join(format!("pat_codegen_test_{}_bfield", std::process::id()));
        compile_release(BORROWED_FIELD_SRC, &out).expect("compile failed");
        let ir = std::fs::read_to_string(format!("{}.ll", out.display())).unwrap_or_default();
        let body = ir.split("define").find(|f| f.contains("@total$pat(")).unwrap_or("");
        assert!(!body.is_empty() && !body.contains("@pat_retain"), "{}", body);
        let (stdout, _, _) = run_with_memstats(&out);
        let _ = std::fs::remove_file(&out);
        assert_eq!(stdout, mir_output(BORROWED_FIELD_SRC));
    }

    /// A `@copy` class value is copied where it is stored (a binding,
    /// an element, a field, a return): a later assignment through one
    /// holder never shows through another (spec/ownership.md).
    const COPY_CLASS_SRC: &str = "\"\"\"Copy semantics of @copy classes.\"\"\"\n\n@copy\nclass P:\n    \"\"\"A point.\n\n    x: the abscissa.\n    \"\"\"\n    x: int\n\nclass Holder:\n    \"\"\"Holds a point.\n\n    p: the point.\n    \"\"\"\n    p: P\n\n    def get(self) -> P:\n        \"\"\"The point.\n\n        returns: a copy of it.\n        \"\"\"\n        return self.p\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = P(1)\n    var b = a\n    b.x = 2\n    var c = a\n    a.x = 3\n    var xs: list[P] = []\n    xs.append(a)\n    a.x = 4\n    var h = Holder(a)\n    a.x = 5\n    var g = h.get()\n    g.x = 6\n    var e = xs[0]\n    e.x = 7\n    print(a.x, b.x, c.x, xs[0].x, h.p.x, g.x, e.x)\n";

    #[test]
    fn copy_classes_never_assigned_are_shared() {
        let src = "\"\"\"Doc.\"\"\"\n\n@copy\nclass P:\n    \"\"\"A point.\n\n    x: the abscissa.\n    \"\"\"\n    x: int\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = P(1)\n    var b = a\n    var xs: list[P] = [a]\n    xs.append(b)\n    print(xs[1].x)\n";
        let clones = |src: &str| {
            let mut n = 0;
            let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
            crate::mir_expr::each_expr(&crate::mir::lower(&hir).unwrap(), &mut |e| {
                if matches!(&e.kind, crate::mir::MirExprKind::Attr { name, .. } if name == "clone") {
                    n += 1;
                }
            });
            n
        };
        assert_eq!(clones(src), 0);
        assert_eq!(clones(&src.replace("print(xs[1].x)", "b.x = 2")), 3);
    }

    #[test]
    fn copy_classes_are_copied_where_stored() {
        let want = "5 2 1 3 4 6 7\n";
        assert_eq!(mir_output(COPY_CLASS_SRC), want);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_copycls{}", std::process::id(), release as u8));
            if release {
                compile_release(COPY_CLASS_SRC, &out).expect("compile failed");
            } else {
                compile(COPY_CLASS_SRC, &out).expect("compile failed");
            }
            let (stdout, _, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, want, "release={}", release);
        }
    }

    /// A small `@copy` class by value (spec/types.md): a copy diverges
    /// from its original; `var self` and `var` parameters write in place
    /// — a local, a list's element, a boxed class's field, an augmented
    /// assignment through an element, a `try` body's capture; an
    /// assignment of `var self` replaces the caller's value.
    const COPY_VALUE_SRC: &str = r#""""Classes by value."""

@copy
class P:
    """A point.

    x: the abscissa.
    y: the ordinate.
    """
    x: int
    y: int

    def bump(var self):
        """Bump."""
        self.x += 1

    def reset(var self) -> int:
        """Replace self, the caller's value.

        returns: the new x.
        """
        self = P(0, 0)
        self.x = 5
        return self.x

class H:
    """A holder.

    p: a point.
    """
    p: P

def bumpv(p: var P):
    """Bump by ten.

    p: the point.
    """
    p.x = p.x + 10

def check(n: int) -> int throws ValueError:
    """Raise when big.

    n: the number.
    returns: n.
    throws ValueError: when n > 5.
    """
    if n > 5:
        raise ValueError("big")
    return n

def main():
    """Run."""
    var a = P(1, 2)
    bumpv(a)
    a.bump()
    var b = a
    b.y = 7
    var h = H(a)
    h.p.bump()
    bumpv(h.p)
    var xs = [a, b]
    xs[0].bump()
    bumpv(xs[1])
    xs[1].y += 100
    print(a, b, a == b, h.p, xs)
    print(b.reset(), b)
    try:
        a.bump()
        a.y = check(3)
        a.x = check(7)
    except ValueError as e:
        print("err", e)
    print(a)
"#;

    #[test]
    fn copy_classes_by_value_write_in_place() {
        let want = "P(x = 12, y = 2) P(x = 12, y = 7) false P(x = 23, y = 2) [P(x = 13, y = 2), P(x = 22, y = 107)]\n5 P(x = 5, y = 0)\nerr ValueError(\"big\")\nP(x = 13, y = 3)\n";
        assert_eq!(typed_interp_output(COPY_VALUE_SRC), want);
        let (out, _, code) = compile_and_run("copyvalue", COPY_VALUE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("copyvalue", COPY_VALUE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A `var` parameter of a class by value through a function value
    /// (the call goes through the runtime, the argument boxed): the
    /// callee's writes reach a local, a list element, a boxed class's
    /// field and the caller's own `var` parameter, in generic code too.
    const COPY_FN_VALUE_SRC: &str = r#""""var parameters of a value type through function values."""

@copy
class P:
    """A point.

    x: across.
    y: down.
    """

    x: int
    y: int

    def right(var self):
        """Move right."""
        self.x += 1

class H:
    """A holder.

    p: a point.
    f: a mover.
    """

    p: P
    f: fn(var P)

def bump(p: var P):
    """Move down.

    p: the point.
    """
    p.y += 1

def twice(p: var P, f: fn(var P)):
    """Apply twice, through the caller's var parameter.

    p: the point.
    f: the mover.
    """
    f(p)
    f(p)

def apply[T](x: var T, f: fn(var T)):
    """Generic apply.

    x: the value.
    f: the function.
    """
    f(x)

def main():
    """Run."""
    var p = P(0, 0)
    var f = bump
    f(p)
    var fs = [bump, bump]
    fs[1](p)
    var xs = [P(0, 0), P(10, 10)]
    fs[0](xs[1])
    f(xs[0])
    var h = H(P(5, 5), bump)
    f(h.p)
    var g = h.f
    g(h.p)
    g(p)
    twice(p, f)
    apply(p, f)
    apply(xs[0], bump)
    print(p, xs, h.p)
"#;

    #[test]
    fn copy_class_var_parameters_through_function_values() {
        let want = "P(x = 0, y = 6) [P(x = 0, y = 2), P(x = 10, y = 11)] P(x = 5, y = 7)\n";
        assert_eq!(typed_interp_output(COPY_FN_VALUE_SRC), want);
        let (out, _, code) = compile_and_run("copyfnvalue", COPY_FN_VALUE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("copyfnvalue", COPY_FN_VALUE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A `var` parameter of an enum type is the caller's place: `o.take()`
    /// in the callee leaves None there — a local, a list's element, a
    /// boxed class's field, the caller's own `var` parameter, directly or
    /// through a function value, an `Option` of a user enum or a
    /// `Result` too; each task dropped once.
    const VAR_ENUM_SRC: &str = r#""""var parameters of enum types."""

class Task:
    """A task.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print("drop", self.n)

enum Slot:
    """A slot.

    Full: a task and a count.
    Empty: nothing.
    """

    Full(Task, int)
    Empty

class Holder:
    """A holder.

    o: a slot.
    """

    o: Option[Task]

def take(o: var Option[Task]) -> Option[Task]:
    """Take the task.

    o: the slot.
    returns: what it held.
    """
    return o.take()

def take_on(o: var Option[Task]) -> Option[Task]:
    """Take through the caller's own var parameter.

    o: the slot.
    returns: what it held.
    """
    return take(o)

def number(r: Option[Task]) -> int:
    """A taken task's number.

    r: the task, or None.
    returns: its number, or -1.
    """
    match r:
        case Some(t):
            return t.n
        case None:
            return -1

def take_slot(o: var Option[Slot]) -> Option[Slot]:
    """Take a slot.

    o: the place.
    returns: what it held.
    """
    return o.take()

def take_res(o: var Option[Result[Task, str]]) -> Option[Result[Task, str]]:
    """Take a result.

    o: the place.
    returns: what it held.
    """
    return o.take()

def main():
    """Run."""
    var o: Option[Task] = Some(Task(1))
    var r1 = take(o)
    print(number(r1), o.is_some())
    var o2: Option[Task] = Some(Task(2))
    var f = take
    var r2 = f(o2)
    print(number(r2), o2.is_some())
    var xs: list[Option[Task]] = [Some(Task(3)), Some(Task(4))]
    var r3 = take(xs[0])
    print(number(r3), xs[0].is_some())
    var fs = [take]
    var r4 = fs[0](xs[1])
    print(number(r4), xs[1].is_some())
    var h = Holder(Some(Task(5)))
    var r5 = take(h.o)
    print(number(r5), h.o.is_some())
    var o3: Option[Task] = Some(Task(6))
    var r6 = take_on(o3)
    print(number(r6), o3.is_some())
    var ss: list[Option[Slot]] = [Some(Full(Task(7), 1)), Some(Empty)]
    var g = take_slot
    var r7 = g(ss[0])
    var r8 = take_slot(ss[1])
    print(r7.is_some(), ss[0].is_some(), r8.is_some(), ss[1].is_some())
    var rs: Option[Result[Task, str]] = Some(Ok(Task(8)))
    var r9 = take_res(rs)
    var rs2: Option[Result[Task, str]] = Some(Err("no"))
    var h2 = take_res
    var r10 = h2(rs2)
    print(r9.is_some(), rs.is_some(), r10.is_some(), rs2.is_some())
    print("end")
"#;

    #[test]
    fn var_enum_parameters_write_the_callers_place() {
        let want = "1 false\n2 false\n3 false\n4 false\n5 false\n6 false\ntrue false true false\ntrue false true false\nend\ndrop 8\ndrop 7\ndrop 6\ndrop 5\ndrop 4\ndrop 3\ndrop 2\ndrop 1\n";
        assert_eq!(typed_interp_output(VAR_ENUM_SRC), want);
        let (out, _, code) = compile_and_run("varenum", VAR_ENUM_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("varenum", VAR_ENUM_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// An assignment of a `var` parameter, or of `var self`, gives the
    /// caller's place the value — a local, a list's element, a boxed
    /// class's field, the caller's own `var` parameter; by name, as a
    /// function value, as a method — the value replaced dropped once.
    const VAR_ASSIGN_SRC: &str = r#""""Whole assignment of var parameters."""

class Res:
    """A resource.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print("drop", self.n)

@copy
class Point:
    """A point.

    x: across.
    y: down.
    """

    x: int
    y: int

    def reset(var self):
        """Back to the origin."""
        self = Point(0, 0)

class Holder:
    """A holder.

    xs: a list.
    r: a resource.
    o: an option.
    """

    xs: list[int]
    r: Res
    o: Option[int]

    def renew(var self):
        """Replace the holder."""
        self = Holder([7], Res(70), Some(7))

def clear(xs: var list[int]):
    """Replace the list.

    xs: the list.
    """
    xs = []

def swap_res(r: var Res, n: int):
    """Replace the resource.

    r: the resource.
    n: the new number.
    """
    r = Res(n)

def origin(p: var Point):
    """Move to the origin.

    p: the point.
    """
    p = Point(0, 0)

def fail(r: var Result[int, str]):
    """Break it.

    r: the result.
    """
    r = Err("broken")

def nine(o: var Option[int]):
    """Set nine.

    o: the option.
    """
    o = Some(9)

def inc(n: var int):
    """Add one.

    n: the number.
    """
    n = n + 1

def clear_on(xs: var list[int]):
    """Through the caller's own var parameter.

    xs: the list.
    """
    clear(xs)

def main():
    """Run."""
    var xs = [1, 2]
    clear(xs)
    var ll = [[1], [2]]
    clear(ll[1])
    var f = clear
    var ys = [3]
    f(ys)
    var zs = [4]
    clear_on(zs)
    print(xs, ll, ys, zs)
    var r = Res(1)
    swap_res(r, 2)
    print("r", r.n)
    var h = Holder([1], Res(10), None)
    swap_res(h.r, 11)
    var rs = [Res(20), Res(21)]
    swap_res(rs[0], 22)
    var g = swap_res
    g(rs[1], 23)
    print("h", h.r.n, rs[0].n, rs[1].n)
    var p = Point(3, 4)
    origin(p)
    var q = Point(5, 6)
    q.reset()
    var ps = [Point(1, 1)]
    origin(ps[0])
    print(p, q, ps)
    var res: Result[int, str] = Ok(1)
    fail(res)
    var o: Option[int] = None
    nine(o)
    var os: list[Option[int]] = [None]
    var h9 = nine
    h9(os[0])
    var n = 41
    inc(n)
    var k = inc
    k(n)
    print(res, o, os, n)
    h.renew()
    print("holder", h.xs, h.r.n, h.o)
    print("end")
"#;

    #[test]
    fn assigning_a_var_parameter_writes_the_callers_place() {
        let want = "[] [[1], []] [] []\ndrop 1\nr 2\ndrop 10\ndrop 20\ndrop 21\nh 11 22 23\nPoint(x = 0, y = 0) Point(x = 0, y = 0) [Point(x = 0, y = 0)]\nErr(broken) Some(9) [Some(9)] 43\ndrop 11\nholder [7] 70 Some(7)\nend\ndrop 22\ndrop 23\ndrop 70\ndrop 2\n";
        assert_eq!(typed_interp_output(VAR_ASSIGN_SRC), want);
        let (out, _, code) = compile_and_run("varassign", VAR_ASSIGN_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("varassign", VAR_ASSIGN_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A `var` parameter reached through dynamic dispatch (a receiver of
    /// unknown static type): the compiled call site always asks the
    /// trampoline for changed `var` arguments back (bit 40 of nargs —
    /// the runtime's own C builtins mask it), and a changed `var self`
    /// is handed back in the extra argument slot and written to the
    /// receiver's place.
    const VAR_DYNAMIC_SRC: &str = r#""""var params through dynamic dispatch."""

class P:
    """A point.

    x: across.
    """

    x: int

    @trait(HasReset)
    def reset(var self):
        """Reset to zero."""
        self = P(0)

    @trait(HasSet)
    def set_from(var self, q: var int):
        """Set q from self."""
        q = self.x

trait HasReset:
    """Can reset."""

    def reset(var self)

trait HasSet:
    """Can set from."""

    def set_from(var self, q: var int)

def apply[T: HasReset + HasSet](p: var T, q: var int):
    """Call both through a generic.

    p: the point.
    q: the target.
    """
    p.set_from(q)
    p.reset()

def main():
    """Run."""
    var p = P(42)
    var q = 5
    apply(p, q)
    print(p.x, q)
"#;

    #[test]
    fn var_params_through_dynamic_dispatch() {
        let want = "0 42\n";
        assert_eq!(typed_interp_output(VAR_DYNAMIC_SRC), want);
        let (out, _, code) = compile_and_run("vardyn", VAR_DYNAMIC_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("vardyn", VAR_DYNAMIC_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A field of a function type is called where it stands, `h.f(x)`,
    /// also as `self.f(x)` and in a generic class, beside a method.
    const FIELD_CALL_SRC: &str = r#""""A closure in a field."""

class H:
    """A holder.

    f: a function.
    k: an offset.
    """

    f: fn(int) -> int
    k: int

    def g(self, x: int) -> int:
        """A method.

        x: a number.
        returns: x times 100.
        """
        return x * 100

    def use(self, x: int) -> int:
        """Call the field through self.

        x: a number.
        returns: f(x) + k.
        """
        return self.f(x) + self.k

class Box[T]:
    """A generic holder.

    f: a function of T.
    """

    f: fn(T) -> T

def double(x: int) -> int:
    """Double.

    x: a number.
    returns: 2x.
    """
    return 2 * x

def main():
    """Run."""
    var h = H(double, 1)
    print(h.f(3), h.g(3), h.use(4))
    var b: Box[int] = Box(double)
    print(b.f(1))
"#;

    #[test]
    fn a_function_field_is_called_in_place() {
        let want = "6 300 9\n2\n";
        assert_eq!(typed_interp_output(FIELD_CALL_SRC), want);
        let (out, _, code) = compile_and_run("fieldcall", FIELD_CALL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("fieldcall", FIELD_CALL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A hot loop over a small `@copy` class — copies, `var self`
    /// methods, a `var` parameter, a result by value — allocates no box
    /// of it.
    const COPY_LOOP_SRC: &str = r#""""A generator in a loop."""

@copy
class Rng:
    """A generator's state.

    last: the last value.
    off: the steps taken.
    """
    last: uint32
    off: int

    def step(var self) -> uint32:
        """Step.

        returns: the value.
        """
        self.last = self.last.wrapping_mul(uint32(1664525)).wrapping_add(uint32(1013904223))
        self.off += 1
        return self.last

def advance(r: var Rng) -> uint32:
    """Two steps.

    r: the generator.
    returns: their values mixed.
    """
    return r.step() ^ r.step()

def fresh(seed: int) -> Rng:
    """A generator.

    seed: its seed.
    returns: the generator.
    """
    return Rng(uint32(seed), 0)

def main():
    """Run."""
    var r = fresh(7)
    var acc = uint32(0)
    for i in range(100000):
        var c = r
        c.off = i
        acc = acc ^ advance(c) ^ r.step()
        r = c
    print(acc, r.off, r.last)
"#;

    #[test]
    fn copy_class_loop_allocates_no_box() {
        let want = typed_interp_output(COPY_LOOP_SRC);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_copyloop{}", std::process::id(), release as u8));
            if release {
                compile_release(COPY_LOOP_SRC, &out).expect("compile failed");
            } else {
                compile(COPY_LOOP_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, want, "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            assert!(!allocated.contains("class="), "release={}: {}", release, allocated);
        }
    }

    /// Lists of scalars store raw payloads: appending, indexing,
    /// assigning and iterating allocate nothing (the int boxes are the
    /// printed results and the ones `print` makes); the list takes 8
    /// bytes per element.
    const SCALAR_LISTS_SRC: &str = "\"\"\"Lists of scalars.\"\"\"\n\ndef main():\n    \"\"\"Fill, sum by iteration, sum by index, assign, slice.\"\"\"\n    var xs: list[int] = []\n    for i in range(100000):\n        xs.append(i * 3)\n    var s = 0\n    for x in xs:\n        s += x\n    var t = 0\n    for i in range(len(xs)):\n        t += xs[i] % 5\n    xs[0] = 42\n    xs[1] += 8\n    var fs: list[float] = [0.5, 1.5]\n    fs.append(2.5)\n    var fsum = 0.0\n    for f in fs:\n        fsum += f\n    var ys = xs[2:5]\n    var opt = xs.get(3)\n    print(s, t, xs[0], xs[1], fsum, ys, opt, len(xs), xs == xs.clone())\n";

    #[test]
    fn scalar_lists_store_raw_payloads() {
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_slists{}", std::process::id(), release as u8));
            if release {
                compile_release(SCALAR_LISTS_SRC, &out).expect("compile failed");
            } else {
                compile(SCALAR_LISTS_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, mir_output(SCALAR_LISTS_SRC), "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let count = |kind: &str| -> i64 {
                allocated.split_whitespace().find_map(|w| w.strip_prefix(&format!("{}=", kind)).and_then(|n| n.parse().ok())).unwrap_or(0)
            };
            // the printed ints, the Option's payload, the displayed slice
            // and the boxes `==` and `clone()`'s display make: far from
            // one per element
            assert!(count("int") < 1000, "release={}: {}", release, allocated);
            assert!(count("float") < 10, "release={}: {}", release, allocated);
        }
    }

    /// The inline fast paths (raw list access, raw append, checked
    /// integer operations) keep the edge semantics of the runtime
    /// helpers they bypass: a negative index wraps, division rounds
    /// toward zero and modulo takes the divisor's sign, a shift by 63 is fine, an index past the end
    /// and a division by zero panic with the runtime's messages.
    const EDGES_SRC: &str = "\"\"\"Edges.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs: list[int] = [10, 20, 30]\n    xs.append(40)\n    xs[-1] = 41\n    print(xs[-1], xs[-4], xs[1:], xs)\n    var a = -9\n    var b = 2\n    print(a / b, a % b, 7 % -3, 1 << 63, -8 >> 1)\n    var fs: list[float] = [1.5]\n    fs.append(2.0)\n    print(fs, fs[0] / 2.0)\n    var zero = 0\n    print(a / zero)\n";

    #[test]
    fn inline_fast_paths_keep_the_edge_cases() {
        let expect_out = "41 10 [20, 30, 41] [10, 20, 30, 41]\n-4 1 -2 -9223372036854775808 -4\n[1.5, 2.0] 0.75\n";
        let (out, err, code) = compile_and_run("edges", EDGES_SRC);
        assert_eq!(out, expect_out, "{}", err);
        assert_eq!(code, 1);
        assert_eq!(err, "panic: RuntimeError: division by zero\n");
        let (out, err, code) = compile_release_and_run("edges", EDGES_SRC);
        assert_eq!(out, expect_out, "{}", err);
        assert_eq!(code, 1);
        assert_eq!(err, "panic: RuntimeError: division by zero\n");
        // an index past the end panics in the slow path
        let src = "\"\"\"Edge.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var xs: list[int] = [1, 2]\n    print(xs[2])\n";
        let (_, err, code) = compile_and_run("edges2", src);
        assert_eq!(code, 1);
        assert_eq!(err, "panic: IndexError: list index out of bounds\n");
    }

    /// A header a compiler did not find, told from an error inside it.
    #[test]
    fn a_missing_header_is_recognised() {
        for text in ["platform.h:21:10: fatal error: 'zlib.h' file not found", "platform.h:21:10: fatal error: zlib.h: No such file or directory", "platform.h:21:10: erreur fatale : zlib.h : Aucun fichier"] {
            assert!(header_not_found(&format!("In file included from core.c:9:\n{}\n   21 | #include <zlib.h>\n", text), "zlib.h"), "{}", text);
        }
        assert!(!header_not_found("/usr/include/zlib.h:12:3: error: unknown type name\n   21 | #include <zlib.h>\n", "zlib.h"));
    }

    /// The runtime's objects are compiled once per (sources, compiler,
    /// flags): the same again reuses the cached object, other flags, an
    /// edited source or an edited header it includes compile anew; each
    /// build gets its own copy.
    #[test]
    fn runtime_objects_compile_once_per_source_and_flags() {
        let dir = std::env::temp_dir().join(format!("pat_rtcache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("unit.c");
        std::fs::write(&src, format!("#include \"internal.h\"\nint unit_{}(void) {{ return 1; }}\n", std::process::id())).unwrap();
        std::fs::write(dir.join("internal.h"), "#include \"more.h\"\n").unwrap();
        std::fs::write(dir.join("more.h"), "").unwrap();
        let calls = std::cell::Cell::new(0);
        let compile = |out: &Path| {
            calls.set(calls.get() + 1);
            std::fs::write(out, b"object").map_err(|e| e.to_string())
        };
        let cc = vec!["cc".to_string()];
        let flags = |f: &str| vec![f.to_string(), "-c".to_string()];
        cached_c_object(&src, &cc, &flags("-O2"), &dir.join("a.o"), compile).unwrap();
        cached_c_object(&src, &cc, &flags("-O2"), &dir.join("b.o"), compile).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(std::fs::read(dir.join("b.o")).unwrap(), b"object");
        cached_c_object(&src, &cc, &flags("-O0"), &dir.join("c.o"), compile).unwrap();
        assert_eq!(calls.get(), 2);
        std::fs::write(&src, format!("#include \"internal.h\"\nint unit_{}(void) {{ return 2; }}\n", std::process::id())).unwrap();
        cached_c_object(&src, &cc, &flags("-O2"), &dir.join("d.o"), compile).unwrap();
        assert_eq!(calls.get(), 3);
        // a header included by an included header
        std::fs::write(dir.join("more.h"), "#define MORE 1\n").unwrap();
        cached_c_object(&src, &cc, &flags("-O2"), &dir.join("e.o"), compile).unwrap();
        assert_eq!(calls.get(), 4);
        let _ = std::fs::remove_dir_all(&dir);
        // this test's entries out of the shared cache
        let cache = cache_dir().join("rt-cache");
        for e in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("unit-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Each module-level name of the runtime library is defined by one
    /// file: the REPL checks the whole library as one snippet, and a
    /// program using two std modules links both (a second `def` of a
    /// name would replace the first).
    #[test]
    fn runtime_library_names_are_defined_once() {
        let mut seen: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
        for (path, src) in RUNTIME_LIBRARY {
            for line in src.lines() {
                let Some(rest) = line.strip_prefix("def ").or_else(|| line.strip_prefix("class ")).or_else(|| line.strip_prefix("enum ")) else { continue };
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if let Some(other) = seen.insert(name.clone(), path) {
                    panic!("`{}` is defined in {} and in {}", name, other, path);
                }
            }
        }
    }

    /// The hashed dict keeps the interpreter's semantics: insertion
    /// order for display, keys() and items(), overwrite in place, `1`
    /// and `1.0` one key, tuple and str keys, equality of dicts
    /// regardless of insertion order; and it scales (20k keys, 40k
    /// lookups, well under a second).
    const DICTS_SRC: &str = "\"\"\"Dicts.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var d: dict[str, int] = {}\n    d[\"b\"] = 2\n    d[\"a\"] = 1\n    d[\"b\"] = 3\n    print(d, d.keys(), d.items(), len(d), d.contains(\"a\"), d.contains(\"z\"), d.get(\"a\"), d.get(\"q\"))\n    var e: dict[int, str] = {}\n    e[1] = \"one\"\n    print(e[1], e.contains(1), len(e))\n    var f: dict[str, int] = {\"a\": 1, \"b\": 3}\n    print(d == f, f == d)\n    var t: dict[int, int] = {}\n    for i in range(20000):\n        t[i * 3] = i\n    var hits = 0\n    for i in range(20000):\n        hits += t[i * 3]\n        if t.contains(i * 3 + 1):\n            hits += 1000000\n    print(hits, len(t))\n";

    #[test]
    fn hashed_dict_keeps_the_semantics_and_scales() {
        let expected = mir_output(DICTS_SRC);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_dicts{}", std::process::id(), release as u8));
            if release {
                compile_release(DICTS_SRC, &out).expect("compile failed");
            } else {
                compile(DICTS_SRC, &out).expect("compile failed");
            }
            // a first run untimed: the system's check of a new executable
            // (0.3 s on macOS, more under load) is not the program's time
            let _ = std::process::Command::new(&out).output();
            let start = std::time::Instant::now();
            let output = std::process::Command::new(&out).output().expect("cannot run compiled binary");
            let elapsed = start.elapsed();
            let _ = std::fs::remove_file(&out);
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "release={}", release);
            assert!(elapsed.as_secs_f64() < 1.0, "release={}: {:?} for 20k inserts and 40k lookups", release, elapsed);
        }
    }

    /// The hashed set keeps the interpreter's semantics (a literal keeps
    /// duplicates, `add` deduplicates, insertion order for display and
    /// iteration, order-insensitive equality) and scales (20k adds, 40k
    /// membership tests, well under a second).
    const SETS_SRC: &str = "\"\"\"Sets.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var s: set[int] = {3, 1, 3}\n    s.add(2)\n    s.add(1)\n    var t: set[int] = set()\n    t.add(2)\n    t.add(3)\n    t.add(1)\n    var u: set[int] = {1, 2, 3}\n    print(s, len(s), s.contains(3), 4 in s, t == u, u == t, t)\n    for x in t:\n        print(x)\n    var big: set[int] = set()\n    for i in range(20000):\n        big.add(i * 5)\n        big.add(i * 5)\n    var hits = 0\n    for i in range(20000):\n        if big.contains(i * 5):\n            hits += 1\n        if big.contains(i * 5 + 1):\n            hits += 1000\n    print(hits, len(big))\n";

    #[test]
    fn hashed_set_keeps_the_semantics_and_scales() {
        let expected = mir_output(SETS_SRC);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_sets{}", std::process::id(), release as u8));
            if release {
                compile_release(SETS_SRC, &out).expect("compile failed");
            } else {
                compile(SETS_SRC, &out).expect("compile failed");
            }
            // a first run untimed: the system's check of a new executable
            // (0.3 s on macOS, more under load) is not the program's time
            let _ = std::process::Command::new(&out).output();
            let start = std::time::Instant::now();
            let output = std::process::Command::new(&out).output().expect("cannot run compiled binary");
            let elapsed = start.elapsed();
            let _ = std::fs::remove_file(&out);
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "release={}", release);
            assert!(elapsed.as_secs_f64() < 1.0, "release={}: {:?} for 40k adds and 40k lookups", release, elapsed);
        }
    }

    /// `type_desc(x)`: a function's, an enum's, a generic class's and a
    /// dict's type with the classes and enums they reach, also inside a
    /// generic function (its instance's type), alike in the MIR
    /// interpreter and compiled.
    const TYPE_DESC_SRC: &str = "\"\"\"t.\"\"\"\n\nclass Tag:\n    \"\"\"t.\n\n    k: k.\n    \"\"\"\n    k: str\n\nclass User:\n    \"\"\"u.\n\n    id: i.\n    name: n.\n    tags: t.\n    best: b.\n    \"\"\"\n    id: int\n    name: str\n    tags: list[Tag]\n    best: Option[Tag]\n\nenum Shape:\n    \"\"\"s.\n\n    Circle: c.\n    Sq: s.\n    Empty: e.\n    \"\"\"\n    Circle(float)\n    Sq(float, Tag)\n    Empty\n\nclass Pair[A, B]:\n    \"\"\"p.\n\n    a: a.\n    b: b.\n    \"\"\"\n    a: A\n    b: B\n\ndef h(id: int, u: User) -> list[User]:\n    \"\"\"t.\n\n    id: i.\n    u: u.\n    returns: r.\n    \"\"\"\n    return []\n\ndef reg[H](f: H) -> str:\n    \"\"\"t.\n\n    f: f.\n    returns: r.\n    \"\"\"\n    return type_desc(f)\n\ndef main():\n    \"\"\"t.\"\"\"\n    print(type_desc(h))\n    print(\"--\")\n    print(reg(h))\n    print(\"--\")\n    var s = Empty\n    print(type_desc(s))\n    print(\"--\")\n    var p = Pair(1, Tag(\"x\"))\n    print(type_desc(p))\n    print(\"--\")\n    print(type_desc({\"a\": 1.5}))\n";

    #[test]
    fn type_desc_spells_types_and_their_classes() {
        let expected = "fn(int, User) -> list[User]\nclass User: id: int, name: str, tags: list[Tag], best: Option[Tag]\nclass Tag: k: str\n--\nfn(int, User) -> list[User]\nclass User: id: int, name: str, tags: list[Tag], best: Option[Tag]\nclass Tag: k: str\n--\nShape\nenum Shape: Circle(float), Sq(float, Tag), Empty\nclass Tag: k: str\n--\nPair[int, Tag]\nclass Pair[int, Tag]: a: int, b: Tag\nclass Tag: k: str\n--\ndict[str, float]\n";
        assert_eq!(mir_output(TYPE_DESC_SRC), expected);
        let (out, err, code) = compile_and_run("typedesc", TYPE_DESC_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// Parameter defaults and keyword arguments in every mode (the MIR
    /// lowering normalizes the call), and the two constructs the MIR
    /// used to reject: a comprehension in a conditional or repeated
    /// position, and a tuple pattern.
    const CALL_FORMS_SRC: &str = "\"\"\"Call forms.\"\"\"\n\ndef greet(name: str, times: int = 2, sep: str = \"-\") -> str:\n    \"\"\"Repeat.\n\n    name: who.\n    times: how many.\n    sep: between.\n    returns: the text.\n    \"\"\"\n    var out = \"\"\n    for i in range(times):\n        if i > 0:\n            out += sep\n        out += name\n    return out\n\ndef classify(p: (int, str)) -> str:\n    \"\"\"Match a tuple.\n\n    p: a pair.\n    returns: a label.\n    \"\"\"\n    match p:\n        case (0, s):\n            return \"zero \" + s\n        case (n, \"x\"):\n            return \"x \" + str(n)\n        case _:\n            return \"other\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(greet(\"a\"), greet(\"b\", 3), greet(\"c\", sep=\"+\"), greet(sep=\"/\", name=\"d\", times=3))\n    var xs: list[int] = [1, 2, 3, 4]\n    var k = 0\n    while len([x for x in xs if x > k]) > 1:\n        k += 1\n    var big = [x * 10 for x in xs] if k > 1 else [0]\n    var ok = k > 0 and len([x for x in xs if x == k]) == 1\n    print(k, big, ok, classify((0, \"a\")), classify((7, \"x\")), classify((1, \"y\")))\n";

    #[test]
    fn call_forms_and_former_mir_gaps_in_every_mode() {
        let expected = "a-a b-b-b c+c d/d/d\n3 [10, 20, 30, 40] true zero a x 7 other\n";
        assert_eq!(mir_output(CALL_FORMS_SRC), expected);
        let (out, err, code) = compile_and_run("callforms", CALL_FORMS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("callforms", CALL_FORMS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// A task that panics while holding a lock poisons it: a later
    /// `lock()` panics with `PoisonError` (it hung forever before: the
    /// panic skipped the guard's release).
    const POISON_SRC: &str = "\"\"\"A task panics while holding a lock: the lock is poisoned.\"\"\"\nfrom std.sync import Arc, Mutex\n\ndef work(m: Arc[Mutex[list[int]]]) -> int:\n    \"\"\"Update the shared list, then fail halfway.\n\n    m: the shared list.\n    returns: never: it panics while holding the lock.\n    \"\"\"\n    var g = m.lock()\n    g.append(1)\n    var xs: list[int] = []\n    return xs[5]\n\ndef main():\n    \"\"\"Lock until the failed task's poisoning shows.\"\"\"\n    var m = Arc(Mutex([0]))\n    var ok = Arc(Mutex([0]))\n    var t = spawn work(m.clone())\n    var g2 = ok.lock()\n    g2.append(2)\n    print(\"a normal lock\", g2.get())\n    while true:\n        var g = m.lock()\n        print(\"still clean\", len(g.get()))\n";

    #[test]
    fn a_panic_poisons_the_locks_it_holds_in_both_backends() {
        for (out, err, code) in [compile_and_run("poison", POISON_SRC), compile_release_and_run("poison", POISON_SRC)] {
            assert_eq!(code, 1, "{}", err);
            assert_eq!(out.lines().next(), Some("a normal lock [0, 2]"));
            assert!(err.ends_with("panic: PoisonError: a task panicked while holding the lock\n"), "{}", err);
        }
    }

    /// Ownership: `.clone()` is a deep copy of every Clone value (a
    /// list of lists, a dict of lists, a `@clone` class, an Option, a
    /// `T: Clone`); `match move self: case Pair(a, b)` takes the fields
    /// out without a copy; `l.swap(i, j)` permutes in place; a slice,
    /// `list(xs)`, `get` and `values()` hold copies. Nothing is shared,
    /// in every mode.
    const OWNERSHIP_SRC: &str = "\"\"\"Ownership: clones, moves and class patterns.\"\"\"\n\nclass Pair[A: Clone, B: Clone]:\n    \"\"\"Two values.\n\n    first: the first value.\n    second: the second value.\n    \"\"\"\n    first: A\n    second: B\n\n    def swapped(self) -> Pair[B, A]:\n        \"\"\"A swapped copy.\n\n        returns: a pair of copies of (second, first).\n        \"\"\"\n        return Pair(self.second.clone(), self.first.clone())\n\n    def swap(own self) -> Pair[B, A]:\n        \"\"\"The pair with its values exchanged, without copying.\n\n        returns: a pair of (second, first).\n        \"\"\"\n        match move self:\n            case Pair(a, b):\n                return Pair(b, a)\n\n@clone\nclass Bag:\n    \"\"\"A bag.\n\n    items: the items.\n    \"\"\"\n    items: list[list[int]]\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var p = Pair([1], \"a\")\n    var q = p.swapped()\n    q.second.append(2)\n    print(p, q)\n    var r = move p\n    var s = r.swap()\n    s.second.append(3)\n    print(s)\n    var nested = [[1], [2]]\n    var c = nested.clone()\n    c[0].append(9)\n    print(nested, c)\n    var d: dict[str, list[int]] = {\"k\": [1]}\n    var e = d.clone()\n    e[\"k\"].append(2)\n    print(d, e)\n    var b = Bag([[1]])\n    var b2 = b.clone()\n    b2.items[0].append(5)\n    print(b, b2)\n    var o = Some([1])\n    var o2 = o.clone()\n    match o2:\n        case Some(xs):\n            print(xs, o)\n        case None:\n            print(\"none\")\n    var xs = [3, 1, 2]\n    xs.swap(0, -1)\n    print(xs)\n    var rows = [[1], [2]]\n    var part = rows[0:1]\n    part[0].append(7)\n    var copy = list(rows)\n    copy[1].append(8)\n    var vals = e.values()\n    vals[0].append(4)\n    match rows.get(0):\n        case Some(r0):\n            print(rows, part, copy, r0, e)\n        case None:\n            pass\n";

    #[test]
    fn clones_moves_and_class_patterns_in_every_mode() {
        let expected = "Pair(first = [1], second = a) Pair(first = a, second = [1, 2])\nPair(first = a, second = [1, 3])\n[[1], [2]] [[1, 9], [2]]\n{k: [1]} {k: [1, 2]}\nBag(items = [[1]]) Bag(items = [[1, 5]])\n[1] Some([1])\n[2, 1, 3]\n[[1], [2]] [[1, 7]] [[1], [2, 8]] [1] {k: [1, 2]}\n";
        assert_eq!(mir_output(OWNERSHIP_SRC), expected);
        let (out, err, code) = compile_and_run("ownership", OWNERSHIP_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("ownership", OWNERSHIP_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// Function types: named functions, a lambda and a forwarded
    /// function-typed parameter passed to `fn(...)` parameters; a
    /// returned function; a declared error through `fn(str) throws
    /// ValueError -> int`.
    const FN_TYPES_SRC: &str = "\"\"\"Function types.\"\"\"\n\ndef double(x: int) -> int:\n    \"\"\"Double.\n\n    x: the number.\n    returns: 2x.\n    \"\"\"\n    return x * 2\n\ndef parse(s: str) -> int throws ValueError:\n    \"\"\"Parse a digit.\n\n    s: the text.\n    returns: its value.\n    throws ValueError: not a digit.\n    \"\"\"\n    if s == \"x\":\n        raise ValueError(\"not a digit\")\n    return int(s)\n\ndef apply(f: fn(int) -> int, x: int) -> int:\n    \"\"\"Apply f.\n\n    f: the function.\n    x: the argument.\n    returns: f(x).\n    \"\"\"\n    return f(x)\n\ndef twice(f: fn(int) -> int, x: int) -> int:\n    \"\"\"Apply f twice, through apply.\n\n    f: the function.\n    x: the argument.\n    returns: f(f(x)).\n    \"\"\"\n    return apply(f, apply(f, x))\n\ndef total(f: fn(str) throws ValueError -> int, xs: list[str]) -> int throws ValueError:\n    \"\"\"Sum f over xs.\n\n    f: the parser.\n    xs: the texts.\n    returns: the sum.\n    throws ValueError: f failed.\n    \"\"\"\n    var t = 0\n    for s in xs:\n        t += f(s)\n    return t\n\ndef adder(n: int) -> fn(int) -> int:\n    \"\"\"A function adding n.\n\n    n: the amount.\n    returns: the adder.\n    \"\"\"\n    return lambda x: x + n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(apply(double, 5), twice(double, 3), apply(lambda x: x - 1, 1), adder(10)(5))\n    try:\n        print(total(parse, [\"1\", \"2\"]), total(parse, [\"1\", \"x\"]))\n    except ValueError as e:\n        print(\"caught:\", e.message())\n";

    #[test]
    fn function_types_in_every_mode() {
        let expected = "10 12 0 15\ncaught: not a digit\n";
        assert_eq!(mir_output(FN_TYPES_SRC), expected);
        let (out, err, code) = compile_and_run("fntypes", FN_TYPES_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("fntypes", FN_TYPES_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        assert_eq!(crate::fmt::format_source(FN_TYPES_SRC).unwrap(), FN_TYPES_SRC);
    }

    /// Callable instances: `@trait(Call) operator ()(self, ...)` makes
    /// `obj(args)` a call of it — with keywords and defaults, on a
    /// parameter, on a temporary, and with a `var self` that counts.
    const CALL_OP_SRC: &str = "\"\"\"Callable instances.\"\"\"\n\nclass Adder:\n    \"\"\"Adds a fixed amount.\n\n    n: the amount.\n    \"\"\"\n    n: int\n\n    @trait(Call)\n    operator ()(self, x: int, times: int = 1) -> int:\n        \"\"\"Add n, `times` times.\n\n        x: the start.\n        times: how many times.\n        returns: x + n * times.\n        \"\"\"\n        return x + self.n * times\n\nclass Counter:\n    \"\"\"Counts its calls.\n\n    count: the calls so far.\n    \"\"\"\n    count: int\n\n    @trait(Call)\n    operator ()(var self) -> int:\n        \"\"\"Count one more call.\n\n        returns: the new count.\n        \"\"\"\n        self.count += 1\n        return self.count\n\ndef apply(f: Adder, x: int) -> int:\n    \"\"\"Call a callable parameter.\n\n    f: the callable.\n    x: the argument.\n    returns: f(x).\n    \"\"\"\n    return f(x)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var add3 = Adder(3)\n    print(add3(1), add3(1, times = 2), add3(times = 3, x = 0), apply(add3, 10), Adder(5)(1))\n    var c = Counter(0)\n    c()\n    c()\n    print(c(), c.count)\n";

    #[test]
    fn call_operator_in_every_mode() {
        let expected = "4 7 9 13 6\n3 3\n";
        assert_eq!(mir_output(CALL_OP_SRC), expected);
        let (out, err, code) = compile_and_run("callop", CALL_OP_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("callop", CALL_OP_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        assert_eq!(crate::fmt::format_source(CALL_OP_SRC).unwrap(), CALL_OP_SRC);
    }

    /// Async I/O: `gather` runs futures concurrently on one thread (ten
    /// 0.2 s sleeps take 0.2 s, not 2 s), each sleep wakes at its
    /// deadline, the results come in the futures' order.
    const AIO_SLEEP_SRC: &str = "\"\"\"Concurrent sleeps.\"\"\"\n\nasync def nap(i: int, secs: float) -> int:\n    \"\"\"Sleep, then report.\n\n    i: the index.\n    secs: how long.\n    returns: i.\n    \"\"\"\n    await sleep(secs)\n    print(\"woke\", i)\n    return i\n\nasync def all_naps() -> list[int]:\n    \"\"\"Ten naps at once.\n\n    returns: their indices.\n    \"\"\"\n    var fs: list[Future[int]] = []\n    for i in range(10):\n        fs.append(nap(i, 0.2))\n    return await gather(fs)\n\nasync def staggered() -> list[int]:\n    \"\"\"Naps ending in reverse order.\n\n    returns: their indices, in the order given.\n    \"\"\"\n    return await gather([nap(1, 0.15), nap(2, 0.1), nap(3, 0.05)])\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(block_on(all_naps()))\n    print(block_on(staggered()))\n";

    /// An HTTP server and client in one program, over real sockets: a
    /// 200 body, a 404 raised as an IoError, a URL of another scheme
    /// refused, a refused connection — the same in every mode.
    const AIO_HTTP_SRC: &str = "\"\"\"An HTTP server and client in one program.\"\"\"\n\nasync def serve(l: Listener, count: int) -> int throws IoError:\n    \"\"\"Answer `count` requests.\n\n    l: the listening socket.\n    count: how many requests to answer.\n    returns: the number answered.\n    throws IoError: a socket failed.\n    \"\"\"\n    var n = 0\n    while n < count:\n        var c = await l.accept()\n        var req = await c.read(1024)\n        var path = req.split(\" \")[1]\n        if path == \"/missing\":\n            await c.write(\"HTTP/1.0 404 Not Found\\r\\n\\r\\nno\")\n        else:\n            await c.write(\"HTTP/1.0 200 OK\\r\\nContent-Type: text/plain\\r\\n\\r\\nhello \" + path)\n        c.close()\n        n += 1\n    return n\n\nasync def client(port: int) -> int throws IoError:\n    \"\"\"Fetch two pages.\n\n    port: the server's port.\n    returns: 0.\n    throws IoError: a socket failed.\n    \"\"\"\n    var base = \"http://127.0.0.1:\" + str(port)\n    print(await http_get(base + \"/a\"))\n    try:\n        print(await http_get(base + \"/missing\"))\n    except IoError as e:\n        print(\"error:\", e)\n    return 0\n\nasync def run(l: Listener) -> list[int] throws IoError:\n    \"\"\"Serve and fetch at once.\n\n    l: the listening socket.\n    returns: both results.\n    throws IoError: a socket failed.\n    \"\"\"\n    return await gather([serve(l, 2), client(l.port())])\n\nasync def refused() -> str:\n    \"\"\"Fetch over ftp, then from a closed port.\n\n    returns: the messages.\n    \"\"\"\n    var out = \"\"\n    try:\n        var page = await http_get(\"ftp://example.com/\")\n    except IoError as e:\n        out += str(e)\n    try:\n        var c = await connect(\"127.0.0.1\", 1)\n    except IoError as e:\n        out += \" | refused\"\n    return out\n\ndef main() throws IoError:\n    \"\"\"Run.\"\"\"\n    var l = listen(\"127.0.0.1\", 0)?\n    print(block_on(run(l)))\n    print(block_on(refused()))\n";

    #[test]
    fn async_io_in_every_mode() {
        let sleeps = "woke 0\nwoke 1\nwoke 2\nwoke 3\nwoke 4\nwoke 5\nwoke 6\nwoke 7\nwoke 8\nwoke 9\n[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]\nwoke 3\nwoke 2\nwoke 1\n[1, 2, 3]\n";
        let http = "hello /a\nerror: IoError(\"HTTP 404\")\n[2, 0]\nIoError(\"http_get: the URL must start with http:// or https://\") | refused\n";
        for (name, src, expected) in [("aiosleep", AIO_SLEEP_SRC, sleeps), ("aiohttp", AIO_HTTP_SRC, http)] {
            let start = std::time::Instant::now();
            // the interpreter's std.http runs over the C functions `pat`
            // links (runtime/std/http.pat): tests/pat_cli.rs runs it there
            if name != "aiohttp" {
                assert_eq!(mir_output(src), expected, "{}", name);
            }
            let interp_time = start.elapsed();
            let (out, err, code) = compile_and_run(name, src);
            assert_eq!(code, 0, "{}: {}", name, err);
            assert_eq!(out, expected, "{}", name);
            let (out, err, code) = compile_release_and_run(name, src);
            assert_eq!(code, 0, "{}: {}", name, err);
            assert_eq!(out, expected, "{}", name);
            if name == "aiosleep" {
                // sequential sleeps would take 2.35 s per run
                assert!(interp_time.as_secs_f64() < 1.5, "interpreter: {:?}", interp_time);
            }
        }
        // the compiled binary alone: 0.35 s of sleeping, concurrent
        let exe = std::env::temp_dir().join(format!("pat_codegen_test_{}_aiotime", std::process::id()));
        compile(AIO_SLEEP_SRC, &exe).expect("compile failed");
        // a first run untimed: the system's check of a new executable
        // (0.3 to 1.1 s on macOS) is not the program's time
        let _ = std::process::Command::new(&exe).output();
        let start = std::time::Instant::now();
        let out = std::process::Command::new(&exe).output().expect("run");
        let elapsed = start.elapsed();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(String::from_utf8_lossy(&out.stdout), sleeps);
        assert!(elapsed.as_secs_f64() < 1.5, "compiled: {:?}", elapsed);
    }

    /// Unary operators: `-v` through a `Neg` impl (next to a binary `-`
    /// `Sub` impl), `~` on ints and through a `BitNot` impl, a generic
    /// `T: Neg`, `+x`, and `-`/`~` binding looser than `**`.
    const UNARY_SRC: &str = "\"\"\"Unary operators.\"\"\"\n\nclass Vec2:\n    \"\"\"A vector.\n\n    x: the abscissa.\n    y: the ordinate.\n    \"\"\"\n    x: float\n    y: float\n\n    @trait(Neg)\n    operator -(self) -> Vec2:\n        \"\"\"The opposite vector.\n\n        returns: (-x, -y).\n        \"\"\"\n        return Vec2(-self.x, -self.y)\n\n    @trait(Sub)\n    operator -(self, other: Vec2) -> Vec2:\n        \"\"\"The difference.\n\n        other: the vector to subtract.\n        returns: the difference.\n        \"\"\"\n        return Vec2(self.x - other.x, self.y - other.y)\n\nclass Mask:\n    \"\"\"A bit mask.\n\n    bits: the bits.\n    \"\"\"\n    bits: int\n\n    @trait(BitNot)\n    operator ~(self) -> Mask:\n        \"\"\"The complement, on 8 bits.\n\n        returns: the flipped mask.\n        \"\"\"\n        return Mask(~self.bits & 255)\n\ndef opposite[T: Neg](v: T) -> T:\n    \"\"\"Negate any Neg value.\n\n    v: the value.\n    returns: -v.\n    \"\"\"\n    return -v\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var v = Vec2(1.0, -2.0)\n    print(-v, v - Vec2(1.0, 1.0), opposite(v), opposite(3))\n    var n = 5\n    print(~n, ~0, ~-1, -~n, ~-n, +n, -2 ** 2, ~2 ** 2)\n    print(~Mask(15), ~~Mask(15))\n";

    #[test]
    fn unary_operators_in_every_mode() {
        let expected = "Vec2(x = -1.0, y = 2.0) Vec2(x = 0.0, y = -3.0) Vec2(x = -1.0, y = 2.0) -3\n-6 -1 0 6 4 5 -4 -5\nMask(bits = 240) Mask(bits = 15)\n";
        assert_eq!(mir_output(UNARY_SRC), expected);
        let (out, err, code) = compile_and_run("unary", UNARY_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("unary", UNARY_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        assert_eq!(crate::fmt::format_source(UNARY_SRC).unwrap(), UNARY_SRC);
    }

    /// `try e except v` and `try e except T then v`: the value of `e`,
    /// or `v` when `e` raises (any error, or only `T`; another error
    /// propagates to an enclosing `try`); nested, in a loop, in a
    /// conditional and a `while` condition; `then` stays a name.
    const TRY_EXPR_SRC: &str = "\"\"\"Try-expressions.\"\"\"\n\ndef parse(s: str) -> int throws ValueError:\n    \"\"\"Parse a digit.\n\n    s: the text.\n    returns: its value.\n    throws ValueError: not a digit.\n    \"\"\"\n    if s == \"x\":\n        raise ValueError(\"not a digit: \" + s)\n    return int(s)\n\ndef check(n: int) -> int throws IoError:\n    \"\"\"Reject 7.\n\n    n: the number.\n    returns: n.\n    throws IoError: n is 7.\n    \"\"\"\n    if n == 7:\n        raise IoError(\"seven\")\n    return n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var then = 3\n    var a = try parse(\"4\") except 0\n    var b = try parse(\"x\") except -1\n    var c = try parse(\"x\") except ValueError then then\n    var d = try check(try parse(\"x\") except 7) except 9\n    print(a, b, c, d)\n    var total = 0\n    for s in [\"1\", \"x\", \"2\"]:\n        total += try parse(s) except 10\n    print(total)\n    var flag = true\n    var e = (try parse(\"x\") except 5) if flag else 0\n    while (try parse(\"x\") except 0) > 1:\n        pass\n    print(e)\n    try:\n        var f = try check(7) except ValueError then 0\n        print(\"unreachable\", f)\n    except IoError as k:\n        print(\"propagated:\", k)\n";

    #[test]
    fn try_expressions_in_every_mode() {
        let expected = "4 -1 3 9\n13\n5\npropagated: IoError(\"seven\")\n";
        assert_eq!(mir_output(TRY_EXPR_SRC), expected);
        let (out, err, code) = compile_and_run("tryexpr", TRY_EXPR_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("tryexpr", TRY_EXPR_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        assert_eq!(crate::fmt::format_source(TRY_EXPR_SRC).unwrap(), TRY_EXPR_SRC);
    }

    /// A default is computed at each call that omits it, from the
    /// module's names (a caller's local of the same name is not seen; a
    /// mutable default is fresh each time); a function's local shadows a
    /// global without overwriting it (the compiled backends wrote the
    /// global).
    const DEFAULTS_SRC: &str = "\"\"\"Defaults and globals.\"\"\"\n\nN = 10\n\ndef f(x: int, y: int = N * 2) -> int:\n    \"\"\"Add.\n\n    x: the first term.\n    y: the second term.\n    returns: the sum.\n    \"\"\"\n    return x + y\n\ndef g(x: int, acc: own list[int] = []) -> list[int]:\n    \"\"\"Append to a fresh list by default.\n\n    x: the value.\n    acc: the list to extend.\n    returns: the extended list.\n    \"\"\"\n    var a = move acc\n    a.append(x)\n    return a\n\ndef show() -> int:\n    \"\"\"The global.\n\n    returns: N.\n    \"\"\"\n    return N\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var N = 1\n    print(N, show(), f(2), f(2, 3), g(1), g(2), g(3, [9]))\n";

    #[test]
    fn defaults_and_shadowed_globals_in_every_mode() {
        let expected = "1 10 22 5 [1] [2] [9, 3]\n";
        assert_eq!(mir_output(DEFAULTS_SRC), expected);
        let (out, err, code) = compile_and_run("defaults", DEFAULTS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("defaults", DEFAULTS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// A constructor called with field names builds the fields in
    /// declaration order, whatever the call's order, in every mode.
    const CTOR_KEYWORDS_SRC: &str = "\"\"\"C.\"\"\"\n\nclass V:\n    \"\"\"V.\n\n    x: x.\n    y: y.\n    \"\"\"\n    x: float\n    y: float\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(V(1.0, 2.0), V(x = 1.0, y = 2.0), V(y = 3.0, x = 4.0))\n";

    #[test]
    fn constructor_keywords_in_every_mode() {
        let expected = "V(x = 1.0, y = 2.0) V(x = 1.0, y = 2.0) V(x = 4.0, y = 3.0)\n";
        assert_eq!(mir_output(CTOR_KEYWORDS_SRC), expected);
        let (out, err, code) = compile_and_run("ctorkw", CTOR_KEYWORDS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("ctorkw", CTOR_KEYWORDS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// `Iterable[T]` parameters, generic (`T: Add`) and concrete, given a
    /// range, `a..b`, lists, a set, a dict and its keys: the same output in
    /// every mode.
    const ITERABLE_SRC: &str = "\"\"\"Iterable parameters.\"\"\"\n\ndef total[T: Add](xs: Iterable[T], start: own T) -> T:\n    \"\"\"Sum.\n\n    xs: the values.\n    start: the start value.\n    returns: the sum.\n    \"\"\"\n    var t = move start\n    for x in xs:\n        t = t + x\n    return t\n\ndef count_big(xs: Iterable[int], limit: int) -> int:\n    \"\"\"Count.\n\n    xs: the values.\n    limit: the threshold.\n    returns: how many exceed it.\n    \"\"\"\n    var big = [x for x in xs if x > limit]\n    var n = 0\n    for x in big:\n        n += 1\n    return n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var d: dict[int, str] = {3: \"a\", 4: \"b\"}\n    var s: set[int] = {1, 2, 3}\n    print(total(range(4), 0), total([1, 2, 3], 10), total(s, 0), total([1.5, 2.5], 0.0))\n    print(total([\"a\", \"b\"], \"\"), total(d.keys(), 0), total(0..101, 0), count_big(1..10, 5), count_big(d, 3))\n    print(list(range(3)) == [0, 1, 2], 2 in range(3))\n";

    #[test]
    fn iterable_parameters_in_every_mode() {
        let expected = "6 16 6 4.0\nab 7 5050 4 1\ntrue true\n";
        assert_eq!(mir_output(ITERABLE_SRC), expected);
        let (out, err, code) = compile_and_run("iterable", ITERABLE_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("iterable", ITERABLE_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// `range()` is a lazy `range` (iteration, len, indexing, `in`,
    /// equality and hashing as the sequence it denotes, `list(r)`), and
    /// `a..b` is `range(a, b)`: the same output in every mode, and no
    /// list built for a loop or a stored range.
    const LAZY_RANGE_SRC: &str = "\"\"\"Lazy ranges and a..b.\"\"\"\n\ndef total(r: range) -> int:\n    \"\"\"Sum.\n\n    r: a range.\n    returns: the sum.\n    \"\"\"\n    var t = 0\n    for x in r:\n        t += x\n    return t\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var r = range(10)\n    var s = range(10, 0, -3)\n    print(r, s, range(2, 9, 2), len(r), len(s), len(range(5, 2)))\n    print(r[3], r[-1], s[1], s[-1], 4 in r, 10 in r, 7 in s, 6 in s)\n    print(list(s), set(range(3)), [x * x for x in range(4)], total(range(101)))\n    print(range(0, 0) == range(5, 5), range(0, 3, 2) == range(0, 4, 2), r == range(10), r == s)\n    var d: dict[range, str] = {range(3): \"a\"}\n    print(d[range(0, 3)], bool(range(0)), bool(r))\n    var k = 4\n    print(0..k, list(2..k + 3), 3 in 1..k, k in 0..k, [x * 2 for x in 1..4], (k - 1)..(k * 2))\n    var n = 0\n    for i in range(1_000_000):\n        n += i\n    print(n)\n";

    #[test]
    fn lazy_ranges_in_every_mode() {
        let expected = "range(0, 10) range(10, 0, -3) range(2, 9, 2) 10 4 0\n3 9 7 1 true false true false\n[10, 7, 4, 1] {0, 1, 2} [0, 1, 4, 9] 5050\ntrue true true false\na false true\nrange(0, 4) [2, 3, 4, 5, 6] true false [2, 4, 6] range(3, 8)\n499999500000\n";
        assert_eq!(mir_output(LAZY_RANGE_SRC), expected);
        let (out, err, code) = compile_and_run("lazyrange", LAZY_RANGE_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("lazyrange", LAZY_RANGE_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        // the only lists are the four the program builds (two `list(...)`,
        // two comprehensions): a range is three ints, whatever its length
        let exe = std::env::temp_dir().join(format!("pat_codegen_test_{}_lazyrange_mem", std::process::id()));
        compile(LAZY_RANGE_SRC, &exe).expect("compile failed");
        let (_, stderr, _) = run_with_memstats(&exe);
        let _ = std::fs::remove_file(&exe);
        let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
        let lists: i64 = allocated
            .split_whitespace()
            .find_map(|w| w.strip_prefix("list=").and_then(|n| n.parse().ok()))
            .unwrap_or(0);
        assert_eq!(lists, 4, "{}", allocated);
    }

    /// Defaults and keyword arguments on method calls (the receiver's
    /// class or enum, from the checker, locates the method): through
    /// `self`, a `var T`, a generic class, an enum, a call result;
    /// and `a.f += v` on a field in the compiled backends.
    const METHOD_FORMS_SRC: &str = "\"\"\"Method call forms.\"\"\"\n\nclass Box[T]:\n    \"\"\"A box.\n\n    item: the item.\n    \"\"\"\n    item: T\n\n    def get(self, fallback: T, use: bool = true) -> ref T:\n        \"\"\"Get.\n\n        fallback: the fallback.\n        use: whether to use the item.\n        returns: the value.\n        \"\"\"\n        if use:\n            return self.item\n        return fallback\n\nclass Acc:\n    \"\"\"An accumulator.\n\n    total: the total.\n    \"\"\"\n    total: int\n\n    def add(var self, n: int = 1, times: int = 1):\n        \"\"\"Add.\n\n        n: the step.\n        times: repetitions.\n        \"\"\"\n        for i in range(times):\n            self.total += n\n\n    def twice(var self):\n        \"\"\"Add twice through keywords.\"\"\"\n        self.add(times=2)\n        self.add(n=10)\n\nenum Shape:\n    \"\"\"A shape.\"\"\"\n    Square(int)\n\n    def area(self, scale: int = 1) -> int:\n        \"\"\"Area.\n\n        scale: the scale.\n        returns: the area.\n        \"\"\"\n        match self:\n            case Square(s):\n                return s * s * scale\n\ndef bump(a: var Acc):\n    \"\"\"Bump.\n\n    a: the accumulator.\n    \"\"\"\n    a.add(n=5)\n\ndef make() -> Acc:\n    \"\"\"Make.\n\n    returns: an accumulator.\n    \"\"\"\n    return Acc(100)\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var b = Box(7)\n    print(b.get(0), b.get(0, use=false), b.get(use=false, fallback=3))\n    var a = Acc(total=0)\n    a.add()\n    a.twice()\n    bump(a)\n    print(a.total)\n    print(Square(3).area(), Square(2).area(scale=5))\n    var m = make()\n    m.add(n=2)\n    print(m.total)\n";

    #[test]
    fn method_calls_take_defaults_and_keywords_in_every_mode() {
        let expected = "7 0 3\n18\n9 20\n102\n";
        assert_eq!(mir_output(METHOD_FORMS_SRC), expected);
        let (out, err, code) = compile_and_run("methodforms", METHOD_FORMS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("methodforms", METHOD_FORMS_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
    }

    /// `list(it)` / `set(it)` build from the elements of one iterable;
    /// several arguments are a checker error suggesting the literal.
    const CTOR_SRC: &str = "\"\"\"Constructors.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var d: dict[str, int] = {\"x\": 1, \"y\": 2}\n    var e: list[int] = list()\n    print(list(range(3)), set([1, 1, 2]), list(\"ab\"), list(d.keys()), set(\"abca\"), e, len(set()))\n    var xs: list[int] = [3, 1]\n    var ys = list(xs)\n    ys.append(9)\n    print(xs, ys, list((4, 5)))\n";

    #[test]
    fn list_and_set_take_one_iterable() {
        let expected = "[0, 1, 2] {1, 2} [a, b] [x, y] {a, b, c} [] 0\n[3, 1] [3, 1, 9] [4, 5]\n";
        assert_eq!(mir_output(CTOR_SRC), expected);
        let (out, err, code) = compile_and_run("ctor", CTOR_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let (out, err, code) = compile_release_and_run("ctor", CTOR_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, expected);
        let bad = "def main():\n    print(list(1, 2))\n";
        let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(bad).unwrap()).unwrap()).unwrap();
        let err = crate::check::check(&hir).unwrap_err();
        assert!(err.message.contains("takes one iterable"), "{}", err.message);
    }

    /// Dicts and sets of scalars store raw payloads: filling, reading,
    /// updating, membership and iteration allocate no int boxes beyond
    /// the printed results; a float key finds the equal int key, an int
    /// value promotes into a float dict; equality, display, keys(),
    /// values() and items() match the interpreter.
    const RAW_DICT_SRC: &str = "\"\"\"Scalar dicts and sets.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var counts: dict[int, int] = {}\n    for i in range(20000):\n        counts[i * 3] = i\n    var total = 0\n    for i in range(20000):\n        counts[i * 3] += 1\n        total += counts[i * 3]\n        if counts.contains(i * 3 + 1):\n            total += 1000000\n        if i * 3 in counts:\n            total += 1\n    var seen: set[int] = set()\n    for i in range(20000):\n        seen.add(i % 5000)\n    var ks = 0\n    for k in counts:\n        ks += k % 2\n    var small: dict[int, float] = {1: 0.5, 2: 1.5}\n    small[3] = 2.5\n    var other: dict[int, float] = {2: 1.5, 1: 0.5, 3: 2.5}\n    var ch: set[char] = set(\"hello\")\n    print(total, len(counts), len(seen), ks, small, small == other, small.keys(), small.values(), small.items(), 'l' in ch, len(ch))\n";

    #[test]
    fn scalar_dicts_and_sets_store_raw_payloads() {
        let expected = mir_output(RAW_DICT_SRC);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_rawdict{}", std::process::id(), release as u8));
            if release {
                compile_release(RAW_DICT_SRC, &out).expect("compile failed");
            } else {
                compile(RAW_DICT_SRC, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, expected, "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let ints: i64 = allocated.split_whitespace().find_map(|w| w.strip_prefix("int=").and_then(|n| n.parse().ok())).unwrap_or(0);
            assert!(ints < 100, "release={}: {}", release, allocated);
        }
    }

    /// Enums of known layout cross calls, locals and matches as a tag and
    /// payload words (typed MIR, milestone 2): examples/layouts.pat
    /// allocates no enum box. A ratchet: the count may only go down, to 0.
    const ENUM_BOXES_LEFT: i64 = 0;

    #[test]
    fn enums_of_known_layout_allocate_no_box() {
        let src = include_str!("../../examples/layouts.pat");
        let expected = mir_output(src);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_layouts{}", std::process::id(), release as u8));
            if release {
                compile_release(src, &out).expect("compile failed");
            } else {
                compile(src, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, expected, "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let enums: i64 = allocated.split_whitespace().find_map(|w| w.strip_prefix("enum=").and_then(|n| n.parse().ok())).unwrap_or(0);
            assert!(enums <= ENUM_BOXES_LEFT, "release={}: {}", release, allocated);
            // tuples of scalars are their fields (milestone 5)
            let tuples: i64 = allocated.split_whitespace().find_map(|w| w.strip_prefix("tuple=").and_then(|n| n.parse().ok())).unwrap_or(0);
            assert!(tuples == 0, "release={}: {}", release, allocated);
        }
    }

    /// Generic code is compiled per instance (typed MIR, milestone 3): a
    /// type parameter at an `int`, a `float` or an enum's layout costs no
    /// box. examples/generic_layouts.pat runs its generic forms 1000
    /// times; the boxes it allocates are its printed values (a print is a
    /// dynamic edge), the same for any number of iterations.
    #[test]
    fn generic_instances_allocate_no_scalar_or_enum_box() {
        let src = include_str!("../../examples/generic_layouts.pat");
        let expected = mir_output(src);
        for release in [false, true] {
            let dir = std::env::temp_dir();
            let out = dir.join(format!("pat_codegen_test_{}_generic_layouts{}", std::process::id(), release as u8));
            if release {
                compile_release(src, &out).expect("compile failed");
            } else {
                compile(src, &out).expect("compile failed");
            }
            let (stdout, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            assert_eq!(stdout, expected, "release={} stderr={}", release, stderr);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            let count = |tag: &str| -> i64 {
                allocated.split_whitespace().find_map(|w| w.strip_prefix(tag).and_then(|n| n.parse().ok())).unwrap_or(0)
            };
            assert!(count("enum=") == 0 && count("int=") <= 1 && count("float=") <= 4, "release={}: {}", release, allocated);
        }
    }

    /// `patc --lib`: a static library whose exported functions a C
    /// program links and calls (the C-ABI wrappers; pat_ensure_init runs
    /// the registrations on the first entry).
    #[test]
    fn export_to_c_static_library() {
        let src = include_str!("../../examples/ffi.pat");
        let dir = std::env::temp_dir();
        let tag = format!("{}_{}", std::process::id(), "exportlib");
        let lib = dir.join(format!("libpat_{}.a", tag));
        let opts = BuildOptions { lib: true, ..Default::default() };
        compile_with(src, &lib, &opts).expect("library build failed");
        let c_src = dir.join(format!("pat_{}_use.c", tag));
        std::fs::write(
            &c_src,
            "#include <stdio.h>\nlong long pat_answer(void);\ndouble pat_scale(double x, long long k);\nint main(void) { printf(\"%lld %.1f\\n\", pat_answer(), pat_scale(1.5, 4)); return 0; }\n",
        )
        .unwrap();
        let exe = dir.join(format!("pat_{}_use", tag));
        let status = std::process::Command::new(host_cc())
            // a static library leaves the runtime's libraries to this link
            .args(["-pthread", &c_src.to_string_lossy(), &lib.to_string_lossy()])
            .args(if cfg!(windows) { &["-lbcrypt", "-lws2_32", "-lcrypt32"][..] } else { &["-lm", "-lz"] })
            .args(["-o", &exe.to_string_lossy()])
            .status()
            .expect("cannot run cc");
        assert!(status.success(), "linking the C program against the pat library failed");
        let output = std::process::Command::new(&exe).output().expect("cannot run the C program");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), "42 6.0");
        for f in [&lib, &c_src, &exe] {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_file(format!("{}.prog.o", lib.display()));
        let _ = std::fs::remove_file(format!("{}.core.o", lib.display()));
    }

    /// `patc --pymodule`: a CPython extension module whose functions are
    /// the exports; imported and called from python3. Skipped (with a
    /// note) when python3-config is not installed.
    #[test]
    fn export_to_python_module() {
        if Command::new("python3-config").arg("--includes").output().map(|o| !o.status.success()).unwrap_or(true) {
            eprintln!("skipped: python3-config not available");
            return;
        }
        let src = include_str!("../../examples/ffi.pat");
        let dir = std::env::temp_dir().join(format!("pat_pymod_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("demo.so");
        let opts = BuildOptions { pymodule: true, ..Default::default() };
        compile_with(src, &out, &opts).expect("extension build failed");
        let code = format!(
            "import sys; sys.path.insert(0, {:?}); import demo; print(demo.pat_answer(), demo.pat_scale(1.5, 4))",
            dir.to_string_lossy()
        );
        let output = std::process::Command::new("python3").args(["-c", &code]).output().expect("cannot run python3");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), "42 6.0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--pymodule` with fixed-width types: a Python int crosses checked
    /// against the declared width (OverflowError outside it), results
    /// come back as Python ints and floats.
    #[test]
    fn python_module_fixed_widths() {
        if Command::new("python3-config").arg("--includes").output().map(|o| !o.status.success()).unwrap_or(true) {
            eprintln!("skipped: python3-config not available");
            return;
        }
        let src = "\"\"\"Widths.\"\"\"\n\n\nexport def inc8(x: uint8) -> uint8:\n    \"\"\"Add one.\n\n    x: a byte\n    returns: the next\n    \"\"\"\n    return x + 1\n\n\nexport def big(x: uint64) -> uint64:\n    \"\"\"Shift.\n\n    x: a word\n    returns: x << 1\n    \"\"\"\n    return x << 1\n\n\nexport def neg(x: int16) -> int32:\n    \"\"\"Negate.\n\n    x: a short\n    returns: its negation\n    \"\"\"\n    return -int32(x)\n\n\nexport def third(x: float32) -> float32:\n    \"\"\"A third.\n\n    x: a float\n    returns: x / 3\n    \"\"\"\n    return x / 3.0\n";
        let dir = std::env::temp_dir().join(format!("pat_pywidths_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("widths.so");
        let opts = BuildOptions { pymodule: true, ..Default::default() };
        compile_with(src, &out, &opts).expect("extension build failed");
        let code = format!(
            "import sys; sys.path.insert(0, {:?}); import widths as w\nprint(w.inc8(41), w.big(2**62), w.neg(-32768), round(w.third(1.0), 6))\nfor f, v in [(w.inc8, 256), (w.inc8, -1), (w.big, -1), (w.neg, 40000)]:\n    try:\n        f(v)\n    except OverflowError:\n        print('overflow')",
            dir.to_string_lossy()
        );
        let output = std::process::Command::new("python3").args(["-c", &code]).output().expect("cannot run python3");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "42 9223372036854775808 32768 0.333333\noverflow\noverflow\noverflow\noverflow\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--pymodule` with ndarray parameters and results, in both
    /// backends: an argument is any C-contiguous buffer of the element
    /// type and rank (array.array here), borrowed — a `var` one written in
    /// place, a read-only one refused for it — and a result is a new
    /// NumPy array (checked where python3 has numpy).
    #[test]
    fn python_module_numpy_arrays() {
        if Command::new("python3-config").arg("--includes").output().map(|o| !o.status.success()).unwrap_or(true) {
            eprintln!("skipped: python3-config not available");
            return;
        }
        let src = "\"\"\"Arrays.\"\"\"\n\n\nexport def total(x: ndarray[float, 1]) -> float:\n    \"\"\"The sum.\n\n    x: the values\n    returns: their sum\n    \"\"\"\n    return x.sum()\n\n\nexport def bump(x: var ndarray[int32, 1]) -> none:\n    \"\"\"Add one to each, in place.\n\n    x: the values\n    \"\"\"\n    for i in range(len(x)):\n        x[i] += 1\n\n\nexport def col(x: ndarray[float, 2], j: int) -> ndarray[float, 1]:\n    \"\"\"A column.\n\n    x: the values\n    j: the column\n    returns: a copy of column j\n    \"\"\"\n    return x[:, j].clone()\n";
        let numpy = Command::new("python3").args(["-c", "import numpy"]).output().map(|o| o.status.success()).unwrap_or(false);
        for release in [false, true] {
            let dir = std::env::temp_dir().join(format!("pat_pyarrays_{}_{}", std::process::id(), release));
            std::fs::create_dir_all(&dir).unwrap();
            let out = dir.join("arrs.so");
            let opts = BuildOptions { pymodule: true, ..Default::default() };
            if release {
                compile_release_with(src, &out, &opts).expect("extension build failed");
            } else {
                compile_with(src, &out, &opts).expect("extension build failed");
            }
            let mut code = format!(
                "import sys, array; sys.path.insert(0, {:?}); import arrs as m\nprint(m.total(array.array('d', [1.0, 2.5, 3.0])))\nb = array.array('i', [0, 5, 9])\nm.bump(b); m.bump(b); print(b.tolist())\nfor f, v in [(m.total, array.array('q', [1])), (m.total, memoryview(array.array('d', [1.0] * 4)).cast('B').cast('d', (2, 2))), (m.total, [1.0]), (m.bump, memoryview(bytes(8)).cast('i'))]:\n    try:\n        f(v)\n    except (TypeError, ValueError) as e:\n        print(type(e).__name__, e)\n",
                dir.to_string_lossy()
            );
            if numpy {
                code.push_str("import numpy as np\nc = m.col(np.array([[1.0, 2.0], [3.0, 4.0]]), 1)\nprint(type(c).__name__, c.dtype, c.tolist())\n");
            }
            let output = std::process::Command::new("python3").args(["-c", &code]).output().expect("cannot run python3");
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let mut want = "6.5\n[2, 7, 11]\n\
                TypeError x: expected elements of dtype float64 for ndarray[float, 1], got format 'q' of 8 bytes\n\
                TypeError x: expected 1 dimensions for ndarray[float, 1], got 2\n\
                TypeError x: expected a C-contiguous array for ndarray[float, 1] (np.ascontiguousarray(x, dtype=np.float64) makes one), got list\n\
                ValueError x: the array is read-only (a var ndarray[int32, 1] is written in place)\n"
                .to_string();
            if numpy {
                want.push_str("ndarray float64 [2.0, 4.0]\n");
            }
            assert_eq!(String::from_utf8_lossy(&output.stdout), want);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Printing, `str(x)`, f-strings and string `+` are Pat at the values'
    /// static types (typed MIR, milestone 7): examples/formatting.pat,
    /// which has a formatter for every value it prints, calls no runtime
    /// display, string `+` or print function, and prints as the
    /// interpreter does in both backends.
    #[test]
    fn formatting_calls_no_runtime_display() {
        let src = include_str!("../../examples/formatting.pat");
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let calls: Vec<&str> = ir.lines().filter(|l| l.contains("call ")).collect();
        for f in ["@pat_display(", "@pat_add(", "@pat_print", "@pat_eprint", "@pat_println("] {
            assert!(!calls.iter().any(|l| l.contains(f)), "the IR calls {}", f);
        }
        let expected = mir_output(src);
        let (out, err, code) = compile_and_run("formatting", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
        let (out, err, code) = compile_release_and_run("formatting", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
    }

    /// Loops over lists and dicts in Pat (typed MIR, milestone 11):
    /// examples/loops.pat's loops read their collections through the
    /// runtime library (no runtime iteration call: `pat_iter_len`,
    /// `pat_iter_get`), a dict's pairs in place, and print as the
    /// interpreter does in both backends.
    #[test]
    fn loops_call_no_runtime_iteration() {
        let src = include_str!("../../examples/loops.pat");
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        for line in ir.lines().filter(|l| l.contains("call ")) {
            for f in ["@pat_iter_len(", "@pat_iter_get(", "@__dict_items"] {
                assert!(!line.contains(f), "the IR calls {}: {}", f, line);
            }
        }
        let expected = mir_output(src);
        let (out, err, code) = compile_and_run("loops", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
        let (out, err, code) = compile_release_and_run("loops", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
    }

    /// String literals, string indexing, `char(n)`, box globals and class
    /// fields without runtime calls (typed MIR, milestone 10): pystone's
    /// procedures call none of the runtime functions those took (the
    /// unset-global error path aside), and the strings it allocates do not
    /// depend on its loop count (a literal is made once), in both
    /// backends.
    #[test]
    fn pystone_procedures_call_no_field_global_or_literal_helper() {
        let src = include_str!("../../examples/pystone.pat");
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let mut function = String::new();
        for line in ir.lines() {
            if let Some(rest) = line.strip_prefix("define ") {
                function = rest.split('@').nth(1).unwrap_or("").split('(').next().unwrap_or("").to_string();
            }
            let hot = function.starts_with("Proc") || function.starts_with("Func") || function == "Record__copy";
            if !hot || !line.contains("call ") {
                continue;
            }
            for f in ["@pat_box_str(", "@pat_global_get_i(", "@pat_field_get_i(", "@pat_field_set_i(", "@pat_field_get_raw(", "@pat_field_set_raw(", "@pat_char_of_int(", "@pat_index_get_i("] {
                assert!(!line.contains(f), "{} calls {}", function, f);
            }
        }
        let strings = |loops: &str, release: bool| -> String {
            let src = src.replace("LOOPS = 50_000", &format!("LOOPS = {}", loops));
            let out = std::env::temp_dir().join(format!("pat_codegen_test_{}_pystone{}{}", std::process::id(), loops, release as u8));
            if release {
                compile_release(&src, &out).expect("compile failed");
            } else {
                compile(&src, &out).expect("compile failed");
            }
            let (_, stderr, _) = run_with_memstats(&out);
            let _ = std::fs::remove_file(&out);
            let allocated = stderr.lines().find(|l| l.starts_with("boxes allocated:")).unwrap_or("").to_string();
            allocated.split_whitespace().find(|w| w.starts_with("str=")).unwrap_or("str=0").to_string()
        };
        for release in [false, true] {
            assert_eq!(strings("50_000", release), strings("100_000", release), "release={}", release);
        }
    }

    /// Comparisons and copies at the values' static types (typed MIR,
    /// milestone 9): examples/comparisons.pat calls no runtime
    /// comparison, membership test, method dispatch or truthiness (the
    /// library's instances at `Any`, `*___`, are the boxed values'
    /// fallback every program has), and prints as the interpreter.
    #[test]
    fn comparisons_call_no_runtime_dispatch() {
        let src = include_str!("../../examples/comparisons.pat");
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let mut function = String::new();
        for line in ir.lines() {
            if let Some(rest) = line.strip_prefix("define ") {
                function = rest.split('@').nth(1).unwrap_or("").split('(').next().unwrap_or("").to_string();
            }
            if function.ends_with("___") || !line.contains("call ") {
                continue;
            }
            for f in ["@pat_eq(", "@pat_ne(", "@pat_lt(", "@pat_le(", "@pat_gt(", "@pat_ge(", "@pat_contains(", "@pat_call_method(", "@pat_truthy("] {
                assert!(!line.contains(f), "{} calls {}", function, f);
            }
        }
        let expected = mir_output(src);
        let (out, err, code) = compile_and_run("comparisons", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
        let (out, err, code) = compile_release_and_run("comparisons", src);
        assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
    }

    /// A comparison chain compiles at every type a single comparison
    /// does (fixed bug: a chain on an int32 stopped at "chained
    /// comparisons not supported"). Each operand is evaluated once, left
    /// to right, none after a false comparison; a chain on fixed-width
    /// numbers calls no runtime comparison; both compiled modes print
    /// what the interpreter prints. tests/data/chains holds the matrix of
    /// types, and tests/pat_cli.rs runs it in the four modes.
    #[test]
    fn comparison_chains_compile_like_the_interpreter() {
        let src = r#""""Chains."""


def f(tag: str, v: int32) -> int32:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(tag)
    return v


def main():
    """Chains on an int32."""
    var xs: list[int32] = [int32(5), int32(50)]
    for x in xs:
        if 0 < x < 10:
            print("in", x)
        else:
            print("out", x)
    print(f("a", 1) < f("b", 2) <= f("c", 2) < f("d", 9))
    print(f("a", 5) < f("b", 2) < f("c", 4))
"#;
        // the chain on int32 is native: no runtime comparison
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let mut function = String::new();
        for line in ir.lines() {
            if let Some(rest) = line.strip_prefix("define ") {
                function = rest.split('@').nth(1).unwrap_or("").split('(').next().unwrap_or("").to_string();
            }
            if function.ends_with("___") || !line.contains("call ") {
                continue;
            }
            for r in ["@pat_eq(", "@pat_ne(", "@pat_lt(", "@pat_le(", "@pat_gt(", "@pat_ge("] {
                assert!(!line.contains(r), "{} calls {}", function, r);
            }
        }
        // strings, through the runtime's comparison
        let strings = format!("{}    var s = \"mid\"\n    print(\"a\" < s < \"z\", \"a\" < s < \"b\", s == \"mid\" == s)\n", src);
        for (name, src) in [("chains", src), ("chains_str", strings.as_str())] {
            let expected = mir_output(src);
            assert!(expected.starts_with("in 5\nout 50\n"), "{}", expected);
            let (out, err, code) = compile_and_run(name, src);
            assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
            let (out, err, code) = compile_release_and_run(name, src);
            assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
        }
    }

    /// The error channel by layout (typed MIR, milestone 8): a function
    /// or method that declares `throws` returns a Result aggregate, and
    /// `raise`, `return`, a call's propagation, `try` and `except` work
    /// on its tag. In examples/errors.pat and examples/errors_layout.pat
    /// only the dynamic edges build or test a Result box: the
    /// trampolines (`*__t`) and `main`. Both print as the interpreter.
    #[test]
    fn the_error_channel_builds_no_result_box() {
        for (name, src) in [("errors", include_str!("../../examples/errors.pat")), ("errors_layout", include_str!("../../examples/errors_layout.pat"))] {
            let lowered = lower_to_mir(src).expect("lower");
            let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
            let mut function = String::new();
            for line in ir.lines() {
                if let Some(rest) = line.strip_prefix("define ") {
                    function = rest.split('@').nth(1).unwrap_or("").split('(').next().unwrap_or("").to_string();
                }
                if function.ends_with("__t") || function == "pat_user_main" || function == "pat_main" || !line.contains("call ") {
                    continue;
                }
                for f in ["@pat_result_ok(", "@pat_result_err(", "@pat_result_is_err(", "@pat_unwrap_or_pass("] {
                    assert!(!line.contains(f), "{}: {} calls {}", name, function, f);
                }
            }
            let expected = mir_output(src);
            let (out, err, code) = compile_and_run(name, src);
            assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
            let (out, err, code) = compile_release_and_run(name, src);
            assert_eq!((code, out.as_str()), (0, expected.as_str()), "{}", err);
        }
    }

    /// simd arithmetic compiles to vector instructions: the LLVM IR of a
    /// float32 x 4 product and sum holds a vector multiply and an
    /// ordered vector reduction, not a lane loop.
    #[test]
    fn simd_lowers_to_vector_instructions() {
        let src = "\"\"\"V.\"\"\"\n\n\ndef dot(a: simd[float32, 4], b: simd[float32, 4]) -> float32:\n    \"\"\"Dot.\n\n    a: one\n    b: another\n    returns: the dot product\n    \"\"\"\n    return (a * b + a).sum()\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: simd[float32, 4] = simd([1.0, 2.0, 3.0, 4.0])\n    print(dot(a, a))\n";
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        assert!(ir.contains("fmul <4 x float>"), "{}", ir);
        assert!(ir.contains("fadd <4 x float>"), "{}", ir);
        assert!(ir.contains("@llvm.vector.reduce.fadd.v4f32(float -0.0"), "{}", ir);
        let (out, err, code) = compile_release_and_run("simdvec", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, "40.0\n");
    }

    /// The shifts and integer division of a simd are vector
    /// instructions (by a scalar count, by a vector of counts; a
    /// division by a scalar and by lanes), their panics a test of the
    /// operands and a scalar runtime call on the cold path: no simd box,
    /// no boxed operator.
    #[test]
    fn simd_shifts_and_division_are_vector_instructions() {
        let src = "\"\"\"V.\"\"\"\n\n\ndef mix(x: simd[uint32, 4], a: simd[uint32, 4], s: simd[int16, 8], d: simd[int16, 8]) -> uint32:\n    \"\"\"Mix.\n\n    x: words\n    a: counts\n    s: halves\n    d: divisors\n    returns: a lane\n    \"\"\"\n    var y = ((x << 7) | (x >> 25)) ^ (x << a) ^ (x >> a) ^ (x / 3) ^ (x / a)\n    var t = (s >> 3) + (s << d) + s / d + s / int16(-1)\n    y <<= 1\n    return y[0] + uint32(t[1] & int16(127))\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var x: simd[uint32, 4] = simd([1, 2, 3, 4])\n    var s: simd[int16, 8] = simd(int16(-300))\n    var d: simd[int16, 8] = simd(int16(2))\n    print(mix(x, x, s, d))\n";
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let body = ir.split("define").find(|f| f.contains("@mix$pat(")).unwrap_or("");
        for op in ["shl <4 x i32>", "lshr <4 x i32>", "udiv <4 x i32>", "ashr <8 x i16>", "shl <8 x i16>", "sdiv <8 x i16>"] {
            assert!(body.contains(op), "{}: {}", op, body);
        }
        assert!(!body.contains("pat_simd") && !body.contains("@pat_shl(") && !body.contains("@pat_div(") && !body.contains("@pat_shr("), "{}", body);
        let (out, err, code) = compile_release_and_run("simdshift", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, mir_output(src));
    }

    /// A simd of any width is vector instructions in a release build: a
    /// loop over 256- and 512-bit vectors (simd[float, 4] through a
    /// pointer, simd[uint32, 8], simd[uint64, 4], simd[float, 8]) and a
    /// 32-bit one (simd[uint8, 4]) holds LLVM vectors of those widths, no
    /// simd box and no runtime call.
    #[test]
    fn simd_of_any_width_is_vector_instructions() {
        let src = "\"\"\"W.\"\"\"\n\n\ndef run(a: ptr[simd[float, 4]], x: ptr[simd[float, 4]], w: simd[uint32, 8], q: simd[uint64, 4], f: simd[float, 8], b: simd[uint8, 4], n: int) -> float:\n    \"\"\"Wide and narrow vectors in a loop.\n\n    a: accumulators\n    x: inputs\n    w: words\n    q: quads\n    f: floats\n    b: bytes\n    n: rounds\n    returns: a checksum\n    \"\"\"\n    var acc = a\n    var v = w\n    var u = q\n    var g = f\n    var c = b\n    unsafe:\n        for k in range(n):\n            acc[0] = acc[0] + x[0] * 1.5\n            acc[1] += x[1]\n            v = ((v << 13) | (v >> 19)) ^ w\n            u = (u >> 7) + q.shift_lanes(k % 3)\n            g = g.maximum(f * 0.5) - f.shift_lanes(1)\n            c = c.saturating_add(b) ^ (c >> 1)\n        return acc[0].sum() + acc[1].sum() + float(v.max()) + float(u[1] & 255) + g.min() + float(c.sum()) + (1.0 if v == w else 0.0)\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        var a: ptr[simd[float, 4]] = alloc(2)\n        var x: ptr[simd[float, 4]] = alloc(2)\n        a[0] = simd(0.0)\n        a[1] = simd(0.0)\n        x[0] = simd([1.0, 2.0, 3.0, 4.0])\n        x[1] = simd(0.25)\n        var w: simd[uint32, 8] = simd([1, 2, 3, 4, 5, 6, 7, 8])\n        var q: simd[uint64, 4] = simd([9, 10, 11, 12])\n        var f: simd[float, 8] = simd([1.0, -2.0, 3.0, -4.0, 5.0, -6.0, 7.0, -8.0])\n        var b: simd[uint8, 4] = simd([1, 2, 3, 250])\n        print(run(a, x, w, q, f, b, 1000))\n        a.free()\n        x.free()\n";
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let body = ir.split("define").find(|f| f.contains("@run$pat(")).unwrap_or("");
        for op in ["fmul <4 x double>", "load <4 x double>", "store <4 x double>", "shl <8 x i32>", "lshr <8 x i32>", "lshr <4 x i64>", "add <4 x i64>", "fsub <8 x double>", "fcmp ogt <8 x double>", "@llvm.uadd.sat.v4i8", "lshr <4 x i8>"] {
            assert!(body.contains(op), "{}: {}", op, body);
        }
        assert!(!body.contains("pat_simd") && !body.contains("pat_call_method") && !body.contains("@pat_shl(") && !body.contains("@pat_add("), "{}", body);
        let (out, err, code) = compile_release_and_run("simdwide", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, mir_output(src));
    }

    /// A one-lane simd's signed division divides signed on wasm32 too:
    /// the IR divides its lane (LLVM's wasm32 backend lowers a `<1 x i8>`
    /// or `<1 x i16>` sdiv as an unsigned division of the zero-extended
    /// lanes); a wider vector's division stays a vector `sdiv`.
    #[test]
    fn one_lane_simd_division_is_its_lane() {
        let src = "\"\"\"D.\"\"\"\n\n\ndef q(a: simd[int16, 1], b: simd[int16, 1], c: simd[int8, 2], d: simd[int8, 2]) -> int:\n    \"\"\"Q.\n\n    a: a\n    b: b\n    c: c\n    d: d\n    returns: r\n    \"\"\"\n    return int((a / b)[0]) + int((c / d)[1])\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: simd[int16, 1] = simd([int16(32681)])\n    var b: simd[int16, 1] = simd([int16(-6)])\n    var c: simd[int8, 2] = simd([int8(100), int8(-100)])\n    var d: simd[int8, 2] = simd([int8(-6), int8(7)])\n    print(q(a, b, c, d))\n";
        let lowered = lower_to_mir(src).expect("lower");
        let ir = llvmir::compile_module_ll(&lowered.mir).expect("ir");
        let body = ir.split("define").find(|f| f.contains("@q$pat(")).unwrap_or("");
        assert!(body.contains("sdiv i16") && !body.contains("sdiv <1 x i16>") && body.contains("sdiv <2 x i8>"), "{}", body);
        assert_eq!(mir_output(src), "-5460\n");
    }

    /// The simd example compiles with Cranelift for x86-64 and for
    /// aarch64 whatever the host: every vector instruction it uses has a
    /// lowering on both (SSE lacks some lane operations — a byte
    /// product, 32- and 64-bit saturation — which the translator does
    /// lane by lane).
    #[test]
    fn simd_compiles_with_cranelift_for_both_isas() {
        use cranelift_codegen::settings::Configurable;
        let lanes = "\"\"\"L.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a: simd[int32, 4] = simd([1, -2, 2147483647, -2147483647])\n    var b: simd[uint8, 16] = simd(uint8(7))\n    var c: simd[int, 2] = simd([5, -5])\n    var u: simd[uint64, 2] = simd(uint64(9))\n    print(a.saturating_add(a), a.saturating_sub(a.shift_lanes(1)), b * b, c.maximum(c.shift_lanes(1)), u.saturating_sub(u.shift_lanes(1)))\n";
        for src in [include_str!("../../examples/simd.pat"), include_str!("../../examples/simd_lanes.pat"), lanes] {
            let lowered = lower_to_mir(src).expect("lower");
            let (lm, _) = crate::lir::lower::lower_module(&lowered.mir, None).expect("lir");
            for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
                let mut flags = cranelift_codegen::settings::builder();
                flags.set("opt_level", "speed").unwrap();
                flags.set("is_pic", "true").unwrap();
                let isa = cranelift_codegen::isa::lookup(triple.parse().unwrap()).unwrap().finish(cranelift_codegen::settings::Flags::new(flags)).unwrap();
                let builder = cranelift_object::ObjectBuilder::new(isa, "t", cranelift_module::default_libcall_names()).unwrap();
                let mut om = cranelift_object::ObjectModule::new(builder);
                crate::lir::to_clif::translate(&mut om, &lm).unwrap_or_else(|e| panic!("{}: {}", triple, e));
            }
        }
    }

    /// Is python3 (>= 3.12) available for the embedding tests?
    fn python_available() -> bool {
        std::process::Command::new("python3")
            .args(["-c", "import sys; sys.exit(0 if sys.version_info >= (3, 12) else 1)"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// std.python in BOTH backends: examples/python.pat — libpython loaded
    /// at run time, statements and expressions, Python errors as
    /// ValueError. Skipped without python3 >= 3.12.
    const PYTHON_OUT: &str = "43\n[0, 1, 4, 9]\napple, pear\n84\npython raised: division by zero\npython raised: No module named 'nosuchmodule'\n";

    #[test]
    #[cfg_attr(windows, ignore = "std.python: not supported on Windows yet")]
    fn cranelift_embed_python() {
        if !python_available() {
            eprintln!("skipped: python3 >= 3.12 not available");
            return;
        }
        let src = include_str!("../../examples/python.pat");
        let (out, err, code) = compile_and_run("python", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, PYTHON_OUT);
    }

    #[test]
    #[cfg_attr(windows, ignore = "std.python: not supported on Windows yet")]
    fn release_embed_python() {
        if !python_available() {
            eprintln!("skipped: python3 >= 3.12 not available");
            return;
        }
        let src = include_str!("../../examples/python.pat");
        let (out, err, code) = compile_release_and_run("python", src);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, PYTHON_OUT);
    }

    /// The Display trait in BOTH backends: a class and an enum print
    /// through their `fmt` (in containers, f-strings and `str()`); a
    /// class without an impl keeps the structural display.
    const DISPLAY_SRC: &str = "\"\"\"Display: custom printing through fmt, structural otherwise.\"\"\"\n\n@copy\nclass Point:\n    \"\"\"A point.\n\n    x: the horizontal coordinate.\n    y: the vertical coordinate.\n    \"\"\"\n    x: int\n    y: int\n\n    @trait(Display)\n    def fmt(self) -> str:\n        \"\"\"Print as (x, y).\n\n        returns: the coordinates in parentheses.\n        \"\"\"\n        return \"(\" + str(self.x) + \", \" + str(self.y) + \")\"\n\nclass Plain:\n    \"\"\"A class without a Display impl.\n\n    v: a value.\n    \"\"\"\n    v: int\n\nenum Light:\n    \"\"\"A traffic light.\n\n    Red: stop.\n    Green: go.\n    \"\"\"\n    Red\n    Green\n\n    @trait(Display)\n    def fmt(self) -> str:\n        \"\"\"Lower-case names.\n\n        returns: red or green.\n        \"\"\"\n        match self:\n            case Red:\n                return \"red\"\n            case Green:\n                return \"green\"\n\ndef main():\n    \"\"\"Custom display nests inside containers and f-strings.\"\"\"\n    var p = Point(1, 2)\n    print(p, [p, Point(3, 4)], (p, 5))\n    print(f\"at {p} and {Green}\", str(Red))\n    print(Plain(7), [Plain(8)])\n    var d = {\"a\": p}\n    print(d)\n";

    const DISPLAY_OUT: &str = "(1, 2) [(1, 2), (3, 4)] ((1, 2), 5)\nat (1, 2) and green red\nPlain(v = 7) [Plain(v = 8)]\n{a: (1, 2)}\n";

    #[test]
    fn cranelift_display_trait() {
        let (out, err, code) = compile_and_run("display", DISPLAY_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, DISPLAY_OUT);
    }

    #[test]
    fn release_display_trait() {
        let (out, err, code) = compile_release_and_run("display", DISPLAY_SRC);
        assert_eq!(code, 0, "{}", err);
        assert_eq!(out, DISPLAY_OUT);
    }

    /// Tuples order lexicographically in every mode (spec/types.md):
    /// the first unequal items decide.
    const TUPLE_ORD_SRC: &str = r#""""Tuples order lexicographically."""

def main():
    """Run."""
    print((1, 2) < (1, 3), (1, 2) < (1, 2), (1, 2) <= (1, 2), (2, 0) > (1, 9))
    print((1, 2) >= (1, 2), ("a", 1) < ("b", 0), ("b", 1) < ("b", 2), ("b", 2) > ("b", 1))
    print(((1, 2), 3) < ((1, 3), 0), (1.5, 'a') < (1.5, 'b'))
    var pairs = [(2, "b"), (1, "z"), (2, "a")]
    var best = pairs[0]
    for p in pairs:
        if p < best:
            best = p
    print(best)
"#;

    #[test]
    fn tuples_order_lexicographically() {
        let want = "true false true true\ntrue true true true\ntrue true\n(1, z)\n";
        assert_eq!(typed_interp_output(TUPLE_ORD_SRC), want);
        let (out, _, code) = compile_and_run("tupleord", TUPLE_ORD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("tupleord", TUPLE_ORD_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// `dict.remove` / `clear`, `set.remove` / `clear`, `str.reversed`:
    /// the order kept, a removed key put back last, every key reachable
    /// after many removals, each removed value dropped once.
    const REMOVE_SRC: &str = r#""""Removal."""

class Res:
    """A resource.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

def main():
    """Run."""
    var d: dict[str, int] = {"a": 1, "b": 2, "c": 3}
    print(d.remove("a"), d.remove("a"), d)
    d["a"] = 4
    print(d.keys(), d.items())
    var r: dict[int, Res] = {1: Res(1), 2: Res(2), 3: Res(3)}
    r.remove(2)
    print("removed", len(r))
    match r.remove(1):
        case Some(x):
            print("got", x.n)
        case None:
            pass
    r.clear()
    print("cleared", len(r))
    r[5] = Res(5)
    var m: dict[int, int] = {}
    for i in range(2000):
        m[i * 3] = i
    for i in range(2000):
        if i % 5 != 0:
            m.remove(i * 3)
    var hits = 0
    for i in range(2000):
        if (i * 3) in m and m[i * 3] == i:
            hits += 1
    print(len(m), hits, m.keys()[1])
    var s: set[str] = {"x", "y", "z"}
    print(s.remove("y"), s.remove("y"), s)
    s.add("y")
    s.clear()
    s.add("w")
    print(s, "x" in s, "héllo".reversed(), "".reversed())
"#;

    #[test]
    fn dicts_and_sets_remove_in_order() {
        let want = "Some(1) None {b: 2, c: 3}\n[b, c, a] [(b, 2), (c, 3), (a, 4)]\ndrop 2\nremoved 2\ngot 1\ndrop 3\ncleared 0\n400 400 15\ntrue false {x, z}\n{w} false olléh \ndrop 1\ndrop 5\n";
        assert_eq!(typed_interp_output(REMOVE_SRC), want);
        let (out, _, code) = compile_and_run("remove", REMOVE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("remove", REMOVE_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A list or dict literal holding `Some(<class value>)` elements
    /// releases them at the end (every element dropped once, in the
    /// containers' reverse order).
    const SOME_LITERAL_SRC: &str = r#""""Literals of Some(class) release their values."""

class Task:
    """A task.

    n: its number.
    """

    n: int

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

def main():
    """Run."""
    var xs: list[Option[Task]] = [Some(Task(2)), None]
    print(len(xs))
    var ys: list[Option[Task]] = [None, Some(Task(3))]
    print(len(ys))
    var d: dict[int, Option[Task]] = {1: Some(Task(4))}
    print(len(d))
    var o: Option[Task] = Some(Task(5))
    var ws: list[Option[Task]] = [move o]
    print(len(ws))
    print("end")
"#;

    #[test]
    fn literals_of_some_release_their_values() {
        let want = "2\n2\n1\n1\nend\ndrop 5\ndrop 4\ndrop 3\ndrop 2\n";
        assert_eq!(typed_interp_output(SOME_LITERAL_SRC), want);
        let (out, _, code) = compile_and_run("someliteral", SOME_LITERAL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("someliteral", SOME_LITERAL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// Checked arithmetic on `int` and the integer kinds in every mode
    /// (spec/types.md): `Some(result)`, or `None` where the operator
    /// would panic — overflow at 64 bits and in the narrow kinds, a zero
    /// divisor, `MIN / -1` (`MIN % -1` is `Some(0)`); the Option as an
    /// aggregate (the `match`) and boxed (printed).
    const CHECKED_SRC: &str = r#""""Checked arithmetic: the value channel."""

def main():
    """Run."""
    var big = 9223372036854775807
    var low = -big - 1
    var three = 3
    print(big.checked_add(1), big.checked_add(-1), low.checked_sub(1), big.checked_mul(2), three.checked_mul(4))
    var seven = 7
    var mseven = -7
    print(seven.checked_div(2), seven.checked_div(0), mseven.checked_mod(2), seven.checked_mod(0), low.checked_div(-1), low.checked_mod(-1))
    var b = uint8(250)
    var sixteen = uint8(16)
    print(b.checked_add(uint8(5)), b.checked_add(uint8(6)), uint8(3).checked_sub(uint8(4)), sixteen.checked_mul(uint8(16)), sixteen.checked_mul(uint8(15)))
    var s = int8(-128)
    var hundred = int8(100)
    print(s.checked_div(int8(-1)), s.checked_mod(int8(-1)), s.checked_sub(int8(1)), hundred.checked_add(int8(27)), hundred.checked_add(int8(28)))
    var u = uint64(0).wrapping_sub(uint64(1))
    var one = uint64(1)
    var r32 = uint64(4294967296)
    print(u.checked_add(one), u.checked_sub(u), one.checked_sub(uint64(2)), r32.checked_mul(r32), u.checked_div(uint64(0)), u.checked_div(r32))
    var total = 0
    for x in [1, 2, big]:
        match total.checked_add(x):
            case Some(t):
                total = t
            case None:
                print("overflow at", x)
    print(total, total.checked_add(1).is_some(), big.checked_add(1).is_none(), seven.checked_div(2).unwrap_or(0))
"#;

    #[test]
    fn checked_arithmetic_is_a_value() {
        let want = "None Some(9223372036854775806) None None Some(12)\nSome(3) None Some(1) None None Some(0)\nSome(255) None None None Some(240)\nNone Some(0) None Some(127) None\nNone Some(0) None None None Some(4294967295)\noverflow at 9223372036854775807\n3 true true 3\n";
        assert_eq!(typed_interp_output(CHECKED_SRC), want);
        let (out, _, code) = compile_and_run("checked", CHECKED_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("checked", CHECKED_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// std.sync's channels and atomics in every mode: six workers on a
    /// pool of two, blocked in `recv` while main sends (the blocked
    /// threads give their places up: no hang); the items left in a
    /// channel dropped with it; a channel's and an atomic's display.
    const CHAN_SRC: &str = r#""""Channels and atomics."""

def worker(jobs: Channel[int], done: Channel[int]):
    """Square every job.

    jobs: the jobs.
    done: the squares.
    """
    while true:
        match jobs.recv():
            case Some(x):
                done.send(x * x)
            case None:
                return

def main():
    """Run."""
    set_threads(2)
    var jobs: Channel[int] = Channel(0)
    var done: Channel[int] = Channel(0)
    var ts: list[Task[none]] = []
    for i in range(6):
        ts.append(spawn worker(jobs, done))
    for x in range(100):
        jobs.send(x)
    jobs.close()
    for t in move ts:
        t.join()
    var s = 0
    while true:
        match done.try_recv():
            case Some(y):
                s += y
            case None:
                break
    print(s, done)
    var words: Channel[str] = Channel(3)
    words.send("a")
    words.send("b" + "c")
    var w2 = words.clone()
    print(words.len(), w2.recv(), words)
    var a = Atomic(5)
    var a2 = a.clone()
    print(a2.add(1), a.compare_exchange(6, 7), a.compare_exchange(6, 8), a)
"#;

    #[test]
    fn channels_and_atomics_in_every_mode() {
        let want = "328350 Channel(0)\n2 Some(a) Channel(1)\n5 true false Atomic(7)\n";
        assert_eq!(typed_interp_output(CHAN_SRC), want);
        let (out, err, code) = compile_and_run("chan", CHAN_SRC);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
        let (out, err, code) = compile_release_and_run("chan", CHAN_SRC);
        assert_eq!((out.as_str(), code), (want, 0), "{}", err);
    }

    /// A send on a closed channel and an atomic addition that overflows
    /// panic, in every mode.
    #[test]
    fn channel_and_atomic_faults_panic_in_every_mode() {
        let cases = [
            ("closed", "\"\"\"Closed.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var c: Channel[int] = Channel(0)\n    c.close()\n    c.close()\n    print(c.recv())\n    c.send(1)\n", "None\n", "panic: RuntimeError: send on a closed channel\n"),
            ("overflow", "\"\"\"Overflow.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var a = Atomic(9223372036854775806)\n    print(a.add(1))\n    print(a.add(1))\n", "9223372036854775806\n", "panic: RuntimeError: integer overflow\n"),
        ];
        for (name, src, out_want, err_want) in cases {
            let hir = crate::hir::lower(&crate::parser::parse(crate::lexer::lex(src).unwrap()).unwrap()).unwrap();
            let types = crate::check::check_typed(&hir).unwrap_or_else(|e| panic!("{}", e.message));
            let mir = crate::mir::lower_typed(&hir, Some(&types)).unwrap_or_else(|e| panic!("{}", e.message));
            let mut interp = crate::interp::Interp::new();
            let sig = interp.run_mir(&mir).err().expect("a panic");
            assert_eq!((interp.output(), format!("{}\n", interp.signal_message(&sig))), (out_want.to_string(), err_want.to_string()));
            for (out, err, code) in [compile_and_run(name, src), compile_release_and_run(name, src)] {
                assert_eq!((out.as_str(), code), (out_want, 1), "{}", err);
                assert!(err.ends_with(err_want), "{}", err);
            }
        }
    }

    /// A window of queued tasks with the oldest joined (an aligner's loop):
    /// a stand-in worker covers the waiting main thread only, so on a
    /// pool of two no more than three tasks ever run at once.
    const WINDOW_SRC: &str = r#""""A window of queued tasks, the oldest joined: the pool stays its size."""

from std.task import set_threads

def busy(n: int, running: Atomic, peak: Atomic) -> int:
    """Spin, counting the tasks running at once.

    n: the work.
    running: the tasks running now.
    peak: the most seen.
    returns: a sum.
    """
    var now = running.add(1) + 1
    var p = peak.load()
    while now > p:
        if peak.compare_exchange(p, now):
            break
        p = peak.load()
    var s = 0
    for i in range(n):
        s = s.wrapping_add(i * i)
    running.add(-1)
    return s % 7

def main():
    """Keep 16 tasks queued on a pool of 2, joining the oldest."""
    set_threads(2)
    var running = Atomic(0)
    var peak = Atomic(0)
    var sent: list[Task[int]] = []
    var total = 0
    var next = 0
    for i in range(160):
        sent.append(spawn busy(5003, running.clone(), peak.clone()))
        if len(sent) - next == 16:
            total += sent[next].join()
            next += 1
    while next < len(sent):
        total += sent[next].join()
        next += 1
    print(total, peak.load() <= 3)
"#;

    #[test]
    fn a_window_of_joins_keeps_the_pool_its_size() {
        let want = "320 true\n";
        assert_eq!(typed_interp_output(WINDOW_SRC), want);
        let (out, _, code) = compile_and_run("window", WINDOW_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("window", WINDOW_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }

    /// A set literal keeps the first of equal elements and drops the
    /// others where they stand, in every mode (spec/stdlib.md, set[T]).
    const SET_LITERAL_SRC: &str = r#""""Set literals keep the first of equal elements."""

class K:
    """A key that says when it goes.

    n: its number.
    tag: told apart from an equal key.
    """

    n: int
    tag: str

    @trait(Eq)
    operator ==(self, other: K) -> bool:
        """Equal numbers.

        other: the other key.
        returns: whether they are equal.
        """
        return self.n == other.n

    @trait(Hash)
    def hash(self) -> int:
        """The number.

        returns: the hash.
        """
        return self.n

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}{self.tag}")

def main():
    """Run."""
    var u: set[int] = {7, 8, 7}
    print(len(u), u)
    print(u.remove(7), u.remove(7), u)
    var w = {"a", "b", "a", "c", "b"}
    print(len(w), w)
    var ks: set[K] = {K(1, "a"), K(2, "a"), K(1, "a")}
    print(len(ks))
    print("end")
"#;

    #[test]
    fn set_literals_keep_the_first_of_equal_elements() {
        let want = "2 {7, 8}\ntrue false {8}\n3 {a, b, c}\ndrop 1a\n2\nend\ndrop 1a\ndrop 2a\n";
        assert_eq!(typed_interp_output(SET_LITERAL_SRC), want);
        let (out, _, code) = compile_and_run("setliteral", SET_LITERAL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
        let (out, _, code) = compile_release_and_run("setliteral", SET_LITERAL_SRC);
        assert_eq!((out.as_str(), code), (want, 0));
    }
}
