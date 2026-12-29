//! The stdlib functions and native types outside the prelude's own:
//! std.csv, std.re, std.gzip, and ndarray's functions. One row per
//! function or method gives its pat signature; the checker, both
//! backends and the language server read these tables. The compiled
//! modes run the runtime library's Pat for std.csv, std.re, std.gzip and
//! ndarray's constructors and `matmul` (runtime/std/csv.pat, re.pat, gz.pat,
//! array.pat: its `Regex` and `GzFile` classes replace the native types
//! there), platform.c's C functions for the rest (the `.npy` files); the
//! interpreter has a builtin for each (src/interp/sci.rs).

use crate::ast::TypeExpr;

/// A function: its name, module, signature and runtime symbol (boxed
/// arguments, borrowed; a boxed result, owned) — empty for a function
/// the runtime library implements in Pat (src/mir_lib.rs calls it for
/// the compiled modes). `prelude` is false for
/// a function the checker types itself (a generic one) or that only the
/// MIR emits (`__ndarray1`: its signature then gives the arity alone).
pub struct RtFn {
    pub name: &'static str,
    pub module: &'static str,
    pub sig: &'static str,
    pub symbol: &'static str,
    pub prelude: bool,
}

pub const RT_FNS: &[RtFn] = &[
    RtFn { name: "csv_split", module: "std.csv", sig: "fn(str, char) -> list[str]", symbol: "", prelude: true },
    RtFn { name: "csv_join", module: "std.csv", sig: "fn(list[str], char) -> str", symbol: "", prelude: true },
    RtFn {
        name: "read_csv",
        module: "std.csv",
        sig: "fn(str, char) -> Result[list[list[str]], IoError]",
        symbol: "",
        prelude: true,
    },
    RtFn {
        name: "write_csv",
        module: "std.csv",
        sig: "fn(str, list[list[str]], char) -> Result[none, IoError]",
        symbol: "",
        prelude: true,
    },
    RtFn { name: "regex", module: "std.re", sig: "fn(str) -> Result[Regex, ValueError]", symbol: "", prelude: true },
    RtFn { name: "gz_open", module: "std.gzip", sig: "fn(str, str) -> Result[GzFile, IoError]", symbol: "", prelude: true },
    // ndarray (the checker types these: generic, or a constructor)
    RtFn { name: "__ndarray1", module: "", sig: "fn(int, int, int) -> int", symbol: "", prelude: false },
    RtFn { name: "__ndarray2", module: "", sig: "fn(int, int, int, int) -> int", symbol: "", prelude: false },
    RtFn { name: "__load_npy", module: "", sig: "fn(int, int, int) -> int", symbol: "pat_load_npy", prelude: false },
    RtFn { name: "matmul", module: "std.array", sig: "fn(int, int) -> int", symbol: "", prelude: false },
    RtFn { name: "inv", module: "std.array", sig: "fn(int) -> int", symbol: "", prelude: false },
    RtFn { name: "eigh", module: "std.array", sig: "fn(int) -> int", symbol: "", prelude: false },
    RtFn { name: "save_npy", module: "std.array", sig: "fn(int, int) -> int", symbol: "pat_save_npy", prelude: false },
    RtFn { name: "__map_npy", module: "", sig: "fn(int, int, int) -> int", symbol: "pat_map_npy", prelude: false },
    // std.python's arrays: a copy into a new NumPy array; a Python
    // array's buffer borrowed (`__py_eval_array(expr, kind, rank)`)
    RtFn { name: "py_set_array", module: "std.python", sig: "fn(int, int) -> int", symbol: "pat_py_set_array", prelude: false },
    RtFn { name: "__py_eval_array", module: "", sig: "fn(int, int, int) -> int", symbol: "pat_py_eval_array", prelude: false },
    RtFn { name: "__slice", module: "", sig: "fn(int, int) -> int", symbol: "", prelude: false },
    // the mode flag: 1 in the compiled modes (the C runtime is linked and
    // the runtime library's raw-word intrinsics exist), 0 in the
    // interpreter (pure-pat reference paths only)
    RtFn { name: "__native", module: "", sig: "fn() -> bool", symbol: "pat_native", prelude: true },
    // std.time's wall clock (std.datetime's now and today): nanoseconds
    // since 1970-01-01T00:00 UTC, and the local time zone's UTC offset
    // (seconds east) at an instant
    RtFn { name: "time_ns", module: "std.time", sig: "fn() -> int", symbol: "pat_time_ns", prelude: true },
    RtFn { name: "local_utc_offset", module: "std.time", sig: "fn(int) -> int", symbol: "pat_local_utc_offset", prelude: true },
];

/// The native types: values the program reaches only through their
/// methods (the interpreter's; classes of the runtime library in the
/// compiled modes).
pub const NATIVE_TYPES: &[&str] = &["Regex", "GzFile"];

/// A method of a native type: the type, the name, the signature
/// (without the receiver).
pub struct RtMethod {
    pub ty: &'static str,
    pub name: &'static str,
    pub sig: &'static str,
}

pub const RT_METHODS: &[RtMethod] = &[
    RtMethod { ty: "Regex", name: "matches", sig: "fn(str) -> bool" },
    RtMethod { ty: "Regex", name: "find", sig: "fn(str) -> Option[str]" },
    RtMethod { ty: "Regex", name: "groups", sig: "fn(str) -> Option[list[str]]" },
    RtMethod { ty: "Regex", name: "find_all", sig: "fn(str) -> list[str]" },
    RtMethod { ty: "Regex", name: "replace", sig: "fn(str, str) -> str" },
    RtMethod { ty: "Regex", name: "split", sig: "fn(str) -> list[str]" },
    RtMethod { ty: "GzFile", name: "read_line", sig: "fn() -> Result[str, IoError]" },
    RtMethod { ty: "GzFile", name: "next", sig: "fn() -> Option[str]" },
    RtMethod { ty: "GzFile", name: "skip_line", sig: "fn() -> int" },
    RtMethod { ty: "GzFile", name: "line_byte", sig: "fn(int) -> uint8" },
    RtMethod { ty: "GzFile", name: "line_text", sig: "fn() -> str" },
    RtMethod { ty: "GzFile", name: "line_slice", sig: "fn(int, int) -> str" },
    RtMethod { ty: "GzFile", name: "lines", sig: "fn() -> Result[list[str], IoError]" },
    RtMethod { ty: "GzFile", name: "read", sig: "fn() -> Result[str, IoError]" },
    RtMethod { ty: "GzFile", name: "write", sig: "fn(str) -> Result[none, IoError]" },
    RtMethod { ty: "GzFile", name: "close", sig: "fn() -> Result[none, IoError]" },
];

/// The function named `name`, if the table has one.
pub fn rt_fn(name: &str) -> Option<&'static RtFn> {
    RT_FNS.iter().find(|f| f.name == name)
}

/// A table signature as a type expression (`fn(...) -> R`); the tables
/// are written in pat and parsed once per use.
pub fn sig_type(sig: &str) -> TypeExpr {
    crate::parser::parse_type_text(sig).unwrap_or_else(|e| panic!("stdlib table signature `{}`: {}", sig, e.message))
}

/// The parameters of the prelude's builtins, by name: the checker names
/// them when a call leaves one out or passes one by keyword (a builtin
/// takes its arguments by position). A name ending in `=` is optional.
/// std.math's functions take `x` (`y`, `z`).
pub const BUILTIN_PARAMS: &[(&str, &[&str])] = &[
    ("read_line", &[]),
    ("stdin", &[]),
    ("flush", &[]),
    ("set_threads", &["n"]),
    ("yield_now", &[]),
    ("exists", &["path"]),
    ("remove", &["path"]),
    ("mkdir", &["path"]),
    ("makedirs", &["path"]),
    ("rename", &["src", "dst"]),
    ("list_dir", &["path"]),
    ("is_dir", &["path"]),
    ("is_file", &["path"]),
    ("is_link", &["path"]),
    ("stat", &["path"]),
    ("lstat", &["path"]),
    ("file_size", &["path"]),
    ("mtime", &["path"]),
    ("read_head", &["path", "n"]),
    ("realpath", &["path"]),
    ("getcwd", &[]),
    ("write_bytes", &["path", "data"]),
    ("file_mode", &["path"]),
    ("chmod", &["path", "mode"]),
    ("len", &["x"]),
    ("py_run", &["code"]),
    ("py_eval", &["expr"]),
    ("argv", &[]),
    ("getopt", &["args", "valued"]),
    ("format", &["x", "spec"]),
    ("exit", &["code"]),
    ("perf_counter", &[]),
    ("open", &["path", "mode="]),
    ("read_file", &["path"]),
    ("read_bytes", &["path"]),
    ("write_file", &["path", "contents"]),
    ("par_map", &["xs", "f"]),
    ("matmul", &["a", "b"]),
    ("inv", &["a"]),
    ("eigh", &["a"]),
    ("save_npy", &["path", "a"]),
    ("load_npy", &["path"]),
    ("map_npy", &["path"]),
    ("py_set_array", &["name", "a"]),
    ("py_eval_array", &["expr"]),
    ("alloc", &["n"]),
    ("ptr_at", &["a"]),
    ("ptr_of", &["table"]),
    ("static_alloc", &["n", "align"]),
    ("size_of", &["cls"]),
    ("offset_of", &["cls", "field"]),
    ("float_from_bits", &["u"]),
    ("type_desc", &["x"]),
    ("block_on", &["fut"]),
    ("connect", &["host", "port"]),
    ("listen", &["host", "port"]),
    ("connect_unix", &["path"]),
    ("listen_unix", &["path", "mode="]),
    ("sleep", &["seconds"]),
    ("spawn_local", &["fut"]),
    ("gather", &["futures"]),
    ("csv_split", &["line", "sep"]),
    ("csv_join", &["fields", "sep"]),
    ("read_csv", &["path", "sep"]),
    ("write_csv", &["path", "rows", "sep"]),
    ("regex", &["pattern"]),
    ("gz_open", &["path", "mode"]),
    ("time_ns", &[]),
    ("local_utc_offset", &["t"]),
];

/// A prelude builtin's parameters (`BUILTIN_PARAMS`, std.math's).
pub fn builtin_params(name: &str) -> Option<&'static [&'static str]> {
    use crate::num::{MATH1, MATH2, MATH3, MATH_PRED};
    if MATH1.contains(&name) || MATH_PRED.contains(&name) {
        return Some(&["x"]);
    }
    if MATH2.contains(&name) {
        return Some(if name == "atan2" { &["y", "x"] } else { &["x", "y"] });
    }
    if MATH3.contains(&name) {
        return Some(&["x", "y", "z"]);
    }
    BUILTIN_PARAMS.iter().find(|(n, _)| *n == name).map(|(_, ps)| *ps)
}

/// The parameter count of a table signature.
pub fn arity(sig: &str) -> usize {
    match sig_type(sig) {
        TypeExpr::Function { params, .. } => params.len(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_signature_parses() {
        for f in RT_FNS {
            assert!(matches!(sig_type(f.sig), TypeExpr::Function { .. }), "{}", f.name);
        }
        for m in RT_METHODS {
            assert!(matches!(sig_type(m.sig), TypeExpr::Function { .. }), "{}.{}", m.ty, m.name);
            assert!(NATIVE_TYPES.contains(&m.ty));
        }
    }
}
