"""Children on pipes: the same on aarch64-edios as on the host
(tests/freestanding_target.rs). `tasks` as an argument: each part in a task,
all at once."""

from std.process import start_process, run_process, pipe, fdopen, close_fd

BIG = 300_000

def sh(text: str) -> list[str]:
    """A shell's program.

    text: what it does.
    returns: its arguments.
    """
    return ["sh", "-c", text]

def says(r: Result[ProcessOutput, IoError]) -> str:
    """What a run answered, in few words.

    r: it.
    returns: its status and the ends of its outputs, or its error.
    """
    match r:
        case Ok(o):
            return f"{o.status} {len(o.out)} {[o.out[-6:]]} {len(o.err)} {[o.err[-6:]]}"
        case Err(e):
            return e.message()

def talks() -> list[str] throws IoError:
    """Lines sent, each answered before the next one.

    returns: what was said.
    throws IoError: no.
    """
    var said: list[str] = []
    var p = start_process(["cat"])?
    for i in range(3):
        p.send(f"line {i}\n")?
        said.append(p.stdout.read_line()?)
    p.stdin.write("the rest\nof it")?
    said.append(str(p.poll()))
    p.stdin.close()?
    said.append(str(p.stdout.lines()?))
    said.append(p.stderr.read()?)
    said.append(str(p.wait()))
    said.append(str(p.wait()))
    said.append(str(p.poll()))
    p.stdout.close()?
    var q = start_process(sh("echo out; echo err >&2; exit 7"))?
    said.append(str([q.stderr.read()?, q.stdout.read()?]))
    said.append(str(q.wait()))
    # a child that is not read, nor waited for
    var r = start_process(sh("exit 0"))?
    said.append(str(r.pid > 0))
    return said

def runs() -> list[str]:
    """`run_process`, with much to read on every side.

    returns: what was said.
    """
    var said: list[str] = []
    var much = "0123456789" * (BIG // 10)
    said.append(says(run_process(["cat"], input = much)))
    said.append(says(run_process(["cat"], input = "é\n")))
    said.append(says(run_process(["cat"])))
    said.append(
        says(
            run_process(
                sh(f"head -c {BIG} /dev/zero | tr '\\0' e >&2; cat; echo end; exit 3"),
                much,
            ),
        ),
    )
    said.append(
        says(run_process(sh(f"cat >/dev/null; head -c {BIG} /dev/zero | tr '\\0' o"), much)),
    )
    # one that does not read
    said.append(says(run_process(["true"], input = much)))
    said.append(says(run_process(sh("exec <&-; echo deaf; exit 4"), input = much)))
    said.append(says(run_process(sh("head -c 10"), input = much)))
    # one whose outputs end before it does
    said.append(says(run_process(sh("exec >&- 2>&-; cat >/dev/null; exit 5"), input = much)))
    # what does not start
    said.append(says(run_process(["no-such-program"], input = much)))
    said.append(says(run_process([])))
    said.append(says(run_process(["a\0b"])))
    said.append(says(run_process(["cat", "\0"])))
    return said

def streams(name: str) -> list[str] throws IoError:
    """Pipes and files, each stream in turn.

    name: a file's, of this part alone.
    returns: what was said.
    throws IoError: no.
    """
    var said: list[str] = []
    var both = sh("cat; echo err >&2")
    write_file(name, "one\ntwo\nthree\n")?
    var f = open(name)?
    said.append(f.read_line()?)
    var p = start_process(both, stdin = f)?
    said.append(str([p.stdout.read()?, p.stderr.read()?]))
    said.append(str(p.wait()))
    said.append(str([f.read()?]))
    f.close()?

    var g = open(name, "w")?
    g.write("before\n")?
    var q = start_process(both, stdout = g)?
    q.send("in\n")?
    q.stdin.close()?
    said.append(str([q.stderr.read()?]))
    said.append(str(q.wait()))
    g.write("after\n")?
    var piped = len(name) > 0
    var r = start_process(both, pipes = piped, stderr = g)?
    r.stdin.write("sent\n")?
    r.stdin.close()?
    said.append(str([r.stdout.read()?]))
    said.append(str(r.wait()))
    g.write("last\n")?
    said.append(str(g.close()))
    said.append(str(g.close()))
    said.append(str([read_file(name)?]))

    # one child's output is the next one's input
    var a = start_process(sh("echo b; echo a; echo c"))?
    var b = start_process(["sort"], stdin = a.stdout)?
    a.stdout.close()?
    said.append(str(b.stdout.lines()?))
    said.append(str([a.wait(), b.wait()]))
    # a child that has ended reads no more
    var gone = start_process(sh("exit 0"))?
    gone.stdout.read()?
    gone.stderr.read()?
    said.append(str(gone.send("x")))
    said.append(str(gone.send("x")))
    said.append(str([str(gone.stdin.write("x" * 90)), str(gone.stdin.close())]))
    said.append(str(gone.wait()))
    remove(name)?
    return said

def line(name: str) -> list[str] throws IoError:
    """`cat | sort | wc -l > name`, as a shell has them.

    name: a file's, of this part alone.
    returns: what was said.
    throws IoError: no.
    """
    var said: list[str] = []
    var to = open(name, "w")?
    var first_end, into_end = pipe()?
    var into = fdopen(into_end, "w")?
    var first = fdopen(first_end)?
    var b_end, a_end = pipe()?
    var a = fdopen(a_end, "w")?
    var b = fdopen(b_end, "r")?
    var one = start_process(["cat"], pipes = false, stdin = first, stdout = a)?
    first.close()?
    a.close()?
    var two = start_process(sh("sort | head -n 2"), pipes = false, stdin = b, stdout = to)?
    b.close()?
    into.write("c\nb\na\n")?
    into.close()?
    said.append(str([one.wait(), two.wait()]))
    to.close()?
    said.append(str([read_file(name)?]))
    remove(name)?
    # an end by its number
    var empty_end, closed = pipe()?
    said.append(str(close_fd(closed)))
    var empty = fdopen(empty_end)?
    said.append(str([empty.read()?, str(empty.close())]))
    said.append(str(fdopen(-1).is_ok()))
    said.append(str(close_fd(-5)))
    said.append(str(run_process(["cat"], input = "x")?.out))
    return said

def full() -> list[str] throws IoError:
    """About as much sent as a pipe holds, and more, to a child that is late
    to read it, beside a task that waits: each `send` has it all sent.

    returns: what was said.
    throws IoError: no.
    """
    var said: list[str] = []
    var end, open_end = pipe()?
    var other = spawn counts(end)
    for n in range(14, 24):
        var p = start_process(sh(f"sleep 0.1; head -c {n * 3000} >/dev/null; echo all; cat"))?
        for i in range(n):
            p.send("x" * 3000)?
        said.append(p.stdout.read_line()?)
        p.send("more")?
        said.append(str(p.wait()) + p.stdout.read()?)
    said.append(str([str(close_fd(open_end)), str(other.join())]))
    return said

def feeds(end: int, n: int):
    """Write lines to a pipe.

    end: its end.
    n: how many.
    """
    var f = fdopen(end, "w").unwrap()
    for i in range(n):
        f.write(f"line {i} of {n}\n").unwrap()
    f.close().unwrap()

def counts(end: int) -> int:
    """Read a pipe to its end.

    end: its end.
    returns: the bytes, the lines' ends left out.
    """
    var n = 0
    for l in fdopen(end).unwrap():
        n += len(l)
    return n

def chain() -> list[str] throws IoError:
    """Two tasks at the ends of two children, which hold less than the
    tasks have to say.

    returns: what was said.
    throws IoError: no.
    """
    var a, into = pipe()?
    var b, middle = pipe()?
    var out, c = pipe()?
    var first = fdopen(a)?
    var second = fdopen(middle, "w")?
    var one = start_process(["cat"], pipes = false, stdin = first, stdout = second)?
    first.close()?
    second.close()?
    var third = fdopen(b)?
    var last = fdopen(c, "w")?
    var two = start_process(["cat"], pipes = false, stdin = third, stdout = last)?
    third.close()?
    last.close()?
    var reader = spawn counts(out)
    var writer = spawn feeds(into, 30_000)
    var said = [str(reader.join())]
    writer.join()
    said.append(str([one.wait(), two.wait()]))
    return said

def part(n: int) -> str:
    """One of them.

    n: which.
    returns: what was said, a line each.
    """
    try:
        var said: list[str] = []
        if n == 0:
            said = talks()
        elif n == 1:
            said = runs()
        elif n == 2:
            said = streams("streams.txt")
        elif n == 3:
            said = line("line.txt")
        elif n == 4:
            said = full()
        else:
            said = chain()
        return "\n".join(said)
    except IoError as e:
        return f"part {n}: {e.message()}"

def main():
    """Run."""
    if len(argv()) > 0:
        var ts = [spawn part(n) for n in range(6)]
        for var t in ts:
            print(t.join())
    else:
        for n in range(6):
            print(part(n))
