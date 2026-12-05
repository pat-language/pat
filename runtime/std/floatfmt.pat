# names: rust_display rust_exp rust_debug
"""std.str's Rust float texts: Rust's `{}`, `{:e}` and `{:?}` of an f64.

Rust and pat (Python's `repr`) write a float with the same digits: the
shortest decimal that reads back as the same float. They place them
differently. Rust's `{}` never uses an exponent (`0.00001`, `3`,
`1e300` in its 301 digits); `{:e}` always does (`1e-5`, `1.5e16`,
`0e0`); `{:?}` is positional from 1e-4 to below 1e16 and exponent
notation outside, as `repr`, but spells the exponent without a sign or
leading zeros (`1e-5`, `1e16`, where `repr` writes `1e-05`, `1e+16`).
Where a float lies exactly halfway between two shortest decimals, Rust
takes the upper and `repr` the even one (2^-25 is `2.9802322387695313e-8`
in Rust, `2.9802322387695312e-08` in `repr`): the texts here are Rust's.
NaN is `NaN` in all three, the infinities `inf` and `-inf`. The digits
are taken from `str(x)`, the same in every mode, and corrected so.
"""

class __FloatDigits:
    """A finite float's shortest round-trip decimal, as digits and a point.

    negative: the sign bit (true for -0.0 too).
    digits: the significant digits, without leading or trailing zeros ("0" for zero).
    point: where the decimal point goes: the value is 0.digits times 10^point.
    """
    negative: bool
    digits: str
    point: int

def __float_digits(x: float) -> __FloatDigits:
    """The shortest digits of a finite float as Rust chooses them: `str(x)`'s, but where x lies
    exactly halfway between two shortest candidates, the upper one (Python's `repr` takes the
    even one: 2^-25 is 2.98023223876953125e-8, `repr` writes 2.9802322387695312e-08, Rust
    2.9802322387695313e-8).

    x: the float, finite.
    returns: its sign, digits and point.
    """
    var s = str(x)
    var neg = s.byte(0) == 45
    var i = 1 if neg else 0
    var n = s.byte_len()
    var digits = ""
    var point = 0
    var seen_point = false
    var exp = 0
    while i < n:
        var c = s.byte(i)
        if c == 46:
            seen_point = true
        elif c == 101:
            var e = s.byte_slice(i + 1, n)
            if e.byte(0) == 43:
                e = e.byte_slice(1, e.byte_len())
            exp = e.parse_int().expect("the exponent of a float's text")
            break
        else:
            if digits != "" or c != 48:
                digits = digits + s.byte_slice(i, i + 1)
            elif seen_point:
                point -= 1
            if not seen_point and (digits != "" or c != 48):
                point += 1
        i += 1
    var end = digits.byte_len()
    while end > 0 and digits.byte(end - 1) == 48:
        end -= 1
    if end == 0:
        return __FloatDigits(neg, "0", 1)
    var d = __FloatDigits(neg, digits.byte_slice(0, end), point + exp)
    if __float_halfway_above(x, d):
        return __float_digits_up(d)
    return d

def __float_halfway_above(x: float, d: __FloatDigits) -> bool:
    """Whether x is exactly the middle of d and the next decimal of d's length (d followed by
    a 5): an equality of integers, x = m 2^e against (d5) 10^k.

    x: the float, finite, not zero.
    d: its shortest digits, as `str` gives them.
    returns: true when x is that middle.
    """
    var n = d.digits.byte_len()
    if n > 17:
        return false
    # the middle: big * 10^k, big = the digits and a 5 (at most 18 digits)
    var big = d.digits.parse_int().expect("digits") * 10 + 5
    var k = d.point - n - 1
    # x = m 2^e, m odd
    var bits = fabs(x).to_bits()
    var m = int(bits & 0xfffffffffffff)
    var e = int(bits >> 52) - 1075
    if bits >> 52 == 0:
        e = -1074
    else:
        m += 1 << 52
    while m % 2 == 0:
        m = m / 2
        e += 1
    # big = 5^a r, r odd and not a multiple of 5 (big ends in 5: no factor 2)
    var a = 0
    while big % 5 == 0:
        big = big / 5
        a += 1
    if k != e or a + k < 0:
        return false
    for _ in range(a + k):
        if big > m / 5:
            return false
        big = big * 5
    return big == m

def __float_digits_up(d: __FloatDigits) -> __FloatDigits:
    """The digits one unit of their last place above d's.

    d: the digits.
    returns: the next ones, trailing zeros removed (999 becomes 1, a place higher).
    """
    var n = d.digits.byte_len()
    var i = n - 1
    while i >= 0 and d.digits.byte(i) == 57:
        i -= 1
    if i < 0:
        return __FloatDigits(d.negative, "1", d.point + 1)
    var next = d.digits.byte_slice(i, i + 1).parse_int().expect("a digit") + 1
    return __FloatDigits(d.negative, d.digits.byte_slice(0, i) + str(next), d.point)

def rust_display(x: float) -> str:
    """The text Rust's `format!("{}", x)` gives for an f64: the shortest round-trip digits, never
    an exponent.

    x: the float.
    returns: its text (`3`, `-0`, `0.00001`, `225.713713`, `1e22` as `10000000000000000000000`,
        `NaN`, `inf`).
    """
    if isnan(x):
        return "NaN"
    if isinf(x):
        return "inf" if x > 0.0 else "-inf"
    var d = __float_digits(x)
    var sign = "-" if d.negative else ""
    var n = d.digits.byte_len()
    if d.point <= 0:
        return sign + "0." + "0" * (0 - d.point) + d.digits
    if d.point >= n:
        return sign + d.digits + "0" * (d.point - n)
    return sign + d.digits.byte_slice(0, d.point) + "." + d.digits.byte_slice(d.point, n)

def rust_exp(x: float) -> str:
    """The text Rust's `format!("{:e}", x)` gives for an f64: the shortest round-trip digits as
    `d.ddde<exponent>`.

    x: the float.
    returns: its text (`1e-5`, `2.25713713e2`, `0e0`, `-0e0`, `NaN`, `inf`).
    """
    if isnan(x):
        return "NaN"
    if isinf(x):
        return "inf" if x > 0.0 else "-inf"
    var d = __float_digits(x)
    var sign = "-" if d.negative else ""
    var n = d.digits.byte_len()
    var mant = d.digits.byte_slice(0, 1)
    if n > 1:
        mant = mant + "." + d.digits.byte_slice(1, n)
    var e = 0 if d.digits == "0" else d.point - 1
    return sign + mant + "e" + str(e)

def rust_debug(x: float) -> str:
    """The text Rust's `format!("{:?}", x)` gives for an f64: `{}`'s text with at least one
    decimal from 1e-4 to below 1e16 (and for zero), `{:e}`'s outside.

    x: the float.
    returns: its text (`0.1`, `3.0`, `-0.0`, `1e-5`, `1e16`, `1.5e300`, `NaN`, `inf`).
    """
    if isnan(x) or isinf(x):
        return rust_display(x)
    var a = fabs(x)
    if (a != 0.0 and a < 0.0001) or a >= 1e16:
        return rust_exp(x)
    var s = rust_display(x)
    if s.find(".") < 0:
        return s + ".0"
    return s
