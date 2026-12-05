"""Circles, built on the geometry module."""

from modules.geometry import Vec2

class Circle:
    """A circle.

    center: where it is.
    radius: how big it is.
    """
    center: Vec2
    radius: float

def area(c: Circle) -> float:
    """The area of a circle.

    c: the circle.
    returns: π r², with π rounded to 3.14.
    """
    return 3.14 * c.radius * c.radius

print("circle loaded")
