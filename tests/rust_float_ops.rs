//! std.math's `round_half_away` and `saturating_int` .. `saturating_uint64`
//! give Rust's `f64::round` and `as` conversions: this test's own Rust
//! computes them for each float, a pat program prints them, in the
//! interpreter, the JIT, Cranelift, LLVM and wasm.

use std::process::Command;

/// `x.round()` in integers, the bits below 1 added a half and cleared:
/// Rust takes the C library's `round`, and MinGW-w64's errs on some of these
/// floats.
fn round(x: f64) -> f64 {
    let (sign, u) = (x.to_bits() & 1 << 63, x.to_bits() & !(1 << 63));
    let e = (u >> 52) as i64 - 1023;
    let r = match e {
        52.. => u, // an integer already, an infinity, NaN
        0..=51 => {
            let below = (1u64 << (52 - e)) - 1;
            (u + (1u64 << (51 - e))) & !below
        }
        -1 => 1f64.to_bits(),
        _ => 0,
    };
    f64::from_bits(sign | r)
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

/// The floats: the ties and near-ties of rounding, each integer type's
/// ends and their neighbours, the specials, random bit patterns and
/// random values at the integer types' scales.
fn floats() -> Vec<f64> {
    let mut out = vec![
        0.0,
        0.5,
        1.5,
        2.5,
        3.5,
        0.49999999999999994,
        1.4999999999999998,
        0.5000000000000001,
        4503599627370495.5,
        4503599627370496.0,
        4503599627370497.0,
        9007199254740993.0,
        700420.7021791767,
        0.4,
        1e300,
        5e-324,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NAN,
    ];
    let ends: [f64; 9] = [128.0, 256.0, 32768.0, 65536.0, 2147483648.0, 4294967296.0, 9223372036854775808.0, 18446744073709551616.0, 1.0];
    for e in ends {
        for d in [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0] {
            out.push(e + d);
        }
        for k in -3i64..=3 {
            out.push(f64::from_bits((e.to_bits() as i64 + k) as u64));
        }
    }
    for r in rands(2000, 0x2545F4914F6CDD1D) {
        out.push(f64::from_bits(r));
    }
    for (i, r) in rands(2000, 88172645463325252).into_iter().enumerate() {
        // a 53-bit integer at a scale from 2^-53 to 2^72, half of them a
        // half-integer
        let m = ((r >> 11) | 1) as f64;
        let v = m * 2f64.powi((i % 126) as i32 - 53 - 53 + 1);
        out.push(if i % 2 == 0 { v.trunc() + 0.5 } else { v });
    }
    let neg: Vec<f64> = out.iter().map(|v| -v).collect();
    out.extend(neg);
    out
}

const PROGRAM: &str = r#""""Rust's rounding and `as` of floats: each line of f64.txt (a float's
bits, as an int) read as a float and given to round_half_away and the saturating
conversions."""

from std.math import (
    round_half_away,
    saturating_int,
    saturating_int8,
    saturating_int16,
    saturating_int32,
    saturating_uint8,
    saturating_uint16,
    saturating_uint32,
    saturating_uint64,
)


def main() throws IoError:
    """Print each float's results.

    throws IoError: the file cannot be read.
    """
    for line in read_file("f64.txt")?.split("\n"):
        if line != "":
            var b = line.parse_int().unwrap()
            var x = float_from_bits(uint64(b) if b >= 0 else uint64(-(b + 1)) ^ 0xffffffffffffffff)
            var r = round_half_away(x)
            var rs = "NaN" if isnan(r) else str(r.to_bits())
            print(
                f"{rs} {saturating_int(x)} {saturating_int8(x)} {saturating_int16(x)} {saturating_int32(x)} "
                + f"{saturating_uint8(x)} {saturating_uint16(x)} {saturating_uint32(x)} {saturating_uint64(x)}"
            )
"#;

#[test]
fn rust_round_and_as_match_rust() {
    let dir = std::env::temp_dir().join(format!("pat_rust_float_ops_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let xs = floats();
    // the bits as an i64, which the program's parse_int reads
    let inputs: Vec<String> = xs.iter().map(|v| (v.to_bits() as i64).to_string()).collect();
    if !cfg!(windows) {
        assert!(xs.iter().all(|&x| round(x).to_bits() == x.round().to_bits() || x.is_nan()));
    }
    let want: Vec<String> = xs
        .iter()
        .map(|&x| {
            let r = round(x);
            let rs = if r.is_nan() { "NaN".to_string() } else { r.to_bits().to_string() };
            format!("{} {} {} {} {} {} {} {} {}", rs, x as i64, x as i8, x as i16, x as i32, x as u8, x as u16, x as u32, x as u64)
        })
        .collect();
    assert!(want.len() > 8000);
    std::fs::write(dir.join("f64.txt"), inputs.iter().map(|x| x.clone() + "\n").collect::<String>()).unwrap();
    std::fs::write(dir.join("f.pat"), PROGRAM).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g, w, "{}: line {} ({:?})", label, i + 1, xs[i]);
        }
    };
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&st.stderr));
        check(&format!("{:?}", args), &st.stdout);
    }
    for rel in [&[][..], &["--release"][..]] {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("fbin")).current_dir(&dir).output().unwrap();
        check(&format!("patc {:?}", rel), &run.stdout);
    }
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "f.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "f.wasm"]).current_dir(&dir).output().unwrap();
            check("wasm", &run.stdout);
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
