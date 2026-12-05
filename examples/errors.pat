"""Error handling: exceptions and Result.

A declared error (ParseError, ValueError, IoError) is raised, listed in
`throws` and caught; a fault (RuntimeError, IndexError, KeyError, ...)
is a panic that no `try` catches. An expected failure takes the value
channel instead (`get` returns an Option, a fallible operation a
Result).
"""

class ParseError:
    """Raised when parsing fails.

    msg: what could not be parsed.
    """
    msg: str

    @trait(Error)
    def message(self) -> str:
        """The error message.

        returns: the error text.
        """
        return self.msg

def parse_int(s: str) -> Result[int, ParseError]:
    """Parse an integer, returning a Result.

    s: the digits to parse.
    returns: Ok with the value, or Err with a ParseError.
    """
    if s == "":
        return Err(ParseError("empty string"))
    return Ok(42)

def risky(s: str) -> int throws ParseError:
    """Parse or raise.

    s: the digits to parse.
    returns: the parsed value.
    throws ParseError: s is not a number.
    """
    var n = parse_int(s)?
    if n < 0:
        raise ParseError("negative")
    return n

def main():
    """Try, except, finally; the value channel."""
    try:
        var n = risky("42")
        print(n)
    except ParseError as e:
        print(e.message())
    except:
        print("unknown error")
    finally:
        print("done")

    match parse_int(""):
        case Ok(v):
            print(v)
        case Err(e):
            print(e.message())

    # the value channel: a missing key is an Option, not a KeyError
    var ages = {"ada": 36}
    print(ages.get("bob").unwrap_or(0), ages.get("ada"), [1, 2].get(5))
