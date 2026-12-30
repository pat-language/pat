//! `std.python` in the interpreter: libpython is dlopen'ed on the first
//! call (PAT_LIBPYTHON, else the candidates `python3` reports) and its
//! C API is called through the FFI shim — the same behavior as the
//! runtime's `pat_py_run` / `pat_py_eval`. Errors come back as the
//! Python exception's text in a ValueError (nothing is printed).

use super::ffi;
use super::*;
use crate::ast::FfiKind;
use std::cell::RefCell;

const PY_FILE_INPUT: i64 = 257;
const PY_EVAL_INPUT: i64 = 258;

/// The python3 snippet listing libpython candidates (one per line).
const CANDIDATES: &str = "import sysconfig as s, os\nc = []\nl = s.get_config_var('LIBDIR') or ''\nv = s.get_config_var('VERSION') or ''\nfor suf in ('.dylib', '.so'):\n    c.append(os.path.join(l, 'libpython' + v + suf))\ni = s.get_config_var('INSTSONAME')\nif i: c.append(os.path.join(l, i))\np = s.get_config_var('PYTHONFRAMEWORKPREFIX'); d = s.get_config_var('LDLIBRARY')\nif p and d: c.append(os.path.join(p, d))\nprint('\\n'.join(c))\n";

struct Py {
    handle: usize,
    initialize: ExternFnVal,
    is_initialized: ExternFnVal,
    add_module: ExternFnVal,
    module_dict: ExternFnVal,
    run_string: ExternFnVal,
    object_str: ExternFnVal,
    as_utf8: ExternFnVal,
    get_raised: ExternFnVal,
    dec_ref: ExternFnVal,
}

thread_local! {
    static PY: RefCell<Option<Rc<Py>>> = RefCell::new(None);
}

fn panic_err(msg: &str) -> Signal {
    Signal::Panic(exception("RuntimeError", msg))
}

fn load() -> InterpResult<Rc<Py>> {
    if let Some(p) = PY.with(|c| c.borrow().clone()) {
        return Ok(p);
    }
    #[cfg(windows)]
    if cfg!(windows) {
        return Err(win::unsupported("std.python"));
    }
    let mut handle = None;
    if let Ok(env) = std::env::var("PAT_LIBPYTHON") {
        if !env.is_empty() {
            handle = ffi::load_library(&env);
        }
    }
    if handle.is_none() {
        if let Ok(out) = std::process::Command::new("python3").args(["-c", CANDIDATES]).output() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let line = line.trim();
                if !line.is_empty() {
                    handle = ffi::load_library(line);
                    if handle.is_some() {
                        break;
                    }
                }
            }
        }
    }
    let h = handle.ok_or_else(|| panic_err("python: libpython not found (set PAT_LIBPYTHON to its path)"))?;
    let sym = |name: &str, params: Vec<FfiKind>, ret: FfiKind| -> InterpResult<ExternFnVal> {
        let addr = ffi::symbol_in(h, name).ok_or_else(|| {
            panic_err(&format!("python: symbol {} not found in libpython (Python >= 3.12 is required)", name))
        })?;
        Ok(ffi::extern_at(name, addr, params, ret))
    };
    let p = FfiKind::Ptr { owned: false };
    let py = Rc::new(Py {
        handle: h,
        initialize: sym("Py_Initialize", vec![], FfiKind::None)?,
        is_initialized: sym("Py_IsInitialized", vec![], FfiKind::Int)?,
        add_module: sym("PyImport_AddModule", vec![FfiKind::Str], p)?,
        module_dict: sym("PyModule_GetDict", vec![p], p)?,
        run_string: sym("PyRun_String", vec![FfiKind::Str, FfiKind::Int, p, p], p)?,
        object_str: sym("PyObject_Str", vec![p], p)?,
        as_utf8: sym("PyUnicode_AsUTF8", vec![p], FfiKind::Str)?,
        get_raised: sym("PyErr_GetRaisedException", vec![], p)?,
        dec_ref: sym("Py_DecRef", vec![p], FfiKind::None)?,
    });
    if let Value::Int(0) = ffi::call(&py.is_initialized, vec![])? {
        ffi::call(&py.initialize, vec![])?;
    }
    PY.with(|c| *c.borrow_mut() = Some(py.clone()));
    Ok(py)
}

fn ptr(addr: usize) -> Value {
    Value::Ptr(PtrVal::new(addr, false, None))
}

fn addr_of(v: &Value) -> usize {
    match v {
        Value::Ptr(p) => p.addr(),
        _ => 0,
    }
}

fn err_val(msg: &str) -> Value {
    enum_val("Result", "Err", vec![exception("ValueError", msg)])
}

/// The raised Python exception as a ValueError Err.
fn python_error(py: &Py) -> InterpResult<Value> {
    let exc = ffi::call(&py.get_raised, vec![])?;
    let mut msg = "python error".to_string();
    if addr_of(&exc) != 0 {
        let s = ffi::call(&py.object_str, vec![exc.clone()])?;
        if addr_of(&s) != 0 {
            if let Value::Str(m) = ffi::call(&py.as_utf8, vec![s.clone()])? {
                msg = m.to_string();
            }
            ffi::call(&py.dec_ref, vec![s])?;
        }
        ffi::call(&py.dec_ref, vec![exc])?;
    }
    Ok(err_val(&msg))
}

fn main_dict(py: &Py) -> InterpResult<Value> {
    let m = ffi::call(&py.add_module, vec![Value::Str(Rc::new("__main__".to_string()))])?;
    ffi::call(&py.module_dict, vec![m])
}

fn run(py: &Py, code: &str, mode: i64) -> InterpResult<Value> {
    let g = main_dict(py)?;
    ffi::call(&py.run_string, vec![Value::Str(Rc::new(code.to_string())), Value::Int(mode), g.clone(), g])
}

/// `py_run(code) -> Result[none, ValueError]`
pub(crate) fn bi_py_run(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let code = match one_arg(args, "py_run")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("py_run() expects a str, got {}", type_name(&other)))),
    };
    let py = load()?;
    let r = run(&py, &code, PY_FILE_INPUT)?;
    if addr_of(&r) == 0 {
        return python_error(&py);
    }
    ffi::call(&py.dec_ref, vec![r])?;
    Ok(enum_val("Result", "Ok", vec![Value::None]))
}

/// `py_eval(expr) -> Result[str, ValueError]`
pub(crate) fn bi_py_eval(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let expr = match one_arg(args, "py_eval")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("py_eval() expects a str, got {}", type_name(&other)))),
    };
    let py = load()?;
    let r = run(&py, &expr, PY_EVAL_INPUT)?;
    if addr_of(&r) == 0 {
        return python_error(&py);
    }
    let s = ffi::call(&py.object_str, vec![r.clone()])?;
    if addr_of(&s) == 0 {
        ffi::call(&py.dec_ref, vec![r])?;
        return python_error(&py);
    }
    let text = match ffi::call(&py.as_utf8, vec![s.clone()])? {
        Value::Str(m) => m.to_string(),
        _ => String::new(),
    };
    ffi::call(&py.dec_ref, vec![s])?;
    ffi::call(&py.dec_ref, vec![r])?;
    Ok(enum_val("Result", "Ok", vec![Value::Str(Rc::new(text))]))
}

fn ptr_unused() -> Value {
    ptr(0)
}

// ----- arrays to and from NumPy -----

use std::os::raw::{c_char, c_int, c_void};

type PyObj = *mut c_void;

/// Python's Py_buffer (its layout is part of the stable C API).
#[repr(C)]
struct PyBuf {
    buf: *mut c_void,
    obj: PyObj,
    len: isize,
    itemsize: isize,
    readonly: c_int,
    ndim: c_int,
    format: *const c_char,
    shape: *const isize,
    strides: *const isize,
    suboffsets: *const isize,
    internal: *mut c_void,
}

const PY_BUF_FORMAT: c_int = 0x0004;
const PY_BUF_C_CONTIGUOUS: c_int = 0x0038;
const PY_BUF_READ: c_int = 0x100;

/// The C API called directly (the calls the FFI shim has no kinds for:
/// buffers, memoryviews).
struct Raw {
    dec_ref: unsafe extern "C" fn(PyObj),
    memoryview: unsafe extern "C" fn(*mut c_char, isize, c_int) -> PyObj,
    dict_new: unsafe extern "C" fn() -> PyObj,
    dict_set: unsafe extern "C" fn(PyObj, *const c_char, PyObj) -> c_int,
    object_type: unsafe extern "C" fn(PyObj) -> PyObj,
    object_str: unsafe extern "C" fn(PyObj) -> PyObj,
    as_utf8: unsafe extern "C" fn(PyObj) -> *const c_char,
    get_buffer: unsafe extern "C" fn(PyObj, *mut PyBuf, c_int) -> c_int,
    release_buffer: unsafe extern "C" fn(*mut PyBuf),
    get_raised: unsafe extern "C" fn() -> PyObj,
}

fn raw(py: &Py) -> InterpResult<Raw> {
    let sym = |name: &str| -> InterpResult<usize> {
        ffi::symbol_in(py.handle, name).ok_or_else(|| {
            panic_err(&format!("python: symbol {} not found in libpython (Python >= 3.12 is required)", name))
        })
    };
    // SAFETY: each address is the libpython function of that name, whose
    // C signature the field's type spells.
    unsafe {
        Ok(Raw {
            dec_ref: std::mem::transmute::<usize, _>(sym("Py_DecRef")?),
            memoryview: std::mem::transmute::<usize, _>(sym("PyMemoryView_FromMemory")?),
            dict_new: std::mem::transmute::<usize, _>(sym("PyDict_New")?),
            dict_set: std::mem::transmute::<usize, _>(sym("PyDict_SetItemString")?),
            object_type: std::mem::transmute::<usize, _>(sym("PyObject_Type")?),
            object_str: std::mem::transmute::<usize, _>(sym("PyObject_Str")?),
            as_utf8: std::mem::transmute::<usize, _>(sym("PyUnicode_AsUTF8")?),
            get_buffer: std::mem::transmute::<usize, _>(sym("PyObject_GetBuffer")?),
            release_buffer: std::mem::transmute::<usize, _>(sym("PyBuffer_Release")?),
            get_raised: std::mem::transmute::<usize, _>(sym("PyErr_GetRaisedException")?),
        })
    }
}

/// A storage kind's NumPy dtype.
fn np_dtype(kind: char) -> Option<&'static str> {
    Some(match kind {
        'i' => "int64",
        'f' => "float64",
        '1' => "int8",
        '2' => "int16",
        '4' => "int32",
        'B' => "uint8",
        'H' => "uint16",
        'I' => "uint32",
        'Q' => "uint64",
        'e' => "float16",
        'F' => "float32",
        _ => return None,
    })
}

/// A storage kind's pat element type.
fn elem_type(kind: char) -> &'static str {
    match kind {
        'i' => "int",
        'f' => "float",
        'g' => "bfloat16",
        k => np_dtype(k).unwrap_or("?"),
    }
}

/// Does a buffer's element format (the struct module's syntax, in the
/// host's byte order) hold the storage kind's numbers?
fn format_ok(format: &str, kind: char, itemsize: isize) -> bool {
    let f = format.strip_prefix(['@', '=', '<']).unwrap_or(format);
    let mut cs = f.chars();
    let (Some(c), None) = (cs.next(), cs.next()) else { return false };
    let cat = match c {
        'b' | 'h' | 'i' | 'l' | 'q' | 'n' => 0,
        'B' | 'H' | 'I' | 'L' | 'Q' | 'N' => 1,
        'e' | 'f' | 'd' => 2,
        _ => return false,
    };
    let (want, width) = match kind {
        'i' => (0, 8),
        '1' => (0, 1),
        '2' => (0, 2),
        '4' => (0, 4),
        'B' => (1, 1),
        'H' => (1, 2),
        'I' => (1, 4),
        'Q' => (1, 8),
        'f' => (2, 8),
        'F' => (2, 4),
        'e' => (2, 2),
        _ => return false,
    };
    cat == want && itemsize == width
}

/// `py_set_array(name, a) -> Result[none, ValueError]`: `a` copied into a
/// new NumPy array bound to `name` in `__main__`.
pub(crate) fn bi_py_set_array(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "py_set_array")?;
    let name = match &args[0] {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("py_set_array() expects a str, got {}", type_name(other)))),
    };
    let py = load()?;
    let r = raw(&py)?;
    let (kind, shape, bytes) = super::array::array_bytes(&args[1]);
    let Some(descr) = super::array::npy_descr(kind) else {
        return Ok(err_val(&format!("{} has no NumPy dtype", elem_type(kind))));
    };
    let dims: String = shape.iter().map(|d| format!("{},", d)).collect();
    let code = format!("__import__('numpy').frombuffer(m, dtype='{}').reshape(({})).copy()", descr, dims);
    let Ok(cname) = std::ffi::CString::new(name) else {
        return Ok(err_val("py_set_array: the name holds a NUL byte"));
    };
    let empty = [0u8; 1];
    let data = if bytes.is_empty() { empty.as_ptr() } else { bytes.as_ptr() };
    // SAFETY: the memoryview reads `bytes` (alive to the end of this
    // function) and is dropped with `loc` before; the result is a copy.
    unsafe {
        let mv = (r.memoryview)(data as *mut c_char, bytes.len() as isize, PY_BUF_READ);
        if mv.is_null() {
            return python_error(&py);
        }
        let loc = (r.dict_new)();
        if loc.is_null() || (r.dict_set)(loc, c"m".as_ptr(), mv) != 0 {
            (r.dec_ref)(mv);
            if !loc.is_null() {
                (r.dec_ref)(loc);
            }
            return python_error(&py);
        }
        (r.dec_ref)(mv);
        let g = main_dict(&py)?;
        let res = ffi::call(&py.run_string, vec![Value::Str(Rc::new(code)), Value::Int(PY_EVAL_INPUT), g.clone(), ptr(loc as usize)])?;
        (r.dec_ref)(loc);
        let res = addr_of(&res) as PyObj;
        if res.is_null() {
            return python_error(&py);
        }
        let bad = (r.dict_set)(addr_of(&g) as PyObj, cname.as_ptr(), res);
        (r.dec_ref)(res);
        if bad != 0 {
            return python_error(&py);
        }
    }
    Ok(enum_val("Result", "Ok", vec![Value::None]))
}

/// `py_eval_array(expr)` (`__py_eval_array(expr, kind, rank)`) ->
/// `Result[ndarray[T, N], ValueError]`: the value's buffer, read-only. The
/// compiled modes borrow it; the interpreter copies it.
pub(crate) fn bi_py_eval_array(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 3, "py_eval_array")?;
    let expr = match &args[0] {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("py_eval_array() expects a str, got {}", type_name(other)))),
    };
    let (Value::Int(kind), Value::Int(rank)) = (&args[1], &args[2]) else {
        return Err(type_error("py_eval_array() needs the type of its result".to_string()));
    };
    let (kind, rank) = (*kind as u8 as char, *rank);
    let py = load()?;
    let r = raw(&py)?;
    let tyname = format!("ndarray[{}, {}]", elem_type(kind), rank);
    let Some(dtype) = np_dtype(kind) else {
        return Ok(err_val(&format!("{} has no NumPy dtype", elem_type(kind))));
    };
    let obj = run(&py, &expr, PY_EVAL_INPUT)?;
    let obj = addr_of(&obj) as PyObj;
    if obj.is_null() {
        return python_error(&py);
    }
    // SAFETY: `obj` is a new reference; the buffer is released before
    // return, after its elements are copied.
    unsafe {
        let mut b: PyBuf = std::mem::zeroed();
        if (r.get_buffer)(obj, &mut b, PY_BUF_C_CONTIGUOUS | PY_BUF_FORMAT) != 0 {
            let exc = (r.get_raised)();
            if !exc.is_null() {
                (r.dec_ref)(exc);
            }
            let t = (r.object_type)(obj);
            let ts = if t.is_null() { std::ptr::null_mut() } else { (r.object_str)(t) };
            let tn = if ts.is_null() { std::ptr::null() } else { (r.as_utf8)(ts) };
            let tn = if tn.is_null() { "?".to_string() } else { std::ffi::CStr::from_ptr(tn).to_string_lossy().into_owned() };
            if !ts.is_null() {
                (r.dec_ref)(ts);
            }
            if !t.is_null() {
                (r.dec_ref)(t);
            }
            (r.dec_ref)(obj);
            return Ok(err_val(&format!(
                "expected a C-contiguous array for {} (np.ascontiguousarray(x, dtype=np.{}) makes one), got {}",
                tyname, dtype, tn
            )));
        }
        (r.dec_ref)(obj);
        let format = if b.format.is_null() { "B".to_string() } else { std::ffi::CStr::from_ptr(b.format).to_string_lossy().into_owned() };
        if !format_ok(&format, kind, b.itemsize) {
            let itemsize = b.itemsize;
            (r.release_buffer)(&mut b);
            return Ok(err_val(&format!("expected elements of dtype {} for {}, got format '{}' of {} bytes", dtype, tyname, format, itemsize)));
        }
        if b.ndim as i64 != rank {
            let ndim = b.ndim;
            (r.release_buffer)(&mut b);
            return Ok(err_val(&format!("expected {} dimensions for {}, got {}", rank, tyname, ndim)));
        }
        let shape: Vec<i64> = (0..b.ndim as usize).map(|d| *b.shape.add(d) as i64).collect();
        let bytes: &[u8] = if b.len == 0 { &[] } else { std::slice::from_raw_parts(b.buf as *const u8, b.len as usize) };
        let out = super::array::array_from_bytes(kind, shape, bytes);
        (r.release_buffer)(&mut b);
        Ok(enum_val("Result", "Ok", vec![out]))
    }
}

/// `py_eval_array` called without the type the MIR passes (never, for a
/// checked program).
pub(crate) fn bi_py_eval_array_untyped(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Err(type_error("py_eval_array() needs the type of its result".to_string()))
}
