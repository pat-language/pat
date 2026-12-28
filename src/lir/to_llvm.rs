//! LIR → LLVM IR text. A variable is an `alloca` (mem2reg promotes it),
//! a block parameter a phi (a conditional branch passing arguments goes
//! through an edge block of its own, so each phi's predecessors are
//! distinct), a pointer an `i64` turned into a `ptr` where it is used.

use super::*;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

/// An LLVM type's spelling.
pub fn ll_ty(t: Ty) -> String {
    match t {
        Ty::I8 => "i8".into(),
        Ty::I16 => "i16".into(),
        Ty::I32 => "i32".into(),
        Ty::I64 => "i64".into(),
        Ty::F32 => "float".into(),
        Ty::F64 => "double".into(),
        Ty::Vec(l, n) => format!("<{} x {}>", n, ll_ty(l.ty())),
    }
}

/// An intrinsic's type suffix (`i64`, `v16i8`, `f64`).
fn suffix(t: Ty) -> String {
    match t {
        Ty::Vec(l, n) => format!("v{}{}", n, suffix(l.ty())),
        Ty::F32 => "f32".into(),
        Ty::F64 => "f64".into(),
        t => format!("i{}", t.bits()),
    }
}

/// An integer comparison's predicate.
fn int_pred(cc: IntCC) -> &'static str {
    match cc {
        IntCC::Eq => "eq",
        IntCC::Ne => "ne",
        IntCC::Slt => "slt",
        IntCC::Sle => "sle",
        IntCC::Sgt => "sgt",
        IntCC::Sge => "sge",
        IntCC::Ult => "ult",
        IntCC::Ule => "ule",
        IntCC::Ugt => "ugt",
        IntCC::Uge => "uge",
    }
}

/// A global's name: `@name`, quoted unless a plain identifier; a
/// character of LLVM's own (the \u{1} of `codegen::own_symbol`) as its code.
fn sym(name: &str) -> String {
    if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$') && !name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("@{}", name)
    } else {
        format!("@\"{}\"", name.replace('\\', "\\5C").replace('"', "\\22").replace('\u{1}', "\\01"))
    }
}

fn ext_attr(e: Ext) -> &'static str {
    match e {
        Ext::None | Ext::Ptr => "",
        Ext::Zero => " zeroext",
        Ext::Sign => " signext",
    }
}

/// A parameter's or result's type at the C ABI: a pointer is `ptr`.
fn abi_ty(t: Ty, e: Ext) -> String {
    if e == Ext::Ptr {
        "ptr".into()
    } else {
        ll_ty(t)
    }
}

fn ret_ty(sig: &Sig) -> String {
    match sig.ret {
        Some((t, e)) => format!("{}{}", ext_attr(e).trim_start().to_string() + if ext_attr(e).is_empty() { "" } else { " " }, abi_ty(t, e)),
        None => "void".into(),
    }
}

fn params_decl(sig: &Sig) -> String {
    sig.params.iter().map(|(t, e)| format!("{}{}", abi_ty(*t, *e), ext_attr(*e))).collect::<Vec<_>>().join(", ")
}

/// A float constant's spelling (LLVM writes a `float` as the double of
/// the same value).
fn float_lit(t: Ty, x: f64) -> String {
    let x = if t == Ty::F32 { x as f32 as f64 } else { x };
    format!("0x{:016X}", x.to_bits())
}

/// The module's text.
pub fn module_text(m: &Module) -> Result<String, String> {
    module_text_for(m, "")
}

/// The module's text, its functions carrying `fn_attrs` (the target's
/// function attributes as clang writes them: `"target-cpu"="..."
/// "target-features"="..."`; none when empty).
pub fn module_text_for(m: &Module, fn_attrs: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut intrinsics: BTreeSet<String> = BTreeSet::new();
    for d in &m.data {
        let (ty, init) = match &d.init {
            Init::Bytes(b) if d.external => (format!("[{} x i8]", b.len()), String::new()),
            Init::Bytes(b) => (format!("[{} x i8]", b.len()), format!("c\"{}\"", b.iter().map(|b| format!("\\{:02X}", b)).collect::<String>())),
            Init::Zeros(n) => (format!("[{} x i8]", n), "zeroinitializer".to_string()),
            Init::Address(n) => ("i64".to_string(), format!("ptrtoint (ptr {} to i64)", sym(n))),
        };
        if d.external {
            let _ = writeln!(out, "{} = external {} {}, align {}", sym(&d.name), if d.writable { "global" } else { "constant" }, ty, d.align);
            continue;
        }
        let _ = writeln!(
            out,
            "{} = {}{} {} {}, align {}",
            sym(&d.name),
            if d.export { "" } else { "internal " },
            if d.writable { "global" } else { "constant" },
            ty,
            init,
            d.align
        );
    }
    for (name, sig) in &m.externs {
        if m.funcs.iter().any(|f| &f.name == name) {
            continue;
        }
        // the runtime's functions that touch no memory (the none box is a
        // static): LLVM may move and merge their calls
        let pure = if PURE_RUNTIME.contains(&name.as_str()) || crate::num::is_pure_math_symbol(name) {
            " memory(none) nounwind willreturn"
        } else if READ_RUNTIME.contains(&name.as_str()) {
            " memory(read)"
        } else {
            ""
        };
        let _ = writeln!(out, "declare {} {}({}){}", ret_ty(sig), sym(name), params_decl(sig), pure);
    }
    for f in &m.funcs {
        let defs = f.blocks.iter().flat_map(|b| &b.insts).filter_map(|d| d.results.first().map(|r| (*r, d.inst.clone()))).collect();
        FnText { m, f, out: String::new(), intrinsics: &mut intrinsics, tmp: 0, slot_ptrs: HashMap::new(), defs, target_attrs: !fn_attrs.is_empty() }.emit().map(|s| out.push_str(&s))?;
    }
    if !fn_attrs.is_empty() {
        let _ = writeln!(out, "attributes #0 = {{ {} }}", fn_attrs);
    }
    for d in intrinsics {
        let _ = writeln!(out, "{}", d);
    }
    // std.math's fma: LLVM's intrinsic (one instruction where the target
    // has it), not a call of libm's function
    if m.externs.iter().any(|(n, _)| n == "fma") && !m.funcs.iter().any(|f| f.name == "fma") {
        out = out.replace("declare double @fma(double, double, double)", "declare double @llvm.fma.f64(double, double, double)");
        out = out.replace("@fma(", "@llvm.fma.f64(");
    }
    Ok(out)
}

/// The runtime functions that neither read nor write memory; std.math's C
/// functions are too (num::is_pure_math_symbol: they read only constant
/// tables, set no errno).
const PURE_RUNTIME: &[&str] = &["pat_box_none"];

/// The runtime functions that read memory and write none the caller can
/// see again: a scalar box's payload. Their one write is a panic's (a
/// type-confused box), which does not return to the caller (the process
/// exits, or a task's panic jumps to its boundary). `memory(read)` lets
/// LLVM keep loads across their calls — the slow path of a typed list's
/// element read (`__list_get_slow`, a list holding boxes) no longer
/// pins every load of a loop it sits in. Neither `willreturn` nor
/// `nounwind`: no store moves above a call that may not return.
const READ_RUNTIME: &[&str] = &["pat_unbox_float", "pat_unbox_int", "pat_float_to_bits"];

/// The TBAA tree of the memory classes (lir::ALIAS_META, ALIAS_DATA):
/// two sibling scalar types under one root, so an access of one class
/// never aliases one of the other; an access of region 0 carries no tag
/// (it may alias anything).
const TBAA_NODES: &[&str] = &[
    "!9000 = !{!\"pat\"}",
    "!9001 = !{!\"pat.meta\", !9000, i64 0}",
    "!9002 = !{!\"pat.data\", !9000, i64 0}",
    "!9003 = !{!9001, !9001, i64 0}",
    "!9004 = !{!9002, !9002, i64 0}",
];

struct FnText<'a> {
    m: &'a Module,
    f: &'a Func,
    out: String,
    intrinsics: &'a mut BTreeSet<String>,
    tmp: u32,
    /// the values that are a stack slot's address (plus an offset): a
    /// load or store through one is pointer arithmetic on the alloca,
    /// never an integer round trip (which would keep the slot in memory)
    slot_ptrs: HashMap<Value, (u32, i32)>,
    /// each value's defining instruction (block parameters have none)
    defs: HashMap<Value, Inst>,
    /// whether the function carries the module's target attributes (#0)
    target_attrs: bool,
}

impl FnText<'_> {
    /// The `!tbaa` suffix of an access of a memory class ("" for any).
    fn tbaa(&mut self, region: u8) -> String {
        if region == 0 || region == crate::lir::PTR_ELEMENT || region == crate::lir::VOLATILE || region == crate::lir::PTR_PACKED {
            return String::new();
        }
        for n in TBAA_NODES {
            self.intrinsics.insert(n.to_string());
        }
        format!(", !tbaa !{}", if region == crate::lir::ALIAS_META { 9003 } else { 9004 })
    }

    /// How an access of type `t` is written: (the word after `load` or
    /// `store`, what follows the address).
    ///
    /// In a module of natural alignment a program's own `ptr[T]` access is
    /// also `atomic ... monotonic`: the processor's plain load or store,
    /// which LLVM neither narrows (`p[0] & 255` to a byte's load), nor
    /// joins with its neighbour, nor splits. A plain access it may.
    ///
    /// A volatile access is LLVM's: neither removed, repeated, split nor
    /// joined, and in order with the others and the calls.
    fn access(&self, t: Ty, region: u8) -> (&'static str, String) {
        if region == crate::lir::VOLATILE {
            return (" volatile", format!(", align {}", t.natural_align()));
        }
        if !self.m.natural || region == crate::lir::PTR_PACKED {
            return ("", ", align 1".to_string());
        }
        let align = format!(", align {}", t.natural_align());
        if region == crate::lir::PTR_ELEMENT && !matches!(t, Ty::Vec(..)) {
            return (" atomic", format!(" monotonic{}", align));
        }
        ("", align)
    }

    fn v(&self, v: Value) -> String {
        format!("%v{}", v.0)
    }

    fn t(&self, v: Value) -> String {
        ll_ty(self.f.ty(v))
    }

    /// `T %v`.
    fn tv(&self, v: Value) -> String {
        format!("{} {}", self.t(v), self.v(v))
    }

    fn tmp(&mut self) -> String {
        self.tmp += 1;
        format!("%t{}", self.tmp)
    }

    fn line(&mut self, s: String) {
        self.out.push_str("  ");
        self.out.push_str(&s);
        self.out.push('\n');
    }

    fn intrinsic(&mut self, decl: String) {
        self.intrinsics.insert(decl);
    }

    /// `ptr` of an address plus an offset.
    fn ptr(&mut self, addr: Value, offset: i32) -> String {
        if let Some((slot, base)) = self.slot_ptrs.get(&addr).copied() {
            let p = self.tmp();
            self.line(format!("{} = getelementptr i8, ptr %slot{}, i64 {}", p, slot, base as i64 + offset as i64));
            return p;
        }
        // `base + index`: a getelementptr on the base, so LLVM's loop
        // analysis follows the address (an integer turned into a pointer
        // hides it: no vectorization, no runtime alias checks)
        if let Some(Inst::Int(IntOp::Add, a, b)) = self.defs.get(&addr) {
            let (base, index) = if self.is_index(*a) && !self.is_index(*b) { (*b, *a) } else { (*a, *b) };
            let bp = self.tmp();
            self.line(format!("{} = inttoptr i64 {} to ptr", bp, self.v(base)));
            let p = self.tmp();
            self.line(format!("{} = getelementptr i8, ptr {}, i64 {}", p, bp, self.v(index)));
            if offset == 0 {
                return p;
            }
            let q = self.tmp();
            self.line(format!("{} = getelementptr i8, ptr {}, i64 {}", q, p, offset));
            return q;
        }
        let a = if offset != 0 {
            let s = self.tmp();
            self.line(format!("{} = add i64 {}, {}", s, self.v(addr), offset));
            s
        } else {
            self.v(addr)
        };
        let p = self.tmp();
        self.line(format!("{} = inttoptr i64 {} to ptr", p, a));
        p
    }

    /// Does a value look like an index rather than an address (a shift,
    /// a product, a constant)?
    fn is_index(&self, v: Value) -> bool {
        matches!(self.defs.get(&v), Some(Inst::Int(IntOp::Shl | IntOp::Mul, _, _) | Inst::Iconst(_)))
    }

    /// A condition (an integer of any width: nonzero) as an `i1`.
    fn cond(&mut self, c: Value) -> String {
        let s = self.tmp();
        self.line(format!("{} = icmp ne {}, 0", s, self.tv(c)));
        s
    }

    /// The value of an `Iconst` (None for anything else).
    fn const_of(&self, v: Value) -> Option<i64> {
        self.f.blocks.iter().flat_map(|b| &b.insts).find(|d| d.results.first() == Some(&v)).and_then(|d| match d.inst {
            Inst::Iconst(x) => Some(x),
            _ => None,
        })
    }

    /// A vector constant of one value in every lane.
    fn vec_const(t: Ty, x: &str) -> String {
        let Ty::Vec(l, n) = t else { unreachable!() };
        let lane = ll_ty(l.ty());
        format!("<{}>", (0..n).map(|_| format!("{} {}", lane, x)).collect::<Vec<_>>().join(", "))
    }

    /// The edge label of a branch to `target` passing arguments.
    fn emit(mut self) -> Result<String, String> {
        let f = self.f;
        // a pointer parameter (the C ABI's) comes in as `ptr %pN`, an i64
        // to the body
        let params: Vec<String> = f.blocks[0].params.iter().zip(&f.sig.params).map(|(v, (t, e))| if *e == Ext::Ptr { format!("ptr %p{}", v.0) } else { format!("{}{} {}", ll_ty(*t), ext_attr(*e), self.v(*v)) }).collect();
        let link = if f.linkage == Linkage::Local { "internal " } else { "" };
        // an inlining candidate (the runtime library's operations): inlined
        // into every caller, as the Cranelift translator does
        let attrs = if f.inline { " alwaysinline" } else { "" };
        // the target's attributes (the group the module's text ends with)
        let target = if self.target_attrs { " #0" } else { "" };
        let mut head = format!("define {}{} {}({}){}{} {{\nentry:\n", link, ret_ty(&f.sig), sym(&f.name), params.join(", "), attrs, target);
        for (v, (_, e)) in f.blocks[0].params.iter().zip(&f.sig.params) {
            if *e == Ext::Ptr {
                let _ = writeln!(head, "  {} = ptrtoint ptr %p{} to i64", self.v(*v), v.0);
            }
        }
        for (i, t) in f.var_types.iter().enumerate() {
            let _ = writeln!(head, "  %var{} = alloca {}", i, ll_ty(*t));
        }
        for (i, (size, align)) in f.slots.iter().enumerate() {
            let _ = writeln!(head, "  %slot{} = alloca [{} x i8], align {}", i, size, align);
        }
        head.push_str("  br label %b0\n");
        // each block's incoming arguments: (predecessor label, values)
        let mut incoming: HashMap<u32, Vec<(String, Vec<Value>)>> = HashMap::new();
        let mut edges: Vec<(String, Block)> = Vec::new();
        for (i, b) in f.blocks.iter().enumerate() {
            match &b.term {
                Some(Term::Jump(t, args)) => incoming.entry(t.0).or_default().push((format!("b{}", i), args.clone())),
                Some(Term::Brif(_, t, ta, e, ea)) => {
                    for (k, (to, args)) in [(t, ta), (e, ea)].into_iter().enumerate() {
                        if !f.blocks[to.0 as usize].params.is_empty() {
                            let edge = format!("b{}e{}", i, k);
                            incoming.entry(to.0).or_default().push((edge.clone(), args.clone()));
                            edges.push((edge, *to));
                        }
                    }
                }
                _ => {}
            }
        }
        if incoming.contains_key(&0) {
            return Err(format!("{}: a branch to the entry block", f.name));
        }
        for (i, b) in f.blocks.iter().enumerate() {
            let _ = writeln!(self.out, "b{}:", i);
            if i > 0 {
                for (k, p) in b.params.iter().enumerate() {
                    let ins: Vec<String> = incoming.get(&(i as u32)).map(|v| v.iter().map(|(l, args)| format!("[ {}, %{} ]", self.v(args[k]), l)).collect()).unwrap_or_default();
                    let line = format!("{} = phi {} {}", self.v(*p), self.t(*p), ins.join(", "));
                    self.line(line);
                }
            }
            for d in &b.insts {
                self.inst(d)?;
            }
            match &b.term {
                Some(t) => self.term(i, t),
                None => return Err(format!("{}: block {} has no terminator", f.name, i)),
            }
        }
        for (edge, to) in edges {
            let _ = writeln!(self.out, "{}:\n  br label %b{}", edge, to.0);
        }
        self.out.push_str("}\n\n");
        Ok(head + &self.out)
    }

    fn term(&mut self, i: usize, t: &Term) {
        let f = self.f;
        match t {
            Term::Jump(b, _) => self.line(format!("br label %b{}", b.0)),
            Term::Brif(c, t, _, e, _) => {
                let c = self.cond(*c);
                let label = |k: usize, to: &Block| if f.blocks[to.0 as usize].params.is_empty() { format!("b{}", to.0) } else { format!("b{}e{}", i, k) };
                self.line(format!("br i1 {}, label %{}, label %{}", c, label(0, t), label(1, e)));
            }
            Term::Return(Some(v)) => {
                if matches!(f.sig.ret, Some((_, Ext::Ptr))) {
                    let p = self.tmp();
                    self.line(format!("{} = inttoptr i64 {} to ptr", p, self.v(*v)));
                    self.line(format!("ret ptr {}", p));
                } else {
                    self.line(format!("ret {}", self.tv(*v)));
                }
            }
            Term::Return(None) => self.line("ret void".to_string()),
            Term::Trap => {
                self.intrinsic("declare void @llvm.trap()".into());
                self.line("call void @llvm.trap()".to_string());
                self.line("unreachable".to_string());
            }
        }
    }

    fn inst(&mut self, d: &InstData) -> Result<(), String> {
        let r = |k: usize| d.results[k];
        match &d.inst {
            Inst::Iconst(x) => {
                let t = self.f.ty(r(0));
                let x = match t {
                    Ty::I8 => *x as i8 as i64,
                    Ty::I16 => *x as i16 as i64,
                    Ty::I32 => *x as i32 as i64,
                    _ => *x,
                };
                self.line(format!("{} = add {} 0, {}", self.v(r(0)), ll_ty(t), x));
            }
            Inst::Fconst(x) => {
                let t = self.f.ty(r(0));
                // -0.0 + x is x for every x, -0.0 included
                self.line(format!("{} = fadd {} -0.0, {}", self.v(r(0)), ll_ty(t), float_lit(t, *x)));
            }
            Inst::Int(op, a, b) => {
                let t = self.f.ty(*a);
                let plain = match op {
                    IntOp::Add => Some("add"),
                    IntOp::Sub => Some("sub"),
                    IntOp::Mul => Some("mul"),
                    IntOp::SDiv => Some("sdiv"),
                    IntOp::UDiv => Some("udiv"),
                    IntOp::SRem => Some("srem"),
                    IntOp::URem => Some("urem"),
                    IntOp::And => Some("and"),
                    IntOp::Or => Some("or"),
                    IntOp::Xor => Some("xor"),
                    IntOp::Shl => Some("shl"),
                    IntOp::SShr => Some("ashr"),
                    IntOp::UShr => Some("lshr"),
                    _ => None,
                };
                match plain {
                    // a one-lane vector's division as its lane's, in the IR:
                    // LLVM's wasm32 backend (LLVM 21 to 23) lowers a signed
                    // `<1 x i8>` or `<1 x i16>` division as an unsigned one
                    // of the zero-extended lanes (32681 / -6 gave 0); wider
                    // vectors, and the scalar, divide signed
                    Some(o) if matches!(t, Ty::Vec(_, 1)) && matches!(op, IntOp::SDiv | IntOp::UDiv | IntOp::SRem | IntOp::URem) => {
                        let Ty::Vec(l, n) = t else { unreachable!() };
                        let (lt, vt) = (ll_ty(l.ty()), ll_ty(t));
                        let mut acc = "poison".to_string();
                        for i in 0..n {
                            let (x, y, q) = (self.tmp(), self.tmp(), self.tmp());
                            self.line(format!("{} = extractelement {}, i32 {}", x, self.tv(*a), i));
                            self.line(format!("{} = extractelement {}, i32 {}", y, self.tv(*b), i));
                            self.line(format!("{} = {} {} {}, {}", q, o, lt, x, y));
                            let dst = if i + 1 == n { self.v(r(0)) } else { self.tmp() };
                            self.line(format!("{} = insertelement {} {}, {} {}, i32 {}", dst, vt, acc, lt, q, i));
                            acc = dst;
                        }
                    }
                    Some(o) => self.line(format!("{} = {} {}, {}", self.v(r(0)), o, self.tv(*a), self.v(*b))),
                    // a rotation: a funnel shift of the value with itself
                    // (its count modulo the width)
                    // the high half of the product: at twice the width,
                    // shifted down (one multiply-high instruction)
                    None if matches!(op, IntOp::UMulHi | IntOp::SMulHi) => {
                        let lt = ll_ty(t);
                        let wide = match t {
                            Ty::Vec(l, n) => format!("<{} x i{}>", n, 2 * l.ty().bits()),
                            _ => format!("i{}", 2 * t.bits()),
                        };
                        let lane = match t {
                            Ty::Vec(l, _) => l.ty().bits(),
                            _ => t.bits(),
                        };
                        let shift = match t {
                            Ty::Vec(_, n) => format!("<{}>", vec![format!("{} {}", wide.split(" x ").nth(1).unwrap().trim_end_matches('>'), lane); n as usize].join(", ")),
                            _ => lane.to_string(),
                        };
                        let ext = if *op == IntOp::UMulHi { "zext" } else { "sext" };
                        let (xa, xb, p, h) = (self.tmp(), self.tmp(), self.tmp(), self.tmp());
                        self.line(format!("{} = {} {} to {}", xa, ext, self.tv(*a), wide));
                        self.line(format!("{} = {} {} to {}", xb, ext, self.tv(*b), wide));
                        self.line(format!("{} = mul {} {}, {}", p, wide, xa, xb));
                        self.line(format!("{} = lshr {} {}, {}", h, wide, p, shift));
                        self.line(format!("{} = trunc {} {} to {}", self.v(r(0)), wide, h, lt));
                    }
                    None if matches!(op, IntOp::Rotl | IntOp::Rotr) => {
                        let (lt, s) = (ll_ty(t), suffix(t));
                        let f = if *op == IntOp::Rotl { "fshl" } else { "fshr" };
                        self.intrinsic(format!("declare {} @llvm.{}.{}({}, {}, {})", lt, f, s, lt, lt, lt));
                        self.line(format!("{} = call {} @llvm.{}.{}({}, {}, {})", self.v(r(0)), lt, f, s, self.tv(*a), self.tv(*a), self.tv(*b)));
                    }
                    None => {
                        let name = match op {
                            IntOp::SMin => "smin",
                            IntOp::SMax => "smax",
                            IntOp::UMin => "umin",
                            IntOp::UMax => "umax",
                            IntOp::UAddSat => "uadd.sat",
                            IntOp::USubSat => "usub.sat",
                            IntOp::SAddSat => "sadd.sat",
                            _ => "ssub.sat",
                        };
                        let (lt, s) = (ll_ty(t), suffix(t));
                        self.intrinsic(format!("declare {} @llvm.{}.{}({}, {})", lt, name, s, lt, lt));
                        self.line(format!("{} = call {} @llvm.{}.{}({}, {})", self.v(r(0)), lt, name, s, self.tv(*a), self.tv(*b)));
                    }
                }
            }
            Inst::Float(op, a, b) => {
                let o = match op {
                    FloatOp::Add => "fadd",
                    FloatOp::Sub => "fsub",
                    FloatOp::Mul => "fmul",
                    FloatOp::Div => "fdiv",
                };
                self.line(format!("{} = {} {}, {}", self.v(r(0)), o, self.tv(*a), self.v(*b)));
            }
            Inst::Un(op, a) => {
                let t = self.f.ty(*a);
                let (lt, s) = (ll_ty(t), suffix(t));
                let zero = if t.is_vec() { "zeroinitializer".to_string() } else { "0".to_string() };
                match op {
                    UnOp::Neg => self.line(format!("{} = sub {} {}, {}", self.v(r(0)), lt, zero, self.v(*a))),
                    UnOp::Not => {
                        let ones = if t.is_vec() { Self::vec_const(t, "-1") } else { "-1".to_string() };
                        self.line(format!("{} = xor {}, {}", self.v(r(0)), self.tv(*a), ones));
                    }
                    UnOp::FNeg => self.line(format!("{} = fneg {}", self.v(r(0)), self.tv(*a))),
                    UnOp::Ctz | UnOp::Clz => {
                        let n = if *op == UnOp::Ctz { "cttz" } else { "ctlz" };
                        self.intrinsic(format!("declare {} @llvm.{}.{}({}, i1)", lt, n, s, lt));
                        self.line(format!("{} = call {} @llvm.{}.{}({}, i1 false)", self.v(r(0)), lt, n, s, self.tv(*a)));
                    }
                    _ => {
                        let n = match op {
                            UnOp::FAbs => "fabs",
                            UnOp::Sqrt => "sqrt",
                            UnOp::Floor => "floor",
                            UnOp::Ceil => "ceil",
                            UnOp::Trunc => "trunc",
                            UnOp::Bswap => "bswap",
                            _ => "ctpop",
                        };
                        self.intrinsic(format!("declare {} @llvm.{}.{}({})", lt, n, s, lt));
                        self.line(format!("{} = call {} @llvm.{}.{}({})", self.v(r(0)), lt, n, s, self.tv(*a)));
                    }
                }
            }
            Inst::Icmp(cc, a, b) => {
                let c = self.tmp();
                self.line(format!("{} = icmp {} {}, {}", c, int_pred(*cc), self.tv(*a), self.v(*b)));
                self.line(format!("{} = zext i1 {} to i8", self.v(r(0)), c));
            }
            Inst::Fcmp(cc, a, b) => {
                let p = match cc {
                    FloatCC::Eq => "oeq",
                    FloatCC::Ne => "une",
                    FloatCC::Uno => "uno",
                    FloatCC::Lt => "olt",
                    FloatCC::Le => "ole",
                    FloatCC::Gt => "ogt",
                    FloatCC::Ge => "oge",
                };
                let c = self.tmp();
                self.line(format!("{} = fcmp {} {}, {}", c, p, self.tv(*a), self.v(*b)));
                self.line(format!("{} = zext i1 {} to i8", self.v(r(0)), c));
            }
            Inst::Select(c, a, b) => {
                let c = self.cond(*c);
                self.line(format!("{} = select i1 {}, {}, {}", self.v(r(0)), c, self.tv(*a), self.tv(*b)));
            }
            Inst::Conv(op, a) => {
                let o = match op {
                    Conv::Uextend => "zext",
                    Conv::Sextend => "sext",
                    Conv::Ireduce => "trunc",
                    Conv::Fpromote => "fpext",
                    Conv::Fdemote => "fptrunc",
                    Conv::SintToFloat => "sitofp",
                    Conv::UintToFloat => "uitofp",
                    Conv::FloatToSint => "fptosi",
                    Conv::FloatToUint => "fptoui",
                    Conv::Bitcast => "bitcast",
                };
                self.line(format!("{} = {} {} to {}", self.v(r(0)), o, self.tv(*a), self.t(r(0))));
            }
            Inst::Load { addr, offset, region } => {
                let p = self.ptr(*addr, *offset);
                let tag = self.tbaa(*region);
                let (atomic, align) = self.access(self.f.ty(r(0)), *region);
                self.line(format!("{} = load{} {}, ptr {}{}{}", self.v(r(0)), atomic, self.t(r(0)), p, align, tag));
            }
            Inst::Store { value, addr, offset, region } => {
                let p = self.ptr(*addr, *offset);
                let tag = self.tbaa(*region);
                let (atomic, align) = self.access(self.f.ty(*value), *region);
                self.line(format!("store{} {}, ptr {}{}{}", atomic, self.tv(*value), p, align, tag));
            }
            Inst::StackAddr(s, offset) => {
                let a = self.tmp();
                self.line(format!("{} = ptrtoint ptr %slot{} to i64", a, s.0));
                self.line(format!("{} = add i64 {}, {}", self.v(r(0)), a, offset));
                self.slot_ptrs.insert(r(0), (s.0, *offset));
            }
            // an address plus a constant: still the slot's
            Inst::Int(IntOp::Add, a, b) if self.slot_ptrs.contains_key(a) && self.const_of(*b).is_some() => {
                let (slot, base) = self.slot_ptrs[a];
                let k = self.const_of(*b).unwrap();
                self.line(format!("{} = add i64 {}, {}", self.v(r(0)), self.v(*a), self.v(*b)));
                self.slot_ptrs.insert(r(0), (slot, base.wrapping_add(k as i32)));
            }
            Inst::UseVar(var) => self.line(format!("{} = load {}, ptr %var{}", self.v(r(0)), self.t(r(0)), var.0)),
            Inst::DefVar(var, v) => self.line(format!("store {}, ptr %var{}", self.tv(*v), var.0)),
            Inst::Call(callee, args) => {
                let (target, sig) = match callee {
                    Callee::Direct(n) => (sym(n), self.m.sig_of(n).ok_or_else(|| format!("{}: calls undeclared {}", self.f.name, n))?.clone()),
                    Callee::Indirect(a, sig) => {
                        let p = self.tmp();
                        self.line(format!("{} = inttoptr i64 {} to ptr", p, self.v(*a)));
                        (p, sig.clone())
                    }
                };
                let mut argv = Vec::new();
                for (a, (t, e)) in args.iter().zip(&sig.params) {
                    if *e == Ext::Ptr {
                        let p = self.tmp();
                        self.line(format!("{} = inttoptr i64 {} to ptr", p, self.v(*a)));
                        argv.push(format!("ptr {}", p));
                    } else {
                        argv.push(format!("{}{} {}", ll_ty(*t), ext_attr(*e), self.v(*a)));
                    }
                }
                let call = format!("call {} {}({})", ret_ty(&sig), target, argv.join(", "));
                match d.results.first() {
                    Some(v) if matches!(sig.ret, Some((_, Ext::Ptr))) => {
                        let p = self.tmp();
                        self.line(format!("{} = {}", p, call));
                        self.line(format!("{} = ptrtoint ptr {} to i64", self.v(*v), p));
                    }
                    Some(v) => self.line(format!("{} = {}", self.v(*v), call)),
                    None => self.line(call),
                }
            }
            Inst::Overflow(op, a, b) => {
                let t = self.f.ty(*a);
                let n = match op {
                    Ovf::SAdd => "sadd",
                    Ovf::SSub => "ssub",
                    Ovf::SMul => "smul",
                    Ovf::UAdd => "uadd",
                    Ovf::USub => "usub",
                    Ovf::UMul => "umul",
                };
                let (lt, s) = (ll_ty(t), suffix(t));
                self.intrinsic(format!("declare {{{}, i1}} @llvm.{}.with.overflow.{}({}, {})", lt, n, s, lt, lt));
                let pair = self.tmp();
                self.line(format!("{} = call {{{}, i1}} @llvm.{}.with.overflow.{}({}, {})", pair, lt, n, s, self.tv(*a), self.tv(*b)));
                self.line(format!("{} = extractvalue {{{}, i1}} {}, 0", self.v(r(0)), lt, pair));
                let flag = self.tmp();
                self.line(format!("{} = extractvalue {{{}, i1}} {}, 1", flag, lt, pair));
                self.line(format!("{} = zext i1 {} to i8", self.v(r(1)), flag));
            }
            Inst::FuncAddr(n) | Inst::DataAddr(n) => self.line(format!("{} = ptrtoint ptr {} to i64", self.v(r(0)), sym(n))),
            Inst::Splat(a) => {
                let t = self.f.ty(r(0));
                let Ty::Vec(_, n) = t else { return Err("splat to a scalar".into()) };
                let one = self.tmp();
                self.line(format!("{} = insertelement {} poison, {}, i32 0", one, ll_ty(t), self.tv(*a)));
                self.line(format!("{} = shufflevector {} {}, {} poison, <{} x i32> zeroinitializer", self.v(r(0)), ll_ty(t), one, ll_ty(t), n));
            }
            Inst::ExtractLane(a, i) => self.line(format!("{} = extractelement {}, i32 {}", self.v(r(0)), self.tv(*a), i)),
            Inst::Reduce(op, a) => {
                let t = self.f.ty(*a);
                let lt = self.t(r(0));
                let s = suffix(t);
                let name = match op {
                    ReduceOp::Add => "add",
                    ReduceOp::FAdd => "fadd",
                    ReduceOp::SMin => "smin",
                    ReduceOp::SMax => "smax",
                    ReduceOp::UMin => "umin",
                    ReduceOp::UMax => "umax",
                };
                if *op == ReduceOp::FAdd {
                    // ordered, from -0.0: the lanes added left to right
                    self.intrinsic(format!("declare {} @llvm.vector.reduce.fadd.{}({}, {})", lt, s, lt, ll_ty(t)));
                    self.line(format!("{} = call {} @llvm.vector.reduce.fadd.{}({} -0.0, {})", self.v(r(0)), lt, s, lt, self.tv(*a)));
                } else {
                    self.intrinsic(format!("declare {} @llvm.vector.reduce.{}.{}({})", lt, name, s, ll_ty(t)));
                    self.line(format!("{} = call {} @llvm.vector.reduce.{}.{}({})", self.v(r(0)), lt, name, s, self.tv(*a)));
                }
            }
            Inst::ExtractLaneDyn(a, i) => self.line(format!("{} = extractelement {}, {}", self.v(r(0)), self.tv(*a), self.tv(*i))),
            Inst::InsertLane(a, i, x) => self.line(format!("{} = insertelement {}, {}, i32 {}", self.v(r(0)), self.tv(*a), self.tv(*x), i)),
            Inst::ShiftLanes(a, k) => {
                let t = self.f.ty(*a);
                let Ty::Vec(_, n) = t else { return Err("lane shift of a scalar".into()) };
                // lane j: a[j - k] when that lane exists, else zero (the
                // second vector's lane 0)
                let mask: Vec<String> = (0..n as i32).map(|j| format!("i32 {}", if (0..n as i32).contains(&(j - *k as i32)) { (j - *k as i32) as u32 } else { n as u32 })).collect();
                self.line(format!("{} = shufflevector {}, {} zeroinitializer, <{} x i32> <{}>", self.v(r(0)), self.tv(*a), ll_ty(t), n, mask.join(", ")));
            }
            Inst::VecAllEq(a, b) => {
                let t = self.f.ty(*a);
                let Ty::Vec(l, n) = t else { return Err("lane compare of a scalar".into()) };
                let c = self.tmp();
                let cmp = if l.ty().is_float() { "fcmp oeq" } else { "icmp eq" };
                self.line(format!("{} = {} {}, {}", c, cmp, self.tv(*a), self.v(*b)));
                self.intrinsic(format!("declare i1 @llvm.vector.reduce.and.v{}i1(<{} x i1>)", n, n));
                let all = self.tmp();
                self.line(format!("{} = call i1 @llvm.vector.reduce.and.v{}i1(<{} x i1> {})", all, n, n, c));
                self.line(format!("{} = zext i1 {} to i8", self.v(r(0)), all));
            }
            Inst::FcmpMask(cc, a, b) => {
                let t = self.f.ty(*a);
                let Ty::Vec(_, n) = t else { return Err("lane compare of a scalar".into()) };
                let p = match cc {
                    FloatCC::Eq => "oeq",
                    FloatCC::Ne => "une",
                    FloatCC::Uno => "uno",
                    FloatCC::Lt => "olt",
                    FloatCC::Le => "ole",
                    FloatCC::Gt => "ogt",
                    FloatCC::Ge => "oge",
                };
                let c = self.tmp();
                self.line(format!("{} = fcmp {} {}, {}", c, p, self.tv(*a), self.v(*b)));
                self.line(format!("{} = sext <{} x i1> {} to {}", self.v(r(0)), n, c, self.t(r(0))));
            }
            Inst::IcmpMask(cc, a, b) => {
                let t = self.f.ty(*a);
                let Ty::Vec(_, n) = t else { return Err("lane compare of a scalar".into()) };
                let c = self.tmp();
                self.line(format!("{} = icmp {} {}, {}", c, int_pred(*cc), self.tv(*a), self.v(*b)));
                self.line(format!("{} = sext <{} x i1> {} to {}", self.v(r(0)), n, c, self.t(r(0))));
            }
            Inst::Bitselect(m, a, b) => {
                // (a & m) | (b & ~m), in the mask's integer lanes
                let (mt, t) = (self.t(*m), self.t(*a));
                let ones = Self::vec_const(self.f.ty(*m), "-1");
                let (ai, bi, x, nm, y, o) = (self.tmp(), self.tmp(), self.tmp(), self.tmp(), self.tmp(), self.tmp());
                self.line(format!("{} = bitcast {} to {}", ai, self.tv(*a), mt));
                self.line(format!("{} = bitcast {} to {}", bi, self.tv(*b), mt));
                self.line(format!("{} = and {} {}, {}", x, mt, ai, self.v(*m)));
                self.line(format!("{} = xor {} {}, {}", nm, mt, self.v(*m), ones));
                self.line(format!("{} = and {} {}, {}", y, mt, bi, nm));
                self.line(format!("{} = or {} {}, {}", o, mt, x, y));
                self.line(format!("{} = bitcast {} {} to {}", self.v(r(0)), mt, o, t));
            }
            Inst::Prefetch(addr) => {
                let p = self.ptr(*addr, 0);
                self.intrinsic("declare void @llvm.prefetch.p0(ptr, i32, i32, i32)".into());
                self.line(format!("call void @llvm.prefetch.p0(ptr {}, i32 0, i32 3, i32 1)", p));
            }
        }
        Ok(())
    }
}
