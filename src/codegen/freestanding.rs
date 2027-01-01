//! The targets without an operating system (`patc --target aarch64-none`,
//! `x86_64-none`): the LLVM backend's IR and the runtime's core
//! (runtime/c/core.c, math.c, CORE-MATH, freestanding/support.c) compiled
//! by clang for the bare processor, with no header, library or linker of
//! any system. The output is a static library (`-o x.a`: everything but
//! the functions runtime/c/freestanding/program.txt lists, which the
//! program's boot code gives) or the program's object alone (`-o x.o`).
//!
//! What needs an operating system (files, tasks, clocks...) is in
//! platform.c, which this target leaves out: a program that reaches one of
//! its functions is refused before it is compiled, each use named with its
//! place in the source.
//!
//! `aarch64-edios` is for the programs of a small operating system: the
//! same, and the sections of std that system has (`Freestanding::sections`,
//! runtime/c/freestanding/sections.txt).

use super::{export_symbol, extern_symbol, library_index_of_file, platform, std_key, BuildOptions, RUNTIME_LIBRARY};
use crate::lexer::{is_internal_file, Span};
use crate::lir;
use cranelift_object::object::{self, Object, ObjectSymbol};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A target without an operating system, or with one that pat knows by its
/// sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Freestanding {
    /// as `--target` names it
    pub name: &'static str,
    /// clang's triple
    pub triple: &'static str,
    /// the C flags of this processor
    flags: &'static [&'static str],
    /// the LLVM attributes of every function of the program that clang
    /// does not write for its own (`-mno-red-zone` is not read for LLVM IR)
    attrs: &'static str,
    /// the directory of `pat build`'s outputs under target/
    pub dir: &'static str,
    /// what its system gives besides program.txt's functions: sections of
    /// runtime/c/freestanding/sections.txt, each with its C source
    /// `freestanding/<name>.c`; none without an operating system
    pub sections: &'static [&'static str],
    /// the build is of the system's own side (platform.rs), which has no
    /// section
    pub platform: bool,
}

const AARCH64_FLAGS: &[&str] = &[
    // before the MMU is on all memory is of the device kind,
    // where an access that is not aligned faults
    "-mstrict-align",
    // under strict alignment a vector of elements not known to be
    // aligned to it is put together byte by byte on the stack:
    // the plain loop is smaller and faster
    "-fno-vectorize",
    "-fno-slp-vectorize",
    // atomics are instructions, not calls of compiler-rt
    "-mno-outline-atomics",
];

/// The targets, by their names.
pub const FREESTANDING: [Freestanding; 3] = [
    Freestanding {
        name: "aarch64-none",
        triple: "aarch64-none-elf",
        flags: AARCH64_FLAGS,
        attrs: "nounwind",
        dir: "aarch64-none-elf",
        sections: &[],
        platform: false,
    },
    Freestanding {
        name: "x86_64-none",
        triple: "x86_64-none-elf",
        // an interrupt taken on the same stack writes below the stack
        // pointer, where the x86-64 ABI lets a function keep values
        flags: &["-mno-red-zone"],
        attrs: "nounwind noredzone",
        dir: "x86_64-none-elf",
        sections: &[],
        platform: false,
    },
    // the programs of edios, compiled as its kernel is
    Freestanding {
        name: "aarch64-edios",
        triple: "aarch64-none-elf",
        flags: AARCH64_FLAGS,
        attrs: "nounwind",
        dir: "aarch64-edios",
        sections: &["args", "stdin", "files", "clock", "date", "random", "stacks", "process", "pipes", "tasks", "net"],
        platform: false,
    },
];

impl Freestanding {
    /// What std.net's TLS stands on here; None without connections.
    pub(crate) fn tls_client(&self) -> Option<&'static TlsClient> {
        self.sections.contains(&"net").then_some(&TLS13)
    }

    /// Why the target has no `what`.
    fn lacks(&self, what: &str) -> String {
        if self.platform {
            return format!("a platform module of {} does not have {}: it works before the program starts, on numbers, pointers and constant tables", self.name, what);
        }
        let why = if self.sections.is_empty() { ": it has no operating system" } else { "" };
        format!("the {} target does not support {}{}", self.name, what, why)
    }
}

/// The C flags of every target without an operating system.
const FLAGS: &[&str] = &[
    // no C library: its names mean nothing to the compiler, which else
    // writes a call of memcpy for the loop that defines memcpy
    "-ffreestanding",
    "-fno-builtin",
    // the compiler's own headers (stdint.h) and runtime/c/freestanding's
    "-nostdlibinc",
    // one core runs everything: a thread-local is a plain variable
    "-DPAT_FREESTANDING",
    // a function and a variable a section: the kernel's link with
    // --gc-sections keeps those it reaches
    "-ffunction-sections",
    "-fdata-sections",
    // no guard value and no __stack_chk_fail to call
    "-fno-stack-protector",
    // addresses are the link's: no global offset table to fill at the
    // start
    "-fno-pic",
    // a panic ends the program, nothing unwinds: no .eh_frame
    "-fno-unwind-tables",
    "-fno-asynchronous-unwind-tables",
    // sqrt is its instruction alone, without a call to set errno
    "-fno-math-errno",
    // the driver's hints about flags one of the two languages (C, LLVM
    // IR) does not use
    "-Wno-unused-command-line-argument",
];

/// The functions the program's boot code gives.
const PROGRAM_SYMBOLS: &str = include_str!("../../runtime/c/freestanding/program.txt");

/// The C signatures of the functions the runtime or the compiled program
/// calls by name and a kernel may define, program.txt's and support.c's: an
/// `export def` of one takes its place. The result, then the parameters: p a
/// pointer, n a `size_t`, l an `int64_t`, i an `int`, d a `double`, f a
/// `float`, v nothing, V `_Noreturn void`.
const SIGNATURES: &[(&str, &str)] = &[
    ("malloc", "pn"),
    ("calloc", "pnn"),
    ("realloc", "ppn"),
    ("free", "vp"),
    ("pat_console_write", "vlpl"),
    ("pat_exit_now", "Vl"),
    ("pat_panic_end", "Vp"),
    ("memcpy", "pppn"),
    ("memmove", "pppn"),
    ("memset", "ppin"),
    ("memcmp", "ippn"),
    ("bcmp", "ippn"),
    ("memchr", "ppin"),
    ("strlen", "np"),
    ("strcmp", "ipp"),
    ("strncmp", "ippn"),
    ("strchr", "ppi"),
    ("strcspn", "npp"),
    ("strpbrk", "ppp"),
    ("strstr", "ppp"),
    ("strdup", "pp"),
    ("strtoll", "lppi"),
    ("strtod", "dpp"),
    ("fabs", "dd"),
    ("copysign", "ddd"),
    ("sqrt", "dd"),
    ("sqrtf", "ff"),
    ("trunc", "dd"),
    ("floor", "dd"),
    ("ceil", "dd"),
    ("nearbyint", "dd"),
    ("rint", "dd"),
    ("round", "dd"),
    ("roundeven", "dd"),
    ("truncf", "ff"),
    ("floorf", "ff"),
    ("ceilf", "ff"),
    ("nearbyintf", "ff"),
    ("rintf", "ff"),
    ("roundf", "ff"),
    ("roundevenf", "ff"),
    ("fmax", "ddd"),
    ("fmin", "ddd"),
    ("fma", "dddd"),
    ("fmaf", "ffff"),
    ("nanf", "fp"),
    ("frexp", "ddp"),
    ("ldexp", "ddi"),
    ("fmod", "ddd"),
    ("pat_usable_size", "np"),
    ("pat_console_put", "vlpl"),
    ("pat_core_lock", "v"),
    ("pat_core_unlock", "v"),
    ("pat_ext_drop", "vp"),
    ("pat_ext_display", "vpp"),
    ("pat_ext_method", "pppp"),
    ("pat_ext_is_iterator", "ip"),
    ("pat_ext_next", "pp"),
    ("pat_ptr_debug_flag", "i"),
    ("pat_exit", "vl"),
    ("pat_ensure_init", "v"),
    ("pat_start", "l"),
];

/// Whether C calls an exported function of that name as `_Noreturn`.
pub(crate) fn noreturn(symbol: &str) -> bool {
    SIGNATURES.iter().any(|(n, s)| *n == symbol && s.starts_with('V'))
}

/// An exported function whose name the runtime or the compiler calls has
/// the C function's signature, or the error, at the function's place:
/// `runtime` tells the names of the runtime that no program defines.
fn check_exports(exports: &[(&crate::mir::MirFunc, Span)], runtime: &dyn Fn(&str) -> bool, target: &Freestanding) -> Result<(), String> {
    use crate::ast::{ffi_kind_of, FfiKind, ParamKind, TypeExpr};
    let mut errors = Vec::new();
    for (f, span) in exports {
        let name = export_symbol(&f.name);
        let what = match SIGNATURES.iter().find(|(n, _)| *n == name) {
            None if runtime(name) => format!("export `{}`: the runtime has a function of that name, which a program does not replace; give this one another", name),
            None => continue,
            Some((_, sig)) => {
                let fits = |c: char, t: &Option<TypeExpr>| match (c, ffi_kind_of(t)) {
                    ('p', Some(FfiKind::Ptr { owned: false })) | ('d', Some(FfiKind::Float)) | ('f', Some(FfiKind::Float32)) | ('v' | 'V', Some(FfiKind::None)) => true,
                    // `int` or `uint64`; `int32` or `uint32`
                    ('n' | 'l', Some(FfiKind::Int)) => true,
                    ('i', Some(FfiKind::IntN { bits: 32, .. })) => true,
                    _ => false,
                };
                let params: Vec<&Option<TypeExpr>> = f
                    .params
                    .iter()
                    .filter_map(|p| match &p.kind {
                        ParamKind::Normal { ty, .. } => Some(ty),
                        _ => None,
                    })
                    .collect();
                let mut c = sig.chars();
                let ret = c.next().unwrap();
                let c: Vec<char> = c.collect();
                if fits(ret, &f.ret) && params.len() == f.params.len() && params.len() == c.len() && c.iter().zip(&params).all(|(c, t)| fits(*c, t)) {
                    continue;
                }
                let word = |c: &char| match c {
                    'p' => "ptr[T]",
                    'n' => "int or uint64",
                    'l' => "int",
                    'i' => "int32",
                    'd' => "float",
                    'f' => "float32",
                    _ => "none",
                };
                format!("export `{}`: the runtime calls the C function of that name, whose signature is ({}) -> {}", name, c.iter().map(word).collect::<Vec<_>>().join(", "), word(&ret))
            }
        };
        errors.push(match crate::modules::file_name(span.file) {
            Some(file) => format!("{}:{}:{}: error: {}", file, span.line, span.col, what),
            None => format!("{}:{}: the {} target: {}", span.line, span.col, target.name, what),
        });
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

fn program_symbols() -> impl Iterator<Item = &'static str> {
    PROGRAM_SYMBOLS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Each function of sections.txt, with its section.
fn section_symbols() -> impl Iterator<Item = (&'static str, String)> {
    platform::functions().map(|g| (g.section, g.symbol()))
}

/// The target of that name (or triple).
pub fn freestanding_target(name: &str) -> Option<Freestanding> {
    FREESTANDING.into_iter().find(|t| name == t.name || name == t.triple)
}

/// The clang: `$PAT_CROSS_CC` as for the other targets, else the release
/// builds' compiler (every clang compiles for every processor, and no
/// linker is run).
fn compiler() -> Result<String, String> {
    match std::env::var("PAT_CROSS_CC") {
        Ok(c) if !c.is_empty() => Ok(c),
        _ => super::ir_cc(),
    }
}

/// The runtime's sources every target has.
fn sources() -> Vec<PathBuf> {
    let dir = super::pat_home().join("runtime/c");
    let mut v: Vec<PathBuf> = ["core.c", "math.c", "erfinv.c", "freestanding/support.c"].iter().map(|f| dir.join(f)).collect();
    v.extend(super::core_math_sources());
    v
}

/// The sources of the target's sections, and those they stand on or that
/// stand on them: streams.c and pages.c, which several share, `run_process`,
/// std.http, the generators, whose stacks are a section, and tasks.
fn section_sources(target: &Freestanding) -> Vec<PathBuf> {
    let dir = super::pat_home().join("runtime/c");
    let mut v: Vec<PathBuf> = target.sections.iter().map(|s| dir.join(format!("freestanding/{}.c", s))).collect();
    if !target.sections.is_empty() {
        v.push(dir.join("freestanding/streams.c"));
    }
    if target.sections.contains(&"files") || target.sections.contains(&"pipes") {
        v.push(dir.join("freestanding/pages.c"));
    }
    if target.sections.contains(&"pipes") && target.sections.contains(&"tasks") {
        v.push(dir.join("freestanding/communicate.c"));
    }
    if target.sections.contains(&"net") {
        v.push(dir.join("freestanding/http.c"));
    }
    if target.sections.contains(&"stacks") {
        v.extend(["generator.c", "context.c", "freestanding/setjmp.c"].map(|f| dir.join(f)));
    }
    if target.sections.contains(&"tasks") {
        v.extend(["pool.c", "executor.c", "green.c"].map(|f| dir.join(f)));
    }
    v
}

/// zlib's functions that the stdlib calls. The target has them as
/// `z_compress2`, `z_gzread`... (zlib's own Z_PREFIX): the plain names are the
/// program's.
const ZLIB: &[&str] = &["compress2", "compressBound", "crc32", "gzbuffer", "gzerror", "gzopen", "gzread"];

/// The library file of `gz_open`, and what it calls that gzfile.c has, as
/// `pat_gz_dup`, `pat_gz_fopen`, `pat_gz_write`...: the C library's functions,
/// platform.c's over them, and zlib's that leave an errno behind.
const GZ_FILE: &str = "runtime/std/gz.pat";
const GZ: &[&str] = &["dup", "gzclose", "gzdopen", "gzwrite", "lseek", "pat_errno", "pat_fclose", "pat_fopen", "pat_stream_number", "setvbuf"];

fn gz_name(name: &str) -> String {
    format!("pat_gz_{}", name.strip_prefix("pat_").or(name.strip_prefix("gz")).unwrap_or(name))
}

/// The sources that need zlib: its own (runtime/vendor/zlib), std.gzip in
/// memory, and its files.
fn zlib_sources() -> Vec<PathBuf> {
    let runtime = super::pat_home().join("runtime");
    let zlib = ["adler32.c", "compress.c", "crc32.c", "deflate.c", "gzclose.c", "gzlib.c", "gzread.c", "gzwrite.c", "inffast.c", "inflate.c", "inftrees.c", "trees.c", "zutil.c"];
    let ours = ["gz_deflate.c", "gz_inflate.c", "freestanding/gzfile.c"];
    zlib.iter().map(|f| runtime.join("vendor/zlib").join(f)).chain(ours.iter().map(|f| runtime.join("c").join(f))).collect()
}

/// The library file of `random_bytes`, and the C library's function it calls,
/// which the section `random` has as `pat_random_getentropy`: the plain name
/// is the program's.
const RANDOM_FILE: &str = "runtime/std/crypto.pat";
const RANDOM: &[&str] = &["getentropy"];

/// The C library's functions that std.net and std.http call. The section
/// `net` has them as `pat_net_close`, `pat_net_send`...: the plain names,
/// which a program may give functions of its own, are not the runtime's.
const NET: &[&str] = &["accept", "close", "getsockname", "recv", "send", "strerror"];

/// The library files that call them.
const NET_FILES: &[&str] = &["runtime/std/net.pat", "runtime/std/tls.pat", "runtime/std/http.pat"];

/// A TLS client written in pat, for std.net's (runtime/std/tls.pat) on a
/// target that mbedTLS is not for.
pub(crate) struct TlsClient {
    /// its file in runtime/std
    pub module: &'static str,
    /// the functions that tls.pat calls, each with the one that takes its
    /// place: C's (runtime/c/tls.c), and one of tls.pat's own
    pub functions: &'static [(&'static str, &'static str)],
}

const TLS13: TlsClient = TlsClient {
    module: "tls13",
    functions: &[
        ("__c_pat_tls_client", "__sealed_client"),
        ("__c_pat_tls_handshake", "__sealed_handshake"),
        ("__c_pat_tls_read", "__sealed_read"),
        ("__c_pat_tls_write", "__sealed_write"),
        ("__c_pat_tls_fd", "__sealed_fd"),
        ("__c_pat_tls_error", "__sealed_error"),
        ("__c_pat_tls_last_error", "__sealed_last_error"),
        ("__c_pat_tls_close", "__sealed_close"),
        ("__tls_settle", "__sealed_settle"),
    ],
};

/// What of std.net's TLS that client is not: a server.
const TLS_SERVER: &str = "tls_listen";

/// Each name of a function that `f` calls.
fn callees(f: &mut lir::Func, mut each: impl FnMut(&mut String)) {
    for i in f.blocks.iter_mut().flat_map(|b| &mut b.insts) {
        if let lir::Inst::Call(lir::Callee::Direct(n), _) = &mut i.inst {
            each(n);
        }
    }
    f.sites.iter_mut().for_each(|(n, _)| each(n));
}

/// The calls that the library's `files` make of the C functions `names`, by
/// the names `named` gives them: the plain ones are left to the program.
/// Whether there are such calls.
fn name_apart(m: &mut lir::Module, own_externs: &HashSet<&str>, files: &dyn Fn(&str) -> bool, names: &[&str], named: fn(&str) -> String) -> bool {
    let (mut taken, mut left) = (HashSet::new(), HashSet::new());
    for f in &mut m.funcs {
        let apart = library_index_of_file(f.place.file).is_some_and(|i| files(RUNTIME_LIBRARY[i].0));
        callees(f, |n| {
            let Some(at) = names.iter().position(|x| x == n) else { return };
            if apart {
                taken.insert(at);
                *n = named(names[at]);
            } else {
                left.insert(at);
            }
        });
    }
    for (at, name) in names.iter().enumerate() {
        let Some(i) = m.externs.iter().position(|(n, _)| n == name) else { continue };
        let sig = m.externs[i].1.clone();
        if !left.contains(&at) && !own_externs.contains(name) {
            m.externs.remove(i);
        }
        if taken.contains(&at) {
            m.declare(&named(name), sig);
        }
    }
    !taken.is_empty()
}

/// The objects of `sources` for the target: (the archive member's name, the
/// object), each compiled once per source and flags.
fn objects(sources: Vec<PathBuf>, cc: &str, flags: &[String], dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let headers = super::pat_home().join("runtime/c/freestanding");
    let mut args = flags.to_vec();
    args.extend(["-O2".to_string(), format!("-I{}", headers.display())]);
    // the headers are part of what an object depends on (cached_c_object
    // reads the quoted ones itself)
    let mut key = args.clone();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&headers).map_err(|e| format!("cannot read {}: {}", headers.display(), e))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "h")).collect();
    names.push(headers.join("sys/types.h"));
    names.sort();
    for h in names {
        key.push(std::fs::read_to_string(&h).map_err(|e| format!("cannot read {}: {}", h.display(), e))?);
    }
    let mut out = Vec::new();
    for src in sources {
        let name = format!("{}.o", src.file_stem().unwrap_or_default().to_string_lossy());
        let obj = dir.join(&name);
        super::cached_c_object(&src, &[cc.to_string()], &key, &obj, |to| {
            let mut a = args.clone();
            a.extend(["-c".to_string(), src.display().to_string(), "-o".to_string(), to.display().to_string()]);
            run(cc, &a)
        })?;
        out.push((name, std::fs::read(&obj).map_err(|e| format!("cannot read {}: {}", obj.display(), e))?));
    }
    Ok(out)
}

fn run(cc: &str, args: &[String]) -> Result<(), String> {
    let o = Command::new(cc).args(args).output().map_err(|e| format!("cannot run {}: {}", cc, e))?;
    if o.status.success() {
        return Ok(());
    }
    Err(format!("{} failed: {}", cc, String::from_utf8_lossy(&o.stderr).trim()))
}

/// The global symbols an object defines, and those it leaves undefined.
fn symbols(name: &str, bytes: &[u8]) -> Result<(Vec<String>, Vec<String>), String> {
    let file = object::File::parse(bytes).map_err(|e| format!("cannot read {}: {}", name, e))?;
    let (mut defined, mut undefined) = (Vec::new(), Vec::new());
    for s in file.symbols() {
        let Ok(n) = s.name() else { continue };
        if n.is_empty() {
            continue;
        }
        if s.is_undefined() {
            undefined.push(n.to_string());
        } else if s.is_global() {
            defined.push(n.to_string());
        }
    }
    Ok((defined, undefined))
}

/// Compile a program's MIR for the target into `out`.
pub(super) fn build(mir: &crate::mir::MirModule, out: &Path, target: &Freestanding, opts: &BuildOptions) -> Result<(), String> {
    let target = &if opts.platform { Freestanding { sections: &[], platform: true, ..*target } } else { *target };
    let archive = match out.extension().and_then(|e| e.to_str()) {
        Some("a") if target.platform => return Err(format!("a platform module is an object the system's programs are linked with: `-o {}`", out.with_extension("o").display())),
        Some("a") => true,
        Some("o") => false,
        _ => return Err(format!("the {} target writes a static library (`-o {}.a`) or the program's object alone (`-o {}.o`): patc runs no linker for it", target.name, out.display(), out.display())),
    };
    if opts.lib || opts.pymodule || opts.web || !opts.link.is_empty() || !opts.link_args.is_empty() {
        return Err(format!("the {} target compiles a program and links nothing: --lib, --pymodule, --web, --link and a package's native library do not apply", target.name));
    }
    let cc = compiler()?;
    let dir = crate::private_temp_dir("pat_freestanding").ok_or("cannot make a temporary directory")?;
    let r = build_in(mir, out, target, archive, &cc, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn build_in(mir: &crate::mir::MirModule, out: &Path, target: &Freestanding, archive: bool, cc: &str, dir: &Path) -> Result<(), String> {
    use crate::mir::MirStmtKind;
    let mut flags = vec![format!("--target={}", target.triple)];
    flags.extend(FLAGS.iter().chain(target.flags).map(|f| f.to_string()));
    flags.extend(super::extra_cflags());
    let mut members = objects(sources(), cc, &flags, dir)?;
    let sections = objects(section_sources(target), cc, &flags, dir)?;

    // the functions there are: the runtime's, the boot code's, those the
    // program declares `extern` (it is linked with them)
    let mut there: HashSet<String> = program_symbols().map(String::from).collect();
    there.extend(section_symbols().filter(|(s, _)| target.sections.contains(s)).map(|(_, f)| f));
    let mut index = Vec::new();
    for (name, bytes) in &members {
        let (defined, _) = symbols(name, bytes)?;
        there.extend(defined.iter().cloned());
        index.push(defined);
    }
    let mut unused = Vec::new();
    for (name, bytes) in sections {
        let (defined, undefined) = symbols(&name, &bytes)?;
        there.extend(defined.iter().cloned());
        unused.push((name, bytes, defined, undefined));
    }
    let mut exports: Vec<(&crate::mir::MirFunc, Span)> = Vec::new();
    // the runtime's own names
    let mut runtime_defines = there.clone();
    if target.platform {
        // its functions run before the runtime has its tables
        there.retain(|f| lir::effects::works_early(f) || program_symbols().any(|p| p == f));
    }
    for s in &mir.stmts {
        match &s.kind {
            MirStmtKind::Extern { fns, .. } => there.extend(fns.iter().filter(|f| !f.name.starts_with("__c_")).map(|f| extern_symbol(&f.name).to_string())),
            MirStmtKind::FuncDef(f) if f.is_export => exports.push((f, s.span)),
            _ => {}
        }
    }

    let own_externs: HashSet<&str> = mir
        .stmts
        .iter()
        .filter_map(|s| match &s.kind {
            MirStmtKind::Extern { fns, .. } => Some(fns),
            _ => None,
        })
        .flatten()
        .filter(|f| !f.name.starts_with("__c_"))
        .map(|f| extern_symbol(&f.name))
        .collect();
    let symbols_of: Vec<String> = exports.iter().map(|(f, _)| super::own_symbol(&f.name)).collect();

    lir::record_sites(true);
    let lowered = super::llvmir::lower_module_ll(mir);
    lir::record_sites(false);
    let mut lm = lowered?;
    if target.sections.contains(&"net") {
        name_apart(&mut lm, &own_externs, &|file| NET_FILES.contains(&file), NET, |n| format!("pat_net_{}", n));
    }
    if target.sections.contains(&"random") {
        name_apart(&mut lm, &own_externs, &|file| file == RANDOM_FILE, RANDOM, |n| format!("pat_random_{}", n));
    }
    // zlib, for a program that the stdlib takes there
    if target.sections.contains(&"files") {
        let zlib = name_apart(&mut lm, &own_externs, &|_| true, ZLIB, |n| format!("z_{}", n));
        name_apart(&mut lm, &own_externs, &|file| file == GZ_FILE, GZ, gz_name);
        if zlib || lm.externs.iter().any(|(f, _)| f.starts_with("pat_gz_")) {
            let mut flags = flags.clone();
            flags.extend(["-DZ_PREFIX".to_string(), format!("-I{}", super::pat_home().join("runtime/vendor/zlib").display())]);
            for (name, bytes) in objects(zlib_sources(), cc, &flags, dir)? {
                let (defined, undefined) = symbols(&name, &bytes)?;
                there.extend(defined.iter().cloned());
                runtime_defines.extend(defined.iter().cloned());
                unused.push((name, bytes, defined, undefined));
            }
        }
    }
    let entries = ["pat_main", "pat_init", "pat_top"];
    if target.platform {
        super::static_top(mir)?;
    }
    // a function of the runtime's: its C sources define it, or the
    // compiled program calls it
    let runtime = |n: &str| entries.contains(&n) || n == "pat_main_throws" || runtime_defines.contains(n) || (!own_externs.contains(n) && lm.externs.iter().any(|(e, _)| e == n));
    check_exports(&exports, &runtime, target)?;
    there.extend(exports.iter().map(|(f, _)| export_symbol(&f.name).to_string()));
    // the program that a platform module is linked with has its own
    let mut keep = if target.platform { Vec::new() } else { entries.to_vec() };
    keep.extend(symbols_of.iter().map(String::as_str));
    check(&lm, &keep, &there, target)?;
    lm.internalize(&keep);
    if target.platform {
        lm.internalize_data();
    }
    // every value of the program and the runtime is at a multiple of its
    // width (std.table's scanners, the exception, are refused)
    lm.natural = true;

    // "no-builtins": a loop that fills or copies stays a loop, where LLVM
    // else calls memset or memcpy, which may be the function it is in
    // (`-fno-builtin` is not read for LLVM IR)
    let attrs = format!("{} {} \"no-builtins\"", super::clang_fn_attrs_of(Command::new(cc).args(&flags)), target.attrs);
    // the object names its source: not the output's path, so that the same
    // program gives the same bytes
    let mut ir = format!("source_filename = \"prog\"\ntarget triple = \"{}\"\n{}", target.triple, lir::to_llvm::module_text_for(&lm, attrs.trim())?);
    // where there are tasks, `print` lets the others run while its text
    // waits for room (runtime/c/internal.h); a program that declares or
    // defines the console's function calls that one
    if target.sections.contains(&"tasks") && !own_externs.contains("pat_console_write") && !exports.iter().any(|(f, _)| export_symbol(&f.name) == "pat_console_write") {
        ir = ir.replace("@pat_console_write(", "@pat_console_put(");
    }
    let ll = PathBuf::from(format!("{}.ll", out.display()));
    std::fs::write(&ll, &ir).map_err(|e| format!("cannot write {}: {}", ll.display(), e))?;
    let prog = dir.join("prog.o");
    let mut a = flags.clone();
    a.extend(["-O3".to_string(), "-c".to_string(), ll.display().to_string(), "-o".to_string(), prog.display().to_string()]);
    run(cc, &a)?;
    let prog = std::fs::read(&prog).map_err(|e| format!("cannot read {}: {}", prog.display(), e))?;
    let (defined, undefined) = symbols("prog.o", &prog)?;
    // the check is over the program's functions; what the compiler calls
    // of its own is held to the same list
    if let Some(s) = undefined.iter().find(|s| !there.contains(*s)) {
        return Err(format!("the {} target's runtime does not define `{}`, which the compiled program calls", target.name, s));
    }
    let bytes = if archive {
        // the sections the program uses, those that these use among them
        let mut needed = undefined;
        while let Some(i) = unused.iter().position(|(_, _, d, _)| d.iter().any(|s| needed.contains(s))) {
            let (name, bytes, defines, needs) = unused.remove(i);
            needed.extend(needs);
            members.push((name, bytes));
            index.push(defines);
        }
        let mut all = vec![("prog.o".to_string(), prog)];
        all.extend(members);
        index.insert(0, defined);
        write_archive(&all, &index)
    } else {
        prog
    };
    std::fs::write(out, bytes).map_err(|e| format!("cannot write {}: {}", out.display(), e))
}

/// A static library in the format of System V and GNU `ar`, which every
/// ELF linker reads: the symbol index first (each global symbol and the
/// place of the member that defines it), then the objects.
fn write_archive(members: &[(String, Vec<u8>)], index: &[Vec<String>]) -> Vec<u8> {
    fn header(name: &str, size: usize) -> Vec<u8> {
        // no date, no owner: the same program gives the same bytes
        format!("{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", name, 0, 0, 0, 644, size).into_bytes()
    }
    let names: usize = index.iter().flatten().map(|s| s.len() + 1).sum();
    let count = index.iter().map(Vec::len).sum::<usize>();
    // a member starts at an even place
    let even = |n: usize| n + n % 2;
    let table = even(4 + 4 * count + names);
    let mut at = 8 + 60 + table;
    let mut places = Vec::new();
    let mut texts = Vec::new();
    for ((_, bytes), symbols) in members.iter().zip(index) {
        for s in symbols {
            places.extend((at as u32).to_be_bytes());
            texts.extend(s.bytes());
            texts.push(0);
        }
        at += 60 + even(bytes.len());
    }
    let mut out = b"!<arch>\n".to_vec();
    out.extend(header("/", table));
    out.extend((count as u32).to_be_bytes());
    out.extend(places);
    out.extend(texts);
    out.resize(8 + 60 + table, 0);
    for (name, bytes) in members {
        assert!(name.len() < 16, "an archive member's name of 15 characters at most: {}", name);
        out.extend(header(&format!("{}/", name), bytes.len()));
        out.extend(bytes);
        if bytes.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    out
}

/// The stdlib files whose values need the platform's part of the runtime
/// without calling it where they are made (sync: an Arc's release, a
/// guard's, where the target has no tasks; table: its readers' files), and
/// table's scanners, which read eight bytes wherever a field starts: an
/// access this target does not make (`lir::Module::natural`).
fn refused_modules(target: &Freestanding) -> &'static [&'static str] {
    if target.sections.contains(&"tasks") { &["runtime/std/table.pat"] } else { &["runtime/std/sync.pat", "runtime/std/table.pat"] }
}

/// The program reaches nothing the target does not have, or an error for
/// each use, at its place: a call in the program's own functions of a
/// function outside `there`, or of a library function that leads to one.
fn check(m: &lir::Module, roots: &[&str], there: &HashSet<String>, target: &Freestanding) -> Result<(), String> {
    let funcs: HashMap<&str, &lir::Func> = m.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let ours = |name: &str| funcs.get(name).is_some_and(|f| f.place.line > 0 && !is_internal_file(f.place.file));
    let library = |f: &lir::Func| library_index_of_file(f.place.file).map(|i| RUNTIME_LIBRARY[i].0);
    // what a function that is not the program's leads to that is not there
    fn lacks<'a>(name: &'a str, funcs: &HashMap<&'a str, &'a lir::Func>, bad: &dyn Fn(&str) -> bool, ours: &dyn Fn(&str) -> bool, seen: &mut HashSet<&'a str>) -> Option<&'a str> {
        if bad(name) {
            return Some(name);
        }
        if !seen.insert(name) {
            return None;
        }
        funcs.get(name)?.sites.iter().filter(|(c, _)| !ours(c)).find_map(|(c, _)| lacks(c, funcs, bad, ours, seen))
    }
    let bad = |name: &str| match funcs.get(name) {
        Some(f) => library(f).is_some_and(|p| refused_modules(target).contains(&p) || (p == "runtime/std/tls.pat" && name.trim_end_matches("$pat") == TLS_SERVER)),
        None => !there.contains(name),
    };
    // every function reached from the entry points
    let mut reached: Vec<&str> = roots.iter().filter_map(|r| funcs.get_key_value(r).map(|(k, _)| *k)).collect();
    let mut seen: HashSet<&str> = reached.iter().copied().collect();
    // each use, and whether the program calls it by name there
    let mut uses: Vec<(Span, bool, String)> = Vec::new();
    let mut unplaced: Vec<String> = Vec::new();
    let mut i = 0;
    while i < reached.len() {
        let f = funcs[reached[i]];
        i += 1;
        for (callee, span) in &f.sites {
            if funcs.contains_key(callee.as_str()) && seen.insert(callee) {
                reached.push(callee);
            }
            let placed = span.line > 0 && !is_internal_file(span.file);
            if placed {
                // a function of the program's says it at its own calls
                if ours(callee) {
                    continue;
                }
                if let Some(symbol) = lacks(callee, &funcs, &bad, &ours, &mut HashSet::new()) {
                    let module = funcs.get(callee.as_str()).and_then(|f| library_index_of_file(f.place.file)).map(module_name);
                    // the name written there, when it is this function's
                    // or a class's, whose constructor has another name
                    let called = called_text(*span).filter(|t| {
                        let name = t.rsplit('.').next().unwrap_or(t);
                        name.starts_with(char::is_uppercase) || callee.to_lowercase().contains(&name.to_lowercase())
                    });
                    let named = called.is_some();
                    let what = match callee.trim_end_matches("$pat") {
                        // the system has it, called another way
                        "start_process" | "__start_process_shared" if target.sections.contains(&"process") => "std.process (`start_process` with `cwd`, `env` or `pass_fds`)".to_string(),
                        "run_process" if target.sections.contains(&"process") => "std.process (`run_process` with `cwd`, `env`, `pass_fds` or `timeout`)".to_string(),
                        _ => feature(symbol, module, called, target),
                    };
                    uses.push((*span, named, what));
                }
            } else if bad(callee) {
                unplaced.push(feature(callee, library(f).and_then(|_| library_index_of_file(f.place.file)).map(module_name), None, target));
            }
        }
    }
    let says = |what: &str| target.lacks(what);
    if uses.is_empty() {
        unplaced.dedup();
        return if unplaced.is_empty() { Ok(()) } else { Err(says(&unplaced.join(", "))) };
    }
    uses.sort_by(|a, b| (a.0.file, a.0.line, !a.1, a.0.col, &a.2).cmp(&(b.0.file, b.0.line, !b.1, b.0.col, &b.2)));
    // one error a line of the source: what a statement makes of the value
    // (its drop, its next item, the end of a `with`) leads to the same
    // function: the call written there says it
    uses.dedup_by(|b, a| (a.0.file, a.0.line) == (b.0.file, b.0.line));
    let lines: Vec<String> = uses
        .iter()
        .map(|(s, _, what)| {
            let place = format!("{}:{}", s.line, s.col);
            match crate::modules::file_name(s.file) {
                Some(f) => format!("{}:{}: error: {}", f, place, says(what)),
                None => format!("{}: {}", place, says(what)),
            }
        })
        .collect();
    Err(lines.join("\n"))
}

/// The std module of a runtime library file, None for the prelude's.
fn module_name(i: usize) -> Option<String> {
    let path = RUNTIME_LIBRARY[i].0;
    let stem = std_key(i);
    match super::FILE_MODULES.iter().find(|(f, _)| stem == format!("std.{}", f)) {
        Some((_, modules)) => modules.first().map(|m| format!("std.{}", m)),
        None if path.starts_with("runtime/std/") => Some(stem),
        None => None,
    }
}

/// The function's name as the program writes it at a call's place
/// (`read_file`, `rx.find`), None where the source is something else.
fn called_text(span: Span) -> Option<String> {
    let text = std::fs::read_to_string(crate::modules::file_name(span.file)?).ok()?;
    let rest: String = text.lines().nth(span.line - 1)?.chars().skip(span.col - 1).collect();
    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.').collect();
    (rest[name.len()..].starts_with(['(', '[']) && !name.is_empty()).then_some(name)
}

/// What a program uses, from the function that is not there: a part of
/// the language or of the runtime by the runtime function's name, else
/// the std module it came through and the name the program calls.
fn feature(symbol: &str, module: Option<Option<String>>, called: Option<String>, target: &Freestanding) -> String {
    let s = symbol.strip_prefix("pat_").unwrap_or(symbol);
    let starts = |ps: &[&str]| ps.iter().any(|p| s.starts_with(p));
    let of_language = if starts(&["gen_"]) {
        Some("generators (`yield`)")
    } else if starts(&["spawn", "task_", "future_new", "future_detach", "await", "block_on", "gather", "par_map", "sleep"]) {
        Some("tasks and async (`spawn`, `async def`, `await`, `sleep`, `par_map`)")
    } else if starts(&["perf_counter", "time_ns", "local_utc_offset"]) {
        Some("clocks (std.time)")
    } else if s == "argv" {
        Some("program arguments (`argv`)")
    } else if starts(&["py_"]) {
        Some("std.python")
    } else if ["load_npy", "save_npy", "map_npy"].contains(&s) {
        Some("std.array's .npy files")
    } else {
        None
    };
    if let Some(f) = of_language {
        return f.to_string();
    }
    match (module.flatten(), called) {
        (Some(m), Some(c)) => format!("{} (`{}`)", m, c),
        (Some(m), None) => m,
        (None, Some(c)) => format!("`{}`", c),
        (None, None) if symbol.trim_end_matches("$pat") == TLS_SERVER => format!("std.net (`{}`)", TLS_SERVER),
        (None, None) if target.platform => "the values the runtime makes (strings, lists, objects)".to_string(),
        (None, None) => format!("the runtime function `{}`", symbol),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SIGNATURES has every function a kernel may define: program.txt's,
    /// and support.c's weak ones with the types of their C definitions.
    #[test]
    fn the_signatures_are_support_cs() {
        // variadic, or of 128-bit integers: C's alone
        let not_pats = ["snprintf", "__lshrti3", "__ashlti3"];
        let letter = |t: &str| {
            let has = |w: &str| t.split_whitespace().any(|x| x == w);
            match () {
                _ if t.contains('*') => 'p',
                _ if has("size_t") => 'n',
                _ if has("int64_t") || has("long") => 'l',
                _ if has("int") => 'i',
                _ if has("double") => 'd',
                _ if has("float") => 'f',
                _ if has("void") => 'v',
                _ => panic!("the C type of `{}`", t),
            }
        };
        let mut seen: HashSet<String> = program_symbols().map(String::from).collect();
        for line in include_str!("../../runtime/c/freestanding/support.c").lines().filter_map(|l| l.strip_prefix("WEAK ")) {
            let (head, rest) = line.split_once('(').unwrap();
            let at = head.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap() + 1;
            let name = &head[at..];
            if not_pats.contains(&name) {
                continue;
            }
            let mut sig = String::from(letter(&head[..at]));
            let params = rest.split(')').next().unwrap();
            if params != "void" {
                sig.extend(params.split(',').map(letter));
            }
            assert_eq!(SIGNATURES.iter().find(|(n, _)| *n == name).map(|(_, s)| *s), Some(sig.as_str()), "{}", name);
            seen.insert(name.to_string());
        }
        let ours: HashSet<String> = SIGNATURES.iter().map(|(n, _)| n.to_string()).collect();
        assert_eq!(ours, seen);
    }

    /// Every section of a target has its functions and its source, and every
    /// section listed is a target's.
    #[test]
    fn the_sections_are_the_targets() {
        let listed: std::collections::BTreeSet<&str> = section_symbols().map(|(s, _)| s).collect();
        let had: std::collections::BTreeSet<&str> = FREESTANDING.iter().flat_map(|t| t.sections.iter().copied()).collect();
        assert_eq!(listed, had);
        for t in FREESTANDING {
            for src in section_sources(&t) {
                assert!(src.exists(), "{}", src.display());
            }
        }
    }

    /// The index gives the place of each symbol's member, the members
    /// start at even places.
    #[test]
    fn the_archive_index_points_at_the_members() {
        let members = vec![("a.o".to_string(), vec![1u8, 2, 3]), ("b.o".to_string(), vec![4u8, 5])];
        let bytes = write_archive(&members, &[vec!["f".into(), "gg".into()], vec!["h".into()]]);
        assert_eq!(&bytes[..8], b"!<arch>\n");
        let table = &bytes[68..];
        let word = |i: usize| u32::from_be_bytes(table[4 * i..4 * i + 4].try_into().unwrap()) as usize;
        assert_eq!(word(0), 3);
        assert_eq!(&table[16..23], b"f\0gg\0h\0");
        assert_eq!(word(1), word(2));
        for (i, name, body) in [(1, "a.o/", &members[0].1), (3, "b.o/", &members[1].1)] {
            let at = word(i);
            assert_eq!(at % 2, 0);
            assert!(bytes[at..].starts_with(name.as_bytes()));
            assert_eq!(&bytes[at + 58..at + 60], b"`\n");
            assert!(bytes[at + 60..].starts_with(body));
        }
    }
}
