"""Modules: files import each other; names resolve across the program.

Two modules may define the same names (`geo.Vec2`, `polar.Vec2`): each is
reached through its own module. A std module imports under a name too.
"""

import modules.geometry as geo
import modules.polar as polar
import std.math
from modules.shapes.circle import Circle, area as circle_area
from std.fs import exists as file_exists

def main():
    """Use a module alias, imported names, and a module-level variable."""
    var v = geo.Vec2(3.0, 4.0)
    print(v.len2(), geo.dot(v, v), geo.origin.x)
    var c = Circle(geo.origin, 2.0)
    print(circle_area(c), c.center.y)
    var p: polar.Vec2 = polar.Vec2(2.0, 3.0)
    print(polar.dot(p, p), polar.origin.r, polar.quadrant(p), polar.quadrant(polar.origin))
    match polar.quadrant(p):
        case polar.Other(t):
            print("other", t)
        case polar.East:
            print("east")
    print(file_exists("no/such/file.pat"), math.sqrt(2.25))
    # log1p / expm1 exact near 0, fma rounded once (0.1 * 10 - 1 is
    # 0.0 rounded twice, the product's error once)
    print(math.log1p(1e-17), math.expm1(1e-17), math.fma(0.1, 10.0, -1.0), 0.1 * 10.0 - 1.0)
    # erfc without the cancellation of 1 - erf; the normal distribution's tail
    print(
        math.erf(0.5),
        math.erfc(10.0),
        1.0 - math.erf(10.0),
        0.5 * math.erfc(3.0 / math.sqrt(2.0)),
    )
