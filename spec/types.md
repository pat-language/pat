# pat type system

Static, nominal, fully inferred locally. No runtime duck typing; ad-hoc
polymorphism goes through traits.

## Primitive types

| Type | Description |
|---|---|
| `int` | 64-bit signed integer (`int64` is the same type) |
| `float` | 64-bit IEEE 754 (`float64` is the same type) |
| `int8` `int16` `int32` | signed integers of that width |
| `uint8` `uint16` `uint32` `uint64` | unsigned integers of that width |
| `float32` `float16` `bfloat16` | IEEE 754 single and half precision, and bfloat16 (8-bit exponent, 7-bit fraction) |
| `bool` | `true` / `false` |
| `char` | Unicode scalar value |
  Literal: `'a'` (single-quoted, one character); `s[0]` on a `str` yields a `char`, and so does `for c in s`. `char + char` concatenates into a `str`.
| `str` | UTF-8 string (owned, immutable, `Copy`: a copy shares the text) |
| `none` | the type of the `none` value, spelled like it (unit: `-> none`, `Result[none, E]`) |
| `Never` | the result of a function that does not return (`def stop() -> Never`, §Functions that do not return) |

## Compound types (stdlib)

| Type | Description |
|---|---|
| `list[T]` | growable array |
| `dict[K, V]` | hash map |
| `set[T]` | hash set |
| `tuple[A, B, ...]` | fixed-size product; ordered element by element (the first that differs decides: `Ord` when every element is), hashed from its elements (`Hash` when every element is): a sort key `(-count, name)`, a dict key `(chrom, start)`; unpacked by a tuple assignment `chrom, start = key` (spec/grammar.md) |
| `simd[T, N]` | N lanes of a number type T, computed together (*SIMD vectors*) |
| `ndarray[T, N]` | an N-dimensional array of a number type T, contiguous (*Native arrays*) |
| `range` | lazy `range(a, b, step)` / `a..b` (spec/stdlib.md) |
| `Iterable[T]` | a parameter type: any value whose iteration yields `T` (below) |
| `Iterator[T]` | a generator of `T`s (*Generators*, below) |
| `Option[T]` | `Some(T)` / `None` |
| `Result[T, E]` | `Ok(T)` / `Err(E)` |
| `ptr[T]` | non-owning raw pointer (dereference is `unsafe`) |
| `own ptr[T]` | owning raw pointer (freed on drop) |

A type name in an annotation is a built-in type, a type the program or an
imported module declares, or a type parameter in scope; any other name is the
compile error `unknown type`. pat has no `any` type (Python's `Any`,
TypeScript's `any`): a value whose type the function leaves open is a type
parameter (`def f[T](x: T)`), and a value that is one of several shapes is an
enum (std.json's `Json`).

## Borrow qualifiers (parameter and return position)

| Position | Spelling | Meaning |
|---|---|---|
| parameter | `T` | shared borrow, read-only (a copy if `T: Copy`) |
| parameter | `var T` | mutable borrow, exclusive |
| parameter | `own T` | owned value (moves the argument) |
| return | `T` | owned value |
| return | `ref T` | shared borrow from the parameters or `self` |

In an annotation (`var x: T = ...`, a field), a bare `T` is owned.

## User types

- `class` — nominal product type; fields are owned. Methods (`def`) and
  trait operators (`operator` with `@trait`) are declared in the class
  body. May define `drop(own self)` for deterministic destruction.
  Construction takes every field, by position or by name, in any mix
  (positional first): `Vec2(1.0, 2.0)`, `Vec2(x = 1.0, y = 2.0)`,
  `Vec2(1.0, y = 2.0)`. An unknown, repeated or missing field is a
  compile error. There is no `__init__`; ad-hoc constructors are a
  possible later addition.
- A class's fields and methods have distinct names: a field and a
  method (or the call operator's method) declared with one name is a
  compile error at the later declaration. A field of a function type is
  called where it stands: `h.f(x)` and `self.f(x)` call the function the
  field holds.
- `enum` — nominal sum type; variants may carry payloads. Like classes,
  enums declare methods and trait operators in their body.
- **Static methods.** `@staticmethod` on a method without `self` makes
  a function of the type: it is called on the type, `C.make(1)` (inside
  C's methods too), and `C.make` is its function value. A generic
  type's static method is generic over the type's parameters, inferred
  at the call as a generic function's are (`Bag.of(5)` is a
  `Bag[int]`). Calling it on an instance (`c.make(1)`) is an error
  whose fix is `C.make(...)`.

  ```pat
  class P:
      x: int

      @staticmethod
      def origin() -> P:

          return P(0)
  ```
- `@no_alloc` and `@no_panic`, on a function or a method: the compiler
  checks that nothing it reaches allocates, or panics (spec/effects.md).
- Class decorators: `@copy` (all fields `Copy` → the class is `Copy`),
  `@clone` (generates a `Clone` impl), `@send` (its pointer fields
  cross threads: spec/ownership.md §10), `@c_layout` (memory with C's
  layout, reached through a `ptr`: spec/stdlib.md, std.ptr). A `@copy` value read from a
  variable, a field or an element is a copy wherever it is stored: a
  binding, an assignment, a `return`, a collection literal, a class's
  constructor, an enum variant's (`Some(q)`, `Ok(q)`, `Full(q)`), and
  any argument to a builtin type's method (a list's `append`, a
  Channel's `send`, an Option's `unwrap_or`); a function or method of
  the program copies where its body stores, in every mode.
- A small `@copy` class is a value in the compiled modes: a class of
  one to four fields, each an `int`, `float`, `bool`, `char` or
  fixed-width number (not `float16` or `bfloat16`), with no type
  parameters and no `drop` method. Its value is the words of its fields
  — in a local, a parameter, a result, a method's `self` — so a copy is
  a few word moves and no allocation; a `var self` method or a `var`
  parameter writes the caller's fields in place. Where a value meets
  code that holds a box (a list, dict or set element, a field of
  another class, an enum payload, a closure's capture, a task's
  argument, display and `==`), it is a box of the class, which that
  code reads and writes in place as before. Behaviour is the
  interpreter's in every case; a larger `@copy` class, or one with a
  field of another type, is a box everywhere.

## Type aliases and constraints

- `type Name = T` names a type: `Name` written as a type anywhere in its
  module is `T` (`type Limit = int[ge=1, le=100]`; an alias may name
  another). A `type` statement is a module-level statement; `type(x)`
  remains the builtin.
- Another module imports an alias as it imports a class:
  `from reactive import CellGraph`, or `reactive.CellGraph` after
  `import reactive`. It names the same type there, with the names in it
  meaning what they mean in the alias's module (`Graph` in
  `type CellGraph = Graph[CellVal]` is reactive's `Graph`, whatever the
  importer defines or imports under that name).
- A type may carry **constraints** on its values, in brackets after it
  with pydantic's names: `gt`, `ge`, `lt`, `le`, `multiple_of` (numbers),
  `min_length`, `max_length` (a string's characters, a list's or a set's
  items), `pattern` (a string; a POSIX extended regular expression, as
  std.re's, found anywhere in it): `int[ge=1]`, `str[min_length=3,
  pattern="^[a-z]+$"]`, `list[str][max_length=5]`.
- The same brackets take JSON Schema's **annotations**, which describe
  the values without checking them: `title`, `description`, `examples`,
  `deprecated` (`str[title="Query string", examples=["foo"]]`). A type
  alias carries them to every use (`type Username = str[min_length=3,
  description="A login name"]`).
- A table's column settings (SQLModel's `Field(...)`): `primary_key`,
  `index`, `unique`, `foreign_key="team.id"`
  (`id: Option[int[primary_key=true]] = None`); a database library reads
  them as it reads the constraints.
- `literal=[...]` restricts a value to the ones listed (pydantic's
  `Literal["a", "b"]`): `str[literal=["created_at", "updated_at"]]`.
- A bracket's value is a literal: a number, a string, a bool, `None`,
  or a list or a dict of them.
- A class takes settings of its own in `@schema(...)`, with literal
  values: `extra` (pydantic's `model_config["extra"]`: `"forbid"`
  refuses keys the class lacks) and the annotations `title`,
  `description`, `examples`, `deprecated`
  (`@schema(extra="forbid", examples=[{"name": "ada"}])`). `type_desc`
  writes them after the class's name: `class User @{"extra":"forbid"}:
  ...`.
- An enum takes `@schema(...)` too: `union=true` makes it pydantic's
  union of its variants' payloads (`PlaneItem | CarItem`: a value is the
  first variant's payload that validates, written without its variant's
  name), `discriminator="kind"` a union chosen by that field's literal
  value (`Field(discriminator="kind")`).
- To the checker and the code a constrained type is its base type:
  `int[ge=1]` is an `int` (arithmetic, calls, no wrapper, no check). The
  constraints are metadata for the code that reads outside data into
  typed values — a framework validates them where a request or a file
  comes in: `type_desc` writes a class field's (`age: int @{"ge":0}`),
  and a function value carries its parameters' (patdyn's
  `fn_param_constraints`). An `Option`'s constraints are its value's:
  `Option[str[max_length=50]]`.

## Generics

```pat
class Pair[A: Copy, B: Copy]:
    """Two values.

    first: the first value.
    second: the second value.
    """
    first: A
    second: B

    def swap(self) -> Pair[B, A]:
        """The pair with its values exchanged.

        returns: a pair of (second, first).
        """
        return Pair(self.second, self.first)

def identity[T](x: own T) -> T:
    """The value itself.

    x: any value.
    returns: x.
    """
    return x

class Vec2:
    x: float
    y: float

    @trait(Add[int])            # trait impl with concrete type argument
    operator +(self: Vec2, rhs: int) -> Vec2:
        ...
```

Trait bounds: `def show[T: Display](x: T)`; multiple bounds with `+`
(`T: Display + Copy`).

**Default type parameters.** `class Graph[V: Clone = CellVal]` gives V a
default, after its bounds; classes, enums and generic functions take
them, and a default may name the parameters before it
(`class Pair[A, B = A]`). The parameters with a default come after
those without (an error otherwise), and a default satisfies its
parameter's bounds.

- A type written without a defaulted argument takes the default:
  `Graph` is `Graph[CellVal]`, `Pair[int]` is `Pair[int, int]`.
- A use whose type argument stays open until the end of its block
  takes the default there: `var g = Graph({}, 0)` alone is a
  `Graph[CellVal]`. Inference wins where it fixes the argument
  (`var h = Graph({}, 0)` then `h.put(5)` is a `Graph[int]`), and a
  default does not fix an argument for the statements before the
  block's end (`var m = Nothing` then `match m: case Just(n): n + 1`
  needs the annotation `var m: Maybe = Nothing`).

`Iterable[T]` accepts every value whose iteration yields `T`: `list[T]`,
`set[T]`, `range` (`T` = `int`), a tuple of `T`s, `dict[T, V]` (its
keys), `str` (`T` = `char`), and any iterator of `T`s (below): `File`
and `GzFile` (`T` = `str`), a class or enum of the program's. Inside the function
it supports `for`, comprehensions, `list(xs)`, `set(xs)` and `x in xs`;
it is not indexable. No list is built to pass one. A trait goes on the
type parameter, as a bound:

```pat
def total[T: Add](xs: Iterable[T], start: own T) -> T:
    """The sum of xs, from start.

    xs: the values.
    start: the value to add them to (also the result when xs is empty).
    returns: the sum.
    """
    var t = move start
    for x in xs:
        t = t + x
    return t
```

`start` is owned: with no element, the function returns it, and a
borrowed parameter cannot be returned as an owned value.

### Iterators

A class or enum with a method `next(var self) -> Option[T]` is an
iterator of `T`s. `for x in it` calls `it.next()` once a pass and stops
at the first `None`; nothing is collected first, so an iterator may be
endless or larger than memory. Each pass advances the iterator, so a
named one is a `var` binding (`for x in c` over a plain `c = C()` is an
error). The loop leaves the iterator where it stopped: a `break` keeps
the rest for a later loop.

```pat
class Countdown:
    """The numbers from a start down to 1.

    left: the next number, 0 when done.
    """
    left: int

    def next(var self) -> Option[int]:
        """The next number.

        returns: it, None after 1.
        """
        if self.left == 0:
            return None
        self.left -= 1
        return Some(self.left + 1)
```

An iterator is also an `Iterable[T]`, and `list(it)`, `set(it)`,
comprehensions and `x in it` take it: each takes items from it until it
is done (`x in it` stops at the first item equal to `x`).

### Generators

A module-level function declared `-> Iterator[T]` whose body has `yield`
statements is a **generator**. A call runs nothing: it returns the
generator, an `Iterator[T]`, holding the call's arguments. Each `next()`
runs the body from where it stopped to its next `yield v` and gives
`Some(v)`; once the body ends (its end, a bare `return`) `next()` gives
`None`, and keeps giving it.

```pat
def kmers(seq: str, k: int) -> Iterator[str]:
    """The k-mers of a sequence, in order.

    seq: the sequence.
    k: their length.
    returns: each k-mer.
    """
    for i in range(len(seq) - k + 1):
        yield seq[i:i + k]

def main():
    """Count the distinct 3-mers."""
    var seen: set[str] = set()
    for m in kmers("ACGTACGT", 3):
        seen.add(m)
    print(len(seen))  # 4
```

- **It is an iterator** (above): `for`, `list(g)`, `set(g)`,
  comprehensions, `x in g` and `Iterable[T]` parameters take it, and a
  named one is a `var` binding. `Iterator[T]` is the type of generators;
  a parameter that takes any iterator of `T`s is an `Iterable[T]`.
- **`yield v`** is a statement: `v` has the type `T` and goes to the
  consumer as an argument goes to a call (an object is shared, a scalar
  copied). A generator's `return` takes no value.
- **Errors.** The body raises what its `throws` clause declares, checked
  there as in any function. The call raises nothing; an error that
  leaves the body comes out of the `next()`, `throw()`, `close()`,
  `list(g)` or `for` that ran it, where the checker does not require it
  to be declared (as an awaited future's), and the generator is ended.
  A `try` around that place, or a `throws` of the function holding it,
  takes it. A function that neither catches nor declares it hands it
  on: the interpreter raises it in the caller; the compiled modes end
  the program there with the uncaught error's report (`error:
  ValueError: message`, exit 1) — so do the builtins that take an
  `Iterable[T]` (`sum`, `sorted`, `min`, ...).
- **`throw(e) -> Option[T]`** raises the error `e` at the `yield` the
  generator waits at: the body's `try` there handles it as any error,
  and `throw` gives the next item, `None` if the body ends, or raises
  what leaves it. On a generator not started, or ended, it raises `e`
  at once and the generator is ended (its body never runs).
- **`close()`** raises the runtime's `GeneratorExit` at the `yield` it
  waits at: the body's `finally` blocks run, a bare `except:` sees it,
  and the generator ends; an error other than `GeneratorExit` that
  leaves the body is raised by `close()`, and a `yield` instead is a
  fault (`RuntimeError: generator ignored GeneratorExit`). On a
  generator not started or ended it does nothing.
- **Dropping** a generator that waits at a `yield` closes it: a `for`
  over a generator's call that ends early (`break`, `return`, an error
  of its body) closes it as the loop ends, and a named one when its
  last holder lets it go. An error its close raises is printed on stderr
  (`generator closed with an error: E: message`), never swallowed; a
  panic of its close goes on as the program's panic once the statement
  letting it go is done.
- **How it runs.** A generator runs its body on a stack of its own, made
  at its first `next()` and released at its end, the stack switched at
  each `next()` and `yield`, so a `yield` may sit anywhere in the body:
  in loops, in `try`, `except` and `finally` blocks. A `for` straight
  over a generator's call (`for m in kmers(s, 3):`), when the generator
  has no `try`, no `with`, no lambda or nested function and borrows its
  parameters, compiles to the generator's body with the loop's body at
  each `yield`: no generator is made, and the loop is as fast as one
  written by hand. Both give the same items, in the same order with the
  generator's effects.
- **Where.** The interpreter and the compiled modes (the JIT, Cranelift,
  LLVM) run generators, and so does the wasm target (its contexts
  switched by asyncify: spec/tooling.md) and `--target aarch64-edios`,
  whose system gives the stacks.

A framework's dependency (FastAPI's `yield`) is this protocol: it takes
the value with `dep.next()`, runs the handler, then calls `dep.close()`
— or `dep.throw(e)` with the handler's error, which the generator
handles or raises again. A generator function is an ordinary function
value (`fn() -> Iterator[Db]`): a call through a function value, or a
dynamic call by its kinds string, returns the generator.

```pat
def get_db() -> Iterator[Db] throws HTTPError:
    """A connection for one request, closed after it.

    returns: the connection.
    throws HTTPError: the handler's, after the rollback.
    """
    var db = Db()
    try:
        yield db
    except HTTPError as e:
        db.rollback()
        raise e
    finally:
        db.close()
```

### Value parameters

A type parameter bounded by a scalar type — `int`, a fixed-width
integer, `bool`, `char` — is a **value parameter**: a value fixed at
compile time, usable as a constant in the body.

```pat
def count[K: int](seq: str) -> int:
    assert K > 0 and K <= 32       # checked at compile time
    ...

class Matrix[R: int, C: int]:
    cells: list[float]

def mul[R: int, K: int, C: int](a: Matrix[R, K], b: Matrix[K, C]) -> Matrix[R, C]:
    ...
```

- **One instance per value.** Each distinct tuple of values gets its own
  copy of the function or class, where the parameter is a literal (the
  backends fold `if K == 32:` and arithmetic on it). The copy's class is
  named by its values: an instance prints as `Matrix[2, 3](...)` and
  `type(m)` is `Matrix[2, 3]`.
- **A function's values** are given at the call, as constant
  expressions (literals, the enclosing instance's value parameters,
  arithmetic, comparisons, boolean operators): `count[3](seq)`,
  `count[K + 1](seq)`. When every value parameter appears in a
  parameter's type, the call infers them from the arguments' types:
  `mul(a, b)`. A value no parameter's type mentions must be given:
  `count(seq)` is an error.
- **A class's values are part of its type**: `Matrix[2, 3]` and
  `Matrix[3, 2]` are different types, so `mul(a, a)` with
  `a: Matrix[2, 3]` is a type error. Like a collection's element type,
  they come from an annotation or the expected type
  (`var m: Matrix[2, 3] = Matrix(cells)`, a function's return type);
  there is no explicit `Matrix[2, 3](...)` constructor form. A type
  argument in a value position is an integer, in a type position a
  type.
- **Constraints** are asserts on the value parameters alone: decided
  per instance at compile time (`assert K <= 32` with `K = 40` is a
  compile error naming the values). No new keyword.

## Traits

- `trait` defines a contract. Methods and operators are declared in the
  class/enum body; a `@trait(Name)` decorator marks a trait impl, a
  `def` without it is an inherent method. There are no free-floating
  `impl` blocks: a trait can only be implemented where the type is
  defined (coherence by construction).
- `Self` refers to the implementing type.
- Bounds resolve operators and methods on type parameters: inside
  `def add[T: Add](a: T, b: T)`, the expression `a + b` resolves through
  the `Add` declaration, and `x.area()` resolves through `T: Area`. At a
  call site the inferred type argument must satisfy the bound (a missing
  impl is a compile error naming the type and the bound).
- A trait's signature without `self` is a static function: a type
  implements it with a static method (`@trait(T) @staticmethod def
  make() -> C`), and generic code calls it on the type parameter,
  `V.make()` with `V: T` (`V.default()` with `V: Default`). Each
  instance calls its type argument's.
- A signature's `throws` belongs to the contract. A call through a bound
  (a method, an operator, a static function) raises what the trait's
  signature declares: the generic function catches it or declares it, as
  for a call on a class. An implementation may declare fewer errors than
  its trait, or others: a call on the type itself raises what the
  implementation declares, and a type whose implementation raises an
  error the trait does not declare does not satisfy the bound (a matrix
  whose `+` raises `ValueError` is added as such, and is no `T: Add`).
- An implementation of `Hash`, `Display`, `Clone`, `Drop` or `Error`
  declares no `throws`: `print`, a container's copy and a scope's end
  call it where no call is written. One of `Eq` or `Ord` may: `a == b`
  and `a < b` raise its errors, and the library's own comparisons
  (`x in xs`, `xs.sort()`, `==` of two lists) do not take its type.
- A bound on a type parameter only the result gives (`def zero[V:
  Default]() -> V`, `var d: D = zero()`) is checked where the
  enclosing block has fixed it.
- *Open:* trait objects (`ref Display`) — v1 is generics only.

## Inference

- Hindley-Milner style, local to each function body.
- **Let-generalization**: an immutable binding (`x = expr`) generalizes the
  free type variables of its type, so `f = identity` is polymorphic and can
  be used at many types. Mutable bindings (`var x = expr`), function
  parameters, loop variables, and pattern bindings are monomorphic (the
  value restriction).
- Every `def` is an inference boundary: **parameter types must be annotated**
  (a bare `T` parameter is a shared borrow). Return types are inferred when
  omitted: from the `return` statements, and `none` when no `return` gives a
  value. Local bindings are always inferred; annotations on locals are
  optional and checked.
- Lambda parameter types are inferred from the calling context; if the context
  does not pin them down, the compiler asks for an annotation. A lambda
  bound to a name is typed by the binding's annotation
  (`g: fn(int) -> int = lambda y: y + 6`) or by the name's uses in the
  block (`g = lambda y: y + 6` then `g(1)`, `xs.map(g)`): its body is
  checked at the end of the block. Such a lambda is monomorphic when its
  body applies an operator, a field or method access or an index to a
  parameter; one that only passes its parameters on (`id = lambda x:
  x`) generalizes like any immutable binding.
- **Constructor type arguments are inferred** from the call arguments:
  `list(range(3))` is a `list[int]`; `Pair(1, "one")` is
  `Pair[int, str](1, "one")`. An empty collection is pinned by an
  annotation (`var xs: list[int] = []`) or by a later use.
- **Every type argument is fixed.** A construction or a generic call
  whose type argument nothing fixes (not the arguments, an annotation,
  a later use, nor brackets) takes the parameter's default; a parameter
  without one is a compile error at the call, which names the parameter
  and gives both fixes: `var g = G({})` of `class G[V]` with nothing
  else naming V asks for `var g: G[int] = G({})` or `G[int]({})`, and
  `print(len(empty()))` for `empty[int]()`.
- **Explicit type arguments.** `Graph[CellVal]({}, 0, [])` constructs a
  `Graph[CellVal]`: a generic class's constructor takes its type arguments
  in brackets, and the call's arguments are checked against them.
  `empty[str]()` calls a generic function at `T = str` (a static method
  too: `Box.make[int](5)`). A missing argument with a default takes it
  (`Pair[int](1, 2)` is a `Pair[int, int]`); the count and the bounds
  are checked. Inside a generic body the brackets name its parameters
  (`Box[T]([])`). The built-in collections take an annotation instead
  (`var xs: list[int] = []`), and `Graph[CellVal]` alone, not called, is
  a type value, as `Graph` is.
  The collection literals (`[1, 2, 3]`, `{"k": v}`, `{1, 2}`) are the
  preferred form for non-empty collections (see grammar.md, Constructors).

## Numeric behavior

- `int` is 64-bit signed; `float` is 64-bit IEEE 754 (a C `double`). The
  explicit widths are spelled out, NumPy/Go style: `int8` .. `int32`,
  `uint8` .. `uint64`, `float32`, `float16`, `bfloat16`; `int64` and
  `float64` are other names of `int` and `float`. No `double` type, no
  short aliases (`i32`, `f32`), no literal suffixes.
- **Literals take the expected type.** An integer literal is any integer
  type, a float literal any float type; the context decides (an
  annotation, a parameter, the other operand: `x + 1` with `x: uint8` is a
  `uint8` sum), otherwise `19` is `int` and `19.9` is `float`. A literal
  that does not fit its type is a compile error (`x: uint8 = 256`,
  `x: uint8 = -1`). An integer literal takes any float type where one
  is expected (`var h: float32 = 1`, `x * 2` with `x: float32`,
  `var v: list[float32] = [19.9, 5, 42.0]`); arithmetic on integer
  literals there is float arithmetic (`var f: float = 1 / 4` is 0.25).
- **`int` widens to `float`, as in Python.** Where an `int` meets a
  `float`, the int is converted to the float it equals:
  - arithmetic and comparisons between them are float ones: `3 + 1.5`
    is 4.5, `n * 0.5`, `3 < 3.5` is true, `2 == 2.0` is true;
  - an int value where a float is expected is widened: assigned to a
    float variable or field (`var f: float = n`, `p.x = n`), passed to
    a float parameter (`sqrt(n)`, `P(n, 2.5)`), returned from a
    function declared `-> float`, stored as an element of a
    `list[float]` or a value of a `dict[K, float]` (`xs.append(n)`,
    `d[k] = n`);
  - a collection literal, a conditional expression or `max`/`min` that
    mixes ints and floats is of floats: `[0, 1.5]` is `list[float]`
    (`[0.0, 1.5]`), `n if c else 0.5` is a float, `max(1, 2.5)` is 2.5,
    `sum([n, 1.5])` a float sum.

  A value is widened, a collection is not: a `list[int]` stays a
  `list[int]` (`[float(x) for x in xs]` makes floats of it). The
  fixed-width kinds keep their explicit conversions: an `int` widens
  to `float` (64-bit) only — `var h: float32 = n` is a compile error,
  write `float32(n)` — and `int8` .. `uint64` widen to nothing.

  The one exception keeps Python's meaning of `/`: an **integer `/`,
  `//` or `%` whose result would be widened is a compile error**,
  because pat's integer `/` truncates where Python's divides as floats.
  `var f: float = a / b`, `x * (a / b)`, `g(a / b + 1)` with
  `def g(y: float)` and `a / b < 0.5` are rejected with the message
  "integer `/` truncates: write `float(a) / b`" (for `%`: "integer `%`
  is an integer remainder", for `//`: "integer `//` is an integer
  quotient"); `float(a) / b` is the float division, and
  `a / b` alone stays the integer one (`7 / 2` is 3).
- **No implicit conversion between widths.** `x + n` with `x: uint8` and
  `n: int` is a compile error; convert explicitly: `int(x)`, `uint8(n)`,
  `float32(f)`. A conversion is checked — a value outside an integer
  type panics (`RuntimeError: integer overflow`); a float converts to an
  integer by truncating toward zero, and a float whose truncation is
  outside the type, an infinity or a NaN panics so (`int(2.0 ** 63)`,
  `int(float("nan"))`, `uint8(-1.0)`; `uint8(-0.5)` is 0); a float type rounds to nearest,
  ties to even, once, from the exact value of the operand (`float32` of
  the `uint64` 2^63 + 2^39 + 1 is 2^63 + 2^40, though its `float` is
  2^63 + 2^39, the middle of two float32 values). A bool converts to
  every number type as 0 or 1 (`uint64(a < b)`, `float(flag)`), a
  zero-extension in compiled code.
- **Arithmetic panics on overflow** at every width: `+`, `-`, `*`, `**`,
  unary `-`, `/` and `//` of the smallest value by -1. Unary `-` is not
  defined on the unsigned types.
- **Integer division**, on `int` and every integer type: `/` truncates
  toward zero (`-7 / 2` is `-3`); `//` rounds toward negative infinity
  (`-7 // 2` is `-4`), as in Python; `%` is the remainder of `//`, with
  the divisor's sign (`-7 % 2` is `1`, `7 % -2` is `-1`), so `a == (a //
  b) * b + a % b`. The remainder with the dividend's sign — C's and
  Rust's `%` — is `a.rem(b)` (`(-7).rem(2)` is `-1`). A zero divisor
  panics (`RuntimeError: division by zero`) for `/`, `//`, `%` and
  `rem`. `a //= b` assigns `a // b`.
- **Float `//` and `%`** are Python's: `a // b` is the floor of the
  quotient as a float (`-7.5 // 2.0` is `-4.0`), `a % b` the remainder
  with the divisor's sign (`-7.5 % 2.0` is `0.5`, `7.5 % -2.0` is
  `-0.5`), the two consistent with each other (`1.0 // 0.1` is `9.0`,
  as `1.0 % 0.1` is `0.09999999999999995`). A zero divisor gives `inf`,
  `-inf` or `nan`, as `/` does. A program built with `patc
  --no-overflow-checks` (spec/tooling.md) wraps `int`'s `+`, `-` and
  `*` at 64 bits instead, and keeps every other check: the checks cost
  a program of integer-heavy loops some 10% (a genomics aligner: 11%), and a
  program that passes its tests checked may be built without them.
- **Float `**`** is correctly rounded: the exact power rounded to the
  nearest value of the operands' type, ties to even, the same bits on
  every system and in every mode (CORE-MATH's pow; a float32's is its
  powf; a float16's and a bfloat16's is the float power rounded again,
  which is the correctly rounded one on each of their 2^32 pairs). An
  exact power or root is exact (`2.0 ** 10.0` is `1024.0`, `9.0 ** 0.5`
  is `3.0`). The special cases are C's (Annex F): `x ** 0.0` is `1.0` and
  `1.0 ** y` is `1.0` even for a NaN `x` or `y`, a negative base with a
  non-integer exponent is NaN, `0.0 ** -1.0` is `inf`, `(-0.0) ** -1.0`
  is `-inf`. An `int` operand of a float power converts to float first.
- **Wrapping is explicit**: `a.wrapping_add(b)`, `wrapping_sub`,
  `wrapping_mul`, `wrapping_neg()` keep the low bits (hashes, rolling
  k-mers), on `int` and every integer type. `K.wrapping(x)` converts an
  integer to the integer type K keeping the low bits, where `K(x)` panics
  for a value that does not fit.
- **Checked arithmetic is a value**: `a.checked_add(b)`, `checked_sub`,
  `checked_mul`, `checked_div`, `checked_mod` give `Some(result)` where
  the operator gives the result and `None` where it would panic
  (overflow, a zero divisor), on `int` and every integer type — the
  value channel for arithmetic, as `xs.get(i)` is for indexing.
  `checked_mod` is `%`'s (floored: `(-7).checked_mod(2)` is `Some(1)`);
  `checked_div` is `/`'s and is `None` exactly where `//` panics.
- **Bits.** `& | ^ ~` and the shifts work on every integer type; a shift
  drops the bits shifted out and panics on a count outside the type's
  width (the count is any integer type). `>>` is arithmetic on a signed
  type, logical on an unsigned one.
- **Floats follow IEEE 754**, at every width and in every mode: a float
  operation never panics. Division by zero gives `inf`, `-inf` or `nan`
  (`1.0 / 0.0` is `inf`, `1.0 / -0.0` is `-inf`, `0.0 / 0.0` is `nan`);
  overflow gives `inf` or `-inf` (`1e308 * 10.0`); `inf - inf` and
  `0.0 * inf` give `nan`. Float `==` compares numbers, not values:
  `0.0 == -0.0` is true although `1.0 / 0.0` and `1.0 / -0.0` differ, and
  `nan == nan` is false (`isnan(x)` tests for it, std.math), and so is
  every ordering comparison with `nan` (`<`, `<=`, `>`, `>=`). Only the
  integer types panic on division by zero and overflow.
- **Floats of a width** compute at that precision: each operation is
  rounded once to the type (correctly rounded for `+ - * /`). Printing
  gives the shortest decimal that reads back as the same value of the
  type, rounded once to it, and of those the nearest (halfway, the even
  one), as Python's `repr` does for `float` (`float32(0.1)` prints
  `0.1`, the float16 `0.015625` prints `0.01563`).
- **Printing a float** follows Python's `repr`: an integral value below
  1e16 with `.0` (`2.0`, `9999999999999998.0`), any other as the
  shortest decimal that reads back as the same value, in the exponent
  form from 1e16 and below 1e-4 (`1e+16`, `1.2345678901234568e+16`,
  `1e-05`), `inf`, `-inf`, `nan`. The same in every mode and for every
  float width.
- **Storage.** A list, set or dict of a fixed-width type holds its values
  at the type's width: a `list[uint8]` is one byte per element.

## SIMD vectors

`simd[T, N]` holds N lanes of T — `int`, `float`, a fixed-width integer
or `float32` (not `float16` / `bfloat16` yet) — with N a power of two
from 1 to 64. Its lanes are computed together: on vector registers in
compiled code.

```pat
var a: simd[float32, 4] = simd([1.0, 2.0, 3.0, 4.0])  # the lanes of a list
var b: simd[float32, 4] = simd(0.5)  # one value in every lane
var c = a * b + a  # lane by lane
print(c.sum(), c.max(), c[0], len(c))  # reductions, a lane, N
```

- **Construction**: `simd(x)` puts x in every lane, `simd(xs)` takes the
  lanes of a list of N values (another length panics). T and N come
  from the expected type, like an empty collection's element type.
- **Operators**: `+ - * /`, unary `-`, and on integer lanes `& | ^ << >>`,
  lane by lane; a scalar of the lane type is used in every lane
  (`v * 2.0`). `==` compares every lane (a `bool`). No ordering. A
  shift and an integer division are the scalars' in each lane: a count
  outside the lane's width panics, as do a zero divisor and the least
  value divided by -1; the panic is the first failing lane's.
- **Integer lanes wrap** on overflow (`+ - *`): vector hardware's
  arithmetic, and checking each lane would cost what SIMD saves. This
  is the one place pat's arithmetic does not panic on overflow. Float
  lanes compute at T's precision.
- **Reductions**: `v.sum()` (in lane order: a float sum is exactly the
  lane-by-lane one; an integer sum wraps), `v.min()`, `v.max()` (in lane
  order, each lane against the one kept: `min` takes a lane below it,
  `max` a lane not below it — between unordered floats `min` keeps the
  earlier, `max` takes the later).
  `v[i]` reads a lane, `len(v)` is N, `for x in v` iterates the lanes.
- **Lane-by-lane methods**:
  - `a.maximum(b)`, `a.minimum(b)` — each lane `x if x > y else y`
    (`<` for `minimum`); for an unordered pair of floats, `b`'s lane.
  - `a.saturating_add(b)`, `a.saturating_sub(b)` — on integer lanes: the
    exact result held at the lane type's bounds (`uint8`: 250 + 10 is
    255, 3 - 9 is 0).
  - `v.shift_lanes(k)` — lane `i` takes lane `i - k`; the lanes left
    empty are 0 (`k` > 0 moves the lanes up, `k` < 0 down).
  - `v.rotate_left(n)`, `v.rotate_right(n)` — on integer lanes: each
    lane's bits rotated by the one count `n: int`, as the integer
    method (spec/stdlib.md).
  - `v.swap_bytes()` — on integer lanes: each lane's bytes in the other
    order.
- **In memory**: a `ptr[simd[T, N]]`'s elements are N lanes of T packed
  (spec/stdlib.md §std.ptr): `p[i]` reads a vector, `p[i] = v` writes
  one.
- **Compiled code** (release builds): a simd local, parameter or result
  lives in vector registers, and the operators, the reductions, the
  lane-by-lane methods and a `ptr[simd]`'s reads and writes are vector
  instructions — a loop of them allocates nothing. So at every lane
  count: a vector wider than the CPU's is several of its vectors.
- `simd[T, N]` is `Copy` and immutable: an operation makes a new
  vector.

## Native arrays

`ndarray[T, N]` holds numbers of one type T — `int`, `float`, or a
fixed-width type — in one contiguous row-major block (packed: a
`float32` element takes 4 bytes), with its shape. N, the rank, is part
of the type; the extents are not, and are checked at run time.

```pat
var a: ndarray[float32, 2] = ndarray([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]])
var z: ndarray[int32, 3] = ndarray((2, 3, 4), 0)  # a shape, a fill value
r = ndarray(range(10))  # ndarray[int, 1]
a[0, 1] = 7.0
print(a * 2.0 - a, a.sum(), a.mean(), a.shape(), matmul(a, b))
```

On two rank-2 arrays `*` is element by element (the Hadamard product,
like NumPy's `*`); the matrix product is `matmul(a, b)`. `a ** n` with an
int `n` is the matrix power, `a ** -1` the inverse (see std.array).

- **Construction**: `ndarray(xs)` takes a list nested once per
  dimension (its depth is N; lists of unequal lengths panic) or a
  `range`; `ndarray(shape, fill)` takes an int (rank 1) or a tuple of N
  ints and the value of every element. T comes from the elements, the
  fill value, or the expected type. A negative extent panics
  (`RuntimeError: a negative ndarray extent`), and so do extents whose
  element count, strides or bytes overflow int64 (`RuntimeError:
  ndarray too large`; a zero extent counts as one there, as in NumPy's
  check)
- **Indexing**: `a[i, j]` reads or writes an element, one int per
  dimension (a negative one counts from the end; out of bounds panics).
  `len(a)` is the first extent.
- **Views**: fewer ints than dimensions, or a slice in a dimension, is a
  view of the dimensions left — `a[1]` (a row), `a[:, 2]` (a column),
  `a[0:2, 1:]` (a block), `a[1:]` (rows). A slice's bounds follow list
  slicing (a negative bound counts from the end, then each is clamped to
  the extent; `a[-2:]` is the last two rows). A view
  shares the array's elements: it is a **borrow** of the array, checked
  at compile time like any part of a value (spec/ownership.md §2) — the
  array cannot be mutated or moved while a view of it is in use, and a
  copy is an explicit `.clone()`. So whether an operation copies is
  never a question: indexing and slicing never copy; `.clone()` and
  arithmetic make new arrays.
  - `a[1] = b` / `a[0:2, 1] = b` write an array of the view's shape
    into the view (another shape panics).
  - `a.reshape(shape)` is a view of the same elements under another
    shape of the same size (rank: the shape's length); a strided view
    cannot be reshaped (a panic: `clone()` it first).
  - `a.transpose()` is a view with the dimensions in reverse order (a
    matrix's transpose, no copy); `matmul` reads a transpose or a block
    of a matrix in place.
  - `a.into_shape(shape)` takes the array (it is moved) and returns its
    elements under another shape of the same size, without a copy: an
    array of its own, not a view.
  - `a[lo:hi] = b` writes a one-axis slice, as `a[lo:hi, j] = b` writes a
    block.
  - `a.broadcast_to(shape)` is a read-only view with `shape`: the
    array's dimensions align on the last ones, an extent of 1 repeats
    (another mismatch panics). This is the only broadcasting: two arrays
    of different shapes never combine implicitly.
- **Operators**: `+ - * / %` and unary `-`, element by element, on two
  arrays of one type and shape (shapes that differ panic: no implicit
  broadcasting), or with a scalar of the element type used in every
  element (`a * 2.0`, `a - a.mean()`). Each element operation follows
  T's scalar rules: an integer overflow panics, an integer division by
  zero panics, `/` on integers truncates, a float kind rounds at every
  operation. `==` compares the shapes and every element (a `bool`).
- **Reductions**: `sum()` — of `float` and `float32` elements, NumPy's
  pairwise sum (0 plus the elements summed in blocks of up to 128 with
  eight running sums, at the element's precision), NumPy's result to
  the last digit for a contiguous array or a 1-D view (a
  multi-dimensional view is summed in row-major order; NumPy's own
  order there can differ in the last digit); of the other kinds, in
  element order by T's rules (a float16 sum rounds at every step) —,
  `min()`, `max()`, `argmin()`, `argmax()` (the first position; empty
  panics), `mean()` (a `float`: of `float` elements NumPy's, the
  pairwise sum over the count; of the others a running sum in double
  precision). Checked against NumPy 2.5 and Python 3.15 by
  tests/data/sum (tools/sum_refs.py). Also `shape()` (a `list[int]`), `size()`,
  `to_list()` (the elements in row-major order), `clone()`.
- **std.math of an array**: a one-argument std.math function (`sqrt`,
  `exp`, `log`, `tanh`, `fabs`, `floor`, ...) of a `float` or `float32`
  array is the array of its results, element by element (NumPy's
  ufuncs), computed in double precision and rounded to the element type.
- `matmul(a, b)` multiplies two rank-2 arrays (std.array): through
  the system's BLAS for `float` and `float32` where one is found at
  run time (Accelerate on macOS, OpenBLAS or the reference CBLAS on
  Linux), else element by element by T's rules (wasm). A BLAS may sum
  in another order, so a `float` product can differ in its last bits
  between a program run with BLAS and without.
- `ndarray[T, N]` is `Clone`, not `Copy`: it follows a list's
  ownership rules (spec/ownership.md §2) — `b = a` borrows, `move a`
  transfers, `a.clone()` copies the elements.

## Operator traits

`a + b` desugars to a trait method lookup. A missing impl is a compile error
naming the operator and both types.

| Operator | Trait | Declared as |
|---|---|---|
| `a + b` | `Add[Rhs]` | `operator +(self: Self, rhs: Rhs) -> Self` |
| `a - b` | `Sub[Rhs]` | `operator -` |
| `-a` | `Neg` | `operator -(self) -> Self` (self alone; no `throws`) |
| `f(args)` | `Call` | `operator ()(self, ...) -> T`: the parameters (with defaults, keywords) are the call's; `var self` makes calling mutate |
| `~a` | `BitNot` | `operator ~(self) -> Self` (self alone; no `throws`); on an `int`, the bitwise complement (`~x` is `-x - 1`) |
| `a * b` | `Mul[Rhs]` | `operator *` |
| `a / b` | `Div[Rhs]` | `operator /` |
| `a // b` | `FloorDiv[Rhs]` | `operator //` |
| `a % b` | `Mod[Rhs]` | `operator %` |
| `a ** b` | `Pow[Rhs]` | `operator **` (exponentiation, Python custom) |
| `a ^ b` | `BitXor[Rhs]` | `operator ^` (bitwise xor) |
| `a & b` | `BitAnd[Rhs]` | `operator &` |
| `a \| b` | `BitOr[Rhs]` | `operator \|` |
| `a << b` | `Shl[Rhs]` | `operator <<` |
| `a >> b` | `Shr[Rhs]` | `operator >>` |
| `a == b` | `Eq` | `operator ==(self, other) -> bool` |
| `a != b` | `Eq` | `operator !=` (default: `not (a == b)`) |
| `a < b` | `Ord` | `operator <(self, other) -> bool` |
| `a > b` | `Ord` | `operator >` |
| `a <= b` | `Ord` | `operator <=` |
| `a >= b` | `Ord` | `operator >=` |
| `a[i]` | `Index[I]` | `operator [](self: Self, index: I) -> T` |
| `a[i] = v` | `IndexMut[I]` | `def set(var self, index: I, value: T)` |
| `x in c` | `Contains[T]` | `def contains(self, item: T) -> bool` |
| `a == b`, `!=`, `<`, `<=`, `>`, `>=` | `Compare` | `operator >[T](self, other: T) -> R`: a comparison that builds a value of any type |

Notes:

- A class or enum may implement `Display` (`@trait(Display) def fmt(self)
  -> str`, exactly that shape): `print`, `eprint`, f-strings and `str()`
  then print it through `fmt`, including when it sits inside a list,
  tuple, dict, set, another class's field or an enum payload. A type
  without an impl keeps the structural display (`Point(x = 1, y = 2)`,
  `Some(3)`); every type is `Display` for the `T: Display` bound.
- Implementing `Ord` requires all four comparison operators.
- `@trait(Compare)` makes a comparison build a value instead of
  deciding one: `col("age") > 18` is an SQL condition
  (SQLAlchemy's columns, NumPy's arrays). Each of the six operators is
  declared on its own, with any operand type and any result type, and
  may take type parameters after its symbol (`operator >[T: Clone](self,
  other: T) -> Expr`). The class's instance is the left operand; a
  chain (`a < b < c`, spec/grammar.md) compares bools as usual: it
  calls the class's `Eq` and `Ord` operators, never its `Compare` ones
  (without those, the comparison panics: `no operator`). A `Compare`
  type is not `Eq` or `Ord`: `in`, `contains`, sorting and dict keys use
  those.
  Python's names reach the operators as methods (`__gt__`).
- Tuples of one type order lexicographically: the first unequal items
  decide (`(1, 2) < (1, 3)`, `("b", 1) < ("b", 2)`), for items that are
  numbers, strings, chars or such tuples; a tuple of other values has
  no ordering.
- `operator []` may return an owned `T` or `ref T` (a borrow of `self`,
  spec/ownership.md §4): `var e = a[i]` is then a shared borrow of `a`.
- Compound assignment `a += b` desugars to `a = a + b`, the target's
  receiver evaluated once: `xs[f()].n += 1` calls `f` once.

## Built-in traits

| Trait | Role |
|---|---|
| `Copy` | implicit copy on assignment / argument passing (marker) |
| `Default` | `@staticmethod def default() -> Self` — the type's default value, `V.default()` through a bound `V: Default`; the builtins have it (`int` 0, `float` 0.0, `bool` false, `str` "", `char` `'\0'`, an empty list, dict or set, `Option` None, a tuple of `Default` elements); a class or enum by `@trait(Default) @staticmethod def default() -> C` (`@clone` and `@copy` do not derive it) |
| `Clone` | `.clone()` — deep copy; implied by `Copy`; `@clone` derives it for a class; an enum has it when every payload type has it (a recursive enum included), as `Option` and `Result` do |
| `Drop` | `drop(own self)` — deterministic destruction |
| `Error` | `def message(self) -> str` — required for `raise`; supertrait `Send` |
| `Display` | `def fmt(self) -> str` — used by `print`, f-strings and `str()` |
| `Len` | `def len(self) -> int` — used by `len(x)` |
| (iterator) | `def next(var self) -> Option[T]` — makes a class or enum iterable by `for` (structural: no `@trait` declaration). A `for` or a comprehension over one whose `next` declares `throws` raises its errors; `list(it)`, `x in it` and an `Iterable[T]` parameter take one that declares none |
| `From[E]` | error conversion used by `?` |
| `Send` / `Sync` | auto traits for concurrency (see below) |

## Errors: two channels, one rule

The rule: **can a correct program reach this at runtime?** If yes, it is a
*declared error* (typed, catchable). If no, it is a *panic* (uncatchable).
Each error type belongs to one channel, so `except E` tells from `E` alone
what it catches: an *error type* travels the declared channel only, a
*fault type* the panic channel only (the table below).

### What `try` catches

| Error types — the declared channel | Fault types — the panic channel |
|---|---|
| `IoError`, `ValueError`, every class with `impl Error` | `RuntimeError`, `IndexError`, `KeyError`, `AssertError`, `TypeError`, `NameError`, `AttributeError`, `PoisonError`, `ImportError` |
| come from `raise`, `?` and `with` only | come from the runtime only: an index out of bounds (`IndexError`), a missing key (`KeyError`), an integer overflow or division by zero, `unwrap()`/`expect()` on an `Err` or a `None`, a closed file read or written, a shape mismatch (`RuntimeError`), a poisoned lock (`PoisonError`) |
| listed in `throws`, caught by `except E`, bare `except:` and the try-expression | the checker rejects `raise`, `throws` and `except` naming one; no `try` catches one |

`panic("msg")` and a failed `assert` are faults with no type: they print
`panic: msg` (`panic: assertion failed`).

A failure a correct program meets — bad input, a missing file, a key
that may be absent — takes the **value channel**: `get` returns an
`Option` where indexing panics (`xs.get(i)`, `d.get(k)`), and a fallible
operation returns a `Result` (`open`, `read_csv`, `regex`), which `?`
turns into a declared error. `unwrap()` and `expect()` turn an `Err` into
a fault instead: `RuntimeError: called unwrap() on Err: E: message`
carries the error's report, and nothing catches it.

### The declared error channel

- `def f(...) -> T throws E1, E2:` declares the error types that can escape
  `f` via explicit `raise`/`?`. No `throws` means no declared raises: a
  `raise` or `?` of an undeclared type is a compile error.
- `raise expr` — `expr` must implement `Error`, and its type must be declared
  by the enclosing function or caught by an enclosing `try`.
- `Result[T, E]` + `?` — the typed *value* channel: return it, store it,
  `match` on it. `?` unwraps `Ok` and raises `Err`, converting the error via
  `From`; `?` bridges the value channel into the declared channel.
- `with` on a `Result` binds the `Ok` value; an `Err` raises at the `with`
  (declared). On a `File` or a `GzFile` it raises the `IoError` of the
  close too, at the end of the block ([ownership.md §6](ownership.md#6-with-raii)).
- `try` / `except` / `else` / `finally` — zero-cost (table-based unwinding);
  the happy path is free. `except Type as e:` catches by type; bare
  `except:` catches all *declared* errors that can escape the block. The
  checker verifies exhaustiveness: everything that can escape the block is
  caught or declared by the enclosing function. A `finally` that raises,
  panics or returns replaces what the body was ending with, as Python's.
  A panic runs no `finally`, in any mode: the drops of the values in use
  alone, so what must happen even then belongs in a `drop`.
- The **try-expression** yields a value: `y = try parse(s) except 0` is
  the value of `parse(s)`, or `0` when it raises any declared error;
  `y = try parse(s) except ValueError then 0` catches only `ValueError`,
  and any other error propagates as from a statement. The value and the
  fallback have one type. A panic is not caught.
- Unwinding runs `drop` for every owned value in scope (RAII).
- `trait Error: Send` — declared errors are always `Send`, so they can cross
  task/future boundaries.
- `main` may declare `throws`; the runtime catches at the top, prints
  `E: message`, and exits non-zero.
- **Lambdas are not error boundaries**: their raises roll up to the enclosing
  function's `throws` set (the lambda's throws set is inferred from its body
  and checked at each call site). A raising lambda cannot escape its defining
  function — use a named function (first-class in pat). A function type
  is `fn(A, B) -> R`, each parameter with its mode as a `def` writes it
  (`fn(var A) -> R`, spec/ownership.md §4), with its errors before the
  arrow: `fn(str) throws ValueError -> int`. Calling a function-typed parameter raises what its
  type declares (the caller handles or declares it). A function given to
  one may raise only what that type declares, whether it is a lambda, a
  named or a nested function, a name bound to one of them or another
  function-typed parameter: `apply(lambda s: parse(s), "x")` is a compile
  error when `parse` raises a `ValueError` and `apply` takes a
  `fn(str) -> int`. The functions of the library that call one they are
  given take one that raises nothing (`map`, `filter`, `fold`,
  `sorted(key=)`, `max(key=)`, `min(key=)`, `Option`'s and `Result`'s
  `map`...): a `for` loop, or a comprehension (`[parse(s) for s in xs]`),
  carries the error. `par_map` takes any, and raises what it raises. An
  error caught inside a lambda (`lambda s: try parse(s) except 0`) does
  not leave it, and a panic is no error of a function. A function out of
  a field, an element or a call has a type that does not say its errors:
  it is not checked where it is given.
- `patfmt` auto-adds missing `throws` types from explicit `raise`/`?` sites
  (type-aware: it runs the checker; it reports what it added).

### The panic channel

- `panic("msg")` — an explicit "this cannot happen"; undeclared and
  *uncatchable* by `try`/`except` (not even bare `except:`).
- A failed `assert` panics.
- Implicit runtime faults panic with a fault type (*What `try`
  catches*): `IndexError`, `KeyError`, `RuntimeError` (an integer
  division by zero or overflow; float arithmetic follows IEEE 754 and
  does not panic), `TypeError`, `NameError`, `AttributeError`,
  `PoisonError`, use-after-move, and the interpreter's safety-net
  checks.
- Panics still unwind: `drop` runs for every owned value in scope (RAII).
  The runtime boundary — `main`, the REPL loop — reports the panic
  (`panic: msg`, backtrace in compiled mode) and exits non-zero (or
  continues, in the REPL). User `try`/`except` cannot catch panics.
- The legitimate "catch a fault" cases use the value channel: the stdlib
  provides `get` → `Option`/`Result` accessors instead of index → panic.

### Functions that do not return

`-> Never` declares that a function does not return: it ends the program,
stops the machine or loops for ever. `exit` is `(code: int) -> Never`.

```pat
def fail(what: str) -> Never:
    """End the program with a message.

    what: the message
    """
    eprint(what)
    exit(2)

def port(text: str) -> int:
    """A port number, or the end of the program.

    text: the number's text
    returns: the port
    """
    n = match text.parse_int():
        case Some(v): v
        case None: fail(f"not a number: {text}")
    if 0 < n < 65536:
        return n
    fail(f"no such port: {n}")
```

- The compiler proves it: a body whose end a path can reach is a compile
  error, and so is a `return` in it. A path ends as in any function
  (spec/grammar.md): a `panic(...)`, a `raise`, a `while true` loop that
  no `break` leaves, a call of a function that does not return.
- Nothing runs after such a call: a function with a result needs no
  `return` there, and what the path moved stays usable on the others
  (spec/ownership.md §3).
- The call is a statement, the value of a `return`, a lambda's body, or a
  branch of a `x if c else y`, of a `match` expression or of a
  `try ... except`: the expression has the type of its other branches.
  Elsewhere it is a compile error, as it gives no value.
- `Never` is the result of a named function alone: a `def`, a method, a
  trait's function (each implementation declares it too), a nested
  function. Variables, parameters, containers, type arguments and
  function types do not name it. A function that does not return, taken
  as a value, is one of result `none`.
- `throws E` beside it: the function may raise, and does not return
  otherwise. The caller handles or declares E as usual.
- An `async def`, a generator, an operator and a @kernel function declare
  another result.
- The caller's values are dropped as the end that the callee chooses says:
  none for `exit` or an endless loop, all of them for a panic or a raise.
- In an `extern "C"` block `-> Never` is the program's word, C's
  `_Noreturn void` (`abort`, `_exit`): if the function does return, the
  program panics there, and the code of a bare target without the runtime
  stops on a trap instruction.
- A class or an enum of the program named `Never` takes the name.

### Propagation across concurrency

- A failed task or future re-raises its *declared* exception at the point
  where its result is collected:
  - `task.join()` re-raises the task's exception at the join site;
  - `block_on(fut)` re-raises the future's exception at the call site;
  - `await` on a failed future/task raises at the await point;
  - `par_map` re-raises the first worker error at the call site.

  Catch any of these with `try`/`except` — the original error type and
  value are preserved. The joining function declares the error in its
  `throws` set.
- A *panic* in a task is a bug: it propagates uncatchably at `join`; a
  detached panicked task is reported through the hook (loud, never silent).
- Every task handle is ended explicitly: by `join()` (or `await`), or by
  `detach()`, which lets the task run on. A detached task that fails
  with a declared error is reported through a hook (default: printed to
  stderr) — an error is never silently swallowed. A handle let go
  without either is an error: at compile time where the checker sees
  it, at run time where it does not (std.task in stdlib.md). A raise or
  a panic unwinding past a handle detaches it.

## Concurrency

pat has two concurrency models, deliberately:

**Tasks (goroutine-like)** — parallel, CPU-bound, on an M:N thread pool:

- `spawn expr` — spawns a task on the pool; the called function's captured
  environment must be `Send`. Returns `Task[T]`; `task.join() -> T` blocks
  the current task until the result is ready (like a WaitGroup).
- `par_map(xs, f)` — parallel map across the pool; requires `T: Send` and
  `U: Send`.
- Tasks run truly in parallel — there is no GIL. Communicate by sending
  owned values (captured at spawn, returned by `join`), never by sharing
  mutable state.

**Futures (coroutine-like)** — cooperative, I/O-bound, zero-cost:

- `async def f(...) -> T` returns `Future[T]`; `await` suspends without
  blocking a thread. `block_on` runs a future on an event loop; `await`
  runs a future inline; `gather` runs several concurrently, and
  `spawn_local` starts one beside the caller; the leaf I/O
  operations (`sleep`, sockets) suspend. Futures are stackful coroutines:
  each future running concurrently under `gather` has its own stack
  (mapped lazily); an `await` in sequence costs nothing extra.
- A future holds its call's arguments until it is driven. An `own`
  parameter of an `async def` then belongs to the call, as a plain
  function's does: it is dropped once, when the call ends (a return, a
  raise or a panic). A future let go without being driven drops its
  arguments with it.
- Futures are for I/O concurrency (many connections on few threads), not
  for CPU parallelism.

**Composition:** an async function pushes blocking work onto the pool with
`spawn_blocking`; a task drives a future with `block_on`; `Task[T]`
implements `Future[T]`, so `await task` waits for a task's result without
blocking a thread.

**Safety:** `Send` / `Sync` are auto traits: a class is `Send`/`Sync`
iff all its fields are. `ptr[T]` is neither. Work moved to a task needs
`Send`; a value it shares with other threads needs `Sync` as well
(ownership.md §10). Data races are compile
errors — Go's parallelism with Rust's guarantees.
