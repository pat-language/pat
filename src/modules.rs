//! User modules (spec/modules.md): a module is a `.pat` file; `import
//! a.b` loads `<root>/a/b.pat` where `<root>` is the importing module's
//! package directory (the entry file's, or a dependency's); `std.*`
//! stays builtin. One file is one module, whatever path imports it. A module-level name that two
//! modules define is qualified by its module (`a.b.f`) in each imported
//! module, and `m.f` / `from m import f` resolve to the name `f` links
//! under: the loaded modules are linked
//! into ONE HIR module in dependency order (imports initialize first),
//! which the checker, the MIR, the interpreter and both backends see as
//! today's single program. A cycle is an error; only the entry's `main`
//! runs (an imported module's links qualified, a plain function).

use crate::ast::{Module, StmtKind};
use crate::hir::{HirModule, HirStmtKind, ImportContext};
use crate::lexer::Span;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The path of each source file of the program last linked, by its
/// spans' `file` index: a run-time message names a place by it (the
/// spawn of a task dropped unended).
static FILE_NAMES: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// Record the program's source paths, in their spans' order.
pub fn set_file_names(names: Vec<String>) {
    if let Ok(mut w) = FILE_NAMES.write() {
        *w = names;
    }
}

/// The path of a source file of the program being linked, by its spans'
/// `file` index (None for a program without one).
pub fn file_name(file: usize) -> Option<String> {
    FILE_NAMES.read().ok().and_then(|n| n.get(file).cloned())
}

/// The path of the program's entry file (the last source file linked),
/// None for a program without one.
pub fn entry_file_name() -> Option<String> {
    FILE_NAMES.read().ok().and_then(|n| n.last().cloned())
}

/// A span's place as a run-time message names it: `path:line` (a file
/// of the runtime library as `<pat runtime/...>`), or `line N` when the
/// source has no path (a program compiled from a string).
pub fn place_text(span: Span) -> String {
    let file = crate::codegen::library_file_name(span.file)
        .or_else(|| FILE_NAMES.read().ok().and_then(|n| n.get(span.file).cloned()));
    match file {
        Some(f) => format!("{}:{}", f, span.line),
        None => format!("line {}", span.line),
    }
}

/// A loaded source file.
#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub path: PathBuf,
    /// the dotted import key (`shapes.circle`), `""` for the entry: a
    /// dependency's module is keyed under the dependency's name
    /// (`geo.vectors`), whatever path imports it
    pub key: String,
    /// each user import as this module writes it (`index`) → the key of
    /// the module it loads (`mylib.index`)
    pub imports: HashMap<String, String>,
    pub ast: Module,
    /// the source text (for the formatter / messages)
    pub src: String,
}

impl LoadedModule {
    /// The key of the module this module imports as `dotted`.
    pub fn import_key(&self, dotted: &str) -> String {
        self.imports.get(dotted).cloned().unwrap_or_else(|| dotted.to_string())
    }
}

/// The whole program: modules in dependency order, the entry last.
#[derive(Debug)]
pub struct Program {
    pub modules: Vec<LoadedModule>,
}

#[derive(Debug)]
pub struct LoadError {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl LoadError {
    fn at(path: &Path, span: Span, message: String) -> LoadError {
        LoadError { path: path.to_path_buf(), line: span.line, col: span.col, message }
    }
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{}:{}:{}: error: {}", self.path.display(), self.line, self.col, self.message)
        } else {
            write!(f, "{}: error: {}", self.path.display(), self.message)
        }
    }
}

/// A source reader: the file system, or an overlay (an editor's unsaved
/// buffers) falling back to it.
pub type Reader<'a> = &'a dyn Fn(&Path) -> Option<String>;

fn parse_file(path: &Path, file_id: usize, read: Reader) -> Result<(Module, String), LoadError> {
    let src = match read(path) {
        Some(s) => s,
        None => std::fs::read_to_string(path).map_err(|e| LoadError {
            path: path.to_path_buf(),
            line: 0,
            col: 0,
            message: format!("cannot read: {}", e),
        })?,
    };
    let tokens = crate::lexer::lex_file(&src, file_id).map_err(|e| LoadError::at(path, e.span, e.message))?;
    let module = crate::parser::parse(tokens).map_err(|e| LoadError::at(path, e.span, e.message))?;
    Ok((module, src))
}

/// The user-module imports of a parsed module: (dotted path, span).
fn user_imports(m: &Module) -> Vec<(Vec<String>, Span)> {
    let mut out = Vec::new();
    for s in &m.stmts {
        match &s.kind {
            StmtKind::Import { path, .. } | StmtKind::ImportFrom { path, .. } if path.first().map(|p| p.as_str()) != Some("std") => {
                out.push((path.clone(), s.span));
            }
            _ => {}
        }
    }
    out
}

/// Load the entry file and, transitively, the modules it imports.
pub fn load_program(entry: &Path) -> Result<Program, LoadError> {
    load_program_with(entry, &|_| None)
}

/// Load with a source reader (an editor's buffers override the files).
/// Spans carry the module's index in the result as their `file`.
pub fn load_program_with(entry: &Path, read: Reader) -> Result<Program, LoadError> {
    load_program_with_roots(entry, read, &[])
}

/// Load with dependency roots (spec/tooling.md): `import geo.vectors`
/// resolves to `<root of geo>/vectors.pat` when `geo` is a dependency.
pub fn load_program_with_roots(entry: &Path, read: Reader, roots: &[(String, PathBuf)]) -> Result<Program, LoadError> {
    load_program_with_missing(entry, read, roots, Vec::new())
}

/// Load with dependency roots, and the dependencies not fetched (name,
/// message): an import of one is that message, at the import.
fn load_program_with_missing(entry: &Path, read: Reader, roots: &[(String, PathBuf)], missing: Vec<(String, String)>) -> Result<Program, LoadError> {
    load_program_with_extras(entry, read, roots, missing, &[])
}

/// Load the entry's program with more modules: each extra (its file,
/// its dependency's name — None for the entry's own package — and its
/// package's import root) loaded before the entry, under its key
/// (`geo.vectors`, `util`), as an import of it would load it. `pat
/// audit` reads every module of the project and of every dependency,
/// those the entry does not import too.
pub fn load_program_with_extras(
    entry: &Path,
    read: Reader,
    roots: &[(String, PathBuf)],
    missing: Vec<(String, String)>,
    extras: &[(PathBuf, Option<String>, PathBuf)],
) -> Result<Program, LoadError> {
    let root = entry.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let mut loader = Loader { done: HashMap::new(), keys: HashMap::new(), in_progress: Vec::new(), order: Vec::new(), read, roots: roots.to_vec(), missing };
    let entry_canon = crate::paths::canonical(entry).ok();
    for (path, dep, dir) in extras {
        if crate::paths::canonical(path).ok() == entry_canon {
            continue;
        }
        let rel = path.strip_prefix(dir).unwrap_or(path).with_extension("");
        let mut parts: Vec<String> = dep.iter().cloned().collect();
        parts.extend(rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()));
        let key = parts.join(".");
        if loader.keys.contains_key(&key) {
            continue;
        }
        loader.load(path, key, Package { prefix: dep.clone(), dir: dir.clone() }, None)?;
    }
    loader.load(entry, String::new(), Package { prefix: None, dir: root }, None)?;
    // the entry is loaded last (post-order); spans were numbered in load
    // order, which is the final order
    Ok(Program { modules: loader.order })
}

/// Load, discovering the project the entry belongs to (the nearest
/// `pat.toml` above it) for its dependency roots.
pub fn load_program_auto(entry: &Path, read: Reader) -> Result<Program, LoadError> {
    let found = crate::project::find_project(entry).map_err(|e| LoadError { path: e.path, line: 0, col: 0, message: e.message })?;
    let (roots, missing) = match found {
        Some(p) => crate::project::dependency_roots_lenient(&p).map_err(|e| LoadError { path: e.path, line: 0, col: 0, message: e.message })?,
        None => (Vec::new(), Vec::new()),
    };
    load_program_with_missing(entry, read, &roots, missing)
}

struct Loader<'a> {
    read: Reader<'a>,
    /// dependency name → directory
    roots: Vec<(String, PathBuf)>,
    /// fetched dependencies the cache lacks: name, why
    missing: Vec<(String, String)>,
    /// canonical path → dotted key (loaded)
    done: HashMap<PathBuf, String>,
    /// dotted key → canonical path (two files never share a key)
    keys: HashMap<String, PathBuf>,
    /// the import chain being loaded (cycle detection)
    in_progress: Vec<PathBuf>,
    order: Vec<LoadedModule>,
}

/// The package a module belongs to: the entry's directory, or a
/// dependency's (`prefix` its name). Its modules import each other from
/// its directory, and are keyed under its name.
#[derive(Clone)]
struct Package {
    prefix: Option<String>,
    dir: PathBuf,
}

impl Package {
    /// The key of the package's module `a.b`.
    fn key(&self, dotted: &[String]) -> String {
        match &self.prefix {
            Some(p) => format!("{}.{}", p, dotted.join(".")),
            None => dotted.join("."),
        }
    }
}

impl<'a> Loader<'a> {
    /// Load a module's imports (`load`'s, for a module in progress):
    /// each import's key and its loaded module's.
    fn load_imports(&mut self, path: &Path, pkg: &Package, ast0: &Module) -> Result<HashMap<String, String>, LoadError> {
        let mut imports = HashMap::new();
        for (dotted, span) in user_imports(ast0) {
            let dep_key = dotted.join(".");
            let Some((dep, key_of_dep, dep_pkg)) = self.resolve_import(path, pkg, &dotted) else {
                if let Some((_, why)) = self.missing.iter().find(|(n, _)| *n == dotted[0]) {
                    return Err(LoadError::at(path, span, format!("cannot import `{}`: {}", dep_key, why)));
                }
                return Err(LoadError::at(
                    path,
                    span,
                    format!(
                        "cannot import `{}`: no file {} (modules resolve from their package's directory)",
                        dep_key,
                        dotted.iter().fold(pkg.dir.clone(), |d, n| d.join(n)).with_extension("pat").display()
                    ),
                ));
            };
            let loaded = self.load(&dep, key_of_dep, dep_pkg, Some((path, span)))?;
            imports.insert(dep_key, loaded);
        }
        Ok(imports)
    }

    /// Where `a.b` lives, the key it loads under, and its package: a
    /// dependency's `<dir>/b.pat` when `a` is a dependency; else
    /// `<dir>/a/b.pat` in the importer's package; else — when a module is
    /// opened on its own, away from its program's entry — the first
    /// ancestor directory of the importing file where that path exists.
    fn resolve_import(&self, importer: &Path, pkg: &Package, dotted: &[String]) -> Option<(PathBuf, String, Package)> {
        let rel = |parts: &[String]| -> PathBuf {
            let mut p = PathBuf::new();
            for (i, part) in parts.iter().enumerate() {
                if i + 1 == parts.len() {
                    p.push(format!("{}.pat", part));
                } else {
                    p.push(part);
                }
            }
            p
        };
        // a dependency package: `geo.vectors` → <geo>/vectors.pat
        if dotted.len() >= 2 {
            if let Some((name, dir)) = self.roots.iter().find(|(n, _)| *n == dotted[0]) {
                let p = dir.join(rel(&dotted[1..]));
                if p.exists() {
                    return Some((p, dotted.join("."), Package { prefix: Some(name.clone()), dir: dir.clone() }));
                }
            }
        }
        let cand = pkg.dir.join(rel(dotted));
        if cand.exists() {
            return Some((cand, pkg.key(dotted), pkg.clone()));
        }
        let mut dir = importer.parent().map(|p| p.to_path_buf());
        while let Some(d) = dir {
            let cand = d.join(rel(dotted));
            if cand.exists() {
                return Some((cand, dotted.join("."), Package { prefix: None, dir: d }));
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
        None
    }

    /// Load `path` (and its imports) under `key` unless it is loaded
    /// already; the key it is loaded under.
    fn load(&mut self, path: &Path, key: String, pkg: Package, from: Option<(&Path, Span)>) -> Result<String, LoadError> {
        let canon = crate::paths::canonical(path).map_err(|e| match from {
            Some((importer, span)) => LoadError::at(importer, span, format!("cannot import `{}`: {} ({})", key, path.display(), e)),
            None => LoadError { path: path.to_path_buf(), line: 0, col: 0, message: format!("cannot read: {}", e) },
        })?;
        if let Some(k) = self.done.get(&canon) {
            return Ok(k.clone());
        }
        if let Some(pos) = self.in_progress.iter().position(|p| p == &canon) {
            let chain: Vec<String> = self.in_progress[pos..]
                .iter()
                .chain(std::iter::once(&canon))
                .map(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
                .collect();
            // a module in progress is reached again by an import (`from`
            // is the importer); the entry itself, without one, at its file
            let (importer, span) = from.unwrap_or((path, Span::default()));
            return Err(LoadError::at(importer, span, format!("import cycle: {}", chain.join(" -> "))));
        }
        // a first parse to discover the imports; the module is parsed
        // again with its final file id once its dependencies are loaded
        // (its index in the final, post-order list)
        let (ast0, _) = parse_file(path, 0, self.read)?;
        self.in_progress.push(canon.clone());
        // the imports, loaded first; the module leaves `in_progress`
        // whether they load or not
        let imports = self.load_imports(path, &pkg, &ast0);
        self.in_progress.pop();
        let imports = imports?;
        if let Some(other) = self.keys.get(&key) {
            // the entry is loaded first, its key the first taken: a key
            // already taken is an import's (`from` is its importer)
            let (importer, span) = from.unwrap_or((path, Span::default()));
            return Err(LoadError::at(
                importer,
                span,
                format!("cannot import `{}`: {} and {} would be the same module", key, other.display(), canon.display()),
            ));
        }
        let file_id = self.order.len();
        let (ast, src) = parse_file(path, file_id, self.read)?;
        self.done.insert(canon.clone(), key.clone());
        self.keys.insert(key.clone(), canon);
        self.order.push(LoadedModule { path: path.to_path_buf(), key: key.clone(), imports, ast, src });
        Ok(key)
    }
}

/// The module-level bindings a module declares `private`: defined for the
/// module itself, not importable (`from m import x` / `m.x` refuse them).
fn private_names_of(m: &Module) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in &m.stmts {
        if let StmtKind::Binding { private: true, target, .. } = &s.kind {
            if let crate::ast::ExprKind::Name(n) = &target.kind {
                out.insert(n.clone());
            }
        }
    }
    out
}

/// The module-level names a module defines (what `from m import x` and
/// `m.x` may name).
pub(crate) fn exports_of(m: &Module) -> HashSet<String> {
    let mut out = HashSet::new();
    for s in &m.stmts {
        match &s.kind {
            StmtKind::FuncDef(f) => {
                out.insert(f.name.clone());
                // a `@kernel` entry point also defines its companions (the
                // WGSL source, the parameter words)
                if f.decorators.iter().any(|d| d.name == "kernel") && crate::mir_wgsl::kernel_entry(&f.ret) {
                    out.insert(format!("{}__wgsl", f.name));
                    out.insert(format!("{}__params", f.name));
                }
            }
            StmtKind::ClassDef(c) => {
                out.insert(c.name.clone());
            }
            StmtKind::EnumDef(e) => {
                out.insert(e.name.clone());
                for v in &e.variants {
                    out.insert(v.name.clone());
                }
            }
            StmtKind::TraitDef(t) => {
                out.insert(t.name.clone());
            }
            StmtKind::Binding { target, .. } => out.extend(crate::ast::target_names(target)),
            StmtKind::Extern { fns, .. } => {
                for f in fns {
                    out.insert(f.name.clone());
                }
            }
            _ => {}
        }
    }
    out
}

/// Link the program into one HIR module: every module lowered with its
/// imports resolved, concatenated in dependency order (the entry last),
/// user import statements dropped, non-entry `main`s dropped. A
/// module-level name that two modules define links under its qualified
/// name in each imported module (`shapes.Vec2`); the entry's keeps its
/// own name. A name defined once links under itself.
pub fn link(program: &Program) -> Result<HirModule, LoadError> {
    set_file_names(program.modules.iter().map(|m| m.path.to_string_lossy().to_string()).collect());
    let mut exports: HashMap<String, HashSet<String>> = HashMap::new();
    let mut public: HashMap<String, HashSet<String>> = HashMap::new();
    let mut privates: HashMap<String, HashSet<String>> = HashMap::new();
    for m in &program.modules {
        let all = exports_of(&m.ast);
        let privs = private_names_of(&m.ast);
        public.insert(m.key.clone(), all.iter().filter(|n| !privs.contains(*n)).cloned().collect());
        privates.insert(m.key.clone(), privs);
        exports.insert(m.key.clone(), all);
    }
    // the modules defining each name (a non-entry `main` is dropped)
    let mut owners: HashMap<&str, Vec<&LoadedModule>> = HashMap::new();
    for m in &program.modules {
        for name in &exports[&m.key] {
            if name != "main" {
                owners.entry(name.as_str()).or_default().push(m);
            }
        }
    }
    let mut linked: HashMap<String, HashMap<String, String>> = HashMap::new();
    // an imported module's extern functions are its own (a builtin or
    // another module's name stays free): they link qualified, and keep
    // their C symbol (codegen::extern_symbol)
    for m in program.modules.iter().filter(|m| !m.key.is_empty()) {
        for s in &m.ast.stmts {
            if let StmtKind::Extern { fns, .. } = &s.kind {
                for f in fns {
                    linked.entry(m.key.clone()).or_default().insert(f.name.clone(), format!("{}.{}", m.key, f.name));
                }
            }
        }
    }
    // a definition named like a builtin or a std name links qualified in
    // its own module (the entry's too): the others keep the builtin
    let mut builtin = crate::check::Checker::prelude_names();
    builtin.extend(crate::codegen::std_module_names());
    builtin.extend(crate::codegen::runtime_library_names().into_iter().filter(|n| n.starts_with("__")));
    // an imported module's `main` is a plain function there (only the
    // entry's runs): it links qualified
    for m in program.modules.iter().filter(|m| !m.key.is_empty()) {
        if exports[&m.key].contains("main") {
            linked.entry(m.key.clone()).or_default().insert("main".to_string(), format!("{}.main", m.key));
        }
    }
    for (name, ms) in &owners {
        if builtin.contains(*name) {
            for m in ms {
                let key = if m.key.is_empty() { "__entry__".to_string() } else { m.key.clone() };
                linked.entry(m.key.clone()).or_default().insert(name.to_string(), format!("{}.{}", key, name));
            }
            continue;
        }
        if ms.len() > 1 {
            for m in ms.iter().filter(|m| !m.key.is_empty()) {
                linked.entry(m.key.clone()).or_default().insert(name.to_string(), format!("{}.{}", m.key, name));
            }
        }
    }
    // `m.x` where a local `x` is in scope: `x` links qualified, so the
    // local cannot capture it (lowering again with the new names)
    let mut requalified: HashSet<String> = HashSet::new();
    let (doc, stmts) = loop {
        let mut captured: HashSet<String> = HashSet::new();
        // a `@kernel`'s companion `<name>__wgsl` links as the kernel does
        for m in &program.modules {
            for s in &m.ast.stmts {
                if let StmtKind::FuncDef(f) = &s.kind {
                    if f.decorators.iter().any(|d| d.name == "kernel") && crate::mir_wgsl::kernel_entry(&f.ret) {
                        let own = linked.get(&m.key).and_then(|n| n.get(&f.name)).cloned();
                        if let Some(q) = own {
                            linked.entry(m.key.clone()).or_default().insert(format!("{}__wgsl", f.name), format!("{}__wgsl", q));
                        }
                    }
                }
            }
        }
        let linked_name = |key: &str, name: &str| linked.get(key).and_then(|n| n.get(name)).cloned().unwrap_or_else(|| name.to_string());
        let mut globals = HashSet::new();
        let mut variants = HashSet::new();
        for m in &program.modules {
            for s in &m.ast.stmts {
                match &s.kind {
                    StmtKind::Binding { target, .. } => {
                        for n in crate::ast::target_names(target) {
                            globals.insert(linked_name(&m.key, &n));
                        }
                    }
                    StmtKind::EnumDef(e) => {
                        for v in &e.variants {
                            variants.insert(linked_name(&m.key, &v.name));
                        }
                    }
                    _ => {}
                }
            }
        }
        // each importable module's type aliases, their names resolved
        // as the defining module resolves them and pinned to the names
        // they link under
        let mut aliases: HashMap<String, HashMap<String, crate::ast::TypeExpr>> = HashMap::new();
        for m in program.modules.iter().filter(|m| !m.key.is_empty()) {
            let mut own = crate::ast::module_aliases(&m.ast);
            if own.is_empty() {
                continue;
            }
            // the names this module imports: bound name -> (module key, name)
            let mut from: HashMap<String, (String, String)> = HashMap::new();
            let mut mods: HashMap<String, String> = HashMap::new();
            for s in &m.ast.stmts {
                match &s.kind {
                    StmtKind::ImportFrom { path, names } if path.first().map(|p| p.as_str()) != Some("std") => {
                        let written = path.join(".");
                        let key = m.imports.get(&written).cloned().unwrap_or(written);
                        for n in names {
                            from.insert(n.alias.clone().unwrap_or_else(|| n.name.clone()), (key.clone(), n.name.clone()));
                        }
                    }
                    StmtKind::Import { path, alias } if path.first().map(|p| p.as_str()) != Some("std") => {
                        let written = path.join(".");
                        let key = m.imports.get(&written).cloned().unwrap_or(written);
                        mods.insert(alias.clone().unwrap_or_else(|| path.last().cloned().unwrap_or_default()), key);
                    }
                    _ => {}
                }
            }
            for t in own.values_mut() {
                crate::ast::map_type_names(t, &mut |n| {
                    let target = if exports[&m.key].contains(n.as_str()) {
                        Some(linked_name(&m.key, n))
                    } else if let Some((k, x)) = from.get(n.as_str()) {
                        Some(linked_name(k, x))
                    } else if let Some((a, x)) = n.split_once('.') {
                        mods.get(a).map(|k| linked_name(k, x))
                    } else {
                        None
                    };
                    if let Some(t) = target {
                        *n = format!("{}{}", crate::hir::TYPE_PIN, t);
                    }
                });
            }
            aliases.insert(m.key.clone(), own);
        }
        let mut stmts = Vec::new();
        let mut doc = None;
        let entry_index = program.modules.len().saturating_sub(1);
        for (i, m) in program.modules.iter().enumerate() {
            let ctx = ImportContext {
                exports: &exports,
                public_exports: &public,
                private_names: &privates,
                module_key: m.key.clone(),
                imports: &m.imports,
                linked: &linked,
                globals: &globals,
                variants: &variants,
                aliases: &aliases,
            };
            let (hir, shadowed) = crate::hir::lower_with_imports_shadowed(&m.ast, &ctx).map_err(|e| LoadError {
                path: m.path.clone(),
                line: e.span.map(|s| s.line).unwrap_or(0),
                col: e.span.map(|s| s.col).unwrap_or(0),
                message: e.message,
            })?;
            captured.extend(shadowed);
            if i == entry_index {
                doc = hir.doc.clone();
            }
            for s in hir.stmts {
                match &s.kind {
                    HirStmtKind::Import { path, .. } | HirStmtKind::ImportFrom { path, .. }
                        if path.first().map(|p| p.as_str()) != Some("std") =>
                    {
                        continue;
                    }
                    _ => {}
                }
                stmts.push(s);
            }
        }
        let fresh: Vec<String> = captured.into_iter().filter(|t| !requalified.contains(t)).collect();
        if fresh.is_empty() {
            break (doc, stmts);
        }
        for t in fresh {
            for m in program.modules.iter().filter(|m| !m.key.is_empty()) {
                if exports[&m.key].contains(&t) && !linked.get(&m.key).is_some_and(|n| n.contains_key(&t)) {
                    linked.entry(m.key.clone()).or_default().insert(t.clone(), format!("{}.{}", m.key, t));
                }
            }
            requalified.insert(t);
        }
    };
    // a pattern names a variant of any module's enum
    let mut out = HirModule { doc, stmts };
    let known = crate::hir::variant_names(&out);
    crate::hir::resolve_patterns(&mut out, &known);
    crate::hir::lift_static_methods(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn fresh_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pat_modules_{}_{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn links_modules_and_runs() {
        let d = fresh_dir("ok");
        write(&d, "geo.pat", "\"\"\"Geometry.\"\"\"\n\nclass P:\n    \"\"\"A point.\n\n    x: the coordinate.\n    \"\"\"\n    x: int\n\ndef dbl(n: int) -> int:\n    \"\"\"Double.\n\n    n: the number.\n    returns: 2n.\n    \"\"\"\n    return n * 2\n\nvar unit = P(1)\nprint(\"geo loaded\")\n");
        write(&d, "pkg/util.pat", "\"\"\"Util.\"\"\"\n\nfrom geo import dbl\n\ndef quad(n: int) -> int:\n    \"\"\"Quadruple.\n\n    n: the number.\n    returns: 4n.\n    \"\"\"\n    return dbl(dbl(n))\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport geo\nfrom pkg.util import quad\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(geo.dbl(3), quad(3), geo.unit.x, geo.P(7).x)\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let keys: Vec<&str> = program.modules.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, vec!["geo", "pkg.util", ""]);
        let hir = link(&program).unwrap();
        crate::check::check(&hir).unwrap();
        let mir = crate::mir::lower(&hir).unwrap();
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("{}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), "geo loaded\n6 12 1 7\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_module_sees_only_what_it_imports() {
        let d = fresh_dir("transitive");
        write(&d, "b.pat", "\"\"\"B.\"\"\"\n\ndef helper() -> int:\n    \"\"\"H.\"\"\"\n    return 1\n");
        let a = "\"\"\"A.\"\"\"\n\nfrom b import helper\n\ndef f() -> int:\n    \"\"\"F.\"\"\"\n    return helper() + 1\n\ndef g() -> int:\n    \"\"\"G.\"\"\"\n    return 2\n";
        write(&d, "a.pat", a);
        // a name `a` imports is not passed on to its importer
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nfrom a import f\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f() + helper())\n");
        let err = link(&load_program(&d.join("main.pat")).unwrap()).unwrap_err();
        assert_eq!(err.line, 7, "{}", err.message);
        assert!(err.message.contains("`helper` is not defined in this module: it is defined in `b`"), "{}", err.message);
        assert!(err.message.contains("`from b import helper`"), "{}", err.message);
        // nor is a definition of `a` the entry does not import
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nfrom a import f\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f() + g())\n");
        let err = link(&load_program(&d.join("main.pat")).unwrap()).unwrap_err();
        assert!(err.message.contains("`g` is not defined in this module"), "{}", err.message);
        // imported, or a local of the same name: linked
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nfrom a import f, g\nimport b\n\ndef main():\n    \"\"\"Run.\"\"\"\n    var helper = 3\n    print(f() + g() + b.helper() + helper)\n");
        link(&load_program(&d.join("main.pat")).unwrap()).unwrap();
    }

    #[test]
    fn cycles_and_unknown_names_are_errors() {
        let d = fresh_dir("cycle");
        write(&d, "a.pat", "\"\"\"A.\"\"\"\n\nimport b\n");
        write(&d, "b.pat", "\"\"\"B.\"\"\"\n\nimport a\n");
        let err = load_program(&d.join("a.pat")).unwrap_err();
        assert!(err.message.contains("import cycle: a.pat -> b.pat -> a.pat"), "{}", err.message);
        let d = fresh_dir("clash");
        write(&d, "x.pat", "\"\"\"X.\"\"\"\n\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport x\n\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nfrom x import f\n\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let err = link(&program).unwrap_err();
        assert!(err.message.contains("`f` is imported from `x` and defined in this module"), "{}", err.message);
        let d = fresh_dir("missing");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport nosuch\n");
        let err = load_program(&d.join("main.pat")).unwrap_err();
        assert!(err.message.contains("cannot import `nosuch`"), "{}", err.message);
        let d = fresh_dir("unknown_name");
        write(&d, "x.pat", "\"\"\"X.\"\"\"\n\ndef f():\n    \"\"\"F.\"\"\"\n    pass\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport x\n\ndef main():\n    \"\"\"Run.\"\"\"\n    x.g()\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let err = link(&program).unwrap_err();
        assert!(err.message.contains("`x` has no name `g`"), "{}", err.message);
    }

    #[test]
    fn private_bindings_are_module_local() {
        let lib = "\"\"\"Lib.\"\"\"\n\nprivate SEED: uint32 = 939820\nPUB = 7\n\ndef get() -> uint32:\n    \"\"\"Get.\"\"\"\n    return SEED\n";
        // `from lib import SEED` is refused
        let d = fresh_dir("priv_import");
        write(&d, "lib.pat", lib);
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nfrom lib import SEED\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(SEED)\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let err = link(&program).unwrap_err();
        assert!(err.message.contains("name `SEED` of module `lib` is private"), "{}", err.message);
        // `lib.SEED` is refused too
        let d = fresh_dir("priv_attr");
        write(&d, "lib.pat", lib);
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport lib\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(lib.SEED)\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let err = link(&program).unwrap_err();
        assert!(err.message.contains("name `SEED` of module `lib` is private"), "{}", err.message);
        // public names still import, and the module itself uses its private one
        let d = fresh_dir("priv_ok");
        write(&d, "lib.pat", lib);
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport lib\nfrom lib import PUB, get\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(PUB, get(), lib.PUB)\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        link(&program).unwrap();
        // `private` inside a function body is refused
        let d = fresh_dir("priv_nested");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    private x = 5\n    print(x)\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let err = link(&program).unwrap_err();
        assert!(err.message.contains("`private` is only for module-level bindings"), "{}", err.message);
    }

    /// A dependency's modules import each other from the dependency's
    /// directory, and one file is one module whatever path imports it:
    /// the program's `d.b` and `d.a`'s bare `b` are one module, the
    /// program's own `b` another.
    #[test]
    fn a_dependency_module_is_one_module_under_both_paths() {
        let d = fresh_dir("two_paths");
        write(&d, "dep/b.pat", "\"\"\"B.\"\"\"\n\ndef one() -> int:\n    \"\"\"One.\n\n    returns: 1\n    \"\"\"\n    return 1\n\nprint(\"dep b loaded\")\n");
        write(&d, "dep/a.pat", "\"\"\"A.\"\"\"\n\nimport b\n\ndef two() -> int:\n    \"\"\"Two.\n\n    returns: 2\n    \"\"\"\n    return b.one() + 1\n");
        write(&d, "app/b.pat", "\"\"\"The app's own b.\"\"\"\n\ndef one() -> int:\n    \"\"\"Ten.\n\n    returns: 10\n    \"\"\"\n    return 10\n");
        write(&d, "app/main.pat", "\"\"\"Entry.\"\"\"\n\nimport d.a\nimport d.b as db\nfrom d.b import one as dep_one\nimport b\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(a.two(), db.one(), dep_one(), b.one())\n");
        let roots = vec![("d".to_string(), d.join("dep"))];
        for order in [false, true] {
            if order {
                // `d.b` met before `d.a`'s own `import b`
                write(&d, "app/main.pat", "\"\"\"Entry.\"\"\"\n\nimport d.b as db\nimport d.a\nimport b\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(a.two(), db.one(), db.one(), b.one())\n");
            }
            let program = load_program_with_roots(&d.join("app/main.pat"), &|_| None, &roots).unwrap();
            let mut keys: Vec<&str> = program.modules.iter().map(|m| m.key.as_str()).collect();
            keys.sort();
            assert_eq!(keys, vec!["", "b", "d.a", "d.b"]);
            let hir = link(&program).unwrap();
            crate::check::check(&hir).unwrap();
            let mir = crate::mir::lower(&hir).unwrap();
            let mut interp = crate::interp::Interp::new();
            if let Err(sig) = interp.run_mir(&mir) {
                panic!("{}", interp.signal_message(&sig));
            }
            assert_eq!(interp.output(), "dep b loaded\n2 1 1 10\n");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A name two modules define links qualified in the imported one; the
    /// entry's keeps its name, and each module's uses reach its own.
    #[test]
    fn same_names_in_two_modules_link_qualified() {
        let d = fresh_dir("same_names");
        write(&d, "x.pat", "\"\"\"X.\"\"\"\n\ndef f() -> int:\n    \"\"\"F.\n\n    returns: 1\n    \"\"\"\n    return 1\n\ndef g() -> int:\n    \"\"\"G.\n\n    returns: f()\n    \"\"\"\n    return f()\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport x\n\ndef f() -> int:\n    \"\"\"F.\n\n    returns: 2\n    \"\"\"\n    return 2\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(f(), x.f(), x.g())\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let hir = link(&program).unwrap();
        let names: Vec<&str> = hir
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::FuncDef(f) => Some(f.name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["x.f", "g", "f", "main"]);
        crate::check::check(&hir).unwrap();
    }

    /// A module's own function named like a std one links qualified: the
    /// other modules' uses keep the std function.
    #[test]
    fn a_definition_named_like_a_std_function_shadows_only_its_module() {
        let d = fresh_dir("std_shadow");
        write(&d, "lib.pat", "\"\"\"Lib.\"\"\"\n\nfrom std.fs import read_file\n\ndef size(p: str) -> int:\n    \"\"\"S.\n\n    p: p.\n    returns: r.\n    \"\"\"\n    match read_file(p):\n        case Ok(t):\n            return t.byte_len()\n        case Err(e):\n            return -1\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport lib\n\ndef read_file(file_path: str) -> str:\n    \"\"\"R.\n\n    file_path: f.\n    returns: r.\n    \"\"\"\n    return file_path\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(lib.size(\"/nonexistent\"), read_file(\"x\"))\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let hir = link(&program).unwrap();
        crate::check::check(&hir).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An imported module's `main` is a plain function there; the entry's
    /// runs.
    #[test]
    fn an_imported_main_is_a_plain_function() {
        let d = fresh_dir("imported_main");
        write(&d, "lib.pat", "\"\"\"Lib.\"\"\"\n\ndef main() -> str:\n    \"\"\"M.\n\n    returns: r.\n    \"\"\"\n    return \"lib\"\n");
        write(&d, "main.pat", "\"\"\"Entry.\"\"\"\n\nimport lib\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(lib.main())\n");
        let program = load_program(&d.join("main.pat")).unwrap();
        let hir = link(&program).unwrap();
        let names: Vec<&str> = hir.stmts.iter().filter_map(|s| match &s.kind {
            HirStmtKind::FuncDef(f) => Some(f.name.as_str()),
            _ => None,
        }).collect();
        assert_eq!(names, ["lib.main", "main"]);
        crate::check::check(&hir).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
