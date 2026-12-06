# Shows: generators (`-> Iterator[T]` with yield), consuming them with for, list() and a named var generator's next().
"""Wrap the text on stdin to the width given on its first line, then number the lines that start with a prime."""

def words(lines: list[str]) -> Iterator[str]:
    """The words of the lines, in order.

    lines: the text lines.
    returns: each non-empty space-separated word.
    """
    for line in lines:
        for w in line.split(" "):
            if w != "":
                yield w

def wrap(lines: list[str], width: int) -> Iterator[str]:
    """Greedy word wrap.

    lines: the text lines.
    width: the longest line wanted (a longer word gets a line of its own).
    returns: each output line.
    """
    var current = ""
    for w in words(lines):
        if current == "":
            current = w
        elif len(current) + 1 + len(w) <= width:
            current = current + " " + w
        else:
            yield current
            current = w
    if current != "":
        yield current

def primes() -> Iterator[int]:
    """The primes, without end.

    returns: 2, 3, 5, 7, ...
    """
    var found: list[int] = []
    var n = 2
    while true:
        if all([n % p != 0 for p in found]):
            found.append(n)
            yield n
        n += 1

def main() throws IoError:
    """Wrap the text and print it with line numbers.

    throws IoError: stdin cannot be read.
    """
    lines = open("/dev/stdin", "r")?.lines()?
    width = lines[0].trim().parse_int().expect("first line: the width")
    out = list(wrap(lines[1:], width))
    var ps = primes()
    var next_prime = ps.next().unwrap()
    for i, line in enumerate(out, 1):
        mark = "*" if i == next_prime else " "
        if i == next_prime:
            next_prime = ps.next().unwrap()
        print(f"{i:>2}{mark} {line}")
    print(f"{len(out)} lines, longest {max([len(l) for l in out])}")
