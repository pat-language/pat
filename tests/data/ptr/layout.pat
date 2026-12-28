"""Memory with C's layout: its numbers, its fields in place, copies."""

from std.ptr import alloc, offset_of, ptr_at, size_of, static_alloc

REGS = 31

@c_layout
class Frame:
    """What an exception saves of a processor.

    x: the general registers.
    sp: the stack pointer.
    elr: where it was.
    spsr: its state.
    esr: why.
    far: the address at fault.
    fpsr: the float status.
    fpcr: the float control.
    q: the vector registers, two words each.
    """
    x: array[uint64, REGS]
    sp: uint64
    elr: uint64
    spsr: uint64
    esr: uint64
    far: uint64
    fpsr: uint64
    fpcr: uint64
    q: array[uint64, REGS * 2 + 2]

@c_layout
class Point:
    """Padded.

    a: a byte.
    b: a float.
    c: a half word.
    next: another one.
    """
    a: uint8
    b: float32
    c: int16
    next: ptr[Point]

@c_layout(packed = true)
class Packed:
    """With no padding.

    a: a byte.
    b: a word.
    c: a double.
    p: a padded one.
    ks: half words.
    """
    a: uint8
    b: uint32
    c: float
    p: Point
    ks: array[int16, 3]

@c_layout(align = 1 << 6)
class Lines:
    """A cache line's alignment.

    v: a byte.
    pts: points.
    m: rows of three.
    """
    v: uint8
    pts: array[Point, 4]
    m: array[array[int32, 3], 2]

@c_layout(packed = true, align = 4)
class Mixed:
    """Packed, at an alignment.

    a: a byte.
    b: a half word.
    c: a word.
    n: as many bytes as a point.
    """
    a: uint8
    b: uint16
    c: uint32
    n: array[uint8, size_of(Point) - 1]

FRAMES: ptr[Frame] = static_alloc(2)
BYTES: ptr[uint8] = static_alloc(size_of(Lines) * 2, align = size_of(Lines))
CLASS_AT = offset_of(Frame, "esr")

def at(i: int) -> int:
    """An index, told.

    i: the index.
    returns: it.
    """
    print("at", i)
    return i

def later[T](p: ptr[T], n: int) -> ptr[T]:
    """Further values.

    p: where from.
    n: how many further.
    returns: where.
    """
    unsafe:
        return p.offset(n)

def lengths():
    """The numbers C gives."""
    print(
        size_of(Frame),
        offset_of(Frame, "sp"),
        offset_of(Frame, "elr"),
        offset_of(Frame, "spsr"),
        CLASS_AT,
        offset_of(Frame, "far"),
        offset_of(Frame, "fpsr"),
        offset_of(Frame, "fpcr"),
        offset_of(Frame, "q"),
    )
    print(size_of(Point), offset_of(Point, "b"), offset_of(Point, "c"), offset_of(Point, "next"))
    print(
        size_of(Packed),
        offset_of(Packed, "b"),
        offset_of(Packed, "c"),
        offset_of(Packed, "p"),
        offset_of(Packed, "p.next"),
        offset_of(Packed, "ks"),
    )
    print(size_of(Lines), offset_of(Lines, "pts"), offset_of(Lines, "m"))
    print(size_of(Mixed), offset_of(Mixed, "b"), offset_of(Mixed, "c"), offset_of(Mixed, "n"))

def main():
    """Run."""
    lengths()
    unsafe:
        f = FRAMES
        f[1].esr = 7
        f[1].x[30] = 5
        f[1].x[at(3)] += 4
        f[at(1)].esr += 2
        print(f[1].esr, f[1].x[30], f[1].x[3], f[0].esr)
        f[0] = f[1]
        f[1].esr = 1
        print(f[0].esr, f[0].x[30], f[0].x[3])
        var r: ptr[uint64] = ptr_at(f.addr() + size_of(Frame) + CLASS_AT)
        r.write_volatile(0, 77)
        print(f[1].esr, r.read_volatile(0))

        p: ptr[Packed] = alloc(3)
        p[2].a = 200
        p[2].b = 0xdeadbeef
        p[2].c = 1.5
        p[2].p.b = 0.25
        p[2].ks[at(1)] = -3
        p[2].ks[2] = -4
        p[2].c *= 2.0
        print(
            p[2].a,
            p[2].b,
            p[2].c,
            p[2].p.b,
            p[2].p.next.is_null(),
            p[2].ks[1],
            p[2].ks[2],
            p[1].b,
        )
        q = later(p, 2)
        print(q[0].b, q.addr() - p.addr())
        more = p.resize(10)
        print(more[2].b, more[2].ks[2])
        more.free()

        var l: ptr[Lines] = ptr_at(BYTES.addr())
        l[1].pts[at(2)].c = 9
        l[1].pts[2].b = 2.5
        l[1].pts[2].next = l[1].pts[0].next
        l[1].pts[3] = l[1].pts[at(2)]
        l[1].m[at(1)][at(2)] = 12
        l[1].m[0] = l[1].m[1]
        l[1].m[1][1] = -11
        print(l[1].pts[3].c, l[1].pts[3].b, l[1].m[1][2], l[1].m[0][2], l[1].m[0][1])
        print([l[1].m[1][i] for i in range(3)], f"{l[1].pts[at(3)].c}")

        chain: ptr[Point] = alloc(3)
        for i in range(3):
            chain[i].c = int16(i * i)
            chain[i].next = chain.offset((i + 1) % 3)
        print(chain[0].next[0].next[0].c, chain[2].next == chain)
        chain[0].next[0].next[0].c -= 1
        print(chain[2].c)
        chain.free()
