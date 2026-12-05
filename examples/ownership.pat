"""Ownership and borrowing, demonstrated."""

from std.fs import open

def total(prices: list[float]) -> float:
    """Sum a list of prices (shared borrow: read-only, free).

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0.0
    for p in prices:
        sum += p
    return sum

def main() throws IoError:
    """Borrow, clone, move — the three ways to share a value.

    throws IoError: the cart file cannot be written.
    """
    var cart = [19.99, 5.50, 42.00]

    # shared borrow: read-only alias, zero cost
    view = cart
    print(total(view))
    print(total(cart))  # cart is still usable

    # clone: independent owned copy
    var copy = cart.clone()
    copy.append(9.99)
    print(total(copy))

    # move: ownership transfer, cart is dead after this
    moved = move cart
    print(total(moved))
    # print(cart)        # ERROR: cart was moved

    # moving elements out: `for` over a moved list owns each element,
    # `extend` takes a list's elements
    var baskets = [[1.5, 2.5], [3.0]]
    var all: list[float] = []
    for b in move baskets:
        all.extend(move b)
    var more = [4.0]
    all.extend(move more)
    print(all, total(all))
    # take: the value out of an Option, None left in its place
    var slots: list[Option[list[float]]] = [None, None]
    slots[1] = Some(move all)
    var got = slots[1].take()
    print(got, slots)

    # with: deterministic drop at end of block, even on exception
    with var f = open("cart.txt", "w"):
        f.write("hello")
