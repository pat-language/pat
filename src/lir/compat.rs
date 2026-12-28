//! Cranelift's API, the part the lowering uses, over the LIR: the same
//! names and signatures (`builder.ins().iadd(a, b)`, `module.
//! declare_function`, `AbiParam::new(types::I64).uext()`), building a
//! `lir::Module`. The lowering written for Cranelift (src/codegen/
//! clif.rs) moves onto the LIR by its imports; the translators then
//! produce Cranelift IR or LLVM IR from what it built.

#![allow(non_upper_case_globals)]

use super as lir;
use super::{FuncBuilder, Ty};

pub type Value = lir::Value;
pub type Block = lir::Block;
pub type StackSlot = lir::Slot;
pub type Variable = lir::Var;
pub type Type = Ty;

/// Cranelift's type names.
pub mod types {
    use super::Ty;
    use crate::lir::Lane;
    pub const I8: Ty = Ty::I8;
    pub const I16: Ty = Ty::I16;
    pub const I32: Ty = Ty::I32;
    pub const I64: Ty = Ty::I64;
    pub const F32: Ty = Ty::F32;
    pub const F64: Ty = Ty::F64;
    pub const I8X16: Ty = Ty::Vec(Lane::I8, 16);
    pub const I16X8: Ty = Ty::Vec(Lane::I16, 8);
    pub const I32X4: Ty = Ty::Vec(Lane::I32, 4);
    pub const I64X2: Ty = Ty::Vec(Lane::I64, 2);
    pub const F32X4: Ty = Ty::Vec(Lane::F32, 4);
    pub const F64X2: Ty = Ty::Vec(Lane::F64, 2);
}

impl Ty {
    /// The vector of `n` lanes of this type (Cranelift's `by`).
    pub fn by(self, n: u32) -> Option<Ty> {
        let lane = match self {
            Ty::I8 => lir::Lane::I8,
            Ty::I16 => lir::Lane::I16,
            Ty::I32 => lir::Lane::I32,
            Ty::I64 => lir::Lane::I64,
            Ty::F32 => lir::Lane::F32,
            Ty::F64 => lir::Lane::F64,
            Ty::Vec(..) => return None,
        };
        (self.bits() * n == 128).then_some(Ty::Vec(lane, n as u8))
    }

    /// The lane type (a scalar's itself).
    pub fn lane_type(self) -> Ty {
        match self {
            Ty::Vec(l, _) => l.ty(),
            t => t,
        }
    }

    pub fn lane_count(self) -> u32 {
        match self {
            Ty::Vec(_, n) => n as u32,
            _ => 1,
        }
    }

    pub fn bytes(self) -> u32 {
        self.bits() / 8
    }

    /// The integer type of a width in bits.
    pub fn int(bits: u16) -> Option<Ty> {
        match bits {
            8 => Some(Ty::I8),
            16 => Some(Ty::I16),
            32 => Some(Ty::I32),
            64 => Some(Ty::I64),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntCC {
    Equal,
    NotEqual,
    SignedLessThan,
    SignedLessThanOrEqual,
    SignedGreaterThan,
    SignedGreaterThanOrEqual,
    UnsignedLessThan,
    UnsignedLessThanOrEqual,
    UnsignedGreaterThan,
    UnsignedGreaterThanOrEqual,
}

impl IntCC {
    fn lir(self) -> lir::IntCC {
        match self {
            IntCC::Equal => lir::IntCC::Eq,
            IntCC::NotEqual => lir::IntCC::Ne,
            IntCC::SignedLessThan => lir::IntCC::Slt,
            IntCC::SignedLessThanOrEqual => lir::IntCC::Sle,
            IntCC::SignedGreaterThan => lir::IntCC::Sgt,
            IntCC::SignedGreaterThanOrEqual => lir::IntCC::Sge,
            IntCC::UnsignedLessThan => lir::IntCC::Ult,
            IntCC::UnsignedLessThanOrEqual => lir::IntCC::Ule,
            IntCC::UnsignedGreaterThan => lir::IntCC::Ugt,
            IntCC::UnsignedGreaterThanOrEqual => lir::IntCC::Uge,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatCC {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
    Unordered,
}

impl FloatCC {
    fn lir(self) -> lir::FloatCC {
        match self {
            FloatCC::Equal => lir::FloatCC::Eq,
            FloatCC::NotEqual => lir::FloatCC::Ne,
            FloatCC::LessThan => lir::FloatCC::Lt,
            FloatCC::LessThanOrEqual => lir::FloatCC::Le,
            FloatCC::GreaterThan => lir::FloatCC::Gt,
            FloatCC::GreaterThanOrEqual => lir::FloatCC::Ge,
            FloatCC::Unordered => lir::FloatCC::Uno,
        }
    }
}

/// Memory flags: the memory class of an access (an alias hint; each
/// translator's default otherwise).
#[derive(Clone, Copy, Debug, Default)]
pub struct MemFlagsData {
    /// the memory class (lir::ALIAS_META, ALIAS_DATA; 0: any)
    pub region: u8,
}

impl MemFlagsData {
    pub fn new() -> Self {
        MemFlagsData { region: 0 }
    }
    pub fn trusted() -> Self {
        MemFlagsData { region: 0 }
    }
    /// An access of a memory class (an alias hint).
    pub fn with_region(self, region: u8) -> Self {
        MemFlagsData { region }
    }
    pub fn with_readonly(self) -> Self {
        self
    }
    pub fn with_notrap(self) -> Self {
        self
    }
    pub fn with_aligned(self) -> Self {
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub enum BlockArg {
    Value(Value),
}

#[derive(Clone, Copy, Debug)]
pub enum StackSlotKind {
    ExplicitSlot,
}

/// A slot's size and its alignment as a power of two.
#[derive(Clone, Copy, Debug)]
pub struct StackSlotData {
    size: u32,
    align_shift: u8,
}

impl StackSlotData {
    pub fn new(_kind: StackSlotKind, size: u32, align_shift: u8) -> Self {
        StackSlotData { size, align_shift }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiParam {
    pub value_type: Ty,
    ext: lir::Ext,
}

impl AbiParam {
    pub fn new(t: Ty) -> Self {
        AbiParam { value_type: t, ext: lir::Ext::None }
    }
    pub fn uext(self) -> Self {
        AbiParam { ext: lir::Ext::Zero, ..self }
    }
    pub fn sext(self) -> Self {
        AbiParam { ext: lir::Ext::Sign, ..self }
    }
    /// A pointer at the C ABI (the runtime's callback parameters).
    pub fn pointer(self) -> Self {
        AbiParam { ext: lir::Ext::Ptr, ..self }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signature {
    pub params: Vec<AbiParam>,
    pub returns: Vec<AbiParam>,
}

impl Signature {
    fn lir(&self) -> lir::Sig {
        assert!(self.returns.len() <= 1, "a signature of several results");
        lir::Sig { params: self.params.iter().map(|p| (p.value_type, p.ext)).collect(), ret: self.returns.first().map(|p| (p.value_type, p.ext)) }
    }
}

/// A trap's code (the LIR has one trap).
#[derive(Clone, Copy, Debug)]
pub struct TrapCode;

impl TrapCode {
    pub const fn unwrap_user(_code: u8) -> TrapCode {
        TrapCode
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FuncId(u32);

impl FuncId {
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DataId(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    Import,
    Local,
    Export,
}

/// A function's reference inside the function being built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FuncRef(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalValue(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SigRef(u32);

/// An instruction whose results `inst_results` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inst(u32);

#[derive(Clone, Debug)]
pub struct DataDescription {
    init: lir::Init,
    align: u32,
}

impl DataDescription {
    pub fn new() -> Self {
        DataDescription { init: lir::Init::Bytes(Vec::new()), align: 8 }
    }
    pub fn define(&mut self, bytes: Box<[u8]>) {
        self.init = lir::Init::Bytes(bytes.into_vec());
    }
    pub fn define_zeroinit(&mut self, n: usize) {
        self.init = lir::Init::Bytes(vec![0; n]);
    }
    /// `n` zero bytes aligned to `align`, of no size in the program's file.
    pub fn define_zeros(&mut self, n: u64, align: u32) {
        self.init = lir::Init::Zeros(n);
        self.align = align.max(8);
    }
    /// The address of another data object of the module.
    pub fn define_address(&mut self, name: &str) {
        self.init = lir::Init::Address(name.to_string());
    }
    pub fn set_align(&mut self, _align: u64) {}
}

/// A function being built: its signature, then its LIR (once a builder
/// starts it), and the references it took.
#[derive(Default)]
pub struct Function {
    pub signature: Signature,
    /// a candidate for inlining into its callers (lir::Func::inline)
    pub inline: bool,
    lir: Option<FuncBuilder>,
    func_refs: Vec<(String, lir::Sig)>,
    data_refs: Vec<String>,
    sig_refs: Vec<lir::Sig>,
    inst_results: Vec<Vec<Value>>,
    /// the first block created was handed out (it is the entry, made
    /// with the function)
    entry_given: bool,
}

#[derive(Default)]
pub struct Context {
    pub func: Function,
}

impl Function {
    /// The instructions built so far.
    pub fn inst_count(&self) -> usize {
        self.lir.as_ref().map_or(0, |b| b.func.blocks.iter().map(|bl| bl.insts.len()).sum())
    }
}

impl Context {
    pub fn clear(&mut self) {
        self.func = Function::default();
    }
}

#[derive(Default)]
pub struct FunctionBuilderContext;

impl FunctionBuilderContext {
    pub fn new() -> Self {
        FunctionBuilderContext
    }
}

/// The module being built (Cranelift's `Module` trait's part).
pub trait Module {
    fn make_signature(&self) -> Signature {
        Signature::default()
    }
    fn make_context(&self) -> Context {
        Context::default()
    }
    fn clear_context(&self, ctx: &mut Context) {
        ctx.clear();
    }
    fn declare_function(&mut self, name: &str, linkage: Linkage, sig: &Signature) -> Result<FuncId, String>;
    fn define_function(&mut self, id: FuncId, ctx: &mut Context) -> Result<(), String>;
    fn declare_data(&mut self, name: &str, linkage: Linkage, writable: bool, tls: bool) -> Result<DataId, String>;
    fn define_data(&mut self, id: DataId, desc: &DataDescription) -> Result<(), String>;
    fn declare_func_in_func(&mut self, id: FuncId, func: &mut Function) -> FuncRef;
    fn declare_data_in_func(&mut self, id: DataId, func: &mut Function) -> GlobalValue;
}

/// A module of LIR.
#[derive(Default)]
pub struct LirModule {
    pub lir: lir::Module,
    funcs: Vec<(String, Linkage, Signature, bool)>,
    data: Vec<(String, Linkage, bool)>,
}

impl LirModule {
    /// The symbol of a declared function.
    pub fn func_name(&self, id: FuncId) -> &str {
        &self.funcs[id.0 as usize].0
    }

    /// The module built: every imported function declared.
    pub fn finish(mut self) -> lir::Module {
        for (name, linkage, sig, defined) in &self.funcs {
            if *linkage == Linkage::Import || !defined {
                self.lir.declare(name, sig.lir());
            }
        }
        self.lir
    }
}

impl Module for LirModule {
    fn declare_function(&mut self, name: &str, linkage: Linkage, sig: &Signature) -> Result<FuncId, String> {
        if let Some(i) = self.funcs.iter().position(|(n, ..)| n == name) {
            let (_, l, s, _) = &mut self.funcs[i];
            if s != sig {
                return Err(format!("{} declared with two signatures", name));
            }
            if linkage == Linkage::Export {
                *l = Linkage::Export;
            }
            return Ok(FuncId(i as u32));
        }
        self.funcs.push((name.to_string(), linkage, sig.clone(), false));
        Ok(FuncId(self.funcs.len() as u32 - 1))
    }

    fn define_function(&mut self, id: FuncId, ctx: &mut Context) -> Result<(), String> {
        let (name, linkage, _, defined) = &mut self.funcs[id.0 as usize];
        if *defined {
            return Err(format!("{} defined twice", name));
        }
        *defined = true;
        let mut f = ctx.func.lir.take().ok_or_else(|| format!("{}: defined without a body", name))?.finish();
        f.name = name.clone();
        f.inline = ctx.func.inline;
        f.linkage = if *linkage == Linkage::Export { lir::Linkage::Export } else { lir::Linkage::Local };
        self.lir.funcs.push(f);
        Ok(())
    }

    fn declare_data(&mut self, name: &str, linkage: Linkage, writable: bool, _tls: bool) -> Result<DataId, String> {
        if let Some(i) = self.data.iter().position(|(n, ..)| n == name) {
            return Ok(DataId(i as u32));
        }
        self.data.push((name.to_string(), linkage, writable));
        Ok(DataId(self.data.len() as u32 - 1))
    }

    fn define_data(&mut self, id: DataId, desc: &DataDescription) -> Result<(), String> {
        let (name, linkage, writable) = &self.data[id.0 as usize];
        self.lir.data.push(lir::Data { name: name.clone(), init: desc.init.clone(), align: desc.align, writable: *writable, export: *linkage == Linkage::Export, external: false });
        Ok(())
    }

    fn declare_func_in_func(&mut self, id: FuncId, func: &mut Function) -> FuncRef {
        let (name, _, sig, _) = &self.funcs[id.0 as usize];
        func.func_refs.push((name.clone(), sig.lir()));
        FuncRef(func.func_refs.len() as u32 - 1)
    }

    fn declare_data_in_func(&mut self, id: DataId, func: &mut Function) -> GlobalValue {
        func.data_refs.push(self.data[id.0 as usize].0.clone());
        GlobalValue(func.data_refs.len() as u32 - 1)
    }
}

/// Builds the LIR of `func` (Cranelift's FunctionBuilder's part).
pub struct FunctionBuilder<'a> {
    pub func: &'a mut Function,
}

impl<'a> FunctionBuilder<'a> {
    pub fn new(func: &'a mut Function, _ctx: &mut FunctionBuilderContext) -> Self {
        if func.lir.is_none() {
            func.lir = Some(FuncBuilder::new("", func.signature.lir(), lir::Linkage::Local));
        }
        FunctionBuilder { func }
    }

    fn b(&mut self) -> &mut FuncBuilder {
        self.func.lir.as_mut().unwrap()
    }

    pub fn ins(&mut self) -> Ins<'_, 'a> {
        Ins { fb: self }
    }

    /// `FuncBuilder::at` and `back`: the place in the source being lowered.
    pub fn at(&mut self, span: crate::lexer::Span) -> crate::lexer::Span {
        self.b().at(span)
    }
    pub fn back(&mut self, was: crate::lexer::Span) {
        self.b().back(was)
    }

    /// `FuncBuilder::doing` and `known`, and the notes themselves.
    pub fn doing(&mut self, what: std::sync::Arc<str>) -> std::sync::Arc<str> {
        self.b().doing(what)
    }
    pub fn known(&mut self, v: Value, lo: i128, hi: i128) {
        self.b().known(v, lo, hi)
    }
    pub fn notes(&mut self) -> &mut lir::Notes {
        &mut self.b().func.notes
    }

    /// A block; the first is the entry (Cranelift's first block is,
    /// once it takes the function's parameters).
    pub fn create_block(&mut self) -> Block {
        if !self.func.entry_given {
            self.func.entry_given = true;
            return self.b().entry_block();
        }
        self.b().create_block()
    }

    pub fn switch_to_block(&mut self, b: Block) {
        self.b().switch_to_block(b)
    }

    pub fn current_block(&self) -> Option<Block> {
        Some(self.func.lir.as_ref().unwrap().current_block())
    }

    pub fn seal_block(&mut self, _b: Block) {}

    /// The count of the entry block's instructions so far.
    pub fn entry_len(&self) -> usize {
        self.func.lir.as_ref().unwrap().func.blocks[0].insts.len()
    }

    /// Move the instructions of `b`, the last block made, to the entry
    /// block's position `at`, and drop `b`. Another block is current
    /// next.
    pub fn splice_into_entry(&mut self, b: Block, at: usize) {
        let blocks = &mut self.b().func.blocks;
        assert_eq!(b.0 as usize + 1, blocks.len(), "a block spliced into the entry is the last one");
        let insts = blocks.pop().unwrap().insts;
        let (made, at32) = (insts.len() as u32, at as u32);
        blocks[0].insts.splice(at..at, insts);
        let notes = &mut self.b().func.notes;
        let calls = notes.calls.iter_mut().map(|c| (&mut c.block, &mut c.index));
        for (block, index) in calls.chain(notes.known.iter_mut().map(|k| (&mut k.block, &mut k.index))) {
            if *block == b.0 {
                (*block, *index) = (0, *index + at32);
            } else if *block == 0 && *index >= at32 {
                *index += made;
            }
        }
    }

    pub fn seal_all_blocks(&mut self) {}

    pub fn finalize<T>(self, _config: T) {}

    /// The entry block's parameters are the function's: made with it.
    pub fn append_block_params_for_function_params(&mut self, b: Block) {
        assert_eq!(b, self.b().entry_block(), "function parameters on another block than the entry");
    }

    pub fn append_block_param(&mut self, b: Block, t: Ty) -> Value {
        self.b().append_block_param(b, t)
    }

    pub fn block_params(&self, b: Block) -> &[Value] {
        self.func.lir.as_ref().unwrap().block_params(b)
    }

    pub fn declare_var(&mut self, t: Ty) -> Variable {
        self.b().declare_var(t)
    }

    pub fn def_var(&mut self, var: Variable, v: Value) {
        self.b().def_var(var, v)
    }

    pub fn use_var(&mut self, var: Variable) -> Value {
        self.b().use_var(var)
    }

    pub fn create_sized_stack_slot(&mut self, d: StackSlotData) -> StackSlot {
        self.b().create_stack_slot(d.size, 1 << d.align_shift)
    }

    pub fn inst_results(&self, i: Inst) -> &[Value] {
        &self.func.inst_results[i.0 as usize]
    }

    pub fn import_signature(&mut self, sig: Signature) -> SigRef {
        self.func.sig_refs.push(sig.lir());
        SigRef(self.func.sig_refs.len() as u32 - 1)
    }

    /// The type of a value (Cranelift's `func.dfg.value_type`).
    pub fn value_type(&self, v: Value) -> Ty {
        self.func.lir.as_ref().unwrap().ty(v)
    }

    fn results(&mut self, vs: Vec<Value>) -> Inst {
        self.func.inst_results.push(vs);
        Inst(self.func.inst_results.len() as u32 - 1)
    }
}

/// `builder.ins()`: one instruction at the current block.
pub struct Ins<'b, 'a> {
    fb: &'b mut FunctionBuilder<'a>,
}

fn args(a: &[BlockArg]) -> Vec<Value> {
    a.iter().map(|BlockArg::Value(v)| *v).collect()
}

impl Ins<'_, '_> {
    fn b(&mut self) -> &mut FuncBuilder {
        self.fb.b()
    }

    pub fn iconst<T: Into<i64>>(mut self, t: Ty, x: T) -> Value {
        self.b().iconst(t, x.into())
    }
    pub fn f64const<T: Into<f64>>(mut self, x: T) -> Value {
        self.b().fconst(Ty::F64, x.into())
    }
    pub fn f32const(mut self, x: f32) -> Value {
        self.b().fconst(Ty::F32, x as f64)
    }

    fn int(mut self, op: lir::IntOp, x: Value, y: Value) -> Value {
        self.b().int(op, x, y)
    }
    fn int_imm(mut self, op: lir::IntOp, x: Value, imm: i64) -> Value {
        let t = self.b().ty(x);
        let c = self.b().iconst(t, imm);
        self.b().int(op, x, c)
    }
    pub fn iadd(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Add, x, y)
    }
    pub fn isub(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Sub, x, y)
    }
    pub fn imul(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Mul, x, y)
    }
    pub fn sdiv(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SDiv, x, y)
    }
    pub fn udiv(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UDiv, x, y)
    }
    pub fn srem(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SRem, x, y)
    }
    pub fn urem(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::URem, x, y)
    }
    pub fn band(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::And, x, y)
    }
    pub fn bor(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Or, x, y)
    }
    pub fn bxor(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Xor, x, y)
    }
    pub fn ishl(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Shl, x, y)
    }
    pub fn sshr(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SShr, x, y)
    }
    pub fn ushr(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UShr, x, y)
    }
    pub fn smin(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SMin, x, y)
    }
    pub fn smax(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SMax, x, y)
    }
    pub fn umin(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UMin, x, y)
    }
    pub fn umax(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UMax, x, y)
    }
    pub fn uadd_sat(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UAddSat, x, y)
    }
    pub fn usub_sat(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::USubSat, x, y)
    }
    pub fn sadd_sat(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SAddSat, x, y)
    }
    pub fn ssub_sat(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SSubSat, x, y)
    }
    pub fn rotl(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Rotl, x, y)
    }
    pub fn rotr(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::Rotr, x, y)
    }
    pub fn umulhi(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::UMulHi, x, y)
    }
    pub fn smulhi(self, x: Value, y: Value) -> Value {
        self.int(lir::IntOp::SMulHi, x, y)
    }
    /// A float vector's lane-wise comparison: a mask (Cranelift's `fcmp`
    /// on vectors).
    pub fn fcmp_mask(mut self, cc: FloatCC, x: Value, y: Value) -> Value {
        self.b().fcmp_mask(cc.lir(), x, y)
    }
    /// An integer vector's lane-wise comparison: a mask (Cranelift's
    /// `icmp` on vectors).
    pub fn icmp_mask(mut self, cc: IntCC, x: Value, y: Value) -> Value {
        self.b().icmp_mask(cc.lir(), x, y)
    }
    pub fn bitselect(mut self, m: Value, x: Value, y: Value) -> Value {
        self.b().bitselect(m, x, y)
    }
    /// A vector of lanes at an address (any alignment).
    pub fn vec_load<T: Into<i32>>(mut self, t: Ty, addr: Value, offset: T) -> Value {
        self.b().load(t, addr, offset.into())
    }
    pub fn prefetch(mut self, addr: Value) {
        self.b().prefetch(addr)
    }
    pub fn vec_all_eq(mut self, x: Value, y: Value) -> Value {
        self.b().vec_all_eq(x, y)
    }
    pub fn shift_lanes(mut self, x: Value, k: i8) -> Value {
        self.b().shift_lanes(x, k)
    }
    pub fn iadd_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::Add, x, imm.into())
    }
    pub fn imul_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::Mul, x, imm.into())
    }
    pub fn band_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::And, x, imm.into())
    }
    pub fn bor_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::Or, x, imm.into())
    }
    pub fn bxor_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::Xor, x, imm.into())
    }
    pub fn ishl_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::Shl, x, imm.into())
    }
    pub fn sshr_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::SShr, x, imm.into())
    }
    pub fn ushr_imm<T: Into<i64>>(self, x: Value, imm: T) -> Value {
        self.int_imm(lir::IntOp::UShr, x, imm.into())
    }

    fn float(mut self, op: lir::FloatOp, x: Value, y: Value) -> Value {
        self.b().float(op, x, y)
    }
    pub fn fadd(self, x: Value, y: Value) -> Value {
        self.float(lir::FloatOp::Add, x, y)
    }
    pub fn fsub(self, x: Value, y: Value) -> Value {
        self.float(lir::FloatOp::Sub, x, y)
    }
    pub fn fmul(self, x: Value, y: Value) -> Value {
        self.float(lir::FloatOp::Mul, x, y)
    }
    pub fn fdiv(self, x: Value, y: Value) -> Value {
        self.float(lir::FloatOp::Div, x, y)
    }

    fn un(mut self, op: lir::UnOp, x: Value) -> Value {
        self.b().unary(op, x)
    }
    pub fn ineg(self, x: Value) -> Value {
        self.un(lir::UnOp::Neg, x)
    }
    pub fn bnot(self, x: Value) -> Value {
        self.un(lir::UnOp::Not, x)
    }
    pub fn fneg(self, x: Value) -> Value {
        self.un(lir::UnOp::FNeg, x)
    }
    pub fn fabs(self, x: Value) -> Value {
        self.un(lir::UnOp::FAbs, x)
    }
    pub fn sqrt(self, x: Value) -> Value {
        self.un(lir::UnOp::Sqrt, x)
    }
    pub fn floor(self, x: Value) -> Value {
        self.un(lir::UnOp::Floor, x)
    }
    pub fn ceil(self, x: Value) -> Value {
        self.un(lir::UnOp::Ceil, x)
    }
    pub fn trunc(self, x: Value) -> Value {
        self.un(lir::UnOp::Trunc, x)
    }
    pub fn popcnt(self, x: Value) -> Value {
        self.un(lir::UnOp::Popcnt, x)
    }
    pub fn ctz(self, x: Value) -> Value {
        self.un(lir::UnOp::Ctz, x)
    }
    pub fn clz(self, x: Value) -> Value {
        self.un(lir::UnOp::Clz, x)
    }
    pub fn bswap(self, x: Value) -> Value {
        self.un(lir::UnOp::Bswap, x)
    }

    pub fn icmp(mut self, cc: IntCC, x: Value, y: Value) -> Value {
        self.b().icmp(cc.lir(), x, y)
    }
    pub fn icmp_imm<T: Into<i64>>(mut self, cc: IntCC, x: Value, imm: T) -> Value {
        self.b().icmp_imm(cc.lir(), x, imm.into())
    }
    pub fn fcmp(mut self, cc: FloatCC, x: Value, y: Value) -> Value {
        self.b().fcmp(cc.lir(), x, y)
    }
    pub fn select(mut self, c: Value, x: Value, y: Value) -> Value {
        self.b().select(c, x, y)
    }

    fn conv(mut self, op: lir::Conv, t: Ty, x: Value) -> Value {
        self.b().conv(op, t, x)
    }
    pub fn uextend(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::Uextend, t, x)
    }
    pub fn sextend(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::Sextend, t, x)
    }
    pub fn ireduce(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::Ireduce, t, x)
    }
    pub fn fpromote(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::Fpromote, t, x)
    }
    pub fn fdemote(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::Fdemote, t, x)
    }
    pub fn fcvt_from_sint(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::SintToFloat, t, x)
    }
    pub fn fcvt_from_uint(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::UintToFloat, t, x)
    }
    pub fn fcvt_to_sint(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::FloatToSint, t, x)
    }
    pub fn fcvt_to_uint(self, t: Ty, x: Value) -> Value {
        self.conv(lir::Conv::FloatToUint, t, x)
    }
    pub fn bitcast(self, t: Ty, _flags: MemFlagsData, x: Value) -> Value {
        self.conv(lir::Conv::Bitcast, t, x)
    }

    pub fn load<T: Into<i32>>(mut self, t: Ty, flags: MemFlagsData, addr: Value, offset: T) -> Value {
        self.b().load_in(t, addr, offset.into(), flags.region)
    }
    pub fn store<T: Into<i32>>(mut self, flags: MemFlagsData, x: Value, addr: Value, offset: T) -> Inst {
        self.b().store_in(x, addr, offset.into(), flags.region);
        self.fb.results(vec![])
    }
    fn narrow_load(mut self, t: Ty, from: Ty, signed: bool, addr: Value, offset: i32, region: u8) -> Value {
        let v = self.b().load_in(from, addr, offset, region);
        self.b().conv(if signed { lir::Conv::Sextend } else { lir::Conv::Uextend }, t, v)
    }
    pub fn uload8<T: Into<i32>>(self, t: Ty, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(t, Ty::I8, false, addr, offset.into(), f.region)
    }
    pub fn uload16<T: Into<i32>>(self, t: Ty, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(t, Ty::I16, false, addr, offset.into(), f.region)
    }
    /// To an `I64` (Cranelift's takes no type).
    pub fn uload32<T: Into<i32>>(self, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(Ty::I64, Ty::I32, false, addr, offset.into(), f.region)
    }
    pub fn sload8<T: Into<i32>>(self, t: Ty, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(t, Ty::I8, true, addr, offset.into(), f.region)
    }
    pub fn sload16<T: Into<i32>>(self, t: Ty, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(t, Ty::I16, true, addr, offset.into(), f.region)
    }
    /// To an `I64` (Cranelift's takes no type).
    pub fn sload32<T: Into<i32>>(self, f: MemFlagsData, addr: Value, offset: T) -> Value {
        self.narrow_load(Ty::I64, Ty::I32, true, addr, offset.into(), f.region)
    }
    fn narrow_store(mut self, to: Ty, x: Value, addr: Value, offset: i32, region: u8) -> Inst {
        let v = if self.b().ty(x) == to { x } else { self.b().conv(lir::Conv::Ireduce, to, x) };
        self.b().store_in(v, addr, offset, region);
        self.fb.results(vec![])
    }
    pub fn istore8<T: Into<i32>>(self, f: MemFlagsData, x: Value, addr: Value, offset: T) -> Inst {
        self.narrow_store(Ty::I8, x, addr, offset.into(), f.region)
    }
    pub fn istore16<T: Into<i32>>(self, f: MemFlagsData, x: Value, addr: Value, offset: T) -> Inst {
        self.narrow_store(Ty::I16, x, addr, offset.into(), f.region)
    }
    pub fn istore32<T: Into<i32>>(self, f: MemFlagsData, x: Value, addr: Value, offset: T) -> Inst {
        self.narrow_store(Ty::I32, x, addr, offset.into(), f.region)
    }
    pub fn stack_addr<T: Into<i32>>(mut self, _t: Ty, s: StackSlot, offset: T) -> Value {
        self.b().stack_addr(s, offset.into())
    }
    pub fn stack_load<T: Into<i32>>(mut self, _pointer: Ty, t: Ty, s: StackSlot, offset: T) -> Value {
        let a = self.b().stack_addr(s, 0);
        self.b().load(t, a, offset.into())
    }
    pub fn stack_store<T: Into<i32>>(mut self, _pointer: Ty, x: Value, s: StackSlot, offset: T) -> Inst {
        let a = self.b().stack_addr(s, 0);
        self.b().store(x, a, offset.into());
        self.fb.results(vec![])
    }

    pub fn call(mut self, f: FuncRef, a: &[Value]) -> Inst {
        let (name, sig) = self.fb.func.func_refs[f.0 as usize].clone();
        let r = self.b().call(&name, &sig, a);
        self.fb.results(r.into_iter().collect())
    }
    pub fn call_indirect(mut self, s: SigRef, addr: Value, a: &[Value]) -> Inst {
        let sig = self.fb.func.sig_refs[s.0 as usize].clone();
        let r = self.b().call_indirect(&sig, addr, a);
        self.fb.results(r.into_iter().collect())
    }
    pub fn func_addr(mut self, _t: Ty, f: FuncRef) -> Value {
        let name = self.fb.func.func_refs[f.0 as usize].0.clone();
        self.b().func_addr(&name)
    }
    pub fn symbol_value(mut self, _t: Ty, g: GlobalValue) -> Value {
        let name = self.fb.func.data_refs[g.0 as usize].clone();
        self.b().data_addr(&name)
    }

    fn overflow(mut self, op: lir::Ovf, x: Value, y: Value) -> (Value, Value) {
        self.b().overflow(op, x, y)
    }
    pub fn sadd_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::SAdd, x, y)
    }
    pub fn ssub_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::SSub, x, y)
    }
    pub fn smul_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::SMul, x, y)
    }
    pub fn uadd_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::UAdd, x, y)
    }
    pub fn usub_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::USub, x, y)
    }
    pub fn umul_overflow(self, x: Value, y: Value) -> (Value, Value) {
        self.overflow(lir::Ovf::UMul, x, y)
    }

    pub fn splat(mut self, t: Ty, x: Value) -> Value {
        self.b().splat(t, x)
    }
    pub fn extractlane(mut self, x: Value, i: u8) -> Value {
        self.b().extract_lane(x, i)
    }
    pub fn reduce(mut self, op: lir::ReduceOp, x: Value) -> Value {
        self.b().reduce(op, x)
    }
    pub fn extractlane_dyn(mut self, x: Value, i: Value) -> Value {
        self.b().extract_lane_dyn(x, i)
    }
    pub fn insertlane(mut self, x: Value, y: Value, i: u8) -> Value {
        self.b().insert_lane(x, i, y)
    }

    pub fn jump(mut self, b: Block, a: &[BlockArg]) -> Inst {
        self.b().jump(b, &args(a));
        self.fb.results(vec![])
    }
    pub fn brif(mut self, c: Value, t: Block, ta: &[BlockArg], e: Block, ea: &[BlockArg]) -> Inst {
        self.b().brif(c, t, &args(ta), e, &args(ea));
        self.fb.results(vec![])
    }
    pub fn return_(mut self, vs: &[Value]) -> Inst {
        assert!(vs.len() <= 1, "a return of several values");
        self.b().ret(vs.first().copied());
        self.fb.results(vec![])
    }
    pub fn trap(mut self, _code: TrapCode) -> Inst {
        self.b().trap();
        self.fb.results(vec![])
    }
}
