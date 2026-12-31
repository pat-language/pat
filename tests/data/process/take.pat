"""Files taken out of what holds them: a child's streams for tasks, a file
half read, standard input."""

from std.process import start_process

LINES = 500

def reads(out: File) -> int:
    """Count its lines.

    out: the child's output.
    returns: how many.
    """
    var n = 0
    while out.read_line().unwrap() != "":
        n += 1
    return n

def writes(to: own File):
    """Write the lines, and their end.

    to: where.
    """
    for i in range(LINES):
        to.write(f"line {i}\n").unwrap()
    to.close().unwrap()

def main() throws IoError:
    """Run; the last line is a panic.

    throws IoError: no.
    """
    var p = start_process(["cat"])?
    var t = spawn reads(p.stdout.take())
    for i in range(LINES):
        p.stdin.write(f"line {i}\n")?
    p.stdin.close()?
    print(t.join(), p.wait())
    var q = start_process(["cat"])?
    var w = spawn writes(q.stdin.take())
    w.join()
    print(reads(q.stdout), q.stdin.close().is_ok(), q.wait())
    write_file("f.txt", "a\nb\nc\n")?
    var f = open("f.txt")?
    print(f.read_line()?)
    var g = f.take()
    match start_process(["cat"], stdin = f):
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())
    print([g.read()?], f.close().is_ok())
    var out = open("g.txt", "w")?
    out.write("one ")?
    var on = out.take()
    on.write("two")?
    on.close()?
    print(read_file("g.txt")?)
    var i = stdin()
    var j = i.take()
    print([j.read_line()?, read_line()?])
    flush()
    g.close()?
    f = g.take()
