"""`File.read_bytes` and `File.write_bytes` on pipes: a child's streams, the
two ends of `pipe()`, standard input. The argument is how many times 3 KB go
through a child."""

from std.process import fdopen, pipe, start_process

def sums(out: File) -> (int, int) throws IoError:
    """Read a stream to its end, 5000 bytes at a time.

    out: the stream.
    returns: how many bytes, and their sum.
    throws IoError: no.
    """
    var n = 0
    var all = 0
    while true:
        var b = out.read_bytes(5000)?
        n += len(b)
        for x in b:
            all += int(x)
        # (a pipe gives fewer bytes at a time: the call waits for the others)
        if len(b) < 5000:
            assert out.read_bytes(1)? == [], "the end"
            return (n, all)

def copies(times: int) throws IoError:
    """Every byte through a child and back, a task at the other stream.

    times: how many times.
    throws IoError: no.
    """
    var p = start_process(["cat"])?
    var t = spawn sums(p.stdout.take())
    var piece = [uint8(i % 256) for i in range(3001)]
    for i in range(times):
        p.stdin.write_bytes(piece)?
        p.stdin.write("é\n")?
    p.stdin.close()?
    print(t.join(), times * (sum([int(x) for x in piece]) + 195 + 169 + 10), p.wait())

def slow() throws IoError:
    """A child that writes little by little, on two streams.

    throws IoError: no.
    """
    var text = "printf 'head\\nab'; sleep 0.1; printf 'c\\377\\000'; sleep 0.1; printf 'd\\nlast'; printf '\\376!' >&2"
    var p = start_process(["sh", "-c", text])?
    print(p.stdout.read_line()?, p.stdout.read_bytes(5)?, p.stdout.next(), p.stdout.read_bytes(9)?)
    print(p.stderr.read_bytes(1)?, p.stderr.read_bytes(1 << 62)?, p.stdout.read_bytes(1)?, p.wait())

def ends() throws IoError:
    """The two ends of a pipe.

    throws IoError: no.
    """
    r, w = pipe()?
    var to = fdopen(w, "w")?
    to.write_bytes([uint8(1), uint8(10)])?
    to.write("two\n")?
    to.write_bytes([uint8(128)])?
    to.close()?
    var f = fdopen(r)?
    print(f.read_bytes(2)?, f.read_line()?, f.read_bytes(2)?, f.read_bytes(2)?)

def main() throws IoError:
    """Each in turn, then standard input: a line, bytes, a line, the rest.

    throws IoError: no.
    """
    copies(int(argv()[0]))
    slow()
    ends()
    var i = stdin()
    print(i.read_line()?, i.read_bytes(4)?, read_line()?, i.read_bytes(0)?, stdin().next())
    print(i.read_bytes(1 << 40)?, i.read_bytes(3)?)
