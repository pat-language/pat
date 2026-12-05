"""A top-level call of `main` in a program importing std.random: the
std module's top-level bindings (RANDOM_PCG_MUL, ...) are bound before
the program's first statement runs (spec/modules.md, Imports)."""

from std.random import chacha8

def main():
    """Draw three numbers."""
    var r = chacha8(uint64(7))
    print(r.randrange(0, 100, 32), r.randrange(0, 100, 32), r.random() < 1.0)

main()
