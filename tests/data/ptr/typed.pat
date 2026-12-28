"""The element type of a pointer given at the call: `alloc[T](n)`,
`ptr_at[T](a)`, `null[T]()` and `static_alloc[T](n)`, at the top level, in
a function, a method, a lambda and a generic function
(tests/pat_cli.rs)."""

from std.ptr import alloc, ptr_at, static_alloc

TABLE = static_alloc[uint16](4, align = 64)
var words: ptr[uint32] = static_alloc[uint32](2)
unsafe:
    top = alloc[uint8](4)
    top[1] = uint8(200)
    word = ptr_at[uint32](top.addr())
    print(word[0], top[1])
    top.free()
none_yet = null[int]()
print(none_yet.is_null())

class Buffer:
    """Bytes.

    p: where they are.
    """
    p: ptr[uint8]

    def word(self) -> uint32:
        """The first four, as one number.

        returns: the number.
        """
        unsafe:
            return ptr_at[uint32](self.p.addr())[0]

def first[T: Clone](x: T, n: int) -> T:
    """x through memory of its type.

    x: a value.
    n: the room.
    returns: the value.
    """
    unsafe:
        p = alloc[T](n)
        p[n - 1] = x.clone()
        y = ptr_at[T](p.offset(n - 1).addr())[0]
        p.free()
        return y

def main():
    """Every form in a function."""
    unsafe:
        p = alloc[uint8](8)
        p[0] = uint8(1)
        p[3] = uint8(2)
        print(ptr_at[uint32](p.addr())[0], Buffer(p).word())
        at = lambda i: ptr_at[uint8](p.addr() + i)[0]
        print(at(0), at(1), at(3))
        p.free()
        TABLE[3] = uint16(7)
        words[1] = uint32(9)
        print(ptr_at[uint64](TABLE.addr())[0], ptr_at[uint32](words.addr() + 4)[0])
        print(TABLE.addr() % 64)
        q = alloc[float](2)
        q[1] = 2.5
        print(q[0], q[1], alloc[ptr[int]](1)[0].is_null())
        q.free()
    print(first(5, 3), first(2.5, 1), first('c', 2), first(uint8(255), 4))
    print(null[uint8]().is_null())
