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

The most useful built-in traits: `Copy` and `Clone` (ownership chapter), `Drop` (`drop(own self)`), `Display`, `Len` (behind `len(x)`), `Error` (`def message(self) -> str`, required for `raise` — errors chapter), the iterator (`def next(var self) -> Option[T]`, structural, without `@trait`), and `Send`/`Sync` for concurrency. Trait objects (`ref Display`) are not in v1: polymorphism remains static, via generics and bounds.
