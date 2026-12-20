//! `pat audit` (spec/tooling.md, "Auditing dependencies"): what the
//! project and each package it depends on can do — the capabilities
//! their code uses, read from the checked program, and what runs at
//! build time. Offline: the lock and the cache are read as they are,
//! nothing is fetched, built or run.
//!
//! The program analysed is the project's entry with every module of the
//! project and of every dependency (those the entry does not import
//! too), linked and
//! checked as `pat check` does, the runtime library appended. Each
//! function, method and module top level is a node; a use is a call (or
//! a reference) the linker resolved: to a std function (its capability
//! from STD_FNS), a method of a std class (STD_METHODS, the receiver's
//! type from the checker), an internal of the runtime library (its
//! capabilities followed down to the C functions it declares, C_FNS),
//! or a function of the program (followed: a call into another package
//! is an indirect use, with its path).

use crate::check::{ExprTypes, Type};
use crate::hir::{HirExpr, HirExprKind, HirModule, HirPattern, HirStmt, HirStmtKind};
use crate::lexer::Span;
use crate::project::{self, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A capability: something the code can do outside the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cap {
    Process,
    Net,
    FsRead,
    FsWrite,
    EnvRead,
    EnvWrite,
    Pty,
    Gpu,
    Ffi,
    Unsafe,
    Native,
}

impl Cap {
    pub const ALL: &'static [Cap] = &[Cap::Process, Cap::Net, Cap::FsRead, Cap::FsWrite, Cap::EnvRead, Cap::EnvWrite, Cap::Pty, Cap::Gpu, Cap::Ffi, Cap::Unsafe, Cap::Native];

    pub fn name(self) -> &'static str {
        match self {
            Cap::Process => "process",
            Cap::Net => "net",
            Cap::FsRead => "fs-read",
            Cap::FsWrite => "fs-write",
            Cap::EnvRead => "env-read",
            Cap::EnvWrite => "env-write",
            Cap::Pty => "pty",
            Cap::Gpu => "gpu",
            Cap::Ffi => "ffi",
            Cap::Unsafe => "unsafe",
            Cap::Native => "native",
        }
    }

    pub fn parse(s: &str) -> Option<Cap> {
        Cap::ALL.iter().copied().find(|c| c.name() == s)
    }
}

use Cap::*;

/// The std functions that reach outside the process, by module (the
/// spec's table). Every other std name has no capability. `open` and
/// `gz_open` are fs-read or fs-write by their mode (`MODE_FNS`).
pub const STD_FNS: &[(&str, &str, &[Cap])] = &[
    ("process", "start_process", &[Process]),
    ("process", "run_process", &[Process]),
    ("process", "interrupt_process", &[Process]),
    ("process", "env_var", &[EnvRead]),
    ("process", "set_env", &[EnvWrite]),
    ("process", "unset_env", &[EnvWrite]),
    ("pty", "start_pty", &[Pty, Process]),
    ("net", "connect", &[Net]),
    ("net", "listen", &[Net]),
    ("net", "connect_unix", &[Net]),
    ("net", "listen_unix", &[Net]),
    ("net", "tls_connect", &[Net]),
    ("net", "tls_upgrade", &[Net]),
    ("net", "tls_listen", &[Net, FsRead]),
    ("http", "http_get", &[Net]),
    ("http", "http_request", &[Net]),
    ("fs", "open", &[FsRead]),
    ("fs", "read_file", &[FsRead]),
    ("fs", "read_bytes", &[FsRead]),
    ("fs", "read_head", &[FsRead]),
    ("fs", "exists", &[FsRead]),
    ("fs", "list_dir", &[FsRead]),
    ("fs", "is_dir", &[FsRead]),
    ("fs", "is_file", &[FsRead]),
    ("fs", "is_link", &[FsRead]),
    ("fs", "stat", &[FsRead]),
    ("fs", "lstat", &[FsRead]),
    ("fs", "file_size", &[FsRead]),
    ("fs", "mtime", &[FsRead]),
    ("fs", "realpath", &[FsRead]),
    ("fs", "readlink", &[FsRead]),
    ("fs", "glob", &[FsRead]),
    ("fs", "getcwd", &[FsRead]),
    ("fs", "file_mode", &[FsRead]),
    ("fs", "write_file", &[FsWrite]),
    ("fs", "write_bytes", &[FsWrite]),
    ("fs", "remove", &[FsWrite]),
    ("fs", "mkdir", &[FsWrite]),
    ("fs", "makedirs", &[FsWrite]),
    ("fs", "rename", &[FsWrite]),
    ("fs", "chmod", &[FsWrite]),
    ("fs", "remove_tree", &[FsWrite]),
    ("csv", "read_csv", &[FsRead]),
    ("csv", "csv_reader", &[FsRead]),
    ("csv", "write_csv", &[FsWrite]),
    ("gzip", "gz_open", &[FsRead]),
    ("bgzf", "bgzf_open", &[FsRead]),
    ("bgzf", "tabix_open", &[FsRead]),
    ("zip", "zip_open", &[FsRead]),
    ("array", "load_npy", &[FsRead]),
    ("array", "map_npy", &[FsRead]),
    ("array", "save_npy", &[FsWrite]),
    ("table", "line_reader", &[FsRead]),
    ("table", "byte_reader", &[FsRead]),
    ("table", "index_lines", &[FsRead]),
    ("dataframe", "read_df", &[FsRead]),
    ("dataframe", "read_table", &[FsRead]),
    ("dataframe", "write_df", &[FsWrite]),
    ("parquet", "read_parquet", &[FsRead]),
    ("parquet", "write_parquet", &[FsWrite]),
    ("gpu", "gpu", &[Gpu]),
    ("gpu", "gpu_buffer", &[Gpu]),
    ("gpu", "kernel", &[Gpu]),
    ("gpu", "dispatch", &[Gpu]),
    ("gpu", "gpu_sorter", &[Gpu]),
    ("python", "py_run", &[Ffi]),
    ("python", "py_eval", &[Ffi]),
    ("python", "py_eval_array", &[Ffi]),
    ("python", "py_set_array", &[Ffi]),
];

/// The std functions whose mode argument (the second) decides between
/// reading and writing: a literal holding `w`, `a`, `x` or `+` writes; a
/// mode that is not a literal counts as writing.
const MODE_FNS: &[&str] = &["open", "gz_open"];

/// The C functions whose second argument is a mode (`"rb"`, `"wb"`):
/// a call with a literal mode reads or writes by it.
const C_MODE_FNS: &[&str] = &["fopen", "gzopen"];

/// The methods of std classes that reach outside the process (`None`:
/// every method). A method of any other std class has no capability:
/// the function that made the object had it (`open` for a `File`).
pub const STD_METHODS: &[(&str, Option<&str>, &[Cap])] = &[
    ("Process", None, &[Process]),
    ("Pty", None, &[Pty]),
    ("Conn", None, &[Net]),
    ("Listener", None, &[Net]),
    ("TlsConn", None, &[Net]),
    ("TlsListener", None, &[Net]),
    ("Device", None, &[Gpu]),
    ("GpuBuffer", None, &[Gpu]),
    ("GpuBatch", None, &[Gpu]),
    ("AtomicBuffer", None, &[Gpu]),
    ("Kernel", None, &[Gpu]),
    ("GpuSorter", None, &[Gpu]),
    ("Figure", Some("savefig"), &[FsWrite]),
];

/// The C functions the runtime library declares that reach outside the
/// process: what a direct call of a library internal (`__fs_remove`,
/// `__c_pat_proc_spawn`) is followed down to. A `pat_gpu_` prefix is
/// the GPU's.
const C_FNS: &[(&str, &[Cap])] = &[
    ("pat_proc_spawn", &[Process]),
    ("pat_proc_spawn_fds", &[Process]),
    ("pat_proc_spawn_group", &[Process]),
    ("pat_proc_communicate", &[Process]),
    ("pat_proc_wait_for", &[Process]),
    ("pat_proc_kill", &[Process]),
    ("pat_proc_interrupt", &[Process]),
    ("pat_proc_wait", &[Process]),
    ("pat_proc_poll", &[Process]),
    ("kill", &[Process]),
    ("pat_pty_start", &[Pty, Process]),
    ("pat_pty_resize", &[Pty]),
    ("pat_pty_read", &[Pty]),
    ("pat_pty_write", &[Pty]),
    ("pat_pty_wait", &[Pty]),
    ("pat_pty_reap", &[Pty]),
    ("pat_sock_open", &[Net]),
    ("pat_sock_open_unix", &[Net]),
    ("pat_sock_prepare", &[Net]),
    ("pat_sock_wait", &[Net]),
    ("pat_sock_wait_for", &[Net]),
    ("pat_sock_connect_for", &[Net]),
    ("pat_sock_accept", &[Net]),
    ("pat_sock_addr", &[Net]),
    ("pat_tls_client", &[Net]),
    ("pat_tls_plain", &[Net]),
    ("pat_tls_server", &[Net]),
    ("pat_tls_server_config", &[Net, FsRead]),
    ("pat_tls_handshake", &[Net]),
    ("pat_tls_read", &[Net]),
    ("pat_tls_write", &[Net]),
    ("accept", &[Net]),
    ("recv", &[Net]),
    ("send", &[Net]),
    ("getsockname", &[Net]),
    ("getenv", &[EnvRead]),
    ("setenv", &[EnvWrite]),
    ("unsetenv", &[EnvWrite]),
    // by the mode at a call with a literal one (`C_MODE_FNS`), else both
    ("fopen", &[FsRead, FsWrite]),
    ("gzopen", &[FsRead, FsWrite]),
    ("remove", &[FsWrite]),
    ("rename", &[FsWrite]),
    ("pat_fs_chmod", &[FsWrite]),
    ("pat_fs_fopen", &[FsWrite]),
    ("pat_fs_remove", &[FsWrite]),
    ("pat_fs_rename", &[FsWrite]),
    ("pat_fs_mkdir", &[FsWrite]),
    ("pat_shim_parquet_write", &[FsWrite]),
    ("pat_open_read", &[FsRead]),
    ("pat_parquet_open", &[FsRead]),
    ("pat_fs_stat", &[FsRead]),
    ("pat_fs_lstat", &[FsRead]),
    ("pat_fs_list", &[FsRead]),
    ("pat_fs_realpath", &[FsRead]),
    ("pat_fs_resolve", &[FsRead]),
    ("pat_fs_readlink", &[FsRead]),
    ("pat_zip_open", &[FsRead]),
    ("pat_fs_getcwd", &[FsRead]),
    ("pat_fs_is_link", &[FsRead]),
    ("pat_fs_mode", &[FsRead]),
    ("access", &[FsRead]),
];

/// The checker's own internal builtins that reach outside the process
/// (no library definition to follow).
const BUILTIN_INTERNALS: &[(&str, &[Cap])] = &[("__py_eval_array", &[Ffi]), ("__load_npy", &[FsRead]), ("__map_npy", &[FsRead])];

/// std.sync's wrappers and guards, with their own methods (the
/// checker's, src/check/sigs.rs): any other method is the inner value's.
const SYNC_WRAPPERS: &[(&str, &[&str])] = &[
    ("Arc", &["clone"]),
    ("Rc", &["clone"]),
    ("Mutex", &["lock"]),
    ("RwLock", &["read", "write"]),
    ("MutexGuard", &["get", "set"]),
    ("RwLockWriteGuard", &["get", "set"]),
    ("RwLockReadGuard", &["get"]),
];

fn c_caps(symbol: &str) -> Vec<Cap> {
    if symbol.starts_with("pat_gpu_") {
        return vec![Gpu];
    }
    C_FNS.iter().find(|(n, _)| *n == symbol).map(|(_, c)| c.to_vec()).unwrap_or_default()
}

fn std_fn_caps(name: &str) -> Option<&'static [Cap]> {
    STD_FNS.iter().find(|(_, n, _)| *n == name).map(|(_, _, c)| *c)
}

fn std_method_caps(class: &str, method: &str) -> Vec<Cap> {
    STD_METHODS
        .iter()
        .filter(|(c, m, _)| *c == class && m.map_or(true, |m| m == method))
        .flat_map(|(_, _, caps)| caps.iter().copied())
        .collect()
}

/// A place in a package's source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    /// relative to the package's root
    pub file: String,
    pub line: usize,
    pub col: usize,
}

impl Site {
    fn text(&self) -> String {
        format!("{}:{}:{}", self.file, self.line, self.col)
    }
}

/// One call on the way to an indirect use.
#[derive(Debug, Clone)]
pub struct Step {
    pub package: String,
    /// the function the call is in
    pub function: String,
    pub site: Site,
    /// the function it calls
    pub calls: String,
}

/// A use of a capability: where, and what (`run_process`, `unsafe`,
/// `extern "C" fn geo_area`). An indirect use is in another package,
/// reached by the calls of `via` (the first in this package).
#[derive(Debug, Clone)]
pub struct Use {
    pub cap: Cap,
    pub what: String,
    pub package: String,
    pub site: Site,
    pub via: Vec<Step>,
}

#[derive(Debug, Clone)]
pub enum Source {
    Top,
    Path { replaces: Vec<String> },
    Git { url: String, version: String, commit: String, checkout: PathBuf, cache: CacheState },
    /// a path dependency inside a fetched package's repository
    PathIn { package: String },
}

#[derive(Debug, Clone)]
pub enum CacheState {
    Matches,
    Differs(Vec<String>),
    Unverified(String),
}

#[derive(Debug, Clone)]
pub struct NativeInfo {
    pub crate_dir: Option<String>,
    pub lib: String,
    pub c: Vec<String>,
    pub include: Vec<String>,
    pub cflags: Vec<String>,
    pub frameworks: Vec<String>,
    pub libs: Vec<String>,
    pub commands: Vec<String>,
    pub built: bool,
}

#[derive(Debug, Clone)]
pub struct PackageReport {
    pub name: String,
    pub top: bool,
    /// the package's root (its manifest's directory, or the bare
    /// directory of modules)
    pub root: PathBuf,
    /// the directory its modules import from
    pub dir: PathBuf,
    pub source: Source,
    pub native: Option<NativeInfo>,
    pub build_cflags: Vec<String>,
    pub build_link: Vec<String>,
    pub uses: Vec<Use>,
    pub modules: usize,
    /// modules of the package left out: they do not load or check
    pub skipped: Vec<(String, String)>,
}

impl PackageReport {
    /// The capabilities it uses, directly or not ([native] included).
    pub fn caps(&self) -> BTreeSet<Cap> {
        let mut out: BTreeSet<Cap> = self.uses.iter().map(|u| u.cap).collect();
        if self.native.is_some() {
            out.insert(Native);
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct Report {
    pub packages: Vec<PackageReport>,
    pub warnings: Vec<String>,
}

// ------------------------------------------------------------ the program

/// The `.pat` files of a dependency's import root: recursively, hidden
/// directories, `target/` and a directory with a manifest of its own
/// left out; only paths that import (identifier components).
fn package_files(dir: &Path) -> Vec<PathBuf> {
    fn ident(s: &str) -> bool {
        let mut cs = s.chars();
        matches!(cs.next(), Some(c) if c.is_alphabetic() || c == '_') && cs.all(|c| c.is_alphanumeric() || c == '_')
    }
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if p.is_dir() {
                if name.starts_with('.') || name == "target" || !ident(&name) || p.join(project::MANIFEST).exists() {
                    continue;
                }
                walk(&p, out);
            } else if let Some(stem) = name.strip_suffix(".pat") {
                if ident(stem) {
                    out.push(p);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out
}

/// The program audited, its modules' packages, the modules left out.
struct Loaded {
    program: crate::modules::Program,
    full: HirModule,
    types: Option<ExprTypes>,
    skipped: Vec<(PathBuf, String)>,
}

fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Load, link and check the entry with every module of the project and
/// of its dependencies; a module that does not load or check is left
/// out (and said); a program that does not check otherwise is analysed without
/// the receivers' types (a warning).
fn load(project: &Project, roots: &[(String, PathBuf)], missing: &[(String, String)], warnings: &mut Vec<String>) -> Result<Loaded, String> {
    let entry = project.root.join(&project.entry);
    let mut extras: Vec<(PathBuf, Option<String>, PathBuf)> = Vec::new();
    // the project's own modules: those under its entry's directory that
    // are in no dependency's
    let entry_dir = entry.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| project.root.clone());
    let dep_dirs: Vec<PathBuf> = roots.iter().map(|(_, d)| canon(d)).collect();
    for f in package_files(&entry_dir) {
        let c = canon(&f);
        if !dep_dirs.iter().any(|d| c.starts_with(d)) {
            extras.push((f, None, entry_dir.clone()));
        }
    }
    for (name, dir) in roots {
        for f in package_files(dir) {
            extras.push((f, Some(name.clone()), dir.clone()));
        }
    }
    let mut skipped: Vec<(PathBuf, String)> = Vec::new();
    let mut entry_only = false;
    loop {
        let drop_extra = |extras: &mut Vec<(PathBuf, Option<String>, PathBuf)>, skipped: &mut Vec<(PathBuf, String)>, path: &Path, why: String| -> bool {
            let c = canon(path);
            match extras.iter().position(|(p, _, _)| canon(p) == c) {
                Some(i) => {
                    let (p, _, _) = extras.remove(i);
                    skipped.push((p, why));
                    true
                }
                None => false,
            }
        };
        let program = match crate::modules::load_program_with_extras(&entry, &|_| None, roots, missing.to_vec(), &extras) {
            Ok(p) => p,
            Err(e) => {
                if drop_extra(&mut extras, &mut skipped, &e.path, e.to_string()) {
                    continue;
                }
                if !entry_only && !extras.is_empty() {
                    warnings.push(format!("the dependencies' modules not imported by the entry are left out: {}", e));
                    extras.clear();
                    entry_only = true;
                    continue;
                }
                return Err(e.to_string());
            }
        };
        let hir = match crate::modules::link(&program) {
            Ok(h) => h,
            Err(e) => {
                if drop_extra(&mut extras, &mut skipped, &e.path, e.to_string()) {
                    continue;
                }
                if !entry_only && !extras.is_empty() {
                    warnings.push(format!("the dependencies' modules not imported by the entry are left out: {}", e));
                    extras.clear();
                    entry_only = true;
                    continue;
                }
                return Err(e.to_string());
            }
        };
        let full = crate::codegen::with_runtime_library(&hir).map_err(|e| format!("{}: {}", entry.display(), e))?;
        let types = match crate::check::check_typed(&full) {
            Ok(t) => Some(t),
            Err(e) => {
                let file = program.modules.get(e.span.file).map(|m| m.path.clone());
                let text = format!(
                    "{}:{}:{}: {}",
                    file.as_ref().map(|f| f.display().to_string()).or_else(|| crate::codegen::library_file_name(e.span.file)).unwrap_or_default(),
                    e.span.line,
                    e.span.col,
                    e.message
                );
                if let Some(f) = &file {
                    if drop_extra(&mut extras, &mut skipped, f, text.clone()) {
                        continue;
                    }
                }
                warnings.push(format!("the program does not check ({}): methods are not followed", text));
                None
            }
        };
        // a module the entry imports is in the program, whatever its
        // own loading said
        skipped.retain(|(f, _)| !program.modules.iter().any(|m| canon(&m.path) == canon(f)));
        return Ok(Loaded { program, full, types, skipped });
    }
}

// ------------------------------------------------------------ the analysis

/// A node of the call graph: a function, a method, a module's top
/// level, an extern function.
struct Node {
    key: String,
    file: usize,
    lib: bool,
    /// the uses the node makes itself: capability, what, where
    direct: Vec<(Cap, String, Span)>,
    /// the nodes it calls or names, and where
    calls: Vec<(usize, Span)>,
}

/// How a node reaches a capability: the calls (callee, call site),
/// then the use (the node it is in, what, where).
#[derive(Clone)]
struct Witness {
    chain: Vec<(usize, Span)>,
    at_node: usize,
    what: String,
    at: Span,
}

struct Graph {
    nodes: Vec<Node>,
}

/// Collects the nodes' uses over the program.
struct Collector<'a> {
    index: &'a HashMap<String, usize>,
    nodes_lib: &'a [bool],
    classes: &'a HashSet<String>,
    public: &'a HashSet<String>,
    types: Option<&'a ExprTypes>,
    locals: HashSet<String>,
    /// where each `var`/`for` binding of a local first appears (a byte
    /// offset): a use of the name before it is the global's
    first_bound: HashMap<String, usize>,
    direct: Vec<(Cap, String, Span)>,
    calls: Vec<(usize, Span)>,
}

fn is_mode_write(args: &[HirExpr]) -> Option<bool> {
    match args.get(1).map(|a| &a.kind) {
        Some(HirExprKind::Str(m)) => Some(m.chars().any(|c| matches!(c, 'w' | 'a' | 'x' | '+'))),
        // no mode: "r"
        None if args.len() == 1 => Some(false),
        _ => None,
    }
}

impl Collector<'_> {
    fn node(&self, key: &str) -> Option<usize> {
        self.index.get(key).copied()
    }

    /// A name used (called with `args`, or named): a program function,
    /// a std function, a library internal.
    fn name(&mut self, n: &str, span: Span, args: Option<&[HirExpr]>) {
        if self.locals.contains(n) && self.first_bound.get(n).is_none_or(|b| span.start >= *b) {
            return;
        }
        if let Some(i) = self.node(n) {
            if !self.nodes_lib[i] {
                self.calls.push((i, span));
                return;
            }
        }
        if !n.starts_with("__") && self.public.contains(n) {
            if let Some(caps) = std_fn_caps(n) {
                if MODE_FNS.contains(&n) {
                    match args.and_then(is_mode_write) {
                        Some(true) => self.direct.push((FsWrite, format!("{} (writing)", n), span)),
                        Some(false) => self.direct.push((FsRead, n.to_string(), span)),
                        None => self.direct.push((FsWrite, format!("{} (mode not a literal)", n), span)),
                    }
                } else {
                    for c in caps {
                        self.direct.push((*c, n.to_string(), span));
                    }
                }
            }
            return;
        }
        if let Some(i) = self.node(n) {
            // the library's fopen and gzopen by the mode they are given
            let sym = n.rsplit('.').next().unwrap_or(n).strip_prefix("__c_").unwrap_or("");
            if C_MODE_FNS.contains(&sym) {
                if let Some(write) = args.filter(|a| a.len() == 2).and_then(is_mode_write) {
                    let what = format!("{} (C)", sym);
                    self.direct.push((if write { FsWrite } else { FsRead }, what, span));
                    return;
                }
            }
            self.calls.push((i, span));
            return;
        }
        if let Some((_, caps)) = BUILTIN_INTERNALS.iter().find(|(b, _)| *b == n) {
            for c in *caps {
                self.direct.push((*c, n.to_string(), span));
            }
        }
    }

    /// A method `m` of class `c`.
    fn method(&mut self, c: &str, m: &str, span: Span) {
        let key = format!("{}.{}", c, m);
        if let Some(i) = self.node(&key) {
            if !self.nodes_lib[i] {
                self.calls.push((i, span));
                return;
            }
        }
        if self.public.contains(c) {
            for cap in std_method_caps(c, m) {
                self.direct.push((cap, format!("{}.{}", c, m), span));
            }
            return;
        }
        if let Some(i) = self.node(&key) {
            self.calls.push((i, span));
        }
    }

    /// The class whose method `m` a receiver of type `t` calls: through
    /// references, and through std.sync's wrappers and guards for a
    /// method that is not the wrapper's own (`a.lock()` is the Mutex's,
    /// `g.kill()` on a `MutexGuard[Process]` the Process's).
    fn class_of(t: &Type, m: &str) -> Option<String> {
        match t {
            Type::Ref(t) | Type::MutRef(t) | Type::Own(t) => Self::class_of(t, m),
            Type::Class(n, args) if args.len() == 1 && SYNC_WRAPPERS.iter().any(|(w, _)| w == n) => {
                let own = SYNC_WRAPPERS.iter().find(|(w, _)| w == n).map(|(_, ms)| ms.contains(&m)).unwrap_or(false);
                if own {
                    None
                } else {
                    Self::class_of(&args[0], m)
                }
            }
            Type::Class(n, _) | Type::Enum(n, _) => Some(n.clone()),
            _ => None,
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Name(n) => self.name(n, e.span, None),
            HirExprKind::Call { func, args, keywords } => {
                match &func.kind {
                    HirExprKind::Name(n) => self.name(n, func.span, Some(args)),
                    HirExprKind::Attr { value, name } => {
                        let static_class = match &value.kind {
                            HirExprKind::Name(c) if !self.locals.contains(c) && self.classes.contains(c) => Some(c.clone()),
                            _ => None,
                        };
                        let class = static_class.or_else(|| self.types.and_then(|t| t.get(value)).and_then(|t| Self::class_of(t, name)));
                        if let Some(c) = class {
                            self.method(&c, name, func.span);
                        }
                        self.expr(value);
                    }
                    _ => self.expr(func),
                }
                for a in args {
                    self.expr(a);
                }
                for (_, a) in keywords {
                    self.expr(a);
                }
            }
            HirExprKind::Block { stmts, value } => {
                self.stmts(stmts);
                self.expr(value);
            }
            _ => crate::hir::walk_children(e, &mut |c| self.expr(c)),
        }
    }

    fn pattern(&mut self, p: &HirPattern) {
        if let HirPattern::Literal(e) = p {
            self.expr(e);
        }
        if let HirPattern::Variant { sub, .. } | HirPattern::Tuple(sub) = p {
            for s in sub {
                self.pattern(s);
            }
        }
    }

    fn stmts(&mut self, ss: &[HirStmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &HirStmt) {
        use HirStmtKind as K;
        match &s.kind {
            K::Binding { value, .. } => self.expr(value),
            K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            K::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            K::Return { value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            K::Raise { value } => self.expr(value),
            K::Panic { msg } => {
                if let Some(m) = msg {
                    self.expr(m);
                }
            }
            K::Expr { expr } => self.expr(expr),
            K::FuncDef(f) => {
                if f.decorators.iter().any(|d| d.name == "kernel") {
                    self.direct.push((Gpu, format!("@kernel {}", f.name), s.span));
                }
                self.stmts(&f.body);
            }
            K::ClassDef(c) => self.stmts(&c.methods),
            K::EnumDef(e) => self.stmts(&e.methods),
            K::OperatorDef { body, .. } => self.stmts(body),
            K::If { cond, body, elifs, orelse } => {
                self.expr(cond);
                self.stmts(body);
                for (c, b) in elifs {
                    self.expr(c);
                    self.stmts(b);
                }
                if let Some(o) = orelse {
                    self.stmts(o);
                }
            }
            K::While { cond, body } => {
                self.expr(cond);
                self.stmts(body);
            }
            K::For { iter, body, .. } => {
                self.expr(iter);
                self.stmts(body);
            }
            K::Try { body, handlers, orelse, finally } => {
                self.stmts(body);
                for h in handlers {
                    self.stmts(&h.body);
                }
                if let Some(o) = orelse {
                    self.stmts(o);
                }
                if let Some(f) = finally {
                    self.stmts(f);
                }
            }
            K::Match { expr, cases, .. } => {
                self.expr(expr);
                for c in cases {
                    self.pattern(&c.pattern);
                    if let Some(g) = &c.guard {
                        self.expr(g);
                    }
                    self.stmts(&c.body);
                }
            }
            K::Unsafe { body } => {
                self.direct.push((Unsafe, "unsafe block".to_string(), s.span));
                self.stmts(body);
            }
            K::Block { stmts, .. } => self.stmts(stmts),
            K::Extern { fns, .. } => {
                for f in fns {
                    self.direct.push((Ffi, format!("extern \"C\" fn {}", f.name), s.span));
                }
            }
            K::Del { .. } | K::Break | K::Continue | K::Pass | K::Import { .. } | K::ImportFrom { .. } | K::TraitDef(_) => {}
        }
    }
}

/// The first `var` binding or `for` loop of each name in a body (its
/// byte offset), nested blocks included: before it, the name is not yet
/// the local one (`open(p)` then `var open = ...` calls std's `open`).
fn first_bindings(ss: &[HirStmt], out: &mut HashMap<String, usize>) {
    use HirStmtKind as K;
    let mut bind = |n: &str, at: usize, out: &mut HashMap<String, usize>| {
        let e = out.entry(n.to_string()).or_insert(at);
        *e = (*e).min(at);
    };
    for s in ss {
        match &s.kind {
            K::Binding { name, .. } => bind(name, s.span.start, out),
            K::For { targets, body, .. } => {
                for t in targets {
                    bind(t, s.span.start, out);
                }
                first_bindings(body, out);
            }
            K::If { body, elifs, orelse, .. } => {
                first_bindings(body, out);
                for (_, b) in elifs {
                    first_bindings(b, out);
                }
                if let Some(o) = orelse {
                    first_bindings(o, out);
                }
            }
            K::While { body, .. } | K::Unsafe { body } => first_bindings(body, out),
            K::Block { stmts, .. } => first_bindings(stmts, out),
            K::Try { body, handlers, orelse, finally } => {
                first_bindings(body, out);
                for h in handlers {
                    first_bindings(&h.body, out);
                }
                if let Some(o) = orelse {
                    first_bindings(o, out);
                }
                if let Some(f) = finally {
                    first_bindings(f, out);
                }
            }
            K::Match { cases, .. } => {
                for c in cases {
                    first_bindings(&c.body, out);
                }
            }
            _ => {}
        }
    }
}

/// The names a node binds locally: parameters, bindings, loop targets,
/// handler and pattern names, lambda parameters, nested functions.
fn locals_of(ss: &[HirStmt], params: &[crate::ast::Param], out: &mut HashSet<String>) {
    for p in params {
        if let crate::ast::ParamKind::Normal { name, .. } = &p.kind {
            out.insert(name.clone());
        }
    }
    fn expr(e: &HirExpr, out: &mut HashSet<String>) {
        crate::hir::walk_expr(e, &mut |x| match &x.kind {
            HirExprKind::Lambda { params, var_params, .. } => {
                out.extend(params.iter().cloned());
                out.extend(var_params.iter().cloned());
            }
            HirExprKind::Block { stmts, .. } => stmts_(stmts, out),
            _ => {}
        });
    }
    fn pattern(p: &HirPattern, out: &mut HashSet<String>) {
        match p {
            HirPattern::Binding(n) => {
                out.insert(n.clone());
            }
            HirPattern::Variant { sub, .. } | HirPattern::Tuple(sub) => sub.iter().for_each(|s| pattern(s, out)),
            _ => {}
        }
    }
    fn stmts_(ss: &[HirStmt], out: &mut HashSet<String>) {
        use HirStmtKind as K;
        for s in ss {
            match &s.kind {
                K::Binding { name, value, .. } => {
                    out.insert(name.clone());
                    expr(value, out);
                }
                K::Assign { target, value } | K::AugAssign { target, value, .. } => {
                    expr(target, out);
                    expr(value, out);
                }
                K::Return { value: Some(v) } | K::Raise { value: v } | K::Expr { expr: v } => expr(v, out),
                K::FuncDef(f) => {
                    out.insert(f.name.clone());
                    locals_of(&f.body, &f.params, out);
                }
                K::If { cond, body, elifs, orelse } => {
                    expr(cond, out);
                    stmts_(body, out);
                    for (c, b) in elifs {
                        expr(c, out);
                        stmts_(b, out);
                    }
                    if let Some(o) = orelse {
                        stmts_(o, out);
                    }
                }
                K::While { cond, body } => {
                    expr(cond, out);
                    stmts_(body, out);
                }
                K::For { targets, iter, body, .. } => {
                    out.extend(targets.iter().cloned());
                    expr(iter, out);
                    stmts_(body, out);
                }
                K::Try { body, handlers, orelse, finally } => {
                    stmts_(body, out);
                    for h in handlers {
                        if let Some(n) = &h.name {
                            out.insert(n.clone());
                        }
                        stmts_(&h.body, out);
                    }
                    if let Some(o) = orelse {
                        stmts_(o, out);
                    }
                    if let Some(f) = finally {
                        stmts_(f, out);
                    }
                }
                K::Match { expr: e, cases, .. } => {
                    expr(e, out);
                    for c in cases {
                        pattern(&c.pattern, out);
                        stmts_(&c.body, out);
                    }
                }
                K::Unsafe { body } => stmts_(body, out),
                K::Block { stmts, .. } => stmts_(stmts, out),
                _ => {}
            }
        }
    }
    stmts_(ss, out);
}

/// One definition of the program: its key, its statement, the class it
/// is a method of.
enum Def<'a> {
    Func(&'a crate::hir::HirFunc),
    Op(&'a [crate::ast::Param], &'a [HirStmt]),
    Extern(&'a crate::ast::ExternFn),
    Top(&'a HirStmt),
}

fn defs(full: &HirModule) -> (Vec<(String, usize, Span, Def<'_>)>, HashSet<String>) {
    let mut out = Vec::new();
    let mut classes = HashSet::new();
    for s in &full.stmts {
        match &s.kind {
            HirStmtKind::FuncDef(f) => out.push((f.name.clone(), s.span.file, s.span, Def::Func(f))),
            HirStmtKind::ClassDef(crate::hir::HirClass { name, methods, .. }) | HirStmtKind::EnumDef(crate::hir::HirEnum { name, methods, .. }) => {
                classes.insert(name.clone());
                for m in methods {
                    match &m.kind {
                        HirStmtKind::FuncDef(f) => out.push((format!("{}.{}", name, f.name), m.span.file, m.span, Def::Func(f))),
                        HirStmtKind::OperatorDef { op, params, body, .. } => out.push((format!("{}.{:?}", name, op), m.span.file, m.span, Def::Op(params, body))),
                        _ => {}
                    }
                }
            }
            HirStmtKind::Extern { fns, .. } => {
                for f in fns {
                    out.push((f.name.clone(), s.span.file, s.span, Def::Extern(f)));
                }
            }
            HirStmtKind::TraitDef(_) | HirStmtKind::Import { .. } | HirStmtKind::ImportFrom { .. } | HirStmtKind::Pass => {}
            _ => out.push((format!("<top level of file {}>", s.span.file), s.span.file, s.span, Def::Top(s))),
        }
    }
    (out, classes)
}

fn is_lib(file: usize) -> bool {
    crate::codegen::library_file_name(file).is_some()
}

fn build_graph(full: &HirModule, types: Option<&ExprTypes>) -> Graph {
    let (defs, classes) = defs(full);
    let mut public: HashSet<String> = crate::check::Checker::prelude_names();
    for names in crate::codegen::std_module_table().values() {
        public.extend(names.iter().cloned());
    }
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut nodes: Vec<Node> = Vec::new();
    // a module's top-level statements make one node per file
    let mut tops: HashMap<usize, usize> = HashMap::new();
    let mut node_of_def: Vec<usize> = Vec::new();
    for (key, file, _, def) in &defs {
        if let Def::Top(_) = def {
            if let Some(&i) = tops.get(file) {
                node_of_def.push(i);
                continue;
            }
        }
        let i = nodes.len();
        nodes.push(Node { key: key.clone(), file: *file, lib: is_lib(*file), direct: Vec::new(), calls: Vec::new() });
        if let Def::Top(_) = def {
            tops.insert(*file, i);
        }
        // a program definition shadows a library one of the same key
        match index.get(key) {
            Some(&j) if !nodes[j].lib => {}
            _ => {
                index.insert(key.clone(), i);
            }
        }
        node_of_def.push(i);
    }
    let libs: Vec<bool> = nodes.iter().map(|n| n.lib).collect();
    for ((_, _, span, def), &i) in defs.iter().zip(&node_of_def) {
        let mut c = Collector {
            index: &index,
            nodes_lib: &libs,
            classes: &classes,
            public: &public,
            types,
            locals: HashSet::new(),
            first_bound: HashMap::new(),
            direct: Vec::new(),
            calls: Vec::new(),
        };
        match def {
            Def::Func(f) => {
                locals_of(&f.body, &f.params, &mut c.locals);
                first_bindings(&f.body, &mut c.first_bound);
                if f.decorators.iter().any(|d| d.name == "kernel") {
                    c.direct.push((Gpu, format!("@kernel {}", f.name), *span));
                }
                c.stmts(&f.body);
            }
            Def::Op(params, body) => {
                locals_of(body, params, &mut c.locals);
                first_bindings(body, &mut c.first_bound);
                c.stmts(body);
            }
            Def::Extern(f) => {
                if nodes[i].lib {
                    let sym = f.name.strip_prefix("__c_").unwrap_or(&f.name);
                    for cap in c_caps(sym) {
                        c.direct.push((cap, format!("{} (C)", sym), *span));
                    }
                } else {
                    c.direct.push((Ffi, format!("extern \"C\" fn {}", f.name.rsplit('.').next().unwrap_or(&f.name)), *span));
                }
            }
            Def::Top(s) => {
                locals_of(std::slice::from_ref(*s), &[], &mut c.locals);
                // module-level bindings are globals, not locals
                if let HirStmtKind::Binding { name, .. } = &s.kind {
                    c.locals.remove(name);
                }
                c.stmt(s);
            }
        }
        let (mut direct, calls) = (c.direct, c.calls);
        // the library's own unsafe blocks are not its callers'
        if nodes[i].lib {
            direct.retain(|(cap, _, _)| *cap != Unsafe);
        }
        nodes[i].direct.extend(direct);
        nodes[i].calls.extend(calls.into_iter().filter(|(j, _)| *j != i));
    }
    Graph { nodes }
}

/// Every node's capabilities and how it reaches each (a fixpoint over
/// the calls).
fn closure(g: &Graph) -> Vec<BTreeMap<Cap, Witness>> {
    let mut caps: Vec<BTreeMap<Cap, Witness>> = g
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut m = BTreeMap::new();
            for (cap, what, at) in &n.direct {
                m.entry(*cap).or_insert_with(|| Witness { chain: Vec::new(), at_node: i, what: what.clone(), at: *at });
            }
            m
        })
        .collect();
    loop {
        let mut changed = false;
        for i in 0..g.nodes.len() {
            for (j, span) in &g.nodes[i].calls {
                let add: Vec<(Cap, Witness)> = caps[*j]
                    .iter()
                    .filter(|(c, _)| !caps[i].contains_key(c))
                    .map(|(c, w)| {
                        let mut chain = vec![(*j, *span)];
                        chain.extend(w.chain.iter().cloned());
                        (*c, Witness { chain, at_node: w.at_node, what: w.what.clone(), at: w.at })
                    })
                    .collect();
                for (c, w) in add {
                    caps[i].insert(c, w);
                    changed = true;
                }
            }
        }
        if !changed {
            return caps;
        }
    }
}

// ------------------------------------------------------------ the report

/// A package of the graph, as the analysis places modules in it.
struct Pkg {
    name: String,
    dir: PathBuf,
    root: PathBuf,
}

/// The display name of a node's function (its linked name; a module's
/// top level).
fn function_name(n: &Node) -> String {
    if n.key.starts_with("<top level") {
        "<module top level>".to_string()
    } else {
        n.key.clone()
    }
}

/// Audit the project with its git dependencies as `lock` names them
/// (its own pat.lock when None).
pub fn audit(project: &Project, lock: Option<crate::deps::Lock>) -> Result<Report, String> {
    let own_lock = lock.is_none();
    let lock = match lock {
        Some(l) => Some(l),
        None => crate::deps::read_lock(&project.root).map_err(|e| e.to_string())?,
    };
    let (roots, missing) = project::dependency_roots_locked(project, lock.clone()).map_err(|e| e.to_string())?;
    let mut warnings = Vec::new();
    if !missing.is_empty() {
        let names: Vec<String> = missing.iter().map(|(_, m)| m.clone()).collect();
        return Err(format!("{}{}", names.join("\n"), if own_lock { "" } else { " (the packages of the lock given to --diff must be in the cache)" }));
    }
    let loaded = load(project, &roots, &missing, &mut warnings)?;
    let graph = build_graph(&loaded.full, loaded.types.as_ref());
    let caps = closure(&graph);
    // the packages: the top project, then each dependency
    let top_root = canon(&project.root);
    let mut pkgs: Vec<Pkg> = vec![Pkg { name: project.name.clone(), dir: top_root.clone(), root: top_root.clone() }];
    for (name, dir) in &roots {
        let root = project::package_of(dir).ok().flatten().map(|p| canon(&p.root)).unwrap_or_else(|| canon(dir));
        pkgs.push(Pkg { name: name.clone(), dir: canon(dir), root });
    }
    // each program file's package: the dependency whose import root
    // holds it (the deepest), else the top project
    let file_pkg: Vec<usize> = loaded
        .program
        .modules
        .iter()
        .map(|m| {
            let p = canon(&m.path);
            pkgs.iter()
                .enumerate()
                .skip(1)
                .filter(|(_, k)| p.starts_with(&k.dir))
                .max_by_key(|(_, k)| k.dir.components().count())
                .map(|(i, _)| i)
                .unwrap_or(0)
        })
        .collect();
    let site = |file: usize, span: Span| -> Site {
        let path = loaded.program.modules.get(file).map(|m| canon(&m.path)).unwrap_or_default();
        let root = file_pkg.get(file).map(|&k| &pkgs[k].root);
        let rel = root.and_then(|r| path.strip_prefix(r).ok()).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
        Site { file: rel, line: span.line, col: span.col }
    };
    let mut uses: Vec<Vec<Use>> = vec![Vec::new(); pkgs.len()];
    let mut modules = vec![0usize; pkgs.len()];
    for &k in &file_pkg {
        modules[k] += 1;
    }
    for n in &graph.nodes {
        if n.lib {
            continue;
        }
        let Some(&k) = file_pkg.get(n.file) else { continue };
        let pname = pkgs[k].name.clone();
        for (cap, what, at) in &n.direct {
            uses[k].push(Use { cap: *cap, what: what.clone(), package: pname.clone(), site: site(n.file, *at), via: Vec::new() });
        }
        let mut seen: HashSet<(Cap, usize)> = HashSet::new();
        for (j, span) in &n.calls {
            let m = &graph.nodes[*j];
            if m.lib {
                // a library internal called directly: its uses are this
                // package's, at the call
                for (cap, w) in &caps[*j] {
                    if seen.insert((*cap, *j)) {
                        uses[k].push(Use {
                            cap: *cap,
                            what: format!("{} (std internal, reaching {})", m.key, w.what),
                            package: pname.clone(),
                            site: site(n.file, *span),
                            via: Vec::new(),
                        });
                    }
                }
                continue;
            }
            let Some(&mk) = file_pkg.get(m.file) else { continue };
            if mk == k {
                continue;
            }
            for (cap, w) in &caps[*j] {
                if !seen.insert((*cap, *j)) {
                    continue;
                }
                // the calls: this one, then the witness's chain; the use
                // is in the node it ends at (a library internal's use is
                // at the call into the library)
                let mut via = vec![Step { package: pname.clone(), function: function_name(n), site: site(n.file, *span), calls: m.key.clone() }];
                let mut from = *j;
                let mut end: Option<(usize, Span, String)> = None;
                for (callee, call) in &w.chain {
                    let f = &graph.nodes[from];
                    let c = &graph.nodes[*callee];
                    if c.lib {
                        end = Some((from, *call, format!("{} (std internal, reaching {})", c.key, w.what)));
                        break;
                    }
                    let fk = file_pkg.get(f.file).copied().unwrap_or(0);
                    via.push(Step { package: pkgs[fk].name.clone(), function: function_name(f), site: site(f.file, *call), calls: c.key.clone() });
                    from = *callee;
                }
                let (at_node, at, what) = end.unwrap_or((w.at_node, w.at, w.what.clone()));
                let an = &graph.nodes[at_node];
                let ak = file_pkg.get(an.file).copied().unwrap_or(0);
                uses[k].push(Use { cap: *cap, what, package: pkgs[ak].name.clone(), site: site(an.file, at), via });
            }
        }
    }
    // the sources, the native code, the build sections
    let locked: Vec<crate::deps::Locked> = lock.as_ref().map(|l| l.packages.clone()).unwrap_or_default();
    let ctx = crate::deps::Ctx::with(crate::deps::cache_root(), true);
    let checkouts: Vec<(PathBuf, &crate::deps::Locked)> = locked.iter().map(|p| (canon(&ctx.checkout_path(&p.url, &p.commit)), p)).collect();
    // the names a git requirement anywhere in the graph uses
    let mut git_names: BTreeMap<String, String> = project.git_deps.iter().map(|g| (g.name.clone(), g.id.clone())).collect();
    for (_, dir) in &roots {
        if let Ok(Some(p)) = project::package_of(dir) {
            for g in p.git_deps {
                git_names.entry(g.name).or_insert(g.id);
            }
        }
    }
    let mut packages = Vec::new();
    for (k, p) in pkgs.iter().enumerate() {
        let manifest = if k == 0 { Some(project.clone()) } else { project::package_of(&p.dir).ok().flatten() };
        let source = if k == 0 {
            Source::Top
        } else if let Some((co, l)) = checkouts.iter().find(|(co, _)| p.dir.starts_with(co)) {
            if l.name == p.name || canon(&co.join(&l.dir)) == p.dir || manifest.as_ref().is_some_and(|m| canon(&m.root) == canon(&co.join(&l.dir))) {
                Source::Git { url: l.git.clone(), version: l.at.label(&l.commit), commit: l.commit.clone(), checkout: co.clone(), cache: verify_checkout(&ctx, l, co) }
            } else {
                Source::PathIn { package: l.name.clone() }
            }
        } else {
            Source::Path { replaces: git_names.get(&p.name).map(|id| vec![id.clone()]).unwrap_or_default() }
        };
        let native = manifest.as_ref().and_then(|m| m.native.clone()).map(|mut n| {
            if let Some(t) = crate::deps::fetched_build_dir(&n.root) {
                n.target = Some(t);
            }
            native_info(&n)
        });
        let (build_cflags, build_link) = manifest.as_ref().map(|m| (m.build.cflags.clone(), m.build.link.clone())).unwrap_or_default();
        let mut u = std::mem::take(&mut uses[k]);
        // by capability, the direct uses first, each by its site (an
        // indirect one by its first call's)
        let key = |u: &Use| (u.cap, !u.via.is_empty(), u.via.first().map(|s| s.site.clone()).unwrap_or_else(|| u.site.clone()), u.what.clone());
        u.sort_by_key(key);
        let skipped = loaded
            .skipped
            .iter()
            .filter(|(f, _)| canon(f).starts_with(&p.dir) && (k != 0 || !pkgs.iter().skip(1).any(|q| canon(f).starts_with(&q.dir))))
            .map(|(f, why)| (canon(f).strip_prefix(&p.root).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| f.display().to_string()), why.clone()))
            .collect();
        packages.push(PackageReport {
            name: p.name.clone(),
            top: k == 0,
            root: p.root.clone(),
            dir: p.dir.clone(),
            source,
            native,
            build_cflags,
            build_link,
            uses: u,
            modules: modules[k],
            skipped,
        });
    }
    let top = packages.remove(0);
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    packages.insert(0, top);
    Ok(Report { packages, warnings })
}

/// Whether a checkout is the locked commit's tree: no file changed,
/// missing or added (git, offline, against the cache's clone).
fn verify_checkout(ctx: &crate::deps::Ctx, l: &crate::deps::Locked, co: &Path) -> CacheState {
    let db = ctx.root.join("db").join(format!("{}.git", l.url));
    if !db.is_dir() {
        return CacheState::Unverified(format!("no clone of {} in the cache", l.url));
    }
    // git's index in a directory of our own (made new, owner only): a
    // name another user made first in the shared temp dir is not used
    let Some(scratch) = private_temp_dir("pat-audit") else {
        return CacheState::Unverified("cannot make a private temporary directory".to_string());
    };
    let index = scratch.join("index");
    let git = |args: &[&str]| -> Result<String, String> {
        let out = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&db)
            .arg("--work-tree")
            .arg(co)
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .output()
            .map_err(|e| format!("cannot run git: {}", e))?;
        if out.status.success() || args.first() == Some(&"update-index") {
            Ok(String::from_utf8_lossy(&out.stdout).to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    };
    let run = || -> Result<Vec<String>, String> {
        git(&["read-tree", &l.commit])?;
        git(&["update-index", "-q", "--refresh"])?;
        let mut out: Vec<String> = git(&["diff-files", "--name-status"])?.lines().map(|s| s.replace('\t', " ")).collect();
        out.extend(git(&["ls-files", "--others"])?.lines().map(|s| format!("A {}", s)));
        Ok(out)
    };
    let r = run();
    let _ = std::fs::remove_dir_all(&scratch);
    match r {
        Ok(d) if d.is_empty() => CacheState::Matches,
        Ok(d) => CacheState::Differs(d),
        Err(e) => CacheState::Unverified(e),
    }
}

/// A new directory in the temp dir, readable by its owner only: None
/// when none can be made.
fn private_temp_dir(prefix: &str) -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    for _ in 0..100 {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("{}-{}-{}-{}", prefix, std::process::id(), nanos, n));
        match std::fs::DirBuilder::new().mode(0o700).create(&d) {
            Ok(()) => return Some(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn native_info(n: &crate::project::Native) -> NativeInfo {
    let rel = |p: &Path| p.strip_prefix(&n.root).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| p.display().to_string());
    let mut commands = Vec::new();
    if let Some(d) = &n.dir {
        commands.push(format!("cargo build --release --manifest-path {}/Cargo.toml (runs the crate's build scripts and its dependencies')", rel(d)));
    }
    if !n.c.is_empty() {
        let mut flags = vec!["-O2".to_string(), "-fPIC".to_string()];
        flags.extend(n.include.iter().map(|i| format!("-I{}", rel(i))));
        flags.extend(n.cflags.iter().cloned());
        commands.push(format!("cc {} -c <file>.c (each of the {} C file(s))", flags.join(" "), n.c.len()));
    }
    let (a, so) = n.paths();
    let built = a.iter().chain(&so).all(|p| p.exists()) && !(a.is_empty() && so.is_empty());
    NativeInfo {
        crate_dir: n.dir.as_ref().map(|d| rel(d)),
        lib: n.lib.clone(),
        c: n.c.iter().map(|c| rel(c)).collect(),
        include: n.include.iter().map(|i| rel(i)).collect(),
        cflags: n.cflags.clone(),
        frameworks: n.frameworks.clone(),
        libs: n.libs.clone(),
        commands,
        built,
    }
}

// ------------------------------------------------------------ output

/// The locations shown per capability in the text report (all of them
/// in `--json`).
const SHOWN: usize = 8;

pub fn text(r: &Report) -> String {
    let mut out = String::new();
    for w in &r.warnings {
        out.push_str(&format!("warning: {}\n", w));
    }
    for p in &r.packages {
        out.push_str(&format!("{} ({})\n", p.name, if p.top { "the project" } else { "dependency" }));
        let src = match &p.source {
            Source::Top => format!("{}", p.root.display()),
            Source::Path { replaces } if replaces.is_empty() => format!("path {}", p.dir.display()),
            Source::Path { replaces } => format!("path {} (a local replacement of the git dependency {})", p.dir.display(), replaces.join(", ")),
            Source::PathIn { package } => format!("path {} (inside the fetched package {})", p.dir.display(), package),
            Source::Git { url, version, commit, cache, .. } => format!(
                "git {} {} (commit {}); {}",
                url,
                version,
                commit,
                match cache {
                    CacheState::Matches => "the cached source matches the lock".to_string(),
                    CacheState::Differs(d) => format!("the cached source DIFFERS from the locked commit: {}", d.join(", ")),
                    CacheState::Unverified(why) => format!("the cached source is not verified: {}", why),
                }
            ),
        };
        out.push_str(&format!("  source: {}\n", src));
        out.push_str(&format!("  modules: {}\n", p.modules));
        for (f, why) in &p.skipped {
            out.push_str(&format!("  not analysed: {} ({})\n", f, why));
        }
        if let Some(n) = &p.native {
            let mut what = Vec::new();
            if let Some(d) = &n.crate_dir {
                what.push(format!("Rust crate {}/", d));
            }
            if !n.c.is_empty() {
                what.push(format!("C files {}", n.c.join(" ")));
            }
            out.push_str(&format!("  native: {} (library {}); {}\n", what.join(", "), n.lib, if n.built { "built already" } else { "not built yet" }));
            for c in &n.commands {
                out.push_str(&format!("    builds with: {}\n", c));
            }
            if !n.frameworks.is_empty() || !n.libs.is_empty() {
                out.push_str(&format!("    links: {}\n", n.frameworks.iter().map(|f| format!("-framework {}", f)).chain(n.libs.iter().map(|l| format!("-l{}", l))).collect::<Vec<_>>().join(" ")));
            }
        }
        if !p.build_cflags.is_empty() || !p.build_link.is_empty() {
            out.push_str(&format!(
                "  [build]: cflags {:?}, link {:?}{}\n",
                p.build_cflags,
                p.build_link,
                if p.top { "" } else { " (not applied: only the project's [build] applies)" }
            ));
        }
        let caps = p.caps();
        if caps.is_empty() {
            out.push_str("  capabilities: none\n");
        } else {
            out.push_str(&format!("  capabilities: {}\n", caps.iter().map(|c| c.name()).collect::<Vec<_>>().join(", ")));
        }
        for cap in &caps {
            let direct: Vec<&Use> = p.uses.iter().filter(|u| u.cap == *cap && u.via.is_empty()).collect();
            let indirect: Vec<&Use> = p.uses.iter().filter(|u| u.cap == *cap && !u.via.is_empty()).collect();
            if *cap == Native && direct.is_empty() && indirect.is_empty() {
                out.push_str("    native: the [native] section above\n");
                continue;
            }
            for (label, list) in [("", &direct), (" (indirect)", &indirect)] {
                if list.is_empty() {
                    continue;
                }
                out.push_str(&format!("    {}{}:\n", cap.name(), label));
                for u in list.iter().take(SHOWN) {
                    if u.via.is_empty() {
                        out.push_str(&format!("      {}  {}\n", u.site.text(), u.what));
                    } else {
                        out.push_str(&format!("      {}\n", path_text(u)));
                    }
                }
                if list.len() > SHOWN {
                    out.push_str(&format!("      ... and {} more (--json lists them all)\n", list.len() - SHOWN));
                }
            }
        }
        out.push('\n');
    }
    out
}

/// An indirect use as text: the first call's site, then each call to
/// the package and site it lands in, then the use.
fn path_text(u: &Use) -> String {
    let mut out = u.via[0].site.text();
    for (i, s) in u.via.iter().enumerate() {
        match u.via.get(i + 1) {
            Some(next) => out.push_str(&format!(" calls {} -> {}: {}", s.calls, next.package, next.site.text())),
            None => out.push_str(&format!(" calls {} -> {}: {}  {}", s.calls, u.package, u.site.text(), u.what)),
        }
    }
    out
}

fn site_json(s: &Site) -> serde_json::Value {
    serde_json::json!({"file": s.file, "line": s.line, "col": s.col})
}

pub fn json(r: &Report) -> serde_json::Value {
    let packages: Vec<serde_json::Value> = r
        .packages
        .iter()
        .map(|p| {
            let source = match &p.source {
                Source::Top => serde_json::json!({"kind": "project", "path": p.root.display().to_string()}),
                Source::Path { replaces } => serde_json::json!({"kind": "path", "path": p.dir.display().to_string(), "replaces": replaces}),
                Source::PathIn { package } => serde_json::json!({"kind": "path", "path": p.dir.display().to_string(), "inside": package, "replaces": []}),
                Source::Git { url, version, commit, checkout, cache } => {
                    let (state, detail) = match cache {
                        CacheState::Matches => ("matches", Vec::new()),
                        CacheState::Differs(d) => ("differs", d.clone()),
                        CacheState::Unverified(w) => ("unverified", vec![w.clone()]),
                    };
                    serde_json::json!({"kind": "git", "url": url, "version": version, "commit": commit, "checkout": checkout.display().to_string(), "cache": state, "cache_detail": detail})
                }
            };
            let native = p.native.as_ref().map(|n| {
                serde_json::json!({
                    "crate": n.crate_dir, "lib": n.lib, "c": n.c, "include": n.include, "cflags": n.cflags,
                    "frameworks": n.frameworks, "libs": n.libs, "commands": n.commands, "built": n.built,
                })
            });
            let caps: Vec<serde_json::Value> = p
                .caps()
                .iter()
                .map(|c| {
                    let direct: Vec<serde_json::Value> = p
                        .uses
                        .iter()
                        .filter(|u| u.cap == *c && u.via.is_empty())
                        .map(|u| {
                            let mut v = site_json(&u.site);
                            v["what"] = serde_json::json!(u.what);
                            v
                        })
                        .collect();
                    let indirect: Vec<serde_json::Value> = p
                        .uses
                        .iter()
                        .filter(|u| u.cap == *c && !u.via.is_empty())
                        .map(|u| {
                            let mut v = site_json(&u.site);
                            v["what"] = serde_json::json!(u.what);
                            v["package"] = serde_json::json!(u.package);
                            v["via"] = serde_json::json!(u
                                .via
                                .iter()
                                .map(|s| {
                                    let mut x = site_json(&s.site);
                                    x["package"] = serde_json::json!(s.package);
                                    x["function"] = serde_json::json!(s.function);
                                    x["calls"] = serde_json::json!(s.calls);
                                    x
                                })
                                .collect::<Vec<_>>());
                            v
                        })
                        .collect();
                    serde_json::json!({"capability": c.name(), "direct": direct, "indirect": indirect})
                })
                .collect();
            serde_json::json!({
                "name": p.name,
                "top": p.top,
                "root": p.root.display().to_string(),
                "source": source,
                "modules": p.modules,
                "not_analysed": p.skipped.iter().map(|(f, w)| serde_json::json!({"file": f, "error": w})).collect::<Vec<_>>(),
                "native": native,
                "build": {"cflags": p.build_cflags, "link": p.build_link, "applies": p.top},
                "capabilities": caps,
            })
        })
        .collect();
    serde_json::json!({"version": 1, "warnings": r.warnings, "packages": packages})
}

/// The dependencies' uses of denied capabilities (the project's own
/// are not checked): (package, capability, the use's text).
pub fn denied(r: &Report, deny: &[Cap]) -> Vec<(String, Cap, String)> {
    let mut out = Vec::new();
    for p in r.packages.iter().filter(|p| !p.top) {
        for cap in deny {
            if *cap == Native {
                if let Some(n) = &p.native {
                    out.push((p.name.clone(), Native, format!("pat.toml [native] ({})", n.commands.join("; "))));
                }
                continue;
            }
            for u in p.uses.iter().filter(|u| u.cap == *cap) {
                let text = if u.via.is_empty() { format!("{}  {}", u.site.text(), u.what) } else { path_text(u) };
                out.push((p.name.clone(), *cap, text));
            }
        }
    }
    out
}

/// A package's capabilities before and after: those gained, those lost.
pub struct Change {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
    pub gained: Vec<(Cap, Vec<String>)>,
    pub lost: Vec<Cap>,
}

fn version_of(p: &PackageReport) -> String {
    match &p.source {
        Source::Git { version, commit, .. } if version.contains(&commit[..commit.len().min(7)]) => version.clone(),
        Source::Git { version, commit, .. } => format!("{} ({})", version, &commit[..commit.len().min(7)]),
        Source::Top => "the project".to_string(),
        _ => "path".to_string(),
    }
}

pub fn diff(old: &Report, new: &Report) -> Vec<Change> {
    let mut names: BTreeSet<&str> = old.packages.iter().map(|p| p.name.as_str()).collect();
    names.extend(new.packages.iter().map(|p| p.name.as_str()));
    let mut out = Vec::new();
    for name in names {
        let o = old.packages.iter().find(|p| p.name == name);
        let n = new.packages.iter().find(|p| p.name == name);
        let oc = o.map(|p| p.caps()).unwrap_or_default();
        let nc = n.map(|p| p.caps()).unwrap_or_default();
        let gained: Vec<(Cap, Vec<String>)> = nc
            .difference(&oc)
            .map(|c| {
                // a gained capability: the new package has it
                let Some(p) = n else { return (*c, Vec::new()) };
                let sites = p
                    .uses
                    .iter()
                    .filter(|u| u.cap == *c)
                    .map(|u| if u.via.is_empty() { format!("{}  {}", u.site.text(), u.what) } else { path_text(u) })
                    .collect();
                (*c, sites)
            })
            .collect();
        let lost: Vec<Cap> = oc.difference(&nc).copied().collect();
        if gained.is_empty() && lost.is_empty() && o.is_some() == n.is_some() {
            continue;
        }
        out.push(Change { name: name.to_string(), old: o.map(version_of), new: n.map(version_of), gained, lost });
    }
    out
}

pub fn diff_text(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "no capability gained or lost\n".to_string();
    }
    let mut out = String::new();
    for c in changes {
        let (old, new) = (c.old.as_deref().unwrap_or("(absent)"), c.new.as_deref().unwrap_or("(absent)"));
        if old == new {
            out.push_str(&format!("{} ({}):\n", c.name, new));
        } else {
            out.push_str(&format!("{}: {} -> {}\n", c.name, old, new));
        }
        for (cap, sites) in &c.gained {
            out.push_str(&format!("  + {}\n", cap.name()));
            for s in sites.iter().take(SHOWN) {
                out.push_str(&format!("      {}\n", s));
            }
            if sites.len() > SHOWN {
                out.push_str(&format!("      ... and {} more\n", sites.len() - SHOWN));
            }
        }
        for cap in &c.lost {
            out.push_str(&format!("  - {}\n", cap.name()));
        }
    }
    out
}

pub fn diff_json(changes: &[Change]) -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "diff": changes.iter().map(|c| serde_json::json!({
            "name": c.name,
            "old": c.old,
            "new": c.new,
            "gained": c.gained.iter().map(|(cap, sites)| serde_json::json!({"capability": cap.name(), "uses": sites})).collect::<Vec<_>>(),
            "lost": c.lost.iter().map(|c| c.name()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>()
    })
}
