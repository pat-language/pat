"""A child reads what this process wrote to a file that is still open,
whichever way it is started."""

from std.process import run_process, start_process

def said(p: Result[Process, IoError]) -> str throws IoError:
    """What a child on pipes says.

    p: it.
    returns: its output.
    throws IoError: it does not start.
    """
    var c = p?
    var out = c.stdout.read()?
    c.wait()
    return out

def main() throws IoError:
    """Write a word, start a child that reads the file, and so on.

    throws IoError: no.
    """
    var f = open("kept.txt", "w")?
    var cat = ["cat", "kept.txt"]
    f.write("one")?
    print([run_process(cat)?.out])
    f.write(" two")?
    print([run_process(cat, env = {"A": "b"})?.out])
    f.write(" three")?
    print([run_process(cat, timeout = 20.0)?.out])
    f.write(" four")?
    print([said(start_process(cat))])
    f.write(" five")?
    print([said(start_process(cat, env = {"A": "b"}))])
    f.write(" six")?
    var out = open("out.txt", "w")?
    print(start_process(cat, stdout = out)?.wait(), [read_file("out.txt")?])
    f.write(" seven\n")?
    print(start_process(cat, pipes = false)?.wait())
    f.close()?
