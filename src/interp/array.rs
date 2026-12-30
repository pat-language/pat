//! ndarray[T, N] in the interpreter: the elements as scalar values of
//! one kind, row-major, with the extents. Every element operation is the
//! interpreter's scalar operation (eval_binop), so the rules are the
//! scalar ones, as in the runtime (runtime/c/core.c, `ndarray`).

use super::*;
use crate::ast::BinOp;
use crate::num::Num;
use std::os::raw::{c_char, c_int, c_void};

pub struct ArrayVal {
    /// the storage kind of the elements ('i', 'f', or a Num's)
    pub kind: char,
    pub shape: Vec<i64>,
    /// the strides (in elements) and the first element's position
    pub strides: Vec<i64>,
    pub offset: i64,
    /// the elements, shared by an array and its views
    pub data: Rc<RefCell<Vec<Value>>>,
    /// a mapped file, a broadcast view or a Python array
    pub readonly: bool,
}

impl ArrayVal {
    pub fn size(&self) -> usize {
        self.shape.iter().product::<i64>() as usize
    }

    /// The position of logical (row-major) element i.
    fn pos(&self, mut i: usize) -> usize {
        let mut p = self.offset;
        for d in (0..self.shape.len()).rev() {
            let e = self.shape[d] as usize;
            p += (i % e) as i64 * self.strides[d];
            i /= e;
        }
        p as usize
    }

    fn get(&self, i: usize) -> Value {
        self.data.borrow()[self.pos(i)].clone()
    }

    fn set(&self, i: usize, v: Value) -> InterpResult<()> {
        if self.readonly {
            return Err(panic("RuntimeError", "this ndarray is read-only (a mapped file, a broadcast view or a Python array)"));
        }
        let p = self.pos(i);
        self.data.borrow_mut()[p] = v;
        Ok(())
    }

    /// The elements in row-major order.
    pub fn elements(&self) -> Vec<Value> {
        (0..self.size()).map(|i| self.get(i)).collect()
    }
}

fn row_major(shape: &[i64]) -> Vec<i64> {
    let mut strides = vec![0; shape.len()];
    let mut step = 1;
    for d in (0..shape.len()).rev() {
        strides[d] = step;
        step *= shape[d].max(1);
    }
    strides
}

/// A view of `of`'s elements.
fn view(of: &ArrayVal, shape: Vec<i64>, strides: Vec<i64>, offset: i64, readonly: bool) -> Value {
    Value::Array(Rc::new(ArrayVal { kind: of.kind, shape, strides, offset, data: of.data.clone(), readonly: of.readonly || readonly }))
}

fn kind_num(kind: char) -> Option<Num> {
    crate::num::ALL.iter().copied().find(|k| k.storage() == kind)
}

fn is_float_kind(kind: char) -> bool {
    kind == 'f' || kind_num(kind).map_or(false, |k| k.is_float())
}

fn zero(kind: char) -> Value {
    match kind_num(kind) {
        Some(k) if k.is_float() => Value::FloatN(k, 0.0),
        Some(k) => Value::IntN(k, 0),
        None if kind == 'f' => Value::Float(0.0),
        None => Value::Int(0),
    }
}

/// A value as an element of a kind (an int promoted into a float array).
fn elem(kind: char, v: &Value) -> InterpResult<Value> {
    match (kind, v) {
        ('i', Value::Int(_)) => Ok(v.clone()),
        ('f', Value::Float(_)) => Ok(v.clone()),
        ('f', Value::Int(i)) => Ok(Value::Float(*i as f64)),
        (_, Value::IntN(k, _) | Value::FloatN(k, _)) if k.storage() == kind => Ok(v.clone()),
        _ => Err(type_error(format!("an ndarray element of another type: {}", type_name(v)))),
    }
}

fn panic(kind: &str, msg: &str) -> Signal {
    Signal::Panic(exception(kind, msg))
}

pub(crate) fn array_val(kind: char, shape: Vec<i64>, data: Vec<Value>) -> Value {
    let strides = row_major(&shape);
    Value::Array(Rc::new(ArrayVal { kind, shape, strides, offset: 0, data: Rc::new(RefCell::new(data)), readonly: false }))
}

/// The element count of an array of a kind and extents; the compiled
/// modes' checks: a negative extent, and a count, strides or bytes that
/// overflow (a zero extent counted as one, as NumPy's check does) panic.
fn size_of(kind: char, shape: &[i64]) -> InterpResult<usize> {
    if shape.iter().any(|&d| d < 0) {
        return Err(panic("RuntimeError", "a negative ndarray extent"));
    }
    npy_bytes(shape, kind_width(kind)).map(|b| b / kind_width(kind)).ok_or_else(|| panic("RuntimeError", "ndarray too large"))
}

fn shape_text(shape: &[i64]) -> String {
    let parts: Vec<String> = shape.iter().map(|d| d.to_string()).collect();
    if shape.len() == 1 {
        format!("({},)", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

fn int_of(v: &Value) -> InterpResult<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(type_error(format!("expected int, got {}", type_name(other)))),
    }
}

fn array_of(v: &Value) -> &Rc<ArrayVal> {
    match v {
        Value::Array(a) => a,
        _ => unreachable!(),
    }
}

/// ndarray(xs) (the MIR's `__ndarray1(xs, kind, rank)`): a nested list
/// or a range.
pub(crate) fn bi_ndarray1(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 3, "ndarray")?;
    let kind = int_of(&args[1])? as u8 as char;
    let rank = int_of(&args[2])? as usize;
    if let Value::Range(a, b, c) = &args[0] {
        let n = range_len(*a, *b, *c);
        let data = (0..n).map(|i| Value::Int(a + i * c)).collect();
        return Ok(array_val(kind, vec![n], data));
    }
    // the extents, down the first elements
    let mut shape = vec![0i64; rank];
    let mut cur = args[0].clone();
    for d in 0..rank {
        let Value::List(l) = &cur else { return Err(type_error("ndarray(xs) takes nested lists".to_string())) };
        let l = l.borrow();
        shape[d] = l.len() as i64;
        if d + 1 == rank || l.is_empty() {
            break;
        }
        let next = l[0].clone();
        drop(l);
        cur = next;
    }
    let n = size_of(kind, &shape)?;
    let mut data = Vec::with_capacity(n);
    if n > 0 {
        fill(kind, &shape, &args[0], 0, &mut data)?;
    }
    Ok(array_val(kind, shape, data))
}

fn fill(kind: char, shape: &[i64], xs: &Value, d: usize, out: &mut Vec<Value>) -> InterpResult<()> {
    let Value::List(l) = xs else { return Err(panic("RuntimeError", "ndarray(xs): the nested lists have unequal lengths")) };
    let l = l.borrow();
    if l.len() as i64 != shape[d] {
        return Err(panic("RuntimeError", "ndarray(xs): the nested lists have unequal lengths"));
    }
    for x in l.iter() {
        if d + 1 == shape.len() {
            out.push(elem(kind, x)?);
        } else {
            fill(kind, shape, x, d + 1, out)?;
        }
    }
    Ok(())
}

/// ndarray(shape, fill) (`__ndarray2(shape, fill, kind, rank)`).
pub(crate) fn bi_ndarray2(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 4, "ndarray")?;
    let kind = int_of(&args[2])? as u8 as char;
    let shape: Vec<i64> = match &args[0] {
        Value::Tuple(t) => t.iter().map(int_of).collect::<InterpResult<_>>()?,
        v => vec![int_of(v)?],
    };
    let x = elem(kind, &args[1])?;
    let n = size_of(kind, &shape)?;
    Ok(array_val(kind, shape, vec![x; n]))
}

/// `a op b` element by element; a scalar operand goes in every element.
pub(crate) fn binop(interp: &mut Interp, op: BinOp, l: Value, r: Value) -> InterpResult<Value> {
    let (la, ra) = (matches!(l, Value::Array(_)), matches!(r, Value::Array(_)));
    // `a ** n` on a matrix: the matrix power (the exponent an int)
    if op == BinOp::Pow && la && !ra {
        let n = match &r {
            Value::Int(n) => *n,
            Value::IntN(_, b) => *b,
            _ => return Err(type_error("a matrix power needs an int exponent".to_string())),
        };
        return pow(interp, &l, n);
    }
    let shape_of = if la { array_of(&l).clone() } else { array_of(&r).clone() };
    if la && ra && array_of(&l).shape != array_of(&r).shape {
        return Err(panic(
            "RuntimeError",
            &format!("ndarray shapes {} and {} differ", shape_text(&array_of(&l).shape), shape_text(&array_of(&r).shape)),
        ));
    }
    let kind = shape_of.kind;
    let ls = if la { None } else { Some(elem(kind, &l)?) };
    let rs = if ra { None } else { Some(elem(kind, &r)?) };
    let n = shape_of.size();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let a = match &ls {
            Some(s) => s.clone(),
            None => array_of(&l).get(i),
        };
        let b = match &rs {
            Some(s) => s.clone(),
            None => array_of(&r).get(i),
        };
        out.push(interp.eval_binop(op, a, b)?);
    }
    Ok(array_val(kind, shape_of.shape.clone(), out))
}

/// `-a`: the scalar `-x` of each element (a float negates, an integer is
/// checked).
pub(crate) fn neg(a: &ArrayVal) -> InterpResult<Value> {
    let mut out = Vec::with_capacity(a.size());
    for x in a.elements().iter() {
        out.push(match x {
            Value::Float(f) => Value::Float(-f),
            Value::FloatN(k, f) => Value::FloatN(*k, -f),
            Value::Int(i) => Value::Int(i.checked_neg().ok_or_else(|| panic("RuntimeError", "integer overflow"))?),
            Value::IntN(k, b) => {
                Value::IntN(*k, k.fit(-k.value(*b)).ok_or_else(|| panic("RuntimeError", "integer overflow"))?)
            }
            other => other.clone(),
        });
    }
    Ok(array_val(a.kind, a.shape.clone(), out))
}

/// A carried value as a float or an integer, for comparisons and means.
enum Raw {
    I(i128),
    F(f64),
}

fn raw(v: &Value) -> Raw {
    match v {
        Value::Int(i) => Raw::I(*i as i128),
        Value::IntN(k, b) => Raw::I(k.value(*b)),
        Value::Float(f) | Value::FloatN(_, f) => Raw::F(*f),
        _ => Raw::I(0),
    }
}

/// a < b (a NaN is never less)
fn lt(a: &Value, b: &Value) -> bool {
    match (raw(a), raw(b)) {
        (Raw::I(x), Raw::I(y)) => x < y,
        (Raw::F(x), Raw::F(y)) => x < y,
        _ => false,
    }
}

pub(crate) fn equal(a: &ArrayVal, b: &ArrayVal) -> bool {
    a.kind == b.kind
        && a.shape == b.shape
        && a.elements().iter().zip(b.elements().iter()).all(|(x, y)| match (raw(x), raw(y)) {
            (Raw::I(p), Raw::I(q)) => p == q,
            (Raw::F(p), Raw::F(q)) => p == q,
            _ => false,
        })
}

/// A slice's bounds within an extent, as Python's: each counted from the
/// end when negative, clamped to [0, extent]; hi below lo is lo (none).
pub(crate) fn slice_bounds(lo: i64, hi: i64, extent: i64) -> (i64, i64) {
    let norm = |i: i64| if i < 0 { if i < -extent { 0 } else { i + extent } } else { i.min(extent) };
    let (a, b) = (norm(lo), norm(hi));
    (a, b.max(a))
}

/// `a[key]`: one int per dimension is an element (Err(position));
/// fewer ints, or a slice (a range), is a view of the dimensions left
/// (Ok(view)). An int may count from the end.
fn index(a: &ArrayVal, key: &Value) -> InterpResult<Result<Value, usize>> {
    let comps: Vec<Value> = match key {
        Value::Tuple(t) => t.as_ref().clone(),
        v => vec![v.clone()],
    };
    if comps.len() > a.shape.len() {
        return Err(panic("IndexError", "too many ndarray indices"));
    }
    let (mut shape, mut strides, mut offset, mut ints) = (Vec::new(), Vec::new(), a.offset, 0);
    for d in 0..a.shape.len() {
        match comps.get(d) {
            None => {
                shape.push(a.shape[d]);
                strides.push(a.strides[d]);
            }
            Some(Value::Range(lo, hi, _)) => {
                let (lo, hi) = slice_bounds(*lo, *hi, a.shape[d]);
                offset += lo * a.strides[d];
                shape.push(hi - lo);
                strides.push(a.strides[d]);
            }
            Some(v) => {
                let i = int_of(v)?;
                let i = if i < 0 { i + a.shape[d] } else { i };
                if i < 0 || i >= a.shape[d] {
                    return Err(panic("IndexError", "ndarray index out of bounds"));
                }
                offset += i * a.strides[d];
                ints += 1;
            }
        }
    }
    if ints == a.shape.len() {
        return Ok(Err(offset as usize));
    }
    Ok(Ok(view(a, shape, strides, offset, false)))
}

pub(crate) fn index_get(a: &ArrayVal, key: &Value) -> InterpResult<Value> {
    Ok(match index(a, key)? {
        Ok(v) => v,
        Err(p) => a.data.borrow()[p].clone(),
    })
}

/// `a[key] = v`: an element, or a view's elements from an array of its
/// shape (copied first: the two may overlap).
pub(crate) fn index_set(a: &ArrayVal, key: &Value, v: Value) -> InterpResult<()> {
    match index(a, key)? {
        Err(p) => {
            if a.readonly {
                return Err(panic("RuntimeError", "this ndarray is read-only (a mapped file, a broadcast view or a Python array)"));
            }
            let v = elem(a.kind, &v)?;
            a.data.borrow_mut()[p] = v;
            Ok(())
        }
        Ok(view_v) => {
            let Value::Array(src) = &v else { return Err(type_error("assign an ndarray to a view".to_string())) };
            let target = array_of(&view_v);
            if target.shape != src.shape {
                return Err(panic(
                    "RuntimeError",
                    &format!("ndarray shapes {} and {} differ", shape_text(&target.shape), shape_text(&src.shape)),
                ));
            }
            for (i, x) in src.elements().into_iter().enumerate() {
                target.set(i, x)?;
            }
            Ok(())
        }
    }
}

/// `a[lo:hi]`: a view of the rows lo..hi.
pub(crate) fn slice(a: &ArrayVal, lo: Option<i64>, hi: Option<i64>) -> InterpResult<Value> {
    index_get(a, &Value::Range(lo.unwrap_or(0), hi.unwrap_or(i64::MAX), 1))
}

/// `a.reshape(shape)`: a view under another shape of the same size (a
/// non-contiguous view panics).
fn m_reshape(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv);
    let shape: Vec<i64> = match &one_arg(args, "reshape")? {
        Value::Tuple(t) => t.iter().map(int_of).collect::<InterpResult<_>>()?,
        v => vec![int_of(v)?],
    };
    if shape.iter().any(|d| *d < 0) {
        return Err(panic("RuntimeError", "a negative ndarray extent"));
    }
    let size: i64 = shape.iter().product();
    if size as usize != a.size() {
        return Err(panic("RuntimeError", &format!("cannot reshape {} to {} elements", shape_text(&a.shape), size)));
    }
    if !contiguous(a) {
        return Err(panic("RuntimeError", "reshape of a non-contiguous view (clone() it first)"));
    }
    let strides = row_major(&shape);
    Ok(view(a, shape, strides, a.offset, false))
}

/// `a.transpose()`: a view with the dimensions reversed.
fn m_transpose(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv);
    let shape: Vec<i64> = a.shape.iter().rev().copied().collect();
    let strides: Vec<i64> = a.strides.iter().rev().copied().collect();
    Ok(view(a, shape, strides, a.offset, a.readonly))
}

/// Row-major without gaps (an extent of 1 has any stride).
fn contiguous(a: &ArrayVal) -> bool {
    let mut step = 1;
    for d in (0..a.shape.len()).rev() {
        if a.shape[d] != 1 && a.strides[d] != step {
            return false;
        }
        step *= a.shape[d];
    }
    true
}

/// `a.broadcast_to(shape)`: a read-only view with `shape`, the array's
/// dimensions aligned on the last ones (an extent of 1 repeats).
fn m_broadcast_to(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv);
    let shape: Vec<i64> = match &one_arg(args, "broadcast_to")? {
        Value::Tuple(t) => t.iter().map(int_of).collect::<InterpResult<_>>()?,
        v => vec![int_of(v)?],
    };
    if shape.len() < a.shape.len() {
        return Err(panic("RuntimeError", "broadcast_to a shape of lower rank"));
    }
    let lead = shape.len() - a.shape.len();
    let mut strides = Vec::with_capacity(shape.len());
    for (d, &t) in shape.iter().enumerate() {
        if d < lead {
            strides.push(0);
            continue;
        }
        let s = a.shape[d - lead];
        if s == t {
            strides.push(a.strides[d - lead]);
        } else if s == 1 {
            strides.push(0);
        } else {
            return Err(panic("RuntimeError", &format!("cannot broadcast {}: extent {} to {}", shape_text(&a.shape), s, t)));
        }
    }
    Ok(view(a, shape, strides, a.offset, true))
}

/// Nested brackets, one level a dimension.
pub(crate) fn display(a: &ArrayVal) -> String {
    let data = a.elements();
    if data.is_empty() {
        return "[".repeat(a.shape.len()) + &"]".repeat(a.shape.len());
    }
    let mut out = String::new();
    let starts = |i: i64| {
        let (mut n, mut rest) = (0, i);
        for d in a.shape.iter().rev() {
            if rest % d != 0 {
                break;
            }
            n += 1;
            rest /= d;
        }
        n
    };
    for (i, x) in data.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&"[".repeat(starts(i as i64)));
        out.push_str(&to_display(x));
        out.push_str(&"]".repeat(starts(i as i64 + 1)));
    }
    out
}

pub(crate) fn clone_array(a: &ArrayVal) -> Value {
    array_val(a.kind, a.shape.clone(), a.elements())
}

fn m_shape(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv);
    Ok(Value::List(Rc::new(RefCell::new(a.shape.iter().map(|d| Value::Int(*d)).collect()))))
}

fn m_size(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Int(array_of(&recv).size() as i64))
}

fn m_clone(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(clone_array(array_of(&recv)))
}

fn m_to_list(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::List(Rc::new(RefCell::new(array_of(&recv).elements()))))
}

/// NumPy's pairwise sum (runtime/std/array.pat's `__array_pairwise`):
/// under 8 elements one by one from 0; up to 128 eight running sums
/// combined ((r0 + r1) + (r2 + r3)) + ((r4 + r5) + (r6 + r7)), then the
/// rest; above, the two halves (the first a multiple of 8). `round`
/// brings each addition to the element's precision (float32's: an f64
/// sum of two float32 values rounded to float32 is their float32 sum).
fn pairwise(xs: &[f64], round: fn(f64) -> f64) -> f64 {
    let n = xs.len();
    if n < 8 {
        let mut res = 0.0;
        for x in xs {
            res = round(res + x);
        }
        return res;
    }
    if n <= 128 {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&xs[..8]);
        let m = n - n % 8;
        let mut i = 8;
        while i < m {
            for k in 0..8 {
                r[k] = round(r[k] + xs[i + k]);
            }
            i += 8;
        }
        let mut res = round(round(round(r[0] + r[1]) + round(r[2] + r[3])) + round(round(r[4] + r[5]) + round(r[6] + r[7])));
        while i < n {
            res = round(res + xs[i]);
            i += 1;
        }
        return res;
    }
    let mut n2 = n / 2;
    n2 -= n2 % 8;
    round(pairwise(&xs[..n2], round) + pairwise(&xs[n2..], round))
}

/// A float or float32 array's elements in row-major order, as f64, and
/// the rounding of its kind; None for the other kinds.
fn float_elems(a: &ArrayVal) -> Option<(Vec<f64>, fn(f64) -> f64)> {
    let round: fn(f64) -> f64 = match a.kind {
        'f' => |x| x,
        'F' => |x| x as f32 as f64,
        _ => return None,
    };
    let xs = a
        .elements()
        .iter()
        .map(|v| match v {
            Value::Float(f) | Value::FloatN(_, f) => *f,
            Value::Int(i) => *i as f64,
            _ => 0.0,
        })
        .collect();
    Some((xs, round))
}

fn m_sum(interp: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv).clone();
    // floats: NumPy's, 0 plus the pairwise sum at the element's precision
    if let Some((xs, round)) = float_elems(&a) {
        let s = round(0.0 + pairwise(&xs, round));
        return Ok(match zero(a.kind) {
            Value::FloatN(k, _) => Value::FloatN(k, s),
            _ => Value::Float(s),
        });
    }
    let mut acc = zero(a.kind);
    for x in a.elements() {
        acc = interp.eval_binop(BinOp::Add, acc, x)?;
    }
    Ok(acc)
}

fn m_mean(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let a = array_of(&recv);
    let data = a.elements();
    if data.is_empty() {
        return Err(panic("RuntimeError", "mean() of an empty ndarray"));
    }
    // float: NumPy's, the pairwise sum over the count
    if a.kind == 'f' {
        if let Some((xs, round)) = float_elems(a) {
            return Ok(Value::Float((0.0 + pairwise(&xs, round)) / data.len() as f64));
        }
    }
    let mut acc = 0.0f64;
    for x in data.iter() {
        acc += match raw(x) {
            Raw::I(i) => i as f64,
            Raw::F(f) => f,
        };
    }
    Ok(Value::Float(acc / data.len() as f64))
}

/// The position of the first minimum (or maximum).
fn best(recv: &Value, name: &str, min: bool) -> InterpResult<usize> {
    let a = array_of(recv);
    let data = a.elements();
    if data.is_empty() {
        return Err(panic("RuntimeError", &format!("{}() of an empty ndarray", name)));
    }
    let mut b = 0;
    for i in 1..data.len() {
        if if min { lt(&data[i], &data[b]) } else { lt(&data[b], &data[i]) } {
            b = i;
        }
    }
    Ok(b)
}

fn m_min(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let b = best(&recv, "min", true)?;
    Ok(array_of(&recv).get(b))
}

fn m_max(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let b = best(&recv, "max", false)?;
    Ok(array_of(&recv).get(b))
}

fn m_argmin(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Int(best(&recv, "argmin", true)? as i64))
}

fn m_argmax(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Int(best(&recv, "argmax", false)? as i64))
}

pub(crate) fn method(name: &str) -> Option<NativeMethod> {
    Some(match name {
        "shape" => m_shape,
        "size" => m_size,
        "clone" => m_clone,
        "to_list" => m_to_list,
        "sum" => m_sum,
        "mean" => m_mean,
        "min" => m_min,
        "max" => m_max,
        "argmin" => m_argmin,
        "argmax" => m_argmax,
        "reshape" | "into_shape" => m_reshape,
        "broadcast_to" => m_broadcast_to,
        "transpose" => m_transpose,
        _ => return None,
    })
}

// ----- matmul: BLAS where the process has one, else the loops -----

#[cfg(unix)]
extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
}

#[cfg(target_os = "macos")]
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
#[cfg(all(unix, not(target_os = "macos")))]
const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();
#[cfg(target_os = "macos")]
const RTLD_NOW_GLOBAL: c_int = 2 | 8;
#[cfg(all(unix, not(target_os = "macos")))]
const RTLD_NOW_GLOBAL: c_int = 2 | 0x100;

/// Windows has no BLAS of its own: the loops.
#[cfg(windows)]
fn blas_symbol(_name: &str) -> *mut c_void {
    std::ptr::null_mut()
}

/// cblas_dgemm / cblas_sgemm: in the process, else from the system's
/// BLAS (the runtime looks in the same places).
#[cfg(unix)]
fn blas_symbol(name: &str) -> *mut c_void {
    let c = std::ffi::CString::new(name).unwrap();
    let f = unsafe { dlsym(RTLD_DEFAULT, c.as_ptr()) };
    if !f.is_null() {
        return f;
    }
    for lib in [
        "/System/Library/Frameworks/Accelerate.framework/Accelerate",
        "libopenblas.so.0",
        "libopenblas.so",
        "libcblas.so.3",
        "libblas.so.3",
    ] {
        let l = std::ffi::CString::new(lib).unwrap();
        let h = unsafe { dlopen(l.as_ptr(), RTLD_NOW_GLOBAL) };
        if !h.is_null() {
            let f = unsafe { dlsym(h, c.as_ptr()) };
            if !f.is_null() {
                return f;
            }
        }
    }
    std::ptr::null_mut()
}

type GemmD = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, c_int, f64, *const f64, c_int, *const f64, c_int, f64, *mut f64, c_int);
type GemmS = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, c_int, f32, *const f32, c_int, *const f32, c_int, f32, *mut f32, c_int);

/// The zero / one of a storage kind, as Values.
fn zero_of(kind: char) -> InterpResult<Value> {
    elem(kind, &Value::Int(0))
}

fn one_of(kind: char) -> InterpResult<Value> {
    elem(kind, &Value::Int(1))
}

/// Compare two numeric values by raw bits (for the pivot search).
fn cmp_raw(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (raw(a), raw(b)) {
        (Raw::I(p), Raw::I(q)) => p.cmp(&q),
        (Raw::F(p), Raw::F(q)) => p.partial_cmp(&q).unwrap_or(std::cmp::Ordering::Equal),
        _ => std::cmp::Ordering::Equal,
    }
}

/// `inv(a)`: the inverse of a square rank-2 array, Gauss-Jordan with
/// partial pivoting (the compiled modes: runtime/std/array.pat's
/// `__array_inv`).
pub(crate) fn inv(interp: &mut Interp, a: Value) -> InterpResult<Value> {
    let x = array_of(&a);
    if x.shape.len() != 2 || x.shape[0] != x.shape[1] {
        return Err(panic("RuntimeError", &format!("inv of a non-square matrix of shape {}", shape_text(&x.shape))));
    }
    let kind = x.kind;
    let n = x.shape[0] as usize;
    let zero = zero_of(kind)?;
    let one = one_of(kind)?;
    // the augmented [a | I], row-major, 2n columns
    let mut m: Vec<Value> = vec![zero.clone(); 2 * n * n];
    for i in 0..n {
        for j in 0..n {
            m[i * 2 * n + j] = x.get(i * n + j);
        }
        m[i * 2 * n + n + i] = one.clone();
    }
    for col in 0..n {
        // partial pivot: the largest magnitude in this column
        let mut piv = col;
        let mut best = m[col * 2 * n + col].clone();
        if cmp_raw(&best, &zero) == std::cmp::Ordering::Less {
            best = interp.eval_binop(BinOp::Sub, zero.clone(), best)?;
        }
        for r in col + 1..n {
            let mut v = m[r * 2 * n + col].clone();
            if cmp_raw(&v, &zero) == std::cmp::Ordering::Less {
                v = interp.eval_binop(BinOp::Sub, zero.clone(), v)?;
            }
            if cmp_raw(&v, &best) == std::cmp::Ordering::Greater {
                best = v;
                piv = r;
            }
        }
        if cmp_raw(&best, &zero) == std::cmp::Ordering::Equal {
            return Err(panic("RuntimeError", "singular matrix"));
        }
        if piv != col {
            for j in 0..2 * n {
                m.swap(col * 2 * n + j, piv * 2 * n + j);
            }
        }
        let d = m[col * 2 * n + col].clone();
        for j in 0..2 * n {
            let v = m[col * 2 * n + j].clone();
            m[col * 2 * n + j] = interp.eval_binop(BinOp::Div, v, d.clone())?;
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let f = m[r * 2 * n + col].clone();
            if cmp_raw(&f, &zero) == std::cmp::Ordering::Equal {
                continue;
            }
            for j in 0..2 * n {
                let t = interp.eval_binop(BinOp::Mul, f.clone(), m[col * 2 * n + j].clone())?;
                let v = m[r * 2 * n + j].clone();
                m[r * 2 * n + j] = interp.eval_binop(BinOp::Sub, v, t)?;
            }
        }
    }
    let mut out = vec![zero; n * n];
    for i in 0..n {
        for j in 0..n {
            out[i * n + j] = m[i * 2 * n + n + j].clone();
        }
    }
    Ok(array_val(kind, vec![n as i64, n as i64], out))
}

/// `a ** n` on a matrix: the matrix power (n < 0 inverts first).
pub(crate) fn pow(interp: &mut Interp, a: &Value, n: i64) -> InterpResult<Value> {
    let x = array_of(a);
    if x.shape.len() != 2 || x.shape[0] != x.shape[1] {
        return Err(panic("RuntimeError", &format!("matrix power of a non-square matrix of shape {}", shape_text(&x.shape))));
    }
    if n < 0 {
        let ai = inv(interp, a.clone())?;
        return pow(interp, &ai, -n);
    }
    let kind = x.kind;
    let dim = x.shape[0];
    let one = one_of(kind)?;
    let zero = zero_of(kind)?;
    let mut data = vec![zero; (dim * dim) as usize];
    for i in 0..dim as usize {
        data[i * dim as usize + i] = one.clone();
    }
    let mut result = array_val(kind, vec![dim, dim], data);
    let mut base = a.clone();
    let mut e = n;
    while e > 0 {
        if e % 2 == 1 {
            result = bi_matmul(interp, vec![result, base.clone()])?;
        }
        base = bi_matmul(interp, vec![base.clone(), base.clone()])?;
        e /= 2;
    }
    Ok(result)
}

pub(crate) fn bi_inv(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "inv")?;
    inv(interp, args[0].clone())
}

pub(crate) fn bi_array_pow(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "pow")?;
    let n = int_of(&args[1])?;
    pow(interp, &args[0], n)
}

pub(crate) fn bi_matmul(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "matmul")?;
    let (x, y) = (array_of(&args[0]).clone(), array_of(&args[1]).clone());
    if x.shape.len() != 2 || y.shape.len() != 2 || x.shape[1] != y.shape[0] {
        return Err(panic("RuntimeError", &format!("matmul of shapes {} and {}", shape_text(&x.shape), shape_text(&y.shape))));
    }
    let (m, k, n) = (x.shape[0] as usize, x.shape[1] as usize, y.shape[1] as usize);
    let small = m > 0 && n > 0 && k > 0 && m < i32::MAX as usize && n < i32::MAX as usize && k < i32::MAX as usize;
    let floats = |a: &ArrayVal| -> Vec<f64> {
        a.elements().iter().map(|v| match v {
            Value::Float(f) | Value::FloatN(_, f) => *f,
            _ => 0.0,
        }).collect()
    };
    // BLAS for two arrays of the same float kind only (the checker
    // gives matmul one element type; any other pair takes the general
    // product, whatever BLAS the system has)
    let small = small && x.kind == y.kind;
    if x.kind == 'f' && small {
        let f = blas_symbol("cblas_dgemm");
        if !f.is_null() {
            let gemm: GemmD = unsafe { std::mem::transmute(f) };
            let (a, b) = (floats(&x), floats(&y));
            let mut c = vec![0.0f64; m * n];
            unsafe {
                gemm(101, 111, 111, m as c_int, n as c_int, k as c_int, 1.0, a.as_ptr(), k as c_int, b.as_ptr(), n as c_int, 0.0, c.as_mut_ptr(), n as c_int)
            };
            return Ok(array_val('f', vec![m as i64, n as i64], c.into_iter().map(Value::Float).collect()));
        }
    }
    if x.kind == 'F' && small {
        let f = blas_symbol("cblas_sgemm");
        if !f.is_null() {
            let gemm: GemmS = unsafe { std::mem::transmute(f) };
            let a: Vec<f32> = floats(&x).into_iter().map(|v| v as f32).collect();
            let b: Vec<f32> = floats(&y).into_iter().map(|v| v as f32).collect();
            let mut c = vec![0.0f32; m * n];
            unsafe {
                gemm(101, 111, 111, m as c_int, n as c_int, k as c_int, 1.0, a.as_ptr(), k as c_int, b.as_ptr(), n as c_int, 0.0, c.as_mut_ptr(), n as c_int)
            };
            return Ok(array_val('F', vec![m as i64, n as i64], c.into_iter().map(|v| Value::FloatN(Num::F32, v as f64)).collect()));
        }
    }
    let (xd, yd) = (x.elements(), y.elements());
    let mut out = Vec::with_capacity(m * n);
    for i in 0..m {
        for j in 0..n {
            let mut acc = zero(x.kind);
            for p in 0..k {
                let prod = interp.eval_binop(BinOp::Mul, xd[i * k + p].clone(), yd[p * n + j].clone())?;
                acc = interp.eval_binop(BinOp::Add, acc, prod)?;
            }
            out.push(acc);
        }
    }
    Ok(array_val(x.kind, vec![m as i64, n as i64], out))
}

type SyevdD = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const c_int,
    *mut f64,
    *const c_int,
    *mut f64,
    *mut f64,
    *const c_int,
    *mut c_int,
    *const c_int,
    *mut c_int,
);

/// `eigh(a)`: the eigenvalues (ascending) and eigenvectors (columns) of
/// a symmetric float or float32 matrix, in double precision: LAPACK's
/// dsyevd where the process has one, else `eigh_fallback` (the same
/// steps as runtime/c/platform.c's).
pub(crate) fn bi_eigh(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "eigh")?;
    let x = array_of(&args[0]).clone();
    if x.shape.len() != 2 || x.shape[0] != x.shape[1] {
        return Err(panic(
            "RuntimeError",
            &format!(
                "eigh of a non-square matrix of shape {}",
                shape_text(&x.shape)
            ),
        ));
    }
    if x.kind != 'f' && x.kind != 'F' {
        return Err(panic(
            "RuntimeError",
            "eigh of a matrix that is not float or float32",
        ));
    }
    let n = x.shape[0] as usize;
    let el: Vec<f64> = x
        .elements()
        .iter()
        .map(|v| match v {
            Value::Float(f) | Value::FloatN(_, f) => *f,
            _ => 0.0,
        })
        .collect();
    // the lower triangle mirrored
    let mut a = vec![0.0f64; n * n];
    for i in 0..n {
        for j in 0..n {
            a[i * n + j] = if j <= i { el[i * n + j] } else { el[j * n + i] };
        }
    }
    let mut w = vec![0.0f64; n];
    if n > 0 {
        let f = blas_symbol("dsyevd_");
        let mut done = false;
        if !f.is_null() && n < (i32::MAX / 2) as usize {
            let syevd: SyevdD = unsafe { std::mem::transmute(f) };
            let keep = a.clone();
            let (jobz, uplo) = (b"V\0", b"L\0");
            let nn = n as c_int;
            let (mut info, mut iq, mut wq) = (0 as c_int, 0 as c_int, 0.0f64);
            let (mut lwork, mut liwork) = (-1 as c_int, -1 as c_int);
            unsafe {
                syevd(
                    jobz.as_ptr() as *const c_char,
                    uplo.as_ptr() as *const c_char,
                    &nn,
                    a.as_mut_ptr(),
                    &nn,
                    w.as_mut_ptr(),
                    &mut wq,
                    &lwork,
                    &mut iq,
                    &liwork,
                    &mut info,
                )
            };
            if info == 0 {
                lwork = wq as c_int + 1;
                liwork = iq + 1;
                let mut work = vec![0.0f64; lwork as usize];
                let mut iwork = vec![0 as c_int; liwork as usize];
                unsafe {
                    syevd(
                        jobz.as_ptr() as *const c_char,
                        uplo.as_ptr() as *const c_char,
                        &nn,
                        a.as_mut_ptr(),
                        &nn,
                        w.as_mut_ptr(),
                        work.as_mut_ptr(),
                        &lwork,
                        iwork.as_mut_ptr(),
                        &liwork,
                        &mut info,
                    )
                };
                if info == 0 {
                    for i in 0..n {
                        for j in i + 1..n {
                            a.swap(i * n + j, j * n + i);
                        }
                    }
                    done = true;
                }
            }
            if !done {
                a = keep;
            }
        }
        if !done {
            eigh_fallback(n, &mut a, &mut w);
        }
    }
    let k = x.kind;
    let mk = |v: f64| {
        if k == 'f' {
            Value::Float(v)
        } else {
            Value::FloatN(Num::F32, v as f32 as f64)
        }
    };
    let vals = array_val(k, vec![n as i64], w.into_iter().map(mk).collect());
    let vecs = array_val(k, vec![n as i64, n as i64], a.into_iter().map(mk).collect());
    Ok(Value::Tuple(Rc::new(vec![vals, vecs])))
}

/// Householder tridiagonalization and implicit QL (EISPACK's tred2 and
/// tql2, as JAMA writes them), step for step runtime/c/platform.c's
/// `eigh_fallback`: v holds the symmetric matrix row-major on entry, the
/// eigenvectors as its columns on return; d the eigenvalues, ascending.
#[allow(clippy::needless_range_loop)]
fn eigh_fallback(n: usize, v: &mut [f64], d: &mut [f64]) {
    let mut e = vec![0.0f64; n];
    let ix = |i: usize, j: usize| i * n + j;
    for j in 0..n {
        d[j] = v[ix(n - 1, j)];
    }
    for i in (1..n).rev() {
        let mut scale = 0.0;
        let mut h = 0.0;
        for k in 0..i {
            scale = scale + d[k].abs();
        }
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = v[ix(i - 1, j)];
                v[ix(i, j)] = 0.0;
                v[ix(j, i)] = 0.0;
            }
        } else {
            for k in 0..i {
                d[k] = d[k] / scale;
                h = h + d[k] * d[k];
            }
            let mut f = d[i - 1];
            let mut g = h.sqrt();
            if f > 0.0 {
                g = -g;
            }
            e[i] = scale * g;
            h = h - f * g;
            d[i - 1] = f - g;
            for j in 0..i {
                e[j] = 0.0;
            }
            for j in 0..i {
                f = d[j];
                v[ix(j, i)] = f;
                g = e[j] + v[ix(j, j)] * f;
                for k in j + 1..i {
                    g = g + v[ix(k, j)] * d[k];
                    e[k] = e[k] + v[ix(k, j)] * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for j in 0..i {
                e[j] = e[j] / h;
                f = f + e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] = e[j] - hh * d[j];
            }
            for j in 0..i {
                f = d[j];
                g = e[j];
                for k in j..i {
                    v[ix(k, j)] = v[ix(k, j)] - (f * e[k] + g * d[k]);
                }
                d[j] = v[ix(i - 1, j)];
                v[ix(i, j)] = 0.0;
            }
        }
        d[i] = h;
    }
    for i in 0..n.saturating_sub(1) {
        v[ix(n - 1, i)] = v[ix(i, i)];
        v[ix(i, i)] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = v[ix(k, i + 1)] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g = g + v[ix(k, i + 1)] * v[ix(k, j)];
                }
                for k in 0..=i {
                    v[ix(k, j)] = v[ix(k, j)] - g * d[k];
                }
            }
        }
        for k in 0..=i {
            v[ix(k, i + 1)] = 0.0;
        }
    }
    for j in 0..n {
        d[j] = v[ix(n - 1, j)];
        v[ix(n - 1, j)] = 0.0;
    }
    if n > 0 {
        v[ix(n - 1, n - 1)] = 1.0;
        e[0] = 0.0;
    }
    for i in 1..n {
        e[i - 1] = e[i];
    }
    if n > 0 {
        e[n - 1] = 0.0;
    }
    let mut f = 0.0;
    let mut tst1: f64 = 0.0;
    let eps = 2.220446049250313e-16;
    for l in 0..n {
        let a = d[l].abs() + e[l].abs();
        if a > tst1 {
            tst1 = a;
        }
        let mut m = l;
        while m < n {
            if e[m].abs() <= eps * tst1 {
                break;
            }
            m += 1;
        }
        if m > l {
            loop {
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = crate::num::math2("hypot", p, 1.0);
                if p < 0.0 {
                    r = -r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for i in l + 2..n {
                    d[i] = d[i] - h;
                }
                f = f + h;
                p = d[m];
                let (mut c, mut c2, mut c3) = (1.0, 1.0, 1.0);
                let el1 = e[l + 1];
                let (mut s, mut s2) = (0.0, 0.0);
                let mut i = m as isize - 1;
                while i >= l as isize {
                    let iu = i as usize;
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[iu];
                    h = c * p;
                    r = crate::num::math2("hypot", p, e[iu]);
                    e[iu + 1] = s * r;
                    s = e[iu] / r;
                    c = p / r;
                    p = c * d[iu] - s * g;
                    d[iu + 1] = h + s * (c * g + s * d[iu]);
                    for k in 0..n {
                        h = v[ix(k, iu + 1)];
                        v[ix(k, iu + 1)] = s * v[ix(k, iu)] + c * h;
                        v[ix(k, iu)] = c * v[ix(k, iu)] - s * h;
                    }
                    i -= 1;
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if e[l].abs() <= eps * tst1 {
                    break;
                }
            }
        }
        d[l] = d[l] + f;
        e[l] = 0.0;
    }
    for i in 0..n.saturating_sub(1) {
        let mut k = i;
        let mut p = d[i];
        for j in i + 1..n {
            if d[j] < p {
                k = j;
                p = d[j];
            }
        }
        if k != i {
            d[k] = d[i];
            d[i] = p;
            for j in 0..n {
                v.swap(ix(j, i), ix(j, k));
            }
        }
    }
}

// ----- .npy files (NumPy's format, version 1.0) -----

/// The .npy dtype of a kind (bfloat16 has none).
pub(crate) fn npy_descr(kind: char) -> Option<&'static str> {
    Some(match kind {
        'i' => "<i8",
        'f' => "<f8",
        '1' => "|i1",
        '2' => "<i2",
        '4' => "<i4",
        'B' => "|u1",
        'H' => "<u2",
        'I' => "<u4",
        'Q' => "<u8",
        'e' => "<f2",
        'F' => "<f4",
        _ => return None,
    })
}

fn kind_width(kind: char) -> usize {
    match kind {
        '1' | 'B' => 1,
        '2' | 'H' | 'e' | 'g' => 2,
        '4' | 'I' | 'F' => 4,
        _ => 8,
    }
}

/// float16 bits of a value it represents (as the runtime encodes it; a
/// NaN's sign and payload kept).
pub(crate) fn f16_encode(x: f64) -> u16 {
    Num::F16.float_to_bits(x) as u16
}

pub(crate) fn f16_decode(h: u16) -> f64 {
    Num::F16.float_from_bits(h as u64)
}

fn elem_bytes(kind: char, v: &Value, out: &mut Vec<u8>) {
    let bits = |v: &Value| match v {
        Value::Int(i) => *i,
        Value::IntN(_, b) => *b,
        _ => 0,
    };
    let f = |v: &Value| match v {
        Value::Float(f) | Value::FloatN(_, f) => *f,
        _ => 0.0,
    };
    match kind {
        'i' | 'Q' => out.extend_from_slice(&bits(v).to_le_bytes()),
        'f' => out.extend_from_slice(&f(v).to_le_bytes()),
        '1' | 'B' => out.push(bits(v) as u8),
        '2' | 'H' => out.extend_from_slice(&(bits(v) as u16).to_le_bytes()),
        '4' | 'I' => out.extend_from_slice(&(bits(v) as u32).to_le_bytes()),
        'e' => out.extend_from_slice(&f16_encode(f(v)).to_le_bytes()),
        'F' => out.extend_from_slice(&(f(v) as f32).to_le_bytes()),
        _ => {}
    }
}

fn elem_from(kind: char, b: &[u8]) -> Value {
    let num = kind_num(kind);
    match kind {
        'i' => Value::Int(i64::from_le_bytes(b.try_into().unwrap())),
        'f' => Value::Float(f64::from_le_bytes(b.try_into().unwrap())),
        'Q' => Value::IntN(Num::U64, i64::from_le_bytes(b.try_into().unwrap())),
        '1' => Value::IntN(Num::I8, b[0] as i8 as i64),
        'B' => Value::IntN(Num::U8, b[0] as i64),
        '2' => Value::IntN(Num::I16, i16::from_le_bytes([b[0], b[1]]) as i64),
        'H' => Value::IntN(Num::U16, u16::from_le_bytes([b[0], b[1]]) as i64),
        '4' => Value::IntN(Num::I32, i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64),
        'I' => Value::IntN(Num::U32, u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64),
        'e' => Value::FloatN(Num::F16, f16_decode(u16::from_le_bytes([b[0], b[1]]))),
        'F' => Value::FloatN(Num::F32, f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64),
        _ => zero(num.map_or('i', |k| k.storage())),
    }
}

fn npy_err(path: &str, what: &str) -> Value {
    enum_val("Result", "Err", vec![exception("IoError", &format!("{}: {}", path, what))])
}

/// The Err of a .npy file's name that holds a NUL, None for another name.
fn npy_name_err(path: &str) -> Option<Value> {
    super::builtins::nul_err("", path).map(|text| enum_val("Result", "Err", vec![exception("IoError", &text)]))
}

pub(crate) fn bi_save_npy(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "save_npy")?;
    let Value::Str(path) = &args[0] else { return Err(type_error("save_npy() path must be str".to_string())) };
    if let Some(bad) = npy_name_err(path) {
        return Ok(bad);
    }
    let a = array_of(&args[1]);
    let Some(descr) = npy_descr(a.kind) else { return Ok(npy_err(path, "bfloat16 has no .npy dtype")) };
    let dims: Vec<String> = a.shape.iter().map(|d| d.to_string()).collect();
    // the C runtime's room for the shape's text ("2, 3, " and its NUL)
    if dims.iter().map(|d| d.len() + 2).sum::<usize>() >= 8192 {
        return Ok(npy_err(path, "too many dimensions for a .npy header"));
    }
    let shape = if dims.len() == 1 { format!("{},", dims[0]) } else { dims.join(", ") };
    let header = format!("{{'descr': '{}', 'fortran_order': False, 'shape': ({}), }}", descr, shape);
    // the header pads with spaces to a multiple of 64 bytes, ending in a newline
    let total = 10 + header.len() + 1;
    let pad = (64 - total % 64) % 64;
    let hlen = (header.len() + pad + 1) as u16;
    let mut out = vec![0x93, b'N', b'U', b'M', b'P', b'Y', 1, 0];
    out.extend_from_slice(&hlen.to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    out.extend(std::iter::repeat(b' ').take(pad));
    out.push(b'\n');
    for v in a.elements().iter() {
        elem_bytes(a.kind, v, &mut out);
    }
    Ok(match std::fs::write(path.as_str(), out) {
        Ok(()) => enum_val("Result", "Ok", vec![Value::None]),
        Err(_) => npy_err(path, "cannot open for writing"),
    })
}

/// The dimensions a .npy file's shape may have (the C runtime's).
const NPY_MAX_DIMS: usize = 32;

/// The `'shape'` of a .npy header: `(d0, d1, )` with decimal extents, a
/// trailing comma allowed (the C runtime's `npy_shape`, byte for byte).
/// `Err(false)` when malformed (an extent that is not a decimal integer
/// or overflows int64), `Err(true)` when it has more than NPY_MAX_DIMS.
fn npy_shape(h: &[u8]) -> Result<Vec<i64>, bool> {
    let Some(i) = find_bytes(h, b"'shape'") else { return Err(false) };
    let Some(open) = h[i..].iter().position(|&c| c == b'(') else { return Err(false) };
    let mut s = i + open + 1;
    let at = |k: usize| h.get(k).copied().unwrap_or(0);
    let mut shape = Vec::new();
    loop {
        while at(s) == b' ' {
            s += 1;
        }
        if at(s) == b')' {
            return Ok(shape);
        }
        if !at(s).is_ascii_digit() {
            return Err(false);
        }
        let mut v: i64 = 0;
        while at(s).is_ascii_digit() {
            v = v.checked_mul(10).and_then(|v| v.checked_add((at(s) - b'0') as i64)).ok_or(false)?;
            s += 1;
        }
        if shape.len() == NPY_MAX_DIMS {
            return Err(true);
        }
        shape.push(v);
        while at(s) == b' ' {
            s += 1;
        }
        if at(s) == b',' {
            s += 1;
        } else if at(s) != b')' {
            return Err(false);
        }
    }
}

fn find_bytes(h: &[u8], what: &[u8]) -> Option<usize> {
    h.windows(what.len()).position(|w| w == what)
}

/// The bytes an array of these extents takes at a width: None when the
/// count, the bytes or a stride overflows (a zero extent counted as one,
/// as NumPy's check does) — the C runtime's `array_extent_bytes`.
fn npy_bytes(shape: &[i64], w: usize) -> Option<usize> {
    let mut n: i64 = 1;
    let mut span: i64 = 1;
    for &d in shape {
        if d < 0 {
            return None;
        }
        n = n.checked_mul(d)?;
        span = span.checked_mul(d.max(1))?;
    }
    span.checked_mul(w as i64)?;
    usize::try_from(n).ok()?.checked_mul(w)
}

/// load_npy(path) (`__load_npy(path, kind, rank)`): the file's dtype and
/// rank must be the expected type's. The header is read as the C
/// runtime reads it (a C string: up to its first NUL byte), and a
/// malformed one is an IoError with the compiled modes' message.
pub(crate) fn bi_load_npy(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 3, "load_npy")?;
    let Value::Str(path) = &args[0] else { return Err(type_error("load_npy() path must be str".to_string())) };
    let kind = int_of(&args[1])? as u8 as char;
    let rank = int_of(&args[2])?;
    if let Some(bad) = npy_name_err(path) {
        return Ok(bad);
    }
    let Ok(bytes) = std::fs::read(path.as_str()) else { return Ok(npy_err(path, "cannot open")) };
    if bytes.len() < 8 || &bytes[..6] != b"\x93NUMPY" {
        return Ok(npy_err(path, "not a .npy file"));
    }
    let (hlen, start) = if bytes[6] == 1 {
        if bytes.len() < 10 {
            return Ok(npy_err(path, "truncated header"));
        }
        (u16::from_le_bytes([bytes[8], bytes[9]]) as usize, 10)
    } else {
        if bytes.len() < 12 {
            return Ok(npy_err(path, "truncated header"));
        }
        (u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize, 12)
    };
    if bytes.len() - start < hlen {
        return Ok(npy_err(path, "truncated header"));
    }
    let h = &bytes[start..start + hlen];
    let h = &h[..h.iter().position(|&c| c == 0).unwrap_or(h.len())];
    // a descr of 1 to 15 printable characters, or none
    let mut descr: &[u8] = b"";
    if let Some(d) = find_bytes(h, b"'descr'") {
        if let Some(q) = h[d + 7..].iter().position(|&c| c == b'\'').map(|q| d + 7 + q) {
            if let Some(e) = h[q + 1..].iter().position(|&c| c == b'\'') {
                if e < 16 {
                    descr = &h[q + 1..q + 1 + e];
                }
            }
        }
    }
    if descr.iter().any(|&c| !(0x20..=0x7e).contains(&c)) {
        descr = b"";
    }
    let descr = std::str::from_utf8(descr).unwrap_or("");
    let fortran = find_bytes(h, b"'fortran_order': True").is_some();
    let shape = match npy_shape(h) {
        Ok(s) => s,
        Err(many) => return Ok(npy_err(path, if many { "the shape has more than 32 dimensions" } else { "malformed shape in the header" })),
    };
    let want = npy_descr(kind);
    let b = descr.as_bytes();
    let dtype_ok = want.is_some_and(|w| !b.is_empty() && b[1..] == w.as_bytes()[1..] && matches!(b[0], b'<' | b'|' | b'='));
    if !dtype_ok || shape.len() as i64 != rank || fortran {
        let msg = if fortran {
            "Fortran-order arrays are not read".to_string()
        } else {
            format!("holds a {} array of rank {}, not the {} of rank {} expected", if descr.is_empty() { "?" } else { descr }, shape.len(), want.unwrap_or("?"), rank)
        };
        return Ok(npy_err(path, &msg));
    }
    let w = kind_width(kind);
    let Some(nbytes) = npy_bytes(&shape, w) else { return Ok(npy_err(path, "the shape is too large")) };
    let body = &bytes[start + hlen..];
    if body.len() < nbytes {
        return Ok(npy_err(path, "truncated data"));
    }
    let data = body[..nbytes].chunks_exact(w).map(|b| elem_from(kind, b)).collect();
    Ok(enum_val("Result", "Ok", vec![array_val(kind, shape, data)]))
}

/// `load_npy` called without the type the MIR passes (never, for a
/// checked program).
pub(crate) fn bi_load_npy_untyped(_i: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Err(type_error("load_npy() needs the type of its result".to_string()))
}

/// map_npy(path) (`__map_npy(path, kind, rank)`): the interpreter reads
/// the file (it does not map it); the array is read-only, as mapped.
pub(crate) fn bi_map_npy(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let r = bi_load_npy(interp, args)?;
    if let Value::Enum(e) = &r {
        if let (true, Some(Value::Array(a))) = (e.variant == "Ok", e.payload.first()) {
            let ro = ArrayVal {
                kind: a.kind,
                shape: a.shape.clone(),
                strides: a.strides.clone(),
                offset: a.offset,
                data: a.data.clone(),
                readonly: true,
            };
            return Ok(enum_val("Result", "Ok", vec![Value::Array(Rc::new(ro))]));
        }
    }
    Ok(r)
}

/// An array's kind, shape and elements in C order, little-endian at
/// the kind's width (std.python's `py_set_array`).
pub(crate) fn array_bytes(v: &Value) -> (char, Vec<i64>, Vec<u8>) {
    let a = array_of(v);
    let mut out = Vec::new();
    for e in a.elements().iter() {
        elem_bytes(a.kind, e, &mut out);
    }
    (a.kind, a.shape.clone(), out)
}

/// A read-only array of a kind and shape over C-order elements (std.python's
/// `py_eval_array`: the interpreter copies the buffer it would borrow).
pub(crate) fn array_from_bytes(kind: char, shape: Vec<i64>, bytes: &[u8]) -> Value {
    let w = kind_width(kind);
    let data = bytes.chunks_exact(w).map(|b| elem_from(kind, b)).collect();
    let strides = row_major(&shape);
    Value::Array(Rc::new(ArrayVal { kind, shape, strides, offset: 0, data: Rc::new(RefCell::new(data)), readonly: true }))
}

/// `lo:hi` in a multi-axis subscript: a range carrying the bounds.
pub(crate) fn bi_slice(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "slice")?;
    Ok(Value::Range(int_of(&args[0])?, int_of(&args[1])?, 1))
}

/// The interpreter's implementation of the ndarray table functions.
pub(crate) fn table_builtin(name: &str) -> Option<NativeFn> {
    Some(match name {
        "__ndarray1" => bi_ndarray1,
        "__ndarray2" => bi_ndarray2,
        "__load_npy" => bi_load_npy,
        "__map_npy" => bi_map_npy,
        "__slice" => bi_slice,
        "matmul" => bi_matmul,
        "inv" => bi_inv,
        "eigh" => bi_eigh,
        "__array_pow" => bi_array_pow,
        "save_npy" => bi_save_npy,
        "py_set_array" => super::pyembed::bi_py_set_array,
        "__py_eval_array" => super::pyembed::bi_py_eval_array,
        _ => return None,
    })
}

#[cfg(test)]
mod eigh_tests {
    /// The interpreter's fallback eigensolver gives runtime/c/platform.c's
    /// values bit for bit on every target (the C one, run on this matrix
    /// on ARM64 macOS and on x86-64, printed them): both take their hypot
    /// from CORE-MATH (correctly rounded) and contract nothing. The sweep
    /// compares the two on each machine. And they are eigenpairs.
    #[test]
    fn eigh_fallback_matches_the_runtime() {
        let n = 60usize;
        let mut a = vec![0.0f64; n * n];
        let mut s: u32 = 1;
        for i in 0..n {
            for j in 0..=i {
                s = s.wrapping_mul(1103515245).wrapping_add(12345);
                let x = ((s >> 8) % 1000) as f64 / 100.0 - 5.0;
                a[i * n + j] = x;
                a[j * n + i] = x;
            }
        }
        let mut v = a.clone();
        let mut d = vec![0.0f64; n];
        super::eigh_fallback(n, &mut v, &mut d);
        let want: [(f64, f64); 2] = [(d[0], -42.428850866482435), (d[n - 1], 40.923262477009033)];
        for (got, w) in want {
            assert_eq!(got.to_bits(), w.to_bits(), "{} against {}", got, w);
        }
        for k in 0..n {
            for i in 0..n {
                let t: f64 = (0..n).map(|j| a[i * n + j] * v[j * n + k]).sum();
                assert!((t - d[k] * v[i * n + k]).abs() < 1e-12);
            }
        }
    }
}

/// The std.math function of a name applied to every element of a float
/// or float32 array: a new array of its shape. A float32 element's result
/// is runtime/c/math.c's, as compiled code computes it: CORE-MATH's float32
/// function (correctly rounded at float32, which the float function's
/// result rounded again is not on every input).
pub(crate) fn map_math1(a: &Value, name: &str) -> InterpResult<Value> {
    let a = array_of(a);
    let f = |x: f64| crate::num::math1(name, x);
    let vals: Vec<Value> = a
        .elements()
        .iter()
        .map(|v| match v {
            Value::Float(x) => Value::Float(f(*x)),
            Value::FloatN(k, x) if *k == crate::num::Num::F32 => Value::FloatN(*k, crate::num::math1_f32(name, *x as f32) as f64),
            Value::FloatN(k, x) => Value::FloatN(*k, k.round(f(*x))),
            other => other.clone(),
        })
        .collect();
    Ok(array_val(a.kind, a.shape.clone(), vals))
}
