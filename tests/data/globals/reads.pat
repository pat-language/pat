"""Module-level bindings read from functions, methods, lambdas and nested
functions; the `var` ones changed; names of the same kind shadowing them."""

TABLE = [3, 1, 2]
ROWS = [[1, 2], [3]]
NAMES = {"a": 1, "b": 2}
SCALE = 10
GREETING = "hi"
BOX = Box(1, [4, 5])
var COUNT = 0
var LOG: list[str] = []

class Box:
    """A box of numbers.

    n: a count.
    items: the numbers.
    """
    n: int
    items: list[int]

    def total(self) -> int:
        """The sum of the items and the module's table.

        returns: the sum.
        """
        var s = self.n
        for x in TABLE:
            s += x
        for x in self.items:
            s += x
        return s

def first(xs: list[list[int]]) -> ref list[int]:
    """The first row.

    xs: rows.
    returns: a borrow of the first.
    """
    return xs[0]

def table() -> ref list[int]:
    """The module's table, borrowed.

    returns: a borrow of it.
    """
    return TABLE

def length(xs: list[int]) -> int:
    """A list's length.

    xs: a list.
    returns: its length.
    """
    return len(xs)

def note(s: str):
    """Log a line and count it (the `var` bindings change).

    s: the line.
    """
    COUNT += 1
    LOG.append(s)

def reads() -> int:
    """Read the module's bindings every way.

    returns: a checksum.
    """
    var s = 0
    for x in TABLE:
        s += x * SCALE
    for r in ROWS:
        s += len(r)
    s += len(TABLE) + TABLE[0] + ROWS[1][0] + NAMES["b"] + BOX.n + len(BOX.items)
    s += length(TABLE) + length(ROWS[0]) + length(first(ROWS)) + length(table())
    u = TABLE
    row = ROWS[0]
    s += u[2] + row[1]
    var c = TABLE.clone()
    c.append(7)
    c.sort()
    var r0 = ROWS[0].clone()
    r0.append(9)
    s += c[0] + r0[2] + BOX.total()
    if TABLE == [3, 1, 2] and "a" in NAMES and GREETING == "hi":
        s += 1000
    print(f"{TABLE} {ROWS} {GREETING}! {sorted(TABLE)} {TABLE[1:]} {c} {r0}")
    return s

def lambdas() -> int:
    """Lambdas and a nested function reading the module's bindings.

    returns: a checksum.
    """
    g = lambda: TABLE[1] * SCALE
    k = lambda: len(ROWS)

    def inner(i: int) -> int:
        """A row's length.

        i: the row.
        returns: its length.
        """
        return len(ROWS[i]) + TABLE[i]
    return g() + k() + inner(0) + sum(sorted(TABLE, key = lambda x: -x))

def shadows(TABLE: list[int]) -> str:
    """Names of the module's bindings, bound again in a function.

    TABLE: a parameter of the same name.
    returns: what each held.
    """
    var mine = TABLE.clone()
    mine.append(0)
    var ROWS = [[9]]
    ROWS.append([8])
    var out = f"{mine} {ROWS}"
    for var SCALE in [1, 2]:
        SCALE += 1
        out += f" {SCALE}"
    match Some(4):
        case Some(NAMES):
            out += f" {NAMES}"
        case None:
            pass
    h = lambda GREETING: GREETING * 2
    out += f" {h(3)} {[BOX for BOX in [5, 6]]}"
    return out

def copy_out() -> list[int]:
    """The module's table, copied.

    returns: a copy the caller owns.
    """
    return TABLE.clone()

def main():
    """Run."""
    print(reads())
    print(lambdas())
    print(shadows([1]))
    var t = copy_out()
    t.append(4)
    note("one")
    note("two")
    print(t, TABLE, ROWS, NAMES, SCALE, GREETING, BOX.items, COUNT, LOG)
