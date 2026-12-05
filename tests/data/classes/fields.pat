"""Field slots of class instances: classes of one, two and many fields,
scalar (raw) and boxed, read and written through the typed path and
shown by the runtime, which finds them by name."""

@clone
class One:
    """One field.

    n: a count.
    """
    n: int

@clone
class Two:
    """A boxed field then a scalar one.

    name: a label.
    w: a weight.
    """
    name: str
    w: float

@clone
class Many:
    """Fields of every storage kind.

    a: an int.
    b: a float.
    c: a flag.
    d: a letter.
    e: a label.
    f: a byte.
    g: a short.
    h: a single.
    i: some numbers.
    j: a nested object.
    k: a pair.
    l: the last int.
    """
    a: int
    b: float
    c: bool
    d: char
    e: str
    f: uint8
    g: int16
    h: float32
    i: list[int]
    j: One
    k: Two
    l: int

def bump(m: var Many):
    """Write every field once.

    m: the object.
    """
    m.a += 1
    m.b *= 2.0
    m.c = not m.c
    m.d = 'z'
    m.e = m.e + "!"
    m.f += 3
    m.g -= 300
    m.h = m.h + 0.5
    m.i.append(m.a)
    m.j.n += 10
    m.k.w = m.k.w + m.b
    m.l = m.a + m.j.n

def main():
    """Run."""
    var o = One(7)
    o.n = o.n * 6
    print(o.n, o)
    var t = Two("t", 1.5)
    t.w += 1.0
    t.name = t.name + "wo"
    print(t.name, t.w, t)
    var ms: list[Many] = []
    for k in range(3):
        ms.append(Many(k, 0.25, k == 1, 'a', "m", 200, -1, 1.25, [k], One(k), Two("p", 0.5), -k))
    for _ in range(2):
        for k in range(len(ms)):
            bump(ms[k])
    for m in ms:
        print(m.a, m.b, m.c, m.d, m.e, m.f, m.g, m.h, m.i, m.j.n, m.k.name, m.k.w, m.l)
        print(m)
    ms[2].l = 99
    var c = ms[2].clone()
    c.l = 5
    c.k.w = -1.0
    print(ms[2].l, c.l, ms[2].k.w, c.k.w, c)
