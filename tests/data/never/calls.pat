"""`-> Never`: functions that do not return, and the code around their
calls."""

class Closing:
    """A value whose drop shows.

    name: what it prints
    """
    name: str

    def drop(own self):
        """Say so."""
        print("drop", self.name)

trait Halts:
    """What ends the program."""
    def halt(self) -> Never

class Machine:
    """A class with a method that does not return.

    code: its exit status
    """
    code: int

    @trait(Halts)
    def halt(self) -> Never:
        """End the program."""
        print("halt", self.code)
        exit(self.code)

class Pair:
    """Two numbers and a text.

    a: one
    b: the other
    c: a text
    """
    a: int
    b: float
    c: str

@copy
class Point:
    """Two numbers in registers.

    x: one
    y: the other
    """
    x: int
    y: int

enum Shape:
    """Two shapes.

    Dot: a point
    Box: its size
    """
    Dot
    Box(int)

def die(msg: str) -> Never:
    """Stop with a message.

    msg: the message
    """
    panic("died: " + msg)

def refuse(n: int) -> Never throws ValueError:
    """Raise, always.

    n: a number for the message
    throws ValueError: always
    """
    if n > 100:
        die("over 100")
    raise ValueError(f"refused {n}")

def forward[T: Display](x: T) -> Never throws ValueError:
    """Call another.

    x: what is refused
    throws ValueError: always
    """
    print("forward", x)
    refuse(1)

def after_if(n: int) -> int:
    """No return after the call.

    n: a number
    returns: its double
    """
    if n > 0:
        return n * 2
    die("negative")

def by_match(s: Shape) -> int:
    """A case that does not end.

    s: a shape
    returns: its size
    """
    match s:
        case Box(n):
            return n
        case Dot:
            die("a dot")

def branch(n: int) -> int:
    """A branch of a conditional.

    n: a number
    returns: n
    """
    x = n if n > 0 else die("branch")
    y = die("branch") if n < 0 else x
    return y

def arm(s: Shape) -> str:
    """An arm of a match expression.

    s: a shape
    returns: its text
    """
    return match s:
        case Box(n): f"box {n}"
        case Dot: die("arm")

def texts(n: int) -> Pair:
    """A class made in a branch.

    n: a number
    returns: a pair
    """
    return Pair(a = n, b = float(n), c = f"t{n}") if n > 0 else die("pair")

def point(n: int) -> Point:
    """A class held in registers.

    n: a number
    returns: a point
    """
    p = Point(x = n, y = n + 1) if n > 0 else die("point")
    return p

def narrow(n: int) -> uint8:
    """A number of a small type.

    n: a number
    returns: it
    """
    return uint8(n) if n < 256 else die("narrow")

def lanes(n: int) -> int:
    """A vector made in a branch.

    n: a number
    returns: the sum of its lanes
    """
    v: simd[int, 2] = simd([n, 2]) if n > 0 else die("lanes")
    return v.sum()

def nested(n: int) -> float:
    """Branches in branches.

    n: a number
    returns: one of three
    """
    return 1.5 if n == 1 else (2.5 if n == 2 else (die("two") if n == 3 else die("three")))

def taken(c: own Closing, n: int) -> str:
    """A move on a path that does not go on.

    c: a value
    n: a number
    returns: its name
    """
    if n > 0:
        d = move c
        die(d.name)
    return c.name.clone()

def caught() -> int:
    """The error of a function that raises.

    returns: 7
    """
    c = Closing(name = "caught")
    try:
        forward(3)
    except ValueError as e:
        print(e, c.name)
    finally:
        print("finally")
    return 7

def first(xs: list[str]) -> int:
    """A try expression whose other branch does not end.

    xs: numbers
    returns: the first
    """
    return try int(xs[0]) except die("first")

def stop[T: Halts](x: T, n: int) -> int:
    """A call through a bound.

    x: what halts
    n: a number
    returns: n
    """
    if n > 0:
        return n
    x.halt()

def last(n: int):
    """`return` of such a call in a function without a result.

    n: a number
    """
    c = Closing(name = "kept")
    if n == 0:
        return
    print(c.name)
    m = Machine(code = 3)
    print(stop(m, 9))
    return m.halt()

def main():
    """All."""
    print(after_if(4), by_match(Box(5)), branch(6), arm(Box(7)))
    p = texts(8)
    print(p.a, p.b, p.c, point(9).y, narrow(10), lanes(3), nested(1), nested(2))
    print(taken(Closing(name = "own"), 0))
    print(caught(), first(["12"]))
    f = lambda s: die(s)
    g = lambda n: n + 1 if n > 0 else die("lambda")
    print(g(1))
    if g(1) == 5:
        f("never")
    last(0)
    last(1)
    print("not here")
