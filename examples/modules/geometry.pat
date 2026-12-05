"""Geometry helpers: a point type, a dot product, a module-level origin."""

class Vec2:
    """A 2D vector.

    x: the horizontal component.
    y: the vertical component.
    """
    x: float
    y: float

    def len2(self) -> float:
        """The squared length.

        returns: x² + y².
        """
        return self.x * self.x + self.y * self.y

def dot(a: Vec2, b: Vec2) -> float:
    """The dot product.

    a: one vector.
    b: the other vector.
    returns: a·b.
    """
    return a.x * b.x + a.y * b.y

var origin = Vec2(0.0, 0.0)
print("geometry loaded")
