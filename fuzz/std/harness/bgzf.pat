"""Fuzz harness for std.bgzf's reader: the input file read by
`bgzf_open` line by line, each line's virtual offset kept, then each
line read again after a `seek` to it."""

from std.args import argv
from std.bgzf import bgzf_open

def main() throws IoError:
    """Read the case named by the first argument.

    throws IoError: the case cannot be opened.
    """
    var path = argv()[0]
    if bgzf_open(path).is_err():
        print("open IoError")
        return
    var r = bgzf_open(path)?
    var offsets: list[int] = []
    var lines: list[str] = []
    while true:
        var at = r.tell()
        match r.read_line():
            case Ok(line):
                if line == "":
                    break
                offsets.append(at)
                lines.append(line)
                print(at, len(line), line)
            case Err(e):
                print("IoError", e.message().split("\0")[0])
                break
    for i in range(len(offsets)):
        match r.seek(offsets[i]):
            case Ok(_):
                match r.read_line():
                    case Ok(line):
                        if line != lines[i]:
                            panic(f"seek to {offsets[i]} reads another line")
                    case Err(e):
                        print("IoError after seek", e.message().split("\0")[0])
            case Err(e):
                print("seek IoError", e.message().split("\0")[0])
    var again = bgzf_open(path)?
    for line in again:
        print("for", len(line))
