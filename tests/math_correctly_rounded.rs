//! Every std.math function returns the correctly rounded result — the
//! exact value rounded to the nearest float, ties to even — in every mode
//! (CORE-MATH's functions, runtime/vendor/core-math): checked bit for bit
//! in the interpreter, the JIT, a Cranelift build, an LLVM build and on
//! wasm. (log has its own test, tests/log_correctly_rounded.rs.)
//!
//! The cases of a function f are tests/data/math/<f>.txt.gz, the expected
//! values computed by MPFR (round to nearest, at binary64's and binary32's
//! precision, ranges and subnormals): its specials (also checked as
//! literals, where the compiler sees a constant), the inputs of CORE-MATH's
//! worst-case file for f hardest to round to nearest (their exact value
//! nearest the middle of two floats), random inputs, and float32 cases
//! (an ndarray[float32]'s elements; for `**`, float32 operands): the inputs
//! whose float result lies exactly on the middle of two float32 values (an
//! exhaustive search: rounding the float result again misses some), the
//! float32 specials and random ones. Lines: `s|w|r x [x2] y` (64-bit hex),
//! `f x [x2] y` (32-bit hex); atan2's `p x x2 y` are the inputs where
//! CORE-MATH's accurate path cannot decide (a local fallback's results,
//! checked against MPFR). With PAT_MATH_FULL set to a directory, the
//! cases are <dir>/<f>.txt instead where it exists (the whole worst-case
//! file, made the same way). tools/math_refs/gen.c makes erf's and erfc's
//! files, tools/math_refs/normal.c erfinv's, erfcinv's, ndtr's and
//! ndtri's (their headers: how to build and run them).

use std::process::Command;

/// A double case: special (checked as a literal too), the arguments, the
/// correctly rounded result.
struct Case {
    special: bool,
    /// a local fallback's result (atan2's `p` cases), not CORE-MATH's proven one
    fallback: bool,
    x: f64,
    x2: f64,
    y: f64,
}

/// A float32 case: the arguments and the correctly rounded result.
struct Case32 {
    x: f32,
    x2: f32,
    y: f32,
}

/// A function under test: its name, its arguments, how the program spells
/// a call (`exp(x)`, `x ** y`).
#[derive(Clone, Copy)]
struct Func {
    name: &'static str,
    nargs: usize,
    op: bool,
}

const fn one(name: &'static str) -> Func {
    Func { name, nargs: 1, op: false }
}

const fn two(name: &'static str) -> Func {
    Func { name, nargs: 2, op: false }
}

/// `**` of floats: the data's name is CORE-MATH's (pow).
const fn power() -> Func {
    Func { name: "pow", nargs: 2, op: true }
}

/// The cases of a function (the data file, or PAT_MATH_FULL's).
fn cases(name: &str) -> (Vec<Case>, Vec<Case32>) {
    let text = match std::env::var("PAT_MATH_FULL").ok().map(|d| std::path::Path::new(&d).join(format!("{}.txt", name))).filter(|p| p.exists()) {
        Some(p) => std::fs::read_to_string(p).unwrap(),
        None => {
            let gz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/math/{}.txt.gz", name));
            let out = Command::new("gzip").arg("-dc").arg(&gz).output().expect("gzip");
            assert!(out.status.success(), "{}", gz.display());
            String::from_utf8(out.stdout).unwrap()
        }
    };
    let (mut d, mut s) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        let h64 = |t: &str| f64::from_bits(u64::from_str_radix(t, 16).unwrap());
        let h32 = |t: &str| f32::from_bits(u32::from_str_radix(t, 16).unwrap());
        match (w[0], w.len()) {
            ("f", 3) => s.push(Case32 { x: h32(w[1]), x2: 0.0, y: h32(w[2]) }),
            ("f", 4) => s.push(Case32 { x: h32(w[1]), x2: h32(w[2]), y: h32(w[3]) }),
            (t, 3) => d.push(Case { special: t == "s", fallback: t == "p", x: h64(w[1]), x2: 0.0, y: h64(w[2]) }),
            (t, 4) => d.push(Case { special: t == "s", fallback: t == "p", x: h64(w[1]), x2: h64(w[2]), y: h64(w[3]) }),
            _ => panic!("{}: {:?}", name, line),
        }
    }
    (d, s)
}

/// A float as the program reads it (`float(s)`) or spells it, exactly.
fn spell(x: f64) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else {
        format!("{:?}", x)
    }
}

const HEAD: &str = r#""""std.math, correctly rounded, in every mode."""

from std.fs import read_file


def rows(path: str) -> list[list[float]] throws IoError:
    """The floats of a file, a row a line.

    path: the file.
    returns: the rows.
    throws IoError: the file cannot be read.
    """
    var out: list[list[float]] = []
    for line in read_file(path)?.split("\n"):
        if line != "":
            var r: list[float] = []
            for w in line.split(" "):
                r.append(float(w))
            out.append(r)
    return out
"#;

/// The program's function for f, and the expected lines it prints.
fn function_text(f: Func, d: &[Case], s: &[Case32], dir: &std::path::Path, want: &mut Vec<f64>) -> String {
    let n = f.name;
    let call = |a: &str, b: &str| if f.op { format!("({}) ** ({})", a, b) } else if f.nargs == 2 { format!("{}({}, {})", n, a, b) } else { format!("{}({})", n, a) };
    let mut src = format!("\n\ndef run_{}() throws IoError:\n    \"\"\"Print {} of each input.\n\n    throws IoError: an input file cannot be read.\n    \"\"\"\n", n, n);
    // the specials as literals
    for c in d.iter().filter(|c| c.special) {
        src += &format!("    print({})\n", call(&spell(c.x), &spell(c.x2)));
        want.push(c.y);
    }
    // every double read at run time, then (one argument) as an ndarray
    let line = |c: &Case| if f.nargs == 2 { format!("{} {}", spell(c.x), spell(c.x2)) } else { spell(c.x) };
    std::fs::write(dir.join(format!("{}.in", n)), d.iter().map(line).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    src += &format!("    var xs = rows(\"{}.in\")\n    for r in xs:\n        print({})\n", n, call("r[0]", "r[1]"));
    want.extend(d.iter().map(|c| c.y));
    if f.nargs == 1 {
        src += "    var v: list[float] = []\n    for r in xs:\n        v.append(r[0])\n";
        src += &format!("    var a: ndarray[float, 1] = ndarray(v)\n    var la = {}(a)\n    for i in range(len(v)):\n        print(la[i])\n", n);
        want.extend(d.iter().map(|c| c.y));
    }
    if s.is_empty() {
        return src;
    }
    // float32: an ndarray's elements and a transposed view of them; for
    // `**`, float32 operands
    let line32 = |c: &Case32| if f.nargs == 2 { format!("{} {}", spell(c.x as f64), spell(c.x2 as f64)) } else { spell(c.x as f64) };
    let mut s: Vec<&Case32> = s.iter().collect();
    if !f.op && s.len() % 2 == 1 {
        s.pop();
    }
    std::fs::write(dir.join(format!("{}.f32", n)), s.iter().map(|c| line32(c)).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    if f.op {
        src += &format!("    for r in rows(\"{}.f32\"):\n        print(float(float32(r[0]) ** float32(r[1])))\n", n);
        want.extend(s.iter().map(|c| c.y as f64));
        return src;
    }
    src += &format!("    var fs: list[float32] = []\n    for r in rows(\"{}.f32\"):\n        fs.append(float32(r[0]))\n", n);
    src += &format!("    var b: ndarray[float32, 1] = ndarray(fs)\n    var lb = {}(b)\n    for i in range(len(fs)):\n        print(float(lb[i]))\n", n);
    want.extend(s.iter().map(|c| c.y as f64));
    src += &format!("    var h = len(fs) // 2\n    var m: ndarray[float32, 2] = b.reshape((2, h))\n    var lm = {}(m.transpose())\n    for j in range(h):\n        for i in range(2):\n            print(float(lm[j, i]))\n", n);
    let h = s.len() / 2;
    for j in 0..h {
        for i in 0..2 {
            want.push(s[i * h + j].y as f64);
        }
    }
    src
}

/// Run the functions' cases in every mode and compare each line, bit for
/// bit, with the correctly rounded value.
fn check_family(family: &str, funcs: &[Func]) {
    let dir = std::env::temp_dir().join(format!("pat_math_{}_{}", family, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut src = HEAD.to_string();
    let mut want: Vec<f64> = Vec::new();
    let mut origin: Vec<String> = Vec::new();
    for &f in funcs {
        let (d, s) = cases(f.name);
        let before = want.len();
        src += &function_text(f, &d, &s, &dir, &mut want);
        eprintln!(
            "{}: {} double cases ({} specials, {} the fallback's), {} float32 cases, {} lines",
            f.name,
            d.len(),
            d.iter().filter(|c| c.special).count(),
            d.iter().filter(|c| c.fallback).count(),
            s.len(),
            want.len() - before
        );
        origin.extend(std::iter::repeat(f.name.to_string()).take(want.len() - before));
    }
    src += "\n\ndef main() throws IoError:\n    \"\"\"Run each function's cases.\n\n    throws IoError: an input file cannot be read.\n    \"\"\"\n";
    for f in funcs {
        src += &format!("    run_{}()\n", f.name);
    }
    std::fs::write(dir.join("m.pat"), &src).unwrap();
    let check = |label: &str, out: &[u8]| {
        let text = String::from_utf8_lossy(out);
        let got: Vec<f64> = text.lines().map(|l| l.parse::<f64>().unwrap_or_else(|_| panic!("{}: {:?}", label, l))).collect();
        assert_eq!(got.len(), want.len(), "{}: the number of lines", label);
        let bad: Vec<usize> = (0..got.len()).filter(|&i| !(got[i].to_bits() == want[i].to_bits() || (got[i].is_nan() && want[i].is_nan()))).collect();
        if let Some(&i) = bad.first() {
            panic!("{}: {} lines differ; the first, line {} ({}), prints {:e}, the correctly rounded value is {:e}", label, bad.len(), i + 1, origin[i], got[i], want[i]);
        }
    };
    for args in [&["run", "m.pat"][..], &["run", "--interp", "m.pat"][..]] {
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
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", "mbin"]).args(rel).current_dir(&dir).output().unwrap();
        assert!(st.status.success(), "{:?}: {}", rel, String::from_utf8_lossy(&st.stderr));
        let run = Command::new(dir.join("mbin")).current_dir(&dir).output().unwrap();
        assert!(run.status.success(), "patc {:?}: {}", rel, String::from_utf8_lossy(&run.stderr));
        check(&format!("patc {:?}", rel), &run.stdout);
    }
    // the wasm target, skipped only where the toolchain is missing
    if Command::new("wasmtime").arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
        let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["m.pat", "-o", "m.wasm", "--target", "wasm"]).current_dir(&dir).output().unwrap();
        let err = String::from_utf8_lossy(&st.stderr);
        if st.status.success() {
            let run = Command::new("wasmtime").args(["run", "--dir=.", "m.wasm"]).current_dir(&dir).output().unwrap();
            assert!(run.status.success(), "wasm: {}", String::from_utf8_lossy(&run.stderr));
            check("wasm", &run.stdout);
        } else {
            assert!(err.contains("needs a WASI sysroot") || err.contains("needs wasm-ld"), "{}", err);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// exp, expm1, log2, log10, log1p (log: tests/log_correctly_rounded.rs).
#[test]
fn exponentials_and_logarithms_are_correctly_rounded() {
    check_family("explog", &[one("exp"), one("expm1"), one("log2"), one("log10"), one("log1p")]);
}

/// sin, cos, tan, asin, acos, atan, atan2. atan2's `p` cases are the 588
/// inputs where CORE-MATH's accurate path cannot decide the rounding (it
/// exited there; pat's patch returns y/x rounded, VENDORED.md): their
/// results are the fallback's, checked against MPFR, not proven; every
/// other result is CORE-MATH's proven one.
#[test]
fn trigonometric_functions_are_correctly_rounded() {
    check_family("trig", &[one("sin"), one("cos"), one("tan"), one("asin"), one("acos"), one("atan"), two("atan2")]);
}

/// sinh, cosh, tanh.
#[test]
fn hyperbolic_functions_are_correctly_rounded() {
    check_family("hyp", &[one("sinh"), one("cosh"), one("tanh")]);
}

/// cbrt and hypot.
#[test]
fn cbrt_and_hypot_are_correctly_rounded() {
    check_family("cbrthypot", &[one("cbrt"), two("hypot")]);
}

/// `x ** y` of floats (CORE-MATH's pow) and of float32s (powf).
#[test]
fn float_powers_are_correctly_rounded() {
    check_family("pow", &[power()]);
}

/// erf, erfc.
#[test]
fn error_functions_are_correctly_rounded() {
    check_family("erf", &[one("erf"), one("erfc")]);
}

/// erfinv, erfcinv, ndtr and ndtri (runtime/c/erfinv.c, built on
/// CORE-MATH's erfc.c; no CORE-MATH function). The data are
/// tools/math_refs/normal.c's: MPFR's ndtr, and for an inverse the float
/// between whose two midpoints MPFR's forward function crosses the input;
/// the `w` cases are the 2,000 inputs, among 400,000 random ones, whose
/// exact result lies nearest the middle of two floats (no worst-case file
/// exists for these functions).
#[test]
fn inverse_error_functions_and_normal_distribution_are_correctly_rounded() {
    check_family("normal", &[one("erfinv"), one("erfcinv"), one("ndtr"), one("ndtri")]);
}
