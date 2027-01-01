//! Projects (spec/tooling.md): a directory with a `pat.toml` manifest —
//! the package's name and entry file, and its dependencies (a directory,
//! or a git repository: src/deps.rs), whose modules import as
//! `<dependency>.<module>`. The manifest is a small TOML subset:
//! `[section]` headers, `key = "string"`, and inline tables
//! `key = { path = "..." }`.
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
//! version = "0.7.3"          # a package's oldest supported pat
//!
//! [dependencies]
//! geo = { path = "../geo" }
//! patty = { github = "pat-language/patty", tag = "v0.3.0" }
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
    /// the `[pat] version`: the oldest pat the package supports
    pub pat_version: Option<String>,
    /// path dependencies: name → directory (absolute)
    pub deps: Vec<(String, PathBuf)>,
    /// git dependencies (resolved through the project's pat.lock)
    pub git_deps: Vec<GitDep>,
    /// the `[build]` section (defaults for pat build / patc / pat run)
    pub build: BuildOpts,
    /// the `[native]` section: the package's own Rust library
    pub native: Option<Native>,
}

/// What a git dependency names: a release tag, a commit, a branch.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GitRef {
    Tag(String),
    Rev(String),
    Branch(String),
}

impl GitRef {
    /// The manifest's key: `tag`, `rev`, `branch`.
    pub fn key(&self) -> &'static str {
        match self {
            GitRef::Tag(_) => "tag",
            GitRef::Rev(_) => "rev",
            GitRef::Branch(_) => "branch",
        }
    }

    pub fn value(&self) -> &str {
        match self {
            GitRef::Tag(s) | GitRef::Rev(s) | GitRef::Branch(s) => s,
        }
    }

    /// `tag v0.3.0`, `rev 1700b0d`, `branch main`.
    pub fn describe(&self) -> String {
        format!("{} {}", self.key(), self.value())
    }

    /// How a fetch names the version: the tag, the commit, the branch at
    /// its commit.
    pub fn label(&self, commit: &str) -> String {
        let short = &commit[..commit.len().min(7)];
        match self {
            GitRef::Tag(t) => t.clone(),
            GitRef::Rev(_) => short.to_string(),
            GitRef::Branch(b) => format!("{}@{}", b, short),
        }
    }
}

/// A git dependency (`name = { git = "...", tag = "v1.2.0", dir = "lib" }`).
#[derive(Debug, Clone, PartialEq)]
pub struct GitDep {
    /// the name the importing project uses
    pub name: String,
    /// the URL git fetches from (a relative local path made absolute)
    pub url: String,
    /// the package's identity, the normalized URL
    pub id: String,
    pub at: GitRef,
    /// the package's directory inside the repository ("" for its root)
    pub dir: String,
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
    /// where the builds go instead of the package's own `target/`
    /// directories: a fetched package's, outside its checkout
    pub target: Option<PathBuf>,
    /// a fetched package's name: its first native build is announced
    pub fetched: Option<String>,
}

impl Native {
    /// Build the crate and the C library (each one's check makes a fresh
    /// build quick): the static libraries and the shared ones.
    pub fn build(&self) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
        #[cfg(windows)]
        if let Some(dir) = &self.dir {
            // (Rust's library for Windows is built on another C library)
            return Err(crate::interp::win::unsupported_text(&format!("a package's Rust crate (`[native] crate`, {})", dir.display())));
        }
        let _lock = self.build_lock()?;
        let (a, so) = self.paths();
        self.announce(a.iter().chain(&so).any(|p| !p.exists()));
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

    /// An exclusive lock on the build directory, held until the returned
    /// file is dropped: concurrent processes (parallel `pat test` runs
    /// sharing a fetched package's cache) build one at a time, and each
    /// checks the outputs another one's cargo may be relinking.
    fn build_lock(&self) -> Result<std::fs::File, String> {
        let dir = self.out_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
        let path = dir.join(".native-build.lock");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("cannot open {}: {}", path.display(), e))?;
        f.lock().map_err(|e| format!("cannot lock {}: {}", path.display(), e))?;
        Ok(f)
    }

    /// A fetched package's first native build (its libraries missing)
    /// prints one line: building it runs code its author wrote.
    fn announce(&self, first: bool) {
        let Some(name) = &self.fetched else { return };
        if !first {
            return;
        }
        let mut what = Vec::new();
        if let Some(dir) = &self.dir {
            let rel = dir.strip_prefix(&self.root).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| dir.display().to_string());
            what.push(format!("Rust crate {}/", rel));
        }
        if !self.c.is_empty() {
            what.push(format!("{} C file(s)", self.c.len()));
        }
        eprintln!("building native code of {} ({})", name, what.join(", "));
    }

    /// Where the builds go: the package's `target/`, or a fetched
    /// package's build directory.
    fn out_dir(&self) -> PathBuf {
        self.target.clone().unwrap_or_else(|| self.root.join("target"))
    }

    /// The crate's cargo target directory.
    fn cargo_dir(&self, dir: &Path) -> PathBuf {
        match &self.target {
            Some(t) => t.join("cargo"),
            None => dir.join("target"),
        }
    }

    /// The C library's directory of objects (per target).
    fn c_dir(&self, t: Option<&crate::codegen::CrossTarget>) -> PathBuf {
        self.out_dir().join("native-c").join(t.map(|t| t.triple.as_str()).unwrap_or("host"))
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
            flags.push(format!("--target={}", t.cc_triple()));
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
            // the source's path made one name, `%` and `/` (Windows's `\` and
            // `:`) escaped: two sources never share an object (`a/b.c` and
            // `a__b.c`)
            let rel = src.strip_prefix(&self.root).unwrap_or(src).to_string_lossy().replace('%', "%25").replace(['/', '\\'], "%2F").replace(':', "%3A");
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
            let ar = t.map(|t| t.cc.with_file_name("llvm-ar")).filter(|p| p.exists()).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(crate::codegen::host_ar);
            let mut args = vec!["rcs".to_string(), a.display().to_string()];
            args.extend(objs.iter().map(|o| o.display().to_string()));
            let mut cmd = std::process::Command::new(&ar);
            let _file = crate::codegen::add_args(&mut cmd, &args)?;
            let o = cmd.output().map_err(|e| format!("cannot run {}: {}", ar, e))?;
            if !o.status.success() {
                return Err(format!("archiving {} failed:\n{}", a.display(), String::from_utf8_lossy(&o.stderr)));
            }
        }
        if t.is_some() {
            return Ok((a, None));
        }
        let so = self.c_shared_path();
        if !todo.is_empty() || mtime(&so).is_none() || newest > mtime(&so) {
            let mut args: Vec<String> = Vec::new();
            if cfg!(target_os = "macos") {
                args.extend(["-dynamiclib", "-undefined", "dynamic_lookup"].map(String::from));
                for f in &self.frameworks {
                    args.extend(["-framework".to_string(), f.clone()]);
                }
            } else {
                args.push("-shared".to_string());
            }
            if cfg!(windows) {
                // (of the compiler's libraries, none stays beside the DLL)
                args.push("-static".to_string());
            }
            args.extend(["-o".to_string(), so.display().to_string()]);
            args.extend(objs.iter().map(|o| o.display().to_string()));
            args.extend(self.libs.iter().map(|l| format!("-l{}", l)));
            let mut cmd = std::process::Command::new(&cc);
            let _file = crate::codegen::add_args(&mut cmd, &args)?;
            let o = cmd.output().map_err(|e| format!("cannot run {}: {}", cc, e))?;
            if !o.status.success() {
                return Err(format!("linking {} failed:\n{}", so.display(), String::from_utf8_lossy(&o.stderr)));
            }
        }
        Ok((a, Some(so)))
    }

    /// The C library's shared library (the host's).
    fn c_shared_path(&self) -> PathBuf {
        self.c_dir(None).join(format!("lib{}_c.{}", self.lib, if cfg!(target_os = "macos") { "dylib" } else if cfg!(windows) { "dll" } else { "so" }))
    }

    /// Build the crate with cargo: its static and shared libraries.
    fn build_crate(&self, dir: &Path) -> Result<(PathBuf, PathBuf), String> {
        let manifest = dir.join("Cargo.toml");
        let mut cmd = std::process::Command::new("cargo");
        cmd.args(["build", "--release", "--quiet", "--manifest-path"]).arg(&manifest);
        if self.target.is_some() {
            cmd.arg("--target-dir").arg(self.cargo_dir(dir));
        }
        let out = cmd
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
        let _lock = self.build_lock()?;
        self.announce(!self.c_dir(Some(t)).exists() && self.dir.as_ref().map_or(true, |d| !self.cargo_dir(d).join(t.rust_triple()).exists()));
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
        let c_flags = format!("--target={} --sysroot={}", t.cc_triple(), sysroot);
        let mut cmd = std::process::Command::new("cargo");
        cmd.args(["build", "--release", "--quiet", "--target", &triple, "--manifest-path"]).arg(&manifest);
        if self.target.is_some() {
            cmd.arg("--target-dir").arg(self.cargo_dir(dir));
        }
        cmd.env(format!("CARGO_TARGET_{}_LINKER", up), &t.cc);
        cmd.env(
            format!("CARGO_TARGET_{}_RUSTFLAGS", up),
            format!("-C link-arg=--target={} -C link-arg=--sysroot={} -C link-arg=-fuse-ld=lld", t.cc_triple(), sysroot),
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
        let a = self.cargo_dir(dir).join(&triple).join("release").join(format!("lib{}.a", self.lib));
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
        let dir = self.cargo_dir(dir).join("release");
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
            if entry.starts_with(crate::paths::canonical_or_same(dir)) {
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
            // a fetched package builds outside its checkout, and says so
            let native = p.native.map(|mut n| {
                if let Some(t) = crate::deps::fetched_build_dir(&n.root) {
                    n.target = Some(t);
                    n.fetched = Some(p.name.clone());
                }
                n
            });
            add(&native);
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
    /// `web = "true"` (with `target = "wasm"`): link a browser-callable
    /// module (the program's `export def`s plus malloc/free are exported,
    /// undefined symbols become `env` imports)
    pub web: bool,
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
    let lines: Vec<&str> = crate::without_mark(text).lines().collect();
    let mut k = 0;
    while k < lines.len() {
        let i = k;
        k += 1;
        let first = strip_comment(lines[i]).trim();
        if first.is_empty() {
            continue;
        }
        // an array over several lines: joined up to its `]`
        let mut joined = first.to_string();
        if first.contains('=') && first.split_once('=').map(|(_, v)| v.trim().starts_with('[') && !v.trim().ends_with(']')).unwrap_or(false) {
            while k < lines.len() {
                let more = strip_comment(lines[k]).trim();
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
            for entry in split_unquoted(inner, ',') {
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
            for item in split_unquoted(inner, ',') {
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

/// A line without its comment: from the first `#` outside a quoted
/// string (`description = "a # b"` keeps its `#`).
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// The parts of a text between the separators outside quoted strings
/// (`{ path = "a,b" }` is one entry).
fn split_unquoted(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == sep && !quoted {
            out.push(&text[start..i]);
            start = i + c.len_utf8();
        }
    }
    out.push(&text[start..]);
    out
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
    let pat_version = m.get("pat").and_then(|p| BuildOpts::get_str(p, "version"));
    if let Some(v) = &pat_version {
        if crate::deps::Version::parse(v).is_none() {
            return Err(ProjectError { path: path.clone(), message: format!("[pat] version `{}` is not a version (0.7.3)", v) });
        }
    }
    let mut deps = Vec::new();
    let mut git_deps = Vec::new();
    if let Some(d) = m.get("dependencies") {
        let mut names: Vec<&String> = d.keys().collect();
        names.sort();
        for dep in names {
            let t = &d[dep];
            let get = |k: &str| match t.get(k) {
                Some(ManifestValue::Str(s)) => Some(s.clone()),
                _ => None,
            };
            let err = |m: String| ProjectError { path: path.clone(), message: format!("dependency `{}`: {}", dep, m) };
            let sources: Vec<&str> = ["path", "git", "github"].into_iter().filter(|k| get(k).is_some()).collect();
            let versions: Vec<&str> = ["tag", "rev", "branch"].into_iter().filter(|k| get(k).is_some()).collect();
            match sources.as_slice() {
                ["path"] => {
                    if let Some(k) = versions.first().copied().or(get("dir").map(|_| "dir")) {
                        return Err(err(format!("`{}` goes with `git` or `github`, not `path`", k)));
                    }
                    let dir = root.join(get("path").unwrap());
                    let dir = crate::paths::canonical(&dir).map_err(|e| err(format!("{} ({})", dir.display(), e)))?;
                    deps.push((dep.clone(), dir));
                }
                [src] => {
                    let url = match *src {
                        "github" => format!("https://github.com/{}", get("github").unwrap().trim_matches('/')),
                        _ => get("git").unwrap(),
                    };
                    // git would read a leading `-` as an option (`--upload-pack=...`)
                    crate::deps::check_git_url(url.trim()).map_err(err)?;
                    let at = match versions.as_slice() {
                        ["tag"] => {
                            let tag = get("tag").unwrap();
                            if crate::deps::Version::parse_tag(&tag).is_none() {
                                return Err(err(format!("tag `{}` is not `v` and a semantic version (v1.2.0)", tag)));
                            }
                            GitRef::Tag(tag)
                        }
                        ["rev"] => {
                            let rev = get("rev").unwrap();
                            if rev.len() < 7 || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
                                return Err(err(format!("rev `{}` is not a commit (at least 7 hex digits)", rev)));
                            }
                            GitRef::Rev(rev.to_lowercase())
                        }
                        ["branch"] => {
                            let b = get("branch").unwrap();
                            crate::deps::check_branch(&b).map_err(err)?;
                            GitRef::Branch(b)
                        }
                        [] => return Err(err("give its version: `tag`, `rev` or `branch`".to_string())),
                        _ => return Err(err(format!("give one of `tag`, `rev`, `branch`, not {}", versions.join(" and ")))),
                    };
                    let dir = get("dir").unwrap_or_default().trim_matches('/').to_string();
                    if Path::new(&dir).components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                        return Err(err(format!("dir `{}` must be a path inside the repository", dir)));
                    }
                    let base = crate::paths::canonical_or_same(root);
                    let (url, id) = crate::deps::normalize(&url, &base);
                    git_deps.push(GitDep { name: dep.clone(), url, id, at, dir });
                }
                [] => return Err(err(format!("give its source: `{} = {{ path = \"...\" }}`, or `git` or `github` with a `tag`, `rev` or `branch`", dep))),
                _ => return Err(err(format!("give one source, not {}", sources.join(" and ")))),
            }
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
        web: BuildOpts::get_bool(&b, "web"),
        cflags: BuildOpts::get_list(&b, "cflags"),
    };
    let native = match m.get("native") {
        Some(n) => {
            let lib = BuildOpts::get_str(n, "lib")
                .ok_or_else(|| ProjectError { path: path.clone(), message: "missing `lib` in [native] (the crate's [lib] name)".to_string() })?;
            let err = |message: String| ProjectError { path: path.clone(), message };
            let base = crate::paths::canonical(root).map_err(|e| err(format!("{} ({})", root.display(), e)))?;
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
                    Some(crate::paths::canonical(&dir).map_err(|e| err(format!("[native] crate: {} ({})", dir.display(), e)))?)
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
                target: None,
                fetched: None,
            })
        }
        None => None,
    };
    let root = crate::paths::canonical_or_same(root);
    Ok(Project { root, name, entry: PathBuf::from(entry), description, pat_commit, pat_version, deps, git_deps, build, native })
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
/// the headers it read (`\ ` is a space in a name; a `\` at a line's end
/// goes on with the next).
fn depfile_inputs(d: &str) -> Vec<String> {
    let body = d.split_once(": ").map(|(_, b)| b).unwrap_or("");
    let one_line = body.replace("\\\r\n", " ").replace("\\\n", " ").replace("\\ ", "\0");
    one_line.split_whitespace().filter(|w| *w != "\\").map(|w| w.replace('\0', " ")).collect()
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
/// path's own directory first) holding a manifest; Ok(None) when there
/// is none, Err when that manifest does not load (the program is not
/// built without the project it belongs to).
pub fn find_project(start: &Path) -> Result<Option<Project>, ProjectError> {
    match find_manifest_dir(start) {
        Some(d) => load_project(&d).map(Some),
        None => Ok(None),
    }
}

/// A package's `[pat] version` against this pat's: an older pat is an
/// error naming both.
pub fn check_pat_version(p: &Project) -> Result<(), ProjectError> {
    let Some(want) = &p.pat_version else { return Ok(()) };
    let have = env!("CARGO_PKG_VERSION");
    match (crate::deps::Version::parse(want), crate::deps::Version::parse(have)) {
        (Some(w), Some(h)) if h < w => Err(ProjectError {
            path: p.root.join(MANIFEST),
            message: format!("package `{}` needs pat {} or newer; this pat is {}", p.name, want, have),
        }),
        _ => Ok(()),
    }
}

/// The import roots of a project: its dependencies and, transitively,
/// theirs (a name bound to two different directories is an error; a
/// path dependency of the project or of its path dependencies replaces
/// a git dependency of the same name anywhere in the graph). A
/// git dependency is the package pat.lock names, in the cache; one
/// missing from the lock or the cache is an error saying to fetch it.
pub fn dependency_roots(project: &Project) -> Result<Vec<(String, PathBuf)>, ProjectError> {
    let (roots, missing) = dependency_roots_lenient(project)?;
    if let Some((_, message)) = missing.into_iter().next() {
        return Err(ProjectError { path: project.root.join(MANIFEST), message });
    }
    Ok(roots)
}

/// The import roots, and the git dependencies the cache lacks (name,
/// message) instead of an error: the language server reports each on
/// its import.
pub fn dependency_roots_lenient(project: &Project) -> Result<(Vec<(String, PathBuf)>, Vec<(String, String)>), ProjectError> {
    dependency_roots_locked(project, None)
}

/// The import roots and the missing git dependencies, with the git
/// dependencies taken from `lock` instead of the project's pat.lock
/// (`pat audit --diff` reads an older lock).
pub fn dependency_roots_locked(
    project: &Project,
    with_lock: Option<crate::deps::Lock>,
) -> Result<(Vec<(String, PathBuf)>, Vec<(String, String)>), ProjectError> {
    check_pat_version(project)?;
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    let mut missing: Vec<(String, String)> = Vec::new();
    // a path dependency, with the fetched repository it must stay in
    let mut pending: Vec<(String, PathBuf, Option<PathBuf>)> = project.deps.iter().map(|(n, d)| (n.clone(), d.clone(), None)).collect();
    let mut git_pending: Vec<GitDep> = project.git_deps.clone();
    let mut lock: Option<Option<crate::deps::Lock>> = with_lock.map(Some);
    // the names the project's own graph binds by path (all bound before
    // the first git dependency is looked at)
    let mut local: std::collections::HashSet<String> = std::collections::HashSet::new();
    let bound = |roots: &Vec<(String, PathBuf)>, name: &str, dir: &Path| -> Result<bool, ProjectError> {
        match roots.iter().find(|(n, _)| n == name) {
            Some((_, prev)) if prev != dir => Err(ProjectError {
                path: project.root.join(MANIFEST),
                message: format!("dependency `{}` resolves to both {} and {}", name, prev.display(), dir.display()),
            }),
            Some(_) => Ok(true),
            None => Ok(false),
        }
    };
    loop {
        if let Some((name, dir, repo)) = pending.pop() {
            if let Some(repo) = &repo {
                if !dir.starts_with(repo) {
                    return Err(ProjectError {
                        path: repo.join(MANIFEST),
                        message: format!("the path dependency `{}` ({}) leaves its repository", name, dir.display()),
                    });
                }
            }
            if bound(&roots, &name, &dir)? {
                continue;
            }
            if repo.is_none() {
                local.insert(name.clone());
            }
            if let Some(sub) = package_of(&dir)? {
                check_pat_version(&sub)?;
                pending.extend(sub.deps.into_iter().map(|(n, d)| (n, d, repo.clone())));
                git_pending.extend(sub.git_deps);
            }
            roots.push((name, dir));
        } else if let Some(g) = git_pending.pop() {
            // a path dependency of the project's own graph replaces it
            if missing.iter().any(|(n, _)| *n == g.name) || local.contains(&g.name) {
                continue;
            }
            let lock = match &lock {
                Some(l) => l,
                None => lock.insert(crate::deps::read_lock(&project.root)?),
            };
            let (pkg, checkout) = match crate::deps::locked_package(lock.as_ref(), &g) {
                Ok(found) => found,
                Err(message) => {
                    missing.push((g.name.clone(), message));
                    continue;
                }
            };
            let sub = load_project(&pkg)?;
            // the import root: the directory of the package's entry
            let dir = sub.root.join(&sub.entry).parent().map(|d| d.to_path_buf()).unwrap_or_else(|| sub.root.clone());
            let dir = crate::paths::canonical_or_same(&dir);
            if bound(&roots, &g.name, &dir)? {
                continue;
            }
            check_pat_version(&sub)?;
            pending.extend(sub.deps.into_iter().map(|(n, d)| (n, d, Some(checkout.clone()))));
            git_pending.extend(sub.git_deps);
            roots.push((g.name, dir));
        } else {
            break;
        }
    }
    Ok((roots, missing))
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
        !sub.deps.iter().any(|(_, d)| own.contains(&crate::paths::canonical_or_same(d)))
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
    let canon = |d: &Path| crate::paths::canonical_or_same(d);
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
        // a `#` or a `,` inside a quoted string is the string's
        let m = parse_manifest("[package]\nname = \"demo\"\ndescription = \"a # b\" # the comment\n[dependencies]\ngeo = { path = \"a,b\", dir = \"x#y\" }\n[build]\nlink = [\"m,1\", # first\n  \"z#2\"]\n").unwrap();
        assert_eq!(m["package"]["description"][""], ManifestValue::Str("a # b".to_string()));
        assert_eq!(m["dependencies"]["geo"]["path"], ManifestValue::Str("a,b".to_string()));
        assert_eq!(m["dependencies"]["geo"]["dir"], ManifestValue::Str("x#y".to_string()));
        assert_eq!(m["build"]["link"][""], ManifestValue::List(vec!["m,1".to_string(), "z#2".to_string()]));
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
        let project = find_project(&app.join("src/main.pat")).unwrap().unwrap();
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
        let names: Vec<String> = project_files(&project).iter().map(|f| f.strip_prefix(&project.root).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")).collect();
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
        assert_eq!(n.dir, Some(crate::paths::canonical(&d.join("native")).unwrap()));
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
    fn parses_git_dependencies_and_the_pat_version() {
        let d = fresh_dir("gitdeps");
        let head = "[package]\nname = \"app\"\n\n[pat]\nversion = \"0.1.0\"\n\n[dependencies]\n";
        std::fs::write(d.join(MANIFEST), format!("{}patty = {{ github = \"pat-language/patty\", tag = \"v0.3.0\" }}\ngeo = {{ git = \"git@GitLab.example.com:team/geo.git\", rev = \"1700B0D\", dir = \"lib/\" }}\n", head)).unwrap();
        let p = load_project(&d).unwrap();
        assert_eq!(p.pat_version.as_deref(), Some("0.1.0"));
        assert!(check_pat_version(&p).is_ok());
        let patty = p.git_deps.iter().find(|g| g.name == "patty").unwrap();
        assert_eq!(patty.url, "https://github.com/pat-language/patty");
        assert_eq!(patty.id, "github.com/pat-language/patty");
        assert_eq!(patty.at, GitRef::Tag("v0.3.0".to_string()));
        let geo = p.git_deps.iter().find(|g| g.name == "geo").unwrap();
        assert_eq!((geo.id.as_str(), &geo.at, geo.dir.as_str()), ("gitlab.example.com/team/geo", &GitRef::Rev("1700b0d".to_string()), "lib"));
        for (dep, want) in [
            ("x = { git = \"u\", tag = \"v1.0.0\", branch = \"main\" }", "one of"),
            ("x = { git = \"u\" }", "give its version"),
            ("x = { git = \"u\", tag = \"1.0.0\" }", "semantic version"),
            ("x = { git = \"--upload-pack=touch x\", tag = \"v1.0.0\" }", "is not a git URL"),
            ("x = { git = \"u\", rev = \"abc\" }", "at least 7"),
            ("x = { git = \"u\", tag = \"v1.0.0\", dir = \"../up\" }", "inside the repository"),
            ("x = { path = \".\", tag = \"v1.0.0\" }", "goes with"),
            ("x = { tag = \"v1.0.0\" }", "give its source"),
        ] {
            std::fs::write(d.join(MANIFEST), format!("{}{}\n", head, dep)).unwrap();
            let e = load_project(&d).unwrap_err().message;
            assert!(e.contains(want), "{}: {}", dep, e);
        }
        // a newer pat than this one
        std::fs::write(d.join(MANIFEST), "[package]\nname = \"app\"\n\n[pat]\nversion = \"999.0.0\"\n").unwrap();
        let e = check_pat_version(&load_project(&d).unwrap()).unwrap_err().message;
        assert!(e.contains("needs pat 999.0.0 or newer; this pat is"), "{}", e);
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
