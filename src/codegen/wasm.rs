//! The wasm target (`patc --target wasm`): the LLVM backend's IR and
//! the C runtime compiled for wasm32-wasip1, linked by wasm-ld into a
//! module that wasmtime (any WASI preview 1 host) runs.
//!
//! The IR passes every value handle as an `i64`; the runtime's C
//! functions take pointers, 32 bits on wasm32, and wasm checks that a
//! call's signature matches its callee exactly. So the runtime
//! functions the program calls get a shim in the IR — the declared
//! `i64` signature outside, the C prototype inside (`inttoptr` in,
//! `ptrtoint` out) — built from the prototypes in runtime/c. The
//! callbacks go the other way already matched: the runtime calls
//! compiled methods, operators and trampolines through word-typed
//! function pointers (core.c, `Word`).
//!
//! WASI preview 1 has one thread and no stack switching: a program with
//! generators, tasks, channels or async is linked again with the
//! runtime's contexts (PAT_ONE_THREAD: the pool's threads as green
//! threads; PAT_ASYNCIFY) and rewritten by Binaryen's asyncify (spec/tooling.md). An
//! `extern` C function links against WASI's libc at wasm32's C widths.
//! Left out (no sockets, no dlopen): std.net and std.python. A program
//! that uses one fails at the link, and the error names the feature.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A C or IR scalar type at the call boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ty {
    Void,
    Ptr,
    I64,
    I32,
    I8,
    F64,
    F32,
}

impl Ty {
    fn ir(self) -> &'static str {
        match self {
            Ty::Void => "void",
            Ty::Ptr => "i8*",
            Ty::I64 => "i64",
            Ty::I32 => "i32",
            Ty::I8 => "i8",
            Ty::F64 => "double",
            Ty::F32 => "float",
        }
    }
}

/// A function's return and parameter types, and whether a C result
/// narrower than the IR's is a signed integer (`int`, `ssize_t`: a
/// negative result sign-extends to the IR's i64; `size_t`, `uint32_t`
/// zero-extend). Two signatures are equal by their types (the IR's
/// declaration carries no signedness).
#[derive(Clone, Debug)]
pub(crate) struct Sig {
    pub ret: Ty,
    pub params: Vec<Ty>,
    pub ret_signed: bool,
}

impl PartialEq for Sig {
    fn eq(&self, other: &Sig) -> bool {
        self.ret == other.ret && self.params == other.params
    }
}

impl Eq for Sig {}

impl Sig {
    fn new(ret: Ty, params: Vec<Ty>) -> Sig {
        Sig { ret, params, ret_signed: false }
    }
}

/// The type of a C declaration (a return type, or a parameter with
/// its name), lowered for wasm32.
fn c_type(decl: &str) -> Option<Ty> {
    c_type_signed(decl).map(|(t, _)| t)
}

/// `c_type`, and whether the type is a signed integer narrower than 64
/// bits (`int`, `int32_t`, `ssize_t`, `char`, `int8_t`: signed on
/// wasm32; `unsigned`, `uint32_t`, `size_t`, `uint8_t`, `bool` not).
fn c_type_signed(decl: &str) -> Option<(Ty, bool)> {
    let d = decl.trim();
    let unsigned = d.split_whitespace().any(|w| w == "unsigned");
    let t = c_type_word(d)?;
    let first = d.split_whitespace().find(|w| *w != "const" && *w != "unsigned" && *w != "signed").unwrap_or("");
    let signed = matches!(t, Ty::I32 | Ty::I8) && !unsigned && matches!(first, "int" | "int32_t" | "ssize_t" | "char" | "int8_t");
    Some((t, signed))
}

fn c_type_word(decl: &str) -> Option<Ty> {
    let d = decl.trim();
    if d.contains('*') || d.contains("(*") {
        return Some(Ty::Ptr);
    }
    let words: Vec<&str> = d.split_whitespace().filter(|w| *w != "const" && *w != "unsigned" && *w != "signed").collect();
    // the type is the first word; a second one is the parameter's name
    match *words.first()? {
        "void" => Some(Ty::Void),
        "int64_t" | "uint64_t" | "Word" | "long" => Some(Ty::I64),
        "int" | "int32_t" | "uint32_t" | "size_t" | "ssize_t" => Some(Ty::I32),
        "char" | "uint8_t" | "int8_t" | "bool" | "_Bool" => Some(Ty::I8),
        "double" => Some(Ty::F64),
        "float" => Some(Ty::F32),
        // the runtime's function-pointer typedefs
        "PatMethodFn" | "PatOperatorFn" | "PatTrampFn" => Some(Ty::Ptr),
        _ => None,
    }
}

/// Split at the commas outside parentheses.
fn split_top(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// The prototypes of the runtime's exported functions (`pat_*`
/// definitions and declarations at the start of a line, not `static`).
pub(crate) fn runtime_prototypes(src: &str) -> HashMap<String, Sig> {
    scan_prototypes(src).0
}

/// The runtime's prototypes (`runtime_prototypes`), and the names of the
/// `pat_*` functions defined or declared at the start of a line whose
/// prototype could not be read (a type the table does not know, a
/// parameter list that does not close): a call of one is an error, not
/// a call at the IR's signature. A parameter list may run over several
/// lines.
fn scan_prototypes(src: &str) -> (HashMap<String, Sig>, HashSet<String>) {
    let mut out = HashMap::new();
    let mut unread = HashSet::new();
    let lines: Vec<&str> = src.lines().collect();
    for (k, line) in lines.iter().enumerate() {
        if line.starts_with(' ') || line.starts_with('\t') || line.starts_with("static") || line.starts_with('#') {
            continue;
        }
        let Some(at) = line.find("pat_") else { continue };
        let head = &line[..at];
        if head.is_empty() || head.contains(['(', '=', ';', '/', '"']) {
            continue;
        }
        let first = &line[at..];
        let Some(open) = first.find('(') else { continue };
        let name = &first[..open];
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        // the prototype, its parameter list over as many as 8 lines
        let mut rest = first.to_string();
        let mut close = None;
        for extra in 0..8 {
            if extra > 0 {
                match lines.get(k + extra) {
                    Some(next) => {
                        rest.push(' ');
                        rest.push_str(next.trim());
                    }
                    None => break,
                }
            }
            let mut depth = 0i32;
            for (i, c) in rest[open..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(open + i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if close.is_some() {
                break;
            }
        }
        let Some(close) = close else {
            unread.insert(name.to_string());
            continue;
        };
        let tail = rest[close + 1..].trim();
        if !(tail.starts_with('{') || tail.starts_with(';')) {
            continue;
        }
        let Some((ret, ret_signed)) = c_type_signed(head) else {
            unread.insert(name.to_string());
            continue;
        };
        let ps = rest[open + 1..close].trim();
        let mut params = Vec::new();
        let mut ok = true;
        if !(ps.is_empty() || ps == "void") {
            for p in split_top(ps) {
                match c_type(p) {
                    Some(t) => params.push(t),
                    None => ok = false,
                }
            }
        }
        if ok {
            out.insert(name.to_string(), Sig { ret, params, ret_signed });
        } else {
            unread.insert(name.to_string());
        }
    }
    // a function read in one place (its definition, say) is read
    unread.retain(|n| !out.contains_key(n));
    (out, unread)
}

/// An IR type as the backend writes it.
fn ir_type(t: &str) -> Option<Ty> {
    let t = t.trim();
    if t.ends_with('*') {
        return Some(Ty::Ptr);
    }
    match t {
        "void" => Some(Ty::Void),
        "i64" => Some(Ty::I64),
        "i32" => Some(Ty::I32),
        "i8" | "i1" => Some(Ty::I8),
        "double" => Some(Ty::F64),
        "float" => Some(Ty::F32),
        _ => None,
    }
}

/// The end of a declaration's parameter list: the index in `line` of the
/// parenthesis closing the one after `@NAME`, with what follows it (the
/// function's attributes, `memory(none) nounwind`).
fn declare_params_end(line: &str) -> Option<usize> {
    let at = line.find(" @")?;
    let open = at + line[at..].find('(')?;
    let mut depth = 0i32;
    for (i, c) in line[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// A declaration without its function attributes (`declare i64
/// @pat_f(i64) memory(none) nounwind willreturn` → `declare i64
/// @pat_f(i64)`): the attributes the LLVM backend gives the IR's
/// signature (to_llvm's PURE_RUNTIME and READ_RUNTIME hints), which a
/// shim's C declaration does not carry over.
fn declare_without_attrs(line: &str) -> &str {
    match (line.starts_with("declare "), declare_params_end(line)) {
        (true, Some(close)) => &line[..=close],
        _ => line,
    }
}

/// `declare RET @NAME(PARAMS)` → (name, signature); the function's
/// attributes after the parameters are not read.
fn parse_declare(line: &str) -> Option<(String, Sig)> {
    let line = declare_without_attrs(line);
    let rest = line.strip_prefix("declare ")?;
    let at = rest.find(" @")?;
    // a result's attributes come before its type
    let ret = ir_type(rest[..at].split_whitespace().last()?)?;
    let rest = &rest[at + 2..];
    let open = rest.find('(')?;
    let name = rest[..open].to_string();
    let close = rest.rfind(')')?;
    let ps = rest[open + 1..close].trim();
    let mut params = Vec::new();
    if !ps.is_empty() {
        for p in split_top(ps) {
            // a parameter may carry attributes after its type
            params.push(ir_type(p.split_whitespace().next()?)?);
        }
    }
    Some((name, Sig::new(ret, params)))
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$'
}

/// The positions of `@name` used as that whole identifier.
fn uses_of(ir: &str, name: &str) -> Vec<usize> {
    let pat = format!("@{}", name);
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = ir[from..].find(&pat) {
        let at = from + i;
        let end = at + pat.len();
        if !ir[end..].starts_with(is_ident) {
            out.push(at);
        }
        from = end;
    }
    out
}

/// One argument or result conversion from the IR's type to C's (or a
/// C result's to the IR's): a narrower integer widens by its sign when
/// `signed` (a C `int` result of -1 stays -1), else by zeros.
fn convert_in(from: Ty, to: Ty, v: &str, out: &str, signed: bool) -> Option<String> {
    Some(match (from, to) {
        (a, b) if a == b => return Some(String::new()),
        (Ty::I64, Ty::Ptr) => format!("  {} = inttoptr i64 {} to i8*\n", out, v),
        (Ty::Ptr, Ty::I64) => format!("  {} = ptrtoint i8* {} to i64\n", out, v),
        (Ty::I64, Ty::I32) | (Ty::I64, Ty::I8) | (Ty::I32, Ty::I8) => format!("  {} = trunc {} {} to {}\n", out, from.ir(), v, to.ir()),
        (Ty::I8, Ty::I32) | (Ty::I8, Ty::I64) | (Ty::I32, Ty::I64) => {
            format!("  {} = {} {} {} to {}\n", out, if signed { "sext" } else { "zext" }, from.ir(), v, to.ir())
        }
        _ => return None,
    })
}

/// Shim every runtime function the IR calls whose declared signature is
/// not its C prototype on wasm32. A disagreement no conversion bridges
/// is an error naming the function.
pub(crate) fn shim_runtime_calls(ir: &str, protos: &HashMap<String, Sig>, unreadable: &HashSet<String>) -> Result<String, String> {
    shim_calls(ir, protos, unreadable, false)
}

/// `all`: every declaration, called or not (the test of the backend's
/// declaration table against runtime/c's prototypes).
fn shim_calls(ir: &str, protos: &HashMap<String, Sig>, unreadable: &HashSet<String>, all: bool) -> Result<String, String> {
    // a shimmed function's declaration is rewritten whole: every
    // declaration's attributes (to_llvm's PURE_RUNTIME and READ_RUNTIME
    // hints) go first
    let stripped: String = ir.lines().map(|l| format!("{}\n", declare_without_attrs(l))).collect();
    let ir = stripped.as_str();
    let mut decls: Vec<(String, Sig, String)> = Vec::new();
    for line in ir.lines() {
        if let Some((name, sig)) = parse_declare(line) {
            decls.push((name, sig, line.to_string()));
        }
    }
    let mut out = ir.to_string();
    let mut shims = String::new();
    let mut bad = Vec::new();
    let mut unread = Vec::new();
    for (name, ir_sig, line) in decls {
        if !all && uses_of(&out, &name).len() <= 1 {
            // declared, never called
            continue;
        }
        let Some(c_sig) = protos.get(&name) else {
            // a runtime function whose prototype scan_prototypes could not
            // read would be called at the IR's signature: wasm-ld then
            // links a trap in its place where the two differ. (A function
            // the wasm runtime does not have, std.net's TLS, stays an
            // import, as before.)
            if unreadable.contains(&name) {
                unread.push(name);
            }
            continue;
        };
        if *c_sig == ir_sig {
            continue;
        }
        if c_sig.params.len() != ir_sig.params.len() {
            bad.push(format!("{} (IR {:?}, C {:?})", name, ir_sig, c_sig));
            continue;
        }
        let mut body = String::new();
        let mut args = Vec::new();
        let mut ok = true;
        for (i, (&f, &t)) in ir_sig.params.iter().zip(&c_sig.params).enumerate() {
            let v = format!("%a{}", i);
            let c = format!("%c{}", i);
            match convert_in(f, t, &v, &c, false) {
                Some(s) if s.is_empty() => args.push(format!("{} {}", t.ir(), v)),
                Some(s) => {
                    body.push_str(&s);
                    args.push(format!("{} {}", t.ir(), c));
                }
                None => ok = false,
            }
        }
        let call = format!("call {} @{}({})", c_sig.ret.ir(), name, args.join(", "));
        match (c_sig.ret, ir_sig.ret) {
            (_, Ty::Void) => {
                body.push_str(&format!("  {}\n  ret void\n", call));
            }
            (c, i) if c == i => {
                body.push_str(&format!("  %r = {}\n  ret {} %r\n", call, i.ir()));
            }
            (c, i) => match convert_in(c, i, "%r", "%w", c_sig.ret_signed) {
                Some(s) => body.push_str(&format!("  %r = {}\n{}  ret {} %w\n", call, s, i.ir())),
                None => ok = false,
            },
        }
        if !ok {
            bad.push(format!("{} (IR {:?}, C {:?})", name, ir_sig, c_sig));
            continue;
        }
        // calls go to the shim; the C function is declared as C has it
        let shim = format!("{}.w", name);
        for at in uses_of(&out, &name).into_iter().rev() {
            out.replace_range(at + 1..at + 1 + name.len(), &shim);
        }
        let params: Vec<String> = ir_sig.params.iter().enumerate().map(|(i, t)| format!("{} %a{}", t.ir(), i)).collect();
        let c_params: Vec<&str> = c_sig.params.iter().map(|t| t.ir()).collect();
        out = out.replacen(
            &line.replacen(&format!("@{}(", name), &format!("@{}(", shim), 1),
            &format!("declare {} @{}({})", c_sig.ret.ir(), name, c_params.join(", ")),
            1,
        );
        shims.push_str(&format!(
            "define internal {} @{}({}) alwaysinline {{\n{}}}\n\n",
            ir_sig.ret.ir(),
            shim,
            params.join(", "),
            body
        ));
    }
    if !bad.is_empty() {
        return Err(format!("the IR's declaration of a runtime function disagrees with the C runtime: {}", bad.join("; ")));
    }
    if !unread.is_empty() {
        return Err(format!(
            "the wasm target cannot read the C prototype of {} in runtime/c (a type it does not know?): runtime_prototypes in src/codegen/wasm.rs reads them",
            unread.join(", ")
        ));
    }
    out.push('\n');
    out.push_str(&shims);
    Ok(out)
}

/// The WASI sysroot: PAT_WASI_SYSROOT, else Homebrew's wasi-libc, else
/// the usual system places.
fn wasi_sysroot() -> Result<PathBuf, String> {
    if let Ok(s) = std::env::var("PAT_WASI_SYSROOT") {
        return Ok(PathBuf::from(s));
    }
    let mut candidates = Vec::new();
    if let Ok(o) = Command::new("brew").args(["--prefix", "wasi-libc"]).output() {
        if o.status.success() {
            let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
            candidates.push(PathBuf::from(p).join("share/wasi-sysroot"));
        }
    }
    candidates.push(PathBuf::from("/opt/homebrew/opt/wasi-libc/share/wasi-sysroot"));
    candidates.push(PathBuf::from("/usr/local/opt/wasi-libc/share/wasi-sysroot"));
    candidates.push(PathBuf::from("/usr/share/wasi-sysroot"));
    candidates
        .into_iter()
        .find(|p| p.join("lib/wasm32-wasip1/libc.a").exists())
        .ok_or_else(|| "the wasm target needs a WASI sysroot: install wasi-libc (`brew install wasi-libc`) or set PAT_WASI_SYSROOT".to_string())
}

/// wasm-ld: on the PATH, else Homebrew's lld.
fn wasm_ld() -> Result<PathBuf, String> {
    for p in ["wasm-ld", "/opt/homebrew/opt/lld/bin/wasm-ld", "/usr/local/opt/lld/bin/wasm-ld"] {
        if Command::new(p).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return Ok(PathBuf::from(p));
        }
    }
    Err("the wasm target needs wasm-ld: install lld (`brew install lld`)".to_string())
}

fn run(cmd: &Path, args: &[String]) -> Result<String, String> {
    let o = Command::new(cmd).args(args).output().map_err(|e| format!("cannot run {}: {}", cmd.display(), e))?;
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    if !o.status.success() {
        return Err(err);
    }
    Ok(err)
}

/// The feature behind a runtime function left out on wasm.
fn feature_of(symbol: &str) -> String {
    let s = symbol.trim_start_matches("pat_");
    if s.starts_with("py_") {
        "std.python".to_string()
    } else if s.starts_with("gz_") || ["gzopen", "gzbuffer", "gzgets", "gzread", "gzwrite", "gzclose", "gzerror", "compress2", "compressBound", "crc32"].contains(&symbol) {
        "std.gzip".to_string()
    } else if s.starts_with("sock_") || ["accept", "recv", "send", "getsockname"].contains(&symbol) {
        "std.net".to_string()
    } else if s == "getuid" {
        "std.process's `getuid`".to_string()
    } else if symbol.starts_with("pat_") && (s.starts_with("proc_") || s.starts_with("fd_") || ["pipe", "close_fd"].contains(&s)) {
        "std.process (child processes, pipes, descriptors)".to_string()
    } else if s.starts_with("gen_") {
        "generators (`yield`)".to_string()
    } else if s.starts_with("chan_") {
        "channels (`Channel`)".to_string()
    } else if ["spawn", "task", "future", "await", "block_on", "gather", "sleep", "tasks_"].iter().any(|p| s.starts_with(p)) {
        "tasks and async (`spawn`, `async def`, `await`)".to_string()
    } else if !symbol.starts_with("pat_") {
        format!("the C function `{}` (`extern`)", symbol)
    } else {
        format!("the runtime function `{}`", symbol)
    }
}

/// An `extern` function's C signature on wasm32: `int` is C's `long`
/// (32 bits there, as `size_t` is; spec/ownership.md), `int64` and
/// `uint64` stay 64 bits, a pointer or a string is 32 bits.
fn extern_sig(f: &crate::ast::ExternFn) -> Option<Sig> {
    use crate::ast::{ffi_kind_of, FfiKind, TypeExpr};
    fn ty(t: &Option<TypeExpr>) -> Option<Ty> {
        let wide = matches!(t, Some(TypeExpr::Name(n)) if n == "int64" || n == "uint64");
        Some(match ffi_kind_of(t)? {
            FfiKind::Int if wide => Ty::I64,
            FfiKind::Int => Ty::I32,
            FfiKind::Float => Ty::F64,
            FfiKind::Float32 => Ty::F32,
            FfiKind::Bool => Ty::I8,
            FfiKind::Str | FfiKind::Ptr { .. } => Ty::Ptr,
            FfiKind::None => Ty::Void,
            FfiKind::IntN { bits: 8, .. } => Ty::I8,
            FfiKind::IntN { .. } => Ty::I32,
        })
    }
    let ret = if f.ret.is_none() { Ty::Void } else { ty(&f.ret)? };
    // a C int result is signed, as an intN's; a uintN's, a bool's not
    let ret_signed = matches!(ffi_kind_of(&f.ret), Some(FfiKind::Int) | Some(FfiKind::IntN { signed: true, .. }));
    let params = f
        .params
        .iter()
        .map(|p| match &p.kind {
            crate::ast::ParamKind::Normal { ty: t, .. } => ty(t),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Sig { ret, params, ret_signed })
}

/// The libc functions the runtime library declares (runtime/*.pat), as
/// C has them on wasm32.
const LIBRARY_LIBC: &[(&str, Ty, &[Ty])] = &[
    ("fopen", Ty::Ptr, &[Ty::Ptr, Ty::Ptr]),
    ("fclose", Ty::I32, &[Ty::Ptr]),
    ("fflush", Ty::I32, &[Ty::Ptr]),
    ("fileno", Ty::I32, &[Ty::Ptr]),
    ("read", Ty::I32, &[Ty::I32, Ty::Ptr, Ty::I32]),
    ("memchr", Ty::Ptr, &[Ty::Ptr, Ty::I32, Ty::I32]),
    ("memmove", Ty::Ptr, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("fwrite", Ty::I32, &[Ty::Ptr, Ty::I32, Ty::I32, Ty::Ptr]),
    ("setvbuf", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::I32, Ty::I32]),
    ("strlen", Ty::I32, &[Ty::Ptr]),
    ("memcpy", Ty::Ptr, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("memcmp", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("malloc", Ty::Ptr, &[Ty::I32]),
    ("access", Ty::I32, &[Ty::Ptr, Ty::I32]),
    ("remove", Ty::I32, &[Ty::Ptr]),
    ("regfree", Ty::Void, &[Ty::Ptr]),
    ("getentropy", Ty::I32, &[Ty::Ptr, Ty::I32]),
    // std.gzip (runtime/std/gz.pat): zlib's uLong and uInt are 32 bits
    // on wasm32, off_t 64
    ("gzopen", Ty::Ptr, &[Ty::Ptr, Ty::Ptr]),
    ("gzdopen", Ty::Ptr, &[Ty::I32, Ty::Ptr]),
    ("lseek", Ty::I64, &[Ty::I32, Ty::I64, Ty::I32]),
    ("dup", Ty::I32, &[Ty::I32]),
    ("gzbuffer", Ty::I32, &[Ty::Ptr, Ty::I32]),
    ("gzread", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("gzerror", Ty::Ptr, &[Ty::Ptr, Ty::Ptr]),
    ("gzwrite", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("gzclose", Ty::I32, &[Ty::Ptr]),
    ("compressBound", Ty::I32, &[Ty::I32]),
    ("compress2", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::Ptr, Ty::I32, Ty::I32]),
    ("crc32", Ty::I32, &[Ty::I32, Ty::Ptr, Ty::I32]),
    ("compress", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("fdopen", Ty::Ptr, &[Ty::I32, Ty::Ptr]),
    ("close", Ty::I32, &[Ty::I32]),
    ("write", Ty::I32, &[Ty::I32, Ty::Ptr, Ty::I32]),
    ("rename", Ty::I32, &[Ty::Ptr, Ty::Ptr]),
    ("memset", Ty::Ptr, &[Ty::Ptr, Ty::I32, Ty::I32]),
    ("getenv", Ty::Ptr, &[Ty::Ptr]),
    ("setenv", Ty::I32, &[Ty::Ptr, Ty::Ptr, Ty::I32]),
    ("unsetenv", Ty::I32, &[Ty::Ptr]),
    ("strerror", Ty::Ptr, &[Ty::I32]),
];

/// A LIBRARY_LIBC entry's signature: its integer result signed (`int`,
/// `ssize_t`: `read`'s -1, `memcmp`'s order) but for the unsigned ones
/// (`size_t`, zlib's `uLong`).
fn library_libc_sig(name: &str, ret: Ty, params: &[Ty]) -> Sig {
    let unsigned = matches!(name, "strlen" | "fwrite" | "compressBound" | "crc32");
    Sig { ret, params: params.to_vec(), ret_signed: matches!(ret, Ty::I32 | Ty::I8) && !unsigned }
}

/// CORE-MATH's sources on wasm32 (runtime/vendor/core-math): WASI's
/// fenv.h names no floating-point exception and no rounding mode but
/// round-to-nearest (wasm has neither flags nor modes). The exceptions are
/// 0, which their fe* calls take as none (the flags only ever set status
/// or errno, no result); the other rounding modes distinct values
/// fegetround never returns.
const CORE_MATH_WASM_FLAGS: &[&str] = &[
    "-DFE_INVALID=0",
    "-DFE_DIVBYZERO=0",
    "-DFE_OVERFLOW=0",
    "-DFE_UNDERFLOW=0",
    "-DFE_INEXACT=0",
    "-DFE_DOWNWARD=0x400",
    "-DFE_UPWARD=0x800",
    "-DFE_TOWARDZERO=0xc00",
    "-Wno-ignored-pragmas",
];

/// The C runtime's sources (the value model, the dataframe kernels, the
/// platform layer, std.math's CORE-MATH functions): the native build's.
fn runtime_sources() -> Vec<std::path::PathBuf> {
    super::runtime_sources()
}

/// The runtime's sources for prototype parsing: the value model, the
/// dataframe kernels, the platform layer, tasks, the executor, generators, std.gzip in memory, the shared header
/// (which declares the cross-file functions), std.math's float32 table and inverse error functions
/// (math.c, erfinv.c): every `pat_*` function the IR may call. CORE-MATH's
/// functions take and return C's double and float, as the IR declares
/// them: no shim.
fn runtime_proto_sources() -> Vec<std::path::PathBuf> {
    let dir = super::pat_home().join("runtime/c");
    ["core.c", "dataframe.c", "platform.c", "pool.c", "executor.c", "generator.c", "gz_deflate.c", "gz_inflate.c", "internal.h", "math.c", "erfinv.c"].iter().map(|f| dir.join(f)).collect()
}

/// Compile the IR and the runtime for wasm32-wasip1 and link them.
pub(crate) fn build(ir: &str, out: &Path, externs: &[&crate::ast::ExternFn], exports: &[String], env_imports: &[String], web: bool) -> Result<(), String> {
    let runtime_cs = runtime_sources();
    let mut src = String::new();
    for c in &runtime_proto_sources() {
        src.push_str(&std::fs::read_to_string(c).map_err(|e| format!("cannot read {}: {}", c.display(), e))?);
        src.push('\n');
    }
    let (mut protos, unreadable) = scan_prototypes(&src);
    // the C allocator, which std.ptr's memory comes from (`size_t` is
    // 32 bits on wasm32)
    let alloc_fns = [("calloc", Ty::Ptr, vec![Ty::I32, Ty::I32]), ("realloc", Ty::Ptr, vec![Ty::Ptr, Ty::I32]), ("free", Ty::Void, vec![Ty::Ptr])];
    for (name, ret, params) in alloc_fns {
        protos.insert(name.to_string(), Sig::new(ret, params));
    }
    // the C functions the runtime library calls (runtime/*.pat, `__c_`
    // externs: its `int` is C's `size_t` there)
    for (name, ret, params) in LIBRARY_LIBC {
        protos.insert(name.to_string(), library_libc_sig(name, *ret, params));
    }
    for f in externs {
        if let Some(sig) = extern_sig(f) {
            protos.insert(crate::codegen::extern_symbol(&f.name).to_string(), sig);
        }
    }
    let mut ir = shim_runtime_calls(ir, &protos, &unreadable)?;
    // the triple clang compiles for (a module without one draws
    // -Woverride-module)
    if let Some(t) = crate::codegen::clang_triple("cc", &["--target=wasm32-wasip1"]) {
        ir = format!("target triple = \"{}\"\n{}", t, ir);
    }
    let sysroot = wasi_sysroot()?;
    let ld = wasm_ld()?;
    let base = out.display().to_string();
    let ll = format!("{}.ll", base);
    std::fs::write(&ll, &ir).map_err(|e| format!("cannot write {}: {}", ll, e))?;
    // with link-time optimization when wasm-ld reads the compiler's
    // bitcode (they come from different LLVM releases); without it
    // otherwise
    let attempt = |coro: bool| match compile_and_link(&ll, &runtime_cs, &sysroot, &ld, &base, true, coro, web, exports, env_imports) {
        Err(Link::Other(_)) => compile_and_link(&ll, &runtime_cs, &sysroot, &ld, &base, false, coro, web, exports, env_imports),
        r => r,
    };
    // generators, tasks, channels and async need the runtime's contexts
    // (runtime/c/context.h) and asyncify: only the programs that call them
    // (the first link says so) pay for them
    match attempt(false) {
        Err(Link::Missing(_, true)) => attempt(true),
        r => r,
    }
    .map_err(|e| match e {
        Link::Missing(m, _) => m,
        Link::Other(m) => m,
    })
}

/// zlib (runtime/vendor/zlib) for wasm32-wasip1 as one relocatable
/// object, compiled once into the cargo target directory (written whole,
/// then renamed: builds in parallel never read a partial object); the
/// linker keeps only what the program calls. None when it does not
/// compile (std.gzip is then reported missing, as before).
fn zlib_object(target: &[String], ld: &Path) -> Option<PathBuf> {
    let cache = super::cache_dir();
    let obj = cache.join("zlib-1.3.1.wasm32-wasip1.o");
    if obj.exists() {
        return Some(obj);
    }
    let src = super::pat_home().join("runtime/vendor/zlib");
    let tmp = cache.join(format!("zlib-1.3.1.{}", crate::unique_tag()));
    std::fs::create_dir_all(&tmp).ok()?;
    let files = [
        "adler32", "compress", "crc32", "deflate", "gzclose", "gzlib", "gzread", "gzwrite", "infback", "inffast", "inflate",
        "inftrees", "trees", "uncompr", "zutil",
    ];
    let mut objs = Vec::new();
    for f in files {
        let o = tmp.join(format!("{}.o", f));
        let mut a = target.to_vec();
        a.extend(["-O2", "-DHAVE_UNISTD_H", "-DHAVE_STDARG_H", "-w", "-c"].map(String::from));
        a.push(src.join(format!("{}.c", f)).display().to_string());
        a.extend(["-o".to_string(), o.display().to_string()]);
        if run(Path::new("cc"), &a).is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
            return None;
        }
        objs.push(o.display().to_string());
    }
    let merged = tmp.join("zlib.o");
    let mut a = vec!["-r".to_string(), "-o".to_string(), merged.display().to_string()];
    a.extend(objs);
    let ok = run(ld, &a).is_ok() && std::fs::rename(&merged, &obj).is_ok();
    let _ = std::fs::remove_dir_all(&tmp);
    if ok { Some(obj) } else { None }
}

/// Why a wasm build failed: a feature the target leaves out (named), or
/// anything else.
enum Link {
    /// the message, and whether the coroutine build provides some
    Missing(String, bool),
    Other(String),
}

/// The features the coroutine build (PAT_ONE_THREAD, PAT_ASYNCIFY) provides.
fn coro_feature(f: &str) -> bool {
    f.starts_with("generators") || f.starts_with("channels") || f.starts_with("tasks and async")
}

/// Binaryen's wasm-opt: on the PATH, else Homebrew's.
fn wasm_opt() -> Option<PathBuf> {
    ["wasm-opt", "/opt/homebrew/bin/wasm-opt", "/usr/local/bin/wasm-opt"]
        .into_iter()
        .find(|p| Command::new(p).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
        .map(PathBuf::from)
}

fn compile_and_link(ll: &str, runtime_cs: &[std::path::PathBuf], sysroot: &Path, ld: &Path, base: &str, lto: bool, coro: bool, web: bool, exports: &[String], env_imports: &[String]) -> Result<(), Link> {
    let target = vec!["--target=wasm32-wasip1".to_string(), format!("--sysroot={}", sysroot.display())];
    let prog_o = format!("{}.prog.o", base);
    let cc = Path::new("cc");
    let lto_flag: Vec<String> = if lto { vec!["-flto".to_string()] } else { vec![] };
    let mut a = target.clone();
    a.extend(lto_flag.clone());
    a.extend(["-O3", "-c", ll, "-o", &prog_o].map(String::from));
    run(cc, &a).map_err(Link::Other)?;
    let mut rt_os = Vec::new();
    for (i, runtime_c) in runtime_cs.iter().enumerate() {
        let rt_o = format!("{}.runtime{}.o", base, i);
        let mut a = target.clone();
        a.extend(lto_flag.clone());
        a.extend(["-O2", "-c"].map(String::from));
        if coro {
            a.extend(["-DPAT_ONE_THREAD", "-DPAT_ASYNCIFY"].map(String::from));
        }
        if runtime_c.to_string_lossy().contains("vendor/core-math") || runtime_c.ends_with("erfinv.c") {
            a.extend(CORE_MATH_WASM_FLAGS.iter().map(|s| s.to_string()));
        }
        // zlib's header (std.gzip, std.bgzf's block reader), from the vendored sources
        a.push(format!("-I{}", super::pat_home().join("runtime/vendor/zlib").display()));
        a.push(runtime_c.display().to_string());
        // compiled once per sources and flags (the cache in the target
        // directory), as for a native build
        super::cached_c_object(runtime_c, &["cc".to_string()], &a, Path::new(&rt_o), |out| {
            let mut full = a.clone();
            full.extend(["-o".to_string(), out.display().to_string()]);
            run(cc, &full).map(|_| ())
        })
        .map_err(Link::Other)?;
        rt_os.push(rt_o);
    }
    let lib = sysroot.join("lib/wasm32-wasip1");
    let mut args = vec![
        "-m".to_string(),
        "wasm32".to_string(),
        lib.join("crt1-command.o").display().to_string(),
        prog_o.clone(),
    ];
    args.extend(rt_os);
    // zlib (std.gzip): the vendored sources, compiled once for wasm
    if let Some(z) = zlib_object(&target, ld) {
        args.push(z.display().to_string());
    }
    args.push(format!("-L{}", lib.display()));
    args.push("-lc".to_string());
    args.push("-lm".to_string());
    // the C stack (the program's frames live in linear memory)
    args.push("-z".to_string());
    args.push("stack-size=8388608".to_string());
    if web {
        // a browser-callable module: the host calls the program's
        // `export def`s and moves strings through the C allocator, and
        // the functions declared under `extern "env":` arrive as `env`
        // imports; any other undefined symbol stays a link error
        let allowed = format!("{}.env-imports", base);
        std::fs::write(&allowed, env_imports.iter().map(|n| format!("{}\n", n)).collect::<String>())
            .map_err(|e| Link::Other(format!("cannot write {}: {}", allowed, e)))?;
        args.push(format!("--allow-undefined-file={}", allowed));
        for e in exports {
            args.push(format!("--export={}", e));
        }
        args.push("--export=malloc".to_string());
        args.push("--export=free".to_string());
    }
    args.push("-o".to_string());
    args.push(base.to_string());
    if let Err(e) = run(ld, &args) {
        let mut missing: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for line in e.lines() {
            if let Some(i) = line.find("undefined symbol: ") {
                let sym = line[i + "undefined symbol: ".len()..].trim().to_string();
                let f = feature_of(&sym);
                if seen.insert(f.clone()) {
                    missing.push(f);
                }
            }
        }
        if !missing.is_empty() {
            // the coroutine build provides some: try it, its own error
            // names only the rest
            let fixable = !coro && missing.iter().any(|f| coro_feature(f));
            // the host's own functions: a browser-callable module
            let hint = if !web && !env_imports.is_empty() {
                format!(" (`extern \"env\":` functions are the host's: link with --web to import them)")
            } else {
                String::new()
            };
            return Err(Link::Missing(format!("the wasm target does not support {} yet{}", missing.join(", "), hint), fixable));
        }
        return Err(Link::Other(format!("wasm-ld failed: {}", e.trim())));
    }
    if coro {
        // the contexts' switches unwind and rewind the wasm stack: every
        // function a switch can happen under is instrumented, the base
        // loop that drives them is not; no import unwinds
        let Some(opt) = wasm_opt() else {
            return Err(Link::Missing(
                "generators, tasks and channels on wasm need Binaryen's wasm-opt: install binaryen (`brew install binaryen`)".to_string(),
                false,
            ));
        };
        let args: Vec<String> = [
            "--asyncify",
            "--pass-arg=asyncify-removelist@co_base",
            "--pass-arg=asyncify-imports@",
            "-O2",
            base,
            "-o",
            base,
        ]
        .map(String::from)
        .to_vec();
        run(&opt, &args).map_err(|e| Link::Other(format!("wasm-opt --asyncify failed: {}", e.trim())))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runtime's sources (the value model, the dataframe kernels,
    /// the platform layer, tasks, the executor, generators, std.gzip in memory, the shared header).
    fn runtime_src() -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("../../runtime/c/core.c"),
            include_str!("../../runtime/c/dataframe.c"),
            include_str!("../../runtime/c/platform.c"),
            include_str!("../../runtime/c/pool.c"),
            include_str!("../../runtime/c/executor.c"),
            include_str!("../../runtime/c/generator.c"),
            include_str!("../../runtime/c/gz_deflate.c"),
            include_str!("../../runtime/c/gz_inflate.c"),
            include_str!("../../runtime/c/internal.h"),
            include_str!("../../runtime/c/math.c"),
            include_str!("../../runtime/c/erfinv.c")
        )
    }

    #[test]
    fn prototypes_are_read_from_the_runtime() {
        let p = runtime_prototypes(&runtime_src());
        assert_eq!(p["pat_box_int"], Sig::new(Ty::Ptr, vec![Ty::I64]));
        assert_eq!(p["pat_index_get"].ret, Ty::Ptr);
        assert_eq!(p["pat_register_method"].params, vec![Ty::Ptr, Ty::Ptr, Ty::Ptr]);
        assert!(p.len() > 150, "{} prototypes", p.len());
    }

    #[test]
    fn the_backend_declares_the_runtime_as_runtime_c_defines_it() {
        let lowered = crate::codegen::lower_to_mir("def main():\n    print(1)\n").unwrap();
        let ir = crate::codegen::llvmir::compile_module_ll(&lowered.mir).unwrap();
        let protos = runtime_prototypes(&runtime_src());
        shim_calls(&ir, &protos, &HashSet::new(), true).unwrap();
        // every declared runtime function has a prototype
        let missing: Vec<String> = ir
            .lines()
            .filter_map(parse_declare)
            .map(|(n, _)| n)
            .filter(|n| n.starts_with("pat_") && !protos.contains_key(n))
            .collect();
        assert!(missing.is_empty(), "no prototype in runtime/c: {:?}", missing);
    }

    #[test]
    fn handles_cross_through_a_shim() {
        let mut protos = HashMap::new();
        protos.insert("pat_list_get".to_string(), Sig::new(Ty::Ptr, vec![Ty::Ptr, Ty::I64]));
        let ir = "declare i64 @pat_list_get(i64, i64)\n\ndefine i64 @f(i64 %l) {\n  %v = call i64 @pat_list_get(i64 %l, i64 0)\n  ret i64 %v\n}\n";
        let out = shim_runtime_calls(ir, &protos, &HashSet::new()).unwrap();
        assert!(out.contains("declare i8* @pat_list_get(i8*, i64)"), "{}", out);
        assert!(out.contains("call i64 @pat_list_get.w(i64 %l, i64 0)"), "{}", out);
        assert!(out.contains("inttoptr i64 %a0 to i8*"), "{}", out);
        assert!(out.contains("ptrtoint i8* %r to i64"), "{}", out);
    }

    /// A declaration's function attributes are read past its parameter
    /// list, whatever they are; a called runtime function without a
    /// prototype read from runtime/c is an error naming it, not a call
    /// at the IR's signature.
    #[test]
    fn declarations_are_read_structurally() {
        assert_eq!(declare_without_attrs("declare i64 @pat_f(i64, i8*) memory(none) nounwind willreturn"), "declare i64 @pat_f(i64, i8*)");
        assert_eq!(declare_without_attrs("declare i64 @pat_g(i64) memory(argmem: read) #3"), "declare i64 @pat_g(i64)");
        assert_eq!(parse_declare("declare i64 @pat_g(i64) memory(read)"), Some(("pat_g".to_string(), Sig::new(Ty::I64, vec![Ty::I64]))));
        let mut protos = HashMap::new();
        protos.insert("pat_list_get".to_string(), Sig::new(Ty::Ptr, vec![Ty::Ptr, Ty::I64]));
        let ir = "declare i64 @pat_list_get(i64, i64) memory(read)\n\ndefine i64 @f(i64 %l) {\n  %v = call i64 @pat_list_get(i64 %l, i64 0)\n  ret i64 %v\n}\n";
        let out = shim_runtime_calls(ir, &protos, &HashSet::new()).unwrap();
        assert!(out.contains("declare i8* @pat_list_get(i8*, i64)\n"), "{}", out);
        let ir = "declare i64 @pat_nowhere(i64)\n\ndefine i64 @f(i64 %l) {\n  %v = call i64 @pat_nowhere(i64 %l)\n  ret i64 %v\n}\n";
        let (_, unread) = scan_prototypes("Mystery pat_nowhere(int64_t x) {\nint64_t pat_two(int64_t a,\n                 int64_t b) {\n");
        assert!(unread.contains("pat_nowhere") && !unread.contains("pat_two"), "{:?}", unread);
        assert_eq!(runtime_prototypes("int64_t pat_two(int64_t a,\n                 int64_t b) {\n")["pat_two"], Sig::new(Ty::I64, vec![Ty::I64, Ty::I64]));
        let e = shim_runtime_calls(ir, &protos, &unread).unwrap_err();
        assert!(e.contains("pat_nowhere"), "{}", e);
        // a function the runtime does not have stays an import
        assert!(shim_runtime_calls(ir, &protos, &HashSet::new()).is_ok());
        // declared and not called: nothing to shim
        assert!(shim_runtime_calls("declare i64 @pat_nowhere(i64)\n", &protos, &unread).is_ok());
    }

    /// A C result narrower than the IR's widens by its C type's sign: a
    /// signed `int` (`ssize_t`, `int32_t`, `char`) sign-extends, an
    /// unsigned one (`size_t`, `uint32_t`, `unsigned int`, `bool`)
    /// zero-extends.
    #[test]
    fn narrow_results_widen_by_their_sign() {
        let p = runtime_prototypes("int pat_s(void);\nssize_t pat_ss(void);\nint32_t pat_s32(void);\nchar pat_c(void);\nuint32_t pat_u(void);\nsize_t pat_z(void);\nunsigned int pat_ui(void);\nbool pat_b(void);\n");
        for n in ["pat_s", "pat_ss", "pat_s32", "pat_c"] {
            assert!(p[n].ret_signed, "{}", n);
        }
        for n in ["pat_u", "pat_z", "pat_ui", "pat_b"] {
            assert!(!p[n].ret_signed, "{}", n);
        }
        let ir = "declare i64 @pat_s(i64)\n\ndefine i64 @f() {\n  %v = call i64 @pat_s(i64 0)\n  ret i64 %v\n}\n";
        let mut protos = HashMap::new();
        protos.insert("pat_s".to_string(), Sig { ret: Ty::I32, params: vec![Ty::I32], ret_signed: true });
        let out = shim_runtime_calls(ir, &protos, &HashSet::new()).unwrap();
        assert!(out.contains("sext i32 %r to i64"), "{}", out);
        protos.insert("pat_s".to_string(), Sig { ret: Ty::I32, params: vec![Ty::I32], ret_signed: false });
        let out = shim_runtime_calls(ir, &protos, &HashSet::new()).unwrap();
        assert!(out.contains("zext i32 %r to i64"), "{}", out);
        assert!(library_libc_sig("read", Ty::I32, &[]).ret_signed && library_libc_sig("memcmp", Ty::I32, &[]).ret_signed);
        assert!(!library_libc_sig("crc32", Ty::I32, &[]).ret_signed && !library_libc_sig("strlen", Ty::I32, &[]).ret_signed);
    }
}
