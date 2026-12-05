"""iterators.pat — the iterator protocol.

A class or enum with `next(var self) -> Option[T]` is iterable: `for`
calls `next()` once a pass and stops at None. `Iterable[T]` takes it as
it takes a list, a set or a range. Files and gzip files are iterators
of their lines, read one at a time.
"""

from std.gzip import GzFile, gz_open
from std.fs import File, open, remove

class Countdown:
    """The numbers from a start down to 1.

    left: the next number, 0 when done.
    """
    left: int

    def next(var self) -> Option[int]:
        """The next number.

        returns: it, None after 1.
        """
        if self.left == 0:
            return None
        self.left -= 1
        return Some(self.left + 1)

class Pairs:
    """Consecutive pairs of a list.

    xs: the list.
    at: the first element of the next pair.
    """
    xs: list[str]
    at: int

    def next(var self) -> Option[(str, str)]:
        """The next pair.

        returns: it, None at the end.
        """
        if self.at + 1 >= len(self.xs):
            return None
        self.at += 1
        return Some((self.xs[self.at - 1].clone(), self.xs[self.at].clone()))

def total(xs: Iterable[int]) -> int:
    """Sum.

    xs: the values.
    returns: the sum.
    """
    var t = 0
    for x in xs:
        t += x
    return t

def first_long(lines: Iterable[str], n: int) -> str:
    """The first line longer than n characters.

    lines: the lines.
    n: the length to exceed.
    returns: the line, "" when none is.
    """
    for line in lines:
        if len(line) > n:
            return line
    return ""

def has(xs: Iterable[int], v: int) -> bool:
    """Whether v is among xs (an iterator is advanced past it).

    xs: the values.
    v: the value.
    returns: whether.
    """
    return v in xs

def main() throws IoError:
    """Run.

    throws IoError: a file could not be written or read.
    """
    var c = Countdown(3)
    for k in c:
        print("count", k)
    print(c.next())
    print(total(Countdown(4)), total([1, 2, 3]), total(range(5)))
    for a, b in Pairs(["x", "y", "z"], 0):
        print(a + b)
    var skipped = 0
    for k in Countdown(6):
        if k % 2 == 0:
            skipped += 1
            continue
        if k == 1:
            break
        print("odd", k)
    print("skipped", skipped)

    var f = open("iterators_example.txt", "w")?
    f.write("alpha\nbe\ngamma delta\n\nlast")?
    f.close()
    var r: File = open("iterators_example.txt", "r")?
    var n = 0
    for line in r:
        n += 1
        print(n, f"[{line}]")
    r.close()
    var r2 = open("iterators_example.txt", "r")?
    print(r2.read_line()?)
    print(first_long(r2, 4))
    for line in r2:
        print("rest", line)
    r2.close()

    var z = gz_open("iterators_example.txt.gz", "w")?
    for i in range(3):
        z.write(f"line {i}\n")?
    z.close()
    var g: GzFile = gz_open("iterators_example.txt.gz", "r")?
    for line in g:
        print("gz", line)
    g.close()
    remove("iterators_example.txt")?
    remove("iterators_example.txt.gz")?
    print(list(Countdown(3)), len(set(Countdown(4))))
    print(has(Countdown(5), 2), has(Countdown(5), 7), [k * 10 for k in Countdown(3)])
