"""A `move lambda` captures by value (fixed bug: it was a parse error):
the captured name is moved into the closure, so the closure keeps it when
the scope lets go and the value is dropped with the closure. The four
modes print the same text, the expected one."""

class Item:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("drop", self.key)

def moved_out() -> int:
    """A moved item held by the closure; the closure goes at the end.

    returns: zero.
    """
    var y = Item(1)
    var f = move lambda: y.key
    print("call", f())
    print("end of moved_out")
    return 0

def main():
    """Run."""
    moved_out()
    print("moved_out returned")
