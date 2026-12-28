# Traits

## Why traits

In Python, operator polymorphism goes through conventionally named methods — `__add__`, `__eq__` — whose effect is tied to the name by magic. Pat prefers explicit declarations (as seen in the introduction with `operator +`): an operator is a method of a **trait**, and a trait is a named contract. There is likewise no separate `impl` block, as in Rust: a trait is implemented only in the body of the type itself (with the `@trait` decorator), which makes consistency obvious by construction — a foreign trait cannot be implemented for a foreign type.

Static polymorphism, for its part, goes through generic bounds (previous chapter): `def add_all[T: Add + Clone](...)` accepts any type that implements `Add` and `Clone`, checked at compile time.

## Defining a trait, implementing it

A trait declares a method signature; the type implements it in its body with `@trait(Name)`:

```pat
"""A trait, an impl, a call."""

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

def main():
    """Run."""
    var s = Square(3.0)
    print(s.area())  # 9.0
```

In the trait's signature, `self` designates the implementing type (`Self`). A method without `@trait` in a class body is an ordinary (inherent) method; only trait methods carry the decorator.

## Static methods: `@staticmethod`, and the `Default` trait

A method without `self`, decorated `@staticmethod`, is a **static method**: a function of the type, called on the type — `P.diag(3)` — including inside the type's own methods; `P.diag` alone is its function value. A generic type's static method is generic over the type's parameters: `Bag.of(5)` is a `Bag[int]`, or explicitly `Box.make[int](5)`. Calling it on an instance is an error that names the right form: "`make` is a static method of `C`: call it on the type, `C.make(...)`".

A trait's signature without `self` is a **static function** of the trait. `Default` is the builtin one: `default() -> Self`, a type's zero or empty value. The builtins have it — `int` 0, `float` 0.0, `bool` false, `str` "", `char`, an empty list, dict or set, `Option` None, a tuple of `Default` elements. A class or enum implements it with `@trait(Default) @staticmethod def default() -> C` (`@clone` and `@copy` do not derive it). In generic code, `V.default()` works with the bound `V: Default` and resolves at compile time, like any other bound.

```pat
"""Static methods and the Default trait."""

@clone
class P:
    """A point.

    x: abscissa.
    y: ordinate.
    """
    x: int
    y: int

    @staticmethod
    def diag(n: int) -> P:
        """On the diagonal.

        n: the coordinate.
        returns: (n, n).
        """
        return P(n, n)

    @trait(Default)
    @staticmethod
    def default() -> P:
        """The origin.

        returns: (0, 0).
        """
        return P(0, 0)

class Box[T]:
    """A box.

    item: the content.
    """
    item: T

    @staticmethod
    def make(x: own T) -> Box[T]:
        """A box of one.

        x: the item.
        returns: the box.
        """
        return Box(x)

def zero[V: Default]() -> V:
    """V's default value.

    returns: V.default().
    """
    return V.default()

def main():
    """Run."""
    var p = P.diag(3)  # called on the type
    print(p.x, p.y)  # 3 3
    var b = Box.make[int](5)  # explicit type argument on a static method
    print(b.item)  # 5
    var i: int = zero()  # the builtins have Default
    var s: str = zero()
    var o: Option[int] = zero()
    print(i, f"[{s}]", o)  # 0 [] None
    var q: P = zero()  # the class's own impl
    print(q.x, q.y)  # 0 0
```

```sh
$ pat run --interp traits.pat
3 3
5
0 [] None
0 0
```

## Operators are traits

Each operator desugars into a trait method lookup; a missing implementation is a compile error naming the operator and the two types. The main ones:

| Operator | Trait | Declaration |
|---|---|---|
| `a + b`, `a - b` | `Add[Rhs]`, `Sub[Rhs]` | `operator +(self, rhs: Rhs) -> Self` |
| `a * b`, `a / b`, `a % b`, `a ** b` | `Mul`, `Div`, `Mod`, `Pow` | `operator *` |
| `-a`, `~a` | `Neg`, `BitNot` | `operator -(self)` |
| `a == b`, `a != b` | `Eq` | `operator ==(self, other) -> bool` (`!=` by default) |
| `a < b` and `>`, `<=`, `>=` | `Ord` | `operator <(self, other) -> bool` |
| `a[i]`, `a[i] = v` | `Index[I]`, `IndexMut[I]` | `operator [](self, i: I) -> T` |
| `x in c` | `Contains[T]` | `def contains(self, item: T) -> bool` |
| `f(args)` | `Call` | `operator ()(self, ...)` |

The right-hand member's type participates in choosing the implementation — multiple dispatch, reduced to operators (the Julia inheritance mentioned in the introduction): here `+` between two vectors, and `*` between a vector and a float are two different implementations of the same operator `*`/`+` depending on `Rhs`:

```pat
"""Operators are traits; the Rhs type dispatches."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise.

        other: the vector to add.
        returns: the component-wise sum.
        """
        return Vec2(self.x + other.x, self.y + other.y)

    @trait(Mul[float])
    operator *(self: Vec2, k: float) -> Vec2:
        """Scale a vector by a float.

        k: the scale factor.
        returns: the vector scaled by k.
        """
        return Vec2(self.x * k, self.y * k)

def main():
    """Run."""
    var a = Vec2(1.0, 2.0)
    var b = Vec2(3.0, 4.0)
    var c = a + b
    var d = a * 2.5
    print(c.x, c.y)  # 4.0 6.0
    print(d.x, d.y)  # 2.5 5.0
```

Without an implementation, the operator does not exist:

```pat
"""Missing operator impl."""

class P:
    """A point without operators.

    x: the abscissa.
    """
    x: int

def main():
    """Run."""
    var a = P(1)
    var b = P(2)
    print(a + b)  # ERROR
```

```sh
$ pat run --interp traits.pat
traits.pat:14:11: error: no operator `+` for P and P
```

## `Display`: a custom rendering

By default, `print` shows a class structurally: `Point(x = 1, y = 2)`. By implementing the `Display` trait — exactly `@trait(Display) def fmt(self) -> str` — you choose the representation; it serves `print`, f-strings and `str()`, including when the value is in a list or a field of another class:

```pat
"""Display: structural by default, custom with fmt."""

class Point:
    """A point of the plane.

    x: the abscissa.
    y: the ordinate.
    """
    x: int
    y: int

class Name:
    """A named point.

    label: its label.
    p: its point.
    """
    label: str
    p: Point

    @trait(Display)
    def fmt(self) -> str:
        """The label and the coordinates.

        returns: "label(x, y)".
        """
        return f"{self.label}({self.p.x}, {self.p.y})"

def main():
    """Run."""
    print(Point(1, 2))
    print(Name("origin", Point(0, 0)))
    print([Point(1, 2), Point(3, 4)])
```

```sh
$ pat run --interp traits.pat
Point(x = 1, y = 2)
origin(0, 0)
[Point(x = 1, y = 2), Point(x = 3, y = 4)]
```

## Bounds and traits: static polymorphism

Inside a generic function, the bound acts as a contract: in `add_all[T: Add + Clone]`, the expression `acc + x` resolves through the `Add` trait declaration, and `.clone()` through `Clone`. At the call site, the inferred type must satisfy the bound — otherwise the error names the type and the bound:

```pat
"""Bound checked at the call site."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise.

        other: the vector to add.
        returns: the component-wise sum.
        """
        return Vec2(self.x + other.x, self.y + other.y)

class Tag:
    """A tag without Add.

    name: its name.
    """
    name: str

def add_all[T: Add + Clone](xs: list[T]) -> T:
    """Sum a list of Add values.

    xs: the values to add; at least one.
    returns: their sum, left to right.
    """
    var acc = xs[0].clone()
    for x in xs[1:]:
        acc = acc + x
    return acc

def main():
    """Run."""
    print(add_all([Vec2(1.0, 2.0), Vec2(3.0, 4.0)]).x)  # 4.0
    print(add_all([Tag("a"), Tag("b")]))  # ERROR
```

```sh
$ pat run --interp traits.pat
traits.pat:44:11: error: type Tag does not satisfy the bound `T: Add`
```

The errors are part of the contract. When a trait's method declares `throws E`, a call through the bound can raise `E`: the generic function catches it or declares it, as for any call. Conversely, a type whose implementation raises an error its trait does not declare works on its own, but does not satisfy the bound: generic code would not see the error coming.

## Equality and membership: `Eq`, `Contains`

`==` is the operator of the `Eq` trait; `!=` derives from it by default (`not (a == b)`). And `x in c` desugars into `Contains`: for a list, each element is compared with `==` — hence with the element type's `Eq`:

```pat
"""Eq and in."""

@copy
@clone
class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Eq)
    operator ==(self: Vec2, other: Vec2) -> bool:
        """Vectors are equal when both components are.

        other: the vector to compare with.
        returns: true when both components are equal.
        """
        return self.x == other.x and self.y == other.y

def main():
    """Run."""
    var a = Vec2(1.0, 2.0)
    var b = Vec2(1.0, 2.0)
    print(a == b, a != b)  # true false
    print(a in [Vec2(9.0, 9.0), b])  # true
```

The most useful built-in traits: `Copy` and `Clone` (ownership chapter), `Drop` (`drop(own self)`), `Display`, `Default` (a static `default() -> Self`, the type's zero or empty value — above), `Len` (behind `len(x)`), `Error` (`def message(self) -> str`, required for `raise` — errors chapter), the iterator (`def next(var self) -> Option[T]`, structural, without `@trait`), and `Send`/`Sync` for concurrency. Trait objects (`ref Display`) are not in v1: polymorphism remains static, via generics and bounds.
