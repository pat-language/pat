"""A panic unwinds: `drop` runs for every owned value in scope before the
panic is reported (fixed bug: the compiled modes ran no drop). Every
mode prints the drop, then the same panic, and fails."""

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("drop", self.key)

def held() -> int:
    """Hold an owned value, then panic.

    returns: never.
    """
    y = Item(1)
    var xs: list[int] = []
    print("before the panic")
    return xs[3]

def main():
    """Run."""
    held()
