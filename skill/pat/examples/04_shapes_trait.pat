# Shows: a trait, classes implementing it with @trait, generic functions with a bound, @clone and sorted by key.
"""Read shapes from stdin (`circle R` or `rect W H`), print each group sorted by area, and the totals."""

trait Shape:
    """A plane figure."""
    def area(self) -> float
    def label(self) -> str

@clone
class Circle:
    """A circle.

    r: the radius.
    """
    r: float

    @trait(Shape)
    def area(self) -> float:
        """The area.

        returns: pi r squared.
        """
        return pi * self.r * self.r

    @trait(Shape)
    def label(self) -> str:
        """A short description.

        returns: `circle(r)`.
        """
        return f"circle({self.r:g})"

@clone
class Rect:
    """An axis-aligned rectangle.

    w: the width.
    h: the height.
    """
    w: float
    h: float

    @trait(Shape)
    def area(self) -> float:
        """The area.

        returns: w times h.
        """
        return self.w * self.h

    @trait(Shape)
    def label(self) -> str:
        """A short description.

        returns: `rect(w x h)`.
        """
        return f"rect({self.w:g} x {self.h:g})"

def report[T: Shape + Clone](title: str, shapes: list[T]) -> float:
    """Print the shapes from the smallest area up, and return their total area.

    title: the heading line.
    shapes: the shapes, of one type.
    returns: the sum of their areas.
    """
    print(f"{title} ({len(shapes)})")
    var total = 0.0
    for s in sorted(shapes, key = lambda s: s.area()):
        print(f"  {s.label():<16} {s.area():>9.3f}")
        total += s.area()
    return total

def main() throws IoError:
    """Parse the shapes and print the report.

    throws IoError: stdin cannot be read.
    """
    var circles: list[Circle] = []
    var rects: list[Rect] = []
    for line in open("/dev/stdin", "r")?.lines()?:
        f = line.split(" ")
        if f[0] == "circle" and len(f) == 2:
            circles.append(Circle(f[1].parse_float().unwrap_or(0.0)))
        elif f[0] == "rect" and len(f) == 3:
            rects.append(Rect(f[1].parse_float().unwrap_or(0.0), f[2].parse_float().unwrap_or(0.0)))
    total = report("circles", circles) + report("rectangles", rects)
    print(f"total area {total:.2f}")
