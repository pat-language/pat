"""Match expressions: the value of the first arm that matches.

`match subject:` then one `case pattern [if guard]: value` a line —
scalars, strings, enums and tuples as patterns and as values, guards,
bindings, nesting, an arm's value used at once.
"""

enum Shape:
    """A shape.

    Circle: a circle, by radius.
    Rect: a rectangle, by width and height.
    Empty: nothing.
    """
    Circle(float)
    Rect(float, float)
    Empty

def base_code(c: char) -> int:
    """A DNA base's 2-bit code.

    c: the base.
    returns: 0 to 3, or -1 for anything else.
    """
    b = match c:
        case 'A': 0
        case 'C': 1
        case 'G': 2
        case 'T': 3
        case _: -1
    return b

def area(s: Shape) -> float:
    """A shape's area.

    s: the shape.
    returns: the area.
    """
    return match s:
        case Circle(r): 3.0 * r * r
        case Rect(w, h): w * h
        case Empty: 0.0

def sign(n: int) -> str:
    """A number's sign, by guards.

    n: the number.
    returns: "negative", "zero" or "positive".
    """
    return match n:
        case k if k < 0: "negative"
        case 0: "zero"
        case _: "positive"

def describe(o: Option[int]) -> str:
    """An option, nested matches inside an f-string.

    o: the option.
    returns: a word for it.
    """
    word = match o:
        case Some(v): f"some {v}"
        case None: "none"
    return word

def main():
    """Every form."""
    var codes: list[int] = []
    for c in "ACGTN":
        codes.append(base_code(c))
    print(codes)
    print(area(Circle(1.0)), area(Rect(2.0, 3.0)), area(Empty))
    print(sign(-4), sign(0), sign(9))
    print(describe(Some(3)), describe(None))
    var pair = (2, "two")
    named = match pair:
        case (1, s): "one " + s
        case (n, s): str(n) + " " + s
    print(named)
    kind = match "fig":
        case "apple": 1
        case "fig": 2
        case _: 3
    next: Option[int] = match kind:
        case 2: Some(20)
        case _: None
    print(kind, next)
    shape = match kind:
        case 1: Circle(1.0)
        case _: Rect(1.0, 4.0)
    print(area(shape))
    var total = 0
    for i in range(6):
        total += match i % 3:
            case 0: 10
            case 1: 1
            case _: 0
    print(total)
