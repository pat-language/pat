"""`x = ...` in a function assigns the module's `x`, wherever it is bound."""

from std.ptr import alloc

def early():
    """Above the bindings."""
    late = 11
    words = ["early"]
    late += 1

def twice() -> int:
    """Two assignments, a change of the new value, an element and a field.

    returns: the length read back.
    """
    words = ["a"]
    words = ["b", "c"]
    words.append("d")
    words[0] = "B"
    where = Point(1, 2)
    where.x = 40
    where.x += 2
    return len(words)

class Point:
    """A point.

    x: across.
    y: up.
    """
    x: int
    y: int

    def mark(self):
        """Assign from a method."""
        late = self.x
        words = [f"m{self.y}"]

var late = 1
var words = ["w"]
var where = Point(0, 0)
var ratio = 0.5
var table: dict[str, int] = {}
var on_change: fn(int) -> int = lambda n: n + late

def nested() -> int:
    """A nested function assigns and reads the module's.

    returns: what the nested one read.
    """
    def put(n: int) -> int:
        """Set.

        n: the value.
        returns: the value read back.
        """
        late = n
        late += 1
        words.append(f"n{n}")
        return late

    def look() -> int:
        """Ten times.

        returns: it.
        """
        return late * 10
    late = 5
    first = look()
    late = 6
    return first + look() + put(100)

def tuples():
    """Several targets."""
    late, ratio = 21, 2.5
    (late, b), words = (late + 1, 3), ["t"]
    print(b)

def hides(late: int) -> int:
    """The function's own names.

    late: a parameter.
    returns: a sum.
    """
    var total = late
    for ratio in [1, 2]:
        total += ratio
    for words, x in enumerate([5, 6]):
        total += words * x
    if total > 0:
        var where = 7
        where = 8
        total += where
    where = Point(total, 0)
    match Some(3):
        case Some(table):
            total += table
        case None:
            pass
    total += sum([ratio for ratio in [10, 20]])
    return total

def annotated() -> int:
    """An annotated local.

    returns: it.
    """
    late: int = 77
    return late

def fresh():
    """A new dict, a new function."""
    table = {}
    table["k"] = 1
    table["k"] += 1
    on_change = lambda n: n * 2

def steps(n: int) -> Iterator[int]:
    """A generator assigning as it goes.

    n: how many.
    returns: numbers.
    """
    for i in range(n):
        late = i * 100
        yield i

def handled():
    """From the blocks of a try."""
    try:
        late = 1
        raise ValueError("no")
    except ValueError as e:
        late += 10
        words = [str(e)]
    finally:
        late += 100

if late == 1:
    def within():
        """Within an if."""
        late = 300
    within()
    print("within", late)

look = lambda: late
late = 2
print("look", look())

def main():
    """Run."""
    early()
    print(late, words)
    print(twice(), words, where)
    where.mark()
    print(late, words)
    print(nested(), late, words)
    tuples()
    print(late, ratio, words)
    print(hides(1), late, ratio, words, where, table)
    print(annotated(), late)
    print(on_change(1))
    fresh()
    print(table, on_change(4))
    for i in steps(3):
        print(i, late)
    handled()
    print(late, words)
