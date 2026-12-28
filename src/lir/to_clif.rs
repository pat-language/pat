//! LIR → Cranelift IR, into a JIT or an object module. The LIR is
//! Cranelift's level: an instruction is one builder call (a lane shift
//! is a 128-bit shift; a prefetch is dropped, Cranelift has none). A
//! vector is held as pieces (`Pieces`): 128-bit vectors, Cranelift's
//! width — a wider one as several, an instruction on it one per piece —
//! or, narrower than 128 bits, one scalar per lane.

use super::*;
use cranelift_codegen::ir::{self, types, AbiParam, BlockArg, InstBuilder, MemFlagsData, StackSlotData, StackSlotKind};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Module as ClifModule};
use std::collections::HashMap;

/// A Cranelift type.
pub fn clif_ty(t: Ty) -> ir::Type {
    match t {
        Ty::I8 => types::I8,
        Ty::I16 => types::I16,
        Ty::I32 => types::I32,
        Ty::I64 => types::I64,
        Ty::F32 => types::F32,
        Ty::F64 => types::F64,
        Ty::Vec(l, n) => clif_ty(l.ty()).by(n as u32).filter(|t| t.bits() == 128).expect("a 128-bit vector (a signature's)"),
    }
}

/// How the translator holds a vector type: `count` pieces of type
/// `piece`, `lanes` lanes each — 128-bit vectors, or one scalar per lane
/// for a vector narrower than 128 bits.
#[derive(Clone, Copy)]
struct Pieces {
    piece: ir::Type,
    count: usize,
    lanes: u32,
}

impl Pieces {
    fn of(t: Ty) -> Option<Pieces> {
        let Ty::Vec(l, n) = t else { return None };
        let lane = clif_ty(l.ty());
        if t.bits() >= 128 {
            let lanes = 128 / lane.bits();
            Some(Pieces { piece: lane.by(lanes).expect("a 128-bit vector"), count: (t.bits() / 128) as usize, lanes })
        } else {
            Some(Pieces { piece: lane, count: n as usize, lanes: 1 })
        }
    }

    fn scalar(self) -> bool {
        !self.piece.is_vector()
    }

    fn bytes(self) -> i32 {
        self.piece.bytes() as i32
    }
}

/// A float comparison's condition.
fn float_cc(cc: FloatCC) -> ir::condcodes::FloatCC {
    use ir::condcodes::FloatCC as C;
    match cc {
        FloatCC::Eq => C::Equal,
        FloatCC::Ne => C::NotEqual,
        FloatCC::Uno => C::Unordered,
        FloatCC::Lt => C::LessThan,
        FloatCC::Le => C::LessThanOrEqual,
        FloatCC::Gt => C::GreaterThan,
        FloatCC::Ge => C::GreaterThanOrEqual,
    }
}

/// A scalar comparison's flag (an `I8`, 0 or 1) as a lane mask of the
/// integer type `t`: all ones where it holds.
fn mask_of_flag(b: &mut FunctionBuilder, t: ir::Type, c: ir::Value) -> ir::Value {
    let w = if t == types::I8 { c } else { b.ins().uextend(t, c) };
    b.ins().ineg(w)
}

/// An integer comparison's condition.
fn int_cc(cc: IntCC) -> ir::condcodes::IntCC {
    use ir::condcodes::IntCC as C;
    match cc {
        IntCC::Eq => C::Equal,
        IntCC::Ne => C::NotEqual,
        IntCC::Slt => C::SignedLessThan,
        IntCC::Sle => C::SignedLessThanOrEqual,
        IntCC::Sgt => C::SignedGreaterThan,
        IntCC::Sge => C::SignedGreaterThanOrEqual,
        IntCC::Ult => C::UnsignedLessThan,
        IntCC::Ule => C::UnsignedLessThanOrEqual,
        IntCC::Ugt => C::UnsignedGreaterThan,
        IntCC::Uge => C::UnsignedGreaterThanOrEqual,
    }
}

/// `x op y` on two integer scalars of one type.
fn scalar_int(b: &mut FunctionBuilder, op: IntOp, x: ir::Value, y: ir::Value) -> ir::Value {
    use ir::condcodes::IntCC as C;
    let t = b.func.dfg.value_type(x);
    let i = b.ins();
    match op {
        IntOp::Add => i.iadd(x, y),
        IntOp::Sub => i.isub(x, y),
        IntOp::Mul => i.imul(x, y),
        IntOp::SDiv => i.sdiv(x, y),
        IntOp::UDiv => i.udiv(x, y),
        IntOp::SRem => i.srem(x, y),
        IntOp::URem => i.urem(x, y),
        IntOp::And => i.band(x, y),
        IntOp::Or => i.bor(x, y),
        IntOp::Xor => i.bxor(x, y),
        IntOp::Shl => i.ishl(x, y),
        IntOp::SShr => i.sshr(x, y),
        IntOp::UShr => i.ushr(x, y),
        IntOp::Rotl => i.rotl(x, y),
        IntOp::Rotr => i.rotr(x, y),
        IntOp::UMulHi => i.umulhi(x, y),
        IntOp::SMulHi => i.smulhi(x, y),
        IntOp::SMin | IntOp::SMax | IntOp::UMin | IntOp::UMax => {
            let cc = match op {
                IntOp::SMin => C::SignedLessThan,
                IntOp::SMax => C::SignedGreaterThan,
                IntOp::UMin => C::UnsignedLessThan,
                _ => C::UnsignedGreaterThan,
            };
            let c = i.icmp(cc, x, y);
            b.ins().select(c, x, y)
        }
        // saturating: the wrapped result, or the bound it passed
        IntOp::UAddSat => {
            let r = i.iadd(x, y);
            let over = b.ins().icmp(C::UnsignedLessThan, r, x);
            let top = b.ins().iconst(t, -1);
            b.ins().select(over, top, r)
        }
        IntOp::USubSat => {
            let r = i.isub(x, y);
            let under = b.ins().icmp(C::UnsignedLessThan, x, y);
            let zero = b.ins().iconst(t, 0);
            b.ins().select(under, zero, r)
        }
        IntOp::SAddSat | IntOp::SSubSat => {
            let add = op == IntOp::SAddSat;
            let r = if add { i.iadd(x, y) } else { i.isub(x, y) };
            // overflow: the result's sign differs from x's, and y's sign
            // is x's for a sum (differs for a difference)
            let xr = b.ins().bxor(x, r);
            let yr = if add { b.ins().bxor(y, r) } else { b.ins().bxor(x, y) };
            let both = b.ins().band(xr, yr);
            let zero = b.ins().iconst(t, 0);
            let over = b.ins().icmp(C::SignedLessThan, both, zero);
            let neg = b.ins().icmp(C::SignedLessThan, x, zero);
            let bits = t.bits();
            let min = b.ins().iconst(t, if bits == 64 { i64::MIN } else { 1i64 << (bits - 1) });
            let max = b.ins().iconst(t, if bits == 64 { i64::MAX } else { (1i64 << (bits - 1)) - 1 });
            let bound = b.ins().select(neg, min, max);
            b.ins().select(over, bound, r)
        }
    }
}

fn abi(t: Ty, e: Ext) -> AbiParam {
    let p = AbiParam::new(clif_ty(t));
    match e {
        Ext::None | Ext::Ptr => p,
        Ext::Zero => p.uext(),
        Ext::Sign => p.sext(),
    }
}

/// A Cranelift signature.
pub fn clif_sig<M: ClifModule>(m: &M, sig: &Sig) -> ir::Signature {
    let mut s = m.make_signature();
    for (t, e) in &sig.params {
        s.params.push(abi(*t, *e));
    }
    if let Some((t, e)) = sig.ret {
        s.returns.push(abi(t, e));
    }
    s
}

/// The ids of a translated module's functions and data, by symbol.
pub struct Ids {
    pub funcs: HashMap<String, FuncId>,
    pub data: HashMap<String, DataId>,
}

/// Declare and define the module's functions and data in `cm`.
pub fn translate<M: ClifModule>(cm: &mut M, m: &Module) -> Result<Ids, String> {
    let mut ids = Ids { funcs: HashMap::new(), data: HashMap::new() };
    for d in &m.data {
        let link = if d.export { cranelift_module::Linkage::Export } else { cranelift_module::Linkage::Local };
        let id = cm.declare_data(&d.name, link, d.writable, false).map_err(|e| e.to_string())?;
        ids.data.insert(d.name.clone(), id);
    }
    for d in &m.data {
        let mut desc = DataDescription::new();
        match &d.init {
            Init::Bytes(b) => desc.define(b.clone().into_boxed_slice()),
            Init::Zeros(n) => desc.define_zeroinit(*n as usize),
            Init::Address(n) => {
                desc.define(Box::new([0; 8]));
                let of = *ids.data.get(n).ok_or_else(|| format!("{}: no data {}", d.name, n))?;
                let of = cm.declare_data_in_data(of, &mut desc);
                desc.write_data_addr(0, of, 0);
            }
        }
        desc.set_align(d.align as u64);
        cm.define_data(ids.data[&d.name], &desc).map_err(|e| e.to_string())?;
    }
    for (name, sig) in &m.externs {
        if m.funcs.iter().any(|f| &f.name == name) {
            continue;
        }
        let s = clif_sig(cm, sig);
        let id = cm.declare_function(name, cranelift_module::Linkage::Import, &s).map_err(|e| e.to_string())?;
        ids.funcs.insert(name.clone(), id);
    }
    for f in &m.funcs {
        let s = clif_sig(cm, &f.sig);
        let link = if f.linkage == Linkage::Export { cranelift_module::Linkage::Export } else { cranelift_module::Linkage::Local };
        let id = cm.declare_function(&f.name, link, &s).map_err(|e| e.to_string())?;
        ids.funcs.insert(f.name.clone(), id);
    }
    let t0 = std::time::Instant::now();
    let mut fctx = FunctionBuilderContext::new();
    let mut built = Vec::new();
    for f in &m.funcs {
        let mut ctx = cm.make_context();
        ctx.func.signature = clif_sig(cm, &f.sig);
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
            let x64 = matches!(cm.isa().triple().architecture, target_lexicon::Architecture::X86_64);
            FnClif { cm: &mut *cm, m, f, ids: &ids, vals: HashMap::new(), parts: HashMap::new(), fn_refs: HashMap::new(), splat_src: HashMap::new(), x64 }.emit(&mut b)?;
            b.seal_all_blocks();
            b.finalize(cm.isa().frontend_config());
        }
        built.push((ids.funcs[&f.name], ctx));
    }
    // Cranelift inlines nothing by itself: the candidates' bodies are
    // inlined into their callers
    let bodies: HashMap<u32, ir::Function> = m.funcs.iter().zip(&built).filter(|(f, _)| f.inline).map(|(_, (id, ctx))| (id.as_u32(), ctx.func.clone())).collect();
    crate::phase_time(&format!("clif: IR ({} functions)", m.funcs.len()), t0);
    let workers = compile_workers(m.funcs.len());
    // a symbol defined twice is reported by `define_function` before it
    // compiles: the serial path keeps that order
    let distinct = built.iter().map(|(id, _)| *id).collect::<std::collections::HashSet<_>>().len() == built.len();
    if workers > 1 && distinct {
        let t0 = std::time::Instant::now();
        let code = compile_parallel(cm.isa(), m, built, &bodies, workers);
        crate::phase_time(&format!("clif: inline and compile ({} threads)", workers), t0);
        let t0 = std::time::Instant::now();
        // the module takes the code in the functions' order (the first
        // failure in that order is the error)
        for (f, c) in m.funcs.iter().zip(code) {
            let c = c?;
            cm.define_function_bytes(ids.funcs[&f.name], c.align, &c.bytes, &c.relocs).map_err(|e| format!("{}: {:?}", f.name, e))?;
        }
        crate::phase_time("clif: define", t0);
        return Ok(ids);
    }
    let (mut t_inline, mut t_compile) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    for (f, (id, mut ctx)) in m.funcs.iter().zip(built) {
        let t0 = std::time::Instant::now();
        if !bodies.is_empty() {
            ctx.inline(Inliner { bodies: &bodies, budget: 256 }).map_err(|e| format!("{}: inlining: {:?}", f.name, e))?;
        }
        let t1 = std::time::Instant::now();
        cm.define_function(id, &mut ctx).map_err(|e| format!("{}: {:?}", f.name, e))?;
        t_inline += t1 - t0;
        t_compile += t1.elapsed();
    }
    if crate::timing() {
        eprintln!("[time] clif: inline {:?} compile {:?}", t_inline, t_compile);
    }
    Ok(ids)
}

/// The functions per compiling thread, at least: below that a thread
/// costs more to start than it saves (hello.pat's 13 functions compile
/// in about 1.4 ms on one).
const FUNCS_PER_WORKER: usize = 16;

/// Set once a caller needs this process to stay on one thread
/// (`compile_on_this_thread`).
static ONE_THREAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on every module is compiled on the calling thread. `pat
/// test` asks for it: it compiles a file's tests once, then runs each
/// in a child it forks, and a child of a process that has had a second
/// thread dies at its first use of an Objective-C class on macOS (Metal
/// behind std.gpu, Accelerate: "may have been in progress in another
/// thread when fork() was called").
pub fn compile_on_this_thread() {
    ONE_THREAD.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// How many threads compile a module's `n` functions: the cores, one
/// per FUNCS_PER_WORKER functions at most (1: the serial path).
fn compile_workers(n: usize) -> usize {
    if ONE_THREAD.load(std::sync::atomic::Ordering::Relaxed) {
        return 1;
    }
    let cores = std::thread::available_parallelism().map(|c| c.get()).unwrap_or(1);
    cores.min(n / FUNCS_PER_WORKER).max(1)
}

/// A function's machine code, as `define_function` would place it: its
/// bytes, their alignment (the code buffer's; the module adds its ISA's
/// minimum, as `define_function` does) and relocations.
struct Code {
    align: u64,
    bytes: Vec<u8>,
    relocs: Vec<cranelift_module::ModuleReloc>,
}

/// One function inlined and compiled: what `define_function` does before
/// it hands the code to the module (cranelift-jit and cranelift-object
/// 0.137: `ctx.compile` with a default control plane, the relocations
/// from the code buffer's). Neither module records anything else here:
/// the object module's unwind tables are off (`ObjectBuilder`'s
/// `unwind_info`, never set), and the JIT's exception tables and code
/// ranges exist only under its `wasmtime-unwinder` feature (not enabled).
fn compile_one(isa: &dyn cranelift_codegen::isa::TargetIsa, f: &Func, id: FuncId, ctx: &mut cranelift_codegen::Context, bodies: &HashMap<u32, ir::Function>) -> Result<Code, String> {
    if !bodies.is_empty() {
        ctx.inline(Inliner { bodies, budget: 256 }).map_err(|e| format!("{}: inlining: {:?}", f.name, e))?;
    }
    let res = ctx.compile(isa, &mut Default::default()).map_err(|e| format!("{}: {:?}", f.name, cranelift_module::ModuleError::from(e)))?;
    let align = res.buffer.min_alignment as u64;
    let compiled = ctx.compiled_code().expect("compiled");
    let relocs = compiled.buffer.relocs().iter().map(|r| cranelift_module::ModuleReloc::from_mach_reloc(r, &ctx.func, id)).collect();
    Ok(Code { align, bytes: compiled.code_buffer().to_vec(), relocs })
}

/// The functions inlined and compiled on `workers` threads (this one
/// among them), each taking the next function not taken: the code in
/// the functions' order.
fn compile_parallel(isa: &dyn cranelift_codegen::isa::TargetIsa, m: &Module, built: Vec<(FuncId, cranelift_codegen::Context)>, bodies: &HashMap<u32, ir::Function>, workers: usize) -> Vec<Result<Code, String>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let n = built.len();
    let todo: Vec<Mutex<Option<(FuncId, cranelift_codegen::Context)>>> = built.into_iter().map(|b| Mutex::new(Some(b))).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return done;
            }
            let (id, mut ctx) = todo[i].lock().expect("a compile slot").take().expect("taken once");
            done.push((i, compile_one(isa, &m.funcs[i], id, &mut ctx, bodies)));
        }
    };
    let mut out: Vec<Option<Result<Code, String>>> = (0..n).map(|_| None).collect();
    std::thread::scope(|s| {
        let handles: Vec<_> = (1..workers).map(|_| s.spawn(work)).collect();
        for (i, c) in work() {
            out[i] = Some(c);
        }
        for h in handles {
            // a worker's panic is the compiler's: carried on here
            let done = h.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            for (i, c) in done {
                out[i] = Some(c);
            }
        }
    });
    out.into_iter().map(|c| c.expect("every function compiled")).collect()
}

/// Inlines the candidates' bodies: small ones, a budget per caller.
struct Inliner<'a> {
    bodies: &'a HashMap<u32, ir::Function>,
    budget: usize,
}

impl cranelift_codegen::inline::Inline for Inliner<'_> {
    fn inline(&mut self, caller: &ir::Function, _call: ir::Inst, _opcode: ir::Opcode, callee: ir::FuncRef, _args: &[ir::Value]) -> cranelift_codegen::inline::InlineCommand<'_> {
        use cranelift_codegen::inline::InlineCommand;
        let ir::ExternalName::User(r) = &caller.dfg.ext_funcs[callee].name else { return InlineCommand::KeepCall };
        let name = &caller.params.user_named_funcs()[*r];
        let Some(body) = self.bodies.get(&name.index) else { return InlineCommand::KeepCall };
        if self.budget == 0 || body.dfg.num_insts() > 400 {
            return InlineCommand::KeepCall;
        }
        // a body naming a data symbol stays out of line: Cranelift
        // 0.137's inliner copies a symbol's name without translating it
        // to the caller's names (it would name another)
        if body.global_values.values().any(|gv| matches!(gv, ir::GlobalValueData::Symbol { .. })) {
            return InlineCommand::KeepCall;
        }
        self.budget -= 1;
        InlineCommand::Inline { callee: std::borrow::Cow::Borrowed(body), visit_callee: true }
    }
}

struct FnClif<'a, M: ClifModule> {
    cm: &'a mut M,
    m: &'a Module,
    f: &'a Func,
    ids: &'a Ids,
    vals: HashMap<Value, ir::Value>,
    /// each vector value's pieces
    parts: HashMap<Value, Vec<ir::Value>>,
    fn_refs: HashMap<String, ir::FuncRef>,
    /// each splat's scalar: a vector shift by a splat shifts by the
    /// scalar (Cranelift's vector shifts take one count)
    splat_src: HashMap<Value, ir::Value>,
    /// the target is x86-64, whose SSE lacks some lane operations
    x64: bool,
}

impl<M: ClifModule> FnClif<'_, M> {
    fn v(&self, v: Value) -> ir::Value {
        self.vals[&v]
    }

    /// A vector value's pieces.
    fn p(&self, v: Value) -> Vec<ir::Value> {
        self.parts[&v].clone()
    }

    /// A value as one Cranelift value: a scalar, or a vector of one
    /// 128-bit piece (a signature's).
    fn one(&self, v: Value) -> Result<ir::Value, String> {
        match self.parts.get(&v) {
            Some(ps) if self.f.ty(v).bits() == 128 => Ok(ps[0]),
            Some(_) => Err(format!("{}: a vector of {} bits passed to or from a function", self.f.name, self.f.ty(v).bits())),
            None => Ok(self.v(v)),
        }
    }

    /// Branch arguments: each vector's pieces in order.
    fn args(&self, vs: &[Value]) -> Vec<BlockArg> {
        vs.iter().flat_map(|v| match self.parts.get(v) {
            Some(ps) => ps.iter().map(|p| BlockArg::Value(*p)).collect::<Vec<_>>(),
            None => vec![BlockArg::Value(self.v(*v))],
        }).collect()
    }

    fn fn_ref(&mut self, b: &mut FunctionBuilder, name: &str) -> Result<ir::FuncRef, String> {
        if let Some(r) = self.fn_refs.get(name) {
            return Ok(*r);
        }
        let id = *self.ids.funcs.get(name).ok_or_else(|| format!("{}: calls undeclared {}", self.f.name, name))?;
        let r = self.cm.declare_func_in_func(id, b.func);
        self.fn_refs.insert(name.to_string(), r);
        Ok(r)
    }

    /// `x op y` on a 128-bit vector type: one instruction where the
    /// target has it, else lane by lane. A shift by a splat shifts by its
    /// scalar; a shift by a vector, an integer division (no vector
    /// division in Cranelift), x86-64's byte product and its saturating
    /// 32- and 64-bit lanes go lane by lane.
    fn vec_int(&mut self, b: &mut FunctionBuilder, op: IntOp, t: ir::Type, x: ir::Value, y: ir::Value, amount: Option<ir::Value>) -> ir::Value {
        let lane_bits = t.lane_bits();
        let per_lane = match op {
            IntOp::Shl | IntOp::SShr | IntOp::UShr => amount.is_none(),
            IntOp::SDiv | IntOp::UDiv | IntOp::SRem | IntOp::URem => true,
            // no vector rotation in Cranelift
            IntOp::Rotl | IntOp::Rotr | IntOp::UMulHi | IntOp::SMulHi => true,
            IntOp::Mul => self.x64 && lane_bits == 8,
            IntOp::UAddSat | IntOp::USubSat | IntOp::SAddSat | IntOp::SSubSat => self.x64 && lane_bits >= 32,
            _ => false,
        };
        if per_lane {
            let mut out = None;
            for i in 0..t.lane_count() as u8 {
                let (xi, yi) = (b.ins().extractlane(x, i), b.ins().extractlane(y, i));
                let r = scalar_int(b, op, xi, yi);
                out = Some(match out {
                    None => b.ins().splat(t, r),
                    Some(v) => b.ins().insertlane(v, r, i),
                });
            }
            return out.expect("a vector has lanes");
        }
        let i = b.ins();
        match op {
            IntOp::Shl => i.ishl(x, amount.unwrap()),
            IntOp::SShr => i.sshr(x, amount.unwrap()),
            IntOp::UShr => i.ushr(x, amount.unwrap()),
            IntOp::Add => i.iadd(x, y),
            IntOp::Sub => i.isub(x, y),
            IntOp::Mul => i.imul(x, y),
            IntOp::And => i.band(x, y),
            IntOp::Or => i.bor(x, y),
            IntOp::Xor => i.bxor(x, y),
            IntOp::SMin => i.smin(x, y),
            IntOp::SMax => i.smax(x, y),
            IntOp::UMin => i.umin(x, y),
            IntOp::UMax => i.umax(x, y),
            IntOp::UAddSat => i.uadd_sat(x, y),
            IntOp::USubSat => i.usub_sat(x, y),
            IntOp::SAddSat => i.sadd_sat(x, y),
            IntOp::SSubSat => i.ssub_sat(x, y),
            IntOp::SDiv | IntOp::UDiv | IntOp::SRem | IntOp::URem | IntOp::Rotl | IntOp::Rotr | IntOp::UMulHi | IntOp::SMulHi => unreachable!("lane by lane"),
        }
    }

    /// An instruction with a vector among its results or operands, piece
    /// by piece (false: none, the scalar translation's).
    fn vec_inst(&mut self, b: &mut FunctionBuilder, d: &InstData, vars: &[Vec<Variable>]) -> Result<bool, String> {
        let f = self.f;
        let pieces = |v: &Value| Pieces::of(f.ty(*v));
        let res = d.results.first().and_then(pieces);
        let le = MemFlagsData::new().with_endianness(ir::Endianness::Little);
        let out: Vec<ir::Value> = match (&d.inst, res) {
            (Inst::Int(op, x, y), Some(pc)) => {
                let amount = self.splat_src.get(y).copied();
                let (xs, ys) = (self.p(*x), self.p(*y));
                let mut out = Vec::with_capacity(pc.count);
                for k in 0..pc.count {
                    out.push(if pc.scalar() { scalar_int(b, *op, xs[k], ys[k]) } else { self.vec_int(b, *op, pc.piece, xs[k], ys[k], amount) });
                }
                out
            }
            (Inst::Float(op, x, y), Some(_)) => {
                let (xs, ys) = (self.p(*x), self.p(*y));
                xs.iter()
                    .zip(&ys)
                    .map(|(x, y)| {
                        let i = b.ins();
                        match op {
                            FloatOp::Add => i.fadd(*x, *y),
                            FloatOp::Sub => i.fsub(*x, *y),
                            FloatOp::Mul => i.fmul(*x, *y),
                            FloatOp::Div => i.fdiv(*x, *y),
                        }
                    })
                    .collect()
            }
            // no vector byte swap in Cranelift: lane by lane
            (Inst::Un(UnOp::Bswap, x), Some(pc)) => {
                let mut out = Vec::with_capacity(pc.count);
                for x in self.p(*x) {
                    if pc.scalar() {
                        out.push(b.ins().bswap(x));
                        continue;
                    }
                    let mut v = x;
                    for i in 0..pc.piece.lane_count() as u8 {
                        let lane = b.ins().extractlane(x, i);
                        let lane = b.ins().bswap(lane);
                        v = b.ins().insertlane(v, lane, i);
                    }
                    out.push(v);
                }
                out
            }
            (Inst::Un(op, x), Some(_)) => self
                .p(*x)
                .into_iter()
                .map(|x| {
                    let i = b.ins();
                    match op {
                        UnOp::Neg => i.ineg(x),
                        UnOp::Not => i.bnot(x),
                        UnOp::FNeg => i.fneg(x),
                        UnOp::FAbs => i.fabs(x),
                        UnOp::Sqrt => i.sqrt(x),
                        UnOp::Floor => i.floor(x),
                        UnOp::Ceil => i.ceil(x),
                        UnOp::Trunc => i.trunc(x),
                        UnOp::Popcnt => i.popcnt(x),
                        UnOp::Ctz => i.ctz(x),
                        UnOp::Clz => i.clz(x),
                        UnOp::Bswap => i.bswap(x),
                    }
                })
                .collect(),
            (Inst::Select(c, x, y), Some(_)) => {
                let c = self.v(*c);
                let (xs, ys) = (self.p(*x), self.p(*y));
                xs.iter().zip(&ys).map(|(x, y)| b.ins().select(c, *x, *y)).collect()
            }
            (Inst::Conv(Conv::Bitcast, x), Some(pc)) if pieces(x).is_some_and(|p| p.count == pc.count) => self.p(*x).into_iter().map(|x| b.ins().bitcast(pc.piece, le, x)).collect(),
            (Inst::Conv(..), Some(_)) => return Err(format!("{}: a vector conversion other than a bitcast", f.name)),
            (Inst::Load { addr, offset, .. }, Some(pc)) => {
                let a = self.v(*addr);
                (0..pc.count).map(|k| b.ins().load(pc.piece, MemFlagsData::new(), a, *offset + k as i32 * pc.bytes())).collect()
            }
            (Inst::Store { value, addr, offset, .. }, _) if f.ty(*value).is_vec() => {
                let pc = pieces(value).unwrap();
                let a = self.v(*addr);
                for (k, x) in self.p(*value).into_iter().enumerate() {
                    b.ins().store(MemFlagsData::new(), x, a, *offset + k as i32 * pc.bytes());
                }
                return Ok(true);
            }
            (Inst::UseVar(var), Some(_)) => vars[var.0 as usize].iter().map(|v| b.use_var(*v)).collect(),
            (Inst::DefVar(var, x), _) if f.ty(*x).is_vec() => {
                for (v, x) in vars[var.0 as usize].iter().zip(self.p(*x)) {
                    b.def_var(*v, x);
                }
                return Ok(true);
            }
            (Inst::Splat(x), Some(pc)) => {
                let x = self.v(*x);
                self.splat_src.insert(d.results[0], x);
                let v = if pc.scalar() { x } else { b.ins().splat(pc.piece, x) };
                vec![v; pc.count]
            }
            (Inst::ExtractLane(x, i), _) => {
                let pc = pieces(x).ok_or("a lane of a scalar")?;
                let (k, j) = ((*i as u32 / pc.lanes) as usize, (*i as u32 % pc.lanes) as u8);
                let xs = self.p(*x);
                let r = if pc.scalar() { xs[k] } else { b.ins().extractlane(xs[k], j) };
                self.vals.insert(d.results[0], r);
                return Ok(true);
            }
            (Inst::Reduce(op, x), _) => {
                // no reduction in Cranelift: a float sum the lanes in order
                // (the lane-by-lane sum exactly); another reduction the
                // pieces combined lane by lane, then one piece's lanes
                let pc = pieces(x).ok_or("a reduction of a scalar")?;
                let xs = self.p(*x);
                let lanes = |b: &mut FunctionBuilder, v: ir::Value| -> Vec<ir::Value> {
                    if pc.scalar() {
                        vec![v]
                    } else {
                        (0..pc.lanes).map(|j| b.ins().extractlane(v, j as u8)).collect()
                    }
                };
                let r = if *op == ReduceOp::FAdd {
                    let mut acc: Option<ir::Value> = None;
                    for v in xs {
                        for l in lanes(b, v) {
                            acc = Some(match acc {
                                None => l,
                                Some(a) => b.ins().fadd(a, l),
                            });
                        }
                    }
                    acc.expect("a vector has lanes")
                } else {
                    let iop = match op {
                        ReduceOp::Add => IntOp::Add,
                        ReduceOp::SMin => IntOp::SMin,
                        ReduceOp::SMax => IntOp::SMax,
                        ReduceOp::UMin => IntOp::UMin,
                        _ => IntOp::UMax,
                    };
                    let mut acc = xs[0];
                    for &v in &xs[1..] {
                        acc = if pc.scalar() { scalar_int(b, iop, acc, v) } else { self.vec_int(b, iop, pc.piece, acc, v, None) };
                    }
                    let ls = lanes(b, acc);
                    let mut r = ls[0];
                    for &l in &ls[1..] {
                        r = scalar_int(b, iop, r, l);
                    }
                    r
                };
                self.vals.insert(d.results[0], r);
                return Ok(true);
            }
            (Inst::ExtractLaneDyn(x, i), _) => {
                // no dynamic lane in Cranelift: the vector in a slot, the
                // lane loaded at its offset
                let pc = pieces(x).ok_or("a lane of a scalar")?;
                let Ty::Vec(l, _) = f.ty(*x) else { unreachable!() };
                let slot = b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (pc.bytes() * pc.count as i32) as u32, 4));
                let at = b.ins().stack_addr(types::I64, slot, 0);
                for (k, v) in self.p(*x).into_iter().enumerate() {
                    b.ins().store(MemFlagsData::new(), v, at, k as i32 * pc.bytes());
                }
                let size = b.ins().iconst(types::I64, (l.ty().bits() / 8) as i64);
                let off = b.ins().imul(self.v(*i), size);
                let at = b.ins().iadd(at, off);
                let r = b.ins().load(clif_ty(l.ty()), MemFlagsData::new(), at, 0);
                self.vals.insert(d.results[0], r);
                return Ok(true);
            }
            (Inst::InsertLane(x, i, y), Some(pc)) => {
                let (k, j) = ((*i as u32 / pc.lanes) as usize, (*i as u32 % pc.lanes) as u8);
                let mut xs = self.p(*x);
                let y = self.v(*y);
                xs[k] = if pc.scalar() { y } else { b.ins().insertlane(xs[k], y, j) };
                xs
            }
            (Inst::ShiftLanes(x, k), Some(pc)) => {
                let Ty::Vec(l, n) = f.ty(*x) else { unreachable!() };
                let xs = self.p(*x);
                let k = *k as i32;
                let zero = match l.ty() {
                    Ty::F32 => b.ins().f32const(0.0),
                    Ty::F64 => b.ins().f64const(0.0),
                    t => b.ins().iconst(clif_ty(t), 0),
                };
                if pc.scalar() {
                    (0..n as i32).map(|j| if (0..n as i32).contains(&(j - k)) { xs[(j - k) as usize] } else { zero }).collect()
                } else {
                    // each piece's 128 bits: the source piece's shifted k
                    // lanes' bits up (little-endian: the higher lanes are
                    // the higher bits) or down, with the bits that cross in
                    // from its neighbour; zeros in (no shuffle: x86-64's
                    // baseline has none)
                    let c = pc.count as i32;
                    let wide: Vec<ir::Value> = xs.iter().map(|v| b.ins().bitcast(types::I128, le, *v)).collect();
                    let (q, r) = (k.abs() / pc.lanes as i32, (k.abs() % pc.lanes as i32) * l.ty().bits() as i32);
                    let src = |i: i32| (0..c).contains(&i).then(|| wide[i as usize]);
                    let mut out = Vec::with_capacity(pc.count);
                    for j in 0..c {
                        let (main, carry) = if k >= 0 { (src(j - q), src(j - q - 1)) } else { (src(j + q), src(j + q + 1)) };
                        let mut acc = main.map(|v| {
                            if r == 0 {
                                v
                            } else {
                                let by = b.ins().iconst(types::I64, r as i64);
                                if k >= 0 { b.ins().ishl(v, by) } else { b.ins().ushr(v, by) }
                            }
                        });
                        if let (true, Some(v)) = (r != 0, carry) {
                            let by = b.ins().iconst(types::I64, (128 - r) as i64);
                            let part = if k >= 0 { b.ins().ushr(v, by) } else { b.ins().ishl(v, by) };
                            acc = Some(match acc {
                                Some(a) => b.ins().bor(a, part),
                                None => part,
                            });
                        }
                        out.push(match acc {
                            Some(a) => b.ins().bitcast(pc.piece, le, a),
                            None => b.ins().splat(pc.piece, zero),
                        });
                    }
                    out
                }
            }
            (Inst::VecAllEq(x, y), _) => {
                let pc = pieces(x).ok_or("a lane compare of a scalar")?;
                let float = pc.piece.lane_type().is_float();
                let (xs, ys) = (self.p(*x), self.p(*y));
                let mut all: Option<ir::Value> = None;
                for (x, y) in xs.into_iter().zip(ys) {
                    let m = if float { b.ins().fcmp(ir::condcodes::FloatCC::Equal, x, y) } else { b.ins().icmp(ir::condcodes::IntCC::Equal, x, y) };
                    let e = if pc.scalar() { m } else { b.ins().vall_true(m) };
                    all = Some(match all {
                        None => e,
                        Some(a) => b.ins().band(a, e),
                    });
                }
                self.vals.insert(d.results[0], all.expect("a vector has lanes"));
                return Ok(true);
            }
            (Inst::FcmpMask(cc, x, y), Some(pc)) => {
                let (xs, ys) = (self.p(*x), self.p(*y));
                xs.into_iter()
                    .zip(ys)
                    .map(|(x, y)| {
                        let m = b.ins().fcmp(float_cc(*cc), x, y);
                        if pc.scalar() { mask_of_flag(b, pc.piece, m) } else { m }
                    })
                    .collect()
            }
            (Inst::IcmpMask(cc, x, y), Some(pc)) => {
                let (xs, ys) = (self.p(*x), self.p(*y));
                xs.into_iter()
                    .zip(ys)
                    .map(|(x, y)| {
                        let m = b.ins().icmp(int_cc(*cc), x, y);
                        if pc.scalar() { mask_of_flag(b, pc.piece, m) } else { m }
                    })
                    .collect()
            }
            (Inst::Bitselect(m, x, y), Some(pc)) => {
                let mt = pieces(m).expect("a vector mask").piece;
                let (ms, xs, ys) = (self.p(*m), self.p(*x), self.p(*y));
                let mut out = Vec::with_capacity(pc.count);
                for k in 0..pc.count {
                    let (xi, yi) = if pc.piece == mt { (xs[k], ys[k]) } else { (b.ins().bitcast(mt, le, xs[k]), b.ins().bitcast(mt, le, ys[k])) };
                    let s = if pc.scalar() {
                        // (x & m) | (y & ~m)
                        let a = b.ins().band(xi, ms[k]);
                        let c = b.ins().band_not(yi, ms[k]);
                        b.ins().bor(a, c)
                    } else {
                        b.ins().bitselect(ms[k], xi, yi)
                    };
                    out.push(if pc.piece == mt { s } else { b.ins().bitcast(pc.piece, le, s) });
                }
                out
            }
            _ => return Ok(false),
        };
        self.parts.insert(d.results[0], out);
        Ok(true)
    }

    fn emit(mut self, b: &mut FunctionBuilder) -> Result<(), String> {
        let f = self.f;
        let blocks: Vec<ir::Block> = f.blocks.iter().map(|_| b.create_block()).collect();
        b.append_block_params_for_function_params(blocks[0]);
        for (i, bd) in f.blocks.iter().enumerate() {
            if i == 0 {
                let ps = b.block_params(blocks[0]).to_vec();
                for (v, p) in bd.params.iter().zip(ps) {
                    if f.ty(*v).is_vec() {
                        self.parts.insert(*v, vec![p]);
                    } else {
                        self.vals.insert(*v, p);
                    }
                }
            } else {
                for v in &bd.params {
                    match Pieces::of(f.ty(*v)) {
                        Some(pc) => {
                            let ps = (0..pc.count).map(|_| b.append_block_param(blocks[i], pc.piece)).collect();
                            self.parts.insert(*v, ps);
                        }
                        None => {
                            let p = b.append_block_param(blocks[i], clif_ty(f.ty(*v)));
                            self.vals.insert(*v, p);
                        }
                    }
                }
            }
        }
        let vars: Vec<Vec<Variable>> = f
            .var_types
            .iter()
            .map(|t| match Pieces::of(*t) {
                Some(pc) => (0..pc.count).map(|_| b.declare_var(pc.piece)).collect(),
                None => vec![b.declare_var(clif_ty(*t))],
            })
            .collect();
        let slots: Vec<ir::StackSlot> = f.slots.iter().map(|(size, align)| b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, *size, align.trailing_zeros() as u8))).collect();
        for (i, bd) in f.blocks.iter().enumerate() {
            b.switch_to_block(blocks[i]);
            for d in &bd.insts {
                self.inst(b, d, &vars, &slots)?;
            }
            match bd.term.as_ref().ok_or_else(|| format!("{}: block {} has no terminator", f.name, i))? {
                Term::Jump(t, args) => {
                    let a = self.args(args);
                    b.ins().jump(blocks[t.0 as usize], &a);
                }
                Term::Brif(c, t, ta, e, ea) => {
                    let (ta, ea) = (self.args(ta), self.args(ea));
                    b.ins().brif(self.v(*c), blocks[t.0 as usize], &ta, blocks[e.0 as usize], &ea);
                }
                Term::Return(Some(v)) => {
                    let r = self.one(*v)?;
                    b.ins().return_(&[r]);
                }
                Term::Return(None) => {
                    b.ins().return_(&[]);
                }
                Term::Trap => {
                    b.ins().trap(ir::TrapCode::unwrap_user(1));
                }
            }
        }
        Ok(())
    }

    fn inst(&mut self, b: &mut FunctionBuilder, d: &InstData, vars: &[Vec<Variable>], slots: &[ir::StackSlot]) -> Result<(), String> {
        let f = self.f;
        if self.vec_inst(b, d, vars)? {
            return Ok(());
        }
        let rt = |k: usize| clif_ty(f.ty(d.results[k]));
        let out: ir::Value = match &d.inst {
            Inst::Iconst(x) => {
                let t = rt(0);
                // the immediate's bits at the type's width
                let x = if t.bits() < 64 { x & ((1i64 << t.bits()) - 1) } else { *x };
                b.ins().iconst(t, x)
            }
            Inst::Fconst(x) => {
                if f.ty(d.results[0]) == Ty::F32 {
                    b.ins().f32const(*x as f32)
                } else {
                    b.ins().f64const(*x)
                }
            }
            Inst::Int(op, x, y) => {
                let (x, y) = (self.v(*x), self.v(*y));
                let i = b.ins();
                match op {
                    IntOp::Add => i.iadd(x, y),
                    IntOp::Sub => i.isub(x, y),
                    IntOp::Mul => i.imul(x, y),
                    IntOp::SDiv => i.sdiv(x, y),
                    IntOp::UDiv => i.udiv(x, y),
                    IntOp::SRem => i.srem(x, y),
                    IntOp::URem => i.urem(x, y),
                    IntOp::And => i.band(x, y),
                    IntOp::Or => i.bor(x, y),
                    IntOp::Xor => i.bxor(x, y),
                    IntOp::Shl => i.ishl(x, y),
                    IntOp::SShr => i.sshr(x, y),
                    IntOp::UShr => i.ushr(x, y),
                    IntOp::SMin => i.smin(x, y),
                    IntOp::SMax => i.smax(x, y),
                    IntOp::UMin => i.umin(x, y),
                    IntOp::UMax => i.umax(x, y),
                    IntOp::UAddSat => i.uadd_sat(x, y),
                    IntOp::USubSat => i.usub_sat(x, y),
                    IntOp::SAddSat => i.sadd_sat(x, y),
                    IntOp::SSubSat => i.ssub_sat(x, y),
                    IntOp::Rotl => i.rotl(x, y),
                    IntOp::Rotr => i.rotr(x, y),
                    IntOp::UMulHi => i.umulhi(x, y),
                    IntOp::SMulHi => i.smulhi(x, y),
                }
            }
            Inst::Float(op, x, y) => {
                let (x, y) = (self.v(*x), self.v(*y));
                let i = b.ins();
                match op {
                    FloatOp::Add => i.fadd(x, y),
                    FloatOp::Sub => i.fsub(x, y),
                    FloatOp::Mul => i.fmul(x, y),
                    FloatOp::Div => i.fdiv(x, y),
                }
            }
            Inst::Un(op, x) => {
                let x = self.v(*x);
                let i = b.ins();
                match op {
                    UnOp::Neg => i.ineg(x),
                    UnOp::Not => i.bnot(x),
                    UnOp::FNeg => i.fneg(x),
                    UnOp::FAbs => i.fabs(x),
                    UnOp::Sqrt => i.sqrt(x),
                    UnOp::Floor => i.floor(x),
                    UnOp::Ceil => i.ceil(x),
                    UnOp::Trunc => i.trunc(x),
                    UnOp::Popcnt => i.popcnt(x),
                    UnOp::Ctz => i.ctz(x),
                    UnOp::Clz => i.clz(x),
                        UnOp::Bswap => i.bswap(x),
                }
            }
            Inst::Icmp(cc, x, y) => b.ins().icmp(int_cc(*cc), self.v(*x), self.v(*y)),
            Inst::Fcmp(cc, x, y) => b.ins().fcmp(float_cc(*cc), self.v(*x), self.v(*y)),
            Inst::Select(c, x, y) => b.ins().select(self.v(*c), self.v(*x), self.v(*y)),
            Inst::Conv(op, x) => {
                let (t, x) = (rt(0), self.v(*x));
                let i = b.ins();
                match op {
                    Conv::Uextend => i.uextend(t, x),
                    Conv::Sextend => i.sextend(t, x),
                    Conv::Ireduce => i.ireduce(t, x),
                    Conv::Fpromote => i.fpromote(t, x),
                    Conv::Fdemote => i.fdemote(t, x),
                    Conv::SintToFloat => i.fcvt_from_sint(t, x),
                    Conv::UintToFloat => i.fcvt_from_uint(t, x),
                    Conv::FloatToSint => i.fcvt_to_sint(t, x),
                    Conv::FloatToUint => i.fcvt_to_uint(t, x),
                    Conv::Bitcast => i.bitcast(t, MemFlagsData::new(), x),
                }
            }
            // a volatile access between two sequence points, which are no
            // machine code: the alias analysis takes them for fences (it
            // forwards, merges and removes no access across one) and the
            // lowering folds no load into an instruction past one. A load
            // without `notrap` is made though its value is unused
            Inst::Load { addr, offset, region: crate::lir::VOLATILE } => {
                b.ins().sequence_point();
                let v = b.ins().load(rt(0), MemFlagsData::new(), self.v(*addr), *offset);
                b.ins().sequence_point();
                v
            }
            Inst::Store { value, addr, offset, region: crate::lir::VOLATILE } => {
                b.ins().sequence_point();
                b.ins().store(MemFlagsData::new(), self.v(*value), self.v(*addr), *offset);
                b.ins().sequence_point();
                return Ok(());
            }
            Inst::Load { addr, offset, .. } => b.ins().load(rt(0), MemFlagsData::new(), self.v(*addr), *offset),
            Inst::Store { value, addr, offset, .. } => {
                b.ins().store(MemFlagsData::new(), self.v(*value), self.v(*addr), *offset);
                return Ok(());
            }
            Inst::StackAddr(s, offset) => b.ins().stack_addr(types::I64, slots[s.0 as usize], *offset),
            Inst::UseVar(var) => b.use_var(vars[var.0 as usize][0]),
            Inst::DefVar(var, x) => {
                b.def_var(vars[var.0 as usize][0], self.v(*x));
                return Ok(());
            }
            Inst::Call(callee, args) => {
                let args: Vec<ir::Value> = args.iter().map(|a| self.one(*a)).collect::<Result<_, _>>()?;
                let call = match callee {
                    Callee::Direct(n) => {
                        let r = self.fn_ref(b, n)?;
                        b.ins().call(r, &args)
                    }
                    Callee::Indirect(addr, sig) => {
                        let s = clif_sig(&*self.cm, sig);
                        let sref = b.import_signature(s);
                        b.ins().call_indirect(sref, self.v(*addr), &args)
                    }
                };
                match d.results.first() {
                    Some(v) if f.ty(*v).is_vec() => {
                        let r = b.inst_results(call)[0];
                        self.parts.insert(*v, vec![r]);
                    }
                    Some(v) => {
                        let r = b.inst_results(call)[0];
                        self.vals.insert(*v, r);
                    }
                    None => {}
                }
                return Ok(());
            }
            Inst::Overflow(op, x, y) => {
                let (x, y) = (self.v(*x), self.v(*y));
                let i = b.ins();
                let (r, flag) = match op {
                    Ovf::SAdd => i.sadd_overflow(x, y),
                    Ovf::SSub => i.ssub_overflow(x, y),
                    Ovf::SMul => i.smul_overflow(x, y),
                    Ovf::UAdd => i.uadd_overflow(x, y),
                    Ovf::USub => i.usub_overflow(x, y),
                    Ovf::UMul => i.umul_overflow(x, y),
                };
                self.vals.insert(d.results[0], r);
                self.vals.insert(d.results[1], flag);
                return Ok(());
            }
            Inst::FuncAddr(n) => {
                let r = self.fn_ref(b, n)?;
                b.ins().func_addr(types::I64, r)
            }
            Inst::DataAddr(n) => {
                let id = *self.ids.data.get(n).ok_or_else(|| format!("{}: no data {}", f.name, n))?;
                let gv = self.cm.declare_data_in_func(id, b.func);
                b.ins().symbol_value(types::I64, gv)
            }
            Inst::Splat(..) | Inst::ExtractLane(..) | Inst::Reduce(..) | Inst::ExtractLaneDyn(..) | Inst::InsertLane(..) | Inst::ShiftLanes(..) | Inst::VecAllEq(..) | Inst::FcmpMask(..) | Inst::IcmpMask(..) | Inst::Bitselect(..) => {
                return Err(format!("{}: a vector instruction without a vector", f.name));
            }
            Inst::Prefetch(_) => return Ok(()),
        };
        self.vals.insert(d.results[0], out);
        Ok(())
    }
}
