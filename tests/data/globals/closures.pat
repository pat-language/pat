"""Closures of the top level."""

var fs: list[fn() -> int] = []
var k = 10
for i in range(3):
    fs.append(lambda: i * k)
k = 100
print([f() for f in fs])
var xs = [1, 2]
size = lambda: len(xs)
xs = [1, 2, 3]
print(size(), [x * k for x in xs], [[y + k for y in xs] for x in xs])
m = match Some(4):
    case Some(v): v * k
    case None: 0
print(m, f"{sum([x * k for x in xs])}")
if k > 1:
    k = 7
    w = 3

    def g() -> int:
        """Both.

        returns: a sum.
        """
        return w + k
    k = 8
    print(g())
