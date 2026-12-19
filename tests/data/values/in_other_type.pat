"""`x in c` in a generic instanced with an item of another type than the
container's elements: false (a dict is not a `true`), but an int among
floats, which compares as a number; a tuple is searched field by field."""

def has[T, U](x: T, xs: U) -> bool:
    """Is x in xs?

    x: the item.
    xs: the container.
    returns: whether xs holds x.
    """
    return x in xs

def main():
    """Searches across types."""
    var d = {1: 2}
    print(
        has(d, [true]),
        has(d, [false]),
        has(5, [true]),
        has("x", [true]),
        has(1, [true]),
        has(0, [false]),
    )
    print(has(d, {true}), has(d, {true: 1}), has(1, {true}), has(1, {true: 0}))
    print(has(1, [1.0]), has(1, {1.0}), has(1, {1.0: 2}), has(2, [1.0]))
    print(has(true, [true]), has(d, [d.clone()]), has('a', ['a']), has("a", ["a"]))
    print(
        has(1, (1, 2)),
        has(1, (true, false)),
        has(2, (1, "a")),
        has("a", (1, "a")),
        has(1.0, (2, 1)),
        has(5, (1, 2)),
    )
