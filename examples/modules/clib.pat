"""C functions this module declares for itself.

An importer's `remove` is still std.fs's.
"""

extern "C":
    fn remove(path: str) -> int32

def removed(path: str) -> bool:
    """Remove a file (C's `remove`).

    path: the file.
    returns: whether it was removed.
    """
    unsafe:
        return int(remove(path)) == 0
