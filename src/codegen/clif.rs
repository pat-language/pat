//! The Cranelift backend: the MIR lowered to the LIR (src/lir/lower.rs,
//! shared with the LLVM backend), translated to Cranelift IR (src/lir/
//! to_clif.rs), into an object file (dev builds) or executable memory
//! (`pat run`'s JIT, the REPL).

use crate::mir::MirModule;
use cranelift_codegen::isa::{self, TargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::Module;
use cranelift_object::{ObjectBuilder, ObjectModule};
use std::sync::Arc;

/// Cranelift's IR verifier (`enable_verifier`) is off in a release build
/// of the compiler: it checks every function's IR before codegen, and on
/// `pat run`'s JIT and `patc`'s dev builds that check is a large share of
/// the compile time (dataframe.pat 0.64 s to 0.51 s, plot.pat 1.03 s to
/// 0.79 s with it off). Debug builds keep it on, as does any build with
/// `PAT_CLIF_VERIFY` set, to check a suspected Cranelift lowering bug.
fn verifier_wanted() -> bool {
    cfg!(debug_assertions) || std::env::var_os("PAT_CLIF_VERIFY").is_some()
}

/// The host ISA at the optimizing level (register allocation and simple
/// cleanups: compile time stays small). `pic`: position-independent
/// code (an object file for a PIE executable — absolute addresses in
/// its text section are illegal on macOS); the JIT places code itself.
fn host_isa(pic: bool) -> Result<Arc<dyn TargetIsa>, String> {
    host_isa_verified(pic, verifier_wanted())
}

/// `host_isa`, with Cranelift's verifier on or off.
fn host_isa_verified(pic: bool, verify: bool) -> Result<Arc<dyn TargetIsa>, String> {
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").map_err(|e| e.to_string())?;
    if !verify {
        flag_builder.set("enable_verifier", "false").map_err(|e| e.to_string())?;
    }
    flag_builder.set("is_pic", if pic { "true" } else { "false" }).map_err(|e| e.to_string())?;
    if cfg!(windows) {
        // the system gives a stack its memory a page at a time, from the
        // top: a frame of more than a page touches each of its pages
        flag_builder.set("enable_probestack", "true").map_err(|e| e.to_string())?;
        flag_builder.set("probestack_strategy", "inline").map_err(|e| e.to_string())?;
    }
    isa::lookup(target_lexicon::HOST)
        .map_err(|e| format!("unknown host ISA: {}", e))?
        .finish(settings::Flags::new(flag_builder))
        .map_err(|e| e.to_string())
}

/// The build's ISA for an object file: the host's, or the cross
/// target's (`--target`), position-independent.
fn object_isa() -> Result<Arc<dyn TargetIsa>, String> {
    let Some(t) = crate::codegen::cross_target() else { return host_isa(true) };
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").map_err(|e| e.to_string())?;
    if !verifier_wanted() {
        flag_builder.set("enable_verifier", "false").map_err(|e| e.to_string())?;
    }
    flag_builder.set("is_pic", "true").map_err(|e| e.to_string())?;
    let triple: target_lexicon::Triple = t.triple.parse().map_err(|e| format!("unknown target {}: {}", t.triple, e))?;
    isa::lookup(triple)
        .map_err(|e| format!("no code generator for {}: {}", t.triple, e))?
        .finish(settings::Flags::new(flag_builder))
        .map_err(|e| e.to_string())
}

/// Compile a lowered MIR module to an object file (native code).
pub fn compile_module(module: &MirModule) -> Result<Vec<u8>, String> {
    object_from(module, object_isa()?)
}

/// `compile_module` for the host with Cranelift's verifier on, whatever
/// the compiler's build (the `mir` fuzz target: a function the verifier
/// rejects is a lowering bug, which a release build would compile
/// unverified).
pub fn compile_module_verified(module: &MirModule) -> Result<Vec<u8>, String> {
    object_from(module, host_isa_verified(true, true)?)
}

fn object_from(module: &MirModule, isa: Arc<dyn TargetIsa>) -> Result<Vec<u8>, String> {
    let t0 = std::time::Instant::now();
    let (mut lm, _) = crate::lir::lower::lower_module(module, None)?;
    crate::codegen::name_for_system(&mut lm);
    crate::phase_time("lir", t0);
    let builder = ObjectBuilder::new(isa, "pat_prog".to_string(), cranelift_module::default_libcall_names()).map_err(|e| e.to_string())?;
    let mut om = ObjectModule::new(builder);
    crate::lir::to_clif::translate(&mut om, &lm)?;
    let t0 = std::time::Instant::now();
    let bytes = om.finish().emit().map_err(|e| e.to_string());
    crate::phase_time("clif: object", t0);
    bytes
}

/// A program compiled in memory: the JIT module (kept alive while the
/// program runs) and the entry points the runtime's `pat_jit_run` takes.
pub struct JitProgram {
    pub module: cranelift_jit::JITModule,
    pub init: *const u8,
    pub main: *const u8,
    pub main_throws: bool,
}

/// Compile a lowered MIR module into executable memory. The runtime's
/// symbols are resolved in the running process (`pat` links the runtime
/// and exports its symbols), as are the `extern "C"` functions.
pub fn compile_module_jit(module: &MirModule) -> Result<JitProgram, String> {
    jit(module, None, None)
}

/// Compile a REPL snippet's module into executable memory: `globals`
/// are the names earlier snippets bound (in the runtime's table).
/// `cells`: the session's scalar globals in cells of its own (name,
/// address, kind); `binds`: the cells the snippet binds before it runs.
pub fn compile_snippet_jit(
    module: &MirModule,
    globals: &[String],
    compiled: &CompiledTable,
    epoch: u64,
    user_types: &[String],
    by_ref: &ByRefTable,
    cells: &[(String, i64, i64)],
    binds: &[(String, i64, i64)],
) -> Result<JitProgram, String> {
    jit(module, Some(globals), Some((compiled, epoch, user_types, by_ref, cells, binds)))
}

/// The by-address `var` parameters of the functions a REPL session
/// compiled (see `Reuse::by_ref`).
pub type ByRefTable = std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, Vec<String>>>>;

/// The functions a REPL session compiled so far: each symbol's code
/// address and signature. A snippet imports the ones it does not
/// compile again (`@__compiled`); what it compiles is added.
pub type CompiledTable = std::sync::Arc<std::sync::RwLock<std::collections::HashMap<String, (usize, crate::lir::Sig, u64)>>>;

/// The prefix of the error a snippet compile returns when an import does
/// not match the function compiled before (its signature changed): the
/// session compiles the snippet again, everything included.
pub const STALE_IMPORT: &str = "stale import: ";

type Snippet<'a> = (&'a CompiledTable, u64, &'a [String], &'a ByRefTable, &'a [(String, i64, i64)], &'a [(String, i64, i64)]);

fn jit(module: &MirModule, globals: Option<&[String]>, snippet: Option<Snippet>) -> Result<JitProgram, String> {
    let isa = host_isa(false)?;
    let tl = std::time::Instant::now();
    let compiled = snippet.map(|(t, _, _, _, _, _)| t);
    let (mut lm, main_throws, fps) = match snippet {
        Some((table, epoch, user_types, by_ref, cells, binds)) => {
            let known = table.read().map_err(|e| e.to_string())?.iter().map(|(n, (_, _, fp))| (n.clone(), *fp)).collect();
            let known_by_ref = by_ref.borrow().clone();
            let (lm, t, fps, out) = crate::lir::lower::lower_snippet(module, globals.unwrap_or(&[]), crate::lir::lower::Reuse {
                    known,
                    epoch,
                    user_names: user_types.to_vec(),
                    by_ref: known_by_ref,
                    cells: cells.to_vec(),
                    cell_binds: binds.to_vec(),
                },
            )?;
            by_ref.borrow_mut().extend(out);
            (lm, t, fps)
        }
        None => {
            let (lm, t) = crate::lir::lower::lower_module(module, globals)?;
            (lm, t, Default::default())
        }
    };
    if std::env::var("PAT_TIME").is_ok() {
        eprintln!("[time] lir {:?} ({} funcs, {} data, {} inline)", tl.elapsed(), lm.funcs.len(), lm.data.len(), lm.funcs.iter().filter(|f| f.inline).count());
        if std::env::var("PAT_TIME").as_deref() == Ok("funcs") {
            eprintln!("[funcs] {}", lm.funcs.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(" "));
        }
    }
    // a snippet stops at an interrupt (SIGINT: pat_jit_repl)
    if snippet.is_some() {
        let (flag, handler) = (crate::interp::ffi::symbol_address("pat_interrupt_flag"), crate::interp::ffi::symbol_address("pat_interrupted"));
        if flag != 0 && handler != 0 {
            for f in &mut lm.funcs {
                crate::lir::add_interrupt_checks(f, flag as i64, handler as i64);
            }
        }
        let cells: std::collections::HashSet<i64> = snippet.map(|s| s.4.iter().map(|(_, a, _)| *a).collect()).unwrap_or_default();
        let handler = (handler != 0).then_some(handler as i64);
        for f in &mut lm.funcs {
            crate::lir::promote_globals(f, &cells, handler);
        }
    }
    if let Some(table) = compiled {
        let t = table.read().map_err(|e| e.to_string())?;
        for (name, sig) in &lm.externs {
            if let Some((_, was, _)) = t.get(name) {
                if was != sig && !lm.funcs.iter().any(|f| &f.name == name) {
                    return Err(format!("{}{}", STALE_IMPORT, name));
                }
            }
        }
    }
    let mut builder = cranelift_jit::JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
    // std.parquet's shim (runtime/parquet-shim): `pat run` loads its
    // shared library for a program that uses std.parquet; where it is not
    // loaded (a REPL session declares every stdlib module, parquet's
    // externs included) its functions resolve to a stub that reports it if
    // a program ever calls one. A REPL session's functions compiled by
    // earlier snippets resolve to their code
    let table = compiled.cloned();
    builder.symbol_lookup_fn(Box::new(move |name: &str| {
        if (name.starts_with("pat_parquet_") || name.starts_with("pat_shim_parquet_")) && crate::interp::ffi::symbol_address(name) == 0 {
            return Some(pat_jit_parquet_missing as *const u8);
        }
        // std.math's CORE-MATH functions: the ones the interpreter calls
        if let Some(f) = crate::num::core_math_address(name) {
            return Some(f);
        }
        // (cranelift-jit looks in the executable's exported symbols on
        // Windows, which has none)
        #[cfg(windows)]
        if let at @ 1.. = crate::interp::ffi::symbol_address(name) {
            return Some(at as *const u8);
        }
        let t = table.as_ref()?.read().ok()?;
        t.get(name).map(|(a, _, _)| *a as *const u8)
    }));
    let mut jm = cranelift_jit::JITModule::new(builder);
    let ids = crate::lir::to_clif::translate(&mut jm, &lm)?;
    let t0 = std::time::Instant::now();
    jm.finalize_definitions().map_err(|e| e.to_string())?;
    crate::phase_time("clif: finalize", t0);
    if let Some(table) = compiled {
        let mut t = table.write().map_err(|e| e.to_string())?;
        for f in &lm.funcs {
            if let Some(id) = ids.funcs.get(&f.name) {
                let fp = fps.get(&f.name).copied().unwrap_or(0);
                t.insert(f.name.clone(), (jm.get_finalized_function(*id) as usize, f.sig.clone(), fp));
            }
        }
    }
    let what = if globals.is_some() { "snippet" } else { "program" };
    let entry = |name: &str| ids.funcs.get(name).map(|id| jm.get_finalized_function(*id)).ok_or_else(|| format!("the {} has no `{}`", what, name));
    let (init, main) = (entry("pat_init")?, entry("pat_main")?);
    Ok(JitProgram { module: jm, init, main, main_throws: main_throws && globals.is_none() })
}

/// What std.parquet's shim functions resolve to in the JIT where its
/// shared library is not loaded (the REPL): a pat panic, through the
/// runtime the process links (`pat_panic_msg`): it runs the program's
/// drops and goes to the panic's boundary — a task's, a REPL snippet's —
/// as any panic does, and the host goes on. A process without the
/// runtime's symbols (none runs JIT code) exits with status 2.
extern "C" fn pat_jit_parquet_missing() -> i64 {
    // nothing here needs dropping: the panic leaves this frame by longjmp
    const MSG: &std::ffi::CStr = c"RuntimeError: std.parquet's shim is not loaded (`pat run` loads it for a program that uses std.parquet)";
    let panic = crate::interp::ffi::symbol_address("pat_panic_msg");
    if panic != 0 {
        // SAFETY: the runtime's `void pat_panic_msg(const char *)`, found
        // in this process by its C name; MSG lives for the program
        let panic: extern "C" fn(*const std::ffi::c_char) = unsafe { std::mem::transmute(panic) };
        panic(MSG.as_ptr());
    }
    eprintln!("{}", MSG.to_string_lossy());
    std::process::exit(2)
}
