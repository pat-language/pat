"""Tasks that read standard input together: every line goes to one."""

from std.sync import Channel

def stops() -> int:
    """Three lines, then out of the loop.

    returns: the sum of their numbers.
    """
    var n = 0
    var all = 0
    for line in stdin():
        all += int(line)
        n += 1
        if n == 3:
            break
    return all

def fails(done: Channel[int]):
    """One line, then a panic in the loop.

    done: takes the line's number.
    """
    for line in stdin():
        done.send(int(line))
        panic("one line is enough")

def loops() -> (int, int):
    """The lines a loop has.

    returns: how many, and the sum of their numbers.
    """
    var n = 0
    var all = 0
    for line in stdin():
        n += 1
        all += int(line)
    return (n, all)

def asks() -> (int, int):
    """The lines `read_line` gives.

    returns: how many, and the sum of their numbers.
    """
    var n = 0
    var all = 0
    while true:
        var line = read_line().unwrap()
        if line == "":
            return (n, all)
        n += 1
        all += int(line)

def rest() -> (int, int):
    """A thousand lines one by one, then all that `lines()` gives.

    returns: how many, and the sum of their numbers.
    """
    var f = stdin()
    var n = 0
    var all = 0
    for line in f:
        n += 1
        all += int(line)
        if n == 1000:
            break
    for line in f.lines().unwrap():
        n += 1
        all += int(line)
    return (n, all)

def main():
    """Early ends, then five tasks to the end."""
    var s = spawn stops()
    print(s.join())
    var done: Channel[int] = Channel(1)
    var f = spawn fails(done)
    f.detach()
    print(done.recv().unwrap())
    var ts = [spawn loops(), spawn asks(), spawn loops(), spawn asks()]
    ts.append(spawn rest())
    var n = 0
    var all = 0
    for t in move ts:
        k, its = t.join()
        n += k
        all += its
    print(n, all)
    print([read_line().unwrap()], stdin().read().unwrap() == "")
