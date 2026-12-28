"""The address of a module's constant tables, in place."""

from std.crypto import encode_utf8
from std.ptr import ptr_of

PAGE = 1 << 12
INTS = [3, -1, PAGE, PAGE * 2 - 1]
BYTES: list[uint8] = [1, 2, 254, 255]
SHORTS: list[int16] = [-2, 300]
WORDS: list[uint64] = [0xffffffffffffffff, 7]
HALVES: list[float32] = [1.5, -0.25]
FLOATS = [0.1, -2.5]
FLAGS = [true, false, true]
LETTERS = list("été")
BANNER = encode_utf8("booting\n")
TITLE = "né à"
SAME = TITLE
ZEROS = [0] * 64
NONE: list[int] = []
NO_TEXT = ""

def sum_of(p: ptr[int], n: int) -> int:
    """The sum of n values.

    p: the values
    n: how many
    returns: the sum
    """
    var total = 0
    unsafe:
        for i in range(n):
            total += p[i]
    return total

@no_alloc
@no_panic
def second() -> uint8:
    """A byte of a table.

    returns: the second one
    """
    unsafe:
        return ptr_of(BYTES)[1]

def early() -> int:
    """A read of a table through its address.

    returns: its first value
    """
    unsafe:
        return ptr_of(LATE)[0]

FIRST = early()
LATE = [41, 42]

def main():
    """Read every table through its address."""
    unsafe:
        print(sum_of(ptr_of(INTS), len(INTS)))
        b = ptr_of(BYTES)
        print(b[0], b[2], b[3], second())
        s = ptr_of(SHORTS)
        print(s[0], s[1])
        w = ptr_of(WORDS)
        print(w[0], w[1])
        h = ptr_of(HALVES)
        print(h[0], h[1])
        f = ptr_of(FLOATS)
        print(f[0], f[1])
        g = ptr_of(FLAGS)
        print(g[0], g[1], g[2])
        l = ptr_of(LETTERS)
        print(l[0], l[1], l[2])
        print(ptr_of(BANNER).to_str(len(BANNER) - 1))
        print(ptr_of(TITLE).to_str(TITLE.byte_len()), ptr_of(SAME)[0])
        z = ptr_of[int](ZEROS)
        print(z[0] + z[63])
        # the same address each time, the data at the width of its type
        print(ptr_of(INTS) == ptr_of(INTS), ptr_of(INTS) == ptr_of(ZEROS))
        print(ptr_of(INTS).addr() % 8, ptr_of(BYTES).addr() % 8)
        # an empty table has an address, and nothing to read there
        print(ptr_of(NONE).is_null(), ptr_of(NO_TEXT).is_null())
    # the table is a list as before
    var copy = INTS.clone()
    copy.append(5)
    print(copy, INTS, FIRST)
