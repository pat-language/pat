"""FizzBuzz: the classic."""

def fizzbuzz(n: int):
    """Print FizzBuzz from 1 to n.

    n: the last number to print.
    """
    var i = 1
    while i <= n:
        if i % 15 == 0:
            print("FizzBuzz")
        elif i % 3 == 0:
            print("Fizz")
        elif i % 5 == 0:
            print("Buzz")
        else:
            print(i)
        i += 1

def main():
    """Run it."""
    fizzbuzz(15)
