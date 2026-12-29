"""Each writer of std on a file that takes nothing."""

from std.csv import write_csv
from std.gzip import gz_open

def text(path: str) throws IoError:
    """A `with`.

    path: the file.
    throws IoError: it cannot be written.
    """
    with var f = open(path, "w")?:
        f.write("abc\n")?

def zipped(path: str, mode: str) throws IoError:
    """A `with` on a compressed file.

    path: the file.
    mode: gz_open's.
    throws IoError: it cannot be written.
    """
    with var g = gz_open(path, mode)?:
        g.write("abc\n")?

def said(what: str, r: Result[none, IoError]):
    """One line.

    what: the writer.
    r: its result.
    """
    print(what, r)

def main() throws IoError:
    """Each writer.

    throws IoError: a file that cannot be opened.
    """
    var path = argv()[0]
    try:
        text(path)
    except IoError as e:
        print("with", e)
    var f = open(path, "w")?
    var w = f.write("abc\n")
    var c = f.close()
    print("write, close", w.is_err() or c.is_err(), w.is_err() and c.is_err(), f.close())
    said("write_file", write_file(path, "abc"))
    said("write_bytes", write_bytes(path, [uint8(1)]))
    said("write_csv", write_csv(path, [["a", "b"]], ','))
    for mode in ["w", "bgzf"]:
        try:
            zipped(path, mode)
        except IoError as e:
            print(mode, e)
        var g = gz_open(path, mode)?
        var a = g.write("abc\n" * 100000)
        var b = g.close()
        print(a.is_err() or b.is_err(), a.is_err() and b.is_err(), g.close())
