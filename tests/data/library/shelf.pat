"""A module a library imports: its top-level statements run first."""

print("shelf")
WORDS = ["a", "bb", "ccc"]
var log: list[str] = ["shelf"]

def note(what: str):
    """Add a line to the log.

    what: the line.
    """
    log.append(what)
