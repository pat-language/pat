"""A pointer's element given to a `var` parameter, or the receiver of a
`var self` method, is changed in the memory."""

@copy
class Small:
    """Two words.

    a: a.
    b: b.
    """
    a: int
    b: int

    def bump(var self):
        """Add one."""
        self.b += 1

@copy
class Big:
    """Five words.

    a: a.
    b: b.
    c: c.
    d: d.
    e: e.
    """
    a: int
    b: int
    c: int
    d: int
    e: int

    def bump(var self):
        """Add one."""
        self.b += 1

@copy
class Outer:
    """Nested.

    s: small.
    b: big.
    """
    s: Small
    b: Big

class Plain:
    """By reference.

    b: b.
    s: small.
    """
    b: int
    s: Small

    def bump(var self):
        """Add one."""
        self.b += 1

def seti(x: var int):
    """Set.

    x: place.
    """
    x = 99

def sets(x: var Small):
    """Set.

    x: place.
    """
    x.b = 99

def setw(x: var Small):
    """Set whole.

    x: place.
    """
    x = Small(98, 98)

def setb(x: var Big):
    """Set.

    x: place.
    """
    x.b = 99

def seto(x: var Option[int]):
    """Set.

    x: place.
    """
    x = Some(99)

def setl(x: var list[int]):
    """Set.

    x: place.
    """
    x.append(99)

def sett(x: var (int, int)):
    """Set.

    x: place.
    """
    x = (99, 99)

def main():
    """Run."""
    unsafe:
        var p: ptr[Small] = alloc(1)
        p[0] = Small(1, 2)
        p[0].bump()
        print("small bump", p[0].b)
        sets(p[0])
        print("small var", p[0].b)
        setw(p[0])
        print("small whole", p[0].b)
        seti(p[0].b)
        print("small field var", p[0].b)
        var b: ptr[Big] = alloc(1)
        b[0] = Big(1, 2, 3, 4, 5)
        b[0].bump()
        print("big bump", b[0].b)
        setb(b[0])
        print("big var", b[0].b)
        seti(b[0].c)
        print("big field var", b[0].c)
        var o: ptr[Outer] = alloc(1)
        o[0] = Outer(Small(1, 2), Big(1, 2, 3, 4, 5))
        o[0].s.bump()
        o[0].b.bump()
        print("nested bump", o[0].s.b, o[0].b.b)
        sets(o[0].s)
        setb(o[0].b)
        print("nested var", o[0].s.b, o[0].b.b)
        var pl: ptr[Plain] = alloc(1)
        pl[0] = Plain(1, Small(1, 2))
        pl[0].bump()
        pl[0].s.bump()
        print("plain", pl[0].b, pl[0].s.b)
        sets(pl[0].s)
        print("plain var", pl[0].s.b)
        var i: ptr[int] = alloc(1)
        seti(i[0])
        print("int", i[0])
        var op: ptr[Option[int]] = alloc(1)
        op[0] = Some(1)
        seto(op[0])
        print("option", op[0])
        var l: ptr[list[int]] = alloc(1)
        l[0] = [1]
        setl(l[0])
        print("list", l[0])
        var t: ptr[(int, int)] = alloc(1)
        t[0] = (1, 1)
        sett(t[0])
        print("tuple", t[0])
