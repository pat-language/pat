//! A read or a write that fails is an error of the program, in every mode.
//! The failures here are real ones, that need no privilege and no disk of
//! their own: a read of a directory, of a descriptor open for writing, of a
//! pipe that would have to wait, a compressed file cut short.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// "Resource temporarily unavailable", as the system numbers it.
const AGAIN: i32 = if cfg!(target_os = "macos") { 35 } else { 11 };

/// A new directory, removed at the end, with a program of tests/data/io in
/// it (or a text, `main.pat`).
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str, src: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("pat_io_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.pat"), src).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn data(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/io").join(name)).unwrap()
}

/// `main.pat` compiled to `out`.
fn compile(dir: &Dir, flags: &[&str], out: &str) -> Result<(), String> {
    let st = Command::new(env!("CARGO_BIN_EXE_patc")).args(["main.pat", "-o", out]).args(flags).current_dir(&dir.0).output().unwrap();
    if st.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&st.stderr).into_owned()) }
}

/// The program in the interpreter, the JIT, a dev and a release build.
fn modes(dir: &Dir) -> Vec<(&'static str, Command)> {
    let mut out = Vec::new();
    for (mode, args) in [("interpreter", &["run", "--interp", "main.pat"][..]), ("JIT", &["run", "main.pat"][..])] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat"));
        c.args(args);
        out.push((mode, c));
    }
    for (mode, flags, bin) in [("dev", &[][..], "bin_dev"), ("release", &["--release"][..], "bin_release")] {
        compile(dir, flags, bin).unwrap_or_else(|e| panic!("{}: {}", mode, e));
        out.push((mode, Command::new(dir.0.join(bin))));
    }
    for (_, c) in &mut out {
        c.current_dir(&dir.0).stdin(Stdio::null());
    }
    out
}

/// The program's output, its errors and whether it ended well, in every
/// mode (`prepare` sets a run up).
fn check(dir: &Dir, want: (&str, &str, bool), mut prepare: impl FnMut(&mut Command)) {
    for (mode, mut c) in modes(dir) {
        prepare(&mut c);
        let o = c.output().unwrap();
        let got = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.success());
        assert_eq!((got.0.as_str(), got.1.as_str(), got.2), want, "{}", mode);
    }
}

/// The program on wasm (its directory given), if this machine has what it
/// takes.
fn wasm(dir: &Dir) -> Option<(String, String)> {
    if !Command::new("wasmtime").arg("--version").output().is_ok_and(|o| o.status.success()) {
        return None;
    }
    if let Err(e) = compile(dir, &["--target", "wasm"], "main.wasm") {
        assert!(e.contains("needs a WASI sysroot") || e.contains("needs wasm-ld"), "{}", e);
        return None;
    }
    let o = Command::new("wasmtime").args(["run", "--dir", ".", "main.wasm"]).current_dir(&dir.0).output().unwrap();
    Some((String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()))
}

/// Each reading method of a `File`: the error in the Err its signature has,
/// at every call; what was read before the failure stays for the next call,
/// a line cut by it included; a loop panics with the reason.
#[test]
fn a_read_of_a_file_that_fails() {
    let dir = Dir::new("reads", &data("reads.pat"));
    let want = "Err(IoError(\"Is a directory (os error 21)\"))\n".repeat(5)
        + "Err(IoError(\"Bad file descriptor (os error 9)\"))\nOk(none)\nOk(kept\n)\n\
           Ok(one)\nAGAIN\nAGAIN\nOk(two)\nAGAIN\nOk(three)\nAGAIN\nOk([four, five]) Ok()\n\
           DIR DIR DIR Err(IoError(\"open .: Is a directory (os error 21)\"))\na\nb\n";
    let want = want
        .replace("AGAIN", &format!("Err(IoError(\"Resource temporarily unavailable (os error {})\"))", AGAIN))
        .replace("DIR", "Err(IoError(\"read .: Is a directory (os error 21)\"))");
    check(&dir, (&want, &format!("panic: RuntimeError: Resource temporarily unavailable (os error {})\n", AGAIN), false), |_| ());
}

/// The readers of std over a path whose reads fail (read_file, read_bytes,
/// read_head, a File, read_csv, gz_open, bgzf_open, line_reader,
/// csv_reader), and a child's output.
#[test]
fn each_reader_says_a_failed_read() {
    let dir = Dir::new("paths", &data("paths.pat"));
    let (why, child) = if cfg!(target_os = "macos") { (format!("Resource temporarily unavailable (os error {})", AGAIN), AGAIN) } else { ("Input/output error (os error 5)".to_string(), AGAIN) };
    let path = format!("Err(IoError(\"read PATH: {}\"))\n", why);
    let file = format!("Err(IoError(\"{}\"))\n", why);
    let want = path.repeat(3) + &file + &path + &file.repeat(3) + &format!("true\ncannot read PATH\nErr(IoError(\"Resource temporarily unavailable (os error {})\"))\n0 Ok()\n", child);
    check(&dir, (&want, &format!("panic: RuntimeError: {}\n", why), false), |_| ());
}

/// Standard input that is a directory: `read_line()`, `stdin()`'s methods,
/// a loop and a comprehension.
#[test]
fn a_read_of_standard_input_that_fails() {
    let dir = Dir::new("stdin", &data("standard_input.pat"));
    let why = "Is a directory (os error 21)";
    let panics = format!("panic: RuntimeError: {}\n", why);
    for (way, out, err) in [
        ("read_line", format!("Err(IoError(\"read stdin: {}\"))\n", why).repeat(2), ""),
        ("file", format!("Err(IoError(\"{}\"))\n", why).repeat(3), ""),
        ("loop", String::new(), panics.as_str()),
        ("comprehension", String::new(), panics.as_str()),
    ] {
        check(&dir, (&out, err, err.is_empty()), |c| {
            c.arg(way).stdin(std::fs::File::open(".").unwrap());
        });
    }
}

/// A gzip file cut short and a damaged one, line by line, whole, and with
/// `skip_line`, on wasm too.
#[test]
fn a_gzip_file_cut_short_is_an_error() {
    let dir = Dir::new("gzip", &data("gzip_cut.pat"));
    let want = "20000\ntrue truncated compressed data\ntrue Err(IoError(\"truncated compressed data\"))\n\
                true corrupt compressed data\ntrue Err(IoError(\"corrupt compressed data\"))\n";
    let err = "panic: RuntimeError: truncated compressed data\n";
    check(&dir, (want, err, false), |_| ());
    if let Some((out, e)) = wasm(&dir) {
        assert_eq!((out.as_str(), e.starts_with(err)), (want, true), "{}", e);
    }
}

/// What is no failure: a read that a signal interrupts goes on, and a
/// terminal whose other side is closed ends (EIO on Linux).
#[test]
fn a_signal_and_a_hangup_are_no_errors() {
    let dir = Dir::new("resumed", &data("resumed.pat"));
    check(&dir, ("Ok(late)\n0\nOk(typed)\nOk([])\n", "", true), |_| ());
}
