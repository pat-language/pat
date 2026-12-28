"""`K.wrapping(x)` for every integer type, `ptr_at` of a
uint64."""

from std.ptr import ptr_at

LOW = uint8.wrapping(0x1234)

def opaque[T](x: own T) -> T:
    """The value, its constant unknown to the caller.

    x: any value
    returns: the value
    """
    return x

@no_alloc
@no_panic
def after(x: int) -> int:
    """The low byte of x and one more: the type's range fits an int.

    x: any int
    returns: 1 to 256
    """
    return int(uint8.wrapping(x)) + 1

def wraps():
    """The low bits, never a panic."""
    print(LOW)
    n = opaque(300)
    print(uint8.wrapping(n), int8.wrapping(opaque(200)), uint8.wrapping(300), int8.wrapping(200))
    print(uint16.wrapping(opaque(-1)), int16.wrapping(opaque(0x18000)))
    print(uint32.wrapping(opaque(-1)), int32.wrapping(opaque(0xffffffff)))
    top = uint64.wrapping(opaque(-1))
    print(top, int.wrapping(top), int.wrapping(0xffffffffffffffff))
    print(uint8.wrapping(top), int8.wrapping(opaque(uint8(255))), uint8.wrapping(opaque(int8(-1))))
    print(
        int.wrapping(opaque(int8(-5))),
        uint64.wrapping(opaque(int32(-1))),
        uint8.wrapping(opaque(7)),
    )
    print([uint8.wrapping(x) for x in [255, 256, 257]])
    print(after(opaque(0x1ff)))

def addresses():
    """A uint64 as an address."""
    unsafe:
        high = ptr_at[uint8](uint64.wrapping(-4096))
        print(
            high.addr(),
            ptr_at[uint8](0xfffffffffffff000).addr(),
            ptr_at[uint8](opaque(4096)).addr(),
        )
        cell: ptr[uint32] = ptr_at(opaque(uint64(8192)))
        print(cell.addr())

def main():
    """All."""
    wraps()
    addresses()
