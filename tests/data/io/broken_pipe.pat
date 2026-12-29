"""Failed writes on a pipe nobody reads."""

from std.process import close_fd, pipe, fdopen, run_process, start_process

def broken() -> File throws IoError:
    """Nobody reads it.

    returns: the value computed in the block.
    throws IoError: the file's close failed.
    """
    r, w = pipe()?
    close_fd(r)?
    return fdopen(w, "w")?

def settle():
    """An operation on a file flushes every file."""
    exists(".")

def main() throws IoError:
    """Each.

    throws IoError: the file's close failed.
    """
    # (a program that starts a process ignores SIGPIPE)
    run_process(["true"])?
    var f = broken()
    print(f.write("abc"))
    print(f.close(), f.close())
    # the flush made by starting a process fails: reported once, by the write
    f = broken()
    var a = f.write("abc")
    settle()
    var b = f.write("def")
    print(a.is_err() or b.is_err(), a.is_err() and b.is_ok())
    print(b)
    print(f.close())
    # ... or by the close
    f = broken()
    f.write("abc")
    settle()
    print(f.close(), f.close())
    # a write that failed is not said again by the close
    f = broken()
    print(f.write("x" * 100000))
    print(f.close())
    # dropped: nothing
    f = broken()
    f.write("abc")
    del f
    # another file is not concerned
    f = broken()
    f.write("abc")
    var ok = open("fine.txt", "w")?
    ok.write("fine\n")?
    settle()
    print(ok.write("more\n"), ok.close())
    print(read_file("fine.txt"))
    var p = start_process(["true"])?
    p.stdout.read()?
    while p.poll().is_none():
        pass
    print(p.send("hello\n"))
    print(p.send("hello\n"))
    print(p.wait())
