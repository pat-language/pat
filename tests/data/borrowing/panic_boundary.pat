"""A framework's boundary catches a handler's panic: the handler's values
drop, the caller's stay alive and the caller goes on."""

extern "C":
    fn __c_pat_call_closure_catching(closure: int, args: ptr[int], nargs: int, msg: ptr[int]) -> int

class Res:
    """A value that says when it is dropped.

    key: its number.
    """
    key: int

    def drop(own self):
        """Say so."""
        print("drop", self.key)

def handler() -> int:
    """Hold a value and panic.

    returns: never.
    """
    var r = Res(2)
    var xs: list[int] = []
    return xs[r.key]

def server():
    """Call the handler under the boundary, then use its own value."""
    var keep = Res(1)
    var h = handler
    unsafe:
        var msgp: ptr[int] = alloc(1)
        var argv: ptr[int] = alloc(1)
        var out = __c_pat_call_closure_catching(__box(h), argv, 0, msgp)
        print("caught", out == 0)
    print("server still has", keep.key)

def main():
    """Run."""
    server()
    print("end")
