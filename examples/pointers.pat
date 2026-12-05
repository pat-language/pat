"""Raw memory through `ptr[T]` (std.ptr): allocate, index, resize,

offset and free, inside `unsafe`; each element at its type's width.
"""

def squares(n: int) -> list[int]:
    """The first squares, built in raw memory and copied out.

    n: how many.
    returns: 0, 1, 4, ... (n values).
    """
    var out: list[int] = []
    unsafe:
        var p: ptr[int] = alloc(n)
        for i in range(n):
            p[i] = i * i
        for i in range(n):
            out.append(p[i])
        p.free()
    return out

def grow() -> float:
    """A buffer of floats grown past its first size.

    returns: the sum of what it holds.
    """
    var total = 0.0
    unsafe:
        var p: ptr[float] = alloc(2)
        p[0] = 0.5
        p[1] = 1.5
        p = p.resize(4)
        p[2] = 2.5
        p[3] = 3.5
        for i in range(4):
            total = total + p[i]
        p.free()
    return total

def narrow() -> str:
    """Fixed-width elements packed at their width.

    returns: what the bytes and the 32-bit values read back.
    """
    var shown = ""
    unsafe:
        var b: ptr[uint8] = alloc(4)
        b[0] = uint8(250)
        b[1] = uint8(5)
        var w: ptr[int32] = alloc(3)
        w[0] = int32(-7)
        w[2] = int32(70000)
        var tail = w.offset(2)
        # a hint that w[2] is read soon: nothing changes but the cache
        w.prefetch(2)
        var same: ptr[int32] = ptr_at(tail.addr())
        shown = f"{b[0]} {b[1]} {b[2]} {w[0]} {w[1]} {tail[0]} {same[0]} {tail.addr() - w.addr()}"
        b.free()
        w.free()
    return shown

def words() -> str:
    """Strings (box elements): a stored reference moves in, a read is a

    new reference to it.

    returns: the words joined.
    """
    var out = ""
    unsafe:
        var p: ptr[str] = alloc(3)
        p[0] = "raw"
        p[1] = "memory"
        p[2] = "works"
        for i in range(3):
            out = out + p[i] + " "
        for i in range(3):
            var w = p.take(i)
        p.free()
    return out

def text() -> str:
    """A string of bytes in raw memory (`to_str`, copied).

    returns: the bytes' text.
    """
    unsafe:
        var b: ptr[uint8] = alloc(5)
        for i in range(5):
            b[i] = uint8(104 + i)
        var s = b.to_str(5) + b.offset(1).to_str(2)
        b.free()
        return s

def vectors() -> str:
    """Vectors packed in raw memory: a ptr[simd] reads and writes N lanes

    at once, the same bytes a ptr of the lane type sees one by one.

    returns: the vectors and two of their bytes.
    """
    var shown = ""
    unsafe:
        var v: ptr[simd[uint8, 4]] = alloc(2)
        var b: ptr[uint8] = ptr_at(v.addr())
        for i in range(8):
            b[i] = uint8(60 * i % 256)
        v[1] = v[1].saturating_add(v[0])
        shown = f"{v[0]} {v[1]} {b[5]} {b[7]}"
        v.free()
    return shown

def rebind() -> int:
    """A `var` ptr rebound inside one `unsafe` block, indexed in another:

    the rebind assigns the existing binding (its annotated type), so the
    later read sees the new pointer at the element's type.

    returns: what p[0] holds.
    """
    var p: ptr[int] = null()
    unsafe:
        p = alloc(4)
    unsafe:
        p[0] = 42
        return p[0]

def main():
    """Every operation."""
    print(squares(6))
    print(grow())
    print(narrow())
    print(words())
    print(text())
    print(vectors())
    print(null().is_null())
    print(rebind())
