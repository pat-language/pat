"""Children on this process's own stdin, stdout and stderr."""

from std.process import close_fd, pipe, run_process, start_process, write_fd

def status_of(argv: list[str]) -> int throws IoError:
    """Run a program to its end.

    argv: it.
    returns: its status.
    throws IoError: it does not start.
    """
    var p = start_process(argv, pipes = false)?
    return p.wait()

def main() throws IoError:
    """Print in turn with the children.

    throws IoError: a child does not start.
    """
    print("one")
    var p = start_process(["sh", "-c", "echo two; echo err two >&2; exit 3"], pipes = false)?
    print("three" if p.wait() == 3 else "no", p.wait(), p.poll(), p.pid > 0)
    print(status_of(["echo", "four"]))

    # the input is this process's: what it has not read
    print("[", read_line()?, "]")
    print(status_of(["cat"]))

    # a directory, a variable, a descriptor
    var ends = pipe()?
    write_fd(ends[1], "from a pipe\n")?
    close_fd(ends[1])?
    var q = start_process(
        ["sh", "-c", f"pwd; echo $A; cat <&{ends[0]}"],
        cwd = "/",
        env = {"A": "a value"},
        pass_fds = [ends[0]],
        pipes = false,
    )?
    print(q.wait())
    close_fd(ends[0])?

    # `pipes` known when the program runs
    for pipes in [true, false]:
        var r = start_process(["echo", "computed"], pipes = pipes)?
        if pipes:
            print([r.stdout.read()?])
        print(r.wait())

    # signals; a child ends at a write nobody reads
    var s = start_process(["sleep", "60"], pipes = false)?
    print(s.wait_timeout(0.01), s.poll())
    s.kill()
    print(s.wait())
    var t = start_process(["sleep", "60"], pipes = false)?
    t.interrupt()
    print(t.wait())
    print(
        status_of(
            ["sh", "-c", "yes | head -1; kill -l $(sh -c 'kill -PIPE $$; echo alive'; echo $?)"],
        ),
    )

    # what does not start
    var empty: list[str] = []
    for argv in [["/no/such/program"], ["tr\0ue"], ["true", "a\0"], empty]:
        match start_process(argv, pipes = false):
            case Ok(_):
                print("started")
            case Err(e):
                print(e.message())
    match start_process(["true"], cwd = "/no/such/place", pipes = false):
        case Ok(_):
            print("started")
        case Err(e):
            print(e.message())
    print(run_process(["cat"], input = "piped")?.out)

    # its streams are not here
    p.stdin.close()
    p.stdout.close()
    p.send("x")
