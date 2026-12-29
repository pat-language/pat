"""Children whose stdin, stdout and stderr are files."""

from std.fs import read_bytes
from std.process import fdopen, pipe, start_process

def run(argv: list[str], out: File) -> int throws IoError:
    """Run a program that writes to a file.

    argv: it.
    out: the file.
    returns: its status.
    throws IoError: it does not start.
    """
    var p = start_process(argv, stdout = out)?
    return p.wait()

def says(r: Result[Process, IoError]):
    """Print what a start answered.

    r: it.
    """
    match r:
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())

def writes() throws IoError:
    """One file for this process and its children, in turn.

    throws IoError: no.
    """
    var log = open("log", "w")?
    log.write("header\n")?
    print(run(["echo", "first"], log))
    print(run(["sh", "-c", "echo second; exit 4"], log))
    log.write("between\n")?
    var both = ["sh", "-c", "echo out 1; echo err 1 >&2; echo out 2; echo err 2 >&2"]
    var p = start_process(both, stdout = log, stderr = log)?
    p.stdout.close()?
    print(p.wait())
    log.write("footer\n")?
    log.close()?
    print(read_file("log")?)
    var more = open("log", "a")?
    print(run(["echo", "added"], more))
    more.write("last\n")?
    more.close()?
    print(read_file("log")?.split("\n")[8:])

def mixed() throws IoError:
    """A file and pipes; a file and this process's own streams; the end
    of a pipe.

    throws IoError: no.
    """
    var errors = open("errors", "w")?
    var p = start_process(["sh", "-c", "read x; echo got $x; echo bad >&2"], stderr = errors)?
    p.send("a line\n")?
    print([p.stdout.read()?], p.wait())
    errors.close()?
    print([read_file("errors")?])

    var out = open("out", "w")?
    print("before")
    var q = start_process(
        ["sh", "-c", "echo $A here; pwd; echo to the file >&2"],
        cwd = "/",
        env = {"A": "value"},
        pipes = false,
        stderr = out,
    )?
    print(q.wait())
    var r = start_process(["sh", "-c", "echo own; echo file >&2"], pipes = false, stderr = out)?
    print(r.wait())
    out.close()?
    print([read_file("out")?])

    var first = start_process(["printf", "b\\na\\n"])?
    var second = start_process(["sort"], stdin = first.stdout)?
    print(first.wait(), [second.stdout.read()?], second.wait())
    var ends = pipe()?
    var w = fdopen(ends[1], "w")?
    var r2 = fdopen(ends[0])?
    print(run(["echo", "piped"], w))
    w.close()?
    print([r2.read()?])

def reads() throws IoError:
    """A file this process has begun to read.

    throws IoError: no.
    """
    var lines = open("lines", "w")?
    for i in range(20000):
        lines.write(f"line {i}\n")?
    lines.close()?

    var f = open("lines")?
    print(f.read_line()?, f.read_line()?)
    # the child's first line is the third; it reads to the end
    var p = start_process(["sh", "-c", "read x; echo $x; cat | wc -l | tr -d ' '"], stdin = f)?
    print(p.stdout.lines()?, p.wait(), [f.read_line()?])

    # this process goes on where the child stopped (`read` takes a byte at
    # a time)
    var g = open("lines")?
    var n = 0
    for line in g:
        n += 1
        if n == 15000:
            break
    var q = start_process(["sh", "-c", "read x; echo $x"], stdin = g)?
    print(q.stdout.read_line()?, q.wait(), g.read_line()?, len(g.lines()?))

    # a program that does not start takes nothing
    var h = open("lines")?
    print(h.read_line()?)
    says(start_process(["/no/such/program"], stdin = h))
    print(h.read_line()?, len(h.lines()?))

    # the end of the file, and one that is not read yet
    print(
        run_on(["sh", "-c", "cat | wc -c | tr -d ' '"], h),
        run_on(["head", "-1"], open("lines")?),
    )

def run_on(argv: list[str], file: File) -> str throws IoError:
    """What a program says of a file.

    argv: the program.
    file: its input.
    returns: its output, trimmed.
    throws IoError: it does not start.
    """
    var p = start_process(argv, stdin = file)?
    var text = p.stdout.read()?
    p.wait()
    return text.trim()

def refused() throws IoError:
    """What cannot be given.

    throws IoError: no.
    """
    var closed = open("log")?
    closed.close()?
    var input = open("log")?
    var output = open("kept", "w")?
    output.write("kept\n")?
    says(start_process(["true"], stdin = closed))
    says(start_process(["true"], stdout = closed, pipes = false))
    says(start_process(["true"], stdin = output))
    says(start_process(["true"], stdout = input))
    says(start_process(["true"], stdout = output, stderr = input, pipes = false))
    var p = start_process(["true"], pipes = false)?
    print(p.wait())
    says(start_process(["true"], stdin = p.stdout))
    says(start_process([], stdin = input))
    says(start_process(["true"], stdin = input, pass_fds = [1]))
    says(start_process(["true"], stdin = input, pass_fds = [99]))
    says(start_process(["/no/such/program"], stdout = output, stderr = output))
    output.write("and more\n")?
    output.close()?
    print([read_file("kept")?])

def many() throws IoError:
    """Descriptors come back after each start.

    throws IoError: no.
    """
    var log = open("many", "w")?
    var input = open("log")?
    var number = input.fileno()
    for i in range(400):
        var p = start_process(["true"], stdin = input, stdout = log)?
        p.wait()
        if i % 4 == 0:
            start_process(["/no/such/program"], stdin = input).is_ok()
    var next = open("log")?
    print(next.fileno() - number, len(read_bytes("many")?))

def main() throws IoError:
    """Run them all.

    throws IoError: no.
    """
    print(read_line()?)
    writes()
    mixed()
    reads()
    refused()
    many()

    # this process's own input, a file here, from its second line
    var p = start_process(["head", "-1"], stdin = stdin())?
    print([p.stdout.read()?], p.wait())
    p.stdin.close()
    p.stderr.close()
    p.send("x")
