"""Generators, on every system alike (tests/freestanding_target.rs)."""

class Held:
    """A value that says when it goes.

    name: its name.
    """
    name: str

    def drop(own self):
        """Say it."""
        print("drop", self.name)

def count(name: str, n: int) -> Iterator[int]:
    """Numbers, with a word at the end, whichever it is.

    name: the generator's name.
    n: how many.
    returns: them.
    """
    var held = Held(name)
    try:
        for i in range(n):
            yield i
    finally:
        print("end of", held.name)

def tree(depth: int, name: str) -> Iterator[str]:
    """The nodes of a tree, each branch a generator.

    depth: the levels.
    name: the root's.
    returns: the names, left to right.
    """
    if depth > 0:
        var left = tree(depth - 1, name + "l")
        for x in left:
            yield x
        yield name
        var right = tree(depth - 1, name + "r")
        for x in right:
            yield x

def waves(start: float) -> Iterator[float]:
    """Values that stay in registers over a `yield`.

    start: the first.
    returns: sums, without end.
    """
    var a = start
    var b = start * 0.5
    var c = start * 0.25
    var d = start * 0.125
    while true:
        yield a + b * c - d
        a += 1.0
        b += a * 0.5
        c -= b * 0.25
        d += c * 0.125

def deep(n: int) -> int:
    """A recursion.

    n: how deep.
    returns: n.
    """
    if n == 0:
        return 0
    return deep(n - 1) + 1

def dives(depths: list[int]) -> Iterator[int]:
    """Recursions on the generator's stack.

    depths: how deep each.
    returns: the depths.
    """
    for n in depths:
        yield deep(n)

def odd(xs: list[int]) -> Iterator[int] throws ValueError:
    """The odd numbers; a negative one is an error.

    xs: the numbers.
    returns: the odd ones.
    throws ValueError: a negative one.
    """
    var held = Held("odd")
    for x in xs:
        if x < 0:
            raise ValueError(f"negative: {x}")
        if x % 2 == 1:
            yield x

def stubborn() -> Iterator[str] throws ValueError:
    """Handles what is thrown at it.

    returns: words.
    throws ValueError: at its end.
    """
    try:
        yield "one"
    except ValueError as e:
        yield "caught " + e.message()
    finally:
        yield "finally"
    raise ValueError("over")

def bad_end() -> Iterator[int] throws ValueError:
    """Its close is an error.

    returns: 1.
    throws ValueError: when it is closed.
    """
    try:
        yield 1
    finally:
        raise ValueError("a bad end")

def pairs(n: int) -> Iterator[(int, str)]:
    """Pairs.

    n: how many.
    returns: numbers and their texts.
    """
    for i in range(n):
        yield (i, "x" * i)

def total(xs: Iterable[int]) -> int:
    """A sum.

    xs: the values.
    returns: their sum.
    """
    var t = 0
    for x in xs:
        t += x
    return t

def many(n: int) -> int:
    """Generators that all wait at once.

    n: how many.
    returns: what they gave.
    """
    var all = [waves(float(i)) for i in range(n)]
    var t = 0.0
    for turn in range(5):
        for var g in all:
            t += g.next().unwrap()
    return int(t * 1000.0)

def main() -> int throws ValueError:
    """Run.

    returns: 3.
    throws ValueError: none.
    """
    # to its end, closed early, let go, never started
    var a = count("a", 2)
    print(a)
    print(a.next(), a.next(), a.next(), a.next())
    var b = count("b", 5)
    print(b.next())
    b.close()
    print(b.next())
    b.close()
    for x in count("c", 5):
        if x == 1:
            break
    var d = count("d", 5)
    print(d.next())
    d = count("e", 5)
    print("d is e")
    d.close()
    print(d.next())
    # in one another
    print(list(tree(4, ".")))
    var part = tree(6, "")
    for x in part:
        if x == "llr":
            break
    print(
        total(count("f", 4)),
        sorted(list(count("g", 3)), reverse = true),
        2 in count("h", 9),
        set(count("i", 2)),
    )
    print({p[0]: p[1] for p in pairs(4)}, [w for i, w in pairs(3)])
    # what stays over a switch
    var w = waves(1.5)
    var v = waves(2.25)
    print([(w.next().unwrap(), v.next().unwrap()) for i in range(4)])
    # many at once, twice
    print(many(40), many(40), many(3))
    print(list(dives([10, 5000, 3])))
    # errors
    var o = odd([1, 2, 3, -4, 5])
    try:
        for x in o:
            print("odd", x)
    except ValueError as e:
        print("error:", e)
    print(o.next())
    try:
        print(list(odd([1, -1])))
    except ValueError as e:
        print("error:", e)
    var s = stubborn()
    print(s.next(), s.throw(ValueError("this")), s.next())
    try:
        print(s.next())
    except ValueError as e:
        print("error:", e)
    try:
        s.throw(ValueError("ended"))
    except ValueError as e:
        print("error:", e)
    var z = bad_end()
    print(z.next())
    try:
        z.close()
    except ValueError as e:
        print("error:", e)
    for x in bad_end():
        break
    var last = count("last", 3)
    print(last.next())
    return 3
