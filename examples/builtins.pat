"""Python's builtins: abs, min, max, sum, round, sorted, any, all,
enumerate and zip; flush and stdin."""

def size(s: str) -> int:
    """A word's length.

    s: the word.
    returns: its length.
    """
    return s.len()

def main():
    """Each builtin in its forms."""
    print(abs(-3), abs(2.5), abs(-0.0), abs(float32(-1.5)))
    print(min(3, 2), max(3, 2), min("b", "a"), max(1.5, 2.0, 0.5), min(4, 2, 8, 1))
    print(min([3, 1, 2]), max(["x", "a"]), min(range(5, 9)), max([2.5, 7.0, -1.0]))
    var empty: list[int] = []
    print(min(empty, default = -1), max([4, 9], default = 0))
    var words = ["bb", "a", "ccc", "dd"]
    print(min(words, key = size), max(words, key = size), max("b", "aaa", key = size))
    var no_floats: list[float] = []
    print(
        sum([1, 2, 3]),
        sum([0.5, 0.25]),
        sum(no_floats),
        sum(empty),
        sum([1, 2], 10),
        sum(range(101)),
    )
    print(
        any([false, true]),
        all([true, false]),
        any(empty.map(lambda x: x > 0)),
        all([x > 0 for x in [1, 2]]),
    )
    print(sorted([3, 1, 2]), sorted(["b", "c", "a"], reverse = true), sorted(words, key = size))
    print(sorted(words, key = size, reverse = true), words)
    # ties to even, on the exact value (2.675 is a little under)
    print(round(2.5), round(3.5), round(-2.5), round(2.675, 2), round(0.125, 2), round(1250.0, -2))
    print(round(2.71828, 3), round(-1.5), round(0.5), round(123.456, -1), round(1.005, 2))
    for i, w in enumerate(words):
        if i == 1:
            continue
        print(i, w)
    for i, w in enumerate(words, start = 10):
        print(i, w)
    print(enumerate(["x", "y"], 1))
    for n, w in zip([1, 2, 3], words):
        print(n, w)
    print(zip(words, [1.5, 2.5, 3.5], [true, false, true]))
    # what print wrote reaches standard output now
    flush()
    print("flushed")
    # standard input's lines to its end (the sweep gives none)
    var lines = 0
    for line in stdin():
        lines += 1
    print("lines on stdin:", lines)
