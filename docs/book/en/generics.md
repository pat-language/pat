# Generics

## Why generics

In Python, a function written for "any type" works by duck typing: it is compiled once, and types are checked at runtime — a type error only appears if the program traverses it. At the opposite end, C++ generates template code at each instantiation, but through textual copying that bloats compile times. Rust monomorphizes: each combination of type arguments produces a specialized copy of the function, compiled with the concrete type — the code is as fast as hand-written code, and types are checked at compile time.

Pat takes the crab's path: like Rust, each generic function, class or enum is compiled once per combination of type arguments, with the type parameter in place of the concrete type (no boxing for an `int` or a `float` in the compiled modes). There is therefore no runtime cost — no method dictionary to consult — and everything is checked before execution.

## Type parameters: `def identity[T](x: own T) -> T`

A type parameter is declared between brackets after the function name, and is used like a type in the signature and the body:

```pat
"""Generics: type parameters and inference."""

class Pair[A, B]:
    """A pair of values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

def identity[T](x: own T) -> T:
    """Return the value unchanged.

    x: any value, taken by ownership.
    returns: the same value, given back.
    """
    return x

def apply_twice[T](x: own T, f: fn(T) -> T) -> T:
    """A function applied twice.

    x: the start.
    f: the function.
    returns: f(f(x)).
    """
    return f(f(x))

def main():
    """Run."""
    var p = Pair(1, "one")
    print(p.first, p.second)  # 1 one
    print(identity(42))  # 42
    print(identity("hello"))  # hello
    print(apply_twice(5, lambda n: n * 3))  # 45
    print(apply_twice("ab", lambda t: t + "!"))  # ab!!
```

Type arguments are **inferred** at the call: `identity(42)` instantiates `T = int`, `identity("hello")` instantiates `T = str`, and the constructor `Pair(1, "one")` infers `A = int, B = str`. They can also be written explicitly: `identity[int](42)` — and the same brackets work on a constructor, `Pair[int, str](1, "one")` builds a `Pair[int, str]` (the call's arguments are checked against the given types), and on a generic method (`Box.make[int](5)`); a missing argument that has a default takes it (below). Written alone, not called, `Pair[int, str]` is a type value, like `Pair` itself. A tuple as a type argument goes in an annotation, not in the brackets: inside them, `Wrap[(int, str)]` reads as the two arguments `int, str`. Two forms do not exist yet: explicit brackets on an enum variant (`Option[int].Some(1)` is an error), and a tuple type inside explicit brackets. Note that `apply_twice` accepts a function as a parameter, with the function type `fn(T) -> T` — here lambdas; a lambda may declare `var` parameters (`lambda var l: l.append(3)` borrows `l` mutably from the caller, like a `def`'s `var` parameter — its function type then carries the mode, `fn(var list[int])`, not `fn(list[int])`: ownership chapter).

```pat
"""Explicit type arguments: constructor, function, annotation."""

class Pair[A, B]:
    """A pair of values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

class Wrap[T]:
    """A wrapper.

    item: the content.
    """
    item: T

def empty[T]() -> list[T]:
    """An empty list of T.

    returns: [].
    """
    return []

def main():
    """Run."""
    var p = Pair[int, str](1, "one")
    print(p.first, p.second)  # 1 one
    print(empty[str]())  # []
    var w: Wrap[(int, str)] = Wrap((1, "one"))
    print(w.item)  # (1, one)
```

```sh
$ pat run --interp generics.pat
1 one
[]
(1, one)
```

A type parameter can appear in a parameter's type (`x: own T`), in the return type (`-> T`), or in both — this is what allows `identity` to return exactly what it received, whatever the type.

## Generic classes and enums

Classes and enums also accept type parameters. Here a pair whose two values must be cloneable, with a method that swaps the two sides — and whose return type uses the parameters in the other order, `Pair[B, A]`:

```pat
"""A generic class with a bound, and swap."""

class Pair[A: Clone, B: Clone]:
    """Two values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

    def swap(self) -> Pair[B, A]:
        """The pair the other way round.

        returns: (second, first).
        """
        return Pair(self.second.clone(), self.first.clone())

def main():
    """Run."""
    var p = Pair(1, "one")
    var q = p.swap()
    print(q.first, q.second)  # one 1
```

The bound `A: Clone` requires the instantiated type to have `.clone()` — it is what authorizes the `.clone()` calls in `swap`'s body. An enum can be generic in the same way: `enum Tree[T]: Leaf | Node(T)`.

A type parameter may also take a **default**, written after its bounds: `class Box[V: Clone + Eq = CellVal]`. The parameters with a default come after those without one, and a default may name the parameters before it (`class Pair[A, B = A]`). In an annotation, `Box` alone means `Box[CellVal]`, and `Pair[int]` means `Pair[int, int]`. A construction that fixes nothing about `V` takes the default: `var b = Box([])` is a `Box[CellVal]` — where inference fixes `V`, inference wins: `Box([1, 2])` is a `Box[int]`. Every type argument is fixed at its use — by the arguments, an annotation, a later use, or brackets; when nothing fixes a parameter, it takes its default, and a parameter **without** a default is a compile error at the call, naming the parameter and giving both fixes:

```pat
"""A type argument nothing fixes is an error without a default."""

class G[V]:
    """A generic holder.

    d: the content.
    """
    d: dict[str, V]

def main():
    """Run."""
    var g = G({})  # ERROR
    print(g)
```

```sh
$ pat run --interp generics.pat
generics.pat:12:13: error: nothing fixes the type parameter `V` of `G` here: give the type it stands for, in an annotation (`var x: G[int] = G(...)`) or at the construction (`G[int](...)`)
```

```pat
"""Default type parameters: Box[V: Clone + Eq = CellVal]."""

@clone
class CellVal:
    """A cell value.

    n: the number.
    """
    n: int

    @trait(Eq)
    operator ==(self, other: CellVal) -> bool:
        """Equal when the numbers are.

        other: the other value.
        returns: n == other.n.
        """
        return self.n == other.n

@clone
class Box[V: Clone + Eq = CellVal]:
    """A box; V defaults to CellVal.

    items: the content.
    """
    items: list[V]

class Pair[A, B = A]:
    """A pair whose second type defaults to the first.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

def main():
    """Run."""
    var b = Box([])  # Box[CellVal]: nothing fixes V, the default applies
    var c = Box([1, 2])  # Box[int]: inference wins
    var d: Box[str] = Box([])  # annotation
    print(type(b), type(c), type(d))  # Box[CellVal] Box[int] Box[str]
    var p: Pair[int] = Pair(1, 2)
    print(type(p))  # Pair[int, int]
```

```sh
$ pat run --interp generics.pat
Box[CellVal] Box[int] Box[str]
Pair[int, int]
```

## Bounds: `T: Display`, `T: Add`

Without a bound, a type parameter allows only what is true of all types. To call a method or an operator on `T`, it must be declared with a **bound**, a trait: `def show[T: Display](x: T)`. Operators have their traits (`Add` for `+`, `Mul` for `*`, etc.); several bounds are separated by `+` (`T: Mul + Copy`).

```pat
"""Bounds: a trait bound on a type parameter."""

trait Area:
    """Types that have an area."""
    def area(self) -> float

class Square:
    """A square.

    side: its side.
    """
    side: float

    @trait(Area)
    def area(self) -> float:
        """The square's area.

        returns: side times side.
        """
        return self.side * self.side

def show_area[T: Area](x: T) -> float:
    """Print and return the area of any Area value.

    x: the value.
    returns: its area.
    """
    print(x.area())
    return x.area()

def main():
    """Run."""
    print(show_area(Square(3.0)))  # 9.0 then 9.0
```

The `@trait(Area)` decorator declares the trait implementation for `Square` — in Pat there is no separate `impl` block: a trait is implemented only where the type is defined. At the call, the inferred type must satisfy the bound, otherwise it is a compile error naming the type and the bound:

```pat
"""Bounds: calling with a type that has no impl."""

trait Area:
    """Types that have an area."""
    def area(self) -> float

def show_area[T: Area](x: T) -> float:
    """Return the area.

    x: the value.
    returns: its area.
    """
    return x.area()

def main():
    """Run."""
    print(show_area(3))  # ERROR: int has no Area impl
```

```sh
$ pat run --interp generics.pat
generics.pat:17:11: error: type int does not satisfy the bound `T: Area`
```

Inside the body, the bound acts as a contract: in `def add[T: Add](a: T, b: T) -> T`, the expression `a + b` resolves through the `Add` trait declaration. Among the builtin traits, `Default` — one static function, `default() -> Self` — gives a type's zero or empty value: with the bound `V: Default`, `V.default()` resolves at compile time, like any other bound (traits chapter). If the call mixes two types, the error is the classic type mismatch:

```pat
"""Type mismatch in a generic call."""

def add[T: Add](a: T, b: T) -> T:
    """Add two values of the same type.

    a: the first.
    b: the second.
    returns: a + b.
    """
    return a + b

def main():
    """Run."""
    print(add(1, 2))  # 3
    print(add(1, "a"))  # ERROR
```

```sh
$ pat run --interp generics.pat
generics.pat:15:18: error: type mismatch: expected int, found str
```

## `Iterable[T]`: iterating over anything

The special bound `Iterable[T]` accepts any value whose `for` loop produces `T`: `list[T]`, `set[T]`, a tuple of `T`, `dict[T, V]` (its keys), `str` (its `char`), and any iterator of `T` (next section). No list is built to pass such a parameter. Here is a sum that works on a list of integers, a tuple, a set of strings:

```pat
"""Iterable: any value you can loop over."""

def total[T: Add](xs: Iterable[T], start: own T) -> T:
    """The sum of xs, from start.

    xs: the values.
    start: the value to add them to.
    returns: the sum.
    """
    var t = move start
    for x in xs:
        t = t + x
    return t

def main():
    """Run."""
    print(total([1, 2, 3], 0))  # 6
    print(total((10, 20), 5))  # 35
    print(total({"a", "b"}, ""))  # "ab" or "ba" (a set is unordered)
```

NB: `start` is declared `own T` (owned) because with an empty list it is the one the function returns — and a borrowed value cannot be returned as an owned value (see the chapter on ownership).

## Iterators: `next(var self) -> Option[T]`

A class (or an enum) with a method `next(var self) -> Option[T]` is an **iterator** of `T`: `for x in it` calls `it.next()` at each turn and stops at the first `None`. Nothing is collected in advance, so an iterator can be infinite or larger than memory. Each pass advances the iterator — so a named variable must be a `var` binding — and the loop leaves it where it stopped:

```pat
"""Iterator: a class with next()."""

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

def main():
    """Run."""
    var c = Countdown(3)
    for x in c:
        print(x)  # 3, 2, 1
    print(list(c))  # [] — the countdown is over
```

An iterator is also an `Iterable[T]`: `list(it)`, `set(it)`, comprehensions and `x in it` consume it to the end.

## Value parameters: `K: int`

A type parameter bounded by a scalar type (`int`, a fixed-width integer, `bool`, `char`) is a **value parameter**: a value fixed at compile time, usable as a constant in the body. Each distinct value gets its own copy of the function, where the parameter is a literal — the compiler can then fold the `if K == 32:` and the computations on `K`.

```pat
"""Value parameters: a type parameter fixed at compile time."""

def count[K: int](seq: str) -> int:
    """Count the occurrences of the K-th letter of the alphabet in seq.

    seq: the text.
    returns: how many times that letter appears.
    """
    assert K > 0 and K <= 26  # checked at compile time
    var target = char(96 + K)
    var n = 0
    for c in seq:
        if c == target:
            n += 1
    return n

def main():
    """Run."""
    print(count[1]("banana"))  # 3 (the "a"s)
    print(count[14]("banana"))  # 2 (the "n"s)
    # print(count("banana"))    # ERROR: K must be given explicitly
```

Call values are written between brackets, like constants: `count[3](seq)`, `count[K + 1](seq)`. When all value parameters appear in a parameter's type, the call infers them from the arguments: `mul(a, b)` for matrices. A value that no parameter's type mentions must be given explicitly — `count(seq)` is an error:

```sh
$ pat run --interp generics.pat
generics.pat:21:11: error: `count` takes value parameters (K): call it `count[...](...)`
```

The constraints (`assert K <= 26`) are decided per instance, at compile time: `count[40]("banana")` is an error that names the values:

```sh
$ pat run --interp generics.pat
generics.pat:9:5: error: assert failed at compile time (with K = 40)
```

On the class side, value parameters are part of the type: `Matrix[2, 3]` and `Matrix[3, 2]` are two different types (like a list's element type, they are pinned by an annotation or the expected type — the brackets of a constructor take type arguments, not values, so `Matrix[2, 3](...)` is an error that points at the annotation), and an instance prints as `Matrix[2, 3](...)`.
