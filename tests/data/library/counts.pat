"""A library whose exported functions use its module-level bindings: a
number, a literal table, a list made at run time, an imported module's
globals, a value computed from them. `main` is the program's, not the
library's."""

from shelf import WORDS, log, note

LIMIT = 5
TABLE = [10, 20]
var counter = 0
var rate = 0.5
TOTAL = sum([len(w) for w in WORDS])
note("counts")
# long enough for a second thread's first call to arrive meanwhile
sleep(0.05)
print("counts")

export def bump() -> int:
    """Count a call.

    returns: the calls so far.
    """
    counter += 1
    return counter

export def bump_twice() -> int:
    """Count two calls, through the exported function.

    returns: the calls so far.
    """
    bump()
    return bump()

export def speed_up(x: float) -> float:
    """Change the rate.

    x: what to add.
    returns: the rate.
    """
    rate += x
    return rate

export def word_len(i: int) -> int:
    """The length of one of the imported module's words.

    i: which.
    returns: its length.
    """
    return len(WORDS[i])

export def table(i: int) -> int:
    """An element of a literal table, and a constant.

    i: which.
    returns: their sum.
    """
    return TABLE[i] + LIMIT

export def total() -> int:
    """The value computed from the imported list.

    returns: it.
    """
    return TOTAL

export def history() -> str:
    """The modules' initialisers, in the order they ran.

    returns: their names.
    """
    return " ".join(log)

def main():
    """The program's work."""
    print("main", bump())
