"""`q[i].field = v`, `q[i].field op= v` and their nested forms write the
memory for a `@copy` class of every representation (held as its words,
held as a box), and a value read out of memory is a copy."""

extern "C":
    fn calloc(n: int, w: int) -> own ptr[Small]

@copy
class Small:
    """Two words.

    a: a.
    b: b.
    """
    a: int
    b: int

@copy
class Mixed:
    """Raw fields of four kinds.

    f: a float.
    g: a float32.
    k: a uint8.
    t: a flag.
    """
    f: float
    g: float32
    k: uint8
    t: bool

@copy
class Half:
    """A field that is stored in a box's own way.

    h: a float16.
    n: an int.
    """
    h: float16
    n: int

@copy
class Named:
    """A str field.

    s: a name.
    n: an int.
    """
    s: str
    n: int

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

@copy
class Outer:
    """Nested copy classes.

    s: small.
    m: mixed.
    b: big.
    n: an int.
    """
    s: Small
    m: Mixed
    b: Big
    n: int

@copy
class Gen[T]:
    """A generic one.

    x: x.
    y: y.
    """
    x: T
    y: T

@copy
class Pt[T]:
    """Generic, stored by a generic function.

    x: x.
    """
    x: T

def put[T: Copy](p: ptr[Pt[T]], v: own T):
    """Store.

    p: where.
    v: what.
    """
    unsafe:
        p[0].x = move v

class Rec:
    """A class held by reference.

    s: small.
    ss: smalls.
    p: a pointer.
    """
    s: Small
    ss: list[Small]
    p: ptr[Small]

def nxt(p: ptr[int]) -> int:
    """Count calls.

    p: the counter.
    returns: 0.
    """
    unsafe:
        p[0] += 1
    return 0

def through(p: ptr[Small], i: int):
    """Store through a parameter.

    p: smalls.
    i: where.
    """
    unsafe:
        p[i].b = 70
        p[i].a += 5

def owned(q: ptr[Small]) -> int:
    """Store through an own ptr field and parameter.

    q: unused.
    returns: the field read back.
    """
    unsafe:
        o = calloc(2, 8)
        o[0] = Small(1, 2)
        o[0].b = 27
        o[0].b += 1
        return o[0].b

def main():
    """Run."""
    unsafe:
        p: ptr[Small] = alloc(2)
        p[0] = Small(1, 2)
        p[1] = Small(3, 4)
        p[0].b = 7
        print("small", p[0].a, p[0].b, p[1].a, p[1].b)
        through(p, 1)
        print("param", p[1].a, p[1].b)
        q = p.offset(1)
        q[-1].a = 11
        print("offset", p[0].a)
        x = p[0]
        p[0].b = 8
        print("read copy", x.b, p[0].b)
        var y = p[0]
        y.b = 100
        print("var copy", y.b, p[0].b)
        p[1] = p[0]
        p[1].b = 9
        print("elem copy", p[0].b, p[1].b)
        n: ptr[int] = alloc(1)
        p[nxt(n)].b = 12
        p[nxt(n)].b += 1
        print("once", n[0], p[0].b)
        m: ptr[Mixed] = alloc(1)
        m[0] = Mixed(1.0, float32(2.0), uint8(3), false)
        m[0].f = 1.5
        m[0].g = float32(2.5)
        m[0].k = uint8(200)
        m[0].t = true
        print("mixed", m[0].f, m[0].g, m[0].k, m[0].t)
        m[0].f *= 2.0
        m[0].k -= uint8(1)
        m[0].f = 4
        print("mixed", m[0].f, m[0].k)
        h: ptr[Half] = alloc(1)
        h[0] = Half(float16(1.0), 1)
        h[0].h = float16(0.5)
        h[0].n = 2
        print("half", h[0].h, h[0].n)
        s: ptr[Named] = alloc(1)
        s[0] = Named("x", 1)
        s[0].s = "yy"
        s[0].s += "z"
        s[0].n = 3
        print("named", s[0].s, s[0].n)
        b: ptr[Big] = alloc(1)
        b[0] = Big(1, 2, 3, 4, 5)
        b[0].e = 50
        bx = b[0]
        b[0].e = 51
        print("big", bx.e, b[0].e)
        b2 = Big(1, 2, 3, 4, 5)
        b[0] = b2
        b[0].a = 77
        print("big in", b2.a, b[0].a)
        o: ptr[Outer] = alloc(1)
        o[0] = Outer(Small(1, 2), Mixed(1.0, float32(2.0), uint8(3), false), Big(1, 2, 3, 4, 5), 6)
        o[0].s.b = 20
        o[0].s.a += 20
        o[0].m.f = 9.5
        o[0].b.c = 30
        o[0].b.d *= 3
        o[0].n = 60
        print("nested", o[0].s.a, o[0].s.b, o[0].m.f, o[0].b.c, o[0].b.d, o[0].n)
        o[0].s = Small(5, 6)
        print("nested whole", o[0].s.a, o[0].s.b)
        os = o[0].s
        o[0].s.a = 55
        print("nested copy", os.a, o[0].s.a)
        g: ptr[Gen[int]] = alloc(1)
        g[0] = Gen(1, 2)
        g[0].y = 5
        g[0].x += 5
        print("gen", g[0].x, g[0].y)
        r: ptr[Rec] = alloc(1)
        r[0] = Rec(Small(1, 2), [Small(1, 2)], p)
        r[0].s.b = 21
        r[0].ss[0].b = 22
        r[0].ss[0].a += 22
        r[0].p[0].b = 23
        print("rec", r[0].s.b, r[0].ss[0].a, r[0].ss[0].b, p[0].b)
        rec = Rec(Small(1, 2), [Small(1, 2)], p)
        rec.p[0].b = 24
        rec.p[0].a += 1
        print("field ptr", p[0].b, p[0].a)
        pp: ptr[ptr[Small]] = alloc(1)
        pp[0] = p
        pp[0][0].b = 25
        pp[0][0].b += 1
        print("ptr ptr", p[0].b)
        pl: ptr[list[Small]] = alloc(1)
        pl[0] = [Small(1, 2)]
        pl[0][0].b = 26
        pl[0][0].a += 26
        print("ptr list", pl[0][0].a, pl[0][0].b)
        p[0].a, p[0].b = 10, 20
        p[1].a = 3
        p[0].a, p[1].a = p[1].a, p[0].a
        print("tuple", p[0].a, p[0].b, p[1].a)
        p.offset(1)[0].b = 44
        print("offset place", p[1].b)
        pf: ptr[Pt[float]] = alloc(1)
        pf[0] = Pt(1.0)
        put(pf, 2.5)
        print("generic", pf[0].x)
        ys = [p[0], p[1]]
        o2 = Some(p[0])
        p[0].a = 1000
        print("stored copies", ys[0].a, o2.unwrap().a, p[0].a)
        print("own", owned(p))
