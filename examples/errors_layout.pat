"""The error channel by layout: functions and methods that declare

`throws` return their value or their error as a Result aggregate in the
compiled modes (no Result box); `?`, a call's propagation, `try` and
`except` test its tag.
"""

class Account:
    """An account.

    balance: what it holds.
    """
    balance: int

    def withdraw(self, amount: int) -> int throws ValueError:
        """The balance after a withdrawal.

        amount: what is taken.
        returns: the new balance.
        throws ValueError: the account would go negative.
        """
        if amount > self.balance:
            raise ValueError("insufficient funds")
        return self.balance - amount

def digit(c: char) -> int throws ValueError:
    """A decimal digit's value.

    c: the character.
    returns: 0 to 9.
    throws ValueError: not a digit.
    """
    var v = int(c) - 48
    if v < 0 or v > 9:
        raise ValueError("not a digit")
    return v

def number(s: str) -> int throws ValueError:
    """A decimal number.

    s: its digits.
    returns: its value.
    throws ValueError: a character is not a digit.
    """
    var n = 0
    for c in s:
        n = n * 10 + digit(c)
    return n

def ratio(a: str, b: str) -> float throws ValueError:
    """One number over another.

    a: the numerator's digits.
    b: the denominator's digits.
    returns: a / b.
    throws ValueError: not numbers, or a zero denominator.
    """
    var d = number(b)
    if d == 0:
        raise ValueError("zero denominator")
    return float(number(a)) / float(d)

def label(s: str) -> str throws ValueError:
    """A number written back with a prefix.

    s: its digits.
    returns: `#` and the number.
    throws ValueError: not a number.
    """
    return "#" + str(number(s))

def check(n: int) throws ValueError:
    """Nothing, or an error for an odd number.

    n: the number.
    throws ValueError: n is odd.
    """
    if n % 2 == 1:
        raise ValueError("odd")

def safe_number(s: str) -> int:
    """A number, or -1.

    s: its digits.
    returns: the value, or -1 when it is not a number.
    """
    try:
        return number(s)
    except ValueError:
        return -1

def first_number(words: list[str]) -> int:
    """The first word that is a number, with returns from nested `try`

    blocks inside a loop.

    words: the words.
    returns: its value; -2 at a "stop", -3 at a "bad" word, -1 for none.
    """
    for w in words:
        try:
            if w == "stop":
                return -2
            try:
                return number(w)
            except ValueError:
                if w == "bad":
                    return -3
        except ValueError:
            return -4
    return -1

def count(n: int) -> int throws ValueError:
    """A loop of throwing calls, every eighth one failing and caught.

    n: how many.
    returns: the sum of the values parsed.
    throws ValueError: never (every error is caught).
    """
    var total = 0
    var failed = 0
    var words = ["12", "7", "x1", "305", "42", "9", "0", "88"]
    for i in range(n):
        var w = words[i % 8]
        try:
            total += number(w)
        except ValueError:
            failed += 1
    return total + failed

def main() throws ValueError:
    """Every form, then the loop.

    throws ValueError: never escapes.
    """
    print(number("1234"), safe_number("12a"), safe_number("99"))
    print(
        first_number(["a", "b", "17", "4"]),
        first_number(["x", "stop", "3"]),
        first_number(["bad", "1"]),
        first_number(["q"]),
    )
    print(ratio("3", "4"), label("007"))
    try:
        print(ratio("1", "0"))
    except ValueError as e:
        print("caught", e)
    try:
        check(3)
    except ValueError as e:
        print("odd caught", e)
    check(4)
    var a = Account(100)
    print(a.withdraw(30))
    try:
        a.withdraw(500)
    except ValueError as e:
        print("refused", e)
    print(count(1000))
