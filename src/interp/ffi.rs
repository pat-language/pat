//! The interpreter's C FFI: `extern "C"` functions are resolved in the
//! running process with `dlsym` (libc, libm, and whatever the process
//! links) and called through a shim shaped by the signature's register
//! classes.
//!
//! The shim relies on the calling conventions pat targets (AArch64 AAPCS,
//! x86-64 System V; Windows's, where a register goes with an argument's
//! place, has its own in win.rs): integer-class arguments (int, bool, str, ptr) and
//! floating-point arguments go to separate register files in order, so a
//! C function `(int64_t, double, int64_t)` receives the same registers as
//! `(int64_t, int64_t, double)` — every signature with up to 6 integer
//! and 4 floating arguments is called through a function type with the
//! integers first. Variadic functions (`printf`) are NOT supported: on
//! AArch64 their variadic arguments go on the stack. `int` is int64_t:
//! a C function returning a 32-bit `int` leaves the upper bits
//! unspecified — declare `long`-returning functions (`labs`, not `abs`).

use super::*;
use crate::ast::{ffi_kind_of, ExternFn, FfiKind};
use std::ffi::{CStr, CString};
#[cfg(unix)]
use std::os::raw::c_int;
use std::os::raw::{c_char, c_void};

extern "C" {
    #[cfg(unix)]
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    #[cfg(unix)]
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn free(p: *mut c_void);
}

/// dlsym's handle for every library loaded so far, the RTLD_GLOBAL ones
/// included (glibc's `dlopen(NULL)` handle sees only the program and its
/// own dependencies).
#[cfg(target_os = "macos")]
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
#[cfg(all(unix, not(target_os = "macos")))]
const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();

#[cfg(unix)]
const RTLD_NOW: c_int = 2;
/// a loaded library's symbols visible to later lookups (the value
/// differs between the systems' headers)
#[cfg(target_os = "macos")]
const RTLD_GLOBAL: c_int = 8;
#[cfg(all(unix, not(target_os = "macos")))]
const RTLD_GLOBAL: c_int = 0x100;

/// dlopen a shared library; its handle, or None.
#[cfg(unix)]
pub fn load_library(path: &str) -> Option<usize> {
    let c = CString::new(path).ok()?;
    let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
    if h.is_null() {
        None
    } else {
        Some(h as usize)
    }
}

#[cfg(windows)]
pub fn load_library(path: &str) -> Option<usize> {
    win::load_library(path)
}

/// Is an extern function's C symbol available in the process (libc,
/// libm, a library loaded with `pat run --link`)?
pub fn process_has_symbol(name: &str) -> bool {
    symbol_address(crate::codegen::extern_symbol(name)) != 0
}

/// A C symbol's address in the process, for the JIT's code (0: none).
#[cfg(windows)]
pub fn symbol_address(name: &str) -> usize {
    win::symbol_of_runtime(name)
}

/// A C symbol's address in the process (0: none).
#[cfg(unix)]
pub fn symbol_address(name: &str) -> usize {
    let Ok(c) = CString::new(name) else { return 0 };
    unsafe { dlsym(RTLD_DEFAULT, c.as_ptr()) as usize }
}

/// `v` as a C integer of `bits` bits, extended to 64 (sign or zero).
fn narrow(v: i64, bits: u8, signed: bool) -> i64 {
    let shift = 64 - bits as u32;
    if signed {
        (v << shift) >> shift
    } else {
        ((v as u64) << shift >> shift) as i64
    }
}

/// dlsym in a loaded library.
#[cfg(windows)]
pub(crate) use win::symbol_in;

/// dlsym in a loaded library.
#[cfg(unix)]
pub(crate) fn symbol_in(handle: usize, name: &str) -> Option<usize> {
    let c = CString::new(name).ok()?;
    let p = unsafe { dlsym(handle as *mut c_void, c.as_ptr()) } as usize;
    if p == 0 {
        None
    } else {
        Some(p)
    }
}

/// A callable over a C function at `addr` with the given signature.
pub(crate) fn extern_at(name: &str, addr: usize, params: Vec<FfiKind>, ret: FfiKind) -> ExternFnVal {
    ExternFnVal { name: name.to_string(), params, ret, ret_num: None, ret_elem: None, addr }
}

#[cfg(unix)]
extern "C" {
    fn fclose(f: *mut c_void) -> c_int;
    fn fflush(f: *mut c_void) -> c_int;
    fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
    fn fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
}

/// pat_files_settle, pat_fclose, pat_fopen and pat_fdopen
/// (runtime/c/platform.c) take one lock;
/// the stand-ins take this one.
#[cfg(unix)]
static STREAMS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
extern "C" fn stand_in_files_settle() {
    let _g = STREAMS.lock();
    unsafe {
        fflush(std::ptr::null_mut());
    }
}

#[cfg(unix)]
extern "C" fn stand_in_fclose(f: *mut c_void) -> c_int {
    let _g = STREAMS.lock();
    unsafe { fclose(f) }
}

#[cfg(unix)]
extern "C" fn stand_in_fopen(path: *const c_char, mode: *const c_char) -> *mut c_void {
    let _g = STREAMS.lock();
    unsafe { fopen(path, mode) }
}

#[cfg(unix)]
extern "C" fn stand_in_fdopen(fd: i64, mode: *const c_char) -> *mut c_void {
    let _g = STREAMS.lock();
    unsafe { fdopen(fd as c_int, mode) }
}

/// The stream, or minus the errno.
#[cfg(unix)]
extern "C" fn stand_in_fs_fopen(path: *const c_char, _n: i64, mode: *const c_char) -> i64 {
    let f = stand_in_fopen(path, mode);
    if f.is_null() { -last_errno() } else { f as i64 }
}

/// 0, or the errno.
#[cfg(unix)]
extern "C" fn stand_in_stream_write(f: *mut c_void, p: *const u8, n: i64) -> i64 {
    extern "C" {
        fn fwrite(p: *const u8, size: usize, n: usize, f: *mut c_void) -> usize;
    }
    if unsafe { fwrite(p, 1, n as usize, f) } == n as usize { 0 } else { last_errno() }
}

/// The errno of the call that just failed.
#[cfg(unix)]
fn last_errno() -> i64 {
    std::io::Error::last_os_error().raw_os_error().map_or(5, i64::from)
}

#[cfg(unix)]
extern "C" fn stand_in_stream_number(f: *mut c_void) -> i64 {
    extern "C" {
        fn fileno(f: *mut c_void) -> c_int;
    }
    unsafe { fileno(f) as i64 }
}

/// The address of a stand-in for a runtime function std modules call,
/// in a process without the C runtime (the library's unit tests run std
/// modules in the interpreter); 0 for any other name.
#[cfg(unix)]
fn runtime_stand_in(sym: &str) -> usize {
    match sym {
        "pat_files_settle" => stand_in_files_settle as usize,
        "pat_fclose" => stand_in_fclose as usize,
        "pat_fopen" => stand_in_fopen as usize,
        "pat_fs_fopen" => stand_in_fs_fopen as usize,
        "pat_stream_write" => stand_in_stream_write as usize,
        "pat_fdopen" => stand_in_fdopen as usize,
        "pat_stream_number" => stand_in_stream_number as usize,
        _ => 0,
    }
}

/// Close a stream that `pat_fdopen` made, with the runtime's function (it
/// keeps a record of the streams open for writing).
///
/// # Safety
/// `f` is such a stream, open.
#[cfg(unix)]
pub(crate) unsafe fn stream_close(f: *mut c_void) {
    let addr = match dlsym(RTLD_DEFAULT, c"pat_fclose".as_ptr()) as usize {
        0 => runtime_stand_in("pat_fclose"),
        at => at,
    };
    let close: extern "C" fn(*mut c_void) -> c_int = std::mem::transmute(addr);
    close(f);
}

/// Resolve an `extern "C"` declaration to a callable value.
pub(crate) fn resolve(f: &ExternFn) -> InterpResult<Value> {
    let mut params = Vec::new();
    for p in &f.params {
        if let ParamKind::Normal { ty, .. } = &p.kind {
            match ffi_kind_of(ty) {
                Some(k) => params.push(k),
                None => return Err(type_error(format!("extern function `{}`: a parameter type is not FFI-safe", f.name))),
            }
        }
    }
    let ret = ffi_kind_of(&f.ret)
        .ok_or_else(|| type_error(format!("extern function `{}`: the return type is not FFI-safe", f.name)))?;
    let n_int = params.iter().filter(|k| !matches!(k, FfiKind::Float | FfiKind::Float32)).count();
    let n_float = params.len() - n_int;
    if n_int > 6 || n_float > 4 {
        return Err(type_error(format!(
            "extern function `{}`: the interpreter supports up to 6 integer-class and 4 float arguments",
            f.name
        )));
    }
    let symbol = crate::codegen::extern_symbol(&f.name);
    // on Windows the C runtime's functions, which `pat` holds, and the
    // stand-ins for them elsewhere: some are for functions that Windows's C
    // library has, over names in another encoding
    #[cfg(windows)]
    let addr = match f.name.contains("__c_") {
        true if win::is_refused(symbol) => 0,
        true => [win::of_runtime(symbol), win::stand_in(symbol)].into_iter().find(|&a| a != 0).unwrap_or_else(|| win::symbol(symbol)),
        false => win::symbol_of_program(symbol),
    };
    #[cfg(unix)]
    let addr = match symbol_address(symbol) {
        0 => runtime_stand_in(symbol),
        at => at,
    };
    // (a runtime function without a stand-in on Windows: `call` says what is
    // not supported, in a program that comes to it)
    if addr == 0 && !(cfg!(windows) && f.name.contains("__c_")) {
        return Err(Signal::Panic(exception(
            "RuntimeError",
            &format!("extern function `{}` not found (load its library with `pat run --link <lib>`)", f.name),
        )));
    }
    let ret_num = crate::codegen::num_of_type_expr(&f.ret);
    let ret_elem = ptr_elem_of_type_expr(&f.ret);
    Ok(Value::ExternFn(Rc::new(ExternFnVal { name: f.name.clone(), params, ret, ret_num, ret_elem, addr })))
}

/// The elements of a declared `ptr[T]` / `own ptr[T]` (what the result
/// is indexed as): a scalar's, or a box type's; None for a simd's and for
/// any other type.
fn ptr_elem_of_type_expr(t: &Option<crate::ast::TypeExpr>) -> Option<super::PtrElem> {
    use crate::ast::TypeExpr;
    use super::PtrElem;
    match t {
        Some(TypeExpr::Own(inner)) => ptr_elem_of_type_expr(&Some((**inner).clone())),
        Some(TypeExpr::Generic { name, args }) if name == "ptr" && args.len() == 1 => match &args[0] {
            TypeExpr::Name(n) => match n.as_str() {
                "int" => Some(PtrElem::Int),
                "float" => Some(PtrElem::Float),
                "bool" => Some(PtrElem::Bool),
                "char" => Some(PtrElem::Char),
                "none" | "Never" => None,
                n => Some(match (crate::num::Num::from_name(n), crate::codegen::c_layout_size(&crate::check::Type::Class(n.to_string(), vec![]))) {
                    (Some(k), _) => PtrElem::Num(k),
                    (_, Some((size, _))) => PtrElem::Layout(size as u32),
                    _ => PtrElem::Boxed,
                }),
            },
            TypeExpr::Generic { name, .. } if name == "simd" => None,
            inner @ TypeExpr::Generic { name, .. } if name == "ptr" => Some(ptr_elem_of_type_expr(&Some(inner.clone())).map_or(PtrElem::Boxed, PtrElem::pointer)),
            _ => Some(PtrElem::Boxed),
        },
        _ => None,
    }
}

enum Raw {
    I(i64),
    F(f64),
}

/// Call a resolved extern function with pat values.
pub(crate) fn call(f: &ExternFnVal, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != f.params.len() {
        return Err(type_error(format!("{}() takes {} arguments", f.name, f.params.len())));
    }
    #[cfg(windows)]
    if f.addr == 0 {
        return Err(win::unsupported(&win::feature_of(crate::codegen::extern_symbol(&f.name))));
    }
    let mut ints: Vec<i64> = Vec::new();
    let mut floats: Vec<f64> = Vec::new();
    let mut keep: Vec<CString> = Vec::new();
    for (v, k) in args.iter().zip(f.params.iter()) {
        match (k, v) {
            (FfiKind::Int, Value::Int(i)) => ints.push(*i),
            // a narrow C integer: its value, extended in the register as
            // the C type says (the caller's duty)
            (FfiKind::IntN { bits, signed }, Value::Int(i) | Value::IntN(_, i)) => ints.push(narrow(*i, *bits, *signed)),
            // uint64: the same 64 bits
            (FfiKind::Int, Value::IntN(_, i)) => ints.push(*i),
            // a C float: its bits in the low half of the double register
            // (where the callee reads a float on arm64 and x86-64)
            (FfiKind::Float32, Value::FloatN(_, x)) => floats.push(f64::from_bits((*x as f32).to_bits() as u64)),
            (FfiKind::Float, Value::Float(x)) => floats.push(*x),
            (FfiKind::Float, Value::Int(i)) => floats.push(*i as f64),
            (FfiKind::Bool, Value::Bool(b)) => ints.push(*b as i64),
            (FfiKind::Str, Value::Str(s)) => {
                let c = CString::new(s.as_str()).map_err(|_| type_error("a str with a NUL byte cannot cross the C boundary".to_string()))?;
                ints.push(c.as_ptr() as i64);
                keep.push(c);
            }
            (FfiKind::Ptr { owned }, Value::Ptr(p)) => {
                ints.push(p.addr() as i64);
                if *owned {
                    // ownership transfers to C: no free at scope end
                    p.cell.owned.set(false);
                }
            }
            (k, other) => {
                return Err(type_error(format!(
                    "{}(): expected {:?}, got {}",
                    f.name,
                    k,
                    type_name(other)
                )))
            }
        }
    }
    let float_ret = matches!(f.ret, FfiKind::Float | FfiKind::Float32);
    // the register shapes `dispatch` calls (an `extern` declaration is
    // checked so when resolved; a pointer `extern_at` makes is checked
    // here)
    if ints.len() > 6 || floats.len() > 4 {
        return Err(type_error(format!("{}(): the interpreter calls C with up to 6 integer-class and 4 float arguments", f.name)));
    }
    #[cfg(unix)]
    let raw = dispatch(f.addr, &ints, &floats, float_ret);
    #[cfg(windows)]
    let raw = {
        // back in the declaration's order
        let (mut ints, mut floats) = (ints.iter(), floats.iter());
        let slot = |k: &FfiKind| match k {
            FfiKind::Float | FfiKind::Float32 => (floats.next().map_or(0, |x| x.to_bits()), true),
            _ => (ints.next().map_or(0, |i| *i as u64), false),
        };
        let slots: Vec<(u64, bool)> = f.params.iter().map(slot).collect();
        match win::dispatch(f.addr, &slots, float_ret) {
            (_, x) if float_ret => Raw::F(x),
            (i, _) => Raw::I(i as i64),
        }
    };
    drop(keep);
    Ok(match (f.ret, raw) {
        (FfiKind::Int, Raw::I(i)) => match f.ret_num {
            Some(k) => Value::IntN(k, i),
            None => Value::Int(i),
        },
        // the upper bits of a narrow result are unspecified
        (FfiKind::IntN { bits, signed }, Raw::I(i)) => match f.ret_num {
            Some(k) => Value::IntN(k, narrow(i, bits, signed)),
            None => Value::Int(narrow(i, bits, signed)),
        },
        (FfiKind::Float32, Raw::F(x)) => Value::FloatN(crate::num::Num::F32, f32::from_bits(x.to_bits() as u32) as f64),
        (FfiKind::Float, Raw::F(x)) => Value::Float(x),
        (FfiKind::Bool, Raw::I(i)) => Value::Bool((i & 0xff) != 0),
        (FfiKind::Str, Raw::I(i)) => {
            if i == 0 {
                Value::Str(Rc::new(String::new()))
            } else {
                let s = unsafe { CStr::from_ptr(i as *const c_char) }.to_string_lossy().into_owned();
                Value::Str(Rc::new(s))
            }
        }
        (FfiKind::Ptr { owned }, Raw::I(i)) => {
            Value::Ptr(PtrVal::new(i as usize, owned && i != 0, f.ret_elem))
        }
        (FfiKind::None, _) => Value::None,
        _ => Value::None,
    })
}

/// Free a pointer with the C allocator (an `own ptr` dropped).
pub(crate) fn free_ptr(addr: usize) {
    unsafe { free(addr as *mut c_void) }
}

/// The register-shaped call: integers first, then floats.
#[cfg(unix)]
fn dispatch(addr: usize, ints: &[i64], floats: &[f64], float_ret: bool) -> Raw {
    match (ints.len(), floats.len()) {
        (0, 0) => {
            if float_ret {
                let f: extern "C" fn() -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f())
            } else {
                let f: extern "C" fn() -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f())
            }
        }
        (0, 1) => {
            if float_ret {
                let f: extern "C" fn(f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(floats[0]))
            } else {
                let f: extern "C" fn(f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(floats[0]))
            }
        }
        (0, 2) => {
            if float_ret {
                let f: extern "C" fn(f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(floats[0], floats[1]))
            } else {
                let f: extern "C" fn(f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(floats[0], floats[1]))
            }
        }
        (0, 3) => {
            if float_ret {
                let f: extern "C" fn(f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(floats[0], floats[1], floats[2]))
            }
        }
        (0, 4) => {
            if float_ret {
                let f: extern "C" fn(f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (1, 0) => {
            if float_ret {
                let f: extern "C" fn(i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0]))
            } else {
                let f: extern "C" fn(i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0]))
            }
        }
        (1, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], floats[0]))
            } else {
                let f: extern "C" fn(i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], floats[0]))
            }
        }
        (1, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], floats[0], floats[1]))
            }
        }
        (1, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], floats[0], floats[1], floats[2]))
            }
        }
        (1, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (2, 0) => {
            if float_ret {
                let f: extern "C" fn(i64, i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1]))
            } else {
                let f: extern "C" fn(i64, i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1]))
            }
        }
        (2, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], floats[0]))
            } else {
                let f: extern "C" fn(i64, i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], floats[0]))
            }
        }
        (2, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], floats[0], floats[1]))
            }
        }
        (2, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], floats[0], floats[1], floats[2]))
            }
        }
        (2, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (3, 0) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2]))
            } else {
                let f: extern "C" fn(i64, i64, i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2]))
            }
        }
        (3, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], floats[0]))
            } else {
                let f: extern "C" fn(i64, i64, i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], floats[0]))
            }
        }
        (3, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, i64, i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], floats[0], floats[1]))
            }
        }
        (3, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, i64, i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], floats[0], floats[1], floats[2]))
            }
        }
        (3, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, i64, i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (4, 0) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3]))
            }
        }
        (4, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], floats[0]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], floats[0]))
            }
        }
        (4, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1]))
            }
        }
        (4, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1], floats[2]))
            }
        }
        (4, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (5, 0) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4]))
            }
        }
        (5, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0]))
            }
        }
        (5, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1]))
            }
        }
        (5, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1], floats[2]))
            }
        }
        (5, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (6, 0) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5]))
            }
        }
        (6, 1) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0]))
            }
        }
        (6, 2) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1]))
            }
        }
        (6, 3) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1], floats[2]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1], floats[2]))
            }
        }
        (6, 4) => {
            if float_ret {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64, f64, f64) -> f64 = unsafe { std::mem::transmute(addr) };
                Raw::F(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1], floats[2], floats[3]))
            } else {
                let f: extern "C" fn(i64, i64, i64, i64, i64, i64, f64, f64, f64, f64) -> i64 = unsafe { std::mem::transmute(addr) };
                Raw::I(f(ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], floats[0], floats[1], floats[2], floats[3]))
            }
        }
        (i, f) => unreachable!("a C call of {} integer and {} float arguments, refused by `call`", i, f),
    }
}
