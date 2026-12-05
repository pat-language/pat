"""a test on list"""

def sum(l: list[int]) -> int:
    """Sum a list.

    l: a list of integer
    returns: the sum of the list items.
    """
    var s = 0
    for i in l:
        s += i
    return s

def extend(l1: var list[int], l2: list[int]):
    """Extend a list with another list.

    l1: a list of integer that will be extended
    l2: a list of integer to extend with
    """
    for i in l2:
        l1.append(i)

def main():
    """Launch the test"""
    var l = list(range(1_000_000))
    print(sum(l))
    l2 = list(range(1_000_000, 2_000_000))
    extend(l, l2)
    print(sum(l2), sum(l))
