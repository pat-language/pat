"""A path that opens and whose reads fail: each reader of std says so.
On Linux it is this process's memory, whose first page is not there; on
macOS, a pipe that has nothing to give yet."""

from std.bgzf import bgzf_open
from std.csv import csv_reader, read_csv
from std.gzip import gz_open
from std.process import fdopen, pipe, set_blocking, start_process, write_fd
from std.table import line_reader

def failing() -> str throws IoError:
    """The path.

    returns: it.
    throws IoError: the pipe cannot be made.
    """
    if exists("/proc/self/mem"):
        return "/proc/self/mem"
    r, _ = pipe()?
    set_blocking(r, false)?
    return f"/dev/fd/{r}"

def main() throws IoError:
    """Read it in each way.

    throws IoError: a pipe or a program that cannot be made.
    """
    path = failing()

    def say(text: str):
        """Print a text, the path as PATH.

        text: the text.
        """
        print(text.replace(path, "PATH"))

    say(f"{read_file(path)}")
    say(f"{read_bytes(path)}")
    say(f"{read_head(path, 10)}")
    say(f"{open(path)?.lines()}")
    say(f"{read_csv(path, ',')}")
    var g = gz_open(path, "r")?
    say(f"{g.read_line()}")
    say(f"{g.lines()}")
    say(f"{g.read()}")
    say(f"{bgzf_open(path).is_err()}")
    try:
        print(line_reader(path).next_line())
    except IoError as e:
        say(e.message())
    # what a child writes is read the same way
    var p = start_process(["cat"])?
    set_blocking(p.stdout.fileno(), false)?
    print(p.stdout.read_line())
    print(p.wait(), p.stdout.read_line())
    for record in csv_reader(path, ',')?:
        print(record)
