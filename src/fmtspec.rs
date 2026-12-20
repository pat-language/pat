//! Format specifications, Python's mini-language (`format(x, spec)`, an
//! f-string's `{x:spec}`): `[[fill]align][sign][#][0][width][,|_][.precision][type]`.
//!
//! The interpreter formats with this module; the compiled modes with the
//! runtime's `pat_format` (runtime.c), which follows the same steps: the
//! digits of a float come from a correctly rounded conversion of its exact
//! value in both (Rust's formatter, C's `snprintf`), so the two agree, and
//! agree with Python. The checker parses an f-string's spec at compile
//! time (a malformed one is a compile error).

/// A parsed specification.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub fill: char,
    /// `<`, `>`, `^`, `=`; None: the type's default (numbers right,
    /// text left)
    pub align: Option<char>,
    /// `-` (default), `+`, ` `
    pub sign: char,
    /// the sign was written (`-` too): a string and `c` refuse it
    pub sign_given: bool,
    /// `=` came from the `0` flag, not from the spec: a string takes its
    /// default alignment instead
    pub zero_align: bool,
    /// `#`: 0x/0o/0b prefixes; a float keeps its point and zeros (`g`)
    pub alt: bool,
    pub width: usize,
    /// `,` or `_` between groups of digits
    pub grouping: Option<char>,
    pub precision: Option<usize>,
    /// `s d b o x X c e E f F g G %`, None: the value's default
    pub ty: Option<char>,
}

/// A width's or a precision's digits: at most int64's largest value, as
/// Python's (and the runtime's) parser takes.
fn digits_value(ds: &[char]) -> Result<usize, String> {
    ds.iter().collect::<String>().parse::<i64>().ok().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| "Too many decimal digits in format string".to_string())
}

/// Parse a specification; Err: what is wrong (Python's messages).
pub fn parse(s: &str) -> Result<Spec, String> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut spec = Spec { fill: ' ', align: None, sign: '-', sign_given: false, zero_align: false, alt: false, width: 0, grouping: None, precision: None, ty: None };
    let is_align = |c: char| matches!(c, '<' | '>' | '^' | '=');
    let mut fill_given = false;
    if cs.len() >= 2 && is_align(cs[1]) {
        spec.fill = cs[0];
        fill_given = true;
        spec.align = Some(cs[1]);
        i = 2;
    } else if !cs.is_empty() && is_align(cs[0]) {
        spec.align = Some(cs[0]);
        i = 1;
    }
    if i < cs.len() && matches!(cs[i], '+' | '-' | ' ') {
        spec.sign = cs[i];
        spec.sign_given = true;
        i += 1;
    }
    if i < cs.len() && cs[i] == '#' {
        spec.alt = true;
        i += 1;
    }
    if i < cs.len() && cs[i] == '0' {
        // Python's: zeros fill unless a fill is given; with no
        // alignment, they go after the sign (a string's stay on its
        // right)
        if !fill_given {
            spec.fill = '0';
        }
        if spec.align.is_none() {
            spec.align = Some('=');
            spec.zero_align = true;
        }
        i += 1;
    }
    let start = i;
    while i < cs.len() && cs[i].is_ascii_digit() {
        i += 1;
    }
    if i > start {
        spec.width = digits_value(&cs[start..i])?;
    }
    if i < cs.len() && matches!(cs[i], ',' | '_') {
        spec.grouping = Some(cs[i]);
        i += 1;
    }
    if i < cs.len() && cs[i] == '.' {
        i += 1;
        let start = i;
        while i < cs.len() && cs[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return Err("Format specifier missing precision".to_string());
        }
        spec.precision = Some(digits_value(&cs[start..i])?);
    }
    // Python's bound on a precision; a width has the same, which keeps a
    // formatted text within 2 GiB
    if spec.width > i32::MAX as usize {
        return Err("width too big".to_string());
    }
    if spec.precision.is_some_and(|p| p > i32::MAX as usize) {
        return Err("precision too big".to_string());
    }
    if i < cs.len() {
        let c = cs[i];
        if !matches!(c, 's' | 'd' | 'b' | 'o' | 'x' | 'X' | 'c' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') {
            return Err(format!("Unknown format code '{}'", c));
        }
        spec.ty = Some(c);
        i += 1;
    }
    if i < cs.len() {
        return Err("Invalid format specifier".to_string());
    }
    Ok(spec)
}

/// A value to format: a number, a string, a bool, or anything else by its
/// display.
pub enum Val<'a> {
    Int(i128),
    Float(f64),
    Str(&'a str),
    Bool(bool),
    Other(String),
}

/// Group an integer part's digits from the right.
fn group(digits: &str, sep: char, every: usize) -> String {
    let n = digits.len();
    let mut out = String::new();
    for (k, c) in digits.chars().enumerate() {
        if k > 0 && (n - k) % every == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// A float's digits in Python's `e` form: mantissa with `p` decimals,
/// `e`, a sign and at least two exponent digits.
/// A float's fixed form with p digits after the point. A float's exact
/// value has at most 1,074 of them: past that they are zeros, written
/// here (Rust's formatter takes a precision of at most 65,535).
fn fixed(x: f64, p: usize) -> String {
    const EXACT: usize = 1100;
    if p <= EXACT {
        return format!("{:.*}", p, x);
    }
    let mut s = format!("{:.*}", EXACT, x);
    s.extend(std::iter::repeat_n('0', p - EXACT));
    s
}

/// Rust's exponent form with p digits after the point; a float's exact
/// value has at most 767 significant digits, past them zeros.
fn rust_exp(x: f64, p: usize) -> String {
    const EXACT: usize = 800;
    if p <= EXACT {
        return format!("{:.*e}", p, x);
    }
    let s = format!("{:.*e}", EXACT, x);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    format!("{}{}e{}", m, "0".repeat(p - EXACT), e)
}

fn exp_form(x: f64, p: usize, upper: bool) -> String {
    let s = rust_exp(x, p);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let (sign, digits) = match e.strip_prefix('-') {
        Some(d) => ('-', d),
        None => ('+', e),
    };
    let out = format!("{}e{}{:0>2}", m, sign, digits);
    if upper {
        out.to_uppercase()
    } else {
        out
    }
}

/// `g`: fixed or exponent form by the exponent, trailing zeros removed
/// (kept with `#`).
fn general(x: f64, p: usize, alt: bool, upper: bool) -> String {
    let p = p.max(1);
    let e: i32 = exp_form(x, p - 1, false).rsplit_once('e').map(|(_, e)| e.parse().unwrap_or(0)).unwrap_or(0);
    let s = if -4 <= e as i64 && (e as i64) < p as i64 { fixed(x, (p as i64 - 1 - e as i64).max(0) as usize) } else { exp_form(x, p - 1, upper) };
    if alt {
        return s;
    }
    let (m, tail) = match s.find(['e', 'E']) {
        Some(k) => (&s[..k], &s[k..]),
        None => (&s[..], ""),
    };
    let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
    format!("{}{}", m, tail)
}

/// Format a value by a parsed specification; Err: the spec does not
/// apply to the value (Python's ValueError).
pub fn format_value(v: Val, spec: &Spec, display_float: &dyn Fn(f64) -> String) -> Result<String, String> {
    // the sign apart, the body (digits, prefix, suffix), the default
    // alignment
    let (neg, body, numeric) = match v {
        Val::Str(_) | Val::Other(_) => {
            let s: &str = match &v {
                Val::Str(s) => s,
                Val::Other(s) => s,
                _ => unreachable!(),
            };
            if let Some(t) = spec.ty.filter(|t| *t != 's') {
                return Err(format!("Unknown format code '{}' for a string", t));
            }
            if spec.sign_given || (spec.align == Some('=') && !spec.zero_align) || spec.grouping.is_some() || spec.alt {
                return Err("Sign, '=', '#' and grouping are not allowed with a string".to_string());
            }
            let s: String = match spec.precision {
                Some(p) => s.chars().take(p).collect(),
                None => s.to_string(),
            };
            (false, s, false)
        }
        Val::Bool(b) if spec.ty.is_none() || spec.ty == Some('s') => {
            return format_value(Val::Str(if b { "true" } else { "false" }), &Spec { ty: None, ..spec.clone() }, display_float);
        }
        Val::Bool(b) => return format_value(Val::Int(b as i128), spec, display_float),
        Val::Int(n) if matches!(spec.ty, Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%')) => {
            return format_value(Val::Float(n as f64), spec, display_float);
        }
        Val::Int(n) => {
            if spec.precision.is_some() {
                return Err("Precision not allowed in integer format specifier".to_string());
            }
            let a = n.unsigned_abs();
            let (digits, prefix, every) = match spec.ty {
                None | Some('d') => (a.to_string(), "", 3),
                Some('b') => (format!("{:b}", a), "0b", 4),
                Some('o') => (format!("{:o}", a), "0o", 4),
                Some('x') => (format!("{:x}", a), "0x", 4),
                Some('X') => (format!("{:X}", a), "0X", 4),
                Some('c') => {
                    // Python's: the character aligned as a number (right,
                    // `0` pads it), with no sign, `#` or grouping
                    if spec.sign_given {
                        return Err("Sign not allowed with integer format specifier 'c'".to_string());
                    }
                    if spec.alt {
                        return Err("Alternate form (#) not allowed with integer format specifier 'c'".to_string());
                    }
                    if let Some(g) = spec.grouping {
                        return Err(format!("Cannot specify '{}' with 'c'.", g));
                    }
                    let c = u32::try_from(n).ok().and_then(char::from_u32).ok_or("%c arg not in range(0x110000)")?;
                    (c.to_string(), "", 0)
                }
                Some(t) => return Err(format!("Unknown format code '{}' for an int", t)),
            };
            if spec.grouping == Some(',') && !matches!(spec.ty, None | Some('d')) {
                return Err("Cannot specify ',' with this format code".to_string());
            }
            let digits = match spec.grouping {
                Some(g) if every > 0 => zero_grouped(&digits, g, every, spec, n < 0, prefix.len() * spec.alt as usize, 0),
                _ => digits,
            };
            let prefix = if spec.alt { prefix } else { "" };
            (n < 0, format!("{}{}", prefix, digits), true)
        }
        Val::Float(x) => {
            if matches!(spec.ty, Some('d' | 'b' | 'o' | 'x' | 'X' | 'c' | 's')) {
                return Err(format!("Unknown format code '{}' for a float", spec.ty.unwrap()));
            }
            let neg = x.is_sign_negative() && !x.is_nan();
            let a = x.abs();
            let upper = matches!(spec.ty, Some('E' | 'F' | 'G'));
            let body = if a.is_nan() || a.is_infinite() {
                let s = if a.is_nan() { "nan" } else { "inf" };
                let s = if upper { s.to_uppercase() } else { s.to_string() };
                if spec.ty == Some('%') {
                    format!("{}%", s)
                } else {
                    s
                }
            } else {
                let s = match spec.ty {
                    Some('f' | 'F') => fixed(a, spec.precision.unwrap_or(6)),
                    Some('e' | 'E') => exp_form(a, spec.precision.unwrap_or(6), upper),
                    Some('g' | 'G') => general(a, spec.precision.unwrap_or(6), spec.alt, upper),
                    Some('%') => format!("{}%", fixed(a * 100.0, spec.precision.unwrap_or(6))),
                    None => match spec.precision {
                        // Python: `g`, with at least one digit after the
                        // point in the fixed form
                        Some(p) => {
                            let g = general(a, p, spec.alt, false);
                            if g.contains(['.', 'e']) {
                                g
                            } else {
                                format!("{}.0", g)
                            }
                        }
                        None => display_float(a),
                    },
                    Some(_) => unreachable!(),
                };
                let s = if spec.alt && !s.contains('.') && matches!(spec.ty, Some('f' | 'F' | 'e' | 'E' | '%')) {
                    // `#`: the point kept
                    match s.find(['e', 'E', '%']) {
                        Some(k) => format!("{}.{}", &s[..k], &s[k..]),
                        None => format!("{}.", s),
                    }
                } else {
                    s
                };
                match spec.grouping {
                    Some(g) => {
                        let k = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
                        let rest = &s[k..];
                        format!("{}{}", zero_grouped(&s[..k], g, 3, spec, neg, 0, rest.chars().count()), rest)
                    }
                    None => s,
                }
            };
            (neg, body, true)
        }
    };
    let sign = match (neg, spec.sign) {
        (true, _) => "-",
        (false, '+') if numeric => "+",
        (false, ' ') if numeric => " ",
        _ => "",
    };
    let len = sign.chars().count() + body.chars().count();
    if len >= spec.width {
        return Ok(format!("{}{}", sign, body));
    }
    let pad = spec.width - len;
    let fill = |n: usize| std::iter::repeat_n(spec.fill, n).collect::<String>();
    let align = match spec.align {
        Some('=') if spec.zero_align && !numeric => '<',
        Some(a) => a,
        None if numeric => '>',
        None => '<',
    };
    Ok(match align {
        '<' => format!("{}{}{}", sign, body, fill(pad)),
        '^' => format!("{}{}{}{}", fill(pad / 2), sign, body, fill(pad - pad / 2)),
        '=' => {
            // after the sign and an 0x prefix
            let pre = ["0x", "0X", "0o", "0b"].iter().find(|p| body.starts_with(**p)).copied().unwrap_or("");
            if spec.fill == '0' && spec.grouping.is_some() {
                // the zeros were grouped with the digits
                format!("{}{}", sign, body)
            } else {
                format!("{}{}{}{}", sign, pre, fill(pad), &body[pre.len()..])
            }
        }
        _ => format!("{}{}{}", fill(pad), sign, body),
    })
}

/// An integer part grouped; with zero padding (`0` and a width), zeros
/// added first so the grouped number reaches the width (Python's
/// `format(1234, '09,')` is `0,001,234`).
fn zero_grouped(digits: &str, sep: char, every: usize, spec: &Spec, neg: bool, prefix: usize, rest: usize) -> String {
    if !(spec.fill == '0' && spec.align == Some('=')) {
        return group(digits, sep, every);
    }
    let sign = (neg || spec.sign != '-') as usize;
    let target = spec.width.saturating_sub(sign + prefix + rest);
    let mut n = digits.len();
    while n + (n - 1) / every < target {
        n += 1;
    }
    let padded = format!("{}{}", "0".repeat(n - digits.len()), digits);
    group(&padded, sep, every)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: Val, s: &str) -> String {
        format_value(v, &parse(s).unwrap(), &|x| format!("{:?}", x)).unwrap()
    }

    /// Python's outputs (python3 -c "print(format(x, spec))").
    #[test]
    fn as_python_formats() {
        assert_eq!(f(Val::Float(3.14159), ".2f"), "3.14");
        assert_eq!(f(Val::Float(0.125), ".2f"), "0.12");
        assert_eq!(f(Val::Float(-2.5), "8.1f"), "    -2.5");
        assert_eq!(f(Val::Float(-2.5), "08.1f"), "-00002.5");
        assert_eq!(f(Val::Float(1234567.891), ",.2f"), "1,234,567.89");
        assert_eq!(f(Val::Float(12345.678), ".3e"), "1.235e+04");
        assert_eq!(f(Val::Float(0.0001234), ".3g"), "0.000123");
        assert_eq!(f(Val::Float(123456789.0), "g"), "1.23457e+08");
        assert_eq!(f(Val::Float(2.0), ".3"), "2.0");
        assert_eq!(f(Val::Float(0.256), ".1%"), "25.6%");
        assert_eq!(f(Val::Float(f64::NAN), "f"), "nan");
        assert_eq!(f(Val::Float(f64::INFINITY), "+F"), "+INF");
        assert_eq!(f(Val::Int(42), "5d"), "   42");
        assert_eq!(f(Val::Int(42), "<5"), "42   ");
        assert_eq!(f(Val::Int(42), "*^7"), "**42***");
        assert_eq!(f(Val::Int(-42), "+06"), "-00042");
        assert_eq!(f(Val::Int(255), "#x"), "0xff");
        assert_eq!(f(Val::Int(255), "#010b"), "0b11111111");
        assert_eq!(f(Val::Int(1234567), ","), "1,234,567");
        assert_eq!(f(Val::Int(1234), "09,"), "0,001,234");
        assert_eq!(f(Val::Int(65535), "_x"), "ffff");
        assert_eq!(f(Val::Int(1048575), "_x"), "f_ffff");
        assert_eq!(f(Val::Int(7), ".2f"), "7.00");
        assert_eq!(f(Val::Str("abc"), ">6"), "   abc");
        assert_eq!(f(Val::Str("abcdef"), ".3"), "abc");
        assert_eq!(f(Val::Str("ab"), "-^6"), "--ab--");
        // `0` fills with zeros whatever the alignment, unless a fill is
        // given; a string keeps its left alignment
        assert_eq!(f(Val::Int(42), "<05"), "42000");
        assert_eq!(f(Val::Int(-42), "<05"), "-4200");
        assert_eq!(f(Val::Int(42), "^05"), "04200");
        assert_eq!(f(Val::Int(42), "x<05"), "42xxx");
        assert_eq!(f(Val::Int(42), " <05"), "42   ");
        assert_eq!(f(Val::Int(1234), "<08,"), "1,234000");
        assert_eq!(f(Val::Int(1234), "0=9,"), "0,001,234");
        assert_eq!(f(Val::Int(255), "<#08x"), "0xff0000");
        assert_eq!(f(Val::Float(-1.5), "<010"), "-1.5000000");
        assert_eq!(f(Val::Str("ab"), "05"), "ab000");
        assert_eq!(f(Val::Str("ab"), "<05"), "ab000");
        assert_eq!(f(Val::Int(65), "05c"), "0000A");
        // an explicit sign, `-` too, is refused by a string and by `c`
        for s in ["-c", "+c", " c"] {
            assert!(format_value(Val::Int(65), &parse(s).unwrap(), &|x| x.to_string()).is_err(), "{}", s);
        }
        assert!(format_value(Val::Str("ab"), &parse("-5").unwrap(), &|x| x.to_string()).is_err());
        assert!(format_value(Val::Str("ab"), &parse("=5").unwrap(), &|x| x.to_string()).is_err());
        assert!(parse(".f").is_err());
        assert!(parse("q").is_err());
        assert!(format_value(Val::Str("a"), &parse("d").unwrap(), &|x| x.to_string()).is_err());
        assert!(format_value(Val::Float(1.0), &parse("x").unwrap(), &|x| x.to_string()).is_err());
    }
}
