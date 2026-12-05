# names: round_half_away normal_cdf normal_quantile normal_pdf saturating_int saturating_int8 saturating_int16 saturating_int32 saturating_uint8 saturating_uint16 saturating_uint32 saturating_uint64
"""std.math in pat: Rust's rounding of a float and its `as` conversion to
an integer type; the normal distribution of a mean and a standard
deviation, on the correctly rounded `ndtr` and `ndtri`.

`round(x)` is Python's (a tie to the even integer) and `int(x)` panics
beyond int's range (spec/types.md); Rust's `f64::round` takes a tie
away from zero and `x as i64` saturates. These give Rust's results in
every mode.
"""

def round_half_away(x: float) -> float:
    """Rust's `x.round()` (C's `round`): the nearest integer, a tie away from zero.

    The tie is decided on `x - trunc(x)`, which is exact: 0.49999999999999994 rounds to 0
    (`floor(x + 0.5)` gives 1), 0.5 to 1, -2.5 to -3, -0.4 to -0.0.

    x: the float.
    returns: the rounded float, with x's sign; inf, -inf and NaN as given.
    """
    var t = trunc(x)
    if fabs(x - t) >= 0.5:
        return t + 1.0 if x > 0.0 else t - 1.0
    return t

def __math_clamp(x: float, lo: float, hi: float) -> float:
    """x brought into [lo, hi].

    x: the float, not NaN.
    lo, hi: the bounds.
    returns: lo below them, hi above, x between.
    """
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x

def saturating_int(x: float) -> int:
    """Rust's `x as i64`: x truncated toward zero, clamped at int's ends; NaN is 0.

    x: the float.
    returns: the int.
    """
    if isnan(x):
        return 0
    if x >= 9223372036854775808.0:
        return 9223372036854775807
    if x < -9223372036854775808.0:
        return -9223372036854775807 - 1
    return int(x)

def saturating_int8(x: float) -> int8:
    """Rust's `x as i8`: x truncated toward zero, clamped at -128 and 127; NaN is 0.

    x: the float.
    returns: the int8.
    """
    if isnan(x):
        return 0
    return int8(__math_clamp(x, -128.0, 127.0))

def saturating_int16(x: float) -> int16:
    """Rust's `x as i16`: x truncated toward zero, clamped at -32768 and 32767; NaN is 0.

    x: the float.
    returns: the int16.
    """
    if isnan(x):
        return 0
    return int16(__math_clamp(x, -32768.0, 32767.0))

def saturating_int32(x: float) -> int32:
    """Rust's `x as i32`: x truncated toward zero, clamped at -2^31 and 2^31 - 1; NaN is 0.

    x: the float.
    returns: the int32.
    """
    if isnan(x):
        return 0
    return int32(__math_clamp(x, -2147483648.0, 2147483647.0))

def saturating_uint8(x: float) -> uint8:
    """Rust's `x as u8`: x truncated toward zero, clamped at 0 and 255; NaN is 0.

    x: the float.
    returns: the uint8.
    """
    if isnan(x):
        return 0
    return uint8(__math_clamp(x, 0.0, 255.0))

def saturating_uint16(x: float) -> uint16:
    """Rust's `x as u16`: x truncated toward zero, clamped at 0 and 65535; NaN is 0.

    x: the float.
    returns: the uint16.
    """
    if isnan(x):
        return 0
    return uint16(__math_clamp(x, 0.0, 65535.0))

def saturating_uint32(x: float) -> uint32:
    """Rust's `x as u32`: x truncated toward zero, clamped at 0 and 2^32 - 1; NaN is 0.

    x: the float.
    returns: the uint32.
    """
    if isnan(x):
        return 0
    return uint32(__math_clamp(x, 0.0, 4294967295.0))

def saturating_uint64(x: float) -> uint64:
    """Rust's `x as u64`: x truncated toward zero, clamped at 0 and 2^64 - 1; NaN is 0.

    x: the float.
    returns: the uint64.
    """
    if isnan(x) or x <= 0.0:
        return 0
    if x >= 18446744073709551616.0:
        return 0xffffffffffffffff
    return uint64(x)

def normal_cdf(x: float, mean: float = 0.0, sd: float = 1.0) -> float:
    """The normal distribution function: P(X <= x) for X of that mean and
    standard deviation (scipy.stats.norm.cdf).

    Correctly rounded for the standard normal (`ndtr(x)`); else `ndtr((x
    - mean) / sd)`, the quotient rounded first.

    x: the value.
    mean: the distribution's mean.
    sd: its standard deviation; NaN unless positive.
    returns: the probability, in [0, 1].
    """
    if not (sd > 0.0):
        return nan
    if mean == 0.0 and sd == 1.0:
        return ndtr(x)
    return ndtr((x - mean) / sd)

def normal_quantile(p: float, mean: float = 0.0, sd: float = 1.0) -> float:
    """The normal quantile: x with P(X <= x) = p (scipy.stats.norm.ppf).

    Correctly rounded for the standard normal (`ndtri(p)`); else `mean +
    sd * ndtri(p)` rounded once (fma).

    p: the probability; -inf at 0, inf at 1, NaN outside [0, 1].
    mean: the distribution's mean.
    sd: its standard deviation; NaN unless positive.
    returns: the quantile.
    """
    if not (sd > 0.0):
        return nan
    if mean == 0.0 and sd == 1.0:
        return ndtri(p)
    return fma(sd, ndtri(p), mean)

def normal_pdf(x: float, mean: float = 0.0, sd: float = 1.0) -> float:
    """The normal density (scipy.stats.norm.pdf), within a few ulps (not
    correctly rounded): z * z is carried exactly into the exponential, so
    the tails keep their relative accuracy.

    x: the value.
    mean: the distribution's mean.
    sd: its standard deviation; NaN unless positive.
    returns: the density.
    """
    if not (sd > 0.0):
        return nan
    var z = (x - mean) / sd
    var h = z * z
    var l = fma(z, z, -h)
    return exp(-0.5 * h) * (1.0 - 0.5 * l) * 0.3989422804014327 / sd
