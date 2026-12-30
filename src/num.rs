//! The fixed-width numeric types (ROADMAP, *Fixed-width numerics*):
//! `int8` .. `uint64`, `float16`, `bfloat16`, `float32`. `int` and
//! `float` are `int64` and `float64` and keep their own types; this
//! module holds the others' bounds, checked arithmetic, rounding and
//! display, which the checker, the interpreter and the backends share
//! (core.c mirrors it).
//!
//! A value of an integer kind is carried in an `i64`: a signed kind
//! sign-extended, an unsigned kind zero-extended, `uint64` as its bit
//! pattern. A value of a float kind is carried in an `f64`, already
//! rounded to the kind: computing `+ - * /` in f64 and rounding once
//! gives the correctly rounded result (f64 holds more than twice each
//! kind's precision plus two bits).

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Num {
    I8,
    I16,
    I32,
    U8,
    U16,
    U32,
    U64,
    F16,
    BF16,
    F32,
}

pub const ALL: [Num; 10] = [Num::I8, Num::I16, Num::I32, Num::U8, Num::U16, Num::U32, Num::U64, Num::F16, Num::BF16, Num::F32];

impl Num {
    pub fn name(self) -> &'static str {
        match self {
            Num::I8 => "int8",
            Num::I16 => "int16",
            Num::I32 => "int32",
            Num::U8 => "uint8",
            Num::U16 => "uint16",
            Num::U32 => "uint32",
            Num::U64 => "uint64",
            Num::F16 => "float16",
            Num::BF16 => "bfloat16",
            Num::F32 => "float32",
        }
    }

    pub fn from_name(s: &str) -> Option<Num> {
        ALL.iter().copied().find(|k| k.name() == s)
    }

    /// The one-character storage kind of a raw slot (core.c: list
    /// elements, class fields, dict keys and values hold the payload at
    /// the kind's width).
    pub fn storage(self) -> char {
        match self {
            Num::I8 => '1',
            Num::I16 => '2',
            Num::I32 => '4',
            Num::U8 => 'B',
            Num::U16 => 'H',
            Num::U32 => 'I',
            Num::U64 => 'Q',
            Num::F16 => 'e',
            Num::BF16 => 'g',
            Num::F32 => 'F',
        }
    }

    /// The runtime's box tag of the kind (core.c, TAG_I8 ..).
    pub fn tag(self) -> i64 {
        25 + ALL.iter().position(|k| *k == self).unwrap() as i64
    }

    pub fn is_float(self) -> bool {
        matches!(self, Num::F16 | Num::BF16 | Num::F32)
    }

    pub fn is_int(self) -> bool {
        !self.is_float()
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Num::I8 | Num::I16 | Num::I32 | Num::F16 | Num::BF16 | Num::F32)
    }

    pub fn bits(self) -> u32 {
        match self {
            Num::I8 | Num::U8 => 8,
            Num::I16 | Num::U16 | Num::F16 | Num::BF16 => 16,
            Num::I32 | Num::U32 | Num::F32 => 32,
            Num::U64 => 64,
        }
    }

    /// The bytes of a raw slot of the kind.
    pub fn bytes(self) -> u32 {
        self.bits() / 8
    }

    /// The smallest and largest value of an integer kind.
    pub fn range(self) -> (i128, i128) {
        match self {
            Num::I8 => (i8::MIN as i128, i8::MAX as i128),
            Num::I16 => (i16::MIN as i128, i16::MAX as i128),
            Num::I32 => (i32::MIN as i128, i32::MAX as i128),
            Num::U8 => (0, u8::MAX as i128),
            Num::U16 => (0, u16::MAX as i128),
            Num::U32 => (0, u32::MAX as i128),
            Num::U64 => (0, u64::MAX as i128),
            _ => (0, 0),
        }
    }

    /// The carried bits of an integer value, if it fits the kind.
    pub fn fit(self, v: i128) -> Option<i64> {
        let (lo, hi) = self.range();
        if v < lo || v > hi {
            return None;
        }
        Some(if self == Num::U64 { v as u64 as i64 } else { v as i64 })
    }

    /// The value of carried bits of an integer kind.
    pub fn value(self, bits: i64) -> i128 {
        if self == Num::U64 {
            bits as u64 as i128
        } else {
            bits as i128
        }
    }

    /// The carried bits of the low `bits()` bits of a value (wrapping).
    pub fn wrap(self, v: i128) -> i64 {
        let b = self.bits();
        let m = v as u128 & (if b == 64 { u64::MAX as u128 } else { (1u128 << b) - 1 });
        if self.is_signed() && b < 64 && m >> (b - 1) & 1 == 1 {
            (m as i128 - (1i128 << b)) as i64
        } else {
            m as u64 as i64
        }
    }

    /// An integer kind's value with its bytes in the other order.
    pub fn swap_bytes(self, bits: i64) -> i64 {
        self.wrap(((bits as u64).swap_bytes() >> (64 - self.bits())) as i128)
    }

    /// An f64 rounded to the float kind (to nearest, ties to even;
    /// overflow to infinity; subnormals kept).
    pub fn round(self, x: f64) -> f64 {
        match self {
            Num::F32 => x as f32 as f64,
            Num::F16 => round_to(x, 10, -14, 65504.0),
            Num::BF16 => round_to(x, 7, -126, bf16_max()),
            _ => x,
        }
    }

    /// The fraction and exponent widths of a float kind's encoding.
    fn float_fields(self) -> (u32, u32) {
        match self {
            Num::F16 => (10, 5),
            Num::BF16 => (7, 8),
            _ => (23, 8),
        }
    }

    /// `x.to_bits()` of a float kind: the IEEE 754 encoding of a carried
    /// value (an f64 the kind represents exactly). A NaN keeps its sign
    /// and the high bits of its payload (the bits the kind's fraction
    /// holds; `float32_from_bits` puts them there); a payload with none
    /// of them set reads as the quiet NaN of its sign.
    pub fn float_to_bits(self, x: f64) -> u64 {
        let (m, e) = self.float_fields();
        let b = x.to_bits();
        let sign = (b >> 63) << (m + e);
        let top = ((1u64 << e) - 1) << m;
        if x.is_nan() {
            let p = (b & ((1u64 << 52) - 1)) >> (52 - m);
            return sign | top | if p == 0 { 1 << (m - 1) } else { p };
        }
        if x.is_infinite() {
            return sign | top;
        }
        if x == 0.0 {
            return sign;
        }
        let bias = (1i64 << (e - 1)) - 1;
        let ex = ((b >> 52) & 0x7ff) as i64 - 1023;
        let frac = b & ((1u64 << 52) - 1);
        if ex >= 1 - bias {
            sign | ((ex + bias) as u64) << m | frac >> (52 - m)
        } else {
            // a subnormal of the kind (a normal f64): its significand
            // shifted below the kind's smallest exponent (a value below
            // the kind's smallest subnormal, which a carried value never
            // is, keeps its sign only)
            let shift = 52 - m as i64 + (1 - bias - ex);
            sign | u32::try_from(shift).ok().and_then(|s| ((1u64 << 52) | frac).checked_shr(s)).unwrap_or(0)
        }
    }

    /// `float32_from_bits(u)` and its kin: the carried value (an f64) of
    /// a float kind's IEEE 754 encoding, exact; a NaN's payload goes to
    /// the f64's high fraction bits, where `float_to_bits` reads it.
    pub fn float_from_bits(self, u: u64) -> f64 {
        let (m, e) = self.float_fields();
        let neg = (u >> (m + e)) & 1 == 1;
        let ef = (u >> m) & ((1u64 << e) - 1);
        let frac = u & ((1u64 << m) - 1);
        let bias = (1i64 << (e - 1)) - 1;
        let sign = (neg as u64) << 63;
        if ef == (1u64 << e) - 1 {
            return f64::from_bits(sign | 0x7ffu64 << 52 | frac << (52 - m));
        }
        if ef == 0 {
            // zero or a subnormal: frac * 2^(1 - bias - m), exact
            let scale = f64::from_bits(((1 - bias - m as i64 + 1023) as u64) << 52);
            let v = frac as f64 * scale;
            return if neg { -v } else { v };
        }
        f64::from_bits(sign | ((ef as i64 - bias + 1023) as u64) << 52 | frac << (52 - m))
    }

    /// An integer rounded to the float kind once, from its exact value
    /// (to nearest, ties to even): through an f64 a value beyond 2^53
    /// would round twice (a `uint64` of 2^63 + 2^39 + 1 is 2^63 + 2^40
    /// as a float32, 2^63 through its f64).
    pub fn round_int(self, v: i128) -> f64 {
        match self {
            Num::F32 => v as f32 as f64,
            Num::BF16 => {
                let a = v.unsigned_abs();
                let r = if a < 1 << 53 {
                    a as f64
                } else {
                    // keep bfloat16's 8 significant bits, rounding at the first dropped one
                    let shift = 128 - a.leading_zeros() - 8;
                    let (q, rem, half) = (a >> shift, a & ((1u128 << shift) - 1), 1u128 << (shift - 1));
                    let q = if rem > half || (rem == half && q & 1 == 1) { q + 1 } else { q };
                    q as f64 * 2f64.powi(shift as i32)
                };
                let r = self.round(r);
                if v < 0 {
                    -r
                } else {
                    r
                }
            }
            _ => self.round(v as f64),
        }
    }

    /// A float value as pat prints it (Python's `repr`): an integral one
    /// below 1e16 with `.0`, any other as the shortest decimal that
    /// reads back as the same value of the kind, rounded once (the nearest
    /// of that length; halfway, the even one), in the exponent form from
    /// 1e16 (`1e+16`) and below 1e-4. A float32's digits are zmij's; a
    /// float16's and a bfloat16's from shortest_search (the runtime's:
    /// runtime/c/core.c, pat_fmt_float).
    pub fn display_float(self, v: f64) -> String {
        if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e16 {
            return format!("{:.1}", v);
        }
        if v.is_nan() {
            return "nan".to_string();
        }
        if !v.is_finite() {
            return format!("{}", v);
        }
        match self {
            Num::F32 => float_text(v < 0.0, zmij::Buffer::new().format_finite((v as f32).abs()), v.abs() >= 1e16),
            _ => shortest_search(v, self),
        }
    }
}

/// A finite nonzero float from its shortest digits, given as a decimal
/// text (zmij's `2.9802322387695312e-8`, `1e+16`, `0.3`; or `d.ddde-x`),
/// as pat writes a float: the exponent form (`d.ddde+XX`, two exponent
/// digits at least) where `expo` (1e16 and above) or the decimal exponent
/// is below -4 or at least the digits' count, else positional (`0.0001`,
/// `123.25`).
fn float_text(neg: bool, text: &str, expo: bool) -> String {
    let (mant, exp) = text.split_once(|c| c == 'e' || c == 'E').unwrap_or((text, "0"));
    let exp: i32 = exp.trim_start_matches('+').parse().unwrap();
    // the significant digits and the exponent of the first
    let point = mant.find('.').unwrap_or(mant.len()) as i32;
    let all: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let lead = all.len() - all.trim_start_matches('0').len();
    let digits = all.trim_start_matches('0').trim_end_matches('0');
    let x = exp + point - 1 - lead as i32;
    let n = digits.len() as i32;
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if expo || x < -4 || x >= n {
        out.push_str(&digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push_str(&format!("e{}{:02}", if x < 0 { '-' } else { '+' }, x.abs()));
    } else if x >= 0 {
        out.push_str(&digits[..(x + 1) as usize]);
        if n > x + 1 {
            out.push('.');
            out.push_str(&digits[(x + 1) as usize..]);
        }
    } else {
        out.push_str("0.");
        out.push_str(&"0".repeat((-x - 1) as usize));
        out.push_str(digits);
    }
    out
}

/// The text of a finite float that is not an integral one below 1e16:
/// Python's repr. The digits are zmij's (the shortest that read back, the
/// nearest of that length, halfway the even one: Ryu's and Python's;
/// Rust's own `{:e}` takes the upper one halfway, 2^-25's
/// 2.9802322387695313e-8 where Python writes 2.9802322387695312e-08).
pub fn shortest_f64(v: f64) -> String {
    float_text(v < 0.0, zmij::Buffer::new().format_finite(v.abs()), v.abs() >= 1e16)
}

/// The shortest digits that read back as a float16's or a bfloat16's
/// value v (read as a double, then rounded to the kind: for these two
/// kinds the same as rounded once), the nearest of that length, the
/// precisions tried in turn. At a power of two above the kind's smallest
/// normal value the lower neighbour is nearer than the upper: where the
/// correctly rounded digits fall below the value and do not read back,
/// the next ones up may (the float16 2^-6 prints 0.01563).
fn shortest_search(v: f64, k: Num) -> String {
    let a = v.abs();
    let small = if k == Num::F16 { 2f64.powi(-14) } else { 2f64.powi(-126) };
    let pow2 = a.to_bits() & ((1u64 << 52) - 1) == 0 && a > small;
    for prec in 1..=17usize {
        let t = format!("{:.*e}", prec - 1, a);
        let back: f64 = t.parse().unwrap();
        if k.round(back) == a {
            return float_text(v < 0.0, &t, a >= 1e16);
        }
        if pow2 && back < a {
            // the digits one unit up
            let (mant, exp) = t.split_once('e').unwrap();
            let m: u64 = mant.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap();
            let up = format!("{}e{}", m + 1, exp.parse::<i32>().unwrap() - (prec as i32 - 1));
            if k.round(up.parse().unwrap()) == a {
                return float_text(v < 0.0, &up, a >= 1e16);
            }
        }
    }
    shortest_f64(v)
}

fn bf16_max() -> f64 {
    // (2 - 2^-7) * 2^127
    (2.0 - 2f64.powi(-7)) * 2f64.powi(127)
}

/// Round to a binary format with `m` fraction bits, minimum normal
/// exponent `emin` and largest finite value `max`.
fn round_to(x: f64, m: i32, emin: i32, max: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let a = x.abs();
    let biased = ((a.to_bits() >> 52) & 0x7ff) as i32;
    let e = if biased == 0 { emin } else { (biased - 1023).max(emin) };
    let ulp = 2f64.powi(e - m);
    let r = (a / ulp).round_ties_even() * ulp;
    let r = if r > max { f64::INFINITY } else { r };
    if x < 0.0 {
        -r
    } else {
        r
    }
}

/// Why a fixed-width operation has no result: each is the panic the
/// `int` operation raises in the same case.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumErr {
    Overflow,
    DivZero,
    Shift,
    NegExp,
}

impl NumErr {
    /// The panic's error type and message.
    pub fn panic(self) -> (&'static str, &'static str) {
        match self {
            NumErr::Overflow => ("RuntimeError", "integer overflow"),
            NumErr::DivZero => ("RuntimeError", "division by zero"),
            NumErr::Shift => ("RuntimeError", "shift overflow"),
            NumErr::NegExp => ("TypeError", "negative exponent"),
        }
    }
}

/// `a // b` on integers: the quotient rounded toward negative infinity
/// (`-7 // 2` is -4). `b` is not zero.
pub fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if (a % b != 0) && ((a < 0) != (b < 0)) { q - 1 } else { q }
}

/// `a % b` on integers: the remainder of `//`, with the divisor's sign
/// (`-7 % 2` is 1, `7 % -2` is -1). `b` is not zero.
pub fn floor_mod(a: i128, b: i128) -> i128 {
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) { r + b } else { r }
}

/// `a % b` on floats: the remainder with the divisor's sign (Python's;
/// `-7.5 % 2.0` is 0.5). A zero divisor gives NaN.
pub fn float_mod(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) { m + b } else { m }
    } else {
        0.0f64.copysign(b)
    }
}

/// `a // b` on floats: Python's floor division, consistent with
/// `float_mod` (`a == (a // b) * b + a % b` up to rounding); a zero
/// divisor gives `a / b` (an infinity or NaN).
pub fn float_floor_div(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return a / b;
    }
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && ((b < 0.0) != (m < 0.0)) {
        div -= 1.0;
    }
    if div != 0.0 {
        let f = div.floor();
        if div - f > 0.5 { f + 1.0 } else { f }
    } else {
        0.0f64.copysign(a / b)
    }
}

/// `a op b` on `int`: checked — `+ - * **` panic on overflow, `/`
/// truncates, `//` and `%` floor, a shift drops the bits it moves out and
/// its count is 0 to 63.
pub fn i64_op(op: crate::ast::BinOp, a: i64, b: i64) -> Result<i64, NumErr> {
    use crate::ast::BinOp::*;
    let count = u32::try_from(b).ok();
    match op {
        Add => a.checked_add(b).ok_or(NumErr::Overflow),
        Sub => a.checked_sub(b).ok_or(NumErr::Overflow),
        Mul => a.checked_mul(b).ok_or(NumErr::Overflow),
        Div | FloorDiv | Mod if b == 0 => Err(NumErr::DivZero),
        Div | FloorDiv | Mod => {
            let (x, y) = (a as i128, b as i128);
            let r = match op {
                Div => x / y,
                FloorDiv => floor_div(x, y),
                _ => floor_mod(x, y),
            };
            i64::try_from(r).map_err(|_| NumErr::Overflow)
        }
        Pow if b < 0 => Err(NumErr::NegExp),
        // an exponent past u32 (taken whole: `as u32` made 2 ** 2**32
        // one): only 0, 1 and -1 stay in range
        Pow => match count {
            Some(e) => a.checked_pow(e),
            None if a == 0 || a == 1 => Some(a),
            None if a == -1 => Some(if b % 2 == 0 { 1 } else { -1 }),
            None => None,
        }
        .ok_or(NumErr::Overflow),
        BitXor => Ok(a ^ b),
        BitAnd => Ok(a & b),
        BitOr => Ok(a | b),
        // the count taken whole (`as u32` made 1 << 2**32 a shift by 0)
        Shl => count.and_then(|s| a.checked_shl(s)).ok_or(NumErr::Shift),
        Shr => count.and_then(|s| a.checked_shr(s)).ok_or(NumErr::Shift),
    }
}

/// `a op b` for two values of one integer kind (carried bits): checked
/// like `int` — `+ - * **` panic on overflow, `/` truncates, `//` and
/// `%` floor, the bitwise operators keep the bits.
pub fn int_op(k: Num, op: crate::ast::BinOp, a: i64, b: i64) -> Result<i64, NumErr> {
    use crate::ast::BinOp::*;
    let (x, y) = (k.value(a), k.value(b));
    let r = match op {
        Add => x + y,
        Sub => x - y,
        Mul => x * y,
        Div | FloorDiv | Mod => {
            if y == 0 {
                return Err(NumErr::DivZero);
            }
            match op {
                Div => x / y,
                FloorDiv => floor_div(x, y),
                _ => floor_mod(x, y),
            }
        }
        Pow => {
            if y < 0 {
                return Err(NumErr::NegExp);
            }
            let mut r: i128 = 1;
            for _ in 0..y.min(128) {
                r = r.checked_mul(x).ok_or(NumErr::Overflow)?;
                k.fit(r).ok_or(NumErr::Overflow)?;
                if r == 0 || r == 1 {
                    break;
                }
            }
            // 0, 1 and -1 stay put however many times they multiply
            if x == -1 && y % 2 == 1 {
                r = -1;
            } else if x == -1 {
                r = 1;
            }
            r
        }
        BitAnd => return Ok(k.wrap(x & y)),
        BitOr => return Ok(k.wrap(x | y)),
        BitXor => return Ok(k.wrap(x ^ y)),
        Shl | Shr => return shift(k, op == Shl, a, y),
    };
    k.fit(r).ok_or(NumErr::Overflow)
}

/// `a << n` / `a >> n` on an integer kind: the bits shifted out are
/// dropped (like `int`); a count outside the kind's width panics. A
/// right shift is arithmetic on a signed kind, logical on an unsigned.
pub fn shift(k: Num, left: bool, a: i64, n: i128) -> Result<i64, NumErr> {
    if n < 0 || n >= k.bits() as i128 {
        return Err(NumErr::Shift);
    }
    let x = k.value(a);
    Ok(if left { k.wrap(x << n) } else { k.wrap(x >> n) })
}

/// The wrapping arithmetic of an integer kind (`wrapping_add`, ...).
pub fn wrapping(k: Num, op: crate::ast::BinOp, a: i64, b: i64) -> i64 {
    use crate::ast::BinOp::*;
    let (x, y) = (k.value(a), k.value(b));
    match op {
        Add => k.wrap(x.wrapping_add(y)),
        Sub => k.wrap(x.wrapping_sub(y)),
        _ => k.wrap(x.wrapping_mul(y)),
    }
}

/// The function `K.wrapping(x)` becomes (src/mir.rs), and its kind: None
/// for `int`.
pub const WRAPPING: &str = "__wrapping_";
pub fn wrapping_target(name: &str) -> Option<Option<Num>> {
    let k = name.strip_prefix(WRAPPING)?;
    if k == "int" { Some(None) } else { Num::from_name(k).filter(|k| k.is_int()).map(Some) }
}

/// `a op b` for two values of one float kind: computed in f64, rounded
/// once to the kind; None for an operator floats do not have.
pub fn float_op(k: Num, op: crate::ast::BinOp, a: f64, b: f64) -> Option<f64> {
    use crate::ast::BinOp::*;
    Some(k.round(match op {
        Add => a + b,
        Sub => a - b,
        Mul => a * b,
        Div => a / b,
        FloorDiv => float_floor_div(a, b),
        Mod => float_mod(a, b),
        Pow if k == Num::F32 => float32_pow(a as f32, b as f32) as f64,
        Pow => float_pow(a, b),
        _ => return None,
    }))
}

/// The carried bits of `k(x)` from an integer value: checked for an
/// integer kind, rounded once for a float kind (the f64's bits).
pub fn from_int(k: Num, v: i128) -> Result<i64, NumErr> {
    if k.is_float() {
        return Ok(k.round_int(v).to_bits() as i64);
    }
    k.fit(v).ok_or(NumErr::Overflow)
}

/// The carried bits of `k(x)` from a float: truncated toward zero for
/// an integer kind (a value outside it, or NaN, panics), rounded for a
/// float kind (the f64's bits).
pub fn from_float(k: Num, f: f64) -> Result<i64, NumErr> {
    if k.is_float() {
        return Ok(k.round(f).to_bits() as i64);
    }
    let t = f.trunc();
    if !t.is_finite() || t < -1.8e19 || t > 1.9e19 {
        return Err(NumErr::Overflow);
    }
    k.fit(t as i128).ok_or(NumErr::Overflow)
}

/// std.math (spec/stdlib.md): the functions of one float, of two, the
/// float predicates and the constants — prelude names the checker types.
/// Those CORE_MATH lists are CORE-MATH's correctly rounded functions in
/// every mode; the others the interpreter computes with Rust's f64 (the
/// system's libm), the compiled code with an instruction or libm's
/// function of the name.
pub const MATH1: &[&str] = &[
    "sqrt", "cbrt", "exp", "log", "log2", "log10", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "floor",
    "ceil", "trunc", "fabs", "log1p", "expm1", "erf", "erfc", "erfinv", "erfcinv", "ndtr", "ndtri",
];
pub const MATH3: &[&str] = &["fma"];
pub const MATH2: &[&str] = &["atan2", "hypot"];
pub const MATH_PRED: &[&str] = &["isnan", "isinf", "isfinite"];
pub const MATH_CONST: &[(&str, f64)] = &[
    ("pi", std::f64::consts::PI),
    ("e", std::f64::consts::E),
    ("tau", std::f64::consts::TAU),
    ("inf", f64::INFINITY),
    ("nan", f64::NAN),
];

/// The std.math functions CORE-MATH computes (runtime/vendor/core-math,
/// linked into pat by build.rs and into every compiled program's runtime),
/// declared once: the name, the C symbol of the float function, that of the
/// float32 one (an ndarray[float32]'s elements, through runtime/c/math.c's
/// pat_math1_f32). Correctly rounded: the same bits on every system and in
/// every mode.
macro_rules! core_math {
    (one: $(($name:literal, $f:ident, $g:ident)),* $(,)?; two: $(($name2:literal, $f2:ident)),* $(,)?) => {
        pub const CORE_MATH: &[(&str, &str, &str)] = &[$(($name, stringify!($f), stringify!($g)),)* $(($name2, stringify!($f2), ""),)*];

        extern "C" {
            $(fn $f(x: f64) -> f64; fn $g(x: f32) -> f32;)*
            $(fn $f2(a: f64, b: f64) -> f64;)*
            fn pat_math1_f32(f: i64, x: f64) -> f64;
            fn cr_pow(x: f64, y: f64) -> f64;
            fn cr_powf(x: f32, y: f32) -> f32;
            fn pat_powd(x: f64, y: f64) -> f64;
            fn pat_powf32(x: f32, y: f32) -> f32;
        }

        /// The address of a C function of std.math by its symbol (CORE-MATH's,
        /// runtime/c/math.c's): the JIT's code calls the one linked into pat,
        /// the interpreter's.
        pub fn core_math_address(symbol: &str) -> Option<*const u8> {
            match symbol {
                $(stringify!($f) => Some($f as *const u8), stringify!($g) => Some($g as *const u8),)*
                $(stringify!($f2) => Some($f2 as *const u8),)*
                "pat_math1_f32" => Some(pat_math1_f32 as *const u8),
                "cr_pow" => Some(cr_pow as *const u8),
                "cr_powf" => Some(cr_powf as *const u8),
                "pat_powd" => Some(pat_powd as *const u8),
                "pat_powf32" => Some(pat_powf32 as *const u8),
                _ => None,
            }
        }

        /// CORE-MATH's float function of a std.math name, if it has one.
        fn core_math1(name: &str, x: f64) -> Option<f64> {
            match name {
                // SAFETY: CORE-MATH's functions are pure functions of their argument
                $($name => Some(unsafe { $f(x) }),)*
                _ => None,
            }
        }

        /// `a ** b` of floats, correctly rounded (an exact power or root
        /// exact, C's Annex F special cases): runtime/c/math.c's pat_powd,
        /// the one compiled code calls (CORE-MATH's pow, but for the
        /// exponents 2, 0.5, 1 and -1: one IEEE operation each).
        pub fn float_pow(a: f64, b: f64) -> f64 {
            // SAFETY: pat_powd is a pure function of its arguments
            unsafe { pat_powd(a, b) }
        }

        /// `a ** b` of float32s, correctly rounded at float32 (the float
        /// pow rounded again is not on every input): runtime/c/math.c's
        /// pat_powf32 (CORE-MATH's powf, the same shortcuts).
        pub fn float32_pow(a: f32, b: f32) -> f32 {
            // SAFETY: pat_powf32 is a pure function of its arguments
            unsafe { pat_powf32(a, b) }
        }

        /// CORE-MATH's function of two floats of a std.math name, if it has one.
        fn core_math2(name: &str, a: f64, b: f64) -> Option<f64> {
            match name {
                // SAFETY: CORE-MATH's functions are pure functions of their arguments
                $($name2 => Some(unsafe { $f2(a, b) }),)*
                _ => {
                    let _ = (a, b);
                    None
                }
            }
        }
    };
}

core_math!(
    one:
    ("exp", cr_exp, cr_expf),
    ("expm1", cr_expm1, cr_expm1f),
    ("log", cr_log, cr_logf),
    ("log2", cr_log2, cr_log2f),
    ("log10", cr_log10, cr_log10f),
    ("log1p", cr_log1p, cr_log1pf),
    ("sin", cr_sin, cr_sinf),
    ("cos", cr_cos, cr_cosf),
    ("tan", cr_tan, cr_tanf),
    ("asin", cr_asin, cr_asinf),
    ("acos", cr_acos, cr_acosf),
    ("atan", cr_atan, cr_atanf),
    ("sinh", cr_sinh, cr_sinhf),
    ("cosh", cr_cosh, cr_coshf),
    ("tanh", cr_tanh, cr_tanhf),
    ("cbrt", cr_cbrt, cr_cbrtf),
    ("erf", cr_erf, cr_erff),
    ("erfc", cr_erfc, cr_erfcf),
    ("erfinv", pat_erfinv, pat_erfinvf),
    ("erfcinv", pat_erfcinv, pat_erfcinvf),
    ("ndtr", pat_ndtr, pat_ndtrf),
    ("ndtri", pat_ndtri, pat_ndtrif);
    two:
    ("atan2", cr_atan2),
    ("hypot", cr_hypot),
);

/// The C symbol the compiled code calls for a std.math function computed
/// by a call: CORE-MATH's where it has the function, else libm's of the
/// name.
pub fn math_symbol(name: &str) -> &str {
    CORE_MATH.iter().find(|(n, _, _)| *n == name).map_or(name, |(_, f, _)| f)
}

/// Is this a C function of std.math the compiled code calls that touches
/// no mutable memory (CORE-MATH's, runtime/c/math.c's)?
pub fn is_pure_math_symbol(symbol: &str) -> bool {
    matches!(symbol, "pat_math1_f32" | "pat_pow_float" | "pat_powd" | "pat_powf32" | "cr_pow" | "cr_powf") || CORE_MATH.iter().any(|(_, f, g)| *f == symbol || *g == symbol)
}

/// A one-float std.math function of a float32 (an ndarray[float32]'s
/// element), as runtime/c/math.c computes it for compiled code: CORE-MATH's
/// float32 function where std.math's is CORE-MATH's, else the float
/// function's result rounded to float32.
pub fn math1_f32(name: &str, x: f32) -> f32 {
    let f = MATH1.iter().position(|m| *m == name).expect("a std.math function of one float") as i64;
    // SAFETY: pat_math1_f32 is a pure function of its arguments
    unsafe { pat_math1_f32(f, x as f64) as f32 }
}

/// Is this a std.math function (not a constant)?
pub fn is_math_fn(name: &str) -> bool {
    MATH1.contains(&name) || MATH2.contains(&name) || MATH3.contains(&name) || MATH_PRED.contains(&name)
}

/// A one-float std.math function.
pub fn math1(name: &str, x: f64) -> f64 {
    if let Some(y) = core_math1(name, x) {
        return y;
    }
    match name {
        "sqrt" => x.sqrt(),
        "floor" => x.floor(),
        "fabs" => x.abs(),
        "ceil" => x.ceil(),
        "trunc" => x.trunc(),
        _ => panic!("`{}` is not a std.math function of one float", name),
    }
}

/// A two-float std.math function.
pub fn math2(name: &str, a: f64, b: f64) -> f64 {
    core_math2(name, a, b).expect("a std.math function of two floats")
}

/// A three-float std.math function: `fma(a, b, c)`, a * b + c rounded
/// once.
pub fn math3(_name: &str, a: f64, b: f64, c: f64) -> f64 {
    // (mul_add is the C library's fma, or the processor's)
    #[cfg(windows)]
    return libm::fma(a, b, c);
    #[cfg(not(windows))]
    a.mul_add(b, c)
}

/// `__builtin_fma` of std.math's C code on Windows (runtime/c/win_fma.h):
/// rounded once, which MinGW-w64's `fma` is not.
#[cfg(windows)]
#[no_mangle]
pub extern "C" fn pat_win_fma(x: f64, y: f64, z: f64) -> f64 {
    libm::fma(x, y, z)
}

#[cfg(windows)]
#[no_mangle]
pub extern "C" fn pat_win_fmaf(x: f32, y: f32, z: f32) -> f32 {
    libm::fmaf(x, y, z)
}

/// A std.math float predicate.
pub fn math_pred(name: &str, x: f64) -> bool {
    match name {
        "isnan" => x.is_nan(),
        "isinf" => x.is_infinite(),
        _ => x.is_finite(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// runtime/c/math.c's `pat_math1_f32` switches on a function's
    /// position in MATH1: each position computes the function of its
    /// name (the float function's result, rounded to float32, agrees
    /// within a few float32 ulps).
    #[test]
    fn math1_f32_positions_match_math1() {
        for name in MATH1 {
            for x in [0.37f32, 0.81, -0.23] {
                let want = math1(name, x as f64) as f32;
                let got = math1_f32(name, x);
                let close = (got.is_nan() && want.is_nan()) || (got - want).abs() <= 4.0 * f32::EPSILON * want.abs().max(f32::MIN_POSITIVE);
                assert!(close, "{}({}): pat_math1_f32 gives {}, math1 {}", name, x, got, want);
            }
        }
    }

    /// A value below a float kind's smallest subnormal (not a carried
    /// value) gives its sign, no shift past the word.
    #[test]
    fn float_to_bits_below_the_kind() {
        assert_eq!(Num::F16.float_to_bits(1e-300), 0);
        assert_eq!(Num::F16.float_to_bits(-1e-300), 0x8000);
        assert_eq!(Num::F32.float_to_bits(1e-300), 0);
    }

    #[test]
    fn integers_fit_and_wrap() {
        assert_eq!(Num::U8.fit(255), Some(255));
        assert_eq!(Num::U8.fit(256), None);
        assert_eq!(Num::I8.fit(-128), Some(-128));
        assert_eq!(Num::U64.fit(u64::MAX as i128), Some(-1));
        assert_eq!(Num::U64.value(-1), u64::MAX as i128);
        assert_eq!(Num::U8.wrap(300), 44);
        assert_eq!(Num::I8.wrap(200), -56);
        assert_eq!(Num::U64.wrap(-1), -1);
        use crate::ast::BinOp::*;
        assert_eq!(int_op(Num::U8, Add, 200, 55), Ok(255));
        assert_eq!(int_op(Num::U8, Add, 200, 56), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::U64, Mul, 1 << 62, 2), Ok(i64::MIN));
        assert_eq!(int_op(Num::U64, Mul, 1 << 62, 4), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::I8, Div, -128, -1), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::I8, FloorDiv, -128, -1), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::I8, FloorDiv, -7, 2), Ok(-4));
        assert_eq!(int_op(Num::I8, Mod, -7, 2), Ok(1));
        assert_eq!(int_op(Num::I8, Mod, 7, -2), Ok(-1));
        assert_eq!(int_op(Num::U64, FloorDiv, -1, 2), Ok(i64::MAX));
        assert_eq!((float_floor_div(1.0, 0.1), float_mod(-7.5, 2.0), float_mod(7.5, -2.0)), (9.0, 0.5, -0.5));
        assert_eq!(int_op(Num::U8, Sub, 1, 2), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::I8, Pow, -2, 7), Ok(-128));
        assert_eq!(int_op(Num::U8, Pow, 2, 8), Err(NumErr::Overflow));
        assert_eq!(int_op(Num::U8, Pow, 1, 300), Ok(1));
        assert_eq!(int_op(Num::U64, Shl, 3, 63), Ok(i64::MIN));
        assert_eq!(int_op(Num::U8, Shl, 0b1100_0001, 2), Ok(0b0000_0100));
        assert_eq!(int_op(Num::U8, Shl, 1, 8), Err(NumErr::Shift));
        assert_eq!(shift(Num::U64, false, -1, 60), Ok(15));
        assert_eq!(shift(Num::I8, false, -128, 7), Ok(-1));
        assert_eq!(wrapping(Num::U8, Add, 200, 100), 44);
        assert_eq!(wrapping(Num::U64, Mul, -1, -1), 1);
        assert_eq!(from_float(Num::U8, 255.9), Ok(255));
        assert_eq!(from_float(Num::U8, -0.5), Ok(0));
        assert_eq!(from_float(Num::U8, 256.0), Err(NumErr::Overflow));
        assert_eq!(from_float(Num::U64, 1.8e19), Ok(18000000000000000000u64 as i64));
    }

    #[test]
    fn floats_round_to_their_width() {
        assert_eq!(Num::F32.round(0.1), 0.1f32 as f64);
        assert_eq!(Num::F16.round(1.0 + 2f64.powi(-11)), 1.0); // a tie: to even
        assert_eq!(Num::F16.round(1.0 + 3.0 * 2f64.powi(-11)), 1.0 + 2f64.powi(-9));
        assert_eq!(Num::F16.round(65519.0), 65504.0);
        assert_eq!(Num::F16.round(65520.0), f64::INFINITY);
        assert_eq!(Num::F16.round(2f64.powi(-24)), 2f64.powi(-24));
        assert_eq!(Num::BF16.round(1.0 + 2f64.powi(-8)), 1.0);
        assert_eq!(Num::BF16.round(3.14159), 3.140625);
        assert_eq!(Num::F16.display_float(Num::F16.round(0.1)), "0.1");
        assert_eq!(Num::F32.display_float(Num::F32.round(0.1)), "0.1");
        assert_eq!(Num::BF16.display_float(3.140625), "3.14");
        assert_eq!(Num::F32.display_float(2.0), "2.0");
    }
}
