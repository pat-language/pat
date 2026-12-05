"""Operator overloading with the `operator` keyword.

Operators are trait impls declared in the class body with `@trait`.
"""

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

    @trait(Eq)
    operator ==(self: Vec2, other: Vec2) -> bool:
        """Vectors are equal when both components are.

        other: the vector to compare with.
        returns: true when both components are equal.
        """
        return self.x == other.x and self.y == other.y

    @trait(Ord)
    operator <(self: Vec2, other: Vec2) -> bool:
        """Less-than, lexicographic.

        other: the vector to compare with.
        returns: true when self comes first in lexicographic (x, then y) order.
        """
        return self.x < other.x or (self.x == other.x and self.y < other.y)

    @trait(Ord)
    operator >(self: Vec2, other: Vec2) -> bool:
        """Greater-than.

        other: the vector to compare with.
        returns: true when other comes first in lexicographic order.
        """
        return other < self

    @trait(Ord)
    operator <=(self: Vec2, other: Vec2) -> bool:
        """Less-or-equal.

        other: the vector to compare with.
        returns: true when self is not after other in lexicographic order.
        """
        return self < other or self == other

    @trait(Ord)
    operator >=(self: Vec2, other: Vec2) -> bool:
        """Greater-or-equal.

        other: the vector to compare with.
        returns: true when self is not before other in lexicographic order.
        """
        return self > other or self == other

class Body:
    """A body moving in the plane.

    pos: its position.
    hits: the collisions it has had.
    """
    pos: Vec2
    hits: int

def main():
    """Operators in action."""
    var a = Vec2(1.0, 2.0)
    var b = Vec2(3.0, 4.0)
    var c = a + b
    var d = a * 2.5
    print(c.x, c.y)
    print(d.x, d.y)
    print(a < b, a == b, a != b)
    # `Ord` sorts: lexicographic, stable
    var vs = [b, Vec2(1.0, 0.5), a, c]
    vs.sort()
    print([f"{v.x},{v.y}" for v in vs])

    # augmented assignment to a field of an element, and along an
    # attribute chain: the element is evaluated once
    vs[0].x += 10.0
    vs[len(vs) - 1].y *= 2.0
    var bodies = [Body(a, 0), Body(b, 0)]
    for i in range(len(bodies)):
        bodies[i].hits += i + 1
        bodies[i].pos.x -= 0.5
    var solo = Body(Vec2(0.0, 0.0), 0)
    solo.pos.y += 0.25
    bodies.append(solo)
    print(vs[0].x, vs[3].y, a.x)
    print([f"{w.pos.x},{w.pos.y},{w.hits}" for w in bodies])

    # `**` is exponentiation, `^` is bitwise xor
    var p = 2 ** 10
    var x = 0xFF ^ 0x0F
    print(p, x)

    # a list or a string repeated by an int, as Python: copies of the
    # elements (a `Clone` element cloned), none when the count is <= 0
    var marks = [-1] * 3
    var grid = [[0] * 3] * 2
    grid[0][1] = 7
    var pts = 2 * [a]
    pts[0].x = 9.0
    var row = [1, 2]
    row *= 2
    print(marks, grid, pts[1].x, row, [0.5] * 0, "ab" * 3)
