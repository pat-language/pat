"""Booleans compare for equality; an order between them is a TypeError
(fixed bug: the compiled modes said `false < true` was true, the
interpreter panicked). Every mode prints the equality, then the same
panic, and fails."""

def main():
    """Run."""
    print(false == true, false != true, true == true)
    print(false < true)
