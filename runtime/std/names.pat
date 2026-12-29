# names: __name_holds_nul __nul_error __nul_host_error
"""A name for the system that holds a NUL: a file's, a host's. The system
reads a name up to a NUL, which would be another file or another host: std
refuses the name before a call that hands it to C as a text, with one
IoError. std.fs's own functions are given the name's bytes and look in C
(`pat_name_has_nul`, runtime/c/core.c), with the same words."""

def __name_holds_nul(name: str) -> bool:
    """Does a name hold a NUL?

    name: the name.
    returns: whether it does.
    """
    return name.contains("\0")

def __nul_error(what: str, path: str) -> IoError:
    """The IoError for a file's name that holds a NUL.

    what: what failed (`open_fd`).
    path: the name.
    returns: `what path: file name contained an unexpected NUL byte`, the
        NUL written `\\0`.
    """
    return __nul_refused(f"{what} {path}", "file")

def __nul_host_error(what: str) -> IoError:
    """The IoError for a host's name that holds a NUL.

    what: what failed, the host in it (`connect host:80`).
    returns: `what: host name contained an unexpected NUL byte`, the NUL
        written `\\0`.
    """
    return __nul_refused(what, "host")

def __nul_refused(what: str, kind: str) -> IoError:
    """The IoError for a name that holds a NUL.

    what: what failed, the name in it.
    kind: whose name it is.
    returns: the error, the NUL written `\\0`.
    """
    var shown = what.replace("\0", "\\0")
    return IoError(f"{shown}: {kind} name contained an unexpected NUL byte")
