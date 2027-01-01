//! Tree-walking interpreter for pat — the prototype execution backend.
//!
//! This interprets the AST directly, with *dynamic* ownership semantics:
//! `move` invalidates the source binding (use-after-move is an error),
//! `var` bindings are mutable, `with` runs drops on every exit path.
//! It is the prototype that lets pat code run today. The production
//! interpreter will tree-walk the *checked* IR (MIR) once the type checker
//! and borrow checker exist, so borrow errors are rejected statically in
//! both modes. See ROADMAP.md.
//!
//! The prototype enforces two language rules at runtime that the checker
//! enforces statically (and the borrow checker will, for receivers):
//! - **homogeneous collections**: `list[T]`/`set[T]`/`dict[K, V]` fix
//!   their element types at the first element; adding a different type is
//!   a TypeError (checked on literals, `append`/`add`/`set`, and
//!   index assignment);
//! - **receiver mutability**: a `var self` method (or `x.field = ...` /
//!   `l[i] = ...`) requires a mutable (`var`) receiver binding.
//!
//! Tasks run one at a time (src/interp/sched.rs): `spawn` queues a
//! task, and the tasks switch only where one waits (`join`/`await`, a
//! channel's `recv`/`send`, a lock another task holds), each on a stack
//! of its own within the interpreter's thread. `await`/`block_on` drive futures
//! synchronously, `par_map` maps sequentially. Error propagation matches
//! the spec: `join`/`block_on`/`await` re-raise the original error.
//!
//! Known prototype limitations (the static checker will own these):
//! - no borrow checking (aliases share; only moves and `var` are enforced)
//! - no type checking (dynamic), generics are erased
//! - `extern "C"` functions are stubs that raise a clear error
//! - block scoping is approximated (function-level + child scopes)

mod aio;
mod builtins;
pub mod ffi;
mod pyembed;
mod sci;
#[cfg(windows)]
pub mod win;
mod array;
mod expr;
mod gen;
mod mir;
mod ptr;
mod sched;
pub use sched::ChanVal;
pub use ptr::PtrElem;
#[cfg(test)]
mod tests;

/// End the process with this status, after the functions given to C's
/// `atexit`: the runtime's say that a test ended early, and give Windows's
/// console its code page back. (`std::process::exit` leaves them out on
/// Windows.)
pub fn end_process(code: i32) -> ! {
    #[cfg(windows)]
    win::c_exit(code);
    #[cfg(not(windows))]
    std::process::exit(code)
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;

// ---------- values ----------

pub type NativeFn = fn(&mut Interp, Vec<Value>) -> InterpResult<Value>;
pub type NativeMethod = fn(&mut Interp, Value, Vec<Value>) -> InterpResult<Value>;

#[derive(Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    /// A value of a fixed-width integer type: its carried bits
    /// (src/num.rs: sign- or zero-extended, `uint64` as its bits).
    IntN(crate::num::Num, i64),
    /// A value of a fixed-width float type, rounded to it.
    FloatN(crate::num::Num, f64),
    /// `simd[T, N]`: its lanes (scalars of T)
    Simd(Rc<Vec<Value>>),
    /// `ndarray[T, N]`: its elements and extents (src/interp/array.rs)
    Array(Rc<array::ArrayVal>),
    Bool(bool),
    None,
    Str(Rc<String>),
    Char(char),
    List(Rc<RefCell<Vec<Value>>>),
    Dict(Rc<RefCell<Vec<(Value, Value)>>>),
    Set(Rc<RefCell<Vec<Value>>>),
    Tuple(Rc<Vec<Value>>),
    /// A lazy `range(start, stop, step)` (step never 0).
    Range(i64, i64, i64),
    Class(Rc<ClassVal>),
    Enum(Rc<EnumVal>),
    Exception(Rc<ExceptionVal>),
    /// A function whose body is lowered MIR (executed by `run_mir`).
    MirFunction(Rc<MirFuncVal>),
    /// A closure over a MIR function with captured values (a
    /// shared-borrow snapshot taken at creation).
    MirClosure(Rc<MirClosureVal>),
    /// A future over a MIR async function (driven by await/block_on).
    MirFuture(Rc<MirFutureVal>),
    Builtin(String, NativeFn),
    BoundMethod(Rc<BoundMethodVal>),
    Task(Rc<TaskHandle>),
    Type(Rc<TypeVal>),
    Module(Rc<HashMap<String, Value>>),
    Native(Rc<NativeVal>),
    /// A raw C pointer (`ptr[T]`); its address and ownership are shared
    /// by every copy of the value (an `own ptr` passed to C is released
    /// for all of them; a `free` nulls them all).
    Ptr(PtrVal),
    /// An `extern "C"` function, resolved in the process with dlsym.
    ExternFn(Rc<ExternFnVal>),
}

#[derive(Clone)]
pub struct PtrVal {
    /// the address and the ownership, one cell for every copy
    pub cell: Rc<PtrCell>,
    /// what its elements are (std.ptr's indexing; from its type)
    pub elem: Option<PtrElem>,
}

/// What every copy of a pointer value shares.
pub struct PtrCell {
    /// the address: 0 once freed (`p.free()`), the new one after
    /// `p.resize(n)`
    pub addr: std::cell::Cell<usize>,
    /// an `own ptr`: freed when its last binding drops
    pub owned: std::cell::Cell<bool>,
    /// the string a `text_ptr()` points into, kept alive while the
    /// pointer is
    pub keep: Option<Rc<String>>,
}

impl PtrVal {
    /// A pointer of its own (no other copy).
    pub fn new(addr: usize, owned: bool, elem: Option<PtrElem>) -> PtrVal {
        PtrVal { cell: Rc::new(PtrCell { addr: std::cell::Cell::new(addr), owned: std::cell::Cell::new(owned), keep: None }), elem }
    }

    pub fn addr(&self) -> usize {
        self.cell.addr.get()
    }

    pub fn owned(&self) -> bool {
        self.cell.owned.get()
    }
}

pub struct ExternFnVal {
    pub name: String,
    pub params: Vec<crate::ast::FfiKind>,
    pub ret: crate::ast::FfiKind,
    /// The fixed-width type the result has, if it has one.
    pub ret_num: Option<crate::num::Num>,
    /// A `ptr[T]` result's elements, when T is a scalar type.
    pub ret_elem: Option<PtrElem>,
    pub addr: usize,
}

pub struct ClassVal {
    pub def: Rc<ClassDef>,
    pub fields: RefCell<HashMap<String, Value>>,
}

pub struct EnumVal {
    pub enum_name: String,
    pub variant: String,
    pub payload: Vec<Value>,
}

pub struct ExceptionVal {
    pub type_name: String,
    pub message: String,
}

/// A function whose body is a `MirBlock` (lowered MIR).
/// The names the interpreter's std modules hold, by module (`math` →
/// `sqrt`, `pi`...): the std builtins implemented in Rust, as `from
/// std.X import` finds them.
pub fn std_module_names() -> HashMap<String, std::collections::HashSet<String>> {
    let interp = Interp::new();
    interp.modules.iter().filter_map(|(k, m)| Some((k.strip_prefix("std.")?.to_string(), m.keys().cloned().collect()))).collect()
}

pub struct MirFuncVal {
    pub def: Rc<crate::mir::MirFunc>,
    pub env: Rc<Env>,
}

pub struct MirClosureVal {
    pub func: Rc<MirFuncVal>,
    pub captures: Vec<Value>,
}

/// A future over a MIR async function: the function + its arguments
/// (driven to completion by await/block_on, or by the task spawned on
/// it).
pub struct MirFutureVal {
    pub func: Rc<MirFuncVal>,
    pub args: Vec<Value>,
}

pub struct BoundMethodVal {
    pub receiver: Value,
    pub kind: BoundKind,
}

pub enum BoundKind {
    MirFunc(Rc<MirFuncVal>),
    Native(NativeMethod),
}

enum DisplayImpl {
    Mir(Rc<MirFuncVal>),
}

pub struct TaskVal {
    /// The task's context in the scheduler (src/interp/sched.rs); None
    /// for work done at the spawn (`spawn_blocking`).
    pub ctx: Option<usize>,
    /// The task's outcome, once it has ended. The error is the original
    /// `Signal` (Raise or Panic): `join`/`await` re-raise it on the same
    /// channel — a declared error stays catchable, a panic stays
    /// uncatchable.
    pub result: RefCell<Option<Result<Value, Signal>>>,
    /// Set by `join`/`await`/`block_on`: a failed task never joined is
    /// reported at program end.
    pub joined: std::cell::Cell<bool>,
    /// Set by `detach()`: the handle ended without waiting.
    pub detached: std::cell::Cell<bool>,
    /// The spawn's place (the panic of a handle dropped unended names
    /// it); None for a task made by `spawn_blocking` as a value.
    pub site: Option<crate::lexer::Span>,
}

impl TaskVal {
    pub(crate) fn new(ctx: Option<usize>, result: Option<Result<Value, Signal>>, site: Option<crate::lexer::Span>) -> TaskVal {
        TaskVal { ctx, result: RefCell::new(result), joined: std::cell::Cell::new(false), detached: std::cell::Cell::new(false), site }
    }
}

/// The place a run-time message names a spawn by.
pub(crate) fn site_text(site: Option<crate::lexer::Span>) -> String {
    site.map(crate::modules::place_text).unwrap_or_else(|| "?".to_string())
}

/// A task's handle: the `Task` values share it, the scheduler and the
/// detached report hold the task itself. Its last holder letting go —
/// wherever the interpreter lets a value go — ends it: one neither
/// joined nor detached is detached, and on a normal path (not while a
/// raise or a panic unwinds) the program panics, naming its spawn
/// (`take_drop_panic`).
pub struct TaskHandle(pub Rc<TaskVal>);

impl std::ops::Deref for TaskHandle {
    type Target = TaskVal;
    fn deref(&self) -> &TaskVal {
        &self.0
    }
}

impl Drop for TaskHandle {
    fn drop(&mut self) {
        if !self.0.joined.get() && !self.0.detached.get() {
            self.0.detached.set(true);
            let m = format!("the task spawned at {} was dropped without join() or detach()", site_text(self.0.site));
            note_dropped_handle(m);
        }
    }
}

thread_local! {
    /// above 0 while a raise or a panic unwinds a scope
    static UNWINDING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// the panic of a handle let go unended on a normal path, raised
    /// once the statement letting it go is done
    static DROPPED: RefCell<Option<Signal>> = const { RefCell::new(None) };
}

/// A raise or a panic starts (true) or stops (false) unwinding a scope.
pub(crate) fn unwinding(on: bool) {
    UNWINDING.with(|u| u.set(if on { u.get() + 1 } else { u.get().saturating_sub(1) }));
}

/// The threads with a `DROPPED` panic waiting: the statements' and the
/// calls' look costs a plain load while none is.
static DROPPED_ANY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A handle let go unended: the panic to raise, unless unwinding.
pub(crate) fn note_dropped_handle(message: String) {
    note_drop_panic(Signal::Panic(exception("RuntimeError", &message)));
}

/// A panic met while letting a value go (a handle unended, a generator's
/// close panicking): raised once the statement letting it go is done,
/// unless a raise or a panic already unwinds (that one goes on). The
/// first one met wins.
pub(crate) fn note_drop_panic(sig: Signal) {
    if UNWINDING.with(|u| u.get()) > 0 {
        return;
    }
    DROPPED.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Some(sig);
            DROPPED_ANY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

/// Is a handle's panic waiting on some thread? (`take_drop_panic` then)
#[inline(always)]
pub(crate) fn drop_pending() -> bool {
    DROPPED_ANY.load(std::sync::atomic::Ordering::Relaxed) != 0
}

/// The panic of a handle let go unended since the last look, if one.
#[cold]
#[inline(never)]
pub(crate) fn take_drop_panic() -> Option<Signal> {
    let sig = DROPPED.with(|d| d.borrow_mut().take())?;
    DROPPED_ANY.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    Some(sig)
}

pub struct TypeVal {
    pub kind: TypeKind,
}

pub enum TypeKind {
    Class(Rc<ClassDef>),
    Enum(Rc<EnumDef>),
    Variant { enum_name: String, variant: String, arity: usize },
    Builtin(&'static str),
    /// A type referenced by name (builtin enums like Option/Result, and the
    /// result of `type()` on them).
    Named(String),
}

/// A File's reader: a file's own buffer, or standard input's (`stdin()`:
/// the process's one buffer, which `read_line` reads too).
pub enum FileReader {
    Disk(DiskReader),
    Stdin,
    /// no stream (std.process): 2 for a child's started with `pipes =
    /// false`, 3 for one that a file was given for, 4 for a file that is
    /// not given, 5 for one that `take` left, as `__file_none` of
    /// runtime/std/fs.pat
    NoPipe(i64),
}

/// A descriptor's bytes as pat_stream_read (runtime/c/platform.c) gives
/// them: a failed read is an error, and a pty's master ends when its other
/// side is closed (EIO on Linux). On Windows the file is a handle, and its
/// descriptor, the C library's (-1 when it has no more of them), owns it.
pub struct Source(std::mem::ManuallyDrop<std::fs::File>, #[cfg(windows)] i32);

impl Source {
    #[cfg(unix)]
    fn new(f: std::fs::File) -> Source {
        Source(std::mem::ManuallyDrop::new(f))
    }

    #[cfg(windows)]
    fn new(f: std::fs::File) -> Source {
        use std::os::windows::io::AsRawHandle;
        let fd = win::descriptor_over(f.as_raw_handle());
        Source(std::mem::ManuallyDrop::new(f), fd)
    }

    /// Close the descriptor; the error is the system's (EBADF for one that
    /// the program closed under the file).
    fn close(self) -> std::io::Result<()> {
        let done = self.end();
        std::mem::forget(self);
        done
    }

    #[cfg(windows)]
    fn end(&self) -> std::io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        extern "system" {
            fn CloseHandle(h: *mut std::ffi::c_void) -> std::ffi::c_int;
        }
        if self.1 >= 0 {
            return win::close_descriptor(self.1);
        }
        if unsafe { CloseHandle(self.0.as_raw_handle()) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    #[cfg(unix)]
    fn end(&self) -> std::io::Result<()> {
        use std::os::unix::io::AsRawFd;
        extern "C" {
            fn close(fd: std::ffi::c_int) -> std::ffi::c_int;
        }
        if unsafe { close(self.0.as_raw_fd()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

impl std::io::Write for Source {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[cfg(windows)]
        if let Some(r) = win::write_number(self.1, buf) {
            return r;
        }
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(windows)]
        if let Some(r) = win::read_number(self.1, buf) {
            return r;
        }
        match self.0.read(buf) {
            Err(e) if e.raw_os_error() == Some(5) && is_pty_master(&self.0) => Ok(0),
            r => r,
        }
    }
}

#[cfg(target_os = "linux")]
fn is_pty_master(f: &std::fs::File) -> bool {
    use std::os::unix::io::AsRawFd;
    extern "C" {
        fn ioctl(fd: std::ffi::c_int, request: std::ffi::c_ulong, ...) -> std::ffi::c_int;
    }
    const TIOCGPTN: std::ffi::c_ulong = 0x8004_5430;
    let mut number: std::ffi::c_uint = 0;
    unsafe { ioctl(f.as_raw_fd(), TIOCGPTN, &mut number as *mut std::ffi::c_uint) == 0 }
}

#[cfg(not(target_os = "linux"))]
fn is_pty_master(_f: &std::fs::File) -> bool {
    false
}

/// An open file: its buffer, and what the next read gives first.
pub struct DiskReader {
    from: std::io::BufReader<Source>,
    held: Held,
}

/// What a read gives before it asks the system: the bytes a failed read had
/// already taken, or the end that `read_bytes` met after some bytes, once (a
/// terminal says its end once).
struct Held {
    bytes: Vec<u8>,
    end: bool,
}

/// What `DiskReader::held` is, for standard input.
static STDIN_HELD: std::sync::Mutex<Held> = std::sync::Mutex::new(Held { bytes: Vec::new(), end: false });

/// Add `held` and what `read` gives to `buf`; when it fails, what it gave
/// stays in `held`.
fn read_held(held: &mut Held, buf: &mut Vec<u8>, read: impl FnOnce(&mut Vec<u8>) -> std::io::Result<usize>) -> std::io::Result<usize> {
    if std::mem::take(&mut held.end) {
        return Ok(0);
    }
    read(&mut held.bytes)?;
    let n = held.bytes.len();
    buf.append(&mut held.bytes);
    Ok(n)
}

/// `read_held` up to a delimiter, which `held` may have already (it was
/// taken for the end).
fn read_held_until(held: &mut Held, buf: &mut Vec<u8>, delim: u8, read: impl FnOnce(&mut Vec<u8>) -> std::io::Result<usize>) -> std::io::Result<usize> {
    if let Some(at) = held.bytes.iter().position(|b| *b == delim) {
        buf.extend(held.bytes.drain(..=at));
        return Ok(at + 1);
    }
    read_held(held, buf, read)
}

/// `read_held` of `n` bytes at most, which `held` may have already.
fn read_held_most(held: &mut Held, buf: &mut Vec<u8>, n: u64, from: &mut impl std::io::Read) -> std::io::Result<usize> {
    use std::io::Read;
    let has = held.bytes.len() as u64;
    if has >= n {
        buf.extend(held.bytes.drain(..n as usize));
        return Ok(n as usize);
    }
    let got = read_held(held, buf, |to| from.take(n - has).read_to_end(to))?;
    held.end = got > 0 && (got as u64) < n;
    Ok(got)
}

/// A read of standard input, given its `held`. Rust gives a descriptor 0 that is not
/// open for reading as empty: a read of no byte tells it from the end.
fn read_stdin(read: impl FnOnce(&mut std::io::StdinLock, &mut Held) -> std::io::Result<usize>) -> std::io::Result<usize> {
    #[cfg(unix)]
    extern "C" {
        #[link_name = "read"]
        fn read_fd(fd: std::ffi::c_int, to: *mut u8, n: usize) -> isize;
    }
    let mut held = STDIN_HELD.lock().unwrap_or_else(|e| e.into_inner());
    let n = read(&mut std::io::stdin().lock(), &mut held)?;
    #[cfg(unix)]
    if n == 0 && unsafe { read_fd(0, [0u8; 1].as_mut_ptr(), 0) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(n)
}

impl FileReader {
    pub fn disk(f: std::fs::File) -> FileReader {
        FileReader::Disk(DiskReader { from: std::io::BufReader::new(Source::new(f)), held: Held { bytes: Vec::new(), end: false } })
    }

    pub fn read_until(&mut self, delim: u8, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        use std::io::BufRead;
        match self {
            FileReader::Disk(r) => read_held_until(&mut r.held, buf, delim, |to| r.from.read_until(delim, to)),
            FileReader::Stdin => read_stdin(|f, held| read_held_until(held, buf, delim, |to| f.read_until(delim, to))),
            FileReader::NoPipe(_) => Ok(0),
        }
    }

    pub fn read_to_end(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        use std::io::Read;
        match self {
            FileReader::Disk(r) => read_held(&mut r.held, buf, |to| r.from.read_to_end(to)),
            FileReader::Stdin => read_stdin(|f, held| read_held(held, buf, |to| f.read_to_end(to))),
            FileReader::NoPipe(_) => Ok(0),
        }
    }

    /// The next `n` bytes, fewer at the end alone.
    pub fn read_most(&mut self, n: u64, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        match self {
            FileReader::Disk(r) => read_held_most(&mut r.held, buf, n, &mut r.from),
            FileReader::Stdin => read_stdin(|f, held| read_held_most(held, buf, n, f)),
            FileReader::NoPipe(_) => Ok(0),
        }
    }

    pub fn write_all(&mut self, b: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        match self {
            FileReader::Disk(r) => r.from.get_mut().write_all(b),
            FileReader::Stdin => Err(std::io::Error::new(std::io::ErrorKind::Other, "standard input is not writable")),
            FileReader::NoPipe(_) => Err(std::io::Error::new(std::io::ErrorKind::Other, "no pipe")),
        }
    }

    /// Close the file; its error is the system's.
    pub fn close(self) -> std::io::Result<()> {
        match self {
            FileReader::Disk(r) => r.from.into_inner().close(),
            _ => Ok(()),
        }
    }

    /// Move the descriptor back over the bytes read ahead, which are
    /// dropped: the next reader, whichever program it is, has them. A pipe
    /// or a terminal keeps them here. 0, or the errno.
    pub fn go_back(&mut self) -> i64 {
        use std::io::{BufRead, Seek};
        #[cfg(unix)]
        let (fd, seeks) = {
            use std::os::unix::fs::FileTypeExt;
            let fd = std::mem::ManuallyDrop::new(unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(self.descriptor()) });
            let seeks = fd.metadata().map(|m| m.is_file() || m.file_type().is_block_device());
            (fd, seeks)
        };
        #[cfg(windows)]
        let (fd, seeks) = {
            let handle = self.handle();
            (std::mem::ManuallyDrop::new(unsafe { <std::fs::File as std::os::windows::io::FromRawHandle>::from_raw_handle(handle) }), win::handle_seeks(handle))
        };
        let back = |n: usize| if n == 0 { Ok(0) } else { (&*fd).seek(std::io::SeekFrom::Current(-(n as i64))) };
        let moved = match (seeks, self) {
            (Err(e), _) => Err(e),
            (Ok(false), _) | (_, FileReader::NoPipe(_)) => Ok(0),
            (_, FileReader::Disk(r)) => {
                let n = r.from.buffer().len();
                back(r.held.bytes.len() + n).inspect(|_| {
                    r.held.bytes.clear();
                    r.from.consume(n);
                })
            }
            (_, FileReader::Stdin) => {
                let mut held = STDIN_HELD.lock().unwrap_or_else(|e| e.into_inner());
                let mut from = std::io::stdin().lock();
                // (the bytes read ahead; some more when there are none)
                let ahead = from.fill_buf().map(<[u8]>::len);
                ahead.and_then(|n| {
                    back(held.bytes.len() + n).inspect(|_| {
                        held.bytes.clear();
                        from.consume(n);
                    })
                })
            }
        };
        moved.map_or_else(|e| e.raw_os_error().unwrap_or(5) as i64, |_| 0)
    }

    /// The descriptor (0 for standard input).
    #[cfg(unix)]
    pub fn descriptor(&self) -> i32 {
        use std::os::unix::io::AsRawFd;
        match self {
            FileReader::Disk(r) => r.from.get_ref().0.as_raw_fd(),
            _ => 0,
        }
    }

    /// The handle under the file.
    #[cfg(windows)]
    pub fn handle(&self) -> std::os::windows::io::RawHandle {
        use std::os::windows::io::AsRawHandle;
        match self {
            FileReader::Disk(r) => r.from.get_ref().0.as_raw_handle(),
            _ => std::io::stdin().as_raw_handle(),
        }
    }

    /// The descriptor (0 for standard input), the C library's over the
    /// file's handle; -1 when it has no more of them.
    #[cfg(windows)]
    pub fn descriptor(&self) -> i32 {
        match self {
            FileReader::Disk(r) => r.from.get_ref().1,
            _ => 0,
        }
    }

    /// The file under a descriptor of the C library, which it owns.
    #[cfg(windows)]
    pub fn of_descriptor(fd: i32) -> FileReader {
        let from = Source(std::mem::ManuallyDrop::new(win::file_under(fd)), fd);
        FileReader::Disk(DiskReader { from: std::io::BufReader::new(from), held: Held { bytes: Vec::new(), end: false } })
    }
}

pub enum NativeVal {
    File(RefCell<Option<FileReader>>),
    /// `Arc(x)` / `Rc(x)`: a shared box (a clone is the same box)
    Arc(Value),
    /// `Mutex(x)` (false) / `RwLock(x)` (true): the value behind a lock
    /// (lock/read/write wait while another task's guard holds it)
    Lock(RefCell<Value>, bool),
    /// a lock guard: the Lock native + kind (0 mutex, 1 read, 2 write)
    Guard(Rc<NativeVal>, u8),
    /// a leaf async operation's future (sleep, gather, a socket op)
    Future(aio::AioFuture),
    /// a TCP listener or connection (std.net)
    Socket(RefCell<aio::Sock>, std::cell::Cell<f64>),
    /// a compiled pattern (std.re)
    Regex(sci::Regex),
    /// a compressed file (std.gzip)
    Gz(RefCell<sci::Gz>),
    /// `Channel(capacity)`: a queue between tasks (a clone is the same
    /// queue)
    Chan(sched::ChanVal),
    /// `Atomic(x)`: an int shared between tasks
    Atomic(std::cell::Cell<i64>),
    /// a generator (src/interp/gen.rs)
    Gen(gen::GenVal),
}

/// std.sync deref: the value behind an Arc/Rc box or a lock guard.
pub(crate) fn sync_deref(v: &Value) -> Option<Value> {
    if let Value::Native(n) = v {
        match n.as_ref() {
            NativeVal::Arc(inner) => return Some(inner.clone()),
            NativeVal::Guard(lock, _) => {
                if let NativeVal::Lock(cell, _) = lock.as_ref() {
                    return Some(cell.borrow().clone());
                }
            }
            _ => {}
        }
    }
    None
}

/// The std.sync methods handled on the box/lock/guard itself (every
/// other attribute derefs to the inner value).
pub(crate) fn is_sync_method(v: &Value, name: &str) -> bool {
    if let Value::Native(n) = v {
        return match n.as_ref() {
            NativeVal::Arc(_) => name == "clone",
            NativeVal::Lock(_, false) => name == "lock",
            NativeVal::Lock(_, true) => name == "read" || name == "write",
            NativeVal::Guard(..) => name == "get" || name == "set",
            _ => false,
        };
    }
    false
}

// ---------- signals (control flow + pat exceptions) ----------

#[derive(Clone)]
pub enum Signal {
    Return(Value),
    Break,
    Continue,
    /// The declared error channel: catchable by `try`/`except`.
    Raise(Value),
    /// The panic channel: undeclared, *uncatchable* by `try`/`except`
    /// (not even bare `except:`). Reported at the runtime boundary
    /// (main, REPL). Panics still unwind (drops run).
    Panic(Value),
}

pub type InterpResult<T> = Result<T, Signal>;

// ---------- environment ----------

pub struct Slot {
    pub value: Option<Value>,
    pub mutable: bool,
    /// Does the binding hold a mutable borrow (`var T` param)? It can
    /// be mutated through (method call / field / index assign) but not
    /// rebound — mirroring the checker's `Binding { mutable: false,
    /// borrow: Mut }`.
    pub mut_borrow: bool,
    /// Does the binding own its value (vs. hold a shared borrow)?
    pub owned: bool,
    /// A `var T` param's last new value (`o.take()` assigns the place),
    /// which the call writes back to the caller's place (kept apart: the
    /// scope's end clears the slots).
    pub rebound: Option<Value>,
}

pub struct Env {
    vars: RefCell<HashMap<String, Slot>>,
    /// Declaration order of this scope's bindings (for drop order).
    order: RefCell<Vec<String>>,
    parent: Option<Rc<Env>>,
}

impl Env {
    fn new(parent: Option<Rc<Env>>) -> Rc<Env> {
        Rc::new(Env {
            vars: RefCell::new(HashMap::new()),
            order: RefCell::new(Vec::new()),
            parent,
        })
    }

    fn child(self: &Rc<Env>) -> Rc<Env> {
        Env::new(Some(self.clone()))
    }

    fn get(self: &Rc<Env>, name: &str) -> InterpResult<Value> {
        if let Some(slot) = self.vars.borrow().get(name) {
            return slot
                .value
                .clone()
                .ok_or_else(|| Signal::Panic(exception("RuntimeError", &format!("use of moved value `{}`", name))));
        }
        if let Some(p) = &self.parent {
            return p.get(name);
        }
        Err(Signal::Panic(exception("NameError", &format!("undefined global `{}`", name))))
    }

    fn define(self: &Rc<Env>, name: &str, value: Value, mutable: bool) {
        self.define_with(name, value, mutable, true);
    }

    /// Define a binding, recording whether it owns its value (vs. holds a
    /// shared borrow) and its declaration order (for drop order).
    fn define_with(self: &Rc<Env>, name: &str, value: Value, mutable: bool, owned: bool) {
        self.vars.borrow_mut().insert(
            name.to_string(),
            Slot { value: Some(value), mutable, mut_borrow: false, owned, rebound: None },
        );
        self.order.borrow_mut().push(name.to_string());
    }

    /// Define a `var T` param binding: a mutable borrow — mutation
    /// through is allowed, rebinding is not (it is a borrow, so it does
    /// not own its value and is not dropped).
    fn define_mut_borrow(self: &Rc<Env>, name: &str, value: Value) {
        self.vars.borrow_mut().insert(
            name.to_string(),
            Slot { value: Some(value), mutable: false, mut_borrow: true, owned: false, rebound: None },
        );
        self.order.borrow_mut().push(name.to_string());
    }

    /// Set whether a binding owns its value.
    fn set_owned(self: &Rc<Env>, name: &str, owned: bool) {
        if let Some(slot) = self.vars.borrow_mut().get_mut(name) {
            slot.owned = owned;
        }
    }

    /// This scope's live bindings in declaration order (for drop order).
    fn bindings_in_order(self: &Rc<Env>) -> Vec<(String, Value)> {
        let vars = self.vars.borrow();
        self.order
            .borrow()
            .iter()
            .filter_map(|n| {
                vars.get(n)
                    .and_then(|s| s.value.clone())
                    .map(|v| (n.clone(), v))
            })
            .collect()
    }

    /// Is the binding `name` mutable (`var`)? `None` if not found.
    fn is_mutable(self: &Rc<Env>, name: &str) -> Option<bool> {
        if let Some(slot) = self.vars.borrow().get(name) {
            return Some(slot.mutable);
        }
        if let Some(p) = &self.parent {
            return p.is_mutable(name);
        }
        None
    }

    /// Can the binding be mutated in place (mutating method call, field
    /// or index assign)? A `var` binding or `var self` receiver: yes. A
    /// `var T` param (a mutable borrow): yes — but it cannot be
    /// rebound (`is_mutable` stays false).
    fn can_mutate_through(self: &Rc<Env>, name: &str) -> Option<bool> {
        if let Some(slot) = self.vars.borrow().get(name) {
            return Some(slot.mutable || slot.mut_borrow);
        }
        if let Some(p) = &self.parent {
            return p.can_mutate_through(name);
        }
        None
    }

    fn assign(self: &Rc<Env>, name: &str, value: Value) -> InterpResult<()> {
        self.assign_with(name, value, true)
    }

    fn assign_with(self: &Rc<Env>, name: &str, value: Value, owned: bool) -> InterpResult<()> {
        if self.vars.borrow().contains_key(name) {
            let mut vars = self.vars.borrow_mut();
            let slot = vars.get_mut(name).unwrap();
            // a `var T` param: the caller's place, given its new value at
            // the call's end (spec/ownership.md §4)
            if slot.mut_borrow {
                slot.rebound = Some(value.clone());
                slot.value = Some(value);
                return Ok(());
            }
            if !slot.mutable {
                return Err(Signal::Panic(exception(
                    "TypeError",
                    &format!("cannot assign to immutable binding `{}`", name),
                )));
            }
            slot.value = Some(value);
            slot.owned = owned;
            return Ok(());
        }
        if let Some(p) = &self.parent {
            return p.assign_with(name, value, owned);
        }
        // not found anywhere: define an immutable binding in the current scope
        self.define_with(name, value, false, owned);
        Ok(())
    }

    /// Assign a binding (as `assign`), giving back the value an owning
    /// binding held: the assignment replaced it, to be dropped.
    fn assign_replacing(self: &Rc<Env>, name: &str, value: Value) -> InterpResult<Option<Value>> {
        let old = {
            let vars = self.vars.borrow();
            match vars.get(name) {
                Some(slot) if slot.owned && slot.mutable && !slot.mut_borrow => slot.value.clone(),
                Some(_) => None,
                None => {
                    drop(vars);
                    return match &self.parent {
                        Some(p) => p.assign_replacing(name, value),
                        None => self.assign(name, value).map(|_| None),
                    };
                }
            }
        };
        self.assign(name, value)?;
        Ok(old)
    }

    fn take(self: &Rc<Env>, name: &str) -> InterpResult<Value> {
        if self.vars.borrow().contains_key(name) {
            let mut vars = self.vars.borrow_mut();
            let slot = vars.get_mut(name).unwrap();
            return slot
                .value
                .take()
                .ok_or_else(|| Signal::Panic(exception("RuntimeError", &format!("use of moved value `{}`", name))));
        }
        if let Some(p) = &self.parent {
            return p.take(name);
        }
        Err(Signal::Panic(exception("NameError", &format!("undefined global `{}`", name))))
    }

    /// Take this scope's binding value if present (`None` if the binding
    /// was moved out or `del`et). MIR drop elaboration: the static drop
    /// list may name bindings already moved on some path.
    fn take_if_present(self: &Rc<Env>, name: &str) -> Option<Value> {
        self.vars.borrow_mut().get_mut(name).and_then(|s| s.value.take())
    }

    /// The value a binding of this scope still holds.
    fn own_value(self: &Rc<Env>, name: &str) -> Option<Value> {
        self.vars.borrow().get(name).and_then(|s| s.value.clone())
    }

    /// Take every value still in this scope's slots (the scope is
    /// ending: its borrows let go of the values they hold), the last
    /// declared first.
    fn take_values(self: &Rc<Env>) -> Vec<Value> {
        let order = self.order.borrow();
        let mut vars = self.vars.borrow_mut();
        let mut out: Vec<Value> = order.iter().rev().filter_map(|n| vars.get_mut(n).and_then(|s| s.value.take())).collect();
        out.extend(vars.values_mut().filter_map(|s| s.value.take()));
        out
    }
}

// ---------- helpers ----------

/// The interpreter's implementation of a stdlib table function
/// (src/stdlib.rs).
fn table_builtin(name: &str) -> Option<NativeFn> {
    match name {
        "__native" => Some(builtins::bi_native),
        "time_ns" => Some(builtins::bi_time_ns),
        "local_utc_offset" => Some(builtins::bi_local_utc_offset),
        _ => sci::table_builtin(name).or_else(|| array::table_builtin(name)),
    }
}

fn exception(type_name: &str, message: &str) -> Value {
    Value::Exception(Rc::new(ExceptionVal { type_name: type_name.to_string(), message: message.to_string() }))
}

/// An implicit runtime fault (TypeError, IndexError, RuntimeError, ...) — the
/// panic channel: undeclared, uncatchable. The static checkers reject the
/// programs that would reach these; the interpreter keeps them as a
/// safety net.
fn type_error(msg: String) -> Signal {
    Signal::Panic(exception("TypeError", &msg))
}

/// Homogeneous collections (spec/types.md): the element type is fixed by
/// the first element; adding a different type is a TypeError. The checker
/// enforces this statically; the prototype enforces it at runtime.
/// `existing` is the collection's first element (None for an empty one).
/// Is the value function-like (a closure, a function, a builtin, a
/// bound method)? The checker's function types are structural, so any
/// two function-like values are compatible in a homogeneous collection
/// (the runtime check is a safety net — the checker is the authority).
fn is_fn_like(v: &Value) -> bool {
    matches!(
        v,
        Value::MirClosure(_)
            | Value::MirFunction(_)
            | Value::Builtin(..)
            | Value::BoundMethod(_)
    )
}

fn check_elem(coll: &str, existing: Option<&Value>, new: &Value) -> InterpResult<()> {
    if let Some(first) = existing {
        if type_name(first) != type_name(new) && !(is_fn_like(first) && is_fn_like(new)) {
            return Err(type_error(format!(
                "cannot add {} to {}[{}]",
                type_name(new),
                coll,
                type_name(first)
            )));
        }
    }
    Ok(())
}

/// Methods with a `var self` receiver (spec/stdlib.md): calling one
/// requires a mutable (`var`) receiver binding (spec/ownership.md).
fn is_mutating_method(name: &str) -> bool {
    matches!(
        name,
        "append" | "insert" | "pop" | "reserve" | "clear" | "set" | "add" | "remove" | "write" | "read_line" | "read" | "lines" | "close" | "skip_line"
    )
}

/// The root binding name of a receiver expression (`self.items[0]` →
/// `self`), or None for temporaries (`get_list().append(...)`).
fn root_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => root_name(value),
        _ => None,
    }
}

/// Is a value `Copy` (plain data)? Used to decide whether `x = y`
/// copies (x owns) or borrows (x does not own).
fn value_is_copy(v: &Value) -> bool {
    matches!(v, Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Char(_) | Value::Str(_) | Value::Ptr(_))
}

/// Does a binding own the value assigned from `value`? `x = y` copies if
/// `y: Copy`, else x is a shared borrow; `move y` transfers; literals,
/// calls, and place accesses are owned.
fn binding_owned(value: &Expr, v: &Value) -> bool {
    match &value.kind {
        ExprKind::Paren(inner) => binding_owned(inner, v),
        ExprKind::Move { .. } => true,
        ExprKind::Name(_) => value_is_copy(v),
        _ => true,
    }
}

fn type_name(v: &Value) -> String {
    match v {
        Value::Int(_) => "int".to_string(),
        Value::Float(_) => "float".to_string(),
        Value::IntN(k, _) | Value::FloatN(k, _) => k.name().to_string(),
        Value::Simd(_) => "simd".to_string(),
        Value::Array(_) => "ndarray".to_string(),
        Value::Bool(_) => "bool".to_string(),
        Value::None => "none".to_string(),
        Value::Str(_) => "str".to_string(),
        Value::Char(_) => "char".to_string(),
        Value::List(_) => "list".to_string(),
        Value::Dict(_) => "dict".to_string(),
        Value::Set(_) => "set".to_string(),
        Value::Tuple(_) => "tuple".to_string(),
        Value::Range(..) => "range".to_string(),
        Value::Class(s) => s.def.name.clone(),
        Value::Enum(e) => e.enum_name.clone(),
        Value::Exception(e) => e.type_name.clone(),
        Value::MirClosure(_) => "closure".to_string(),
        Value::MirFunction(f) => format!("fn {}", f.def.name),
        Value::Builtin(n, _) => format!("fn {}", n),
        Value::BoundMethod(_) => "method".to_string(),
        Value::Task(_) => "task".to_string(),
        Value::MirFuture(_) => "future".to_string(),
        Value::Type(_) => "type".to_string(),
        Value::Module(_) => "module".to_string(),
        Value::Native(n) => match n.as_ref() {
            NativeVal::Regex(_) => "Regex".to_string(),
            NativeVal::Gz(_) => "GzFile".to_string(),
            NativeVal::Chan(_) => "Channel".to_string(),
            NativeVal::Atomic(_) => "Atomic".to_string(),
            NativeVal::Gen(_) => "Iterator".to_string(),
            _ => "native".to_string(),
        },
        Value::Ptr(_) => "ptr".to_string(),
        Value::ExternFn(f) => format!("fn {}", f.name),
    }
}

/// `range(0, 3)`, `range(0, 10, 2)`: the call that builds it.
pub(crate) fn range_display(start: i64, stop: i64, step: i64) -> String {
    if step == 1 {
        format!("range({}, {})", start, stop)
    } else {
        format!("range({}, {}, {})", start, stop, step)
    }
}

/// The number of values a `range(start, stop, step)` yields, exact (up
/// to 2^64 - 1, beyond an int's range).
pub(crate) fn range_count(start: i64, stop: i64, step: i64) -> i128 {
    let (start, stop, step) = (start as i128, stop as i128, step as i128);
    let n = if step > 0 { (stop - start + step - 1) / step } else { (start - stop - step - 1) / -step };
    n.max(0)
}

/// The number of values a `range(start, stop, step)` yields, saturated
/// at `i64::MAX` (a count beyond is never reached by an index or a loop;
/// `len()` reports it as an overflow).
pub(crate) fn range_len(start: i64, stop: i64, step: i64) -> i64 {
    i64::try_from(range_count(start, stop, step)).unwrap_or(i64::MAX)
}

/// A range's value at position `i` (within its count): exact even
/// where `i * step` alone leaves an int's range.
pub(crate) fn range_value(start: i64, step: i64, i: i128) -> i64 {
    (start as i128 + i * step as i128) as i64
}

/// Is `x` one of the values of a `range(start, stop, step)`?
pub(crate) fn range_contains(start: i64, stop: i64, step: i64, x: i64) -> bool {
    let inside = if step > 0 { start <= x && x < stop } else { stop < x && x <= start };
    inside && (x as i128 - start as i128) % step as i128 == 0
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::None => false,
        Value::Int(i) => *i != 0,
        Value::IntN(_, b) => *b != 0,
        Value::FloatN(_, f) => *f != 0.0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => !l.borrow().is_empty(),
        Value::Dict(d) => !d.borrow().is_empty(),
        Value::Set(s) => !s.borrow().is_empty(),
        Value::Tuple(t) => !t.is_empty(),
        Value::Range(a, b, c) => range_len(*a, *b, *c) > 0,
        _ => true,
    }
}

fn value_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Ptr(x), Value::Ptr(y)) => x.addr() == y.addr(),
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        // an int and a float compare as numbers (a generic's instance:
        // the checker widens them elsewhere), as the runtime's
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => *x as f64 == *y,
        (Value::IntN(k, x), Value::IntN(j, y)) => k == j && x == y,
        (Value::Simd(x), Value::Simd(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| value_eq(a, b)),
        (Value::Array(x), Value::Array(y)) => array::equal(x, y),
        (Value::FloatN(k, x), Value::FloatN(j, y)) => k == j && x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::None, Value::None) => true,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Char(x), Value::Char(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| value_eq(a, b))
        }
        (Value::Tuple(x), Value::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| value_eq(a, b))
        }
        // equal as the sequences they denote
        (Value::Range(a, b, c), Value::Range(x, y, z)) => {
            let n = range_count(*a, *b, *c);
            n == range_count(*x, *y, *z) && (n == 0 || a == x) && (n <= 1 || c == z)
        }
        (Value::Set(x), Value::Set(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().all(|a| y.iter().any(|b| value_eq(a, b)))
        }
        (Value::Dict(x), Value::Dict(y)) => {
            let x = x.borrow();
            let y = y.borrow();
            x.len() == y.len() && x.iter().all(|(k, v)| y.iter().any(|(k2, v2)| value_eq(k, k2) && value_eq(v, v2)))
        }
        (Value::Class(x), Value::Class(y)) => {
            if x.def.name != y.def.name {
                return false;
            }
            let x = x.fields.borrow();
            let y = y.fields.borrow();
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map_or(false, |v2| value_eq(v, v2)))
        }
        (Value::Enum(x), Value::Enum(y)) => {
            x.enum_name == y.enum_name
                && x.variant == y.variant
                && x.payload.len() == y.payload.len()
                && x.payload.iter().zip(y.payload.iter()).all(|(a, b)| value_eq(a, b))
        }
        (Value::Exception(x), Value::Exception(y)) => x.type_name == y.type_name && x.message == y.message,
        (Value::Type(x), Value::Type(y)) => type_kind_eq(&x.kind, &y.kind),
        _ => false,
    }
}

/// The panic (or type error) a fixed-width operation's failure raises
/// — the one the `int` operation raises in the same case.
pub(crate) fn num_signal(e: crate::num::NumErr) -> Signal {
    match e {
        crate::num::NumErr::NegExp => type_error("negative exponent".to_string()),
        _ => {
            let (t, m) = e.panic();
            Signal::Panic(exception(t, m))
        }
    }
}

/// `k(v)`: a conversion to a fixed-width type (checked).
pub(crate) fn num_convert(k: crate::num::Num, v: &Value) -> InterpResult<Value> {
    use crate::num::{from_float, from_int};
    let bits = match v {
        Value::Int(i) => from_int(k, *i as i128),
        Value::Bool(b) => from_int(k, *b as i128),
        Value::IntN(j, b) => from_int(k, j.value(*b)),
        Value::Float(f) | Value::FloatN(_, f) => from_float(k, *f),
        other => return Err(type_error(format!("cannot convert {} to {}", type_name(other), k.name()))),
    }
    .map_err(num_signal)?;
    Ok(if k.is_float() { Value::FloatN(k, f64::from_bits(bits as u64)) } else { Value::IntN(k, bits) })
}

/// The name a value shows: a name qualified by its module (`geo.Vec2`,
/// linked so when two modules define a `Vec2`) without the module, an
/// instance of a generic class (`Pair[int, str]`) without its arguments.
pub fn shown_name(name: &str) -> &str {
    let head = name.find('[').unwrap_or(name.len());
    match name[..head].rfind('.') {
        Some(i) => &name[i + 1..head],
        None => &name[..head],
    }
}

pub fn to_display(v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        Value::IntN(k, b) => k.value(*b).to_string(),
        Value::Simd(l) => format!("simd[{}]", l.iter().map(to_display).collect::<Vec<_>>().join(", ")),
        Value::Array(a) => array::display(a),
        Value::FloatN(k, f) => k.display_float(*f),
        Value::Float(f) => {
            if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
                format!("{:.1}", f)
            } else if f.is_finite() {
                crate::num::shortest_f64(*f)
            } else if f.is_nan() {
                "nan".to_string()
            } else {
                format!("{}", f)
            }
        }
        Value::Bool(b) => b.to_string(),
        Value::None => "none".to_string(),
        Value::Str(s) => s.to_string(),
        Value::Char(c) => c.to_string(),
        Value::List(l) => {
            let items = l.borrow().iter().map(to_display).collect::<Vec<_>>().join(", ");
            format!("[{}]", items)
        }
        Value::Dict(d) => {
            let items = d
                .borrow()
                .iter()
                .map(|(k, v)| format!("{}: {}", to_display(k), to_display(v)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{}}}", items)
        }
        Value::Set(s) => {
            let items = s.borrow().iter().map(to_display).collect::<Vec<_>>().join(", ");
            format!("{{{}}}", items)
        }
        Value::Tuple(t) => {
            let items = t.iter().map(to_display).collect::<Vec<_>>().join(", ");
            format!("({})", items)
        }
        Value::Range(a, b, c) => range_display(*a, *b, *c),
        Value::Class(s) => {
            let fields = s
                .def
                .fields
                .iter()
                .map(|f| {
                    let v = s.fields.borrow().get(&f.name).cloned().unwrap_or(Value::None);
                    format!("{} = {}", f.name, to_display(&v))
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}({})", shown_name(&s.def.name), fields)
        }
        Value::Enum(e) => {
            if e.payload.is_empty() {
                shown_name(&e.variant).to_string()
            } else {
                let items = e.payload.iter().map(to_display).collect::<Vec<_>>().join(", ");
                format!("{}({})", shown_name(&e.variant), items)
            }
        }
        Value::Exception(e) => format!("{}(\"{}\")", e.type_name, e.message),
        Value::MirClosure(_) => "<lambda>".to_string(),
        Value::MirFunction(f) => format!("<fn {}>", f.def.name),
        Value::Builtin(n, _) => format!("<fn {}>", n),
        Value::BoundMethod(b) => format!("<method of {}>", type_name(&b.receiver)),
        Value::Task(_) => "<task>".to_string(),
        Value::MirFuture(_) => "<future>".to_string(),
        Value::Type(t) => type_kind_name(t),
        Value::Module(_) => "<module>".to_string(),
        Value::Native(n) => match n.as_ref() {
            NativeVal::Arc(inner) => to_display(inner),
            NativeVal::Lock(cell, false) => format!("Mutex({})", to_display(&cell.borrow())),
            NativeVal::Lock(cell, true) => format!("RwLock({})", to_display(&cell.borrow())),
            NativeVal::Guard(..) => match sync_deref(v) {
                Some(inner) => to_display(&inner),
                None => "<guard>".to_string(),
            },
            NativeVal::Regex(_) => "<Regex>".to_string(),
            NativeVal::Gz(_) => "<GzFile>".to_string(),
            NativeVal::Chan(c) => format!("Channel({})", c.items.borrow().len()),
            NativeVal::Atomic(a) => format!("Atomic({})", a.get()),
            NativeVal::Gen(_) => "<generator>".to_string(),
            _ => "<native>".to_string(),
        },
        Value::Ptr(p) => if p.addr() == 0 { "<null>" } else { "<ptr>" }.to_string(),
        Value::ExternFn(f) => format!("<fn {}>", f.name),
    }
}

fn type_kind_name(t: &TypeVal) -> String {
    match &t.kind {
        TypeKind::Class(s) => s.name.clone(),
        TypeKind::Enum(e) => e.name.clone(),
        TypeKind::Variant { variant, .. } => variant.clone(),
        TypeKind::Builtin(n) => n.to_string(),
        TypeKind::Named(n) => n.clone(),
    }
}

fn type_kind_eq(a: &TypeKind, b: &TypeKind) -> bool {
    match (a, b) {
        (TypeKind::Builtin(x), TypeKind::Builtin(y)) => x == y,
        (TypeKind::Class(x), TypeKind::Class(y)) => x.name == y.name,
        (TypeKind::Enum(x), TypeKind::Enum(y)) => x.name == y.name,
        (TypeKind::Variant { variant: x, .. }, TypeKind::Variant { variant: y, .. }) => x == y,
        (TypeKind::Named(x), TypeKind::Named(y)) => x == y,
        _ => false,
    }
}

fn type_expr_name(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Name(n) => n.clone(),
        TypeExpr::Generic { name, .. } => name.clone(),
        TypeExpr::Ref(inner) | TypeExpr::MutRef(inner) | TypeExpr::Own(inner) => type_expr_name(inner),
        TypeExpr::Tuple(_) => "tuple".to_string(),
        TypeExpr::Function { .. } => "fn".to_string(),
        TypeExpr::Const(v) => v.to_string(),
        TypeExpr::Expr(e) => crate::ast::const_text(e),
        TypeExpr::Constrained { base, .. } => type_expr_name(base),
    }
}

/// The trait a method implements, from its `@trait(Name)` decorator.
fn method_trait(decorators: &[Decorator]) -> Option<String> {
    decorators
        .iter()
        .find(|d| d.name == "trait")
        .and_then(|d| d.arg.as_ref().map(type_expr_name))
}

fn op_symbol(op: OpSig) -> &'static str {
    match op {
        OpSig::Add => "+",
        OpSig::Sub => "-",
        OpSig::Mul => "*",
        OpSig::Div => "/",
        OpSig::FloorDiv => "//",
        OpSig::Mod => "%",
        OpSig::Pow => "**",
        OpSig::BitXor => "^",
        OpSig::BitAnd => "&",
        OpSig::BitOr => "|",
        OpSig::Shl => "<<",
        OpSig::Shr => ">>",
        OpSig::Lt => "<",
        OpSig::Gt => ">",
        OpSig::LtEq => "<=",
        OpSig::GtEq => ">=",
        OpSig::Eq => "==",
        OpSig::NotEq => "!=",
        OpSig::Index => "[]",
        OpSig::BitNot => "~",
        OpSig::Call => "()",
    }
}

fn binop_trait(op: BinOp) -> (&'static str, &'static str) {
    match op {
        BinOp::Add => ("Add", "+"),
        BinOp::Sub => ("Sub", "-"),
        BinOp::Mul => ("Mul", "*"),
        BinOp::Div => ("Div", "/"),
        BinOp::FloorDiv => ("FloorDiv", "//"),
        BinOp::Mod => ("Mod", "%"),
        BinOp::Pow => ("Pow", "**"),
        BinOp::BitXor => ("BitXor", "^"),
        BinOp::BitAnd => ("BitAnd", "&"),
        BinOp::BitOr => ("BitOr", "|"),
        BinOp::Shl => ("Shl", "<<"),
        BinOp::Shr => ("Shr", ">>"),
    }
}

fn compop_trait(op: CompOp) -> (&'static str, &'static str) {
    match op {
        CompOp::Eq => ("Eq", "=="),
        CompOp::NotEq => ("Eq", "!="),
        CompOp::Lt => ("Ord", "<"),
        CompOp::Gt => ("Ord", ">"),
        CompOp::LtEq => ("Ord", "<="),
        CompOp::GtEq => ("Ord", ">="),
        CompOp::In | CompOp::NotIn => ("Contains", "in"),
    }
}

/// A native function's arity check: `n` arguments, else a TypeError
/// naming the function (a native function indexes its arguments after
/// it).
pub(crate) fn arity(args: &[Value], n: usize, name: &str) -> InterpResult<()> {
    if args.len() != n {
        return Err(type_error(format!("{}() takes {} argument{}, got {}", name, n, if n == 1 { "" } else { "s" }, args.len())));
    }
    Ok(())
}

fn one_arg(args: Vec<Value>, name: &str) -> InterpResult<Value> {
    if args.len() != 1 {
        return Err(type_error(format!("{}() takes exactly 1 argument", name)));
    }
    Ok(args.into_iter().next().unwrap())
}

fn enum_val(enum_name: &str, variant: &str, payload: Vec<Value>) -> Value {
    Value::Enum(Rc::new(EnumVal { enum_name: enum_name.to_string(), variant: variant.to_string(), payload }))
}

// ---------- interpreter ----------

pub struct Interp {
    /// `main`'s `int` result: the program's exit status
    pub exit_code: Option<i64>,
    globals: Rc<Env>,
    classes: HashMap<String, Rc<ClassDef>>,
    enums: HashMap<String, Rc<EnumDef>>,
    traits: Vec<String>,
    /// Methods of classes/enums defined in lowered MIR (the production
    /// `pat run` path): inherent methods and trait impls, keyed like
    /// `inherent`/`trait_impls`.
    mir_inherent: HashMap<String, HashMap<String, Rc<MirFuncVal>>>,
    mir_trait_impls: HashMap<(String, String), HashMap<String, Rc<MirFuncVal>>>,
    modules: HashMap<String, Rc<HashMap<String, Value>>>,
    out: RefCell<String>,
    /// stderr lines (`eprint`) with the stdout offset at which each was
    /// emitted, so `emit_output` replays both streams in program order
    pub(crate) err: RefCell<Vec<(usize, String)>>,
    /// The program's output goes to the process's streams as it is
    /// written (`pat run --interp`; `set_live`): stderr at once, stdout
    /// line by line on a terminal, in blocks otherwise. Off, both are
    /// kept until `emit_output` (tests, the REPL, notebooks).
    live: bool,
    /// Under `live`: stdout is a terminal.
    out_tty: bool,
    /// Script arguments returned by `argv()` — process args minus the
    /// binary name by default; `pat run <file> [args...]` replaces them
    /// with the args after the file.
    argv: Vec<String>,
    /// Every task created by this interpreter (spawn order), for the
    /// detached-failure report at program end.
    tasks: Vec<Rc<TaskVal>>,
    /// the lock guards alive (weakly held) and the context holding
    /// each: a lock held by another context waits; a panic poisons the
    /// locks of its own context's guards still alive when it is first
    /// seen
    live_guards: Vec<(std::rc::Weak<NativeVal>, usize)>,
    /// the tasks' contexts and which one runs (src/interp/sched.rs)
    sched: sched::Sched,
    /// the async executor running (inside `block_on`)
    exec: Option<Box<aio::Exec>>,
    /// std.future's Events (runtime/std/future.pat), by handle; the
    /// executors running (their ids, the innermost last) and the last id
    events: aio::Events,
    /// the locks a panic left poisoned, weakly held: a poisoned lock
    /// still goes (its value dropped) with its last holder, and its
    /// address is not reused while the entry is kept
    poisoned_locks: Vec<std::rc::Weak<NativeVal>>,
    /// The persistent type/borrow checker for the REPL (MIR increment 3:
    /// snippets are checked before interpretation). Created lazily on the
    /// first snippet; unused by `pat run` (which checks the whole file).
    checker: Option<crate::check::Checker>,
    /// the values of box type stored through a `ptr[T]`, by address
    /// (src/interp/ptr.rs)
    ptr_boxes: std::collections::BTreeMap<usize, Value>,
    /// the bytes of each block `alloc` and `resize` made (a free drops
    /// its box elements' entries)
    ptr_blocks: HashMap<usize, usize>,
    /// the addresses `static_alloc` gave: no `free` or `resize` takes one
    ptr_statics: std::collections::HashSet<usize>,
    /// the tables whose address the program takes (codegen::table_addresses):
    /// their data, and the address of the ones asked for
    tables: HashMap<String, Vec<u8>>,
    ptr_tables: HashMap<String, usize>,
    /// The `var T` params the last returning function rebound: the
    /// function, and each param's position and final value (written back
    /// to the call's argument place)
    var_out: Option<(Rc<MirFuncVal>, Vec<(usize, Value)>)>,
    /// the running generators' yielders, the innermost last
    /// (src/interp/gen.rs): each one lives on the stack of a generator
    /// whose body is running (it is popped before the generator
    /// suspends and when its body ends or unwinds)
    gen_yielders: Vec<*const gen::GenYielder>,
    /// unique among the interpreters of the process (see `Home`)
    id: u64,
}

/// Where a coroutine (a generator, a task, a future of an executor)
/// reaches its interpreter: the one that started it, at the place it
/// was then. The coroutine's frames hold that place; it is resumed only
/// by that interpreter at that place (`Interp::is_home`), so an
/// interpreter moved or dropped since, or another one, never runs it.
#[derive(Clone, Copy)]
pub(crate) struct Home {
    id: u64,
    at: *const Interp,
}

static NEXT_INTERP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Interp {
    pub fn new() -> Interp {
        let globals = Env::new(None);
        let mut interp = Interp {
            exit_code: None,
            globals,
            classes: HashMap::new(),
            enums: HashMap::new(),
            traits: Vec::new(),
            mir_inherent: HashMap::new(),
            mir_trait_impls: HashMap::new(),
            modules: HashMap::new(),
            out: RefCell::new(String::new()),
            err: RefCell::new(Vec::new()),
            live: false,
            out_tty: false,
            argv: std::env::args().skip(1).collect(),
            tasks: Vec::new(),
            live_guards: Vec::new(),
            sched: sched::Sched::default(),
            exec: None,
            events: aio::Events::default(),
            poisoned_locks: Vec::new(),
            checker: None,
            ptr_boxes: std::collections::BTreeMap::new(),
            ptr_blocks: HashMap::new(),
            ptr_statics: std::collections::HashSet::new(),
            tables: HashMap::new(),
            ptr_tables: HashMap::new(),
            var_out: None,
            gen_yielders: Vec::new(),
            id: NEXT_INTERP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        };
        interp.install_prelude();
        interp
    }

    /// This interpreter, here: the home of the coroutines it starts now.
    pub(crate) fn home(&self) -> Home {
        Home { id: self.id, at: self }
    }

    /// Is this the interpreter that started a coroutine of home `h`,
    /// still at the place it was then? (Only then may it be resumed: its
    /// frames hold that place.)
    pub(crate) fn is_home(&self, h: Home) -> bool {
        self.id == h.id && std::ptr::eq(self, h.at)
    }

    /// Write the program's output to the process's streams as it goes,
    /// as the compiled programs and Python do: what `eprint` writes at
    /// once (after the stdout written before it), stdout at each line
    /// on a terminal and in blocks of 64 KiB otherwise (the rest at
    /// exit). A program killed has shown its stderr.
    pub fn set_live(&mut self) {
        use std::io::IsTerminal;
        self.live = true;
        self.out_tty = std::io::stdout().is_terminal();
    }

    /// After a write to the buffers: under `live`, what is due goes out
    /// (`now`: everything, after an `eprint` line or before a read).
    pub(crate) fn output_written(&mut self, now: bool) {
        if self.live && (now || self.out_tty || self.out.borrow().len() >= 1 << 16) {
            self.emit_output();
        }
    }

    /// Set the arguments returned by `argv()` (used by `pat run`).
    pub fn set_argv(&mut self, args: Vec<String>) {
        self.argv = args;
    }

    /// The arguments returned by `argv()`.
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    pub fn output(&self) -> String {
        self.out.borrow().clone()
    }

    /// Drain the buffered output (the REPL flushes after each snippet).
    /// Write the buffered stdout and the `eprint` lines to the real
    /// streams, in program order; clears both buffers. When standard
    /// output refuses it, a program (`live`) ends as a compiled one does.
    pub fn emit_output(&mut self) {
        let Err(e) = self.write_output() else { return };
        if self.live && e.kind() != std::io::ErrorKind::WouldBlock {
            eprintln!("error: print: {}", e);
            end_process(1);
        }
    }

    /// `emit_output`, the first error of standard output given back: the
    /// `eprint` lines are written all the same.
    pub fn write_output(&mut self) -> std::io::Result<()> {
        use std::io::Write;
        let out = std::mem::take(&mut *self.out.borrow_mut());
        let err = std::mem::take(&mut *self.err.borrow_mut());
        let mut pos = 0;
        let stdout = std::io::stdout();
        let mut so = stdout.lock();
        let mut result = Ok(());
        for (at, line) in err {
            let at = at.min(out.len());
            let wrote = so.write_all(out[pos..at].as_bytes()).and_then(|_| so.flush());
            result = result.and(wrote);
            eprint!("{}", line);
            pos = at;
        }
        let wrote = so.write_all(out[pos..].as_bytes()).and_then(|_| so.flush());
        result.and(wrote)
    }

    pub fn take_output(&mut self) -> String {
        // the REPL: stderr lines go out immediately
        for (_, line) in std::mem::take(&mut *self.err.borrow_mut()) {
            eprint!("{}", line);
        }
        std::mem::take(&mut *self.out.borrow_mut())
    }

    /// Evaluate a REPL snippet in the global environment. The snippet is
    /// checked (type + borrow) in the persistent checker before
    /// interpretation, then interpreted via the MIR. Returns the value to
    /// echo when the snippet is a single
    /// expression statement (Python REPL behavior); `None` for statements
    /// and definitions.
    pub fn eval_snippet(&mut self, src: &str) -> Result<Option<Value>, Signal> {
        let tokens = crate::lexer::lex(src)
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        let module = crate::parser::parse(tokens)
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        // check the snippet in the persistent checker (commits only on
        // success: a failed snippet leaves no partial state)
        let checker = self.checker.get_or_insert_with(crate::check::Checker::new);
        let mut hir = crate::hir::lower_snippet(&module, &checker.module_bindings())
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        // a pattern may name a variant of an earlier snippet's enum
        crate::hir::resolve_patterns(&mut hir, &checker.known_variants());
        // `C.make` of an earlier snippet's static method
        crate::hir::rewrite_static_calls(&mut hir, &|c, m| checker.is_static_method(c, m));
        if let Err(e) = checker.check_snippet(&hir) {
            return Err(Signal::Raise(exception(
                "TypeError",
                &format!("{}:{}: {}", e.span.line, e.span.col, e.message),
            )));
        }
        // interpret via the MIR (every construct lowers), typed: a
        // literal of a fixed-width type carries its value at that type
        let types = checker.take_types();
        // a lone expression statement echoes its value; its type is needed
        // to bind the value to `_` (the REPL's last-value variable)
        let lone_ty = match hir.stmts.as_slice() {
            [crate::hir::HirStmt { kind: crate::hir::HirStmtKind::Expr { expr }, .. }] => types.get(expr).cloned(),
            _ => None,
        };
        // the earlier snippets' globals: `n = 7` assigns an earlier `var n`
        let known: Vec<String> = self.globals.vars.borrow().keys().cloned().collect();
        let result = match crate::mir::lower_typed_with_globals(&hir, Some(&types), 0, &known) {
            Ok(mir) => self.run_mir_snippet(&mir),
            Err(e) => Err(Signal::Raise(exception("ParseError", &format!("MIR lowering: {}", e.message)))),
        };
        // Python's `_`: bind the echoed value as a mutable global, so later
        // snippets can read it and rebind it; a none value does not set it
        if let (Some(ty), Ok(Some(v))) = (&lone_ty, &result) {
            if !matches!(ty, crate::check::Type::None) && !matches!(v, Value::None) {
                self.globals.define("_", v.clone(), true);
                if let Some(c) = self.checker.as_mut() {
                    c.bind_repl_global("_", ty.clone());
                }
            }
        }
        result
    }

    /// The Display impl (`@trait(Display) def fmt(self) -> str`) of a
    /// class or enum value, if any.
    fn display_impl(&self, v: &Value) -> Option<DisplayImpl> {
        let tn = match v {
            Value::Class(s) => s.def.name.clone(),
            Value::Enum(e) => e.enum_name.clone(),
            _ => return None,
        };
        let key = ("Display".to_string(), tn);
        if let Some(f) = self.mir_trait_impls.get(&key).and_then(|ms| ms.get("fmt")).cloned() {
            return Some(DisplayImpl::Mir(f));
        }
        None
    }

    /// The text of a value for `print`, f-strings and `str()`: a class
    /// or enum with a Display impl prints through its `fmt`, every other
    /// value structurally (containers display their elements the same
    /// way).
    pub fn display_value(&mut self, v: &Value) -> InterpResult<String> {
        if let Some(imp) = self.display_impl(v) {
            let r = match imp {
                DisplayImpl::Mir(f) => self.call_mir_function(&f, vec![v.clone()])?,
            };
            return match r {
                Value::Str(s) => Ok(s.to_string()),
                other => Err(type_error(format!("Display::fmt must return a str, got {}", type_name(&other)))),
            };
        }
        match v {
            Value::List(l) => {
                let items: Vec<Value> = l.borrow().clone();
                let mut parts = Vec::new();
                for x in &items {
                    parts.push(self.display_value(x)?);
                }
                Ok(format!("[{}]", parts.join(", ")))
            }
            Value::Set(l) => {
                let items: Vec<Value> = l.borrow().clone();
                let mut parts = Vec::new();
                for x in &items {
                    parts.push(self.display_value(x)?);
                }
                Ok(format!("{{{}}}", parts.join(", ")))
            }
            Value::Dict(d) => {
                let items: Vec<(Value, Value)> = d.borrow().clone();
                let mut parts = Vec::new();
                for (k, x) in &items {
                    parts.push(format!("{}: {}", self.display_value(k)?, self.display_value(x)?));
                }
                Ok(format!("{{{}}}", parts.join(", ")))
            }
            Value::Range(a, b, c) => Ok(range_display(*a, *b, *c)),
            Value::Tuple(t) => {
                let mut parts = Vec::new();
                for x in t.iter() {
                    parts.push(self.display_value(x)?);
                }
                Ok(format!("({})", parts.join(", ")))
            }
            Value::Class(s) => {
                let mut parts = Vec::new();
                for f in &s.def.fields {
                    let fv = s.fields.borrow().get(&f.name).cloned().unwrap_or(Value::None);
                    parts.push(format!("{} = {}", f.name, self.display_value(&fv)?));
                }
                Ok(format!("{}({})", shown_name(&s.def.name), parts.join(", ")))
            }
            Value::Enum(e) if !e.payload.is_empty() => {
                let mut parts = Vec::new();
                for x in &e.payload {
                    parts.push(self.display_value(x)?);
                }
                Ok(format!("{}({})", shown_name(&e.variant), parts.join(", ")))
            }
            other => Ok(to_display(other)),
        }
    }

    /// A panic is under way: the mutex and write guards still alive
    /// leave their locks poisoned (their values may be half-updated); a
    /// later lock, read or write panics.
    pub(crate) fn poison_held_locks(&mut self) {
        let me = self.sched.current();
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.live_guards).into_iter().partition(|(_, c)| *c == me);
        self.live_guards = others;
        for (w, _) in mine {
            if let Some(g) = w.upgrade() {
                if let NativeVal::Guard(lock, kind) = g.as_ref() {
                    if *kind != 1 && !self.poisoned_locks.iter().any(|p| std::ptr::eq(p.as_ptr(), Rc::as_ptr(lock))) {
                        self.poisoned_locks.retain(|p| p.strong_count() > 0);
                        self.poisoned_locks.push(Rc::downgrade(lock));
                    }
                }
            }
        }
    }

    /// A task already complete, holding `result` (`spawn_blocking`'s
    /// work, a spawn whose arguments failed), registered for the
    /// detached-failure report.
    pub(crate) fn new_task(&mut self, result: Result<Value, Signal>, site: Option<crate::lexer::Span>) -> Value {
        let t = Rc::new(TaskVal::new(None, Some(result), site));
        self.tasks.push(t.clone());
        Value::Task(Rc::new(TaskHandle(t)))
    }

    /// The detached-failure report (program end): one line per task
    /// that failed and was never joined/awaited, in spawn order —
    /// `detached task failed: <TypeName>: <message>` for a declared
    /// error, `detached task failed: panic: <message>` for a panic. A
    /// failure is never swallowed.
    pub fn detached_report(&mut self) -> Vec<String> {
        let tasks: Vec<Rc<TaskVal>> = self.tasks.clone();
        let mut out = Vec::new();
        for t in tasks {
            if t.joined.get() {
                continue;
            }
            let failed = match t.result.borrow().as_ref() {
                Some(Err(sig)) => Some(sig.clone()),
                _ => None,
            };
            if let Some(sig) = failed {
                out.push(format!("detached task failed: {}", self.signal_message(&sig)));
            }
        }
        out
    }

    pub fn signal_message(&mut self, sig: &Signal) -> String {
        match sig {
            Signal::Raise(v) => self.value_error_message(v),
            Signal::Panic(v) => match v {
                // `panic("msg")` carries no fault type
                Value::Exception(e) if e.type_name == "Panic" => format!("panic: {}", e.message),
                other => format!("panic: {}", self.value_error_message(other)),
            },
            Signal::Return(_) => "return outside function".to_string(),
            Signal::Break => "break outside loop".to_string(),
            Signal::Continue => "continue outside loop".to_string(),
        }
    }

    pub(crate) fn value_error_message(&mut self, v: &Value) -> String {
        match v {
            Value::Exception(e) => format!("{}: {}", e.type_name, e.message),
            Value::Class(s) => {
                let tn = s.def.name.clone();
                let shown = shown_name(&tn);
                // `message` on a class defined in lowered MIR
                let func = self
                    .mir_trait_impls
                    .iter()
                    .find(|((_, t), ms)| *t == tn && ms.contains_key("message"))
                    .and_then(|(_, ms)| ms.get("message").cloned());
                if let Some(f) = func {
                    if let Ok(Value::Str(m)) = self.call_mir_function(&f, vec![v.clone()]) {
                        return format!("{}: {}", shown, m);
                    }
                }
                format!("{}: {}", shown, to_display(v))
            }
            other => to_display(other),
        }
    }

    // ----- prelude -----

    fn install_prelude(&mut self) {
        let g = self.globals.clone();
        let def = |name: &str, v: Value| g.define(name, v, false);

        def("print", Value::Builtin("print".into(), builtins::bi_print));
        def("eprint", Value::Builtin("eprint".into(), builtins::bi_eprint));
        def("read_line", Value::Builtin("read_line".into(), builtins::bi_read_line));
        def("flush", Value::Builtin("flush".into(), builtins::bi_flush));
        def("stdin", Value::Builtin("stdin".into(), builtins::bi_stdin));
        def("exists", Value::Builtin("exists".into(), builtins::bi_exists));
        def("remove", Value::Builtin("remove".into(), builtins::bi_remove));
        def("mkdir", Value::Builtin("mkdir".into(), builtins::bi_mkdir));
        def("makedirs", Value::Builtin("makedirs".into(), builtins::bi_makedirs));
        def("rename", Value::Builtin("rename".into(), builtins::bi_rename));
        def("list_dir", Value::Builtin("list_dir".into(), builtins::bi_list_dir));
        def("is_dir", Value::Builtin("is_dir".into(), builtins::bi_is_dir));
        def("is_file", Value::Builtin("is_file".into(), builtins::bi_is_file));
        def("is_link", Value::Builtin("is_link".into(), builtins::bi_is_link));
        def("stat", Value::Builtin("stat".into(), builtins::bi_stat));
        def("lstat", Value::Builtin("lstat".into(), builtins::bi_lstat));
        def("file_size", Value::Builtin("file_size".into(), builtins::bi_file_size));
        def("mtime", Value::Builtin("mtime".into(), builtins::bi_mtime));
        def("read_head", Value::Builtin("read_head".into(), builtins::bi_read_head));
        def("realpath", Value::Builtin("realpath".into(), builtins::bi_realpath));
        def("getcwd", Value::Builtin("getcwd".into(), builtins::bi_getcwd));
        def("file_mode", Value::Builtin("file_mode".into(), builtins::bi_file_mode));
        def("write_bytes", Value::Builtin("write_bytes".into(), builtins::bi_write_bytes));
        def("chmod", Value::Builtin("chmod".into(), builtins::bi_chmod));
        def("len", Value::Builtin("len".into(), builtins::bi_len));
        def("range", Value::Builtin("range".into(), builtins::bi_range));
        def("type", Value::Builtin("type".into(), builtins::bi_type));
        def("null", Value::Builtin("null".into(), builtins::bi_null));
        // a float of its IEEE 754 encoding
        def("float_from_bits", Value::Builtin("float_from_bits".into(), builtins::bi_float_from_bits));
        def("float32_from_bits", Value::Builtin("float32_from_bits".into(), builtins::bi_float32_from_bits));
        def("float16_from_bits", Value::Builtin("float16_from_bits".into(), builtins::bi_float16_from_bits));
        def("bfloat16_from_bits", Value::Builtin("bfloat16_from_bits".into(), builtins::bi_bfloat16_from_bits));
        // std.ptr: their element type is the call's (src/interp/ptr.rs)
        def("alloc", Value::Builtin("alloc".into(), builtins::bi_ptr_untyped));
        def("ptr_at", Value::Builtin("ptr_at".into(), builtins::bi_ptr_untyped));
        def("static_alloc", Value::Builtin("static_alloc".into(), builtins::bi_ptr_untyped));
        def("ptr_of", Value::Builtin("ptr_of".into(), builtins::bi_ptr_untyped));
        def(crate::codegen::TABLE_PTR, Value::Builtin(crate::codegen::TABLE_PTR.into(), builtins::bi_ptr_untyped));
        for f in ["size_of", "offset_of", crate::c_layout::PTR_FIELD, crate::c_layout::PTR_FIELD_PACKED, crate::c_layout::PTR_COPY] {
            def(f, Value::Builtin(f.into(), builtins::bi_ptr_untyped));
        }
        def(crate::codegen::STATIC_REGION, Value::Builtin(crate::codegen::STATIC_REGION.into(), builtins::bi_ptr_untyped));
        def("argv", Value::Builtin("argv".into(), builtins::bi_argv));
        def("getopt", Value::Builtin("getopt".into(), builtins::bi_getopt));
        def("perf_counter", Value::Builtin("perf_counter".into(), builtins::bi_perf_counter));
        def("exit", Value::Builtin("exit".into(), builtins::bi_exit));
        def("__files_settle", Value::Builtin("__files_settle".into(), builtins::bi_files_settle));
        for (n, f) in [
            ("__event_new", aio::bi_event_new as fn(&mut Interp, Vec<Value>) -> InterpResult<Value>),
            ("__event_free", aio::bi_event_free),
            ("__event_set", aio::bi_event_set),
            ("__event_clear", aio::bi_event_clear),
            ("__event_is_set", aio::bi_event_is_set),
            ("__event_wait", aio::bi_event_wait),
            ("__sock_wait_for", aio::bi_sock_wait_for),
            ("__net_take_fd", aio::bi_net_take_fd),
            ("__net_timeout", aio::bi_net_timeout),
            ("__embed_bytes", builtins::bi_embed_bytes),
        ] {
            def(n, Value::Builtin(n.into(), f));
        }
        def("__str_make", Value::Builtin("__str_make".into(), builtins::bi_str_make));
        def("__str_make_lossy", Value::Builtin("__str_make_lossy".into(), builtins::bi_str_make));
        def("__file_none", Value::Builtin("__file_none".into(), builtins::bi_file_none));
        def("__file_number", Value::Builtin("__file_number".into(), builtins::bi_file_number));
        def("__file_back", Value::Builtin("__file_back".into(), builtins::bi_file_back));
        def("__file_of", Value::Builtin("__file_of".into(), builtins::bi_file_of));
        def("format", Value::Builtin("format".into(), builtins::bi_format));
        def("__format", Value::Builtin("__format".into(), builtins::bi_format));
        def(crate::mir::NEVER_FN, Value::Builtin(crate::mir::NEVER_FN.into(), builtins::bi_never));
        def("__zero", Value::Builtin("__zero".into(), builtins::bi_zero));
        for f in crate::stdlib::RT_FNS {
            if let Some(b) = table_builtin(f.name) {
                def(f.name, Value::Builtin(f.name.into(), b));
            }
        }
        def("__simd", Value::Builtin("simd".into(), builtins::bi_simd));
        // std.math
        for f in crate::num::MATH1.iter().chain(crate::num::MATH2).chain(crate::num::MATH3).chain(crate::num::MATH_PRED) {
            def(f, Value::Builtin((*f).into(), builtins::math_fn(f).unwrap()));
        }
        for (c, v) in crate::num::MATH_CONST {
            def(c, Value::Float(*v));
        }
        def("open", Value::Builtin("open".into(), builtins::bi_open));
        def("read_file", Value::Builtin("read_file".into(), builtins::bi_read_file));
        def("read_bytes", Value::Builtin("read_bytes".into(), builtins::bi_read_bytes));
        def("write_file", Value::Builtin("write_file".into(), builtins::bi_write_file));
        def("par_map", Value::Builtin("par_map".into(), builtins::bi_par_map));
        def("spawn_blocking", Value::Builtin("spawn_blocking".into(), builtins::bi_spawn_blocking));
        def("set_threads", Value::Builtin("set_threads".into(), builtins::bi_set_threads));
        def("yield_now", Value::Builtin("yield_now".into(), builtins::bi_yield_now));
        // generators (src/mir_gen.rs)
        def(crate::mir_gen::GEN_NEW, Value::Builtin(crate::mir_gen::GEN_NEW.into(), gen::bi_gen_new));
        def(crate::hir::YIELD_FN, Value::Builtin(crate::hir::YIELD_FN.into(), gen::bi_yield));
        def("block_on", Value::Builtin("block_on".into(), builtins::bi_block_on));
        def("sleep", Value::Builtin("sleep".into(), aio::bi_sleep));
        def("gather", Value::Builtin("gather".into(), aio::bi_gather));
        def("spawn_local", Value::Builtin("spawn_local".into(), aio::bi_spawn_local));
        def("connect", Value::Builtin("connect".into(), aio::bi_connect));
        def("listen", Value::Builtin("listen".into(), aio::bi_listen));
        def("connect_unix", Value::Builtin("connect_unix".into(), aio::bi_connect_unix));
        def("listen_unix", Value::Builtin("listen_unix".into(), aio::bi_listen_unix));
        def("py_run", Value::Builtin("py_run".into(), pyembed::bi_py_run));
        def("py_eval", Value::Builtin("py_eval".into(), pyembed::bi_py_eval));

        let type_builtin = |name: &'static str| Value::Type(Rc::new(TypeVal { kind: TypeKind::Builtin(name) }));
        let type_named = |name: &str| Value::Type(Rc::new(TypeVal { kind: TypeKind::Named(name.to_string()) }));
        // int/float/str/bool are types whose constructor converts
        def("int", type_builtin("int"));
        for k in crate::num::ALL {
            def(k.name(), type_builtin(k.name()));
        }
        def("float", type_builtin("float"));
        def("str", type_builtin("str"));
        def("char", type_builtin("char"));
        def("bool", type_builtin("bool"));
        def("list", type_builtin("list"));
        def("dict", type_builtin("dict"));
        def("set", type_builtin("set"));
        def("Option", type_named("Option"));
        def("Result", type_named("Result"));
        def("Task", type_builtin("Task"));
        def("Future", type_builtin("Future"));
        def("Arc", type_builtin("Arc"));
        def("Rc", type_builtin("Rc"));
        def("Mutex", type_builtin("Mutex"));
        def("RwLock", type_builtin("RwLock"));
        def("Channel", type_builtin("Channel"));
        def("Atomic", type_builtin("Atomic"));
        for err in [
            "IoError", "IndexError", "KeyError", "AssertError", "ValueError",
            "NameError", "TypeError", "AttributeError", "ImportError", "RuntimeError",
            "GpuError",
        ] {
            def(err, type_builtin(err));
        }
        let variant = |e: &str, v: &str, arity: usize| {
            Value::Type(Rc::new(TypeVal {
                kind: TypeKind::Variant { enum_name: e.to_string(), variant: v.to_string(), arity },
            }))
        };
        def("Some", variant("Option", "Some", 1));
        def("None", enum_val("Option", "None", vec![])); // unit variant: the value itself
        def("Ok", variant("Result", "Ok", 1));
        def("Err", variant("Result", "Err", 1));

        // std.* modules (imports from these resolve to the prelude names)
        let mut std_io = HashMap::new();
        std_io.insert("print".to_string(), Value::Builtin("print".into(), builtins::bi_print));
        std_io.insert("eprint".to_string(), Value::Builtin("eprint".into(), builtins::bi_eprint));
        std_io.insert("read_line".to_string(), Value::Builtin("read_line".into(), builtins::bi_read_line));
        std_io.insert("flush".to_string(), Value::Builtin("flush".into(), builtins::bi_flush));
        std_io.insert("stdin".to_string(), Value::Builtin("stdin".into(), builtins::bi_stdin));
        let mut std_args = HashMap::new();
        std_args.insert("argv".to_string(), Value::Builtin("argv".into(), builtins::bi_argv));
        std_args.insert("getopt".to_string(), Value::Builtin("getopt".into(), builtins::bi_getopt));
        let mut std_math = HashMap::new();
        for f in crate::num::MATH1.iter().chain(crate::num::MATH2).chain(crate::num::MATH3).chain(crate::num::MATH_PRED) {
            std_math.insert(f.to_string(), Value::Builtin((*f).into(), builtins::math_fn(f).unwrap()));
        }
        for (c, v) in crate::num::MATH_CONST {
            std_math.insert(c.to_string(), Value::Float(*v));
        }
        let mut std_time = HashMap::new();
        std_time.insert("perf_counter".to_string(), Value::Builtin("perf_counter".into(), builtins::bi_perf_counter));
        let mut std_collections = HashMap::new();
        std_collections.insert("list".to_string(), type_builtin("list"));
        std_collections.insert("dict".to_string(), type_builtin("dict"));
        std_collections.insert("set".to_string(), type_builtin("set"));
        let mut std_fs = HashMap::new();
        std_fs.insert("open".to_string(), Value::Builtin("open".into(), builtins::bi_open));
        std_fs.insert("read_file".to_string(), Value::Builtin("read_file".into(), builtins::bi_read_file));
        std_fs.insert("read_bytes".to_string(), Value::Builtin("read_bytes".into(), builtins::bi_read_bytes));
        std_fs.insert("write_file".to_string(), Value::Builtin("write_file".into(), builtins::bi_write_file));
        std_fs.insert("exists".to_string(), Value::Builtin("exists".into(), builtins::bi_exists));
        std_fs.insert("remove".to_string(), Value::Builtin("remove".into(), builtins::bi_remove));
        std_fs.insert("mkdir".to_string(), Value::Builtin("mkdir".into(), builtins::bi_mkdir));
        std_fs.insert("makedirs".to_string(), Value::Builtin("makedirs".into(), builtins::bi_makedirs));
        std_fs.insert("rename".to_string(), Value::Builtin("rename".into(), builtins::bi_rename));
        std_fs.insert("list_dir".to_string(), Value::Builtin("list_dir".into(), builtins::bi_list_dir));
        std_fs.insert("is_dir".to_string(), Value::Builtin("is_dir".into(), builtins::bi_is_dir));
        std_fs.insert("is_file".to_string(), Value::Builtin("is_file".into(), builtins::bi_is_file));
        std_fs.insert("is_link".to_string(), Value::Builtin("is_link".into(), builtins::bi_is_link));
        std_fs.insert("stat".to_string(), Value::Builtin("stat".into(), builtins::bi_stat));
        std_fs.insert("lstat".to_string(), Value::Builtin("lstat".into(), builtins::bi_lstat));
        std_fs.insert("file_size".to_string(), Value::Builtin("file_size".into(), builtins::bi_file_size));
        std_fs.insert("mtime".to_string(), Value::Builtin("mtime".into(), builtins::bi_mtime));
        std_fs.insert("read_head".to_string(), Value::Builtin("read_head".into(), builtins::bi_read_head));
        std_fs.insert("realpath".to_string(), Value::Builtin("realpath".into(), builtins::bi_realpath));
        std_fs.insert("getcwd".to_string(), Value::Builtin("getcwd".into(), builtins::bi_getcwd));
        std_fs.insert("file_mode".to_string(), Value::Builtin("file_mode".into(), builtins::bi_file_mode));
        std_fs.insert("write_bytes".to_string(), Value::Builtin("write_bytes".into(), builtins::bi_write_bytes));
        std_fs.insert("chmod".to_string(), Value::Builtin("chmod".into(), builtins::bi_chmod));
        let mut std_task = HashMap::new();
        std_task.insert("par_map".to_string(), Value::Builtin("par_map".into(), builtins::bi_par_map));
        std_task.insert("spawn_blocking".to_string(), Value::Builtin("spawn_blocking".into(), builtins::bi_spawn_blocking));
        std_task.insert("set_threads".to_string(), Value::Builtin("set_threads".into(), builtins::bi_set_threads));
        let mut std_future = HashMap::new();
        std_future.insert("block_on".to_string(), Value::Builtin("block_on".into(), builtins::bi_block_on));
        std_future.insert("sleep".to_string(), Value::Builtin("sleep".into(), aio::bi_sleep));
        std_future.insert("gather".to_string(), Value::Builtin("gather".into(), aio::bi_gather));
        std_future.insert("spawn_local".to_string(), Value::Builtin("spawn_local".into(), aio::bi_spawn_local));
        std_future.insert("yield_now".to_string(), Value::Builtin("yield_now".into(), builtins::bi_yield_now));
        let mut std_net = HashMap::new();
        std_net.insert("connect".to_string(), Value::Builtin("connect".into(), aio::bi_connect));
        std_net.insert("listen".to_string(), Value::Builtin("listen".into(), aio::bi_listen));
        std_net.insert("connect_unix".to_string(), Value::Builtin("connect_unix".into(), aio::bi_connect_unix));
        std_net.insert("listen_unix".to_string(), Value::Builtin("listen_unix".into(), aio::bi_listen_unix));
        let mut std_python = HashMap::new();
        std_python.insert("py_run".to_string(), Value::Builtin("py_run".into(), pyembed::bi_py_run));
        std_python.insert("py_eval".to_string(), Value::Builtin("py_eval".into(), pyembed::bi_py_eval));
        // py_eval_array: the MIR passes its type (`__py_eval_array`); the
        // name only has to be importable
        std_python.insert("py_eval_array".to_string(), Value::Builtin("py_eval_array".into(), pyembed::bi_py_eval_array_untyped));
        // std.csv, std.re, std.gzip (src/stdlib.rs)
        let mut table: HashMap<&str, HashMap<String, Value>> = HashMap::new();
        for f in crate::stdlib::RT_FNS.iter().filter(|f| !f.module.is_empty()) {
            let b = Value::Builtin(f.name.into(), table_builtin(f.name).expect("an interpreter builtin per table row"));
            table.entry(f.module).or_default().insert(f.name.to_string(), b);
        }
        let mut std_sync = HashMap::new();
        std_sync.insert("Arc".to_string(), type_builtin("Arc"));
        std_sync.insert("Rc".to_string(), type_builtin("Rc"));
        std_sync.insert("Mutex".to_string(), type_builtin("Mutex"));
        std_sync.insert("RwLock".to_string(), type_builtin("RwLock"));
        std_sync.insert("Channel".to_string(), type_builtin("Channel"));
        std_sync.insert("Atomic".to_string(), type_builtin("Atomic"));
        let mut std_option = HashMap::new();
        std_option.insert("Option".to_string(), type_named("Option"));
        std_option.insert("Some".to_string(), variant("Option", "Some", 1));
        std_option.insert("None".to_string(), enum_val("Option", "None", vec![]));
        let mut std_result = HashMap::new();
        std_result.insert("Result".to_string(), type_named("Result"));
        std_result.insert("Ok".to_string(), variant("Result", "Ok", 1));
        std_result.insert("Err".to_string(), variant("Result", "Err", 1));

        for (name, m) in [
            ("std.io", std_io),
            ("std.args", std_args),
            ("std.time", std_time),
            ("std.math", std_math),
            ("std.collections", std_collections),
            ("std.fs", std_fs),
            ("std.task", std_task),
            ("std.future", std_future),
            ("std.net", std_net),
            ("std.python", std_python),
            ("std.sync", std_sync),
            ("std.option", std_option),
            ("std.result", std_result),
        ] {
            self.modules.insert(name.to_string(), Rc::new(m));
        }
        // load_npy, map_npy: the MIR passes their type (`__load_npy`,
        // `__map_npy`); the names only have to be importable
        for name in ["load_npy", "map_npy"] {
            table
                .entry("std.array")
                .or_default()
                .insert(name.to_string(), Value::Builtin(name.into(), array::bi_load_npy_untyped));
        }
        // the types the modules define, importable by name as in the
        // compiled modes (the interpreter's values carry their own)
        for (module, ty) in [
            ("std.fs", "File"),
            ("std.gzip", "GzFile"),
            ("std.re", "Regex"),
            ("std.net", "Conn"),
            ("std.net", "Listener"),
            ("std.future", "Future"),
            ("std.task", "Task"),
        ] {
            table.entry(module).or_default().insert(ty.to_string(), type_named(ty));
        }
        for (name, m) in table {
            let m = match self.modules.get(name) {
                // a module built above: the types join its functions
                Some(old) => old.iter().map(|(k, v)| (k.clone(), v.clone())).chain(m).collect(),
                None => m,
            };
            self.modules.insert(name.to_string(), Rc::new(m));
        }
    }

    // ----- entry point -----

    /// Run a source: lex, parse, lower to HIR and MIR, interpret the
    /// MIR (the static checks are the caller's: `pat run` checks first).
    pub fn run_source(&mut self, src: &str) -> InterpResult<()> {
        let tokens = crate::lexer::lex(src)
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        let module = crate::parser::parse(tokens)
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        let hir = crate::hir::lower(&module)
            .map_err(|e| Signal::Raise(exception("ParseError", &e.message)))?;
        let mir = crate::mir::lower(&hir)
            .map_err(|e| Signal::Raise(exception("ParseError", &format!("MIR lowering: {}", e.message))))?;
        self.run_mir(&mir)
    }

    // ----- statements -----

    /// Drop a value whose owner is letting go: the value is given here
    /// and released when its turn is done. A value still held
    /// elsewhere (a container, a closure, a borrow in an outer scope,
    /// a task) is not dropped: it goes when its last holder does — the
    /// compiled backends' reference counts behave the same. A
    /// container's contents are dropped with it, each released before
    /// the next is looked at: a holder of another (a lock's guard
    /// beside its lock, a box's handle beside another) is gone when
    /// that one's turn comes, as the compiled modes release them in
    /// turn.
    pub(crate) fn run_drop(&mut self, v: Value) {
        match v {
            Value::List(l) | Value::Set(l) => {
                if Rc::strong_count(&l) == 1 {
                    let items = std::mem::take(&mut *l.borrow_mut());
                    drop(l);
                    for x in items {
                        self.run_drop(x);
                    }
                }
            }
            Value::Tuple(t) => {
                if let Ok(items) = Rc::try_unwrap(t) {
                    for x in items {
                        self.run_drop(x);
                    }
                }
            }
            Value::Dict(d) => {
                if Rc::strong_count(&d) == 1 {
                    let entries = std::mem::take(&mut *d.borrow_mut());
                    drop(d);
                    for (k, x) in entries {
                        self.run_drop(k);
                        self.run_drop(x);
                    }
                }
            }
            Value::Enum(e) => {
                if let Ok(e) = Rc::try_unwrap(e) {
                    for x in e.payload {
                        self.run_drop(x);
                    }
                }
            }
            Value::Class(s) => {
                if Rc::strong_count(&s) > 1 {
                    return;
                }
                self.run_class_drop(&s);
                // the fields go with the instance (declaration order);
                // a `drop` that kept the instance somewhere leaves them
                // to it
                if Rc::strong_count(&s) == 1 {
                    let mut fields = std::mem::take(&mut *s.fields.borrow_mut());
                    for f in &s.def.fields {
                        if let Some(x) = fields.remove(&f.name) {
                            self.run_drop(x);
                        }
                    }
                }
            }
            // a closure's last holder: its captures let go (an `own ptr`
            // is freed by its owner only)
            Value::MirClosure(c) => {
                if let Ok(c) = Rc::try_unwrap(c) {
                    for x in c.captures.into_iter().filter(|x| !matches!(x, Value::Ptr(_))) {
                        self.run_drop(x);
                    }
                }
            }
            // a method bound for a call that did not take place
            Value::BoundMethod(bm) => {
                if let Ok(bm) = Rc::try_unwrap(bm) {
                    if !matches!(bm.receiver, Value::Ptr(_)) {
                        self.run_drop(bm.receiver);
                    }
                }
            }
            // a future never driven: its arguments let go with it
            Value::MirFuture(f) => {
                if let Ok(f) = Rc::try_unwrap(f) {
                    for x in f.args.into_iter().filter(|x| !matches!(x, Value::Ptr(_))) {
                        self.run_drop(x);
                    }
                }
            }
            Value::Native(n) => {
                if Rc::strong_count(&n) > 1 {
                    return;
                }
                match n.as_ref() {
                    // a generator's last holder: closed (its `finally` runs)
                    NativeVal::Gen(g) => self.drop_generator(g),
                    // an `Arc`/`Rc` box's last handle: the value it holds
                    // goes with it, as a lock's value goes with the lock;
                    // a guard holds its lock: the last guard of a lock
                    // whose box is gone lets the lock go
                    NativeVal::Arc(_) | NativeVal::Lock(..) | NativeVal::Guard(..) => {
                        if let Ok(n) = Rc::try_unwrap(n) {
                            match n {
                                NativeVal::Arc(inner) => self.run_drop(inner),
                                NativeVal::Lock(cell, _) => self.run_drop(cell.into_inner()),
                                NativeVal::Guard(lock, _) => self.run_drop(Value::Native(lock)),
                                _ => {}
                            }
                        }
                    }
                    // a channel's last holder: the items no one received
                    NativeVal::Chan(c) => {
                        let items = std::mem::take(&mut *c.items.borrow_mut());
                        drop(n);
                        for x in items {
                            self.run_drop(x);
                        }
                    }
                    // a `spawn_local` handle's last holder: the value
                    // its future gave goes with it
                    NativeVal::Future(aio::AioFuture::Local(slot)) => {
                        let done = slot.borrow_mut().take_value();
                        // a detached future's failure, reported in its
                        // place among the program's output (the slot's
                        // own drop has no interpreter to write through)
                        let report = if Rc::strong_count(slot) == 1 { slot.borrow_mut().take_report() } else { None };
                        drop(n);
                        if let Some(m) = report {
                            self.report_detached(&m);
                        }
                        if let Some(v) = done {
                            self.run_drop(v);
                        }
                    }
                    // a file: the BufReader/File closes on drop
                    _ => {}
                }
            }
            Value::Ptr(p) => {
                // `own ptr[T]`: freed on drop with the C allocator
                // (every copy is null then: a later access panics)
                if p.owned() && p.addr() != 0 {
                    p.cell.owned.set(false);
                    ffi::free_ptr(p.addr());
                    p.cell.addr.set(0);
                }
            }
            // a task's last handle: its result goes with it, as the
            // compiled modes release the task. The interpreter's own
            // records hold the task, not a handle (`tasks`, for the
            // detached report, and its context in the scheduler): a
            // failure stays for the report. (The handle's drop checks
            // that it was ended.)
            Value::Task(t) if Rc::strong_count(&t) == 1 => {
                let done = match &mut *t.result.borrow_mut() {
                    Some(Ok(v)) => Some(std::mem::replace(v, Value::None)),
                    _ => None,
                };
                if let Some(v) = done {
                    self.run_drop(v);
                }
            }
            _ => {}
        }
    }

    /// Run a class instance's `drop(own self)` method, if it has one.
    fn run_class_drop(&mut self, s: &Rc<ClassVal>) {
        let v = Value::Class(s.clone());
        let v = &v;
        {
            {
                let tn = s.def.name.clone();
                // methods of classes defined in lowered MIR
                // the destructor: `drop(own self)` (another `drop` is a
                // method)
                let destructor = |ms: &HashMap<String, Rc<MirFuncVal>>| ms.get("drop").filter(|f| crate::ast::is_destructor("drop", &f.def.params)).cloned();
                if let Some(f) = self.mir_inherent.get(&tn).and_then(destructor) {
                    let _ = self.call_mir_function(&f, vec![v.clone()]);
                    return;
                }
                if let Some(f) = self.mir_trait_impls.iter().filter(|((_, t), _)| *t == tn).find_map(|(_, ms)| destructor(ms)) {
                    let _ = self.call_mir_function(&f, vec![v.clone()]);
                }
            }
        }
    }

    fn bind_targets(&mut self, env: &Rc<Env>, targets: &[String], value: Value, mutable: bool) -> InterpResult<()> {
        if targets.len() == 1 {
            env.define(&targets[0], value, mutable);
            return Ok(());
        }
        match value {
            Value::Tuple(t) if t.len() == targets.len() => {
                for (n, v) in targets.iter().zip(t.iter()) {
                    env.define(n, v.clone(), mutable);
                }
                Ok(())
            }
            other => Err(type_error(format!("cannot unpack {} into {} targets", type_name(&other), targets.len()))),
        }
    }

    fn iterate(&mut self, v: Value) -> InterpResult<Vec<Value>> {
        // std.sync deref: iterate the inner value
        let v = sync_deref(&v).unwrap_or(v);
        // an iterator (a class's, a file's): its items until None
        if let Some(next) = self.iterator_next(&v) {
            let mut out = Vec::new();
            while let Value::Enum(e) = self.call_value(next.clone(), vec![], vec![])? {
                if e.variant != "Some" {
                    break;
                }
                out.push(e.payload.first().cloned().unwrap_or(Value::None));
            }
            return Ok(out);
        }
        match v {
            Value::List(l) => Ok(l.borrow().clone()),
            Value::Dict(d) => Ok(d.borrow().iter().map(|(k, _)| k.clone()).collect()),
            Value::Set(s) => Ok(s.borrow().clone()),
            Value::Tuple(t) => Ok(t.as_ref().clone()),
            Value::Simd(l) => Ok(l.as_ref().clone()),
            Value::Range(a, b, c) => Ok((0..range_count(a, b, c)).map(|i| Value::Int(range_value(a, c, i))).collect()),
            // a string iterates its characters as `char` (like indexing;
            // the checker types the loop variable so)
            Value::Str(s) => Ok(s.chars().map(Value::Char).collect()),
            Value::Native(_) => Err(type_error("native value is not iterable".to_string())),
            other => Err(type_error(format!("{} is not iterable", type_name(&other)))),
        }
    }
}
