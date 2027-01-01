//! `pat run`, `pat test`, `pat repl` and the programs `patc` builds, over the
//! system they run on, the compiled programs and the interpreter's alike: files, compressed files,
//! regular expressions, the environment, stacks, sockets, with the same
//! output on macOS, Linux and Windows; and what Windows has not yet: each
//! use one error naming it.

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

/// The options of a mode of `pat run`, `pat test` and `pat repl`: compiled
/// in memory, interpreted.
const MODES: [&[&str]; 2] = [&[], &["--interp"]];

/// The modes of `ran`: those, and the two builds of `patc`.
const EVERY: [&[&str]; 4] = [MODES[0], MODES[1], &["patc"], &["patc", "--release"]];

/// A file compiled by `patc`, to a program whose name has a space and an
/// accent.
fn built(dir: &Path, name: &str, flags: &[&str]) -> PathBuf {
    let o = Command::new(env!("CARGO_BIN_EXE_patc")).args([name, "-o", "un programme bâti"]).args(flags).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "{:?}: {}", flags, String::from_utf8_lossy(&o.stderr));
    dir.join(format!("un programme bâti{}", std::env::consts::EXE_SUFFIX))
}

/// A program of tests/data/system run in a mode: its output, its errors
/// (the lint's warnings aside), and its exit status.
fn ran(dir: &Path, mode: &[&str], name: &str, args: &[&str]) -> (String, String, Option<i32>) {
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/system").join(name), dir.join(name)).unwrap();
    let o = match mode {
        ["patc", flags @ ..] => Command::new(built(dir, name, flags)).args(args).current_dir(dir).stdin(Stdio::null()).output().unwrap(),
        _ => pat(dir, &[&["run"], mode, &[name], args].concat()),
    };
    (String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap(), o.status.code())
}

/// `pat ARGS` in a directory, `input` its standard input: its output, its
/// errors, its status.
fn fed(dir: &Path, args: &[&str], input: &str) -> (String, String, Option<i32>) {
    use std::io::Write;
    let mut c = Command::new(env!("CARGO_BIN_EXE_pat")).args(args).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    (String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap(), o.status.code())
}

#[test]
fn a_program_meets_the_same_system_everywhere() {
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
    for mode in EVERY {
        let dir = Dir::new("files");
        assert_eq!(ran(&dir.0, mode, "system.pat", &[]), (want.replace("un, deux", "un\r, deux"), String::new(), Some(0)), "{:?}", mode);
    }
}

/// Generators, tasks and futures, each on a stack of its own, a panic in a
/// generator in a task last; the recursion on each stack 10,000 levels
/// deep in a compiled program.
#[test]
fn stacks_of_their_own() {
    let want = "20 [5, 6, 7] 820\n\
        [15.0000, 11.3750, 2.5000, -14.5781, -44.1074, -92.1304]\n\
        [3, 6, 9, 12, 15, 18]\n\
        1950\n499500\n\
        0.1 0.100 1.000000e-01 0.1 true\n\
        0.3333333333333333 0.333 3.333333e-01 0.333333 true\n\
        1e+23 999999999999 1.000000e+23 1e+23 true\n\
        5e-324 0.000 4.940656e-324 4.94066e-324 true\n\
        1.7976931348623157e+308 179769313486 1.797693e+308 1.79769e+308 true\n\
        123456789.125 123456789.12 1.234568e+08 1.23457e+08 true\n\
        2.5e-07 0.000 2.500000e-07 2.5e-07 true\n\
        9007199254740992.0 2.225073858507201e-308 0.5000000000000002\n\
        2.0 0.75 1.4142135623730951 1000000000000000000 2 0\n\
        -4.25 3.0 -5.5 2.25\n\
        un\ndeux\n4\n";
    for (mode, depth) in EVERY.into_iter().zip(["10000", "200", "10000", "10000"]) {
        let dir = Dir::new("contexts");
        let got = ran(&dir.0, mode, "contexts.pat", &[depth]);
        assert_eq!(got, (want.to_string(), "panic: IndexError: list index out of bounds\n".to_string(), Some(1)), "{:?}", mode);
    }
}

/// The bytes of a file, read and written in turn with its text (tests/data/
/// io/file_bytes.pat): no line end is translated.
#[test]
fn a_files_bytes() {
    for mode in MODES {
        let dir = Dir::new("bytes");
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/io/file_bytes.pat"), dir.0.join("a.pat")).unwrap();
        let o = pat(&dir.0, &[&["run"], mode, &["a.pat", "1"]].concat());
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(out.contains("\nname é [0, 255] [13] [10] Some(a)\n") && out.ends_with("\n7 reads, then 0 bytes\ntrue\n") && o.status.success(), "{:?} {}{}", mode, out, err);
        let small = std::fs::read(dir.0.join("small")).unwrap();
        assert_eq!(small, b"name \xc3\xa9\r\n\x00\xff\r\na\nb\n\xc3\xa9", "{:?}", mode);
    }
}

/// Every std module's functions are found, those of what Windows has not
/// yet included: a program that imports one runs up to their use.
#[test]
fn every_std_module_loads() {
    let mut modules = "args array bgzf crypto csv dataframe datetime fs future gzip hash http json math net plot process random re stats sync table task time toml yaml zip".to_string();
    if !cfg!(windows) {
        modules.push_str(" python");
    }
    let imports: String = modules.split(' ').map(|m| format!("import std.{}\n", m)).collect();
    for mode in MODES {
        let dir = Dir::new("modules");
        std::fs::write(dir.0.join("a.pat"), format!("\"\"\"A.\"\"\"\n\n{}\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(\"loaded\")\n", imports)).unwrap();
        let o = pat(&dir.0, &[&["run"], mode, &["a.pat"]].concat());
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), o.status.code()), ("loaded\n", Some(0)), "{:?} {}", mode, String::from_utf8_lossy(&o.stderr));
    }
}

/// TCP: a server and its client in one event loop (Windows has sockets in
/// the interpreter only yet).
#[test]
fn a_tcp_connection() {
    for mode in EVERY.into_iter().filter(|m| !cfg!(windows) || *m == MODES[1]) {
        let dir = Dir::new("tcp");
        assert_eq!(ran(&dir.0, mode, "tcp.pat", &[]), ("server ping é\nclient pong 300000\nrefused true\n".to_string(), String::new(), Some(0)), "{:?}", mode);
    }
}

/// A reader that leaves: the next print the pipe refuses ends the program,
/// with the system's reason.
#[test]
fn a_print_that_is_refused_ends_the_program() {
    use std::io::Read;
    let dir = Dir::new("refusing");
    std::fs::write(dir.0.join("a.pat"), "\"\"\"A.\"\"\"\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    for i in range(10000000):\n        print(i)\n").unwrap();
    for mode in MODES {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pat")).arg("run").args(mode).arg("a.pat").current_dir(&dir.0).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut first = [0; 4];
        c.stdout.take().unwrap().read_exact(&mut first).unwrap();
        assert_eq!(&first, b"0\n1\n");
        let o = c.wait_with_output().unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(err.starts_with("error: print: ") && err.lines().count() == 1 && o.status.code() == Some(1), "{:?} {} {:?}", mode, err, o.status);
    }
}

/// `pat test`: a process a test, each end of one, a test that expects a
/// panic included; a test's output and errors in the order it wrote them.
#[test]
fn tests_run() {
    let dir = Dir::new("tests");
    std::fs::write(
        dir.0.join("test_é.pat"),
        "\"\"\"Tests.\"\"\"\n\n\ndef test_passes():\n    \"\"\"It holds.\"\"\"\n    assert 1 + 1 == 2\n\n\ndef test_fails():\n    \"\"\"It does not.\"\"\"\n    print(\"d'abord\")\n    assert 1 + 1 == 3, \"été\"\n\n\n@panics(\"index out of bounds\")\ndef test_panics():\n    \"\"\"As expected.\"\"\"\n    var xs = [1]\n    print(xs[len(argv()) + 1])\n\n\n@panics(\"index out of bounds\")\ndef test_no_panic():\n    \"\"\"It should.\"\"\"\n    print(1)\n\n\ndef test_exits():\n    \"\"\"A status of its own.\"\"\"\n    exit(3)\n\n\n@panics(\"boom\")\ndef test_leaves():\n    \"\"\"A success, not the panic.\"\"\"\n    exit(0)\n",
    )
    .unwrap();
    for mode in MODES {
        let o = pat(&dir.0, &[&["test"], mode, &["test_é.pat"]].concat());
        let out = String::from_utf8(o.stdout).unwrap();
        for line in [
            "test_é.pat::test_passes ... ok\n",
            "test_é.pat::test_fails ... FAILED\n",
            "test_é.pat::test_panics ... ok\n",
            "test_é.pat::test_no_panic ... FAILED\n",
            "test_é.pat::test_exits ... FAILED\n",
            "---- test_é.pat::test_fails ----\nd'abord\npanic: ",
            "test_é.pat::test_leaves ... FAILED\n",
            "---- test_é.pat::test_no_panic ----\n1\nexpected a panic whose message contains \"index out of bounds\": the test ended without it\n",
            "---- test_é.pat::test_leaves ----\nexpected a panic whose message contains \"boom\": the test ended without it\n",
            "\n2 passed, 4 failed\n",
        ] {
            assert!(out.contains(line), "{:?} {}: {}", mode, line, out);
        }
        assert_eq!(o.status.code(), Some(1));
    }
}

/// A session of `pat repl` over a pipe: definitions of several lines,
/// expressions, an error, a panic, and the names kept after both.
#[test]
fn a_repl_session() {
    let dir = Dir::new("repl");
    let input = "def twice(n: int) -> int:\n    var m = n\n    return 2 * m\n\nvar xs = [1, 2, 3]\ntwice(xs[2])\nnope\nxs[10]\nxs.append(twice(20))\nprint(\"été\", xs)\n";
    for mode in MODES {
        let (out, err, code) = fed(&dir.0, &[&["repl"], mode].concat(), input);
        for want in ["6", "été [1, 2, 3, 40]"] {
            assert!(out.contains(want), "{:?} {}: {}{}", mode, want, out, err);
        }
        let all = out + &err;
        assert!(all.contains("nope") && all.contains("index out of bounds") && code == Some(0), "{:?} {} {:?}", mode, all, code);
    }
}

/// `pat kernel`: a cell's value, what it prints and a panic, each in its
/// answer.
#[test]
fn a_notebook_kernel() {
    let dir = Dir::new("kernel");
    let input = "{\"op\": \"append\", \"source\": \"var x = 20\\nprint(\\\"été\\\", x + 1)\"}\n{\"op\": \"append\", \"source\": \"print([1][x])\"}\n{\"op\": \"cells\"}\n";
    let (out, err, code) = fed(&dir.0, &["kernel"], input);
    let answers: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!((answers.len(), err.as_str(), code), (4, "", Some(0)), "{}", out);
    assert_eq!((answers[1]["cell"]["output"].as_str(), answers[1]["cell"]["error"].is_null()), (Some("été 21\n"), true), "{}", out);
    assert!(answers[2].to_string().contains("index out of bounds"), "{}", out);
}

/// What a program uses that Windows has not yet: one error where it is
/// used, what came before it kept.
#[cfg(windows)]
#[test]
fn what_windows_has_not_yet_is_named() {
    let dir = Dir::new("refused");
    for mode in EVERY {
        let want = ("before\n".to_string(), "panic: RuntimeError: this function of std.process is not supported on Windows yet\n".to_string(), Some(1));
        assert_eq!(ran(&dir.0, mode, "windows_refused.pat", &["getuid"]), want, "{:?}", mode);
        let (out, err, code) = ran(&dir.0, mode, "windows_refused.pat", &["file_mode"]);
        assert_eq!(out.matches(": reading or setting a file's permission bits is not supported on Windows yet").count(), 2, "{:?} {} {}", mode, out, err);
        assert_eq!(code, Some(0));
    }
    for mode in MODES {
        for (src, what) in [
            ("from std.pty import start_pty\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(start_pty([\"cmd\"]).is_ok())\n", "std.pty is not supported on Windows yet"),
            ("from std.python import py_eval\n\n\ndef main() throws ValueError:\n    \"\"\"Run.\n\n    throws ValueError: never.\n    \"\"\"\n    print(py_eval(\"1\")?)\n", "std.python is not supported on Windows yet"),
        ] {
            std::fs::write(dir.0.join("a.pat"), format!("\"\"\"A.\"\"\"\n\n{}", src)).unwrap();
            let o = pat(&dir.0, &[&["run"], mode, &["a.pat"]].concat());
            let err = String::from_utf8(o.stderr).unwrap();
            assert!(err.contains(what) && err.lines().count() == 1 && o.status.code() == Some(1), "{:?} {}", mode, err);
        }
    }
}

/// The modules that a compiled program has not yet, std.parquet where
/// std.dataframe reaches it included.
#[cfg(windows)]
#[test]
fn the_libraries_windows_has_not_yet_are_named() {
    let dir = Dir::new("libraries");
    for (src, what) in [
        ("from std.gpu import gpu\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print(1)\n", "std.gpu"),
        ("from std.dataframe import read_parquet\n\n\ndef main() throws IoError, ValueError:\n    \"\"\"Run.\n\n    throws IoError: no file.\n    throws ValueError: not a table.\n    \"\"\"\n    print(read_parquet(\"a\"))\n", "std.parquet"),
    ] {
        std::fs::write(dir.0.join("a.pat"), format!("\"\"\"A.\"\"\"\n\n{}", src)).unwrap();
        let patc = |flags: &[&str]| Command::new(env!("CARGO_BIN_EXE_patc")).args(["a.pat", "-o", "a"]).args(flags).current_dir(&dir.0).output().unwrap();
        for o in [pat(&dir.0, &["run", "a.pat"]), patc(&[]), patc(&["--release"])] {
            let err = String::from_utf8(o.stderr).unwrap();
            assert!(err.contains(&format!("error: {} is not supported on Windows yet", what)) && err.lines().count() == 1 && o.status.code() == Some(1), "{}", err);
        }
    }
}

/// `--link`: the functions of a DLL, its arguments integers and floats in
/// turn, some of them on the stack.
#[cfg(windows)]
#[test]
fn a_dll_is_linked() {
    let dir = Dir::new("dll");
    let c = "long long geo_area(long long w, long long h) { return w * h; }\ndouble geo_mix(long long a, double b, long long c, double d, double e, long long f) { return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f; }\n";
    std::fs::write(dir.0.join("geo.c"), c).unwrap();
    let cc = Command::new(patc::codegen::host_cc()).args(["-shared", "-o", "geo.dll", "geo.c"]).current_dir(&dir.0).status().unwrap();
    assert!(cc.success());
    let src = "\"\"\"A library.\"\"\"\n\nextern \"C\":\n    fn geo_area(w: int, h: int) -> int\n    fn geo_mix(a: int, b: float, c: int, d: float, e: float, f: int) -> float\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    unsafe:\n        print(geo_area(6, 7), geo_mix(1, 0.5, 2, 0.25, 1.5, 3))\n";
    std::fs::write(dir.0.join("a.pat"), src).unwrap();
    for mode in MODES {
        let o = pat(&dir.0, &[&["run"], mode, &["--link", "geo", "a.pat"]].concat());
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), o.status.code()), ("42 34.5\n", Some(0)), "{:?} {}", mode, String::from_utf8_lossy(&o.stderr));
    }
    for flags in [&["--link", "geo"][..], &["--link", "geo", "--link", "m", "--link", "z", "--release"]] {
        let o = Command::new(built(&dir.0, "a.pat", flags)).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), o.status.code()), ("42 34.5\n", Some(0)), "{:?} {}", flags, String::from_utf8_lossy(&o.stderr));
    }
}

/// A program runs on a PC that has only Windows: the DLLs it asks for are
/// the system's (`api-ms-win-crt-...` is its C library), whatever part of
/// the runtime it reaches.
#[cfg(windows)]
#[test]
fn a_program_asks_for_windows_dlls_only() {
    use cranelift_object::object::{self, Object};
    let dir = Dir::new("imports");
    for (from, name) in [("system", "system.pat"), ("tls", "silent_accept.pat")] {
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(from).join(name), dir.0.join(name)).unwrap();
    }
    for (name, flags) in [("system.pat", &[][..]), ("system.pat", &["--release"]), ("silent_accept.pat", &[]), ("silent_accept.pat", &["--release"])] {
        let bytes = std::fs::read(built(&dir.0, name, flags)).unwrap();
        let file = object::File::parse(&*bytes).unwrap();
        let dlls: std::collections::BTreeSet<String> = file.imports().unwrap().map(|i| String::from_utf8_lossy(i.unwrap().library()).to_lowercase()).collect();
        assert!(dlls.contains("kernel32.dll"), "{:?}", dlls);
        let own: Vec<&String> = dlls.iter().filter(|d| !d.starts_with("api-ms-win-crt-") && !["kernel32.dll", "bcrypt.dll", "ws2_32.dll", "crypt32.dll"].contains(&d.as_str())).collect();
        assert!(own.is_empty(), "{} {:?} {:?}", name, flags, own);
    }
}

/// A program ends while the pool's threads run, each time with its own
/// status.
#[test]
fn a_program_ends_with_threads_running() {
    let dir = Dir::new("ends");
    std::fs::write(dir.0.join("a.pat"), "\"\"\"A.\"\"\"\n\n\ndef twice(n: int) -> int:\n    \"\"\"2n.\n\n    n: a number.\n    returns: it.\n    \"\"\"\n    return 2 * n\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n    print((spawn twice(21)).join())\n    exit(3)\n").unwrap();
    let exe = built(&dir.0, "a.pat", &[]);
    for i in 0..100 {
        let o = Command::new(&exe).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), String::from_utf8_lossy(&o.stderr).as_ref(), o.status.code()), ("42\n", "", Some(3)), "run {}", i);
    }
}

/// An endless recursion overflows its stack, the main one, a generator's
/// or a task's, and ends the process there, with the reason on stderr and
/// no report of Windows's.
#[cfg(windows)]
#[test]
fn an_endless_recursion_ends() {
    let dir = Dir::new("endless");
    let down = "\"\"\"A.\"\"\"\n\n\ndef down(n: int) -> int:\n    \"\"\"Deeper.\n\n    n: a number.\n    returns: never.\n    \"\"\"\n    return 1 + down(n + 1)\n\n\ndef values() -> Iterator[int]:\n    \"\"\"One value.\n\n    returns: it.\n    \"\"\"\n    yield down(0)\n\n\ndef main():\n    \"\"\"Run.\"\"\"\n";
    for (mode, last) in [
        (MODES[1], "print(down(0))"),
        (MODES[0], "print(down(0))"),
        (MODES[0], "print(list(values()))"),
        (MODES[0], "print((spawn down(0)).join())"),
        (EVERY[2], "print(down(0))"),
        (EVERY[2], "print(list(values()))"),
        (EVERY[2], "print((spawn down(0)).join())"),
    ] {
        std::fs::write(dir.0.join("a.pat"), format!("{}    {}\n", down, last)).unwrap();
        let exe = (mode == EVERY[2]).then(|| built(&dir.0, "a.pat", &[]));
        let start = std::time::Instant::now();
        let o = match exe {
            Some(exe) => Command::new(exe).output().unwrap(),
            None => pat(&dir.0, &[&["run"], mode, &["a.pat"]].concat()),
        };
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains("has overflowed its stack"), "{:?} {} {:?} {}", mode, last, o.status, err);
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }
}

/// The commands on a project, whose build runs.
#[test]
fn the_commands_of_a_project() {
    let dir = Dir::new("commands");
    assert!(pat(&dir.0, &["new", "demo"]).status.success());
    let demo = dir.0.join("demo");
    for args in [&["check"][..], &["fmt"], &["run"], &["run", "src/main.pat"], &["run", "--interp"], &["test"], &["test", "--interp"], &["audit"]] {
        let o = pat(&demo, args);
        assert!(o.status.success(), "{:?}: {}{}", args, String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
    let want = pat(&demo, &["run"]).stdout;
    for (args, at) in [(&["build"][..], "debug"), (&["build", "--release"], "release")] {
        let o = pat(&demo, args);
        let exe = demo.join("target").join(at).join(format!("demo{}", std::env::consts::EXE_SUFFIX));
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && out.contains(&format!("demo{}", std::env::consts::EXE_SUFFIX)), "{:?}: {}{}", args, out, err);
        assert_eq!(Command::new(exe).output().unwrap().stdout, want, "{:?}", args);
    }
}

/// Every file of the repository has a name that Windows takes, where `git
/// clone` stops at the first one that it does not: no device's name
/// (`nul.npy` is the device `nul`), no character that is kept there, no two
/// names that differ by their case alone.
#[test]
fn the_files_have_names_that_windows_takes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (mut left, mut seen) = (vec![root.to_path_buf()], 0);
    while let Some(dir) = left.pop() {
        let mut names = std::collections::HashSet::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if name == "target" || name == "node_modules" || name.starts_with('.') && name != ".github" {
                continue;
            }
            seen += 1;
            let path = entry.path();
            let stem = name.split('.').next().unwrap().trim_end().to_lowercase();
            let numbered = |d: &str| stem.strip_prefix(d).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
            let device = ["con", "prn", "aux", "nul"].contains(&stem.as_str()) || numbered("com") || numbered("lpt");
            let kept = name.chars().any(|c| c < ' ' || "<>:\"|?*\\".contains(c)) || name.ends_with([' ', '.']);
            assert!(!device && !kept, "{}", path.display());
            assert!(names.insert(name.to_lowercase()), "{}: another name by its case alone", path.display());
            if entry.file_type().unwrap().is_dir() {
                left.push(path);
            }
        }
    }
    assert!(seen > 500, "{}", seen);
}
