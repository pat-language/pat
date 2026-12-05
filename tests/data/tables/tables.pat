"""Top-level tables: a list literal of scalar constants bound without
`var` and only read is constant data in the compiled modes, `NAME[i]`
a load from it. Each element type, its values at their edges, compared
with the element a function that takes the list reads; a table read by
index and used as a value; names that shadow a table; the shapes that
stay lists (float16, strings, a non-literal element, and `var`
bindings: one changed by a call, one through a lambda that returns it,
one in place). The last read is out of range and panics."""

import tablemod

INTS = [0, 1, -1, 9223372036854775807, -9223372036854775808, 4611686018427387904]
FLOATS = [1, 2.5, -0.0, 0.0, 1e308, 5e-324, -1e999, 1e999, 0.1]
BOOLS = [true, false, true]
CHARS = ['a', 'é', '€', '😀', '\0', 'z']
U8: list[uint8] = [0, 1, 128, 255]
I8: list[int8] = [-128, -1, 0, 127]
I16: list[int16] = [-32768, 32767, -2]
U16: list[uint16] = [0, 65535]
I32: list[int32] = [-2147483648, 2147483647]
U32: list[uint32] = [0, 4294967295]
U64: list[uint64] = [0, 9223372036854775807, 9223372036854775808, 18446744073709551615]
F32: list[float32] = [1.1, -0.0, 3.4e38, 1e-45, -2.5]
BOTH = [3, 1, 2]
SHADOWED = [100, 200, 300]
BITS = [1, 2, 4, 8]

# the shapes that stay lists
var CHANGED = [1, 2, 3]
var HELD = [5, 6]
F16: list[float16] = [1.5, -0.0]
WORDS = ["a", "b"]
SEVEN = 7
MIXED = [1, SEVEN]
var GROWN = [1, 2]

def at_int(xs: list[int], i: int) -> int:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_float(xs: list[float], i: int) -> float:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_bool(xs: list[bool], i: int) -> bool:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_char(xs: list[char], i: int) -> char:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_u8(xs: list[uint8], i: int) -> uint8:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_i8(xs: list[int8], i: int) -> int8:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_i16(xs: list[int16], i: int) -> int16:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_u16(xs: list[uint16], i: int) -> uint16:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_i32(xs: list[int32], i: int) -> int32:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_u32(xs: list[uint32], i: int) -> uint32:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_u64(xs: list[uint64], i: int) -> uint64:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_f32(xs: list[float32], i: int) -> float32:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def at_f16(xs: list[float16], i: int) -> float16:
    """An element read through the list.

    xs: the list.
    i: the index.
    returns: the element.
    """
    return xs[i]

def total(xs: list[int]) -> int:
    """A sum by index (a table passed here stays one).

    xs: the list.
    returns: the sum.
    """
    var s = 0
    for i in range(len(xs)):
        s += xs[i]
    return s

def grow(xs: var list[int]):
    """Append to the caller's list.

    xs: the list.
    """
    xs.append(4)

def leak() -> int:
    """Change a global through a lambda that returns it.

    returns: its new length.
    """
    g = lambda: HELD
    var r = g()
    r.append(7)
    return len(r)

def by_param(SHADOWED: list[int]) -> int:
    """A parameter named like a table.

    SHADOWED: a list.
    returns: its first element and length.
    """
    return SHADOWED[0] + len(SHADOWED)

def by_local() -> int:
    """A local named like a table.

    returns: its last element and length.
    """
    var SHADOWED = [7, 8]
    return SHADOWED[-1] * 10 + len(SHADOWED)

def by_loop() -> int:
    """A loop variable named like a table.

    returns: a sum.
    """
    var s = 0
    for SHADOWED in [[1], [2, 3]]:
        s += SHADOWED[0] + len(SHADOWED)
    return s

def by_lambda() -> int:
    """A table read by a lambda and a nested function.

    returns: a sum.
    """
    g = lambda: SHADOWED[2]
    k = 1

    def inner(i: int) -> int:
        """An element and k.

        i: the index.
        returns: the sum.
        """
        return SHADOWED[i] + k

    return g() + inner(1)

class Holder:
    """A field named like a table.

    SHADOWED: a list.
    """
    SHADOWED: list[int]

    def first(self) -> int:
        """The field's first element and the table's.

        returns: their sum.
        """
        return self.SHADOWED[0] + SHADOWED[0]

var calls = 0

def bump(i: int) -> int:
    """An index, counted.

    i: the index.
    returns: i.
    """
    calls += 1
    return i

def main():
    """Read every table."""
    for i in range(len(INTS)):
        print(INTS[i], INTS[i] == at_int(INTS, i), INTS[-1 - i] == at_int(INTS, -1 - i))
    for i in range(len(FLOATS)):
        print(FLOATS[i], at_float(FLOATS, i), FLOATS[-1 - i], at_float(FLOATS, -1 - i))
    for i in range(len(BOOLS)):
        print(BOOLS[i], BOOLS[i] == at_bool(BOOLS, i))
    for i in range(len(CHARS)):
        print(int(CHARS[i]), CHARS[i] == at_char(CHARS, i))
    for i in range(len(U8)):
        print(U8[i], U8[i] == at_u8(U8, i), I8[i], I8[i] == at_i8(I8, i))
    for i in range(len(I16)):
        print(I16[i], I16[i] == at_i16(I16, i))
    for i in range(len(U16)):
        print(
            U16[i],
            U16[i] == at_u16(U16, i),
            I32[i],
            I32[i] == at_i32(I32, i),
            U32[i],
            U32[i] == at_u32(U32, i),
        )
    for i in range(len(U64)):
        print(U64[i], U64[i] == at_u64(U64, i), U64[-1 - i])
    for i in range(len(F32)):
        print(F32[i], at_f32(F32, i), F32[i] == at_f32(F32, i))
    # by index and as a value
    print(BOTH[0], BOTH[-1], len(BOTH), total(BOTH), BOTH, sum(BOTH), sorted(BOTH), 2 in BOTH)
    print(BOTH == [3, 1, 2], BOTH[1:], BOTH.clone(), f"{BOTH}")
    var s = 0
    for x in BOTH:
        s = s * 10 + x
    print(s)
    # names like a table's
    print(
        by_param([1, 2, 3, 4]),
        by_local(),
        by_loop(),
        by_lambda(),
        Holder([5]).first(),
        SHADOWED[0],
    )
    # a table of another module, and one named like it
    print(tablemod.BITS[1], BITS[1], tablemod.bit(3), len(tablemod.BITS), len(BITS))
    # the index evaluated once, before the read
    print(INTS[bump(1)] + INTS[bump(-2)], calls)
    # the lists
    grow(CHANGED)
    print(CHANGED[3], len(CHANGED), CHANGED, leak(), HELD[2], len(HELD))
    print(F16[0], F16[1], at_f16(F16, 1), WORDS[1], MIXED[1], len(MIXED))
    GROWN.append(3)
    print(GROWN[2], len(GROWN))
    print(INTS[-7])
