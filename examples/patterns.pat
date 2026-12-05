"""Pattern matching: match, cases, guards, destructuring."""

enum Shape:
    """A shape.

    Circle: a circle, by radius.
    Rect: a rectangle, by width and height.
    Empty: the degenerate shape with no area.
    """
    Circle(float)
    Rect(float, float)
    Empty

def describe(s: Shape) -> str:
    """Describe a shape by matching on it.

    s: the shape to describe.
    returns: a one-line description with the dimensions.
    """
    match s:
        case Circle(r):
            return f"circle of radius {r}"
        case Rect(w, h):
            return f"rect {w} x {h}"
        case Empty:
            return "empty"
        case _:
            return "unknown"

def classify(n: int) -> str:
    """Match with literal patterns and guards.

    n: the number to classify.
    returns: "zero", "small", "negative" or "big".
    """
    match n:
        case 0:
            return "zero"
        case 1:
            return "one"
        case x if x < 0:
            return "negative"
        case _:
            return "many"

def base_code(c: char) -> int:
    """Match with char literal patterns (a DNA base's 2-bit code).

    c: the base.
    returns: 0 to 3, or -1 for anything but A, C, G, T.
    """
    match c:
        case 'A':
            return 0
        case 'C':
            return 1
        case 'G':
            return 2
        case 'T':
            return 3
        case _:
            return -1

def lookup(d: dict[int, int], k: int) -> int:
    """An Option of a scalar: matched, tested, copied, captured.

    d: the table.
    k: the key looked up.
    returns: the value, or -1.
    """
    found = d.get(k)
    again = found
    if found.is_some():
        print("found", found.unwrap_or(0))
    match again:
        case Some(v):
            print("value", v)
        case None:
            print("missing")
    print(found)
    later = lambda: found
    print(later())
    return d.get(k).unwrap_or(-1)

def main():
    """Patterns in action."""
    print(describe(Circle(2.0)))
    print(describe(Rect(3.0, 4.0)))
    print(describe(Empty))
    print(classify(0))
    print(classify(-5))
    print(
        base_code('A'),
        base_code('G'),
        base_code('T'),
        base_code('N'),
        [base_code(c) for c in "ACGTX"],
    )
    print(classify(42))

    var opt = Some(42)
    match opt:
        case Some(v):
            print(v)
        case None:
            print("none")

    table: dict[int, int] = {1: 10}
    print(lookup(table, 1), lookup(table, 2))
    scores: dict[int, float] = {1: 1.5}
    s = scores.get(1)
    print(s.unwrap_or(0.0), s, scores.get(3).is_none())
    # an Option of a box: matched, tested, copied, captured
    names: dict[int, str] = {1: "one"}
    for key in [1, 2]:
        name = names.get(key)
        copy = name
        match copy:
            case Some(n):
                print("name", n)
            case None:
                print("no name")
        try:
            print(name, name.is_some(), name.unwrap_or("-"))
            raise ValueError("checked")
        except ValueError as e:
            print(e, names.get(key).unwrap_or("?"))
