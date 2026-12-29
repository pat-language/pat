"""Reads that fail: of a directory, of a file open for writing, and of a
pipe with nothing more to give yet."""

from std.gzip import gz_open
from std.process import close_fd, fdopen, open_fd, pipe, set_blocking, write_fd

def of_directory(path: str) throws IoError:
    """Each operation of a File on a directory.

    path: the directory.
    throws IoError: it cannot be opened.
    """
    var f = fdopen(open_fd(path)?)?
    print(f.read_line())
    print(f.lines())
    print(f.read())
    print(f.read_line())
    print(gz_open(path, "r")?.lines())

def of_written() throws IoError:
    """A File open for writing, read.

    throws IoError: it cannot be opened.
    """
    with var f = open("written.txt", "w"):
        print(f.read_line())
        print(f.write("kept\n"))
    print(read_file("written.txt"))

def of_pipe() throws IoError:
    """A pipe that has a line and a half, then the rest.

    throws IoError: the pipe cannot be made.
    """
    r, w = pipe()?
    set_blocking(r, false)?
    write_fd(w, "one\ntw")?
    var f = fdopen(r)?
    print(f.read_line())
    print(f.read_line())
    print(f.read_line())
    write_fd(w, "o\nthree\nfo")?
    print(f.read_line())
    print(f.read())
    print(f.read_line())
    print(f.read_line())
    write_fd(w, "ur\nfive")?
    close_fd(w)?
    print(f.lines(), f.read_line())

def main() throws IoError:
    """Each in turn.

    throws IoError: what cannot be opened.
    """
    of_directory(".")
    of_written()
    of_pipe()
    print(read_file("."), read_bytes("."), read_head(".", 3), open("."))
    r, w = pipe()?
    set_blocking(r, false)?
    write_fd(w, "a\nb\nc")?
    for line in fdopen(r)?:
        print(line)
