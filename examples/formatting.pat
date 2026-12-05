"""Formatting: print, eprint, str(x), f-strings and string `+` on values

of every type with a formatter — scalars, strings, containers, tuples,
Option, Result, and classes and enums with a Display impl (formatted in
Pat at their static types in the compiled modes).
"""

class Point:
    """A point.

    x: the abscissa.
    y: the ordinate.
    """
    x: int
    y: int

    @trait(Display)
    def fmt(self) -> str:
        """The point as a pair.

        returns: `<x, y>`.
        """
        return f"<{self.x}, {self.y}>"

enum Mark:
    """A mark.

    Dot: a dot.
    Line: a line, by length.
    """
    Dot
    Line(int)

    @trait(Display)
    def fmt(self) -> str:
        """The mark as a word.

        returns: its name and length.
        """
        match self:
            case Dot:
                return "dot"
            case Line(n):
                return "line of " + str(n)

def half(n: int) -> Result[int, str]:
    """Half of an even number.

    n: the number.
    returns: Ok(half), or Err(why).
    """
    if n % 2 == 0:
        return Ok(n / 2)
    return Err("odd")

def main():
    """Print every kind of value."""
    print(0, 7, -42, 9223372036854775807, -9223372036854775807 - 1, 1000000000000000000)
    print(1.0, -2.5, 0.1, 1.0 / 3.0, 1e20, 2.5e-8, 1e300 * 1e300, -(1e300 * 1e300))
    print(true, false, 'a', 'é', '€', '😀', "text", "")
    print(int32(-7), uint8(200), int16(5))
    print([1, 2, 3], [0.5, 1.5], ["a", "b"], [[1], [2, 3]], [true])
    var empty: list[int] = []
    print(empty, {"k": 1, "j": 2}, {1: [1.5], 2: [2.5]}, {3, 1, 2})
    print((1, "two"), (1.5, 'c', true), [(1, 2), (3, 4)])
    var some: Option[int] = Some(3)
    var nothing: Option[int] = None
    print(some, nothing, Some("s"), Some([1, 2]), half(4), half(5))
    var p = Point(3, -4)
    print(p, [Point(1, 2), Point(0, 0)], Dot, Line(2), [Line(1), Dot])
    print(f"p={p} m={Line(5)} xs={[1, 2]} f={2.25} c={'z'} o={some}")
    var s = "a"
    for i in range(4):
        s += str(i)
    s = s + "-" + str(1.5) + str(true) + str([1])
    print(s, str(p), str(Some(Dot)))
    eprint("to stderr", 1, [2])
    print()
    print("done")
