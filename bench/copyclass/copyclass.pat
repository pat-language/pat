"""A small `@copy` class copied and mutated in a loop: a bowtie2-like
random generator (as a bowtie2 port has) whose state is copied, stepped
through `var self` methods and a `var` parameter, and copied back, each
iteration. Prints the mixed bits and the time in milliseconds.

Run it compiled (`patc --release copyclass.pat`; `./copyclass [n]`,
300,000,000 iterations by default).
"""

from std.args import argv
from std.time import perf_counter

@copy
class Rng:
    """The generator's state.

    last: the last value of the recurrence.
    off: the next bit next_bool reads from it.
    draws: the values drawn.
    """
    last: uint32
    off: int
    draws: uint64

    def step(var self) -> uint32:
        """The recurrence's next value (a = 1664525, c = 1013904223).

        returns: the new value.
        """
        self.last = self.last.wrapping_mul(uint32(1664525)).wrapping_add(uint32(1013904223))
        self.draws = self.draws.wrapping_add(uint64(1))
        return self.last

    def next_bool(var self) -> bool:
        """One random bit, a new value when the last one's are used up.

        returns: the bit.
        """
        if self.off > 31:
            self.step()
            self.off = 0
        var b = (self.last >> uint32(self.off)) & uint32(1)
        self.off += 1
        return b == uint32(1)

def mix(r: var Rng) -> uint32:
    """Two steps mixed.

    r: the generator, advanced.
    returns: the bits.
    """
    var hi = r.step() >> uint32(16)
    return hi ^ r.step()

def main():
    """Copy, step and copy back n times."""
    var n = 300000000
    if len(argv()) > 0:
        n = int(argv()[0])
    var t0 = perf_counter()
    var r = Rng(uint32(7), 32, uint64(0))
    var acc = uint32(0)
    for i in range(n):
        var c = r
        acc = acc ^ mix(c)
        if c.next_bool():
            acc = acc.wrapping_add(uint32(1))
        r = c
    var ms = int((perf_counter() - t0) * 1000.0)
    print(acc, r.draws, r.off)
    print(f"{ms} ms")
