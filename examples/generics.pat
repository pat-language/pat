"""Generics: type parameters, bounds, and inference."""

class Pair[A, B]:
    """A pair of values of different types.

    first: the left value.
    second: the right value.
    """
    first: A
    second: B

def identity[T](x: own T) -> T:
    """Return the value unchanged.

    x: any value, taken by ownership.
    returns: the same value, given back.
    """
    return x

def show[T: Display](x: T):
    """Print any Display value.

    x: the value to print; its type must be printable.
    """
    print(x)

def apply_twice[T](x: own T, f: fn(T) -> T) -> T:
    """A function applied twice.

    x: the start.
    f: the function.
    returns: f(f(x)).
    """
    return f(f(x))

def scaled[T: Mul + Copy](xs: list[T], k: T) -> list[T]:
    """Each value times k (a comprehension inside a generic function).

    xs: the values.
    k: the factor.
    returns: the products, in order.
    """
    return [x * k for x in xs]

def main():
    """Constructors infer their type arguments."""
    var p = Pair(1, "one")
    print(p.first, p.second)

    var xs = [1, 2, 3]  # the literal form
    var ys: list[int] = []  # empty list: the annotation pins the element type
    print(len(xs), len(ys))

    print(identity(42))
    print(identity("hello"))
    print(apply_twice(5, lambda n: n * 3), apply_twice("ab", lambda t: t + "!"))
    print(scaled([1, 2, 3], 10), scaled([0.5], 4.0))
