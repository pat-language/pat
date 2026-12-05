"""Top-level constants written as a numeric conversion of a literal,
after a top-level call: each reads its value in every mode
(spec/modules.md, Namespaces), and the fixed-width `var` globals keep
their changes."""

def show() -> str:
    """The constants, as text.

    returns: the text.
    """
    return f"{NEG_ZERO} {MINUS} {HALF} {THREE} {SEVEN} {TOP} {LOW} {TENTH} {COUNT} {SCALE}"

def bump():
    """Change the fixed-width `var` globals."""
    COUNT += uint64(1)
    SCALE *= float32(2)

N = len([1, 2, 3])
NEG_ZERO = uint64(0x8000000000000000)
MINUS = int32(-1)
HALF = float32(1.5)
THREE = float(3)
SEVEN = int(7)
TOP = uint8(255)
LOW = int8(-128)
TENTH = float32(0.1)
var COUNT = uint64(0xffffffff)
var SCALE = float32(0.25)

def main():
    """Print the constants, change the `var` ones, print again."""
    print(N, show())
    print(
        NEG_ZERO >> uint64(63),
        MINUS + int32(2),
        HALF * float32(2),
        THREE / 2.0,
        SEVEN * 6,
        TOP,
        LOW + int8(1),
    )
    bump()
    bump()
    print(show())
