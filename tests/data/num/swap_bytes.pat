"""`x.swap_bytes()` on every integer type and on a simd's lanes."""

MAGIC: uint32 = 0x12345678
SWAPPED = MAGIC.swap_bytes()

class Packet:
    """A record with a swapped field.

    length: the length, big-endian
    """
    length: uint16

    def host(self) -> uint16:
        """The length in the machine's order.

        returns: the length
        """
        return self.length.swap_bytes()

def opaque[T](x: own T) -> T:
    """The value, its constant unknown to the caller.

    x: any value
    returns: the value
    """
    return x

@no_alloc
@no_panic
def be32(x: uint32) -> uint32:
    """A big-endian word on a little-endian machine.

    x: the word
    returns: its bytes in the other order
    """
    return x.swap_bytes()

def swaps():
    """Every kind, both signs."""
    print(
        opaque(0x0102030405060708).swap_bytes(),
        opaque(-2).swap_bytes(),
        opaque(0x80).swap_bytes(),
    )
    print(opaque(uint8(0x12)).swap_bytes(), opaque(int8(-3)).swap_bytes())
    print(
        opaque(uint16(0x1234)).swap_bytes(),
        opaque(int16(0x0080)).swap_bytes(),
        opaque(int16(-2)).swap_bytes(),
    )
    print(be32(opaque(MAGIC)), opaque(int32(0x80)).swap_bytes(), opaque(int32(-2)).swap_bytes())
    print(opaque(uint64(0x80)).swap_bytes(), opaque(uint64(0xfffffffffffffffe)).swap_bytes())
    print(SWAPPED, SWAPPED.swap_bytes() == MAGIC)
    kept: int16 = opaque(int16(1)).swap_bytes()
    print(kept)
    print(Packet(length = 0x0102).host())
    a: simd[uint32, 4] = simd([1, 2, 0x12345678, 0xff])
    print(a.swap_bytes())
    b: simd[int16, 8] = simd([1, -2, 3, -4, 5, 0x80, 7, 8])
    print(b.swap_bytes(), (b + 1).swap_bytes())
    c: simd[uint8, 16] = simd(7)
    print(c.swap_bytes().sum())
    d: simd[int, 2] = simd([1, -2])
    print(d.swap_bytes())

def main():
    """All."""
    swaps()
