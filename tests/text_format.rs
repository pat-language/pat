//! The runtime's own formatter (runtime/c/text.h: the text of display and
//! of the errors' messages) writes what C's snprintf writes, for every
//! conversion the runtime gives it (tests/data/text_format.c), and the
//! runtime gives it no other.

use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The program compiled with `flags` and run; None when the compiler does
/// not take them (`needed` false).
fn run(name: &str, flags: &[&str], needed: bool) -> Option<String> {
    let bin = std::env::temp_dir().join(format!("pat_text_format_{}_{}", name, std::process::id()));
    // quiet about the empty texts and the buffers too small on purpose
    let cc = Command::new(patc::codegen::host_cc()).args(flags).arg("-w").arg(root().join("tests/data/text_format.c")).arg("-o").arg(&bin).output().expect("cc");
    if !cc.status.success() {
        assert!(!needed, "{}", String::from_utf8_lossy(&cc.stderr));
        return None;
    }
    let out = Command::new(&bin).output().expect("the formatter's check");
    let _ = std::fs::remove_file(&bin);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{}{}", text, String::from_utf8_lossy(&out.stderr));
    Some(text)
}

#[test]
fn the_formatter_writes_as_snprintf() {
    let text = run("O2", &["-O2"], true).unwrap();
    let n: u64 = text.split(' ').next().unwrap().parse().unwrap();
    assert!(n > 1_000_000, "{}", text);
}

/// No byte read or written outside a text or a buffer, where the compiler
/// has the sanitizers.
#[test]
fn the_formatter_stays_in_its_buffers() {
    run("san", &["-O1", "-g", "-fsanitize=address,undefined", "-fno-sanitize-recover=all"], false);
}

/// Every conversion in the formats runtime/c gives `out_fmt` and
/// `out_into` is one the check compares.
#[test]
fn the_runtime_uses_the_conversions_compared() {
    let known = ["%s", "%.*s", "%c", "%d", "%lld", "%llu", "%llx", "%llX", "%llo", "%%"];
    let mut formats = 0;
    for f in std::fs::read_dir(root().join("runtime/c")).unwrap().flatten() {
        if f.path().extension().map_or(true, |x| x != "c") {
            continue;
        }
        let src = std::fs::read_to_string(f.path()).unwrap();
        for call in ["out_fmt(", "out_into("] {
            for (at, _) in src.match_indices(call) {
                let rest = &src[at..];
                let lit = &rest[rest.find('"').unwrap() + 1..];
                let mut end = 0;
                while lit.as_bytes()[end] != b'"' {
                    end += if lit.as_bytes()[end] == b'\\' { 2 } else { 1 };
                }
                let fmt = &lit[..end];
                formats += 1;
                let mut rest = fmt;
                while let Some(i) = rest.find('%') {
                    rest = &rest[i..];
                    let k = known.iter().find(|k| rest.starts_with(**k)).unwrap_or_else(|| panic!("a conversion the check does not compare in {:?} ({})", fmt, f.path().display()));
                    rest = &rest[k.len()..];
                }
            }
        }
    }
    assert!(formats > 20, "{} formats read", formats);
}
