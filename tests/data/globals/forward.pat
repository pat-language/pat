"""Functions, a method, a lambda and a nested function read module-level
bindings bound below them (spec/modules.md, Namespaces)."""

def first() -> float:
    """The first coefficient.

    returns: it.
    """
    return COEFFS[0]

def scaled(x: float) -> float:
    """x times the scale, plus the offset.

    x: the value.
    returns: the result.
    """
    def inner(y: float) -> float:
        """The scaled value.

        y: the value.
        returns: it, scaled.
        """
        return y * float(SCALE) + OFFSET
    return inner(x)

def count() -> int:
    """Count a call in the `var` global.

    returns: the count so far.
    """
    CALLS += 1
    return CALLS

class Table:
    """A table of rows.

    rows: its row count.
    """
    rows: int

    def label(self) -> str:
        """The table's label.

        returns: the name and the rows.
        """
        var unit = UNITS["m"]
        return f"{NAME}:{self.rows}:{unit}"

COEFFS = [1.5, 2.5]
SCALE = len(COEFFS) + 1
OFFSET = 0.25
NAME = "coeffs"
UNITS = {"m": 100}
var CALLS = 0
ADD = lambda: first() + LAST

LAST = 10.0

def main():
    """Print what each reads."""
    print(first(), scaled(2.0), Table(3).label(), ADD())
    count()
    print(count(), CALLS)
