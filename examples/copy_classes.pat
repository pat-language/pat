"""Small `@copy` classes by value: a class whose fields are a few
scalars is, in the compiled modes, an aggregate of its fields, as an
enum or a tuple is — a copy is word moves, a `var self` method writes
the caller's fields in place, and a container, a field of another class
or an enum payload holds it boxed."""

@copy
class Rng:
    """A linear congruential generator's state.

    last: the last value of the recurrence.
    draws: how many values it gave.
    """
    last: uint32
    draws: int

    def step(var self) -> uint32:
        """The recurrence's next value.

        returns: the new value.
        """
        self.last = self.last.wrapping_mul(uint32(1664525)).wrapping_add(uint32(1013904223))
        self.draws += 1
        return self.last

    def below(var self, n: int) -> int:
        """A number in [0, n).

        n: the bound.
        returns: the number.
        """
        return int(self.step() >> uint32(8)) % n

    def peek(self) -> uint32:
        """The last value, the state unchanged.

        returns: the value.
        """
        return self.last

@copy
class Point:
    """A point of the plane.

    x: the abscissa.
    y: the ordinate.
    """
    x: float
    y: float

    def moved(self, dx: float, dy: float) -> Point:
        """This point moved.

        dx: the move along x.
        dy: the move along y.
        returns: the moved point.
        """
        return Point(self.x + dx, self.y + dy)

    def scale(var self, k: float):
        """Scale this point in place.

        k: the factor.
        """
        self.x = self.x * k
        self.y = self.y * k

@copy
class Tagged:
    """A point with a name: a box field, so a box.

    name: the name.
    at: the point.
    """
    name: str
    at: Point

@copy
class Wide:
    """Five fields, over the bound: a box.

    a: the first.
    b: the second.
    c: the third.
    d: the fourth.
    e: the fifth.
    """
    a: int
    b: int
    c: int
    d: int
    e: int

    def bump(var self):
        """Add one to the first field."""
        self.a += 1

class Walker:
    """A walker: a boxed class holding a generator and a position.

    rng: its generator.
    at: where it stands.
    """
    rng: Rng
    at: Point

    def walk(var self, n: int):
        """Take steps at random.

        n: how many steps.
        """
        for i in range(n):
            var d = float(self.rng.below(3) - 1)
            self.at = self.at.moved(d, 1.0)

enum Mark:
    """A mark on the plane.

    Spot: a point.
    Nowhere: none.
    """
    Spot(Point)
    Nowhere

def norm1(p: Point) -> float:
    """The point's L1 norm.

    p: the point.
    returns: |x| + |y|.
    """
    var n = 0.0
    for v in [p.x, p.y]:
        n += v if v >= 0.0 else -v
    return n

def mid(a: Point, b: Point) -> Point:
    """The middle of two points.

    a: one point.
    b: the other.
    returns: the middle.
    """
    return Point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)

def advance(r: var Rng, n: int) -> int:
    """Draw from a generator, the caller's state advanced.

    r: the generator.
    n: how many draws.
    returns: their sum.
    """
    var s = 0
    for i in range(n):
        s += r.below(100)
    return s

def push(p: var Point):
    """Move a point up by one.

    p: the point.
    """
    p.y += 1.0

def push_twice(p: var Point, f: fn(var Point)):
    """A mover applied twice, to the caller's point.

    p: the point.
    f: the mover.
    """
    f(p)
    f(p)

def apply[T](x: var T, f: fn(var T)):
    """A function applied to a value (generic).

    x: the value.
    f: the function.
    """
    f(x)

def first[T: Copy](xs: list[T]) -> T:
    """The first element (generic).

    xs: the elements.
    returns: a copy of the first.
    """
    return xs[0].clone()

def twice[T](x: T, f: fn(T) -> T) -> T:
    """A function applied twice (generic).

    x: the value.
    f: the function.
    returns: f(f(x)).
    """
    return f(f(x))

def draws_of(r: Rng, n: int) -> int:
    """A task's work: draws from its own copy of a generator.

    r: the generator, copied in.
    n: how many draws.
    returns: their sum.
    """
    var g = r
    return advance(g, n)

def main():
    """Copies, in-place methods, boxes at the edges."""
    # a local, copied: the copy mutated, the original unchanged
    var a = Point(1.0, 2.0)
    var b = a
    b.x = 10.0
    print(a, b, a == b)
    var c = a
    print(a == c, a != b)

    # passed and returned by value; `var self` in place
    print(norm1(a), mid(a, b))
    a.scale(3.0)
    print(a, a.moved(1.0, -1.0), a)

    # a generator: in-place steps, a copy that diverges
    var r = Rng(uint32(7), 0)
    var saved = r
    print(r.step(), r.step(), r.peek(), r.draws)
    print(saved.peek(), saved.draws)
    print(advance(r, 10), r.draws, advance(saved, 10), saved.draws)
    var again = Rng(uint32(7), 0)
    again.step()
    again.step()
    print(advance(again, 10), again == r, again == saved)

    # in a list, a dict, another class's field, an enum payload
    var ps = [a, b, Point(0.5, 0.25)]
    ps.append(c)
    ps[2].scale(2.0)
    ps[0].x = -1.0
    print(ps, a)
    var byname: dict[str, Point] = {"a": a, "b": b}
    var got = byname["b"]
    got.y = 99.0
    print(byname["b"], got)
    var w = Walker(Rng(uint32(42), 0), Point(0.0, 0.0))
    w.walk(5)
    w.rng.step()
    w.at.scale(2.0)
    print(w.at, w.rng.draws, w.rng.peek())
    var marks = [Spot(a), Nowhere, Spot(Point(5.0, 5.0))]
    for m in marks:
        match m:
            case Spot(p):
                print("spot", p.x + p.y)
            case Nowhere:
                print("nowhere")
    print(f"a = {a}, b.x = {b.x}")

    # a lambda capturing one; a spawned task taking one
    var shift = lambda p: Point(p.x + a.x, p.y)
    print(shift(b), twice(b, shift))
    var t = spawn draws_of(r, 1000)
    print(t.join(), r.draws)

    # a `var` parameter through a function value: a local, an element,
    # a field, the caller's own parameter, generic code
    var mover = push
    var movers = [push, push]
    var q = Point(0.0, 0.0)
    mover(q)
    movers[1](q)
    movers[0](ps[1])
    mover(w.at)
    push_twice(q, mover)
    apply(q, mover)
    apply(ps[3], push)
    print(q, ps[1], ps[3], w.at)

    # generic code at the class
    print(first(ps), first([r]).draws)

    # a box field, a class above the bound: boxes, the same semantics
    var tg = Tagged("origin", Point(0.0, 0.0))
    var tg2 = tg
    tg2.at.x = 4.0
    print(tg.at, tg2.at, tg2.name)
    var wd = Wide(1, 2, 3, 4, 5)
    var wd2 = wd
    wd2.bump()
    wd2.e = 50
    print(wd.a, wd.e, wd2.a, wd2.e, wd == wd2)
