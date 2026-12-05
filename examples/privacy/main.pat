"""Main."""

from car import Car, new_car

def main():
    """Run."""
    var a = Car("ada")
    print(a.describe())
    var c = new_car("E-Type", "linus")
    print(c.describe())
