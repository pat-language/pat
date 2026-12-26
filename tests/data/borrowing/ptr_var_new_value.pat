"""A pointer's element of any type, and a field of a pointer's or a list's
element, given to a `var` parameter or as the receiver of a `var self`
method that gives it a new value: the memory holds the new value."""

@copy
class Small:
    """Two words.

    a: a.
    b: b.
    """
    a: int
    b: int

    def reset(var self):
        """Give a new value."""
        self = Small(0, 0)

class Res:
    """Says when it goes.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say so."""
        print("drop", self.n)

class Plain:
    """By reference.

    n: a number.
    o: an option.
    t: a pair.
    """
    n: int
    o: Option[int]
    t: (int, int)

    def renew(var self):
        """Give a new value."""
        self = Plain(50, Some(50), (50, 50))

def seto(x: var Option[int]):
    """Set.

    x: place.
    """
    x = Some(99)

def sett(x: var (int, int)):
    """Set.

    x: place.
    """
    x = (99, 99)

def setr(x: var Res):
    """Set.

    x: place.
    """
    x = Res(2)

def setl(x: var list[int]):
    """Set.

    x: place.
    """
    x = [5, 6]

def setk(x: var uint8):
    """Set.

    x: place.
    """
    x = uint8(77)

def sets(x: var str):
    """Set.

    x: place.
    """
    x += "!"

def setv(x: var simd[int32, 4]):
    """Set.

    x: place.
    """
    x = x + x

def apply(f: fn(var int) -> none, x: var int):
    """Call f.

    f: the function.
    x: place.
    """
    f(x)

def nine(x: var int):
    """Set.

    x: place.
    """
    x = 9

def main():
    """Run."""
    var xs = [Plain(1, Some(1), (1, 1))]
    seto(xs[0].o)
    sett(xs[0].t)
    print("list elem field", xs[0].o, xs[0].t)
    xs[0].renew()
    print("list renew", xs[0].n)
    unsafe:
        var p: ptr[Plain] = alloc(1)
        p[0] = Plain(1, Some(1), (1, 1))
        seto(p[0].o)
        sett(p[0].t)
        print("ptr elem field", p[0].o, p[0].t)
        p[0].renew()
        print("ptr renew", p[0].n)
        var s: ptr[Small] = alloc(1)
        s[0] = Small(1, 2)
        s[0].reset()
        print("small reset", s[0].a, s[0].b)
        var r: ptr[Res] = alloc(1)
        r[0] = Res(1)
        setr(r[0])
        print("res", r[0].n)
        var l: ptr[list[int]] = alloc(1)
        l[0] = [1]
        setl(l[0])
        print("list", l[0])
        var k: ptr[uint8] = alloc(2)
        setk(k[1])
        print("uint8", k[0], k[1])
        var st: ptr[str] = alloc(1)
        st[0] = "a"
        sets(st[0])
        print("str", st[0])
        var v: ptr[simd[int32, 4]] = alloc(1)
        v[0] = simd([int32(1), int32(2), int32(3), int32(4)])
        setv(v[0])
        print("simd", v[0])
        var i: ptr[int] = alloc(1)
        apply(nine, i[0])
        print("apply", i[0])
        i[0] = 1
        g = nine
        g(i[0])
        print("fn value", i[0])
        var op: ptr[Option[int]] = alloc(1)
        op[0] = Some(3)
        print("take", op[0].take(), op[0])
        for _ in range(3):
            seto(op[0])
        print("again", op[0])
        p.take(0)
        r.take(0)
    print("end")
