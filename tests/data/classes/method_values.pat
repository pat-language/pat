"""A method passed as a function value (`apply(b.shape)`, `var g = b.shape`):
a lambda holding the receiver its expression gave when it was taken."""

class Acc[T]:
    """An accumulator.

    items: what it holds.
    """
    items: list[T]

    def add(var self, x: own T) -> int:
        """Append x.

        x: the item.
        returns: the new length.
        """
        self.items.append(x)
        return len(self.items)

    def adder(var self) -> fn(T) -> int:
        """Its add, as a function.

        returns: the bound add.
        """
        return self.add

enum Shape:
    """A shape.

    Square: by its side.
    Circle: by its radius.
    """
    Square(int)
    Circle(int)

    def area(self) -> int:
        """Its area, roughly.

        returns: the area.
        """
        match self:
            case Square(s):
                return s * s
            case Circle(r):
                return 3 * r * r

class Div:
    """A divisor.

    d: the divisor.
    """
    d: int

    def of(self, n: int) -> int throws ValueError:
        """n over d.

        n: the dividend.
        returns: the quotient.
        throws ValueError: d is zero.
        """
        if self.d == 0:
            raise ValueError("zero")
        return n / self.d

def each[T](xs: list[T], f: fn(T) -> int) -> list[int]:
    """f of each.

    xs: the items.
    f: the function.
    returns: the results.
    """
    return [f(x) for x in xs]

class Box:
    """A box.

    n: its size.
    """
    n: int

    def shape(self) -> list[int]:
        """The shape.

        returns: [n].
        """
        return [self.n]

class Pair:
    """Two boxes.

    a: the first.
    b: the second.
    """
    a: Box
    b: Box

def make(n: int) -> Box:
    """A box.

    n: its size.
    returns: the box.
    """
    print("make", n)
    return Box(n)

def apply(f: fn() -> list[int]) -> list[int]:
    """Call f.

    f: the function.
    returns: its result.
    """
    return f()

def main() throws ValueError:
    """Take method values, call them, change what their receivers named.

    throws ValueError: never.
    """
    var b = Box(1)
    print(apply(b.shape))
    var g = b.shape
    b = Box(2)
    print(g(), b.shape())
    var bs = [Box(3), Box(4)]
    var k = bs[0].shape
    bs[0] = Box(5)
    print(k(), bs[0].shape())
    var p = Pair(Box(6), Box(7))
    var h = p.a.shape
    p.a = Box(8)
    print(h())
    var m = make(9).shape
    print(m(), m())
    var fs = [b.shape, bs[1].shape]
    for f in fs:
        print(f())
    var c = true
    var q = p.b.shape if c else b.shape
    print(q())
    var a: Acc[str] = Acc([])
    var add = a.add
    print(add("x"), add("y"), a.items)
    print(each(["p", "q"], a.adder()), a.items)
    var s = Circle(2)
    var ar = s.area
    print(ar())
    var d = Div(3)
    var of = d.of
    print(of(10))
    print(each([7, 9], lambda n: n * 2))
    var ints: Acc[int] = Acc([])
    print(each([5, 6, 7], ints.add), ints.items)
