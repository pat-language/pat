"""An `own` parameter is the callee's value: its mutating methods run,
and it may be assigned, with a field changed or a new value."""

from std.plot import Axes, Figure

class A:
    """A counter that says when it is dropped.

    n: the count.
    """
    n: int

    def bump(var self):
        """Count one more."""
        self.n += 1

    def drop(own self):
        """Say it."""
        print(f"drop {self.n}")

def grow(a: own A) -> A:
    """Bump a value given to it.

    a: the value.
    returns: it, bumped twice.
    """
    a.bump()
    a.bump()
    return a

def replace(a: own A) -> int:
    """Replace a value given to it by another.

    a: the value.
    returns: the new one's count.
    """
    a.n += 10
    a = A(100)
    return a.n

def extend(xs: own list[int]) -> list[int]:
    """Append to a list given to it.

    xs: the list.
    returns: it, one longer.
    """
    xs.append(len(xs))
    return xs

def draw(ax: own Axes) -> Axes:
    """Draw bars on axes given to it.

    ax: the axes.
    returns: them, drawn.
    """
    ax.bar(["a", "b"], [1.0, 2.0])
    return ax

def main():
    """Run each."""
    var a = grow(A(1))
    print(a.n)
    print(replace(A(5)))
    print(extend([7, 8]))
    var fig = Figure(300, 200)
    var grid = fig.subplots(1, 1)
    for row in move grid:
        for ax in move row:
            fig.attach(draw(move ax))
    print("drawn")
