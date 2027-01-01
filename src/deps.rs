//! Git dependencies (spec/tooling.md, "Git dependencies"): a package
//! named by a git URL and a tag, a commit or a branch, fetched with the
//! system `git` into a cache shared by every project, one version of
//! each package picked over the whole graph by minimal version
//! selection, the result recorded in `pat.lock`.
//!
//! The cache (`$XDG_CACHE_HOME/pat/git`, else `~/.cache/pat/git`):
//! `db/<url>.git`, a bare clone; `src/<url>@<commit>/`, the tree of one
//! commit (written whole, then renamed; never modified after);
//! `build/<url>@<commit>/`, the native build of a package that has one.

use crate::project::{self, GitDep, GitRef, Project, ProjectError, MANIFEST};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// The lock file, beside `pat.toml`.
pub const LOCK: &str = "pat.lock";

static OFFLINE: AtomicBool = AtomicBool::new(false);

/// `--offline`: any fetch the build needs is an error.
pub fn set_offline() {
    OFFLINE.store(true, Ordering::Relaxed);
}

/// Whether fetching is refused (`--offline`, or `PAT_OFFLINE` set to
/// anything but empty or `0`).
pub fn offline() -> bool {
    OFFLINE.load(Ordering::Relaxed) || std::env::var("PAT_OFFLINE").map(|v| !v.is_empty() && v != "0").unwrap_or(false)
}

/// The git cache: `$XDG_CACHE_HOME/pat/git`, else `~/.cache/pat/git`
/// (on Windows `%LOCALAPPDATA%/pat/git`).
pub fn cache_root() -> PathBuf {
    crate::paths::user_cache_dir().join("pat").join("git")
}

// ---------------------------------------------------------------- versions

/// A semantic version (`1.2.3`, `1.0.0-rc.1`; build metadata ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
}

impl Version {
    /// `MAJOR.MINOR.PATCH[-pre][+build]`.
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.split('+').next().unwrap_or("");
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let nums: Vec<&str> = core.split('.').collect();
        if nums.len() != 3 || nums.iter().any(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let pre: Vec<String> = match pre {
            Some(p) => {
                let ids: Vec<String> = p.split('.').map(|x| x.to_string()).collect();
                if ids.iter().any(|i| i.is_empty() || !i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
                    return None;
                }
                ids
            }
            None => Vec::new(),
        };
        Some(Version { major: nums[0].parse().ok()?, minor: nums[1].parse().ok()?, patch: nums[2].parse().ok()?, pre })
    }

    /// A release tag: `v` + a semantic version.
    pub fn parse_tag(tag: &str) -> Option<Version> {
        tag.strip_prefix('v').and_then(Version::parse)
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        let c = (self.major, self.minor, self.patch).cmp(&(o.major, o.minor, o.patch));
        if c != Equal {
            return c;
        }
        // a pre-release is below its release
        match (self.pre.is_empty(), o.pre.is_empty()) {
            (true, true) => return Equal,
            (true, false) => return Greater,
            (false, true) => return Less,
            _ => {}
        }
        for (a, b) in self.pre.iter().zip(&o.pre) {
            let num = |s: &str| if s.bytes().all(|c| c.is_ascii_digit()) { s.parse::<u64>().ok() } else { None };
            let c = match (num(a), num(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => Less,
                (None, Some(_)) => Greater,
                (None, None) => a.cmp(b),
            };
            if c != Equal {
                return c;
            }
        }
        self.pre.len().cmp(&o.pre.len())
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

// ---------------------------------------------------------------- URLs

/// A dependency's source: the URL `git` is given (a relative local path
/// made absolute from `base`, the manifest's directory) and the
/// package's identity, the normalized URL (scheme, user, `.git` suffix
/// and trailing slash removed, host lowercased).
pub fn normalize(url: &str, base: &Path) -> (String, String) {
    let trim = |s: &str| -> String {
        let s = s.trim_end_matches('/');
        let s = s.strip_suffix(".git").unwrap_or(s);
        s.trim_end_matches('/').to_string()
    };
    let host_path = |rest: &str| -> String {
        // [user@]host[:port]/path
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
        trim(&format!("{}/{}", host, path.trim_start_matches('/')))
    };
    if let Some((scheme, rest)) = url.split_once("://") {
        if scheme == "file" {
            return (url.to_string(), trim(&local_id(rest)));
        }
        return (url.to_string(), host_path(rest));
    }
    // scp-like `[user@]host:path`: a colon before any slash
    if let Some((host, path)) = url.split_once(':') {
        if !host.contains('/') && host.len() > 1 && !path.starts_with("//") {
            let host = host.rsplit('@').next().unwrap_or(host).to_lowercase();
            return (url.to_string(), trim(&format!("{}/{}", host, path.trim_start_matches('/'))));
        }
    }
    // a local path
    let p = Path::new(url);
    let abs = if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
    let abs = crate::paths::canonical(&abs).unwrap_or_else(|_| lexical(&abs));
    let s = abs.to_string_lossy().to_string();
    let id = trim(&local_id(&s));
    (s, id)
}

/// The identity of a local repository: its absolute path without what
/// makes it absolute, so that it names a directory inside the cache. On
/// Windows, `C:\repos\geo` and `/C:/repos/geo` are both `C/repos/geo`.
fn local_id(path: &str) -> String {
    let path = path.trim_start_matches('/');
    if !cfg!(windows) {
        return path.to_string();
    }
    let path = path.replace('\\', "/");
    let path = path.trim_start_matches('/');
    match path.split_once(':') {
        Some((drive, rest)) if drive.len() == 1 => format!("{}/{}", drive.to_uppercase(), rest.trim_start_matches('/')),
        _ => path.to_string(),
    }
}

/// An identity as a relative path of the cache: itself, but on Windows,
/// where a file's name holds no `:` (a host's port), `_` in its place.
fn cache_name(id: &str) -> String {
    match cfg!(windows) {
        true => id.replace(':', "_"),
        false => id.to_string(),
    }
}

/// A path with `.` and `..` folded (no file system access).
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------- checks

/// The transports git may use for a dependency (`GIT_ALLOW_PROTOCOL`):
/// no `ext::` and no other remote helper, whatever a URL says.
pub const GIT_PROTOCOLS: &str = "file:git:http:https:ssh";

fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// A URL git may be given: not an option, no control character, no
/// remote helper (`<helper>::<address>`).
pub fn check_git_url(url: &str) -> Result<(), String> {
    if !plain(url) || url.split_once("://").map_or(url, |(scheme, _)| scheme).contains("::") {
        return Err(format!("`{}` is not a git URL", url));
    }
    Ok(())
}

/// A branch name git reads as a name: letters, digits, `._/-`, not
/// starting with `-`, no `..`.
pub fn check_branch(b: &str) -> Result<(), String> {
    if !plain(b) || b.contains("..") || !b.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c)) {
        return Err(format!("branch `{}` is not a branch name", b));
    }
    Ok(())
}

/// A relative path that stays where it is joined: plain components only.
fn check_inside(what: &str, p: &str) -> Result<(), String> {
    if p.chars().any(|c| c.is_control()) || p.starts_with('-') || Path::new(p).components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("{} `{}` is not a path inside its directory", what, p));
    }
    Ok(())
}

/// A lock entry checked before it is used: its commit a full hash, its
/// identity and directory paths that stay inside the cache and the
/// checkout, its URL one git may be given and one whose identity is the
/// entry's, its version well formed.
fn check_locked(p: &Locked) -> Result<(), String> {
    let bad = |why: String| Err(format!("package `{}`: {}", p.name, why));
    if !(p.commit.len() == 40 || p.commit.len() == 64) || !p.commit.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return bad(format!("commit `{}` is not a full commit hash", p.commit));
    }
    if p.url.is_empty() {
        return bad("no `url`".to_string());
    }
    if let Err(e) = check_inside("url", &p.url).and_then(|_| check_git_url(&p.git)) {
        return bad(e);
    }
    if !p.dir.is_empty() {
        if let Err(e) = check_inside("dir", &p.dir) {
            return bad(e);
        }
    }
    let (_, id) = normalize(&p.git, Path::new("/"));
    if id != p.url {
        return bad(format!("git `{}` is not the repository of `{}`", p.git, p.url));
    }
    match &p.at {
        GitRef::Tag(t) if Version::parse_tag(t).is_none() => bad(format!("version `{}` is not a release tag", t)),
        GitRef::Rev(r) if r.len() < 7 || !p.commit.starts_with(&r.to_lowercase()) => bad(format!("rev `{}` is not commit {}", r, p.commit)),
        GitRef::Branch(b) => check_branch(b).or_else(bad),
        _ => Ok(()),
    }
}

/// A lock checked against the project's requirements: every package well
/// formed, and every requirement of the project's manifests in it.
fn check_lock(lock: &Lock) -> Result<(), String> {
    for p in &lock.packages {
        check_locked(p)?;
    }
    for r in &lock.requirements {
        if !lock.packages.iter().any(|p| p.url == r.url && p.dir == r.dir) {
            return Err(format!("requirement `{}` ({}) has no package", r.name, r.url));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- the lock

/// A git requirement of the project's own manifests (its own and its
/// path dependencies'): what the lock was resolved from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LockReq {
    pub name: String,
    pub url: String,
    pub at: GitRef,
    pub dir: String,
}

/// A package of the resolved graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    /// the identity (normalized URL)
    pub url: String,
    /// the URL git fetches from
    pub git: String,
    pub at: GitRef,
    pub commit: String,
    pub dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lock {
    pub requirements: Vec<LockReq>,
    pub packages: Vec<Locked>,
}

impl Lock {
    /// The lock's text: stable (requirements and packages sorted).
    pub fn render(&self) -> String {
        let q = |s: &str| lock_quote(s);
        let mut out = String::from("# written by pat; edit pat.toml instead\n");
        let mut reqs = self.requirements.clone();
        reqs.sort();
        for r in &reqs {
            out.push_str(&format!("\n[[requirement]]\nname = {}\nurl = {}\n{} = {}\ndir = {}\n", q(&r.name), q(&r.url), r.at.key(), q(r.at.value()), q(&r.dir)));
        }
        let mut pkgs = self.packages.clone();
        pkgs.sort_by(|a, b| (&a.url, &a.dir).cmp(&(&b.url, &b.dir)));
        for p in &pkgs {
            let key = match p.at {
                GitRef::Tag(_) => "version",
                _ => p.at.key(),
            };
            out.push_str(&format!(
                "\n[[package]]\nname = {}\nurl = {}\ngit = {}\n{} = {}\ncommit = {}\ndir = {}\n",
                q(&p.name),
                q(&p.url),
                q(&p.git),
                key,
                q(p.at.value()),
                q(&p.commit),
                q(&p.dir)
            ));
        }
        out
    }

    /// Read a lock's text.
    /// Read a lock's text (as `render` writes it).
    pub fn parse(text: &str) -> Result<Lock, String> {
        let mut lock = Lock::default();
        let mut records: Vec<(String, usize, HashMap<String, String>)> = Vec::new();
        for (i, line) in crate::without_mark(text).lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(kind) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
                records.push((kind.trim().to_string(), i + 1, HashMap::new()));
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { return Err(format!("line {}: expected `key = \"value\"`", i + 1)) };
            let v = v.trim();
            let value = v.strip_prefix('"').and_then(lock_unquote);
            let Some(value) = value else { return Err(format!("line {}: expected a quoted string", i + 1)) };
            let Some(rec) = records.last_mut() else { return Err(format!("line {}: a key outside [[package]] or [[requirement]]", i + 1)) };
            rec.2.insert(k.trim().to_string(), value);
        }
        for (kind, line, m) in records {
            let get = |k: &str| m.get(k).cloned().ok_or_else(|| format!("line {}: [[{}]] without `{}`", line, kind, k));
            let at = |tag_key: &str| -> Result<GitRef, String> {
                if let Some(t) = m.get(tag_key) {
                    Ok(GitRef::Tag(t.clone()))
                } else if let Some(r) = m.get("rev") {
                    Ok(GitRef::Rev(r.clone()))
                } else if let Some(b) = m.get("branch") {
                    Ok(GitRef::Branch(b.clone()))
                } else {
                    Err(format!("line {}: [[{}]] without `{}`, `rev` or `branch`", line, kind, tag_key))
                }
            };
            match kind.as_str() {
                "requirement" => lock.requirements.push(LockReq { name: get("name")?, url: get("url")?, at: at("tag")?, dir: m.get("dir").cloned().unwrap_or_default() }),
                "package" => lock.packages.push(Locked {
                    name: get("name")?,
                    url: get("url")?,
                    git: get("git")?,
                    at: at("version")?,
                    commit: get("commit")?,
                    dir: m.get("dir").cloned().unwrap_or_default(),
                }),
                other => return Err(format!("line {}: unknown record [[{}]]", line, other)),
            }
        }
        lock.requirements.sort();
        Ok(lock)
    }
}

/// The lock of a project directory, if it has one.
pub fn read_lock(root: &Path) -> Result<Option<Lock>, ProjectError> {
    let path = root.join(LOCK);
    match std::fs::read_to_string(&path) {
        Ok(text) => match Lock::parse(&text).and_then(|l| check_lock(&l).map(|_| l)) {
            Ok(l) => Ok(Some(l)),
            Err(e) => Err(ProjectError { path, message: format!("{}; delete pat.lock and run `pat fetch` to make it again", e) }),
        },
        Err(_) => Ok(None),
    }
}

/// Write a lock (whole, then renamed) when its text changed.
/// A lock's quoted string: `\` and `"` escaped by a `\`, as TOML's.
fn lock_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A lock's quoted string read back, after its opening quote: up to the
/// closing one, `\\` and `\"` unescaped; None without a closing quote.
fn lock_unquote(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut cs = s.chars();
    while let Some(c) = cs.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(cs.next()?),
            _ => out.push(c),
        }
    }
    None
}

/// Write a file whole or not at all: a temporary beside it, renamed.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{}.{}", name, std::process::id()));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn write_lock(root: &Path, lock: &Lock) -> Result<(), ProjectError> {
    let path = root.join(LOCK);
    let text = lock.render();
    if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    write_atomically(&path, &text).map_err(|e| ProjectError { path: path.clone(), message: format!("cannot write: {}", e) })
}

// ---------------------------------------------------------------- the cache

/// A fetching session: the cache, whether fetching is allowed, the
/// repositories fetched already in this run.
pub struct Ctx {
    pub root: PathBuf,
    pub offline: bool,
    fetched: RefCell<HashSet<String>>,
}

impl Ctx {
    pub fn new() -> Ctx {
        Ctx::with(cache_root(), offline())
    }

    pub fn with(root: PathBuf, offline: bool) -> Ctx {
        Ctx { root, offline, fetched: RefCell::new(HashSet::new()) }
    }

    fn db(&self, id: &str) -> PathBuf {
        self.root.join("db").join(format!("{}.git", cache_name(id)))
    }

    /// The checked-out tree of one commit.
    pub fn checkout_path(&self, id: &str, commit: &str) -> PathBuf {
        self.root.join("src").join(format!("{}@{}", cache_name(id), commit))
    }

    fn refuse(&self, id: &str, what: &str) -> Result<(), String> {
        if self.offline {
            return Err(format!("{} must be fetched ({}), but pat is offline (--offline or PAT_OFFLINE)", id, what));
        }
        Ok(())
    }

    /// The bare clone, cloned if the cache lacks it.
    fn ensure_db(&self, id: &str, url: &str) -> Result<PathBuf, String> {
        let db = self.db(id);
        if db.is_dir() {
            return Ok(db);
        }
        self.refuse(id, "not in the cache")?;
        check_git_url(url)?;
        let parent = db.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
        let tmp = parent.join(format!(".tmp-{}-{}", std::process::id(), unique()));
        git(None, &["clone", "--bare", "--quiet", "--", url, &tmp.to_string_lossy()]).map_err(|e| format!("cannot clone {}: {}", url, e))?;
        if std::fs::rename(&tmp, &db).is_err() {
            // another build cloned it meanwhile
            let _ = std::fs::remove_dir_all(&tmp);
            if !db.is_dir() {
                return Err(format!("cannot install the clone of {} in {}", url, db.display()));
            }
        }
        self.fetched.borrow_mut().insert(id.to_string());
        Ok(db)
    }

    /// Fetch the repository's branches and tags (once a run; a moved tag
    /// is moved in the cache too).
    fn fetch(&self, id: &str, url: &str, why: &str) -> Result<bool, String> {
        if self.fetched.borrow().contains(id) {
            return Ok(false);
        }
        self.refuse(id, why)?;
        let db = self.ensure_db(id, url)?;
        if self.fetched.borrow().contains(id) {
            return Ok(true);
        }
        git(Some(&db), &["fetch", "--quiet", "--force", "--", url, "+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"]).map_err(|e| format!("cannot fetch {}: {}", url, e))?;
        self.fetched.borrow_mut().insert(id.to_string());
        Ok(true)
    }

    /// The commit a requirement names: a tag's (checked against the
    /// locked commit, if any), a rev's, a branch's tip (or its locked
    /// commit when `pin` is given).
    pub fn resolve(&self, id: &str, url: &str, at: &GitRef, pin: Option<&str>) -> Result<String, String> {
        let db = self.ensure_db(id, url)?;
        match at {
            GitRef::Tag(t) => {
                let spec = format!("refs/tags/{}", t);
                let mut c = rev_parse(&db, &spec);
                if c.is_none() || (pin.is_some() && c.as_deref() != pin) {
                    if self.fetch(id, url, &format!("tag {}", t))? {
                        c = rev_parse(&db, &spec);
                    }
                }
                let Some(c) = c else { return Err(format!("{} has no tag {}", url, t)) };
                if let Some(p) = pin {
                    if p != c {
                        return Err(format!("tag {} of {} now names commit {}, but pat.lock has {}: the tag was moved", t, id, c, p));
                    }
                }
                Ok(c)
            }
            GitRef::Rev(r) => {
                let found = |db: &Path| rev_parse(db, r).filter(|c| c.starts_with(&r.to_lowercase()));
                let c = match found(&db) {
                    Some(c) => c,
                    None => {
                        self.fetch(id, url, &format!("commit {}", r))?;
                        found(&db).ok_or_else(|| format!("{} has no commit {}", url, r))?
                    }
                };
                Ok(c)
            }
            GitRef::Branch(b) => {
                if let Some(p) = pin {
                    if rev_parse(&db, p).is_none() {
                        self.fetch(id, url, &format!("commit {} of branch {}", short(p), b))?;
                    }
                    return rev_parse(&db, p).ok_or_else(|| format!("{} has no commit {} (branch {} in pat.lock)", url, p, b));
                }
                // the tip: fetched now, unless offline (the cache's then)
                if !self.offline {
                    self.fetch(id, url, &format!("branch {}", b))?;
                }
                rev_parse(&db, &format!("refs/heads/{}", b)).ok_or_else(|| format!("{} has no branch {}", url, b))
            }
        }
    }

    /// The tree of one commit, checked out if the cache lacks it (one
    /// line printed: `fetching <name> <version> (<url>)`).
    pub fn checkout(&self, id: &str, url: &str, commit: &str, name: &str, at: &GitRef) -> Result<PathBuf, String> {
        let dst = self.checkout_path(id, commit);
        if dst.is_dir() {
            return Ok(dst);
        }
        let db = self.ensure_db(id, url)?;
        if rev_parse(&db, commit).is_none() {
            self.fetch(id, url, &format!("commit {}", short(commit)))?;
        }
        eprintln!("fetching {} {} ({})", name, at.label(commit), id);
        let parent = dst.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
        let tmp = parent.join(format!(".tmp-{}-{}", std::process::id(), unique()));
        let index = parent.join(format!(".tmp-{}-{}.index", std::process::id(), unique()));
        std::fs::create_dir_all(&tmp).map_err(|e| format!("cannot create {}: {}", tmp.display(), e))?;
        let run = || -> Result<(), String> {
            git_env(Some(&db), &["read-tree", commit], &[("GIT_INDEX_FILE", &index)])?;
            git_env(Some(&db), &["--work-tree", &tmp.to_string_lossy(), "checkout-index", "-a", "-f"], &[("GIT_INDEX_FILE", &index)])?;
            Ok(())
        };
        let r = run();
        let _ = std::fs::remove_file(&index);
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("cannot check out {} of {}: {}", commit, url, e));
        }
        if std::fs::rename(&tmp, &dst).is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
            if !dst.is_dir() {
                return Err(format!("cannot install {}", dst.display()));
            }
        }
        Ok(dst)
    }

    /// The release tags of a repository, fetched now.
    fn releases(&self, id: &str, url: &str) -> Result<Vec<(Version, String)>, String> {
        self.fetch(id, url, "its tags")?;
        let db = self.db(id);
        let out = git(Some(&db), &["tag", "--list", "v*"])?;
        Ok(out.lines().filter_map(|t| Version::parse_tag(t.trim()).map(|v| (v, t.trim().to_string()))).collect())
    }
}

fn unique() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

fn short(c: &str) -> &str {
    &c[..c.len().min(7)]
}

fn git(db: Option<&Path>, args: &[&str]) -> Result<String, String> {
    git_env(db, args, &[])
}

fn git_env(db: Option<&Path>, args: &[&str], env: &[(&str, &Path)]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    if cfg!(windows) {
        // Git for Windows writes `\r\n` in a checked-out text file: a
        // dependency's sources are its commit's, byte for byte
        cmd.args(["-c", "core.autocrlf=false", "-c", "core.eol=lf"]);
    }
    if let Some(db) = db {
        cmd.arg("--git-dir").arg(db);
    }
    cmd.args(args);
    cmd.env("GIT_ALLOW_PROTOCOL", GIT_PROTOCOLS);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().map_err(|e| format!("cannot run git: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn rev_parse(db: &Path, spec: &str) -> Option<String> {
    git(Some(db), &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", spec)]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------- the graph

/// A git requirement found in a manifest.
#[derive(Debug, Clone)]
struct Req {
    dep: GitDep,
    /// in the top-level project's own manifest
    top: bool,
    /// who requires it (for the errors)
    from: String,
}

/// The git requirements of a project's own manifests: its own, and its
/// path dependencies' packages' (transitively).
fn local_requirements(top: &Project) -> Result<Vec<Req>, ProjectError> {
    let mut out = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(top.root.clone());
    let replaced = local_path_names(top)?;
    let mut pending = vec![(top.clone(), true)];
    while let Some((p, is_top)) = pending.pop() {
        for g in p.git_deps.iter().filter(|g| !replaced.contains(&g.name)) {
            out.push(Req { dep: g.clone(), top: is_top, from: format!("`{}`", p.name) });
        }
        for (_, dir) in &p.deps {
            if let Some(sub) = project::package_of(dir)? {
                if seen.insert(sub.root.clone()) {
                    pending.push((sub, false));
                }
            }
        }
    }
    Ok(out)
}

/// The names the project's own graph (the project and its path
/// dependencies, transitively) binds by path: a git dependency of one of
/// these names is replaced, neither fetched nor locked.
fn local_path_names(top: &Project) -> Result<HashSet<String>, ProjectError> {
    let mut names = HashSet::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(top.root.clone());
    let mut pending = vec![top.clone()];
    while let Some(p) = pending.pop() {
        for (name, dir) in &p.deps {
            names.insert(name.clone());
            if let Some(sub) = project::package_of(dir)? {
                if seen.insert(sub.root.clone()) {
                    pending.push(sub);
                }
            }
        }
    }
    Ok(names)
}

/// The git requirements of a fetched package (its manifest at
/// `pkg_dir`, and its path dependencies', which stay inside its
/// repository `checkout`).
fn package_requirements(checkout: &Path, pkg_dir: &Path, from: &str) -> Result<Vec<Req>, String> {
    let checkout = crate::paths::canonical_or_same(checkout);
    if !pkg_dir.join(MANIFEST).is_file() {
        return Err(format!("{}: no {} in {}", from, MANIFEST, pkg_dir.display()));
    }
    let top = project::load_project(pkg_dir).map_err(|e| e.to_string())?;
    project::check_pat_version(&top).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(top.root.clone());
    let mut pending = vec![top];
    while let Some(p) = pending.pop() {
        for g in &p.git_deps {
            out.push(Req { dep: g.clone(), top: false, from: format!("`{}` ({})", p.name, from) });
        }
        for (name, dir) in &p.deps {
            if !dir.starts_with(&checkout) {
                return Err(format!("{}: the path dependency `{}` ({}) leaves its repository", from, name, dir.display()));
            }
            if let Some(sub) = project::package_of(dir).map_err(|e| e.to_string())? {
                if seen.insert(sub.root.clone()) {
                    pending.push(sub);
                }
            }
        }
    }
    Ok(out)
}

/// Pick the one requirement of a package the graph uses (minimal
/// version selection, the conflict rules).
fn select<'a>(id: &str, rs: &[&'a Req], commits: &HashMap<(String, GitRef, String), String>) -> Result<&'a Req, String> {
    let both = |a: &Req, b: &Req| format!("{}: {} requires {} and {} requires {}", id, a.from, a.dep.at.describe(), b.from, b.dep.at.describe());
    if let Some(a) = rs.iter().find(|r| r.dep.dir != rs[0].dep.dir) {
        return Err(format!("{}: {} names directory `{}` and {} names `{}`", id, rs[0].from, rs[0].dep.dir, a.from, a.dep.dir));
    }
    let commit = |r: &Req| commits.get(&(r.dep.id.clone(), r.dep.at.clone(), r.dep.dir.clone())).cloned().unwrap_or_default();
    // the top-level project's rev or branch wins
    let top: Vec<&&Req> = rs.iter().filter(|r| r.top && !matches!(r.dep.at, GitRef::Tag(_))).collect();
    if let Some(first) = top.first() {
        if let Some(other) = top.iter().find(|r| commit(r) != commit(first)) {
            return Err(both(first, other));
        }
        return Ok(first);
    }
    let pinned: Vec<&&Req> = rs.iter().filter(|r| !matches!(r.dep.at, GitRef::Tag(_))).collect();
    if let Some(first) = pinned.first() {
        if let Some(tag) = rs.iter().find(|r| matches!(r.dep.at, GitRef::Tag(_))) {
            return Err(format!("{}; name it with `rev` or `branch` in the project's own pat.toml to choose", both(tag, first)));
        }
        if let Some(other) = pinned.iter().find(|r| commit(r) != commit(first)) {
            return Err(format!("{}; name it with `rev` or `branch` in the project's own pat.toml to choose", both(first, other)));
        }
        return Ok(first);
    }
    // every requirement here names a tag (the pinned ones returned
    // above), each a version (checked when its manifest was read)
    let mut tagged: Vec<(&'a Req, Version)> = Vec::new();
    for &r in rs {
        match &r.dep.at {
            GitRef::Tag(t) => match Version::parse_tag(t) {
                Some(v) => tagged.push((r, v)),
                None => return Err(format!("tag `{}` of {} is not a version", t, r.dep.url)),
            },
            _ => return Err(format!("{} is not named by a tag", r.dep.url)),
        }
    }
    let Some(first) = tagged.first().cloned() else { return Err(format!("{}: no requirement", id)) };
    let mut best = first;
    for (r, v) in tagged {
        if v.major != best.1.major {
            return Err(format!("{}; two major versions of one package are two packages: give each a name", both(best.0, r)));
        }
        if v > best.1 {
            best = (r, v);
        }
    }
    Ok(best.0)
}

/// Resolve the graph: every requirement reached (each tag's, rev's,
/// branch's package fetched for its own requirements), one version a
/// package picked, the packages the picked versions reach locked. A
/// lock's commits are kept for its tags (a moved tag is an error) and
/// for its branches unless `refresh_branches`.
fn resolve_graph(ctx: &Ctx, top: &Project, old: Option<&Lock>, refresh_branches: bool) -> Result<Lock, ProjectError> {
    let err = |message: String| ProjectError { path: top.root.join(MANIFEST), message };
    let local = local_requirements(top)?;
    let replaced = local_path_names(top)?;
    let mut all: Vec<Req> = Vec::new();
    let mut queue: Vec<Req> = local.clone();
    let mut commits: HashMap<(String, GitRef, String), String> = HashMap::new();
    let mut checkouts: HashMap<String, PathBuf> = HashMap::new();
    let mut reqs_of: HashMap<(String, GitRef, String), Vec<Req>> = HashMap::new();
    let mut urls: HashMap<String, String> = HashMap::new();
    while let Some(r) = queue.pop() {
        all.push(r.clone());
        urls.entry(r.dep.id.clone()).or_insert_with(|| r.dep.url.clone());
        let key = (r.dep.id.clone(), r.dep.at.clone(), r.dep.dir.clone());
        if commits.contains_key(&key) {
            continue;
        }
        let url = urls[&r.dep.id].clone();
        let pin = old.and_then(|l| l.packages.iter().find(|p| p.url == r.dep.id && p.at == r.dep.at && p.dir == r.dep.dir)).map(|p| p.commit.clone());
        let pin = match r.dep.at {
            GitRef::Branch(_) if refresh_branches => None,
            _ => pin,
        };
        let commit = ctx.resolve(&r.dep.id, &url, &r.dep.at, pin.as_deref()).map_err(|m| err(m))?;
        let co = ctx.checkout(&r.dep.id, &url, &commit, &r.dep.name, &r.dep.at).map_err(|m| err(m))?;
        let from = format!("{} {}", r.dep.id, r.dep.at.label(&commit));
        let sub = package_requirements(&co, &co.join(&r.dep.dir), &from).map_err(|m| err(m))?;
        let sub: Vec<Req> = sub.into_iter().filter(|q| !replaced.contains(&q.dep.name)).collect();
        queue.extend(sub.iter().cloned());
        reqs_of.insert(key.clone(), sub);
        checkouts.insert(commit.clone(), co);
        commits.insert(key, commit);
    }
    // one requirement a package
    let mut by_id: BTreeMap<String, Vec<&Req>> = BTreeMap::new();
    for r in &all {
        by_id.entry(r.dep.id.clone()).or_default().push(r);
    }
    let mut chosen: HashMap<String, &Req> = HashMap::new();
    for (id, rs) in &by_id {
        chosen.insert(id.clone(), select(id, rs, &commits).map_err(|m| err(m))?);
    }
    // the packages the chosen versions reach; one name a package
    let mut packages: Vec<Locked> = Vec::new();
    let mut names: HashMap<String, (String, String)> = HashMap::new();
    let mut done: HashSet<String> = HashSet::new();
    let mut pending: Vec<Req> = local.clone();
    while let Some(r) = pending.pop() {
        match names.get(&r.dep.name) {
            Some((id, from)) if *id != r.dep.id => {
                return Err(err(format!("the name `{}` is given to {} ({}) and to {} ({})", r.dep.name, id, from, r.dep.id, r.from)));
            }
            _ => {}
        }
        if let Some((n, (_, from))) = names.iter().find(|(n, (id, _))| *id == r.dep.id && **n != r.dep.name) {
            return Err(err(format!("{} is named both `{}` ({}) and `{}` ({})", r.dep.id, n, from, r.dep.name, r.from)));
        }
        names.insert(r.dep.name.clone(), (r.dep.id.clone(), r.from.clone()));
        if !done.insert(r.dep.id.clone()) {
            continue;
        }
        let c = chosen[&r.dep.id];
        let key = (c.dep.id.clone(), c.dep.at.clone(), c.dep.dir.clone());
        packages.push(Locked {
            name: r.dep.name.clone(),
            url: c.dep.id.clone(),
            git: urls[&c.dep.id].clone(),
            at: c.dep.at.clone(),
            commit: commits[&key].clone(),
            dir: c.dep.dir.clone(),
        });
        pending.extend(reqs_of[&key].iter().cloned());
    }
    let mut requirements: Vec<LockReq> = local.iter().map(|r| LockReq { name: r.dep.name.clone(), url: r.dep.id.clone(), at: r.dep.at.clone(), dir: r.dep.dir.clone() }).collect();
    requirements.sort();
    requirements.dedup();
    packages.sort_by(|a, b| (&a.url, &a.dir).cmp(&(&b.url, &b.dir)));
    Ok(Lock { requirements, packages })
}

/// The requirements a lock is checked against: the project's own
/// manifests' git dependencies, sorted.
fn lock_requirements(top: &Project) -> Result<Vec<LockReq>, ProjectError> {
    let mut v: Vec<LockReq> = local_requirements(top)?.into_iter().map(|r| LockReq { name: r.dep.name, url: r.dep.id, at: r.dep.at, dir: r.dep.dir }).collect();
    v.sort();
    v.dedup();
    Ok(v)
}

/// Every locked package in the cache (fetched and checked out where it
/// is missing; a tag fetched again is checked against its locked commit).
fn ensure_fetched(ctx: &Ctx, root: &Path, lock: &Lock) -> Result<(), ProjectError> {
    let err = |message: String| ProjectError { path: root.join(LOCK), message };
    for p in &lock.packages {
        if ctx.checkout_path(&p.url, &p.commit).is_dir() {
            continue;
        }
        if let GitRef::Tag(_) = p.at {
            ctx.resolve(&p.url, &p.git, &p.at, Some(&p.commit)).map_err(err)?;
        }
        ctx.checkout(&p.url, &p.git, &p.commit, &p.name, &p.at).map_err(err)?;
    }
    Ok(())
}

/// Make a project's git dependencies ready for a build: resolved and
/// locked (the lock used as it is while the manifests' git requirements
/// are those it was made from), and in the cache. A project without git
/// dependencies is left as it is.
pub fn prepare(top: &Project) -> Result<(), ProjectError> {
    prepare_with(&Ctx::new(), top)
}

pub fn prepare_with(ctx: &Ctx, top: &Project) -> Result<(), ProjectError> {
    let reqs = lock_requirements(top)?;
    if reqs.is_empty() {
        return Ok(());
    }
    let old = read_lock(&top.root)?;
    let lock = match old {
        Some(l) if l.requirements == reqs => l,
        old => resolve_graph(ctx, top, old.as_ref(), false)?,
    };
    ensure_fetched(ctx, &top.root, &lock)?;
    write_lock(&top.root, &lock)
}

/// `pat update`: every branch's tip again. `pat update <name>`: the
/// dependency's tag raised in pat.toml to its newest release of the same
/// major version. Then the lock is made again. Returns what changed, a
/// line an entry.
pub fn update(ctx: &Ctx, top: &Project, name: Option<&str>) -> Result<Vec<String>, ProjectError> {
    let manifest = top.root.join(MANIFEST);
    let err = |message: String| ProjectError { path: manifest.clone(), message };
    let mut changes = Vec::new();
    let old = read_lock(&top.root)?;
    let lock = match name {
        None => resolve_graph(ctx, top, old.as_ref(), true)?,
        Some(name) => {
            let Some(g) = top.git_deps.iter().find(|g| g.name == name) else {
                return Err(err(format!("`{}` is not a git dependency of this project", name)));
            };
            let GitRef::Tag(tag) = &g.at else {
                return Err(err(format!("`{}` is not named by a tag (`pat update` alone takes the tips of the branches again)", name)));
            };
            let cur = Version::parse_tag(tag).ok_or_else(|| err(format!("`{}`'s tag `{}` is not a version", name, tag)))?;
            let newest = ctx.releases(&g.id, &g.url).map_err(|m| err(m))?.into_iter().filter(|(v, _)| v.major == cur.major && v.pre.is_empty() && *v > cur).max_by(|a, b| a.0.cmp(&b.0));
            let Some((_, newer)) = newest else {
                return Ok(vec![format!("{} {} is the newest v{} release", name, tag, cur.major)]);
            };
            let text = std::fs::read_to_string(&manifest).map_err(|e| err(format!("cannot read: {}", e)))?;
            let edited = set_tag(&text, name, &newer).ok_or_else(|| err(format!("cannot find the tag of `{}` in [dependencies]", name)))?;
            write_atomically(&manifest, &edited).map_err(|e| err(format!("cannot write: {}", e)))?;
            changes.push(format!("{} {} -> {}", name, tag, newer));
            let top = project::load_project(&top.root)?;
            resolve_graph(ctx, &top, old.as_ref(), false)?
        }
    };
    if let Some(old) = &old {
        for p in &lock.packages {
            if let Some(o) = old.packages.iter().find(|o| o.url == p.url && o.at == p.at && o.commit != p.commit) {
                changes.push(format!("{} {} {} -> {}", p.name, p.at.value(), short(&o.commit), short(&p.commit)));
            }
        }
    }
    ensure_fetched(ctx, &top.root, &lock)?;
    write_lock(&top.root, &lock)?;
    Ok(changes)
}

/// The manifest's text with the tag of dependency `name` set to `tag`.
fn set_tag(text: &str, name: &str, tag: &str) -> Option<String> {
    let mut section = String::new();
    let mut out = Vec::new();
    let mut done = false;
    for line in text.lines() {
        let t = crate::without_mark(line).trim();
        if let Some(s) = t.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s.trim().to_string();
        }
        let key = t.split('=').next().unwrap_or("").trim();
        if !done && section == "dependencies" && key == name {
            // the `tag = "..."` inside the inline table
            let mut at = 0;
            while let Some(k) = line[at..].find("tag") {
                let k = at + k;
                let before = line[..k].chars().last();
                let rest = line[k + 3..].trim_start();
                if matches!(before, Some('{') | Some(',') | Some(' ')) && rest.starts_with('=') {
                    let q1 = k + 3 + line[k + 3..].find('"')?;
                    let q2 = q1 + 1 + line[q1 + 1..].find('"')?;
                    out.push(format!("{}{}{}", &line[..q1 + 1], tag, &line[q2..]));
                    done = true;
                    break;
                }
                at = k + 3;
            }
            if done {
                continue;
            }
        }
        out.push(line.to_string());
    }
    if !done {
        return None;
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    Some(s)
}

/// The import roots a project's git dependency gives: the locked
/// package's directory in the cache, or why it is missing.
pub fn locked_package(lock: Option<&Lock>, g: &GitDep) -> Result<(PathBuf, PathBuf), String> {
    let Some(p) = lock.and_then(|l| l.packages.iter().find(|p| p.url == g.id)) else {
        return Err(format!("dependency `{}` ({}) is not in pat.lock: run `pat fetch`", g.name, g.id));
    };
    let co = Ctx::with(cache_root(), true).checkout_path(&p.url, &p.commit);
    if !co.is_dir() {
        return Err(format!("dependency `{}` ({} {}) is not fetched: run `pat fetch`", g.name, g.id, p.at.label(&p.commit)));
    }
    let co = crate::paths::canonical_or_same(&co);
    Ok((co.join(&p.dir), co))
}

/// The checkout a directory of the cache belongs to (`src/<url>@<commit>`)
/// and where its native build goes (`build/<url>@<commit>`); None for a
/// directory outside the cache.
pub fn fetched_build_dir(dir: &Path) -> Option<PathBuf> {
    let root = cache_root();
    let src = root.join("src");
    let src = crate::paths::canonical_or_same(&src);
    let rel = dir.strip_prefix(&src).ok()?;
    let mut out = PathBuf::new();
    for c in rel.components() {
        out.push(c);
        if c.as_os_str().to_string_lossy().contains('@') {
            return Some(root.join("build").join(out));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_versions_order() {
        let v = |s: &str| Version::parse_tag(s).unwrap();
        assert!(v("v0.10.0") > v("v0.9.3"));
        assert!(v("v1.0.0-rc1") < v("v1.0.0"));
        assert!(v("v1.0.0-alpha") < v("v1.0.0-alpha.1"));
        assert!(v("v1.0.0-alpha.1") < v("v1.0.0-alpha.beta"));
        assert!(v("v1.0.0-beta.2") < v("v1.0.0-beta.11"));
        assert!(v("v1.0.0-rc.1") < v("v1.0.0"));
        assert!(v("v2.0.0") > v("v1.99.99"));
        assert_eq!(v("v1.2.3+build5"), v("v1.2.3"));
        for bad in ["1.2.3", "v1.2", "v1.2.x", "v1.2.3-", "v1..3"] {
            assert!(Version::parse_tag(bad).is_none(), "{}", bad);
        }
    }

    #[test]
    fn urls_normalize() {
        let base = Path::new("/work/app");
        let id = |u: &str| normalize(u, base).1;
        assert_eq!(id("https://github.com/pat-language/patty"), "github.com/pat-language/patty");
        assert_eq!(id("https://GitHub.com/pat-language/patty.git/"), "github.com/pat-language/patty");
        assert_eq!(id("git@github.com:pat-language/patty.git"), "github.com/pat-language/patty");
        assert_eq!(id("ssh://git@GitLab.example.com/team/tools.git"), "gitlab.example.com/team/tools");
        assert_eq!(id("git@gitlab.example.com:team/tools.git"), "gitlab.example.com/team/tools");
        assert_eq!(id("/srv/repos/geo.git"), "srv/repos/geo");
        assert_eq!(id("file:///srv/repos/geo"), "srv/repos/geo");
        if cfg!(windows) {
            let base = Path::new("C:\\work\\app");
            assert_eq!(normalize("../repos/geo", base), ("C:\\work\\repos\\geo".to_string(), "C/work/repos/geo".to_string()));
            assert_eq!(id("d:\\repos\\geo.git"), "D/repos/geo");
            assert_eq!(id("file:///D:/repos/geo"), "D/repos/geo");
            assert_eq!(cache_name(&id("https://example.com:8443/team/geo")), "example.com_8443/team/geo");
        } else {
            assert_eq!(normalize("../repos/geo", base), ("/work/repos/geo".to_string(), "work/repos/geo".to_string()));
        }
    }

    fn req(name: &str, id: &str, at: GitRef, top: bool, from: &str) -> Req {
        Req { dep: GitDep { name: name.to_string(), url: id.to_string(), id: id.to_string(), at, dir: String::new() }, top, from: from.to_string() }
    }

    #[test]
    fn minimal_version_selection_and_conflicts() {
        let tag = |t: &str| GitRef::Tag(t.to_string());
        let rev = |r: &str| GitRef::Rev(r.to_string());
        let mut commits = HashMap::new();
        for (at, c) in [(tag("v0.3.0"), "c3"), (tag("v0.4.1"), "c4"), (tag("v0.10.0"), "c10"), (tag("v1.0.0"), "d1"), (rev("aaaaaaa"), "aaaaaaa1"), (rev("bbbbbbb"), "bbbbbbb1")] {
            commits.insert(("x".to_string(), at, String::new()), c.to_string());
        }
        // the highest minimum, by semantic version
        let a = req("x", "x", tag("v0.3.0"), true, "app");
        let b = req("x", "x", tag("v0.10.0"), false, "geo");
        let c = req("x", "x", tag("v0.4.1"), false, "web");
        assert_eq!(select("x", &[&a, &b, &c], &commits).unwrap().dep.at, tag("v0.10.0"));
        // another major
        let d = req("x", "x", tag("v1.0.0"), false, "web");
        assert!(select("x", &[&a, &d], &commits).unwrap_err().contains("two major versions"));
        // a tag and a rev: the top-level rev wins, else an error naming both
        let r_top = req("x", "x", rev("aaaaaaa"), true, "app");
        assert_eq!(select("x", &[&b, &r_top], &commits).unwrap().dep.at, rev("aaaaaaa"));
        let r_dep = req("x", "x", rev("aaaaaaa"), false, "geo");
        let e = select("x", &[&a, &r_dep], &commits).unwrap_err();
        assert!(e.contains("app requires tag v0.3.0") && e.contains("geo requires rev aaaaaaa"), "{}", e);
        // two revs
        let r2 = req("x", "x", rev("bbbbbbb"), false, "web");
        assert!(select("x", &[&r_dep, &r2], &commits).is_err());
        assert_eq!(select("x", &[&r_top, &r_dep, &r2], &commits).unwrap().dep.at, rev("aaaaaaa"));
        // one rev twice
        assert!(select("x", &[&r_dep, &r_dep.clone()], &commits).is_ok());
    }

    #[test]
    fn lock_round_trip() {
        let lock = Lock {
            requirements: vec![LockReq { name: "patty".into(), url: "github.com/pat-language/patty".into(), at: GitRef::Tag("v0.3.0".into()), dir: String::new() }],
            packages: vec![
                Locked { name: "tools".into(), url: "gitlab.example.com/team/tools".into(), git: "git@gitlab.example.com:team/tools.git".into(), at: GitRef::Branch("main".into()), commit: "b".repeat(40), dir: "lib".into() },
                Locked { name: "patty".into(), url: "github.com/pat-language/patty".into(), git: "https://github.com/pat-language/patty".into(), at: GitRef::Tag("v0.3.0".into()), commit: "a".repeat(40), dir: String::new() },
            ],
        };
        let text = lock.render();
        let back = Lock::parse(&text).unwrap();
        assert_eq!(back.render(), text);
        assert_eq!(back.packages.len(), 2);
        // sorted by url: patty before tools
        assert_eq!(back.packages[0].name, "patty");
        assert_eq!(back.packages[0].at, GitRef::Tag("v0.3.0".into()));
        assert_eq!(back.packages[1].at, GitRef::Branch("main".into()));
        assert!(text.contains("version = \"v0.3.0\""));
        assert!(Lock::parse("[[package]]\nurl = \"x\"\n").is_err());
        // a quote or a backslash in a value is escaped and read back
        let odd = Lock {
            requirements: vec![LockReq { name: "a\"b".into(), url: "x\\y".into(), at: GitRef::Branch("m\"n".into()), dir: String::new() }],
            packages: Vec::new(),
        };
        let back = Lock::parse(&odd.render()).unwrap();
        assert_eq!(back.requirements[0].name, "a\"b");
        assert_eq!(back.requirements[0].url, "x\\y");
        assert_eq!(back.requirements[0].at, GitRef::Branch("m\"n".into()));
        assert!(Lock::parse("[[package]]\nurl = \"x\n").is_err());
    }

    #[test]
    fn a_lock_is_checked_before_use() {
        let good = || Locked {
            name: "geo".into(),
            url: "github.com/o/geo".into(),
            git: "https://github.com/o/geo".into(),
            at: GitRef::Tag("v0.1.0".into()),
            commit: "a".repeat(40),
            dir: String::new(),
        };
        assert!(check_locked(&good()).is_ok());
        let cases: Vec<(Box<dyn Fn(&mut Locked)>, &str)> = vec![
            (Box::new(|p| p.commit = "-x".into()), "not a full commit hash"),
            (Box::new(|p| p.commit = "A".repeat(40)), "not a full commit hash"),
            (Box::new(|p| p.url = "../../x".into()), "not a path inside"),
            (Box::new(|p| p.dir = "../up".into()), "not a path inside"),
            (Box::new(|p| p.git = "--upload-pack=x".into()), "not a git URL"),
            (Box::new(|p| p.git = "ext::sh -c x".into()), "not a git URL"),
            (Box::new(|p| p.git = "https://example.org/other".into()), "is not the repository of"),
            (Box::new(|p| p.at = GitRef::Branch("-x".into())), "not a branch name"),
            (Box::new(|p| p.at = GitRef::Rev("bbbbbbb".into())), "is not commit"),
        ];
        for (edit, why) in cases {
            let mut p = good();
            edit(&mut p);
            let e = check_locked(&p).unwrap_err();
            assert!(e.contains(why), "{} (expected {})", e, why);
        }
        // a requirement without its package
        let lock = Lock { requirements: vec![LockReq { name: "geo".into(), url: "github.com/o/geo".into(), at: GitRef::Tag("v0.1.0".into()), dir: String::new() }], packages: vec![] };
        assert!(check_lock(&lock).unwrap_err().contains("has no package"));
        assert!(check_git_url("git@github.com:o/geo.git").is_ok());
        assert!(check_git_url("ssh://[::1]/r").is_ok());
        assert!(check_branch("feature/x-1.2").is_ok());
    }

    #[test]
    fn set_tag_edits_one_entry() {
        let text = "[package]\nname = \"app\"\ntag = \"no\"\n\n[dependencies]\ngeo = { git = \"x/geo-tag\", tag = \"v1.0.0\" }\npatty = { github = \"p/patty\", tag=\"v0.3.0\", dir = \"lib\" }\n";
        let out = set_tag(text, "patty", "v0.4.0").unwrap();
        assert!(out.contains("patty = { github = \"p/patty\", tag=\"v0.4.0\", dir = \"lib\" }"));
        assert!(out.contains("geo = { git = \"x/geo-tag\", tag = \"v1.0.0\" }"));
        assert!(set_tag(text, "nope", "v1.0.0").is_none());
        let marked = "\u{feff}[dependencies]\npatty = { github = \"p/patty\", tag = \"v0.3.0\" }\n";
        assert_eq!(set_tag(marked, "patty", "v0.4.0").unwrap(), marked.replace("v0.3.0", "v0.4.0"));
    }
}
