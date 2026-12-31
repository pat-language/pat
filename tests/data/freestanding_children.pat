"""Children of a program of aarch64-edios with files
(tests/freestanding_target.rs)."""

from std.process import start_process

def says(r: Result[Process, IoError]):
    """Print what a start answered.

    r: it.
    """
    match r:
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())

def main() throws IoError:
    """Give them files.

    throws IoError: no.
    """
    # the file stays this program's, whose next write is after the child's
    var log = open("log", "w")?
    log.write("header\n")?
    var p = start_process(["a", "3"], pipes = false, stdout = log)?
    print(p.wait())
    p.stdout.close()?
    var next = open("next", "w")?
    print(log.write("footer\n"), log.read(), log.close(), log.close())
    says(start_process(["a"], pipes = false, stdout = next, stderr = log))
    next.write("kept\n")?
    print([read_file("log")?])

    # an input that this program has begun to read; a program that does not
    # start takes nothing
    var text = open("text", "w")?
    for i in range(1000):
        text.write(f"line {i}\n")?
    text.close()?
    var f = open("text")?
    print(f.read_line()?, f.read_line()?)
    says(start_process(["none"], pipes = false, stdin = f, stdout = next))
    print(f.read_line()?)
    next.write("before\n")?
    var c = start_process(["copy", "15"], pipes = false, stdin = f, stdout = next, stderr = next)?
    print(c.wait(), f.read_line(), f.read()?.byte_len(), next.write("x"), f.close(), next.close())
    print([read_file("next")?])

    # what cannot be given
    says(start_process(["a"], pipes = false, stdin = f))
    var again = open("text")?
    says(start_process(["a"], pipes = false, stdout = again))
    says(start_process(["a"], pipes = false, stdout = stdin()))
    var out = open("out", "w")?
    says(start_process(["a"], pipes = false, stdin = out))
    start_process(["a"], pipes = false, stdout = out)?.wait()
    says(start_process(["a"], pipes = false, stderr = out))
    print(out.close(), [read_file("out")?])

    # this program's own input, which stays its own
    print(read_line()?)
    var mine = start_process(["copy", "4"], pipes = false, stdin = stdin())?
    print(mine.wait(), read_line())
    mine.stdin.read()
