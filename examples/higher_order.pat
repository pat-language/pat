"""higher_order.pat — functions as values, called by type.

Lambdas and named functions passed, stored and called; the list
methods `map`, `filter` and `fold`, and the `Option` and `Result`
combinators, over scalars, strings, tuples and options; a lambda that
captures; a function value that raises.
"""

def square(x: int) -> int:
    """A square.

    x: the number.
    returns: x times x.
    """
    return x * x

def positive(x: int) -> int throws ValueError:
    """A positive number.

    x: the number.
    returns: x.
    throws ValueError: x is not positive.
    """
    if x <= 0:
        raise ValueError(f"{x} is not positive")
    return x

def compose(f: fn(int) -> int, g: fn(int) -> int, x: int) -> int:
    """f after g.

    f: the outer function.
    g: the inner function.
    x: the argument.
    returns: f(g(x)).
    """
    return f(g(x))

def count_where(xs: list[str], keep: fn(str) -> bool) -> int:
    """How many strings a test keeps.

    xs: the strings.
    keep: the test.
    returns: the count.
    """
    return xs.filter(keep).fold(0, lambda n, s: n + 1)

def main():
    """Every form."""
    var xs = [3, 1, 4, 1, 5, 9, 2, 6]
    print(xs.map(square), xs.map(lambda x: x * 0.5))
    print(xs.filter(lambda x: x % 2 == 0), xs.fold(0, lambda a, x: a + x))
    var offset = 10
    var shift = lambda x: x + offset
    print(xs.map(shift), compose(square, shift, 2), compose(shift, square, 2))
    var words = ["fig", "apple", "kiwi", "banana"]
    print(words.map(lambda w: w.len()), words.map(lambda w: w + "!"))
    print(count_where(words, lambda w: w.len() > 3))
    var pairs = xs.map(lambda x: (x, x * x))
    print(pairs.filter(lambda p: p[1] > 10))
    print(words.fold("", lambda acc, w: acc + w[0]))
    var maybe: Option[int] = Some(7)
    var empty: Option[int] = None
    print(maybe.map(lambda x: x * 3), empty.map(lambda x: x * 3))
    print(
        maybe.and_then(lambda x: Some(f"{x}!")),
        empty.or_else(lambda: 42),
        maybe.or_else(lambda: 0),
    )
    var ok: Result[int, str] = Ok(5)
    var bad: Result[int, str] = Err("no")
    print(ok.map(lambda x: x + 1), bad.map(lambda x: x + 1))
    print(bad.map_err(lambda e: e + "pe"), ok.and_then(lambda x: Ok(x * 10)))
    var fs = [square, shift]
    print(fs.map(lambda f: f(3)))
    var check = positive
    try:
        print(check(4))
        print(check(-2))
    except ValueError as e:
        print("caught:", e.message())
    var total = 0
    for i in range(1000):
        total += shift(i)
    print(total)
