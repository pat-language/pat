"""Comparison chains on the other operand types."""

class V:
    """A value with printing comparison operators.

    n: the number.
    """
    n: int

    @trait(Eq)
    operator ==(self: V, other: V) -> bool:
        """Equal numbers.

        other: the other value.
        returns: whether the numbers are equal.
        """
        print("  eq", self.n, other.n)
        return self.n == other.n

    @trait(Ord)
    operator <(self: V, other: V) -> bool:
        """Less than.

        other: the other value.
        returns: whether self is below other.
        """
        print("  lt", self.n, other.n)
        return self.n < other.n

    @trait(Ord)
    operator >(self: V, other: V) -> bool:
        """Greater than.

        other: the other value.
        returns: whether self is above other.
        """
        print("  gt", self.n, other.n)
        return self.n > other.n

    @trait(Ord)
    operator <=(self: V, other: V) -> bool:
        """Less or equal.

        other: the other value.
        returns: whether self is not above other.
        """
        print("  le", self.n, other.n)
        return self.n <= other.n

    @trait(Ord)
    operator >=(self: V, other: V) -> bool:
        """Greater or equal.

        other: the other value.
        returns: whether self is not below other.
        """
        print("  ge", self.n, other.n)
        return self.n >= other.n

def main():
    """Chains."""
    var i = 5
    var f = 2.5
    var n = 0.0 / 0.0
    print(1 < i < 10, 1 < f < 3, 1 < i < f, f < i < 10, 1.5 < f < i, i < 3 < 4)
    print(n < f < 3.0, f < n < 3.0, f < 3.0 < n, n == n == n, n != n != n, f <= f <= f)
    var n32 = float32(n)
    var n16 = float16(n)
    var one32 = float32(1.0)
    var one16 = float16(1.0)
    print(
        n32 < one32 < float32(2.0),
        one32 < n32 < float32(2.0),
        one32 < float32(2.0) < n32,
        n32 == n32 == n32,
        n32 != n32 != n32,
        one32 != n32 != one32,
    )
    print(
        n16 < one16 < float16(2.0),
        one16 < n16 < float16(2.0),
        one16 < float16(2.0) < n16,
        n16 == n16 == n16,
        n16 != n16 != n16,
        one16 != n16 != one16,
    )
    var xs: list[int32] = [int32(5), int32(50)]
    for x in xs:
        print(0 < x < 10, int32(0) < x < 10, x > 10 > 0, x == 5 == 5)
    var c = 'm'
    print('a' < c < 'z', 'a' < c < 'c', c == 'm' == c, c != 'a' != c)
    var s = "mid"
    print("a" < s < "z", "a" < s < "b", s == "mid" == s, s != "x" != s, "" < s <= "mid" < "n")
    var t = true
    var u = false
    print(u == u == u, t != u != t, u == t == u, t == true == t, t != u == true)
    var v1 = V(1)
    var v2 = V(2)
    var v3 = V(3)
    print(v1 < v2 < v3)
    print(v1 < v3 < v2)
    print(v3 > v2 > v1)
    print(v1 <= v1 == v1 < v3)
    print(v1 == v2 == v3)
    print(v1 != v1 != v2)
    var o1: Option[int] = Some(1)
    var o2: Option[int] = Some(2)
    var no: Option[int] = None
    print(o1 == o1 == o1, o1 == o2 == o1, no == no == no, o1 != no != o1)
    var xs1 = [1, 2]
    var xs2 = [1, 2]
    var xs3 = [1, 3]
    print(xs1 == xs2 == xs1, xs1 == xs3 == xs1, xs1 != xs3 != xs1)
    var t1 = (1, "a")
    var t2 = (1, "b")
    print(t1 < t2 < (2, "a"), t1 < t2 < t1, t1 <= t1 == t1)
    var d = {1: 2}
    print(d == d == d)
    var bs = [true]
    print(1 in [1, 2] in [[1, 2]], 1 in [1, 2] == [1, 2], 5 not in [1] in [[1]], 1 in d in bs)
