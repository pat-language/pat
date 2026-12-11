//! The parser's nesting limit (spec/grammar.md, "Nesting limit") end to
//! end: code nested exactly at the limit runs in every mode (`pat check`,
//! `pat run`, `pat run --interp`, `pat build`, `patc`, `patc --release`,
//! `patfmt`); one level more is a parse error naming the limit; 100,000
//! levels are the same error, not a stack overflow.

use patc::parser::MAX_NESTING;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const DOC: &str = "\"\"\"Deep nesting.\"\"\"\n\n";

/// A program nested `n` levels by `kind`, and what it prints. Each
/// kind's program at `n = levels(kind)` nests exactly MAX_NESTING deep.
fn program(kind: &str, n: usize) -> (String, &'static str) {
    let body = match kind {
        // the statement's expression is a level, each `(` one more
        "paren" => format!("dv = {}1{}\nprint(dv)\n", "(".repeat(n), ")".repeat(n)),
        "bracket" => format!("dv = {}1{}\nprint(len(dv))\n", "[".repeat(n), "]".repeat(n)),
        "brace" => format!("dv = {}1{}\nprint(len(dv))\n", "{\"a\": ".repeat(n), "}".repeat(n)),
        // print's argument is a level
        "call" => format!(
            "def f(x: int) -> int:\n    \"\"\"Identity.\n\n    x: a number.\n    returns: x.\n    \"\"\"\n    return x\n\n\nprint({}1{})\n",
            "f(".repeat(n),
            ")".repeat(n)
        ),
        // the def's block, then one block per `if`, then print's argument
        "if" => {
            let mut s = String::from("def nest():\n    \"\"\"Nested ifs.\"\"\"\n    x = 1\n");
            for i in 0..n {
                s.push_str(&format!("{}if x == 1:\n", "    ".repeat(i + 1)));
            }
            s.push_str(&format!("{}print(x)\n\n\nnest()\n", "    ".repeat(n + 1)));
            s
        }
        // the annotation is a level, each type argument one more
        "type" => format!("dv: {}int{} = []\nprint(len(dv))\n", "list[".repeat(n), "]".repeat(n)),
        _ => unreachable!(),
    };
    let out = match kind {
        "type" => "0\n",
        _ => "1\n",
    };
    (format!("{}{}", DOC, body), out)
}

/// The `n` at which `kind`'s program nests exactly MAX_NESTING deep.
fn levels(kind: &str) -> usize {
    match kind {
        "call" => MAX_NESTING - 2,
        "if" => MAX_NESTING - 3,
        _ => MAX_NESTING - 1,
    }
}

/// A project of its own holding `src` as its entry.
fn project(name: &str, src: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pat_nesting_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("pat.toml"), format!("[package]\nname = \"{}\"\nentry = \"src/main.pat\"\n", name)).unwrap();
    std::fs::write(dir.join("src/main.pat"), src).unwrap();
    dir
}

fn run(exe: &str, args: &[&str], dir: &Path) -> Output {
    Command::new(exe).args(args).current_dir(dir).output().unwrap_or_else(|e| panic!("cannot run {}: {}", exe, e))
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn patfmt(src: &str) -> Output {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_patfmt"))
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(src.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

/// At the limit: accepted, and the same output, in every mode.
fn at_the_limit(kind: &str) {
    let (src, want) = program(kind, levels(kind));
    let name = format!("at_{}", kind);
    let dir = project(&name, &src);
    let pat = env!("CARGO_BIN_EXE_pat");
    let patc = env!("CARGO_BIN_EXE_patc");
    let o = run(pat, &["check"], &dir);
    assert!(o.status.success(), "{} pat check: {}", kind, text(&o));
    for args in [&["run", "src/main.pat"][..], &["run", "--interp", "src/main.pat"][..]] {
        let o = run(pat, args, &dir);
        assert!(o.status.success(), "{} {:?}: {}", kind, args, text(&o));
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{} {:?}", kind, args);
    }
    let o = run(pat, &["build"], &dir);
    assert!(o.status.success(), "{} pat build: {}", kind, text(&o));
    let o = run(dir.join("target/debug").join(&name).to_str().unwrap(), &[], &dir);
    assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{} pat build's binary", kind);
    for (out, release) in [("a.out", false), ("b.out", true)] {
        let mut args = vec!["src/main.pat", "-o", out];
        if release {
            args.push("--release");
        }
        let o = run(patc, &args, &dir);
        assert!(o.status.success(), "{} patc {:?}: {}", kind, args, text(&o));
        let o = run(dir.join(out).to_str().unwrap(), &[], &dir);
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{} patc {:?}", kind, args);
    }
    let o = patfmt(&src);
    assert!(o.status.success(), "{} patfmt: {}", kind, text(&o));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Deeper than the limit: the parse error naming it, from `pat check`,
/// `pat run --interp`, `patc` and `patfmt`, with no crash.
fn too_deep(kind: &str, n: usize) {
    let (src, _) = program(kind, n);
    let dir = project(&format!("deep_{}_{}", kind, n), &src);
    let want = format!("nesting deeper than {} levels", MAX_NESTING);
    let outputs = [
        ("pat check", run(env!("CARGO_BIN_EXE_pat"), &["check"], &dir)),
        ("pat run --interp", run(env!("CARGO_BIN_EXE_pat"), &["run", "--interp", "src/main.pat"], &dir)),
        ("patc", run(env!("CARGO_BIN_EXE_patc"), &["src/main.pat", "-o", "a.out"], &dir)),
        ("patfmt", patfmt(&src)),
    ];
    for (what, o) in outputs {
        assert_eq!(o.status.code(), Some(1), "{} at {} levels, {}: {}", kind, n, what, text(&o));
        assert!(text(&o).contains(&want), "{} at {} levels, {}: {}", kind, n, what, text(&o));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The kinds' limit, one level past it, and 100,000 levels (nested
/// blocks: 1,000, since 100,000 indented levels make a file of 20 GB).
fn limits(kind: &str) {
    at_the_limit(kind);
    too_deep(kind, levels(kind) + 1);
    too_deep(kind, if kind == "if" { 1_000 } else { 100_000 });
}

#[test]
fn parentheses() {
    limits("paren");
}

#[test]
fn brackets() {
    limits("bracket");
}

#[test]
fn braces() {
    limits("brace");
}

#[test]
fn calls() {
    limits("call");
}

#[test]
fn if_blocks() {
    limits("if");
}

#[test]
fn type_arguments() {
    limits("type");
}

/// Chains and f-strings nest too: 100,000 operators, postfix
/// operators, f-string fields or nested f-strings are the same error.
#[test]
fn chains_and_fstrings() {
    let cases = [
        ("add", format!("dv = 1{}\nprint(dv)\n", " + 1".repeat(100_000))),
        ("unary", format!("dv = {}1\nprint(dv)\n", "- ".repeat(100_000))),
        ("attr", format!("dv = \"a\"{}\nprint(dv)\n", ".lower()".repeat(50_000))),
        ("fields", format!("dv = 1\nprint(f\"{}\")\n", "{dv}".repeat(100_000))),
        ("fnest", format!("dv = 1\nprint({}dv{})\n", "f\"{".repeat(100_000), "}\"".repeat(100_000))),
    ];
    for (name, body) in cases {
        let src = format!("{}{}", DOC, body);
        let dir = project(&format!("chain_{}", name), &src);
        let o = run(env!("CARGO_BIN_EXE_pat"), &["check"], &dir);
        assert_eq!(o.status.code(), Some(1), "{}: {}", name, text(&o));
        assert!(text(&o).contains(&format!("nesting deeper than {} levels", MAX_NESTING)), "{}: {}", name, text(&o));
        let o = patfmt(&src);
        assert_eq!(o.status.code(), Some(1), "{} patfmt: {}", name, text(&o));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
