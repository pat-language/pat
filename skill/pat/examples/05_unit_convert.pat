# Shows: Option from dict.get/parse_float, Result values, `?` turning an Err into a raised error, match, the try-expression.
"""Convert `VALUE UNIT to UNIT` queries (lengths) read from stdin; one answer or error per line."""

def factor(units: dict[str, float], name: str) -> Result[float, ValueError]:
    """The size of a unit in metres.

    units: metres per unit, by name.
    name: the unit's name.
    returns: Ok(metres), or Err when the unit is unknown.
    """
    match units.get(name):
        case Some(m):
            return Ok(m)
        case None:
            return Err(ValueError(f"unknown unit '{name}'"))

def convert(units: dict[str, float], query: str) -> float throws ValueError:
    """Answer one query.

    units: metres per unit, by name.
    query: `VALUE FROM to TO`.
    returns: the value expressed in TO.
    throws ValueError: a malformed query or an unknown unit.
    """
    words = [w for w in query.split(" ") if w != ""]
    if len(words) != 4 or words[2] != "to":
        raise ValueError("expected 'VALUE UNIT to UNIT'")
    parsed = words[0].parse_float()
    if parsed.is_none():
        raise ValueError(f"not a number: '{words[0]}'")
    return parsed.unwrap() * factor(units, words[1])? / factor(units, words[3])?

def main() throws IoError:
    """Answer every query on stdin.

    throws IoError: stdin cannot be read.
    """
    units = {
        "mm": 0.001,
        "cm": 0.01,
        "m": 1.0,
        "km": 1000.0,
        "in": 0.0254,
        "ft": 0.3048,
        "mi": 1609.344,
    }
    var answered = 0
    for query in open("/dev/stdin", "r")?.lines()?:
        try:
            print(f"{query} = {convert(units, query):.4g}")
            answered += 1
        except ValueError as e:
            print(f"{query}: error: {e.message()}")
    # The try-expression: a value, or the fallback when the call raises.
    check = try convert(units, "1 mi to km") except -1.0
    print(f"{answered} answered; 1 mi = {check:.3f} km")
