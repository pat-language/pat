//! std.ptr's memory operations in the interpreter (spec/stdlib.md
//! §std.ptr): scalars in real memory at their width, as the compiled
//! modes keep them; a box type's elements, which are interpreter values
//! and not addresses, in a table keyed by their address.
//!
//! What the compiled modes leave undefined the interpreter makes a
//! panic where it can tell: an access through a null pointer, address
//! arithmetic that overflows, and an access through a pointer after a
//! `free` (every copy of the value is null then). A `resize` moves every
//! copy to the new room, and an `own ptr` keeps owning it.

use super::{exception, type_error, InterpResult, Interp, PtrVal, Signal, Value};
use crate::check::Type;
use crate::num::Num;
use std::rc::Rc;

/// What a pointer's elements are: a scalar at its width, or a value of
/// a box type (8 bytes of address space, the value in the table).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PtrElem {
    Int,
    Float,
    Bool,
    Char,
    Num(Num),
    Boxed,
    /// a `ptr[U]` (U's elements): an entry of the table as a box type's,
    /// and its address in memory, which a volatile access reads and writes
    Ptr(&'static PtrElem),
    /// a `simd[T, N]`: N lanes of T packed (T's scalar element, N)
    Simd(SimdLane, u32),
    /// a `@c_layout` class (its bytes): its fields' accesses are made
    /// through pointers of their types (src/c_layout.rs)
    Layout(u32),
}

/// A simd lane's scalar element.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SimdLane {
    Int,
    Float,
    Num(Num),
}

impl SimdLane {
    fn elem(self) -> PtrElem {
        match self {
            SimdLane::Int => PtrElem::Int,
            SimdLane::Float => PtrElem::Float,
            SimdLane::Num(k) => PtrElem::Num(k),
        }
    }
}

impl PtrElem {
    /// The elements of a `ptr[T]`, from its type.
    pub fn of(t: &Type) -> Option<PtrElem> {
        match t {
            Type::Ptr(e) => Some(match &**e {
                Type::Int => PtrElem::Int,
                Type::Float => PtrElem::Float,
                Type::Bool => PtrElem::Bool,
                Type::Char => PtrElem::Char,
                Type::Num(k) => PtrElem::Num(*k),
                Type::Simd(lane, n) => match (&**lane, &**n) {
                    (Type::Int, Type::Const(n)) => PtrElem::Simd(SimdLane::Int, *n as u32),
                    (Type::Float, Type::Const(n)) => PtrElem::Simd(SimdLane::Float, *n as u32),
                    (Type::Num(k), Type::Const(n)) => PtrElem::Simd(SimdLane::Num(*k), *n as u32),
                    _ => PtrElem::Boxed,
                },
                t if crate::codegen::c_layout_size(t).is_some() => PtrElem::Layout(crate::codegen::c_layout_size(t).map_or(0, |(size, _)| size as u32)),
                t @ Type::Ptr(_) => PtrElem::of(t).map_or(PtrElem::Boxed, PtrElem::pointer),
                _ => PtrElem::Boxed,
            }),
            Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => PtrElem::of(x),
            _ => None,
        }
    }

    /// The elements of a pointer to pointers to `self` (one of each kept
    /// for the process: a program has a few).
    pub fn pointer(self) -> PtrElem {
        static KINDS: std::sync::Mutex<Vec<&'static PtrElem>> = std::sync::Mutex::new(Vec::new());
        let mut kinds = KINDS.lock().unwrap_or_else(|e| e.into_inner());
        let known = kinds.iter().find(|k| ***k == self).copied();
        PtrElem::Ptr(known.unwrap_or_else(|| {
            let k: &'static PtrElem = Box::leak(Box::new(self));
            kinds.push(k);
            k
        }))
    }

    pub fn width(self) -> usize {
        match self {
            PtrElem::Num(k) => k.bytes() as usize,
            PtrElem::Simd(lane, n) => lane.elem().width() * n as usize,
            PtrElem::Layout(size) => size as usize,
            _ => 8,
        }
    }
}

extern "C" {
    fn calloc(n: usize, size: usize) -> *mut u8;
    fn realloc(p: *mut u8, size: usize) -> *mut u8;
    fn free(p: *mut u8);
}

fn unknown_elem() -> Signal {
    type_error("the element type of this pointer is not known: annotate it (`var p: ptr[int] = ...`)".to_string())
}

fn null_access() -> Signal {
    Signal::Panic(exception("RuntimeError", "access through a null pointer"))
}

fn out_of_range() -> Signal {
    Signal::Panic(exception("RuntimeError", "pointer arithmetic overflows"))
}

fn out_of_memory() -> Signal {
    Signal::Panic(exception("RuntimeError", "out of memory"))
}

/// The address `i` elements of `width` bytes from `addr` (a negative
/// `i` goes back, as C's `p[-1]` does): an error when it overflows.
fn offset_addr(addr: usize, i: i64, width: usize) -> InterpResult<usize> {
    let at = addr as i128 + i as i128 * width as i128;
    usize::try_from(at).ok().filter(|&a| a != 0).ok_or_else(out_of_range)
}

impl Interp {
    /// A pointer to the elements of type `t` (`alloc` / `ptr_at`'s).
    pub(crate) fn ptr_new(&mut self, t: Option<&Type>, addr: usize) -> InterpResult<Value> {
        let elem = t.and_then(PtrElem::of).ok_or_else(unknown_elem)?;
        Ok(Value::Ptr(PtrVal::new(addr, false, Some(elem))))
    }

    /// `alloc(n)`: room for n elements, zeroed.
    pub(crate) fn ptr_alloc(&mut self, t: Option<&Type>, n: &Value) -> InterpResult<Value> {
        let elem = t.and_then(PtrElem::of).ok_or_else(unknown_elem)?;
        let n = match n {
            Value::Int(n) if *n >= 0 => *n as usize,
            _ => return Err(Signal::Panic(exception("RuntimeError", "alloc: a negative or non-int size"))),
        };
        let p = unsafe { calloc(n.max(1), elem.width()) };
        if p.is_null() {
            return Err(out_of_memory());
        }
        // calloc checked n * width; a box element of the new room is
        // not stored yet, whatever the address held before
        let bytes = n.max(1) * elem.width();
        self.ptr_boxes_purge(p as usize, bytes);
        self.ptr_blocks.insert(p as usize, bytes);
        self.ptr_new(t, p as usize)
    }

    /// `static_alloc`: zeroed memory at an alignment, kept for the process.
    pub(crate) fn ptr_static(&mut self, t: Option<&Type>, bytes: usize, align: usize) -> InterpResult<Value> {
        let layout = std::alloc::Layout::from_size_align(bytes, align).map_err(|_| out_of_memory())?;
        let p = unsafe { std::alloc::alloc_zeroed(layout) };
        if p.is_null() {
            return Err(out_of_memory());
        }
        self.ptr_boxes_purge(p as usize, bytes);
        self.ptr_statics.insert(p as usize);
        self.ptr_new(t, p as usize)
    }

    /// `ptr_of`: a constant table's memory, made at the first call and kept
    /// for the process, as `static_alloc`'s.
    pub(crate) fn ptr_table(&mut self, t: Option<&Type>, name: &str) -> InterpResult<Value> {
        if let Some(a) = self.ptr_tables.get(name) {
            return self.ptr_new(t, *a);
        }
        let bytes = self.tables.get(name).cloned().unwrap_or_default();
        let p = self.ptr_static(t, bytes.len().max(1), 8)?;
        if let Value::Ptr(p) = &p {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.addr() as *mut u8, bytes.len()) };
            self.ptr_tables.insert(name.to_string(), p.addr());
        }
        Ok(p)
    }

    /// The box elements' table entries of a block dropped.
    fn ptr_boxes_purge(&mut self, addr: usize, bytes: usize) {
        let keys: Vec<usize> = self.ptr_boxes.range(addr..addr.saturating_add(bytes)).map(|(k, _)| *k).collect();
        for k in keys {
            self.ptr_boxes.remove(&k);
        }
    }

    fn slot(p: &PtrVal, i: i64) -> InterpResult<(usize, PtrElem)> {
        let elem = p.elem.ok_or_else(unknown_elem)?;
        if p.addr() == 0 {
            return Err(null_access());
        }
        Ok((offset_addr(p.addr(), i, elem.width())?, elem))
    }

    /// The `n` bytes from byte `i` of a pointer, for a copy out of them:
    /// the empty slice for `n <= 0`; a null pointer or an overflowing
    /// range is an error.
    fn ptr_bytes(p: &PtrVal, i: i64, n: i64) -> InterpResult<&'static [u8]> {
        if n <= 0 {
            return Ok(&[]);
        }
        if p.addr() == 0 {
            return Err(null_access());
        }
        let at = offset_addr(p.addr(), i, 1)?;
        at.checked_add(n as usize).ok_or_else(out_of_range)?;
        // SAFETY: as in C, the program promises the n bytes are its
        // memory (spec/stdlib.md §std.ptr); the address is not null and
        // the range does not wrap
        Ok(unsafe { std::slice::from_raw_parts(at as *const u8, n as usize) })
    }

    /// `p[i]` (a box element: a new reference, the table keeps its own);
    /// `p.take(i)` when `take` (the table's is moved out).
    pub(crate) fn ptr_read(&mut self, p: &PtrVal, i: i64, take: bool) -> InterpResult<Value> {
        let (at, elem) = Self::slot(p, i)?;
        if let PtrElem::Simd(lane, n) = elem {
            let w = lane.elem().width();
            let mut lanes = Vec::with_capacity(n as usize);
            for j in 0..n as usize {
                let q = PtrVal::new(at + j * w, false, Some(lane.elem()));
                lanes.push(self.ptr_read(&q, 0, false)?);
            }
            return Ok(Value::Simd(Rc::new(lanes)));
        }
        let a = at as *const u8;
        Ok(unsafe {
            match elem {
                PtrElem::Simd(..) => unreachable!("read lane by lane above"),
                PtrElem::Layout(_) => return Err(type_error("a whole @c_layout class read through a pointer".to_string())),
                PtrElem::Ptr(of) if !take => {
                    let to = (a as *const usize).read_unaligned();
                    // the pointer stored there, unless C has written
                    // another one since (a freed one is null)
                    match self.ptr_boxes.get(&at) {
                        Some(Value::Ptr(q)) if q.addr() == to || q.addr() == 0 => Value::Ptr(q.clone()),
                        _ => Value::Ptr(PtrVal::new(to, false, Some(*of))),
                    }
                }
                PtrElem::Boxed | PtrElem::Ptr(_) => {
                    let v = if take { self.ptr_boxes.remove(&at) } else { self.ptr_boxes.get(&at).cloned() };
                    match (v, elem) {
                        (Some(v), _) => v,
                        // a pointer not stored: the address in memory, null
                        // in zeroed memory
                        (None, PtrElem::Ptr(of)) => Value::Ptr(PtrVal::new((a as *const usize).read_unaligned(), false, Some(*of))),
                        _ => Value::None,
                    }
                }
                PtrElem::Int => Value::Int((a as *const i64).read_unaligned()),
                PtrElem::Float => Value::Float((a as *const f64).read_unaligned()),
                PtrElem::Bool => Value::Bool((a as *const i64).read_unaligned() != 0),
                PtrElem::Char => Value::Char(char::from_u32((a as *const i64).read_unaligned() as u32).unwrap_or('\0')),
                PtrElem::Num(k) => match k {
                    Num::F32 => Value::FloatN(k, (a as *const f32).read_unaligned() as f64),
                    Num::F16 => Value::FloatN(k, super::array::f16_decode((a as *const u16).read_unaligned())),
                    Num::BF16 => Value::FloatN(k, f32::from_bits(((a as *const u16).read_unaligned() as u32) << 16) as f64),
                    _ => {
                        let raw = match k.bytes() {
                            1 => *a as i64,
                            2 => (a as *const u16).read_unaligned() as i64,
                            4 => (a as *const u32).read_unaligned() as i64,
                            _ => (a as *const i64).read_unaligned(),
                        };
                        Value::IntN(k, k.wrap(raw as i128))
                    }
                },
            }
        })
    }

    /// `p[i] = v`.
    pub(crate) fn ptr_write(&mut self, p: &PtrVal, i: i64, v: Value) -> InterpResult<()> {
        let (at, elem) = Self::slot(p, i)?;
        if let (PtrElem::Simd(lane, n), Value::Simd(lanes)) = (elem, &v) {
            let w = lane.elem().width();
            for (j, x) in lanes.iter().take(n as usize).enumerate() {
                let q = PtrVal::new(at + j * w, false, Some(lane.elem()));
                self.ptr_write(&q, 0, x.clone())?;
            }
            return Ok(());
        }
        let a = at as *mut u8;
        let bad = || type_error("a value of another type stored through a pointer".to_string());
        unsafe {
            match (elem, v) {
                (PtrElem::Boxed, v) => {
                    self.ptr_boxes.insert(at, v);
                }
                (PtrElem::Ptr(_), v) => {
                    if let Value::Ptr(q) = &v {
                        (a as *mut usize).write_unaligned(q.addr());
                    }
                    self.ptr_boxes.insert(at, v);
                }
                (PtrElem::Int, Value::Int(x)) => (a as *mut i64).write_unaligned(x),
                (PtrElem::Float, Value::Float(x)) => (a as *mut f64).write_unaligned(x),
                (PtrElem::Float, Value::Int(x)) => (a as *mut f64).write_unaligned(x as f64),
                (PtrElem::Bool, Value::Bool(x)) => (a as *mut i64).write_unaligned(x as i64),
                (PtrElem::Char, Value::Char(x)) => (a as *mut i64).write_unaligned(x as i64),
                (PtrElem::Num(k), Value::FloatN(_, x)) if k.is_float() => match k {
                    Num::F32 => (a as *mut f32).write_unaligned(x as f32),
                    Num::F16 => (a as *mut u16).write_unaligned(super::array::f16_encode(x)),
                    _ => (a as *mut u16).write_unaligned(((x as f32).to_bits() >> 16) as u16),
                },
                (PtrElem::Num(k), Value::IntN(_, bits)) if k.is_int() => match k.bytes() {
                    1 => *a = bits as u8,
                    2 => (a as *mut u16).write_unaligned(bits as u16),
                    4 => (a as *mut u32).write_unaligned(bits as u32),
                    _ => (a as *mut i64).write_unaligned(bits),
                },
                _ => return Err(bad()),
            }
        }
        Ok(())
    }

    /// `__ptr_field(p, i, offset)`: the pointer to the values of type `t`
    /// at a byte of `p[i]`.
    pub(crate) fn ptr_field(&mut self, t: Option<&Type>, p: &PtrVal, i: i64, offset: i64) -> InterpResult<Value> {
        let (at, _) = Self::slot(p, i)?;
        self.ptr_new(t, offset_addr(at, offset, 1)?)
    }

    /// `__ptr_copy(q, p, n)`: n bytes, and the values their pointers' slots
    /// hold in the table.
    pub(crate) fn ptr_copy(&mut self, to: &PtrVal, from: &PtrVal, n: usize) {
        let (to, from) = (to.addr(), from.addr());
        // SAFETY: as for an access, the program promises the memory; the
        // two addresses are fields' (ptr_field), not null
        unsafe { std::ptr::copy(from as *const u8, to as *mut u8, n) };
        let held: Vec<(usize, Value)> = self.ptr_boxes.range(from..from.saturating_add(n)).map(|(k, v)| (k - from, v.clone())).collect();
        self.ptr_boxes_purge(to, n);
        self.ptr_boxes.extend(held.into_iter().map(|(k, v)| (to + k, v)));
    }

    /// The address of a volatile access: a multiple of the element's width.
    fn volatile_slot(p: &PtrVal, i: i64) -> InterpResult<(usize, PtrElem)> {
        let (at, elem) = Self::slot(p, i)?;
        if at % elem.width() != 0 {
            return Err(Signal::Panic(exception("RuntimeError", "volatile access at an address that is not a multiple of the value's width")));
        }
        Ok((at, elem))
    }

    /// `p.read_volatile(i)`: one load of the element's width.
    fn ptr_read_volatile(&mut self, p: &PtrVal, i: i64) -> InterpResult<Value> {
        let (at, elem) = Self::volatile_slot(p, i)?;
        // SAFETY: the program promises that the address is its to read, as
        // for `p[i]`; it is not null and it is aligned
        Ok(unsafe {
            match elem {
                PtrElem::Int => Value::Int((at as *const i64).read_volatile()),
                PtrElem::Float => Value::Float((at as *const f64).read_volatile()),
                PtrElem::Num(Num::F32) => Value::FloatN(Num::F32, (at as *const f32).read_volatile() as f64),
                PtrElem::Num(k) if k.is_int() => {
                    let raw = match k.bytes() {
                        1 => (at as *const u8).read_volatile() as i64,
                        2 => (at as *const u16).read_volatile() as i64,
                        4 => (at as *const u32).read_volatile() as i64,
                        _ => (at as *const i64).read_volatile(),
                    };
                    Value::IntN(k, k.wrap(raw as i128))
                }
                PtrElem::Ptr(of) => {
                    let to = (at as *const usize).read_volatile();
                    // the pointer stored there, when it is the one read
                    match self.ptr_boxes.get(&at) {
                        Some(Value::Ptr(q)) if q.addr() == to => Value::Ptr(q.clone()),
                        _ => Value::Ptr(PtrVal::new(to, false, Some(*of))),
                    }
                }
                _ => return Err(type_error("ptr.read_volatile: not a value of one access".to_string())),
            }
        })
    }

    /// `p.write_volatile(i, v)`: one store of the element's width.
    fn ptr_write_volatile(&mut self, p: &PtrVal, i: i64, v: Value) -> InterpResult<()> {
        let (at, elem) = Self::volatile_slot(p, i)?;
        // SAFETY: as ptr_read_volatile's
        unsafe {
            match (elem, v) {
                (PtrElem::Int, Value::Int(x)) => (at as *mut i64).write_volatile(x),
                (PtrElem::Float, Value::Float(x)) => (at as *mut f64).write_volatile(x),
                (PtrElem::Float, Value::Int(x)) => (at as *mut f64).write_volatile(x as f64),
                (PtrElem::Num(Num::F32), Value::FloatN(_, x)) => (at as *mut f32).write_volatile(x as f32),
                (PtrElem::Num(k), Value::IntN(_, bits)) if k.is_int() => match k.bytes() {
                    1 => (at as *mut u8).write_volatile(bits as u8),
                    2 => (at as *mut u16).write_volatile(bits as u16),
                    4 => (at as *mut u32).write_volatile(bits as u32),
                    _ => (at as *mut i64).write_volatile(bits),
                },
                (PtrElem::Ptr(_), Value::Ptr(q)) => {
                    (at as *mut usize).write_volatile(q.addr());
                    self.ptr_boxes.insert(at, Value::Ptr(q));
                }
                _ => return Err(type_error("ptr.write_volatile: a value of another type".to_string())),
            }
        }
        Ok(())
    }

    /// `p.free()`: the memory given back once; every copy of `p` is null
    /// then and owns nothing (an `own ptr`'s drop frees nothing more).
    /// A null pointer's free does nothing, as C's.
    fn ptr_free(&mut self, p: &PtrVal) -> InterpResult<()> {
        let addr = p.addr();
        self.ptr_not_static(addr, "free")?;
        p.cell.addr.set(0);
        p.cell.owned.set(false);
        if addr == 0 {
            return Ok(());
        }
        if let Some(bytes) = self.ptr_blocks.remove(&addr) {
            self.ptr_boxes_purge(addr, bytes);
        }
        unsafe { free(addr as *mut u8) };
        Ok(())
    }

    /// Memory of `static_alloc` is the program's to its end.
    fn ptr_not_static(&self, addr: usize, method: &str) -> InterpResult<()> {
        if self.ptr_statics.contains(&addr) {
            return Err(Signal::Panic(exception("RuntimeError", &format!("ptr.{}: this memory is the program's (`static_alloc`, `ptr_of`), never given back", method))));
        }
        Ok(())
    }

    /// `p.resize(n)`: the values moved to room for n (at least one);
    /// every copy of `p` moves with them, and an `own ptr` keeps owning
    /// them. The result is `p`.
    fn ptr_resize(&mut self, p: &PtrVal, n: i64) -> InterpResult<Value> {
        let elem = p.elem.ok_or_else(unknown_elem)?;
        let bytes = (n.max(1) as usize).checked_mul(elem.width()).filter(|&b| b <= isize::MAX as usize).ok_or_else(out_of_memory)?;
        let addr = p.addr();
        self.ptr_not_static(addr, "resize")?;
        let q = unsafe { realloc(addr as *mut u8, bytes) } as usize;
        if q == 0 {
            return Err(out_of_memory());
        }
        // the box elements' table entries follow their values; those
        // past the new end go, and the new room holds none
        let old = self.ptr_blocks.remove(&addr).unwrap_or(if addr == 0 { 0 } else { bytes });
        if matches!(elem, PtrElem::Boxed | PtrElem::Ptr(_) | PtrElem::Layout(_)) && addr != 0 {
            let moved: Vec<(usize, Value)> = {
                let keys: Vec<usize> = self.ptr_boxes.range(addr..addr.saturating_add(old)).map(|(k, _)| *k).collect();
                keys.into_iter().filter_map(|k| self.ptr_boxes.remove(&k).map(|v| (k - addr, v))).collect()
            };
            for (off, v) in moved {
                if off < bytes {
                    self.ptr_boxes.insert(q + off, v);
                }
            }
        }
        if bytes > old {
            self.ptr_boxes_purge(q + old, bytes - old);
        }
        self.ptr_blocks.insert(q, bytes);
        p.cell.addr.set(q);
        Ok(Value::Ptr(p.clone()))
    }

    /// The pointer methods (`resize`, `free`, `offset`, `addr`, `take`,
    /// `meta`, `data`, `set_data`, `read_volatile`, `write_volatile`).
    pub(crate) fn ptr_method(&mut self, p: &PtrVal, name: &str, args: &[Value]) -> InterpResult<Value> {
        let int_arg = || match args.first() {
            Some(Value::Int(n)) => Ok(*n),
            _ => Err(type_error(format!("ptr.{}: expected an int", name))),
        };
        match name {
            "addr" => Ok(Value::Int(p.addr() as i64)),
            // a hint: the interpreter's reads are not the bottleneck
            "prefetch" => int_arg().map(|_| Value::None),
            "offset" => {
                let (at, _) = Self::slot(p, int_arg()?)?;
                // a pointer into a string keeps the string alive too
                let cell = super::PtrCell { addr: std::cell::Cell::new(at), owned: std::cell::Cell::new(false), keep: p.cell.keep.clone() };
                Ok(Value::Ptr(PtrVal { cell: Rc::new(cell), elem: p.elem }))
            }
            "take" => self.ptr_read(p, int_arg()?, true),
            // an access of a memory class: an alias hint for the compilers
            "meta" | "data" => self.ptr_read(p, int_arg()?, false),
            "set_data" => {
                let v = args.get(1).cloned().ok_or_else(|| type_error("ptr.set_data: expected an index and a value".to_string()))?;
                self.ptr_write(p, int_arg()?, v)?;
                Ok(Value::None)
            }
            "read_volatile" => self.ptr_read_volatile(p, int_arg()?),
            "write_volatile" => {
                let v = args.get(1).cloned().ok_or_else(|| type_error("ptr.write_volatile: expected an index and a value".to_string()))?;
                self.ptr_write_volatile(p, int_arg()?, v)?;
                Ok(Value::None)
            }
            // the float a byte range spells, the whole range
            "parse_float" => {
                let (i, j) = match args {
                    [Value::Int(i), Value::Int(j)] => (*i, *j),
                    _ => return Err(type_error("ptr.parse_float: expected two ints".to_string())),
                };
                let v = if j <= i {
                    None
                } else {
                    let n = j.checked_sub(i).ok_or_else(out_of_range)?;
                    super::builtins::parse_float_bytes(Self::ptr_bytes(p, i, n)?)
                };
                Ok(match v {
                    Some(f) => crate::interp::enum_val("Option", "Some", vec![Value::Float(f)]),
                    None => crate::interp::enum_val("Option", "None", vec![]),
                })
            }
            "to_str" => {
                let bytes = Self::ptr_bytes(p, 0, int_arg()?)?;
                let s = std::str::from_utf8(bytes).map_err(|_| Signal::Panic(exception("RuntimeError", "ptr.to_str: the bytes are not UTF-8")))?;
                Ok(Value::Str(Rc::new(s.to_string())))
            }
            "to_bytes" => {
                let bytes = Self::ptr_bytes(p, 0, int_arg()?)?;
                let items: Vec<Value> = bytes.iter().map(|&b| Value::IntN(crate::num::Num::U8, b as i64)).collect();
                Ok(Value::List(Rc::new(std::cell::RefCell::new(items))))
            }
            "free" => {
                self.ptr_free(p)?;
                Ok(Value::None)
            }
            "resize" => self.ptr_resize(p, int_arg()?),
            _ => Err(type_error(format!("ptr has no method `{}`", name))),
        }
    }
}
