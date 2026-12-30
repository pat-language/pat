//! A float prints as Python's repr: the shortest text that reads back as
//! it at its type's width, rounded once (the nearest of that length), in
//! every mode. The compiled runtime takes the digits of a float and a
//! float32 from Ryu (runtime/c/core.c, pat_fmt_float), the interpreter
//! from Rust's shortest (src/num.rs, display_float and shortest_f64), a
//! float16's and a bfloat16's from a search in both. Each mode prints
//! floats of every kind (random, the powers of two, the edges) as the
//! interpreter's functions write them, and those of
//! tests/data/float_text/reference.txt as written there: Python's repr
//! for a float, the exact rule (computed with fractions) for the narrower
//! kinds, among them every value whose text changed when the rule became
//! Python's; tools/fmt_float_check.sh compares the runtime with a search
//! by the same rule over billions of floats.

use patc::num::{shortest_f64, Num};
use std::process::Command;

/// The text the interpreter gives a float (interp/mod.rs, to_display).
fn want_f64(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{:.1}", v)
    } else if v.is_finite() {
        shortest_f64(v)
    } else if v.is_nan() {
        "nan".to_string()
    } else {
        format!("{}", v)
    }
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

/// A finite value as a pat literal that reads as it exactly.
fn lit(v: f64) -> String {
    format!("{:?}", v)
}

/// The doubles: random bit patterns, every power of two (where the
/// lower neighbour is nearer than the upper), the powers of ten, the subnormals' ends, the neighbours of the thresholds
/// of the forms (1e16, 1e-4, 2^53), short decimals.
fn doubles() -> Vec<f64> {
    let mut out = Vec::new();
    for r in rands(3000, 88172645463325252) {
        let v = f64::from_bits(r);
        if v.is_finite() {
            out.push(v);
        }
    }
    for e in -1074..=1023 {
        out.push(f64::from_bits(if e >= -1022 { ((e + 1023) as u64) << 52 } else { 1 << (e + 1074) }));
    }
    for k in -323..=308 {
        let v: f64 = format!("1e{}", k).parse().unwrap();
        out.push(v);
        out.push(f64::from_bits(v.to_bits() + 1));
        out.push(f64::from_bits(v.to_bits() - 1));
    }
    for b in [1u64, 2, 3, 0x000f_ffff_ffff_ffff, 0x000f_ffff_ffff_fffe, 0x0010_0000_0000_0000, 0x7fef_ffff_ffff_ffff] {
        out.push(f64::from_bits(b));
    }
    for t in [1e16f64, 1e-4, 1e-5, 9007199254740992.0, 0.1] {
        for d in -40i64..=40 {
            out.push(f64::from_bits(t.to_bits().wrapping_add(d as u64)));
        }
    }
    for (i, r) in rands(500, 1234567).into_iter().enumerate() {
        let digits = 1 + i % 17;
        let m = r % 10u64.pow(digits as u32);
        let v: f64 = format!("{}e{}", m, (r >> 40) as i64 % 40 - 20).parse().unwrap();
        out.push(v);
    }
    let neg: Vec<f64> = out.iter().map(|v| -v).collect();
    out.extend(neg);
    out
}

/// Values of a narrower kind, as the doubles they are: random ones (at
/// random scales too), the powers of two.
fn narrow(k: Num) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for r in rands(2000, 0x2545F4914F6CDD1D) {
        let v = f64::from_bits(r);
        let v = k.round(if v.is_finite() { v } else { 1.0 });
        let w = k.round(f64::from_bits((r & 0x800f_ffff_ffff_ffff) | ((r >> 52) % 300 + 1023 - 150) << 52));
        for x in [v, w] {
            if x.is_finite() {
                out.push(x);
            }
        }
    }
    for e in -160..=130 {
        let x = k.round(2f64.powi(e));
        if x.is_finite() && x != 0.0 {
            out.push(x);
            out.push(-x);
        }
    }
    out
}

const PROGRAM: &str = r#""""Floats printed: each line of f64.txt, f32.txt, f16.txt and bf16.txt
read as a float and printed at its file's width."""


def lines(path: str) -> list[str] throws IoError:
    """A file's lines.

    path: the file.
    returns: its lines, without the newlines.
    throws IoError: the file cannot be read.
    """
    return [x for x in read_file(path)?.split("\n") if x != ""]


def main() throws IoError:
    """Print each, then the specials and formatted ones.

    throws IoError: a file cannot be read.
    """
    for x in lines("f64.txt"):
        print(float(x))
    for x in lines("f32.txt"):
        print(float32(float(x)))
    for x in lines("f16.txt"):
        print(float16(float(x)))
    for x in lines("bf16.txt"):
        print(bfloat16(float(x)))
    var inf = 1e308 * 10.0
    print(inf)
    print(-inf)
    print(inf - inf)
    print(0.0)
    print(-0.0)
    print(format(float32(0.1), ""))
    print(format(float16(0.015625), ">8"))
    print(f"{bfloat16(3.140625)}|{2.0 ** -778}")
"#;

#[test]
fn a_float_prints_the_shortest_text_that_reads_back() {
    let dir = std::env::temp_dir().join(format!("pat_float_text_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut want: Vec<String> = Vec::new();
    // the reference's lines: kind, the value (a float's text that reads
    // as it exactly), its text
    let reference = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/float_text/reference.txt")).unwrap();
    let given = |kind: &str| -> Vec<(String, String)> {
        reference
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f.len() == 3 && f[0] == kind).then(|| (f[1].to_string(), f[2].to_string()))
            })
            .collect()
    };
    let ds = doubles();
    let mut inputs: Vec<String> = ds.iter().map(|&v| lit(v)).collect();
    want.extend(ds.iter().map(|&v| want_f64(v)));
    for (x, t) in given("f64") {
        inputs.push(x);
        want.push(t);
    }
    std::fs::write(dir.join("f64.txt"), inputs.iter().map(|x| x.clone() + "\n").collect::<String>()).unwrap();
    for (k, kind, file) in [(Num::F32, "f32", "f32.txt"), (Num::F16, "f16", "f16.txt"), (Num::BF16, "bf16", "bf16.txt")] {
        let xs = narrow(k);
        let mut inputs: Vec<String> = xs.iter().map(|&v| lit(v)).collect();
        want.extend(xs.iter().map(|&v| k.display_float(v)));
        for (x, t) in given(kind) {
            inputs.push(x);
            want.push(t);
        }
        std::fs::write(dir.join(file), inputs.iter().map(|x| x.clone() + "\n").collect::<String>()).unwrap();
    }
    want.extend(["inf", "-inf", "nan", "0.0", "-0.0", "0.1", " 0.01563", "3.14|6.290184345309701e-235"].map(String::from));
    std::fs::write(dir.join("f.pat"), PROGRAM).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g, w, "{}: line {}", label, i + 1);
        }
    };
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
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
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["f.pat", "-o", "fbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("fbin")).current_dir(&dir).output().unwrap();
        check(&format!("patc {:?}", rel), &run.stdout);
    }
    // the wasm target, where wasmtime and the WASI toolchain are installed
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

/// The floats of a program's reference result files (short decimals as
/// a scientific program writes them), beside `doubles()`.
const REFERENCE: [f64; 26] = [
    0.0,
    1.0,
    2.0,
    0.1,
    1e-5,
    2.59856496096988e-5,
    0.0001,
    9.999e-5,
    1e16,
    9999999999999998.0,
    1.2345678901234568e16,
    1e300,
    5e-324,
    4305918.660714285,
    1344535408.9845054,
    179.99999999999892,
    -1.5e-7,
    1.2345678901234568e20,
    225.713713,
    659.2145207000001,
    -3.25,
    0.5,
    100.0,
    1e22,
    1e-7,
    f64::MAX,
];

const RUST_PROGRAM: &str = r#""""Rust's texts of floats: each line of f64.txt read as a float and
written by rust_display, rust_exp and rust_debug."""

from std.str import rust_debug, rust_display, rust_exp


def main() throws IoError:
    """Print each float's three texts.

    throws IoError: the file cannot be read.
    """
    for x in read_file("f64.txt")?.split("\n"):
        if x != "":
            var v = float(x)
            print(rust_display(v) + " " + rust_exp(v) + " " + rust_debug(v))
"#;

/// std.str's `rust_display`, `rust_exp` and `rust_debug` write what Rust's
/// `{}`, `{:e}` and `{:?}` write (this test's own Rust formats each
/// float): the doubles of `doubles()` (random bit patterns, every power of
/// two, the powers of ten and their neighbours, both thresholds of `{:?}`,
/// the subnormals' ends, short decimals; negated too), the reference floats,
/// the largest float, both zeros, both infinities and NaN, in the
/// interpreter, the JIT, Cranelift, LLVM and wasm.
#[test]
fn rust_float_texts_match_rust() {
    let dir = std::env::temp_dir().join(format!("pat_rust_float_text_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut xs = doubles();
    // m 2^e of a 53-bit m and a small e: a short exact expansion, where
    // one float in two hundred lies halfway between two shortest
    // decimals (Rust takes the upper, Python's repr the even)
    for (i, r) in rands(4040, 0x9E3779B97F4A7C15).into_iter().enumerate() {
        let e = (i / 40) as i32 - 60;
        xs.push(((r >> 11) | (1 << 52)) as f64 * 2f64.powi(e));
    }
    xs.extend(REFERENCE);
    xs.extend(REFERENCE.map(|v| -v));
    let mut inputs: Vec<String> = xs.iter().map(|&v| lit(v)).collect();
    for s in ["inf", "-inf", "nan", "-nan"] {
        inputs.push(s.to_string());
        xs.push(s.parse().unwrap());
    }
    let want: Vec<String> = xs.iter().map(|v| format!("{} {:e} {:?}", v, v, v)).collect();
    assert!(want.len() > 10000);
    std::fs::write(dir.join("f64.txt"), inputs.iter().map(|x| x.clone() + "\n").collect::<String>()).unwrap();
    std::fs::write(dir.join("f.pat"), RUST_PROGRAM).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<&str> = text.lines().collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g, w, "{}: line {} ({})", label, i + 1, inputs[i]);
        }
    };
    for args in [&["run", "f.pat"][..], &["run", "--interp", "f.pat"][..]] {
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
