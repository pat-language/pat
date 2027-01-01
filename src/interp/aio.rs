//! Async I/O in the interpreter: the same executor as the runtime's
//! (spec/stdlib.md std.future). `block_on` runs a future as the root
//! coroutine of an executor; the ready coroutines run in FIFO order;
//! when none is ready, the executor waits for the earliest timer or
//! retries the coroutines waiting on a socket. `await` runs a future
//! inline, on the current coroutine's stack; only `gather` starts
//! coroutines (one per future, queued in order); only the leaf
//! operations (sleep, socket operations) suspend.
//!
//! The coroutines are stackful (corosensei). They reach the interpreter
//! through a raw pointer: exactly one of them, or the scheduler, runs at
//! a time, on the interpreter's thread. An executor lives for one
//! `block_on` call, on the stack of the context making it, and resumes
//! its coroutines only for the interpreter that started it still at the
//! same place (`Home`).

use super::*;
use corosensei::stack::DefaultStack;
use corosensei::{Coroutine, CoroutineResult, Yielder};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use win::unix_net::{UnixListener, UnixStream};

/// A coroutine's stack: the interpreter recurses deeply (virtual memory,
/// committed as it is touched).
const CORO_STACK_SIZE: usize = 16 << 20;

type Coro = Coroutine<(), (), InterpResult<Value>, DefaultStack>;

struct Entry {
    co: Option<Coro>,
    yielder: *const Yielder<(), ()>,
    result: Option<InterpResult<Value>>,
    /// gather: the coroutine waiting for this one
    parent: Option<usize>,
    /// gather: children still running
    pending: usize,
    /// spawn_local: its handle's slot (gone once the handle is dropped)
    local: Option<std::rc::Weak<RefCell<LocalSlot>>>,
}

/// A spawn_local future's handle: the coroutine running it (in the
/// executor that started it), then its result once it ended.
#[derive(Default)]
pub struct LocalSlot {
    id: Option<usize>,
    /// the executor running it (its coroutine id is that executor's)
    exec: u64,
    result: Option<InterpResult<Value>>,
    awaited: bool,
    /// `detach()` ended the handle without waiting
    detached: bool,
    /// the spawn_local call's place
    site: Option<crate::lexer::Span>,
    /// a failure's report, written when the handle is dropped unawaited
    report: Option<String>,
}

impl LocalSlot {
    /// `detach()`: the future runs on, its handle ends.
    pub(crate) fn detach(&mut self) {
        self.detached = true;
    }

    /// The handle is let go: its call's place when it was neither
    /// awaited nor detached (it is detached from here on).
    pub(crate) fn let_go(&mut self) -> Option<Option<crate::lexer::Span>> {
        if self.awaited || self.detached {
            return None;
        }
        self.detached = true;
        Some(self.site)
    }

    /// A failure's report, taken out unless the handle was awaited (the
    /// await raised it): written by the interpreter where the handle
    /// goes.
    pub(crate) fn take_report(&mut self) -> Option<String> {
        if self.awaited {
            return None;
        }
        self.report.take()
    }

    /// The value its future gave, taken out (the handle is going: the
    /// value goes with it); a failure stays for the report.
    pub(crate) fn take_value(&mut self) -> Option<Value> {
        match &mut self.result {
            Some(Ok(v)) => Some(std::mem::replace(v, Value::None)),
            _ => None,
        }
    }
}

impl Drop for LocalSlot {
    fn drop(&mut self) {
        // its handle's last holder: one neither awaited nor detached
        // panics on a normal path (as a task's)
        if let Some(site) = self.let_go() {
            let m = format!("the future started by spawn_local at {} was dropped without await or detach()", super::site_text(site));
            super::note_dropped_handle(m);
        }
        // a handle the interpreter did not let go itself (`run_drop`
        // writes the report among the output, in its place)
        if !self.awaited {
            if let Some(m) = &self.report {
                eprintln!("detached future failed: {}", m);
            }
        }
    }
}

/// A leaf operation's future (the runtime's C futures).
pub enum AioFuture {
    Sleep(f64),
    Gather(Vec<Value>),
    Local(Rc<RefCell<LocalSlot>>),
    Connect(String, i64),
    ConnectUnix(String),
    Accept(Rc<NativeVal>),
    /// up to n bytes, as a str or (true) as a list[uint8], waiting at
    /// most the last field's seconds (negative: no limit)
    Read(Rc<NativeVal>, i64, bool, f64),
    Write(Rc<NativeVal>, Vec<u8>, f64),
}

/// A socket: a listener, a connection (TCP or Unix domain), or closed.
pub enum Sock {
    Listener(std::net::TcpListener),
    Conn(std::net::TcpStream),
    UnixListener(UnixListener),
    UnixConn(UnixStream),
    Closed(bool),
}

impl Sock {
    pub(crate) fn is_listener(&self) -> bool {
        matches!(self, Sock::Listener(_) | Sock::UnixListener(_) | Sock::Closed(true))
    }

    /// A connection's stream, None when it is not one (closed).
    fn stream(&mut self) -> Option<&mut dyn ReadWrite> {
        match self {
            Sock::Conn(s) => Some(s),
            Sock::UnixConn(s) => Some(s),
            _ => None,
        }
    }
}

/// A connection's two directions.
trait ReadWrite: std::io::Read + std::io::Write {}
impl<T: std::io::Read + std::io::Write> ReadWrite for T {}

#[derive(Default)]
pub struct Exec {
    current: Option<usize>,
    coros: Vec<Entry>,
    ready: VecDeque<usize>,
    /// (deadline, registration, coroutine), kept sorted
    timers: Vec<(Instant, u64, usize)>,
    /// coroutines retrying a socket operation, in registration order
    fd_waits: Vec<usize>,
    /// coroutines waiting on a task, a channel or a lock (std.task), in
    /// registration order, and their waits
    sched_waits: Vec<(usize, super::sched::Wait)>,
    seq: u64,
    /// unique among the executors (an Event's waiters carry it)
    id: u64,
    /// the interpreter running it, and where (its coroutines' frames
    /// hold that place)
    home: Option<Home>,
}

/// std.future's Events: each one's flag and waiters (the coroutine and
/// its executor's id), by handle; the executors running, innermost last.
#[derive(Default)]
pub struct Events {
    states: HashMap<usize, (bool, Vec<(u64, usize)>)>,
    last: usize,
    running: Vec<u64>,
    last_exec: u64,
}

impl Interp {
    fn exec_mut(&mut self) -> &mut Exec {
        self.exec.as_mut().expect("inside an executor")
    }

    /// Inside a coroutine of an executor (a leaf may suspend)?
    pub(crate) fn in_coroutine(&self) -> bool {
        self.exec.as_ref().map_or(false, |e| e.current.is_some())
    }

    /// A detached future's failure, written to stderr in its place among
    /// the program's output (as every other stderr line of the
    /// interpreter).
    pub(crate) fn report_detached(&mut self, m: &str) {
        let at = self.out.borrow().len();
        self.err.borrow_mut().push((at, format!("detached future failed: {}\n", m)));
        self.output_written(true);
    }

    fn coro_new(&mut self, fut: Value, parent: Option<usize>) -> InterpResult<usize> {
        let ip: *mut Interp = self;
        // a stack the system cannot give: a panic of the program, as a
        // task's or a generator's (never the host's)
        let stack = DefaultStack::new(CORO_STACK_SIZE).map_err(|_| Signal::Panic(exception("RuntimeError", "out of memory (a future's stack)")))?;
        let ex = self.exec_mut();
        let id = ex.coros.len();
        let co = Coroutine::with_stack(stack, move |y: &Yielder<(), ()>, ()| {
            // SAFETY: the coroutine belongs to the executor of this
            // interpreter running now; `coro_resume` resumes it only for
            // the executor's home interpreter, still at the place it was
            // when `exec_block_on` started the executor — `ip`, as the
            // executor and its coroutines are made and run within that
            // one call — and holds it mutably borrowed for the resume:
            // the body is the only code touching it meanwhile
            let interp = unsafe { &mut *ip };
            interp.exec_mut().coros[id].yielder = y as *const _;
            interp.await_value(fut)
        });
        ex.coros.push(Entry { co: Some(co), yielder: std::ptr::null(), result: None, parent, pending: 0, local: None });
        ex.ready.push_back(id);
        Ok(id)
    }

    /// Suspend the current coroutine until what it registered wakes it.
    fn coro_suspend(&mut self) {
        let ex = self.exec_mut();
        let id = ex.current.expect("a running coroutine");
        let y = ex.coros[id].yielder;
        // SAFETY: coroutine `id` is the executor's current one, so its
        // body runs: its yielder, set when that body started, is on its
        // live stack
        unsafe { (*y).suspend(()) };
    }

    /// Run one coroutine until it suspends or ends. A panic ends the
    /// executor at once (as the runtime's does: nothing else runs).
    fn coro_resume(&mut self, id: usize) -> Option<Signal> {
        if !self.exec_mut().home.is_some_and(|h| self.is_home(h)) {
            return Some(Signal::Panic(exception("RuntimeError", "a future resumed after its interpreter moved")));
        }
        let mut co = self.exec_mut().coros[id].co.take().expect("a live coroutine");
        let saved = self.exec_mut().current.replace(id);
        let r = co.resume(());
        self.exec_mut().current = saved;
        match r {
            CoroutineResult::Yield(()) => self.exec_mut().coros[id].co = Some(co),
            CoroutineResult::Return(result) => {
                if let Err(Signal::Panic(e)) = &result {
                    return Some(Signal::Panic(e.clone()));
                }
                // a spawn_local future: its result to its handle, or a
                // failure nobody can await reported now
                if let Some(w) = self.exec_mut().coros[id].local.take() {
                    let report = match &result {
                        Err(sig) => Some(self.signal_message(sig)),
                        Ok(_) => None,
                    };
                    match w.upgrade() {
                        Some(slot) => {
                            let mut s = slot.borrow_mut();
                            s.report = report;
                            s.result = Some(result);
                        }
                        None => {
                            if let Some(m) = report {
                                self.report_detached(&m);
                            }
                        }
                    }
                    let ex = self.exec_mut();
                    if let Some(p) = ex.coros[id].parent {
                        ex.coros[p].pending -= 1;
                        if ex.coros[p].pending == 0 {
                            ex.ready.push_back(p);
                        }
                    }
                    return None;
                }
                let ex = self.exec_mut();
                ex.coros[id].result = Some(result);
                if let Some(p) = ex.coros[id].parent {
                    ex.coros[p].pending -= 1;
                    if ex.coros[p].pending == 0 {
                        ex.ready.push_back(p);
                    }
                }
            }
        }
        None
    }

    /// Wait for the earliest timer, or a while for the sockets, then
    /// wake: expired timers (in order), then every socket waiter (they
    /// retry, in registration order).
    fn exec_wait(&mut self) -> InterpResult<()> {
        // the other contexts first (a spawned task may be what these
        // futures wait for: a server's accept, the other end's write)
        if self.others_can_run() {
            self.yield_context()?;
        }
        let ex = self.exec_mut();
        if ex.timers.is_empty() && ex.fd_waits.is_empty() {
            return Err(Signal::Panic(exception("RuntimeError", "deadlock: every future is waiting and nothing can wake one")));
        }
        let now = Instant::now();
        let mut pause = ex.timers.first().map(|t| t.0.saturating_duration_since(now));
        if !ex.fd_waits.is_empty() {
            pause = Some(pause.map_or(Duration::from_millis(1), |p| p.min(Duration::from_millis(1))));
        }
        if let Some(p) = pause {
            std::thread::sleep(p);
        }
        let now = Instant::now();
        while ex.timers.first().map_or(false, |t| t.0 <= now) {
            let (_, _, id) = ex.timers.remove(0);
            ex.ready.push_back(id);
        }
        for id in std::mem::take(&mut ex.fd_waits) {
            ex.ready.push_back(id);
        }
        Ok(())
    }

    /// The event loop of a root future: run until it is done.
    pub(crate) fn exec_block_on(&mut self, fut: Value) -> InterpResult<Value> {
        self.events.last_exec += 1;
        let id = self.events.last_exec;
        self.events.running.push(id);
        let home = Some(self.home());
        let saved = self.exec.replace(Box::new(Exec { id, home, ..Exec::default() }));
        let result = self.exec_loop(fut);
        self.exec = saved;
        self.events.running.pop();
        result
    }

    fn exec_loop(&mut self, fut: Value) -> InterpResult<Value> {
        let root = self.coro_new(fut, None)?;
        loop {
            if let Some(r) = self.exec_mut().coros[root].result.take() {
                return r;
            }
            match self.exec_mut().ready.pop_front() {
                Some(id) => {
                    if let Some(panic) = self.coro_resume(id) {
                        return Err(panic);
                    }
                }
                // futures waiting on tasks or channels: the context waits
                // for any of their waits, then they all recheck
                None if !self.exec_mut().sched_waits.is_empty() => {
                    let (ids, waits): (Vec<usize>, Vec<super::sched::Wait>) = std::mem::take(&mut self.exec_mut().sched_waits).into_iter().unzip();
                    self.block_context(super::sched::Wait::Any(waits))?;
                    self.exec_mut().ready.extend(ids);
                }
                None => self.exec_wait()?,
            }
        }
    }

    /// Suspend the current coroutine for `secs` (outside an executor:
    /// sleep the thread).
    fn aio_sleep(&mut self, secs: f64) {
        if secs <= 0.0 {
            return;
        }
        if !self.in_coroutine() {
            std::thread::sleep(Duration::from_secs_f64(secs));
            return;
        }
        let ex = self.exec_mut();
        let deadline = Instant::now() + Duration::from_secs_f64(secs);
        let seq = ex.seq;
        ex.seq += 1;
        let id = ex.current.unwrap();
        let at = ex.timers.partition_point(|t| (t.0, t.1) < (deadline, seq));
        ex.timers.insert(at, (deadline, seq, id));
        self.coro_suspend();
    }

    /// The current coroutine waits on a task, a channel or a lock: it
    /// resumes once the context has run again (and then rechecks).
    pub(crate) fn aio_block(&mut self, wait: super::sched::Wait) {
        let ex = self.exec_mut();
        let id = ex.current.unwrap();
        ex.sched_waits.push((id, wait));
        self.coro_suspend();
    }

    /// Retry later: the current coroutine waits on a socket.
    pub(crate) fn aio_wait_socket(&mut self) {
        if !self.in_coroutine() {
            std::thread::sleep(Duration::from_millis(1));
            return;
        }
        let ex = self.exec_mut();
        let id = ex.current.unwrap();
        ex.fd_waits.push(id);
        self.coro_suspend();
    }

    /// One coroutine per future, run concurrently; the results in the
    /// futures' order, or the first error (in that order) once all are
    /// done.
    pub(crate) fn aio_gather(&mut self, futs: Vec<Value>) -> InterpResult<Value> {
        let results: Vec<InterpResult<Value>> = if self.in_coroutine() {
            let me = self.exec_mut().current.unwrap();
            let kids: Vec<usize> = futs.into_iter().map(|f| self.coro_new(f, Some(me))).collect::<InterpResult<_>>()?;
            self.exec_mut().coros[me].pending = kids.len();
            if !kids.is_empty() {
                self.coro_suspend();
            }
            kids.iter().map(|&k| self.exec_mut().coros[k].result.take().expect("a finished child")).collect()
        } else {
            futs.into_iter().map(|f| self.await_value(f)).collect()
        };
        let mut out = Vec::new();
        for r in results {
            out.push(r?);
        }
        Ok(Value::List(Rc::new(RefCell::new(out))))
    }

    /// Start a future on the running executor, beside the caller; outside
    /// one, run it to its end now.
    pub(crate) fn aio_spawn_local(&mut self, fut: Value, site: Option<crate::lexer::Span>) -> InterpResult<Value> {
        let mut made = LocalSlot::default();
        made.site = site;
        let slot = Rc::new(RefCell::new(made));
        if self.in_coroutine() {
            let id = self.coro_new(fut, None)?;
            self.exec_mut().coros[id].local = Some(Rc::downgrade(&slot));
            let exec = self.exec_mut().id;
            let mut s = slot.borrow_mut();
            s.id = Some(id);
            s.exec = exec;
        } else {
            let r = self.await_value(fut);
            let report = match &r {
                Err(sig) => Some(self.signal_message(sig)),
                Ok(_) => None,
            };
            let mut s = slot.borrow_mut();
            s.report = report;
            s.result = Some(r);
        }
        Ok(aio_value(AioFuture::Local(slot)))
    }

    /// Await a spawn_local handle: its future's result, once it ended.
    fn aio_local_await(&mut self, slot: &Rc<RefCell<LocalSlot>>) -> InterpResult<Value> {
        if slot.borrow().result.is_none() {
            let id = slot.borrow().id.expect("a started coroutine");
            // its coroutine id names a coroutine of its own executor only
            if !self.in_coroutine() || self.exec_mut().id != slot.borrow().exec {
                return Err(Signal::Panic(exception("RuntimeError", "a spawn_local future awaited outside its event loop")));
            }
            let me = self.exec_mut().current.unwrap();
            self.exec_mut().coros[id].parent = Some(me);
            self.exec_mut().coros[me].pending = 1;
            self.coro_suspend();
        }
        let mut s = slot.borrow_mut();
        s.awaited = true;
        s.result.clone().expect("a finished spawn_local future")
    }

    /// Await a leaf operation's future.
    pub(crate) fn await_aio(&mut self, f: &AioFuture) -> InterpResult<Value> {
        match f {
            AioFuture::Sleep(secs) => {
                self.aio_sleep(*secs);
                Ok(Value::None)
            }
            AioFuture::Gather(futs) => self.aio_gather(futs.clone()),
            AioFuture::Local(slot) => self.aio_local_await(slot),
            AioFuture::Connect(host, port) => {
                let s = tcp_connect(host, *port)?;
                Ok(sock_value(Sock::Conn(s)))
            }
            AioFuture::ConnectUnix(path) => match UnixStream::connect(path) {
                Ok(s) => {
                    s.set_nonblocking(true).ok();
                    Ok(sock_value(Sock::UnixConn(s)))
                }
                Err(e) => Err(io_error(&super::builtins::nul_err("connect", path).unwrap_or_else(|| format!("connect {}: {}", path, e)))),
            },
            AioFuture::Accept(l) => self.aio_accept(l),
            AioFuture::Read(c, n, bytes, timeout) => self.aio_read(c, *n, *bytes, *timeout),
            AioFuture::Write(c, data, timeout) => {
                let started = Instant::now();
                let NativeVal::Socket(sock, _) = c.as_ref() else { unreachable!() };
                let mut buf = data.as_slice();
                while !buf.is_empty() {
                    let r = match sock.borrow_mut().stream() {
                        Some(s) => s.write(buf),
                        None => return Err(closed("write: the connection is closed")),
                    };
                    match r {
                        Ok(w) => buf = &buf[w..],
                        Err(e) if retry(&e) => {
                            if timed_out(started, *timeout) {
                                return Err(io_error("write: timed out"));
                            }
                            self.aio_wait_socket()
                        }
                        Err(e) => return Err(io_error(&format!("write: {}", e))),
                    }
                }
                Ok(Value::None)
            }
        }
    }

    fn aio_accept(&mut self, l: &Rc<NativeVal>) -> InterpResult<Value> {
        let NativeVal::Socket(sock, _) = l.as_ref() else { unreachable!() };
        loop {
            let r = match &*sock.borrow() {
                Sock::Listener(l) => l.accept().map(|(s, _)| {
                    s.set_nonblocking(true).ok();
                    Sock::Conn(s)
                }),
                Sock::UnixListener(l) => l.accept().map(|(s, _)| {
                    s.set_nonblocking(true).ok();
                    Sock::UnixConn(s)
                }),
                _ => return Err(closed("accept: the listener is closed")),
            };
            match r {
                Ok(s) => return Ok(sock_value(s)),
                Err(e) if retry(&e) => self.aio_wait_socket(),
                Err(e) => return Err(io_error(&format!("accept: {}", e))),
            }
        }
    }

    fn aio_read(&mut self, c: &Rc<NativeVal>, n: i64, bytes: bool, timeout: f64) -> InterpResult<Value> {
        let started = Instant::now();
        let NativeVal::Socket(sock, _) = c.as_ref() else { unreachable!() };
        // at most 16 MiB a call, as the compiled modes (a read may return
        // fewer bytes than asked: `read(2**62)` allocates no more)
        let mut buf = vec![0u8; n.clamp(1, 16 << 20) as usize];
        loop {
            let r = match sock.borrow_mut().stream() {
                Some(s) => s.read(&mut buf),
                None => return Err(closed("read: the connection is closed")),
            };
            match r {
                Ok(k) if bytes => {
                    let items: Vec<Value> = buf[..k].iter().map(|&b| Value::IntN(crate::num::Num::U8, b as i64)).collect();
                    return Ok(Value::List(Rc::new(RefCell::new(items))));
                }
                Ok(k) => return Ok(Value::Str(Rc::new(String::from_utf8_lossy(&buf[..k]).into_owned()))),
                Err(e) if retry(&e) => {
                    if timed_out(started, timeout) {
                        return Err(io_error("read: timed out"));
                    }
                    self.aio_wait_socket()
                }
                Err(e) => return Err(io_error(&format!("read: {}", e))),
            }
        }
    }
}

/// A raised IoError (a declared error: catchable).
fn io_error(msg: &str) -> Signal {
    Signal::Raise(exception("IoError", msg))
}

/// A closed socket used (a fault: a correct program does not use a
/// socket it closed).
fn closed(msg: &str) -> Signal {
    Signal::Panic(exception("RuntimeError", msg))
}

/// The socket is not ready: suspend and try again.
fn retry(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted)
}

/// Has an operation begun at `started` waited its `seconds` (negative:
/// no limit)? As runtime/std/net.pat's deadline.
fn timed_out(started: Instant, seconds: f64) -> bool {
    !(seconds < 0.0 || started.elapsed().as_secs_f64() < seconds)
}

fn sock_value(s: Sock) -> Value {
    Value::Native(Rc::new(NativeVal::Socket(RefCell::new(s), std::cell::Cell::new(-1.0))))
}

/// A TCP port: 0 to 65535, else None.
fn port_of(p: i64) -> Option<u16> {
    u16::try_from(p).ok()
}

/// The error of a port out of 0..=65535: EINVAL's text, as the compiled
/// modes give it (WSAEINVAL's on Windows).
fn invalid_port() -> std::io::Error {
    std::io::Error::from_raw_os_error(if cfg!(windows) { 10022 } else { 22 })
}

/// A connected, non-blocking stream to host:port.
fn tcp_connect(host: &str, port: i64) -> InterpResult<std::net::TcpStream> {
    if let Some(text) = super::builtins::nul_host_err(&format!("connect {}:{}", host, port)) {
        return Err(io_error(&text));
    }
    let Some(port16) = port_of(port) else {
        return Err(io_error(&format!("connect {}:{}: {}", host, port, invalid_port())));
    };
    match std::net::TcpStream::connect((host, port16)) {
        Ok(s) => {
            s.set_nonblocking(true).ok();
            Ok(s)
        }
        Err(e) => Err(io_error(&format!("connect {}:{}: {}", host, port, e))),
    }
}

/// `connect(host, port) -> Future[Conn]`
pub(crate) fn bi_connect(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match args.as_slice() {
        [Value::Str(h), Value::Int(p)] => Ok(aio_value(AioFuture::Connect(h.to_string(), *p))),
        _ => Err(type_error("connect(host: str, port: int)".to_string())),
    }
}

/// `listen(host, port) -> Result[Listener, IoError]`
pub(crate) fn bi_listen(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let [Value::Str(h), Value::Int(p)] = args.as_slice() else {
        return Err(type_error("listen(host: str, port: int)".to_string()));
    };
    if let Some(text) = super::builtins::nul_host_err(&format!("listen {}:{}", h, p)) {
        return Ok(enum_val("Result", "Err", vec![exception("IoError", &text)]));
    }
    let Some(port16) = port_of(*p) else {
        return Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("listen {}:{}: {}", h, p, invalid_port()))]));
    };
    match std::net::TcpListener::bind((h.as_str(), port16)) {
        Ok(l) => {
            l.set_nonblocking(true).ok();
            Ok(enum_val("Result", "Ok", vec![sock_value(Sock::Listener(l))]))
        }
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("listen {}:{}: {}", h, p, e))])),
    }
}

/// `connect_unix(path) -> Future[Conn]`
pub(crate) fn bi_connect_unix(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "connect_unix")? {
        Value::Str(p) => Ok(aio_value(AioFuture::ConnectUnix(p.to_string()))),
        _ => Err(type_error("connect_unix(path: str)".to_string())),
    }
}

/// `listen_unix(path, mode) -> Result[Listener, IoError]` (`mode`
/// optional: the socket's permission bits from its creation)
pub(crate) fn bi_listen_unix(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let (p, mode) = match args.as_slice() {
        [Value::Str(p)] => (p.clone(), None),
        [Value::Str(p), Value::Int(m)] => (p.clone(), Some(*m)),
        _ => return Err(type_error("listen_unix(path: str, mode: int)".to_string())),
    };
    if let Some(text) = super::builtins::nul_err("listen", &p) {
        return Ok(enum_val("Result", "Err", vec![exception("IoError", &text)]));
    }
    let bound = match mode {
        None => UnixListener::bind(p.as_str()),
        Some(m) => listen_unix_mode(p.as_str(), m),
    };
    match bound {
        Ok(l) => {
            l.set_nonblocking(true).ok();
            Ok(enum_val("Result", "Ok", vec![sock_value(Sock::UnixListener(l))]))
        }
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("listen {}: {}", p, e))])),
    }
}

/// A Unix domain socket listening at `path` with the permission bits
/// `mode` from its creation (runtime/c/platform.c's
/// `pat_sock_listen_unix_mode`, the same steps): bound in a new private
/// (0700) directory beside the path, given the mode there, then linked
/// into place (an existing path refused, as bind refuses it) and its
/// temporary name removed. The process's umask is left alone.
#[cfg(unix)]
fn listen_unix_mode(path: &str, mode: i64) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    extern "C" {
        fn mkdtemp(template: *mut std::ffi::c_char) -> *mut std::ffi::c_char;
    }
    // sockaddr_un's sun_path: 104 bytes on macOS and the BSDs, 108 on Linux
    let max = if cfg!(target_os = "linux") { 108 } else { 104 };
    let too_long = || std::io::Error::from_raw_os_error(if cfg!(target_os = "linux") { 36 } else { 63 });
    // EADDRINUSE: the path exists (bind's error, as listen_unix(path) gives)
    let in_use = || std::io::Error::from_raw_os_error(if cfg!(target_os = "linux") { 98 } else { 48 });
    if path.len() >= max {
        return Err(too_long());
    }
    let cut = path.rfind('/').map_or(0, |i| i + 1);
    let template = format!("{}.patXXXXXX", &path[..cut]);
    if template.len() + 2 >= max {
        return Err(too_long());
    }
    let mut t = std::ffi::CString::new(template).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?.into_bytes_with_nul();
    // SAFETY: a NUL-terminated template ending in XXXXXX, rewritten in place
    if unsafe { mkdtemp(t.as_mut_ptr() as *mut std::ffi::c_char) }.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    t.pop();
    let dir = String::from_utf8(t).expect("the template's bytes");
    let tmp = format!("{}/s", dir);
    let result = (|| {
        let l = UnixListener::bind(&tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode((mode & 0o7777) as u32))?;
        match std::fs::hard_link(&tmp, path) {
            Ok(()) => Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(in_use()),
            // a file system without hard links: rename, after a look
            Err(e) if matches!(e.raw_os_error(), Some(1) | Some(45) | Some(95) | Some(102)) => {
                if std::fs::symlink_metadata(path).is_ok() {
                    return Err(in_use());
                }
                std::fs::rename(&tmp, path)?;
                Ok(l)
            }
            Err(e) => Err(e),
        }
    })();
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_dir(&dir);
    result
}

/// (a socket's file has no permission bits on Windows: ERROR_NOT_SUPPORTED)
#[cfg(windows)]
fn listen_unix_mode(_path: &str, _mode: i64) -> std::io::Result<UnixListener> {
    Err(std::io::Error::from_raw_os_error(50))
}

/// `__sock_wait_for(fd, write, seconds) -> int` (std.net's TLS,
/// runtime/std/tls.pat): the running coroutine waits its turn among the
/// socket waiters (they retry, as this executor's sockets do), then 0;
/// the caller tries again, and keeps its own deadline. Outside an
/// executor, a millisecond's pause.
pub(crate) fn bi_sock_wait_for(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match args.as_slice() {
        [Value::Int(_), Value::Int(_), Value::Float(_)] => {
            interp.aio_wait_socket();
            Ok(Value::Int(0))
        }
        _ => Err(type_error("__sock_wait_for(fd: int, write: int, seconds: float)".to_string())),
    }
}

/// `__net_take_fd(c) -> int` (std.net's `tls_upgrade`): the
/// connection's descriptor, which the Conn no longer holds (it is
/// closed for the program); -1 for a closed one.
pub(crate) fn bi_net_take_fd(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    #[cfg(unix)]
    fn number(c: impl std::os::fd::IntoRawFd) -> i64 {
        c.into_raw_fd() as i64
    }
    #[cfg(windows)]
    fn number(c: impl std::os::windows::io::IntoRawSocket) -> i64 {
        win::SOCKETS + c.into_raw_socket() as i64
    }
    match one_arg(args, "__net_take_fd")? {
        Value::Native(n) => {
            let NativeVal::Socket(s, _) = n.as_ref() else {
                return Err(type_error("__net_take_fd(c: Conn)".to_string()));
            };
            let old = std::mem::replace(&mut *s.borrow_mut(), Sock::Closed(false));
            Ok(Value::Int(match old {
                Sock::Conn(c) => number(c),
                Sock::UnixConn(c) => number(c),
                other => {
                    *s.borrow_mut() = other;
                    -1
                }
            }))
        }
        _ => Err(type_error("__net_take_fd(c: Conn)".to_string())),
    }
}

/// `__net_timeout(c) -> float` (std.net's `tls_upgrade`): the
/// connection's timeout (negative: no limit).
pub(crate) fn bi_net_timeout(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "__net_timeout")? {
        Value::Native(n) => match n.as_ref() {
            NativeVal::Socket(_, t) => Ok(Value::Float(t.get())),
            _ => Err(type_error("__net_timeout(c: Conn)".to_string())),
        },
        _ => Err(type_error("__net_timeout(c: Conn)".to_string())),
    }
}

/// The methods of a Conn / Listener: the async ones return futures.
pub(crate) fn m_sock(name: &str) -> Option<NativeMethod> {
    Some(match name {
        "accept" => m_sock_accept,
        "read" => m_sock_read,
        "write" => m_sock_write,
        "read_bytes" => m_sock_read_bytes,
        "write_bytes" => m_sock_write_bytes,
        "set_timeout" => m_sock_set_timeout,
        "close" => m_sock_close,
        "port" => m_sock_port,
        "peer_uid" => m_sock_peer_uid,
        "peer_addr" => m_sock_peer_addr,
        "local_addr" => m_sock_local_addr,
        _ => return None,
    })
}

fn sock_rc(recv: &Value) -> Rc<NativeVal> {
    match recv {
        Value::Native(n) => n.clone(),
        _ => unreachable!(),
    }
}

/// A connection's `set_timeout` seconds (-1.0: no limit).
fn sock_timeout(recv: &Value) -> f64 {
    match sock_rc(recv).as_ref() {
        NativeVal::Socket(_, t) => t.get(),
        _ => unreachable!(),
    }
}

/// `Conn.set_timeout(seconds)`: how long each later read and write may
/// wait for the socket (negative: no limit).
fn m_sock_set_timeout(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let seconds = match one_arg(args, "set_timeout")? {
        Value::Float(x) => x,
        Value::Int(n) => n as f64,
        _ => return Err(type_error("set_timeout(seconds: float)".to_string())),
    };
    if let NativeVal::Socket(_, t) = sock_rc(&recv).as_ref() {
        t.set(seconds);
    }
    Ok(Value::None)
}

fn m_sock_accept(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(aio_value(AioFuture::Accept(sock_rc(&recv))))
}

fn m_sock_read(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "read")? {
        Value::Int(n) => Ok(aio_value(AioFuture::Read(sock_rc(&recv), n, false, sock_timeout(&recv)))),
        _ => Err(type_error("read(n: int)".to_string())),
    }
}

fn m_sock_read_bytes(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "read_bytes")? {
        Value::Int(n) => Ok(aio_value(AioFuture::Read(sock_rc(&recv), n, true, sock_timeout(&recv)))),
        _ => Err(type_error("read_bytes(n: int)".to_string())),
    }
}

fn m_sock_write_bytes(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "write_bytes")? {
        Value::List(l) => {
            let data = l.borrow().iter().map(|v| match v {
                Value::IntN(_, b) | Value::Int(b) => *b as u8,
                _ => 0,
            }).collect();
            Ok(aio_value(AioFuture::Write(sock_rc(&recv), data, sock_timeout(&recv))))
        }
        _ => Err(type_error("write_bytes(b: list[uint8])".to_string())),
    }
}

fn m_sock_write(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "write")? {
        Value::Str(s) => Ok(aio_value(AioFuture::Write(sock_rc(&recv), s.as_bytes().to_vec(), sock_timeout(&recv)))),
        _ => Err(type_error("write(s: str)".to_string())),
    }
}

fn m_sock_close(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    if let NativeVal::Socket(s, _) = sock_rc(&recv).as_ref() {
        let listener = s.borrow().is_listener();
        *s.borrow_mut() = Sock::Closed(listener);
    }
    Ok(Value::None)
}

/// `Conn.peer_uid() -> Result[int, IoError]`: the user id of a Unix
/// domain socket's peer (getpeereid; SO_PEERCRED on Linux), an IoError
/// for a TCP connection.
fn m_sock_peer_uid(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let rc = sock_rc(&recv);
    let NativeVal::Socket(s, _) = rc.as_ref() else { unreachable!() };
    let uid = match &*s.borrow() {
        Sock::UnixConn(c) => peer_uid(c),
        Sock::Conn(_) => return Ok(enum_val("Result", "Err", vec![exception("IoError", "peer_uid: not a Unix domain socket")])),
        _ => return Err(closed("peer_uid: the connection is closed")),
    };
    match uid {
        Ok(uid) => Ok(enum_val("Result", "Ok", vec![Value::Int(uid as i64)])),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("peer_uid: {}", e))])),
    }
}

/// `Conn.peer_addr() -> Result[(str, int), IoError]`: the other end's
/// numeric host and port (a Unix domain socket's path and 0).
fn m_sock_peer_addr(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    sock_addr(&recv, true)
}

/// `Conn.local_addr() -> Result[(str, int), IoError]`: this end's.
fn m_sock_local_addr(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    sock_addr(&recv, false)
}

fn sock_addr(recv: &Value, peer: bool) -> InterpResult<Value> {
    let what = if peer { "peer_addr" } else { "local_addr" };
    let rc = sock_rc(recv);
    let NativeVal::Socket(s, _) = rc.as_ref() else { unreachable!() };
    let r: std::io::Result<(String, i64)> = match &*s.borrow() {
        Sock::Conn(c) => (if peer { c.peer_addr() } else { c.local_addr() }).map(|a| (a.ip().to_string(), a.port() as i64)),
        Sock::UnixConn(c) => (if peer { c.peer_addr() } else { c.local_addr() })
            .map(|a| (a.as_pathname().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(), 0)),
        _ => return Err(closed(&format!("{}: the connection is closed", what))),
    };
    match r {
        Ok((h, p)) => Ok(enum_val("Result", "Ok", vec![Value::Tuple(Rc::new(vec![Value::Str(h.into()), Value::Int(p)]))])),
        Err(e) => Ok(enum_val("Result", "Err", vec![exception("IoError", &format!("{}: {}", what, e))])),
    }
}

/// The user id of a Unix domain socket's peer.
#[cfg(target_os = "linux")]
fn peer_uid(c: &UnixStream) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;
    #[repr(C)]
    struct Ucred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    extern "C" {
        fn getsockopt(fd: i32, level: i32, name: i32, val: *mut std::ffi::c_void, len: *mut u32) -> i32;
    }
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    let mut cr = Ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<Ucred>() as u32;
    // SAFETY: cr is a struct ucred and len its size
    if unsafe { getsockopt(c.as_raw_fd(), SOL_SOCKET, SO_PEERCRED, &mut cr as *mut Ucred as *mut std::ffi::c_void, &mut len) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(cr.uid)
}

/// The user id of a Unix domain socket's peer.
#[cfg(windows)]
fn peer_uid(_c: &UnixStream) -> std::io::Result<u32> {
    // ERROR_NOT_SUPPORTED: it has none
    Err(std::io::Error::from_raw_os_error(50))
}

/// The user id of a Unix domain socket's peer.
#[cfg(all(unix, not(target_os = "linux")))]
fn peer_uid(c: &UnixStream) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;
    extern "C" {
        fn getpeereid(fd: i32, uid: *mut u32, gid: *mut u32) -> i32;
    }
    let (mut uid, mut gid) = (0u32, 0u32);
    // SAFETY: two out-parameters
    if unsafe { getpeereid(c.as_raw_fd(), &mut uid, &mut gid) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(uid)
}

fn m_sock_port(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    if let NativeVal::Socket(s, _) = sock_rc(&recv).as_ref() {
        match &*s.borrow() {
            Sock::Listener(l) => return Ok(Value::Int(l.local_addr().map(|a| a.port() as i64).unwrap_or(0))),
            // a Unix domain socket has no port
            Sock::UnixListener(_) => return Ok(Value::Int(0)),
            _ => {}
        }
    }
    Err(type_error("port() on a closed listener".to_string()))
}

fn aio_value(f: AioFuture) -> Value {
    Value::Native(Rc::new(NativeVal::Future(f)))
}

/// `sleep(seconds) -> Future[none]`
pub(crate) fn bi_sleep(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "sleep")? {
        Value::Float(s) => Ok(aio_value(AioFuture::Sleep(s))),
        Value::Int(s) => Ok(aio_value(AioFuture::Sleep(s as f64))),
        other => Err(type_error(format!("sleep() expects seconds, got {}", type_name(&other)))),
    }
}

/// `spawn_local(fut) -> Future[T]`: start `fut` on the running event
/// loop; the handle, awaited, gives its result
pub(crate) fn bi_spawn_local(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let fut = one_arg(args, "spawn_local")?;
    interp.aio_spawn_local(fut, None)
}

/// `gather(futures) -> Future[list[T]]`
pub(crate) fn bi_gather(_interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    match one_arg(args, "gather")? {
        // the list's last holder hands its futures over
        Value::List(l) => Ok(aio_value(AioFuture::Gather(match Rc::try_unwrap(l) {
            Ok(cell) => cell.into_inner(),
            Err(l) => l.borrow().clone(),
        }))),
        other => Err(type_error(format!("gather() expects a list of futures, got {}", type_name(&other)))),
    }
}

/// An Event's handle (a `ptr[uint8]` in runtime/std/future.pat).
fn event_handle(args: &[Value]) -> InterpResult<usize> {
    match args.first() {
        Some(Value::Ptr(p)) => Ok(p.addr()),
        _ => Err(type_error("an Event's handle".to_string())),
    }
}

/// `__event_new()`: a new Event's state (not set, nobody waiting).
pub(crate) fn bi_event_new(interp: &mut Interp, _args: Vec<Value>) -> InterpResult<Value> {
    interp.events.last += 1;
    let h = interp.events.last;
    interp.events.states.insert(h, (false, Vec::new()));
    Ok(Value::Ptr(PtrVal::new(h, false, None)))
}

/// `__event_free(e)`: its state let go.
pub(crate) fn bi_event_free(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let h = event_handle(&args)?;
    interp.events.states.remove(&h);
    Ok(Value::None)
}

/// `__event_set(e)`: set; the waiters of the running executor are
/// woken, those of an executor that ended let go; one of an outer
/// executor (not running) panics, as the runtime's does.
pub(crate) fn bi_event_set(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let h = event_handle(&args)?;
    let current = interp.exec.as_ref().map(|e| e.id);
    let waiters = match interp.events.states.get(&h) {
        Some((_, w)) => w.clone(),
        None => return Ok(Value::None),
    };
    if waiters.iter().any(|(x, _)| Some(*x) != current && interp.events.running.contains(x)) {
        return Err(Signal::Panic(exception("RuntimeError", "Event.set(): a future of an outer event loop waits on it (set it from that loop)")));
    }
    if let Some(st) = interp.events.states.get_mut(&h) {
        st.0 = true;
        st.1.clear();
    }
    for (x, id) in waiters {
        if Some(x) == current {
            interp.exec_mut().ready.push_back(id);
        }
    }
    Ok(Value::None)
}

/// `__event_clear(e)`
pub(crate) fn bi_event_clear(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let h = event_handle(&args)?;
    if let Some(st) = interp.events.states.get_mut(&h) {
        st.0 = false;
    }
    Ok(Value::None)
}

/// `__event_is_set(e) -> bool`
pub(crate) fn bi_event_is_set(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let h = event_handle(&args)?;
    Ok(Value::Bool(interp.events.states.get(&h).map_or(false, |st| st.0)))
}

/// `__event_wait(e)`: at once when the event is set, else the running
/// coroutine waits until `set` wakes it.
pub(crate) fn bi_event_wait(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let h = event_handle(&args)?;
    if interp.events.states.get(&h).map_or(true, |st| st.0) {
        return Ok(Value::None);
    }
    if !interp.in_coroutine() {
        return Err(Signal::Panic(exception("RuntimeError", "deadlock: Event.wait() outside an event loop, and nothing can set the event")));
    }
    let ex = interp.exec_mut();
    let (x, id) = (ex.id, ex.current.unwrap());
    if let Some(st) = interp.events.states.get_mut(&h) {
        st.1.push((x, id));
    }
    interp.coro_suspend();
    Ok(Value::None)
}
