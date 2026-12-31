"""Tasks at the two ends of pipes that hold less than they carry."""

def fills(name: str, n: int):
    """Write lines.

    name: the pipe.
    n: how many.
    """
    var f = open(name, "w").unwrap()
    for i in range(n):
        f.write(f"line {i} of {n}\n").unwrap()
    f.close().unwrap()

def passes(a: str, b: str) -> int:
    """Copy lines.

    a: from.
    b: to.
    returns: how many.
    """
    var to = open(b, "w").unwrap()
    var n = 0
    for l in open(a, "r").unwrap():
        to.write(l + "!\n").unwrap()
        n += 1
    return n

def counts(name: str) -> int:
    """Count bytes.

    name: the pipe.
    returns: them.
    """
    var n = 0
    for l in open(name, "r").unwrap():
        n += len(l) + 1
    return n

def big(name: str):
    """One large write.

    name: the pipe.
    """
    open(name, "w").unwrap().write("x" * 100_000).unwrap()

def main():
    """Run."""
    var c = spawn counts("pipe:b")
    var p = spawn passes("pipe:a", "pipe:b")
    var f = spawn fills("pipe:a", 5000)
    print(c.join(), p.join())
    f.join()
    var g = spawn big("pipe:c")
    print(len(open("pipe:c", "r").unwrap().read().unwrap()))
    g.join()
