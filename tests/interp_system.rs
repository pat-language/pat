//! The interpreter over the system it runs on: files, compressed files,
//! regular expressions, the environment, sockets, with the same output on
//! macOS, Linux and Windows; and on Windows, what it does not support yet:
//! each use one error naming it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// A new directory, its name with a space and an accent, removed at the
/// end.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("pat système {} {}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(patc::paths::canonical(&dir).unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `pat ARGS` in a directory.
fn pat(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(dir).stdin(Stdio::null()).output().unwrap()
}

/// A program of tests/data/system in the interpreter: its output, its
/// errors (the lint's warnings aside), and its exit status.
fn interpreted(dir: &Path, name: &str, args: &[&str]) -> (String, String, Option<i32>) {
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/system").join(name), dir.join(name)).unwrap();
    let mut all = vec!["run", "--interp", name];
    all.extend(args);
    let o = pat(dir, &all);
    (String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap(), o.status.code())
}

#[test]
fn a_program_meets_the_same_system_everywhere() {
    let dir = Dir::new("files");
    let want = "Ok(none) true false\n\
        Ok(none) Ok(15)\n\
        [117, 110, 13, 10, 100, 101] Ok([117, 110, 13])\n\
        line un\nline deux\nline été\n\
        Ok(none)\n\
        [un, deux, été, trois]\n\
        Ok(none) true\n\
        Ok([a b]) [d é/a b/y.txt] [d é/a b/y.txt]\n\
        false true true\n\
        true true\n\
        true true true true\n\
        true true Ok(none) false\n\
        true [31, 139, 8, 0] 255 true Err(IoError(\"gunzip: truncated gzip data\")) Err(IoError(\"gunzip: not gzip data\"))\n\
        Ok(none) false Ok(none)\n\
        [97, 10, 98, 13, 10, 195, 169, 10]\n\
        a\nb\né\n\
        true true Ok(none)\n\
        Some(été-2026) Some([ÉTÉ-42, ÉTÉ, 42]) false\n\
        [é, î, ü] [é, 😀, a] true\n\
        [a, b, c]\n\
        a_b_c Some(\\)\n\
        true\ntrue\ntrue\ntrue\n\
        Some(a b é) None None\n\
        None true true\n\
        20 false ba7816bf\n\
        true true\n";
    assert_eq!(interpreted(&dir.0, "system.pat", &[]), (want.replace("un, deux", "un\r, deux"), String::new(), Some(0)));
}

/// TCP: a server and its client in one event loop.
#[test]
fn a_tcp_connection_in_the_interpreter() {
    let dir = Dir::new("tcp");
    assert_eq!(interpreted(&dir.0, "tcp.pat", &[]), ("server ping é\nclient pong 300000\nrefused true\n".to_string(), String::new(), Some(0)));
}

/// `pat test --interp`: a process a test, each end of one, a test that
/// expects a panic included.
#[test]
fn tests_run_in_the_interpreter() {
    let dir = Dir::new("tests");
    std::fs::write(
        dir.0.join("test_é.pat"),
        "\"\"\"Tests.\"\"\"\n\n\ndef test_passes():\n    \"\"\"It holds.\"\"\"\n    assert 1 + 1 == 2\n\n\ndef test_fails():\n    \"\"\"It does not.\"\"\"\n    assert 1 + 1 == 3, \"été\"\n\n\n@panics(\"index out of bounds\")\ndef test_panics():\n    \"\"\"As expected.\"\"\"\n    var xs = [1]\n    print(xs[len(argv()) + 1])\n\n\n@panics(\"index out of bounds\")\ndef test_no_panic():\n    \"\"\"It should.\"\"\"\n    print(1)\n",
    )
    .unwrap();
    let o = pat(&dir.0, &["test", "--interp", "test_é.pat"]);
    let out = String::from_utf8(o.stdout).unwrap();
    for line in ["test_é.pat::test_passes ... ok", "test_é.pat::test_fails ... FAILED", "test_é.pat::test_panics ... ok", "test_é.pat::test_no_panic ... FAILED", "the test ended without it", "2 passed, 2 failed"] {
        assert!(out.contains(line), "{}: {}", line, out);
    }
    assert_eq!(o.status.code(), Some(1));
}

/// What a program uses that Windows has not yet: one error where it is
/// used, what came before it kept.
#[cfg(windows)]
#[test]
fn what_windows_has_not_yet_is_named() {
    let dir = Dir::new("refused");
    for (case, what) in [
        ("run_process", "this function of std.process"),
        ("start_process", "a child process"),
        ("pipe", "this function of std.process"),
        ("getuid", "this function of std.process"),
        ("http", "std.net's TLS (and std.http, which runs over it)"),
        ("tls", "std.net's TLS (and std.http, which runs over it)"),
        ("tls_listen", "std.net's TLS (and std.http, which runs over it)"),
        ("fileno", "a file's descriptor (`fileno`)"),
    ] {
        let want = ("before\n".to_string(), format!("panic: RuntimeError: {} is not supported on Windows yet\n", what), Some(1));
        assert_eq!(interpreted(&dir.0, "windows_refused.pat", &[case]), want, "{}", case);
    }
    let (out, err, code) = interpreted(&dir.0, "windows_refused.pat", &["unix"]);
    assert_eq!((out.as_str(), err.as_str(), code), ("before\n", "error: IoError: connect s.sock: a Unix domain socket is not supported on Windows yet\n", Some(1)));
    let (out, err, code) = interpreted(&dir.0, "windows_refused.pat", &["listen_unix"]);
    assert!(out.contains("a Unix domain socket is not supported on Windows yet") && err.is_empty() && code == Some(0), "{} {}", out, err);
    let (out, err, code) = interpreted(&dir.0, "windows_refused.pat", &["file_mode"]);
    assert_eq!(out.matches("reading or setting a file's permission bits is not supported on Windows yet").count(), 2, "{} {}", out, err);
    assert_eq!(code, Some(0));
    for (src, what) in [
        ("from std.pty import start_pty\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(start_pty([\"cmd\"]).is_ok())\n", "std.pty is not supported on Windows yet"),
        ("from std.python import py_eval\n\n\ndef main() throws ValueError:\n    \"\"\"Run.\n\n    throws ValueError: never.\n    \"\"\"\n    print(py_eval(\"1\")?)\n", "std.python is not supported on Windows yet"),
    ] {
        std::fs::write(dir.0.join("a.pat"), format!("\"\"\"A.\"\"\"\n\n{}", src)).unwrap();
        let o = pat(&dir.0, &["run", "--interp", "a.pat"]);
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(err.contains(what) && err.lines().count() == 1 && o.status.code() == Some(1), "{}", err);
    }
}

/// An endless recursion overflows the interpreter's stack and ends the
/// process there, with the reason on stderr and no report of Windows's.
#[cfg(windows)]
#[test]
fn an_endless_recursion_ends() {
    let dir = Dir::new("endless");
    std::fs::write(dir.0.join("a.pat"), "\"\"\"A.\"\"\"\n\n\ndef down(n: int) -> int:\n    \"\"\"Deeper.\n\n    n: a number.\n    returns: never.\n    \"\"\"\n    return 1 + down(n + 1)\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(down(0))\n").unwrap();
    let start = std::time::Instant::now();
    let o = pat(&dir.0, &["run", "--interp", "a.pat"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains("has overflowed its stack"), "{:?} {}", o.status, err);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

/// The commands Windows has not yet: one error that names what to use.
#[cfg(windows)]
#[test]
fn the_commands_windows_has_not_yet_are_named() {
    let dir = Dir::new("commands");
    assert!(pat(&dir.0, &["new", "demo"]).status.success());
    let demo = dir.0.join("demo");
    for (args, instead) in [
        (&["run"][..], "use `pat run --interp`"),
        (&["run", "src/main.pat"], "use `pat run --interp`"),
        (&["test"], "use `pat test --interp`"),
        (&["repl"], "use `pat repl --interp`"),
        (&[], "use `pat repl --interp`"),
        (&["build"], "run the program with `pat run --interp`"),
        (&["kernel"], "`pat kernel` is not supported on Windows yet"),
    ] {
        let o = pat(&demo, args);
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(o.stdout.is_empty() && o.status.code() == Some(1) && err.lines().count() == 1, "{:?}: {}", args, err);
        assert!(err.starts_with("error: ") && err.contains("is not supported on Windows yet") && err.contains(instead), "{:?}: {}", args, err);
    }
    for args in [&["check"][..], &["fmt"], &["run", "--interp"], &["test", "--interp"], &["audit"]] {
        let o = pat(&demo, args);
        assert!(o.status.success(), "{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
}
