"""kitchen_sink.pat — exercises the pat grammar (compiles natively).

A tour of the syntax: classes with operators, traits, enums with
methods, generics, collections, comprehensions, f-strings, bitwise
operators, files, try/except, match, lambdas, ownership. (async/spawn
and extern "C" are Phase 6/7 — not in this slice.)
"""

from std.fs import open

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

    @trait(Eq)
    operator ==(self: Vec2, other: Vec2) -> bool:
        """Vectors are equal when both components are.

        other: the vector to compare with.
        returns: true when both components are equal.
        """
        return self.x == other.x and self.y == other.y

trait Area:
    """Types that have an area."""
    def area(self) -> float

enum Shape:
    """A shape.

    Circle: a circle, by radius.
    Rect: a rectangle, by width and height.
    Empty: the degenerate shape with no area.
    """
    Circle(float)
    Rect(Vec2, Vec2)
    Empty

    @trait(Area)
    def area(self) -> float:
        """Compute the area by matching on the shape.

        returns: the shape's area (0.0 for Empty).
        """
        match self:
            case Circle(r):
                return 3.14159 * r ** 2
            case Rect(a, b):
                return (b.x - a.x) * (b.y - a.y)
            case Empty:
                return 0.0

def identity[T](x: own T) -> T:
    """Return the value unchanged.

    x: any value, taken by ownership.
    returns: the same value, given back.
    """
    return x

def sum(xs: list[int]) -> int:
    """Sum a list of ints.

    xs: the numbers to add.
    returns: their sum.
    """
    var total = 0
    for x in xs:
        total += x
    return total

def cleanup():
    """Clean up (a no-op)."""
    pass

def risky() throws IoError:
    """Do something that might fail.

    throws IoError: always: the demo error.
    """
    raise IoError("boom")

def main() throws IoError:
    """A tour of the syntax.

    throws IoError: when the file demo fails (it is caught inside).
    """
    var a = Vec2(1.0, 2.0)
    var b = Vec2(3.0, 4.0)
    var c = a + b
    print(f"a = {a}, c.x = {c.x}")

    var xs = [1, 2, 3]
    var ys = [x * x for x in xs]
    var total = sum(xs)
    print(total, ys)

    var d = {"one": 1, "two": 2}
    for k in d.keys():
        print(k, d[k])

    var s = {1, 2, 3}
    if total in xs and total not in ys:
        print("ok")

    var n = 2 ** 10
    var m = 0xFF ^ 0b101 & 0o17
    var shifted = n << 2 >> 1
    print(n, m, shifted)

    with var f = open("data.txt", "w"):
        f.write("hello from kitchen_sink\n")
    with var g = open("data.txt", "r"):
        for line in g:
            print(line)

    try:
        risky()
    except IoError as e:
        print(e.message())
    except:
        print("unknown error")
    else:
        print("no error")
    finally:
        cleanup()

    var opt = Some(42)
    match opt:
        case Some(v):
            print(v)
        case None:
            print("none")

    var maybe = 1 if total > 0 else 0

    def inc(x: int) -> int:
        """Increment.

        x: the number to increment.
        returns: x + 1.
        """
        return x + 1
    print(inc(maybe))
    print(xs.map(lambda x: x + 1))

    var view = xs
    print(view)
    var copy = xs.clone()
    var moved = move xs
    del copy
    assert total >= 0, "total must be non-negative"
    print(moved)
    print(identity(42), identity("hello"))
    print(Empty.area())
