"""Appends in place never show through another holder."""

var G = "g"

def bang(s: str) -> str:
    """A copy of the parameter, appended to.

    s: the text.
    returns: s with a bang.
    """
    var t = s
    t += "!"
    return t

def grow(s: var str):
    """Append to the caller's variable.

    s: the variable.
    """
    s += "+"
    s = s + "+"

def main():
    """Each case prints what an alias holds."""
    var s = "ab"
    for i in range(3):
        s += "c"
    var a = s
    s += "d"
    print(a, s)
    var xs: list[str] = [s]
    s += "e"
    s = s + "f"
    print(xs, s)
    var d: dict[str, str] = {"k": s}
    s += "g"
    print(d, s)
    print(bang(s), s)
    grow(s)
    print(s)
    var f = lambda: s
    print(f())
    s += "h"
    print(s)
    var words = ["x", "y"]
    var out: list[str] = []
    for var w in words:
        w += "!"
        out.append(w)
    print(words, out)
    var p = (s, 1)
    s += "i"
    print(p, s)
    s += s
    print(s)
    s = s + s + "j"
    print(len(s), s.byte_len())
    var u = "é"
    for i in range(5):
        u += "ü"
    u = u + "ß" + "x"
    print(u, len(u), u.byte_len(), u[6], u.slice(1, 3))
    for i in range(3):
        G += "h"
    print(G)
    var big = ""
    for i in range(10000):
        big += str(i % 10)
    print(len(big), big.slice(9990, 10000))
