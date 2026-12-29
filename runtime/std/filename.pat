# names: __name_holds_nul __nul_error
"""A file's name that holds a NUL. The system reads a name up to a NUL,
which would be another file's: std refuses the name before a call that
hands it to C as a text, with one IoError. std.fs's own functions are
given the name's bytes and look in C (`pat_name_has_nul`, runtime/c/core.c),
with the same words."""

def __name_holds_nul(path: str) -> bool:
    """Does a file's name hold a NUL?

    path: the name.
    returns: whether it does.
    """
    return path.contains("\0")

def __nul_error(what: str, path: str) -> IoError:
    """The IoError for a name that holds a NUL.

    what: what failed (`open_fd`).
    path: the name.
    returns: `what path: file name contained an unexpected NUL byte`, the
        NUL written `\\0`.
    """
    var shown = path.replace("\0", "\\0")
    return IoError(f"{what} {shown}: file name contained an unexpected NUL byte")
