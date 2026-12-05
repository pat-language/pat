"""The order and the number of the evaluations in a comparison chain: a
call that prints shows when each operand is evaluated. The operands are
evaluated left to right, each once; the chain stops at its first false
comparison, and the operands to its right are not evaluated."""

class W:
    """A value with printing comparison operators.

    n: the number.
    """
    n: int

    @trait(Ord)
    operator <(self: W, other: W) -> bool:
        """Less than.

        other: the other value.
        returns: whether self is below other.
        """
        print("  lt", self.n, other.n)
        return self.n < other.n

    @trait(Ord)
    operator >(self: W, other: W) -> bool:
        """Greater than.

        other: the other value.
        returns: whether self is above other.
        """
        print("  gt", self.n, other.n)
        return self.n > other.n

    @trait(Ord)
    operator <=(self: W, other: W) -> bool:
        """Less or equal.

        other: the other value.
        returns: whether self is not above other.
        """
        print("  le", self.n, other.n)
        return self.n <= other.n

    @trait(Ord)
    operator >=(self: W, other: W) -> bool:
        """Greater or equal.

        other: the other value.
        returns: whether self is not below other.
        """
        print("  ge", self.n, other.n)
        return self.n >= other.n

def f(tag: str, v: int) -> int:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(" ", tag)
    return v

def g(tag: str, v: int32) -> int32:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(" ", tag)
    return v

def u(tag: str, v: uint8) -> uint8:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(" ", tag)
    return v

def x(tag: str, v: float) -> float:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(" ", tag)
    return v

def s(tag: str) -> str:
    """Print the tag and give it.

    tag: what to print.
    returns: tag.
    """
    print(" ", tag)
    return tag

def b(tag: str, v: bool) -> bool:
    """Print the tag and give the value.

    tag: what to print.
    v: the value.
    returns: v.
    """
    print(" ", tag)
    return v

def xs(tag: str, n: int) -> list[int]:
    """Print the tag and give a list.

    tag: what to print.
    n: its length.
    returns: 0 to n - 1.
    """
    print(" ", tag)
    return [i for i in range(n)]

def w(tag: str, n: int) -> W:
    """Print the tag and give a W.

    tag: what to print.
    n: the number.
    returns: the W.
    """
    print(" ", tag)
    return W(n)

def five(at: int) -> bool:
    """A chain of five operands false at comparison `at` (0 to 3), or
    true (4).

    at: where it stops.
    returns: the chain's value.
    """
    return (
        f("a", 0)
        < f("b", 0 if at == 0 else 1)
        < f("c", 1 if at == 1 else 2)
        < f("d", 2 if at == 2 else 3)
        < f("e", 3 if at == 3 else 4)
    )

def main():
    """Chains whose operands print."""
    print("int, true")
    print(f("a", 1) < f("b", 2) < f("c", 3))
    print("int, false at the first")
    print(f("a", 3) < f("b", 2) < f("c", 4))
    print("int, false at the second")
    print(f("a", 1) < f("b", 2) < f("c", 2) < f("d", 9))
    print("five operands, false at each comparison, then true")
    for at in range(5):
        print(five(at))
    print("int32")
    print(g("a", 1) < g("b", 2) <= g("c", 2) < g("d", 9))
    print("int32, false at the first")
    print(g("a", 5) < g("b", 2) < g("c", 4))
    print("uint8 against int literals")
    print(0 < u("m", uint8(5)) < 10, 0 < u("m", uint8(200)) < 10 < u("r", uint8(1)))
    print("mixed operators")
    print(f("a", 1) <= f("b", 1) < f("c", 2) == f("d", 2) != f("e", 3))
    print(f("a", 1) == f("b", 2) != f("c", 3))
    print(f("a", 1) != f("b", 1) == f("c", 3))
    print(f("a", 1) in xs("b", 3) not in [xs("c", 2)])
    print(f("a", 5) in xs("b", 3) not in [xs("c", 2)])
    print(f("a", 1) in xs("b", 3) in [xs("c", 3)] == [xs("d", 3)])
    print(f("a", 1) in xs("b", 3) in [xs("c", 2)] == [xs("d", 3)])
    print("a middle operand once")
    print(0 < f("m", 5) < 10)
    print("float")
    var y = 1.5
    print(y < f("m", 5) < 10.0, 0.0 < y < 1.0)
    print("a NaN in the middle")
    var nan = float("nan")
    print(0.0 < x("m", nan) < x("r", 1.0), x("l", 0.0) != x("m", nan) != x("r", 1.0))
    print("str and bool")
    print(s("a") < s("b") < s("c"), s("b") < s("a") < s("c"))
    print(
        b("a", true) == b("b", false) == b("c", false),
        b("a", true) != b("b", false) != b("c", true),
    )
    print("W")
    print(w("a", 1) < w("b", 2) < w("c", 3))
    print("W, false at the first")
    print(w("a", 3) < w("b", 2) < w("c", 4))
    print("W, false at the second")
    print(w("a", 1) <= w("b", 2) > w("c", 5) < w("d", 9))
    print("under and, or, not and a condition")
    var no = false
    print(no and 0 < f("p", 1) < 2)
    print(not no and 0 < f("q", 1) < 2)
    print(no or 0 < f("r", 1) < 2)
    print(not f("a", 2) < f("b", 1) < f("c", 0))
    print(f("a", 0) < f("b", 1) > f("c", 0) and f("d", 1) > f("e", 2) > f("f", 0))
    print(f("a", 1) < f("b", 0) < f("c", 9) or f("d", 0) < f("e", 1) < f("f", 2))
    print(1 if 0 < f("s", 1) < 2 else f("t", 0))
    print("nested")
    print((f("a", 1) < f("b", 2) < f("c", 3)) == (f("d", 4) > f("e", 3) > f("f", 2)))
    print(f("a", 1) < f("b", 2) < (f("c", 3) if f("d", 1) < f("e", 2) < f("f", 3) else 0))
    print(f("a", 2) < f("b", 1) < (f("c", 3) if f("d", 1) < f("e", 2) < f("f", 3) else 0))
    print("in a loop")
    for i in range(3):
        if f("lo", 0) <= f("i", i) < f("hi", 2):
            print("  in", i)
        else:
            print("  out", i)
    print("a while condition")
    var k = 0
    while f("lo", 0) <= f("k", k) < f("hi", 2):
        k += 1
    print(k)
    print("a comprehension's filter")
    print([i for i in range(4) if f("lo", 1) <= f("i", i) < f("hi", 3)])
    print("an f-string and an argument")
    print(f"{f("a", 2) < f("b", 1) < f("c", 3)} {f("d", 1) < f("e", 2) < f("f", 3)}")
    print(max(f("a", 1), 1 if f("b", 3) < f("c", 2) < f("d", 5) else 0, f("e", 0)))
    print("a comprehension and a try-expression to the right of a false comparison")
    print(f("a", 1) < f("b", 0) < len([f("c", i) for i in range(2)]))
    print(f("a", 0) < f("b", 1) < len([f("c", i) for i in range(2)]))
    print(f("a", 1) < f("b", 0) < (try int(s("c")) except 5))
