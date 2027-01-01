"""What Windows has not, one case a run (its name an argument)."""

from std.fs import chmod, file_mode, write_file
from std.process import getuid

def main() throws IoError:
    """The case asked for.

    throws IoError: a file cannot be written.
    """
    var what = argv()[0]
    print("before")
    if what == "getuid":
        print(getuid())
    elif what == "file_mode":
        write_file("m.txt", "x")?
        print(file_mode("m.txt"))
        print(chmod("m.txt", 0o600))
    print("after")
