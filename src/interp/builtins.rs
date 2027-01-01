//! Builtin functions and methods for the pat interpreter.

use super::*;

// ---------- builtin functions ----------

pub(crate) fn bi_print(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let mut parts = Vec::new();
    for a in &args {
        parts.push(interp.display_value(a)?);
    }
    let line = parts.join(" ");
    interp.out.borrow_mut().push_str(&line);
    interp.out.borrow_mut().push('\n');
    interp.output_written(false);
    Ok(Value::None)
}

/// `eprint(...)`: like print, to stderr — recorded with the stdout
/// offset so `emit_output` replays the two streams in program order
/// (under `pat run --interp`, written at once).
pub(crate) fn bi_eprint(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let mut parts = Vec::new();
    for a in &args {
        parts.push(interp.display_value(a)?);
    }
    let line = parts.join(" ");
    let at = interp.out.borrow().len();
    interp.err.borrow_mut().push((at, format!("{}\n", line)));
    interp.output_written(true);
    Ok(Value::None)
}

/// `flush()`: what `print` (and `eprint`) wrote reaches the streams now
/// (the interpreter keeps a program's output until it ends otherwise).
pub(crate) fn bi_flush(interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    interp.emit_output();
    Ok(Value::None)
}

/// `read_line() -> Result[str, IoError]`: one line from stdin (without
/// the newline); the empty string at EOF.
pub(crate) fn bi_read_line(interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    // what was printed (a prompt) reaches stdout first
    interp.output_written(true);
    let mut line = Vec::new();
    match FileReader::Stdin.read_until(b'\n', &mut line) {
        Ok(_) => Ok(enum_val("Result", "Ok", vec![Value::Str(Rc::new(text_line(&line)))])),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("read stdin: {}", e))])),
    }
}

/// `stdin() -> File` (std.io): standard input as a File, read through
/// the buffer `read_line` reads (a loop on it ends at the end of input,
/// and keeps empty lines).
pub(crate) fn bi_stdin(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(FileReader::Stdin))))))
}

/// `exists(path) -> bool`
pub(crate) fn bi_exists(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let path = match &one_arg(args, "exists")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("exists() path must be str, got {}", type_name(other)))),
    };
    Ok(Value::Bool(std::path::Path::new(&path).exists()))
}

/// `remove(path) -> Result[none, IoError]`
pub(crate) fn bi_remove(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let path = match &one_arg(args, "remove")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("remove() path must be str, got {}", type_name(other)))),
    };
    // C's remove: a file, or an empty directory (the compiled modes')
    let removed = match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir(&path),
        _ => std::fs::remove_file(&path),
    };
    match removed {
        Ok(()) => Ok(enum_val("Result", "Ok", vec![Value::None])),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &fs_err("remove", &path, e))])),
    }
}

/// A path argument of a std.fs function.
fn path_arg(v: &Value, f: &str) -> InterpResult<String> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(type_error(format!("{}() path must be str, got {}", f, type_name(other)))),
    }
}

/// The IoError text of a failed std.fs operation, as the compiled modes
/// word it: `read /etc/shadow: Permission denied (os error 13)`.
fn fs_err(what: &str, path: &str, e: std::io::Error) -> String {
    nul_err(what, path).unwrap_or_else(|| format!("{} {}: {}", what, path, e))
}

/// The IoError text that refuses a file's name for the NUL it holds, None
/// for another name (the runtime library's `__nul_error`, names.pat): the
/// NUL is written `\0`.
pub(crate) fn nul_err(what: &str, path: &str) -> Option<String> {
    let sep = if what.is_empty() { "" } else { " " };
    nul_refused(&format!("{}{}{}", what, sep, path), "file")
}

/// The same for a host's name, which `what` holds (`connect host:80`;
/// `__nul_host_error`).
pub(crate) fn nul_host_err(what: &str) -> Option<String> {
    nul_refused(what, "host")
}

/// `what` refused for the NUL it holds in the name of a `kind`, or None.
fn nul_refused(what: &str, kind: &str) -> Option<String> {
    what.contains('\0').then(|| format!("{}: {} name contained an unexpected NUL byte", what.replace('\0', "\\0"), kind))
}

/// Ok(v), or Err(IoError(msg)): a std.fs function's result.
fn io_result(r: Result<Value, String>) -> InterpResult<Value> {
    Ok(match r {
        Ok(v) => enum_val("Result", "Ok", vec![v]),
        Err(m) => enum_val("Result", "Err", vec![exception("IoError", &m)]),
    })
}

pub(crate) fn bi_mkdir(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "mkdir")?, "mkdir")?;
    io_result(std::fs::create_dir(&p).map(|_| Value::None).map_err(|e| fs_err("mkdir", &p, e)))
}

pub(crate) fn bi_makedirs(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "makedirs")?, "makedirs")?;
    io_result(std::fs::create_dir_all(&p).map(|_| Value::None).map_err(|e| fs_err("makedirs", &p, e)))
}

pub(crate) fn bi_rename(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error(format!("rename() takes 2 arguments, got {}", args.len())));
    }
    let (a, b) = (path_arg(&args[0], "rename")?, path_arg(&args[1], "rename")?);
    io_result(std::fs::rename(&a, &b).map(|_| Value::None).map_err(|e| fs_err("rename", &format!("{} to {}", a, b), e)))
}

pub(crate) fn bi_list_dir(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "list_dir")?, "list_dir")?;
    let names = std::fs::read_dir(&p).and_then(|rd| rd.map(|e| e.map(|e| e.file_name().into_encoded_bytes())).collect::<std::io::Result<Vec<Vec<u8>>>>());
    let r = names.map_err(|e| fs_err("list", &p, e)).map(|mut names| {
        // sorted by bytes, as the compiled modes
        names.sort();
        let items = names.into_iter().map(|n| Value::Str(Rc::new(String::from_utf8_lossy(&n).into_owned()))).collect();
        Value::List(Rc::new(std::cell::RefCell::new(items)))
    });
    io_result(r)
}

pub(crate) fn bi_is_dir(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "is_dir")?, "is_dir")?;
    Ok(Value::Bool(std::fs::metadata(&p).is_ok_and(|m| m.is_dir())))
}

pub(crate) fn bi_is_file(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "is_file")?, "is_file")?;
    Ok(Value::Bool(std::fs::metadata(&p).is_ok_and(|m| m.is_file())))
}

pub(crate) fn bi_file_size(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "file_size")?, "file_size")?;
    io_result(std::fs::metadata(&p).map(|m| Value::Int(m.len() as i64)).map_err(|e| fs_err("stat", &p, e)))
}

pub(crate) fn bi_mtime(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "mtime")?, "mtime")?;
    let r = std::fs::metadata(&p).and_then(|m| m.modified()).map_err(|e| fs_err("stat", &p, e)).map(|t| {
        let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        // nanoseconds, then seconds: the compiled modes' value
        Value::Float((d.as_secs() as i64 * 1_000_000_000 + d.subsec_nanos() as i64) as f64 / 1e9)
    });
    io_result(r)
}

pub(crate) fn bi_len(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "len")?;
    let v = sync_deref(&v).unwrap_or(v);
    let n = match v {
        Value::List(l) => l.borrow().len(),
        Value::Dict(d) => d.borrow().len(),
        Value::Set(s) => s.borrow().len(),
        Value::Str(s) => s.chars().count(),
        Value::Tuple(t) => t.len(),
        Value::Simd(l) => l.len(),
        Value::Array(a) => a.shape[0] as usize,
        // a count beyond an int's range (`range(-2**63, 2**63 - 1)`)
        Value::Range(a, b, c) => match i64::try_from(super::range_count(a, b, c)) {
            Ok(n) => n as usize,
            Err(_) => return Err(Signal::Panic(exception("RuntimeError", "integer overflow"))),
        },
        other => return Err(type_error(format!("len() not supported for {}", type_name(&other)))),
    };
    Ok(Value::Int(n as i64))
}

pub(crate) fn bi_int(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    interp.to_int(one_arg(args, "int")?)
}

/// `range(N)` / `range(lo, hi)` / `range(lo, hi, step)` -> a lazy range
/// (materialized; Python semantics — step > 0 counts up while < hi,
/// step < 0 counts down while > hi).
pub(crate) fn bi_range(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let int_arg = |v: &Value| match v {
        Value::Int(i) => Ok(*i),
        other => Err(type_error(format!("range() arguments must be int, found {}", type_name(other)))),
    };
    let (lo, hi, step) = match args.len() {
        1 => (0, int_arg(&args[0])?, 1),
        2 => (int_arg(&args[0])?, int_arg(&args[1])?, 1),
        3 => (int_arg(&args[0])?, int_arg(&args[1])?, int_arg(&args[2])?),
        _ => return Err(type_error("range() takes 1 to 3 arguments".to_string())),
    };
    if step == 0 {
        return Err(type_error("range() arg 3 must not be zero".to_string()));
    }
    Ok(Value::Range(lo, hi, step))
}

pub(crate) fn bi_float(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    interp.to_float(one_arg(args, "float")?)
}

pub(crate) fn bi_str(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "str")?;
    Ok(Value::Str(Rc::new(interp.display_value(&v)?)))
}

/// `type(x)` — the runtime type descriptor of `x`, comparable with `==`
/// against type names (`type(42) == int`).
pub(crate) fn bi_type(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "type")?;
    let kind = match &v {
        Value::Int(_) => TypeKind::Builtin("int"),
        Value::Float(_) => TypeKind::Builtin("float"),
        Value::IntN(k, _) | Value::FloatN(k, _) => TypeKind::Builtin(k.name()),
        Value::Simd(_) => TypeKind::Builtin("simd"),
        Value::Array(_) => TypeKind::Builtin("ndarray"),
        Value::Bool(_) => TypeKind::Builtin("bool"),
        Value::None => TypeKind::Builtin("none"),
        Value::Str(_) => TypeKind::Builtin("str"),
        Value::Char(_) => TypeKind::Builtin("char"),
        Value::List(_) => TypeKind::Builtin("list"),
        Value::Dict(_) => TypeKind::Builtin("dict"),
        Value::Set(_) => TypeKind::Builtin("set"),
        Value::Tuple(_) => TypeKind::Builtin("tuple"),
        Value::Range(..) => TypeKind::Builtin("range"),
        Value::Class(s) => TypeKind::Class(s.def.clone()),
        Value::Enum(e) => match interp.enums.get(&e.enum_name) {
            Some(def) => TypeKind::Enum(def.clone()),
            None => TypeKind::Named(e.enum_name.clone()),
        },
        Value::Exception(e) => TypeKind::Named(e.type_name.clone()),
        Value::MirClosure(_) | Value::MirFunction(_) => {
            TypeKind::Builtin("fn")
        }
        Value::Builtin(..) => TypeKind::Builtin("fn"),
        Value::BoundMethod(_) => TypeKind::Builtin("fn"),
        Value::Task(_) => TypeKind::Builtin("task"),
        Value::MirFuture(_) => TypeKind::Builtin("future"),
        Value::Type(_) => TypeKind::Builtin("type"),
        Value::Module(_) => TypeKind::Builtin("module"),
        Value::Native(_) => TypeKind::Builtin("native"),
        Value::Ptr(_) => TypeKind::Builtin("ptr"),
        Value::ExternFn(_) => TypeKind::Builtin("fn"),
    };
    Ok(Value::Type(Rc::new(TypeVal { kind })))
}

pub(crate) fn bi_open(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    // `open(path)` reads, as Python's
    if args.len() != 1 && args.len() != 2 {
        return Err(type_error("open() takes 1 or 2 arguments (path, mode)".to_string()));
    }
    let path = match &args[0] {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("open() path must be str, got {}", type_name(other)))),
    };
    let mode = match args.get(1) {
        None => "r".to_string(),
        Some(Value::Str(s)) => s.to_string(),
        Some(other) => return Err(type_error(format!("open() mode must be str, got {}", type_name(other)))),
    };
    let file = match mode.as_str() {
        // a directory is not a file (Python's open; the compiled modes')
        "r" => std::fs::File::open(&path).and_then(|f| match f.metadata() {
            Ok(m) if m.is_dir() => Err(std::io::Error::from_raw_os_error(21)), // EISDIR
            _ => Ok(f),
        }),
        "w" => std::fs::File::create(&path),
        "a" => std::fs::OpenOptions::new().append(true).create(true).open(&path),
        _ => return Err(type_error(format!("unknown open mode {:?}", mode))),
    };
    match file {
        Ok(f) => Ok(enum_val(
            "Result",
            "Ok",
            vec![Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(FileReader::disk(f))))))],
        )),
        Err(e) => Ok(enum_val(
            "Result",
            "Err",
            vec![exception("IoError", &fs_err("open", &path, e))],
        )),
    }
}

pub(crate) fn bi_read_file(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let path = match &one_arg(args, "read_file")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("read_file() path must be str, got {}", type_name(other)))),
    };
    let io_err = |m: String| Ok(enum_val("Result", "Err", vec![exception("IoError", &m)]));
    match std::fs::read(&path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(s) => Ok(enum_val("Result", "Ok", vec![Value::Str(Rc::new(s))])),
            Err(_) => io_err(format!("read {}: not UTF-8 text (read_bytes reads its bytes)", path)),
        },
        Err(e) => io_err(fs_err("read", &path, e)),
    }
}

/// Bytes as a `list[uint8]`.
fn list_of_bytes(b: &[u8]) -> Value {
    Value::List(Rc::new(RefCell::new(b.iter().map(|&b| Value::IntN(crate::num::Num::U8, b as i64)).collect())))
}

/// The bytes of a `list[uint8]` given to `write_bytes`.
fn bytes_of(d: &Value) -> InterpResult<Vec<u8>> {
    let Value::List(l) = d else { return Err(type_error("write_bytes() data must be list[uint8]".to_string())) };
    let l = l.borrow();
    l.iter()
        .map(|v| match v {
            Value::IntN(_, b) | Value::Int(b) => Ok(*b as u8),
            other => Err(type_error(format!("write_bytes() data must be list[uint8], it holds a {}", type_name(other)))),
        })
        .collect()
}

/// `read_bytes(path) -> Result[list[uint8], IoError]` (std.fs)
pub(crate) fn bi_read_bytes(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let path = match &one_arg(args, "read_bytes")? {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("read_bytes() path must be str, got {}", type_name(other)))),
    };
    match std::fs::read(&path) {
        Ok(bytes) => Ok(ok_val(list_of_bytes(&bytes))),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &fs_err("read", &path, e))])),
    }
}

/// `read_head(path, n) -> Result[list[uint8], IoError]` (std.fs): at
/// most the first n bytes.
pub(crate) fn bi_read_head(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let [p, n] = <[Value; 2]>::try_from(args).map_err(|_| type_error("read_head() takes 2 arguments".to_string()))?;
    let path = path_arg(&p, "read_head")?;
    let Value::Int(n) = n else { return Err(type_error("read_head() n must be int".to_string())) };
    use std::io::Read;
    let r = std::fs::File::open(&path).and_then(|f| {
        let mut out = Vec::new();
        f.take(n.max(0) as u64).read_to_end(&mut out)?;
        Ok(out)
    });
    match r {
        Ok(bytes) => Ok(ok_val(list_of_bytes(&bytes))),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &fs_err("read", &path, e))])),
    }
}

/// `realpath(path) -> Result[str, IoError]` (std.fs).
pub(crate) fn bi_realpath(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "realpath")?, "realpath")?;
    let r = crate::paths::canonical(std::path::Path::new(&p)).map(|q| Value::Str(Rc::new(q.to_string_lossy().to_string()))).map_err(|e| fs_err("realpath", &p, e));
    io_result(r)
}

/// `stat(path)` / `lstat(path)` (std.fs): (kind, size, mtime in ns).
fn stat_value(m: std::io::Result<std::fs::Metadata>, p: &str, what: &str) -> InterpResult<Value> {
    io_result(m.map(|m| {
        let t = m.file_type();
        let kind = if t.is_symlink() { "link" } else if t.is_file() { "file" } else if t.is_dir() { "dir" } else { "other" };
        let ns = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0);
        Value::Tuple(Rc::new(vec![Value::Str(Rc::new(kind.to_string())), Value::Int(m.len() as i64), Value::Int(ns)]))
    }).map_err(|e| fs_err(what, p, e)))
}

/// `stat(path) -> Result[tuple[str, int, int], IoError]` (std.fs).
pub(crate) fn bi_stat(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "stat")?, "stat")?;
    stat_value(std::fs::metadata(&p), &p, "stat")
}

/// `lstat(path) -> Result[tuple[str, int, int], IoError]` (std.fs).
pub(crate) fn bi_lstat(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "lstat")?, "lstat")?;
    stat_value(std::fs::symlink_metadata(&p), &p, "lstat")
}

/// `is_link(path) -> bool` (std.fs): a symbolic link, not followed.
pub(crate) fn bi_is_link(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "is_link")?, "is_link")?;
    Ok(Value::Bool(std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(false)))
}

/// `write_bytes(path, data) -> Result[none, IoError]` (std.fs).
pub(crate) fn bi_write_bytes(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let [p, d] = <[Value; 2]>::try_from(args).map_err(|_| type_error("write_bytes() takes 2 arguments".to_string()))?;
    let path = path_arg(&p, "write_bytes")?;
    io_result(std::fs::write(&path, bytes_of(&d)?).map(|_| Value::None).map_err(|e| fs_err("write", &path, e)))
}

/// `file_mode(path) -> Result[int, IoError]` (std.fs): the permission bits.
pub(crate) fn bi_file_mode(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let p = path_arg(&one_arg(args, "file_mode")?, "file_mode")?;
    io_result(std::fs::metadata(&p).and_then(|m| mode_of(&m)).map(Value::Int).map_err(|e| fs_err("stat", &p, e)))
}

#[cfg(unix)]
fn mode_of(m: &std::fs::Metadata) -> std::io::Result<i64> {
    use std::os::unix::fs::PermissionsExt;
    Ok((m.permissions().mode() & 0o7777) as i64)
}

#[cfg(unix)]
fn set_mode(path: &str, mode: i64) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode as u32))
}

/// Windows has access lists in the permission bits' place: a mode read or
/// set here would say what is not so.
#[cfg(windows)]
fn mode_of(_m: &std::fs::Metadata) -> std::io::Result<i64> {
    Err(win::unsupported_io("reading or setting a file's permission bits"))
}

#[cfg(windows)]
fn set_mode(path: &str, _mode: i64) -> std::io::Result<()> {
    std::fs::metadata(path)?;
    Err(win::unsupported_io("reading or setting a file's permission bits"))
}

/// `chmod(path, mode) -> Result[none, IoError]` (std.fs).
pub(crate) fn bi_chmod(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let [p, m] = <[Value; 2]>::try_from(args).map_err(|_| type_error("chmod() takes 2 arguments".to_string()))?;
    let path = path_arg(&p, "chmod")?;
    let Value::Int(m) = m else { return Err(type_error("chmod() mode must be int".to_string())) };
    io_result(set_mode(&path, m).map(|_| Value::None).map_err(|e| fs_err("chmod", &path, e)))
}

/// `getcwd() -> str` (std.fs).
pub(crate) fn bi_getcwd(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    if !args.is_empty() {
        return Err(type_error("getcwd() takes no arguments".to_string()));
    }
    match std::env::current_dir() {
        Ok(d) => Ok(Value::Str(Rc::new(d.to_string_lossy().to_string()))),
        Err(_) => Err(Signal::Panic(exception("RuntimeError", "getcwd: the current directory is gone"))),
    }
}

pub(crate) fn bi_write_file(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("write_file() takes 2 arguments (path, contents)".to_string()));
    }
    let path = match &args[0] {
        Value::Str(s) => s.to_string(),
        other => return Err(type_error(format!("write_file() path must be str, got {}", type_name(other)))),
    };
    let contents = to_display(&args[1]);
    match std::fs::write(&path, contents) {
        Ok(()) => Ok(enum_val("Result", "Ok", vec![Value::None])),
        Err(e) => Ok(enum_val(
            "Result",
            "Err",
            vec![exception("IoError", &fs_err("write", &path, e))],
        )),
    }
}

/// `set_threads(n)`: the interpreter runs one task at a time, so only
/// the count is checked
pub(crate) fn bi_set_threads(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "set_threads")? {
        Value::Int(n) if n >= 1 => Ok(Value::None),
        Value::Int(_) => Err(Signal::Panic(exception("RuntimeError", "set_threads: the thread count must be at least 1"))),
        other => Err(type_error(format!("set_threads() count must be int, got {}", type_name(&other)))),
    }
}

/// `yield_now()`: the interpreter drives each future to its end, so
/// there is no other coroutine to give a turn to
pub(crate) fn bi_yield_now(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    if !args.is_empty() {
        return Err(type_error("yield_now() takes no arguments".to_string()));
    }
    Ok(Value::None)
}

pub(crate) fn bi_par_map(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("par_map() takes 2 arguments (xs, f)".to_string()));
    }
    let mut it = args.into_iter();
    let xs = it.next().unwrap();
    let f = it.next().unwrap();
    let items = interp.iterate(xs)?;
    let mut out = Vec::new();
    for item in items {
        out.push(interp.call_value(f.clone(), vec![item], Vec::new())?);
    }
    Ok(Value::List(Rc::new(RefCell::new(out))))
}

pub(crate) fn bi_spawn_blocking(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    // the prototype runs blocking work inline; the argument is already evaluated
    let v = one_arg(args, "spawn_blocking")?;
    Ok(interp.new_task(Ok(v), None))
}

pub(crate) fn bi_block_on(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "block_on")?;
    interp.await_value(v)
}

/// `argv()` — the script arguments (see `Interp::set_argv`).
pub(crate) fn bi_argv(interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::List(Rc::new(RefCell::new(
        interp.argv().iter().map(|a| Value::Str(Rc::new(a.clone()))).collect(),
    ))))
}

/// `getopt(args, valued) -> (set[str], dict[str, str], list[str]) throws
/// ValueError` (std.args): glibc-getopt-style parsing, mirroring
/// runtime/std/args.pat's `__args_getopt` (the compiled modes).
pub(crate) fn bi_getopt(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "getopt")?;
    let list = match &args[0] {
        Value::List(l) => l.borrow().clone(),
        _ => return Err(type_error("getopt: the arguments are not a list".to_string())),
    };
    let valued = match &args[1] {
        Value::Str(s) => s.clone(),
        _ => return Err(type_error("getopt: the valued options are not a string".to_string())),
    };
    let as_str = |v: &Value| match v {
        Value::Str(s) => Ok((**s).clone()),
        _ => Err(type_error("getopt: an argument is not a string".to_string())),
    };
    let mut flags: Vec<Value> = Vec::new();
    let mut values: Vec<(Value, Value)> = Vec::new();
    let mut files: Vec<Value> = Vec::new();
    let mut i = 0;
    let mut opts_done = false;
    while i < list.len() {
        let a = as_str(&list[i])?;
        i += 1;
        if opts_done || a.len() < 2 || !a.starts_with('-') {
            files.push(Value::Str(Rc::new(a)));
        } else if a == "--" {
            opts_done = true;
        } else if let Some(name) = a.strip_prefix("--") {
            let (key, inline) = match name.find('=') {
                Some(eq) => (&name[..eq], Some(name[eq + 1..].to_string())),
                None => (name, None),
            };
            if valued.contains(key) {
                match inline {
                    Some(v) => values.push((Value::Str(Rc::new(key.to_string())), Value::Str(Rc::new(v)))),
                    None => {
                        if i < list.len() {
                            values.push((Value::Str(Rc::new(key.to_string())), list[i].clone()));
                            i += 1;
                        } else {
                            return Err(Signal::Raise(exception("ValueError", &format!("option requires an argument -- '{key}'"))));
                        }
                    }
                }
            } else {
                if inline.is_some() {
                    return Err(Signal::Raise(exception("ValueError", &format!("option '--{key}' does not take an argument"))));
                }
                flags.push(Value::Str(Rc::new(key.to_string())));
            }
        } else {
            let chars: Vec<char> = a.chars().collect();
            let mut k = 1;
            while k < chars.len() {
                let c = chars[k];
                k += 1;
                let cs = c.to_string();
                if valued.contains(c) {
                    if k < chars.len() {
                        // the rest of the group, by characters (`-é13`)
                        values.push((Value::Str(Rc::new(cs)), Value::Str(Rc::new(chars[k..].iter().collect()))));
                    } else if i < list.len() {
                        values.push((Value::Str(Rc::new(cs)), list[i].clone()));
                        i += 1;
                    } else {
                        return Err(Signal::Raise(exception("ValueError", &format!("option requires an argument -- '{c}'"))));
                    }
                    k = chars.len();
                } else {
                    flags.push(Value::Str(Rc::new(cs)));
                }
            }
        }
    }
    Ok(Value::Tuple(Rc::new(vec![
        Value::Set(Rc::new(RefCell::new(flags))),
        Value::Dict(Rc::new(RefCell::new(values))),
        Value::List(Rc::new(RefCell::new(files))),
    ])))
}

/// `__embed_bytes(hex)`: `embed_bytes("path")` as lowered (src/hir.rs),
/// the file's bytes from their hexadecimal text.
pub(crate) fn bi_embed_bytes(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let Some(Value::Str(s)) = args.first() else { return Err(type_error("__embed_bytes(hex: str)".to_string())) };
    // the compiler's hex (two digits a byte); anything else is refused,
    // not decoded into other bytes
    let bad = || type_error("__embed_bytes(hex: str): not hex digits in pairs".to_string());
    if s.len() % 2 != 0 {
        return Err(bad());
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as i64).ok_or_else(bad);
    let items: Vec<Value> = s
        .as_bytes()
        .chunks_exact(2)
        .map(|p| Ok(Value::IntN(crate::num::Num::U8, digit(p[0])? * 16 + digit(p[1])?)))
        .collect::<InterpResult<_>>()?;
    Ok(Value::List(Rc::new(RefCell::new(items))))
}

/// `__never(call)`: after a branch's call that does not return (src/mir.rs).
pub(crate) fn bi_never(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Err(Signal::Panic(exception("Panic", crate::mir::RETURNED)))
}

/// `__zero()`: a match expression's value until its arm sets it (src/hir.rs).
pub(crate) fn bi_zero(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::None)
}

/// `__native() -> bool`: 0 in the interpreter — the C runtime's kernels and
/// the raw-word intrinsics exist only in the compiled modes (src/stdlib.rs)
pub(crate) fn bi_native(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Bool(false))
}

/// `format(x, spec)` (and an f-string's `{x:spec}`): Python's format
/// mini-language (src/fmtspec.rs); a spec that does not apply panics
/// with a ValueError
pub(crate) fn bi_format(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let (v, spec) = match args.as_slice() {
        [v, Value::Str(s)] => (v.clone(), s.to_string()),
        _ => return Err(Signal::Panic(exception("TypeError", "format() takes a value and a spec string"))),
    };
    let spec = crate::fmtspec::parse(&spec).map_err(|e| Signal::Panic(exception("ValueError", &e)))?;
    let shown;
    let val = match &v {
        Value::Int(n) => crate::fmtspec::Val::Int(*n as i128),
        Value::Float(x) => crate::fmtspec::Val::Float(*x),
        Value::Bool(b) => crate::fmtspec::Val::Bool(*b),
        Value::Str(s) => {
            shown = s.to_string();
            crate::fmtspec::Val::Str(&shown)
        }
        // a fixed-width number: its value (a uint64's bits unsigned)
        Value::IntN(k, n) if *k == crate::num::Num::U64 => crate::fmtspec::Val::Int(*n as u64 as i128),
        Value::IntN(_, n) => crate::fmtspec::Val::Int(*n as i128),
        Value::FloatN(_, x) => crate::fmtspec::Val::Float(*x),
        other => crate::fmtspec::Val::Other(interp.display_value(other)?),
    };
    // a float with no presentation type: its text at its own width (a
    // float32's `0.1`, as the compiled runtime's pat_fmt_float)
    let disp = |x: f64| match &v {
        Value::FloatN(k, _) => k.display_float(x),
        _ => to_display(&Value::Float(x)),
    };
    let out = crate::fmtspec::format_value(val, &spec, &disp).map_err(|e| Signal::Panic(exception("ValueError", &e)))?;
    Ok(Value::Str(out.into()))
}

/// `exit(code)`: the output written so far, then the process ends with
/// that status (no `finally`, no drop runs)
pub(crate) fn bi_exit(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let code = match args.first() {
        Some(Value::Int(c)) => *c,
        _ => return Err(Signal::Panic(exception("TypeError", "exit() takes an int"))),
    };
    interp.emit_output();
    end_process(code as i32)
}

/// `__files_settle()` (runtime/std/fs.pat; std.process calls it before a
/// child starts): the output written so far reaches the streams the
/// child inherits
pub(crate) fn bi_files_settle(interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    interp.emit_output();
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    Ok(Value::None)
}

/// `__str_make(p, n)` (std.process): the n bytes at p as a str
pub(crate) fn bi_str_make(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let (Some(Value::Ptr(p)), Some(Value::Int(n))) = (args.first(), args.get(1)) else {
        return Err(type_error("__str_make() takes a pointer and a length".to_string()));
    };
    if p.addr() == 0 || *n < 0 {
        return Ok(Value::Str(Rc::new(String::new())));
    }
    // SAFETY: std.process passes a C string and its strlen
    let bytes = unsafe { std::slice::from_raw_parts(p.addr() as *const u8, *n as usize) };
    Ok(Value::Str(Rc::new(String::from_utf8_lossy(bytes).into_owned())))
}

/// `__file_none(why)` (std.process): a File without a stream
/// (`FileReader::NoPipe`)
pub(crate) fn bi_file_none(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let Some(Value::Int(why)) = args.first() else {
        return Err(type_error("__file_none() takes an int".to_string()));
    };
    Ok(Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(FileReader::NoPipe(*why)))))))
}

/// `__file_number(f, writes)` (std.process), as runtime/std/fs.pat's: the
/// descriptor of a file that a child reads or writes, or why it cannot.
pub(crate) fn bi_file_number(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    // how a file is open: 0 to read, 1 to write, 2 both; negative for a
    // descriptor that is not open
    #[cfg(unix)]
    fn open_to(file: &FileReader) -> i32 {
        extern "C" {
            fn fcntl(fd: std::ffi::c_int, cmd: std::ffi::c_int, ...) -> std::ffi::c_int;
        }
        const F_GETFL: std::ffi::c_int = 3;
        // the two bits of O_ACCMODE
        match unsafe { fcntl(file.descriptor(), F_GETFL) } {
            how if how < 0 => how,
            how => how & 3,
        }
    }
    #[cfg(windows)]
    fn open_to(file: &FileReader) -> i32 {
        win::handle_open_to(file.handle())
    }
    let (Some(Value::Native(f)), Some(Value::Bool(writes))) = (args.first(), args.get(1)) else {
        return Err(type_error("__file_number() takes a File and a bool".to_string()));
    };
    let NativeVal::File(cell) = f.as_ref() else { unreachable!() };
    Ok(Value::Int(match cell.borrow().as_ref() {
        None => -2,
        Some(FileReader::NoPipe(4)) => -1,
        Some(FileReader::NoPipe(5)) => -2,
        Some(FileReader::NoPipe(_)) => -5,
        Some(file) => match open_to(file) {
            how if how < 0 => -2,
            how if how == 2 || how == *writes as i32 => file.descriptor() as i64,
            _ => -3,
        },
    }))
}

/// `__file_back(f)` (std.process), as runtime/std/fs.pat's.
pub(crate) fn bi_file_back(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let Some(Value::Native(f)) = args.first() else {
        return Err(type_error("__file_back() takes a File".to_string()));
    };
    let NativeVal::File(cell) = f.as_ref() else { unreachable!() };
    let mut file = cell.borrow_mut();
    Ok(Value::Int(file.as_mut().map_or(0, FileReader::go_back)))
}

/// `__file_of(stream)` (std.process): a File over a C stream (`fdopen`'s
/// on a pipe). The File gets the stream's descriptor under the same
/// number, close-on-exec as every descriptor the interpreter opens, and
/// the stream is closed, so the descriptor has one owner.
#[cfg(unix)]
pub(crate) fn bi_file_of(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    use std::os::fd::FromRawFd;
    extern "C" {
        fn fileno(f: *mut std::ffi::c_void) -> std::ffi::c_int;
        fn fcntl(fd: std::ffi::c_int, cmd: std::ffi::c_int, ...) -> std::ffi::c_int;
        fn close(fd: std::ffi::c_int) -> std::ffi::c_int;
    }
    #[cfg(target_os = "macos")]
    const F_DUPFD_CLOEXEC: std::ffi::c_int = 67;
    #[cfg(not(target_os = "macos"))]
    const F_DUPFD_CLOEXEC: std::ffi::c_int = 1030;
    let Some(Value::Ptr(p)) = args.first() else {
        return Err(type_error("__file_of() takes a stream".to_string()));
    };
    if p.addr() == 0 {
        return Err(Signal::Panic(exception("RuntimeError", "__file_of: no stream")));
    }
    // SAFETY: a FILE* from fdopen; its descriptor is duplicated before
    // the stream closes it, then moved back to its own number (the lowest
    // free one from there: the same, unless another thread took it in
    // between), so `fdopen(fd).fileno() == fd` as in the compiled modes
    let fd = unsafe {
        let f = p.addr() as *mut std::ffi::c_void;
        let orig = fileno(f);
        let tmp = fcntl(orig, F_DUPFD_CLOEXEC, 0 as std::ffi::c_int);
        super::ffi::stream_close(f);
        if tmp < 0 {
            tmp
        } else {
            let back = fcntl(tmp, F_DUPFD_CLOEXEC, orig);
            if back < 0 {
                tmp
            } else {
                close(tmp);
                back
            }
        }
    };
    if fd < 0 {
        return Err(Signal::Panic(exception("RuntimeError", "__file_of: dup failed")));
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    Ok(Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(FileReader::disk(file)))))))
}

/// `__file_of(stream)` (std.process), as above: the C library's numbers.
#[cfg(windows)]
pub(crate) fn bi_file_of(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let Some(Value::Ptr(p)) = args.first() else {
        return Err(type_error("__file_of() takes a stream".to_string()));
    };
    if p.addr() == 0 {
        return Err(Signal::Panic(exception("RuntimeError", "__file_of: no stream")));
    }
    match win::out_of_stream(p.addr() as *mut std::ffi::c_void) {
        fd if fd < 0 => Err(Signal::Panic(exception("RuntimeError", "__file_of: dup failed"))),
        fd => Ok(Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(FileReader::of_descriptor(fd))))))),
    }
}

/// `perf_counter() -> float` (std.time): seconds of a monotonic clock,
/// from an unspecified start — only differences mean something
pub(crate) fn bi_perf_counter(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    Ok(Value::Float(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()))
}

/// `time_ns() -> int` (std.time): nanoseconds since 1970-01-01T00:00 UTC
pub(crate) fn bi_time_ns(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    let ns = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i64,
        Err(e) => -(e.duration().as_nanos() as i64),
    };
    Ok(Value::Int(ns))
}

/// `local_utc_offset(t: int) -> int` (std.time): the local time zone's UTC
/// offset in seconds east at the POSIX time t (the C library's
/// localtime_r, as runtime/c/platform.c)
pub(crate) fn bi_local_utc_offset(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let t = match args.first() {
        Some(Value::Int(t)) => *t,
        _ => return Err(type_error("local_utc_offset() takes an int".to_string())),
    };
    Ok(Value::Int(local_utc_offset(t)))
}

/// The local UTC offset at a POSIX time, from the C library: `struct tm`'s
/// `tm_gmtoff`, after its nine `int` fields (glibc, musl and Darwin alike).
#[cfg(unix)]
fn local_utc_offset(t: i64) -> i64 {
    #[repr(C)]
    struct Tm {
        ints: [i32; 9],
        gmtoff: std::os::raw::c_long,
        zone: *const std::os::raw::c_char,
    }
    extern "C" {
        fn localtime_r(t: *const i64, tm: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm { ints: [0; 9], gmtoff: 0, zone: std::ptr::null() };
    let r = unsafe { localtime_r(&t, &mut tm) };
    if r.is_null() {
        0
    } else {
        tm.gmtoff as i64
    }
}

#[cfg(windows)]
use win::local_utc_offset;

/// `simd(x)` / `simd(xs)` with its lane count (the MIR's `__simd(x, N)`):
/// x in every lane, or the lanes of a list of N values
pub(crate) fn bi_simd(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let n = match args.get(1) {
        Some(Value::Int(n)) if (1..=64).contains(n) && (*n as u64).is_power_of_two() => *n as usize,
        Some(Value::Int(n)) => return Err(type_error(format!("a simd has 1, 2, 4, .. 64 lanes, not {}", n))),
        _ => return Err(type_error("simd() needs its lane count".to_string())),
    };
    Ok(Value::Simd(Rc::new(match &args[0] {
        Value::List(l) => {
            let l = l.borrow();
            if l.len() != n {
                return Err(Signal::Panic(exception("RuntimeError", &format!("a simd of {} lanes from a list of {}", n, l.len()))));
            }
            l.clone()
        }
        x => vec![x.clone(); n],
    })))
}

/// `v.sum()`, `v.min()`, `v.max()` of a simd (integer lanes wrap)
fn simd_reduce(interp: &mut Interp, recv: Value, op: &str) -> InterpResult<Value> {
    let Value::Simd(l) = recv else { unreachable!() };
    let Some(first) = l.first() else { return Err(type_error("a simd of no lanes".to_string())) };
    let mut acc = first.clone();
    for x in l.iter().skip(1) {
        acc = match op {
            "sum" => interp.simd_lane_op(crate::ast::BinOp::Add, acc, x.clone())?,
            _ => {
                let less = matches!(interp.eval_compare(crate::ast::CompOp::Lt, x.clone(), acc.clone())?, Value::Bool(true));
                if less == (op == "min") {
                    x.clone()
                } else {
                    acc
                }
            }
        };
    }
    Ok(acc)
}

/// Two simd operands of one lane count (the checker's promise, kept
/// here too: a TypeError, not a crash).
fn same_lanes(a: &[Value], b: &[Value]) -> InterpResult<()> {
    if a.len() != b.len() {
        return Err(type_error(format!("simd operands of {} and {} lanes", a.len(), b.len())));
    }
    Ok(())
}

/// `a.maximum(b)` / `a.minimum(b)`: lane by lane, `x if x > y else y`
fn simd_extreme(interp: &mut Interp, recv: Value, args: Vec<Value>, max: bool) -> InterpResult<Value> {
    let (Value::Simd(a), Some(Value::Simd(b))) = (recv, args.into_iter().next()) else { unreachable!() };
    same_lanes(&a, &b)?;
    let mut out = Vec::with_capacity(a.len());
    for (x, y) in a.iter().zip(b.iter()) {
        let op = if max { crate::ast::CompOp::Gt } else { crate::ast::CompOp::Lt };
        let take_x = matches!(interp.eval_compare(op, x.clone(), y.clone())?, Value::Bool(true));
        out.push(if take_x { x.clone() } else { y.clone() });
    }
    Ok(Value::Simd(Rc::new(out)))
}

pub(crate) fn m_simd_maximum(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    simd_extreme(i, recv, args, true)
}

pub(crate) fn m_simd_minimum(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    simd_extreme(i, recv, args, false)
}

/// `a.saturating_add(b)` / `a.saturating_sub(b)`: the exact result
/// clamped to the lane type's range
fn simd_saturating(recv: Value, args: Vec<Value>, add: bool) -> InterpResult<Value> {
    let (Value::Simd(a), Some(Value::Simd(b))) = (recv, args.into_iter().next()) else { unreachable!() };
    same_lanes(&a, &b)?;
    let lane = |x: &Value, y: &Value| -> Value {
        let exact = |p: i128, q: i128| if add { p + q } else { p - q };
        match (x, y) {
            (Value::IntN(k, p), Value::IntN(_, q)) => {
                let (lo, hi) = k.range();
                Value::IntN(*k, k.fit(exact(k.value(*p), k.value(*q)).clamp(lo, hi)).unwrap())
            }
            (Value::Int(p), Value::Int(q)) => Value::Int(exact(*p as i128, *q as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64),
            _ => unreachable!(),
        }
    };
    Ok(Value::Simd(Rc::new(a.iter().zip(b.iter()).map(|(x, y)| lane(x, y)).collect())))
}

pub(crate) fn m_simd_saturating_add(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    simd_saturating(recv, args, true)
}

pub(crate) fn m_simd_saturating_sub(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    simd_saturating(recv, args, false)
}

/// `v.shift_lanes(k)`: lane i takes lane i - k; zeros of the lane type
/// enter
pub(crate) fn m_simd_shift_lanes(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let (Value::Simd(a), Some(Value::Int(k))) = (recv, args.into_iter().next()) else { unreachable!() };
    let Some(first) = a.first() else { return Ok(Value::Simd(a)) };
    let zero = match first {
        Value::Int(_) => Value::Int(0),
        Value::IntN(k, _) => Value::IntN(*k, 0),
        Value::FloatN(k, _) => Value::FloatN(*k, 0.0),
        _ => Value::Float(0.0),
    };
    let n = a.len() as i64;
    Ok(Value::Simd(Rc::new(
        (0..n)
            .map(|i| match i.checked_sub(k) {
                Some(j) if (0..n).contains(&j) => a[j as usize].clone(),
                _ => zero.clone(),
            })
            .collect(),
    )))
}

pub(crate) fn m_simd_sum(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    simd_reduce(i, recv, "sum")
}

pub(crate) fn m_simd_min(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    simd_reduce(i, recv, "min")
}

pub(crate) fn m_simd_max(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    simd_reduce(i, recv, "max")
}

// ---------- std.math ----------

fn float_arg(args: &[Value], i: usize) -> InterpResult<f64> {
    match args.get(i) {
        Some(Value::Float(f)) => Ok(*f),
        Some(Value::Int(n)) => Ok(*n as f64),
        _ => Err(type_error("std.math functions take floats".to_string())),
    }
}

macro_rules! math_fns {
    (one: $($f:ident),*; two: $($g:ident),*; three: $($h:ident),*; pred: $($p:ident),*) => {
        mod math_impl {
            use super::*;
            $(pub(crate) fn $f(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
                // of an ndarray: element by element (rounded to its type)
                if let Some(Value::Array(_)) = args.first() {
                    return super::array::map_math1(&args[0], stringify!($f));
                }
                Ok(Value::Float(crate::num::math1(stringify!($f), float_arg(&args, 0)?)))
            })*
            $(pub(crate) fn $g(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
                Ok(Value::Float(crate::num::math2(stringify!($g), float_arg(&args, 0)?, float_arg(&args, 1)?)))
            })*
            $(pub(crate) fn $h(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
                Ok(Value::Float(crate::num::math3(stringify!($h), float_arg(&args, 0)?, float_arg(&args, 1)?, float_arg(&args, 2)?)))
            })*
            $(pub(crate) fn $p(_i: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
                Ok(Value::Bool(crate::num::math_pred(stringify!($p), float_arg(&args, 0)?)))
            })*
        }
        /// The interpreter's std.math function of a name.
        pub(crate) fn math_fn(name: &str) -> Option<NativeFn> {
            match name {
                $(stringify!($f) => Some(math_impl::$f),)*
                $(stringify!($g) => Some(math_impl::$g),)*
                $(stringify!($h) => Some(math_impl::$h),)*
                $(stringify!($p) => Some(math_impl::$p),)*
                _ => None,
            }
        }
    };
}

math_fns!(
    one: sqrt, cbrt, exp, log, log2, log10, sin, cos, tan, asin, acos, atan, sinh, cosh, tanh, floor, ceil, trunc, fabs, log1p, expm1, erf, erfc, erfinv, erfcinv, ndtr, ndtri;
    two: atan2, hypot;
    three: fma;
    pred: isnan, isinf, isfinite
);

/// `null() -> ptr[T]`
pub(crate) fn bi_null(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Ptr(PtrVal::new(0, false, None)))
}

pub(crate) fn m_ptr_is_null(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Ptr(p) => Ok(Value::Bool(p.addr() == 0)),
        _ => unreachable!(),
    }
}

/// `alloc` / `ptr_at` as a value: their element type is a call's
pub(crate) fn bi_ptr_untyped(_interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    Err(type_error("`alloc` and `ptr_at` are called with their pointer's type known".to_string()))
}

macro_rules! ptr_methods {
    ($($f:ident => $name:literal),*) => {$(
        pub(crate) fn $f(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
            match recv {
                Value::Ptr(p) => i.ptr_method(&p, $name, &args),
                _ => unreachable!(),
            }
        }
    )*};
}
ptr_methods!(m_ptr_resize => "resize", m_ptr_free => "free", m_ptr_offset => "offset", m_ptr_prefetch => "prefetch", m_ptr_addr => "addr", m_ptr_take => "take", m_ptr_to_str => "to_str", m_ptr_to_bytes => "to_bytes", m_ptr_parse_float => "parse_float", m_ptr_meta => "meta", m_ptr_data => "data", m_ptr_set_data => "set_data", m_ptr_read_volatile => "read_volatile", m_ptr_write_volatile => "write_volatile");

// ---------- builtin methods: int and the integer kinds ----------

/// `a op b` keeping the low bits of the exact result (`int`: 64 bits).
fn wrapping(a: &Value, op: crate::ast::BinOp, b: &Value) -> Value {
    use crate::num::{wrapping, Num};
    let bits = |v: &Value| match v {
        Value::Int(x) | Value::IntN(_, x) => *x,
        _ => 0,
    };
    match a {
        Value::IntN(k, x) => Value::IntN(*k, wrapping(*k, op, *x, bits(b))),
        _ => Value::Int(wrapping(Num::U64, op, bits(a), bits(b))),
    }
}

/// `a.checked_op(b)`: `Some(a op b)` where the operator gives a result,
/// `None` where it would panic (overflow, a zero divisor).
fn checked(a: &Value, op: crate::ast::BinOp, b: &Value) -> Value {
    use crate::ast::BinOp::*;
    let bits = |v: &Value| match v {
        Value::Int(x) | Value::IntN(_, x) => *x,
        _ => 0,
    };
    let result = match a {
        Value::IntN(k, x) => crate::num::int_op(*k, op, *x, bits(b)).ok().map(|r| Value::IntN(*k, r)),
        _ => {
            let (x, y) = (bits(a) as i128, bits(b) as i128);
            let r = match op {
                Add => Some(x + y),
                Sub => Some(x - y),
                Mul => Some(x * y),
                Div if y != 0 => Some(x / y),
                Mod if y != 0 => Some(crate::num::floor_mod(x, y)),
                _ => None,
            };
            r.and_then(|r| i64::try_from(r).ok()).map(Value::Int)
        }
    };
    match result {
        Some(v) => super::enum_val("Option", "Some", vec![v]),
        None => super::enum_val("Option", "None", vec![]),
    }
}

pub(crate) fn m_checked_add(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "checked_add")?;
    Ok(checked(&recv, crate::ast::BinOp::Add, &args[0]))
}

pub(crate) fn m_checked_sub(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "checked_sub")?;
    Ok(checked(&recv, crate::ast::BinOp::Sub, &args[0]))
}

pub(crate) fn m_checked_mul(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "checked_mul")?;
    Ok(checked(&recv, crate::ast::BinOp::Mul, &args[0]))
}

pub(crate) fn m_checked_div(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "checked_div")?;
    Ok(checked(&recv, crate::ast::BinOp::Div, &args[0]))
}

pub(crate) fn m_checked_mod(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "checked_mod")?;
    Ok(checked(&recv, crate::ast::BinOp::Mod, &args[0]))
}

/// `a.rem(b)`: the truncated remainder, with the dividend's sign
/// (`(-7).rem(2)` is -1); a zero divisor panics as `%` does.
pub(crate) fn m_rem(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "rem")?;
    let (x, y) = match (&recv, &args[0]) {
        (Value::IntN(k, a), Value::IntN(_, b)) => (k.value(*a), k.value(*b)),
        (Value::Int(a), Value::Int(b)) => (*a as i128, *b as i128),
        _ => return Err(super::type_error("rem: integer operands of one type".to_string())),
    };
    if y == 0 {
        return Err(Signal::Panic(super::exception("RuntimeError", "division by zero")));
    }
    // the remainder's magnitude is below the divisor's: it fits
    let r = (x % y) as i64;
    Ok(match recv {
        Value::IntN(k, _) => Value::IntN(k, k.wrap(r as i128)),
        _ => Value::Int(r),
    })
}

pub(crate) fn m_wrapping_add(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "wrapping_add")?;
    Ok(wrapping(&recv, crate::ast::BinOp::Add, &args[0]))
}

pub(crate) fn m_wrapping_sub(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "wrapping_sub")?;
    Ok(wrapping(&recv, crate::ast::BinOp::Sub, &args[0]))
}

pub(crate) fn m_wrapping_mul(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 1, "wrapping_mul")?;
    Ok(wrapping(&recv, crate::ast::BinOp::Mul, &args[0]))
}

pub(crate) fn m_wrapping_neg(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let zero = match &recv {
        Value::IntN(k, _) => Value::IntN(*k, 0),
        _ => Value::Int(0),
    };
    Ok(wrapping(&zero, crate::ast::BinOp::Sub, &recv))
}

pub(crate) fn m_count_ones(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let n = match &recv {
        Value::IntN(k, x) => ((*x as u64) & (u64::MAX >> (64 - k.bits()))).count_ones(),
        Value::Int(x) => (*x as u64).count_ones(),
        _ => 0,
    };
    Ok(Value::Int(n as i64))
}

/// `trailing_zeros()`, `leading_zeros()` among the integer's width (the
/// width for zero).
pub(crate) fn m_zeros(name: &str, recv: &Value) -> Value {
    let (x, bits) = match recv {
        Value::IntN(k, x) => ((*x as u64) & (u64::MAX >> (64 - k.bits())), k.bits()),
        Value::Int(x) => (*x as u64, 64),
        _ => (0, 64),
    };
    let n = if name == "trailing_zeros" { x.trailing_zeros().min(bits) } else { x.leading_zeros() - (64 - bits) };
    Value::Int(n as i64)
}

pub(crate) fn m_trailing_zeros(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(m_zeros("trailing_zeros", &recv))
}

pub(crate) fn m_leading_zeros(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(m_zeros("leading_zeros", &recv))
}

/// An integer's bits rotated by n places (left, or right), n modulo the
/// type's width (Rust's `rotate_left`; a negative n turns the other way).
pub(crate) fn rotate(recv: &Value, n: i64, left: bool) -> Value {
    let (x, bits) = match recv {
        Value::IntN(k, x) => ((*x as u64) & (u64::MAX >> (64 - k.bits())), k.bits()),
        Value::Int(x) => (*x as u64, 64),
        _ => (0, 64),
    };
    let k = (n as u64 & (bits as u64 - 1)) as u32;
    let k = if left { k } else { (bits - k) % bits };
    let r = if k == 0 { x } else { (x << k | x >> (bits - k)) & (u64::MAX >> (64 - bits)) };
    match recv {
        Value::IntN(k, _) => Value::IntN(*k, k.wrap(r as i128)),
        _ => Value::Int(r as i64),
    }
}

fn count_arg(args: &[Value]) -> i64 {
    match args.first() {
        Some(Value::Int(n)) => *n,
        Some(Value::IntN(k, b)) => k.value(*b) as i64,
        _ => 0,
    }
}

pub(crate) fn m_rotate_left(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    Ok(rotate(&recv, count_arg(&args), true))
}

pub(crate) fn m_rotate_right(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    Ok(rotate(&recv, count_arg(&args), false))
}

/// `a.mul_high(b)`: the high half of the exact product at twice the
/// type's width (signed for a signed type).
pub(crate) fn m_mul_high(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    Ok(match (&recv, args.first()) {
        (Value::IntN(k, x), Some(Value::IntN(_, y))) if *k == crate::num::Num::U64 => {
            Value::IntN(*k, ((*x as u64 as u128 * *y as u64 as u128) >> 64) as u64 as i64)
        }
        (Value::IntN(k, x), Some(Value::IntN(_, y))) => {
            let p = k.value(*x) * k.value(*y);
            Value::IntN(*k, k.wrap(p >> k.bits()))
        }
        (Value::Int(x), Some(Value::Int(y))) => Value::Int(((*x as i128 * *y as i128) >> 64) as i64),
        _ => unreachable!("mul_high of two integers of one type"),
    })
}

fn swap(x: &Value) -> Value {
    match x {
        Value::IntN(k, b) => Value::IntN(*k, k.swap_bytes(*b)),
        Value::Int(x) => Value::Int(x.swap_bytes()),
        _ => unreachable!("swap_bytes of an integer"),
    }
}

/// `x.swap_bytes()`: the bytes in the other order; every lane's of a simd.
pub(crate) fn m_swap_bytes(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(match &recv {
        Value::Simd(a) => Value::Simd(Rc::new(a.iter().map(swap).collect())),
        x => swap(x),
    })
}

/// `K.wrapping(x)`: an integer's low bits at the kind (None: `int`).
pub(crate) fn wrapping_of(to: Option<crate::num::Num>, x: &Value) -> InterpResult<Value> {
    let v = match x {
        Value::IntN(k, b) => k.value(*b),
        Value::Int(i) => *i as i128,
        _ => return Err(type_error("wrapping: expected an integer".to_string())),
    };
    Ok(match to {
        Some(k) => Value::IntN(k, k.wrap(v)),
        None => Value::Int(v as i64),
    })
}

/// `v.rotate_left(n)` of a simd of integers: every lane rotated.
pub(crate) fn m_simd_rotate_left(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let Value::Simd(a) = recv else { unreachable!() };
    let n = count_arg(&args);
    Ok(Value::Simd(Rc::new(a.iter().map(|x| rotate(x, n, true)).collect())))
}

pub(crate) fn m_simd_rotate_right(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let Value::Simd(a) = recv else { unreachable!() };
    let n = count_arg(&args);
    Ok(Value::Simd(Rc::new(a.iter().map(|x| rotate(x, n, false)).collect())))
}

/// `x.to_bits()`: a float's IEEE 754 encoding, as the unsigned type of
/// its width (src/num.rs, Num::float_to_bits).
pub(crate) fn m_float_to_bits(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    use crate::num::Num;
    Ok(match recv {
        Value::FloatN(k, x) => Value::IntN(if k == Num::F32 { Num::U32 } else { Num::U16 }, k.float_to_bits(x) as i64),
        Value::Float(x) => Value::IntN(Num::U64, x.to_bits() as i64),
        _ => unreachable!("to_bits on a float"),
    })
}

/// The bits of `float_from_bits(u)`'s argument (an unsigned integer).
fn bits_of(args: &[Value]) -> u64 {
    match args.first() {
        Some(Value::IntN(_, b)) | Some(Value::Int(b)) => *b as u64,
        _ => 0,
    }
}

/// `float_from_bits(u: uint64) -> float`: the float of an encoding.
pub(crate) fn bi_float_from_bits(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Float(f64::from_bits(bits_of(&args))))
}

/// `float32_from_bits(u: uint32) -> float32`.
pub(crate) fn bi_float32_from_bits(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let k = crate::num::Num::F32;
    Ok(Value::FloatN(k, k.float_from_bits(bits_of(&args))))
}

/// `float16_from_bits(u: uint16) -> float16`.
pub(crate) fn bi_float16_from_bits(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let k = crate::num::Num::F16;
    Ok(Value::FloatN(k, k.float_from_bits(bits_of(&args))))
}

/// `bfloat16_from_bits(u: uint16) -> bfloat16`.
pub(crate) fn bi_bfloat16_from_bits(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let k = crate::num::Num::BF16;
    Ok(Value::FloatN(k, k.float_from_bits(bits_of(&args))))
}

// ---------- builtin methods: list ----------

pub(crate) fn m_list_append(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "append")?;
    match recv {
        Value::List(l) => {
            let mut l = l.borrow_mut();
            // homogeneous lists: the element type is fixed by the first element
            check_elem("list", l.first(), &v)?;
            l.push(v);
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_extend(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match (recv, one_arg(args, "extend")?) {
        (Value::List(l), Value::List(other)) => {
            // the other list's elements, taken (it is moved or fresh)
            let items: Vec<Value> = other.borrow().iter().cloned().collect();
            let mut l = l.borrow_mut();
            for v in items {
                check_elem("list", l.first(), &v)?;
                l.push(v);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_get(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let idx = one_arg(args, "get")?;
    match (recv, idx) {
        (Value::List(l), Value::Int(n)) => {
            let l = l.borrow();
            let i = if n < 0 { l.len() as i64 + n } else { n };
            if i < 0 || i >= l.len() as i64 {
                return Ok(enum_val("Option", "None", vec![]));
            }
            Ok(enum_val("Option", "Some", vec![clone_value(&l[i as usize])]))
        }
        _ => unreachable!(),
    }
}

/// `l.swap(i, j)`: exchange two elements in place (negative indices
/// count from the end).
/// `xs.sort()`: in place, ascending by `<`, stable (a bottom-up merge
/// sort, as runtime/core/list.pat's: the same comparisons in the same order).
/// A float NaN (of any float type).
fn is_nan(v: &Value) -> bool {
    match v {
        Value::Float(x) => x.is_nan(),
        Value::FloatN(_, x) => x.is_nan(),
        _ => false,
    }
}

pub(crate) fn m_list_sort(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let Value::List(l) = recv else { unreachable!() };
    let items: Vec<Value> = l.borrow().clone();
    let n = items.len();
    let mut perm: Vec<usize> = (0..n).collect();
    let mut tmp = vec![0usize; n];
    let mut width = 1;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut a, mut b) = (lo, mid);
            for k in lo..hi {
                // the right one first only when it is less (stable), or
                // when the left is a float NaN and the right is not (NaN
                // goes after every number)
                let right = a >= mid
                    || (b < hi
                        && (truthy(&i.eval_compare(crate::ast::CompOp::Lt, items[perm[b]].clone(), items[perm[a]].clone())?)
                            || (is_nan(&items[perm[a]]) && !is_nan(&items[perm[b]]))));
                if right {
                    tmp[k] = perm[b];
                    b += 1;
                } else {
                    tmp[k] = perm[a];
                    a += 1;
                }
            }
            lo += 2 * width;
        }
        std::mem::swap(&mut perm, &mut tmp);
        width *= 2;
    }
    *l.borrow_mut() = perm.into_iter().map(|k| items[k].clone()).collect();
    Ok(Value::None)
}

/// The positions of `items` in sorted order: a bottom-up merge sort, stable,
/// the right one first only when it goes strictly before (`>` when
/// descending). The reference of `sorted`'s reversed and keyed forms (the
/// library's `__list_order` and `__list_sort_desc` give its order): a NaN
/// is neither above nor below another value, where it ends up is the merge's.
fn order_positions(i: &mut Interp, items: &[Value], reverse: bool) -> InterpResult<Vec<usize>> {
    let n = items.len();
    let mut perm: Vec<usize> = (0..n).collect();
    let mut tmp = vec![0usize; n];
    let op = if reverse { crate::ast::CompOp::Gt } else { crate::ast::CompOp::Lt };
    let mut width = 1;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut a, mut b) = (lo, mid);
            for k in lo..hi {
                let right = a >= mid || (b < hi && truthy(&i.eval_compare(op, items[perm[b]].clone(), items[perm[a]].clone())?));
                if right {
                    tmp[k] = perm[b];
                    b += 1;
                } else {
                    tmp[k] = perm[a];
                    a += 1;
                }
            }
            lo += 2 * width;
        }
        std::mem::swap(&mut perm, &mut tmp);
        width *= 2;
    }
    Ok(perm)
}

/// `ks.__order(reverse)`: the positions of the list in sorted order (see
/// `order_positions`), as a list of ints.
pub(crate) fn m_list_order(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let Value::List(l) = recv else { unreachable!() };
    let reverse = matches!(args.first(), Some(Value::Bool(true)));
    let items: Vec<Value> = l.borrow().clone();
    let perm = order_positions(i, &items, reverse)?;
    Ok(Value::List(Rc::new(RefCell::new(perm.into_iter().map(|k| Value::Int(k as i64)).collect()))))
}

/// `xs.__sort_desc()`: in place, descending by `>`, stable (the positions of
/// `order_positions`, descending).
pub(crate) fn m_list_sort_desc(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let Value::List(l) = recv else { unreachable!() };
    let items: Vec<Value> = l.borrow().clone();
    let perm = order_positions(i, &items, true)?;
    *l.borrow_mut() = perm.into_iter().map(|k| items[k].clone()).collect();
    Ok(Value::None)
}

/// `xs.__permute(perm)`: element i becomes the one that was at `perm[i]`.
pub(crate) fn m_list_permute(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let Value::List(l) = recv else { unreachable!() };
    let Some(Value::List(p)) = args.first() else { return Err(type_error("__permute() takes a list of positions".to_string())) };
    let items: Vec<Value> = l.borrow().clone();
    let mut out = Vec::with_capacity(items.len());
    for k in p.borrow().iter() {
        let Value::Int(k) = k else { return Err(type_error("__permute() takes a list of positions".to_string())) };
        let Some(x) = usize::try_from(*k).ok().and_then(|k| items.get(k)) else {
            return Err(Signal::Panic(exception("IndexError", "list index out of bounds")));
        };
        out.push(x.clone());
    }
    *l.borrow_mut() = out;
    Ok(Value::None)
}

pub(crate) fn m_list_swap(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    arity(&args, 2, "swap")?;
    let Value::List(l) = recv else { unreachable!() };
    let mut l = l.borrow_mut();
    let n = l.len() as i64;
    let mut idx = |v: &Value| match v {
        Value::Int(i) => {
            let k = if *i < 0 { n + i } else { *i };
            if k < 0 || k >= n {
                Err(Signal::Panic(exception("IndexError", "list index out of bounds")))
            } else {
                Ok(k as usize)
            }
        }
        _ => Err(type_error("swap() takes two ints".to_string())),
    };
    let (i, j) = (idx(&args[0])?, idx(&args[1])?);
    l.swap(i, j);
    Ok(Value::None)
}

pub(crate) fn m_list_insert(_i: &mut Interp, recv: Value, mut args: Vec<Value>) -> InterpResult<Value> {
    let Value::List(l) = recv else { unreachable!() };
    if args.len() != 2 {
        return Err(type_error(format!("insert() takes 2 arguments, got {}", args.len())));
    }
    let x = args.pop().unwrap();
    let Value::Int(i) = args[0] else { return Err(type_error("insert() takes an int position".to_string())) };
    let mut l = l.borrow_mut();
    // Python's clamping: from the end when negative, then into [0, len]
    let n = l.len() as i64;
    let k = (if i < 0 { n + i } else { i }).clamp(0, n);
    l.insert(k as usize, x);
    Ok(Value::None)
}

pub(crate) fn m_list_pop(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::List(l) => {
            let mut l = l.borrow_mut();
            // `pop(i)`: the element at i (from the end when negative),
            // None out of range
            let v = match args.first() {
                None => l.pop(),
                Some(Value::Int(i)) => {
                    let n = l.len() as i64;
                    let k = if *i < 0 { n + i } else { *i };
                    if k < 0 || k >= n { None } else { Some(l.remove(k as usize)) }
                }
                Some(_) => return Err(type_error("pop() takes an int".to_string())),
            };
            Ok(match v {
                Some(v) => enum_val("Option", "Some", vec![v]),
                None => enum_val("Option", "None", vec![]),
            })
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_reserve(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let n = match one_arg(args, "reserve")? {
        Value::Int(n) => n,
        _ => 0,
    };
    match recv {
        Value::List(l) => {
            if n > 0 {
                l.borrow_mut().reserve(n as usize);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_clear(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::List(l) => {
            // the elements dropped in order, as the compiled modes do
            let items = std::mem::take(&mut *l.borrow_mut());
            for x in items {
                i.run_drop(x);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_contains(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "contains")?;
    match recv {
        Value::List(l) => Ok(Value::Bool(l.borrow().iter().any(|x| value_eq(x, &v)))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::List(l) => Ok(Value::Int(l.borrow().len() as i64)),
        _ => unreachable!(),
    }
}

/// `v.clone()`: a deep copy (spec/types.md, Clone).
pub(crate) fn m_clone(interp: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    deep_clone(interp, &recv)
}

/// `clone_value` where a class value with its own `clone` method (a
/// `Clone` impl of the program's, which may copy memory a `ptr` field
/// holds) is copied by that method, at any depth: the compiled modes
/// call it for an element, a field or a payload as for the value itself.
pub(crate) fn deep_clone(interp: &mut Interp, v: &Value) -> InterpResult<Value> {
    let each = |interp: &mut Interp, xs: &[Value]| -> InterpResult<Vec<Value>> { xs.iter().map(|x| deep_clone(interp, x)).collect() };
    Ok(match v {
        Value::List(l) => {
            let items = l.borrow().clone();
            Value::List(Rc::new(RefCell::new(each(interp, &items)?)))
        }
        Value::Tuple(t) => Value::Tuple(Rc::new(each(interp, t)?)),
        Value::Dict(d) => {
            let items: Vec<(_, Value)> = d.borrow().iter().map(|(k, x)| (k.clone(), x.clone())).collect();
            let mut out = Vec::with_capacity(items.len());
            for (k, x) in items {
                out.push((k, deep_clone(interp, &x)?));
            }
            Value::Dict(Rc::new(RefCell::new(out.into_iter().collect())))
        }
        Value::Class(c) => {
            if let Some(kind @ BoundKind::MirFunc(_)) = interp.resolve_method_of(v, "clone") {
                return interp.call_value(Value::BoundMethod(Rc::new(BoundMethodVal { receiver: v.clone(), kind })), vec![], vec![]);
            }
            let fields: Vec<(String, Value)> = c.fields.borrow().iter().map(|(k, x)| (k.clone(), x.clone())).collect();
            let mut out = Vec::with_capacity(fields.len());
            for (k, x) in fields {
                out.push((k, deep_clone(interp, &x)?));
            }
            Value::Class(Rc::new(super::ClassVal { def: c.def.clone(), fields: RefCell::new(out.into_iter().collect()) }))
        }
        Value::Enum(e) => Value::Enum(Rc::new(super::EnumVal { enum_name: e.enum_name.clone(), variant: e.variant.clone(), payload: each(interp, &e.payload)? })),
        other => clone_value(other),
    })
}

/// A deep copy: lists, tuples, dict values, class fields and enum
/// payloads are copied element by element; a set's elements and a
/// dict's keys are hashable, hence immutable, and shared; every other
/// value is immutable or a handle and is itself.
pub(crate) fn clone_value(v: &Value) -> Value {
    match v {
        Value::List(l) => Value::List(Rc::new(RefCell::new(l.borrow().iter().map(clone_value).collect()))),
        Value::Tuple(t) => Value::Tuple(Rc::new(t.iter().map(clone_value).collect())),
        Value::Array(a) => super::array::clone_array(a),
        Value::Set(s) => Value::Set(Rc::new(RefCell::new(s.borrow().clone()))),
        Value::Dict(d) => {
            Value::Dict(Rc::new(RefCell::new(d.borrow().iter().map(|(k, x)| (k.clone(), clone_value(x))).collect())))
        }
        Value::Class(c) => Value::Class(Rc::new(super::ClassVal {
            def: c.def.clone(),
            fields: RefCell::new(c.fields.borrow().iter().map(|(k, x)| (k.clone(), clone_value(x))).collect()),
        })),
        Value::Enum(e) => Value::Enum(Rc::new(super::EnumVal {
            enum_name: e.enum_name.clone(),
            variant: e.variant.clone(),
            payload: e.payload.iter().map(clone_value).collect(),
        })),
        other => other.clone(),
    }
}

pub(crate) fn m_list_map(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "map")?;
    match recv {
        Value::List(l) => {
            let items = l.borrow().clone();
            let mut out = Vec::new();
            for item in items {
                out.push(interp.call_value(f.clone(), vec![item], Vec::new())?);
            }
            Ok(Value::List(Rc::new(RefCell::new(out))))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_filter(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "filter")?;
    match recv {
        Value::List(l) => {
            let items = l.borrow().clone();
            let mut out = Vec::new();
            for item in items {
                if truthy(&interp.call_value(f.clone(), vec![item.clone()], Vec::new())?) {
                    out.push(item);
                }
            }
            Ok(Value::List(Rc::new(RefCell::new(out))))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_list_fold(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("fold() takes 2 arguments (init, f)".to_string()));
    }
    let mut it = args.into_iter();
    let init = it.next().unwrap();
    let f = it.next().unwrap();
    match recv {
        Value::List(l) => {
            let items = l.borrow().clone();
            let mut acc = init;
            for item in items {
                acc = interp.call_value(f.clone(), vec![acc, item], Vec::new())?;
            }
            Ok(acc)
        }
        _ => unreachable!(),
    }
}

// ---------- builtin methods: dict ----------

pub(crate) fn m_dict_set(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("set() takes 2 arguments (key, value)".to_string()));
    }
    let mut it = args.into_iter();
    let k = it.next().unwrap();
    let v = it.next().unwrap();
    match recv {
        Value::Dict(d) => {
            let mut d = d.borrow_mut();
            // homogeneous dicts: key and value types are fixed
            check_elem("dict", d.first().map(|(k, _)| k), &k)?;
            check_elem("dict", d.first().map(|(_, v)| v), &v)?;
            if let Some(entry) = d.iter_mut().find(|(ek, _)| value_eq(ek, &k)) {
                let old = std::mem::replace(&mut entry.1, v);
                drop(d);
                // the value replaced is dropped, as the compiled modes do
                i.run_drop(old);
            } else {
                d.push((k, v));
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_get(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let k = one_arg(args, "get")?;
    match recv {
        Value::Dict(d) => {
            let d = d.borrow();
            for (ek, ev) in d.iter() {
                if value_eq(ek, &k) {
                    return Ok(enum_val("Option", "Some", vec![clone_value(ev)]));
                }
            }
            Ok(enum_val("Option", "None", vec![]))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_contains(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let k = one_arg(args, "contains")?;
    match recv {
        Value::Dict(d) => Ok(Value::Bool(d.borrow().iter().any(|(ek, _)| value_eq(ek, &k)))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_keys(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Dict(d) => Ok(Value::List(Rc::new(RefCell::new(d.borrow().iter().map(|(k, _)| k.clone()).collect())))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_values(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Dict(d) => Ok(Value::List(Rc::new(RefCell::new(d.borrow().iter().map(|(_, v)| clone_value(v)).collect())))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_items(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Dict(d) => Ok(Value::List(Rc::new(RefCell::new(
            d.borrow().iter().map(|(k, v)| Value::Tuple(Rc::new(vec![k.clone(), clone_value(v)]))).collect(),
        )))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_dict_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Dict(d) => Ok(Value::Int(d.borrow().len() as i64)),
        _ => unreachable!(),
    }
}

/// `d.remove(k)`: the pair taken out, its key dropped, its value
/// returned (the other pairs keep their order).
pub(crate) fn m_dict_remove(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let k = one_arg(args, "remove")?;
    match recv {
        Value::Dict(d) => {
            let pos = d.borrow().iter().position(|(ek, _)| value_eq(ek, &k));
            match pos {
                Some(at) => {
                    let (ek, ev) = d.borrow_mut().remove(at);
                    i.run_drop(ek);
                    Ok(enum_val("Option", "Some", vec![ev]))
                }
                None => Ok(enum_val("Option", "None", vec![])),
            }
        }
        _ => unreachable!(),
    }
}

/// `d.clear()`: every pair dropped, in order (each key, then its value).
pub(crate) fn m_dict_clear(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Dict(d) => {
            let pairs = std::mem::take(&mut *d.borrow_mut());
            for (k, v) in pairs {
                i.run_drop(k);
                i.run_drop(v);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

// ---------- builtin methods: set ----------

pub(crate) fn m_set_add(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "add")?;
    match recv {
        Value::Set(s) => {
            let mut s = s.borrow_mut();
            // homogeneous sets: the element type is fixed by the first element
            check_elem("set", s.first(), &v)?;
            if !s.iter().any(|x| value_eq(x, &v)) {
                s.push(v);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_set_contains(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "contains")?;
    match recv {
        Value::Set(s) => Ok(Value::Bool(s.borrow().iter().any(|x| value_eq(x, &v)))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_set_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Set(s) => Ok(Value::Int(s.borrow().len() as i64)),
        _ => unreachable!(),
    }
}

/// `s.remove(v)`: the element equal to v taken out and dropped; the
/// others keep their order.
pub(crate) fn m_set_remove(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "remove")?;
    match recv {
        Value::Set(s) => {
            let (gone, kept): (Vec<Value>, Vec<Value>) = std::mem::take(&mut *s.borrow_mut()).into_iter().partition(|x| value_eq(x, &v));
            *s.borrow_mut() = kept;
            let found = !gone.is_empty();
            for x in gone {
                i.run_drop(x);
            }
            Ok(Value::Bool(found))
        }
        _ => unreachable!(),
    }
}

/// `s.clear()`: every element dropped, in order.
pub(crate) fn m_set_clear(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Set(s) => {
            let items = std::mem::take(&mut *s.borrow_mut());
            for x in items {
                i.run_drop(x);
            }
            Ok(Value::None)
        }
        _ => unreachable!(),
    }
}

// ---------- builtin methods: str ----------

pub(crate) fn m_str_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_split(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let sep = one_arg(args, "split")?;
    match (recv, sep) {
        (Value::Str(s), Value::Str(sep)) => Ok(Value::List(Rc::new(RefCell::new(
            s.split(sep.as_str()).map(|p| Value::Str(Rc::new(p.to_string()))).collect(),
        )))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_contains(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let sub = one_arg(args, "contains")?;
    match (recv, sub) {
        (Value::Str(s), Value::Str(sub)) => Ok(Value::Bool(s.contains(sub.as_str()))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_starts_with(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let sub = one_arg(args, "starts_with")?;
    match (recv, sub) {
        (Value::Str(s), Value::Str(sub)) => Ok(Value::Bool(s.starts_with(sub.as_str()))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_ends_with(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let sub = one_arg(args, "ends_with")?;
    match (recv, sub) {
        (Value::Str(s), Value::Str(sub)) => Ok(Value::Bool(s.ends_with(sub.as_str()))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_join(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let parts = one_arg(args, "join")?;
    match (recv, parts) {
        (Value::Str(sep), Value::List(l)) => {
            // Python's TypeError for an item that is no str (it was
            // joined as "")
            let parts: Vec<String> = l
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, v)| match v {
                    Value::Str(s) => Ok(s.to_string()),
                    other => Err(type_error(format!("sequence item {}: expected str instance, {} found", i, type_name(other)))),
                })
                .collect::<InterpResult<_>>()?;
            Ok(Value::Str(Rc::new(parts.join(sep.as_str()))))
        }
        _ => Err(type_error("join() takes a list of strings".to_string())),
    }
}

pub(crate) fn m_str_trim(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.trim_matches(is_blank).to_string()))),
        _ => unreachable!(),
    }
}

/// A character `trim` removes: a space, a tab, a newline, a carriage
/// return (runtime/core/str.pat `__is_blank`).
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// `s.trim_start()`: without its leading blanks.
pub(crate) fn m_str_trim_start(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.trim_start_matches(is_blank).to_string()))),
        _ => unreachable!(),
    }
}

/// `s.trim_end()`: without its trailing blanks.
pub(crate) fn m_str_trim_end(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.trim_end_matches(is_blank).to_string()))),
        _ => unreachable!(),
    }
}

/// `s.lower()`: ASCII letters to lower case.
pub(crate) fn m_str_lower(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.to_ascii_lowercase()))),
        _ => unreachable!(),
    }
}

/// `s.upper()`: ASCII letters to upper case.
pub(crate) fn m_str_upper(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.to_ascii_uppercase()))),
        _ => unreachable!(),
    }
}

/// The characters of a classification's receiver: a string's, or the
/// one of a char.
fn class_chars(recv: &Value) -> Vec<char> {
    match recv {
        Value::Str(s) => s.chars().collect(),
        Value::Char(c) => vec![*c],
        _ => unreachable!(),
    }
}

/// `s.isdigit()` and the other classifications: not empty, every
/// character in the ASCII class (std.str).
fn all_class(recv: Value, class: fn(&char) -> bool) -> InterpResult<Value> {
    let cs = class_chars(&recv);
    Ok(Value::Bool(!cs.is_empty() && cs.iter().all(class)))
}

/// Python's whitespace of ASCII: `\t \n \v \f \r`, 0x1c to 0x1f, space.
fn ascii_space(c: &char) -> bool {
    matches!(*c as u32, 9..=13 | 28..=32)
}

pub(crate) fn m_str_isdigit(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    all_class(recv, char::is_ascii_digit)
}

pub(crate) fn m_str_isalpha(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    all_class(recv, char::is_ascii_alphabetic)
}

pub(crate) fn m_str_isalnum(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    all_class(recv, char::is_ascii_alphanumeric)
}

pub(crate) fn m_str_isspace(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    all_class(recv, ascii_space)
}

/// `s.isupper()` (`upper`), `s.islower()`: an ASCII letter of that
/// case, none of the other.
fn cased(recv: Value, upper: bool) -> InterpResult<Value> {
    let cs = class_chars(&recv);
    let (this, other): (fn(&char) -> bool, fn(&char) -> bool) =
        if upper { (char::is_ascii_uppercase, char::is_ascii_lowercase) } else { (char::is_ascii_lowercase, char::is_ascii_uppercase) };
    Ok(Value::Bool(cs.iter().any(this) && !cs.iter().any(other)))
}

pub(crate) fn m_str_isupper(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    cased(recv, true)
}

pub(crate) fn m_str_islower(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    cased(recv, false)
}

/// `s.replace(old, new)`: every occurrence, leftmost first.
pub(crate) fn m_str_replace(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match (recv, args.first(), args.get(1)) {
        (Value::Str(s), Some(Value::Str(a)), Some(Value::Str(b))) => Ok(Value::Str(Rc::new(s.replace(a.as_str(), b.as_str())))),
        _ => Err(type_error("replace takes two strings".to_string())),
    }
}

/// The text `parse_float` / `parse_int` read: without the blanks `trim`
/// removes (space, tab, newline, carriage return).
fn parse_text(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t' || c == '\n' || c == '\r')
}

/// Does a text spell a float the way runtime/core/str.pat's
/// `__float_text` accepts it: [+-] digits [. digits] or [+-] . digits,
/// then an optional exponent [eE] [+-] digits?
pub(crate) fn float_text(t: &[u8]) -> bool {
    let mut i = 0;
    if i < t.len() && (t[i] == b'+' || t[i] == b'-') {
        i += 1;
    }
    let mut digits = 0;
    while i < t.len() && t[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < t.len() && t[i] == b'.' {
        i += 1;
        while i < t.len() && t[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if i < t.len() && (t[i] == b'e' || t[i] == b'E') {
        i += 1;
        if i < t.len() && (t[i] == b'+' || t[i] == b'-') {
            i += 1;
        }
        let mut ed = 0;
        while i < t.len() && t[i].is_ascii_digit() {
            i += 1;
            ed += 1;
        }
        if ed == 0 {
            return false;
        }
    }
    i == t.len()
}

/// `p.parse_float(i, j)` (std.ptr): the float the bytes spell, all of
/// them — [+-] digits [. digits] or [+-] . digits, an optional exponent,
/// or [+-] inf / infinity / nan in any case (the quiet NaN of either
/// sign) — correctly rounded; None for anything else (no blanks).
pub(crate) fn parse_float_bytes(t: &[u8]) -> Option<f64> {
    let (neg, body) = match t.first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if body.eq_ignore_ascii_case(b"inf") || body.eq_ignore_ascii_case(b"infinity") {
        return Some(if neg { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if body.eq_ignore_ascii_case(b"nan") {
        return Some(if neg { -f64::NAN } else { f64::NAN });
    }
    if !float_text(t) {
        return None;
    }
    std::str::from_utf8(t).ok()?.parse::<f64>().ok()
}

/// `s.parse_float()`: the float a text spells (Python's float(): blanks
/// around, inf / infinity / nan in any case), or None.
pub(crate) fn m_str_parse_float(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let s = match recv {
        Value::Str(s) => s,
        _ => unreachable!(),
    };
    let t = parse_text(&s);
    let (sign, body) = match t.as_bytes().first() {
        Some(b'-') => (-1.0, &t[1..]),
        Some(b'+') => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    let lower = body.to_ascii_lowercase();
    let v = if lower == "inf" || lower == "infinity" {
        Some(sign * f64::INFINITY)
    } else if lower == "nan" {
        // float("-nan")'s: the sign bit set
        Some(if sign < 0.0 { -f64::NAN } else { f64::NAN })
    } else if float_text(t.as_bytes()) {
        t.parse::<f64>().ok()
    } else {
        None
    };
    Ok(match v {
        Some(f) => enum_val("Option", "Some", vec![Value::Float(f)]),
        None => enum_val("Option", "None", vec![]),
    })
}

/// `s.parse_int()`: the int a text spells ([+-] digits, blanks around),
/// or None (also beyond the 64-bit range).
pub(crate) fn m_str_parse_int(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let s = match recv {
        Value::Str(s) => s,
        _ => unreachable!(),
    };
    let t = parse_text(&s);
    let b = t.as_bytes();
    let start = if !b.is_empty() && (b[0] == b'+' || b[0] == b'-') { 1 } else { 0 };
    let ok = b.len() > start && b[start..].iter().all(|c| c.is_ascii_digit());
    Ok(match if ok { t.parse::<i64>().ok() } else { None } {
        Some(n) => enum_val("Option", "Some", vec![Value::Int(n)]),
        None => enum_val("Option", "None", vec![]),
    })
}

/// `s.reversed()`: the code points in reverse order.
pub(crate) fn m_str_reversed(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Str(Rc::new(s.chars().rev().collect()))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_slice(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("slice() takes 2 arguments (i, j)".to_string()));
    }
    let mut it = args.into_iter();
    let i = it.next().unwrap();
    let j = it.next().unwrap();
    match (recv, i, j) {
        (Value::Str(s), Value::Int(i), Value::Int(j)) => {
            let chars: Vec<char> = s.chars().collect();
            let n = chars.len() as i64;
            let (start, end) = super::array::slice_bounds(i, j, n);
            Ok(Value::Str(Rc::new(chars[start as usize..end as usize].iter().collect())))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_byte_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Str(s) => Ok(Value::Int(s.len() as i64)),
        _ => unreachable!(),
    }
}

/// `s.text_ptr()`: the address of the string's bytes, read in place.
pub(crate) fn m_str_text_ptr(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        // the string kept alive with the pointer: `str(x).text_ptr()`
        // reads a temporary's bytes safely in the interpreter
        Value::Str(s) => Ok(Value::Ptr(PtrVal {
            cell: Rc::new(super::PtrCell { addr: std::cell::Cell::new(s.as_ptr() as usize), owned: std::cell::Cell::new(false), keep: Some(s.clone()) }),
            elem: Some(super::ptr::PtrElem::Num(crate::num::Num::U8)),
        })),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_byte(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match (recv, one_arg(args, "byte")?) {
        (Value::Str(s), Value::Int(i)) => {
            let n = s.len() as i64;
            let j = if i < 0 { i + n } else { i };
            if j < 0 || j >= n {
                return Err(Signal::Panic(exception("IndexError", "string byte offset out of bounds")));
            }
            Ok(Value::IntN(crate::num::Num::U8, s.as_bytes()[j as usize] as i64))
        }
        _ => unreachable!(),
    }
}

/// The first occurrence of `sub` in `s` at or after the byte offset
/// `start` (a negative one is 0): its byte offset, -1 if none.
fn str_find_from(s: &str, sub: &str, start: i64) -> i64 {
    let start = start.max(0) as usize;
    if start + sub.len() > s.len() {
        return -1;
    }
    // bytes: a match starts on a character, since `sub` does
    match s.as_bytes()[start..].windows(sub.len().max(1)).position(|w| sub.is_empty() || w == sub.as_bytes()) {
        Some(p) => (start + p) as i64,
        None if sub.is_empty() => start as i64,
        None => -1,
    }
}

pub(crate) fn m_str_find(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match (recv, one_arg(args, "find")?) {
        (Value::Str(s), Value::Str(sub)) => Ok(Value::Int(str_find_from(&s, &sub, 0))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_find_from(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("find_from() takes 2 arguments (sub, start)".to_string()));
    }
    let mut it = args.into_iter();
    match (recv, it.next().unwrap(), it.next().unwrap()) {
        (Value::Str(s), Value::Str(sub), Value::Int(start)) => Ok(Value::Int(str_find_from(&s, &sub, start))),
        _ => unreachable!(),
    }
}

pub(crate) fn m_str_byte_slice(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    if args.len() != 2 {
        return Err(type_error("byte_slice() takes 2 arguments (i, j)".to_string()));
    }
    let mut it = args.into_iter();
    match (recv, it.next().unwrap(), it.next().unwrap()) {
        (Value::Str(s), Value::Int(i), Value::Int(j)) => {
            let n = s.len() as i64;
            let (start, end) = super::array::slice_bounds(i, j, n);
            let (start, end) = (start as usize, end as usize);
            if !s.is_char_boundary(start) || !s.is_char_boundary(end) {
                return Err(Signal::Panic(exception("IndexError", "byte offset inside a character")));
            }
            Ok(Value::Str(Rc::new(s[start..end].to_string())))
        }
        _ => unreachable!(),
    }
}

// ---------- builtin methods: Option / Result ----------

pub(crate) fn m_option_is_some(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) => Ok(Value::Bool(e.variant == "Some")),
        _ => unreachable!(),
    }
}

pub(crate) fn m_option_is_none(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) => Ok(Value::Bool(e.variant == "None")),
        _ => unreachable!(),
    }
}

pub(crate) fn m_option_unwrap(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) if e.variant == "Some" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        _ => Err(Signal::Panic(exception("RuntimeError", "called unwrap() on None"))),
    }
}

pub(crate) fn m_option_expect(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let msg = one_arg(args, "expect")?;
    match recv {
        Value::Enum(e) if e.variant == "Some" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        _ => Err(Signal::Panic(exception("RuntimeError", &to_display(&msg)))),
    }
}

pub(crate) fn m_option_unwrap_or(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let default = one_arg(args, "unwrap_or")?;
    match recv {
        Value::Enum(e) if e.variant == "Some" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        _ => Ok(default),
    }
}

pub(crate) fn m_result_unwrap_or(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let default = one_arg(args, "unwrap_or")?;
    match recv {
        Value::Enum(e) if e.variant == "Ok" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        _ => Ok(default),
    }
}

pub(crate) fn m_option_map(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "map")?;
    match recv {
        Value::Enum(e) if e.variant == "Some" => {
            let v = e.payload.first().cloned().unwrap_or(Value::None);
            let r = interp.call_value(f, vec![v], Vec::new())?;
            Ok(enum_val("Option", "Some", vec![r]))
        }
        Value::Enum(_) => Ok(enum_val("Option", "None", vec![])),
        _ => unreachable!(),
    }
}

pub(crate) fn m_option_and_then(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "and_then")?;
    match recv {
        Value::Enum(e) if e.variant == "Some" => {
            let v = e.payload.first().cloned().unwrap_or(Value::None);
            interp.call_value(f, vec![v], Vec::new())
        }
        Value::Enum(_) => Ok(enum_val("Option", "None", vec![])),
        _ => unreachable!(),
    }
}

pub(crate) fn m_option_or_else(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "or_else")?;
    match recv {
        Value::Enum(e) if e.variant == "Some" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        Value::Enum(_) => interp.call_value(f, vec![], Vec::new()),
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_is_ok(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) => Ok(Value::Bool(e.variant == "Ok")),
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_is_err(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) => Ok(Value::Bool(e.variant == "Err")),
        _ => unreachable!(),
    }
}

/// `r.unwrap()`: the Ok value; an Err is a fault (RuntimeError) carrying
/// the error's message — the error leaves the declared channel here.
pub(crate) fn m_result_unwrap(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Enum(e) if e.variant == "Ok" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        Value::Enum(e) => {
            let err = e.payload.first().cloned().unwrap_or(Value::None);
            let text = i.value_error_message(&err);
            Err(Signal::Panic(exception("RuntimeError", &format!("called unwrap() on Err: {}", text))))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_expect(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let msg = one_arg(args, "expect")?;
    match recv {
        Value::Enum(e) if e.variant == "Ok" => Ok(e.payload.first().cloned().unwrap_or(Value::None)),
        Value::Enum(e) => {
            let err = e.payload.first().cloned().unwrap_or(Value::None);
            let text = i.value_error_message(&err);
            Err(Signal::Panic(exception("RuntimeError", &format!("{}: {}", to_display(&msg), text))))
        }
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_map(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "map")?;
    match recv {
        Value::Enum(e) if e.variant == "Ok" => {
            let v = e.payload.first().cloned().unwrap_or(Value::None);
            let r = interp.call_value(f, vec![v], Vec::new())?;
            Ok(enum_val("Result", "Ok", vec![r]))
        }
        Value::Enum(e) if e.variant == "Err" => Ok(enum_val("Result", "Err", e.payload.clone())),
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_map_err(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "map_err")?;
    match recv {
        Value::Enum(e) if e.variant == "Err" => {
            let v = e.payload.first().cloned().unwrap_or(Value::None);
            let r = interp.call_value(f, vec![v], Vec::new())?;
            Ok(enum_val("Result", "Err", vec![r]))
        }
        Value::Enum(e) if e.variant == "Ok" => Ok(enum_val("Result", "Ok", e.payload.clone())),
        _ => unreachable!(),
    }
}

pub(crate) fn m_result_and_then(interp: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let f = one_arg(args, "and_then")?;
    match recv {
        Value::Enum(e) if e.variant == "Ok" => {
            let v = e.payload.first().cloned().unwrap_or(Value::None);
            interp.call_value(f, vec![v], Vec::new())
        }
        Value::Enum(e) if e.variant == "Err" => Ok(enum_val("Result", "Err", e.payload.clone())),
        _ => unreachable!(),
    }
}

// ---------- builtin methods: exception / task / file ----------

pub(crate) fn m_exception_message(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        Value::Exception(e) => Ok(Value::Str(Rc::new(e.message.clone()))),
        _ => unreachable!(),
    }
}

/// `detach(own self)`: the handle ends without waiting; the task runs
/// on (a failure is reported at the program's end).
pub(crate) fn m_task_detach(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match &recv {
        Value::Task(t) => t.detached.set(true),
        Value::Native(n) => {
            if let NativeVal::Future(super::aio::AioFuture::Local(slot)) = n.as_ref() {
                slot.borrow_mut().detach();
            }
        }
        // a future not started: let go as it is (it never runs)
        _ => {}
    }
    // the handle is consumed: let go here, as the compiled modes release it
    i.run_drop(recv);
    Ok(Value::None)
}

pub(crate) fn m_task_join(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    match recv {
        // re-raises on the original channel (declared or panic)
        Value::Task(t) => i.join_task(&t.0),
        _ => unreachable!(),
    }
}

/// The open file behind a File value, given to `f`; a closed file is a
/// fault (RuntimeError: reading or writing it is a bug, not bad input).
fn with_file(recv: &Value, f: impl FnOnce(&mut FileReader) -> InterpResult<Value>) -> InterpResult<Value> {
    let Value::Native(n) = recv else { unreachable!() };
    let NativeVal::File(cell) = n.as_ref() else { unreachable!() };
    match cell.borrow_mut().as_mut() {
        Some(FileReader::NoPipe(3)) => Err(Signal::Panic(exception("RuntimeError", "the process has no pipe here (start_process was given a file)"))),
        Some(FileReader::NoPipe(5)) => Err(Signal::Panic(exception("RuntimeError", "the file was taken (`take`)"))),
        Some(FileReader::NoPipe(_)) => Err(Signal::Panic(exception("RuntimeError", "the process has no pipes (it was started with pipes = false)"))),
        Some(file) => f(file),
        None => Err(Signal::Panic(exception("RuntimeError", "file is closed"))),
    }
}

/// Bytes read from outside the program as text: UTF-8, each ill-formed
/// sequence replaced by U+FFFD (spec/stdlib.md, std.fs), as the compiled
/// modes' `__str_make_lossy`.
pub(crate) fn text_of(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// A line read with its newline, as text without it.
/// A line's text without its newline, `\n` or `\r\n`.
fn text_line(b: &[u8]) -> String {
    text_of(b.strip_suffix(b"\r\n").or_else(|| b.strip_suffix(b"\n")).unwrap_or(b))
}

pub(crate) fn m_file_read_line(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let mut line = Vec::new();
        // spec: Result[str, IoError] (the empty string at EOF)
        match f.read_until(b'\n', &mut line) {
            Ok(0) => Ok(ok_val(Value::Str(Rc::new(String::new())))),
            Ok(_) => Ok(ok_val(Value::Str(Rc::new(text_line(&line))))),
            Err(e) => Ok(err_val(exception("IoError", &e.to_string()))),
        }
    })
}

/// `f.next()`: the next line without its newline, None at the end (`for
/// line in f`; a read error is a fault: a loop has no error channel).
pub(crate) fn m_file_next(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let mut line = Vec::new();
        match f.read_until(b'\n', &mut line) {
            Ok(0) => Ok(enum_val("Option", "None", vec![])),
            Ok(_) => Ok(enum_val("Option", "Some", vec![Value::Str(Rc::new(text_line(&line)))])),
            Err(e) => Err(Signal::Panic(exception("RuntimeError", &e.to_string()))),
        }
    })
}

/// `f.__next_raw()` — the next line with its line end kept (std.csv's
/// reader: a quoted field's `\r\n` stays), None at the end
pub(crate) fn m_file_next_raw(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let mut line = Vec::new();
        match f.read_until(b'\n', &mut line) {
            Ok(0) => Ok(enum_val("Option", "None", vec![])),
            Ok(_) => Ok(enum_val("Option", "Some", vec![Value::Str(Rc::new(text_of(&line)))])),
            Err(e) => Err(Signal::Panic(exception("RuntimeError", &e.to_string()))),
        }
    })
}

pub(crate) fn m_file_write(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    file_put(&recv, to_display(&one_arg(args, "write")?).as_bytes())
}

/// `f.write_bytes(b)` — bytes, as they are
pub(crate) fn m_file_write_bytes(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    file_put(&recv, &bytes_of(&one_arg(args, "write_bytes")?)?)
}

fn file_put(recv: &Value, b: &[u8]) -> InterpResult<Value> {
    with_file(recv, |f| {
        // spec: Result[none, IoError]
        match f.write_all(b) {
            Ok(()) => Ok(ok_val(Value::None)),
            Err(e) => Ok(err_val(exception("IoError", &format!("write: {}", e)))),
        }
    })
}

/// `f.read_bytes(n)` — the next `n` bytes, fewer at the end alone; 1 when
/// `n` is not positive, as std.net's
pub(crate) fn m_file_read_bytes(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let Value::Int(n) = one_arg(args, "read_bytes")? else { return Err(type_error("read_bytes(n: int)".to_string())) };
    with_file(&recv, |f| {
        let mut b = Vec::new();
        match f.read_most(n.max(1) as u64, &mut b) {
            Ok(_) => Ok(ok_val(list_of_bytes(&b))),
            Err(e) => Ok(err_val(exception("IoError", &e.to_string()))),
        }
    })
}

/// `f.read()` — the rest of the file as one string
pub(crate) fn m_file_read(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let mut s = Vec::new();
        match f.read_to_end(&mut s) {
            Ok(_) => Ok(ok_val(Value::Str(Rc::new(text_of(&s))))),
            Err(e) => Ok(err_val(exception("IoError", &e.to_string()))),
        }
    })
}

/// `f.lines()` — the remaining lines (without trailing newlines)
pub(crate) fn m_file_lines(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let mut out = Vec::new();
        loop {
            let mut line = Vec::new();
            match f.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => out.push(Value::Str(Rc::new(text_line(&line)))),
                Err(e) => return Ok(err_val(exception("IoError", &e.to_string()))),
            }
        }
        Ok(ok_val(Value::List(Rc::new(RefCell::new(out)))))
    })
}

// ----- std.sync -----

pub(crate) fn m_arc_clone(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    // the same box
    Ok(recv)
}

/// lock / read / write: a guard (registered as alive), or a panic on a
/// poisoned lock
fn guard_of(i: &mut Interp, recv: Value, kind: u8) -> InterpResult<Value> {
    let Value::Native(n) = recv else { unreachable!() };
    // a lock another task holds: wait for it
    i.lock_wait(&n, kind)?;
    if i.poisoned_locks.iter().any(|p| std::ptr::eq(p.as_ptr(), Rc::as_ptr(&n))) {
        return Err(Signal::Panic(exception("PoisonError", "a task panicked while holding the lock")));
    }
    let g = Rc::new(NativeVal::Guard(n, kind));
    i.live_guards.retain(|(w, _)| w.strong_count() > 0);
    let me = i.sched.current();
    i.live_guards.push((Rc::downgrade(&g), me));
    Ok(Value::Native(g))
}

pub(crate) fn m_lock_lock(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    guard_of(i, recv, 0)
}

pub(crate) fn m_lock_read(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    guard_of(i, recv, 1)
}

pub(crate) fn m_lock_write(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    guard_of(i, recv, 2)
}

pub(crate) fn m_guard_get(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    sync_deref(&recv).ok_or_else(|| type_error("get() on a non-guard".to_string()))
}

pub(crate) fn m_guard_set(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = one_arg(args, "set")?;
    if let Value::Native(n) = &recv {
        if let NativeVal::Guard(lock, kind) = n.as_ref() {
            if *kind == 1 {
                return Err(type_error("cannot set through a read guard".to_string()));
            }
            if let NativeVal::Lock(cell, _) = lock.as_ref() {
                *cell.borrow_mut() = v;
                return Ok(Value::None);
            }
        }
    }
    Err(type_error("set() on a non-guard".to_string()))
}

fn ok_val(v: Value) -> Value {
    enum_val("Result", "Ok", vec![v])
}

fn err_val(e: Value) -> Value {
    enum_val("Result", "Err", vec![e])
}

/// `f.fileno()` — the descriptor under the file (0 for `stdin()`)
pub(crate) fn m_file_fileno(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| Ok(Value::Int(f.descriptor() as i64)))
}

/// `f.take()`: the open file, moved out of `f`
pub(crate) fn m_file_take(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    with_file(&recv, |f| {
        let taken = std::mem::replace(f, FileReader::NoPipe(5));
        Ok(Value::Native(Rc::new(NativeVal::File(RefCell::new(Some(taken))))))
    })
}

/// `f.close()`: the file closes (a second close does nothing). A write
/// goes straight to the system here, so closing alone can fail.
pub(crate) fn m_file_close(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(match file_close(&recv) {
        Ok(()) => ok_val(Value::None),
        Err(why) => err_val(exception("IoError", &why)),
    })
}

/// Close the File behind a value, or say why it cannot be.
fn file_close(recv: &Value) -> Result<(), String> {
    let Value::Native(n) = recv else { unreachable!() };
    let NativeVal::File(f) = n.as_ref() else { unreachable!() };
    let mut f = f.borrow_mut();
    // (a child's stream that this process does not hold has nothing to
    // close)
    if matches!(*f, Some(FileReader::NoPipe(_))) {
        return Ok(());
    }
    f.take().map_or(Ok(()), |f| f.close()).map_err(|e| format!("close: {}", e))
}

/// `f.__flushed()` (std.process): a write goes straight to the system here.
pub(crate) fn m_file_flushed(_i: &mut Interp, _recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(ok_val(Value::None))
}

/// The end of a `with` block that holds a File or a GzFile: it is closed.
/// Standard input stays open, as when `stdin()` is dropped.
pub(crate) fn close_at_end(v: &Value) -> Result<(), String> {
    match v {
        Value::Native(n) => match n.as_ref() {
            NativeVal::File(f) if matches!(*f.borrow(), Some(FileReader::Stdin)) => Ok(()),
            NativeVal::File(_) => file_close(v),
            NativeVal::Gz(g) => g.borrow_mut().finish(),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}
