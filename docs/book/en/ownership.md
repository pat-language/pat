# Ownership and borrows

## Why no garbage collector

Two languages preside over Pat's birth, and they diverge precisely on memory management. In Python, each name is a reference to an object, and a garbage collector (GC) frees memory when no reference remains — practical, but with a runtime cost and unpredictable pauses. In Rust, there is no garbage collector: each value has exactly one owner, and it is the compiler that checks the rules, so at runtime there is no reference-counting cost.

Pat takes the crab's path: no garbage collector, a single owner per value, and a borrow checker that controls everything at compile time. Borrows themselves cost zero at runtime: they are plain pointers, no counting is kept.

The golden rule:

> Every value has exactly one owner. When the owner's block ends, the value is destroyed (its `drop(own self)` runs, if it defines one). Destruction also happens while an exception unwinds.

The destruction order in a block is the reverse of the declaration order, and `del x` destroys the value immediately (the binding becomes unusable).

## Borrowing without copying: the shared reference

In Python, `b = a` gives two names for the same object. In Pat, for a value that is not copyable, `b = a` is not the same thing: it creates a **shared borrow** — a read-only alias — and `a` remains the owner.

```pat
"""Borrow: a shared borrow is not a copy."""

def total(prices: list[int]) -> int:
    """Sum a list of prices.

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0
    for p in prices:
        sum += p
    return sum

def main():
    """Run."""
    var cart = [20, 6, 42]

    view = cart  # shared borrow: not a copy
    print(total(view))  # 68
    print(total(cart))  # 68 — cart is still usable
```

Passing a value to a function without `var` or `own` creates the same shared borrow: in `total(prices: list[int])`, the parameter is a read-only borrow of the caller's list, which remains the owner. You can create as many shared borrows as you want — but none of them allows writing:

```pat
"""Borrow: a shared borrow is read-only."""

def main():
    """Run."""
    var l = [1, 2]
    v = l
    v.append(3)  # ERROR
```

```sh
$ pat run --interp ownership.pat
ownership.pat:7:5: error: cannot call mutating method `append` on a shared borrow of `v` (bound at line 6)
  help: clone it (`v.clone()`) or bind an owned value with `var`
```

NB: for simple types (`int`, `float`, `bool`, `char` — the `Copy` types), `b = a` does copy the value: there is no pointer at all, the copy is a handful of words in a register. Converting a float to an integer with `int(x)` panics if the value is out of the `int` range or is NaN ("panic: RuntimeError: integer overflow"); the `saturating_int` family of `std.math` gives Rust's `as` (saturated value, NaN becomes 0) and `round_half_away` its `f64::round` (2.5 becomes 3.0, -2.5 becomes -3.0).

## `var`: the mutable binding and the mutable borrow

A binding declared with `var` is **mutable**: it can be reassigned and, if it owns its value, modified in place (`x.append(...)`, `x.field = ...`). An ordinary binding (`x = ...`) is immutable.

A parameter declared without `var` cannot be reassigned: `n = n + 1` fails ("cannot assign to immutable binding `n` (a parameter)") — you copy into a local of another name (`var n2 = n`), or you declare the parameter `n: var int` to change the caller's value. A function binds each name only once: a `var`, a loop variable, a pattern name (`case`, `except ... as`), a lambda or comprehension parameter cannot reuse the name of a parameter or a local of the same block or of an enclosing block ("`n` is already bound in this function (the parameter `n`)"); two sibling blocks — the two branches of an `if`, two successive loops — each bind their own name. A local may bear the name of a built-in, of a std function or of an imported name: inside the function, the local wins, without a warning. The name of a definition of its own module is accepted with a warning.

To modify a borrowed value, you need a **mutable borrow**, written `var` in front of the parameter's type:

```pat
def extend(l1: var list[int], l2: list[int]):
    """Add all the elements of l2 to l1.

    l1: the list that will be extended (mutable borrow).
    l2: the list that provides the new elements (shared borrow).
    """
    for i in l2:
        l1.append(i)
```

The rule: at any given moment, there are either several shared borrows, or a single mutable borrow — never both. Two mutable borrows of the same name are a compile error:

```pat
"""Mutable borrows: one at a time."""

def mv(a: var list[int], b: var list[int]):
    """Use two lists.

    a: first.
    b: second.
    """
    a.append(len(b))

def main():
    """Run."""
    var l = [1]
    mv(l, l)  # ERROR: l is mutably borrowed twice
```

```sh
$ pat run --interp ownership.pat
ownership.pat:14:11: error: cannot use `l`: it is mutably borrowed
```

On the other hand `extend(l, [len(l)])` is accepted: `len(l)` reads `l` whole and returns an `int` (a `Copy` value), it is not a borrow that lasts. It is `extend(l, l)` that would be the usual error — the second argument borrows `l` while the first mutably borrows it ("cannot mutably borrow `l`: it is already borrowed by a call").

A **lambda** can take a `var` parameter too: `lambda var l: l.append(3)` takes `l` as a mutable borrow from the caller, exactly like a `def`'s `l: var list[int]` — the lambda's body may call `var self` methods on it. Plain and `var` parameters mix (`lambda var l, n: l.append(n)`).

**Function types carry their parameters' modes**, written as a def writes them: `fn(var list[int]) -> int`. A `def` or a lambda fits a function type only when every parameter's mode matches — `def bump(c: var Ctr) -> int` fits `fn(var Ctr) -> int`, not `fn(Ctr) -> int` (the error shows the function's type to write) — so a lambda with a `var` parameter fits `fn(var T)`, not `fn(T)`:

```pat
"""Lambdas with var parameters: a mutable borrow from the caller."""

def apply1(f: fn(var list[int]), l: var list[int]):
    """Apply a one-argument function to l.

    f: the function; its type carries the mode: fn(var list[int]).
    l: the list, mutably borrowed.
    """
    f(l)

def apply2(f: fn(var list[int], int), l: var list[int], n: int):
    """Apply a two-argument function to l and n.

    f: the function.
    l: the list, mutably borrowed.
    n: the value.
    """
    f(l, n)

def main():
    """Run."""
    var g = [1, 2]
    apply1(lambda var l: l.append(3), g)
    print(g)  # [1, 2, 3]
    apply2(lambda var l, n: l.append(n), g, 9)
    print(g)  # [1, 2, 3, 9]
    var h: fn(var list[int]) = lambda var l: l.append(0)
    apply1(h, g)
    print(g)  # [1, 2, 3, 9, 0]
```

```sh
$ pat run --interp ownership.pat
[1, 2, 3]
[1, 2, 3, 9]
[1, 2, 3, 9, 0]
```

A builtin that takes a function (`map`, `filter`, a sort key, `fold`) calls it with **copies** of the elements, so its writes would be lost: it refuses a function with a `var` parameter, even through a variable — write the loop instead:

```pat
"""A builtin calls its function with copies: a var function is refused."""

def main():
    """Run."""
    var xs = [1, 2, 3]
    var f = lambda var x: x * 2
    print(xs.map(f))  # ERROR: even through a variable
```

```sh
$ pat run --interp ownership.pat
ownership.pat:7:18: error: `f` takes a `var` parameter, and this builtin calls it with copies (its writes would be lost): write the loop, calling `f(xs[i])` on each place
```

## `move`: transferring ownership

The `move` keyword transfers ownership: after `moved = move cart`, `moved` is the owner and `cart` is "moved" — any later use is a compile error. The `own` keyword, placed in front of a parameter's type, declares that the function **consumes** the argument. The callee holds it as a `var` local holds one: it may call its mutating methods, assign its fields, or give it a new value (the old one is dropped then), and it is dropped when the callee's body ends unless the callee hands it on (stores it, returns it, passes it to another `own` parameter):

```pat
"""Ownership: move transfers ownership."""

def total(prices: list[int]) -> int:
    """Sum a list of prices.

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0
    for p in prices:
        sum += p
    return sum

def fuse(l1: var list[int], l2: own list[int]):
    """Add all the elements of l2 to l1, consuming l2.

    l1: the list that will be extended.
    l2: the list that provides the new elements (consumed).
    """
    for i in l2:
        l1.append(i)

def main():
    """Run."""
    var cart = [20, 6, 42]
    var a = [1, 2]
    var b = [3, 4]
    fuse(a, b)  # b is consumed here (`own` parameter)
    print(a)  # [1, 2, 3, 4]
    # print(b)            # ERROR: use of moved value `b`
    moved = move cart  # direct transfer
    print(total(moved))  # 68
    # print(cart)         # ERROR: use of moved value `cart`
```

The compiler reports the first use after the move, with the suggested fix:

```sh
$ pat run --interp ownership.pat
ownership.pat:30:11: error: use of moved value `b`
  help: clone it if you need it again (`b.clone()`)
```

A method can consume its receiver the same way: `def into_items(own self) -> list[int]: return move self.items` — after `b.into_items()`, `b` is moved and can no longer be used.

## `clone`: the deep copy

`.clone()` returns a deep, independent copy: for a list, each element is copied; for a class, each field (classes have `Clone` via `@clone` or the generated one); a `Copy` element is itself. It is the third way to share a value, when you really need two owners:

```pat
var cart = [20, 6, 42]
view = cart  # shared borrow, free
var copy = cart.clone()  # own copy, independent
copy.append(10)  # cart unchanged
moved = move cart  # ownership transfer
```

Beware the storage rule: **storing a value in a container, a field or a result requires an owned value** (a fresh value, a `Copy`, `move x` or `x.clone()`). Storing a part of another value is an error, with the suggested fix:

```pat
"""Storing a part of a value."""

class Pair:
    """A pair.

    a: first.
    b: second.
    """
    a: list[int]
    b: list[int]

def main():
    """Run."""
    var p = Pair([1], [2])
    var q = Pair(p.a, p.b)  # ERROR
    print(q)
```

```sh
$ pat run --interp ownership.pat
ownership.pat:15:18: error: storing a part of `p` in `Pair(...)` would share it
  help: write `.clone()` for a copy
```

To empty a list without copying, move it element by element: `for x in move xs:` — the loop takes the list and the variable owns each element in turn — and `xs.extend(move ys)` moves the elements of one list onto the other:

```pat
"""Moving a list element by element."""

def main():
    """Run."""
    var baskets = [[1.5, 2.5], [3.0]]
    var all: list[float] = []
    for b in move baskets:
        all.extend(move b)
    print(all)  # [1.5, 2.5, 3.0]
```

## `-> ref T`: returning a borrow

A function that returns `-> ref T` returns a borrow, not an owned value. Lifetimes are elided (no need to name them): for a method, the result borrows from `self`; for a function, it borrows from each parameter (except `own`). Example:

```pat
"""Returning a borrow."""

def first(xs: list[str]) -> ref str:
    """The first element.

    xs: the list.
    returns: a shared borrow of its first element.
    """
    return xs[0]

def main():
    """Run."""
    var xs = ["a", "b"]
    var f = first(xs)
    xs.append("c")  # ERROR: xs is borrowed by f
    print(f)
```

```sh
$ pat run --interp ownership.pat
ownership.pat:15:5: error: cannot mutably borrow `xs`: it is already borrowed by `f`
```

But a borrow ends at its **last use**, not at the end of the block (non-lexical lifetimes): after the `print(f)`, `xs` is free again. With the `first` function above, this code is accepted:

```pat
var xs = ["a", "b"]
var f = first(xs)
print(f)  # a — last use of f
xs.append("c")  # OK
print(xs)  # [a, b, c]
```

Inside the body, the returned value must be one of the parameters (or a place inside one, like `xs[0]`): returning a local variable would be an error, it would not survive the call.

## `drop` and `with`: releasing for sure

A class can define a destructor `def drop(own self)`, run at the end of the owner's block — and while an exception unwinds. Only this signature is a destructor: a `drop` whose only parameter is its receiver taken as `self` or `var self` is a compile error at its `def` ("a destructor is `def drop(own self)`; give this method another name if it is not one"). This is the RAII of C++/Rust:

```pat
class Res:
    """A resource that says when it is dropped.

    name: what it is called.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")
```

The `with` keyword guarantees a resource's release even on exception (it boils down to a scope + `try/finally` + drop) — a panic runs no `finally`, but it does run the drops. With the `Res` class above:

```pat
"""With: the resource is released at the end of the block."""

from std.fs import open

def main() throws IoError:
    """Run.

    throws IoError: the file cannot be written.
    """
    var r = Res("r1")
    with var f = open("cart.txt", "w"):
        f.write("hello")
        var r2 = Res("r2")
    print("after with")
    del r
    print("after del")
```

```sh
$ pat run ownership.pat
drop r2
after with
drop r1
after del
```

Here `r2` is destroyed at the end of the `with` block, `f` (the file) is closed at the same moment (a text that could not be written raises its `IoError` there), and `del r` destroys `r1` immediately. If the `with` expression is a `Result[T, E]`, the `with` unwraps the `Ok` — an `Err` raises the error on the spot, as `open` does in Python.

## `Copy` and `Clone`: what copies itself

Scalar types (`int`, `float`, `bool`, `char`) are `Copy`: assignment and argument passing copy the value, there is no borrow. A class can become `Copy` itself with the `@copy` decorator (all its fields must be `Copy`):

```pat
"""A @copy class is copied on assignment."""

@copy
class Point:
    """A point of the plane.

    x: the abscissa.
    y: the ordinate.
    """
    x: float
    y: float

def main():
    """Run."""
    var p = Point(1.0, 2.0)
    q = p  # copy: p remains usable
    print(p.x, q.x)  # 1.0 1.0
```

Without `@copy`, a class is an owned value (a box): `q = p` is a shared borrow, `q = p.clone()` a deep copy (classes have `Clone`, derivable with `@clone`).

## Shared ownership: `Rc[T]` and `Arc[T]`

So far a value has a single owner. Sometimes a value must belong to several places at once — typically read-only data (a catalog, a configuration tree) that several functions share without copying. That is the role of `Rc[T]` (*reference counting*): `Rc(x)` wraps the value, `.clone()` creates another handle on **the same** value (the reference count goes up by one), and the value is destroyed when the last handle disappears. The handle dereferences to the value: `cart.len()`, `cart[0]`, iteration, display work directly:

```pat
"""Rc: one value, several owners, on a single thread."""

from std.sync import Rc

def describe(items: Rc[list[str]]) -> str:
    """Name the items.

    items: the shared list.
    returns: its items joined.
    """
    var s = ""
    for x in items:
        if s == "":
            s = x
        else:
            s = s + ", " + x
    return s

def main():
    """Two handles on the same value."""
    var cart = Rc(["apple", "bread"])
    var copy = cart.clone()  # another handle, not a copy of the list
    print(describe(copy))
    print(describe(cart))
    print(cart.len(), cart[0])  # the Rc derefs to the list
```

```sh
$ pat run --interp rc.pat
apple, bread
apple, bread
2 apple
```

`Rc` is **single-thread**: it cannot cross into a task (see the concurrency chapter). Its multi-thread twin is `Arc[T]`, with an atomic reference count — same usage, but the handle can be shared between threads:

```pat
"""Arc: shared ownership across threads (Rc's multi-thread sibling)."""

from std.sync import Arc

def total(xs: Arc[list[int]]) -> int:
    """Sum a shared list.

    xs: the list behind the Arc.
    returns: the sum.
    """
    var s = 0
    for x in xs:
        s += x
    return s

def main():
    """Two handles; both can cross to a task (concurrency chapter)."""
    var shared = Arc([1, 2, 3])
    var other = shared.clone()
    print(total(other))
    print(total(shared))
    print(shared)
```

```sh
$ pat run --interp arc.pat
6
6
[1, 2, 3]
```

Why both? `Rc`'s counter is a plain integer: no atomic operation — cloning a handle and dropping it cost a few nanoseconds. `Arc`'s is **atomic** (a locked processor instruction), because several threads modify it at the same time. Measured (10 million clone+drop, compiled program): on a single thread, `Rc` and `Arc` cost the same, about 5 ns per operation, the cache line staying local; with eight tasks sharing the same `Arc`, the operation rises to about 76 ns — each increment makes the cache line travel from one core to another. Hence the rule of choice: sharing stays on one thread → `Rc`; it crosses tasks → `Arc` (often with a `Mutex` inside). And in a concurrent program, a `Channel` often avoids sharing altogether: send the data to the next task instead of sharing it with it.

`Arc`/`Rc` cycles that reference each other are not collected (documented leak, as in Rust).

## Interior mutability: `Mutex[T]` and `RwLock[T]`

A shared borrow is read-only — but sometimes you want to modify a value through a shared borrow (a counter shared between several tasks, for example). That is **interior mutability**: the value is enclosed in a lock, and it is the lock that authorizes writing under its protection. `Mutex(x)` encloses the value; `.lock()` blocks until the guard is obtained, which dereferences to the value, mutably (`c.set(c.get() + 1)`, `g.append(...)`); the guard unlocks when released — end of block, `del`, or end of a `with` block. `RwLock` distinguishes reads (several `read()` guards at once) from writing (a single `write()` guard):

```pat
"""Mutex: mutate a shared value through a lock, even single-threaded."""

from std.sync import Mutex, RwLock

def main():
    """A counter behind a Mutex; a record behind an RwLock."""
    var counter = Mutex(0)
    for i in range(5):
        var c = counter.lock()  # the guard derefs to the value
        c.set(c.get() + 1)
    with var c2 = counter.lock():  # released at the end of the with
        print(c2.get())  # 5
    print(counter)  # Mutex(5)

    var rec = RwLock({"hits": 0})
    var r = rec.read()  # several readers at once
    print(r["hits"])
    del r  # a read guard unlocks on drop
    var w = rec.write()  # one writer
    w["hits"] = 3
    del w
    print(rec.read().get()["hits"])  # 3
```

```sh
$ pat run --interp mutex.pat
5
Mutex(5)
0
3
```

If a task panics while holding a `Mutex` (or a `RwLock` in write), the lock is **poisoned**: its value may be half-modified, so a later `lock()` / `read()` / `write()` panics with `PoisonError` instead of resuming.

## Raw pointers: `ptr[T]`

The last resort: manual memory. `ptr[T]` is a **non-owning** raw pointer to a contiguous block of `T` in memory. Its normal use is buffers passed to C code (FFI) or managed by hand when a list does not fit. Any operation on it — `alloc(n)`, `p[i]`, `p[i] = v`, `p.resize(n)`, `p.free()` — happens in an `unsafe` block, because nothing checks the bounds. Writing a field through the pointer works the same way: on a `ptr` parameter, `q[i].field = v` and `q[i].field += v` (any `op=`) write through the pointer, inside the `unsafe` block:

```pat
"""ptr[T]: a raw buffer in manual memory, read and written in unsafe."""

def squares(n: int) -> list[int]:
    """The first squares, built in raw memory and copied out.

    n: how many.
    returns: 0, 1, 4, ... (n values).
    """
    var out: list[int] = []
    unsafe:
        var p: ptr[int] = alloc(n)  # room for n ints, zeroed
        for i in range(n):
            p[i] = i * i
        for i in range(n):
            out.append(p[i])
        p.free()  # who allocates, deallocates
    return out

def main():
    """Run."""
    print(squares(6))
```

```sh
$ pat run --interp ptr.pat
[0, 1, 4, 9, 16, 25]
```

Rule: who allocates, deallocates — `alloc` comes from the C allocator, `free()` gives it back, and allocators are never mixed. `own ptr[T]` is the owning version: the block is freed on drop, which makes a buffer safe to pass from one function to another without an explicit `free()`:

```pat
"""own ptr[T]: an owning raw pointer, freed on drop."""

def make_buffer(n: int) -> own ptr[int]:
    """A zeroed buffer of n ints, owned by the caller.

    n: its length.
    returns: the owning pointer.
    """
    unsafe:
        return alloc(n)

def main():
    """The buffer is freed when p's block ends."""
    var p = make_buffer(4)
    unsafe:
        p[0] = 42
        print(p[0])
    print("end of main: p is freed here")
```

```sh
$ pat run --interp own_ptr.pat
42
end of main: p is freed here
```

`extern "C"` blocks are declared and called in an `unsafe` block too: the unsafe core, the safe shell — you write a safe function that encapsulates the call.
