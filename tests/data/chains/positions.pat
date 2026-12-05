"""Comparison chains in other positions."""

@copy
@clone
class P:
    """A class held by value.

    x: the first coordinate.
    y: the second coordinate.
    """
    x: int
    y: int

    @trait(Eq)
    operator ==(self: P, other: P) -> bool:
        """Equal coordinates.

        other: the other point.
        returns: whether both coordinates are equal.
        """
        return self.x == other.x and self.y == other.y

    @trait(Ord)
    operator <(self: P, other: P) -> bool:
        """Lexicographic order.

        other: the other point.
        returns: whether self comes first.
        """
        return self.x < other.x or (self.x == other.x and self.y < other.y)

def between[T: Ord](a: T, x: T, b: T) -> bool:
    """A chain on a type parameter.

    a: the low end.
    x: the value.
    b: the high end.
    returns: whether a < x < b.
    """
    return a < x < b

def within[T: Ord + Eq](a: T, x: T, b: T) -> bool:
    """A chain with two operators on a type parameter.

    a: the low end.
    x: the value.
    b: the high end.
    returns: whether a <= x <= b and the ends differ.
    """
    return a <= x <= b != a

def build(i: int) -> str:
    """A string made on each call.

    i: a number.
    returns: its text.
    """
    return "k" + str(i)

def main():
    """Chains in other positions."""
    var xs = [3, 12, 7, -1]
    var cnt = 0
    for x in xs:
        cnt += 1 if 0 <= x < 10 else 10
    print(cnt)
    var k = 0
    while 0 <= k < 5 != 4:
        k += 1
    print(k)
    print([x for x in xs if 0 < x < 10 or x < 0 < 5])
    print(any([0 < x < 4 for x in xs]), all([-2 < x < 13 for x in xs]))
    var f = lambda a: 0 < a < 10 > 5
    print(f(7), f(3), f(12))
    print(
        between(1, 2, 3),
        between(1, 3, 3),
        between("a", "b", "c"),
        between(1.5, 2.5, 2.0),
        between(int32(1), int32(2), int32(3)),
    )
    print(
        within(1, 1, 3),
        within(2, 2, 2),
        within('a', 'c', 'z'),
        within(uint8(1), uint8(255), uint8(255)),
    )
    var a = P(1, 2)
    var b = P(1, 3)
    var c = P(2, 0)
    print(a < b < c, a < c < b, a == a == a, a == b == a, a < b == b)
    var s = 0
    for i in range(1000):
        if build(i) < build(i + 1) < "kz" != "":
            s += 1
        if "k" < build(i) <= "k" + str(i) < "l":
            s += 2
    print(s)
    var mixed: list[float32] = [float32(0.5), float32(7.0)]
    for m in mixed:
        print(float32(0) < m < float32(5), 0.25 < m < 100.0, m > 1.0 > 0.5)
    var r = 0
    for i in range(10):
        r += (1 if i < 3 < 5 else 0) + (2 if (i > 2 and 0 < i < 6) else 0) + (4 if (i < 0 or 6 < i < 9) else 0)
    print(r)
    assert 0 < len(xs) < 5
    var u8: list[uint8] = [uint8(1), uint8(255)]
    var total = 0
    for v in u8:
        if uint8(0) < v < uint8(200):
            total += 1
        if 0 <= v <= 255:
            total += 10
    print(total)
    var i64v = 9223372036854775807
    print(-i64v < i64v < i64v + 0, 0 < i64v > 5)
    var o: Option[int] = Some(3)
    if o == Some(3) == o:
        print("same option")
    var nested = (0 < 1 < 2) == (3 > 2 > 1) == true
    print(nested, not (1 < 2 < 1), (1 < 2 < 3) and (3 > 2 > 1) or false)
