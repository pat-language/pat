//! std.math's `log` is correctly rounded — the exact natural logarithm
//! rounded to the nearest float, ties to even — in every mode (CORE-MATH's
//! cr_log and cr_logf, runtime/vendor/core-math): checked bit for bit
//! against an oracle of its own here (fixed point at 2^-320, ln x = e ln 2
//! + 2 atanh((m - 1) / (m + 1)), which says so when it cannot decide a
//! rounding). The oracle was checked against MPFR on every input of
//! CORE-MATH's worst-case file, 2,000,000 random doubles and 1,000,000
//! random float32 values, with no difference.

use std::process::Command;

/// A nonnegative fixed-point number: six 64-bit limbs, least significant
/// first, of which the five low ones are the fraction (2^-320 units).
type Fix = [u64; 6];
const FRAC_LIMBS: usize = 5;

fn fx_add(a: &Fix, b: &Fix) -> Fix {
    let mut r = [0u64; 6];
    let mut c = 0u128;
    for i in 0..6 {
        let s = a[i] as u128 + b[i] as u128 + c;
        r[i] = s as u64;
        c = s >> 64;
    }
    assert_eq!(c, 0, "fixed-point overflow");
    r
}

/// a - b, a >= b.
fn fx_sub(a: &Fix, b: &Fix) -> Fix {
    let mut r = [0u64; 6];
    let mut borrow = 0i128;
    for i in 0..6 {
        let d = a[i] as i128 - b[i] as i128 - borrow;
        r[i] = d as u64;
        borrow = (d < 0) as i128;
    }
    assert_eq!(borrow, 0, "fixed-point subtraction below zero");
    r
}

fn fx_lt(a: &Fix, b: &Fix) -> bool {
    for i in (0..6).rev() {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    false
}

/// a * b, truncated to 2^-320.
fn fx_mul(a: &Fix, b: &Fix) -> Fix {
    let mut p = [0u64; 12];
    for i in 0..6 {
        let mut c = 0u128;
        for j in 0..6 {
            let t = a[i] as u128 * b[j] as u128 + p[i + j] as u128 + c;
            p[i + j] = t as u64;
            c = t >> 64;
        }
        p[i + 6] = c as u64;
    }
    assert!(p[11] == 0, "fixed-point overflow");
    let mut r = [0u64; 6];
    r.copy_from_slice(&p[FRAC_LIMBS..FRAC_LIMBS + 6]);
    r
}

fn fx_mul_small(a: &Fix, k: u64) -> Fix {
    let mut r = [0u64; 6];
    let mut c = 0u128;
    for i in 0..6 {
        let t = a[i] as u128 * k as u128 + c;
        r[i] = t as u64;
        c = t >> 64;
    }
    assert_eq!(c, 0, "fixed-point overflow");
    r
}

/// a / d, truncated.
fn fx_div_small(a: &Fix, d: u64) -> Fix {
    let mut r = [0u64; 6];
    let mut rem = 0u128;
    for i in (0..6).rev() {
        let cur = (rem << 64) | a[i] as u128;
        r[i] = (cur / d as u128) as u64;
        rem = cur % d as u128;
    }
    r
}

/// atanh(s) for 0 <= s <= 1/3: s + s^3/3 + s^5/5 + ...
fn fx_atanh(s: &Fix) -> Fix {
    let s2 = fx_mul(s, s);
    let mut t = *s;
    let mut sum = *s;
    let mut k = 1u64;
    loop {
        t = fx_mul(&t, &s2);
        if t == [0; 6] {
            return sum;
        }
        sum = fx_add(&sum, &fx_div_small(&t, 2 * k + 1));
        k += 1;
    }
}

/// num / den as a fixed-point number (num < 2^64, den < 2^64).
fn fx_ratio(num: u64, den: u64) -> Fix {
    let mut a = [0u64; 6];
    a[FRAC_LIMBS] = num;
    fx_div_small(&a, den)
}

/// ln 2 = 2 atanh(1/3).
fn fx_ln2() -> Fix {
    static LN2: std::sync::OnceLock<Fix> = std::sync::OnceLock::new();
    *LN2.get_or_init(|| fx_mul_small(&fx_atanh(&fx_ratio(1, 3)), 2))
}

/// ln(x) of a positive finite double, to within 2^-299 (a sign and a
/// magnitude): x = m 2^e with sqrt(1/2) <= m < sqrt(2), ln x = e ln 2 +
/// 2 atanh((m - 1) / (m + 1)).
fn ln_fix(x: f64) -> (bool, Fix) {
    assert!(x > 0.0 && x.is_finite());
    let bits = x.to_bits();
    let (mut mant, mut e) = ((bits & ((1 << 52) - 1)) | (1 << 52), ((bits >> 52) & 0x7ff) as i64 - 1023);
    if bits >> 52 == 0 {
        // subnormal: normalized to 53 bits
        mant = bits;
        e = -1022;
        while mant >> 52 == 0 {
            mant <<= 1;
            e -= 1;
        }
    }
    // m = mant / 2^52 in [1, 2); halved above sqrt(2)
    let big = (mant as u128) * (mant as u128) >= 1u128 << 105;
    let (num_neg, num, den) = if big {
        e += 1;
        (true, (1u64 << 53) - mant, mant + (1 << 53))
    } else {
        (false, mant - (1 << 52), mant + (1 << 52))
    };
    let a = fx_mul_small(&fx_atanh(&fx_ratio(num, den)), 2);
    let p = fx_mul_small(&fx_ln2(), e.unsigned_abs());
    let (pn, an) = (e < 0, num_neg);
    if pn == an {
        (pn, fx_add(&p, &a))
    } else if fx_lt(&p, &a) {
        (an, fx_sub(&a, &p))
    } else {
        (pn, fx_sub(&p, &a))
    }
}

/// The oracle's error bound, in 2^-320 units (it is below 2^21).
const FIX_ERR: u32 = 22;

/// A fixed-point magnitude rounded to `prec` significant bits, to the
/// nearest (no tie can occur: a value closer to a midpoint than the
/// oracle's error panics): the significand and the exponent of its
/// leading bit.
fn round_fix(m: &Fix, prec: u32) -> (u64, i64) {
    let top = (0..6).rev().find(|&i| m[i] != 0).expect("zero has no rounding");
    let t = top as u32 * 64 + 63 - m[top].leading_zeros();
    let shift = t + 1 - prec;
    assert!(shift > FIX_ERR + 2);
    let bit = |k: u32| (m[(k / 64) as usize] >> (k % 64)) & 1;
    let mut q = 0u64;
    for k in (shift..=t).rev() {
        q = (q << 1) | bit(k);
    }
    // the remainder below the kept bits against half a unit: decided
    // when they differ above the error bound
    let half = bit(shift - 1) == 1;
    let rest_all = |v: u64| (FIX_ERR..shift - 1).all(|k| bit(k) == v);
    if (half && rest_all(0)) || (!half && rest_all(1)) {
        panic!("the oracle cannot decide the rounding");
    }
    if half {
        q += 1;
    }
    let mut lead = t as i64 - 320;
    if q >> prec != 0 {
        q >>= 1;
        lead += 1;
    }
    (q, lead)
}

/// The correctly rounded ln(x) of a double: the IEEE rules at the edges.
fn ln_ref(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x == f64::INFINITY {
        return x;
    }
    if x == 1.0 {
        return 0.0;
    }
    let (neg, m) = ln_fix(x);
    let (q, lead) = round_fix(&m, 53);
    let b = ((lead + 1023) as u64) << 52 | (q & ((1 << 52) - 1));
    f64::from_bits(b | (neg as u64) << 63)
}

/// The correctly rounded ln(x) of a float32.
fn lnf_ref(x: f32) -> f32 {
    if x.is_nan() || x < 0.0 {
        return f32::NAN;
    }
    if x == 0.0 {
        return f32::NEG_INFINITY;
    }
    if x == f32::INFINITY {
        return x;
    }
    if x == 1.0 {
        return 0.0;
    }
    let (neg, m) = ln_fix(x as f64);
    let (q, lead) = round_fix(&m, 24);
    let b = ((lead + 127) as u32) << 23 | (q as u32 & ((1 << 23) - 1));
    f32::from_bits(b | (neg as u32) << 31)
}

/// A line of CORE-MATH's worst-case file: a hexadecimal float
/// (`0x1.a6ae5142326b5p+0`, `+0x.fffffffffffffp-1022`), a decimal integer
/// (`+1`, `-0`) or a special (`+inf`, `-nan`); None for a signaling NaN
/// (no program can spell one).
fn wc_value(s: &str) -> Option<f64> {
    let (neg, body) = match s.as_bytes()[0] {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let sign = |x: f64| if neg { -x } else { x };
    match body {
        "snan" => return None,
        "nan" => return Some(f64::NAN),
        "inf" => return Some(sign(f64::INFINITY)),
        _ => {}
    }
    let Some(hex) = body.strip_prefix("0x") else {
        return Some(sign(body.parse::<u64>().unwrap_or_else(|_| panic!("{}", s)) as f64));
    };
    let (digits, exp) = match hex.split_once('p') {
        Some((d, e)) => (d, e.parse::<i32>().unwrap()),
        None => (hex, 0),
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let m = u64::from_str_radix(&format!("{}{}", int, frac), 16).unwrap();
    assert!(m < 1 << 60, "{}", s);
    // m 2^(exp - 4 frac digits), scaled in steps that stay exact
    let mut x = m as f64;
    let mut e = exp - 4 * frac.len() as i32;
    while e != 0 {
        let k = e.clamp(-1000, 1000);
        x *= 2f64.powi(k);
        e -= k;
    }
    Some(sign(x))
}

/// The inputs of CORE-MATH's worst cases for log (src/binary64/log/log.wc,
/// tests/data/log/log.wc.gz): hard to round, the exact logarithm
/// extremely close to a double or to the middle of two.
fn worst_cases() -> Vec<f64> {
    let gz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/log/log.wc.gz");
    let out = Command::new("gzip").arg("-dc").arg(&gz).output().expect("gzip");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 134_960, "the worst-case file's inputs");
    lines.iter().filter_map(|l| wc_value(l)).collect()
}

/// The test's xorshift.
fn rands(n: usize, seed: u64) -> Vec<u64> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        })
        .collect()
}

/// A float as the program reads it (`float(s)`), exactly.
fn spell(x: f64) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else {
        format!("{:?}", x)
    }
}

/// The program: `log` of the doubles of x64.txt (each as a float, then
/// the whole as an ndarray[float]) and of the float32 values of x32.txt (an
/// ndarray[float32], then a transposed view of it: elements not
/// contiguous), after the literals' (where the compiler sees a constant).
const HEAD: &str = r#""""log of every input, in every mode."""

from std.fs import read_file


def floats(path: str) -> list[float] throws IoError:
    """The floats of a file, one a line.

    path: the file.
    returns: the values.
    throws IoError: the file cannot be read.
    """
    var out: list[float] = []
    for line in read_file(path)?.split("\n"):
        if line != "":
            out.append(float(line))
    return out


def main() throws IoError:
    """Print each logarithm.

    throws IoError: an input file cannot be read.
    """
"#;

const TAIL: &str = r#"    var xs = floats("x64.txt")
    for x in xs:
        print(log(x))
    var a: ndarray[float, 1] = ndarray(xs)
    var la = log(a)
    for i in range(len(xs)):
        print(la[i])
    var fs: list[float32] = []
    for v in floats("x32.txt"):
        fs.append(float32(v))
    var b: ndarray[float32, 1] = ndarray(fs)
    var lb = log(b)
    for i in range(len(fs)):
        print(float(lb[i]))
    var h = len(fs) // 2
    var m: ndarray[float32, 2] = b.reshape((2, h))
    var lm = log(m.transpose())
    for j in range(h):
        for i in range(2):
            print(float(lm[j, i]))
"#;

/// `log(x)` is the correctly rounded natural logarithm in the interpreter,
/// the JIT, a Cranelift build, an LLVM build and on wasm: every input of
/// CORE-MATH's worst-case file (134,960 lines, the signaling NaNs left
/// out), the special values (as literals and as values read at run time),
/// random doubles over every binade and near 1, and float32 elements of an
/// ndarray (random ones, and the 8 whose double logarithm lies on the
/// middle of two float32 values: rounding the double again misses 5).
#[test]
fn log_is_correctly_rounded_in_every_mode() {
    let dir = std::env::temp_dir().join(format!("pat_log_cr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // the doubles: the worst cases, the specials, random ones
    let mut xs = worst_cases();
    let wc = xs.len();
    let specials = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::MIN_POSITIVE,
        f64::MIN_POSITIVE - 5e-324,
        5e-324,
        -5e-324,
        1e-310,
        f64::MAX,
        -f64::MAX,
        1.0000000000000002,
        0.9999999999999999,
        2.0,
        0.5,
        std::f64::consts::E,
        10.0,
    ];
    xs.extend(specials);
    for (i, r) in rands(40_000, 88172645463325252).into_iter().enumerate() {
        xs.push(match i % 4 {
            // a positive finite double of any binade, subnormals included
            0 | 1 => f64::from_bits(r % 0x7ff0_0000_0000_0000),
            // within 2^-9 of 1 (CORE-MATH's path near 1)
            2 => f64::from_bits(0x3fef_8000_0000_0000 + r % (0x3ff0_0800_0000_0000 - 0x3fef_8000_0000_0000)),
            _ => 0.5 + (r >> 11) as f64 * 2f64.powi(-53) * 3.5,
        });
    }
    // the float32 values: the double-rounding midpoints, specials, random
    let mut fs: Vec<f32> = [0x1f116ab8u32, 0x3c413d3a, 0x41178feb, 0x4c5d65a5, 0x4d604ebe, 0x65d890d3, 0x66a8c860, 0x6f31a8ec].iter().map(|&b| f32::from_bits(b)).collect();
    fs.extend([0.0, -0.0, 1.0, -1.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, 1e-45, f32::MAX]);
    fs.extend(rands(20_000, 2463534242).into_iter().map(|r| f32::from_bits((r >> 32) as u32 % 0x7f80_0000)));
    if fs.len() % 2 == 1 {
        fs.push(3.0);
    }
    // the literals: the specials where the compiler sees them
    let lits = [
        ("0.0", 0.0),
        ("-0.0", -0.0),
        ("1.0", 1.0),
        ("-1.0", -1.0),
        ("inf", f64::INFINITY),
        ("-inf", f64::NEG_INFINITY),
        ("nan", f64::NAN),
        ("2.2250738585072014e-308", f64::MIN_POSITIVE),
        ("2.225073858507201e-308", f64::MIN_POSITIVE - 5e-324),
        ("5e-324", 5e-324),
        ("1.7976931348623157e308", f64::MAX),
        ("0.9999999999999999", 0.9999999999999999),
        ("10.0", 10.0),
        // worst cases (CORE-MATH's file): log(x) a hair from a midpoint
        ("0x1.a6ae5142326b5p+0", 0.0),
        ("0x1.62a88613629b6p+678", 0.0),
    ];
    let mut src = HEAD.to_string();
    let mut want: Vec<f64> = Vec::new();
    for (text, x) in lits {
        let x = if text.starts_with("0x") { wc_value(text).unwrap() } else { x };
        src += &format!("    print(log({}))\n", spell(x));
        want.push(ln_ref(x));
    }
    src += TAIL;
    want.extend(xs.iter().map(|&x| ln_ref(x)));
    want.extend(xs.iter().map(|&x| ln_ref(x)));
    want.extend(fs.iter().map(|&x| lnf_ref(x) as f64));
    let h = fs.len() / 2;
    for j in 0..h {
        for i in 0..2 {
            want.push(lnf_ref(fs[i * h + j]) as f64);
        }
    }
    // how many the system's libm misses (it is not correctly rounded)
    let libm = xs[..wc].iter().filter(|&&x| x > 0.0 && x.is_finite() && x.ln().to_bits() != ln_ref(x).to_bits()).count();
    eprintln!("the system's log differs from the correctly rounded one on {} of the {} worst cases", libm, wc);
    let lines = |v: &mut dyn Iterator<Item = String>| v.collect::<Vec<_>>().join("\n") + "\n";
    std::fs::write(dir.join("x64.txt"), lines(&mut xs.iter().map(|&x| spell(x)))).unwrap();
    std::fs::write(dir.join("x32.txt"), lines(&mut fs.iter().map(|&x| spell(x as f64)))).unwrap();
    std::fs::write(dir.join("l.pat"), &src).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<f64> = text.lines().map(|l| l.parse::<f64>().unwrap_or_else(|_| panic!("{}: {:?}", label, l))).collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert!(g.to_bits() == w.to_bits() || (g.is_nan() && w.is_nan()), "{}: line {} prints {:e}, the correctly rounded log is {:e}", label, i + 1, g, w);
        }
    };
    for args in [&["run", "l.pat"][..], &["run", "--interp", "l.pat"][..]] {
        // (Windows has the interpreter only)
        if cfg!(windows) && args[1] != "--interp" {
            continue;
        }
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        check(&format!("{:?}", args), &st.stdout);
    }
    if cfg!(windows) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["l.pat", "-o", "lbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("lbin")).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "patc {:?}: {}", rel, String::from_utf8_lossy(&run.stderr));
        check(&format!("patc {:?}", rel), &run.stdout);
    }
    // the wasm target, where wasmtime and the WASI toolchain are installed
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["l.pat", "-o", "l.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "l.wasm"]).current_dir(&dir).output().unwrap();
            assert!(run.status.success(), "wasm: {}", String::from_utf8_lossy(&run.stderr));
            check("wasm", &run.stdout);
        } else {
            // skipped only where the toolchain is missing: a failed link fails
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
