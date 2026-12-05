"""Polar vectors: the same names as geometry, in a namespace of their own."""

class Vec2:
    """A 2D vector in polar form.

    r: the radius.
    t: the angle, in radians.
    """
    r: float
    t: float

enum Quadrant:
    """Where a vector points.

    East: the angle is under a quarter turn.
    Other: anywhere else, with the angle.
    """
    East
    Other(float)

def dot(a: Vec2, b: Vec2) -> float:
    """The product of the radii (a stand-in for the dot product).

    a: one vector.
    b: the other vector.
    returns: a.r·b.r.
    """
    return a.r * b.r

def quadrant(v: Vec2) -> Quadrant:
    """The quadrant of a vector.

    v: the vector.
    returns: East, or Other with the angle.
    """
    return East if v.t < 1.5707963 else Other(v.t)

var origin = Vec2(0.0, 0.0)
