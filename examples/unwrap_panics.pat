"""unwrap and expect on the bad variant: a panic carrying the report.

An Option's `unwrap` on None and a Result's `unwrap` on Err panic with
RuntimeError; `expect` carries its message. In the compiled modes the
bad variant's payload comes straight out of the enum's layout — no enum
box is built (typed MIR, milestone 23). The panics run in spawned tasks
detached, so the program reaches its end and the pool reports each at
exit, in spawn order.
"""

def unwrap_none() -> int:
    """Unwrap None.

    returns: never.
    """
    var o: Option[int] = None
    return o.unwrap()

def unwrap_err() -> int:
    """Unwrap an Err.

    returns: never.
    """
    var r: Result[int, str] = Err("broken")
    return r.unwrap()

def expect_none() -> int:
    """Expect on None.

    returns: never.
    """
    var o: Option[int] = None
    return o.expect("no value")

def expect_err() -> int:
    """Expect on an Err.

    returns: never.
    """
    var r: Result[int, str] = Err("broken")
    return r.expect("no value")

def main():
    """Spawn the four, detached."""
    (spawn unwrap_none()).detach()
    (spawn unwrap_err()).detach()
    (spawn expect_none()).detach()
    (spawn expect_err()).detach()
    print("spawned")
