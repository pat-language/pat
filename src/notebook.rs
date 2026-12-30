//! The notebook engine: a notebook is a list of cells, each a
//! transformation of the state (the named values the cells bind, and
//! their definitions). Cells run on the JIT session (`JitSession`); the
//! engine keeps, after each cell, the values it bound or changed, so an
//! edit runs the edited cell and only the later cells that read or change
//! a name it changed: the others' values are put back as they were.
//!
//! - Running a cell: it is checked; its effects (`cell_effects`: the
//!   names it uses, binds, changes in place) are taken; each value it
//!   changes in place is cloned first (the values kept for the earlier
//!   cells stay as they were); it runs; the values it bound or changed
//!   are kept (retained boxes).
//! - Editing cell k: the session goes back to the state after cell k-1
//!   (the session after the runtime library, then cells 0..k-1 checked
//!   again without running, their values put back), runs cell k, then
//!   each later cell either runs (it reads or changes a name changed so
//!   far) or is checked again and its values put back.
//!
//! The engine reaches the runtime (linked into `pat`, not this library)
//! through `Runtime`; `kernel` serves a notebook over JSON lines.

use crate::check::borrow::{cell_effects, CellEffects};
use crate::codegen::JitSession;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_char, c_void, CStr, CString};

/// The runtime's functions the engine calls (`pat` passes its own).
#[derive(Clone, Copy)]
pub struct Runtime {
    /// a snippet's init and entry point run (`pat_jit_repl`): 0, or 1
    /// after a panic it reported
    pub run: fn(*const u8, *const u8) -> i32,
    /// a global's value (retained), NULL when unbound
    pub global_find: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    /// bind a global (the value is retained)
    pub global_set: unsafe extern "C" fn(*const c_char, *mut c_void),
    /// a deep copy (a new reference)
    pub clone: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub retain: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub release: unsafe extern "C" fn(*mut c_void),
    /// a value as `print` shows it (a str box, a new reference)
    pub display: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub str_cstr: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    /// a value's bytes (`pat_value_encode`: 0, or -1 when it holds
    /// something the codec cannot write)
    pub encode: unsafe extern "C" fn(*mut c_void, *mut *mut u8, *mut i64) -> i64,
    /// the value of the bytes (a new reference), NULL when not one
    pub decode: unsafe extern "C" fn(*const u8, i64) -> *mut c_void,
    /// C's free (for the encoder's bytes)
    pub free: unsafe extern "C" fn(*mut c_void),
}

/// A value of the state: a retained box.
struct Value(*mut c_void);

impl Value {
    fn ptr(v: &Value) -> *mut c_void {
        v.0
    }
}

/// A state file's first bytes.
const STATE_MAGIC: &[u8; 8] = b"PATNB01\n";

/// A state file's parts (`save_state`'s layout): the metadata (JSON)
/// and the blob of the values' bytes; None when the bytes are not one.
pub fn split_state(bytes: &[u8]) -> Option<(serde_json::Value, &[u8])> {
    if bytes.len() < 16 || &bytes[..8] != STATE_MAGIC {
        return None;
    }
    let n = usize::try_from(u64::from_le_bytes(bytes[8..16].try_into().ok()?)).ok()?;
    if n > bytes.len() - 16 {
        return None;
    }
    let meta = serde_json::from_slice(&bytes[16..16 + n]).ok()?;
    Some((meta, &bytes[16 + n..]))
}

/// A saved cell's values: each name (one a C string can carry) and its
/// bytes in the blob (a range inside it); None when one is malformed.
pub fn saved_values<'a>(cell: &serde_json::Value, blob: &'a [u8]) -> Option<Vec<(String, &'a [u8])>> {
    let mut found = Vec::new();
    for v in cell["values"].as_array().map(|a| a.as_slice()).unwrap_or_default() {
        let name = v["name"].as_str().filter(|n| !n.contains('\0'))?.to_string();
        let (at, len) = (usize::try_from(v["at"].as_u64()?).ok()?, usize::try_from(v["len"].as_u64()?).ok()?);
        found.push((name, blob.get(at..at.checked_add(len)?)?));
    }
    Some(found)
}

/// What a cell reads and writes of the state (the names earlier cells
/// bound or defined).
#[derive(Debug, Default, Clone)]
pub struct Effects {
    /// the names it reads (uses), through the functions it calls too
    pub reads: BTreeSet<String>,
    /// the names it binds or defines
    pub binds: BTreeSet<String>,
    /// the names whose value it changes in place or consumes
    pub mutates: BTreeSet<String>,
}

impl Effects {
    /// The names whose value may differ after the cell.
    pub fn writes(&self) -> BTreeSet<String> {
        self.binds.union(&self.mutates).cloned().collect()
    }
}

pub struct Cell {
    pub source: String,
    pub effects: Effects,
    /// the values of the names it bound or changed, after it ran
    values: Vec<(String, Value)>,
    /// its error (a check error, a panic), if any
    pub error: Option<String>,
    /// what it printed (stdout and stderr)
    pub output: String,
    /// the time its last run took
    pub ms: f64,
    /// whether the last operation ran it (not put back)
    pub ran: bool,
    /// whether it was checked (a cell that does not check reads every
    /// name: it runs again after any change)
    checked: bool,
}

pub struct Notebook {
    rt: Runtime,
    /// the session after the runtime library (going back starts there)
    base: JitSession,
    session: JitSession,
    pub cells: Vec<Cell>,
    /// the effects of each function and type the cells defined: a cell
    /// that names one reads and changes what its body does
    summaries: HashMap<String, CellEffects>,
}

/// stdout and stderr captured around a run (a file each run: no pipe to
/// fill), restored when it ends, a panic's unwinding included. The file
/// is created new, readable by its owner only (a name another user made
/// first, or a link, is skipped); with no file to be had, the output is
/// not captured.
struct Capture {
    /// the saved descriptors of stdout and stderr; None: not redirected
    saved: Option<(i32, i32)>,
    path: Option<std::path::PathBuf>,
}

#[cfg(unix)]
extern "C" {
    fn dup(fd: i32) -> i32;
    fn dup2(from: i32, to: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn fflush(f: *mut c_void) -> i32;
}

#[cfg(windows)]
extern "C" {
    #[link_name = "_dup"]
    fn dup(fd: i32) -> i32;
    #[link_name = "_dup2"]
    fn dup2(from: i32, to: i32) -> i32;
    #[link_name = "_close"]
    fn close(fd: i32) -> i32;
    fn fflush(f: *mut c_void) -> i32;
}

impl Capture {
    fn start() -> Capture {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let mut made = None;
        for _ in 0..100 {
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("pat_cell_{}_{}.out", std::process::id(), n));
            let mut how = std::fs::OpenOptions::new();
            // (on Windows the temporary directory is the user's own)
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
            match how.write(true).create_new(true).open(&path) {
                Ok(f) => {
                    made = Some((f, path));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => break,
            }
        }
        let Some((f, path)) = made else { return Capture { saved: None, path: None } };
        unsafe {
            fflush(std::ptr::null_mut());
            let c = Capture { saved: Some((dup(1), dup(2))), path: Some(path) };
            #[cfg(unix)]
            let fd = std::os::fd::AsRawFd::as_raw_fd(&f);
            #[cfg(windows)]
            let fd = crate::interp::win::descriptor(Ok(f));
            dup2(fd, 1);
            dup2(fd, 2);
            #[cfg(windows)]
            close(fd);
            c
        }
    }

    /// stdout and stderr back where they were.
    fn restore(&mut self) {
        if let Some((out, err)) = self.saved.take() {
            unsafe {
                fflush(std::ptr::null_mut());
                dup2(out, 1);
                dup2(err, 2);
                close(out);
                close(err);
            }
        }
    }

    fn finish(mut self) -> String {
        self.restore();
        let Some(path) = self.path.take() else { return String::new() };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        text
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.restore();
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

impl Notebook {
    /// A notebook with no cells: the runtime library compiled and run
    /// (the warm-up: about 2 s).
    pub fn new(rt: Runtime) -> Notebook {
        let mut session = JitSession::new();
        let cap = Capture::start();
        let r = session.eval("pass\n", &|i, m| (rt.run)(i, m));
        let out = cap.finish();
        if let Err(e) = r {
            panic!("the runtime library does not run: {} {}", e, out);
        }
        Notebook { rt, base: session.clone(), session, cells: Vec::new(), summaries: HashMap::new() }
    }

    /// The names the cells before `i` bound or defined.
    fn state_names(&self, i: usize) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for c in &self.cells[..i] {
            out.extend(c.effects.binds.iter().cloned());
        }
        out
    }

    /// A cell's effects on the state before it: what its statements do,
    /// with what the functions and types they name do.
    fn effects(&self, raw: &CellEffects, state: &BTreeSet<String>) -> Effects {
        let mut uses = raw.uses.clone();
        let mut mutated = raw.mutated.clone();
        // the types of the values it names: their methods' effects
        let mut todo: Vec<String> = uses.iter().cloned().collect();
        let mut seen = BTreeSet::new();
        while let Some(n) = todo.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            let mut reached = vec![n.clone()];
            if let Some(t) = self.session.global_type(&n) {
                for tok in t.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                    if self.summaries.contains_key(tok) {
                        reached.push(tok.to_string());
                    }
                }
            }
            for r in reached {
                if let Some(s) = self.summaries.get(&r) {
                    uses.insert(r.clone());
                    for u in &s.uses {
                        if uses.insert(u.clone()) {
                            todo.push(u.clone());
                        }
                    }
                    mutated.extend(s.mutated.iter().cloned());
                }
            }
        }
        Effects {
            reads: uses.iter().filter(|n| state.contains(*n)).cloned().collect(),
            binds: raw.bound.clone(),
            mutates: mutated.iter().filter(|n| state.contains(*n)).cloned().collect(),
        }
    }

    /// Run cell `i` (the session is at the state after cell `i-1`).
    fn run_cell(&mut self, i: usize) {
        let state = self.state_names(i);
        let source = self.cells[i].source.clone();
        let rt = self.rt;
        let mut raw: Option<(CellEffects, Vec<(String, CellEffects)>)> = None;
        let started = std::time::Instant::now();
        let cap = Capture::start();
        let result = {
            let mut hook = |c: &crate::check::Checker, stmts: &[crate::hir::HirStmt]| {
                let fx = cell_effects(c, stmts);
                // each definition's own effects (a later cell naming it
                // does what its body does)
                let mut defs = Vec::new();
                for s in stmts {
                    let name = match &s.kind {
                        crate::hir::HirStmtKind::FuncDef(f) => f.name.clone(),
                        crate::hir::HirStmtKind::ClassDef(c) => c.name.clone(),
                        crate::hir::HirStmtKind::EnumDef(e) => e.name.clone(),
                        _ => continue,
                    };
                    defs.push((name, cell_effects(c, std::slice::from_ref(s))));
                }
                // the values it changes in place: copies (the earlier
                // cells keep theirs)
                for n in fx.mutated.iter().filter(|n| state.contains(*n)) {
                    let cn = CString::new(n.as_str()).unwrap();
                    unsafe {
                        let v = (rt.global_find)(cn.as_ptr());
                        if !v.is_null() {
                            let copy = (rt.clone)(v);
                            (rt.global_set)(cn.as_ptr(), copy);
                            (rt.release)(copy);
                            (rt.release)(v);
                        }
                    }
                }
                raw = Some((fx, defs));
            };
            self.session.eval_hooked(&source, &|a, b| (rt.run)(a, b), &mut hook)
        };
        let t_eval = started.elapsed();
        let output = cap.finish();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        if std::env::var("PAT_TIME").is_ok() {
            eprintln!("[cell] eval+capture {:?} total {:?} | {}", t_eval, started.elapsed(), output.lines().filter(|l| l.starts_with("[time]")).collect::<Vec<_>>().join(" / "));
        }
        let checked = raw.is_some();
        let mut effects = Effects::default();
        if let Some((fx, defs)) = raw {
            // the summaries first: the cell's own calls of what it defines
            for (n, s) in defs {
                self.summaries.insert(n, s);
            }
            effects = self.effects(&fx, &state);
        }
        let values = self.take_values(&effects.writes());
        let cell = &mut self.cells[i];
        for (_, v) in cell.values.drain(..) {
            unsafe { (rt.release)(v.0) };
        }
        cell.values = values;
        cell.effects = effects;
        cell.checked = checked;
        cell.error = match result {
            Ok(()) => None,
            Err(e) if e.is_empty() => Some("panic".to_string()),
            Err(e) => Some(e),
        };
        cell.output = output;
        cell.ms = ms;
        cell.ran = true;
    }

    /// The values the runtime binds to the names (retained).
    fn take_values(&self, names: &BTreeSet<String>) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for n in names {
            let cn = CString::new(n.as_str()).unwrap();
            let v = unsafe { (self.rt.global_find)(cn.as_ptr()) };
            if !v.is_null() {
                out.push((n.clone(), Value(v)));
            }
        }
        out
    }

    /// Put a cell back without running it: its definitions and globals
    /// checked again, its values bound as it left them.
    fn put_back(&mut self, i: usize) {
        let _ = self.session.declare(&self.cells[i].source);
        for (n, v) in &self.cells[i].values {
            let cn = CString::new(n.as_str()).unwrap();
            unsafe { (self.rt.global_set)(cn.as_ptr(), v.0) };
        }
        self.cells[i].ran = false;
    }

    /// The session back at the state after cell `k-1`.
    fn go_back(&mut self, k: usize) {
        self.session = self.base.clone();
        self.session.new_epoch();
        for j in 0..k {
            self.put_back(j);
        }
    }

    /// No cells: the session back after the runtime library.
    pub fn reset(&mut self) {
        for c in self.cells.drain(..) {
            for (_, v) in c.values {
                unsafe { (self.rt.release)(v.0) };
            }
        }
        self.summaries.clear();
        self.session = self.base.clone();
        self.session.new_epoch();
    }

    /// Append a cell and run it.
    pub fn append(&mut self, source: &str) -> usize {
        self.cells.push(Cell {
            source: source.to_string(),
            effects: Effects::default(),
            values: Vec::new(),
            error: None,
            output: String::new(),
            ms: 0.0,
            ran: false,
            checked: false,
        });
        for c in &mut self.cells {
            c.ran = false;
        }
        let i = self.cells.len() - 1;
        self.run_cell(i);
        i
    }

    /// Replace cell `k`'s source (`None`: delete it; `insert`: a new cell
    /// before `k`), then run what depends on it: the cells run, in order.
    fn change(&mut self, k: usize, source: Option<&str>, insert: bool) -> Vec<usize> {
        for c in &mut self.cells {
            c.ran = false;
        }
        let mut changed: BTreeSet<String> = if insert { BTreeSet::new() } else { self.cells[k].effects.writes() };
        self.go_back(k);
        let mut ran = Vec::new();
        let mut from = k;
        match source {
            None => {
                let c = self.cells.remove(k);
                for (_, v) in c.values {
                    unsafe { (self.rt.release)(v.0) };
                }
            }
            Some(src) => {
                if insert {
                    self.cells.insert(
                        k,
                        Cell { source: String::new(), effects: Effects::default(), values: Vec::new(), error: None, output: String::new(), ms: 0.0, ran: false, checked: false },
                    );
                }
                self.cells[k].source = src.to_string();
                self.run_cell(k);
                changed.extend(self.cells[k].effects.writes());
                ran.push(k);
                from = k + 1;
            }
        }
        for j in from..self.cells.len() {
            let c = &self.cells[j];
            let depends = !c.checked || c.effects.reads.iter().chain(c.effects.mutates.iter()).any(|n| changed.contains(n));
            if depends {
                changed.extend(self.cells[j].effects.writes());
                self.run_cell(j);
                changed.extend(self.cells[j].effects.writes());
                ran.push(j);
            } else {
                self.put_back(j);
            }
        }
        ran
    }

    /// Write the notebook's state to a file: each cell's source, effects,
    /// error and output, its values (the value codec), and the functions'
    /// summaries. A cell holding a value the codec cannot write is marked:
    /// opening the file runs it again.
    pub fn save_state(&self, path: &str) -> Result<(), String> {
        let mut blob: Vec<u8> = Vec::new();
        let mut cells = Vec::new();
        for c in &self.cells {
            let mut values = Vec::new();
            let mut restorable = c.checked;
            for (n, v) in &c.values {
                let mut p: *mut u8 = std::ptr::null_mut();
                let mut len: i64 = 0;
                if unsafe { (self.rt.encode)(v.0, &mut p, &mut len) } != 0 {
                    restorable = false;
                    continue;
                }
                // the runtime's length, never negative from a sound
                // encoder: a value without one is not kept
                if len < 0 || (p.is_null() && len > 0) {
                    restorable = false;
                    continue;
                }
                let bytes = unsafe { std::slice::from_raw_parts(p, len as usize) };
                values.push(serde_json::json!({"name": n, "at": blob.len(), "len": len}));
                blob.extend_from_slice(bytes);
                unsafe { (self.rt.free)(p as *mut c_void) };
            }
            cells.push(serde_json::json!({
                "source": c.source,
                "reads": c.effects.reads,
                "binds": c.effects.binds,
                "mutates": c.effects.mutates,
                "error": c.error,
                "output": c.output,
                "ms": c.ms,
                "restorable": restorable,
                "values": values,
            }));
        }
        let summaries: serde_json::Map<String, serde_json::Value> = self
            .summaries
            .iter()
            .map(|(n, s)| (n.clone(), serde_json::json!({"uses": s.uses, "bound": s.bound, "mutated": s.mutated})))
            .collect();
        let meta = serde_json::json!({"cells": cells, "summaries": summaries}).to_string();
        let mut out = Vec::with_capacity(16 + meta.len() + blob.len());
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&(meta.len() as u64).to_le_bytes());
        out.extend_from_slice(meta.as_bytes());
        out.extend_from_slice(&blob);
        let tmp = format!("{}.tmp", path);
        std::fs::write(&tmp, out).map_err(|e| format!("cannot write {}: {}", tmp, e))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {}", path, e))
    }

    /// Open a notebook from its sources and a state file `save_state`
    /// wrote: a cell whose source is the saved one at its place, and whose
    /// reads were not changed by a cell run before it, is put back (its
    /// values decoded, nothing run); the others run, as after an edit.
    /// The cells run, in order.
    pub fn open_state(&mut self, path: &str, sources: &[String]) -> Result<Vec<usize>, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path, e))?;
        let (meta, blob) = split_state(&bytes).ok_or_else(|| format!("{} is not a notebook state", path))?;
        let saved = meta["cells"].as_array().cloned().unwrap_or_default();
        let set = |v: &serde_json::Value| -> BTreeSet<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
        self.reset();
        if let Some(sm) = meta["summaries"].as_object() {
            for (name, s) in sm {
                self.summaries.insert(name.clone(), CellEffects { uses: set(&s["uses"]), bound: set(&s["bound"]), mutated: set(&s["mutated"]) });
            }
        }
        let mut changed: BTreeSet<String> = BTreeSet::new();
        let mut ran = Vec::new();
        let mut put_back = false;
        for (i, src) in sources.iter().enumerate() {
            let effects = |c: &serde_json::Value| Effects { reads: set(&c["reads"]), binds: set(&c["binds"]), mutates: set(&c["mutates"]) };
            let reuse = saved.get(i).and_then(|c| {
                if c["source"].as_str() != Some(src.as_str()) || c["restorable"] != serde_json::Value::Bool(true) {
                    return None;
                }
                let fx = effects(c);
                if fx.reads.iter().chain(fx.mutates.iter()).any(|n| changed.contains(n)) {
                    return None;
                }
                let mut values = Vec::new();
                for (name, bytes) in saved_values(c, blob)? {
                    let x = unsafe { (self.rt.decode)(bytes.as_ptr(), bytes.len() as i64) };
                    if x.is_null() {
                        for (_, y) in values {
                            unsafe { (self.rt.release)(Value::ptr(&y)) };
                        }
                        return None;
                    }
                    values.push((name, Value(x)));
                }
                Some((fx, values, c.clone()))
            });
            self.cells.push(Cell { source: src.clone(), effects: Effects::default(), values: Vec::new(), error: None, output: String::new(), ms: 0.0, ran: false, checked: false });
            match reuse {
                Some((fx, values, c)) => {
                    let cell = &mut self.cells[i];
                    cell.effects = fx;
                    cell.values = values;
                    cell.error = c["error"].as_str().map(String::from);
                    cell.output = c["output"].as_str().unwrap_or("").to_string();
                    cell.ms = c["ms"].as_f64().unwrap_or(0.0);
                    cell.checked = true;
                    self.put_back(i);
                    put_back = true;
                }
                None => {
                    if let Some(c) = saved.get(i) {
                        changed.extend(effects(c).writes());
                    }
                    self.run_cell(i);
                    changed.extend(self.cells[i].effects.writes());
                    ran.push(i);
                }
            }
        }
        if put_back {
            // the cells put back defined their classes without compiling
            // them: an empty snippet registers their methods
            let cap = Capture::start();
            let rt = self.rt;
            let _ = self.session.eval("pass\n", &|a, b| (rt.run)(a, b));
            cap.finish();
        }
        Ok(ran)
    }

    /// Edit cell `k`: the cells run, in order.
    pub fn edit(&mut self, k: usize, source: &str) -> Vec<usize> {
        self.change(k, Some(source), false)
    }

    /// Insert a cell before `k`.
    pub fn insert(&mut self, k: usize, source: &str) -> Vec<usize> {
        self.change(k, Some(source), true)
    }

    /// Delete cell `k`.
    pub fn delete(&mut self, k: usize) -> Vec<usize> {
        self.change(k, None, false)
    }

    /// The state: each name the cells bound, its type, its value as
    /// `print` shows it (cut at `width` characters; 0: whole), and the
    /// cells that bound and changed it.
    pub fn state(&self, width: usize) -> Vec<StateEntry> {
        let mut out: Vec<StateEntry> = Vec::new();
        for (i, c) in self.cells.iter().enumerate() {
            for n in &c.effects.binds {
                match out.iter_mut().find(|e| &e.name == n) {
                    Some(e) => e.bound_by = i,
                    None => out.push(StateEntry { name: n.clone(), ty: String::new(), value: None, bound_by: i, changed_by: Vec::new() }),
                }
            }
            for n in &c.effects.mutates {
                if let Some(e) = out.iter_mut().find(|e| &e.name == n) {
                    e.changed_by.push(i);
                }
            }
        }
        let defs: BTreeSet<String> = self.session.user_definitions().into_iter().collect();
        for e in &mut out {
            e.ty = self.session.global_type(&e.name).unwrap_or_default();
            if defs.contains(&e.name) && !self.session.globals().contains(&e.name) {
                continue;
            }
            let cn = CString::new(e.name.as_str()).unwrap();
            unsafe {
                let v = (self.rt.global_find)(cn.as_ptr());
                if v.is_null() {
                    continue;
                }
                let d = (self.rt.display)(v);
                let mut text = CStr::from_ptr((self.rt.str_cstr)(d)).to_string_lossy().to_string();
                (self.rt.release)(d);
                (self.rt.release)(v);
                if width > 0 && text.chars().count() > width {
                    text = text.chars().take(width).collect::<String>() + "…";
                }
                e.value = Some(text);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}

/// One name of the state.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StateEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    /// its value as `print` shows it (none for a function or a type)
    pub value: Option<String>,
    /// the last cell that bound it
    pub bound_by: usize,
    /// the cells that changed it in place
    pub changed_by: Vec<usize>,
}

fn cell_json(i: usize, c: &Cell) -> serde_json::Value {
    serde_json::json!({
        "index": i,
        "source": c.source,
        "error": c.error,
        "output": c.output,
        "ms": (c.ms * 1000.0).round() / 1000.0,
        "ran": c.ran,
        "reads": c.effects.reads,
        "binds": c.effects.binds,
        "mutates": c.effects.mutates,
    })
}

/// Serve a notebook over JSON lines (`pat kernel`): one request a line on
/// stdin, one answer a line on stdout (what the cells print is captured
/// into their `output`).
///
/// - `{"op": "append", "source": ...}`: run a new last cell; `{"cell": ...}`
/// - `{"op": "run_all", "cells": [...]}`: the notebook replaced by these
///   cells, run in order; `{"cells": [...]}`
/// - `{"op": "edit", "index": k, "source": ...}`, `{"op": "insert",
///   "index": k, "source": ...}`, `{"op": "delete", "index": k}`: the
///   cells that depend on it run again; `{"ran": [...], "cells": [...]}`
/// - `{"op": "cells"}`: `{"cells": [...]}`
/// - `{"op": "state", "width": n}`: `{"state": [...]}`
///
/// A cell: its index, source, error (null), output, ms, whether the
/// request ran it, and its reads, binds and mutates. A bad request:
/// `{"error": ...}`.
pub fn kernel(rt: Runtime) -> std::process::ExitCode {
    use std::io::{BufRead, Write};
    // the kernel ends with its client: a client that ends while a cell
    // runs (an endless loop) closes stdin, which the kernel reads only
    // between cells; its parent gone, it exits
    #[cfg(unix)]
    {
        let parent = std::os::unix::process::parent_id();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if std::os::unix::process::parent_id() != parent {
                std::process::exit(0);
            }
        });
    }
    let mut nb = Notebook::new(rt);
    println!("{}", serde_json::json!({"ready": true}));
    let _ = std::io::stdout().flush();
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<serde_json::Value>(&line) {
            Err(e) => serde_json::json!({"error": format!("bad request: {}", e)}),
            Ok(req) => answer(&mut nb, &req),
        };
        println!("{}", answer);
        let _ = std::io::stdout().flush();
    }
    std::process::ExitCode::SUCCESS
}

fn answer(nb: &mut Notebook, req: &serde_json::Value) -> serde_json::Value {
    let op = req["op"].as_str().unwrap_or("");
    let index = req["index"].as_u64().map(|i| i as usize);
    let source = req["source"].as_str();
    let cells = |nb: &Notebook| serde_json::Value::Array(nb.cells.iter().enumerate().map(|(i, c)| cell_json(i, c)).collect());
    let bad_index = |k: Option<usize>, n: usize, end_ok: bool| match k {
        Some(k) if k < n || end_ok && k == n => None,
        _ => Some(serde_json::json!({"error": format!("no cell {:?} (the notebook has {})", k, n)})),
    };
    match op {
        "append" => match source {
            Some(s) => {
                let i = nb.append(s);
                serde_json::json!({"cell": cell_json(i, &nb.cells[i])})
            }
            None => serde_json::json!({"error": "append takes a source"}),
        },
        "run_all" => {
            let srcs: Vec<String> = req["cells"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
            nb.reset();
            for s in &srcs {
                nb.append(s);
            }
            for c in &mut nb.cells {
                c.ran = true;
            }
            serde_json::json!({"cells": cells(nb)})
        }
        "edit" | "insert" | "delete" => {
            if let Some(e) = bad_index(index, nb.cells.len(), op == "insert") {
                return e;
            }
            let k = index.unwrap();
            let ran = match (op, source) {
                ("delete", _) => nb.delete(k),
                ("edit", Some(s)) => nb.edit(k, s),
                ("insert", Some(s)) => nb.insert(k, s),
                _ => return serde_json::json!({"error": format!("{} takes a source", op)}),
            };
            serde_json::json!({"ran": ran, "cells": cells(nb)})
        }
        "save_state" => match req["path"].as_str() {
            Some(p) => match nb.save_state(p) {
                Ok(()) => serde_json::json!({"saved": p}),
                Err(e) => serde_json::json!({"error": e}),
            },
            None => serde_json::json!({"error": "save_state takes a path"}),
        },
        "open_state" => {
            let srcs: Vec<String> = req["cells"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
            match req["path"].as_str() {
                Some(p) => match nb.open_state(p, &srcs) {
                    Ok(ran) => serde_json::json!({"ran": ran, "cells": cells(nb)}),
                    Err(e) => serde_json::json!({"error": e}),
                },
                None => serde_json::json!({"error": "open_state takes a path"}),
            }
        }
        "cells" => serde_json::json!({"cells": cells(nb)}),
        "state" => {
            let width = req["width"].as_u64().unwrap_or(0) as usize;
            serde_json::json!({"state": nb.state(width)})
        }
        _ => serde_json::json!({"error": format!("unknown op `{}`", op)}),
    }
}
