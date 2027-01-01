//! A read or a write that fails is an error of the program, in every mode.
//! The failures here are real ones, that need no privilege and no disk of
//! their own: a read of a directory, of a descriptor open for writing, of a
//! pipe that would have to wait, a compressed file cut short; a write under
//! a limit on the size of files or to a pipe nobody reads, a descriptor
//! closed under its file (and /dev/full on Linux).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod portable;
use portable::{here, tools};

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
    built_modes(dir, &[("dev", &[], "bin_dev"), ("release", &["--release"], "bin_release")])
}

/// The program in every mode but a release build.
fn fast_modes(dir: &Dir) -> Vec<(&'static str, Command)> {
    built_modes(dir, &[("dev", &[], "bin_dev")])
}

/// The program in the interpreter, the JIT and each build (its name, its
/// flags, its file).
fn built_modes(dir: &Dir, builds: &[(&'static str, &[&str], &str)]) -> Vec<(&'static str, Command)> {
    let mut out = Vec::new();
    for (mode, args) in [("interpreter", &["run", "--interp", "main.pat"][..]), ("JIT", &["run", "main.pat"][..])] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat"));
        c.args(args);
        out.push((mode, c));
    }
    for &(mode, flags, bin) in builds {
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
    // (Windows opens no directory as a file, and says otherwise that a file
    // is not open for reading)
    let (src, of_directory, unreadable) = if cfg!(windows) {
        (data("reads.pat").replace("    of_directory(\".\")\n", ""), 0, "Is a directory (os error 21)")
    } else {
        (data("reads.pat"), 5, "Bad file descriptor (os error 9)")
    };
    let dir = Dir::new("reads", &src);
    let want = "Err(IoError(\"Is a directory (os error 21)\"))\n".repeat(of_directory)
        + "Err(IoError(\"UNREADABLE\"))\nOk(none)\nOk(kept\n)\n\
           Ok(one)\nAGAIN\nAGAIN\nOk(two)\nAGAIN\nOk(three)\nAGAIN\nOk([four, five]) Ok()\n\
           DIR DIR DIR Err(IoError(\"open .: Is a directory (os error 21)\"))\na\nb\n";
    let want = want
        .replace("AGAIN", &format!("Err(IoError(\"Resource temporarily unavailable (os error {})\"))", AGAIN))
        .replace("DIR", "Err(IoError(\"read .: Is a directory (os error 21)\"))")
        .replace("UNREADABLE", unreadable);
    check(&dir, (&here(&want), &here(&format!("panic: RuntimeError: Resource temporarily unavailable (os error {})\n", AGAIN)), false), |_| ());
}

/// `File.read_bytes` and `File.write_bytes` that fail (tests/data/io/
/// bytes_fail.pat): the error of a read is `read`'s, and what was read before
/// it stays for the next call, whichever it is, more than the buffer holds
/// too; a closed file and a taken one panic.
#[test]
fn bytes_of_a_file_that_fail() {
    let (mut src, mut first) = (data("bytes_fail.pat"), "DIR DIR DIR\n");
    if cfg!(windows) {
        // (it opens no directory as a file)
        src = src.replace("    var d = fdopen(open_fd(\".\")?)?\n    print(d.read_bytes(3), d.read_bytes(1 << 62), d.read_bytes(0))\n", "");
        first = "";
    }
    let dir = Dir::new("bytes", &src);
    let refused = (first.to_string() + "BAD Ok(none) BAD Ok(none)\ntrue Ok([107, 101, 112, 116])\n")
        .replace("DIR", "Err(IoError(\"Is a directory (os error 21)\"))")
        .replace("BAD", &format!("Err(IoError(\"{}\"))", if cfg!(windows) { "Access is denied. (os error 5)" } else { "Bad file descriptor (os error 9)" }));
    let piped = "AGAIN Ok(one) AGAIN\nOk([116, 119, 111]) AGAIN\nAGAIN\nAGAIN\n119999 48 56 AGAIN Some(9end) AGAIN\nOk([111, 102, 32, 105, 116, 33]) Ok([]) Ok([])\n"
        .replace("AGAIN", &format!("Err(IoError(\"Resource temporarily unavailable (os error {})\"))", AGAIN));
    let (closed, taken) = ("panic: RuntimeError: file is closed\n", "panic: RuntimeError: the file was taken (`take`)\n");
    for (case, out, err) in [
        ("refused", here(&refused).as_str(), ""),
        ("piped", here(&piped).as_str(), ""),
        ("closed read", "", closed),
        ("closed write", "", closed),
        ("taken read", "[97]\n[10]\n", taken),
        ("taken write", "[a\nb\nc\n]\n", taken),
    ] {
        check(&dir, (out, err, err.is_empty()), |c| {
            c.arg(case);
        });
    }
}

/// The readers of std over a path whose reads fail (read_file, read_bytes,
/// read_head, a File, read_csv, gz_open, bgzf_open, line_reader,
/// csv_reader), and a child's output.
#[test]
fn each_reader_says_a_failed_read() {
    tools();
    // (on Windows, a file that this process has locked)
    let src = if cfg!(windows) { data("paths.pat").replace("    if exists(\"/proc/self/mem\"):", "    if true:\n        return \"no-entry\"\n    if exists(\"/proc/self/mem\"):") } else { data("paths.pat") };
    let dir = Dir::new("paths", &src);
    let locked = std::fs::File::create(dir.0.join("no-entry")).unwrap();
    locked.set_len(100).unwrap();
    locked.lock().unwrap();
    let (why, child) = if cfg!(windows) {
        ("The process cannot access the file because another process has locked a portion of the file. (os error 33)".to_string(), AGAIN)
    } else if cfg!(target_os = "macos") { (format!("Resource temporarily unavailable (os error {})", AGAIN), AGAIN) } else { ("Input/output error (os error 5)".to_string(), AGAIN) };
    let path = format!("Err(IoError(\"read PATH: {}\"))\n", why);
    let file = format!("Err(IoError(\"{}\"))\n", why);
    let want = path.repeat(3) + &file + &path + &file.repeat(3) + &format!("true\ncannot read PATH\nErr(IoError(\"Resource temporarily unavailable (os error {})\"))\n0 Ok()\n", child);
    check(&dir, (&here(&want), &format!("panic: RuntimeError: {}\n", why), false), |_| ());
}

/// Standard input that is a directory: `read_line()`, `stdin()`'s methods,
/// a loop and a comprehension.
// (Windows opens no directory as a file)
#[cfg(unix)]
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
// (signals and a terminal's two sides are POSIX's)
#[cfg(unix)]
#[test]
fn a_signal_and_a_hangup_are_no_errors() {
    let dir = Dir::new("resumed", &data("resumed.pat"));
    check(&dir, ("Ok(late)\n0\nOk(typed)\nOk([])\n", "", true), |_| ());
}

/// The program under a limit that no file may grow (its output is a pipe):
/// each write fails with EFBIG.
#[cfg(unix)]
fn no_growth(c: &Command) -> Command {
    let mut sh = Command::new("sh");
    sh.args(["-c", "trap '' XFSZ; ulimit -f 0; exec \"$@\"", "sh"]).arg(c.get_program()).args(c.get_args()).stdin(Stdio::null());
    if let Some(d) = c.get_current_dir() {
        sh.current_dir(d);
    }
    sh
}

/// What tests/data/io/writes.pat says of a file that takes nothing.
#[cfg(unix)]
fn nothing_written(path: &str, why: &str) -> String {
    let compressed = |mode: &str| format!("{} IoError(\"write: {}\")\ntrue false Ok(none)\n", mode, why);
    format!("with IoError(\"write: {}\")\nwrite, close true false Ok(none)\n{}", why, "bytes true true\n".repeat(4))
        + &["write_file", "write_bytes", "write_csv"].map(|w| format!("{} Err(IoError(\"write {}: {}\"))\n", w, path, why)).concat()
        + &compressed("w")
        + &compressed("bgzf")
}

/// Each writer of std on a file that cannot grow: an error, said once, by
/// the write, by `close` or by the end of a `with`; on wasm too.
// (a limit on the size of files is POSIX's)
#[cfg(unix)]
#[test]
fn a_write_that_fails() {
    let dir = Dir::new("writes", &data("writes.pat"));
    let want = nothing_written("out.txt", "File too large (os error 27)");
    for (mode, c) in modes(&dir) {
        let o = no_growth(&c).arg("out.txt").output().unwrap();
        assert_eq!((String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), (want.as_str().into(), "".into()), "{}", mode);
    }
    if wasm(&dir).is_some() {
        let mut c = Command::new("wasmtime");
        c.args(["run", "--dir", ".", "main.wasm"]).current_dir(&dir.0);
        let o = no_growth(&c).arg("out.txt").output().unwrap();
        // (WASI's number)
        assert_eq!(String::from_utf8_lossy(&o.stdout), nothing_written("out.txt", "File too large (os error 22)"), "wasm");
    }
}

/// The same on a full disk.
#[cfg(target_os = "linux")]
#[test]
fn a_write_to_a_full_disk() {
    let dir = Dir::new("full", &data("writes.pat"));
    check(&dir, (&nothing_written("/dev/full", "No space left on device (os error 28)"), "", true), |c| {
        c.arg("/dev/full");
    });
}

/// A file whose text another operation flushes, and loses: the file's next
/// write says it, or its close, once; the other files are not concerned.
/// `Process.send` to a child that ended. (The interpreter writes at once:
/// the error is the write's own.)
#[test]
fn a_flush_that_failed_is_said_once() {
    tools();
    let dir = Dir::new("pipe", &data("broken_pipe.pat"));
    let (no, ok) = (here("Err(IoError(\"write: Broken pipe (os error 32)\"))"), "Ok(none)");
    let end = format!("{no}\n{ok}\n{ok} {ok}\nOk(fine\nmore\n)\n{no}\n{no}\n0\n");
    for (mode, mut c) in modes(&dir) {
        let o = c.output().unwrap();
        let want = if mode == "interpreter" {
            format!("{no}\n{ok} {ok}\ntrue false\n{no}\n{ok}\n{ok} {ok}\n{end}")
        } else {
            format!("{ok}\n{no} {ok}\ntrue false\n{no}\n{ok}\n{no} {ok}\n{end}")
        };
        assert_eq!((String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), (want.into(), "".into()), "{}", mode);
    }
}

/// The end of a `with` on a file whose close fails (its descriptor closed
/// under it): the block ended, left by `return` (its value computed first),
/// `break` or `continue`; the block's own error; several files, the last
/// closed first; a file closed by hand, moved, deleted, returned; inside and
/// around a `try`; a value of a type parameter or of a class with a `close`
/// method, only dropped.
#[test]
fn a_with_closes_its_files() {
    let dir = Dir::new("with", &data("with_files.pat").replace("/dev/null", if cfg!(windows) { "NUL" } else { "/dev/null" }));
    let why = here("IoError(\"close: Bad file descriptor (os error 9)\")");
    let want = format!(
        "in normal\n{why}\ncomputed value\n{why}\ndrop n0\nbreak {why}\ndrop n0\ncontinue {why}\n\
         value ValueError(\"the block's\")\nseveral\n{why}\ntrue\nErr({why})\nOk(none)\nafter by hand\n\
         1\nafter moved\n1\nmaybe true\nmaybe {why}\nOk()\nhandler {why}\nfinally\n\
         loop handler 1\nloop handler 2\nloop handler 3\n3\ncomputed 5\ninner finally\naround {why}\n\
         3\nshadow {why}\nopened\nopened {why}\nheld\ndrop box\nheld\nasync {why}\n\
         2.5 None Some(some) [a, b]\nOk(l1)\nOk(l2)\ndiscarded\ndiscarded {why}\n"
    );
    std::fs::write(dir.0.join("lines"), "l1\nl2\n").unwrap();
    check(&dir, (&want, "", true), |c| {
        c.stdin(std::fs::File::open(dir.0.join("lines")).unwrap());
    });
}

/// A `with` on a file already open, in a function that declares no IoError.
#[test]
fn a_with_on_an_open_file_declares_its_error() {
    let src = "\"\"\"A test.\"\"\"\n\ndef f(g: own File):\n    \"\"\"F.\n\n    g: the file.\n    \"\"\"\n    with h = move g:\n        print(1)\n\ndef main():\n    \"\"\"Main.\"\"\"\n    print(2)\n";
    let e = compile(&Dir::new("undeclared", src), &[], "bin").unwrap_err();
    let want = "main.pat:8:14: error: the end of a `with` on a file, which closes it, can raise `IoError` but the function declares `throws nothing` (and no enclosing `try` catches it)";
    assert!(e.contains(want), "{}", e);
}

/// A function that raises, given to a function of the library that takes
/// one that does not, is refused; caught inside a lambda, or carried by a
/// comprehension, `par_map`, a method that declares it or a name called, the
/// error comes out the same in every mode.
#[test]
fn a_raising_function_given_to_another() {
    let src = data("given_functions.pat");
    let keys = "compute the keys first, in a `for` loop or a comprehension, which carry the error";
    for (call, shown, name, help) in [
        ("sorted(xs, key=lambda x: half(x))", "this lambda", "sorted", keys),
        ("max(xs, key=half)", "`half`", "max", keys),
        ("min(xs, key=lambda x: half(x))", "this lambda", "min", keys),
        ("xs.map(half)", "`half`", "map", "a comprehension carries the error, as a `for` loop does: `[f(x) for x in xs]`"),
        ("xs.filter(lambda x: half(x) > 0)", "this lambda", "filter", "a comprehension carries the error, as a `for` loop does: `[x for x in xs if f(x)]`"),
    ] {
        let refused = src.replace("print([half(x) for x in xs])", &format!("print({})", call));
        let e = compile(&Dir::new("given", &refused), &[], "bin").unwrap_err();
        let want = format!("error: {} can raise `ValueError`, but `{}` takes a function that does not\n  help: {}", shown, name, help);
        assert!(e.contains(&want), "{}: {}", call, e);
    }
    let odd = |n: i32| format!("ValueError(\"{} is odd\")", n);
    let want = format!("[1, 0, 2]\n[2, 4, 3]\n[2, 4]\ncomprehension {}\npar_map {}\n3\nmethod {}\n4\nname {}\n", odd(3), odd(3), odd(5), odd(7));
    check(&Dir::new("given_right", &src), (&want, "", true), |_| {});
}

/// A path that holds a NUL is refused by every function of std that takes
/// one, with the same error in every mode and on wasm, the NUL written `\\0`:
/// no file with the name before the NUL is made, read or changed.
#[test]
fn a_name_that_holds_a_nul() {
    let dir = Dir::new("nul_names", &data("nul_names.pat"));
    let refused = |what: &str| format!("{}: file name contained an unexpected NUL byte", what.replace("NAME", "ab\\0cd"));
    let mut want = "false false false false\n".to_string();
    for what in ["open NAME"; 3] {
        want += &(refused(what) + "\n");
    }
    for what in "read NAME|read NAME|read NAME|write NAME|write NAME|remove NAME|mkdir NAME|makedirs NAME|makedirs NAME/e|rename NAME to c|\
                 rename main.pat to NAME|list NAME|stat NAME|stat NAME|stat NAME|lstat NAME|realpath NAME|stat NAME|chmod NAME|readlink NAME|\
                 remove_tree NAME"
        .split('|')
    {
        want += &format!("Err(IoError(\"{}\"))\n", refused(what));
    }
    want += "[] []\n";
    for what in "cannot open NAME|cannot open NAME|cannot open NAME|cannot open NAME|cannot open NAME.tbi|zip_open NAME".split('|') {
        want += &(refused(what) + "\n");
    }
    for what in ["read NAME", "write NAME"] {
        want += &format!("Err(IoError(\"{}\"))\n", refused(what));
    }
    for what in ["open NAME", "cannot open NAME", "cannot open NAME", "stat NAME"] {
        want += &(refused(what) + "\n");
    }
    want += &format!("Err(IoError(\"{}\"))\n", refused("NAME"));
    for what in ["NAME", "NAME"] {
        want += &(refused(what) + "\n");
    }
    let want = format!("{want}false\nagain\n{want}kept\n");
    let clean = || {
        let _ = std::fs::remove_file(dir.0.join("ab"));
    };
    check(&dir, (&want, "", true), |_| clean());
    clean();
    if let Some((out, err)) = wasm(&dir) {
        assert_eq!((out.as_str(), err.as_str()), (want.as_str(), ""), "wasm");
    }
}

/// The same of the paths of sockets, descriptors and certificates.
#[test]
fn a_socket_or_a_certificate_whose_name_holds_a_nul() {
    let dir = Dir::new("nul_places", &data("nul_places.pat"));
    let mut want = String::new();
    for what in "open_fd|open_fd|listen_unix_fd|connect_unix_fd|listen|listen|tls_listen: cannot read the certificate|tls_listen: cannot read the key|\
                 connect|tls localhost:1: cannot read the CA file|tls localhost:1: cannot read the CA file|tls localhost: cannot read the CA file"
        .split('|')
    {
        want += &format!("{} ab\\0cd: file name contained an unexpected NUL byte\n", what);
    }
    check(&dir, (&(want + "0\nfalse\n"), "", true), |_| ());
}

/// The same of std.dataframe and std.plot, whose release build takes a
/// minute and more: the other modes.
#[test]
fn a_frame_or_a_figure_whose_name_holds_a_nul() {
    let dir = Dir::new("nul_tables", &data("nul_tables.pat"));
    let mut want = String::new();
    for what in "read NAME|read NAME|write NAME|open NAME.svg|std.plot: cannot open NAME.png|std.plot: cannot open NAME.pdf".split('|') {
        want += &format!("{}: file name contained an unexpected NUL byte\n", what.replace("NAME", "ab\\0cd"));
    }
    want += "false\n";
    for (mode, mut c) in fast_modes(&dir) {
        let o = c.output().unwrap();
        assert_eq!((String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), (want.as_str().into(), "".into()), "{}", mode);
    }
}

/// A host's name that holds a NUL is refused by every function of std that
/// takes one, where the name before the NUL has a listener: `connect`,
/// `tls_connect`, the host of a URL and of a redirect, `tls_upgrade` (which
/// closes the connection), `listen` and `tls_listen`; `http_request` says
/// it of the whole URL. `env_var` of such a name is None.
#[test]
fn a_host_that_holds_a_nul() {
    let dir = Dir::new("nul_hosts", &data("nul_hosts.pat"));
    let mut want = String::new();
    for what in "connect HOST:PORT|connect HOST:PORT|+URL http://HOST:PORT/|+URL https://HOST:PORT/|+URL http://[::1\\0]:PORT/|+URL http://HOST/|tls HOST|+0|listen HOST:0|\
                 listen HOST:0|+URL http://HOST:9/"
        .split('|')
    {
        want += &match what.strip_prefix('+') {
            Some(line) => format!("{}\n", line.replace("URL", "http: a space or a control character in the URL:").replace("HOST", "127.0.0.1\\0.example")),
            None => format!("{}: host name contained an unexpected NUL byte\n", what.replace("HOST", "127.0.0.1\\0.example")),
        };
    }
    want += "Some(set) None None\n";
    check(&dir, (&want, "", true), |_| ());
}

/// A request of std.http has the lines that std.http writes and no other
/// (tests/data/io/http_lines.pat): a URL, a redirect's too, that holds a
/// space or a control character, a header's value that holds a control
/// character other than a tab, a name or a method that is no token are
/// IoErrors before anything is connected. The server prints what it reads:
/// a tab, `%20`, bytes above 127, a query are sent as they are.
#[test]
fn a_request_has_its_own_lines_alone() {
    let dir = Dir::new("http_lines", &data("http_lines.pat"));
    check(&dir, (&data("http_lines.txt"), "", true), |_| ());
}

/// The headers that a program gives std.http leave no doubt on where the
/// request ends (tests/data/io/http_length.pat): a name given twice in any
/// case, a `Content-Length` that is not the body's, a `Transfer-Encoding`
/// are IoErrors before anything is connected. The body's own length goes
/// out once, and a redirect that drops the body drops it.
#[test]
fn a_request_says_its_length_once() {
    let dir = Dir::new("http_length", &data("http_length.pat"));
    check(&dir, (&data("http_length.txt"), "", true), |_| ());
}
