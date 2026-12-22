//! Tasks, channels and atomics in the interpreter (spec/stdlib.md
//! std.task, std.sync): the reference schedule.
//!
//! One task runs at a time, on the interpreter's thread. Each spawned
//! task runs on a stack of its own — a coroutine like those of the
//! async executor (src/interp/aio.rs) — so a task that waits keeps its
//! frames and resumes where it waited. Main is context 0 and runs on
//! the thread's stack; the tasks are contexts 1, 2, ... in spawn order.
//! The switches happen only where a context waits:
//! - `join`/`await` of an unfinished task: that task runs if it can
//!   (join-first), else the oldest runnable context;
//! - `recv` on an empty open channel, `send` on a full one, `lock` of a
//!   lock another task holds: the oldest runnable context;
//! - a task's end: its joiner if it waits, else the oldest runnable;
//! - main's end: every task left runs to completion, in spawn order.
//!
//! A task that waits suspends its coroutine; main, when it waits, runs
//! the loop that resumes the tasks until main itself can go on. A
//! channel operation that unblocks a waiter makes it runnable; it runs
//! when the current context waits or ends. With every context blocked,
//! the program is deadlocked: main panics, naming each wait.
//!
//! A wait inside a future driven by `block_on` suspends that future's
//! coroutine; its executor, with nothing else ready, makes the context
//! wait for any of its futures' waits (src/interp/aio.rs).
//!
//! A task's frames hold its interpreter's place: it is resumed only by
//! that interpreter still at the place where the task started (`Home`);
//! resumed after the interpreter moved, the task ends with a fault.

use super::*;
use corosensei::stack::DefaultStack;
use corosensei::{Coroutine, CoroutineResult, Yielder};
use std::collections::VecDeque;

/// A task's stack: the interpreter recurses deeply (virtual memory,
/// committed as it is touched).
const TASK_STACK_SIZE: usize = 64 << 20;

type TaskCoro = Coroutine<(), (), InterpResult<Value>, DefaultStack>;

/// What a spawned task runs: a call (its callee and arguments
/// evaluated at the spawn), or a value already computed (a future is
/// driven by the task).
pub(crate) enum Work {
    Call(Value, Vec<Value>, Vec<(String, Value)>),
    Value(Value),
}

/// What a blocked context waits for.
pub(crate) enum Wait {
    /// the end of a task it joins or awaits
    Join(usize),
    /// main's end: the end of a task left running
    End(usize),
    /// an item, or the close, of an empty channel
    Recv(Rc<NativeVal>),
    /// room in a full channel
    Send(Rc<NativeVal>),
    /// a lock another context holds (the kind of hold wanted)
    Lock(Rc<NativeVal>, u8),
    /// any of the waits of the futures a `block_on` drives
    Any(Vec<Wait>),
    /// a turn for the others: an executor whose futures wait on sockets
    /// or timers (src/interp/aio.rs) before it pauses; it runs again
    /// once no other context can, the yielding ones in turn
    Yield,
}

impl Wait {
    /// Does `f` match this wait (or, for `Any`, one of its waits)?
    fn has(&self, f: &dyn Fn(&Wait) -> bool) -> bool {
        match self {
            Wait::Any(ws) => ws.iter().any(|w| w.has(f)),
            w => f(w),
        }
    }
}

enum State {
    /// spawned, not started: the work, run on the first switch to it
    Queued(Work),
    /// unblocked, waiting for its turn
    Runnable,
    Running,
    Blocked(Wait),
    Done,
}

struct Ctx {
    state: State,
    /// the task's stack, once started (none for main)
    co: Option<TaskCoro>,
    /// its yielder while its body runs
    yielder: *const Yielder<(), ()>,
    /// where its interpreter was when it started (none before)
    home: Option<Home>,
    /// the async executor it was driving when it was suspended
    exec: Option<Box<aio::Exec>>,
    /// the task's handle (none for main)
    task: Option<Rc<TaskVal>>,
    /// `task 2 (worker)`, `main`
    label: String,
}

impl Drop for Ctx {
    fn drop(&mut self) {
        // a task left suspended (a deadlock): its stack is not unwound
        if let Some(co) = self.co.take() {
            if co.started() && !co.done() {
                std::mem::forget(co);
            }
        }
    }
}

/// The contexts and which one runs.
pub(crate) struct Sched {
    ctxs: Vec<Ctx>,
    cur: usize,
    /// the context the one that just waited prefers to run next (the
    /// task it joins)
    prefer: Option<usize>,
    /// the context that yielded last (the yielding ones take turns
    /// after it)
    last_yield: usize,
}

impl Default for Sched {
    fn default() -> Sched {
        Sched {
            ctxs: vec![Ctx { state: State::Running, co: None, yielder: std::ptr::null(), home: None, exec: None, task: None, label: "main".to_string() }],
            cur: 0,
            prefer: None,
            last_yield: 0,
        }
    }
}

impl Sched {
    /// The context running.
    pub(crate) fn current(&self) -> usize {
        self.cur
    }
}

/// A channel's queue (`Channel(capacity)`, std.sync).
pub struct ChanVal {
    /// the items it may queue (0: no bound)
    pub cap: usize,
    pub items: RefCell<VecDeque<Value>>,
    pub closed: std::cell::Cell<bool>,
}

fn chan_of(v: &Value) -> InterpResult<Rc<NativeVal>> {
    match v {
        Value::Native(n) if matches!(n.as_ref(), NativeVal::Chan(_)) => Ok(n.clone()),
        _ => Err(type_error("expected a channel".to_string())),
    }
}

fn chan_val(n: &NativeVal) -> &ChanVal {
    match n {
        NativeVal::Chan(c) => c,
        _ => unreachable!(),
    }
}

/// A runtime fault: the panic channel.
fn fault(msg: &str) -> Signal {
    Signal::Panic(exception("RuntimeError", msg))
}

impl Interp {
    /// `spawn`: a queued task (it runs at the first wait that reaches it).
    pub(crate) fn spawn_task(&mut self, work: Work, site: Option<crate::lexer::Span>) -> Value {
        let id = self.sched.ctxs.len();
        let label = match &work {
            Work::Call(Value::MirFunction(f), ..) => format!("task {} ({})", id, f.def.name),
            _ => format!("task {}", id),
        };
        let t = Rc::new(TaskVal::new(Some(id), None, site));
        self.sched.ctxs.push(Ctx {
            state: State::Queued(work),
            co: None,
            yielder: std::ptr::null(),
            home: None,
            exec: None,
            task: Some(t.clone()),
            label,
        });
        self.tasks.push(t.clone());
        Value::Task(Rc::new(super::TaskHandle(t)))
    }

    /// `join` / `await`: the task's outcome, waiting for its end
    /// (re-raised on its own channel when it failed).
    pub(crate) fn join_task(&mut self, t: &Rc<TaskVal>) -> InterpResult<Value> {
        t.joined.set(true);
        loop {
            if let Some(r) = t.result.borrow().as_ref() {
                return match r {
                    Ok(v) => Ok(v.clone()),
                    Err(sig) => Err(sig.clone()),
                };
            }
            let Some(id) = t.ctx else { unreachable!("a task without a context is complete") };
            self.block(Wait::Join(id))?;
        }
    }

    /// Main's end: every task left runs to completion, in spawn order
    /// (their failures stay for the detached report).
    pub(crate) fn finish_tasks(&mut self) -> InterpResult<()> {
        let mut i = 1;
        while i < self.sched.ctxs.len() {
            while !matches!(self.sched.ctxs[i].state, State::Done) {
                self.block(Wait::End(i))?;
            }
            i += 1;
        }
        Ok(())
    }

    /// Can context `id` run: queued, made runnable, or waiting for a
    /// lock now free? (A yielding one runs only when none of these can.)
    fn runnable(&self, id: usize) -> bool {
        match &self.sched.ctxs[id].state {
            State::Queued(_) | State::Runnable => true,
            State::Blocked(w) => w.has(&|w| matches!(w, Wait::Lock(l, kind) if self.lock_free_for(id, l, *kind))),
            _ => false,
        }
    }

    fn yielding(&self, id: usize) -> bool {
        matches!(&self.sched.ctxs[id].state, State::Blocked(Wait::Yield))
    }

    /// The context to run next: `prefer` if it can run, else the oldest
    /// runnable one, else the yielding one after the last to yield.
    fn pick(&self, prefer: Option<usize>) -> Option<usize> {
        if let Some(p) = prefer.filter(|&p| self.runnable(p)) {
            return Some(p);
        }
        let n = self.sched.ctxs.len();
        (0..n).find(|&i| self.runnable(i)).or_else(|| (1..=n).map(|k| (self.sched.last_yield + k) % n).find(|&i| self.yielding(i)))
    }

    /// Is a context other than the running one able to run, or yielding?
    pub(crate) fn others_can_run(&self) -> bool {
        let me = self.sched.cur;
        (0..self.sched.ctxs.len()).any(|i| i != me && (self.runnable(i) || self.yielding(i)))
    }

    /// Give the other contexts a turn (an executor about to pause): back
    /// once none of them can run, the yielding ones in turn.
    pub(crate) fn yield_context(&mut self) -> InterpResult<()> {
        self.sched.last_yield = self.sched.cur;
        self.block_context(Wait::Yield)
    }

    /// Make every context blocked on a wait `f` matches runnable.
    fn wake(&mut self, f: impl Fn(&Wait) -> bool) {
        for c in self.sched.ctxs.iter_mut() {
            if matches!(&c.state, State::Blocked(w) if w.has(&f)) {
                c.state = State::Runnable;
            }
        }
    }

    /// The running context waits; it returns once it runs again (the
    /// caller then rechecks what it waited for). Inside a future that
    /// `block_on` drives, the future's coroutine waits instead.
    pub(crate) fn block(&mut self, wait: Wait) -> InterpResult<()> {
        if self.in_coroutine() {
            self.aio_block(wait);
            return Ok(());
        }
        self.block_context(wait)
    }

    /// The running context waits: a task suspends its stack (main's loop
    /// resumes it); main runs the other contexts until it can go on.
    pub(crate) fn block_context(&mut self, wait: Wait) -> InterpResult<()> {
        let me = self.sched.cur;
        let prefer = match &wait {
            Wait::Join(t) | Wait::End(t) => Some(*t),
            _ => None,
        };
        self.sched.ctxs[me].state = State::Blocked(wait);
        if me != 0 {
            self.sched.prefer = prefer;
            let y = self.sched.ctxs[me].yielder;
            // SAFETY: context `me` is running, so its body runs (main,
            // the only one without a coroutine, is context 0): its
            // yielder, set when that body started, is on its live stack
            unsafe { (*y).suspend(()) };
            return Ok(());
        }
        let mut prefer = prefer;
        loop {
            let Some(n) = self.pick(prefer) else {
                let msg = self.deadlock_message();
                self.sched.ctxs[0].state = State::Running;
                return Err(fault(&msg));
            };
            if n == 0 {
                self.sched.ctxs[0].state = State::Running;
                return Ok(());
            }
            prefer = match self.resume_task(n) {
                Ok(p) => p,
                Err(e) => {
                    self.sched.ctxs[0].state = State::Running;
                    return Err(e);
                }
            };
        }
    }

    /// Run task `n` until it waits or ends (starting it when queued):
    /// the context to prefer next — what it joins, or its joiner.
    fn resume_task(&mut self, n: usize) -> InterpResult<Option<usize>> {
        if let State::Queued(_) = &self.sched.ctxs[n].state {
            let State::Queued(work) = std::mem::replace(&mut self.sched.ctxs[n].state, State::Running) else { unreachable!() };
            let ip: *mut Interp = self;
            let stack = DefaultStack::new(TASK_STACK_SIZE).map_err(|_| fault("cannot allocate a task's stack"))?;
            let co = Coroutine::with_stack(stack, move |y: &Yielder<(), ()>, ()| {
                // SAFETY: the coroutine belongs to this interpreter's
                // context `n` (it goes with the interpreter, never
                // resumed then) and is resumed only below, by this
                // interpreter still at `ip` (`is_home` of the context's
                // home), which stays mutably borrowed for the resume:
                // the body is the only code touching it meanwhile
                let interp = unsafe { &mut *ip };
                interp.sched.ctxs[n].yielder = y as *const _;
                interp.run_work(work)
            });
            self.sched.ctxs[n].co = Some(co);
            self.sched.ctxs[n].home = Some(self.home());
        } else if let Some(h) = self.sched.ctxs[n].home {
            if !self.is_home(h) {
                return Err(self.task_moved(n));
            }
        }
        self.sched.ctxs[n].state = State::Running;
        let mut co = self.sched.ctxs[n].co.take().expect("a task's stack");
        // the async executor belongs to the context driving it
        let main_exec = self.exec.take();
        self.exec = self.sched.ctxs[n].exec.take();
        self.sched.cur = n;
        self.sched.prefer = None;
        let r = co.resume(());
        self.sched.cur = 0;
        self.sched.ctxs[n].exec = std::mem::replace(&mut self.exec, main_exec);
        match r {
            CoroutineResult::Yield(()) => {
                self.sched.ctxs[n].co = Some(co);
                Ok(self.sched.prefer.take())
            }
            CoroutineResult::Return(result) => {
                if let Some(t) = &self.sched.ctxs[n].task {
                    *t.result.borrow_mut() = Some(result);
                }
                self.sched.ctxs[n].state = State::Done;
                self.sched.ctxs[n].exec = None;
                // its joiner, runnable now, first
                let joiner = (0..self.sched.ctxs.len()).find(|&i| {
                    matches!(&self.sched.ctxs[i].state, State::Blocked(w) if w.has(&|w| matches!(w, Wait::Join(t) | Wait::End(t) if *t == n)))
                });
                self.wake(|w| matches!(w, Wait::Join(t) | Wait::End(t) if *t == n));
                Ok(joiner)
            }
        }
    }

    /// Task `n` cannot resume (its interpreter moved since it started):
    /// it ends with that fault, its stack kept (never run again), and its
    /// joiners wake to it.
    fn task_moved(&mut self, n: usize) -> Signal {
        let sig = fault(&format!("{} resumed after its interpreter moved", self.sched.ctxs[n].label));
        if let Some(t) = &self.sched.ctxs[n].task {
            *t.result.borrow_mut() = Some(Err(sig.clone()));
        }
        self.sched.ctxs[n].state = State::Done;
        // the executor it drove: its futures' frames hold the old place too
        std::mem::forget(self.sched.ctxs[n].exec.take());
        self.wake(|w| matches!(w, Wait::Join(t) | Wait::End(t) if *t == n));
        sig
    }

    /// `deadlock: main joins task 1 (worker); task 1 (worker) receives
    /// from an empty channel`: every blocked context and its wait.
    fn deadlock_message(&self) -> String {
        let label = |i: usize| self.sched.ctxs[i].label.clone();
        fn what(w: &Wait, label: &dyn Fn(usize) -> String) -> String {
            match w {
                Wait::Join(t) => format!("joins {}", label(*t)),
                Wait::End(t) => format!("waits at its end for {}", label(*t)),
                Wait::Recv(_) => "receives from an empty channel".to_string(),
                Wait::Send(_) => "sends to a full channel".to_string(),
                Wait::Lock(..) => "locks a lock a blocked task holds".to_string(),
                Wait::Any(ws) => ws.iter().map(|w| what(w, label)).collect::<Vec<_>>().join(" or "),
                Wait::Yield => "waits on sockets or timers".to_string(),
            }
        }
        let mut waits = Vec::new();
        for c in &self.sched.ctxs {
            if let State::Blocked(w) = &c.state {
                waits.push(format!("{} {}", c.label, what(w, &label)));
            }
        }
        format!("deadlock: {}", waits.join("; "))
    }

    /// The work's outcome: a declared error or a panic is the task's.
    fn run_work(&mut self, work: Work) -> InterpResult<Value> {
        let v = match work {
            Work::Call(f, args, kwargs) => self.call_value(f, args, kwargs)?,
            Work::Value(v) => v,
        };
        // a future is driven to completion inside the task
        match v {
            Value::MirFuture(f) => self.drive_mir_future(f),
            other => Ok(other),
        }
    }

    // ----- channels -----

    /// `Channel(capacity)`.
    pub(crate) fn chan_new(&mut self, cap: Value) -> InterpResult<Value> {
        match cap {
            Value::Int(n) if n >= 0 => Ok(Value::Native(Rc::new(NativeVal::Chan(ChanVal {
                cap: n as usize,
                items: RefCell::new(VecDeque::new()),
                closed: std::cell::Cell::new(false),
            })))),
            Value::Int(_) => Err(fault("Channel: the capacity must be at least 0")),
            other => Err(type_error(format!("Channel() capacity must be int, got {}", type_name(&other)))),
        }
    }

    /// `c.send(x)`: queue `x`, waiting while the channel is full.
    pub(crate) fn chan_send(&mut self, c: &Value, x: Value) -> InterpResult<Value> {
        let n = chan_of(c)?;
        loop {
            let ch = chan_val(&n);
            if ch.closed.get() {
                return Err(fault("send on a closed channel"));
            }
            if ch.cap == 0 || ch.items.borrow().len() < ch.cap {
                ch.items.borrow_mut().push_back(x);
                self.wake(|w| matches!(w, Wait::Recv(r) if Rc::ptr_eq(r, &n)));
                return Ok(Value::None);
            }
            self.block(Wait::Send(n.clone()))?;
        }
    }

    /// `c.recv()`: the oldest item, waiting while the channel is empty
    /// and open; None once it is closed and drained.
    pub(crate) fn chan_recv(&mut self, c: &Value, wait: bool) -> InterpResult<Value> {
        let n = chan_of(c)?;
        loop {
            let ch = chan_val(&n);
            let first = ch.items.borrow_mut().pop_front();
            if let Some(x) = first {
                self.wake(|w| matches!(w, Wait::Send(s) if Rc::ptr_eq(s, &n)));
                return Ok(enum_val("Option", "Some", vec![x]));
            }
            if ch.closed.get() || !wait {
                return Ok(enum_val("Option", "None", vec![]));
            }
            self.block(Wait::Recv(n.clone()))?;
        }
    }

    /// `c.close()`: no more sends; the waiters recheck.
    pub(crate) fn chan_close(&mut self, c: &Value) -> InterpResult<Value> {
        let n = chan_of(c)?;
        chan_val(&n).closed.set(true);
        self.wake(|w| matches!(w, Wait::Recv(r) | Wait::Send(r) if Rc::ptr_eq(r, &n)));
        Ok(Value::None)
    }

    // ----- locks -----

    /// Is `lock` free for context `id` to hold as `kind` (0 a mutex, 1 a
    /// read, 2 a write): no other context's guard conflicts with it?
    fn lock_free_for(&self, id: usize, lock: &Rc<NativeVal>, kind: u8) -> bool {
        !self.live_guards.iter().any(|(w, owner)| {
            *owner != id
                && w.upgrade().is_some_and(|g| match g.as_ref() {
                    NativeVal::Guard(l, k) => Rc::ptr_eq(l, lock) && (kind != 1 || *k != 1),
                    _ => false,
                })
        })
    }

    /// `lock` / `read` / `write`: wait while another context's guard
    /// holds the lock.
    pub(crate) fn lock_wait(&mut self, lock: &Rc<NativeVal>, kind: u8) -> InterpResult<()> {
        while !self.lock_free_for(self.sched.cur, lock, kind) {
            self.block(Wait::Lock(lock.clone(), kind))?;
        }
        Ok(())
    }
}

// ----- the methods -----

pub(crate) fn m_chan_send(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let x = one_arg(args, "send")?;
    i.chan_send(&recv, x)
}

pub(crate) fn m_chan_recv(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    i.chan_recv(&recv, true)
}

pub(crate) fn m_chan_try_recv(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    i.chan_recv(&recv, false)
}

pub(crate) fn m_chan_close(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    i.chan_close(&recv)
}

pub(crate) fn m_chan_len(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    let n = chan_of(&recv)?;
    let len = chan_val(&n).items.borrow().len();
    Ok(Value::Int(len as i64))
}

/// `.clone()` of a channel or an atomic: the same one, shared.
pub(crate) fn m_share(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(recv)
}

fn atomic_of(v: &Value) -> &std::cell::Cell<i64> {
    match v {
        Value::Native(n) => match n.as_ref() {
            NativeVal::Atomic(c) => c,
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}

fn int_arg(v: &Value, what: &str) -> InterpResult<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        other => Err(type_error(format!("{} takes an int, got {}", what, type_name(other)))),
    }
}

/// `Atomic(x)`.
pub(crate) fn atomic_new(x: Value) -> InterpResult<Value> {
    let n = int_arg(&x, "Atomic()")?;
    Ok(Value::Native(Rc::new(NativeVal::Atomic(std::cell::Cell::new(n)))))
}

pub(crate) fn m_atomic_load(_i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(Value::Int(atomic_of(&recv).get()))
}

pub(crate) fn m_atomic_store(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let v = int_arg(&one_arg(args, "store")?, "store()")?;
    atomic_of(&recv).set(v);
    Ok(Value::None)
}

/// `a.add(d)`: the value before; an overflow panics, the value unchanged.
pub(crate) fn m_atomic_add(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let d = int_arg(&one_arg(args, "add")?, "add()")?;
    let cell = atomic_of(&recv);
    let old = cell.get();
    cell.set(old.checked_add(d).ok_or_else(|| fault("integer overflow"))?);
    Ok(Value::Int(old))
}

pub(crate) fn m_atomic_compare_exchange(_i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let [expected, new] = args.as_slice() else {
        return Err(type_error("compare_exchange() takes 2 arguments".to_string()));
    };
    let (expected, new) = (int_arg(expected, "compare_exchange()")?, int_arg(new, "compare_exchange()")?);
    let cell = atomic_of(&recv);
    if cell.get() == expected {
        cell.set(new);
        return Ok(Value::Bool(true));
    }
    Ok(Value::Bool(false))
}
