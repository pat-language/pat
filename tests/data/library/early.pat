"""An exported function that shows a value of each kind the runtime keeps
ready: a small int, a char, a bool, none and the prelude's variants."""

class Seen:
    """What was seen.

    n: a number.
    """
    n: int

    def drop(own self):
        """Say so."""
        print("drop", self.n)

export def probe(n: int) -> int:
    """Show the values.

    n: a number.
    returns: one more.
    """
    var some: list[Option[int]] = [Some(n), None]
    var results: list[Result[int, str]] = [Ok(n), Err("no")]
    var s = Seen(n)
    print(
        [str(n), str('c'), str(true), str(none)],
        some,
        results,
        some[1].is_none(),
        (n, 'c', n > 3),
    )
    return n + 1

def main():
    """Show them once more."""
    print("main", probe(7))
