//! MIR → LIR: the lowering both backends share (docs/design/lower-ir.md),
//! written against Cranelift's API as src/lir/compat.rs gives it over the
//! LIR. (Moved from src/codegen/clif.rs; the history below is its own.)
//!
//! The first slice compiles the interpreter's dynamic semantics to native
//! code: every pat value is a pointer to a tagged heap object (see
//! `runtime/c/core.c`), and every operation is a runtime helper call that
//! switches on tags. This needs no static types in the MIR — correctness
//! first, speed later (Cranelift is the dev backend; LLVM comes for
//! release). Variables are stack slots (allocas); control flow is
//! Cranelift blocks.
//!
//! Supported: int/float/bool/str/char/none literals, name bindings
//! (Let/BorrowRef/Move/Assign/AugAssign), arithmetic (+ - * / %) and
//! unary `-`, comparisons (== != < <= > >=), if/elif/else, while, blocks,
//! function definitions and direct calls, `print`, `return`, `panic`,
//! `raise` (reported at the boundary — no unwinding yet), `assert`,
//! `del` (no-op), `unsafe`. Not yet: for loops, try/except, classes/enums,
//! methods, operators, collections, lambdas, match, imports, nested
//! functions, break/continue, `with`, `?`.

use crate::ast::FfiKind;
use std::collections::{HashMap, HashSet};

/// A drop scope of the function being lowered: one per `MirBlock`
/// (plus one for the function's params and one for a for-loop's
/// targets). `slots` are the owning slots bound so far, in binding
/// order (released in reverse at the scope's end); `loop_depth` the
/// loop nesting at which the scope was opened (break/continue release
/// the scopes inside the loop they exit).
///
/// Ownership at run time (core.c, "reference counts"): every slot
/// holds one counted reference to its value — an owned binding, a
/// borrow (`x = y` retains: the checker's borrow rules make the retain
/// unobservable, and a slot that always counts needs no per-slot
/// bookkeeping), a loop target, a `with` binding — except a `ref`
/// parameter that the body never rebinds, moves or deletes: its slot
/// is a borrow of the caller's reference (zero-cost, as spec'd). A
/// temporary (any expression result that is not a plain variable
/// load) is a counted reference the statement owns: it is released
/// right after its consumer used it, or handed to a constructor /
/// binding that takes it.
struct DropScope {
    /// each owning slot, with its layout when it holds an enum's aggregate
    slots: Vec<(StackSlot, Option<u32>)>,
    /// each file a `with` closes where its block ends, and the function
    /// that does
    closes: Vec<(VarSlot, crate::mir::MirExpr)>,
    loop_depth: usize,
}

impl DropScope {
    fn new(_drops: &[String], loop_depth: usize) -> DropScope {
        DropScope { slots: Vec::new(), closes: Vec::new(), loop_depth }
    }
}

use crate::codegen::{repr_of_type, repr_of_type_expr, value_repr_of_type, Repr};

impl Repr {
    fn lir_type(self) -> crate::lir::Ty {
        match self {
            Repr::Float => types::F64,
            Repr::Bool => types::I8,
            _ => types::I64,
        }
    }
}

/// Is this function the runtime library's (runtime/*.pat: its names
/// start with `__`)? A lifted lambda or nested function is the program's.
/// The runtime's fixed variant id of an Option's or a Result's variant
/// (core.c, VID_NONE .. VID_ERR).
pub(crate) fn fixed_vid(variant: &str) -> i64 {
    match variant {
        "None" => 0,
        "Some" => 1,
        "Ok" => 2,
        _ => 3,
    }
}

/// A function a REPL session compiled in an earlier snippet (its body
/// stripped, marked `@__compiled`): declared as an import, resolved to
/// the code compiled then.
pub(crate) fn is_compiled(f: &MirFunc) -> bool {
    f.decorators.iter().any(|d| d.name == COMPILED)
}

/// The decorator marking an already compiled function.
pub const COMPILED: &str = "__compiled";

/// The largest function of a domain module (`library_domain_file`)
/// inlined into its callers, in LIR instructions.
const INLINE_CAP: usize = 100;

/// The offset of a class instance's first field slot from its box: the
/// Obj (24 bytes) and its ClassData (48, its pointers padded to 8 bytes
/// on a 32-bit target), in the same allocation (runtime/c/internal.h,
/// CLASS_SLOTS, asserted there).
const CLASS_SLOTS: i64 = 72;

/// The symbol of a `static_alloc`'s memory, by its number.
fn static_symbol(number: i64) -> String {
    format!("pat_static_{}", number)
}

/// A `static_alloc`'s memory, defined: zeros at an alignment.
fn static_memory<M: Module>(module: &mut M, bytes: u64, align: u32, number: i64) -> Result<crate::lir::compat::DataId, String> {
    let id = module.declare_data(&static_symbol(number), Linkage::Local, true, false).map_err(|e| e.to_string())?;
    let mut desc = DataDescription::new();
    desc.define_zeros(bytes, align);
    module.define_data(id, &desc).map_err(|e| e.to_string())?;
    Ok(id)
}

fn is_library_fn(name: &str) -> bool {
    // `__entry__.f`: the entry module's own `f`, named like a builtin or
    // a std name (src/modules.rs)
    name.starts_with("__") && !name.starts_with("__entry__.") && !name.starts_with("__lambda") && !name.starts_with("__nested") && !name.starts_with("__default") && !name.starts_with(crate::mir_gen::BODY_PREFIX)
}

/// The receiver of a pointer's `free` or `resize` (`ptr_receiver`).
enum PtrRecv {
    /// the address
    Raw(Value),
    /// the box holding it, and whether to release the box after use
    Box(Value, bool),
}

/// Cranelift's inliner, directed to the runtime library's functions: a
/// call of one whose body is small enough is replaced by the body (its
/// own calls considered in turn), up to a budget per function.
/// A lowered expression: its value and representation.
#[derive(Clone, Copy)]
struct TV {
    v: Value,
    repr: Repr,
}

/// A variable's stack slot and the representation it holds (an enum's
/// slot is its aggregate: codegen/layout.rs).
#[derive(Clone, Copy)]
struct VarSlot {
    slot: StackSlot,
    repr: Repr,
    /// a raw scalar's SSA variable (the slot only holds it across a
    /// lifted `try` body that rebinds it, which writes through its
    /// address): Cranelift keeps it in a register
    var: Option<crate::lir::compat::Variable>,
}

type Vars = HashMap<String, VarSlot>;

/// The hidden locals of a `with` on a file: the file its end closes, and
/// the value of a `return` out of it.
const WITH_FILE: &str = "__with_file";
const WITH_VALUE: &str = "__with_value";

/// A `var` enum argument's place held in a box, written back after the
/// call: the aggregate the callee wrote (`slot`, bound as `value` for
/// the store), the temporaries naming the place's list and index, the
/// store, and the boxes to release after it.
struct WriteBack {
    /// the value's representation in `slot` (an enum's aggregate, a box,
    /// a scalar)
    repr: Repr,
    /// a place given to the call where it stands: none to write back
    in_place: bool,
    slot: StackSlot,
    value: String,
    ty: Option<crate::check::Type>,
    extra: Vec<(String, VarSlot)>,
    target: WriteTarget,
    release: Vec<Value>,
    /// `slot` is in the panic frame: NULLed before its value is let go
    framed: bool,
    /// a dict's element's: what `slot` held before the call, in a slot
    /// holding references of its own, and whether that one is in the panic
    /// frame. The store (a probe of the dict) runs when the two differ.
    was: Option<(StackSlot, bool)>,
    /// the boxes the slots out of the panic frame hold, released by
    /// `emit_drops_all` when a later argument raises
    pending: Vec<Value>,
}

/// The panic frame's slots for a function's owned temporaries (a call's
/// arguments and receiver, a literal's elements, an operand) whose type
/// can run a `drop`: a slot holds the value while its consumer does, and
/// NULL otherwise. The slots are NULLed and registered at the function's
/// entry, so what a slot holds is right on every path; a temporary of a
/// type without a `drop` takes none and costs nothing.
#[derive(Default)]
struct TempSlots {
    /// where the entry block takes the registrations (after its
    /// `pat_frame_push`); none: the function has no panic frame
    entry: Option<usize>,
    /// a temporary's value → the slot that holds it
    of: HashMap<Value, StackSlot>,
    /// every slot: itself, the word's offset, its index in the frame
    regs: Vec<(StackSlot, i32, i64)>,
    /// the slots the statements being lowered took, by index
    live: Vec<TempSlot>,
    /// the slots of the statements before, to take again
    free: Vec<(i64, StackSlot)>,
    /// the index after the last binding's (a temporary's is above it:
    /// the frame is walked from the last to the first, and a statement's
    /// temporaries go before the locals)
    floor: i64,
    /// lowering a program's function (not a trampoline or a wrapper)
    body: bool,
}

/// A temporary's slot in use.
struct TempSlot {
    index: i64,
    slot: StackSlot,
    /// its consumer may still hold it on an error's way out
    held: bool,
    /// a word of an argument's own aggregate or box: not taken again
    own: bool,
    /// an aggregate's slot, by layout: its boxes go together
    agg: Option<u32>,
}

/// A trampoline's `var` parameter to give back after the call.
struct TrampBack {
    index: usize,
    kind: TrampBackKind,
}

enum TrampBackKind {
    /// the slot (its address) of a place passed by address, and what it holds
    Place(Value, Repr),
    /// an enum's aggregate the callee wrote
    Agg(u32, Value),
}

/// Where a written-back argument goes: a field path assigned, or a
/// list's or a dict's element set by the runtime library's setter.
enum WriteTarget {
    Nothing,
    Place(crate::mir::MirExpr),
    /// a pointer's element `p[i]`, `p` and `i` names: the box it held is
    /// released (`p[i] = v` leaves it to the program)
    Elem(crate::mir::MirExpr),
    Call(String, Vec<crate::mir::MirExpr>),
}

use crate::lir::compat::{types, AbiParam, Block, BlockArg, Context, DataDescription, FloatCC, FuncId, FunctionBuilder, FunctionBuilderContext, IntCC, Linkage, LirModule, MemFlagsData, Module, StackSlot, StackSlotData, StackSlotKind, Value};

use crate::ast::{BinOp, BoolOp, CompOp, ParamKind, UnOp};
use crate::mir::MirExprKind;
use crate::lir::effects;
use crate::mir::{MirBlock, MirFunc, MirModule, MirStmt, MirStmtKind};

/// The symbol of a program's top-level function: its name with `$pat`
/// after it, a name no C library symbol can have (a program's `remove`
/// or `send` would otherwise be the C library's for the whole process,
/// the runtime's calls included). The runtime library's functions
/// (`__` names) and a module's (qualified, `mod.f`) keep their names.
fn program_symbol(name: &str) -> String {
    if name.starts_with("__") || name.contains('.') {
        name.to_string()
    } else {
        format!("{}$pat", name)
    }
}

/// Lower a MIR module to the LIR, and whether `main` throws. A REPL
/// snippet names the globals earlier snippets bound.
pub fn lower_module(module: &MirModule, repl_globals: Option<&[String]>) -> Result<(crate::lir::Module, bool), String> {
    let (mut m, main_throws) = if repl_globals.is_none() && has_promises(module) {
        check_promises(module).map_err(|r| r.report())?;
        promised(module)?
    } else {
        let (cg, main_throws) = build_program(LirModule::default(), module, repl_globals, None)?;
        (cg.module.finish(), main_throws)
    };
    for f in &mut m.funcs {
        crate::lir::promote_globals(f, &Default::default(), None);
    }
    Ok((m, main_throws))
}

/// Whether a program has a function marked `@no_alloc` or `@no_panic`.
fn has_promises(module: &MirModule) -> bool {
    let marked = |s: &MirStmt| match &s.kind {
        MirStmtKind::FuncDef(f) => f.decorators.iter().any(crate::check::decorators::is_promise),
        MirStmtKind::OperatorDef { decorators, .. } => decorators.iter().any(crate::check::decorators::is_promise),
        _ => false,
    };
    module.stmts.iter().any(|s| match &s.kind {
        MirStmtKind::ClassDef(c) => c.methods.iter().any(marked),
        MirStmtKind::EnumDef(e) => e.methods.iter().any(marked),
        _ => marked(s),
    })
}

/// The `@no_alloc` and `@no_panic` functions of a program keep their
/// promise (effects.rs), or where one does not. The answer is that of the
/// default build, whatever this one's options are.
pub fn check_promises(module: &MirModule) -> Result<(), effects::Refusal> {
    let (mut m, trusted) = judged(module).map_err(|message| effects::Refusal { span: Default::default(), message })?;
    effects::check(&mut m, &trusted)
}

/// The LIR that the promises of a program are judged on, and the C
/// functions it declares.
pub fn judged(module: &MirModule) -> Result<(crate::lir::Module, HashSet<String>), String> {
    let here = crate::codegen::build_ctx();
    crate::codegen::install_build_ctx(here.default_build());
    let r = lower_noted(module);
    crate::codegen::install_build_ctx(here);
    Ok((r?.0, trusted_externs(module)))
}

/// The LIR of a program whose promises hold, without the checks that they
/// prove useless.
fn promised(module: &MirModule) -> Result<(crate::lir::Module, bool), String> {
    crate::codegen::set_promises(true);
    let r = lower_noted(module);
    crate::codegen::set_promises(false);
    let (mut m, main_throws) = r?;
    effects::check(&mut m, &trusted_externs(module)).map_err(|r| r.report())?;
    Ok((m, main_throws))
}

/// A module's LIR with the notes that effects.rs reads.
pub(crate) fn lower_noted(module: &MirModule) -> Result<(crate::lir::Module, bool), String> {
    let was = crate::lir::records_sites();
    crate::lir::record_sites(true);
    let r = build_program(LirModule::default(), module, None, None);
    crate::lir::record_sites(was);
    let (cg, main_throws) = r?;
    Ok((cg.module.finish(), main_throws))
}

/// The C functions a program declares itself.
pub(crate) fn trusted_externs(module: &MirModule) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in &module.stmts {
        if let MirStmtKind::Extern { fns, .. } = &s.kind {
            if !crate::lexer::is_internal_file(s.span.file) {
                out.extend(fns.iter().map(|f| crate::codegen::extern_symbol(&f.name).to_string()));
            }
        }
    }
    out
}

/// What a REPL session compiled before: each function's fingerprint (its
/// MIR and the session's `epoch`, which a redefinition changes), by
/// symbol. A function of the snippet with the same fingerprint is
/// imported, not compiled again.
#[derive(Default, Clone)]
pub struct Reuse {
    pub known: HashMap<String, u64>,
    pub epoch: u64,
    /// the session's own functions, classes and enums (not the runtime
    /// library's): the code that names one depends on the epoch, the
    /// library's own does not (it reaches the session's code only by
    /// runtime dispatch)
    pub user_names: Vec<String>,
    /// the `var` parameters each function compiled before passes by
    /// address (by its key: a function's name, `Type.method`): what its
    /// body gave, which a declaration without its body cannot
    pub by_ref: HashMap<String, Vec<String>>,
    /// the session's scalar globals kept in cells of its own: name, the
    /// cell's address ({bits, set}) and its storage kind ('i', 'f',
    /// 'o', 'c'); a snippet loads and stores them directly
    pub cells: Vec<(String, i64, i64)>,
    /// the cells a snippet's `pat_init` binds in the runtime's table
    /// before it runs (name, address or 0 to unbind, kind)
    pub cell_binds: Vec<(String, i64, i64)>,
}

impl Reuse {
    /// The epoch a function's code depends on: the session's, for a
    /// function of the session (its own, a method or an operator of its
    /// types, an instance at one of them, a function lifted from a body);
    /// none for the runtime library's.
    fn epoch_of(&self, symbol: &str) -> u64 {
        let lifted = ["__lambda", "__nested", "__default", crate::mir_gen::BODY_PREFIX].iter().any(|p| symbol.starts_with(p));
        let tokens: Vec<&str> = symbol.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
        let user = self.user_names.iter().any(|u| {
            symbol == program_symbol(u) || symbol.starts_with(&format!("{}__", u)) || (!u.contains('_') && tokens.contains(&u.as_str()))
        });
        if lifted || user {
            self.epoch
        } else {
            0
        }
    }
}

/// `lower_module` for a REPL snippet: the functions `reuse` knows are
/// imported; also the fingerprints of the functions it defines.
pub fn lower_snippet(module: &MirModule, repl_globals: &[String], reuse: Reuse) -> Result<(crate::lir::Module, bool, HashMap<String, u64>, HashMap<String, Vec<String>>), String> {
    let (cg, main_throws) = build_program(LirModule::default(), module, Some(repl_globals), Some(reuse))?;
    let fps = cg.fingerprints;
    let by_ref = cg.by_ref_out.into_inner();
    Ok((cg.module.finish(), main_throws, fps, by_ref))
}

fn fingerprint(f: &MirFunc, symbol: &str, epoch: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    symbol.hash(&mut h);
    epoch.hash(&mut h);
    format!("{:?}", f).hash(&mut h);
    h.finish()
}

fn build_program<M: Module>(
    mut obj: M,
    module: &MirModule,
    repl_globals: Option<&[String]>,
    reuse: Option<Reuse>,
) -> Result<(Codegen<M>, bool), String> {
    // a REPL snippet: the globals bound by earlier snippets live in the
    // runtime's table; `main` is an ordinary function
    let repl = repl_globals.is_some();
    let pointer_type = types::I64;
    let rt = declare_runtime_fns(&mut obj)?;
    // the module-local PAT_DEBUG_PTR flag, set once in pat_init; declared
    // here so ptr_slot can read it while lowering any function
    let ptr_dbg_id = obj
        .declare_data("pat_ptr_dbg", Linkage::Local, true, false)
        .map_err(|e| e.to_string())?;
    let mut pdd = DataDescription::new();
    pdd.define(vec![0u8; 4].into_boxed_slice());
    pdd.set_align(4);
    obj.define_data(ptr_dbg_id, &pdd).map_err(|e| e.to_string())?;
    let mut cg = Codegen {
        module: obj,
        library_bodies: HashMap::new(),
        library_pending: None,
        library_slow: HashSet::new(),
        library_capped: HashSet::new(),
        void_fn: false,
        func_void: std::collections::HashSet::new(),
        pointer_type,
        rt,
        reuse,
        reused: HashSet::new(),
        dispatched: HashSet::new(),
        fingerprints: HashMap::new(),
        abi_owner: Default::default(),
        by_ref_out: Default::default(),
        funcs: HashMap::new(),
        func_none: std::collections::HashSet::new(),
        classes: HashMap::new(),
        variants: HashMap::new(),
        // a simd value is an aggregate of its lanes (vector registers)
        layouts: std::cell::RefCell::new(crate::codegen::layout::Layouts::with_simd()),
        method_regs: Vec::new(),
        display_regs: Vec::new(),
        operator_regs: Vec::new(),
        try_frames: Vec::new(),
        drop_scopes: Vec::new(),
        func_throws: HashMap::new(),
        func_async: HashSet::new(),
        externs: HashMap::new(),
        extern_ids: HashMap::new(),
        libm: HashMap::new(),
        exports: Vec::new(),
        current_returns_result: false,
            in_top: false,
        try_counter: 0,
        spawn_counter: 0,
        indirect: HashMap::new(),
        borrowed_params: HashSet::new(),
        moved_slots: HashSet::new(),
        pending_temps: Vec::new(),
        temps: TempSlots::default(),
        top_body: false,
        self_can_drop: None,
        frame_pushed: false,
        frame_n: 0,
        frame_names: HashMap::new(),
        framed_slots: HashSet::new(),
        drop_types: DropTypes::default(),
        frozen_params: HashSet::new(),
        fn_tramps: HashMap::new(),
        tramp_hands_over: false,
        own_params: HashMap::new(),
        fn_directs: HashMap::new(),
        globals: std::collections::HashSet::new(),
        global_index: std::collections::HashMap::new(),
        global_repr: std::collections::HashMap::new(),
        global_static: std::collections::HashMap::new(),
        global_set: HashSet::new(),
            global_consts: std::collections::HashMap::new(),
        global_tables: std::collections::HashMap::new(),
        table_data: std::collections::HashMap::new(),
        tables: std::collections::HashMap::new(),
        global_data: std::collections::HashMap::new(),
        global_cells: std::collections::HashMap::new(),
        cell_binds: Vec::new(),
        func_param_counts: HashMap::new(),
        func_param_names: HashMap::new(),
        func_param_constraints: HashMap::new(),
        func_param_defaults: HashMap::new(),
        str_data: HashMap::new(),
        lit_data: HashMap::new(),
        lit_order: Vec::new(),
        data_counter: 0,
        func_sigs: HashMap::new(),
        ptr_debug: Some(ptr_dbg_id),
        abi_override: None,
        current_ret_repr: Repr::Boxed,
        current_out: None,
        lifted_indirect_reprs: HashMap::new(),
        method_fids: HashMap::new(),
        defining: String::new(),
        var_params: HashMap::new(),
        wb_counter: 0,
        operator_fids: HashMap::new(),
        fast_fns: HashMap::new(),
        class_kinds: HashMap::new(),
    };
    cg.fast_fns = declare_fast_fns(&mut cg.module)?;
    // pass 1: collect class layouts and enum variants
    for stmt in &module.stmts {
        match &stmt.kind {
            MirStmtKind::ClassDef(c) => {
                let fields = c.def.fields.iter().map(|f| f.name.clone()).collect();
                cg.classes.insert(c.def.name.clone(), fields);
                // a scalar-typed field is stored raw (core.c, ClassData)
                let kinds: String = c
                    .def
                    .fields
                    .iter()
                    .map(|f| crate::codegen::kind_char(repr_of_type_expr(&Some(f.ty.clone()))).map(|c| c as char).unwrap_or('b'))
                    .collect();
                cg.class_kinds.insert(c.def.name.clone(), kinds);
                // a small `@copy` class: by value, an aggregate of its fields
                let has_drop = c.methods.iter().any(|m| matches!(&m.kind, MirStmtKind::FuncDef(f) if crate::ast::is_destructor(&f.name, &f.params)));
                cg.layouts.borrow_mut().declare_class(&c.def, has_drop);
                let params = c.def.type_params.iter().map(|p| p.name.clone()).collect();
                let fields = c.def.fields.iter().map(|f| f.ty.clone()).collect();
                cg.drop_types.classes.insert(c.def.name.clone(), (params, fields, has_drop));
            }
            MirStmtKind::EnumDef(e) => {
                let params = e.def.type_params.iter().map(|p| p.name.clone()).collect();
                let payloads = e.def.variants.iter().flat_map(|v| v.payload.iter().cloned()).collect();
                cg.drop_types.enums.insert(e.def.name.clone(), (params, payloads));
                for v in &e.def.variants {
                    cg.variants.insert(v.name.clone(), (e.def.name.clone(), v.payload.len()));
                }
                cg.layouts.borrow_mut().declare(&e.def);
            }
            _ => {}
        }
    }
    // the prelude's Option/Result variants
    for (variant, enum_name, arity) in [
        ("Some", "Option", 1usize),
        ("None", "Option", 0),
        ("Ok", "Result", 1),
        ("Err", "Result", 1),
    ] {
        cg.variants.insert(variant.to_string(), (enum_name.to_string(), arity));
    }
    // which top-level functions declare `throws` (their low-level return
    // is the Result error channel); and every top-level function's param
    // count (for lambda trampolines)
    for stmt in &module.stmts {
        if let MirStmtKind::FuncDef(f) = &stmt.kind {
            cg.func_throws.insert(f.name.clone(), !f.throws.is_empty());
            if f.is_async {
                cg.func_async.insert(f.name.clone());
            }
            cg.func_param_counts.insert(f.name.clone(), f.params.len());
            let mut names: Vec<String> = Vec::new();
            let mut cons: Vec<String> = Vec::new();
            let mut defaults: Vec<String> = Vec::new();
            for p in &f.params {
                if let crate::ast::ParamKind::Normal { name, ty, default } = &p.kind {
                    names.push(name.clone());
                    cons.push(ty.as_ref().and_then(crate::ast::constraints_json).unwrap_or_else(|| "null".to_string()));
                    // `[value]` for a literal default, `[]` for none (or
                    // one that is not a literal)
                    defaults.push(default.as_ref().and_then(crate::type_desc::literal_json).map(|v| format!("[{}]", v)).unwrap_or_else(|| "[]".to_string()));
                }
            }
            cg.func_param_names.insert(f.name.clone(), names);
            if cons.iter().any(|c| c != "null") {
                cg.func_param_constraints.insert(f.name.clone(), format!("[{}]", cons.join(",")));
            }
            if defaults.iter().any(|d| d != "[]") {
                cg.func_param_defaults.insert(f.name.clone(), format!("[{}]", defaults.join(",")));
            }
            // (an exported function keeps its `-> none`)
            let no_result = matches!(&f.ret, None) || matches!(&f.ret, Some(crate::ast::TypeExpr::Name(n)) if n == "none");
            if no_result && f.throws.is_empty() && !f.is_async {
                cg.func_none.insert(f.name.clone());
            }
            let abi = cg.fn_abi(f, !f.throws.is_empty());
            cg.func_sigs.insert(f.name.clone(), abi);
        }
    }
    if crate::codegen::build_ctx().boot_code {
        cg.func_void = crate::codegen::statement_only(&module.stmts, &cg.func_none);
    }
    // every class/enum method, declared up front: a method call on a
    // receiver of known type is a direct call (forward references too)
    for stmt in &module.stmts {
        let (type_name, methods) = match &stmt.kind {
            MirStmtKind::ClassDef(c) => (c.def.name.clone(), &c.methods),
            MirStmtKind::EnumDef(e) => (e.def.name.clone(), &e.methods),
            _ => continue,
        };
        for m in methods {
            if let MirStmtKind::FuncDef(mf) = &m.kind {
                let clif_name = format!("{}__{}", type_name, mf.name);
                let throws = !mf.throws.is_empty();
                let abi = cg.method_abi(&type_name, mf, throws);
                let fid = cg.declare_function_named(mf, &clif_name, false, &abi)?;
                cg.dispatched.insert(clif_name.clone());
                cg.method_fids.insert((type_name.clone(), mf.name.clone()), (fid, abi, throws));
            }
            // an operator impl at its typed ABI (its raise a Result)
            if let Some((f, _, symbol)) = crate::codegen::operator_func(&type_name, m) {
                let throws = !f.throws.is_empty();
                let abi = cg.fn_abi(&f, throws);
                let fid = cg.declare_function_named(&f, &f.name, false, &abi)?;
                cg.dispatched.insert(f.name.clone());
                cg.operator_fids.insert((type_name.clone(), crate::codegen::operator_key(&f, &symbol)), (fid, abi, throws));
            }
        }
    }
    // the `extern "C"` declarations: imported C functions with C
    // signatures (int64_t / double / bool / const char* / void*)
    for stmt in &module.stmts {
        if let MirStmtKind::Extern { fns, .. } = &stmt.kind {
            for f in fns {
                let (params, ret) = ffi_signature(f)?;
                let mut sig = cg.module.make_signature();
                for k in &params {
                    sig.params.push(ffi_abi_param(*k));
                }
                if ret != FfiKind::None {
                    sig.returns.push(ffi_abi_param(ret));
                }
                let fid = cg.module.declare_function(crate::codegen::extern_symbol(&f.name), Linkage::Import, &sig).map_err(|e| e.to_string())?;
                cg.extern_ids.insert(f.name.clone(), fid);
                cg.externs.insert(f.name.clone(), f.clone());
            }
        }
    }
    // the top-level non-item statements (run at the start of the entry
    // point, before the user's main)
    let top_stmts: Vec<MirStmt> = module
        .stmts
        .iter()
        .filter(|s| {
            !matches!(
                s.kind,
                MirStmtKind::FuncDef(_)
                    | MirStmtKind::ClassDef(_)
                    | MirStmtKind::EnumDef(_)
                    | MirStmtKind::TraitDef(_)
            )
        })
        .cloned()
        .collect();
    // a library's entry point is its top-level statements, without `main`
    // (the runtime runs it at the first exported call): always a wrapper
    let library = !repl && crate::codegen::build_ctx().library;
    // for a target without an operating system they are a function of
    // their own, `pat_top`, the last part of the initialization
    let boot_code = crate::codegen::build_ctx().boot_code;
    let has_top = !boot_code && (library || !top_stmts.is_empty());
    for g in repl_globals.unwrap_or(&[]) {
        cg.globals.insert(g.clone());
    }
    // the top-level bindings become runtime-managed globals (visible to
    // every function, like the interpreter's globals)
    for stmt in &top_stmts {
        match &stmt.kind {
            MirStmtKind::Let { name, .. } => {
                cg.globals.insert(name.clone());
            }
            MirStmtKind::BorrowRef { to, .. } | MirStmtKind::Move { to, .. } => {
                cg.globals.insert(to.clone());
            }
            _ => {}
        }
    }
    // whether each global can run a `drop` (what a function's borrow of
    // it takes in its frame plan; a REPL session's are not known: they
    // can)
    for stmt in &top_stmts {
        let can = match &stmt.kind {
            MirStmtKind::Let { name, value, .. } => Some((name, cg.drop_types.can_drop_opt(value.ty.as_ref()))),
            MirStmtKind::BorrowRef { from, to, .. } | MirStmtKind::Move { from, to, .. } => {
                Some((to, cg.drop_types.globals.get(from).copied().unwrap_or(true)))
            }
            _ => None,
        };
        if let Some((name, can)) = can {
            *cg.drop_types.globals.entry(name.clone()).or_insert(false) |= can;
        }
    }
    // each global's slot index (sorted: deterministic output); a REPL
    // snippet keeps its globals by name (the session redefines them)
    if !repl {
        let mut names: Vec<String> = cg.globals.iter().cloned().collect();
        names.sort();
        cg.global_index = names.into_iter().enumerate().map(|(i, n)| (n, i as i64)).collect();
        let reprs = crate::codegen::global_reprs(&top_stmts, |e| cg.expr_repr(e));
        cg.global_repr = reprs;
        cg.global_consts = crate::codegen::global_consts(&module.stmts, &top_stmts);
        cg.tables = module.tables.clone();
        cg.global_tables = crate::codegen::global_tables(&module.stmts, &top_stmts);
        cg.global_static = crate::codegen::static_globals(&top_stmts);
        cg.global_static.retain(|n, _| cg.global_repr.get(n).is_some_and(|r| r.is_raw()));
        let ctx = crate::codegen::build_ctx();
        if ctx.promises && !ctx.boot_code {
            cg.global_set = crate::codegen::always_set(&module.stmts, &top_stmts);
            cg.global_set.retain(|n| cg.global_repr.get(n).is_some_and(|r| r.is_raw()));
        }
        let mut names: Vec<String> = cg.global_repr.keys().cloned().collect();
        names.sort();
        for name in names {
            let id = cg
                .module
                .declare_data(&format!("pat_g_{}", crate::codegen::symbol(&name)), Linkage::Local, true, false)
                .map_err(|e| e.to_string())?;
            let mut desc = DataDescription::new();
            match cg.global_static.get(&name) {
                Some((_, crate::codegen::StaticValue::Bits(bits))) => desc.define(bits.to_le_bytes().to_vec().into_boxed_slice()),
                Some((_, crate::codegen::StaticValue::Region(bytes, align, number))) => {
                    static_memory(&mut cg.module, *bytes as u64, *align as u32, *number)?;
                    desc.define_address(&static_symbol(*number));
                }
                None => desc.define_zeroinit(16),
            }
            cg.module.define_data(id, &desc).map_err(|e| e.to_string())?;
            cg.global_data.insert(name, id);
        }
    } else if let Some(r) = cg.reuse.as_ref() {
        // the session's scalar globals: their cells
        for (name, addr, kind) in r.cells.clone() {
            let repr = match kind as u8 {
                b'i' => Repr::Int,
                b'f' => Repr::Float,
                b'o' => Repr::Bool,
                b'c' => Repr::Char,
                _ => continue,
            };
            cg.global_repr.insert(name.clone(), repr);
            cg.global_cells.insert(name, addr);
        }
        cg.cell_binds = r.cell_binds.clone();
    }
    // declare every top-level function's signature before defining any
    // body — forward references (a function calling one defined later,
    // e.g. a lifted try-body function). With top-level statements, the
    // user's main is renamed `pat_user_main` and `pat_main` is a wrapper.
    for stmt in &module.stmts {
        if let MirStmtKind::FuncDef(f) = &stmt.kind {
            let clif_name = if f.name == "main" {
                if has_top || repl { "pat_user_main".to_string() } else { "pat_main".to_string() }
            } else if f.is_export {
                // the pat function; the C-ABI wrapper takes the name
                format!("{}__pat", f.name)
            } else {
                program_symbol(&f.name)
            };
            let abi = cg.func_sigs.get(&f.name).cloned().unwrap_or((vec![Repr::Boxed; f.params.len()], Repr::Boxed));
            cg.declare_function_named(f, &clif_name, true, &abi)?;
        }
    }
    // pass 2: define function bodies and compile class/enum methods in
    // source order (`main` is deferred to last so it can register every
    // method)
    let mut main_func: Option<&MirFunc> = None;
    // the runtime library first: its bodies are inlined into the program
    cg.library_pending = Some(Vec::new());
    let tls13 = module.stmts.iter().any(|s| matches!(s.kind, MirStmtKind::FuncDef(_)) && crate::codegen::tls13_file(s.span.file));
    for stmt in &module.stmts {
        if let MirStmtKind::FuncDef(f) = &stmt.kind {
            if is_library_fn(&f.name) && !is_compiled(f) && !cg.reused.contains(&f.name) {
                let fid = *cg.funcs.get(&f.name).ok_or("undeclared function")?;
                let file = stmt.span.file;
                if f.name.contains("_slow") || tls13 && (crate::codegen::tls13_file(file) || crate::codegen::crypto_file(file)) {
                    cg.library_slow.insert(fid.as_u32());
                } else if crate::codegen::library_domain_file(stmt.span.file) {
                    cg.library_capped.insert(fid.as_u32());
                }
                let abi = cg.func_sigs.get(&f.name).cloned().unwrap_or((vec![Repr::Boxed; f.params.len()], Repr::Boxed));
                cg.define_function_named(f, &f.name, fid, !f.throws.is_empty(), false, &abi)?;
            }
        }
    }
    for (fid, mut ctx) in cg.library_pending.take().unwrap_or_default() {
        cg.inline_library(&mut ctx)?;
        cg.module.define_function(fid, &mut ctx).map_err(|e| define_error(&ctx, e))?;
    }
    for stmt in &module.stmts {
        match &stmt.kind {
            MirStmtKind::FuncDef(f) if is_library_fn(&f.name) || is_compiled(f) => {}
            MirStmtKind::FuncDef(f) => {
                if f.name == "main" && !repl {
                    main_func = Some(f);
                } else {
                    let clif_name = if f.name == "main" {
                        "pat_user_main".to_string()
                    } else if f.is_export {
                        format!("{}__pat", f.name)
                    } else {
                        program_symbol(&f.name)
                    };
                    if cg.reused.contains(&clif_name) {
                        continue;
                    }
                    let returns_result = !f.throws.is_empty();
                    let fid = *cg.funcs.get(&f.name).ok_or("undeclared function")?;
                    let abi = cg.func_sigs.get(&f.name).cloned().unwrap_or((vec![Repr::Boxed; f.params.len()], Repr::Boxed));
                    cg.define_function_named(f, &clif_name, fid, returns_result, false, &abi)?;
                    if f.is_export {
                        cg.exports.push(f.clone());
                    }
                }
            }
            MirStmtKind::ClassDef(c) => {
                // layout collected in pass 1; compile the methods and
                // the trait operators
                cg.lower_type_methods(&c.def.name, &c.methods)?;
            }
            MirStmtKind::EnumDef(e) => {
                // variants collected in pass 1; compile the methods and
                // the trait operators
                cg.lower_type_methods(&e.def.name, &e.methods)?;
            }
            // a trait declaration is compile-time only: the impls are
            // compiled with their class/enum bodies and registered at
            // the start of pat_main
            MirStmtKind::TraitDef(_) => {}
            // top-level statements: lowered in the entry point
            _ => {}
        }
    }
    if boot_code {
        cg.lower_top("pat_top", &top_stmts, false)?;
    }
    if has_top {
        // the entry point: registration + top-level statements + main
        cg.lower_top("pat_main", &top_stmts, main_func.is_some() && !library)?;
        if let Some(f) = main_func {
            let returns_result = !f.throws.is_empty();
            let fid = *cg.funcs.get("main").ok_or("undeclared main")?;
            let abi = cg.func_sigs.get("main").cloned().unwrap_or((vec![], Repr::Boxed));
            cg.define_function_named(f, "pat_user_main", fid, returns_result, false, &abi)?;
        }
    } else {
        match main_func {
            Some(f) => {
                let returns_result = !f.throws.is_empty();
                let fid = *cg.funcs.get("main").ok_or("undeclared main")?;
                let abi = cg.func_sigs.get("main").cloned().unwrap_or((vec![], Repr::Boxed));
                cg.define_function_named(f, "pat_main", fid, returns_result, false, &abi)?;
            }
            None => cg.lower_noop_main()?,
        }
    }
    // the C-ABI wrappers of the exported functions, and pat_init (the
    // registrations — run once by the runtime's pat_ensure_init)
    for f in cg.exports.clone() {
        cg.lower_export_wrapper(&f)?;
    }
    cg.lower_pat_init()?;
    // pat_main_throws: 1 if `main` declares `throws` (its return value is
    // then the Result error channel; the runtime reports an escaping Err)
    let main_throws = !library && main_func.map(|f| !f.throws.is_empty()).unwrap_or(false);
    let mut dd = DataDescription::new();
    dd.define((if main_throws { 1i64 } else { 0i64 }).to_le_bytes().to_vec().into_boxed_slice());
    dd.set_align(8);
    let data_id = cg
        .module
        .declare_data("pat_main_throws", Linkage::Export, false, false)
        .map_err(|e| e.to_string())?;
    cg.module.define_data(data_id, &dd).map_err(|e| e.to_string())?;

    Ok((cg, main_throws))
}

/// The function being lowered, as effects.rs reads it: its marks and its
/// name in the program (a method's symbol is `Type__name`).
fn note_function(builder: &mut FunctionBuilder, f: &MirFunc, symbol: &str) {
    if !crate::lir::records_sites() {
        return;
    }
    let owner = symbol.strip_suffix(f.name.as_str()).and_then(|s| s.strip_suffix("__"));
    let notes = builder.notes();
    notes.label = match owner {
        Some(o) if !o.is_empty() => format!("{}.{}", o, f.name),
        _ => match f.name.split_once("__operator_") {
            Some((o, op)) => {
                use crate::ast::OpSig;
                let all = [OpSig::Add, OpSig::Sub, OpSig::Mul, OpSig::Div, OpSig::FloorDiv, OpSig::Mod, OpSig::Pow, OpSig::BitXor, OpSig::BitAnd, OpSig::BitOr, OpSig::Shl, OpSig::Shr];
                let all = all.iter().chain(&[OpSig::Lt, OpSig::Gt, OpSig::LtEq, OpSig::GtEq, OpSig::Eq, OpSig::NotEq, OpSig::Index, OpSig::BitNot]);
                let symbol = all.into_iter().find(|s| op.rsplit('_').next() == Some(&format!("{:?}", s))).map_or("", |s| s.symbol());
                format!("{}.operator {}", o, symbol)
            }
            None => f.name.clone(),
        },
    };
    notes.no_alloc = f.decorators.iter().any(|d| d.name == effects::NO_ALLOC);
    notes.no_panic = f.decorators.iter().any(|d| d.name == effects::NO_PANIC);
}

/// An integer of a fixed-width type is one of the type's.
fn note_type(builder: &mut FunctionBuilder, tv: TV) {
    if let Repr::Fix(k) = tv.repr {
        if k.is_int() {
            let (lo, hi) = k.range();
            builder.known(tv.v, lo, hi);
        }
    }
}

/// An expression as a message of effects.rs names it.
fn described(e: &crate::mir::MirExpr) -> std::sync::Arc<str> {
    use MirExprKind as K;
    match &e.kind {
        K::BinOp { op, .. } => format!("`{}`", op.symbol()).into(),
        K::UnaryOp { op: UnOp::Neg, .. } => "the negation".into(),
        K::Call { func, .. } => match &func.kind {
            K::Name(n) if !n.starts_with("__") => format!("`{}(...)`", n).into(),
            K::Attr { name, .. } => format!("`.{}(...)`", name).into(),
            _ => "this call".into(),
        },
        K::Index { .. } => "this index".into(),
        K::Slice { .. } => "this slice".into(),
        K::List(_) => "a list".into(),
        K::Dict(_) => "a dict".into(),
        K::Set(_) => "a set".into(),
        K::Str(_) => "a str".into(),
        K::Name(n) if !n.starts_with("__") => format!("`{}`", n).into(),
        K::Attr { name, .. } => format!("`.{}`", name).into(),
        K::ClosureNew { .. } | K::Lambda { .. } => "a function value".into(),
        K::Display { .. } => "the text of a value".into(),
        _ => "this expression".into(),
    }
}

/// A statement as a message of effects.rs names it.
fn described_stmt(s: &MirStmt) -> std::sync::Arc<str> {
    match &s.kind {
        MirStmtKind::AugAssign { op, .. } => format!("`{}=`", op.symbol()).into(),
        MirStmtKind::Assert { .. } => "`assert`".into(),
        MirStmtKind::Panic { msg: Some(crate::mir::MirExpr { kind: MirExprKind::Str(t), .. }) } => format!("`panic(\"{}\")`", t).into(),
        MirStmtKind::Panic { .. } => "`panic`".into(),
        MirStmtKind::Raise { .. } => "`raise`".into(),
        MirStmtKind::For { .. } => "this loop".into(),
        MirStmtKind::Return { .. } => "this `return`".into(),
        _ => "this statement".into(),
    }
}

/// Ids of the runtime helper functions (declared as imports).
struct RuntimeFns {
    /// the stdlib table's functions by name (src/stdlib.rs: boxes in,
    /// a box out)
    table: std::collections::HashMap<&'static str, FuncId>,
    box_int: FuncId,
    box_float: FuncId,
    box_bool: FuncId,
    box_str: FuncId,
    str_lit: FuncId,
    box_none: FuncId,
    simd_load: FuncId,
    simd_store: FuncId,
    add: FuncId,
    sub: FuncId,
    mul: FuncId,
    div: FuncId,
    mod_: FuncId,
    floordiv: FuncId,
    pow: FuncId,
    bitxor: FuncId,
    bitand: FuncId,
    bitor: FuncId,
    shl: FuncId,
    shr: FuncId,
    neg: FuncId,
    bitnot: FuncId,
    eq: FuncId,
    ne: FuncId,
    lt: FuncId,
    le: FuncId,
    gt: FuncId,
    ge: FuncId,
    truthy: FuncId,
    panic_obj: FuncId,
    frame_push: FuncId,
    frame_pop: FuncId,
    frame_add: FuncId,
    raise_obj: FuncId,
    len: FuncId,
    range: FuncId,
    unbox_int: FuncId,
    class_new: FuncId,
    field_get: FuncId,
    field_set: FuncId,
    slice: FuncId,
    display: FuncId,
    to_int: FuncId,
    to_float: FuncId,
    to_char: FuncId,
    box_char: FuncId,
    index_get: FuncId,
    index_set: FuncId,
    iter_len: FuncId,
    iter_next: FuncId,
    iter_get: FuncId,
    contains: FuncId,
    register_method: FuncId,
    register_display: FuncId,
    call_method: FuncId,
    closure_new: FuncId,
    call_closure: FuncId,
    fn_new: FuncId,
    drop: FuncId,
    retain: FuncId,
    release: FuncId,
    result_is_err: FuncId,
    unbox_char: FuncId,
    len_raw: FuncId,
    index_get_i: FuncId,
    index_set_i: FuncId,
    div_int: FuncId,
    int_overflow: FuncId,
    never_returned: FuncId,
    panic_msg: FuncId,
    ptr_debug_flag: FuncId,
    box_num: FuncId,
    num_convert: FuncId,
    mod_int: FuncId,
    mod_float: FuncId,
    floordiv_float: FuncId,
    pow_int: FuncId,
    pow_float: FuncId,
    shl_int: FuncId,
    num_round: FuncId,
    float_to_bits: FuncId,
    float_from_bits: FuncId,
    num_round_int: FuncId,
    shr_int: FuncId,
    float_to_int: FuncId,
    int_raw: FuncId,
    float_raw: FuncId,
    char_raw: FuncId,
    char_of_int: FuncId,
    range_check_step: FuncId,
    field_get_i: FuncId,
    field_set_i: FuncId,
    field_get_raw: FuncId,
    field_set_raw: FuncId,
    iter_get_raw: FuncId,
    box_ptr: FuncId,
    /// a fresh box of a tag (the runtime library's lists)
    box_new: FuncId,
    /// a box key's hash (the runtime library's dicts and sets)
    value_hash: FuncId,
    /// the C allocator (std.ptr's memory)
    calloc: FuncId,
    realloc: FuncId,
    free: FuncId,
    ptr_null: FuncId,
    unbox_ptr: FuncId,
    ptr_release: FuncId,
    /// std.ptr's free and resize: through a box, and resize's raw
    ptr_free: FuncId,
    ptr_realloc: FuncId,
    ptr_resize: FuncId,
    str_cstr: FuncId,
    str_from_cstr: FuncId,
    unbox_float: FuncId,
    ensure_init: FuncId,
    export_leave: FuncId,
    py_run: FuncId,
    py_eval: FuncId,
    tuple_new: FuncId,
    type_named: FuncId,
    type_of: FuncId,
    future_new: FuncId,
    gen_new: FuncId,
    gen_list: FuncId,
    gen_resume: FuncId,
    gen_take_error: FuncId,
    gen_value: FuncId,
    gen_yield: FuncId,
    await_: FuncId,
    block_on: FuncId,
    spawn_async: FuncId,
    par_map: FuncId,
    sleep: FuncId,
    gather: FuncId,
    spawn_local: FuncId,
    unwind_drop: FuncId,
    unwind_enter: FuncId,
    unwind_leave: FuncId,
    global_get: FuncId,
    global_set: FuncId,
    global_get_i: FuncId,
    global_set_i: FuncId,
    global_cell: FuncId,
    argv: FuncId,
    perf_counter: FuncId,
    exit: FuncId,
    format: FuncId,
    simd_new: FuncId,
    simd_bits: FuncId,
    simd_alloc: FuncId,
    register_operator: FuncId,
    enum_new: FuncId,
    unwrap_or_pass: FuncId,
    propagate: FuncId,
    with_unwrap: FuncId,
    enum_is_variant: FuncId,
    enum_payload: FuncId,
    exception_new: FuncId,
    error_is: FuncId,
    result_ok: FuncId,
    result_err: FuncId,
}

/// A simd's vector shape (any width: src/lir): lane type, vector type,
/// lane count, the lanes' box tag, float lanes, signed lanes, the lane's
/// fixed-width kind (None for `int` and `float`).
struct ClifShape {
    lane: crate::lir::Ty,
    vty: crate::lir::Ty,
    n: i64,
    tag: i64,
    float: bool,
    signed: bool,
    num: Option<crate::num::Num>,
}

/// A vector operation's second operand: a vector, or one lane's value
/// (in every lane).
#[derive(Clone, Copy)]
enum VecArg {
    Vec(Value),
    Lane(Value),
}

fn declare_rt<M: Module>(
    module: &mut M,
    name: &str,
    params: &[crate::lir::Ty],
    ret: Option<crate::lir::Ty>,
) -> Result<FuncId, String> {
    let mut sig = module.make_signature();
    for p in params {
        // a C function reads an 8-bit argument as extended to its
        // register (what clang and gcc emit): Cranelift extends only on
        // request, and on x86-64 a comparison sets the low byte alone
        if *p == types::I8 {
            sig.params.push(AbiParam::new(*p).uext());
        } else {
            sig.params.push(AbiParam::new(*p));
        }
    }
    if let Some(r) = ret {
        sig.returns.push(AbiParam::new(r));
    }
    module.declare_function(name, Linkage::Import, &sig).map_err(|e| e.to_string())
}

/// The runtime helpers the fast builtin-method table calls (see
/// `codegen::fast_method`), by symbol.
fn declare_fast_fns<M: Module>(module: &mut M) -> Result<HashMap<String, FuncId>, String> {
    let p = types::I64;
    let mut out = HashMap::new();
    for (sym, params, ret) in [
        ("pat_contains", vec![p, p], Some(p)),
        ("pat_len_raw", vec![p], Some(p)),
        ("pat_is_some", vec![p], Some(p)),
        ("pat_is_none", vec![p], Some(p)),
        ("pat_is_ok", vec![p], Some(p)),
        ("pat_is_err", vec![p], Some(p)),
        ("pat_unwrap", vec![p], Some(p)),
        ("pat_expect", vec![p, p], Some(p)),
        ("pat_unwrap_bad", vec![p, p, p], Some(p)),
        ("pat_unwrap_or", vec![p, p], Some(p)),
        ("pat_task_join", vec![p], Some(p)),
        ("pat_task_detach", vec![p], None),
        ("pat_future_detach", vec![p], None),
    ] {
        out.insert(sym.to_string(), declare_rt(module, sym, &params, ret)?);
    }
    Ok(out)
}

fn declare_runtime_fns<M: Module>(module: &mut M) -> Result<RuntimeFns, String> {
    let p = types::I64;
    let mut table = std::collections::HashMap::new();
    for f in crate::stdlib::RT_FNS.iter().filter(|f| !f.symbol.is_empty()) {
        let params = vec![p; crate::stdlib::arity(f.sig)];
        table.insert(f.name, declare_rt(module, f.symbol, &params, Some(p))?);
    }
    Ok(RuntimeFns {
        table,
        box_int: declare_rt(module, "pat_box_int", &[p], Some(p))?,
        box_float: declare_rt(module, "pat_box_float", &[types::F64], Some(p))?,
        box_bool: declare_rt(module, "pat_box_bool", &[types::I8], Some(p))?,
        box_str: declare_rt(module, "pat_box_str", &[p], Some(p))?,
        str_lit: declare_rt(module, "pat_str_lit", &[p, types::I64], Some(p))?,
        box_none: declare_rt(module, "pat_box_none", &[], Some(p))?,
        simd_load: declare_rt(module, "pat_simd_load", &[types::I64, types::I64, p], Some(p))?,
        simd_store: declare_rt(module, "pat_simd_store", &[p, p], None)?,
        add: declare_rt(module, "pat_add", &[p, p], Some(p))?,
        sub: declare_rt(module, "pat_sub", &[p, p], Some(p))?,
        mul: declare_rt(module, "pat_mul", &[p, p], Some(p))?,
        div: declare_rt(module, "pat_div", &[p, p], Some(p))?,
        mod_: declare_rt(module, "pat_mod", &[p, p], Some(p))?,
        floordiv: declare_rt(module, "pat_floordiv", &[p, p], Some(p))?,
        pow: declare_rt(module, "pat_pow", &[p, p], Some(p))?,
        bitxor: declare_rt(module, "pat_bitxor", &[p, p], Some(p))?,
        bitand: declare_rt(module, "pat_bitand", &[p, p], Some(p))?,
        bitor: declare_rt(module, "pat_bitor", &[p, p], Some(p))?,
        shl: declare_rt(module, "pat_shl", &[p, p], Some(p))?,
        shr: declare_rt(module, "pat_shr", &[p, p], Some(p))?,
        neg: declare_rt(module, "pat_neg", &[p], Some(p))?,
        bitnot: declare_rt(module, "pat_bitnot", &[p], Some(p))?,
        eq: declare_rt(module, "pat_eq", &[p, p], Some(p))?,
        ne: declare_rt(module, "pat_ne", &[p, p], Some(p))?,
        lt: declare_rt(module, "pat_lt", &[p, p], Some(p))?,
        le: declare_rt(module, "pat_le", &[p, p], Some(p))?,
        gt: declare_rt(module, "pat_gt", &[p, p], Some(p))?,
        ge: declare_rt(module, "pat_ge", &[p, p], Some(p))?,
        truthy: declare_rt(module, "pat_truthy", &[p], Some(types::I8))?,
        panic_obj: declare_rt(module, "pat_panic_obj", &[p], None)?,
        frame_push: declare_rt(module, "pat_frame_push", &[p], None)?,
        frame_pop: declare_rt(module, "pat_frame_pop", &[], None)?,
        frame_add: declare_rt(module, "pat_frame_add", &[p, types::I64], None)?,
        raise_obj: declare_rt(module, "pat_raise_obj", &[p], None)?,
        len: declare_rt(module, "pat_len", &[p], Some(p))?,
        range: declare_rt(module, "pat_range", &[p, p, p], Some(p))?,
        unbox_int: declare_rt(module, "pat_unbox_int", &[p], Some(p))?,
        class_new: declare_rt(module, "pat_class_new", &[p, p, p, p], Some(p))?,
        field_get: declare_rt(module, "pat_field_get", &[p, p], Some(p))?,
        field_set: declare_rt(module, "pat_field_set", &[p, p, p], None)?,
        slice: declare_rt(module, "pat_slice", &[p, p, p], Some(p))?,
        display: declare_rt(module, "pat_display", &[p], Some(p))?,
        to_int: declare_rt(module, "pat_int", &[p], Some(p))?,
        to_float: declare_rt(module, "pat_float", &[p], Some(p))?,
        to_char: declare_rt(module, "pat_char", &[p], Some(p))?,
        box_char: declare_rt(module, "pat_box_char", &[p], Some(p))?,
        index_get: declare_rt(module, "pat_index_get", &[p, p], Some(p))?,
        index_set: declare_rt(module, "pat_index_set", &[p, p, p], None)?,
        iter_len: declare_rt(module, "pat_iter_len", &[p], Some(p))?,
        iter_next: declare_rt(module, "pat_iter_next", &[p, types::I64], Some(p))?,
        iter_get: declare_rt(module, "pat_iter_get", &[p, p], Some(p))?,
        contains: declare_rt(module, "pat_contains", &[p, p], Some(p))?,
        register_method: declare_rt(module, "pat_register_method", &[p, p, p], None)?,
        register_display: declare_rt(module, "pat_register_display", &[p, p], None)?,
        call_method: declare_rt(module, "pat_call_method", &[p, p, p, p], Some(p))?,
        closure_new: declare_rt(module, "pat_closure_new", &[p, p, types::I64, p, p, types::I64, p], Some(p))?,
        call_closure: declare_rt(module, "pat_call_closure", &[p, p, p], Some(p))?,
        fn_new: declare_rt(module, "pat_fn_new", &[p, p, types::I64, p, types::I64, p], Some(p))?,
        drop: declare_rt(module, "pat_drop", &[p], None)?,
        retain: declare_rt(module, "pat_retain", &[p], Some(p))?,
        release: declare_rt(module, "pat_release", &[p], None)?,
        result_is_err: declare_rt(module, "pat_result_is_err", &[p], Some(types::I8))?,
        unbox_char: declare_rt(module, "pat_unbox_char", &[p], Some(types::I64))?,
        len_raw: declare_rt(module, "pat_len_raw", &[p], Some(types::I64))?,
        index_get_i: declare_rt(module, "pat_index_get_i", &[p, types::I64], Some(p))?,
        index_set_i: declare_rt(module, "pat_index_set_i", &[p, types::I64, p], None)?,
        div_int: declare_rt(module, "pat_div_int", &[types::I64, types::I64], Some(types::I64))?,
        int_overflow: declare_rt(module, "pat_int_overflow", &[], None)?,
        never_returned: declare_rt(module, "pat_never_returned", &[], None)?,
        panic_msg: declare_rt(module, "pat_panic_msg", &[p], None)?,
        ptr_debug_flag: declare_rt(module, "pat_ptr_debug_flag", &[], Some(types::I32))?,
        box_num: declare_rt(module, "pat_box_num", &[types::I64, types::I64], Some(p))?,
        num_convert: declare_rt(module, "pat_num_convert", &[types::I64, p], Some(p))?,
        mod_int: declare_rt(module, "pat_mod_int", &[types::I64, types::I64], Some(types::I64))?,
        mod_float: declare_rt(module, "pat_mod_float", &[types::F64, types::F64], Some(types::F64))?,
        floordiv_float: declare_rt(module, "pat_floordiv_float", &[types::F64, types::F64], Some(types::F64))?,
        pow_int: declare_rt(module, "pat_pow_int", &[types::I64, types::I64], Some(types::I64))?,
        pow_float: declare_rt(module, "pat_pow_float", &[types::F64, types::F64], Some(types::F64))?,
        shl_int: declare_rt(module, "pat_shl_int", &[types::I64, types::I64], Some(types::I64))?,
        num_round: declare_rt(module, "pat_num_round", &[types::I64, types::F64], Some(types::F64))?,
        float_to_bits: declare_rt(module, "pat_float_to_bits", &[p], Some(types::I64))?,
        float_from_bits: declare_rt(module, "pat_float_from_bits", &[types::I64, types::I64], Some(p))?,
        num_round_int: declare_rt(module, "pat_num_round_int", &[types::I64, types::I64, types::I64], Some(types::F64))?,
        shr_int: declare_rt(module, "pat_shr_int", &[types::I64, types::I64], Some(types::I64))?,
        float_to_int: declare_rt(module, "pat_float_to_int", &[types::F64], Some(types::I64))?,
        int_raw: declare_rt(module, "pat_int_raw", &[p], Some(types::I64))?,
        float_raw: declare_rt(module, "pat_float_raw", &[p], Some(types::F64))?,
        char_raw: declare_rt(module, "pat_char_raw", &[p], Some(types::I64))?,
        char_of_int: declare_rt(module, "pat_char_of_int", &[types::I64], Some(types::I64))?,
        range_check_step: declare_rt(module, "pat_range_check_step", &[types::I64], None)?,
        field_get_i: declare_rt(module, "pat_field_get_i", &[p, types::I64], Some(p))?,
        field_set_i: declare_rt(module, "pat_field_set_i", &[p, types::I64, p], None)?,
        field_get_raw: declare_rt(module, "pat_field_get_raw", &[p, types::I64, types::I64], Some(types::I64))?,
        field_set_raw: declare_rt(module, "pat_field_set_raw", &[p, types::I64, types::I64, types::I64], None)?,
        iter_get_raw: declare_rt(module, "pat_iter_get_raw", &[p, types::I64, types::I64], Some(types::I64))?,
        box_ptr: declare_rt(module, "pat_box_ptr", &[p, p], Some(p))?,
        calloc: declare_rt(module, "calloc", &[p, p], Some(p))?,
        box_new: declare_rt(module, "pat_box_new", &[p, p], Some(p))?,
        value_hash: declare_rt(module, "pat_value_hash", &[p], Some(p))?,
        realloc: declare_rt(module, "realloc", &[p, p], Some(p))?,
        free: declare_rt(module, "free", &[p], None)?,
        ptr_null: declare_rt(module, "pat_ptr_null", &[], Some(p))?,
        unbox_ptr: declare_rt(module, "pat_unbox_ptr", &[p], Some(p))?,
        ptr_release: declare_rt(module, "pat_ptr_release", &[p], None)?,
        ptr_free: declare_rt(module, "pat_ptr_free", &[p], None)?,
        ptr_realloc: declare_rt(module, "pat_ptr_realloc", &[p, types::I64, types::I64], Some(p))?,
        ptr_resize: declare_rt(module, "pat_ptr_resize", &[p, types::I64, types::I64], Some(p))?,
        str_cstr: declare_rt(module, "pat_str_cstr", &[p], Some(p))?,
        str_from_cstr: declare_rt(module, "pat_str_from_cstr", &[p], Some(p))?,
        unbox_float: declare_rt(module, "pat_unbox_float", &[p], Some(types::F64))?,
        ensure_init: declare_rt(module, "pat_ensure_init", &[], None)?,
        export_leave: declare_rt(module, "pat_export_leave", &[], None)?,
        py_run: declare_rt(module, "pat_py_run", &[p], Some(p))?,
        py_eval: declare_rt(module, "pat_py_eval", &[p], Some(p))?,
        tuple_new: declare_rt(module, "pat_tuple_new", &[p, p], Some(p))?,
        type_named: declare_rt(module, "pat_type_named", &[p], Some(p))?,
        type_of: declare_rt(module, "pat_type_of", &[p], Some(p))?,
        future_new: declare_rt(module, "pat_future_new", &[p, p, p], Some(p))?,
        gen_new: declare_rt(module, "pat_gen_new", &[p, p, types::I64, types::I64], Some(p))?,
        gen_resume: declare_rt(module, "pat_gen_resume", &[p], Some(types::I64))?,
        gen_list: declare_rt(module, "pat_gen_list", &[p], Some(p))?,
        gen_take_error: declare_rt(module, "pat_gen_take_error", &[p], Some(p))?,
        gen_value: declare_rt(module, "pat_gen_value", &[p], Some(types::I64))?,
        gen_yield: declare_rt(module, "pat_gen_yield", &[types::I64], Some(p))?,
        await_: declare_rt(module, "pat_await", &[p], Some(p))?,
        block_on: declare_rt(module, "pat_block_on", &[p], Some(p))?,
        spawn_async: declare_rt(module, "pat_spawn_async", &[p, p, p, p], Some(p))?,
        par_map: declare_rt(module, "pat_par_map", &[p, p], Some(p))?,
        sleep: declare_rt(module, "pat_sleep", &[p], Some(p))?,
        gather: declare_rt(module, "pat_gather", &[p], Some(p))?,
        spawn_local: declare_rt(module, "pat_spawn_local", &[p, p], Some(p))?,
        unwind_drop: declare_rt(module, "pat_unwind_drop", &[p], None)?,
        unwind_enter: declare_rt(module, "pat_unwind_enter", &[], None)?,
        unwind_leave: declare_rt(module, "pat_unwind_leave", &[], None)?,
        global_get: declare_rt(module, "pat_global_get", &[p], Some(p))?,
        global_set: declare_rt(module, "pat_global_set", &[p, p], None)?,
        global_get_i: declare_rt(module, "pat_global_get_i", &[types::I64, p], Some(p))?,
        global_set_i: declare_rt(module, "pat_global_set_i", &[types::I64, p], None)?,
        global_cell: declare_rt(module, "pat_global_cell", &[p, p, types::I64], None)?,
        argv: declare_rt(module, "pat_argv", &[], Some(p))?,
        perf_counter: declare_rt(module, "pat_perf_counter", &[], Some(types::F64))?,
        exit: declare_rt(module, "pat_exit", &[types::I64], None)?,
        format: declare_rt(module, "pat_format", &[p, p], Some(p))?,
        simd_new: declare_rt(module, "pat_simd_new", &[p, types::I64], Some(p))?,
        simd_bits: declare_rt(module, "pat_simd_bits", &[p], Some(p))?,
        simd_alloc: declare_rt(module, "pat_simd_alloc", &[types::I64, types::I64], Some(p))?,
        register_operator: declare_rt(module, "pat_register_operator", &[p, p, p, p], None)?,
        enum_new: declare_rt(module, "pat_enum_new", &[p, p, p, p], Some(p))?,
        unwrap_or_pass: declare_rt(module, "pat_unwrap_or_pass", &[p], Some(p))?,
        propagate: declare_rt(module, "pat_propagate", &[p], Some(p))?,
        with_unwrap: declare_rt(module, "pat_with_unwrap", &[p], Some(p))?,
        enum_is_variant: declare_rt(module, "pat_enum_is_variant", &[p, p], Some(types::I8))?,
        enum_payload: declare_rt(module, "pat_enum_payload", &[p, p], Some(p))?,
        exception_new: declare_rt(module, "pat_exception_new", &[p, p], Some(p))?,
        error_is: declare_rt(module, "pat_error_is", &[p, p], Some(types::I8))?,
        result_ok: declare_rt(module, "pat_result_ok", &[p], Some(p))?,
        result_err: declare_rt(module, "pat_result_err", &[p], Some(p))?,
    })
}

struct Codegen<M: Module> {
    /// the symbol of the function being defined
    defining: String,
    module: M,
    /// a REPL snippet: the functions compiled before (see `Reuse`)
    reuse: Option<Reuse>,
    /// the snippet's functions compiled before: imported (by symbol)
    reused: HashSet<String>,
    /// method and operator impl names (`Type__name`): called through the
    /// runtime's wrappers when dispatched, so they keep the
    /// callee-retains convention for `own` parameters
    dispatched: HashSet<String>,
    /// the fingerprints of the functions the snippet compiles
    fingerprints: HashMap<String, u64>,
    /// the type whose method's ABI is being made (`by_ref_params`' key)
    abi_owner: std::cell::RefCell<Option<String>>,
    /// the by-address parameters of the functions the snippet compiles
    by_ref_out: std::cell::RefCell<HashMap<String, Vec<String>>>,
    /// the runtime library's functions as built (runtime/*.pat), by
    /// function id: inlined into their callers (Cranelift inlines
    /// nothing by itself; the library's operations are small calls)
    library_bodies: HashMap<u32, bool>,
    /// while the library is compiled: its functions, built and not yet
    /// defined (each is defined once every body is known)
    library_pending: Option<Vec<(FuncId, Context)>>,
    /// the library's slow paths (`__..._slow`): kept out of line
    library_slow: HashSet<u32>,
    /// the functions of a domain module (std.plot, std.dataframe...):
    /// inlined into their callers only when small (INLINE_CAP)
    library_capped: HashSet<u32>,
    /// the function being built returns nothing and only statements call
    /// it: a library's (src/mir_lib.rs), one of `func_void`; it returns
    /// 0, no none
    void_fn: bool,
    pointer_type: crate::lir::Ty,
    rt: RuntimeFns,
    /// pat function name → Cranelift function id
    funcs: HashMap<String, FuncId>,
    /// the top-level functions declared without a result (they return
    /// none: the immortal none, which needs no release)
    func_none: std::collections::HashSet<String>,
    /// those among them that only statements call, in a program without an
    /// operating system (codegen::statement_only)
    func_void: std::collections::HashSet<String>,
    /// class name → field names (for construction)
    classes: HashMap<String, Vec<String>>,
    /// variant name → (enum name, payload arity) — for construction
    /// (user enums from EnumDef stmts + the prelude's Option/Result)
    variants: HashMap<String, (String, usize)>,
    /// the enum layouts (typed MIR: codegen/layout.rs)
    layouts: std::cell::RefCell<crate::codegen::layout::Layouts>,
    /// each function's parameters that are `own` (by FuncId, all params
    /// incl. the receiver first): the callee takes the caller's
    /// reference (no retain on entry, no release after the call)
    own_params: HashMap<u32, Vec<bool>>,
    /// (class name, method name, trampoline func id) — registered at the
    /// start of pat_main
    method_regs: Vec<(String, String, FuncId)>,
    /// (class name, trampoline func id) of the Display impls
    display_regs: Vec<(String, FuncId)>,
    /// (class name, trait name, symbol, operator func id) — registered at
    /// the start of pat_main
    operator_regs: Vec<(String, String, String, FuncId)>,
    /// Active try frames (loop depth at push) — for popping on early
    /// exits (return/break/continue) inside a try body.
    try_frames: Vec<usize>,
    /// the drop scopes of the function being lowered (innermost last)
    drop_scopes: Vec<DropScope>,
    /// top-level function name → declares `throws` (its low-level return
    /// is the Result error channel)
    func_throws: HashMap<String, bool>,
    /// which top-level functions are `async def` (a call returns a Future)
    func_async: HashSet<String>,
    /// the `extern "C"` declarations (name → declaration) and their
    /// imported C functions
    externs: HashMap<String, crate::ast::ExternFn>,
    extern_ids: HashMap<String, FuncId>,
    /// the C functions std.math calls (libm's, CORE-MATH's), declared at
    /// their first call (a program's own `extern` of the name is then
    /// never the builtin)
    libm: HashMap<String, FuncId>,
    /// the `export def` functions (C-ABI wrappers are emitted last)
    exports: Vec<MirFunc>,
    /// the current function's low-level return is the Result error
    /// channel (a throwing top-level function; methods keep raw returns
    /// since their calls are runtime-dispatched)
    current_returns_result: bool,
    /// lowering the module's top-level statements (they bind globals)
    in_top: bool,
    /// fresh-name counter for lifted try-body functions
    try_counter: usize,
    /// lifted `__spawnN` functions (spawned expressions)
    spawn_counter: usize,
    /// Indirect variables (`var T` params / captured-by-ref): name →
    /// address (i64 Value). Accessed through the address, not a local
    /// stack slot.
    indirect: HashMap<String, (Value, Repr)>,
    /// the typed ABI of every directly called function: the parameter
    /// representations and the result's
    func_sigs: HashMap<String, (Vec<Repr>, Repr)>,
    /// each top-level function's parameter names, in order (a function
    /// value's kinds string carries them after its NUL: frameworks read
    /// a handler's parameters by name)
    func_param_names: HashMap<String, Vec<String>>,
    /// each top-level function's parameters' constraints, when one has
    /// some: a JSON array (null or an object a parameter), after the
    /// names in the kinds string (`int[ge=1]`'s `{"ge":1}`)
    func_param_constraints: HashMap<String, String>,
    /// each function's parameters' literal defaults: a JSON array of `[value]`
    /// or `[]` per parameter (the function value's kinds string, after the
    /// constraints)
    func_param_defaults: HashMap<String, String>,
    /// the module-local `pat_ptr_dbg` global (set once in pat_init)
    ptr_debug: Option<crate::lir::compat::DataId>,
    /// an ABI imposed on the next function defined (lifted try bodies
    /// take their captures' representations; operator impls are
    /// called by the runtime with boxed operands)
    abi_override: Option<(Vec<Repr>, Repr)>,
    /// the result representation of the function being lowered
    current_ret_repr: Repr,
    /// an enum-returning function's result aggregate (the caller's)
    current_out: Option<Value>,
    /// for the next lifted try-body definition: what each by-address
    /// (`var T`) capture's slot holds
    lifted_indirect_reprs: HashMap<String, Repr>,
    /// every class/enum method, pre-declared: (type, method) → its
    /// function, typed ABI and whether it throws — a call on a receiver
    /// of known type goes straight to it
    method_fids: HashMap<(String, String), (FuncId, (Vec<Repr>, Repr), bool)>,
    /// Each declared function's `var` parameters (by position, the
    /// receiver first), by id: a call writes an enum argument's place
    /// back after the call
    var_params: HashMap<u32, Vec<bool>>,
    /// a counter naming a written-back argument's temporaries
    wb_counter: usize,
    /// (type name, operator symbol) → the impl's id, typed ABI and
    /// whether it throws (an operator on a known type is a direct call)
    operator_fids: HashMap<(String, String), (FuncId, (Vec<Repr>, Repr), bool)>,
    /// the fast builtin-method helpers, by symbol
    fast_fns: HashMap<String, FuncId>,
    /// class name → its fields' storage kinds (one char each: 'i', 'f',
    /// 'o', 'c' raw scalars, 'b' a box)
    class_kinds: HashMap<String, String>,
    /// the parameters of the function being lowered whose slot is a
    /// borrow of the caller's reference (never rebound, moved or deleted
    /// in the body): not retained on entry, not released at the end
    borrowed_params: HashSet<String>,
    /// the slots of the function being lowered a `move` has NULLed on
    /// some path: their scope-end release tests the slot first (no call
    /// for a value moved out)
    moved_slots: HashSet<StackSlot>,
    /// an owned temporary's value → the slot guarding it: the slot is
    /// registered in the current drop scope (released at its end when it
    /// still holds a value), so an error raised while a later
    /// sub-expression runs releases the temporary too; a consumer that
    /// uses the value nulls the slot (`release_all`/`disarm_all`)
    /// the current function's panic frame: pushed at entry when it has
    /// owning slots (pat_frame_push), its slot addresses appended as
    /// they register (pat_frame_add), popped at every exit
    frame_pushed: bool,
    /// the count of binding sites registered in the pushed frame (the
    /// next one's index)
    frame_n: i64,
    /// the function's frame plan (`frame_plan`): by binding name, whether
    /// its slot registers in the panic frame
    frame_names: HashMap<String, bool>,
    /// the slots registered in the panic frame: NULLed when their scope
    /// ends (the walk must not release a value dropped already)
    framed_slots: HashSet<StackSlot>,
    /// which types can run a `drop` when released
    drop_types: DropTypes,
    /// owned temporaries live during an expression's evaluation: released
    /// by `release_all`/`disarm_all` when their consumer used them, or by
    /// `emit_drops_all` (always a terminal path: return, raise, error
    /// propagation) when a later sub-expression raised first
    pending_temps: Vec<Value>,
    /// the owned temporaries a panic must drop, each in a slot of the
    /// function's panic frame while its consumer holds it
    temps: TempSlots,
    /// lowering the body of the module's entry point itself (not a
    /// function lifted out of it): its frame holds temporaries only
    top_body: bool,
    /// can the class of the method being defined run a `drop`? (none: not
    /// a method)
    self_can_drop: Option<bool>,
    /// the parameters of the function being lowered that are shared
    /// borrows (not `var`, not `own`, never rebound or shadowed in the
    /// body), `self` of a `def m(self)` included: no argument of a call
    /// can give a place reached from one a new value, so a box read there
    /// needs no hold while later arguments run
    frozen_params: HashSet<String>,
    /// lifted lambda / function-value name → trampoline FuncId
    /// (generated once per function)
    fn_tramps: HashMap<String, FuncId>,
    /// The trampoline being built is a future's (`{name}__ft`): it takes
    /// the future's reference to each `own` argument (the slot cleared),
    /// which the call then consumes.
    tramp_hands_over: bool,
    /// lifted lambda / function-value name → its typed entry and ABI key
    /// (none when its ABI has no Result layout)
    fn_directs: HashMap<String, Option<(FuncId, i64)>>,
    /// top-level binding names (globals, runtime-managed: the entry
    /// point initializes them before any function runs)
    globals: std::collections::HashSet<String>,
    /// each global's index in the runtime's slot array (fixed here; the
    /// REPL, whose snippets redefine globals, keeps them by name)
    global_index: std::collections::HashMap<String, i64>,
    /// the globals of a scalar type: raw payload bits in the runtime
    global_repr: std::collections::HashMap<String, Repr>,
    /// the globals that are initialised data, without a set flag: the
    /// declaration's place in the top-level statements, the value's bits
    /// (codegen::static_globals)
    global_static: std::collections::HashMap<String, (usize, crate::codegen::StaticValue)>,
    /// those whose value is there at every read (codegen::always_set)
    global_set: HashSet<String>,
    /// the globals bound once to a literal: a read is the literal
    global_consts: std::collections::HashMap<String, crate::mir::MirExpr>,
    /// the top-level tables (codegen::global_tables): an element read is
    /// a load from the table's data, its length a constant
    global_tables: std::collections::HashMap<String, crate::codegen::GlobalTable>,
    /// a table's data, declared at its first read
    table_data: std::collections::HashMap<String, crate::lir::compat::DataId>,
    /// the memory of the tables whose address the program takes
    /// (codegen::table_addresses)
    tables: std::collections::HashMap<String, Vec<u8>>,
    /// a scalar global's memory (module data: its value, and whether it
    /// is set): a read and a write are a load and a store
    global_data: std::collections::HashMap<String, crate::lir::compat::DataId>,
    /// a REPL session's scalar global: its cell's address (as
    /// `global_data`'s memory, owned by the session)
    global_cells: std::collections::HashMap<String, i64>,
    /// the cells `pat_init` binds in the runtime's table (Reuse)
    cell_binds: Vec<(String, i64, i64)>,
    /// top-level function name → total param count (for trampolines)
    func_param_counts: HashMap<String, usize>,
    /// string → data id (dedupes string data objects)
    str_data: HashMap<String, crate::lir::compat::DataId>,
    /// each string literal's word holding its box, by string
    lit_data: HashMap<String, crate::lir::compat::DataId>,
    /// the same words in the order they were declared: `pat_init` makes
    /// each literal's box and stores it there
    lit_order: Vec<(String, crate::lir::compat::DataId)>,
    data_counter: usize,
}

/// Which types' release can run a `drop` (spec/types.md: a panic runs
/// the drops of the values in scope). A panic frame registers only the
/// slots whose value can: a class with a `drop` method (std's File,
/// GzFile, BgzfReader, Conn, Listener, Regex, Pty, Device, GpuBuffer,
/// Kernel, GpuBatch are such classes), a value the runtime releases with
/// an effect of its own (a lock's guard, a channel, a generator, a task,
/// a future), and a value that can hold one: a list, set, dict, tuple,
/// Option, Result or user enum through its elements, a class through its
/// fields, an Arc, Rc, Mutex or RwLock through its value, a closure (its
/// captures are not in its type: always), looked through to any depth.
/// A type not known here (a type parameter not instanced, an unknown
/// class, an untyped value) can: the frame registers it.
#[derive(Default)]
struct DropTypes {
    /// each class, an instance of a generic one by its instance's name
    /// (`Pair[int, Res]`, its fields' types substituted): its type
    /// parameters, its fields' types, whether it has a `drop` method
    classes: HashMap<String, (Vec<String>, Vec<crate::ast::TypeExpr>, bool)>,
    /// each user enum: its type parameters and every payload's type
    enums: HashMap<String, (Vec<String>, Vec<crate::ast::TypeExpr>)>,
    /// the answers given, by the type as written
    memo: std::cell::RefCell<HashMap<String, bool>>,
    /// the module's globals: whether a value bound to one can drop
    globals: HashMap<String, bool>,
}

impl DropTypes {
    /// Can releasing a value of this type run a `drop`?
    fn can_drop(&self, t: &crate::check::Type) -> bool {
        let key = crate::check::fmt_type(t);
        if let Some(&b) = self.memo.borrow().get(&key) {
            return b;
        }
        // only the asked type's answer is kept: one found under a type
        // still being looked at (a recursive type) leaves that one out
        let b = self.walk(t, &mut HashSet::new());
        self.memo.borrow_mut().insert(key, b);
        b
    }

    /// An untyped value (a node a backend built) can.
    fn can_drop_opt(&self, t: Option<&crate::check::Type>) -> bool {
        t.map_or(true, |t| self.can_drop(t))
    }

    fn walk(&self, t: &crate::check::Type, seen: &mut HashSet<String>) -> bool {
        use crate::check::Type as T;
        match t {
            T::Int | T::Float | T::Num(_) | T::Const(_) | T::Simd(..) | T::Array(..) | T::Bool | T::Str | T::Char | T::None => false,
            // a type descriptor; a pointer's memory (freed, nothing run)
            T::Type | T::Never | T::Ptr(_) => false,
            T::List(x) | T::Set(x) | T::Option(x) | T::Ref(x) | T::MutRef(x) | T::Own(x) => self.walk(x, seen),
            T::Dict(k, v) | T::Result(k, v) => self.walk(k, seen) || self.walk(v, seen),
            T::Tuple(ts) => ts.iter().any(|x| self.walk(x, seen)),
            T::Class(n, args) | T::Enum(n, args) => self.named(n, args, seen),
            // a builtin error is its type's name and a message; a class
            // raised as an error is looked at as a class
            T::Error(n) => self.classes.contains_key(n) && self.named(n, &[], seen),
            T::Function(..) | T::Variadic(..) | T::Task(_) | T::Future(_) | T::TypeParam(_) | T::Any | T::Var(_) => true,
        }
    }

    /// A class or an enum by name, at these type arguments.
    fn named(&self, n: &str, args: &[crate::check::Type], seen: &mut HashSet<String>) -> bool {
        match n {
            "range" | "Atomic" | "CoopMat" => return false,
            "Arc" | "Rc" | "Mutex" | "RwLock" => return args.is_empty() || args.iter().any(|a| self.walk(a, seen)),
            "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" | "Channel" | "Iterator" | "Iterable" => return true,
            _ => {}
        }
        let key = crate::check::fmt_type(&crate::check::Type::Class(n.to_string(), args.to_vec()));
        // a type met again inside itself adds nothing: its other parts
        // decide
        if !seen.insert(key.clone()) {
            return false;
        }
        let (params, parts) = if let Some((params, fields, has_drop)) = self.classes.get(&key).or_else(|| self.classes.get(n)) {
            if *has_drop {
                return true;
            }
            (params, fields)
        } else if let Some((params, payloads)) = self.enums.get(n) {
            (params, payloads)
        } else {
            return true;
        };
        let subst: HashMap<&str, &crate::check::Type> = params.iter().map(|p| p.as_str()).zip(args.iter()).collect();
        parts.iter().any(|p| {
            let t = self.type_of(p, &subst);
            self.walk(&t, seen)
        })
    }

    /// A declared field's or payload's type, its type parameters
    /// substituted (a parameter not given stays one: it can drop).
    fn type_of(&self, te: &crate::ast::TypeExpr, subst: &HashMap<&str, &crate::check::Type>) -> crate::check::Type {
        use crate::ast::TypeExpr as X;
        use crate::check::Type as T;
        let bx = |t: T| Box::new(t);
        match te {
            X::Constrained { base, .. } => self.type_of(base, subst),
            X::Ref(x) => T::Ref(bx(self.type_of(x, subst))),
            X::MutRef(x) => T::MutRef(bx(self.type_of(x, subst))),
            X::Own(x) => T::Own(bx(self.type_of(x, subst))),
            X::Tuple(ts) => T::Tuple(ts.iter().map(|t| self.type_of(t, subst)).collect()),
            X::Function { .. } => T::Function(vec![], bx(T::None)),
            X::Const(v) => T::Const(*v),
            X::Expr(_) => T::Any,
            X::Name(n) => match subst.get(n.as_str()) {
                Some(t) => (*t).clone(),
                None => match n.as_str() {
                    "int" => T::Int,
                    "float" => T::Float,
                    "bool" => T::Bool,
                    "str" => T::Str,
                    "char" => T::Char,
                    "none" => T::None,
                    "Never" if !self.enums.contains_key("Never") && !self.classes.contains_key("Never") => T::None,
                    "type" => T::Type,
                    w if crate::num::Num::from_name(w).is_some() => T::Num(crate::num::Num::from_name(w).unwrap()),
                    w if self.enums.contains_key(w) => T::Enum(w.to_string(), vec![]),
                    w => T::Class(w.to_string(), vec![]),
                },
            },
            X::Generic { name, args } => {
                let mut a: Vec<T> = args.iter().map(|t| self.type_of(t, subst)).collect();
                let mut next = || if a.is_empty() { T::Any } else { a.remove(0) };
                match name.as_str() {
                    "list" => T::List(bx(next())),
                    "set" => T::Set(bx(next())),
                    "Option" => T::Option(bx(next())),
                    "dict" => {
                        let k = next();
                        T::Dict(bx(k), bx(next()))
                    }
                    "Result" => {
                        let ok = next();
                        T::Result(bx(ok), bx(next()))
                    }
                    "tuple" => T::Tuple(a),
                    "ptr" => T::Ptr(bx(next())),
                    "ndarray" | "simd" => T::Array(bx(T::Int), bx(T::Int)),
                    "Task" => T::Task(bx(next())),
                    "Future" => T::Future(bx(next())),
                    w if self.enums.contains_key(w) => T::Enum(w.to_string(), a),
                    w => T::Class(w.to_string(), a),
                }
            }
        }
    }
}

/// The element type a `for` over a value of this type binds (None: not
/// known here).
fn for_elem_type(t: &crate::check::Type) -> Option<crate::check::Type> {
    match t {
        crate::check::Type::Class(n, args) if n == "Iterator" => args.first().cloned(),
        crate::check::Type::Ref(x) | crate::check::Type::MutRef(x) | crate::check::Type::Own(x) => for_elem_type(x),
        t => crate::mir_typer::elem_type(t),
    }
}

impl<M: Module> Codegen<M> {
    /// The panic frame's plan for a function: by name, whether a value
    /// one of its owning bindings holds can run a `drop` (any of the
    /// name's bindings: a parameter it owns, a `let`, a `with`, a `for`
    /// target, a borrow or a move of another name, which takes that
    /// name's answer), and whether the function needs a frame at all
    /// (one owning binding that can, a `for` over a temporary that can,
    /// a `try`, whose lowering binds values of its own). A function
    /// whose bindings all hold plain values pushes no frame.
    fn frame_plan(&self, f: &MirFunc, own_flags: &[bool], rebound: &HashSet<String>, mut_ref_by_addr: bool) -> (HashMap<String, bool>, bool) {
        use crate::mir::MirStmtKind as K;
        struct Plan {
            /// by name: can a value bound to it drop
            can: HashMap<String, bool>,
            /// the names an owning slot binds
            owning: HashSet<String>,
            /// (from, to) of the borrows and moves
            moves: Vec<(String, String)>,
            /// a frame whatever the bindings (a `try`, a temporary
            /// iterable that can drop)
            needs: bool,
        }
        fn bind(p: &mut Plan, name: &str, can: bool) {
            *p.can.entry(name.to_string()).or_insert(false) |= can;
            p.owning.insert(name.to_string());
        }
        fn block<M: Module>(cg: &Codegen<M>, b: &MirBlock, p: &mut Plan) {
            let dt = &cg.drop_types;
            for st in &b.stmts {
                match &st.kind {
                    K::Let { name, value, .. } => bind(p, name, dt.can_drop_opt(value.ty.as_ref())),
                    K::LetUnwrap { name, value, .. } => {
                        let can = match value.ty.as_ref().map(crate::codegen::strip_qual) {
                            Some(crate::check::Type::Result(ok, _)) => dt.can_drop(ok),
                            t => dt.can_drop_opt(t),
                        };
                        bind(p, name, can);
                    }
                    K::BorrowRef { from, to, .. } | K::Move { from, to, .. } => {
                        p.owning.insert(to.clone());
                        p.moves.push((from.clone(), to.clone()));
                    }
                    K::For { targets, iter, body, .. } => {
                        // the iterable held for the loop (a temporary)
                        if dt.can_drop_opt(iter.ty.as_ref()) {
                            p.needs = true;
                        }
                        let elem = iter.ty.as_ref().and_then(for_elem_type);
                        let can = dt.can_drop_opt(elem.as_ref());
                        for t in targets {
                            bind(p, t, can);
                        }
                        block(cg, body, p);
                    }
                    K::If { body, elifs, orelse, .. } => {
                        block(cg, body, p);
                        for (_, b) in elifs {
                            block(cg, b, p);
                        }
                        if let Some(b) = orelse {
                            block(cg, b, p);
                        }
                    }
                    K::While { body, .. } => block(cg, body, p),
                    // the body is lifted (a function of its own); the
                    // handlers, `else` and `finally` are lowered here, with
                    // the error bound to names of the lowering's own (not
                    // in the plan: they can)
                    K::Try { handlers, orelse, finally, .. } => {
                        p.needs = true;
                        for h in handlers {
                            if let Some(n) = &h.name {
                                bind(p, n, true);
                            }
                            block(cg, &h.body, p);
                        }
                        for b in orelse.iter().chain(finally.iter()) {
                            block(cg, b, p);
                        }
                    }
                    K::Block { block: b } | K::Unsafe { body: b } => block(cg, b, p),
                    _ => {}
                }
            }
        }
        let mut p = Plan { can: HashMap::new(), owning: HashSet::new(), moves: Vec::new(), needs: false };
        // the parameters: each one's type (what a borrow or a move of it
        // takes); an owning slot for an `own` one and one the body
        // rebinds (`self`'s type is not known here: it can)
        let sig_params = match &f.sig {
            Some(crate::check::Type::Function(ps, _)) => Some(ps),
            _ => None,
        };
        let mut normal = 0;
        for (pi, prm) in f.params.iter().enumerate() {
            let own = own_flags.get(pi).copied().unwrap_or(false);
            match &prm.kind {
                ParamKind::Normal { name, ty, .. } => {
                    let t = sig_params.and_then(|ps| ps.get(normal).cloned()).or_else(|| ty.as_ref().map(|te| self.drop_types.type_of(te, &HashMap::new())));
                    normal += 1;
                    let can = self.drop_types.can_drop_opt(t.as_ref());
                    *p.can.entry(name.clone()).or_insert(false) |= can;
                    // a lifted `try` body's `var` parameter is the
                    // caller's place (its slot is the caller's)
                    let by_addr = mut_ref_by_addr && matches!(ty, Some(crate::ast::TypeExpr::MutRef(_)));
                    if !by_addr && (own || matches!(ty, Some(crate::ast::TypeExpr::Own(_))) || rebound.contains(name)) {
                        p.owning.insert(name.clone());
                    }
                }
                ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                    p.can.insert("self".to_string(), true);
                    if own || rebound.contains("self") {
                        p.owning.insert("self".to_string());
                    }
                }
            }
        }
        block(self, &f.body, &mut p);
        // a borrow or a move takes its source's answer (a name bound
        // elsewhere — a global, a capture — can)
        loop {
            let mut changed = false;
            for (from, to) in &p.moves {
                let can = match p.can.get(from).or_else(|| self.drop_types.globals.get(from)) {
                    Some(&c) => c,
                    // a std.math constant (a float), a variant without a
                    // payload (its enum's answer); a function, a capture,
                    // a name not known here: can
                    None if crate::num::MATH_CONST.iter().any(|(c, _)| c == from) => false,
                    None => match self.variants.get(from) {
                        Some((e, 0)) => self.drop_types.can_drop(&crate::check::Type::Enum(e.clone(), vec![])),
                        _ => true,
                    },
                };
                let e = p.can.entry(to.clone()).or_insert(false);
                if can && !*e {
                    *e = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // a method's `self`, lent: its class's answer
        if let (false, Some(can)) = (p.owning.contains("self"), self.self_can_drop) {
            p.can.insert("self".to_string(), can);
        }
        let needs = p.needs || p.owning.iter().any(|n| p.can.get(n).copied().unwrap_or(true)) || self.holds_temps(&f.body.stmts, &p.can);
        (p.can, needs)
    }

    /// Does the binding of this name register its slot in the panic
    /// frame? (The frame plan's answer; a name the plan did not see can
    /// drop.)
    fn frame_registers(&self, name: &str) -> Result<bool, String> {
        // the module's top-level statements have no frame: what they bind
        // lives as long as the program
        if self.top_body || (self.in_top && !self.frame_pushed) {
            return Ok(false);
        }
        let can = self.frame_names.get(name).copied().unwrap_or(true);
        if can && !self.frame_pushed {
            // the plan missed a binding that can drop: a panic would skip
            // its `drop`
            return Err(format!("internal: `{}` can run a drop on a panic but the function has no panic frame", name));
        }
        Ok(can)
    }
}

/// sizeof(PatFrame) (runtime/c): prev, inl[8], slots, nslots, cap.
const PANIC_FRAME_BYTES: u32 = 96;

fn new_slot(builder: &mut FunctionBuilder) -> StackSlot {
    builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3))
}

impl<M: Module> Codegen<M> {
    /// Call a runtime helper. Returns the result value, or `None` for
    /// void helpers.
    fn call_rt(
        &mut self,
        builder: &mut FunctionBuilder,
        fid: FuncId,
        args: &[Value],
    ) -> Result<Option<Value>, String> {
        let func_ref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(func_ref, args);
        Ok(builder.inst_results(call).first().copied())
    }

    fn call_rt1(
        &mut self,
        builder: &mut FunctionBuilder,
        fid: FuncId,
        args: &[Value],
    ) -> Result<Value, String> {
        self.call_rt(builder, fid, args)?.ok_or_else(|| "runtime helper returned nothing".to_string())
    }

    /// A std.math function of raw floats: an instruction where the ISA
    /// has one (the rounding, the square root, the predicates), else a
    /// call: CORE-MATH's for the functions it computes (num::CORE_MATH),
    /// libm's function of the name for the others.
    fn lower_math(&mut self, builder: &mut FunctionBuilder, name: &str, xs: &[Value]) -> Result<TV, String> {
        let float = |v| TV { v, repr: Repr::Float };
        let pred = |v| TV { v, repr: Repr::Bool };
        let inf = builder.ins().f64const(f64::INFINITY);
        Ok(match name {
            "sqrt" => float(builder.ins().sqrt(xs[0])),
            "floor" => float(builder.ins().floor(xs[0])),
            "ceil" => float(builder.ins().ceil(xs[0])),
            "trunc" => float(builder.ins().trunc(xs[0])),
            "fabs" => float(builder.ins().fabs(xs[0])),
            "isnan" => pred(builder.ins().fcmp(FloatCC::Unordered, xs[0], xs[0])),
            "isinf" => {
                let a = builder.ins().fabs(xs[0]);
                pred(builder.ins().fcmp(FloatCC::Equal, a, inf))
            }
            "isfinite" => {
                let a = builder.ins().fabs(xs[0]);
                pred(builder.ins().fcmp(FloatCC::LessThan, a, inf))
            }
            _ => {
                // CORE-MATH's correctly rounded function (`log`: cr_log),
                // else libm's of the name; never a name LLVM knows as
                // libm's (it would fold a constant argument with the
                // host's libm)
                let name = crate::num::math_symbol(name);
                let fid = match self.libm.get(name) {
                    Some(&f) => f,
                    None => {
                        let f = declare_rt(&mut self.module, name, &vec![types::F64; xs.len()], Some(types::F64))?;
                        self.libm.insert(name.to_string(), f);
                        f
                    }
                };
                float(self.call_rt1(builder, fid, xs)?)
            }
        })
    }


    /// `l op r` on lowered operands. Both numeric in registers (or
    /// boxed with a numeric static type, unboxed here): the native
    /// operation, `int` promoted to `float` when mixed; anything else
    /// (strings, chars, class operators): the runtime's boxed helper,
    /// whose raw result or operator Result is unwrapped-or-propagated.
    /// `l_owned`/`r_owned`: a boxed operand that is this statement's to
    /// release.
    fn binop_tv(
        &mut self,
        builder: &mut FunctionBuilder,
        op: BinOp,
        l: TV,
        l_static: Repr,
        l_owned: bool,
        r: TV,
        r_static: Repr,
        r_owned: bool,
    ) -> Result<TV, String> {
        let le = Self::eff_repr(l, l_static);
        let re = Self::eff_repr(r, r_static);
        if let (Repr::Fix(k), true) = (le, le == re) {
            if Self::fix_op_inline(op, k) {
                let a = self.tv_to_raw(builder, l, l_owned, le)?;
                let b = self.tv_to_raw(builder, r, r_owned, le)?;
                let v = self.fix_binop(builder, op, k, a, b)?.expect("an inline fixed-width operator");
                return Ok(TV { v, repr: le });
            }
        }
        // a fixed-width integer shifted by a count of its kind or an int
        if let (Repr::Fix(k), true) = (le, matches!(op, BinOp::Shl | BinOp::Shr) && (re == le || re == Repr::Int)) {
            if !k.is_float() {
                let a = self.tv_to_raw(builder, l, l_owned, le)?;
                let n = self.tv_to_raw(builder, r, r_owned, re)?;
                let v = self.fix_shift(builder, op == BinOp::Shl, k, a, n)?;
                return Ok(TV { v, repr: le });
            }
        }
        let bitwise = matches!(op, BinOp::BitXor | BinOp::BitAnd | BinOp::BitOr | BinOp::Shl | BinOp::Shr);
        if le.is_numeric() && re.is_numeric() && !(bitwise && (le == Repr::Float || re == Repr::Float)) {
            let target = if le == Repr::Float || re == Repr::Float { Repr::Float } else { Repr::Int };
            let lv = self.tv_to_raw(builder, l, l_owned, target)?;
            let rv = self.tv_to_raw(builder, r, r_owned, target)?;
            let v = if target == Repr::Int {
                match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul => self.overflow_checked(builder, op, lv, rv)?,
                    BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Shl | BinOp::Shr => self.inline_checked_int(builder, op, lv, rv)?,
                    BinOp::Pow => self.call_rt1(builder, self.rt.pow_int, &[lv, rv])?,
                    BinOp::BitXor => builder.ins().bxor(lv, rv),
                    BinOp::BitAnd => builder.ins().band(lv, rv),
                    BinOp::BitOr => builder.ins().bor(lv, rv),
                    _ => return Err("Cranelift backend: operator not supported (first slice)".to_string()),
                }
            } else {
                match op {
                    BinOp::Add => builder.ins().fadd(lv, rv),
                    BinOp::Sub => builder.ins().fsub(lv, rv),
                    BinOp::Mul => builder.ins().fmul(lv, rv),
                    BinOp::Div => builder.ins().fdiv(lv, rv),
                    BinOp::Mod => self.call_rt1(builder, self.rt.mod_float, &[lv, rv])?,
                    BinOp::FloorDiv => self.call_rt1(builder, self.rt.floordiv_float, &[lv, rv])?,
                    BinOp::Pow => self.call_rt1(builder, self.rt.pow_float, &[lv, rv])?,
                    _ => return Err("Cranelift backend: operator not supported (first slice)".to_string()),
                }
            };
            return Ok(TV { v, repr: target });
        }
        // the boxed path
        let (lb, lrel) = self.tv_to_boxed(builder, l, l_owned)?;
        let (rb, rrel) = self.tv_to_boxed(builder, r, r_owned)?;
        let fid = Self::binop_fid(&self.rt, op)?;
        let raw = self.call_rt1(builder, fid, &[lb, rb])?;
        if lrel {
            self.release(builder, lb)?;
        }
        if rrel {
            self.release(builder, rb)?;
        }
        let v = self.lower_unwrap_or_propagate_safe(builder, raw)?;
        Ok(TV { v, repr: Repr::Boxed })
    }

    /// Does `fix_binop` lower this operator on this kind?
    fn fix_op_inline(op: BinOp, k: crate::num::Num) -> bool {
        if k.is_float() {
            matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div)
        } else {
            matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor)
        }
    }

    /// The representation an operand is worked in: its own when raw;
    /// its static type's when boxed and the type is scalar (it is
    /// unboxed); boxed otherwise.
    fn eff_repr(tv: TV, static_repr: Repr) -> Repr {
        if tv.repr.is_raw() {
            tv.repr
        } else {
            static_repr
        }
    }

    fn binop_fid(rt: &RuntimeFns, op: BinOp) -> Result<FuncId, String> {
        Ok(match op {
            BinOp::Add => rt.add,
            BinOp::Sub => rt.sub,
            BinOp::Mul => rt.mul,
            BinOp::Div => rt.div,
            BinOp::Mod => rt.mod_,
            BinOp::FloorDiv => rt.floordiv,
            BinOp::Pow => rt.pow,
            BinOp::BitXor => rt.bitxor,
            BinOp::BitAnd => rt.bitand,
            BinOp::BitOr => rt.bitor,
            BinOp::Shl => rt.shl,
            BinOp::Shr => rt.shr,
            _ => return Err("Cranelift backend: operator not supported (first slice)".to_string()),
        })
    }

    /// A comparison on lowered operands: native on registers (both
    /// scalar, `int`/`char`/`bool` compared as integers, any `float`
    /// as floats), the runtime's boxed comparison otherwise. The
    /// result is a raw bool (i8).
    fn compare_tv(
        &mut self,
        builder: &mut FunctionBuilder,
        op: CompOp,
        l: TV,
        l_static: Repr,
        l_owned: bool,
        r: TV,
        r_static: Repr,
        r_owned: bool,
    ) -> Result<Value, String> {
        let le = Self::eff_repr(l, l_static);
        let re = Self::eff_repr(r, r_static);
        if let (Repr::Fix(k), true, true) = (le, le == re, matches!(op, CompOp::Eq | CompOp::NotEq | CompOp::Lt | CompOp::LtEq | CompOp::Gt | CompOp::GtEq)) {
            let a = self.tv_to_raw(builder, l, l_owned, le)?;
            let b = self.tv_to_raw(builder, r, r_owned, le)?;
            if k.is_float() {
                let (x, y) = (
                    builder.ins().bitcast(types::F64, MemFlagsData::new(), a),
                    builder.ins().bitcast(types::F64, MemFlagsData::new(), b),
                );
                let cc = match op {
                    CompOp::Eq => FloatCC::Equal,
                    CompOp::NotEq => FloatCC::NotEqual,
                    CompOp::Lt => FloatCC::LessThan,
                    CompOp::LtEq => FloatCC::LessThanOrEqual,
                    CompOp::Gt => FloatCC::GreaterThan,
                    _ => FloatCC::GreaterThanOrEqual,
                };
                return Ok(builder.ins().fcmp(cc, x, y));
            }
            let u = k == crate::num::Num::U64;
            let cc = match op {
                CompOp::Eq => IntCC::Equal,
                CompOp::NotEq => IntCC::NotEqual,
                CompOp::Lt if u => IntCC::UnsignedLessThan,
                CompOp::LtEq if u => IntCC::UnsignedLessThanOrEqual,
                CompOp::Gt if u => IntCC::UnsignedGreaterThan,
                CompOp::GtEq if u => IntCC::UnsignedGreaterThanOrEqual,
                CompOp::Lt => IntCC::SignedLessThan,
                CompOp::LtEq => IntCC::SignedLessThanOrEqual,
                CompOp::Gt => IntCC::SignedGreaterThan,
                _ => IntCC::SignedGreaterThanOrEqual,
            };
            return Ok(builder.ins().icmp(cc, a, b));
        }
        // a bool has no ordering (spec/types.md: `Ord` is the numbers,
        // `str`, `char`): an ordering with a bool operand goes through the
        // runtime's boxed comparison, which panics as the interpreter does
        let bool_ordering = matches!(op, CompOp::Lt | CompOp::LtEq | CompOp::Gt | CompOp::GtEq)
            && (le == Repr::Bool || re == Repr::Bool);
        if le.is_basic() && re.is_basic() && !bool_ordering {
            let target = if le == Repr::Float || re == Repr::Float { Repr::Float } else { Repr::Int };
            // each operand out of its box in its own representation,
            // then to the common one
            let lv = self.tv_to_raw(builder, l, l_owned, le)?;
            let lv = self.convert_raw(builder, lv, le, target)?;
            let rv = self.tv_to_raw(builder, r, r_owned, re)?;
            let rv = self.convert_raw(builder, rv, re, target)?;
            let v = if target == Repr::Int {
                let cc = match op {
                    CompOp::Eq => IntCC::Equal,
                    CompOp::NotEq => IntCC::NotEqual,
                    CompOp::Lt => IntCC::SignedLessThan,
                    CompOp::LtEq => IntCC::SignedLessThanOrEqual,
                    CompOp::Gt => IntCC::SignedGreaterThan,
                    CompOp::GtEq => IntCC::SignedGreaterThanOrEqual,
                    _ => return Err("Cranelift backend: comparison not supported (first slice)".to_string()),
                };
                builder.ins().icmp(cc, lv, rv)
            } else {
                let cc = match op {
                    CompOp::Eq => FloatCC::Equal,
                    CompOp::NotEq => FloatCC::NotEqual,
                    CompOp::Lt => FloatCC::LessThan,
                    CompOp::LtEq => FloatCC::LessThanOrEqual,
                    CompOp::Gt => FloatCC::GreaterThan,
                    CompOp::GtEq => FloatCC::GreaterThanOrEqual,
                    _ => return Err("Cranelift backend: comparison not supported (first slice)".to_string()),
                };
                builder.ins().fcmp(cc, lv, rv)
            };
            return Ok(v);
        }
        let (lb, lrel) = self.tv_to_boxed(builder, l, l_owned)?;
        let (rb, rrel) = self.tv_to_boxed(builder, r, r_owned)?;
        let (fid, structural) = match op {
            CompOp::Eq => (self.rt.eq, true),
            CompOp::NotEq => (self.rt.ne, true),
            CompOp::Lt => (self.rt.lt, false),
            CompOp::LtEq => (self.rt.le, false),
            CompOp::Gt => (self.rt.gt, false),
            CompOp::GtEq => (self.rt.ge, false),
            _ => return Err("Cranelift backend: comparison not supported (first slice)".to_string()),
        };
        let raw = self.call_rt1(builder, fid, &[lb, rb])?;
        if lrel {
            self.release(builder, lb)?;
        }
        if rrel {
            self.release(builder, rb)?;
        }
        // `==`/`!=` stay structural (a raw bool box); Ord impls are
        // Result-returning — unwrap-or-propagate uniformly (safe)
        let boxed = if structural { raw } else { self.lower_unwrap_or_propagate_safe(builder, raw)? };
        let t = self.call_rt1(builder, self.rt.truthy, &[boxed])?;
        self.release(builder, boxed)?;
        Ok(t)
    }

    /// A comparison chain, `a < b <= c`: Python's. The operands are
    /// evaluated left to right, each once, an operand after the
    /// comparison before it held; the chain is false at the first
    /// comparison that is, and the operands to its right are not
    /// evaluated. Each operand is held in a local named `__chain<i>`, and
    /// each comparison is the single comparison of two such names, so a
    /// chain compares at every type a single comparison does. A boxed
    /// operand is guarded while the operands after it run (a raise there
    /// releases it) and released once on every path: after the last
    /// comparison that uses it, or where the chain stops.
    fn lower_compare_chain(&mut self, builder: &mut FunctionBuilder, ops: &[CompOp], operands: &[crate::mir::MirExpr], vars: &Vars) -> Result<TV, String> {
        if operands.len() != ops.len() + 1 || ops.is_empty() {
            return Err("Cranelift backend: a comparison chain without its operands".to_string());
        }
        let mut chain_vars = vars.clone();
        let done = builder.create_block();
        builder.append_block_param(done, types::I8);
        // a quiet chain (`0 <= i < n`): its operands evaluated first, the
        // comparisons then (the same values, and a load the backend can
        // keep out of a loop)
        let mut quiet = Vec::new();
        if self.quiet_chain(ops, operands) {
            for (i, e) in operands.iter().enumerate() {
                quiet.push(self.hold_chain_operand(builder, e, i, vars, &mut chain_vars)?);
            }
        }
        let mut left = match quiet.first() {
            Some(held) => held.clone(),
            None => self.hold_chain_operand(builder, &operands[0], 0, vars, &mut chain_vars)?,
        };
        for (i, op) in ops.iter().enumerate() {
            let right = match quiet.get(i + 1) {
                Some(held) => held.clone(),
                None => self.hold_chain_operand(builder, &operands[i + 1], i + 1, vars, &mut chain_vars)?,
            };
            let cmp = crate::mir::MirExpr {
                kind: MirExprKind::Compare { ops: vec![*op], operands: vec![left.0.clone(), right.0.clone()] },
                ty: Some(crate::check::Type::Bool),
                span: operands[i].span,
            };
            let t = self.lower_bool(builder, &cmp, &chain_vars)?;
            // the left operand serves no later comparison
            if let Some(b) = left.1 {
                self.release_all(builder, &[b])?;
            }
            if i + 1 == ops.len() {
                if let Some(b) = right.1 {
                    self.release_all(builder, &[b])?;
                }
                builder.ins().jump(done, &[BlockArg::Value(t)]);
                break;
            }
            let next = builder.create_block();
            match right.1 {
                None => {
                    builder.ins().brif(t, next, &[], done, &[BlockArg::Value(t)]);
                }
                Some(b) => {
                    // the chain stops here: the right operand is let go
                    let stop = builder.create_block();
                    builder.ins().brif(t, next, &[], stop, &[]);
                    builder.switch_to_block(stop);
                    self.release(builder, b)?;
                    builder.ins().jump(done, &[BlockArg::Value(t)]);
                }
            }
            builder.switch_to_block(next);
            left = right;
        }
        builder.switch_to_block(done);
        let result = builder.block_params(done)[0];
        Ok(TV { v: result, repr: Repr::Bool })
    }

    /// Can a chain's operands all be evaluated before its first
    /// comparison with nothing a program observes changing? Every
    /// operand a number or a char, compared natively (no `in`, no bool,
    /// whose ordering panics), and every operand after the second, the
    /// ones a false comparison skips, unable to fail or to change
    /// anything: a literal, a name, a field of one, a list's length.
    fn quiet_chain(&self, ops: &[CompOp], operands: &[crate::mir::MirExpr]) -> bool {
        fn quiet<M: Module>(cg: &Codegen<M>, e: &crate::mir::MirExpr) -> bool {
            let literal = |x: &crate::mir::MirExpr| matches!(x.kind, MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::NumLit(..));
            match &e.kind {
                MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::NumLit(..) | MirExprKind::Char(_) | MirExprKind::Name(_) => true,
                MirExprKind::Attr { value, name } => cg.field_index(value, name).is_some() && quiet(cg, value),
                MirExprKind::UnaryOp { op: UnOp::Neg | UnOp::Pos, e: x } => literal(x),
                MirExprKind::Call { func, args, keywords } if keywords.is_empty() => {
                    matches!(&func.kind, MirExprKind::Name(g) if g.starts_with("__list_len__")) && args.iter().all(|a| quiet(cg, a))
                }
                _ => false,
            }
        }
        !ops.iter().any(|o| matches!(o, CompOp::In | CompOp::NotIn))
            && operands.iter().all(|x| matches!(self.expr_repr(x), Repr::Int | Repr::Float | Repr::Char | Repr::Fix(_)))
            && operands[2..].iter().all(|x| quiet(self, x))
    }

    /// A chain's operand evaluated and held in the local `__chain<i>`:
    /// the name that reads it, and its box when it is held as one (owned,
    /// guarded until released).
    fn hold_chain_operand(
        &mut self,
        builder: &mut FunctionBuilder,
        e: &crate::mir::MirExpr,
        i: usize,
        vars: &Vars,
        chain_vars: &mut Vars,
    ) -> Result<(crate::mir::MirExpr, Option<Value>), String> {
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        let static_repr = self.expr_repr(e);
        // a raw value, or a scalar out of its box, stays raw; any other
        // value is held as a box of its own
        let repr = if tv.repr.is_raw() { tv.repr } else if static_repr.is_raw() { static_repr } else { Repr::Boxed };
        let v = if repr == Repr::Boxed { self.tv_to_owned_boxed(builder, e, tv, vars)? } else { self.tv_to_raw(builder, tv, owned, repr)? };
        let vs = Self::new_var_reg(builder, repr);
        self.slot_store(builder, vs, v);
        let name = format!("__chain{}", i);
        chain_vars.insert(name.clone(), vs);
        let held = if repr == Repr::Boxed {
            self.guard_temp(builder, v, e)?;
            Some(v)
        } else {
            None
        };
        Ok((crate::mir::MirExpr { kind: MirExprKind::Name(name), ty: e.ty.clone(), span: e.span }, held))
    }

    fn call_binop(
        &mut self,
        builder: &mut FunctionBuilder,
        op: BinOp,
        l: Value,
        r: Value,
    ) -> Result<Value, String> {
        let fid = match op {
            BinOp::Add => self.rt.add,
            BinOp::Sub => self.rt.sub,
            BinOp::Mul => self.rt.mul,
            BinOp::Div => self.rt.div,
            BinOp::Mod => self.rt.mod_,
            BinOp::FloorDiv => self.rt.floordiv,
            BinOp::Pow => self.rt.pow,
            BinOp::BitXor => self.rt.bitxor,
            BinOp::BitAnd => self.rt.bitand,
            BinOp::BitOr => self.rt.bitor,
            BinOp::Shl => self.rt.shl,
            BinOp::Shr => self.rt.shr,
            _ => {
                return Err(format!(
                    "Cranelift backend: operator not supported (first slice)"
                ))
            }
        };
        let r = self.call_rt1(builder, fid, &[l, r])?;
        // operator impls are always Result-returning (a raise propagates
        // through the declared channel); builtin operands produce raw
        // values — unwrap-or-propagate uniformly (safe)
        self.lower_unwrap_or_propagate_safe(builder, r)
    }

    // ----- drops -----

    /// Register an owning slot for the scope-end release (and in the
    /// function's panic frame, for the shadow-stack walk).
    fn register_drop(&mut self, builder: &mut FunctionBuilder, name: &str, slot: StackSlot) -> Result<(), String> {
        self.borrowed_params.remove(name);
        if let Some(scope) = self.drop_scopes.last_mut() {
            scope.slots.push((slot, None));
        }
        if self.frame_registers(name)? {
            let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
            self.frame_reg(builder, addr)?;
            self.framed_slots.insert(slot);
        }
        Ok(())
    }

    /// Register an enum's aggregate for the scope-end release of its box
    /// words (each box word's address in the panic frame).
    fn register_drop_agg(&mut self, builder: &mut FunctionBuilder, name: &str, slot: StackSlot, id: u32) -> Result<(), String> {
        self.borrowed_params.remove(name);
        if let Some(scope) = self.drop_scopes.last_mut() {
            scope.slots.push((slot, Some(id)));
        }
        if self.frame_registers(name)? {
            self.framed_slots.insert(slot);
            let l = self.layout(id);
            let base = builder.ins().stack_addr(self.pointer_type, slot, 0);
            if l.nullable {
                self.frame_reg(builder, base)?;
            } else {
                for i in 0..l.words {
                    if l.box_tags(i).is_empty() {
                        continue;
                    }
                    let off = builder.ins().iconst(self.pointer_type, l.word_offset(i) as i64);
                    let wa = builder.ins().iadd(base, off);
                    self.frame_reg(builder, wa)?;
                }
            }
        }
        Ok(())
    }

    /// Record a slot address in the function's panic frame, at its
    /// binding site's index (pat_frame_add): a site in a branch that did
    /// not run never stored and its entry stays NULL (the frame is zeroed
    /// at push), which the walk skips. A call, not stores into the frame:
    /// the frame's layout is the C runtime's, whose pointers are 4 bytes
    /// on wasm32 where the lowering's are 8.
    fn frame_reg(&mut self, builder: &mut FunctionBuilder, addr: Value) -> Result<(), String> {
        let i = builder.ins().iconst(types::I64, self.frame_n);
        self.call_rt(builder, self.rt.frame_add, &[addr, i])?;
        self.frame_n += 1;
        self.temps.floor = self.frame_n;
        Ok(())
    }

    // ----- temporaries a panic drops -----

    /// Can releasing this expression's value, a temporary, run a `drop`?
    /// (`names`: whether each binding's value can. A closure drops what
    /// it captured.)
    fn temp_can_drop(&self, e: &crate::mir::MirExpr, names: &HashMap<String, bool>) -> bool {
        let named = |n: &String| names.get(n).or_else(|| self.drop_types.globals.get(n)).copied().unwrap_or(true);
        match &e.kind {
            MirExprKind::Int(_)
            | MirExprKind::Float(_)
            | MirExprKind::NumLit(..)
            | MirExprKind::Str(_)
            | MirExprKind::Char(_)
            | MirExprKind::Bool(_)
            | MirExprKind::None
            | MirExprKind::Display { .. } => false,
            // a simd's lane, an array's element, a str's character
            MirExprKind::Index { value, .. }
                if matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::Simd(..) | crate::check::Type::Array(..) | crate::check::Type::Str)) =>
            {
                false
            }
            // a variant without a payload, a function
            MirExprKind::Name(n) if !names.contains_key(n) && (matches!(self.variants.get(n), Some((_, 0))) || self.funcs.contains_key(n)) => false,
            // its payload's answer (`x == Ok(2)` leaves the error's type open)
            MirExprKind::Call { func, args, .. } if matches!(&func.kind, MirExprKind::Name(n) if matches!(n.as_str(), "Ok" | "Err" | "Some")) => {
                args.iter().any(|a| self.temp_can_drop(a, names))
            }
            MirExprKind::ClosureNew { captures, .. } => captures.iter().any(named),
            MirExprKind::Name(n) | MirExprKind::Move { name: n } if e.ty.is_none() => named(n),
            _ => self.drop_types.can_drop_opt(e.ty.as_ref()),
        }
    }

    /// Does lowering these statements hold a temporary that can run a
    /// `drop`? (Nested functions excepted: each has a frame of its own.)
    fn holds_temps(&self, b: &[crate::mir::MirStmt], names: &HashMap<String, bool>) -> bool {
        use crate::mir::MirStmtKind as K;
        // a value held while another expression runs or its consumer does
        let held = |e: &crate::mir::MirExpr| self.temp_held(e, false, names) || self.holds_temps_in(e, names);
        let within = |e: &crate::mir::MirExpr| self.holds_temps_in(e, names);
        let block = |b: &MirBlock| self.holds_temps(&b.stmts, names);
        b.iter().any(|st| match &st.kind {
            K::Let { value: e, .. } | K::Expr { expr: e } | K::Return { value: Some(e) } | K::Raise { value: e } => within(e),
            K::LetUnwrap { value: e, .. } => held(e),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => match &target.kind {
                MirExprKind::Name(_) => within(value),
                _ => held(value) || within(target),
            },
            K::Assert { test, msg } => within(test) || msg.as_ref().is_some_and(held),
            K::Panic { msg } => msg.as_ref().is_some_and(held),
            K::If { cond, body, elifs, orelse } => {
                within(cond) || block(body) || elifs.iter().any(|(c, b)| within(c) || block(b)) || orelse.as_ref().is_some_and(block)
            }
            K::While { cond, body } => within(cond) || block(body),
            K::For { iter, body, .. } => within(iter) || block(body),
            // (the body is lifted)
            K::Try { handlers, orelse, finally, .. } => {
                handlers.iter().any(|h| block(&h.body)) || orelse.as_ref().is_some_and(block) || finally.as_ref().is_some_and(block)
            }
            K::Block { block: b } | K::Unsafe { body: b } => block(b),
            _ => false,
        })
    }

    /// `holds_temps` of an expression's operands, at any depth.
    fn holds_temps_in(&self, e: &crate::mir::MirExpr, names: &HashMap<String, bool>) -> bool {
        let operands: Vec<&crate::mir::MirExpr> = match &e.kind {
            // lifted: a function of its own, given its captures
            MirExprKind::Lambda { .. } => return false,
            MirExprKind::ClosureNew { captures, .. } => {
                return captures.iter().any(|n| names.get(n).or_else(|| self.drop_types.globals.get(n)).copied().unwrap_or(true));
            }
            MirExprKind::Spawn { .. } => return true,
            // the function or the method named is not a value held; its
            // receiver is
            MirExprKind::Call { func, args, keywords } => {
                let callee: Option<&crate::mir::MirExpr> = match &func.kind {
                    MirExprKind::Name(_) => None,
                    MirExprKind::Attr { value, .. } => Some(value),
                    _ => Some(func),
                };
                callee.into_iter().chain(args.iter()).chain(keywords.iter().map(|(_, x)| x)).collect()
            }
            _ => e.children(),
        };
        let taken = self.takes_operands(e);
        let owned = self.owned_operands(e);
        operands.iter().enumerate().any(|(i, x)| {
            // a borrowed box is held too when a later operand calls
            // something, a dict's element's key for the call its element
            // is given to (`stable_place`)
            let later = operands[i + 1..].iter().any(|y| !Self::calls_nothing(y)) || (i == 1 && Self::dict_elem_key(e).is_some());
            let held = !(taken || owned.get(i).copied().unwrap_or(false)) || operands[i + 1..].iter().any(|y| !Self::inert(y));
            (held && self.temp_held(x, later, names)) || self.holds_temps_in(x, names)
        })
    }

    /// A constructor's call or a literal: it only takes its operands,
    /// each held while the ones after it are evaluated.
    fn takes_operands(&self, e: &crate::mir::MirExpr) -> bool {
        match &e.kind {
            MirExprKind::List(_) | MirExprKind::Set(_) | MirExprKind::Tuple(_) | MirExprKind::Dict(_) => true,
            MirExprKind::Call { func, .. } => {
                matches!(&func.kind, MirExprKind::Name(n) if !self.funcs.contains_key(n) && (self.variants.contains_key(n) || self.classes.contains_key(n)))
            }
            _ => false,
        }
    }

    /// Which operands (a method's receiver first) a call of a known
    /// function hands over, to an `own` parameter: each is held while the
    /// ones after it are evaluated, then the callee's.
    fn owned_operands(&self, e: &crate::mir::MirExpr) -> Vec<bool> {
        let MirExprKind::Call { func, .. } = &e.kind else { return Vec::new() };
        let fid = match &func.kind {
            MirExprKind::Name(n) => self.funcs.get(n).copied(),
            MirExprKind::Attr { value, name } => self.static_type_name(value).and_then(|t| self.method_fids.get(&(t, name.to_string()))).map(|m| m.0),
            _ => None,
        };
        fid.and_then(|f| self.own_params.get(&f.as_u32())).cloned().unwrap_or_default()
    }

    /// Can evaluating `e` neither panic nor raise (a name, a literal, a
    /// closure)?
    fn inert(e: &crate::mir::MirExpr) -> bool {
        matches!(
            e.kind,
            MirExprKind::Int(_)
                | MirExprKind::Float(_)
                | MirExprKind::NumLit(..)
                | MirExprKind::Str(_)
                | MirExprKind::Char(_)
                | MirExprKind::Bool(_)
                | MirExprKind::None
                | MirExprKind::Name(_)
                | MirExprKind::Move { .. }
                | MirExprKind::ClosureNew { .. }
        )
    }

    /// `cover` for an operand a constructor or a literal takes: held
    /// while `later`, the operands after it, are evaluated.
    fn cover_taken<'e>(&mut self, builder: &mut FunctionBuilder, v: Value, e: &crate::mir::MirExpr, later: impl IntoIterator<Item = &'e crate::mir::MirExpr>) -> Result<bool, String> {
        if later.into_iter().all(Self::inert) {
            return Ok(false);
        }
        self.cover(builder, v, e)
    }

    /// Is this operand a value its consumer holds a reference of its own
    /// to, that can run a `drop`? A name is lent unless a later operand
    /// calls something, or its value is held by layout (an enum's, a
    /// tuple's aggregate), whose box is a fresh one; a global's is read
    /// with a reference of the statement's own.
    fn temp_held(&self, e: &crate::mir::MirExpr, later: bool, names: &HashMap<String, bool>) -> bool {
        use crate::check::Type as T;
        let lent = matches!(&e.kind, MirExprKind::Name(n) if names.contains_key(n))
            && !later
            && matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(T::Class(..) | T::List(_) | T::Dict(..) | T::Set(_) | T::Function(..) | T::Task(_) | T::Future(_)));
        !lent && self.temp_can_drop(e, names)
    }

    /// A slot of the panic frame for a temporary, above every slot in
    /// use: a panic drops the last taken first.
    fn temp_slot(&mut self, builder: &mut FunctionBuilder) -> StackSlot {
        let above = self.temps.live.last().map_or(0, |t| t.index + 1).max(self.temps.floor);
        let again = self.temps.free.iter().enumerate().filter(|(_, (i, _))| *i >= above).min_by_key(|(_, (i, _))| *i).map(|(k, _)| k);
        let (index, slot) = match again {
            Some(k) => self.temps.free.swap_remove(k),
            None => {
                let slot = new_slot(builder);
                self.temps.regs.push((slot, 0, self.frame_n));
                self.frame_n += 1;
                (self.frame_n - 1, slot)
            }
        };
        self.temps.live.push(TempSlot { index, slot, held: true, own: false, agg: None });
        slot
    }

    /// Keep an owned temporary, `e`'s value, in the panic frame until
    /// its consumer is done with it (`release`, `release_all`) or takes
    /// it (`disarm_temp`). False when its type runs no `drop`: nothing
    /// is emitted.
    fn cover(&mut self, builder: &mut FunctionBuilder, v: Value, e: &crate::mir::MirExpr) -> Result<bool, String> {
        if self.temps.of.contains_key(&v) {
            return Ok(true);
        }
        if !self.temp_can_drop(e, &self.frame_names) || !self.frames_temps(e)? {
            return Ok(false);
        }
        self.cover_value(builder, v);
        Ok(true)
    }

    /// `cover` of a lowered operand the statement owns.
    fn cover_operand(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, tv: TV, owned: bool) -> Result<(), String> {
        if owned && tv.repr == Repr::Boxed {
            self.cover(builder, tv.v, e)?;
        }
        Ok(())
    }

    fn cover_value(&mut self, builder: &mut FunctionBuilder, v: Value) {
        let slot = self.temp_slot(builder);
        builder.ins().stack_store(self.pointer_type, v, slot, 0);
        self.temps.of.insert(v, slot);
    }

    /// Has this function a frame for its temporaries? The frame plan
    /// (`holds_temps`) answered before the body was lowered: a temporary
    /// it missed is an error of the compiler's (a debug build stops; a
    /// release build leaves the value out of the frame).
    fn frames_temps(&self, e: &crate::mir::MirExpr) -> Result<bool, String> {
        if self.temps.entry.is_none() && self.frame_pushed && cfg!(debug_assertions) {
            return Err(format!("internal: a frame without its entry, for the temporary {:?}", e.kind));
        }
        if self.temps.entry.is_none() && self.temps.body && cfg!(debug_assertions) {
            return Err(format!("internal: a temporary can run a drop on a panic but the function has no panic frame: {:?} of type {:?}", e.kind, e.ty));
        }
        Ok(self.temps.entry.is_some())
    }

    /// An owned aggregate's box words, kept in the panic frame as `cover`
    /// keeps a value: the values to let go (`uncover_words`) before the
    /// aggregate is released.
    fn cover_agg(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value, e: &crate::mir::MirExpr) -> Result<Vec<Value>, String> {
        if !self.temp_can_drop(e, &self.frame_names) || !self.frames_temps(e)? {
            return Ok(Vec::new());
        }
        let words: Vec<Value> = self.agg_box_words(builder, id, addr).into_iter().map(|(_, w)| w).collect();
        for &w in &words {
            self.cover_value(builder, w);
        }
        Ok(words)
    }

    /// The value left its consumer's hands: its slot emptied.
    fn uncover(&mut self, builder: &mut FunctionBuilder, v: Value) {
        if let Some(&slot) = self.temps.of.get(&v) {
            let zero = builder.ins().iconst(types::I64, 0);
            builder.ins().stack_store(self.pointer_type, zero, slot, 0);
        }
    }

    /// `uncover`, on the way every later path takes.
    fn uncover_all(&mut self, builder: &mut FunctionBuilder, vs: &[Value]) {
        for v in vs {
            self.uncover(builder, *v);
            self.let_go(*v);
        }
    }

    /// The value's slot is empty on every later path: an error's way out
    /// skips it.
    fn let_go(&mut self, v: Value) {
        if let Some(slot) = self.temps.of.get(&v) {
            for t in self.temps.live.iter_mut().filter(|t| t.slot == *slot) {
                t.held = false;
            }
        }
    }

    /// A borrowed box a consumer holds a reference of its own to while
    /// something else runs: the value to give back (`release`).
    fn hold(&mut self, builder: &mut FunctionBuilder, v: Value, e: &crate::mir::MirExpr) -> Result<Value, String> {
        let r = self.retain(builder, v)?;
        // (the retained box by a value of its own: `v` may be read again,
        // lent or held a second time)
        Ok(if self.cover(builder, r, e)? { r } else { v })
    }

    /// A slot that itself holds an argument the callee may give a new
    /// value (a box, or an enum's aggregate: its box words), in the panic
    /// frame. False when its type runs no `drop`.
    fn cover_slot(&mut self, slot: StackSlot, repr: Repr, e: &crate::mir::MirExpr) -> Result<bool, String> {
        if !matches!(repr, Repr::Boxed | Repr::Enum(_)) || !self.temp_can_drop(e, &self.frame_names) || !self.frames_temps(e)? {
            return Ok(false);
        }
        let offsets = match repr {
            Repr::Enum(id) => {
                let l = self.layout(id);
                if l.nullable {
                    vec![0]
                } else {
                    (0..l.words).filter(|&i| !l.box_tags(i).is_empty()).map(|i| l.word_offset(i) as i32).collect()
                }
            }
            _ => vec![0],
        };
        for (k, off) in offsets.into_iter().enumerate() {
            self.temps.regs.push((slot, off, self.frame_n));
            // (an aggregate's first entry stands for its slot)
            let agg = if let Repr::Enum(id) = repr { Some(id) } else { None };
            self.temps.live.push(TempSlot { index: self.frame_n, slot, held: k == 0, own: true, agg });
            self.frame_n += 1;
        }
        Ok(true)
    }

    /// The statement ends: the slots it took serve the next ones.
    fn end_temps(&mut self, from: usize) {
        if self.temps.live.len() > from {
            let ended = self.temps.live.split_off(from);
            self.temps.of.retain(|_, s| !ended.iter().any(|t| t.slot == *s));
            self.temps.free.extend(ended.into_iter().filter(|t| !t.own).map(|t| (t.index, t.slot)));
        }
    }

    /// The function's body is lowered: its temporaries' slots NULLed and
    /// registered in its entry block, once, whatever the paths and the
    /// loops that use them.
    fn register_temps(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        let regs = std::mem::take(&mut self.temps.regs);
        let Some(at) = self.temps.entry.filter(|_| !regs.is_empty()) else { return Ok(()) };
        let b = builder.create_block();
        builder.switch_to_block(b);
        let zero = builder.ins().iconst(types::I64, 0);
        for (slot, off, index) in regs {
            builder.ins().stack_store(self.pointer_type, zero, slot, off);
            let addr = builder.ins().stack_addr(self.pointer_type, slot, off);
            let i = builder.ins().iconst(types::I64, index);
            self.call_rt(builder, self.rt.frame_add, &[addr, i])?;
        }
        builder.splice_into_entry(b, at);
        Ok(())
    }

    /// Emit `pat_drop` (a release) for the slots of one scope (reverse
    /// binding order). A moved-out or deleted slot holds NULL (a no-op).
    fn emit_scope_drops(&mut self, builder: &mut FunctionBuilder, scope_index: usize) -> Result<(), String> {
        self.emit_scope_drops_as(builder, scope_index, false)
    }

    /// `emit_scope_drops`; `unwinding`: on an error's way out of the
    /// function (a raise, an error propagated), where a task handle let
    /// go unended is detached rather than a panic (`pat_unwind_drop`)
    fn emit_scope_drops_as(&mut self, builder: &mut FunctionBuilder, scope_index: usize, unwinding: bool) -> Result<(), String> {
        let slots: Vec<(StackSlot, Option<u32>)> = self.drop_scopes[scope_index].slots.iter().rev().copied().collect();
        let drop_fn = if unwinding { self.rt.unwind_drop } else { self.rt.drop };
        for (slot, layout) in slots {
            // a slot in the panic frame is emptied once released: a panic
            // later in the function must not release it again
            let framed = self.framed_slots.contains(&slot);
            if let Some(id) = layout {
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                if unwinding {
                    self.call_rt(builder, self.rt.unwind_enter, &[])?;
                }
                self.agg_release(builder, id, addr)?;
                if unwinding {
                    self.call_rt(builder, self.rt.unwind_leave, &[])?;
                }
                if framed {
                    self.agg_zero(builder, id, addr);
                }
                continue;
            }
            let v = builder.ins().stack_load(self.pointer_type, types::I64, slot, 0);
            if framed {
                let zero = builder.ins().iconst(types::I64, 0);
                builder.ins().stack_store(self.pointer_type, zero, slot, 0);
            }
            if self.moved_slots.contains(&slot) {
                // a slot a move may have emptied: released when it holds
                // a value
                let (drop_b, next_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(v, drop_b, &[], next_b, &[]);
                builder.switch_to_block(drop_b);
                builder.seal_block(drop_b);
                self.call_rt(builder, drop_fn, &[v])?;
                builder.ins().jump(next_b, &[]);
                builder.switch_to_block(next_b);
                builder.seal_block(next_b);
                continue;
            }
            self.call_rt(builder, drop_fn, &[v])?;
        }
        Ok(())
    }


    // ----- representations and ownership of expression results -----

    /// The typed ABI of a function: a parameter's declared type picks
    /// its representation (`self`, an untyped or generic parameter: a
    /// box); the result is boxed when the low-level return is the
    /// Result error channel (`throws`, `async`) or the function is
    /// `main` (the runtime takes its value).
    /// A method's typed ABI: a function's, the receiver of an enum of
    /// known layout as its aggregate, the `self` or `var self` of a class
    /// by value as the address of its aggregate.
    fn method_abi(&self, type_name: &str, f: &MirFunc, returns_result: bool) -> (Vec<Repr>, Repr) {
        let saved = self.abi_owner.replace(Some(type_name.to_string()));
        let abi = self.method_abi_of(type_name, f, returns_result);
        *self.abi_owner.borrow_mut() = saved;
        abi
    }

    fn method_abi_of(&self, type_name: &str, f: &MirFunc, returns_result: bool) -> (Vec<Repr>, Repr) {
        let mut abi = self.fn_abi(f, returns_result);
        if matches!(f.params.first().map(|p| &p.kind), Some(ParamKind::SelfRef)) {
            if let Some(id) = self.layouts.borrow_mut().of(&crate::check::Type::Enum(type_name.to_string(), vec![])) {
                abi.0[0] = Repr::Enum(id);
            }
        }
        if matches!(f.params.first().map(|p| &p.kind), Some(ParamKind::SelfRef | ParamKind::SelfMut)) {
            if let Some(id) = self.layouts.borrow_mut().of(&crate::check::Type::Class(type_name.to_string(), vec![])) {
                abi.0[0] = Repr::Enum(id);
            }
        }
        // a `var self` the body assigns or passes on: the receiver's place
        if matches!(f.params.first().map(|p| &p.kind), Some(ParamKind::SelfMut)) && abi.0[0] == Repr::Boxed && self.by_ref_params(f).contains("self") {
            abi.0[0] = Repr::Addr(0);
        }
        abi
    }

    /// The `var` parameters (and `var self`) a function's body may give a
    /// new value: one it assigns, passes as a call's argument or calls a
    /// program's method on (which may take it as `var`). Such a
    /// parameter is passed as the address of the caller's place.
    fn by_ref_params(&self, f: &MirFunc) -> HashSet<String> {
        // a REPL snippet's function compiled before (its body left out):
        // what its body gave then (`@__compiled(by_ref)`, the session's
        // record by the function's key)
        let key = match self.abi_owner.borrow().as_ref() {
            Some(o) => format!("{}.{}", o, f.name),
            None => f.name.clone(),
        };
        if is_compiled(f) {
            return self.reuse.as_ref().and_then(|r| r.by_ref.get(&key)).map(|v| v.iter().cloned().collect()).unwrap_or_default();
        }
        let out = self.by_ref_of_body(f);
        if self.reuse.is_some() {
            self.by_ref_out.borrow_mut().insert(key, out.iter().cloned().collect());
        }
        out
    }

    fn by_ref_of_body(&self, f: &MirFunc) -> HashSet<String> {
        let mut out = HashSet::new();
        rebound_names(&f.body, &mut out);
        let classes = &self.classes;
        let variants = &self.variants;
        let user = |t: Option<&crate::check::Type>| match t.map(crate::codegen::strip_qual) {
            Some(crate::check::Type::Class(n, _)) => classes.contains_key(n) || classes.keys().any(|k| k.starts_with(&format!("{}[", n))),
            Some(crate::check::Type::Enum(n, _)) => variants.values().any(|(e, _)| e == n),
            _ => false,
        };
        for st in &f.body.stmts {
            crate::mir_expr::each_stmt_expr(st, &mut |e| {
                if let MirExprKind::Call { func, args, keywords } = &e.kind {
                    for a in args.iter().chain(keywords.iter().map(|(_, v)| v)) {
                        if let MirExprKind::Name(n) = &a.kind {
                            out.insert(n.clone());
                        }
                    }
                    if let MirExprKind::Attr { value, .. } = &func.kind {
                        if let (MirExprKind::Name(n), true) = (&value.kind, user(value.ty.as_ref())) {
                            out.insert(n.clone());
                        }
                    }
                }
            });
        }
        out
    }

    fn fn_abi(&self, f: &MirFunc, returns_result: bool) -> (Vec<Repr>, Repr) {
        // the resolved signature (typed MIR): an enum parameter or result
        // by layout, passed by address
        // (an exported function keeps the C-ABI wrapper's boxed values)
        let (sig_params, sig_ret) = match &f.sig {
            Some(crate::check::Type::Function(ps, r)) if !f.is_export => (Some(ps), Some(&**r)),
            _ => (None, None),
        };
        // the runtime library keeps a tuple and a class a box (it stores
        // containers' elements: a tuple of one raw kind is packed there, a
        // class's box is the element)
        let lib = is_library_fn(&f.name);
        let agg = |id: u32| !(lib && (self.layout(id).is_tuple() || self.layout(id).class));
        let n_normal = f.params.iter().filter(|p| matches!(p.kind, ParamKind::Normal { .. })).count();
        let sig_params = sig_params.filter(|ps| ps.len() == n_normal);
        let mut k = 0;
        // a `var` parameter the body may give a new value: the caller's
        // place (not the library's, an export's or an async function's)
        let by_ref = if lib || f.is_export || f.is_async { HashSet::new() } else { self.by_ref_params(f) };
        let params = f
            .params
            .iter()
            .map(|p| match &p.kind {
                ParamKind::Normal { ty, name, .. } => {
                    let t = sig_params.and_then(|ps| ps.get(k));
                    k += 1;
                    let r = match t.and_then(|t| self.layouts.borrow_mut().of(t)) {
                        Some(id) if agg(id) => Repr::Enum(id),
                        _ => repr_of_type_expr(ty),
                    };
                    match r.addr_of() {
                        Some(a) if matches!(ty, Some(crate::ast::TypeExpr::MutRef(_))) && by_ref.contains(name) => a,
                        _ => r,
                    }
                }
                _ => Repr::Boxed,
            })
            .collect();
        let ret = if f.is_async || f.name == "main" {
            Repr::Boxed
        } else if returns_result {
            // the error channel by layout: a Result of the value and an
            // error box (a function whose result type is not known keeps
            // the Result box)
            let result = |t: &crate::check::Type| crate::check::Type::Result(Box::new(t.clone()), Box::new(crate::check::Type::Error(String::new())));
            match sig_ret.and_then(|t| self.layouts.borrow_mut().of(&result(t))) {
                Some(id) => Repr::Enum(id),
                None => Repr::Boxed,
            }
        } else {
            match sig_ret.and_then(|t| self.layouts.borrow_mut().of(t)) {
                Some(id) if agg(id) => Repr::Enum(id),
                _ => repr_of_type_expr(&f.ret),
            }
        };
        (params, ret)
    }

    /// The Cranelift signature of a typed ABI: an enum's aggregate by
    /// address; an enum result written to a hidden last parameter, the
    /// aggregate's address, which the function also returns.
    fn abi_signature(&self, abi: &(Vec<Repr>, Repr)) -> crate::lir::compat::Signature {
        let mut sig = self.module.make_signature();
        for r in &abi.0 {
            sig.params.push(AbiParam::new(r.lir_type()));
        }
        if let Repr::Enum(_) = abi.1 {
            sig.params.push(AbiParam::new(self.pointer_type));
        }
        sig.returns.push(AbiParam::new(abi.1.lir_type()));
        sig
    }

    /// A top-level table's element read (`__list_get__T(NAME, i)`) or
    /// length (`__list_len__T(NAME)`), NAME not a local
    /// (codegen::global_tables): the list's bounds check (an index from
    /// the end counted back from the length; the library's IndexError),
    /// then a load from the table's data; the length a constant. A table
    /// code may read before its binding ran tests the global's set flag
    /// first (the runtime's NameError). None for any other call.
    fn table_read(&mut self, builder: &mut FunctionBuilder, name: &str, args: &[crate::mir::MirExpr], vars: &Vars) -> Result<Option<TV>, String> {
        let get = name.starts_with("__list_get__") && args.len() == 2;
        if !(get || name.starts_with("__list_len__") && args.len() == 1) {
            return Ok(None);
        }
        let MirExprKind::Name(t) = &args[0].kind else { return Ok(None) };
        if vars.contains_key(t) || self.indirect.contains_key(t) {
            return Ok(None);
        }
        let Some((n, width, repr, early)) = self.global_tables.get(t).map(|g| (g.len, g.width, g.repr, g.early)) else { return Ok(None) };
        if self.func_sigs.get(name).map(|abi| abi.1) != Some(if get { repr } else { Repr::Int }) {
            return Ok(None);
        }
        if early {
            let Some(addr) = self.global_addr(builder, t) else { return Ok(None) };
            let set = builder.ins().load(types::I64, MemFlagsData::new(), addr, 8);
            let (unset_b, ok_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(set, ok_b, &[], unset_b, &[]);
            builder.switch_to_block(unset_b);
            builder.seal_block(unset_b);
            let name_addr = self.str_addr(builder, t)?;
            // the NameError's panic: it does not return
            self.call_rt1(builder, self.rt.global_get, &[name_addr])?;
            builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
            builder.switch_to_block(ok_b);
            builder.seal_block(ok_b);
        }
        if !get {
            return Ok(Some(TV { v: builder.ins().iconst(types::I64, n), repr: Repr::Int }));
        }
        let i = self.lower_as(builder, &args[1], Repr::Int, vars)?;
        let neg = builder.ins().icmp_imm(IntCC::SignedLessThan, i, 0);
        let up = builder.ins().iadd_imm(i, n);
        let j = builder.ins().select(neg, up, i);
        let ok = builder.ins().icmp_imm(IntCC::UnsignedLessThan, j, n);
        let (bad_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(ok, ok_b, &[], bad_b, &[]);
        builder.switch_to_block(bad_b);
        builder.seal_block(bad_b);
        let m = self.str_addr(builder, "IndexError: list index out of bounds")?;
        self.call_rt(builder, self.rt.panic_msg, &[m])?;
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        let base = self.table_address(builder, t)?;
        let off = builder.ins().imul_imm(j, width);
        let at = builder.ins().iadd(base, off);
        Ok(Some(self.ptr_load(builder, at, repr, false)?))
    }

    /// The address of a top-level table's data, defined at its first use.
    fn table_address(&mut self, builder: &mut FunctionBuilder, t: &str) -> Result<Value, String> {
        let id = match self.table_data.get(t) {
            Some(id) => *id,
            None => {
                let bytes = self.tables.get(t).or(self.global_tables.get(t).map(|g| &g.bytes)).ok_or("a table without its data")?.clone();
                let id = self.module.declare_data(&format!("pat_table_{}", self.data_counter), Linkage::Local, false, false).map_err(|e| e.to_string())?;
                self.data_counter += 1;
                let mut desc = DataDescription::new();
                desc.define(bytes.into_boxed_slice());
                self.module.define_data(id, &desc).map_err(|e| e.to_string())?;
                self.table_data.insert(t.to_string(), id);
                id
            }
        };
        let gv = self.module.declare_data_in_func(id, builder.func);
        Ok(builder.ins().symbol_value(self.pointer_type, gv))
    }

    /// The representation an expression's static type calls for
    /// (boxed when unknown).
    /// A call by name of the program's own callable: a local function
    /// value, an extern, an async or an ordinary function.
    fn lower_named_call(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        fty: Option<&crate::check::Type>,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<TV, String> {
        if let Some(tv) = self.table_read(builder, name, args, vars)? {
            return Ok(tv);
        }
        // the deep copy of a class by value: a box of its words
        if let ([value], true) = (args, name.starts_with("__clone_type__")) {
            if let Some(id) = self.class_layout(value) {
                let (addr, rel) = self.class_place(builder, value, id, vars)?;
                let b = self.agg_to_box(builder, id, addr)?;
                if let Some(r) = rel {
                    self.release(builder, r)?;
                }
                return Ok(Self::boxed(b));
            }
        }
        // a function value in a local, or in a global (`G = lambda y: y`)
        let global_value = !self.funcs.contains_key(name)
            && !self.externs.contains_key(name)
            && !self.func_async.contains(name)
            && self.global_index.contains_key(name);
        if vars.contains_key(name) || self.indirect.contains_key(name) || global_value {
            let fv = self.load_var(builder, name, vars)?;
            if let Some(tv) = self.call_value_typed(builder, fv.v, fty, args, vars)? {
                return Ok(tv);
            }
            let (sargs, vars2, rel) = self.stable_args(builder, args, vars)?;
            let (arr, _, temps) = self.lower_args_array(builder, &sargs, &vars2)?;
            let before = self.arg_words(builder, arr, args.len());
            let n = self.nargs_taking_back(builder, args.len());
            let r = self.call_rt1(builder, self.rt.call_closure, &[fv.v, arr, n])?;
            self.class_args_back(builder, args, arr, vars)?;
            self.args_taken_back(builder, &sargs, arr, &before, &vars2)?;
            self.release_all(builder, &temps)?;
            self.release_all(builder, &rel)?;
            // the lifted lambda is Result-returning:
            // unwrap-or-propagate (like `?`)
            return Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?));
        }
        // an extern "C" function: a direct C call with
        // unboxed arguments, the result raw
        if let Some(ef) = self.externs.get(name).cloned() {
            return self.lower_extern_call(builder, &ef, args, vars);
        }
        // an async call returns a Future (not executed): the
        // function's trampoline + its arguments
        if self.func_async.contains(name) {
            let tramp_addr = self.future_tramp_addr(builder, name)?;
            let (arr, n, temps) = self.lower_args_array(builder, args, vars)?;
            let fut = self.call_rt1(builder, self.rt.future_new, &[tramp_addr, arr, n])?;
            self.release_all(builder, &temps)?;
            return Ok(Self::boxed(fut));
        }
        // the library's element read, store or length of a list read as a
        // `borrow_chain` (`a[i][k]`, `a[i][k] = v`, `xs[i].items[j]`),
        // the other arguments running nothing: the list borrowed, its
        // base released after the call (a store's only when the element
        // it lets go runs no code)
        if (name.starts_with("__list_get__") || name.starts_with("__list_len__") || (name.starts_with("__list_set__") && args.len() == 3 && Self::drop_free(args[2].ty.as_ref())))
            && !args.is_empty()
            && self.func_sigs.get(name).is_some_and(|abi| abi.0.first() == Some(&Repr::Boxed) && !matches!(abi.1, Repr::Enum(_)))
            && !self.func_throws.get(name).copied().unwrap_or(false)
            && self.borrow_chain(&args[0], vars)
            && args[1..].iter().all(|a| self.runs_nothing(a, vars))
        {
            let fid = *self.funcs.get(name).ok_or_else(|| format!("the runtime library has no `{}`", name))?;
            let abi = self.func_sigs.get(name).cloned().unwrap();
            let (l, root) = self.lower_recv(builder, &args[0], vars)?;
            let result = self.call_typed(builder, fid, &abi, &[l], &args[1..], vars)?;
            if let Some(r) = root {
                self.release(builder, r)?;
            }
            return Ok(TV { v: result, repr: abi.1 });
        }
        if let Some(fid) = self.funcs.get(name).copied() {
            // a direct call in the callee's typed ABI: a raw
            // parameter takes the register value, a boxed one
            // borrows a box (an `own` param retains on entry);
            // the boxed temporaries are released after the call
            let abi = self.func_sigs.get(name).cloned().unwrap_or((vec![Repr::Boxed; args.len()], Repr::Boxed));
            let result = self.call_typed(builder, fid, &abi, &[], args, vars)?;
            if let (true, Repr::Enum(id)) = (self.func_throws.get(name).copied().unwrap_or(false), abi.1) {
                return self.unwrap_agg_or_propagate(builder, id, result);
            }
            if let Repr::Enum(id) = abi.1 {
                // an enum result where no layout is expected: boxed
                return Ok(Self::boxed(self.agg_into_box(builder, id, result)?));
            }
            // a throwing callee's low-level return is the Result
            // error channel: unwrap-or-propagate (like `?`)
            if self.func_throws.get(name).copied().unwrap_or(false) {
                return Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, result)?));
            }
            return Ok(TV { v: result, repr: abi.1 });
        }
        return Err(format!(
            "Cranelift backend: unknown function `{}` (first slice)",
            name
        ));
    }

    /// The vector shape of a simd-typed expression: its lanes, of a number
    /// type but the half floats, in one vector of the LIR (of any width:
    /// LLVM and the Cranelift translator legalize it).
    fn simd_shape(&self, e: &crate::mir::MirExpr) -> Option<ClifShape> {
        Self::shape_of_type(e.ty.as_ref()?)
    }

    /// The vector shape of a simd type (see `simd_shape`).
    fn shape_of_type(t: &crate::check::Type) -> Option<ClifShape> {
        use crate::check::Type;
        use crate::num::Num;
        let Type::Simd(lane, n) = t else { return None };
        let Type::Const(n) = **n else { return None };
        let (lane, tag, float, signed, num) = match &**lane {
            Type::Int => (types::I64, 0, false, true, None),
            Type::Float => (types::F64, 1, true, true, None),
            Type::Num(k) => (
                match k {
                    Num::I8 | Num::U8 => types::I8,
                    Num::I16 | Num::U16 => types::I16,
                    Num::I32 | Num::U32 => types::I32,
                    Num::U64 => types::I64,
                    Num::F32 => types::F32,
                    _ => return None,
                },
                k.tag(),
                k.is_float(),
                k.is_signed(),
                Some(*k),
            ),
            _ => return None,
        };
        if !(1..=64).contains(&n) {
            return None;
        }
        let vty = crate::lir::Ty::Vec(
            match lane {
                types::I8 => crate::lir::Lane::I8,
                types::I16 => crate::lir::Lane::I16,
                types::I32 => crate::lir::Lane::I32,
                types::F32 => crate::lir::Lane::F32,
                types::F64 => crate::lir::Lane::F64,
                _ => crate::lir::Lane::I64,
            },
            n as u8,
        );
        Some(ClifShape { lane, vty, n: n as i64, tag, float, signed, num })
    }

    /// The operators vector instructions do: every one a simd has
    /// (spec/types.md: `+ - * /`, and on integer lanes `& | ^ << >>`).
    fn vec_op_ok(op: BinOp, s: &ClifShape) -> bool {
        matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div)
            || (matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr) && !s.float)
    }

    /// `a op b` on vector registers, `b` a vector or one lane's value
    /// (in every lane). Integer `+ - *` wrap; a shift whose count is
    /// outside the lane's width and an integer division by zero or of
    /// the lane type's least value by -1 panic as the scalars' do
    /// (src/num.rs): one test of the scalar operand, or of the vectors'
    /// lanes reduced, and the boxed operator (the runtime's, lane by
    /// lane) reports the panic on the cold path.
    fn vec_binop(&mut self, builder: &mut FunctionBuilder, op: BinOp, a: Value, b: VecArg, s: &ClifShape) -> Result<Value, String> {
        use crate::lir::ReduceOp as R;
        let bv = match b {
            VecArg::Vec(v) => v,
            VecArg::Lane(x) => builder.ins().splat(s.vty, x),
        };
        match op {
            BinOp::Shl | BinOp::Shr => {
                // a negative count is, unsigned, a large one
                let bits = s.lane.bits() as i64;
                let top = match b {
                    VecArg::Lane(x) => x,
                    VecArg::Vec(v) => builder.ins().reduce(R::UMax, v),
                };
                let ok = builder.ins().icmp_imm(IntCC::UnsignedLessThan, top, bits);
                self.vec_panic_unless(builder, ok, op, a, bv, s)?;
                Ok(match (op, s.signed) {
                    (BinOp::Shl, _) => builder.ins().ishl(a, bv),
                    (_, true) => builder.ins().sshr(a, bv),
                    _ => builder.ins().ushr(a, bv),
                })
            }
            BinOp::Div if !s.float => {
                let least = match b {
                    VecArg::Lane(x) => x,
                    VecArg::Vec(v) => builder.ins().reduce(R::UMin, v),
                };
                let mut bad = builder.ins().icmp_imm(IntCC::Equal, least, 0);
                if s.signed {
                    // the least value divided by -1 overflows
                    let min = builder.ins().iconst(s.lane, i64::MIN >> (64 - s.lane.bits()));
                    let ovf = match b {
                        VecArg::Lane(x) => {
                            let m1 = builder.ins().icmp_imm(IntCC::Equal, x, -1);
                            let lo = builder.ins().reduce(R::SMin, a);
                            let at_min = builder.ins().icmp(IntCC::Equal, lo, min);
                            builder.ins().band(m1, at_min)
                        }
                        VecArg::Vec(v) => {
                            let mins = builder.ins().splat(s.vty, min);
                            let m1 = builder.ins().iconst(s.lane, -1);
                            let m1s = builder.ins().splat(s.vty, m1);
                            let x = builder.ins().icmp_mask(IntCC::Equal, a, mins);
                            let y = builder.ins().icmp_mask(IntCC::Equal, v, m1s);
                            let both = builder.ins().band(x, y);
                            let any = builder.ins().reduce(R::UMax, both);
                            builder.ins().icmp_imm(IntCC::NotEqual, any, 0)
                        }
                    };
                    bad = builder.ins().bor(bad, ovf);
                }
                let ok = builder.ins().bxor_imm(bad, 1);
                self.vec_panic_unless(builder, ok, op, a, bv, s)?;
                Ok(if s.signed { builder.ins().sdiv(a, bv) } else { builder.ins().udiv(a, bv) })
            }
            _ => Ok(match (op, s.float) {
                (BinOp::Add, false) => builder.ins().iadd(a, bv),
                (BinOp::Sub, false) => builder.ins().isub(a, bv),
                (BinOp::Mul, false) => builder.ins().imul(a, bv),
                (BinOp::Add, true) => builder.ins().fadd(a, bv),
                (BinOp::Sub, true) => builder.ins().fsub(a, bv),
                (BinOp::Mul, true) => builder.ins().fmul(a, bv),
                (BinOp::Div, true) => builder.ins().fdiv(a, bv),
                (BinOp::BitAnd, _) => builder.ins().band(a, bv),
                (BinOp::BitOr, _) => builder.ins().bor(a, bv),
                (BinOp::BitXor, _) => builder.ins().bxor(a, bv),
                _ => return Err(format!("Cranelift backend: no vector `{}`", op.symbol())),
            }),
        }
    }

    /// Unless `ok` holds, the panic of the first lane that fails, as the
    /// scalars' operator raises it: a shift's count outside the lane's
    /// width, a division's zero divisor or overflow (the runtime's
    /// panics, on the cold path).
    fn vec_panic_unless(&mut self, builder: &mut FunctionBuilder, ok: Value, op: BinOp, a: Value, b: Value, s: &ClifShape) -> Result<(), String> {
        let (bad_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(ok, ok_b, &[], bad_b, &[]);
        builder.switch_to_block(bad_b);
        builder.seal_block(bad_b);
        if matches!(op, BinOp::Shl | BinOp::Shr) {
            let (one, wide) = (builder.ins().iconst(types::I64, 1), builder.ins().iconst(types::I64, 64));
            self.call_rt1(builder, self.rt.shl_int, &[one, wide])?;
        } else {
            // the lanes in order: the first zero divisor, or (signed) the
            // first least value divided by -1
            let head = builder.create_block();
            let i = builder.append_block_param(head, types::I64);
            let zero_i = builder.ins().iconst(types::I64, 0);
            builder.ins().jump(head, &[BlockArg::Value(zero_i)]);
            builder.switch_to_block(head);
            let (zero_b, next_b, ovf_b, step_b) = (builder.create_block(), builder.create_block(), builder.create_block(), builder.create_block());
            let (ai, bi) = (builder.ins().extractlane_dyn(a, i), builder.ins().extractlane_dyn(b, i));
            let z = builder.ins().icmp_imm(IntCC::Equal, bi, 0);
            builder.ins().brif(z, zero_b, &[], next_b, &[]);
            builder.switch_to_block(zero_b);
            builder.seal_block(zero_b);
            let (one, zero) = (builder.ins().iconst(types::I64, 1), builder.ins().iconst(types::I64, 0));
            self.call_rt1(builder, self.rt.div_int, &[one, zero])?;
            builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
            builder.switch_to_block(next_b);
            builder.seal_block(next_b);
            if s.signed {
                let min = builder.ins().iconst(s.lane, i64::MIN >> (64 - s.lane.bits()));
                let at_min = builder.ins().icmp(IntCC::Equal, ai, min);
                let m1 = builder.ins().icmp_imm(IntCC::Equal, bi, -1);
                let ovf = builder.ins().band(at_min, m1);
                builder.ins().brif(ovf, ovf_b, &[], step_b, &[]);
            } else {
                builder.ins().jump(step_b, &[]);
            }
            builder.switch_to_block(ovf_b);
            builder.seal_block(ovf_b);
            self.call_rt(builder, self.rt.int_overflow, &[])?;
            builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
            builder.switch_to_block(step_b);
            builder.seal_block(step_b);
            let i1 = builder.ins().iadd_imm(i, 1);
            let more = builder.ins().icmp_imm(IntCC::SignedLessThan, i1, s.n);
            let end_b = builder.create_block();
            builder.ins().brif(more, head, &[BlockArg::Value(i1)], end_b, &[]);
            builder.seal_block(head);
            builder.switch_to_block(end_b);
            builder.seal_block(end_b);
        }
        // never returns: the block ends here
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        Ok(())
    }

    /// A simd expression as a vector register (see the LLVM backend).
    fn vec_of(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, s: &ClifShape, vars: &Vars) -> Result<Value, String> {
        match &e.kind {
            MirExprKind::BinOp { op, l, r } if self.simd_shape(e).is_some() && Self::vec_op_ok(*op, s) => {
                let a = if self.simd_shape(l).is_some() { self.vec_of(builder, l, s, vars)? } else { self.splat(builder, l, s, vars)? };
                let b = if self.simd_shape(r).is_some() { VecArg::Vec(self.vec_of(builder, r, s, vars)?) } else { VecArg::Lane(self.lane_scalar(builder, r, s, vars)?) };
                self.vec_binop(builder, *op, a, b, s)
            }
            MirExprKind::UnaryOp { op: UnOp::Neg, e: x } if self.simd_shape(x).is_some() => {
                let v = self.vec_of(builder, x, s, vars)?;
                Ok(if s.float { builder.ins().fneg(v) } else { builder.ins().ineg(v) })
            }
            MirExprKind::UnaryOp { op: UnOp::Pos, e: x } if self.simd_shape(x).is_some() => self.vec_of(builder, x, s, vars),
            // `simd([a, b, ...])` of N values: each lane in place
            MirExprKind::Call { func, args, .. } if Self::simd_of_lanes(func, args, s).is_some() => {
                let lanes = Self::simd_of_lanes(func, args, s).unwrap();
                let mut v = None;
                for (i, x) in lanes.iter().enumerate() {
                    let lane = self.lane_scalar(builder, x, s, vars)?;
                    v = Some(match v {
                        None => builder.ins().splat(s.vty, lane),
                        Some(v) => builder.ins().insertlane(v, lane, i as u8),
                    });
                }
                Ok(v.expect("a simd has lanes"))
            }
            // `a if c else b`: the branch taken, joined (the other is not
            // evaluated)
            MirExprKind::Cond { test, body, orelse } => {
                let c = self.lower_bool(builder, test, vars)?;
                let (then_b, else_b, end_b) = (builder.create_block(), builder.create_block(), builder.create_block());
                let out = builder.append_block_param(end_b, s.vty);
                builder.ins().brif(c, then_b, &[], else_b, &[]);
                builder.switch_to_block(then_b);
                let a = self.vec_of(builder, body, s, vars)?;
                builder.ins().jump(end_b, &[BlockArg::Value(a)]);
                builder.switch_to_block(else_b);
                let b = self.vec_of(builder, orelse, s, vars)?;
                builder.ins().jump(end_b, &[BlockArg::Value(b)]);
                builder.switch_to_block(end_b);
                Ok(out)
            }
            // a simd local: its aggregate's lanes
            MirExprKind::Name(n) if matches!(self.var_repr(n, vars), Some(Repr::Enum(id)) if self.layout(id).simd_type().is_some()) => {
                let addr = self.agg_place(builder, n, vars)?;
                Ok(Self::agg_vec_load(builder, addr, s))
            }
            // a ptr[simd]'s element: one vector load
            MirExprKind::Index { value, index } if crate::codegen::ptr_simd_of(value).is_some() => {
                let (_, w) = crate::codegen::ptr_elem_of(value).unwrap()?;
                let at = self.ptr_slot(builder, value, index, w, vars)?;
                Ok(builder.ins().vec_load(s.vty, at, 0))
            }
            // the lane-by-lane methods
            MirExprKind::Call { func, args, .. } if matches!(&func.kind, MirExprKind::Attr { value, name } if self.simd_shape(value).is_some() && Self::vec_method(name, args, s)) => {
                let MirExprKind::Attr { value, name } = &func.kind else { unreachable!() };
                let a = self.vec_of(builder, value, s, vars)?;
                if name == "shift_lanes" {
                    if let MirExprKind::Int(k) = args[0].kind {
                        // past N lanes every lane is a zero
                        return Ok(builder.ins().shift_lanes(a, k.clamp(-s.n as i128, s.n as i128) as i8));
                    }
                    // a count known at run time: the lanes stored between two
                    // runs of N zeros, the N lanes k before them read back
                    let k = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                    let lb = (s.lane.bits() / 8) as i64;
                    let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (3 * s.n * lb) as u32, 4));
                    let at = builder.ins().stack_addr(self.pointer_type, slot, 0);
                    let zero = match s.lane {
                        types::F32 => builder.ins().f32const(0.0),
                        types::F64 => builder.ins().f64const(0.0),
                        t => builder.ins().iconst(t, 0),
                    };
                    let zeros = builder.ins().splat(s.vty, zero);
                    builder.ins().store(MemFlagsData::new(), zeros, at, 0);
                    builder.ins().store(MemFlagsData::new(), a, at, (s.n * lb) as i32);
                    builder.ins().store(MemFlagsData::new(), zeros, at, (2 * s.n * lb) as i32);
                    let (hi, lo) = (builder.ins().iconst(types::I64, s.n), builder.ins().iconst(types::I64, -s.n));
                    let over = builder.ins().icmp(IntCC::SignedGreaterThan, k, hi);
                    let k = builder.ins().select(over, hi, k);
                    let under = builder.ins().icmp(IntCC::SignedLessThan, k, lo);
                    let k = builder.ins().select(under, lo, k);
                    let back = builder.ins().isub(hi, k);
                    let size = builder.ins().iconst(types::I64, lb);
                    let off = builder.ins().imul(back, size);
                    let p = builder.ins().iadd(at, off);
                    return Ok(builder.ins().vec_load(s.vty, p, 0));
                }
                // every lane's bytes in the other order
                if name == "swap_bytes" {
                    return Ok(if s.lane == types::I8 { a } else { builder.ins().bswap(a) });
                }
                // every lane rotated by one count (its lane type's, modulo
                // the lane width)
                if name == "rotate_left" || name == "rotate_right" {
                    let n = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                    let n = if s.lane == types::I64 { n } else { builder.ins().ireduce(s.lane, n) };
                    let n = builder.ins().splat(s.vty, n);
                    return Ok(if name == "rotate_left" { builder.ins().rotl(a, n) } else { builder.ins().rotr(a, n) });
                }
                let b = self.vec_of(builder, &args[0], s, vars)?;
                if s.float {
                    // `x if x > y else y` (an unordered pair: y)
                    let cc = if name == "maximum" { FloatCC::GreaterThan } else { FloatCC::LessThan };
                    let m = builder.ins().fcmp_mask(cc, a, b);
                    return Ok(builder.ins().bitselect(m, a, b));
                }
                Ok(match (name.as_str(), s.signed) {
                    ("maximum", true) => builder.ins().smax(a, b),
                    ("maximum", false) => builder.ins().umax(a, b),
                    ("minimum", true) => builder.ins().smin(a, b),
                    ("minimum", false) => builder.ins().umin(a, b),
                    ("saturating_add", true) => builder.ins().sadd_sat(a, b),
                    ("saturating_add", false) => builder.ins().uadd_sat(a, b),
                    (_, true) => builder.ins().ssub_sat(a, b),
                    (_, false) => builder.ins().usub_sat(a, b),
                })
            }
            // `simd(x)` of a scalar: x in every lane
            MirExprKind::Call { func, args, .. }
                if matches!(&func.kind, MirExprKind::Name(n) if n == "__simd") && args.len() == 2 && !matches!(args[0].ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::List(_) | crate::check::Type::Tuple(_))) =>
            {
                self.splat(builder, &args[0], s, vars)
            }
            // another simd of an aggregate: its lanes
            _ if matches!(self.expr_repr(e), Repr::Enum(id) if self.layout(id).simd_type().is_some()) => {
                let Repr::Enum(id) = self.expr_repr(e) else { unreachable!() };
                let (addr, _) = self.lower_agg(builder, e, id, vars)?;
                Ok(Self::agg_vec_load(builder, addr, s))
            }
            _ => {
                let (b, rel) = self.lower_boxed(builder, e, vars)?;
                let v = self.box_lanes(builder, b, s)?;
                if rel {
                    self.release(builder, b)?;
                }
                Ok(v)
            }
        }
    }

    /// A simd box's lanes as a vector register (the box borrowed): packed
    /// into a slot by the runtime (a ptr[simd]'s store), one vector load.
    fn box_lanes(&mut self, builder: &mut FunctionBuilder, b: Value, s: &ClifShape) -> Result<Value, String> {
        let at = self.simd_slot(builder, s);
        self.call_rt(builder, self.rt.simd_store, &[b, at])?;
        Ok(builder.ins().vec_load(s.vty, at, 0))
    }

    /// A stack slot of a simd's packed lanes: its address.
    fn simd_slot(&mut self, builder: &mut FunctionBuilder, s: &ClifShape) -> Value {
        let bytes = (s.lane.bits() as i64 / 8) * s.n;
        let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, bytes as u32, 4));
        builder.ins().stack_addr(self.pointer_type, slot, 0)
    }

    /// Is this a lane-by-lane method the vector instructions compute?
    fn vec_method(name: &str, args: &[crate::mir::MirExpr], s: &ClifShape) -> bool {
        match name {
            "maximum" | "minimum" => args.len() == 1,
            "saturating_add" | "saturating_sub" | "rotate_left" | "rotate_right" => args.len() == 1 && !s.float,
            "shift_lanes" => args.len() == 1,
            "swap_bytes" => args.is_empty() && !s.float,
            _ => false,
        }
    }

    /// The lanes of `simd([a, b, ...])`, a list of N values (another
    /// length is the runtime's panic).
    fn simd_of_lanes<'e>(func: &crate::mir::MirExpr, args: &'e [crate::mir::MirExpr], s: &ClifShape) -> Option<&'e [crate::mir::MirExpr]> {
        if !matches!(&func.kind, MirExprKind::Name(n) if n == "__simd") || args.len() != 2 {
            return None;
        }
        match &args[0].kind {
            MirExprKind::List(xs) if xs.len() as i64 == s.n => Some(xs),
            _ => None,
        }
    }

    /// Does `vec_of` compute this simd expression as vector instructions
    /// (not from a box)?
    fn vec_native(&self, e: &crate::mir::MirExpr, s: &ClifShape) -> bool {
        match &e.kind {
            MirExprKind::BinOp { op, .. } => Self::vec_op_ok(*op, s),
            MirExprKind::UnaryOp { op: UnOp::Neg | UnOp::Pos, .. } => true,
            MirExprKind::Index { value, .. } => crate::codegen::ptr_simd_of(value).is_some(),
            MirExprKind::Cond { .. } => true,
            MirExprKind::Call { func, args, .. } => match &func.kind {
                MirExprKind::Attr { value, name } => self.simd_shape(value).is_some() && Self::vec_method(name, args, s),
                MirExprKind::Name(n) => n == "__simd" && args.len() == 2 && (Self::simd_of_lanes(func, args, s).is_some() || !matches!(args[0].ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::List(_) | crate::check::Type::Tuple(_)))),
                _ => false,
            },
            _ => false,
        }
    }

    /// A simd layout's vector shape.
    fn agg_simd_shape(&self, id: u32) -> Option<ClifShape> {
        self.layout(id).simd_type().and_then(|t| Self::shape_of_type(&t))
    }

    /// The lanes of a simd aggregate (after its tag word) as a vector.
    fn agg_vec_load(builder: &mut FunctionBuilder, addr: Value, s: &ClifShape) -> Value {
        builder.ins().vec_load(s.vty, addr, 8)
    }

    fn agg_vec_store(builder: &mut FunctionBuilder, addr: Value, v: Value, s: &ClifShape) {
        let _ = s;
        builder.ins().store(MemFlagsData::new(), v, addr, 8);
    }

    /// The address of a local aggregate (a `var` one's cell, else its
    /// stack slot).
    fn agg_place(&mut self, builder: &mut FunctionBuilder, name: &str, vars: &Vars) -> Result<Value, String> {
        if let (false, Some((addr, _))) = (vars.contains_key(name), self.indirect.get(name)) {
            return Ok(*addr);
        }
        let vs = vars.get(name).ok_or_else(|| format!("Cranelift backend: no aggregate `{}`", name))?;
        Ok(builder.ins().stack_addr(self.pointer_type, vs.slot, 0))
    }

    /// A lane's carried bits.
    fn bits_of_lane(builder: &mut FunctionBuilder, lane: Value, s: &ClifShape) -> Value {
        if s.lane == types::I64 {
            lane
        } else if s.lane == types::F64 {
            builder.ins().bitcast(types::I64, MemFlagsData::new(), lane)
        } else if s.lane == types::F32 {
            let d = builder.ins().fpromote(types::F64, lane);
            builder.ins().bitcast(types::I64, MemFlagsData::new(), d)
        } else if s.signed {
            builder.ins().sextend(types::I64, lane)
        } else {
            builder.ins().uextend(types::I64, lane)
        }
    }

    /// A scalar operand as one lane's value.
    fn lane_scalar(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, s: &ClifShape, vars: &Vars) -> Result<Value, String> {
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        // a fixed-width lane from its carried bits (a uint64 above int's
        // range among them)
        let to = match s.num {
            Some(k) => Repr::Fix(k),
            None if s.float => Repr::Float,
            None => Repr::Int,
        };
        let raw = self.tv_to_raw(builder, tv, owned, to)?;
        Ok(match to {
            Repr::Float => raw,
            Repr::Fix(k) if k.is_float() => {
                let d = builder.ins().bitcast(types::F64, MemFlagsData::new(), raw);
                builder.ins().fdemote(types::F32, d)
            }
            _ if s.lane == types::I64 => raw,
            _ => builder.ins().ireduce(s.lane, raw),
        })
    }

    /// A scalar operand in every lane.
    fn splat(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, s: &ClifShape, vars: &Vars) -> Result<Value, String> {
        let x = self.lane_scalar(builder, e, s, vars)?;
        Ok(builder.ins().splat(s.vty, x))
    }

    /// A vector register as a simd box: its lanes stored packed in a
    /// slot, the box made of them by the runtime (a ptr[simd]'s load).
    fn box_vec(&mut self, builder: &mut FunctionBuilder, v: Value, s: &ClifShape) -> Result<Value, String> {
        let at = self.simd_slot(builder, s);
        builder.ins().store(MemFlagsData::new(), v, at, 0);
        let tag = builder.ins().iconst(types::I64, s.tag);
        let n = builder.ins().iconst(types::I64, s.n);
        self.call_rt1(builder, self.rt.simd_load, &[tag, n, at])
    }

    /// v.sum() / v.min() / v.max(): the lanes in order (an integer sum
    /// wraps; a float sum is the lane-by-lane result exactly).
    fn vec_reduce(&mut self, builder: &mut FunctionBuilder, v: Value, s: &ClifShape, name: &str) -> Result<TV, String> {
        use crate::lir::ReduceOp as R;
        let op = match (name, s.float, s.signed) {
            ("sum", true, _) => R::FAdd,
            ("sum", false, _) => R::Add,
            ("min", _, true) => R::SMin,
            ("min", _, false) => R::UMin,
            ("max", _, true) => R::SMax,
            _ => R::UMax,
        };
        let acc = if s.float && name != "sum" {
            // the lanes in order, a lane taken where it compares below the
            // one kept (v.min()) or not (v.max()): the interpreter's choice
            // at an unordered pair and between zeros of two signs
            let mut acc = builder.ins().extractlane(v, 0);
            for i in 1..s.n {
                let x = builder.ins().extractlane(v, i as u8);
                let below = builder.ins().fcmp(FloatCC::LessThan, x, acc);
                acc = if name == "min" { builder.ins().select(below, x, acc) } else { builder.ins().select(below, acc, x) };
            }
            acc
        } else {
            builder.ins().reduce(op, v)
        };
        Ok(match s.num {
            None if s.float => TV { v: acc, repr: Repr::Float },
            None => TV { v: acc, repr: Repr::Int },
            // a fixed-width lane: its carried bits, no box
            Some(k) => TV { v: Self::bits_of_lane(builder, acc, s), repr: Repr::Fix(k) },
        })
    }

    fn expr_repr(&self, e: &crate::mir::MirExpr) -> Repr {
        let Some(t) = e.ty.as_ref() else { return Repr::Boxed };
        let id = self.layouts.borrow_mut().of(t);
        if let Some(id) = id {
            // the runtime library holds a class by value as its box (the
            // element of a container)
            if !(self.library_pending.is_some() && self.layout(id).class) {
                return Repr::Enum(id);
            }
        }
        // a C function's `own ptr[T]` result owns its memory: a box,
        // freed on drop (the checker types it as the pointer)
        if let MirExprKind::Call { func, .. } = &e.kind {
            if let MirExprKind::Name(f) = &func.kind {
                if self.externs.get(f).is_some_and(|x| crate::codegen::owns_ptr(&x.ret)) {
                    return Repr::Boxed;
                }
            }
        }
        value_repr_of_type(t)
    }

    /// The element representation of an iterable's static type (what a
    /// `for` target of it holds).
    fn elem_repr(&self, e: &crate::mir::MirExpr) -> Repr {
        use crate::check::Type;
        let Some(t) = e.ty.as_ref() else { return Repr::Boxed };
        let t = match t {
            Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => &**inner,
            t => t,
        };
        match t {
            Type::List(t) | Type::Set(t) => repr_of_type(t),
            Type::Dict(k, _) => repr_of_type(k),
            Type::Class(n, _) if n == "range" => Repr::Int,
            // an Iterable[T] yields T whatever the value behind it
            Type::Class(n, args) if n == "Iterable" => args.first().map(repr_of_type).unwrap_or(Repr::Boxed),
            _ => Repr::Boxed,
        }
    }

    /// Is this expression's value a borrow (a load of a local variable:
    /// the slot keeps the reference) rather than a temporary the
    /// statement owns? Only meaningful for boxed values. Globals load
    /// retained (a function can rebind a global while a caller still
    /// holds its old value).
    fn is_borrowed(&self, e: &crate::mir::MirExpr, vars: &Vars) -> bool {
        match &e.kind {
            MirExprKind::Name(n) => self.holds_ref(n, vars),
            _ => false,
        }
    }

    /// Does this name's slot keep the reference its load returns? (An
    /// enum's aggregate reads as a fresh box, the caller's.)
    fn holds_ref(&self, n: &str, vars: &Vars) -> bool {
        match vars.get(n).map(|vs| vs.repr).or_else(|| self.indirect.get(n).map(|(_, r)| *r)) {
            Some(Repr::Enum(_)) => false,
            Some(_) => true,
            None => false,
        }
    }

    /// Does the statement own this lowered value's reference (a boxed
    /// temporary)? Raw values own nothing.
    fn owns(&self, e: &crate::mir::MirExpr, tv: TV, vars: &Vars) -> bool {
        tv.repr == Repr::Boxed && !self.is_borrowed(e, vars)
    }

    fn retain(&mut self, builder: &mut FunctionBuilder, v: Value) -> Result<Value, String> {
        self.call_rt1(builder, self.rt.retain, &[v])
    }

    fn release(&mut self, builder: &mut FunctionBuilder, v: Value) -> Result<(), String> {
        self.uncover(builder, v);
        self.call_rt(builder, self.rt.release, &[v])?;
        Ok(())
    }

    /// Release a boxed temporary once its consumer is done with it (a
    /// borrow or a raw value is left alone).
    fn release_tv(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, tv: TV, vars: &Vars) -> Result<(), String> {
        if self.owns(e, tv, vars) {
            self.release(builder, tv.v)?;
        }
        Ok(())
    }

    /// Box a raw value (a fresh reference the caller owns); a boxed
    /// value passes through.
    fn box_raw(&mut self, builder: &mut FunctionBuilder, tv: TV) -> Result<Value, String> {
        match tv.repr {
            Repr::Boxed => Ok(tv.v),
            Repr::Int => self.call_rt1(builder, self.rt.box_int, &[tv.v]),
            Repr::Float => self.call_rt1(builder, self.rt.box_float, &[tv.v]),
            Repr::Bool => self.call_rt1(builder, self.rt.box_bool, &[tv.v]),
            Repr::Char => self.call_rt1(builder, self.rt.box_char, &[tv.v]),
            Repr::Fix(k) => {
                let tag = builder.ins().iconst(types::I64, k.tag());
                self.call_rt1(builder, self.rt.box_num, &[tag, tv.v])
            }
            Repr::Ptr => {
                let not_owned = builder.ins().iconst(types::I64, 0);
                self.call_rt1(builder, self.rt.box_ptr, &[tv.v, not_owned])
            }
            Repr::Enum(_) | Repr::Addr(_) => Err("Cranelift backend: an aggregate or a place's address is not a scalar".to_string()),
        }
    }

    /// The raw value inside a box (the box is left alone).
    fn unbox(&mut self, builder: &mut FunctionBuilder, v: Value, repr: Repr) -> Result<Value, String> {
        match repr {
            Repr::Int => self.call_rt1(builder, self.rt.unbox_int, &[v]),
            Repr::Float => self.call_rt1(builder, self.rt.unbox_float, &[v]),
            Repr::Bool => self.call_rt1(builder, self.rt.truthy, &[v]),
            Repr::Char => self.call_rt1(builder, self.rt.unbox_char, &[v]),
            // a box of the kind (the static type says so): its carried bits
            Repr::Fix(_) => Ok(builder.ins().load(types::I64, MemFlagsData::new(), v, 16)),
            Repr::Ptr => self.call_rt1(builder, self.rt.unbox_ptr, &[v]),
            Repr::Boxed | Repr::Enum(_) | Repr::Addr(_) => Ok(v),
        }
    }

    /// A raw value in another raw representation.
    fn convert_raw(&mut self, builder: &mut FunctionBuilder, v: Value, from: Repr, to: Repr) -> Result<Value, String> {
        if from == to {
            return Ok(v);
        }
        if let (Repr::Fix(_), _) | (_, Repr::Fix(_)) = (from, to) {
            return self.convert_fix(builder, v, from, to);
        }
        Ok(match (from, to) {
            (Repr::Int, Repr::Float) | (Repr::Char, Repr::Float) => builder.ins().fcvt_from_sint(types::F64, v),
            (Repr::Bool, Repr::Float) => {
                let i = builder.ins().uextend(types::I64, v);
                builder.ins().fcvt_from_sint(types::F64, i)
            }
            (Repr::Float, Repr::Int) | (Repr::Float, Repr::Char) => self.call_rt1(builder, self.rt.float_to_int, &[v])?,
            (Repr::Float, Repr::Bool) => {
                let zero = builder.ins().f64const(0.0);
                builder.ins().fcmp(FloatCC::NotEqual, v, zero)
            }
            (Repr::Bool, Repr::Int) | (Repr::Bool, Repr::Char) => builder.ins().uextend(types::I64, v),
            (Repr::Int, Repr::Bool) | (Repr::Char, Repr::Bool) => builder.ins().icmp_imm(IntCC::NotEqual, v, 0),
            (Repr::Int, Repr::Char) | (Repr::Char, Repr::Int) => v,
            _ => return Err(format!("Cranelift backend: bad scalar conversion {:?} -> {:?}", from, to)),
        })
    }

    /// A conversion to or from a fixed-width number in a register: `int`
    /// and `float` of one natively, any other through the runtime's
    /// checked conversion of its box.
    fn convert_fix(&mut self, builder: &mut FunctionBuilder, v: Value, from: Repr, to: Repr) -> Result<Value, String> {
        use crate::num::Num;
        match (from, to) {
            (Repr::Fix(Num::U64), Repr::Int) => {
                let neg = builder.ins().icmp_imm(IntCC::SignedLessThan, v, 0);
                self.overflow_if(builder, neg)?;
                return Ok(v);
            }
            (Repr::Fix(k), Repr::Int) if k.is_int() => return Ok(v),
            (Repr::Fix(k), Repr::Float) if k.is_float() => return Ok(builder.ins().bitcast(types::F64, MemFlagsData::new(), v)),
            // `int(x)` of a float kind: its double's
            (Repr::Fix(k), Repr::Int) if k.is_float() => {
                let f = builder.ins().bitcast(types::F64, MemFlagsData::new(), v);
                return self.convert_raw(builder, f, Repr::Float, Repr::Int);
            }
            (Repr::Fix(Num::U64), Repr::Float) => return Ok(builder.ins().fcvt_from_uint(types::F64, v)),
            (Repr::Fix(k), Repr::Float) if k.is_int() => return Ok(builder.ins().fcvt_from_sint(types::F64, v)),
            (_, Repr::Fix(k)) => {
                if let Some(out) = self.fix_of(builder, v, from, k)? {
                    return Ok(out);
                }
            }
            _ => {}
        }
        let b = self.box_raw(builder, TV { v, repr: from })?;
        let out = match to {
            Repr::Fix(k) => {
                let tag = builder.ins().iconst(types::I64, k.tag());
                let c = self.call_rt1(builder, self.rt.num_convert, &[tag, b])?;
                let bits = builder.ins().load(types::I64, MemFlagsData::new(), c, 16);
                self.release(builder, c)?;
                bits
            }
            _ => self.unbox(builder, b, to)?,
        };
        self.release(builder, b)?;
        Ok(out)
    }

    /// An integer in a register (an `int`, or a fixed-width integer
    /// `from`) at the fixed-width integer kind `k`, checked as the
    /// runtime's conversion is (core.c, `pat_num_convert`): outside
    /// k's range is an overflow, as is a `uint64` above `int`'s.
    fn fix_int_from(&mut self, builder: &mut FunctionBuilder, v: Value, from: Repr, k: crate::num::Num) -> Result<Value, String> {
        use crate::num::Num;
        // a negative int as a uint64, or a uint64 above int's range
        if (k == Num::U64) != (from == Repr::Fix(Num::U64)) {
            let neg = builder.ins().icmp_imm(IntCC::SignedLessThan, v, 0);
            self.overflow_if(builder, neg)?;
        }
        if k.bytes() == 8 {
            return Ok(v);
        }
        let ty = crate::lir::Ty::int(8 * k.bytes() as u16).ok_or("bad integer width")?;
        let t = builder.ins().ireduce(ty, v);
        let back = if k.is_signed() { builder.ins().sextend(types::I64, t) } else { builder.ins().uextend(types::I64, t) };
        let ne = builder.ins().icmp(IntCC::NotEqual, back, v);
        self.overflow_if(builder, ne)?;
        Ok(back)
    }

    /// `k(x)` natively (src/num.rs, from_int / from_float), or None: an
    /// integer kind from an int or another integer kind, checked; a kind
    /// from a float or a float32 (an integer kind: truncated, a value
    /// outside it or NaN panics); a float kind from an int (rounded once,
    /// from the int's exact value).
    fn fix_of(&mut self, builder: &mut FunctionBuilder, v: Value, from: Repr, k: crate::num::Num) -> Result<Option<Value>, String> {
        use crate::num::Num;
        // a bool is 0 or 1: zero-extended, in every integer kind's range
        if from == Repr::Bool {
            let w = builder.ins().uextend(types::I64, v);
            return if k.is_int() { Ok(Some(w)) } else { self.fix_of(builder, w, Repr::Int, k) };
        }
        if k.is_int() && (from == Repr::Int || matches!(from, Repr::Fix(f) if f.is_int())) {
            return Ok(Some(self.fix_int_from(builder, v, from, k)?));
        }
        // a 64-bit integer to float32 or bfloat16 rounds once, from its exact
        // value: through a double, a value beyond 2^53 would round twice
        // (an int32 or narrower is exact in a double, float16 saturates
        // before the difference shows)
        if matches!(k, Num::F32 | Num::BF16) && matches!(from, Repr::Int | Repr::Fix(Num::U64)) {
            let unsigned = from == Repr::Fix(Num::U64);
            let r = if k == Num::F32 {
                let r32 = if unsigned { builder.ins().fcvt_from_uint(types::F32, v) } else { builder.ins().fcvt_from_sint(types::F32, v) };
                builder.ins().fpromote(types::F64, r32)
            } else {
                let tag = builder.ins().iconst(types::I64, k.tag());
                let flag = builder.ins().iconst(types::I64, unsigned as i64);
                self.call_rt1(builder, self.rt.num_round_int, &[tag, v, flag])?
            };
            return Ok(Some(builder.ins().bitcast(types::I64, MemFlagsData::new(), r)));
        }
        let f = match from {
            Repr::Float => v,
            Repr::Fix(f) if f.is_float() => builder.ins().bitcast(types::F64, MemFlagsData::new(), v),
            Repr::Fix(Num::U64) if k.is_float() => builder.ins().fcvt_from_uint(types::F64, v),
            Repr::Int | Repr::Fix(_) if k.is_float() => builder.ins().fcvt_from_sint(types::F64, v),
            _ => return Ok(None),
        };
        if k.is_float() {
            return Ok(Some(self.round_to_kind(builder, f, k)?));
        }
        if !k.is_int() {
            return Ok(None);
        }
        let t = builder.ins().trunc(f);
        let (lo, hi) = fix_float_bounds(k);
        let (lo, hi) = (builder.ins().f64const(lo), builder.ins().f64const(hi));
        let above = builder.ins().fcmp(FloatCC::GreaterThanOrEqual, t, lo);
        // a 64-bit kind's bound is 2^63 or 2^64 itself (2^63 - 1 rounds up
        // to it in a double), outside the kind
        let below = builder.ins().fcmp(if k.bits() == 64 { FloatCC::LessThan } else { FloatCC::LessThanOrEqual }, t, hi);
        let inside = builder.ins().band(above, below);
        let outside = builder.ins().bxor_imm(inside, 1);
        self.overflow_if(builder, outside)?;
        Ok(Some(if k == Num::U64 { builder.ins().fcvt_to_uint(types::I64, t) } else { builder.ins().fcvt_to_sint(types::I64, t) }))
    }

    /// A double rounded to a float kind, as its carried bits: float32 by
    /// the instructions, float16 and bfloat16 by the runtime's rounding.
    fn round_to_kind(&mut self, builder: &mut FunctionBuilder, f: Value, k: crate::num::Num) -> Result<Value, String> {
        let r = if k == crate::num::Num::F32 {
            let r32 = builder.ins().fdemote(types::F32, f);
            builder.ins().fpromote(types::F64, r32)
        } else {
            let tag = builder.ins().iconst(types::I64, k.tag());
            self.call_rt1(builder, self.rt.num_round, &[tag, f])?
        };
        Ok(builder.ins().bitcast(types::I64, MemFlagsData::new(), r))
    }

    /// Panic with an integer overflow when `c` (a raw bool) holds.
    fn overflow_if(&mut self, builder: &mut FunctionBuilder, c: Value) -> Result<(), String> {
        let (ovf_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(c, ovf_b, &[], ok_b, &[]);
        builder.switch_to_block(ovf_b);
        builder.seal_block(ovf_b);
        self.call_rt(builder, self.rt.int_overflow, &[])?;
        // never returns: the block ends here
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        Ok(())
    }

    /// `a op b` on two registers of one fixed-width kind, checked as the
    /// runtime checks its boxes (num_binop): an integer result must fit
    /// the kind, a division by zero panics, `float32` rounds. None for
    /// an operator left to the runtime.
    fn fix_binop(&mut self, builder: &mut FunctionBuilder, op: BinOp, k: crate::num::Num, a: Value, b: Value) -> Result<Option<Value>, String> {
        use crate::num::Num;
        if k.is_float() {
            let (x, y) = (
                builder.ins().bitcast(types::F64, MemFlagsData::new(), a),
                builder.ins().bitcast(types::F64, MemFlagsData::new(), b),
            );
            let r = match op {
                BinOp::Add => builder.ins().fadd(x, y),
                BinOp::Sub => builder.ins().fsub(x, y),
                BinOp::Mul => builder.ins().fmul(x, y),
                BinOp::Div => builder.ins().fdiv(x, y),
                _ => return Ok(None),
            };
            return Ok(Some(self.round_to_kind(builder, r, k)?));
        }
        if matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) {
            // a zero divisor: the runtime's division panics
            let (zero_b, ok_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(b, ok_b, &[], zero_b, &[]);
            builder.switch_to_block(zero_b);
            builder.seal_block(zero_b);
            self.call_rt1(builder, self.rt.div_int, &[a, b])?;
            builder.ins().jump(ok_b, &[]);
            builder.switch_to_block(ok_b);
            builder.seal_block(ok_b);
        }
        let r = match (op, k) {
            (BinOp::BitAnd, _) => return Ok(Some(builder.ins().band(a, b))),
            (BinOp::BitOr, _) => return Ok(Some(builder.ins().bor(a, b))),
            (BinOp::BitXor, _) => return Ok(Some(builder.ins().bxor(a, b))),
            (BinOp::Add | BinOp::Sub | BinOp::Mul, Num::U64) => {
                let (r, over) = match op {
                    BinOp::Add => builder.ins().uadd_overflow(a, b),
                    BinOp::Sub => builder.ins().usub_overflow(a, b),
                    _ => builder.ins().umul_overflow(a, b),
                };
                self.overflow_if(builder, over)?;
                return Ok(Some(r));
            }
            (BinOp::Div | BinOp::FloorDiv, Num::U64) => return Ok(Some(builder.ins().udiv(a, b))),
            (BinOp::Mod, Num::U64) => return Ok(Some(builder.ins().urem(a, b))),
            (BinOp::Add | BinOp::Sub | BinOp::Mul, _) => self.overflow_checked(builder, op, a, b)?,
            // the narrower kinds: exact in i64 (no INT64_MIN / -1 here)
            (BinOp::Div, _) => builder.ins().sdiv(a, b),
            // floored on a signed kind; the same as truncated on an
            // unsigned one (both operands non-negative)
            (BinOp::FloorDiv | BinOp::Mod, _) if k.is_signed() => Self::floored(builder, op, a, b),
            (BinOp::FloorDiv, _) => builder.ins().sdiv(a, b),
            (BinOp::Mod, _) => builder.ins().srem(a, b),
            _ => return Ok(None),
        };
        // the result must fit the kind
        let narrow = match k {
            Num::I8 | Num::U8 => types::I8,
            Num::I16 | Num::U16 => types::I16,
            _ => types::I32,
        };
        let t = builder.ins().ireduce(narrow, r);
        let back = if k.is_signed() { builder.ins().sextend(types::I64, t) } else { builder.ins().uextend(types::I64, t) };
        let off = builder.ins().icmp(IntCC::NotEqual, back, r);
        self.overflow_if(builder, off)?;
        Ok(Some(r))
    }

    /// `a.checked_op(b)` on integers in registers (spec/types.md): the
    /// result's register value and an i8 flag, 1 where the operator
    /// gives a result and 0 where it would panic (the result then
    /// meaningless). None for another method or receiver.
    fn checked_int_op(
        &mut self,
        builder: &mut FunctionBuilder,
        value: &crate::mir::MirExpr,
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<(Value, Value, Repr)>, String> {
        let r = self.expr_repr(value);
        let int = matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int());
        if !int || args.len() != 1 || !matches!(name, "checked_add" | "checked_sub" | "checked_mul" | "checked_div" | "checked_mod") {
            return Ok(None);
        }
        let (bits, signed) = match r {
            Repr::Fix(k) => (k.bits(), k.is_signed()),
            _ => (64, true),
        };
        let a = self.lower_as(builder, value, r, vars)?;
        let b = self.lower_as(builder, &args[0], r, vars)?;
        let (v, ok) = match name {
            "checked_add" | "checked_sub" | "checked_mul" if bits == 64 => {
                let (v, over) = match (name, signed) {
                    ("checked_add", true) => builder.ins().sadd_overflow(a, b),
                    ("checked_sub", true) => builder.ins().ssub_overflow(a, b),
                    ("checked_mul", true) => builder.ins().smul_overflow(a, b),
                    ("checked_add", false) => builder.ins().uadd_overflow(a, b),
                    ("checked_sub", false) => builder.ins().usub_overflow(a, b),
                    _ => builder.ins().umul_overflow(a, b),
                };
                (v, builder.ins().bxor_imm(over, 1))
            }
            "checked_add" | "checked_sub" | "checked_mul" => {
                // exact in 64 bits (two 32-bit factors fit), then the
                // kind's range
                let v = match name {
                    "checked_add" => builder.ins().iadd(a, b),
                    "checked_sub" => builder.ins().isub(a, b),
                    _ => builder.ins().imul(a, b),
                };
                let ok = Self::fits_kind(builder, v, bits, signed);
                (v, ok)
            }
            _ => {
                // a zero divisor, and INT64_MIN / -1, divide by 1 instead
                // (the flag says None; MIN % -1 is 0, a result)
                let zero = builder.ins().icmp_imm(IntCC::Equal, b, 0);
                let bad = if signed && bits == 64 {
                    let min = builder.ins().icmp_imm(IntCC::Equal, a, i64::MIN);
                    let neg1 = builder.ins().icmp_imm(IntCC::Equal, b, -1);
                    let over = builder.ins().band(min, neg1);
                    builder.ins().bor(zero, over)
                } else {
                    zero
                };
                let one = builder.ins().iconst(types::I64, 1);
                let d = builder.ins().select(bad, one, b);
                let v = match (name, signed) {
                    ("checked_div", true) => builder.ins().sdiv(a, d),
                    ("checked_div", false) => builder.ins().udiv(a, d),
                    (_, true) => Self::floored(builder, BinOp::Mod, a, d),
                    _ => builder.ins().urem(a, d),
                };
                let fails = if name == "checked_div" { bad } else { zero };
                let mut ok = builder.ins().bxor_imm(fails, 1);
                // a narrow signed quotient may leave the kind (-128 / -1)
                if bits < 64 && signed && name == "checked_div" {
                    let fits = Self::fits_kind(builder, v, bits, signed);
                    ok = builder.ins().band(ok, fits);
                }
                (v, ok)
            }
        };
        Ok(Some((v, ok, r)))
    }

    /// Does a 64-bit register value fit an integer kind of `bits` bits
    /// (an i8 flag)?
    fn fits_kind(builder: &mut FunctionBuilder, v: Value, bits: u32, signed: bool) -> Value {
        let narrow = match bits {
            8 => types::I8,
            16 => types::I16,
            _ => types::I32,
        };
        let t = builder.ins().ireduce(narrow, v);
        let back = if signed { builder.ins().sextend(types::I64, t) } else { builder.ins().uextend(types::I64, t) };
        builder.ins().icmp(IntCC::Equal, back, v)
    }

    /// The Option aggregate of a checked operation: the word the
    /// result's bits, the tag `Some` where the flag is set.
    fn checked_agg(&mut self, builder: &mut FunctionBuilder, id: u32, v: Value, ok: Value, r: Repr) -> Result<Value, String> {
        let l = self.layout(id);
        if l.words != 1 || l.nullable {
            return Err("Cranelift backend: an Option of an integer is one word".to_string());
        }
        let some = l.tag_of("Some").ok_or("an Option without Some")?;
        let none = l.tag_of("None").ok_or("an Option without None")?;
        let slot = self.agg_slot(builder, id);
        let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
        self.agg_zero(builder, id, addr);
        let bits = Self::raw_bits(builder, TV { v, repr: r });
        self.agg_set_word(builder, id, addr, 0, bits);
        let s = builder.ins().iconst(types::I64, some);
        let n = builder.ins().iconst(types::I64, none);
        let tag = builder.ins().select(ok, s, n);
        self.agg_set_tag(builder, id, addr, tag);
        Ok(addr)
    }

    /// `a << n` / `a >> n` on an integer kind (src/num.rs, shift): the
    /// bits shifted out dropped, a right shift arithmetic on a signed
    /// kind and logical on an unsigned one; a count outside the kind's
    /// width panics (the runtime's `int` shift's message).
    fn fix_shift(&mut self, builder: &mut FunctionBuilder, left: bool, k: crate::num::Num, a: Value, n: Value) -> Result<Value, String> {
        use crate::num::Num;
        let (bad_b, ok_b) = (builder.create_block(), builder.create_block());
        let ok = builder.ins().icmp_imm(IntCC::UnsignedLessThan, n, k.bits() as i64);
        builder.ins().brif(ok, ok_b, &[], bad_b, &[]);
        builder.switch_to_block(bad_b);
        builder.seal_block(bad_b);
        let wide = builder.ins().iconst(types::I64, 64);
        self.call_rt1(builder, self.rt.shl_int, &[a, wide])?;
        builder.ins().jump(ok_b, &[]);
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        if !left {
            return Ok(if k.is_signed() { builder.ins().sshr(a, n) } else { builder.ins().ushr(a, n) });
        }
        let r = builder.ins().ishl(a, n);
        if k == Num::U64 {
            return Ok(r);
        }
        let narrow = match k {
            Num::I8 | Num::U8 => types::I8,
            Num::I16 | Num::U16 => types::I16,
            _ => types::I32,
        };
        let t = builder.ins().ireduce(narrow, r);
        Ok(if k.is_signed() { builder.ins().sextend(types::I64, t) } else { builder.ins().uextend(types::I64, t) })
    }

    /// A lowered value as a raw representation: a box is unboxed (and
    /// released when the statement owns it), a raw value converted.
    fn tv_to_raw(&mut self, builder: &mut FunctionBuilder, tv: TV, owned: bool, to: Repr) -> Result<Value, String> {
        if tv.repr == Repr::Boxed {
            let raw = self.unbox(builder, tv.v, to)?;
            if owned {
                self.release(builder, tv.v)?;
            }
            return Ok(raw);
        }
        self.convert_raw(builder, tv.v, tv.repr, to)
    }

    /// A lowered value as a box: (the box, whether the statement must
    /// release it after use) — a boxed temporary it owns, a fresh box
    /// around a raw value, a borrow it leaves alone.
    fn tv_to_boxed(&mut self, builder: &mut FunctionBuilder, tv: TV, owned: bool) -> Result<(Value, bool), String> {
        if tv.repr == Repr::Boxed {
            return Ok((tv.v, owned));
        }
        let b = self.box_raw(builder, tv)?;
        Ok((b, true))
    }

    /// Lower an expression to a raw representation.
    fn lower_as(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, to: Repr, vars: &Vars) -> Result<Value, String> {
        if to == Repr::Ptr {
            if let Some(p) = self.borrowed_ptr_field(builder, e, vars)? {
                return Ok(p);
            }
        }
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        self.tv_to_raw(builder, tv, owned, to)
    }

    /// Lower a condition to a raw bool (i8).
    fn lower_bool(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<Value, String> {
        self.lower_as(builder, e, Repr::Bool, vars)
    }

    /// Lower an expression to a box the consumer borrows: (the box,
    /// whether to release it after use). A temporary whose type can run
    /// a `drop` is in the panic frame until then.
    fn lower_boxed(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<(Value, bool), String> {
        let (v, rel) = self.lower_boxed_plain(builder, e, vars)?;
        if rel {
            self.cover(builder, v, e)?;
        }
        Ok((v, rel))
    }

    /// `lower_boxed` for a consumer that keeps the temporary itself.
    fn lower_boxed_plain(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<(Value, bool), String> {
        if let Some(b) = self.borrowed_box_field(builder, e, vars)? {
            return Ok((b, false));
        }
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        self.tv_to_boxed(builder, tv, owned)
    }

    /// Lower an expression to a boxed reference the caller owns (for
    /// constructors and bindings that take it): a temporary as is, a
    /// borrow retained, a raw value boxed.
    fn lower_owned_boxed(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<Value, String> {
        let tv = self.lower_expr(builder, e, vars)?;
        self.tv_to_owned_boxed(builder, e, tv, vars)
    }

    fn tv_to_owned_boxed(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, tv: TV, vars: &Vars) -> Result<Value, String> {
        if tv.repr == Repr::Boxed {
            if self.is_borrowed(e, vars) {
                return self.retain(builder, tv.v);
            }
            return Ok(tv.v);
        }
        self.box_raw(builder, tv)
    }

    /// Store a lowered value into a variable, converting to the slot's
    /// representation. A boxed slot takes an owned reference (a borrow
    /// is retained) and releases what it held; a raw slot is simply
    /// overwritten (an owned box the value came in is released). A
    /// global is retained by the runtime table (an owned temporary is
    /// released after the store).
    fn store_tv(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        e: Option<&crate::mir::MirExpr>,
        tv: TV,
        vars: &mut Vars,
    ) -> Result<(), String> {
        let owned = match e {
            Some(e) => self.owns(e, tv, vars),
            None => tv.repr == Repr::Boxed,
        };
        let slot_repr = self.var_repr(name, vars);
        match slot_repr {
            Some(Repr::Boxed) => {
                let v = if tv.repr == Repr::Boxed {
                    if owned { tv.v } else { self.retain(builder, tv.v)? }
                } else {
                    self.box_raw(builder, tv)?
                };
                if !vars.contains_key(name) && !self.indirect.contains_key(name) && self.global_repr.get(name) == Some(&Repr::Boxed) {
                    // the global takes the reference and releases its old one
                    return self.store_var(builder, name, v, vars);
                }
                let old = self.load_var(builder, name, vars)?;
                self.store_var(builder, name, v, vars)?;
                self.release(builder, old.v)
            }
            Some(repr) => {
                let v = self.tv_to_raw(builder, tv, owned, repr)?;
                self.store_var(builder, name, v, vars)
            }
            None => {
                // a global: boxed in the runtime table
                let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                self.store_var(builder, name, b, vars)?;
                if rel {
                    self.release(builder, b)?;
                }
                Ok(())
            }
        }
    }

    /// A variable's slot representation (None: a global).
    fn var_repr(&self, name: &str, vars: &Vars) -> Option<Repr> {
        // a local shadows an indirect parameter of its name
        if let Some(vs) = vars.get(name) {
            return Some(vs.repr);
        }
        if let Some((_, r)) = self.indirect.get(name) {
            return Some(*r);
        }
        self.global_repr.get(name).copied()
    }

    /// A fresh slot for a representation.
    fn new_var_slot(builder: &mut FunctionBuilder, repr: Repr) -> VarSlot {
        let var = repr.is_raw().then(|| {
            let ty = repr.lir_type();
            let var = builder.declare_var(ty);
            let zero = if ty == types::F64 { builder.ins().f64const(0.0) } else { builder.ins().iconst(ty, 0) };
            builder.def_var(var, zero);
            var
        });
        VarSlot { slot: new_slot(builder), repr, var }
    }

    /// A local held in a variable whatever its representation (a
    /// borrowed parameter: no drop needs its slot).
    fn new_var_reg(builder: &mut FunctionBuilder, repr: Repr) -> VarSlot {
        let var = builder.declare_var(repr.lir_type());
        let zero = if repr.lir_type() == types::F64 { builder.ins().f64const(0.0) } else { builder.ins().iconst(repr.lir_type(), 0) };
        builder.def_var(var, zero);
        VarSlot { slot: new_slot(builder), repr, var: Some(var) }
    }

    /// A local's value (its variable, or its slot).
    fn slot_load(&self, builder: &mut FunctionBuilder, vs: VarSlot) -> Value {
        match vs.var {
            Some(var) => builder.use_var(var),
            None => builder.ins().stack_load(self.pointer_type, vs.repr.lir_type(), vs.slot, 0),
        }
    }

    /// Set a local (its variable, or its slot).
    fn slot_store(&self, builder: &mut FunctionBuilder, vs: VarSlot, v: Value) {
        match vs.var {
            Some(var) => builder.def_var(var, v),
            None => {
                builder.ins().stack_store(self.pointer_type, v, vs.slot, 0);
            }
        }
    }

    // ----- enums by layout (typed MIR: codegen/layout.rs) -----

    fn layout(&self, id: u32) -> crate::codegen::layout::Layout {
        self.layouts.borrow().get(id).clone()
    }

    /// A fresh aggregate of a layout.
    fn agg_slot(&self, builder: &mut FunctionBuilder, id: u32) -> StackSlot {
        let bytes = self.layout(id).bytes();
        builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, bytes.max(8), 3))
    }

    /// The tag of an aggregate (an i64; a nullable one's: 1 when its word
    /// is not NULL).
    fn agg_tag(&self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Value {
        // a class's one variant
        if self.layout(id).class {
            return builder.ins().iconst(types::I64, 0);
        }
        if self.layout(id).nullable {
            let w = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
            let c = builder.ins().icmp_imm(IntCC::NotEqual, w, 0);
            return builder.ins().uextend(types::I64, c);
        }
        builder.ins().load(types::I64, MemFlagsData::new(), addr, 0)
    }

    fn agg_set_tag(&self, builder: &mut FunctionBuilder, id: u32, addr: Value, tag: Value) {
        if self.layout(id).tagged() {
            builder.ins().store(MemFlagsData::new(), tag, addr, 0);
        }
    }

    fn agg_word(&self, builder: &mut FunctionBuilder, id: u32, addr: Value, i: usize) -> Value {
        let off = self.layout(id).word_offset(i);
        builder.ins().load(types::I64, MemFlagsData::new(), addr, off)
    }

    fn agg_set_word(&self, builder: &mut FunctionBuilder, id: u32, addr: Value, i: usize, w: Value) {
        let off = self.layout(id).word_offset(i);
        builder.ins().store(MemFlagsData::new(), w, addr, off);
    }

    /// Zero an aggregate (a moved-out value: it releases nothing).
    fn agg_zero(&self, builder: &mut FunctionBuilder, id: u32, addr: Value) {
        let zero = builder.ins().iconst(types::I64, 0);
        // a simd's: its tag word, then its lanes' words as one vector
        if let Some(s) = self.agg_simd_shape(id) {
            builder.ins().store(MemFlagsData::new(), zero, addr, 0);
            let words = Self::simd_words(&s);
            let z = builder.ins().splat(words, zero);
            builder.ins().store(MemFlagsData::new(), z, addr, 8);
            return;
        }
        for off in (0..self.layout(id).bytes() as i32).step_by(8) {
            builder.ins().store(MemFlagsData::new(), zero, addr, off);
        }
    }

    fn agg_copy(&self, builder: &mut FunctionBuilder, id: u32, from: Value, to: Value) {
        // a simd's: its tag word, then its lanes' words as one vector
        if let Some(s) = self.agg_simd_shape(id) {
            let w = builder.ins().load(types::I64, MemFlagsData::new(), from, 0);
            builder.ins().store(MemFlagsData::new(), w, to, 0);
            let v = builder.ins().vec_load(Self::simd_words(&s), from, 8);
            builder.ins().store(MemFlagsData::new(), v, to, 8);
            return;
        }
        for off in (0..self.layout(id).bytes() as i32).step_by(8) {
            let w = builder.ins().load(types::I64, MemFlagsData::new(), from, off);
            builder.ins().store(MemFlagsData::new(), w, to, off);
        }
    }

    /// The payload words of a simd aggregate as one vector of 64-bit lanes
    /// (its lanes rounded up to whole words).
    fn simd_words(s: &ClifShape) -> crate::lir::Ty {
        let bytes = (s.lane.bits() as i64 / 8) * s.n;
        crate::lir::Ty::Vec(crate::lir::Lane::I64, ((bytes + 7) / 8) as u8)
    }

    /// The box words of the current variant, each NULL where the variant
    /// holds no box there (a NULL release or retain is a no-op).
    fn agg_box_words(&self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Vec<(usize, Value)> {
        let l = self.layout(id);
        if l.nullable {
            return vec![(0, self.agg_word(builder, id, addr, 0))];
        }
        // a class by value holds scalars only
        if l.class {
            return Vec::new();
        }
        let tag = self.agg_tag(builder, id, addr);
        let mut out = Vec::new();
        for i in 0..l.words {
            let tags = l.box_tags(i);
            if tags.is_empty() {
                continue;
            }
            let w = self.agg_word(builder, id, addr, i);
            let mut c = builder.ins().icmp_imm(IntCC::Equal, tag, tags[0]);
            for &t in &tags[1..] {
                let ct = builder.ins().icmp_imm(IntCC::Equal, tag, t);
                c = builder.ins().bor(c, ct);
            }
            let zero = builder.ins().iconst(types::I64, 0);
            out.push((i, builder.ins().select(c, w, zero)));
        }
        out
    }

    fn agg_release(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Result<(), String> {
        for (_, w) in self.agg_box_words(builder, id, addr) {
            self.release(builder, w)?;
        }
        Ok(())
    }

    fn agg_retain(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Result<(), String> {
        for (_, w) in self.agg_box_words(builder, id, addr) {
            self.retain(builder, w)?;
        }
        Ok(())
    }

    /// Field `i` of the current variant out of an aggregate, which is
    /// done with: an owned aggregate's reference moves out (its other box
    /// words released), a borrowed one's is retained.
    fn agg_take_field(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value, i: usize, r: Repr, owned: bool) -> Result<TV, String> {
        if !owned {
            return self.agg_field(builder, id, addr, i, r);
        }
        let w = self.agg_word(builder, id, addr, i);
        for (j, b) in self.agg_box_words(builder, id, addr) {
            if j != i || r != Repr::Boxed {
                self.release(builder, b)?;
            }
        }
        if r == Repr::Boxed {
            return Ok(Self::boxed(w));
        }
        Ok(TV { v: Self::bits_to_raw(builder, w, r), repr: r })
    }

    /// Field `i` of the current variant, whose word holds `r`: a raw
    /// scalar, or a box the statement owns (retained).
    fn agg_field(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value, i: usize, r: Repr) -> Result<TV, String> {
        let w = self.agg_word(builder, id, addr, i);
        if r == Repr::Boxed {
            return Ok(Self::boxed(self.retain(builder, w)?));
        }
        Ok(TV { v: Self::bits_to_raw(builder, w, r), repr: r })
    }

    /// The boxed enum of an aggregate (a new reference; the aggregate is
    /// borrowed): a dynamic edge.
    fn agg_to_box(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Result<Value, String> {
        let l = self.layout(id);
        if l.class {
            // the class's box (as its constructor makes it), the words
            // into its raw field slots
            let name = l.enum_name.clone();
            let fields = self.classes.get(&name).cloned().ok_or_else(|| format!("Cranelift backend: no class `{}`", name))?;
            let class_addr = self.str_addr(builder, &name)?;
            let names_addr = self.str_addr(builder, &fields.join(","))?;
            let n = builder.ins().iconst(types::I64, fields.len() as i64);
            let kinds = self.class_kinds.get(&name).cloned().unwrap_or_default();
            let kinds_addr = self.str_addr(builder, &kinds)?;
            let obj = self.call_rt1(builder, self.rt.class_new, &[class_addr, names_addr, n, kinds_addr])?;
            let values = self.field_slot_addr(builder, obj, 0);
            self.agg_copy(builder, id, addr, values);
            return Ok(obj);
        }
        if let Some(s) = self.agg_simd_shape(id) {
            let v = Self::agg_vec_load(builder, addr, &s);
            return self.box_vec(builder, v, &s);
        }
        if l.is_tuple() && self.funcs.contains_key("__tuple_alloc") {
            // the library's tuple box, each field's box stored in its slot
            let fields = l.variants[0].1.clone();
            let n = builder.ins().iconst(types::I64, fields.len() as i64);
            let b = self.call_library(builder, "__tuple_alloc", &[TV { v: n, repr: Repr::Int }])?.v;
            let items = self.tuple_items(builder, b);
            for (j, &r) in fields.iter().enumerate() {
                let w = self.agg_word(builder, id, addr, j);
                let fb = if r == Repr::Boxed {
                    self.retain(builder, w)?
                } else {
                    let raw = Self::bits_to_raw(builder, w, r);
                    self.box_raw(builder, TV { v: raw, repr: r })?
                };
                builder.ins().store(MemFlagsData::new(), fb, items, 8 * j as i32);
            }
            return Ok(b);
        }
        if l.is_tuple() {
            // a tuple box of the fields, boxed
            let fields = l.variants[0].1.clone();
            let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8 * fields.len() as u32, 3));
            for (j, &r) in fields.iter().enumerate() {
                let w = self.agg_word(builder, id, addr, j);
                let raw = Self::bits_to_raw(builder, w, r);
                let b = self.box_raw(builder, TV { v: raw, repr: r })?;
                builder.ins().stack_store(self.pointer_type, b, slot, 8 * j as i32);
            }
            let arr = builder.ins().stack_addr(self.pointer_type, slot, 0);
            let n = builder.ins().iconst(types::I64, fields.len() as i64);
            return self.call_rt1(builder, self.rt.tuple_new, &[arr, n]);
        }
        let tag = self.agg_tag(builder, id, addr);
        let en = self.str_addr(builder, &l.enum_name)?;
        let end_b = builder.create_block();
        builder.append_block_param(end_b, self.pointer_type);
        let n = l.variants.len();
        for (t, (vname, fields)) in l.variants.iter().enumerate() {
            let next_b = if t + 1 < n {
                let (this_b, next_b) = (builder.create_block(), builder.create_block());
                let c = builder.ins().icmp_imm(IntCC::Equal, tag, t as i64);
                builder.ins().brif(c, this_b, &[], next_b, &[]);
                builder.switch_to_block(this_b);
                builder.seal_block(this_b);
                Some(next_b)
            } else {
                None
            };
            let arr = if fields.is_empty() {
                builder.ins().iconst(self.pointer_type, 0)
            } else {
                let slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8 * fields.len() as u32, 3));
                for (j, &r) in fields.iter().enumerate() {
                    let w = self.agg_word(builder, id, addr, j);
                    let b = if r == Repr::Boxed {
                        self.retain(builder, w)?
                    } else {
                        let raw = Self::bits_to_raw(builder, w, r);
                        self.box_raw(builder, TV { v: raw, repr: r })?
                    };
                    builder.ins().stack_store(self.pointer_type, b, slot, 8 * j as i32);
                }
                builder.ins().stack_addr(self.pointer_type, slot, 0)
            };
            let vn = self.str_addr(builder, vname)?;
            let count = builder.ins().iconst(types::I64, fields.len() as i64);
            let v = self.call_rt1(builder, self.rt.enum_new, &[en, vn, arr, count])?;
            builder.ins().jump(end_b, &[BlockArg::Value(v)]);
            if let Some(next_b) = next_b {
                builder.switch_to_block(next_b);
                builder.seal_block(next_b);
            }
        }
        builder.switch_to_block(end_b);
        builder.seal_block(end_b);
        Ok(builder.block_params(end_b)[0])
    }

    /// A tuple box's slots (its ListData's items).
    fn tuple_items(&mut self, builder: &mut FunctionBuilder, b: Value) -> Value {
        let d = builder.ins().load(types::I64, MemFlagsData::new(), b, 16);
        builder.ins().load(types::I64, MemFlagsData::new(), d, 0)
    }

    /// Field `j` of a tuple box (borrowed): a box field's box retained
    /// (its slot holds one), a scalar read by the library at its type (a
    /// packed tuple stores it raw), else the runtime's read.
    fn tuple_box_field(&mut self, builder: &mut FunctionBuilder, b: Value, j: usize, r: Repr) -> Result<Value, String> {
        if r == Repr::Boxed {
            let items = self.tuple_items(builder, b);
            let w = builder.ins().load(types::I64, MemFlagsData::new(), items, 8 * j as i32);
            return self.retain(builder, w);
        }
        let i = builder.ins().iconst(types::I64, j as i64);
        if let Some(t) = crate::codegen::scalar_type_of(r) {
            let name = crate::mir::instance_name("__tuple_field", &[t]);
            if self.funcs.contains_key(&name) {
                let tv = self.call_library(builder, &name, &[TV { v: b, repr: Repr::Int }, TV { v: i, repr: Repr::Int }])?;
                return Ok(tv.v);
            }
        }
        let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(r));
        let bits = self.call_rt1(builder, self.rt.iter_get_raw, &[b, i, tag])?;
        Ok(Self::bits_to_raw(builder, bits, r))
    }

    /// The aggregate of a boxed enum (owned; the box is borrowed): taken
    /// apart once where a layout is expected.
    fn box_to_agg(&mut self, builder: &mut FunctionBuilder, id: u32, b: Value) -> Result<Value, String> {
        let l = self.layout(id);
        let slot = self.agg_slot(builder, id);
        let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
        if l.class {
            // a class's box: its field slots are the words
            let values = self.field_slot_addr(builder, b, 0);
            self.agg_copy(builder, id, values, addr);
            return Ok(addr);
        }
        self.agg_zero(builder, id, addr);
        if let Some(s) = self.agg_simd_shape(id) {
            let v = self.box_lanes(builder, b, &s)?;
            Self::agg_vec_store(builder, addr, v, &s);
            return Ok(addr);
        }
        if l.is_tuple() {
            // a tuple box's fields, each at its representation
            for (j, &r) in l.variants[0].1.clone().iter().enumerate() {
                let w = self.tuple_box_field(builder, b, j, r)?;
                let w = if r.is_raw() { Self::raw_bits(builder, TV { v: w, repr: r }) } else { w };
                self.agg_set_word(builder, id, addr, j, w);
            }
            return Ok(addr);
        }
        let end_b = builder.create_block();
        // an Option's or a Result's box: its variant id (core.c, the
        // fixed VID_*) and payload slots read directly
        let fixed = matches!(l.enum_name.as_str(), "Option" | "Result");
        let (vid, slots) = if fixed {
            let ed = builder.ins().load(types::I64, MemFlagsData::new(), b, 16);
            (Some(builder.ins().load(types::I64, MemFlagsData::new(), ed, 32)), Some(builder.ins().load(types::I64, MemFlagsData::new(), ed, 16)))
        } else {
            (None, None)
        };
        for (t, (vname, fields)) in l.variants.iter().enumerate() {
            let t8 = match vid {
                Some(vid) => builder.ins().icmp_imm(IntCC::Equal, vid, fixed_vid(vname)),
                None => {
                    let vn = self.str_addr(builder, vname)?;
                    self.call_rt1(builder, self.rt.enum_is_variant, &[b, vn])?
                }
            };
            let (this_b, next_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(t8, this_b, &[], next_b, &[]);
            builder.switch_to_block(this_b);
            builder.seal_block(this_b);
            let tag = builder.ins().iconst(types::I64, t as i64);
            self.agg_set_tag(builder, id, addr, tag);
            for (j, &r) in fields.iter().enumerate() {
                // the payload: borrowed from the box's slots (retained for
                // a box word), or the runtime's new reference
                let (p, fresh) = match slots {
                    Some(s) => (builder.ins().load(types::I64, MemFlagsData::new(), s, (8 * j) as i32), false),
                    None => {
                        let i = builder.ins().iconst(types::I64, j as i64);
                        (self.call_rt1(builder, self.rt.enum_payload, &[b, i])?, true)
                    }
                };
                let w = if r == Repr::Boxed {
                    if fresh { p } else { self.retain(builder, p)? }
                } else {
                    let raw = self.unbox(builder, p, r)?;
                    if fresh {
                        self.release(builder, p)?;
                    }
                    Self::raw_bits(builder, TV { v: raw, repr: r })
                };
                self.agg_set_word(builder, id, addr, j, w);
            }
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(next_b);
            builder.seal_block(next_b);
        }
        builder.ins().jump(end_b, &[]);
        builder.switch_to_block(end_b);
        builder.seal_block(end_b);
        Ok(addr)
    }

    /// A direct call in a callee's typed ABI: `pre` (a method's receiver)
    /// then the arguments, each in its parameter's representation (an
    /// enum's aggregate by address, released after the call when it was
    /// a temporary). An enum result comes back in an aggregate the call
    /// site owns: the result is its address.
    /// A call of a compiled method: the receiver at its ABI's
    /// representation (an enum's aggregate, else its box), then the
    /// arguments.
    fn call_method_typed(
        &mut self,
        builder: &mut FunctionBuilder,
        fid: FuncId,
        abi: &(Vec<Repr>, Repr),
        recv: &crate::mir::MirExpr,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Value, String> {
        // (an `own self` receiver is handed over, as an `own` argument is)
        let own_self = self.own_params.get(&fid.as_u32()).is_some_and(|o| o.first() == Some(&true));
        if own_self || matches!(abi.0.first(), Some(Repr::Enum(_) | Repr::Addr(_))) {
            let mut all = vec![recv.clone()];
            all.extend(args.iter().cloned());
            return self.call_typed(builder, fid, abi, &[], &all, vars);
        }
        let (r, rrel) = self.lower_boxed(builder, recv, vars)?;
        // the receiver is read before the arguments run: a borrowed box
        // is held for the call when an argument calls something, which
        // may give the receiver's place a new value (`i.put(i.reset())`,
        // `self.inner.put(self.grow())`) — the call then goes to the
        // object read, as in the interpreter
        let hold = !rrel && !self.frozen_root(recv) && args.iter().any(|a| !Self::calls_nothing(a)) && !self.unreachable_local(recv, args, vars);
        let r = if hold { self.hold(builder, r, recv)? } else { r };
        let result = self.call_typed(builder, fid, abi, &[r], args, vars)?;
        if rrel || hold {
            self.release(builder, r)?;
        }
        Ok(result)
    }

    /// Is `e` a place reached from a frozen parameter (the parameter, its
    /// fields, their elements)? Nothing can give it a new value during a
    /// call, so a box read there is not held.
    fn frozen_root(&self, e: &crate::mir::MirExpr) -> bool {
        match &e.kind {
            MirExprKind::Name(n) => self.frozen_params.contains(n),
            MirExprKind::Attr { value, .. } | MirExprKind::Index { value, .. } => self.frozen_root(value),
            _ => false,
        }
    }

    /// Is `e` a place reached from a local variable of the function (the
    /// variable, its fields, their elements) that none of `args` can give
    /// a new value? A local changes only through code that names it, or
    /// through a closure that captured it: so when no argument names the
    /// variable, calls a function value, a lambda or a closure, spawns or
    /// awaits, the calls they make (module functions, methods of other
    /// values) cannot reach it, and a box read there is not held. Not a
    /// global, an indirect variable (a `var` parameter, a capture) nor the
    /// module's top level, whose names other functions reach.
    fn unreachable_local(&self, e: &crate::mir::MirExpr, args: &[crate::mir::MirExpr], vars: &Vars) -> bool {
        let mut root = e;
        loop {
            match &root.kind {
                MirExprKind::Attr { value, .. } | MirExprKind::Index { value, .. } => root = value,
                _ => break,
            }
        }
        let name = match &root.kind {
            MirExprKind::Name(n) => n,
            _ => return false,
        };
        if self.in_top || !vars.contains_key(name) || self.indirect.contains_key(name) {
            return false;
        }
        let mut reach = false;
        for a in args {
            a.walk(&mut |x| match &x.kind {
                MirExprKind::Name(n) | MirExprKind::Move { name: n } if n == name => reach = true,
                MirExprKind::Call { func, .. } => {
                    if let MirExprKind::Name(f) = &func.kind {
                        if vars.contains_key(f) || self.indirect.contains_key(f) {
                            reach = true;
                        }
                    }
                }
                MirExprKind::Lambda { .. } | MirExprKind::ClosureNew { .. } | MirExprKind::Spawn { .. } | MirExprKind::Await { .. } => reach = true,
                _ => {}
            });
        }
        !reach
    }

    /// Does evaluating `e` call nothing (names, literals, fields,
    /// elements, operators on them)?
    fn calls_nothing(e: &crate::mir::MirExpr) -> bool {
        match &e.kind {
            MirExprKind::Int(_)
            | MirExprKind::Float(_)
            | MirExprKind::NumLit(..)
            | MirExprKind::Str(_)
            | MirExprKind::Char(_)
            | MirExprKind::Bool(_)
            | MirExprKind::None
            | MirExprKind::Name(_)
            | MirExprKind::Move { .. } => true,
            MirExprKind::Attr { value, .. } | MirExprKind::UnaryOp { e: value, .. } | MirExprKind::Not(value) => Self::calls_nothing(value),
            MirExprKind::Index { value, index } => Self::calls_nothing(value) && Self::calls_nothing(index),
            MirExprKind::BinOp { l, r, .. } => Self::calls_nothing(l) && Self::calls_nothing(r),
            MirExprKind::Compare { operands: xs, .. } | MirExprKind::BoolOp { values: xs, .. } => xs.iter().all(Self::calls_nothing),
            // a typed list's element read, `get` and length: the runtime's
            // readers, which give no place a new value
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() => {
                matches!(&func.kind, MirExprKind::Name(g)
                    if g.starts_with("__list_get__") || g.starts_with("__list_get_opt__") || g.starts_with("__list_len__"))
                    && args.iter().all(Self::calls_nothing)
            }
            _ => false,
        }
    }

    fn call_typed(
        &mut self,
        builder: &mut FunctionBuilder,
        fid: FuncId,
        abi: &(Vec<Repr>, Repr),
        pre: &[Value],
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Value, String> {
        let mut argv = pre.to_vec();
        let mut temps = Vec::new();
        let mut own_temps = Vec::new();
        let mut aggs = Vec::new();
        let var_params = self.var_params.get(&fid.as_u32()).cloned().unwrap_or_default();
        let own_params = self.own_params.get(&fid.as_u32()).cloned().unwrap_or_default();
        let mut write_backs = Vec::new();
        for (i, a) in args.iter().enumerate() {
            match abi.0.get(pre.len() + i).copied().unwrap_or(Repr::Boxed) {
                // a `var` parameter of the runtime library (a class is a box
                // there) given a local class held by value: a box of its
                // words the callee writes, stored back after the call
                Repr::Boxed
                    if var_params.get(pre.len() + i).copied().unwrap_or(false)
                        && matches!(&a.kind, MirExprKind::Name(n) if matches!(self.var_repr(n, vars), Some(Repr::Enum(id)) if self.layout(id).class)) =>
                {
                    let wb = self.write_back_arg(builder, a, Repr::Boxed, vars)?;
                    argv.push(builder.ins().stack_load(self.pointer_type, types::I64, wb.slot, 0));
                    write_backs.push(wb);
                }
                Repr::Boxed => {
                    let own = own_params.get(pre.len() + i).copied().unwrap_or(false);
                    let (v, rel) = if own { self.lower_boxed_plain(builder, a, vars)? } else { self.lower_boxed(builder, a, vars)? };
                    // an `own` parameter takes the caller's reference: hand
                    // it over (guarded, so an error path releases it; the
                    // callee drops it at its body's end, not after the call)
                    if own {
                        let v = if rel { v } else { self.retain(builder, v)? };
                        if !self.cover_taken(builder, v, a, &args[i + 1..])? {
                            self.pending_temps.push(v);
                        }
                        own_temps.push(v);
                        argv.push(v);
                    } else if rel {
                        self.push_temp(builder, &mut temps, v, a)?;
                        argv.push(v);
                    } else if !self.frozen_root(a) && args[i + 1..].iter().any(|b| !Self::calls_nothing(b)) && !self.unreachable_local(a, &args[i + 1..], vars) {
                        // a borrowed box read before a later argument
                        // calls something (which may give its place a new
                        // value: `xs.append(swap(xs))`) is held for the call
                        let v = self.hold(builder, v, a)?;
                        self.push_temp(builder, &mut temps, v, a)?;
                        argv.push(v);
                    } else {
                        argv.push(v);
                    }
                }
                // a class by value: its words in place (a `var` parameter
                // writes them)
                Repr::Enum(id) if self.layout(id).class => {
                    let (addr, rel) = self.class_place(builder, a, id, vars)?;
                    for v in rel {
                        self.push_temp(builder, &mut temps, v, a)?;
                    }
                    argv.push(addr);
                }
                // a `var` enum parameter of a place held in a box (a field,
                // an element): an aggregate the callee writes, stored back
                // a place's address (a `var` parameter the callee may give a
                // new value)
                r @ Repr::Addr(_) => {
                    let (addr, wb) = self.addr_arg(builder, a, r.pointee().unwrap(), vars)?;
                    argv.push(addr);
                    write_backs.push(wb);
                }
                Repr::Enum(id)
                    if var_params.get(pre.len() + i).copied().unwrap_or(false)
                        && (Self::boxed_place(a) || matches!(&a.kind, MirExprKind::Name(n) if self.var_repr(n, vars) != Some(Repr::Enum(id)))) =>
                {
                    let wb = self.write_back_arg(builder, a, Repr::Enum(id), vars)?;
                    argv.push(builder.ins().stack_addr(self.pointer_type, wb.slot, 0));
                    write_backs.push(wb);
                }
                Repr::Enum(id) => {
                    let (addr, owned) = self.lower_agg(builder, a, id, vars)?;
                    if owned {
                        let words = self.cover_agg(builder, id, addr, a)?;
                        aggs.push((id, addr, words));
                    }
                    argv.push(addr);
                }
                want => argv.push(self.lower_as(builder, a, want, vars)?),
            }
        }
        if let Repr::Enum(id) = abi.1 {
            let slot = self.agg_slot(builder, id);
            argv.push(builder.ins().stack_addr(self.pointer_type, slot, 0));
        }
        // the callee drops what it owns, on a panic too
        self.disarm_all(builder, &own_temps);
        let func_ref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(func_ref, &argv);
        let result = builder.inst_results(call).first().copied().ok_or_else(|| "call returned nothing".to_string())?;
        for wb in write_backs {
            self.finish_write_back(builder, wb, vars)?;
        }
        self.release_all(builder, &temps)?;
        for (id, addr, words) in aggs {
            self.uncover_all(builder, &words);
            self.agg_release(builder, id, addr)?;
        }
        Ok(result)
    }

    /// Is this argument a place held in a box: a field, a list's element
    /// or a dict's (the runtime library's getters), a pointer's element?
    fn boxed_place(a: &crate::mir::MirExpr) -> bool {
        match &a.kind {
            MirExprKind::Attr { .. } => true,
            MirExprKind::Index { value, .. } => crate::codegen::ptr_elem_of(value).is_some(),
            _ => Self::elem_getter(a).is_some(),
        }
    }

    /// A list's or a dict's element read (the runtime library's getter):
    /// the setter of the same instance and the getter's arguments, the
    /// container and the index or the key.
    fn elem_getter(a: &crate::mir::MirExpr) -> Option<(String, &[crate::mir::MirExpr])> {
        let MirExprKind::Call { func, args, .. } = &a.kind else { return None };
        let MirExprKind::Name(g) = &func.kind else { return None };
        if args.len() != 2 {
            return None;
        }
        if g.starts_with("__list_get__") {
            Some((g.replacen("__list_get__", "__list_set__", 1), args))
        } else if g.starts_with("__dict_fetch__") {
            Some((g.replacen("__dict_fetch__", "__dict_put__", 1), args))
        } else {
            None
        }
    }

    /// The key type of a dict's element read (`elem_getter`'s).
    fn dict_elem_key(a: &crate::mir::MirExpr) -> Option<&crate::check::Type> {
        match &a.kind {
            MirExprKind::Call { func, args, .. } if args.len() == 2 && matches!(&func.kind, MirExprKind::Name(g) if g.starts_with("__dict_fetch__")) => {
                match args[0].ty.as_ref().map(crate::codegen::strip_qual) {
                    Some(crate::check::Type::Dict(k, _)) => Some(k),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Where a new value of a place held in a box (`stable_place`'s) goes;
    /// None when the expression is no such place.
    fn held_target(&self, a: &crate::mir::MirExpr) -> Option<WriteTarget> {
        match &a.kind {
            MirExprKind::Attr { .. } => Some(WriteTarget::Place(a.clone())),
            MirExprKind::Index { value, .. } if crate::codegen::ptr_elem_of(value).is_some() => Some(WriteTarget::Elem(a.clone())),
            MirExprKind::Index { .. } => Some(WriteTarget::Place(a.clone())),
            _ => {
                let (set, args) = Self::elem_getter(a)?;
                self.funcs.contains_key(&set).then(|| WriteTarget::Call(set, args.to_vec()))
            }
        }
    }

    /// A place read and then written, its parts evaluated once: a list's
    /// element's list and index, a dict's element's dict and key (held for
    /// the call, which may give their places new values), a pointer's
    /// element's pointer and index,
    /// the object of a field no name path reaches, each held by a
    /// temporary (`extra`, bound for both uses) the place then names; any
    /// other expression as it is.
    fn stable_place(
        &mut self,
        builder: &mut FunctionBuilder,
        a: &crate::mir::MirExpr,
        vars: &Vars,
        extra: &mut Vec<(String, VarSlot)>,
        release: &mut Vec<Value>,
    ) -> Result<crate::mir::MirExpr, String> {
        fn path(e: &crate::mir::MirExpr) -> bool {
            match &e.kind {
                MirExprKind::Name(_) => true,
                MirExprKind::Attr { value, .. } => path(value),
                _ => false,
            }
        }
        let dict_key = Self::dict_elem_key(a);
        // (the part's value, its representation) of each part to hold
        let part = |e: &crate::mir::MirExpr, r: Repr| (e.clone(), r);
        let parts = match &a.kind {
            MirExprKind::Attr { value, .. } if !path(value) => vec![part(value, Repr::Boxed)],
            MirExprKind::Index { value, index } if crate::codegen::ptr_elem_of(value).is_some() => vec![part(value, Repr::Ptr), part(index, Repr::Int)],
            _ => match Self::elem_getter(a) {
                Some((_, args)) => {
                    // (a key held by layout: its box)
                    let key = match dict_key {
                        Some(k) => crate::codegen::value_repr_of_type(k),
                        None => Repr::Int,
                    };
                    vec![part(&args[0], Repr::Boxed), part(&args[1], if key.is_raw() { key } else { Repr::Boxed })]
                }
                None => return Ok(a.clone()),
            },
        };
        self.wb_counter += 1;
        let mut names = Vec::new();
        for (k, (e, r)) in parts.into_iter().enumerate() {
            let v = if r == Repr::Boxed {
                let (v, rel) = self.lower_boxed(builder, &e, vars)?;
                if dict_key.is_some() {
                    // a local's dict stays its own for the call; any other
                    // dict, and a key, may be replaced during it
                    let local = k == 0 && !self.in_top && matches!(&e.kind, MirExprKind::Name(n) if vars.contains_key(n) && !self.indirect.contains_key(n));
                    let v = if rel || local { v } else { self.retain(builder, v)? };
                    if rel || !local {
                        self.push_temp(builder, release, v, &e)?;
                    }
                    v
                } else {
                    if rel {
                        release.push(v);
                    }
                    v
                }
            } else {
                self.lower_as(builder, &e, r, vars)?
            };
            let vs = Self::new_var_reg(builder, r);
            self.slot_store(builder, vs, v);
            let n = format!("__wbp{}_{}", self.wb_counter, k);
            extra.push((n.clone(), vs));
            let ty = match (k, dict_key) {
                (1, Some(key)) => Some(key.clone()),
                _ if r == Repr::Int => Some(crate::check::Type::Int),
                _ => e.ty.clone(),
            };
            names.push(crate::mir::MirExpr { kind: MirExprKind::Name(n), ty, span: a.span });
        }
        let mut names = names.into_iter();
        let mut next = || Box::new(names.next().expect("a name per part"));
        let kind = match &a.kind {
            MirExprKind::Attr { name, .. } => MirExprKind::Attr { value: next(), name: name.clone() },
            MirExprKind::Index { .. } => MirExprKind::Index { value: next(), index: next() },
            MirExprKind::Call { func, .. } => MirExprKind::Call { func: func.clone(), args: vec![*next(), *next()], keywords: vec![] },
            _ => unreachable!("a place with parts"),
        };
        Ok(crate::mir::MirExpr { kind, ty: a.ty.clone(), span: a.span })
    }

    /// A `var` enum argument from a place held in a box: the place's
    /// value in an aggregate the call writes (its list and index
    /// evaluated once), and how to store it back.
    fn write_back_arg(&mut self, builder: &mut FunctionBuilder, a: &crate::mir::MirExpr, repr: Repr, vars: &Vars) -> Result<WriteBack, String> {
        let mut extra = Vec::new();
        let mut release = Vec::new();
        let read = self.stable_place(builder, a, vars, &mut extra, &mut release)?;
        let target = match &read.kind {
            MirExprKind::Name(_) => WriteTarget::Place(read.clone()),
            _ => match self.held_target(&read) {
                Some(t) => t,
                None if Self::elem_getter(&read).is_some() => {
                    return Err("Cranelift backend: no library setter for a `var` argument's write-back".to_string());
                }
                // a value, not a place: nothing to write back
                // (a guard's value, `__guard_get`, is the box the guard holds:
                // a `var` method changes it in place)
                None => WriteTarget::Nothing,
            },
        };
        self.wb_counter += 1;
        let n = self.wb_counter;
        let mut vars2 = vars.clone();
        vars2.extend(extra.iter().cloned());
        let mut pending = Vec::new();
        let framed;
        let slot = match repr {
            Repr::Enum(id) => {
                let (addr, owned) = self.lower_agg(builder, &read, id, &vars2)?;
                let slot = self.agg_slot(builder, id);
                let dst = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_copy(builder, id, addr, dst);
                if !owned {
                    self.agg_retain(builder, id, dst)?;
                }
                framed = self.cover_slot(slot, repr, a)?;
                if !framed {
                    pending.extend(self.agg_box_words(builder, id, dst).into_iter().map(|(_, w)| w));
                }
                slot
            }
            r => {
                // a box the slot owns, or a scalar
                let v = if r == Repr::Boxed { self.lower_owned_boxed(builder, &read, &vars2)? } else { self.lower_as(builder, &read, r, &vars2)? };
                let slot = new_slot(builder);
                builder.ins().stack_store(self.pointer_type, v, slot, 0);
                framed = self.cover_slot(slot, r, a)?;
                if r == Repr::Boxed && !framed {
                    pending.push(v);
                }
                slot
            }
        };
        let was = match Self::dict_elem_key(a) {
            Some(_) => {
                let (twin, framed) = self.slot_twin(builder, slot, repr, a)?;
                if !framed {
                    // (the same boxes, a second reference)
                    pending.extend_from_within(..);
                }
                Some((twin, framed))
            }
            None => None,
        };
        self.pending_temps.extend(pending.iter().copied());
        Ok(WriteBack { repr, in_place: false, slot, value: format!("__wbv{}", n), ty: a.ty.clone(), extra, target, release, framed, was, pending })
    }

    /// A copy of the slot of a place's value, with references of its own
    /// (what they hold stays, so an equal word after the call is the same
    /// value), and whether it is in the panic frame.
    fn slot_twin(&mut self, builder: &mut FunctionBuilder, slot: StackSlot, repr: Repr, a: &crate::mir::MirExpr) -> Result<(StackSlot, bool), String> {
        let from = builder.ins().stack_addr(self.pointer_type, slot, 0);
        let twin = if let Repr::Enum(id) = repr {
            let twin = self.agg_slot(builder, id);
            let to = builder.ins().stack_addr(self.pointer_type, twin, 0);
            self.agg_copy(builder, id, from, to);
            self.agg_retain(builder, id, to)?;
            twin
        } else {
            let mut v = builder.ins().load(repr.lir_type(), MemFlagsData::new(), from, 0);
            if repr == Repr::Boxed {
                v = self.retain(builder, v)?;
            }
            let twin = new_slot(builder);
            builder.ins().stack_store(self.pointer_type, v, twin, 0);
            twin
        };
        let framed = self.cover_slot(twin, repr, a)?;
        Ok((twin, framed))
    }

    /// Do two slots of a place's value (`slot_twin`) hold different ones:
    /// other bits, other boxes?
    fn slots_differ(&mut self, builder: &mut FunctionBuilder, a: StackSlot, b: StackSlot, repr: Repr) -> Value {
        let a = builder.ins().stack_addr(self.pointer_type, a, 0);
        let b = builder.ins().stack_addr(self.pointer_type, b, 0);
        let Repr::Enum(id) = repr else {
            // (a float by its bits)
            let t = if repr.lir_type() == types::F64 { types::I64 } else { repr.lir_type() };
            let x = builder.ins().load(t, MemFlagsData::new(), a, 0);
            let y = builder.ins().load(t, MemFlagsData::new(), b, 0);
            return builder.ins().icmp(IntCC::NotEqual, x, y);
        };
        // a simd's lanes: stored whatever they are
        if self.agg_simd_shape(id).is_some() {
            return builder.ins().iconst(types::I8, 1);
        }
        let l = self.layout(id);
        let mut differ = None;
        let tag = l.tagged().then(|| self.agg_tag(builder, id, a));
        if let Some(t) = tag {
            let u = self.agg_tag(builder, id, b);
            differ = Some(builder.ins().icmp(IntCC::NotEqual, t, u));
        }
        for i in 0..l.words {
            let (mut x, mut y) = (self.agg_word(builder, id, a, i), self.agg_word(builder, id, b, i));
            // a word the variant leaves unset counts for nothing
            if let (Some(t), false) = (tag, l.variants.iter().all(|(_, f)| f.len() > i)) {
                let zero = builder.ins().iconst(types::I64, 0);
                let mut set = builder.ins().iconst(types::I8, 0);
                for (k, _) in l.variants.iter().enumerate().filter(|(_, (_, f))| f.len() > i) {
                    let is = builder.ins().icmp_imm(IntCC::Equal, t, k as i64);
                    set = builder.ins().bor(set, is);
                }
                x = builder.ins().select(set, x, zero);
                y = builder.ins().select(set, y, zero);
            }
            let d = builder.ins().icmp(IntCC::NotEqual, x, y);
            differ = Some(match differ {
                Some(c) => builder.ins().bor(c, d),
                None => d,
            });
        }
        differ.unwrap_or_else(|| builder.ins().iconst(types::I8, 0))
    }

    /// Let a slot's value go.
    fn slot_let_go(&mut self, builder: &mut FunctionBuilder, slot: StackSlot, repr: Repr, framed: bool) -> Result<(), String> {
        match repr {
            Repr::Enum(id) => {
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_release(builder, id, addr)?;
                if framed {
                    self.agg_zero(builder, id, addr);
                }
            }
            Repr::Boxed => {
                let b = builder.ins().stack_load(self.pointer_type, types::I64, slot, 0);
                if framed {
                    let zero = builder.ins().iconst(types::I64, 0);
                    builder.ins().stack_store(self.pointer_type, zero, slot, 0);
                }
                self.release(builder, b)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A `var` argument for a parameter passed as the address of a place
    /// of `pointee`: a local's (or the caller's own such parameter's)
    /// slot where it stands, else a slot of its value written back to the
    /// place after the call.
    fn addr_arg(&mut self, builder: &mut FunctionBuilder, a: &crate::mir::MirExpr, pointee: Repr, vars: &Vars) -> Result<(Value, WriteBack), String> {
        if let MirExprKind::Name(n) = &a.kind {
            if let Some(vs) = vars.get(n).copied().filter(|vs| vs.repr == pointee) {
                // a register's value goes through its slot: stored before
                // the call, reloaded after it
                if vs.var.is_some() {
                    let v = self.slot_load(builder, vs);
                    builder.ins().stack_store(self.pointer_type, v, vs.slot, 0);
                }
                let addr = builder.ins().stack_addr(self.pointer_type, vs.slot, 0);
                let wb = WriteBack { repr: pointee, in_place: true, slot: vs.slot, value: n.clone(), ty: None, extra: vec![], target: WriteTarget::Nothing, release: vec![], framed: false, was: None, pending: vec![] };
                return Ok((addr, wb));
            }
            if let (false, Some((addr, r))) = (vars.contains_key(n), self.indirect.get(n).copied()) {
                if r == pointee {
                    let wb = WriteBack { repr: pointee, in_place: true, slot: new_slot(builder), value: String::new(), ty: None, extra: vec![], target: WriteTarget::Nothing, release: vec![], framed: false, was: None, pending: vec![] };
                    return Ok((addr, wb));
                }
            }
        }
        let wb = self.write_back_arg(builder, a, pointee, vars)?;
        let addr = builder.ins().stack_addr(self.pointer_type, wb.slot, 0);
        Ok((addr, wb))
    }

    /// Store a `var` argument's aggregate back to its place, then let it
    /// go.
    fn finish_write_back(&mut self, builder: &mut FunctionBuilder, wb: WriteBack, vars: &Vars) -> Result<(), String> {
        if wb.in_place {
            // a local given where it stands: its register reloaded
            if let Some(vs) = vars.get(&wb.value).copied().filter(|vs| vs.var.is_some()) {
                let v = builder.ins().stack_load(self.pointer_type, vs.repr.lir_type(), vs.slot, 0);
                self.slot_store(builder, vs, v);
            }
            return Ok(());
        }
        // (the slots' own references go below, whatever they now hold)
        self.pending_temps.retain(|p| !wb.pending.contains(p));
        let mut vars2 = vars.clone();
        vars2.extend(wb.extra.iter().cloned());
        vars2.insert(wb.value.clone(), VarSlot { slot: wb.slot, repr: wb.repr, var: None });
        let value = crate::mir::MirExpr { kind: MirExprKind::Name(wb.value.clone()), ty: wb.ty.clone(), span: crate::lexer::Span::default() };
        let unless_same = match wb.was {
            Some((was, _)) => {
                let differ = self.slots_differ(builder, wb.slot, was, wb.repr);
                let (yes_b, end_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(differ, yes_b, &[], end_b, &[]);
                builder.switch_to_block(yes_b);
                builder.seal_block(yes_b);
                Some(end_b)
            }
            None => None,
        };
        match wb.target {
            WriteTarget::Nothing => {}
            WriteTarget::Place(target) => {
                let stmt = MirStmt { kind: MirStmtKind::Assign { target, value }, span: crate::lexer::Span::default() };
                let (mut terminated, mut loops) = (false, Vec::new());
                self.lower_stmt(builder, &stmt, &mut vars2, &mut terminated, &mut loops)?;
            }
            WriteTarget::Elem(target) => {
                let MirExprKind::Index { value: p, index } = &target.kind else { unreachable!("a pointer's element") };
                let (r, w) = crate::codegen::ptr_elem_of(p).ok_or("not a pointer's element")??;
                let old = if r == Repr::Boxed && crate::codegen::ptr_simd_of(p).is_none() {
                    let at = self.ptr_slot(builder, p, index, w, &vars2)?;
                    Some(self.ptr_load_in(builder, at, r, false, Self::element_region(p))?.v)
                } else {
                    None
                };
                let stmt = MirStmt { kind: MirStmtKind::Assign { target, value }, span: crate::lexer::Span::default() };
                let (mut terminated, mut loops) = (false, Vec::new());
                self.lower_stmt(builder, &stmt, &mut vars2, &mut terminated, &mut loops)?;
                if let Some(old) = old {
                    self.release(builder, old)?;
                }
            }
            WriteTarget::Call(set, mut args) => {
                args.push(value);
                let fid = self.funcs[&set];
                let abi = self.func_sigs[&set].clone();
                self.call_typed(builder, fid, &abi, &[], &args, &vars2)?;
            }
        }
        if let Some(end_b) = unless_same {
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(end_b);
            builder.seal_block(end_b);
        }
        self.slot_let_go(builder, wb.slot, wb.repr, wb.framed)?;
        if let Some((was, framed)) = wb.was {
            self.slot_let_go(builder, was, wb.repr, framed)?;
        }
        self.release_all(builder, &wb.release)
    }

    /// An owned aggregate as a box (its references move into the box).
    fn agg_into_box(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Result<Value, String> {
        let b = self.agg_to_box(builder, id, addr)?;
        self.agg_release(builder, id, addr)?;
        Ok(b)
    }

    /// A trampoline's boxed argument in its parameter's representation
    /// (an enum's aggregate built from it, released after the call).
    fn tramp_arg(&mut self, builder: &mut FunctionBuilder, v: Value, repr: Repr, aggs: &mut Vec<(u32, Value)>) -> Result<Value, String> {
        if let Repr::Addr(_) = repr {
            return Err("Cranelift backend: a `var` parameter passed by address has no place here".to_string());
        }
        if let Repr::Enum(id) = repr {
            // a class by value: its box's field slots, in place (the box
            // is borrowed for the call; a `var` parameter writes into it)
            if self.layout(id).class {
                return Ok(self.field_slot_addr(builder, v, 0));
            }
            let addr = self.box_to_agg(builder, id, v)?;
            aggs.push((id, addr));
            return Ok(addr);
        }
        self.unbox(builder, v, repr)
    }

    /// A trampoline's boxed argument for a parameter passed as a place's
    /// address: a slot holding it (a box retained, a scalar unboxed).
    fn tramp_addr_arg(&mut self, builder: &mut FunctionBuilder, v: Value, pointee: Repr) -> Result<Value, String> {
        let slot = new_slot(builder);
        let x = if pointee == Repr::Boxed { self.retain(builder, v)? } else { self.unbox(builder, v, pointee)? };
        builder.ins().stack_store(self.pointer_type, x, slot, 0);
        Ok(builder.ins().stack_addr(self.pointer_type, slot, 0))
    }

    /// After a trampoline's call: a `var` parameter's new value given back
    /// in its argument's slot when the caller asked for it (bit 40 of
    /// `nargs`: the compiled call sites, which write it to the argument's
    /// place) — a box the caller then owns, there only when the value
    /// changed; the trampoline's own references let go otherwise.
    fn tramp_back(&mut self, builder: &mut FunctionBuilder, back: TrampBack, args_ptr: Value, nargs: Value) -> Result<(), String> {
        let flag = builder.ins().ushr_imm(nargs, 40);
        let flag = builder.ins().band_imm(flag, 1);
        let (yes_b, no_b, end_b) = (builder.create_block(), builder.create_block(), builder.create_block());
        builder.ins().brif(flag, yes_b, &[], no_b, &[]);
        for asked in [true, false] {
            builder.switch_to_block(if asked { yes_b } else { no_b });
            builder.seal_block(if asked { yes_b } else { no_b });
            let off = (back.index * 8) as i32;
            match back.kind {
                TrampBackKind::Place(addr, pointee) => {
                    let new = builder.ins().load(pointee.lir_type(), MemFlagsData::new(), addr, 0);
                    if pointee == Repr::Boxed {
                        let orig = builder.ins().load(types::I64, MemFlagsData::new(), args_ptr, off);
                        let same = builder.ins().icmp(IntCC::Equal, new, orig);
                        let (keep_b, give_b, done_b) = (builder.create_block(), builder.create_block(), builder.create_block());
                        let give = builder.ins().iconst(types::I8, asked as i64);
                        let not_same = builder.ins().bxor_imm(same, 1);
                        let give = builder.ins().band(give, not_same);
                        builder.ins().brif(give, give_b, &[], keep_b, &[]);
                        builder.switch_to_block(give_b);
                        builder.seal_block(give_b);
                        builder.ins().store(MemFlagsData::new(), new, args_ptr, off);
                        builder.ins().jump(done_b, &[]);
                        builder.switch_to_block(keep_b);
                        builder.seal_block(keep_b);
                        self.release(builder, new)?;
                        builder.ins().jump(done_b, &[]);
                        builder.switch_to_block(done_b);
                        builder.seal_block(done_b);
                    } else if asked {
                        let b = self.box_raw(builder, TV { v: new, repr: pointee })?;
                        builder.ins().store(MemFlagsData::new(), b, args_ptr, off);
                    }
                }
                TrampBackKind::Agg(id, addr) => {
                    if asked {
                        let b = self.agg_to_box(builder, id, addr)?;
                        builder.ins().store(MemFlagsData::new(), b, args_ptr, off);
                    }
                }
            }
            builder.ins().jump(end_b, &[]);
        }
        builder.switch_to_block(end_b);
        builder.seal_block(end_b);
        Ok(())
    }

    /// A trampoline's argument for a `var` parameter: its index in the
    /// argument array, the trampoline's slot or aggregate.
    fn tramp_param(&mut self, builder: &mut FunctionBuilder, v: Value, repr: Repr, is_var: bool, index: usize, aggs: &mut Vec<(u32, Value)>, backs: &mut Vec<TrampBack>) -> Result<Value, String> {
        if let Some(pointee) = repr.pointee() {
            let addr = self.tramp_addr_arg(builder, v, pointee)?;
            backs.push(TrampBack { index, kind: TrampBackKind::Place(addr, pointee) });
            return Ok(addr);
        }
        let a = self.tramp_arg(builder, v, repr, aggs)?;
        if let (true, Repr::Enum(id)) = (is_var, repr) {
            if !self.layout(id).class {
                backs.push(TrampBack { index, kind: TrampBackKind::Agg(id, a) });
            }
        }
        Ok(a)
    }

    /// A trampoline's hidden result aggregate, for an enum result.
    fn tramp_out(&mut self, builder: &mut FunctionBuilder, ret: Repr, call_args: &mut Vec<Value>) {
        if let Repr::Enum(id) = ret {
            let slot = self.agg_slot(builder, id);
            call_args.push(builder.ins().stack_addr(self.pointer_type, slot, 0));
        }
    }

    /// A trampoline's result, boxed.
    fn tramp_result(&mut self, builder: &mut FunctionBuilder, result: Value, ret: Repr) -> Result<Value, String> {
        if let Repr::Enum(id) = ret {
            return self.agg_into_box(builder, id, result);
        }
        self.box_raw(builder, TV { v: result, repr: ret })
    }

    /// An expression of an enum type as an aggregate of layout `id`: (its
    /// address, whether the statement owns its box words) — a local's
    /// aggregate in place (borrowed), a variant built, a typed helper's
    /// result (a dict's probe, a `FastRet::Enum` method), else the boxed
    /// value taken apart.
    fn lower_agg(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> Result<(Value, bool), String> {
        let was = builder.at(e.span);
        let doing = crate::lir::records_sites().then(|| builder.doing(described(e)));
        let r = self.lower_agg_kind(builder, e, id, vars)?;
        if let Some(d) = doing {
            builder.doing(d);
        }
        builder.back(was);
        Ok(r)
    }

    fn lower_agg_kind(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> Result<(Value, bool), String> {
        let l = self.layout(id);
        // a simd computed as vector instructions, stored into a fresh
        // aggregate (no box)
        if let Some(s) = self.agg_simd_shape(id) {
            if self.vec_native(e, &s) {
                let v = self.vec_of(builder, e, &s, vars)?;
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                Self::agg_vec_store(builder, addr, v, &s);
                return Ok((addr, true));
            }
        }
        match &e.kind {
            MirExprKind::Call { func, args, .. } if args.len() == 1 && matches!(&func.kind, MirExprKind::Name(n) if n == crate::mir::NEVER_FN) => {
                self.lower_never(builder, &args[0], vars)?;
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                return Ok((addr, true));
            }
            // a match expression's value until an arm sets it: an empty
            // aggregate
            MirExprKind::Call { func, args, .. } if args.is_empty() && matches!(&func.kind, MirExprKind::Name(n) if n == "__zero") => {
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                return Ok((addr, true));
            }
            // a tuple of scalars built in place
            MirExprKind::Tuple(elems) if l.is_tuple() && elems.len() == l.variants[0].1.len() => {
                let fields = l.variants[0].1.clone();
                let mut words = Vec::new();
                for (k, (a, &r)) in elems.iter().zip(fields.iter()).enumerate() {
                    // a reference field: the aggregate owns it (a fresh
                    // value kept, a borrowed one retained)
                    if r == Repr::Boxed {
                        let v = self.lower_owned_boxed(builder, a, vars)?;
                        self.cover_taken(builder, v, a, &elems[k + 1..])?;
                        words.push(v);
                        continue;
                    }
                    let raw = self.lower_as(builder, a, r, vars)?;
                    words.push(Self::raw_bits(builder, TV { v: raw, repr: r }));
                }
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                self.uncover_all(builder, &words);
                for (j, w) in words.into_iter().enumerate() {
                    self.agg_set_word(builder, id, addr, j, w);
                }
                return Ok((addr, true));
            }
            MirExprKind::Name(n) if self.var_repr(n, vars) == Some(Repr::Enum(id)) => {
                return Ok((self.var_addr(builder, n, vars)?, false));
            }
            // a class by value built in place from its fields
            MirExprKind::Call { func, args, keywords }
                if l.class
                    && keywords.is_empty()
                    && args.len() == l.words
                    && matches!(&func.kind, MirExprKind::Name(c) if *c == l.enum_name && !(vars.contains_key(c) || self.indirect.contains_key(c))) =>
            {
                let fields = l.variants[0].1.clone();
                let mut words = Vec::new();
                for (k, (a, &r)) in args.iter().zip(fields.iter()).enumerate() {
                    if r == Repr::Boxed {
                        let v = self.lower_owned_boxed(builder, a, vars)?;
                        self.cover_taken(builder, v, a, &args[k + 1..])?;
                        words.push(v);
                        continue;
                    }
                    let raw = self.lower_as(builder, a, r, vars)?;
                    words.push(Self::raw_bits(builder, TV { v: raw, repr: r }));
                }
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.uncover_all(builder, &words);
                for (j, w) in words.into_iter().enumerate() {
                    self.agg_set_word(builder, id, addr, j, w);
                }
                return Ok((addr, true));
            }
            // a class by value's copy: its words
            _ if l.class && self.class_clone_of(e, id).is_some() => {
                let value = self.class_clone_of(e, id).unwrap();
                return Ok((self.class_copy(builder, value, id, vars)?, true));
            }
            // a class by value in a place (a box's field slots): its words
            MirExprKind::Name(_) | MirExprKind::Attr { .. } | MirExprKind::Index { .. } if l.class => {
                return Ok((self.class_copy(builder, e, id, vars)?, true));
            }
            // a variant without payload
            MirExprKind::Name(v) if !(vars.contains_key(v) || self.indirect.contains_key(v)) && l.field(v, 0).is_none() && l.tag_of(v).is_some() => {
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                let tag = builder.ins().iconst(types::I64, l.tag_of(v).unwrap());
                self.agg_set_tag(builder, id, addr, tag);
                return Ok((addr, true));
            }
            // a variant built from its fields
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && matches!(&func.kind, MirExprKind::Name(v) if !(vars.contains_key(v) || self.indirect.contains_key(v)) && l.variants.iter().any(|(n, f)| n == v && f.len() == args.len())) =>
            {
                let MirExprKind::Name(v) = &func.kind else { unreachable!() };
                let t = l.tag_of(v).unwrap();
                let fields = l.variants[t as usize].1.clone();
                let mut words = Vec::new();
                for (k, (a, &r)) in args.iter().zip(fields.iter()).enumerate() {
                    words.push(if r == Repr::Boxed {
                        let v = self.lower_owned_boxed(builder, a, vars)?;
                        self.cover_taken(builder, v, a, &args[k + 1..])?;
                        v
                    } else {
                        let raw = self.lower_as(builder, a, r, vars)?;
                        Self::raw_bits(builder, TV { v: raw, repr: r })
                    });
                }
                let slot = self.agg_slot(builder, id);
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                self.agg_zero(builder, id, addr);
                let tag = builder.ins().iconst(types::I64, t);
                self.agg_set_tag(builder, id, addr, tag);
                self.uncover_all(builder, &words);
                for (j, w) in words.into_iter().enumerate() {
                    self.agg_set_word(builder, id, addr, j, w);
                }
                return Ok((addr, true));
            }
            // a function returning this layout: its aggregate, owned
            MirExprKind::Call { func, args, keywords }
                if keywords.is_empty()
                    && matches!(&func.kind, MirExprKind::Name(f)
                        if !(vars.contains_key(f) || self.indirect.contains_key(f))
                            && self.funcs.contains_key(f)
                            && !self.func_throws.get(f).copied().unwrap_or(false)
                            && self.func_sigs.get(f).map(|a| a.1) == Some(Repr::Enum(id))) =>
            {
                let MirExprKind::Name(f) = &func.kind else { unreachable!() };
                let fid = self.funcs[f];
                let abi = self.func_sigs[f].clone();
                return Ok((self.call_typed(builder, fid, &abi, &[], args, vars)?, true));
            }
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() => {
                if let MirExprKind::Attr { value, name } = &func.kind {
                    // checked arithmetic: the Option built in place
                    if let Some((v, ok, r)) = self.checked_int_op(builder, value, name, args, vars)? {
                        return Ok((self.checked_agg(builder, id, v, ok, r)?, true));
                    }
                    // a method returning this layout (not a field's function)
                    if let Some((fid, abi, false)) =
                        self.static_type_name(value).filter(|_| self.field_index(value, name).is_none()).and_then(|t| self.method_fids.get(&(t, name.to_string())).cloned())
                    {
                        if abi.1 == Repr::Enum(id) && abi.0.len() == args.len() + 1 {
                            let result = self.call_method_typed(builder, fid, &abi, value, args, vars)?;
                            return Ok((result, true));
                        }
                    }
                    // a builtin method whose helper returns the tag and
                    // writes the payload word
                    if let Some(fast) = value.ty.as_ref().and_then(|t| crate::codegen::fast_method(t, name, args.len())) {
                        if fast.ret == crate::codegen::FastRet::Enum && l.words == 1 && !l.nullable {
                            let slot = self.agg_slot(builder, id);
                            let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                            self.agg_zero(builder, id, addr);
                            let word = builder.ins().iadd_imm(addr, l.word_offset(0) as i64);
                            let tag = self.call_fast(builder, &fast, value, args, &[word], vars)?.ok_or("enum helper returned nothing")?;
                            self.agg_set_tag(builder, id, addr, tag);
                            return Ok((addr, true));
                        }
                    }
                }
            }
            _ => {}
        }
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
        let addr = self.box_to_agg(builder, id, b)?;
        if rel {
            self.release(builder, b)?;
        }
        Ok((addr, true))
    }

    /// The layout of an expression of a class by value.
    fn class_layout(&self, e: &crate::mir::MirExpr) -> Option<u32> {
        match self.expr_repr(e) {
            Repr::Enum(id) if self.layout(id).class => Some(id),
            _ => None,
        }
    }

    /// A class by value's expression as the address of its words, read
    /// or written in place: a local's aggregate; a place's box (a
    /// variable's box field borrowed, else the place's value retained:
    /// the second result, to release after the use), its field slots
    /// being the words; any other value built into a temporary
    /// aggregate.
    fn class_place(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> Result<(Value, Option<Value>), String> {
        match &e.kind {
            MirExprKind::Name(n) if self.var_repr(n, vars) == Some(Repr::Enum(id)) => {
                return Ok((self.var_addr(builder, n, vars)?, None));
            }
            MirExprKind::Attr { value, name } if matches!(value.kind, MirExprKind::Name(_)) && self.field_index(value, name).is_some_and(|i| self.field_is_box(value, i)) => {
                // the variable holds the object and the object its field for
                // the statement: nothing retained (see borrowed_box_field)
                let i = self.field_index(value, name).unwrap();
                let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                let slot = self.field_slot_addr(builder, v, i);
                let b = builder.ins().load(types::I64, MemFlagsData::new(), slot, 0);
                let addr = self.field_slot_addr(builder, b, 0);
                return Ok((addr, if vrel { Some(v) } else { None }));
            }
            // (a pointer's element is a box the memory holds)
            MirExprKind::Name(_) | MirExprKind::Attr { .. } | MirExprKind::Index { .. } => {}
            // a container's element (the runtime library's getter): its box
            MirExprKind::Call { .. } if !self.class_built(e, id, vars) => {}
            _ => {
                let (addr, _) = self.lower_agg(builder, e, id, vars)?;
                return Ok((addr, None));
            }
        }
        let (b, rel) = self.lower_boxed(builder, e, vars)?;
        let addr = self.field_slot_addr(builder, b, 0);
        Ok((addr, if rel { Some(b) } else { None }))
    }

    /// The value a clone of a class by value copies (`x.clone()`, or the
    /// generated deep copy of the class called on it), if `e` is one.
    fn class_clone_of<'e>(&self, e: &'e crate::mir::MirExpr, id: u32) -> Option<&'e crate::mir::MirExpr> {
        let MirExprKind::Call { func, args, keywords } = &e.kind else { return None };
        if !keywords.is_empty() {
            return None;
        }
        let value = match (&func.kind, args.as_slice()) {
            (MirExprKind::Attr { value, name }, []) if name == "clone" => &**value,
            (MirExprKind::Name(f), [value]) if f.starts_with("__clone_type__") => value,
            _ => return None,
        };
        (self.class_layout(value) == Some(id)).then_some(value)
    }

    /// Is this call's class by value built as an aggregate (a
    /// constructor, a clone, a function or method of that result), not
    /// a box?
    fn class_built(&self, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> bool {
        let MirExprKind::Call { func, .. } = &e.kind else { return false };
        if self.class_clone_of(e, id).is_some() {
            return true;
        }
        match &func.kind {
            MirExprKind::Name(f) if vars.contains_key(f) || self.indirect.contains_key(f) => false,
            MirExprKind::Name(f) => *f == self.layout(id).enum_name || self.func_sigs.get(f).map(|a| a.1) == Some(Repr::Enum(id)),
            MirExprKind::Attr { value, name } => self.field_index(value, name).is_none()
                && self
                .static_type_name(value)
                .and_then(|t| self.method_fids.get(&(t, name.to_string())))
                .is_some_and(|(_, abi, _)| abi.1 == Repr::Enum(id)),
            _ => false,
        }
    }

    /// The arguments of a call through the runtime, ready for a `var`
    /// parameter's new value: each place's parts evaluated once
    /// (`stable_place`); the bindings its temporaries need.
    fn stable_args(&mut self, builder: &mut FunctionBuilder, args: &[crate::mir::MirExpr], vars: &Vars) -> Result<(Vec<crate::mir::MirExpr>, Vars, Vec<Value>), String> {
        let mut extra = Vec::new();
        let mut out = Vec::new();
        let mut release = Vec::new();
        for a in args {
            out.push(self.stable_place(builder, a, vars, &mut extra, &mut release)?);
        }
        let mut vars2 = vars.clone();
        vars2.extend(extra);
        Ok((out, vars2, release))
    }

    /// The argument count of a call through the runtime whose call site
    /// takes `var` parameters' new values back (bit 40, see `tramp_back`).
    fn nargs_taking_back(&mut self, builder: &mut FunctionBuilder, n: usize) -> Value {
        builder.ins().iconst(types::I64, n as i64 | (1i64 << 40))
    }

    /// The array's arguments before a call through the runtime.
    fn arg_words(&mut self, builder: &mut FunctionBuilder, arr: Value, n: usize) -> Vec<Value> {
        (0..n).map(|i| builder.ins().load(types::I64, MemFlagsData::new(), arr, (i * 8) as i32)).collect()
    }

    /// After a call through the runtime that took new values back: each
    /// argument slot the callee changed (a `var` parameter given a new
    /// value) holds a box the call site owns, written to the argument's
    /// place (a name, a field path, a list's element) and let go.
    fn args_taken_back(&mut self, builder: &mut FunctionBuilder, args: &[crate::mir::MirExpr], arr: Value, before: &[Value], vars: &Vars) -> Result<(), String> {
        for (i, a) in args.iter().enumerate() {
            let target = match &a.kind {
                MirExprKind::Name(n) if vars.contains_key(n) || self.indirect.contains_key(n) || self.globals.contains(n) => WriteTarget::Place(a.clone()),
                _ if Self::boxed_place(a) => match self.held_target(a) {
                    Some(t) => t,
                    None => continue,
                },
                _ => continue,
            };
            let now = builder.ins().load(types::I64, MemFlagsData::new(), arr, (i * 8) as i32);
            let changed = builder.ins().icmp(IntCC::NotEqual, now, before[i]);
            let (yes_b, end_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(changed, yes_b, &[], end_b, &[]);
            builder.switch_to_block(yes_b);
            builder.seal_block(yes_b);
            self.wb_counter += 1;
            let slot = new_slot(builder);
            builder.ins().stack_store(self.pointer_type, now, slot, 0);
            let wb = WriteBack {
                repr: Repr::Boxed,
                in_place: false,
                slot,
                value: format!("__wbv{}", self.wb_counter),
                ty: a.ty.clone(),
                extra: vec![],
                target,
                release: vec![],
                framed: false,
                was: None,
                pending: vec![],
            };
            self.finish_write_back(builder, wb, vars)?;
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(end_b);
            builder.seal_block(end_b);
        }
        Ok(())
    }

    /// After a call through the runtime (boxed arguments in `arr`): a
    /// local class by value passed as a box of its words gets back what
    /// the callee wrote into the box (a `var` parameter), as a direct
    /// call writes the local in place. A place's box was passed itself.
    fn class_args_back(&mut self, builder: &mut FunctionBuilder, args: &[crate::mir::MirExpr], arr: Value, vars: &Vars) -> Result<(), String> {
        for (i, a) in args.iter().enumerate() {
            if self.class_local(a, vars).is_some() {
                let b = builder.ins().load(types::I64, MemFlagsData::new(), arr, (i * 8) as i32);
                self.class_arg_back(builder, a, b, vars)?;
            }
        }
        Ok(())
    }

    /// A local class by value's words, from the box it was passed as.
    fn class_arg_back(&mut self, builder: &mut FunctionBuilder, a: &crate::mir::MirExpr, b: Value, vars: &Vars) -> Result<(), String> {
        if let Some((id, n)) = self.class_local(a, vars) {
            let words = self.field_slot_addr(builder, b, 0);
            let to = self.var_addr(builder, n, vars)?;
            self.agg_copy(builder, id, words, to);
        }
        Ok(())
    }

    /// A local (or a parameter) held as a class by value: its layout and
    /// name.
    fn class_local<'e>(&self, a: &'e crate::mir::MirExpr, vars: &Vars) -> Option<(u32, &'e str)> {
        match &a.kind {
            MirExprKind::Name(n) => match self.var_repr(n, vars) {
                Some(Repr::Enum(id)) if self.layout(id).class => Some((id, n.as_str())),
                _ => None,
            },
            _ => None,
        }
    }

    /// A class by value's words copied into a fresh aggregate.
    fn class_copy(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> Result<Value, String> {
        let (from, rel) = self.class_place(builder, e, id, vars)?;
        let slot = self.agg_slot(builder, id);
        let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
        self.agg_copy(builder, id, from, addr);
        if let Some(b) = rel {
            self.release(builder, b)?;
        }
        Ok(addr)
    }

    /// Bind a local to an aggregate: its slot takes a copy (retained when
    /// the value was borrowed) and releases its box words at scope end.
    fn bind_agg(&mut self, builder: &mut FunctionBuilder, name: &str, id: u32, addr: Value, owned: bool, vars: &mut Vars) -> Result<(), String> {
        let slot = self.agg_slot(builder, id);
        let dst = builder.ins().stack_addr(self.pointer_type, slot, 0);
        self.agg_copy(builder, id, addr, dst);
        if !owned {
            self.agg_retain(builder, id, dst)?;
        }
        vars.insert(name.to_string(), VarSlot { slot, repr: Repr::Enum(id), var: None });
        self.register_drop_agg(builder, name, slot, id)?;
        Ok(())
    }

    /// An `Option`'s or a `Result`'s method on its tag: `is_some`,
    /// `is_none`, `is_ok`, `is_err`, `unwrap_or`; None for any other.
    fn lower_agg_method(
        &mut self,
        builder: &mut FunctionBuilder,
        value: &crate::mir::MirExpr,
        id: u32,
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<TV>, String> {
        let l = self.layout(id);
        let good = match l.enum_name.as_str() {
            "Option" => "Some",
            "Result" => "Ok",
            _ => return Ok(None),
        };
        let good_tag = l.tag_of(good).unwrap();
        // unwrap / expect: the payload; the other variant goes to the
        // runtime's (boxed), which reports it and exits. A payload-less
        // good variant (Ok(none)): the value is `none`, no runtime call.
        if let ("unwrap", 0) | ("expect", 1) = (name, args.len()) {
            let payload = l.field(good, 0);
            let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
            let tag = self.agg_tag(builder, id, addr);
            let c = builder.ins().icmp_imm(IntCC::Equal, tag, good_tag);
            let bad_b = builder.create_block();
            let ok_b = builder.create_block();
            builder.ins().brif(c, ok_b, &[], bad_b, &[]);
            builder.switch_to_block(bad_b);
            // the bad variant's payload straight out of the aggregate —
            // no enum box is built (pat_unwrap_bad reports and panics)
            let bad = if l.enum_name == "Option" { "None" } else { "Err" };
            let bad_vid = fixed_vid(bad);
            let bad_r = l.field(bad, 0).unwrap_or(Repr::Boxed);
            let bad_payload = self.agg_take_field(builder, id, addr, 0, bad_r, owned)?;
            let bad_payload = self.box_raw(builder, bad_payload)?;
            let mut argv = vec![builder.ins().iconst(types::I64, bad_vid), bad_payload];
            if name == "expect" {
                argv.push(self.lower_boxed(builder, &args[0], vars)?.0);
            } else {
                argv.push(builder.ins().iconst(types::I64, 0));
            }
            let fid = *self.fast_fns.get("pat_unwrap_bad").ok_or("pat_unwrap_bad not declared")?;
            self.call_rt1(builder, fid, &argv)?;
            builder.ins().jump(ok_b, &[]);
            builder.switch_to_block(ok_b);
            return Ok(Some(match payload {
                Some(r) => self.agg_take_field(builder, id, addr, 0, r, owned)?,
                None => {
                    if owned {
                        self.agg_release(builder, id, addr)?;
                    }
                    Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)
                }
            }));
        }
        let test = match (l.enum_name.as_str(), name, args.len()) {
            ("Option", "is_some", 0) | ("Result", "is_ok", 0) => Some(true),
            ("Option", "is_none", 0) | ("Result", "is_err", 0) => Some(false),
            (_, "unwrap_or", 1) => None,
            _ => return Ok(None),
        };
        let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
        let tag = self.agg_tag(builder, id, addr);
        let c = builder.ins().icmp_imm(IntCC::Equal, tag, good_tag);
        let out = match test {
            Some(true) => TV { v: c, repr: Repr::Bool },
            Some(false) => {
                let one = builder.ins().iconst(types::I8, 1);
                TV { v: builder.ins().bxor(c, one), repr: Repr::Bool }
            }
            None => {
                let w = self.agg_word(builder, id, addr, 0);
                match l.field(good, 0) {
                    Some(r) if r == Repr::Boxed => {
                        let zero = builder.ins().iconst(types::I64, 0);
                        let p = builder.ins().select(c, w, zero);
                        let p = self.retain(builder, p)?;
                        let dflt = self.lower_owned_boxed(builder, &args[0], vars)?;
                        let v = builder.ins().select(c, p, dflt);
                        let unused = builder.ins().select(c, dflt, zero);
                        self.release(builder, unused)?;
                        Self::boxed(v)
                    }
                    Some(r) => {
                        let raw = Self::bits_to_raw(builder, w, r);
                        let dflt = self.lower_as(builder, &args[0], r, vars)?;
                        TV { v: builder.ins().select(c, raw, dflt), repr: r }
                    }
                    // a payload-less good variant (Ok(none)): the value
                    // is `none`
                    None => {
                        let none = self.call_rt1(builder, self.rt.box_none, &[])?;
                        let dflt = self.lower_owned_boxed(builder, &args[0], vars)?;
                        let zero = builder.ins().iconst(types::I64, 0);
                        let unused = builder.ins().select(c, dflt, zero);
                        self.release(builder, unused)?;
                        TV { v: builder.ins().select(c, none, dflt), repr: Repr::Boxed }
                    }
                }
            }
        };
        if owned {
            self.agg_release(builder, id, addr)?;
        }
        Ok(Some(out))
    }

    /// `e?` on a Result by layout: the error leaves the function (its
    /// Result built for a throwing function, else raised), the value
    /// continues.
    fn propagate_agg(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, id: u32, vars: &Vars) -> Result<TV, String> {
        let l = self.layout(id);
        let (ok_r, err_r) = (l.field("Ok", 0).unwrap_or(Repr::Boxed), l.field("Err", 0).unwrap_or(Repr::Boxed));
        let (addr, owned) = self.lower_agg(builder, e, id, vars)?;
        let tag = self.agg_tag(builder, id, addr);
        let err_tag = l.tag_of("Err").unwrap();
        let is_err = builder.ins().icmp_imm(IntCC::Equal, tag, err_tag);
        let (err_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(is_err, err_b, &[], ok_b, &[]);
        builder.switch_to_block(err_b);
        builder.seal_block(err_b);
        let err = self.agg_take_field(builder, id, addr, 0, err_r, owned)?;
        let err = self.box_raw(builder, err)?;
        self.emit_unwind_drops_all(builder)?;
        self.return_err(builder, err)?;
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        self.agg_take_field(builder, id, addr, 0, ok_r, owned)
    }

    /// Bind a new local: the slot holds the value in the representation
    /// its static type calls for (a scalar comes out of a box here), or
    /// the value's own when the type is not scalar. A boxed slot owns
    /// its reference and is released at scope end.
    fn bind_new(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        e: &crate::mir::MirExpr,
        tv: TV,
        vars: &mut Vars,
    ) -> Result<(), String> {
        let static_repr = self.expr_repr(e);
        let repr = if tv.repr.is_raw() { tv.repr } else { static_repr };
        let owned = self.owns(e, tv, vars);
        let v = if repr == Repr::Boxed {
            self.tv_to_owned_boxed(builder, e, tv, vars)?
        } else {
            self.tv_to_raw(builder, tv, owned, repr)?
        };
        let vs = Self::new_var_slot(builder, repr);
        self.slot_store(builder, vs, v);
        vars.insert(name.to_string(), vs);
        if repr == Repr::Boxed {
            self.register_drop(builder, name, vs.slot)?;
        } else {
            self.borrowed_params.remove(name);
        }
        Ok(())
    }

    /// Drops for every open scope (a return, a raise, an error
    /// propagation leaving the function): innermost first.
    fn emit_drops_all(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        self.emit_drops_all_as(builder, false)
    }

    /// `emit_drops_all` on an error's way out (a raise, an error
    /// propagated): a task handle let go unended is detached there
    fn emit_unwind_drops_all(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        self.emit_drops_all_as(builder, true)
    }

    fn emit_drops_all_as(&mut self, builder: &mut FunctionBuilder, unwinding: bool) -> Result<(), String> {
        // the statement's temporaries still in the panic frame, the last
        // first (one already let go left its slot NULL)
        let held: Vec<(StackSlot, Option<u32>)> = self.temps.live.iter().rev().filter(|t| t.held && unwinding).map(|t| (t.slot, t.agg)).collect();
        for (slot, agg) in held {
            if let Some(id) = agg {
                let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                let words = self.agg_box_words(builder, id, addr);
                self.agg_zero(builder, id, addr);
                for (_, w) in words.into_iter().rev() {
                    self.call_rt(builder, self.rt.unwind_drop, &[w])?;
                }
                continue;
            }
            let v = builder.ins().stack_load(self.pointer_type, types::I64, slot, 0);
            let zero = builder.ins().iconst(types::I64, 0);
            builder.ins().stack_store(self.pointer_type, zero, slot, 0);
            self.call_rt(builder, self.rt.unwind_drop, &[v])?;
        }
        for i in (0..self.drop_scopes.len()).rev() {
            self.emit_scope_drops_as(builder, i, unwinding)?;
        }
        // every path here is terminal (a return, a raise, an error
        // propagation): release the owned temporaries still live
        let pending = std::mem::take(&mut self.pending_temps);
        for v in pending.iter().rev() {
            if unwinding {
                self.call_rt(builder, self.rt.unwind_drop, &[*v])?;
            } else {
                self.release(builder, *v)?;
            }
        }
        if self.frame_pushed {
            self.call_rt(builder, self.rt.frame_pop, &[])?;
        }
        Ok(())
    }

    /// Drops for the scopes inside the loop being exited by
    /// break/continue (`loops_len` = the loop nesting at the exit).
    fn emit_drops_for_loop_exit(&mut self, builder: &mut FunctionBuilder, loops_len: usize) -> Result<(), String> {
        for i in (0..self.drop_scopes.len()).rev() {
            if self.drop_scopes[i].loop_depth < loops_len {
                break;
            }
            self.emit_scope_drops(builder, i)?;
        }
        Ok(())
    }

    /// NULL a local's slot after it was moved out or deleted (its
    /// scope-end drop then skips it).
    fn null_slot(&mut self, builder: &mut FunctionBuilder, name: &str, vars: &Vars) {
        // an enclosing function's local a try body reaches by address:
        // that slot
        if let (false, Some((addr, repr))) = (vars.contains_key(name), self.indirect.get(name).copied()) {
            if let Repr::Enum(id) = repr {
                self.agg_zero(builder, id, addr);
            } else if repr == Repr::Boxed {
                let zero = builder.ins().iconst(self.pointer_type, 0);
                builder.ins().store(MemFlagsData::new().with_region(crate::lir::ALIAS_META), zero, addr, 0);
            }
            return;
        }
        if let Some(vs) = vars.get(name).copied() {
            if let Repr::Enum(id) = vs.repr {
                let addr = builder.ins().stack_addr(self.pointer_type, vs.slot, 0);
                self.agg_zero(builder, id, addr);
                return;
            }
            if vs.repr == Repr::Boxed {
                let zero = builder.ins().iconst(self.pointer_type, 0);
                self.slot_store(builder, vs, zero);
                self.moved_slots.insert(vs.slot);
            }
        }
    }

    /// Leave the function with an error (a box this function owns; the
    /// scopes already dropped): in its Result aggregate when its error
    /// channel is by layout, in a Result box when it returns one, else
    /// raised at the boundary.
    fn return_err(&mut self, builder: &mut FunctionBuilder, e: Value) -> Result<(), String> {
        if let (true, Repr::Enum(id), Some(out)) = (self.current_returns_result, self.current_ret_repr, self.current_out) {
            let t = builder.ins().iconst(types::I64, self.layout(id).tag_of("Err").unwrap_or(1));
            self.agg_zero(builder, id, out);
            self.agg_set_tag(builder, id, out, t);
            self.agg_set_word(builder, id, out, 0, e);
            builder.ins().return_(&[out]);
        } else if self.current_returns_result {
            let r = self.call_rt1(builder, self.rt.result_err, &[e])?;
            builder.ins().return_(&[r]);
        } else {
            self.call_rt(builder, self.rt.raise_obj, &[e])?;
            let dead = self.dead_return(builder)?;
            builder.ins().return_(&[dead]);
        }
        Ok(())
    }

    /// Return Ok(the value's word) in this function's Result aggregate.
    fn return_ok_agg(&mut self, builder: &mut FunctionBuilder, id: u32, word: Value) -> Result<(), String> {
        let out = self.current_out.ok_or("a Result aggregate without its out pointer")?;
        let t = builder.ins().iconst(types::I64, self.layout(id).tag_of("Ok").unwrap_or(0));
        self.agg_zero(builder, id, out);
        self.agg_set_tag(builder, id, out, t);
        self.agg_set_word(builder, id, out, 0, word);
        builder.ins().return_(&[out]);
        Ok(())
    }

    /// A throwing call's Result aggregate (owned): its error leaves this
    /// function (`return_err`), its value is the call's (owned).
    fn unwrap_agg_or_propagate(&mut self, builder: &mut FunctionBuilder, id: u32, addr: Value) -> Result<TV, String> {
        let l = self.layout(id);
        let ok_r = l.field("Ok", 0).unwrap_or(Repr::Boxed);
        let tag = self.agg_tag(builder, id, addr);
        let is_err = builder.ins().icmp_imm(IntCC::Equal, tag, l.tag_of("Err").unwrap_or(1));
        let (err_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(is_err, err_b, &[], ok_b, &[]);
        builder.switch_to_block(err_b);
        builder.seal_block(err_b);
        let e = self.agg_word(builder, id, addr, 0);
        self.emit_unwind_drops_all(builder)?;
        self.return_err(builder, e)?;
        builder.switch_to_block(ok_b);
        builder.seal_block(ok_b);
        self.agg_take_field(builder, id, addr, 0, ok_r, true)
    }

    /// Unwrap a Result value: on Err, propagate (return Err if the
    /// current function's low-level return is the Result error channel,
    /// else report at the boundary via pat_raise_obj); on Ok, yield the
    /// payload. Used for `?`, calls to throwing functions, and `with`.
    fn lower_unwrap_or_propagate(
        &mut self,
        builder: &mut FunctionBuilder,
        r: Value,
    ) -> Result<Value, String> {
        self.lower_unwrap_or_propagate_impl(builder, r, false)
    }

    /// The safe variant for binop/comparison call sites: operator impls
    /// are always Result-returning, but builtin operands produce raw
    /// values — a raw value passes through unchanged (pat_unwrap_or_pass
    /// yields it as-is); a Result Ok yields its payload; an Err
    /// propagates like the regular variant.
    fn lower_unwrap_or_propagate_safe(
        &mut self,
        builder: &mut FunctionBuilder,
        r: Value,
    ) -> Result<Value, String> {
        self.lower_unwrap_or_propagate_impl(builder, r, true)
    }

    /// `r` is a reference this statement owns: the Ok payload is taken
    /// out of it (retained) and the Result released; an Err is returned
    /// up as is (the same Result value is the callee's error channel).
    fn lower_unwrap_or_propagate_impl(
        &mut self,
        builder: &mut FunctionBuilder,
        r: Value,
        safe: bool,
    ) -> Result<Value, String> {
        let zero = builder.ins().iconst(types::I64, 0);
        let t = self.call_rt1(builder, self.rt.result_is_err, &[r])?;
        let err_b = builder.create_block();
        let ok_b = builder.create_block();
        builder.ins().brif(t, err_b, &[], ok_b, &[]);
        builder.switch_to_block(err_b);
        self.emit_unwind_drops_all(builder)?;
        if self.current_returns_result && self.current_ret_repr == Repr::Boxed {
            builder.ins().return_(&[r]);
        } else {
            let e = self.call_rt1(builder, self.rt.enum_payload, &[r, zero])?;
            self.release(builder, r)?;
            self.return_err(builder, e)?;
        }
        builder.switch_to_block(ok_b);
        let v = if safe {
            self.call_rt1(builder, self.rt.unwrap_or_pass, &[r])?
        } else {
            self.call_rt1(builder, self.rt.enum_payload, &[r, zero])?
        };
        self.release(builder, r)?;
        Ok(v)
    }

    /// The try frames an early exit leaves: none (a try body is a lifted
    /// function, `pat_try_call`'s; the frame count stays 0).
    fn emit_try_pops(&mut self, _builder: &mut FunctionBuilder, n: usize) -> Result<(), String> {
        debug_assert_eq!(n, 0, "a try frame left open");
        Ok(())
    }

    /// Pop (and emit pops for) the try frames inside the innermost loop
    /// — for break/continue, which exit that loop.
    fn pop_try_frames_for_loop_exit(
        &mut self,
        builder: &mut FunctionBuilder,
        loops_len: usize,
    ) -> Result<(), String> {
        let mut n = 0;
        while let Some(d) = self.try_frames.last() {
            if *d >= loops_len {
                self.try_frames.pop();
                n += 1;
            } else {
                break;
            }
        }
        self.emit_try_pops(builder, n)
    }

    /// Declare a string literal as a data object (NUL-terminated).
    /// Deduped per string.
    fn declare_str_data(&mut self, s: &str) -> Result<crate::lir::compat::DataId, String> {
        if let Some(id) = self.str_data.get(s) {
            return Ok(*id);
        }
        let name = format!("pat_str_{}", self.data_counter);
        self.data_counter += 1;
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        let data_id = self
            .module
            .declare_data(&name, Linkage::Local, false, false)
            .map_err(|e| e.to_string())?;
        let mut desc = DataDescription::new();
        desc.define(bytes.into_boxed_slice());
        self.module.define_data(data_id, &desc).map_err(|e| e.to_string())?;
        self.str_data.insert(s.to_string(), data_id);
        Ok(data_id)
    }

    /// The address of a string data object (declared once, reused).
    fn str_addr(&mut self, builder: &mut FunctionBuilder, s: &str) -> Result<Value, String> {
        let data_id = self.declare_str_data(s)?;
        let gv = self.module.declare_data_in_func(data_id, builder.func);
        Ok(builder.ins().symbol_value(self.pointer_type, gv))
    }

    /// A string literal's box: a load of the word that holds it. Every
    /// literal of the module is made by `pat_init` (immortal,
    /// `pat_str_lit`), before any other code of the module runs and
    /// before a thread exists that could run it: the word is written
    /// once, by the initializing thread, and only read after.
    fn lower_str_literal(
        &mut self,
        builder: &mut FunctionBuilder,
        s: &str,
    ) -> Result<Value, String> {
        let cell = match self.lit_data.get(s) {
            Some(id) => *id,
            None => {
                let id = self
                    .module
                    .declare_data(&format!("pat_lit_{}", self.data_counter), Linkage::Local, true, false)
                    .map_err(|e| e.to_string())?;
                self.data_counter += 1;
                let mut desc = DataDescription::new();
                desc.define_zeroinit(8);
                self.module.define_data(id, &desc).map_err(|e| e.to_string())?;
                self.lit_data.insert(s.to_string(), id);
                self.lit_order.push((s.to_string(), id));
                id
            }
        };
        let gv = self.module.declare_data_in_func(cell, builder.func);
        let at = builder.ins().symbol_value(self.pointer_type, gv);
        Ok(builder.ins().load(types::I64, MemFlagsData::new(), at, 0))
    }

    /// Make each string literal's box and store it in its word (at the
    /// start of `pat_init`, once every function is lowered).
    fn emit_str_literals(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        for (s, cell) in self.lit_order.clone() {
            let addr = self.str_addr(builder, &s)?;
            // its length given: a literal may hold NULs ("\x00")
            let n = builder.ins().iconst(types::I64, s.len() as i64);
            let made = self.call_rt1(builder, self.rt.str_lit, &[addr, n])?;
            let gv = self.module.declare_data_in_func(cell, builder.func);
            let at = builder.ins().symbol_value(self.pointer_type, gv);
            builder.ins().store(MemFlagsData::new(), made, at, 0);
        }
        Ok(())
    }


    fn lower_function(&mut self, f: &MirFunc) -> Result<(), String> {
        let clif_name = if f.name == "main" { "pat_main".to_string() } else { f.name.clone() };
        // a throwing top-level function's low-level return is the Result
        // error channel
        let returns_result = !f.throws.is_empty();
        let abi = self.fn_abi(f, returns_result);
        let func_id = self.declare_function_named(f, &clif_name, true, &abi)?;
        self.define_function_named(f, &clif_name, func_id, returns_result, false, &abi)
    }

    /// Declare a function's signature from its typed ABI (and insert it
    /// into `funcs` when `register`, for direct calls + recursion).
    /// Declaring every top-level function before defining any body
    /// gives forward references (a function may call one defined later
    /// — needed by lifted try-body functions).
    fn declare_function_named(
        &mut self,
        f: &MirFunc,
        clif_name: &str,
        register: bool,
        abi: &(Vec<Repr>, Repr),
    ) -> Result<FuncId, String> {
        let sig = self.abi_signature(abi);
        let mut linkage = if is_compiled(f) { Linkage::Import } else { Linkage::Export };
        if let (Some(r), Linkage::Export) = (&self.reuse, linkage) {
            let fp = fingerprint(f, clif_name, r.epoch_of(clif_name));
            if r.known.get(clif_name) == Some(&fp) {
                linkage = Linkage::Import;
                self.reused.insert(clif_name.to_string());
            } else {
                self.fingerprints.insert(clif_name.to_string(), fp);
            }
        }
        let func_id = self
            .module
            .declare_function(clif_name, linkage, &sig)
            .map_err(|e| e.to_string())?;
        if register {
            self.funcs.insert(f.name.clone(), func_id);
        }
        let vars: Vec<bool> = f
            .params
            .iter()
            .map(|p| matches!(&p.kind, ParamKind::SelfMut | ParamKind::Normal { ty: Some(crate::ast::TypeExpr::MutRef(_)), .. }))
            .collect();
        self.var_params.insert(func_id.as_u32(), vars);
        // the `own`-parameter transfer convention (the callee takes the
        // caller's reference, no retain on entry, no release after the
        // call) applies to plain user functions only: the runtime
        // library's functions (inlined at their call sites), the
        // generated `__…` functions (lifted lambdas, nested, spawned and
        // try functions, generator bodies — called through the runtime's
        // trampolines, which do not hand references over) and the
        // dispatched methods and operator impls keep the callee-retains
        // convention. An async function's future hands each `own`
        // argument over through its trampoline (`future_tramp_addr`)
        let transfer = !is_library_fn(&f.name)
            && !is_library_fn(clif_name)
            && !clif_name.starts_with("__")
            && !self.dispatched.contains(clif_name);
        let owns: Vec<bool> = f
            .params
            .iter()
            .map(|p| transfer && match &p.kind {
                ParamKind::SelfOwn => true,
                ParamKind::Normal { ty: Some(crate::ast::TypeExpr::Own(_)), .. } => true,
                _ => false,
            })
            .collect();
        self.own_params.insert(func_id.as_u32(), owns);
        Ok(func_id)
    }

    /// Define a function body (the signature was declared by
    /// `declare_function_named` with the same `abi`). `returns_result`
    /// is true for throwing top-level functions (their low-level return
    /// is the Result error channel); methods pass false (raw returns —
    /// their calls are runtime-dispatched, so the caller can't unwrap).
    /// `mut_ref_by_addr` is true only for lifted try-body functions:
    /// their `var T` params receive the address of the caller's slot
    /// (mutable capture; `self.lifted_indirect_reprs` says what the
    /// slot holds). Regular `var T` params are passed by value (the
    /// pointee is a heap object — mutation-through works on the copy,
    /// and rebinding a param name is rejected by the checker).
    fn define_function_named(
        &mut self,
        f: &MirFunc,
        clif_name: &str,
        func_id: FuncId,
        returns_result: bool,
        mut_ref_by_addr: bool,
        abi: &(Vec<Repr>, Repr),
    ) -> Result<(), String> {
        let saved_name = std::mem::replace(&mut self.defining, clif_name.to_string());
        let saved_void = std::mem::replace(&mut self.void_fn, is_library_fn(&f.name) && f.ret.is_none() && !returns_result || self.func_void.contains(&f.name));
        let r = self.define_function_body(f, func_id, returns_result, mut_ref_by_addr, abi).map_err(|e| format!("{} (in {})", e, f.name));
        self.void_fn = saved_void;
        self.defining = saved_name;
        r
    }

    fn define_function_body(
        &mut self,
        f: &MirFunc,
        func_id: FuncId,
        returns_result: bool,
        mut_ref_by_addr: bool,
        abi: &(Vec<Repr>, Repr),
    ) -> Result<(), String> {
        let sig = self.abi_signature(abi);
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        note_function(&mut builder, f, &self.defining);
        let mut params: Vec<Value> = builder.block_params(entry).to_vec();
        // an enum result: the caller's aggregate, written by `return`
        let saved_out = self.current_out;
        self.current_out = if let Repr::Enum(_) = abi.1 { params.pop() } else { None };
        let mut vars: Vars = HashMap::new();
        let mut param_iter = params.into_iter();
        let mut repr_iter = abi.0.iter().copied();
        self.indirect.clear();
        let lifted_indirect = std::mem::take(&mut self.lifted_indirect_reprs);
        // the function's own drop scopes (a lifted function is defined in
        // the middle of its enclosing function's lowering)
        let saved_scopes = std::mem::take(&mut self.drop_scopes);
        let saved_pending = std::mem::take(&mut self.pending_temps);
        let saved_temps = std::mem::replace(&mut self.temps, TempSlots { body: true, ..Default::default() });
        let saved_top_body = std::mem::replace(&mut self.top_body, false);
        let saved_frame = self.frame_pushed;
        let saved_frame_n = self.frame_n;
        let saved_frame_names = std::mem::take(&mut self.frame_names);
        let saved_framed = std::mem::take(&mut self.framed_slots);
        let saved_borrowed = std::mem::take(&mut self.borrowed_params);
        let saved_moved = std::mem::take(&mut self.moved_slots);
        let saved_frozen = std::mem::take(&mut self.frozen_params);
        let saved_ret = self.current_ret_repr;
        self.current_ret_repr = abi.1;
        // the params' scope, released on every exit. An `own` param and
        // a param the body rebinds, moves or deletes own their slot
        // (retained on entry: the caller keeps its reference); any other
        // boxed param is a borrow of the caller's — zero-cost. A raw
        // param is a plain register value. `drop(own self)` runs inside
        // the destruction of `self` (the count is pinned): its `self` is
        // a borrow.
        self.drop_scopes.push(DropScope::new(&f.body.drops, 0));
        self.pending_temps.clear();
        self.frame_pushed = false;
        self.frame_n = 0;
        let mut rebound: HashSet<String> = HashSet::new();
        rebound_names(&f.body, &mut rebound);
        {
            let mut bound = rebound.clone();
            bound_names(&f.body, &mut bound);
            for p in &f.params {
                let name = match &p.kind {
                    ParamKind::Normal { name, ty, .. } if !matches!(ty, Some(crate::ast::TypeExpr::MutRef(_) | crate::ast::TypeExpr::Own(_))) => name.as_str(),
                    ParamKind::SelfRef => "self",
                    _ => continue,
                };
                if !bound.contains(name) {
                    self.frozen_params.insert(name.to_string());
                }
            }
        }
        let own_flags = self.own_params.get(&func_id.as_u32()).cloned().unwrap_or_default();
        // push a panic frame when a value the function owns can run a
        // `drop` (frame_plan): pat_panic_msg walks the frames; a function
        // of plain values calls nothing
        let (frame_names, needs_frame) = self.frame_plan(f, &own_flags, &rebound, mut_ref_by_addr);
        self.self_can_drop = None;
        self.frame_names = frame_names;
        if needs_frame {
            let frame_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, PANIC_FRAME_BYTES, 3));
            let frame_addr = builder.ins().stack_addr(self.pointer_type, frame_slot, 0);
            self.call_rt(&mut builder, self.rt.frame_push, &[frame_addr])?;
            self.frame_pushed = true;
            self.frame_n = 0;
            self.temps.entry = Some(builder.entry_len());
        }
        for (pi, p) in f.params.iter().enumerate() {
            match &p.kind {
                ParamKind::Normal { name, ty, .. } => {
                    let v = param_iter.next().ok_or("missing param value")?;
                    let repr = repr_iter.next().unwrap_or(Repr::Boxed);
                    if mut_ref_by_addr && matches!(ty, Some(crate::ast::TypeExpr::MutRef(_))) {
                        // a lifted try-body `var T` param: the value is
                        // the address of the caller's slot — the variable
                        // is indirect
                        let pointee = lifted_indirect.get(name).copied().unwrap_or(Repr::Boxed);
                        self.indirect.insert(name.clone(), (v, pointee));
                    } else if let Some(pointee) = repr.pointee() {
                        // the caller's place (a `var` parameter the body
                        // may give a new value)
                        self.indirect.insert(name.clone(), (v, pointee));
                        self.borrowed_params.insert(name.clone());
                    } else if let Repr::Enum(id) = repr {
                        // the caller's aggregate: copied into the param's
                        // slot, a borrow (retained when the body owns it);
                        // a class by value's is used in place (a `var`
                        // parameter writes the caller's)
                        let owns = matches!(ty, Some(crate::ast::TypeExpr::Own(_))) || rebound.contains(name);
                        // a `var` parameter is the caller's place (its
                        // methods and the lowering's assignments write it:
                        // `o.take()`)
                        let var = matches!(ty, Some(crate::ast::TypeExpr::MutRef(_)));
                        if var || (!owns && self.layout(id).class) {
                            self.indirect.insert(name.clone(), (v, repr));
                            self.borrowed_params.insert(name.clone());
                        } else if owns {
                            self.bind_agg(&mut builder, name, id, v, false, &mut vars)?;
                        } else {
                            let slot = self.agg_slot(&mut builder, id);
                            let dst = builder.ins().stack_addr(self.pointer_type, slot, 0);
                            self.agg_copy(&mut builder, id, v, dst);
                            vars.insert(name.clone(), VarSlot { slot, repr, var: None });
                            self.borrowed_params.insert(name.clone());
                        }
                    } else if repr == Repr::Boxed {
                        let is_own = own_flags.get(pi).copied().unwrap_or(false);
                        let owns = is_own || rebound.contains(name);
                        // an `own` parameter takes the caller's reference:
                        // no retain on entry (the caller hands it over and
                        // does not release it after the call); a rebound
                        // borrow keeps its own copy
                        let v = if owns && !is_own { self.retain(&mut builder, v)? } else { v };
                        // a borrowed parameter is never dropped: a variable
                        let vs = if owns { Self::new_var_slot(&mut builder, Repr::Boxed) } else { Self::new_var_reg(&mut builder, Repr::Boxed) };
                        self.slot_store(&mut builder, vs, v);
                        vars.insert(name.clone(), vs);
                        if owns {
                            self.register_drop(&mut builder, name, vs.slot)?;
                        } else {
                            self.borrowed_params.insert(name.clone());
                        }
                    } else {
                        let vs = Self::new_var_slot(&mut builder, repr);
                        self.slot_store(&mut builder, vs, v);
                        vars.insert(name.clone(), vs);
                    }
                }
                // `self` / `var self` / `own self`: the receiver, passed as
                // the first argument
                ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                    let v = param_iter.next().ok_or("missing param value")?;
                    // an enum's receiver by layout: the caller's aggregate,
                    // copied into a slot (a borrow)
                    let self_repr = repr_iter.next();
                    // `var self` the body may give a new value: the
                    // receiver's place
                    if let Some(pointee) = self_repr.and_then(|r| r.pointee()) {
                        self.indirect.insert("self".to_string(), (v, pointee));
                        self.borrowed_params.insert("self".to_string());
                        continue;
                    }
                    if let Some(Repr::Enum(id)) = self_repr {
                        // a class by value's: in place (`var self` writes
                        // the caller's, an assignment of it too)
                        if (!rebound.contains("self") || matches!(p.kind, ParamKind::SelfMut)) && self.layout(id).class {
                            self.indirect.insert("self".to_string(), (v, Repr::Enum(id)));
                            self.borrowed_params.insert("self".to_string());
                            continue;
                        }
                        if rebound.contains("self") {
                            self.bind_agg(&mut builder, "self", id, v, false, &mut vars)?;
                        } else {
                            let slot = self.agg_slot(&mut builder, id);
                            let dst = builder.ins().stack_addr(self.pointer_type, slot, 0);
                            self.agg_copy(&mut builder, id, v, dst);
                            vars.insert("self".to_string(), VarSlot { slot, repr: Repr::Enum(id), var: None });
                            self.borrowed_params.insert("self".to_string());
                        }
                        continue;
                    }
                    let self_own = own_flags.get(pi).copied().unwrap_or(false);
                    let owns = self_own || rebound.contains("self");
                    // an `own self` receiver takes the caller's reference
                    let v = if owns && !self_own { self.retain(&mut builder, v)? } else { v };
                    let vs = if owns { Self::new_var_slot(&mut builder, Repr::Boxed) } else { Self::new_var_reg(&mut builder, Repr::Boxed) };
                    self.slot_store(&mut builder, vs, v);
                    vars.insert("self".to_string(), vs);
                    if owns {
                        self.register_drop(&mut builder, "self", vs.slot)?;
                    } else {
                        self.borrowed_params.insert("self".to_string());
                    }
                }
            }
        }
        let mut terminated = false;
        let mut loops: Vec<(Block, Block)> = Vec::new();
        self.try_frames.clear();
        self.current_returns_result = returns_result;
        self.lower_block(&mut builder, &f.body, &mut vars, &mut terminated, &mut loops)?;
        if !terminated && returns_result && matches!(abi.1, Repr::Enum(_)) {
            // falling off the end of a throwing function whose error
            // channel is by layout: Ok(none) in the caller's aggregate
            self.emit_drops_all(&mut builder)?;
            let Repr::Enum(id) = abi.1 else { unreachable!() };
            let none = if self.layout(id).field("Ok", 0).unwrap_or(Repr::Boxed) == Repr::Boxed {
                self.call_rt1(&mut builder, self.rt.box_none, &[])?
            } else {
                builder.ins().iconst(types::I64, 0)
            };
            self.return_ok_agg(&mut builder, id, none)?;
        } else if !terminated {
            // falling off the end: release the owned params, then a
            // Result-returning function returns Ok(none), a boxed one
            // none, a raw one zero (the checker guarantees a typed
            // function returns a value)
            self.emit_drops_all(&mut builder)?;
            let v = if abi.1 == Repr::Boxed && self.void_fn {
                builder.ins().iconst(types::I64, 0)
            } else if abi.1 == Repr::Boxed {
                let none = self.call_rt1(&mut builder, self.rt.box_none, &[])?;
                if returns_result {
                    self.call_rt1(&mut builder, self.rt.result_ok, &[none])?
                } else {
                    none
                }
            } else if let (Repr::Enum(id), Some(out)) = (abi.1, self.current_out) {
                self.agg_zero(&mut builder, id, out);
                out
            } else {
                Self::zero_of(&mut builder, abi.1)
            };
            builder.ins().return_(&[v]);
        }
        self.register_temps(&mut builder)?;
        self.current_out = saved_out;
        self.drop_scopes = saved_scopes;
        self.pending_temps = saved_pending;
        self.temps = saved_temps;
        self.top_body = saved_top_body;
        self.frame_pushed = saved_frame;
        self.frame_n = saved_frame_n;
        self.frame_names = saved_frame_names;
        self.framed_slots = saved_framed;
        self.borrowed_params = saved_borrowed;
        self.moved_slots = saved_moved;
        self.frozen_params = saved_frozen;
        self.current_ret_repr = saved_ret;
        builder.seal_all_blocks();
        builder.finalize(());
        self.finish_function(func_id, ctx)
    }

    /// Define a built function, the runtime library's calls inlined into
    /// it; while the library is compiled, keep its body for later.
    fn finish_function(&mut self, func_id: FuncId, mut ctx: Context) -> Result<(), String> {
        if let Some(pending) = &mut self.library_pending {
            let slow = self.library_slow.contains(&func_id.as_u32());
            self.library_bodies.insert(func_id.as_u32(), slow);
            // the common case of the library's operations inlined into
            // its callers (a slow path stays out of line, and a domain
            // module's large function: inlined into one another, std.plot's
            // made a 3 MB wasm object that took 7 minutes to compile)
            let capped = self.library_capped.contains(&func_id.as_u32()) && ctx.func.inst_count() > INLINE_CAP;
            ctx.func.inline = !slow && !capped;
            pending.push((func_id, ctx));
            return Ok(());
        }
        self.inline_library(&mut ctx)?;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(())
    }

    /// Inline the runtime library's calls in a function (theirs too).
    fn inline_library(&self, ctx: &mut Context) -> Result<(), String> {
        if self.library_bodies.is_empty() {
            return Ok(());
        }
        // the translator inlines (Cranelift's inliner over its IR)
        let _ = ctx;
        Ok(())
    }

    /// The value a never-reached return hands back (after a boundary
    /// report or a panic): none for a boxed result, zero for a raw one
    /// — the function's signature must be honored even on a dead path.
    fn dead_return(&mut self, builder: &mut FunctionBuilder) -> Result<Value, String> {
        if self.current_ret_repr == Repr::Boxed {
            return self.call_rt1(builder, self.rt.box_none, &[]);
        }
        Ok(Self::zero_of(builder, self.current_ret_repr))
    }

    /// The zero value of a raw representation.
    fn zero_of(builder: &mut FunctionBuilder, repr: Repr) -> Value {
        match repr {
            Repr::Float => builder.ins().f64const(0.0),
            Repr::Bool => builder.ins().iconst(types::I8, 0),
            _ => builder.ins().iconst(types::I64, 0),
        }
    }

    /// A method trampoline: `Class__method__t(self, args, nargs)` unpacks
    /// the (boxed) argument array into the method's typed ABI and calls
    /// `Class__method(self, args...)`. `wraps_ok`: a method call
    /// uniformly returns a Result (the call site unwrap-or-propagates)
    /// — a non-throwing method's raw return is boxed and wrapped in Ok
    /// here; a throwing method already returns a Result.
    fn lower_method_trampoline(
        &mut self,
        f: &MirFunc,
        tramp_name: &str,
        method_fid: FuncId,
        wraps_ok: bool,
        abi: &(Vec<Repr>, Repr),
    ) -> Result<FuncId, String> {
        let mut sig = self.module.make_signature();
        sig.params.push(AbiParam::new(types::I64)); // self
        sig.params.push(AbiParam::new(types::I64).pointer()); // args (Slot *)
        sig.params.push(AbiParam::new(types::I64)); // nargs
        sig.returns.push(AbiParam::new(types::I64));
        let func_id = self
            .module
            .declare_function(tramp_name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let params: Vec<Value> = builder.block_params(entry).to_vec();
        let args_ptr = params[1];
        let mut aggs = Vec::new();
        // the receiver: a dynamic call gives no place for a new `self`
        // (its slot let go after the call)
        let recv_repr = abi.0.first().copied().unwrap_or(Repr::Boxed);
        let mut recv_slot = None;
        let recv = if let Some(pointee) = recv_repr.pointee() {
            let a = self.tramp_addr_arg(&mut builder, params[0], pointee)?;
            recv_slot = Some(a);
            a
        } else {
            self.tramp_arg(&mut builder, params[0], recv_repr, &mut aggs)?
        };
        let mut call_args = vec![recv];
        let var_params = self.var_params.get(&method_fid.as_u32()).cloned().unwrap_or_default();
        let mut backs = Vec::new();
        for i in 0..f.params.len().saturating_sub(1) {
            let v = builder
                .ins()
                .load(types::I64, MemFlagsData::new(), args_ptr, (i * 8) as i32);
            let repr = abi.0.get(i + 1).copied().unwrap_or(Repr::Boxed);
            let is_var = var_params.get(i + 1).copied().unwrap_or(false);
            let v = self.tramp_param(&mut builder, v, repr, is_var, i, &mut aggs, &mut backs)?;
            call_args.push(v);
        }
        self.tramp_out(&mut builder, abi.1, &mut call_args);
        let func_ref = self.module.declare_func_in_func(method_fid, builder.func);
        let call = builder.ins().call(func_ref, &call_args);
        let result = builder
            .inst_results(call)
            .first()
            .copied()
            .ok_or("method call returned nothing")?;
        for back in backs {
            self.tramp_back(&mut builder, back, args_ptr, params[2])?;
        }
        if let Some(a) = recv_slot {
            // a `var self` the body gave a new value: hand it back in the
            // extra argument slot (one past the last parameter, at
            // (params-1)*8) when the caller asked (bit 41 of nargs — the
            // call site allocated the extra slot); the call site writes it
            // to the receiver's place
            let flag = builder.ins().ushr_imm(params[2], 41);
            let flag = builder.ins().band_imm(flag, 1);
            let off = ((f.params.len().saturating_sub(1)) * 8) as i32;
            let (yes_b, no_b, end_b) = (builder.create_block(), builder.create_block(), builder.create_block());
            builder.ins().brif(flag, yes_b, &[], no_b, &[]);
            builder.switch_to_block(yes_b);
            builder.seal_block(yes_b);
            let new = builder.ins().load(types::I64, MemFlagsData::new(), a, 0);
            let changed = builder.ins().icmp(IntCC::NotEqual, new, params[0]);
            let (give_b, keep_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(changed, give_b, &[], keep_b, &[]);
            builder.switch_to_block(give_b);
            builder.seal_block(give_b);
            builder.ins().store(MemFlagsData::new(), new, args_ptr, off);
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(keep_b);
            builder.seal_block(keep_b);
            self.release(&mut builder, new)?;
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(no_b);
            builder.seal_block(no_b);
            let b = builder.ins().load(types::I64, MemFlagsData::new(), a, 0);
            self.release(&mut builder, b)?;
            builder.ins().jump(end_b, &[]);
            builder.switch_to_block(end_b);
            builder.seal_block(end_b);
        }
        for (id, addr) in aggs {
            self.agg_release(&mut builder, id, addr)?;
        }
        let result = if wraps_ok {
            let boxed = self.tramp_result(&mut builder, result, abi.1)?;
            self.call_rt1(&mut builder, self.rt.result_ok, &[boxed])?
        } else {
            // a throwing callee's Result: a box at the dynamic edge
            self.tramp_result(&mut builder, result, abi.1)?
        };
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(func_id)
    }

    /// A lambda trampoline: `__lambda_N__t(caps, args, nargs)` unpacks
    /// the captured values and the call arguments into the lifted
    /// function's typed ABI and calls `__lambda_N(caps..., args...)`.
    /// `n_total` is the lifted function's total param count (captures +
    /// lambda params). `wraps_ok`: a closure call uniformly returns a
    /// Result (the call site unwrap-or-propagates) — a non-throwing
    /// target's raw return is boxed and wrapped in Ok here; a throwing
    /// target already returns a Result.
    fn lower_lambda_trampoline(
        &mut self,
        tramp_name: &str,
        lambda_fid: FuncId,
        n_captures: usize,
        n_total: usize,
        wraps_ok: bool,
        abi: &(Vec<Repr>, Repr),
    ) -> Result<FuncId, String> {
        let mut sig = self.module.make_signature();
        sig.params.push(AbiParam::new(types::I64).pointer()); // caps (Slot *)
        sig.params.push(AbiParam::new(types::I64).pointer()); // args (Slot *)
        sig.params.push(AbiParam::new(types::I64)); // nargs
        sig.returns.push(AbiParam::new(types::I64));
        let func_id = self
            .module
            .declare_function(tramp_name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let params: Vec<Value> = builder.block_params(entry).to_vec();
        let caps_ptr = params[0];
        let args_ptr = params[1];
        let mut call_args = Vec::new();
        let mut aggs = Vec::new();
        for i in 0..n_captures {
            let v = builder
                .ins()
                .load(types::I64, MemFlagsData::new(), caps_ptr, (i * 8) as i32);
            let repr = abi.0.get(i).copied().unwrap_or(Repr::Boxed);
            let v = self.tramp_arg(&mut builder, v, repr, &mut aggs)?;
            call_args.push(v);
        }
        let var_params = self.var_params.get(&lambda_fid.as_u32()).cloned().unwrap_or_default();
        let own_params = self.own_params.get(&lambda_fid.as_u32()).cloned().unwrap_or_default();
        let mut backs = Vec::new();
        for i in 0..n_total.saturating_sub(n_captures) {
            let v = builder
                .ins()
                .load(types::I64, MemFlagsData::new(), args_ptr, (i * 8) as i32);
            let repr = abi.0.get(n_captures + i).copied().unwrap_or(Repr::Boxed);
            let is_var = var_params.get(n_captures + i).copied().unwrap_or(false);
            if self.tramp_hands_over && own_params.get(n_captures + i).copied().unwrap_or(false) && repr == Repr::Boxed {
                // the call takes the future's reference: the future no
                // longer holds the value (its drop is the callee's)
                let zero = builder.ins().iconst(types::I64, 0);
                builder.ins().store(MemFlagsData::new(), zero, args_ptr, (i * 8) as i32);
            }
            let v = self.tramp_param(&mut builder, v, repr, is_var, i, &mut aggs, &mut backs)?;
            call_args.push(v);
        }
        self.tramp_out(&mut builder, abi.1, &mut call_args);
        let func_ref = self.module.declare_func_in_func(lambda_fid, builder.func);
        let call = builder.ins().call(func_ref, &call_args);
        let result = builder
            .inst_results(call)
            .first()
            .copied()
            .ok_or("lambda call returned nothing")?;
        for back in backs {
            self.tramp_back(&mut builder, back, args_ptr, params[2])?;
        }
        for (id, addr) in aggs {
            self.agg_release(&mut builder, id, addr)?;
        }
        let result = if wraps_ok {
            let boxed = self.tramp_result(&mut builder, result, abi.1)?;
            self.call_rt1(&mut builder, self.rt.result_ok, &[boxed])?
        } else {
            // a throwing callee's Result: a box at the dynamic edge
            self.tramp_result(&mut builder, result, abi.1)?
        };
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(func_id)
    }

    /// An operator impl's wrapper for the runtime's dispatch: two boxed
    /// operands in, a Result box out (a plain impl's value wrapped in Ok).
    fn lower_operator_wrapper(&mut self, name: &str, impl_fid: FuncId, throws: bool, abi: &(Vec<Repr>, Repr)) -> Result<FuncId, String> {
        let mut sig = self.module.make_signature();
        sig.params.push(AbiParam::new(types::I64));
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let func_id = self.module.declare_function(name, Linkage::Export, &sig).map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let ps: Vec<Value> = builder.block_params(entry).to_vec();
        let mut call_args = Vec::new();
        let mut aggs = Vec::new();
        for (i, &p) in ps.iter().enumerate() {
            let v = self.tramp_arg(&mut builder, p, abi.0.get(i).copied().unwrap_or(Repr::Boxed), &mut aggs)?;
            call_args.push(v);
        }
        self.tramp_out(&mut builder, abi.1, &mut call_args);
        let func_ref = self.module.declare_func_in_func(impl_fid, builder.func);
        let call = builder.ins().call(func_ref, &call_args);
        let result = builder.inst_results(call).first().copied().ok_or("operator call returned nothing")?;
        for (id, addr) in aggs {
            self.agg_release(&mut builder, id, addr)?;
        }
        let boxed = self.tramp_result(&mut builder, result, abi.1)?;
        let out = if throws { boxed } else { self.call_rt1(&mut builder, self.rt.result_ok, &[boxed])? };
        builder.ins().return_(&[out]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(func_id)
    }

    /// `l op r` when the left operand's static type implements `op`: a
    /// direct call of the impl at its typed ABI (`!=` as the negation of
    /// `==` when only that is implemented).
    fn user_operator(&mut self, builder: &mut FunctionBuilder, symbol: &str, l: &crate::mir::MirExpr, r: &crate::mir::MirExpr, vars: &Vars) -> Result<Option<TV>, String> {
        let Some(tn) = self.static_type_name(l) else { return Ok(None) };
        let (found, negate) = match self.operator_fids.get(&(tn.clone(), symbol.to_string())).cloned() {
            Some(e) => (e, false),
            None if symbol == "!=" => match self.operator_fids.get(&(tn, "==".to_string())).cloned() {
                Some(e) => (e, true),
                None => return Ok(None),
            },
            None => return Ok(None),
        };
        let (fid, abi, throws) = found;
        if abi.0.len() != 2 {
            return Ok(None);
        }
        let result = self.call_typed(builder, fid, &abi, &[], &[l.clone(), r.clone()], vars)?;
        let tv = if throws {
            Self::boxed(self.lower_unwrap_or_propagate(builder, result)?)
        } else {
            TV { v: result, repr: abi.1 }
        };
        if !negate {
            return Ok(Some(tv));
        }
        let owned = tv.repr == Repr::Boxed;
        let b = self.tv_to_raw(builder, tv, owned, Repr::Bool)?;
        let one = builder.ins().iconst(types::I8, 1);
        Ok(Some(TV { v: builder.ins().bxor(b, one), repr: Repr::Bool }))
    }

    /// A function value's typed entry, `name__d(caps, args...)`: the
    /// captures taken from the closure's boxes, the arguments at the
    /// target's representations, the result as the Result layout of its
    /// value (a throwing target's own; a plain one's wrapped in Ok), so a
    /// call site of the matching ABI key calls it without boxing.
    fn direct_entry(&mut self, name: &str, target: FuncId, n_captures: usize, abi: &(Vec<Repr>, Repr), throws: bool) -> Result<Option<(FuncId, i64)>, String> {
        if let Some(d) = self.fn_directs.get(name) {
            return Ok(*d);
        }
        // a place's address has no typed entry: the runtime's call
        if abi.0.iter().any(|r| matches!(r, Repr::Addr(_))) {
            self.fn_directs.insert(name.to_string(), None);
            return Ok(None);
        }
        let rid = if throws {
            match abi.1 {
                Repr::Enum(id) if self.layout(id).enum_name == "Result" => id,
                _ => {
                    self.fn_directs.insert(name.to_string(), None);
                    return Ok(None);
                }
            }
        } else {
            let ok = if abi.1.is_raw() { abi.1 } else { Repr::Boxed };
            self.layouts.borrow_mut().result_of_field(ok)
        };
        let params: Vec<Repr> = abi.0.get(n_captures..).unwrap_or(&[]).to_vec();
        let key = crate::codegen::abi_key(&params, Repr::Enum(rid), &|id| format!("{:?}", self.layout(id)));
        let mut entry_params = vec![Repr::Int];
        entry_params.extend(params.iter().copied());
        let sig = self.abi_signature(&(entry_params, Repr::Enum(rid)));
        let func_id = self.module.declare_function(&format!("{}__d", name), Linkage::Export, &sig).map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let ps: Vec<Value> = builder.block_params(entry).to_vec();
        let (caps_ptr, out) = (ps[0], ps[ps.len() - 1]);
        let mut call_args = Vec::new();
        let mut aggs = Vec::new();
        for i in 0..n_captures {
            let v = builder.ins().load(types::I64, MemFlagsData::new(), caps_ptr, (i * 8) as i32);
            let v = self.tramp_arg(&mut builder, v, abi.0[i], &mut aggs)?;
            call_args.push(v);
        }
        call_args.extend(ps[1..1 + params.len()].iter().copied());
        if throws {
            call_args.push(out);
        } else {
            self.tramp_out(&mut builder, abi.1, &mut call_args);
        }
        let func_ref = self.module.declare_func_in_func(target, builder.func);
        let call = builder.ins().call(func_ref, &call_args);
        let result = builder.inst_results(call).first().copied().ok_or("call returned nothing")?;
        for (id, addr) in aggs {
            self.agg_release(&mut builder, id, addr)?;
        }
        if !throws {
            // Ok(the value): it moves into the Result's word
            self.agg_zero(&mut builder, rid, out);
            let tag = builder.ins().iconst(types::I64, self.layout(rid).tag_of("Ok").unwrap_or(0));
            self.agg_set_tag(&mut builder, rid, out, tag);
            let w = match abi.1 {
                Repr::Enum(id) => self.agg_into_box(&mut builder, id, result)?,
                Repr::Boxed => result,
                r => Self::raw_bits(&mut builder, TV { v: result, repr: r }),
            };
            self.agg_set_word(&mut builder, rid, out, 0, w);
        }
        builder.ins().return_(&[out]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        let d = Some((func_id, key));
        self.fn_directs.insert(name.to_string(), d);
        Ok(d)
    }

    /// A call of a function value of a known static type: the arguments
    /// at the representations its type gives; when the closure's typed
    /// entry has that ABI's key, a direct call of it, else the runtime's
    /// call (the arguments boxed, the Result box taken apart). Either way
    /// a Result layout, unwrapped or propagated. None when the type is
    /// not a known function type.
    fn call_value_typed(&mut self, builder: &mut FunctionBuilder, fv: Value, fty: Option<&crate::check::Type>, args: &[crate::mir::MirExpr], vars: &Vars) -> Result<Option<TV>, String> {
        use crate::check::Type;
        let Some(Type::Function(ps, r)) = fty.map(crate::codegen::strip_qual) else { return Ok(None) };
        if ps.len() != args.len() || !ps.iter().all(crate::mir::is_concrete) || !crate::mir::is_concrete(r) {
            return Ok(None);
        }
        let reprs: Vec<Repr> = ps
            .iter()
            .map(|t| match self.layouts.borrow_mut().of(t) {
                Some(id) => Repr::Enum(id),
                None => crate::codegen::repr_of_type_expr(&Some(crate::mir::type_expr_of(crate::codegen::strip_qual(t)))),
            })
            .collect();
        let rid = match self.layouts.borrow_mut().of(&Type::Result(r.clone(), Box::new(Type::Error(String::new())))) {
            Some(id) => id,
            None => return Ok(None),
        };
        let key = crate::codegen::abi_key(&reprs, Repr::Enum(rid), &|id| format!("{:?}", self.layout(id)));
        // the arguments, once (a list's element by its list and index: a
        // `var` parameter's new value is written back there)
        let (sargs, vars2, stable_rel) = self.stable_args(builder, args, vars)?;
        let (args, vars) = (sargs.as_slice(), &vars2);
        let mut argv = Vec::new();
        let mut temps = Vec::new();
        let mut aggs = Vec::new();
        let mut write_backs = Vec::new();
        for (a, &rp) in args.iter().zip(reprs.iter()) {
            match rp {
                Repr::Boxed => {
                    let (v, rel) = self.lower_boxed(builder, a, vars)?;
                    if rel {
                        self.push_temp(builder, &mut temps, v, a)?;
                    }
                    argv.push(v);
                }
                Repr::Enum(id) if self.layout(id).class => {
                    let (addr, rel) = self.class_place(builder, a, id, vars)?;
                    for v in rel {
                        self.push_temp(builder, &mut temps, v, a)?;
                    }
                    argv.push(addr);
                }
                // an enum from a place held in a box: stored back after
                // the call (the function type does not say whether the
                // parameter is `var`)
                Repr::Enum(id) if Self::boxed_place(a) => {
                    let wb = self.write_back_arg(builder, a, Repr::Enum(id), vars)?;
                    argv.push(builder.ins().stack_addr(self.pointer_type, wb.slot, 0));
                    write_backs.push(wb);
                }
                Repr::Enum(id) => {
                    let (addr, owned) = self.lower_agg(builder, a, id, vars)?;
                    if owned {
                        let words = self.cover_agg(builder, id, addr, a)?;
                        aggs.push((id, addr, words));
                    }
                    argv.push(addr);
                }
                want => argv.push(self.lower_as(builder, a, want, vars)?),
            }
        }
        let cd = builder.ins().load(types::I64, MemFlagsData::new(), fv, 16);
        let sig_w = builder.ins().load(types::I64, MemFlagsData::new(), cd, 40);
        let hit = builder.ins().icmp_imm(IntCC::Equal, sig_w, key);
        let (direct_b, slow_b, merge_b) = (builder.create_block(), builder.create_block(), builder.create_block());
        builder.append_block_param(merge_b, self.pointer_type);
        builder.ins().brif(hit, direct_b, &[], slow_b, &[]);
        // the typed entry
        builder.switch_to_block(direct_b);
        builder.seal_block(direct_b);
        let entry = builder.ins().load(types::I64, MemFlagsData::new(), cd, 32);
        let caps = builder.ins().load(types::I64, MemFlagsData::new(), cd, 8);
        let mut entry_params = vec![Repr::Int];
        entry_params.extend(reprs.iter().copied());
        let sig = self.abi_signature(&(entry_params, Repr::Enum(rid)));
        let sig_ref = builder.import_signature(sig);
        let slot = self.agg_slot(builder, rid);
        let out = builder.ins().stack_addr(self.pointer_type, slot, 0);
        let mut dargs = vec![caps];
        dargs.extend(argv.iter().copied());
        dargs.push(out);
        let call = builder.ins().call_indirect(sig_ref, entry, &dargs);
        let addr = builder.inst_results(call)[0];
        builder.ins().jump(merge_b, &[BlockArg::Value(addr)]);
        // the runtime's call: the arguments boxed
        builder.switch_to_block(slow_b);
        builder.seal_block(slow_b);
        let arr_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8 * args.len().max(1) as u32, 3));
        let mut fresh = Vec::new();
        for (i, (&v, &rp)) in argv.iter().zip(reprs.iter()).enumerate() {
            let b = match rp {
                Repr::Boxed => v,
                Repr::Enum(id) => {
                    let b = self.agg_to_box(builder, id, v)?;
                    fresh.push(b);
                    b
                }
                r => {
                    let b = self.box_raw(builder, TV { v, repr: r })?;
                    fresh.push(b);
                    b
                }
            };
            builder.ins().stack_store(self.pointer_type, b, arr_slot, (i * 8) as i32);
        }
        let arr = builder.ins().stack_addr(self.pointer_type, arr_slot, 0);
        let before = self.arg_words(builder, arr, args.len());
        let n = self.nargs_taking_back(builder, args.len());
        let rb = self.call_rt1(builder, self.rt.call_closure, &[fv, arr, n])?;
        // a `var` parameter's new value: an enum's into its aggregate (the
        // argument's, or the one written back to its place), another into
        // the argument's place
        let mut plain = Vec::new();
        for (i, (&v, &rp)) in argv.iter().zip(reprs.iter()).enumerate() {
            match rp {
                Repr::Enum(id) if !self.layout(id).class => {
                    let now = builder.ins().load(types::I64, MemFlagsData::new(), arr, (i * 8) as i32);
                    let changed = builder.ins().icmp(IntCC::NotEqual, now, before[i]);
                    let (yes_b, end_b) = (builder.create_block(), builder.create_block());
                    builder.ins().brif(changed, yes_b, &[], end_b, &[]);
                    builder.switch_to_block(yes_b);
                    builder.seal_block(yes_b);
                    self.agg_release(builder, id, v)?;
                    let fresh_agg = self.box_to_agg(builder, id, now)?;
                    self.agg_copy(builder, id, fresh_agg, v);
                    self.release(builder, now)?;
                    builder.ins().jump(end_b, &[]);
                    builder.switch_to_block(end_b);
                    builder.seal_block(end_b);
                    plain.push(crate::mir::MirExpr { kind: MirExprKind::None, ty: None, span: args[i].span });
                }
                Repr::Enum(_) => plain.push(crate::mir::MirExpr { kind: MirExprKind::None, ty: None, span: args[i].span }),
                _ => plain.push(args[i].clone()),
            }
        }
        self.args_taken_back(builder, &plain, arr, &before, vars)?;
        // a class by value's box: what the callee wrote (a `var`
        // parameter) copied back to the argument's words
        for (i, (&v, &rp)) in argv.iter().zip(reprs.iter()).enumerate() {
            if let Repr::Enum(id) = rp {
                if self.layout(id).class {
                    let b = builder.ins().stack_load(self.pointer_type, types::I64, arr_slot, (i * 8) as i32);
                    let words = self.field_slot_addr(builder, b, 0);
                    self.agg_copy(builder, id, words, v);
                }
            }
        }
        self.release_all(builder, &fresh)?;
        let addr = self.box_to_agg(builder, rid, rb)?;
        self.release(builder, rb)?;
        builder.ins().jump(merge_b, &[BlockArg::Value(addr)]);
        builder.switch_to_block(merge_b);
        builder.seal_block(merge_b);
        let addr = builder.block_params(merge_b)[0];
        for wb in write_backs {
            self.finish_write_back(builder, wb, vars)?;
        }
        self.release_all(builder, &temps)?;
        for (id, a, words) in aggs {
            self.uncover_all(builder, &words);
            self.agg_release(builder, id, a)?;
        }
        self.release_all(builder, &stable_rel)?;
        Ok(Some(self.unwrap_agg_or_propagate(builder, rid, addr)?))
    }

    /// The typed entry's address and ABI key for a closure under
    /// construction (0 and 0 when it has none).
    fn direct_entry_words(&mut self, builder: &mut FunctionBuilder, name: &str, n_captures: usize) -> Result<(Value, Value), String> {
        let found = match (self.funcs.get(name).copied(), self.func_sigs.get(name).cloned()) {
            (Some(fid), Some(abi)) => {
                let throws = self.func_throws.get(name).copied().unwrap_or(false);
                self.direct_entry(name, fid, n_captures, &abi, throws)?
            }
            _ => None,
        };
        Ok(match found {
            Some((fid, key)) => {
                let func_ref = self.module.declare_func_in_func(fid, builder.func);
                (builder.ins().func_addr(self.pointer_type, func_ref), builder.ins().iconst(types::I64, key))
            }
            None => (builder.ins().iconst(self.pointer_type, 0), builder.ins().iconst(types::I64, 0)),
        })
    }

    /// Compile the methods (`def`) and trait operators (`operator` with
    /// `@trait`) of a class or enum body, and record them for
    /// registration at the start of pat_main.
    fn lower_type_methods(&mut self, type_name: &str, methods: &[MirStmt]) -> Result<(), String> {
        for m in methods {
            match &m.kind {
                MirStmtKind::FuncDef(mf) => {
                    let clif_name = format!("{}__{}", type_name, mf.name);
                    // the method's typed ABI (an enum's self by layout, a
                    // class's boxed; a throwing method returns a Result):
                    // its body uses it, its trampoline converts from the
                    // boxed call
                    let (fid, abi, _) = match self.method_fids.get(&(type_name.to_string(), mf.name.clone())).cloned() {
                        Some(entry) => entry,
                        None => {
                            let abi = self.method_abi(type_name, mf, !mf.throws.is_empty());
                            let fid = self.declare_function_named(mf, &clif_name, false, &abi)?;
                            self.dispatched.insert(clif_name.clone());
                            (fid, abi, !mf.throws.is_empty())
                        }
                    };
                    let tramp_name = format!("{}__{}__t", type_name, mf.name);
                    if is_compiled(mf) || self.reused.contains(&clif_name) {
                        // compiled in an earlier snippet: its trampoline too
                        let mut sig = self.module.make_signature();
                        sig.params.push(AbiParam::new(types::I64));
                        sig.params.push(AbiParam::new(types::I64).pointer());
                        sig.params.push(AbiParam::new(types::I64));
                        sig.returns.push(AbiParam::new(types::I64));
                        let tid = self.module.declare_function(&tramp_name, Linkage::Import, &sig).map_err(|e| e.to_string())?;
                        self.method_regs.push((type_name.to_string(), mf.name.clone(), tid));
                        if crate::ast::is_destructor(&mf.name, &mf.params) {
                            self.method_regs.push((type_name.to_string(), "__drop".to_string(), tid));
                        }
                        if mf.name == "fmt" && crate::ast::decorator_trait(&mf.decorators).as_deref() == Some("Display") {
                            self.display_regs.push((type_name.to_string(), tid));
                        }
                        continue;
                    }
                    let tid = self.lower_method_trampoline(mf, &tramp_name, fid, mf.throws.is_empty(), &abi)?;
                    self.method_regs.push((type_name.to_string(), mf.name.clone(), tid));
                    // the destructor, registered under the runtime's own
                    // name for it too (any other `drop` is a method)
                    if crate::ast::is_destructor(&mf.name, &mf.params) {
                        self.method_regs.push((type_name.to_string(), "__drop".to_string(), tid));
                    }
                    if mf.name == "fmt" && crate::ast::decorator_trait(&mf.decorators).as_deref() == Some("Display") {
                        self.display_regs.push((type_name.to_string(), tid));
                    }
                    // a throwing method is Result-returning (its raise
                    // becomes `return Err` — catchable at the call site,
                    // which unwraps-or-propagates); a non-throwing method
                    // keeps a raw return (its trampoline wraps it in Ok)
                    self.self_can_drop = Some(self.drop_types.can_drop(&crate::check::Type::Class(type_name.to_string(), vec![])));
                    self.define_function_named(mf, &clif_name, fid, !mf.throws.is_empty(), false, &abi)?;
                }
                MirStmtKind::OperatorDef { .. } => {
                    // `a + b` on a known type calls the impl at its typed
                    // ABI; the runtime's dispatch calls its wrapper (boxed
                    // operands, a Result box)
                    let (f, trait_name, symbol) = crate::codegen::operator_func(type_name, m)
                        .ok_or("Cranelift backend: operator without @trait not supported (first slice)")?;
                    let throws = !f.throws.is_empty();
                    let (fid, abi, _) = match self.operator_fids.get(&(type_name.to_string(), crate::codegen::operator_key(&f, &symbol))).cloned() {
                        Some(entry) => entry,
                        None => {
                            let abi = self.fn_abi(&f, throws);
                            let fid = self.declare_function_named(&f, &f.name, false, &abi)?;
                            self.dispatched.insert(f.name.clone());
                            (fid, abi, throws)
                        }
                    };
                    let wid = if self.reused.contains(&f.name) {
                        // compiled in an earlier snippet: its wrapper too
                        let mut sig = self.module.make_signature();
                        sig.params.push(AbiParam::new(types::I64));
                        sig.params.push(AbiParam::new(types::I64));
                        sig.returns.push(AbiParam::new(types::I64));
                        self.module.declare_function(&format!("{}__o", f.name), Linkage::Import, &sig).map_err(|e| e.to_string())?
                    } else {
                        self.define_function_named(&f, &f.name.clone(), fid, throws, false, &abi)?;
                        self.lower_operator_wrapper(&format!("{}__o", f.name), fid, throws, &abi)?
                    };
                    self.operator_regs.push((type_name.to_string(), trait_name, symbol, wid));
                }
                _ => {}
            }
        }
        Ok(())
    }


    /// A call to an `extern "C"` function: the arguments are passed in
    /// their C representation (a raw scalar as is; a str's bytes, a
    /// pointer out of its box — the boxes live until after the call;
    /// an `own ptr` argument is released: C owns it now), the C
    /// function is called directly, the result comes back raw.
    fn lower_extern_call(
        &mut self,
        builder: &mut FunctionBuilder,
        ef: &crate::ast::ExternFn,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<TV, String> {
        let (params, ret) = ffi_signature(ef)?;
        if args.len() != params.len() {
            return Err(format!("{}() takes {} arguments", ef.name, params.len()));
        }
        let mut cargs = Vec::new();
        let mut boxes = Vec::new();
        let nums: Vec<Option<crate::num::Num>> = ef
            .params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Normal { ty, .. } => Some(crate::codegen::num_of_type_expr(ty)),
                _ => None,
            })
            .collect();
        for ((a, k), num) in args.iter().zip(params.iter()).zip(nums.iter().chain(std::iter::repeat(&None))) {
            // a pointer C does not take, and a fixed-width number: from
            // their registers
            if *k == (FfiKind::Ptr { owned: false }) {
                cargs.push(self.lower_as(builder, a, Repr::Ptr, vars)?);
                continue;
            }
            if let Some(n) = *num {
                let v = self.lower_as(builder, a, Repr::Fix(n), vars)?;
                cargs.push(Self::num_to_ffi(builder, v, *k));
                continue;
            }
            let tv = self.lower_expr(builder, a, vars)?;
            let owned = self.owns(a, tv, vars);
            let (c, rel) = self.unbox_ffi(builder, tv, owned, *k)?;
            cargs.push(c);
            if let Some(b) = rel {
                boxes.push(b);
            }
        }
        let fid = *self.extern_ids.get(&ef.name).ok_or("undeclared extern")?;
        let func_ref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(func_ref, &cargs);
        let results = builder.inst_results(call).to_vec();
        for b in boxes {
            self.release(builder, b)?;
        }
        self.box_ffi(builder, results.first().copied(), ret, crate::codegen::num_of_type_expr(&ef.ret))
    }

    /// A fixed-width number's register (its value in 64 bits, a
    /// float32's as a double's bits) as its C value.
    fn num_to_ffi(builder: &mut FunctionBuilder, v: Value, k: FfiKind) -> Value {
        match k {
            FfiKind::Float32 => {
                let d = builder.ins().bitcast(types::F64, MemFlagsData::new(), v);
                builder.ins().fdemote(types::F32, d)
            }
            FfiKind::IntN { .. } => builder.ins().ireduce(ffi_ir_type(k), v),
            _ => v,
        }
    }

    /// A lowered value as its C representation: (the C value, a box to
    /// release after the call when one was needed).
    fn unbox_ffi(&mut self, builder: &mut FunctionBuilder, tv: TV, owned: bool, k: FfiKind) -> Result<(Value, Option<Value>), String> {
        match k {
            FfiKind::Int => Ok((self.tv_to_raw(builder, tv, owned, Repr::Int)?, None)),
            FfiKind::IntN { .. } => {
                let v = self.tv_to_raw(builder, tv, owned, Repr::Int)?;
                Ok((builder.ins().ireduce(ffi_ir_type(k), v), None))
            }
            FfiKind::Float => Ok((self.tv_to_raw(builder, tv, owned, Repr::Float)?, None)),
            FfiKind::Float32 => {
                let d = self.tv_to_raw(builder, tv, owned, Repr::Float)?;
                Ok((builder.ins().fdemote(types::F32, d), None))
            }
            FfiKind::Bool => Ok((self.tv_to_raw(builder, tv, owned, Repr::Bool)?, None)),
            FfiKind::Str => {
                let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                let c = self.call_rt1(builder, self.rt.str_cstr, &[b])?;
                Ok((c, if rel { Some(b) } else { None }))
            }
            FfiKind::Ptr { owned: false } => Ok((self.tv_to_raw(builder, tv, owned, Repr::Ptr)?, None)),
            FfiKind::Ptr { owned: true } => {
                let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                let p = self.call_rt1(builder, self.rt.unbox_ptr, &[b])?;
                self.call_rt(builder, self.rt.ptr_release, &[b])?;
                Ok((p, if rel { Some(b) } else { None }))
            }
            FfiKind::None => Ok((self.call_rt1(builder, self.rt.box_none, &[])?, None)),
        }
    }

    /// A C value as a lowered value: a scalar, a fixed-width number
    /// (`num`) and a pointer that is not owned stay in their register.
    fn box_ffi(&mut self, builder: &mut FunctionBuilder, v: Option<Value>, k: FfiKind, num: Option<crate::num::Num>) -> Result<TV, String> {
        // a fixed-width number's register: its value in 64 bits
        let repr = num.map_or(Repr::Int, Repr::Fix);
        match (k, v) {
            (FfiKind::Int, Some(v)) => Ok(TV { v, repr }),
            (FfiKind::IntN { signed, .. }, Some(v)) => {
                let w = if signed { builder.ins().sextend(types::I64, v) } else { builder.ins().uextend(types::I64, v) };
                Ok(TV { v: w, repr })
            }
            (FfiKind::Float32, Some(v)) => {
                let d = builder.ins().fpromote(types::F64, v);
                let bits = builder.ins().bitcast(types::I64, MemFlagsData::new(), d);
                Ok(TV { v: bits, repr: Repr::Fix(crate::num::Num::F32) })
            }
            (FfiKind::Float, Some(v)) => Ok(TV { v, repr: Repr::Float }),
            (FfiKind::Bool, Some(v)) => Ok(TV { v, repr: Repr::Bool }),
            (FfiKind::Str, Some(v)) => Ok(TV { v: self.call_rt1(builder, self.rt.str_from_cstr, &[v])?, repr: Repr::Boxed }),
            (FfiKind::Ptr { owned: false }, Some(v)) => Ok(TV { v, repr: Repr::Ptr }),
            (FfiKind::Ptr { owned: true }, Some(v)) => {
                let o = builder.ins().iconst(types::I64, 1);
                Ok(TV { v: self.call_rt1(builder, self.rt.box_ptr, &[v, o])?, repr: Repr::Boxed })
            }
            _ => Ok(TV { v: self.call_rt1(builder, self.rt.box_none, &[])?, repr: Repr::Boxed }),
        }
    }

    /// The C-ABI wrapper of an `export def`: `name(c args) -> c result`
    /// converts the arguments to the pat function's typed ABI, calls it
    /// (`name__pat`), converts the result. It runs the initialization
    /// first (a library's first entry may be an export), but for a target
    /// without an operating system, whose boot code does.
    fn lower_export_wrapper(&mut self, f: &MirFunc) -> Result<(), String> {
        // an ndarray crosses as its box (a pointer-sized word): the
        // caller's, borrowed for the call; a returned one is the caller's
        let mut kinds = Vec::new();
        let mut arrays = Vec::new();
        for p in &f.params {
            if let ParamKind::Normal { ty, .. } = &p.kind {
                let array = crate::ast::export_array_of(ty).is_some();
                arrays.push(array);
                kinds.push(if array {
                    FfiKind::Int
                } else {
                    crate::ast::ffi_kind_of(ty).ok_or_else(|| format!("export `{}`: a parameter type is not FFI-safe", f.name))?
                });
            }
        }
        let ret_array = crate::ast::export_array_of(&f.ret).is_some();
        let ret = if ret_array {
            FfiKind::Int
        } else {
            crate::ast::ffi_kind_of(&f.ret).ok_or_else(|| format!("export `{}`: the return type is not FFI-safe", f.name))?
        };
        let abi = self.func_sigs.get(&f.name).cloned().ok_or("undeclared export")?;
        let mut sig = self.module.make_signature();
        for k in &kinds {
            sig.params.push(AbiParam::new(ffi_ir_type(*k)));
        }
        if ret != FfiKind::None {
            // a caller may count on a narrow result's extension; the
            // parameters' is not counted on here
            sig.returns.push(ffi_abi_param(ret));
        }
        let func_id = self
            .module
            .declare_function(&crate::codegen::own_symbol(&f.name), Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let cparams: Vec<Value> = builder.block_params(entry).to_vec();
        note_function(&mut builder, f, &f.name);
        let boot_code = crate::codegen::build_ctx().boot_code;
        if !boot_code {
            self.call_rt(&mut builder, self.rt.ensure_init, &[])?;
        }
        let mut argv = Vec::new();
        let mut temps = Vec::new();
        let nums: Vec<Option<crate::num::Num>> = f
            .params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Normal { ty, .. } => Some(crate::codegen::num_of_type_expr(ty)),
                _ => None,
            })
            .collect();
        for (i, (v, k)) in cparams.iter().zip(kinds.iter()).enumerate() {
            if arrays[i] {
                if abi.0.get(i).copied().unwrap_or(Repr::Boxed) != Repr::Boxed {
                    return Err(format!("export `{}`: an ndarray parameter is not passed boxed", f.name));
                }
                argv.push(*v);
                continue;
            }
            let tv = self.box_ffi(&mut builder, Some(*v), *k, nums.get(i).copied().flatten())?;
            let want = abi.0.get(i).copied().unwrap_or(Repr::Boxed);
            if want == Repr::Boxed {
                // a fresh box (a str / ptr box, or a scalar boxed here):
                // the wrapper's to release after the call
                let (b, _) = self.tv_to_boxed(&mut builder, tv, true)?;
                self.pending_temps.push(b);
                temps.push(b);
                argv.push(b);
            } else {
                argv.push(self.tv_to_raw(&mut builder, tv, true, want)?);
            }
        }
        let fid = *self.funcs.get(&f.name).ok_or("undeclared export")?;
        let func_ref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(func_ref, &argv);
        let r = builder.inst_results(call).first().copied().ok_or("export returned nothing")?;
        for v in temps {
            self.release(&mut builder, v)?;
            self.disarm_temp(&mut builder, v);
        }
        let rtv = TV { v: r, repr: abi.1 };
        // the host may read what the call printed (wasm: nothing else
        // flushes stdio after `_start`)
        if !boot_code {
            self.call_rt(&mut builder, self.rt.export_leave, &[])?;
        }
        if ret_array {
            if rtv.repr != Repr::Boxed {
                return Err(format!("export `{}`: an ndarray result is not returned boxed", f.name));
            }
            builder.ins().return_(&[r]);
        } else if ret == FfiKind::None {
            // (nothing to release: none is immortal)
            if boot_code && crate::codegen::freestanding_noreturn(crate::codegen::export_symbol(&f.name)) {
                // C's callers have nothing after the call
                builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
            } else {
                builder.ins().return_(&[]);
            }
        } else if let Some(n) = crate::codegen::num_of_type_expr(&f.ret) {
            let v = self.tv_to_raw(&mut builder, rtv, true, Repr::Fix(n))?;
            let c = Self::num_to_ffi(&mut builder, v, ret);
            builder.ins().return_(&[c]);
        } else {
            let (c, _) = self.unbox_ffi(&mut builder, rtv, false, ret)?;
            // a returned str's bytes belong to the box: it is kept (C
            // reads them after the return); any other box is released
            if rtv.repr == Repr::Boxed && ret != FfiKind::Str {
                self.release(&mut builder, r)?;
            }
            builder.ins().return_(&[c]);
        }
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(())
    }

    /// `pat_init`: the class method and trait operator registrations,
    /// the string literals (the runtime's `pat_ensure_init` runs it once,
    /// before any pat code: from the C main, or from an exported
    /// function's wrapper; a REPL snippet's runs before the snippet).
    fn lower_pat_init(&mut self) -> Result<(), String> {
        let sig = self.module.make_signature();
        let func_id = self
            .module
            .declare_function("pat_init", Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        // first: the literals, before a registration makes a method of
        // the module reachable (a REPL session's tasks may still run)
        self.emit_str_literals(&mut builder)?;
        let literals = self.lit_order.len();
        self.emit_registrations(&mut builder)?;
        // a REPL snippet's new cells, bound before it runs
        for (name, addr, kind) in self.cell_binds.clone() {
            let name_addr = self.str_addr(&mut builder, &name)?;
            let cell = builder.ins().iconst(self.pointer_type, addr);
            let kind = builder.ins().iconst(types::I64, kind);
            self.call_rt(&mut builder, self.rt.global_cell, &[name_addr, cell, kind])?;
        }
        // pat_ptr_dbg = pat_ptr_debug_flag() (the PAT_DEBUG_PTR env var)
        if let Some(did) = self.ptr_debug {
            let gv = self.module.declare_data_in_func(did, builder.func);
            let addr = builder.ins().symbol_value(self.pointer_type, gv);
            let flag = self.call_rt1(&mut builder, self.rt.ptr_debug_flag, &[])?;
            builder.ins().store(MemFlagsData::new(), flag, addr, 0);
        }
        if self.lit_order.len() != literals {
            return Err("pat_init: a string literal declared after the literals were made".to_string());
        }
        builder.ins().return_(&[]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(())
    }

    fn lower_noop_main(&mut self) -> Result<(), String> {
        let mut sig = self.module.make_signature();
        sig.returns.push(AbiParam::new(types::I64));
        let func_id = self
            .module
            .declare_function("pat_main", Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let saved_temps = std::mem::take(&mut self.temps);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        let none = self.call_rt1(&mut builder, self.rt.box_none, &[])?;
        builder.ins().return_(&[none]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.temps = saved_temps;
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(())
    }

    /// Register every class method and trait operator (called at the
    /// start of the entry point, before any user code runs).
    fn emit_registrations(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        for (class, method, tid) in self.method_regs.clone() {
            let class_addr = self.str_addr(builder, &class)?;
            let name_addr = self.str_addr(builder, &method)?;
            let func_ref = self.module.declare_func_in_func(tid, builder.func);
            let fn_addr = builder.ins().func_addr(self.pointer_type, func_ref);
            self.call_rt(builder, self.rt.register_method, &[class_addr, name_addr, fn_addr])?;
        }
        for (class, tid) in self.display_regs.clone() {
            let class_addr = self.str_addr(builder, &class)?;
            let func_ref = self.module.declare_func_in_func(tid, builder.func);
            let fn_addr = builder.ins().func_addr(self.pointer_type, func_ref);
            self.call_rt(builder, self.rt.register_display, &[class_addr, fn_addr])?;
        }
        for (class, trait_name, symbol, fid) in self.operator_regs.clone() {
            let class_addr = self.str_addr(builder, &class)?;
            let trait_addr = self.str_addr(builder, &trait_name)?;
            let sym_addr = self.str_addr(builder, &symbol)?;
            let func_ref = self.module.declare_func_in_func(fid, builder.func);
            let fn_addr = builder.ins().func_addr(self.pointer_type, func_ref);
            self.call_rt(
                builder,
                self.rt.register_operator,
                &[class_addr, trait_addr, sym_addr, fn_addr],
            )?;
        }
        Ok(())
    }


    /// The entry point when the module has top-level statements:
    /// register every method/operator, run the top-level statements, then
    /// call the user's `main` (renamed `pat_user_main`) if defined. The
    /// wrapper returns the user's main's result (a Result when main
    /// declares `throws` — the runtime reports an escaping Err).
    fn lower_top(
        &mut self,
        symbol: &str,
        top_stmts: &[MirStmt],
        has_user_main: bool,
    ) -> Result<(), String> {
        let mut sig = self.module.make_signature();
        sig.returns.push(AbiParam::new(types::I64));
        let func_id = self
            .module
            .declare_function(symbol, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;
        let mut ctx: Context = self.module.make_context();
        ctx.func.signature = sig;
        let mut func_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let entry = builder.create_block();
        builder.switch_to_block(entry);
        builder.seal_block(entry);
        // the top-level statements
        let mut vars: Vars = HashMap::new();
        let mut terminated = false;
        let mut loops: Vec<(Block, Block)> = Vec::new();
        self.indirect.clear();
        self.current_returns_result = false;
        self.current_ret_repr = Repr::Boxed;
        self.in_top = true;
        self.top_body = true;
        self.temps = TempSlots { body: true, ..Default::default() };
        self.frame_names.clear();
        // a panic frame when a statement holds a temporary that can run a
        // `drop`: for the temporaries alone
        if self.holds_temps(top_stmts, &self.frame_names) {
            let frame_slot = builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, PANIC_FRAME_BYTES, 3));
            let frame_addr = builder.ins().stack_addr(self.pointer_type, frame_slot, 0);
            self.call_rt(&mut builder, self.rt.frame_push, &[frame_addr])?;
            self.frame_pushed = true;
            self.frame_n = 0;
            self.temps.entry = Some(builder.entry_len());
        }
        for (at, stmt) in top_stmts.iter().enumerate() {
            // a declaration that is initialised data stores nothing
            if matches!(&stmt.kind, MirStmtKind::Let { name, .. } | MirStmtKind::BorrowRef { to: name, .. } | MirStmtKind::Move { to: name, .. } if self.global_static.get(name).is_some_and(|(i, _)| *i == at)) {
                continue;
            }
            self.lower_stmt(&mut builder, stmt, &mut vars, &mut terminated, &mut loops)?;
        }
        if self.frame_pushed {
            let here = builder.current_block().ok_or("no current block")?;
            self.register_temps(&mut builder)?;
            builder.switch_to_block(here);
            if !terminated {
                self.call_rt(&mut builder, self.rt.frame_pop, &[])?;
            }
            self.frame_pushed = false;
        }
        self.temps = TempSlots::default();
        self.top_body = false;
        self.in_top = false;
        // call the user's main (if defined; its result is boxed)
        let result = if has_user_main {
            let fid = *self.funcs.get("main").ok_or("undeclared main")?;
            let func_ref = self.module.declare_func_in_func(fid, builder.func);
            let call = builder.ins().call(func_ref, &[]);
            builder
                .inst_results(call)
                .first()
                .copied()
                .ok_or("main returned nothing")?
        } else {
            self.call_rt1(&mut builder, self.rt.box_none, &[])?
        };
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(());
        self.module.define_function(func_id, &mut ctx).map_err(|e| define_error(&ctx, e))?;
        Ok(())
    }

    fn lower_block(
        &mut self,
        builder: &mut FunctionBuilder,
        block: &MirBlock,
        vars: &mut Vars,
        terminated: &mut bool,
        loops: &mut Vec<(Block, Block)>,
    ) -> Result<(), String> {
        // the block's drop scope: its owned bindings are dropped at the
        // end (reverse declaration order) on every exit path
        self.drop_scopes.push(DropScope::new(&block.drops, loops.len()));
        for stmt in &block.stmts {
            self.lower_stmt(builder, stmt, vars, terminated, loops)?;
        }
        if !*terminated {
            let i = self.drop_scopes.len() - 1;
            self.close_with_files(builder, i, vars, loops)?;
            self.emit_scope_drops(builder, i)?;
        }
        self.drop_scopes.pop();
        Ok(())
    }


    /// The end of the `with` blocks of the drop scopes from `from` on (the
    /// innermost first), on a path no error takes: each file still held is
    /// closed, the last first. An error of a close leaves the function (or
    /// the `try` body, a function of its own) by the unwinding drops,
    /// which close the files left.
    fn close_with_files(&mut self, builder: &mut FunctionBuilder, from: usize, vars: &Vars, loops: &mut Vec<(Block, Block)>) -> Result<(), String> {
        for i in (from..self.drop_scopes.len()).rev() {
            for (vs, end) in self.drop_scopes[i].closes.clone().into_iter().rev() {
                // a file moved out, or deleted, left its slot NULL
                let held = self.slot_load(builder, vs);
                let (close_b, next_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(held, close_b, &[], next_b, &[]);
                builder.switch_to_block(close_b);
                let mut vars = vars.clone();
                vars.insert(WITH_FILE.to_string(), vs);
                let mir = |kind, ty| crate::mir::MirExpr { ty, kind, span: Default::default() };
                let file = mir(MirExprKind::Name(WITH_FILE.to_string()), None);
                let call = MirExprKind::Call { func: Box::new(end), args: vec![file], keywords: vec![] };
                let close = MirStmt { kind: MirStmtKind::Expr { expr: mir(call, Some(crate::check::Type::None)) }, span: Default::default() };
                self.lower_stmt(builder, &close, &mut vars, &mut false, loops)?;
                builder.ins().jump(next_b, &[]);
                builder.switch_to_block(next_b);
            }
        }
        Ok(())
    }

    /// The first drop scope that a `break` or a `continue` leaves.
    fn loop_exit_scope(&self, loops_len: usize) -> usize {
        self.drop_scopes.iter().rposition(|s| s.loop_depth < loops_len).map_or(0, |i| i + 1)
    }

    fn lower_stmt(
        &mut self,
        builder: &mut FunctionBuilder,
        stmt: &crate::mir::MirStmt,
        vars: &mut Vars,
        terminated: &mut bool,
        loops: &mut Vec<(Block, Block)>,
    ) -> Result<(), String> {
        let temps = self.temps.live.len();
        let was = builder.at(stmt.span);
        let doing = crate::lir::records_sites().then(|| builder.doing(described_stmt(stmt)));
        self.lower_stmt_kind(builder, stmt, vars, terminated, loops)?;
        if let Some(d) = doing {
            builder.doing(d);
        }
        builder.back(was);
        self.end_temps(temps);
        Ok(())
    }

    fn lower_stmt_kind(
        &mut self,
        builder: &mut FunctionBuilder,
        stmt: &crate::mir::MirStmt,
        vars: &mut Vars,
        terminated: &mut bool,
        loops: &mut Vec<(Block, Block)>,
    ) -> Result<(), String> {
        if *terminated {
            // the current block is terminated (e.g. after `return`):
            // start a fresh (dead) block for any following code
            let b = builder.create_block();
            builder.switch_to_block(b);
            *terminated = false;
        }
        match &stmt.kind {
            // `x = y` / a move at the top level, into a global (a binding
            // whose value a comprehension built): the global takes it,
            // like a top-level `Let`
            MirStmtKind::BorrowRef { from, to, .. } | MirStmtKind::Move { from, to, .. }
                if self.in_top && self.globals.contains(to) && !vars.contains_key(to) =>
            {
                let value = crate::mir::MirExpr { ty: None, kind: MirExprKind::Name(from.clone()), span: stmt.span };
                let tv = self.lower_expr(builder, &value, vars)?;
                self.store_tv(builder, to, Some(&value), tv, vars)?;
            }
            // a place's temporary (`xs[i].f += v`) of a class by value: the
            // place's box, aliased (its fields written in place)
            MirStmtKind::Let { name, value, .. }
                if name.starts_with(crate::mir_copy::PLACE_TEMP)
                    && matches!(self.class_layout(value), Some(id) if !self.class_built(value, id, vars))
                    && matches!(value.kind, MirExprKind::Attr { .. } | MirExprKind::Index { .. } | MirExprKind::Call { .. } | MirExprKind::Name(_))
                    && !matches!(&value.kind, MirExprKind::Name(n) if matches!(self.var_repr(n, vars), Some(Repr::Enum(_)))) =>
            {
                let b = self.lower_owned_boxed(builder, value, vars)?;
                let vs = Self::new_var_slot(builder, Repr::Boxed);
                self.slot_store(builder, vs, b);
                vars.insert(name.clone(), vs);
                self.register_drop(builder, name, vs.slot)?;
            }
            // a local of an enum: its aggregate (typed MIR)
            MirStmtKind::Let { name, value, .. }
                if !(self.in_top && self.globals.contains(name)) && matches!(self.expr_repr(value), Repr::Enum(_)) =>
            {
                let Repr::Enum(id) = self.expr_repr(value) else { unreachable!() };
                // a simd computed in a vector register: stored into the
                // local's slot at once (no temporary, no word copy: the
                // slot stays a register for the optimizer)
                if let Some(sh) = self.agg_simd_shape(id).filter(|sh| self.vec_native(value, sh)) {
                    let v = self.vec_of(builder, value, &sh, vars)?;
                    let slot = self.agg_slot(builder, id);
                    let dst = builder.ins().stack_addr(self.pointer_type, slot, 0);
                    self.agg_zero(builder, id, dst);
                    Self::agg_vec_store(builder, dst, v, &sh);
                    vars.insert(name.to_string(), VarSlot { slot, repr: Repr::Enum(id), var: None });
                    self.register_drop_agg(builder, name, slot, id)?;
                } else {
                    let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
                    self.bind_agg(builder, name, id, addr, owned, vars)?;
                }
            }
            MirStmtKind::BorrowRef { from, to, .. } | MirStmtKind::Move { from, to, .. }
                if (vars.contains_key(from) || self.indirect.contains_key(from)) && matches!(self.var_repr(from, vars), Some(Repr::Enum(_))) =>
            {
                // an enum's aggregate: copied (its box words retained), or
                // moved (the source zeroed; a borrowed parameter keeps its own)
                let Some(Repr::Enum(id)) = self.var_repr(from, vars) else { unreachable!() };
                let addr = self.var_addr(builder, from, vars)?;
                let moved = matches!(stmt.kind, MirStmtKind::Move { .. }) && !self.borrowed_params.contains(from);
                self.bind_agg(builder, to, id, addr, false, vars)?;
                if moved {
                    // the copy took a reference of each box word: give the
                    // source's back
                    self.agg_release(builder, id, addr)?;
                    self.agg_zero(builder, id, addr);
                }
            }
            MirStmtKind::Let { name, value, .. } => {
                let tv = self.lower_expr(builder, value, vars)?;
                // a top-level binding initializes its global; in a function,
                // a binding declares a local (it shadows a global)
                if self.in_top && self.globals.contains(name) && !vars.contains_key(name) {
                    // a top-level binding: a runtime-managed global
                    // (initialized here, in the entry point; the table
                    // retains it)
                    self.store_tv(builder, name, Some(value), tv, vars)?;
                } else {
                    self.bind_new(builder, name, value, tv, vars)?;
                }
            }
            MirStmtKind::BorrowRef { from, to, .. } => {
                // `x = y`: the new slot holds its own reference (see
                // DropScope) — a boxed local is retained, a global loads
                // retained, a raw value is copied
                let tv = self.lower_name_value(builder, from, vars)?;
                let repr = tv.repr;
                let v = if repr == Repr::Boxed && (vars.contains_key(from) || self.indirect.contains_key(from)) {
                    self.retain(builder, tv.v)?
                } else {
                    tv.v
                };
                let vs = Self::new_var_slot(builder, repr);
                self.slot_store(builder, vs, v);
                vars.insert(to.clone(), vs);
                if repr == Repr::Boxed {
                    self.register_drop(builder, to, vs.slot)?;
                } else {
                    self.borrowed_params.remove(to);
                }
            }
            MirStmtKind::Move { from, to, .. } => {
                // the reference moves to the new binding; the source slot
                // is NULLed so its scope-end release skips it (a borrowed
                // parameter has no reference to give: the new slot takes
                // one of its own; a raw value is copied)
                let tv = self.lower_name_value(builder, from, vars)?;
                let repr = tv.repr;
                let v = if repr != Repr::Boxed {
                    tv.v
                } else if self.borrowed_params.contains(from) {
                    self.retain(builder, tv.v)?
                } else {
                    self.null_slot(builder, from, vars);
                    tv.v
                };
                let vs = Self::new_var_slot(builder, repr);
                self.slot_store(builder, vs, v);
                vars.insert(to.clone(), vs);
                if repr == Repr::Boxed {
                    self.register_drop(builder, to, vs.slot)?;
                } else {
                    self.borrowed_params.remove(to);
                }
            }
            MirStmtKind::Assign { target, value }
                if matches!(&target.kind, MirExprKind::Name(n) if matches!(self.var_repr(n, vars), Some(Repr::Enum(_)))) =>
            {
                let MirExprKind::Name(n) = &target.kind else { unreachable!() };
                let Some(Repr::Enum(id)) = self.var_repr(n, vars) else { unreachable!() };
                // a simd in a vector register: one store into the local
                if let Some(sh) = self.agg_simd_shape(id).filter(|sh| self.vec_native(value, sh)) {
                    let v = self.vec_of(builder, value, &sh, vars)?;
                    let slot = self.var_addr(builder, n, vars)?;
                    Self::agg_vec_store(builder, slot, v, &sh);
                    return Ok(());
                }
                let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
                if !owned {
                    self.agg_retain(builder, id, addr)?;
                }
                let slot = self.var_addr(builder, n, vars)?;
                self.agg_release(builder, id, slot)?;
                self.agg_copy(builder, id, addr, slot);
            }
            // a field of a class by value: its word stored in place
            MirStmtKind::Assign { target, value }
                if matches!(&target.kind, MirExprKind::Attr { value: recv, name } if self.class_layout(recv).is_some() && self.field_index(recv, name).is_some()) =>
            {
                let MirExprKind::Attr { value: recv, name } = &target.kind else { unreachable!() };
                let id = self.class_layout(recv).unwrap();
                let i = self.field_index(recv, name).unwrap();
                let r = self.layout(id).variants[0].1[i];
                let raw = self.lower_as(builder, value, r, vars)?;
                let w = Self::raw_bits(builder, TV { v: raw, repr: r });
                let (addr, rel) = self.class_place(builder, recv, id, vars)?;
                self.agg_set_word(builder, id, addr, i, w);
                if let Some(b) = rel {
                    self.release(builder, b)?;
                }
            }
            // `p[i] = v` of a ptr[simd]: one vector store
            MirStmtKind::Assign { target, value }
                if matches!(&target.kind, MirExprKind::Index { value: recv, .. } if crate::codegen::ptr_simd_of(recv).is_some()) && self.simd_shape(value).is_some() =>
            {
                let MirExprKind::Index { value: recv, index } = &target.kind else { unreachable!() };
                let sh = self.simd_shape(value).unwrap();
                let v = self.vec_of(builder, value, &sh, vars)?;
                let (_, w) = crate::codegen::ptr_elem_of(recv).unwrap()?;
                let at = self.ptr_slot(builder, recv, index, w, vars)?;
                builder.ins().store(MemFlagsData::new(), v, at, 0);
            }
            MirStmtKind::Assign { target, value } => {
                let tv = self.lower_expr(builder, value, vars)?;
                // the value held while the place is evaluated
                if !matches!(target.kind, MirExprKind::Name(_)) {
                    let owned = self.owns(value, tv, vars);
                    self.cover_operand(builder, value, tv, owned)?;
                }
                match &target.kind {
                    MirExprKind::Name(n) => {
                        self.store_tv(builder, n, Some(value), tv, vars)?;
                    }
                    MirExprKind::Attr { value: recv, name } => {
                        // field assignment: v.x = ... — a raw scalar into a
                        // scalar field of a known class is boxed by the
                        // runtime (one allocation, no count traffic);
                        // otherwise the field retains the boxed value
                        if let (Some(i), true) = (self.field_index(recv, name), tv.repr.field_raw()) {
                            // the value first, then the receiver, read at
                            // once before the store (a list's element
                            // borrowed: lower_recv)
                            let (r, root) = self.lower_recv(builder, recv, vars)?;
                            let bits = match tv.repr {
                                Repr::Float => builder.ins().bitcast(types::I64, MemFlagsData::new(), tv.v),
                                Repr::Bool => builder.ins().uextend(types::I64, tv.v),
                                _ => tv.v,
                            };
                            if self.field_kind(recv, i) == Some(tv.repr) {
                                // a raw field of the value's kind: stored inline
                                let slot = self.field_slot_addr(builder, r, i);
                                builder.ins().store(Self::field_flags(), bits, slot, 0);
                            } else {
                                let idx = builder.ins().iconst(types::I64, i as i64);
                                let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(tv.repr));
                                self.call_rt(builder, self.rt.field_set_raw, &[r, idx, tag, bits])?;
                            }
                            if let Some(r) = root {
                                self.release(builder, r)?;
                            }
                            return Ok(());
                        }
                        let owned = self.owns(value, tv, vars);
                        let (v, vrel) = self.tv_to_boxed(builder, tv, owned)?;
                        // a box field's store releases the old value: the
                        // receiver is not used after it, and borrowed only
                        // when that release runs no code (which could end
                        // the receiver's life earlier than before)
                        let quiet = self.field_index(recv, name).is_some_and(|i| !self.field_is_box(recv, i)) || Self::drop_free(target.ty.as_ref());
                        let (r, root) = if self.field_index(recv, name).is_some() && quiet {
                            self.lower_recv(builder, recv, vars)?
                        } else {
                            let (r, rrel) = self.lower_boxed(builder, recv, vars)?;
                            (r, rrel.then_some(r))
                        };
                        match self.field_index(recv, name) {
                            // a box field: the new box stored (retained
                            // unless this statement's), the old released
                            Some(i) if self.field_is_box(recv, i) => {
                                let slot = self.field_slot_addr(builder, r, i);
                                let keep = if vrel { v } else { self.retain(builder, v)? };
                                self.uncover_all(builder, &[v]);
                                let old = builder.ins().load(types::I64, Self::field_flags(), slot, 0);
                                builder.ins().store(Self::field_flags(), keep, slot, 0);
                                self.release(builder, old)?;
                                if let Some(r) = root {
                                    self.release(builder, r)?;
                                }
                                return Ok(());
                            }
                            Some(i) => {
                                let idx = builder.ins().iconst(types::I64, i as i64);
                                self.call_rt(builder, self.rt.field_set_i, &[r, idx, v])?;
                            }
                            None => {
                                let name_addr = self.str_addr(builder, name)?;
                                self.call_rt(builder, self.rt.field_set, &[r, name_addr, v])?;
                            }
                        }
                        if let Some(r) = root {
                            self.release(builder, r)?;
                        }
                        if vrel {
                            self.release(builder, v)?;
                        }
                    }
                    MirExprKind::Index { value: recv, index } if crate::codegen::ptr_simd_of(recv).is_some() => {
                        // `p[i] = v` of a ptr[simd]: the lanes packed
                        let (_, w) = crate::codegen::ptr_elem_of(recv).unwrap()?;
                        let owned = self.owns(value, tv, vars);
                        let (v, vrel) = self.tv_to_boxed(builder, tv, owned)?;
                        let at = self.ptr_slot(builder, recv, index, w, vars)?;
                        self.call_rt(builder, self.rt.simd_store, &[v, at])?;
                        if vrel {
                            self.release(builder, v)?;
                        }
                    }
                    MirExprKind::Index { value: recv, index } if crate::codegen::ptr_elem_of(recv).is_some() => {
                        // `p[i] = v` (std.ptr): stored at the element's width; a
                        // box type's reference moves in
                        let (r, w) = crate::codegen::ptr_elem_of(recv).unwrap()?;
                        let v = self.ptr_value(builder, value, tv, r, vars)?;
                        let at = self.ptr_slot(builder, recv, index, w, vars)?;
                        self.uncover_all(builder, &[v.v]);
                        Self::ptr_store_in(builder, at, v, Self::element_region(recv));
                    }
                    MirExprKind::Index { value: recv, index } => {
                        // index assignment: l[i] = ... / d[k] = ... (the
                        // container retains; a raw int index stays raw; a
                        // list of scalars takes the payload bits; a dict of
                        // known type takes raw keys and values)
                        let owned = self.owns(value, tv, vars);
                        let (v, vrel) = self.tv_to_boxed(builder, tv, owned)?;
                        let (r, rrel) = self.lower_boxed(builder, recv, vars)?;
                        let ktv = self.lower_expr(builder, index, vars)?;
                        if ktv.repr == Repr::Int {
                            self.call_rt(builder, self.rt.index_set_i, &[r, ktv.v, v])?;
                        } else {
                            let kowned = self.owns(index, ktv, vars);
                            let (k, krel) = self.tv_to_boxed(builder, ktv, kowned)?;
                            self.call_rt(builder, self.rt.index_set, &[r, k, v])?;
                            if krel {
                                self.release(builder, k)?;
                            }
                        }
                        if rrel {
                            self.release(builder, r)?;
                        }
                        if vrel {
                            self.release(builder, v)?;
                        }
                    }
                    _ => {
                        return Err(
                            "Cranelift backend: only name/field/index assignment targets are supported (first slice)"
                                .to_string(),
                        )
                    }
                }
            }
            // `x op= v` of a simd local, `p[i] op= v` of a ptr[simd]: the
            // vector loaded, computed, stored back
            MirStmtKind::AugAssign { target, op, value }
                if self.simd_shape(target).is_some_and(|s| Self::vec_op_ok(*op, &s))
                    && match &target.kind {
                        MirExprKind::Name(n) => matches!(self.var_repr(n, vars), Some(Repr::Enum(id)) if self.layout(id).simd_type().is_some()),
                        MirExprKind::Index { value: recv, .. } => crate::codegen::ptr_simd_of(recv).is_some(),
                        _ => false,
                    } =>
            {
                let s = self.simd_shape(target).unwrap();
                let (at, off) = match &target.kind {
                    MirExprKind::Name(n) => (self.var_addr(builder, n, vars)?, 8),
                    MirExprKind::Index { value: recv, index } => {
                        let (_, w) = crate::codegen::ptr_elem_of(recv).unwrap()?;
                        (self.ptr_slot(builder, recv, index, w, vars)?, 0)
                    }
                    _ => unreachable!(),
                };
                let a = builder.ins().vec_load(s.vty, at, off);
                let b = if self.simd_shape(value).is_some() { VecArg::Vec(self.vec_of(builder, value, &s, vars)?) } else { VecArg::Lane(self.lane_scalar(builder, value, &s, vars)?) };
                let r = self.vec_binop(builder, *op, a, b, &s)?;
                builder.ins().store(MemFlagsData::new(), r, at, off);
            }
            MirStmtKind::AugAssign { target, op, value } => match &target.kind {
                MirExprKind::Name(n) => {
                    let cur = self.load_var(builder, n, vars)?;
                    if crate::lir::records_sites() {
                        note_type(builder, cur);
                    }
                    // a global loads retained; a local slot keeps its own
                    let cur_owned = cur.repr == Repr::Boxed && !(vars.contains_key(n) || self.indirect.contains_key(n));
                    let cur_static = self.expr_repr(target);
                    let tv = self.lower_expr(builder, value, vars)?;
                    let v_owned = self.owns(value, tv, vars);
                    let v_static = self.expr_repr(value);
                    let result = self.binop_tv(builder, *op, cur, cur_static, cur_owned, tv, v_static, v_owned)?;
                    self.store_tv(builder, n, None, result, vars)?;
                }
                MirExprKind::Index { value: recv, index } if crate::codegen::ptr_elem_of(recv).is_some() => {
                    // `p[i] += v` (std.ptr)
                    let (r, w) = crate::codegen::ptr_elem_of(recv).unwrap()?;
                    let at = self.ptr_slot(builder, recv, index, w, vars)?;
                    if let Some(shape) = crate::codegen::ptr_simd_of(recv) {
                        let cur = self.simd_load(builder, at, shape)?;
                        let tv = self.lower_expr(builder, value, vars)?;
                        let v_owned = self.owns(value, tv, vars);
                        let v_static = self.expr_repr(value);
                        let result = self.binop_tv(builder, *op, cur, Repr::Boxed, true, tv, v_static, v_owned)?;
                        let (b, brel) = self.tv_to_boxed(builder, result, true)?;
                        self.call_rt(builder, self.rt.simd_store, &[b, at])?;
                        if brel {
                            self.release(builder, b)?;
                        }
                    } else {
                        let cur = self.ptr_load_in(builder, at, r, true, Self::element_region(recv))?;
                        let tv = self.lower_expr(builder, value, vars)?;
                        let v_owned = self.owns(value, tv, vars);
                        let v_static = self.expr_repr(value);
                        let result = self.binop_tv(builder, *op, cur, r, r == Repr::Boxed, tv, v_static, v_owned)?;
                        let owned = result.repr == Repr::Boxed;
                        let v = if r == Repr::Boxed {
                            result
                        } else {
                            TV { v: self.tv_to_raw(builder, result, owned, r)?, repr: r }
                        };
                        Self::ptr_store_in(builder, at, v, Self::element_region(recv));
                    }
                }
                MirExprKind::Index { value: recv, index } => {
                    // l[i] += v — read-modify-write (a list or dict of a
                    // known type is the runtime library's: src/mir_lib.rs)
                    let (r, rrel) = self.lower_boxed(builder, recv, vars)?;
                    let ktv = self.lower_expr(builder, index, vars)?;
                    let kowned = self.owns(index, ktv, vars);
                    let (k, krel) = self.tv_to_boxed(builder, ktv, kowned)?;
                    let cur = self.call_rt1(builder, self.rt.index_get, &[r, k])?;
                    let cur_tv = TV { v: cur, repr: Repr::Boxed };
                    let cur_static = self.expr_repr(target);
                    let tv = self.lower_expr(builder, value, vars)?;
                    let v_owned = self.owns(value, tv, vars);
                    let v_static = self.expr_repr(value);
                    let result = self.binop_tv(builder, *op, cur_tv, cur_static, true, tv, v_static, v_owned)?;
                    let (rb, _) = self.tv_to_boxed(builder, result, true)?;
                    self.call_rt(builder, self.rt.index_set, &[r, k, rb])?;
                    self.release(builder, rb)?;
                    if rrel {
                        self.release(builder, r)?;
                    }
                    if krel {
                        self.release(builder, k)?;
                    }
                }
                _ => {
                    return Err(
                        "Cranelift backend: only name/index aug-assign targets are supported (first slice)"
                            .to_string(),
                    )
                }
            },
            // `p.write_volatile(i, x)`: the access alone, no result made
            MirStmtKind::Expr { expr: crate::mir::MirExpr { kind: MirExprKind::Call { func, args, keywords }, .. } }
                if args.len() == 2
                    && keywords.is_empty()
                    && matches!(&func.kind, MirExprKind::Attr { value, name } if name == "write_volatile" && crate::codegen::ptr_elem_of(value).is_some()) =>
            {
                let MirExprKind::Attr { value, .. } = &func.kind else { unreachable!() };
                let elem = crate::codegen::ptr_elem_of(value).unwrap()?;
                self.volatile_store(builder, value, elem, &args[0], &args[1], vars)?;
            }
            // `q[0] = p[0]` of a `@c_layout` class (src/c_layout.rs)
            MirStmtKind::Expr { expr: crate::mir::MirExpr { kind: MirExprKind::Call { func, args, .. }, .. } }
                if args.len() == 3 && matches!(&func.kind, MirExprKind::Name(f) if f == crate::c_layout::PTR_COPY) =>
            {
                let to = self.lower_as(builder, &args[0], Repr::Ptr, vars)?;
                let from = self.lower_as(builder, &args[1], Repr::Ptr, vars)?;
                let n = self.lower_as(builder, &args[2], Repr::Int, vars)?;
                // (declared where it is called: the other modules' text has
                // no trace of it)
                let memmove = declare_rt(&mut self.module, "memmove", &[types::I64, types::I64, types::I64], Some(types::I64))?;
                self.call_rt1(builder, memmove, &[to, from, n])?;
            }
            MirStmtKind::Expr { expr } => {
                let tv = self.lower_expr(builder, expr, vars)?;
                // none is immortal: a none-typed value needs no release
                // (a call of a function declared without a result is one,
                // whatever its type in a generic body)
                let none_call = matches!(&expr.kind, MirExprKind::Call { func, .. } if matches!(&func.kind, MirExprKind::Name(f) if self.func_none.contains(f) && !vars.contains_key(f)));
                if !none_call && !matches!(expr.ty, Some(crate::check::Type::None)) {
                    self.release_tv(builder, expr, tv, vars)?;
                }
            }
            // out of a `with` on a file: the value first, then the files
            // closed, then the return
            MirStmtKind::Return { value } if self.drop_scopes.iter().any(|s| !s.closes.is_empty()) => {
                let span = stmt.span;
                let mut vars = vars.clone();
                self.drop_scopes.push(DropScope::new(&[], loops.len()));
                let value = match value {
                    Some(v) if !matches!(v.kind, MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::Bool(_) | MirExprKind::Str(_) | MirExprKind::None) => {
                        let bind = MirStmtKind::Let { mutable: false, name: WITH_VALUE.to_string(), value: v.clone() };
                        self.lower_stmt(builder, &MirStmt { kind: bind, span }, &mut vars, terminated, loops)?;
                        Some(crate::mir::MirExpr { ty: v.ty.clone(), kind: MirExprKind::Name(WITH_VALUE.to_string()), span: v.span })
                    }
                    v => v.clone(),
                };
                self.close_with_files(builder, 0, &vars, loops)?;
                let closes: Vec<_> = self.drop_scopes.iter_mut().map(|s| std::mem::take(&mut s.closes)).collect();
                self.lower_stmt(builder, &MirStmt { kind: MirStmtKind::Return { value }, span }, &mut vars, terminated, loops)?;
                self.drop_scopes.pop();
                for (s, c) in self.drop_scopes.iter_mut().zip(closes) {
                    s.closes = c;
                }
            }
            MirStmtKind::Return { value } if self.current_returns_result && matches!(self.current_ret_repr, Repr::Enum(_)) => {
                // the error channel by layout: Ok(value) in the caller's
                // aggregate
                let Repr::Enum(id) = self.current_ret_repr else { unreachable!() };
                let ok_r = self.layout(id).field("Ok", 0).unwrap_or(Repr::Boxed);
                let v = match value {
                    Some(e) if ok_r == Repr::Boxed => self.lower_owned_boxed(builder, e, vars)?,
                    Some(e) => {
                        let raw = self.lower_as(builder, e, ok_r, vars)?;
                        Self::raw_bits(builder, TV { v: raw, repr: ok_r })
                    }
                    None => self.call_rt1(builder, self.rt.box_none, &[])?,
                };
                let npops = self.try_frames.len();
                self.emit_try_pops(builder, npops)?;
                self.try_frames.clear();
                self.emit_drops_all(builder)?;
                self.return_ok_agg(builder, id, v)?;
                *terminated = true;
            }
            MirStmtKind::Return { value } => {
                // the caller receives the value in the function's result
                // representation: a boxed reference of its own, or a raw
                // scalar
                let ret = self.current_ret_repr;
                let v = match (value, ret, self.current_out) {
                    // an enum result: written into the caller's aggregate
                    (Some(e), Repr::Enum(id), Some(out)) => {
                        let (addr, owned) = self.lower_agg(builder, e, id, vars)?;
                        if !owned {
                            self.agg_retain(builder, id, addr)?;
                        }
                        self.agg_copy(builder, id, addr, out);
                        out
                    }
                    (value, ..) => match value {
                    Some(e) => {
                        if ret == Repr::Boxed {
                            self.lower_owned_boxed(builder, e, vars)?
                        } else {
                            self.lower_as(builder, e, ret, vars)?
                        }
                    }
                    None => {
                        if ret == Repr::Boxed && self.void_fn {
                            builder.ins().iconst(types::I64, 0)
                        } else if ret == Repr::Boxed {
                            self.call_rt1(builder, self.rt.box_none, &[])?
                        } else {
                            Self::zero_of(builder, ret)
                        }
                    }
                    },
                };
                // a throwing top-level function's low-level return is the
                // Result error channel: wrap the value in Ok
                let v = if self.current_returns_result {
                    self.call_rt1(builder, self.rt.result_ok, &[v])?
                } else {
                    v
                };
                // a return leaves every active try frame and every scope
                let npops = self.try_frames.len();
                self.emit_try_pops(builder, npops)?;
                self.try_frames.clear();
                self.emit_drops_all(builder)?;
                builder.ins().return_(&[v]);
                *terminated = true;
            }
            MirStmtKind::Raise { value } => {
                // raise: propagate as the Result error channel (return
                // Err) in a throwing top-level function; otherwise report
                // at the boundary
                let v = self.lower_owned_boxed(builder, value, vars)?;
                self.emit_unwind_drops_all(builder)?;
                self.return_err(builder, v)?;
                *terminated = true;
            }
            // after a call that does not return
            MirStmtKind::Panic { msg: Some(m) } if matches!(&m.kind, MirExprKind::Str(t) if t == crate::mir::RETURNED) => {
                self.end_never(builder)?;
                *terminated = true;
            }
            MirStmtKind::Panic { msg } => {
                self.lower_panic(builder, msg.as_ref(), "", vars)?;
                // the panic never returns (it exits, or unwinds a task):
                // the code after it is unreachable
                builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
                *terminated = true;
            }
            MirStmtKind::Assert { test, msg } => {
                let t = self.lower_bool(builder, test, vars)?;
                let ok_b = builder.create_block();
                let fail_b = builder.create_block();
                builder.ins().brif(t, ok_b, &[], fail_b, &[]);
                builder.switch_to_block(fail_b);
                self.lower_panic(builder, msg.as_ref(), "assertion failed", vars)?;
                builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
                *terminated = true;
                builder.switch_to_block(ok_b);
                *terminated = false;
            }
            MirStmtKind::If { cond, body, elifs, orelse } => {
                let t = self.lower_bool(builder, cond, vars)?;
                let merge_b = builder.create_block();
                let then_b = builder.create_block();
                let else_b = builder.create_block();
                builder.ins().brif(t, then_b, &[], else_b, &[]);
                builder.switch_to_block(then_b);
                if crate::lir::records_sites() && crate::mir::is_no_case(cond, body) {
                    builder.notes().never.push(then_b);
                }
                let mut child_vars = vars.clone();
                self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
                if !*terminated {
                    builder.ins().jump(merge_b, &[]);
                }
                *terminated = false;
                builder.switch_to_block(else_b);
                for (ec, eb) in elifs {
                    let et = self.lower_bool(builder, ec, vars)?;
                    let ethen_b = builder.create_block();
                    let eelse_b = builder.create_block();
                    builder.ins().brif(et, ethen_b, &[], eelse_b, &[]);
                    builder.switch_to_block(ethen_b);
                    let mut child_vars = vars.clone();
                    self.lower_block(builder, eb, &mut child_vars, terminated, loops)?;
                    if !*terminated {
                        builder.ins().jump(merge_b, &[]);
                    }
                    *terminated = false;
                    builder.switch_to_block(eelse_b);
                }
                if let Some(eb) = orelse {
                    let mut child_vars = vars.clone();
                    self.lower_block(builder, eb, &mut child_vars, terminated, loops)?;
                }
                if !*terminated {
                    builder.ins().jump(merge_b, &[]);
                }
                *terminated = false;
                builder.switch_to_block(merge_b);
            }
            MirStmtKind::While { cond, body } => {
                let cond_b = builder.create_block();
                let body_b = builder.create_block();
                let end_b = builder.create_block();
                builder.ins().jump(cond_b, &[]);
                builder.switch_to_block(cond_b);
                let t = self.lower_bool(builder, cond, vars)?;
                builder.ins().brif(t, body_b, &[], end_b, &[]);
                builder.switch_to_block(body_b);
                loops.push((cond_b, end_b));
                let mut child_vars = vars.clone();
                self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
                loops.pop();
                if !*terminated {
                    builder.ins().jump(cond_b, &[]);
                }
                *terminated = false;
                builder.switch_to_block(end_b);
            }
            MirStmtKind::Block { block } => {
                let mut child_vars = vars.clone();
                self.lower_block(builder, block, &mut child_vars, terminated, loops)?;
            }
            MirStmtKind::Unsafe { body } => {
                let mut child_vars = vars.clone();
                self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
            }
            MirStmtKind::Del { name, .. } => {
                // `del x`: a boxed slot's reference is released now (the
                // value's drop runs if it was the last); the slot is
                // NULLed (no double release at scope end)
                if let Some(Repr::Enum(id)) = self.var_repr(name, vars) {
                    // an enum's aggregate: its box words released, zeroed
                    let addr = self.var_addr(builder, name, vars)?;
                    self.agg_release(builder, id, addr)?;
                    self.agg_zero(builder, id, addr);
                } else if self.var_repr(name, vars) == Some(Repr::Boxed) {
                    let v = self.load_var(builder, name, vars)?;
                    self.call_rt(builder, self.rt.drop, &[v.v])?;
                    self.null_slot(builder, name, vars);
                }
            }
            MirStmtKind::Pass => {}
            MirStmtKind::For { targets, iter, body, .. } => {
                if let Some((lo, hi, step)) = self.range_bounds(builder, targets, iter, vars)? {
                    // `for i in range(...)`: a counted loop, the counter a
                    // raw int (nothing materialized)
                    let unit = Self::unit_step(iter);
                    self.lower_counted_for(builder, &targets[0], lo, hi, step, unit, body, vars, terminated, loops)?;
                    return Ok(());
                }
                // `for x in v` of a simd: its lanes in order, from a vector
                // register (no box)
                let simd_lane = match iter.ty.as_ref().map(crate::codegen::strip_qual) {
                    Some(crate::check::Type::Simd(lane, _)) if targets.len() == 1 => Some(crate::codegen::value_repr_of_type(lane)),
                    _ => None,
                };
                if let (Some(sh), Some(r)) = (self.simd_shape(iter), simd_lane.filter(|r| r.is_raw() && *r != Repr::Ptr)) {
                    let v = self.vec_of(builder, iter, &sh, vars)?;
                    let counter = builder.declare_var(types::I64);
                    let zero = builder.ins().iconst(types::I64, 0);
                    builder.def_var(counter, zero);
                    let (cond_b, body_b, incr_b, end_b) = (builder.create_block(), builder.create_block(), builder.create_block(), builder.create_block());
                    builder.ins().jump(cond_b, &[]);
                    builder.switch_to_block(cond_b);
                    let i_v = builder.use_var(counter);
                    let c = builder.ins().icmp_imm(IntCC::SignedLessThan, i_v, sh.n);
                    builder.ins().brif(c, body_b, &[], end_b, &[]);
                    builder.switch_to_block(body_b);
                    let lane = builder.ins().extractlane_dyn(v, i_v);
                    let bits = Self::bits_of_lane(builder, lane, &sh);
                    let x = Self::bits_to_raw(builder, bits, r);
                    let mut child_vars = vars.clone();
                    loops.push((incr_b, end_b));
                    self.drop_scopes.push(DropScope::new(&body.drops, loops.len()));
                    let vs = Self::new_var_slot(builder, r);
                    self.slot_store(builder, vs, x);
                    child_vars.insert(targets[0].clone(), vs);
                    self.borrowed_params.remove(&targets[0]);
                    self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
                    if !*terminated {
                        let i = self.drop_scopes.len() - 1;
                        self.emit_scope_drops(builder, i)?;
                    }
                    self.drop_scopes.pop();
                    loops.pop();
                    if !*terminated {
                        builder.ins().jump(incr_b, &[]);
                    }
                    *terminated = false;
                    builder.switch_to_block(incr_b);
                    let i_v2 = builder.use_var(counter);
                    let i_next = builder.ins().iadd_imm(i_v2, 1);
                    builder.def_var(counter, i_next);
                    builder.ins().jump(cond_b, &[]);
                    builder.switch_to_block(end_b);
                    return Ok(());
                }
                let (it, itrel) = self.lower_boxed_plain(builder, iter, vars)?;
                // an iterable temporary lives for the whole loop: a hidden
                // slot of the enclosing scope releases it (on every exit)
                if itrel {
                    let hidden = new_slot(builder);
                    builder.ins().stack_store(self.pointer_type, it, hidden, 0);
                    if let Some(scope) = self.drop_scopes.last_mut() {
                        scope.slots.push((hidden, None));
                    }
                    // in the panic frame when it can drop (a generator, a
                    // list of values with a `drop`: frame_plan pushed one)
                    if self.frame_pushed && self.drop_types.can_drop_opt(iter.ty.as_ref()) {
                        let addr = builder.ins().stack_addr(self.pointer_type, hidden, 0);
                        self.frame_reg(builder, addr)?;
                        self.framed_slots.insert(hidden);
                    }
                }
                let len = self.call_rt1(builder, self.rt.iter_len, &[it])?;
                // hidden loop counter
                let counter = builder.declare_var(types::I64);
                let zero = builder.ins().iconst(types::I64, 0);
                builder.def_var(counter, zero);
                let cond_b = builder.create_block();
                let body_b = builder.create_block();
                let incr_b = builder.create_block();
                let end_b = builder.create_block();
                builder.ins().jump(cond_b, &[]);
                builder.switch_to_block(cond_b);
                let i_v = builder.use_var(counter);
                let c = builder.ins().icmp(IntCC::SignedLessThan, i_v, len);
                builder.ins().brif(c, body_b, &[], end_b, &[]);
                builder.switch_to_block(body_b);
                // bind the target: x = iter_get(xs, i); several targets
                // unpack the item (a tuple): k, v = item[0], item[1]
                let single_repr = if targets.len() == 1 { self.elem_repr(iter) } else { Repr::Boxed };
                // the element: raw bits for a scalar target, a box otherwise
                let elem = if single_repr.is_raw() {
                    let bits = self.inline_iter_get_raw(builder, it, i_v, single_repr)?;
                    Self::bits_to_raw(builder, bits, single_repr)
                } else {
                    self.call_rt1(builder, self.rt.iter_get, &[it, i_v])?
                };
                let mut child_vars = vars.clone();
                loops.push((incr_b, end_b));
                // the loop targets are owned bindings of the body scope
                // (in its drop list): a scope of their own inside the loop
                self.drop_scopes.push(DropScope::new(&body.drops, loops.len()));
                if targets.len() == 1 {
                    let repr = single_repr;
                    let v = elem;
                    let vs = Self::new_var_slot(builder, repr);
                    self.slot_store(builder, vs, v);
                    child_vars.insert(targets[0].clone(), vs);
                    if repr == Repr::Boxed {
                        self.register_drop(builder, &targets[0], vs.slot)?;
                    } else {
                        self.borrowed_params.remove(&targets[0]);
                    }
                } else {
                    for (ti, target) in targets.iter().enumerate() {
                        let idx = builder.ins().iconst(types::I64, ti as i64);
                        let part = self.call_rt1(builder, self.rt.index_get_i, &[elem, idx])?;
                        let vs = Self::new_var_slot(builder, Repr::Boxed);
                        self.slot_store(builder, vs, part);
                        child_vars.insert(target.clone(), vs);
                        self.register_drop(builder, target, vs.slot)?;
                    }
                    self.release(builder, elem)?;
                }
                self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
                if !*terminated {
                    let i = self.drop_scopes.len() - 1;
                    self.emit_scope_drops(builder, i)?;
                }
                self.drop_scopes.pop();
                loops.pop();
                if !*terminated {
                    builder.ins().jump(incr_b, &[]);
                }
                *terminated = false;
                builder.switch_to_block(incr_b);
                // i += 1
                let i_v2 = builder.use_var(counter);
                let one = builder.ins().iconst(types::I64, 1);
                let i_next = builder.ins().iadd(i_v2, one);
                builder.def_var(counter, i_next);
                builder.ins().jump(cond_b, &[]);
                builder.switch_to_block(end_b);
            }
            MirStmtKind::Try { body, handlers, orelse, finally } => {
                // Lift the try body into a generated function `__try_N`
                // returning Result[none, E] (the error channel is
                // Result-returning): the body's raise/?/throwing-calls
                // become `return Err`. The try statement becomes a call
                // + a match on Ok/Err dispatching to the handlers.
                // Captured enclosing variables are passed as parameters:
                // read-only captures by value (`ref`, in the slot's own
                // representation), rebinds by address (`var T` —
                // mutable capture).
                let (reads, mut rebinds) = crate::mir::capture_analysis(body, &|n| {
                    vars.contains_key(n) || self.indirect.contains_key(n)
                });
                // a local the body moves or deletes goes by address: the
                // move takes the enclosing slot's reference (and NULLs it),
                // so the value goes with its new owner, on the error path
                // too
                let mut taken = HashSet::new();
                rebound_names(body, &mut taken);
                for n in &reads {
                    if taken.contains(n) && !rebinds.contains(n) && !self.borrowed_params.contains(n) {
                        rebinds.push(n.clone());
                    }
                }
                // a class by value goes by address too: the body writes its
                // fields in place
                for n in &reads {
                    if matches!(self.var_repr(n, vars), Some(Repr::Enum(id)) if self.layout(id).class) && !rebinds.contains(n) {
                        rebinds.push(n.clone());
                    }
                }
                self.try_counter += 1;
                let n = self.try_counter;
                let try_name = format!("__try{}", n);
                let r_name = format!("__tryr{}", n);
                let e_name = format!("__trye{}", n);
                let reraise = format!("__tryrr{}", n);
                let span = stmt.span;
                let name_e = |s: &str| crate::mir::MirExpr {
                    ty: None,
                    kind: MirExprKind::Name(s.to_string()),
                    span,
                };
                // the body's outcome: a Result by layout (none, or the
                // error's box)
                let result_t = crate::check::Type::Result(Box::new(crate::check::Type::None), Box::new(crate::check::Type::Error(String::new())));
                let result_id = self.layouts.borrow_mut().of(&result_t).ok_or("a Result's layout")?;
                let r_e = |s: &str| crate::mir::MirExpr { ty: Some(result_t.clone()), kind: MirExprKind::Name(s.to_string()), span };
                let mir_s = |kind: MirStmtKind| MirStmt { kind, span };
                // the lifted function: params = captured variables (shared
                // refs; rebinds are `var T` — mutable capture), throws =
                // non-empty (Result-returning), body = the try body
                let lifted = MirFunc {
                    name: try_name.clone(),
                    type_params: vec![],
                    params: reads
                        .iter()
                        .map(|n| {
                            let ty = if rebinds.iter().any(|r| r == n) {
                                crate::ast::TypeExpr::MutRef(Box::new(
                                    crate::ast::TypeExpr::Name("any".to_string()),
                                ))
                            } else {
                                crate::ast::TypeExpr::Ref(Box::new(
                                    crate::ast::TypeExpr::Name("any".to_string()),
                                ))
                            };
                            crate::ast::Param {
                                kind: ParamKind::Normal {
                                    name: n.clone(),
                                    ty: Some(ty),
                                    default: None,
                                },
                            }
                        })
                        .collect(),
                    ret: None,
                    throws: vec![crate::ast::TypeExpr::Name("any".to_string())],
                    doc: None,
                    body: body.clone(),
                    is_async: false,
                    is_export: false,
                    decorators: vec![],
                    sig: None,
                };
                // the lifted ABI: a by-value capture in its slot's
                // representation, an address for a rebind; the pointees'
                // representations go to the definition
                let mut abi_params = Vec::new();
                let mut indirect_reprs: HashMap<String, Repr> = HashMap::new();
                for n in &reads {
                    let repr = self.var_repr(n, vars).unwrap_or(Repr::Boxed);
                    if rebinds.iter().any(|r| r == n) {
                        abi_params.push(Repr::Boxed);
                        indirect_reprs.insert(n.clone(), repr);
                    } else if let Repr::Enum(_) = repr {
                        // read by value: a fresh box of the aggregate
                        abi_params.push(Repr::Boxed);
                    } else {
                        abi_params.push(repr);
                    }
                }
                let abi = (abi_params, Repr::Enum(result_id));
                // defining the lifted function clobbers per-function state
                // (indirect vars, returns_result) — save and restore the
                // enclosing function's
                let saved_indirect = std::mem::take(&mut self.indirect);
                let saved_crr = self.current_returns_result;
                let fid = self.declare_function_named(&lifted, &try_name, true, &abi)?;
                self.lifted_indirect_reprs = indirect_reprs;
                self.define_function_named(&lifted, &try_name, fid, true, true, &abi)?;
                self.indirect = saved_indirect;
                self.current_returns_result = saved_crr;
                // __r = __try_N(captured...): read-only captures by value,
                // mutated captures by address. The raw Result is kept (no
                // unwrap-or-propagate — the Ok/Err dispatch below matches
                // on it).
                let fid = self
                    .funcs
                    .get(&try_name)
                    .copied()
                    .ok_or_else(|| format!("Cranelift backend: lifted try function `{}` not found", try_name))?;
                let mut argv = Vec::new();
                // a pair or a nullable local reads as a fresh box: released
                // after the call
                let mut fresh = Vec::new();
                // a rebound local held in a variable goes through its slot:
                // stored before the call, reloaded after it
                let mut spilled = Vec::new();
                for n in &reads {
                    if rebinds.iter().any(|r| r == n) {
                        if let Some(vs) = vars.get(n).copied().filter(|vs| vs.var.is_some()) {
                            let v = self.slot_load(builder, vs);
                            builder.ins().stack_store(self.pointer_type, v, vs.slot, 0);
                            spilled.push(vs);
                        }
                        argv.push(self.var_addr(builder, n, vars)?);
                    } else {
                        let v = self.load_var(builder, n, vars)?.v;
                        if matches!(vars.get(n).map(|vs| vs.repr), Some(Repr::Enum(_))) {
                            fresh.push(v);
                        }
                        argv.push(v);
                    }
                }
                let out_slot = self.agg_slot(builder, result_id);
                let out = builder.ins().stack_addr(self.pointer_type, out_slot, 0);
                argv.push(out);
                let func_ref = self.module.declare_func_in_func(fid, builder.func);
                builder.ins().call(func_ref, &argv);
                for vs in spilled {
                    let v = builder.ins().stack_load(self.pointer_type, vs.repr.lir_type(), vs.slot, 0);
                    self.slot_store(builder, vs, v);
                }
                self.release_all(builder, &fresh)?;
                self.bind_agg(builder, &r_name, result_id, out, true, vars)?;
                // the Ok branch: orelse + finally
                let mut ok_stmts: Vec<MirStmt> = Vec::new();
                if let Some(eb) = orelse {
                    ok_stmts.extend(eb.stmts.clone());
                }
                if let Some(fb) = finally {
                    ok_stmts.extend(fb.stmts.clone());
                }
                // the Err branch: e = payload; __reraise = true; handler
                // dispatch; finally; if __reraise: raise e
                let mut err_stmts: Vec<MirStmt> = Vec::new();
                err_stmts.push(mir_s(MirStmtKind::Let {
                    mutable: false,
                    name: e_name.clone(),
                    value: crate::mir::MirExpr {
                        ty: None,
                        kind: MirExprKind::EnumPayload {
                            value: Box::new(r_e(&r_name)),
                            index: 0,
                            variant: "Err".to_string(),
                        },
                        span,
                    },
                }));
                err_stmts.push(mir_s(MirStmtKind::Let {
                    mutable: true,
                    name: reraise.clone(),
                    value: crate::mir::MirExpr { ty: None, kind: MirExprKind::Bool(true), span },
                }));
                // handler dispatch: first matching handler wins
                let mut elifs: Vec<(crate::mir::MirExpr, MirBlock)> = Vec::new();
                let mut first: Option<(crate::mir::MirExpr, MirBlock)> = None;
                for h in handlers {
                    let cond = match &h.ty {
                        Some(ty) => crate::mir::MirExpr {
                            ty: None,
                            kind: MirExprKind::ErrorIs {
                                value: Box::new(name_e(&e_name)),
                                type_name: crate::ast::type_expr_name(ty),
                            },
                            span,
                        },
                        None => crate::mir::MirExpr { ty: None, kind: MirExprKind::Bool(true), span },
                    };
                    let mut h_stmts: Vec<MirStmt> = Vec::new();
                    if let Some(hn) = &h.name {
                        h_stmts.push(mir_s(MirStmtKind::Let {
                            mutable: false,
                            name: hn.clone(),
                            value: name_e(&e_name),
                        }));
                    }
                    h_stmts.extend(h.body.stmts.clone());
                    h_stmts.push(mir_s(MirStmtKind::Assign {
                        target: name_e(&reraise),
                        value: crate::mir::MirExpr { ty: None, kind: MirExprKind::Bool(false), span },
                    }));
                    let h_block = MirBlock { stmts: h_stmts, drops: h.body.drops.clone() };
                    if first.is_none() {
                        first = Some((cond, h_block));
                    } else {
                        elifs.push((cond, h_block));
                    }
                }
                let dispatch = match first {
                    Some((c, b)) => mir_s(MirStmtKind::If { cond: c, body: b, elifs, orelse: None }),
                    None => mir_s(MirStmtKind::Pass),
                };
                err_stmts.push(dispatch);
                if let Some(fb) = finally {
                    err_stmts.extend(fb.stmts.clone());
                }
                err_stmts.push(mir_s(MirStmtKind::If {
                    cond: name_e(&reraise),
                    body: MirBlock {
                        stmts: vec![mir_s(MirStmtKind::Raise { value: name_e(&e_name) })],
                        drops: vec![],
                    },
                    elifs: vec![],
                    orelse: None,
                }));
                // If __r is Ok: <ok> elif __r is Err: <err>
                let if_stmt = mir_s(MirStmtKind::If {
                    cond: crate::mir::MirExpr {
                        ty: None,
                        kind: MirExprKind::EnumCheck {
                            value: Box::new(r_e(&r_name)),
                            variant: "Ok".to_string(),
                        },
                        span,
                    },
                    body: MirBlock { stmts: ok_stmts, drops: vec![] },
                    elifs: vec![(
                        crate::mir::MirExpr {
                            ty: None,
                            kind: MirExprKind::EnumCheck {
                                value: Box::new(r_e(&r_name)),
                                variant: "Err".to_string(),
                            },
                            span,
                        },
                        MirBlock { stmts: err_stmts, drops: vec![] },
                    )],
                    orelse: None,
                });
                self.lower_stmt(builder, &if_stmt, vars, terminated, loops)?;
            }
            MirStmtKind::FuncDef(_) => {
                return Err("Cranelift backend: recursive nested functions not supported yet (the closure would capture itself; non-recursive nested functions are lifted)".to_string())
            }
            MirStmtKind::ClassDef(_) | MirStmtKind::EnumDef(_) | MirStmtKind::TraitDef(_) => {
                return Err(
                    "Cranelift backend: classes/enums/traits not supported (first slice)".to_string()
                )
            }
            MirStmtKind::OperatorDef { .. } => {
                return Err("Cranelift backend: operators not supported (first slice)".to_string())
            }
            // imports are no-ops: the checker resolves std.* names to
            // prelude builtins (the codegen lowers them directly)
            MirStmtKind::Import { .. } | MirStmtKind::ImportFrom { .. } => {}
            MirStmtKind::Extern { .. } => {
                // declared in the prescan (imported C functions)
            }
            MirStmtKind::LetUnwrap { name, value, .. } => {
                // a `with` binding: bind the Ok value of a Result (an Err
                // propagates); a non-Result value binds as-is (RAII)
                let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                let zero = builder.ins().iconst(types::I64, 0);
                let t = self.call_rt1(builder, self.rt.result_is_err, &[v])?;
                let err_b = builder.create_block();
                let cont_b = builder.create_block();
                builder.ins().brif(t, err_b, &[], cont_b, &[]);
                builder.switch_to_block(err_b);
                let e = self.call_rt1(builder, self.rt.enum_payload, &[v, zero])?;
                if vrel {
                    self.release(builder, v)?;
                }
                self.emit_unwind_drops_all(builder)?;
                self.return_err(builder, e)?;
                builder.switch_to_block(cont_b);
                // bind: the payload for Ok, the value as-is for non-Result
                // (a reference of the slot's own; the Result is released)
                let bound = match value.ty.as_ref().map(crate::codegen::strip_qual) {
                    Some(crate::check::Type::Result(..)) => self.call_rt1(builder, self.rt.enum_payload, &[v, zero])?,
                    Some(t) if crate::mir::is_concrete(t) => self.call_rt1(builder, self.rt.retain, &[v])?,
                    _ => self.call_rt1(builder, self.rt.with_unwrap, &[v])?,
                };
                if vrel {
                    self.release(builder, v)?;
                }
                let vs = Self::new_var_slot(builder, Repr::Boxed);
                self.slot_store(builder, vs, bound);
                vars.insert(name.clone(), vs);
                self.register_drop(builder, name, vs.slot)?;
            }
            MirStmtKind::CloseAtEnd { name, end } => {
                let vs = *vars.get(name).ok_or("a `with` without its file")?;
                self.drop_scopes.last_mut().ok_or("a `with` outside a block")?.closes.push((vs, end.clone()));
            }
            MirStmtKind::Break => {
                let (_, break_b) = *loops.last().ok_or("break outside loop")?;
                self.close_with_files(builder, self.loop_exit_scope(loops.len()), vars, loops)?;
                self.pop_try_frames_for_loop_exit(builder, loops.len())?;
                self.emit_drops_for_loop_exit(builder, loops.len())?;
                builder.ins().jump(break_b, &[]);
                *terminated = true;
            }
            MirStmtKind::Continue => {
                let (cont_b, _) = *loops.last().ok_or("continue outside loop")?;
                self.close_with_files(builder, self.loop_exit_scope(loops.len()), vars, loops)?;
                self.pop_try_frames_for_loop_exit(builder, loops.len())?;
                self.emit_drops_for_loop_exit(builder, loops.len())?;
                builder.ins().jump(cont_b, &[]);
                *terminated = true;
            }
        }
        Ok(())
    }

    /// A boxed element in a target representation (unboxed and the box
    /// released), or the box itself when boxed is wanted.
    fn tv_to_raw_or_keep(&mut self, builder: &mut FunctionBuilder, boxed: Value, repr: Repr) -> Result<Value, String> {
        if repr == Repr::Boxed {
            return Ok(boxed);
        }
        let raw = self.unbox(builder, boxed, repr)?;
        self.release(builder, boxed)?;
        Ok(raw)
    }

    /// Whether a `range(...)` call steps by 1 or -1: no step argument, or
    /// the literal 1 or -1.
    fn unit_step(iter: &crate::mir::MirExpr) -> bool {
        let MirExprKind::Call { args, .. } = &iter.kind else { return false };
        if args.len() < 3 {
            return true;
        }
        match &args[2].kind {
            MirExprKind::Int(1) => true,
            MirExprKind::UnaryOp { op: crate::ast::UnOp::Neg, e } => matches!(e.kind, MirExprKind::Int(1)),
            _ => false,
        }
    }

    /// `for x in range(...)` with one target and the prelude's `range`:
    /// the raw bounds (lo, hi, step), or None when the loop iterates
    /// anything else.
    fn range_bounds(
        &mut self,
        builder: &mut FunctionBuilder,
        targets: &[String],
        iter: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<Option<(Value, Value, Value)>, String> {
        if targets.len() != 1 {
            return Ok(None);
        }
        let MirExprKind::Call { func, args, keywords } = &iter.kind else { return Ok(None) };
        let MirExprKind::Name(name) = &func.kind else { return Ok(None) };
        if name != "range"
            || !keywords.is_empty()
            || vars.contains_key(name)
            || self.indirect.contains_key(name)
            || self.funcs.contains_key(name)
            || self.globals.contains(name)
        {
            return Ok(None);
        }
        let (lo, hi, step) = match args.len() {
            1 => {
                let n = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                (builder.ins().iconst(types::I64, 0), n, builder.ins().iconst(types::I64, 1))
            }
            2 => {
                let lo = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                let hi = self.lower_as(builder, &args[1], Repr::Int, vars)?;
                (lo, hi, builder.ins().iconst(types::I64, 1))
            }
            3 => {
                let lo = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                let hi = self.lower_as(builder, &args[1], Repr::Int, vars)?;
                let step = self.lower_as(builder, &args[2], Repr::Int, vars)?;
                (lo, hi, step)
            }
            _ => return Ok(None),
        };
        Ok(Some((lo, hi, step)))
    }

    /// A counted loop over raw bounds: `i` from `lo` while `i < hi`
    /// (step > 0) or `i > hi` (step < 0), by `step` (0 panics as
    /// `range()` does). The target is a raw int slot of the body scope.
    #[allow(clippy::too_many_arguments)]
    fn lower_counted_for(
        &mut self,
        builder: &mut FunctionBuilder,
        target: &str,
        lo: Value,
        hi: Value,
        step: Value,
        unit: bool,
        body: &MirBlock,
        vars: &mut Vars,
        terminated: &mut bool,
        loops: &mut Vec<(Block, Block)>,
    ) -> Result<(), String> {
        self.call_rt(builder, self.rt.range_check_step, &[step])?;
        let counter = builder.declare_var(types::I64);
        builder.def_var(counter, lo);
        let cond_b = builder.create_block();
        let body_b = builder.create_block();
        let incr_b = builder.create_block();
        let end_b = builder.create_block();
        builder.ins().jump(cond_b, &[]);
        builder.switch_to_block(cond_b);
        let i_v = builder.use_var(counter);
        let up = builder.ins().icmp(IntCC::SignedLessThan, i_v, hi);
        let down = builder.ins().icmp(IntCC::SignedGreaterThan, i_v, hi);
        let positive = builder.ins().icmp_imm(IntCC::SignedGreaterThan, step, 0);
        let c = builder.ins().select(positive, up, down);
        builder.ins().brif(c, body_b, &[], end_b, &[]);
        builder.switch_to_block(body_b);
        let mut child_vars = vars.clone();
        loops.push((incr_b, end_b));
        self.drop_scopes.push(DropScope::new(&body.drops, loops.len()));
        let vs = Self::new_var_slot(builder, Repr::Int);
        self.slot_store(builder, vs, i_v);
        child_vars.insert(target.to_string(), vs);
        self.borrowed_params.remove(target);
        self.lower_block(builder, body, &mut child_vars, terminated, loops)?;
        if !*terminated {
            let i = self.drop_scopes.len() - 1;
            self.emit_scope_drops(builder, i)?;
        }
        self.drop_scopes.pop();
        loops.pop();
        if !*terminated {
            builder.ins().jump(incr_b, &[]);
        }
        *terminated = false;
        builder.switch_to_block(incr_b);
        let i_v2 = builder.use_var(counter);
        if unit {
            // a step of 1 from i < hi (or -1 from i > hi) stays within
            // an int's range: the plain add keeps the loop tight
            let i_next = builder.ins().iadd(i_v2, step);
            builder.def_var(counter, i_next);
            builder.ins().jump(cond_b, &[]);
        } else {
            // a step past an int's range ends the loop (the last value
            // was the range's last: `range(0, 2**63 - 1, 2**62)`)
            let (i_next, past) = builder.ins().sadd_overflow(i_v2, step);
            builder.def_var(counter, i_next);
            builder.ins().brif(past, end_b, &[], cond_b, &[]);
        }
        builder.switch_to_block(end_b);
        Ok(())
    }

    /// Load a variable: an indirect (`var T`) variable through its
    /// address, else a local stack slot, in the slot's representation;
    /// a global loads retained (boxed).
    fn load_var(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        vars: &Vars,
    ) -> Result<TV, String> {
        if let (false, Some((addr, repr))) = (vars.contains_key(name), self.indirect.get(name).copied()) {
            if let Repr::Enum(id) = repr {
                return Ok(Self::boxed(self.agg_to_box(builder, id, addr)?));
            }
            // a `var` cell is a stack slot, never an array's elements
            let v = builder.ins().load(repr.lir_type(), MemFlagsData::new().with_region(crate::lir::ALIAS_META), addr, 0);
            return Ok(TV { v, repr });
        }
        if let Some(&vs) = vars.get(name) {
            if let Repr::Enum(id) = vs.repr {
                // an enum's aggregate: a fresh box of it
                let addr = builder.ins().stack_addr(self.pointer_type, vs.slot, 0);
                return Ok(Self::boxed(self.agg_to_box(builder, id, addr)?));
            }
            let v = self.slot_load(builder, vs);
            return Ok(TV { v, repr: vs.repr });
        }
        // a top-level binding to a literal, never rebound: the literal
        if let Some(lit) = self.global_consts.get(name).cloned() {
            return self.lower_expr(builder, &lit, vars);
        }
        // a top-level binding: a runtime-managed global
        if let (Some(addr), Some(&repr)) = (self.global_addr(builder, name), self.global_repr.get(name)) {
            if self.global_static.contains_key(name) || self.global_set.contains(name) {
                let bits = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
                return Ok(TV { v: Self::bits_to_raw(builder, bits, repr), repr });
            }
            // a scalar global: its word, once set (else the runtime's
            // NameError, by name)
            let set = builder.ins().load(types::I64, MemFlagsData::new(), addr, 8);
            let (unset_b, ok_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(set, ok_b, &[], unset_b, &[]);
            builder.switch_to_block(unset_b);
            let name_addr = self.str_addr(builder, name)?;
            // the NameError's panic: it does not return
            self.call_rt1(builder, self.rt.global_get, &[name_addr])?;
            builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
            builder.switch_to_block(ok_b);
            let bits = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
            if repr == Repr::Boxed {
                // a box global: its box, retained
                return Ok(TV { v: self.retain(builder, bits)?, repr });
            }
            return Ok(TV { v: Self::bits_to_raw(builder, bits, repr), repr });
        }
        if let Some(&i) = self.global_index.get(name) {
            let name_addr = self.str_addr(builder, name)?;
            let idx = builder.ins().iconst(types::I64, i);
            let v = self.call_rt1(builder, self.rt.global_get_i, &[idx, name_addr])?;
            return Ok(TV { v, repr: Repr::Boxed });
        }
        if self.globals.contains(name) {
            let name_addr = self.str_addr(builder, name)?;
            let v = self.call_rt1(builder, self.rt.global_get, &[name_addr])?;
            return Ok(TV { v, repr: Repr::Boxed });
        }
        Err(format!("undefined variable `{}`", name))
    }

    /// Store a value (already in the slot's representation): an
    /// indirect variable through its address, else a local stack slot,
    /// else a runtime-managed global (boxed).
    fn store_var(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        value: Value,
        vars: &Vars,
    ) -> Result<(), String> {
        if let (false, Some((addr, _))) = (vars.contains_key(name), self.indirect.get(name).copied()) {
            builder.ins().store(MemFlagsData::new().with_region(crate::lir::ALIAS_META), value, addr, 0);
            return Ok(());
        }
        if let Some(vs) = vars.get(name) {
            self.slot_store(builder, *vs, value);
            return Ok(());
        }
        // a top-level binding: a runtime-managed global
        if let (true, Some(Repr::Boxed)) = (self.global_data.contains_key(name), self.global_repr.get(name)) {
            // a box global: it takes the reference, releases the old one
            let addr = self.global_addr(builder, name).ok_or("a global's address")?;
            let keep = value;
            let old = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
            builder.ins().store(MemFlagsData::new(), keep, addr, 0);
            let one = builder.ins().iconst(types::I64, 1);
            builder.ins().store(MemFlagsData::new(), one, addr, 8);
            self.release(builder, old)?;
            return Ok(());
        }
        if let (Some(addr), Some(&repr)) = (self.global_addr(builder, name), self.global_repr.get(name)) {
            let bits = Self::raw_bits(builder, TV { v: value, repr });
            builder.ins().store(MemFlagsData::new(), bits, addr, 0);
            if !self.global_static.contains_key(name) {
                let one = builder.ins().iconst(types::I64, 1);
                builder.ins().store(MemFlagsData::new(), one, addr, 8);
            }
            return Ok(());
        }
        if let Some(&i) = self.global_index.get(name) {
            let idx = builder.ins().iconst(types::I64, i);
            self.call_rt(builder, self.rt.global_set_i, &[idx, value])?;
            return Ok(());
        }
        if self.globals.contains(name) {
            let name_addr = self.str_addr(builder, name)?;
            self.call_rt(builder, self.rt.global_set, &[name_addr, value])?;
            return Ok(());
        }
        Err(format!("undefined variable `{}`", name))
    }

    /// A global's memory ({bits, set}): a compiled program's module
    /// data, a REPL session's cell; None for a global in the runtime's
    /// table.
    fn global_addr(&mut self, builder: &mut FunctionBuilder, name: &str) -> Option<Value> {
        if let Some(&id) = self.global_data.get(name) {
            let gv = self.module.declare_data_in_func(id, builder.func);
            return Some(builder.ins().symbol_value(self.pointer_type, gv));
        }
        let addr = *self.global_cells.get(name)?;
        Some(builder.ins().iconst(self.pointer_type, addr))
    }

    /// The address of a variable's slot (for passing by `var T`).
    fn var_addr(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        vars: &Vars,
    ) -> Result<Value, String> {
        if let (false, Some((addr, _))) = (vars.contains_key(name), self.indirect.get(name)) {
            return Ok(*addr);
        }
        let vs = vars.get(name).ok_or_else(|| format!("undefined variable `{}`", name))?;
        Ok(builder.ins().stack_addr(self.pointer_type, vs.slot, 0))
    }


    /// The kind byte of a parameter's representation, for the dynamic-call
    /// guard (core.c's pat_call_closure): 'b' boxed (unchecked), the
    /// scalar kind letters, or a fixed-width numeric's box tag.
    fn repr_kind(r: &Repr) -> char {
        match r {
            Repr::Boxed | Repr::Enum(_) | Repr::Addr(_) => 'b',
            Repr::Int => 'i',
            Repr::Float => 'f',
            Repr::Bool => 'o',
            Repr::Char => 'c',
            Repr::Ptr => 'p',
            Repr::Fix(n) => char::from_u32(n.tag() as u32).unwrap_or('b'),
        }
    }

    /// The kinds string of `params` (their kind bytes) for pat_closure_new /
    /// pat_fn_new, and their count.
    fn kinds_of(&self, params: &[Repr]) -> (String, i64) {
        (params.iter().map(|r| Self::repr_kind(r)).collect(), params.len() as i64)
    }

    /// Load a name: a variable (local or indirect), or a payload-less
    /// enum variant (`Red`, `None`, ...) constructed on the spot.
    fn lower_name_value(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        vars: &Vars,
    ) -> Result<TV, String> {
        if vars.contains_key(name) || self.indirect.contains_key(name) || self.globals.contains(name) {
            return self.load_var(builder, name, vars);
        }
        // a std.math constant
        if let Some((_, v)) = crate::num::MATH_CONST.iter().find(|(c, _)| *c == name) {
            return Ok(TV { v: builder.ins().f64const(*v), repr: Repr::Float });
        }
        if let Some((enum_name, 0)) = self.variants.get(name).cloned() {
            let enum_addr = self.str_addr(builder, &enum_name)?;
            let variant_addr = self.str_addr(builder, name)?;
            let null = builder.ins().iconst(self.pointer_type, 0);
            let zero = builder.ins().iconst(types::I64, 0);
            let v = self.call_rt1(builder, self.rt.enum_new, &[enum_addr, variant_addr, null, zero])?;
            return Ok(TV { v, repr: Repr::Boxed });
        }
        // a function value (`f = helper`): a closure over the function's
        // trampoline (no captures)
        if self.funcs.contains_key(name) {
            let tramp_addr = self.fn_tramp_addr(builder, name)?;
            let name_addr = self.str_addr(builder, name)?;
            let (direct, sig) = self.direct_entry_words(builder, name, 0)?;
            let (mut kinds, nargs) = match self.func_sigs.get(name) {
                Some((ps, _)) => self.kinds_of(ps),
                None => (String::new(), 0),
            };
            // after the kind bytes, a NUL, then the parameter names
            // (runtime/c/internal.h, ClosureData.kinds)
            if let Some(names) = self.func_param_names.get(name) {
                kinds.push('\0');
                kinds.push_str(&names.join(","));
                // the constraints' section is always there (empty when
                // none): a reader never goes past the string
                kinds.push('\0');
                if let Some(c) = self.func_param_constraints.get(name) {
                    kinds.push_str(c);
                }
                // then the defaults' section, always there too
                kinds.push('\0');
                if let Some(d) = self.func_param_defaults.get(name) {
                    kinds.push_str(d);
                }
            }
            let nargs_v = builder.ins().iconst(types::I64, nargs);
            let kinds_addr = self.str_addr(builder, &kinds)?;
            let v = self.call_rt1(builder, self.rt.fn_new, &[tramp_addr, direct, sig, name_addr, nargs_v, kinds_addr])?;
            return Ok(TV { v, repr: Repr::Boxed });
        }
        // a type as a value (`type(x) == int`, `== Vec2`, `== Option`):
        // a type descriptor named like the interpreter's
        if crate::codegen::is_builtin_type_name(name)
            || self.classes.contains_key(name)
            || self.variants.values().any(|(e, _)| e == name)
        {
            let name_addr = self.str_addr(builder, name)?;
            let v = self.call_rt1(builder, self.rt.type_named, &[name_addr])?;
            return Ok(TV { v, repr: Repr::Boxed });
        }
        Err(format!("undefined variable `{}`", name))
    }

    /// The address of a top-level function's trampoline
    /// (`name__t(caps, args, nargs) -> Result`), created on first use.
    /// Used for function values, async calls (Futures) and `spawn`.
    /// The address of an async function's future trampoline
    /// (`{name}__ft`): `fn_tramp_addr`'s, but an `own` argument is taken
    /// from the future (which keeps the others) and dropped by the call.
    fn future_tramp_addr(&mut self, builder: &mut FunctionBuilder, name: &str) -> Result<Value, String> {
        let key = format!("{}__ft", name);
        let tid = match self.fn_tramps.get(&key) {
            Some(tid) => *tid,
            None => {
                let fid = *self.funcs.get(name).ok_or_else(|| format!("Cranelift backend: function `{}` not found", name))?;
                let n_total = *self.func_param_counts.get(name).ok_or_else(|| format!("Cranelift backend: function `{}` not found", name))?;
                let wraps_ok = !self.func_throws.get(name).copied().unwrap_or(false);
                let abi = self.func_sigs.get(name).cloned().unwrap_or((vec![Repr::Boxed; n_total], Repr::Boxed));
                self.tramp_hands_over = true;
                let tid = self.lower_lambda_trampoline(&key, fid, 0, n_total, wraps_ok, &abi);
                self.tramp_hands_over = false;
                let tid = tid?;
                self.fn_tramps.insert(key, tid);
                tid
            }
        };
        let func_ref = self.module.declare_func_in_func(tid, builder.func);
        Ok(builder.ins().func_addr(self.pointer_type, func_ref))
    }

    fn fn_tramp_addr(&mut self, builder: &mut FunctionBuilder, name: &str) -> Result<Value, String> {
        let fid = self
            .funcs
            .get(name)
            .copied()
            .ok_or_else(|| format!("Cranelift backend: function `{}` not found", name))?;
        let n_total = self
            .func_param_counts
            .get(name)
            .copied()
            .ok_or_else(|| format!("Cranelift backend: function `{}` not found", name))?;
        let tramp_name = format!("{}__t", name);
        let tid = match self.fn_tramps.get(name) {
            Some(tid) => *tid,
            None => {
                // a closure call uniformly returns a Result: a
                // non-throwing target's raw return is wrapped in Ok
                let wraps_ok = !self.func_throws.get(name).copied().unwrap_or(false);
                let abi = self.func_sigs.get(name).cloned().unwrap_or((vec![Repr::Boxed; n_total], Repr::Boxed));
                let tid = self.lower_lambda_trampoline(&tramp_name, fid, 0, n_total, wraps_ok, &abi)?;
                self.fn_tramps.insert(name.to_string(), tid);
                tid
            }
        };
        let func_ref = self.module.declare_func_in_func(tid, builder.func);
        Ok(builder.ins().func_addr(self.pointer_type, func_ref))
    }

    /// `spawn <expr>` / `spawn_blocking(<expr>)`: the expression is
    /// lifted into a generated function `__spawnN(captured...) ->
    /// Result` (body: `return <expr>` — a raise inside is `return Err`;
    /// the captured enclosing variables are passed by value, boxed, a
    /// snapshot for the worker thread), and the task runs it on the
    /// pool through its trampoline: `pat_spawn_async(tramp, captured,
    /// n)`. The trampoline's Result is the task's outcome (join/await
    /// re-raise).
    fn lower_spawn(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<TV, String> {
        let span = expr.span;
        let body = MirBlock {
            stmts: vec![MirStmt { kind: MirStmtKind::Return { value: Some(expr.clone()) }, span }],
            drops: vec![],
        };
        let (reads, rebinds) = crate::mir::capture_analysis(&body, &|n| {
            vars.contains_key(n) || self.indirect.contains_key(n)
        });
        if !rebinds.is_empty() {
            return Err("Cranelift backend: a spawned expression cannot assign captured variables".to_string());
        }
        self.spawn_counter += 1;
        let name = format!("__spawn{}", self.spawn_counter);
        // a value the spawn moves (`spawn g(move c)`, a temporary
        // argument) goes to the task: an `own` parameter of the lifted
        // function, handed over by its trampoline, which its call takes
        let mut moved: HashSet<String> = HashSet::new();
        expr.walk(&mut |x| {
            if let MirExprKind::Move { name } = &x.kind {
                moved.insert(name.clone());
            }
        });
        let owns: Vec<bool> = reads.iter().map(|n| moved.contains(n) && vars.contains_key(n)).collect();
        // a moved value the spawned call only borrows stays in the lifted
        // function's own parameter for the call (registered in its panic
        // frame, dropped when the task's call ends or unwinds), not in a
        // temporary of the call, which a panic in the callee would skip;
        // an `own` parameter of a known callee takes it
        let mut body = body;
        if let Some(MirStmt { kind: MirStmtKind::Return { value: Some(e) }, .. }) = body.stmts.first_mut() {
            if let MirExprKind::Call { func, args, .. } = &mut e.kind {
                let callee_owns = match &func.kind {
                    MirExprKind::Name(g) => self.funcs.get(g).and_then(|fid| self.own_params.get(&fid.as_u32())).cloned().unwrap_or_default(),
                    _ => vec![],
                };
                for (i, a) in args.iter_mut().enumerate() {
                    if let MirExprKind::Move { name: n } = &a.kind {
                        let owned_capture = reads.iter().zip(&owns).any(|(r, o)| *o && r == n);
                        if owned_capture && !callee_owns.get(i).copied().unwrap_or(false) {
                            a.kind = MirExprKind::Name(n.clone());
                        }
                    }
                }
            }
        }
        let lifted = MirFunc {
            name: name.clone(),
            type_params: vec![],
            params: reads
                .iter()
                .zip(&owns)
                .map(|(n, own)| {
                    let any = Box::new(crate::ast::TypeExpr::Name("any".to_string()));
                    crate::ast::Param {
                        kind: ParamKind::Normal {
                            name: n.clone(),
                            ty: Some(if *own { crate::ast::TypeExpr::Own(any) } else { crate::ast::TypeExpr::Ref(any) }),
                            default: None,
                        },
                    }
                })
                .collect(),
            ret: None,
            throws: vec![crate::ast::TypeExpr::Name("any".to_string())],
            doc: None,
            body,
            is_async: false,
            is_export: false,
            decorators: vec![],
            sig: None,
        };
        // the task's trampoline hands the captures boxed: an all-boxed ABI
        let abi = (vec![Repr::Boxed; reads.len()], Repr::Boxed);
        // defining the lifted function clobbers per-function state —
        // save and restore the enclosing function's
        let saved_indirect = std::mem::take(&mut self.indirect);
        let saved_crr = self.current_returns_result;
        let fid = self.declare_function_named(&lifted, &name, true, &abi)?;
        let hands_over = owns.iter().any(|o| *o);
        if hands_over {
            self.own_params.insert(fid.as_u32(), owns.clone());
        }
        self.define_function_named(&lifted, &name, fid, true, false, &abi)?;
        self.indirect = saved_indirect;
        self.current_returns_result = saved_crr;
        self.func_param_counts.insert(name.clone(), reads.len());
        self.func_throws.insert(name.clone(), true);
        self.func_sigs.insert(name.clone(), abi);
        let tramp_addr = if hands_over { self.future_tramp_addr(builder, &name)? } else { self.fn_tramp_addr(builder, &name)? };
        // the captured values (by value, boxed) are the task's argument
        // array; a moved one leaves the spawner's scope
        let captured: Vec<crate::mir::MirExpr> = reads
            .iter()
            .zip(&owns)
            .map(|(n, own)| crate::mir::MirExpr {
                ty: None,
                kind: if *own { MirExprKind::Move { name: n.clone() } } else { MirExprKind::Name(n.clone()) },
                span,
            })
            .collect();
        let (arr, n, temps) = self.lower_args_array(builder, &captured, vars)?;
        // the spawn's place, for the panic of a handle dropped unended
        let site = self.str_addr(builder, &crate::modules::place_text(span))?;
        let task = self.call_rt1(builder, self.rt.spawn_async, &[tramp_addr, arr, n, site])?;
        self.release_all(builder, &temps)?;
        Ok(TV { v: task, repr: Repr::Boxed })
    }

    /// Evaluate call args into a stack-allocated array of boxes the
    /// callee borrows; returns (array address, nargs, the temporaries
    /// to release after the call). Used by method and closure calls,
    /// spawn and async calls.
    fn lower_args_array(
        &mut self,
        builder: &mut FunctionBuilder,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<(Value, Value, Vec<Value>), String> {
        self.lower_args_array_n(builder, args, vars, args.len())
    }

    /// Like `lower_args_array`, but the stack array has `total` slots
    /// (one extra for a dynamic method call: the trampoline hands a
    /// changed `var self` back in the slot past the last argument).
    fn lower_args_array_n(
        &mut self,
        builder: &mut FunctionBuilder,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
        total: usize,
    ) -> Result<(Value, Value, Vec<Value>), String> {
        let nargs = args.len();
        let mut temps = Vec::new();
        if total == 0 {
            let null = builder.ins().iconst(self.pointer_type, 0);
            let zero = builder.ins().iconst(types::I64, 0);
            return Ok((null, zero, temps));
        }
        let slot = builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            (total * 8) as u32,
            3,
        ));
        for (i, a) in args.iter().enumerate() {
            let (v, rel) = self.lower_boxed(builder, a, vars)?;
            if rel {
                self.push_temp(builder, &mut temps, v, a)?;
            }
            builder.ins().stack_store(self.pointer_type, v, slot, (i * 8) as i32);
        }
        let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
        let n = builder.ins().iconst(types::I64, nargs as i64);
        Ok((addr, n, temps))
    }

    /// Evaluate args into an array of boxed references the callee takes
    /// (a constructor: enum variants, tuples). Each value is guarded: a
    /// later argument that raises releases the ones before it; after a
    /// successful call the caller disarms them (the callee took them).
    fn lower_args_array_owned(
        &mut self,
        builder: &mut FunctionBuilder,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<(Value, Value, Vec<Value>), String> {
        let nargs = args.len();
        let mut temps = Vec::new();
        if nargs == 0 {
            let null = builder.ins().iconst(self.pointer_type, 0);
            let zero = builder.ins().iconst(types::I64, 0);
            return Ok((null, zero, temps));
        }
        let slot = builder.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            (nargs * 8) as u32,
            3,
        ));
        for (i, a) in args.iter().enumerate() {
            let v = self.lower_owned_boxed(builder, a, vars)?;
            if !self.cover_taken(builder, v, a, &args[i + 1..])? {
                self.pending_temps.push(v);
            }
            temps.push(v);
            builder.ins().stack_store(self.pointer_type, v, slot, (i * 8) as i32);
        }
        let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
        let n = builder.ins().iconst(types::I64, nargs as i64);
        Ok((addr, n, temps))
    }

    fn release_all(&mut self, builder: &mut FunctionBuilder, temps: &[Value]) -> Result<(), String> {
        for v in temps {
            self.release(builder, *v)?;
            self.let_go(*v);
        }
        self.pending_temps.retain(|p| !temps.contains(p));
        Ok(())
    }

    /// Guard an owned temporary, `e`'s value, so an error path releases it
    /// too: in the panic frame when it can run a `drop` (`cover`: a panic
    /// drops it as well), else recorded in `pending_temps` (released by
    /// `emit_drops_all` if a later sub-expression raises before the
    /// consumer ran).
    fn guard_temp(&mut self, builder: &mut FunctionBuilder, v: Value, e: &crate::mir::MirExpr) -> Result<(), String> {
        if !self.cover(builder, v, e)? {
            self.pending_temps.push(v);
        }
        Ok(())
    }

    /// Guard and record an owned temporary (for `release_all` after the
    /// consumer used it).
    fn push_temp(&mut self, builder: &mut FunctionBuilder, temps: &mut Vec<Value>, v: Value, e: &crate::mir::MirExpr) -> Result<(), String> {
        self.guard_temp(builder, v, e)?;
        temps.push(v);
        Ok(())
    }

    /// Hand over a guarded temporary (a constructor or an `own` parameter
    /// took it): no release.
    fn disarm_temp(&mut self, builder: &mut FunctionBuilder, v: Value) {
        self.uncover(builder, v);
        self.let_go(v);
        self.pending_temps.retain(|p| *p != v);
    }

    /// Hand over guarded temporaries (a constructor took them): no release.
    fn disarm_all(&mut self, builder: &mut FunctionBuilder, temps: &[Value]) {
        for v in temps {
            self.disarm_temp(builder, *v);
        }
    }

    /// A one-argument runtime helper on a boxed argument: the result
    /// boxed.
    fn call_boxed1(
        &mut self,
        builder: &mut FunctionBuilder,
        fid: FuncId,
        a: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<TV, String> {
        let (v, rel) = self.lower_boxed(builder, a, vars)?;
        let out = self.call_rt1(builder, fid, &[v])?;
        if rel {
            self.release(builder, v)?;
        }
        Ok(TV { v: out, repr: Repr::Boxed })
    }

    fn boxed(v: Value) -> TV {
        TV { v, repr: Repr::Boxed }
    }

    /// The static class of a receiver expression (through `ref` / `own`
    /// qualifiers), when the checker knows it.
    fn static_type_name(&self, e: &crate::mir::MirExpr) -> Option<String> {
        use crate::check::Type;
        let t = e.ty.as_ref()?;
        let t = match t {
            Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => &**inner,
            t => t,
        };
        match t {
            // an instance of a generic class (`Pair[int, float]`), else
            // the class (a type argument not known here, a runtime class)
            Type::Class(n, args) => {
                let inst = crate::codegen::class_instance_name(n, args);
                Some(if self.classes.contains_key(&inst) { inst } else { n.clone() })
            }
            Type::Enum(n, _) => Some(n.clone()),
            _ => None,
        }
    }

    /// A field's index in its class, when the receiver's class is known.
    fn field_index(&self, recv: &crate::mir::MirExpr, field: &str) -> Option<usize> {
        let class = self.static_type_name(recv)?;
        let fields = self.classes.get(&class)?;
        fields.iter().position(|f| f == field)
    }

    /// A raw value's payload bits as an i64 (a float's bits, a bool
    /// zero-extended).
    fn raw_bits(builder: &mut FunctionBuilder, tv: TV) -> Value {
        match tv.repr {
            Repr::Float => builder.ins().bitcast(types::I64, MemFlagsData::new(), tv.v),
            Repr::Bool => builder.ins().uextend(types::I64, tv.v),
            _ => tv.v,
        }
    }

    /// The storage-kind char of a raw representation (core.c).
    fn kind_char(repr: Repr) -> i64 {
        match repr {
            Repr::Int => 'i' as i64,
            Repr::Float => 'f' as i64,
            Repr::Bool => 'o' as i64,
            Repr::Char => 'c' as i64,
            Repr::Fix(k) => b"124BHIQegF"[(k.tag() - 25) as usize] as i64,
            // a bare address, no reference counted
            Repr::Ptr => 'p' as i64,
            Repr::Boxed | Repr::Enum(_) | Repr::Addr(_) => 'b' as i64,
        }
    }

    /// The value of a `ptr[T]`'s element at `addr` (std.ptr), at its
    /// width; a box type's is retained unless it is taken.
    fn ptr_load(&mut self, builder: &mut FunctionBuilder, addr: Value, r: Repr, retain: bool) -> Result<TV, String> {
        self.ptr_load_in(builder, addr, r, retain, 0)
    }

    /// The memory class of an access through the pointer `p`: the program's
    /// own is `PTR_ELEMENT`, the runtime library's (its structures' words)
    /// any memory.
    fn element_region(p: &crate::mir::MirExpr) -> u8 {
        match &p.kind {
            _ if crate::codegen::library_index_of_file(p.span.file).is_some() => 0,
            MirExprKind::Call { func, .. } if matches!(&func.kind, MirExprKind::Name(f) if f == crate::c_layout::PTR_FIELD_PACKED) => crate::lir::PTR_PACKED,
            _ => crate::lir::PTR_ELEMENT,
        }
    }

    /// ptr_load of a memory class (lir::ALIAS_META, ALIAS_DATA, PTR_ELEMENT;
    /// 0: any).
    fn ptr_load_in(&mut self, builder: &mut FunctionBuilder, addr: Value, r: Repr, retain: bool, region: u8) -> Result<TV, String> {
        use crate::num::Num;
        let f = MemFlagsData::new().with_region(region);
        let v = match r {
            Repr::Float => builder.ins().load(types::F64, f, addr, 0),
            Repr::Bool => {
                let x = builder.ins().load(types::I64, f, addr, 0);
                builder.ins().icmp_imm(IntCC::NotEqual, x, 0)
            }
            Repr::Fix(Num::F32) => {
                let x = builder.ins().load(types::F32, f, addr, 0);
                let d = builder.ins().fpromote(types::F64, x);
                builder.ins().bitcast(types::I64, MemFlagsData::new(), d)
            }
            Repr::Fix(k) => match (k.bytes(), k.is_signed()) {
                (1, true) => builder.ins().sload8(types::I64, f, addr, 0),
                (1, false) => builder.ins().uload8(types::I64, f, addr, 0),
                (2, true) => builder.ins().sload16(types::I64, f, addr, 0),
                (2, false) => builder.ins().uload16(types::I64, f, addr, 0),
                (4, true) => builder.ins().sload32(f, addr, 0),
                (4, false) => builder.ins().uload32(f, addr, 0),
                _ => builder.ins().load(types::I64, f, addr, 0),
            },
            Repr::Boxed => {
                let x = builder.ins().load(types::I64, f, addr, 0);
                if retain {
                    self.retain(builder, x)?
                } else {
                    x
                }
            }
            _ => builder.ins().load(types::I64, f, addr, 0),
        };
        Ok(TV { v, repr: r })
    }

    /// Store a value of a `ptr[T]`'s element representation at `addr`, an
    /// access of a memory class.
    fn ptr_store_in(builder: &mut FunctionBuilder, addr: Value, tv: TV, region: u8) {
        use crate::num::Num;
        let f = MemFlagsData::new().with_region(region);
        match tv.repr {
            Repr::Bool => {
                let x = builder.ins().uextend(types::I64, tv.v);
                builder.ins().store(f, x, addr, 0);
            }
            Repr::Fix(Num::F32) => {
                let d = builder.ins().bitcast(types::F64, MemFlagsData::new(), tv.v);
                let x = builder.ins().fdemote(types::F32, d);
                builder.ins().store(f, x, addr, 0);
            }
            Repr::Fix(k) if k.bytes() == 1 => {
                builder.ins().istore8(f, tv.v, addr, 0);
            }
            Repr::Fix(k) if k.bytes() == 2 => {
                builder.ins().istore16(f, tv.v, addr, 0);
            }
            Repr::Fix(k) if k.bytes() == 4 => {
                builder.ins().istore32(f, tv.v, addr, 0);
            }
            _ => {
                builder.ins().store(f, tv.v, addr, 0);
            }
        }
    }

    /// A ptr[simd]'s element at an address: a new simd box of its packed
    /// lanes (the lane tag and N).
    fn simd_load(&mut self, builder: &mut FunctionBuilder, at: Value, (tag, n): (i64, i64)) -> Result<TV, String> {
        let t = builder.ins().iconst(types::I64, tag);
        let n = builder.ins().iconst(types::I64, n);
        Ok(Self::boxed(self.call_rt1(builder, self.rt.simd_load, &[t, n, at])?))
    }

    /// The address of a `ptr[T]` expression's element at an index.
    fn ptr_slot(&mut self, builder: &mut FunctionBuilder, p: &crate::mir::MirExpr, i: &crate::mir::MirExpr, w: i64, vars: &Vars) -> Result<Value, String> {
        let base = self.lower_as(builder, p, Repr::Ptr, vars)?;
        // the runtime library's own pointers are not checked (its
        // structures' words, its arrays' elements: the hot paths)
        if crate::codegen::library_index_of_file(p.span.file).is_some() {
            let i = self.lower_as(builder, i, Repr::Int, vars)?;
            let off = builder.ins().imul_imm(i, w);
            return Ok(builder.ins().iadd(base, off));
        }
        // (a field's pointer: `lower_intrinsic` checked the class's)
        if !crate::c_layout::is_field(p) {
            self.ptr_null_check(builder, base)?;
        }
        let i = self.lower_as(builder, i, Repr::Int, vars)?;
        let off = builder.ins().imul_imm(i, w);
        Ok(builder.ins().iadd(base, off))
    }

    /// The address of the element at index `i` of the pointer `p`, whose
    /// address is `base` (both lowered already).
    fn ptr_element(&mut self, builder: &mut FunctionBuilder, p: &crate::mir::MirExpr, base: Value, i: Value, w: i64) -> Result<Value, String> {
        if crate::codegen::library_index_of_file(p.span.file).is_none() {
            self.ptr_null_check(builder, base)?;
        }
        let off = builder.ins().imul_imm(i, w);
        Ok(builder.ins().iadd(base, off))
    }

    /// The call of a panic with a message, or with `default`. Without an
    /// operating system a constant message is its bytes: the str of a
    /// literal is made by the initialization, and `malloc`, which runs
    /// before it, may panic.
    fn lower_panic(&mut self, builder: &mut FunctionBuilder, msg: Option<&crate::mir::MirExpr>, default: &str, vars: &mut Vars) -> Result<(), String> {
        let constant = match msg {
            None => Some(default),
            Some(crate::mir::MirExpr { kind: MirExprKind::Str(s), .. }) => Some(s.as_str()),
            _ => None,
        };
        if let Some(s) = constant.filter(|_| crate::codegen::build_ctx().boot_code) {
            let text = self.str_addr(builder, s)?;
            return self.call_rt(builder, self.rt.panic_msg, &[text]).map(|_| ());
        }
        let v = match (msg, constant) {
            (Some(m), _) => self.lower_boxed(builder, m, vars)?.0,
            (None, _) => self.lower_str_literal(builder, default)?,
        };
        self.call_rt(builder, self.rt.panic_obj, &[v]).map(|_| ())
    }

    /// `alloc(n)` of `w`-byte elements: the room, or the panic of
    /// `pat_ptr_realloc` when its bytes overflow or there is no memory.
    /// The text is a constant: nothing is allocated for it.
    fn lower_alloc(&mut self, builder: &mut FunctionBuilder, n: Value, w: i64) -> Result<Value, String> {
        let one = builder.ins().iconst(types::I64, 1);
        let n = builder.ins().smax(n, one);
        let (room_b, full_b, ok_b) = (builder.create_block(), builder.create_block(), builder.create_block());
        let fits = builder.ins().icmp_imm(IntCC::SignedLessThanOrEqual, n, crate::codegen::build_ctx().size_max / w.max(1));
        builder.ins().brif(fits, room_b, &[], full_b, &[]);
        builder.seal_block(room_b);
        builder.switch_to_block(room_b);
        let width = builder.ins().iconst(types::I64, w);
        let p = self.call_rt1(builder, self.rt.calloc, &[n, width])?;
        let none = builder.ins().icmp_imm(IntCC::Equal, p, 0);
        builder.ins().brif(none, full_b, &[], ok_b, &[]);
        builder.seal_block(full_b);
        builder.seal_block(ok_b);
        builder.switch_to_block(full_b);
        let msg = self.str_addr(builder, "RuntimeError: out of memory")?;
        self.call_rt(builder, self.rt.panic_msg, &[msg])?;
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        Ok(p)
    }

    /// PAT_DEBUG_PTR's check of a pointer about to be read or written.
    fn ptr_null_check(&mut self, builder: &mut FunctionBuilder, base: Value) -> Result<(), String> {
        // PAT_DEBUG_PTR=1: panic on a null pointer instead of faulting
        // (the interpreter always checks; runtime/c's pat_ptr_debug)
        let did = self.ptr_debug.expect("pat_ptr_dbg declared in lower_module");
        let gv = self.module.declare_data_in_func(did, builder.func);
        let flag_addr = builder.ins().symbol_value(self.pointer_type, gv);
        let flag = builder.ins().load(types::I32, MemFlagsData::new(), flag_addr, 0);
        let enabled = builder.ins().icmp_imm(IntCC::NotEqual, flag, 0);
        let (chk_b, cont_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(enabled, chk_b, &[], cont_b, &[]);
        builder.switch_to_block(chk_b);
        let isnull = builder.ins().icmp_imm(IntCC::Equal, base, 0);
        let (panic_b, ok_b) = (builder.create_block(), builder.create_block());
        builder.ins().brif(isnull, panic_b, &[], ok_b, &[]);
        builder.switch_to_block(panic_b);
        let msg = self.str_addr(builder, "RuntimeError: access through a null pointer")?;
        self.call_rt(builder, self.rt.panic_msg, &[msg])?;
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        builder.ins().jump(cont_b, &[]);
        builder.switch_to_block(cont_b);
        builder.seal_block(chk_b);
        builder.seal_block(panic_b);
        builder.seal_block(ok_b);
        builder.seal_block(cont_b);
        Ok(())
    }

    /// A box field of a variable's object (`ctx.index`) as a borrowed
    /// box: the variable holds the object, and the object its field, for
    /// the statement (the borrow checker keeps both from being mutated
    /// meanwhile), so nothing is retained — a retain and release per use
    /// are atomic once threads run, on a box all of them may share. None
    /// for any other expression, or when the object is a temporary.
    fn borrowed_box_field(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<Option<Value>, String> {
        let MirExprKind::Attr { value, name } = &e.kind else { return Ok(None) };
        let Some(i) = self.field_index(value, name) else { return Ok(None) };
        if !matches!(value.kind, MirExprKind::Name(_)) || !self.field_is_box(value, i) || self.expr_repr(e) != Repr::Boxed {
            return Ok(None);
        }
        let (v, vrel) = self.lower_boxed(builder, value, vars)?;
        if vrel {
            self.release(builder, v)?;
            return Ok(None);
        }
        let slot = self.field_slot_addr(builder, v, i);
        Ok(Some(builder.ins().load(types::I64, MemFlagsData::new(), slot, 0)))
    }

    /// A list's element read whose element is a box of its own (the
    /// runtime library's `__list_get__T(xs, i)` of a class held by
    /// reference or of a list): (the list, the index). The list's slot
    /// holds the very box a field read or an element read goes to.
    fn box_elem_read<'e>(&self, e: &'e crate::mir::MirExpr) -> Option<(&'e crate::mir::MirExpr, &'e crate::mir::MirExpr)> {
        use crate::check::Type;
        let MirExprKind::Call { func, args, keywords } = &e.kind else { return None };
        if !keywords.is_empty() || args.len() != 2 || !matches!(&func.kind, MirExprKind::Name(g) if g.starts_with("__list_get__")) {
            return None;
        }
        if !matches!(e.ty.as_ref().map(crate::codegen::strip_qual), Some(Type::Class(..) | Type::List(_))) || self.expr_repr(e) != Repr::Boxed || !self.funcs.contains_key("__list_box_at") {
            return None;
        }
        Some((&args[0], &args[1]))
    }

    /// Can `e` be read as a borrowed box (`lower_recv`)? A chain of
    /// element reads (`xs[i]`, of a box type, at an index that runs
    /// nothing) and box fields (`.f`) above a `stable_base`, evaluated
    /// first. Nothing runs between the first borrowed read and the
    /// consumer's last use of the box, so nothing can remove or replace
    /// what the chain reads: the list or the object holding each link
    /// holds it throughout.
    fn borrow_chain(&self, e: &crate::mir::MirExpr, vars: &Vars) -> bool {
        if let Some((xs, i)) = self.box_elem_read(e) {
            return self.runs_nothing(i, vars) && (self.borrow_chain(xs, vars) || self.stable_base(xs));
        }
        match &e.kind {
            MirExprKind::Attr { value, name } => {
                self.class_layout(value).is_none()
                    && self.expr_repr(e) == Repr::Boxed
                    && self.field_index(value, name).is_some_and(|i| self.field_is_box(value, i))
                    && self.borrow_chain(value, vars)
            }
            _ => false,
        }
    }

    /// The list a borrow chain starts from, held by something other
    /// than the statement, so that its release after the use (a global
    /// loads retained) frees nothing, and the drops happen when they
    /// did: a variable (a local, a parameter, a global), a box field of
    /// one, the value behind an Arc, an Rc or a guard a variable holds
    /// (`__sync_get`, `__guard_get`: a lock held for the statement). Not
    /// a call's result, the statement's alone: released after the use,
    /// it would free its other elements later than before.
    fn stable_base(&self, e: &crate::mir::MirExpr) -> bool {
        match &e.kind {
            MirExprKind::Name(_) => true,
            MirExprKind::Attr { value, name } => {
                self.class_layout(value).is_none() && self.field_index(value, name).is_some_and(|i| self.field_is_box(value, i)) && self.stable_base(value)
            }
            MirExprKind::Call { func, args, keywords } => {
                keywords.is_empty()
                    && matches!(&func.kind, MirExprKind::Name(g) if g.starts_with("__sync_get__") || g.starts_with("__guard_get__"))
                    && matches!(args.as_slice(), [a] if matches!(a.kind, MirExprKind::Name(_)))
            }
            _ => false,
        }
    }

    /// Does a value of this type run no code when it goes (a scalar, a
    /// string, a list, a set, a dict, a tuple or an option of them)? A
    /// store that releases one through a borrowed receiver cannot then
    /// end the receiver's life at another moment than before.
    fn drop_free(t: Option<&crate::check::Type>) -> bool {
        use crate::check::Type;
        match t.map(crate::codegen::strip_qual) {
            Some(Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Char | Type::Str) => true,
            Some(Type::List(x) | Type::Set(x) | Type::Option(x)) => Self::drop_free(Some(x)),
            Some(Type::Dict(k, v)) => Self::drop_free(Some(k)) && Self::drop_free(Some(v)),
            Some(Type::Tuple(ts)) => ts.iter().all(|t| Self::drop_free(Some(t))),
            _ => false,
        }
    }

    /// Does evaluating `e` run nothing that could change a place: no
    /// user code (no call, no operator of a class, no Display), no move,
    /// no store? Literals, names, known fields, scalar operators, and
    /// the library's list readers (`__list_get__T`, `__list_len__T`).
    /// Stricter than `calls_nothing`, which admits operators on any type.
    fn runs_nothing(&self, e: &crate::mir::MirExpr, vars: &Vars) -> bool {
        let scalar = |x: &crate::mir::MirExpr| matches!(self.expr_repr(x), Repr::Int | Repr::Float | Repr::Bool | Repr::Char | Repr::Fix(_));
        match &e.kind {
            MirExprKind::Int(_) | MirExprKind::Float(_) | MirExprKind::NumLit(..) | MirExprKind::Bool(_) | MirExprKind::Char(_) | MirExprKind::Name(_) => true,
            MirExprKind::Attr { value, name } => self.field_index(value, name).is_some() && self.runs_nothing(value, vars),
            MirExprKind::UnaryOp { e: x, .. } | MirExprKind::Not(x) => scalar(x) && self.runs_nothing(x, vars),
            MirExprKind::BinOp { l, r, .. } => scalar(l) && scalar(r) && self.runs_nothing(l, vars) && self.runs_nothing(r, vars),
            MirExprKind::Compare { ops, operands } => {
                !ops.iter().any(|o| matches!(o, crate::ast::CompOp::In | crate::ast::CompOp::NotIn))
                    && operands.iter().all(|x| scalar(x) && self.runs_nothing(x, vars))
            }
            MirExprKind::BoolOp { values, .. } => values.iter().all(|x| scalar(x) && self.runs_nothing(x, vars)),
            MirExprKind::Call { func, args, keywords } if keywords.is_empty() => {
                matches!(&func.kind, MirExprKind::Name(g) if g.starts_with("__list_get__") || g.starts_with("__list_len__"))
                    && args.iter().all(|a| self.runs_nothing(a, vars))
            }
            _ => false,
        }
    }

    /// The receiver of a field read or write, or the list of an element
    /// read, store or length, as a box the consumer uses at once, with
    /// nothing run in between: (the box, what to release after the
    /// use). A `borrow_chain` is read without a retain — `ps[i].x`,
    /// `a[i][k]`, `xs[i].items[j]` — and its base, when loaded retained
    /// (a global, the value behind an Arc or a guard), is what is
    /// released, after the use: it holds the chain. Anything else as
    /// `lower_boxed` gives it.
    fn lower_recv(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<(Value, Option<Value>), String> {
        if self.borrow_chain(e, vars) {
            if let Some((xs, i)) = self.box_elem_read(e) {
                let (l, root) = self.lower_recv(builder, xs, vars)?;
                let i = self.lower_as(builder, i, Repr::Int, vars)?;
                let b = self.call_library(builder, "__list_box_at", &[Self::boxed(l), TV { v: i, repr: Repr::Int }])?;
                return Ok((b.v, root));
            }
            if let MirExprKind::Attr { value, name } = &e.kind {
                let i = self.field_index(value, name).unwrap();
                let (v, root) = self.lower_recv(builder, value, vars)?;
                let slot = self.field_slot_addr(builder, v, i);
                return Ok((builder.ins().load(types::I64, Self::field_flags(), slot, 0), root));
            }
        }
        let (v, rel) = self.lower_boxed(builder, e, vars)?;
        Ok((v, rel.then_some(v)))
    }

    /// A pointer field of a variable's object as a raw pointer
    /// (`ix.words[i]`, `ix.words.addr()`), its box
    /// read in place: the variable holds the object, and the object its
    /// field, for the statement, so nothing is retained — a retain and
    /// release per element read would be atomic once threads run, on a
    /// box every thread shares. None for any other pointer expression.
    fn borrowed_ptr_field(&mut self, builder: &mut FunctionBuilder, p: &crate::mir::MirExpr, vars: &Vars) -> Result<Option<Value>, String> {
        let MirExprKind::Attr { value, name } = &p.kind else { return Ok(None) };
        let Some(i) = self.field_index(value, name) else { return Ok(None) };
        if !matches!(value.kind, MirExprKind::Name(_)) || !self.field_is_box(value, i) {
            return Ok(None);
        }
        let (v, vrel) = self.lower_boxed(builder, value, vars)?;
        let slot = self.field_slot_addr(builder, v, i);
        let b = builder.ins().load(types::I64, MemFlagsData::new(), slot, 0);
        let raw = self.unbox(builder, b, Repr::Ptr)?;
        if vrel {
            self.release(builder, v)?;
        }
        Ok(Some(raw))
    }

    /// A value of a `ptr[T]`'s element representation: a box type's
    /// owned (a borrow retained), a scalar's raw.
    fn ptr_value(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, tv: TV, r: Repr, vars: &Vars) -> Result<TV, String> {
        if r == Repr::Boxed {
            return Ok(Self::boxed(self.tv_to_owned_boxed(builder, e, tv, vars)?));
        }
        let owned = self.owns(e, tv, vars);
        Ok(TV { v: self.tv_to_raw(builder, tv, owned, r)?, repr: r })
    }

    /// Call the runtime library's instance `name` (runtime/core/list.pat)
    /// with lowered values, each in its parameter's representation
    /// (lent: the caller keeps what it owns).
    fn call_library(&mut self, builder: &mut FunctionBuilder, name: &str, args: &[TV]) -> Result<TV, String> {
        let fid = *self.funcs.get(name).ok_or_else(|| format!("the runtime library has no `{}`", name))?;
        let abi = self.func_sigs.get(name).cloned().ok_or_else(|| format!("the runtime library has no `{}`", name))?;
        let mut argv = Vec::new();
        let mut temps = Vec::new();
        let mut aggs = Vec::new();
        for (tv, &r) in args.iter().zip(abi.0.iter()) {
            if r == Repr::Boxed {
                let (v, rel) = self.tv_to_boxed(builder, *tv, false)?;
                if rel {
                    self.pending_temps.push(v);
                    temps.push(v);
                }
                argv.push(v);
            } else if let Repr::Enum(id) = r {
                // an aggregate parameter (an enum, a tuple of scalars):
                // the box taken apart into a temporary the callee borrows
                // (it retains what it keeps), released after the call
                let (b, rel) = self.tv_to_boxed(builder, *tv, false)?;
                let addr = self.box_to_agg(builder, id, b)?;
                aggs.push((id, addr));
                argv.push(addr);
                if rel {
                    self.pending_temps.push(b);
                    temps.push(b);
                }
            } else {
                argv.push(self.convert_raw(builder, tv.v, tv.repr, r)?);
            }
        }
        let func_ref = self.module.declare_func_in_func(fid, builder.func);
        let call = builder.ins().call(func_ref, &argv);
        let result = builder.inst_results(call).first().copied().ok_or_else(|| "call returned nothing".to_string())?;
        self.release_all(builder, &temps)?;
        for (id, addr) in aggs {
            self.agg_release(builder, id, addr)?;
        }
        Ok(TV { v: result, repr: abi.1 })
    }

    /// The elements of a literal whose type can run a `drop`, evaluated in
    /// order and held (in the panic frame) until each is stored, and
    /// whether the literal releases it then; none for
    /// any other literal, whose elements are evaluated one by one.
    fn lower_elements(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        elems: &[&crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Vec<(TV, bool)>, String> {
        let mut out = Vec::new();
        if self.drop_types.can_drop_opt(expr.ty.as_ref()) {
            for (i, e) in elems.iter().enumerate() {
                let tv = self.lower_expr(builder, e, vars)?;
                let owned = self.owns(e, tv, vars);
                if owned && tv.repr == Repr::Boxed {
                    self.cover_taken(builder, tv.v, e, elems[i + 1..].iter().copied())?;
                }
                // a borrowed box is held while a later element runs
                if !owned && tv.repr == Repr::Boxed && elems[i + 1..].iter().any(|x| !Self::calls_nothing(x)) {
                    let v = self.hold(builder, tv.v, e)?;
                    out.push((Self::boxed(v), true));
                } else {
                    out.push((tv, owned));
                }
            }
        }
        Ok(out)
    }

    /// A list or set literal (or `[]`): the runtime library's list or
    /// set, each element appended (a set's unless an equal one is there:
    /// the first of equal elements kept, as `add` and `set(it)` keep it).
    fn lower_list_literal(&mut self, builder: &mut FunctionBuilder, expr: &crate::mir::MirExpr, elems: &[crate::mir::MirExpr], vars: &Vars) -> Result<TV, String> {
        let (new, append) = crate::codegen::literal_instances(expr).ok_or("not a literal")?;
        // elements that can run a `drop` are all evaluated, each held,
        // before the list is made
        let ready = self.lower_elements(builder, expr, &elems.iter().collect::<Vec<_>>(), vars)?;
        let list = self.call_library(builder, &new, &[])?;
        for (i, e) in elems.iter().enumerate() {
            let (tv, owned) = match ready.get(i) {
                Some(r) => *r,
                None => {
                    let tv = self.lower_expr(builder, e, vars)?;
                    (tv, self.owns(e, tv, vars))
                }
            };
            self.call_library(builder, &append, &[list, tv])?;
            if owned {
                self.release(builder, tv.v)?;
            }
        }
        Ok(list)
    }

    /// A dict literal (or `dict(k = v, ...)`): the runtime library's
    /// dict, each entry put in order.
    fn lower_dict_literal(&mut self, builder: &mut FunctionBuilder, expr: &crate::mir::MirExpr, entries: &[(crate::mir::MirExpr, crate::mir::MirExpr)], vars: &Vars) -> Result<TV, String> {
        let (new, put) = crate::codegen::literal_instances(expr).ok_or("not a literal")?;
        let ready = self.lower_elements(builder, expr, &entries.iter().flat_map(|(k, v)| [k, v]).collect::<Vec<_>>(), vars)?;
        let d = self.call_library(builder, &new, &[])?;
        for (i, (k, v)) in entries.iter().enumerate() {
            let (ktv, kowned) = match ready.get(2 * i) {
                Some(r) => *r,
                None => {
                    let tv = self.lower_expr(builder, k, vars)?;
                    (tv, self.owns(k, tv, vars))
                }
            };
            let (vtv, vowned) = match ready.get(2 * i + 1) {
                Some(r) => *r,
                None => {
                    let tv = self.lower_expr(builder, v, vars)?;
                    (tv, self.owns(v, tv, vars))
                }
            };
            self.call_library(builder, &put, &[d, ktv, vtv])?;
            if kowned {
                self.release(builder, ktv.v)?;
            }
            if vowned {
                self.release(builder, vtv.v)?;
            }
        }
        Ok(d)
    }

    /// The runtime library's intrinsics (runtime/core/list.pat; the checker
    /// types them): a box's address, a new box of a value, a box's value
    /// at T, the reference at an address taken as a T, T's storage kind,
    /// T's clone, a fresh box of a tag.
    /// How a generator hands an item of type `t` over: a raw scalar's
    /// payload bits, anything else an owned box (runtime: GenData.item).
    fn gen_item_repr(t: Option<&crate::check::Type>) -> Repr {
        match t.map(value_repr_of_type) {
            Some(r @ (Repr::Int | Repr::Float | Repr::Bool | Repr::Char)) => r,
            _ => Repr::Boxed,
        }
    }

    /// A generator's own calls (src/mir_gen.rs): making one, `yield`,
    /// and the two steps of a `for` over one.
    fn lower_generator_call(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        func: &crate::mir::MirExpr,
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<TV>, String> {
        use crate::mir_gen::{GEN_NEW, GEN_RESUME, GEN_VALUE};
        match (name, args) {
            (GEN_NEW, [body, rest @ ..]) => {
                let MirExprKind::Name(b) = &body.kind else { return Err("a generator's body is a function".to_string()) };
                let tramp = self.fn_tramp_addr(builder, b)?;
                let (arr, n, temps) = self.lower_args_array(builder, rest, vars)?;
                let item = expr.ty.as_ref().and_then(crate::mir_gen::item_of);
                let kind = builder.ins().iconst(types::I64, Self::kind_char(Self::gen_item_repr(item.as_ref())));
                let g = self.call_rt1(builder, self.rt.gen_new, &[tramp, arr, n, kind])?;
                self.release_all(builder, &temps)?;
                Ok(Some(Self::boxed(g)))
            }
            // `yield v`: the item handed over; resumed, the error thrown in
            // (if any) is raised here
            (crate::hir::YIELD_FN, [v]) => {
                let item = match &func.ty {
                    Some(crate::check::Type::Function(ps, _)) => ps.first().cloned(),
                    _ => None,
                }
                .or_else(|| v.ty.clone());
                let r = Self::gen_item_repr(item.as_ref());
                let word = if r.is_raw() {
                    let x = self.lower_as(builder, v, r, vars)?;
                    Self::raw_bits(builder, TV { v: x, repr: r })
                } else {
                    self.lower_owned_boxed(builder, v, vars)?
                };
                let exc = self.call_rt1(builder, self.rt.gen_yield, &[word])?;
                let thrown = builder.ins().icmp_imm(IntCC::NotEqual, exc, 0);
                let (err_b, ok_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(thrown, err_b, &[], ok_b, &[]);
                builder.switch_to_block(err_b);
                builder.seal_block(err_b);
                self.emit_unwind_drops_all(builder)?;
                self.return_err(builder, exc)?;
                builder.switch_to_block(ok_b);
                builder.seal_block(ok_b);
                Ok(Some(Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)))
            }
            // run to the next yield: false at the end; the generator's
            // error is raised here
            (GEN_RESUME, [it]) => {
                let (g, rel) = self.lower_boxed(builder, it, vars)?;
                let st = self.call_rt1(builder, self.rt.gen_resume, &[g])?;
                let failed = builder.ins().icmp_imm(IntCC::Equal, st, 2);
                let (err_b, ok_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(failed, err_b, &[], ok_b, &[]);
                builder.switch_to_block(err_b);
                builder.seal_block(err_b);
                let e = self.call_rt1(builder, self.rt.gen_take_error, &[g])?;
                if rel {
                    self.release(builder, g)?;
                }
                self.emit_unwind_drops_all(builder)?;
                self.return_err(builder, e)?;
                builder.switch_to_block(ok_b);
                builder.seal_block(ok_b);
                if rel {
                    self.release(builder, g)?;
                }
                Ok(Some(TV { v: builder.ins().icmp_imm(IntCC::Equal, st, 1), repr: Repr::Bool }))
            }
            // `list(it)`: the runtime runs it to its end
            (crate::mir_gen::GEN_LIST, [it]) => {
                let (g, rel) = self.lower_boxed(builder, it, vars)?;
                let r = self.call_rt1(builder, self.rt.gen_list, &[g])?;
                if rel {
                    self.release(builder, g)?;
                }
                Ok(Some(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?)))
            }
            // the item the last yield gave (owned)
            (GEN_VALUE, [it]) => {
                let r = Self::gen_item_repr(expr.ty.as_ref());
                let (g, rel) = self.lower_boxed(builder, it, vars)?;
                let w = self.call_rt1(builder, self.rt.gen_value, &[g])?;
                if rel {
                    self.release(builder, g)?;
                }
                Ok(Some(if r.is_raw() { TV { v: Self::bits_to_raw(builder, w, r), repr: r } } else { Self::boxed(w) }))
            }
            _ => Ok(None),
        }
    }

    /// The end of the block after a call that does not return: a panic if
    /// it did (an `extern "C"` function that breaks its declaration), a
    /// trap in the code of a bare target without the runtime.
    fn end_never(&mut self, builder: &mut FunctionBuilder) -> Result<(), String> {
        if !crate::codegen::build_ctx().boot_code {
            self.call_rt(builder, self.rt.never_returned, &[])?;
        }
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        Ok(())
    }

    /// A call that does not return, in a branch: the block ends after it,
    /// and the branch's value is made in one no path reaches.
    fn lower_never(&mut self, builder: &mut FunctionBuilder, call: &crate::mir::MirExpr, vars: &Vars) -> Result<(), String> {
        self.lower_expr(builder, call, vars)?;
        self.end_never(builder)?;
        let after = builder.create_block();
        builder.switch_to_block(after);
        builder.seal_block(after);
        Ok(())
    }

    fn lower_intrinsic(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<TV>, String> {
        let want = self.expr_repr(expr);
        let out = match (name, args) {
            // a `static_alloc`'s memory (codegen::static_regions): its
            // address. The program's loader places it at a page: a larger
            // alignment is found in room of its own, but where the link
            // gives the address
            (crate::codegen::STATIC_REGION, _) => {
                let (bytes, align, number) = crate::codegen::static_region(expr).ok_or("a static_alloc that is not lowered")?;
                let page = if crate::codegen::build_ctx().boot_code { align } else { align.min(4096) };
                let id = static_memory(&mut self.module, (bytes + align - page) as u64, page as u32, number)?;
                let gv = self.module.declare_data_in_func(id, builder.func);
                let mut v = builder.ins().symbol_value(self.pointer_type, gv);
                if align > page {
                    let up = builder.ins().iadd_imm(v, align - page);
                    let mask = builder.ins().iconst(types::I64, -align);
                    v = builder.ins().band(up, mask);
                }
                TV { v, repr: Repr::Ptr }
            }
            // `ptr_of(NAME)` (codegen::table_addresses): the table's data
            (crate::codegen::TABLE_PTR, [table]) => {
                let MirExprKind::Str(t) = &table.kind else { return Err("a ptr_of that is not lowered".to_string()) };
                TV { v: self.table_address(builder, t)?, repr: Repr::Ptr }
            }
            // a `@c_layout` class's field: its address (src/c_layout.rs)
            (crate::c_layout::PTR_FIELD | crate::c_layout::PTR_FIELD_PACKED, [p, i, offset]) => {
                let (_, w) = crate::codegen::ptr_elem_of(p).ok_or("a field of a value that is no pointer")??;
                let MirExprKind::Int(offset) = offset.kind else { return Err("a field's offset is a literal".to_string()) };
                let at = self.ptr_slot(builder, p, i, w, vars)?;
                let v = if offset == 0 { at } else { builder.ins().iadd_imm(at, offset as i64) };
                TV { v, repr: Repr::Ptr }
            }
            ("__box_new", [tag, extra]) => {
                let tag = self.lower_as(builder, tag, Repr::Int, vars)?;
                let extra = self.lower_as(builder, extra, Repr::Int, vars)?;
                TV { v: self.call_rt1(builder, self.rt.box_new, &[tag, extra])?, repr: Repr::Int }
            }
            // a box type's address (the value stays the caller's)
            ("__addr", [x]) => {
                let (v, rel) = self.lower_boxed(builder, x, vars)?;
                if rel {
                    return Err("__addr of a temporary".to_string());
                }
                TV { v, repr: Repr::Int }
            }
            ("__box", [x]) => TV { v: self.lower_owned_boxed(builder, x, vars)?, repr: Repr::Int },
            ("__unbox", [a]) => {
                let a = self.lower_as(builder, a, Repr::Int, vars)?;
                if want == Repr::Bool {
                    // a bool's box (the static type says so): its byte
                    let b = builder.ins().load(types::I8, MemFlagsData::new(), a, 16);
                    TV { v: builder.ins().icmp_imm(IntCC::NotEqual, b, 0), repr: want }
                } else if want.is_raw() {
                    TV { v: self.unbox(builder, a, want)?, repr: want }
                } else {
                    Self::boxed(self.retain(builder, a)?)
                }
            }
            ("__from_addr", [a]) => {
                let a = self.lower_as(builder, a, Repr::Int, vars)?;
                if want.is_raw() {
                    let v = self.unbox(builder, a, want)?;
                    self.release(builder, a)?;
                    TV { v, repr: want }
                } else {
                    Self::boxed(a)
                }
            }
            // 0 <= i < n (n a length): one unsigned comparison
            ("__below", [i, n]) => {
                let i = self.lower_as(builder, i, Repr::Int, vars)?;
                let n = self.lower_as(builder, n, Repr::Int, vars)?;
                TV { v: builder.ins().icmp(IntCC::UnsignedLessThan, i, n), repr: Repr::Bool }
            }
            ("__kind", [p]) => {
                let (r, _) = crate::codegen::ptr_elem_of(p).ok_or("__kind of a value that is not a pointer")??;
                TV { v: builder.ins().iconst(types::I64, Self::kind_char(r)), repr: Repr::Int }
            }
            ("__iter_len", [it]) => {
                let (v, rel) = self.lower_boxed(builder, it, vars)?;
                let n = self.call_rt1(builder, self.rt.iter_len, &[v])?;
                if rel {
                    self.release(builder, v)?;
                }
                TV { v: n, repr: Repr::Int }
            }
            ("__iter_get", [it, i]) => {
                let (v, rel) = self.lower_boxed(builder, it, vars)?;
                let i = self.lower_as(builder, i, Repr::Int, vars)?;
                // a str's character: its box (the runtime's raw path takes
                // the containers of raw elements)
                let is_str = matches!(it.ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::Str));
                let out = if want.is_raw() && is_str {
                    let b = self.call_rt1(builder, self.rt.iter_get, &[v, i])?;
                    let x = self.unbox(builder, b, want)?;
                    self.release(builder, b)?;
                    TV { v: x, repr: want }
                } else if want.is_raw() {
                    let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(want));
                    let bits = self.call_rt1(builder, self.rt.iter_get_raw, &[v, i, tag])?;
                    TV { v: Self::bits_to_raw(builder, bits, want), repr: want }
                } else {
                    Self::boxed(self.call_rt1(builder, self.rt.iter_get, &[v, i])?)
                };
                if rel {
                    self.release(builder, v)?;
                }
                out
            }
            // an Iterable's next item: the runtime's Option box
            ("__iter_next", [it, i]) => {
                let (v, rel) = self.lower_boxed(builder, it, vars)?;
                let i = self.lower_as(builder, i, Repr::Int, vars)?;
                let out = Self::boxed(self.call_rt1(builder, self.rt.iter_next, &[v, i])?);
                if rel {
                    self.release(builder, v)?;
                }
                out
            }
            ("__bits", [x]) => {
                let tv = self.lower_expr(builder, x, vars)?;
                let r = self.expr_repr(x);
                if !r.is_raw() {
                    // a box's branch the storage kind never takes
                    return Ok(Some(TV { v: builder.ins().iconst(types::I64, 0), repr: Repr::Int }));
                }
                let owned = self.owns(x, tv, vars);
                let v = self.tv_to_raw(builder, tv, owned, r)?;
                TV { v: Self::raw_bits(builder, TV { v, repr: r }), repr: Repr::Int }
            }
            ("__from_bits", [b]) => {
                let b = self.lower_as(builder, b, Repr::Int, vars)?;
                TV { v: Self::bits_to_raw(builder, b, want), repr: want }
            }
            // `uint8.wrapping(x)`: the low bits, extended as the type's
            (f, [x]) if crate::num::wrapping_target(f).is_some() => {
                let to = crate::num::wrapping_target(f).flatten();
                let from = match self.expr_repr(x) {
                    Repr::Fix(k) => Repr::Fix(k),
                    _ => Repr::Int,
                };
                let v = self.lower_as(builder, x, from, vars)?;
                match to {
                    None => TV { v, repr: Repr::Int },
                    Some(k) if k.bytes() == 8 => TV { v, repr: Repr::Fix(k) },
                    Some(k) => {
                        let t = match k.bytes() {
                            1 => types::I8,
                            2 => types::I16,
                            _ => types::I32,
                        };
                        let v = builder.ins().ireduce(t, v);
                        let v = if k.is_signed() { builder.ins().sextend(types::I64, v) } else { builder.ins().uextend(types::I64, v) };
                        TV { v, repr: Repr::Fix(k) }
                    }
                }
            }
            // a float of its IEEE 754 encoding
            ("float_from_bits", [u]) => {
                let u = self.lower_as(builder, u, Repr::Fix(crate::num::Num::U64), vars)?;
                TV { v: builder.ins().bitcast(types::F64, MemFlagsData::new(), u), repr: Repr::Float }
            }
            ("float32_from_bits", [u]) => {
                let u = self.lower_as(builder, u, Repr::Fix(crate::num::Num::U32), vars)?;
                let c = Self::f32_from_bits(builder, u);
                if want == Repr::Fix(crate::num::Num::F32) {
                    TV { v: c, repr: want }
                } else {
                    let tag = builder.ins().iconst(types::I64, crate::num::Num::F32.tag());
                    Self::boxed(self.call_rt1(builder, self.rt.box_num, &[tag, c])?)
                }
            }
            ("float16_from_bits", [u]) | ("bfloat16_from_bits", [u]) => {
                let k = if name == "float16_from_bits" { crate::num::Num::F16 } else { crate::num::Num::BF16 };
                let u = self.lower_as(builder, u, Repr::Fix(crate::num::Num::U16), vars)?;
                let tag = builder.ins().iconst(types::I64, k.tag());
                Self::boxed(self.call_rt1(builder, self.rt.float_from_bits, &[tag, u])?)
            }
            ("__hash", [x]) => {
                let (v, rel) = self.lower_boxed(builder, x, vars)?;
                let h = self.call_rt1(builder, self.rt.value_hash, &[v])?;
                if rel {
                    self.release(builder, v)?;
                }
                TV { v: h, repr: Repr::Int }
            }
            ("__equal", [a, b]) => {
                let cmp = crate::mir::MirExpr {
                    kind: MirExprKind::Compare { ops: vec![crate::ast::CompOp::Eq], operands: vec![a.clone(), b.clone()] },
                    ty: Some(crate::check::Type::Bool),
                    span: expr.span,
                };
                self.lower_expr(builder, &cmp, vars)?
            }
            // a match expression's value until an arm sets it: the zero of
            // its representation (a box: none)
            // a branch that does not end: nothing runs after the call
            (crate::mir::NEVER_FN, [x]) => {
                self.lower_never(builder, x, vars)?;
                match self.expr_repr(expr) {
                    // (an aggregate comes boxed)
                    Repr::Boxed | Repr::Enum(_) | Repr::Addr(_) => Self::boxed(builder.ins().iconst(types::I64, 0)),
                    r => TV { v: Self::zero_of(builder, r), repr: r },
                }
            }
            ("__zero", []) => match self.expr_repr(expr) {
                Repr::Boxed => Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?),
                r => TV { v: Self::zero_of(builder, r), repr: r },
            },
            ("__clone", [x]) => {
                let call = crate::mir::MirExpr {
                    kind: MirExprKind::Call {
                        func: Box::new(crate::mir::MirExpr {
                            kind: MirExprKind::Attr { value: Box::new(x.clone()), name: "clone".to_string() },
                            ty: None,
                            span: x.span,
                        }),
                        args: vec![],
                        keywords: vec![],
                    },
                    ty: expr.ty.clone(),
                    span: expr.span,
                };
                self.lower_expr(builder, &call, vars)?
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }

    /// The receiver of a pointer's `free` or `resize`: the box that holds
    /// it (a class's box field, an `own ptr`'s value) and whether to
    /// release it after the call, or the raw address.
    fn ptr_receiver(&mut self, builder: &mut FunctionBuilder, p: &crate::mir::MirExpr, vars: &Vars) -> Result<PtrRecv, String> {
        if let MirExprKind::Attr { value, name } = &p.kind {
            if let Some(i) = self.field_index(value, name) {
                if matches!(value.kind, MirExprKind::Name(_)) && self.field_is_box(value, i) {
                    // the field's box, borrowed: the object is retained
                    // over the call when it is a temporary
                    let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                    let slot = self.field_slot_addr(builder, v, i);
                    let b = builder.ins().load(types::I64, MemFlagsData::new(), slot, 0);
                    let b = if vrel {
                        let b = self.retain(builder, b)?;
                        self.release(builder, v)?;
                        return Ok(PtrRecv::Box(b, true));
                    } else {
                        b
                    };
                    return Ok(PtrRecv::Box(b, false));
                }
            }
        }
        let tv = self.lower_expr(builder, p, vars)?;
        if tv.repr == Repr::Boxed {
            let owned = self.owns(p, tv, vars);
            return Ok(PtrRecv::Box(tv.v, owned));
        }
        Ok(PtrRecv::Raw(self.tv_to_raw(builder, tv, false, Repr::Ptr)?))
    }

    /// `p.write_volatile(i, x)`'s access.
    fn volatile_store(
        &mut self,
        builder: &mut FunctionBuilder,
        p: &crate::mir::MirExpr,
        (r, w): (Repr, i64),
        i: &crate::mir::MirExpr,
        x: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<(), String> {
        let base = self.lower_as(builder, p, Repr::Ptr, vars)?;
        let i = self.lower_as(builder, i, Repr::Int, vars)?;
        let tv = self.lower_expr(builder, x, vars)?;
        let v = self.ptr_value(builder, x, tv, r, vars)?;
        let at = self.ptr_element(builder, p, base, i, w)?;
        Self::ptr_store_in(builder, at, v, crate::lir::VOLATILE);
        Ok(())
    }

    /// The methods of a `ptr[T]` (std.ptr).
    fn lower_ptr_method(
        &mut self,
        builder: &mut FunctionBuilder,
        value: &crate::mir::MirExpr,
        (r, w): (Repr, i64),
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<TV>, String> {
        let out = match (name, args) {
            ("is_null", []) => {
                let p = self.lower_as(builder, value, Repr::Ptr, vars)?;
                TV { v: builder.ins().icmp_imm(IntCC::Equal, p, 0), repr: Repr::Bool }
            }
            ("addr", []) => TV { v: self.lower_as(builder, value, Repr::Ptr, vars)?, repr: Repr::Int },
            ("offset", [n]) => TV { v: self.ptr_slot(builder, value, n, w, vars)?, repr: Repr::Ptr },
            // a hint Cranelift has no instruction for: the operands
            // evaluated, nothing loaded
            ("prefetch", [i]) => {
                // the line wanted soon (a hint: the LLVM translator emits
                // it, Cranelift has none)
                let at = self.ptr_slot(builder, value, i, w, vars)?;
                builder.ins().prefetch(at);
                Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)
            }
            // an access of a memory class (an alias hint): a word of a
            // runtime structure's header, an array's element
            ("meta", [i]) | ("data", [i]) if crate::codegen::ptr_simd_of(value).is_none() => {
                let region = if name == "meta" { crate::lir::ALIAS_META } else { crate::lir::ALIAS_DATA };
                let at = self.ptr_slot(builder, value, i, w, vars)?;
                self.ptr_load_in(builder, at, r, true, region)?
            }
            ("set_data", [i, x]) if crate::codegen::ptr_simd_of(value).is_none() => {
                let tv = self.lower_expr(builder, x, vars)?;
                let v = self.ptr_value(builder, x, tv, r, vars)?;
                let at = self.ptr_slot(builder, value, i, w, vars)?;
                Self::ptr_store_in(builder, at, v, crate::lir::ALIAS_DATA);
                Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)
            }
            ("take", [i]) => {
                let at = self.ptr_slot(builder, value, i, w, vars)?;
                match crate::codegen::ptr_simd_of(value) {
                    Some(shape) => self.simd_load(builder, at, shape)?,
                    None => self.ptr_load_in(builder, at, r, false, Self::element_region(value))?,
                }
            }
            // one access where it is written; the arguments in order first
            ("read_volatile", [i]) => {
                let base = self.lower_as(builder, value, Repr::Ptr, vars)?;
                let i = self.lower_as(builder, i, Repr::Int, vars)?;
                let at = self.ptr_element(builder, value, base, i, w)?;
                self.ptr_load_in(builder, at, r, false, crate::lir::VOLATILE)?
            }
            ("write_volatile", [i, x]) => {
                self.volatile_store(builder, value, (r, w), i, x, vars)?;
                Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)
            }
            // a pointer held in a box (an `own ptr`'s) is freed or moved
            // through the box: every holder sees the change, and an
            // `own ptr` frees once (spec/stdlib.md §std.ptr)
            ("resize", [n]) => {
                let recv = self.ptr_receiver(builder, value, vars)?;
                let n = self.lower_as(builder, n, Repr::Int, vars)?;
                let width = builder.ins().iconst(types::I64, w);
                let q = match recv {
                    PtrRecv::Raw(p) => self.call_rt1(builder, self.rt.ptr_realloc, &[p, n, width])?,
                    PtrRecv::Box(b, rel) => {
                        let q = self.call_rt1(builder, self.rt.ptr_resize, &[b, n, width])?;
                        if rel {
                            self.release(builder, b)?;
                        }
                        q
                    }
                };
                TV { v: q, repr: Repr::Ptr }
            }
            ("free", []) => {
                match self.ptr_receiver(builder, value, vars)? {
                    PtrRecv::Raw(p) => {
                        self.call_rt(builder, self.rt.free, &[p])?;
                    }
                    PtrRecv::Box(b, rel) => {
                        self.call_rt(builder, self.rt.ptr_free, &[b])?;
                        if rel {
                            self.release(builder, b)?;
                        }
                    }
                }
                Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }

    /// A list box's data: (ListData*, its kind char zero-extended, its
    /// length) — the layout the runtime asserts.
    fn list_header(builder: &mut FunctionBuilder, list: Value) -> (Value, Value, Value) {
        let ld = builder.ins().load(types::I64, MemFlagsData::new(), list, 16);
        let kind = builder.ins().uload8(types::I64, MemFlagsData::new(), ld, 24);
        let len = builder.ins().load(types::I64, MemFlagsData::new(), ld, 8);
        (ld, kind, len)
    }

    /// `pat_iter_get_raw` inline for a list of the wanted kind (the
    /// runtime path for any other iterable).
    fn inline_iter_get_raw(&mut self, builder: &mut FunctionBuilder, it: Value, i: Value, repr: Repr) -> Result<Value, String> {
        // the tag decides first: the list header is read only for a list
        let tag_v = builder.ins().load(types::I64, MemFlagsData::new(), it, 0);
        let is_list = builder.ins().icmp_imm(IntCC::Equal, tag_v, 5); // TAG_LIST
        let hdr_b = builder.create_block();
        let fast_b = builder.create_block();
        let slow_b = builder.create_block();
        let merge_b = builder.create_block();
        builder.append_block_param(merge_b, types::I64);
        builder.ins().brif(is_list, hdr_b, &[], slow_b, &[]);
        builder.switch_to_block(hdr_b);
        let (ld, kind, len) = Self::list_header(builder, it);
        let want = builder.ins().iconst(types::I64, Self::kind_char(repr));
        let kind_ok = builder.ins().icmp(IntCC::Equal, kind, want);
        let in_range = builder.ins().icmp(IntCC::UnsignedLessThan, i, len);
        let fast = builder.ins().band(kind_ok, in_range);
        builder.ins().brif(fast, fast_b, &[], slow_b, &[]);
        builder.switch_to_block(fast_b);
        let items = builder.ins().load(types::I64, MemFlagsData::new(), ld, 0);
        let off = builder.ins().imul_imm(i, 8);
        let addr = builder.ins().iadd(items, off);
        let bits = builder.ins().load(types::I64, MemFlagsData::new(), addr, 0);
        builder.ins().jump(merge_b, &[BlockArg::Value(bits)]);
        builder.switch_to_block(slow_b);
        let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(repr));
        let slow = self.call_rt1(builder, self.rt.iter_get_raw, &[it, i, tag])?;
        builder.ins().jump(merge_b, &[BlockArg::Value(slow)]);
        builder.switch_to_block(merge_b);
        Ok(builder.block_params(merge_b)[0])
    }

    /// A checked integer operation inline: the native instruction when
    /// the operands are safe (a non-zero divisor other than -1, a shift
    /// in 0..64), the runtime helper (which panics as the semantics
    /// say, or computes the edge case) otherwise.
    /// An int `+`, `-` or `*` that panics on overflow (spec/types.md):
    /// the overflow flag branches to the runtime's panic.
    fn overflow_checked(&mut self, builder: &mut FunctionBuilder, op: BinOp, a: Value, b: Value) -> Result<Value, String> {
        // `--no-overflow-checks`: the result wraps
        if !crate::codegen::overflow_checks() {
            return Ok(match op {
                BinOp::Add => builder.ins().iadd(a, b),
                BinOp::Sub => builder.ins().isub(a, b),
                _ => builder.ins().imul(a, b),
            });
        }
        let (v, over) = match op {
            BinOp::Add => builder.ins().sadd_overflow(a, b),
            BinOp::Sub => builder.ins().ssub_overflow(a, b),
            _ => builder.ins().smul_overflow(a, b),
        };
        let ovf_b = builder.create_block();
        let ok_b = builder.create_block();
        builder.ins().brif(over, ovf_b, &[], ok_b, &[]);
        builder.switch_to_block(ovf_b);
        self.call_rt(builder, self.rt.int_overflow, &[])?;
        // never returns: the block ends here
        builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
        builder.switch_to_block(ok_b);
        Ok(v)
    }

    /// `a // b` or `a % b` on signed registers, floored (spec/types.md):
    /// the truncated quotient less one, the truncated remainder plus the
    /// divisor, where the remainder is non-zero and its sign differs
    /// from the divisor's. `b` is neither 0 nor (on int) -1.
    fn floored(builder: &mut FunctionBuilder, op: BinOp, a: Value, b: Value) -> Value {
        let r = builder.ins().srem(a, b);
        let nz = builder.ins().icmp_imm(IntCC::NotEqual, r, 0);
        let x = builder.ins().bxor(r, b);
        let signs = builder.ins().icmp_imm(IntCC::SignedLessThan, x, 0);
        let adj = builder.ins().band(nz, signs);
        if op == BinOp::Mod {
            let zero = builder.ins().iconst(types::I64, 0);
            let add = builder.ins().select(adj, b, zero);
            builder.ins().iadd(r, add)
        } else {
            let q = builder.ins().sdiv(a, b);
            let one = builder.ins().iconst(types::I64, 1);
            let zero = builder.ins().iconst(types::I64, 0);
            let sub = builder.ins().select(adj, one, zero);
            builder.ins().isub(q, sub)
        }
    }

    fn inline_checked_int(&mut self, builder: &mut FunctionBuilder, op: BinOp, a: Value, b: Value) -> Result<Value, String> {
        let (safe, fid) = match op {
            BinOp::Div | BinOp::FloorDiv | BinOp::Mod => {
                let nz = builder.ins().icmp_imm(IntCC::NotEqual, b, 0);
                let nm1 = builder.ins().icmp_imm(IntCC::NotEqual, b, -1);
                // a divisor of 0 or -1: the quotient's floor is the
                // truncated one (the runtime's division panics on 0 and
                // on INT64_MIN / -1)
                (builder.ins().band(nz, nm1), if op == BinOp::Mod { self.rt.mod_int } else { self.rt.div_int })
            }
            BinOp::Shl | BinOp::Shr => {
                let ok = builder.ins().icmp_imm(IntCC::UnsignedLessThan, b, 64);
                (ok, if op == BinOp::Shl { self.rt.shl_int } else { self.rt.shr_int })
            }
            _ => return Err("Cranelift backend: not a checked int operation".to_string()),
        };
        let fast_b = builder.create_block();
        let slow_b = builder.create_block();
        let merge_b = builder.create_block();
        builder.append_block_param(merge_b, types::I64);
        builder.ins().brif(safe, fast_b, &[], slow_b, &[]);
        builder.switch_to_block(fast_b);
        let v = match op {
            BinOp::Div => builder.ins().sdiv(a, b),
            BinOp::FloorDiv | BinOp::Mod => Self::floored(builder, op, a, b),
            BinOp::Shl => builder.ins().ishl(a, b),
            _ => builder.ins().sshr(a, b),
        };
        builder.ins().jump(merge_b, &[BlockArg::Value(v)]);
        builder.switch_to_block(slow_b);
        let slow = self.call_rt1(builder, fid, &[a, b])?;
        builder.ins().jump(merge_b, &[BlockArg::Value(slow)]);
        builder.switch_to_block(merge_b);
        Ok(builder.block_params(merge_b)[0])
    }

    /// A float32's encoding (zero-extended to an i64) from its carried
    /// double's bits: the double demoted, exact, but for a NaN, whose
    /// sign and high payload bits are moved by hand (a conversion would
    /// quiet a signaling one); a payload with none of them set gives the
    /// quiet NaN (src/num.rs, Num::float_to_bits).
    fn f32_carried_bits(builder: &mut FunctionBuilder, c: Value) -> Value {
        let f = builder.ins().bitcast(types::F64, MemFlagsData::new(), c);
        let d = builder.ins().fdemote(types::F32, f);
        let b32 = builder.ins().bitcast(types::I32, MemFlagsData::new(), d);
        let plain = builder.ins().uextend(types::I64, b32);
        let s = builder.ins().ushr_imm(c, 63);
        let s = builder.ins().ishl_imm(s, 31);
        let p = builder.ins().ushr_imm(c, 29);
        let p = builder.ins().band_imm(p, 0x7f_ffff);
        let none = builder.ins().icmp_imm(IntCC::Equal, p, 0);
        let quiet = builder.ins().iconst(types::I64, 0x40_0000);
        let p = builder.ins().select(none, quiet, p);
        let n = builder.ins().bor_imm(s, 0x7f80_0000);
        let n = builder.ins().bor(n, p);
        let is_nan = builder.ins().fcmp(FloatCC::Unordered, f, f);
        builder.ins().select(is_nan, n, plain)
    }

    /// A float32's carried double (its bits, an i64) from its encoding
    /// (zero-extended): the float promoted, exact, but for a NaN, whose
    /// sign and payload are moved by hand to the double's high bits.
    fn f32_from_bits(builder: &mut FunctionBuilder, u: Value) -> Value {
        let b32 = builder.ins().ireduce(types::I32, u);
        let f = builder.ins().bitcast(types::F32, MemFlagsData::new(), b32);
        let d = builder.ins().fpromote(types::F64, f);
        let plain = builder.ins().bitcast(types::I64, MemFlagsData::new(), d);
        let s = builder.ins().ushr_imm(u, 31);
        let s = builder.ins().band_imm(s, 1);
        let s = builder.ins().ishl_imm(s, 63);
        let p = builder.ins().band_imm(u, 0x7f_ffff);
        let p = builder.ins().ishl_imm(p, 29);
        let n = builder.ins().bor_imm(s, 0x7ff0_0000_0000_0000i64);
        let n = builder.ins().bor(n, p);
        let mag = builder.ins().band_imm(u, 0x7fff_ffff);
        let is_nan = builder.ins().icmp_imm(IntCC::UnsignedGreaterThan, mag, 0x7f80_0000);
        builder.ins().select(is_nan, n, plain)
    }

    /// Payload bits back as a raw value of a representation.
    fn bits_to_raw(builder: &mut FunctionBuilder, bits: Value, repr: Repr) -> Value {
        match repr {
            Repr::Float => builder.ins().bitcast(types::F64, MemFlagsData::new(), bits),
            Repr::Bool => builder.ins().ireduce(types::I8, bits),
            _ => bits,
        }
    }

    /// A lowered value handed to a runtime helper that takes either kind
    /// (core.c, pat_dict_put): (tag, payload) — a raw scalar as its
    /// box tag and payload bits, a box as -1 and its pointer — and the
    /// box to release after the call, if the statement owns one.
    fn handed(&mut self, builder: &mut FunctionBuilder, tv: TV, owned: bool) -> (Value, Value, Option<Value>) {
        if tv.repr.is_raw() {
            let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(tv.repr));
            (tag, Self::raw_bits(builder, tv), None)
        } else {
            let tag = builder.ins().iconst(types::I64, -1);
            (tag, tv.v, if owned { Some(tv.v) } else { None })
        }
    }

    fn lower_handed(&mut self, builder: &mut FunctionBuilder, e: &crate::mir::MirExpr, vars: &Vars) -> Result<(Value, Value, Option<Value>), String> {
        let tv = self.lower_expr(builder, e, vars)?;
        let owned = self.owns(e, tv, vars);
        Ok(self.handed(builder, tv, owned))
    }

    /// The storage kind char of a representation (core.c).
    fn kind_of(repr: Repr) -> i64 {
        Self::kind_char(repr)
    }

    /// The storage kind char of a list expression's static element type.
    fn list_kind(&self, e: &crate::mir::MirExpr) -> i64 {
        crate::codegen::collection_kinds(e.ty.as_ref()).0
    }

    /// The storage kind of a field (its raw representation, or boxed).
    /// Is field `i` of the receiver's known class stored as a box (its
    /// storage kind `b`)?
    fn field_is_box(&self, recv: &crate::mir::MirExpr, i: usize) -> bool {
        self.static_type_name(recv).and_then(|c| self.class_kinds.get(&c).map(|k| k.as_bytes().get(i) == Some(&b'b'))).unwrap_or(false)
    }

    fn field_kind(&self, recv: &crate::mir::MirExpr, i: usize) -> Option<Repr> {
        let class = self.static_type_name(recv)?;
        let kinds = self.class_kinds.get(&class)?;
        Some(crate::codegen::kind_repr(*kinds.as_bytes().get(i)?))
    }

    /// The address of field `i`'s slot in a class instance `obj` (a
    /// TAG_CLASS box): the slots follow the Obj and its ClassData in the
    /// box's allocation, at `CLASS_SLOTS` on every target — the runtime
    /// asserts this layout (internal.h).
    fn field_slot_addr(&mut self, builder: &mut FunctionBuilder, obj: Value, i: usize) -> Value {
        builder.ins().iadd_imm(obj, CLASS_SLOTS + (i * 8) as i64)
    }

    /// The memory class of a typed field read or write (lir::ALIAS_DATA):
    /// a field slot is no runtime structure's header word, which only
    /// `meta` accesses read (a list's data, length and items; a `var`
    /// cell), so LLVM keeps those in registers across field writes —
    /// `ps[i].x = ...` then `ps[i].vx` reads the list once.
    fn field_flags() -> MemFlagsData {
        MemFlagsData::new().with_region(crate::lir::ALIAS_DATA)
    }

    /// A method call on a receiver of known static type, without the
    /// dynamic dispatch: a user method of the class or enum is called
    /// directly in its typed ABI (its Result unwrapped-or-propagated when
    /// it throws); a builtin method of a list, dict, set, str, Option,
    /// Result or Task calls its runtime helper (see
    /// `codegen::fast_method`). None when the type is unknown or the
    /// method has no fast path (the dynamic dispatch handles it).
    fn lower_fast_method(
        &mut self,
        builder: &mut FunctionBuilder,
        value: &crate::mir::MirExpr,
        name: &str,
        args: &[crate::mir::MirExpr],
        vars: &Vars,
    ) -> Result<Option<TV>, String> {
        if let Some(pe) = crate::codegen::ptr_elem_of(value) {
            return self.lower_ptr_method(builder, value, pe?, name, args, vars);
        }
        // wrapping arithmetic on an integer in a register: the low bits
        let r = self.expr_repr(value);
        if name == "count_ones" && args.is_empty() && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            // a fixed-width integer's bits: the kind's, not its extension
            let a = match r {
                Repr::Fix(k) if k.bytes() < 8 => builder.ins().band_imm(a, (u64::MAX >> (64 - k.bits())) as i64),
                _ => a,
            };
            return Ok(Some(TV { v: builder.ins().popcnt(a), repr: Repr::Int }));
        }
        if (name == "trailing_zeros" || name == "leading_zeros") && args.is_empty() && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            let bits = match r {
                Repr::Fix(k) => k.bits(),
                _ => 64,
            };
            // among the kind's bits (as the LLVM backend)
            let a = if bits < 64 {
                let m = builder.ins().band_imm(a, (u64::MAX >> (64 - bits)) as i64);
                if name == "trailing_zeros" {
                    builder.ins().bor_imm(m, (1u64 << bits) as i64)
                } else {
                    m
                }
            } else {
                a
            };
            let v = if name == "trailing_zeros" {
                builder.ins().ctz(a)
            } else {
                let z = builder.ins().clz(a);
                if bits < 64 {
                    builder.ins().iadd_imm(z, -((64 - bits) as i64))
                } else {
                    z
                }
            };
            return Ok(Some(TV { v, repr: Repr::Int }));
        }
        // `x.rotate_left(n)`, `x.rotate_right(n)`: the CPU's rotation at
        // the kind's width (the count modulo it), the result extended
        if (name == "rotate_left" || name == "rotate_right") && args.len() == 1 && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            let n = self.lower_as(builder, &args[0], Repr::Int, vars)?;
            let left = name == "rotate_left";
            let v = match r {
                Repr::Fix(k) if k.bytes() < 8 => {
                    let t = match k.bytes() {
                        1 => types::I8,
                        2 => types::I16,
                        _ => types::I32,
                    };
                    let (a, n) = (builder.ins().ireduce(t, a), builder.ins().ireduce(t, n));
                    let v = if left { builder.ins().rotl(a, n) } else { builder.ins().rotr(a, n) };
                    if k.is_signed() {
                        builder.ins().sextend(types::I64, v)
                    } else {
                        builder.ins().uextend(types::I64, v)
                    }
                }
                _ if left => builder.ins().rotl(a, n),
                _ => builder.ins().rotr(a, n),
            };
            return Ok(Some(TV { v, repr: r }));
        }
        // `x.swap_bytes()`: the CPU's byte swap at the kind's width, the
        // result extended
        if name == "swap_bytes" && args.is_empty() && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            let v = match r {
                Repr::Fix(k) if k.bytes() == 1 => a,
                Repr::Fix(k) if k.bytes() < 8 => {
                    let t = if k.bytes() == 2 { types::I16 } else { types::I32 };
                    let v = builder.ins().ireduce(t, a);
                    let v = builder.ins().bswap(v);
                    if k.is_signed() {
                        builder.ins().sextend(types::I64, v)
                    } else {
                        builder.ins().uextend(types::I64, v)
                    }
                }
                _ => builder.ins().bswap(a),
            };
            return Ok(Some(TV { v, repr: r }));
        }
        // `a.mul_high(b)`: the high half of the double-width product —
        // one multiply-high at 64 bits; a narrower kind's exact product
        // fits a 64-bit register, shifted down by the width
        if name == "mul_high" && args.len() == 1 && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            let b = self.lower_as(builder, &args[0], r, vars)?;
            let v = match r {
                Repr::Fix(crate::num::Num::U64) => builder.ins().umulhi(a, b),
                Repr::Fix(k) => {
                    let p = builder.ins().imul(a, b);
                    if k.is_signed() {
                        builder.ins().sshr_imm(p, k.bits() as i64)
                    } else {
                        builder.ins().ushr_imm(p, k.bits() as i64)
                    }
                }
                _ => builder.ins().smulhi(a, b),
            };
            return Ok(Some(TV { v, repr: r }));
        }
        // `x.to_bits()`: a float's encoding (a float32's from its carried
        // double, exact; a float16's and a bfloat16's from their box)
        if name == "to_bits" && args.is_empty() {
            let elem = value.ty.as_ref().map(crate::codegen::strip_qual).cloned();
            match (r, elem) {
                (Repr::Float, _) => {
                    let x = self.lower_as(builder, value, r, vars)?;
                    let v = builder.ins().bitcast(types::I64, MemFlagsData::new(), x);
                    return Ok(Some(TV { v, repr: Repr::Fix(crate::num::Num::U64) }));
                }
                (Repr::Fix(crate::num::Num::F32), _) => {
                    let c = self.lower_as(builder, value, r, vars)?;
                    return Ok(Some(TV { v: Self::f32_carried_bits(builder, c), repr: Repr::Fix(crate::num::Num::U32) }));
                }
                (_, Some(crate::check::Type::Num(k))) if k.is_float() => {
                    let (b, rel) = self.lower_boxed(builder, value, vars)?;
                    let v = self.call_rt1(builder, self.rt.float_to_bits, &[b])?;
                    if rel {
                        self.release(builder, b)?;
                    }
                    let u = if k == crate::num::Num::F32 { crate::num::Num::U32 } else { crate::num::Num::U16 };
                    return Ok(Some(TV { v, repr: Repr::Fix(u) }));
                }
                (_, Some(crate::check::Type::Float)) => {
                    let x = self.lower_as(builder, value, Repr::Float, vars)?;
                    let v = builder.ins().bitcast(types::I64, MemFlagsData::new(), x);
                    return Ok(Some(TV { v, repr: Repr::Fix(crate::num::Num::U64) }));
                }
                _ => {}
            }
        }
        // `a.rem(b)`: the truncated remainder (the dividend's sign); a
        // zero divisor panics as `%` does
        if name == "rem" && args.len() == 1 && (matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int())) {
            let a = self.lower_as(builder, value, r, vars)?;
            let b = self.lower_as(builder, &args[0], r, vars)?;
            let (zero_b, ok_b) = (builder.create_block(), builder.create_block());
            builder.ins().brif(b, ok_b, &[], zero_b, &[]);
            builder.switch_to_block(zero_b);
            builder.seal_block(zero_b);
            self.call_rt1(builder, self.rt.div_int, &[a, b])?;
            builder.ins().jump(ok_b, &[]);
            builder.switch_to_block(ok_b);
            builder.seal_block(ok_b);
            let v = match r {
                Repr::Fix(k) if !k.is_signed() => builder.ins().urem(a, b),
                _ => {
                    // INT64_MIN.rem(-1) is 0: divide by 1 instead
                    let m1 = builder.ins().icmp_imm(IntCC::Equal, b, -1);
                    let one = builder.ins().iconst(types::I64, 1);
                    let d = builder.ins().select(m1, one, b);
                    builder.ins().srem(a, d)
                }
            };
            return Ok(Some(TV { v, repr: r }));
        }
        if name.starts_with("wrapping_") && matches!(r, Repr::Int) || matches!(r, Repr::Fix(k) if k.is_int() && name.starts_with("wrapping_")) {
            let a = self.lower_as(builder, value, r, vars)?;
            let v = match (name, args) {
                ("wrapping_add", [b]) => {
                    let b = self.lower_as(builder, b, r, vars)?;
                    builder.ins().iadd(a, b)
                }
                ("wrapping_sub", [b]) => {
                    let b = self.lower_as(builder, b, r, vars)?;
                    builder.ins().isub(a, b)
                }
                ("wrapping_mul", [b]) => {
                    let b = self.lower_as(builder, b, r, vars)?;
                    builder.ins().imul(a, b)
                }
                ("wrapping_neg", []) => builder.ins().ineg(a),
                _ => return Ok(None),
            };
            // a fixed-width integer's register holds its value: the low
            // bits of the kind, extended
            let v = match r {
                Repr::Fix(k) if k.bytes() < 8 => {
                    let t = match k.bytes() {
                        1 => types::I8,
                        2 => types::I16,
                        _ => types::I32,
                    };
                    let low = builder.ins().ireduce(t, v);
                    if k.is_signed() {
                        builder.ins().sextend(types::I64, low)
                    } else {
                        builder.ins().uextend(types::I64, low)
                    }
                }
                _ => v,
            };
            return Ok(Some(TV { v, repr: r }));
        }
        // checked arithmetic: an Option of the kind, boxed here (an
        // aggregate consumer builds it in lower_agg)
        if let Some((v, ok, r)) = self.checked_int_op(builder, value, name, args, vars)? {
            let elem = value.ty.as_ref().map(crate::codegen::strip_qual).cloned().ok_or("checked arithmetic on an untyped value")?;
            let id = self
                .layouts
                .borrow_mut()
                .of(&crate::check::Type::Option(Box::new(elem)))
                .ok_or("checked arithmetic: the Option has no layout")?;
            let addr = self.checked_agg(builder, id, v, ok, r)?;
            return Ok(Some(Self::boxed(self.agg_into_box(builder, id, addr)?)));
        }
        // a scalar's clone is its value; a string's, the string (it is
        // immutable: the runtime's clone shares it too)
        if name == "clone" && args.is_empty() && self.expr_repr(value).is_raw() {
            return Ok(Some(self.lower_expr(builder, value, vars)?));
        }
        // a class by value's clone: a box of its words
        if let (true, Some(id)) = (name == "clone" && args.is_empty(), self.class_layout(value)) {
            let (addr, rel) = self.class_place(builder, value, id, vars)?;
            let b = self.agg_to_box(builder, id, addr)?;
            if let Some(r) = rel {
                self.release(builder, r)?;
            }
            return Ok(Some(Self::boxed(b)));
        }
        if name == "clone" && args.is_empty() && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::Str)) {
            return Ok(Some(Self::boxed(self.lower_owned_boxed(builder, value, vars)?)));
        }
        // a compiled method of the receiver's class (a builtin class such
        // as File has none: it falls through to the fast helpers)
        if let Some((fid, abi, throws)) =
            self.static_type_name(value).and_then(|t| self.method_fids.get(&(t, name.to_string())).cloned())
        {
            if abi.0.len() != args.len() + 1 {
                return Ok(None);
            }
            let result = self.call_method_typed(builder, fid, &abi, value, args, vars)?;
            if let (true, Repr::Enum(id)) = (throws, abi.1) {
                return Ok(Some(self.unwrap_agg_or_propagate(builder, id, result)?));
            }
            if let Repr::Enum(id) = abi.1 {
                return Ok(Some(Self::boxed(self.agg_into_box(builder, id, result)?)));
            }
            if throws {
                return Ok(Some(Self::boxed(self.lower_unwrap_or_propagate(builder, result)?)));
            }
            return Ok(Some(TV { v: result, repr: abi.1 }));
        }
        // an Option or a Result by layout: its methods on the tag
        if let Repr::Enum(id) = self.expr_repr(value) {
            if let Some(tv) = self.lower_agg_method(builder, value, id, name, args, vars)? {
                return Ok(Some(tv));
            }
        }
        let Some(t) = value.ty.as_ref().cloned() else { return Ok(None) };
        let Some(fast) = crate::codegen::fast_method(&t, name, args.len()) else { return Ok(None) };
        if fast.ret == crate::codegen::FastRet::Enum {
            // an enum by layout: built in lower_agg; boxed by the dispatch here
            return Ok(None);
        }
        let out = self.call_fast(builder, &fast, value, args, &[], vars)?;
        let tv = match fast.ret {
            crate::codegen::FastRet::Void => Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?),
            crate::codegen::FastRet::Int => TV { v: out.ok_or("fast helper returned nothing")?, repr: Repr::Int },
            crate::codegen::FastRet::Boxed => Self::boxed(out.ok_or("fast helper returned nothing")?),
            crate::codegen::FastRet::BoolBoxed => {
                let b = out.ok_or("fast helper returned nothing")?;
                let t = self.call_rt1(builder, self.rt.truthy, &[b])?;
                self.release(builder, b)?;
                TV { v: t, repr: Repr::Bool }
            }
            crate::codegen::FastRet::Result => {
                let r = out.ok_or("fast helper returned nothing")?;
                Self::boxed(self.lower_unwrap_or_propagate(builder, r)?)
            }
            crate::codegen::FastRet::Enum => unreachable!(),
        };
        Ok(Some(tv))
    }

    /// Call a builtin method's runtime helper: the receiver and the
    /// arguments as its table entry says, then `extra` (released after).
    fn call_fast(
        &mut self,
        builder: &mut FunctionBuilder,
        fast: &crate::codegen::FastCall,
        value: &crate::mir::MirExpr,
        args: &[crate::mir::MirExpr],
        extra: &[Value],
        vars: &Vars,
    ) -> Result<Option<Value>, String> {
        let fid = *self.fast_fns.get(fast.sym).ok_or_else(|| format!("Cranelift backend: fast helper `{}` not declared", fast.sym))?;
        let (recv, rrel) = self.lower_boxed(builder, value, vars)?;
        // a borrowed receiver is held while the arguments run when they
        // call something (it may give the receiver's place a new value)
        let hold = !rrel && !self.frozen_root(value) && args.iter().any(|a| !Self::calls_nothing(a)) && !self.unreachable_local(value, args, vars);
        let recv = if hold { self.hold(builder, recv, value)? } else { recv };
        let rrel = rrel || hold;
        let mut argv = vec![recv];
        let mut temps = Vec::new();
        for (a, kind) in args.iter().zip(fast.args.iter()) {
            match kind {
                crate::codegen::FastArg::Boxed => {
                    let (v, rel) = self.lower_boxed(builder, a, vars)?;
                    if rel {
                        self.push_temp(builder, &mut temps, v, a)?;
                    }
                    argv.push(v);
                }
                crate::codegen::FastArg::Int => argv.push(self.lower_as(builder, a, Repr::Int, vars)?),
            }
        }
        argv.extend_from_slice(extra);
        let out = self.call_rt(builder, fid, &argv)?;
        self.release_all(builder, &temps)?;
        if rrel {
            self.release(builder, recv)?;
        }
        Ok(out)
    }

    fn lower_expr(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<TV, String> {
        let was = builder.at(expr.span);
        if !crate::lir::records_sites() {
            let tv = self.lower_expr_kind(builder, expr, vars)?;
            builder.back(was);
            return Ok(tv);
        }
        let doing = builder.doing(described(expr));
        let tv = self.lower_expr_kind(builder, expr, vars)?;
        note_type(builder, tv);
        builder.doing(doing);
        builder.back(was);
        Ok(tv)
    }

    fn lower_expr_kind(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &crate::mir::MirExpr,
        vars: &Vars,
    ) -> Result<TV, String> {
        match &expr.kind {
            MirExprKind::Int(i) => Ok(TV { v: builder.ins().iconst(types::I64, *i as i64), repr: Repr::Int }),
            MirExprKind::Float(f) => Ok(TV { v: builder.ins().f64const(*f), repr: Repr::Float }),
            // a fixed-width literal: its bits in a register, or its box
            // (float16, bfloat16)
            MirExprKind::NumLit(k, bits) if Repr::Fix(*k) == self.expr_repr(expr) => {
                Ok(TV { v: builder.ins().iconst(types::I64, *bits), repr: Repr::Fix(*k) })
            }
            MirExprKind::NumLit(k, bits) => {
                let tag = builder.ins().iconst(types::I64, k.tag());
                let b = builder.ins().iconst(types::I64, *bits);
                Ok(Self::boxed(self.call_rt1(builder, self.rt.box_num, &[tag, b])?))
            }
            MirExprKind::Bool(b) => Ok(TV { v: builder.ins().iconst(types::I8, *b as i64), repr: Repr::Bool }),
            MirExprKind::Str(s) => Ok(Self::boxed(self.lower_str_literal(builder, s)?)),
            MirExprKind::Char(c) => Ok(TV { v: builder.ins().iconst(types::I64, *c as i64), repr: Repr::Char }),
            MirExprKind::None => Ok(Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?)),
            MirExprKind::Name(n) => self.lower_name_value(builder, n, vars),
            // simd arithmetic in a 128-bit vector register (the shapes
            // that fill one): the chain of supported operators, boxed once
            MirExprKind::BinOp { op, .. } if self.simd_shape(expr).is_some_and(|s| Self::vec_op_ok(*op, &s)) => {
                let shape = self.simd_shape(expr).unwrap();
                let v = self.vec_of(builder, expr, &shape, vars)?;
                Ok(Self::boxed(self.box_vec(builder, v, &shape)?))
            }
            MirExprKind::UnaryOp { op: UnOp::Neg, .. } if self.simd_shape(expr).is_some() => {
                let shape = self.simd_shape(expr).unwrap();
                let v = self.vec_of(builder, expr, &shape, vars)?;
                Ok(Self::boxed(self.box_vec(builder, v, &shape)?))
            }
            MirExprKind::Call { func, args, .. }
                if args.is_empty()
                    && matches!(&func.kind, MirExprKind::Attr { value, name }
                        if self.simd_shape(value).is_some() && matches!(name.as_str(), "sum" | "min" | "max")) =>
            {
                let MirExprKind::Attr { value, name } = &func.kind else { unreachable!() };
                let shape = self.simd_shape(value).unwrap();
                let v = self.vec_of(builder, value, &shape, vars)?;
                self.vec_reduce(builder, v, &shape, name)
            }
            MirExprKind::BinOp { op, l, r } => {
                if let Some(tv) = self.user_operator(builder, (*op).symbol(), l, r, vars)? {
                    return Ok(tv);
                }
                let lv = self.lower_expr(builder, l, vars)?;
                let l_owned = self.owns(l, lv, vars);
                self.cover_operand(builder, l, lv, l_owned)?;
                let rv = self.lower_expr(builder, r, vars)?;
                let r_owned = self.owns(r, rv, vars);
                self.cover_operand(builder, r, rv, r_owned)?;
                let ls = self.expr_repr(l);
                let rs = self.expr_repr(r);
                self.binop_tv(builder, *op, lv, ls, l_owned, rv, rs, r_owned)
            }
            MirExprKind::UnaryOp { op, e } => match op {
                UnOp::Neg => {
                    let tv = self.lower_expr(builder, e, vars)?;
                    let owned = self.owns(e, tv, vars);
                    match Self::eff_repr(tv, self.expr_repr(e)) {
                        Repr::Int => {
                            let v = self.tv_to_raw(builder, tv, owned, Repr::Int)?;
                            let zero = builder.ins().iconst(types::I64, 0);
                            Ok(TV { v: self.overflow_checked(builder, BinOp::Sub, zero, v)?, repr: Repr::Int })
                        }
                        Repr::Float => {
                            let v = self.tv_to_raw(builder, tv, owned, Repr::Float)?;
                            Ok(TV { v: builder.ins().fneg(v), repr: Repr::Float })
                        }
                        // a fixed-width float: its double negated (exact);
                        // an integer kind: 0 - x, checked
                        Repr::Fix(k) => {
                            let v = self.tv_to_raw(builder, tv, owned, Repr::Fix(k))?;
                            let out = if k.is_float() {
                                let f = builder.ins().bitcast(types::F64, MemFlagsData::new(), v);
                                let n = builder.ins().fneg(f);
                                builder.ins().bitcast(types::I64, MemFlagsData::new(), n)
                            } else {
                                let zero = builder.ins().iconst(types::I64, 0);
                                self.fix_binop(builder, BinOp::Sub, k, zero, v)?.expect("an inline fixed-width operator")
                            };
                            Ok(TV { v: out, repr: Repr::Fix(k) })
                        }
                        _ => {
                            let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                            let out = self.call_rt1(builder, self.rt.neg, &[b])?;
                            if rel {
                                self.release(builder, b)?;
                            }
                            Ok(Self::boxed(out))
                        }
                    }
                }
                UnOp::BitNot => {
                    let tv = self.lower_expr(builder, e, vars)?;
                    let owned = self.owns(e, tv, vars);
                    if Self::eff_repr(tv, self.expr_repr(e)) == Repr::Int {
                        let v = self.tv_to_raw(builder, tv, owned, Repr::Int)?;
                        return Ok(TV { v: builder.ins().bnot(v), repr: Repr::Int });
                    }
                    // an integer kind: the bits flipped, kept to its width
                    if let Repr::Fix(k) = Self::eff_repr(tv, self.expr_repr(e)) {
                        if !k.is_float() {
                            let v = self.tv_to_raw(builder, tv, owned, Repr::Fix(k))?;
                            let ones = builder.ins().iconst(types::I64, if k.is_signed() || k == crate::num::Num::U64 { -1 } else { (1i64 << k.bits()) - 1 });
                            return Ok(TV { v: builder.ins().bxor(v, ones), repr: Repr::Fix(k) });
                        }
                    }
                    let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                    let out = self.call_rt1(builder, self.rt.bitnot, &[b])?;
                    if rel {
                        self.release(builder, b)?;
                    }
                    Ok(Self::boxed(out))
                }
                // `+x` on a number is x
                UnOp::Pos => self.lower_expr(builder, e, vars),
            },
            // two simds compared whole: every lane at once
            MirExprKind::Compare { ops, operands }
                if ops.len() == 1 && matches!(ops[0], CompOp::Eq | CompOp::NotEq) && self.simd_shape(&operands[0]).is_some() && self.simd_shape(&operands[1]).is_some() =>
            {
                let sh = self.simd_shape(&operands[0]).unwrap();
                let a = self.vec_of(builder, &operands[0], &sh, vars)?;
                let b = self.vec_of(builder, &operands[1], &sh, vars)?;
                let all = builder.ins().vec_all_eq(a, b);
                let v = if ops[0] == CompOp::NotEq { builder.ins().bxor_imm(all, 1) } else { all };
                Ok(TV { v, repr: Repr::Bool })
            }
            MirExprKind::Compare { ops, operands } => {
                if ops.len() != 1 || operands.len() != 2 {
                    return self.lower_compare_chain(builder, ops, operands, vars);
                }
                if matches!(ops[0], CompOp::In | CompOp::NotIn) {
                    // `a in b` desugars to Contains::contains(b, a)
                    let (a, arel) = self.lower_boxed(builder, &operands[0], vars)?;
                    let (b, brel) = self.lower_boxed(builder, &operands[1], vars)?;
                    let c = self.call_rt1(builder, self.rt.contains, &[b, a])?;
                    let mut t = self.call_rt1(builder, self.rt.truthy, &[c])?;
                    self.release(builder, c)?;
                    if arel {
                        self.release(builder, a)?;
                    }
                    if brel {
                        self.release(builder, b)?;
                    }
                    if ops[0] == CompOp::NotIn {
                        let one = builder.ins().iconst(types::I8, 1);
                        t = builder.ins().bxor(t, one);
                    }
                    return Ok(TV { v: t, repr: Repr::Bool });
                }
                if let Some(tv) = self.user_operator(builder, ops[0].symbol(), &operands[0], &operands[1], vars)? {
                    return Ok(tv);
                }
                let lv = self.lower_expr(builder, &operands[0], vars)?;
                let l_owned = self.owns(&operands[0], lv, vars);
                self.cover_operand(builder, &operands[0], lv, l_owned)?;
                let rv = self.lower_expr(builder, &operands[1], vars)?;
                let r_owned = self.owns(&operands[1], rv, vars);
                self.cover_operand(builder, &operands[1], rv, r_owned)?;
                let ls = self.expr_repr(&operands[0]);
                let rs = self.expr_repr(&operands[1]);
                let t = self.compare_tv(builder, ops[0], lv, ls, l_owned, rv, rs, r_owned)?;
                Ok(TV { v: t, repr: Repr::Bool })
            }
            MirExprKind::Call { func, args, keywords } => {
                // a constructor call with explicit type arguments:
                // `list[int](...)`, `Pair[int, str](...)` — the type
                // arguments are erased (dynamic semantics); the call is
                // to the base constructor. An index-then-call `fns[0](x)`
                // has a base that is not a constructor and still fails
                // below (function values are a later increment).
                let owned_func;
                let func: &crate::mir::MirExpr = match &func.kind {
                    MirExprKind::Index { value, .. } => match &value.kind {
                        MirExprKind::Name(base)
                            if base == "list"
                                || base == "dict"
                                || base == "set"
                                || self.classes.contains_key(base) =>
                        {
                            owned_func = (**value).clone();
                            &owned_func
                        }
                        _ => func,
                    },
                    _ => func,
                };
                if let MirExprKind::Name(name) = &func.kind {
                    // the program's own name (a local, an extern, a
                    // function) before any builtin of that name
                    if vars.contains_key(name)
                        || self.indirect.contains_key(name)
                        || self.externs.contains_key(name)
                        || self.func_async.contains(name)
                        || self.funcs.contains_key(name)
                    {
                        return self.lower_named_call(builder, name, func.ty.as_ref(), args, vars);
                    }
                    // generators (src/mir_gen.rs)
                    if let Some(tv) = self.lower_generator_call(builder, expr, func, name, args, vars)? {
                        return Ok(tv);
                    }
                    // std.math: raw floats, an instruction or libm's function
                    if crate::num::is_math_fn(name) {
                        let mut xs = Vec::new();
                        for a in args.iter() {
                            xs.push(self.lower_as(builder, a, Repr::Float, vars)?);
                        }
                        return self.lower_math(builder, name, &xs);
                    }
                    // the stdlib table (std.csv, std.re, std.gzip): the
                    // arguments borrowed as boxes, a box back
                    if let Some(&fid) = self.rt.table.get(name.as_str()) {
                        let mut xs = Vec::new();
                        let mut temps = Vec::new();
                        for a in args.iter() {
                            let (v, rel) = self.lower_boxed(builder, a, vars)?;
                            xs.push(v);
                            if rel {
                                self.push_temp(builder, &mut temps, v, a)?;
                            }
                        }
                        let out = self.call_rt1(builder, fid, &xs)?;
                        self.release_all(builder, &temps)?;
                        return Ok(Self::boxed(out));
                    }
                    if name == "len" {
                        let (v, rel) = self.lower_boxed(builder, &args[0], vars)?;
                        let n = self.call_rt1(builder, self.rt.len_raw, &[v])?;
                        if rel {
                            self.release(builder, v)?;
                        }
                        return Ok(TV { v: n, repr: Repr::Int });
                    }
                    if name == "type" {
                        return self.call_boxed1(builder, self.rt.type_of, &args[0], vars);
                    }
                    if name == "range" {
                        // range(N) / range(lo, hi) / range(lo, hi, step) —
                        // materialized list[int] (raw int64 bounds)
                        let (lo, hi, step) = match args.len() {
                            1 => {
                                let n = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                                let zero = builder.ins().iconst(types::I64, 0);
                                let one = builder.ins().iconst(types::I64, 1);
                                (zero, n, one)
                            }
                            2 => {
                                let lo = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                                let hi = self.lower_as(builder, &args[1], Repr::Int, vars)?;
                                let one = builder.ins().iconst(types::I64, 1);
                                (lo, hi, one)
                            }
                            3 => {
                                let lo = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                                let hi = self.lower_as(builder, &args[1], Repr::Int, vars)?;
                                let step = self.lower_as(builder, &args[2], Repr::Int, vars)?;
                                (lo, hi, step)
                            }
                            _ => {
                                return Err(
                                    "Cranelift backend: range() takes 1 to 3 arguments".to_string()
                                )
                            }
                        };
                        return Ok(Self::boxed(self.call_rt1(builder, self.rt.range, &[lo, hi, step])?));
                    }
                    // `uint8(x)`, `float32(x)`, ...: the runtime's checked
                    // conversion of the boxed argument
                    if let Some(k) = crate::num::Num::from_name(name).filter(|_| args.len() == 1) {
                        let tv = self.lower_expr(builder, &args[0], vars)?;
                        // a number (in a register, or boxed at a scalar
                        // type): converted natively
                        let owned = self.owns(&args[0], tv, vars);
                        let from = Self::eff_repr(tv, self.expr_repr(&args[0]));
                        if fix_native(from, k) {
                            let raw = self.tv_to_raw(builder, tv, owned, from)?;
                            let v = self.fix_of(builder, raw, from, k)?.ok_or("a native fixed-width conversion")?;
                            return Ok(TV { v, repr: Repr::Fix(k) });
                        }
                        let (b, rel) = self.tv_to_boxed(builder, tv, owned)?;
                        let tag = builder.ins().iconst(types::I64, k.tag());
                        let out = self.call_rt1(builder, self.rt.num_convert, &[tag, b])?;
                        if rel {
                            self.release(builder, b)?;
                        }
                        return Ok(Self::boxed(out));
                    }
                    if name == "int" || name == "float" || name == "char" {
                        // a conversion: native between registers, the
                        // runtime's from a box
                        let want = match name.as_str() {
                            "int" => Repr::Int,
                            "float" => Repr::Float,
                            _ => Repr::Char,
                        };
                        let tv = self.lower_expr(builder, &args[0], vars)?;
                        let owned = self.owns(&args[0], tv, vars);
                        let v = match (tv.repr, want) {
                            (Repr::Boxed, Repr::Int) => self.call_rt1(builder, self.rt.int_raw, &[tv.v])?,
                            (Repr::Boxed, Repr::Float) => self.call_rt1(builder, self.rt.float_raw, &[tv.v])?,
                            (Repr::Boxed, _) => self.call_rt1(builder, self.rt.char_raw, &[tv.v])?,
                            (Repr::Int, Repr::Char) => self.call_rt1(builder, self.rt.char_of_int, &[tv.v])?,
                            (from, to) => self.convert_raw(builder, tv.v, from, to)?,
                        };
                        if owned {
                            self.release(builder, tv.v)?;
                        }
                        return Ok(TV { v, repr: want });
                    }
                    if name == "str" {
                        return self.call_boxed1(builder, self.rt.display, &args[0], vars);
                    }
                    if name == "bool" {
                        let t = self.lower_bool(builder, &args[0], vars)?;
                        return Ok(TV { v: t, repr: Repr::Bool });
                    }
                    if name == "dict" {
                        // dict() / dict(k = v, ...) — keyword entries only
                        if !args.is_empty() {
                            return Err(
                                "Cranelift backend: dict(...) positional args not supported (first slice)"
                                    .to_string(),
                            );
                        }
                        let entries: Vec<(crate::mir::MirExpr, crate::mir::MirExpr)> = keywords
                            .iter()
                            .map(|(k, v)| (crate::mir::MirExpr { kind: MirExprKind::Str(k.clone()), ty: Some(crate::check::Type::Str), span: v.span }, v.clone()))
                            .collect();
                        return self.lower_dict_literal(builder, expr, &entries, vars);
                    }
                    if name == "argv" {
                        return Ok(Self::boxed(self.call_rt1(builder, self.rt.argv, &[])?));
                    }
                    // `simd(x)` with its lane count (the MIR's `__simd(x, N)`)
                    if name == "__simd" && args.len() == 2 {
                        let (x, rel) = self.lower_boxed(builder, &args[0], vars)?;
                        let n = self.lower_as(builder, &args[1], Repr::Int, vars)?;
                        let v = self.call_rt1(builder, self.rt.simd_new, &[x, n])?;
                        if rel {
                            self.release(builder, x)?;
                        }
                        return Ok(Self::boxed(v));
                    }
                    if name == "perf_counter" {
                        let v = self.call_rt1(builder, self.rt.perf_counter, &[])?;
                        return Ok(TV { v, repr: Repr::Float });
                    }
                    if (name == "format" || name == "__format") && args.len() == 2 {
                        let (v, rel) = self.lower_boxed(builder, &args[0], vars)?;
                        let (spec, rel2) = self.lower_boxed(builder, &args[1], vars)?;
                        let out = self.call_rt1(builder, self.rt.format, &[v, spec])?;
                        if rel {
                            self.release(builder, v)?;
                        }
                        if rel2 {
                            self.release(builder, spec)?;
                        }
                        return Ok(Self::boxed(out));
                    }
                    if name == "exit" && args.len() == 1 && !vars.contains_key("exit") {
                        let code = self.lower_as(builder, &args[0], Repr::Int, vars)?;
                        self.call_rt(builder, self.rt.exit, &[code])?;
                        return Ok(Self::boxed(self.call_rt1(builder, self.rt.box_none, &[])?));
                    }
                    if name == "null" {
                        return Ok(TV { v: builder.ins().iconst(types::I64, 0), repr: Repr::Ptr });
                    }
                    // the runtime library's intrinsics (runtime/core/list.pat)
                    if let Some(tv) = self.lower_intrinsic(builder, expr, name, args, vars)? {
                        return Ok(tv);
                    }
                    // std.ptr: the pointer's elements are the call's type's
                    if (name == "alloc" || name == "ptr_at") && args.len() == 1 {
                        let (_, w) = crate::codegen::ptr_elem_of(expr).ok_or("the element type of this pointer is not known: annotate it")??;
                        // an address: an int, or a uint64's bits
                        let u64_ = Repr::Fix(crate::num::Num::U64);
                        let r = if name == "ptr_at" && self.expr_repr(&args[0]) == u64_ { u64_ } else { Repr::Int };
                        let n = self.lower_as(builder, &args[0], r, vars)?;
                        if name == "ptr_at" {
                            return Ok(TV { v: n, repr: Repr::Ptr });
                        }
                        return Ok(TV { v: self.lower_alloc(builder, n, w)?, repr: Repr::Ptr });
                    }
                    // std.python (Result-returning: the call site unwraps)
                    if name == "py_run" {
                        return self.call_boxed1(builder, self.rt.py_run, &args[0], vars);
                    }
                    if name == "py_eval" {
                        return self.call_boxed1(builder, self.rt.py_eval, &args[0], vars);
                    }
                    // std.task / std.future / std.http: block_on and
                    // par_map return Results (re-raise) — unwrap-or-propagate
                    if name == "block_on" {
                        let (v, rel) = self.lower_boxed(builder, &args[0], vars)?;
                        let r = self.call_rt1(builder, self.rt.block_on, &[v])?;
                        if rel {
                            self.release(builder, v)?;
                        }
                        return Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?));
                    }
                    if name == "spawn_blocking" {
                        // the work runs on the pool, like `spawn`
                        return self.lower_spawn(builder, &args[0], vars);
                    }
                    if name == "par_map" {
                        let (xs, xrel) = self.lower_boxed(builder, &args[0], vars)?;
                        let (f, frel) = self.lower_boxed(builder, &args[1], vars)?;
                        let r = self.call_rt1(builder, self.rt.par_map, &[xs, f])?;
                        if xrel {
                            self.release(builder, xs)?;
                        }
                        if frel {
                            self.release(builder, f)?;
                        }
                        return Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?));
                    }
                    if name == "sleep" {
                        return self.call_boxed1(builder, self.rt.sleep, &args[0], vars);
                    }
                    if name == "gather" {
                        return self.call_boxed1(builder, self.rt.gather, &args[0], vars);
                    }
                    if name == "spawn_local" {
                        let (v, rel) = self.lower_boxed(builder, &args[0], vars)?;
                        let site = self.str_addr(builder, &crate::modules::place_text(expr.span))?;
                        let out = self.call_rt1(builder, self.rt.spawn_local, &[v, site])?;
                        if rel {
                            self.release(builder, v)?;
                        }
                        return Ok(Self::boxed(out));
                    }
                    // class construction: Vec2(1.0, 2.0)
                    if let Some(fields) = self.classes.get(name).cloned() {
                        let field_names = fields.join(",");
                        let class_addr = self.str_addr(builder, name)?;
                        let names_addr = self.str_addr(builder, &field_names)?;
                        let n = builder.ins().iconst(types::I64, fields.len() as i64);
                        let kinds = self.class_kinds.get(name).cloned().unwrap_or_default();
                        let kinds_addr = self.str_addr(builder, &kinds)?;
                        // a class that can run a `drop`: its arguments
                        // first, each guarded, then the instance (a `drop`
                        // never sees a partial one)
                        let mut ready = Vec::new();
                        if self.drop_types.can_drop_opt(expr.ty.as_ref()) {
                            for (k, arg) in args.iter().enumerate().take(fields.len()) {
                                let tv = self.lower_expr(builder, arg, vars)?;
                                let owned = self.owns(arg, tv, vars);
                                let tv = if tv.repr.field_raw() {
                                    tv
                                } else {
                                    let (v, rel) = self.tv_to_boxed(builder, tv, owned)?;
                                    let v = if rel { v } else { self.retain(builder, v)? };
                                    if !self.cover_taken(builder, v, arg, &args[k + 1..])? {
                                        self.pending_temps.push(v);
                                    }
                                    Self::boxed(v)
                                };
                                ready.push(tv);
                            }
                        }
                        let whole = !ready.is_empty();
                        let obj = self.call_rt1(builder, self.rt.class_new, &[class_addr, names_addr, n, kinds_addr])?;
                        // a later argument may raise: the half-built
                        // instance is guarded, so the error path drops it
                        // (and with it the fields already stored); on
                        // success it is handed to the expression's result
                        if !whole {
                            self.pending_temps.push(obj);
                        }
                        for (i, arg) in args.iter().enumerate().take(fields.len()) {
                            let tv = match ready.get(i) {
                                Some(tv) => *tv,
                                None => self.lower_expr(builder, arg, vars)?,
                            };
                            let idx = builder.ins().iconst(types::I64, i as i64);
                            if tv.repr.field_raw() {
                                // a raw scalar straight into its field
                                let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(tv.repr));
                                let bits = match tv.repr {
                                    Repr::Float => builder.ins().bitcast(types::I64, MemFlagsData::new(), tv.v),
                                    Repr::Bool => builder.ins().uextend(types::I64, tv.v),
                                    _ => tv.v,
                                };
                                if crate::codegen::kind_char(tv.repr) == kinds.as_bytes().get(i).copied() {
                                    // the field's own kind: its slot
                                    let slot = self.field_slot_addr(builder, obj, i);
                                    builder.ins().store(MemFlagsData::new(), bits, slot, 0);
                                } else {
                                    self.call_rt(builder, self.rt.field_set_raw, &[obj, idx, tag, bits])?;
                                }
                            } else {
                                let owned = whole || self.owns(arg, tv, vars);
                                let (v, rel) = self.tv_to_boxed(builder, tv, owned)?;
                                if whole {
                                    self.disarm_temp(builder, v);
                                }
                                if kinds.as_bytes().get(i) == Some(&b'b') {
                                    // a box field of a new instance (it held none)
                                    let keep = if rel { v } else { self.retain(builder, v)? };
                                    let slot = self.field_slot_addr(builder, obj, i);
                                    builder.ins().store(MemFlagsData::new(), keep, slot, 0);
                                } else {
                                    self.call_rt(builder, self.rt.field_set_i, &[obj, idx, v])?;
                                    if rel {
                                        self.release(builder, v)?;
                                    }
                                }
                            }
                        }
                        self.disarm_temp(builder, obj);
                        return Ok(Self::boxed(obj));
                    }
                    // enum variant construction: Circle(2.5), Ok(7), ...
                    if let Some((enum_name, _arity)) = self.variants.get(name).cloned() {
                        let enum_addr = self.str_addr(builder, &enum_name)?;
                        let variant_addr = self.str_addr(builder, name)?;
                        // the variant takes its payload
                        let (arr, n, argt) = self.lower_args_array_owned(builder, args, vars)?;
                        let v = self.call_rt1(
                            builder,
                            self.rt.enum_new,
                            &[enum_addr, variant_addr, arr, n],
                        )?;
                        self.disarm_all(builder, &argt);
                        return Ok(Self::boxed(v));
                    }
                    // builtin error type construction: ValueError("msg")
                    if crate::ast::is_builtin_error_type(name) {
                        let type_addr = self.str_addr(builder, name)?;
                        let (msg, rel) = if args.is_empty() {
                            (self.call_rt1(builder, self.rt.box_none, &[])?, true)
                        } else {
                            self.lower_boxed(builder, &args[0], vars)?
                        };
                        let out = self.call_rt1(builder, self.rt.exception_new, &[type_addr, msg])?;
                        if rel {
                            self.release(builder, msg)?;
                        }
                        return Ok(Self::boxed(out));
                    }
                    // a local variable holding a closure: call through
                    // the runtime (locals shadow function names)
                    return self.lower_named_call(builder, name, func.ty.as_ref(), args, vars);
                }
                // method calls: `l.append(x)`, `s.trim()`, `c.get()`, ...
                // the receiver is evaluated exactly once. ALL method
                // calls go through the runtime table (pat_call_method):
                // a user method whose name collides with a builtin
                // method name (add, set, len, ...) must not be misrouted
                // to the builtin — the runtime dispatches on the
                // receiver's type (user methods first, then the builtin
                // collection/str/Option/Result methods). Every method
                // uniformly returns a Result (non-throwing methods are
                // wrapped in Ok, throwing ones forward their Result) —
                // unwrap-or-propagate, so a throwing method's raise is
                // catchable (like `?`).
                // `h.f(x)` of a field `f` (a function value): the field's
                // value called, below (the checker types it so)
                let field_call = matches!(&func.kind, MirExprKind::Attr { value, name } if self.field_index(value, name).is_some());
                if let (MirExprKind::Attr { value, name: attr_name }, false) = (&func.kind, field_call) {
                    if let Some(tv) = self.lower_fast_method(builder, value, attr_name, args, vars)? {
                        return Ok(tv);
                    }
                    // (its parts evaluated once: read here, and written when
                    // the method gives a `var self` a new value)
                    let (place, rvars, held) = self.stable_args(builder, std::slice::from_ref(&**value), vars)?;
                    let place = &place[0];
                    let (recv, rrel) = self.lower_boxed(builder, place, &rvars)?;
                    let name_addr = self.str_addr(builder, attr_name)?;
                    let (sargs, vars2, rel) = self.stable_args(builder, args, vars)?;
                    // the receiver's place, when the call names one: a
                    // `var self` the method gives a new value is written
                    // back there (bit 41 asks for it, in an extra slot)
                    let recv_place = match &value.kind {
                        MirExprKind::Name(n) if vars.contains_key(n) || self.indirect.contains_key(n) || self.globals.contains(n) => Some(WriteTarget::Place((**value).clone())),
                        _ if Self::boxed_place(place) => self.held_target(place),
                        _ => None,
                    };
                    // bit 40 asks for changed `var` arguments back (a
                    // program method's trampoline hands them back in their
                    // slots) when the receiver is a user class or enum;
                    // bit 41 asks for a changed `var self` back in an extra
                    // slot, when the receiver is a place. The runtime's own
                    // builtin methods mask both bits.
                    let user = self.static_type_name(value).is_some_and(|t| self.classes.contains_key(&t) || self.variants.values().any(|(e, _)| *e == t));
                    let mut nbits = args.len() as i64;
                    if user || recv_place.is_some() {
                        nbits |= 1i64 << 40;
                    }
                    if recv_place.is_some() {
                        nbits |= 1i64 << 41;
                    }
                    let n = builder.ins().iconst(types::I64, nbits);
                    // the extra slot, only when the receiver is a place:
                    // the trampoline hands a changed `var self` back in the
                    // slot past the last argument; initialize it to the
                    // receiver so a callee that does not write it leaves it
                    // unchanged
                    let (arr, temps) = if recv_place.is_some() {
                        let (arr, _, temps) = self.lower_args_array_n(builder, &sargs, &vars2, args.len() + 1)?;
                        builder.ins().store(MemFlagsData::new(), recv, arr, (args.len() * 8) as i32);
                        (arr, temps)
                    } else {
                        let (arr, _, temps) = self.lower_args_array(builder, &sargs, &vars2)?;
                        (arr, temps)
                    };
                    let before = self.arg_words(builder, arr, args.len());
                    let r = self.call_rt1(builder, self.rt.call_method, &[recv, name_addr, arr, n])?;
                    self.class_args_back(builder, args, arr, vars)?;
                    self.class_arg_back(builder, value, recv, vars)?;
                    self.args_taken_back(builder, &sargs, arr, &before, &vars2)?;
                    // a `var self` the method gave a new value, handed back
                    // in the extra slot: write it to the receiver's place
                    if recv_place.is_some() {
                    let recv_new = builder.ins().load(types::I64, MemFlagsData::new(), arr, (args.len() * 8) as i32);
                    let recv_changed = builder.ins().icmp(IntCC::NotEqual, recv_new, recv);
                    let (recv_yes, recv_end) = (builder.create_block(), builder.create_block());
                    builder.ins().brif(recv_changed, recv_yes, &[], recv_end, &[]);
                    builder.switch_to_block(recv_yes);
                    builder.seal_block(recv_yes);
                    let place = recv_place;
                    if let Some(target) = place {
                        self.wb_counter += 1;
                        let slot = new_slot(builder);
                        builder.ins().stack_store(self.pointer_type, recv_new, slot, 0);
                        let wb = WriteBack {
                            repr: Repr::Boxed,
                            in_place: false,
                            slot,
                            value: format!("__wbrecv{}", self.wb_counter),
                            ty: value.ty.clone(),
                            extra: vec![],
                            target,
                            release: vec![],
                            framed: false,
                            was: None,
                            pending: vec![],
                        };
                        self.finish_write_back(builder, wb, &rvars)?;
                    } else {
                        self.release(builder, recv_new)?;
                    }
                    builder.ins().jump(recv_end, &[]);
                    builder.switch_to_block(recv_end);
                    builder.seal_block(recv_end);
                    }
                    self.release_all(builder, &temps)?;
                    self.release_all(builder, &rel)?;
                    if rrel {
                        self.release(builder, recv)?;
                    }
                    self.release_all(builder, &held)?;
                    return Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?));
                }
                // any other function-typed expression (an index into a
                // list of closures, a field, a conditional, ...): call
                // through the runtime
                let (fv, frel) = self.lower_boxed(builder, func, vars)?;
                if let Some(tv) = self.call_value_typed(builder, fv, func.ty.as_ref(), args, vars)? {
                    if frel {
                        self.release(builder, fv)?;
                    }
                    return Ok(tv);
                }
                let (sargs, vars2, rel) = self.stable_args(builder, args, vars)?;
                let (arr, _, temps) = self.lower_args_array(builder, &sargs, &vars2)?;
                let before = self.arg_words(builder, arr, args.len());
                let n = self.nargs_taking_back(builder, args.len());
                let r = self.call_rt1(builder, self.rt.call_closure, &[fv, arr, n])?;
                self.class_args_back(builder, args, arr, vars)?;
                self.args_taken_back(builder, &sargs, arr, &before, &vars2)?;
                self.release_all(builder, &temps)?;
                self.release_all(builder, &rel)?;
                if frel {
                    self.release(builder, fv)?;
                }
                // the lifted lambda is Result-returning: unwrap-or-propagate
                Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?))
            }
            MirExprKind::Tuple(elems) => {
                // the tuple takes its items (evaluated first, then moved
                // into the library's tuple box)
                let (arr, n, argt) = self.lower_args_array_owned(builder, elems, vars)?;
                if elems.is_empty() || !self.funcs.contains_key("__tuple_alloc") {
                    let v = self.call_rt1(builder, self.rt.tuple_new, &[arr, n])?;
                    self.disarm_all(builder, &argt);
                    return Ok(Self::boxed(v));
                }
                let b = self.call_library(builder, "__tuple_alloc", &[TV { v: n, repr: Repr::Int }])?.v;
                let items = self.tuple_items(builder, b);
                for j in 0..elems.len() {
                    let w = builder.ins().load(types::I64, MemFlagsData::new(), arr, 8 * j as i32);
                    builder.ins().store(MemFlagsData::new(), w, items, 8 * j as i32);
                }
                self.disarm_all(builder, &argt);
                Ok(Self::boxed(b))
            }
            MirExprKind::List(elems) | MirExprKind::Set(elems) => self.lower_list_literal(builder, expr, elems, vars),
            MirExprKind::Dict(entries) => self.lower_dict_literal(builder, expr, entries, vars),
            MirExprKind::Index { value, index } if crate::codegen::ptr_elem_of(value).is_some() => {
                let (r, w) = crate::codegen::ptr_elem_of(value).unwrap()?;
                let at = self.ptr_slot(builder, value, index, w, vars)?;
                if let Some(shape) = crate::codegen::ptr_simd_of(value) {
                    return self.simd_load(builder, at, shape);
                }
                self.ptr_load_in(builder, at, r, true, Self::element_region(value))
            }
            // a field of a tuple aggregate, at a constant index: its word
            MirExprKind::Index { value, index }
                if matches!((self.expr_repr(value), &index.kind), (Repr::Enum(id), MirExprKind::Int(k)) if self.layout(id).is_tuple() && (*k as usize) < self.layout(id).variants[0].1.len()) =>
            {
                let (Repr::Enum(id), MirExprKind::Int(k)) = (self.expr_repr(value), &index.kind) else { unreachable!() };
                let r = self.layout(id).variants[0].1[*k as usize];
                // a temporary tuple (a list's element read, a call's
                // result): its field moves out, its other references are
                // released; a local's is read in place
                let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
                self.agg_take_field(builder, id, addr, *k as usize, r, owned)
            }
            // a field of a tuple box, at a constant index: read in place
            MirExprKind::Index { value, index }
                if self.expr_repr(value) == Repr::Boxed
                    && matches!((value.ty.as_ref().map(crate::codegen::strip_qual), &index.kind), (Some(crate::check::Type::Tuple(ts)), MirExprKind::Int(k)) if (*k as usize) < ts.len()) =>
            {
                let (Some(crate::check::Type::Tuple(ts)), MirExprKind::Int(k)) = (value.ty.as_ref().map(crate::codegen::strip_qual), &index.kind) else { unreachable!() };
                let r = crate::codegen::value_repr_of_type(&ts[*k as usize]);
                let r = if r.is_raw() && r != Repr::Ptr { r } else { Repr::Boxed };
                let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                let out = self.tuple_box_field(builder, v, *k as usize, r)?;
                if vrel {
                    self.release(builder, v)?;
                }
                Ok(TV { v: out, repr: r })
            }
            // a simd's lane: its bits, at the lane's type
            MirExprKind::Index { value, index }
                if self.expr_repr(index) == Repr::Int
                    && matches!(value.ty.as_ref().map(crate::codegen::strip_qual), Some(crate::check::Type::Simd(l, n)) if matches!(**n, crate::check::Type::Const(_)) && crate::codegen::value_repr_of_type(l).is_raw() && crate::codegen::value_repr_of_type(l) != Repr::Ptr) =>
            {
                let Some(crate::check::Type::Simd(lane, n)) = value.ty.as_ref().map(crate::codegen::strip_qual) else { unreachable!() };
                let crate::check::Type::Const(n) = **n else { unreachable!() };
                let r = crate::codegen::value_repr_of_type(lane);
                // a simd aggregate's lanes: a vector register, stored in a
                // slot, one lane loaded (no box)
                let vreg = match self.simd_shape(value) {
                    Some(sh) if matches!(self.expr_repr(value), Repr::Enum(id) if self.layout(id).simd_type().is_some()) => Some((self.vec_of(builder, value, &sh, vars)?, sh)),
                    _ => None,
                };
                let (v, vrel) = if vreg.is_some() { (builder.ins().iconst(types::I64, 0), false) } else { self.lower_boxed(builder, value, vars)? };
                let i = self.lower_as(builder, index, Repr::Int, vars)?;
                // a negative index counts from the end
                let neg = builder.ins().icmp_imm(IntCC::SignedLessThan, i, 0);
                let up = builder.ins().iadd_imm(i, n as i64);
                let i = builder.ins().select(neg, up, i);
                let ok = builder.ins().icmp_imm(IntCC::UnsignedLessThan, i, n as i64);
                let (bad_b, ok_b) = (builder.create_block(), builder.create_block());
                builder.ins().brif(ok, ok_b, &[], bad_b, &[]);
                builder.switch_to_block(bad_b);
                builder.seal_block(bad_b);
                let m = self.lower_str_literal(builder, "IndexError: simd lane out of bounds")?;
                self.call_rt(builder, self.rt.panic_obj, &[m])?;
                // never returns: the block ends here
                builder.ins().trap(crate::lir::compat::TrapCode::unwrap_user(1));
                builder.switch_to_block(ok_b);
                builder.seal_block(ok_b);
                if let Some((vec, sh)) = vreg {
                    let lane = builder.ins().extractlane_dyn(vec, i);
                    let bits = Self::bits_of_lane(builder, lane, &sh);
                    return Ok(TV { v: Self::bits_to_raw(builder, bits, r), repr: r });
                }
                let p = self.call_rt1(builder, self.rt.simd_bits, &[v])?;
                let off = builder.ins().imul_imm(i, 8);
                let at = builder.ins().iadd(p, off);
                let bits = builder.ins().load(types::I64, MemFlagsData::new(), at, 0);
                if vrel {
                    self.release(builder, v)?;
                }
                Ok(TV { v: Self::bits_to_raw(builder, bits, r), repr: r })
            }
            MirExprKind::Index { value, index } => {
                // a class's `operator []`: its impl, called directly
                if let Some(tv) = self.user_operator(builder, "[]", value, index, vars)? {
                    return Ok(tv);
                }
                // l[i] / d[k] / s[i] — a raw int index stays raw; an element
                // of a list of scalars comes out raw; any other element
                // comes out retained (boxed)
                let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                let ktv = self.lower_expr(builder, index, vars)?;
                let out = if ktv.repr == Repr::Int {
                    self.call_rt1(builder, self.rt.index_get_i, &[v, ktv.v])?
                } else {
                    let kowned = self.owns(index, ktv, vars);
                    let (k, krel) = self.tv_to_boxed(builder, ktv, kowned)?;
                    let out = self.call_rt1(builder, self.rt.index_get, &[v, k])?;
                    if krel {
                        self.release(builder, k)?;
                    }
                    out
                };
                if vrel {
                    self.release(builder, v)?;
                }
                Ok(Self::boxed(out))
            }
            MirExprKind::Slice { value, lower, upper } => {
                // v[lo:hi] on lists and strings — open bounds default to
                // 0 / len(v); the runtime clamps and swaps (matching the
                // interpreter)
                let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                let lo_raw = match lower {
                    Some(e) => self.lower_as(builder, e, Repr::Int, vars)?,
                    None => builder.ins().iconst(types::I64, 0),
                };
                let hi_raw = match upper {
                    Some(e) => self.lower_as(builder, e, Repr::Int, vars)?,
                    None => self.call_rt1(builder, self.rt.len_raw, &[v])?,
                };
                let out = self.call_rt1(builder, self.rt.slice, &[v, lo_raw, hi_raw])?;
                if vrel {
                    self.release(builder, v)?;
                }
                Ok(Self::boxed(out))
            }
            // a field of a class by value: its word
            MirExprKind::Attr { value, name } if self.class_layout(value).is_some() && self.field_index(value, name).is_some() => {
                let id = self.class_layout(value).unwrap();
                let i = self.field_index(value, name).unwrap();
                let r = self.layout(id).variants[0].1[i];
                let (addr, rel) = self.class_place(builder, value, id, vars)?;
                let w = self.agg_word(builder, id, addr, i);
                if let Some(b) = rel {
                    self.release(builder, b)?;
                }
                Ok(TV { v: Self::bits_to_raw(builder, w, r), repr: r })
            }
            MirExprKind::Attr { value, name } => {
                // field access: v.x. A scalar field of a known class is
                // read raw (no count touched); otherwise the field comes
                // out retained — by index when the class is known, by name
                // otherwise. A known field's receiver is read at once
                // before the load: a list's element borrowed (lower_recv)
                let (v, root) = if self.field_index(value, name).is_some() {
                    self.lower_recv(builder, value, vars)?
                } else {
                    let (v, vrel) = self.lower_boxed(builder, value, vars)?;
                    (v, vrel.then_some(v))
                };
                let static_repr = self.expr_repr(expr);
                if let (Some(i), true) = (self.field_index(value, name), static_repr.field_raw()) {
                    // a field stored raw whose kind is the static type:
                    // the payload loaded inline from the instance (the
                    // runtime asserts the layout); otherwise the runtime
                    // converts
                    let kind = self.field_kind(value, i);
                    let bits = if kind == Some(static_repr) {
                        let slot = self.field_slot_addr(builder, v, i);
                        builder.ins().load(types::I64, Self::field_flags(), slot, 0)
                    } else {
                        let idx = builder.ins().iconst(types::I64, i as i64);
                        let tag = builder.ins().iconst(types::I64, crate::codegen::repr_tag(static_repr));
                        self.call_rt1(builder, self.rt.field_get_raw, &[v, idx, tag])?
                    };
                    if let Some(r) = root {
                        self.release(builder, r)?;
                    }
                    let raw = match static_repr {
                        Repr::Float => builder.ins().bitcast(types::F64, MemFlagsData::new(), bits),
                        Repr::Bool => builder.ins().ireduce(types::I8, bits),
                        _ => bits,
                    };
                    return Ok(TV { v: raw, repr: static_repr });
                }
                let out = match self.field_index(value, name) {
                    // a box field: its box, retained
                    Some(i) if self.field_is_box(value, i) => {
                        let slot = self.field_slot_addr(builder, v, i);
                        let b = builder.ins().load(types::I64, Self::field_flags(), slot, 0);
                        self.retain(builder, b)?
                    }
                    Some(i) => {
                        let idx = builder.ins().iconst(types::I64, i as i64);
                        self.call_rt1(builder, self.rt.field_get_i, &[v, idx])?
                    }
                    None => {
                        let name_addr = self.str_addr(builder, name)?;
                        self.call_rt1(builder, self.rt.field_get, &[v, name_addr])?
                    }
                };
                if let Some(r) = root {
                    self.release(builder, r)?;
                }
                Ok(Self::boxed(out))
            }
            MirExprKind::Display { expr } => {
                // f-string interpolation: __display(e)
                self.call_boxed1(builder, self.rt.display, expr, vars)
            }
            MirExprKind::Propagate { expr } => {
                // `expr?`: unwrap a Result — an Err propagates (return Err
                // in a throwing top-level function, else boundary report)
                if let Repr::Enum(id) = self.expr_repr(expr) {
                    if self.layout(id).enum_name == "Result" {
                        return self.propagate_agg(builder, expr, id, vars);
                    }
                }
                let v = self.lower_owned_boxed(builder, expr, vars)?;
                Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, v)?))
            }
            MirExprKind::EnumCheck { value, variant }
                if matches!(self.expr_repr(value), Repr::Enum(id) if self.layout(id).tag_of(variant).is_some()) =>
            {
                let Repr::Enum(id) = self.expr_repr(value) else { unreachable!() };
                let t = self.layout(id).tag_of(variant).unwrap();
                let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
                let tag = self.agg_tag(builder, id, addr);
                let c = builder.ins().icmp_imm(IntCC::Equal, tag, t);
                if owned {
                    self.agg_release(builder, id, addr)?;
                }
                Ok(TV { v: c, repr: Repr::Bool })
            }
            MirExprKind::EnumCheck { value, variant } => {
                // match desugaring: is `value` an enum of this variant?
                // (a raw bool)
                let (v, rel) = self.lower_boxed(builder, value, vars)?;
                let variant_addr = self.str_addr(builder, variant)?;
                let t = self.call_rt1(builder, self.rt.enum_is_variant, &[v, variant_addr])?;
                if rel {
                    self.release(builder, v)?;
                }
                Ok(TV { v: t, repr: Repr::Bool })
            }
            MirExprKind::EnumPayload { value, index, variant }
                if matches!(self.expr_repr(value), Repr::Enum(id) if self.layout(id).field(variant, *index).is_some()) =>
            {
                let Repr::Enum(id) = self.expr_repr(value) else { unreachable!() };
                let r = self.layout(id).field(variant, *index).unwrap();
                let (addr, owned) = self.lower_agg(builder, value, id, vars)?;
                self.agg_take_field(builder, id, addr, *index, r, owned)
            }
            MirExprKind::EnumPayload { value, index, .. } => {
                // match desugaring: the i-th payload element (retained)
                let (v, rel) = self.lower_boxed(builder, value, vars)?;
                let i = builder.ins().iconst(types::I64, *index as i64);
                let out = self.call_rt1(builder, self.rt.enum_payload, &[v, i])?;
                if rel {
                    self.release(builder, v)?;
                }
                Ok(Self::boxed(out))
            }
            MirExprKind::ErrorIs { value, type_name } => {
                // try/except desugaring: is the raised error of this type?
                // (a raw bool)
                let (v, rel) = self.lower_boxed(builder, value, vars)?;
                let tn_addr = self.str_addr(builder, type_name)?;
                let t = self.call_rt1(builder, self.rt.error_is, &[v, tn_addr])?;
                if rel {
                    self.release(builder, v)?;
                }
                Ok(TV { v: t, repr: Repr::Bool })
            }
            MirExprKind::ClosureNew { func, captures, move_ } => {
                // lambda lifting: a closure over the lifted lambda
                // function — build the captures array (a shared-borrow
                // snapshot, boxed) and call pat_closure_new with the
                // trampoline's address
                let lambda_fid = self
                    .funcs
                    .get(func)
                    .copied()
                    .ok_or_else(|| format!("Cranelift backend: lifted lambda `{}` not found", func))?;
                let n_total = self
                    .func_param_counts
                    .get(func)
                    .copied()
                    .ok_or_else(|| format!("Cranelift backend: lifted lambda `{}` not found", func))?;
                let n_captures = captures.len();
                let tramp_name = format!("{}__t", func);
                let tid = match self.fn_tramps.get(func) {
                    Some(tid) => *tid,
                    None => {
                        // a lifted lambda is always Result-returning
                        let wraps_ok = !self.func_throws.get(func).copied().unwrap_or(false);
                        let abi = self.func_sigs.get(func).cloned().unwrap_or((vec![Repr::Boxed; n_total], Repr::Boxed));
                        let tid = self.lower_lambda_trampoline(
                            &tramp_name,
                            lambda_fid,
                            n_captures,
                            n_total,
                            wraps_ok,
                            &abi,
                        )?;
                        self.fn_tramps.insert(func.clone(), tid);
                        tid
                    }
                };
                // the captures array (a snapshot of the current values,
                // boxed; the closure retains them)
                let (caps_addr, caps_n, temps) = if n_captures == 0 {
                    (
                        builder.ins().iconst(self.pointer_type, 0),
                        builder.ins().iconst(types::I64, 0),
                        Vec::new(),
                    )
                } else {
                    let slot = builder.create_sized_stack_slot(StackSlotData::new(
                        StackSlotKind::ExplicitSlot,
                        (n_captures * 8) as u32,
                        3,
                    ));
                    let mut temps = Vec::new();
                    for (i, c) in captures.iter().enumerate() {
                        // a `move lambda` takes the captured value out of
                        // its binding (the Move lowering NULLs the slot, so
                        // the scope-end drop skips it; the closure's retain
                        // owns the reference)
                        let (v, rel) = if *move_ {
                            let me = crate::mir::MirExpr {
                                ty: None,
                                kind: MirExprKind::Move { name: c.clone() },
                                span: crate::lexer::Span { start: 0, end: 0, line: 0, col: 0, file: 0 },
                            };
                            self.lower_boxed(builder, &me, vars)?
                        } else {
                            let tv = self.load_var(builder, c, vars)?;
                            let owned = tv.repr == Repr::Boxed && !self.holds_ref(c, vars);
                            self.tv_to_boxed(builder, tv, owned)?
                        };
                        if rel {
                            let of = crate::mir::MirExpr { ty: None, kind: MirExprKind::Name(c.clone()), span: crate::lexer::Span::default() };
                            self.push_temp(builder, &mut temps, v, &of)?;
                        }
                        builder
                            .ins()
                            .stack_store(self.pointer_type, v, slot, (i * 8) as i32);
                    }
                    let addr = builder.ins().stack_addr(self.pointer_type, slot, 0);
                    let n = builder.ins().iconst(types::I64, n_captures as i64);
                    (addr, n, temps)
                };
                let func_ref = self.module.declare_func_in_func(tid, builder.func);
                let tramp_addr = builder.ins().func_addr(self.pointer_type, func_ref);
                let (direct, sig) = self.direct_entry_words(builder, func, n_captures)?;
                let (kinds, nargs) = match self.func_sigs.get(func) {
                    Some((ps, _)) => self.kinds_of(&ps[n_captures.min(ps.len())..]),
                    None => (String::new(), (n_total - n_captures) as i64),
                };
                let nargs_v = builder.ins().iconst(types::I64, nargs);
                let kinds_addr = self.str_addr(builder, &kinds)?;
                let closure = self.call_rt1(builder, self.rt.closure_new, &[tramp_addr, direct, sig, caps_addr, caps_n, nargs_v, kinds_addr])?;
                self.release_all(builder, &temps)?;
                Ok(Self::boxed(closure))
            }
            MirExprKind::Not(e) => {
                let t = self.lower_bool(builder, e, vars)?;
                let one = builder.ins().iconst(types::I8, 1);
                Ok(TV { v: builder.ins().bxor(t, one), repr: Repr::Bool })
            }
            MirExprKind::BoolOp { op, values } => {
                // `and` / `or` — short-circuit, yields the deciding value.
                // The carried result crosses block boundaries, so the
                // blocks take it as a parameter. All-bool operands (by
                // representation or static type): raw bools; otherwise
                // the boxed values (a borrow retained: the branches meet
                // with one ownership).
                let all_bool = values.iter().all(|v| self.expr_repr(v) == Repr::Bool);
                let repr = if all_bool { Repr::Bool } else { Repr::Boxed };
                let mut result = if all_bool {
                    self.lower_bool(builder, &values[0], vars)?
                } else {
                    self.lower_owned_boxed(builder, &values[0], vars)?
                };
                for v in &values[1..] {
                    let t = if all_bool { result } else { self.call_rt1(builder, self.rt.truthy, &[result])? };
                    let eval_b = builder.create_block();
                    builder.append_block_param(eval_b, repr.lir_type());
                    let next_b = builder.create_block();
                    builder.append_block_param(next_b, repr.lir_type());
                    match op {
                        BoolOp::And => {
                            builder
                                .ins()
                                .brif(t, eval_b, &[BlockArg::Value(result)], next_b, &[BlockArg::Value(result)]);
                        }
                        BoolOp::Or => {
                            builder
                                .ins()
                                .brif(t, next_b, &[BlockArg::Value(result)], eval_b, &[BlockArg::Value(result)]);
                        }
                    }
                    builder.switch_to_block(eval_b);
                    let new_result = if all_bool {
                        self.lower_bool(builder, v, vars)?
                    } else {
                        // the deciding value is replaced: release it
                        let dead = builder.block_params(eval_b)[0];
                        self.release(builder, dead)?;
                        self.lower_owned_boxed(builder, v, vars)?
                    };
                    builder.ins().jump(next_b, &[BlockArg::Value(new_result)]);
                    builder.switch_to_block(next_b);
                    result = builder.block_params(next_b)[0];
                }
                Ok(TV { v: result, repr })
            }
            MirExprKind::Cond { test, body, orelse } => {
                // `body if test else orelse` — the result crosses block
                // boundaries, so the merge block takes it as a parameter:
                // a raw value when both branches have that static
                // representation, else boxed (owned)
                let t = self.lower_bool(builder, test, vars)?;
                let bs = self.expr_repr(body);
                let os = self.expr_repr(orelse);
                let repr = if bs == os && bs.is_raw() { bs } else { Repr::Boxed };
                let then_b = builder.create_block();
                let else_b = builder.create_block();
                let merge_b = builder.create_block();
                builder.append_block_param(merge_b, repr.lir_type());
                builder.ins().brif(t, then_b, &[], else_b, &[]);
                builder.switch_to_block(then_b);
                let v_then = if repr == Repr::Boxed {
                    self.lower_owned_boxed(builder, body, vars)?
                } else {
                    self.lower_as(builder, body, repr, vars)?
                };
                builder.ins().jump(merge_b, &[BlockArg::Value(v_then)]);
                builder.switch_to_block(else_b);
                let v_else = if repr == Repr::Boxed {
                    self.lower_owned_boxed(builder, orelse, vars)?
                } else {
                    self.lower_as(builder, orelse, repr, vars)?
                };
                builder.ins().jump(merge_b, &[BlockArg::Value(v_else)]);
                builder.switch_to_block(merge_b);
                Ok(TV { v: builder.block_params(merge_b)[0], repr })
            }
            MirExprKind::Move { name } => {
                // the reference moves out: the slot is NULLed so the
                // scope-end release skips it (a borrowed parameter has no
                // reference of its own to give: one is retained; a raw
                // value is copied)
                if let (false, Some((_, repr))) = (vars.contains_key(name), self.indirect.get(name).copied()) {
                    // an enclosing function's local a try body reaches by
                    // address: its slot's reference moves out the same way
                    // (an enum's aggregate: boxed, its references given back)
                    let b = self.load_var(builder, name, vars)?;
                    if let Repr::Enum(id) = repr {
                        let addr = self.var_addr(builder, name, vars)?;
                        self.agg_release(builder, id, addr)?;
                    }
                    if matches!(repr, Repr::Boxed | Repr::Enum(_)) {
                        self.null_slot(builder, name, vars);
                    }
                    return Ok(b);
                }
                let vs = *vars.get(name).ok_or_else(|| format!("undefined variable `{}`", name))?;
                if let Repr::Enum(id) = vs.repr {
                    // an enum's aggregate: boxed, and the slot's references
                    // given back (a borrowed parameter keeps its own)
                    let b = self.load_var(builder, name, vars)?;
                    if !self.borrowed_params.contains(name) {
                        let addr = builder.ins().stack_addr(self.pointer_type, vs.slot, 0);
                        self.agg_release(builder, id, addr)?;
                        self.agg_zero(builder, id, addr);
                    }
                    return Ok(b);
                }
                let v = self.slot_load(builder, vs);
                if vs.repr != Repr::Boxed {
                    return Ok(TV { v, repr: vs.repr });
                }
                if self.borrowed_params.contains(name) {
                    return Ok(Self::boxed(self.retain(builder, v)?));
                }
                let zero = builder.ins().iconst(self.pointer_type, 0);
                self.slot_store(builder, vs, zero);
                self.moved_slots.insert(vs.slot);
                Ok(Self::boxed(v))
            }
            // await/block_on: a Task yields its outcome, a Future is
            // driven inline; the result is the Result error channel
            // (re-raise) — unwrap-or-propagate (like `?`)
            MirExprKind::Await { expr } => {
                let (v, rel) = self.lower_boxed(builder, expr, vars)?;
                let r = self.call_rt1(builder, self.rt.await_, &[v])?;
                if rel {
                    self.release(builder, v)?;
                }
                Ok(Self::boxed(self.lower_unwrap_or_propagate(builder, r)?))
            }
            MirExprKind::Spawn { expr } => self.lower_spawn(builder, expr, vars),
            other => Err(format!(
                "Cranelift backend: expression not supported (first slice): {:?}",
                other
            )),
        }
    }
}

/// The Cranelift type of an FFI kind (C ABI: int64_t / double / bool).
fn ffi_ir_type(k: FfiKind) -> crate::lir::Ty {
    match k {
        FfiKind::Float => types::F64,
        FfiKind::Float32 => types::F32,
        FfiKind::Bool => types::I8,
        FfiKind::IntN { bits: 8, .. } => types::I8,
        FfiKind::IntN { bits: 16, .. } => types::I16,
        FfiKind::IntN { .. } => types::I32,
        _ => types::I64,
    }
}

/// A C parameter or result: a narrow integer is extended to its
/// register by the caller (sign or zero, as its C type says).
fn ffi_abi_param(k: FfiKind) -> AbiParam {
    match k {
        FfiKind::IntN { signed: true, .. } => AbiParam::new(ffi_ir_type(k)).sext(),
        FfiKind::IntN { signed: false, .. } => AbiParam::new(ffi_ir_type(k)).uext(),
        _ => AbiParam::new(ffi_ir_type(k)),
    }
}

/// An `extern "C"` declaration's parameter kinds and result kind.
fn ffi_signature(f: &crate::ast::ExternFn) -> Result<(Vec<FfiKind>, FfiKind), String> {
    let mut params = Vec::new();
    for p in &f.params {
        if let ParamKind::Normal { ty, .. } = &p.kind {
            params.push(
                crate::ast::ffi_kind_of(ty)
                    .ok_or_else(|| format!("extern function `{}`: a parameter type is not FFI-safe", f.name))?,
            );
        }
    }
    let ret = crate::ast::ffi_kind_of(&f.ret)
        .ok_or_else(|| format!("extern function `{}`: the return type is not FFI-safe", f.name))?;
    Ok((params, ret))
}

/// The names a function body rebinds, moves or deletes: a `ref`
/// parameter among them must own its slot (retained on entry). Shared
/// with the LLVM backend.
pub(crate) fn rebound_names(block: &MirBlock, out: &mut HashSet<String>) {
    fn expr(e: &crate::mir::MirExpr, out: &mut HashSet<String>) {
        e.walk(&mut |x| {
            if let MirExprKind::Move { name } = &x.kind {
                out.insert(name.clone());
            }
        });
    }
    for st in &block.stmts {
        match &st.kind {
            MirStmtKind::Assign { target, value } => {
                if let MirExprKind::Name(n) = &target.kind {
                    out.insert(n.clone());
                }
                expr(target, out);
                expr(value, out);
            }
            MirStmtKind::AugAssign { target, value, .. } => {
                if let MirExprKind::Name(n) = &target.kind {
                    out.insert(n.clone());
                }
                expr(value, out);
            }
            MirStmtKind::Del { name } => {
                out.insert(name.clone());
            }
            MirStmtKind::Let { value, .. } | MirStmtKind::LetUnwrap { value, .. } => expr(value, out),
            MirStmtKind::Move { from, .. } => {
                out.insert(from.clone());
            }
            MirStmtKind::Expr { expr: e } | MirStmtKind::Raise { value: e } => expr(e, out),
            MirStmtKind::Return { value: Some(e) } => expr(e, out),
            MirStmtKind::Assert { test, msg } => {
                expr(test, out);
                if let Some(m) = msg {
                    expr(m, out);
                }
            }
            MirStmtKind::If { cond, body, elifs, orelse } => {
                expr(cond, out);
                rebound_names(body, out);
                for (c, b) in elifs {
                    expr(c, out);
                    rebound_names(b, out);
                }
                if let Some(b) = orelse {
                    rebound_names(b, out);
                }
            }
            MirStmtKind::While { cond, body } => {
                expr(cond, out);
                rebound_names(body, out);
            }
            MirStmtKind::For { iter, body, .. } => {
                expr(iter, out);
                rebound_names(body, out);
            }
            MirStmtKind::Try { body, handlers, orelse, finally } => {
                rebound_names(body, out);
                for h in handlers {
                    rebound_names(&h.body, out);
                }
                if let Some(b) = orelse {
                    rebound_names(b, out);
                }
                if let Some(b) = finally {
                    rebound_names(b, out);
                }
            }
            MirStmtKind::Block { block } | MirStmtKind::Unsafe { body: block } => rebound_names(block, out),
            _ => {}
        }
    }
}

/// The names a block binds anywhere (`let`, `with`, borrows, moves, `for`
/// targets, `except ... as`), nested blocks included: a parameter of the
/// same name is shadowed there.
pub(crate) fn bound_names(block: &MirBlock, out: &mut HashSet<String>) {
    for st in &block.stmts {
        match &st.kind {
            MirStmtKind::Let { name, .. } | MirStmtKind::LetUnwrap { name, .. } => {
                out.insert(name.clone());
            }
            MirStmtKind::BorrowRef { to, .. } | MirStmtKind::Move { to, .. } => {
                out.insert(to.clone());
            }
            MirStmtKind::If { body, elifs, orelse, .. } => {
                bound_names(body, out);
                for (_, b) in elifs {
                    bound_names(b, out);
                }
                if let Some(b) = orelse {
                    bound_names(b, out);
                }
            }
            MirStmtKind::While { body, .. } => bound_names(body, out),
            MirStmtKind::For { targets, body, .. } => {
                out.extend(targets.iter().cloned());
                bound_names(body, out);
            }
            MirStmtKind::Try { body, handlers, orelse, finally } => {
                bound_names(body, out);
                for h in handlers {
                    if let Some(n) = &h.name {
                        out.insert(n.clone());
                    }
                    bound_names(&h.body, out);
                }
                if let Some(b) = orelse {
                    bound_names(b, out);
                }
                if let Some(b) = finally {
                    bound_names(b, out);
                }
            }
            MirStmtKind::Block { block } | MirStmtKind::Unsafe { body: block } => bound_names(block, out),
            _ => {}
        }
    }
}

/// A function definition error with the verifier's findings spelled
/// out (and the IR of the function, for a lowering bug).
fn define_error(_ctx: &Context, e: String) -> String {
    e
}

/// The doubles bounding an integer kind's values, for a float's
/// conversion: [lo, hi] (a uint64's hi, 2^64, excluded).
pub(crate) fn fix_float_bounds(k: crate::num::Num) -> (f64, f64) {
    let b = k.bits();
    if k.is_signed() {
        (-((1u64 << (b - 1)) as f64), ((1u64 << (b - 1)) - 1) as f64)
    } else if b == 64 {
        (0.0, 18446744073709551616.0)
    } else {
        (0.0, ((1u64 << b) - 1) as f64)
    }
}

/// Does `fix_of` convert from this representation to a kind? (A
/// number to any kind.)
pub(crate) fn fix_native(from: Repr, _k: crate::num::Num) -> bool {
    matches!(from, Repr::Int | Repr::Float | Repr::Fix(_) | Repr::Bool)
}
