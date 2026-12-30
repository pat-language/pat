//! Generators in the interpreter (spec/types.md, Generators): the
//! reference semantics of the runtime's (runtime/c/generator.c).
//!
//! The MIR splits a generator into its body and the function that makes
//! it (src/mir_gen.rs): `__gen_new(body, args...)` makes a coroutine that
//! calls the body on a stack of its own, `__yield(v)` suspends it with
//! `v`, and resuming it hands the `yield` the error to raise there, if
//! any (`throw(e)`, `close()`'s GeneratorExit). A generator dropped
//! while it waits at a `yield` is closed: its `finally` blocks run.
//!
//! The running generators' yielders form a stack (the innermost last): a
//! generator's body pushes its yielder when it starts and after each
//! `yield`, and pops it at each `yield` and at its end, so `__yield`
//! always finds the running one on top.
//!
//! A generator's frames hold its interpreter's place: it runs only from
//! the interpreter that made it, still at that place (`Home`); resumed
//! from anywhere else it is refused, and dropped it never runs.

use super::*;
use corosensei::stack::DefaultStack;
use std::cell::Cell;
use corosensei::{Coroutine, CoroutineResult, Yielder};

/// A generator's stack (virtual memory, committed as it is touched).
const GEN_STACK_SIZE: usize = 16 << 20;

type GenCoro = Coroutine<Option<Value>, Value, InterpResult<Value>, DefaultStack>;
pub(crate) type GenYielder = Yielder<Option<Value>, Value>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Fresh,
    Suspended,
    Running,
    Done,
}

pub struct GenVal {
    /// the coroutine (taken out while it runs, gone at its end)
    co: RefCell<Option<GenCoro>>,
    state: Cell<State>,
    /// the interpreter that made it, and where
    home: Home,
}

impl Drop for GenVal {
    fn drop(&mut self) {
        // a generator dropped where the interpreter could not close it
        // keeps its stack (unwinding it would skip its `finally` blocks
        // anyway)
        if let Some(co) = self.co.get_mut().take() {
            if self.state.get() == State::Suspended {
                std::mem::forget(co);
            }
        }
    }
}

fn gen_of(v: &Value) -> InterpResult<&GenVal> {
    match v {
        Value::Native(n) => match n.as_ref() {
            NativeVal::Gen(g) => Ok(g),
            _ => Err(type_error("not a generator".to_string())),
        },
        _ => Err(type_error("not a generator".to_string())),
    }
}

/// `__gen_new(body, args...)`: the generator of a call (nothing runs).
pub(crate) fn bi_gen_new(interp: &mut Interp, mut args: Vec<Value>) -> InterpResult<Value> {
    if args.is_empty() {
        return Err(type_error("__gen_new takes the body".to_string()));
    }
    let body = args.remove(0);
    let home = interp.home();
    let ip: *mut Interp = interp;
    let stack = DefaultStack::new(GEN_STACK_SIZE).map_err(|_| Signal::Panic(exception("RuntimeError", "out of memory (generator stack)")))?;
    let co = Coroutine::with_stack(stack, move |y: &GenYielder, _first: Option<Value>| {
        // SAFETY: the body runs only inside `run`, which resumes the
        // coroutine only for the interpreter of `home`, still at `ip`
        // (`is_home`), and holds it mutably borrowed for the resume: the
        // body is the only code touching it meanwhile. A coroutine never
        // resumed is dropped without running.
        let interp = unsafe { &mut *ip };
        interp.gen_yielders.push(y as *const _);
        let _pop = PopYielder(ip);
        interp.call_value(body, args, vec![])
    });
    Ok(Value::Native(Rc::new(NativeVal::Gen(GenVal { co: RefCell::new(Some(co)), state: Cell::new(State::Fresh), home }))))
}

/// Pops the body's yielder when the body ends, returning or unwinding:
/// `gen_yielders` never keeps the yielder of a stack that is gone.
struct PopYielder(*mut Interp);

impl Drop for PopYielder {
    fn drop(&mut self) {
        // SAFETY: made and dropped on the generator's body's stack while
        // that body runs, for its interpreter at its home (see
        // `bi_gen_new`)
        unsafe { (*self.0).gen_yielders.pop() };
    }
}

/// `__yield(v)`: suspend the running generator with `v`; resumed, raise
/// the error thrown in, if any.
pub(crate) fn bi_yield(interp: &mut Interp, args: Vec<Value>) -> InterpResult<Value> {
    let v = args.into_iter().next().unwrap_or(Value::None);
    let Some(y) = interp.gen_yielders.pop() else {
        return Err(Signal::Panic(exception("RuntimeError", "yield outside a running generator")));
    };
    // SAFETY: an entry of `gen_yielders` is the yielder of a generator
    // whose body is running (pushed when it starts and after each
    // `yield`, popped here before it suspends and by `PopYielder` when
    // it ends), so it lives on a stack that is alive
    let thrown = unsafe { (*y).suspend(v) };
    interp.gen_yielders.push(y);
    match thrown {
        Some(e) => Err(Signal::Raise(e)),
        None => Ok(Value::None),
    }
}

/// Run the generator to its next `yield` (its item), or its end (None);
/// `thrown` is raised at the `yield` it waits at. The error it ends
/// with is raised here. Only the interpreter that made it, still where
/// it was then, runs it.
fn run(i: &mut Interp, g: &GenVal, thrown: Option<Value>) -> InterpResult<Option<Value>> {
    match g.state.get() {
        State::Running => return Err(Signal::Panic(exception("ValueError", "generator already executing"))),
        State::Done => return Ok(None),
        _ => {}
    }
    if !i.is_home(g.home) {
        return Err(Signal::Panic(exception("RuntimeError", "generator resumed by another interpreter than the one that made it, or after that interpreter moved")));
    }
    let Some(mut co) = g.co.borrow_mut().take() else { return Ok(None) };
    g.state.set(State::Running);
    match co.resume(thrown) {
        CoroutineResult::Yield(v) => {
            *g.co.borrow_mut() = Some(co);
            g.state.set(State::Suspended);
            Ok(Some(v))
        }
        CoroutineResult::Return(r) => {
            g.state.set(State::Done);
            match r {
                Ok(_) => Ok(None),
                Err(e @ (Signal::Raise(_) | Signal::Panic(_))) => Err(e),
                Err(_) => Ok(None),
            }
        }
    }
}

fn option(item: Option<Value>) -> Value {
    match item {
        Some(v) => enum_val("Option", "Some", vec![v]),
        None => enum_val("Option", "None", vec![]),
    }
}

/// `g.next()`: the next item, None at the end.
pub(crate) fn m_gen_next(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    Ok(option(run(i, gen_of(&recv)?, None)?))
}

/// `g.throw(e)`: `e` raised at the `yield` it waits at; the next item, or
/// None. A generator not started, or ended, raises `e` at once.
pub(crate) fn m_gen_throw(i: &mut Interp, recv: Value, args: Vec<Value>) -> InterpResult<Value> {
    let g = gen_of(&recv)?;
    let e = args.into_iter().next().unwrap_or(Value::None);
    if matches!(g.state.get(), State::Fresh | State::Done) {
        g.state.set(State::Done);
        g.co.borrow_mut().take();
        return Err(Signal::Raise(e));
    }
    Ok(option(run(i, g, Some(e))?))
}

/// close(): GeneratorExit raised at the `yield` it waits at; the other
/// error it ends with is raised here, a `yield` instead is a fault.
fn close(i: &mut Interp, g: &GenVal) -> InterpResult<()> {
    if g.state.get() == State::Fresh {
        g.state.set(State::Done);
        g.co.borrow_mut().take();
    }
    if g.state.get() != State::Suspended {
        return Ok(());
    }
    match run(i, g, Some(exception("GeneratorExit", ""))) {
        Ok(Some(_)) => Err(Signal::Panic(exception("RuntimeError", "generator ignored GeneratorExit"))),
        Ok(None) => Ok(()),
        Err(Signal::Raise(Value::Exception(x))) if x.type_name == "GeneratorExit" => Ok(()),
        Err(e) => Err(e),
    }
}

pub(crate) fn m_gen_close(i: &mut Interp, recv: Value, _args: Vec<Value>) -> InterpResult<Value> {
    close(i, gen_of(&recv)?)?;
    Ok(Value::None)
}

impl Interp {
    /// A generator's last holder lets go: closed if it waits at a
    /// `yield` (an error its close raises is reported, never swallowed; a
    /// panic is raised after the statement letting it go). One of
    /// another interpreter, or made before this one moved, cannot run:
    /// it keeps its stack, as a generator dropped outside the
    /// interpreter.
    pub(crate) fn drop_generator(&mut self, g: &GenVal) {
        if g.state.get() != State::Suspended || !self.is_home(g.home) {
            return;
        }
        match close(self, g) {
            Ok(()) => {}
            Err(sig @ Signal::Raise(_)) => {
                let line = format!("generator closed with an error: {}\n", self.signal_message(&sig));
                let at = self.out.borrow().len();
                self.err.borrow_mut().push((at, line));
                self.output_written(true);
            }
            // the panic goes on once the statement letting the
            // generator go is done (it ends the program as any panic,
            // and never the host running the interpreter)
            Err(sig @ Signal::Panic(_)) => super::note_drop_panic(sig),
            Err(_) => {}
        }
    }
}
