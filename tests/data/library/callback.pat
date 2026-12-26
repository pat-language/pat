"""A library whose top-level statement calls the host, which calls an
exported function back: it runs with the bindings made so far."""

extern "C":
    fn host_start(x: int) -> int

NAMES = ["a", "bb"]
var calls = 0
unsafe:
    print("host", host_start(1))
print("ready")

export def name_len(i: int) -> int:
    """The length of a name.

    i: which.
    returns: its length.
    """
    calls += 1
    return len(NAMES[i]) * 10 + calls
