"""Generics by layout: each generic function, class and enum is compiled

once per type arguments, a type parameter at its argument's layout (no
box for an `int` or a `float` in the compiled modes).
"""

trait Area:
    """Types that have an area."""
    def area(self) -> float

class Square:
    """A square.

    side: its side.
    """
    side: float

    @trait(Area)
    def area(self) -> float:
        """The square's area.

        returns: side times side.
        """
        return self.side * self.side

class Pair[A: Clone, B: Clone]:
    """Two values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

    def swap(self) -> Pair[B, A]:
        """The pair the other way round.

        returns: (second, first).
        """
        return Pair(self.second.clone(), self.first.clone())

    def left(self) -> Option[A]:
        """The left value, as an Option.

        returns: Some(first).
        """
        return Some(self.first.clone())

enum Tree[T]:
    """A leaf or a node holding a value.

    Leaf: nothing.
    Node: a value.
    """
    Leaf
    Node(T)

def identity[T](x: own T) -> T:
    """The value unchanged.

    x: any value.
    returns: x.
    """
    return x

def biggest[T: Ord](a: own T, b: own T) -> T:
    """The larger of two values.

    a: one value.
    b: another.
    returns: the larger.
    """
    if a > b:
        return a
    return b

def biggest3[T: Ord](a: own T, b: own T, c: own T) -> T:
    """The largest of three values, through `biggest`.

    a: one value.
    b: another.
    c: a third.
    returns: the largest.
    """
    return biggest(biggest(a, b), c)

def total[T: Add + Clone](xs: list[T], zero: own T) -> T:
    """The sum of a list.

    xs: the values.
    zero: the sum of none.
    returns: zero plus every value.
    """
    var acc = zero.clone()
    for x in xs:
        acc = acc + x
    return acc

def first_some[T](a: own Option[T], b: own Option[T]) -> Option[T]:
    """The first of two Options that holds a value.

    a: tried first.
    b: the fallback.
    returns: a if it holds a value, else b.
    """
    if a.is_some():
        return a
    return b

def node_or[T: Clone](t: own Tree[T], d: own T) -> T:
    """A tree's value, or a default.

    t: the tree.
    d: the default.
    returns: the node's value, or d for a leaf.
    """
    match t:
        case Node(v):
            return v.clone()
        case Leaf:
            return d

def checked[T: Ord](x: own T, limit: own T) -> Result[T, str]:
    """A value under a limit.

    x: the value.
    limit: the bound.
    returns: Ok(x) under the limit, an error otherwise.
    """
    if x > limit:
        return Err("over the limit")
    return Ok(x)

def twice_checked[T: Ord + Clone](x: own T, limit: own T) -> Result[T, str]:
    """`checked` twice: a Result of a type parameter matched.

    x: the value.
    limit: the bound.
    returns: the value, or the first error.
    """
    match checked(x, limit.clone()):
        case Ok(y):
            return checked(y.clone(), limit)
        case Err(e):
            return Err(e.clone())

def describe[T: Area + Display](v: T) -> str:
    """A value and its area (the method through the bound).

    v: the value.
    returns: the text.
    """
    return f"{v} has area {v.area()}"

def main():
    """Every generic form at int, float and str."""
    var s = 0
    var f = 0.0
    for i in range(1000):
        s = s + identity(i) + biggest(i, 500) + biggest3(i, 3, 700)
        f = f + biggest(0.5, 1.5)
        var p = Pair(i, 2.0)
        var q = p.swap()
        f = f + q.first
        s = s + q.second + p.left().unwrap_or(0)
        s = s + first_some(None, Some(i)).unwrap_or(0)
        s = s + node_or(Node(i), 0) + node_or(Leaf, 1)
        var r = twice_checked(i, 600)
        if r.is_ok():
            s = s + r.unwrap()
    print(s, f)
    print(total([1, 2, 3], 0), total([0.5, 0.25], 0.0))
    print(identity("text"), biggest("pear", "apple"), first_some(None, Some("kiwi")).unwrap_or(""))
    var w = Pair("left", 3)
    print(w.swap().first, w.left().unwrap_or(""))
    print(node_or(Node("leaf"), ""), twice_checked(9.5, 3.0).is_err())
    print(describe(Square(3.0)))
