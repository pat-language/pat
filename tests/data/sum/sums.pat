"""Summation against Python and NumPy (tools/sum_refs.py prints the
references, tests/data/sum/expected.txt): `sum` of a list of floats,
`a.sum()` of float and float32 arrays, `a.mean()`, a 2-D array's sum."""

def gen(n: int, seed: int) -> list[float]:
    """n values of magnitudes from 1e-6 to 1e6, from a Park-Miller
    generator (Python makes the same).

    n: how many.
    seed: the generator's start.
    returns: the values.
    """
    var out: list[float] = []
    var x = seed
    var scales = [1e-6, 1e-3, 1.0, 1e3, 1e6]
    for _ in range(n):
        x = x * 48271 % 2147483647
        out.append((float(x) / 2147483647.0 - 0.5) * scales[x % 5])
    return out

def main():
    """Print each size's sums."""
    var sizes = list(range(0, 140))
    for n in [255, 256, 257, 1000, 8191, 8193, 100003]:
        sizes.append(n)
    for n in sizes:
        var xs = gen(n, n + 1)
        var a = ndarray(xs.clone())
        var fs: list[float32] = []
        for x in xs:
            fs.append(float32(x))
        var b = ndarray(fs)
        var line = f"{n} {sum(xs)} {a.sum()} {float(b.sum())}"
        if n > 0:
            line = line + f" {a.mean()}"
        if n > 0 and n % 7 == 0:
            line = line + f" {a.reshape((7, n // 7)).sum()}"
        print(line)
