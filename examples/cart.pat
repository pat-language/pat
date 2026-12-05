"""Shopping cart demo."""

class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    @trait(Add)
    operator +(self: Vec2, other: Vec2) -> Vec2:
        """Add two vectors component-wise.

        other: the vector to add.
        returns: the component-wise sum.
        """
        return Vec2(self.x + other.x, self.y + other.y)

def total(prices: list[float]) -> float:
    """Sum a list of prices (shared borrow: read-only, free).

    prices: the prices to add up.
    returns: their sum.
    """
    var sum = 0.0
    for p in prices:
        sum += p
    return sum

def main():
    """Borrow, clone, move."""
    var cart = [19.99, 5.50, 42.00]
    print(total(cart))
    print(total(cart))

    view = cart
    # cart.append(9.99)     # ERROR: cart is borrowed by `view`
    print(total(view))

    var copy = cart.clone()
    copy.append(9.99)

    moved = move cart
    # print(cart)           # ERROR: cart was moved
