"""The normal distribution and the inverse error functions of std.math.

`ndtr` (the standard normal's distribution function, Φ), `ndtri` (its
quantile, Φ⁻¹), `erfinv` and `erfcinv` are correctly rounded: the same
bits in every mode and on every system. `normal_cdf`, `normal_quantile`
and `normal_pdf` take a mean and a standard deviation.
"""

def main():
    """Print quantiles, tails, the round trips and the domain's ends."""
    # the two-sided 95% and 99% quantiles, and their probabilities back
    print(ndtri(0.975), ndtri(0.995), ndtr(1.959963984540054))
    # tails without cancellation: Φ(-10), Φ(-37.5) (a subnormal), the
    # quantile of a p-value of 1e-300 and of the least subnormal
    print(ndtr(-10.0), ndtr(-37.5), ndtri(1e-300), ndtri(5e-324))
    print(erfinv(0.5), erfinv(-0.999), erfcinv(1e-300), erfcinv(1.5))
    # erf(erfinv(x)) and erfinv(erf(x)) come back within an ulp or two
    var xs = [0.1, 0.5, 0.9, 0.999999]
    for x in xs:
        print(x, erf(erfinv(x)), erfinv(erf(x)))
    # with a mean and a standard deviation
    print(
        normal_cdf(130.0, 100.0, 15.0),
        normal_quantile(0.9, 100.0, 15.0),
        normal_pdf(0.0),
        normal_pdf(1.0, 0.0, 2.0),
    )
    # the domain's ends and beyond
    print(erfinv(1.0), erfinv(-1.0), erfinv(1.5), erfcinv(0.0), erfcinv(2.0), erfcinv(-1.0))
    print(ndtri(0.0), ndtri(1.0), ndtri(1.5), ndtr(inf), ndtr(-inf), ndtr(nan), erfinv(-0.0))
    print(normal_cdf(0.0, 0.0, -1.0), normal_quantile(0.5, 1.0, 0.0))
    # element by element over an ndarray, of float and of float32
    var a: ndarray[float, 1] = ndarray([0.025, 0.5, 0.975])
    print(ndtri(a), erfinv(a), ndtr(a))
    var b: ndarray[float32, 1] = ndarray([0.025, 0.5, 0.975])
    print(ndtri(b), erfcinv(b))
