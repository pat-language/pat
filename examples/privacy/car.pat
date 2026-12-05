"""The Car class."""

class Car:
    """A car.

    owner: the owner.
    model: the model (private, defaulted).
    """
    owner: str
    private model: str = "unknown"

    def describe(self) -> str:
        """Describe.

        returns: text.
        """
        return self.owner + "'s " + self.model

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
