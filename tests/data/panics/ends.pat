"""Tests that expect a panic, and every way they end."""

@panics("boom")
def test_whole():
    """The message itself."""
    panic("boom")

@panics("size 3")
def test_part():
    """A part of the message."""
    panic("a table of size 3 is too small")

@panics("list index out of bounds")
def test_fault():
    """A fault of the language's."""
    xs = [1, 2]
    print(xs[len(xs)])

@panics("")
def test_any():
    """Any panic."""
    assert 1 == 2, "no"

@panics("\"quoted\"")
def test_never() -> Never:
    """A test that does not return."""
    panic("a \"quoted\" word")

def fails() -> int:
    """A task that panics.

    returns: nothing
    """
    panic("in a task")

@panics("in a task")
def test_joined():
    """The panic of a task it waits for."""
    t = spawn fails()
    print(t.join())

@panics("boom")
def test_quiet():
    """No panic."""
    print("quiet")

@panics("boom")
def test_exits():
    """An exit that says success."""
    exit(0)

@panics("boom")
def test_raises() throws ValueError:
    """An error that escapes.

    throws ValueError: always
    """
    raise ValueError("boom")

@panics("boom")
def test_other():
    """Another panic."""
    panic("bang")
