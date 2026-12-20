"""ptr.free and ptr.resize, of alloc's memory and of an own ptr."""

extern "C":
    fn malloc(n: int) -> own ptr[int]

def grown() -> int:
    """An own ptr resized: it owns the new room and frees it once.

    returns: the sum of the values kept.
    """
    unsafe:
        var p = malloc(24)
        for i in range(3):
            p[i] = i + 1
        var q = p.resize(1000)
        q[999] = 5
        return p[0] + p[1] + p[2] + q[999]

def main():
    """Free and resize, every copy of a pointer seeing the change."""
    unsafe:
        var a: ptr[int] = alloc(4)
        for i in range(4):
            a[i] = 10 * i
        var b = a.resize(100000)
        print(b[0], b[3], b.offset(3)[-1])
        b[99999] = 7
        print(b[99999])
        b.free()
        var o = malloc(64)
        var c = o
        o[0] = 42
        print(c[0], o.is_null(), c.is_null())
        o.free()
        print(o.is_null(), c.is_null())
        o.free()
        print(grown())
        var s: ptr[str] = alloc(2)
        s[0] = "kept"
        s[1] = "moved"
        var t = s.resize(3)
        print(t[0], t[1])
        t.free()
