"""Class field defaults, `private` fields and `@constructor` factories.

In one module (one file) a `private` field is fully visible; across
modules it is hidden — see examples/privacy/ for the two-file case.
Fields may declare a default (`= expr`); the default positional
constructor takes the public fields, in order, and fills the rest from
their defaults. A `private` field must have a default. `@constructor(C)`
marks a same-module factory that returns `C` (or `Result[C, E]`).
"""

class Car:
    """A car.

    owner: the owner.
    mileage: the mileage, in km.
    model: the model (private, defaulted).
    """
    owner: str
    mileage: int = 0
    private model: str = "unknown"

    def describe(self) -> str:
        """Describe the car.

        returns: owner, model and mileage as text.
        """
        return self.owner + "'s " + self.model + " (" + str(self.mileage) + " km)"

@constructor(Car)
def new_car(model: str, owner: str) -> Car:
    """Build a car with an explicit model.

    model: the model.
    owner: the owner.
    returns: the car.
    """
    var c = Car(owner)
    c.model = model
    return c

@constructor(Car)
def parse_car(spec: str) -> Result[Car, ValueError]:
    """Parse "owner:model" into a car.

    spec: the "owner:model" text.
    returns: the car, or a parse error.
    """
    var parts = spec.split(":")
    if parts.len() != 2:
        return Err(ValueError("expected owner:model"))
    return Ok(new_car(parts[1], parts[0]))

def main() throws ValueError:
    """Exercise defaults, a private field and the factories.

    throws ValueError: parse_car fails.
    """
    var a = Car("ada")  # model defaults to "unknown"
    var b = Car("grace", 120)  # mileage given, model defaulted
    var c = Car("linus", 5, "E-Type")  # full form, in-module
    print(a.describe())
    print(b.describe())
    print(c.describe())
    var d = new_car("404", "edsger")
    print(d.describe())
    var e = parse_car("ada:2CV")?
    print(e.describe())
