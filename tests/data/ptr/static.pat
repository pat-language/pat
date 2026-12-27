"""Memory that is part of the program: zeroed, aligned, apart."""

from std.ptr import static_alloc, alloc

PAGE = 1 << 12
TABLE: ptr[uint64] = static_alloc(PAGE // 8, align = PAGE)
var bytes: ptr[uint8] = static_alloc(5)
POINTERS: ptr[ptr[int]] = static_alloc(2)
BIG: ptr[int] = static_alloc(3, 1 << 21)
FLOATS: ptr[float32] = static_alloc(7, align = 64)
FLAGS: ptr[bool] = static_alloc(2)
CHARS: ptr[char] = static_alloc(2)
LANES: ptr[simd[float32, 4]] = static_alloc(2, align = 16)
WORDS: ptr[float] = static_alloc(PAGE * 4, align = PAGE * 4)
SIDE: ptr[uint16] = static_alloc(3)

def side() -> ptr[uint16]:
    """A region by a function.

    returns: where.
    """
    return SIDE

def main():
    """Run."""
    unsafe:
        for i in range(PAGE // 8):
            assert TABLE[i] == uint64(0)
            TABLE[i] = uint64(i)
        for i in range(5):
            bytes[i] = uint8(255)
        print(
            SIDE[0],
            SIDE[2],
            POINTERS[0],
            POINTERS[1].is_null(),
            BIG[2],
            FLOATS[6],
            FLAGS[1],
            int(CHARS[1]),
            LANES[1],
            WORDS[PAGE * 4 - 1],
        )
        POINTERS[1] = BIG
        BIG[2] = 7
        print(POINTERS[1][2], TABLE[511], bytes[4], side() == SIDE)
        SIDE[2] = uint16(9)
        LANES[1] = LANES[1] + float32(1.0)
        print(side()[2], LANES[1], LANES[0], BIG[0], BIG[1])
        print(
            TABLE.addr() % PAGE,
            BIG.addr() % (1 << 21),
            FLOATS.addr() % 64,
            LANES.addr() % 16,
            WORDS.addr() % (PAGE * 4),
        )
        var ends = [
            (TABLE.addr(), PAGE),
            (bytes.addr(), 5),
            (POINTERS.addr(), 16),
            (BIG.addr(), 24),
            (FLOATS.addr(), 28),
            (FLAGS.addr(), 16),
            (CHARS.addr(), 16),
            (LANES.addr(), 32),
            (WORDS.addr(), PAGE * 32),
            (SIDE.addr(), 6),
        ]
        ends = sorted(ends)
        for i in range(1, len(ends)):
            assert ends[i - 1][0] + ends[i - 1][1] <= ends[i][0]
        var other: ptr[uint8] = alloc(2)
        bytes = other
        print(bytes[0], len(ends))
