"""The place a call may give a new value is evaluated once: an element's
container, index and key, an argument's and a receiver's, whatever the
callee does to the names they were read from."""

class Point:
    """A number.

    n: it.
    """
    n: int

    def renew(var self, by: int):
        """Give a new value.

        by: added to the number.
        """
        self = Point(self.n + by)

class Holder:
    """Has containers.

    d: a dict.
    xs: a list.
    """
    d: dict[str, int]
    xs: list[int]

var G = Holder({"k": 1}, [1])

def said(n: int) -> int:
    """A number, said.

    n: it.
    returns: it.
    """
    print("said", n)
    return n

def nine(x: var int):
    """Set.

    x: place.
    """
    x = 9

def next_key(k: var str, x: var int):
    """Change the key's name, then the element.

    k: the name.
    x: place.
    """
    k = "other " + k
    x = 5

def next_index(i: var int, x: var int):
    """Change the index's name, then the element.

    i: the name.
    x: place.
    """
    i += 1
    x = 5

def replace_dict(x: var int):
    """Replace the dict that held the element.

    x: place.
    """
    G.d = {"new": 0}
    x = 9

def replace_list(x: var int):
    """Replace the list that held the element.

    x: place.
    """
    G.xs = [0]
    x = 9

def main():
    """Run."""
    var xs = [1, 2]
    nine(xs[said(1)])
    var d = {1: 1, 2: 2}
    nine(d[said(2)])
    print(xs, d)
    g = nine
    g(xs[said(0)])
    g(d[said(1)])
    print(xs, d)
    var ps = [Point(1)]
    ps[said(0)].renew(said(3))
    nine(ps[said(0)].n)
    print(ps[0].n)
    var pd = {1: Point(1)}
    pd[said(1)].renew(said(4))
    print(pd[1].n)
    var grid = [[1, 2], [3, 4]]
    nine(grid[said(1)][said(0)])
    print(grid)
    var k = "k" + str(1)
    var e = {"k1": 1}
    next_key(k, e[k])
    print(k, e)
    var i = 0
    var ys = [1, 2]
    next_index(i, ys[i])
    print(i, ys)
    replace_dict(G.d["k"])
    replace_list(G.xs[0])
    print(G.d, G.xs)
