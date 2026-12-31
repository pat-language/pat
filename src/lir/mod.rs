//! The lower IR (docs/design/lower-ir.md): what the MIR is lowered to
//! once, and what each backend translates — Cranelift (to_clif.rs) and
//! LLVM IR text (to_llvm.rs). Cranelift's level: typed SSA values,
//! mutable variables the translators resolve (no phi is ever built),
//! blocks with parameters ended by one terminator, sized stack slots,
//! and calls by symbol. A pointer is an `I64`.

pub mod compat;
pub mod effects;
pub mod lower;
pub mod to_clif;
pub mod to_llvm;

use crate::lexer::{is_internal_file, Span};

/// A value's machine type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    /// A vector: the lane type and the lane count (1 to 64 lanes, any
    /// width: LLVM legalizes a width the target lacks, the Cranelift
    /// translator splits it into 128-bit vectors or lanes).
    Vec(Lane, u8),
}

/// A vector's lane type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl Lane {
    /// The lane as a scalar type.
    pub fn ty(self) -> Ty {
        match self {
            Lane::I8 => Ty::I8,
            Lane::I16 => Ty::I16,
            Lane::I32 => Ty::I32,
            Lane::I64 => Ty::I64,
            Lane::F32 => Ty::F32,
            Lane::F64 => Ty::F64,
        }
    }
}

impl Ty {
    /// The alignment of an access of this type, in bytes: its width, a
    /// vector's its lane's (std reads vectors over memory aligned for
    /// their elements).
    pub fn natural_align(self) -> u32 {
        match self {
            Ty::Vec(l, _) => l.ty().bits() / 8,
            t => t.bits() / 8,
        }
    }

    /// The width in bits (a vector's whole width).
    pub fn bits(self) -> u32 {
        match self {
            Ty::I8 => 8,
            Ty::I16 => 16,
            Ty::I32 | Ty::F32 => 32,
            Ty::I64 | Ty::F64 => 64,
            Ty::Vec(l, n) => l.ty().bits() * n as u32,
        }
    }

    pub fn is_float(self) -> bool {
        matches!(self, Ty::F32 | Ty::F64)
    }

    pub fn is_vec(self) -> bool {
        matches!(self, Ty::Vec(..))
    }
}

/// A value (an instruction's result or a block parameter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Value(pub u32);

/// A block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Block(pub u32);

/// A mutable local variable (the translators build the SSA form).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Var(pub u32);

/// A stack slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Slot(pub u32);

/// How a narrow integer argument or result is extended to its register
/// (the C ABI's: the caller extends).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ext {
    None,
    Zero,
    Sign,
    /// A pointer at the C ABI (an `I64` in the LIR): a translator whose
    /// pointers are narrower than 64 bits (wasm32) spells it as one, so
    /// the C runtime's callbacks and calls match.
    Ptr,
}

/// A function's signature: its parameters and its result, if any.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Sig {
    pub params: Vec<(Ty, Ext)>,
    pub ret: Option<(Ty, Ext)>,
}

impl Sig {
    /// A signature without extensions.
    pub fn new(params: &[Ty], ret: Option<Ty>) -> Sig {
        Sig { params: params.iter().map(|t| (*t, Ext::None)).collect(), ret: ret.map(|t| (t, Ext::None)) }
    }
}

/// An integer operation of two operands of one type (a vector's lane
/// by lane).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntOp {
    Add,
    Sub,
    Mul,
    SDiv,
    UDiv,
    SRem,
    URem,
    And,
    Or,
    Xor,
    Shl,
    SShr,
    UShr,
    SMin,
    SMax,
    UMin,
    UMax,
    /// Saturating add and subtract (vectors).
    UAddSat,
    USubSat,
    SAddSat,
    SSubSat,
    /// Rotations: the second operand's count taken modulo the width.
    Rotl,
    Rotr,
    /// The high half of the double-width product, unsigned and signed.
    UMulHi,
    SMulHi,
}

/// A float operation of two operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatOp {
    Add,
    Sub,
    Mul,
    Div,
}

/// An operation of one operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    FNeg,
    FAbs,
    Sqrt,
    Floor,
    Ceil,
    Trunc,
    Popcnt,
    /// Trailing and leading zeros: the width for zero.
    Ctz,
    Clz,
    /// The bytes in the other order (a width of two bytes or more).
    Bswap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntCC {
    Eq,
    Ne,
    Slt,
    Sle,
    Sgt,
    Sge,
    Ult,
    Ule,
    Ugt,
    Uge,
}

/// A float comparison: ordered, except `Ne` (true when unordered, as
/// IEEE 754's `!=`) and `Uno` (either is a NaN).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatCC {
    Eq,
    Ne,
    Uno,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A conversion to the instruction's result type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conv {
    Uextend,
    Sextend,
    Ireduce,
    Fpromote,
    Fdemote,
    SintToFloat,
    UintToFloat,
    /// A float to an integer: the value must be in range (the lowering
    /// checks it; out of range, Cranelift traps and LLVM's is poison).
    FloatToSint,
    FloatToUint,
    /// The same bits as another type of the same width.
    Bitcast,
}

/// An integer operation with an overflow flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ovf {
    SAdd,
    SSub,
    SMul,
    UAdd,
    USub,
    UMul,
}

/// A reduction of a vector's lanes to one scalar (a float sum in lane
/// order: the lane-by-lane result exactly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReduceOp {
    Add,
    FAdd,
    SMin,
    SMax,
    UMin,
    UMax,
}

/// What a call calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Callee {
    /// A function of the module or a declared external, by symbol.
    Direct(String),
    /// A function's address, of this signature.
    Indirect(Value, Sig),
}

/// The memory classes of loads and stores (an alias hint the LLVM
/// translator turns into TBAA tags): two accesses of the two classes never
/// touch the same memory. ALIAS_META: the words of a runtime structure (an
/// array's header: its kind, shape, strides, data address; a list's data
/// words; a `var` cell); ALIAS_DATA: the elements of an array or a list,
/// a class instance's field slots (a typed field read or write). Region
/// 0 is any memory (no hint).
pub const ALIAS_META: u8 = 1;
pub const ALIAS_DATA: u8 = 2;

/// Not an alias hint: a program's own access of a `ptr[T]`'s element
/// (`p[i]`, `p[i] = v`), any memory as class 0. A module of natural
/// alignment (`Module::natural`) makes each one access of T's width, as a
/// device's register needs; any other treats it as class 0.
pub const PTR_ELEMENT: u8 = 3;

/// Not an alias hint: a volatile access (`p.read_volatile(i)`,
/// `p.write_volatile(i, v)`), any memory as class 0. Each translator makes
/// it exactly once where it is, as one access of its type's width at a
/// multiple of it, in order with the other volatile accesses and the calls.
/// No pass over the LIR removes, repeats or moves a load or a store of a
/// computed address (`promote_globals` works on the globals' own).
pub const VOLATILE: u8 = 4;

/// Not an alias hint: an access of a `@c_layout` class's field whose
/// address may be no multiple of its width (a packed class), any memory as
/// class 0. A module of natural alignment tells LLVM so, which makes the
/// accesses the processor has (bytes, under strict alignment).
pub const PTR_PACKED: u8 = 5;

/// An instruction (its results are the `InstData`'s).
#[derive(Clone, Debug, PartialEq)]
pub enum Inst {
    Iconst(i64),
    Fconst(f64),
    Int(IntOp, Value, Value),
    Float(FloatOp, Value, Value),
    Un(UnOp, Value),
    /// An `I8`: 1 or 0.
    Icmp(IntCC, Value, Value),
    Fcmp(FloatCC, Value, Value),
    /// `c != 0 ? a : b` (c an integer of any width).
    Select(Value, Value, Value),
    Conv(Conv, Value),
    /// The result type's width at `addr + offset`.
    /// region: the memory class (an alias hint, see ALIAS_META)
    Load { addr: Value, offset: i32, region: u8 },
    /// The value's width at `addr + offset`.
    Store { value: Value, addr: Value, offset: i32, region: u8 },
    StackAddr(Slot, i32),
    UseVar(Var),
    DefVar(Var, Value),
    Call(Callee, Vec<Value>),
    /// The result and an `I8` flag.
    Overflow(Ovf, Value, Value),
    FuncAddr(String),
    DataAddr(String),
    /// A scalar in every lane of the result type.
    Splat(Value),
    ExtractLane(Value, u8),
    /// A lane at a run-time index (an `I64` in range).
    ExtractLaneDyn(Value, Value),
    /// The lanes reduced to a scalar of the lane type.
    Reduce(ReduceOp, Value),
    InsertLane(Value, u8, Value),
    /// The lanes moved k places up (towards the higher lanes; down when
    /// k is negative), zeros in.
    ShiftLanes(Value, i8),
    /// An `I8`: are two vectors equal in every lane?
    VecAllEq(Value, Value),
    /// A float vector's lanes compared: a mask vector of the lane's
    /// width, all ones where the comparison holds.
    FcmpMask(FloatCC, Value, Value),
    /// An integer vector's lanes compared: a mask vector of its type,
    /// all ones where the comparison holds.
    IcmpMask(IntCC, Value, Value),
    /// Bit by bit: the second where the mask is set, else the third.
    Bitselect(Value, Value, Value),
    /// A hint: the line at an address is wanted soon (Cranelift has no
    /// prefetch: it drops it).
    Prefetch(Value),
}

/// A block's end.
#[derive(Clone, Debug, PartialEq)]
pub enum Term {
    Jump(Block, Vec<Value>),
    /// `c != 0` (c an integer of any width): the first block, else the
    /// second.
    Brif(Value, Block, Vec<Value>, Block, Vec<Value>),
    Return(Option<Value>),
    Trap,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstData {
    pub results: Vec<Value>,
    pub inst: Inst,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockData {
    pub params: Vec<Value>,
    pub insts: Vec<InstData>,
    pub term: Option<Term>,
}

/// A function's visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    Local,
    Export,
}

/// A function: its blocks (the first is the entry, its parameters the
/// function's), every value's type, its variables and stack slots.
#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub name: String,
    pub sig: Sig,
    pub linkage: Linkage,
    pub blocks: Vec<BlockData>,
    pub value_types: Vec<Ty>,
    pub var_types: Vec<Ty>,
    /// Each slot's size and alignment, in bytes.
    pub slots: Vec<(u32, u32)>,
    /// A candidate for inlining into its callers (a translator whose
    /// target inlines nothing by itself does it: Cranelift).
    pub inline: bool,
    /// where the source has each function it calls or takes the address
    /// of, in order, and the function itself (its first statement): kept
    /// for a target that refuses some functions (record_sites), which
    /// names the place
    pub sites: Vec<(String, Span)>,
    pub place: Span,
    /// what the check of `@no_alloc` and `@no_panic` reads (effects.rs),
    /// kept with the sites
    pub notes: Notes,
}

/// A function as the check of `@no_alloc` and `@no_panic` names it, and
/// what the source says that the instructions do not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub no_alloc: bool,
    pub no_panic: bool,
    /// its name in the program (`Ring.push`)
    pub label: String,
    /// each call, in the order they are made
    pub calls: Vec<CallNote>,
    /// the blocks that the checker has seen no execution reaches (after a
    /// `match`'s cases)
    pub never: Vec<Block>,
    pub known: Vec<TypeNote>,
}

/// From this place on (before the block's instruction `index`), the value
/// is an integer of a type: from `lo` to `hi`. A conversion's is the same
/// value before the check that it fits.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeNote {
    pub block: u32,
    pub index: u32,
    pub value: Value,
    pub lo: i128,
    pub hi: i128,
}

/// A call instruction (its block and its place in it), where the source
/// has it, and the expression it is made for (`+`, `uint8(...)`).
#[derive(Clone, Debug, PartialEq)]
pub struct CallNote {
    pub block: u32,
    pub index: u32,
    pub span: Span,
    pub what: std::sync::Arc<str>,
}

impl Func {
    pub fn ty(&self, v: Value) -> Ty {
        self.value_types[v.0 as usize]
    }
}

/// A data object: its bytes (read-only unless writable), or its size in
/// zeros, which take no room in the program's file, or the address of
/// another.
#[derive(Clone, Debug, PartialEq)]
pub struct Data {
    pub name: String,
    pub init: Init,
    /// A power of two, at least 8.
    pub align: u32,
    pub writable: bool,
    pub export: bool,
    /// Declared only: defined in another module of a split program
    /// (`Module::split`).
    pub external: bool,
}

/// What a data object holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Init {
    Bytes(Vec<u8>),
    Zeros(u64),
    /// the address (8 bytes) of the data object of that name
    Address(String),
}

/// A module: functions, the external functions they call, data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub funcs: Vec<Func>,
    pub externs: Vec<(String, Sig)>,
    pub data: Vec<Data>,
    /// Each access is at a multiple of its width (a vector's, of its
    /// lane's), and the translator says so to the compiler; false: no
    /// alignment is claimed. For the targets without an operating system,
    /// where an access of unknown alignment is made byte by byte.
    pub natural: bool,
}

impl Module {
    /// Declare an external function (once).
    pub fn declare(&mut self, name: &str, sig: Sig) {
        if !self.externs.iter().any(|(n, _)| n == name) {
            self.externs.push((name.to_string(), sig));
        }
    }

    /// Every function local to the module but those named in `keep`
    /// (the entry points the runtime and the system call): an executable
    /// built from one module, whose functions nothing outside calls by
    /// name. The optimizer may then inline and drop them freely.
    pub fn internalize(&mut self, keep: &[&str]) {
        for f in &mut self.funcs {
            f.linkage = if keep.contains(&f.name.as_str()) { Linkage::Export } else { Linkage::Local };
        }
    }

    /// The functions of outside that `to` names again, by those names, in
    /// their declarations and wherever the code calls them or takes their
    /// address; the declarations the code does not use are left out (a
    /// linker for Windows wants every function that an object declares).
    pub fn rename_externs(&mut self, to: impl Fn(&str) -> Option<&'static str>) {
        let own: std::collections::HashSet<&str> = self.funcs.iter().map(|f| f.name.as_str()).collect();
        let renamed: std::collections::HashMap<String, &'static str> =
            self.externs.iter().filter(|(n, _)| !own.contains(n.as_str())).filter_map(|(n, _)| Some((n.clone(), to(n)?))).collect();
        let mut used = std::collections::HashSet::new();
        for i in self.funcs.iter_mut().flat_map(|f| &mut f.blocks).flat_map(|b| &mut b.insts) {
            let (Inst::Call(Callee::Direct(n), _) | Inst::FuncAddr(n)) = &mut i.inst else { continue };
            if let Some(o) = renamed.get(n.as_str()) {
                *n = o.to_string();
            }
            used.insert(n.clone());
        }
        for (n, _) in &mut self.externs {
            if let Some(o) = renamed.get(n.as_str()) {
                *n = o.to_string();
            }
        }
        // (two names of one function: `labs`, `llabs`)
        let mut seen = std::collections::HashSet::new();
        self.externs.retain(|(n, _)| used.contains(n) && seen.insert(n.clone()));
    }

    /// No data defined here is seen outside.
    pub fn internalize_data(&mut self) {
        for d in &mut self.data {
            d.export = false;
        }
    }

    /// The module as `k` modules compiled apart and linked together.
    /// Each function goes to one of them, chosen by a hash of its name
    /// (a function keeps its module as the program changes, and a
    /// module its text while none of its functions changes), and is
    /// declared in the others. An inlining candidate is copied into every
    /// module, local to it, so its callers inline it before the link.
    /// Writable and exported data are defined in the first module and
    /// declared in the others; constants are copied, local.
    pub fn split(&self, k: usize) -> Vec<Module> {
        let k = k.max(1);
        let part = |name: &str| {
            // FNV-1a: stable across builds and compiler versions
            let mut h: u64 = 0xcbf29ce484222325;
            for b in name.bytes() {
                h = (h ^ b as u64).wrapping_mul(0x100000001b3);
            }
            (h % k as u64) as usize
        };
        let mut out: Vec<Module> = (0..k)
            .map(|i| Module {
                funcs: Vec::new(),
                externs: self.externs.clone(),
                natural: self.natural,
                data: self
                    .data
                    .iter()
                    .map(|d| {
                        let shared = d.writable || d.export;
                        Data { export: d.export || shared, external: shared && i > 0, ..d.clone() }
                    })
                    .collect(),
            })
            .collect();
        let mut declared: Vec<std::collections::HashSet<String>> = out.iter().map(|m| m.externs.iter().map(|(n, _)| n.clone()).collect()).collect();
        for f in &self.funcs {
            if f.inline {
                for m in &mut out {
                    m.funcs.push(Func { linkage: Linkage::Local, ..f.clone() });
                }
                continue;
            }
            let p = part(&f.name);
            out[p].funcs.push(Func { linkage: Linkage::Export, ..f.clone() });
            for (i, m) in out.iter_mut().enumerate() {
                if i != p && declared[i].insert(f.name.clone()) {
                    m.externs.push((f.name.clone(), f.sig.clone()));
                }
            }
        }
        out
    }

    /// The signature of a function of the module or an external one.
    pub fn sig_of(&self, name: &str) -> Option<&Sig> {
        self.funcs.iter().find(|f| f.name == name).map(|f| &f.sig).or_else(|| self.externs.iter().find(|(n, _)| n == name).map(|(_, s)| s))
    }
}

/// Builds a function, instruction by instruction, at the current block
/// (Cranelift's FunctionBuilder's names). A direct call looks its
/// signature up in `sigs` (the module's functions and externals).
pub struct FuncBuilder {
    pub func: Func,
    current: Block,
    /// the place being lowered, and whether places are kept
    here: Span,
    /// the expression being lowered, as a message names it
    what: std::sync::Arc<str>,
    record: bool,
}

thread_local! {
    static RECORD_SITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the functions this thread builds from now on keep the places
/// of their calls (`Func::sites`).
pub fn record_sites(on: bool) {
    RECORD_SITES.set(on);
}

/// Whether the places of the calls are kept.
pub fn records_sites() -> bool {
    RECORD_SITES.get()
}

impl FuncBuilder {
    /// A function with its entry block current, its parameters the
    /// entry's.
    pub fn new(name: &str, sig: Sig, linkage: Linkage) -> FuncBuilder {
        let mut func = Func { name: name.to_string(), sig: sig.clone(), linkage, blocks: vec![BlockData::default()], value_types: Vec::new(), var_types: Vec::new(), slots: Vec::new(), inline: false, sites: Vec::new(), place: Span::default(), notes: Notes::default() };
        for (t, _) in &sig.params {
            let v = Value(func.value_types.len() as u32);
            func.value_types.push(*t);
            func.blocks[0].params.push(v);
        }
        FuncBuilder { func, current: Block(0), here: Span::default(), what: "".into(), record: RECORD_SITES.get() }
    }

    /// The source being lowered is at `span`: gives the place before it,
    /// for `back`. A place without a line, or in the runtime library
    /// inside a program's function, leaves the current one.
    pub fn at(&mut self, span: Span) -> Span {
        let was = self.here;
        if self.record && span.line > 0 {
            if self.func.place.line == 0 {
                self.func.place = span;
            }
            if !is_internal_file(span.file) || is_internal_file(self.func.place.file) {
                self.here = span;
            }
        }
        was
    }

    pub fn back(&mut self, was: Span) {
        self.here = was;
    }

    /// The expression being lowered, as a message names it: gives the one
    /// before it.
    pub fn doing(&mut self, what: std::sync::Arc<str>) -> std::sync::Arc<str> {
        std::mem::replace(&mut self.what, what)
    }

    /// `value` is an integer from `lo` to `hi` from here on, by its type.
    pub fn known(&mut self, value: Value, lo: i128, hi: i128) {
        let (block, index) = (self.current.0, self.func.blocks[self.current.0 as usize].insts.len() as u32);
        self.func.notes.known.push(TypeNote { block, index, value, lo, hi });
    }

    fn site(&mut self, name: &str) {
        if self.record {
            self.func.sites.push((name.to_string(), self.here));
        }
    }

    pub fn finish(self) -> Func {
        self.func
    }

    fn new_value(&mut self, t: Ty) -> Value {
        self.func.value_types.push(t);
        Value(self.func.value_types.len() as u32 - 1)
    }

    pub fn ty(&self, v: Value) -> Ty {
        self.func.ty(v)
    }

    pub fn entry_block(&self) -> Block {
        Block(0)
    }

    pub fn current_block(&self) -> Block {
        self.current
    }

    pub fn create_block(&mut self) -> Block {
        self.func.blocks.push(BlockData::default());
        Block(self.func.blocks.len() as u32 - 1)
    }

    pub fn append_block_param(&mut self, b: Block, t: Ty) -> Value {
        let v = self.new_value(t);
        self.func.blocks[b.0 as usize].params.push(v);
        v
    }

    pub fn block_params(&self, b: Block) -> &[Value] {
        &self.func.blocks[b.0 as usize].params
    }

    pub fn switch_to_block(&mut self, b: Block) {
        self.current = b;
    }

    /// Has the current block its terminator?
    pub fn is_filled(&self) -> bool {
        self.func.blocks[self.current.0 as usize].term.is_some()
    }

    pub fn declare_var(&mut self, t: Ty) -> Var {
        self.func.var_types.push(t);
        Var(self.func.var_types.len() as u32 - 1)
    }

    pub fn def_var(&mut self, var: Var, v: Value) {
        self.push(Inst::DefVar(var, v), &[]);
    }

    pub fn use_var(&mut self, var: Var) -> Value {
        let t = self.func.var_types[var.0 as usize];
        self.push1(Inst::UseVar(var), t)
    }

    pub fn create_stack_slot(&mut self, size: u32, align: u32) -> Slot {
        self.func.slots.push((size, align));
        Slot(self.func.slots.len() as u32 - 1)
    }

    fn push(&mut self, inst: Inst, results: &[Value]) {
        let b = &mut self.func.blocks[self.current.0 as usize];
        assert!(b.term.is_none(), "an instruction after block {}'s terminator", self.current.0);
        b.insts.push(InstData { results: results.to_vec(), inst });
    }

    fn push1(&mut self, inst: Inst, t: Ty) -> Value {
        let v = self.new_value(t);
        self.push(inst, &[v]);
        v
    }

    fn terminate(&mut self, t: Term) {
        let b = &mut self.func.blocks[self.current.0 as usize];
        assert!(b.term.is_none(), "block {} terminated twice", self.current.0);
        b.term = Some(t);
    }

    pub fn iconst(&mut self, t: Ty, imm: i64) -> Value {
        self.push1(Inst::Iconst(imm), t)
    }

    pub fn fconst(&mut self, t: Ty, x: f64) -> Value {
        self.push1(Inst::Fconst(x), t)
    }

    pub fn int(&mut self, op: IntOp, a: Value, b: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::Int(op, a, b), t)
    }

    pub fn iadd(&mut self, a: Value, b: Value) -> Value {
        self.int(IntOp::Add, a, b)
    }

    pub fn isub(&mut self, a: Value, b: Value) -> Value {
        self.int(IntOp::Sub, a, b)
    }

    pub fn imul(&mut self, a: Value, b: Value) -> Value {
        self.int(IntOp::Mul, a, b)
    }

    /// `a + imm`, at a's type.
    pub fn iadd_imm(&mut self, a: Value, imm: i64) -> Value {
        let t = self.ty(a);
        let c = self.iconst(t, imm);
        self.iadd(a, c)
    }

    pub fn float(&mut self, op: FloatOp, a: Value, b: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::Float(op, a, b), t)
    }

    pub fn unary(&mut self, op: UnOp, a: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::Un(op, a), t)
    }

    pub fn icmp(&mut self, cc: IntCC, a: Value, b: Value) -> Value {
        self.push1(Inst::Icmp(cc, a, b), Ty::I8)
    }

    pub fn icmp_imm(&mut self, cc: IntCC, a: Value, imm: i64) -> Value {
        let t = self.ty(a);
        let c = self.iconst(t, imm);
        self.icmp(cc, a, c)
    }

    pub fn fcmp(&mut self, cc: FloatCC, a: Value, b: Value) -> Value {
        self.push1(Inst::Fcmp(cc, a, b), Ty::I8)
    }

    pub fn select(&mut self, c: Value, a: Value, b: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::Select(c, a, b), t)
    }

    pub fn conv(&mut self, op: Conv, to: Ty, a: Value) -> Value {
        self.push1(Inst::Conv(op, a), to)
    }

    pub fn load(&mut self, t: Ty, addr: Value, offset: i32) -> Value {
        self.push1(Inst::Load { addr, offset, region: 0 }, t)
    }

    pub fn store(&mut self, value: Value, addr: Value, offset: i32) {
        self.push(Inst::Store { value, addr, offset, region: 0 }, &[]);
    }

    /// A load of a memory class (ALIAS_META, ALIAS_DATA; 0: any memory).
    pub fn load_in(&mut self, t: Ty, addr: Value, offset: i32, region: u8) -> Value {
        self.push1(Inst::Load { addr, offset, region }, t)
    }

    /// A store of a memory class.
    pub fn store_in(&mut self, value: Value, addr: Value, offset: i32, region: u8) {
        self.push(Inst::Store { value, addr, offset, region }, &[]);
    }

    pub fn stack_addr(&mut self, slot: Slot, offset: i32) -> Value {
        self.push1(Inst::StackAddr(slot, offset), Ty::I64)
    }

    /// A direct call to a function of signature `sig`: its result.
    pub fn call(&mut self, name: &str, sig: &Sig, args: &[Value]) -> Option<Value> {
        self.site(name);
        self.call_callee(Callee::Direct(name.to_string()), sig, args)
    }

    pub fn call_indirect(&mut self, sig: &Sig, addr: Value, args: &[Value]) -> Option<Value> {
        self.call_callee(Callee::Indirect(addr, sig.clone()), sig, args)
    }

    fn call_callee(&mut self, callee: Callee, sig: &Sig, args: &[Value]) -> Option<Value> {
        assert_eq!(sig.params.len(), args.len(), "a call's arguments against its signature");
        if self.record {
            let (block, index) = (self.current.0, self.func.blocks[self.current.0 as usize].insts.len() as u32);
            self.func.notes.calls.push(CallNote { block, index, span: self.here, what: self.what.clone() });
        }
        match sig.ret {
            Some((t, _)) => Some(self.push1(Inst::Call(callee, args.to_vec()), t)),
            None => {
                self.push(Inst::Call(callee, args.to_vec()), &[]);
                None
            }
        }
    }

    /// The result and an `I8` overflow flag.
    pub fn overflow(&mut self, op: Ovf, a: Value, b: Value) -> (Value, Value) {
        let t = self.ty(a);
        let r = self.new_value(t);
        let f = self.new_value(Ty::I8);
        self.push(Inst::Overflow(op, a, b), &[r, f]);
        (r, f)
    }

    pub fn func_addr(&mut self, name: &str) -> Value {
        self.site(name);
        self.push1(Inst::FuncAddr(name.to_string()), Ty::I64)
    }

    pub fn data_addr(&mut self, name: &str) -> Value {
        self.push1(Inst::DataAddr(name.to_string()), Ty::I64)
    }

    pub fn splat(&mut self, t: Ty, a: Value) -> Value {
        self.push1(Inst::Splat(a), t)
    }

    pub fn extract_lane(&mut self, a: Value, i: u8) -> Value {
        let Ty::Vec(l, _) = self.ty(a) else { panic!("extract_lane of a scalar") };
        self.push1(Inst::ExtractLane(a, i), l.ty())
    }

    pub fn extract_lane_dyn(&mut self, a: Value, i: Value) -> Value {
        let Ty::Vec(l, _) = self.ty(a) else { panic!("extract_lane_dyn of a scalar") };
        self.push1(Inst::ExtractLaneDyn(a, i), l.ty())
    }

    pub fn reduce(&mut self, op: ReduceOp, a: Value) -> Value {
        let Ty::Vec(l, _) = self.ty(a) else { panic!("reduce of a scalar") };
        self.push1(Inst::Reduce(op, a), l.ty())
    }

    pub fn insert_lane(&mut self, a: Value, i: u8, x: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::InsertLane(a, i, x), t)
    }

    pub fn shift_lanes(&mut self, a: Value, k: i8) -> Value {
        let t = self.ty(a);
        self.push1(Inst::ShiftLanes(a, k), t)
    }

    pub fn vec_all_eq(&mut self, a: Value, b: Value) -> Value {
        self.push1(Inst::VecAllEq(a, b), Ty::I8)
    }

    /// The mask's type: the lane's integer of the same width.
    pub fn fcmp_mask(&mut self, cc: FloatCC, a: Value, b: Value) -> Value {
        let Ty::Vec(l, n) = self.ty(a) else { panic!("fcmp_mask of a scalar") };
        let il = match l {
            Lane::F32 => Lane::I32,
            Lane::F64 => Lane::I64,
            l => l,
        };
        self.push1(Inst::FcmpMask(cc, a, b), Ty::Vec(il, n))
    }

    /// The mask's type: the operands'.
    pub fn icmp_mask(&mut self, cc: IntCC, a: Value, b: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::IcmpMask(cc, a, b), t)
    }

    pub fn bitselect(&mut self, mask: Value, a: Value, b: Value) -> Value {
        let t = self.ty(a);
        self.push1(Inst::Bitselect(mask, a, b), t)
    }

    pub fn prefetch(&mut self, addr: Value) {
        self.push(Inst::Prefetch(addr), &[]);
    }

    pub fn jump(&mut self, b: Block, args: &[Value]) {
        self.terminate(Term::Jump(b, args.to_vec()));
    }

    pub fn brif(&mut self, c: Value, t: Block, targs: &[Value], f: Block, fargs: &[Value]) {
        self.terminate(Term::Brif(c, t, targs.to_vec(), f, fargs.to_vec()));
    }

    pub fn ret(&mut self, v: Option<Value>) {
        self.terminate(Term::Return(v));
    }

    pub fn trap(&mut self) {
        self.terminate(Term::Trap);
    }
}

#[cfg(test)]
mod tests;

/// Interrupt checks in a function (the REPL's snippets, the notebook
/// kernel's cells): at its entry and on each loop's back edge, the
/// 32-bit flag at address `flag` is loaded; when it is set, the function
/// at address `handler` (no arguments, a panic) is called. A recursion
/// and a loop both reach a check.
pub fn add_interrupt_checks(f: &mut Func, flag: i64, handler: i64) {
    fn value(f: &mut Func, t: Ty) -> Value {
        f.value_types.push(t);
        Value(f.value_types.len() as u32 - 1)
    }
    fn succs(t: &Option<Term>) -> Vec<Block> {
        match t {
            Some(Term::Jump(b, _)) => vec![*b],
            Some(Term::Brif(_, a, _, b, _)) => vec![*a, *b],
            _ => vec![],
        }
    }
    // a check block: params like `target`'s, the flag tested, the
    // handler called when it is set, then on to `target`
    fn check(f: &mut Func, target: Block, types: &[Ty], flag: i64, handler: i64) -> Block {
        let params: Vec<Value> = types.iter().map(|t| value(f, *t)).collect();
        let slow_params: Vec<Value> = types.iter().map(|t| value(f, *t)).collect();
        let addr = value(f, Ty::I64);
        let set = value(f, Ty::I32);
        let h = value(f, Ty::I64);
        let c = Block(f.blocks.len() as u32);
        let slow = Block(c.0 + 1);
        f.blocks.push(BlockData {
            params: params.clone(),
            insts: vec![
                InstData { results: vec![addr], inst: Inst::Iconst(flag) },
                InstData { results: vec![set], inst: Inst::Load { addr, offset: 0, region: 0 } },
            ],
            term: Some(Term::Brif(set, slow, params.clone(), target, params)),
        });
        f.blocks.push(BlockData {
            params: slow_params.clone(),
            insts: vec![
                InstData { results: vec![h], inst: Inst::Iconst(handler) },
                InstData { results: vec![], inst: Inst::Call(Callee::Indirect(h, Sig::new(&[], None)), vec![]) },
            ],
            term: Some(Term::Jump(target, slow_params)),
        });
        c
    }
    // the back edges: to a block on the depth-first path
    let n = f.blocks.len();
    let mut state = vec![0u8; n]; // 0 new, 1 on the path, 2 done
    let mut back: Vec<(usize, Block)> = Vec::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some((b, i)) = stack.pop() {
        let ss = succs(&f.blocks[b].term);
        if i < ss.len() {
            stack.push((b, i + 1));
            let s = ss[i].0 as usize;
            match state[s] {
                0 => {
                    state[s] = 1;
                    stack.push((s, 0));
                }
                1 => back.push((b, ss[i])),
                _ => {}
            }
        } else {
            state[b] = 2;
        }
    }
    back.sort_by_key(|(b, h)| (*b, h.0));
    back.dedup();
    for (b, h) in back {
        let types: Vec<Ty> = f.blocks[h.0 as usize].params.iter().map(|v| f.ty(*v)).collect();
        let c = check(f, h, &types, flag, handler);
        match &mut f.blocks[b].term {
            Some(Term::Jump(t, _)) if *t == h => *t = c,
            Some(Term::Brif(_, t, _, e, _)) => {
                if *t == h {
                    *t = c;
                }
                if *e == h {
                    *e = c;
                }
            }
            _ => {}
        }
    }
    // the entry: a check, then its code in a block of its own; the
    // blocks keep their order (a translator emits them in order: a value
    // is defined before the blocks after it use it): the entry, its
    // check, the check's call, its code, then the others
    let shift = |b: &mut Block| {
        if b.0 > 0 {
            b.0 += 3;
        }
    };
    for bd in &mut f.blocks {
        match &mut bd.term {
            Some(Term::Jump(t, _)) => shift(t),
            Some(Term::Brif(_, t, _, e, _)) => {
                shift(t);
                shift(e);
            }
            _ => {}
        }
    }
    let entry = BlockData { params: vec![], insts: std::mem::take(&mut f.blocks[0].insts), term: f.blocks[0].term.take() };
    let c = check(f, Block(3), &[], flag, handler);
    let slow = f.blocks.pop().unwrap();
    let mut cb = f.blocks.pop().unwrap();
    // the check's branch targets: its call (block 2), the code (block 3)
    if let Some(Term::Brif(_, t, _, _, _)) = &mut cb.term {
        *t = Block(2);
    }
    debug_assert_eq!(c.0 as usize, f.blocks.len());
    f.blocks[0].term = Some(Term::Jump(Block(1), vec![]));
    f.blocks.splice(1..1, [cb, slow, entry]);
}

/// The values an instruction reads.
pub fn inst_operands(i: &Inst) -> Vec<Value> {
    match i {
        Inst::Iconst(_) | Inst::Fconst(_) | Inst::StackAddr(..) | Inst::UseVar(_) | Inst::FuncAddr(_) | Inst::DataAddr(_) => vec![],
        Inst::Int(_, a, b) | Inst::Float(_, a, b) | Inst::Icmp(_, a, b) | Inst::Fcmp(_, a, b) | Inst::Overflow(_, a, b) => vec![*a, *b],
        Inst::VecAllEq(a, b) | Inst::FcmpMask(_, a, b) | Inst::IcmpMask(_, a, b) | Inst::ExtractLaneDyn(a, b) | Inst::InsertLane(a, _, b) => vec![*a, *b],
        Inst::Un(_, a) | Inst::Conv(_, a) | Inst::Splat(a) | Inst::ExtractLane(a, _) | Inst::Reduce(_, a) | Inst::ShiftLanes(a, _) | Inst::Prefetch(a) => vec![*a],
        Inst::Select(a, b, c) | Inst::Bitselect(a, b, c) => vec![*a, *b, *c],
        Inst::Load { addr, .. } => vec![*addr],
        Inst::Store { value, addr, .. } => vec![*value, *addr],
        Inst::DefVar(_, v) => vec![*v],
        Inst::Call(c, args) => {
            let mut v = args.clone();
            if let Callee::Indirect(f, _) = c {
                v.push(*f);
            }
            v
        }
    }
}

/// A global's memory word: a REPL session's cell (its address) or a
/// compiled program's module data (`pat_g_*`), and the word's offset.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Home {
    Cell(i64),
    Data(String),
}

/// Globals kept in registers through the loops that use them: a scalar
/// global's words ({bits, set}: a REPL session's cell, `cells`, or a
/// compiled program's module data) read and written in a loop that calls
/// nothing (but the panics' calls, a block that ends in a trap, and the
/// interrupt `handler`) become a variable of the function: loaded at its
/// entry, stored before each call and each return, loaded again after
/// each call. The memory holds the global's value whenever other code can
/// read it (a callee, a panic's report, the notebook after an
/// interrupt); a loop over a global runs at a local's speed.
pub fn promote_globals(f: &mut Func, cells: &std::collections::HashSet<i64>, handler: Option<i64>) {
    use std::collections::{HashMap, HashSet};
    // the address values, by home
    let mut home_of: HashMap<Value, Home> = HashMap::new();
    let mut consts: HashMap<Value, i64> = HashMap::new();
    for b in &f.blocks {
        for i in &b.insts {
            match &i.inst {
                Inst::Iconst(a) if cells.contains(a) => {
                    home_of.insert(i.results[0], Home::Cell(*a));
                }
                Inst::DataAddr(n) if n.starts_with("pat_g_") => {
                    home_of.insert(i.results[0], Home::Data(n.clone()));
                }
                Inst::Iconst(a) => {
                    consts.insert(i.results[0], *a);
                }
                _ => {}
            }
        }
    }
    if home_of.is_empty() {
        return;
    }
    // each word's type; a home used otherwise than by loads and stores
    // of its words, or at two types, stays in memory
    let mut word_ty: HashMap<(Home, i32), Ty> = HashMap::new();
    let mut bad: HashSet<Home> = HashSet::new();
    let mut accessed_in: HashMap<Home, HashSet<usize>> = HashMap::new();
    for (bi, b) in f.blocks.iter().enumerate() {
        for i in &b.insts {
            let (addr_use, word) = match &i.inst {
                Inst::Load { addr, offset, .. } => (Some(*addr), Some((*offset, f.ty(i.results[0])))),
                Inst::Store { value, addr, offset, .. } => {
                    if let Some(h) = home_of.get(value) {
                        bad.insert(h.clone());
                    }
                    (Some(*addr), Some((*offset, f.ty(*value))))
                }
                _ => (None, None),
            };
            if let (Some(a), Some((off, ty))) = (addr_use, word) {
                if let Some(h) = home_of.get(&a) {
                    if (off != 0 && off != 8) || *word_ty.entry((h.clone(), off)).or_insert(ty) != ty {
                        bad.insert(h.clone());
                    }
                    accessed_in.entry(h.clone()).or_default().insert(bi);
                }
                continue;
            }
            for v in inst_operands(&i.inst) {
                if let Some(h) = home_of.get(&v) {
                    bad.insert(h.clone());
                }
            }
        }
        let targs: Vec<Value> = match &b.term {
            Some(Term::Jump(_, a)) => a.clone(),
            Some(Term::Brif(c, _, a, _, d)) => std::iter::once(*c).chain(a.iter().copied()).chain(d.iter().copied()).collect(),
            Some(Term::Return(Some(v))) => vec![*v],
            _ => vec![],
        };
        for v in targs {
            if let Some(h) = home_of.get(&v) {
                bad.insert(h.clone());
            }
        }
    }
    // the loops: the strongly connected blocks (Tarjan, iterative)
    let n = f.blocks.len();
    let succs: Vec<Vec<usize>> = f
        .blocks
        .iter()
        .map(|b| match &b.term {
            Some(Term::Jump(t, _)) => vec![t.0 as usize],
            Some(Term::Brif(_, t, _, e, _)) => vec![t.0 as usize, e.0 as usize],
            _ => vec![],
        })
        .collect();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on = vec![false; n];
    let mut comp = vec![usize::MAX; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut next = 0usize;
    let mut ncomp = 0usize;
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on[root] = true;
        while let Some(&mut (v, ref mut k)) = work.last_mut() {
            if *k < succs[v].len() {
                let w = succs[v][*k];
                *k += 1;
                if index[w] == usize::MAX {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w);
                    on[w] = true;
                    work.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                work.pop();
                if let Some(&(u, _)) = work.last() {
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    while let Some(w) = stack.pop() {
                        on[w] = false;
                        comp[w] = ncomp;
                        if w == v {
                            break;
                        }
                    }
                    ncomp += 1;
                }
            }
        }
    }
    let mut size = vec![0usize; ncomp];
    for b in 0..n {
        size[comp[b]] += 1;
    }
    let in_loop = |b: usize| size[comp[b]] > 1 || succs[b].contains(&b);
    // a loop calls something (a block ending in a trap, or calling only
    // the interrupt handler, is cold)
    let mut calling = vec![false; ncomp];
    for (bi, b) in f.blocks.iter().enumerate() {
        if matches!(b.term, Some(Term::Trap)) {
            continue;
        }
        for i in &b.insts {
            if let Inst::Call(c, _) = &i.inst {
                let cold = matches!(c, Callee::Indirect(v, _) if handler.is_some() && consts.get(v).copied() == handler);
                if !cold {
                    calling[comp[bi]] = true;
                }
            }
        }
    }
    // the homes worth a variable: used in a loop that calls nothing
    let mut homes: Vec<Home> = accessed_in
        .iter()
        .filter(|(h, bs)| !bad.contains(h) && bs.iter().any(|&b| in_loop(b) && !calling[comp[b]]))
        .map(|(h, _)| h.clone())
        .collect();
    homes.sort_by_key(|h| format!("{:?}", h));
    if homes.is_empty() {
        return;
    }
    // a variable per word
    let mut words: Vec<(Home, i32, Ty, Var)> = Vec::new();
    let mut var_of: HashMap<(Home, i32), Var> = HashMap::new();
    for h in &homes {
        for off in [0, 8] {
            if let Some(&ty) = word_ty.get(&(h.clone(), off)) {
                let v = Var(f.var_types.len() as u32);
                f.var_types.push(ty);
                words.push((h.clone(), off, ty, v));
                var_of.insert((h.clone(), off), v);
            }
        }
    }
    fn new_value(f: &mut Func, t: Ty) -> Value {
        f.value_types.push(t);
        Value(f.value_types.len() as u32 - 1)
    }
    // each word's address, then a load into its variable, or a store of it
    fn moves(f: &mut Func, words: &[(Home, i32, Ty, Var)], load: bool) -> Vec<InstData> {
        let mut out = Vec::new();
        for (h, off, ty, var) in words {
            let a = new_value(f, Ty::I64);
            let x = new_value(f, *ty);
            out.push(InstData {
                results: vec![a],
                inst: match h {
                    Home::Cell(c) => Inst::Iconst(*c),
                    Home::Data(n) => Inst::DataAddr(n.clone()),
                },
            });
            if load {
                out.push(InstData { results: vec![x], inst: Inst::Load { addr: a, offset: *off, region: 0 } });
                out.push(InstData { results: vec![], inst: Inst::DefVar(*var, x) });
            } else {
                out.push(InstData { results: vec![x], inst: Inst::UseVar(*var) });
                out.push(InstData { results: vec![], inst: Inst::Store { value: x, addr: a, offset: *off, region: 0 } });
            }
        }
        out
    }
    for bi in 0..n {
        let insts = std::mem::take(&mut f.blocks[bi].insts);
        let mut out: Vec<InstData> = Vec::with_capacity(insts.len());
        if bi == 0 {
            out.extend(moves(f, &words, true));
        }
        for i in insts {
            match &i.inst {
                Inst::Load { addr, offset, .. } if home_of.get(addr).map_or(false, |h| var_of.contains_key(&(h.clone(), *offset))) => {
                    let var = var_of[&(home_of[addr].clone(), *offset)];
                    out.push(InstData { results: i.results.clone(), inst: Inst::UseVar(var) });
                }
                Inst::Store { value, addr, offset, .. } if home_of.get(addr).map_or(false, |h| var_of.contains_key(&(h.clone(), *offset))) => {
                    let var = var_of[&(home_of[addr].clone(), *offset)];
                    out.push(InstData { results: vec![], inst: Inst::DefVar(var, *value) });
                }
                Inst::Call(..) => {
                    out.extend(moves(f, &words, false));
                    out.push(i);
                    out.extend(moves(f, &words, true));
                }
                _ => out.push(i),
            }
        }
        if matches!(f.blocks[bi].term, Some(Term::Return(_))) {
            out.extend(moves(f, &words, false));
        }
        f.blocks[bi].insts = out;
    }
}
