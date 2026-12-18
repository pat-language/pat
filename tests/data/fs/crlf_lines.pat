"""Lines of a CRLF file: `\r\n` and `\n` both end a line, removed."""

from std.gzip import gz_open

def main() throws IoError:
    """Read crlf.txt and crlf.txt.gz every way.

    throws IoError: a file is missing.
    """
    var f = open("crlf.txt")?
    print("|".join(f.lines()?).replace("\r", "<CR>"))
    var g = open("crlf.txt")?
    print(g.read_line()?.replace("\r", "<CR>"))
    for line in g:
        print("[" + line.replace("\r", "<CR>") + "]")
    var z = gz_open("crlf.txt.gz", "r")?
    print("|".join(z.lines()?).replace("\r", "<CR>"))
    var y = gz_open("crlf.txt.gz", "r")?
    for line in y:
        print("[" + line.replace("\r", "<CR>") + "]")
