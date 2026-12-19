"""`in` and `not in` with a char on the left, and the other containers
`in` searches."""

from std.sync import Arc

class Below:
    """A container by its own `contains`.

    n: the bound.
    """
    n: int

    def contains(self, item: int) -> bool:
        """Is the item below the bound?

        item: the item.
        returns: whether it is.
        """
        return item < self.n

def count(n: int) -> Iterator[int]:
    """0 to n - 1.

    n: the count.
    returns: the numbers.
    """
    var i = 0
    while i < n:
        yield i
        i += 1

def main():
    """Print the searches."""
    var digits = 0
    for ch in "8a0 é":
        if ch in "0123456789":
            digits += 1
        print(ch in "0123456789", ch not in "0123456789", ch in "café", ch not in "")
    print(digits)
    print('é' in "café", 'e' in "café", '\n' in "a\nb", 'x' not in "abc")
    print('a' in ['a', 'b'], 'c' in ['a', 'b'])
    var s: set[char] = {'a', 'b'}
    var d: dict[char, int] = {'a': 1}
    print('a' in s, 'z' in s, 'a' in d, 'q' not in d)
    print('b' in ('a', 'b'), 3 not in (1, 2), "ab" in "cabd")
    var x = 1
    print(x in [1.0, 2.0], x in (3.0, 4.0), 3 in range(5))
    var b = Below(3)
    print(2 in b, 5 in b, 2 not in b, 5 not in b)
    print(3 in count(5), 7 in count(5), 7 not in count(5))
    print(2 in Arc([1, 2, 3]), 'b' in Arc("abc"))
