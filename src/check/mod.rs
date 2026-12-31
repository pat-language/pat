//! Type checker — infers and checks types over the HIR.
//!
//! Hindley-Milner with let-generalization: unification uses type variables
//! (`Type::Var`) with a substitution map; immutable bindings generalize
//! their free variables (quantified in a `Scheme`, instantiated with fresh
//! variables at each lookup), so `f = identity` is polymorphic. Mutable
//! (`var`) bindings, parameters, loop variables and pattern bindings stay
//! monomorphic (value restriction). Generic functions and methods are
//! instantiated with fresh variables at call sites, and their trait bounds
//! (`def show[T: Display](x: T)`) are checked against the inferred type
//! arguments; operators and methods on type-param operands resolve through
//! the bounds. Function parameters must be annotated (per spec); return
//! types and locals are inferred.
//!
//! Known limitations:
//! - mixed int/float arithmetic coerces to float (the spec's expected-type
//!   propagation for literals is approximated)
//! - bounds are checked on direct calls by name; a generic function used
//!   indirectly through a generalized binding skips bound checking
//! - no polymorphic recursion (the recursive occurrence of a generic
//!   function is monomorphic)
//! - `match` exhaustiveness is not checked

pub(crate) mod borrow;
pub mod decorators;
mod expr;
pub(crate) mod flow;
pub(crate) mod handles;
mod layout;
pub(crate) use layout::is_c_layout;
pub(crate) mod sigs;
#[cfg(test)]
mod tests;

use crate::ast::*;
use crate::hir::*;
use crate::lexer::Span;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    Int,
    Float,
    /// A fixed-width numeric (`int8` .. `uint64`, `float16`, `bfloat16`,
    /// `float32`); `int` and `float` are `int64` and `float64`.
    Num(crate::num::Num),
    /// a value parameter's value in a type (`Matrix[2, 3]`)
    Const(i128),
    /// `simd[T, N]`: N lanes of T (N a constant type, or a variable the
    /// expected type pins)
    Simd(Box<Type>, Box<Type>),
    /// `ndarray[T, N]`: an N-dimensional array of the number type T (N,
    /// the rank, a constant type or a variable)
    Array(Box<Type>, Box<Type>),
    Bool,
    Str,
    Char,
    None,
    List(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    Set(Box<Type>),
    Tuple(Vec<Type>),
    Class(String, Vec<Type>),
    Enum(String, Vec<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    Function(Vec<Type>, Box<Type>),
    Variadic(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Future(Box<Type>),
    Ptr(Box<Type>),
    Ref(Box<Type>),
    MutRef(Box<Type>),
    Own(Box<Type>),
    TypeParam(String),
    Error(String),
    /// The type of type descriptors (`type(x)`).
    Type,
    Any,
    Var(u32),
    Never,
}

/// Why `ptr[elem]` has no volatile access (`p.read_volatile(i)`,
/// `p.write_volatile(i, v)`), or None when it has: an element that one
/// access of the machine carries at the element's own width. The types that
/// are not known yet (a type parameter's) are the caller's to tell apart.
pub(crate) fn volatile_refusal(method: &str, elem: &Type) -> Option<String> {
    use crate::num::Num;
    match elem {
        Type::Int | Type::Float | Type::Ptr(_) => return None,
        Type::Num(k) if !matches!(k, Num::F16 | Num::BF16) => return None,
        Type::Var(_) | Type::Any => return Some(format!("`{}`: the element type of this pointer is not known: annotate it (`var p: ptr[uint32] = ...`)", method)),
        _ => {}
    }
    let help = match elem {
        Type::Bool | Type::Char => format!("\n  help: a `{0}` takes 8 bytes behind a `ptr[{0}]`: read and write the integer of the register's width (`ptr[uint8]`, `ptr[uint32]`)", fmt_type(elem)),
        _ => String::new(),
    };
    Some(format!(
        "`{}` is one access of 1, 2, 4 or 8 bytes, which a `ptr[{}]` does not have: T is int, float, float32, an integer of a fixed width or a ptr{}",
        method,
        fmt_type(elem),
        help
    ))
}

#[derive(Debug)]
pub struct TypeError {
    pub message: String,
    pub span: Span,
}

pub fn fmt_type(t: &Type) -> String {
    match t {
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Num(k) => k.name().into(),
        Type::Const(v) => v.to_string(),
        Type::Simd(t, n) => format!("simd[{}, {}]", fmt_type(t), fmt_type(n)),
        Type::Array(t, n) => format!("ndarray[{}, {}]", fmt_type(t), fmt_type(n)),
        Type::Bool => "bool".into(),
        Type::Str => "str".into(),
        Type::Char => "char".into(),
        Type::None => "none".into(),
        Type::List(t) => format!("list[{}]", fmt_type(t)),
        Type::Dict(k, v) => format!("dict[{}, {}]", fmt_type(k), fmt_type(v)),
        Type::Set(t) => format!("set[{}]", fmt_type(t)),
        Type::Tuple(ts) => format!("({})", ts.iter().map(fmt_type).collect::<Vec<_>>().join(", ")),
        Type::Class(n, args) => {
            // CoopMat[M, N, T, R] prints its role as A, B or C
            if n == "CoopMat" && args.len() == 4 {
                let role = match args[3] {
                    Type::Const(0) => "A",
                    Type::Const(1) => "B",
                    Type::Const(2) => "C",
                    _ => "?",
                };
                return format!("CoopMat[{}, {}, {}, {}]", fmt_type(&args[0]), fmt_type(&args[1]), fmt_type(&args[2]), role);
            }
            if args.is_empty() {
                n.clone()
            } else {
                format!("{}[{}]", n, args.iter().map(fmt_type).collect::<Vec<_>>().join(", "))
            }
        }
        Type::Enum(n, args) => {
            if args.is_empty() {
                n.clone()
            } else {
                format!("{}[{}]", n, args.iter().map(fmt_type).collect::<Vec<_>>().join(", "))
            }
        }
        Type::Option(t) => format!("Option[{}]", fmt_type(t)),
        Type::Result(a, b) => format!("Result[{}, {}]", fmt_type(a), fmt_type(b)),
        Type::Function(params, ret) => format!(
            "fn({}) -> {}",
            params.iter().map(fmt_type).collect::<Vec<_>>().join(", "),
            fmt_type(ret)
        ),
        Type::Variadic(t, ret) => format!("fn({}...) -> {}", fmt_type(t), fmt_type(ret)),
        Type::Task(t) => format!("Task[{}]", fmt_type(t)),
        Type::Future(t) => format!("Future[{}]", fmt_type(t)),
        Type::Ptr(t) => format!("ptr[{}]", fmt_type(t)),
        Type::Ref(t) => format!("ref {}", fmt_type(t)),
        Type::MutRef(t) => format!("var {}", fmt_type(t)),
        Type::Own(t) => format!("own {}", fmt_type(t)),
        Type::TypeParam(n) => n.clone(),
        Type::Error(n) => n.clone(),
        Type::Type => "type".into(),
        Type::Any => "_".into(),
        Type::Var(id) => format!("?{}", id),
        Type::Never => "Never".into(),
    }
}

/// A type scheme: a type with a set of quantified type variables
/// (let-generalization). Lookups instantiate the quantified variables
/// with fresh ones, so a generalized binding can be used at many types.
#[derive(Debug, Clone)]
pub struct Scheme {
    pub vars: Vec<u32>,
    pub ty: Type,
}

/// Trait bounds of a type parameter: trait name + its type arguments.
pub type Bounds = Vec<(String, Vec<Type>)>;

/// How a parameter takes its argument (spec/ownership.md §4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamQual {
    /// `own T` — moves the argument.
    Own,
    /// `var T` — mutable reborrow; the argument must be a `var` binding.
    MutRef,
    /// `T` — shared reborrow (or a copy if `T: Copy`).
    Shared,
}

pub use crate::ast::ReceiverKind;

#[derive(Debug, Clone)]
pub struct FuncSig {
    pub type_params: Vec<String>,
    /// the compile-time value parameters (`[K: int]`): name and type, in
    /// order (a call gives them: `f[8](x)`)
    pub value_params: Vec<(String, Type)>,
    /// type param name → trait bounds
    pub bounds: HashMap<String, Bounds>,
    pub params: Vec<Type>,
    /// how each parameter takes its argument (aligned with `params`)
    pub param_quals: Vec<ParamQual>,
    pub ret: Type,
    /// the declared error channel: the types that can escape via
    /// `raise`/`?` (resolved)
    pub throws: Vec<Type>,
    pub is_async: bool,
    /// `-> ref T`: the result is a shared borrow of the parameters but `own`
    /// (elided lifetimes, spec/ownership.md §4); `ret` is the unqualified T
    pub returns_ref: bool,
}

#[derive(Debug, Clone)]
pub struct MethodSig {
    pub type_params: Vec<String>,
    /// type param name → trait bounds
    pub bounds: HashMap<String, Bounds>,
    pub params: Vec<Type>,
    /// how each parameter takes its argument (aligned with `params`)
    pub param_quals: Vec<ParamQual>,
    /// the receiver kind (`self` / `var self` / `own self`)
    pub receiver: ReceiverKind,
    pub ret: Type,
    /// the declared error channel (resolved)
    pub throws: Vec<Type>,
    /// `-> ref T`: the result is a shared borrow of the receiver (and
    /// the parameters but `own`); `ret` is the unqualified T
    pub returns_ref: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConstructorKind {
    List, Dict, Set, Simd, Array, Int, Float, Num(crate::num::Num), Str, Char, Bool, Type,
    Some, None, Ok, Err, Arc, Rc, Mutex, RwLock, Channel, Atomic,
    ErrorType,
    Class,
    Variant,
    // std.gpu's cooperative matrices, inside a @kernel body only:
    // coop_mat() zero, coop_load(buf, off, stride) and coop_load_t (its
    // transpose), coop_store(buf, off, stride, m), coop_mul_add(a, b, c)
    CoopMatZero, CoopLoad, CoopStore, CoopMulAdd,
}

#[derive(Clone)]
pub struct Checker {
    /// the enums whose Clone-ness is being decided (a recursive enum is
    /// Clone when its other payloads are)
    pub(crate) clone_visiting: std::cell::RefCell<Vec<String>>,
    /// each function's and method's (`Class.method`) parameter names, in
    /// order, the receiver left out: a keyword argument's parameter
    pub(crate) param_names: HashMap<String, Vec<String>>,
    /// whether each of those parameters has a default (a call may leave
    /// it out)
    pub(crate) param_defaults: HashMap<String, Vec<bool>>,
    pub(crate) subst: HashMap<u32, Type>,
    pub(crate) next_var: u32,
    pub(crate) scopes: Vec<HashMap<String, Scheme>>,
    pub(crate) classes: HashMap<String, HirClass>,
    pub(crate) enums: HashMap<String, HirEnum>,
    pub(crate) traits: Vec<String>,
    pub(crate) trait_defs: HashMap<String, HirTrait>,
    pub(crate) functions: HashMap<String, FuncSig>,
    pub(crate) inherent: HashMap<String, HashMap<String, MethodSig>>,
    pub(crate) trait_impls: HashMap<(String, String), HashMap<String, MethodSig>>,
    pub(crate) constructors: HashMap<String, ConstructorKind>,
    /// each class's defining module (file id): `private` fields are
    /// visible only there
    pub(crate) class_files: HashMap<String, usize>,
    /// each class's `@constructor(C)` factories: (name, span)
    pub(crate) class_ctors: HashMap<String, Vec<(String, Span)>>,
    pub(crate) current_ret: Option<Type>,
    /// trait bounds of the type params of the function/method being
    /// checked (for operator/method resolution on type-param operands)
    pub(crate) current_bounds: HashMap<String, Bounds>,
    /// the type parameters in scope (the function's, a method's class's):
    /// what a local's annotation may name
    pub(crate) current_type_params: Vec<String>,
    /// bounds to check after the enclosing call's arguments are unified
    /// (method calls: receiver resolution happens before the call)
    pub(crate) pending_bounds: Vec<(Type, String)>,
    /// bounds on type arguments a call left open, checked at the end of
    /// the enclosing block (or an outer one, while still open)
    pub(crate) late_bounds: Vec<(Type, String, Span)>,
    /// the type arguments of a defaulted type parameter a use left to
    /// inference (`Graph({}, {})` of `class Graph[V = CellVal]`), with
    /// the default each takes if the block does not fix it
    pub(crate) pending_defaults: Vec<(Type, Type)>,
    /// the type arguments without a default a use left to inference
    /// (`G({})` of `class G[V]`): one still open at the module's end is
    /// an error
    pub(crate) open_type_args: Vec<OpenTypeArg>,
    /// `f[int](x)`: the type arguments the call gives, taken by its
    /// instantiation
    pub(crate) explicit_type_args: Option<Vec<Type>>,
    /// each generic function's type parameters' defaults, by name
    pub(crate) fn_type_defaults: HashMap<String, Vec<(String, TypeExpr)>>,
    /// the type arguments of the user method with type parameters the
    /// last attribute resolved to (its call records them: the MIR's
    /// instance of a generic method)
    pub(crate) last_method_type_args: Option<Vec<Type>>,
    /// the declared error channel (`throws`) of the function/method being
    /// checked (resolved)
    pub(crate) current_throws: Vec<Type>,
    /// enclosing `try` catch sets (typed handlers, or `All` for a bare
    /// `except:` — which catches every declared error)
    pub(crate) catch_stack: Vec<CatchSet>,
    /// the lambdas being checked, the innermost last, each with the errors
    /// that leave it (lambdas are not error boundaries: their raises roll
    /// up to the enclosing function)
    pub(crate) lambda_throws_stack: Vec<LambdaThrows>,
    /// the inferred throws set of the most recently checked lambda (read
    /// by the `return` escape check)
    pub(crate) last_lambda_throws: Option<Vec<Type>>,
    /// per top-level function and method (`Type.method`), per parameter:
    /// the declared errors of a function-typed parameter (None: not a
    /// function type)
    pub(crate) fn_sig_param_throws: HashMap<String, Vec<Option<Vec<Type>>>>,
    /// what calling a name bound to a lambda, a function or a nested one
    /// raises, by the place in `scopes` of the scope that binds it
    pub(crate) fn_value_throws: HashMap<(usize, String), Raises>,
    /// what each lambda checked raises, by its place in the source
    pub(crate) lambda_raises: HashMap<Span, Vec<Type>>,
    /// what each deferred lambda raises, by its number, once checked
    pub(crate) deferred_throws: HashMap<usize, Vec<Type>>,
    /// the functions given to a parameter before their body was checked
    /// (a deferred lambda, by its number)
    pub(crate) given_later: Vec<(usize, GivenFn)>,
    pub(crate) deferred_count: usize,
    /// the top-level functions (the globals spawned work can reach)
    pub(crate) fn_bodies: HashMap<String, Rc<HirFunc>>,
    /// what the closures in reach (nested functions, lambdas bound to a
    /// name) read of the module when they run: per name, whether it is a
    /// module-level one, and the names
    closure_reads: HashMap<String, (bool, Vec<String>)>,
    /// the top-level `var` bindings
    pub(crate) var_globals: HashSet<String>,
    /// the top-level bindings without `var`, with where each was bound:
    /// a function body may read them, never change them (the borrow
    /// pass, spec/ownership.md §2)
    pub(crate) imm_globals: HashMap<String, GlobalDecl>,
    /// the values of the top-level bindings, where `static_alloc` may be
    /// called
    pub(crate) static_sites: HashSet<Span>,
    /// the `@c_layout` classes' layouts
    pub(crate) layouts: crate::c_layout::CLayouts,
    /// the module constants a layout may name (check/layout.rs)
    pub(crate) constants: HashMap<String, HirExpr>,
    /// the expression about to be checked is a place whose field, whose
    /// element or whose copy is what the program asks: it may be memory
    /// with C's layout
    pub(crate) layout_place: bool,
    /// resolving an `extern "C"` signature (the C integer widths are ints)
    pub(crate) in_extern: std::cell::Cell<bool>,
    /// The type variables of numeric literals: an integer literal's
    /// (false) takes any integer type and the float types, a float
    /// literal's (true) any float type; unpinned, they are `int` and
    /// `float` (spec/types.md, *Fixed-width numerics*).
    pub(crate) lit_vars: HashMap<u32, bool>,
    /// the value parameters of the function being checked (a value
    /// argument may use them: `g[K + 1](x)`)
    pub(crate) current_value_params: Vec<String>,

    /// Every integer literal's variable, value and place: once checking
    /// is done, the value must fit the type its variable took.
    pub(crate) int_literals: Vec<(u32, i128, Span)>,
    /// in the function being checked: its function-typed parameters'
    /// declared errors (a call of one raises them)
    pub(crate) current_fn_params: HashMap<String, Vec<Type>>,
    /// lambda bodies deferred from `var f = lambda ...` bindings: the
    /// body is checked at the end of the enclosing block, when later
    /// uses may have resolved the param types (`xs.map(dbl)`)
    pub(crate) deferred_lambdas: Vec<DeferredLambda>,
    /// the module-level bindings whose statements pass 2 has not reached:
    /// a body that names one is checked once every binding has its type
    pub(crate) to_come: HashSet<String>,
    /// every checked `Name` use with its type (for the language server's
    /// hover): resolved after the module is checked
    pub(crate) type_spans: Vec<(Span, Type)>,
    /// the static type of every expression (for the backends)
    pub(crate) expr_types: ExprTypes,
    /// the `extern "C"` function names: calls need an `unsafe` block
    pub(crate) externs: std::collections::HashSet<String>,
    /// `unsafe` block nesting (extern calls are allowed inside)
    pub(crate) in_unsafe: usize,
    /// depth inside a `@kernel` body (its restrictions apply)
    pub(crate) in_kernel: usize,
    /// a method call's argument count, from the call to its callee
    /// attribute (`xs.pop()` and `xs.pop(i)` are two list methods)
    pub(crate) call_arity: Option<usize>,
    /// the next expression may be a call that does not return: a
    /// statement, a branch
    pub(crate) never_ok: bool,
    /// the next expression is a call's callee
    pub(crate) callee: bool,
    /// the argument count `check_attr` resolves a builtin method with
    pub(crate) method_arity: Option<usize>,
    /// that call has keyword arguments (which `method_arity` leaves out)
    pub(crate) call_keywords: bool,
    /// the `@kernel` entry points by name
    pub(crate) kernels: std::collections::HashSet<String>,
    /// the kernel functions (a `@kernel def` with a result) by name:
    /// called from `@kernel` bodies only
    pub(crate) kernel_fns: std::collections::HashSet<String>,
    /// inside a `spawn` expression: its errors are captured in the Task
    /// (re-raised at `join`/`await`), not raised at the spawn site — the
    /// error-context check is suppressed (task/future throws are not yet
    /// threaded through `Task[T]`/`Future[T]` — a known gap)
    pub(crate) in_spawn: bool,
    /// checking the arguments of a builtin's call (a container's `map`,
    /// `par_map`, ...): it calls a function argument with copies
    pub(crate) args_to_builtin: bool,
    /// the generators: the module-level functions whose body yields (a
    /// call makes the generator, it raises nothing)
    pub(crate) generators: std::collections::HashSet<String>,
    /// in a generator's body: the item type its `yield`s give
    pub(crate) current_yield: Option<Type>,
}

/// Where a fault type was named in place of a declared error type
/// (`reject_fault`'s message).
#[derive(Clone, Copy)]
pub(crate) enum FaultUse<'a> {
    Raise,
    Throws,
    Except,
    /// a `?` or a `with` (the site, as `check_error_context` names it)
    Propagate(&'a str),
}

/// What an enclosing `try` catches: the typed handlers, or everything
/// (bare `except:` — panics are never caught).
#[derive(Debug, Clone)]
pub(crate) enum CatchSet {
    All,
    Types(Vec<Type>),
}

/// A lambda body deferred from a `var f = lambda ...` binding: the
/// param/return type variables are shared with the binding's function
/// type, so later uses resolve them; the body is checked at the end of
/// the enclosing block.
/// Where an immutable module-level binding was bound: its line and
/// file, or an earlier REPL input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GlobalDecl {
    pub(crate) line: usize,
    pub(crate) file: usize,
    pub(crate) earlier: bool,
}

/// A lambda being checked.
#[derive(Debug, Clone)]
pub(crate) struct LambdaThrows {
    /// the errors that leave it
    pub(crate) throws: Vec<Type>,
    /// how many `try`s are around it: a later one is inside it
    pub(crate) catches: usize,
    /// part of spawned work, which holds its errors
    pub(crate) spawned: bool,
}

/// What calling a function value raises: errors, and those of deferred
/// lambdas (by their numbers), known at the end of their block.
#[derive(Debug, Clone, Default)]
pub(crate) struct Raises {
    pub(crate) known: Vec<Type>,
    pub(crate) later: Vec<usize>,
}

/// A function given to a parameter (`check_given_fn`): how it is shown, to
/// what function, the errors the parameter's type declares, and what the
/// error's text proposes (None: to declare them).
#[derive(Debug, Clone)]
pub(crate) struct GivenFn {
    pub(crate) shown: String,
    pub(crate) callee: String,
    pub(crate) declared: Vec<Type>,
    pub(crate) help: Option<&'static str>,
    pub(crate) span: Span,
}

#[derive(Debug, Clone)]
pub(crate) struct DeferredLambda {
    /// its number, in the order of the bindings
    pub(crate) id: usize,
    pub(crate) params: Vec<String>,
    pub(crate) var_params: Vec<String>,
    pub(crate) body: HirExpr,
    pub(crate) param_types: Vec<Type>,
    pub(crate) ret: Type,
    pub(crate) span: Span,
}

/// A type argument a construction or a generic call left to inference,
/// without a default: something in the module must fix it.
#[derive(Debug, Clone)]
pub(crate) struct OpenTypeArg {
    /// the type parameter's name
    pub(crate) param: String,
    /// the class or the function
    pub(crate) callee: String,
    /// every type parameter of the callee with its variable here
    pub(crate) args: Vec<(String, Type)>,
    /// a generic function's result at these variables (None: a class)
    pub(crate) ret: Option<Type>,
    pub(crate) span: Span,
}

pub type CResult<T> = Result<T, TypeError>;

pub fn check(module: &HirModule) -> Result<(), TypeError> {
    let mut c = Checker::new();
    c.check_module(module)
}

/// The static type of every expression, keyed by the expression's span
/// and kind (desugared nodes share their source's span: the kind, and a
/// payload index, tell them apart; two different types under one key
/// make the entry unknown). The backends ask for an expression's type
/// to keep scalars unboxed; an unknown answer means "boxed", which is
/// always correct.
#[derive(Debug, Default, Clone)]
pub struct ExprTypes {
    map: HashMap<(Span, u8, usize), Option<Type>>,
    /// the value arguments a call without brackets inferred (`mul(a, b)`
    /// of `def mul[R: int, K: int, C: int]`), in parameter order
    values: HashMap<(Span, u8, usize), Vec<Type>>,
    /// the type of every module-level name (functions, classes and enums
    /// as constructors, bindings, the prelude's): what a name the MIR
    /// builds refers to (typed MIR)
    names: HashMap<String, Type>,
    /// a nested function's type, by its `def` statement's span: the
    /// closure the MIR binds its name to (typed MIR)
    defs: HashMap<Span, Type>,
    /// each user enum variant's payload types, with its enum's type
    /// parameters (an enum payload read, typed MIR)
    variants: HashMap<String, (Vec<String>, Vec<Type>)>,
    /// each generic function's signature over its type parameters (an
    /// instance's is it at the instance's arguments, typed MIR)
    generic_sigs: HashMap<String, Type>,
    /// each user class's type parameters and fields in order, each user
    /// enum's type parameters and variants in order (`type_desc`)
    pub(crate) class_defs: HashMap<String, (Vec<String>, Vec<(String, Type, Option<String>, Option<String>)>)>,
    pub(crate) enum_defs: HashMap<String, (Vec<String>, Vec<(String, Vec<Type>)>)>,
    /// each class's `@schema(...)` settings, a JSON object (`type_desc`)
    pub(crate) class_meta: HashMap<String, String>,
    /// each enum's `@schema(...)` settings, a JSON object (`type_desc`)
    pub(crate) enum_meta: HashMap<String, String>,
    /// the comparisons that call a `Compare` impl, by their span: the
    /// method (`__gt__`), the MIR's call
    pub(crate) compares: HashMap<Span, String>,
    /// the int expressions a float context widens (`var f: float = n`,
    /// `g(n)` of `def g(x: float)`, `n < 2.5`): the MIR converts each
    /// with `float(e)` (src/mir_typer.rs), so every mode sees a float
    widened: HashSet<(Span, u8, usize)>,
    /// the values of `with` items that the block closes (`close_at_end`)
    closed_at_end: HashMap<(Span, u8, usize), &'static str>,
    /// the named locals a store or an `own` parameter takes without the
    /// `move` keyword, as the borrow checker marks them moved
    /// (spec/ownership.md §2, §4): the MIR hands each over as `move`
    /// does (the borrow checker sees the checker immutably: a cell)
    moved: std::cell::RefCell<HashMap<(Span, u8, usize), String>>,
    /// the static functions called through a type parameter's bound
    /// (`V.default()` with `V: Default`): the callee `V.default` → `V`;
    /// the MIR calls the type argument's in each instance
    bound_statics: HashMap<(Span, u8, usize), String>,
    /// the `@c_layout` classes' layouts, and the values of the calls of
    /// `size_of` and `offset_of` by their span (src/c_layout.rs)
    pub(crate) c_layouts: crate::c_layout::CLayouts,
    pub(crate) layout_consts: HashMap<Span, i64>,
    /// the calls of std.ptr's `ptr_of`
    pub(crate) table_ptrs: HashSet<Span>,
    /// the expressions that do not end (a call of a `-> Never` function):
    /// the MIR ends the path after each
    nevers: HashSet<(Span, u8, usize)>,
    /// a class or an enum of the program is named `Never`
    pub(crate) own_never: bool,
}

/// A type as the MIR reads it: what does not return gives none.
fn never_as_none(t: &Type) -> Type {
    match t {
        Type::Never => Type::None,
        Type::Function(ps, r) if matches!(**r, Type::Never) => Type::Function(ps.clone(), Box::new(Type::None)),
        t => t.clone(),
    }
}

impl ExprTypes {
    /// `V` of a callee `V.default` that names a static function of a
    /// type parameter's bound.
    pub fn bound_static(&self, e: &HirExpr) -> Option<&str> {
        self.bound_statics.get(&Self::key(e)).map(|s| s.as_str())
    }

    pub(crate) fn note_bound_static(&mut self, e: &HirExpr, tp: &str) {
        self.bound_statics.insert(Self::key(e), tp.to_string());
    }

    /// The `Compare` method a comparison calls (`__gt__`), if it calls one.
    pub fn compare_method(&self, span: Span) -> Option<&str> {
        self.compares.get(&span).map(|s| s.as_str())
    }

    fn key(e: &HirExpr) -> (Span, u8, usize) {
        let extra = match &e.kind {
            HirExprKind::EnumPayload { index, .. } => *index,
            _ => 0,
        };
        (e.span, crate::hir::expr_kind_tag(e), extra)
    }

    /// Mark an expression that does not end.
    pub(crate) fn note_never(&mut self, e: &HirExpr) {
        self.nevers.insert(Self::key(e));
    }

    /// Does the expression not end (a call of a `-> Never` function)?
    pub fn is_never(&self, e: &HirExpr) -> bool {
        !self.nevers.is_empty() && self.nevers.contains(&Self::key(e))
    }

    /// Is `-> t` the result of a function that does not return?
    pub fn is_never_type(&self, t: &TypeExpr) -> bool {
        matches!(t, TypeExpr::Name(n) if n == "Never") && !self.own_never
    }

    pub(crate) fn record(&mut self, e: &HirExpr, t: &Type) {
        let t = &never_as_none(t);
        let key = Self::key(e);
        match self.map.get(&key) {
            None => {
                self.map.insert(key, Some(t.clone()));
            }
            Some(Some(prev)) if prev == t => {}
            Some(_) => {
                self.map.insert(key, None);
            }
        }
    }

    /// Mark an int expression as widened to float.
    pub(crate) fn widen(&mut self, e: &HirExpr) {
        self.widened.insert(Self::key(e));
    }

    /// Mark a `with` item's value whose file the block closes at its end,
    /// by the runtime library's function `end`.
    pub(crate) fn close_at_end(&mut self, e: &HirExpr, end: &'static str) {
        self.closed_at_end.insert(Self::key(e), end);
    }

    /// The function that closes this `with` item's file at the end of the
    /// block (None: a value of another type, which is only dropped).
    pub fn closed_at_end(&self, e: &HirExpr) -> Option<&'static str> {
        self.closed_at_end.get(&Self::key(e)).copied()
    }

    /// Mark a name the borrow checker found moved by its use here.
    pub(crate) fn note_move(&self, e: &HirExpr) {
        if let HirExprKind::Name(n) = &e.kind {
            self.moved.borrow_mut().insert(Self::key(e), n.clone());
        }
    }

    /// Does this use of a name move its value (a store, an `own`
    /// parameter or receiver)? (By its place and its name: a temporary
    /// the MIR names at the same place is another binding.)
    pub fn is_moved(&self, e: &HirExpr) -> bool {
        let moved = self.moved.borrow();
        match &e.kind {
            HirExprKind::Name(n) if !moved.is_empty() => moved.get(&Self::key(e)) == Some(n),
            _ => false,
        }
    }

    /// Does a float context widen this int expression?
    pub fn is_widened(&self, e: &HirExpr) -> bool {
        !self.widened.is_empty() && self.widened.contains(&Self::key(e))
    }

    /// The type recorded for an expression so far (unresolved), if one.
    pub(crate) fn recorded(&self, e: &HirExpr) -> Option<Type> {
        self.map.get(&Self::key(e)).cloned().flatten()
    }

    /// Replace an expression's recorded type (a collection literal whose
    /// int elements a float context widened is a collection of floats).
    pub(crate) fn retype(&mut self, e: &HirExpr, t: &Type) {
        self.map.insert(Self::key(e), Some(t.clone()));
    }

    pub(crate) fn record_values(&mut self, e: &HirExpr, values: Vec<Type>) {
        self.values.insert(Self::key(e), values);
    }

    /// The value arguments a call without brackets inferred.
    pub fn values(&self, e: &HirExpr) -> Option<&Vec<Type>> {
        self.values.get(&Self::key(e))
    }

    /// Resolve the recorded inference variables, inside compound types
    /// too (after checking: a `[]` typed by a later annotation is a
    /// `list[int]` here).
    fn resolve_all(&mut self, c: &Checker) {
        // (the modes of function types' parameters are the checker's:
        // plain_fn_params)
        for vs in self.values.values_mut() {
            for v in vs.iter_mut() {
                *v = plain_fn_params(&c.resolve_deep(v));
            }
        }
        for t in self.defs.values_mut() {
            *t = plain_fn_params(&c.resolve_deep(t));
        }
        for v in self.map.values_mut() {
            if let Some(t) = v {
                let r = plain_fn_params(&c.resolve_deep(t));
                *v = if matches!(r, Type::Var(_)) { None } else { Some(r) };
            }
        }
    }

    /// Add another snippet's entries, every table (the REPL accumulates
    /// its snippets'; a later snippet's name, signature or definition
    /// replaces an earlier one's).
    pub fn merge(&mut self, other: ExprTypes) {
        self.map.extend(other.map);
        self.values.extend(other.values);
        self.names.extend(other.names);
        self.defs.extend(other.defs);
        self.variants.extend(other.variants);
        self.generic_sigs.extend(other.generic_sigs);
        self.class_defs.extend(other.class_defs);
        self.enum_defs.extend(other.enum_defs);
        self.class_meta.extend(other.class_meta);
        self.enum_meta.extend(other.enum_meta);
        self.compares.extend(other.compares);
        self.c_layouts.classes.extend(other.c_layouts.classes);
        self.c_layouts.own_array = other.c_layouts.own_array;
        self.layout_consts.extend(other.layout_consts);
        self.table_ptrs.extend(other.table_ptrs);
        self.widened.extend(other.widened);
        self.closed_at_end.extend(other.closed_at_end);
        self.moved.get_mut().extend(other.moved.into_inner());
    }

    /// The static type of an expression, when known.
    pub fn get(&self, e: &HirExpr) -> Option<&Type> {
        self.map.get(&Self::key(e)).and_then(|t| t.as_ref())
    }

    /// The entry of a MIR expression, by the HIR key it would have (the
    /// span, the kind tag, a payload index): what the backends looked up
    /// before the MIR carried types (typed MIR, milestone 1).
    pub fn get_mir(&self, e: &crate::mir_expr::MirExpr) -> Option<&Type> {
        let extra = match &e.kind {
            crate::mir_expr::MirExprKind::EnumPayload { index, .. } => *index,
            _ => 0,
        };
        self.map.get(&(e.span, e.kind_tag(), extra)).and_then(|t| t.as_ref())
    }

    /// A user enum variant's payload types and its enum's type parameters.
    pub fn variant_payload(&self, variant: &str) -> Option<&(Vec<String>, Vec<Type>)> {
        self.variants.get(variant)
    }

    /// The type of the nested function a `def` statement defines.
    pub fn def_type(&self, span: Span) -> Option<&Type> {
        self.defs.get(&span)
    }

    /// The type of a module-level name.
    pub fn name_type(&self, name: &str) -> Option<&Type> {
        self.names.get(name)
    }

    /// A generic function's signature over its type parameters.
    pub fn generic_sig(&self, name: &str) -> Option<&Type> {
        self.generic_sigs.get(name)
    }

    /// The entry of a (span, kind tag, payload index) key: the type of
    /// the HIR node a MIR node replaces (a lambda its closure).
    pub fn get_key(&self, span: Span, tag: u8, extra: usize) -> Option<&Type> {
        self.map.get(&(span, tag, extra)).and_then(|t| t.as_ref())
    }

    /// The value arguments a call without brackets inferred, for a MIR
    /// expression.
    pub fn values_mir(&self, e: &crate::mir_expr::MirExpr) -> Option<&Vec<Type>> {
        self.values.get(&(e.span, e.kind_tag(), 0))
    }
}

/// Check, returning the static type of every expression (the
/// backends' typed lowering).
pub fn check_typed(module: &HirModule) -> Result<ExprTypes, TypeError> {
    let mut c = Checker::new();
    c.check_module(module)?;
    let mut types = std::mem::take(&mut c.expr_types);
    types.resolve_all(&c);
    c.module_tables(&mut types);
    Ok(types)
}

/// Check, returning the type of every resolved name use (span → the
/// type's text) — the language server's hover information.
pub fn check_with_types(module: &HirModule) -> Result<Vec<(Span, String)>, TypeError> {
    let mut c = Checker::new();
    c.check_module(module)?;
    let spans = std::mem::take(&mut c.type_spans);
    Ok(spans.into_iter().map(|(sp, t)| (sp, c.fmt(&t))).collect())
}

impl Checker {
    /// The names the prelude defines (the builtins, std's native
    /// functions): a module's own definition of one links qualified
    /// (src/modules.rs), so the other modules keep the builtin.
    pub fn prelude_names() -> std::collections::HashSet<String> {
        let c = Checker::new();
        c.scopes[0].keys().chain(c.functions.keys()).cloned().collect()
    }

    pub fn new() -> Checker {
        let mut c = Checker {
            subst: HashMap::new(),
            next_var: 0,
            scopes: vec![HashMap::new()],
            classes: HashMap::new(),
            enums: HashMap::new(),
            traits: Vec::new(),
            trait_defs: HashMap::new(),
            functions: HashMap::new(),
            inherent: HashMap::new(),
            trait_impls: HashMap::new(),
            constructors: HashMap::new(),
            class_files: HashMap::new(),
            param_names: HashMap::new(),
            param_defaults: HashMap::new(),
            clone_visiting: Default::default(),
            class_ctors: HashMap::new(),
            current_ret: None,
            current_bounds: HashMap::new(),
            current_type_params: Vec::new(),
            pending_bounds: Vec::new(),
            late_bounds: Vec::new(),
            pending_defaults: Vec::new(),
            open_type_args: Vec::new(),
            explicit_type_args: None,
            fn_type_defaults: HashMap::new(),
            last_method_type_args: None,
            current_throws: Vec::new(),
            catch_stack: Vec::new(),
            lambda_throws_stack: Vec::new(),
            last_lambda_throws: None,
            fn_sig_param_throws: HashMap::new(),
            fn_value_throws: HashMap::new(),
            lambda_raises: HashMap::new(),
            deferred_throws: HashMap::new(),
            given_later: Vec::new(),
            deferred_count: 0,
            fn_bodies: HashMap::new(),
            closure_reads: HashMap::new(),
            var_globals: HashSet::new(),
            imm_globals: HashMap::new(),
            static_sites: HashSet::new(),
            layouts: Default::default(),
            constants: HashMap::new(),
            layout_place: false,
            in_extern: std::cell::Cell::new(false),
            lit_vars: HashMap::new(),
            current_value_params: Vec::new(),

            int_literals: Vec::new(),
            current_fn_params: HashMap::new(),
            deferred_lambdas: Vec::new(),
            to_come: HashSet::new(),
            in_spawn: false,
            args_to_builtin: false,
            generators: Default::default(),
            current_yield: None,
            type_spans: Vec::new(),
            expr_types: ExprTypes::default(),
            externs: std::collections::HashSet::new(),
            in_unsafe: 0,
            in_kernel: 0,
            call_arity: None,
            never_ok: false,
            callee: false,
            method_arity: None,
            call_keywords: false,
            kernels: std::collections::HashSet::new(),
            kernel_fns: std::collections::HashSet::new(),
        };
        c.install_prelude();
        c
    }

    pub(crate) fn fresh_var(&mut self) -> Type {
        let id = self.next_var;
        self.next_var += 1;
        Type::Var(id)
    }

    pub(crate) fn err(&self, message: impl Into<String>, span: Span) -> TypeError {
        TypeError { message: crate::discard::shown(message.into()), span }
    }

    // ----- prelude -----

    fn install_prelude(&mut self) {
        let scope = self.scopes.last_mut().unwrap();
        let mut def = |name: &str, t: Type| {
            scope.insert(name.to_string(), Scheme { vars: vec![], ty: t });
        };
        def("print", Type::Variadic(Box::new(Type::Any), Box::new(Type::None)));
        def("eprint", Type::Variadic(Box::new(Type::Any), Box::new(Type::None)));
        // read_line() -> Result[str, IoError]  (std.io: one line from stdin)
        def(
            "read_line",
            Type::Function(
                vec![],
                Box::new(Type::Result(Box::new(Type::Str), Box::new(Type::Error("IoError".into())))),
            ),
        );
        // stdin() -> File  (std.io: standard input, `for line in stdin()`)
        def("stdin", Type::Function(vec![], Box::new(Type::Class("File".into(), vec![]))));
        // flush()  (std.io: what `print` wrote reaches standard output now)
        def("flush", Type::Function(vec![], Box::new(Type::None)));
        // set_threads(n)  (std.task: the pool's size, before its first task)
        def("set_threads", Type::Function(vec![Type::Int], Box::new(Type::None)));
        // yield_now()  (std.future: the other coroutines a turn)
        def("yield_now", Type::Function(vec![], Box::new(Type::None)));
        // exists(path) -> bool; remove(path) -> Result[none, IoError]  (std.fs)
        def("exists", Type::Function(vec![Type::Str], Box::new(Type::Bool)));
        def(
            "remove",
            Type::Function(
                vec![Type::Str],
                Box::new(Type::Result(Box::new(Type::None), Box::new(Type::Error("IoError".into())))),
            ),
        );
        // mkdir/makedirs/rename/list_dir, is_dir/is_file, file_size/mtime  (std.fs)
        let io = |t: Type| Box::new(Type::Result(Box::new(t), Box::new(Type::Error("IoError".into()))));
        def("mkdir", Type::Function(vec![Type::Str], io(Type::None)));
        def("makedirs", Type::Function(vec![Type::Str], io(Type::None)));
        def("rename", Type::Function(vec![Type::Str, Type::Str], io(Type::None)));
        def("list_dir", Type::Function(vec![Type::Str], io(Type::List(Box::new(Type::Str)))));
        def("is_dir", Type::Function(vec![Type::Str], Box::new(Type::Bool)));
        def("is_file", Type::Function(vec![Type::Str], Box::new(Type::Bool)));
        def("is_link", Type::Function(vec![Type::Str], Box::new(Type::Bool)));
        // stat(path), lstat(path) -> (kind, size, mtime_ns)  (std.fs)
        let stat_t = Type::Tuple(vec![Type::Str, Type::Int, Type::Int]);
        def("stat", Type::Function(vec![Type::Str], io(stat_t.clone())));
        def("lstat", Type::Function(vec![Type::Str], io(stat_t)));
        def("file_size", Type::Function(vec![Type::Str], io(Type::Int)));
        def("mtime", Type::Function(vec![Type::Str], io(Type::Float)));
        // read_head(path, n), realpath(path), getcwd()  (std.fs)
        def("read_head", Type::Function(vec![Type::Str, Type::Int], io(Type::List(Box::new(Type::Num(crate::num::Num::U8))))));
        def("realpath", Type::Function(vec![Type::Str], io(Type::Str)));
        def("getcwd", Type::Function(vec![], Box::new(Type::Str)));
        // write_bytes(path, data)  (std.fs)
        def("write_bytes", Type::Function(vec![Type::Str, Type::List(Box::new(Type::Num(crate::num::Num::U8)))], io(Type::None)));
        // file_mode(path), chmod(path, mode)  (std.fs)
        def("file_mode", Type::Function(vec![Type::Str], io(Type::Int)));
        def("chmod", Type::Function(vec![Type::Str, Type::Int], io(Type::None)));
        def("len", Type::Function(vec![Type::Any], Box::new(Type::Int)));
        // std.python: py_run(code) -> Result[none, ValueError],
        // py_eval(expr) -> Result[str, ValueError]
        def(
            "py_run",
            Type::Function(
                vec![Type::Str],
                Box::new(Type::Result(Box::new(Type::None), Box::new(Type::Error("ValueError".into())))),
            ),
        );
        def(
            "py_eval",
            Type::Function(
                vec![Type::Str],
                Box::new(Type::Result(Box::new(Type::Str), Box::new(Type::Error("ValueError".into())))),
            ),
        );
        // a fresh box of a tag (the runtime library's allocation)
        def("__box_new", Type::Function(vec![Type::Int, Type::Int], Box::new(Type::Int)));
        // the runtime library's helpers std.process (runtime/std/process.pat)
        // calls, which the interpreter runs too (its builtins; the compiled
        // modes' runtime library defines them in pat): a str from C bytes, a
        // File over a C stream, the streams flushed
        def("__str_make", Type::Function(vec![Type::Ptr(Box::new(Type::Any)), Type::Int], Box::new(Type::Str)));
        // the same of bytes from outside the program, each ill-formed
        // UTF-8 sequence replaced by U+FFFD (std.bgzf, std.process)
        def("__str_make_lossy", Type::Function(vec![Type::Ptr(Box::new(Type::Any)), Type::Int], Box::new(Type::Str)));
        def("__file_of", Type::Function(vec![Type::Ptr(Box::new(Type::Any))], Box::new(Type::Class("File".into(), vec![]))));
        let file = || Type::Class("File".into(), vec![]);
        def("__file_none", Type::Function(vec![Type::Int], Box::new(file())));
        // a file for a child: its number, moved back
        def("__file_number", Type::Function(vec![file(), Type::Bool], Box::new(Type::Int)));
        def("__file_back", Type::Function(vec![file()], Box::new(Type::Int)));
        def("__files_settle", Type::Function(vec![], Box::new(Type::None)));
        // the helpers std.future's Event (runtime/std/future.pat) calls:
        // the interpreter's builtins, std.sync's functions in the compiled
        // modes
        let ev = || Type::Ptr(Box::new(Type::Num(crate::num::Num::U8)));
        def("__event_new", Type::Function(vec![], Box::new(ev())));
        def("__event_free", Type::Function(vec![ev()], Box::new(Type::None)));
        def("__event_set", Type::Function(vec![ev()], Box::new(Type::None)));
        def("__event_clear", Type::Function(vec![ev()], Box::new(Type::None)));
        def("__event_is_set", Type::Function(vec![ev()], Box::new(Type::Bool)));
        def("__event_wait", Type::Function(vec![ev()], Box::new(Type::None)));
        // std.net's TLS (runtime/std/tls.pat) waits for its socket: the
        // interpreter's builtin, std.net's function in the compiled modes
        // `embed_bytes("path")` as lowered: the file's bytes in
        // hexadecimal (runtime/core/str.pat; the interpreter's builtin)
        def("__embed_bytes", Type::Function(vec![Type::Str], Box::new(Type::List(Box::new(Type::Num(crate::num::Num::U8))))));
        def("__sock_wait_for", Type::Function(vec![Type::Int, Type::Int, Type::Float], Box::new(Type::Int)));
        // a Conn's descriptor taken from it (tls_upgrade): the
        // interpreter's builtin, std.net's function in the compiled modes
        def("__net_take_fd", Type::Function(vec![Type::Class("Conn".into(), vec![])], Box::new(Type::Int)));
        def("__net_timeout", Type::Function(vec![Type::Class("Conn".into(), vec![])], Box::new(Type::Float)));
        // null() -> ptr[T]  (std.ptr)
        // range(N) / range(lo, hi) / range(lo, hi, step) -> range (lazy)
        def(
            "range",
            Type::Variadic(Box::new(Type::Int), Box::new(Type::Class("range".into(), vec![]))),
        );
        def("type", Type::Function(vec![Type::Any], Box::new(Type::Type)));
        def("argv", Type::Function(vec![], Box::new(Type::List(Box::new(Type::Str)))));
        // std.args: getopt(args, valued) -> (set[str], dict[str, str], list[str])
        // throws ValueError (a valued option is last, `--name=v` on a flag)
        self.functions.insert(
            "getopt".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::List(Box::new(Type::Str)), Type::Str],
                param_quals: vec![ParamQual::Shared, ParamQual::Shared],
                ret: Type::Tuple(vec![
                    Type::Set(Box::new(Type::Str)),
                    Type::Dict(Box::new(Type::Str), Box::new(Type::Str)),
                    Type::List(Box::new(Type::Str)),
                ]),
                throws: vec![Type::Error("ValueError".into())],
                is_async: false, returns_ref: false,
            },
        );
        // `format(x, spec)`: Python's format mini-language (src/fmtspec.rs);
        // `__format` is an f-string's `{x:spec}`
        def("format", Type::Function(vec![Type::Any, Type::Str], Box::new(Type::Str)));
        def("__format", Type::Function(vec![Type::Any, Type::Str], Box::new(Type::Str)));
        // `exit(code)`: the program ends at once with that status
        def("exit", Type::Function(vec![Type::Int], Box::new(Type::Never)));
        // std.time
        def("perf_counter", Type::Function(vec![], Box::new(Type::Float)));
        // `lo:hi` in a multi-axis subscript (hir: `__slice(lo, hi)`)
        def("__slice", Type::Function(vec![Type::Int, Type::Int], Box::new(Type::Class("range".into(), vec![]))));
        // std.math
        for f in crate::num::MATH1 {
            def(f, Type::Function(vec![Type::Float], Box::new(Type::Float)));
        }
        for f in crate::num::MATH2 {
            def(f, Type::Function(vec![Type::Float, Type::Float], Box::new(Type::Float)));
        }
        for f in crate::num::MATH3 {
            def(f, Type::Function(vec![Type::Float, Type::Float, Type::Float], Box::new(Type::Float)));
        }
        for f in crate::num::MATH_PRED {
            def(f, Type::Function(vec![Type::Float], Box::new(Type::Bool)));
        }
        for (c, _) in crate::num::MATH_CONST {
            def(c, Type::Float);
        }
        def(
            "open",
            Type::Function(
                vec![Type::Str, Type::Str],
                Box::new(Type::Result(
                    Box::new(Type::Class("File".into(), vec![])),
                    Box::new(Type::Error("IoError".into())),
                )),
            ),
        );
        def(
            "read_file",
            Type::Function(
                vec![Type::Str],
                Box::new(Type::Result(Box::new(Type::Str), Box::new(Type::Error("IoError".into())))),
            ),
        );
        def(
            "read_bytes",
            Type::Function(
                vec![Type::Str],
                Box::new(Type::Result(
                    Box::new(Type::List(Box::new(Type::Num(crate::num::Num::U8)))),
                    Box::new(Type::Error("IoError".into())),
                )),
            ),
        );
        def(
            "write_file",
            Type::Function(
                vec![Type::Str, Type::Str],
                Box::new(Type::Result(Box::new(Type::None), Box::new(Type::Error("IoError".into())))),
            ),
        );
        // par_map[T, U](xs: list[T], f: fn(T) -> U) -> list[U]
        self.functions.insert(
            "par_map".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec!["T".into(), "U".into()],
                bounds: HashMap::new(),
                params: vec![
                    Type::List(Box::new(Type::TypeParam("T".into()))),
                    Type::Function(
                        vec![Type::TypeParam("T".into())],
                        Box::new(Type::TypeParam("U".into())),
                    ),
                ],
                param_quals: vec![ParamQual::Shared, ParamQual::Shared],
                ret: Type::List(Box::new(Type::TypeParam("U".into()))),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        // ndarray: matmul[T](a: ndarray[T, 2], b: ndarray[T, 2]) ->
        // ndarray[T, 2]; save_npy[T, N](path, a) -> Result[none, IoError];
        // load_npy[T, N](path) -> Result[ndarray[T, N], IoError] (T and N
        // from the expected type, checked against the file)
        let tp = |n: &str| Type::TypeParam(n.into());
        let arr = |t: Type, n: Type| Type::Array(Box::new(t), Box::new(n));
        let io = |t: Type| Type::Result(Box::new(t), Box::new(Type::Error("IoError".into())));
        let verr = |t: Type| Type::Result(Box::new(t), Box::new(Type::Error("ValueError".into())));
        for (name, tps, params, ret) in [
            ("matmul", vec!["T"], vec![arr(tp("T"), Type::Const(2)), arr(tp("T"), Type::Const(2))], arr(tp("T"), Type::Const(2))),
            // inv[T](a: ndarray[T, 2]) -> ndarray[T, 2] (also `a ** -1`)
            ("inv", vec!["T"], vec![arr(tp("T"), Type::Const(2))], arr(tp("T"), Type::Const(2))),
            // eigh[T](a: ndarray[T, 2]) -> (ndarray[T, 1], ndarray[T, 2])
            (
                "eigh",
                vec!["T"],
                vec![arr(tp("T"), Type::Const(2))],
                Type::Tuple(vec![arr(tp("T"), Type::Const(1)), arr(tp("T"), Type::Const(2))]),
            ),
            ("save_npy", vec!["T", "N"], vec![Type::Str, arr(tp("T"), tp("N"))], io(Type::None)),
            ("load_npy", vec!["T", "N"], vec![Type::Str], io(arr(tp("T"), tp("N")))),
            ("map_npy", vec!["T", "N"], vec![Type::Str], io(arr(tp("T"), tp("N")))),
            // std.python: py_set_array[T, N](name, a) -> Result[none,
            // ValueError]; py_eval_array[T, N](expr) -> Result[ndarray[T,
            // N], ValueError] (T and N from the expected type)
            ("py_set_array", vec!["T", "N"], vec![Type::Str, arr(tp("T"), tp("N"))], verr(Type::None)),
            ("py_eval_array", vec!["T", "N"], vec![Type::Str], verr(arr(tp("T"), tp("N")))),
            // std.ptr (inside `unsafe`; T from the expected type)
            ("alloc", vec!["T"], vec![Type::Int], Type::Ptr(Box::new(tp("T")))),
            ("ptr_at", vec!["T"], vec![Type::Int], Type::Ptr(Box::new(tp("T")))),
            ("null", vec!["T"], vec![], Type::Ptr(Box::new(tp("T")))),
            // (its call is checked by check_ptr_of)
            ("ptr_of", vec!["T"], vec![Type::List(Box::new(tp("T")))], Type::Ptr(Box::new(tp("T")))),
            // (its call is checked by check_static_alloc)
            ("static_alloc", vec!["T"], vec![Type::Int, Type::Int], Type::Ptr(Box::new(tp("T")))),
            // (their calls are checked by check_layout_constant)
            ("size_of", vec![], vec![Type::Type], Type::Int),
            ("offset_of", vec![], vec![Type::Type, Type::Str], Type::Int),
            // the runtime library's intrinsics (runtime/core/list.pat; `__`
            // names, which a program does not call): a box's address; a
            // new box of a value; a box's value at T; the reference at an
            // address taken as a T; T's storage kind; T's clone
            ("__addr", vec!["T"], vec![tp("T")], Type::Int),
            ("__box", vec!["T"], vec![tp("T")], Type::Int),
            ("__unbox", vec!["T"], vec![Type::Int], tp("T")),
            ("__from_addr", vec!["T"], vec![Type::Int], tp("T")),
            ("__kind", vec!["T"], vec![Type::Ptr(Box::new(tp("T")))], Type::Int),
            // an index in bounds: 0 <= i < n in one unsigned comparison
            // (n is a length, never negative)
            ("__below", vec![], vec![Type::Int, Type::Int], Type::Bool),
            ("__clone", vec!["T"], vec![tp("T")], tp("T")),
            // an iterable's length, and its element at an index at T
            ("__iter_len", vec!["S"], vec![tp("S")], Type::Int),
            ("__iter_get", vec!["S", "T"], vec![tp("S"), Type::Int], tp("T")),
            ("__iter_next", vec!["S", "T"], vec![tp("S"), Type::Int], Type::Option(Box::new(tp("T")))),
            // a raw value's payload bits and back; a box key's hash; two
            // values equal (the dicts' and sets' keys)
            ("__bits", vec!["T"], vec![tp("T")], Type::Int),
            ("__from_bits", vec!["T"], vec![Type::Int], tp("T")),
            // a float of its IEEE 754 encoding (`x.to_bits()`'s inverse)
            ("float_from_bits", vec![], vec![Type::Num(crate::num::Num::U64)], Type::Float),
            ("float32_from_bits", vec![], vec![Type::Num(crate::num::Num::U32)], Type::Num(crate::num::Num::F32)),
            ("float16_from_bits", vec![], vec![Type::Num(crate::num::Num::U16)], Type::Num(crate::num::Num::F16)),
            ("bfloat16_from_bits", vec![], vec![Type::Num(crate::num::Num::U16)], Type::Num(crate::num::Num::BF16)),
            ("__hash", vec!["T"], vec![tp("T")], Type::Int),
            ("__equal", vec!["T"], vec![tp("T"), tp("T")], Type::Bool),
            // format a value into a byte buffer (runtime/std/fmt.pat; the MIR
            // rewrite picks the formatter of its type)
            ("__fmt_value", vec!["T"], vec![Type::Ptr(Box::new(Type::Int)), tp("T")], Type::None),
            // two values equal (runtime/core/value.pat; the MIR rewrite picks
            // the comparison of their type)
            ("__eq_value", vec!["T"], vec![tp("T"), tp("T")], Type::Bool),
            // a match expression's value until an arm sets it (src/hir.rs:
            // T inferred from the arms' assignments)
            ("__zero", vec!["T"], vec![], tp("T")),
            // the text of x's static type and of the classes and enums it
            // reaches (src/type_desc.rs; x is not evaluated)
            ("type_desc", vec!["T"], vec![tp("T")], Type::Str),
        ] {
            let n = params.len();
            self.functions.insert(
                name.to_string(),
                FuncSig {
                    value_params: vec![],
                    type_params: tps.into_iter().map(String::from).collect(),
                    bounds: HashMap::new(),
                    params,
                    param_quals: vec![ParamQual::Shared; n],
                    ret,
                    throws: vec![],
                    is_async: false,
                    returns_ref: false,
                },
            );
        }
        // spawn_blocking[T](x: T) -> Task[T]
        self.functions.insert(
            "spawn_blocking".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec!["T".into()],
                bounds: HashMap::new(),
                params: vec![Type::TypeParam("T".into())],
                param_quals: vec![ParamQual::Shared],
                ret: Type::Task(Box::new(Type::TypeParam("T".into()))),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        // block_on[T](fut: Future[T]) -> T  (also accepts Task[T])
        self.functions.insert(
            "block_on".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec!["T".into()],
                bounds: HashMap::new(),
                params: vec![Type::Future(Box::new(Type::TypeParam("T".into())))],
                param_quals: vec![ParamQual::Shared],
                ret: Type::TypeParam("T".into()),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        // std.net: connect(host, port) -> Future[Conn] (an IoError when
        // awaited), listen(host, port) -> Result[Listener, IoError]
        self.functions.insert(
            "connect".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::Str, Type::Int],
                param_quals: vec![ParamQual::Shared, ParamQual::Shared],
                ret: Type::Class("Conn".into(), vec![]),
                throws: vec![Type::Error("IoError".into())],
                is_async: true, returns_ref: false,
            },
        );
        self.functions.insert(
            "listen".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::Str, Type::Int],
                param_quals: vec![ParamQual::Shared, ParamQual::Shared],
                ret: Type::Result(Box::new(Type::Class("Listener".into(), vec![])), Box::new(Type::Error("IoError".into()))),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        // connect_unix(path), listen_unix(path, mode): the same over a
        // Unix domain socket (`mode`, optional: its permission bits from
        // its creation)
        self.functions.insert(
            "connect_unix".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::Str],
                param_quals: vec![ParamQual::Shared],
                ret: Type::Class("Conn".into(), vec![]),
                throws: vec![Type::Error("IoError".into())],
                is_async: true, returns_ref: false,
            },
        );
        self.functions.insert(
            "listen_unix".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::Str, Type::Int],
                param_quals: vec![ParamQual::Shared, ParamQual::Shared],
                ret: Type::Result(Box::new(Type::Class("Listener".into(), vec![])), Box::new(Type::Error("IoError".into()))),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        // async I/O (spec/stdlib.md std.future): `sleep(seconds) ->
        // Future[none]`, `gather(futures) -> Future[list[T]]` (run
        // concurrently)
        self.functions.insert(
            "sleep".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec![],
                bounds: HashMap::new(),
                params: vec![Type::Float],
                param_quals: vec![ParamQual::Shared],
                ret: Type::None,
                throws: vec![],
                is_async: true, returns_ref: false,
            },
        );
        // spawn_local(fut): starts fut on the running event loop; the
        // handle, awaited, gives its result
        self.functions.insert(
            "spawn_local".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec!["T".into()],
                bounds: HashMap::new(),
                params: vec![Type::Future(Box::new(Type::TypeParam("T".into())))],
                param_quals: vec![ParamQual::Own],
                ret: Type::Future(Box::new(Type::TypeParam("T".into()))),
                throws: vec![],
                is_async: false, returns_ref: false,
            },
        );
        self.functions.insert(
            "gather".to_string(),
            FuncSig {
                value_params: vec![],
                type_params: vec!["T".into()],
                bounds: HashMap::new(),
                params: vec![Type::List(Box::new(Type::Future(Box::new(Type::TypeParam("T".into())))))],
                param_quals: vec![ParamQual::Shared],
                ret: Type::List(Box::new(Type::TypeParam("T".into()))),
                throws: vec![],
                is_async: true, returns_ref: false,
            },
        );
        // builtin operator traits (spec/types.md operator table):
        // `trait Add[Rhs]: operator +(self: Self, rhs: Rhs) -> Self`
        for (trait_name, op) in [
            ("Add", OpSig::Add), ("Sub", OpSig::Sub), ("Mul", OpSig::Mul),
            ("Div", OpSig::Div), ("FloorDiv", OpSig::FloorDiv), ("Mod", OpSig::Mod), ("Pow", OpSig::Pow),
            ("BitXor", OpSig::BitXor), ("BitAnd", OpSig::BitAnd),
            ("BitOr", OpSig::BitOr), ("Shl", OpSig::Shl), ("Shr", OpSig::Shr),
        ] {
            self.trait_defs.insert(trait_name.to_string(), HirTrait {
                name: trait_name.to_string(),
                type_params: vec![TypeParam { name: "Rhs".into(), bounds: vec![], default: None }],
                doc: None,
                items: vec![TraitItem::OperatorSig {
                    op,
                    params: vec![
                        Param { kind: ParamKind::SelfRef },
                        Param {
                            kind: ParamKind::Normal {
                                name: "rhs".into(),
                                ty: Some(TypeExpr::Name("Rhs".into())),
                                default: None,
                            },
                        },
                    ],
                    ret: Some(TypeExpr::Name("Self".into())),
                    throws: vec![],
                    span: Span::default(),
                }],
            });
            self.traits.push(trait_name.to_string());
        }
        // the unary operator traits: `trait Neg: operator -(self) -> Self`,
        // `trait BitNot: operator ~(self) -> Self`
        for (trait_name, op) in [("Neg", OpSig::Sub), ("BitNot", OpSig::BitNot)] {
            self.trait_defs.insert(trait_name.to_string(), HirTrait {
                name: trait_name.to_string(),
                type_params: vec![],
                doc: None,
                items: vec![TraitItem::OperatorSig {
                    op,
                    params: vec![Param { kind: ParamKind::SelfRef }],
                    ret: Some(TypeExpr::Name("Self".into())),
                    throws: vec![],
                    span: Span::default(),
                }],
            });
            self.traits.push(trait_name.to_string());
        }
        // constructors
        for (name, kind) in [
            ("list", ConstructorKind::List),
            ("simd", ConstructorKind::Simd),
            ("coop_mat", ConstructorKind::CoopMatZero),
            ("coop_load", ConstructorKind::CoopLoad),
            ("coop_load_t", ConstructorKind::CoopLoad),
            ("coop_store", ConstructorKind::CoopStore),
            ("coop_mul_add", ConstructorKind::CoopMulAdd),
            ("ndarray", ConstructorKind::Array),
            ("dict", ConstructorKind::Dict),
            ("set", ConstructorKind::Set),
            ("int", ConstructorKind::Int),
            ("float", ConstructorKind::Float),
            ("str", ConstructorKind::Str),
            ("char", ConstructorKind::Char),
            ("bool", ConstructorKind::Bool),
            ("type", ConstructorKind::Type),
            ("Some", ConstructorKind::Some),
            ("None", ConstructorKind::None),
            ("Ok", ConstructorKind::Ok),
            ("Err", ConstructorKind::Err),
            ("Arc", ConstructorKind::Arc),
            ("Rc", ConstructorKind::Rc),
            ("Mutex", ConstructorKind::Mutex),
            ("RwLock", ConstructorKind::RwLock),
            ("Channel", ConstructorKind::Channel),
            ("Atomic", ConstructorKind::Atomic),
            ("Option", ConstructorKind::ErrorType),
            ("Result", ConstructorKind::ErrorType),
        ] {
            self.constructors.insert(name.to_string(), kind);
            scope.insert(name.to_string(), Scheme { vars: vec![], ty: Type::Type });
        }
        // the fixed-width conversions: `uint8(x)`, `float32(x)`, ...
        for k in crate::num::ALL {
            self.constructors.insert(k.name().to_string(), ConstructorKind::Num(k));
            scope.insert(k.name().to_string(), Scheme { vars: vec![], ty: Type::Type });
        }
        for err in [
            "IoError", "IndexError", "KeyError", "AssertError", "ValueError",
            "NameError", "TypeError", "AttributeError", "ImportError", "RuntimeError",
            "GpuError",
        ] {
            self.constructors.insert(err.to_string(), ConstructorKind::ErrorType);
            scope.insert(err.to_string(), Scheme { vars: vec![], ty: Type::Type });
        }
        // File (returned by open), range (returned by range(), the `a..b`
        // form) and Iterable[T] (a parameter type: any value whose
        // iteration yields T) are stdlib types
        let natives = crate::stdlib::NATIVE_TYPES.iter().copied();
        for name in ["File", "range", "Iterable", "Iterator", "Conn", "Listener", "Device", "GpuBuffer", "Kernel", "CoopMat"].into_iter().chain(natives) {
            let type_params = match name {
                "Iterable" | "Iterator" | "GpuBuffer" => vec![TypeParam { name: "T".to_string(), bounds: vec![], default: None }],
                // CoopMat[M, N, T, R]: M, N sizes and R the role (A=0, B=1,
                // C=2) are value parameters; T is the element type
                "CoopMat" => vec![
                    TypeParam { name: "M".to_string(), bounds: vec![TypeExpr::Name("int".into())], default: None },
                    TypeParam { name: "N".to_string(), bounds: vec![TypeExpr::Name("int".into())], default: None },
                    TypeParam { name: "T".to_string(), bounds: vec![], default: None },
                    TypeParam { name: "R".to_string(), bounds: vec![TypeExpr::Name("int".into())], default: None },
                ],
                _ => vec![],
            };
            self.classes.insert(
                name.to_string(),
                HirClass {
                    name: name.to_string(),
                    type_params,
                    doc: None,
                    fields: vec![],
                    decorators: vec![],
                    methods: vec![],
                },
            );
        }
        // std.csv, std.re, std.gzip (src/stdlib.rs)
        for f in crate::stdlib::RT_FNS.iter().filter(|f| f.prelude) {
            let t = self.resolve_type(&crate::stdlib::sig_type(f.sig), &[]);
            self.define(f.name, t);
        }
        // the generic prelude functions are also first-class values
        // (defined last: `define` borrows all of self, `scope` is done)
        for name in ["par_map", "spawn_blocking", "block_on"] {
            let sig = self.functions.get(name).unwrap().clone();
            let ft = self.instantiate(
                &fn_value_type(&sig.params, &sig.param_quals, &sig.ret),
                &sig.type_params,
            );
            self.define(name, ft);
        }
    }

    // ----- unification -----

    /// A type through its variable bindings; an unpinned literal's
    /// variable reads as its default (`int` or `float`).
    pub(crate) fn resolve(&self, t: &Type) -> Type {
        let t = self.resolve_raw(t);
        match t {
            Type::Var(id) => match self.lit_vars.get(&id) {
                Some(false) => Type::Int,
                Some(true) => Type::Float,
                None => t,
            },
            t => t,
        }
    }

    /// The literal kind of an unpinned literal's variable (false:
    /// integer, true: float).
    pub(crate) fn unpinned_literal(&self, t: &Type) -> Option<bool> {
        match self.resolve_raw(t) {
            Type::Var(id) => self.lit_vars.get(&id).copied(),
            _ => None,
        }
    }

    /// A fresh variable for a numeric literal.
    pub(crate) fn literal_var(&mut self, is_float: bool) -> Type {
        let v = self.fresh_var();
        if let Type::Var(id) = v {
            self.lit_vars.insert(id, is_float);
        }
        v
    }

    /// Can a literal of the kind take the type? (An integer literal
    /// also takes a float type: `2` as a `float32` is 2.0.)
    fn literal_takes(is_float: bool, t: &Type) -> bool {
        match t {
            Type::Int => !is_float,
            Type::Float => true,
            Type::Num(k) => k.is_float() || !is_float,
            _ => false,
        }
    }

    /// Pin an unpinned literal's variable to a numeric type when the
    /// literal can take it (`x + 1` with `x: uint8`); otherwise leave it.
    pub(crate) fn adapt_literal(&mut self, lit: &Type, other: &Type) {
        if let (Some(is_float), Type::Var(id)) = (self.unpinned_literal(lit), self.resolve_raw(lit)) {
            let o = self.resolve(other);
            if matches!(o, Type::Num(_)) && Self::literal_takes(is_float, &o) {
                self.subst.insert(id, o);
            }
        }
    }

    /// Every integer literal fits the type it took.
    pub(crate) fn check_literal_fits(&mut self) -> CResult<()> {
        for (id, v, span) in std::mem::take(&mut self.int_literals) {
            let t = self.resolve(&Type::Var(id));
            let fits = match &t {
                Type::Int => i64::try_from(v).is_ok(),
                Type::Num(k) if k.is_int() => k.fit(v).is_some(),
                _ => true,
            };
            if !fits {
                return Err(self.err(format!("the literal {} does not fit {}", v, self.fmt(&t)), span));
            }
        }
        Ok(())
    }

    /// A type resolved under its qualifier (`ref T`, `var T`, `own T`).
    pub(crate) fn resolve_unq(&self, t: &Type) -> Type {
        self.resolve(&unwrap_qualifier(&self.resolve(t)))
    }

    /// A type as messages print it (its variables resolved, an unpinned
    /// literal's as `int` or `float`).
    pub(crate) fn fmt(&self, t: &Type) -> String {
        fmt_type(&self.resolve_deep(t))
    }

    pub(crate) fn resolve_raw(&self, t: &Type) -> Type {
        let mut t = t.clone();
        loop {
            match t {
                Type::Var(id) => match self.subst.get(&id) {
                    Some(bound) => t = bound.clone(),
                    None => break,
                },
                _ => break,
            }
        }
        t
    }

    /// Resolve a type through every constructor (the plain `resolve`
    /// only follows a top-level variable).
    pub(crate) fn resolve_deep(&self, t: &Type) -> Type {
        let r = |x: &Type| Box::new(self.resolve_deep(x));
        match self.resolve(t) {
            Type::List(x) => Type::List(r(&x)),
            Type::Simd(x, n) => Type::Simd(r(&x), r(&n)),
            Type::Array(x, n) => Type::Array(r(&x), r(&n)),
            Type::Set(x) => Type::Set(r(&x)),
            Type::Option(x) => Type::Option(r(&x)),
            Type::Task(x) => Type::Task(r(&x)),
            Type::Future(x) => Type::Future(r(&x)),
            Type::Ptr(x) => Type::Ptr(r(&x)),
            Type::Ref(x) => Type::Ref(r(&x)),
            Type::MutRef(x) => Type::MutRef(r(&x)),
            Type::Own(x) => Type::Own(r(&x)),
            Type::Dict(a, b) => Type::Dict(r(&a), r(&b)),
            Type::Result(a, b) => Type::Result(r(&a), r(&b)),
            Type::Variadic(a, b) => Type::Variadic(r(&a), r(&b)),
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(|x| self.resolve_deep(x)).collect()),
            Type::Class(n, args) => Type::Class(n, args.iter().map(|x| self.resolve_deep(x)).collect()),
            Type::Enum(n, args) => Type::Enum(n, args.iter().map(|x| self.resolve_deep(x)).collect()),
            Type::Function(ps, ret) => Type::Function(ps.iter().map(|x| self.resolve_deep(x)).collect(), r(&ret)),
            other => other,
        }
    }

    /// Does the type variable `id` occur in `t` (after resolving)? The
    /// occurs check keeps unification from building cyclic types
    /// (which would make `resolve` loop forever).
    fn occurs(&self, id: u32, t: &Type) -> bool {
        match self.resolve(t) {
            Type::Var(v) => v == id,
            Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x)
            | Type::Ptr(x) | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => self.occurs(id, &x),
            Type::Simd(x, n) | Type::Array(x, n) => self.occurs(id, &x) || self.occurs(id, &n),
            Type::Dict(a, b) | Type::Result(a, b) | Type::Variadic(a, b) => {
                self.occurs(id, &a) || self.occurs(id, &b)
            }
            Type::Tuple(ts) => ts.iter().any(|t| self.occurs(id, t)),
            Type::Class(_, args) | Type::Enum(_, args) => args.iter().any(|t| self.occurs(id, t)),
            Type::Function(ps, r) => ps.iter().any(|t| self.occurs(id, t)) || self.occurs(id, &r),
            _ => false,
        }
    }

    pub(crate) fn unify(&mut self, a: &Type, b: &Type, span: Span) -> CResult<Type> {
        let a = self.resolve_raw(a);
        let b = self.resolve_raw(b);
        match (&a, &b) {
            (Type::Any, _) => Ok(b),
            (_, Type::Any) => Ok(a),
            // a variable unified with itself is a no-op (without this,
            // the binding below would be self-referential and `resolve`
            // would loop forever)
            (Type::Var(x), Type::Var(y)) if x == y => Ok(a),
            // a numeric literal's variable: a plain variable takes it (it
            // stays a literal), another literal's of the same kind joins
            // it, a type it can take pins it
            (Type::Var(x), Type::Var(y)) if self.lit_vars.contains_key(x) || self.lit_vars.contains_key(y) => {
                match (self.lit_vars.get(x).copied(), self.lit_vars.get(y).copied()) {
                    (Some(_), None) => {
                        self.subst.insert(*y, a.clone());
                        Ok(a)
                    }
                    (None, Some(_)) => {
                        self.subst.insert(*x, b.clone());
                        Ok(b)
                    }
                    (Some(fx), Some(fy)) if fx == fy => {
                        self.subst.insert(*y, a.clone());
                        Ok(a)
                    }
                    // (an integer literal where a float is expected takes the
                    // float type: `coerce`, `join`)
                    _ => Err(self.err(
                        format!("type mismatch: expected {}, found {}", self.fmt(&a), self.fmt(&b)),
                        span,
                    )),
                }
            }
            (Type::Var(id), other) | (other, Type::Var(id)) if self.lit_vars.contains_key(id) => {
                let is_float = self.lit_vars[id];
                let other = other.clone();
                // a literal takes a type of its own kind (an integer
                // literal takes a float type where a float is expected:
                // `coerce`, `join`)
                let same_kind = match &other {
                    Type::Int => !is_float,
                    Type::Float => is_float,
                    Type::Num(k) => k.is_float() == is_float,
                    _ => false,
                };
                if same_kind {
                    self.subst.insert(*id, other.clone());
                    Ok(other)
                } else {
                    // as its default type (the messages, `Iterable`)
                    let lit = if is_float { Type::Float } else { Type::Int };
                    if matches!(a, Type::Var(_)) {
                        self.unify(&lit, &other, span)
                    } else {
                        self.unify(&other, &lit, span)
                    }
                }
            }
            (Type::Var(id), _) => {
                if self.occurs(*id, &b) {
                    return Err(self.err(
                        format!("infinite type: the type variable occurs in its own binding"),
                        span,
                    ));
                }
                self.subst.insert(*id, b.clone());
                Ok(b)
            }
            (_, Type::Var(id)) => {
                if self.occurs(*id, &a) {
                    return Err(self.err(
                        format!("infinite type: the type variable occurs in its own binding"),
                        span,
                    ));
                }
                self.subst.insert(*id, a.clone());
                Ok(a)
            }
            (Type::Num(x), Type::Num(y)) if x == y => Ok(a),
            (Type::Const(x), Type::Const(y)) if x == y => Ok(a),
            (Type::Int, Type::Int) | (Type::Float, Type::Float) | (Type::Bool, Type::Bool)
            | (Type::Str, Type::Str) | (Type::Char, Type::Char) | (Type::None, Type::None)
            | (Type::Type, Type::Type) | (Type::Never, Type::Never) => Ok(a),
            (Type::List(x), Type::List(y)) => {
                self.unify(x, y, span)?;
                Ok(Type::List(x.clone()))
            }
            (Type::Simd(x, n), Type::Simd(y, m)) => {
                self.unify(x, y, span)?;
                self.unify(n, m, span)?;
                Ok(Type::Simd(x.clone(), n.clone()))
            }
            (Type::Array(x, n), Type::Array(y, m)) => {
                self.unify(x, y, span)?;
                self.unify(n, m, span)?;
                Ok(Type::Array(x.clone(), n.clone()))
            }
            (Type::Set(x), Type::Set(y)) => {
                self.unify(x, y, span)?;
                Ok(Type::Set(x.clone()))
            }
            (Type::Dict(x1, y1), Type::Dict(x2, y2)) => {
                self.unify(x1, x2, span)?;
                self.unify(y1, y2, span)?;
                Ok(Type::Dict(x1.clone(), y1.clone()))
            }
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys.iter()) {
                    self.unify(x, y, span)?;
                }
                Ok(Type::Tuple(xs.clone()))
            }
            // `Iterable[T]` accepts any value whose iteration yields T
            (Type::Class(n, args), other) | (other, Type::Class(n, args))
                if n == "Iterable" && !matches!(other, Type::Class(m, _) if m == "Iterable") =>
            {
                let other = other.clone();
                let iterable = Type::Class(n.clone(), args.clone());
                let want = args.first().cloned().unwrap_or(Type::Any);
                let elem = self.iter_elem(&other, span).map_err(|_| {
                    self.err(format!("expected {}, found {} (not iterable)", self.fmt(&iterable), self.fmt(&other)), span)
                })?;
                self.unify(&want, &elem, span)?;
                self.iter_quiet(&other, span)?;
                Ok(other)
            }
            (Type::Class(n1, a1), Type::Class(n2, a2)) if n1 == n2 && a1.len() == a2.len() => {
                for (x, y) in a1.iter().zip(a2.iter()) {
                    self.unify(x, y, span)?;
                }
                Ok(Type::Class(n1.clone(), a1.clone()))
            }
            (Type::Enum(n1, a1), Type::Enum(n2, a2)) if n1 == n2 && a1.len() == a2.len() => {
                for (x, y) in a1.iter().zip(a2.iter()) {
                    self.unify(x, y, span)?;
                }
                Ok(Type::Enum(n1.clone(), a1.clone()))
            }
            (Type::Option(x), Type::Option(y)) => {
                self.unify(x, y, span)?;
                Ok(Type::Option(x.clone()))
            }
            (Type::Result(x1, y1), Type::Result(x2, y2)) => {
                self.unify(x1, x2, span)?;
                self.unify(y1, y2, span)?;
                Ok(Type::Result(x1.clone(), y1.clone()))
            }
            (Type::Function(p1, r1), Type::Function(p2, r2)) if p1.len() == p2.len() => {
                // a parameter's mode is part of the type (`fn(var Ctr) ->
                // int`); a type variable stands for a plain type
                let mut modes_differ = false;
                for (x, y) in p1.iter().zip(p2.iter()) {
                    let (x, y) = (self.resolve_raw(x), self.resolve_raw(y));
                    modes_differ |= param_mode(&x) != param_mode(&y);
                    self.unify(&unwrap_qualifier(&x), &unwrap_qualifier(&y), span)?;
                }
                if modes_differ {
                    // (the types unified first: the message shows them)
                    let _ = self.unify(r1, r2, span);
                    return Err(self.err(
                        format!(
                            "type mismatch: expected {}, found {}: a parameter's mode (`var`, `own`) is part of a function's type, and this function's type is `{}`",
                            self.fmt(&a),
                            self.fmt(&b),
                            self.fmt(&b)
                        ),
                        span,
                    ));
                }
                self.unify(r1, r2, span)?;
                Ok(Type::Function(p1.clone(), r1.clone()))
            }
            (Type::Task(x), Type::Task(y)) => {
                self.unify(x, y, span)?;
                Ok(Type::Task(x.clone()))
            }
            (Type::Future(x), Type::Future(y)) => {
                self.unify(x, y, span)?;
                Ok(Type::Future(x.clone()))
            }
            (Type::Error(n1), Type::Error(n2)) if n1 == n2 => Ok(a),
            (Type::TypeParam(n1), Type::TypeParam(n2)) if n1 == n2 => Ok(a),
            (Type::Ref(x), Type::Ref(y)) | (Type::MutRef(x), Type::MutRef(y)) | (Type::Own(x), Type::Own(y)) => {
                self.unify(x, y, span)?;
                Ok(a)
            }
            (Type::Ptr(x), Type::Ptr(y)) => {
                self.unify(x, y, span)?;
                Ok(a)
            }
            _ => Err(self.err(
                format!("type mismatch: expected {}, found {}", self.fmt(&a), self.fmt(&b)),
                span,
            )),
        }
    }

    /// Does a value of type `from` widen to `to`: an `int` where a
    /// `float` is expected, inside a collection's elements too? (The
    /// fixed-width kinds convert explicitly; an integer literal takes a
    /// float type by unification.)
    pub(crate) fn needs_widen(&self, to: &Type, from: &Type) -> bool {
        match (self.resolve(to), self.resolve(from)) {
            (Type::Float, Type::Int) => true,
            (Type::List(a), Type::List(b)) | (Type::Set(a), Type::Set(b)) => self.needs_widen(&a, &b),
            (Type::Dict(_, a), Type::Dict(_, b)) => self.needs_widen(&a, &b),
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                xs.iter().zip(ys.iter()).any(|(x, y)| self.needs_widen(x, y))
            }
            _ => false,
        }
    }

    /// The expression `e` of type `from` where a value of type `to` is
    /// expected (an assignment, an argument, a return, an element): an
    /// int widens to a float, otherwise the types unify.
    pub(crate) fn coerce(&mut self, to: &Type, e: &HirExpr, from: &Type, span: Span) -> CResult<Type> {
        if self.pin_literal_to_float(to, e, from) {
            return Ok(to.clone());
        }
        if self.needs_widen(to, from) && self.widen_expr(to, e, from)? {
            return Ok(to.clone());
        }
        self.unify(to, from, span).map_err(|mut err| {
            if let Some(shown) = self.method_value(e, from) {
                err.message.push_str(&format!("\n  help: `{}` is a method: call it, `{}()`", shown, shown));
            }
            err
        })
    }

    /// `e` (of type `t`) is a method taken without its call (`b.shape`,
    /// where `shape` is a method and not a field): the text naming it.
    pub(crate) fn method_value(&self, e: &HirExpr, t: &Type) -> Option<String> {
        let HirExprKind::Attr { value, name } = &e.kind else { return None };
        if !matches!(self.resolve(t), Type::Function(..)) {
            return None;
        }
        // a field holding a function is a value, not a method
        let mut recv = self.expr_types.get(value).map(|t| self.resolve_unq(t))?;
        loop {
            if let Type::Class(c, _) = &recv {
                if self.classes.get(c).is_some_and(|d| d.fields.iter().any(|f| &f.name == name)) {
                    return None;
                }
            }
            match crate::check::sigs::sync_deref(&recv) {
                Some((inner, _)) => recv = self.resolve_unq(&inner),
                None => break,
            }
        }
        Some(match &value.kind {
            HirExprKind::Name(n) => format!("{}.{}", n, name),
            _ => format!("….{}", name),
        })
    }

    /// A method taken without its call where a value is expected (an
    /// argument of `len`, `print`, `type`, `format`; an f-string's
    /// `{...}`): an error naming the missing `()`.
    pub(crate) fn refuse_method_value(&self, e: &HirExpr, t: &Type) -> CResult<()> {
        match self.method_value(e, t) {
            Some(shown) => Err(self.err(
                format!("`{}` is a method, not a value: call it, `{}()`", shown, shown),
                e.span,
            )),
            None => Ok(()),
        }
    }

    /// The common type of several expressions (a collection literal's
    /// elements, a conditional's branches, `max(a, b)`'s arguments): a
    /// float when ints and floats mix, each int widened.
    /// A mismatch is reported at each item's span (`item_spans`), or at
    /// `span`.
    pub(crate) fn join(&mut self, items: &[(&HirExpr, Type)], span: Span, item_spans: bool) -> CResult<Type> {
        let mut acc = self.fresh_var();
        for (e, t) in items {
            acc = if self.needs_widen(t, &acc) {
                t.clone()
            } else if self.needs_widen(&acc, t) {
                acc
            } else {
                self.unify(&acc, t, if item_spans { e.span } else { span })?
            };
        }
        for (e, t) in items {
            if self.needs_widen(&acc, t) {
                self.coerce(&acc, e, t, span)?;
            }
        }
        Ok(acc)
    }

    /// Widen the int parts of `e` (of type `from`) to the floats of `to`:
    /// the expression itself, or the elements of a collection literal or
    /// the branches of a conditional (false when `e` has no such shape).
    pub(crate) fn widen_expr(&mut self, to: &Type, e: &HirExpr, from: &Type) -> CResult<bool> {
        if self.pin_literal_to_float(to, e, from) {
            return Ok(true);
        }
        if matches!((self.resolve(to), self.resolve(from)), (Type::Float, Type::Int)) {
            self.reject_truncating(e)?;
            self.expr_types.widen(e);
            return Ok(true);
        }
        let recorded = |c: &Self, x: &HirExpr| c.expr_types.recorded(x).unwrap_or(Type::Any);
        match (&e.kind, self.resolve(to)) {
            (HirExprKind::List(xs), Type::List(t)) | (HirExprKind::Set(xs), Type::Set(t)) => {
                for x in xs {
                    let xt = recorded(self, x);
                    self.coerce(&t, x, &xt, x.span)?;
                }
            }
            (HirExprKind::Dict(entries), Type::Dict(kt, vt)) => {
                for (k, v) in entries {
                    let ktt = recorded(self, k);
                    self.unify(&kt, &ktt, k.span)?;
                    let vtt = recorded(self, v);
                    self.coerce(&vt, v, &vtt, v.span)?;
                }
            }
            (HirExprKind::Tuple(xs), Type::Tuple(ts)) if xs.len() == ts.len() => {
                for (x, t) in xs.iter().zip(ts.iter()) {
                    let xt = recorded(self, x);
                    self.coerce(t, x, &xt, x.span)?;
                }
            }
            (HirExprKind::Cond { body, orelse, .. }, _) => {
                for x in [body, orelse] {
                    let xt = recorded(self, x);
                    self.coerce(to, x, &xt, x.span)?;
                }
            }
            _ => return Ok(false),
        }
        self.expr_types.retype(e, to);
        Ok(true)
    }

    /// An integer literal (or literal arithmetic: `-1`, `2 / 3`) where a
    /// float type is expected is a float of that type (`var f: float = 2`
    /// is 2.0; `2 / 3` divides as floats). A name bound to a literal
    /// keeps its integer type, and widens as any int does.
    fn pin_literal_to_float(&mut self, to: &Type, e: &HirExpr, from: &Type) -> bool {
        if self.unpinned_literal(from) != Some(false) || !int_literal_expr(e) {
            return false;
        }
        let float = match self.resolve(to) {
            Type::Float => true,
            Type::Num(k) => k.is_float(),
            _ => false,
        };
        if let (true, Type::Var(id)) = (float, self.resolve_raw(from)) {
            let target = self.resolve_raw(to);
            if target != Type::Var(id) {
                self.subst.insert(id, target);
                return true;
            }
        }
        false
    }

    /// An integer `/` or `%` whose result a float context would widen is
    /// an error: Python's `/` divides as floats, so `float(a) / b` says
    /// which division is meant. The integer arithmetic around it carries
    /// it (`a / b + 1` widened).
    pub(crate) fn reject_truncating(&self, e: &HirExpr) -> CResult<()> {
        match &e.kind {
            HirExprKind::BinOp { op, l, r } => {
                let msg = match op {
                    BinOp::Div => Some("integer `/` truncates: write `float(a) / b`"),
                    BinOp::FloorDiv => Some("integer `//` is an integer quotient: write `float(a) // b`"),
                    BinOp::Mod => Some("integer `%` is an integer remainder: write `float(a) % b`"),
                    _ => None,
                };
                if let Some(m) = msg {
                    return Err(self.err(m, e.span));
                }
                if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Pow) {
                    self.reject_truncating(l)?;
                    self.reject_truncating(r)?;
                }
                Ok(())
            }
            HirExprKind::UnaryOp { e: x, .. } => self.reject_truncating(x),
            _ => Ok(()),
        }
    }

    /// Instantiate a generic type: replace type params with fresh variables.
    pub(crate) fn instantiate(&mut self, t: &Type, type_params: &[String]) -> Type {
        if type_params.is_empty() {
            return t.clone();
        }
        let mapping: HashMap<String, Type> = type_params
            .iter()
            .map(|n| (n.clone(), self.fresh_var()))
            .collect();
        self.substitute(t, &mapping)
    }

    pub(crate) fn substitute(&self, t: &Type, mapping: &HashMap<String, Type>) -> Type {
        match t {
            Type::TypeParam(n) => mapping.get(n).cloned().unwrap_or_else(|| t.clone()),
            Type::List(x) => Type::List(Box::new(self.substitute(x, mapping))),
            Type::Simd(x, n) => Type::Simd(Box::new(self.substitute(x, mapping)), Box::new(self.substitute(n, mapping))),
            Type::Array(x, n) => Type::Array(Box::new(self.substitute(x, mapping)), Box::new(self.substitute(n, mapping))),
            Type::Dict(a, b) => Type::Dict(
                Box::new(self.substitute(a, mapping)),
                Box::new(self.substitute(b, mapping)),
            ),
            Type::Set(x) => Type::Set(Box::new(self.substitute(x, mapping))),
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(|t| self.substitute(t, mapping)).collect()),
            Type::Class(n, args) => {
                Type::Class(n.clone(), args.iter().map(|t| self.substitute(t, mapping)).collect())
            }
            Type::Enum(n, args) => {
                Type::Enum(n.clone(), args.iter().map(|t| self.substitute(t, mapping)).collect())
            }
            Type::Option(x) => Type::Option(Box::new(self.substitute(x, mapping))),
            Type::Result(a, b) => Type::Result(
                Box::new(self.substitute(a, mapping)),
                Box::new(self.substitute(b, mapping)),
            ),
            Type::Function(ps, r) => Type::Function(
                ps.iter().map(|t| self.substitute(t, mapping)).collect(),
                Box::new(self.substitute(r, mapping)),
            ),
            Type::Task(x) => Type::Task(Box::new(self.substitute(x, mapping))),
            Type::Future(x) => Type::Future(Box::new(self.substitute(x, mapping))),
            Type::Ptr(x) => Type::Ptr(Box::new(self.substitute(x, mapping))),
            Type::Ref(x) => Type::Ref(Box::new(self.substitute(x, mapping))),
            Type::MutRef(x) => Type::MutRef(Box::new(self.substitute(x, mapping))),
            Type::Own(x) => Type::Own(Box::new(self.substitute(x, mapping))),
            other => other.clone(),
        }
    }

    // ----- trait bounds -----

    /// Does a (resolved) type satisfy a trait bound? Builtin types satisfy
    /// the builtin operator/capability traits per the spec's operator
    /// table; classes/enums satisfy a trait via an impl (or a decorator
    /// for `Copy`/`Clone`).
    pub(crate) fn type_satisfies_bound(&self, t: &Type, trait_name: &str) -> bool {
        // Copy implies Clone (the clone of a Copy value is the value)
        if trait_name == "Clone" && self.type_satisfies_bound(t, "Copy") {
            return true;
        }
        // Default: the builtins' empty or zero value, a tuple's of its
        // elements; a class or enum by its impl
        if trait_name == "Default" {
            match self.resolve(t) {
                Type::Int | Type::Float | Type::Num(_) | Type::Bool | Type::Str | Type::Char => return true,
                Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Option(_) => return true,
                Type::Tuple(ts) => return ts.iter().all(|t| self.type_satisfies_bound(t, "Default")),
                _ => {}
            }
        }
        if trait_name == "Copy" && self.is_layout(t) {
            return true;
        }
        match self.resolve(t) {
            Type::Any | Type::Var(_) => true, // unknown: defer
            Type::Int if trait_name == "BitNot" => true,
            Type::Num(k) => match trait_name {
                "Add" | "Sub" | "Mul" | "Div" | "FloorDiv" | "Mod" | "Pow" | "Eq" | "Ord" | "Display" | "Copy" | "Clone" | "Hash" => true,
                "Neg" => k.is_signed(),
                "BitXor" | "BitAnd" | "BitOr" | "Shl" | "Shr" | "BitNot" => k.is_int(),
                _ => false,
            },
            Type::Int | Type::Float => matches!(
                trait_name,
                "Add" | "Sub" | "Mul" | "Div" | "FloorDiv" | "Mod" | "Pow" | "BitXor" | "BitAnd" | "BitOr"
                    | "Shl" | "Shr" | "Eq" | "Ord" | "Display" | "Copy" | "Clone" | "Hash" | "Neg"
            ),
            Type::Str => matches!(
                trait_name,
                "Add" | "Eq" | "Ord" | "Display" | "Copy" | "Clone" | "Hash"
            ),
            Type::Bool | Type::Char => {
                matches!(trait_name, "Eq" | "Ord" | "Display" | "Copy" | "Clone" | "Hash")
            }
            Type::List(_) => matches!(trait_name, "Add" | "Eq" | "Display" | "Clone" | "Index"),
            Type::Simd(..) => matches!(trait_name, "Add" | "Sub" | "Mul" | "Div" | "Neg" | "Eq" | "Display" | "Copy" | "Clone" | "Index"),
            Type::Array(..) => matches!(trait_name, "Add" | "Sub" | "Mul" | "Div" | "Mod" | "Neg" | "Eq" | "Display" | "Clone" | "Index"),
            Type::Ptr(_) => matches!(trait_name, "Eq" | "Display" | "Copy" | "Clone"),
            Type::Dict(_, _) => matches!(trait_name, "Eq" | "Display" | "Clone" | "Index"),
            // a tuple is ordered element by element (the first that
            // differs decides) and hashed from its elements, when every
            // element is
            Type::Tuple(ts) => match trait_name {
                "Eq" | "Display" | "Clone" | "Index" => true,
                "Ord" | "Hash" => ts.iter().all(|t| self.type_satisfies_bound(t, trait_name)),
                _ => false,
            },
            Type::Set(_) => matches!(trait_name, "Eq" | "Display" | "Clone"),
            // function values are immutable: sharing one is copying it
            Type::Function(..) => matches!(trait_name, "Copy" | "Clone" | "Display"),
            Type::Option(x) => match trait_name {
                "Eq" | "Clone" | "Copy" | "Hash" => self.type_satisfies_bound(&x, trait_name),
                "Display" => true,
                _ => false,
            },
            Type::Result(x, y) => match trait_name {
                "Clone" | "Copy" => self.type_satisfies_bound(&x, trait_name) && self.type_satisfies_bound(&y, trait_name),
                "Display" => true,
                _ => false,
            },
            Type::Error(_) => trait_name == "Error" || trait_name == "Display",
            // a range is an immutable (start, stop, step): equal and
            // hashed as the sequence it denotes
            Type::Class(n, _) if n == "range" => {
                matches!(trait_name, "Eq" | "Display" | "Copy" | "Clone" | "Hash")
            }
            Type::Class(n, _) | Type::Enum(n, _) => {
                if trait_name == "Display" {
                    return true; // v1: every type is Display
                }
                if let Some(def) = self.classes.get(n.as_str()) {
                    if trait_name == "Copy" && def.decorators.iter().any(|d| d.name == "copy") {
                        return true;
                    }
                    if trait_name == "Clone" && def.decorators.iter().any(|d| d.name == "clone") {
                        return true;
                    }
                }
                // an enum is Clone when every payload is (a deep copy, as
                // an Option's or a Result's)
                if trait_name == "Clone" {
                    if let Some(def) = self.enums.get(n.as_str()) {
                        if self.clone_visiting.borrow().contains(&n) {
                            return true;
                        }
                        self.clone_visiting.borrow_mut().push(n.clone());
                        let tps: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                        let args = match self.resolve(t) {
                            Type::Enum(_, a) => a,
                            _ => vec![],
                        };
                        let mapping: HashMap<String, Type> = tps.iter().cloned().zip(args.into_iter()).collect();
                        let ok = def.variants.iter().all(|v| {
                            v.payload.iter().all(|p| {
                                let pt = self.resolve_type(p, &tps);
                                let pt = self.substitute(&pt, &mapping);
                                matches!(pt, Type::TypeParam(_)) || self.type_satisfies_bound(&pt, "Clone")
                            })
                        });
                        self.clone_visiting.borrow_mut().pop();
                        if ok {
                            return true;
                        }
                    }
                }
                self.trait_impls.contains_key(&(trait_name.to_string(), n.clone()))
            }
            // a type parameter of the function being checked: its bounds
            Type::TypeParam(p) => self.current_bounds.get(&p).is_some_and(|bs| bs.iter().any(|(n, _)| n == trait_name)),
            _ => false,
        }
    }

    /// Is a type usable as a dict key / set element (`Hash + Eq`)?
    /// Tuples are hashable if all their elements are.
    pub(crate) fn key_is_hashable(&self, k: &Type) -> bool {
        match self.resolve(k) {
            Type::Tuple(ts) => ts.iter().all(|t| self.key_is_hashable(t)),
            other => {
                self.type_satisfies_bound(&other, "Hash")
                    && self.type_satisfies_bound(&other, "Eq")
            }
        }
    }

    /// Validate a resolved type: dict/set keys must be `Hash + Eq`
    /// (spec/stdlib.md). Recurses into compound types.
    /// A declared result: a type, or `Never`.
    pub(crate) fn validate_ret(&self, t: &Type, span: Span) -> CResult<()> {
        if matches!(t, Type::Never) { Ok(()) } else { self.validate_type(t, span) }
    }

    pub(crate) fn validate_type(&self, t: &Type, span: Span) -> CResult<()> {
        // a class's type arguments: as many as its parameters (when given),
        // an integer for a value parameter, a type for a type parameter
        if let Type::Class(n, args) = self.resolve(t) {
            if let Some(def) = self.classes.get(&n) {
                if !args.is_empty() && args.len() != def.type_params.len() {
                    return Err(self.err(
                        format!("`{}` takes {} type argument(s), given {}", n, def.type_params.len(), args.len()),
                        span,
                    ));
                }
                let (_, values) = self.split_value_params(&def.type_params);
                for (tp, a) in def.type_params.iter().zip(&args) {
                    let is_value = values.iter().any(|(v, _)| v == &tp.name);
                    match (is_value, self.resolve(a)) {
                        (true, Type::Const(_) | Type::TypeParam(_) | Type::Var(_)) => {}
                        (true, other) => {
                            return Err(self.err(
                                format!("`{}` of `{}` is a value: give an integer, not {}", tp.name, n, self.fmt(&other)),
                                span,
                            ))
                        }
                        (false, Type::Const(v)) => {
                            return Err(self.err(format!("`{}` of `{}` is a type: give a type, not {}", tp.name, n, v), span))
                        }
                        _ => {}
                    }
                }
            }
        }
        // ndarray[T, N]: elements of a number type, a rank of 1 or more
        if let Type::Array(elem, n) = self.resolve(t) {
            match self.resolve(&elem) {
                Type::Int | Type::Float | Type::Num(_) | Type::Var(_) | Type::TypeParam(_) => {}
                other => return Err(self.err(format!("ndarray elements are numbers (int, float, the fixed widths), not {}", self.fmt(&other)), span)),
            }
            if let Type::Const(n) = self.resolve(&n) {
                if !(1..=32).contains(&n) {
                    return Err(self.err(format!("an ndarray has 1 to 32 dimensions, not {}", n), span));
                }
            }
        }
        // simd[T, N]: lanes of a number type, a power-of-two count
        if let Type::Simd(lane, n) = self.resolve(t) {
            match self.resolve(&lane) {
                Type::Int | Type::Float | Type::Var(_) | Type::TypeParam(_) => {}
                Type::Num(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16) => {}
                other => return Err(self.err(format!("simd lanes are numbers (int, float, the fixed widths but float16 and bfloat16), not {}", self.fmt(&other)), span)),
            }
            if let Type::Const(n) = self.resolve(&n) {
                if !(1..=64).contains(&n) || n & (n - 1) != 0 {
                    return Err(self.err(format!("a simd has 1, 2, 4, .. 64 lanes, not {}", n), span));
                }
            }
        }
        // CoopMat[M, N, T, Role], inside a @kernel body only: a square
        // 8x8 or 16x16 of float16 or float32 (the shapes naga's WGSL spells;
        // the device validates what it supports and a miss is a GpuError)
        if let Type::Class(n, args) = self.resolve(t) {
            if n == "CoopMat" {
                if self.in_kernel == 0 {
                    return Err(self.err("a CoopMat is only allowed inside a @kernel body".to_string(), span));
                }
                if args.len() == 4 {
                    let (m, n_, elem, role) = (&args[0], &args[1], &args[2], &args[3]);
                    match (self.resolve(m), self.resolve(n_)) {
                        (Type::Const(a), Type::Const(b)) if a == b && (a == 8 || a == 16) => {}
                        (Type::Const(a), Type::Const(b)) => {
                            return Err(self.err(format!("a CoopMat is square 8x8 or 16x16, not {}x{}", a, b), span))
                        }
                        _ => {}
                    }
                    match self.resolve(&elem) {
                        Type::Num(k) if matches!(k, crate::num::Num::F16 | crate::num::Num::F32) => {}
                        Type::Var(_) | Type::TypeParam(_) => {}
                        other => {
                            return Err(self.err(format!("a CoopMat's elements are float16 or float32, not {}", self.fmt(&other)), span))
                        }
                    }
                    if let Type::Const(r) = self.resolve(&role) {
                        if !(0..=2).contains(&r) {
                            return Err(self.err("a CoopMat's Role is A, B or C".to_string(), span));
                        }
                    }
                }
            }
        }
        match self.resolve(t) {
            Type::Dict(k, v) => {
                // a type parameter's bounds are checked where it is given
                if !matches!(self.resolve(&k), Type::TypeParam(_)) && !self.key_is_hashable(&k) {
                    return Err(self.err(
                        format!(
                            "dict key type {} is not `Hash + Eq`: dict keys must be hashable",
                            self.fmt(&k)
                        ),
                        span,
                    ));
                }
                self.validate_type(&k, span)?;
                self.validate_type(&v, span)?;
            }
            Type::Set(k) => {
                // a type parameter's bounds are checked where it is given
                if !matches!(self.resolve(&k), Type::TypeParam(_)) && !self.key_is_hashable(&k) {
                    return Err(self.err(
                        format!(
                            "set element type {} is not `Hash + Eq`: set elements must be hashable",
                            self.fmt(&k)
                        ),
                        span,
                    ));
                }
                self.validate_type(&k, span)?;
            }
            // a pointer to a `@c_layout` class
            Type::Ptr(x) if matches!(self.resolve(&x), Type::Class(n, _) if self.is_layout_class(&n)) => {}
            Type::List(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) | Type::Ptr(x)
            | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => self.validate_type(&x, span)?,
            Type::Tuple(ts) => {
                for t in &ts {
                    self.validate_type(t, span)?;
                }
            }
            Type::Class(n, _) if self.is_layout_class(&n) => {
                return Err(self.err(
                    format!("`{0}` is a `@c_layout` class: memory, reached through a `ptr[{0}]`, that no variable, parameter or container holds", n),
                    span,
                ));
            }
            Type::Class(_, args) | Type::Enum(_, args) => {
                for a in &args {
                    self.validate_type(a, span)?;
                }
            }
            Type::Result(a, b) => {
                self.validate_type(&a, span)?;
                self.validate_type(&b, span)?;
            }
            Type::Function(ps, r) => {
                for p in &ps {
                    self.validate_type(p, span)?;
                }
                self.validate_type(&r, span)?;
            }
            Type::Never => {
                return Err(self.err(
                    "`Never` is the result of a function that does not return (`def stop() -> Never`): it has no value, so no variable, parameter, container or function type names it".to_string(),
                    span,
                ))
            }
            // an unknown name resolves to an opaque error type; only the
            // builtin error types are names a type expression may use
            Type::Error(n) if !crate::ast::is_builtin_error_type(n.as_str()) => {
                let help = if n == crate::c_layout::ARRAY { "\n  help: `array[T, N]` is the type of a `@c_layout` class's field; a value is a `list[T]` or an `ndarray[T, N]`" } else { "" };
                return Err(self.err(format!("unknown type `{}`{}", n, help), span));
            }
            _ => {}
        }
        Ok(())
    }

    /// The methods of the trait `bname` that `t`'s class or enum implements
    /// raise no error the trait does not declare: generic code calls them
    /// through the bound, and knows the trait's alone.
    pub(crate) fn check_impl_throws(&self, t: &Type, bname: &str, span: Span) -> CResult<()> {
        let (Type::Class(n, _) | Type::Enum(n, _)) = self.resolve(t) else { return Ok(()) };
        // (a trait of the language without a declaration here, `Default`,
        // declares no error)
        let (tps, items): (Vec<String>, &[crate::ast::TraitItem]) = match self.trait_defs.get(bname) {
            Some(d) => (d.type_params.iter().map(|p| p.name.clone()).collect(), &d.items),
            None => (Vec::new(), &[]),
        };
        let mut impls: Vec<(&str, &[Type])> =
            self.trait_impls.get(&(bname.to_string(), n.clone())).into_iter().flatten().map(|(m, s)| (m.as_str(), &s.throws[..])).collect();
        // its static functions, module-level ones named `C.make`
        let statics = items.iter().filter_map(|i| match i {
            crate::ast::TraitItem::FuncSig { name, .. } => Some(name.as_str()),
            _ => None,
        });
        for s in statics.chain((bname == "Default").then_some("default")) {
            if let Some(f) = self.functions.get(&format!("{}.{}", n, s)) {
                impls.push((s, &f.throws[..]));
            }
        }
        impls.sort_by_key(|(m, _)| *m);
        for (name, raised) in impls {
            let throws = items.iter().find_map(|i| match i {
                crate::ast::TraitItem::FuncSig { name: x, throws, .. } if x.as_str() == name => Some(throws),
                crate::ast::TraitItem::OperatorSig { op, throws, .. } if op_symbol(*op) == name => Some(throws),
                _ => None,
            });
            let what = if name.starts_with(|c: char| c.is_alphabetic() || c == '_') { "method" } else { "operator" };
            let declared: Vec<Type> = throws.into_iter().flatten().map(|e| self.resolve_type(e, &tps)).collect();
            if declared.iter().any(|d| matches!(d, Type::TypeParam(_))) {
                continue;
            }
            for e in raised {
                if !declared.iter().any(|d| self.resolve(d) == self.resolve(e)) {
                    return Err(self.err(
                        format!(
                            "type {} does not satisfy the bound `{}` here: its {} `{}` can raise `{}`, which the trait does not declare\n  help: generic code calls it through `{}`: declare the error in the trait, or handle it in the method",
                            self.fmt(t),
                            bname,
                            what,
                            name,
                            self.fmt(e),
                            bname
                        ),
                        span,
                    ));
                }
            }
        }
        Ok(())
    }

    /// The comparison the library makes of two `t`s (an equality of
    /// containers, a search: `Eq`; a sort: `Ord`) raises nothing: the
    /// classes in `t` whose own comparison declares `throws` are compared
    /// by the program's operators alone.
    pub(crate) fn check_quiet_compare(&self, t: &Type, bname: &str, span: Span) -> CResult<()> {
        match self.resolve_unq(t) {
            Type::List(x) | Type::Set(x) | Type::Option(x) => self.check_quiet_compare(&x, bname, span),
            Type::Dict(k, v) | Type::Result(k, v) => {
                self.check_quiet_compare(&k, bname, span)?;
                self.check_quiet_compare(&v, bname, span)
            }
            Type::Tuple(ts) => ts.iter().try_for_each(|x| self.check_quiet_compare(x, bname, span)),
            Type::Class(n, _) | Type::Enum(n, _) => {
                let raised = self.trait_impls.get(&(bname.to_string(), n.clone())).and_then(|ms| ms.values().find_map(|s| s.throws.first()));
                match raised {
                    Some(e) => Err(self.err(
                        format!(
                            "a {} is compared here by the library, and its `{}` can raise `{}`: compare the values one by one, where the error is caught or declared",
                            n,
                            bname,
                            self.fmt(e)
                        ),
                        span,
                    )),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    /// Check the trait bounds of a generic call against the instantiated
    /// type arguments (mapping: type param name → fresh var).
    pub(crate) fn check_bounds(
        &mut self,
        bounds: &HashMap<String, Bounds>,
        mapping: &HashMap<String, Type>,
        span: Span,
    ) -> CResult<()> {
        for (tp, bs) in bounds {
            if let Some(t) = mapping.get(tp) {
                let t = self.resolve(t);
                for (bname, _) in bs {
                    // a type argument only the call's result gives
                    // (`var d: D = zero()`): checked at the block's end
                    if matches!(t, Type::Var(_)) {
                        self.late_bounds.push((t.clone(), format!("{}: {}", tp, bname), span));
                        continue;
                    }
                    if !self.type_satisfies_bound(&t, bname) {
                        return Err(self.err(
                            format!(
                                "type {} does not satisfy the bound `{}: {}`",
                                self.fmt(&t),
                                tp,
                                bname
                            ),
                            span,
                        ));
                    }
                    self.check_impl_throws(&t, bname, span)?;
                }
            }
        }
        Ok(())
    }

    // ----- type expressions -----

    pub(crate) fn resolve_type(&self, t: &TypeExpr, type_params: &[String]) -> Type {
        match t {
            // the constraints are for frameworks: the checker sees the base
            TypeExpr::Constrained { base, .. } => self.resolve_type(base, type_params),
            TypeExpr::Const(v) => Type::Const(*v),
            // (a constant expression is a layout's: check/layout.rs)
            TypeExpr::Expr(e) => Type::Error(const_text(e)),
            TypeExpr::Name(n) => {
                if type_params.iter().any(|p| p == n) {
                    Type::TypeParam(n.clone())
                } else {
                    match n.as_str() {
                        "int" | "int64" => Type::Int,
                        "float" | "float64" => Type::Float,
                        "bool" => Type::Bool,
                        "str" => Type::Str,
                        "char" => Type::Char,
                        "none" => Type::None,
                        "type" => Type::Type,
                        // std.sync's
                        "Atomic" => Type::Class("Atomic".into(), vec![]),
                        w if crate::num::Num::from_name(w).is_some() => Type::Num(crate::num::Num::from_name(w).unwrap()),
                        "Never" if !self.classes.contains_key(n) && !self.enums.contains_key(n) => Type::Never,
                        _ => {
                            if self.classes.contains_key(n) {
                                Type::Class(n.clone(), self.with_type_defaults(n, vec![]))
                            } else if self.enums.contains_key(n) {
                                Type::Enum(n.clone(), self.with_type_defaults(n, vec![]))
                            } else {
                                Type::Error(n.clone())
                            }
                        }
                    }
                }
            }
            TypeExpr::Generic { name, args } => {
                let resolved: Vec<Type> = args.iter().map(|a| self.resolve_type(a, type_params)).collect();
                match name.as_str() {
                    "list" => Type::List(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    "simd" => {
                        let mut it = resolved.into_iter();
                        Type::Simd(Box::new(it.next().unwrap_or(Type::Any)), Box::new(it.next().unwrap_or(Type::Any)))
                    }
                    "ndarray" => {
                        let mut it = resolved.into_iter();
                        Type::Array(Box::new(it.next().unwrap_or(Type::Any)), Box::new(it.next().unwrap_or(Type::Any)))
                    }
                    "dict" => {
                        let mut it = resolved.into_iter();
                        Type::Dict(
                            Box::new(it.next().unwrap_or(Type::Any)),
                            Box::new(it.next().unwrap_or(Type::Any)),
                        )
                    }
                    "set" => Type::Set(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    // CoopMat[M, N, T, Role]: M, N compile-time sizes, T the
                    // element type, Role A / B / C (matrix_a / matrix_b /
                    // accumulator). Stored as a class with the role as a
                    // const: 0 = A, 1 = B, 2 = C.
                    "CoopMat" => {
                        let bad = Type::Error("CoopMat[M, N, T, Role]: M and N are sizes, T the element type (float16 or float32), Role is A, B or C".into());
                        if args.len() != 4 {
                            return bad;
                        }
                        let m = match &args[0] {
                            TypeExpr::Const(v) => *v,
                            _ => return bad,
                        };
                        let n = match &args[1] {
                            TypeExpr::Const(v) => *v,
                            _ => return bad,
                        };
                        let role = match &args[3] {
                            TypeExpr::Name(r) => match r.as_str() {
                                "A" | "matrix_a" => 0,
                                "B" | "matrix_b" => 1,
                                "C" | "accumulator" => 2,
                                _ => return bad,
                            },
                            _ => return bad,
                        };
                        let elem = self.resolve_type(&args[2], type_params);
                        Type::Class("CoopMat".into(), vec![Type::Const(m), Type::Const(n), elem, Type::Const(role)])
                    }
                    // `tuple[int, str]` is the type `(int, str)` spells too
                    "tuple" => Type::Tuple(resolved),
                    "Option" => Type::Option(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    "Result" => {
                        let mut it = resolved.into_iter();
                        Type::Result(
                            Box::new(it.next().unwrap_or(Type::Any)),
                            Box::new(it.next().unwrap_or(Type::Any)),
                        )
                    }
                    "Task" => Type::Task(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    "ptr" => Type::Ptr(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    "Future" => Type::Future(Box::new(resolved.into_iter().next().unwrap_or(Type::Any))),
                    // std.sync: the builtin generic classes
                    "Arc" | "Rc" | "Mutex" | "RwLock" | "MutexGuard" | "RwLockReadGuard"
                    | "RwLockWriteGuard" | "Channel" => Type::Class(name.clone(), resolved),
                    "Atomic" => Type::Class(name.clone(), vec![]),
                    _ => {
                        if self.classes.contains_key(name) {
                            Type::Class(name.clone(), self.with_type_defaults(name, resolved))
                        } else if self.enums.contains_key(name) {
                            Type::Enum(name.clone(), self.with_type_defaults(name, resolved))
                        } else {
                            Type::Error(name.clone())
                        }
                    }
                }
            }
            TypeExpr::Ref(inner) => Type::Ref(Box::new(self.resolve_type(inner, type_params))),
            TypeExpr::MutRef(inner) => Type::MutRef(Box::new(self.resolve_type(inner, type_params))),
            TypeExpr::Own(inner) => Type::Own(Box::new(self.resolve_type(inner, type_params))),
            TypeExpr::Tuple(elems) => {
                Type::Tuple(elems.iter().map(|e| self.resolve_type(e, type_params)).collect())
            }
            // the throws clause is tracked per parameter (see
            // `fn_param_throws`), not in the type
            TypeExpr::Function { params, ret, .. } => Type::Function(
                params.iter().map(|p| self.resolve_type(p, type_params)).collect(),
                Box::new(ret.as_ref().map_or(Type::None, |r| self.resolve_type(r, type_params))),
            ),
        }
    }

    /// The declared errors of each function-typed parameter (`f: fn(int)
    /// throws ValueError -> int` → `f` → [ValueError]); other parameters
    /// are absent.
    pub(crate) fn fn_param_throws(&self, params: &[Param]) -> HashMap<String, Vec<Type>> {
        let mut out = HashMap::new();
        for p in params {
            if let ParamKind::Normal { name, ty: Some(t), .. } = &p.kind {
                let mut t = t;
                while let TypeExpr::Own(i) | TypeExpr::MutRef(i) | TypeExpr::Ref(i) = t {
                    t = i;
                }
                if let TypeExpr::Function { throws, .. } = t {
                    out.insert(name.clone(), throws.iter().map(|e| self.resolve_type(e, &[])).collect());
                }
            }
        }
        out
    }

    /// `fn_param_throws` by position (None: not a function type).
    fn positional_param_throws(&self, params: &[Param]) -> Vec<Option<Vec<Type>>> {
        let decl = self.fn_param_throws(params);
        params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Normal { name, .. } => Some(decl.get(name).cloned()),
                _ => None,
            })
            .collect()
    }

    /// Reject a fault type where only a declared error type belongs
    /// (spec/types.md, "What `try` catches"): a fault is a panic, which
    /// is never raised, declared or caught.
    pub(crate) fn reject_fault(&self, t: &Type, site: FaultUse, span: Span) -> CResult<()> {
        let Type::Error(name) = self.resolve(t) else { return Ok(()) };
        if !crate::ast::is_fault_type(&name) {
            return Ok(());
        }
        let what = match site {
            FaultUse::Raise => format!("cannot raise `{}`", name),
            FaultUse::Throws => format!("cannot declare `throws {}`", name),
            FaultUse::Except => format!("`except {}` would catch nothing", name),
            FaultUse::Propagate(how) => format!("{} cannot raise `{}`", how, name),
        };
        let instead = match site {
            FaultUse::Except => "handle an expected failure in the value channel instead (`get` returns an Option, a fallible operation a Result)",
            _ => "use a declared error type (`ValueError`, `IoError`, a class with `impl Error`), or return the failure in the value channel (an Option, a Result)",
        };
        Err(self.err(
            format!(
                "{}: `{}` is a fault type, a panic that no `try` catches; {}",
                what, name, instead
            ),
            span,
        ))
    }

    /// Reject a fault type in a function-typed parameter's `throws`.
    fn reject_fault_param_throws(&self, params: &[Param], span: Span) -> CResult<()> {
        for ts in self.fn_param_throws(params).values() {
            for t in ts {
                self.reject_fault(t, FaultUse::Throws, span)?;
            }
        }
        Ok(())
    }

    // ----- scopes -----

    pub(crate) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    pub(crate) fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// Bind a name with let-generalization: quantify the type's free
    /// variables that are not free in the environment.
    pub(crate) fn define(&mut self, name: &str, ty: Type) {
        let env_free = self.env_free_vars();
        let mut fv = std::collections::HashSet::new();
        self.free_vars(&ty, &mut fv);
        // a literal's variable stays shared: `n = 10` then `f(n)` with
        // `f(x: uint8)` makes n a `uint8` everywhere
        let vars: Vec<u32> = fv.into_iter().filter(|v| !env_free.contains(v) && !self.lit_vars.contains_key(v)).collect();
        self.fn_value_throws.remove(&(self.scopes.len() - 1, name.to_string()));
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), Scheme { vars, ty });
    }

    /// Bind a REPL global from the host — the `_` holding the last echoed
    /// value: define it in the global scope and mark it `var`, so later
    /// snippets can read it and rebind it (`_ = ...` is allowed).
    pub(crate) fn bind_repl_global(&mut self, name: &str, ty: Type) {
        self.define(name, ty);
        self.var_globals.insert(name.to_string());
    }

    /// Bind a name monomorphically (function parameters, loop variables,
    /// pattern bindings, lambda parameters — the non-`let` positions).
    pub(crate) fn define_mono(&mut self, name: &str, ty: Type) {
        self.fn_value_throws.remove(&(self.scopes.len() - 1, name.to_string()));
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), Scheme { vars: vec![], ty });
    }

    /// The type of a binding without instantiating its scheme (for the
    /// borrow checker, which runs after the body is checked).
    pub(crate) fn lookup_type(&self, name: &str) -> Option<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(scheme) = scope.get(name) {
                return Some(self.resolve(&scheme.ty));
            }
        }
        None
    }

    /// Is `name` bound in a scope a binding `x = ...` assigns to? At
    /// module level, any scope (the global one included); in a function
    /// body, any but the global scope: an assignment to the module's `x`
    /// is an `Assign` there (src/module_vars.rs), a builtin's name is
    /// shadowed.
    fn bound_for_assign(&self, name: &str) -> bool {
        let first = usize::from(self.current_ret.is_some());
        self.scopes.iter().skip(first).any(|s| s.contains_key(name))
    }

    /// The module-level bindings checked so far (a REPL's earlier inputs').
    pub fn module_bindings(&self) -> HashSet<String> {
        self.var_globals.iter().chain(self.imm_globals.keys()).cloned().collect()
    }

    /// Is `name` defined among pat's builtins (what `from std.X import
    /// name` may bring in)?
    fn is_builtin_name(&self, name: &str) -> bool {
        const BUILTIN_TYPES: &[&str] = &[
            "Arc", "Rc", "Mutex", "RwLock", "MutexGuard", "RwLockReadGuard", "RwLockWriteGuard", "Channel",
            "Atomic", "Task", "Future", "Option", "Result", "ptr", "tuple", "CoopMat", "File", "Conn", "Listener",
            "Device", "GpuBuffer", "Kernel", "Iterator", "range",
        ];
        BUILTIN_TYPES.contains(&name)
            || self.scopes.iter().any(|s| s.contains_key(name))
            || self.classes.contains_key(name)
            || self.enums.contains_key(name)
            || self.trait_defs.contains_key(name)
            || self.traits.iter().any(|t| t == name)
            || self.functions.contains_key(name)
            || self.constructors.contains_key(name)
    }

    /// Look up a name, instantiating its quantified variables with fresh
    /// ones (so a generalized binding can be used at many types).
    pub(crate) fn lookup(&mut self, name: &str) -> Option<Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(scheme) = scope.get(name) {
                let scheme = scheme.clone();
                return Some(self.instantiate_scheme(&scheme));
            }
        }
        None
    }

    /// `Send` (spec/ownership.md §10): a value that may move to another
    /// thread. Plain data, strings, collections / Option / Result /
    /// tuples / tasks of Send values, `Arc`, `Mutex`, `RwLock`, `Channel`
    /// of Send values, `Atomic`, functions, files and error values are Send; a class or
    /// enum is Send iff all its fields / payloads are; `Rc`, the lock
    /// guards and `ptr[T]` are not, but a `@send` class's pointer
    /// fields are. Unknown types are deferred.
    pub(crate) fn is_send(&self, t: &Type, seen: &mut std::collections::HashSet<String>) -> bool {
        match self.resolve(t) {
            Type::Any | Type::Var(_) | Type::TypeParam(_) => true,
            Type::Int | Type::Float | Type::Num(_) | Type::Const(_) | Type::Bool | Type::Char | Type::Str | Type::None => true,
            Type::Type | Type::Never | Type::Error(_) | Type::Function(..) | Type::Variadic(..) => true,
            Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) => self.is_send(&x, seen),
            Type::Simd(..) | Type::Array(..) => true,
            Type::Dict(k, v) | Type::Result(k, v) => self.is_send(&k, seen) && self.is_send(&v, seen),
            Type::Tuple(ts) => ts.iter().all(|x| self.is_send(x, seen)),
            Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => self.is_send(&x, seen),
            Type::Ptr(_) => false,
            Type::Class(n, args) => match n.as_str() {
                // a generator runs on the thread that drives it
                "Rc" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" | "Iterator" => false,
                // an Arc's clones share the value between threads
                "Arc" => args.iter().all(|a| self.is_send(a, seen) && self.is_sync(a, &mut HashSet::new())),
                "Mutex" | "RwLock" | "Channel" => args.iter().all(|a| self.is_send(a, seen)),
                "Atomic" => true,
                "File" | "range" | "Conn" | "Listener" | "Device" | "GpuBuffer" | "Kernel" => true,
                n if crate::stdlib::NATIVE_TYPES.contains(&n) => true,
                _ => {
                    if !seen.insert(n.clone()) {
                        return true; // a recursive type: assume Send
                    }
                    let Some(def) = self.classes.get(n.as_str()) else { return true };
                    let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                    let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                    // `@send`: its pointers cross threads too (the author
                    // answers for what they point to, as for an unsafe block)
                    let send_ptrs = def.decorators.iter().any(|d| d.name == "send");
                    def.fields.iter().all(|f| {
                        let ft = self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping);
                        (send_ptrs && matches!(self.resolve(&ft), Type::Ptr(_))) || self.is_send(&ft, seen)
                    })
                }
            },
            Type::Enum(n, args) => {
                if !seen.insert(n.clone()) {
                    return true;
                }
                let Some(def) = self.enums.get(n.as_str()) else { return true };
                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                def.variants.iter().all(|v| {
                    v.payload.iter().all(|pt| {
                        let t = self.substitute(&self.resolve_type(pt, &tp_names), &mapping);
                        self.is_send(&t, seen)
                    })
                })
            }
        }
    }

    /// `Sync` (spec/ownership.md §10): a value several threads may use
    /// at once through shared borrows. A `Send` type is `Sync` unless
    /// a shared borrow can change it: a `File` or a `GzFile` (its reads
    /// advance the stream through `self`), `Rc` (its count is not atomic), the
    /// generators and lock guards, `ptr[T]` (a `@send` class's pointers
    /// are shared too: the decorator states their memory is read-only).
    /// `Mutex[T]` and `Channel[T]` are Sync when T is Send; `Arc[T]` and
    /// `RwLock[T]` when T is Send and Sync.
    pub(crate) fn is_sync(&self, t: &Type, seen: &mut HashSet<String>) -> bool {
        match self.resolve(t) {
            Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x) => self.is_sync(&x, seen),
            Type::Dict(k, v) | Type::Result(k, v) => self.is_sync(&k, seen) && self.is_sync(&v, seen),
            Type::Tuple(ts) => ts.iter().all(|x| self.is_sync(x, seen)),
            Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => self.is_sync(&x, seen),
            Type::Ptr(_) => false,
            Type::Class(n, args) => match n.as_str() {
                "Rc" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" | "Iterator" | "File" | "GzFile" => false,
                "Mutex" | "Channel" => args.iter().all(|a| self.is_send(a, &mut HashSet::new())),
                "Arc" | "RwLock" => args.iter().all(|a| self.is_send(a, &mut HashSet::new()) && self.is_sync(a, seen)),
                "Atomic" | "range" | "Conn" | "Listener" | "Device" | "GpuBuffer" | "Kernel" => true,
                n if crate::stdlib::NATIVE_TYPES.contains(&n) => true,
                _ => {
                    if !seen.insert(n.clone()) {
                        return true;
                    }
                    let Some(def) = self.classes.get(n.as_str()) else { return true };
                    let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                    let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                    let send_ptrs = def.decorators.iter().any(|d| d.name == "send");
                    def.fields.iter().all(|f| {
                        let ft = self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping);
                        (send_ptrs && matches!(self.resolve(&ft), Type::Ptr(_))) || self.is_sync(&ft, seen)
                    })
                }
            },
            Type::Enum(n, args) => {
                if !seen.insert(n.clone()) {
                    return true;
                }
                let Some(def) = self.enums.get(n.as_str()) else { return true };
                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                def.variants.iter().all(|v| {
                    v.payload.iter().all(|pt| {
                        let t = self.substitute(&self.resolve_type(pt, &tp_names), &mapping);
                        self.is_sync(&t, seen)
                    })
                })
            }
            _ => true,
        }
    }

    /// What a closure whose body uses the names `uses` reads of the module
    /// when it runs, added to `reads`.
    fn closure_body_reads(&self, uses: impl IntoIterator<Item = String>, reads: &mut Vec<String>) {
        for n in uses {
            let local = self.scopes.iter().skip(1).any(|sc| sc.contains_key(&n));
            if let Some((_, inner)) = self.closure_reads.get(&n).filter(|(top, _)| *top != local) {
                reads.extend(inner.iter().cloned());
            }
            if !local {
                reads.push(n);
            }
        }
    }

    /// What the value `e` reads of the module when it is called, if it is a
    /// closure: a lambda, a name bound to one, a choice between them.
    fn closure_value_reads(&self, e: &HirExpr, reads: &mut Vec<String>) {
        match &e.kind {
            HirExprKind::Lambda { params, body, .. } => self.closure_body_reads(borrow::lambda_captures(body, params, &|_| true), reads),
            HirExprKind::Name(n) | HirExprKind::Move { name: n } => {
                let local = self.scopes.iter().skip(1).any(|sc| sc.contains_key(n));
                if let Some((_, inner)) = self.closure_reads.get(n).filter(|(top, _)| *top != local) {
                    reads.extend(inner.iter().cloned());
                } else if !local && self.fn_bodies.contains_key(n) {
                    reads.push(n.clone());
                }
            }
            HirExprKind::Cond { body, orelse, .. } => {
                self.closure_value_reads(body, reads);
                self.closure_value_reads(orelse, reads);
            }
            _ => {}
        }
    }

    /// Spawned work may reach a global — directly or through the
    /// functions it calls — only if the global is not `var`, or
    /// synchronizes itself (Arc, Mutex, RwLock, Channel, Atomic): a task mutating a `var`
    /// global would race with its spawner.
    fn check_spawn_globals(&self, e: &HirExpr, what: &str, span: Span) -> CResult<()> {
        let mut names: Vec<(String, Option<String>)> = Vec::new();
        crate::hir::walk_expr(e, &mut |x| {
            if let HirExprKind::Name(n) = &x.kind {
                names.push((n.clone(), None));
            }
        });
        let mut visited: HashSet<String> = HashSet::new();
        while let Some((n, via)) = names.pop() {
            // a name the expression writes may be a local's
            let local = via.is_none() && self.scopes.iter().skip(1).any(|sc| sc.contains_key(&n));
            // a closure reads the module's bindings when the work runs
            if let Some((_, reads)) = self.closure_reads.get(&n).filter(|(top, _)| *top != local) {
                if visited.insert(n.clone()) {
                    names.extend(reads.iter().map(|r| (r.clone(), Some(via.clone().unwrap_or_else(|| n.clone())))));
                }
            }
            if local {
                continue;
            }
            if let Some(f) = self.fn_bodies.get(&n) {
                if !visited.insert(n.clone()) {
                    continue;
                }
                for u in crate::module_vars::free_names(f) {
                    names.push((u, Some(via.clone().unwrap_or_else(|| n.clone()))));
                }
                continue;
            }
            // a global the work reads is shared with every thread
            if !self.var_globals.contains(&n) && !self.fn_bodies.contains_key(&n) {
                let global = self.scopes.first().and_then(|sc| sc.get(&n)).map(|sc| self.resolve(&sc.ty));
                if let Some(t) = global {
                    if !self.is_sync(&t, &mut HashSet::new()) {
                        let route = match &via {
                            Some(f) => format!(" (through `{}`)", f),
                            None => String::new(),
                        };
                        return Err(self.err(
                            format!(
                                "{} can reach the global `{}`{}, which is not Sync ({}): every thread would share it — give the work a value of its own (moved to it), or make the global a Mutex",
                                what,
                                n,
                                route,
                                self.fmt(&t)
                            ),
                            span,
                        ));
                    }
                }
            }
            if self.var_globals.contains(&n) {
                let sync = matches!(
                    self.lookup_type(&n).map(|t| self.resolve(&t)),
                    Some(Type::Class(c, _)) if matches!(c.as_str(), "Arc" | "Mutex" | "RwLock" | "Channel" | "Atomic")
                );
                if !sync {
                    let route = match via {
                        Some(f) => format!(" (through `{}`)", f),
                        None => String::new(),
                    };
                    return Err(self.err(
                        format!(
                            "{} can reach the `var` global `{}`{}: a task would race with its spawner — pass it as an argument, or make it a Mutex",
                            what, n, route
                        ),
                        span,
                    ));
                }
            }
        }
        Ok(())
    }

    /// Spawned work (`spawn`, `spawn_blocking`, `par_map`) may only use
    /// Send values: every enclosing name the expression reads is checked.
    /// `at_spawn`: `e` is a call whose arguments this thread evaluates.
    pub(crate) fn check_send_captures(&mut self, e: &HirExpr, what: &str, at_spawn: bool, span: Span) -> CResult<()> {
        self.check_spawn_globals(e, what, span)?;
        let names = borrow::lambda_captures(e, &[], &|n| self.lookup_type(n).is_some());
        // a name the work only moves (`move g`) is the task's alone; any
        // other it shares with this thread: the whole value, or the field
        // it reads (`m.db` leaves the rest of `m` to this thread)
        let mut read: Vec<(String, String, Type)> = Vec::new();
        let mut roots: HashSet<*const HirExpr> = HashSet::new();
        // (`spawn reads(p.stdout.take())`: this thread takes the file out as
        // it spawns, and the task has it alone)
        if let HirExprKind::Call { args, keywords, .. } = &e.kind {
            for a in args.iter().chain(keywords.iter().map(|(_, v)| v)).filter(|_| at_spawn) {
                let HirExprKind::Call { func, .. } = &a.kind else { continue };
                let HirExprKind::Attr { value, name } = &func.kind else { continue };
                if let Some((root, _, Type::Class(c, _))) = self.field_place(value).filter(|_| name == "take") {
                    if c == "File" {
                        roots.insert(root as *const HirExpr);
                    }
                }
            }
        }
        crate::hir::walk_expr(e, &mut |x| {
            if let Some((root, place, t)) = self.field_place(x) {
                if roots.insert(root as *const HirExpr) {
                    if let HirExprKind::Name(n) = &root.kind {
                        read.push((n.clone(), place, t));
                    }
                }
            }
        });
        for n in names {
            if let Some(t) = self.lookup_type(&n) {
                let mut seen = std::collections::HashSet::new();
                if !self.is_send(&t, &mut seen) {
                    let help = match self.resolve(&t) {
                        // an Arc of what one thread at a time may use
                        Type::Class(c, args) if c == "Arc" && args.iter().all(|a| self.is_send(a, &mut HashSet::new())) => {
                            let inner = args.iter().map(|a| self.fmt(&self.resolve(a))).collect::<Vec<_>>().join(", ");
                            format!("its clones would share the {} between threads, and a shared borrow of it changes it — make it an Arc[Mutex[{}]]", inner, inner)
                        }
                        _ => format!("{} cannot use it on another thread — share it through Arc/Mutex, or clone the data", what),
                    };
                    return Err(self.err(format!("`{}` is not Send ({}): {}", n, self.fmt(&t), help), span));
                }
                for (_, place, t) in read.iter().filter(|(root, _, _)| *root == n) {
                    if !self.is_sync(t, &mut HashSet::new()) {
                        let shown = self.fmt(t);
                        let give = if shown == "File" && place.contains('.') { format!("take it out for the work (`{}.take()`)", place) } else { format!("move it to the work (`move {}`)", place) };
                        return Err(self.err(
                            format!(
                                "`{}` is not Sync ({}): {} would share it with this thread, and a shared borrow of it changes it — {}, or share it as an Arc[Mutex[{}]]",
                                place, shown, what, give, shown
                            ),
                            span,
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The binding `e` reads, with the field it reads of it: the name's
    /// expression, the place's text and its type. `m.s.out` is the field
    /// `out` when `m` and `m.s` are of classes; `a.b.clone()` reads
    /// `a.b`, and a method of `m` reads the whole of `m`.
    fn field_place<'e>(&self, e: &'e HirExpr) -> Option<(&'e HirExpr, String, Type)> {
        match &e.kind {
            HirExprKind::Name(n) => Some((e, n.clone(), self.resolve(&self.lookup_type(n)?))),
            HirExprKind::Attr { value, name } => {
                let (root, place, t) = self.field_place(value)?;
                let mut t = t;
                while let Type::Ref(x) | Type::MutRef(x) | Type::Own(x) = t {
                    t = self.resolve(&x);
                }
                let Type::Class(c, args) = t else { return None };
                let def = self.classes.get(c.as_str())?;
                let f = def.fields.iter().find(|f| f.name == *name)?;
                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                let ft = self.resolve(&self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping));
                Some((root, format!("{}.{}", place, name), ft))
            }
            _ => None,
        }
    }

    /// Is `t` in the current error context — declared by the enclosing
    /// function's `throws`, or caught by an enclosing `try`?
    pub(crate) fn error_context_contains(&self, t: &Type) -> bool {
        let t = self.resolve(t);
        self.current_throws.iter().any(|d| self.resolve(d) == t) || self.catching(&t).is_some()
    }

    /// The innermost enclosing `try` that catches `t` (resolved): its
    /// place in `catch_stack`.
    fn catching(&self, t: &Type) -> Option<usize> {
        self.catch_stack.iter().rposition(|c| match c {
            CatchSet::All => true,
            CatchSet::Types(ts) => ts.iter().any(|c| self.resolve(c) == *t),
        })
    }

    /// Check that an error of type `t` raised here (`what` describes the
    /// site) is declared by the enclosing function or caught by an
    /// enclosing `try`.
    pub(crate) fn check_error_context(&mut self, t: &Type, what: &str, span: Span) -> CResult<()> {
        self.reject_fault(t, FaultUse::Propagate(what), span)?;
        // inside a `spawn` expression the error is captured in the Task
        if self.in_spawn {
            return Ok(());
        }
        // it leaves each enclosing lambda, the innermost first, up to a
        // `try` that catches it, or to spawned work the lambda is part of
        let t_resolved = self.resolve(t);
        let caught = self.catching(&t_resolved);
        for l in self.lambda_throws_stack.iter_mut().rev() {
            if caught.is_some_and(|c| c >= l.catches) {
                return Ok(());
            }
            l.throws.push(t_resolved.clone());
            if l.spawned {
                return Ok(());
            }
        }
        if self.error_context_contains(t) {
            return Ok(());
        }
        let declared = self
            .current_throws
            .iter()
            .map(|t| self.fmt(&self.resolve(t)))
            .collect::<Vec<_>>()
            .join(", ");
        let declared = if declared.is_empty() { "nothing".to_string() } else { declared };
        Err(self.err(
            format!(
                "{} can raise `{}` but the function declares `throws {}` (and no enclosing `try` catches it)",
                what,
                self.fmt(&self.resolve(t)),
                declared
            ),
            span,
        ))
    }

    /// The free (unbound) type variables of a type.
    fn free_vars(&self, t: &Type, acc: &mut std::collections::HashSet<u32>) {
        match t {
            Type::Var(id) => match self.subst.get(id) {
                Some(bound) => self.free_vars(bound, acc),
                None => {
                    acc.insert(*id);
                }
            },
            Type::List(x) | Type::Set(x) | Type::Option(x) | Type::Task(x) | Type::Future(x)
            | Type::Ptr(x) | Type::Ref(x) | Type::MutRef(x) | Type::Own(x) => self.free_vars(x, acc),
            Type::Simd(x, n) | Type::Array(x, n) => {
                self.free_vars(x, acc);
                self.free_vars(n, acc);
            }
            Type::Dict(a, b) | Type::Result(a, b) => {
                self.free_vars(a, acc);
                self.free_vars(b, acc);
            }
            Type::Tuple(ts) => {
                for t in ts {
                    self.free_vars(t, acc);
                }
            }
            Type::Class(_, args) | Type::Enum(_, args) => {
                for t in args {
                    self.free_vars(t, acc);
                }
            }
            Type::Function(ps, r) => {
                for t in ps {
                    self.free_vars(t, acc);
                }
                self.free_vars(r, acc);
            }
            Type::Variadic(t, r) => {
                self.free_vars(t, acc);
                self.free_vars(r, acc);
            }
            _ => {}
        }
    }

    /// The free type variables of the whole environment (the types
    /// currently in scope, minus each scheme's quantified variables).
    fn env_free_vars(&self) -> std::collections::HashSet<u32> {
        let mut acc = std::collections::HashSet::new();
        for scope in &self.scopes {
            for scheme in scope.values() {
                let mut fv = std::collections::HashSet::new();
                self.free_vars(&scheme.ty, &mut fv);
                for v in &scheme.vars {
                    fv.remove(v);
                }
                acc.extend(fv);
            }
        }
        acc
    }

    /// Instantiate a scheme: replace quantified variables with fresh ones.
    fn instantiate_scheme(&mut self, scheme: &Scheme) -> Type {
        if scheme.vars.is_empty() {
            return scheme.ty.clone();
        }
        let mapping: HashMap<u32, Type> = scheme
            .vars
            .iter()
            .map(|v| (*v, self.fresh_var()))
            .collect();
        self.substitute_vars(&scheme.ty, &mapping)
    }

    /// Substitute type variables (by id) inside a type.
    pub(crate) fn substitute_vars(&self, t: &Type, mapping: &HashMap<u32, Type>) -> Type {
        match t {
            Type::Var(id) => match mapping.get(id) {
                Some(repl) => repl.clone(),
                None => match self.subst.get(id) {
                    Some(bound) => self.substitute_vars(bound, mapping),
                    None => t.clone(),
                },
            },
            Type::List(x) => Type::List(Box::new(self.substitute_vars(x, mapping))),
            Type::Simd(x, n) => Type::Simd(Box::new(self.substitute_vars(x, mapping)), Box::new(self.substitute_vars(n, mapping))),
            Type::Array(x, n) => Type::Array(Box::new(self.substitute_vars(x, mapping)), Box::new(self.substitute_vars(n, mapping))),
            Type::Dict(a, b) => Type::Dict(
                Box::new(self.substitute_vars(a, mapping)),
                Box::new(self.substitute_vars(b, mapping)),
            ),
            Type::Set(x) => Type::Set(Box::new(self.substitute_vars(x, mapping))),
            Type::Tuple(ts) => {
                Type::Tuple(ts.iter().map(|t| self.substitute_vars(t, mapping)).collect())
            }
            Type::Class(n, args) => Type::Class(
                n.clone(),
                args.iter().map(|t| self.substitute_vars(t, mapping)).collect(),
            ),
            Type::Enum(n, args) => Type::Enum(
                n.clone(),
                args.iter().map(|t| self.substitute_vars(t, mapping)).collect(),
            ),
            Type::Option(x) => Type::Option(Box::new(self.substitute_vars(x, mapping))),
            Type::Result(a, b) => Type::Result(
                Box::new(self.substitute_vars(a, mapping)),
                Box::new(self.substitute_vars(b, mapping)),
            ),
            Type::Function(ps, r) => Type::Function(
                ps.iter().map(|t| self.substitute_vars(t, mapping)).collect(),
                Box::new(self.substitute_vars(r, mapping)),
            ),
            Type::Variadic(t, r) => Type::Variadic(
                Box::new(self.substitute_vars(t, mapping)),
                Box::new(self.substitute_vars(r, mapping)),
            ),
            Type::Task(x) => Type::Task(Box::new(self.substitute_vars(x, mapping))),
            Type::Future(x) => Type::Future(Box::new(self.substitute_vars(x, mapping))),
            Type::Ptr(x) => Type::Ptr(Box::new(self.substitute_vars(x, mapping))),
            Type::Ref(x) => Type::Ref(Box::new(self.substitute_vars(x, mapping))),
            Type::MutRef(x) => Type::MutRef(Box::new(self.substitute_vars(x, mapping))),
            Type::Own(x) => Type::Own(Box::new(self.substitute_vars(x, mapping))),
            other => other.clone(),
        }
    }

    // ----- module -----

    fn check_module(&mut self, module: &HirModule) -> CResult<()> {
        if let Some((message, span)) = decorators::first_unknown(&module.stmts) {
            return Err(self.err(message, span));
        }
        // pass 0: the classes' and enums' names, so that a signature may
        // name a type defined further down (a function before its
        // parameter's class; the program before the appended stdlib)
        self.preregister_types(&module.stmts);
        // pass 1: collect item signatures
        for stmt in &module.stmts {
            self.collect_stmt(stmt)?;
        }
        self.collect_layouts(&module.stmts, false)?;
        self.check_finite_types(&module.stmts)?;
        // what spawned work can reach: the functions' bodies, the `var`
        // globals
        for stmt in &module.stmts {
            match &stmt.kind {
                HirStmtKind::FuncDef(f) => {
                    self.fn_bodies.insert(f.name.clone(), Rc::new(f.clone()));
                }
                HirStmtKind::Binding { mutable: true, name, .. } => {
                    self.var_globals.insert(name.clone());
                }
                _ => {}
            }
        }
        self.note_imm_globals(&module.stmts);
        self.note_static_sites(&module.stmts);
        // pass 2: check bodies (items) and top-level statements — the
        // latter in the global scope, so bindings persist across
        // statements (matching the interpreter's globals and the REPL).
        // A function reads a module-level binding wherever the module
        // binds it (spec/modules.md): an item whose body names a binding
        // still to come is checked after the top-level statements, when
        // every binding has its type.
        // A top-level lambda whose body names one is deferred alike
        // (check_binding_value).
        self.to_come = module
            .stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::Binding { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let mut after: Vec<&HirStmt> = Vec::new();
        for stmt in &module.stmts {
            match &stmt.kind {
                HirStmtKind::FuncDef(_) | HirStmtKind::ClassDef(_) | HirStmtKind::EnumDef(_) => {
                    if !self.to_come.is_empty() && crate::hir::stmts_name_any(std::slice::from_ref(stmt), &self.to_come) {
                        after.push(stmt);
                    } else {
                        self.check_top_stmt(stmt)?;
                    }
                }
                _ => {
                    self.check_stmt(stmt)?;
                    if let HirStmtKind::Binding { name, .. } = &stmt.kind {
                        self.to_come.remove(name);
                    }
                }
            }
        }
        self.to_come.clear();
        for stmt in after {
            self.check_top_stmt(stmt)?;
        }
        // deferred lambda bodies from top-level `var f = lambda ...`
        // bindings (checked one-by-one above, not via check_stmts)
        self.drain_deferred_lambdas(0)?;
        self.settle(0, 0)?;
        self.report_open_type_args()?;
        self.check_literal_fits()?;
        // pass 3: borrow-check the top-level statements (as one
        // sequence, in the global scope)
        let top: Vec<HirStmt> = module
            .stmts
            .iter()
            .filter(|s| {
                !matches!(
                    s.kind,
                    HirStmtKind::FuncDef(_)
                        | HirStmtKind::ClassDef(_)
                        | HirStmtKind::EnumDef(_)
                        | HirStmtKind::TraitDef(_)
                        | HirStmtKind::OperatorDef { .. }
                        | HirStmtKind::Extern { .. }
                )
            })
            .cloned()
            .collect();
        if !top.is_empty() {
            borrow::check_top(self, &top)?;
        }
        Ok(())
    }

    /// Check a REPL snippet against the accumulated environment, committing
    /// the new definitions only if the whole snippet checks (a failed
    /// snippet leaves no partial state: the check runs on a clone). Item
    /// signatures are collected (pass 1); function/class/enum bodies go
    /// through `check_top_stmt` (with the borrow check), other statements
    /// are checked directly in the global scope — top-level bindings
    /// persist across snippets, matching the interpreter's globals.
    /// The expression types recorded since the last call, resolved (the
    /// JIT REPL compiles each snippet with them).
    pub fn take_types(&mut self) -> ExprTypes {
        let mut types = std::mem::take(&mut self.expr_types);
        types.resolve_all(self);
        self.module_tables(&mut types);
        types
    }

    /// The module-level tables of a checked module (or of the snippets
    /// checked so far): the names' types, the generic signatures, the
    /// variants' payloads, the classes' and enums' definitions.
    fn module_tables(&self, types: &mut ExprTypes) {
        // the module-level names: the global scope, then the functions'
        // signatures, then the constructors (a class or a type as a callee)
        types.own_never = self.classes.contains_key("Never") || self.enums.contains_key("Never");
        for (n, sch) in self.scopes.first().into_iter().flatten() {
            types.names.insert(n.clone(), never_as_none(&self.resolve_deep(&sch.ty)));
    }
    for (n, sig) in &self.functions {
        let t = Type::Function(sig.params.clone(), Box::new(sig.ret.clone()));
        if !sig.type_params.is_empty() {
            types.generic_sigs.insert(n.clone(), never_as_none(&t));
        }
        types.names.entry(n.clone()).or_insert(t);
    }
    for n in self.constructors.keys() {
        types.names.entry(n.clone()).or_insert(Type::Type);
    }
    // each user enum variant's payload types
    for e in self.enums.values() {
        let tps: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
        for v in &e.variants {
            let ts = v.payload.iter().map(|t| self.resolve_type(t, &tps)).collect();
            types.variants.insert(v.name.clone(), (tps.clone(), ts));
        }
    }
    // each class's fields and each enum's variants, at their declared
    // types (src/type_desc.rs)
    types.c_layouts = self.layouts.clone();
    for c0 in self.classes.values().filter(|c| !is_c_layout(c)) {
        let tps: Vec<String> = c0.type_params.iter().map(|p| p.name.clone()).collect();
        let fs = c0
            .fields
            .iter()
            .map(|f| (f.name.clone(), self.resolve_type(&f.ty, &tps), f.default.as_ref().map(crate::type_desc::default_json), crate::ast::constraints_json(&f.ty)))
            .collect();
        types.class_defs.insert(c0.name.clone(), (tps, fs));
        let meta: Vec<String> = c0.decorators.iter().filter(|d| d.name == "schema").flat_map(|d| d.meta.iter().map(|(k, v)| format!("{}:{}", crate::type_desc::json_quote(k), v))).collect();
        if !meta.is_empty() {
            types.class_meta.insert(c0.name.clone(), format!("{{{}}}", meta.join(",")));
        }
    }
    for e in self.enums.values() {
        let meta: Vec<String> = e.decorators.iter().filter(|d| d.name == "schema").flat_map(|d| d.meta.iter().map(|(k, v)| format!("{}:{}", crate::type_desc::json_quote(k), v))).collect();
        if !meta.is_empty() {
            types.enum_meta.insert(e.name.clone(), format!("{{{}}}", meta.join(",")));
        }
        let tps: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
        let vs = e.variants.iter().map(|v| (v.name.clone(), v.payload.iter().map(|t| self.resolve_type(t, &tps)).collect())).collect();
        types.enum_defs.insert(e.name.clone(), (tps, vs));
    }
    // methods as `Class.method`: their parameters after the receiver
    for (cls, ms) in self.inherent.iter().chain(self.trait_impls.iter().map(|((_, cls), ms)| (cls, ms))) {
        for (m, sig) in ms {
            types.names.entry(format!("{}.{}", cls, m)).or_insert_with(|| Type::Function(sig.params.clone(), Box::new(sig.ret.clone())));
        }
    }
    // the modes of function types' parameters are the checker's
    for t in types.names.values_mut().chain(types.generic_sigs.values_mut()) {
        *t = plain_fn_params(t);
    }
    for (_, ts) in types.variants.values_mut() {
        ts.iter_mut().for_each(|t| *t = plain_fn_params(t));
    }
    for (_, fs) in types.class_defs.values_mut() {
        fs.iter_mut().for_each(|f| f.1 = plain_fn_params(&f.1));
    }
    for (_, vs) in types.enum_defs.values_mut() {
        vs.iter_mut().for_each(|(_, ts)| ts.iter_mut().for_each(|t| *t = plain_fn_params(t)));
    }
    }

    /// The variant names of the enums checked so far, and the prelude's (a
    /// REPL snippet's patterns name them: hir::resolve_patterns).
    /// Is `c.m` a static method the session knows (a REPL's earlier
    /// snippet defined it)?
    pub fn is_static_method(&self, c: &str, m: &str) -> bool {
        (self.classes.contains_key(c) || self.enums.contains_key(c)) && self.functions.contains_key(&format!("{}.{}", c, m))
    }

    pub fn known_variants(&self) -> HashSet<String> {
        let mut out: HashSet<String> = ["None", "Some", "Ok", "Err"].iter().map(|s| s.to_string()).collect();
        for e in self.enums.values() {
            out.extend(e.variants.iter().map(|v| v.name.clone()));
        }
        out
    }

    pub fn check_snippet(&mut self, module: &HirModule) -> Result<(), TypeError> {
        // the bindings accumulated by earlier snippets, before this one's
        // own names are collected — the borrow pass seeds from these, so a
        // rebind of an immutable earlier binding errors as in a program
        let mut globals: Vec<(String, bool)> = self
            .scopes
            .last()
            .map(|sc| sc.keys().map(|n| (n.clone(), self.var_globals.contains(n))).collect())
            .unwrap_or_default();
        // the current snippet's own `var` bindings are mutable too
        for stmt in &module.stmts {
            if let HirStmtKind::Binding { mutable: true, name, .. } = &stmt.kind {
                if let Some(g) = globals.iter_mut().find(|(n, _)| n == name) {
                    g.1 = true;
                } else {
                    globals.push((name.clone(), true));
                }
            }
        }
        if let Some((message, span)) = decorators::first_unknown(&module.stmts) {
            return Err(self.err(message, span));
        }
        let mut trial = self.clone();
        trial.preregister_types(&module.stmts);
        for stmt in &module.stmts {
            trial.collect_stmt(stmt)?;
            // as check_module's pass 1: `var` globals are mutable
            if let HirStmtKind::Binding { mutable: true, name, .. } = &stmt.kind {
                trial.var_globals.insert(name.clone());
            }
        }
        // a function of this snippet may not change an immutable binding
        // of an earlier one (nor of this one)
        for g in trial.imm_globals.values_mut() {
            g.earlier = true;
        }
        trial.note_imm_globals(&module.stmts);
        trial.note_static_sites(&module.stmts);
        trial.collect_layouts(&module.stmts, true)?;
        // the REPL top level is the runtime boundary: it catches every
        // declared error (function bodies in the snippet still enforce
        // their own `throws` sets — check_top_stmt resets the context)
        trial.catch_stack.push(CatchSet::All);
        for stmt in &module.stmts {
            match &stmt.kind {
                HirStmtKind::FuncDef(_) | HirStmtKind::ClassDef(_) | HirStmtKind::EnumDef(_) => {
                    trial.check_top_stmt(stmt)?;
                }
                _ => trial.check_stmt(stmt)?,
            }
        }
        // deferred lambda bodies from top-level `var f = lambda ...`
        // bindings (checked one-by-one above, not via check_stmts)
        trial.drain_deferred_lambdas(0)?;
        trial.settle(0, 0)?;
        trial.report_open_type_args()?;
        trial.check_literal_fits()?;
        // the REPL's top level redefines globals; assigning to an earlier
        // immutable binding is an error, as in a program (the borrow pass
        // only sees this snippet, so check the rebinds against the
        // bindings accumulated before it)
        for stmt in &module.stmts {
            let (name, is_assign) = match &stmt.kind {
                HirStmtKind::Binding { mutable, name, .. } => (name, !*mutable),
                HirStmtKind::Assign { target, .. } | HirStmtKind::AugAssign { target, .. } => match &target.kind {
                    HirExprKind::Name(n) => (n, true),
                    _ => continue,
                },
                _ => continue,
            };
            if is_assign && globals.iter().any(|(n, m)| n == name && !m) {
                return Err(trial.err(
                    format!(
                        "cannot assign to immutable binding `{}` (bound in an earlier input)\n  help: declare it with `var {} = ...`",
                        name, name
                    ),
                    stmt.span,
                ));
            }
        }
        trial.catch_stack.pop();
        // the REPL: every snippet is the same module for privacy (`private`
        // fields stay visible across snippets)
        if let Some(f) = module.stmts.iter().map(|s| s.span.file).next() {
            for v in trial.class_files.values_mut() {
                *v = f;
            }
        }
        *self = trial;
        Ok(())
    }

    /// Where `static_alloc` may be called: the values of the top-level
    /// bindings (of a module, of a REPL input).
    fn note_static_sites(&mut self, stmts: &[HirStmt]) {
        self.static_sites = stmts
            .iter()
            .filter_map(|s| match &s.kind {
                HirStmtKind::Binding { value, .. } => Some(value.span),
                _ => None,
            })
            .collect();
    }

    /// Record the module-level bindings without `var` of `stmts` (a
    /// module, a REPL input): where each was first bound. A name bound
    /// with `var` anywhere is a `var` global.
    fn note_imm_globals(&mut self, stmts: &[HirStmt]) {
        for s in stmts {
            if let HirStmtKind::Binding { mutable: false, name, .. } = &s.kind {
                self.imm_globals.entry(name.clone()).or_insert(GlobalDecl { line: s.span.line, file: s.span.file, earlier: false });
            }
        }
        let vars = &self.var_globals;
        self.imm_globals.retain(|n, _| !vars.contains(n));
    }

    /// Validate a `@constructor(C)` decorator on a function: `C` must be a
    /// class defined in the same module, and the function must return `C`
    /// or `Result[C, E]`; the function is recorded as one of `C`'s
    /// factories (listed in construction errors outside the module).
    fn check_constructor_decorator(&mut self, f: &HirFunc, d: &Decorator, span: Span) -> CResult<()> {
        let Some(arg) = &d.arg else {
            return Err(self.err("@constructor takes the class: `@constructor(Car)`".to_string(), span));
        };
        let TypeExpr::Name(cls) = arg else {
            return Err(self.err("@constructor takes a class name: `@constructor(Car)`".to_string(), span));
        };
        let Some(class_file) = self.class_files.get(cls).copied() else {
            return Err(self.err(format!("@constructor(`{}`): no class `{}` here", cls, cls), span));
        };
        if class_file != span.file {
            return Err(self.err(
                format!("@constructor(`{}`) must be in the same module as the class (the class is defined in another file)", cls),
                span,
            ));
        }
        // the return type: C, or Result[C, E]
        let Some(ret) = &f.ret else {
            return Err(self.err(format!("@constructor(`{}`) must return `{}` or `Result[{}, E]`", cls, cls, cls), span));
        };
        let ret_ok = match ret {
            TypeExpr::Name(n) => n == cls,
            TypeExpr::Generic { name, args } if name == "Result" && args.len() == 2 => {
                matches!(&args[0], TypeExpr::Name(n) if n == cls)
            }
            _ => false,
        };
        if !ret_ok {
            return Err(self.err(
                format!("@constructor(`{}`) must return `{}` or `Result[{}, E]` (a constructor builds the class; anything else is a plain function)", cls, cls, cls),
                span,
            ));
        }
        self.class_ctors.entry(cls.clone()).or_default().push((f.name.clone(), span));
        Ok(())
    }

    /// Register the module's class and enum definitions by name before
    /// any signature is collected (pass 1 then records their methods and
    /// fields in full): a type name resolves wherever it is defined.
    fn preregister_types(&mut self, stmts: &[HirStmt]) {
        for stmt in stmts {
            match &stmt.kind {
                HirStmtKind::ClassDef(c) => {
                    self.classes.entry(c.name.clone()).or_insert_with(|| c.clone());
                }
                HirStmtKind::EnumDef(e) => {
                    self.enums.entry(e.name.clone()).or_insert_with(|| e.clone());
                }
                _ => {}
            }
        }
    }

    /// The generic classes and enums have finitely many instances: no
    /// field or payload uses its own class or enum, directly or through
    /// others, at a type argument that holds a type parameter inside a
    /// larger type (`x: list[Foo[list[T]]]` in `class Foo[T]`: `Foo[int]`
    /// needs `Foo[list[int]]`, which needs `Foo[list[list[int]]]`, ...).
    /// Each use of a generic class or enum in a field's type links the
    /// type parameters its argument holds to the argument's position; an
    /// argument larger than the bare parameter is a growing link; a
    /// growing link on a cycle is the error, at its field.
    fn check_finite_types(&self, stmts: &[HirStmt]) -> CResult<()> {
        type Node = (String, usize);
        // (from, to, growing, span, the use's text)
        let mut edges: Vec<(Node, Node, bool, Span, String, String)> = Vec::new();
        fn uses(t: &Type, out: &mut Vec<(String, Vec<Type>)>) {
            match t {
                Type::Class(n, args) | Type::Enum(n, args) => {
                    out.push((n.clone(), args.clone()));
                    args.iter().for_each(|a| uses(a, out));
                }
                Type::Simd(a, b) | Type::Array(a, b) | Type::Dict(a, b) | Type::Result(a, b) | Type::Variadic(a, b) => {
                    uses(a, out);
                    uses(b, out);
                }
                Type::List(a) | Type::Set(a) | Type::Option(a) | Type::Task(a) | Type::Future(a) | Type::Ptr(a) | Type::Ref(a) | Type::MutRef(a) | Type::Own(a) => uses(a, out),
                Type::Tuple(ts) => ts.iter().for_each(|a| uses(a, out)),
                Type::Function(ps, r) => {
                    ps.iter().for_each(|a| uses(a, out));
                    uses(r, out);
                }
                _ => {}
            }
        }
        fn holds(t: &Type, p: &str) -> bool {
            match t {
                Type::TypeParam(n) => n == p,
                Type::Class(_, ts) | Type::Enum(_, ts) | Type::Tuple(ts) => ts.iter().any(|x| holds(x, p)),
                Type::Simd(a, b) | Type::Array(a, b) | Type::Dict(a, b) | Type::Result(a, b) | Type::Variadic(a, b) => holds(a, p) || holds(b, p),
                Type::List(a) | Type::Set(a) | Type::Option(a) | Type::Task(a) | Type::Future(a) | Type::Ptr(a) | Type::Ref(a) | Type::MutRef(a) | Type::Own(a) => holds(a, p),
                Type::Function(ps, r) => ps.iter().any(|x| holds(x, p)) || holds(r, p),
                _ => false,
            }
        }
        let link = |owner: &str, tps: &[String], field: &str, t: &Type, span: Span, edges: &mut Vec<(Node, Node, bool, Span, String, String)>| {
            let mut found = Vec::new();
            uses(t, &mut found);
            for (g, args) in found {
                for (j, a) in args.iter().enumerate() {
                    for (i, p) in tps.iter().enumerate() {
                        if holds(a, p) {
                            let growing = !matches!(a, Type::TypeParam(n) if n == p);
                            edges.push(((owner.to_string(), i), (g.clone(), j), growing, span, field.to_string(), fmt_type(&Type::Class(g.clone(), args.clone()))));
                        }
                    }
                }
            }
        };
        for stmt in stmts {
            match &stmt.kind {
                HirStmtKind::ClassDef(c) if !c.type_params.is_empty() => {
                    let tps: Vec<String> = c.type_params.iter().map(|p| p.name.clone()).collect();
                    for f in &c.fields {
                        link(&c.name, &tps, &format!("field `{}` of `{}`", f.name, c.name), &self.resolve_type(&f.ty, &tps), f.span, &mut edges);
                    }
                }
                HirStmtKind::EnumDef(e) if !e.type_params.is_empty() => {
                    let tps: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
                    for v in &e.variants {
                        for pt in &v.payload {
                            link(&e.name, &tps, &format!("variant `{}` of `{}`", v.name, e.name), &self.resolve_type(pt, &tps), stmt.span, &mut edges);
                        }
                    }
                }
                _ => {}
            }
        }
        let reaches = |from: &Node, to: &Node| -> bool {
            let mut seen: HashSet<Node> = HashSet::new();
            let mut todo = vec![from.clone()];
            while let Some(n) = todo.pop() {
                if &n == to {
                    return true;
                }
                if seen.insert(n.clone()) {
                    todo.extend(edges.iter().filter(|e| e.0 == n).map(|e| e.1.clone()));
                }
            }
            false
        };
        for (from, to, growing, span, field, shown) in &edges {
            if *growing && reaches(to, from) {
                return Err(self.err(
                    format!(
                        "{} uses `{}`, which leads back to `{}` at a larger type argument: `{}` would need instances at ever larger types (a generic class or enum is made once per type argument)",
                        field, shown, from.0, from.0
                    ),
                    *span,
                ));
            }
        }
        Ok(())
    }

    fn collect_stmt(&mut self, stmt: &HirStmt) -> CResult<()> {
        match &stmt.kind {
            HirStmtKind::ClassDef(s) => {
                self.classes.insert(s.name.clone(), s.clone());
                self.constructors.insert(s.name.clone(), ConstructorKind::Class);
                self.class_files.insert(s.name.clone(), stmt.span.file);
                self.define(&s.name, Type::Type);
                let mut seen_private = false;
                // (a `@c_layout` class's fields: collect_layouts)
                let layout = is_c_layout(s);
                for f in s.fields.iter().filter(|_| !layout) {
                    let tp_names: Vec<String> = s.type_params.iter().map(|p| p.name.clone()).collect();
                    self.validate_type(&self.resolve_type(&f.ty, &tp_names), f.span)?;
                    if f.private {
                        if f.default.is_none() {
                            return Err(self.err(
                                format!("private field `{}` of `{}` needs a default value (`{}: ... = ...`)", f.name, s.name, f.name),
                                f.span,
                            ));
                        }
                        seen_private = true;
                    } else if seen_private {
                        return Err(self.err(
                            format!("public field `{}` of `{}` must come before the private fields (the public constructor takes the public fields, in order)", f.name, s.name),
                            f.span,
                        ));
                    }
                }
                self.collect_methods(&s.name, &s.type_params, &s.methods)?;
            }
            HirStmtKind::EnumDef(e) => {
                self.enums.insert(e.name.clone(), e.clone());
                self.define(&e.name, Type::Type);
                let etp_names: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
                for v in &e.variants {
                    for pt in &v.payload {
                        self.validate_type(&self.resolve_type(pt, &etp_names), stmt.span)?;
                    }
                    self.constructors.insert(v.name.clone(), ConstructorKind::Variant);
                    self.define(&v.name, Type::Type);
                }
                self.collect_methods(&e.name, &e.type_params, &e.methods)?;
            }
            HirStmtKind::TraitDef(t) => {
                self.traits.push(t.name.clone());
                self.trait_defs.insert(t.name.clone(), t.clone());
                // a trait method's parameters, keyed "Trait.method": the
                // keywords and defaults of a call on a bounded receiver
                for item in &t.items {
                    if let crate::ast::TraitItem::FuncSig { name, params, .. } = item {
                        self.param_names.insert(format!("{}.{}", t.name, name), normal_param_names(params));
                        self.param_defaults.insert(format!("{}.{}", t.name, name), normal_param_defaults(params));
                    }
                }
            }
            HirStmtKind::FuncDef(f) => {
                for d in &f.decorators {
                    if d.name == "constructor" {
                        self.check_constructor_decorator(f, d, stmt.span)?;
                    }
                }
                let sig = self.func_sig(f, stmt.span)?;
                let defaults: Vec<(String, TypeExpr)> = f.type_params.iter().filter_map(|p| p.default.clone().map(|d| (p.name.clone(), d))).collect();
                if !defaults.is_empty() {
                    self.fn_type_defaults.insert(f.name.clone(), defaults);
                }
                // a static method (lifted to `C.make`, src/hir.rs) under
                // `@trait(T)`: C implements T
                if let (true, Some(t), Some((owner, m))) =
                    (crate::hir::is_static_method(f), Self::method_trait(&f.decorators), f.name.rsplit_once('.'))
                {
                    self.static_trait_impl(&t, owner, m, f, &sig, stmt.span)?;
                }
                self.functions.insert(f.name.clone(), sig.clone());
                self.param_names.insert(f.name.clone(), normal_param_names(&f.params));
                self.param_defaults.insert(f.name.clone(), normal_param_defaults(&f.params));
                if crate::hir::body_yields(&f.body) {
                    self.generators.insert(f.name.clone());
                }
                // a kernel function runs on the GPU only, called from kernels
                let is_kernel = f.decorators.iter().any(|d| d.name == "kernel");
                if is_kernel && !crate::mir_wgsl::kernel_entry(&f.ret) {
                    self.kernel_fns.insert(f.name.clone());
                }
                // a @kernel entry point also defines `<name>__wgsl() -> str`
                // (the MIR pass emits it, returning the kernel's WGSL
                // source); its `<name>__params` is a function of the module
                if is_kernel && crate::mir_wgsl::kernel_entry(&f.ret) {
                    let wgsl_name = format!("{}__wgsl", f.name);
                    let wgsl_sig = FuncSig {
                        type_params: vec![],
                        value_params: vec![],
                        bounds: Default::default(),
                        params: vec![],
                        param_quals: vec![],
                        ret: Type::Str,
                        throws: vec![],
                        is_async: false,
                        returns_ref: false,
                    };
                    self.functions.insert(wgsl_name.clone(), wgsl_sig.clone());
                    self.define(&wgsl_name, Type::Function(vec![], Box::new(Type::Str)));
                }
                let positional = self.positional_param_throws(&f.params);
                self.fn_sig_param_throws.insert(f.name.clone(), positional);
                // define the name with the type params instantiated to fresh
                // variables; `define` generalizes them, so the function is
                // polymorphic when used as a value (`f = identity`)
                let ft = self.instantiate(
                    &fn_value_type(&sig.params, &sig.param_quals, &sig.ret),
                    &sig.type_params,
                );
                self.define(&f.name, ft);
            }
            HirStmtKind::Extern { fns, .. } => {
                for f in fns {
                    let sig = self.extern_sig(f, stmt.span)?;
                    // FFI-safe types only (spec/ownership.md §9)
                    for t in sig.params.iter().chain(std::iter::once(&sig.ret)) {
                        if !is_ffi_safe(&self.resolve(t)) {
                            return Err(self.err(
                                format!(
                                    "`{}` is not FFI-safe in `extern \"C\"` function `{}` (allowed: int, float, the fixed widths but float16 and bfloat16, bool, str, ptr[T], none)",
                                    self.fmt(t),
                                    f.name
                                ),
                                stmt.span,
                            ));
                        }
                    }
                    self.externs.insert(f.name.clone());
                    self.functions.insert(f.name.clone(), sig.clone());
                    self.define(&f.name, Type::Function(sig.params.clone(), Box::new(sig.ret)));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A trait's function declared `-> Never` is so in every type that
    /// implements it: generic code runs nothing after its call.
    fn check_never_impl(&self, t: &str, owner: &str, m: &str, ret: &Type, span: Span) -> CResult<()> {
        let declared = self.trait_defs.get(t).and_then(|td| {
            td.items.iter().find_map(|it| match it {
                crate::ast::TraitItem::FuncSig { name, ret, .. } if name == m => ret.as_ref(),
                _ => None,
            })
        });
        let never = declared.is_some_and(|r| matches!(self.resolve_type(r, &[]), Type::Never));
        if never && !matches!(ret, Type::Never) {
            return Err(self.err(
                format!("`{0}.{1}` implements `{2}.{1}`, which does not return: declare it `-> Never`", owner, m, t),
                span,
            ));
        }
        Ok(())
    }

    /// A static method `owner.m` under `@trait(t)`: `Default`'s is
    /// `@staticmethod def default() -> C`; a program's trait declares a
    /// function `m` without `self` with as many parameters.
    fn static_trait_impl(&mut self, t: &str, owner: &str, m: &str, f: &HirFunc, sig: &FuncSig, span: Span) -> CResult<()> {
        if t == "Default" {
            let own = self.classes.get(owner).map(|c| c.type_params.len()).or_else(|| self.enums.get(owner).map(|e| e.type_params.len()));
            let ok = m == "default"
                && sig.params.is_empty()
                && match self.resolve(&sig.ret) {
                    Type::Class(n, args) | Type::Enum(n, args) => n == owner && Some(args.len()) == own,
                    _ => false,
                };
            if !ok {
                return Err(self.err(format!("a Default impl is `@trait(Default) @staticmethod def default() -> {}` (found `{}`)", owner, m), span));
            }
        } else if let Some(td) = self.trait_defs.get(t) {
            let declared = td.items.iter().find_map(|it| match it {
                crate::ast::TraitItem::FuncSig { name, params, .. } if name == m => Some(params.len()),
                _ => None,
            });
            match declared {
                Some(n) if n == f.params.len() => {}
                Some(n) => {
                    return Err(self.err(
                        format!("`{}.{}` implements `{}.{}` with {} parameter(s), the trait declares {}: an implementation takes the trait's parameters", owner, m, t, m, f.params.len(), n),
                        span,
                    ))
                }
                None => return Err(self.err(format!("trait `{}` declares no function `{}`", t, m), span)),
            }
        }
        self.check_never_impl(t, owner, m, &sig.ret, span)?;
        self.trait_impls.entry((t.to_string(), owner.to_string())).or_default();
        Ok(())
    }

    /// The trait a method implements, from its `@trait(Name)` decorator.
    fn method_trait(decorators: &[Decorator]) -> Option<String> {
        decorators
            .iter()
            .find(|d| d.name == "trait")
            .and_then(|d| d.arg.as_ref().map(type_expr_name))
    }

    /// `throws` on what is called where no call is written, by `print`, a
    /// container's copy or a scope's end: nothing there declares or
    /// catches the error.
    fn reject_unseen_throws(&self, of: Option<&str>, sig: &MethodSig, span: Span) -> CResult<()> {
        match of {
            Some(t @ ("Hash" | "Display" | "Clone" | "Drop" | "Error")) if !sig.throws.is_empty() => {
                Err(self.err(format!("a `{}` impl cannot declare `throws`: it is called where no call is written\n  help: handle the error in it, or panic", t), span))
            }
            _ => Ok(()),
        }
    }

    /// Register the methods of a class/enum body: inherent methods and
    /// trait impls (via `@trait(Name)` decorators). The class's type
    /// params are in scope for the method signatures.
    fn collect_methods(
        &mut self,
        type_name: &str,
        class_params: &[TypeParam],
        methods: &[HirStmt],
    ) -> CResult<()> {
        for method in methods {
            match &method.kind {
                HirStmtKind::FuncDef(f) => {
                    let sig = self.method_sig(f, class_params, method.span)?;
                    let of = Self::method_trait(&f.decorators).or_else(|| (f.name == "drop").then(|| "Drop".to_string()));
                    self.reject_unseen_throws(of.as_deref(), &sig, method.span)?;
                    self.param_names.insert(format!("{}.{}", type_name, f.name), normal_param_names(&f.params));
                    let positional = self.positional_param_throws(&f.params);
                    self.fn_sig_param_throws.insert(format!("{}.{}", type_name, f.name), positional);
                    self.param_defaults.insert(format!("{}.{}", type_name, f.name), normal_param_defaults(&f.params));
                    match Self::method_trait(&f.decorators) {
                        Some(t) if t == "Default" => {
                            return Err(self.err(
                                format!("a Default impl is `@trait(Default) @staticmethod def default() -> {}`: a static method, without `self`", type_name),
                                method.span,
                            ));
                        }
                        Some(t) => {
                            // Display (spec/types.md): `def fmt(self) -> str`
                            if t == "Display" {
                                let ok = f.name == "fmt"
                                    && sig.params.is_empty()
                                    && matches!(sig.receiver, ReceiverKind::Shared)
                                    && matches!(self.resolve(&sig.ret), Type::Str);
                                if !ok {
                                    return Err(self.err(
                                        format!(
                                            "a Display impl is `def fmt(self) -> str` (found `{}` with {} parameter(s))",
                                            f.name,
                                            sig.params.len()
                                        ),
                                        method.span,
                                    ));
                                }
                            }
                            // no impl-vs-trait throws check: the impl's
                            // throws set is checked at direct call sites,
                            // the trait's at generic (`T: Trait`) call
                            // sites. An impl may declare throws the trait
                            // lacks (fallible operators): its type does
                            // not satisfy the bound then
                            // (check_impl_throws); an impl may also
                            // declare fewer (it just never raises).
                            // an implementation takes the trait's parameters
                            // exactly: generic code (`T: Trait`) calls it with
                            // those, so an extra one (even defaulted) would go
                            // without its value
                            if let Some(td) = self.trait_defs.get(&t) {
                                let declared = td.items.iter().find_map(|it| match it {
                                    crate::ast::TraitItem::FuncSig { name, params, .. } if *name == f.name => Some(params.len()),
                                    _ => None,
                                });
                                if let Some(n) = declared {
                                    if n != f.params.len() {
                                        return Err(self.err(
                                            format!(
                                                "`{}.{}` implements `{}.{}` with {} parameter(s), the trait declares {}: an implementation takes the trait's parameters (add another method for more)",
                                                type_name,
                                                f.name,
                                                t,
                                                f.name,
                                                f.params.len(),
                                                n
                                            ),
                                            method.span,
                                        ));
                                    }
                                }
                            }
                            self.check_never_impl(&t, type_name, &f.name, &sig.ret, method.span)?;
                            self.trait_impls
                                .entry((t, type_name.to_string()))
                                .or_default()
                                .insert(f.name.clone(), sig);
                        }
                        None => {
                            self.inherent
                                .entry(type_name.to_string())
                                .or_default()
                                .insert(f.name.clone(), sig);
                        }
                    }
                }
                HirStmtKind::OperatorDef { op, params, ret, throws, decorators, .. } => {
                    let t = Self::method_trait(decorators).ok_or_else(|| {
                        self.err("operator defs must declare a trait: `@trait(Name)`", method.span)
                    })?;
                    if t == "Compare" {
                        return Err(self.err(format!("a `Compare` impl is a comparison (`==`, `!=`, `<`, `<=`, `>`, `>=`), not `{}`", op_symbol(*op)), method.span));
                    }
                    // a unary operator takes `self` alone and cannot fail
                    if t == "Neg" || t == "BitNot" {
                        if params.len() != 1 {
                            return Err(self.err(format!("a `{}` impl takes `self` alone: `operator {}(self)`", t, op_symbol(*op)), method.span));
                        }
                        if !throws.is_empty() {
                            return Err(self.err(format!("a `{}` impl cannot declare `throws`", t), method.span));
                        }
                    }
                    let sig = self.operator_sig(params, ret, throws, class_params, method.span)?;
                    self.reject_unseen_throws(Some(&t), &sig, method.span)?;
                    // no impl-vs-trait throws check (see the FuncDef arm
                    // above): a fallible operator declares throws the
                    // trait lacks; direct call sites check the impl's set
                    self.trait_impls
                        .entry((t, type_name.to_string()))
                        .or_default()
                        .insert(op_symbol(*op).to_string(), sig);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn param_types(&self, params: &[Param], type_params: &[String], span: Span) -> CResult<Vec<Type>> {
        let mut out = Vec::new();
        for p in params {
            match &p.kind {
                ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn => {
                    // self: bound by the impl; represented as Any here
                    out.push(Type::Any);
                }
                ParamKind::Normal { ty, .. } => match ty {
                    // `T` / `var T` / `own T` params bind a `T`
                    // (the borrow/ownership is implicit at use sites)
                    Some(t) => out.push(unwrap_qualifier(&self.resolve_type(t, type_params))),
                    None => {
                        return Err(self.err("function parameters must be annotated", span));
                    }
                },
            }
        }
        Ok(out)
    }

    /// Collect the trait bounds of a type parameter list:
    /// `T: Display + Copy` → `T → [("Display", []), ("Copy", [])]`.
    fn collect_bounds(&self, type_params: &[TypeParam], tp_names: &[String]) -> HashMap<String, Bounds> {
        let mut out = HashMap::new();
        for tp in type_params {
            let bounds: Bounds = tp
                .bounds
                .iter()
                .map(|b| {
                    let name = type_expr_name(b);
                    let args = match b {
                        TypeExpr::Generic { args, .. } => args
                            .iter()
                            .map(|a| self.resolve_type(a, tp_names))
                            .collect(),
                        _ => vec![],
                    };
                    (name, args)
                })
                .collect();
            if !bounds.is_empty() {
                out.insert(tp.name.clone(), bounds);
            }
        }
        out
    }

    /// How each parameter takes its argument, from its type annotation.
    fn param_quals_of(params: &[Param]) -> Vec<ParamQual> {
        params
            .iter()
            .map(|p| match &p.kind {
                ParamKind::SelfRef => ParamQual::Shared,
                ParamKind::SelfMut => ParamQual::MutRef,
                ParamKind::SelfOwn => ParamQual::Own,
                ParamKind::Normal { ty, .. } => match ty {
                    Some(TypeExpr::Own(_)) => ParamQual::Own,
                    Some(TypeExpr::MutRef(_)) => ParamQual::MutRef,
                    _ => ParamQual::Shared,
                },
            })
            .collect()
    }

    /// The names a local's annotation may use as parameters: the type
    /// parameters in scope and the value parameters (`N` of
    /// `def f[T, N: int](a: simd[T, N])`: `var b: simd[T, N]` is the
    /// signature's type).
    fn annotation_params(&self) -> Vec<String> {
        let mut names = self.current_type_params.clone();
        names.extend(self.current_value_params.iter().filter(|n| !names.contains(n)).cloned().collect::<Vec<_>>());
        names
    }

    /// The value parameters of a parameter list (`K: int`: bounded by
    /// one scalar type) and the type parameters (the rest).
    pub(crate) fn split_value_params(&self, tps: &[TypeParam]) -> (Vec<TypeParam>, Vec<(String, Type)>) {
        let mut types = Vec::new();
        let mut values = Vec::new();
        for tp in tps {
            let scalar = match tp.bounds.as_slice() {
                [TypeExpr::Name(n)] => match self.resolve_type(&TypeExpr::Name(n.clone()), &[]) {
                    t @ (Type::Int | Type::Bool | Type::Char | Type::Num(_)) => Some(t),
                    _ => None,
                },
                _ => None,
            };
            match scalar {
                Some(t) => values.push((tp.name.clone(), t)),
                None => types.push(tp.clone()),
            }
        }
        (types, values)
    }

    /// A `@kernel def` entry point: its parameters are GPU buffers (`var`
    /// on a `GpuBuffer` the kernel writes), workgroup arrays, at most one
    /// invocation id of each kind and scalars (one 32-bit parameter word
    /// each), its result is `none`, it declares no `throws` and has no
    /// type parameters (kernels are monomorphic).
    fn check_kernel_sig(&mut self, f: &HirFunc, sig: &FuncSig, span: Span) -> CResult<()> {
        if !f.type_params.is_empty() {
            return Err(self.err(format!("@kernel `{}` cannot have type parameters (kernels are monomorphic)", f.name), span));
        }
        if !sig.throws.is_empty() {
            return Err(self.err(format!("@kernel `{}` cannot declare `throws` (a kernel has no error channel)", f.name), span));
        }
        if let Some(r) = &f.ret {
            if self.resolve_type(r, &[]) != Type::None {
                return Err(self.err(format!("@kernel `{}` must return `none`", f.name), span));
            }
        }
        let mut ids_seen: Vec<&'static str> = Vec::new();
        for (p, t) in f.params.iter().zip(sig.params.iter()) {
            // a scalar, written by its type's name: one parameter word
            // (the `<name>__params` companion converts it)
            if let ParamKind::Normal { ty: Some(te), .. } = &p.kind {
                if crate::mir_wgsl::scalar_word(te).is_some() {
                    continue;
                }
            }
            let t = self.resolve(t);
            let pname = match &p.kind {
                ParamKind::Normal { name, .. } => name.clone(),
                _ => "self".to_string(),
            };
            if self.check_kernel_binding(f, p, &pname, &t, span)? {
                continue;
            }
            match &t {
                Type::Simd(lane, n) if matches!(&**lane, Type::Int | Type::Num(crate::num::Num::U32)) && matches!(&**n, Type::Const(c) if *c == 4) => {
                    // the id is chosen by the parameter's name: local_id,
                    // group_id, else the global invocation id
                    let kind = match pname.as_str() {
                        "local_id" => "local",
                        "group_id" => "group",
                        _ => "global",
                    };
                    if ids_seen.contains(&kind) {
                        return Err(self.err(format!("@kernel `{}`: at most one {} id parameter", f.name, kind), span));
                    }
                    ids_seen.push(kind);
                }
                other => {
                    let unqual = match other {
                        Type::MutRef(x) | Type::Ref(x) | Type::Own(x) => self.resolve(x),
                        x => x.clone(),
                    };
                    if matches!(unqual, Type::Int | Type::Float | Type::Bool | Type::Char | Type::Num(_)) {
                        return Err(self.err(format!("@kernel `{}`: parameter `{}` has type `{}`: a kernel's scalar parameter is one 32-bit word, of type int (int32 in the kernel), float (float32 in the kernel), bool, int32, uint32 or float32 (a uint64 is two words), written by that name", f.name, pname, self.fmt(other)), span));
                    }
                    return Err(self.err(format!("@kernel `{}`: parameter `{}` has type `{}`, but a kernel takes GpuBuffer[T] (`var GpuBuffer[T]` for one it writes), AtomicBuffer[T], Workgroup[T, N], simd[int, 4] ids (local_id, group_id, or the global one) and the scalars int, float, bool, int32, uint32, float32 and uint64", f.name, pname, self.fmt(other)), span));
                }
            }
        }
        Ok(())
    }

    /// A kernel parameter bound to memory the kernel does not own: a
    /// GpuBuffer (`var` on one the kernel writes), an AtomicBuffer, a
    /// Workgroup array. Its rules, for an entry point and a kernel
    /// function alike; Ok(false) for a parameter of another type.
    fn check_kernel_binding(&mut self, f: &HirFunc, p: &Param, pname: &str, t: &Type, span: Span) -> CResult<bool> {
        // `var` (written in the parameter's annotation; the signature's
        // type is the bare one) on a GpuBuffer: the kernel writes it
        // (bound read_write). An AtomicBuffer is written by its methods
        // and always bound read_write, as std.sync's `Atomic` is
        // changed without `var`; a Workgroup array is the workgroup's
        // own memory, no binding: neither takes `var`
        if let (ParamKind::Normal { ty: Some(TypeExpr::MutRef(_)), .. }, Type::Class(n, _)) = (&p.kind, t) {
            if n == "AtomicBuffer" || n == "Workgroup" {
                let (what, why) = if n == "AtomicBuffer" {
                    ("an AtomicBuffer", "its methods write it (`store`, `add`, ...) and it is always bound read_write")
                } else {
                    ("a Workgroup array", "it is the workgroup's own memory, which the body writes as it writes a local")
                };
                return Err(self.err(
                    format!("@kernel `{}`: parameter `{}`: {} takes no `var`: {}\n  help: declare it `{}: {}`", f.name, pname, what, why, pname, self.fmt(t)),
                    span,
                ));
            }
        }
        match t {
            // atomics in workgroup memory are not in this step
            Type::Class(n, args) if n == "Workgroup" && matches!(args.first().map(|a| self.resolve(a)), Some(Type::Class(c, _)) if c == "AtomicBuffer" || c == "Atomic") => {
                return Err(self.err(format!("@kernel `{}`: parameter `{}`: atomics in workgroup memory are not in pat's kernels: a kernel's atomics are an AtomicBuffer parameter (storage)", f.name, pname), span));
            }
            // workgroup memory: Workgroup[T, N], T a WGSL scalar
            Type::Class(n, args) if n == "Workgroup" && args.len() == 2 => {
                let e = self.resolve(&args[0]);
                let ok = matches!(&e, Type::Num(k) if !matches!(k, crate::num::Num::BF16)) || matches!(&e, Type::Int | Type::Bool);
                if !ok || !matches!(self.resolve(&args[1]), Type::Const(c) if c > 0) {
                    return Err(self.err(format!("@kernel `{}`: Workgroup[T, N] takes a fixed-width numeric T and a positive N", f.name), span));
                }
                // a kernel computes in 32-bit words (`int` is int32 there)
                if let Some(fix) = kernel_word_fix(&e) {
                    return Err(self.err(format!("@kernel `{}`: parameter `{}`: Workgroup[{}, N] would compute in 32-bit words: {}", f.name, pname, self.fmt(&e), fix), span));
                }
            }
            // atomic words: AtomicBuffer[T], T uint32 or int32
            Type::Class(n, args) if n == "AtomicBuffer" && args.len() == 1 => {
                match self.resolve(&args[0]) {
                    Type::Num(crate::num::Num::U32 | crate::num::Num::I32) => {}
                    Type::Int => {
                        return Err(self.err(format!("@kernel `{}`: parameter `{}`: an AtomicBuffer holds 32-bit words and the host holds 8-byte ints: use AtomicBuffer[int32]", f.name, pname), span));
                    }
                    Type::Num(crate::num::Num::U64) => {
                        return Err(self.err(format!("@kernel `{}`: parameter `{}`: AtomicBuffer[{}]: atomics on 64-bit words are not in pat's kernels (Metal has only their max and min): an AtomicBuffer holds uint32 or int32", f.name, pname, self.fmt(&args[0])), span));
                    }
                    e => {
                        return Err(self.err(format!("@kernel `{}`: parameter `{}`: an AtomicBuffer holds uint32 or int32, not {}", f.name, pname, self.fmt(&e)), span));
                    }
                }
            }
            Type::Class(n, args) if n == "GpuBuffer" && args.len() == 1 => {
                let e = self.resolve(&args[0]);
                // float64 and bfloat16 are absent from WGSL; float16 is
                // f16 (with `enable f16;`), so a kernel may bind an
                // f16 buffer (e.g. for CoopMat loads)
                let ok = matches!(&e, Type::Num(k) if !matches!(k, crate::num::Num::BF16))
                    || matches!(&e, Type::Int | Type::Bool | Type::Char);
                if !ok {
                    return Err(self.err(format!("@kernel `{}`: GpuBuffer's element type must be a fixed-width numeric (not float/bfloat16), found `{}`", f.name, self.fmt(&e)), span));
                }
                // the kernel reads the buffer as 4-byte words (2 for
                // float16): an element of another width would be read
                // at the wrong place
                let fix = match &e {
                    Type::Int => Some("the host holds 8-byte ints, use GpuBuffer[int32]"),
                    Type::Bool => Some("WGSL's storage holds no bool, use GpuBuffer[uint32]"),
                    Type::Char => Some("the host holds 8-byte chars, use GpuBuffer[uint32]"),
                    other => kernel_word_fix(other),
                };
                if let Some(fix) = fix {
                    return Err(self.err(format!("@kernel `{}`: parameter `{}`: a kernel reads GpuBuffer[{}] as 32-bit words: {}", f.name, pname, self.fmt(&e), fix), span));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A kernel function (a `@kernel def` with a result): its parameters
    /// and its result are values of a kernel (int, float, bool, int32,
    /// uint32, float32, float16, a simd[T, 4] of those numbers), its
    /// parameters taken as values with literal defaults; besides them it
    /// takes its caller's buffers, AtomicBuffers and Workgroup arrays
    /// (`var GpuBuffer[T]` for a buffer it writes: WGSL has no buffer
    /// parameter, so the function is written once for each set of its
    /// caller's bindings it is called with); no id, no workgroup size, no
    /// `throws`, no type parameters. Its body follows an entry point's
    /// rules.
    fn check_kernel_fn_sig(&mut self, f: &HirFunc, sig: &FuncSig, span: Span) -> CResult<()> {
        if !f.type_params.is_empty() {
            return Err(self.err(format!("@kernel `{}` cannot have type parameters (kernels are monomorphic)", f.name), span));
        }
        if !sig.throws.is_empty() {
            return Err(self.err(format!("@kernel `{}` cannot declare `throws` (a kernel has no error channel)", f.name), span));
        }
        if f.decorators.iter().any(|d| d.name == "kernel" && d.arg.is_some()) {
            return Err(self.err(
                format!("@kernel `{}` returns a value, so it is a kernel function, called from kernels: it has no workgroup size (its caller's)", f.name),
                span,
            ));
        }
        let value = |c: &Self, t: &Type| -> bool {
            use crate::num::Num;
            let lane = |t: &Type| matches!(t, Type::Int | Type::Float | Type::Num(Num::I32 | Num::U32 | Num::F32 | Num::F16));
            match c.resolve(t) {
                Type::Bool | Type::Num(Num::U64) => true,
                Type::Simd(l, n) => lane(&c.resolve(&l)) && matches!(c.resolve(&n), Type::Const(4)),
                t => lane(&t),
            }
        };
        let kinds = "int (int32 in a kernel), float (float32 in a kernel), bool, int32, uint32, uint64, float32, float16 or a simd[T, 4] of those numbers but uint64";
        for (p, t) in f.params.iter().zip(sig.params.iter()) {
            let ParamKind::Normal { name, ty, default } = &p.kind else { continue };
            // the caller's memory: a buffer (read, or written when `var`),
            // an AtomicBuffer, a Workgroup array
            let rt = self.resolve(t);
            if !matches!(ty, Some(TypeExpr::Own(_) | TypeExpr::Ref(_))) && self.check_kernel_binding(f, p, name, &rt, span)? {
                if default.is_some() {
                    return Err(self.err(format!("@kernel `{}`: parameter `{}`: a buffer takes no default", f.name, name), span));
                }
                continue;
            }
            if matches!(ty, Some(TypeExpr::MutRef(_) | TypeExpr::Own(_) | TypeExpr::Ref(_))) {
                return Err(self.err(
                    format!("@kernel `{}`: parameter `{}`: a kernel function takes its scalars as values (a `var`, `own` or `ref` scalar would be the caller's place; `var` is a GpuBuffer's, one the function writes)", f.name, name),
                    span,
                ));
            }
            if !value(self, &rt) {
                return Err(self.err(
                    format!("@kernel `{}` returns a value, so it is a kernel function, called from kernels: its parameter `{}` has type `{}`, where it takes {}, or its caller's GpuBuffer, AtomicBuffer or Workgroup array", f.name, name, self.fmt(&rt), kinds),
                    span,
                ));
            }
            if let Some(d) = default {
                use crate::ast::ExprKind as K;
                let literal = match &d.kind {
                    K::Int(_) | K::Float(_) | K::Bool(_) => true,
                    K::UnaryOp { op: crate::ast::UnOp::Neg, operand } => matches!(&operand.kind, K::Int(_) | K::Float(_)),
                    _ => false,
                };
                if !literal {
                    return Err(self.err(format!("@kernel `{}`: parameter `{}`: a kernel function's default is a literal (another would be computed on the CPU)", f.name, name), d.span));
                }
            }
        }
        if !value(self, &sig.ret) {
            return Err(self.err(format!("@kernel `{}` returns `{}`, where a kernel function returns {}", f.name, self.fmt(&sig.ret), kinds), span));
        }
        Ok(())
    }

    fn func_sig(&mut self, f: &HirFunc, span: Span) -> CResult<FuncSig> {
        let (tps, value_params) = self.split_value_params(&f.type_params);
        let type_params: Vec<String> = tps.iter().map(|t| t.name.clone()).collect();
        let bounds = self.collect_bounds(&tps, &type_params);
        // the value parameters may appear in the signature's types
        // (`-> Matrix[R, C]`): a call substitutes its values
        let mut sig_names = type_params.clone();
        sig_names.extend(value_params.iter().map(|(n, _)| n.clone()));
        let params = self.param_types(&f.params, &sig_names, span)?;
        for t in &params {
            self.validate_type(t, span)?;
        }
        let param_quals = Self::param_quals_of(&f.params);
        // unannotated return types are inferred: a fresh var that `return`
        // statements unify with
        // `-> ref T`: the signature records the borrow (returns_ref) and
        // the unqualified T (what `return` statements and call sites see)
        let (ret, returns_ref) = match &f.ret {
            Some(TypeExpr::Ref(inner)) => (self.resolve_type(inner, &sig_names), true),
            Some(t) => (unwrap_qualifier(&self.resolve_type(t, &sig_names)), false),
            None => (self.fresh_var(), false),
        };
        self.validate_ret(&ret, span)?;
        if f.is_async && matches!(ret, Type::Never) {
            return Err(self.err(
                format!("`{}` is async: its result is what `await` gives, and `-> Never` is for a function called directly\n  help: declare `-> none`", f.name),
                span,
            ));
        }
        if f.is_export {
            if !f.throws.is_empty() {
                return Err(self.err(
                    format!("exported function `{}` cannot declare `throws` (C has no error channel)", f.name),
                    span,
                ));
            }
            // the C signature is the declaration's: nothing is inferred
            if f.ret.is_none() {
                return Err(self.err(
                    format!("exported function `{0}` declares no result type: write `-> none` (`export def {0}(...) -> none:`), or the type of the value it returns", f.name),
                    span,
                ));
            }
            for t in params.iter().chain(std::iter::once(&ret)) {
                if !is_ffi_safe(&self.resolve(t)) && !is_export_array(&self.resolve(t)) {
                    return Err(self.err(
                        format!(
                            "`{}` is not FFI-safe in exported function `{}` (allowed: int, float, the fixed widths but float16 and bfloat16, bool, str, ptr[T], none, and for a Python module ndarray[T, N] of a number type but bfloat16)",
                            self.fmt(t),
                            f.name
                        ),
                        span,
                    ));
                }
            }
        }
        let throws = self.resolve_throws(&f.throws, &type_params, span)?;
        self.reject_fault_param_throws(&f.params, span)?;
        Ok(FuncSig { value_params, type_params, bounds, params, param_quals, ret, throws, is_async: f.is_async, returns_ref })
    }

    /// Resolve a `throws` clause to types (and check each is an error type).
    fn resolve_throws(&mut self, throws: &[TypeExpr], type_params: &[String], span: Span) -> CResult<Vec<Type>> {
        let mut out = Vec::new();
        for t in throws {
            let resolved = self.resolve_type(t, type_params);
            self.validate_type(&resolved, span)?;
            self.reject_fault(&resolved, FaultUse::Throws, span)?;
            let is_error = match self.resolve(&resolved) {
                Type::Error(_) | Type::Any => true,
                Type::Class(name, _) => {
                    self.trait_impls.contains_key(&("Error".to_string(), name.clone()))
                }
                Type::TypeParam(_) => true, // `throws E` with `E: Error` — checked at use
                _ => false,
            };
            if !is_error {
                return Err(self.err(
                    format!("throws type must be an error type, found {}", self.fmt(&resolved)),
                    span,
                ));
            }
            out.push(resolved);
        }
        Ok(out)
    }

    /// The method signature for a class/enum body method. The class's
    /// type params are in scope for the signature; the sig's own
    /// `type_params` are the method's (class params are substituted with
    /// the receiver's type arguments at call sites).
    fn method_sig(&mut self, f: &HirFunc, class_params: &[TypeParam], span: Span) -> CResult<MethodSig> {
        let class_names: Vec<String> = class_params.iter().map(|p| p.name.clone()).collect();
        let mut all_names = class_names.clone();
        all_names.extend(f.type_params.iter().map(|t| t.name.clone()));
        let mut bounds = self.collect_bounds(class_params, &all_names);
        for (k, v) in self.collect_bounds(&f.type_params, &all_names) {
            bounds.entry(k).or_default().extend(v);
        }
        let type_params: Vec<String> = f.type_params.iter().map(|t| t.name.clone()).collect();
        let mut params = self.param_types(&f.params, &all_names, span)?;
        let mut param_quals = Self::param_quals_of(&f.params);
        let receiver = crate::ast::receiver_kind(&f.params);
        // drop the self parameter for the caller-facing signature
        if !params.is_empty() {
            params.remove(0);
            param_quals.remove(0);
        }
        for t in &params {
            self.validate_type(t, span)?;
        }
        let (ret, returns_ref) = match &f.ret {
            Some(TypeExpr::Ref(inner)) => (self.resolve_type(inner, &all_names), true),
            Some(t) => (self.resolve_type(t, &all_names), false),
            None => (self.fresh_var(), false),
        };
        self.validate_ret(&ret, span)?;
        let throws = self.resolve_throws(&f.throws, &all_names, span)?;
        self.reject_fault_param_throws(&f.params, span)?;
        Ok(MethodSig { type_params, bounds, params, param_quals, receiver, ret, throws, returns_ref })
    }

    fn operator_sig(
        &mut self,
        params: &[Param],
        ret: &Option<TypeExpr>,
        throws: &[TypeExpr],
        class_params: &[TypeParam],
        span: Span,
    ) -> CResult<MethodSig> {
        let class_names: Vec<String> = class_params.iter().map(|p| p.name.clone()).collect();
        let param_quals = Self::param_quals_of(params);
        let receiver = crate::ast::receiver_kind(params);
        let params = self.param_types(params, &class_names, span)?;
        let (ret, returns_ref) = match ret {
            Some(TypeExpr::Ref(inner)) => (self.resolve_type(inner, &class_names), true),
            Some(t) => (self.resolve_type(t, &class_names), false),
            None => (self.fresh_var(), false),
        };
        let throws = self.resolve_throws(throws, &class_names, span)?;
        Ok(MethodSig {
            type_params: vec![],
            bounds: HashMap::new(),
            params,
            param_quals,
            receiver,
            ret,
            throws,
            returns_ref,
        })
    }

    /// Substitute a class/enum's type params with the receiver's type
    /// arguments in a method signature (generic classes: `pair.first()`
    /// on `Pair[int, str]` substitutes `A := int, B := str`).
    fn substitute_class_params(&self, sig: &MethodSig, type_name: &str, args: &[Type]) -> MethodSig {
        let tp_names: Vec<String> = self
            .classes
            .get(type_name)
            .map(|d| d.type_params.iter().map(|p| p.name.clone()).collect())
            .or_else(|| {
                self.enums
                    .get(type_name)
                    .map(|d| d.type_params.iter().map(|p| p.name.clone()).collect())
            })
            .unwrap_or_default();
        if tp_names.is_empty() {
            return sig.clone();
        }
        let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
        MethodSig {
            type_params: sig.type_params.clone(),
            bounds: sig.bounds.clone(),
            params: sig.params.iter().map(|t| self.substitute(t, &mapping)).collect(),
            param_quals: sig.param_quals.clone(),
            receiver: sig.receiver,
            ret: self.substitute(&sig.ret, &mapping),
            throws: sig.throws.iter().map(|t| self.substitute(t, &mapping)).collect(),
            returns_ref: sig.returns_ref,
        }
    }

    fn extern_sig(&self, f: &ExternFn, span: Span) -> CResult<FuncSig> {
        self.in_extern.set(true);
        let params = self.param_types(&f.params, &[], span);
        self.in_extern.set(false);
        let params = params?;
        // `own ptr[T]` returns: the ownership is the FFI kind's business
        // (freed on drop); the type is the pointer
        self.in_extern.set(true);
        let ret = match &f.ret {
            Some(t) => unwrap_qualifier(&self.resolve_type(t, &[])),
            None => Type::None,
        };
        self.in_extern.set(false);
        for t in &params {
            self.validate_type(t, span)?;
        }
        self.validate_ret(&ret, span)?;
        let param_quals = Self::param_quals_of(&f.params);
        Ok(FuncSig { value_params: vec![], type_params: vec![], bounds: HashMap::new(), params, param_quals, ret, throws: vec![], is_async: false, returns_ref: false })
    }

    /// Parameter defaults: each is an expression of its parameter's
    /// type, checked in the module's scope (it is evaluated afresh at
    /// every call that omits it); once a parameter has a default, every
    /// later one has one too (a positional call fills them in order).
    fn check_defaults<'p>(&mut self, params: impl Iterator<Item = (&'p Param, Type)>) -> CResult<()> {
        let mut defaulted: Option<String> = None;
        for (p, t) in params {
            let ParamKind::Normal { name, default, .. } = &p.kind else { continue };
            match default {
                Some(d) => {
                    let e = crate::hir::lower_standalone_expr(d).map_err(|e| self.err(e.message, d.span))?;
                    let dt = self.check_expr(&e)?;
                    self.unify(&unwrap_qualifier(&t), &dt, d.span)?;
                    defaulted = Some(name.clone());
                }
                None => {
                    if let Some(prev) = &defaulted {
                        return Err(self.err(
                            format!(
                                "parameter `{}` has no default but follows `{}`, which has one\n  help: put the parameters with a default last",
                                name, prev
                            ),
                            Span::default(),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// A function with a declared result other than none returns a value
    /// on every path: one that can reach the end of `body` is the error,
    /// at the statement where that path goes on to the end. `name` is the
    /// function as the message names it (`` `f` ``, `` `A.get` ``).
    fn require_return(&self, name: &str, declared: bool, ret: &Type, body: &[HirStmt], at: Span) -> CResult<()> {
        if !declared {
            return Ok(());
        }
        let ret = self.resolve(ret);
        if matches!(ret, Type::None) {
            return Ok(());
        }
        match flow::open_path(&self.expr_types, body, at) {
            None => Ok(()),
            Some(p) if matches!(ret, Type::Never) => Err(self.err(
                format!(
                    "{} is declared `-> Never` and can reach its end: {}\n  help: every path ends in a `panic(...)`, a `raise`, a `while true` loop no `break` leaves, or a call of a function that does not return (`exit`, a `-> Never` one)",
                    name,
                    p.how.replace("nothing returns after", "the path goes on after")
                ),
                p.span,
            )),
            Some(p) => Err(self.err(
                format!(
                    "{} can reach its end without a `return`: {}\n  help: every path of a function with a result (`-> {}`) ends in a `return` of its value, a `raise` or a `panic(...)`",
                    name, p.how, self.fmt(&ret)
                ),
                p.span,
            )),
        }
    }

    /// Where a generator may be: the message for one elsewhere.
    const GENERATOR_PLACE: &'static str = "`yield` is for module-level functions: a method or a nested function cannot be a generator (call a module-level generator from it)";

    /// A generator's item type: the `T` of its declared `-> Iterator[T]`.
    fn generator_item(&mut self, f: &HirFunc, sig: &FuncSig, span: Span) -> CResult<Type> {
        if f.is_async {
            return Err(self.err("an `async def` cannot yield (a generator is a plain `def` returning `Iterator[T]`)".to_string(), span));
        }
        match self.resolve(&sig.ret) {
            Type::Class(n, args) if n == "Iterator" && f.ret.is_some() => Ok(args.first().cloned().unwrap_or(Type::Any)),
            _ => Err(self.err(
                format!("`{}` yields: a generator declares `-> Iterator[T]`, T the type of the values it yields", f.name),
                span,
            )),
        }
    }

    // ----- checking -----

    /// A type parameter's default satisfies its bounds (`[V: Clone =
    /// CellVal]`: CellVal is Clone).
    fn check_type_param_defaults(&mut self, tps: &[TypeParam], span: Span) -> CResult<()> {
        let names: Vec<String> = tps.iter().map(|p| p.name.clone()).collect();
        for p in tps {
            let Some(d) = &p.default else { continue };
            let t = self.resolve_type(d, &names);
            self.validate_type(&t, span)?;
            for b in &p.bounds {
                let bname = type_expr_name(b);
                if matches!(t, Type::TypeParam(_)) {
                    continue;
                }
                if !self.type_satisfies_bound(&t, &bname) {
                    return Err(self.err(
                        format!("the default `{}` of `{}` does not satisfy its bound `{}`", self.fmt(&t), p.name, bname),
                        span,
                    ));
                }
                self.check_impl_throws(&t, &bname, span)?;
            }
        }
        Ok(())
    }

    fn check_top_stmt(&mut self, stmt: &HirStmt) -> CResult<()> {
        self.closure_reads.retain(|_, (top, _)| *top);
        if let HirStmtKind::FuncDef(HirFunc { type_params, .. }) | HirStmtKind::ClassDef(HirClass { type_params, .. }) | HirStmtKind::EnumDef(HirEnum { type_params, .. }) = &stmt.kind {
            self.check_type_param_defaults(type_params, stmt.span)?;
        }
        match &stmt.kind {
            HirStmtKind::FuncDef(f) => {
                let sig = self.functions.get(&f.name).cloned().unwrap();
                let is_kernel = f.decorators.iter().any(|d| d.name == "kernel");
                if is_kernel && crate::mir_wgsl::kernel_entry(&f.ret) {
                    self.check_kernel_sig(f, &sig, stmt.span)?;
                    self.kernels.insert(f.name.clone());
                } else if is_kernel {
                    self.check_kernel_fn_sig(f, &sig, stmt.span)?;
                }
                self.check_defaults(
                    f.params.iter().filter(|p| matches!(p.kind, ParamKind::Normal { .. })).zip(sig.params.iter().cloned()),
                )
                .map_err(|e| if e.span == Span::default() { self.err(e.message, stmt.span) } else { e })?;
                self.push_scope();
                // a value parameter is a constant of its type in the body
                for (name, t) in &sig.value_params {
                    self.define_mono(name, t.clone());
                }
                let saved_values = std::mem::replace(
                    &mut self.current_value_params,
                    sig.value_params.iter().map(|(n, _)| n.clone()).collect(),
                );
                for (p, t) in f.params.iter().zip(sig.params.iter()) {
                    if let ParamKind::Normal { name, .. } = &p.kind {
                        self.define_mono(name, t.clone());
                    }
                }
                self.define_mono("self", Type::Any);
                let saved_ret = self.current_ret.clone();
                let saved_bounds = std::mem::take(&mut self.current_bounds);
                // a function body is its own error boundary: its declared
                // `throws` set, no enclosing `try` catches
                let saved_throws = std::mem::replace(&mut self.current_throws, sig.throws.clone());
                let saved_catches = std::mem::take(&mut self.catch_stack);
                let fn_params = self.fn_param_throws(&f.params);
                let saved_fn_params = std::mem::replace(&mut self.current_fn_params, fn_params);
                self.current_bounds = sig.bounds.clone();
                let saved_tps = std::mem::replace(&mut self.current_type_params, sig.type_params.clone());
                self.current_ret = Some(sig.ret.clone());
                // a generator: its `yield`s give items of the declared
                // `Iterator[T]`, its `return` ends it (no value)
                let saved_yield = self.current_yield.take();
                if self.generators.contains(&f.name) {
                    let item = self.generator_item(f, &sig, stmt.span)?;
                    self.current_yield = Some(item);
                    self.current_ret = Some(Type::None);
                }
                let saved_kernel = self.in_kernel;
                if is_kernel {
                    self.in_kernel += 1;
                }
                let result = self.check_stmts(&f.body);
                let result = result.and_then(|_| {
                    let generator = self.generators.contains(&f.name);
                    self.require_return(&format!("`{}`", f.name), f.ret.is_some() && !generator, &sig.ret, &f.body, stmt.span)
                });
                self.current_yield = saved_yield;
                // an unannotated result no `return` gave a value: none (a
                // generic instance over the function's type needs it)
                if f.ret.is_none() {
                    if let Type::Var(_) = self.resolve(&sig.ret) {
                        let _ = self.unify(&sig.ret, &Type::None, stmt.span);
                    }
                }
                self.in_kernel = saved_kernel;
                self.current_type_params = saved_tps;
                self.current_value_params = saved_values;
                self.current_fn_params = saved_fn_params;
                self.current_ret = saved_ret;
                self.current_bounds = saved_bounds;
                self.current_throws = saved_throws;
                self.catch_stack = saved_catches;
                if result.is_ok() {
                    let returns_ref = matches!(f.ret, Some(TypeExpr::Ref(_)));
                    borrow::check_body(self, &f.body, &f.params, returns_ref, is_kernel)?;
                }
                self.pop_scope();
                result?;
                // fill in the inferred return type
                let resolved_ret = self.functions.get(&f.name).map(|s| self.resolve(&s.ret));
                if let Some(resolved) = resolved_ret {
                    if let Some(s) = self.functions.get_mut(&f.name) {
                        s.ret = resolved;
                    }
                    // re-define the name with the resolved type (the
                    // collect-time scheme still has the unbound return var)
                    let sig = self.functions.get(&f.name).cloned().unwrap();
                    let ft = self.instantiate(
                        &fn_value_type(&sig.params, &sig.param_quals, &sig.ret),
                        &sig.type_params,
                    );
                    self.define(&f.name, ft);
                }
                Ok(())
            }
            HirStmtKind::ClassDef(c) => {
                // a class's fields and methods have distinct names: the
                // later of the two declarations is the error
                for m in &c.methods {
                    if let HirStmtKind::FuncDef(f) = &m.kind {
                        if let Some(fd) = c.fields.iter().find(|fd| fd.name == f.name) {
                            let (at, other) = if (fd.span.line, fd.span.col) > (m.span.line, m.span.col) {
                                (fd.span, format!("the method `def {}` at line {}", f.name, m.span.line))
                            } else {
                                (m.span, format!("the field `{}` at line {}", f.name, fd.span.line))
                            };
                            return Err(self.err(
                                format!(
                                    "class `{}` declares `{}` twice: it is also {}\n  help: a class's fields and methods have distinct names: rename one",
                                    c.name, f.name, other
                                ),
                                at,
                            ));
                        }
                    }
                }
                // field defaults: type-checked against the field's type
                for f in &c.fields {
                    if let Some(d) = &f.default {
                        let e = crate::hir::lower_standalone_expr(d).map_err(|e| self.err(e.message, f.span))?;
                        let dt = self.check_expr(&e)?;
                        let tp_names: Vec<String> = c.type_params.iter().map(|p| p.name.clone()).collect();
                        let ft = self.resolve_type(&f.ty, &tp_names);
                        self.unify(&ft, &dt, f.span)?;
                    }
                }
                let self_type = Type::Class(
                    c.name.clone(),
                    c.type_params.iter().map(|p| Type::TypeParam(p.name.clone())).collect(),
                );
                self.check_body_methods(&self_type, &c.type_params, &c.methods)
            }
            HirStmtKind::EnumDef(e) => {
                let self_type = Type::Enum(
                    e.name.clone(),
                    e.type_params.iter().map(|p| Type::TypeParam(p.name.clone())).collect(),
                );
                self.check_body_methods(&self_type, &e.type_params, &e.methods)
            }
            // top-level statements are checked in the global scope by
            // check_module (bindings persist across statements)
            _ => self.check_stmt(stmt),
        }
    }

    /// Check the bodies of a class/enum's methods. `self` is bound to the
    /// class/enum type; the type's params and their bounds are in scope.
    fn check_body_methods(
        &mut self,
        self_type: &Type,
        type_params: &[TypeParam],
        methods: &[HirStmt],
    ) -> CResult<()> {
        let tp_names: Vec<String> = type_params.iter().map(|p| p.name.clone()).collect();
        // the type's value parameters are constants in its methods
        let (only_types, class_values) = self.split_value_params(type_params);
        let class_bounds = self.collect_bounds(&only_types, &tp_names);
        let type_name = match self_type {
            Type::Class(n, _) | Type::Enum(n, _) => n.clone(),
            _ => return Ok(()),
        };
        let saved_values = std::mem::replace(
            &mut self.current_value_params,
            class_values.iter().map(|(n, _)| n.clone()).collect(),
        );
        let r = self.check_body_methods_in(self_type, &class_values, class_bounds, &tp_names, &type_name, methods);
        self.current_value_params = saved_values;
        r
    }

    fn check_body_methods_in(
        &mut self,
        self_type: &Type,
        class_values: &[(String, Type)],
        class_bounds: HashMap<String, Bounds>,
        tp_names: &[String],
        type_name: &str,
        methods: &[HirStmt],
    ) -> CResult<()> {
        let type_name = type_name.to_string();
        for method in methods {
            match &method.kind {
                HirStmtKind::FuncDef(f) => {
                    // a method's first parameter is its receiver
                    let has_self = match f.params.first().map(|p| &p.kind) {
                        Some(ParamKind::SelfRef | ParamKind::SelfMut | ParamKind::SelfOwn) => true,
                        Some(ParamKind::Normal { name, .. }) => name == "self",
                        None => false,
                    };
                    if !has_self {
                        let deco = if f.decorators.iter().any(|d| d.name == "classmethod") {
                            "; `@classmethod` is not part of pat"
                        } else {
                            ""
                        };
                        return Err(self.err(
                            format!(
                                "method `{0}.{1}` has no `self` parameter: a method's first parameter is `self`{2}\n  help: a function of the type that needs no instance is `@staticmethod def {1}(...)`, called `{0}.{1}(...)`",
                                type_name, f.name, deco
                            ),
                            method.span,
                        ));
                    }
                    // a `drop` taking only its receiver, not `own`: meant
                    // as the destructor, which it would not be
                    if f.name == "drop" && matches!(f.params.as_slice(), [Param { kind: ParamKind::SelfRef | ParamKind::SelfMut }]) {
                        return Err(self.err(
                            "a destructor is `def drop(own self)`; give this method another name if it is not one".to_string(),
                            method.span,
                        ));
                    }
                    if f.decorators.iter().any(|d| d.name == "staticmethod") {
                        return Err(self.err(
                            format!(
                                "`@staticmethod` `{0}.{1}` takes `self`: a static method has no instance\n  help: drop `self` and call it `{0}.{1}(...)`, or drop `@staticmethod` for a method",
                                type_name, f.name
                            ),
                            method.span,
                        ));
                    }
                    let sig = self
                        .inherent
                        .get(&type_name)
                        .and_then(|ms| ms.get(&f.name))
                        .cloned()
                        .or_else(|| {
                            self.trait_impls
                                .iter()
                                .find(|((_, t), ms)| *t == type_name && ms.contains_key(&f.name))
                                .and_then(|(_, ms)| ms.get(&f.name).cloned())
                        });
                    if let Some(sig) = sig {
                        self.check_defaults(
                            f.params
                                .iter()
                                .filter(|p| matches!(&p.kind, ParamKind::Normal { name, .. } if name != "self"))
                                .zip(sig.params.iter().cloned()),
                        )
                        .map_err(|e| if e.span == Span::default() { self.err(e.message, method.span) } else { e })?;
                        self.push_scope();
                        for (n, t) in class_values {
                            self.define_mono(n, t.clone());
                        }
                        self.define_mono("self", self_type.clone());
                        // sig.params excludes self; f.params includes it.
                        // bind self, then the remaining params positionally.
                        let mut param_iter = sig.params.iter();
                        for p in f.params.iter().skip(1) {
                            if let ParamKind::Normal { name, .. } = &p.kind {
                                let t = param_iter.next().cloned().unwrap_or(Type::Any);
                                self.define_mono(name, t);
                            }
                        }
                        let saved_ret = self.current_ret.clone();
                        let saved_bounds = std::mem::take(&mut self.current_bounds);
                        let saved_throws = std::mem::replace(&mut self.current_throws, sig.throws.clone());
                        let saved_catches = std::mem::take(&mut self.catch_stack);
                        let fn_params = self.fn_param_throws(&f.params);
                        let saved_fn_params = std::mem::replace(&mut self.current_fn_params, fn_params);
                        let mut bounds = class_bounds.clone();
                        for (k, v) in &sig.bounds {
                            bounds.entry(k.clone()).or_default().extend(v.clone());
                        }
                        self.current_bounds = bounds;
                        let mut tps = tp_names.to_vec();
                        tps.extend(sig.type_params.iter().cloned());
                        let saved_tps = std::mem::replace(&mut self.current_type_params, tps);
                        self.current_ret = Some(sig.ret.clone());
                        if crate::hir::body_yields(&f.body) {
                            return Err(self.err(Self::GENERATOR_PLACE.to_string(), method.span));
                        }
                        let result = self.check_stmts(&f.body);
                        let result = result.and_then(|_| {
                            self.require_return(&format!("`{}.{}`", type_name, f.name), f.ret.is_some(), &sig.ret, &f.body, method.span)
                        });
                        if f.ret.is_none() {
                            if let Type::Var(_) = self.resolve(&sig.ret) {
                                let _ = self.unify(&sig.ret, &Type::None, method.span);
                            }
                        }
                        self.current_type_params = saved_tps;
                        self.current_ret = saved_ret;
                        self.current_bounds = saved_bounds;
                        self.current_throws = saved_throws;
                        self.catch_stack = saved_catches;
                        self.current_fn_params = saved_fn_params;
                        if result.is_ok() {
                            let returns_ref = matches!(f.ret, Some(TypeExpr::Ref(_)));
                            borrow::check_method_body(self, &f.body, &f.params, returns_ref)?;
                        }
                        self.pop_scope();
                        result?;
                    }
                }
                HirStmtKind::OperatorDef { op, params, ret, throws, body, .. } => {
                    self.push_scope();
                    for (n, t) in class_values {
                        self.define_mono(n, t.clone());
                    }
                    self.define_mono("self", self_type.clone());
                    let param_types = self.param_types(params, tp_names, method.span)?;
                    for (p, t) in params.iter().zip(param_types.iter()) {
                        if let ParamKind::Normal { name, .. } = &p.kind {
                            self.define_mono(name, t.clone());
                        }
                    }
                    let saved_ret = self.current_ret.clone();
                    let saved_bounds = std::mem::take(&mut self.current_bounds);
                    let op_throws = self.resolve_throws(throws, tp_names, method.span)?;
                    let saved_throws = std::mem::replace(&mut self.current_throws, op_throws);
                    let saved_catches = std::mem::take(&mut self.catch_stack);
                    self.current_bounds = class_bounds.clone();
                    let ret_t = match ret {
                        Some(t) => unwrap_qualifier(&self.resolve_type(t, tp_names)),
                        None => Type::Any,
                    };
                    self.validate_type(&ret_t, method.span)?;
                    self.current_ret = Some(ret_t.clone());
                    let result = self.check_stmts(body);
                    let result = result.and_then(|_| {
                        self.require_return(&format!("`operator {}` of `{}`", op_symbol(*op), type_name), ret.is_some(), &ret_t, body, method.span)
                    });
                    self.current_ret = saved_ret;
                    self.current_bounds = saved_bounds;
                    self.current_throws = saved_throws;
                    self.catch_stack = saved_catches;
                    if result.is_ok() {
                        let returns_ref = matches!(ret, Some(TypeExpr::Ref(_)));
                        borrow::check_method_body(self, body, params, returns_ref)?;
                    }
                    self.pop_scope();
                    result?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The item of an iterator type: T when the type has a method
    /// `next(var self) -> Option[T]` (no other parameter).
    pub(crate) fn iterator_item(&self, name: &str, args: &[Type]) -> Option<Type> {
        let sig = self.inherent.get(name)?.get("next")?;
        if !sig.params.is_empty() {
            return None;
        }
        let sig = self.substitute_class_params(sig, name, args);
        match self.resolve(&sig.ret) {
            Type::Option(t) => Some(*t),
            _ => None,
        }
    }

    /// The errors the `next()` of an iterator class or enum declares.
    fn next_throws(&self, it: &Type) -> Vec<Type> {
        match self.resolve_unq(it) {
            Type::Class(n, args) | Type::Enum(n, args) if self.iterator_item(&n, &args).is_some() => {
                self.substitute_class_params(&self.inherent[&n]["next"], &n, &args).throws
            }
            _ => Vec::new(),
        }
    }

    /// An iterator read to its end by the library (`list(it)`, `x in it`,
    /// an `Iterable[T]` parameter): its `next()` raises nothing.
    pub(crate) fn iter_quiet(&self, it: &Type, span: Span) -> CResult<()> {
        match self.next_throws(it).first() {
            Some(e) => Err(self.err(
                format!(
                    "the `next()` of {} can raise `{}`: only a `for` or a comprehension reads it, where the error is caught or declared",
                    self.fmt(it),
                    self.fmt(e)
                ),
                span,
            )),
            None => Ok(()),
        }
    }

    /// The element type of an iterable type (what `for x in it` binds,
    /// what `list(it)` holds): a list's or set's element, a dict's key,
    /// a string's `char`, a tuple's common type, a File's lines.
    pub(crate) fn iter_elem(&mut self, it: &Type, span: Span) -> CResult<Type> {
        let it = self.resolve_unq(it);
        // std.sync deref: iterate the value behind an Arc/guard
        let it = match sigs::sync_deref(&it) {
            Some((inner, _)) => self.resolve_unq(&inner),
            None => it,
        };
        Ok(match &it {
            Type::List(t) | Type::Set(t) | Type::Simd(t, _) => (**t).clone(),
            Type::Dict(k, _) => (**k).clone(),
            Type::Str => Type::Char,
            Type::Tuple(ts) => {
                let mut acc = Type::Any;
                for t in ts {
                    acc = self.unify(&acc, t, span)?;
                }
                acc
            }
            Type::Class(n, _) if n == "File" || n == "GzFile" => Type::Str,
            // a generator yields its item type
            Type::Class(n, args) if n == "Iterator" => args.first().cloned().unwrap_or(Type::Any),
            // an iterator: a class or enum with `next(var self) -> Option[T]`
            // yields T (one `next()` a pass, until None)
            Type::Class(n, args) | Type::Enum(n, args) if self.iterator_item(n, args).is_some() => self.iterator_item(n, args).unwrap(),
            Type::Class(n, _) if n == "range" => Type::Int,
            Type::Class(n, args) if n == "Iterable" => args.first().cloned().unwrap_or(Type::Any),
            Type::Any => Type::Any,
            other => {
                return Err(self.err(format!("{} is not iterable", self.fmt(other)), span));
            }
        })
    }

    pub(crate) fn check_stmts(&mut self, stmts: &[HirStmt]) -> CResult<()> {
        // deferred lambda bodies (from `var f = lambda ...` bindings)
        // are checked at the end of the block: later statements may
        // resolve the lambda's param types (e.g. `xs.map(dbl)`)
        let mark = self.deferred_lambdas.len();
        let bounds_mark = self.late_bounds.len();
        let defaults_mark = self.pending_defaults.len();
        for s in stmts {
            self.check_stmt(s)?;
        }
        self.drain_deferred_lambdas(mark)?;
        self.settle(defaults_mark, bounds_mark)
    }

    /// At a block's end: a defaulted type argument the block left open
    /// takes its default; the bounds on the type arguments now fixed are
    /// checked (one still open waits for an outer block).
    pub(crate) fn settle(&mut self, defaults_mark: usize, bounds_mark: usize) -> CResult<()> {
        for (v, d) in self.pending_defaults.split_off(defaults_mark.min(self.pending_defaults.len())) {
            if matches!(self.resolve(&v), Type::Var(_)) {
                self.unify(&v, &d, Span::default())?;
            }
        }
        for (t, bound, span) in self.late_bounds.split_off(bounds_mark.min(self.late_bounds.len())) {
            let t = self.resolve(&t);
            if matches!(t, Type::Var(_)) {
                self.late_bounds.push((t, bound, span));
            } else {
                let name = bound.rsplit(": ").next().unwrap_or(&bound);
                if !self.type_satisfies_bound(&t, name) {
                    return Err(self.err(format!("type {} does not satisfy the bound `{}`", self.fmt(&t), bound), span));
                }
                self.check_impl_throws(&t, name, span)?;
            }
        }
        Ok(())
    }

    /// Note the type arguments of a use (`mapping`) that only inference
    /// can fix: those without a default and not given (`G({})` of
    /// `class G[V]`). The module's end reports one still open.
    pub(crate) fn note_open_type_args(&mut self, callee: &str, tps: &[(String, bool)], mapping: &HashMap<String, Type>, ret: Option<Type>, span: Span) {
        // the library's own calls are its business
        if callee.starts_with("__") || self.is_internal_file(span.file) {
            return;
        }
        let args: Vec<(String, Type)> = tps.iter().filter_map(|(n, _)| mapping.get(n).map(|v| (n.clone(), v.clone()))).collect();
        for (n, has_default) in tps {
            if *has_default {
                continue;
            }
            if let Some(v) = mapping.get(n) {
                if matches!(self.resolve(v), Type::Var(_)) {
                    self.open_type_args.push(OpenTypeArg { param: n.clone(), callee: callee.to_string(), args: args.clone(), ret: ret.clone(), span });
                }
            }
        }
    }

    /// At the module's end: a type argument nothing fixed is an error
    /// at its use, which names the parameter and the two ways to give it.
    pub(crate) fn report_open_type_args(&mut self) -> CResult<()> {
        let open = std::mem::take(&mut self.open_type_args);
        for o in open {
            let Some((_, v)) = o.args.iter().find(|(n, _)| *n == o.param) else { continue };
            if !matches!(self.resolve(v), Type::Var(_)) {
                continue;
            }
            // std.ptr's memory: its type is the annotation's or its uses'
            if matches!(o.callee.as_str(), "alloc" | "ptr_at") && !self.param_names.contains_key(&o.callee) {
                return Err(self.err(
                    format!("the element type of this pointer is not known: annotate it (`var p: ptr[int] = {}(...)`)", o.callee),
                    o.span,
                ));
            }
            // the fixes, with `int` standing for each argument still open
            let shown: Vec<String> = o.args.iter().map(|(_, t)| self.fmt(&self.fill_open(t))).collect();
            let (annotated, call) = match &o.ret {
                Some(r) => (self.fmt(&self.fill_open(r)), format!("{}[{}](...)", o.callee, shown.join(", "))),
                None => (format!("{}[{}]", o.callee, shown.join(", ")), format!("{}[{}](...)", o.callee, shown.join(", "))),
            };
            let what = if o.ret.is_some() { "the call" } else { "the construction" };
            return Err(self.err(
                format!(
                    "nothing fixes the type parameter `{}` of `{}` here: give the type it stands for, in an annotation (`var x: {} = {}(...)`) or at {} (`{}`)",
                    o.param, o.callee, annotated, o.callee, what, call
                ),
                o.span,
            ));
        }
        Ok(())
    }

    /// `t` resolved, `int` in place of each variable still open (an
    /// example in a message).
    fn fill_open(&self, t: &Type) -> Type {
        let f = |x: &Type| Box::new(self.fill_open(x));
        match self.resolve_deep(t) {
            Type::Var(_) => Type::Int,
            Type::List(x) => Type::List(f(&x)),
            Type::Ptr(x) => Type::Ptr(f(&x)),
            Type::Set(x) => Type::Set(f(&x)),
            Type::Option(x) => Type::Option(f(&x)),
            Type::Dict(a, b) => Type::Dict(f(&a), f(&b)),
            Type::Result(a, b) => Type::Result(f(&a), f(&b)),
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(|x| self.fill_open(x)).collect()),
            Type::Class(n, args) => Type::Class(n, args.iter().map(|x| self.fill_open(x)).collect()),
            Type::Enum(n, args) => Type::Enum(n, args.iter().map(|x| self.fill_open(x)).collect()),
            Type::Function(ps, r) => Type::Function(ps.iter().map(|x| self.fill_open(x)).collect(), f(&r)),
            other => other,
        }
    }

    /// The type arguments of `name` (a class or an enum) with the
    /// defaults of those not given: `Graph` is `Graph[CellVal]` for
    /// `class Graph[V = CellVal]`. A default may name the parameters
    /// before it.
    pub(crate) fn with_type_defaults(&self, name: &str, mut given: Vec<Type>) -> Vec<Type> {
        let tps = match (self.classes.get(name), self.enums.get(name)) {
            (Some(c), _) => &c.type_params,
            (None, Some(e)) => &e.type_params,
            _ => return given,
        };
        if given.len() >= tps.len() || tps[given.len()].default.is_none() {
            return given;
        }
        let names: Vec<String> = tps.iter().map(|p| p.name.clone()).collect();
        for i in given.len()..tps.len() {
            let Some(d) = &tps[i].default else { break };
            let mapping: HashMap<String, Type> = names.iter().cloned().zip(given.iter().cloned()).collect();
            let t = self.substitute(&self.resolve_type(d, &names), &mapping);
            given.push(t);
        }
        given
    }

    /// Note the defaults of the type parameters a use instantiated with
    /// these variables (`mapping`): each takes its default if the block
    /// leaves it open.
    pub(crate) fn note_type_defaults(&mut self, tps: &[(String, TypeExpr)], names: &[String], mapping: &HashMap<String, Type>) {
        for (n, d) in tps {
            if let Some(v) = mapping.get(n) {
                let t = self.substitute(&self.resolve_type(d, names), mapping);
                self.pending_defaults.push((v.clone(), t));
            }
        }
    }

    /// Check the deferred lambda bodies recorded since `mark`.
    fn drain_deferred_lambdas(&mut self, mark: usize) -> CResult<()> {
        let deferred = self.deferred_lambdas.split_off(mark);
        for d in deferred {
            self.check_deferred_lambda(d)?;
        }
        Ok(())
    }

    /// Check a binding's value. A binding of a lambda (`var` or not)
    /// defers the body check to the end of the enclosing block: the
    /// lambda's param types may be resolved by its annotation or by
    /// later uses (`g = lambda y: y + 6` then `g(1)`, `xs.map(dbl)`).
    ///
    /// An immutable binding's lambda is deferred only when its body needs
    /// to know a parameter's type (`y + 6`, `p.x`, `xs[0]`): such a body
    /// cannot be checked before its uses, and is then monomorphic. Any
    /// other is checked at once and generalizes (`id = lambda x: x`),
    /// but a module-level one whose body names a binding still to come
    /// (`to_come`), deferred to the end of the module.
    fn check_binding_value(&mut self, mutable: bool, value: &HirExpr) -> CResult<Type> {
        if let HirExprKind::Lambda { params, var_params, body, .. } = &value.kind {
            let to_come = self.scopes.len() == 1 && !self.to_come.is_empty() && crate::hir::expr_names_any(body, &self.to_come);
            if mutable || to_come || lambda_needs_param_types(params, body) {
                let t = self.check_lambda_deferred(params, var_params, body, value.span)?;
                self.expr_types.record(value, &t);
                return Ok(t);
            }
        }
        self.check_expr(value)
    }

    /// Is `t` a pointer to elements of a type not known yet?
    fn open_pointer(&self, t: &Type) -> bool {
        matches!(self.resolve_unq(t), Type::Ptr(x) if matches!(self.resolve(&x), Type::Var(_)))
    }

    pub(crate) fn check_stmt(&mut self, stmt: &HirStmt) -> CResult<()> {
        match &stmt.kind {
            HirStmtKind::Binding { mutable, name, ty, value, .. } => {
                // (a name bound again may hold either closure)
                let again = !*mutable && self.bound_for_assign(name);
                let mut reads = self.closure_reads.remove(name).filter(|_| again).map(|(_, r)| r).unwrap_or_default();
                self.closure_value_reads(value, &mut reads);
                if !reads.is_empty() {
                    self.closure_reads.insert(name.clone(), (self.scopes.len() == 1, reads));
                }
                // `x = ...` with `x` already bound rebinds it — the MIR
                // lowering emits an Assign to the nearest enclosing
                // binding and the borrow checker treats it as a rebind —
                // so the value's type unifies with the existing binding's
                // and no new binding shadows it (a shadow would give the
                // uses in the block a different type than the runtime
                // value, e.g. `p = alloc(4)` on a `var p: ptr[int]`)
                if !*mutable && self.bound_for_assign(name) {
                    let v = self.check_binding_value(*mutable, value)?;
                    let raises = self.bound_raises(value);
                    self.note_fn_value(name, raises, true);
                    let existing = self.lookup(name).unwrap();
                    if let Some(t) = ty {
                        let tps = self.annotation_params();
                        let expected = self.resolve_type(t, &tps);
                        self.validate_type(&expected, value.span)?;
                        self.coerce(&expected, value, &v, value.span)?;
                    }
                    self.coerce(&existing, value, &v, value.span)?;
                    return Ok(());
                }
                let v = self.check_binding_value(*mutable, value)?;
                let raises = self.bound_raises(value);
                let v = if let Some(t) = ty {
                    let tps = self.annotation_params();
                    let expected = self.resolve_type(t, &tps);
                    self.validate_type(&expected, value.span)?;
                    self.coerce(&expected, value, &v, value.span)?
                } else {
                    v
                };
                // the value of a tuple assignment `a, b = t`: a tuple of
                // as many elements as targets (hir::lower_tuple_assign)
                if let Some(n) = crate::hir::unpack_value_arity(name) {
                    match self.resolve_deep(&v) {
                        Type::Tuple(ts) if ts.len() == n => {}
                        Type::Any => {}
                        Type::Var(_) => {
                            let ts: Vec<Type> = (0..n).map(|_| self.fresh_var()).collect();
                            self.unify(&Type::Tuple(ts), &v, value.span)?;
                        }
                        other => {
                            return Err(self.err(
                                format!("cannot assign {} to {} targets: the value of a tuple assignment is a tuple of {} elements", self.fmt(&other), n, n),
                                value.span,
                            ))
                        }
                    }
                }
                // let-generalization applies to immutable bindings; `var`
                // (mutable) bindings stay monomorphic (value restriction),
                // and so does a lambda: its deferred body is checked
                // against the types its uses give its parameters
                // and a pointer: the memory it leads to has one type
                if *mutable || self.open_pointer(&v) || matches!(&value.kind, HirExprKind::Lambda { params, body, .. } if lambda_needs_param_types(params, body)) {
                    self.define_mono(name, v);
                } else {
                    self.define(name, v);
                }
                self.note_fn_value(name, raises, false);
                Ok(())
            }
            // a function's assignment to the module's binding
            HirStmtKind::Assign { target: HirExpr { kind: HirExprKind::Name(name), span }, value } => {
                // (an arm of a match expression: src/hir.rs)
                self.never_ok = name.starts_with("__matchv");
                let v = self.check_binding_value(false, value)?;
                self.never_ok = false;
                if matches!(v, Type::Never) {
                    return Ok(());
                }
                let Some(existing) = self.lookup(name) else {
                    return Err(self.err(format!("undefined name `{}`", name), *span));
                };
                self.coerce(&existing, value, &v, value.span)?;
                Ok(())
            }
            HirStmtKind::Assign { target, value } => {
                // memory with C's layout: copied from place to place
                let place = |e: &HirExpr| matches!(e.kind, HirExprKind::Attr { .. } | HirExprKind::Index { .. });
                self.layout_place = place(target);
                let t = self.check_expr(target)?;
                self.layout_place = place(value);
                let v = self.check_expr(value)?;
                if self.is_layout(&t) != self.is_layout(&v) {
                    self.refuse_whole(target, &t)?;
                    self.refuse_whole(value, &v)?;
                }
                self.coerce(&t, value, &v, value.span)?;
                Ok(())
            }
            HirStmtKind::AugAssign { target, op, value } => {
                let t = self.check_expr(target)?;
                let v = self.check_expr(value)?;
                let result = self.check_binop(*op, &t, &v, value.span)?;
                // `f += n`: the int operand widened, as in `f + n`
                if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::FloorDiv | BinOp::Mod) && self.needs_widen(&t, &v) {
                    self.widen_expr(&Type::Float, value, &v)?;
                }
                self.unify(&t, &result, value.span)?;
                Ok(())
            }
            HirStmtKind::Del { name } => {
                if self.lookup(name).is_none() {
                    return Err(self.err(format!("undefined name `{}`", name), stmt.span));
                }
                Ok(())
            }
            HirStmtKind::Assert { test, msg } => {
                let t = self.check_expr(test)?;
                self.unify(&Type::Bool, &t, test.span)?;
                if let Some(m) = msg {
                    let mt = self.check_expr(m)?;
                    self.unify(&Type::Str, &mt, m.span)?;
                }
                Ok(())
            }
            HirStmtKind::Return { .. } if matches!(self.current_ret, Some(Type::Never)) => {
                Err(self.err("`return` in a function declared `-> Never`, which does not return".to_string(), stmt.span))
            }
            HirStmtKind::Return { value } => {
                if let (Some(e), true) = (value, self.current_yield.is_some()) {
                    return Err(self.err("a generator's `return` takes no value: it ends the generator (its values are the ones it yields)".to_string(), e.span));
                }
                let v = match value {
                    Some(e) => {
                        // a returned lambda takes its parameter types from
                        // the declared return type (`-> fn(int) -> int`)
                        let v = match (&e.kind, self.current_ret.clone().map(|r| self.resolve(&r))) {
                            (HirExprKind::Lambda { params, var_params, body, .. }, Some(rt @ Type::Function(..))) => {
                                let t = self.check_lambda(params, var_params, body, Some(&rt), e.span)?;
                                self.expr_types.record(e, &t);
                                t
                            }
                            _ => {
                                self.never_ok = true;
                                self.check_expr(e)?
                            }
                        };
                        if matches!(v, Type::Never) {
                            return Ok(());
                        }
                        // a raising lambda cannot escape its defining
                        // function (the error would surface at a call site
                        // that cannot see it) — use a named function
                        if matches!(&e.kind, HirExprKind::Lambda { .. }) {
                            if let Some(ts) = &self.last_lambda_throws {
                                if !ts.is_empty() {
                                    return Err(self.err(
                                        "a lambda that raises cannot escape its defining function (use a named function with a `throws` clause)",
                                        stmt.span,
                                    ));
                                }
                            }
                        }
                        v
                    }
                    None => Type::None,
                };
                if let Some(ret) = &self.current_ret {
                    let ret = ret.clone();
                    match value {
                        Some(e) => self.coerce(&ret, e, &v, stmt.span)?,
                        None => self.unify(&ret, &v, stmt.span)?,
                    };
                }
                Ok(())
            }
            HirStmtKind::Raise { value } => {
                if self.in_kernel > 0 {
                    return Err(self.err("a @kernel body cannot `raise` (a kernel has no error channel)".to_string(), stmt.span));
                }
                let v = self.check_expr(value)?;
                self.reject_fault(&v, FaultUse::Raise, value.span)?;
                match self.resolve(&v) {
                    Type::Error(_) | Type::Any => {}
                    // a class with an `impl Error` is an error type
                    Type::Class(name, _) if self.trait_impls.contains_key(&("Error".to_string(), name.clone())) => {}
                    other => {
                        return Err(self.err(
                            format!("raise expects an error type, found {}", self.fmt(&other)),
                            value.span,
                        ));
                    }
                }
                // the declared error channel: the raised type must be
                // declared by the enclosing function or caught by an
                // enclosing `try`
                self.check_error_context(&v, "raise", value.span)?;
                Ok(())
            }
            HirStmtKind::Panic { msg } => {
                // the panic channel: undeclared, uncatchable — only the
                // message expression is checked
                if let Some(m) = msg {
                    self.check_expr(m)?;
                }
                Ok(())
            }
            HirStmtKind::Break | HirStmtKind::Continue | HirStmtKind::Pass => Ok(()),
            HirStmtKind::ImportFrom { path, names } if path.first().map(|p| p.as_str()) == Some("std") => {
                // a std name is one of pat's builtins: a function, class,
                // enum, trait or builtin type the checker knows
                let module = path.get(1).map(|m| m.as_str()).unwrap_or("");
                for n in names {
                    match crate::codegen::std_module_gives(module, &n.name) {
                        Ok(()) => {}
                        Err(owners) if !owners.is_empty() => {
                            return Err(self.err(
                                format!("`{}` has no name `{}`\n  help: it is in {}", path.join("."), n.name, owners.join(", ")),
                                stmt.span,
                            ));
                        }
                        Err(_) if self.is_builtin_name(&n.name) && !n.name.starts_with("__") => {
                            return Err(self.err(
                                format!("`{}` has no name `{}`\n  help: `{}` is a builtin: use it without an import", path.join("."), n.name, n.name),
                                stmt.span,
                            ));
                        }
                        Err(_) => return Err(self.err(format!("`{}` has no name `{}`", path.join("."), n.name), stmt.span)),
                    }
                }
                Ok(())
            }
            HirStmtKind::Import { .. } | HirStmtKind::ImportFrom { .. } => Ok(()),
            HirStmtKind::Expr { expr } => {
                self.never_ok = true;
                self.check_expr(expr)?;
                Ok(())
            }
            HirStmtKind::FuncDef(f) => {
                // a nested function: bind its name (monomorphic — no
                // generalization) and check its body in a child scope;
                // captures are visible via the scope chain
                let sig = self.func_sig(f, stmt.span)?;
                let ft = fn_value_type(&sig.params, &sig.param_quals, &sig.ret);
                self.expr_types.defs.insert(stmt.span, never_as_none(&ft));
                self.define_mono(&f.name, ft);
                let raises = if f.is_async { Vec::new() } else { sig.throws.clone() };
                self.note_fn_value(&f.name, Raises { known: raises, later: Vec::new() }, false);
                let mut reads = Vec::new();
                self.closure_body_reads(crate::module_vars::free_names(f), &mut reads);
                self.closure_reads.insert(f.name.clone(), (self.scopes.len() == 1, reads));
                self.push_scope();
                for (p, t) in f.params.iter().zip(sig.params.iter()) {
                    if let ParamKind::Normal { name, .. } = &p.kind {
                        self.define_mono(name, t.clone());
                    }
                }
                let saved_ret = self.current_ret.clone();
                let saved_bounds = std::mem::take(&mut self.current_bounds);
                // a nested function is its own error boundary: its
                // declared `throws` set, no enclosing `try` catches
                let saved_throws =
                    std::mem::replace(&mut self.current_throws, sig.throws.clone());
                let saved_catches = std::mem::take(&mut self.catch_stack);
                // (its own parameters, and the enclosing function's)
                let saved_fn_params = self.current_fn_params.clone();
                let own = self.fn_param_throws(&f.params);
                self.current_fn_params.extend(own);
                self.current_bounds = sig.bounds.clone();
                self.current_ret = Some(sig.ret.clone());
                if crate::hir::body_yields(&f.body) {
                    return Err(self.err(Self::GENERATOR_PLACE.to_string(), stmt.span));
                }
                let saved_yield = self.current_yield.take();
                let result = self.check_stmts(&f.body);
                let result = result.and_then(|_| self.require_return(&format!("`{}`", f.name), f.ret.is_some(), &sig.ret, &f.body, stmt.span));
                self.current_yield = saved_yield;
                self.current_ret = saved_ret;
                self.current_bounds = saved_bounds;
                self.current_throws = saved_throws;
                self.catch_stack = saved_catches;
                self.current_fn_params = saved_fn_params;
                if result.is_ok() {
                    let returns_ref = matches!(f.ret, Some(TypeExpr::Ref(_)));
                    borrow::check_body(self, &f.body, &f.params, returns_ref, false)?;
                }
                self.pop_scope();
                result
            }
            HirStmtKind::ClassDef(_) | HirStmtKind::EnumDef(_)
            | HirStmtKind::TraitDef(_) | HirStmtKind::Extern { .. } => Ok(()),
            HirStmtKind::OperatorDef { .. } => Ok(()),
            HirStmtKind::If { cond, body, elifs, orelse } => {
                let ct = self.check_expr(cond)?;
                self.unify(&Type::Bool, &ct, cond.span)?;
                self.push_scope();
                self.check_stmts(body)?;
                self.pop_scope();
                for (c, b) in elifs {
                    let et = self.check_expr(c)?;
                    self.unify(&Type::Bool, &et, c.span)?;
                    self.push_scope();
                    self.check_stmts(b)?;
                    self.pop_scope();
                }
                if let Some(b) = orelse {
                    self.push_scope();
                    self.check_stmts(b)?;
                    self.pop_scope();
                }
                Ok(())
            }
            HirStmtKind::While { cond, body } => {
                let ct = self.check_expr(cond)?;
                self.unify(&Type::Bool, &ct, cond.span)?;
                self.push_scope();
                self.check_stmts(body)?;
                self.pop_scope();
                Ok(())
            }
            HirStmtKind::For { targets, iter, body, .. } => {
                let it = self.check_expr(iter)?;
                let elem = self.iter_elem(&it, iter.span)?;
                // an iterator's `next()`, one a pass, is a call as any
                for t in self.next_throws(&it) {
                    self.check_error_context(&t, "call to method `next`", iter.span)?;
                }
                self.push_scope();
                if targets.len() == 1 {
                    self.define_mono(&targets[0], elem);
                } else if let Type::Tuple(ts) = self.resolve(&elem) {
                    for (n, t) in targets.iter().zip(ts.iter()) {
                        self.define_mono(n, t.clone());
                    }
                } else {
                    self.define_mono(&targets[0], elem);
                }
                for n in targets {
                    self.note_fn_value(n, Raises::default(), false);
                }
                self.check_stmts(body)?;
                self.pop_scope();
                Ok(())
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                // the catch set of this try: the typed handlers, or All for
                // a bare `except:` (catches every declared error — never
                // panics). Raises inside the body are checked against the
                // enclosing context plus this catch set.
                let catch = if handlers.iter().any(|h| h.ty.is_none()) {
                    CatchSet::All
                } else {
                    CatchSet::Types(
                        handlers
                            .iter()
                            .filter_map(|h| h.ty.as_ref())
                            .map(|t| self.resolve_type(t, &[]))
                            .collect(),
                    )
                };
                self.catch_stack.push(catch);
                self.push_scope();
                let body_result = self.check_stmts(body);
                self.pop_scope();
                self.catch_stack.pop();
                body_result?;
                for h in handlers {
                    if let Some(t) = &h.ty {
                        let resolved = self.resolve_type(t, &[]);
                        self.reject_fault(&resolved, FaultUse::Except, stmt.span)?;
                        let is_error = match self.resolve(&resolved) {
                            Type::Error(_) => true,
                            // a class with an `impl Error` is an error type
                            Type::Class(name, _) => {
                                self.trait_impls.contains_key(&("Error".to_string(), name.clone()))
                            }
                            _ => false,
                        };
                        if !is_error {
                            return Err(self.err(
                                format!("except type must be an error type, found {}", self.fmt(&resolved)),
                                stmt.span,
                            ));
                        }
                    }
                    self.push_scope();
                    if let Some(n) = &h.name {
                        let et = match &h.ty {
                            Some(t) => self.resolve_type(t, &[]),
                            None => Type::Any,
                        };
                        self.define_mono(n, et);
                    }
                    self.check_stmts(&h.body)?;
                    self.pop_scope();
                }
                if let Some(b) = orelse {
                    self.push_scope();
                    self.check_stmts(b)?;
                    self.pop_scope();
                }
                if let Some(b) = finally {
                    self.push_scope();
                    self.check_stmts(b)?;
                    self.pop_scope();
                }
                Ok(())
            }
            HirStmtKind::Match { expr, cases, exhaustive } => {
                let scrut = self.check_expr(expr)?;
                for case in cases {
                    self.push_scope();
                    self.check_pattern(&case.pattern, &scrut, stmt.span)?;
                    if let Some(g) = &case.guard {
                        let gt = self.check_expr(g)?;
                        self.unify(&Type::Bool, &gt, g.span)?;
                    }
                    self.check_stmts(&case.body)?;
                    self.pop_scope();
                }
                if !self.covers_every_value(cases, &scrut) {
                    // the statement too (spec/grammar.md): a value no case
                    // takes would be a run-time panic
                    let msg = if *exhaustive {
                        "a match expression must cover every value of its subject: add `case _:` (or a case for each variant)"
                    } else {
                        "a match must cover every value of its subject: add `case _: pass` to let the others through (or a case for each variant)"
                    };
                    return Err(self.err(msg, stmt.span));
                }
                Ok(())
            }
            HirStmtKind::Unsafe { body } => {
                if self.in_kernel > 0 {
                    return Err(self.err("a @kernel body has no `unsafe` (raw memory is the CPU's; the kernel reads its buffers)".to_string(), stmt.span));
                }
                // a block of its own, as the backends lower it: a name it
                // binds ends with it
                self.in_unsafe += 1;
                self.push_scope();
                let r = self.check_stmts(body);
                self.pop_scope();
                self.in_unsafe -= 1;
                r
            }
            HirStmtKind::Block { stmts, unwrap_results, .. } => {
                self.push_scope();
                if *unwrap_results {
                    // a `with` scope: Result bindings bind the Ok value
                    // (an Err raises at the `with`)
                    let mark = self.deferred_lambdas.len();
                    for s in stmts {
                        if let HirStmtKind::Binding { mutable, name, value, .. } = &s.kind {
                            let v = self.check_binding_value(*mutable, value)?;
                            let v = match self.resolve(&v) {
                                Type::Result(ok, err) => {
                                    // an Err raises at the `with` (the
                                    // declared error channel)
                                    self.check_error_context(&err, "`with`", value.span)?;
                                    *ok
                                }
                                other => other,
                            };
                            // a file is closed at the end of the block,
                            // which can fail as `close` can (a `with`
                            // names its item: the other scopes bind a
                            // hidden name)
                            let end = match self.resolve_unq(&v) {
                                Type::Class(c, _) if c == "File" => Some("__file_end"),
                                Type::Class(c, _) if c == "GzFile" => Some("__gz_file_end"),
                                _ => None,
                            };
                            if let Some(end) = end.filter(|_| !name.starts_with("__moved")) {
                                let error = Type::Error("IoError".into());
                                self.check_error_context(&error, "the end of a `with` on a file, which closes it,", value.span)?;
                                self.expr_types.close_at_end(value, end);
                            }
                            if *mutable {
                                self.define_mono(name, v);
                            } else {
                                self.define(name, v);
                            }
                            continue;
                        }
                        self.check_stmt(s)?;
                    }
                    self.drain_deferred_lambdas(mark)?;
                } else {
                    self.check_stmts(stmts)?;
                }
                self.pop_scope();
                Ok(())
            }
        }
    }

    /// Do these cases cover every value of the subject's type: an
    /// unguarded arm that matches anything (`_`, a name, a tuple of
    /// those), or, for an enum, an `Option`, a `Result` or a bool, an
    /// unguarded arm for each variant (each of its payloads matching
    /// anything)?
    /// Do the unguarded cases take every value of the subject? The
    /// pattern-matrix test (Maranget's): a column whose type has a
    /// finite set of constructors — an enum's variants, `Some`/`None`,
    /// `Ok`/`Err`, `true`/`false`, a tuple's or a class's single one — is
    /// split by constructor when its patterns name them all; otherwise
    /// only the rows taking any value there (`_`, a name) go on.
    fn covers_every_value(&self, cases: &[HirCase], scrut: &Type) -> bool {
        let rows: Vec<Vec<HirPattern>> =
            cases.iter().filter(|c| c.guard.is_none()).map(|c| vec![c.pattern.clone()]).collect();
        self.matrix_covers(rows, vec![scrut.clone()])
    }

    /// The constructors of a type, each with its payload's types, when
    /// they are finitely many (None: integers, strings, ...).
    fn pattern_ctors(&self, t: &Type) -> Option<Vec<(String, Vec<Type>)>> {
        match self.resolve(t) {
            Type::Enum(name, args) => {
                let e = self.enums.get(&name)?;
                let tp_names: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
                let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                Some(
                    e.variants
                        .iter()
                        .map(|v| {
                            let ts = v.payload.iter().map(|pt| self.substitute(&self.resolve_type(pt, &tp_names), &mapping)).collect();
                            (v.name.clone(), ts)
                        })
                        .collect(),
                )
            }
            Type::Option(x) => Some(vec![("Some".into(), vec![*x]), ("None".into(), vec![])]),
            Type::Result(a, b) => Some(vec![("Ok".into(), vec![*a]), ("Err".into(), vec![*b])]),
            Type::Bool => Some(vec![("true".into(), vec![]), ("false".into(), vec![])]),
            Type::Tuple(ts) => Some(vec![("()".into(), ts)]),
            Type::Class(name, args) => {
                let def = self.classes.get(&name)?;
                let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                let ts = def.fields.iter().map(|f| self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping)).collect();
                Some(vec![(name, ts)])
            }
            _ => None,
        }
    }

    fn matrix_covers(&self, rows: Vec<Vec<HirPattern>>, tys: Vec<Type>) -> bool {
        if rows.is_empty() {
            return false;
        }
        if tys.is_empty() {
            return true;
        }
        // a pattern's constructor and its sub-patterns (None: any value)
        fn head(p: &HirPattern) -> Option<(String, Vec<HirPattern>)> {
            match p {
                HirPattern::Wildcard | HirPattern::Binding(_) => None,
                HirPattern::Variant { name, sub } => Some((name.clone(), sub.clone())),
                HirPattern::Tuple(ps) => Some(("()".into(), ps.clone())),
                HirPattern::Literal(HirExpr { kind: HirExprKind::Bool(b), .. }) => Some((b.to_string(), vec![])),
                HirPattern::Literal(_) => Some(("literal".into(), vec![])),
            }
        }
        let rest_tys: Vec<Type> = tys[1..].to_vec();
        let ctors = self.pattern_ctors(&tys[0]);
        let named: Vec<String> = rows.iter().filter_map(|r| head(&r[0]).map(|(c, _)| c)).collect();
        if let Some(ctors) = ctors {
            if !named.is_empty() && ctors.iter().all(|(c, _)| named.contains(c)) {
                // every constructor named: each must be covered
                return ctors.iter().all(|(c, sub_tys)| {
                    let mut spec: Vec<Vec<HirPattern>> = Vec::new();
                    for r in &rows {
                        match head(&r[0]) {
                            Some((rc, subs)) if &rc == c && subs.len() == sub_tys.len() => {
                                let mut v = subs;
                                v.extend(r[1..].iter().cloned());
                                spec.push(v);
                            }
                            Some(_) => {}
                            None => {
                                let mut v = vec![HirPattern::Wildcard; sub_tys.len()];
                                v.extend(r[1..].iter().cloned());
                                spec.push(v);
                            }
                        }
                    }
                    let mut ts = sub_tys.clone();
                    ts.extend(rest_tys.iter().cloned());
                    self.matrix_covers(spec, ts)
                });
            }
        }
        // a constructor is missing (or there are infinitely many): the
        // rows taking any value in this column must cover the rest
        let default: Vec<Vec<HirPattern>> = rows.iter().filter(|r| head(&r[0]).is_none()).map(|r| r[1..].to_vec()).collect();
        self.matrix_covers(default, rest_tys)
    }

    fn check_pattern(&mut self, pat: &HirPattern, scrut: &Type, span: Span) -> CResult<()> {
        match pat {
            HirPattern::Literal(e) => {
                let lit = self.check_expr(e)?;
                self.unify(scrut, &lit, e.span)?;
                Ok(())
            }
            HirPattern::Wildcard => Ok(()),
            HirPattern::Binding(name) => {
                self.define_mono(name, scrut.clone());
                Ok(())
            }
            HirPattern::Variant { name, sub } => match self.resolve(scrut) {
                Type::Enum(enum_name, args) => {
                    // clone the enum def + variant to release the borrow
                    let found = self.enums.get(&enum_name).and_then(|e| {
                        e.variants
                            .iter()
                            .find(|v| &v.name == name)
                            .map(|v| (e.clone(), v.clone()))
                    });
                    match found {
                        Some((e, v)) => {
                            let tp_names: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
                            let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                            for (p, payload_t) in sub.iter().zip(v.payload.iter()) {
                                let pt = self.substitute(&self.resolve_type(payload_t, &tp_names), &mapping);
                                self.check_pattern(p, &pt, span)?;
                            }
                            Ok(())
                        }
                        None => Err(self.err(format!("no variant `{}` on {}", name, enum_name), span)),
                    }
                }
                Type::Option(inner) if name == "Some" || name == "None" => {
                    if name == "Some" && !sub.is_empty() {
                        self.check_pattern(&sub[0], &inner, span)?;
                    }
                    Ok(())
                }
                Type::Result(a, b) if name == "Ok" || name == "Err" => {
                    let payload = if name == "Ok" { a } else { b };
                    if !sub.is_empty() {
                        self.check_pattern(&sub[0], &payload, span)?;
                    }
                    Ok(())
                }
                // a class pattern binds the fields, in declaration order
                Type::Class(cname, args) if &cname == name => {
                    let def = self.classes.get(&cname).cloned().expect("a class type has a definition");
                    if sub.len() != def.fields.len() {
                        return Err(self.err(
                            format!("`{}` has {} fields, the pattern binds {}", name, def.fields.len(), sub.len()),
                            span,
                        ));
                    }
                    let tp_names: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
                    let mapping: HashMap<String, Type> = tp_names.iter().cloned().zip(args.iter().cloned()).collect();
                    for (p, f) in sub.iter().zip(def.fields.iter()) {
                        let ft = self.substitute(&self.resolve_type(&f.ty, &tp_names), &mapping);
                        self.check_pattern(p, &ft, span)?;
                    }
                    Ok(())
                }
                Type::Any => Ok(()),
                other => Err(self.err(
                    format!("cannot match variant `{}` on {}", name, self.fmt(&other)),
                    span,
                )),
            },
            HirPattern::Tuple(subs) => match self.resolve(scrut) {
                Type::Tuple(ts) if ts.len() == subs.len() => {
                    for (p, t) in subs.iter().zip(ts.iter()) {
                        self.check_pattern(p, t, span)?;
                    }
                    Ok(())
                }
                Type::Any => Ok(()),
                other => Err(self.err(format!("cannot match tuple pattern on {}", self.fmt(&other)), span)),
            },
        }
    }
}

/// The names a function body binds (bindings, loop targets, handler
/// names), at any depth: its locals.
fn bound_in(stmts: &[HirStmt], out: &mut HashSet<String>) {
    for s in stmts {
        match &s.kind {
            HirStmtKind::Binding { name, .. } => {
                out.insert(name.clone());
            }
            HirStmtKind::For { targets, body, .. } => {
                out.extend(targets.iter().cloned());
                bound_in(body, out);
            }
            HirStmtKind::While { body, .. } | HirStmtKind::Unsafe { body } => bound_in(body, out),
            HirStmtKind::If { body, elifs, orelse, .. } => {
                bound_in(body, out);
                for (_, b) in elifs {
                    bound_in(b, out);
                }
                if let Some(b) = orelse {
                    bound_in(b, out);
                }
            }
            HirStmtKind::Try { body, handlers, orelse, finally } => {
                bound_in(body, out);
                for h in handlers {
                    if let Some(n) = &h.name {
                        out.insert(n.clone());
                    }
                    bound_in(&h.body, out);
                }
                for b in orelse.iter().chain(finally.iter()) {
                    bound_in(b, out);
                }
            }
            HirStmtKind::Match { cases, .. } => {
                for c in cases {
                    bound_in(&c.body, out);
                }
            }
            HirStmtKind::Block { stmts, .. } => bound_in(stmts, out),
            _ => {}
        }
    }
}

/// The fix for an element type a kernel would compute in 32-bit words
/// (an integer narrower than 32 bits), else None.
fn kernel_word_fix(t: &Type) -> Option<&'static str> {
    use crate::num::Num;
    match t {
        Type::Num(Num::I8 | Num::I16) => Some("use int32"),
        Type::Num(Num::U8 | Num::U16) => Some("use uint32"),
        _ => None,
    }
}

pub(crate) fn type_expr_name(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Name(n) => n.clone(),
        TypeExpr::Generic { name, .. } => name.clone(),
        TypeExpr::Ref(inner) | TypeExpr::MutRef(inner) | TypeExpr::Own(inner) => type_expr_name(inner),
        TypeExpr::Tuple(_) => "tuple".to_string(),
        TypeExpr::Function { .. } => "fn".to_string(),
        TypeExpr::Const(v) => v.to_string(),
        TypeExpr::Expr(e) => const_text(e),
        TypeExpr::Constrained { base, .. } => type_expr_name(base),
    }
}

pub(crate) fn op_symbol(op: OpSig) -> &'static str {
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

/// An integer literal, or arithmetic on integer literals (`-1`, `2 / 3`):
/// where a float is expected it is a float constant.
pub(crate) fn int_literal_expr(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Int(_) => true,
        HirExprKind::UnaryOp { e, .. } => int_literal_expr(e),
        HirExprKind::BinOp { l, r, .. } => int_literal_expr(l) && int_literal_expr(r),
        _ => false,
    }
}

pub(crate) fn binop_trait(op: BinOp) -> (&'static str, &'static str) {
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

/// The types that cross the C boundary (spec/ownership.md §9): `int`
/// (int64_t), `float` (double), `bool`, `str` (const char*), `ptr[T]`
/// (void*), `None` (void).
pub(crate) fn is_ffi_safe(t: &Type) -> bool {
    matches!(
        unwrap_qualifier(t),
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::Ptr(_) | Type::None | Type::Never | Type::Any
    ) || matches!(unwrap_qualifier(t), Type::Num(k) if !matches!(k, crate::num::Num::F16 | crate::num::Num::BF16))
}

/// An `ndarray[T, N]` an exported function may take or return: T a
/// number type NumPy has (bfloat16 excepted), N a constant rank. A
/// Python module exchanges it with NumPy (src/codegen gen_pymodule_c).
pub(crate) fn is_export_array(t: &Type) -> bool {
    match unwrap_qualifier(t) {
        Type::Array(e, n) => {
            matches!(*n, Type::Const(r) if (1..=32).contains(&r))
                && (matches!(*e, Type::Int | Type::Float) || matches!(*e, Type::Num(k) if k != crate::num::Num::BF16))
        }
        _ => false,
    }
}

pub(crate) fn unwrap_qualifier(t: &Type) -> Type {
    match t {
        Type::Ref(inner) | Type::MutRef(inner) | Type::Own(inner) => (**inner).clone(),
        other => other.clone(),
    }
}

/// A function's value type: each parameter with its mode, as the `def`
/// writes it (`fn(var Ctr) -> int`, spec/ownership.md §4).
pub(crate) fn fn_value_type(params: &[Type], quals: &[ParamQual], ret: &Type) -> Type {
    let ps = params
        .iter()
        .enumerate()
        .map(|(i, p)| match quals.get(i) {
            Some(ParamQual::MutRef) => Type::MutRef(Box::new(unwrap_qualifier(p))),
            Some(ParamQual::Own) => Type::Own(Box::new(unwrap_qualifier(p))),
            _ => p.clone(),
        })
        .collect();
    Type::Function(ps, Box::new(ret.clone()))
}

/// The mode of a function type's parameter (`var T`: MutRef).
pub(crate) fn param_mode(t: &Type) -> ParamQual {
    match t {
        Type::MutRef(_) => ParamQual::MutRef,
        Type::Own(_) => ParamQual::Own,
        _ => ParamQual::Shared,
    }
}

/// `t` with the modes of its function types' parameters left out: the
/// types the MIR and the backends read (a call through a function value
/// is compiled the same whatever the modes; the checker enforced them).
pub(crate) fn plain_fn_params(t: &Type) -> Type {
    let b = |x: &Type| Box::new(plain_fn_params(x));
    match t {
        Type::Function(ps, r) => Type::Function(ps.iter().map(|p| plain_fn_params(&unwrap_qualifier(p))).collect(), b(r)),
        Type::List(x) => Type::List(b(x)),
        Type::Set(x) => Type::Set(b(x)),
        Type::Option(x) => Type::Option(b(x)),
        Type::Task(x) => Type::Task(b(x)),
        Type::Future(x) => Type::Future(b(x)),
        Type::Ptr(x) => Type::Ptr(b(x)),
        Type::Ref(x) => Type::Ref(b(x)),
        Type::MutRef(x) => Type::MutRef(b(x)),
        Type::Own(x) => Type::Own(b(x)),
        Type::Simd(x, n) => Type::Simd(b(x), b(n)),
        Type::Array(x, n) => Type::Array(b(x), b(n)),
        Type::Dict(k, v) => Type::Dict(b(k), b(v)),
        Type::Result(x, e) => Type::Result(b(x), b(e)),
        Type::Variadic(x, r) => Type::Variadic(b(x), b(r)),
        Type::Tuple(ts) => Type::Tuple(ts.iter().map(plain_fn_params).collect()),
        Type::Class(n, args) => Type::Class(n.clone(), args.iter().map(plain_fn_params).collect()),
        Type::Enum(n, args) => Type::Enum(n.clone(), args.iter().map(plain_fn_params).collect()),
        other => other.clone(),
    }
}

/// The names of a definition's normal parameters, in order (the receiver
/// left out).
pub(crate) fn normal_param_names(ps: &[crate::ast::Param]) -> Vec<String> {
    ps.iter()
        .filter_map(|p| match &p.kind {
            crate::ast::ParamKind::Normal { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// Whether each of a definition's normal parameters has a default, in
/// order (the receiver left out).
pub(crate) fn normal_param_defaults(ps: &[crate::ast::Param]) -> Vec<bool> {
    ps.iter()
        .filter_map(|p| match &p.kind {
            crate::ast::ParamKind::Normal { default, .. } => Some(default.is_some()),
            _ => None,
        })
        .collect()
}

/// Does a lambda's body apply an operator, a field or method access, or
/// an index to one of its parameters (whose type it must then know)?
fn lambda_needs_param_types(params: &[String], body: &HirExpr) -> bool {
    let is_param = |e: &HirExpr| matches!(&e.kind, HirExprKind::Name(n) if params.contains(n));
    let mut found = false;
    crate::hir::walk_expr(body, &mut |x| {
        found |= match &x.kind {
            HirExprKind::BinOp { l, r, .. } => is_param(l) || is_param(r),
            HirExprKind::UnaryOp { e, .. } => is_param(e),
            HirExprKind::Compare { operands, .. } => operands.iter().any(|o| is_param(o)),
            HirExprKind::Attr { value, .. } | HirExprKind::Index { value, .. } => is_param(value),
            _ => false,
        };
    });
    found
}
