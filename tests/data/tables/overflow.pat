"""A table's index that overflows: the overflow's panic, before any
read."""

TABLE = [1, 2, 3]

def main():
    """Read at an index that overflows."""
    var big = 9223372036854775807
    print(TABLE[big - 9223372036854775806])
    print(TABLE[big + 1])
