"""A method named `drop` that is not the destructor."""

class S:
    """Entries.

    cur: the entries.
    """
    cur: dict[str, str] = {}

    def drop(var self, key: str):
        """Remove an entry.

        key: its key.
        """
        self.cur.remove(key)

class T:
    """A value with a destructor.

    n: its number.
    """
    n: int

    def drop(own self):
        """Say it goes."""
        print("drop", self.n)

class U:
    """A `drop` that borrows its receiver and takes a number.

    n: its number.
    """
    n: int

    def drop(self, k: int) -> int:
        """Not a destructor.

        k: added to the number.
        returns: the sum.
        """
        return self.n + k

def main():
    """Run."""
    var s = S()
    s.cur["a"] = "1"
    s.cur["b"] = "2"
    s.drop("a")
    print("made", len(s.cur))
    var t = T(1)
    var u = U(2)
    print("u", u.drop(0))
    print("end")
