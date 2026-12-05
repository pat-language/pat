"""Traits: bounds, operator resolution, and method resolution.

`T: Add` makes `+` resolve inside a generic body; `T: Area` makes
`v.area()` resolve; bounds are checked at call sites. Trait impls are
declared in the class body with `@trait`.
"""

trait Area:
    """Types that have an area."""
    def area(self) -> float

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

    @trait(Area)
    def area(self) -> float:
        """A stand-in area: x + y.

        returns: the circle's area.
        """
        return self.x + self.y

def add_all[T: Add + Clone](xs: list[T]) -> T:
    """Sum a list of Add values (the operator resolves through the bound).

    xs: the values to add; at least one.
    returns: their sum, left to right.
    """
    var acc = xs[0].clone()
    for x in xs[1:]:
        acc = acc + x
    return acc

def describe[T: Area + Display](v: T) -> str:
    """Method through the Area bound; interpolation through Display.

    v: the value to describe; it has an area and can be printed.
    returns: the value and its area, as text.
    """
    return f"{v} has area {v.area()}"

def main():
    """Exercise the bounds."""
    var vs = [Vec2(1.0, 2.0), Vec2(3.0, 4.0)]
    var sum = add_all(vs)
    print(sum.x, sum.y)
    print(describe(Vec2(5.0, 6.0)))
