//! `@no_alloc` and `@no_panic` (spec/effects.md): what a function so marked
//! reaches, checked on the LIR as the lowering makes it, before any
//! optimization. Every backend translates this LIR, so the answer is the
//! same whatever the target, the optimization level and LLVM's version, and
//! nothing the lowering adds (a count changed, a check that can panic)
//! escapes it.
//!
//! The check follows the calls from each marked function. A call of the C
//! runtime is judged by its name (`QUIET`, `COUNTS`, `PANICS`; any other
//! may allocate and panic). A check that can panic is a branch to a block
//! that calls one of those: `Ranges` finds the blocks no execution reaches,
//! by the interval each integer is in. In the functions a `@no_panic`
//! function reaches, those blocks are then removed, so that no backend has
//! to find it again.

use super::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// The decorators.
pub const NO_ALLOC: &str = "no_alloc";
pub const NO_PANIC: &str = "no_panic";

/// The C functions the compiled code calls that neither allocate, free,
/// change a reference count nor panic (std.math's are, too: `quiet`).
pub const QUIET: &[&str] = &[
    "memchr",
    "memcmp",
    "memcpy",
    "memmove",
    "memset",
    "strlen",
    "pat_atomic_cas",
    "pat_atomic_load",
    "pat_atomic_store",
    "pat_box_bool",
    "pat_box_none",
    "pat_enum_is_variant",
    "pat_error_is",
    "pat_float_to_bits",
    "pat_floordiv_float",
    "pat_is_err",
    "pat_is_none",
    "pat_is_ok",
    "pat_is_some",
    "pat_mod_float",
    "pat_num_round",
    "pat_num_round_int",
    "pat_perf_counter",
    "pat_pow_float",
    "pat_powd",
    "pat_powf32",
    "pat_result_is_err",
    "pat_str_contains",
    "pat_str_ends_with",
    "pat_str_starts_with",
    "pat_truthy",
    "pat_utf8_count_valid",
    "pat_utf8_valid",
];

/// Those that change a reference count and do nothing else.
pub const COUNTS: &[&str] = &["pat_retain"];

/// Those that can panic and do nothing else.
pub const PANICS: &[&str] = &[
    "pat_atomic_add",
    "pat_div_int",
    "pat_field_get_raw",
    "pat_float_to_int",
    "pat_int_overflow",
    "pat_list_get_raw",
    "pat_math1_f32",
    "pat_mod_int",
    "pat_panic_msg",
    "pat_panic_obj",
    "pat_pow_int",
    "pat_range_check_step",
    "pat_shl_int",
    "pat_shr_int",
    "pat_str_cstr",
    "pat_unbox_char",
    "pat_unbox_float",
    "pat_unbox_int",
    "pat_unbox_ptr",
    "pat_unwrap_bad",
];

/// The runtime's part of an exported function's wrapper: the program's
/// initialization at the first call and the flush after it, which are not
/// the function's.
const BOUNDARY: &[&str] = &["pat_ensure_init", "pat_export_leave"];

const ALLOCATORS: &[&str] = &["malloc", "calloc", "realloc", "free"];

/// The record of what a function owns, for a panic to drop: a function has
/// one when it owns a value whose type has a `drop`.
const FRAME: &[&str] = &["pat_frame_push", "pat_frame_add", "pat_frame_pop"];

/// The data word of PAT_DEBUG_PTR's flag.
const PTR_DEBUG: &str = "pat_ptr_dbg";

/// A refused function: where, and what to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub span: Span,
    pub message: String,
}

impl Refusal {
    /// As the build's messages have it: `file:line:col: error: message`,
    /// or without the file for the entry.
    pub fn report(&self) -> String {
        let (s, m) = (self.span, &self.message);
        match crate::codegen::library_file_name(s.file).or_else(|| crate::modules::file_name(s.file)) {
            Some(f) => format!("{}:{}:{}: error: {}", f, s.line, s.col, m),
            None => format!("{}:{}: {}", s.line, s.col, m),
        }
    }
}

/// What is checked, of the two.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Promise {
    NoAlloc,
    NoPanic,
}

impl Promise {
    fn decorator(self) -> &'static str {
        match self {
            Promise::NoAlloc => "@no_alloc",
            Promise::NoPanic => "@no_panic",
        }
    }
}

/// A function of the runtime's that works before the program's
/// initialization: it neither makes a value nor reads the runtime's tables.
pub fn works_early(name: &str) -> bool {
    QUIET.contains(&name) || PANICS.contains(&name) || ALLOCATORS.contains(&name) || is_math(name)
}

fn is_math(name: &str) -> bool {
    use crate::num::{math_symbol, MATH1, MATH2, MATH3};
    MATH1.iter().chain(MATH2).chain(MATH3).any(|m| math_symbol(m) == name)
}

/// Check the marked functions of a module, and remove from the functions
/// that a `@no_panic` function reaches the checks that cannot fail.
/// `trusted`: the program's `extern "C"` functions.
pub fn check(m: &mut Module, trusted: &HashSet<String>) -> Result<(), Refusal> {
    let index: HashMap<String, usize> = m.funcs.iter().enumerate().map(|(i, f)| (f.name.clone(), i)).collect();
    for promise in [Promise::NoAlloc, Promise::NoPanic] {
        let mut walk = Walk { m, index: &index, trusted, promise, ranges: HashMap::new(), done: HashSet::new(), path: Vec::new() };
        let roots: Vec<usize> = (0..walk.m.funcs.len())
            .filter(|&i| {
                let n = &walk.m.funcs[i].notes;
                if promise == Promise::NoAlloc { n.no_alloc } else { n.no_panic }
            })
            .collect();
        for r in roots {
            walk.function(r)?;
        }
        if promise == Promise::NoPanic {
            let reached = std::mem::take(&mut walk.ranges);
            for (i, r) in reached {
                r.simplify(&mut m.funcs[i]);
            }
        }
    }
    Ok(())
}

/// A function of the module (its place in `funcs`) judged as if it were
/// marked, for the tests.
pub fn verdict(m: &Module, i: usize, promise: Promise, trusted: &HashSet<String>) -> Result<(), Refusal> {
    let index: HashMap<String, usize> = m.funcs.iter().enumerate().map(|(i, f)| (f.name.clone(), i)).collect();
    Walk { m, index: &index, trusted, promise, ranges: HashMap::new(), done: HashSet::new(), path: Vec::new() }.function(i)
}

struct Walk<'a> {
    m: &'a Module,
    index: &'a HashMap<String, usize>,
    trusted: &'a HashSet<String>,
    promise: Promise,
    ranges: HashMap<usize, Reached>,
    /// the functions already followed (one being followed is: a recursion
    /// adds nothing to what the function does)
    done: HashSet<usize>,
    /// the functions from the marked one to this one, each with the place
    /// of the call that leads on
    path: Vec<(usize, Span)>,
}

impl Walk<'_> {
    fn function(&mut self, i: usize) -> Result<(), Refusal> {
        if !self.done.insert(i) {
            return Ok(());
        }
        let m = self.m;
        let f = &m.funcs[i];
        let reached = Reached::of(f, self.promise == Promise::NoPanic);
        let notes: HashMap<(usize, usize), &CallNote> = f.notes.calls.iter().map(|c| ((c.block as usize, c.index as usize), c)).collect();
        // (in the library's functions an overflow is said last: the index
        // out of bounds that it leads to says more; and in all of them the
        // panic frame of the values that it owns)
        let own = !is_internal_file(f.place.file);
        let late = |i: &Inst| matches!(i, Inst::Call(Callee::Direct(n), _) if FRAME.contains(&n.as_str()) || (!own && n == "pat_int_overflow"));
        let calls = |last: bool| {
            let live = f.blocks.iter().enumerate().filter(|(b, _)| reached.blocks[*b]);
            live.flat_map(move |(b, block)| block.insts.iter().enumerate().filter(move |(_, i)| late(&i.inst) == last).map(move |(k, i)| (b, block, k, &i.inst)))
        };
        for (b, block, k, inst) in calls(false).chain(calls(true)) {
            let Inst::Call(callee, args) = inst else { continue };
            if reached.passed.contains(&(b, k)) {
                continue;
            }
            let (span, what) = notes.get(&(b, k)).map_or((f.place, ""), |c| (if c.span.line > 0 { c.span } else { f.place }, &*c.what));
            self.path.push((i, span));
            match callee {
                Callee::Indirect(..) => return Err(self.refusal("it calls a function value, whose code is not known here".to_string())),
                Callee::Direct(name) => match self.index.get(name).or_else(|| self.replaced(name)) {
                    Some(&g) => self.function(g)?,
                    None => {
                        // a panic's block: what comes after its last call
                        // is not reached
                        let ends = block.term == Some(Term::Trap) && k + 1 == block.insts.len();
                        if let Some(why) = self.refused(f, name, args, what, ends) {
                            return Err(self.refusal(why));
                        }
                    }
                },
            }
            self.path.pop();
        }
        self.ranges.insert(i, reached);
        Ok(())
    }

    /// The program's own version of a C function that the compiled code
    /// calls (`export def memset`); an allocation is one whoever answers it.
    fn replaced(&self, name: &str) -> Option<&usize> {
        if ALLOCATORS.contains(&name) { None } else { self.index.get(&format!("\u{1}{}", name)) }
    }

    /// Why a call of a function outside the module breaks the promise.
    fn refused(&self, f: &Func, name: &str, args: &[Value], what: &str, ends: bool) -> Option<String> {
        if BOUNDARY.contains(&name) || QUIET.contains(&name) || is_math(name) {
            return None;
        }
        if self.trusted.contains(name) && !ALLOCATORS.contains(&name) {
            return None;
        }
        // the report of an `extern "C"` function that broke its `-> Never`
        // (what C declares is the program's to answer for)
        if name == "pat_never_returned" {
            return None;
        }
        // an unset module variable's report, which does not return
        let unset = name == "pat_global_get" && ends;
        let (counts, panics) = (COUNTS.contains(&name), PANICS.contains(&name) || unset);
        let this = |what: &str| if what.is_empty() { "this".to_string() } else { what.to_string() };
        match self.promise {
            Promise::NoAlloc if panics => None,
            Promise::NoPanic if counts || name == "free" => None,
            Promise::NoAlloc if counts => Some(format!("{} changes a reference count", this(what))),
            Promise::NoPanic if panics => Some(match name {
                "pat_int_overflow" => {
                    let method = match what {
                        "`+`" | "`+=`" => Some("add"),
                        "`-`" | "`-=`" => Some("sub"),
                        "`*`" | "`*=`" => Some("mul"),
                        _ => None,
                    };
                    match method {
                        Some(m) => format!("{} can overflow (`a.wrapping_{m}(b)` wraps, `a.checked_{m}(b)` gives an Option)", what),
                        None if what.ends_with("(...)`") => format!("{} can overflow: its argument is not known to fit", what),
                        None => format!("{} can overflow", this(what)),
                    }
                }
                "pat_div_int" | "pat_mod_int" => format!("the divisor of {} is not known to be positive", this(what)),
                "pat_shl_int" | "pat_shr_int" => format!("the count of {} is not known to be within the width", this(what)),
                "pat_range_check_step" => "the step of `range` is not known to be other than zero".to_string(),
                "pat_float_to_int" => format!("{} can overflow: a float may be outside the integers", this(what)),
                "pat_pow_int" => "`**` can overflow".to_string(),
                "pat_panic_obj" if what.starts_with("`panic(") => format!("{} can be reached", what),
                "pat_panic_obj" | "pat_unwrap_bad" => format!("{} can panic", this(what)),
                "pat_global_get" => format!("the module variable `{}` may be read before it has its value (a number or a pointer declared with a constant always has it)", self.text(f, args[0]).unwrap_or_default()),
                _ => match args.first().filter(|_| name == "pat_panic_msg").and_then(|a| self.text(f, *a)) {
                    Some(t) => format!("{} can panic ({})", this(what), t),
                    None => format!("{} can panic", this(what)),
                },
            }),
            _ => {
                let does = match name {
                    "pat_release" | "pat_drop" | "pat_unwind_drop" => match self.promise {
                        Promise::NoAlloc => "releases a value, which changes its reference count and may free it".to_string(),
                        Promise::NoPanic => "releases a value, whose `drop` may panic".to_string(),
                    },
                    _ if FRAME.contains(&name) => "owns a value with a `drop`, recorded for a panic to run it".to_string(),
                    "pat_call_method" => "calls a method chosen as the program runs".to_string(),
                    "pat_call_closure" => "calls a function value, whose code is not known here".to_string(),
                    "pat_exit" => "ends the program".to_string(),
                    "free" | "pat_ptr_free" => "frees memory".to_string(),
                    "pat_raise_obj" | "pat_exception_new" => "raises an error, which is allocated".to_string(),
                    _ => {
                        let which = format!(" (the runtime's `{}`)", name);
                        match self.promise {
                            Promise::NoAlloc => format!("allocates memory{}", which),
                            Promise::NoPanic => format!("allocates memory{}, which can fail", which),
                        }
                    }
                };
                Some(format!("{} {}", this(what), does))
            }
        }
    }

    /// The constant text at an address.
    fn text(&self, f: &Func, v: Value) -> Option<String> {
        let name = f.blocks.iter().flat_map(|b| &b.insts).find(|i| i.results.first() == Some(&v)).and_then(|i| match &i.inst {
            Inst::DataAddr(n) => Some(n),
            _ => None,
        })?;
        match &self.m.data.iter().find(|d| d.name == *name)?.init {
            Init::Bytes(b) => Some(String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned()),
            _ => None,
        }
    }

    /// The message, at the last place of the program's own on the path:
    /// the marked function, and each function on the way with the place it
    /// calls the next one at.
    fn refusal(&self, why: String) -> Refusal {
        let own = |s: &Span| s.line > 0 && !is_internal_file(s.file);
        let span = self.path.iter().rev().map(|(_, s)| *s).find(own).unwrap_or(self.path[0].1);
        let label = |i: usize| {
            let f = &self.m.funcs[i];
            let name = if f.notes.label.is_empty() { &f.name } else { &f.notes.label };
            // (the library's instance of a type: `__list_get__int`)
            match name.strip_prefix("__") {
                Some(n) if is_internal_file(f.place.file) => n.split("__").next().unwrap_or(n).to_string(),
                _ => name.clone(),
            }
        };
        let root = self.path[0].0;
        let file = |s: &Span| {
            let path = crate::codegen::library_file_name(s.file).or_else(|| crate::modules::file_name(s.file)).or_else(crate::modules::entry_file_name);
            path.map_or(String::new(), |p| format!("{}:", p.trim_end_matches('>').rsplit(std::path::is_separator).next().unwrap_or(&p)))
        };
        let steps: Vec<String> = self.path.iter().map(|(i, s)| format!("`{}` ({}{})", label(*i), file(s), s.line)).collect();
        Refusal { span, message: format!("`{}` is `{}`, but {}: {}", label(root), self.promise.decorator(), why, steps.join(" -> ")) }
    }
}

/// What the intervals say of a function: the blocks some execution may
/// reach, the branches that always go one way, and the calls that do
/// nothing.
struct Reached {
    blocks: Vec<bool>,
    /// a block's branch: whether it always takes the first edge (true) or
    /// the second (false)
    one_way: BTreeMap<usize, bool>,
    /// the `range` steps known to be other than zero
    passed: HashSet<(usize, usize)>,
}

impl Reached {
    fn of(f: &Func, no_panic: bool) -> Reached {
        Ranges::new(f, no_panic).solve()
    }

    /// The function without what no execution reaches.
    fn simplify(&self, f: &mut Func) {
        for (b, block) in f.blocks.iter_mut().enumerate() {
            if !self.blocks[b] {
                block.insts.clear();
                block.term = Some(Term::Trap);
                continue;
            }
            let mut k = 0;
            block.insts.retain(|_| {
                k += 1;
                !self.passed.contains(&(b, k - 1))
            });
            if let (Some(&first), Some(Term::Brif(_, t, ta, e, ea))) = (self.one_way.get(&b), &block.term) {
                block.term = Some(if first { Term::Jump(*t, ta.clone()) } else { Term::Jump(*e, ea.clone()) });
            }
        }
    }
}

/// The integers a register of `w` bits may hold, read as signed and as
/// unsigned: each an interval, both true of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    w: u32,
    s: (i128, i128),
    u: (i128, i128),
}

impl Range {
    fn full(w: u32) -> Range {
        Range { w, s: (-(1 << (w - 1)), (1 << (w - 1)) - 1), u: (0, (1 << w) - 1) }
    }

    /// The registers whose signed (or unsigned) reading is in an interval;
    /// all of them when it is not within the width.
    fn signed(w: u32, lo: i128, hi: i128) -> Range {
        let f = Range::full(w);
        if lo < f.s.0 || hi > f.s.1 { f } else { Range { s: (lo, hi), ..f }.tight() }
    }
    fn unsigned(w: u32, lo: i128, hi: i128) -> Range {
        let f = Range::full(w);
        if lo < f.u.0 || hi > f.u.1 { f } else { Range { u: (lo, hi), ..f }.tight() }
    }
    fn exact(w: u32, bits: i64) -> Range {
        let s = if w == 64 { bits as i128 } else { ((bits << (64 - w)) >> (64 - w)) as i128 };
        Range::signed(w, s, s)
    }

    /// Each reading narrowed by the other, where the sign is known.
    fn tight(mut self) -> Range {
        let top = 1i128 << self.w;
        for _ in 0..2 {
            if self.s.0 >= 0 {
                self.u = (self.u.0.max(self.s.0), self.u.1.min(self.s.1));
            } else if self.s.1 < 0 {
                self.u = (self.u.0.max(self.s.0 + top), self.u.1.min(self.s.1 + top));
            }
            if self.u.1 < top / 2 {
                self.s = (self.s.0.max(self.u.0), self.s.1.min(self.u.1));
            } else if self.u.0 >= top / 2 {
                self.s = (self.s.0.max(self.u.0 - top), self.s.1.min(self.u.1 - top));
            }
        }
        self
    }

    fn is_empty(&self) -> bool {
        self.s.0 > self.s.1 || self.u.0 > self.u.1
    }

    fn meet(&self, o: &Range) -> Range {
        Range { w: self.w, s: (self.s.0.max(o.s.0), self.s.1.min(o.s.1)), u: (self.u.0.max(o.u.0), self.u.1.min(o.u.1)) }.tight()
    }

    fn hull(&self, o: &Range) -> Range {
        Range { w: self.w, s: (self.s.0.min(o.s.0), self.s.1.max(o.s.1)), u: (self.u.0.min(o.u.0), self.u.1.max(o.u.1)) }
    }

    /// `self`, the bounds that moved since `was` taken to the width's.
    fn widened(&self, was: &Range) -> Range {
        let f = Range::full(self.w);
        let w = |n: (i128, i128), o: (i128, i128), f: (i128, i128)| (if n.0 < o.0 { f.0 } else { n.0 }, if n.1 > o.1 { f.1 } else { n.1 });
        Range { w: self.w, s: w(self.s, was.s, f.s), u: w(self.u, was.u, f.u) }
    }

    fn is_full(&self) -> bool {
        *self == Range::full(self.w)
    }

    fn holds(&self, x: i128) -> bool {
        self.s.0 <= x && x <= self.s.1
    }

    fn one(&self) -> Option<i128> {
        (self.s.0 == self.s.1).then_some(self.s.0)
    }
}

/// What names an integer whose range is followed: what a value of the
/// function was when it was last computed, or what a variable or a value
/// held when a block was last entered, from edges that name it otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Sym {
    Val(u32),
    Met(u32, Key),
}

/// What holds a value: a variable or a value of the LIR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Var(u32),
    Val(u32),
}

type Facts = BTreeMap<Sym, Range>;

/// What follows from a flag: when it is not zero, when it is zero (None:
/// it never is).
#[derive(Clone, Debug, PartialEq)]
struct Cond {
    yes: Option<Facts>,
    no: Option<Facts>,
}

/// What is known at a point of the function. A range or a condition that
/// is not there is not known.
#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    /// what each variable holds, and the values that hold what another
    /// one does
    held: BTreeMap<Key, Sym>,
    ranges: BTreeMap<Sym, Range>,
    conds: BTreeMap<Sym, Rc<Cond>>,
}

impl State {
    fn sym(&self, v: Value) -> Sym {
        self.held.get(&Key::Val(v.0)).copied().unwrap_or(Sym::Val(v.0))
    }

    /// The value `v` is about to be computed (again, in a loop): what held
    /// the one before has a name of its own, or none.
    fn renew(&mut self, v: Value) {
        let s = Sym::Val(v.0);
        let range = self.ranges.get(&s).copied();
        let holders: Vec<Key> = self.held.iter().filter(|(_, x)| **x == s).map(|(k, _)| *k).collect();
        self.held.remove(&Key::Val(v.0));
        self.forget(s);
        for k in holders {
            self.held.remove(&k);
            // (a value's own name says nothing while it has another)
            if let (Key::Val(x), Some(r)) = (k, range) {
                self.ranges.insert(Sym::Val(x), r);
            }
        }
    }

    /// Nothing is known of `s` any more, nor of what followed from it.
    fn forget(&mut self, s: Sym) {
        self.ranges.remove(&s);
        self.conds.remove(&s);
        let of = |f: &Option<Facts>| f.as_ref().is_some_and(|f| f.contains_key(&s));
        self.conds.retain(|_, c| !of(&c.yes) && !of(&c.no));
    }

    /// The state where `facts` hold too; None: they never do.
    fn with(mut self, facts: &Option<Facts>) -> Option<State> {
        for (s, r) in facts.as_ref()? {
            let r = self.ranges.get(s).map_or(*r, |x| x.meet(r));
            if r.is_empty() {
                return None;
            }
            self.ranges.insert(*s, r);
        }
        Some(self)
    }
}

/// The intervals of a function's integers, by a forward analysis to a fixed
/// point.
struct Ranges<'a> {
    f: &'a Func,
    no_panic: bool,
    /// the instruction that computes each value
    defs: Vec<Option<&'a Inst>>,
    /// what the types say, at its place: (block, index)
    known: HashMap<(usize, usize), Vec<&'a TypeNote>>,
    order: Vec<usize>,
    /// the edges into each block: (from, whether it is the second one)
    preds: Vec<Vec<(usize, bool)>>,
    /// the edges to a block that no execution reaches
    never: HashSet<usize>,
    /// the blocks a loop comes back to, each with its loop
    heads: HashMap<usize, Loop>,
}

/// A loop's blocks, and what they compute: a variable that is not there
/// holds the same thing all along the loop.
#[derive(Default)]
struct Loop {
    blocks: HashSet<usize>,
    vars: HashSet<u32>,
    vals: HashSet<u32>,
}

impl Loop {
    /// The loop of a head, given the blocks that come back to it: those
    /// that lead there without the head.
    fn of(f: &Func, head: usize, back: Vec<usize>, preds: &[Vec<(usize, bool)>]) -> Loop {
        let mut l = Loop { blocks: HashSet::from([head]), ..Default::default() };
        let mut pending = back;
        while let Some(b) = pending.pop() {
            if l.blocks.insert(b) {
                pending.extend(preds[b].iter().map(|(p, _)| *p));
            }
        }
        for b in &l.blocks {
            let block = &f.blocks[*b];
            l.vals.extend(block.params.iter().map(|v| v.0));
            for i in &block.insts {
                l.vals.extend(i.results.iter().map(|v| v.0));
                if let Inst::DefVar(x, _) = &i.inst {
                    l.vars.insert(x.0);
                }
            }
        }
        l
    }

    /// Whether the loop leaves what `k` holds as it is.
    fn keeps(&self, k: &Key) -> bool {
        match k {
            Key::Var(x) => !self.vars.contains(x),
            Key::Val(v) => !self.vals.contains(v),
        }
    }

    /// Whether `s` names one integer all along the loop.
    fn fixed(&self, s: &Sym) -> bool {
        match s {
            Sym::Val(v) => !self.vals.contains(v),
            Sym::Met(b, _) => !self.blocks.contains(&(*b as usize)),
        }
    }
}

impl<'a> Ranges<'a> {
    fn new(f: &'a Func, no_panic: bool) -> Ranges<'a> {
        let mut defs = vec![None; f.value_types.len()];
        let mut preds = vec![Vec::new(); f.blocks.len()];
        for (b, block) in f.blocks.iter().enumerate() {
            for i in &block.insts {
                for r in &i.results {
                    defs[r.0 as usize] = Some(&i.inst);
                }
            }
            match &block.term {
                Some(Term::Jump(t, _)) => preds[t.0 as usize].push((b, false)),
                Some(Term::Brif(_, t, _, e, _)) => {
                    preds[t.0 as usize].push((b, false));
                    preds[e.0 as usize].push((b, true));
                }
                _ => {}
            }
        }
        // the blocks in reverse postorder
        let next = |b: usize| -> Vec<usize> {
            match &f.blocks[b].term {
                Some(Term::Jump(t, _)) => vec![t.0 as usize],
                Some(Term::Brif(_, t, _, e, _)) => vec![t.0 as usize, e.0 as usize],
                _ => vec![],
            }
        };
        let (mut seen, mut order, mut stack) = (vec![false; f.blocks.len()], Vec::new(), vec![(0usize, 0usize)]);
        seen[0] = true;
        while let Some((b, k)) = stack.pop() {
            match next(b).get(k) {
                Some(&t) => {
                    stack.push((b, k + 1));
                    if !std::mem::replace(&mut seen[t], true) {
                        stack.push((t, 0));
                    }
                }
                None => order.push(b),
            }
        }
        order.reverse();
        let place: HashMap<usize, usize> = order.iter().enumerate().map(|(i, b)| (*b, i)).collect();
        let mut heads = HashMap::new();
        for &b in &order {
            let back: Vec<usize> = preds[b].iter().map(|(p, _)| *p).filter(|p| place.get(p).is_some_and(|p| *p >= place[&b])).collect();
            if !back.is_empty() {
                heads.insert(b, Loop::of(f, b, back, &preds));
            }
        }
        let mut known: HashMap<(usize, usize), Vec<&TypeNote>> = HashMap::new();
        for k in &f.notes.known {
            known.entry((k.block as usize, k.index as usize)).or_default().push(k);
        }
        Ranges { f, no_panic, defs, known, order, preds, never: f.notes.never.iter().map(|b| b.0 as usize).collect(), heads }
    }

    fn width(&self, v: Value) -> Option<u32> {
        match self.f.ty(v) {
            Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 => Some(self.f.ty(v).bits()),
            _ => None,
        }
    }

    fn solve(self) -> Reached {
        let n = self.f.blocks.len();
        let mut ins: Vec<Option<State>> = vec![None; n];
        // up to a fixed point, the bounds that a loop keeps moving taken to
        // the width's: from its own third pass on, once every way into it
        // is there (the end of a loop before it, or within it, comes late)
        let mut round = 0;
        let mut passes = vec![(0, 0); n];
        let mut edges: HashMap<(usize, bool), State> = HashMap::new();
        while self.sweep(&mut ins, &mut edges, Some(&mut passes)) {
            round += 1;
            if round > 100 {
                // (none known) every block may be reached
                return Reached { blocks: vec![true; n], one_way: BTreeMap::new(), passed: HashSet::new() };
            }
        }
        // then down, for the bounds that a comparison in the loop gives
        // back: a state that a sweep leaves as it is is a fixed point too
        let kept = (ins.clone(), edges.clone());
        let mut settled = false;
        for _ in 0..8 {
            if !self.sweep(&mut ins, &mut edges, None) {
                settled = true;
                break;
            }
        }
        if !settled {
            (ins, edges) = kept;
        }
        let mut out = Reached { blocks: ins.iter().map(Option::is_some).collect(), one_way: BTreeMap::new(), passed: HashSet::new() };
        for (b, block) in self.f.blocks.iter().enumerate() {
            let Some(st) = &ins[b] else { continue };
            if let Some(Term::Brif(..)) = &block.term {
                let (yes, no) = (edges.contains_key(&(b, false)), edges.contains_key(&(b, true)));
                if yes != no {
                    out.one_way.insert(b, yes);
                }
            }
            let mut st = st.clone();
            for (k, i) in block.insts.iter().enumerate() {
                self.typed(&mut st, (b, k));
                if let Inst::Call(Callee::Direct(name), args) = &i.inst {
                    if name == "pat_range_check_step" && !self.range(&st, args[0]).holds(0) {
                        out.passed.insert((b, k));
                    }
                }
                self.step(&mut st, i);
            }
        }
        out
    }

    /// One pass over the blocks: whether a state changed. `passes`: for
    /// each block, the edges into it that are reached, and how many passes
    /// have found them, for the loops' moving bounds to go to the width's.
    fn sweep(&self, ins: &mut [Option<State>], edges: &mut HashMap<(usize, bool), State>, mut passes: Option<&mut Vec<(usize, usize)>>) -> bool {
        let mut changed = false;
        for &b in &self.order {
            let mut st = if b == 0 && self.preds[0].is_empty() { Some(State::default()) } else { self.meet(b, edges) };
            if b == 0 && !self.preds[0].is_empty() {
                // a loop back to the entry: nothing is known there
                st = Some(State::default());
            }
            let pass = passes.as_deref_mut().filter(|_| st.is_some()).map_or(0, |p| {
                let ways = self.preds[b].iter().filter(|e| edges.contains_key(e)).count();
                p[b] = (ways, if p[b].0 == ways { p[b].1 + 1 } else { 1 });
                p[b].1
            });
            if let (3.., Some(new), Some(old), true) = (pass, &mut st, &ins[b], self.heads.contains_key(&b)) {
                // what the loop itself changes has this block's name; the
                // rest moves with the loops around it, which come to rest
                let mine = |s: &Sym| matches!(s, Sym::Met(x, _) if *x as usize == b);
                for (s, r) in new.ranges.iter_mut().filter(|(s, _)| pass >= 12 || mine(s)) {
                    match old.ranges.get(s) {
                        Some(o) => *r = r.widened(o),
                        None => *r = Range::full(r.w),
                    }
                }
                new.ranges.retain(|_, r| !r.is_full());
                // (what follows from a flag is not worth more rounds)
                if pass >= 5 {
                    new.conds.clear();
                }
            }
            if st != ins[b] {
                changed = true;
                ins[b] = st.clone();
            }
            edges.remove(&(b, false));
            edges.remove(&(b, true));
            let Some(mut st) = st else { continue };
            let block = &self.f.blocks[b];
            for (k, i) in block.insts.iter().enumerate() {
                self.typed(&mut st, (b, k));
                self.step(&mut st, i);
            }
            self.typed(&mut st, (b, block.insts.len()));
            match &block.term {
                Some(Term::Jump(..)) => {
                    edges.insert((b, false), st);
                }
                Some(Term::Brif(c, yes, _, no, _)) => {
                    let cond = self.cond(&st, *c);
                    if let Some(s) = st.clone().with(&cond.yes).filter(|_| !self.never.contains(&(yes.0 as usize))) {
                        edges.insert((b, false), s);
                    }
                    if let Some(s) = st.with(&cond.no).filter(|_| !self.never.contains(&(no.0 as usize))) {
                        edges.insert((b, true), s);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    /// The arguments an edge gives its block's parameters.
    fn args(&self, from: usize, second: bool) -> &[Value] {
        match &self.f.blocks[from].term {
            Some(Term::Jump(_, a)) => a,
            Some(Term::Brif(_, _, a, _, e)) => if second { e } else { a },
            _ => &[],
        }
    }

    /// What is known at a block's start: what every edge into it says.
    fn meet(&self, b: usize, edges: &HashMap<(usize, bool), State>) -> Option<State> {
        let params = &self.f.blocks[b].params;
        let mut from: Vec<State> = Vec::new();
        // the edges that enter the loop of this block
        let mut enter: Vec<bool> = Vec::new();
        let round = self.heads.get(&b);
        for &(p, second) in &self.preds[b] {
            let Some(st) = edges.get(&(p, second)) else { continue };
            let mut st = st.clone();
            // the parameters take the arguments, all at once
            let given: Vec<(Sym, Range, Option<Rc<Cond>>)> = self.args(p, second).iter().map(|a| (st.sym(*a), if self.width(*a).is_some() { self.range(&st, *a) } else { Range::full(64) }, self.width(*a).map(|_| Rc::new(self.cond(&st, *a))))).collect();
            let ours = |s: &Sym| params.iter().any(|y| Sym::Val(y.0) == *s);
            for x in params {
                st.renew(*x);
            }
            for (x, (s, r, c)) in params.iter().zip(given) {
                if self.width(*x).is_none() {
                    continue;
                }
                // (an argument that is itself one of the parameters has
                // just been given its next value)
                if ours(&s) {
                    st.ranges.insert(Sym::Val(x.0), r);
                    continue;
                }
                st.held.insert(Key::Val(x.0), s);
                if !r.is_full() {
                    st.ranges.insert(s, r);
                }
                let of_ours = |f: &Option<Facts>| f.as_ref().is_some_and(|f| f.keys().any(ours));
                if let Some(c) = c.filter(|c| !of_ours(&c.yes) && !of_ours(&c.no)) {
                    st.conds.insert(s, c);
                }
            }
            from.push(st);
            enter.push(round.is_some_and(|l| !l.blocks.contains(&p)));
        }
        if from.len() < 2 {
            return from.pop();
        }
        // a value that every edge has under one name keeps it; else it
        // gets this block's
        let mine = |s: &Sym| matches!(s, Sym::Met(x, _) if *x as usize == b);
        let first = &from[0];
        let mut out = State::default();
        let mut met: Vec<(Key, Vec<Sym>)> = Vec::new();
        // what the loop does not change is what it was where the loop was
        // entered (its own end may still say what an earlier entry had)
        let entered: Vec<&State> = from.iter().zip(&enter).filter(|(_, e)| **e).map(|(f, _)| f).collect();
        let mut settled: HashSet<Key> = HashSet::new();
        if let (Some(l), Some((one, more))) = (round, entered.split_first()) {
            for k in from.iter().flat_map(|f| f.held.keys()).filter(|k| l.keeps(k)) {
                let s = one.held.get(k);
                if more.iter().all(|f| f.held.get(k) == s) && s.is_none_or(|s| l.fixed(s)) {
                    settled.insert(*k);
                    if let Some(s) = s {
                        out.held.insert(*k, *s);
                    }
                }
            }
            for (s, r) in one.ranges.iter().filter(|(s, _)| l.fixed(s)) {
                if let Some(r) = more.iter().try_fold(*r, |r, f| f.ranges.get(s).map(|x| r.hull(x))) {
                    out.ranges.insert(*s, r);
                }
            }
        }
        for (k, s) in first.held.iter().filter(|(k, _)| !settled.contains(k)) {
            let all: Vec<Option<Sym>> = from.iter().map(|f| f.held.get(k).copied()).collect();
            if all.iter().all(|x| *x == Some(*s)) && !mine(s) {
                out.held.insert(*k, *s);
            } else if all.iter().all(Option::is_some) {
                out.held.insert(*k, Sym::Met(b as u32, *k));
                met.push((*k, all.into_iter().flatten().collect()));
            } else if let Key::Val(v) = k {
                // (a value that holds its own on another edge)
                out.held.insert(*k, Sym::Met(b as u32, *k));
                met.push((*k, all.into_iter().map(|x| x.unwrap_or(Sym::Val(*v))).collect()));
            }
        }
        for f in &from[1..] {
            for k in f.held.keys().filter(|k| !settled.contains(k)) {
                if let (Key::Val(v), false) = (k, first.held.contains_key(k)) {
                    if !out.held.contains_key(k) {
                        out.held.insert(*k, Sym::Met(b as u32, *k));
                        met.push((*k, from.iter().map(|f| f.held.get(k).copied().unwrap_or(Sym::Val(*v))).collect()));
                    }
                }
            }
        }
        for (s, r) in &first.ranges {
            if mine(s) || (!entered.is_empty() && round.is_some_and(|l| l.fixed(s))) {
                continue;
            }
            if let Some(r) = from[1..].iter().try_fold(*r, |r, f| f.ranges.get(s).map(|x| r.hull(x))) {
                if !r.is_full() {
                    out.ranges.insert(*s, r);
                }
            }
        }
        for (s, c) in &first.conds {
            let of_mine = |f: &Option<Facts>| f.as_ref().is_some_and(|f| f.keys().any(mine));
            if !mine(s) && !of_mine(&c.yes) && !of_mine(&c.no) && from[1..].iter().all(|f| f.conds.get(s) == Some(c)) {
                out.conds.insert(*s, c.clone());
            }
        }
        for (k, syms) in met {
            let s = Sym::Met(b as u32, k);
            let r = from.iter().zip(&syms).map(|(f, x)| f.ranges.get(x).copied()).reduce(|a, b| Some(a?.hull(&b?))).flatten();
            if let Some(r) = r.filter(|r| !r.is_full()) {
                out.ranges.insert(s, r);
            }
            // a flag: on each edge that may give it, what the edge knows
            // and what follows from the flag there
            let flag = match k {
                Key::Val(v) => self.f.value_types[v as usize] == Ty::I8,
                Key::Var(v) => self.f.var_types[v as usize] == Ty::I8,
            };
            if !flag {
                continue;
            }
            let any = Some(Facts::new());
            let side = |yes: bool| -> Option<Facts> {
                let mut all: Option<Facts> = None;
                for (f, x) in from.iter().zip(&syms) {
                    let c = f.conds.get(x);
                    let r = f.ranges.get(x);
                    if r.is_some_and(|r| if yes { r.one() == Some(0) } else { !r.holds(0) }) {
                        continue;
                    }
                    let facts = match c {
                        Some(c) => if yes { &c.yes } else { &c.no },
                        None => &any,
                    }
                    .clone();
                    let Some(there) = f.clone().with(&facts) else { continue };
                    all = Some(match all {
                        None => there.ranges.into_iter().filter(|(s, _)| !mine(s)).collect(),
                        Some(a) => a.into_iter().filter_map(|(s, r)| there.ranges.get(&s).map(|x| (s, r.hull(x)))).collect(),
                    });
                }
                // what the block knows anyway adds nothing
                all.map(|a| a.into_iter().filter(|(s, r)| out.ranges.get(s) != Some(r)).collect())
            };
            let c = Cond { yes: side(true), no: side(false) };
            out.conds.insert(s, Rc::new(c));
        }
        Some(out)
    }

    /// The integers a value may be.
    fn range(&self, st: &State, v: Value) -> Range {
        let w = self.width(v).unwrap_or(64);
        let r = st.ranges.get(&st.sym(v)).copied().filter(|r| r.w == w).unwrap_or(Range::full(w));
        match self.defs[v.0 as usize] {
            Some(Inst::Iconst(x)) => Range::exact(w, *x),
            _ => r,
        }
    }

    /// What follows from a flag.
    fn cond(&self, st: &State, c: Value) -> Cond {
        let r = self.range(st, c);
        let base = match st.conds.get(&st.sym(c)) {
            Some(c) => (**c).clone(),
            None => Cond { yes: Some(Facts::new()), no: Some(Facts::new()) },
        };
        Cond { yes: base.yes.filter(|_| r.one() != Some(0)), no: base.no.filter(|_| r.holds(0)) }
    }

    /// What the types say at a place.
    fn typed(&self, st: &mut State, at: (usize, usize)) {
        for k in self.known.get(&at).into_iter().flatten() {
            let Some(w) = self.width(k.value) else { continue };
            let r = self.range(st, k.value).meet(&if k.lo < 0 { Range::signed(w, k.lo, k.hi) } else { Range::unsigned(w, k.lo, k.hi) });
            if !r.is_full() && !r.is_empty() {
                st.ranges.insert(st.sym(k.value), r);
            }
        }
    }

    fn step(&self, st: &mut State, i: &InstData) {
        match &i.inst {
            Inst::DefVar(x, v) => {
                if self.width(*v).is_some() {
                    let s = st.sym(*v);
                    let r = self.range(st, *v);
                    if !r.is_full() {
                        st.ranges.insert(s, r);
                    }
                    st.held.insert(Key::Var(x.0), s);
                } else {
                    st.held.remove(&Key::Var(x.0));
                }
                return;
            }
            Inst::UseVar(x) => {
                let v = i.results[0];
                st.renew(v);
                if self.width(v).is_none() {
                    return;
                }
                match st.held.get(&Key::Var(x.0)).copied() {
                    Some(s) => {
                        st.held.insert(Key::Val(v.0), s);
                    }
                    // the first name for what the variable holds
                    None => {
                        st.held.insert(Key::Var(x.0), Sym::Val(v.0));
                    }
                }
                let r = self.range(st, v);
                if !r.is_full() {
                    st.ranges.insert(st.sym(v), r);
                }
                return;
            }
            _ => {}
        }
        if i.results.is_empty() {
            return;
        }
        // (the operands are read before the result takes its name)
        let same = self.same(st, &i.inst);
        let range = self.width(i.results[0]).map(|w| self.result(st, w, &i.inst));
        let cond = self.width(i.results[0]).and_then(|_| self.condition(st, &i.inst));
        let over = match &i.inst {
            Inst::Overflow(op, a, b) => Some(self.overflow(st, *op, *a, *b)),
            _ => None,
        };
        for v in &i.results {
            st.renew(*v);
        }
        let v = i.results[0];
        if let Some((r, fits, can)) = over {
            // the result and whether it left the width
            let (x, flag) = (Sym::Val(v.0), Sym::Val(i.results[1].0));
            if !can {
                st.ranges.insert(x, r);
                st.ranges.insert(flag, Range::exact(8, 0));
            } else {
                st.ranges.insert(flag, Range::unsigned(8, 0, 1));
                st.conds.insert(flag, Rc::new(Cond { yes: Some(Facts::new()), no: fits.map(|r| Facts::from([(x, r)])) }));
            }
            return;
        }
        // (a name that is one of the results' is no longer the operand's)
        if let Some(s) = same.filter(|s| !i.results.iter().any(|v| Sym::Val(v.0) == *s)) {
            st.held.insert(Key::Val(v.0), s);
        }
        let s = st.sym(v);
        if let Some(r) = range.filter(|r| !r.is_full() && !r.is_empty()) {
            let r = st.ranges.get(&s).map_or(r, |x| x.meet(&r));
            st.ranges.insert(s, r);
        }
        if let Some(c) = cond {
            let own = |f: &Option<Facts>| f.as_ref().is_some_and(|f| f.contains_key(&Sym::Val(v.0)));
            if !own(&c.yes) && !own(&c.no) {
                st.conds.insert(s, Rc::new(c));
            }
        }
    }

    /// The value whose integer the instruction gives as it is.
    fn same(&self, st: &State, i: &Inst) -> Option<Sym> {
        match i {
            // the low bits extended, where they hold it all
            Inst::Conv(c @ (Conv::Uextend | Conv::Sextend), n) => {
                let Some(Inst::Conv(Conv::Ireduce, x)) = self.defs[n.0 as usize] else { return None };
                let (w, r) = (self.width(*n)?, self.range(st, *x));
                let fits = if *c == Conv::Uextend { r.s.0 >= 0 && r.u.1 < 1 << w } else { r.s.0 >= -(1 << (w - 1)) && r.s.1 < 1 << (w - 1) };
                (self.width(*x)? == 64 && fits).then(|| st.sym(*x))
            }
            Inst::Select(c, a, b) => {
                let r = self.range(st, *c);
                if r.one() == Some(0) {
                    Some(st.sym(*b))
                } else if !r.holds(0) {
                    Some(st.sym(*a))
                } else {
                    None
                }
            }
            Inst::Int(IntOp::Add | IntOp::Sub | IntOp::Or | IntOp::Xor, a, b) if self.range(st, *b).one() == Some(0) => Some(st.sym(*a)),
            _ => None,
        }
    }

    fn overflow(&self, st: &State, op: Ovf, a: Value, b: Value) -> (Range, Option<Range>, bool) {
        let (x, y) = (self.range(st, a), self.range(st, b));
        let signed = matches!(op, Ovf::SAdd | Ovf::SSub | Ovf::SMul);
        let (p, q) = if signed { (x.s, y.s) } else { (x.u, y.u) };
        let exact = match op {
            Ovf::SAdd | Ovf::UAdd => (p.0 + q.0, p.1 + q.1),
            Ovf::SSub | Ovf::USub => (p.0 - q.1, p.1 - q.0),
            Ovf::SMul | Ovf::UMul => product(p, q),
        };
        let full = Range::full(x.w);
        let whole = if signed { full.s } else { full.u };
        let (lo, hi) = (exact.0.max(whole.0), exact.1.min(whole.1));
        let make = |lo, hi| if signed { Range::signed(x.w, lo, hi) } else { Range::unsigned(x.w, lo, hi) };
        if (lo, hi) == exact {
            return (make(lo, hi), None, false);
        }
        (full, (lo <= hi).then(|| make(lo, hi)), true)
    }

    /// `a % b` rounded down (`Codegen::floored`'s form): the operands.
    fn floored(&self, i: &Inst) -> Option<(Value, Value, bool)> {
        let def = |v: &Value| self.defs[v.0 as usize];
        let zero = |v: &Value| matches!(def(v), Some(Inst::Iconst(0)));
        let (first, sel, rest) = match i {
            Inst::Int(IntOp::Add, r, s) => (r, s, true),
            Inst::Int(IntOp::Sub, q, s) => (q, s, false),
            _ => return None,
        };
        let Some(Inst::Select(adj, x, z)) = def(sel) else { return None };
        let Some(Inst::Int(IntOp::And, nz, signs)) = def(adj) else { return None };
        let (Some(Inst::Icmp(IntCC::Ne, r, z1)), Some(Inst::Icmp(IntCC::Slt, xor, z2))) = (def(nz), def(signs)) else { return None };
        let (Some(Inst::Int(IntOp::Xor, r2, b)), Some(Inst::Int(IntOp::SRem, a, b2))) = (def(xor), def(r)) else { return None };
        if !(zero(z) && zero(z1) && zero(z2) && r == r2 && b == b2) {
            return None;
        }
        let ok = if rest {
            first == r && x == b
        } else {
            matches!(def(first), Some(Inst::Int(IntOp::SDiv, a2, b3)) if a2 == a && b3 == b) && matches!(def(x), Some(Inst::Iconst(1)))
        };
        ok.then_some((*a, *b, rest))
    }

    fn result(&self, st: &State, w: u32, i: &Inst) -> Range {
        let full = Range::full(w);
        let of = |v: &Value| self.range(st, *v);
        if let Some((a, b, rest)) = self.floored(i) {
            let (a, b) = (of(&a).s, of(&b).s);
            if b.0 >= 1 {
                return if rest {
                    let hi = if a.0 >= 0 { a.1.min(b.1 - 1) } else { b.1 - 1 };
                    Range::signed(w, 0, hi)
                } else {
                    let q = [a.0.div_euclid(b.0), a.0.div_euclid(b.1), a.1.div_euclid(b.0), a.1.div_euclid(b.1)];
                    Range::signed(w, *q.iter().min().unwrap(), *q.iter().max().unwrap())
                };
            }
        }
        match i {
            Inst::Iconst(x) => Range::exact(w, *x),
            Inst::Int(op, a, b) => {
                let (x, y) = (of(a), of(b));
                let both = |s: (i128, i128), u: (i128, i128)| Range::signed(w, s.0, s.1).meet(&Range::unsigned(w, u.0, u.1));
                match op {
                    IntOp::Add => both((x.s.0 + y.s.0, x.s.1 + y.s.1), (x.u.0 + y.u.0, x.u.1 + y.u.1)),
                    IntOp::Sub => both((x.s.0 - y.s.1, x.s.1 - y.s.0), (x.u.0 - y.u.1, x.u.1 - y.u.0)),
                    IntOp::Mul => both(product(x.s, y.s), product(x.u, y.u)),
                    IntOp::And | IntOp::Or | IntOp::Xor if x.one().is_some() && y.one().is_some() => {
                        let (a, b) = (x.s.0, y.s.0);
                        let v = if *op == IntOp::And { a & b } else if *op == IntOp::Or { a | b } else { a ^ b };
                        Range::signed(w, v, v)
                    }
                    IntOp::And => Range::unsigned(w, 0, x.u.1.min(y.u.1)),
                    IntOp::Or => Range::unsigned(w, x.u.0.max(y.u.0), ones(x.u.1 | y.u.1)),
                    IntOp::Xor => Range::unsigned(w, 0, ones(x.u.1 | y.u.1)),
                    IntOp::UShr if y.u.1 < w as i128 => Range::unsigned(w, x.u.0 >> y.u.1, x.u.1 >> y.u.0),
                    IntOp::UShr => Range::unsigned(w, 0, x.u.1),
                    IntOp::SShr if y.u.1 < w as i128 => {
                        let c = [x.s.0 >> y.u.0, x.s.0 >> y.u.1, x.s.1 >> y.u.0, x.s.1 >> y.u.1];
                        Range::signed(w, *c.iter().min().unwrap(), *c.iter().max().unwrap())
                    }
                    IntOp::SShr => Range::signed(w, x.s.0.min(0), x.s.1.max(-1).max(0)),
                    IntOp::Shl if y.u.1 < w as i128 => Range::unsigned(w, x.u.0 << y.u.0, x.u.1 << y.u.1),
                    IntOp::UDiv if y.u.0 >= 1 => Range::unsigned(w, x.u.0 / y.u.1, x.u.1 / y.u.0),
                    IntOp::URem if y.u.0 >= 1 => Range::unsigned(w, 0, x.u.1.min(y.u.1 - 1)),
                    IntOp::SDiv if y.s.0 >= 1 || y.s.1 <= -1 => {
                        let c = [x.s.0 / y.s.0, x.s.0 / y.s.1, x.s.1 / y.s.0, x.s.1 / y.s.1];
                        Range::signed(w, *c.iter().min().unwrap(), *c.iter().max().unwrap())
                    }
                    IntOp::SRem if y.s.0 >= 1 || y.s.1 <= -1 => {
                        let m = y.s.0.abs().max(y.s.1.abs()) - 1;
                        Range::signed(w, x.s.0.max(-m).min(0), x.s.1.min(m).max(0))
                    }
                    IntOp::SMin => Range::signed(w, x.s.0.min(y.s.0), x.s.1.min(y.s.1)),
                    IntOp::SMax => Range::signed(w, x.s.0.max(y.s.0), x.s.1.max(y.s.1)),
                    IntOp::UMin => Range::unsigned(w, x.u.0.min(y.u.0), x.u.1.min(y.u.1)),
                    IntOp::UMax => Range::unsigned(w, x.u.0.max(y.u.0), x.u.1.max(y.u.1)),
                    _ => full,
                }
            }
            Inst::Un(op, a) => match (op, self.width(*a)) {
                (UnOp::Neg, Some(_)) => Range::signed(w, -of(a).s.1, -of(a).s.0),
                (UnOp::Not, Some(_)) => Range::signed(w, -1 - of(a).s.1, -1 - of(a).s.0),
                (UnOp::Popcnt | UnOp::Ctz | UnOp::Clz, Some(n)) => Range::unsigned(w, 0, n as i128),
                _ => full,
            },
            Inst::Icmp(cc, a, b) if self.width(*a).is_some() => {
                let always = |cc| {
                    let same = st.sym(*a) == st.sym(*b);
                    let holds = matches!(cc, IntCC::Eq | IntCC::Sle | IntCC::Sge | IntCC::Ule | IntCC::Uge);
                    if same { !holds } else { restrict(cc, &of(a), &of(b)).is_none() }
                };
                match (always(*cc), always(opposite(*cc))) {
                    (true, _) => Range::exact(w, 0),
                    (_, true) => Range::exact(w, 1),
                    _ => Range::unsigned(w, 0, 1),
                }
            }
            Inst::Icmp(..) | Inst::Fcmp(..) | Inst::VecAllEq(..) => Range::unsigned(w, 0, 1),
            Inst::Select(c, a, b) => {
                let c = self.cond(st, *c);
                let side = |facts: &Option<Facts>, v: &Value| facts.as_ref().map(|f| f.get(&st.sym(*v)).map_or(of(v), |r| of(v).meet(r))).filter(|r| !r.is_empty());
                match (side(&c.yes, a), side(&c.no, b)) {
                    (Some(x), Some(y)) => x.hull(&y),
                    (Some(x), None) | (None, Some(x)) => x,
                    _ => full,
                }
            }
            Inst::Conv(Conv::Uextend, a) => Range::unsigned(w, of(a).u.0, of(a).u.1),
            Inst::Conv(Conv::Sextend, a) => Range::signed(w, of(a).s.0, of(a).s.1),
            Inst::Conv(Conv::Ireduce, a) => {
                let r = of(a);
                Range::unsigned(w, r.u.0, r.u.1).meet(&Range::signed(w, r.s.0, r.s.1))
            }
            // the debugging check of a null pointer is outside the promise:
            // the code of a `@no_panic` function has none
            Inst::Load { addr, .. } if self.no_panic && matches!(self.defs[addr.0 as usize], Some(Inst::DataAddr(n)) if n == PTR_DEBUG) => Range::exact(w, 0),
            _ => full,
        }
    }

    /// What follows from the flag an instruction computes.
    fn condition(&self, st: &State, i: &Inst) -> Option<Cond> {
        let both = |a: Option<Facts>, b: Option<Facts>| -> Option<Facts> {
            let (mut a, b) = (a?, b?);
            for (s, r) in b {
                let m = a.get(&s).map_or(r, |x| x.meet(&r));
                if m.is_empty() {
                    return None;
                }
                a.insert(s, m);
            }
            Some(a)
        };
        let any = Some(Facts::new());
        match i {
            Inst::Icmp(cc, a, b) if self.width(*a).is_some() => {
                // a flag compared with zero
                if self.width(*a) == Some(8) && matches!(cc, IntCC::Eq | IntCC::Ne) && self.range(st, *b).one() == Some(0) {
                    let c = self.cond(st, *a);
                    return Some(if *cc == IntCC::Ne { c } else { Cond { yes: c.no, no: c.yes } });
                }
                let (sa, sb, ra, rb) = (st.sym(*a), st.sym(*b), self.range(st, *a), self.range(st, *b));
                if sa == sb {
                    return None;
                }
                let facts = |cc| restrict(cc, &ra, &rb).map(|(x, y)| Facts::from([(sa, x), (sb, y)]));
                Some(Cond { yes: facts(*cc), no: facts(opposite(*cc)) })
            }
            Inst::Int(IntOp::And, a, b) if self.width(*a) == Some(8) => Some(Cond { yes: both(self.cond(st, *a).yes, self.cond(st, *b).yes), no: any }),
            Inst::Int(IntOp::Or, a, b) if self.width(*a) == Some(8) => Some(Cond { yes: any, no: both(self.cond(st, *a).no, self.cond(st, *b).no) }),
            Inst::Int(IntOp::Xor, a, b) if self.width(*a) == Some(8) && self.range(st, *b).one() == Some(1) && self.range(st, *a).u.1 <= 1 => {
                let c = self.cond(st, *a);
                Some(Cond { yes: c.no, no: c.yes })
            }
            Inst::Select(c, a, b) if self.width(*a) == Some(8) => {
                let r = self.range(st, *c);
                let c = self.cond(st, *c);
                if !r.holds(0) {
                    return Some(self.cond(st, *a));
                }
                if r.one() == Some(0) {
                    return Some(self.cond(st, *b));
                }
                // `a and b`, `a or b`
                if self.range(st, *b).one() == Some(0) {
                    return Some(Cond { yes: both(c.yes, self.cond(st, *a).yes), no: any });
                }
                if !self.range(st, *a).holds(0) {
                    return Some(Cond { yes: any, no: both(c.no, self.cond(st, *b).no) });
                }
                None
            }
            _ => None,
        }
    }
}

/// The product of two intervals.
fn product(a: (i128, i128), b: (i128, i128)) -> (i128, i128) {
    let c = [a.0.saturating_mul(b.0), a.0.saturating_mul(b.1), a.1.saturating_mul(b.0), a.1.saturating_mul(b.1)];
    (*c.iter().min().unwrap(), *c.iter().max().unwrap())
}

/// The largest integer of as many bits.
fn ones(x: i128) -> i128 {
    if x <= 0 { 0 } else { (1 << (128 - x.leading_zeros())) - 1 }
}

fn opposite(cc: IntCC) -> IntCC {
    match cc {
        IntCC::Eq => IntCC::Ne,
        IntCC::Ne => IntCC::Eq,
        IntCC::Slt => IntCC::Sge,
        IntCC::Sge => IntCC::Slt,
        IntCC::Sle => IntCC::Sgt,
        IntCC::Sgt => IntCC::Sle,
        IntCC::Ult => IntCC::Uge,
        IntCC::Uge => IntCC::Ult,
        IntCC::Ule => IntCC::Ugt,
        IntCC::Ugt => IntCC::Ule,
    }
}

/// The two ranges where the comparison holds; None: it never does.
fn restrict(cc: IntCC, a: &Range, b: &Range) -> Option<(Range, Range)> {
    let (mut x, mut y) = (*a, *b);
    match cc {
        IntCC::Eq => {
            x = a.meet(b);
            y = x;
        }
        // (a bound that is the other's one value moves in)
        IntCC::Ne => {
            let out = |x: &mut Range, c: &Range| {
                if c.s.0 == c.s.1 {
                    x.s = (x.s.0 + (x.s.0 == c.s.0) as i128, x.s.1 - (x.s.1 == c.s.0) as i128);
                }
                if c.u.0 == c.u.1 {
                    x.u = (x.u.0 + (x.u.0 == c.u.0) as i128, x.u.1 - (x.u.1 == c.u.0) as i128);
                }
            };
            out(&mut x, b);
            out(&mut y, a);
        }
        IntCC::Slt => (x.s.1, y.s.0) = (a.s.1.min(b.s.1 - 1), b.s.0.max(a.s.0 + 1)),
        IntCC::Sle => (x.s.1, y.s.0) = (a.s.1.min(b.s.1), b.s.0.max(a.s.0)),
        IntCC::Sgt => (x.s.0, y.s.1) = (a.s.0.max(b.s.0 + 1), b.s.1.min(a.s.1 - 1)),
        IntCC::Sge => (x.s.0, y.s.1) = (a.s.0.max(b.s.0), b.s.1.min(a.s.1)),
        IntCC::Ult => (x.u.1, y.u.0) = (a.u.1.min(b.u.1 - 1), b.u.0.max(a.u.0 + 1)),
        IntCC::Ule => (x.u.1, y.u.0) = (a.u.1.min(b.u.1), b.u.0.max(a.u.0)),
        IntCC::Ugt => (x.u.0, y.u.1) = (a.u.0.max(b.u.0 + 1), b.u.1.min(a.u.1 - 1)),
        IntCC::Uge => (x.u.0, y.u.1) = (a.u.0.max(b.u.0), b.u.1.min(a.u.1)),
    }
    if x.is_empty() || y.is_empty() {
        return None;
    }
    let (x, y) = (x.tight(), y.tight());
    (!x.is_empty() && !y.is_empty()).then_some((x, y))
}
