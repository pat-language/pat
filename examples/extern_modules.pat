"""Extern functions in an imported module.

A module's extern functions are its own: `clib.remove` is C's `remove`,
and this module's `remove` is still std.fs's.
"""

import modules.clib as clib
from std.fs import remove

def main():
    """Call both, on a file that does not exist."""
    print(clib.removed("no/such/file"), remove("no/such/file").is_err())
