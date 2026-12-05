"""Enums by layout: user enums, Option and Result passed, returned,

rebound and matched, as a tag and payload words; tuples of scalars as
their fields (no box in the compiled modes).
"""

enum Shape:
    """A shape.

    Circle: a circle, by radius.
    Rect: a rectangle, by width and height.
    Label: a named mark, by name and weight.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Label(str, int)
    Empty

def make(i: int) -> Shape:
    """A shape chosen by a number.

    i: the number.
    returns: a circle, a rectangle, a label or nothing.
    """
    if i % 4 == 0:
        return Circle(float(i))
    if i % 4 == 1:
        return Rect(float(i), 2.0)
    if i % 4 == 2:
        return Label("mark", i)
    return Empty

def area(s: Shape) -> float:
    """The area of a shape (a label weighs its weight).

    s: the shape.
    returns: its area.
    """
    match s:
        case Circle(r):
            return 3.0 * r * r
        case Rect(w, h):
            return w * h
        case Label(name, weight):
            return float(len(name) + weight)
        case Empty:
            return 0.0

def find(xs: list[int], x: int) -> Option[int]:
    """The first position of a value.

    xs: the values.
    x: the value looked for.
    returns: its position, or None.
    """
    for i in range(len(xs)):
        if xs[i] == x:
            return Some(i)
    return None

def name_of(names: dict[int, str], k: int) -> Option[str]:
    """A name by key.

    names: the table.
    k: the key.
    returns: the name, or None.
    """
    return names.get(k)

def parse(s: str) -> Result[int, str]:
    """The length of a non-empty word.

    s: the word.
    returns: its length, or an error message.
    """
    if s == "":
        return Err("empty")
    return Ok(len(s))

def first_or(o: Option[int], d: int) -> int:
    """An Option's value, or a default.

    o: the Option.
    d: the default.
    returns: the value or d.
    """
    return o.unwrap_or(d)

def bounds(xs: list[int]) -> tuple[int, int]:
    """The least and the greatest of a list.

    xs: the values (at least one).
    returns: (least, greatest).
    """
    var lo = xs[0]
    var hi = xs[0]
    for x in xs:
        if x < lo:
            lo = x
        if x > hi:
            hi = x
    return (lo, hi)

def spread(b: tuple[int, int], scale: float) -> tuple[float, bool]:
    """The width of bounds, scaled, and whether it is wide.

    b: (least, greatest).
    scale: the factor.
    returns: (the scaled width, whether it exceeds 2).
    """
    var w = float(b[1] - b[0]) * scale
    return (w, w > 2.0)

def main():
    """Run."""
    var total = 0.0
    var last: Shape = Empty
    for i in range(1000):
        s = make(i)
        total += area(s)
        last = s
    print(total, area(last))
    xs = [3, 1, 4, 1, 5]
    var hits = 0
    for x in [1, 5, 9]:
        match find(xs, x):
            case Some(p):
                hits += p
            case None:
                hits += 100
    print(hits, first_or(find(xs, 4), -1), first_or(find(xs, 7), -1))
    names: dict[int, str] = {1: "one", 2: "two"}
    var cur: Option[str] = None
    var found = 0
    for k in [1, 2, 3]:
        cur = name_of(names, k)
        if cur.is_some():
            found += len(cur.unwrap_or(""))
    print(found, cur.is_none())
    var oks = 0
    for w in ["", "ab", "abc"]:
        match parse(w):
            case Ok(n):
                oks += n
            case Err(e):
                print("error:", e)
    print(oks)
    var widths = 0.0
    var wide = 0
    for i in range(1000):
        var b = bounds([i % 7, 3, i % 5])
        var sp = spread(b, 0.5)
        widths += sp[0]
        if sp[1]:
            wide += 1
    print(widths, wide)
