"""`_` bound any number of times: each binding has its own type, runs its
value and drops it at the end of its block, the latest first."""

class D:
    """A value that says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say it."""
        print("drop", self.n)

    def count(self) -> int:
        """Discard in a method.

        returns: the number.
        """
        _ = self.n
        _ = "text"
        return self.n

def make(n: int) -> D:
    """A new value.

    n: its number.
    returns: it.
    """
    print("make", n)
    return D(n)

def pair(n: int) -> (D, D):
    """Two values.

    n: the first's number.
    returns: them.
    """
    return (D(n), D(n + 1))

def three() -> (int, str, float):
    """Of three types.

    returns: them.
    """
    return (1, "two", 3.0)

# the module's, two of them, with a definition between that has its own
_ = 5
_, top = three()[0], "top"

def block():
    """In one block, of several types, and in blocks within."""
    _ = make(1)
    _ = 2
    _ = "three"
    _ = make(4)
    if top == "top":
        _ = make(5)
        _ = [6]
        _ = make(7)
        print("inner")
    _ = make(8)
    print("block")

def tuples():
    """In a tuple's targets, twice in one of them too."""
    _, a = pair(10)
    b, _ = pair(12)
    c, _, _ = three()
    _, (_, d) = (1, ("x", 2.5))
    print("tuples", a.n, b.n, c, d)

def loops():
    """In a loop's body, beside the loop's own."""
    for _ in range(2):
        _ = make(20)
        _ = "x"
    var i = 0
    while i < 2:
        _ = make(30 + i)
        _ = i
        i += 1
    for i, _ in enumerate(["a", "b"]):
        _ = i
    print([1 for _ in range(3)])

def refused() -> int throws ValueError:
    """No value.

    returns: nothing.
    throws ValueError: always.
    """
    raise ValueError("no")

def errors(_: str) -> int:
    """After a parameter, in the parts of a `try`, in a lambda's reach.

    _: not read.
    returns: a number.
    """
    _ = make(40)
    try:
        _ = make(41)
        _ = refused()
    except ValueError as e:
        _ = e
        _ = make(42)
        return 43
    return 0

def reads():
    """A read is of the latest in reach; a `var` one is assigned."""
    _ = 1
    _ = "two"
    print(_)
    if true:
        _ = 3.5
        print(_)
    print(_)
    f = lambda x: _ + x
    print(f("!"))
    var _ = make(50)
    _ = make(51)
    print("reads", _.n)
    var _ = 52
    _ += 1
    print(_)

def moves():
    """A value moved in goes with the binding, a borrowed one stays."""
    a = make(60)
    b = make(61)
    _ = a
    _ = move b
    print("moves", a.n)

async def later(n: int) -> int:
    """Between two waits.

    n: a number.
    returns: it.
    """
    _ = make(n)
    _ = n
    return n

def numbers() -> Iterator[int]:
    """Between two yields.

    returns: 1 and 2.
    """
    _ = make(70)
    yield 1
    _ = make(71)
    yield 2

def main():
    """Each of them."""
    block()
    tuples()
    loops()
    print(errors("x"))
    reads()
    moves()
    for n in numbers():
        print(n)
    print(await later(80), make(90).count())
    print("end")
