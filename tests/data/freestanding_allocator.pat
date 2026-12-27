"""A program that brings its own allocator, memcpy, memset and console."""

from std.json import json_dumps, json_loads
from std.ptr import ptr_at

# the heap: the free blocks of each size class, then the blocks, each
# after its class
HEAP = 0x46000000
HEAP_END = HEAP + (1 << 25)
UART = 0x09000000

# what a block of each class holds
ROOM = [
    1 << 4,
    1 << 5,
    1 << 6,
    1 << 7,
    1 << 8,
    1 << 9,
    1 << 10,
    1 << 11,
    1 << 12,
    1 << 13,
    1 << 14,
    1 << 15,
    1 << 16,
    1 << 17,
    1 << 18,
    1 << 19,
    1 << 20,
    1 << 21,
    1 << 22,
    1 << 23,
    1 << 24,
    1 << 25,
]

# the allocator's state, set before the initialization calls malloc
var heap_next = HEAP
var heap_free: ptr[int] = null()
var heap_live: uint32 = 0

def class_of(n: int) -> int:
    """The size class of a block: ROOM[class] bytes hold n.

    n: how many bytes.
    returns: the class.
    """
    var c = 0
    while ROOM[c] < n:
        c += 1
    return c

export def malloc(n: uint64) -> ptr[uint8]:
    """A block of n bytes; null when there is no room.

    n: how many.
    returns: the block, 16-aligned.
    """
    unsafe:
        if n > uint64(HEAP_END - HEAP):
            return null()
        if heap_free.is_null():
            heap_free = ptr_at(heap_next)
            memset(ptr_at(heap_next), int32(0), 8 * len(ROOM))
            heap_next += 8 * len(ROOM)
        var c = class_of(int(n))
        var at = heap_free[c]
        if at != 0:
            var block: ptr[int] = ptr_at(at)
            heap_free[c] = block[0]
        else:
            if heap_next + 16 + ROOM[c] > HEAP_END:
                return null()
            var size: ptr[int] = ptr_at(heap_next)
            size[0] = c
            at = heap_next + 16
            heap_next = at + ROOM[c]
        heap_live += uint32(1)
        return ptr_at(at)

export def free(p: ptr[uint8]) -> none:
    """Give a block back.

    p: the block, or null.
    """
    unsafe:
        if p.is_null():
            return
        var size: ptr[int] = ptr_at(p.addr() - 16)
        var block: ptr[int] = ptr_at(p.addr())
        block[0] = heap_free[size[0]]
        heap_free[size[0]] = p.addr()
        heap_live -= uint32(1)

export def calloc(count: uint64, size: uint64) -> ptr[uint8]:
    """A block of zeroes.

    count: how many values.
    size: of each.
    returns: the block.
    """
    unsafe:
        var n = int(count) * int(size)
        var p = malloc(uint64(n))
        if not p.is_null():
            memset(p, int32(0), n)
        return p

export def realloc(p: ptr[uint8], n: uint64) -> ptr[uint8]:
    """The block with room for n bytes.

    p: the block, or null.
    n: how many.
    returns: the block, moved when it was too small.
    """
    unsafe:
        if p.is_null():
            return malloc(n)
        var size: ptr[int] = ptr_at(p.addr() - 16)
        if uint64(ROOM[size[0]]) >= n:
            return p
        var q = malloc(n)
        if not q.is_null():
            memcpy(q, p, ROOM[size[0]])
            free(p)
        return q

export def memset(p: ptr[uint8], c: int32, n: int) -> ptr[uint8]:
    """Fill.

    p: where.
    c: with what.
    n: how many bytes.
    returns: p.
    """
    unsafe:
        var b = uint8(int(c) & 255)
        for i in range(n):
            p[i] = b
        return p

export def memcpy(to: ptr[uint8], src: ptr[uint8], n: int) -> ptr[uint8]:
    """Copy.

    to: where.
    src: from where.
    n: how many bytes.
    returns: to.
    """
    unsafe:
        for i in range(n):
            to[i] = src[i]
        return to

export def pat_console_write(which: int, text: ptr[uint8], n: int) -> none:
    """Write to the serial line.

    which: the stream.
    text: the bytes.
    n: how many.
    """
    unsafe:
        var uart: ptr[uint32] = ptr_at(UART)
        for i in range(n):
            uart[0] = uint32(int(text[i]))

class Shape:
    """A shape.

    name: its name.
    sides: their lengths.
    """
    name: str
    sides: list[float]

    def around(self) -> float:
        """The perimeter.

        returns: it.
        """
        return sum(self.sides)

def main() -> int throws ValueError:
    """Use the allocator well past its size, and the library.

    returns: the exit code.
    throws ValueError: not JSON.
    """
    var words: dict[str, int] = {}
    for i in range(200000):
        var w = f"w{i % 97}"
        words[w] = (words[w] if w in words else 0) + i
    var names = sorted([k for k in words])
    print(len(words), names[:5], words["w42"])
    var shapes = [Shape("a", [1.5, 2.5]), Shape("b", [3.0] * 4)]
    for s in shapes:
        print(s.name, s.around(), f"{s.around():.3f}")
    var total = 0
    for i in range(400):
        var xs = [j * j for j in range(20000)]
        total += xs[-1]
    print(total)
    print(json_dumps(json_loads("{\"a\": [1, 2.5, null], \"b\": \"hé\"}")))
    print("-".join([str(i) for i in range(20)]))
    return 3
