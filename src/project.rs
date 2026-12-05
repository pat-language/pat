//! Projects (spec/tooling.md): a directory with a `pat.toml` manifest —
//! the package's name and entry file, and its path dependencies, whose
//! modules import as `<dependency>.<module>`. The manifest is a small
//! TOML subset: `[section]` headers, `key = "string"`, and inline
//! tables `key = { path = "..." }`.
//!
//! ```toml
//! [package]
//! name = "demo"
//! entry = "src/main.pat"     # default: main.pat, relative to the manifest
//! description = "..."
//!
//! [pat]
//! commit = "ffdacff..."      # the pat commit this project is built with
//!
//! [dependencies]
//! geo = { path = "../geo" }
//!
//! [native]                   # code of its own the package's externs call
//! crate = "native"           # a Rust crate's directory (holding Cargo.toml)
//! lib = "geo_native"         # its [lib] name: builds lib<lib>.a / .dylib
//! c = ["c/*.c"]              # C files (the C library: lib<lib>_c.a / .dylib)
//! include = ["c/include"]    # their header directories
//! cflags = "-O2"             # their compile flags
//! frameworks = ["AppKit"]    # macOS frameworks its static library needs
//! libs = ["dl"]              # system libraries it needs
//! fork_safe = "true"         # `pat test` may fork tests from a process that
//!                            # loaded it (default: it starts each test fresh)
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "pat.toml";

#[derive(Debug, Clone)]
pub struct Project {
    /// the directory holding `pat.toml`
    pub root: PathBuf,
    pub name: String,
    /// the entry file, relative to `root`
    pub entry: PathBuf,
    /// the `[package] description`, if any
    pub description: Option<String>,
    /// the `[pat] commit` the project is pinned to (the PAT_COMMIT file
    /// of the early days, now built into the manifest)
    pub pat_commit: Option<String>,
    /// path dependencies: name → directory (absolute)
    pub deps: Vec<(String, PathBuf)>,
    /// the `[build]` section (defaults for pat build / patc / pat run)
    pub build: BuildOpts,
    /// the `[native]` section: the package's own Rust library
    pub native: Option<Native>,
}

/// A package's native library (`[native]`): a Rust crate built with
/// cargo, C files compiled by pat, or both, each as a static library
/// (linked into compiled programs) and a shared one (loaded by `pat run`
/// and `pat test`), whose C functions the package's `extern "C"` blocks
/// declare.
#[derive(Debug, Clone, PartialEq)]
pub struct Native {
    /// the package's directory (absolute): the C library's objects go
    /// under its `target/native-c/`
    pub root: PathBuf,
    /// the crate's directory (absolute), when the package has a crate
    pub dir: Option<PathBuf>,
    /// the crate's `[lib] name` (the C library is `<lib>_c`)
    pub lib: String,
    /// the C files (absolute)
    pub c: Vec<PathBuf>,
    /// their header directories (absolute)
    pub include: Vec<PathBuf>,
    /// their compile flags
    pub cflags: Vec<String>,
    /// macOS frameworks the static library needs
    pub frameworks: Vec<String>,
    /// system libraries the static library needs
    pub libs: Vec<String>,
    /// `fork_safe`: the author's word that a process forked after the
    /// library was loaded may call it (`pat test` forks a test from the
    /// compiled file's process only for such libraries). True only when
    /// the manifest says `fork_safe = "true"`, whatever it names; any
    /// other value, or no key, is false: what a fork does not carry
    /// over (Metal's ports and threads, a window system's connection,
    /// a driver's state) is not known from the manifest.
    pub fork_safe: bool,
}

impl Native {
    /// Build the crate and the C library (each one's check makes a fresh
    /// build quick): the static libraries and the shared ones.
    pub fn build(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
        let (mut archives, mut shared) = (Vec::new(), Vec::new());
        if let Some(dir) = &self.dir {
            let (a, so) = self.build_crate(dir)?;
            archives.push(a);
            shared.push(so);
        }
        if !self.c.is_empty() {
            let (a, so) = self.build_c(None)?;
            archives.push(a);
            shared.extend(so);
        }
        Ok((archives, shared))
    }

    /// The C library's directory of objects (per target).
    fn c_dir(&self, t: Option<&crate::codegen::CrossTarget>) -> PathBuf {
        self.root.join("target").join("native-c").join(t.map(|t| t.triple.as_str()).unwrap_or("host"))
    }

    /// Compile the C files (those whose source or headers changed since
    /// their object, or all when the flags changed; in parallel) into a
    /// static library, and for the host a shared one too.
    pub fn build_c(&self, t: Option<&crate::codegen::CrossTarget>) -> Result<(PathBuf, Option<PathBuf>), String> {
        let dir = self.c_dir(t);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        let cc = t.map(|t| t.cc.to_string_lossy().to_string()).unwrap_or_else(crate::codegen::host_cc);
        let mut flags: Vec<String> = Vec::new();
        if let Some(t) = t {
            flags.push(format!("--target={}", t.triple));
            flags.push(format!("--sysroot={}", t.sysroot.display()));
        }
        flags.extend(["-O2".to_string(), "-fPIC".to_string()]);
        flags.extend(self.include.iter().map(|i| format!("-I{}", i.display())));
        flags.extend(self.cflags.iter().cloned());
        // flags changed: every object compiled again
        let stamp = dir.join("flags");
        let all = std::fs::read_to_string(&stamp).ok().as_deref() != Some(flags.join(" ").as_str());
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let mut todo = Vec::new();
        let mut objs = Vec::new();
        for src in &self.c {
            let rel = src.strip_prefix(&self.root).unwrap_or(src).to_string_lossy().replace('/', "__");
            let obj = dir.join(format!("{}.o", rel));
            let dep = dir.join(format!("{}.d", rel));
            let stale = all
                || match (mtime(&obj), std::fs::read_to_string(&dep)) {
                    (Some(o), Ok(d)) => depfile_inputs(&d).iter().any(|p| mtime(Path::new(p)).map_or(true, |m| m > o)),
                    _ => true,
                };
            if stale {
                todo.push((src.clone(), obj.clone(), dep));
            }
            objs.push(obj);
        }
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        for chunk in todo.chunks(n) {
            let handles: Vec<_> = chunk
                .iter()
                .map(|(src, obj, dep)| {
                    let mut cmd = std::process::Command::new(&cc);
                    cmd.args(&flags).arg("-MMD").arg("-MF").arg(dep).arg("-c").arg(src).arg("-o").arg(obj);
                    let src = src.clone();
                    std::thread::spawn(move || match cmd.output() {
                        Ok(o) if o.status.success() => Ok(()),
                        Ok(o) => Err(format!("compiling {} failed:\n{}", src.display(), String::from_utf8_lossy(&o.stderr))),
                        Err(e) => Err(format!("cannot run the C compiler on {}: {}", src.display(), e)),
                    })
                })
                .collect();
            for h in handles {
                h.join().map_err(|_| "a C compile thread failed".to_string())??;
            }
        }
        std::fs::write(&stamp, flags.join(" ")).map_err(|e| format!("cannot write {}: {}", stamp.display(), e))?;
        let a = dir.join(format!("lib{}_c.a", self.lib));
        let newest = objs.iter().filter_map(|o| mtime(o)).max();
        if !todo.is_empty() || mtime(&a).is_none() || newest > mtime(&a) {
            let _ = std::fs::remove_file(&a);
            let ar = t.map(|t| t.cc.with_file_name("llvm-ar")).filter(|p| p.exists()).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "ar".to_string());
            let o = std::process::Command::new(&ar).arg("rcs").arg(&a).args(&objs).output().map_err(|e| format!("cannot run {}: {}", ar, e))?;
            if !o.status.success() {
                return Err(format!("archiving {} failed:\n{}", a.display(), String::from_utf8_lossy(&o.stderr)));
            }
        }
        if t.is_some() {
            return Ok((a, None));
        }
        let so = self.c_shared_path();
        if !todo.is_empty() || mtime(&so).is_none() || newest > mtime(&so) {
            let mut cmd = std::process::Command::new(&cc);
            if cfg!(target_os = "macos") {
                cmd.args(["-dynamiclib", "-undefined", "dynamic_lookup"]);
                for f in &self.frameworks {
                    cmd.arg("-framework").arg(f);
                }
            } else {
                cmd.arg("-shared");
            }
            cmd.arg("-o").arg(&so).args(&objs);
            for l in &self.libs {
                cmd.arg(format!("-l{}", l));
            }
            let o = cmd.output().map_err(|e| format!("cannot run {}: {}", cc, e))?;
            if !o.status.success() {
                return Err(format!("linking {} failed:\n{}", so.display(), String::from_utf8_lossy(&o.stderr)));
            }
        }
        Ok((a, Some(so)))
    }

    /// The C library's shared library (the host's).
    fn c_shared_path(&self) -> PathBuf {
        self.c_dir(None).join(format!("lib{}_c.{}", self.lib, if cfg!(target_os = "macos") { "dylib" } else { "so" }))
    }

    /// Build the crate with cargo: its static and shared libraries.
    fn build_crate(&self, dir: &Path) -> Result<(PathBuf, PathBuf), String> {
        let manifest = dir.join("Cargo.toml");
        let out = std::process::Command::new("cargo")
            .args(["build", "--release", "--quiet", "--manifest-path"])
            .arg(&manifest)
            .output()
            .map_err(|e| format!("cannot run cargo to build {}: {}", manifest.display(), e))?;
        if !out.status.success() {
            return Err(format!("building the native library {} failed:\n{}", manifest.display(), String::from_utf8_lossy(&out.stderr)));
        }
        let (a, so) = self.crate_paths(dir);
        for f in [&a, &so] {
            if !f.exists() {
                return Err(format!("the native library build produced no {} (is `crate-type = [\"staticlib\", \"cdylib\"]` set?)", f.display()));
            }
        }
        Ok((a, so))
    }

    /// Build the crate and the C library for a cross target (`pat build
    /// --target`): their static libraries.
    pub fn build_for(&self, t: &crate::codegen::CrossTarget) -> Result<Vec<PathBuf>, String> {
        let mut out = Vec::new();
        if let Some(dir) = &self.dir {
            out.push(self.build_crate_for(dir, t)?);
        }
        if !self.c.is_empty() {
            out.push(self.build_c(Some(t))?.0);
        }
        Ok(out)
    }

    /// Build the crate for a cross target: `cargo build --target`, with
    /// the target's clang as the linker and as the C compiler of the
    /// crates that compile C (`cc-rs`), its sysroot. Returns the static
    /// library.
    fn build_crate_for(&self, dir: &Path, t: &crate::codegen::CrossTarget) -> Result<PathBuf, String> {
        let triple = t.rust_triple();
        let installed = std::process::Command::new("rustup")
            .args(["target", "list", "--installed"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l.trim() == triple))
            .unwrap_or(true);
        if !installed {
            return Err(format!("Rust's standard library for {} is not installed: `rustup target add {}`", triple, triple));
        }
        let manifest = dir.join("Cargo.toml");
        let up = triple.to_uppercase().replace('-', "_");
        let low = triple.replace('-', "_");
        let sysroot = t.sysroot.display().to_string();
        let c_flags = format!("--target={} --sysroot={}", t.triple, sysroot);
        let mut cmd = std::process::Command::new("cargo");
        cmd.args(["build", "--release", "--quiet", "--target", &triple, "--manifest-path"]).arg(&manifest);
        cmd.env(format!("CARGO_TARGET_{}_LINKER", up), &t.cc);
        cmd.env(
            format!("CARGO_TARGET_{}_RUSTFLAGS", up),
            format!("-C link-arg=--target={} -C link-arg=--sysroot={} -C link-arg=-fuse-ld=lld", t.triple, sysroot),
        );
        cmd.env(format!("CC_{}", low), &t.cc);
        cmd.env(format!("CFLAGS_{}", low), &c_flags);
        cmd.env(format!("CXX_{}", low), t.cc.with_file_name("clang++"));
        cmd.env(format!("CXXFLAGS_{}", low), &c_flags);
        let ar = t.cc.with_file_name("llvm-ar");
        if ar.exists() {
            cmd.env(format!("AR_{}", low), ar);
        }
        let out = cmd.output().map_err(|e| format!("cannot run cargo to build {}: {}", manifest.display(), e))?;
        if !out.status.success() {
            return Err(format!(
                "building the native library {} for {} failed:\n{}",
                manifest.display(),
                triple,
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let a = dir.join("target").join(&triple).join("release").join(format!("lib{}.a", self.lib));
        if !a.exists() {
            return Err(format!("the native library build produced no {}", a.display()));
        }
        Ok(a)
    }

    /// The linker arguments of the static library for a cross target: the
    /// archive, then the system libraries it needs (macOS frameworks only
    /// for macOS).
    pub fn link_args_for(&self, archives: &[PathBuf], t: &crate::codegen::CrossTarget) -> Vec<String> {
        let mut out: Vec<String> = archives.iter().map(|a| a.to_string_lossy().to_string()).collect();
        if t.triple.contains("-apple-") {
            for f in &self.frameworks {
                out.push("-framework".to_string());
                out.push(f.clone());
            }
        }
        for l in &self.libs {
            out.push(format!("-l{}", l));
        }
        out
    }

    /// The static and the shared libraries a build leaves (not built
    /// here: a `pat test` child loads what its parent built, since cargo
    /// replaces the files even when fresh and parallel builds would see
    /// them missing).
    pub fn paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let (mut archives, mut shared) = (Vec::new(), Vec::new());
        if let Some(dir) = &self.dir {
            let (a, so) = self.crate_paths(dir);
            archives.push(a);
            shared.push(so);
        }
        if !self.c.is_empty() {
            archives.push(self.c_dir(None).join(format!("lib{}_c.a", self.lib)));
            shared.push(self.c_shared_path());
        }
        (archives, shared)
    }

    /// The crate's static and shared library.
    fn crate_paths(&self, dir: &Path) -> (PathBuf, PathBuf) {
        let dir = dir.join("target").join("release");
        let a = dir.join(format!("lib{}.a", self.lib));
        let so = dir.join(format!("lib{}.{}", self.lib, if cfg!(target_os = "macos") { "dylib" } else { "so" }));
        (a, so)
    }

    /// The linker arguments of the static libraries: the archives, then
    /// what they need.
    pub fn link_args(&self, archives: &[PathBuf]) -> Vec<String> {
        let mut out: Vec<String> = archives.iter().map(|a| a.to_string_lossy().to_string()).collect();
        if cfg!(target_os = "macos") {
            for f in &self.frameworks {
                out.push("-framework".to_string());
                out.push(f.clone());
            }
        }
        for l in &self.libs {
            out.push(format!("-l{}", l));
        }
        out
    }
}

/// The package a dependency directory belongs to: the project in it, or
/// the one above it whose entry file is inside it (`../geo/src`, the
/// standard layout's package directory); None for a bare directory of
/// modules.
pub fn package_of(dir: &Path) -> Result<Option<Project>, ProjectError> {
    if dir.join(MANIFEST).exists() {
        return load_project(dir).map(Some);
    }
    if let Some(parent) = dir.parent() {
        if parent.join(MANIFEST).exists() {
            let p = load_project(parent)?;
            let entry = p.root.join(&p.entry);
            if entry.starts_with(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())) {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// The native libraries a project's programs need: its own and its
/// dependencies' (each package's manifest is the nearest one above its
/// directory), each once.
pub fn natives(project: &Project) -> Result<Vec<Native>, ProjectError> {
    let mut out: Vec<Native> = Vec::new();
    let mut add = |n: &Option<Native>| {
        if let Some(n) = n {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
    };
    add(&project.native);
    for (_, dir) in dependency_roots(project)? {
        if let Some(p) = package_of(&dir)? {
            add(&p.native);
        }
    }
    Ok(out)
}

/// The `[build]` section: how the project builds by default (CLI flags
/// override). `pat build` and `patc` read it; `pat run` honors the
/// overflow-check and link entries.
#[derive(Debug, Clone, Default)]
pub struct BuildOpts {
    /// `release = "true"`: the default profile is release
    pub release: bool,
    /// `no_overflow_checks = "true"`: int arithmetic wraps at 64 bits
    pub no_overflow_checks: bool,
    /// `link = ["m", "z"]`: extern C libraries to link / load
    pub link: Vec<String>,
    /// `target = "wasm"`: the wasm32-wasip1 target (default: the host)
    pub target: Option<String>,
    /// `lib = "true"`: build a cdylib/staticlib
    pub lib: bool,
    /// `pymodule = "true"`: build a CPython extension module
    pub pymodule: bool,
    /// `cflags = "..."`: extra C compiler/linker flags (like PAT_CFLAGS)
    pub cflags: Vec<String>,
}

impl BuildOpts {
    fn get_bool(m: &HashMap<String, HashMap<String, ManifestValue>>, key: &str) -> bool {
        m.get(key).and_then(|t| t.get("")).and_then(|v| match v {
            ManifestValue::Str(s) => Some(s == "true"),
            _ => None,
        }).unwrap_or(false)
    }

    fn get_str(m: &HashMap<String, HashMap<String, ManifestValue>>, key: &str) -> Option<String> {
        m.get(key).and_then(|t| t.get("")).and_then(|v| match v {
            ManifestValue::Str(s) => Some(s.clone()),
            _ => None,
        })
    }

    fn get_list(m: &HashMap<String, HashMap<String, ManifestValue>>, key: &str) -> Vec<String> {
        m.get(key).and_then(|t| t.get("")).and_then(|v| match v {
            ManifestValue::List(xs) => Some(xs.clone()),
            ManifestValue::Str(s) => Some(s.split_whitespace().map(|x| x.to_string()).collect()),
        }).unwrap_or_default()
    }
}

#[derive(Debug)]
pub struct ProjectError {
    pub path: PathBuf,
    pub message: String,
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: error: {}", self.path.display(), self.message)
    }
}

/// A manifest value: a string, or an array of strings (`link = ["m", "z"]`).
#[derive(Debug, Clone, PartialEq)]
pub enum ManifestValue {
    Str(String),
    List(Vec<String>),
}

/// Parse the manifest subset: sections of `key = value` entries, a value
/// being a string, an array of strings, or an inline table of strings.
fn parse_manifest(text: &str) -> Result<HashMap<String, HashMap<String, HashMap<String, ManifestValue>>>, String> {
    let mut out: HashMap<String, HashMap<String, HashMap<String, ManifestValue>>> = HashMap::new();
    let mut section = String::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut k = 0;
    while k < lines.len() {
        let i = k;
        k += 1;
        let first = lines[i].split('#').next().unwrap_or("").trim();
        if first.is_empty() {
            continue;
        }
        // an array over several lines: joined up to its `]`
        let mut joined = first.to_string();
        if first.contains('=') && first.split_once('=').map(|(_, v)| v.trim().starts_with('[') && !v.trim().ends_with(']')).unwrap_or(false) {
            while k < lines.len() {
                let more = lines[k].split('#').next().unwrap_or("").trim();
                k += 1;
                joined.push(' ');
                joined.push_str(more);
                if more.ends_with(']') {
                    break;
                }
            }
            if !joined.ends_with(']') {
                return Err(format!("line {}: an array without its `]`", i + 1));
            }
        }
        let line = joined.as_str();
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.trim().to_string();
            out.entry(section.clone()).or_default();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {}: expected `key = value`", i + 1));
        };
        let key = key.trim().to_string();
        let value = value.trim();
        let mut table: HashMap<String, ManifestValue> = HashMap::new();
        if let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
            for entry in inner.split(',') {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let Some((k, v)) = entry.split_once('=') else {
                    return Err(format!("line {}: expected `key = \"value\"` inside {{ }}", i + 1));
                };
                table.insert(k.trim().to_string(), ManifestValue::Str(unquote(v.trim(), i + 1)?));
            }
        } else if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            let mut items = Vec::new();
            for item in inner.split(',') {
                let item = item.trim();
                if item.is_empty() {
                    continue;
                }
                items.push(unquote(item, i + 1)?);
            }
            table.insert(String::new(), ManifestValue::List(items));
        } else {
            table.insert(String::new(), ManifestValue::Str(unquote(value, i + 1)?));
        }
        out.entry(section.clone()).or_default().insert(key, table);
    }
    Ok(out)
}

fn unquote(v: &str, line: usize) -> Result<String, String> {
    v.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .map(|s| s.to_string())
        .ok_or_else(|| format!("line {}: expected a quoted string, found `{}`", line, v))
}

/// Read the manifest in `root`.
pub fn load_project(root: &Path) -> Result<Project, ProjectError> {
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| ProjectError { path: path.clone(), message: format!("cannot read: {}", e) })?;
    let m = parse_manifest(&text).map_err(|message| ProjectError { path: path.clone(), message })?;
    let package = m.get("package").ok_or_else(|| ProjectError { path: path.clone(), message: "missing [package]".to_string() })?;
    let name = BuildOpts::get_str(package, "name")
        .ok_or_else(|| ProjectError { path: path.clone(), message: "missing `name` in [package]".to_string() })?;
    let entry = BuildOpts::get_str(package, "entry").unwrap_or_else(|| "main.pat".to_string());
    let description = BuildOpts::get_str(package, "description");
    let pat_commit = m.get("pat").and_then(|p| BuildOpts::get_str(p, "commit"));
    let mut deps = Vec::new();
    if let Some(d) = m.get("dependencies") {
        let mut names: Vec<&String> = d.keys().collect();
        names.sort();
        for dep in names {
            let t = &d[dep];
            let Some(ManifestValue::Str(p)) = t.get("path") else {
                return Err(ProjectError { path: path.clone(), message: format!("dependency `{}`: only path dependencies are supported (`{} = {{ path = \"...\" }}`)", dep, dep) });
            };
            let dir = root.join(p);
            let dir = dir.canonicalize().map_err(|e| ProjectError { path: path.clone(), message: format!("dependency `{}`: {} ({})", dep, dir.display(), e) })?;
            deps.push((dep.clone(), dir));
        }
    }
    let b = m.get("build").cloned().unwrap_or_default();
    let build = BuildOpts {
        release: BuildOpts::get_bool(&b, "release"),
        no_overflow_checks: BuildOpts::get_bool(&b, "no_overflow_checks"),
        link: BuildOpts::get_list(&b, "link"),
        target: BuildOpts::get_str(&b, "target"),
        lib: BuildOpts::get_bool(&b, "lib"),
        pymodule: BuildOpts::get_bool(&b, "pymodule"),
        cflags: BuildOpts::get_list(&b, "cflags"),
    };
    let native = match m.get("native") {
        Some(n) => {
            let lib = BuildOpts::get_str(n, "lib")
                .ok_or_else(|| ProjectError { path: path.clone(), message: "missing `lib` in [native] (the crate's [lib] name)".to_string() })?;
            let err = |message: String| ProjectError { path: path.clone(), message };
            let base = root.canonicalize().map_err(|e| err(format!("{} ({})", root.display(), e)))?;
            let c_list = BuildOpts::get_list(n, "c");
            // a crate when one is named, or by default when there are no C files
            let crate_dir = match BuildOpts::get_str(n, "crate") {
                Some(d) => Some(d),
                None if c_list.is_empty() => Some("native".to_string()),
                None => None,
            };
            let dir = match crate_dir {
                Some(d) => {
                    let dir = root.join(&d);
                    Some(dir.canonicalize().map_err(|e| err(format!("[native] crate: {} ({})", dir.display(), e)))?)
                }
                None => None,
            };
            let mut c = Vec::new();
            for pat in &c_list {
                let found = expand_c_glob(&base, pat).map_err(|m| err(format!("[native] c: {}", m)))?;
                if found.is_empty() {
                    return Err(err(format!("[native] c: no file matches {}", pat)));
                }
                c.extend(found);
            }
            let include = BuildOpts::get_list(n, "include").iter().map(|i| base.join(i)).collect();
            Some(Native {
                root: base,
                dir,
                lib,
                c,
                include,
                cflags: BuildOpts::get_list(n, "cflags"),
                frameworks: BuildOpts::get_list(n, "frameworks"),
                libs: BuildOpts::get_list(n, "libs"),
                fork_safe: BuildOpts::get_str(n, "fork_safe").as_deref() == Some("true"),
            })
        }
        None => None,
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    Ok(Project { root, name, entry: PathBuf::from(entry), description, pat_commit, deps, build, native })
}

/// The files a `[native] c` entry names: a path relative to the package,
/// whose last component may hold `*` (`c/*.c`), sorted.
fn expand_c_glob(root: &Path, pat: &str) -> Result<Vec<PathBuf>, String> {
    let full = root.join(pat);
    let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !name.contains('*') {
        return if full.is_file() { Ok(vec![full]) } else { Err(format!("no file {}", full.display())) };
    }
    let dir = full.parent().unwrap_or(root);
    let parts: Vec<&str> = name.split('*').collect();
    let matches = |s: &str| {
        let mut rest = s;
        for (i, p) in parts.iter().enumerate() {
            if i == 0 {
                match rest.strip_prefix(p) {
                    Some(r) => rest = r,
                    None => return false,
                }
            } else if i == parts.len() - 1 {
                return rest.ends_with(p) && rest.len() >= p.len();
            } else {
                match rest.find(p) {
                    Some(k) => rest = &rest[k + p.len()..],
                    None => return false,
                }
            }
        }
        true
    };
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{} ({})", dir.display(), e))?;
    let mut out: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.file_name().map(|n| matches(&n.to_string_lossy())).unwrap_or(false)).collect();
    out.sort();
    Ok(out)
}

/// The inputs a compiler's dependency file (`-MMD`) lists: the source and
/// the headers it read.
fn depfile_inputs(d: &str) -> Vec<String> {
    let body = d.split_once(": ").map(|(_, b)| b).unwrap_or("");
    body.replace("\\\n", " ").split_whitespace().filter(|w| *w != "\\").map(|w| w.to_string()).collect()
}

/// The nearest directory holding a manifest, the path's own first.
pub fn find_manifest_dir(start: &Path) -> Option<PathBuf> {
    let mut dir = if start.is_dir() { Some(start.to_path_buf()) } else { start.parent().map(|p| p.to_path_buf()) };
    while let Some(d) = dir {
        if d.join(MANIFEST).exists() {
            return Some(d);
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    None
}

/// The project a path belongs to: the nearest ancestor directory (the
/// path's own directory first) holding a manifest.
pub fn find_project(start: &Path) -> Option<Project> {
    let mut dir = if start.is_dir() { Some(start.to_path_buf()) } else { start.parent().map(|p| p.to_path_buf()) };
    while let Some(d) = dir {
        if d.join(MANIFEST).exists() {
            return load_project(&d).ok();
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    None
}

/// The import roots of a project: its dependencies and, transitively,
/// theirs (a name bound to two different directories is an error).
pub fn dependency_roots(project: &Project) -> Result<Vec<(String, PathBuf)>, ProjectError> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    let mut pending: Vec<(String, PathBuf)> = project.deps.clone();
    while let Some((name, dir)) = pending.pop() {
        if let Some((_, prev)) = roots.iter().find(|(n, _)| *n == name) {
            if prev != &dir {
                return Err(ProjectError {
                    path: project.root.join(MANIFEST),
                    message: format!("dependency `{}` resolves to both {} and {}", name, prev.display(), dir.display()),
                });
            }
            continue;
        }
        if let Some(sub) = package_of(&dir)? {
            pending.extend(sub.deps);
        }
        roots.push((name, dir));
    }
    Ok(roots)
}

/// Scaffold a project in the standard layout: `pat.toml`, the package
/// under `src/` (`src/main.pat`, the entry), a `tests/` mini-project
/// depending on `../src`, and a `.gitignore`.
pub fn new_project(dir: &Path, name: &str) -> Result<(), ProjectError> {
    if dir.exists() && dir.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(ProjectError { path: dir.to_path_buf(), message: "the directory exists and is not empty".to_string() });
    }
    std::fs::create_dir_all(dir.join("src")).map_err(|e| ProjectError { path: dir.to_path_buf(), message: e.to_string() })?;
    std::fs::create_dir_all(dir.join("tests")).map_err(|e| ProjectError { path: dir.to_path_buf(), message: e.to_string() })?;
    let write = |rel: &str, text: String| -> Result<(), ProjectError> {
        std::fs::write(dir.join(rel), text).map_err(|e| ProjectError { path: dir.join(rel), message: e.to_string() })
    };
    write(
        MANIFEST,
        format!(
            "[package]\nname = \"{}\"\nentry = \"src/main.pat\"\ndescription = \"\"\n\n# the pat commit this project is built and checked with\n# (pat warns when run with another); fill it with `git -C ../pat rev-parse HEAD`\n[pat]\n# commit = \"...\"\n\n[dependencies]\n",
            name
        ),
    )?;
    write(
        "src/main.pat",
        format!(
            "\"\"\"{}: a pat program.\"\"\"\n\ndef hello() -> str:\n    \"\"\"A greeting.\n\n    returns: it.\n    \"\"\"\n    return \"hello from {}\"\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(hello())\n",
            name, name
        ),
    )?;
    write(
        "tests/pat.toml",
        format!(
            "# the tests import the package as a program depending on it does\n[package]\nname = \"{}_tests\"\nentry = \"test_main.pat\"\n\n[dependencies]\n{} = {{ path = \"../src\" }}\n",
            name, name
        ),
    )?;
    write(
        "tests/test_main.pat",
        format!(
            "\"\"\"Tests of {}.\"\"\"\n\nfrom {}.main import hello\n\ndef test_hello():\n    \"\"\"The greeting.\"\"\"\n    assert hello() == \"hello from {}\", hello()\n",
            name, name, name
        ),
    )?;
    write(".gitignore", "target/\nbuild/\n".to_string())?;
    Ok(())
}

/// Every `.pat` file of a project (its root, recursively; `target/` and
/// hidden directories skipped), sorted.
pub fn project_files(project: &Project) -> Vec<PathBuf> {
    /// Whether git ignores a directory of the project (false outside a
    /// repository or without git).
    fn git_ignored(root: &Path, dir: &Path) -> bool {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["check-ignore", "-q"])
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    /// Whether a subdirectory with a manifest of its own is a program of
    /// its own: true unless it depends on the project's own source (as the
    /// tests' package does, `{ path = "../src" }`).
    fn other_package(dir: &Path, own: &[PathBuf]) -> bool {
        let Ok(sub) = load_project(dir) else { return true };
        !sub.deps.iter().any(|(_, d)| own.contains(&d.canonicalize().unwrap_or_else(|_| d.clone())))
    }
    fn walk(root: &Path, own: &[PathBuf], dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                // target/ and hidden directories; a directory git ignores
                // (build output, copies); another program's package
                if name == "target" || name.starts_with('.') || git_ignored(root, &p) || (p.join(MANIFEST).is_file() && other_package(&p, own)) {
                    continue;
                }
                walk(root, own, &p, out);
            } else if name.ends_with(".pat") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    // the project's own source: its root and its entry's directory
    let canon = |d: &Path| d.canonicalize().unwrap_or_else(|_| d.to_path_buf());
    let mut own = vec![canon(&project.root)];
    if let Some(parent) = project.root.join(&project.entry).parent() {
        own.push(canon(parent));
    }
    walk(&project.root, &own, &project.root, &mut out);
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pat_project_{}_{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_the_manifest_subset() {
        let m = parse_manifest("# a comment\n[package]\nname = \"demo\" # trailing\nentry = \"src/main.pat\"\n\n[dependencies]\ngeo = { path = \"../geo\" }\n").unwrap();
        assert_eq!(m["package"]["name"][""], ManifestValue::Str("demo".to_string()));
        assert_eq!(m["package"]["entry"][""], ManifestValue::Str("src/main.pat".to_string()));
        assert_eq!(m["dependencies"]["geo"]["path"], ManifestValue::Str("../geo".to_string()));
        assert!(parse_manifest("[package]\nname = demo\n").is_err());
    }

    #[test]
    fn scaffold_dependency_and_run() {
        let d = fresh_dir("deps");
        // a dependency package with a module
        let geo = d.join("geo");
        new_project(&geo, "geo").unwrap();
        std::fs::write(geo.join("src/vectors.pat"), "\"\"\"Vectors.\"\"\"\n\ndef dbl(n: int) -> int:\n    \"\"\"Double.\n\n    n: the number.\n    returns: 2n.\n    \"\"\"\n    return n * 2\n").unwrap();
        // the app depending on it
        let app = d.join("app");
        new_project(&app, "app").unwrap();
        std::fs::write(app.join(MANIFEST), "[package]\nname = \"app\"\nentry = \"src/main.pat\"\n\n[dependencies]\ngeo = { path = \"../geo/src\" }\n").unwrap();
        std::fs::write(app.join("src/main.pat"), "\"\"\"App.\"\"\"\n\nfrom geo.vectors import dbl\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(dbl(21))\n").unwrap();
        let project = find_project(&app.join("src/main.pat")).unwrap();
        assert_eq!(project.name, "app");
        assert_eq!(project.entry, PathBuf::from("src/main.pat"));
        assert_eq!(project.pat_commit, None);
        let roots = dependency_roots(&project).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].0, "geo");
        let entry = project.root.join(&project.entry);
        let program = crate::modules::load_program_with_roots(&entry, &|_| None, &roots).unwrap();
        assert_eq!(program.modules.len(), 2);
        let hir = crate::modules::link(&program).unwrap();
        crate::check::check(&hir).unwrap();
        let mir = crate::mir::lower(&hir).unwrap();
        let mut interp = crate::interp::Interp::new();
        if let Err(sig) = interp.run_mir(&mir) {
            panic!("{}", interp.signal_message(&sig));
        }
        assert_eq!(interp.output(), "42\n");
        // the scaffold's own files are found (src/main.pat, tests/test_main.pat)
        assert_eq!(project_files(&project).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn project_files_leave_out_sub_packages_and_ignored_directories() {
        let d = fresh_dir("files");
        std::fs::write(d.join("pat.toml"), "[package]\nname = \"files\"\nentry = \"main.pat\"\n").unwrap();
        std::fs::write(d.join("main.pat"), "").unwrap();
        for (dir, file) in [("tests", "test_a.pat"), ("build/fmt", "copy.pat"), ("examples/sub", "main.pat"), ("target", "t.pat")] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            std::fs::write(d.join(dir).join(file), "").unwrap();
        }
        std::fs::write(d.join("examples/sub/pat.toml"), "[package]\nname = \"sub\"\nentry = \"main.pat\"\n").unwrap();
        std::fs::write(d.join("tests/pat.toml"), "[package]\nname = \"files_tests\"\nentry = \"test_a.pat\"\n\n[dependencies]\nfiles = { path = \"..\" }\n").unwrap();
        std::fs::write(d.join(".gitignore"), "build/\n").unwrap();
        let git = std::process::Command::new("git").arg("-C").arg(&d).arg("init").arg("-q").status();
        let project = load_project(&d).unwrap();
        let names: Vec<String> = project_files(&project).iter().map(|f| f.strip_prefix(&project.root).unwrap().to_string_lossy().to_string()).collect();
        if git.map(|s| s.success()).unwrap_or(false) {
            assert_eq!(names, vec!["main.pat".to_string(), "tests/test_a.pat".to_string()]);
        } else {
            assert!(names.contains(&"main.pat".to_string()) && !names.iter().any(|n| n.starts_with("examples")));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn parses_the_build_section() {
        let d = fresh_dir("build");
        new_project(&d, "demo").unwrap();
        std::fs::write(
            d.join(MANIFEST),
            "[package]\nname = \"demo\"\n\n[build]\nrelease = \"true\"\nno_overflow_checks = \"true\"\nlink = [\"m\", \"z\"]\ntarget = \"wasm\"\ncflags = \"-g -O1\"\n",
        )
        .unwrap();
        let p = load_project(&d).unwrap();
        assert!(p.build.release);
        assert!(p.build.no_overflow_checks);
        assert_eq!(p.build.link, vec!["m".to_string(), "z".to_string()]);
        assert_eq!(p.build.target.as_deref(), Some("wasm"));
        assert_eq!(p.build.cflags, vec!["-g".to_string(), "-O1".to_string()]);
        assert!(!p.build.lib);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn parses_the_native_section_and_finds_dependencies_natives() {
        let d = fresh_dir("native");
        new_project(&d, "geo").unwrap();
        std::fs::create_dir_all(d.join("native")).unwrap();
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"geo\"\nentry = \"src/main.pat\"\n\n[native]\ncrate = \"native\"\nlib = \"geo_native\"\nframeworks = [\"AppKit\"]\nlibs = [\"objc\"]\n").unwrap();
        let p = load_project(&d).unwrap();
        let n = p.native.clone().unwrap();
        assert_eq!(n.lib, "geo_native");
        assert_eq!(n.dir, Some(d.join("native").canonicalize().unwrap()));
        assert_eq!(n.frameworks, vec!["AppKit".to_string()]);
        assert_eq!(n.libs, vec!["objc".to_string()]);
        // not fork-safe unless the manifest says `fork_safe = "true"`,
        // whatever it names
        assert!(!n.fork_safe);
        let head = "[package]\nname = \"geo\"\nentry = \"src/main.pat\"\n\n[native]\ncrate = \"native\"\nlib = \"geo_native\"\n";
        for (extra, want) in [("", false), ("fork_safe = \"true\"\n", true), ("frameworks = [\"AppKit\"]\nfork_safe = \"true\"\n", true), ("fork_safe = \"false\"\n", false), ("fork_safe = \"yes\"\n", false)] {
            std::fs::write(d.join(MANIFEST), format!("{}{}", head, extra)).unwrap();
            assert_eq!(load_project(&d).unwrap().native.unwrap().fork_safe, want, "{:?}", extra);
        }
        std::fs::write(d.join(MANIFEST), format!("{}frameworks = [\"AppKit\"]\nlibs = [\"objc\"]\n", head)).unwrap();
        let args = n.link_args(&[PathBuf::from("/x/libgeo_native.a")]);
        assert_eq!(args[0], "/x/libgeo_native.a");
        assert!(args.contains(&"-lobjc".to_string()));
        // the tests mini-project depends on ../src: the package's native
        let t = load_project(&d.join("tests")).unwrap();
        assert_eq!(natives(&t).unwrap(), vec![n]);
        // an array over several lines, a comment in it
        std::fs::create_dir_all(d.join("c")).unwrap();
        std::fs::write(d.join("c/a.c"), "").unwrap();
        std::fs::write(d.join("c/b.c"), "").unwrap();
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"geo\"\n\n[native]\nlib = \"geo\"\nc = [\n    \"c/b.c\",  # the second\n    \"c/a.c\",\n]\n").unwrap();
        let n = load_project(&d).unwrap().native.unwrap();
        assert_eq!(n.dir, None);
        assert_eq!(n.c.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>(), vec!["b.c", "a.c"]);
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"geo\"\n\n[native]\nlib = \"geo\"\nc = [\n    \"c/a.c\",\n").unwrap();
        assert!(load_project(&d).unwrap_err().message.contains("without its `]`"));
        // `lib` is required
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"geo\"\n\n[native]\ncrate = \"native\"\n").unwrap();
        assert!(load_project(&d).unwrap_err().message.contains("missing `lib`"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_src_dependency_brings_its_package_dependencies() {
        // app depends on ../web/src (the standard layout's package
        // directory); web's manifest, one level up, depends on ../json/src
        let d = fresh_dir("srcdeps");
        for p in ["app", "web/src", "json/src"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        std::fs::write(d.join("web").join(MANIFEST), "[package]\nname = \"web\"\nentry = \"src/web.pat\"\n\n[dependencies]\njson = { path = \"../json/src\" }\n").unwrap();
        std::fs::write(d.join("app").join(MANIFEST), "[package]\nname = \"app\"\n\n[dependencies]\nweb = { path = \"../web/src\" }\n").unwrap();
        let app = load_project(&d.join("app")).unwrap();
        let mut names: Vec<String> = dependency_roots(&app).unwrap().into_iter().map(|(n, _)| n).collect();
        names.sort();
        assert_eq!(names, vec!["json".to_string(), "web".to_string()]);
        // a bare directory of modules brings nothing
        assert!(package_of(&d.join("json/src")).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn parses_pat_commit_and_description() {
        let d = fresh_dir("commit");
        new_project(&d, "demo").unwrap();
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"demo\"\ndescription = \"a demo\"\n\n[pat]\ncommit = \"ffdacff4ddd381bd2e5f373fef49a73581b764e8\"\n").unwrap();
        let p = load_project(&d).unwrap();
        assert_eq!(p.description.as_deref(), Some("a demo"));
        assert_eq!(p.pat_commit.as_deref(), Some("ffdacff4ddd381bd2e5f373fef49a73581b764e8"));
        assert_eq!(p.entry, PathBuf::from("main.pat"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
