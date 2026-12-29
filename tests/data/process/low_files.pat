"""Files under the numbers of the standard streams."""

from std.process import close_fd, start_process

def main() throws IoError:
    """Run.

    throws IoError: no.
    """
    var text = open("low_in", "w")?
    text.write("the input\n")?
    text.close()?
    close_fd(0)?
    var out = open("low_out", "w")?
    var p = start_process(
        ["sh", "-c", "cat; echo end; echo e >&2"],
        stdin = open("low_in")?,
        stdout = out,
    )?
    print(out.fileno(), p.stderr.read()?, p.wait())
    var q = start_process(["cat"], stdout = out)?
    q.send("sent\n")?
    print(q.wait())
    var r = start_process(
        ["sh", "-c", "cat <&0 2>/dev/null; echo own"],
        pipes = false,
        stderr = out,
    )?
    print(r.wait())
    out.close()?
    print(read_file("low_out")?)
    var s = start_process(["cat"])?
    s.send("all on pipes\n")?
    print(s.stdout.read_line()?, s.wait())
