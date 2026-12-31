"""Prints that wait for room while a task reads the input."""

def talks(n: int):
    """Print a lot.

    n: how many lines.
    """
    for i in range(n):
        print(f"{i} " + "x" * 200)

def echo() -> int:
    """Read the input.

    returns: the lines.
    """
    var n = 0
    for l in stdin():
        n += 1
        if n == 3:
            eprint("three")
    return n

def main():
    """Run."""
    var e = spawn echo()
    var ts = [spawn talks(2000) for i in range(3)]
    for var t in ts:
        t.join()
    eprint(e.join())
