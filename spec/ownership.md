# pat ownership and borrowing

Every value has exactly one owner. There is no garbage collector. The borrow
checker enforces the rules at compile time; borrows have zero runtime cost.

## 1. Ownership

- A value is created by: a literal, a constructor/class/enum expression, a
  function call, a comprehension, or a `move` transfer.
- The binding that creates a value owns it.
- When the owning block ends, the value is dropped (its `drop(own self)` runs,
  if defined). Drop order within a block: reverse declaration order.
- Drops also run during exception unwinding.
- At a panic, in every mode, the values in scope whose release a program
  can observe are dropped, last bound first in each function, from the
  panicking function out to the task's entry or to the boundary that catches
  the panic: a class with a `drop` method, a file, a lock's guard, a channel,
  a generator, a task, a GPU buffer, a closure, and whatever holds one of
  those (a list, set, dict, tuple, Option, Result, an enum's payload, a
  class's field, an Arc, Rc or Mutex). Plain memory stays until the process
  ends.
- A statement's temporaries of those types go with them: the arguments and
  the receiver a call was given, the operands and the elements evaluated
  before the one that panicked. Each is dropped once, the last evaluated
  first, after the values of the function called and before the locals of the
  function that evaluated them. An argument an `own` parameter took is the
  called function's to drop.
- `del x` drops the value early; the binding becomes unusable.

## 2. Assignment

`x = expr`:

| `expr` form | Result |
|---|---|
| literal / call / constructor / comprehension | `x` owns the new value |
| `y` where `y: Copy` | `x` gets a copy (the scalars, `str`, `@copy` classes) |
| `y` where `y` is not `Copy` | `x` is a **shared borrow** of `y`'s value; `y` stays owner |
| `y.f`, `y[i]` (not `Copy`) | `x` is a shared borrow of `y`: a part belongs to its owner |
| `move y` | ownership transfers to `x`; `y` is moved (later use = error) |
| `y.clone()` | `x` owns the clone: a deep copy |

`var x = ...` declares a **mutable binding**: it can be rebound and, if it owns
its value, mutated in place (`x.append(...)`, `x.field = ...`). A plain
`x = ...` binding is immutable: no rebinding, no mutation. The error names
where the binding was made and the fix valid there:

```
im.pat:7:5: error: cannot assign to immutable binding `x` (bound at line 5)
  help: declare it with `var x = ...` (line 5)
```

A loop variable is made mutable with `for var i in ...`: in
`for var x in xs`, a mutating method called on `x` changes the element of
`xs`. The receiver is `var self`; a `case` or `except ... as` binding is copied into a local.

A function binds each name once. A declaration — `var x = ...`, a
loop variable, an `except ... as` name, a `case` pattern's binding, a
lambda's or a comprehension's variable — of a name the function already
binds (a parameter, `self`, a local of the same
block or of an enclosing one) is a compile error naming the earlier
binding; the new value takes another name. A block that has ended
leaves its names free: two `if` branches, or two loops one after the
other, each bind their own `x`. `_` is a discard, bound any number of
times: each `_ = v` (a tuple's target too) is a binding of its own, of
v's type, dropped as any other at the end of its block. A read of `_`
gives the latest one in reach; a `_` declared with `var` is assigned, as
any `var` is.

```
sh.pat:6:5: error: `n` is already bound in this function (the parameter `n`)
  help: give this binding another name (`n2`)
```

A local or a parameter may take the name of a built-in, of a std
function or of an imported name: in the function the name is the local
(std grows without breaking a program). One with the name of a
definition of its own module is a warning (spec/modules.md).

A module-level binding follows the same rule in a function, a method, a
lambda or a nested function as at the top level. The body reads it
freely: an index, a loop over it, `len`, a method that leaves it as it
is, an argument to a parameter that is neither `var` nor `own`,
`.clone()`, another name bound to it (a shared borrow, §3). Changing it
is the error changing an immutable local is, at the use: a mutating
method, on the binding or on a part of it (`ROWS[0].append(x)`,
`box.items.append(x)`, a `-> ref T` result that borrows it), a store to
an element or a field, an augmented assignment, a rebinding (`T = ...`
in a function assigns the module's `T`, a scalar's as a list's), an
argument to a `var` parameter:

```pat
"""An immutable module-level list changed from a function."""

T = [1, 2, 3]

def grow():
    """Append to the module's list."""
    T.append(4)
```

```
c.pat:7:5: error: cannot call mutating method `append` on immutable binding `T` (bound at line 3)
  help: declare it with `var T = ...` (line 3)
```

The module owns the binding for the whole run, so a function body
hands it to no one: `move T`, `del T`, an argument to an `own`
parameter, a store in an owned slot (§2, "Storing a value"), `return
T`, `yield T` and a lambda returning `T` are errors whose fix is
`T.clone()`; a `-> ref T` function may return it (it outlives every
call). A program that changes a module-level binding declares it `var`
(spec/style.md, "Globals"). A parameter, a `var` local, a loop
variable, a pattern's or a lambda's binding of the same name is a
binding of its own (spec/modules.md).

A parameter declared without `var` is an immutable binding, as a plain
`x = ...` is: a shared borrow of the caller's value (or a copy, for a
`Copy` type), neither rebound nor mutated. Python rebinds a parameter
freely (`n = n + 1`, `s += "!"`); here that is the error above, and the
fix is a local of another name, `var n2 = n` (`var xs2 = xs.clone()`
for a value that is not `Copy`), which the body then changes. A
parameter declared `p: var T` is the caller's place, and its mutations
and assignments reach the caller (§4):

```
r.pat:7:5: error: cannot assign to immutable binding `n` (a parameter)
  help: copy it into a local of another name (`var n2 = n`), or declare the parameter `n: var int` to change the caller's value
```

### Storing a value

A value stored in an **owned slot** — a constructor or variant argument
(`Pair(a, b)`, `Some(x)`), a container literal's element, `append`,
`add`, `set`, `l[i] = v`, `a.f = v`, a returned value — must be owned:

- a fresh value (a literal, a call, an operator, a comprehension), a
  `Copy` value, `move x`, or `x.clone()`;
- an owned local: storing it moves it (a later use is a use of a moved
  value).

A stored value belongs to its slot's holder from then on, `move` written
or not: it is dropped when the holder lets go of it (the holder's `del`,
the end of the holder's scope, the holder's own drop), not at the end of
the local's scope.

A borrowed name, a part of a value (`p.items`, `rows[0]`) or a borrowed
result would then have two owners; storing one is a compile error that
suggests `move` or `.clone()`. A move inside a loop is an error unless
the body binds the name again before the iteration ends (the next
iteration would use the moved value).

A move counts for the code its path reaches. A branch of an `if` or an
arm of a `match` whose every path ends in a `return`, a `raise`, a
`panic`, a call of a `-> Never` function, a `break` or a `continue` (directly, or through an inner `if`
with an `else` or an inner `match` whose branches all end so) moves
nothing for the code after the statement; a branch that goes on leaves
the name moved after it. A move before a `break` reaches the code after
the loop; a move before a `continue` reaches the next iteration, where
the rule above applies. A `case` guard runs before its arm is chosen:
what it moves stays moved for the later arms and after the `match`. A
name the loop's body binds is a new binding each iteration, even when
it hides a module-level binding of the same name.

### Tuple assignment

`a, b = e1, e2` (spec/grammar.md) evaluates every element first, then
gives each target its element as `a = e1` would. An element that is
itself one of the statement's targets is handed over to its new
target, since the statement assigns that place again: `x, y = y, x`
swaps two owned values (each ends owning the other's value, so `move y`
afterwards is accepted), `self.a, self.b = self.b, self.a` swaps two
fields of any type. The targets of a fresh tuple (`n, vs = pair()`, a
call's result) own its elements; the targets of a named tuple borrow
its parts (`k, v = entry` is `k = entry[0]`, `v = entry[1]`).

```pat
var x = Box(["x"])
var y = Box(["y"])
x, y = y, x
z = move y  # y owns the former x
```

An element that is neither — a borrowed name, a part of another value
— stored in a field or an element is the sharing error above
(`o[0], z = t` with a named tuple `t` of lists: write `t[0].clone()`).

`.clone()` is a deep copy for every `Clone` type: lists, tuples, dict
values, class fields (`@clone`) and enum payloads are copied element by
element; a `Copy` value is itself.

To take the parts of an owned value without copying them, match the
moved value: `match move self: case Pair(a, b): return Pair(b, a)`. The
bindings of a match own what they bind when the match owns its subject
(`move x`, a call's result) and borrow it otherwise. A tuple written
as the subject is the match's own and is never stored: its elements are
read in place, so `match (a, b):` on two borrowed parameters needs no
copy, and its bindings borrow (they own only when every element is
moved or fresh). A `for` loop's
variable over non-`Copy` elements borrows each element (it stays in the
list); over `move xs` the loop takes the list and the variable owns each
element in turn, so storing it moves it: `for x in move xs:
out.append(x)` hands every element over without a copy, and `for xs in
move xss: for x in move xs:` does it for a list of lists. `for x in
move f()` does it for a call's result (the loop holds it, unnamed).
A mutator that stores its arguments evaluates them before it borrows
its receiver mutably, as Rust's two-phase borrows: `st.append(st[i])`
(an `int` element, `Copy`) and `d.set(k, d.get(k).unwrap() + 1)` are
accepted; what it stores follows the rules above (`xs.append(xs[0])` of
a list element is the sharing error; `xs.append(xs[0].clone())` stores
a copy).

`l.swap(i, j)` exchanges two elements in place; `xs.extend(move ys)`
moves a list's elements onto another, `xs.pop()` the last one out.

## 3. Borrows

- **Shared borrow** (a parameter `T`, a `-> ref T` result): read-only. Any number may coexist.
- **Mutable borrow** (a parameter `var T`): read-write. At most one; no shared borrows
  of the same value while it is live.
- A borrow's lifetime ends at its **last use** (non-lexical lifetimes), not
  at the end of the block.
- Shared borrows are created implicitly by: assigning a non-`Copy` value,
  passing an owned value to a parameter, calling a `self` method.
- Mutable borrows are created by: passing a `var` binding to a `var`
  parameter, calling a `var self` method on a `var` binding.

Compile errors (each with a span and a suggested fix):

- mutating through a shared borrow
- a second mutable borrow while one is live
- mutating or moving a value while it is borrowed
- using a moved value

## 4. Function calls

| Parameter type | Argument | Effect |
|---|---|---|
| `T` | any place | shared reborrow; caller keeps ownership |
| `var T` | a `var` binding (or field of one) | mutable reborrow |
| `own T` | a name | move; caller cannot use it afterwards |
| any, `T: Copy` | any | copy |

- A value given to an `own` parameter or receiver (`own self`) is the
  callee's, `move` written or not: it is dropped when the callee's body
  ends, during its unwinding too, unless the callee hands it on (stores
  it, returns it, passes it to another `own` parameter). The callee
  may change it as an owned `var` local: call its mutating methods
  (`ax.bar(...)` on `ax: own Axes`), assign its fields, assign it a new
  value (the old one is dropped then).
- A call borrows the place each argument names, for the call's
  duration: a binding, or a path of fields of one (`s.a`, `s.a.x`). Two
  fields of one binding are two places: `mv(s.a, s.b)` with both
  parameters `var` is accepted, and so is `push(s.a, len(s.b))`. A place
  conflicts with itself and with the places containing it: `push(s.a,
  len(s.a))` and `push(s.a, size(s))` are the usual borrow errors
  (`cannot use s.a: it is mutably borrowed`). An index ends a path:
  `xs[i]` borrows the whole of `xs` (one element is not told from
  another). Every argument a call reads holds its borrow until the
  call, a builtin's (`print`, a keyword argument) as a parameter's: in
  `print(u, u.remove(7))` the first argument reads `u` when `print`
  runs, so mutating `u` in a later argument is the usual borrow error.
  A value read whole first is no borrow: `print(len(u), u.remove(7))`,
  an `int` element, an f-string.

- **A method call evaluates its arguments, then borrows its receiver**
  (Rust's two-phase borrows). The receiver is any place: a binding
  (`p.move_to(...)`), `self` in a method, a field path
  (`self.items.append(...)`, `self.inner.put(...)`). A number, a `bool`
  or a `char` read from the receiver in an argument is copied there, so
  it holds no borrow when the receiver's mutable borrow begins:

  ```python
  self.fail(self.pos, msg)          # int field
  xs.append(len(xs))
  self.items.append(self.count)
  p.move_to(p.x + 1, p.y)
  ```

  Any other part of the receiver passed as an argument (a list, a
  class, a `str`, a `-> ref T` result of the receiver) is borrowed for
  the whole call, which conflicts with a `var self` method's mutable
  borrow. Pass a copy, inline or bound first:

  ```python
  self.eval(self.nodes[i].clone())  # Node is @clone
  var n = self.nodes[i].clone()
  self.eval(n)
  ```

  The receiver's value is read before the arguments run: an argument
  that gives the receiver's place a new value (`i.put(i.reset())` where
  `reset` assigns `self`) leaves the call on the value read, in every
  mode.

- A `var T` parameter is the caller's place for the call: its methods,
  its fields and an assignment to it all reach that place. In
  `def reset(xs: var list[int]): xs = []` the caller's list is replaced;
  in `def fail(r: var Result[int, str]): r = Err("broken")` the caller's
  result becomes the error. This holds whatever the place (a binding, a
  field, a list's or a dict's element, the caller's own `var` parameter)
  and however the function is called (by name, as a function value, as a
  method). The place's parts (`xs` and `f()` in `reset(xs[f()])`) are
  evaluated once, before the call. A dict's element is read as `d[k]` is: a missing key panics,
  and nothing is inserted.
  `var self` is the receiver's place the same way (`self = P(0, 0)`
  replaces it). The value an assignment replaces is dropped then. The
  value assigned is stored: an owned binding moves into the place, a
  part of another value is given as `.clone()`. A parameter without
  `var` is immutable: a local copy is `var n2 = n` (§2).
- **A function type carries its parameters' modes**, written as a `def`
  writes them: `fn(var Ctr) -> int`, `fn(own Buf) -> none`. A function
  or a lambda fits a function type when each parameter has the type's
  mode: `def bump(c: var Ctr) -> int` fits `fn(var Ctr) -> int` and not
  `fn(Ctr) -> int` (the error shows the type to write). A call through
  a function value takes each argument as a direct call to such a `def`
  does: a `var` binding for a `var` parameter, a move for an `own` one.
- A function with a `var` parameter (a `def`, a lambda, or a name bound
  to either) is not given to a builtin that calls its function argument
  (a container's or an Option's `map`, `filter`, `fold`, `par_map`,
  ...): the builtin calls it with copies of the elements, so its writes
  would be lost. It is a compile error naming the fix: the loop, calling
  the function on each place (`bump(xs[i])`). The program's own
  functions may take it, through a parameter of type `fn(var T) -> R`.

- A return type without `ref` is owned. Returning a local moves it out.
  Returning a borrowed parameter from an owned-returning function requires
  `move param` or `.clone()`.
- **`-> ref T` returns a borrow** (elided lifetimes — nothing to name).
  Which owner it borrows from is fixed by the signature's shape:
  - a method: the result borrows from `self`;
  - otherwise: the result borrows from **every** parameter but `own`
    (several parameters: all of them — conservative, never wrong). A
    `Copy` parameter is included: in a `-> ref T` function it is a
    borrow, not a copy (elsewhere the two are indistinguishable).
  Inside the body, the returned value must be one of those parameters, a
  place inside one (`xs[0]`, `self.items[i]`), a binding that borrows one,
  or a `ref`-returning call on them; a local or a temporary is a compile
  error (it does not outlive the call). At the call site `var f = first(xs)`
  is a shared borrow of `xs` (and of every other borrowed argument), ending at
  `f`'s last use: moving, deleting or mutating `xs` before that is the usual
  borrow error, naming the borrower (`cannot move xs: it is borrowed by f`).
  Mutable borrowed returns are not in v1; a `ref` result cannot be
  assigned through.

## 5. Methods

- `def m(self)` — `self` is a shared borrow of the receiver.
- `def m(var self)` — mutable borrow; the receiver must be a `var` binding.
- `def m(own self)` — consumes the receiver (move).
- The receiver may carry its type: `self: A` is `self`, `self: var A` is
  `var self` and `self: own A` is `own self`, with the same rules and the
  same errors at the call.
- `def drop(own self)` — destructor, run at end of owning scope and during
  unwinding. Only this signature is the destructor. A `drop` whose only
  parameter is its receiver taken as `self` or `var self` is a compile
  error at its `def` ("a destructor is `def drop(own self)`; give this
  method another name if it is not one"); a `drop` with further
  parameters is an ordinary method, called where the program calls it.

## 5b. Privacy and construction

A class field declared `private` is visible only inside its defining
module (the file): reads, writes and constructor arguments for it are
compile errors elsewhere ("field `f` of `C` is private"). Compiler-
generated code (the Display/clone bodies) is exempt. In a single-file
program everything is one module, so `private` is documentation there;
in the REPL all snippets are one module.

A module-level binding declared `private` (`private SEED: uint32 =
939820`, `private var cache = ...`) is likewise module-local: `from m
import x` and `m.x` on it are compile errors ("name `x` of module `m`
is private"), while the defining module uses it unqualified. `private`
only appears at the top level — inside a function body it is an error
("`private` is only for module-level bindings").

Rules:

- A `private` field must declare a default (`private model: str =
  "unknown"`) — the default positional constructor always initializes
  every field, and outside the module private fields are not arguments.
- Public fields come before private ones (declaration order), because
  the public constructor takes the public fields, in order.
- Field defaults: `name: T = expr` on any field; the expression is
  type-checked against the field's type and evaluated at each
  construction (it cannot reference other fields). The default positional
  constructor takes the public fields in order; trailing fields with
  defaults may be omitted.
- The default constructor takes the public fields only, outside the
  defining module. Passing a private field (positionally beyond the
  public count, or by keyword) is an error that lists the class's
  factories: "help: construct `Car` with: new_car (car.pat:12)".
- `@constructor(C)` decorates a module-level function in `C`'s module;
  it must return `C` or `Result[C, E]` (a constructor builds the class —
  anything else is a plain function, possibly returning a tuple). Several
  per class are allowed; all are listed in construction errors. A
  factory sets private fields by assignment after construction
  (`var c = Car(owner); c.model = m; return c`), which the module
  permits.

```pat
class Car:
    """A car.

    owner: the owner.
    model: the model (private, defaulted).
    """
    owner: str
    private model: str = "unknown"

@constructor(Car)
def new_car(model: str, owner: str) -> Car:
    """Build a car with an explicit model.

    model: the model.
    owner: the owner.
    returns: the car.
    """
    var c = Car(owner)
    c.model = model
    return c
```

From another module: `Car("ada")` works (`model` defaulted);
`car.model` and `Car("ada", "Sport")` are compile errors naming
`new_car`.

## 6. `with` (RAII)

```pat
with conn = db.connect():
    ...
```

`conn` owns the resource and is dropped at the end of the `with` block, even
if an exception is raised or the program panics. Desugars to a scope +
`try/finally` + drop (a panic runs the drop, and no `finally`).
`with var x = ...` for resources that need mutation.

If the bound expression is a `Result[T, E]`, the `with` binds the `Ok` value
and an `Err` raises at the `with` (like Python's `open` raising on failure):

```pat
with var f = open("data.txt", "r"):   # f: File; an IoError raises here
    ...
```

A `File` and a `GzFile` are closed at the end of the block, and a close
that fails (the last of the text could not be written) raises its
`IoError` there, as Python's `with` does:

- The error is one of the function's: declared in `throws` or caught by an
  enclosing `try`, whether the `with` opens the file or takes one already
  open.
- `return`, `break` and `continue` out of the block come after the close:
  a `return`'s value is computed, the file closed, the error raised if there
  is one, then the function returns.
- Several files are closed in reverse order, each one even when another
  fails; the first error is the one raised.
- An error raised in the block goes on, and a panic too: the files are
  closed, and what their close says is dropped.
- A file closed by hand in the block, moved out of it or `del`eted is no
  longer the `with`'s. Standard input (`stdin()`) stays open.

Every other value is dropped at the end of the block, and that alone: a
`close` method of a class of the program, or of another type of the
library, is not called. A file that is only dropped is closed without a
word: nothing raises there, so a program that must know its text was
written uses `with`, or `f.close()?`.

## 7. Closures

- A closure captures the locals it names. A module-level binding is read
  where it is, when the closure runs (spec/modules.md): after `n = 2` the
  closure reads 2. A task may run a closure that names a `var` one only
  as §10 allows any function.
- `lambda x: ...` captures by shared borrow by default. Its result is
  its caller's: a lambda whose result is a module-level binding of a
  non-`Copy` type (`lambda: TABLE`, at the top level or in a function)
  is an error whose fix is `TABLE.clone()` (§2).
- `move lambda x: ...` captures by move (ownership transfers into the
  closure).
- `lambda var g: ...` takes `g` as a mutable borrow from the caller, as
  `def f(g: var T)` does: the body calls `var self` methods on it
  (`lambda var g: g.get(x)`). A lambda mixes plain and `var` parameters
  (`lambda var g, n: g.put(n)`). Its type has the `var` modes, as a
  `def`'s has (§4): `lambda var g: g.get(x)` fits `fn(var Graph[V]) ->
  V`, and a builtin that calls its function argument with copies
  refuses it, as it refuses that `def`. Captures follow the two rules
  above.
- Closures created in a `for` loop capture **per iteration** (each iteration
  captures a fresh value) — Python's late-binding gotcha does not exist.
- v1: closures capture shared borrows or owned values; no mutable captures.

## 8. Shared ownership and interior mutability (escape hatches)

- `Arc[T]` — shared ownership, atomic refcount; `Send + Sync` if
  `T: Send + Sync`.
- `Rc[T]` — shared ownership, single-threaded.
- `Mutex[T]` / `RwLock[T]` — interior mutability: mutation through a shared
  borrow, synchronized at runtime. A task that panics while holding a
  `Mutex`, or an `RwLock` for writing, leaves it **poisoned**: its value
  may be half-updated, so a later `lock()`, `read()` or `write()` panics
  with `PoisonError: a task panicked while holding the lock`. The lock
  is released when the panic unwinds (a waiting task gets the panic,
  not a hang). A task that panics while reading an `RwLock` leaves it
  usable.
- Cycles through `Arc`/`Rc` leak (same tradeoff as Rust); documented, not
  fixed in v1.

## 9. Raw pointers and FFI

- `ptr[T]` — non-owning, not `Send`/`Sync`; dereferencing requires `unsafe`.
- `own ptr[T]` — owning; freed on drop. Only create from pat's allocator or
  from a C function whose contract transfers ownership (wrapped once in the
  stdlib).
- Rule: whoever allocates, deallocates. Never mix allocators.
- **A store through a pointer changes memory, not the binding.** Every
  place reached through a `ptr`'s element is written through the pointer:
  `p[i] = v`, `p[i] op= v`, `q[i].field = v`, `q[i].field op= v`,
  `q[i].xs[j] = v`, whatever the element's type and however deep the
  field. An immutable binding or parameter `p` takes them all, inside
  `unsafe:` as every pointer access. The element is also the place of a
  `var` parameter (`f(p[i])`, `f(q[i].field)`) and of a `var self`
  method (`q[i].m()`): what they change, and the new value they give it,
  is in the memory after the call, and the value replaced is dropped.
- A `Copy` value read through a pointer is a copy, as from any place: after
  `x = q[i]` of a `@copy` class, `q[i].field = v` leaves `x` as it was.
- `extern "C"` blocks declare C functions; a call to one must be inside
  an `unsafe` block (compile error otherwise); wrap them in safe APIs
  (unsafe core, safe shell).
- **FFI-safe types** — the only types that cross the C boundary, in
  `extern` declarations and `export def` signatures: `int` (C `int64_t` /
  `long`), `float` (`double`), `bool`, `str` / `ref str` (`const char*`,
  NUL-terminated; a returned C string is copied), `ptr[T]` (`void*`),
  `own ptr[T]` (ownership crosses: an `own ptr` result is freed on drop,
  an `own ptr` argument is released to C), and `none` (`void`). Anything
  else is a compile error. The fixed-width types cross at their C
  widths: `int8` .. `int32` and `uint8` .. `uint32` (`int8_t` ..
  `uint32_t`: `fn abs(x: int32) -> int32`), `uint64` (`uint64_t`),
  `float32` (`float`); `float16` and `bfloat16` do not cross. A result
  has the declared type in the program (`abs(-3)` is an `int32`).
  Variadic C functions (`printf`, `open`'s mode) are not supported: a
  `...` in an `extern` declaration is a compile error. Declaring one
  with a fixed signature instead is wrong where variadic arguments are
  passed differently (on ARM64 macOS they go on the stack: the callee
  reads garbage); call it through a C function with a fixed signature.
- `export def` emits a C-ABI symbol of the function's name (its pat body
  keeps the `name__pat` symbol). It declares its result type, `-> none`
  when it returns nothing: the C signature is the declaration's. An
  exported function cannot declare `throws` (C has no error channel).
  `patc --lib -o libx.a` (static) or `-o libx.so` / `.dylib` (shared)
  builds a library a C program links
  (a static library leaves the runtime's own libraries to that link:
  `-lm -lz`, on Windows `-pthread -lbcrypt -lws2_32 -lcrypt32`). `patc --link name` adds `-lname` to the link of an
  executable.
- **A library initializes itself at the first exported call**, whichever
  function it is: the top-level statements of its modules run, all of
  them, in a program's order (spec/modules.md: std's, an imported
  module's before its importer's, the file's own last), each exactly once
  for the process; then the call's own work starts. Several threads
  making the first calls together all wait for the end of the
  initialization. An exported function that a top-level statement
  reaches through C runs at once, with the bindings made so far. `main`
  is the entry of a program: a library leaves it out. A panic in a
  top-level statement ends the process, as one in an exported function
  does. The same holds for a Python module: its import runs nothing, the
  first call of one of its functions initializes it. On a target without
  an operating system the boot code runs the initialization, and an
  exported function its body alone (spec/tooling.md, "Start and end").
- A scalar, a fixed-width number and a `ptr[T]` cross in registers, both
  ways: neither the call nor the exported function allocates for them. A
  `str` and an `own ptr[T]` are made a value of the program's, which
  allocates. An exported function reads the bits of a narrow argument that
  its type has, whatever the rest of the register holds, and extends a
  narrow result to 32 bits.
- `patc --pymodule -o name.so` builds a CPython extension module `name`
  whose functions are the `export def`s: a generated C shim parses the
  Python arguments (`int` ↔ Python int, `float` ↔ float, `bool` ↔ bool,
  `str` ↔ str, `ptr[T]` ↔ an int address, a `none` result ↔ Python's `None`;
  a fixed-width integer ↔ Python int, checked against its width — a
  value outside it raises `OverflowError`; `float32` ↔ float),
  calls the C-ABI export and converts the result; the pat docstring is
  the Python `__doc__`. Needs `python3-config` (the headers) at build
  time; libpython is resolved when Python imports the module. An
  exported function named like a builtin or a std function keeps its
  name in C and in Python.
- In a Python module an export may also take and return
  `ndarray[T, N]` (T a number type but `bfloat16`, N a constant rank):
  - An argument is any object with a C-contiguous buffer of T's
    elements and rank N: a NumPy array (`float` is `float64`, `int` is
    `int64`, `int32` is `int32`, ...), `array.array` or a `memoryview`.
    The pat array is a view of that buffer, not a copy, held until the
    pat array is freed; a `var` parameter writes into the caller's
    array, and a read-only buffer passed to one raises `ValueError`.
    Another element type, another rank or a non-contiguous buffer raises
    `TypeError` (`np.ascontiguousarray(x, dtype=...)` makes one).
  - A result is copied into a new NumPy array of T's dtype and the
    array's shape (`numpy` must be importable).
- The interpreter resolves `extern` functions in its own process (libc,
  libm) with `dlsym` and calls them through a register-shaped shim (up to
  6 integer-class and 4 floating-point arguments); a symbol from another
  library is a runtime error there — compile the program instead.

## 10. Concurrency

- Spawned work (`spawn`, `spawn_blocking`, `par_map`) may reach a
  global — directly or through the functions it calls — only if the
  global is not `var`, or is an `Arc`, a `Mutex`, an `RwLock`, a
  `Channel` or an `Atomic`: a task mutating a `var` global would race
  with its spawner. A global it reads is shared by every thread, so it
  must be `Sync`.
- `spawn f(args)` evaluates `f`'s arguments when it spawns, and the
  task holds their values: `spawn total(b.xs)` then `b.xs = []` leaves
  the task its list. A task bound to a name shares the non-`Copy`
  values its call reads until the name's last use (its `join`): `var t
  = spawn total(xs)` borrows `xs`, so mutating or moving `xs` before
  `t.join()` is the usual borrow error, naming `t`. A task stored in a
  container or a field — `ts.append(spawn total(xs))`, `var ts = [spawn
  total(xs)]`, `b.t = spawn total(xs)`, a named task moved in with
  `ts.append(move t)` — hands its borrows to the binding holding the
  container (`ts`, `b`), until that binding's last use.
- A task handle is a value with an obligation: its owner ends it with
  `join()` or `detach()` (a `spawn_local` handle: `await` or
  `detach()`) before it is dropped, or hands it on. `detach(own self)`
  consumes the handle. A drop of an unended handle is a compile error
  where the checker sees it and a panic at run time where it does not;
  the drops of a raise or a panic unwinding detach it (std.task,
  stdlib.md).
- `spawn` (and `spawn_blocking`) requires every enclosing value the
  spawned expression uses to be `Send`; `par_map` requires the elements
  and the worker's captures to be. The checker enforces it: `x is not
  Send (Rc[...]): spawned work cannot use it on another thread`.
- A value the spawned expression reads is shared with the spawner (the
  task holds a borrow of it, above), so it must also be `Sync`; a value
  it only moves (`spawn count(move g)`) is the task's alone and needs
  `Send` only. `par_map`'s workers read the elements where they are:
  the elements must be `Sync` too. `g is not Sync (GzFile): spawned
  work would share it with this thread`. Work that reads a field shares
  the field alone: `spawn total(s.xs)` asks it of the type of `s.xs`,
  and the rest of `s`, a `File` say, stays with the spawner.
- `Send` is an auto trait: plain data, `str`, collections, `Option`,
  `Result`, tuples, tasks and futures of `Send` values, `Arc`, `Mutex`,
  `RwLock` and `Channel` of `Send` values, `Atomic`, functions, files
  and error values are `Send`; a class or enum is `Send` iff all its
  fields / payloads are; `Rc`, the lock guards and `ptr[T]` are not.
  An `Arc[T]` is `Send` when `T` is `Send` and `Sync`: its clones
  share the value. A channel's items
  cross between tasks: `send`, `recv` and `try_recv` on a channel of
  items that are not `Send` are a compile error.
- `Sync` is an auto trait too: a value several threads may use at once
  through shared borrows. A `Send` type is `Sync` unless a shared borrow
  can change it: `File` and `GzFile` are not (a read through `self`
  advances the stream, a write fills its buffer), nor are `Rc`, generators, the lock guards and `ptr[T]`.
  `Mutex[T]` and `Channel[T]` are `Sync` when `T` is `Send` — the lock
  or the queue orders the threads — and `Arc[T]` and `RwLock[T]` when
  `T` is `Send` and `Sync`; a class or enum is `Sync` iff all its
  fields / payloads are. A value that is `Send` but not `Sync` goes to
  one task by `move`, or is shared as `Arc[Mutex[T]]`: an
  `Arc[Mutex[File]]` is a log that several tasks write, each holding the
  lock for what it keeps together. `spawn f(s.out.take())` takes the
  `File` out of a field as it spawns: the task has it alone, and `s`
  stays with the spawner (std.fs). `stdin()` is called by each task that
  reads standard input (stdlib.md).
- A class decorated `@send` is `Send` and `Sync` when its other fields are: its
  `ptr[T]` fields cross threads with it. The decorator states that what
  they point to may be read from several threads at once — memory no
  thread writes, such as a file mapped read-only — and the author
  answers for it as for an `unsafe` block (reading through the pointers
  takes one).

  ```pat
  @send
  class Index:
      words: ptr[uint64]

      # a read-only mapping, shared by the tasks
  ```

## 11. Memory at run time

The rules above are the language. This is how the compiled programs
keep them (`runtime/c/core.c`):

- Every value carries a count of its holders: the binding that owns it,
  every container slot that stores it (list items, fields, payloads,
  dict entries, closure captures, task arguments, globals) and the
  temporaries of the statement being evaluated. A borrowed parameter and
  `-> ref` result hold nothing: the checker proves their owner outlives
  them, so a borrow costs nothing at run time.
- A value is destroyed when its last holder lets go: its `drop(own
  self)` runs (a File closes, a lock guard unlocks, an `own ptr` is
  freed), then its contents are released in declaration order (list
  items first to last, fields in declaration order, a dict's keys and
  values entry by entry), then its memory is freed. A statement's
  temporaries are released as soon as their consumer is done with
  them.
- The owner's scope end is therefore the usual moment of a drop, and
  the only one when nothing else holds the value. A value stored into a
  container lives as long as the container; the container's drop drops
  it. A binding to a place (`e = xs[0]`, `n = p.name`) is a borrow of
  the owner, like `x = y`: it never drops the element.
- Counts are atomic while the task pool has work (a task queued or
  running), and plain integers otherwise: before the first task, and
  again once the program's thread sees the pool idle at the end of a
  join, of `par_map` or of a wait on a channel. Only one thread can
  touch a value then. A library (`patc --lib`, `--pymodule`) counts
  atomically from the start, always. Values shared between
  tasks (`Arc`) are reclaimed by whichever thread lets go last. Cycles (`Arc`/`Rc` referring to
  each other) are not reclaimed (§8).
- The MIR interpreter (`pat run`) follows the same rule through the
  Rust reference counts of its values: a scope end drops a value only
  if the scope was its last holder, and drops a container's contents
  with it — so the three modes print the same drops in the same order.
- `int`, `float`, `bool` and `char` are register values in the
  compiled code wherever the checker knows the static type: a literal,
  a local, a parameter or result declared with the type, arithmetic,
  comparisons, conditions, a `for i in range(...)` or `for i in a..b`
  counter (a counted loop; no range is built). A scalar is boxed where it
  enters a dynamic context — a container, a field, a payload, a
  generic or untyped parameter, a method call, printing — and taken
  out of its box where it comes back and its static type says it is a
  scalar. A function with scalar parameters or result is called with
  them in registers; its trampoline (for method dispatch, function
  values, tasks) converts from the boxed calling convention.
- A class instance stores a field declared with a scalar type as the
  raw payload, no box; a list whose element type is scalar
  (`list[int]`, `list[float]`, `list[bool]`, `list[char]`)
  stores its elements the same way, 8 bytes each, and so do a `dict`'s
  scalar keys or values and a `set`'s scalar elements; `none`, `true`
  and `false` are immortal singletons. A method call on a receiver whose class the checker knows
  is a direct call to the method; a builtin method on a known `list`,
  `dict`, `set`, `str`, `Option`, `Result` or `Task` is a direct call to
  its runtime helper. Neither allocates. A call through an `Arc` or a
  lock guard, or on a value of unknown type, dispatches at run time
  (the receiver's type decides, user methods first).
- `PAT_MEMSTATS=1` prints the live value counts per kind at exit (a
  kind whose count grows with the work is a leak) and the allocation
  counts per kind (what the compiled code boxes);
  `PAT_CFLAGS="-fsanitize=address -g"` builds the runtime under
  AddressSanitizer (spec/tooling.md).
