"""An exponent or a shift count past 32 bits is taken whole: 0, 1 and -1
raised to it stay in range, and a shift by it is an overflow."""


def main():
    """Print the powers, then shift."""
    var big = 4294967296
    print(1 ** big, 0 ** big, (-1) ** big, (-1) ** (big + 1))
    print(1 << big)
