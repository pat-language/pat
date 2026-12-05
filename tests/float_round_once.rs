//! A conversion to a narrower float rounds once, from the exact input, to
//! the nearest value, ties to even.

use std::process::Command;

/// The float kinds a conversion can narrow to: name, fraction bits,
/// smallest normal exponent, largest finite value.
const KINDS: [(&str, u32, i32, f64); 3] =
    [("float32", 23, -126, f32::MAX as f64), ("float16", 10, -14, 65504.0), ("bfloat16", 7, -126, 3.3895313892515355e38)];

/// The value of `kind` nearest to `mant * 2^exp` (ties to even, beyond the
/// largest finite value infinity), from the exact value: the candidates
/// are cut out of the integer, no float is rounded on the way.
fn nearest_to(neg: bool, mant: u128, exp: i32, kind: usize) -> f64 {
    let (_, m, emin, max) = KINDS[kind];
    let sign = |x: f64| if neg { -x } else { x };
    if mant == 0 {
        return sign(0.0);
    }
    let top = 127 - mant.leading_zeros() as i32;
    let ulp = (top + exp).max(emin) - m as i32;
    let r = if exp >= ulp {
        mant as f64 * 2f64.powi(exp)
    } else {
        let drop = (ulp - exp) as u32;
        // mant < 2^64: from 100 dropped bits on it is below half a unit
        let q = if drop > 100 {
            0
        } else {
            let (q, rem, half) = (mant >> drop, mant & ((1u128 << drop) - 1), 1u128 << (drop - 1));
            if rem > half || (rem == half && q & 1 == 1) {
                q + 1
            } else {
                q
            }
        };
        q as f64 * 2f64.powi(ulp)
    };
    sign(if r > max { f64::INFINITY } else { r })
}

fn nearest_to_int(v: i128, kind: usize) -> f64 {
    nearest_to(v < 0, v.unsigned_abs(), 0, kind)
}

fn nearest_to_f64(x: f64, kind: usize) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let bits = x.to_bits();
    let (biased, frac) = ((bits >> 52) as i32 & 0x7ff, bits & ((1 << 52) - 1));
    let (mant, exp) = if biased == 0 { (frac, -1074) } else { (frac | 1 << 52, biased - 1075) };
    nearest_to(x < 0.0, mant as u128, exp, kind)
}

/// The test's xorshift: the program's `rands`.
fn rands(n: usize) -> Vec<u64> {
    let mut x: u64 = 88172645463325252;
    (0..n)
        .map(|i| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x >> (i % 48)
        })
        .collect()
}

/// The integers near the middle of two neighbours of a float with `m`
/// fraction bits, for each binade from 2^(m+1) to 2^top: the middle and
/// the integers beside it, above the lower neighbour by 0, 1 and 2^m - 1
/// units (an even mantissa, an odd one, the binade's last).
fn mids(m: u32, top: u32, signed: bool) -> Vec<i128> {
    let mut out = Vec::new();
    for e in m + 1..top {
        let (base, ulp) = (1i128 << e, 1i128 << (e - m));
        for k in [0, 1, (1i128 << m) - 1] {
            for d in 0..3 {
                let x = base + k * ulp + ulp / 2 + d - 1;
                out.push(x);
                if signed {
                    out.push(-x);
                }
            }
        }
    }
    out
}

/// The doubles near the middle of two neighbours of a float with `m`
/// fraction bits in the binades 2^lo .. 2^hi, a double above and below
/// each, with their negations: the program's `mids_f`.
fn float_mids(m: u32, lo: i32, hi: i32) -> Vec<f64> {
    let mut out = Vec::new();
    for e in lo..hi {
        let p = 2f64.powi(e);
        let u = p * 0.5f64.powi(52);
        for k in [0u64, 1, (1 << m) - 1] {
            let x = p * (1.0 + (k as f64 + 0.5) / (1u64 << m) as f64);
            for d in [-1.0, 0.0, 1.0] {
                out.push(x + u * d);
                out.push(-(x + u * d));
            }
        }
    }
    out
}

const SPECIALS: [f64; 21] = [
    0.1,
    0.2,
    1.0 / 3.0,
    65504.0,
    65519.99,
    65520.0,
    65520.00000000001,
    6.1e-5,
    5.96e-8,
    2.98e-8,
    2.9802322387695312e-8,
    3e-8,
    1e-40,
    1e-45,
    7.006492321624085e-46,
    7.006492321624086e-46,
    3.4028235677973366e38,
    3.4028234663852886e38,
    3.3895313892515355e38,
    3.3961775292304088e38,
    1e39,
];

/// The doubles the program's `floats()` makes: the middles of the three
/// kinds over a few binades, the specials with their negations, 60
/// products of a random 53-bit integer and a power of two.
fn floats() -> Vec<f64> {
    let mut out = Vec::new();
    for m in [7u32, 10, 23] {
        for (lo, hi) in [(-27, -9), (-3, 3), (10, 18), (125, 130)] {
            out.extend(float_mids(m, lo, hi));
        }
    }
    for x in SPECIALS {
        out.push(x);
        out.push(-x);
    }
    for (i, r) in rands(60).into_iter().enumerate() {
        out.push(((r >> 11) as f64) * 0.5f64.powi(100 - 3 * i as i32));
    }
    out
}

const HEAD: &str = r#""""Conversions to a narrow float round once."""

SPECIALS = [@SPECIALS@]


def mids_u(m: int, top: int) -> list[uint64]:
    """The uint64 values near the middle of two neighbours of a float.

    m: the float's fraction bits.
    top: one past the last binade, as a power of two.
    returns: for each binade, the middle and the values beside it.
    """
    var out: list[uint64] = []
    for e in range(m + 1, top):
        base = uint64(1) << e
        ulp = uint64(1) << (e - m)
        for k in [uint64(0), uint64(1), (uint64(1) << m) - uint64(1)]:
            for d in [uint64(0), uint64(1), uint64(2)]:
                out.append(base + k * ulp + ulp // uint64(2) + d - uint64(1))
    return out


def mids_i(m: int, top: int) -> list[int]:
    """The int values near the middle of two neighbours of a float, with their negations.

    m: the float's fraction bits.
    top: one past the last binade, as a power of two.
    returns: for each binade, the middle and the values beside it.
    """
    var out: list[int] = []
    for e in range(m + 1, top):
        base = 1 << e
        ulp = 1 << (e - m)
        for k in [0, 1, (1 << m) - 1]:
            for d in [0, 1, 2]:
                x = base + k * ulp + ulp // 2 + d - 1
                out.append(x)
                out.append(-x)
    return out


def mids_f(m: int, lo: int, hi: int) -> list[float]:
    """The doubles near the middle of two neighbours of a float, with their negations.

    m: the float's fraction bits.
    lo: the first binade, as a power of two.
    hi: one past the last binade.
    returns: for each binade, the middle and the doubles beside it.
    """
    var out: list[float] = []
    for e in range(lo, hi):
        p = 2.0 ** e
        u = p * 0.5 ** 52
        for k in [0, 1, (1 << m) - 1]:
            x = p * (1.0 + (float(k) + 0.5) / float(1 << m))
            for d in [-1, 0, 1]:
                out.append(x + u * float(d))
                out.append(-(x + u * float(d)))
    return out


def rands(n: int) -> list[uint64]:
    """A xorshift sequence, each value shifted right by a varying count.

    n: how many.
    returns: the values.
    """
    var out: list[uint64] = []
    var x = uint64(88172645463325252)
    for i in range(n):
        x = x ^ (x << 13)
        x = x ^ (x >> 7)
        x = x ^ (x << 17)
        out.append(x >> (i % 48))
    return out


def rand_ints(n: int) -> list[int]:
    """Signed ints from the xorshift sequence.

    n: how many.
    returns: the values, each negated when the sequence's value is odd.
    """
    var out: list[int] = []
    for r in rands(n):
        if r % uint64(2) == uint64(0):
            out.append(int(r >> uint64(1)))
        else:
            out.append(-int(r >> uint64(1)))
    return out


def floats() -> list[float]:
    """The doubles to convert.

    returns: the middles, the specials and the random ones.
    """
    var out: list[float] = []
    for m in [7, 10, 23]:
        out.extend(mids_f(m, -27, -9))
        out.extend(mids_f(m, -3, 3))
        out.extend(mids_f(m, 10, 18))
        out.extend(mids_f(m, 125, 130))
    for x in SPECIALS:
        out.append(x)
        out.append(-x)
    var i = 0
    for r in rands(60):
        out.append(float(int(r >> uint64(11))) * 0.5 ** (100 - 3 * i))
        i += 1
    return out


"#;

/// `float32`, `float16` and `bfloat16` of an `int`, a `uint64`, an
/// `int32`, a `uint32`, a `float` and each narrower float round once, to
/// the nearest value of the exact input, ties to even, in every mode: the
/// conversion of a value at run time (integers and doubles near the middle
/// of two neighbours, their ends, a xorshift) and of a literal (as an
/// argument, as a typed binding), each compared with the value computed
/// here from the exact input. A conversion through a double rounds a
/// 64-bit integer twice (`2^63 + 2^39 + 1` is `2^63 + 2^40` as a float32).
#[test]
fn conversions_to_a_narrow_float_round_once() {
    let dir = std::env::temp_dir().join(format!("pat_round_once_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let specials: Vec<String> = SPECIALS.iter().map(|x| format!("{:?}", x)).collect();
    let mut src = HEAD.replace("@SPECIALS@", &specials.join(", "));
    let mut want: Vec<f64> = Vec::new();
    let ms = [7u32, 10, 23];
    let rs = rands(60);
    let ends_u: Vec<u64> = vec![0, 1, 2, 16777217, 65519, 65520, 65521, 9007199254740993, 9223372036854775808, 9223372586610589697, 9223372586610589695, u64::MAX - 1, u64::MAX];
    let ends_i: Vec<i64> = vec![i64::MIN, i64::MIN + 1, -4611686018427387905, -16777217, -65520, -1, 0, 1, 65520, 16777217, 9007199254740993, i64::MAX - 1, i64::MAX];
    let lit = |i: i64| if i == i64::MIN { "-9223372036854775807 - 1".to_string() } else { i.to_string() };
    src += "def main():\n    \"\"\"Run.\"\"\"\n";
    // a list: the middles for each kind, then the rest, then the ends
    let list = |name: &str, f: &str, top: u32, rest: Option<&str>, ends: Vec<String>| -> String {
        let mut calls: Vec<String> = ms.iter().map(|m| format!("{}({}, {})", f, m, top)).collect();
        calls.extend(rest.map(String::from));
        let mut out = format!("    var {} = {}\n", name, calls[0]);
        for c in &calls[1..] {
            out += &format!("    {}.extend({})\n", name, c);
        }
        out + &format!("    {}.extend([{}])\n", name, ends.join(", "))
    };
    src += &list("u64s", "mids_u", 64, Some("rands(60)"), ends_u.iter().map(|u| format!("uint64({})", u)).collect());
    src += &list("i64s", "mids_i", 63, Some("rand_ints(60)"), ends_i.iter().map(|&i| lit(i)).collect());
    src += &list("i32s", "mids_i", 31, None, ["-2147483648", "-2147483647", "-1", "0", "1", "2147483646", "2147483647"].map(String::from).to_vec());
    src += &list("u32s", "mids_u", 32, None, ["0", "1", "4294967294", "4294967295"].map(String::from).to_vec());
    src += "    var fs = floats()\n";
    let mut u64s: Vec<i128> = ms.iter().flat_map(|&m| mids(m, 64, false)).collect();
    u64s.extend(rs.iter().map(|&r| r as i128));
    u64s.extend(ends_u.iter().map(|&u| u as i128));
    let mut i64s: Vec<i128> = ms.iter().flat_map(|&m| mids(m, 63, true)).collect();
    i64s.extend(rs.iter().map(|&r| if r % 2 == 0 { (r >> 1) as i128 } else { -((r >> 1) as i128) }));
    i64s.extend(ends_i.iter().map(|&i| i as i128));
    let mut i32s: Vec<i128> = ms.iter().flat_map(|&m| mids(m, 31, true)).collect();
    i32s.extend([-2147483648, -2147483647, -1, 0, 1, 2147483646, 2147483647]);
    let mut u32s: Vec<i128> = ms.iter().flat_map(|&m| mids(m, 32, false)).collect();
    u32s.extend([0, 1, 4294967294, 4294967295]);
    let fs = floats();
    for (k, (name, ..)) in KINDS.iter().enumerate() {
        for (list, conv, vals) in [("u64s", "", &u64s), ("i64s", "", &i64s), ("i32s", "int32", &i32s), ("u32s", "uint32", &u32s)] {
            let arg = if conv.is_empty() { "x".to_string() } else { format!("{}(x)", conv) };
            src += &format!("    for x in {}:\n        print(float({}({})))\n", list, name, arg);
            want.extend(vals.iter().map(|&v| nearest_to_int(v, k)));
        }
        // a float, and each narrower float, to this kind
        for (via, conv) in ["", "float32", "float16", "bfloat16"].iter().enumerate() {
            if conv == name {
                continue;
            }
            let arg = if conv.is_empty() { "x".to_string() } else { format!("{}(x)", conv) };
            src += &format!("    for x in fs:\n        print(float({}({})))\n", name, arg);
            want.extend(fs.iter().map(|&x| if via == 0 { nearest_to_f64(x, k) } else { nearest_to_f64(nearest_to_f64(x, via - 1), k) }));
        }
    }
    // literals, converted where the program is compiled
    let lits: [u64; 8] =
        [9223372586610589697, 9223372586610589696, 9223372586610589695, 9223372036854775808 + (1 << 39) + 1, 9007199791611905, 9295429630892703745, 18446744073709551615, 16777217];
    let mut n_var = 0;
    for n in lits {
        for (k, (name, ..)) in KINDS.iter().enumerate() {
            let w = nearest_to_int(n as i128, k);
            n_var += 1;
            src += &format!("    print(float({}(uint64({}))))\n    print(float({}({})))\n    var t{}: {} = {}\n    print(float(t{}))\n", name, n, name, n, n_var, name, n, n_var);
            want.extend([w, w, w]);
            if n <= 9223372036854775808 {
                n_var += 1;
                src += &format!("    print(float({}(-{})))\n    var t{}: {} = -{}\n    print(float(t{}))\n", name, n, n_var, name, n, n_var);
                let w = nearest_to_int(-(n as i128), k);
                want.extend([w, w]);
            }
        }
    }
    for x in [0.1, 0.2, 65519.99, 65520.0, 2.9802322387695312e-8, 3.4028235677973366e38, 1e39, 16777217.000000004] {
        for (k, (name, ..)) in KINDS.iter().enumerate() {
            let w = nearest_to_f64(x, k);
            n_var += 1;
            src += &format!("    print(float({}({:?})))\n    var t{}: {} = {:?}\n    print(float(t{}))\n", name, x, n_var, name, x, n_var);
            want.extend([w, w]);
        }
    }
    // the reference agrees with the hardware where the hardware has the kind
    for &x in fs.iter() {
        assert_eq!(nearest_to_f64(x, 0).to_bits(), (x as f32 as f64).to_bits(), "{:e}", x);
    }
    for &v in u64s.iter().chain(i64s.iter()) {
        let h = if v < 0 { v as i64 as f32 } else { v as u64 as f32 };
        assert_eq!(nearest_to_int(v, 0), h as f64, "{}", v);
    }
    assert_eq!(nearest_to_int(9223372036854775808 + (1 << 39) + 1, 0), 9223372036854775808.0 + 1099511627776.0);
    std::fs::write(dir.join("r.pat"), &src).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<f64> = text.lines().map(|l| l.parse::<f64>().unwrap_or_else(|_| panic!("{}: {:?}", label, l))).collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g.to_bits(), w.to_bits(), "{}: line {} prints {:e}, the nearest is {:e}", label, i + 1, g, w);
        }
    };
    for args in [&["run", "r.pat"][..], &["run", "--interp", "r.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        check(&format!("{:?}", args), &st.stdout);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["r.pat", "-o", "rbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("rbin")).output().unwrap();
        check(&format!("patc {:?}", rel), &run.stdout);
    }
    // the wasm target, where wasmtime and the WASI toolchain are installed
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["r.pat", "-o", "r.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "r.wasm"]).current_dir(&dir).output().unwrap();
            check("wasm", &run.stdout);
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
